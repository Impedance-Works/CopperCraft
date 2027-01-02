use super::*;
use crate::{LayerLook, Owner, layer_color, palette};
use coppercraft_model::Id;
use egui::{Pos2, Vec2, vec2};
use image::RgbaImage;
use serde_json::json;
use std::collections::HashSet;

fn keep<'a>(c: &'a mut BoardCache, b: &pcb::Board) -> &'a mut Kept {
    if c.kept.is_none() {
        c.kept = Some(Kept::build(c, b).map(Box::new));
    }
    c.kept.as_mut().unwrap().as_mut().ok().unwrap()
}

/// What `kept` has for the graphics card is what `new`, built from nothing, has, in the colours too.
fn compare(kept: &mut Kept, new: &mut Kept, cache: &BoardCache, step: &str) {
    let of = |k: &Kept| {
        let mut of: Vec<String> = k.parts.iter().map(|p| format!("{:?}", p.0)).collect();
        of.sort();
        of
    };
    assert_eq!(of(kept), of(new), "{step}: parts");
    assert_eq!(kept.named, new.named, "{step}: names");
    let inks = Inks::new(Color32::RED, Color32::GRAY, (Color32::BLUE, Some(0.5)));
    for (of, new) in &mut new.parts {
        let part = kept.part(*of).unwrap();
        assert!(part.shapes == new.shapes, "{step}: shapes of {of:?}");
        let bytes = |p: &Part| [&p.marks, &p.points, &p.tris].map(|u| u.unsent().unwrap());
        assert!(bytes(part) == bytes(new), "{step}: bytes of {of:?}");
        assert!(part.chunks.iter().zip(&new.chunks).all(|(a, b)| a.0.union(b.0) == a.0 && a.1 <= b.1), "{step}: bounds of {of:?}");
        if matches!(of, Of::Layer(..)) {
            let lost = Arc::default();
            let ink = |p: &mut Part| {
                let (a, b) = p.ink(inks, &lost, |i| if cache.prims[i as usize].2.is_some() { 1.0 } else { 0.5 });
                [a, b].map(|u| u.unsent().unwrap())
            };
            assert!(ink(part) == ink(new), "{step}: colours of {of:?}");
        }
    }
}

/// [`compare`] for the caches themselves, putting together what is not there yet.
pub(crate) fn same_as_new(kept: &mut BoardCache, new: &mut BoardCache, b: &pcb::Board, step: &str) {
    keep(kept, b);
    let Some(Ok(mut k)) = kept.kept.take() else { panic!("{step}: does not fit") };
    compare(&mut k, keep(new, b), kept, step);
    kept.kept = Some(Ok(k));
}

