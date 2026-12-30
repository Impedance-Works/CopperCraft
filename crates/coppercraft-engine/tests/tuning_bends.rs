//! Moving, growing and deleting a length tuning pattern that goes round a bend.

use super::tuning_patterns::{MM, board, faults, joined, line, listed, pad, session};
use super::tuning_redraw::{At, bent, import, lane, near, set};
use coppercraft_engine::Session;
use coppercraft_model::Id;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{Board, Kind};
use coppercraft_model::tuning::{Lane, TuningCorners, ends};
use coppercraft_route::{Corners, PatternOptions, Style, TuneOptions};
use serde_json::json;

/// The run of lane `k`, corner by corner, in micrometres.
fn run(s: &Session, k: usize) -> Vec<(i64, i64)> {
    let base = &board(s).tunings[0].lanes[k].base;
    let um = |p: coppercraft_model::geom::Point| (p.x / 1000, p.y / 1000);
    base.windows(2).for_each(|w| assert_eq!(w[0].b, w[1].a, "{base:?}"));
    std::iter::once(um(base[0].a)).chain(base.iter().map(|b| um(b.b))).collect()
}

/// Where the copper of pattern `id` that is off its run is.
fn off_run(s: &Session, id: u64) -> Vec<(i64, i64)> {
    let b = board(s);
    let t = b.tuning(Id(id)).unwrap();
    let points = t.lanes.iter().flat_map(|l| b.lane_items(l)).filter_map(|i| ends(&i.kind)).flat_map(|(p, q)| [p, q]);
    points.filter(|p| p.y.abs() > 100_000 && (p.x - 10 * MM).abs() > 100_000).map(|p| (p.x, p.y)).collect()
}

