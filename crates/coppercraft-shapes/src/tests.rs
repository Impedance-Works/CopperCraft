use crate::*;
use coppercraft_geom::{Point, Polygon, distance_to_segment, pt, ring_area, ring_contains};
use coppercraft_model::Id;
use coppercraft_model::pcb::*;

const FOUR: [Layer; 4] = [Layer::Copper(0), Layer::Copper(1), Layer::Copper(2), Layer::Copper(3)];

fn pad(name: &str, layer: Layer, size: Point, hole: Option<Hole>) -> Pad {
    Pad { name: name.into(), at: pt(1_000_000, 2_000_000), angle: 30.0, layer, shape: PadShape::Rect, size, bottom: None, mid: None, expansion: Default::default(), hole, net: None }
}

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, net: None, kind }
}

/// A part on the bottom side at (10, 0) mm holding `items`.
fn bottom_part(items: Vec<Item>) -> Component {
    let placement = coppercraft_geom::BoardPlacement { at: pt(10_000_000, 0), rotation: 0.0, mirror: true };
    Component { id: Id(500), origin: None, designator: "U1".into(), placement, footprint: Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() }
}

/// Distance from `p` to the edge of `ring`.
fn to_edge(ring: &[Point], p: Point) -> f64 {
    (0..ring.len()).map(|i| distance_to_segment(p, ring[i], ring[(i + 1) % ring.len()])).fold(f64::MAX, f64::min)
}

#[test]
fn rounded_corners_err_on_the_side_each_user_picked() {
    let (size, r) = (pt(1_000_000, 600_000), 150_000);
    // Points on the true corner arc, a hair inside or outside of it.
    let corner = pt(350_000, 150_000);
    let arc = |r: i64| (0..=90).map(move |a| Point::polar(corner, r, f64::from(a)));
    let inside = rounded_rect(Point::ZERO, size.x, size.y, r, 0.0, Corners::Inside(6));
    let outside = rounded_rect(Point::ZERO, size.x, size.y, r, 0.0, Corners::Outside(8));
    assert!(arc(r + 2).all(|p| !ring_contains(&inside, p)), "a chord never leaves the pad");
    assert!(arc(r - 2).all(|p| ring_contains(&outside, p)), "a tangent never cuts into the pad");
    // The most each is wrong by, as [`Corners`] says.
    let worst = |ring: &[Point]| arc(r).map(|p| to_edge(ring, p)).fold(0.0, f64::max);
    assert!(worst(&inside) < 0.0087 * r as f64);
    let tips = outside.iter().filter(|p| p.x >= corner.x && p.y >= corner.y).map(|p| p.distance(corner) - r as f64).fold(0.0, f64::max);
    assert!(tips < 0.0049 * r as f64, "{tips}");
}

#[test]
fn a_pad_as_a_ring_matches_its_line() {
    let size = pt(1_400_000, 600_000);
    let Some(PadOutline::Line(a, b, width)) = pad_outline(pt(5, 7), 30.0, PadShape::Round, size, Corners::Inside(8)) else { panic!("an oval is a line") };
    assert_eq!(width, 600_000);
    let ring = pad_ring(pt(5, 7), 30.0, PadShape::Round, size, Corners::Inside(8));
    assert!(!ring.is_empty(), "a round pad has an outline");
    for p in ring {
        assert!((distance_to_segment(p, a, b) - 300_000.0).abs() < 2.0);
    }
    assert!(pad_outline(Point::ZERO, 0.0, PadShape::Rect, pt(0, 5), Corners::Inside(8)).is_none());
}

#[test]
fn a_bottom_side_part_flips_its_layers() {
    let copper = Copper(FOUR.to_vec());
    let (part, mut p) = (bottom_part(vec![]), pad("1", Layer::MultiLayer, pt(900_000, 500_000), None));
    p.bottom = Some((PadShape::Round, pt(700_000, 700_000)));
    let on: Vec<_> = copper.pad(&p, Place::of(&part)).map(|o| (o.at, o.shape, o.here)).collect();
    // The footprint's bottom pad is on the board's top.
    assert_eq!(on, [(3, PadShape::Rect, true), (2, PadShape::Rect, true), (1, PadShape::Rect, true), (0, PadShape::Round, true)]);
    p.layer = Layer::Copper(0);
    let here: Vec<_> = copper.pad(&p, Place::of(&part)).filter(|o| o.here).map(|o| o.at).collect();
    assert_eq!(here, [3]);
    assert_eq!(copper.targets(Layer::Copper(1), true), [2]);
    assert_eq!(copper.targets(Layer::TopOverlay, false), [0usize; 0]);
}

