//! The folded trombone: on a straight track, as a pair, restyled, and round 45 degree bends.

use crate::tuning_patterns::{MM, board, faults, joined, line, listed, pad, session};
use coppercraft_engine::Session;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Board, Kind};
use serde_json::{Value, json};

const TARGET: i64 = 80 * MM;

fn near(a: i64, b: i64) -> bool {
    (a - b).abs() < 1000
}

/// A 20 by 20 mm route with two 45 degree bends, and its first track.
fn bent_route() -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 20.0);
    let first = line(&mut s, "A", (0.0, 0.0), (10.0, 0.0));
    line(&mut s, "A", (10.0, 0.0), (20.0, 10.0));
    line(&mut s, "A", (20.0, 10.0), (20.0, 20.0));
    (s, first)
}

fn tune(s: &mut Session, first: u64, corners: &str, miter: f64) -> Value {
    s.run("pcb.route.tune_length", json!({
        "board": 0, "item": first, "from": [0, 0], "to": [20 * MM, 20 * MM], "target": "80mm",
        "amplitude": "1.8mm", "spacing": "0.6mm", "style": "trombone",
        "corners": corners, "miter": miter, "single_side": true,
    })).unwrap_or_else(|e| panic!("{corners}: {e}"))
}

fn pattern(r: &Value) -> u64 {
    r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"))
}

fn clean(s: &mut Session, said: &str) {
    let f = faults(s);
    assert!(f.is_empty(), "{said}: {f:?}");
}