/// The example board with a pour on both sides and one of everything else that is drawn.
fn example() -> coppercraft_engine::Session {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
    for layer in ["top", "bottom"] {
        s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": layer, "points": [["1mm", "1mm"], ["24mm", "1mm"], ["24mm", "14mm"], ["1mm", "14mm"]]})).unwrap();
    }
    s.run("pcb.place.text", json!({"board": 0, "layer": "top_overlay", "at": ["2mm", "12mm"], "text": "Rev A", "height": "1mm"})).unwrap();
    s.run("pcb.place.arc", json!({"board": 0, "layer": "top_overlay", "centre": ["20mm", "4mm"], "radius": "2mm", "start": 0, "end": 270, "width": "0.2mm"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": "top", "net": "GND", "points": [["3mm", "3mm"], ["6mm", "3mm"], ["8mm", "5mm"]], "width": "0.3mm"})).unwrap();
    s
}

/// `b` with slots, lying four ways.
fn slotted(b: &pcb::Board) -> pcb::Board {
    let mut b = b.clone();
    for (n, angle) in [0.0, 30.0, 90.0, 135.0].into_iter().enumerate() {
        let hole = pcb::Hole { diameter: 600_000, slot: Some(1_800_000), plated: true };
        let pad = pcb::Pad {
            name: n.to_string(), at: pt(4_000_000 + 4_000_000 * n as Coord, 7_500_000), angle, layer: pcb::Layer::MultiLayer, shape: pcb::PadShape::Round,
            size: pt(2_600_000, 1_400_000), bottom: None, mid: None, expansion: Default::default(), hole: Some(hole), net: None,
        };
        b.items.push(pcb::Item { id: Id(900_000 + n as u64), origin: None, net: None, kind: pcb::Kind::Pad(pad) }.into());
    }
    b
}

/// A slot is drilled from end to end, and a slot that turns or grows is sent again as it is now.
#[test]
fn a_slot_is_a_slot_on_the_graphics_card() {
    let mut b = slotted(&pcb::Board::default());
    let mut cache = BoardCache::build(1, &b);
    let holes = |c: &mut BoardCache, b: &pcb::Board| keep(c, b).part(Of::Holes(pcb::Layer::MultiLayer)).unwrap().shapes.marks.clone();
    let first = holes(&mut cache, &b)[0];
    assert_eq!((first.a, first.b, first.round), ([3_400_000, 7_500_000], [4_600_000, 7_500_000], 300_000.0));
    let pcb::Kind::Pad(pad) = &mut b.items[0].kind else { panic!() };
    (pad.angle, pad.hole.as_mut().unwrap().slot) = (90.0, Some(2_000_000));
    assert!(cache.update(2, &b) && cache.kept.is_some(), "put together again for one pad");
    let now = holes(&mut cache, &b)[0];
    assert_eq!((now.a, now.b), ([4_000_000, 6_800_000], [4_000_000, 8_200_000]));
}

/// The same picture, pixel for pixel, at the origin and 0.8 m from it, zoomed in and moved by parts
/// of a pixel: nothing shakes.
#[test]
fn nothing_shakes_far_from_the_origin() {
    let Some(mut card) = Card::new() else { return eprintln!("no graphics card here: nothing was compared") };
    let ctx = egui::Context::default();
    install(&ctx, FORMAT);
    let looks = [LayerLook::new(pcb::Layer::Copper(0), Color32::WHITE, true)];
    let away = 32_768.0; // mil, so that the centre of the view is exact in both places
    let board = |mil: f32| {
        let o = mil as Coord * crate::NM_PER_MIL as Coord;
        let track = |id, x, y| pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(o - 90_001, o + 7), b: pt(o + x, o + y), width: 25_003 } };
        pcb::Board { items: vec![track(1, 80_003, 40_009).into(), track(2, 10_001, -90_011).into()], ..Default::default() }
    };
    for step in 0..8 {
        let mut at = |mil: f32| {
            let (b, by) = (board(mil), step as f32 / 256.0);
            let (xf, mut cache) = (Xf { screen: Pos2::new(100.0, 100.0), centre: Pos2::new(mil + by, mil), zoom: 20.0 }, BoardCache::build(1, &b));
            card.picture(&ctx, vec2(200.0, 200.0), 2.0, |p| crate::board_cached(p, &xf, &mut cache, &b, &looks, pcb::Layer::Copper(0), None))
        };
        let (near, far) = (at(0.0), at(away));
        assert!(near.pixels().any(|p| p.0[0] > 200));
        assert_eq!(apart(&near, &far, 1), 0.0, "step {step}");
    }
}

/// Nothing holds on to a board's buffers once its cache is gone.
#[test]
fn a_closed_board_leaves_the_graphics_card() {
    let s = example();
    let b = &s.project.boards[0];
    let (ctx, looks, mut cache) = (egui::Context::default(), looks(b), BoardCache::build(1, b));
    install(&ctx, FORMAT);
    let xf = Xf { screen: Pos2::new(400.0, 300.0), centre: middle(b), zoom: 0.5 };
    let frame = |cache: Option<&mut BoardCache>| {
        let mut cache = cache;
        let mut out = ctx.run_ui(Default::default(), |ui| if let Some(c) = &mut cache { crate::board_cached(ui.painter(), &xf, c, b, &looks, pcb::Layer::Copper(0), None) });
        out.textures_delta.clear();
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    (0..3).for_each(|_| _ = frame(Some(&mut cache)));
    assert_eq!(frame(Some(&mut cache)), std::time::Duration::MAX, "a still board asks for another frame");
    assert!(cache.on_graphics_card() > 0);
    let held: Vec<_> = keep(&mut cache, b).parts.iter().flat_map(|p| [&p.1.marks, &p.1.points, &p.1.tris, &p.1.inked[0].marks].map(Arc::downgrade)).collect();
    assert!(held.iter().all(|u| u.strong_count() > 0));
    cache.leave_graphics_card();
    frame(None);
    assert!(held.iter().all(|u| u.strong_count() == 0));
    assert_eq!(cache.on_graphics_card(), 0);
}

#[test]
fn a_board_left_to_egui_says_why_until_it_is_gone() {
    let b = pcb::Board { items: vec![pcb::Item { id: Id(1), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(FURTHEST + 1_000, 0), width: 1_000 } }.into()], ..Default::default() };
    let (ctx, mut cache) = (egui::Context::default(), BoardCache::build(1, &b));
    install(&ctx, FORMAT);
    let xf = Xf { screen: Pos2::ZERO, centre: Pos2::ZERO, zoom: 0.1 };
    ctx.run_ui(Default::default(), |ui| crate::board_cached(ui.painter(), &xf, &mut cache, &b, &[], pcb::Layer::Copper(0), None)).textures_delta.clear();
    assert_eq!(plain(&ctx), Some(Plain::Far));
    (0..3).for_each(|_| ctx.run_ui(Default::default(), |_| ()).textures_delta.clear());
    assert_eq!(plain(&ctx), None);
    start(&ctx, None, false);
    assert_eq!(plain(&ctx), Some(Plain::NoCard));
}

#[test]
fn a_drag_sends_only_what_moved() {
    let mut s = example();
    let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id;
    let b = &s.project.boards[0];
    let mut cache = BoardCache::build(1, b);
    keep(&mut cache, b);
    let parts = |c: &BoardCache| -> Vec<(Of, *const Upload)> { c.kept.as_ref().unwrap().as_ref().ok().unwrap().parts.iter().map(|p| (p.0, Arc::as_ptr(&p.1.marks))).collect() };
    let before = parts(&cache);
    for p in &cache.kept.as_ref().unwrap().as_ref().ok().unwrap().parts {
        [&p.1.marks, &p.1.points, &p.1.tris].iter().for_each(|u| u.as_if_sent());
    }
    let p = s.preview("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": r1}], "dx": "1mm", "dy": "0mm", "mode": "ignore"})).unwrap();
    assert!(cache.update(2, &p.boards[0]));
    assert!(cache.kept.is_some(), "a drag put the whole board together again");
    assert_eq!(parts(&cache), before, "a drag makes no new buffers");
    let kept = cache.kept.as_ref().unwrap().as_ref().ok().unwrap();
    let (sent, all) = kept.parts.iter().fold((0, 0), |(sent, all), (_, p)| (sent + p.marks.waiting() + p.points.waiting() + p.tris.waiting(), all + p.shapes.bytes()));
    assert!(sent > 0 && sent < all / 4, "{sent} of {all} bytes");
}

