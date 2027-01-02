//! Drawing a board: layer colours, placed primitives, outline, hatching.

use super::*;

/// Altium's default layer colours.
pub fn layer_color(l: pcb::Layer, copper: usize) -> u32 {
    use pcb::Layer::*;
    match l {
        Copper(0) => 0xFF0000,
        Copper(n) if n as usize + 1 == copper => 0x0000FF,
        Copper(n) => [0xBC8E00, 0x70DBFA, 0x00CC66, 0x9966FF][n as usize % 4],
        Plane(_) => 0x008000,
        TopOverlay => 0xFFFF00,
        BottomOverlay => 0x808000,
        TopPaste => 0x808080,
        BottomPaste => 0x800000,
        TopSolder => 0x800080,
        BottomSolder | Mechanical(_) | KeepOut => 0xFF00FF,
        DrillGuide => 0x800000,
        DrillDrawing => 0xFF002A,
        MultiLayer => 0xC0C0C0,
    }
}

/// Paint order: bottom side first, the top overlay last.
fn layer_rank(l: pcb::Layer) -> i32 {
    use pcb::Layer::*;
    match l {
        BottomOverlay | BottomPaste | BottomSolder | Mechanical(16) => 0,
        Plane(n) => 1 + n as i32,
        Copper(n) => 40 - (n as i32).min(30),
        MultiLayer => 50,
        TopSolder | TopPaste => 51,
        TopOverlay => 52,
        _ => 53,
    }
}

/// The layers drawn when the caller names none: everything but mask and paste, which would
/// cover the copper, and the layers the board itself hides.
fn shown_by_default(l: pcb::Layer) -> bool {
    !matches!(l, pcb::Layer::TopSolder | pcb::Layer::BottomSolder | pcb::Layer::TopPaste | pcb::Layer::BottomPaste)
}

pub fn layer_of(k: &pcb::Kind) -> pcb::Layer {
    match k {
        pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } | pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => *layer,
        pcb::Kind::Via(_) => pcb::Layer::MultiLayer,
        pcb::Kind::Pad(p) => p.layer,
        pcb::Kind::Text(t) => t.layer,
        pcb::Kind::Pour(p) => p.layer,
        pcb::Kind::Dimension(d) => d.layer,
    }
}

/// A footprint's primitive placed in board space (bottom-side parts on the swapped layers), its
/// pads not yet swapped between sides.
pub fn placed_kind(c: &pcb::Component, k: &pcb::Kind, flip: Flip) -> pcb::Kind {
    let pl = c.placement.xf();
    let side = |l: pcb::Layer| if pl.mirror { l.other_side(flip) } else { l };
    let mut k = k.clone();
    match &mut k {
        pcb::Kind::Track { layer, a, b, .. } => (*layer, *a, *b) = (side(*layer), pl.apply(*a), pl.apply(*b)),
        pcb::Kind::Fill { layer, a, b, angle } => {
            *layer = side(*layer);
            coppercraft_model::outline::place_fill(a, b, angle, &pl);
        }
        pcb::Kind::Arc { layer, arc, .. } => {
            *layer = side(*layer);
            let s = pl.apply(arc.start_point());
            arc.centre = pl.apply(arc.centre);
            arc.start = ((s.y - arc.centre.y) as f64).atan2((s.x - arc.centre.x) as f64).to_degrees();
            if pl.mirror {
                arc.sweep = -arc.sweep;
            }
        }
        pcb::Kind::Pad(pad) => {
            pad.layer = side(pad.layer);
            pad.at = pl.apply(pad.at);
            pad.angle = pl.angle(pad.angle);
        }
        pcb::Kind::Via(v) => *v = pcb::Via { at: pl.apply(v.at), ..if pl.mirror { v.flipped(side) } else { v.clone() } },
        pcb::Kind::Text(t) => *t = pcb::Text { layer: side(t.layer), ..coppercraft_shapes::Place::of(c).text(t) },
        pcb::Kind::Region { layer, polygon, .. } => {
            *layer = side(*layer);
            polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|q| *q = pl.apply(*q));
        }
        pcb::Kind::Pour(_) => {}
        pcb::Kind::Dimension(d) => {
            d.layer = side(d.layer);
            d.transform(&pl);
        }
    }
    k
}

