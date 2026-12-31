//! Dragging a track that ends on a rounded corner takes the corner along (#1230): the arc keeps its
//! radius and stays tangent to both tracks, and nothing comes loose.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Arc, Point, distance_to_segment, mm, pt};
use coppercraft_model::pcb::{self, Board, Kind, Layer, NetId};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const TOP: Layer = Layer::Copper(0);
const UM: i64 = 1_000;

fn add(s: &mut Session, net: u32, kind: Kind) -> u64 {
    let id = s.project.new_id();
    s.project.boards[0].items.push(pcb::Item { id, origin: None, net: Some(NetId(net)), kind }.into());
    id.0
}

fn track(s: &mut Session, net: u32, a: (f64, f64), b: (f64, f64)) -> u64 {
    line(s, net, at(a), at(b))
}

fn line(s: &mut Session, net: u32, a: Point, b: Point) -> u64 {
    add(s, net, Kind::Track { layer: TOP, a, b, width: mm(0.2) })
}

fn at((x, y): (f64, f64)) -> Point {
    pt(mm(x), mm(y))
}

fn board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Corners"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-30mm", "-30mm"], "b": ["30mm", "30mm"]})).unwrap();
    s.project.boards[0].nets = ["D+", "D-", "GND"].map(|n| pcb::Net { name: n.into() }).to_vec();
    s
}

/// Tracks through `pts` (millimetres) on `net` with a tangent arc in each corner, of these `radii` (the last one goes for the rest); the ids
/// of the tracks and arcs, in order.
fn route(s: &mut Session, net: u32, pts: &[(f64, f64)], radii: &[f64]) -> Vec<u64> {
    let mut ids = vec![];
    let mut from = at(pts[0]);
    for (k, w) in pts.windows(3).enumerate() {
        let r = radii[k.min(radii.len() - 1)];
        let way = |a: (f64, f64), b: (f64, f64)| {
            let l = (b.0 - a.0).hypot(b.1 - a.1);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        };
        let (u, v) = (way(w[0], w[1]), way(w[1], w[2]));
        let turn = (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1);
        let t = r * (turn.abs() / 2.0).tan();
        let side = turn.signum();
        let p = (w[1].0 - u.0 * t, w[1].1 - u.1 * t);
        let arc = Arc { centre: at((p.0 - u.1 * r * side, p.1 + u.0 * r * side)), radius: mm(r), start: (-u.0 * side).atan2(u.1 * side).to_degrees(), sweep: turn.to_degrees() };
        ids.push(line(s, net, from, arc.start_point()));
        ids.push(add(s, net, Kind::Arc { layer: TOP, arc, width: mm(0.2) }));
        from = arc.end_point();
    }
    ids.push(line(s, net, from, at(pts[pts.len() - 1])));
    ids
}

fn kind(s: &Session, id: u64) -> Kind {
    s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap_or_else(|| panic!("no item {id}")).kind.clone()
}

fn arc(s: &Session, id: u64) -> Arc {
    if let Kind::Arc { arc, .. } = kind(s, id) { arc } else { panic!("{id} is no arc") }
}

fn ends(s: &Session, id: u64) -> [Point; 2] {
    if let Kind::Track { a, b, .. } = kind(s, id) { [a, b] } else { panic!("{id} is no track") }
}

/// The two ends of each track and arc of `net`, each with the way the copper goes on past it and how
/// well that is known (a sine).
type End = (Point, (f64, f64), f64);
fn pieces(b: &Board, net: u32) -> Vec<(u64, [End; 2])> {
    let way = |deg: f64| (deg.to_radians().cos(), deg.to_radians().sin());
    b.items.iter().filter(|i| i.net == Some(NetId(net))).filter_map(|i| Some((i.id.0, match &i.kind {
        Kind::Track { a, b, .. } => {
            let l = a.distance(*b);
            let d = ((b.x - a.x) as f64 / l, (b.y - a.y) as f64 / l);
            [(*a, (-d.0, -d.1), 6.0 / l), (*b, d, 6.0 / l)]
        }
        Kind::Arc { arc, .. } => {
            let turn = 90.0 * arc.sweep.signum();
            [(arc.start_point(), way(arc.start - turn), 0.0), (arc.end_point(), way(arc.end_angle() + turn), 0.0)]
        }
        _ => return None,
    }))).collect()
}

