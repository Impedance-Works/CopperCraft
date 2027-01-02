//! Walking around arcs.

use super::*;
use coppercraft_geom::Arc;

fn arc(b: &mut Board, centre: Point, radius: f64, start: f64, sweep: f64) {
    let id = Id(next_id(b));
    let arc = Arc { centre, radius: mm(radius), start, sweep };
    b.items.push(Item { id, origin: None, net: Some(NetId(1)), kind: Kind::Arc { layer: Layer::Copper(0), arc, width: mm(0.25) } }.into());
}

/// No rule is broken but the ones the test's own loose arcs break.
fn assert_clear(b: &Board) {
    let v: Vec<_> = coppercraft_drc::check(b).into_iter().map(|v| v.message).filter(|m| !m.starts_with("NetAntennae") && !m.starts_with("UnRoutedNet")).collect();
    assert!(v.is_empty(), "DRC: {v:#?}");
}

/// Route from pad to pad past what `b` holds, and check the result against the rules.
fn goes_round(b: &Board, mode: Mode, what: &str) {
    let mut r = route(b, mode);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached, "{what} {mode:?}: stopped at {:?}", prop.end);
    let (b, c) = commit(b, r);
    assert_45(&c);
    assert_clear(&b);
}

#[test]
fn goes_round_a_full_circle_of_any_size() {
    for radius in [0.5, 1.0, 1.5, 2.0, 3.0, 6.0, 9.0] {
        for mode in [Mode::Walkaround, Mode::Shove] {
            let mut b = board();
            arc(&mut b, p(15.0, 10.0), radius, 0.0, 360.0);
            goes_round(&b, mode, &format!("radius {radius}"));
        }
    }
}

/// Arcs that are not whole circles, starting between the octagon's own directions.
#[test]
fn goes_round_part_circles() {
    for (start, sweep) in [(90.0, 180.0), (270.0, 180.0), (10.0, 300.0), (133.0, 97.0), (200.0, -260.0)] {
        for radius in [1.5, 4.0] {
            for mode in [Mode::Walkaround, Mode::Shove] {
                let mut b = board();
                arc(&mut b, p(15.0, 10.0), radius, start, sweep);
                goes_round(&b, mode, &format!("radius {radius} from {start} by {sweep}"));
            }
        }
    }
}

#[test]
fn goes_round_two_arcs_and_into_a_c_shape() {
    for mode in [Mode::Walkaround, Mode::Shove] {
        let mut b = board();
        arc(&mut b, p(11.0, 10.0), 2.0, 0.0, 360.0);
        arc(&mut b, p(19.0, 10.0), 3.0, 0.0, 360.0);
        goes_round(&b, mode, "two circles");
        // The target is inside a C open on the far side.
        let mut b = board();
        arc(&mut b, p(25.0, 10.0), 2.5, 45.0, 270.0);
        goes_round(&b, mode, "into a C");
    }
}

#[test]
fn goes_round_in_every_corner_style() {
    for corner in [Corner::D90, Corner::Any, Corner::Arc45, Corner::Arc90] {
        let mut b = board();
        arc(&mut b, p(15.0, 10.0), 4.0, 0.0, 360.0);
        let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner, ..Default::default() }).expect("start");
        assert!(r.move_to(p(25.0, 10.0)).reached, "{corner:?}");
        assert_clear(&commit(&b, r).0);
    }
}

/// The only way past is between the circle and a pad close to it, off the 45 degree directions.
#[test]
fn goes_through_a_narrow_gap_beside_an_arc() {
    for mode in [Mode::Walkaround, Mode::Shove] {
        let mut b = board();
        arc(&mut b, p(15.0, 10.0), 5.0, 0.0, 360.0);
        let at = Point::polar(p(15.0, 10.0), mm(6.3), 112.5);
        pad(&mut b, 1, at, 1.0);
        // Closed above the pad and below the circle.
        track(&mut b, 1, &[at, pt(at.x, mm(19.5))]);
        track(&mut b, 1, &[p(15.0, 5.0), p(15.0, 0.5)]);
        goes_round(&b, mode, "narrow gap");
    }
}

#[test]
fn refuses_where_there_is_no_way_round() {
    for mode in [Mode::Walkaround, Mode::Shove] {
        let mut b = board();
        arc(&mut b, p(25.0, 10.0), 2.5, 0.0, 360.0);
        let mut r = route(&b, mode);
        let prop = r.move_to(p(25.0, 10.0));
        assert!(!prop.reached && !prop.blocked.is_empty(), "{mode:?}: {prop:?}");
        assert_clear(&commit(&b, r).0);
    }
}

/// A line drawn on the KeepOut layer as an arc is walked round like copper.
#[test]
fn goes_round_an_arc_that_keeps_copper_out() {
    let mut b = board();
    let id = Id(next_id(&b));
    let arc = Arc { centre: p(15.0, 10.0), radius: mm(4.0), start: 0.0, sweep: 360.0 };
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Arc { layer: Layer::KeepOut, arc, width: mm(0.25) } }.into());
    goes_round(&b, Mode::Walkaround, "keepout arc");
}

