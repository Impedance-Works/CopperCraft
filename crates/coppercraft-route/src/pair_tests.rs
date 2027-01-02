//! Steering a differential pair by hand: both tracks follow one centreline.

use super::*;
use coppercraft_geom::{Rect, pt};
use coppercraft_model::pcb::{Edge, Item, Kind, Net, Pad, PadShape};
use coppercraft_model::rules::{RuleKind, RuleSet};

pub(crate) fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

pub(crate) fn add(b: &mut Board, net: u32, kind: Kind) -> usize {
    let id = Id(b.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1);
    b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind }.into());
    b.items.len() - 1
}

pub(crate) fn pad(b: &mut Board, net: u32, at: Point, layer: u8) {
    add(b, net, Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::Copper(layer), shape: PadShape::Rect, size: pt(mm(0.6), mm(0.3)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
}

pub(crate) fn track(b: &mut Board, net: u32, a: Point, e: Point) {
    add(b, net, Kind::Track { layer: Layer::Copper(0), a, b: e, width: mm(0.2) });
}

/// 40 x 20 mm, nets D_P, D_N, X and GND, the pair's pads at x = 3 and x = 37, 0.8 mm apart.
pub(crate) fn board() -> Board {
    let r = Rect::new(p(0.0, 0.0), p(40.0, 20.0));
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let mut b = Board { nets: ["D_P", "D_N", "X", "GND"].iter().map(|n| Net { name: n.to_string() }).collect(), outline, rules: RuleSet::starter().rules, ..Default::default() };
    for x in [3.0, 37.0] {
        pad(&mut b, 0, p(x, 10.4), 0);
        pad(&mut b, 1, p(x, 9.6), 0);
    }
    b
}

pub(crate) fn steer(b: &Board, opts: SteerOptions) -> InteractivePair {
    InteractivePair::start(b, &PairStart::At(p(3.0, 10.4)), None, opts).expect("start")
}

pub(crate) fn applied(b: &Board, c: &PairProposal) -> Board {
    let mut out = b.clone();
    let start = b.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1;
    c.apply(&mut out, &mut (start..).map(Id));
    out
}

fn assert_clean(b: &Board) {
    let v = coppercraft_drc::check(b);
    assert!(v.is_empty(), "DRC: {:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
}

/// The gap between the two tracks, measured across from the middle of every positive piece that is
/// not marked as running apart.
fn assert_gap(c: &PairProposal) {
    let apart = |t: &Seg| c.apart.iter().any(|a| crate::shove::closest(mid(t.a, t.b), a.a, a.b).distance(mid(t.a, t.b)) < 2_000.0 && a.layer == t.layer);
    fn mid(a: Point, b: Point) -> Point {
        pt((a.x + b.x) / 2, (a.y + b.y) / 2)
    }
    for t in c.pos.tracks.iter().filter(|t| !apart(t)) {
        let m = mid(t.a, t.b);
        let d = c.neg.tracks.iter().filter(|o| o.layer == t.layer).map(|o| crate::shove::closest(m, o.a, o.b).distance(m)).fold(f64::MAX, f64::min);
        let want = (c.numbers.width + c.numbers.gap) as f64;
        assert!((d - want).abs() < 1_000.0, "{} apart at {m:?}, not {want}", d);
    }
}

#[test]
fn a_steered_pair_keeps_its_gap_through_every_corner_to_the_last_pads() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    for at in [p(10.0, 10.0), p(14.0, 14.0), p(20.0, 14.0), p(25.0, 6.0)] {
        let head = r.move_to(at);
        assert!(head.reached, "{head:?}");
        assert_eq!(head.end, at);
        assert_gap(&head);
        assert!(r.fix());
    }
    let last = r.move_to(p(37.0, 10.4));
    assert!(last.reached);
    assert!(r.fix() && r.finished());
    let c = r.commit();
    assert_gap(&c);
    let done = applied(&b, &c);
    assert_clean(&done);
    assert!(coppercraft_drc::ratsnest(&done).is_empty());
    assert_eq!([c.numbers.pos_length, c.numbers.neg_length], [coppercraft_drc::net_length(&done, NetId(0)), coppercraft_drc::net_length(&done, NetId(1))]);
}

#[test]
fn space_flips_the_corner_and_backspace_takes_one_back() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    r.move_to(p(10.0, 10.0));
    r.fix();
    let one = r.move_to(p(20.0, 14.0));
    r.flip_corner();
    let two = r.move_to(p(20.0, 14.0));
    assert!(one.reached && two.reached && one.pos.tracks != two.pos.tracks, "the bend moves to the other end");
    assert_gap(&two);
    r.fix();
    assert_eq!(r.anchor(), p(20.0, 14.0));
    assert!(r.back());
    assert_eq!(r.anchor(), p(10.0, 10.0));
    assert!(r.back());
    assert!(!r.back(), "nothing left to take back");
    assert!(r.commit().is_empty());
}

/// Tracks of net X across the way, a pad, a via and a part of the edge the pair must not touch.
fn crowded() -> Board {
    let mut b = board();
    track(&mut b, 2, p(12.0, 7.0), p(12.0, 13.0));
    pad(&mut b, 2, p(18.0, 10.0), 0);
    add(&mut b, 2, Kind::Via(coppercraft_model::pcb::Via { at: p(24.0, 10.0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
    b
}

/// Every rule break but the missing connections, the open ends and a width chosen off the rule.
pub(crate) fn breaks(b: &Board) -> Vec<String> {
    use coppercraft_drc::Kind as K;
    coppercraft_drc::check(b).into_iter().filter(|v| !matches!(v.kind, K::Unrouted | K::NetAntenna | K::UnconnectedPin | K::AcuteAngle)).map(|v| v.message).filter(|m| !m.contains("the pair's tracks there must be")).collect()
}

#[test]
fn no_mode_but_ignore_leaves_a_clearance_error_on_any_move() {
    let b = crowded();
    for mode in [Mode::Walkaround, Mode::Shove, Mode::HugPush, Mode::Stop] {
        let mut r = steer(&b, SteerOptions { mode, ..Default::default() });
        let mut arrived = 0;
        for x in 5..=35 {
            // Along the middle, then along the board edge, then onto each obstacle.
            for y in [10.0, 0.2, 7.1] {
                let c = r.move_to(p(x as f64, y));
                arrived += usize::from(c.reached);
                assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new(), "{mode:?} at {x},{y}");
            }
        }
        assert!(arrived > 3, "{mode:?}: {arrived} arrived");
    }
}

#[test]
fn walking_goes_around_stop_stops_and_push_pushes() {
    let b = crowded();
    let go = |mode| {
        let mut r = steer(&b, SteerOptions { mode, ..Default::default() });
        r.move_to(p(8.0, 10.0));
        r.fix();
        r.move_to(p(15.0, 10.0))
    };
    let walk = go(Mode::Walkaround);
    assert!(walk.reached && walk.pos.moved.is_empty());
    assert_gap(&walk);
    let stop = go(Mode::Stop);
    assert!(!stop.reached && stop.end.x < mm(12.0) && stop.end.x > mm(11.0) && !stop.blocked.is_empty(), "{:?}", stop.end);
    // An X track from pads above crosses the straight way to the target; the pair must push it.
    let mut b = board();
    for at in [p(10.0, 13.0), p(20.0, 13.0)] {
        pad(&mut b, 2, at, 0);
    }
    let way = [p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)];
    let mut obstacle = vec![];
    for w in way.windows(2) {
        obstacle.push(Id(b.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1));
        track(&mut b, 2, w[0], w[1]);
    }
    let mut r = steer(&b, SteerOptions { mode: Mode::Shove, ..Default::default() });
    let push = r.move_to(p(22.0, 10.0));
    assert!(push.reached && push.end == p(22.0, 10.0), "{:?}", push.end);
    assert_gap(&push);
    let moved: Vec<Id> = push.pos.moved.iter().flat_map(|m| m.ids()).collect();
    assert!(obstacle.iter().all(|id| moved.contains(id)), "not pushed: {:?}", push.pos.moved);
    let done = applied(&b, &push);
    let middle = obstacle[2];
    let was = b.items.iter().find(|i| i.id == middle).map(|i| &i.kind);
    let now = done.items.iter().find(|i| i.id == middle).map(|i| &i.kind);
    assert_ne!(was, now, "the obstacle's crossing piece stayed put");
    assert_eq!(breaks(&done), Vec::<String>::new());
    let through = go(Mode::Ignore);
    assert!(through.reached && !through.blocked.is_empty());
}

/// A live pair routed in stop mode names the X track in its way and leaves its geometry alone;
/// switching that same pair to shove pushes the line clear of both traces and reaches the target.
#[test]
fn a_pair_that_switches_from_stop_to_shove_pushes_the_obstacle_clear_of_both_traces() {
    fn tracks_on(b: &Board, net: u32) -> Vec<(Point, Point)> {
        let mut v: Vec<(Point, Point)> = b.items.iter().filter(|i| i.net == Some(NetId(net))).filter_map(|i| match &i.kind {
            Kind::Track { a, b, .. } => Some(if (a.x, a.y) <= (b.x, b.y) { (*a, *b) } else { (*b, *a) }),
            _ => None,
        }).collect();
        v.sort_by_key(|(a, b)| (a.x, a.y, b.x, b.y));
        v
    }
    let mut b = board();
    for at in [p(10.0, 13.0), p(20.0, 13.0)] {
        pad(&mut b, 2, at, 0);
    }
    let way = [p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)];
    for w in way.windows(2) {
        track(&mut b, 2, w[0], w[1]);
    }
    let obstacle = tracks_on(&b, 2);
    let mut r = steer(&b, SteerOptions { mode: Mode::Stop, ..Default::default() });
    r.move_to(p(8.0, 10.0));
    assert!(r.fix());
    let stopped = r.move_to(p(22.0, 10.0));
    assert!(!stopped.reached && stopped.end.x < mm(11.0) && !stopped.blocked.is_empty(), "{:?}", stopped.end);
    assert!(stopped.pos.moved.is_empty() && stopped.neg.moved.is_empty(), "{:?}", stopped.pos.moved);
    assert_eq!(tracks_on(&applied(&b, &stopped), 2), obstacle, "stop mode changed the obstacle");
    r.set_mode(Mode::Shove);
    let pushed = r.move_to(p(22.0, 10.0));
    assert!(pushed.reached && pushed.end == p(22.0, 10.0), "{:?}", pushed.blocked);
    assert_gap(&pushed);
    let done = applied(&b, &pushed);
    assert_ne!(tracks_on(&done, 2), obstacle, "shove mode left the obstacle where it was");
    for net in [0, 1] {
        let laid = tracks_on(&done, net);
        assert!(!laid.is_empty(), "trace on net {net} was not laid");
        assert!(laid.iter().any(|(a, b)| a.x.max(b.x) > mm(20.0)), "trace on net {net} stopped short of the far side of the obstacle: {laid:?}");
    }
    assert_eq!(breaks(&done), Vec::<String>::new());
}

#[test]
fn a_layer_change_drops_two_vias_and_carries_on_at_the_new_sizes() {
    let mut b = board();
    // The last pads are on the bottom, positive on the other side, as a flipped part has them.
    b.items.truncate(2);
    pad(&mut b, 0, p(37.0, 9.6), 1);
    pad(&mut b, 1, p(37.0, 10.4), 1);
    let mut r = steer(&b, SteerOptions { width: Some(mm(0.25)), ..Default::default() });
    r.move_to(p(20.0, 10.0));
    let vias = r.switch_to(Layer::Copper(1)).expect("vias");
    assert_eq!(vias[0].at.distance(vias[1].at).round() as Coord, r.via_spacing());
    assert_eq!(r.layer(), Layer::Copper(1));
    r.set_size(Some(mm(0.3)), None).expect("size");
    let c = r.move_to(p(30.0, 12.0));
    assert!(c.reached);
    r.fix();
    assert_eq!(breaks(&applied(&b, &r.proposal())), Vec::<String>::new());
    assert!(r.back() && r.back(), "the corner, then the layer change");
    assert_eq!(r.layer(), Layer::Copper(0));
    assert!(r.proposal().pos.vias.is_empty());
    // Again, and all the way: the sides change at the vias.
    r.move_to(p(20.0, 10.0));
    r.switch_to(Layer::Copper(1)).expect("vias");
    let last = r.move_to(p(37.0, 10.4));
    assert!(last.reached, "{:?}", last.blocked);
    r.fix();
    let done = applied(&b, &r.commit());
    assert_eq!(breaks(&done), Vec::<String>::new());
    assert!(coppercraft_drc::ratsnest(&done).is_empty());
}

#[test]
fn ground_vias_go_beside_the_pair_only_when_asked() {
    let b = board();
    let mut r = steer(&b, SteerOptions { ground_vias: true, ..Default::default() });
    r.move_to(p(20.0, 10.0));
    r.switch_to(Layer::Copper(1)).expect("vias");
    let c = r.commit();
    assert_eq!(c.ground.as_ref().map(|g| (g.net, g.vias.len())), Some((Some(NetId(3)), 2)));
    assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new());
}

#[test]
fn a_pair_stopped_half_way_carries_on_from_its_end() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    r.move_to(p(15.0, 13.0));
    r.fix();
    let half = applied(&b, &r.commit());
    let mut r = InteractivePair::start(&half, &PairStart::At(p(15.0, 13.0)), None, SteerOptions::default()).expect("start on the open end");
    let c = r.move_to(p(37.0, 9.6));
    assert!(c.reached);
    assert_gap(&c);
    r.fix();
    let done = applied(&half, &r.commit());
    assert_clean(&done);
    assert!(coppercraft_drc::ratsnest(&done).is_empty());
}