/// How many copper points stand off each straight piece of the pattern's base.
fn off_line_counts(b: &Board) -> Vec<usize> {
    let lane = &b.tunings[0].lanes[0];
    let away = |a: Point, e: Point, p: Point| {
        let (dx, dy) = ((e.x - a.x) as f64, (e.y - a.y) as f64);
        let (px, py) = ((p.x - a.x) as f64, (p.y - a.y) as f64);
        let len2 = (dx * dx + dy * dy).max(1.0);
        let t = ((px * dx + py * dy) / len2).clamp(0.0, 1.0);
        (px - t * dx).hypot(py - t * dy)
    };
    let mut counts = vec![0usize; lane.base.len()];
    for item in b.lane_items(lane) {
        let points: Vec<Point> = match &item.kind {
            Kind::Track { a, b, .. } => vec![*a, *b],
            Kind::Arc { arc, .. } => arc.flatten(500),
            _ => vec![],
        };
        for p in points {
            let (k, d) = lane.base.iter().enumerate().map(|(k, s)| (k, away(s.a, s.b, p))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            if d > 50_000.0 {
                counts[k] += 1;
            }
        }
    }
    counts
}

fn arc_radii(b: &Board) -> Vec<i64> {
    let lane = &b.tunings[0].lanes[0];
    b.lane_items(lane).filter_map(|i| if let Kind::Arc { arc, .. } = &i.kind { Some(arc.radius) } else { None }).collect()
}

#[test]
fn trombone_round_multi_segment_45_bends_is_on_target_clear_and_has_a_bump_on_each_part() {
    let (mut s, first) = bent_route();
    let r = tune(&mut s, first, "rounded", 50.0);
    assert_eq!(r["tuned"].as_array().map(Vec::len), Some(1), "{r}");
    let done = &r["tuned"][0];
    assert!(near(done["after"].as_i64().unwrap(), TARGET) && done["short"].as_i64().unwrap() < 1000, "{r}");
    let id = pattern(&r);
    let l = listed(&mut s);
    assert_eq!(l.len(), 1, "{l:?}");
    let p = &l[0];
    assert_eq!((&p["style"], &p["corners"], &p["miter"], &p["single_side"]), (&json!("trombone"), &json!("rounded"), &json!(50.0), &json!(true)), "{p}");
    assert_eq!((&p["from"], &p["to"], &p["bends"]), (&json!([0, 0]), &json!([20 * MM, 20 * MM]), &json!([[10 * MM, 0], [20 * MM, 10 * MM]])), "{p}");
    assert_eq!((&p["target"], &p["on_target"]), (&json!(TARGET), &json!(true)), "{p}");
    joined(board(&s), id);
    clean(&mut s, "rounded trombone");
    let b = board(&s);
    assert_eq!(b.tunings[0].lanes[0].base.len(), 3, "one segmented base across both bends");
    let counts = off_line_counts(b);
    assert_eq!(counts.len(), 3);
    assert!(counts.iter().all(|&n| n > 0), "every straight part has its trombone: {counts:?}");
    assert!(!arc_radii(b).is_empty(), "rounded trombone corners are arcs");
}

#[test]
fn trombone_mitered_arcs_round_multi_segment_bends_are_cut_back_clear_and_undo() {
    let (mut rounded_session, first) = bent_route();
    tune(&mut rounded_session, first, "rounded", 50.0);
    let rounded_arcs = arc_radii(board(&rounded_session));
    assert!(!rounded_arcs.is_empty(), "rounded trombone corners are arcs");

    let (mut s, first) = bent_route();
    let before = board(&s).clone();
    let r = tune(&mut s, first, "mitered_arcs", 40.0);
    let id = pattern(&r);
    let l = listed(&mut s);
    assert_eq!(l.len(), 1, "{l:?}");
    let p = &l[0];
    assert_eq!((&p["style"], &p["corners"], &p["miter"]), (&json!("trombone"), &json!("mitered_arcs"), &json!(40.0)), "{p}");
    assert_eq!((&p["on_target"], &p["bends"]), (&json!(true), &json!([[10 * MM, 0], [20 * MM, 10 * MM]])), "{p}");
    assert!(near(p["length"].as_i64().unwrap(), TARGET) && p["short"].as_i64().unwrap() < 1000, "{p}");
    joined(board(&s), id);
    clean(&mut s, "mitered arcs trombone");
    let mitered = arc_radii(board(&s));
    assert!(!mitered.is_empty(), "mitered arcs are still arcs");
    let mitered_max = *mitered.iter().max().unwrap();
    let rounded_max = *rounded_arcs.iter().max().unwrap();
    assert!(mitered_max < rounded_max, "miter 40 is smaller than rounded: {mitered_max} and {rounded_max}");
    assert_eq!(board(&s).tunings[0].lanes[0].base.len(), 3, "one segmented base across both bends");
    let counts = off_line_counts(board(&s));
    assert!(counts.iter().all(|&n| n > 0), "every straight part has its trombone: {counts:?}");

    let drawn = board(&s).clone();
    let r = s.run("pcb.tuning.set", json!({"id": id, "miter": 20.0})).unwrap_or_else(|e| panic!("miter 20: {e}"));
    assert_eq!(r["redrawn"], json!(true), "{r}");
    assert_eq!(r["pattern"]["corners"], json!("mitered_arcs"), "{r}");
    assert!(near(r["pattern"]["length"].as_i64().unwrap(), TARGET) && r["short"].as_i64().unwrap() < 1000, "{r}");
    joined(board(&s), id);
    clean(&mut s, "mitered arcs miter 20");
    let cut = arc_radii(board(&s));
    assert!(!cut.is_empty(), "miter 20 arcs are still arcs");
    assert!(*cut.iter().max().unwrap() < mitered_max, "miter 20 is cut back from miter 40: {cut:?}");

    assert!(s.undo().is_some(), "undo miter edit");
    assert_eq!(*board(&s), drawn, "miter edit undone");
    assert!(s.undo().is_some(), "undo placement");
    assert_eq!(*board(&s), before, "placement undone");
}

/// A 30 mm track A, or the pair D, with the given straight trombone put on it by hand.
fn folded(pair: bool, target: &str, more: Value) -> (Session, u64) {
    let mut s = session();
    let mut first = 0;
    let nets: &[(&str, f64)] = if pair { &[("D+", 0.0), ("D-", -0.4)] } else { &[("A", 0.0)] };
    for &(net, y) in nets {
        pad(&mut s, "a", net, 0.0, y);
        pad(&mut s, "b", net, 30.0, y);
        let id = line(&mut s, net, (0.0, y), (30.0, y));
        first = if first == 0 { id } else { first };
    }
    let mut params = json!({"item": first, "style": "trombone", "target": target});
    for (k, v) in more.as_object().into_iter().flatten() {
        params[k] = v.clone();
    }
    if pair {
        params["pair"] = json!("D");
    }
    let r = s.run("pcb.route.tune_length", params).unwrap_or_else(|e| panic!("pair {pair}: {e}"));
    let id = pattern(&r);
    (s, id)
}

/// The heights of the runs of lane `k` (its long tracks along x), lowest first.
fn runs(s: &Session, k: usize) -> Vec<i64> {
    let b = board(s);
    let mut ys: Vec<i64> = b.lane_items(&b.tunings[0].lanes[k]).filter_map(|i| match i.kind {
        Kind::Track { a, b, .. } if a.y == b.y && (a.x - b.x).abs() >= MM && a.x.min(b.x) > MM / 2 && a.x.max(b.x) < 29 * MM + MM / 2 => Some(a.y),
        _ => None,
    }).collect();
    ys.sort_unstable();
    ys.dedup();
    ys
}

#[test]
fn a_trombone_folds_into_an_odd_number_of_runs_a_space_apart_and_ends_on_the_target() {
    for pair in [false, true] {
        for corners in ["rounded", "45", "mitered_arcs", "square"] {
            let (mut s, _) = folded(pair, "50mm", json!({"spacing": "0.4mm", "corners": corners}));
            let what = format!("pair {pair} {corners}");
            let p = listed(&mut s)[0].clone();
            assert!(p["difference"].as_i64().unwrap().abs() < 1000, "{what}: {p}");
            assert_eq!(p["single_side"], json!(false), "{what}");
            for k in 0..if pair { 2 } else { 1 } {
                let ys = runs(&s, k);
                assert!(ys.len() >= 3, "{what}: {ys:?}");
                assert!(ys.windows(2).all(|w| w[1] - w[0] >= MM * 6 / 10 - 2), "{what}: runs closer than the space: {ys:?}");
            }
            assert!(runs(&s, 0).iter().any(|y| *y > MM / 2) && runs(&s, 0).iter().any(|y| *y < -MM / 2), "{what}: both sides");
            clean(&mut s, &what);
        }
    }
}

#[test]
fn a_trombone_too_small_to_fold_is_refused_with_the_least_it_adds() {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 30.0, 0.0);
    let id = line(&mut s, "A", (0.0, 0.0), (30.0, 0.0));
    let copper = board(&s).items.clone();
    let e = s.run("pcb.route.tune_length", json!({"item": id, "style": "trombone", "target": "30.3mm"})).unwrap_err().to_string();
    assert!(e.contains("a trombone here adds at least") && e.contains("accordion or a sawtooth"), "{e}");
    assert_eq!(board(&s).items, copper);
}

