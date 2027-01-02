//! Inter-pair tuning suggestions consumed by pcb.route.tune_length: both nets of the pair grow
//! together, keeping their skew, gap and clearance; single nets still tune through the same
//! command, while out-of-scope pairs and stale targets are refused without changing copper.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, mm, segment_distance};
use coppercraft_model::pcb::{Board, Kind as PcbKind};
use serde_json::{Value, json};

const X0: i64 = 5_000_000;
const WIDTH: i64 = 254_000;
const PAIR_GAP: i64 = 508_000;
const TOLERANCE: i64 = 300_000;
const SKEW: i64 = 150_000;

fn new_board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Inter tuning"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": ["-5mm", "-10mm"], "b": ["45mm", "45mm"]})).unwrap();
    s
}

fn straight(s: &mut Session, net: &str, len: i64, y: i64) -> u64 {
    for x in [X0, X0 + len] {
        s.run("pcb.place.pad", json!({"board": 0, "at": [x, y], "size": ["0.5mm", "0.2mm"], "shape": "rect", "name": net, "net": net})).unwrap();
    }
    let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[X0, y], [X0 + len, y]], "width": WIDTH, "net": net})).unwrap();
    r["ids"][0].as_u64().unwrap()
}

fn pair(s: &mut Session, name: &str, pos: &str, neg: &str, pos_len: i64, neg_len: i64, y: i64) -> (u64, u64) {
    let p = straight(s, pos, pos_len, y);
    let n = straight(s, neg, neg_len, y + PAIR_GAP);
    s.run("pcb.diff_pair.set", json!({"board": 0, "name": name, "positive": pos, "negative": neg})).unwrap();
    (p, n)
}

fn group_rule(s: &mut Session, nets: &[&str], tolerance: &str) {
    let scope = nets.iter().map(|n| format!("InNet('{n}')")).collect::<Vec<_>>().join(" or ");
    s.run("rules.set", json!({"board": 0, "name": "Bus", "kind": "MatchedLengths", "scope1": scope, "values": {"TOLERANCE": tolerance}})).unwrap();
}

fn suggestions(s: &mut Session) -> Vec<Value> {
    let r = s.run("pcb.tuning.suggest", json!({"board": 0, "group": "Bus"})).unwrap();
    r["suggestions"].as_array().cloned().unwrap_or_default()
}

fn find<'a>(list: &'a [Value], key: &str, value: &str) -> &'a Value {
    list.iter().find(|s| s[key] == value).unwrap_or_else(|| panic!("no suggestion {key} {value}: {list:?}"))
}

fn net_length(b: &Board, net: &str) -> i64 {
    coppercraft_drc::net_length(b, b.net(net).unwrap_or_else(|| panic!("no net {net}")))
}

fn copper(b: &Board, net: &str) -> Vec<(Point, Point)> {
    b.items
        .iter()
        .filter(|i| i.net == b.net(net))
        .flat_map(|i| match &i.kind {
            PcbKind::Track { a, b, .. } => vec![(*a, *b)],
            PcbKind::Arc { arc, .. } => arc.flatten(50).windows(2).map(|w| (w[0], w[1])).collect(),
            _ => vec![],
        })
        .collect()
}

fn pair_gap(b: &Board, pos: &str, neg: &str) -> f64 {
    let p = copper(b, pos);
    let n = copper(b, neg);
    p.iter().flat_map(|p| n.iter().map(|n| segment_distance(p.0, p.1, n.0, n.1))).fold(f64::INFINITY, f64::min)
}

fn drc(s: &Session) -> Vec<coppercraft_drc::Violation> {
    coppercraft_drc::check(&s.project.boards[0])
}

fn new_violations(before: &[coppercraft_drc::Violation], after: &[coppercraft_drc::Violation]) -> Vec<String> {
    after.iter().filter(|v| !before.iter().any(|b| b.message == v.message)).map(|v| v.message.clone()).collect()
}