#[test]
fn the_pair_comes_together_where_it_is_told_and_the_loose_part_is_marked() {
    let b = board();
    let near = steer(&b, SteerOptions::default()).move_to(p(20.0, 10.0));
    let far = steer(&b, SteerOptions { gather: Some(mm(3.0)), ..Default::default() }).move_to(p(20.0, 10.0));
    let end = |c: &PairProposal| c.apart.iter().map(|s| s.a.x.max(s.b.x)).max().unwrap_or(0);
    assert!(end(&near) < mm(4.0), "{}", end(&near));
    assert_eq!(end(&far), mm(6.0));
    assert_eq!(near.numbers.apart, 0, "the short fan-in from the pads is not apart");
    assert!(far.numbers.apart > 0);
}

#[test]
fn a_typed_size_changes_from_the_last_corner_on_and_too_small_a_gap_is_refused() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    r.move_to(p(12.0, 10.0));
    r.fix();
    assert!(r.set_size(None, Some(1000)).unwrap_err().contains("wider gap"));
    r.set_size(Some(mm(0.3)), Some(mm(0.4))).expect("size");
    let c = r.move_to(p(25.0, 12.0));
    assert!(c.reached);
    assert!(c.pos.tracks.iter().any(|t| t.width == mm(0.3)) && c.pos.tracks.iter().any(|t| t.width != mm(0.3)));
    assert_eq!((c.numbers.width, c.numbers.gap), (mm(0.3), mm(0.4)));
    // The pair's own rule still reports the sizes it does not ask for; nothing else may be wrong.
    let v = breaks(&applied(&b, &c));
    assert!(v.iter().all(|m| m.starts_with("DiffPairsRouting")), "{v:#?}");
}

