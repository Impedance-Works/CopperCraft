//! The two tracks of a pair keep the gap its rule asks for, also where that is more than the
//! clearance between two nets: out of the pads, into the last ones, and when something pushes them.

use super::*;
use crate::pair_tests::{add, applied, board, breaks, p};
use coppercraft_model::pcb::{Kind, Net, Pad, PadShape};
use coppercraft_model::rules::RuleKind;

const MODES: [Mode; 3] = [Mode::HugPush, Mode::Walkaround, Mode::Shove];

fn round(b: &mut Board, net: u32, at: Point) {
    add(b, net, Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: p(0.4064, 0.4064), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
}

/// 0.15 mm between any two nets, and 0.254 mm between the two of a pair.
fn bare() -> Board {
    let mut b = board();
    b.items.clear();
    b.nets.extend(["E_P", "E_N"].map(|n| Net { name: n.into() }));
    for r in b.rules.iter_mut() {
        match r.kind() {
            RuleKind::Clearance => ["GAP", "GENERICCLEARANCE"].into_iter().for_each(|k| r.set(k, "0.15mm")),
            RuleKind::DiffPairsRouting => {
                ["MINLIMIT", "MAXLIMIT", "MOSTFREQGAP"].into_iter().for_each(|k| r.set(k, "0.254mm"));
                ["MINWIDTH", "PREFWIDTH", "MAXWIDTH"].into_iter().for_each(|k| r.set(&format!("TOPLAYER_{k}"), "0.254mm"));
            }
            _ => {}
        }
    }
    b
}

/// Four by five pads at 1 mm, the pair's two one above the other (or `level`, side by side) in the
/// middle of them, and its other two pads far off to the right.
fn grid(level: bool) -> (Board, [Point; 2], [Point; 2]) {
    let mut b = bare();
    let ends = if level { [p(5.0, 10.0), p(6.0, 10.0)] } else { [p(6.0, 11.0), p(6.0, 10.0)] };
    for i in 0..20 {
        let at = p(4.0 + f64::from(i % 4), 8.0 + f64::from(i / 4));
        round(&mut b, ends.iter().position(|e| *e == at).map_or(2, |n| n as u32), at);
    }
    let far = [p(30.0, 11.0), p(30.0, 10.0)];
    (0..2).for_each(|i| round(&mut b, i as u32, far[i]));
    (b, ends, far)
}

fn gaps(b: &Board) -> Vec<String> {
    breaks(b).into_iter().filter(|m| m.contains("the gap must be")).collect()
}

#[test]
fn a_pair_leaves_its_pads_no_nearer_than_its_own_gap() {
    let (mut bad, mut reached, mut all) = (vec![], 0, 0);
    for level in [false, true] {
        let (b, ends, _) = grid(level);
        for mode in MODES {
            for k in 0..72 {
                let a = f64::from(k % 24) * std::f64::consts::TAU / 24.0;
                let ring = [2.0, 4.5, 7.0][k as usize / 24];
                let to = p(6.0 + ring * a.cos(), 10.5 + ring * a.sin());
                let mut r = InteractivePair::start(&b, &PairStart::At(ends[0]), None, SteerOptions { mode, ..Default::default() }).unwrap();
                let c = r.move_to(to);
                all += 1;
                reached += usize::from(c.reached);
                bad.extend(breaks(&applied(&b, &c)).into_iter().map(|m| format!("{mode:?} {to:?}: {m}")));
            }
        }
    }
    println!("reached {reached} of {all}");
    assert!(reached > all / 3, "reached {reached} of {all}");
    assert!(bad.is_empty(), "{}: {bad:#?}", bad.len());
}

#[test]
fn a_pair_comes_to_its_last_pads_no_nearer_than_its_own_gap() {
    let (mut bad, mut landed, mut all) = (vec![], 0, 0);
    for level in [false, true] {
        let (b, ends, far) = grid(level);
        for mode in MODES {
            for (x, y) in [(20.0, 10.5), (16.0, 14.0), (16.0, 7.0), (11.0, 13.0), (11.0, 8.5), (9.5, 10.5)] {
                let mut r = InteractivePair::start(&b, &PairStart::At(far[0]), None, SteerOptions { mode, ..Default::default() }).unwrap();
                r.move_to(p(x, y));
                r.fix();
                let c = r.move_to(ends[0]);
                all += 1;
                landed += usize::from(c.reached && r.landing());
                r.fix();
                bad.extend(breaks(&applied(&b, &r.commit())).into_iter().map(|m| format!("{mode:?} by {x}, {y}: {m}")));
            }
        }
    }
    println!("landed {landed} of {all}");
    assert!(landed > all / 3, "landed {landed} of {all}");
    assert!(bad.is_empty(), "{}: {bad:#?}", bad.len());
}

#[test]
fn a_track_makes_room_for_the_other_instead_of_going_a_long_way_round() {
    let (b, ends, _) = grid(false);
    // Past the next pad, both tracks beside it: the nearer has no room to give there, the further has.
    let pad = p(ends[0].x as f64 / 1e6 + 1.0, ends[0].y.max(ends[1].y) as f64 / 1e6 + 1.0);
    let mut r = InteractivePair::start(&b, &PairStart::At(ends[0]), None, SteerOptions::default()).unwrap();
    let c = r.aim(p(pad.x as f64 / 1e6 + 3.16, pad.y as f64 / 1e6 + 0.588));
    assert!(c.reached);
    assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new());
    let over = [&c.pos.tracks, &c.neg.tracks].into_iter().flatten().any(|t| [t.a, t.b].iter().any(|q| q.x < pad.x && q.y > pad.y));
    assert!(!over, "between the pad and the next: {:?} {:?}", c.pos.tracks, c.neg.tracks);
}

