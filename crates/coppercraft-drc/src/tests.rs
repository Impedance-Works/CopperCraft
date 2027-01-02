use super::*;
use coppercraft_model::pcb;
use coppercraft_geom::mm;

fn board() -> Board {
    Board { nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], ..Default::default() }
}

fn n(i: u32) -> Option<NetId> {
    Some(NetId(i))
}

fn track(id: u64, net: Option<NetId>, a: (f64, f64), b: (f64, f64), w: f64) -> Item {
    Item { id: Id(id), origin: None, net, kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(w) } }
}

fn pad(id: u64, name: &str, net: Option<NetId>, at: (f64, f64)) -> Item {
    Item {
        id: Id(id),
        origin: None,
        net: None,
        kind: pcb::Kind::Pad(Pad { name: name.into(), at: pt(mm(at.0), mm(at.1)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net }),
    }
}

fn kinds(v: &[Violation]) -> Vec<Kind> {
    v.iter().map(|v| v.kind).collect()
}

#[test]
fn close_tracks_violate_clearance() {
    let mut b = board();
    b.items = vec![track(1, n(0), (0.0, 0.0), (5.0, 0.0), 0.2), track(2, n(1), (0.0, 0.3), (5.0, 0.3), 0.2)].into_iter().map(Into::into).collect();
    assert_eq!(kinds(&check(&b)), vec![Kind::Clearance]);
}

#[test]
fn touching_tracks_short() {
    let mut b = board();
    b.items = vec![track(1, n(0), (0.0, 0.0), (5.0, 0.0), 0.2), track(2, n(1), (2.0, -1.0), (2.0, 1.0), 0.2)].into_iter().map(Into::into).collect();
    assert_eq!(kinds(&check(&b)), vec![Kind::Short]);
}

#[test]
fn same_net_touching_is_fine() {
    let mut b = board();
    b.items = vec![track(1, n(0), (0.0, 0.0), (5.0, 0.0), 0.2), track(2, n(0), (2.0, -1.0), (2.0, 1.0), 0.2)].into_iter().map(Into::into).collect();
    assert!(check(&b).is_empty());
}

#[test]
fn narrow_track() {
    let mut b = board();
    b.items = vec![track(1, n(0), (0.0, 0.0), (5.0, 0.0), 0.1)].into_iter().map(Into::into).collect();
    assert_eq!(kinds(&check(&b)), vec![Kind::Width]);
}

#[test]
fn thin_via_ring_and_small_hole() {
    let mut b = board();
    let via = |id, d: f64, h: f64| Item { id: Id(id), origin: None, net: n(0), kind: pcb::Kind::Via(Via { at: pt(mm(id as f64 * 5.0), 0), diameter: mm(d), hole: mm(h), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) };
    b.items = vec![via(1, 0.5, 0.4), via(2, 0.6, 0.2)].into_iter().map(Into::into).collect();
    let v = check(&b);
    assert_eq!(kinds(&v), vec![Kind::AnnularRing, Kind::Hole]);
    assert_eq!(v[0].items, vec![ItemRef::Item(Id(1))]);
}

/// The sizes stored in a rule that goes by via templates are not in use, and the rule still takes
/// its vias from the next one.
#[test]
fn a_via_rule_that_uses_templates_does_not_check_its_stored_sizes() {
    let rule = |name: &str, priority, scope: &str, size: f64| {
        let mut r = Rule::new(RuleKind::RoutingVias, name, priority);
        r.set_scope1(scope);
        for (key, mm) in [("MINWIDTH", size), ("MAXWIDTH", size), ("MINHOLEWIDTH", size / 2.0), ("MAXHOLEWIDTH", size / 2.0)] {
            r.set(key, format!("{mm}mm"));
        }
        r
    };
    let mut b = board();
    b.rules = vec![rule("Pairs", 1, "InNet('A')", 1.27), rule("Others", 2, "All", 0.8)];
    let via = |id, net| Item { id: Id(id), origin: None, net: n(net), kind: pcb::Kind::Via(Via { at: pt(mm(id as f64 * 5.0), 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) };
    b.items = vec![via(1, 0).into(), via(2, 1).into()];
    let sizes = |b: &Board| check(b).into_iter().filter(|v| v.kind == Kind::ViaSize).map(|v| v.items[0].clone()).collect::<Vec<_>>();
    let (one, two) = (ItemRef::Item(Id(1)), ItemRef::Item(Id(2)));
    b.rules[0].set("USEVIATEMPLATES", "FALSE");
    assert_eq!(sizes(&b), [one.clone(), one, two.clone(), two.clone()]);
    b.rules[0].set("USEVIATEMPLATES", "TRUE");
    assert_eq!(sizes(&b), [two.clone(), two]);
    let named: Vec<String> = evaluated_rules(&b).into_iter().filter(|(k, _)| *k == RuleKind::RoutingVias).map(|(_, name)| name).collect();
    assert_eq!(named, ["Others"]);
}

/// A size a nanometre or two short from the conversion between mil and mm still meets its limit.
#[test]
fn sizes_short_only_by_unit_rounding_pass() {
    let ring = Rules::default().min_annular;
    let mut b = board();
    let via = |id, diameter, hole| Item { id: Id(id), origin: None, net: n(0), kind: pcb::Kind::Via(Via { at: pt(mm(id as f64 * 5.0), 0), diameter, hole, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) };
    let hole = Rules::default().min_hole;
    b.items = vec![via(1, hole + 2 * ring - 1, hole - 1), via(2, hole + 2 * ring - 40, hole)].into_iter().map(Into::into).collect();
    let v = check(&b);
    assert_eq!(kinds(&v), vec![Kind::AnnularRing]);
    assert_eq!(v[0].items, vec![ItemRef::Item(Id(2))]);
}

#[test]
fn track_near_edge() {
    let mut b = board();
    let (a, c) = (pt(0, 0), pt(mm(10.0), 0));
    let d = pt(mm(10.0), mm(10.0));
    let e = pt(0, mm(10.0));
    b.outline = vec![Edge::Line { a, b: c }, Edge::Line { a: c, b: d }, Edge::Line { a: d, b: e }, Edge::Line { a: e, b: a }];
    b.items = vec![track(1, n(0), (2.0, 0.3), (8.0, 0.3), 0.2), track(2, n(0), (2.0, 5.0), (8.0, 5.0), 0.2)].into_iter().map(Into::into).collect();
    let v = check(&b);
    assert_eq!(kinds(&v), vec![Kind::EdgeClearance]);
    assert_eq!(v[0].items, vec![ItemRef::Item(Id(1))]);
}

#[test]
fn unrouted_then_routed() {
    let mut b = board();
    b.items = vec![pad(1, "1", n(0), (0.0, 0.0)), pad(2, "2", n(0), (5.0, 0.0))].into_iter().map(Into::into).collect();
    let v = check(&b);
    assert_eq!(kinds(&v), vec![Kind::Unrouted]);
    b.items.push(track(3, n(0), (0.0, 0.0), (5.0, 0.0), 0.25).into());
    assert!(check(&b).is_empty());
}

#[test]
fn isolated_islands_of_one_pour_leave_their_pads_unrouted() {
    let mut b = board();
    let rect = |x0, x1| coppercraft_geom::Polygon {
        outline: vec![pt(mm(x0), mm(-1.0)), pt(mm(x1), mm(-1.0)), pt(mm(x1), mm(1.0)), pt(mm(x0), mm(1.0))],
        holes: vec![],
    };
    b.items = vec![
        pad(1, "1", n(0), (0.0, 0.0)).into(),
        pad(2, "2", n(0), (5.0, 0.0)).into(),
        Item {
            id: Id(3), origin: None, net: n(0),
            kind: pcb::Kind::Pour(pcb::Pour {
                name: "A plane".into(), layer: Layer::Copper(0), outline: rect(-1.0, 6.0).outline,
                net: n(0), order: 0, remove_islands: false, settings: Default::default(),
                fill: vec![rect(-1.0, 1.0), rect(4.0, 6.0)].into(), poured: 0,
            }),
        }
        .into(),
    ];
    let unrouted = |b: &Board| check(b).into_iter().filter(|v| v.kind == Kind::Unrouted).collect::<Vec<_>>();
    let warnings = unrouted(&b);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].items, [ItemRef::Item(Id(1)), ItemRef::Item(Id(2))]);
    assert_eq!(ratsnest(&b), [Rat { net: NetId(0), a: pt(0, 0), b: pt(mm(5.0), 0) }]);

    // Imported fill can contain several polygons that physically meet.
    let pcb::Kind::Pour(pour) = &mut b.items[2].kind else { unreachable!() };
    pour.fill.push(rect(1.0, 4.0));
    assert!(unrouted(&b).is_empty());
    assert!(ratsnest(&b).is_empty());
}

#[test]
fn a_drag_does_not_open_connections_at_the_old_gaps_of_a_pour() {
    let mut old = board();
    let rect = |x0, x1| coppercraft_geom::Polygon { outline: vec![pt(mm(x0), mm(-1.0)), pt(mm(x1), mm(-1.0)), pt(mm(x1), mm(1.0)), pt(mm(x0), mm(1.0))], holes: vec![] };
    let pour = |fill: Vec<coppercraft_geom::Polygon>| pcb::Kind::Pour(pcb::Pour {
        name: "A".into(), layer: Layer::Copper(0), outline: rect(-1.0, 6.0).outline, net: n(0), order: 0, remove_islands: false,
        settings: Default::default(), fill: fill.into(), poured: 0,
    });
    let mut gap = rect(-1.0, 6.0);
    gap.holes.push(vec![pt(mm(2.0), mm(-0.9)), pt(mm(4.0), mm(-0.9)), pt(mm(4.0), mm(0.9)), pt(mm(2.0), mm(0.9))]);
    old.items = vec![pad(1, "1", n(0), (0.0, 0.0)).into(), pad(2, "2", n(0), (5.0, 0.0)).into(), Item { id: Id(3), origin: None, net: n(0), kind: pour(vec![gap]) }.into()];
    assert!(ratsnest(&old).is_empty());
    let mut b = old.clone();
    b.items[1] = pad(2, "2", n(0), (3.0, 0.0)).into();
    assert_eq!(ratsnest(&b).len(), 1, "the fill as it is does not reach the pad");
    assert!(ratsnest_in_drag(&b, &old).is_empty(), "filled again it does");
    b.items[1] = pad(2, "2", n(0), (9.0, 0.0)).into();
    assert_eq!(ratsnest_in_drag(&b, &old).len(), 1, "outside the pour it is still open");
    assert_eq!(ratsnest_in_drag(&b, &b).len(), 1, "and so is what has not moved");
}

/// A copper text's letters and strokes are separate pieces of copper: they join only where they
/// touch, not because they share the text object.
#[test]
fn separate_strokes_of_one_copper_text_join_only_where_they_touch() {
    let mut b = board();
    let text = Text { layer: Layer::Copper(0), at: pt(mm(2.0), mm(2.0)), text: "RST".into(), height: mm(4.0), width: None, stroke: mm(0.2), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    let segs = coppercraft_shapes::font::board_text(&text);
    let mid = |s: &(Point, Point)| pt((s.0.x + s.1.x) / 2, (s.1.y + s.0.y) / 2);
    let a = mid(segs.iter().min_by_key(|s| mid(s).x).unwrap());
    let z = mid(segs.iter().max_by_key(|s| mid(s).x).unwrap());
    let place = |id, at| {
        let mut it = pad(id, "1", n(0), (0.0, 0.0));
        if let pcb::Kind::Pad(p) = &mut it.kind {
            p.at = at;
        }
        it
    };
    b.items = vec![Item { id: Id(1), origin: None, net: n(0), kind: pcb::Kind::Text(text) }, place(2, a), place(3, z)].into_iter().map(Into::into).collect();
    assert_eq!(open(&b), [1; 3]);
}

/// A copper dimension's lines and its value are apart too: they join only where they touch.
#[test]
fn separate_shapes_of_one_copper_dimension_join_only_where_they_touch() {
    let dim = coppercraft_model::dimension::Dimension::new(coppercraft_model::dimension::DimKind::Linear, Layer::Copper(0), vec![pt(mm(0.0), mm(10.0)), pt(mm(10.0), mm(10.0))]);
    let shapes = dim.shapes();
    let label = shapes.iter().find_map(|s| if let pcb::Kind::Text(t) = s { Some(t.clone()) } else { None }).unwrap();
    let segs = coppercraft_shapes::font::board_text(&label);
    let mid = |s: &(Point, Point)| pt((s.0.x + s.1.x) / 2, (s.0.y + s.1.y) / 2);
    let a = mid(segs.iter().max_by_key(|s| mid(s).y).unwrap());
    let (p, q) = shapes.iter().filter_map(|s| if let pcb::Kind::Track { a, b, .. } = s { Some((*a, *b)) } else { None }).min_by_key(|(a, b)| (a.x.min(b.x), a.y.min(b.y))).unwrap();
    let z = pt((p.x + q.x) / 2, (p.y + q.y) / 2);
    let place = |id, at| {
        let mut it = pad(id, "1", n(0), (0.0, 0.0));
        if let pcb::Kind::Pad(p) = &mut it.kind {
            p.at = at;
            p.size = pt(mm(0.4), mm(0.4));
        }
        it
    };
    let mut b = board();
    b.items = vec![Item { id: Id(1), origin: None, net: n(0), kind: pcb::Kind::Dimension(dim) }, place(2, a), place(3, z)].into_iter().map(Into::into).collect();
    assert_eq!(open(&b), [1; 3]);
}

#[test]
fn through_pad_joins_layers() {
    let mut b = board();
    let mut th = pad(1, "1", n(0), (0.0, 0.0));
    if let pcb::Kind::Pad(p) = &mut th.kind {
        p.layer = Layer::MultiLayer;
        p.hole = Some(Hole { diameter: mm(0.5), slot: None, plated: true });
    }
    let mut bottom = track(3, n(0), (0.0, 0.0), (5.0, 0.0), 0.25);
    if let pcb::Kind::Track { layer, .. } = &mut bottom.kind {
        *layer = Layer::Copper(1);
    }
    b.items = vec![th, pad(2, "2", n(0), (5.0, 0.0)), bottom].into_iter().map(Into::into).collect();
    // pad 2 is on the top layer only, so the bottom track does not reach it
    assert_eq!(kinds(&check(&b)), vec![Kind::Unrouted]);
}

#[test]
fn led_example_is_clean() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
    let b = &s.project.boards[0];
    assert!(b.components.len() >= 4 && !b.items.is_empty(), "board should be populated");
    let v = check(b);
    assert!(v.is_empty(), "{:#?}", v.iter().map(|v| (v.kind, &v.message)).collect::<Vec<_>>());
}

#[test]
fn ratsnest_is_a_spanning_tree_of_islands() {
    let mut b = board();
    // Three A pads in a row, one B pad: A needs two lines (nearest neighbours), B none.
    b.items = vec![pad(1, "1", n(0), (0.0, 0.0)), pad(2, "2", n(0), (10.0, 0.0)), pad(3, "3", n(0), (4.0, 0.0)), pad(4, "4", n(1), (0.0, 5.0))].into_iter().map(Into::into).collect();
    let r = ratsnest(&b);
    assert_eq!(r.len(), 2);
    let len: i64 = r.iter().map(|r| (r.a.x - r.b.x).abs()).sum();
    assert_eq!(len, mm(10.0), "joins 0-4-10, not 0-10");
    // A track from 0 to 4 leaves one connection, from 4 to 10.
    b.items.push(track(5, n(0), (0.0, 0.0), (4.0, 0.0), 0.25).into());
    let r = ratsnest(&b);
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].a.x.min(r[0].b.x), r[0].a.x.max(r[0].b.x)), (mm(4.0), mm(10.0)));
    b.items.push(track(6, n(0), (4.0, 0.0), (10.0, 0.0), 0.25).into());
    assert!(ratsnest(&b).is_empty());
}