#[test]
fn round_corners_stay_concentric() {
    let b = board();
    let mut r = steer(&b, SteerOptions { corner: Corner::Arc45, ..Default::default() });
    r.move_to(p(10.0, 10.0));
    r.fix();
    let c = r.move_to(p(20.0, 14.0));
    assert!(c.reached && !c.pos.arcs.is_empty());
    for (a, n) in c.pos.arcs.iter().zip(&c.neg.arcs) {
        assert_eq!(a.arc.centre, n.arc.centre);
        assert!(((a.arc.radius - n.arc.radius).abs() - c.numbers.width - c.numbers.gap).abs() < 10);
    }
    assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new());
}

#[test]
fn vias_after_a_corner_are_reached_straight_on_and_the_clicks_again_give_the_same() {
    let mut b = board();
    b.items.clear();
    for (net, y) in [(0, 10.25), (1, 9.75)] {
        add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at: p(3.0, y), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(0.3)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }
    let go = |steps: usize| {
        let mut r = InteractivePair::start(&b, &PairStart::At(p(3.0, 10.25)), None, SteerOptions { width: Some(273_500), ..Default::default() }).unwrap();
        let to = |r: &mut InteractivePair, q: Point| {
            let a = r.anchor();
            (1..=steps as i64).for_each(|k| drop(r.move_to(pt(a.x + (q.x - a.x) * k / steps as i64, a.y + (q.y - a.y) * k / steps as i64))));
        };
        // The second click is straight on from the first, and counts all the same.
        for x in [10.0, 12.0] {
            to(&mut r, p(x, 14.0));
            assert!(r.fix());
        }
        assert_eq!((r.depth(), r.anchor()), (2, p(12.0, 14.0)));
        to(&mut r, p(18.0, 14.0));
        r.switch_to(Layer::Copper(1)).unwrap();
        r.placed()
    };
    let once = go(1);
    let way: Vec<Point> = once.pos.tracks.iter().chain(&once.neg.tracks).flat_map(|t| [t.a, t.b]).collect();
    assert!(way.iter().all(|q| q.x > mm(2.9) && q.x < mm(18.1) && q.y < mm(14.6)), "{way:?}");
    assert!(once.numbers.pos_length < mm(18.0), "{:?}", once.numbers);
    assert_eq!(once.pos.tracks, go(9).pos.tracks);
}

