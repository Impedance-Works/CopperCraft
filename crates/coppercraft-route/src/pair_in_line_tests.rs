//! A pair that finishes on two pads in line with it, one behind the other, as in a connector's grid.

use super::*;
use crate::pair_shape::along;
use crate::pair_tests::{add, applied, board, breaks, p};
use coppercraft_model::pcb::{Kind, Pad, PadShape};
use coppercraft_model::rules::RuleKind;

const WIDTH: f64 = 0.115;
const PAD: f64 = 0.5;
const GRID: f64 = 1.27;

/// `(x, y)` mm from the nearer pad, with the pair coming from below, turned `turns` quarters.
fn at(turns: usize, x: f64, y: f64) -> Point {
    let (x, y) = (0..turns).fold((x, y), |(x, y), _| (-y, x));
    p(20.0 + x, 10.0 + y)
}

/// Through pads on a grid. The pair's tracks end `below` the nearer pad: that net's track `near` mm
/// beside the middle of the pads, the other's `far`.
fn grid(turns: usize, near_net: u32, (near, far): (f64, f64), below: f64) -> Board {
    let mut b = board();
    b.items.clear();
    for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::Clearance)) {
        r.set("GAP", "0.1mm");
        r.set("GENERICCLEARANCE", "0.1mm");
    }
    b.rules.retain(|r| !matches!(r.kind(), RuleKind::DiffPairsRouting));
    for (i, j) in (-2..=2).flat_map(|i| (0..3).map(move |j| (i, j))) {
        let net = match (i, j) {
            (0, 0) => near_net,
            (0, 1) => 1 - near_net,
            _ => 3,
        };
        add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at: at(turns, f64::from(i) * GRID, f64::from(j) * GRID), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: p(PAD, PAD), bottom: None, mid: None, expansion: Default::default(), hole: Some(coppercraft_model::pcb::Hole { diameter: mm(0.2), slot: None, plated: true }), net: Some(NetId(net)) }));
    }
    for (net, x) in [(near_net, near), (1 - near_net, far)] {
        add(&mut b, net, Kind::Track { layer: Layer::Copper(0), a: at(turns, x, -below - 1.0), b: at(turns, x, -below), width: mm(WIDTH) });
    }
    b
}

/// What a track laid in order does wrong on its way to the pad at `to`, and its length, mm.
fn hooks(c: &Proposal, to: Point) -> (Vec<String>, f64) {
    let mut list: Vec<Vec<Point>> = c.tracks.iter().map(|t| vec![t.a, t.b]).chain(c.arcs.iter().map(|a| a.arc.flatten(1000))).collect();
    // End to end from the pad back.
    let (mut way, mut end) = (vec![to], to);
    while let Some((i, _)) = list.iter().enumerate().map(|(i, l)| (i, l[0].distance(end).min(l[l.len() - 1].distance(end)))).min_by(|a, b| a.1.total_cmp(&b.1)) {
        let mut l = list.swap_remove(i);
        if l[0].distance(end) > l[l.len() - 1].distance(end) {
            l.reverse();
        }
        assert!(l[0].distance(end) < 2_000.0, "a gap in the track at {end:?}: {c:?}");
        end = l[l.len() - 1];
        way.extend(l);
    }
    // Every 0.02 mm: how far along, and where.
    let (mut dots, mut gone) = (vec![], 0.0);
    for w in way.windows(2) {
        let l = w[0].distance(w[1]);
        dots.extend((0..(l / 20_000.0) as usize).map(|k| (gone + k as f64 * 20_000.0, along(w[0], crate::pair_shape::unit(w[0], w[1]), k as f64 * 20_000.0))));
        gone += l;
    }
    let width = mm(WIDTH) as f64;
    let mut wrong = vec![];
    if let Some((a, b)) = dots.iter().enumerate().flat_map(|(i, a)| dots[i..].iter().map(move |b| (a, b))).find(|(a, b)| b.0 - a.0 > 3.0 * width && a.1.distance(b.1) < width) {
        wrong.push(format!("runs over itself at {:?} and {:?}", a.1, b.1));
    }
    let out = dots.iter().position(|d| d.1.distance(to) > mm(PAD) as f64 / 2.0).unwrap_or(dots.len());
    if dots[out..].iter().any(|d| d.1.distance(to) < mm(PAD) as f64 / 2.0 - 1_000.0) {
        wrong.push("passes its pad and comes back".into());
    }
    (wrong, gone / 1e6)
}

