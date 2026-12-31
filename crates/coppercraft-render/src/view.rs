//! Maps document coordinates onto a canvas, with stroke-font text.

use super::*;

/// Maps document nanometres (Y up) onto a canvas: scaled, placed, and optionally seen from
/// below (mirrored left to right, as a bottom-side assembly view is drawn).
pub struct View<'a> {
    pub canvas: &'a mut dyn Canvas,
    /// Pictures sheets refer to by hash; none draws only their outline.
    pub images: Option<&'a Images>,
    /// Canvas units per nanometre.
    pub scale: f64,
    origin: (f64, f64),
    sx: f64,
    sy: f64,
    /// The colours and line style of the object being drawn, over the usual ones.
    pub tint: sch::Style,
    /// Draw text at its angle even where that reads upside down, as Altium prints a part's.
    pub as_is: bool,
    /// Schematic text anchored at its bottom sits with the bottom of its box (descenders included) on the point, as Altium sets it.
    pub box_bottom: bool,
}

impl<'a> View<'a> {
    /// `extent` fitted and centred in the canvas box `(x, y, w, h)` (`x, y` its top-left corner when
    /// `y_down`, else its bottom-left).
    pub fn fit(canvas: &'a mut dyn Canvas, extent: Rect, area: (f32, f32, f32, f32), y_down: bool, from_below: bool) -> View<'a> {
        let (x, y, w, h) = (f64::from(area.0), f64::from(area.1), f64::from(area.2), f64::from(area.3));
        let (ew, eh) = (extent.width().max(1) as f64, extent.height().max(1) as f64);
        let scale = (w / ew).min(h / eh);
        let (cx, cy) = ((extent.min.x as f64 + extent.max.x as f64) / 2.0, (extent.min.y as f64 + extent.max.y as f64) / 2.0);
        let sx = if from_below { -scale } else { scale };
        let sy = if y_down { -scale } else { scale };
        let origin = (x + w / 2.0 - cx * sx, y + h / 2.0 - cy * sy);
        View { canvas, images: None, scale, origin, sx, sy, tint: sch::Style::default(), as_is: false, box_bottom: false }
    }

    /// Draw the pictures in `images` where sheets place them.
    pub fn with_images(mut self, images: &'a Images) -> Self {
        self.images = Some(images);
        self
    }

    pub fn xy(&self, q: Point) -> Xy {
        ((self.origin.0 + q.x as f64 * self.sx) as f32, (self.origin.1 + q.y as f64 * self.sy) as f32)
    }

    pub fn len(&self, l: Coord) -> f32 {
        (l as f64 * self.scale) as f32
    }

    pub fn hairline(&self) -> f32 {
        self.canvas.hairline()
    }

    /// `n` picture pixels in canvas units (a PDF page's hairline is thinner than a pixel's).
    pub fn px(&self, n: f32) -> f32 {
        n * self.canvas.hairline() / 0.75
    }

    pub fn polyline(&mut self, pts: &[Point], width: f32, rgb: u32, alpha: u8, close: bool) {
        let rgb = self.tint.color.unwrap_or(rgb);
        let p: Vec<Xy> = pts.iter().map(|q| self.xy(*q)).collect();
        if let Some(pattern) = dash_pattern(self.tint.dash, width) {
            let dashes = dash_path(&p, close, &pattern);
            let refs: Vec<&[Xy]> = dashes.iter().map(|d| &d[..]).collect();
            return self.canvas.stroke(&refs, false, width, rgb, alpha);
        }
        self.canvas.stroke(&[&p], close, width, rgb, alpha);
    }

    pub fn fill(&mut self, rings: &[&[Point]], rgb: u32, alpha: u8) {
        if self.tint.hollow {
            return;
        }
        self.fill_plain(rings, self.tint.fill.unwrap_or(rgb), alpha);
    }

    /// Filled in `rgb` whatever fill the object has, as the outlines of its text are.
    fn fill_plain(&mut self, rings: &[&[Point]], rgb: u32, alpha: u8) {
        let rs: Vec<Vec<Xy>> = rings.iter().map(|r| r.iter().map(|q| self.xy(*q)).collect()).collect();
        let refs: Vec<&[Xy]> = rs.iter().map(Vec::as_slice).collect();
        self.canvas.fill(&refs, rgb, alpha);
    }

    pub fn disc(&mut self, at: Point, radius: Coord, min: f32, rgb: u32, alpha: u8) {
        let rgb = self.tint.color.unwrap_or(rgb);
        let r = self.len(radius).max(min);
        let c = self.xy(at);
        self.canvas.disc(c, r, rgb, alpha);
    }

    pub fn ring(&mut self, at: Point, radius: Coord, width: f32, rgb: u32) {
        let rgb = self.tint.color.unwrap_or(rgb);
        let r = self.len(radius);
        let c = self.xy(at);
        self.canvas.ring(c, r, width, rgb);
    }

    pub fn segments(&mut self, segs: &[(Point, Point)], width: f32, rgb: u32) {
        let rgb = self.tint.color.unwrap_or(rgb);
        let ps: Vec<[Xy; 2]> = segs.iter().map(|(a, b)| [self.xy(*a), self.xy(*b)]).collect();
        let refs: Vec<&[Xy]> = ps.iter().map(|p| if p[0] == p[1] { &p[..1] } else { &p[..] }).collect();
        self.canvas.stroke(&refs, false, width, rgb, 255);
    }

    /// `text` in a font `height` high (its size as Altium gives it, a line high: the em is
    /// [`sch::EM`] of it and capitals [`sch::CAP`] of the em, as in Arial) at `at`, `anchor` the
    /// fraction of its width and capital height that sits on `at` ((0, 0) bottom left, (0.5, 0.5)
    /// centre).
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, text: &str, at: Point, height: Coord, angle: f64, mirror: bool, anchor: (f64, f64), width: f32, rgb: u32) {
        self.text_sized(text, at, height, height, angle, mirror, anchor, width, rgb);
    }