/// How many ends of `net` meet no other, and where the copper turns at a joint of two.
fn joints(b: &Board, net: u32) -> (Vec<Point>, Vec<Point>) {
    let all = pieces(b, net);
    let near = |p: Point, q: Point| (p.x - q.x).abs() <= 3 && (p.y - q.y).abs() <= 3;
    let (mut loose, mut kinks) = (vec![], vec![]);
    for (i, (_, two)) in all.iter().enumerate() {
        for (p, way, known) in two {
            let met: Vec<_> = all.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, o)| &o.1).filter(|o| near(o.0, *p)).collect();
            match met[..] {
                [] if all.iter().any(|(j, o)| *j != all[i].0 && matches!(b.items.iter().find(|x| x.id.0 == *j).unwrap().kind, Kind::Track { .. }) && distance_to_segment(*p, o[0].0, o[1].0) < 3.0) => {}
                [] => loose.push(*p),
                [(_, o, theirs)] => {
                    let (sine, cosine) = ((way.0 * o.1 - way.1 * o.0).abs(), way.0 * o.0 + way.1 * o.1);
                    if cosine > 0.0 || sine > 0.002 + known + theirs {
                        kinks.push(*p);
                    }
                }
                _ => {}
            }
        }
    }
    loose.sort_by_key(|p| (p.x, p.y));
    (loose, kinks)
}

/// The rule check's messages about copper that is too close, shorted or not joined.
pub(super) fn faults(s: &Session) -> BTreeSet<String> {
    use coppercraft_drc::Kind as K;
    coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| matches!(v.kind, K::Clearance | K::Short | K::Unrouted)).map(|v| v.message).collect()
}

fn args(id: u64, d: (i64, i64), mode: &str) -> Value {
    json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": d.0, "dy": d.1, "mode": mode})
}

/// Drag `id`; the live drag shows the same board, one undo takes it back and every net in `nets`
/// stays joined and smooth. The drag is left done.
fn smooth(s: &mut Session, id: u64, d: (i64, i64), mode: &str, nets: &[u32]) -> Value {
    let was = s.project.boards.clone();
    let shown = s.preview("pcb.drag", args(id, d, mode)).unwrap();
    let r = s.run("pcb.drag", args(id, d, mode)).unwrap();
    assert_eq!(shown.boards[0].items, s.project.boards[0].items, "{d:?} {mode}: the live drag is another one");
    let done = s.project.boards.clone();
    if done != was {
        s.undo();
        assert_eq!(s.project.boards, was, "one undo step");
        s.run("pcb.drag", args(id, d, mode)).unwrap();
    }
    for &net in nets {
        let (loose, kinks) = joints(&done[0], net);
        assert_eq!(loose.len(), joints(&was[0], net).0.len(), "{d:?} {mode}: something came loose: {r}");
        assert!(kinks.is_empty(), "{d:?} {mode}: not smooth at {kinks:?}: {r}");
    }
    r
}

/// The straight tracks of net 0 that stand across the run, from the first to the last.
fn legs(s: &Session, way: (f64, f64)) -> Vec<u64> {
    let l = way.0.hypot(way.1);
    let along = |p: Point| (p.x as f64 * way.0 + p.y as f64 * way.1) / l;
    let mut all: Vec<_> = s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(0))).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((i.id.0, a, b)) } else { None }).collect();
    all.retain(|(_, a, b)| (along(*a) - along(*b)).abs() < 10.0 && a.distance(*b) > 10_000.0);
    all.sort_by(|p, q| along(p.1).total_cmp(&along(q.1)));
    all.iter().map(|l| l.0).collect()
}

