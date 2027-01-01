//! What one frame may ask of the graphics card. egui-wgpu puts the vertices of a whole frame in one
//! buffer and its indices in another, and a buffer that is too small is doubled, so what is safe is
//! half of the largest buffer the device takes. A board view over its share is drawn coarse
//! ([`Coarse`]), and whatever a whole frame still has over the limit is left out ([`Guard`]).

use super::*;
use egui::Shape;
use egui::epaint::{ClippedShape, Vertex, WHITE_UV};
use std::sync::atomic::{AtomicU64, Ordering};

static LARGEST: AtomicU64 = AtomicU64::new(256 << 20);

/// The vertices one board view may take, about: more than a single board of 1,700 parts and 14
/// layers takes, so that only panels and the like are drawn coarse.
const VIEW: usize = 4_500_000;

/// The device's largest buffer, once it is known.
pub fn set_largest(bytes: u64) {
    LARGEST.store(bytes, Ordering::Relaxed);
}

/// See [`set_largest`].
pub(super) fn largest() -> usize {
    LARGEST.load(Ordering::Relaxed) as usize
}

/// The vertices and indices a frame may hold, with an eighth to spare.
pub fn room() -> (usize, usize) {
    let bytes = (LARGEST.load(Ordering::Relaxed) / 16 * 7) as usize;
    (bytes / size_of::<Vertex>(), bytes / size_of::<u32>())
}