#[test]
fn consuming_an_inter_pair_suggestion_grows_both_nets_and_keeps_skew_gap_and_clearance() {
    let mut s = new_board();
    let (a_pos_track, _) = pair(&mut s, "A", "A_P", "A_N", mm(20.0), mm(20.0) - SKEW, mm(5.0));
    pair(&mut s, "B", "B_P", "B_N", mm(22.0), mm(22.0), mm(14.0));
    group_rule(&mut s, &["A_P", "A_N", "B_P", "B_N"], "0.3mm");

    let original = s.project.clone();
    let before_board = s.project.boards[0].clone();
    let before_drc = drc(&s);
    let before_lengths = (net_length(&before_board, "A_P"), net_length(&before_board, "A_N"));
    let before_gap = pair_gap(&before_board, "A_P", "A_N");
    assert_eq!(before_lengths.0 - before_lengths.1, SKEW, "fixture starts with nonzero skew");
    assert!(before_drc.iter().any(|v| v.kind == coppercraft_drc::Kind::MatchedLength), "shorter pair starts out of tolerance: {before_drc:?}");

    let list = suggestions(&mut s);
    assert_eq!(s.project, original, "suggest is read-only");
    let a = find(&list, "pair", "A");
    assert_eq!(a["kind"], json!("pair"), "{a}");
    assert_eq!(a["net"], json!("A_P"), "{a}");
    assert_eq!(a["partner"], json!("A_N"), "{a}");
    assert!(a["reason"].is_null(), "{a}");
    assert_eq!(a["track"], json!(a_pos_track), "{a}");
    assert_eq!(a["target"], json!(mm(22.0)), "{a}");
    assert_eq!(a["amount"], json!(mm(2.0)), "{a}");

    let track = a["track"].as_u64().unwrap();
    let target = a["target"].as_i64().unwrap();
    let steps = s.undo.len();
    let r = s
        .run("pcb.route.tune_length", json!({"board": 0, "item": track, "pair": "A", "from": a["range"][0].clone(), "to": a["range"][1].clone(), "target": target}))
        .unwrap_or_else(|e| panic!("inter pair suggestion did not tune: {e}"));
    assert_eq!(s.undo.len(), steps + 1, "tuning is one undoable edit");
    let tuned = r["tuned"].as_array().unwrap();
    assert_eq!(tuned.len(), 2, "{r}");
    assert!(tuned.iter().all(|t| t["target"] == json!(target)), "{r}");
    let names: Vec<&str> = tuned.iter().filter_map(|t| t["net"].as_str()).collect();
    assert!(names.contains(&"A_P") && names.contains(&"A_N"), "{r}");

    let after_board = s.project.boards[0].clone();
    let after_lengths = (net_length(&after_board, "A_P"), net_length(&after_board, "A_N"));
    let grown = (after_lengths.0 - before_lengths.0, after_lengths.1 - before_lengths.1);
    assert!(grown.0 > 0 && grown.1 > 0, "both pair nets grow: {grown:?}");
    assert!((grown.0 - grown.1).abs() <= 2_000, "both pair nets grow equally: {grown:?}");
    assert!((after_lengths.0.max(after_lengths.1) - target).abs() <= 1_000, "pair reaches the target: {after_lengths:?} for {target}");
    let skew_before = (before_lengths.0 - before_lengths.1).abs();
    let skew_after = (after_lengths.0 - after_lengths.1).abs();
    assert!((skew_after - skew_before).abs() <= 2_000, "skew kept: {skew_before} -> {skew_after}");
    assert!(skew_after <= TOLERANCE, "skew stays within the original tolerance: {skew_after} > {TOLERANCE}");
    let after_gap = pair_gap(&after_board, "A_P", "A_N");
    assert!((before_gap - PAIR_GAP as f64).abs() <= 10.0, "fixture starts at the pair gap: {before_gap}");
    assert!(after_gap >= before_gap - 1_000.0, "pair gap did not narrow: {after_gap} vs {before_gap}");
    assert!((after_gap - before_gap).abs() <= 2_000.0, "pair gap kept: {after_gap} vs {before_gap}");

    let after_drc = drc(&s);
    let fresh = new_violations(&before_drc, &after_drc);
    assert!(fresh.is_empty(), "no new DRC after inter pair growth: {fresh:?}");
    assert!(after_drc.iter().all(|v| v.kind != coppercraft_drc::Kind::MatchedLength), "group lengths are matched: {after_drc:?}");

    let tuned_board = s.project.clone();
    let patterns = tuned[0]["patterns"].as_array().unwrap();
    assert!(!patterns.is_empty(), "pair tuning made an editable pattern: {r}");
    let pattern = patterns[0].as_u64().unwrap();
    assert!(tuned.iter().all(|t| t["patterns"].as_array().is_some_and(|p| p.contains(&json!(pattern)))), "both lanes share one pattern: {r}");
    let listed = s.run("pcb.tuning.list", json!({"board": 0})).unwrap();
    let listed = listed["patterns"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], json!(pattern));
    assert_eq!(listed[0]["target"], json!(target));

    let lower = target - mm(1.0);
    let edited = s.run("pcb.tuning.set", json!({"board": 0, "id": pattern, "target": lower})).unwrap_or_else(|e| panic!("pattern is editable: {e}"));
    assert_eq!(edited["redrawn"], json!(true), "{edited}");
    assert_eq!(edited["pattern"]["target"], json!(lower), "{edited}");
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project, tuned_board, "undoing the pattern edit returns the tuned board");
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project, original, "undoing the tuning restores the original copper");
}

