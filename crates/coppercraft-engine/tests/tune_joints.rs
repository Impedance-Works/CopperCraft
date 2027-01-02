//! Length tuning keeps what joins a track part-way along (a branch, a pad, a via) connected, and
//! keeps its bumps off the net's own copper.

use coppercraft_engine::Session;
use coppercraft_model::geom::mm;
use serde_json::{Value, json};

fn pad(s: &mut Session, name: &str, x: f64, y: f64) {
    s.run("pcb.place.pad", json!({"name": name, "at": [format!("{x}mm"), format!("{y}mm")], "size": ["0.6mm", "0.6mm"], "shape": "round", "net": "A"})).unwrap();
}

fn line(s: &mut Session, a: (f64, f64), b: (f64, f64)) -> u64 {
    let p = |p: (f64, f64)| [format!("{}mm", p.0), format!("{}mm", p.1)];
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [p(a), p(b)], "width": "0.2mm", "net": "A"})).unwrap();
    s.project.boards[0].items.last().unwrap().id.0
}

/// A 20 mm track between two pads, and its id.
fn board() -> (Session, u64) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    pad(&mut s, "a", 0.0, 0.0);
    pad(&mut s, "b", 20.0, 0.0);
    let id = line(&mut s, (0.0, 0.0), (20.0, 0.0));
    (s, id)
}

/// Unrouted and clearance violations.
fn faults(s: &mut Session) -> Vec<Value> {
    let r = s.run("pcb.drc", json!({"board": 0})).unwrap();
    r["violations"].as_array().unwrap().iter().filter(|v| v["severity"] == "error").cloned().collect()
}

fn tune(s: &mut Session, params: Value) -> Result<Value, String> {
    s.run("pcb.route.tune_length", params).map_err(|e| e.to_string())
}

fn length(s: &Session) -> i64 {
    let net = s.project.boards[0].net("A").unwrap();
    coppercraft_drc::net_length(&s.project.boards[0], net)
}

#[test]
fn a_branch_in_the_middle_stays_connected() {
    let (mut s, _) = board();
    line(&mut s, (9.2, 0.0), (9.2, -5.0));
    pad(&mut s, "c", 9.2, -5.0);
    assert_eq!(faults(&mut s), Vec::<Value>::new());
    let r = tune(&mut s, json!({"net": "A", "target": "28mm"})).unwrap();
    assert!((length(&s) - mm(28.0)).abs() <= 100, "{r}");
    assert_eq!(faults(&mut s), Vec::<Value>::new(), "{r}");
}

