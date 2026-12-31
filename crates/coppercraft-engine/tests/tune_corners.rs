//! Length matching draws arcs in the corners of its bumps: they keep clear of everything around
//! them, the length is exact, undo takes them away, and each export writes them as arcs.

use super::drag_round_corners::faults;
use coppercraft_engine::Session;
use coppercraft_model::geom::{Arc, Coord, Point, mm, pt};
use coppercraft_model::pcb::{self, Kind, Layer, NetId};
use serde_json::{Value, json};

const TOP: Layer = Layer::Copper(0);

fn add(s: &mut Session, net: u32, kind: Kind) -> u64 {
    let id = s.project.new_id();
    s.project.boards[0].items.push(pcb::Item { id, origin: None, net: Some(NetId(net)), kind }.into());
    id.0
}

fn track(s: &mut Session, net: u32, a: Point, b: Point) -> u64 {
    add(s, net, Kind::Track { layer: TOP, a, b, width: mm(0.2) })
}

/// A 40 by 20 mm board with nets D+ and D- side by side, 0.4 mm apart, and GND.
fn board() -> (Session, u64) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Bumps"})).unwrap();
    let c = [pt(mm(-10.0), mm(-10.0)), pt(mm(30.0), mm(-10.0)), pt(mm(30.0), mm(10.0)), pt(mm(-10.0), mm(10.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    s.project.boards[0].nets = ["D+", "D-", "GND"].map(|n| pcb::Net { name: n.into() }).to_vec();
    let id = track(&mut s, 0, pt(0, 0), pt(mm(20.0), 0));
    (s, id)
}

fn len(s: &Session, net: u32) -> Coord {
    coppercraft_drc::net_length(&s.project.boards[0], NetId(net))
}

fn arcs(s: &Session) -> usize {
    s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Arc { .. })).count()
}

