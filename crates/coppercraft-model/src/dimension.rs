//! Dimensions (Place > Dimension): one board object that keeps the points it measures and how to
//! write the value, and draws itself from them, so moving a point remeasures it. The drawing is
//! plain lines, arcs and text on the dimension's layer ([`Dimension::shapes`]), which is what the
//! view, the Gerber and the PDF plot.

use crate::pcb::{Kind, Layer, Text};
use crate::stroke_font::width as text_width;
use coppercraft_geom::{Arc, Coord, Placement, Point, Rect, mm, pt};
use serde::{Deserialize, Serialize};

/// What a dimension measures, as Altium's Place > Dimension menu names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimKind {
    /// The distance between two points along a fixed direction (`angle`: 0 along x, 90 along y).
    Linear,
    /// The straight distance between two points, the line drawn parallel to them.
    Aligned,
    /// The angle at `points[0]` from the leg through `points[1]` counter-clockwise to `points[2]`.
    Angular,
    /// The radius of a round edge: its centre and a point on it.
    Radial,
    /// The diameter of a round edge: its centre and a point on it.
    Diameter,
    /// A note with an arrow: the tip, any bends, then where the text goes.
    Leader,
    /// Several points measured from the first, each on its own stacked line.
    Baseline,
    /// A cross on the centre of a hole or arc, its arms past the edge through `points[1]`.
    Center,
    /// Several points measured from `points[0]` along one dimension line (`angle`: 0 or 90), the
    /// datum reading 0.
    Datum,
    /// Each of `points[1..]` given its x (`angle` 0) or y (`angle` 90) distance from `points[0]`
    /// on a leader out to a common line, as machinists read drawings.
    Ordinate,
    /// A cross at `points[0]` with its x, y position from `points[1]` (default 0, 0).
    Coordinate,
}

impl DimKind {
    pub const ALL: [DimKind; 11] = [DimKind::Linear, DimKind::Aligned, DimKind::Angular, DimKind::Radial, DimKind::Diameter, DimKind::Leader, DimKind::Baseline, DimKind::Center, DimKind::Datum, DimKind::Ordinate, DimKind::Coordinate];

    pub fn name(self) -> &'static str {
        match self {
            DimKind::Linear => "linear",
            DimKind::Aligned => "aligned",
            DimKind::Angular => "angular",
            DimKind::Radial => "radial",
            DimKind::Diameter => "diameter",
            DimKind::Leader => "leader",
            DimKind::Baseline => "baseline",
            DimKind::Center => "center",
            DimKind::Datum => "datum",
            DimKind::Ordinate => "ordinate",
            DimKind::Coordinate => "coordinate",
        }
    }

    pub fn parse(s: &str) -> Option<DimKind> {
        DimKind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(s.trim()))
    }

    pub fn title(self) -> &'static str {
        match self {
            DimKind::Linear => "Linear Dimension",
            DimKind::Aligned => "Aligned Dimension",
            DimKind::Angular => "Angular Dimension",
            DimKind::Radial => "Radial Dimension",
            DimKind::Diameter => "Diameter Dimension",
            DimKind::Leader => "Leader Dimension",
            DimKind::Baseline => "Baseline Dimension",
            DimKind::Center => "Center Dimension",
            DimKind::Datum => "Datum Dimension",
            DimKind::Ordinate => "Ordinate Dimension",
            DimKind::Coordinate => "Coordinate",
        }
    }

    /// The fewest points it needs.
    pub fn min_points(self) -> usize {
        match self {
            DimKind::Center | DimKind::Coordinate => 1,
            DimKind::Angular => 3,
            _ => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimUnit {
    #[default]
    Mm,
    Mil,
    In,
    Cm,
}

impl DimUnit {
    pub fn name(self) -> &'static str {
        match self {
            DimUnit::Mm => "mm",
            DimUnit::Mil => "mil",
            DimUnit::In => "in",
            DimUnit::Cm => "cm",
        }
    }

    pub fn parse(s: &str) -> Option<DimUnit> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mm" => Some(DimUnit::Mm),
            "mil" | "mils" | "th" => Some(DimUnit::Mil),
            "in" | "inch" | "inches" => Some(DimUnit::In),
            "cm" => Some(DimUnit::Cm),
            _ => None,
        }
    }

    fn per(self) -> f64 {
        match self {
            DimUnit::Mm => 1e6,
            DimUnit::Mil => 25_400.0,
            DimUnit::In => 25_400_000.0,
            DimUnit::Cm => 1e7,
        }
    }
}

/// How the value is written: Altium's None, `10mm`-style and `10 (mm)` formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimFormat {
    /// The number alone: `25.40`.
    Plain,
    /// The number and unit: `25.40 mm`.
    #[default]
    Unit,
    /// The unit in brackets: `25.40 (mm)`.
    Brackets,
}

impl DimFormat {
    pub fn name(self) -> &'static str {
        match self {
            DimFormat::Plain => "plain",
            DimFormat::Unit => "unit",
            DimFormat::Brackets => "brackets",
        }
    }

    pub fn parse(s: &str) -> Option<DimFormat> {
        match s.trim().to_ascii_lowercase().as_str() {
            "plain" | "none" => Some(DimFormat::Plain),
            "unit" => Some(DimFormat::Unit),
            "brackets" => Some(DimFormat::Brackets),
            _ => None,
        }
    }
}

