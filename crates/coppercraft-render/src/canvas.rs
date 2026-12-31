//! What drawings go onto: the Canvas trait for pixel pictures and PDF pages.

use super::*;

pub(super) type Xy = (f32, f32);

/// Something to draw on, in its own units: pixels (Y down) or PDF points (Y up).
pub trait Canvas {
    fn stroke(&mut self, paths: &[&[Xy]], close: bool, width: f32, rgb: u32, alpha: u8);
    fn fill(&mut self, rings: &[&[Xy]], rgb: u32, alpha: u8);
    fn disc(&mut self, c: Xy, r: f32, rgb: u32, alpha: u8);
    fn ring(&mut self, c: Xy, r: f32, width: f32, rgb: u32);
    /// The thinnest line worth drawing.
    fn hairline(&self) -> f32;
    /// `s` in a real font (Helvetica, which Arial matches width for width) `size` high, turned
    /// `angle` degrees anticlockwise, `anchor` the fraction of its width and capital height on
    /// `at`. `false` when the canvas has no font, and the stroke font is drawn instead.
    fn font_text(&mut self, _s: &str, _at: Xy, _size: f32, _angle: f32, _anchor: (f32, f32), _rgb: u32) -> bool {
        false
    }

    /// Everything drawn from here on belongs to the named layer (a PDF reader can hide it);
    /// `None` is the page itself.
    fn layer(&mut self, _name: Option<&'static str>) {}

    /// Place searchable text in a named face when the canvas supports it.
    #[allow(clippy::too_many_arguments)]
    fn styled_text(&mut self, _s: &str, _at: Xy, _size: f32, _angle: f32, _anchor: (f32, f32), _rgb: u32, _style: &pdf::Style) -> bool {
        false
    }

    /// A PNG picture filling the box `lo`..`hi` (each canvas's own up is the picture's up), or
    /// fitted inside it when `keep_aspect`. `false` when the canvas draws no pictures.
    fn image(&mut self, _png: &[u8], _lo: Xy, _hi: Xy, _keep_aspect: bool) -> bool {
        false
    }
}

/// The project's pictures by hash (`Project::images`).
pub type Images = std::collections::BTreeMap<String, Vec<u8>>;

pub(super) fn color(rgb: u32, alpha: u8) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, alpha)
}

fn paint(rgb: u32, alpha: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(rgb, alpha));
    p.anti_alias = true;
    p
}

pub(super) fn sk_path(paths: &[&[Xy]], close: bool) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    for p in paths {
        for (i, (x, y)) in p.iter().enumerate() {
            if i == 0 { pb.move_to(*x, *y) } else { pb.line_to(*x, *y) }
        }
        if p.len() == 1 {
            // A dot: a zero-length segment that round caps make visible.
            pb.line_to(p[0].0 + 0.01, p[0].1);
        }
        if close && p.len() > 1 {
            pb.close();
        }
    }
    pb.finish()
}

