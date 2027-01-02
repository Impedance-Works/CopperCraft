use super::*;

/// The outline of the part or object `id`.
fn board_item_outline(b: &pcb::Board, id: u64, min_r: Coord) -> Option<Vec<Vec<Point>>> {
    if let Some(c) = b.components.iter().find(|c| c.id.0 == id) {
        let rings = shape::component_rings(c, min_r);
        return (!rings.is_empty()).then_some(rings);
    }
    kind_outline(&b.items.iter().find(|i| i.id.0 == id)?.kind, min_r)
}
use coppercraft_model::geom::pt;

/// Held by each test that draws a sheet through its cache: one of them turns the net colours on for
/// the whole process, which rebuilds the cache of any other.
static NET_COLOURS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Two windows drawn in turn, as the sheet and the board on two screens: each keeps its text.
#[test]
fn text_is_laid_out_once_with_two_windows() {
    let ctx = egui::Context::default();
    let draw = |window: egui::ViewportId, scale: f32| {
        let info = egui::ViewportInfo { native_pixels_per_point: Some(scale), ..Default::default() };
        let input = egui::RawInput { viewport_id: window, viewports: [(window, info)].into_iter().collect(), ..Default::default() };
        let mut kept = None;
        let mut out = ctx.run_ui(input, |ui| kept = Some(laid_out(ui.painter(), "R1", 20.0, Color32::WHITE)));
        out.textures_delta.clear();
        kept.unwrap()
    };
    for scale in [1.0, 2.0] {
        let both = || [draw(egui::ViewportId::ROOT, 1.0), draw(egui::ViewportId::from_hash_of("board"), scale)];
        let _ = both();
        let (before, after) = (both(), both());
        assert!(before.iter().zip(&after).all(|(a, b)| std::sync::Arc::ptr_eq(a, b)), "scale {scale}: laid out again");
    }
}

/// What the first click at `q` finds with every layer shown and none active.
fn picked(b: &pcb::Board, q: Point, tol: Coord) -> Option<(u64, Option<u64>)> {
    let mut cache = BoardPickCache::default();
    cache.update(0, 0, b);
    under(b, q, tol, &Look { cache: &cache, active: None, shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|_| true }).first().map(|u| (u.id, u.item))
}

fn pick_board(b: &pcb::Board, q: Point, tol: Coord) -> Option<u64> {
    picked(b, q, tol).map(|p| p.0)
}

#[test]
fn a_designator_is_grabbed_where_it_is_drawn() {
    use coppercraft_model::geom::BoardPlacement;
    const H: i64 = 1_000_000;
    let w = coppercraft_model::stroke_font::width_spaced("R12", H, false);
    // Degrees and side of the part, then which way its text runs and which way is up.
    for (rotation, bottom, along, up) in [(0.0, false, (1, 0), (0, 1)), (90.0, false, (0, 1), (-1, 0)), (180.0, false, (-1, 0), (0, -1)), (0.0, true, (1, 0), (0, -1))] {
        let text = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(0, 0), text: ".Designator".into(), height: H, width: None, stroke: H / 10, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        let item = pcb::Item { id: coppercraft_model::Id(2), origin: None, net: None, kind: pcb::Kind::Text(text) };
        let at = pt(10 * H, 10 * H);
        let part = pcb::Component { part: Default::default(), id: coppercraft_model::Id(1), origin: None, designator: "R12".into(), placement: BoardPlacement { at, rotation, mirror: bottom }, footprint: pcb::Footprint { items: vec![item], ..Default::default() }, params: vec![], unique_id: String::new(), locked: false };
        let b = pcb::Board { components: vec![part.into()], ..Default::default() };
        // `x` hundredths of the width along the text and `y` of the height above its baseline.
        let grab = |x: i64, y: i64| picked(&b, at + pt(along.0, along.1) * (w * x / 100) + pt(up.0, up.1) * (H * y / 100), H / 20) == Some((1, Some(2)));
        let how = (rotation, bottom);
        assert!(grab(10, 20), "{how:?}: the left part");
        assert!(grab(90, 80), "{how:?}: the top right");
        assert!(!grab(-25, 40), "{how:?}: empty board before the text");
        assert!(!grab(50, -40), "{how:?}: below the text");
    }
}

#[test]
fn a_hidden_pin_number_is_not_drawn_on_the_canvas() {
    use coppercraft_model::sch::{Component, Pin, PinType, Symbol};
    let xf = Xf { screen: Pos2::new(250.0, 250.0), centre: Pos2::ZERO, zoom: 1.0 };
    let drawn = |hide_number| {
        let pin = Pin { number: "7".into(), name: String::new(), at: pt(0, 0), length: 5_080_000, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number, hide_name: true, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
        let symbol = Symbol { pins: vec![pin], ..Default::default() };
        let c = Component { designator: "U1".into(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
        scene(|p| component_ghost(p, &xf, &c, &Default::default())).len()
    };
    assert!(drawn(false) > drawn(true), "the number is one more shape");
}

#[test]
fn an_empty_symbol_is_drawn_and_picked_at_its_small_box() {
    use coppercraft_model::sch::{Component, EMPTY_SYMBOL_HALF};
    let xf = Xf { screen: Pos2::new(250.0, 250.0), centre: Pos2::ZERO, zoom: 1.0 };
    let c = Component { designator: "LOGO1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: Default::default(), lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    let small = sch::empty_symbol_box(&c).expect("an empty symbol has a small box");
    assert_eq!((small.width(), small.height()), (2 * EMPTY_SYMBOL_HALF, 2 * EMPTY_SYMBOL_HALF));
    let sheet = sheet_of(vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind: sch::Kind::Component(c.clone()) }]);
    assert_eq!(pick_sheet(&sheet, pt(EMPTY_SYMBOL_HALF, 0), 0), Some(1), "the outline is clickable");
    let shapes = scene(|p| component_ghost(p, &xf, &c, &Default::default()));
    assert!(shapes.iter().any(|s| matches!(s, Shape::Text(t) if t.galley.text() == "LOGO1")), "the designator is drawn");
    assert!(shapes.iter().any(|s| !matches!(s, Shape::Text(_))), "the outline is drawn too");
}

#[test]
fn truetype_text_reuses_outlines_across_visible_and_clipped_placements() {
    let xf = Xf { screen: Pos2::new(250.0, 250.0), centre: Pos2::ZERO, zoom: 1.0 };
    let font = pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
    let meshes = scene(|p| {
        let p = p.with_clip_rect(egui::Rect::from_center_size(xf.screen, vec2(300.0, 300.0)));
        for at in [pt(0, 0), pt(1_000_000, 0), pt(40_000_000, 0)] {
            text_in(&p, &xf, &font, at, "TEST", 1_000_000, Align2::CENTER_CENTER, 20.0, Color32::WHITE);
        }
    });
    let meshes: Vec<_> = meshes.iter().filter_map(|shape| if let Shape::Mesh(mesh) = shape { Some(mesh) } else { None }).collect();
    assert_eq!(meshes.len(), 2);
    assert_eq!(meshes[0].indices, meshes[1].indices);
    let dx = xf.len(1_000_000);
    for (first, second) in meshes[0].vertices.iter().zip(&meshes[1].vertices) {
        assert!((second.pos.x - first.pos.x - dx).abs() < 0.01);
        assert_eq!(first.pos.y, second.pos.y);
    }
}

#[test]
fn default_schematic_text_scales_within_a_raster_bucket() {
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let p = ui.painter();
        let raster = laid_out(p, "Schematic label", 16.0, Color32::BLACK);
        let first = laid_out(p, "Schematic label", 16.1, Color32::BLACK);
        let second = laid_out(p, "Schematic label", 16.4, Color32::BLACK);
        assert!(first.size().y > raster.size().y && second.size().y > first.size().y);
        let expected = raster.size() * (16.4 / 16.0);
        assert!((second.size() - expected).length() < 0.001);
        assert_eq!(second.rows[0].row.visuals.mesh.vertices[0].uv, raster.rows[0].row.visuals.mesh.vertices[0].uv);
        let stationary = laid_out(p, "Schematic label", 16.4, Color32::BLACK);
        assert!(std::sync::Arc::ptr_eq(&second, &stationary));
    }).drop_without_applying_deltas();
}

fn wire(id: u64, a: Point, b: Point) -> sch::Item {
    sch::Item { id: coppercraft_model::Id(id), origin: None, style: Default::default(), kind: sch::Kind::Wire { points: vec![a, b], style: Default::default() } }
}

fn sheet_of(items: Vec<sch::Item>) -> sch::Sheet {
    sch::Sheet { items: items.into_iter().map(Into::into).collect::<Vec<_>>(), ..Default::default() }
}

fn label(id: u64, at: Point, t: &str) -> sch::Item {
    sch::Item { id: coppercraft_model::Id(id), origin: None, style: Default::default(), kind: sch::Kind::NetLabel(sch::Label { at, text: t.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }) }
}

fn net_pin(id: u64, at: Point, designator: &str) -> sch::Item {
    let library = coppercraft_parts::Library::default();
    let part = library.get("RES-0603").unwrap();
    let pin = part.symbol.pins.iter().find(|pin| pin.number == "1").unwrap();
    let mut symbol = part.symbol.clone();
    symbol.pins.retain(|pin| pin.number == "1");
    sch::Item { id: coppercraft_model::Id(id), origin: None, style: Default::default(), kind: sch::Kind::Component(sch::Component {
        designator: designator.to_string(), part: 1, part_count: 1,
        placement: coppercraft_model::geom::Placement { at: at - pin.hot(), rotation: 0.0, mirror: false },
        symbol, lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![],
        unique_id: String::new(), shown: None, attrs: Default::default(),
    }) }
}

/// The netlist of a one-sheet project holding `sheet`.
fn nets_of(sheet: &sch::Sheet) -> coppercraft_connect::Netlist {
    coppercraft_connect::netlist(&coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() })
}

#[test]
fn symbol_ellipse_uses_the_body_outline_color() {
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(0.0, 0.0), zoom: 1.0 };
    let ellipse = sch::Shape::Ellipse { centre: pt(0, 0), radius: pt(2_540_000, 1_270_000), width: 254_000, filled: true };
    let shapes = scene(|p| shape(p, &xf, &ellipse, sch::Style::default(), &|q| q, 0.0, ""));
    let path = shapes.iter().find_map(|s| match s {
        Shape::Path(path) => Some(path),
        _ => None,
    }).expect("symbol ellipse path");
    assert!(matches!(&path.stroke.color, egui::epaint::ColorMode::Solid(c) if *c == rgb(BODY_LINE)));
    assert_eq!(path.fill, fill_rgb(BODY_FILL));
}

#[test]
fn a_symbol_bezier_is_drawn_as_its_curve() {
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::ZERO, zoom: 1.0 };
    let points = vec![pt(0, 0), pt(5_000_000, 10_000_000), pt(15_000_000, 10_000_000), pt(20_000_000, 0)];
    let bezier = sch::Shape::Bezier { points: points.clone(), width: 254_000 };
    let shapes = scene(|p| shape(p, &xf, &bezier, sch::Style::default(), &|q| q, 0.0, ""));
    let path = shapes.iter().find_map(|s| match s { Shape::Path(path) => Some(path), _ => None }).expect("a bezier path");
    let want: Vec<Pos2> = sch::bezier(&points).into_iter().map(|q| xf.p(q)).collect();
    assert_eq!(path.points, want);
    assert!(path.points.len() > points.len(), "the curve is not its control points");
}

#[test]
fn a_symbol_rounded_rectangle_draws_its_round_corners() {
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::ZERO, zoom: 1.0 };
    let (a, b, radius) = (pt(0, 0), pt(10_000_000, 5_000_000), pt(1_000_000, 1_000_000));
    let round = sch::Shape::RoundRect { a, b, radius, width: 254_000, filled: false };
    let shapes = scene(|p| shape(p, &xf, &round, sch::Style::default(), &|q| q, 0.0, ""));
    let path = shapes.iter().find_map(|s| match s { Shape::Path(path) => Some(path), _ => None }).expect("a rounded rectangle path");
    let want: Vec<Pos2> = sch::round_rect(a, b, radius).into_iter().map(|q| xf.p(q)).collect();
    assert_eq!(path.points, want);
    assert!(path.points.len() > 4, "the corners are rounded");
}

#[test]
fn a_filled_concave_polygon_is_filled_inside_its_outline() {
    let mm = |v: i64| v * 1_000_000;
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::ZERO, zoom: 0.1 };
    let points = vec![pt(0, 0), pt(mm(10), 0), pt(mm(10), mm(10)), pt(mm(5), mm(3)), pt(0, mm(10))];
    let sheet = sheet_of(vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind: sch::Kind::Shape(sch::Shape::Polygon { points, width: 254_000, filled: true }) }]);
    let shapes = scene(|p| sheet_cached(p, &xf, &SheetCache::default(), &sheet));
    let mesh = shapes.iter().find_map(|s| if let Shape::Mesh(m) = s { Some(m) } else { None }).expect("a filled mesh");
    let area = |a: Pos2, b: Pos2, c: Pos2| (a.x - c.x) * (b.y - c.y) - (b.x - c.x) * (a.y - c.y);
    let covered = |q: Point| {
        let at = xf.p(q);
        mesh.indices.chunks(3).any(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| mesh.vertices[t[k] as usize].pos);
            let (d1, d2, d3) = (area(at, a, b), area(at, b, c), area(at, c, a));
            (d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0) || (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0)
        })
    };
    assert!(covered(pt(mm(5), mm(1))), "inside the polygon");
    assert!(!covered(pt(mm(5), mm(9))), "the notch stays empty");
}