fn is_zero(c: &Coord) -> bool {
    *c == 0
}
fn is_zero_f(a: &f64) -> bool {
    *a == 0.0
}

/// A dimension on a board layer (Mechanical 1 unless placed elsewhere).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dimension {
    pub kind: DimKind,
    pub layer: Layer,
    /// The points it measures; see [`DimKind`] for what each kind expects.
    pub points: Vec<Point>,
    /// Linear, Baseline, Datum and Ordinate: the direction measured, degrees (0 along x, 90 along y).
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub angle: f64,
    /// Linear, Aligned and Baseline: how far the dimension line sits from the first point, to the
    /// left of the measuring direction (negative: the right). Angular: the arc's radius (0: the
    /// nearer leg point). Center: how far the arms reach past the edge (0: 1 mm). Datum: the
    /// dimension line's distance from the datum (negative: the other side). Ordinate: where the
    /// common line sits across from the origin (0: 3 mm past the furthest point).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: Coord,
    /// Baseline: how much further out each next line sits (0: 2.5 text heights).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub step: Coord,
    /// Radial and Diameter: where the leader ends and the label goes (none: 3 mm out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_at: Option<Point>,
    /// A Leader's note. On other kinds, text written instead of the measured value.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
    #[serde(default)]
    pub unit: DimUnit,
    pub precision: u8,
    #[serde(default)]
    pub format: DimFormat,
    pub text_height: Coord,
    pub line_width: Coord,
}

type Dir = (f64, f64);

fn at(p: Point, d: Dir, k: f64) -> Point {
    p + pt((d.0 * k).round() as Coord, (d.1 * k).round() as Coord)
}

fn dot(p: Point, d: Dir) -> f64 {
    p.x as f64 * d.0 + p.y as f64 * d.1
}

fn unit_vec(a: Point, b: Point) -> Option<Dir> {
    let (dx, dy) = ((b - a).x as f64, (b - a).y as f64);
    let h = dx.hypot(dy);
    (h >= 1000.0).then(|| (dx / h, dy / h))
}

fn dist(a: Point, b: Point) -> f64 {
    ((b - a).x as f64).hypot((b - a).y as f64)
}

fn readable(deg: f64) -> f64 {
    let a = deg.rem_euclid(360.0);
    if a > 90.0 + 1e-6 && a <= 270.0 + 1e-6 {
        a - 180.0
    } else if a > 270.0 {
        a - 360.0
    } else {
        a
    }
}

/// Two strokes of an arrowhead with its point at `tip`, opening back along `back`.
fn arrow(tip: Point, back: Dir, len: f64) -> [(Point, Point); 2] {
    let n = (-back.1, back.0);
    [0.35, -0.35].map(|t| (tip, at(tip, (back.0 + n.0 * t, back.1 + n.1 * t), len)))
}

/// The lines and label of a linear dimension from `a` to `b` measured along `u`, the dimension
/// line `offset` to the left of `u` from `a`; the label is `tw` wide.
fn linear(a: Point, b: Point, u: Dir, offset: Coord, arrow_len: Coord, tw: Coord) -> (Vec<(Point, Point)>, (Point, f64)) {
    let n = (-u.1, u.0);
    let along = dot(b - a, u);
    let off = offset as f64;
    let p1 = at(a, n, off);
    let p2 = at(p1, u, along);
    let side = if off < 0.0 { -1.0 } else { 1.0 };
    let (gap, over) = (mm(0.5) as f64, mm(1.0) as f64);
    let mut lines = vec![];
    for (from, to) in [(a, p1), (b, p2)] {
        let d = dot(to - from, n);
        if d.abs() > gap {
            lines.push((at(from, n, gap * d.signum()), at(to, n, over * d.signum())));
        }
    }
    lines.push((p1, p2));
    // Arrowheads point out to the extension lines; outside them when the line is short.
    let dir = if along < 0.0 { -1.0 } else { 1.0 };
    let len = arrow_len as f64;
    let inward = if along.abs() > 2.5 * len { 1.0 } else { -1.0 };
    for (tip, s) in [(p1, dir * inward), (p2, -dir * inward)] {
        lines.extend(arrow(tip, (u.0 * s, u.1 * s), len));
    }
    // The label reads left to right (or bottom to top), centred on the line, on its outer side.
    let mut ang = u.1.atan2(u.0).to_degrees();
    let mut ru = u;
    if !(-90.0 + 1e-6..=90.0 + 1e-6).contains(&ang) {
        ang = if ang > 0.0 { ang - 180.0 } else { ang + 180.0 };
        ru = (-u.0, -u.1);
    }
    let up = (-ru.1, ru.0);
    let mid = at(p1, u, along / 2.0);
    let lift = mm(0.3) as f64;
    let corner = at(mid, ru, -(tw as f64) / 2.0);
    let outer = (up.0 * n.0 + up.1 * n.1) * side;
    let corner = if outer >= 0.0 { at(corner, up, lift) } else { at(corner, up, -lift - mm(1.0) as f64) };
    (lines, (corner, ang))
}