/// Every mode, corner, direction and net nearer, with the two tracks at each place beside the pads'
/// middle: `route` gives the pair, and what is wrong with it is told.
fn straight(route: impl Fn(usize, u32, (f64, f64), SteerOptions) -> (Board, PairProposal)) {
    let (mut bad, mut seen) = (vec![], 0);
    for mode in [Mode::Walkaround, Mode::Shove, Mode::HugPush, Mode::Stop, Mode::Ignore] {
        for (corner, turns, near_net) in [Corner::D45, Corner::Arc45].into_iter().flat_map(|c| (0..4).flat_map(move |t| [0, 1].map(move |n| (c, t, n)))) {
            for x in [(-0.24, 0.1), (-0.17, 0.17), (-0.1, 0.24), (0.24, -0.1), (0.1, -0.24), (0.1, 0.44), (-0.44, -0.1)] {
                let opts = SteerOptions { mode, corner, width: Some(mm(WIDTH)), gap: Some(mm(0.34 - WIDTH)), ..Default::default() };
                let (b, c) = route(turns, near_net, x, opts);
                seen += 1;
                let sides = if near_net == 0 { [&c.pos, &c.neg] } else { [&c.neg, &c.pos] };
                let [(n, nl), (f, fl)] = [hooks(sides[0], at(turns, 0.0, 0.0)), hooks(sides[1], at(turns, 0.0, GRID))];
                // The tracks are thinner than the starting rules ask for.
                let v: Vec<String> = if mode == Mode::Ignore { vec![] } else { breaks(&applied(&b, &c)).into_iter().filter(|m| !m.starts_with("Width")).collect() };
                // From 1.3 mm below: to one pad with a bend, and to the other around the first.
                // Ignoring what is in the way, the nearer may take a slightly longer bend.
                let most = if mode == Mode::Ignore { 1.6 } else { 1.5 };
                if !c.reached || !n.is_empty() || !f.is_empty() || !v.is_empty() || nl > most || fl > 3.15 {
                    bad.push(format!("{mode:?} {corner:?} turned {turns}, net {near_net} nearer, at {x:?}: reached {}, near {n:?} {nl:.2} mm, far {f:?} {fl:.2} mm, {v:?}", c.reached));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of {seen}: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}

fn start(b: &Board, at: Point, opts: SteerOptions) -> InteractivePair {
    InteractivePair::start(b, &PairStart::At(at), None, opts).expect("start")
}

/// What of `c` is above 1.3 mm below the nearer pad: the last bit before the pads.
fn last_bit(mut c: PairProposal, turns: usize) -> PairProposal {
    let edge = at(turns, 0.0, -1.3);
    let up = at(turns, 0.0, -0.3) - edge;
    let above = |q: Point| (q - edge).dot(up) as f64 / up.length();
    for side in [&mut c.pos, &mut c.neg] {
        side.tracks.retain(|t| above(t.a).max(above(t.b)) > 1_000.0);
        for t in &mut side.tracks {
            let (a, b) = (above(t.a), above(t.b));
            if a < 0.0 {
                t.a = along(t.a, crate::pair_shape::unit(t.a, t.b), -a * t.a.distance(t.b) / (b - a));
            }
        }
    }
    c
}

#[test]
fn a_pair_goes_straight_into_pads_in_line_with_it() {
    straight(|turns, net, x, opts| {
        let b = grid(turns, net, x, 1.3);
        let c = start(&b, at(turns, x.0, -1.3), opts).move_to(at(turns, 0.0, 0.0));
        (b, c)
    });
}

/// As when it was brought there with clicks, and the pointer is on either of the pads.
#[test]
fn a_pair_goes_straight_on_from_a_click_into_pads_in_line_with_it() {
    for (stop, y) in [(-1.3, 0.0), (-3.0, GRID), (-5.0, 0.0)] {
        straight(|turns, net, x, opts| {
            let b = grid(turns, net, x, 6.0);
            let mut r = start(&b, at(turns, x.0, -6.0), opts);
            let c = at(turns, (x.0 + x.1) / 2.0, stop);
            assert!(r.move_to(c).reached && r.fix());
            (b, last_bit(r.move_to(at(turns, 0.0, y)), turns))
        });
    }
}

/// And the same the other way: away from the pads, to where the pair would have come from.
#[test]
fn a_pair_leaves_pads_in_line_with_it_straight() {
    let mut bad = vec![];
    for (mode, turns, net, x) in [Mode::Walkaround, Mode::Shove, Mode::HugPush, Mode::Stop].into_iter().flat_map(|m| (0..4).flat_map(move |t| [0, 1].into_iter().flat_map(move |n| [-0.3, 0.0, 0.3].map(move |x| (m, t, n, x))))) {
        let b = grid(turns, net, (-0.17, 0.17), 6.0);
        let c = start(&b, at(turns, 0.0, 0.0), SteerOptions { mode, width: Some(mm(WIDTH)), gap: Some(mm(0.34 - WIDTH)), ..Default::default() }).move_to(at(turns, x, -3.0));
        let sides = if net == 0 { [&c.pos, &c.neg] } else { [&c.neg, &c.pos] };
        let [(n, nl), (f, fl)] = [hooks(sides[0], at(turns, 0.0, 0.0)), hooks(sides[1], at(turns, 0.0, GRID))];
        if !c.reached || !n.is_empty() || !f.is_empty() || nl > 3.4 || fl > 5.0 {
            bad.push(format!("{mode:?} turned {turns}, net {net} nearer, to {x}: reached {}, near {n:?} {nl:.2} mm, far {f:?} {fl:.2} mm", c.reached));
        }
    }
    assert!(bad.is_empty(), "{}: {bad:#?}", bad.len());
}