fn clean(s: &mut Session) {
    let f = faults(s);
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn either_end_moves_along_its_part() {
    let (mut s, id) = bent(22 * MM);
    let (len, _) = set(&mut s, id, json!({"target": "26mm", "from": ["5mm", 0]}));
    assert!(near(len, 26 * MM), "{len}");
    assert_eq!(run(&s, 0), [(5_000, 0), (10_000, 0), (10_000, 10_000)]);
    assert!(off_run(&s, id).iter().all(|p| p.0 >= 5 * MM), "no bump before the start");
    clean(&mut s);
    // The other end, and the start back out over the track it left.
    let (len, _) = set(&mut s, id, json!({"from": ["1mm", 0], "to": ["10mm", "7mm"]}));
    assert!(near(len, 26 * MM), "{len}");
    assert_eq!(run(&s, 0), [(1_000, 0), (10_000, 0), (10_000, 7_000)]);
    assert!(off_run(&s, id).iter().all(|p| p.1 <= 7 * MM), "no bump after the end");
    clean(&mut s);
    let l = &listed(&mut s)[0];
    assert_eq!((&l["from"], &l["to"], &l["bends"]), (&json!([MM, 0]), &json!([10 * MM, 7 * MM]), &json!([[10 * MM, 0]])));
    // The track outside it is in one piece at either end, so the net has the pattern and two tracks.
    let plain = board(&s).items.iter().filter(|i| matches!(i.kind, Kind::Track { .. }) && board(&s).tuning_of(i.id).is_none()).count();
    assert_eq!(plain, 2);
}

#[test]
fn a_run_can_leave_the_bend_out() {
    for (ask, left) in [
        (json!({"from": ["10mm", "2mm"]}), [(10_000, 2_000), (10_000, 10_000)]),
        // The points in the other order, and beside the track.
        (json!({"from": ["8mm", "0.3mm"], "to": ["1mm", "-0.2mm"]}), [(1_000, 0), (8_000, 0)]),
        // What is left of the first part is shorter than the track is wide.
        (json!({"from": ["9.9mm", 0]}), [(10_000, 0), (10_000, 10_000)]),
    ] {
        let (mut s, id) = bent(22 * MM);
        let mut a = ask.clone();
        a["target"] = json!("23mm");
        let (len, _) = set(&mut s, id, a);
        assert!(near(len, 23 * MM), "{ask}: {len}");
        assert_eq!(run(&s, 0), left, "{ask}");
        assert_eq!(listed(&mut s)[0]["bends"], json!([]));
        clean(&mut s);
    }
}

#[test]
fn a_run_with_no_length_is_refused() {
    let (mut s, id) = bent(22 * MM);
    let was = board(&s).clone();
    let e = s.run("pcb.tuning.set", json!({"id": id, "from": ["10mm", "4mm"], "to": ["10mm", "4mm"]})).unwrap_err().to_string();
    assert!(e.contains("leave no run"), "{e}");
    assert!(*board(&s) == was);
}

/// A pair round a corner, the outer track 0.4 mm outside; the second one drawn the other way when
/// `turned`.
fn pair(turned: bool) -> (Session, u64) {
    let mut s = session();
    let lanes: Vec<Lane> = [("D+", 0.0), ("D-", 0.4)].map(|(n, d)| {
        let mut run: [At; 3] = [(0.0, -d), (10.0 + d, -d), (10.0 + d, 10.0)];
        if turned && d > 0.0 {
            run.reverse();
        }
        lane(&mut s, n, &run, &run)
    }).into();
    s.run("pcb.diff_pair.set", json!({"name": "D", "positive": "D+", "negative": "D-"})).unwrap();
    let id = import(&mut s, lanes, 20 * MM, 400_000);
    (s, id)
}

#[test]
fn both_tracks_of_a_pair_are_cut_at_the_same_place() {
    for turned in [false, true] {
        let (mut s, id) = pair(turned);
        let (len, _) = set(&mut s, id, json!({"target": "24mm", "from": ["2mm", 0], "to": ["10mm", "8mm"]}));
        assert!(near(len, 24 * MM), "{len}");
        let mut other = run(&s, 1);
        if turned {
            other.reverse();
        }
        assert_eq!((run(&s, 0), other), (vec![(2_000, 0), (10_000, 0), (10_000, 8_000)], vec![(2_000, -400), (10_400, -400), (10_400, 8_000)]));
        clean(&mut s);
        // Only the second part: each track from its own corner.
        let (len, _) = set(&mut s, id, json!({"target": "22mm", "from": ["10mm", 0], "to": ["10mm", "10mm"]}));
        assert!(near(len, 22 * MM), "{len}");
        let mut other = run(&s, 1);
        if turned {
            other.reverse();
        }
        assert_eq!((run(&s, 0), other), (vec![(10_000, 0), (10_000, 10_000)], vec![(10_400, -400), (10_400, 10_000)]));
        clean(&mut s);
    }
}

/// 40 mm round a corner, of which the pattern has `near` on either side of the corner.
fn long(near: f64) -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 20.0);
    line(&mut s, "A", (0.0, 0.0), (20.0 - near, 0.0));
    line(&mut s, "A", (20.0, near), (20.0, 20.0));
    let members = [((20.0 - near, 0.0), (20.0, 0.0)), ((20.0, 0.0), (20.0, near))].map(|(a, b)| Id(line(&mut s, "A", a, b))).to_vec();
    let base = members.iter().filter_map(|m| ends(&board(&s).items.iter().find(|i| i.id == *m)?.kind)).map(|(a, b)| coppercraft_model::tuning::Straight { a, b, width: 200_000 }).collect();
    let id = import(&mut s, vec![Lane { base, members }], 40 * MM, 400_000);
    (s, id)
}

#[test]
fn a_pattern_round_a_bend_grows_when_it_needs_more_room() {
    let (mut s, id) = long(5.0);
    // What fits on the run it has stays on that.
    let (len, _) = set(&mut s, id, json!({"target": "44mm"}));
    assert!(near(len, 44 * MM), "{len}");
    assert_eq!(run(&s, 0), [(15_000, 0), (20_000, 0), (20_000, 5_000)]);
    let (len, _) = set(&mut s, id, json!({"target": "80mm"}));
    assert!(near(len, 80 * MM), "{len}");
    let r = run(&s, 0);
    assert!(r.len() == 3 && r[1] == (20_000, 0) && (r[0].0 < 15_000 || r[2].1 > 5_000), "{r:?}");
    assert!(r[0].0 >= 0 && r[0].0 <= 15_000 && r[2].1 >= 5_000 && r[2].1 <= 20_000, "{r:?}");
    clean(&mut s);
}