    /// [`text`](Self::text) with each character `wide` wide, for condensed or stretched board text.
    #[allow(clippy::too_many_arguments)]
    pub fn text_sized(&mut self, text: &str, at: Point, height: Coord, wide: Coord, angle: f64, mirror: bool, anchor: (f64, f64), width: f32, rgb: u32) {
        if text.is_empty() {
            return;
        }
        let rgb = self.tint.color.unwrap_or(rgb);
        if wide != height {
            let segs = text_segments_sized(text, at, (height as f64 * sch::CAP * sch::EM).round() as Coord, (wide as f64 * sch::CAP * sch::EM).round() as Coord, angle, mirror, anchor);
            self.segments(&segs, width, rgb);
            return;
        }
        let at = self.raised(&coppercraft_model::pcb::TextFont::Stroke, at, height, angle, anchor);
        // Upright text on a page that is not seen from below goes in the font, readable as Altium
        // keeps it (turned half round when it would read upside down). `sy` only says whether the
        // canvas counts down (a picture) or up (a PDF page).
        if !mirror && self.sx > 0.0 {
            let (a, an) = if upside_down(angle) && !self.as_is { (angle - 180.0, (1.0 - anchor.0, 1.0 - anchor.1)) } else { (angle, anchor) };
            // A line at a time, one height apart.
            let drawn = text.lines().enumerate().all(|(i, line)| {
                let position = line_at(at, height, angle, a != angle, i, text.lines().count());
                self.canvas.font_text(line, self.xy(position), self.len(height) * sch::EM as f32, a as f32, (an.0 as f32, an.1 as f32), rgb)
            });
            if drawn {
                return;
            }
        }
        let segs = text_segments(text, at, (height as f64 * sch::CAP * sch::EM).round() as Coord, angle, mirror, anchor);
        self.segments(&segs, width, rgb);
    }
}

