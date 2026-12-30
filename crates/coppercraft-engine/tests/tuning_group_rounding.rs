//! Rounding in interactive, group and multi-path length tuning: a lane on a MatchedLengths group
//! target within rounding stays unchanged, while an explicit target is still measured and reached.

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

#[test]
fn an_interactive_track_on_the_group_target_within_rounding_is_unchanged() {
    for pair in [None, Some("D")] {
        let mut f = group();
        let mut params = json!({"board": 0, "item": f.pos_track});
        if let Some(pair) = pair {
            params["pair"] = json!(pair);
        }
        let long = f.s.project.boards[0].net("LONG").unwrap();
        let before = f.s.project.boards[0].clone();
        let report = f.s.run("pcb.route.tune_length", params).unwrap();
        assert_eq!(report["tuned"].as_array().unwrap().len(), 0, "{report}");
        assert_eq!(&*f.s.project.boards[0], &*before);
        assert_eq!(coppercraft_drc::net_length(&f.s.project.boards[0], long), TARGET);
        assert_eq!(coppercraft_drc::net_length(&f.s.project.boards[0], f.pos), TARGET - 1);
    }
}

#[test]
fn an_interactive_track_still_tunes_to_an_explicit_target() {
    let mut f = group();
    let long = f.s.project.boards[0].net("LONG").unwrap();
    let target = TARGET + 1_000_000;
    let report = f.s.run("pcb.route.tune_length", json!({"board": 0, "item": f.pos_track, "target": target, "amplitude": "0.6mm"})).unwrap();
    let tuned = &report["tuned"][0];
    assert_eq!(tuned["net"], json!("D+"));
    assert!(tuned["bumps"].as_u64().unwrap() > 0, "{report}");
    assert!(!tuned["patterns"].as_array().unwrap().is_empty(), "{report}");
    let b = &f.s.project.boards[0];
    let len = coppercraft_drc::net_length(b, f.pos);
    assert!(len > TARGET - 1 && (len - target).abs() <= 1000, "{len} for {target}");
    assert_eq!(coppercraft_drc::net_length(b, long), TARGET);
}

#[test]
fn a_rule_derived_target_within_rounding_is_unchanged_but_a_typed_one_tunes() {
    let mut f = group();
    let long = f.s.project.boards[0].net("LONG").unwrap();
    let before = f.s.project.boards[0].clone();
    let report = f.s.run("pcb.route.tune_length", json!({"board": 0, "item": f.pos_track, "target": TARGET, "target_from": "rules"})).unwrap();
    assert_eq!(report["tuned"].as_array().unwrap().len(), 0, "{report}");
    assert_eq!(&*f.s.project.boards[0], &*before);
    assert_eq!(coppercraft_drc::net_length(&f.s.project.boards[0], long), TARGET);

    let mut f = group();
    let report = f.s.run("pcb.route.tune_length", json!({"board": 0, "item": f.pos_track, "target": TARGET, "amplitude": "0.6mm", "target_from": "manual"})).unwrap();
    let tuned = &report["tuned"][0];
    assert_eq!(tuned["net"], json!("D+"));
    assert!(tuned["bumps"].as_u64().unwrap() > 0, "{report}");
    let id = coppercraft_model::Id(tuned["patterns"][0].as_u64().unwrap());
    let b = &f.s.project.boards[0];
    let pattern = b.tuning(id).unwrap();
    assert_eq!(pattern.settings.target, Some(TARGET));
    assert_eq!(pattern.settings.target_from, coppercraft_model::tuning::TargetFrom::Manual);
    let len = coppercraft_drc::net_length(b, f.pos);
    assert!(len > TARGET - 1 && (len - TARGET).abs() <= 1000, "{len} for {TARGET}");
}