#[test]
fn a_long_drag_of_something_not_drawn_does_not_pile_up() {
    let upload = Upload::new(&[0; 64], wgpu::BufferUsages::VERTEX, &Arc::default());
    upload.as_if_sent();
    (0..1000).for_each(|n: u32| upload.change(16, &n.to_le_bytes()));
    upload.change(32, &[1; 8]);
    assert_eq!(upload.waiting(), 12, "one entry for each place");
}

#[test]
fn a_still_view_makes_nothing_and_a_highlight_only_colours() {
    let s = example();
    let b = &s.project.boards[0];
    let mut cache = BoardCache::build(1, b);
    let ctx = egui::Context::default();
    install(&ctx, wgpu::TextureFormat::Bgra8Unorm);
    let looks = looks(b);
    let mut draw = |zoom: f32, lit: Option<pcb::NetId>| {
        let xf = Xf { screen: Pos2::new(400.0, 300.0), centre: middle(b), zoom };
        let mut out = ctx.run_ui(Default::default(), |ui| crate::board_cached(ui.painter(), &xf, &mut cache, b, &looks, pcb::Layer::Copper(0), lit));
        out.textures_delta.clear();
        let all = cache.kept.as_ref().unwrap().as_ref().ok().unwrap();
        let parts = all.parts.iter().map(|p| Arc::as_ptr(&p.1.marks)).collect::<Vec<_>>();
        let inks = all.parts.iter().flat_map(|p| p.1.inked.iter().map(|i| Arc::as_ptr(&i.marks))).collect::<HashSet<_>>();
        (parts, inks)
    };
    let net = b.items.iter().find_map(|i| i.net);
    assert!(net.is_some());
    let first = draw(0.5, None);
    assert_eq!(draw(3.0, None), first, "zooming makes nothing");
    let lit = draw(3.0, net);
    assert_eq!(lit.0, first.0, "a highlight makes no shapes");
    assert!(lit.1.len() > first.1.len());
    assert_eq!(draw(3.0, None).1, lit.1, "going back to what was shown colours nothing");
}

#[test]
fn a_board_too_far_out_or_too_big_is_left_to_egui() {
    let far = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(FURTHEST + 1_000, 0), width: 1_000 };
    let b = pcb::Board { items: vec![pcb::Item { id: Id(1), origin: None, net: None, kind: far }.into()], ..Default::default() };
    assert_eq!(Kept::build(&BoardCache::build(1, &b), &b).err(), Some(Plain::Far));
}

/// A board of one thing on the top copper.
fn only(kind: pcb::Kind) -> pcb::Board {
    pcb::Board { items: vec![pcb::Item { id: Id(1), origin: None, net: None, kind }.into()], ..Default::default() }
}