/// A footprint's primitives placed in board space (bottom-side parts on the swapped layers).
pub fn placed(c: &pcb::Component, flip: impl Into<Flip>) -> Vec<pcb::Kind> {
    let flip = flip.into();
    let mirror = c.placement.mirror;
    c.footprint.items.iter().map(|i| {
        let mut k = placed_kind(c, &i.kind, flip);
        if let pcb::Kind::Pad(pad) = &mut k && mirror {
            pad.swap_sides();
        }
        k
    }).collect()
}

/// Every primitive on the board in board space, footprints included.
pub fn primitives(b: &pcb::Board) -> Vec<pcb::Kind> {
    let flip = b.flip();
    // Dimensions as the lines and text they draw.
    let mut out: Vec<pcb::Kind> = b.items.iter().flat_map(|i| if let pcb::Kind::Dimension(d) = &i.kind { d.shapes() } else { vec![i.kind.clone()] }).collect();
    out.extend(coppercraft_shapes::table::board_kinds(b));
    for c in &b.components {
        out.extend(placed(c, flip));
    }
    out
}

pub fn outline_points(b: &pcb::Board) -> Vec<Point> {
    panel::ring(&b.outline)
}

/// The board's cutouts as point rings, those in footprints included.
pub fn cutout_points(b: &pcb::Board) -> Vec<Vec<Point>> {
    b.cutouts.iter().map(|c| panel::ring(c)).chain(coppercraft_shapes::cutouts(b)).filter(|r| r.len() > 2).collect()
}

/// The board itself: its outline less its cutouts, one polygon per piece. Nothing without an outline.
pub fn board_shape(b: &pcb::Board) -> Vec<Polygon> {
    let outline = outline_points(b);
    if outline.len() > 2 { coppercraft_shapes::less(outline, &cutout_points(b)) } else { vec![] }
}

/// A pad's outline in board space.
pub fn pad_outline(at: Point, angle: f64, shape: pcb::PadShape, size: Point) -> Vec<Point> {
    pad_ring(at, angle, shape, size, Corners::Inside(8))
}

/// A footprint's pads and lines on the board.
pub fn footprint_box(c: &pcb::Component) -> Rect {
    let mut r = Rect::new(c.placement.at, c.placement.at);
    for i in &c.footprint.items {
        match &i.kind {
            pcb::Kind::Pad(p) => {
                let half = p.size.x.max(p.size.y) / 2;
                r = r.union(Rect::new(c.placement.apply(p.at), c.placement.apply(p.at)).inflate(half));
            }
            pcb::Kind::Track { a, b, .. } => {
                r.add(c.placement.apply(*a));
                r.add(c.placement.apply(*b));
            }
            _ => {}
        }
    }
    r
}