#[test]
fn deleting_it_names_every_straight_track_and_undo_brings_it_back() {
    let (mut s, id) = long(5.0);
    set(&mut s, id, json!({"target": "44mm"}));
    let was = board(&s).clone();
    let r = s.run("pcb.tuning.delete", json!({"id": id})).unwrap();
    let mut left: Vec<_> = board(&s).items.iter().filter(|i| matches!(i.kind, Kind::Track { .. })).collect();
    left.sort_by_key(|i| ends(&i.kind).unwrap().1.y);
    assert_eq!(r["tracks"], json!(left.iter().map(|i| i.id.0).collect::<Vec<_>>()));
    let lines: Vec<_> = left.iter().filter_map(|i| ends(&i.kind)).map(|(a, b)| (a.x, a.y, b.x, b.y)).collect();
    assert_eq!(lines, [(0, 0, 20 * MM, 0), (20 * MM, 0, 20 * MM, 20 * MM)]);
    s.undo();
    assert!(*board(&s) == was);
    joined(board(&s), id);
}

/// The track before a pattern can be nearer to other copper than the rules let, as it leaves a
/// small pad. That is no reason to refuse new bumps further on.
#[test]
fn a_tight_place_on_the_track_before_it_refuses_nothing() {
    for bend in [true, false] {
        let (mut s, id) = long(5.0);
        if !bend {
            let b = &mut s.project.boards[0];
            b.tunings[0].lanes[0].base.truncate(1);
            b.tunings[0].lanes[0].members.truncate(1);
        }
        line(&mut s, "B", (2.0, 0.25), (4.0, 0.25));
        let was = faults(&mut s).len();
        assert!(was > 0);
        let (len, _) = set(&mut s, id, json!({"target": "42mm"}));
        assert!(near(len, 42 * MM), "{bend}: {len}");
        assert_eq!(faults(&mut s).len(), was, "{bend}");
    }
}

/// The sides of the bumps of `lane` on each straight part of its run, in order along it: one
/// run of +1 or -1 for each stretch of copper off the run, alternating when bumps alternate sides.
fn bump_sides(b: &Board, lane: &Lane) -> Vec<Vec<i8>> {
    let part = |a: Point, e: Point, p: Point| {
        let (dx, dy) = ((e.x - a.x) as f64, (e.y - a.y) as f64);
        let (px, py) = ((p.x - a.x) as f64, (p.y - a.y) as f64);
        let len2 = (dx * dx + dy * dy).max(1.0);
        let along = (px * dx + py * dy) / len2.sqrt();
        let t = ((px * dx + py * dy) / len2).clamp(0.0, 1.0);
        (along, (px - t * dx).hypot(py - t * dy), dx * py - dy * px)
    };
    let mut by_part: Vec<Vec<(f64, i8)>> = vec![vec![]; lane.base.len()];
    for item in b.lane_items(lane) {
        let points: Vec<Point> = match &item.kind {
            Kind::Track { a, b, .. } => vec![*a, *b],
            Kind::Arc { arc, .. } => arc.flatten(500),
            _ => vec![],
        };
        for p in points {
            let (k, (along, away, side)) = lane.base.iter().map(|s| part(s.a, s.b, p)).enumerate().min_by(|a, b| a.1.1.total_cmp(&b.1.1)).unwrap();
            if away > 50_000.0 {
                by_part[k].push((along, if side > 0.0 { 1 } else { -1 }));
            }
        }
    }
    by_part.into_iter().map(|mut v| {
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut sides: Vec<i8> = vec![];
        for (_, side) in v {
            if sides.last() != Some(&side) {
                sides.push(side);
            }
        }
        sides
    }).collect()
}

