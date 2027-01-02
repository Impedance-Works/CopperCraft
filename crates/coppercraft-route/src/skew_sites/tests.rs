use super::*;
use coppercraft_model::Id;
use coppercraft_model::pcb::{Item, Kind, Net, Via};

fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

fn board() -> Board {
    Board { nets: vec![Net { name: "D+".into() }, Net { name: "D-".into() }], ..Default::default() }
}

fn add_track(b: &mut Board, id: u64, net: u32, layer: Layer, a: Point, c: Point) {
    b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: Kind::Track { layer, a, b: c, width: mm(0.25) } }.into());
}

fn add_via(b: &mut Board, id: u64, net: u32, at: Point) {
    add_via_between(b, id, net, at, Layer::Copper(0), Layer::Copper(1));
}

fn add_via_between(b: &mut Board, id: u64, net: u32, at: Point, from: Layer, to: Layer) {
    b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: Kind::Via(Via { at, diameter: mm(0.6), hole: mm(0.3), from, to, mask: Default::default() }) }.into());
}

fn stack(b: &mut Board) {
    b.stack.layers = vec![
        pcb::StackLayer { layer: Some(Layer::Copper(0)), name: "L1".into(), kind: pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None },
        pcb::StackLayer { layer: None, name: "D1".into(), kind: pcb::StackKind::Dielectric, thickness: 200_000, material: String::new(), dielectric_constant: Some(4.2), ply: None, altium: None },
        pcb::StackLayer { layer: Some(Layer::Copper(1)), name: "L2".into(), kind: pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None },
    ];
}

fn stack_four(b: &mut Board) {
    let cu = |n| pcb::StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind: pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let d = |i, t| pcb::StackLayer { layer: None, name: format!("D{i}"), kind: pcb::StackKind::Dielectric, thickness: t, material: String::new(), dielectric_constant: Some(4.2), ply: None, altium: None };
    b.stack.layers = vec![cu(0), d(0, mm(0.2)), cu(1), d(1, mm(0.3)), cu(2), d(2, mm(0.4)), cu(3)];
}

fn bend_board_with_points() -> (Board, f64, Point, Point) {
    let mut b = board();
    let w = mm(0.25) as f64;
    let gap = mm(0.2) as f64;
    let d = (w + gap) / 2.0 + 2.0;
    let t = (22.5_f64).to_radians().tan();
    let s = d / 2.0_f64.sqrt();
    let (i1, i2) = (pt(mm(6.0) - (d * t).round() as Coord, mm(0.0) + d.round() as Coord), pt(mm(10.0) - s.round() as Coord, mm(4.0) + s.round() as Coord));
    let (o1, o2) = (pt(mm(6.0) + (d * t).round() as Coord, -(d.round() as Coord)), pt(mm(10.0) + s.round() as Coord, mm(4.0) - s.round() as Coord));
    let inner = [pt(0, d.round() as Coord), i1, i2];
    let outer = [pt(0, -(d.round() as Coord)), o1, o2];
    for (k, w) in inner.windows(2).enumerate() {
        add_track(&mut b, 1 + k as u64, 0, Layer::Copper(0), w[0], w[1]);
    }
    for (k, w) in outer.windows(2).enumerate() {
        add_track(&mut b, 11 + k as u64, 1, Layer::Copper(0), w[0], w[1]);
    }
    let expect = 2.0 * (w + gap) * t;
    (b, expect, i1, i2)
}

fn bend_board() -> (Board, f64) {
    let (b, expect, _, _) = bend_board_with_points();
    (b, expect)
}

#[test]
fn a_45_degree_bend_charges_the_inner_track() {
    let (b, expect) = bend_board();
    let sites = skew_sites(&b, NetId(0), NetId(1)).unwrap();
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(sites[0].shorter, NetId(0));
    assert!((sites[0].amount as f64 - expect).abs() < 100.0, "{} vs {expect}", sites[0].amount);
    assert_eq!(sites[0].layer, Layer::Copper(0));
}

