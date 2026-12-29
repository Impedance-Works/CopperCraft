//! Length targets from a MatchedLengths group leave a lane already on the target within rounding
//! unchanged, while an explicit target still tunes it.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb;
use serde_json::json;

const TARGET: i64 = 12_000_001;

struct Group {
    s: Session,
    pos: pcb::NetId,
    neg: pcb::NetId,
    pos_track: u64,
}

fn group() -> Group {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Group rounding"})).unwrap();
    let corners = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(30.0)), pt(0, mm(30.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let mut pos_track = 0;
    for (name, y, length) in [("LONG", 2_000_000, TARGET), ("D+", 5_000_000, TARGET - 1), ("D-", 8_000_000, TARGET - 1_000_001)] {
        for x in [5_000_000, 5_000_000 + length] {
            s.run("pcb.place.pad", json!({"board": 0, "at": [x, y], "size": ["0.5mm", "0.1mm"], "shape": "rect", "name": name, "net": name})).unwrap();
        }
        let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[5_000_000, y], [5_000_000 + length, y]], "width": "0.254mm", "net": name})).unwrap();
        if name == "D+" {
            pos_track = r["ids"][0].as_u64().unwrap();
        }
    }
    let pos = s.project.boards[0].net("D+").unwrap();
    let neg = s.project.boards[0].net("D-").unwrap();
    s.run("pcb.diff_pair.set", json!({"board": 0, "name": "D", "positive": "D+", "negative": "D-"})).unwrap();
    let names: Vec<String> = s.project.boards[0].nets.iter().map(|net| format!("InNet('{}')", net.name)).collect();
    s.run("rules.set", json!({"name": "Group", "kind": "MatchedLengths", "scope1": names.join(" or "), "values": {"TOLERANCE": "0.01mm"}})).unwrap();
    Group { s, pos, neg, pos_track }
}

#[test]
fn a_lane_on_the_group_target_within_rounding_is_unchanged() {
    let mut f = group();
    let target = coppercraft_drc::length_groups(&f.s.project.boards[0])[0].nets[0].target.clone().unwrap();
    assert_eq!(target, TARGET);
    assert_eq!(coppercraft_drc::net_length(&f.s.project.boards[0], f.pos), TARGET - 1);
    let before = f.s.project.boards[0].items.iter().find(|i| i.id.0 == f.pos_track).unwrap().kind.clone();
    let report = f.s.run("pcb.route.tune_length", json!({"board": 0, "pair": "D"})).unwrap();
    let tuned: Vec<&str> = report["tuned"].as_array().unwrap().iter().filter_map(|t| t["net"].as_str()).collect();
    assert_eq!(tuned, vec!["D-"], "{report}");
    let b = &f.s.project.boards[0];
    assert_eq!(b.items.iter().find(|i| i.id.0 == f.pos_track).unwrap().kind, before);
    assert_eq!(coppercraft_drc::net_length(b, f.pos), TARGET - 1);
    assert!((coppercraft_drc::net_length(b, f.neg) - TARGET).abs() <= 1000);

    let mut f = group();
    let before = f.s.project.boards[0].clone();
    let report = f.s.run("pcb.route.tune_length", json!({"board": 0, "net": "D+"})).unwrap();
    assert_eq!(report["tuned"].as_array().unwrap().len(), 0, "{report}");
    assert_eq!(&*f.s.project.boards[0], &*before);
}

#[test]
fn an_explicit_target_one_nanometre_longer_still_tunes() {
    let mut f = group();
    let report = f.s.run("pcb.route.tune_length", json!({"board": 0, "net": "D+", "target": TARGET})).unwrap();
    let tuned = &report["tuned"][0];
    assert_eq!(tuned["net"], json!("D+"));
    assert!(tuned["bumps"].as_u64().unwrap() > 0, "{report}");
    assert!(!tuned["patterns"].as_array().unwrap().is_empty(), "{report}");
    let len = coppercraft_drc::net_length(&f.s.project.boards[0], f.pos);
    assert!(len > TARGET - 1 && (len - TARGET).abs() <= 1000, "{len}");

    let mut f = group();
    let report = f.s.run("pcb.route.tune_length", json!({"board": 0, "pair": "D", "target": TARGET})).unwrap();
    let tuned: Vec<&str> = report["tuned"].as_array().unwrap().iter().filter_map(|t| t["net"].as_str()).collect();
    assert_eq!(tuned, vec!["D+", "D-"], "{report}");
    let len = coppercraft_drc::net_length(&f.s.project.boards[0], f.pos);
    assert!(len > TARGET - 1 && (len - TARGET).abs() <= 1000, "{len}");
    assert!((coppercraft_drc::net_length(&f.s.project.boards[0], f.neg) - TARGET).abs() <= 1000);
}