#[test]
fn every_net_name_on_a_sheet_draws_its_overbar() {
    let _held = NET_COLOURS.lock();
    let xf = Xf { screen: Pos2::new(400.0, 400.0), centre: Pos2::new(400.0, 400.0), zoom: 1.0 };
    let at = pt(5_080_000, 5_080_000);
    // The words drawn, and how many shapes went with them.
    let drawn = |kind: sch::Kind| {
        let sheet = sheet_of(vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind }]);
        let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
        let mut cache = SheetCache::default();
        cache.update(0, &project, 0, None, None);
        let shapes = scene(|p| sheet_cached(p, &xf, &cache, &sheet));
        let words: Vec<(String, Pos2)> = shapes.iter().filter_map(|s| if let Shape::Text(t) = s { Some((t.galley.text().to_string(), t.pos)) } else { None }).collect();
        (words, shapes.len())
    };
    let kinds = |name: &str| vec![
        label(1, at, name).kind,
        sch::Kind::PowerPort(sch::PowerPort { at, net: name.into(), show_net: true, ..Default::default() }),
        sch::Kind::Port(sch::Port { at, name: name.into(), width: 20_320_000, height: 2_540_000, ..Default::default() }),
        sch::Kind::SheetSymbol(sch::SheetSymbol { at, size: pt(20_320_000, 10_160_000), entries: vec![sch::SheetEntry { name: name.into(), offset: 5_080_000, ..Default::default() }], ..Default::default() }),
        sch::Kind::HarnessConnector(sch::HarnessConnector { at, size: pt(20_320_000, 10_160_000), type_name: "T".into(), side: sch::Side::Right, entries: vec![sch::HarnessEntry { name: name.into(), offset: 5_080_000 }], exit: None }),
    ];
    for (barred, plain) in kinds("/F/A/U/L/T_NOTFAULT").into_iter().zip(kinds("FAULT_NOTFAULT")) {
        let what = format!("{barred:?}");
        let ((words, n), (bare, m)) = (drawn(barred), drawn(plain));
        assert_eq!(words, bare, "{what}: the text sits where it does without markup");
        assert_eq!(n, m + 1, "{what}: one bar more");
    }
}

/// A part's pin names and designator on screen draw their overbars, not backslashes.
#[test]
fn a_part_name_on_screen_draws_its_overbars_without_markup() {
    let _held = NET_COLOURS.lock();
    let mil = 25_400;
    let xf = Xf { screen: Pos2::new(400.0, 400.0), centre: Pos2::new(400.0, 400.0), zoom: 1.0 };
    let drawn = |name: &str| {
        let pin = sch::Pin {
            number: "1".into(), name: name.into(), at: pt(-50 * mil, 0), length: 100 * mil, angle: 180.0,
            electrical: sch::PinType::Passive, hidden: false, hide_number: false, hide_name: false,
            part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None,
        };
        let symbol = sch::Symbol { pins: vec![pin], shapes: vec![sch::Shape::Rect { a: pt(-50 * mil, -50 * mil), b: pt(50 * mil, 50 * mil), width: 254_000, filled: false }], ..Default::default() };
        let c = sch::Component { designator: name.into(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: Some(vec![]), attrs: Default::default() };
        let sheet = sheet_of(vec![sch::Item { id: Id(1), origin: None, style: Default::default(), kind: sch::Kind::Component(c) }]);
        let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
        let mut cache = SheetCache::default();
        cache.update(0, &project, 0, None, None);
        let shapes = scene(|p| sheet_cached(&p, &xf, &cache, &sheet));
        let words: Vec<String> = shapes.iter().filter_map(|s| if let Shape::Text(t) = s { Some(t.galley.text().to_string()) } else { None }).collect();
        (words, shapes.len())
    };
    let (barred, plain) = (drawn("R\\E\\S\\E\\T\\"), drawn("RESET"));
    assert_eq!(barred.0, plain.0);
    assert!(barred.0.iter().all(|w| !w.contains('\\')), "{:?}", barred.0);
    assert!(barred.1 > plain.1, "the overbars are drawn");
}

/// Names on pins 100 mil apart: what is drawn for one (tails, bar and all) stays off its own pin
/// line and the next one, with clear space on both sides.
#[test]
fn text_on_pins_100_mil_apart_fits_between_them() {
    let _held = NET_COLOURS.lock();
    let mil = 25_400;
    let xf = Xf { screen: Pos2::new(1000.0, 1000.0), centre: Pos2::new(0.0, 0.0), zoom: 1.0 };
    // The lowest and highest ink of `kind`'s text, in mil above the origin.
    let ink = |kind: sch::Kind, kept: &dyn Fn(egui::Rect) -> bool| {
        let sheet = sheet_of(vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind }]);
        let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
        let mut cache = SheetCache::default();
        cache.update(0, &project, 0, None, None);
        let r = scene(|p| sheet_cached(p, &xf, &cache, &sheet)).iter().filter_map(|s| match s {
            Shape::Text(t) => Some(t.galley.mesh_bounds.translate(t.pos.to_vec2())),
            s => Some(s.visual_bounding_rect()).filter(|r| kept(*r)),
        }).fold(egui::Rect::NOTHING, |a, b| a.union(b));
        (1000.0 - r.max.y, 1000.0 - r.min.y)
    };
    let name = "/N/g/p/y/Q_j";
    // Half a wire is 5 mil: at least 5 mil more is clear above and below a net label's text.
    for angle in [0.0, 180.0] {
        let mut l = label(1, Point::ZERO, name).kind;
        if let sch::Kind::NetLabel(l) = &mut l {
            l.angle = angle;
        }
        let (low, high) = ink(l, &|_| true);
        assert!(low >= 5.0 && high > 60.0 && high <= 90.0, "net label at {angle}: {low} to {high} mil");
    }
    // Text centred on its pin's line: it and the same text a pin away keep 10 mil between them.
    let port = sch::Kind::Port(sch::Port { at: Point::ZERO, name: name.into(), width: 1000 * mil, height: 100 * mil, ..Default::default() });
    let power = |angle| sch::Kind::PowerPort(sch::PowerPort { at: Point::ZERO, net: name.into(), show_net: true, angle, ..Default::default() });
    let set = |angle| sch::Kind::ParameterSet(sch::ParameterSet { at: Point::ZERO, name: "Agpyj_".into(), angle, params: vec![], ..Default::default() });
    for (what, kind) in [("port", port), ("power port", power(0.0)), ("power port", power(180.0)), ("directive", set(0.0)), ("directive", set(180.0))] {
        // Of the lines, only the bar over the name counts: it is flat and off the pin's line.
        let (low, high) = ink(kind, &|r| r.height() < 8.0 && r.center().y < 990.0 && r.width() < 400.0 && r.width() > 100.0);
        assert!(low < 0.0 && high > 0.0 && high - low <= 90.0, "{what}: {low} to {high} mil");
    }
    // A No ERC cross has no text; the cross itself stays in its own half of the gap.
    let cross = sch::no_erc_box(Point::ZERO);
    assert!(cross.max.y < 50 * mil && cross.min.y > -50 * mil);
}

#[test]
fn a_blanket_is_picked_by_its_flag_and_inside() {
    let mil = 25_400;
    let b = sch::Blanket {
        points: vec![pt(1000 * mil, 800 * mil), pt(3000 * mil, 800 * mil), pt(3000 * mil, 2000 * mil), pt(1000 * mil, 2000 * mil)],
        name: "HighSpeed".into(),
        ..Default::default()
    };
    let flag = coppercraft_model::sch_look::blanket(&b).unwrap();
    let place = sch::LabelPlace { text: b.name.clone(), at: flag.label, anchor: flag.anchor, size: coppercraft_model::sch_look::TEXT_H, angle: 0.0, flipped: false };
    let label = label_box(&pcb::TextFont::Stroke, &place);
    let sheet = sheet_of(vec![sch::Item { id: coppercraft_model::Id(7), origin: None, style: Default::default(), kind: sch::Kind::Blanket(b) }]);
    assert_eq!(pick_sheet(&sheet, flag.circle.0, 0), Some(7), "the flag's circle picks the blanket");
    assert_eq!(pick_sheet(&sheet, label.centre(), 0), Some(7), "its name picks the blanket");
    assert_eq!(pick_sheet(&sheet, pt(2000 * mil, 1400 * mil), 0), Some(7), "inside away from the edge still picks it");
}

#[test]
fn a_differential_pair_directive_is_picked_on_its_mark_at_every_angle() {
    let mil = 25_400;
    let at = pt(1000 * mil, 1000 * mil);
    for angle in [0.0, 90.0, 180.0, 270.0] {
        let kind = sch::Kind::ParameterSet(sch::ParameterSet { at, angle, name: "DIFFPAIR".into(), ..Default::default() });
        let sheet = sheet_of(vec![sch::Item { id: coppercraft_model::Id(8), origin: None, style: Default::default(), kind }]);
        let [lower, upper] = coppercraft_model::sch_look::diff_pair(at, angle);
        let boxed: coppercraft_model::geom::Rect = lower.iter().chain(upper.iter()).copied().collect();
        assert_eq!(pick_sheet(&sheet, boxed.centre(), 0), Some(8), "the mark at {angle} degrees");
    }
    // A wire above the mark still wins on the wire itself.
    let mark = sch::Kind::ParameterSet(sch::ParameterSet { at, angle: 0.0, name: "DIFFPAIR".into(), ..Default::default() });
    let sheet = sheet_of(vec![
        sch::Item { id: coppercraft_model::Id(8), origin: None, style: Default::default(), kind: mark },
        wire(9, pt(1020 * mil, 1070 * mil), pt(1300 * mil, 1070 * mil)),
    ]);
    let on_wire = pt(1100 * mil, 1070 * mil);
    let sch::Kind::ParameterSet(p) = &sheet.items[0].kind else { panic!("a parameter set") };
    assert!(coppercraft_model::sch_look::parameter_set_box(p).contains(on_wire), "the point is over the mark too");
    assert_eq!(pick_sheet(&sheet, on_wire, 0), Some(9), "the wire wins on itself");
}

#[test]
fn a_differential_pair_value_is_cached_and_its_click_box_follows_the_rule_and_the_mark() {
    let mil = 25_400;
    let sheet = sheet_of(vec![
        wire(1, pt(0, 0), pt(2000 * mil, 0)),
        label(2, pt(0, 0), "D_P"),
        net_pin(3, pt(0, 0), "R1"),
        sch::Item { id: coppercraft_model::Id(4), origin: None, style: Default::default(), kind: sch::Kind::ParameterSet(sch::ParameterSet { at: pt(500 * mil, 0), angle: 0.0, name: "DIFFPAIR".into(), ..Default::default() }) },
    ]);
    let rule = |target: &str, priority: i64| {
        let mut r = pcb::Rule::new(pcb::RuleKind::DiffPairsRouting, &format!("pair {priority}"), priority);
        r.set_scope1("InDifferentialPair('D')");
        r.set("IMPEDANCEPROFILE", target);
        r
    };
    let board = |rules: Vec<pcb::Rule>| pcb::Board {
        nets: vec![pcb::Net { name: "D_P".into() }, pcb::Net { name: "D_N".into() }],
        pairs: vec![pcb::DiffPair { name: "D".into(), positive: "D_P".into(), negative: "D_N".into() }],
        rules,
        impedance: vec![
            coppercraft_model::impedance::ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, ..Default::default() },
            coppercraft_model::impedance::ImpedanceProfile { name: "100R".into(), differential: true, target: 100.0, ..Default::default() },
        ],
        ..Default::default()
    };
    let mut project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], boards: vec![board(vec![rule("90R", 1)]).into()], ..Default::default() };
    let nets = coppercraft_connect::netlist(&project);
    let mut cache = SheetCache::default();
    let value = |c: &SheetCache| c.diff_pair_values().get(&4).cloned();
    cache.update_diff_pairs(1, &project, 0, None);
    assert_eq!(value(&cache), None, "no netlist yet: the plain mark");
    cache.update_diff_pairs(1, &project, 0, Some(&nets));
    assert_eq!(value(&cache).as_deref(), Some("90Ω"));
    // The longer mark reaches 248 mil from its anchor; the unvalued click box stops at 224.
    let loner = pt(500 * mil + 240 * mil, 39 * mil);
    assert_eq!(pick_sheet(&sheet, loner, 0), None);
    assert_eq!(pick_sheet_cached(&sheet, loner, 0, &cache), Some(4));
    // After an edit the value stays until the new netlist is in.
    project.boards[0].rules = vec![rule("100R", 1)];
    cache.update_diff_pairs(2, &project, 0, None);
    assert_eq!(value(&cache).as_deref(), Some("90Ω"));
    cache.update_diff_pairs(2, &project, 0, Some(&nets));
    assert_eq!(value(&cache).as_deref(), Some("100Ω"));
    // Two rules that agree still show one value; two that differ give the plain mark.
    project.boards[0].rules.push(rule("100R", 2));
    cache.update_diff_pairs(3, &project, 0, Some(&nets));
    assert_eq!(value(&cache).as_deref(), Some("100Ω"));
    project.boards[0].rules.push(rule("90R", 3));
    cache.update_diff_pairs(4, &project, 0, Some(&nets));
    assert_eq!(value(&cache), None);
    assert_eq!(pick_sheet_cached(&sheet, loner, 0, &cache), None);
    // Another sheet starts without this one's values.
    project.boards[0].rules.truncate(1);
    cache.update_diff_pairs(5, &project, 0, Some(&nets));
    let other = sch::Sheet { id: coppercraft_model::Id(77), ..Default::default() };
    project.sheets.push(other.into());
    cache.update_diff_pairs(5, &project, 1, None);
    assert!(cache.diff_pair_values().is_empty());
}