/// Pads of one net, 1 mm across, this many nanometres apart to the right, above and below, meet in
/// the ratsnest and for `cut_off` as they do for the rule check.
#[test]
fn copper_a_nanometre_apart_is_joined() {
    for (gap, open) in [(0, false), (1, false), (2, true)] {
        let far = mm(1.0) + gap;
        for at in [pt(far, 0), pt(0, far), pt(0, -far)] {
            let mut b = board();
            let mut other = pad(2, "2", n(0), (0.0, 0.0));
            let pcb::Kind::Pad(p) = &mut other.kind else { unreachable!() };
            p.at = at;
            b.items = vec![pad(1, "1", n(0), (0.0, 0.0)).into(), other.into()];
            assert_eq!(ratsnest(&b).len(), usize::from(open), "gap {gap}, {at:?}");
            assert_eq!(kinds(&check(&b)).contains(&Kind::Unrouted), open, "the rule check: gap {gap}, {at:?}");
            let to = rats::joined(&b);
            assert_eq!(to[0].unwrap().group != to[1].unwrap().group, open, "joined: gap {gap}, {at:?}");
        }
    }
}

/// The rule check finds them joined with no Clearance rule too, or one of no gap.
#[test]
fn copper_a_nanometre_apart_is_joined_without_a_clearance() {
    let mut none = Rule::new(RuleKind::Clearance, "None", 1);
    none.set("GAP", "0mm");
    for rules in [vec![], vec![none]] {
        for (gap, open) in [(0, false), (1, false), (2, true)] {
            let far = mm(1.0) + gap;
            for at in [pt(far, 0), pt(0, far), pt(0, -far)] {
                let mut b = board();
                b.rules = rules.clone();
                let mut other = pad(2, "2", n(0), (0.0, 0.0));
                let pcb::Kind::Pad(p) = &mut other.kind else { unreachable!() };
                p.at = at;
                b.items = vec![pad(1, "1", n(0), (0.0, 0.0)).into(), other.into()];
                assert_eq!(kinds(&check(&b)).contains(&Kind::Unrouted), open, "{} rules, gap {gap}, {at:?}", rules.len());
                assert_eq!(ratsnest(&b).len(), usize::from(open), "{} rules, gap {gap}, {at:?}", rules.len());
            }
        }
    }
}