impl Canvas for Pixmap {
    /// Text in the bundled Arial-metric face, as the sheet editor and Altium draw it.
    fn font_text(&mut self, s: &str, at: Xy, size: f32, angle: f32, anchor: (f32, f32), rgb: u32) -> bool {
        const FACE: &str = "Liberation Sans";
        // Outlines in thousandths of a pixel, Y up, around `at`.
        let m = coppercraft_shapes::ttf::em_metrics(&coppercraft_shapes::ttf::face(FACE, false, false));
        let cell = (f64::from(size) * (m.ascender - m.descender) * 1000.0).round() as Coord;
        for poly in coppercraft_shapes::ttf::placed(s, FACE, false, false, cell, pt(0, 0), f64::from(angle), (f64::from(anchor.0), f64::from(anchor.1))) {
            let rings: Vec<Vec<Xy>> = std::iter::once(&poly.outline).chain(&poly.holes).map(|r| r.iter().map(|p| (at.0 + p.x as f32 / 1000.0, at.1 - p.y as f32 / 1000.0)).collect()).collect();
            Canvas::fill(self, &rings.iter().map(Vec::as_slice).collect::<Vec<_>>(), rgb, 255);
        }
        true
    }
    fn stroke(&mut self, paths: &[&[Xy]], close: bool, width: f32, rgb: u32, alpha: u8) {
        let Some(path) = sk_path(paths, close) else { return };
        let stroke = Stroke { width: width.max(0.75), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        self.stroke_path(&path, &paint(rgb, alpha), &stroke, Transform::identity(), None);
    }
    fn fill(&mut self, rings: &[&[Xy]], rgb: u32, alpha: u8) {
        let rings: Vec<&[Xy]> = rings.iter().copied().filter(|r| r.len() >= 3).collect();
        if let Some(path) = sk_path(&rings, true) {
            self.fill_path(&path, &paint(rgb, alpha), FillRule::EvenOdd, Transform::identity(), None);
        }
    }
    fn disc(&mut self, (x, y): Xy, r: f32, rgb: u32, alpha: u8) {
        if let Some(path) = PathBuilder::from_circle(x, y, r) {
            self.fill_path(&path, &paint(rgb, alpha), FillRule::Winding, Transform::identity(), None);
        }
    }
    fn ring(&mut self, (x, y): Xy, r: f32, width: f32, rgb: u32) {
        if let Some(path) = PathBuilder::from_circle(x, y, r.max(1.0)) {
            let stroke = Stroke { width: width.max(0.75), ..Stroke::default() };
            self.stroke_path(&path, &paint(rgb, 255), &stroke, Transform::identity(), None);
        }
    }
    fn hairline(&self) -> f32 {
        0.75
    }
    fn image(&mut self, png: &[u8], lo: Xy, hi: Xy, keep_aspect: bool) -> bool {
        let Ok(pic) = Pixmap::decode_png(png) else { return false };
        let (bw, bh) = ((hi.0 - lo.0).abs(), (hi.1 - lo.1).abs());
        let (pw, ph) = (pic.width() as f32, pic.height() as f32);
        let (mut sx, mut sy) = (bw / pw, bh / ph);
        if keep_aspect {
            sx = sx.min(sy);
            sy = sx;
        }
        let (x, y) = (lo.0.min(hi.0) + (bw - pw * sx) / 2.0, lo.1.min(hi.1) + (bh - ph * sy) / 2.0);
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        self.draw_pixmap(0, 0, pic.as_ref(), &paint, Transform::from_row(sx, 0.0, 0.0, sy, x, y), None);
        true
    }
}

impl Canvas for pdf::Page {
    fn stroke(&mut self, paths: &[&[Xy]], close: bool, width: f32, rgb: u32, alpha: u8) {
        pdf::Page::stroke(self, paths, close, width.max(0.15), rgb, alpha);
    }
    fn fill(&mut self, rings: &[&[Xy]], rgb: u32, alpha: u8) {
        pdf::Page::fill(self, rings, rgb, alpha);
    }
    fn disc(&mut self, c: Xy, r: f32, rgb: u32, alpha: u8) {
        pdf::Page::disc(self, c, r, rgb, alpha);
    }
    fn ring(&mut self, c: Xy, r: f32, width: f32, rgb: u32) {
        pdf::Page::ring(self, c, r, width.max(0.15), rgb);
    }
    fn hairline(&self) -> f32 {
        0.15
    }
    fn font_text(&mut self, s: &str, at: Xy, size: f32, angle: f32, anchor: (f32, f32), rgb: u32) -> bool {
        self.text_turned(at, size, s, rgb, angle, anchor);
        true
    }

    fn layer(&mut self, name: Option<&'static str>) {
        pdf::Page::layer(self, name);
    }

    fn image(&mut self, png: &[u8], lo: Xy, hi: Xy, keep_aspect: bool) -> bool {
        self.png_box(png, (lo.0.min(hi.0), lo.1.min(hi.1)), ((hi.0 - lo.0).abs(), (hi.1 - lo.1).abs()), keep_aspect)
    }

    fn styled_text(&mut self, s: &str, at: Xy, size: f32, angle: f32, anchor: (f32, f32), rgb: u32, style: &pdf::Style) -> bool {
        self.text_turned_in(at, size, s, rgb, style, angle, anchor);
        true
    }
}
