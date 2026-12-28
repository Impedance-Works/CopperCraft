//! Auto size: a tuning pattern whose amplitude and space are worked out to reach its target.

use crate::tuning_patterns::{MM, board, faults, joined, line, listed, pad, session};
use coppercraft_engine::Session;
use coppercraft_model::pcb::{Board, Kind};
use serde_json::{Value, json};

/// A 20 mm track between two pads, tuned to `target` without a size; the pattern.
fn auto(target: &str) -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 0.0);
    line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
    let r = s.run("pcb.route.tune_length", json!({"net": "A", "target": target})).unwrap();
    let p = r["tuned"][0]["patterns"].as_array().unwrap();
    assert_eq!(p.len(), 1, "{r}");
    let id = p[0].as_u64().unwrap();
    (s, id)
}

/// The pattern is of `size`, `len` mm long and clear of everything.
fn check(s: &mut Session, id: u64, size: &str, len: i64) {
    let l = listed(s);
    assert_eq!(l[0]["size"], json!(size), "{l:?}");
    assert!((l[0]["length"].as_i64().unwrap() - len * MM).abs() < 1000, "{l:?}");
    joined(board(s), id);
    assert_eq!(faults(s), Vec::<Value>::new());
}

/// How far the copper of the net is from the line y = 0, line width not counted.
fn height(b: &Board) -> i64 {
    b.lane_items(&b.tunings[0].lanes[0]).map(|i| match &i.kind {
        Kind::Arc { arc, .. } => arc.bbox(),
        Kind::Track { a, b, .. } => coppercraft_model::geom::Rect::new(*a, *b),
        _ => unreachable!(),
    }).map(|r| r.max.y.max(-r.min.y)).max().unwrap()
}

#[test]
fn a_new_pattern_is_auto_and_says_its_real_size() {
    let (mut s, id) = auto("26mm");
    check(&mut s, id, "auto", 26);
    let l = listed(&mut s);
    assert!((l[0]["amplitude"].as_i64().unwrap() - height(board(&s))).abs() < 200, "{l:?}");
    assert_eq!((l[0]["space"].as_i64(), l[0]["difference"].as_i64().map(|d| d.abs() < 1000)), (Some(600_000), Some(true)));
}

#[test]
fn auto_takes_the_size_the_target_needs() {
    // Bumps of the ordinary size have no room for this much.
    let (mut s, id) = auto("70mm");
    check(&mut s, id, "auto", 70);
    assert!(height(board(&s)) > 800_000);
    let e = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.8mm", "space": "0.6mm"})).unwrap_err().to_string();
    assert!(e.contains("short of the 70.000mm target") && e.contains("\"auto\""), "{e}");
}

#[test]
fn auto_fits_again_when_the_pattern_is_edited() {
    let (mut s, id) = auto("26mm");
    for (edit, len) in [
        (json!({"target": "60mm"}), 60),
        (json!({"target": "24mm"}), 24),
        (json!({"corners": "45"}), 24),
        (json!({"style": "sawtooth"}), 24),
        (json!({"style": "trombone"}), 24),
        (json!({"style": "accordion", "single_side": false}), 24),
        (json!({"from": ["5mm", 0], "to": ["9mm", 0]}), 24),
        (json!({"to": ["15mm", 0], "side": "right"}), 24),
    ] {
        let mut p = edit.clone();
        p["id"] = json!(id);
        let r = s.run("pcb.tuning.set", p).unwrap_or_else(|e| panic!("{edit}: {e}"));
        assert_eq!(r["redrawn"], json!(true), "{edit}");
        check(&mut s, id, "auto", len);
    }
}

#[test]
fn auto_keeps_clear_of_what_is_beside_it() {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 0.0);
    line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
    for (net, y) in [("B", 1.0), ("C", -1.0)] {
        pad(&mut s, "a", net, 0.0, y);
        pad(&mut s, "b", net, 20.0, y);
        line(&mut s, net, (0.0, y), (20.0, y));
    }
    let id = s.run("pcb.route.tune_length", json!({"net": "A", "target": "28mm"})).unwrap()["tuned"][0]["patterns"][0].as_u64().unwrap();
    check(&mut s, id, "auto", 28);
    assert!(height(board(&s)) < MM);
    s.run("pcb.tuning.set", json!({"id": id, "target": "31mm"})).unwrap();
    check(&mut s, id, "auto", 31);
}