/// How many connections of net A are open: by the ratsnest (which the exports and the net status
/// use), the rule check, and the pieces its pads are on.
fn open(b: &Board) -> [usize; 3] {
    let rats = ratsnest(b).iter().filter(|r| r.net == NetId(0)).count();
    assert_eq!(open_nets(b).is_some(), !ratsnest(b).is_empty(), "the export's warning");
    let drc = check(b).iter().filter(|v| v.kind == Kind::Unrouted && v.message.contains("net A:")).count();
    [rats, drc, world::World::new(b).pad_pieces(NetId(0), &HashSet::new()).saturating_sub(1)]
}

/// As on LimeSDR-USB 1v4 (#1155): a copper region ends on the top edge of a pad in the Altium file,
/// and a nanometre above it once rounded.
#[test]
fn a_region_that_ends_on_a_pad_joins_it_for_the_export_and_the_rule_check() {
    for (gap, want) in [(0, 0), (1, 0), (2, 1)] {
        let mut b = board();
        let (lo, hi) = (mm(0.5) + gap, mm(3.0));
        let outline = vec![pt(-mm(0.5), lo), pt(mm(0.5), lo), pt(mm(0.5), hi), pt(-mm(0.5), hi)];
        let region = pcb::Kind::Region { layer: Layer::Copper(0), polygon: Polygon { outline, holes: vec![] }, kind: RegionKind::Copper };
        b.items = vec![pad(1, "1", n(0), (0.0, 0.0)).into(), pad(2, "2", n(0), (0.0, 3.0)).into(), Item { id: Id(3), origin: None, net: n(0), kind: region }.into()];
        assert_eq!(open(&b), [want; 3], "gap {gap}");
    }
}

/// Random boards of pads, some with a hole that is plated or not, tracks, vias and pours in pieces,
/// a nanometre or two apart in places: the export, the rule check and the router find the same open.
#[test]
fn all_find_the_same_connections_open() {
    let mut seed = 1155u64;
    let mut any = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let (mut joined, mut broken) = (0, 0);
    for round in 0..300 {
        let mut b = board();
        for id in 1..=14 {
            let net = n(any(2) as u32);
            let at = pt(any(6) as Coord * (mm(1.0) + 1) + any(3) as Coord, any(6) as Coord * (mm(1.0) + 1) + any(3) as Coord);
            let layer = Layer::Copper(any(2) as u8);
            let mut item = pad(id, "1", net, (0.0, 0.0));
            match any(5) {
                0 | 1 => {
                    let pcb::Kind::Pad(p) = &mut item.kind else { unreachable!() };
                    (p.at, p.layer) = (at, layer);
                    if any(2) == 0 {
                        (p.layer, p.hole) = (Layer::MultiLayer, Some(Hole { diameter: mm(0.4), slot: None, plated: any(2) == 0 }));
                    }
                }
                2 => item.kind = pcb::Kind::Track { layer, a: at, b: at + pt(mm(1.0), 0), width: mm(0.3) },
                3 => item.kind = pcb::Kind::Via(Via { at, diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }),
                _ => {
                    let square = |x| Polygon::new(vec![at + pt(x, 0), at + pt(x + mm(1.0), 0), at + pt(x + mm(1.0), mm(1.0)), at + pt(x, mm(1.0))]);
                    let fill = vec![square(0), square(mm(1.0) + any(3) as Coord)];
                    item.kind = pcb::Kind::Pour(pcb::Pour { name: "P".into(), layer, outline: square(0).outline, net, order: 0, remove_islands: false, settings: Default::default(), fill: fill.into(), poured: 0 });
                }
            }
            b.items.push(item.into());
        }
        let found = open(&b);
        assert_eq!(found, [found[0]; 3], "board {round}");
        *if found[0] == 0 { &mut joined } else { &mut broken } += 1;
    }
    assert!(joined > 5 && broken > 100, "{joined} joined, {broken} not");
}

