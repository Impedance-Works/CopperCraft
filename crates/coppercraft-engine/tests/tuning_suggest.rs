//! pcb.tuning.suggest: read-only inter-pair and single-net length tuning suggestions.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{DiffPair, Item, Kind, Layer, Net, NetClass, NetId, Rule, RuleKind};
use coppercraft_model::rules::RuleValues;
use coppercraft_model::rules::values::MatchedLengths;
use serde_json::{Value, json};

struct Fixture {
    s: Session,
    tracks: Vec<u64>,
}

impl Fixture {
    fn new(names: &[&str], pairs: &[(&str, usize, usize)]) -> Fixture {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "T"})).unwrap();
        let b = &mut s.project.boards[0];
        b.nets = names.iter().map(|n| Net { name: (*n).into() }).collect();
        b.pairs = pairs.iter().map(|&(name, pos, neg)| DiffPair { name: name.into(), positive: names[pos].into(), negative: names[neg].into() }).collect();
        Fixture { s, tracks: vec![0; names.len()] }
    }

    fn track(&mut self, net: usize, y: f64, len: f64) -> u64 {
        let id = self.s.project.new_id();
        let b = &mut self.s.project.boards[0];
        b.items.push(Item { id, origin: None, net: Some(NetId(net as u32)), kind: Kind::Track { layer: Layer::Copper(0), a: pt(0, mm(y)), b: pt(mm(len), mm(y)), width: mm(0.2) } }.into());
        self.tracks[net] = id.0;
        id.0
    }
}

fn matched(name: &str, priority: i64, scope: &str, tolerance: &str, within_pair: bool) -> Rule {
    let values = MatchedLengths { within_pair: Some(within_pair), ..Default::default() };
    let mut r = Rule::new(RuleKind::MatchedLengths, name, priority);
    r.set_scope1(scope);
    r.set_values(&RuleValues::MatchedLengths(values));
    r.set("TOLERANCE", tolerance.to_string());
    r
}

fn matched_without_tolerance(name: &str, priority: i64, scope: &str, within_pair: bool) -> Rule {
    let values = MatchedLengths { within_pair: Some(within_pair), ..Default::default() };
    let mut r = Rule::new(RuleKind::MatchedLengths, name, priority);
    r.set_scope1(scope);
    r.set_values(&RuleValues::MatchedLengths(values));
    r
}

fn find<'a>(list: &'a [Value], key: &str, value: &str) -> &'a Value {
    list.iter().find(|s| s[key] == value).unwrap_or_else(|| panic!("no suggestion {key} {value}: {list:?}"))
}

/// Pairs A and B, single nets S and V and unrelated net U. Bus covers A, B and S (target 26 mm);
/// Side covers V and W (target 14 mm); U is longer than every group target and outside them.
fn main_board() -> Fixture {
    const NAMES: [&str; 8] = ["A_P", "A_N", "B_P", "B_N", "S", "U", "V", "W"];
    let mut f = Fixture::new(&NAMES, &[("A", 0, 1), ("B", 2, 3)]);
    {
        let b = &mut f.s.project.boards[0];
        b.classes = vec![NetClass { name: "Bus".into(), nets: NAMES[..5].iter().map(|n| (*n).into()).collect() }];
    }
    f.track(0, 0.0, 20.0);
    f.track(1, 0.6, 20.0);
    f.track(2, 6.0, 26.0);
    f.track(3, 6.6, 26.0);
    f.track(4, 12.0, 22.0);
    f.track(5, 18.0, 50.0);
    f.track(6, 24.0, 10.0);
    f.track(7, 30.0, 14.0);
    let b = &mut f.s.project.boards[0];
    b.rules.push(matched("Bus", 30, "InNetClass('Bus')", "0.1mm", false));
    b.rules.push(matched("Side", 20, "InNet('V') or InNet('W')", "0.1mm", false));
    f
}