#[test]
fn a_way_too_near_beside_the_other_track_still_shows_how_far_to_move_over() {
    // Between two laid pairs the one way through is 0.006 mm beside a way that is too near.
    let mut b = bare();
    let ends = [p(9.62, 10.86), p(9.62, 9.86)];
    for (i, j) in (0..3).flat_map(|i| (0..5).map(move |j| (i, j))) {
        let at = p(7.62 + f64::from(i), 7.86 + f64::from(j));
        round(&mut b, ends.iter().position(|e| *e == at).map_or(2, |n| n as u32), at);
    }
    let lower = [(8.62, 8.86), (9.14, 9.38), (9.819, 9.38), (10.1, 9.661), (10.1, 10.059), (10.744, 10.702), (12.78, 10.702)];
    let upper = [(8.62, 11.86), (8.62, 12.001), (13.034, 16.415), (13.034, 17.56)];
    for w in lower.windows(2).chain(upper.windows(2)) {
        add(&mut b, 2, Kind::Track { layer: Layer::Copper(0), a: p(w[0].0, w[0].1), b: p(w[1].0, w[1].1), width: mm(0.254) });
    }
    let mut r = InteractivePair::start(&b, &PairStart::At(ends[0]), None, SteerOptions { mode: Mode::Walkaround, ..Default::default() }).unwrap();
    let c = r.aim(p(12.78, 14.004));
    assert!(c.reached, "stopped at {:?}", c.end);
    assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new());
}

/// The pair laid across the board, to be pushed.
fn laid() -> Board {
    let mut b = bare();
    for (n, y) in [(0, 10.254), (1, 9.746)] {
        add(&mut b, n, Kind::Track { layer: Layer::Copper(0), a: p(3.0, y), b: p(37.0, y), width: mm(0.254) });
    }
    assert_eq!(gaps(&b), Vec::<String>::new());
    b
}

#[test]
fn a_pair_that_is_pushed_keeps_its_own_gap() {
    let mut bad = vec![];
    let (mut moved, mut all) = (0, 0);
    for mode in [Mode::HugPush, Mode::Shove] {
        for y in [10.9, 10.6, 10.4, 10.1, 9.9, 9.4] {
            // Another pair.
            let mut b = laid();
            round(&mut b, 4, p(8.0, 13.0));
            round(&mut b, 5, p(8.0, 12.0));
            let mut r = InteractivePair::start(&b, &PairStart::At(p(8.0, 13.0)), None, SteerOptions { mode, ..Default::default() }).unwrap();
            for to in [p(14.0, y + 0.3), p(24.0, y + 0.3)] {
                r.move_to(to);
                r.fix();
            }
            let c = r.commit();
            all += 1;
            let done = applied(&b, &c);
            let pushed = done.items[..b.items.len().min(done.items.len())] != b.items[..];
            moved += usize::from(pushed);
            bad.extend(breaks(&done).into_iter().map(|m| format!("pair {mode:?} {y}: {m}")));
            // A track.
            let mut b = laid();
            round(&mut b, 2, p(8.0, 13.0));
            let mut r = InteractiveRoute::start(&b, Start::Point(p(8.0, 13.0)), None, Options { mode, ..Default::default() }).unwrap();
            for to in [p(14.0, y), p(24.0, y)] {
                r.move_to(to);
                r.fix();
            }
            let c = r.commit();
            let mut done = b.clone();
            c.apply(&mut done, &mut (90_000..).map(Id));
            bad.extend(breaks(&done).into_iter().map(|m| format!("track {mode:?} {y}: {m}")));
        }
    }
    println!("moved {moved} of {all}");
    assert!(bad.is_empty(), "{}: {bad:#?}", bad.len());
    assert!(moved > 3, "moved {moved} of {all}");
}

