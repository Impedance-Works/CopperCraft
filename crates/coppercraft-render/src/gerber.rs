//! Pictures of fabrication files as they were read back ([`coppercraft_gerber::read`]), for the Gerber
//! preview: each layer is drawn on its own so clear (LPC) objects erase only that layer, then laid
//! over the picture in its colour.

use coppercraft_gerber::read::{Geom, Kind, Layer, Side};
use coppercraft_model::geom::{Point, Rect};
use tiny_skia::{BlendMode, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

/// Where nanometres land in pixels: `x = ox ± scale * x`, `y = oy - scale * y` (Y up in the files,
/// down on screen). `mirror` looks from below, as the bottom view does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Px {
    /// Pixels per nanometre.
    pub scale: f64,
    pub ox: f64,
    pub oy: f64,
    pub mirror: bool,
}

impl Px {
    /// `extent` fitted and centred in a `w` by `h` picture with `margin` pixels all round.
    pub fn fit(extent: Rect, w: u32, h: u32, margin: f32, mirror: bool) -> Px {
        let (ew, eh) = (extent.width().max(1) as f64, extent.height().max(1) as f64);
        let m = f64::from(margin);
        let scale = ((f64::from(w) - 2.0 * m) / ew).min((f64::from(h) - 2.0 * m) / eh).max(1e-12);
        Px::centred(extent.centre(), scale, w, h, mirror)
    }

    /// `centre` in the middle of a `w` by `h` picture at `scale` pixels per nanometre.
    pub fn centred(centre: Point, scale: f64, w: u32, h: u32, mirror: bool) -> Px {
        let sx = if mirror { -scale } else { scale };
        Px { scale, ox: f64::from(w) / 2.0 - centre.x as f64 * sx, oy: f64::from(h) / 2.0 + centre.y as f64 * scale, mirror }
    }

    pub fn xy(&self, p: Point) -> (f32, f32) {
        let sx = if self.mirror { -self.scale } else { self.scale };
        ((self.ox + p.x as f64 * sx) as f32, (self.oy - p.y as f64 * self.scale) as f32)
    }

    /// The board point under pixel `(x, y)`.
    pub fn point(&self, x: f32, y: f32) -> Point {
        let sx = if self.mirror { -self.scale } else { self.scale };
        coppercraft_model::geom::pt(((f64::from(x) - self.ox) / sx).round() as i64, ((self.oy - f64::from(y)) / self.scale).round() as i64)
    }
}

/// A layer's colour in the preview, after Altium's: top copper red, bottom blue, inner layers in
/// turn, mask purple, paste grey, legend yellow, holes light grey, the profile magenta.
pub fn colour(l: &Layer) -> u32 {
    match (l.kind, l.side) {
        (Kind::Copper, Side::Top) => 0xFF0000,
        (Kind::Copper, Side::Bottom) => 0x0000FF,
        (Kind::Copper, _) => [0xBC8E00, 0x70DBFA, 0x00CC66, 0x9966FF][l.copper.unwrap_or(2) as usize % 4],
        (Kind::Mask, Side::Bottom) => 0xFF00FF,
        (Kind::Mask, _) => 0x800080,
        (Kind::Paste, Side::Bottom) => 0x800000,
        (Kind::Paste, _) => 0x808080,
        (Kind::Legend, Side::Bottom) => 0x808000,
        (Kind::Legend, _) => 0xFFFF00,
        (Kind::Drill, _) => 0xE6E6E6,
        (Kind::Profile, _) => 0xFF00FF,
        (Kind::Other, _) => 0x00C0C0,
    }
}

/// How opaque a layer is laid on: mask and paste half, so the copper under them shows.
pub fn alpha(l: &Layer) -> u8 {
    match l.kind {
        Kind::Mask | Kind::Paste => 140,
        Kind::Copper => 220,
        _ => 255,
    }
}