/// What the command places on a wire has no name, and is known by its parameters.
#[test]
fn the_pair_directive_the_command_places_on_a_wire_is_a_mark_with_its_words() {
    let mil = 25_400;
    for polarity in ["Positive", "Negative"] {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", serde_json::json!({"name": "Main"})).unwrap();
        s.project.sheets[0].items.push(net_pin(9_000, pt(1000 * mil, 1000 * mil), "R1").into());
        let mut run = |id: &str, v: serde_json::Value| s.run(id, v).unwrap();
        run("sch.place.wire", serde_json::json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]}));
        run("sch.place.net_label", serde_json::json!({"sheet": 0, "at": ["2500mil", "1000mil"], "text": "DATA"}));
        let r = run("sch.place.directives.differential_pair", serde_json::json!({"sheet": 0, "at": ["1500mil", "1000mil"], "name": "USB", "polarity": polarity}));
        assert_eq!(r["net"], "DATA");
        let id = r["id"].as_u64().unwrap();
        let mut project = s.project.clone();
        let set = |p: &mut coppercraft_model::Project, change: &dyn Fn(&mut sch::ParameterSet)| {
            let i = p.sheets[0].items.iter_mut().find(|i| i.id.0 == id).unwrap();
            if let sch::Kind::ParameterSet(set) = &mut i.kind { change(set) }
        };
        // Files and the Altium export have what they had.
        set(&mut project, &|p| {
            assert_eq!(p.name, "");
            assert_eq!(p.params.iter().map(|q| (&*q.name, &*q.value)).collect::<Vec<_>>(), [("DifferentialPair", "USB"), ("Polarity", polarity)]);
        });
        let mut rule = pcb::Rule::new(pcb::RuleKind::DiffPairsRouting, "USB", 1);
        rule.set_scope1("InDifferentialPair('USB')");
        rule.set("IMPEDANCEPROFILE", "90R");
        project.boards.push(pcb::Board {
            nets: vec![pcb::Net { name: "DATA".into() }],
            rules: vec![rule],
            impedance: vec![coppercraft_model::impedance::ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, ..Default::default() }],
            ..Default::default()
        }.into());
        let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(1500.0, 1000.0), zoom: 1.0 };
        // Words in the sheet's font are text; the bold value in the mark is one filled mesh.
        let drawn = |c: &SheetCache| {
            let shapes = scene(|q| sheet_cached(q, &xf, c, &project.sheets[0]));
            let words: Vec<String> = shapes.iter().filter_map(|s| if let Shape::Text(t) = s { Some(t.galley.text().to_string()) } else { None }).filter(|t| t.contains('=')).collect();
            (words, shapes.iter().filter(|s| matches!(s, Shape::Mesh(_))).count())
        };
        let mut cache = SheetCache::default();
        let told = ["DifferentialPair=USB".to_string(), format!("Polarity={polarity}")];
        let (words, plain) = drawn(&cache);
        assert_eq!(words, told);
        cache.update_diff_pairs(1, &project, 0, Some(&coppercraft_connect::netlist(&project)));
        assert_eq!(cache.diff_pair_values().get(&id).map(String::as_str), Some("90Ω"));
        let (words, valued) = drawn(&cache);
        assert_eq!((words, valued), (told.to_vec(), plain + 1), "the value is in the mark, the words stay");
        // Above the ring of other directives, within the mark.
        assert_eq!(pick_sheet_cached(&project.sheets[0], pt(1639 * mil, 1076 * mil), 0, &cache), Some(id));
        // The picture has the same mark as for Altium's directive, and the words beside it.
        let png = |p: &coppercraft_model::Project| coppercraft_render::sheet_png(p, 0, 900).unwrap();
        let (mut bare, mut named) = (project.clone(), project.clone());
        let hide = |p: &mut sch::ParameterSet| p.hidden = p.params.iter().map(|q| q.name.clone()).collect();
        set(&mut bare, &hide);
        set(&mut named, &|p| p.name = "DIFFPAIR".into());
        assert!(png(&bare) == png(&named), "the mark with its value");
        assert!(png(&project) != png(&bare), "the words");
        let mut plain = project.clone();
        plain.boards.clear();
        assert!(png(&project) != png(&plain), "the value");
    }
}

/// The words are past the mark's open end and never on its wire, whichever way it is turned.
#[test]
fn the_words_of_a_pair_mark_are_clear_of_the_mark_and_the_wire() {
    use coppercraft_model::sch_look::{diff_pair, parameter_set_lines};
    let q = |n: &str, v: &str| coppercraft_model::Param { name: n.into(), value: v.into() };
    for (angle, along) in [(0.0, pt(1, 0)), (90.0, pt(0, 1)), (180.0, pt(-1, 0)), (270.0, pt(0, -1))] {
        let p = sch::ParameterSet { angle, params: vec![q("DifferentialPair", "USB"), q("Polarity", "Positive")], ..Default::default() };
        let mark: coppercraft_model::geom::Rect = diff_pair(p.at, angle).iter().flatten().copied().collect();
        let lines = parameter_set_lines(&p, None, 2_540_000, true);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].at.y > lines[1].at.y);
        for l in &lines {
            let r = sch::label_rect(l);
            assert!(!r.intersects(&mark), "{angle}: {r:?} {mark:?}");
            let wire = coppercraft_model::geom::Rect::new(p.at, pt(along.x * 100_000_000, along.y * 100_000_000));
            assert!(!r.intersects(&wire), "{angle}: {r:?}");
        }
    }
}

#[test]
fn a_directive_is_picked_over_a_blanket_under_it() {
    let mil = 25_400;
    let at = pt(1000 * mil, 1000 * mil);
    let pair = sch::Kind::ParameterSet(sch::ParameterSet { at, angle: 0.0, name: "DIFFPAIR".into(), ..Default::default() });
    let blanket = sch::Blanket { points: vec![pt(900 * mil, 900 * mil), pt(1500 * mil, 900 * mil), pt(1500 * mil, 1200 * mil), pt(900 * mil, 1200 * mil)], ..Default::default() };
    let sheet = sheet_of(vec![
        sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind: pair },
        sch::Item { id: coppercraft_model::Id(2), origin: None, style: Default::default(), kind: sch::Kind::Blanket(blanket) },
    ]);
    assert_eq!(pick_sheet(&sheet, pt(1120 * mil, 1038 * mil), 0), Some(1), "the directive wins");
}

#[test]
fn a_harness_connector_is_picked_by_its_box() {
    let mil = 25_400;
    let c = sch::HarnessConnector {
        at: pt(1000 * mil, 2000 * mil), size: pt(1000 * mil, 600 * mil), type_name: "SPI".into(),
        side: sch::Side::Right, entries: vec![sch::HarnessEntry { name: "SCK".into(), offset: 200 * mil }], exit: None,
    };
    let item = sch::Item { id: coppercraft_model::Id(9), origin: None, style: Default::default(), kind: sch::Kind::HarnessConnector(c) };
    let sheet = sheet_of(vec![item]);
    let bounds = sheet_item_box(&sheet.items[0]);
    assert_eq!(bounds, coppercraft_model::geom::Rect::new(pt(1000 * mil, 1400 * mil), pt(2000 * mil, 2000 * mil)));
    assert_eq!(pick_sheet(&sheet, pt(1500 * mil, 1700 * mil), 0), Some(9));
    assert_eq!(pick_sheet(&sheet, bounds.centre(), 0), Some(9));
    assert_eq!(pick_sheet(&sheet, bounds.min - pt(mil, mil), 0), None);
    // A signal harness at the exit is picked on its line, before the connector's box behind it,
    // even when the connector is later in the list.
    let mut with_line = sheet.clone();
    let line = sch::Kind::SignalHarness { points: vec![pt(2000 * mil, 1700 * mil), pt(3000 * mil, 1700 * mil)], name: String::new(), width: None };
    with_line.items.insert(0, sch::Item { id: coppercraft_model::Id(10), origin: None, style: Default::default(), kind: line }.into());
    assert_eq!(pick_sheet(&with_line, pt(2000 * mil, 1700 * mil), 0), Some(10), "on the line where it leaves the box");
    assert_eq!(pick_sheet(&with_line, pt(2100 * mil, 1700 * mil), 0), Some(10));
    assert_eq!(pick_sheet(&with_line, pt(1500 * mil, 1700 * mil), 0), Some(9));
}

#[test]
fn net_label_box_marks_the_connection_point() {
    let _held = NET_COLOURS.lock();
    let mil = 25_400;
    let mut items = vec![wire(1, pt(0, 0), pt(1000 * mil, 0))];
    for (k, angle) in [0.0, 90.0, 180.0, 270.0].into_iter().enumerate() {
        for (id, y) in [(10 + k as u64, 0), (20 + k as u64, 700 * mil)] {
            let mut l = label(id, pt((k as i64 + 1) * 200 * mil, y), "SIG");
            if let sch::Kind::NetLabel(l) = &mut l.kind {
                l.angle = angle;
            }
            items.push(l);
        }
    }
    let sheet = sheet_of(items);
    let n = nets_of(&sheet);
    let off: Vec<Point> = (1..5).map(|k| pt(k * 200 * mil, 700 * mil)).collect();
    assert_eq!(label_marks(&sheet, 0, Some(&n), &[]), off, "only the labels off the wire, at every rotation");
    assert_eq!(label_marks(&sheet, 0, Some(&n), &[12]).len(), 5, "a selected label shows its box on a wire too");
    // The text starts or ends at the box: to its right at 0 degrees, to its left at 180.
    let text = |id: u64| sheet.items.iter().find(|i| i.id.0 == id).map(|i| sheet_item_box(i)).unwrap();
    assert!(text(20).max.x > off[0].x && text(20).min.x >= off[0].x - mil);
    assert!(text(22).min.x < off[2].x && text(22).max.x <= off[2].x + mil);
    // Only the canvas overlay draws it, never the sheet itself (which pictures are made from).
    let xf = Xf { screen: Pos2::new(400.0, 400.0), centre: Pos2::new(400.0, 400.0), zoom: 1.0 };
    let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
    let mut cache = SheetCache::default();
    cache.update(0, &project, 0, None, None);
    let drawn = scene(|p| sheet_cached(p, &xf, &cache, &sheet));
    assert!(!drawn.iter().any(|s| matches!(s, Shape::Rect(r) if (r.rect.width() - 7.0).abs() < 0.01)));
    // The same size at every zoom, centred on the point.
    for zoom in [0.05, 1.0, 8.0] {
        let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(200.0, 700.0), zoom };
        let shapes = scene(|p| label_mark(p, &xf, off[0]));
        let r = shapes.iter().find_map(|s| if let Shape::Rect(r) = s { Some(r.rect) } else { None }).expect("a box");
        assert!((r.center() - xf.p(off[0])).length() < 0.6 && (r.width() - 7.0).abs() < 0.01);
    }
}

#[test]
fn net_labels_on_bare_pins_get_a_line_under_the_name() {
    let at = pt(0, 0);
    let xf = Xf { screen: Pos2::new(500.0, 500.0), centre: Pos2::ZERO, zoom: 1.0 };
    let faces = [pcb::TextFont::Stroke, pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false }];
    let same = |p: Pos2, q: Pos2, a: Point, b: Point| ((p - xf.p(a)).length() < 0.01 && (q - xf.p(b)).length() < 0.01) || ((p - xf.p(b)).length() < 0.01 && (q - xf.p(a)).length() < 0.01);
    for face in faces {
        for angle in [0.0, 90.0, 180.0, 270.0] {
            for justify in [sch::Justify::BottomLeft, sch::Justify::BottomRight] {
                let l = sch::Label { at, text: "NET".into(), angle, size: 0, justify, font: face.clone() };
                let sheet = sheet_of(vec![
                    net_pin(1, at, "R1"),
                    sch::Item { id: Id(2), origin: None, style: Default::default(), kind: sch::Kind::NetLabel(l.clone()) },
                ]);
                let lines = coppercraft_model::contact::bare_pin_lines(&sheet);
                let [a, b] = lines.get(&Id(2)).copied().unwrap_or_else(|| panic!("no line for {angle} {justify:?} {face:?}"));
                let (drawn, anchor) = l.readable();
                let w = (sch::text_ems("NET") * sch::EM * l.height() as f64) as i64;
                let dir = pt(1, 0).rotated(drawn);
                let want = if anchor.0 == 0.0 { [l.at, l.at + dir * w] } else { [l.at - dir * w, l.at] };
                assert_eq!([a, b], want, "{angle} {justify:?} {face:?}");
                let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
                let mut cache = SheetCache::default();
                cache.update(0, &project, 0, None, None);
                let shapes = scene(|p| sheet_cached(p, &xf, &cache, &sheet));
                // The default font is egui's on the canvas, so there the line is as long as the drawn name.
                let [a, b] = if face.is_stroke() {
                    let drawn = shapes.iter().find_map(|s| match s { Shape::Text(t) if t.galley.text() == "NET" => Some(t.galley.size().x), _ => None }).expect("the name");
                    let h = l.height();
                    l.underline_of((f64::from(drawn / xf.len(h)) * h as f64) as i64).unwrap()
                } else {
                    [a, b]
                };
                let stroke = shapes.iter().find_map(|s| match s {
                    Shape::LineSegment { points, stroke } if same(points[0], points[1], a, b) => Some(stroke.clone()),
                    _ => None,
                }).unwrap_or_else(|| panic!("no canvas line for {angle} {justify:?} {face:?}"));
                assert_eq!(stroke.color, rgb(NET_LABEL));
                assert!(stroke.width < xf.len(254_000), "the line is thinner than a wire");
            }
        }
    }
}

#[test]
fn only_bare_pins_under_a_net_label_get_the_line() {
    let mil = 25_400;
    let at = pt(0, 0);
    let with = |justify| sch::Item {
        id: Id(2), origin: None, style: Default::default(),
        kind: sch::Kind::NetLabel(sch::Label { at, text: "NET".into(), angle: 0.0, size: 0, justify, font: Default::default() }),
    };
    let wired = sheet_of(vec![net_pin(1, at, "R1"), wire(2, at, pt(100 * mil, 0)), with(sch::Justify::BottomLeft)]);
    assert!(coppercraft_model::contact::bare_pin_lines(&wired).is_empty(), "a wire touches the pin");
    let on_wire = sheet_of(vec![wire(1, pt(-100 * mil, 0), pt(100 * mil, 0)), with(sch::Justify::BottomLeft)]);
    assert!(coppercraft_model::contact::bare_pin_lines(&on_wire).is_empty(), "the label is on a wire away from any pin");
    let xf = Xf { screen: Pos2::new(500.0, 500.0), centre: Pos2::ZERO, zoom: 1.0 };
    let canvas_underlines = |sheet: &sch::Sheet| {
        let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
        let mut cache = SheetCache::default();
        cache.update(0, &project, 0, None, None);
        scene(|p| sheet_cached(p, &xf, &cache, sheet)).iter().filter(|s| matches!(s, Shape::LineSegment { stroke, .. } if stroke.color == rgb(NET_LABEL) && stroke.width < xf.len(254_000))).count()
    };
    assert_eq!(canvas_underlines(&wired), 0, "a wired pin draws no line");
    assert_eq!(canvas_underlines(&on_wire), 0, "a label on a wire draws no line");
    for justify in [sch::Justify::MiddleLeft, sch::Justify::MiddleCentre, sch::Justify::MiddleRight, sch::Justify::TopLeft, sch::Justify::TopCentre, sch::Justify::TopRight] {
        let sheet = sheet_of(vec![net_pin(1, at, "R1"), with(justify)]);
        assert!(coppercraft_model::contact::bare_pin_lines(&sheet).is_empty(), "{justify:?} gets no line");
    }
    let bare = sheet_of(vec![net_pin(1, at, "R1"), with(sch::Justify::BottomLeft)]);
    assert!(coppercraft_model::contact::bare_pin_lines(&bare).contains_key(&Id(2)), "a bare pin gets a line");
    assert_eq!(canvas_underlines(&bare), 1, "a bare pin draws the line");
}