#[test]
fn a_via_under_the_bumps_along_a_track_stays_connected() {
    for side in ["left", "right"] {
        let (mut s, id) = board();
        s.run("pcb.place.via", json!({"board": 0, "at": ["10mm", "0mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap();
        let t = |from: &str, to: &str| json!({"item": id, "target": "30mm", "from": [from, "0mm"], "to": [to, "0mm"], "side": side});
        let before = length(&s);
        let r = tune(&mut s, t("3mm", "17mm")).unwrap();
        let after = r["tuned"][0]["after"].as_i64().unwrap();
        assert!(after > before, "{side}: tuning added nothing: {r}");
        assert!((length(&s) - after).abs() <= 100, "{side}: {} is not the {after} it says", length(&s));
        let pcb = &s.project.boards[0];
        let on_via = pcb.items.iter().any(|i| match i.kind {
            coppercraft_model::pcb::Kind::Track { a, b, .. } => a.y == 0 && b.y == 0 && a.x.min(b.x) <= 10_000_000 && a.x.max(b.x) >= 10_000_000,
            _ => false,
        });
        assert!(on_via, "{side}: the via lost its track: {r}");
        assert_eq!(faults(&mut s), Vec::<Value>::new(), "{side}");
    }
}

#[test]
fn no_room_between_joints_names_one() {
    let (mut s, id) = board();
    for i in 1..20 {
        line(&mut s, (f64::from(i), 0.0), (f64::from(i), -2.0));
    }
    let before = s.project.boards[0].clone();
    for params in [json!({"net": "A", "target": "80mm"}), json!({"item": id, "target": "80mm"})] {
        let e = tune(&mut s, params).unwrap_err();
        assert!(e.contains("joins it at"), "{e}");
    }
    assert_eq!(s.project.boards[0].items.len(), before.items.len(), "nothing changed");
}

#[test]
fn trombone_redraw_between_pads_reaches_the_target_on_either_side() {
    let (mut s, id) = board();
    let r = tune(&mut s, json!({"item": id, "target": "24mm", "amplitude": "2mm", "spacing": "0.6mm", "style": "trombone", "side": "right", "single_side": true})).unwrap();
    let pattern = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    for side in ["left", "right"] {
        s.run("pcb.tuning.set", json!({"board": 0, "id": pattern, "side": side})).unwrap();
        let b = &s.project.boards[0];
        let len = coppercraft_drc::net_length(b, coppercraft_model::pcb::NetId(0));
        assert!((len - 24_000_000).abs() <= 1_000, "{side}: {len}");
        assert!(faults(&mut s).is_empty());
    }
}

#[test]
fn trombone_endpoint_does_not_excuse_a_nearby_same_net_parallel_return_track() {
    let (mut s, id) = board();
    let target = 24_000_000;
    let r = tune(&mut s, json!({"item": id, "target": "24mm", "amplitude": "2mm", "spacing": "0.6mm", "style": "trombone", "side": "right", "single_side": true})).unwrap();
    let pattern = r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    // A same-net return track runs alongside the left of the start, touching the track's end,
    // where a left trombone's leg would start, and long enough not to be the shorter way round.
    line(&mut s, (0.0, 0.2), (20.5, 0.2));
    line(&mut s, (20.5, 0.2), (20.0, 0.0));
    let before = s.project.boards[0].clone();
    match s.run("pcb.tuning.set", json!({"board": 0, "id": pattern, "side": "left"})) {
        Err(e) => assert_eq!(s.project.boards[0], before, "a refused redraw changes nothing: {e}"),
        Ok(r) => {
            let b = &s.project.boards[0];
            let len = coppercraft_drc::net_length(b, coppercraft_model::pcb::NetId(0));
            assert!((len - target).abs() <= 1_000, "the shortest way reaches the target: {len} for {target}: {r}");
            assert_eq!(faults(&mut s), Vec::<Value>::new(), "the redraw is clear: {r}");
        }
    }
}

#[test]
fn trombone_endpoint_does_not_excuse_same_net_copper_touching_near_the_joint() {
    let (mut s, id) = board();
    let target = 24_000_000;
    let r = tune(&mut s, json!({"item": id, "target": "24mm", "amplitude": "2mm", "spacing": "0.6mm", "style": "trombone", "side": "right", "single_side": true})).unwrap();
    let pattern = r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    // A same-net branch begins beside the track just past the start joint, touching its edge near
    // but not at the joint, and joins the far end.
    line(&mut s, (0.9, 0.2), (20.5, 0.2));
    line(&mut s, (20.5, 0.2), (20.0, 0.0));
    let before = s.project.boards[0].clone();
    match s.run("pcb.tuning.set", json!({"board": 0, "id": pattern, "side": "left"})) {
        Err(e) => assert_eq!(s.project.boards[0], before, "a refused redraw changes nothing: {e}"),
        Ok(r) => {
            let b = &s.project.boards[0];
            let len = coppercraft_drc::net_length(b, coppercraft_model::pcb::NetId(0));
            assert!((len - target).abs() <= 1_000, "the shortest way reaches the target: {len} for {target}: {r}");
            assert_eq!(faults(&mut s), Vec::<Value>::new(), "the redraw is clear: {r}");
        }
    }
}

#[test]
fn bumps_keep_off_the_nets_own_copper() {
    let (mut s, id) = board();
    // The net's own copper running alongside, where bumps to the left would stand.
    line(&mut s, (2.0, 0.5), (18.0, 0.5));
    let e = tune(&mut s, json!({"item": id, "target": "48mm", "side": "left"})).unwrap_err();
    assert!(e.contains("no room"), "{e}");
    let before = length(&s);
    let r = tune(&mut s, json!({"item": id, "target": "38mm"})).unwrap();
    let after = r["tuned"][0]["after"].as_i64().unwrap();
    assert!(after > before, "tuning added nothing: {r}");
    assert!((length(&s) - after).abs() <= 100, "{} is not the {after} it says", length(&s));
    let above = |i: &coppercraft_model::pcb::Item| match i.kind {
        coppercraft_model::pcb::Kind::Track { a, b, .. } => a.y > 500_000 || b.y > 500_000,
        coppercraft_model::pcb::Kind::Arc { arc, .. } => arc.flatten(500).iter().any(|p| p.y > 0),
        _ => false,
    };
    assert!(s.project.boards[0].items.iter().all(|i| !above(i)), "{r}");
}