fn path(pts: &[Point], px: &Px, close: bool) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    for (i, p) in pts.iter().enumerate() {
        let (x, y) = px.xy(*p);
        if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
    if pts.len() == 1 {
        let (x, y) = px.xy(pts[0]);
        pb.line_to(x + 0.01, y);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

/// One layer alone, opaque, on a clear `w` by `h` picture. `min_w` is the least diameter in
/// pixels any object is drawn at; 0 keeps tiny holes faint rather than enlarging them.
pub(crate) fn layer_alone(w: u32, h: u32, l: &Layer, px: &Px, rgb: u32, min_w: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let mut dark = Paint::default();
    dark.set_color_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255);
    dark.anti_alias = true;
    let mut clear = dark.clone();
    clear.blend_mode = BlendMode::Clear;
    let id = Transform::identity();
    for o in &l.objs {
        let paint = if o.clear { &clear } else { &dark };
        match &o.geom {
            Geom::Disc { at, d } => {
                let (x, y) = px.xy(*at);
                if let Some(c) = PathBuilder::from_circle(x, y, ((*d as f64 * px.scale / 2.0) as f32).max(min_w / 2.0)) {
                    pm.fill_path(&c, paint, FillRule::Winding, id, None);
                }
            }
            Geom::Stroke { width, pts } => {
                if let Some(p) = path(pts, px, false) {
                    let s = Stroke { width: ((*width as f64 * px.scale) as f32).max(min_w * 0.75), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
                    pm.stroke_path(&p, paint, &s, id, None);
                }
            }
            Geom::Poly(pts) => {
                if pts.len() >= 3
                    && let Some(p) = path(pts, px, true)
                {
                    pm.fill_path(&p, paint, FillRule::Winding, id, None);
                }
            }
        }
    }
    Some(pm)
}

/// Lay `l` over `pm` in `rgb` at `alpha`.
pub fn draw_layer(pm: &mut Pixmap, l: &Layer, px: &Px, rgb: u32, alpha: u8) {
    if let Some(one) = layer_alone(pm.width(), pm.height(), l, px, rgb, 1.0) {
        let paint = PixmapPaint { opacity: f32::from(alpha) / 255.0, ..PixmapPaint::default() };
        pm.draw_pixmap(0, 0, one.as_ref(), &paint, Transform::identity(), None);
    }
}

/// A `w` by `h` picture of `layers`, first drawn first, each in its colour and opacity.
pub fn picture(layers: &[(&Layer, u32, u8)], px: &Px, w: u32, h: u32, background: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    pm.fill(tiny_skia::Color::from_rgba8((background >> 16) as u8, (background >> 8) as u8, background as u8, 255));
    for (l, rgb, a) in layers {
        draw_layer(&mut pm, l, px, *rgb, *a);
    }
    Some(pm)
}

/// The area `l` covers, in square millimetres, measured at `px_per_mm` over `extent`: what a
/// check compares against the board the files came from.
pub fn area_mm2(l: &Layer, extent: Rect, px_per_mm: f64) -> f64 {
    let scale = px_per_mm / 1e6;
    let (w, h) = ((extent.width() as f64 * scale).ceil() as u32 + 4, (extent.height() as f64 * scale).ceil() as u32 + 4);
    let px = Px::centred(extent.centre(), scale, w, h, false);
    layer_alone(w, h, l, &px, 0xFFFFFF, 1.0).map_or(0.0, |pm| covered(&pm) as f64 / (px_per_mm * px_per_mm))
}

/// A clear `w` by `h` picture, for drawing on with [`crate::View`].
pub fn blank(w: u32, h: u32) -> Option<Pixmap> {
    Pixmap::new(w.max(1), h.max(1))
}

/// Pixels at least half covered.
pub fn covered(pm: &Pixmap) -> usize {
    pm.pixels().iter().filter(|p| p.alpha() >= 128).count()
}

/// All the layers' extent together, the profile's alone when there is one.
pub fn extent(layers: &[Layer]) -> Rect {
    let profile = layers.iter().filter(|l| l.kind == Kind::Profile).fold(Rect::EMPTY, |r, l| r.union(l.extent()));
    if !profile.is_empty() {
        return profile;
    }
    layers.iter().fold(Rect::EMPTY, |r, l| r.union(l.extent()))
}