#[test]
fn suggests_inter_pair_and_single_net_runs_with_names_ids_and_geometry() {
    let mut f = main_board();
    let (a_pos_track, s_track, v_track) = (f.tracks[0], f.tracks[4], f.tracks[6]);
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    assert_eq!(r["board"], json!(0));
    assert_eq!(r["mode"], json!("inter"));
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 3, "{r}");

    let pair = find(list, "pair", "A");
    assert_eq!(pair["board"], json!(0));
    assert_eq!(pair["rule"], json!("Bus"));
    assert_eq!(pair["kind"], json!("pair"));
    assert_eq!(pair["net"], json!("A_P"));
    assert_eq!(pair["net_id"], json!(0));
    assert_eq!(pair["partner"], json!("A_N"));
    assert_eq!(pair["partner_id"], json!(1));
    assert_eq!(pair["current"], json!(mm(20.0)));
    assert_eq!(pair["target"], json!(mm(26.0)));
    assert_eq!(pair["amount"], json!(mm(6.0)));
    assert_eq!(pair["track"], json!(a_pos_track));
    assert_eq!(pair["layer"], json!("Top Layer"));
    assert_eq!(pair["range"], json!([[0, 0], [mm(20.0), 0]]));
    assert!(pair["room"].as_i64().unwrap() >= mm(6.0), "{pair}");
    assert_eq!(pair["distance"], json!(0));
    assert!(pair["reason"].is_null(), "{pair}");

    let single = find(list, "net", "S");
    assert_eq!(single["rule"], json!("Bus"));
    assert_eq!(single["kind"], json!("net"));
    assert_eq!(single["pair"], Value::Null);
    assert_eq!(single["net_id"], json!(4));
    assert_eq!(single["partner"], Value::Null);
    assert_eq!(single["partner_id"], Value::Null);
    assert_eq!(single["current"], json!(mm(22.0)));
    assert_eq!(single["target"], json!(mm(26.0)));
    assert_eq!(single["amount"], json!(mm(4.0)));
    assert_eq!(single["track"], json!(s_track));
    assert_eq!(single["layer"], json!("Top Layer"));
    assert_eq!(single["range"], json!([[0, mm(12.0)], [mm(22.0), mm(12.0)]]));
    assert!(single["room"].as_i64().unwrap() >= mm(4.0), "{single}");
    assert_eq!(single["distance"], json!(0));
    assert!(single["reason"].is_null(), "{single}");

    let side = find(list, "net", "V");
    assert_eq!(side["rule"], json!("Side"));
    assert_eq!(side["amount"], json!(mm(4.0)));
    assert_eq!(side["track"], json!(v_track));
    assert!(list.iter().all(|s| s["net"] != "U" && s["pair"] != "B" && s["net"] != "W"), "{r}");
    assert_eq!(r, f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap(), "deterministic");
}

#[test]
fn group_or_rule_selects_one_group_and_unknown_names_refuse() {
    let mut f = main_board();
    let bus = f.s.run("pcb.tuning.suggest", json!({"board": 0, "group": "Bus"})).unwrap();
    let list = bus["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{bus}");
    assert!(list.iter().all(|s| s["rule"] == "Bus"), "{bus}");
    assert_eq!(bus, f.s.run("pcb.tuning.suggest", json!({"board": 0, "rule": "Bus"})).unwrap());

    let side = f.s.run("pcb.tuning.suggest", json!({"board": 0, "rule": "Side"})).unwrap();
    let list = side["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{side}");
    assert_eq!(list[0]["net"], json!("V"));

    let e = f.s.run("pcb.tuning.suggest", json!({"board": 0, "rule": "Nope"})).unwrap_err().to_string();
    assert!(e.contains("no MatchedLengths group rule Nope") && e.contains("Bus") && e.contains("Side"), "{e}");
    let e = f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra"})).unwrap_err().to_string();
    assert!(e.contains("mode \"intra\"") && e.contains("\"inter\""), "{e}");
}

#[test]
fn a_net_with_no_room_returns_an_actionable_reason_and_still_reports_others() {
    const NAMES: [&str; 2] = ["SMALL", "LONG"];
    let mut f = Fixture::new(&NAMES, &[]);
    f.track(0, 0.0, 1.0);
    f.track(1, 10.0, 20.0);
    let b = &mut f.s.project.boards[0];
    b.rules.push(matched("Bus", 10, "InNet('SMALL') or InNet('LONG')", "0.1mm", false));
    let before = f.s.project.clone();
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let small = &list[0];
    assert_eq!(small["net"], json!("SMALL"));
    assert_eq!(small["current"], json!(mm(1.0)));
    assert_eq!(small["target"], json!(mm(20.0)));
    assert_eq!(small["amount"], json!(mm(19.0)));
    let reason = small["reason"].as_str().unwrap_or_else(|| panic!("{small}"));
    assert!(reason.contains("no room"), "{small}");
    assert!(small["track"].is_null() && small["layer"].is_null() && small["range"].is_null() && small["room"].is_null() && small["distance"].is_null(), "{small}");
    assert_eq!(f.s.project, before);
}