#[test]
fn led_example_has_no_ratsnest() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
    assert!(ratsnest(&s.project.boards[0]).is_empty());
}

#[test]
fn marker_sits_on_the_object_inside_a_copper_area_not_its_corner() {
    let mut b = board();
    let sq = |x0: f64, y0: f64, x1: f64, y1: f64| coppercraft_geom::Polygon { outline: vec![pt(mm(x0), mm(y0)), pt(mm(x1), mm(y0)), pt(mm(x1), mm(y1)), pt(mm(x0), mm(y1))], holes: vec![] };
    let region = |id: u64, p: coppercraft_geom::Polygon| Item { id: Id(id), origin: None, net: n(0), kind: pcb::Kind::Region { layer: Layer::Copper(0), polygon: p, kind: pcb::RegionKind::Copper } };
    // A track of net B inside net A's copper: the marker is on the track, not at (0, 0).
    b.items = vec![region(1, sq(0.0, 0.0, 10.0, 10.0)), track(2, n(1), (4.0, 5.0), (6.0, 5.0), 0.2)].into_iter().map(Into::into).collect();
    let v = check(&b);
    assert_eq!(kinds(&v), vec![Kind::Short]);
    assert_eq!(v[0].at, pt(mm(5.0), mm(5.0)));
    // A copper area of two pieces near a track: the marker is at the closer piece.
    b.items = vec![region(1, sq(0.0, 0.0, 2.0, 2.0)), region(1, sq(8.0, 0.0, 10.0, 2.0)), track(2, n(1), (2.0, 2.25), (8.0, 2.15), 0.2)].into_iter().map(Into::into).collect();
    let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::Clearance).collect();
    assert_eq!(v.len(), 1);
    assert!(v[0].at.x > mm(7.0), "{:?}", v[0].at);
}

#[test]
fn violations_name_objects_in_words_not_ids() {
    use coppercraft_model::pcb::{Item, Kind as K, Layer, Net, NetId};
    let mut b = Board::default();
    b.nets = vec![Net { name: "VIN".into() }, Net { name: "GND".into() }];
    let t = |id, y, n| Item { id: Id(id), origin: None, net: Some(NetId(n)), kind: K::Track { layer: Layer::Copper(0), a: pt(0, y), b: pt(mm(5.0), y), width: mm(0.2) } };
    b.items = vec![t(95, 0, 0), t(7, mm(0.3), 1)].into_iter().map(Into::into).collect();
    let v = check(&b);
    let m = &v.iter().find(|x| x.kind == Kind::Clearance).expect("a clearance violation").message;
    assert!(m.contains("Track (0mm,0mm)-(5mm,0mm) on Top Layer, net VIN"), "{m}");
    assert!(!m.contains("item "), "{m}");
}

#[test]
fn a_via_without_a_pad_on_a_layer_is_only_its_barrel_there() {
    // A track of another net on the bottom layer, `gap` from the centre of a 0.6 / 0.3 via.
    let run_at = |gap: f64, stripped: bool| {
        let mut b = board();
        let via = Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() };
        let mut t = track(2, n(1), (-3.0, gap), (3.0, gap), 0.2);
        if let pcb::Kind::Track { layer, .. } = &mut t.kind {
            *layer = Layer::Copper(1);
        }
        b.items = vec![Item { id: Id(1), origin: None, net: n(0), kind: pcb::Kind::Via(via) }, t].into_iter().map(Into::into).collect();
        if stripped {
            b.stripped = vec![Stripped { id: Id(1), pad: None, layers: vec![Layer::Copper(1)] }];
        }
        kinds(&check(&b))
    };
    // 0.21 mm from the barrel, but overlapping the full pad.
    assert_eq!(run_at(0.46, true), vec![]);
    assert_eq!(run_at(0.36, false), vec![Kind::Short]);
    // 0.05 mm from the barrel.
    assert_eq!(run_at(0.3, true), vec![Kind::Clearance]);
}

/// A two-pad part whose pads are on nets A and B and joined by copper of the footprint.
fn tie_part(kind: Option<&str>) -> Board {
    let mut b = board();
    let bridge = track(3, n(0), (0.0, 0.0), (2.0, 0.0), 0.3);
    let footprint = pcb::Footprint { items: vec![pad(1, "1", n(0), (0.0, 0.0)), pad(2, "2", n(1), (2.0, 0.0)), bridge], ..Default::default() };
    let params = kind.map(|k| coppercraft_model::Param { name: pcb::COMPONENT_KIND.into(), value: k.into() }).into_iter().collect();
    b.components = vec![Component { id: Id(10), origin: None, designator: "NT1".into(), placement: Default::default(), footprint, params, unique_id: String::new(), locked: false, part: String::new() }].into_iter().map(Into::into).collect();
    b
}

#[test]
fn copper_inside_a_net_tie_may_join_its_nets() {
    assert!(kinds(&check(&tie_part(None))).contains(&Kind::Short), "an ordinary part shorting its pads is a short");
    for kind in ["Net Tie", "Net Tie (in BOM)"] {
        let v = check(&tie_part(Some(kind)));
        assert!(!kinds(&v).contains(&Kind::Short) && !kinds(&v).contains(&Kind::Clearance), "{kind}: {v:?}");
    }
    // Copper outside the net tie still may not touch it.
    let mut b = tie_part(Some("Net Tie"));
    b.items = vec![track(20, n(1), (0.0, -1.0), (0.0, 1.0), 0.2)].into_iter().map(Into::into).collect();
    assert!(kinds(&check(&b)).contains(&Kind::Short));
}

fn overlapping_pads() -> Board {
    let mut b = board();
    b.items = vec![pad(1, "1", n(0), (0.0, 0.0)), pad(2, "2", n(1), (0.0, 0.0))].into_iter().map(Into::into).collect();
    b
}

#[test]
fn the_export_short_warning_names_the_same_pairs_as_the_check() {
    let b = overlapping_pads();
    let warning = shorts(&b).expect("a short warning");
    assert!(warning.starts_with("1 short circuit: ") && warning.contains("A and B at ") && warning.contains("A board made from these files has those nets joined: run the board check, fix them, then make the files again"), "{warning}");
    let check_short = check(&b).into_iter().find(|v| v.kind == Kind::Short).expect("the check finds the short");
    assert!(warning.contains(&check_short.items[0].to_string()) && warning.contains(&check_short.items[1].to_string()), "{warning}: {check_short:?}");
}

#[test]
fn a_net_tie_an_allowed_short_and_a_waived_short_are_not_named() {
    assert!(shorts(&tie_part(Some("Net Tie"))).is_none());
    assert!(shorts(&tie_part(None)).is_some());
    let mut allowed = overlapping_pads();
    let mut rule = Rule::new(RuleKind::ShortCircuit, "Allowed", 1);
    rule.set("ALLOWED", "TRUE");
    allowed.rules = vec![rule];
    assert!(shorts(&allowed).is_none(), "a ShortCircuit rule allows it");
    let mut waived = overlapping_pads();
    let v = check(&waived).into_iter().find(|v| v.kind == Kind::Short).expect("a short");
    let mut items: Vec<String> = v.items.iter().map(ToString::to_string).collect();
    items.sort();
    waived.options = Some(pcb::BoardOptions { waivers: vec![pcb::DrcWaiver { kind: "short".into(), items, message: v.message, reason: "checked".into() }], ..Default::default() });
    assert!(shorts(&waived).is_none(), "a waived short is not named");
}