#[test]
fn one_side_keeps_a_trombone_there_and_restyling_goes_both_ways() {
    let (mut s, id) = folded(false, "45mm", json!({"single_side": true, "side": "left"}));
    assert!(runs(&s, 0).iter().all(|y| *y >= 0), "{:?}", runs(&s, 0));
    clean(&mut s, "one side");
    let (mut s2, two) = folded(false, "45mm", json!({}));
    s2.run("pcb.tuning.set", json!({"id": two, "style": "sawtooth"})).unwrap();
    assert_eq!(listed(&mut s2)[0]["single_side"], json!(false), "another style keeps the setting");
    s2.run("pcb.tuning.set", json!({"id": two, "style": "trombone"})).unwrap();
    let p = listed(&mut s2)[0].clone();
    assert!(p["single_side"] == json!(false) && p["difference"].as_i64().unwrap().abs() < 30_000, "{p}");
    clean(&mut s2, "restyled");
    assert!(id > 0);
}

/// A trombone saved before it folded: opening, saving and an edit that changes nothing leave its copper.
#[test]
fn a_pattern_marked_trombone_keeps_its_copper_until_it_is_changed() {
    let (mut s, id) = folded(false, "45mm", json!({}));
    s.run("pcb.tuning.set", json!({"id": id, "style": "sawtooth", "amplitude": "2mm", "space": "0.4mm"})).unwrap();
    let t = &mut s.project.boards[0].tunings[0];
    t.settings.style = coppercraft_model::tuning::TuningStyle::Trombone;
    let saved = serde_json::to_string(board(&s)).unwrap();
    let opened: Board = serde_json::from_str(&saved).unwrap();
    assert_eq!(serde_json::to_string(&opened).unwrap(), saved);
    s.project.boards[0] = opened.into();
    let copper = board(&s).items.clone();
    let id = board(&s).tunings[0].id.0;
    let r = s.run("pcb.tuning.set", json!({"id": id})).unwrap();
    assert_eq!(r["redrawn"], json!(false), "{r}");
    assert_eq!(board(&s).items, copper);
}