#[test]
fn a_pair_nearer_than_its_rule_already_is_pushed_if_it_comes_no_nearer() {
    let mut b = bare();
    for (n, y) in [(0, 10.43), (1, 10.0)] {
        add(&mut b, n, Kind::Track { layer: Layer::Copper(0), a: p(3.0, y), b: p(37.0, y), width: mm(0.254) });
    }
    // Above it there is room to move over as it is, but not to come as far apart as the rule asks.
    let wall = Pad { name: "1".into(), at: p(20.0, 11.17), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(36.0, 0.4), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(2)) };
    add(&mut b, 2, Kind::Pad(wall));
    round(&mut b, 4, p(8.0, 7.0));
    let before = gaps(&b);
    assert!(before.len() == 1 && before[0].contains("0.176 mm apart"), "{before:?}");
    let mut r = InteractiveRoute::start(&b, Start::Point(p(8.0, 7.0)), None, Options { mode: Mode::Shove, ..Default::default() }).unwrap();
    assert!(r.move_to(p(14.0, 9.796)).reached);
    r.fix();
    let c = r.commit();
    assert_eq!(c.moved.len(), 2);
    let mut done = b.clone();
    c.apply(&mut done, &mut (90_000..).map(Id));
    assert_eq!(breaks(&done).len(), breaks(&b).len(), "{:?}", breaks(&done));
    assert!(gaps(&done).iter().all(|m| ["0.175", "0.176"].iter().any(|g| m.contains(g))), "{:?}", gaps(&done));
}

#[test]
fn a_wide_pair_track_pushed_too_near_is_seen() {
    let mut b = bare();
    for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::DiffPairsRouting)) {
        ["MINLIMIT", "MAXLIMIT", "MOSTFREQGAP"].into_iter().for_each(|k| r.set(k, "0.1mm"));
    }
    let moved = add(&mut b, 1, Kind::Track { layer: Layer::Copper(0), a: p(3.0, 10.5), b: p(37.0, 10.5), width: mm(0.3) });
    add(&mut b, 0, Kind::Track { layer: Layer::Copper(0), a: p(3.0, 10.0), b: p(37.0, 10.0), width: mm(0.3) });
    round(&mut b, 2, p(5.0, 8.0));
    let r = InteractiveRoute::start(&b, Start::Point(p(5.0, 8.0)), None, Options { mode: Mode::Shove, ..Default::default() }).expect("start");
    let mut done = crate::Pushed::default();
    let id = b.items[moved].id;
    done.add(vec![moved], crate::Moved::Line { ids: vec![id], layer: Layer::Copper(0), width: mm(0.3), path: vec![p(3.0, 10.395), p(37.0, 10.395)] });
    assert_eq!(r.squeezed(&done, 0), Some(moved));
}

#[test]
fn a_pair_pushed_again_and_again_comes_no_nearer_each_time() {
    let mut bad = vec![];
    let gap = |b: &Board| {
        let [pos, neg] = [0, 1].map(|n| pair_gap::of_items(b.items.iter().map(|i| &**i), NetId(n), Layer::Copper(0)));
        pair_gap::smallest(&pos, &neg).unwrap()
    };
    // Less than what the rule check lets pass, and more.
    let steps = [0.0009, 0.0503];
    for (mode, slant, step) in [Mode::HugPush, Mode::Shove].into_iter().flat_map(|m| [false, true].into_iter().flat_map(move |s| steps.map(|by| (m, s, by)))) {
        let what = format!("{mode:?}, slanted {slant}, {step} mm each");
        // `along` the pair and `up` from it, level or at 45 degrees.
        let at = |along: f64, up: f64| if slant { p(6.0 + (along - up) * 0.5f64.sqrt(), 3.0 + (along + up) * 0.5f64.sqrt()) } else { p(4.0 + along, 10.0 + up) };
        let mut b = bare();
        for (n, up) in [(0, 0.43), (1, 0.0)] {
            add(&mut b, n, Kind::Track { layer: Layer::Copper(0), a: at(0.0, up), b: at(18.0, up), width: mm(0.254) });
        }
        round(&mut b, 4, at(5.0, -3.0));
        let (first, mut now, mut pushes) = (gap(&b), 0.0, 0);
        for k in 0..24_u32 {
            let mut r = InteractiveRoute::start(&b, Start::Point(at(5.0, -3.0)), None, Options { mode, ..Default::default() }).unwrap();
            for along in [8.0, 13.0] {
                r.move_to(at(along, -0.40 + step * f64::from(k)));
                r.fix();
            }
            let c = r.commit();
            pushes += usize::from(!c.moved.is_empty());
            c.apply(&mut b, &mut (90_000 + 1_000 * u64::from(k)..).map(Id));
            // What pushed it is taken up again.
            b.items.retain(|i| i.net != Some(NetId(4)) || matches!(i.kind, Kind::Pad(_)));
            now = gap(&b);
        }
        println!("{what}: pushed {pushes} times, {first:.1} to {now:.1}");
        bad.extend((first - now > 1_000.0 || pushes < 20).then(|| format!("{what}: pushed {pushes} times, {first:.1} to {now:.1}")));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