#[test]
fn any_leg_of_a_length_matching_bump_takes_its_corners_along() {
    let mut moved = 0;
    for way in [(20.0, 0.0), (14.0, 14.0), (17.0, 9.0)] {
        for (spacing, high, more) in [("1mm", "2mm", 5.0), ("0.4mm", "1.5mm", 8.0)] {
            let mut s = board();
            track(&mut s, 0, (-way.0 / 2.0, -way.1 / 2.0), (way.0 / 2.0, way.1 / 2.0));
            let target = coppercraft_drc::net_length(&s.project.boards[0], NetId(0)) + mm(more);
            s.run("pcb.route.tune_length", json!({"net": "D+", "target": target, "spacing": spacing, "amplitude": high})).unwrap();
            assert!(joints(&s.project.boards[0], 0).1.is_empty());
            let legs = legs(&s, way);
            assert!(legs.len() >= 4, "{way:?} {spacing}: {} legs", legs.len());
            let saved = s.project.clone();
            for id in [legs[0], legs[legs.len() / 2], legs[legs.len() - 1]] {
                for by in [60, -150, 5_000, -5_000] {
                    for mode in ["ignore", "stop", "shove"] {
                        let l = way.0.hypot(way.1);
                        let d = ((way.0 / l * (by * UM) as f64) as i64, (way.1 / l * (by * UM) as f64) as i64);
                        let was = ends(&s, id);
                        let r = smooth(&mut s, id, d, mode, &[0]);
                        moved += usize::from(ends(&s, id)[0].distance(was[0]) > 20_000.0);
                        if by.abs() == 60 {
                            assert_eq!(r["moved"], 1, "{r}");
                        }
                        assert!(faults(&s).is_empty(), "{way:?} {spacing} {by} {mode}: {:?}", faults(&s));
                        s.project = saved.clone();
                    }
                }
            }
        }
    }
    assert!(moved > 180, "only {moved} of 216 moved");
}

#[test]
fn any_leg_of_a_bump_with_a_flat_top_does_too() {
    let pts = [(-6.0, 0.0), (-3.0, 0.0), (-3.0, 2.0), (-1.0, 2.0), (-1.0, 0.0), (1.0, 0.0), (1.0, 2.0), (3.0, 2.0), (3.0, 0.0), (6.0, 0.0)];
    for pick in [2, 6, 10, 14] {
        for by in [500, -500, 3_000, -3_000] {
            for mode in ["ignore", "stop", "shove"] {
                let mut s = board();
                let ids = route(&mut s, 0, &pts, &[0.4]);
                let r = smooth(&mut s, ids[pick], (by * UM, 0), mode, &[0]);
                assert_eq!((r["moved"].clone(), r["note"].is_null()), (json!(1), by.abs() == 500), "{pick} {by} {mode}: {r}");
                assert_eq!(s.project.boards[0].items.len(), ids.len());
                assert!(faults(&s).is_empty(), "{pick} {by} {mode}: {:?}", faults(&s));
            }
        }
    }
}

#[test]
fn a_corner_keeps_its_radius_and_its_id() {
    // Along, up, and along again.
    for (d, pts) in [
        ((700, 0), [(-10.0, 0.0), (0.0, 0.0), (0.0, 6.0), (10.0, 6.0)]),
        ((-700, 0), [(-10.0, 0.0), (0.0, 0.0), (0.0, 6.0), (10.0, 6.0)]),
        ((700, -700), [(-10.0, 0.0), (0.0, 0.0), (6.0, 6.0), (16.0, 6.0)]),
        ((0, 900), [(-6.0, -6.0), (0.0, 0.0), (6.0, 0.0), (6.0, 9.0)]),
    ] {
        for mode in ["ignore", "stop", "shove"] {
            let mut s = board();
            let ids = route(&mut s, 0, &pts, &[0.8]);
            let was = [arc(&s, ids[1]), arc(&s, ids[3])];
            let r = smooth(&mut s, ids[2], (d.0 * UM, d.1 * UM), mode, &[0]);
            assert_eq!((r["moved"].clone(), r["tracks_added"].clone(), r["note"].clone()), (json!(1), json!(0), Value::Null), "{r}");
            assert_eq!(s.project.boards[0].items.len(), 5);
            for (id, was) in [(ids[1], was[0]), (ids[3], was[1])] {
                let now = arc(&s, id);
                assert_eq!((now.radius, now.start, now.sweep), (was.radius, was.start, was.sweep));
                assert!(now.centre != was.centre);
            }
        }
    }
}