/// A label `tw` long running from `from` along `d`, centred across it, turned so it reads from
/// the bottom or the right: its lower left corner and angle.
fn along_text(from: Point, d: Dir, tw: Coord, h: Coord) -> (Point, f64) {
    let ang = d.1.atan2(d.0).to_degrees();
    let flipped = !(-90.0 - 1e-6..=90.0 + 1e-6).contains(&ang);
    let (dir, start) = if flipped { ((-d.0, -d.1), at(from, d, tw as f64)) } else { (d, from) };
    let up = (-dir.1, dir.0);
    (at(start, up, -(h as f64) / 2.0), dir.1.atan2(dir.0).to_degrees())
}

/// A label on a horizontal shelf from `from`, running right (or left): the shelf and the label's
/// lower left corner.
fn shelf(from: Point, left: bool, tw: Coord) -> ((Point, Point), Point) {
    let len = tw + mm(1.0);
    let end = from + pt(if left { -len } else { len }, 0);
    ((from, end), pt(from.x.min(end.x) + mm(0.5), from.y + mm(0.3)))
}

impl Dimension {
    /// A dimension of `kind` through `points` on `layer` with Coppercraft's defaults: 1 mm text,
    /// 0.1 mm lines, mm to 2 places (degrees to 1), a 3 mm offset for linear kinds, and R or DIA
    /// before a radius or diameter.
    pub fn new(kind: DimKind, layer: Layer, points: Vec<Point>) -> Dimension {
        let prefix = match kind {
            DimKind::Radial => "R",
            DimKind::Diameter => "DIA ",
            _ => "",
        };
        let offset = match kind {
            DimKind::Linear | DimKind::Aligned | DimKind::Baseline | DimKind::Datum => mm(3.0),
            _ => 0,
        };
        Dimension {
            kind,
            layer,
            points,
            angle: 0.0,
            offset,
            step: 0,
            label_at: None,
            text: String::new(),
            prefix: prefix.into(),
            suffix: String::new(),
            unit: DimUnit::Mm,
            precision: if kind == DimKind::Angular { 1 } else { 2 },
            format: DimFormat::Unit,
            text_height: mm(1.0),
            line_width: mm(0.1),
        }
    }

    /// Why these points cannot be drawn, as a sentence that says what to do; none when they can.
    pub fn problem(&self) -> Option<String> {
        let p = &self.points;
        if p.len() < self.kind.min_points() {
            return Some(format!("a {} needs at least {} points", self.kind.title().to_lowercase(), self.kind.min_points()));
        }
        if self.text_height <= 0 || self.line_width <= 0 {
            return Some("text_height and line_width must be more than 0".into());
        }
        match self.kind {
            DimKind::Linear | DimKind::Aligned => {
                if p[0] == p[1] {
                    return Some("the two points are the same: pick two different points".into());
                }
                if self.kind == DimKind::Linear && dot(p[1] - p[0], self.dir()).abs() < mm(0.01) as f64 {
                    return Some("the two points are level in that direction, so there is nothing to measure (pick another direction or point)".into());
                }
            }
            DimKind::Angular => {
                let (Some(ua), Some(ub)) = (unit_vec(p[0], p[1]), unit_vec(p[0], p[2])) else {
                    return Some("each leg point must be away from the center: click the corner, then a point on each leg".into());
                };
                if self.sweep(ua, ub) < 0.01 {
                    return Some("the two legs point the same way, so there is no angle to measure (pick a point on the other leg)".into());
                }
            }
            DimKind::Radial | DimKind::Diameter => {
                if unit_vec(p[0], p[1]).is_none() {
                    return Some("the edge point is on the center: click the center, then a point on the edge".into());
                }
            }
            DimKind::Leader => {
                if p.windows(2).any(|w| w[0] == w[1]) {
                    return Some("a leader's points must all differ: the arrow tip, any bends, then where the text goes".into());
                }
                if self.text.trim().is_empty() {
                    return Some("the leader has no text: give `text`, the note it points with".into());
                }
            }
            DimKind::Baseline => {
                let u = self.dir();
                if let Some(i) = p[1..].iter().position(|q| dot(*q - p[0], u).abs() < mm(0.01) as f64) {
                    return Some(format!("point {} is level with the base in that direction, so there is nothing to measure (drop it or pick the other direction)", i + 1));
                }
            }
            DimKind::Datum => {
                let u = self.dir();
                if let Some(i) = p[1..].iter().position(|q| dot(*q - p[0], u).abs() < mm(0.01) as f64) {
                    return Some(format!("point {} is level with the datum in that direction, so there is nothing to measure (drop it or pick the other direction)", i + 1));
                }
            }
            DimKind::Center | DimKind::Ordinate | DimKind::Coordinate => {}
        }
        None
    }

    /// Linear and Baseline measure along `angle`; Aligned along its two points.
    fn dir(&self) -> Dir {
        if self.kind == DimKind::Aligned
            && let [a, b, ..] = self.points.as_slice()
            && let Some(u) = unit_vec(*a, *b)
        {
            return u;
        }
        let r = self.angle.to_radians();
        (r.cos(), r.sin())
    }

    fn sweep(&self, ua: Dir, ub: Dir) -> f64 {
        (ub.1.atan2(ub.0).to_degrees() - ua.1.atan2(ua.0).to_degrees()).rem_euclid(360.0)
    }