#[test]
fn a_wire_close_to_a_pin_is_joined_to_it_so_the_label_is_not_bare() {
    let mil = 25_400;
    let at = pt(0, 0);
    let far = at + pt(100 * mil, 0);
    // A wire ending 1 mil from the pin, as Altium designs have (up to 1.575 mil off): the
    // sheet's contact rule joins it to the pin, so the pin is wired and gets no line.
    let sheet = sheet_of(vec![net_pin(1, at, "R1"), net_pin(2, far, "R2"), wire(3, at + pt(mil, 0), far), label(4, at, "NET")]);
    let n = nets_of(&sheet);
    assert!(n.nets.iter().any(|net| net.pins.iter().any(|p| p.designator == "R1") && net.pins.iter().any(|p| p.designator == "R2")), "the wire joins both pins: {:?}", n.nets);
    assert!(coppercraft_model::contact::bare_pin_lines(&sheet).is_empty(), "R1 is wired, so its label is not on a bare pin");
}

#[test]
fn a_no_erc_cross_sits_under_the_net_name_at_its_pin() {
    let at = pt(0, 0);
    let xf = Xf { screen: Pos2::new(500.0, 500.0), centre: Pos2::ZERO, zoom: 1.0 };
    let sheet = sheet_of(vec![
        net_pin(1, at, "R1"),
        label(2, at, "NET"),
        sch::Item { id: Id(3), origin: None, style: Default::default(), kind: sch::Kind::NoErc { at, violation: None } },
    ]);
    let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
    let mut cache = SheetCache::default();
    cache.update(0, &project, 0, None, None);
    let shapes = scene(|p| sheet_cached(p, &xf, &cache, &sheet));
    let cross = shapes.iter().position(|s| matches!(s, Shape::LineSegment { stroke, .. } if stroke.color == Color32::RED)).expect("the cross");
    let word = shapes.iter().position(|s| matches!(s, Shape::Text(t) if t.galley.text() == "NET")).expect("the name");
    assert!(cross < word, "the name draws over the cross: {cross} then {word}");
}

#[test]
fn net_colors_follow_the_netlist() {
    let mil = 25_400;
    let sheet = sheet_of(vec![
        wire(1, pt(0, 0), pt(1000 * mil, 0)),
        wire(2, pt(500 * mil, 0), pt(500 * mil, 500 * mil)), // starts on wire 1's side
        wire(3, pt(0, 3000 * mil), pt(1000 * mil, 3000 * mil)),
        wire(4, pt(0, 6000 * mil), pt(1000 * mil, 6000 * mil)),
        label(5, pt(0, 3000 * mil), "SIG"),
        label(6, pt(0, 6000 * mil), "SIG"), // same name, so wire 4 joins wire 3
        label(7, pt(0, 0), "CLK"),
        net_pin(8, pt(0, 0), "R1"),
        net_pin(9, pt(0, 3000 * mil), "R2"),
    ]);
    let n = nets_of(&sheet);
    let c = net_colors(&sheet, &SheetNets { items: &n.items, sheet: 0 }, true, &Default::default());
    assert_eq!(c[0], c[1]);
    assert!(c[0].is_some() && c[2].is_some());
    assert_ne!(c[0], c[2]);
    assert_eq!(c[2], c[3]);
    assert_eq!((c[4], c[5]), (None, None), "only wires are coloured");
}

#[test]
fn net_color_override_colours_only_the_named_net() {
    let mil = 25_400;
    let sheet = sheet_of(vec![
        wire(1, pt(0, 0), pt(1000 * mil, 0)),
        wire(2, pt(0, 3000 * mil), pt(1000 * mil, 3000 * mil)),
        label(3, pt(0, 3000 * mil), "SIG"),
        label(4, pt(0, 0), "CLK"),
        net_pin(5, pt(0, 0), "R1"),
        net_pin(6, pt(0, 3000 * mil), "R2"),
    ]);
    let n = nets_of(&sheet);
    let nets = SheetNets { items: &n.items, sheet: 0 };
    let over: std::collections::BTreeMap<String, [u8; 3]> = [("SIG".to_string(), [255, 0, 0])].into();
    let c = net_colors(&sheet, &nets, false, &over);
    assert_eq!(c[0], None, "a net without an override keeps the sheet colour");
    assert_eq!(c[1], Some(Color32::from_rgb(255, 0, 0)));
    let both = net_colors(&sheet, &nets, true, &over);
    assert!(both[0].is_some());
    assert_eq!(both[1], c[1], "an override beats the automatic colour");
    assert_eq!(parse_colour("#00ff80"), Some([0, 255, 128]));
    assert_eq!(parse_colour("Red"), Some([220, 30, 30]));
    assert_eq!(parse_colour("nope"), None);
}

#[test]
fn show_net_colors_recolours_wires_and_their_junctions() {
    let _held = NET_COLOURS.lock();
    let mil = 25_400;
    let sheet = sheet_of(vec![
        wire(1, pt(0, 0), pt(1000 * mil, 0)),
        wire(2, pt(500 * mil, 0), pt(500 * mil, 500 * mil)), // a T: an automatic junction at its foot
        wire(3, pt(0, 3000 * mil), pt(1000 * mil, 3000 * mil)),
        label(4, pt(0, 0), "CLK"),
        label(5, pt(0, 3000 * mil), "SIG"),
        net_pin(6, pt(0, 0), "R1"),
        net_pin(7, pt(0, 3000 * mil), "R2"),
    ]);
    let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
    let mut cache = SheetCache::default();
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(0.0, 0.0), zoom: 0.02 };
    let mut draw = |on: bool| {
        SHOW_NET_COLORS.store(on, std::sync::atomic::Ordering::Relaxed);
        assert!(cache.update(0, &project, 0, None, None));
        let shapes = scene(|p| sheet_cached(p, &xf, &cache, &sheet));
        SHOW_NET_COLORS.store(false, std::sync::atomic::Ordering::Relaxed);
        let lines_to_match = [
            [xf.p(pt(0, 0)), xf.p(pt(1000 * mil, 0))],
            [xf.p(pt(500 * mil, 0)), xf.p(pt(500 * mil, 500 * mil))],
            [xf.p(pt(0, 3000 * mil)), xf.p(pt(1000 * mil, 3000 * mil))],
        ];
        let mut lines: Vec<Color32> = shapes.iter().filter_map(|shape| {
            let Shape::Path(path) = shape else { return None };
            if let egui::epaint::ColorMode::Solid(color) = path.stroke.color
                && lines_to_match.iter().any(|points| path.points.as_slice() == points)
            {
                return Some(color);
            }
            None
        }).collect();
        lines.dedup();
        let dots: Vec<Color32> = shapes.iter().filter_map(|shape| {
            if let Shape::Circle(circle) = shape && circle.center == xf.p(pt(500 * mil, 0)) {
                Some(circle.fill)
            } else {
                None
            }
        }).collect();
        (lines, dots)
    };
    let (lines, dots) = draw(false);
    assert_eq!((lines, dots), (vec![rgb(WIRE)], vec![rgb(WIRE)]), "off: wires and the junction are navy");
    let (lines, dots) = draw(true);
    assert_eq!(lines.len(), 2, "on: two nets, two colours");
    assert_eq!(dots, vec![lines[0]], "the junction takes its net's colour");
}

#[test]
fn a_junction_hidden_from_the_compiler_has_no_net_colour() {
    let mil = 25_400;
    let joint = pt(500 * mil, 0);
    let sheet = sheet_of(vec![
        wire(1, pt(0, 0), pt(1000 * mil, 0)),
        wire(2, pt(500 * mil, -500 * mil), pt(500 * mil, 500 * mil)),
        label(3, pt(0, 0), "CLK"),
        label(4, pt(500 * mil, 500 * mil), "SIG"),
        net_pin(5, pt(0, 0), "R1"),
        net_pin(6, pt(500 * mil, 500 * mil), "R2"),
        sch::Item { id: coppercraft_model::Id(7), origin: None, style: Default::default(), kind: sch::Kind::Junction { at: joint } },
        sch::Item { id: coppercraft_model::Id(8), origin: None, style: Default::default(), kind: sch::Kind::CompileMask {
            a: joint - pt(10 * mil, 10 * mil), b: joint + pt(10 * mil, 10 * mil),
        } },
    ]);
    let nets = nets_of(&sheet);
    let colours = net_colors(&sheet, &SheetNets { items: &nets.items, sheet: 0 }, true, &Default::default());
    assert!(colours[0].is_some() && colours[1].is_some());
    assert_ne!(colours[0], colours[1]);
    assert!(!junction_colours(&sheet, &sch::junction_points(&sheet), &colours).contains_key(&joint));
}

#[test]
fn grips_sit_at_wire_vertices_and_the_nearest_is_hit() {
    let mil = 25_400;
    let sheet = sheet_of(vec![wire(1, pt(0, 0), pt(1000 * mil, 0)), wire(2, pt(0, 500 * mil), pt(300 * mil, 500 * mil))]);
    let g = sheet_grips(&sheet, &[1]);
    assert_eq!(g.iter().map(|g| (g.id, g.index, g.at)).collect::<Vec<_>>(), vec![(1, 0, pt(0, 0)), (1, 1, pt(1000 * mil, 0))], "only the selected wire's vertices");
    assert_eq!(grip_at(&sheet, &[1, 2], pt(990 * mil, 5 * mil), 20 * mil).map(|g| (g.id, g.index)), Some((1, 1)));
    assert_eq!(grip_at(&sheet, &[1, 2], pt(500 * mil, 0), 20 * mil), None, "mid-segment is not a grip");
}

#[test]
fn the_highlight_wins_over_net_colours() {
    let mil = 25_400;
    let sheet = sheet_of(vec![wire(1, pt(0, 0), pt(1000 * mil, 0)), wire(2, pt(0, 3000 * mil), pt(1000 * mil, 3000 * mil))]);
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(0.0, 0.0), zoom: 0.02 };
    let glow = Color32::from_rgba_unmultiplied(0, 0xB4, 0xFF, 130);
    let cache = SheetCache {
        colors: Some(vec![Some(Color32::RED), Some(Color32::GREEN)]),
        ..Default::default()
    };
    let shapes = scene(|p| sheet_glow(p, &xf, &cache, &sheet, &[1, 2], glow, 2.5));
    let strokes: Vec<Color32> = shapes.iter().filter_map(|s| if let Shape::Path(path) = s { if let egui::epaint::ColorMode::Solid(c) = path.stroke.color { Some(c) } else { None } } else { None }).collect();
    assert_eq!(strokes, vec![glow, glow], "net-coloured wires take the highlight colour");
}

/// The selected layer is painted over every other one; only pads, vias and holes go over it,
/// and from the top or the bottom that side's own silk.
#[test]
fn the_selected_layer_is_painted_over_the_others() {
    use pcb::Layer::*;
    let all = [Copper(0), Copper(1), Copper(2), Copper(3), Plane(1), TopOverlay, BottomOverlay, TopSolder, BottomSolder, TopPaste, KeepOut, DrillDrawing, Mechanical(13), Mechanical(15), Mechanical(16), MultiLayer];
    for active in all.into_iter().filter(|l| *l != MultiLayer) {
        let own = match active { Copper(0) => vec![TopOverlay], Copper(3) => vec![BottomOverlay], _ => vec![] };
        let want: Vec<_> = [active, MultiLayer].into_iter().chain(own).collect();
        let order = paint_order(all.to_vec(), active);
        assert_eq!(order[order.len() - want.len()..], want, "{active:?}: {order:?}");
    }
}

/// A faded layer has one even colour: its tracks and pads are opaque in a faded colour, so they do not
/// add up where they overlap. A pour, one shape, stays see-through for the layers under it.
#[test]
fn a_dimmed_layer_does_not_brighten_where_its_copper_overlaps() {
    let (l, mm) = (pcb::Layer::Copper(1), 1_000_000);
    let track = |a, b| pcb::Kind::Track { layer: l, a, b, width: mm / 4 };
    let square = vec![pt(0, 0), pt(mm, 0), pt(mm, mm), pt(0, mm)];
    let pour = pcb::Kind::Pour(pcb::Pour {
        name: "P".into(), layer: l, fill: vec![coppercraft_model::geom::Polygon::new(square.clone())].into(),
        outline: square, net: None, order: 0, remove_islands: false, settings: Default::default(), poured: 0,
    });
    let kinds = [track(pt(0, 0), pt(mm, 0)), track(pt(mm, 0), pt(mm, mm)), pour];
    let items = kinds.into_iter().zip(1..).map(|(kind, id)| pcb::Item { id: coppercraft_model::Id(id), origin: None, net: None, kind }.into()).collect();
    let b = pcb::Board { items, ..Default::default() };
    let xf = Xf { screen: Pos2::new(350.0, 350.0), centre: Pos2::ZERO, zoom: 1.0 };
    let looks = [LayerLook { dim: 0.4, ..LayerLook::new(l, rgb(0x0000FF), true) }];
    let shapes = scene(|p| board(p, &xf, &b, &looks, pcb::Layer::Copper(0), None));
    let copper: Vec<Color32> = shapes.iter().filter_map(|s| match s {
        Shape::Circle(c) => Some(c.fill),
        _ => None,
    }).collect();
    let want = rgb(0x0000FF).gamma_multiply(0.4);
    let grey = (0.6 * f32::from(palette().dim_ground(false).r())).round() as u8;
    assert_eq!(copper, [Color32::from_rgb(grey, grey, want.b() + grey); 4]);
    assert!(shapes.iter().any(|s| matches!(s, Shape::Mesh(m) if m.vertices.iter().any(|v| v.color.a() == want.a()))));
}