#[test]
fn a_track_rounded_at_one_end_only() {
    for d in [500, -500, 2_000] {
        let mut s = board();
        let ids = route(&mut s, 0, &[(-10.0, 0.0), (0.0, 0.0), (0.0, 6.0)], &[0.8]);
        track(&mut s, 0, (0.0, 6.0), (10.0, 6.0));
        s.run("pcb.drag", args(ids[2], (d * UM, 0), "stop")).unwrap();
        assert_eq!(arc(&s, ids[1]).centre, at((-0.8, 0.8)) + pt(d * UM, 0));
        assert_eq!(joints(&s.project.boards[0], 0).0.len(), 2);
        assert_eq!(s.project.boards[0].items.len(), 4, "the sharp corner follows too");
    }
}

#[test]
fn a_corner_gets_smaller_before_it_stops_the_drag() {
    // The track beyond the corner is used up; then the dragged track itself.
    for (pts, pick, d, corner) in [
        (vec![(-3.0, 0.0), (0.0, 0.0), (0.0, 6.0)], 2, (-20, 0), 1),
        (vec![(-3.0, 0.0), (0.0, 0.0), (3.0, 3.0), (3.0, 9.0)], 2, (20, -20), 3),
        (vec![(-3.0, 9.0), (0.0, 0.0), (3.0, 0.0), (6.0, 9.0)], 2, (0, -20), 1),
        (vec![(-9.0, 9.0), (0.0, 0.0), (3.0, 0.0), (12.0, 9.0)], 2, (0, 20), 1),
        (vec![(9.0, 9.0), (0.0, 0.0), (3.0, 0.0), (-6.0, 9.0)], 2, (0, 20), 1),
    ] {
        for mode in ["ignore", "stop", "shove"] {
            let mut s = board();
            let ids = route(&mut s, 0, &pts, &[0.4]);
            let before = ends(&s, ids[pick]);
            let r = smooth(&mut s, ids[pick], (d.0 * 1_000 * UM, d.1 * 1_000 * UM), mode, &[0]);
            assert_eq!(r["moved"], 1, "{r}");
            assert!(ends(&s, ids[pick])[0].distance(before[0]) > 100_000.0, "{pts:?}");
            let radius = arc(&s, ids[corner]).radius;
            assert!((150_000..=400_000).contains(&radius), "{radius}");
            if r["note"].is_string() {
                assert!(radius < 151_000, "{pts:?}: it stopped at {radius}: {r}");
            }
        }
    }
}

#[test]
fn a_round_top_gets_a_flat_piece_or_a_smaller_turn() {
    for d in [300, -300, -5_000] {
        let mut s = board();
        // Up, half a turn and down.
        let turn = Arc { centre: at((0.5, 5.0)), radius: mm(0.5), start: 180.0, sweep: -180.0 };
        track(&mut s, 0, (-6.0, 0.0), (0.0, 0.0));
        let up = track(&mut s, 0, (0.0, 0.0), (0.0, 5.0));
        let top = add(&mut s, 0, Kind::Arc { layer: TOP, arc: turn, width: mm(0.2) });
        let down = track(&mut s, 0, (1.0, 5.0), (1.0, 0.0));
        s.run("pcb.drag", args(down, (d * UM, 0), "ignore")).unwrap();
        let b = &s.project.boards[0];
        assert_eq!(joints(b, 0).0.len(), 2);
        let high = b.items.iter().filter_map(|i| if let Kind::Arc { arc, .. } = &i.kind { Some(arc.bbox().max.y) } else { None }).max();
        assert!((high.unwrap() - mm(5.5)).abs() <= 2, "the top stays level: {high:?}");
        assert_eq!(ends(&s, up)[0], at((0.0, 0.0)));
        let now = arc(&s, top);
        match d {
            300 => assert_eq!((now.radius, now.sweep, b.items.len()), (mm(0.5), -90.0, 6)),
            -300 => assert_eq!((now.radius, now.sweep, b.items.len()), (mm(0.35), -180.0, 4)),
            _ => assert!((150_000..150_100).contains(&now.radius), "{}", now.radius),
        }
    }
}