#[test]
fn a_single_net_inter_suggestion_tunes_its_net_to_the_group_target() {
    let mut s = new_board();
    let s_track = straight(&mut s, "S", mm(20.0), mm(5.0));
    straight(&mut s, "REF", mm(22.0), mm(12.0));
    group_rule(&mut s, &["S", "REF"], "0.3mm");

    let original = s.project.clone();
    let before_drc = drc(&s);
    let list = suggestions(&mut s);
    assert_eq!(s.project, original, "suggest is read-only");
    let suggestion = find(&list, "net", "S");
    assert_eq!(suggestion["kind"], json!("net"), "{suggestion}");
    assert!(suggestion["pair"].is_null(), "{suggestion}");
    assert!(suggestion["reason"].is_null(), "{suggestion}");
    assert_eq!(suggestion["track"], json!(s_track), "{suggestion}");
    assert_eq!(suggestion["target"], json!(mm(22.0)), "{suggestion}");
    assert_eq!(suggestion["amount"], json!(mm(2.0)), "{suggestion}");

    let target = suggestion["target"].as_i64().unwrap();
    let r = s
        .run("pcb.route.tune_length", json!({"board": 0, "item": suggestion["track"].clone(), "net": "S", "from": suggestion["range"][0].clone(), "to": suggestion["range"][1].clone(), "target": target}))
        .unwrap_or_else(|e| panic!("single net suggestion did not tune: {e}"));
    let tuned = r["tuned"].as_array().unwrap();
    assert_eq!(tuned.len(), 1, "{r}");
    assert_eq!(tuned[0]["net"], json!("S"), "{r}");
    assert!(!tuned[0]["patterns"].as_array().unwrap().is_empty(), "{r}");

    let board = &s.project.boards[0];
    let after = net_length(board, "S");
    assert!((after - target).abs() <= 1_000, "single net reaches the target: {after} for {target}");
    assert_eq!(net_length(board, "REF"), mm(22.0));
    let after_drc = drc(&s);
    let fresh = new_violations(&before_drc, &after_drc);
    assert!(fresh.is_empty(), "no new DRC after single net tuning: {fresh:?}");
    assert!(after_drc.iter().all(|v| v.kind != coppercraft_drc::Kind::MatchedLength), "group lengths are matched: {after_drc:?}");
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project, original, "undo restores the original copper");
}

#[test]
fn out_of_scope_pairs_are_refused_and_never_tuned() {
    let mut s = new_board();
    pair(&mut s, "A", "A_P", "A_N", mm(20.0), mm(20.0) - SKEW, mm(5.0));
    pair(&mut s, "B", "B_P", "B_N", mm(22.0), mm(22.0), mm(14.0));
    let _ = pair(&mut s, "Split", "X_P", "X_N", mm(19.0), mm(19.0), mm(23.0));
    let (y_pos_track, _) = pair(&mut s, "Out", "Y_P", "Y_N", mm(18.0), mm(18.0), mm(31.0));
    group_rule(&mut s, &["A_P", "A_N", "B_P", "B_N", "X_P"], "0.3mm");

    let original = s.project.clone();
    let list = suggestions(&mut s);
    assert_eq!(s.project, original, "suggest is read-only");
    let split = find(&list, "net", "X_P");
    assert_eq!(split["kind"], json!("net"), "{split}");
    assert!(split["pair"].is_null(), "{split}");
    let reason = split["reason"].as_str().unwrap_or_else(|| panic!("{split}"));
    assert!(reason.contains("pair Split") && reason.contains("X_N") && reason.contains("skew") && reason.contains("gap"), "{split}");
    assert!(split["track"].is_null() && split["layer"].is_null() && split["range"].is_null() && split["room"].is_null() && split["distance"].is_null(), "{split}");
    assert!(list.iter().all(|s| s["pair"] != "Out" && s["net"] != "X_N" && s["net"] != "Y_P" && s["net"] != "Y_N"), "{list:?}");

    let e = s.run("pcb.route.tune_length", json!({"board": 0, "item": y_pos_track, "pair": "Out"})).unwrap_err().to_string();
    assert!(e.contains("pair Out") && e.contains("MatchedLengths"), "{e}");
    assert_eq!(s.project, original, "a refused out-of-scope pair changes nothing");
}