/// An internal plane covers the whole board, so it is painted at its own depth in the stack:
/// under the copper, silk and drawings above it, whichever layer is active.
#[test]
fn an_internal_plane_is_painted_at_its_depth_in_the_stack() {
    use pcb::Layer::*;
    let all = vec![Copper(0), Plane(0), Copper(2), Plane(1), Copper(4), TopOverlay, BottomOverlay, TopSolder, KeepOut, Mechanical(1), MultiLayer];
    for active in all.clone() {
        let order: Vec<_> = paint_order(all.clone(), active).into_iter().filter(|l| *l != active).collect();
        let want: Vec<_> = [Copper(4), Plane(1), Copper(2), Plane(0), Copper(0)].into_iter().filter(|l| *l != active).collect();
        assert_eq!(order.iter().copied().filter(|l| matches!(l, Copper(_) | Plane(_))).collect::<Vec<_>>(), want, "{active:?}: {order:?}");
        let at = |l| order.iter().position(|x| *x == l);
        for above in [TopOverlay, TopSolder, KeepOut, Mechanical(1)].into_iter().filter(|l| *l != active) {
            assert!(at(above) > at(Plane(0)), "{active:?}: {order:?}");
        }
    }
}

/// A bottom-side part's courtyard is on the bottom courtyard layer, painted below the top
/// copper and dimmed with the far side; the top one stays above.
#[test]
fn courtyards_follow_their_part_in_layer_and_paint_order() {
    use pcb::Layer::*;
    let line = pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::COURTYARD, a: pt(0, 0), b: pt(1_000_000, 0), width: 50_000 } };
    let part = |mirror| pcb::Component { part: Default::default(), id: coppercraft_model::Id(2), origin: None, designator: "C1".into(), placement: coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror }, footprint: coppercraft_model::pcb::Footprint { items: vec![line.clone()], ..Default::default() }, params: vec![], unique_id: String::new(), locked: false };
    let b = pcb::Board { components: vec![part(false).into(), part(true).into()], ..Default::default() };
    let layers: Vec<pcb::Layer> = primitives(&b, true).into_iter().map(|p| p.0).collect();
    assert_eq!(layers, [Mechanical(15), Mechanical(16)]);
    let order = paint_order(vec![Copper(0), Copper(1), Mechanical(15), Mechanical(16), TopOverlay], Copper(0));
    let at = |l| order.iter().position(|x| *x == l).unwrap();
    assert!(at(Mechanical(16)) < at(Copper(1)) && at(Mechanical(16)) < at(Copper(0)), "{order:?}");
    assert!(at(Mechanical(15)) > at(Copper(1)), "{order:?}");
    assert!(bottom_side(Mechanical(16)) && !bottom_side(Mechanical(15)));
}

/// A part with one 3D body, a 2 mm square on Mechanical 13, and a Comment of 10k.
fn bodied() -> pcb::Board {
    let body = pcb::Body { model: None, layer: pcb::Layer::Mechanical(13), outline: vec![pt(0, 0), pt(2_000_000, 0), pt(2_000_000, 2_000_000), pt(0, 2_000_000)], standoff: 0, height: 1_000_000, params: vec![], placement: None, file: String::new(), origin: None };
    let c = pcb::Component { part: Default::default(),
        id: coppercraft_model::Id(1),
        origin: None,
        designator: "R1".into(),
        placement: coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false },
        footprint: pcb::Footprint { bodies: vec![body], ..Default::default() },
        params: vec![coppercraft_model::Param { name: "Comment".into(), value: "10k".into() }],
        unique_id: String::new(),
        locked: false,
    };
    pcb::Board { components: vec![c].into_iter().map(Into::into).collect(), ..Default::default() }
}

#[test]
fn special_strings_show_the_parts_values() {
    let b = bodied();
    let c = &b.components[0];
    assert_eq!(part_text::special(c, ".Designator"), "R1");
    assert_eq!(part_text::special(c, ".comment"), "10k");
    // No such parameter, or not a special string: drawn as typed.
    assert_eq!(part_text::special(c, ".Mfr"), ".Mfr");
    assert_eq!(part_text::special(c, "TOP"), "TOP");
}

#[test]
fn three_d_bodies_draw_their_outline_and_hide_with_the_view_option() {
    let _held = BODIES_OFF.lock();
    let b = bodied();
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(0.0, 0.0), zoom: 1.0 };
    let mech = |visible: bool| [LayerLook::new(pcb::Layer::Mechanical(13), rgb(0xFF00FF), visible)];
    let paths = |looks: &[LayerLook]| scene(|p| board(p, &xf, &b, looks, pcb::Layer::Copper(0), None)).iter().filter(|s| matches!(s, Shape::Path(_))).count();
    assert_eq!(paths(&mech(true)), 1, "the body's outline");
    assert_eq!(paths(&mech(false)), 0, "hidden with its layer");
    SHOW_BODIES.store(false, std::sync::atomic::Ordering::Relaxed);
    let off = paths(&mech(true));
    SHOW_BODIES.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(off, 0, "3D Bodies off");
}

#[test]
fn show_hidden_fields_writes_the_parameters_a_part_does_not_draw() {
    let part = |shown: Option<Vec<coppercraft_model::params::ParamText>>| sch::Component {
        designator: "R1".into(),
        part: 1,
        part_count: 1,
        placement: coppercraft_model::geom::Placement { at: pt(0, 0), rotation: 0.0, mirror: false },
        symbol: sch::Symbol::default(),
        lib_ref: "RES".into(),
        description: String::new(),
        params: ["Designator=R1", "Comment=10k", "Mfr=Acme", "Tol=1%"].iter().map(|kv| { let (n, v) = kv.split_once('=').unwrap(); coppercraft_model::Param { name: n.into(), value: v.into() } }).collect(),
        footprints: vec![],
        unique_id: String::new(), attrs: Default::default(),
        shown,
    };
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(0.0, 0.0), zoom: 1.0 };
    let texts = |c: &sch::Component, on: bool| {
        SHOW_HIDDEN_FIELDS.store(on, std::sync::atomic::Ordering::Relaxed);
        let n = scene(|p| component(p, &xf, c, sch::component_labels(c), &sch::Font::default())).iter().filter(|s| matches!(s, Shape::Text(_))).count();
        SHOW_HIDDEN_FIELDS.store(false, std::sync::atomic::Ordering::Relaxed);
        n
    };
    let c = part(None);
    let (off, on) = (texts(&c, false), texts(&c, true));
    assert_eq!(on, off + 2, "Mfr and Tol appear");
    // A parameter the part already draws is not written twice.
    let shown = vec![coppercraft_model::params::ParamText { name: "Mfr".into(), at: pt(0, 0), size: 1_270_000, angle: 0.0, justify: Default::default(), show_name: false, font: None }];
    let c = part(Some(shown));
    assert_eq!(texts(&c, true), texts(&c, false) + 1, "only Tol is added");
    // View > Show Parameters off: Mfr goes, the designator and comment stay.
    let shown = texts(&c, false);
    SHOW_PARAMETERS.store(false, std::sync::atomic::Ordering::Relaxed);
    let hidden = texts(&c, false);
    SHOW_PARAMETERS.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(hidden, shown - 1);
    // Show Differential Pair Identifiers off hides the directive CopperCraft places (it has no name).
    let q = coppercraft_model::Param { name: "DifferentialPair".into(), value: "USB".into() };
    let pair = sch::Kind::ParameterSet(sch::ParameterSet { at: Point { x: 0, y: 0 }, angle: 0.0, name: String::new(), params: vec![q], ..Default::default() });
    let set = |on| SHOW_DIFF_PAIRS.store(on, std::sync::atomic::Ordering::Relaxed);
    set(false);
    let off = sch_shown(&pair);
    set(true);
    assert!(!off && sch_shown(&pair));
}

#[test]
fn a_selected_diagonal_track_is_outlined_as_a_capsule_not_its_box() {
    let mm = 1_000_000;
    let (a, b, w) = (pt(0, 0), pt(10 * mm, 10 * mm), mm / 4);
    let item = pcb::Item { id: coppercraft_model::Id(7), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b, width: w } };
    let board = pcb::Board { items: vec![item].into_iter().map(Into::into).collect(), ..Default::default() };
    let rings = board_item_outline(&board, 7, 0).unwrap();
    assert_eq!(rings.len(), 1);
    // Every outline point hugs the segment, so none sits at the box corners.
    assert!(rings[0].iter().all(|q| seg_dist(*q, a, b) <= (w / 2) as f64 + 2.0), "{:?}", rings[0]);
    let bx: coppercraft_model::geom::Rect = rings[0].iter().copied().collect();
    assert!(bx.max.x >= 10 * mm && bx.min.x <= 0);
    assert!(!rings[0].iter().any(|q| q.x > 9 * mm && q.y < mm), "no point near the lower right box corner");
    // Hit tests follow the shape too: the box corner is a miss, the track a hit.
    assert_eq!(pick_board(&board, pt(9 * mm, mm), 100_000), None);
    assert_eq!(pick_board(&board, pt(5 * mm, 5 * mm), 100_000), Some(7));
    // Boards with an arc: the band follows the arc.
    let arc = coppercraft_model::geom::Arc::from_angles(pt(0, 0), 5 * mm, 0.0, 90.0);
    let b2 = pcb::Board { items: vec![pcb::Item { id: coppercraft_model::Id(8), origin: None, net: None, kind: pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc, width: w } }].into_iter().map(Into::into).collect(), ..Default::default() };
    let band = &board_item_outline(&b2, 8, 0).unwrap()[0];
    assert!(band.iter().all(|q| ((q.distance(pt(0, 0)) - 5.0 * mm as f64).abs()) <= (w / 2) as f64 + 2.0 || q.distance(arc.start_point()) <= (w / 2 + 2) as f64 || q.distance(arc.end_point()) <= (w / 2 + 2) as f64));
    assert_eq!(pick_board(&b2, pt(5 * mm, 5 * mm), 100_000), None, "the box corner of the arc is a miss");
    assert_eq!(pick_board(&b2, Point::polar(pt(0, 0), 5 * mm, 45.0), 100_000), Some(8));
}

#[test]
fn a_rotated_part_is_outlined_by_its_own_pads_not_an_axis_aligned_box() {
    let mm = 1_000_000;
    let pad = |x: i64| pcb::Item { id: coppercraft_model::Id(0), origin: None, net: None, kind: pcb::Kind::Pad(pcb::Pad { name: "1".into(), at: pt(x, 0), angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(mm * 8 / 10, mm * 6 / 10), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }) };
    let fp = pcb::Footprint { name: "0603".into(), items: vec![pad(-mm), pad(mm)], ..Default::default() };
    let placement = coppercraft_model::geom::BoardPlacement { at: pt(10 * mm, 10 * mm), rotation: 23.0, mirror: false };
    let c = pcb::Component { part: Default::default(), id: coppercraft_model::Id(5), origin: None, designator: "R203".into(), placement, footprint: fp, params: vec![], unique_id: "u".into(), locked: false };
    let board = pcb::Board { components: vec![c.clone()].into_iter().map(Into::into).collect(), ..Default::default() };
    let rings = board_item_outline(&board, 5, 0).unwrap();
    assert_eq!(rings.len(), 2, "one outline per pad");
    // Each pad's first edge runs at the part's 23 degrees.
    for r in &rings {
        let (d, e) = (r[1] - r[0], r[2] - r[1]);
        assert!((((d.y as f64).atan2(d.x as f64).to_degrees()) - 23.0).abs() < 0.01, "{r:?}");
        assert!(((d.x * e.x + d.y * e.y) as f64).abs() / (d.distance(pt(0, 0)) * e.distance(pt(0, 0))) < 1e-4, "square corners");
    }
    // The old box's corner is empty copper and a miss; between the pads is a hit.
    let fb = footprint_box(&c);
    assert!(fb.max.x - fb.min.x > 2 * mm);
    assert_eq!(pick_board(&board, pt(fb.max.x, fb.max.y), 50_000), None);
    assert_eq!(pick_board(&board, pt(fb.min.x, fb.max.y), 50_000), None);
    assert_eq!(pick_board(&board, c.placement.at, 50_000), Some(5));
    // A turned text outlines as its turned box.
    let t = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(0, 0), text: "R203".into(), height: mm, width: None, stroke: mm / 10, angle: 23.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    let r = text_ring(&t);
    let d = r[1] - r[0];
    assert!((((d.y as f64).atan2(d.x as f64).to_degrees()) - 23.0).abs() < 0.01, "{r:?}");
}