impl View<'_> {
    /// The baseline of text anchored at `at`: a descent above it when text stands on the bottom of
    /// its box ([`View::box_bottom`]).
    fn raised(&self, font: &coppercraft_model::pcb::TextFont, at: Point, height: Coord, angle: f64, anchor: (f64, f64)) -> Point {
        if !self.box_bottom || anchor.1 != 0.0 {
            return at;
        }
        at + pt(0, coppercraft_shapes::ttf::descent(font, height)).rotated(angle)
    }

    /// The net or pin name `l` in `font`, its overbar markup drawn as bars over the text.
    pub(super) fn name_in(&mut self, font: &coppercraft_model::pcb::TextFont, mut l: sch::LabelPlace, width: f32, rgb: u32) {
        let (text, bars) = sch::parse_overbar(&l.text);
        self.text_in(font, &text, l.at, l.size, l.angle, l.anchor, width, rgb);
        if bars.is_empty() {
            return;
        }
        l.text = text;
        l.at = self.raised(font, l.at, l.size, l.angle, l.anchor);
        let segs: Vec<_> = coppercraft_shapes::ttf::overbars(font, &l, &bars).into_iter().map(|[a, b]| (a, b)).collect();
        self.segments(&segs, self.len(look::overbar_w(l.size)).max(self.px(1.0)), rgb);
    }

    /// Place unmirrored schematic text in its named face. The default schematic font uses
    /// [`View::text`]. Canvases without font support draw the glyph outlines.
    #[allow(clippy::too_many_arguments)]
    pub fn text_in(&mut self, font: &coppercraft_model::pcb::TextFont, text: &str, at: Point, height: Coord, angle: f64, anchor: (f64, f64), width: f32, rgb: u32) {
        let coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } = font else {
            return self.text(text, at, height, angle, false, anchor, width, rgb);
        };
        let rgb = self.tint.color.unwrap_or(rgb);
        let at = self.raised(font, at, height, angle, anchor);
        if self.sx > 0.0 && self.sy > 0.0 {
            let turned = upside_down(angle) && !self.as_is;
            let style = pdf::Style::new(family, *bold, *italic);
            let face = coppercraft_shapes::ttf::face(family, *bold, *italic);
            let metrics = coppercraft_shapes::ttf::em_metrics(&face);
            let size = self.len(height) / (metrics.ascender - metrics.descender) as f32;
            let (upright, anchor) = if turned {
                (angle - 180.0, (1.0 - anchor.0, 1.0 - anchor.1))
            } else {
                (angle, anchor)
            };
            let anchor = (anchor.0 as f32, anchor.1 as f32);
            let count = text.lines().count();
            let mut lines = text.lines().enumerate();
            if let Some((_, first)) = lines.next()
                && self.canvas.styled_text(first, self.xy(line_at(at, height, angle, turned, 0, count)), size, upright as f32, anchor, rgb, &style)
            {
                for (index, line) in lines {
                    let position = line_at(at, height, angle, turned, index, count);
                    self.canvas.styled_text(line, self.xy(position), size, upright as f32, anchor, rgb, &style);
                }
                return;
            }
        }
        for poly in coppercraft_shapes::ttf::placed(text, family, *bold, *italic, height, at, angle, anchor) {
            let mut rings: Vec<&[Point]> = vec![&poly.outline];
            rings.extend(poly.holes.iter().map(Vec::as_slice));
            self.fill_plain(&rings, rgb, 255);
        }
    }
}

/// Where line `i` of `count` sits: one height apart below `at` for text written at `angle`. Text
/// turned half round to read upright takes the same places in the other order, so it still reads
/// from the top.
fn line_at(at: Point, height: Coord, angle: f64, turned: bool, i: usize, count: usize) -> Point {
    let i = if turned { count.saturating_sub(1 + i) } else { i };
    at + pt(0, -(i as i64) * height).rotated(angle)
}

pub(super) fn png_view(extent: Rect, size: u32, background: u32) -> Option<Pixmap> {
    let size = size.clamp(64, 4096) as f32;
    let (w, h) = (extent.width().max(1) as f32, extent.height().max(1) as f32);
    let scale = (size - 2.0 * MARGIN_PX) / w.max(h);
    let (pw, ph) = ((w * scale + 2.0 * MARGIN_PX).ceil(), (h * scale + 2.0 * MARGIN_PX).ceil());
    let mut pixmap = Pixmap::new(pw as u32, ph as u32)?;
    pixmap.fill(color(background, 255));
    Some(pixmap)
}

pub(super) fn encode(p: &Pixmap) -> Result<Vec<u8>, String> {
    p.encode_png().map_err(|e| format!("could not encode the picture: {e}"))
}

/// Text that would read upside down: its angle is in (90, 270].
pub fn upside_down(angle: f64) -> bool {
    let a = angle.rem_euclid(360.0);
    a > 90.0 && a <= 270.0
}

/// The stroke-font segments of `text` in document space: anchored, turned 180 degrees about its
/// own centre when it would read upside down, then rotated by `angle` about `at`.
pub fn text_segments(text: &str, at: Point, height: Coord, angle: f64, mirror: bool, anchor: (f64, f64)) -> Vec<(Point, Point)> {
    text_segments_sized(text, at, height, height, angle, mirror, anchor)
}

/// [`text_segments`] with each character `wide` wide.
pub fn text_segments_sized(text: &str, at: Point, height: Coord, wide: Coord, angle: f64, mirror: bool, anchor: (f64, f64)) -> Vec<(Point, Point)> {
    let strokes = coppercraft_shapes::font::strokes_sized(text, height, wide, mirror, false);
    let r: Rect = strokes.iter().flat_map(|(a, b)| [*a, *b]).collect();
    if r.is_empty() {
        return vec![];
    }
    let off = pt(-(r.min.x as f64 + anchor.0 * r.width() as f64).round() as Coord, -(anchor.1 * height as f64).round() as Coord);
    let mut segs: Vec<(Point, Point)> = strokes.into_iter().map(|(a, b)| (a + off, b + off)).collect();
    if upside_down(angle) {
        let c2 = r.min + r.max + off + off;
        segs = segs.into_iter().map(|(a, b)| (c2 - a, c2 - b)).collect();
    }
    segs.into_iter().map(|(a, b)| (at + a.rotated(angle), at + b.rotated(angle))).collect()
}

// ---- board