#[test]
fn reversing_the_nets_keeps_the_same_site() {
    let (b, _) = bend_board();
    let a = skew_sites(&b, NetId(0), NetId(1)).unwrap();
    let c = skew_sites(&b, NetId(1), NetId(0)).unwrap();
    assert_eq!(a, c);
    let mut rev = b.clone();
    for it in rev.items.iter_mut() {
        if let Kind::Track { a, b, .. } = &mut it.kind {
            std::mem::swap(a, b);
        }
    }
    rev.items.reverse();
    assert_eq!(skew_sites(&rev, NetId(0), NetId(1)).unwrap(), a);
}

#[test]
fn opposite_adjacent_bends_cancel() {
    let mut b = board();
    let w = mm(0.25) as f64;
    let gap = mm(0.2) as f64;
    let d = (w + gap) / 2.0 + 2.0;
    let t = (22.5_f64).to_radians().tan();
    let dt = (d * t).round() as Coord;
    let dr = d.round() as Coord;
    let left = [pt(0, dr), pt(mm(4.0) - dt, dr), pt(mm(6.0) - dt, mm(2.0) + dr), pt(mm(10.0), mm(2.0) + dr)];
    let right = [pt(0, -dr), pt(mm(4.0) + dt, -dr), pt(mm(6.0) + dt, mm(2.0) - dr), pt(mm(10.0), mm(2.0) - dr)];
    for (k, w) in left.windows(2).enumerate() {
        add_track(&mut b, 1 + k as u64, 0, Layer::Copper(0), w[0], w[1]);
    }
    for (k, w) in right.windows(2).enumerate() {
        add_track(&mut b, 11 + k as u64, 1, Layer::Copper(0), w[0], w[1]);
    }
    let sites = skew_sites(&b, NetId(0), NetId(1)).unwrap();
    assert!(sites.is_empty(), "{sites:?}");
}

fn bend_site(at: Point, layer: Layer, progress: (f64, f64), sign: i8) -> RawSite {
    RawSite {
        at,
        layer,
        shorter: if sign > 0 { NetId(0) } else { NetId(1) },
        amount: mm(0.5) as f64,
        progress,
        sign,
        kind: FeatureKind::Bend,
        downstream: None,
    }
}

#[test]
fn a_folded_path_returning_to_the_same_xy_far_apart_does_not_cancel() {
    let at = p(5.0, 0.0);
    let first = bend_site(at, Layer::Copper(0), (mm(10.0) as f64, mm(10.0) as f64), 1);
    let second = bend_site(at, Layer::Copper(0), (mm(60.0) as f64, mm(60.0) as f64), -1);
    assert!(!nearby(&first, &second));
    assert_eq!(merge_and_cancel(vec![first, second]).len(), 2);
}

#[test]
fn opposite_bends_within_25mm_on_both_tracks_cancel() {
    let at = p(5.0, 0.0);
    let first = bend_site(at, Layer::Copper(0), (mm(10.0) as f64, mm(12.0) as f64), 1);
    let second = bend_site(at, Layer::Copper(0), (mm(30.0) as f64, mm(35.0) as f64), -1);
    assert!(nearby(&first, &second));
    assert!(merge_and_cancel(vec![first, second]).is_empty());
}

#[test]
fn opposite_bends_after_a_layer_switch_do_not_cancel() {
    let at = p(5.0, 0.0);
    let first = bend_site(at, Layer::Copper(0), (mm(10.0) as f64, mm(10.0) as f64), 1);
    let second = bend_site(at, Layer::Copper(1), (mm(11.0) as f64, mm(11.0) as f64), -1);
    assert!(!nearby(&first, &second));
    assert_eq!(merge_and_cancel(vec![first, second]).len(), 2);
}