#[test]
fn inner_layers_take_the_pads_middle_size() {
    let copper = Copper(FOUR.to_vec());
    let mut p = pad("1", Layer::MultiLayer, pt(900_000, 500_000), None);
    p.mid = Some((PadShape::Round, pt(600_000, 600_000)));
    let sizes = |p: &Pad, place| copper.pad(p, place).map(|o| (o.at, o.shape, o.size.x)).collect::<Vec<_>>();
    // No bottom of its own: the bottom side is the top's shape, the two inner layers the middle's.
    assert_eq!(sizes(&p, Place::FREE), [(0, PadShape::Rect, 900_000), (1, PadShape::Round, 600_000), (2, PadShape::Round, 600_000), (3, PadShape::Rect, 900_000)]);
    p.bottom = Some((PadShape::Octagon, pt(700_000, 700_000)));
    assert_eq!(sizes(&p, Place::of(&bottom_part(vec![]))), [(3, PadShape::Rect, 900_000), (2, PadShape::Round, 600_000), (1, PadShape::Round, 600_000), (0, PadShape::Octagon, 700_000)]);
    // On a two layer board there is no inner layer to use it.
    let two = Copper(FOUR[..2].to_vec());
    assert!(two.pad(&p, Place::FREE).all(|o| o.shape != PadShape::Round));
}

#[test]
fn a_plane_keeps_its_copper_number() {
    let copper = Copper(vec![Layer::Copper(0), Layer::Plane(0), Layer::Copper(2), Layer::Copper(3)]);
    assert_eq!((copper.pos(Layer::Plane(0)), copper.pos(Layer::Copper(1)), copper.pos(Layer::Copper(4))), (Some(1), Some(1), None));
    let via = |from, to| Via { at: Point::ZERO, diameter: 2, hole: 1, from, to, mask: Default::default() };
    assert_eq!(copper.blind(&via(Layer::Copper(3), Layer::Copper(0)), Place::FREE), None);
    assert_eq!(copper.blind(&via(Layer::Copper(1), Layer::Copper(0)), Place::FREE), Some((0, 1)));
    assert_eq!(copper.via(&via(Layer::Copper(0), Layer::Copper(9)), Place::FREE), None);
}

#[test]
fn a_blind_via_in_a_bottom_part_starts_at_the_bottom() {
    let via = |from, to| Kind::Via(Via { at: Point::ZERO, diameter: 600_000, hole: 300_000, from, to, mask: Default::default() });
    let four = |l: &Layer| StackLayer { name: String::new(), kind: StackKind::Signal, layer: Some(*l), thickness: 35_000, dielectric_constant: None, material: String::new(), ply: None, altium: None };
    let board = Board {
        stack: LayerStack { layers: FOUR.iter().map(four).collect() },
        items: vec![item(1, via(FOUR[0], FOUR[1])).into()],
        components: vec![bottom_part(vec![item(2, via(FOUR[0], FOUR[1])), item(3, via(FOUR[0], FOUR[3]))]).into()],
        ..Default::default()
    };
    let spans: Vec<_> = drills(&board).iter().map(|d| d.span).collect();
    assert_eq!(spans, [Some((0, 1)), Some((2, 3)), None]);
}

#[test]
fn a_drill_table_with_many_sizes_groups_quickly() {
    let drills: Vec<Drill> = (0..50_000i64).map(|i| Drill { at: Point::ZERO, dia: i + 1, slot: None, slot_len: 0, plated: true, span: None, protection: None }).collect();
    let start = std::time::Instant::now();
    let rows = crate::table::drill_rows(&drills);
    let took = start.elapsed();
    assert_eq!(rows.len(), drills.len() + 2);
    assert!(took < std::time::Duration::from_secs(5), "grouping {} sizes took {took:?}", drills.len());
}

#[test]
fn boxed_footprint_text_fills_special_strings_among_words() {
    let c = bottom_part(vec![]);
    let text = |text_box| Text { layer: Layer::TopOverlay, at: Point::ZERO, text: "REV .Designator".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: Default::default(), text_box, on_baseline: false };
    let place = Place::of(&c);
    assert_eq!(place.words(&text(Some(TextBox { width: 10_000_000, height: 2_000_000, justify: 1 }))).text, "REV U1");
    assert_eq!(place.words(&text(None)).text, "REV .Designator");
}