#[test]
fn layer_tabs_follow_the_stack_and_the_mechanical_layers_in_use() {
    use pcb::Layer::*;
    let sl = |l: pcb::Layer, name: &str| pcb::StackLayer { layer: Some(l), name: name.into(), kind: pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = pcb::Board::default();
    b.stack.layers = vec![sl(Copper(0), ""), sl(Copper(1), ""), sl(Copper(2), "GND"), sl(Copper(3), "")];
    let tabs = board_layers(&b, &[Mechanical(13), Copper(0), Mechanical(2), DrillDrawing]);
    let names: Vec<&str> = tabs.iter().map(|t| t.1.as_str()).collect();
    assert_eq!(&names[..7], ["Top Layer", "Mid-Layer 1", "GND", "Bottom Layer", "Mechanical 1", "Mechanical 2", "Mechanical 13"]);
    assert_eq!(names.last(), Some(&"Multi-Layer"));
    assert_eq!(layer_color(Copper(3), 4), rgb(0x0000FF));
    assert_ne!(layer_color(Copper(1), 4), layer_color(Copper(2), 4));
    assert_ne!(layer_color(Mechanical(2), 4), layer_color(Mechanical(13), 4));
    // A board without a stack still gets top and bottom.
    assert_eq!(board_layers(&pcb::Board::default(), &[])[..2].iter().map(|t| t.0).collect::<Vec<_>>(), [Copper(0), Copper(1)]);
}

#[test]
fn pcb_labels_follow_copper_visibility_and_paint_order() {
    let (top, inner, multi) = (pcb::Layer::Copper(0), pcb::Layer::Copper(1), pcb::Layer::MultiLayer);
    let mm = 1_000_000;
    let outline = vec![pt(-4 * mm, -2 * mm), pt(4 * mm, -2 * mm), pt(4 * mm, 2 * mm), pt(-4 * mm, 2 * mm)];
    let item = |id, net, kind| pcb::Item { id: coppercraft_model::Id(id), origin: None, net, kind }.into();
    let b = pcb::Board {
        nets: ["Signal", "Via"].map(|name| pcb::Net { name: name.into() }).into(),
        items: vec![
            item(1, Some(pcb::NetId(0)), pcb::Kind::Track { layer: inner, a: pt(-3 * mm, 0), b: pt(3 * mm, 0), width: mm / 2 }),
            item(2, None, pcb::Kind::Pour(pcb::Pour {
                name: "Top copper".into(), layer: top, fill: vec![coppercraft_model::geom::Polygon::new(outline.clone())].into(),
                outline, net: None, order: 0, remove_islands: false, settings: Default::default(), poured: 0,
            })),
            item(3, Some(pcb::NetId(1)), pcb::Kind::Via(pcb::Via { at: pt(0, mm), diameter: mm, hole: mm / 2, from: top, to: inner, mask: Default::default() })),
            item(4, None, pcb::Kind::Fill { layer: pcb::Layer::TopSolder, a: pt(-mm, mm / 2), b: pt(mm, 3 * mm / 2), angle: 0.0 }),
            item(5, None, pcb::Kind::Pad(pcb::Pad {
                name: "1".into(), at: pt(0, 0), angle: 0.0, layer: inner, shape: pcb::PadShape::Rect,
                size: pt(2 * mm, mm), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None,
            })),
        ],
        ..Default::default()
    };
    let xf = Xf { screen: Pos2::new(350.0, 350.0), centre: Pos2::ZERO, zoom: 1.0 };
    let shapes = |active, inner_visible| {
        let looks = [
            LayerLook::new(top, rgb(0xFF0000), true),
            LayerLook::new(inner, rgb(0x0000FF), inner_visible),
            LayerLook::new(multi, rgb(0xC0C0C0), true),
            LayerLook::new(pcb::Layer::TopSolder, rgb(0x00FF00), true),
        ];
        scene(|p| board(p, &xf, &b, &looks, active, None))
    };
    let label = |shapes: &[Shape], name: &str| shapes.iter().position(|s| matches!(s, Shape::Text(t) if t.galley.job.text == name));
    let pour = |shapes: &[Shape]| shapes.iter().position(|s| matches!(s, Shape::Mesh(m) if m.vertices.iter().any(|v| v.color.r() > 0 && v.color.a() == 255))).unwrap();
    let foreground = shapes(top, true);
    assert!(label(&foreground, "Signal").unwrap() < pour(&foreground), "opaque foreground copper covers inner-layer labels");
    let inner_active = shapes(inner, true);
    assert!(pour(&inner_active) < label(&inner_active, "Signal").unwrap(), "the active copper layer and its labels come forward");
    let pad = inner_active.iter().position(|s| matches!(s, Shape::Rect(r) if r.fill == rgb(0x0000FF))).unwrap();
    assert!(label(&inner_active, "Signal").unwrap() < pad, "same-layer pads cover labels on incoming tracks");
    assert_eq!(label(&shapes(top, false), "Signal"), None);
    let mask = foreground.iter().position(|s| matches!(s, Shape::Rect(r) if r.fill == rgb(0x00FF00))).unwrap();
    let hole = foreground.iter().position(|s| matches!(s, Shape::Circle(c) if c.fill == rgb(0x404040))).unwrap();
    assert!(mask < hole, "the drill stays visible through later layers");
    assert!(hole < label(&foreground, "Via").unwrap(), "a via label remains legible over its drill hole");
}

#[test]
fn cached_picking_obeys_the_filter_and_tracks_edits() {
    let text = pcb::Text { on_baseline: false,
        layer: pcb::Layer::TopOverlay, at: pt(0, 0), text: "TEST".into(),
        height: 1_000_000, width: None, stroke: 100_000, angle: 30.0, mirror: false, font: Default::default(), text_box: None,
    };
    let mut board = pcb::Board {
        items: vec![pcb::Item { id: coppercraft_model::Id(11), origin: None, net: None, kind: pcb::Kind::Text(text) }.into()],
        ..Default::default()
    };
    let mut cache = BoardPickCache::default();
    cache.update(0, 0, &board);
    let q = pt(0, 0);
    let tol = 250_000;
    let look = |cache: &BoardPickCache, board: &pcb::Board, q: Point, on: bool| under(board, q, tol, &Look { cache, active: None, shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|_| on }).first().map(|u| u.id);
    assert_eq!(pick_board(&board, q, tol), Some(11));
    assert_eq!(look(&cache, &board, q, true), Some(11));
    assert_eq!(look(&cache, &board, q, false), None);
    if let pcb::Kind::Text(t) = &mut board.items[0].kind {
        t.at = pt(10_000_000, 0);
    }
    cache.update(1, 0, &board);
    assert_eq!(look(&cache, &board, q, true), None);
    assert_eq!(look(&cache, &board, pt(10_000_000, 0), true), Some(11));
}

/// A slot drawn as edges, one that runs over the board's edge and a cutout in a footprint are
/// all open: no black over them, and a line round each edge.
#[test]
fn cutouts_are_openings_in_the_board_shape() {
    let mm = |v: i64| v * 1_000_000;
    let rect = |x0, y0, x1, y1| vec![pt(mm(x0), mm(y0)), pt(mm(x1), mm(y0)), pt(mm(x1), mm(y1)), pt(mm(x0), mm(y1))];
    let edges = |r: Vec<Point>| -> Vec<pcb::Edge> { (0..4).map(|i| pcb::Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect() };
    let cut = pcb::Kind::Region { layer: pcb::Layer::MultiLayer, polygon: coppercraft_model::geom::Polygon::new(rect(-1, -1, 1, 1)), kind: pcb::RegionKind::BoardCutout };
    let part = pcb::Component {
        footprint: pcb::Footprint { items: vec![pcb::Item { id: coppercraft_model::Id(2), origin: None, net: None, kind: cut }], ..Default::default() },
        placement: coppercraft_model::geom::BoardPlacement { at: pt(mm(15), mm(5)), rotation: 0.0, mirror: false },
        part: Default::default(), id: coppercraft_model::Id(1), origin: None, designator: "J1".into(), params: vec![], unique_id: String::new(), locked: false,
    };
    let mut b = pcb::Board { outline: edges(rect(0, 0, 20, 10)), ..Default::default() };
    let black = |b: &pcb::Board, q: Point| {
        let mut c = BoardCache::default();
        c.update(0, b);
        let on = c.shape.tris.chunks(3).any(|t| inside(&[0, 1, 2].map(|i| c.shape.pts[t[i] as usize]), q));
        (on, c.edges.len())
    };
    assert_eq!(black(&b, pt(mm(3), mm(4))), (true, 1));
    b.cutouts = vec![edges(rect(2, 2, 5, 8)), edges(rect(8, 6, 10, 12))];
    b.components.push(part.into());
    for open in [pt(mm(3), mm(4)), pt(mm(9), mm(8)), pt(mm(15) + 100_000, mm(5))] {
        assert_eq!(black(&b, open), (false, 3), "{open:?} is an opening");
    }
    assert_eq!(black(&b, pt(mm(12), mm(4))), (true, 3));
}

/// A large imported board with cut corners, seen from far off. Its edges meet to within a hair
/// (each runs `over` nm past the start of the next), so on screen the line turns back on itself
/// for a fraction of a pixel. No join may shoot out of the outline.
#[test]
fn a_zoomed_out_outline_stays_inside_its_own_bounds() {
    let mm = |v: f64| (v * 1e6) as i64;
    let (w, h, c) = (400.0, 300.0, 5.0);
    // Far from the origin, as an imported board often is.
    let (ox, oy) = (700.0, 500.0);
    let ring = [(c, 0.0), (w - c, 0.0), (w, c), (w, h - c), (w - c, h), (c, h), (0.0, h - c), (0.0, c)].map(|(x, y)| pt(mm(ox + x), mm(oy + y)));
    let ctx = egui::Context::default();
    let (mut worst, mut lost) = ((0.0_f32, 0.0_f32, 0), 0);
    for over in [0, 10, 100, 200, 1_000, 10_000] {
        let outline = (0..8).map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % 8]);
            pcb::Edge::Line { a, b: b + pt((b.x - a.x).signum() * over, (b.y - a.y).signum() * over) }
        }).collect();
        let b = pcb::Board { outline, ..Default::default() };
        let mut cache = BoardCache::default();
        cache.update(0, &b);
        for step in 0..400 {
            let zoom = 0.004 * 1.01_f32.powi(step);
            let xf = Xf { screen: Pos2::new(733.0, 411.0), centre: Pos2::new(mm(ox + w / 2.0) as f32 / NM_PER_MIL, mm(oy + h / 2.0) as f32 / NM_PER_MIL), zoom };
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1466.0, 822.0))), ..Default::default() }, |ui| {
                board_cached(ui.painter(), &xf, &mut cache, &b, &[], pcb::Layer::Copper(0), None);
            });
            out.textures_delta.clear();
            let bounds = egui::Rect::from_two_pos(xf.p(pt(mm(ox), mm(oy))), xf.p(pt(mm(ox + w), mm(oy + h))));
            for q in ctx.tessellate(out.shapes, 1.0).iter().filter_map(|c| if let egui::epaint::Primitive::Mesh(m) = &c.primitive { Some(m) } else { None }).flat_map(|m| &m.vertices) {
                let d = bounds.distance_to_pos(q.pos);
                lost += usize::from(!d.is_finite());
                if d.is_finite() && d > worst.0 {
                    worst = (d, zoom, over);
                }
            }
        }
    }
    assert!(worst.0 < 4.0 && lost == 0, "the outline reaches {} px outside itself at zoom {}, {} nm over; {lost} corners are nowhere", worst.0, worst.1, worst.2);
}

#[test]
fn only_the_dashes_in_view_are_drawn_and_they_stay_put() {
    let stroke = Stroke::new(1.0, Color32::WHITE);
    let ends = |shapes: Vec<Shape>| -> Vec<[Pos2; 2]> {
        shapes.into_iter().map(|s| if let Shape::LineSegment { points, .. } = s { points } else { panic!("a dash is a line") }).collect()
    };
    let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 50.0));
    // A square with only its top side in view, a million pixels long.
    let side = 1_000_000.0;
    let ring = |x: f32| [(x, 10.0), (x + side, 10.0), (x + side, 10.0 + side), (x, 10.0 + side), (x, 10.0)].map(|(x, y)| egui::pos2(x, y));
    let close = ends(dashes(view, &ring(-500_000.0), stroke, 6.0, 4.0));
    assert!((10..=12).contains(&close.len()), "{} dashes", close.len());
    assert!(close.iter().flatten().all(|q| q.y == 10.0 && view.expand(2.0).contains(*q)));
    assert!(close.contains(&[egui::pos2(20.0, 10.0), egui::pos2(26.0, 10.0)]));
    // Panned by 3 px, each dash moves by 3 px.
    let panned = ends(dashes(view, &ring(-499_997.0), stroke, 6.0, 4.0));
    assert!(panned.contains(&[egui::pos2(23.0, 10.0), egui::pos2(29.0, 10.0)]));
    // All in view, they go round the corners.
    let small = [(10.0, 10.0), (18.0, 10.0), (18.0, 20.0)].map(|(x, y)| egui::pos2(x, y));
    let expect = [[(10.0, 10.0), (16.0, 10.0)], [(18.0, 12.0), (18.0, 18.0)]].map(|l| l.map(|(x, y)| egui::pos2(x, y)));
    assert_eq!(ends(dashes(view, &small, stroke, 6.0, 4.0)), expect);
    assert!(dashes(view, &[egui::pos2(-9.0, -9.0), egui::pos2(300.0, -9.0)], stroke, 6.0, 4.0).is_empty());
}

#[test]
fn what_is_lit_is_a_net_a_part_or_one_of_its_pads() {
    let item = |id, kind| pcb::Item { id: coppercraft_model::Id(id), origin: None, net: None, kind };
    let track = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(1_000_000, 0), width: 200_000 };
    let footprint = pcb::Footprint { items: vec![item(1, track.clone()), item(2, track.clone())], ..Default::default() };
    let placement = coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false };
    let part = pcb::Component { part: String::new(), id: coppercraft_model::Id(7), origin: None, designator: "U1".into(), placement, footprint, params: vec![], unique_id: String::new(), locked: false };
    let b = pcb::Board { items: vec![item(5, track).into()], components: vec![part.into()], ..Default::default() };
    let mut c = BoardCache::default();
    c.update(1, &b);
    let count = c.prims.len();
    assert_eq!((c.owners[0], &c.owners[count - 2..], c.owners.len()), ((5, 0), &[(7, 1), (7, 2)][..], count));
    let shown = |lit: Lit| c.owners.iter().map(|o| lit.fade(*o, None)).filter(|a| *a == 1.0).count();
    assert_eq!(shown(None.into()), count, "nothing lit: all as it is");
    assert_eq!(shown(Some(pcb::NetId(3)).into()), 0);
    for (ids, lit) in [(vec![(5, 0)], 1), (vec![(7, 2)], 1), (vec![(7, 0)], 2), (vec![], 0)] {
        assert_eq!(shown(Lit { net: None, ids: Some(&ids.into_iter().collect()), rest: 0.1 }), lit);
    }
}