fn own_limit_board(missing_tolerance: bool) -> Fixture {
    const NAMES: [&str; 5] = ["A_P", "A_N", "B_P", "B_N", "S"];
    let mut f = Fixture::new(&NAMES, &[("A", 0, 1), ("B", 2, 3)]);
    {
        let b = &mut f.s.project.boards[0];
        b.classes = vec![NetClass { name: "Bus".into(), nets: NAMES.iter().map(|n| (*n).into()).collect() }];
    }
    f.track(0, 0.0, 20.0);
    f.track(1, 0.6, 19.9);
    f.track(2, 6.0, 22.0);
    f.track(3, 6.6, 22.0);
    f.track(4, 12.0, 30.0);
    let b = &mut f.s.project.boards[0];
    b.rules.push(matched("Bus", 30, "InNetClass('Bus')", "0.1mm", false));
    if missing_tolerance {
        b.rules.push(matched_without_tolerance("A skew", 10, "InDifferentialPair('A')", true));
    } else {
        b.rules.push(matched("A skew", 10, "InDifferentialPair('A')", "0.05mm", true));
    }
    f
}

#[test]
fn an_own_limit_blocks_a_pair_and_names_the_shorter_net_before_inter_growth() {
    let mut f = own_limit_board(false);
    let b_pos_track = f.tracks[2];
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{r}");

    let a = find(list, "pair", "A");
    assert_eq!(a["rule"], json!("Bus"));
    assert_eq!(a["net"], json!("A_P"));
    assert_eq!(a["partner"], json!("A_N"));
    assert_eq!(a["current"], json!(mm(20.0)));
    assert_eq!(a["target"], json!(mm(30.0)));
    assert_eq!(a["amount"], json!(mm(10.0)));
    let reason = a["reason"].as_str().unwrap_or_else(|| panic!("{a}"));
    assert!(reason.contains("own MatchedLengths limit") && reason.contains("A_N"), "{a}");
    assert_eq!(a["shorter_net"], json!("A_N"));
    assert_eq!(a["shorter_net_id"], json!(1));
    assert!(a["track"].is_null() && a["layer"].is_null() && a["range"].is_null() && a["room"].is_null() && a["distance"].is_null(), "{a}");

    let b = find(list, "pair", "B");
    assert_eq!(b["rule"], json!("Bus"));
    assert_eq!(b["amount"], json!(mm(8.0)));
    assert_eq!(b["track"], json!(b_pos_track));
    assert!(b["reason"].is_null(), "{b}");
}

#[test]
fn an_unresolved_own_rule_blocks_a_pair_with_its_rule_and_net_named() {
    let mut f = own_limit_board(true);
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    let a = find(list, "pair", "A");
    let reason = a["reason"].as_str().unwrap_or_else(|| panic!("{a}"));
    assert!(reason.contains("cannot take inter-pair growth yet"), "{a}");
    assert!(reason.contains("A skew") && reason.contains("A_P") && reason.contains("TOLERANCE"), "{a}");
    assert!(a["track"].is_null() && a["room"].is_null(), "{a}");
    assert!(a["shorter_net"].is_null(), "{a}");
    let b = find(list, "pair", "B");
    assert!(b["reason"].is_null() && b["track"].is_number(), "{b}");
}

#[test]
fn suggest_never_changes_the_project_or_session() {
    let mut f = main_board();
    let before = f.s.project.clone();
    let state = (f.s.dirty, f.s.edits, f.s.undo.len(), f.s.redo.len(), f.s.selection.clone());
    let _ = f.s.run("pcb.tuning.suggest", json!({"board": 0, "rule": "Bus"})).unwrap();
    assert_eq!(f.s.project, before);
    assert_eq!((f.s.dirty, f.s.edits, f.s.undo.len(), f.s.redo.len(), f.s.selection.clone()), state);

    let mut blocked = own_limit_board(false);
    let before = blocked.s.project.clone();
    let state = (blocked.s.dirty, blocked.s.edits, blocked.s.undo.len(), blocked.s.redo.len(), blocked.s.selection.clone());
    let _ = blocked.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    assert_eq!(blocked.s.project, before);
    assert_eq!((blocked.s.dirty, blocked.s.edits, blocked.s.undo.len(), blocked.s.redo.len(), blocked.s.selection.clone()), state);
}
