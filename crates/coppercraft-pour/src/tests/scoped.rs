//! A pour keeps each object the gap of the Clearance rule that holds for the two.

use super::*;
use coppercraft_model::pcb::{DiffPair, Net, NetClass, Pad, PadShape, Via};

const TOP: Layer = Layer::Copper(0);

fn clearance(name: &str, priority: i64, gap: &str, a: &str, b: &str) -> Rule {
    let mut r = Rule::new(RuleKind::Clearance, name, priority);
    r.set("GAP", gap);
    r.set("NETSCOPE", "DifferentNets");
    r.set_scope1(a);
    r.set_scope2(b);
    r
}

/// A GND pour with a track of each other net across it, 5 mm apart: D_P and D_N (a pair by
/// name), SIG and CLK (in the class Fast), all wider apart than any rule here.
fn board(rules: Vec<Rule>) -> (Board, Id) {
    let net = |n: &str| Net { name: n.into() };
    let mut b = Board { nets: ["GND", "D_P", "D_N", "SIG", "CLK"].map(net).into(), rules, ..Default::default() };
    b.classes = vec![NetClass { name: "Fast".into(), nets: vec!["CLK".into()] }];
    let id = add_pour(&mut b, TOP, Some(NetId(0)), pt(0, 0), pt(mm(40.0), mm(30.0)));
    for n in 1..5 {
        let y = mm(5.0 * f64::from(n));
        track(&mut b, TOP, Some(NetId(n)), pt(mm(5.0), y), pt(mm(35.0), y), mm(0.2));
    }
    track(&mut b, TOP, Some(NetId(0)), pt(mm(5.0), mm(28.0)), pt(mm(35.0), mm(28.0)), mm(0.2));
    (b, id)
}

/// The rules of a board that keeps its ground pour well off its controlled impedance traces.
fn impedance() -> Vec<Rule> {
    vec![
        clearance("Poly_vs_IMPEDANCE", 1, "0.5mm", "inPoly", "(InNetClass('Fast') or InAnyDifferentialPair) and (iswire or isarc)"),
        clearance("Poly_vs_REST", 2, "0.2mm", "inPoly", "iswire or isarc or ispad or IsThruPin"),
        clearance("Everything", 3, "0.1mm", "All", "All"),
    ]
}

/// The gap the pour keeps to the copper of net `n` in `role`, in micrometres.
fn kept(b: &Board, id: Id, n: u32, role: Role) -> i64 {
    let fill = stored(b, id);
    let near = flat::flatten(b, mm(0.005)).into_iter().filter(|c| c.layer == 0 && c.net == Some(NetId(n)) && c.role == role && !matches!(&c.item.map(|i| &b.items[i].kind), Some(Kind::Pour(_))));
    (near.map(|c| gap(fill, &c)).fold(f64::INFINITY, f64::min) / 1000.0).round() as i64
}

fn clean(b: &Board) {
    let found: Vec<_> = coppercraft_drc::check(b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short)).collect();
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(stale(b), []);
}

#[test]
fn a_pour_keeps_the_gap_of_the_best_rule_for_each_object() {
    let (mut b, id) = board(impedance());
    repour_all(&mut b).unwrap();
    assert_eq!([1, 2, 3, 4].map(|n| kept(&b, id, n, Role::Copper)), [500, 500, 200, 500]);
    clean(&b);
    // The same rule written the other way round.
    let mut turned = b.clone();
    let (one, two) = (b.rules[0].scope1().to_string(), b.rules[0].scope2().to_string());
    turned.rules[0].set_scope1(&two);
    turned.rules[0].set_scope2(&one);
    repour_all(&mut turned).unwrap();
    assert!(poured(&turned)[0].2 == poured(&b)[0].2);
    // A disabled rule does not count.
    b.rules[0].set("ENABLED", "FALSE");
    assert_eq!(stale(&b), [id]);
    repour_all(&mut b).unwrap();
    assert_eq!([1, 2, 3, 4].map(|n| kept(&b, id, n, Role::Copper)), [200; 4]);
    clean(&b);
}

/// Current sense nets are named `VIN+` and `VIN-` too: a board that defines its pairs means those.
#[test]
fn nets_named_like_a_pair_are_one_for_scopes_only_when_the_board_defines_none() {
    let (mut b, id) = board(impedance());
    b.pairs = vec![DiffPair { name: "S".into(), positive: "SIG".into(), negative: "CLK".into() }];
    repour_all(&mut b).unwrap();
    assert_eq!([1, 2, 3, 4].map(|n| kept(&b, id, n, Role::Copper)), [200, 200, 500, 500]);
    clean(&b);
}

