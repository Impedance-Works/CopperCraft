//! How a steered pair looks where it leaves its pads and where it comes to the last ones: in 45
//! degree steps, with no sharp corner and no way back over itself, and never away from the pointer.

use super::*;
use crate::pair_tests::{add, applied, board, breaks, p, track};
use coppercraft_model::pcb::{Kind, Pad, PadShape};
use coppercraft_model::rules::RuleKind;

fn round(b: &mut Board, net: u32, at: Point, size: f64) {
    add(b, net, Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: p(size, size), bottom: None, mid: None, expansion: Default::default(), hole: Some(coppercraft_model::pcb::Hole { diameter: mm(0.2), slot: None, plated: true }), net: Some(NetId(net)) }));
}

/// A board with no pads and 0.1 mm clearance between everything.
fn bare() -> Board {
    let mut b = board();
    b.items.clear();
    b.rules.retain(|r| !matches!(r.kind(), RuleKind::DiffPairsRouting));
    for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::Clearance)) {
        r.set("GAP", "0.1mm");
        r.set("GENERICCLEARANCE", "0.1mm");
    }
    b
}

fn opts(mode: Mode) -> SteerOptions {
    SteerOptions { mode, width: Some(mm(0.15)), gap: Some(mm(0.12)), ..Default::default() }
}

/// What is wrong with the look of the two tracks. A piece at an angle of its own is allowed only
/// straight out of a pad, or into one, and no longer than `short`.
fn ugly(c: &PairProposal, landed: bool, short: f64) -> Vec<String> {
    let mut out = vec![];
    for (net, t) in [("P", &c.pos.tracks), ("N", &c.neg.tracks)] {
        for (i, s) in t.iter().enumerate() {
            let v = s.b - s.a;
            let (long, least) = (v.x.abs().max(v.y.abs()), v.x.abs().min(v.y.abs()));
            let off = least.min(long - least);
            let ends = i == 0 || landed && i + 1 == t.len();
            if off > 2_000 && !(ends && v.length() <= short) {
                out.push(format!("{net} off its 45s: {:?} to {:?}", s.a, s.b));
            }
        }
        for w in t.windows(2).filter(|w| w[0].b == w[1].a) {
            let (v, u) = (w[0].b - w[0].a, w[1].b - w[1].a);
            if (v.dot(u) as f64) < -0.02 * v.length() * u.length() {
                out.push(format!("{net} sharp at {:?}", w[1].a));
            }
        }
        for (i, a) in t.iter().enumerate() {
            for z in t.iter().skip(i + 2) {
                let d = [crate::shove::closest(a.a, z.a, z.b).distance(a.a), crate::shove::closest(a.b, z.a, z.b).distance(a.b), crate::shove::closest(z.a, a.a, a.b).distance(z.a), crate::shove::closest(z.b, a.a, a.b).distance(z.b)];
                let back = { let (v, u) = (a.b - a.a, z.b - z.a); (v.dot(u) as f64) < -0.7 * v.length() * u.length() };
                if back && d.into_iter().fold(f64::MAX, f64::min) < a.width as f64 {
                    out.push(format!("{net} back over itself at {:?}", z.a));
                }
            }
        }
    }
    out
}

/// Two round pads one above the other but not quite in line, a track close by on the left, and the
/// pointer on that track.
fn nearly_in_line() -> Board {
    let mut b = bare();
    round(&mut b, 1, p(15.0, 10.0), 0.47);
    round(&mut b, 0, p(15.1, 8.72), 0.47);
    track(&mut b, 2, p(14.43, 2.0), p(14.43, 18.0));
    b
}

#[test]
fn two_pads_not_quite_in_line_start_with_clean_corners() {
    let b = nearly_in_line();
    let mut bad = vec![];
    for mode in [Mode::Walkaround, Mode::HugPush, Mode::Shove, Mode::Stop] {
        for to in [p(14.43, 9.36), p(16.2, 10.7), p(16.2, 8.0), p(15.6, 12.0), p(18.0, 9.36)] {
            let mut r = InteractivePair::start(&b, &PairStart::At(p(15.0, 10.0)), Some(Layer::Copper(0)), opts(mode)).unwrap();
            let c = r.move_to(to);
            bad.extend(ugly(&c, r.landing(), mm(0.2) as f64).into_iter().map(|u| format!("{mode:?} to {to:?}: {u}")));
            assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new(), "{mode:?} {to:?}");
        }
    }
    assert!(bad.is_empty(), "{}: {bad:#?}", bad.len());
}