/// Why `cache` is left to egui once it is put together.
fn left(cache: &mut BoardCache, b: &pcb::Board) -> Option<Plain> {
    if cache.kept.is_none() {
        cache.kept = Some(Kept::build(cache, b).map(Box::new));
    }
    cache.kept.as_ref().unwrap().as_ref().err().copied()
}

#[test]
fn an_edit_too_far_out_goes_to_egui_and_comes_back() {
    let track = |x| only(pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(x, 0), b: pt(x + 1_000_000, 0), width: 200_000 });
    // All of these arcs pass near the origin: only the middle of the circle moves out.
    let arc = |r| only(pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc: coppercraft_model::geom::Arc { centre: pt(r, 0), radius: r, start: 180.0, sweep: 0.001 }, width: 200_000 });
    // The pad stays where it is: only the ends of its slot go out.
    let hole = |long| {
        let mut b = slotted(&pcb::Board::default());
        let pcb::Kind::Pad(pad) = &mut b.items[0].kind else { panic!() };
        pad.hole.as_mut().unwrap().slot = Some(long);
        b
    };
    let s = example();
    let part = |x: Coord| {
        let mut b = pcb::Board::clone(&s.project.boards[0]);
        let c = b.components.iter_mut().next().unwrap();
        let body = pcb::Body { model: None, layer: pcb::Layer::Mechanical(1), outline: vec![pt(x, 0), pt(x + 1_000_000, 0), pt(x, 1_000_000)], standoff: 0, height: 0, params: vec![], placement: None, file: String::new(), origin: None };
        c.footprint.bodies = vec![body];
        b
    };
    for (what, near, far) in [("track", track(0), track(FURTHEST + 1_000)), ("arc", arc(1_000_000), arc(3 * FURTHEST)), ("hole", hole(1_800_000), hole(3 * FURTHEST)), ("body", part(0), part(2 * FURTHEST))] {
        assert_eq!(left(&mut BoardCache::build(1, &far), &far), Some(Plain::Far), "{what}: built far out");
        let mut cache = BoardCache::build(1, &near);
        assert_eq!(left(&mut cache, &near), None, "{what}");
        assert!(cache.update(2, &far));
        assert_eq!(left(&mut cache, &far), Some(Plain::Far), "{what}: moved far out");
        assert!(cache.update(3, &near));
        assert_eq!(left(&mut cache, &near), None, "{what}: moved back");
        same_as_new(&mut cache, &mut BoardCache::build(1, &near), &near, what);
    }
}

/// The board was kept while every pad was the same on both sides.
#[test]
fn a_pad_given_another_shape_below_shows_it_from_below() {
    let mut b = slotted(&pcb::Board::default());
    let (ctx, looks) = (egui::Context::default(), [LayerLook::new(pcb::Layer::MultiLayer, Color32::WHITE, true)]);
    install(&ctx, FORMAT);
    let xf = Xf { screen: Pos2::ZERO, centre: Pos2::ZERO, zoom: 1.0 };
    let show = |cache: &mut BoardCache, b: &pcb::Board, active| ctx.run_ui(Default::default(), |ui| crate::board_cached(ui.painter(), &xf, cache, b, &looks, active, None)).textures_delta.clear();
    let mut cache = BoardCache::build(1, &b);
    show(&mut cache, &b, pcb::Layer::Copper(0));
    let pcb::Kind::Pad(pad) = &mut b.items[0].kind else { panic!() };
    pad.bottom = Some((pcb::PadShape::Rect, pt(1_400_000, 1_400_000)));
    assert!(cache.update(2, &b) && cache.kept.is_some());
    let mut new = BoardCache::build(1, &b);
    for (step, active) in [("below", pcb::Layer::Copper(1)), ("above", pcb::Layer::Copper(0))] {
        show(&mut cache, &b, active);
        show(&mut new, &b, active);
        assert_eq!(cache.side == PadSide::Bottom, step == "below");
        new.kept = None;
        same_as_new(&mut cache, &mut new, &b, step);
    }
}

/// A note two metres long does not send the board to egui, and what is far out is where it belongs.
#[test]
fn a_track_four_metres_long_is_drawn_to_its_ends() {
    let end = 2_100_000_000;
    let long = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(-end, 0), b: pt(end, 0), width: 1_000_000 };
    let b = pcb::Board { items: vec![pcb::Item { id: Id(1), origin: None, net: None, kind: long }.into()], ..Default::default() };
    let mut cache = BoardCache::build(1, &b);
    assert!(Kept::build(&cache, &b).is_ok());
    let Some(mut card) = Card::new() else { return eprintln!("no graphics card here: nothing was drawn") };
    let ctx = egui::Context::default();
    install(&ctx, FORMAT);
    let looks = [LayerLook::new(pcb::Layer::Copper(0), Color32::WHITE, true)];
    for side in [-1.0, 1.0] {
        // Ten pixels to a millimetre, the end of the track in the middle.
        let xf = Xf { screen: Pos2::new(100.0, 100.0), centre: Pos2::new(side * end as f32 / crate::NM_PER_MIL, 0.0), zoom: 0.254 };
        let drawn = card.picture(&ctx, vec2(200.0, 200.0), 1.0, |p| crate::board_cached(p, &xf, &mut cache, &b, &looks, pcb::Layer::Copper(0), None));
        let lit = |x: f32, y: u32| drawn.get_pixel((100.0 + side * x) as u32, y).0[0] > 100;
        assert!(lit(-50.0, 100) && !lit(50.0, 100) && !lit(-50.0, 90) && !lit(-50.0, 110), "at {side}");
    }
}