/// A saved waiver names a pad "NT1.2": were that text to change, every accepted short between
/// pads would come back in files for the fab.
#[test]
fn a_waived_short_at_a_pad_is_saved_as_part_dot_pad() {
    let mut b = tie_part(None);
    let waivers: Vec<pcb::DrcWaiver> = check(&b).into_iter().filter(|v| v.kind == Kind::Short).map(|v| {
        let mut items: Vec<String> = v.items.iter().map(ToString::to_string).collect();
        items.sort();
        pcb::DrcWaiver { kind: "short".into(), items, message: v.message, reason: "checked".into() }
    }).collect();
    assert!(waivers.iter().any(|w| w.items.iter().any(|i| i == "NT1.2")), "{waivers:?}");
    b.options = Some(pcb::BoardOptions { waivers, ..Default::default() });
    assert!(shorts(&b).is_none());
}

#[test]
fn a_clean_board_has_no_short_warning() {
    let mut b = board();
    b.items = vec![pad(1, "1", n(0), (0.0, 0.0)), pad(2, "2", n(0), (2.0, 0.0))].into_iter().map(Into::into).collect();
    assert!(shorts(&b).is_none() && fab_warnings(&b).iter().all(|w| !w.contains("short circuit")));
}

/// Altium's net ties join their pads with a region that is on no net. The tracks of both nets run
/// up to it.
#[test]
fn net_tie_copper_on_no_net_clears_the_nets_it_joins_and_no_others() {
    let hits = |kind, net, y: f64| {
        let mut b = tie_part(Some(kind));
        b.components[0].footprint.items[2].net = None;
        b.items = vec![track(20, net, (1.0, y), (1.0, 3.0), 0.2)].into_iter().map(Into::into).collect();
        check(&b).into_iter().filter(|v| v.kind == Kind::Clearance && v.items.contains(&ItemRef::Item(Id(20)))).count()
    };
    for y in [0.0, 0.3] {
        assert_eq!([hits("Net Tie", n(0), y), hits("Net Tie", n(1), y)], [0, 0], "the nets it joins");
        assert_eq!([hits("Net Tie", n(2), y), hits("Net Tie", None, y)], [1, 0], "a third net; copper on no net is not compared");
        assert_eq!([hits("Standard", n(0), y), hits("Standard", n(1), y)], [1, 1], "a part that is no net tie");
    }
}

/// How often a 0.2 mm track on `net` from (x, -3) to (x, 3) breaks a clearance or shorts, on a board
/// whose one part is a net tie with this copper.
fn hits_across_a_tie(copper: Vec<Item>, net: Option<NetId>, x: f64) -> usize {
    let mut b = tie_part(Some("Net Tie"));
    b.nets.extend(["C", "D"].map(|name| Net { name: name.into() }));
    b.components[0].footprint.items = copper;
    b.items = vec![track(20, net, (x, -3.0), (x, 3.0), 0.2)].into_iter().map(Into::into).collect();
    check(&b).iter().filter(|v| matches!(v.kind, Kind::Clearance | Kind::Short) && v.items.contains(&ItemRef::Item(Id(20)))).count()
}

#[test]
fn a_bridge_of_a_net_tie_clears_only_the_nets_its_own_copper_joins() {
    // Pads 1 and 2 (A, B) joined by a bridge in two pieces, and 3 and 4 (C, D) by another.
    let at = |y: f64| [(0.0, y), (2.0, y), (4.0, y)];
    let ([a, m, b], [c, _, d]) = (at(0.0), at(10.0));
    let tie = vec![pad(1, "1", n(0), a), pad(2, "2", n(1), b), pad(3, "3", n(2), c), pad(4, "4", n(3), d), track(5, None, a, m, 0.3), track(6, None, m, b, 0.3), track(7, None, c, d, 0.3)];
    // Across the first piece only.
    let hits: Vec<usize> = (0..4).map(|i| hits_across_a_tie(tie.clone(), n(i), 1.2)).collect();
    assert_eq!(hits, [0, 0, 1, 1], "the A to B bridge joins neither C nor D");
}

#[test]
fn a_pad_of_a_net_tie_on_no_net_keeps_its_clearance() {
    // Pad 3 is on no net, away from the bridge and then on it.
    for x in [6.0, 2.0] {
        let tie = vec![pad(1, "1", n(0), (0.0, 0.0)), pad(2, "2", n(1), (4.0, 0.0)), pad(3, "3", None, (x, 0.0)), track(5, None, (0.0, 0.0), (4.0, 0.0), 0.3)];
        assert_eq!([0, 1].map(|i| hits_across_a_tie(tie.clone(), n(i), x)), [1, 1], "pad 3 at {x}");
    }
}

fn square(lo: f64, hi: f64) -> Vec<Edge> {
    let c = [pt(mm(lo), mm(lo)), pt(mm(hi), mm(lo)), pt(mm(hi), mm(hi)), pt(mm(lo), mm(hi))];
    (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect()
}

#[test]
fn an_unnumbered_pad_is_named_in_words_in_a_violation() {
    let mut b = board();
    b.outline = square(0.0, 20.0);
    let it = pad(1, "", None, (30.0, 5.0));
    let comp = Component { id: Id(9), origin: None, designator: "J1".into(), placement: Default::default(), footprint: pcb::Footprint { items: vec![it], ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() };
    b.components.push(comp.into());
    let v: Vec<Violation> = check(&b).into_iter().filter(|v| v.kind == Kind::EdgeClearance && v.message.contains("off the board")).collect();
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].message.contains("A pad of J1 that has no number is off the board"), "{}", v[0].message);
    assert!(v[0].items.contains(&ItemRef::Pad { designator: "J1".into(), pad: String::new() }), "the result keeps its pad fields");
}