/// The corners of a board text's box. Outline fonts use their ink.
fn text_corners(t: &pcb::Text) -> [Point; 4] {
    if !t.font.is_stroke() {
        let r: Rect = coppercraft_shapes::font::board_outline(t).iter().flat_map(|p| p.outline.iter().copied()).collect();
        if !r.is_empty() {
            return [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
        }
    }
    let wide = if t.font.is_stroke() { coppercraft_model::stroke_font::width_spaced(&t.text, t.wide(), t.font.altium_spacing()) as f64 } else { t.wide() as f64 * t.text.chars().count() as f64 };
    let len = wide * if t.mirror { -1.0 } else { 1.0 };
    let (s, c) = t.angle.to_radians().sin_cos();
    let along = coppercraft_model::geom::pt((len * c).round() as i64, (len * s).round() as i64);
    let above = |h: i64| coppercraft_model::geom::pt((-(h as f64) * s).round() as i64, (h as f64 * c).round() as i64);
    let (up, low) = (above(t.height), above(if t.font.is_stroke() { -coppercraft_model::stroke_font::depth(&t.text, t.height) } else { 0 }));
    [t.at + low, t.at + along + low, t.at + up, t.at + along + up]
}

/// The area a board drawing covers: its outline plus its parts, free objects and text, and its tables.
pub fn board_extent(b: &pcb::Board) -> Rect {
    let mut r: Rect = outline_points(b).into_iter().collect();
    for c in &b.components {
        let fb = footprint_box(c);
        if fb.is_empty() {
            r.add(c.placement.at);
        } else {
            r.add(fb.min);
            r.add(fb.max);
        }
    }
    // Free objects and text (dimensions and notes reach past the board), and the drill and layer
    // stack tables.
    let tables = coppercraft_shapes::table::board_kinds(b);
    for k in b.items.iter().map(|i| &i.kind).chain(&tables) {
        match k {
            pcb::Kind::Text(t) => text_corners(t).into_iter().for_each(|p| r.add(p)),
            // Only the poured copper is drawn, and a pour is often laid out wider than the board.
            pcb::Kind::Pour(p) if !p.fill.is_empty() => p.fill.iter().flat_map(|f| &f.outline).for_each(|p| r.add(*p)),
            _ => coppercraft_model::outline::item_rings(k, 0).iter().flatten().flatten().for_each(|p| r.add(*p)),
        }
    }
    r
}

/// The area of the board itself: its outline, or all that is on it when it has none.
pub fn outline_extent(b: &pcb::Board) -> Rect {
    let r: Rect = outline_points(b).into_iter().collect();
    if r.is_empty() { board_extent(b) } else { r }
}

/// Which layers to draw: `None` for the default set.
pub fn board_png(b: &pcb::Board, layers: Option<&[pcb::Layer]>, size: u32) -> Result<Vec<u8>, String> {
    let extent = board_extent(b);
    if extent.is_empty() {
        return Err("the board is empty: give it an outline (pcb.outline.rect) or place something first".into());
    }
    let extent = extent.inflate(1_000_000);
    let mut pm = png_view(extent, size, 0x2B2B2B).ok_or("picture too large")?;
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let mut v = View::fit(&mut pm, extent, (MARGIN_PX, MARGIN_PX, w - 2.0 * MARGIN_PX, h - 2.0 * MARGIN_PX), true, false);
    draw_board(&mut v, b, layers);
    encode(&pm)
}

/// The board's layers as the editor shows them: the board black with its cutouts open, layers in Altium's colours.
pub fn draw_board(v: &mut View, b: &pcb::Board, layers: Option<&[pcb::Layer]>) {
    let copper = b.stack.copper_count().max(2);
    let shape: Vec<Vec<Vec<Point>>> = board_shape(b).into_iter().map(coppercraft_shapes::rings).collect();
    let prims = primitives(b);
    for piece in &shape {
        v.fill(&piece.iter().map(Vec::as_slice).collect::<Vec<_>>(), 0x000000, 255);
    }
    let shown = |l: pcb::Layer| match layers {
        Some(ls) => ls.contains(&l) || (l == pcb::Layer::MultiLayer && ls.iter().any(|x| x.is_copper())),
        None => shown_by_default(l) && b.options.as_ref().is_none_or(|o| !o.hidden_layers.contains(&l)),
    };
    let mut order: Vec<pcb::Layer> = prims.iter().map(layer_of).collect();
    order.sort_by_key(|l| layer_rank(*l));
    order.dedup();
    for layer in order.into_iter().filter(|l| shown(*l)) {
        let col = layer_color(layer, copper);
        let alpha = if layer.is_copper() { 220 } else { 255 };
        for k in prims.iter().filter(|k| layer_of(k) == layer) {
            draw_board_prim(v, k, col, alpha);
        }
    }
    // Holes last, so they read through every layer.
    for k in &prims {
        match k {
            pcb::Kind::Pad(p) if shown(p.layer) => {
                if let Some(h) = &p.hole {
                    let (a, b) = coppercraft_shapes::hole_ends(p.at, p.angle, h);
                    if a == b {
                        v.disc(p.at, h.diameter / 2, 1.0, 0x1A1A1A, 255);
                    } else {
                        v.polyline(&[a, b], v.len(h.diameter).max(1.0), 0x1A1A1A, 255, false);
                    }
                }
            }
            pcb::Kind::Via(via) if shown(pcb::Layer::MultiLayer) => v.disc(via.at, via.hole / 2, 1.0, 0x1A1A1A, 255),
            _ => {}
        }
    }
    for ring in shape.iter().flatten() {
        v.polyline(ring, 1.5, 0xFFFF00, 255, true);
    }
}

/// Whether a region is copper, drawn solid. Cutouts and keepouts are outlined and hatched.
pub fn is_copper_region(kind: pcb::RegionKind) -> bool {
    matches!(kind, pcb::RegionKind::Copper | pcb::RegionKind::Teardrop)
}

/// How opaque the hatch lines of a cutout or keepout are.
pub const HATCH_ALPHA: u8 = 110;

/// The distance between hatch lines: a quarter of the region's narrower side, kept between
/// 0.25 mm and 1 mm, so a small cutout still shows some and a large one is not crowded.
pub fn hatch_pitch(polygon: &Polygon) -> i64 {
    let r: Rect = polygon.outline.iter().copied().collect();
    if r.is_empty() { 250_000 } else { ((r.max.x - r.min.x).min(r.max.y - r.min.y) / 4).clamp(250_000, 1_000_000) }
}

/// The 45 degree hatch of a region, as pairs of end points, clipped to its outline and holes.
pub fn hatch(polygon: &Polygon) -> Vec<Point> {
    // Lines of constant x - y; `step` apart is `hatch_pitch` measured square to them.
    let step = hatch_pitch(polygon) as f64 * std::f64::consts::SQRT_2;
    let mut crossings: std::collections::BTreeMap<i64, Vec<f64>> = Default::default();
    for ring in std::iter::once(&polygon.outline).chain(&polygon.holes).filter(|r| r.len() > 2) {
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            let (va, vb) = ((a.x - a.y) as f64, (b.x - b.y) as f64);
            let (ua, ub) = ((a.x + a.y) as f64, (b.x + b.y) as f64);
            // Half open, so a corner on a line counts once.
            let (lo, hi) = (va.min(vb), va.max(vb));
            let mut k = (lo / step).ceil() as i64;
            while (k as f64 * step) < hi {
                let t = (k as f64 * step - va) / (vb - va);
                crossings.entry(k).or_default().push(ua + (ub - ua) * t);
                k += 1;
            }
        }
    }
    let mut out = vec![];
    for (k, mut u) in crossings {
        u.sort_by(f64::total_cmp);
        let v = k as f64 * step;
        let at = |u: f64| pt(((u + v) / 2.0).round() as i64, ((u - v) / 2.0).round() as i64);
        for pair in u.chunks_exact(2) {
            out.extend([at(pair[0]), at(pair[1])]);
        }
    }
    out
}