#[test]
fn a_blind_via_row_still_says_plated_with_its_layers() {
    let b = board(FOUR[2], vec![item(1, via(FOUR[0], FOUR[1]))]);
    let rows = crate::table::drill_rows(&drills(&b));
    let cells: Vec<&str> = rows[1].iter().map(String::as_str).collect();
    assert_eq!(cells, ["0.30", "Round", "Yes (L1-L2)", "1"]);
}

#[test]
fn same_size_slots_at_any_angle_are_one_drill_row() {
    let slot = |angle: f64| Kind::Pad(Pad {
        name: "S".into(),
        at: pt(2_000_000, 2_000_000),
        angle,
        layer: Layer::MultiLayer,
        shape: PadShape::Round,
        size: pt(5_000_000, 1_000_000),
        bottom: None,
        mid: None,
        expansion: Default::default(),
        hole: Some(Hole { diameter: 1_000_000, slot: Some(5_000_000), plated: true }),
        net: None,
    });
    let b = Board { items: vec![item(1, slot(0.0)).into(), item(2, slot(45.0)).into()], ..Default::default() };
    let d = drills(&b);
    let rows = crate::table::drill_rows(&d);
    let cells: Vec<&str> = rows[1].iter().map(String::as_str).collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(cells, ["1.00 x 5.00", "Slot", "Yes", "2"]);
    assert_eq!(crate::table::drill_sizes(&d).len(), 1);
}

#[test]
fn the_layer_stack_table_total_is_the_finished_thickness() {
    let b = Board::new(Id(1), "T");
    let t = FabTable { id: Id(2), kind: TableKind::LayerStack, layer: Layer::Mechanical(1), at: Point::ZERO, height: 1_000_000 };
    let rows = crate::table::rows(&b, &t);
    let last = rows.last().unwrap();
    assert_eq!(last[0], "Total");
    let listed: i64 = b.stack.layers.iter().map(|l| l.thickness).sum();
    assert_eq!(last[3], format!("{:.4}", b.thickness() as f64 / 1e6));
    assert!(b.thickness() > listed, "the default masks are part of the finished board");
}

#[test]
fn removed_shapes_are_found_by_part_and_pad_name() {
    let strip = |id, pad: Option<&str>, layer| Stripped { id: Id(id), pad: pad.map(Into::into), layers: vec![layer] };
    let board = Board { stripped: vec![strip(500, Some("1"), FOUR[1]), strip(7, None, FOUR[2])], ..Default::default() };
    let removed = Removed::of(&board);
    assert_eq!(removed.pad(Id(7), Some(Id(500)), "1"), [FOUR[1]]);
    // A pad in a part is never looked up by its own id, which belongs to the footprint.
    assert_eq!(removed.pad(Id(7), Some(Id(500)), "2"), [Layer::Copper(0); 0]);
    assert_eq!((removed.pad(Id(7), None, "2"), removed.item(Id(7))), (&[FOUR[2]][..], &[FOUR[2]][..]));
}

#[test]
fn drills_and_cutouts_include_those_in_parts() {
    let slot = Hole { diameter: 500_000, slot: Some(1_500_000), plated: false };
    assert!(covers(&slot, pt(1_500_000, 500_000)) && !covers(&slot, pt(500_000, 1_500_000)));
    let square = vec![pt(0, 0), pt(1_000_000, 0), pt(1_000_000, 1_000_000)];
    let cut = || Kind::Region { layer: Layer::MultiLayer, polygon: coppercraft_geom::Polygon::new(square.clone()), kind: RegionKind::BoardCutout };
    let mut p = pad("1", Layer::MultiLayer, pt(1_500_000, 500_000), Some(slot));
    p.angle = 0.0;
    let via = Via { at: Point::ZERO, diameter: 600_000, hole: 300_000, from: FOUR[0], to: FOUR[1], mask: Default::default() };
    let board = Board {
        items: vec![item(1, Kind::Via(via)).into(), item(2, cut()).into()],
        components: vec![bottom_part(vec![item(3, Kind::Pad(p)), item(4, cut())]).into()],
        ..Default::default()
    };
    let d = drills(&board);
    assert_eq!(d.len(), 2);
    assert_eq!((d[0].at, d[0].dia, d[0].plated, d[0].slot), (Point::ZERO, 300_000, true, None));
    let (a, b) = d[1].slot.expect("the slot is routed");
    assert!(!d[1].plated && a.distance(b) == 1_000_000.0 && (a + b) == d[1].at + d[1].at);
    let part = Place::of(&board.components[0]);
    assert_eq!(cutouts(&board), [square.clone(), part.ring(&square)]);
    assert_ne!(part.ring(&square), square);
}