#[test]
fn copper_off_the_board_or_inside_a_cutout_is_reported() {
    let mut b = board();
    b.outline = square(0.0, 20.0);
    b.cutouts = vec![square(8.0, 12.0)];
    // On the board, far outside the outline, and in the middle of the cutout: none near an edge.
    b.items = vec![track(1, n(0), (2.0, 3.0), (6.0, 3.0), 0.2), track(2, n(0), (30.0, 5.0), (35.0, 5.0), 0.2), track(3, n(0), (9.5, 10.0), (10.5, 10.0), 0.2)].into_iter().map(Into::into).collect();
    let v: Vec<Violation> = check(&b).into_iter().filter(|v| v.kind == Kind::EdgeClearance).collect();
    assert_eq!(v.iter().map(|v| v.items.clone()).collect::<Vec<_>>(), [[ItemRef::Item(Id(2))], [ItemRef::Item(Id(3))]]);
    assert!(v.iter().all(|v| v.message.contains("is off the board (outside the outline or inside a cutout)")), "{v:?}");
    assert_eq!(v[0].at, pt(mm(30.0), mm(5.0)));
    // A cutout region placed in the editor counts as well as one kept as edges.
    b.cutouts.clear();
    assert!(check(&b).iter().all(|v| v.items != [ItemRef::Item(Id(3))]));
    let hole = Polygon { outline: vec![pt(mm(8.0), mm(8.0)), pt(mm(12.0), mm(8.0)), pt(mm(12.0), mm(12.0)), pt(mm(8.0), mm(12.0))], holes: vec![] };
    b.items.push(Item { id: Id(4), origin: None, net: None, kind: pcb::Kind::Region { layer: Layer::Copper(0), polygon: hole, kind: RegionKind::BoardCutout } }.into());
    assert!(check(&b).iter().any(|v| v.kind == Kind::EdgeClearance && v.items == [ItemRef::Item(Id(3))]));
    // An outline that is not closed has no inside, so nothing is called outside it. The cutout still has one.
    b.outline.pop();
    let v: Vec<Violation> = check(&b).into_iter().filter(|v| v.kind == Kind::EdgeClearance).collect();
    assert_eq!(v.iter().map(|v| v.items.clone()).collect::<Vec<_>>(), [[ItemRef::Item(Id(3))]], "{v:?}");
}

#[test]
fn off_the_board_is_judged_against_an_outline_with_arcs_and_rounded_joins() {
    // Three sides of a 20 mm square, closed by a half circle bulging left of x = 0; one join is
    // 3 nm off, as the ends of a flattened arc can be.
    let mut b = board();
    let line = |a: (f64, f64), b: (f64, f64)| Edge::Line { a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)) };
    b.outline = vec![
        line((0.0, 0.0), (20.0, 0.0)),
        line((20.0, 0.0), (20.0, 20.0)),
        Edge::Line { a: pt(mm(20.0), mm(20.0)), b: pt(3, mm(20.0)) },
        Edge::Arc { arc: coppercraft_geom::Arc { centre: pt(0, mm(10.0)), radius: mm(10.0), start: 90.0, sweep: 180.0 } },
    ];
    // In the bulge (on the board), in the square, and left of the bulge (off it).
    b.items = vec![track(1, n(0), (-6.0, 10.0), (-4.0, 10.0), 0.2), track(2, n(0), (5.0, 10.0), (8.0, 10.0), 0.2), track(3, n(0), (-15.0, 10.0), (-13.0, 10.0), 0.2)].into_iter().map(Into::into).collect();
    let v = check(&b);
    assert_eq!(kinds(&v), vec![Kind::EdgeClearance], "{v:?}");
    assert_eq!(v[0].items, vec![ItemRef::Item(Id(3))]);
}

#[test]
fn a_board_edge_arc_at_the_clearance_rule_is_not_flagged_for_its_chords() {
    let mut b = board();
    b.outline = vec![Edge::Arc { arc: coppercraft_geom::Arc { centre: pt(0, 0), radius: mm(10.0), start: 0.0, sweep: 360.0 } }];
    let mut p = pad(1, "1", n(0), (0.0, 0.0));
    let pcb::Kind::Pad(x) = &mut p.kind else { unreachable!() };
    (x.size, x.at) = (pt(mm(0.2), mm(0.2)), coppercraft_geom::Point::polar(pt(0, 0), mm(9.6), 1.0));
    b.items = vec![p.into()];
    let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::EdgeClearance).collect();
    assert!(v.is_empty(), "{v:?}");
}

#[test]
fn doubled_or_overlapping_edges_do_not_confuse_what_is_off_the_board() {
    let off = |b: &Board| -> Vec<Vec<ItemRef>> { check(b).into_iter().filter(|v| v.message.contains("is off the board")).map(|v| v.items).collect() };
    let mut b = board();
    b.items = vec![track(1, n(0), (3.0, 3.0), (6.0, 3.0), 0.2), track(2, n(0), (9.5, 10.0), (10.5, 10.0), 0.2)].into_iter().map(Into::into).collect();
    // A cutout and no outline: only the copper in the cutout is known to be off the board.
    b.cutouts = vec![square(8.0, 12.0)];
    assert_eq!(off(&b), [[ItemRef::Item(Id(2))]]);
    // The same outline drawn twice, the second time backwards, is still one outline.
    b.outline = square(0.0, 20.0);
    b.outline.extend(square(0.0, 20.0).into_iter().map(|e| if let Edge::Line { a, b } = e { Edge::Line { a: b, b: a } } else { e }));
    assert_eq!(off(&b), [[ItemRef::Item(Id(2))]]);
    // Copper where two cutouts overlap is in a cutout.
    b.cutouts.push(square(7.0, 13.0));
    assert_eq!(off(&b), [[ItemRef::Item(Id(2))]]);
}

/// The annular ring is the thinnest one on any layer the pad is on: an inner or bottom size counts,
/// but not on a layer the board lacks, one the pad was removed from, or a plane.
#[test]
fn the_annular_ring_is_the_smallest_on_any_layer_of_the_pad() {
    use coppercraft_model::pcb::{Hole, LayerStack, StackKind, StackLayer, Stripped};
    let sl = |layer, kind| StackLayer { layer: Some(layer), name: String::new(), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let rings = |inner: Option<Layer>, mid: f64, bottom: f64, strip: Option<Layer>| {
        let mut b = board();
        let layers = std::iter::once(Layer::Copper(0)).chain(inner).chain([Layer::Copper(9)]);
        b.stack = LayerStack { layers: layers.map(|l| sl(l, if matches!(l, Layer::Plane(_)) { StackKind::Plane } else { StackKind::Signal })).collect() };
        let mut item = pad(1, "1", n(0), (0.0, 0.0));
        let pcb::Kind::Pad(p) = &mut item.kind else { unreachable!() };
        let size = |d: f64| Some((PadShape::Round, pt(mm(d), mm(d))));
        (p.layer, p.size, p.mid, p.bottom) = (Layer::MultiLayer, pt(mm(1.6), mm(1.6)), size(mid), size(bottom));
        p.hole = Some(Hole { diameter: mm(0.8), slot: None, plated: true });
        b.items = vec![item.into()];
        b.stripped = strip.map(|l| Stripped { id: Id(1), pad: None, layers: vec![l] }).into_iter().collect();
        check(&b).into_iter().filter(|v| v.kind == Kind::AnnularRing).map(|v| v.message).collect::<Vec<_>>()
    };
    let inner = Some(Layer::Copper(1));
    assert!(rings(inner, 1.6, 1.6, None).is_empty());
    let mid = rings(inner, 0.9, 1.6, None);
    assert!(mid.len() == 1 && mid[0].contains("ring 0.050 mm on Mid-Layer 1"), "{mid:?}");
    let bottom = rings(inner, 1.6, 0.9, None);
    assert!(bottom.len() == 1 && bottom[0].contains("on Bottom Layer"), "{bottom:?}");
    assert!(rings(None, 0.9, 1.6, None).is_empty(), "no inner layer");
    assert!(rings(inner, 0.9, 1.6, inner).is_empty(), "the inner pad is removed");
    assert!(rings(Some(Layer::Plane(0)), 0.9, 1.6, None).is_empty(), "planes have no pads");
    assert!(rings(inner, 0.0, 1.6, None).is_empty(), "size 0 is no pad on that layer");
}

/// A plated slot's copper has to keep the minimum annular ring all round it, just as a round
/// hole does.
#[test]
fn a_plated_slot_pad_keeps_its_annular_ring() {
    let slot_pad = |size: (f64, f64), dia: f64, len: f64, plated: bool| {
        let mut item = pad(1, "1", n(0), (0.0, 0.0));
        let pcb::Kind::Pad(p) = &mut item.kind else { unreachable!() };
        (p.layer, p.size) = (Layer::MultiLayer, pt(mm(size.0), mm(size.1)));
        p.hole = Some(pcb::Hole { diameter: mm(dia), slot: Some(mm(len)), plated });
        item
    };
    let rings = |item: Item| {
        let mut b = board();
        b.items = vec![item.into()];
        check(&b).into_iter().filter(|v| v.kind == Kind::AnnularRing).map(|v| v.message).collect::<Vec<_>>()
    };
    // A 1.2 mm slot in a 1.0 mm pad breaks out of it.
    let out = rings(slot_pad((1.0, 1.0), 0.5, 1.2, true));
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("annular ring -0.100 mm"), "{}", out[0]);
    // 0.1 mm of copper beside a 1.2 x 0.6 mm slot is under the default 0.13 mm ring.
    let thin = rings(slot_pad((1.4, 0.85), 0.6, 1.2, true));
    assert_eq!(thin.len(), 1, "{thin:?}");
    assert!(thin[0].contains("annular ring 0.100 mm"), "{}", thin[0]);
    assert!(rings(slot_pad((2.0, 1.2), 0.6, 1.2, true)).is_empty());
    assert!(rings(slot_pad((1.0, 1.0), 0.5, 1.2, false)).is_empty(), "a non-plated slot has no ring to check");
}

