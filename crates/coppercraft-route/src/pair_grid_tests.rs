//! A steered pair under a ball grid array: out of it and into it on vias between the balls.

use super::*;
use crate::pair_tests::{add, applied, board, breaks, p};
use coppercraft_geom::pt;
use coppercraft_model::pcb::{Kind, Pad, PadShape};
use coppercraft_model::rules::RuleKind;

#[test]
fn a_pair_leaves_from_under_a_ball_grid_array_on_vias_between_the_balls() {
    let mut b = board();
    b.items.clear();
    for (i, j) in (0..8).flat_map(|i| (0..8).map(move |j| (i, j))) {
        let net = match (i, j) {
            (3, 3) => 0,
            (4, 3) => 1,
            _ => 2,
        };
        let at = p(10.0 + f64::from(i), 6.0 + f64::from(j));
        add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(0.5), mm(0.5)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }
    for r in &mut b.rules {
        if matches!(r.kind(), RuleKind::Clearance) {
            r.set("GAP", "0.1mm");
            r.set("GENERICCLEARANCE", "0.1mm");
        }
    }
    let mut r = InteractivePair::start(&b, &PairStart::At(p(13.0, 9.0)), None, SteerOptions { via: Some((mm(0.4), mm(0.2))), width: Some(mm(0.1)), gap: Some(mm(0.1)), ..Default::default() }).unwrap();
    let c = r.move_to(p(13.5, 9.5));
    r.switch_to(Layer::Copper(1)).unwrap_or_else(|e| panic!("{e}, at {:?}", c.end));
    let c = r.move_to(p(30.0, 15.0));
    assert!(c.reached, "{:?}", c.blocked);
    r.fix();
    let bad: Vec<String> = breaks(&applied(&b, &r.commit())).into_iter().filter(|m| m.contains("learance") || m.contains("Short")).collect();
    assert_eq!(bad, Vec::<String>::new());
}