/// A dot drawn as a circle as wide as it is round is full, at its middle too; a ring keeps its hole.
#[test]
fn a_dot_drawn_as_a_circle_is_full() {
    let Some(mut card) = Card::new() else { return eprintln!("no graphics card here: nothing was drawn") };
    let ctx = egui::Context::default();
    install(&ctx, FORMAT);
    let looks = [LayerLook::new(pcb::Layer::Copper(0), Color32::WHITE, true)];
    for (width, middle) in [(1_000_000, 255), (400_000, 0)] {
        let arc = coppercraft_model::geom::Arc { centre: pt(0, 0), radius: 500_000, start: 0.0, sweep: 360.0 };
        let dot = pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc, width };
        let b = pcb::Board { items: vec![pcb::Item { id: Id(1), origin: None, net: None, kind: dot }.into()], ..Default::default() };
        let mut cache = BoardCache::build(1, &b);
        // Forty pixels to a millimetre, the middle of the dot in the middle of a pixel.
        let xf = Xf { screen: Pos2::new(50.5, 50.5), centre: Pos2::ZERO, zoom: 1.016 };
        let drawn = card.picture(&ctx, vec2(100.0, 100.0), 1.0, |p| crate::board_cached(p, &xf, &mut cache, &b, &looks, pcb::Layer::Copper(0), None));
        let at = |x: u32| drawn.get_pixel(x, 50).0[0];
        assert_eq!((at(50), at(70), at(99)), (middle, 255, 0), "{width} nm wide");
    }
}

fn middle(b: &pcb::Board) -> Pos2 {
    let edge: Bounds = coppercraft_render::board_shape(b).iter().flat_map(|p| p.outline.iter().copied()).collect();
    let mil = |v: Coord| v as f32 / crate::NM_PER_MIL;
    Pos2::new(mil((edge.min.x + edge.max.x) / 2), mil((edge.min.y + edge.max.y) / 2))
}

fn looks(b: &pcb::Board) -> Vec<LayerLook> {
    let cache = BoardCache::build(0, b);
    let mut layers: Vec<pcb::Layer> = cache.layers.iter().map(|l| l.0).collect();
    layers.sort();
    layers.into_iter().map(|l| LayerLook::new(l, layer_color(l, 2), true)).collect()
}

/// A graphics card drawing into a picture.
struct Card {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: egui_wgpu::Renderer,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Card {
    /// None on a computer without one.
    fn new() -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        Self::of(&adapter)
    }

    /// With the limits the app's window asks for.
    fn of(adapter: &wgpu::Adapter) -> Option<Self> {
        let gl = adapter.get_info().backend == wgpu::Backend::Gl;
        let limits = if gl { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::default() };
        let asked = wgpu::DeviceDescriptor { required_limits: wgpu::Limits { max_texture_dimension_2d: 8192, ..limits }, ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&asked)).ok()?;
        let renderer = egui_wgpu::Renderer::new(&device, FORMAT, Default::default());
        Some(Self { device, queue, renderer })
    }

    /// Run `test` with each driver of this computer, OpenGL and those without a graphics card too.
    fn each(test: impl Fn(Self) + Sync) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        if all.is_empty() {
            eprintln!("no graphics card here: nothing was compared");
        }
        for adapter in all {
            let info = adapter.get_info();
            let Some(card) = Self::of(&adapter) else {
                eprintln!("not tried, it gives no device: {} ({:?}, {:?})", info.name, info.backend, info.device_type);
                continue;
            };
            eprintln!("on {} ({:?}, {:?})", info.name, info.backend, info.device_type);
            // Laid out names are kept by thread, and belong to one card.
            std::thread::scope(|s| s.spawn(|| test(card)).join()).unwrap_or_else(|e| std::panic::resume_unwind(e));
        }
    }

    /// What `paint` draws in a window of `size` points.
    fn picture(&mut self, ctx: &egui::Context, size: Vec2, scale: f32, paint: impl FnMut(&egui::Painter)) -> RgbaImage {
        let mut paint = paint;
        let info = egui::ViewportInfo { native_pixels_per_point: Some(scale), ..Default::default() };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)), viewports: [(egui::ViewportId::ROOT, info)].into_iter().collect(), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| paint(ui.painter()));
        for (id, deltas) in &out.textures_delta.set {
            deltas.iter().for_each(|d| self.renderer.update_texture(&self.device, &self.queue, *id, d));
        }
        let jobs = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        out.textures_delta.clear();
        let [width, height] = [size.x, size.y].map(|v| (v * scale) as u32);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [width, height], pixels_per_point: scale };
        let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let target = self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: extent, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT, usage, view_formats: &[] });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut commands = self.renderer.update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &screen);
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &target.create_view(&Default::default()), resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store }, depth_slice: None })],
            ..Default::default()
        });
        self.renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let bytes = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: u64::from(row * height), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &bytes, layout }, extent);
        commands.push(encoder.finish());
        self.queue.submit(commands);
        bytes.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        self.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let all = bytes.slice(..).get_mapped_range().unwrap();
        let rows: Vec<u8> = all.chunks(row as usize).flat_map(|r| &r[..width as usize * 4]).copied().collect();
        RgbaImage::from_raw(width, height, rows).unwrap()
    }
}