#[test]
fn typing_a_size_makes_it_manual_and_auto_fits_it_again() {
    for typed in [json!({"amplitude": "1.2mm"}), json!({"space": "0.3mm"})] {
        let (mut s, id) = auto("26mm");
        let mut p = typed.clone();
        p["id"] = json!(id);
        s.run("pcb.tuning.set", p).unwrap();
        check(&mut s, id, "manual", 26);
        let (key, was) = typed.as_object().unwrap().iter().next().map(|(k, _)| (k.clone(), listed(&mut s)[0][k].clone())).unwrap();
        // It keeps that size when something else is changed, until it is Auto again.
        s.run("pcb.tuning.set", json!({"id": id, "target": "25mm"})).unwrap();
        check(&mut s, id, "manual", 25);
        assert_eq!(listed(&mut s)[0][&key], was);
        s.run("pcb.tuning.set", json!({"id": id, "size": "auto"})).unwrap();
        check(&mut s, id, "auto", 25);
        assert_ne!(listed(&mut s)[0][&key], was);
    }
    let (mut s, id) = auto("26mm");
    let e = s.run("pcb.tuning.set", json!({"id": id, "size": "auto", "amplitude": "1mm"})).unwrap_err().to_string();
    assert!(e.contains("leave out `amplitude`"), "{e}");
    // Only the word changes: the copper stays.
    let was = board(&s).items.clone();
    assert_eq!(s.run("pcb.tuning.set", json!({"id": id, "size": "manual"})).unwrap()["redrawn"], json!(false));
    check(&mut s, id, "manual", 26);
    assert_eq!(board(&s).items, was);
    // A size given from the start is Manual.
    let mut s = session();
    line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
    s.run("pcb.route.tune_length", json!({"net": "A", "target": "26mm", "spacing": "0.4mm"})).unwrap();
    assert_eq!(listed(&mut s)[0]["size"], json!("manual"));
}

#[test]
fn other_tracks_of_the_net_change_nothing_until_match_target() {
    for size in ["auto", "manual"] {
        let (mut s, id) = auto("26mm");
        s.run("pcb.tuning.set", json!({"id": id, "size": size})).unwrap();
        let was = board(&s).tunings.clone();
        let copper = |s: &Session| board(s).lane_items(&board(s).tunings[0].lanes[0]).cloned().collect::<Vec<_>>();
        let drawn = copper(&s);
        line(&mut s, "A", (20.0, 0.0), (20.0, 3.0));
        pad(&mut s, "c", "A", 20.0, 3.0);
        assert_eq!((&board(&s).tunings, copper(&s)), (&was, drawn));
        let l = listed(&mut s);
        assert!((l[0]["difference"].as_i64().unwrap() - 3 * MM).abs() < 1000 && l[0]["on_target"] == json!(false), "{l:?}");
        s.run("pcb.tuning.match_target", json!({"id": id})).unwrap();
        check(&mut s, id, size, 26);
        // On target there is nothing to do.
        let was = board(&s).clone();
        assert_eq!(s.run("pcb.tuning.match_target", json!({"id": id})).unwrap()["redrawn"], json!(false));
        assert_eq!(*board(&s), was);
    }
}

#[test]
fn no_room_for_the_target_is_refused_with_what_is_missing() {
    let (mut s, id) = auto("26mm");
    let was = board(&s).clone();
    for ask in [json!({"id": id, "target": "900mm"}), json!({"id": id, "from": ["5mm", 0], "to": ["5.8mm", 0], "target": "60mm"})] {
        let e = s.run("pcb.tuning.set", ask).unwrap_err().to_string();
        assert!(e.contains("short of the") && !e.contains("raise `amplitude`"), "{e}");
        assert_eq!(*board(&s), was);
    }
    s.project.boards[0].tunings[0].settings.target = Some(900 * MM);
    let was = board(&s).clone();
    let e = s.run("pcb.tuning.match_target", json!({"id": id})).unwrap_err().to_string();
    assert!(e.contains("short of the 900.000mm target"), "{e}");
    assert_eq!(*board(&s), was);
    // The same for a new pattern.
    let mut s = session();
    line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
    let e = s.run("pcb.route.tune_length", json!({"net": "A", "target": "900mm"})).unwrap_err().to_string();
    assert!(e.contains("only room for") && !e.contains("larger amplitude"), "{e}");
}

#[test]
fn the_tolerance_is_near_enough() {
    let (mut s, id) = auto("26mm");
    let far = json!({"id": id, "target": "900mm"});
    let e = s.run("pcb.tuning.set", far.clone()).unwrap_err().to_string();
    let short: f64 = e.split(" short of").next().unwrap().rsplit(' ').next().unwrap().trim_end_matches("mm").parse().unwrap();
    let mut near = far;
    near["tolerance"] = json!(format!("{}mm", short + 0.1));
    let r = s.run("pcb.tuning.set", near).unwrap();
    assert!(r["short"].as_i64().unwrap() > MM && r["pattern"]["on_target"] == json!(true), "{r}");
    joined(board(&s), id);
}

#[test]
fn a_pair_is_fitted_together() {
    let mut s = session();
    let mut first = 0;
    for (net, y) in [("D+", 0.0), ("D-", -0.4)] {
        pad(&mut s, "a", net, 0.0, y);
        pad(&mut s, "b", net, 20.0, y);
        let id = line(&mut s, net, (0.0, y), (20.0, y));
        first = if first == 0 { id } else { first };
    }
    s.run("pcb.design.diff_pair.add", json!({"board": 0, "name": "D", "pos": "D+", "neg": "D-"})).ok();
    let r = s.run("pcb.route.tune_length", json!({"item": first, "pair": "D", "target": "24mm"})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    check(&mut s, id, "auto", 24);
    s.run("pcb.tuning.set", json!({"id": id, "target": "50mm"})).unwrap();
    check(&mut s, id, "auto", 50);
}