/// About the vertices and indices `s` turns into, on the high side.
fn cost(s: &Shape, ppp: f32) -> (usize, usize) {
    let lines = |v: usize| (v, v * 5);
    match s {
        Shape::Noop | Shape::Callback(_) => (0, 0),
        Shape::Vec(v) => v.iter().map(|s| cost(s, ppp)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        Shape::Mesh(m) => (m.vertices.len(), m.indices.len()),
        Shape::Text(t) => (t.galley.num_vertices, t.galley.num_indices),
        // A small filled circle is a picture of a disc.
        Shape::Circle(c) if c.stroke.is_empty() && c.radius * ppp <= 32.0 => (4, 6),
        Shape::Circle(_) => lines(512),
        Shape::LineSegment { .. } => (8, 18),
        Shape::Path(p) => lines(p.points.len() * 8),
        Shape::Rect(r) => lines(if r.corner_radius == Default::default() { 16 } else { 200 }),
        _ => lines(512),
    }
}

/// The shapes of `s` with its groups opened up.
fn leaves(mut s: ClippedShape, out: &mut Vec<ClippedShape>) {
    match std::mem::replace(&mut s.shape, Shape::Noop) {
        Shape::Vec(v) => v.into_iter().for_each(|shape| leaves(ClippedShape { shape, ..s.clone() }, out)),
        shape => out.push(ClippedShape { shape, ..s }),
    }
}

/// Bring `shapes` within `room` by leaving out the smallest on screen; text stays. Says whether
/// anything went.
fn trim(shapes: &mut Vec<ClippedShape>, ppp: f32, room: (usize, usize)) -> bool {
    let (v, i) = shapes.iter().map(|s| cost(&s.shape, ppp)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    if v <= room.0 && i <= room.1 {
        return false;
    }
    let mut all = vec![];
    for s in std::mem::take(shapes) {
        leaves(s, &mut all);
    }
    let size = |s: &Shape| if matches!(s, Shape::Text(_)) { f32::INFINITY } else { s.visual_bounding_rect().size().max_elem() };
    let mut order: Vec<(f32, usize)> = all.iter().enumerate().map(|(n, s)| (size(&s.shape), n)).collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut keep = vec![false; all.len()];
    let mut left = room;
    for (_, n) in order {
        let (v, i) = cost(&all[n].shape, ppp);
        if v <= left.0 && i <= left.1 {
            (keep[n], left) = (true, (left.0 - v, left.1 - i));
        }
    }
    let mut keep = keep.into_iter();
    all.retain(|_| keep.next() == Some(true));
    *shapes = all;
    true
}

/// The last word on every frame: nothing over the limit goes to the graphics card.
#[derive(Default)]
pub struct Guard {
    note: Option<std::sync::Arc<egui::Galley>>,
}

impl egui::plugin::Plugin for Guard {
    fn debug_name(&self) -> &'static str {
        "frame size guard"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        // Laid out every time, so that its letters are in the atlas when it is wanted.
        let text = "Too much to draw in full: the smallest things are left out. Zoom in to see them.";
        self.note = Some(ui.painter().layout_no_wrap(text.into(), egui::FontId::proportional(14.0), Color32::WHITE));
    }

    fn output_hook(&mut self, _: &egui::Context, out: &mut egui::FullOutput) {
        let room = room();
        if !trim(&mut out.shapes, out.pixels_per_point, (room.0 - 1000, room.1 - 6000)) {
            return;
        }
        let Some(note) = self.note.clone() else { return };
        let Some(all) = out.shapes.iter().map(|s| s.clip_rect).reduce(egui::Rect::union) else { return };
        let at = pos2(all.center().x - note.size().x / 2.0, all.top() + 64.0);
        let back = Shape::rect_filled(egui::Rect::from_min_size(at, note.size()).expand(8.0), 4.0, Color32::from_black_alpha(0xD0));
        for shape in [back, Shape::galley(at, note, Color32::WHITE)] {
            out.shapes.push(ClippedShape { clip_rect: all, shape, transform_after_tessellation: Default::default() });
        }
    }
}

/// How a board view over its share is drawn: plain quads with no soft edges, without what is
/// smaller on screen than `tiny`, and, with `outlines`, pours as their outlines alone.
#[derive(Clone, Copy)]
pub(super) struct Coarse {
    tiny: f32,
    outlines: bool,
}

/// Vertices a primitive takes in full, about: measured on a real board. With no `xf`, at any zoom.
fn full(xf: Option<&Xf>, k: &pcb::Kind, tess: Option<&Tess>) -> usize {
    let points = tess.map_or(0, |t| t.pts.len());
    match k {
        // A line and its two round ends.
        pcb::Kind::Track { .. } => 16,
        pcb::Kind::Arc { .. } => points * 4,
        pcb::Kind::Via(_) => 4,
        pcb::Kind::Pad(_) => 9,
        pcb::Kind::Fill { .. } => 8,
        pcb::Kind::Text(t) if xf.is_some_and(|xf| xf.len(t.height) < 2.0) => 0,
        pcb::Kind::Text(t) if t.font.is_stroke() => points * 6,
        pcb::Kind::Region { .. } => (points * 2).max(16),
        pcb::Kind::Pour(_) => points + points / 8,
        _ => points.max(64),
    }
}

/// Vertices a primitive takes drawn coarse.
fn plain(xf: &Xf, k: &pcb::Kind, tess: Option<&Tess>, outlines: bool) -> usize {
    match k {
        pcb::Kind::Track { .. } | pcb::Kind::Pad(_) | pcb::Kind::Via(_) | pcb::Kind::Fill { .. } => 4,
        pcb::Kind::Pour(p) if outlines => p.outline.len(),
        pcb::Kind::Region { polygon, kind, .. } if outlines && coppercraft_render::is_copper_region(*kind) => polygon.outline.len(),
        _ => full(Some(xf), k, tess),
    }
}

/// Vertices a primitive takes at most, at any zoom.
pub(super) fn load(k: &pcb::Kind, tess: Option<&Tess>) -> usize {
    full(None, k, tess)
}

/// Whether a whole board, of that [`load`], is more than a view may take, so that each frame has to
/// count what it shows.
pub(super) fn heavy(load: usize) -> bool {
    load > VIEW
}

/// Text smaller than this is left out of a coarse view: it cannot be read.
const UNREAD: f32 = 6.0;

/// A primitive to be drawn, with its tessellation and the longer side of its bounds.
pub(super) type Shown<'a> = (&'a pcb::Kind, Option<&'a Tess>, Coord);

impl Coarse {
    /// How to draw `shown`: none while it fits in full.
    pub(super) fn of<'a>(xf: &Xf, shown: impl Iterator<Item = Shown<'a>> + Clone) -> Option<Self> {
        Self::within(xf, shown, VIEW)
    }

    fn within<'a>(xf: &Xf, shown: impl Iterator<Item = Shown<'a>> + Clone, share: usize) -> Option<Self> {
        if shown.clone().map(|(k, t, _)| full(Some(xf), k, t)).sum::<usize>() <= share {
            return None;
        }
        let pours = shown.clone().filter(|(k, ..)| matches!(k, pcb::Kind::Pour(_) | pcb::Kind::Region { .. }));
        let outlines = pours.map(|(k, t, _)| plain(xf, k, t, false)).sum::<usize>() > share / 2;
        // Vertices by size: under an eighth of a pixel, then in steps of the square root of 2.
        let mut sizes = [0usize; 32];
        for (k, t, across) in shown {
            let eighths = xf.len(across) * 8.0;
            let n = if eighths < 1.0 { 0 } else { ((2.0 * eighths.log2()) as usize + 1).min(31) };
            sizes[n] += plain(xf, k, t, outlines);
        }
        let (mut sum, mut from) = (0, sizes.len());
        while from > 0 && sum + sizes[from - 1] <= share {
            sum += sizes[from - 1];
            from -= 1;
        }
        let tiny = if from == 0 { 0.0 } else { 2f32.powf((from - 1) as f32 / 2.0) / 8.0 };
        Some(Self { tiny, outlines })
    }

    pub(super) fn leaves_out(self, xf: &Xf, k: &pcb::Kind, across: Coord) -> bool {
        match k {
            pcb::Kind::Text(t) if xf.len(t.height) < UNREAD => true,
            _ => xf.len(across) < self.tiny,
        }
    }

    /// [`board_draw::prim`], coarse.
    pub(super) fn prim(self, p: &mut Sink, xf: &Xf, k: &pcb::Kind, tess: Option<&Tess>, c: Color32, fade: f32) {
        let faded = c.gamma_multiply(fade);
        let metal = p.metal.gamma_multiply(fade);
        let line = |p: &mut Sink, a: Point, b: Point, width: Coord| {
            let (a, b) = (xf.p(a), xf.p(b));
            let half = xf.len(width).max(1.0) / 2.0;
            let along = if a == b { vec2(1.0, 0.0) } else { (b - a).normalized() } * half;
            let side = along.rot90();
            quad(&mut p.mesh, [a - along + side, b + along + side, b + along - side, a - along - side], faded);
        };
        let ring = |p: &mut Sink, pts: &[Point], c: Color32| {
            let flat: Vec<f64> = pts.iter().flat_map(|q| [q.x as f64, q.y as f64]).collect();
            let base = p.mesh.vertices.len() as u32;
            p.mesh.vertices.extend(pts.iter().map(|q| Vertex { pos: xf.p(*q), uv: WHITE_UV, color: c }));
            p.mesh.indices.extend(earcutr::earcut(&flat, &[], 2).unwrap_or_default().into_iter().map(|i| base + i as u32));
        };
        // A square of at least a pixel, turned by `angle`.
        let block = |p: &mut Sink, at: Point, w: Coord, h: Coord, angle: f64, c: Color32| {
            let rot = egui::emath::Rot2::from_angle(-(angle as f32).to_radians());
            let (hw, hh) = (xf.len(w).max(1.0) / 2.0, xf.len(h).max(1.0) / 2.0);
            quad(&mut p.mesh, [vec2(-hw, -hh), vec2(hw, -hh), vec2(hw, hh), vec2(-hw, hh)].map(|v| xf.p(at) + rot * v), c);
        };
        match k {
            pcb::Kind::Track { a, b, width, .. } => line(p, *a, *b, *width),
            pcb::Kind::Arc { width, .. } => tess.iter().for_each(|t| t.pts.windows(2).for_each(|w| line(p, w[0], w[1], *width))),
            pcb::Kind::Via(v) => block(p, v.at, v.diameter * 7 / 8, v.diameter * 7 / 8, 0.0, metal),
            pcb::Kind::Pad(pad) => {
                let col = if pad.layer == pcb::Layer::MultiLayer { metal } else { faded };
                block(p, pad.at, pad.size.x, pad.size.y, pad.angle, col);
            }
            pcb::Kind::Fill { a, b, angle, .. } => ring(p, &shape::fill_ring(*a, *b, *angle), faded),
            pcb::Kind::Pour(pour) if self.outlines => {
                let fill = p.pour_fill(faded);
                ring(p, &pour.outline, fill);
            }
            pcb::Kind::Region { polygon, kind, .. } if self.outlines && coppercraft_render::is_copper_region(*kind) => ring(p, &polygon.outline, faded),
            pcb::Kind::Pour(pour) => {
                let fill = p.pour_fill(faded);
                p.mesh(xf, fill, tess, || Tess::polygons(&pour.fill));
            }
            _ => board_draw::prim(p, xf, k, tess, c, fade),
        }
    }
}

