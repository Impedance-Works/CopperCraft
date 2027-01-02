//! Drawn objects without a net: images, text frames, text and shapes.

use super::*;

/// A picture on a sheet. `hash` is the SHA-256 (hex) of the PNG bytes in `Project::images`, so
/// the sheet file stays small and the same picture used twice is stored once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub a: Point,
    pub b: Point,
    pub hash: String,
    /// Keep the picture's proportions (fit inside the box) instead of stretching it.
    #[serde(default)]
    pub keep_aspect: bool,
    #[serde(default)]
    pub border: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextFrame {
    pub a: Point,
    pub b: Point,
    pub text: String,
    pub size: i64,
    #[serde(default)]
    pub border: bool,
    #[serde(default)]
    pub fill: bool,
    /// Drawn as a note: yellow paper, folded corner, `author` at the bottom.
    #[serde(default)]
    pub note: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// The font: `Stroke` is the schematic's default look, or a bundled TrueType family.
    #[serde(default, skip_serializing_if = "crate::pcb::TextFont::is_default")]
    pub font: crate::pcb::TextFont,
    /// The text's colour as `0xRRGGBB` (the item's colour is the box's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    /// Alignment, wrapping and colours (Altium's text frame Properties).
    #[serde(default, skip_serializing_if = "FrameStyle::is_default")]
    pub style: FrameStyle,
}

/// Where a text frame sets its lines between its left and right edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameAlign {
    #[default]
    Left,
    Centre,
    Right,
}

/// How a text frame looks beyond its text: alignment, whether long lines wrap, and the border and
/// fill colours as 0xRRGGBB (None: the sheet's drawing colours).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FrameStyle {
    #[serde(default)]
    pub align: FrameAlign,
    /// Long lines run on instead of wrapping at the right edge.
    #[serde(default)]
    pub no_wrap: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_color: Option<u32>,
    /// The border line (Altium's Border Width). None is Small (10 mil).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<LineWidth>,
    /// Clip To Area: with word wrap off, a line wider than the frame is cut at the right edge
    /// instead of running past it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip: bool,
    /// The text is underlined.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    /// A note folded away to a small marker at its upper left corner (Altium's Collapsed).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

/// The side of the marker a collapsed note is drawn as (200 mil).
const COLLAPSED_NOTE: i64 = 5_080_000;

impl FrameStyle {
    pub fn is_default(&self) -> bool {
        *self == FrameStyle::default()
    }
}

impl TextFrame {
    /// Its box, lower left and upper right.
    pub fn corners(&self) -> (Point, Point) {
        let (a, b) = (self.a, self.b);
        (Point { x: a.x.min(b.x), y: a.y.min(b.y) }, Point { x: a.x.max(b.x), y: a.y.max(b.y) })
    }

    /// Whether this is a note folded away to its marker, so its text is not drawn.
    pub fn is_collapsed(&self) -> bool {
        self.note && self.style.collapsed
    }

    /// The box it covers on the sheet, lower left and upper right: its own, or the marker of a
    /// collapsed note.
    pub fn shown_box(&self) -> (Point, Point) {
        let (lo, hi) = self.corners();
        if !self.is_collapsed() {
            return (lo, hi);
        }
        (Point { x: lo.x, y: lo.y.max(hi.y - COLLAPSED_NOTE) }, Point { x: hi.x.min(lo.x + COLLAPSED_NOTE), y: hi.y })
    }

    /// The outline to fill and draw, and the turned-down corner of a note.
    pub fn outline(&self) -> (Vec<Point>, Option<[Point; 3]>) {
        let (lo, hi) = self.shown_box();
        let p = |x, y| Point { x, y };
        if !self.note {
            return (vec![lo, p(hi.x, lo.y), hi, p(lo.x, hi.y)], None);
        }
        let fold = (hi.x - lo.x).min(hi.y - lo.y).min(2_540_000) / 2;
        (vec![lo, p(hi.x - fold, lo.y), p(hi.x, lo.y + fold), hi, p(lo.x, hi.y)], Some([p(hi.x - fold, lo.y), p(hi.x - fold, lo.y + fold), p(hi.x, lo.y + fold)]))
    }