    /// What it measures: nanometres, or degrees for an angle; one per line for a Baseline. Empty
    /// for a Leader or Center, or when the points cannot be measured.
    pub fn values(&self) -> Vec<f64> {
        if self.problem().is_some() {
            return vec![];
        }
        let p = &self.points;
        match self.kind {
            DimKind::Linear | DimKind::Aligned => vec![dot(p[1] - p[0], self.dir()).abs()],
            DimKind::Angular => {
                let (ua, ub) = (unit_vec(p[0], p[1]).unwrap(), unit_vec(p[0], p[2]).unwrap());
                vec![self.sweep(ua, ub)]
            }
            DimKind::Radial => vec![dist(p[0], p[1])],
            DimKind::Diameter => vec![2.0 * dist(p[0], p[1])],
            DimKind::Baseline | DimKind::Datum => {
                let u = self.dir();
                let mut v: Vec<f64> = p[1..].iter().map(|q| dot(*q - p[0], u).abs()).collect();
                v.sort_by(f64::total_cmp);
                v
            }
            DimKind::Ordinate => {
                let u = self.dir();
                p[1..].iter().filter(|q| **q != p[0]).map(|q| dot(*q - p[0], u).round()).collect()
            }
            DimKind::Coordinate => {
                let d = p[0] - self.origin();
                vec![d.x as f64, d.y as f64]
            }
            DimKind::Leader | DimKind::Center => vec![],
        }
    }

    /// A Coordinate's reference point: `points[1]`, or 0, 0.
    fn origin(&self) -> Point {
        self.points.get(1).copied().unwrap_or_default()
    }

    /// The number of a value in this dimension's unit and precision, without the unit.
    fn number(&self, v: f64) -> String {
        let prec = if self.unit == DimUnit::In { (self.precision as usize).max(3) } else { self.precision as usize };
        format!("{:.*}", prec, v / self.unit.per())
    }

    /// A measured value written out: prefix, number in the unit and format, suffix.
    pub fn format_value(&self, v: f64) -> String {
        let (num, unit) = if self.kind == DimKind::Angular {
            (format!("{:.*}", self.precision as usize, v), "deg")
        } else {
            let prec = if self.unit == DimUnit::In { (self.precision as usize).max(3) } else { self.precision as usize };
            (format!("{:.*}", prec, v / self.unit.per()), self.unit.name())
        };
        let body = match self.format {
            DimFormat::Plain => num,
            DimFormat::Unit => format!("{num} {unit}"),
            DimFormat::Brackets => format!("{num} ({unit})"),
        };
        format!("{}{body}{}", self.prefix, self.suffix)
    }

    /// The text it shows: one per label (a Baseline has one per line; a Center none).
    pub fn labels(&self) -> Vec<String> {
        match self.kind {
            DimKind::Leader => vec![self.text.clone()],
            DimKind::Center => vec![],
            // The reference reads 0, then each distance, written as the others are.
            DimKind::Datum | DimKind::Ordinate => {
                let zero = |v: f64| if v.abs() < 1.0 { "0".to_string() } else { self.format_value(v) };
                std::iter::once("0".to_string()).chain(self.values().into_iter().map(zero)).collect()
            }
            DimKind::Coordinate => {
                let [x, y] = self.values()[..] else { return vec![] };
                let nums = format!("{}, {}", self.number(x), self.number(y));
                let body = match self.format {
                    DimFormat::Plain => nums,
                    DimFormat::Unit => format!("{nums} {}", self.unit.name()),
                    DimFormat::Brackets => format!("{nums} ({})", self.unit.name()),
                };
                vec![format!("{}{body}{}", self.prefix, self.suffix)]
            }
            _ if !self.text.is_empty() => vec![self.text.clone(); self.values().len().max(1)],
            _ => self.values().into_iter().map(|v| self.format_value(v)).collect(),
        }
    }

    /// The text of the first label, the value the Properties panel shows.
    pub fn label(&self) -> String {
        self.labels().into_iter().next().unwrap_or_default()
    }

    fn arrow_len(&self) -> Coord {
        mm(1.0).min(self.text_height)
    }

    /// The lines, arcs and text that draw it, on its layer. Nothing when the points cannot be
    /// drawn ([`problem`](Self::problem) says why).
    pub fn shapes(&self) -> Vec<Kind> {
        if self.problem().is_some() {
            return vec![];
        }
        let (lines, arcs, labels) = self.parts();
        let (layer, width) = (self.layer, self.line_width);
        let stroke = (self.text_height / 8).max(mm(0.1).min(width));
        let mut out: Vec<Kind> = lines.into_iter().map(|(a, b)| Kind::Track { layer, a, b, width }).collect();
        out.extend(arcs.into_iter().map(|arc| Kind::Arc { layer, arc, width }));
        out.extend(labels.into_iter().map(|((at, angle), text)| Kind::Text(Text { layer, at, text, height: self.text_height, width: None, stroke, angle, mirror: false, font: Default::default(), text_box: None, on_baseline: false })));
        out
    }

