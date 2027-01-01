//! How much one move, click or layer change of a steered pair may look at.

use super::*;
use crate::live_pair::Goal;
use crate::pair_steer::{CLICK, MOVE, PRESS};
use crate::pair_tests::{add, board, p, steer, track};
use coppercraft_model::pcb::Kind;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// A dense field of pads and tracks the pair has to find its way through.
fn thicket() -> Board {
    let mut b = board();
    for (i, j) in (0..46).flat_map(|i| (0..30).map(move |j| (i, j))) {
        let at = p(6.0 + f64::from(i) * 0.6, 1.0 + f64::from(j) * 0.6);
        track(&mut b, 2 + (i + j) as u32 % 2, at, at + p(0.0, if (i * 7 + j * 3) % 5 == 0 { 0.6 } else { 0.1 }));
    }
    b
}

/// In every mode no move looks at more than so many obstacles, so none holds the pointer.
#[test]
fn the_work_of_one_move_is_limited() {
    let b = thicket();
    let most = 4 * MOVE;
    for mode in [Mode::Walkaround, Mode::HugPush, Mode::Shove] {
        let mut r = steer(&b, SteerOptions { mode, ..Default::default() });
        for k in 0..60 {
            let before = r.r.ix.used.get();
            r.move_to(p(5.0 + f64::from(k) * 0.55, 10.0 + f64::from(k % 7)));
            let used = r.r.ix.used.get() - before;
            assert!(used <= most, "{mode:?} move {k}: {used}, the limit is {most}");
            if k % 10 == 9 {
                r.fix();
            }
        }
    }
}

/// Not even after a long run along a crowded channel, to a place it cannot get to.
#[test]
fn a_long_run_does_not_make_the_next_move_slow() {
    let mut b = board();
    for (x, y) in (0..320).flat_map(|x| [7.6, 7.8, 8.0, 12.0, 12.2, 12.4].map(|y| (4.0 + f64::from(x) * 0.1, y))) {
        track(&mut b, 2, p(x, y), p(x + 0.1, y));
    }
    let mut r = steer(&b, SteerOptions::default());
    (0..12).for_each(|k| assert!(r.move_to(p(5.0 + f64::from(k) * 2.0, 9.6 + f64::from(k % 2) * 0.8)).reached && r.fix()));
    let used = [(1.0, 5.5), (1.0, 8.0), (1.0, 14.5), (10.0, 4.0), (40.0, 4.0), (40.0, 16.5)].map(|(x, y)| {
        let before = r.r.ix.used.get();
        r.move_to(p(x, y));
        r.r.ix.used.get() - before
    });
    assert!(used.iter().all(|&n| n <= 4 * MOVE), "{used:?}");
}

/// Nor does a layer change try way after way for seconds: there is one limit for all of them.
#[test]
fn the_work_of_one_layer_change_is_limited() {
    // The pads fenced in on their layer, with room for vias all along the outside.
    let mut b = thicket();
    for (from, to) in [((1.0, 8.7), (5.5, 8.7)), ((5.5, 8.7), (5.5, 11.3)), ((5.5, 11.3), (1.0, 11.3)), ((1.0, 11.3), (1.0, 8.7))] {
        let at = |k: i32| p(from.0 + (to.0 - from.0) * f64::from(k) / 40.0, from.1 + (to.1 - from.1) * f64::from(k) / 40.0);
        (0..40).for_each(|k| track(&mut b, 2, at(k), at(k + 1)));
    }
    // And none inside.
    for k in 0..11 {
        let y = 8.7 + f64::from(k) * 0.25;
        add(&mut b, 2, Kind::Track { layer: Layer::Copper(1), a: p(1.0, y), b: p(5.5, y), width: mm(0.2) });
    }
    let most = PRESS + PRESS / 4;
    let mut over = vec![];
    for mode in [Mode::Walkaround, Mode::HugPush, Mode::Shove] {
        for k in 0..5 {
            let mut r = steer(&b, SteerOptions { mode, ..Default::default() });
            r.move_to(p(3.0 + f64::from(k) * 0.3, 12.5));
            let before = r.r.ix.used.get();
            let out = r.switch_to(Layer::Copper(1)).map(|v| v.map(|v| v.at));
            let used = r.r.ix.used.get() - before;
            if used > most {
                over.push(format!("{mode:?} {k}: {used} {out:?}"));
            }
        }
    }
    assert!(over.is_empty(), "the limit is {most}, {} over it: {over:#?}", over.len());
}

