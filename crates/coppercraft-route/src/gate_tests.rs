//! The last check refuses what the router would never lay: the copper is put wrong on purpose here.

use super::*;
use crate::pair_tests::{add, board, p, steer, track};
use coppercraft_model::pcb::{Kind, Via};

/// A finished pair on `b`.
fn laid(b: &Board) -> (Pair, PairProposal) {
    let mut r = steer(b, Default::default());
    r.aim(p(37.0, 10.4));
    assert!(r.fix() && r.finished());
    (r.pair().clone(), r.commit())
}

fn check(was: &Board, pair: &Pair, out: &PairProposal) -> Checked {
    let mut now = was.clone();
    let start = was.items.iter().map(|i| i.id.0).max().unwrap() + 1;
    let new = out.apply(&mut now, &mut (start..).map(Id));
    check_pair(was, &now, pair, out, &new)
}

fn messages(c: &Checked) -> String {
    c.faults.iter().map(|v| v.message.as_str()).collect::<Vec<_>>().join("; ")
}

#[test]
fn a_pair_that_is_right_passes() {
    let b = board();
    let (pair, out) = laid(&b);
    let c = check(&b, &pair, &out);
    assert!(c.faults.is_empty() && c.open.is_none() && c.sizes.is_empty(), "{c:?}");
}

#[test]
fn copper_in_the_way_is_named() {
    let mut b = board();
    let (pair, out) = laid(&b);
    track(&mut b, 2, p(20.0, 5.0), p(20.0, 15.0));
    let c = check(&b, &pair, &out);
    assert!(messages(&c).contains("net X"), "{}", messages(&c));
    // Near the board edge, and over a keepout.
    let mut b = board();
    b.cutouts.push([p(19.0, 9.0), p(21.0, 9.0), p(21.0, 11.0), p(19.0, 11.0)].windows(2).map(|w| coppercraft_model::pcb::Edge::Line { a: w[0], b: w[1] }).collect());
    assert!(!check(&b, &pair, &out).faults.is_empty());
    let mut b = board();
    add(&mut b, 0, Kind::Track { layer: Layer::KeepOut, a: p(20.0, 5.0), b: p(20.0, 15.0), width: mm(0.2) });
    b.items.last_mut().unwrap().net = None;
    assert!(!check(&b, &pair, &out).faults.is_empty());
}

/// The pair that goes from part to part by itself gets the same last check.
#[test]
fn an_automatic_pair_is_checked_too() {
    let b = board();
    let (pair, out) = laid(&b);
    let way = |k: usize| vec![out.starts[k], out.ends[k]];
    let r = PairRoute { pair, layer: Layer::Copper(0), width: mm(0.2), gap: mm(0.2), tolerance: None, pos: way(0), neg: way(1), pos_length: 0, neg_length: 0, mismatch: 0 };
    let check = |was: &Board, r: &PairRoute| {
        let mut now = was.clone();
        let new = r.apply(&mut now, &mut (9000..).map(Id));
        check_route(was, &now, r, &new)
    };
    let c = check(&b, &r);
    assert!(c.faults.is_empty() && c.open.is_none(), "{c:?}");
    let short = PairRoute { neg: vec![out.starts[1], p(20.0, 9.6)], ..r.clone() };
    assert!(check(&b, &short).open.is_some_and(|o| o.contains("D_N")));
    let mut b = b;
    track(&mut b, 2, p(20.0, 5.0), p(20.0, 15.0));
    assert!(messages(&check(&b, &r)).contains("net X"));
}

#[test]
fn a_missing_piece_is_an_open_end() {
    let b = board();
    let (pair, mut out) = laid(&b);
    let long = (0..out.neg.tracks.len()).max_by_key(|&i| out.neg.tracks[i].a.distance(out.neg.tracks[i].b) as i64).unwrap();
    out.neg.tracks.remove(long);
    let open = check(&b, &pair, &out).open.unwrap_or_default();
    assert!(open.contains("D_N"), "{open}");
    // Its end away from the copper it says it finishes on.
    let (pair, mut out) = laid(&b);
    out.ends[0] = p(36.0, out.ends[0].y as f64 / 1e6 + 1.0);
    assert!(check(&b, &pair, &out).open.is_some());
}

#[test]
fn what_is_pushed_is_checked_and_stays_joined() {
    let mut b = board();
    let via = add(&mut b, 3, Kind::Via(Via { at: p(20.0, 15.0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
    track(&mut b, 3, p(20.0, 15.0), p(20.0, 18.0));
    let id = b.items[via].id;
    let (pair, out) = laid(&b);
    let pushed = |at| { let mut out = out.clone(); out.pos.moved.push(Moved::Via { id, at }); check(&b, &pair, &out) };
    let fine = pushed(p(20.0, 15.1));
    assert!(fine.faults.is_empty() && fine.open.is_none(), "{fine:?}");
    let off = pushed(p(24.0, 15.0));
    assert!(off.open.as_ref().is_some_and(|o| o.contains("GND")), "{off:?}");
    assert!(!pushed(p(20.0, 10.4)).faults.is_empty());
}

/// What was wrong before the pair came is not its fault.
#[test]
fn a_fault_that_was_there_is_not_the_pairs() {
    let mut b = board();
    track(&mut b, 2, p(20.0, 14.0), p(22.0, 14.0));
    track(&mut b, 3, p(20.0, 14.1), p(22.0, 14.1));
    let moved = b.items.iter().rev().nth(1).unwrap().id;
    let (pair, mut out) = laid(&b);
    assert!(check(&b, &pair, &out).faults.is_empty());
    out.pos.moved.push(Moved::Line { ids: vec![moved], layer: Layer::Copper(0), width: mm(0.2), path: vec![p(20.0, 14.0), p(22.0, 14.0)] });
    assert!(check(&b, &pair, &out).faults.is_empty());
}