#[test]
fn a_single_side_sawtooth_round_a_45_degree_bend_keeps_its_length_and_undoes() {
    for (corners, has_arcs) in [("mitered_arcs", true), ("mitered_lines", false)] {
        let mut s = session();
        let run = [(0.0, 0.0), (10.0, 0.0), (20.0, 10.0)];
        let l = lane(&mut s, "A", &run, &run);
        let id = import(&mut s, vec![l], 29 * MM, 400_000);
        let before = board(&s).clone();
        let r = s.run("pcb.tuning.set", json!({
            "id": id, "target": "29mm", "style": "sawtooth", "corners": corners, "miter": 40.0,
            "single_side": true, "amplitude": "1.4mm", "space": "0.8mm",
        })).unwrap_or_else(|e| panic!("{corners}: {e}"));
        assert_eq!(r["redrawn"], json!(true), "{corners}: {r}");
        let p = &r["pattern"];
        assert_eq!((&p["style"], &p["corners"], &p["single_side"], &p["bends"]), (&json!("sawtooth"), &json!(corners), &json!(true), &json!([[10 * MM, 0]])), "{corners}: {r}");
        let first = p["length"].as_i64().unwrap();
        assert!(near(first, 29 * MM) && r["short"].as_i64().unwrap() < 1000, "{corners}: {r}");
        joined(board(&s), id);
        clean(&mut s);
        let b = board(&s);
        let t = &b.tunings[0];
        assert_eq!(t.lanes[0].base.len(), 2, "{corners}");
        assert_eq!(b.lane_items(&t.lanes[0]).any(|i| matches!(i.kind, Kind::Arc { .. })), has_arcs, "{corners}");
        let sides = bump_sides(b, &t.lanes[0]);
        assert!(sides.iter().all(|x| x.len() == 1), "{corners}: {sides:?}");

        let drawn = board(&s).clone();
        let items = drawn.items.clone();
        let r = s.run("pcb.tuning.set", json!({"id": id, "miter": 10.0})).unwrap_or_else(|e| panic!("{corners} miter: {e}"));
        assert_eq!(r["redrawn"], json!(true), "{corners}: {r}");
        let second = r["pattern"]["length"].as_i64().unwrap();
        assert!(near(second, first) && near(second, 29 * MM), "{corners}: {first} to {second}");
        assert_eq!(board(&s).tunings[0].settings.miter, 10.0, "{corners}");
        assert!(board(&s).items != items, "{corners}: cut corners did not change");
        joined(board(&s), id);
        clean(&mut s);
        let b = board(&s);
        let sides = bump_sides(b, &b.tunings[0].lanes[0]);
        assert!(sides.iter().all(|x| x.len() == 1), "{corners}: {sides:?}");

        assert!(s.undo().is_some(), "{corners}");
        assert_eq!(*board(&s), drawn, "{corners}");
        assert!(s.undo().is_some(), "{corners}");
        assert_eq!(*board(&s), before, "{corners}");
    }
}

#[test]
fn sawtooth_single_side_switches_between_one_side_and_alternating() {
    for corners in ["rounded", "square"] {
        let mut s = session();
        pad(&mut s, "a", "A", 0.0, 0.0);
        pad(&mut s, "b", "A", 40.0, 0.0);
        line(&mut s, "A", (0.0, 0.0), (40.0, 0.0));
        let r = s.run("pcb.route.tune_length", json!({
            "net": "A", "target": "50mm", "amplitude": "1.4mm", "spacing": "0.8mm",
            "style": "sawtooth", "corners": corners,
        })).unwrap_or_else(|e| panic!("{corners}: {e}"));
        let id = r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{corners}: {r}"));
        assert!(near(r["tuned"][0]["after"].as_i64().unwrap(), 50 * MM) && r["tuned"][0]["short"].as_i64().unwrap() < 1000, "{corners}: {r}");
        let l = listed(&mut s);
        assert_eq!((&l[0]["style"], &l[0]["single_side"]), (&json!("sawtooth"), &json!(true)), "{corners}: {l:?}");
        let fresh = board(&s).clone();
        joined(&fresh, id);
        clean(&mut s);
        let sides = bump_sides(&fresh, &fresh.tunings[0].lanes[0]);
        assert!(sides.iter().all(|x| x.len() == 1), "{corners}: {sides:?}");

        let r = s.run("pcb.tuning.set", json!({"id": id, "single_side": false})).unwrap_or_else(|e| panic!("{corners} alternating: {e}"));
        assert_eq!(r["redrawn"], json!(true), "{corners}: {r}");
        let p = &r["pattern"];
        assert_eq!((&p["style"], &p["single_side"]), (&json!("sawtooth"), &json!(false)), "{corners}: {r}");
        let len = p["length"].as_i64().unwrap();
        assert!(near(len, 50 * MM) && r["short"].as_i64().unwrap() < 1000, "{corners}: {r}");
        joined(board(&s), id);
        clean(&mut s);
        let alt = board(&s).clone();
        let sides = bump_sides(&alt, &alt.tunings[0].lanes[0]);
        assert!(sides.iter().all(|x| x.len() >= 4 && x.windows(2).all(|w| w[0] != w[1])), "{corners}: {sides:?}");

        let r = s.run("pcb.tuning.set", json!({"id": id, "single_side": true})).unwrap_or_else(|e| panic!("{corners} single: {e}"));
        assert_eq!(r["redrawn"], json!(true), "{corners}: {r}");
        let p = &r["pattern"];
        assert_eq!((&p["style"], &p["single_side"]), (&json!("sawtooth"), &json!(true)), "{corners}: {r}");
        let len = p["length"].as_i64().unwrap();
        assert!(near(len, 50 * MM) && r["short"].as_i64().unwrap() < 1000, "{corners}: {r}");
        joined(board(&s), id);
        clean(&mut s);
        let single = board(&s).clone();
        let sides = bump_sides(&single, &single.tunings[0].lanes[0]);
        assert!(sides.iter().all(|x| x.len() == 1), "{corners}: {sides:?}");

        assert!(s.undo().is_some(), "{corners}");
        assert_eq!(*board(&s), alt, "{corners}");
        assert!(s.undo().is_some(), "{corners}");
        assert_eq!(*board(&s), fresh, "{corners}");
    }
}