    #[allow(clippy::type_complexity)]
    fn parts(&self) -> (Vec<(Point, Point)>, Vec<Arc>, Vec<((Point, f64), String)>) {
        let p = &self.points;
        let h = self.text_height;
        let tw = |t: &str| text_width(t, h);
        let len = self.arrow_len() as f64;
        let labels = self.labels();
        let first = labels.first().cloned().unwrap_or_default();
        match self.kind {
            DimKind::Linear | DimKind::Aligned => {
                let (lines, label) = linear(p[0], p[1], self.dir(), self.offset, self.arrow_len(), tw(&first));
                (lines, vec![], vec![(label, first)])
            }
            DimKind::Baseline => {
                let u = self.dir();
                let n = (-u.1, u.0);
                let base = p[0];
                let mut pts: Vec<(Point, f64)> = p[1..].iter().map(|q| (*q, dot(*q - base, u))).collect();
                pts.sort_by(|x, y| x.1.abs().total_cmp(&y.1.abs()));
                let step = if self.step == 0 { h * 5 / 2 } else { self.step } * if self.offset < 0 { -1 } else { 1 };
                let (mut lines, mut out) = (vec![], vec![]);
                for (i, ((q, along), text)) in pts.into_iter().zip(labels.iter()).enumerate() {
                    let (from, to) = if along < 0.0 { (q, base) } else { (base, q) };
                    let off = dot(base - from, n).round() as Coord + self.offset + step * i as Coord;
                    let (l, label) = linear(from, to, u, off, self.arrow_len(), tw(text));
                    lines.extend(l);
                    out.push((label, text.clone()));
                }
                (lines, vec![], out)
            }
            DimKind::Angular => {
                let c = p[0];
                let (ua, ub) = (unit_vec(c, p[1]).unwrap(), unit_vec(c, p[2]).unwrap());
                let sa = ua.1.atan2(ua.0).to_degrees();
                let sweep = self.sweep(ua, ub);
                let r = if self.offset > 0 { self.offset as f64 } else { dist(c, p[1]).min(dist(c, p[2])) };
                let (gap, over) = (mm(0.5) as f64, mm(1.0) as f64);
                let mut lines = vec![];
                for (q, u) in [(p[1], ua), (p[2], ub)] {
                    if dist(c, q) + gap < r {
                        lines.push((at(c, u, dist(c, q) + gap), at(c, u, r + over)));
                    }
                }
                let inward = if r * sweep.to_radians() > 2.5 * len { 1.0 } else { -1.0 };
                let tan = |u: Dir| (-u.1, u.0);
                let (ta, tb) = (tan(ua), tan(ub));
                lines.extend(arrow(at(c, ua, r), (ta.0 * inward, ta.1 * inward), len));
                lines.extend(arrow(at(c, ub, r), (-tb.0 * inward, -tb.1 * inward), len));
                let arc = Arc { centre: c, radius: r.round() as Coord, start: sa, sweep };
                let mid = (sa + sweep / 2.0).to_radians();
                let um = (mid.cos(), mid.sin());
                let ang = readable(mid.to_degrees() + 90.0);
                let tu = (ang.to_radians().cos(), ang.to_radians().sin());
                let up = (-tu.1, tu.0);
                let outward = up.0 * um.0 + up.1 * um.1 >= 0.0;
                let base = at(c, um, r + mm(0.4) as f64 + if outward { 0.0 } else { h as f64 });
                let corner = at(base, tu, -(tw(&first) as f64) / 2.0);
                (lines, vec![arc], vec![((corner, ang), first)])
            }
            DimKind::Radial | DimKind::Diameter => {
                let (c, e) = (p[0], p[1]);
                let u = unit_vec(c, e).unwrap();
                let back = (-u.0, -u.1);
                let r = dist(c, e);
                let start = if self.kind == DimKind::Diameter { at(c, back, r) } else { c };
                let mut lines = vec![(start, e)];
                lines.extend(arrow(e, back, len));
                if self.kind == DimKind::Diameter {
                    lines.extend(arrow(start, u, len));
                }
                let end = self.label_at.unwrap_or_else(|| at(e, u, mm(3.0) as f64));
                if end != e {
                    lines.push((e, end));
                }
                let (sh, corner) = shelf(end, (end - c).x < 0, tw(&first));
                lines.push(sh);
                (lines, vec![], vec![((corner, 0.0), first)])
            }
            DimKind::Leader => {
                let mut lines: Vec<(Point, Point)> = p.windows(2).map(|w| (w[0], w[1])).collect();
                lines.extend(arrow(p[0], unit_vec(p[0], p[1]).unwrap_or((1.0, 0.0)), len));
                let (last, prev) = (p[p.len() - 1], p[p.len() - 2]);
                let (sh, corner) = shelf(last, last.x < prev.x, tw(&first));
                lines.push(sh);
                (lines, vec![], vec![((corner, 0.0), first)])
            }
            DimKind::Datum => {
                let u = self.dir();
                let (datum, n) = (p[0], (-u.1, u.0));
                let offset = self.offset as f64;
                let out = if offset < 0.0 { (-n.0, -n.1) } else { n };
                let (gap, over) = (mm(0.5) as f64, mm(1.0) as f64);
                // Where each point's extension line meets the dimension line.
                let foot = |q: Point| at(at(datum, n, offset), u, dot(q - datum, u));
                let mut all: Vec<(Point, f64)> = p[1..].iter().map(|q| (*q, dot(*q - datum, u))).collect();
                all.sort_by(|x, y| x.1.abs().total_cmp(&y.1.abs()));
                let all: Vec<(Point, f64)> = std::iter::once((datum, 0.0)).chain(all).collect();
                let (lo, hi) = all.iter().fold((0.0_f64, 0.0_f64), |(lo, hi), (_, s)| (lo.min(*s), hi.max(*s)));
                let (mut lines, mut out_labels) = (vec![(at(foot(datum), u, lo), at(foot(datum), u, hi))], vec![]);
                for ((q, along), text) in all.into_iter().zip(labels.iter()) {
                    let f = foot(q);
                    // Extension lines and labels run from the point across the line, whichever side it is.
                    let d = dot(f - q, out);
                    let away = if d < 0.0 { (-out.0, -out.1) } else { out };
                    if d.abs() > gap {
                        lines.push((at(q, away, gap), at(f, away, over)));
                    }
                    if along != 0.0 {
                        lines.extend(arrow(f, if along > 0.0 { (-u.0, -u.1) } else { u }, len));
                    }
                    out_labels.push((along_text(at(f, away, over + gap), away, tw(text), h), text.clone()));
                }
                (lines, vec![], out_labels)
            }
            DimKind::Ordinate => {
                let u = self.dir();
                let (origin, n) = (p[0], (-u.1, u.0));
                let offset = self.ordinate_offset();
                let out = if offset < 0.0 { (-n.0, -n.1) } else { n };
                let gap = mm(0.5) as f64;
                let (mut lines, mut out_labels) = (vec![], vec![]);
                let all = std::iter::once(origin).chain(p[1..].iter().copied().filter(|q| *q != origin));
                for (q, text) in all.zip(labels.iter()) {
                    let end = at(at(origin, n, offset), u, dot(q - origin, u).round());
                    if dot(end - q, out) > gap {
                        lines.push((at(q, out, gap), end));
                    }
                    out_labels.push((along_text(at(end, out, gap), out, tw(text), h), text.clone()));
                }
                (lines, vec![], out_labels)
            }
            DimKind::Coordinate => {
                let q = p[0];
                let k = h / 2;
                (vec![(q + pt(-k, 0), q + pt(k, 0)), (q + pt(0, -k), q + pt(0, k))], vec![], vec![((q + pt(k + h / 2, k / 2), 0.0), first)])
            }
            DimKind::Center => {
                let c = p[0];
                let r = p.get(1).map_or(0, |e| dist(c, *e).round() as Coord);
                let arm = r + if self.offset > 0 { self.offset } else { mm(1.0) };
                (vec![(c + pt(-arm, 0), c + pt(arm, 0)), (c + pt(0, -arm), c + pt(0, arm))], vec![], vec![])
            }
        }
    }