#[test]
fn a_matched_via_pair_has_no_site() {
    let mut b = board();
    stack(&mut b);
    let top = Layer::Copper(0);
    let bottom = Layer::Copper(1);
    add_track(&mut b, 1, 0, top, p(0.0, 0.0), p(5.0, 0.0));
    add_via(&mut b, 2, 0, p(5.0, 0.0));
    add_track(&mut b, 3, 0, bottom, p(5.0, 0.0), p(10.0, 0.0));
    add_track(&mut b, 11, 1, top, p(0.0, 0.5), p(5.0, 0.5));
    add_via(&mut b, 12, 1, p(5.0, 0.5));
    add_track(&mut b, 13, 1, bottom, p(5.0, 0.5), p(10.0, 0.5));
    let sites = skew_sites(&b, NetId(0), NetId(1)).unwrap();
    assert!(sites.is_empty(), "{sites:?}");
}

#[test]
fn a_through_via_to_bottom_is_one_site_with_all_its_length() {
    let mut b = board();
    stack_four(&mut b);
    let (top, bottom) = (Layer::Copper(0), Layer::Copper(3));
    add_track(&mut b, 1, 0, top, p(0.0, 0.0), p(5.0, 0.0));
    add_via_between(&mut b, 2, 0, p(5.0, 0.0), top, bottom);
    add_track(&mut b, 3, 0, bottom, p(5.0, 0.0), p(10.0, 0.0));
    add_track(&mut b, 11, 1, top, p(0.0, 0.5), p(10.0, 0.5));
    let sites = skew_sites(&b, NetId(0), NetId(1)).unwrap();
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(sites[0].at, p(5.0, 0.0));
    assert_eq!(sites[0].layer, top);
    assert_eq!(sites[0].shorter, NetId(1));
    assert!((sites[0].amount as f64 - 1_005_000.0).abs() <= 2_000.0, "{}", sites[0].amount);
}

#[test]
fn a_single_extra_via_reports_its_via_site() {
    let mut b = board();
    stack(&mut b);
    let top = Layer::Copper(0);
    let bottom = Layer::Copper(1);
    add_track(&mut b, 1, 0, top, p(0.0, 0.0), p(5.0, 0.0));
    add_via(&mut b, 2, 0, p(5.0, 0.0));
    add_track(&mut b, 3, 0, bottom, p(5.0, 0.0), p(6.0, 0.0));
    add_via(&mut b, 4, 0, p(6.0, 0.0));
    add_track(&mut b, 5, 0, top, p(6.0, 0.0), p(10.0, 0.0));
    add_track(&mut b, 11, 1, top, p(0.0, 0.5), p(10.0, 0.5));
    let sites = skew_sites(&b, NetId(0), NetId(1)).unwrap();
    assert!(!sites.is_empty(), "{sites:?}");
    assert!(sites.iter().all(|s| s.shorter == NetId(1)), "{sites:?}");
    let total: Coord = sites.iter().map(|s| s.amount).sum();
    assert!((total - 470_000).abs() <= 2_000, "{total}");
}

#[test]
fn downstream_track_is_the_straight_after_the_bend_and_survives_reordered_input() {
    let (b, _, i1, i2) = bend_board_with_points();
    let base = skew_sites(&b, NetId(0), NetId(1)).unwrap();
    assert_eq!(base.len(), 1, "{base:?}");
    assert_eq!(base[0].downstream, Some((Id(2), i1, i2)));
    let mut rev = b.clone();
    for it in rev.items.iter_mut() {
        if let Kind::Track { a, b, .. } = &mut it.kind {
            std::mem::swap(a, b);
        }
    }
    rev.items.reverse();
    rev.items.rotate_left(1);
    assert_eq!(skew_sites(&rev, NetId(0), NetId(1)).unwrap(), base);
    assert_eq!(skew_sites(&b, NetId(1), NetId(0)).unwrap(), base);
    let mut variants = vec![b.clone(), rev];
    for net in [0u32, 1] {
        let mut one = b.clone();
        for it in one.items.iter_mut() {
            if it.net == Some(NetId(net)) {
                if let Kind::Track { a, b, .. } = &mut it.kind {
                    std::mem::swap(a, b);
                }
            }
        }
        variants.push(one);
    }
    let mut flipped = b.clone();
    for it in flipped.items.iter_mut() {
        if let Kind::Track { a, b, .. } = &mut it.kind {
            std::mem::swap(a, b);
        }
    }
    for k in 0..b.items.len() {
        let mut v = flipped.clone();
        v.items.rotate_left(k);
        variants.push(v.clone());
        v.items.reverse();
        variants.push(v);
    }
    for v in &variants {
        assert_eq!(skew_sites(v, NetId(0), NetId(1)).unwrap(), base);
        assert_eq!(skew_sites(v, NetId(1), NetId(0)).unwrap(), base);
    }
}