/// How many of 10,000 pixels are further apart than `most` (of 255) in any colour.
fn apart(a: &RgbaImage, b: &RgbaImage, most: u8) -> f64 {
    let far = a.pixels().zip(b.pixels()).filter(|(a, b)| (0..3).any(|i| a.0[i].abs_diff(b.0[i]) > most)).count();
    far as f64 * 1e4 / f64::from(a.width() * a.height())
}

/// Both ways of drawing give the same picture but for the softness of edges: at any zoom and screen,
/// with a net standing out, layers dimmed, from below.
#[test]
fn the_graphics_card_draws_what_egui_draws() {
    let Some(card) = Card::new() else { return eprintln!("no graphics card here: nothing was compared") };
    same_picture(card);
}

/// By hand, as it takes minutes: what the three tests of pictures do on the usual one.
#[test]
#[ignore = "takes minutes; run it after a change to how boards are drawn"]
fn every_graphics_driver_draws_what_egui_draws() {
    Card::each(same_picture);
    Card::each(same_shapes);
    Card::each(same_after_edits);
}

/// Whether `paint` gives the same picture with egui and, when told so, on the graphics card.
fn alike(card: &mut Card, ctx: &egui::Context, (size, scale): (Vec2, f32), name: &str, mut paint: impl FnMut(&egui::Painter, bool)) -> bool {
    let [egui, ours] = [false, true].map(|on_card| card.picture(ctx, size, scale, |p| {
        p.rect_filled(p.clip_rect(), 0.0, palette().board());
        paint(p, on_card);
    }));
    let (edges, far) = (apart(&egui, &ours, 40), apart(&egui, &ours, 120));
    eprintln!("{name}: {edges:.1} and {far:.1} of 10,000 pixels");
    if let Some(to) = std::env::var_os("BOARD_PICTURES") {
        egui.save(std::path::Path::new(&to).join(format!("{name}-egui.png"))).unwrap();
        ours.save(std::path::Path::new(&to).join(format!("{name}-card.png"))).unwrap();
    }
    edges <= 60.0 && far <= 5.0
}

/// Pads of each shape, square and turned by 37 degrees, and arcs of one degree, close up. The square
/// pads have their edges on whole pixels, where only the graphics card would otherwise put them, and
/// egui gets dots for the round ends it leaves off an arc.
#[test]
fn turned_pads_octagons_and_short_arcs_are_what_egui_draws() {
    let Some(card) = Card::new() else { return eprintln!("no graphics card here: nothing was compared") };
    same_shapes(card);
}