#[test]
fn a_stale_inter_pair_target_is_refused_without_changing_copper() {
    let mut s = new_board();
    let (pos_track, _) = pair(&mut s, "A", "A_P", "A_N", mm(22.0), mm(22.0) - SKEW, mm(5.0));
    pair(&mut s, "B", "B_P", "B_N", mm(22.0), mm(22.0), mm(14.0));
    group_rule(&mut s, &["A_P", "A_N", "B_P", "B_N"], "0.3mm");

    let original = s.project.clone();
    let list = suggestions(&mut s);
    assert!(list.is_empty(), "a pair already at the target has no fresh suggestion: {list:?}");
    let e = s.run("pcb.route.tune_length", json!({"board": 0, "item": pos_track, "pair": "A", "target": mm(22.0)})).unwrap_err().to_string();
    assert!(e.contains("already at the 22.000mm target") && e.contains("skew tuning"), "{e}");
    assert_eq!(s.project, original, "a refused stale target changes nothing");
}


/// A pair A at 20 mm, another pair B at 23.5 mm and a single LONG net at 24 mm under one rule.
fn target_fixture(tolerance: &str) -> (Session, u64) {
    let mut s = new_board();
    let (track, _) = pair(&mut s, "A", "A_P", "A_N", mm(20.0), mm(20.0), mm(5.0));
    pair(&mut s, "B", "B_P", "B_N", mm(23.5), mm(23.5), mm(14.0));
    straight(&mut s, "LONG", mm(24.0), mm(23.0));
    group_rule(&mut s, &["A_P", "A_N", "B_P", "B_N", "LONG"], tolerance);
    (s, track)
}

fn pair_targets(s: &mut Session, track: u64, extra: Value, want: i64) {
    let before_board = s.project.boards[0].clone();
    let before_drc = drc(s);
    let before_gap = pair_gap(&before_board, "A_P", "A_N");
    let mut params = json!({"board": 0, "item": track, "pair": "A"});
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    let r = s.run("pcb.route.tune_length", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    let tuned = r["tuned"].as_array().unwrap();
    assert_eq!(tuned.len(), 2, "both pair nets tune together: {r}");
    let b = &s.project.boards[0];
    for name in ["A_P", "A_N"] {
        let len = net_length(b, name);
        assert!((len - want).abs() <= 1_000, "{name} is {len} nm for target {want} nm: {r}");
    }
    let after_gap = pair_gap(b, "A_P", "A_N");
    assert!((after_gap - before_gap).abs() <= 2_000.0, "pair gap kept: {after_gap} vs {before_gap}");
    let fresh = new_violations(&before_drc, &drc(s));
    assert!(fresh.is_empty(), "no new DRC after {params}: {fresh:?}");
    let listed = s.run("pcb.tuning.list", json!({"board": 0})).unwrap();
    let pattern = listed["patterns"].as_array().unwrap().first().expect("a pattern").clone();
    assert_eq!((pattern["target"].as_i64(), pattern["target_from"].as_str()), (Some(want), extra.get("target_from").and_then(Value::as_str)), "{pattern}");
}

#[test]
fn a_pair_tuned_from_rules_manual_and_another_net_reaches_each_target() {
    let rule_target = mm(24.0);
    let (mut s, track) = target_fixture("2.5mm");
    pair_targets(&mut s, track, json!({"target_from": "rules"}), rule_target);

    let manual_target = mm(25.5);
    let (mut s, track) = target_fixture("2.5mm");
    pair_targets(&mut s, track, json!({"target_from": "manual", "target": manual_target}), manual_target);

    let net_target = mm(23.5);
    let (mut s, track) = target_fixture("2.5mm");
    pair_targets(&mut s, track, json!({"target_from": "net", "match_to": "B_P"}), net_target);
}