#[test]
fn a_new_sawtooth_takes_both_sides_and_miter_and_preview_matches() {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 40.0, 0.0);
    let track = line(&mut s, "A", (0.0, 0.0), (40.0, 0.0));
    let before = board(&s).clone();
    let net = before.net("A").unwrap();
    let target = 50 * MM;
    let preview = coppercraft_route::tune_length_with(
        &before,
        net,
        &TuneOptions { target, amplitude: Some(1_400_000), spacing: Some(800_000), style: Style::Sawtooth, corners: Corners::Lines, along: None },
        &PatternOptions { single_side: false, corners: TuningCorners::MiteredLines, miter: 25.0 },
    ).unwrap_or_else(|e| panic!("preview: {e}"));
    assert!(near(preview.after, target), "preview {}", preview.after);
    assert_eq!(preview.replace.len(), 1);
    let (id, path) = &preview.replace[0];
    assert_eq!(*id, Id(track));
    assert_eq!((path[0].start(), path[path.len() - 1].end()), (pt(0, 0), pt(40 * MM, 0)));

    let r = s.run("pcb.route.tune_length", json!({
        "net": "A", "target": "50mm", "amplitude": "1.4mm", "spacing": "0.8mm",
        "style": "sawtooth", "corners": "mitered_lines", "miter": 25.0, "single_side": false,
    })).unwrap_or_else(|e| panic!("{e}"));
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    assert!(near(r["tuned"][0]["after"].as_i64().unwrap(), preview.after), "{r}");
    let l = listed(&mut s);
    let p = &l[0];
    assert_eq!((&p["style"], &p["corners"], &p["single_side"], &p["miter"]), (&json!("sawtooth"), &json!("mitered_lines"), &json!(false), &json!(25.0)), "{p}");
    assert!(near(p["length"].as_i64().unwrap(), target), "{p}");
    joined(board(&s), id);
    clean(&mut s);
    let b = board(&s);
    let sides = bump_sides(b, &b.tunings[0].lanes[0]);
    assert!(sides.iter().all(|x| x.len() >= 4 && x.windows(2).all(|w| w[0] != w[1])), "{sides:?}");
    let copper: Vec<(Point, Point)> = b.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| match &i.kind {
        Kind::Track { a, b, .. } => Some((*a, *b)),
        Kind::Arc { arc, .. } => Some((arc.start_point(), arc.end_point())),
        _ => None,
    }).collect();
    assert!(copper.iter().any(|(a, _)| *a == pt(0, 0)) && copper.iter().any(|(_, e)| *e == pt(40 * MM, 0)), "{copper:?}");
    assert!(copper.iter().flat_map(|(a, b)| [*a, *b]).all(|q| (0..=40 * MM).contains(&q.x)), "an end moved");
    assert!(s.undo().is_some());
    assert_eq!(*board(&s), before);
}