/// How far the two tracks run back on themselves, and the small steps to one side in them.
fn wasted(c: &PairProposal) -> (f64, usize) {
    let line = |t: &[Seg]| t.iter().map(|s| s.a).chain(t.last().map(|s| s.b)).collect::<Vec<_>>();
    let both = [line(&c.pos.tracks), line(&c.neg.tracks)];
    let steps = both.iter().filter(|p| crate::pair_shape::step(p, c.pos.tracks.first().map_or(0, |t| t.width)).is_some()).count();
    (both.iter().map(|p| crate::pair_shape::detour(p)).fold(0.0, f64::max), steps)
}

/// Two vias neither level nor at 45 degrees to each other, all open around them, and the pointer on
/// rings around both.
#[test]
fn a_start_in_the_open_goes_straight_for_the_pointer() {
    let (mut bad, mut seen) = (vec![], 0);
    for ends in [[p(16.41, 10.26), p(15.0, 10.0)], [p(15.0, 10.0), p(16.41, 10.26)], [p(15.1, 8.72), p(15.0, 10.0)], [p(15.0, 11.2), p(15.6, 10.1)]] {
        let mut b = bare();
        ends.iter().enumerate().for_each(|(i, e)| round(&mut b, i as u32, *e, 0.4));
        for ring in [0.9, 1.5, 2.5, 4.0] {
            for k in 0..48 {
                let a = f64::from(k) * std::f64::consts::TAU / 48.0;
                let at = crate::pair_ends::mid(ends) + p(ring * a.cos(), ring * a.sin());
                let opts = SteerOptions { width: Some(mm(0.089)), gap: Some(mm(0.179)), ..Default::default() };
                let mut r = InteractivePair::start(&b, &PairStart::At(ends[0]), Some(Layer::Copper(0)), opts).unwrap();
                let c = r.move_to(at);
                let (back, steps) = wasted(&c);
                seen += 1;
                // In line with the two, the further track has to come round the nearer via.
                let axis = ends[1] - ends[0];
                let along = (axis.dot(at - crate::pair_ends::mid(ends)) as f64).abs() / axis.length() / (ring * 1e6);
                // Nearer than the two are to each other, there is no room to come together in front of it.
                let most = if along > 0.7 { 1.3e6 } else if ring * 1e6 < axis.length() { 0.65e6 } else { 0.1e6 };
                // The further track passes the nearer via a little beside the line to the pointer.
                let steps = if along > 0.99 { 0 } else { steps };
                let list = ugly(&c, false, 0.2e6);
                if !list.is_empty() || steps > 0 || back > most || c.pos.tracks.is_empty() {
                    bad.push(format!("{ends:?} {ring} {}: back {back:.0} along {along:.2} steps {steps} reached {} {list:?} {:?}", k as f64 * 7.5, c.reached, [&c.pos.tracks, &c.neg.tracks].map(|t| t.iter().map(|s| s.a).chain(t.last().map(|s| s.b)).map(|q| (q.x / 1000, q.y / 1000)).collect::<Vec<_>>())));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of {seen}: {bad:#?}", bad.len());
}

/// Two pads one behind the other in line with the pair: the further track passes the nearer pad, and
/// where it joins the pair there is no step narrower than the track.
#[test]
fn a_finish_on_pads_in_line_has_no_small_step() {
    let mut bad = vec![];
    for size in [0.5, 0.508, 0.52, 0.6] {
        let mut b = bare();
        for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::Clearance)) {
            r.set("GAP", "0.254mm");
            r.set("GENERICCLEARANCE", "0.254mm");
        }
        for (net, x) in [(0, 20.0), (1, 21.016)] {
            round(&mut b, net, p(x, 12.0), size);
        }
        for (net, y) in [(0, 6.0), (1, 7.016)] {
            round(&mut b, net, p(8.0, y), size);
        }
        for via in [p(14.0, 7.5), p(15.0, 9.0), p(13.0, 5.0)] {
            let opts = SteerOptions { width: Some(mm(0.254)), gap: Some(mm(0.254)), ..Default::default() };
            let mut r = InteractivePair::start(&b, &PairStart::At(p(8.0, 6.0)), Some(Layer::Copper(0)), opts).unwrap();
            r.aim(via);
            r.fix();
            let c = r.aim(p(20.0, 12.0));
            let list = ugly(&c, true, 0.51e6);
            if !r.landing() || wasted(&c).1 > 0 || !list.is_empty() {
                bad.push(format!("{size} {via:?} lands {} {list:?} {:?}", r.landing(), [&c.pos.tracks, &c.neg.tracks].map(|t| t.iter().map(|s| s.a).chain(t.last().map(|s| s.b)).map(|q| (q.x / 1000, q.y / 1000)).collect::<Vec<_>>())));
            }
        }
    }
    assert!(bad.is_empty(), "{}: {bad:#?}", bad.len());
}

/// The positive and the negative pad the other way round than the pair comes, in a row of pads with
/// no room for the pair between them: it lands, and turns to the pads before the two tracks part.
#[test]
fn a_finish_on_swapped_pads_in_a_row_turns_before_the_tracks_part() {
    for mode in [Mode::Walkaround, Mode::HugPush] {
        let mut b = bare();
        for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::Clearance)) {
            r.set("GAP", "0.254mm");
            r.set("GENERICCLEARANCE", "0.254mm");
        }
        // The pair starts in the top row of a field of balls, where it cannot swap sides.
        for (net, x, y) in [(1, 5.0, 4.32), (0, 6.0, 4.32), (2, 4.0, 4.32), (2, 7.0, 4.32), (2, 4.0, 3.32), (2, 5.0, 3.32), (2, 6.0, 3.32), (2, 7.0, 3.32)] {
            round(&mut b, net, p(x, y), 0.406);
        }
        // Below them the next pair, which takes the way past the other side.
        for y in [5.19, 5.698] {
            track(&mut b, 2, p(14.0, y), p(25.0, y));
        }
        for (net, y) in [(2, 5.444), (2, 6.46), (2, 7.476), (1, 9.0), (0, 10.016), (2, 11.032)] {
            add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at: p(25.0, y), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(1.524, 0.508), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
        }
        let opts = SteerOptions { mode, width: Some(mm(0.254)), gap: Some(mm(0.254)), ..Default::default() };
        let mut r = InteractivePair::start(&b, &PairStart::At(p(6.0, 4.32)), Some(Layer::Copper(0)), opts).unwrap();
        r.aim(p(5.84, 6.46));
        r.fix();
        let c = r.aim(p(25.0, 10.016));
        let lines = [&c.pos.tracks, &c.neg.tracks].map(|t| t.iter().map(|s| (s.a.x / 1000, s.a.y / 1000)).collect::<Vec<_>>());
        assert!(r.landing(), "{mode:?} {lines:?}");
        assert_eq!((ugly(&c, true, 0.51e6), wasted(&c).1), (vec![], 0), "{mode:?} {lines:?}");
    }
}

/// Side by side pads and the pointer a little above them: no track dips in first to go up after.
#[test]
fn a_start_beside_the_pointer_does_not_dip() {
    let mut b = bare();
    for (net, y) in [(0, 10.0), (1, 11.626)] {
        round(&mut b, net, p(5.0, y), 0.8);
    }
    for up in [-1.3, -0.8, -0.3, 0.3, 0.8, 1.3] {
        let opts = SteerOptions { width: Some(mm(0.4)), gap: Some(mm(0.4)), ..Default::default() };
        let mut r = InteractivePair::start(&b, &PairStart::At(p(5.0, 10.0)), Some(Layer::Copper(0)), opts).unwrap();
        let c = r.move_to(p(17.2, 10.813 + up));
        assert!(c.reached, "{up}");
        assert!(wasted(&c).0 < 0.35e6, "{up}: {:?} {:?} {:?}", wasted(&c), c.pos.tracks, c.neg.tracks);
    }
}

/// A part turned by 30 degrees: the pair leaves square to its pads, as they stand.
#[test]
fn a_turned_part_starts_square_to_its_pads() {
    let mut b = bare();
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let at = |x: f64, y: f64| p(15.0 + x * cos - y * sin, 10.0 + x * sin + y * cos);
    for (net, y) in [(0, -0.25), (1, 0.25)] {
        add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at: at(0.0, y), angle: 30.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(1.2, 0.3), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }
    let mut r = InteractivePair::start(&b, &PairStart::At(at(0.0, -0.25)), Some(Layer::Copper(0)), opts(Mode::Walkaround)).unwrap();
    let c = r.move_to(at(5.0, 0.0));
    let on = |t: &[Seg]| t.iter().any(|s| { let v = s.b - s.a; (v.x as f64 * sin - v.y as f64 * cos).abs() < 0.02 * v.length() });
    assert!(on(&c.pos.tracks) && on(&c.neg.tracks), "{:?} {:?}", c.pos.tracks, c.neg.tracks);
}

/// Small numbers that look random and are the same on every run.
struct Dice(u64);
impl Dice {
    fn upto(&mut self, n: u64) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n) as f64
    }
    /// Between -`r` and `r` mm, in steps of 0.01 mm.
    fn about(&mut self, r: f64) -> f64 {
        (self.upto((200.0 * r) as u64 + 1) - 100.0 * r) / 100.0
    }
}