/// A blind via from a bottom-side part's own top runs from the board's bottom: it touches a track
/// there and not one on the top.
#[test]
fn a_blind_via_in_a_bottom_part_is_checked_on_the_layers_it_joins() {
    let on = |layer: u8| {
        let mut b = board();
        b.stack.layers = (0..4).map(|i| pcb::StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }).collect();
        let via = pcb::Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() };
        let placement = coppercraft_geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: true };
        let items = vec![Item { id: Id(5), origin: None, net: n(1), kind: pcb::Kind::Via(via) }];
        b.components = vec![Component { id: Id(9), origin: None, designator: "U1".into(), placement, footprint: pcb::Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into()];
        let mut t = track(1, n(0), (-2.0, 0.0), (2.0, 0.0), 0.2);
        if let pcb::Kind::Track { layer: l, .. } = &mut t.kind {
            *l = Layer::Copper(layer);
        }
        b.items = vec![t.into()];
        kinds(&check(&b)).contains(&Kind::Short)
    };
    assert_eq!([0, 1, 2, 3].map(on), [false, false, true, true]);
}

#[test]
fn a_bare_hole_is_still_on_its_pads_net() {
    let mut b = board();
    let mut hole = pad(1, "1", n(0), (0.0, 0.0));
    let pcb::Kind::Pad(p) = &mut hole.kind else { unreachable!() };
    p.layer = Layer::MultiLayer;
    p.hole = Some(pcb::Hole { diameter: mm(1.0), slot: None, plated: false });
    // Copper 0.05 mm from the hole's edge: fine on the hole's own net, too close on another.
    let near = |net| track(2, n(net), (0.65, -2.0), (0.65, 2.0), 0.2);
    let clearance = |b: &Board| check(b).iter().filter(|v| v.kind == Kind::Clearance).count();
    b.items = vec![hole.clone().into(), near(0).into()];
    assert_eq!(clearance(&b), 0, "{:?}", check(&b));
    b.items = vec![hole.clone().into(), near(1).into()];
    assert_eq!(clearance(&b), 1, "{:?}", check(&b));
    // The drill cuts copper that goes into the hole, whatever its net.
    for (y, cut) in [(0.0, 1), (0.55, 1), (0.6, 0)] {
        b.items = vec![hole.clone().into(), track(2, n(0), (-2.0, y), (2.0, y), 0.2).into()];
        assert_eq!(clearance(&b), cut, "{y}: {:?}", check(&b));
    }
    // An area round the hole or ending on it stays whole; a neck across it is parted.
    for (from, to, cut) in [((-3.0, -3.0), (3.0, 3.0), 0), ((-3.0, -3.0), (0.2, 3.0), 0), ((-3.0, -0.2), (3.0, 0.2), 1)] {
        let area = pcb::Kind::Fill { layer: Layer::Copper(0), a: pt(mm(from.0), mm(from.1)), b: pt(mm(to.0), mm(to.1)), angle: 0.0 };
        b.items = vec![hole.clone().into(), pcb::Item { id: Id(2), origin: None, net: n(0), kind: area }.into()];
        assert_eq!(clearance(&b), cut, "{from:?} {to:?}: {:?}", check(&b));
    }
}

#[test]
fn a_bare_hole_must_not_open_the_copper_of_its_own_net() {
    let mut hole = pad(1, "1", n(0), (0.0, 0.0));
    let pcb::Kind::Pad(p) = &mut hole.kind else { unreachable!() };
    p.layer = Layer::MultiLayer;
    p.hole = Some(pcb::Hole { diameter: mm(1.0), slot: None, plated: false });
    let fill = |id, a: (f64, f64), b: (f64, f64)| pcb::Item { id: Id(id), origin: None, net: n(0), kind: pcb::Kind::Fill { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), angle: 0.0 } };
    let round = |x: f64, size: f64| {
        let mut i = pad(9, "9", n(0), (x, 0.0));
        let pcb::Kind::Pad(p) = &mut i.kind else { unreachable!() };
        p.size = pt(mm(size), mm(size));
        i
    };
    let at = |hole: &Item, copper: Vec<pcb::Item>| {
        let mut b = board();
        b.items = std::iter::once(hole.clone()).chain(copper).map(Into::into).collect();
        check(&b).iter().filter(|v| v.kind == Kind::Clearance).count()
    };
    let clearance = |copper| at(&hole, copper);
    let (left, right) = (fill(2, (-3.0, -0.2), (0.3, 0.2)), fill(3, (-0.3, -0.2), (3.0, 0.2)));
    // The two only meet where the drill goes: the net is open.
    assert_eq!(clearance(vec![left.clone(), right.clone()]), 2);
    // Each alone, or ending in the hole short of the other, is cut back but not parted.
    assert_eq!(clearance(vec![left.clone()]), 0);
    assert_eq!(clearance(vec![left.clone(), fill(3, (0.35, -0.2), (3.0, 0.2))]), 0);
    // They also meet beside the hole, or lie on an area all round it.
    assert_eq!(clearance(vec![fill(2, (-3.0, -2.0), (0.3, 2.0)), fill(3, (-0.3, -2.0), (3.0, 2.0))]), 0);
    assert_eq!(clearance(vec![left, right, fill(4, (-3.0, -3.0), (3.0, 3.0))]), 0);
    // Nothing is left of a pad or a fill in the hole, and too little of a pad whose middle is in it.
    assert_eq!(clearance(vec![fill(2, (-0.3, -0.3), (0.3, 0.3))]), 1);
    for (x, size, cut) in [(0.0, 0.6, 1), (0.3, 0.8, 1), (0.8, 0.8, 0)] {
        assert_eq!(clearance(vec![round(x, size)]), cut, "{size} mm pad {x} mm off");
    }
    // The same for a slot, 3 mm long: a neck across one end, two that meet in it, an area along it.
    let mut slot = hole.clone();
    let pcb::Kind::Pad(p) = &mut slot.kind else { unreachable!() };
    p.hole = Some(pcb::Hole { diameter: mm(1.0), slot: Some(mm(3.0)), plated: false });
    assert_eq!(at(&slot, vec![fill(2, (1.0, -3.0), (1.2, 3.0))]), 1);
    assert_eq!(at(&slot, vec![fill(2, (-3.0, -0.2), (0.3, 0.2)), fill(3, (-0.3, -0.2), (3.0, 0.2))]), 2);
    assert_eq!(at(&slot, vec![fill(2, (-3.0, 0.1), (3.0, 3.0))]), 0);
}