    /// The fill and border colours: the chosen ones, else a note's yellow paper or `plain`, the
    /// sheet's drawing colours.
    pub fn box_colours(&self, plain: (u32, u32)) -> (u32, u32) {
        let usual = if self.note { (0xFF_F5A8, 0x8A_7A00) } else { plain };
        (self.style.fill_color.unwrap_or(usual.0), self.style.border_color.unwrap_or(usual.1))
    }

    /// The margin beside and above the text: a third of its size, less when the box is so low
    /// that the first line would otherwise not fit.
    pub fn margin(&self) -> (crate::geom::Coord, crate::geom::Coord) {
        let (lo, hi) = self.corners();
        let pad = self.size / 3;
        (pad, pad.min(((hi.y - lo.y - self.size) / 2).max(0)))
    }

    /// Where each wrapped line that fits goes: the point and the fraction of its width left of it.
    /// The first line is drawn even in a box lower than the text, as Altium draws it.
    pub fn line_places(&self, lines: usize) -> impl Iterator<Item = (Point, f64)> + '_ {
        let (lo, hi) = self.corners();
        let (px, py) = self.margin();
        let (x, ax) = match self.style.align {
            FrameAlign::Left => (lo.x + px, 0.0),
            FrameAlign::Centre => ((lo.x + hi.x) / 2, 0.5),
            FrameAlign::Right => (hi.x - px, 1.0),
        };
        (0..lines as crate::geom::Coord).map(move |i| (i, hi.y - py - i * self.size * 3 / 2)).take_while(move |&(i, y)| i == 0 || y - self.size >= lo.y).map(move |(_, y)| (Point { x, y }, ax))
    }
}

impl Shape {
    /// The box the shape covers (a text's anchor point only).
    pub fn bbox(&self) -> coppercraft_geom::Rect {
        match self {
            Shape::Line { a, b, .. } | Shape::Rect { a, b, .. } | Shape::RoundRect { a, b, .. } => coppercraft_geom::Rect::new(*a, *b),
            Shape::Polyline { points, .. } | Shape::ArrowLine { points, .. } | Shape::Polygon { points, .. } | Shape::Bezier { points, .. } => points.iter().copied().collect(),
            Shape::Arc { arc, .. } => arc.bbox(),
            Shape::Ellipse { centre, radius, .. } => coppercraft_geom::Rect::new(*centre - *radius, *centre + *radius),
            Shape::Text(t) => coppercraft_geom::Rect::new(t.at, t.at),
        }
    }

    /// Move every point through `f` and turn angled parts by `turn` degrees (a quarter turn swaps
    /// an ellipse's radii).
    pub fn map(&mut self, f: &dyn Fn(Point) -> Point, turn: f64) {
        let across = (turn.rem_euclid(180.0) - 90.0).abs() < 1e-9;
        let swap = |r: &mut Point| if across { *r = coppercraft_geom::pt(r.y, r.x) };
        match self {
            Shape::Line { a, b, .. } | Shape::Rect { a, b, .. } => (*a, *b) = (f(*a), f(*b)),
            Shape::RoundRect { a, b, radius, .. } => {
                (*a, *b) = (f(*a), f(*b));
                swap(radius);
            }
            Shape::Polyline { points, .. } | Shape::ArrowLine { points, .. } | Shape::Polygon { points, .. } | Shape::Bezier { points, .. } => points.iter_mut().for_each(|p| *p = f(*p)),
            Shape::Arc { arc, .. } => {
                arc.centre = f(arc.centre);
                arc.start = (arc.start + turn).rem_euclid(360.0);
            }
            Shape::Ellipse { centre, radius, .. } => {
                *centre = f(*centre);
                swap(radius);
            }
            Shape::Text(t) => (t.at, t.angle) = (f(t.at), (t.angle + turn).rem_euclid(360.0)),
        }
    }
}

/// The outline of a rounded rectangle between corners `a` and `b`, corner radii `r`.
pub fn round_rect(a: Point, b: Point, r: Point) -> Vec<Point> {
    let (lo, hi) = (coppercraft_geom::pt(a.x.min(b.x), a.y.min(b.y)), coppercraft_geom::pt(a.x.max(b.x), a.y.max(b.y)));
    let (rx, ry) = (r.x.clamp(0, (hi.x - lo.x) / 2), r.y.clamp(0, (hi.y - lo.y) / 2));
    let mut out = vec![];
    for (c, start) in [(coppercraft_geom::pt(hi.x - rx, hi.y - ry), 0.0), (coppercraft_geom::pt(lo.x + rx, hi.y - ry), 90.0), (coppercraft_geom::pt(lo.x + rx, lo.y + ry), 180.0), (coppercraft_geom::pt(hi.x - rx, lo.y + ry), 270.0)] {
        for i in 0..=8 {
            let t = (start + f64::from(i) * 90.0 / 8.0_f64).to_radians();
            out.push(c + coppercraft_geom::pt((rx as f64 * t.cos()).round() as i64, (ry as f64 * t.sin()).round() as i64));
        }
    }
    out
}