#[test]
fn several_paths_on_a_net_reach_an_explicit_target_after_gain_rounding() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Two paths rounding"})).unwrap();
    let corners = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(30.0)), pt(0, mm(30.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    for at in [[mm(5.0), mm(10.0)], [mm(5.0), mm(13.5)]] {
        s.run("pcb.place.pad", json!({"board": 0, "at": at, "size": ["0.5mm", "0.1mm"], "shape": "rect", "name": "TP", "net": "SIG"})).unwrap();
    }
    let line = |s: &mut Session, points: serde_json::Value| s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": points, "width": "0.254mm", "net": "SIG"})).unwrap();
    line(&mut s, json!([[mm(5.0), mm(10.0)], [mm(9.0), mm(10.0)]]));
    line(&mut s, json!([[mm(9.0), mm(10.0)], [mm(9.0), mm(13.5)]]));
    line(&mut s, json!([[mm(9.0), mm(13.5)], [mm(5.0), mm(13.5)]]));
    let net = s.project.boards[0].net("SIG").unwrap();
    let before = coppercraft_drc::net_length(&s.project.boards[0], net);
    assert_eq!(before, 11_500_000);
    let target = before + 2_500_001;
    let report = s.run("pcb.route.tune_length", json!({"board": 0, "net": "SIG", "target": target, "amplitude": "1mm", "corners": "square"})).unwrap();
    let tuned = &report["tuned"][0];
    assert_eq!(tuned["net"], json!("SIG"));
    assert_eq!(tuned["changed"].as_array().unwrap().len(), 2, "both paths are tuned: {report}");
    assert!(!tuned["patterns"].as_array().unwrap().is_empty(), "{report}");
    let board = &s.project.boards[0];
    let len = coppercraft_drc::net_length(board, net);
    assert!(len >= target && len - target <= 1000, "{len} for {target}");
    assert_eq!(tuned["short"], json!(0), "{report}");
}

#[test]
fn a_rule_target_already_met_or_overshot_is_a_clean_no_op() {
    let mut f = group();
    let overshot = TARGET - 5_000_000;
    f.s.reset_history();
    let edits = f.s.edits;
    let before = f.s.project.boards[0].clone();
    let asks = [
        json!({"board": 0, "net": "D+", "target": TARGET, "target_from": "rules"}),
        json!({"board": 0, "item": f.pos_track, "target": TARGET, "target_from": "rules"}),
        json!({"board": 0, "item": f.pos_track, "pair": "D", "target": TARGET, "target_from": "rules"}),
        json!({"board": 0, "net": "D+", "target": overshot, "target_from": "rules"}),
        json!({"board": 0, "item": f.pos_track, "target": overshot, "target_from": "rules"}),
        json!({"board": 0, "pair": "D", "target": overshot, "target_from": "rules"}),
        json!({"board": 0, "item": f.pos_track, "pair": "D", "target": overshot, "target_from": "rules"}),
    ];
    for ask in asks {
        let report = f.s.run("pcb.route.tune_length", ask.clone()).unwrap_or_else(|e| panic!("{ask}: {e}"));
        assert_eq!(report["tuned"].as_array().unwrap().len(), 0, "{ask}: {report}");
        assert_eq!(&*f.s.project.boards[0], &before, "{ask}");
        assert!(!f.s.dirty, "{ask} dirtied the board");
        assert_eq!(f.s.edits, edits, "{ask} added history");
        assert!(f.s.history().0.is_empty(), "{ask} kept history: {:?}", f.s.history().0);
    }
}

#[test]
fn negative_targets_are_refused_without_touching_the_board_or_history() {
    let mut f = group();
    f.s.reset_history();
    let edits = f.s.edits;
    let before = f.s.project.boards[0].clone();
    for ask in [
        json!({"board": 0, "net": "D+", "target": -1}),
        json!({"board": 0, "item": f.pos_track, "target": "-1mm"}),
        json!({"board": 0, "pair": "D", "target": -1}),
        json!({"board": 0, "item": f.pos_track, "pair": "D", "target": -1}),
        json!({"board": 0, "item": f.pos_track, "target": -1, "target_from": "rules"}),
    ] {
        let e = f.s.run("pcb.route.tune_length", ask.clone()).unwrap_err().to_string();
        assert!(e.contains("negative"), "{ask}: {e}");
        assert_eq!(&*f.s.project.boards[0], &before, "{ask}");
        assert!(!f.s.dirty, "{ask}");
        assert_eq!(f.s.edits, edits, "{ask}");
        assert!(f.s.history().0.is_empty(), "{ask}");
    }
}

#[test]
fn contradictory_target_from_arguments_are_refused() {
    let mut f = group();
    let before = f.s.project.boards[0].clone();
    let base = json!({"board": 0, "item": f.pos_track});
    let cases = [
        (json!({"target": TARGET, "match_to": "LONG"}), "not both"),
        (json!({"target_from": "manual"}), "needs a `target`"),
        (json!({"target_from": "manual", "match_to": "LONG"}), "needs a `target`"),
        (json!({"target_from": "net"}), "needs a net in `match_to`"),
        (json!({"target_from": "net", "target": TARGET}), "needs a net in `match_to`"),
        (json!({"target_from": "rules", "match_to": "LONG"}), "not `match_to`"),
        (json!({"pair": "D", "match_to": "LONG", "target_from": "net"}), "cannot be given together"),
    ];
    for (extra, want) in cases {
        let mut ask = base.clone();
        for (k, v) in extra.as_object().unwrap() {
            ask[k] = v.clone();
        }
        let e = f.s.run("pcb.route.tune_length", ask).unwrap_err().to_string();
        assert!(e.contains(want), "{e}");
        assert_eq!(&*f.s.project.boards[0], &*before);
    }
}