/// Both modes go round a full circle of 1.5 mm and 4 mm radius with room on either side.
#[test]
fn goes_round_large_full_circles() {
    for radius in [1.5, 4.0] {
        for mode in [Mode::Walkaround, Mode::Shove] {
            let mut b = board();
            arc(&mut b, p(15.0, 10.0), radius, 0.0, 360.0);
            goes_round(&b, mode, &format!("full circle radius {radius}"));
        }
    }
}

/// Walls close the way round a circle, so both modes stop cleanly instead of squeezing past.
#[test]
fn stops_cleanly_when_a_large_arc_leaves_no_room() {
    for radius in [1.5, 4.0] {
        for mode in [Mode::Walkaround, Mode::Shove] {
            let mut b = board();
            arc(&mut b, p(15.0, 10.0), radius, 0.0, 360.0);
            for y in [10.0 - radius - 0.65, 10.0 + radius + 0.65] {
                let id = Id(next_id(&b));
                b.items.push(Item { id, origin: None, net: Some(NetId(1)), kind: Kind::Fill { layer: Layer::Copper(0), a: p(0.5, y - 0.05), b: p(29.5, y + 0.05), angle: 0.0 } }.into());
            }
            let mut r = route(&b, mode);
            let prop = r.move_to(p(25.0, 10.0));
            assert!(!prop.reached && !prop.blocked.is_empty(), "radius {radius} {mode:?}: {prop:?}");
            let (out, c) = commit(&b, r);
            assert_45(&c);
            assert_clear(&out);
        }
    }
}

/// A stretch's points are the chord ends themselves, so its hull hugs a long arc and leaves room beside it.
#[test]
fn walk_around_hulls_hug_long_arcs() {
    for radius in [1.5, 4.0] {
        let mut b = board();
        arc(&mut b, p(15.0, 10.0), radius, 0.0, 360.0);
        let ix = crate::index::Index::new(&b);
        assert!(!ix.close.is_empty());
        for q in ix.close.iter().flatten() {
            let off = q.distance(p(15.0, 10.0)) - mm(radius) as f64;
            assert!(off.abs() < 1000.0, "radius {radius}: point {q:?} is {off} nm off the arc");
        }
    }
}

/// Both walls of a channel are arcs: each arc's corners must not all fall inside the other.
#[test]
fn follows_a_curved_channel() {
    for (radius, width) in [(2.0, 0.8), (3.0, 0.9), (5.0, 1.5)] {
        let mut b = board();
        b.items.clear();
        let (inner, outer) = (radius - width / 2.0 - 0.125, radius + width / 2.0 + 0.125);
        arc(&mut b, p(15.0, 10.0), inner, -4.0, 188.0);
        arc(&mut b, p(15.0, 10.0), outer, -4.0, 188.0);
        // Closed below, so the only way is round.
        track(&mut b, 1, &[p(15.0 - outer, 9.3), p(15.0 - inner, 9.3)]);
        track(&mut b, 1, &[p(15.0 + inner, 9.3), p(15.0 + outer, 9.3)]);
        let mut r = InteractiveRoute::start(&b, Start::Point(p(15.0 - radius, 10.0)), None, Options { net: Some(NetId(0)), ..Default::default() }).expect("start");
        assert!(r.move_to(p(15.0 + radius, 10.0)).reached, "radius {radius} width {width}");
        assert_clear(&commit(&b, r).0);
    }
}

/// A narrow channel of large radius: one octagon round each stretch closed it.
#[test]
fn follows_a_narrow_channel_of_large_radius() {
    for (radius, slack) in [(4.0, 0.25), (8.0, 0.4), (12.0, 0.4)] {
        let mut b = board();
        b.items.clear();
        let half = (0.25 + 2.0 * 0.15 + slack) / 2.0 + 0.125;
        let (inner, outer) = (radius - half, radius + half);
        arc(&mut b, p(15.0, 5.0), inner, -4.0, 188.0);
        arc(&mut b, p(15.0, 5.0), outer, -4.0, 188.0);
        // Closed below, so the only way is round.
        track(&mut b, 1, &[p(15.0 - outer, 4.3), p(15.0 - inner, 4.3)]);
        track(&mut b, 1, &[p(15.0 + inner, 4.3), p(15.0 + outer, 4.3)]);
        let mut r = InteractiveRoute::start(&b, Start::Point(p(15.0 - radius, 5.0)), None, Options { net: Some(NetId(0)), ..Default::default() }).expect("start");
        assert!(r.move_to(p(15.0 + radius, 5.0)).reached, "radius {radius} slack {slack}");
        assert_clear(&commit(&b, r).0);
    }
}

/// Where the plain octagons leave a way, the copper is what they alone give: close hulls are only
/// for when they leave none.
#[test]
fn keeps_to_plain_octagons_where_they_leave_a_way() {
    let mut b = board();
    arc(&mut b, p(15.0, 10.0), 4.0, 0.0, 360.0);
    let mut r = route(&b, Mode::Walkaround);
    assert!(r.move_to(p(25.0, 10.0)).reached);
    let (out, _) = commit(&b, r);
    let laid: Vec<(i64, i64)> = out.items.iter().filter_map(|i| match i.kind {
        Kind::Track { b, .. } => Some((b.x, b.y)),
        _ => None,
    }).collect();
    assert_eq!(laid, [(9_399_903, 14_399_903), (16_822_606, 14_399_903), (21_222_509, 10_000_000), (25_000_000, 10_000_000)]);
}