#[test]
fn downstream_straight_stops_at_a_via_and_stays_on_its_layer() {
    let top = Layer::Copper(0);
    let bottom = Layer::Copper(1);
    let (from, via_at, to) = (p(0.0, 0.0), p(5.0, 0.0), p(10.0, 0.0));
    let steps = vec![
        Step { kind: StepKind::Line, from, to: via_at, len: from.distance(via_at), layer: top, layer_pos: Some(0), width: mm(0.25), id: Some(Id(1)), from_layer_pos: None, to_layer_pos: None },
        Step { kind: StepKind::Via, from: via_at, to: via_at, len: mm(0.2) as f64, layer: top, layer_pos: None, width: 0, id: None, from_layer_pos: Some(0), to_layer_pos: Some(1) },
        Step { kind: StepKind::Line, from: via_at, to, len: via_at.distance(to), layer: bottom, layer_pos: Some(1), width: mm(0.25), id: Some(Id(3)), from_layer_pos: None, to_layer_pos: None },
    ];
    let mut cum = vec![0.0];
    let mut total = 0.0;
    for s in &steps {
        total += s.len;
        cum.push(total);
    }
    let chain = Chain { nodes: vec![], steps, cum, total };
    assert_eq!(downstream_straight(&chain, 0.0, top), Some((Id(1), from, via_at)));
    assert_eq!(downstream_straight(&chain, chain.cum[1], top), None);
    assert_eq!(downstream_straight(&chain, chain.cum[1], bottom), None);
}

#[test]
fn same_sign_bends_at_the_same_xy_far_apart_do_not_merge() {
    let at = p(5.0, 0.0);
    let first = bend_site(at, Layer::Copper(0), (mm(10.0) as f64, mm(10.0) as f64), 1);
    let second = bend_site(at, Layer::Copper(0), (mm(60.0) as f64, mm(60.0) as f64), 1);
    assert!(!nearby(&first, &second));
    let kept = merge_and_cancel(vec![first, second]);
    assert_eq!(kept.len(), 2);
}

#[test]
fn same_sign_bends_at_the_same_xy_on_different_layers_do_not_merge() {
    let at = p(5.0, 0.0);
    let first = bend_site(at, Layer::Copper(0), (mm(10.0) as f64, mm(10.0) as f64), 1);
    let second = bend_site(at, Layer::Copper(1), (mm(11.0) as f64, mm(11.0) as f64), 1);
    assert!(!nearby(&first, &second));
    let kept = merge_and_cancel(vec![first, second]);
    assert_eq!(kept.len(), 2);
}

#[test]
fn same_sign_bends_near_each_other_merge() {
    let at = p(5.0, 0.0);
    let first = bend_site(at, Layer::Copper(0), (mm(10.0) as f64, mm(12.0) as f64), 1);
    let second = bend_site(at, Layer::Copper(0), (mm(11.0) as f64, mm(13.0) as f64), 1);
    assert!(nearby(&first, &second));
    let kept = merge_and_cancel(vec![first, second]);
    assert_eq!(kept.len(), 1);
    assert!((kept[0].amount - mm(1.0) as f64).abs() < 1.0);
}