#[test]
fn two_tracks_on_their_own_into_the_last_pads_do_not_cross_the_pair_behind_them() {
    let mut alone = 0;
    for (swap, x, y) in (0..2).flat_map(|s| (0..12).flat_map(move |i| (0..7).map(move |j| (s == 1, 20.6 + 0.25 * f64::from(i), 8.5 + 0.5 * f64::from(j))))) {
        let mut b = board();
        b.items.truncate(2);
        for (net, d) in [(0, 0.3), (1, -0.3)] {
            pad(&mut b, net, p(x, y + if swap { -d } else { d }), 0);
        }
        let mut r = steer(&b, SteerOptions::default());
        r.move_to(p(20.0, 10.0));
        r.fix();
        let c = r.move_to(p(x, y + 0.3));
        r.fix();
        alone += usize::from(c.reached);
        assert_eq!(breaks(&applied(&b, &r.commit())), Vec::<String>::new(), "{swap} {x} {y}");
    }
    assert!(alone > 20, "{alone}");
}

/// Turning back over the pair's own clicked copper: the click before it carries on instead, where
/// the head used to stay behind without a word.
#[test]
fn a_pair_that_cannot_go_on_from_the_last_click_goes_on_from_the_one_before() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    for at in [p(8.0, 10.0), p(15.0, 10.0)] {
        assert!(r.move_to(at).reached && r.fix());
    }
    let back = r.move_to(p(11.0, 10.3));
    assert!(back.reached, "stuck at {:?}", back.end);
    assert!(back.pos.tracks.iter().all(|t| t.b.x < mm(11.5)), "nothing is left of the last click: {:?}", back.pos.tracks);
    assert!(r.fix());
    assert_eq!(breaks(&applied(&b, &r.placed())), Vec::<String>::new());
    assert_eq!(r.depth(), 2, "in place of the last click");
    assert!(r.back());
    // Where the pair can go on, the clicks stay.
    r.move_to(p(15.0, 10.0));
    r.fix();
    assert!(r.move_to(p(15.0, 14.0)).pos.tracks.iter().any(|t| t.b.x > mm(14.0)));
}

/// Pads too far apart for the pair to come to side by side: from close by, a track to each.
#[test]
fn the_last_pads_may_be_far_apart() {
    let mut b = board();
    b.items.truncate(2);
    for (net, y) in [(0, 13.5), (1, 6.5)] {
        pad(&mut b, net, p(37.0, y), 0);
    }
    let mut r = steer(&b, SteerOptions::default());
    r.move_to(p(33.5, 10.0));
    r.fix();
    assert!(r.move_to(p(37.0, 13.5)).reached && r.fix() && r.finished());
    assert_eq!(breaks(&applied(&b, &r.placed())), Vec::<String>::new());
}