#[test]
fn an_arc_that_is_joined_to_more_or_not_tangent_stays() {
    for what in ["tee at the track", "tee beyond", "tee on the arc", "via", "pad", "kink"] {
        for d in [600, -600] {
            let mut s = board();
            let ids = route(&mut s, 0, &[(-10.0, 0.0), (0.0, 0.0), (0.0, 6.0)], &[0.8]);
            let corner = arc(&s, ids[1]);
            match what {
                "tee at the track" => _ = line(&mut s, 0, corner.end_point(), at((5.0, 0.8))),
                "tee beyond" => _ = line(&mut s, 0, corner.start_point(), at((-0.8, -5.0))),
                "tee on the arc" => _ = line(&mut s, 0, corner.mid_point(), at((5.0, -5.0))),
                "via" => _ = s.run("pcb.place.via", json!({"board": 0, "at": [corner.mid_point().x, corner.mid_point().y], "diameter": "0.6mm", "hole": "0.3mm", "net": "D+"})).unwrap(),
                "pad" => _ = s.run("pcb.place.pad", json!({"board": 0, "at": [corner.start_point().x, corner.start_point().y], "size": ["0.3mm", "0.3mm"], "name": "1", "net": "D+"})).unwrap(),
                _ => {
                    let track = s.project.boards[0].items.iter_mut().find(|i| i.id.0 == ids[0]).unwrap();
                    if let Kind::Track { a, .. } = &mut track.kind { *a = at((-10.0, 3.0)) }
                }
            }
            let (loose, before) = (joints(&s.project.boards[0], 0).0, faults(&s));
            s.run("pcb.drag", args(ids[2], (d * UM, 0), "ignore")).unwrap();
            assert_eq!(arc(&s, ids[1]), corner, "{what} {d}");
            assert_eq!(faults(&s), before, "{what} {d}");
            assert!(joints(&s.project.boards[0], 0).0.len() <= loose.len(), "{what} {d}");
        }
    }
}

#[test]
fn a_branch_or_pad_on_the_track_beyond_is_never_left_behind() {
    for what in ["branch", "pad"] {
        let mut s = board();
        let ids = route(&mut s, 0, &[(-10.0, 0.0), (0.0, 0.0), (0.0, 6.0)], &[0.8]);
        if what == "branch" {
            track(&mut s, 0, (-4.0, 0.0), (-4.0, -5.0));
        } else {
            s.run("pcb.place.pad", json!({"board": 0, "at": ["-4mm", 0], "size": ["0.3mm", "0.3mm"], "name": "1", "net": "D+"})).unwrap();
        }
        let r = smooth(&mut s, ids[2], (-8_000 * UM, 0), "ignore", &[0]);
        assert_eq!(faults(&s), BTreeSet::new(), "{what}: {r}");
        let x = ends(&s, ids[2])[0].x;
        assert!(x > mm(-4.0) && x < mm(-3.0), "{what}: {x}");
        assert!(r["note"].as_str().unwrap().starts_with("stopped short"), "{r}");
    }
}