/// Every other ball already has its via, and the only place left for a via of the pair is exactly
/// between four balls, off any grid.
fn full_grid() -> Board {
    let mut b = board();
    b.items.clear();
    for (i, j) in (0..8).flat_map(|i| (0..8).map(move |j| (i, j))) {
        let net = if j == 3 && (i == 3 || i == 4) { i as u32 - 3 } else { 2 };
        let at = p(10.013 + f64::from(i), 6.027 + f64::from(j));
        add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(0.5), mm(0.5)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
        if net == 2 {
            add(&mut b, net, Kind::Via(coppercraft_model::pcb::Via { at: at + p(0.5, 0.5), diameter: mm(0.4), hole: mm(0.2), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
        }
    }
    for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::Clearance)) {
        r.set("GAP", "0.1mm");
        r.set("GENERICCLEARANCE", "0.1mm");
    }
    // On the other layer tracks all round the free places.
    for d in [-0.352, 0.352] {
        for (from, to) in [((10.0, 9.527 + d), (18.0, 9.527 + d)), ((13.513 + d, 6.0), (13.513 + d, 13.0)), ((14.513 + d, 6.0), (14.513 + d, 13.0))] {
            add(&mut b, 2, Kind::Track { layer: Layer::Copper(1), a: p(from.0, from.1), b: p(to.0, to.1), width: mm(0.1) });
        }
    }
    b
}

#[test]
fn vias_find_the_one_free_place_between_four_balls() {
    // Straight away, and after a click the pair could only half reach: that click is taken back.
    for clicked in [false, true] {
        let b = full_grid();
        let mut r = InteractivePair::start(&b, &PairStart::At(p(13.013, 9.027)), None, SteerOptions { via: Some((mm(0.4), mm(0.2))), width: Some(mm(0.2)), ..Default::default() }).unwrap();
        r.move_to(p(14.0, 9.3));
        if clicked {
            assert!(r.fix());
            r.move_to(p(14.0, 9.3));
        }
        let vias = r.switch_to(Layer::Copper(1)).unwrap_or_else(|e| panic!("{e}, clicked {clicked}"));
        assert_eq!(vias.map(|v| v.at), [p(13.513, 9.527), p(14.513, 9.527)]);
    }
}

/// Coming in on another layer the balls are not on the layer the pair leaves, and the vias, which
/// may not lie under them, are so big that they fit nowhere but half way between four.
#[test]
fn vias_find_the_free_places_between_balls_on_the_layer_they_go_to() {
    let mut b = full_grid();
    b.items.retain(|i| !matches!(i.kind, Kind::Track { .. }));
    b.rules.push(coppercraft_model::rules::Rule::new(RuleKind::ViasUnderSmd, "ViasUnderSMD", 1));
    for (net, x) in [(0, 13.6), (1, 14.4)] {
        add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at: p(x, 2.0), angle: 0.0, layer: Layer::Copper(1), shape: PadShape::Rect, size: pt(mm(0.3), mm(0.6)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }
    let size = SteerOptions { via: Some((mm(0.7), mm(0.2))), width: Some(mm(0.1)), gap: Some(mm(0.1)), ..Default::default() };
    let mut r = InteractivePair::start(&b, &PairStart::At(p(13.6, 2.0)), None, size).unwrap();
    r.move_to(p(14.0, 9.3));
    let vias = r.switch_to(Layer::Copper(0)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(vias.map(|v| v.at), [p(13.513, 9.527), p(14.513, 9.527)]);
    assert!(r.move_to(p(13.013, 9.027)).reached && r.fix() && r.finished());
    let bad: Vec<String> = breaks(&applied(&b, &r.placed())).into_iter().filter(|m| m.contains("learance") || m.contains("Short")).collect();
    assert_eq!(bad, Vec::<String>::new());
}

/// The two nearest free places between the balls are closed in on the layer the vias go to: vias
/// there would be a dead end, so they go to the next two, which are open.
#[test]
fn vias_go_where_the_pair_can_leave_them_on_the_next_layer() {
    let mut b = full_grid();
    let open = [p(13.513, 10.527), p(14.513, 10.527)];
    b.items.retain(|i| !matches!(&i.kind, Kind::Via(v) if open.contains(&v.at)));
    for i in 0..b.items.len() {
        let mut it = (*b.items[i]).clone();
        if let Kind::Track { b: end, .. } = &mut it.kind {
            end.y = end.y.min(mm(9.9));
            b.items[i] = it.into();
        }
    }
    let size = SteerOptions { via: Some((mm(0.4), mm(0.2))), width: Some(mm(0.1)), gap: Some(mm(0.1)), ..Default::default() };
    let mut r = InteractivePair::start(&b, &PairStart::At(p(13.013, 9.027)), None, size).unwrap();
    r.move_to(p(14.0, 9.7));
    let vias = r.switch_to(Layer::Copper(1)).unwrap_or_else(|e| panic!("{e}"));
    let c = r.move_to(p(14.0, 16.0));
    assert!(c.reached, "stuck on vias at {:?}: {:?}", vias.map(|v| v.at), c.blocked);
}

/// The only free places are off the grid that is looked at first, and not half way between pads.
#[test]
fn vias_find_free_places_off_every_grid() {
    let mut b = board();
    for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::Clearance)) {
        r.set("GAP", "0.1mm");
        r.set("GENERICCLEARANCE", "0.1mm");
    }
    // On another layer copper everywhere but for two square holes 0.62 mm wide, 0.01 mm more than needed each way.
    let wall = |b: &mut Board, from: Point, to: Point, width: f64| {
        add(b, 2, Kind::Track { layer: Layer::Copper(1), a: from, b: to, width: mm(width) });
    };
    let y = 10.043;
    for side in [-1.0, 1.0] {
        wall(&mut b, p(17.0, y + side * 1.31), p(23.0, y + side * 1.31), 2.0);
    }
    for (from, to) in [(17.0, 19.243), (19.863, 20.143), (20.763, 23.0)] {
        for up in [-0.2, 0.0, 0.2] {
            wall(&mut b, p(from + 0.05, y + up), p(to - 0.05, y + up), 0.1);
        }
    }
    let size = SteerOptions { via: Some((mm(0.4), mm(0.2))), width: Some(mm(0.1)), gap: Some(mm(0.1)), ..Default::default() };
    let mut r = InteractivePair::start(&b, &PairStart::At(p(3.0, 10.4)), None, size).unwrap();
    r.move_to(p(20.0, 10.0));
    let vias = r.switch_to(Layer::Copper(1)).unwrap_or_else(|e| panic!("{e}"));
    let mut x = vias.map(|v| v.at.x);
    x.sort_unstable();
    assert!((x[0] - mm(19.553)).abs() <= 11_000 && (x[1] - mm(20.453)).abs() <= 11_000, "{x:?}");
}