fn same_shapes(mut card: Card) {
    let layer = pcb::Layer::Copper(0);
    let pad = |shape, angle| pcb::Kind::Pad(pcb::Pad {
        name: String::new(), at: pt(0, 0), angle, layer, shape, size: pt(80 * 25_400, 40 * 25_400),
        bottom: None, mid: None, expansion: Default::default(), hole: None, net: None,
    });
    let arc = |radius: Coord, start, width| pcb::Kind::Arc { layer, arc: coppercraft_model::geom::Arc { centre: pt(-radius, 0), radius, start, sweep: 1.0 }, width };
    let ends = |k: &pcb::Kind| match k {
        pcb::Kind::Arc { arc, width, .. } => [arc.start, arc.start + arc.sweep].map(|a| {
            let (sin, cos) = a.to_radians().sin_cos();
            let r = arc.radius as f64;
            let pcb::Kind::Pad(dot) = pad(pcb::PadShape::Round, 0.0) else { unreachable!() };
            pcb::Kind::Pad(pcb::Pad { at: arc.centre + pt((r * cos).round() as Coord, (r * sin).round() as Coord), size: pt(*width, *width), ..dot })
        }).to_vec(),
        _ => vec![],
    };
    let mut all = vec![("arc-long", arc(50_000_000, -0.5, 200_000)), ("arc-dot", arc(1_000_000, -0.5, 200_000)), ("arc-turned", arc(50_000_000, 0.0, 600_000))];
    for (name, shape) in [("round", pcb::PadShape::Round), ("rect", pcb::PadShape::Rect), ("roundrect", pcb::PadShape::RoundRect(25)), ("octagon", pcb::PadShape::Octagon)] {
        all.extend([0.0, 37.0].map(|angle| (name, pad(shape, angle))));
    }
    let ctx = egui::Context::default();
    install(&ctx, FORMAT);
    let looks = [LayerLook::new(layer, Color32::WHITE, true)];
    let mut wrong = vec![];
    for (n, (name, kind)) in all.into_iter().enumerate() {
        let (mut plain, b) = (only(kind.clone()), only(kind));
        plain.items.extend(ends(&b.items[0].kind).into_iter().zip(2..).map(|(kind, id)| pcb::Item { id: Id(id), origin: None, net: None, kind }.into()));
        let mut cache = BoardCache::build(1, &b);
        for (zoom, scale) in [(0.3, 1.0), (3.0, 1.0), (3.0, 2.0)] {
            let xf = Xf { screen: Pos2::new(150.0, 150.0), centre: Pos2::ZERO, zoom };
            let name = format!("{name}-{n}-{zoom}-at-{scale}");
            if !alike(&mut card, &ctx, (vec2(300.0, 300.0), scale), &name, |p, on_card| {
                if on_card {
                    crate::board_cached(p, &xf, &mut cache, &b, &looks, layer, None);
                } else {
                    crate::board(p, &xf, &plain, &looks, layer, None);
                }
            }) {
                wrong.push(name);
            }
        }
    }
    assert!(wrong.is_empty(), "look at these with BOARD_PICTURES=<a folder>: {wrong:?}");
}