/// Rounding never takes a branch so far off the slanted track beyond a corner that the next drag
/// does not see it.
#[test]
fn a_branch_on_a_slanted_track_stays_on_it() {
    let mut moved = 0;
    for k in 0..200_i64 {
        let mut s = board();
        let ids = route(&mut s, 1, &[(-9.0 + 0.0013 * k as f64, -4.0 - 0.0037 * k as f64), (5.0, 3.0), (6.0, -7.0)], &[0.6]);
        let [far, near] = ends(&s, ids[0]);
        let part = 0.2 + 0.003 * k as f64;
        let on = far + pt(((near.x - far.x) as f64 * part).round() as i64, ((near.y - far.y) as f64 * part).round() as i64);
        line(&mut s, 1, on, on + pt(-mm(3.0), mm(5.0)));
        for by in 0..12 {
            let r = s.run("pcb.drag", args(ids[2], (if by % 2 == 0 { -1 } else { 1 } * (70_003 + 1_777 * by + k), 0), "ignore")).unwrap();
            moved += usize::from(r["round_corners"] == true);
            let [a, b] = ends(&s, ids[0]);
            let end = arc(&s, ids[1]).start_point();
            assert!((b.x - end.x).abs().max((b.y - end.y).abs()) <= 1, "{k} {by}: {b:?} {end:?}");
            assert!(distance_to_segment(on, a, b) < 1.0, "{k} {by}: {} off", distance_to_segment(on, a, b));
        }
        let loose = joints(&s.project.boards[0], 1).0.len();
        s.run("pcb.drag", args(ids[0], (-400_000, 800_000), "ignore")).unwrap();
        assert_eq!(joints(&s.project.boards[0], 1).0.len(), loose, "{k}");
    }
    assert!(moved > 2_000, "only {moved} moved");
}