/// Pads at any place to each other, with and without things close by, and the pointer anywhere:
/// what is shown, what a click keeps and the way into the last pads are all clean, and a pair that
/// cannot get to the pointer ends nearer to it than it started.
#[test]
fn starts_and_finishes_are_clean_wherever_the_pads_and_the_pointer_are() {
    let (mut d, mut bad, mut seen, mut there, mut landed) = (Dice(7), vec![], 0, 0, 0);
    for case in 0..240 {
        let mut b = bare();
        let pair = |d: &mut Dice, x: f64| {
            let (r, turn) = (0.75 + d.upto(120) / 100.0, d.upto(48) * std::f64::consts::TAU / 48.0);
            let wry = if case % 2 == 0 { d.about(0.12) } else { 0.0 };
            let at = p(x, 10.0);
            [at, at + p(r * turn.cos() + wry, r * turn.sin())]
        };
        let (from, to) = (pair(&mut d, 15.0), pair(&mut d, 25.0));
        for e in [from, to] {
            round(&mut b, 0, e[0], 0.47);
            round(&mut b, 1, e[1], 0.47);
        }
        // Other pads near the ends, and a track close by.
        let mut taken = [from, to].concat();
        for _ in 0..case % 6 {
            let e = if d.upto(2) == 0.0 { from } else { to };
            let at = e[0] + p(d.about(2.0), d.about(2.0));
            if taken.iter().all(|q| q.distance(at) > 0.8e6) {
                round(&mut b, 2, at, 0.47);
                taken.push(at);
            }
        }
        if case % 3 == 0 {
            let x = taken.iter().map(|q| q.x).min().unwrap_or(0) - mm(0.55);
            track(&mut b, 2, Point { x, y: mm(2.0) }, Point { x, y: mm(18.0) });
        }
        let mode = [Mode::Walkaround, Mode::HugPush, Mode::Shove, Mode::Stop][case / 6 % 4];
        let begin = || InteractivePair::start(&b, &PairStart::At(from[0]), Some(Layer::Copper(0)), opts(mode)).unwrap();
        let m = crate::pair_ends::mid(from);
        for k in 0..12 {
            let at = m + p(d.about(3.0), d.about(3.0));
            let mut r = begin();
            let look = |r: &InteractivePair, c: &PairProposal, what: &str| -> Vec<String> {
                ugly(c, r.landing(), 2.0 * mm(0.15) as f64).into_iter().map(|u| format!("case {case} {mode:?} {from:?} {what} {at:?}: {u}")).collect()
            };
            let c = r.move_to(at);
            bad.extend(look(&r, &c, "shown to"));
            seen += 1;
            there += usize::from(c.reached);
            if !c.reached && c.end.distance(at) > m.distance(at) {
                bad.push(format!("case {case} {mode:?}: away from {at:?} to {:?}", c.end));
            }
            if !c.reached && c.pos.tracks.is_empty() && c.blocked.is_empty() {
                bad.push(format!("case {case} {mode:?}: refused to {at:?} without a word"));
            }
            r.aim(at);
            r.fix();
            bad.extend(look(&r, &r.placed(), "clicked at"));
            if k < 4 {
                let (was, goal) = (r.anchor(), crate::pair_ends::mid(to));
                let c = r.aim(to[0]);
                bad.extend(look(&r, &c, "finished from"));
                landed += usize::from(r.landing());
                if !c.reached && c.end.distance(goal) > was.distance(goal) {
                    bad.push(format!("case {case} {mode:?}: away from the last pads {to:?} to {:?}", c.end));
                }
                if k == 0 {
                    bad.extend(breaks(&applied(&b, &c)).into_iter().filter(|v| v.contains("learance")));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of {seen}: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
    assert!(there > 0 && landed > 0, "{there} {landed}");
}

/// In ignore mode the pair goes over the copper of its own net too, and names what it crossed: a
/// guard ring of the other net around the first pad must not make it refuse to leave the pad.
#[test]
fn ignore_goes_over_the_pairs_own_other_net_copper() {
    let mut b = bare();
    round(&mut b, 0, p(15.0, 10.4), 0.4);
    round(&mut b, 1, p(15.0, 9.6), 0.4);
    for (a, e) in [((14.645, 10.045), (15.355, 10.045)), ((15.355, 10.045), (15.355, 10.755)), ((15.355, 10.755), (14.645, 10.755)), ((14.645, 10.755), (14.645, 10.045))] {
        add(&mut b, 1, Kind::Track { layer: Layer::Copper(0), a: p(a.0, a.1), b: p(e.0, e.1), width: mm(0.1) });
    }
    let opts = SteerOptions { mode: Mode::Ignore, width: Some(mm(0.15)), gap: Some(mm(0.12)), ..Default::default() };
    let mut r = InteractivePair::start(&b, &PairStart::At(p(15.0, 10.4)), Some(Layer::Copper(0)), opts).unwrap();
    let c = r.move_to(p(20.0, 10.0));
    assert!(c.reached, "refused with {} blocked, at {:?}", c.blocked.len(), c.end);
    assert!(!c.blocked.is_empty(), "ignore names what it crosses");
}