#[test]
fn a_rules_table_of_object_types_sets_the_gap_by_type() {
    let mut rules = impedance();
    rules[0] = clearance("Poly_vs_All", 1, "0.2mm", "inPoly", "All");
    // 1/10000 mil: 0.4 mm to holes' pads, 0.3 mm to vias.
    rules[0].set("OBJECTCLEARANCES", "ClearanceObj_THPad-ClearanceObj_Poly:157480;ClearanceObj_Via-ClearanceObj_Poly:118110;ClearanceObj_Track-ClearanceObj_Hole:0");
    let (mut b, id) = board(rules);
    let via = Via { at: pt(mm(20.0), mm(7.5)), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(1), mask: Default::default() };
    let pad = |x: f64, hole| Kind::Pad(Pad { name: "1".into(), at: pt(mm(x), mm(7.5)), angle: 0.0, layer: if hole { Layer::MultiLayer } else { TOP }, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: hole.then_some(coppercraft_model::pcb::Hole { diameter: mm(0.5), slot: None, plated: true }), net: None });
    for (net, kind) in [(1, Kind::Via(via)), (2, pad(10.0, true)), (3, pad(30.0, false))] {
        let id = next_id(&b);
        b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind }.into());
    }
    repour_all(&mut b).unwrap();
    assert_eq!([kept(&b, id, 1, Role::Via), kept(&b, id, 2, Role::Pad), kept(&b, id, 3, Role::Pad), kept(&b, id, 1, Role::Copper)], [300, 400, 200, 200]);
    clean(&b);
}

#[test]
fn a_pours_own_clearance_only_widens_the_rules() {
    let (mut b, id) = board(impedance());
    for (own, want) in [(0.05, [500, 200]), (0.3, [500, 300]), (0.7, [700, 700])] {
        let Kind::Pour(p) = &mut b.items.iter_mut().find(|i| i.id == id).unwrap().kind else { unreachable!() };
        p.settings.clearance = Some(mm(own));
        repour_all(&mut b).unwrap();
        assert_eq!([kept(&b, id, 1, Role::Copper), kept(&b, id, 3, Role::Copper)], want, "{own} mm");
        clean(&b);
    }
    // Alone on a board with no rule, it is the gap.
    b.rules.clear();
    let Kind::Pour(p) = &mut b.items.iter_mut().find(|i| i.id == id).unwrap().kind else { unreachable!() };
    p.settings.clearance = Some(mm(0.15));
    repour_all(&mut b).unwrap();
    assert_eq!(kept(&b, id, 1, Role::Copper), 150);
}

#[test]
fn a_scope_the_board_cannot_answer_never_narrows_the_gap() {
    for (first, second, want) in [("0.4mm", "0.2mm", 400), ("0.1mm", "0.2mm", 200)] {
        let (mut b, id) = board(vec![
            clearance("Room", 1, first, "inPoly", "WithinRoom('Analogue') and iswire"),
            clearance("Everything", 2, second, "All", "All"),
        ]);
        repour_all(&mut b).unwrap();
        assert_eq!(kept(&b, id, 3, Role::Copper), want);
        clean(&b);
    }
}

#[test]
fn a_scoped_rule_reaches_past_the_board_wide_gap_and_makes_pours_stale() {
    let (mut b, id) = board(impedance());
    // Outside the pour's outline, nearer than the scoped gap but further than the board-wide one.
    track(&mut b, TOP, Some(NetId(4)), pt(mm(5.0), mm(-0.4)), pt(mm(35.0), mm(-0.4)), mm(0.2));
    repour_all(&mut b).unwrap();
    assert_eq!(kept(&b, id, 4, Role::Copper), 500);
    clean(&b);
    type Edit = fn(&mut Board);
    for (what, edit) in [
        ("the gap", (|b| b.rules[0].set("GAP", "0.6mm")) as Edit),
        ("the class", |b| b.classes[0].nets.push("SIG".into())),
        ("the pair", |b| b.nets[1].name = "X".into()),
    ] {
        let mut b = b.clone();
        edit(&mut b);
        assert_eq!(stale(&b), [id], "{what}");
    }
    // A rule that changes no gap here leaves the pour current.
    b.classes[0].nets.push("GND".into());
    assert_eq!(stale(&b), []);
}