/// Something in the way of a bump, near (`x`, `y`).
fn put(s: &mut Session, what: &str, x: f64, y: f64) {
    let at = pt(mm(x), mm(y));
    match what {
        "track" => {
            track(s, 2, at, pt(mm(x + 0.9), mm(y + 0.7 * y.signum())));
        }
        "arc" => {
            let arc = Arc { centre: pt(mm(x), mm(y + 1.0 * y.signum())), radius: mm(1.0), start: 180.0, sweep: 180.0 * y.signum() };
            add(s, 2, Kind::Arc { layer: TOP, arc, width: mm(0.2) });
        }
        _ => {
            s.run("pcb.place.via", json!({"board": 0, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap();
        }
    }
}

#[test]
fn round_bumps_keep_clear_of_tracks_arcs_vias_and_branches() {
    let mut tuned = 0;
    for what in ["track", "arc", "via"] {
        for branch in [false, true] {
            for step in 0..8 {
                let (mut s, id) = board();
                // Both sides, each a little further along and out than the last time.
                let (x, y) = (6.0 + 0.23 * f64::from(step), 0.55 + 0.11 * f64::from(step));
                put(&mut s, what, x, y);
                put(&mut s, what, x + 3.1, -y);
                if branch {
                    track(&mut s, 0, pt(mm(12.0), 0), pt(mm(12.0), mm(3.0)));
                }
                let before = faults(&s);
                let target = len(&s, 0) + mm(3.0);
                for params in [json!({"net": "D+", "target": target}), json!({"item": id, "target": target})] {
                    let saved = s.project.clone();
                    let said = format!("{what} at {x}, {y}, branch {branch}, {params}");
                    if let Ok(r) = s.run("pcb.route.tune_length", params) {
                        tuned += 1;
                        assert!(arcs(&s) > usize::from(what == "arc") * 2, "{said}: {r}");
                        assert_eq!(faults(&s), before, "{said}");
                        let after = r["tuned"][0]["after"].as_i64().unwrap();
                        assert!((len(&s, 0) - after).abs() <= 100, "{said}: {} is not the {after} it says", len(&s, 0));
                        assert!(after <= target + 100, "{said}: past the target");
                    }
                    s.project = saved;
                }
            }
        }
    }
    assert!(tuned > 80, "only {tuned} of 96 found room");
}

#[test]
fn a_pair_with_round_bumps_keeps_clear_too() {
    let mut tuned = 0;
    for what in ["track", "arc", "via"] {
        for step in 0..8 {
            let (mut s, id) = board();
            track(&mut s, 1, pt(0, mm(0.4)), pt(mm(20.0), mm(0.4)));
            s.project.boards[0].pairs.push(pcb::DiffPair { name: "D".into(), positive: "D+".into(), negative: "D-".into() });
            put(&mut s, what, 7.0 + 0.23 * f64::from(step), 1.1 + 0.13 * f64::from(step));
            let before = faults(&s);
            if let Ok(r) = s.run("pcb.route.tune_length", json!({"item": id, "pair": "D", "target": "22mm"})) {
                tuned += 1;
                assert_eq!(r["tuned"].as_array().map(Vec::len), Some(2), "{what} {step}: {r}");
                assert_eq!(faults(&s), before, "{what} {step}: {r}");
                assert!((len(&s, 0) - len(&s, 1)).abs() <= 100, "{what} {step}: {} and {}", len(&s, 0), len(&s, 1));
                let longest = len(&s, 0).max(len(&s, 1));
                assert!((longest - mm(22.0)).abs() <= 1000, "{what} {step}: {longest} is not the 22mm target: {r}");
            }
        }
    }
    assert!(tuned > 18, "only {tuned} of 24 found room");
}

#[test]
fn bumps_are_round_beside_a_partner_at_exactly_the_clearance() {
    // As a routed pair is: the arcs start on a track that has no room to spare on its other side.
    for (dx, dy) in [(20.0, 0.0), (14.0, 14.0), (17.0, 9.0)] {
        for more in [0.5, 2.0] {
            let (mut s, _) = board();
            s.run("rules.set", json!({"name": "Clearance", "kind": "Clearance", "values": {"GAP": "0.2mm"}})).unwrap();
            s.project.boards[0].items.clear();
            let l = f64::hypot(dx, dy);
            let (ox, oy) = (mm(-0.4 * dy / l), mm(0.4 * dx / l));
            let a = pt(mm(-5.0), mm(-7.5));
            track(&mut s, 0, a, a + pt(mm(dx), mm(dy)));
            track(&mut s, 1, a + pt(ox, oy), a + pt(mm(dx) + ox, mm(dy) + oy));
            let before = faults(&s);
            let target = len(&s, 0) + mm(more);
            s.run("pcb.route.tune_length", json!({"net": "D+", "target": target, "amplitude": "0.5mm"})).unwrap();
            assert!(arcs(&s) >= 4, "{dx}, {dy}, {more}: no round corners");
            assert_eq!(faults(&s), before, "{dx}, {dy}, {more}");
            assert!((len(&s, 0) - target).abs() <= 100, "{dx}, {dy}, {more}: {} for {target}", len(&s, 0));
        }
    }
}

#[test]
fn corners_are_chosen_by_name_and_undo_takes_the_bumps_away() {
    for (corners, round) in [(None, true), (Some("rounded"), true), (Some("45"), false), (Some("square"), false)] {
        let (mut s, _) = board();
        let before = s.project.boards[0].clone();
        let mut params = json!({"net": "D+", "target": "24mm"});
        if let Some(c) = corners {
            params["corners"] = json!(c);
        }
        s.run("pcb.route.tune_length", params).unwrap();
        assert_eq!(arcs(&s) > 0, round, "{corners:?}");
        assert!((len(&s, 0) - mm(24.0)).abs() <= 100, "{corners:?}: {}", len(&s, 0));
        assert!(s.undo().is_some(), "{corners:?}");
        assert_eq!(s.project.boards[0].items, before.items, "{corners:?}");
    }
    let (mut s, _) = board();
    let e = s.run("pcb.route.tune_length", json!({"net": "D+", "target": "24mm", "corners": "wavy"})).unwrap_err().to_string();
    assert!(e.contains("\"rounded\", \"45\" or \"square\""), "{e}");
}

#[test]
fn exports_write_the_round_corners_as_arcs() {
    let (mut s, _) = board();
    s.run("pcb.route.tune_length", json!({"net": "D+", "target": "26mm"})).unwrap();
    let (n, length) = (arcs(&s), len(&s, 0));
    assert!(n >= 8, "{n}");
    let dir = std::env::temp_dir().join(format!("coppercraft-tune-corners-{}", std::process::id()));
    let files = |d: &str| -> Vec<std::path::PathBuf> { std::fs::read_dir(dir.join(d)).unwrap().map(|f| f.unwrap().path()).collect() };

    s.run("export.gerbers", json!({"dir": dir.join("g")})).unwrap();
    let curves = |p: &std::path::PathBuf| std::fs::read(p).map(|t| String::from_utf8_lossy(&t).lines().filter(|l| l.contains('I') && l.contains('J') && l.ends_with("D01*")).count()).unwrap();
    assert_eq!(files("g").iter().map(curves).max(), Some(n), "the top copper Gerber draws each as an arc");

    s.run("export.kicad", json!({"dir": dir.join("k"), "name": "k"})).unwrap();
    let text = std::fs::read_to_string(dir.join("k/k.kicad_pcb")).unwrap();
    assert_eq!(text.matches("(arc").count(), n, "KiCad");

    let r: Value = s.run("export.altium", json!({"dir": dir.join("a")})).unwrap();
    let prj = r["files"].as_array().unwrap().iter().filter_map(Value::as_str).find(|f| f.ends_with(".PrjPcb")).unwrap().to_string();
    let mut back = coppercraft_engine::session();
    back.run("project.import_altium", json!({"path": dir.join("a").join(prj)})).unwrap();
    assert_eq!(arcs(&back), n, "Altium");
    let net = back.project.boards[0].net("D+").unwrap();
    assert!((coppercraft_drc::net_length(&back.project.boards[0], net) - length).abs() < 1000, "Altium length");
    let _ = std::fs::remove_dir_all(&dir);
}