/// A move only looks so far; the click there looks further, so a way that is just longer to find
/// is not a dead end.
#[test]
fn a_click_looks_further_than_a_move() {
    // One wall of many short tracks, open at the top.
    let mut b = board();
    for k in 0..30 {
        let at = p(9.0, 0.5 + f64::from(k) * 0.5);
        track(&mut b, 2, at, at + p(0.0, 0.5));
    }
    let (mut found, mut lost) = (0, vec![]);
    for k in 0..60 {
        let to = p(8.0 + f64::from(k % 12) * 2.0, 6.0 + f64::from(k / 12) * 2.0);
        let mut r = steer(&b, SteerOptions::default());
        let near = r.move_to(to).reached;
        if near || !r.plan(Goal::At(to), CLICK).reached {
            continue;
        }
        r.fix();
        found += 1;
        if r.anchor() != to {
            lost.push(format!("{to:?}: {:?}", r.anchor()));
        }
    }
    assert!(lost.is_empty() && found > 0, "{} of {found}: {lost:#?}", lost.len());
}

/// A pair told to stop before it begins is left as it was.
#[test]
fn a_stop_before_the_start_leaves_the_pair_as_it_was() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    let fresh = steer(&b, SteerOptions::default());
    r.stop_when(Arc::new(AtomicBool::new(true)));
    assert_eq!(r.find_to(p(37.0, 10.4)), Err("stopped".into()));
    let state = |r: &InteractivePair| (r.corners(), r.anchor(), r.depth(), r.layer(), r.ends(), r.placed());
    assert_eq!(state(&r), state(&fresh));
}

/// Without a stop flag, or with one not set, it finds the way as before.
#[test]
fn a_pair_without_a_stop_finds_its_way() {
    let b = board();
    let mut plain = steer(&b, SteerOptions::default());
    let mut idle = steer(&b, SteerOptions::default());
    idle.stop_when(Arc::new(AtomicBool::new(false)));
    let want = plain.find_to(p(37.0, 10.4)).expect("finds the way");
    assert!(!want.is_empty());
    assert_eq!(idle.find_to(p(37.0, 10.4)), Ok(want));
}

/// Moves over a thicket, as they come: what each proposes and how much it looked at.
fn sweep(r: &mut InteractivePair) -> Vec<(PairProposal, usize)> {
    let at = |k: i32| p(5.0 + f64::from(k / 2) * 1.1, 10.0 + f64::from(k / 2 % 7));
    (0..60).map(|k| {
        let before = r.r.ix.used.get();
        let made = r.move_to(at(k));
        let used = r.r.ix.used.get() - before;
        if k % 20 == 19 {
            r.fix();
        }
        (made, used)
    }).collect()
}

/// The same moves give the copper they gave before routing was made faster, for as much work: how
/// many got there, the tracks proposed, their length in micrometres, and the obstacles looked at.
#[test]
fn recorded_moves_give_the_copper_they_gave() {
    // Tracks here and there, with room between them.
    let mut open = board();
    (0..12).for_each(|k| track(&mut open, 2, p(7.0 + f64::from(k) * 2.5, f64::from(k * 5 % 13)), p(7.0 + f64::from(k) * 2.5, f64::from(k * 5 % 13) + 3.0)));
    let dense = thicket();
    let recorded = [(&dense, Mode::Walkaround, (2, 360, 378_347, 419_188)), (&dense, Mode::HugPush, (2, 360, 378_345, 1_633_863)), (&dense, Mode::Shove, (2, 362, 378_102, 1_835_434)), (&open, Mode::Walkaround, (54, 856, 2_478_772, 48_825)), (&open, Mode::HugPush, (56, 856, 2_478_896, 87_579)), (&open, Mode::Shove, (56, 856, 2_478_896, 87_692))];
    for (b, mode, want) in recorded {
        let made = sweep(&mut steer(b, SteerOptions { mode, ..Default::default() }));
        let tracks: Vec<&Seg> = made.iter().flat_map(|(m, _)| m.pos.tracks.iter().chain(&m.neg.tracks)).collect();
        let length: f64 = tracks.iter().map(|t| t.a.distance(t.b)).sum();
        let got = (made.iter().filter(|(m, _)| m.reached).count(), tracks.len(), (length / 1e3).round() as i64, made.iter().map(|(_, n)| n).sum::<usize>());
        assert_eq!(got, want, "{mode:?}");
    }
}

/// A board made ready can be used for the next start after one that was refused, and the pair is the
/// one of a board read from nothing.
#[test]
fn a_refused_start_leaves_the_board_ready() {
    let b = thicket();
    let mut ready = Some(crate::Ready::new(&b));
    let opts = SteerOptions::default;
    let start = |ready: &mut Option<crate::Ready>, at, layer, opts| InteractivePair::start_on(ready, &PairStart::At(at), layer, opts);
    assert!(start(&mut ready, p(39.0, 19.0), None, opts()).is_err());
    assert!(start(&mut ready, p(3.0, 10.4), None, SteerOptions { gap: Some(1), ..opts() }).is_err());
    let mut kept = start(&mut ready, p(3.0, 10.4), None, opts()).expect("starts");
    assert!(ready.is_none());
    assert_eq!(sweep(&mut kept), sweep(&mut steer(&b, opts())));
}