fn same_picture(mut card: Card) {
    let b = &slotted(&example().project.boards[0]);
    let net = b.items.iter().find_map(|i| i.net);
    let size = vec2(800.0, 600.0);
    // One for both: laid out names are kept from one picture to the next.
    let ctx = egui::Context::default();
    install(&ctx, FORMAT);
    let mut wrong = vec![];
    for scale in [1.0, 2.0] {
        for (view, zoom) in [0.05, 0.4, 1.0, 4.0, 20.0].into_iter().enumerate() {
            for (how, active, lit, dim) in [("plain", pcb::Layer::Copper(0), None, 1.0), ("net", pcb::Layer::Copper(0), net, 1.0), ("below", pcb::Layer::Copper(31), None, 0.4)] {
                let mut looks = looks(b);
                looks.iter_mut().filter(|l| l.layer != active).for_each(|l| l.dim = dim);
                let xf = Xf { screen: Pos2::new(401.3, 299.6), centre: middle(b) + vec2(1.37, -2.11), zoom };
                let mut cache = BoardCache::build(1, b);
                let name = format!("{how}-{view}-at-{scale}");
                if !alike(&mut card, &ctx, (size, scale), &name, |p, on_card| {
                    if on_card {
                        crate::board_cached(p, &xf, &mut cache, b, &looks, active, lit);
                    } else {
                        crate::board(p, &xf, b, &looks, active, lit);
                    }
                }) {
                    wrong.push(name);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "look at these with BOARD_PICTURES=<a folder>: {wrong:?}");
}

/// Two boards side by side, one edited with a frame drawn after each edit, so only what changed is
/// sent: each picture is, pixel for pixel, the one drawn from nothing.
#[test]
fn after_an_edit_the_picture_is_the_one_drawn_from_nothing() {
    let Some(card) = Card::new() else { return eprintln!("no graphics card here: nothing was compared") };
    same_after_edits(card);
}

fn same_after_edits(mut card: Card) {
    let mut s = example();
    let beside = slotted(&s.project.boards[0]);
    let (mut kept, mut other) = (BoardCache::build(0, &s.project.boards[0]), BoardCache::build(0, &beside));
    let ctx = egui::Context::default();
    install(&ctx, FORMAT);
    let net = beside.items.iter().find_map(|i| i.net);
    let part = |s: &coppercraft_engine::Session, name: &str| json!([{"in": "board", "board": 0, "id": s.project.boards[0].components.iter().find(|c| c.designator == name).unwrap().id}]);
    let (r1, d1) = (part(&s, "R1"), part(&s, "D1"));
    let mut frame = 0;
    let mut check = |b: &pcb::Board, step: &str| {
        frame += 1;
        if !kept.update(frame, b) {
            kept = BoardCache::build(frame, b);
        }
        for lit in [None, net] {
            let mut draw = |one: &mut BoardCache, two: &mut BoardCache| {
                card.picture(&ctx, vec2(1000.0, 400.0), 1.0, |p| {
                    for (n, (cache, b)) in [(&mut *one, b), (&mut *two, &beside)].into_iter().enumerate() {
                        let pane = egui::Rect::from_min_size(Pos2::new(500.0 * n as f32, 0.0), vec2(490.0, 400.0));
                        let xf = Xf { screen: pane.center(), centre: middle(b), zoom: 0.45 };
                        crate::board_cached(&p.with_clip_rect(pane), &xf, cache, b, &looks(b), pcb::Layer::Copper(0), lit);
                    }
                })
            };
            let ours = draw(&mut kept, &mut other);
            let new = draw( &mut BoardCache::build(0, b), &mut BoardCache::build(0, &beside));
            let wrong = apart(&ours, &new, 0);
            if let (true, Some(to)) = (wrong > 0.0, std::env::var_os("BOARD_PICTURES")) {
                ours.save(std::path::Path::new(&to).join("edited-kept.png")).unwrap();
                new.save(std::path::Path::new(&to).join("edited-new.png")).unwrap();
            }
            assert_eq!(wrong, 0.0, "{step}, net {lit:?}: of 10,000 pixels");
        }
        assert!(matches!(kept.kept, Some(Ok(_))), "{step}: not on the graphics card");
    };
    check(&s.project.boards[0], "start");
    for dx in ["1mm", "2mm", "3mm"] {
        let p = s.preview("pcb.drag", json!({"items": r1, "dx": dx, "dy": "1mm", "mode": "ignore"})).unwrap();
        check(&p.boards[0], "drag");
    }
    check(&s.project.boards[0], "Esc");
    s.run("pcb.drag", json!({"items": r1, "dx": "3mm", "dy": "1mm", "mode": "ignore"})).unwrap();
    check(&s.project.boards[0], "drop");
    s.run("edit.delete", json!({"items": d1})).unwrap();
    check(&s.project.boards[0], "delete");
    s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["13mm", "7mm"], "bottom": true})).unwrap();
    check(&s.project.boards[0], "a part to the bottom");
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    check(&s.project.boards[0], "repour");
    while s.undo().is_some_and(|_| !s.project.boards.is_empty() && s.project.boards[0].components.len() > 1) {
        check(&s.project.boards[0], "undo");
    }
    while s.redo().is_some() {
        check(&s.project.boards[0], "redo");
    }
}

/// After the graphics card was lost, the board is there again a frame later.
#[test]
fn a_new_graphics_card_gets_the_board_again() {
    let (Some(mut first), Some(mut second)) = (Card::new(), Card::new()) else { return eprintln!("no graphics card here: nothing was tried") };
    let s = example();
    let b = &s.project.boards[0];
    let (looks, mut cache) = (looks(b), BoardCache::build(1, b));
    let xf = Xf { screen: Pos2::new(200.0, 150.0), centre: middle(b), zoom: 0.4 };
    let mut draw = |card: &mut Card, times: usize| {
        let ctx = egui::Context::default();
        install(&ctx, FORMAT);
        (0..times).map(|_| card.picture(&ctx, vec2(400.0, 300.0), 1.0, |p| crate::board_cached(p, &xf, &mut cache, b, &looks, pcb::Layer::Copper(0), None))).last().unwrap()
    };
    let before = draw(&mut first, 1);
    assert_eq!(apart(&before, &draw(&mut second, 2), 0), 0.0);
    assert!(before.pixels().any(|p| p.0[0] > 100));
}

/// A highlight of parts as the app makes one.
#[test]
fn the_same_highlight_keeps_its_number() {
    let s = example();
    let b = &s.project.boards[0];
    let mut cache = BoardCache::build(1, b);
    let owners: HashSet<Owner> = cache.owners.iter().take(3).copied().collect();
    let kept = keep(&mut cache, b);
    let (all, some) = (Lit { net: None, ids: None, rest: 0.2 }, Lit { net: None, ids: Some(&owners), rest: 0.2 });
    let (a, b) = (kept.highlight(&all), kept.highlight(&some));
    assert_ne!(a, b);
    assert_eq!((kept.highlight(&all), kept.highlight(&some)), (a, b));
}