#[test]
fn pours_keep_the_scoped_gap_from_each_other() {
    let mut rules = impedance();
    rules.push(clearance("Poly_vs_POLY", 0, "0.8mm", "inPoly", "inPoly"));
    let (mut b, _) = board(rules);
    let id = add_pour(&mut b, TOP, Some(NetId(3)), pt(mm(4.0), mm(14.0)), pt(mm(36.0), mm(16.0)));
    let Kind::Pour(p) = &mut b.items.iter_mut().find(|i| i.id == id).unwrap().kind else { unreachable!() };
    p.order = 1;
    b.items.iter_mut().for_each(|i| if let Kind::Pour(p) = &mut i.kind { p.order = 1 - p.order });
    repour_all(&mut b).unwrap();
    let fills = poured(&b);
    let near = edges(&fills[0].2).iter().flat_map(|a| edges(&fills[1].2).into_iter().map(move |c| segment_distance(a.0, a.1, c.0, c.1))).fold(f64::INFINITY, f64::min);
    assert_eq!((near / 1000.0).round() as i64, 800);
    clean(&b);
}

#[test]
fn touched_marks_a_later_pour_stale_at_its_own_gap() {
    for own in [true, false] {
        let mut b = plain();
        let p = add_pour(&mut b, TOP, Some(NetId(0)), pt(0, 0), pt(mm(18.0), mm(10.0)));
        let q = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(20.0), 0), pt(mm(30.0), mm(10.0)));
        if own {
            pour_mut(&mut b, q).settings.clearance = Some(mm(1.0));
        } else {
            b.rules = vec![clearance("Default", 2, "0.254mm", "All", "All"), clearance("Poly_to_poly", 1, "1mm", "inPoly", "inPoly")];
        }
        for id in [p, q] {
            let pour = pour_mut(&mut b, id);
            pour.remove_islands = false;
        }
        pour_mut(&mut b, p).order = 0;
        pour_mut(&mut b, q).order = 1;
        repour_all(&mut b).unwrap();
        assert_eq!(stale(&b), [], "{own}");
        let was = pour_mut(&mut b, p).outline.clone();
        pour_mut(&mut b, p).outline = vec![pt(0, 0), pt(mm(19.3), 0), pt(mm(19.3), mm(10.0)), pt(0, mm(10.0))];
        touched(&mut b, p, &was);
        assert_eq!(stale(&b), [p, q], "{own}");
    }
}

/// Rules by polygon class, and by whether a via goes through, hold for the pour too: two vias
/// with one hole size but not one span keep their own gaps.
#[test]
fn a_polygon_class_and_through_vias_set_the_gap() {
    let (mut b, id) = board(vec![
        clearance("Through", 1, "0.5mm", "InPolygonClass('Ground')", "IsThruVia"),
        clearance("Ground", 2, "0.3mm", "InPolygonClass('Ground')", "All"),
        clearance("Everything", 3, "0.1mm", "All", "All"),
    ]);
    b.stack.layers = (0..4).map(|i| coppercraft_model::pcb::StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: coppercraft_model::pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }).collect();
    for (net, x, to) in [(1, 10.0, 1), (2, 20.0, 3)] {
        let via = Via { at: pt(mm(x), mm(7.5)), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(to), mask: Default::default() };
        let id = next_id(&b);
        b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Via(via) }.into());
    }
    let gaps = |b: &Board| [kept(b, id, 1, Role::Via), kept(b, id, 2, Role::Via), kept(b, id, 3, Role::Copper)];
    let Kind::Pour(p) = &mut b.items.iter_mut().find(|i| i.id == id).unwrap().kind else { unreachable!() };
    p.name = "GND_1".into();
    b.polygon_classes = vec![coppercraft_model::pcb::PolygonClass { name: "Ground".into(), polygons: vec!["gnd_1".into()] }];
    repour_all(&mut b).unwrap();
    assert_eq!(gaps(&b), [300, 500, 300]);
    clean(&b);
    // Out of the class it keeps the board-wide gap, and the fill it has is out of date.
    b.polygon_classes[0].polygons = vec!["other".into()];
    assert_eq!(stale(&b), [id]);
    repour_all(&mut b).unwrap();
    assert_eq!(gaps(&b), [100, 100, 100]);
}