/// A Bezier drawn as a polyline: points come as start, two controls, end, two controls, end...
/// Anything else is drawn through its points.
pub fn bezier(points: &[Point]) -> Vec<Point> {
    if points.len() < 4 || !(points.len() - 1).is_multiple_of(3) {
        return points.to_vec();
    }
    let mut out = vec![points[0]];
    for seg in points.windows(4).step_by(3) {
        let [p0, p1, p2, p3] = [seg[0], seg[1], seg[2], seg[3]].map(|p| (p.x as f64, p.y as f64));
        for i in 1..=16 {
            let t = f64::from(i) / 16.0;
            let u = 1.0 - t;
            let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let x = w[0] * p0.0 + w[1] * p1.0 + w[2] * p2.0 + w[3] * p3.0;
            let y = w[0] * p0.1 + w[1] * p1.1 + w[2] * p2.1 + w[3] * p3.1;
            out.push(coppercraft_geom::pt(x.round() as i64, y.round() as i64));
        }
    }
    out
}

/// The lines a text frame shows: its text word-wrapped to `width` for text `size` high
/// (an average letter is 0.6 of the height wide). Blank lines stay.
pub fn wrap_text(text: &str, size: i64, width: i64) -> Vec<String> {
    let per = ((width as f64) / (size.max(1) as f64 * 0.6)).floor().max(1.0) as i64;
    wrap_by(text, per, |s| s.chars().count() as i64)
}

/// `text` word-wrapped so no line is wider than `width` as `measure` measures it (a single word
/// wider than that gets a line of its own). Blank lines stay, and a carriage return before a line
/// break is dropped.
pub fn wrap_by(text: &str, width: i64, measure: impl Fn(&str) -> i64) -> Vec<String> {
    let mut out = vec![];
    for para in text.split('\n').map(|p| p.strip_suffix('\r').unwrap_or(p)) {
        let mut line = String::new();
        for word in para.split_whitespace() {
            if !line.is_empty() && measure(&format!("{line} {word}")) > width {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push(line);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    #[default]
    BottomLeft,
    BottomCentre,
    BottomRight,
    MiddleLeft,
    MiddleCentre,
    MiddleRight,
    TopLeft,
    TopCentre,
    TopRight,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub at: Point,
    pub text: String,
    pub size: i64,
    pub angle: f64,
    pub justify: Justify,
    /// The font: `Stroke` is the schematic's default look, or a bundled TrueType family.
    #[serde(default, skip_serializing_if = "crate::pcb::TextFont::is_default")]
    pub font: crate::pcb::TextFont,
}

impl Text {
    /// Where its letters go, for [`label_rect`].
    pub fn place(&self) -> LabelPlace {
        LabelPlace { text: self.text.clone(), at: self.at, anchor: justify_anchor(self.justify), size: text_height(self.size), angle: self.angle, flipped: false }
    }
}

fn no_head_size(size: &u8) -> bool {
    *size == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum Shape {
    Line { a: Point, b: Point, width: i64 },
    Polyline { points: Vec<Point>, width: i64 },
    /// A line or polyline whose ends Altium draws as filled arrow heads. `head_size` is Altium's
    /// line shape size: each step makes the heads larger.
    ArrowLine { points: Vec<Point>, width: i64, start_arrow: bool, end_arrow: bool, #[serde(default, skip_serializing_if = "no_head_size")] head_size: u8 },
    Polygon { points: Vec<Point>, width: i64, filled: bool },
    Rect { a: Point, b: Point, width: i64, filled: bool },
    RoundRect { a: Point, b: Point, radius: Point, width: i64, filled: bool },
    Arc { arc: Arc, width: i64 },
    Ellipse { centre: Point, radius: Point, width: i64, filled: bool },
    Bezier { points: Vec<Point>, width: i64 },
    Text(Text),
}
