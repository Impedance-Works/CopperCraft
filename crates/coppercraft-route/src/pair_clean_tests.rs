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