fn quad(mesh: &mut egui::Mesh, corners: [Pos2; 4], color: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.vertices.extend(corners.map(|pos| Vertex { pos, uv: WHITE_UV, color }));
    mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    const MM: Coord = 1_000_000;

    /// A made-up board full of short tracks and vias, on a panel of `side` by `side` copies of it.
    fn panel(side: u32) -> pcb::Board {
        let mut s = coppercraft_engine::session();
        s.project.boards.push(pcb::Board { name: "Made up".into(), ..Default::default() }.into());
        s.run("pcb.outline.rect", serde_json::json!({"a": [0, 0], "b": ["100mm", "80mm"]})).unwrap();
        let items = &mut s.project.boards[0].items;
        for n in 0..5000 {
            let a = pt((2 + n % 96) * MM, (2 + n / 96 % 76) * MM);
            let kind = if n % 10 == 0 {
                pcb::Kind::Via(pcb::Via { at: a, diameter: MM / 2, hole: MM / 4, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() })
            } else {
                pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b: a + pt(MM * 3 / 4, MM / 2), width: MM / 5 }
            };
            items.push(pcb::Item { id: coppercraft_model::Id(1000 + n as u64), origin: None, net: None, kind }.into());
        }
        let made = s.run("pcb.panel.new", serde_json::json!({"board": 0, "rows": side, "cols": side})).unwrap();
        coppercraft_model::panel::shown(&s.project, made["board"].as_u64().unwrap() as usize).unwrap().into_owned()
    }

    /// The vertex and index bytes of a frame showing the whole of `b`, as egui-wgpu counts them.
    fn frame(b: &pcb::Board) -> (usize, usize) {
        let ctx = egui::Context::default();
        ctx.add_plugin(Guard::default());
        let mut cache = BoardCache::default();
        cache.update(0, b);
        let r: Rect = coppercraft_model::panel::ring(&b.outline).into_iter().collect();
        let zoom = (1500.0 * NM_PER_MIL / r.width() as f32).min(900.0 * NM_PER_MIL / r.height() as f32);
        let xf = Xf { screen: pos2(800.0, 500.0), centre: pos2(r.centre().x as f32 / NM_PER_MIL, r.centre().y as f32 / NM_PER_MIL), zoom };
        let looks = [LayerLook::new(pcb::Layer::Copper(0), Color32::RED, true), LayerLook::new(pcb::Layer::MultiLayer, Color32::GRAY, true)];
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| board_cached(ui.painter(), &xf, &mut cache, b, &looks, pcb::Layer::Copper(0), None));
        out.textures_delta.clear();
        ctx.tessellate(out.shapes, 2.0).iter().fold((0, 0), |sum, c| match &c.primitive {
            egui::epaint::Primitive::Mesh(m) => (sum.0 + m.vertices.len() * size_of::<Vertex>(), sum.1 + m.indices.len() * size_of::<u32>()),
            _ => sum,
        })
    }

    /// A panel of many copies stays well inside the largest buffer, and twice the copies do not
    /// make it much more (ticket 1285: in full it took more than the graphics card takes).
    #[test]
    fn a_panel_of_many_copies_fits_in_one_frame() {
        // Half of wgpu's usual largest buffer: a buffer that grows is doubled.
        let most = 128 << 20;
        for side in [10, 14] {
            let (vertex, index) = frame(&panel(side));
            assert!(vertex <= most && index <= most, "{side} x {side}: {vertex} and {index} bytes");
            // Little more than one view's share, however many the copies.
            assert!(vertex <= VIEW * size_of::<Vertex>() * 9 / 8, "{side} x {side}: {vertex} bytes");
        }
    }

    #[test]
    fn a_board_is_drawn_in_full_until_it_is_over_its_share() {
        let track = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(MM, 0), width: MM / 5 };
        let dot = pcb::Kind::Via(pcb::Via { at: pt(0, 0), diameter: MM / 20, hole: 0, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() });
        let xf = Xf { screen: Pos2::ZERO, centre: Pos2::ZERO, zoom: NM_PER_MIL / MM as f32 * 4.0 };
        let shown = [(&track, None, MM), (&dot, None, MM / 20)];
        assert!(Coarse::within(&xf, shown.into_iter(), 20).is_none());
        // Room for both as quads, then for the larger one alone.
        let both = Coarse::within(&xf, shown.into_iter(), 8).unwrap();
        assert!(!both.leaves_out(&xf, &dot, MM / 20));
        let one = Coarse::within(&xf, shown.into_iter(), 4).unwrap();
        assert!(one.leaves_out(&xf, &dot, MM / 20) && !one.leaves_out(&xf, &track, MM));
    }

    #[test]
    fn a_frame_over_the_limit_loses_its_smallest_shapes() {
        let dot = |r: f32| ClippedShape { clip_rect: egui::Rect::EVERYTHING, shape: Shape::circle_filled(Pos2::ZERO, r, Color32::RED), transform_after_tessellation: Default::default() };
        let group = ClippedShape { shape: Shape::Vec(vec![dot(1.0).shape, dot(9.0).shape, dot(2.0).shape, dot(8.0).shape]), ..dot(1.0) };
        let mut shapes = vec![group.clone()];
        assert!(!trim(&mut shapes, 1.0, (16, 24)) && shapes.len() == 1);
        assert!(trim(&mut shapes, 1.0, (8, 100)));
        let kept: Vec<f32> = shapes.iter().map(|s| s.shape.visual_bounding_rect().width()).collect();
        assert_eq!(kept, [18.0, 16.0], "the two largest, in the order they were drawn");
    }
}