/// A slot inside is a hole, one over the edge is a notch, one right across makes two pieces, and
/// two that overlap (wound either way) are one opening.
#[test]
fn a_board_less_its_cuts_is_open_where_they_are() {
    let mm = |v: i64| v * 1_000_000;
    let rect = |x0, y0, x1, y1| vec![pt(mm(x0), mm(y0)), pt(mm(x1), mm(y0)), pt(mm(x1), mm(y1)), pt(mm(x0), mm(y1))];
    let board = || rect(0, 0, 20, 10);
    let area = |ps: &[coppercraft_geom::Polygon]| ps.iter().map(|p| (ring_area(&p.outline).abs() - p.holes.iter().map(|h| ring_area(h).abs()).sum::<f64>()) / 1e12).sum::<f64>();
    let plain = less(board(), &[]);
    assert_eq!((plain.len(), plain[0].outline.clone(), plain[0].holes.len()), (1, board(), 0));
    let inside = less(board(), &[rect(2, 2, 4, 8)]);
    assert_eq!((inside.len(), inside[0].holes.len(), area(&inside)), (1, 1, 188.0));
    let notch = less(board(), &[rect(2, 5, 4, 12)]);
    assert_eq!((notch.len(), notch[0].holes.len(), area(&notch)), (1, 0, 190.0));
    let split = less(board(), &[rect(9, 0, 11, 10)]);
    assert_eq!((split.len(), area(&split)), (2, 180.0));
    let mut turned = rect(3, 3, 6, 6);
    turned.reverse();
    let joined = less(board(), &[rect(2, 2, 4, 8), turned]);
    assert_eq!((joined.len(), joined[0].holes.len(), area(&joined)), (1, 1, 182.0));
}

/// What a rule scope can ask of pads, vias and pours: their classes, and whether a via is through.
#[test]
fn scopes_know_pad_and_polygon_classes_and_through_vias() {
    let says = |b: &Board, item: &Item, part: Option<&Component>, q: &str| coppercraft_model::rules::Query::parse(q).unwrap().matches(&Info::item(b, &Nets::of(b), &Copper(FOUR.to_vec()), item, part));
    let pin = item(1, Kind::Pad(pad("3", FOUR[0], pt(1, 1), None)));
    let part = bottom_part(vec![pin.clone()]);
    let mut b = Board { pad_classes: vec![PadClass { name: "Hot".into(), pads: vec!["u1-3".into()] }], ..Default::default() };
    for q in ["InPadClass('hot')", "PadClass = 'Hot'", "InPadClass('All Pads')", "not InPadClass('Cold')", "not InPolygonClass('All Polygons')"] {
        assert!(says(&b, &pin, Some(&part), q), "{q}");
    }
    // A free pad has no part to be named by.
    assert!(!says(&b, &pin, None, "InPadClass('Hot')") && says(&b, &pin, None, "InPadClass('All Pads')"));
    let via = |from, to| item(2, Kind::Via(Via { at: pt(0, 0), diameter: 600_000, hole: 300_000, from, to, mask: Default::default() }));
    for (from, to, through) in [(0, 3, true), (3, 0, true), (0, 1, false), (1, 2, false), (2, 3, false)] {
        assert_eq!(says(&b, &via(FOUR[from], FOUR[to]), None, "IsThruVia"), through, "{from} to {to}");
    }
    assert!(!says(&b, &pin, Some(&part), "IsThruVia"));
    let pour = item(4, Kind::Pour(Pour { name: "Edge_1".into(), layer: FOUR[0], outline: vec![], net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 }));
    b.polygon_classes = vec![PolygonClass { name: "ToEdge".into(), polygons: vec!["edge_1".into()] }];
    assert!(says(&b, &pour, None, "InPolygonClass('ToEdge') and InPolygonClass('All Polygons') and not InPolygonClass('Other')"));
}