    /// The box around everything it draws (its points when it draws nothing).
    pub fn bbox(&self) -> Rect {
        let mut r = Rect::EMPTY;
        for k in self.shapes() {
            match k {
                Kind::Track { a, b, width, .. } => {
                    r = r.union(Rect::new(a, b).inflate(width / 2));
                }
                Kind::Arc { arc, width, .. } => r = r.union(arc.bbox().inflate(width / 2)),
                Kind::Text(t) => {
                    let w = text_width(&t.text, t.height);
                    for q in [pt(0, 0), pt(w, 0), pt(0, t.height), pt(w, t.height)] {
                        r.add(t.at + q.rotated(t.angle));
                    }
                }
                _ => {}
            }
        }
        if r.is_empty() {
            self.points.iter().for_each(|q| r.add(*q));
        }
        r
    }

    /// How far an Ordinate dimension's common line is from its origin, across the measuring
    /// direction: where it was put, else 3 mm past the furthest point.
    fn ordinate_offset(&self) -> f64 {
        if self.offset != 0 {
            return self.offset as f64;
        }
        let (u, origin) = (self.dir(), self.anchor());
        self.points.iter().map(|q| dot(*q - origin, (-u.1, u.0))).fold(0.0_f64, f64::max) + mm(3.0) as f64
    }

    /// Move, turn or flip it as `pl` moves points (mirror about the y axis, turn, then shift).
    pub fn transform(&mut self, pl: &Placement) {
        if pl.mirror && self.kind == DimKind::Ordinate {
            // The place worked out for the line is on one side only: keep it before the flip.
            self.offset = self.ordinate_offset().round() as Coord;
        }
        for q in self.points.iter_mut().chain(self.label_at.iter_mut()) {
            *q = pl.apply(*q);
        }
        if matches!(self.kind, DimKind::Linear | DimKind::Baseline | DimKind::Datum | DimKind::Ordinate) {
            self.angle = pl.angle(self.angle).rem_euclid(360.0);
        }
        if pl.mirror {
            match self.kind {
                // Its left side is now the right: the line stays where it was drawn.
                DimKind::Linear | DimKind::Aligned | DimKind::Baseline | DimKind::Datum | DimKind::Ordinate => self.offset = -self.offset,
                // Counter-clockwise from a to b is now clockwise: swap the legs.
                DimKind::Angular => self.points.swap(1, 2),
                _ => {}
            }
        }
    }

    /// The dimension of a part placed at `pl`, as it lies on the board: on the other side's layer
    /// where the part is on the bottom. Draw its shapes from this, not before placing it, so its
    /// text reads as on the board in every output.
    #[must_use]
    pub fn placed(&self, pl: &Placement, flip: impl Into<crate::flip::Flip>) -> Dimension {
        let mut d = self.clone();
        if pl.mirror {
            d.layer = d.layer.other_side(flip);
        }
        d.transform(pl);
        d
    }