#[test]
fn the_board_cache_culls_to_the_view_and_rebuilds_on_a_new_key() {
    let track = |x: i64| pcb::Item { id: coppercraft_model::Id(x as u64), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(x, 0), b: pt(x + 1_000_000, 0), width: 200_000 } };
    let mut b = pcb::Board { items: vec![track(0), track(50_000_000)].into_iter().map(Into::into).collect(), ..Default::default() };
    let mut c = BoardCache::default();
    c.update(1, &b);
    let near = coppercraft_model::geom::Rect::new(pt(-1_000_000, -1_000_000), pt(2_000_000, 1_000_000));
    assert_eq!(c.cull(near), vec![0]);
    assert_eq!(c.cull(near.union(coppercraft_model::geom::Rect::new(pt(50_500_000, 0), pt(50_500_000, 0)))), vec![0, 1]);
    // The same key keeps the old drawing; a new key (an edit) picks up the change.
    b.items.push(track(1_500_000).into());
    c.update(1, &b);
    assert_eq!(c.cull(near).len(), 1);
    c.update(2, &b);
    assert_eq!(c.cull(near), vec![0, 2]);
}

#[test]
fn the_sheet_cache_rebuilds_on_a_new_key_and_boxes_cover_what_is_drawn() {
    let _held = NET_COLOURS.lock();
    let wire = |id: u64, x: i64| sch::Item { id: coppercraft_model::Id(id), origin: None, style: Default::default(), kind: sch::Kind::Wire { points: vec![pt(x, 0), pt(x + 10_000_000, 0)], style: Default::default() } };
    let tee = sch::Item { id: coppercraft_model::Id(3), origin: None, style: Default::default(), kind: sch::Kind::Wire { points: vec![pt(5_000_000, 0), pt(5_000_000, 5_000_000)], style: Default::default() } };
    let mut project = coppercraft_model::Project {
        sheets: vec![sheet_of(vec![wire(1, 0), wire(2, 500_000_000)]).into()],
        ..Default::default()
    };
    let mut c = SheetCache::default();
    assert!(c.update(1, &project, 0, None, None));
    assert!(c.junctions.is_empty());
    let near = coppercraft_model::geom::Rect::new(pt(-1_000_000, -1_000_000), pt(12_000_000, 1_000_000));
    let shown: Vec<bool> = c.boxes.iter().map(|b| b.is_none_or(|b| b.intersects(&near))).collect();
    assert_eq!(shown, vec![true, false], "the far wire is culled");
    // The same key keeps the old work; a new key (an edit) picks up the tee and its dot.
    project.sheets[0].items.push(tee.into());
    assert!(!c.update(1, &project, 0, None, None));
    assert!(c.update(2, &project, 0, None, None));
    assert_eq!(c.junctions, vec![pt(5_000_000, 0)]);
    assert_eq!(c.boxes.len(), 3);
}

#[test]
fn copper_under_the_cursor_reports_its_net() {
    let mut b = pcb::Board { nets: vec![pcb::Net { name: "VIN".into() }], ..Default::default() };
    let vin = b.net("VIN");
    let track = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(10_000_000, 0), width: 250_000 };
    let via = pcb::Kind::Via(pcb::Via { at: pt(0, 5_000_000), diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() });
    b.items.push(pcb::Item { id: coppercraft_model::Id(1), origin: None, net: vin, kind: track }.into());
    b.items.push(pcb::Item { id: coppercraft_model::Id(2), origin: None, net: None, kind: via }.into());
    let mut cache = BoardPickCache::default();
    cache.update(0, 0, &b);
    assert_eq!(cache.copper_at(&b, pt(5_000_000, 100_000), 0, &|_| Some(0)), Some(vin));
    assert_eq!(cache.copper_at(&b, pt(0, 5_200_000), 0, &|_| Some(0)), Some(None));
    assert_eq!(cache.copper_at(&b, pt(5_000_000, 2_000_000), 0, &|_| Some(0)), None);
    // Track ends and the via are places a route may start, each with its net.
    let a = anchors(&b, &|_| true, &|_| true);
    assert!(a.contains(&(pt(10_000_000, 0), 125_000, vin)) && a.contains(&(pt(0, 5_000_000), 300_000, None)));
}
#[test]
fn turned_fills_are_drawn_and_boxed_turned() {
    let mm = 1_000_000;
    let kind = pcb::Kind::Fill { layer: pcb::Layer::Copper(0), a: pt(-mm, -mm), b: pt(mm, mm), angle: 0.0 };
    let footprint = pcb::Footprint { name: "F".into(), items: vec![pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind }], ..Default::default() };
    let part = pcb::Component { part: Default::default(), id: coppercraft_model::Id(2), origin: None, designator: "U1".into(), placement: coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 45.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false };
    let b = pcb::Board { components: vec![part.into()], ..Default::default() };
    let (_, fill, _) = primitives(&b, true).pop().unwrap();
    // Turned 45 degrees, the 2 mm square reaches root two millimetres along each axis.
    let half = 1_414_214;
    let r = bounds(&fill, None);
    assert!((r.max.x - half).abs() <= 2 && (r.max.y - half).abs() <= 2, "{r:?}");
    let xf = Xf { screen: Pos2::new(250.0, 250.0), centre: Pos2::ZERO, zoom: 1.0 };
    let drawn = scene(|p| {
        let mut sink = Sink::new(p);
        prim(&mut sink, &xf, &fill, None, Color32::WHITE, 1.0);
        sink.flush(p);
    });
    let [Shape::Path(path)] = &drawn[..] else { panic!("{drawn:?}") };
    assert_eq!(path.points.len(), 4);
    assert!(path.points.iter().any(|q| (q.x - xf.p(pt(0, 0)).x).abs() < 0.01), "no corner above the centre: {:?}", path.points);
    let mut free = pcb::Board::default();
    free.items = vec![pcb::Item { id: coppercraft_model::Id(3), origin: None, net: None, kind: fill }.into()].into();
    assert_eq!(board_item_box(&free, 3), Some(r));
}

#[test]
fn the_text_hit_box_is_the_gerber_extent() {
    // Free text at several angles, mirrored or not: the app's hit and selection box is the
    // stroke extent the Gerber plots, grown by half the stroke, never the old centred guess.
    for (angle, mirror) in [(0.0, false), (90.0, false), (180.0, false), (270.0, true), (30.0, true)] {
        let t = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(5_000_000, 2_000_000), text: "R12".into(), height: 1_000_000, width: None, stroke: 150_000, angle, mirror, font: Default::default(), text_box: None, on_baseline: false };
        let g: coppercraft_model::geom::Rect = coppercraft_gerber::font::board_text(&t).into_iter().flat_map(|(a, b)| [a, b]).collect();
        let want = g.inflate(75_001);
        assert_eq!(text_box(&t), want, "{angle} {mirror}");
        assert_eq!(bounds(&pcb::Kind::Text(t.clone()), None), want);
        let b = pcb::Board { items: vec![pcb::Item { id: coppercraft_model::Id(7), origin: None, net: None, kind: pcb::Kind::Text(t) }].into_iter().map(Into::into).collect(), ..Default::default() };
        assert_eq!(board_item_box(&b, 7), Some(want));
    }
    let t = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(0, 0), text: "R12".into(), height: 600_000, width: None, stroke: 0, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    // It starts at the anchor and is one glyph height tall; three glyphs run past two cells.
    let r = text_box(&t);
    assert_eq!((r.min, r.max.y), (pt(-1, -1), 600_001));
    assert!((1_300_000..=1_800_000).contains(&r.max.x), "{r:?}");
}

#[test]
fn a_baseline_texts_selection_box_follows_its_ink_when_turned() {
    let font = pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
    for angle in [0.0, 90.0, 180.0, 270.0] {
        for mirror in [false, true] {
            let t = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(5_000_000, 2_000_000), text: "g".into(), height: 1_000_000, width: None, stroke: 100_000, angle, mirror, font: font.clone(), text_box: None, on_baseline: true };
            let ring: coppercraft_model::geom::Rect = text_ring(&t).into_iter().collect();
            assert_eq!(ring, text_box(&t), "{angle} {mirror}");
        }
    }
}

/// A title block drawn on the sheet shows its values, as the exports do (#888).
#[test]
fn sheet_text_shows_the_parameter_it_names() {
    let _held = NET_COLOURS.lock();
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::ZERO, zoom: 1.0 };
    let t = sch::Text { at: pt(0, 0), text: "=project_title".into(), size: 10, angle: 0.0, justify: Default::default(), font: Default::default() };
    for kind in [sch::Kind::Text(t.clone()), sch::Kind::Shape(sch::Shape::Text(t))] {
        let sheet = sch::Sheet {
            params: vec![coppercraft_model::Param { name: "Project_Title".into(), value: "Clock".into() }],
            items: vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind }.into()],
            ..Default::default()
        };
        let cache = SheetCache::default();
        let words: String = scene(|p| sheet_cached(p, &xf, &cache, &sheet)).iter().filter_map(|s| if let Shape::Text(t) = s { Some(t.galley.text().to_string()) } else { None }).collect();
        assert_eq!(words, "Clock");
    }
}

#[test]
fn a_notes_author_is_not_drawn_on_the_canvas() {
    let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::new(0.0, 0.0), zoom: 1.0 };
    let note = |author: &str| sch::TextFrame { a: pt(0, 0), b: pt(30_480_000, 20_320_000), text: "Check this".into(), size: 2_032_000, border: false, fill: false, note: true, author: author.into(), font: Default::default(), color: None, style: Default::default() };
    let texts = |f: &sch::TextFrame| scene(|p| text_frame(p, &xf, f)).iter().filter(|s| matches!(s, Shape::Text(_))).count();
    assert_eq!(texts(&note("DR")), texts(&note("")), "the author adds no text");
    assert!(texts(&note("")) > 0);
}

/// Text frames: the underline runs under the words, from their first letter to their last.
#[test]
fn a_text_frames_underline_is_below_the_words_it_was_drawn_with() {
    let frame: sch::TextFrame = serde_json::from_value(serde_json::json!({"a": [0, 0], "b": [40_000_000, 20_000_000], "text": "Underlined", "size": 2_540_000})).unwrap();
    let xf = Xf { screen: Pos2::new(400.0, 300.0), centre: Pos2::ZERO, zoom: 1.0 };
    let mut out = egui::Context::default().run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() }, |ui| {
        let p = ui.painter();
        let words = laid_out(p, &frame.text, xf.len(frame.size), Color32::BLACK).size();
        for ax in [0.0, 0.5, 1.0] {
            let [a, b] = underline(p, &xf, &frame, &frame.text, pt(0, 0), ax);
            let top = xf.p(pt(0, 0));
            assert!((b.x - a.x - words.x).abs() < 0.5 && (a.x - (top.x - ax as f32 * words.x)).abs() < 0.5, "as wide as the words at {ax}");
            let rise = words::rise(align((ax, 1.0))) * xf.len(frame.size);
            assert!(a.y == b.y && (a.y - top.y - words.y + rise).abs() < 0.5, "under them, not through them");
        }
    });
    out.textures_delta.clear();
}

/// A mirrored, turned part's primitives land as the renderer places them: `seen_kind` adds only
/// the pad side swap, and both flip a blind via's layers on the bottom side.
#[test]
fn seen_kind_matches_render_placed_for_every_footprint_primitive() {
    let mm = 1_000_000;
    let kinds = [
        pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(-mm, 0), b: pt(mm, 0), width: mm / 4 },
        pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc: coppercraft_model::geom::Arc::from_angles(pt(0, 0), mm, 10.0, 80.0), width: mm / 4 },
        pcb::Kind::Fill { layer: pcb::Layer::Copper(0), a: pt(-mm, -mm), b: pt(mm, mm), angle: 15.0 },
        pcb::Kind::Region { layer: pcb::Layer::Copper(0), polygon: coppercraft_model::geom::Polygon::new(vec![pt(0, 0), pt(mm, 0), pt(0, mm)]), kind: pcb::RegionKind::Copper },
        pcb::Kind::Pad(pcb::Pad {
            name: "1".into(), at: pt(0, 0), angle: 20.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect,
            size: pt(mm, mm / 2), bottom: Some((pcb::PadShape::Round, pt(mm / 2, mm))), mid: None,
            expansion: Default::default(), hole: None, net: None,
        }),
        pcb::Kind::Text(pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(mm, mm), text: "TOP".into(), height: mm / 2, width: None, stroke: mm / 20, angle: 10.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false }),
        pcb::Kind::Via(pcb::Via { at: pt(mm, -mm), diameter: mm / 2, hole: mm / 4, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() }),
    ];
    let items = kinds.into_iter().enumerate().map(|(n, kind)| pcb::Item { id: coppercraft_model::Id(n as u64 + 1), origin: None, net: None, kind }).collect();
    let c = pcb::Component {
        part: Default::default(), id: coppercraft_model::Id(9), origin: None, designator: "U9".into(),
        placement: coppercraft_model::geom::BoardPlacement { at: pt(3 * mm, 4 * mm), rotation: 30.0, mirror: true },
        footprint: pcb::Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false,
    };
    // Four copper layers, so the blind via's inner end flips too.
    let flip = Flip::new(4, &[]);
    let placed = coppercraft_render::placed(&c, flip);
    for (i, item) in c.footprint.items.iter().enumerate() {
        let seen = seen_kind(&c, &item.kind, flip, false);
        // `Place::text` fills special strings and `placed_text` does not; this text is plain, so
        // `special = false` leaves both as typed.
        assert_eq!(seen, placed[i], "item {i}");
    }
}

/// The joints of sheet lines, at a zoom where a 10 mil line is 20 pixels wide.
mod joints {
    use super::*;

    const MIL: Coord = 25_400;
    const W: f32 = 20.0;

    fn xf() -> Xf {
        Xf { screen: Pos2::new(1000.0, 1000.0), centre: Pos2::new(0.0, 0.0), zoom: 2.0 }
    }

    fn mil(x: Coord, y: Coord) -> Point {
        pt(x * MIL, y * MIL)
    }

    fn item(id: u64, kind: sch::Kind) -> sch::Item {
        sch::Item { id: coppercraft_model::Id(id), origin: None, style: Default::default(), kind }
    }