/// Wherever the pointer goes from a corner, back over the way it came as well: no piece of no
/// length, and no corner sharper than a right angle.
#[test]
fn no_move_leaves_a_speck_or_an_acute_corner() {
    let b = board();
    let (mut bad, mut seen) = (vec![], 0);
    for (cx, cy) in [(12.0, 10.0), (15.0, 13.0), (15.02, 9.98)] {
        for i in 0..400 {
            let at = p(6.013 + f64::from(i % 20) * 0.87, 3.007 + f64::from(i / 20) * 0.71);
            let mut r = steer(&b, SteerOptions::default());
            for c in [p(8.0, 10.0), p(cx, cy)] {
                r.move_to(c);
                r.fix();
            }
            let c = r.move_to(at);
            seen += usize::from(c.reached);
            for t in [&c.pos.tracks, &c.neg.tracks] {
                bad.extend(t.iter().filter(|t| t.a.distance(t.b) < 1_000.0).map(|t| format!("speck {t:?} to {at:?}")));
                for (a, z) in t.iter().zip(&t[1..]).filter(|(a, z)| a.b == z.a) {
                    let (v, w) = (a.b - a.a, z.b - z.a);
                    if (v.dot(w) as f64) < -0.02 * v.length() * w.length() {
                        bad.push(format!("acute at {:?} to {at:?} from {cx},{cy}", a.b));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of {seen}: {:#?}", bad.len(), &bad[..bad.len().min(6)]);
    assert!(seen > 1_100, "{seen} of 1200 reached");
}

/// Right beside the vias there is no room to come together yet: nothing is shown or kept that
/// leads away from the pointer.
#[test]
fn a_head_that_gets_no_nearer_is_not_kept() {
    let b = board();
    let mut far = vec![];
    for (dx, dy) in (-6..=6).flat_map(|x| (-6..=6).map(move |y| (f64::from(x) * 0.1, f64::from(y) * 0.1))) {
        let mut r = steer(&b, SteerOptions::default());
        r.move_to(p(15.0, 10.0));
        r.switch_to(Layer::Copper(1)).expect("vias");
        let (from, to) = (r.anchor(), p(15.0 + dx, 10.0 + dy));
        let c = r.move_to(to);
        r.fix();
        if r.anchor().distance(to) > from.distance(to) || c.end != r.anchor() {
            far.push(format!("{dx:.1},{dy:.1}: {from:?} -> {:?}", r.anchor()));
        }
    }
    assert!(far.is_empty(), "{}: {:#?}", far.len(), &far[..far.len().min(5)]);
}

/// Turning back past the pads the pair came from: the outside track keeps clear of the inside one's
/// pad, where the pair used to stop dead with nothing named as in the way.
#[test]
fn a_pair_turns_back_past_its_first_pads() {
    let mut b = board();
    b.items.clear();
    for (net, y) in [(0, 10.4), (1, 9.6)] {
        let i = add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at: p(3.0, y), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(1.0, 0.6), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
        assert!(i < 2);
    }
    let (mut seen, mut stuck) = (0, vec![]);
    for (i, j, k) in (0..8).flat_map(|i| (0..16).flat_map(move |j| (0..8).map(move |k| (f64::from(i) * 0.05, f64::from(j) * 0.05, f64::from(k) * 0.1)))) {
        let mut r = steer(&b, SteerOptions::default());
        let (a, c) = (p(2.2 - i, 10.0), p(2.2 - i, 10.3 + j));
        for at in [a, c] {
            r.move_to(at);
            r.fix();
        }
        let to = c + p(1.5, 1.5 - k);
        let c = r.move_to(to);
        seen += 1;
        if !c.reached && c.blocked.is_empty() {
            stuck.push(format!("{to:?}: {:?}", c.end));
        }
    }
    assert!(stuck.is_empty(), "{} of {seen}: {:#?}", stuck.len(), &stuck[..stuck.len().min(8)]);
}

/// Whichever way out of two vias on a slant there is room for, the pair comes round to the cursor:
/// it used to stay on the vias when that was behind it, with nothing named as in the way.
#[test]
fn a_pair_comes_round_from_a_way_out_away_from_the_cursor() {
    let mut b = board();
    b.items.clear();
    for (net, at) in [(0, p(14.8, 10.2)), (1, p(15.2, 9.8))] {
        add(&mut b, net, Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: p(0.45, 0.45), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }
    for r in b.rules.iter_mut().filter(|r| matches!(r.kind(), RuleKind::Clearance)) {
        r.set("GAP", "0.1mm");
        r.set("GENERICCLEARANCE", "0.1mm");
    }
    let r = InteractivePair::start(&b, &PairStart::At(p(14.8, 10.2)), None, SteerOptions { width: Some(mm(0.15)), gap: Some(mm(0.1)), ..Default::default() }).unwrap();
    let (mut seen, mut stuck) = (0, vec![]);
    for (i, j) in (-8..=8).flat_map(|i| (-8..=8).map(move |j| (i, j))) {
        let to = p(15.0 + f64::from(i) * 0.6, 10.0 + f64::from(j) * 0.6);
        if to.distance(p(15.0, 10.0)) < 2.0e6 {
            continue;
        }
        for (out, end, reached) in r.legs(to) {
            seen += 1;
            if !reached {
                stuck.push(format!("{to:?} by {out:?}: {end:?}"));
            }
        }
    }
    assert!(stuck.is_empty() && seen > 0, "{} of {seen}: {:#?}", stuck.len(), &stuck[..stuck.len().min(8)]);
}

/// A line on the KeepOut layer is kept as far off as the rule check asks, and a rule with no gap to
/// it lets the pair cross.
#[test]
fn a_pair_keeps_off_a_line_on_the_keepout_layer() {
    let mut b = board();
    let i = add(&mut b, 0, Kind::Track { layer: Layer::KeepOut, a: p(20.0, 5.0), b: p(20.0, 15.0), width: mm(0.1) });
    let mut line = (*b.items[i]).clone();
    line.net = None;
    b.items[i] = line.into();
    let go = |b: &Board, mode| {
        let mut r = steer(b, SteerOptions { mode, ..Default::default() });
        r.move_to(p(10.0, 10.0));
        r.fix();
        r.move_to(p(30.0, 10.0))
    };
    let around = go(&b, Mode::Walkaround);
    assert!(around.reached, "{:?}", around.blocked);
    assert!(around.pos.tracks.iter().any(|t| t.a.y.max(t.b.y) > mm(15.0) || t.a.y.min(t.b.y) < mm(5.0)));
    assert_eq!(breaks(&applied(&b, &around)), Vec::<String>::new());
    assert!(!go(&b, Mode::Stop).reached);
    let mut open = coppercraft_model::rules::Rule::new(RuleKind::Clearance, "Over keepouts", 0);
    open.set_scope1("IsKeepOut");
    open.set("GAP", "0mm");
    open.set("GENERICCLEARANCE", "0mm");
    b.rules.insert(0, open);
    let across = go(&b, Mode::Stop);
    assert!(across.reached, "{:?}", across.blocked);
}

/// Round corners on an empty board, with the gap no wider than the clearance: the arcs are drawn,
/// and the commit is the copper last shown.
fn rounds_a_corner(mode: Mode) {
    let b = board();
    let mut r = steer(&b, SteerOptions { corner: Corner::Arc45, mode, ..Default::default() });
    let gap = r.min_gap(0);
    r.set_size(None, Some(gap)).expect("size");
    let at = p(20.0, 14.0);
    let shown = r.move_to(at);
    assert!(shown.reached && shown.end == at && !shown.pos.arcs.is_empty() && !shown.neg.arcs.is_empty(), "{mode:?}: {shown:?}");
    let v = breaks(&applied(&b, &shown));
    assert!(v.iter().all(|m| m.starts_with("DiffPairsRouting")), "{v:#?}");
    assert!(r.fix());
    let laid = r.commit();
    assert_eq!((laid.pos.tracks, laid.pos.arcs, laid.neg.tracks, laid.neg.arcs), (shown.pos.tracks, shown.pos.arcs, shown.neg.tracks, shown.neg.arcs));
}

#[test]
fn walkaround_rounds_a_pairs_corner() {
    rounds_a_corner(Mode::Walkaround);
}

#[test]
fn shove_rounds_a_pairs_corner() {
    rounds_a_corner(Mode::Shove);
}

#[test]
fn hug_push_rounds_a_pairs_corner() {
    rounds_a_corner(Mode::HugPush);
}

#[test]
fn stop_rounds_a_pairs_corner() {
    rounds_a_corner(Mode::Stop);
}

#[test]
fn ignore_rounds_a_pairs_corner() {
    rounds_a_corner(Mode::Ignore);
}

/// Round corners go where sharp ones do: a corner with no room for an arc stays sharp.
fn goes_around_as_far_with_arcs(mode: Mode) {
    let b = crowded();
    let reached = |corner| {
        let mut r = steer(&b, SteerOptions { corner, mode, ..Default::default() });
        (8..=35)
            .filter(|x| {
                let c = r.move_to(p(f64::from(*x), 13.0));
                assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new(), "{mode:?} {corner:?} at {x}");
                c.reached
            })
            .count()
    };
    let (sharp, round) = (reached(Corner::D45), reached(Corner::Arc45));
    assert!(round >= sharp, "{mode:?}: {round} of the places with arcs, {sharp} without");
}

/// A corner that had to stay sharp when the mode changed is kept by a click at the same place.
#[test]
fn a_click_keeps_a_corner_made_sharp_when_the_mode_changed() {
    let b = board();
    let opts = SteerOptions { mode: Mode::Ignore, corner: Corner::Arc45, arc_radius: Some(mm(4.0)), ..Default::default() };
    let mut probe = steer(&b, opts.clone());
    probe.move_to(p(25.0, 10.0));
    probe.fix();
    let shown = probe.move_to(p(25.0, 16.0));
    let (Some(pa), Some(na)) = (shown.pos.arcs.first(), shown.neg.arcs.first()) else { panic!("no arc: {shown:?}") };
    let (a, n) = (pa.arc.mid_point(), na.arc.mid_point());
    let at = pt((a.x + n.x) / 2, (a.y + n.y) / 2);
    let mut b = board();
    add(&mut b, 2, Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(0.1), mm(0.1)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(2)) }));
    let mut r = steer(&b, opts);
    r.move_to(p(25.0, 10.0));
    assert!(r.fix());
    r.move_to(p(25.0, 16.0));
    assert!(r.fix());
    r.set_mode(Mode::Walkaround);
    r.move_to(p(25.0, 16.0));
    r.fix();
    let done = applied(&b, &r.commit());
    assert_eq!(breaks(&done), Vec::<String>::new());
}

#[test]
fn walkaround_goes_as_far_with_arcs() {
    goes_around_as_far_with_arcs(Mode::Walkaround);
}

#[test]
fn shove_goes_as_far_with_arcs() {
    goes_around_as_far_with_arcs(Mode::Shove);
}

#[test]
fn hug_push_goes_as_far_with_arcs() {
    goes_around_as_far_with_arcs(Mode::HugPush);
}

/// Two 90 degree corners the same radius and two radii apart share one arc centre: an arc that
/// hits something keeps its own corner sharp, not the other one.
#[test]
fn an_arc_that_hits_keeps_its_own_corner_sharp() {
    use crate::index::{Ob, Wall};
    use crate::live_pair::Run;
    use crate::pair_lead::Lane;
    let (width, gap) = (mm(1.0), mm(1.0));
    let half = crate::pair_shape::half_pitch(width, gap) as Coord;
    let radius = half + width;
    let start = p(20.0, 5.0);
    let a = start + pt(-4 * radius, 0);
    let b = start;
    let c = start + pt(0, 2 * radius);
    let d = c + pt(-4 * radius, 0);
    let centre = start + pt(-radius, radius);
    let obstacle = Point::polar(centre, radius + half, 45.0);
    let mut board = board();
    add(&mut board, 2, Kind::Pad(Pad { name: "1".into(), at: obstacle, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(0.02), mm(0.02)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(2)) }));
    let pair = steer(&board, SteerOptions { corner: Corner::Arc45, width: Some(width), gap: Some(gap), arc_radius: Some(radius), ..Default::default() });
    let mut run = Run { layer: 0, width, gap, round: Some(radius), ends: [a, a], centre: vec![a, b, c, d], left: true, ..Default::default() };
    let skip = |_: &Ob| false;
    let walls: &[Wall] = &[];
    let lane = Lane { ix: &pair.r.ix, layer: 0, width, gap, infos: [&pair.r.infos[0], &pair.neg_infos[0]], nets: [pair.pair.pos, pair.pair.neg], skip: &skip, walls, sag: 1000, least: 0, laid: &pair.laid };
    pair.fit(&mut run, &lane);
    assert_eq!(run.sharp, vec![c]);
}

#[test]
fn a_click_between_or_just_beside_the_first_pads_starts_the_pair() {
    let b = board();
    let on_pad = steer(&b, SteerOptions::default()).proposal().starts;
    let between = InteractivePair::start(&b, &PairStart::At(p(3.0, 10.0)), None, SteerOptions::default()).expect("between the pads");
    assert_eq!(between.proposal().starts, on_pad);
    // Just outside a pad: as near as the screen tells, and the point it gives starts the pair.
    let at = crate::pair_start_near(&b, p(2.55, 10.4), mm(0.2), &|_| true).expect("beside a pad");
    let r = InteractivePair::start(&b, &PairStart::At(at), None, SteerOptions::default()).expect("start");
    assert_eq!(r.proposal().starts, on_pad);
    assert_eq!(crate::pair_start_near(&b, p(2.0, 10.4), mm(0.2), &|_| true), None, "a click well away is not a start");
    assert_eq!(crate::pair_start_near(&b, p(3.0, 10.0), mm(0.2), &|_| false), None, "nothing on a hidden layer is a start");
}

#[test]
fn a_click_on_the_outer_copper_of_a_via_belongs_to_its_pair() {
    let mut b = board();
    b.items.clear();
    b.nets.extend(["E_P", "E_N"].map(|n| Net { name: n.into() }));
    let via_at = |b: &mut Board, net: u32, at: Point, d: Coord| {
        add(b, net, Kind::Via(coppercraft_model::pcb::Via { at, diameter: d, hole: d / 2, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
    };
    via_at(&mut b, 0, p(10.0, 10.0), mm(0.6));
    via_at(&mut b, 1, p(10.0, 9.5), mm(0.6));
    via_at(&mut b, 4, p(10.4, 10.0), mm(0.2));
    via_at(&mut b, 5, p(10.4, 9.5), mm(0.2));
    let all = crate::pairs(&b);
    let layers = coppercraft_drc::world::copper_layers(&b);
    let (pair, _) = crate::pair_ends::near_pair(&b, &layers, &all, p(10.25, 10.0), None, mm(0.1) as f64, &|_| true).expect("a pair");
    assert_eq!(pair.pos, NetId(0), "the click is on the outer copper of the first pair");
}

#[test]
fn a_click_on_the_outer_copper_of_a_track_belongs_to_its_pair() {
    let mut b = board();
    b.items.clear();
    b.nets.extend(["E_P", "E_N"].map(|n| Net { name: n.into() }));
    for (net, y) in [(0, 10.0), (1, 9.1)] {
        add(&mut b, net, Kind::Track { layer: Layer::Copper(0), a: p(10.0, y), b: p(12.0, y), width: mm(0.6) });
    }
    for (net, y) in [(4, 10.2), (5, 9.3)] {
        add(&mut b, net, Kind::Via(coppercraft_model::pcb::Via { at: p(10.4, y), diameter: mm(0.2), hole: mm(0.1), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
    }
    let all = crate::pairs(&b);
    let layers = coppercraft_drc::world::copper_layers(&b);
    let (pair, _) = crate::pair_ends::near_pair(&b, &layers, &all, p(10.25, 10.2), None, mm(0.1) as f64, &|_| true).expect("a pair");
    assert_eq!(pair.pos, NetId(0), "the click is on the outer half of the first pair's track");
}

#[test]
fn a_click_between_the_last_pads_lands_both_tracks_as_the_preview_showed() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    r.move_to(p(20.0, 10.0));
    assert!(r.fix());
    let shown = r.move_to(p(37.0, 10.0));
    assert!(r.landing(), "the preview lands before the click: {shown:?}");
    assert!(r.fix() && r.finished());
    let done = applied(&b, &r.commit());
    assert_clean(&done);
    assert!(coppercraft_drc::ratsnest(&done).is_empty());
}

/// [`board`] with both tracks laid from the first pads to x = 10, `apart` between their centres.
fn half_routed(apart: f64) -> Board {
    let mut b = board();
    for (net, from, to) in [(0, 10.4, 10.0 + apart / 2.0), (1, 9.6, 10.0 - apart / 2.0)] {
        for (a, e) in [(p(3.0, from), p(4.0, from)), (p(4.0, from), p(4.0 + (from - to).abs(), to)), (p(4.0 + (from - to).abs(), to), p(10.0, to))] {
            track(&mut b, net, a, e);
        }
    }
    b
}

#[test]
fn a_half_routed_pair_carries_on_at_the_width_and_gap_it_has() {
    // 0.2 mm tracks with gaps closer than, as, and wider than the rules ask (0.254 mm).
    for apart in [0.37, 0.45, 0.7] {
        let b = half_routed(apart);
        let tip = p(10.0, 10.0 + apart / 2.0);
        let mut r = InteractivePair::start(&b, &PairStart::At(tip), None, SteerOptions::default()).expect("start");
        assert_eq!(r.size(), (mm(0.2), mm(apart - 0.2)));
        let c = r.move_to(p(20.0, 10.0));
        assert!(c.reached, "apart {apart}: {c:?}");
        assert_gap(&c);
        assert!(r.fix());
        // A gap the pair rule does not allow goes on as it was, and the check says so; nothing else is wrong.
        let (said, other): (Vec<_>, Vec<_>) = breaks(&applied(&b, &r.commit())).into_iter().partition(|m| m.starts_with("DiffPairsRouting"));
        assert_eq!(other, Vec::<String>::new(), "apart {apart}");
        assert!(!said.is_empty(), "apart {apart}");
    }
    // Closer than the clearance: the reason, not a dead preview.
    let b = half_routed(0.33);
    let e = InteractivePair::start(&b, &PairStart::At(p(10.0, 10.165)), None, SteerOptions::default()).err().expect("refused");
    assert!(e.contains("below the 0.15mm clearance"), "{e}");
}

#[test]
fn finding_open_ends_does_not_pair_every_tip() {
    let mut b = board();
    for net in [0, 1] {
        for k in 0..1000u32 {
            let x = 1.0 + f64::from(k % 100) * 0.35;
            let y = 1.0 + f64::from(k / 100) * 0.3 + f64::from(net) * 12.0;
            track(&mut b, net, p(x, y), p(x + 0.05, y));
        }
    }
    let pair = crate::pairs(&b).into_iter().find(|p| p.pos == NetId(0)).expect("the pair");
    let layers = coppercraft_drc::world::copper_layers(&b);
    crate::WORK.with(|c| c.set(0));
    let ends = crate::pair_ends::own_ends(&b, &layers, &pair);
    let work = crate::WORK.with(|c| c.get());
    assert_eq!(ends.iter().filter(|o| o.kind == 2).count(), 4000, "all track ends are open");
    assert!(work > 0 && work <= 16 * 4000, "checked {work} endpoints");
}

#[test]
fn a_click_looks_only_at_the_pairs_with_copper_near_it() {
    let mut b = board();
    // Two hundred pairs more, each with pads of its own far from the first.
    for i in 0..200u32 {
        let first = b.nets.len() as u32;
        b.nets.extend(["P", "N"].map(|side| Net { name: format!("S{i}_{side}") }));
        let x = 45.0 + f64::from(i);
        pad(&mut b, first, p(x, 10.4), 0);
        pad(&mut b, first + 1, p(x, 9.6), 0);
    }
    let all = crate::pairs(&b);
    assert_eq!(all.len(), 201);
    let seen = |at: Point| crate::pair_ends::candidates(&b, &all, at, 0.0).iter().map(|x| x.pos).collect::<Vec<_>>();
    assert_eq!(seen(p(20.0, 3.0)), Vec::<NetId>::new(), "empty board");
    // On a pad and between the two of one end: that pair alone.
    for at in [p(3.0, 10.4), p(3.0, 10.0)] {
        assert_eq!(seen(at), [NetId(0)]);
    }
}