#[test]
fn a_new_pattern_keeps_old_defaults_and_refuses_a_miter_out_of_range() {
    for bad in [-0.5, 50.5, 100.0] {
        let mut s = session();
        pad(&mut s, "a", "A", 0.0, 0.0);
        pad(&mut s, "b", "A", 20.0, 0.0);
        line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
        let before = board(&s).clone();
        let e = s.run("pcb.route.tune_length", json!({"net": "A", "target": "26mm", "miter": bad})).unwrap_err().to_string();
        assert!(e.contains("miter") && e.contains("0 to 50"), "{bad}: {e}");
        assert_eq!(*board(&s), before, "{bad}");
        assert!(listed(&mut s).is_empty(), "{bad}");
    }
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 0.0);
    line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
    s.run("pcb.route.tune_length", json!({
        "net": "A", "target": "26mm", "amplitude": "0.8mm", "spacing": "0.4mm",
        "style": "sawtooth", "corners": "mitered_lines",
    })).unwrap();
    let t = &board(&s).tunings[0].settings;
    assert_eq!((t.single_side, t.miter, t.corners), (true, 50.0, TuningCorners::MiteredLines));
    let sides = bump_sides(board(&s), &board(&s).tunings[0].lanes[0]);
    assert!(sides.iter().all(|x| x.len() == 1), "{sides:?}");
    for miter in [0.0, 50.0] {
        let mut s = session();
        pad(&mut s, "a", "A", 0.0, 0.0);
        pad(&mut s, "b", "A", 20.0, 0.0);
        line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
        s.run("pcb.route.tune_length", json!({
            "net": "A", "target": "26mm", "amplitude": "0.8mm", "spacing": "0.4mm",
            "style": "sawtooth", "corners": "mitered_lines", "miter": miter,
        })).unwrap_or_else(|e| panic!("{miter}: {e}"));
        assert_eq!(board(&s).tunings[0].settings.miter, miter);
        clean(&mut s);
    }
}

/// Two routed tracks of one net meeting at a 45 degree bend, and the first track's id.
fn bend_tracks() -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 10.0);
    let first = line(&mut s, "A", (0.0, 0.0), (10.0, 0.0));
    line(&mut s, "A", (10.0, 0.0), (20.0, 10.0));
    (s, first)
}