    fn drawn_with(view: Xf, kinds: Vec<sch::Kind>, faint: bool) -> Vec<Shape> {
        let sheet = sheet_of(kinds.into_iter().zip(1..).map(|(k, id)| item(id, k)).collect());
        let project = coppercraft_model::Project { sheets: vec![sheet.clone().into()], ..Default::default() };
        let mut cache = SheetCache::default();
        cache.update(0, &project, 0, None, None);
        scene(|p| {
            let mut p = p.clone();
            if faint {
                p.multiply_opacity(0.6);
            }
            sheet_cached(&p, &view, &cache, &sheet);
        })
    }

    fn drawn(kinds: Vec<sch::Kind>, faint: bool) -> Vec<Shape> {
        drawn_with(xf(), kinds, faint)
    }

    /// The corners of every triangle painted for `shapes`.
    fn triangles(shapes: &[Shape]) -> Vec<[Pos2; 3]> {
        let options = egui::epaint::TessellationOptions { feathering: false, ..Default::default() };
        let mut t = egui::epaint::Tessellator::new(1.0, options, [1, 1], vec![]);
        let mut mesh = egui::Mesh::default();
        shapes.iter().for_each(|s| t.tessellate_shape(s.clone(), &mut mesh));
        mesh.indices.chunks_exact(3).map(|c| [0, 1, 2].map(|i| mesh.vertices[c[i] as usize].pos)).collect()
    }

    fn inked(shapes: &[Shape], q: Pos2) -> bool {
        triangles(shapes).iter().any(|t| {
            let side = |a: Pos2, b: Pos2| (b.x - a.x) * (q.y - a.y) - (b.y - a.y) * (q.x - a.x);
            let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
            s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
        })
    }

    fn ground() -> sch::PowerPort {
        sch::PowerPort { at: Point::ZERO, net: "GND".into(), style: sch::PowerStyle::SignalGround, angle: 270.0, ..Default::default() }
    }

    fn line_shape(a: Point, b: Point) -> sch::Shape {
        sch::Shape::Line { a, b, width: 10 * MIL }
    }

    fn line(a: Point, b: Point) -> sch::Kind {
        sch::Kind::Shape(line_shape(a, b))
    }

    #[test]
    fn the_corners_of_a_ground_triangle_are_filled() {
        let lines = look::power_port(&ground()).lines;
        let shapes = drawn(vec![sch::Kind::PowerPort(ground())], false);
        let mut corners = 0;
        for (i, a) in lines.iter().enumerate() {
            for b in &lines[i + 1..] {
                for (at, from) in [(a[0], a[1]), (a[1], a[0])] {
                    let Some(to) = [(b[0], b[1]), (b[1], b[0])].into_iter().find_map(|(x, y)| (x == at).then_some(y)) else { continue };
                    let [at, from, to] = [at, from, to].map(|q| xf().p(q));
                    let out = -((from - at).normalized() + (to - at).normalized()).normalized();
                    assert!(inked(&shapes, at + out * 0.4 * W), "corner at {at:?}");
                    corners += 1;
                }
            }
        }
        assert_eq!(corners, 3);
    }

    #[test]
    fn a_wire_meeting_a_power_port_at_a_right_angle_fills_the_outer_corner() {
        let wire = sch::Kind::Wire { points: vec![Point::ZERO, mil(300, 0)], style: Default::default() };
        let shapes = drawn(vec![sch::Kind::PowerPort(ground()), wire], false);
        assert!(inked(&shapes, xf().p(Point::ZERO) + vec2(-0.3 * W, -0.3 * W)));
    }

    #[test]
    fn two_arcs_that_meet_have_no_gap() {
        let arc = |start| sch::Kind::Shape(sch::Shape::Arc { arc: coppercraft_model::geom::Arc { centre: Point::ZERO, radius: 30 * MIL, start, sweep: 90.0 }, width: 10 * MIL });
        let shapes = drawn(vec![arc(0.0), arc(90.0)], false);
        assert!(inked(&shapes, xf().p(mil(0, 30)) + vec2(0.0, -0.45 * W)));
    }

    #[test]
    fn a_needle_sharp_filled_polygon_stays_by_its_points() {
        let points = vec![mil(-130, 70), mil(-55, 83), mil(-55, 95), mil(-18, 83), mil(20, 83), mil(2, 78), mil(20, 70), mil(-18, 76), mil(-55, 55), mil(-55, 70)];
        let bounds = egui::Rect::from_points(&points.iter().map(|q| xf().p(*q)).collect::<Vec<_>>()).expand(W);
        let polygon = sch::Shape::Polygon { points, width: 10 * MIL, filled: true };
        let symbol = sch::Symbol { shapes: vec![polygon.clone()], ..Default::default() };
        for (what, shapes) in [
            ("on the sheet", drawn(vec![sch::Kind::Shape(polygon)], false)),
            ("in a symbol", scene(|p| symbol_ghost(p, &xf(), &symbol, &Default::default(), false))),
        ] {
            let out: Vec<Pos2> = triangles(&shapes).into_iter().flatten().filter(|q| !bounds.contains(*q)).collect();
            assert!(out.is_empty(), "{what}: ink at {out:?}, outside {bounds:?}");
        }
    }

    #[test]
    fn a_gap_in_a_drawing_stays_open_and_faint_ink_has_no_dots() {
        let kinds = || vec![line(mil(-200, 0), mil(-20, 0)), line(mil(20, 0), mil(200, 0))];
        assert!(!inked(&drawn(kinds(), false), xf().p(Point::ZERO)));
        let discs = |faint| drawn(kinds(), faint).iter().filter(|s| matches!(s, Shape::Circle(_))).count();
        assert_eq!((discs(false), discs(true)), (4, 0));
    }

    #[test]
    fn a_symbol_arrow_line_turns_without_a_spike() {
        let points = vec![mil(0, 0), mil(120, 0), mil(120, 120)];
        let bounds = egui::Rect::from_points(&points.iter().map(|q| xf().p(*q)).collect::<Vec<_>>()).expand(W);
        let polyline = sch::Shape::Polyline { points, width: 10 * MIL };
        let symbol = sch::Symbol { shapes: vec![polyline.clone()], ..Default::default() };
        let [at, from, to] = [mil(120, 0), mil(0, 0), mil(120, 120)].map(|q| xf().p(q));
        let out = -((from - at).normalized() + (to - at).normalized()).normalized();
        for (what, shapes) in [
            ("on the sheet", drawn(vec![sch::Kind::Shape(polyline)], false)),
            ("in a symbol", scene(|p| symbol_ghost(p, &xf(), &symbol, &Default::default(), false))),
        ] {
            let stray: Vec<Pos2> = triangles(&shapes).into_iter().flatten().filter(|q| !bounds.contains(*q)).collect();
            assert!(stray.is_empty(), "{what}: ink at {stray:?}, outside {bounds:?}");
            assert!(!inked(&shapes, at + out * 0.65 * W), "{what}: a mitered spike past the corner");
        }
    }

    #[test]
    fn symbol_lines_that_meet_fill_their_corner() {
        let symbol = sch::Symbol { shapes: vec![line_shape(mil(0, 0), mil(100, 0)), line_shape(mil(100, 0), mil(100, 100))], ..Default::default() };
        let shapes = scene(|p| symbol_ghost(p, &xf(), &symbol, &Default::default(), false));
        let [at, from, to] = [mil(100, 0), mil(0, 0), mil(100, 100)].map(|q| xf().p(q));
        let out = -((from - at).normalized() + (to - at).normalized()).normalized();
        assert!(inked(&shapes, at + out * 0.4 * W), "the corner between two symbol lines");
    }

    #[test]
    fn a_symbol_pin_rounds_only_its_connection_end() {
        let pin = sch::Pin {
            number: "1".into(), name: String::new(), at: Point::ZERO, length: 120 * MIL, angle: 0.0, electrical: sch::PinType::Passive, hidden: false,
            hide_number: true, hide_name: true, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None,
        };
        let symbol = sch::Symbol { pins: vec![pin], ..Default::default() };
        let shapes = scene(|p| symbol_ghost(p, &xf(), &symbol, &Default::default(), false));
        let (body, hot) = (xf().p(Point::ZERO), xf().p(mil(120, 0)));
        let dir = (hot - body).normalized();
        assert!(inked(&shapes, hot + dir * 0.4 * W), "the connection end is round");
        assert!(!inked(&shapes, body - dir * 0.4 * W), "the body end stays flat");
    }

    #[test]
    fn arrow_power_port_tips_are_filled_at_every_angle() {
        for style in [sch::PowerStyle::Arrow, sch::PowerStyle::GostArrow] {
            for angle in [0.0, 90.0, 180.0, 270.0] {
                let port = sch::PowerPort { at: Point::ZERO, net: "VCC".into(), style, angle, ..Default::default() };
                let stem = look::power_port(&port).lines[0];
                let shapes = drawn(vec![sch::Kind::PowerPort(port)], false);
                let (from, tip) = (xf().p(stem[0]), xf().p(stem[1]));
                let out = (tip - from).normalized();
                assert!(inked(&shapes, tip + out * 0.4 * W), "{style:?} at {angle}");
            }
        }
    }

    #[test]
    fn thin_faint_and_distant_lines_skip_rounding() {
        let kinds = || vec![line(mil(-200, 0), mil(200, 0))];
        let discs = |view: Xf, faint: bool| drawn_with(view, kinds(), faint).iter().filter(|s| matches!(s, Shape::Circle(_))).count();
        assert_eq!((discs(Xf { zoom: 0.2, ..xf() }, false), discs(Xf { zoom: 0.4, ..xf() }, false)), (0, 2));
        let port = sch::Kind::PowerPort(sch::PowerPort { at: Point::ZERO, net: "VCC".into(), style: sch::PowerStyle::Arrow, ..Default::default() });
        let port_discs = |faint| drawn(vec![port.clone()], faint).iter().filter(|s| matches!(s, Shape::Circle(_))).count();
        assert!(port_discs(false) > 0 && port_discs(true) == 0, "faint power ports have no dots");
        let skipped = scene(|p| {
            let p = p.with_clip_rect(egui::Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0)));
            crate::sheet_draw::sheet_line(&p, [Pos2::new(900.0, 900.0), Pos2::new(1100.0, 900.0)], false, Stroke::new(W, Color32::BLACK));
        });
        assert!(skipped.is_empty(), "a line outside the view draws nothing: {skipped:?}");
    }

    #[test]
    fn empty_and_collapsed_lines_draw_nothing_or_a_dot() {
        let stroke = Stroke::new(W, Color32::BLACK);
        let at = Pos2::new(900.0, 900.0);
        let draw = |pts: Vec<Pos2>, closed: bool| scene(|p| crate::sheet_draw::sheet_line(p, pts.iter().copied(), closed, stroke));
        assert!(draw(vec![], false).is_empty(), "no points, open");
        assert!(draw(vec![], true).is_empty(), "no points, closed");
        assert!(inked(&draw(vec![at], false), at), "one point leaves a round dot");
        assert!(inked(&draw(vec![at, at], false), at), "two points at one place still draw there");
        assert!(inked(&draw(vec![at], true), at), "a ring of one point leaves a dot too");
    }

    #[test]
    fn an_arrow_ended_line_draws_its_head_on_screen() {
        let arrow = |start_arrow, end_arrow| sch::Kind::Shape(sch::Shape::ArrowLine { points: vec![mil(0, 0), mil(120, 0)], width: 10 * MIL, start_arrow, end_arrow, head_size: 0 });
        let heads = |kind| drawn(vec![kind], false).iter().filter(|s| matches!(s, Shape::Mesh(_))).count();
        assert_eq!(heads(arrow(false, false)), 0);
        assert_eq!(heads(arrow(true, false)), 1);
        assert_eq!(heads(arrow(true, true)), 2);
        let symbol = sch::Symbol { shapes: vec![sch::Shape::ArrowLine { points: vec![mil(0, 0), mil(120, 0)], width: 10 * MIL, start_arrow: false, end_arrow: true, head_size: 0 }], ..Default::default() };
        let in_part = scene(|p| symbol_ghost(p, &xf(), &symbol, &Default::default(), false)).iter().filter(|s| matches!(s, Shape::Mesh(_))).count();
        assert_eq!(in_part, 1, "the symbol's arrow line draws its head too");
    }

    #[test]
    fn a_no_erc_cross_on_screen_is_as_thin_as_a_wire() {
        let width = xf().len(look::LINE_W).max(1.0);
        for violation in [None, Some("pin_conflict".into())] {
            let cross = drawn(vec![sch::Kind::NoErc { at: Point::ZERO, violation }], false);
            let widths: Vec<f32> = cross.iter().filter_map(|s| match s {
                Shape::LineSegment { stroke, .. } if stroke.color == Color32::RED => Some(stroke.width),
                Shape::Rect(r) if r.stroke.color == Color32::RED => Some(r.stroke.width),
                _ => None,
            }).collect();
            assert!(!widths.is_empty() && widths.iter().all(|w| (w - width).abs() < 0.01), "{widths:?} vs {width}");
        }
    }
}

#[test]
fn a_mirrored_parts_item_has_its_pad_sides_swapped() {
    let mm = 1_000_000;
    let pad = pcb::Kind::Pad(pcb::Pad {
        name: "1".into(), at: pt(0, 0), angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(mm, mm),
        bottom: Some((pcb::PadShape::Round, pt(4 * mm, 4 * mm))), mid: None, expansion: Default::default(), hole: None, net: None,
    });
    let fp = pcb::Footprint { items: vec![pcb::Item { id: coppercraft_model::Id(3), origin: None, net: None, kind: pad }], ..Default::default() };
    let c = pcb::Component {
        part: Default::default(), id: coppercraft_model::Id(9), origin: None, designator: "U1".into(),
        placement: coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: true },
        footprint: fp, params: vec![], unique_id: String::new(), locked: false,
    };
    let b = pcb::Board { components: vec![c.clone().into()], ..Default::default() };
    let Some(pcb::Kind::Pad(p)) = part_item_of(&b, &c, 3) else { panic!("a pad") };
    assert_eq!((p.shape, p.size), (pcb::PadShape::Round, pt(4 * mm, 4 * mm)));
    assert_eq!(p.layer, pcb::Layer::Copper(1), "the pad is on the board's bottom copper");
}
