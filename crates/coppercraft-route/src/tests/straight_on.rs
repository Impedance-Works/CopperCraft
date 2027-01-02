//! The next piece carries straight on from the last one.

use super::*;

/// The corners of the head to `to`.
fn head(r: &mut InteractiveRoute, to: Point) -> Vec<Point> {
    let prop = r.move_to(to);
    let mut out: Vec<Point> = prop.tracks.first().map(|t| t.a).into_iter().collect();
    out.extend(prop.tracks.iter().map(|t| t.b));
    // The route so far comes first: keep what is past the last fixed point.
    let from = out.iter().position(|q| *q == r.anchor()).unwrap_or(0);
    out.split_off(from)
}

fn by_hand(mode: Mode) -> Options {
    Options { mode, straight_on: true, ..Default::default() }
}

/// Fixed from (5,10) to `to`, ready for the next piece.
fn after(b: &Board, mode: Mode, to: Point) -> InteractiveRoute {
    let mut r = InteractiveRoute::start(b, Start::Point(p(5.0, 10.0)), None, by_hand(mode)).expect("start");
    r.move_to(to);
    r.fix();
    r
}

#[test]
fn from_a_pad_the_diagonal_comes_first() {
    let mut r = InteractiveRoute::start(&board(), Start::Point(p(5.0, 10.0)), None, by_hand(Mode::Walkaround)).expect("start");
    assert_eq!(r.heading(), None);
    assert_eq!(head(&mut r, p(10.0, 12.0)), [p(5.0, 10.0), p(7.0, 12.0), p(10.0, 12.0)]);
}

#[test]
fn the_next_piece_takes_the_bend_that_carries_on() {
    let b = board();
    // After a piece going east, east first; after one going north east, north east first.
    let mut r = after(&b, Mode::Walkaround, p(10.0, 10.0));
    assert_eq!(head(&mut r, p(16.0, 13.0)), [p(10.0, 10.0), p(13.0, 10.0), p(16.0, 13.0)]);
    let mut r = after(&b, Mode::Walkaround, p(8.0, 13.0));
    assert_eq!(head(&mut r, p(13.0, 15.0)), [p(8.0, 13.0), p(10.0, 15.0), p(13.0, 15.0)]);
}

#[test]
fn where_neither_carries_on_the_smaller_turn_wins() {
    let b = board();
    // Going east, to a point steeply up: north east (45 degrees) before north (90).
    let mut r = after(&b, Mode::Walkaround, p(10.0, 10.0));
    assert_eq!(head(&mut r, p(12.0, 15.0)), [p(10.0, 10.0), p(12.0, 12.0), p(12.0, 15.0)]);
    // Back and up: north (90) before north west (135).
    assert_eq!(head(&mut r, p(8.0, 15.0)), [p(10.0, 10.0), p(10.0, 13.0), p(8.0, 15.0)]);
}

#[test]
fn space_swaps_the_bend_for_one_piece() {
    let mut r = after(&board(), Mode::Walkaround, p(10.0, 10.0));
    r.flip_corner();
    assert_eq!(head(&mut r, p(16.0, 13.0)), [p(10.0, 10.0), p(13.0, 13.0), p(16.0, 13.0)]);
    r.fix();
    // The piece fixed ran east at its end, and the next carries on east again.
    assert_eq!(head(&mut r, p(22.0, 15.0)), [p(16.0, 13.0), p(20.0, 13.0), p(22.0, 15.0)]);
}

#[test]
fn a_via_and_a_layer_change_keep_the_way() {
    let mut r = after(&board(), Mode::Walkaround, p(10.0, 10.0));
    r.switch_layer().expect("a via");
    assert_eq!(head(&mut r, p(16.0, 13.0)), [p(10.0, 10.0), p(13.0, 10.0), p(16.0, 13.0)]);
}

#[test]
fn a_free_track_end_gives_the_way_and_a_pad_does_not() {
    let mut b = board();
    track(&mut b, 0, &[p(5.0, 10.0), p(8.0, 10.0)]);
    let mut r = InteractiveRoute::start(&b, Start::Point(p(8.0, 10.0)), None, by_hand(Mode::Walkaround)).expect("start");
    assert_eq!(head(&mut r, p(14.0, 13.0)), [p(8.0, 10.0), p(11.0, 10.0), p(14.0, 13.0)]);
    // The other end of that track is on the pad.
    let r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options::default()).expect("start");
    assert_eq!(r.heading(), None);
}

#[test]
fn the_other_bend_is_taken_where_straight_on_is_blocked() {
    let mut b = board();
    pad(&mut b, 1, p(13.0, 10.0), 0.6);
    for mode in [Mode::Walkaround, Mode::Stop, Mode::Shove, Mode::HugPush] {
        let mut r = after(&b, mode, p(10.0, 10.0));
        assert_eq!(head(&mut r, p(16.0, 13.0)), [p(10.0, 10.0), p(13.0, 13.0), p(16.0, 13.0)], "{mode:?}");
    }
    // Ignoring obstacles goes straight on through it.
    let mut r = after(&b, Mode::Ignore, p(10.0, 10.0));
    assert_eq!(head(&mut r, p(16.0, 13.0))[1], p(13.0, 10.0));
}

#[test]
fn ninety_degree_and_arc_corners_carry_on_too() {
    let b = board();
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner: Corner::D90, ..by_hand(Mode::Walkaround) }).expect("start");
    r.move_to(p(5.0, 14.0));
    r.fix();
    // Going north: up first, where from the pad it would be across first.
    assert_eq!(head(&mut r, p(9.0, 17.0)), [p(5.0, 14.0), p(5.0, 17.0), p(9.0, 17.0)]);
    // With arcs the way is the one the last arc leaves at.
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner: Corner::Arc45, ..by_hand(Mode::Walkaround) }).expect("start");
    r.move_to(p(12.0, 12.0));
    r.fix();
    let h = r.heading().expect("a way");
    assert!(h.y == 0 && h.x > 0, "{h:?}");
}

#[test]
fn without_it_every_leg_is_planned_alike_and_a_flip_holds() {
    let mut r = route(&board(), Mode::Walkaround);
    r.move_to(p(10.0, 10.0));
    r.fix();
    assert_eq!(head(&mut r, p(16.0, 13.0)), [p(10.0, 10.0), p(13.0, 13.0), p(16.0, 13.0)]);
    r.flip_corner();
    r.move_to(p(16.0, 13.0));
    r.fix();
    assert!(r.flipped());
}