pub fn draw_board_prim(v: &mut View, k: &pcb::Kind, col: u32, alpha: u8) {
    match k {
        pcb::Kind::Track { a, b, width, .. } => {
            let w = v.len(*width);
            v.polyline(&[*a, *b], w, col, alpha, false);
        }
        pcb::Kind::Arc { arc, width, .. } => {
            let w = v.len(*width);
            v.polyline(&arc.flatten(5_000), w, col, alpha, false);
        }
        pcb::Kind::Via(via) => v.disc(via.at, via.diameter / 2, 1.5, col, alpha),
        pcb::Kind::Pad(p) => {
            let col = if p.layer == pcb::Layer::MultiLayer { 0xC0C0C0 } else { col };
            let ring = pad_outline(p.at, p.angle, p.shape, p.size);
            v.fill(&[&ring], col, alpha);
        }
        pcb::Kind::Fill { a, b, angle, .. } => {
            let c = pt((a.x + b.x) / 2, (a.y + b.y) / 2);
            let size = pt((b.x - a.x).abs(), (b.y - a.y).abs());
            let ring = pad_outline(c, *angle, pcb::PadShape::Rect, size);
            v.fill(&[&ring], col, alpha);
        }
        pcb::Kind::Region { polygon, kind, .. } => {
            let mut rings: Vec<&[Point]> = vec![&polygon.outline];
            rings.extend(polygon.holes.iter().map(Vec::as_slice));
            if is_copper_region(*kind) {
                v.fill(&rings, col, alpha);
            } else {
                // A cutout or keepout is an area without copper: its edge and a light hatch, so
                // what lies under it still shows.
                let w = v.canvas.hairline();
                for ring in rings {
                    v.polyline(ring, w, col, alpha, true);
                }
                for line in hatch(polygon).chunks_exact(2) {
                    v.polyline(line, w, col, alpha.min(HATCH_ALPHA), false);
                }
            }
        }
        pcb::Kind::Pour(p) => {
            if p.fill.is_empty() {
                v.polyline(&p.outline, 1.0, col, 160, true);
            }
            for poly in &p.fill {
                let mut rings: Vec<&[Point]> = vec![&poly.outline];
                rings.extend(poly.holes.iter().map(Vec::as_slice));
                v.fill(&rings, col, alpha);
            }
        }
        pcb::Kind::Text(t) if !t.font.is_stroke() => {
            for poly in coppercraft_shapes::font::board_outline(t) {
                let mut rings: Vec<&[Point]> = vec![&poly.outline];
                rings.extend(poly.holes.iter().map(Vec::as_slice));
                v.fill(&rings, col, alpha);
            }
        }
        pcb::Kind::Text(t) => {
            let w = v.len(t.stroke);
            v.segments(&coppercraft_shapes::font::board_text(t), w, col);
        }
        pcb::Kind::Dimension(d) => d.shapes().iter().for_each(|s| draw_board_prim(v, s, col, alpha)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_extent_without_an_outline_holds_its_free_text() {
        let text = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(5_000_000, 2_000_000), text: "NOTE".into(), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        let item = pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Text(text.clone()) };
        let board = pcb::Board { items: vec![item].into_iter().map(Into::into).collect(), ..Default::default() };
        let extent = board_extent(&board);
        let strokes = coppercraft_shapes::font::board_text(&text);
        assert!(!strokes.is_empty());
        assert!(strokes.into_iter().flat_map(|(a, b)| [a, b]).all(|p| extent.contains(p)), "{extent:?} must hold the free text");
    }

    #[test]
    fn board_extent_holds_a_baseline_true_type_text() {
        let font = pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
        let text = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(0, 0), text: "g".into(), height: 10_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font, text_box: None, on_baseline: true };
        let item = pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Text(text.clone()) };
        let board = pcb::Board { items: vec![item].into_iter().map(Into::into).collect(), ..Default::default() };
        let extent = board_extent(&board);
        let ink: Rect = coppercraft_shapes::font::board_outline(&text).iter().flat_map(|p| p.outline.iter().copied()).collect();
        assert!(extent.min.x <= ink.min.x && extent.max.x >= ink.max.x && extent.min.y <= ink.min.y && extent.max.y >= ink.max.y, "{extent:?} must hold {ink:?}");
    }

    #[test]
    fn board_extent_without_an_outline_holds_every_free_object() {
        let item = |kind| pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind };
        let board = |kind| pcb::Board { items: vec![item(kind)].into_iter().map(Into::into).collect(), ..Default::default() };
        let square = |x, y| Polygon::new(vec![pt(x, y), pt(x + 2_000_000, y), pt(x + 2_000_000, y + 2_000_000), pt(x, y + 2_000_000)]);
        let arc = coppercraft_model::geom::Arc { centre: pt(0, 0), radius: 5_000_000, start: 0.0, sweep: 90.0 };
        let pour = |fill: Vec<Polygon>| pcb::Pour { name: "P".into(), layer: pcb::Layer::TopOverlay, outline: square(1_000_000, 1_000_000).outline, net: None, order: 0, remove_islands: true, settings: Default::default(), fill: fill.into(), poured: 0 };
        let cases = [
            ("fill", pcb::Kind::Fill { layer: pcb::Layer::TopOverlay, a: pt(1_000_000, 2_000_000), b: pt(5_000_000, 4_000_000), angle: 0.0 }, pt(5_000_000, 4_000_000)),
            ("arc", pcb::Kind::Arc { layer: pcb::Layer::TopOverlay, arc, width: 200_000 }, pt(0, 5_000_000)),
            ("region", pcb::Kind::Region { layer: pcb::Layer::TopOverlay, polygon: square(1_000_000, 1_000_000), kind: pcb::RegionKind::Copper }, pt(3_000_000, 3_000_000)),
            ("pour", pcb::Kind::Pour(pour(vec![square(2_000_000, 2_000_000)])), pt(4_000_000, 4_000_000)),
            ("via", pcb::Kind::Via(pcb::Via { at: pt(4_000_000, 5_000_000), diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() }), pt(4_300_000, 5_000_000)),
        ];
        for (what, kind, far) in cases {
            let b = board(kind);
            let extent = board_extent(&b);
            assert!(extent.contains(far) && !extent.is_empty(), "{what}: {extent:?} must hold {far:?}");
            assert!(board_png(&b, None, 200).is_ok(), "{what}: a board with only this object draws");
        }
        // The fill reaches 4 mm; the pour's own outline reaches past it and is not drawn.
        let mut wide = pour(vec![square(2_000_000, 2_000_000)]);
        wide.outline = square(50_000_000, 50_000_000).outline;
        assert_eq!(board_extent(&board(pcb::Kind::Pour(wide))).max, pt(4_000_000, 4_000_000));
    }

    #[derive(Default)]
    struct Marks(Vec<(Vec<Xy>, f32, u32)>);

    impl Canvas for Marks {
        fn stroke(&mut self, paths: &[&[Xy]], _: bool, width: f32, rgb: u32, _: u8) {
            for p in paths {
                self.0.push((p.to_vec(), width, rgb));
            }
        }
        fn fill(&mut self, _: &[&[Xy]], _: u32, _: u8) {}
        fn disc(&mut self, _: Xy, _: f32, _: u32, _: u8) {}
        fn ring(&mut self, _: Xy, _: f32, _: f32, _: u32) {}
        fn hairline(&self) -> f32 {
            1.0
        }
    }

    #[test]
    fn a_slotted_hole_is_drawn_along_its_slot() {
        let mm = 1_000_000;
        let extent = Rect::new(pt(-2 * mm, -2 * mm), pt(2 * mm, 2 * mm));
        // One canvas unit to the nanometre, centred on zero.
        let area = (-2.0 * mm as f32, -2.0 * mm as f32, 4.0 * mm as f32, 4.0 * mm as f32);
        let close = |p: Xy, q: Point| (p.0 - q.x as f32).abs() < 0.01 && (p.1 - q.y as f32).abs() < 0.01;
        // A 1 mm wide hole slotted 3 mm long has its centre line 1 mm either side of the pad.
        for (angle, a, b) in [(0.0, pt(-mm, 0), pt(mm, 0)), (90.0, pt(0, -mm), pt(0, mm))] {
            let pad = pcb::Pad {
                name: "1".into(), at: pt(0, 0), angle, layer: pcb::Layer::MultiLayer, shape: pcb::PadShape::Round,
                size: pt(4 * mm, 4 * mm), bottom: None, mid: None, expansion: Default::default(),
                hole: Some(pcb::Hole { diameter: mm, slot: Some(3 * mm), plated: false }), net: None,
            };
            let board = pcb::Board {
                items: vec![pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Pad(pad) }.into()],
                ..Default::default()
            };
            let mut out = Marks::default();
            let mut v = View::fit(&mut out, extent, area, false, false);
            draw_board(&mut v, &board, None);
            drop(v);
            let stroke = out.0.iter().find(|s| s.2 == 0x1A1A1A).expect("a slot is drawn from end to end, not as a round hole");
            assert_eq!(stroke.0.len(), 2);
            assert!((close(stroke.0[0], a) && close(stroke.0[1], b)) || (close(stroke.0[0], b) && close(stroke.0[1], a)), "{angle}: {:?}", stroke.0);
            assert!((stroke.1 - mm as f32).abs() < 0.01, "the slot is as wide as the hole: {}", stroke.1);
        }
    }
}