#[test]
fn scopes_see_text_words_as_the_object_name() {
    let b = Board::default();
    let nets = Nets::of(&b);
    let copper = Copper(FOUR.to_vec());
    let says = |q: &str| {
        let t = Text { layer: Layer::TopOverlay, at: Point::ZERO, text: "REV A".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        let it = item(1, Kind::Text(t));
        coppercraft_model::rules::Query::parse(q).unwrap().matches(&Info::item(&b, &nets, &copper, &it, None))
    };
    assert!(says("Name = 'REV A'") && says("Name Like '*REV*'"));
    assert!(!says("Name = 'REV B'"));
}

#[test]
fn scopes_see_the_names_of_non_copper_layers() {
    let b = Board::default();
    let nets = Nets::of(&b);
    let copper = Copper(FOUR.to_vec());
    for (layer, q) in [(Layer::KeepOut, "OnLayer('Keep-Out Layer')"), (Layer::TopSolder, "OnLayer('Top Solder')"), (Layer::Mechanical(1), "OnLayer('Mechanical 1')")] {
        let it = item(1, Kind::Track { layer, a: Point::ZERO, b: pt(1_000_000, 0), width: 100_000 });
        let m = coppercraft_model::rules::Query::parse(q).unwrap().matches(&Info::item(&b, &nets, &copper, &it, None));
        assert!(m, "{q}");
    }
}

/// Each piece `each_piece` gives on the layers `want` picks, as its object, layer, role, width (of
/// a line, or a pad's in x) and whether it is bare.
fn pieces(b: &Board, want: impl Fn(usize) -> bool) -> Vec<(Option<usize>, usize, usize, Role, i64, bool)> {
    let mut out = vec![];
    each_piece(b, &Copper::of(b), want, |p| {
        let width = match &p.cover {
            Cover::Shape(Shape::Line(_, _, w) | Shape::Arc(_, w)) => *w,
            Cover::Pad(_, size) => size.x,
            Cover::Shape(Shape::Area(_)) | Cover::Text(..) => 0,
        };
        out.extend(p.on.iter().map(|l| (p.component, p.index, *l, p.role, width, p.bare)));
    });
    out
}

/// A board with `inner` between its outer layers, holding `items`.
fn board(inner: Layer, items: Vec<Item>) -> Board {
    let sl = |layer, kind| StackLayer { layer: Some(layer), name: String::new(), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let layers = [FOUR[0], FOUR[1], inner, FOUR[3]].map(|l| sl(l, if matches!(l, Layer::Plane(_)) { StackKind::Plane } else { StackKind::Signal }));
    Board { stack: LayerStack { layers: layers.into() }, items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

fn via(from: Layer, to: Layer) -> Kind {
    Kind::Via(Via { at: pt(5, 6), diameter: 600_000, hole: 300_000, from, to, mask: Default::default() })
}

#[test]
fn the_list_has_a_via_on_its_own_layers() {
    let mut b = board(Layer::Plane(0), vec![item(1, via(FOUR[0], FOUR[1])), item(2, via(FOUR[1], FOUR[3])), item(3, via(FOUR[0], Layer::Copper(9)))]);
    b.stripped = vec![Stripped { id: Id(2), pad: None, layers: vec![FOUR[1]] }];
    b.components.push(bottom_part(vec![item(4, via(FOUR[0], FOUR[1]))]).into());
    let (ring, hole) = (600_000, 300_000);
    let drilled = Role::Hole(true);
    assert_eq!(pieces(&b, |_| true), [
        (None, 0, 0, Role::Via, ring, false), (None, 0, 1, Role::Via, ring, false), (None, 0, 0, drilled, hole, false), (None, 0, 1, drilled, hole, false),
        // Its ring removed on layer 1, and none on the plane.
        (None, 1, 1, Role::Via, hole, true), (None, 1, 2, Role::Via, ring, true), (None, 1, 3, Role::Via, ring, false),
        (None, 1, 1, drilled, hole, false), (None, 1, 2, drilled, hole, false), (None, 1, 3, drilled, hole, false),
        // A layer the stack does not have: only a hole, right through.
        (None, 2, 0, drilled, hole, false), (None, 2, 1, drilled, hole, false), (None, 2, 2, drilled, hole, false), (None, 2, 3, drilled, hole, false),
        // In a bottom-side part, from the bottom.
        (Some(0), 0, 2, Role::Via, ring, true), (Some(0), 0, 3, Role::Via, ring, false), (Some(0), 0, 2, drilled, hole, false), (Some(0), 0, 3, drilled, hole, false),
    ]);
}

#[test]
fn the_list_has_a_pads_stack_flipped_and_without_its_removed_pads() {
    let hole = |diameter, plated| Some(Hole { diameter, slot: None, plated });
    let mut p = pad("1", Layer::MultiLayer, pt(900_000, 900_000), hole(300_000, true));
    p.bottom = Some((PadShape::Round, pt(700_000, 700_000)));
    p.mid = Some((PadShape::Round, pt(500_000, 500_000)));
    p.net = Some(NetId(1));
    let taken = pad("2", FOUR[0], pt(400_000, 400_000), hole(800_000, false));
    let mut b = board(FOUR[2], vec![]);
    b.components.push(bottom_part(vec![item(1, Kind::Pad(p)), item(2, Kind::Pad(taken))]).into());
    b.stripped = vec![Stripped { id: Id(500), pad: Some("1".into()), layers: vec![FOUR[1]] }];
    let pads: Vec<_> = pieces(&b, |_| true).into_iter().filter(|p| p.3 == Role::Pad).map(|p| (p.1, p.2, p.4, p.5)).collect();
    assert_eq!(pads, [(0, 3, 900_000, false), (0, 2, 500_000, false), (0, 0, 700_000, false), (1, 3, 400_000, true)]);
    let holes = |i: usize| pieces(&b, |_| true).into_iter().filter(|p| p.1 == i && matches!(p.3, Role::Hole(_))).map(|p| (p.2, p.3)).collect::<Vec<_>>();
    assert_eq!(holes(0), [0, 1, 2, 3].map(|l| (l, Role::Hole(true))));
    assert_eq!(holes(1), [0, 1, 2, 3].map(|l| (l, Role::Hole(false))));
    each_piece(&b, &Copper::of(&b), |_| true, |p| assert_eq!(p.net, (p.index == 0).then_some(NetId(1)), "a pad's own net"));
}

#[test]
fn the_list_has_drawn_objects_by_role_and_gives_only_the_layers_asked_for() {
    let square = Polygon::new(vec![pt(0, 0), pt(9, 0), pt(9, 9), pt(0, 9)]);
    let region = |layer, kind| Kind::Region { layer, polygon: square.clone(), kind };
    let track = |layer| Kind::Track { layer, a: pt(0, 0), b: pt(5, 0), width: 100 };
    let text = |layer| Kind::Text(Text { layer, at: pt(0, 0), text: "A".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false });
    let kinds = vec![
        track(FOUR[1]), track(Layer::KeepOut), track(Layer::TopOverlay), region(FOUR[0], RegionKind::Cutout), region(FOUR[0], RegionKind::KeepOut),
        region(FOUR[0], RegionKind::BoardCutout), region(Layer::KeepOut, RegionKind::Copper), text(FOUR[3]), text(Layer::KeepOut), region(Layer::MultiLayer, RegionKind::Copper),
    ];
    let mut b = board(FOUR[2], kinds.into_iter().enumerate().map(|(i, k)| item(i as u64 + 1, k)).collect());
    let all = pieces(&b, |_| true);
    let of = |i: usize| all.iter().filter(|p| p.1 == i).map(|p| (p.2, p.3)).collect::<Vec<_>>();
    let every = |role: Role| [0, 1, 2, 3].map(|l| (l, role));
    assert_eq!(of(0), [(1, Role::Copper)]);
    assert_eq!(of(1), every(Role::KeepOut));
    assert_eq!((of(3), of(4)), (vec![(0, Role::Cutout)], vec![(0, Role::KeepOut)]));
    assert_eq!(of(6), every(Role::KeepOut));
    assert_eq!(of(7), [(3, Role::Copper)]);
    assert_eq!(of(9), every(Role::Copper));
    assert!([2, 5, 8].iter().all(|i| of(*i).is_empty()), "not on copper");
    b.components.push(bottom_part(vec![item(20, track(FOUR[0])), item(21, via(FOUR[0], FOUR[3])), item(22, Kind::Pad(pad("1", Layer::MultiLayer, pt(9, 9), None)))]).into());
    let all = pieces(&b, |_| true);
    for l in 0..4 {
        assert_eq!(pieces(&b, |x| x == l), all.iter().copied().filter(|p| p.2 == l).collect::<Vec<_>>(), "layer {l}");
    }
    assert!(pieces(&b, |_| false).is_empty());
}

/// The table of advance widths in the model is what the bundled font files say.
#[test]
fn the_models_font_widths_are_those_of_the_bundled_fonts() {
    use coppercraft_model::sch::{LabelPlace, label_rect_font};
    for family in crate::ttf::FAMILIES {
        for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
            let file = crate::ttf::face(family, bold, italic);
            let face = ttf_parser::Face::parse(file.data, 0).expect("bundled font");
            let cell = i64::from(face.ascender()) - i64::from(face.descender());
            let font = TextFont::TrueType { family: family.into(), bold, italic };
            for c in ' '..='~' {
                let Some(wide) = face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)) else { continue };
                // At the height of the cell, a width is in the font's own units.
                let place = LabelPlace { text: c.into(), at: Point::ZERO, anchor: (0.0, 0.0), size: cell, angle: 0.0, flipped: true };
                let r = label_rect_font(&font, &place);
                assert_eq!(r.max.x - r.min.x, i64::from(wide), "{family} bold {bold} italic {italic} {c:?}");
            }
        }
    }
}

/// A leading space is no ink: a text on its baseline starts at its first letter.
#[test]
fn text_on_its_baseline_ignores_a_leading_space() {
    let at = pt(1_000_000, 0);
    let font = TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
    let text = Text { layer: Layer::TopOverlay, at, text: " A".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font, text_box: None, on_baseline: true };
    let r: coppercraft_geom::Rect = font::board_outline(&text).into_iter().flat_map(|p| p.outline).collect();
    assert_eq!(r.min.x, at.x, "{r:?}");
}

/// Turned half round, a text on its baseline covers the same box turned about its `at`, though its
/// letters are turned to read.
#[test]
fn text_on_its_baseline_turned_half_round_covers_the_same_box() {
    let at = pt(1_000_000, 2_000_000);
    let font = TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
    let of = |angle| -> coppercraft_geom::Rect {
        let text = Text { layer: Layer::TopOverlay, at, text: "Tg".into(), height: 1_000_000, width: None, stroke: 100_000, angle, mirror: false, font: font.clone(), text_box: None, on_baseline: true };
        font::board_outline(&text).into_iter().flat_map(|p| p.outline).collect()
    };
    let (plain, turned) = (of(0.0), of(180.0));
    let near = |a: Point, b: Point| (a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2;
    assert!(near(turned.min, at + (at - plain.max)) && near(turned.max, at + (at - plain.min)), "{plain:?} {turned:?}");
}

/// Measured on the Gerbers published with the LimeSDR-USB board (myriadrf, revision 1.4s): where the
/// ink of an unboxed Arial text lies from the point Altium keeps for it, in mils.
#[test]
fn text_on_its_baseline_lands_where_the_published_gerbers_have_it() {
    let mil = |v: f64| (v * 25_400.0) as i64;
    for (words, bold, italic, height, angle, mirror, want) in [
        ("x4", true, true, 70.87, 0.0, false, [0.0, 0.0, 72.2, 45.4]),
        ("x4", true, true, 70.87, 0.0, true, [-72.2, 0.0, 0.0, 45.4]),
        ("v1.4s", true, false, 98.43, 90.0, false, [-63.4, 0.0, 1.2, 213.5]),
        ("LimeSDR-USB", true, false, 102.36, 90.0, false, [-66.8, 0.0, 1.2, 625.8]),
    ] {
        let at = pt(mil(1000.0), mil(2000.0));
        let font = TextFont::TrueType { family: "Liberation Sans".into(), bold, italic };
        let text = Text { layer: Layer::TopOverlay, at, text: words.into(), height: mil(height), width: None, stroke: mil(5.0), angle, mirror, font, text_box: None, on_baseline: true };
        let points: Vec<Point> = font::board_outline(&text).into_iter().flat_map(|p| p.outline).collect();
        let of = |f: fn(Point) -> i64| points.iter().map(move |p| f(*p - at) as f64 / 25_400.0);
        let (x, y) = (of(|p| p.x), of(|p| p.y));
        let got = [x.clone().fold(f64::MAX, f64::min), y.clone().fold(f64::MAX, f64::min), x.fold(f64::MIN, f64::max), y.fold(f64::MIN, f64::max)];
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.05 * height), "{words} mirror {mirror}: {got:.1?} not {want:?}");
    }
}
