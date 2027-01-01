//! A steered pair carries straight on from its last piece, when asked to.

use super::*;
use crate::pair_tests::{board, p, steer};

fn corners(r: &InteractivePair, a: Point) -> bool {
    r.corners().contains(&a)
}

/// Clicked east to (12, 10), then the head to (20, 13): it bends at (17, 10) going straight on,
/// at (15, 13) going off at 45 degrees first.
fn clicked(straight_on: bool) -> InteractivePair {
    let mut r = steer(&board(), SteerOptions { straight_on, ..Default::default() });
    r.move_to(p(12.0, 10.0));
    assert!(r.fix());
    r
}

#[test]
fn the_head_carries_straight_on_from_the_last_click() {
    let (straight, off) = (p(17.0, 10.0), p(15.0, 13.0));
    let mut r = clicked(true);
    r.move_to(p(20.0, 13.0));
    assert!(corners(&r, straight) && !corners(&r, off), "{:?}", r.corners());
    let mut r = clicked(false);
    r.move_to(p(20.0, 13.0));
    assert!(corners(&r, off) && !corners(&r, straight), "without it the pair is laid as before: {:?}", r.corners());
}

#[test]
fn a_flip_is_for_one_corner_only_when_going_straight_on() {
    for straight_on in [true, false] {
        let mut r = clicked(straight_on);
        r.flip_corner();
        r.move_to(p(20.0, 13.0));
        assert!(r.fix());
        assert_eq!(r.flipped(), !straight_on);
    }
}

#[test]
fn the_way_the_pair_runs_is_kept_through_a_layer_change() {
    let mut r = clicked(true);
    let way = r.heading().expect("after a click");
    assert!(way.y == 0 && way.x > 0, "{way:?}");
    r.move_to(p(20.0, 10.0));
    r.switch_to(r.next_layer()).expect("vias");
    let way = r.heading().expect("after the vias");
    assert!(way.y == 0 && way.x > 0, "{way:?}");
}

#[test]
fn a_pair_starting_on_pads_has_no_way_yet() {
    assert_eq!(steer(&board(), SteerOptions { straight_on: true, ..Default::default() }).heading(), None);
}