#[test]
fn a_moved_corner_keeps_clear_of_other_copper() {
    // Only the arc comes near it: a via of another net in the way of the bend.
    let via = |s: &mut Session, net: &str| s.run("pcb.place.via", json!({"board": 0, "at": ["1.2mm", "0.4mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": net})).unwrap();
    let mut s = board();
    let ids = route(&mut s, 0, &[(-10.0, 0.0), (0.0, 0.0), (0.0, 6.0)], &[2.0]);
    via(&mut s, "GND");
    let r = smooth(&mut s, ids[2], (3_000 * UM, 0), "stop", &[0]);
    assert!(r["note"].as_str().unwrap().contains("is in the way"), "{r}");
    assert_eq!(faults(&s), BTreeSet::new());
    let mut s = board();
    let ids = route(&mut s, 0, &[(-10.0, 0.0), (0.0, 0.0), (0.0, 6.0)], &[2.0]);
    via(&mut s, "GND");
    let r = smooth(&mut s, ids[2], (1_500 * UM, 0), "shove", &[0]);
    assert_eq!(r["pushed"], 1, "{r}");
    assert_eq!(arc(&s, ids[1]).centre, at((-0.5, 2.0)));
    assert_eq!(faults(&s), BTreeSet::new());
}

#[test]
fn both_halves_of_a_pair_take_their_corners_along() {
    for bump in [false, true] {
        for d in [500, -500, 1_500] {
            for mode in ["ignore", "stop", "shove"] {
                let mut s = board();
                s.project.boards[0].pairs.push(pcb::DiffPair { name: "D".into(), positive: "D+".into(), negative: "D-".into() });
                let p = route(&mut s, 0, &[(-9.0, -9.0), (-9.0, 0.0), (9.0, 0.0), (9.0, 9.0)], &[1.0]);
                // About the same centres; with a bump out of the straight part.
                let n = if bump {
                    let first = route(&mut s, 1, &[(-8.6, -9.0), (-8.6, -0.4), (0.0, -0.4)], &[0.6]);
                    let more = [(0.0, -0.4), (0.0, -1.4), (1.0, -1.4), (1.0, -0.4)];
                    for w in more.windows(2) {
                        track(&mut s, 1, w[0], w[1]);
                    }
                    route(&mut s, 1, &[(1.0, -0.4), (9.4, -0.4), (9.4, 9.0)], &[1.4]);
                    first
                } else {
                    route(&mut s, 1, &[(-8.6, -9.0), (-8.6, -0.4), (9.4, -0.4), (9.4, 9.0)], &[0.6, 1.4])
                };
                let loose = [0, 1].map(|net| joints(&s.project.boards[0], net).0);
                let kinks = [0, 1].map(|net| joints(&s.project.boards[0], net).1.len());
                let r = s.run("pcb.drag", args(p[2], (0, d * UM), mode)).unwrap();
                assert_eq!((r["pair"].clone(), r["note"].clone()), (json!("D"), Value::Null), "{bump} {d} {mode}: {r}");
                assert_eq!([0, 1].map(|net| joints(&s.project.boards[0], net).0), loose, "{bump} {d} {mode}");
                assert_eq!([0, 1].map(|net| joints(&s.project.boards[0], net).1.len()), kinks, "{bump} {d} {mode}: {r}");
                assert_eq!(arc(&s, p[1]).centre, at((-8.0, -1.0)) + pt(0, d * UM));
                assert_eq!(arc(&s, n[1]).centre, at((-8.0, -1.0)) + pt(0, d * UM));
            }
        }
    }
}

/// Many drags one after the other, of any leg and then of any track: the first keep the net smooth,
/// and none ever opens it.
#[test]
fn drags_one_after_another_never_open_the_net() {
    let seeds = std::env::var("DRAG_SEEDS").ok().and_then(|n| n.parse().ok()).unwrap_or(12_u64);
    let mut moved = 0;
    for seed in 1..=seeds {
        let mut rng = seed;
        let mut next = |n: u64| {
            rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (rng >> 33) % n
        };
        let mut s = board();
        let way = [(20.0, 0.0), (14.0, 14.0), (17.0, 9.0)][next(3) as usize];
        track(&mut s, 0, (-way.0 / 2.0, -way.1 / 2.0), (way.0 / 2.0, way.1 / 2.0));
        for side in [-0.5, 0.5] {
            s.run("pcb.place.pad", json!({"board": 0, "at": [mm(way.0 * side), mm(way.1 * side)], "size": ["0.3mm", "0.3mm"], "name": "1", "net": "D+"})).unwrap();
        }
        s.run("pcb.route.tune_length", json!({"net": "D+", "target": "32mm", "amplitude": "2mm", "spacing": format!("{}um", 400 + next(600))})).unwrap();
        assert!(!legs(&s, way).is_empty(), "seed {seed}");
        for step in 0..60 {
            let legs = legs(&s, way);
            let any: Vec<u64> = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Track { a, b, .. } if a.distance(b) > 10_000.0)).map(|i| i.id.0).collect();
            let from = if step < 30 { &legs } else { &any };
            let id = from[next(from.len() as u64) as usize];
            let l = f64::hypot(way.0, way.1);
            let mut by = |most: u64| (next(2 * most) as f64 - most as f64) * 1_000.0 / l;
            let (along, across) = (by(1_000), if step < 30 { 0.0 } else { by(1_000) });
            let d = ((way.0 * along - way.1 * across) as i64, (way.1 * along + way.0 * across) as i64);
            let mode = ["ignore", "stop", "shove"][next(3) as usize];
            let Ok(r) = s.run("pcb.drag", args(id, d, mode)) else { continue };
            moved += usize::from(r["moved"] == 1);
            let open = coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::Unrouted).count();
            assert_eq!(open, 0, "seed {seed} step {step}: {r}");
            let (loose, kinks) = joints(&s.project.boards[0], 0);
            if step < 30 {
                assert_eq!(loose.len(), 2, "seed {seed} step {step}: {r}");
                assert!(kinks.is_empty(), "seed {seed} step {step}: {kinks:?} {r}");
            }
        }
    }
    assert!(moved > 40 * seeds as usize, "only {moved} moved");
}