/// `not InPolygonClass('ToEdge')` on the edge rule lets the pours of that class run to the board
/// edge, and no other pour.
#[test]
fn an_edge_rule_can_leave_out_the_pours_of_a_polygon_class() {
    let square = |x0: f64, y0: f64, x1: f64, y1: f64| vec![pt(mm(x0), mm(y0)), pt(mm(x1), mm(y0)), pt(mm(x1), mm(y1)), pt(mm(x0), mm(y1))];
    let pour = |id, name: &str, y: f64| {
        let outline = square(0.1, y, 5.0, y + 2.0);
        let fill = vec![coppercraft_geom::Polygon { outline: outline.clone(), holes: vec![] }].into();
        Item { id: Id(id), origin: None, net: n(0), kind: pcb::Kind::Pour(pcb::Pour { name: name.into(), layer: Layer::Copper(0), outline, net: n(0), order: 0, remove_islands: false, settings: Default::default(), fill, poured: 0 }) }
    };
    let mut b = board();
    let ring = square(0.0, 0.0, 10.0, 10.0);
    b.outline = (0..4).map(|i| Edge::Line { a: ring[i], b: ring[(i + 1) % 4] }).collect();
    b.items = vec![pour(1, "edge_1", 2.0).into(), pour(2, "inner", 6.0).into()];
    let mut r = Rule::new(RuleKind::BoardOutlineClearance, "Edge", 1);
    r.set("GAP", "0.381mm");
    r.set_scope1("not InPolygonClass('ToEdge')");
    b.rules = vec![r];
    b.polygon_classes = vec![pcb::PolygonClass { name: "ToEdge".into(), polygons: vec!["Edge_1".into()] }];
    let v: Vec<Violation> = check(&b).into_iter().filter(|v| matches!(v.kind, Kind::EdgeClearance | Kind::UncheckedScope)).collect();
    assert_eq!(v.iter().map(|v| v.items.clone()).collect::<Vec<_>>(), [vec![ItemRef::Item(Id(2))]], "{v:?}");
}

#[test]
fn a_clearance_fault_has_the_area_between_its_tracks() {
    let mut b = board();
    b.items = vec![track(1, n(0), (0.0, 0.0), (5.0, 0.0), 0.2), track(2, n(1), (0.0, 0.3), (5.0, 0.3), 0.2)].into_iter().map(Into::into).collect();
    let v = check(&b).into_iter().find(|v| v.kind == Kind::Clearance).expect("a clearance violation");
    let polys = Areas::new(&b).of(&v);
    assert_eq!(polys.len(), 1);
    let p = &polys[0];
    assert!(p.len() > 2, "{p:?}");
    let (min, max) = p.iter().fold((p[0], p[0]), |(lo, hi), &q| (pt(lo.x.min(q.x), lo.y.min(q.y)), pt(hi.x.max(q.x), hi.y.max(q.y))));
    let (x0, x1, y0, y1) = (mm(0.0), mm(5.0), mm(0.0), mm(0.3));
    assert!(min.x >= x0 && max.x <= x1 && min.y >= y0 && max.y <= y1, "{p:?}");
    assert!(p.iter().all(|q| q.y > y0 && q.y < y1), "the area lies between the two tracks: {p:?}");
}

#[test]
fn an_unrouted_net_has_no_area() {
    let mut b = board();
    b.items = vec![pad(1, "1", n(0), (0.0, 0.0)), pad(2, "2", n(0), (5.0, 0.0))].into_iter().map(Into::into).collect();
    let v = check(&b);
    assert_eq!(kinds(&v), vec![Kind::Unrouted]);
    assert!(Areas::new(&b).of(&v[0]).is_empty());
}

#[test]
fn the_area_of_a_long_fault_is_only_where_the_tracks_come_close() {
    let mut b = board();
    b.items = vec![track(1, n(0), (0.0, 0.0), (50.0, 0.0), 0.2), track(2, n(1), (20.0, 0.3), (21.0, 0.3), 0.2)].into_iter().map(Into::into).collect();
    let v = check(&b).into_iter().find(|v| v.kind == Kind::Clearance).expect("a clearance violation");
    let polys = Areas::new(&b).of(&v);
    assert_eq!(polys.len(), 1);
    let p = &polys[0];
    let (min, max) = p.iter().fold((p[0], p[0]), |(lo, hi), &q| (pt(lo.x.min(q.x), lo.y.min(q.y)), pt(hi.x.max(q.x), hi.y.max(q.y))));
    assert!(max.x - min.x <= mm(2.0), "the area is local: {min:?}..{max:?}");
}

#[test]
fn a_mask_sliver_has_the_area_between_its_pads() {
    let mut b = board();
    let pin = |id: u64, name: &str, x: f64| Item {
        id: Id(id),
        origin: None,
        net: None,
        kind: pcb::Kind::Pad(Pad { name: name.into(), at: pt(mm(x), 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(0.3), mm(0.3)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }),
    };
    let footprint = pcb::Footprint { items: vec![pin(1, "1", 0.0), pin(2, "2", 0.5)], ..Default::default() };
    b.components = vec![Component { id: Id(10), origin: None, designator: "U1".into(), placement: Default::default(), footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }].into_iter().map(Into::into).collect();
    let mut r = Rule::new(RuleKind::MinimumSolderMaskSliver, "R", 1);
    r.set("MINSOLDERMASKWIDTH", coppercraft_rules::format_length(mm(0.254)));
    b.rules.push(r);
    let v = check(&b).into_iter().find(|v| v.kind == Kind::MaskSliver).expect("a mask sliver");
    let polys = Areas::new(&b).of(&v);
    assert!(!polys.is_empty());
    let (lo, hi) = (pt(mm(-0.2), mm(-0.2)), pt(mm(0.7), mm(0.2)));
    assert!(polys.iter().flatten().all(|&q| q.x >= lo.x && q.x <= hi.x && q.y >= lo.y && q.y <= hi.y), "{polys:?}");
}

#[test]
fn too_close_holes_have_an_area() {
    let mut b = board();
    let via = |id: u64, x: f64| Item {
        id: Id(id),
        origin: None,
        net: None,
        kind: pcb::Kind::Via(Via { at: pt(mm(x), 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }),
    };
    b.items = vec![via(1, 0.0), via(2, 0.5)].into_iter().map(Into::into).collect();
    let v = check(&b).into_iter().find(|v| v.kind == Kind::HoleToHole).expect("holes too close");
    assert!(!Areas::new(&b).of(&v).is_empty());
}