    /// Move its points by a map that turns by `turn` degrees and does not mirror (the editor's
    /// move and rotate).
    pub fn map(&mut self, f: &dyn Fn(Point) -> Point, turn: f64) {
        for q in self.points.iter_mut().chain(self.label_at.iter_mut()) {
            *q = f(*q);
        }
        if matches!(self.kind, DimKind::Linear | DimKind::Baseline | DimKind::Datum | DimKind::Ordinate) {
            self.angle = (self.angle + turn).rem_euclid(360.0);
        }
    }

    /// Where it is, for jumping to it: its first point.
    pub fn anchor(&self) -> Point {
        self.points.first().copied().unwrap_or_default()
    }

    /// Move it by `d`.
    pub fn shift(&mut self, d: Point) {
        self.transform(&Placement { at: d, rotation: 0.0, mirror: false });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracks(k: &[Kind]) -> Vec<(Point, Point)> {
        k.iter().filter_map(|k| if let Kind::Track { a, b, .. } = k { Some((*a, *b)) } else { None }).collect()
    }
    fn texts(k: &[Kind]) -> Vec<Text> {
        k.iter().filter_map(|k| if let Kind::Text(t) = k { Some(t.clone()) } else { None }).collect()
    }

    #[test]
    fn a_linear_dimension_measures_its_points_and_follows_them() {
        let mut d = Dimension::new(DimKind::Linear, Layer::Mechanical(1), vec![pt(0, 0), pt(mm(25.4), mm(3.0))]);
        d.offset = mm(-4.0);
        assert_eq!(d.label(), "25.40 mm");
        let k = d.shapes();
        // Two extension lines, the dimension line, four arrowhead strokes and the label.
        assert_eq!(k.len(), 8);
        let y = mm(-4.0);
        assert!(tracks(&k).iter().any(|(a, b)| a.y == y && b.y == y && (b.x - a.x).abs() == mm(25.4)));
        let t = &texts(&k)[0];
        assert!((t.at.x + text_width(&t.text, t.height) / 2 - mm(12.7)).abs() <= 1, "{:?}", t.at);
        assert!(t.at.y + t.height < y);
        // Moving a point remeasures it.
        d.points[1].x = mm(30.0);
        assert_eq!(d.label(), "30.00 mm");
        d.unit = DimUnit::Mil;
        d.precision = 0;
        d.format = DimFormat::Brackets;
        assert_eq!(d.label(), "1181 (mil)");
        // Vertical measures y only; aligned the straight distance.
        d.angle = 90.0;
        assert!((d.values()[0] - mm(3.0) as f64).abs() < 1.0);
        let a = Dimension::new(DimKind::Aligned, Layer::Mechanical(1), vec![pt(0, 0), pt(mm(3.0), mm(4.0))]);
        assert_eq!(a.label(), "5.00 mm");
        // Level points along the direction cannot be measured, and draw nothing.
        let mut z = Dimension::new(DimKind::Linear, Layer::Mechanical(1), vec![pt(0, 0), pt(0, mm(3.0))]);
        assert!(z.problem().unwrap().contains("nothing to measure"));
        assert!(z.shapes().is_empty());
        z.angle = 90.0;
        assert!(z.problem().is_none());
    }

    #[test]
    fn extension_lines_extend_past_the_dimension_line_away_from_their_point() {
        let d = Dimension::new(DimKind::Linear, Layer::Mechanical(1), vec![pt(0, 0), pt(mm(25.0), mm(5.0))]);
        let t = tracks(&d.shapes());
        let (a, b) = t.iter().copied().find(|(a, b)| a.x == mm(25.0) && b.x == mm(25.0)).unwrap();
        assert_eq!((a.y.min(b.y), a.y.max(b.y)), (mm(2.0), mm(4.5)));
    }

    #[test]
    fn radial_diameter_angular_leader_baseline_and_center() {
        let l = Layer::Mechanical(1);
        let r = Dimension::new(DimKind::Radial, l, vec![pt(mm(20.0), 0), pt(mm(22.5), 0)]);
        assert_eq!(r.label(), "R2.50 mm");
        assert!(tracks(&r.shapes()).contains(&(pt(mm(20.0), 0), pt(mm(22.5), 0))));
        let mut d = Dimension::new(DimKind::Diameter, l, vec![pt(0, 0), pt(0, mm(1.27))]);
        (d.unit, d.precision) = (DimUnit::Mil, 0);
        assert_eq!(d.label(), "DIA 100 mil");

        let mut a = Dimension::new(DimKind::Angular, l, vec![pt(0, 0), pt(mm(10.0), 0), pt(mm(7.0), mm(7.0))]);
        a.offset = mm(8.0);
        assert_eq!(a.label(), "45.0 deg");
        let k = a.shapes();
        let arc = k.iter().find_map(|k| if let Kind::Arc { arc, .. } = k { Some(*arc) } else { None }).unwrap();
        assert_eq!((arc.radius, arc.start.round(), arc.sweep.round()), (mm(8.0), 0.0, 45.0));
        assert_eq!(k.len(), 6);
        // Mirrored, the angle still reads 45 degrees.
        a.transform(&Placement { at: pt(0, 0), rotation: 0.0, mirror: true });
        assert_eq!(a.label(), "45.0 deg");

        let mut ld = Dimension::new(DimKind::Leader, l, vec![pt(0, 0), pt(mm(-3.0), mm(3.0)), pt(mm(-4.0), mm(3.0))]);
        assert!(ld.problem().unwrap().contains("no text"));
        ld.text = "KEEP CLEAR".into();
        let k = ld.shapes();
        assert_eq!(k.len(), 2 + 2 + 1 + 1);
        let t = &texts(&k)[0];
        assert!(t.at.x < mm(-4.0) && t.at.y > mm(3.0), "{:?}", t.at);

        let b = Dimension::new(DimKind::Baseline, l, vec![pt(0, 0), pt(mm(25.0), 0), pt(mm(10.0), 0)]);
        assert_eq!(b.labels(), vec!["10.00 mm", "25.00 mm"]);
        assert_eq!(texts(&b.shapes()).len(), 2);

        let c = Dimension::new(DimKind::Center, l, vec![pt(0, 0), pt(mm(1.6), 0)]);
        assert_eq!(tracks(&c.shapes())[0], (pt(mm(-2.6), 0), pt(mm(2.6), 0)));
    }

    #[test]
    fn datum_ordinate_and_coordinate_measure_from_their_reference() {
        let l = Layer::Mechanical(1);
        let mut d = Dimension::new(DimKind::Datum, l, vec![pt(0, 0), pt(mm(12.0), mm(4.0)), pt(mm(5.0), mm(2.0))]);
        assert_eq!(d.labels(), vec!["0", "5.00 mm", "12.00 mm"]);
        assert_eq!(texts(&d.shapes()).len(), 3);
        // Vertical measures y; a point level with the datum has nothing to measure.
        d.angle = 90.0;
        assert_eq!(d.labels(), vec!["0", "2.00 mm", "4.00 mm"]);
        d.points[1].y = 0;
        assert!(d.problem().unwrap().contains("level with the datum"));
        assert!(d.shapes().is_empty());

        let mut o = Dimension::new(DimKind::Ordinate, l, vec![pt(0, 0), pt(mm(5.0), mm(3.0)), pt(mm(-20.0), mm(8.0))]);
        assert_eq!(o.labels(), vec!["0", "5.00 mm", "-20.00 mm"]);
        // A leader per point, including the origin, and a value at each end: no arrows or dimension line.
        let k = o.shapes();
        assert_eq!((tracks(&k).len(), texts(&k).len()), (3, 3));
        o.shift(pt(mm(1.0), 0));
        assert_eq!(o.labels(), vec!["0", "5.00 mm", "-20.00 mm"]);

        let mut c = Dimension::new(DimKind::Coordinate, l, vec![pt(mm(12.0), mm(5.5)), pt(mm(2.0), mm(0.5))]);
        assert_eq!(c.label(), "10.00, 5.00 mm");
        c.unit = DimUnit::Mil;
        c.precision = 0;
        c.format = DimFormat::Brackets;
        assert_eq!(c.label(), "394, 197 (mil)");
        assert_eq!((tracks(&c.shapes()).len(), texts(&c.shapes()).len()), (2, 1));
        // Without an origin it measures from 0, 0.
        let z = Dimension::new(DimKind::Coordinate, l, vec![pt(mm(1.0), mm(2.0))]);
        assert_eq!(z.label(), "1.00, 2.00 mm");
    }

    #[test]
    fn a_mirrored_ordinate_keeps_its_common_line_beyond_the_points() {
        let mut o = Dimension::new(DimKind::Ordinate, Layer::Mechanical(1), vec![pt(0, 0), pt(mm(5.0), mm(3.0)), pt(mm(20.0), mm(8.0))]);
        o.transform(&Placement { at: pt(0, 0), rotation: 0.0, mirror: true });
        assert_eq!(o.labels(), vec!["0", "5.00 mm", "20.00 mm"]);
        let k = o.shapes();
        let t = tracks(&k);
        assert_eq!((t.len(), texts(&k).len()), (3, 3));
        assert!(t.iter().all(|(_, b)| b.y == mm(11.0)), "{t:?}");
        // Points all on the origin line: the common line stays where it was drawn too.
        let mut flat = Dimension::new(DimKind::Ordinate, Layer::Mechanical(1), vec![pt(0, 0), pt(mm(10.0), 0), pt(mm(20.0), 0)]);
        flat.transform(&Placement { at: pt(0, 0), rotation: 0.0, mirror: true });
        let k = flat.shapes();
        assert!(tracks(&k).iter().all(|(_, b)| b.y == mm(3.0)), "{k:?}");
    }

    #[test]
    fn moving_turning_and_flipping_keep_the_measurement() {
        let mut d = Dimension::new(DimKind::Linear, Layer::Mechanical(1), vec![pt(0, 0), pt(mm(10.0), 0)]);
        let before = d.bbox();
        d.transform(&Placement { at: pt(mm(5.0), mm(1.0)), rotation: 0.0, mirror: false });
        assert_eq!(d.bbox().min, before.min + pt(mm(5.0), mm(1.0)));
        d.transform(&Placement { at: pt(0, 0), rotation: 90.0, mirror: false });
        assert_eq!((d.angle.round(), d.label()), (90.0, "10.00 mm".to_string()));
        // Flipped, the dimension line stays on the same side of the points it measures.
        let mut f = Dimension::new(DimKind::Linear, Layer::Mechanical(1), vec![pt(0, 0), pt(mm(10.0), 0)]);
        f.transform(&Placement { at: pt(0, 0), rotation: 0.0, mirror: true });
        assert_eq!(f.label(), "10.00 mm");
        assert!(f.bbox().max.y > mm(2.0), "{:?}", f.bbox());
    }
}