#[test]
fn a_new_single_side_sawtooth_spans_a_45_degree_bend_and_undoes() {
    let (mut s, first) = bend_tracks();
    let before = board(&s).clone();
    let r = s.run("pcb.route.tune_length", json!({
        "board": 0, "item": first, "from": ["2mm", 0], "to": ["18mm", "8mm"], "target": "28mm",
        "amplitude": "1.2mm", "spacing": "0.6mm", "style": "sawtooth", "corners": "mitered_lines",
        "miter": 30.0, "single_side": true,
    })).unwrap_or_else(|e| panic!("{e}"));
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    assert_eq!(r["tuned"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(near(r["tuned"][0]["after"].as_i64().unwrap(), 28 * MM) && r["tuned"][0]["short"].as_i64().unwrap() < 1000, "{r}");
    let l = listed(&mut s);
    assert_eq!(l.len(), 1, "{l:?}");
    let p = &l[0];
    assert_eq!((&p["style"], &p["corners"], &p["single_side"], &p["miter"]), (&json!("sawtooth"), &json!("mitered_lines"), &json!(true), &json!(30.0)), "{p}");
    assert_eq!((&p["from"], &p["to"], &p["bends"]), (&json!([2 * MM, 0]), &json!([18 * MM, 8 * MM]), &json!([[10 * MM, 0]])), "{p}");
    assert_eq!((&p["target"], &p["on_target"]), (&json!(28 * MM), &json!(true)), "{p}");
    joined(board(&s), id);
    clean(&mut s);
    let b = board(&s);
    let t = &b.tunings[0];
    assert_eq!(t.lanes[0].base.len(), 2, "one segmented base across the bend");
    let sides = bump_sides(b, &t.lanes[0]);
    assert!(sides.len() == 2 && sides.iter().all(|x| x.len() == 1), "{sides:?}");

    let drawn = board(&s).clone();
    let r = s.run("pcb.tuning.set", json!({"id": id, "miter": 10.0})).unwrap_or_else(|e| panic!("edit: {e}"));
    assert_eq!(r["redrawn"], json!(true), "{r}");
    assert_eq!((&r["pattern"]["bends"], &r["pattern"]["on_target"]), (&json!([[10 * MM, 0]]), &json!(true)), "{r}");
    joined(board(&s), id);
    clean(&mut s);
    let sides = bump_sides(board(&s), &board(&s).tunings[0].lanes[0]);
    assert!(sides.len() == 2 && sides.iter().all(|x| x.len() == 1), "{sides:?}");
    assert!(s.undo().is_some());
    assert_eq!(*board(&s), drawn);
    assert!(s.undo().is_some());
    assert_eq!(*board(&s), before);
}

#[test]
fn editing_a_tuned_45_degree_bend_stays_drc_clean_and_undoes_one_step() {
    let (mut s, first) = bend_tracks();
    let before = board(&s).clone();
    let drc = |s: &mut Session| -> Vec<String> {
        let r = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
        let listed = r["violations"].as_array().unwrap();
        assert_eq!(r["count"].as_u64().unwrap() as usize, listed.len(), "{r}");
        listed.iter().map(|v| v["message"].as_str().unwrap().to_string()).collect()
    };
    let baseline = drc(&mut s);
    let no_new = |now: &[String], at: &str| {
        let new: Vec<&str> = now.iter().filter(|m| !baseline.contains(*m)).map(|m| m.as_str()).collect();
        assert!(new.is_empty(), "{at}: new DRC violations {new:?} (before {baseline:?})");
    };

    let r = s.run("pcb.route.tune_length", json!({
        "board": 0, "item": first, "from": ["2mm", 0], "to": ["18mm", "8mm"], "target": "28mm",
        "amplitude": "1.2mm", "spacing": "0.6mm", "style": "sawtooth", "corners": "mitered_lines",
        "miter": 30.0, "single_side": true,
    })).unwrap_or_else(|e| panic!("{e}"));
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    let created = board(&s).clone();
    let loose_ends = |s: &Session| -> Vec<Point> {
        let b = board(s);
        let t = b.tuning(Id(id)).unwrap();
        let points: Vec<Point> = t.lanes.iter().flat_map(|l| b.lane_items(l)).filter_map(|i| ends(&i.kind)).flat_map(|(p, q)| [p, q]).collect();
        let near = |p: Point| points.iter().filter(|q| p.distance(**q) <= 4.0).count();
        let mut out: Vec<Point> = points.iter().copied().filter(|p| near(*p) == 1).collect();
        out.sort_by_key(|p| (p.x, p.y));
        out
    };
    let want_ends = vec![pt(2 * MM, 0), pt(18 * MM, 8 * MM)];
    let after_create = drc(&mut s);
    no_new(&after_create, "create");
    assert_eq!(loose_ends(&s), want_ends, "endpoints moved when creating the pattern");
    assert_eq!(run(&s, 0), [(2_000, 0), (10_000, 0), (18_000, 8_000)]);
    joined(board(&s), id);

    let r = s.run("pcb.tuning.set", json!({"id": id, "miter": 10.0})).unwrap_or_else(|e| panic!("edit: {e}"));
    assert_eq!(r["redrawn"], json!(true), "{r}");
    let edited = board(&s).clone();
    assert!(edited != created, "the edit changed nothing");
    let after_edit = drc(&mut s);
    no_new(&after_edit, "edit");
    assert_eq!(loose_ends(&s), want_ends, "endpoints moved when editing the pattern");
    assert_eq!(run(&s, 0), [(2_000, 0), (10_000, 0), (18_000, 8_000)]);
    joined(board(&s), id);

    assert!(s.undo().is_some(), "editing the pattern is one undo step");
    assert_eq!(*board(&s), created, "one undo does not return to the created pattern");
    let after_undo = drc(&mut s);
    no_new(&after_undo, "undo edit");
    assert_eq!(loose_ends(&s), want_ends, "endpoints moved when undoing the edit");
    assert_eq!(run(&s, 0), [(2_000, 0), (10_000, 0), (18_000, 8_000)]);
    joined(board(&s), id);

    assert!(s.undo().is_some(), "creating the pattern is one undo step");
    assert_eq!(*board(&s), before);
    no_new(&drc(&mut s), "undo create");
}

#[test]
fn a_run_across_a_bend_refuses_ambiguity_layers_pads_and_collisions_without_changes() {
    // A branch meets the joint: the run is not unbranched.
    let (mut s, first) = bend_tracks();
    line(&mut s, "A", (10.0, 0.0), (10.0, 4.0));
    let before = board(&s).clone();
    let ask = json!({"item": first, "from": ["2mm", 0], "to": ["18mm", "8mm"], "target": "28mm", "amplitude": "1.2mm", "spacing": "0.6mm", "style": "sawtooth"});
    let e = s.run("pcb.route.tune_length", ask.clone()).unwrap_err().to_string();
    assert!(e.contains("ambiguous"), "{e}");
    assert_eq!(*board(&s), before);
    // A point exactly at the joint is on two tracks.
    let (mut s, first) = bend_tracks();
    let before = board(&s).clone();
    let mut at_joint = ask.clone();
    at_joint["item"] = json!(first);
    at_joint["from"] = json!(["10mm", 0]);
    let e = s.run("pcb.route.tune_length", at_joint).unwrap_err().to_string();
    assert!(e.contains("ambiguous"), "{e}");
    assert_eq!(*board(&s), before);
    // A pad at the joint.
    let (mut s, first) = bend_tracks();
    pad(&mut s, "j", "A", 10.0, 0.0);
    let before = board(&s).clone();
    let mut padded = ask.clone();
    padded["item"] = json!(first);
    let e = s.run("pcb.route.tune_length", padded).unwrap_err().to_string();
    assert!(e.contains("pad") && e.contains("joint"), "{e}");
    assert_eq!(*board(&s), before);
    // A layer change at the bend.
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 10.0);
    let first = line(&mut s, "A", (0.0, 0.0), (10.0, 0.0));
    s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["10mm", "0mm"], ["20mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    let before = board(&s).clone();
    let mut layered = ask.clone();
    layered["item"] = json!(first);
    let e = s.run("pcb.route.tune_length", layered).unwrap_err().to_string();
    assert!(e.contains("layer"), "{e}");
    assert_eq!(*board(&s), before);
    // Other copper on the side the bumps would take.
    let (mut s, first) = bend_tracks();
    line(&mut s, "B", (0.0, 0.4), (10.0, 0.4));
    line(&mut s, "B", (9.717, 0.283), (19.717, 10.283));
    let before = board(&s).clone();
    let mut blocked = ask;
    blocked["item"] = json!(first);
    blocked["side"] = json!("left");
    let e = s.run("pcb.route.tune_length", blocked).unwrap_err().to_string();
    assert!(e.contains("room"), "{e}");
    assert_eq!(*board(&s), before);
}

#[test]
fn a_straight_selection_ending_at_a_simple_joint_keeps_straight_tuning() {
    let (mut s, first) = bend_tracks();
    let r = s.run("pcb.route.tune_length", json!({
        "board": 0, "item": first, "from": ["2mm", 0], "to": ["10mm", 0], "target": "27mm",
        "amplitude": "1.2mm", "spacing": "0.6mm", "style": "sawtooth", "corners": "mitered_lines",
        "miter": 30.0, "single_side": true, "side": "right",
    })).unwrap_or_else(|e| panic!("straight selection ending at a joint: {e}"));
    assert_eq!(r["tuned"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["tuned"][0]["changed"], json!([first]), "{r}");
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    let l = listed(&mut s);
    assert_eq!(l.len(), 1, "{l:?}");
    assert_eq!(l[0]["bends"], json!([]), "{l:?}");
    assert_eq!(board(&s).tunings[0].lanes[0].base.len(), 1, "straight, not across the bend");
    joined(board(&s), id);
    clean(&mut s);
}

#[test]
fn a_run_between_disconnected_or_branched_tracks_is_refused_without_changes() {
    let ask = |first: u64, to: &str| json!({
        "item": first, "from": ["2mm", 0], "to": [to, 0], "target": "60mm",
        "amplitude": "1.2mm", "spacing": "0.6mm", "style": "sawtooth",
    });
    // A branch at the clicked track's joint, and a separate track of the same net it cannot reach.
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 40.0, 0.0);
    let first = line(&mut s, "A", (0.0, 0.0), (10.0, 0.0));
    line(&mut s, "A", (10.0, 0.0), (20.0, 0.0));
    line(&mut s, "A", (10.0, 0.0), (10.0, 10.0));
    line(&mut s, "A", (30.0, 0.0), (40.0, 0.0));
    let before = board(&s).clone();
    let e = s.run("pcb.route.tune_length", ask(first, "35mm")).unwrap_err().to_string();
    assert!(e.contains("ambiguous") && e.contains("branch") && e.contains("no unbranched"), "{e}");
    assert_eq!(*board(&s), before);
    assert!(listed(&mut s).is_empty());
    // Disconnected, with a branch on the far component: refused cleanly before any change.
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    let first = line(&mut s, "A", (0.0, 0.0), (10.0, 0.0));
    line(&mut s, "A", (30.0, 0.0), (40.0, 0.0));
    line(&mut s, "A", (30.0, 0.0), (30.0, 10.0));
    let before = board(&s).clone();
    let e = s.run("pcb.route.tune_length", ask(first, "35mm")).unwrap_err().to_string();
    assert!(e.contains("no unbranched"), "{e}");
    assert_eq!(*board(&s), before);
    assert!(listed(&mut s).is_empty());
}
