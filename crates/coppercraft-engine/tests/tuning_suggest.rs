//! pcb.tuning.suggest: read-only inter-pair, single-net and intra-pair length tuning suggestions.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, mm, pt};
use coppercraft_model::pcb::{DiffPair, Item, Kind, Layer, LayerStack, Net, NetClass, NetId, Rule, RuleKind, StackKind, StackLayer};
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
        self.track_nm(net, y, mm(len))
    }

    fn track_nm(&mut self, net: usize, y: f64, len: i64) -> u64 {
        self.line(net, pt(0, mm(y)), pt(len, mm(y)), mm(0.2))
    }

    fn line(&mut self, net: usize, a: Point, b: Point, width: i64) -> u64 {
        let id = self.s.project.new_id();
        let board = &mut self.s.project.boards[0];
        board.items.push(Item { id, origin: None, net: Some(NetId(net as u32)), kind: Kind::Track { layer: Layer::Copper(0), a, b, width } }.into());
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

fn delay_matched(name: &str, priority: i64, scope: &str, delay_ps: Option<f64>) -> Rule {
    let values = MatchedLengths { use_delay: Some(true), delay_tolerance: delay_ps, within_pair: Some(false), ..Default::default() };
    let mut r = Rule::new(RuleKind::MatchedLengths, name, priority);
    r.set_scope1(scope);
    r.set_values(&RuleValues::MatchedLengths(values));
    r.set("TOLERANCE", "0.1mm");
    r
}

fn delay_stack(dk: Option<f64>) -> LayerStack {
    let copper = |n, kind| StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let core = StackLayer { layer: None, name: "Core".into(), kind: StackKind::Dielectric, thickness: 200_000, material: String::new(), dielectric_constant: dk, ply: None, altium: None };
    LayerStack { layers: vec![copper(0, StackKind::Signal), core, copper(1, StackKind::Signal)] }
}

fn bend_fixture(tolerance: &str) -> (Fixture, Point, Point, u64) {
    let mut f = Fixture::new(&["D+", "D-"], &[("D", 0, 1)]);
    let w = mm(0.25) as f64;
    let gap = mm(0.2) as f64;
    let d = (w + gap) / 2.0 + 2.0;
    let t = (22.5_f64).to_radians().tan();
    let s = d / 2.0_f64.sqrt();
    let i1 = pt(mm(6.0) - (d * t).round() as i64, mm(0.0) + d.round() as i64);
    let i2 = pt(mm(10.0) - s.round() as i64, mm(4.0) + s.round() as i64);
    let o1 = pt(mm(6.0) + (d * t).round() as i64, -(d.round() as i64));
    let o2 = pt(mm(10.0) + s.round() as i64, mm(4.0) - s.round() as i64);
    let width = mm(0.25);
    f.line(0, pt(0, d.round() as i64), i1, width);
    let track = f.line(0, i1, i2, width);
    f.line(1, pt(0, -(d.round() as i64)), o1, width);
    f.line(1, o1, o2, width);
    f.s.project.boards[0].rules.push(matched("Pair skew", 10, "InDifferentialPair('D')", tolerance, true));
    (f, i1, i2, track)
}

fn find<'a>(list: &'a [Value], key: &str, value: &str) -> &'a Value {
    list.iter().find(|s| s[key] == value).unwrap_or_else(|| panic!("no suggestion {key} {value}: {list:?}"))
}

/// Pairs A and B, single nets S and V and unrelated net U. Bus covers A, B and S (target 21 mm);
/// Side covers V and W (target 11 mm); U is longer than every group target and outside them.
/// Positive targets are 1 mm beyond the short member, with realistic pair gaps, so each has room.
fn main_board() -> Fixture {
    const NAMES: [&str; 8] = ["A_P", "A_N", "B_P", "B_N", "S", "U", "V", "W"];
    let mut f = Fixture::new(&NAMES, &[("A", 0, 1), ("B", 2, 3)]);
    {
        let b = &mut f.s.project.boards[0];
        b.classes = vec![NetClass { name: "Bus".into(), nets: NAMES[..5].iter().map(|n| (*n).into()).collect() }];
    }
    f.track(0, 0.0, 20.0);
    f.track(1, 0.4, 20.0);
    f.track(2, 6.0, 21.0);
    f.track(3, 6.4, 21.0);
    f.track(4, 12.0, 20.0);
    f.track(5, 18.0, 50.0);
    f.track(6, 24.0, 10.0);
    f.track(7, 30.0, 11.0);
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
    assert_eq!(pair["target"], json!(mm(21.0)));
    assert_eq!(pair["amount"], json!(mm(1.0)));
    assert_eq!(pair["track"], json!(a_pos_track));
    assert_eq!(pair["layer"], json!("Top Layer"));
    assert_eq!(pair["range"], json!([[0, 0], [mm(20.0), 0]]));
    assert!(pair["room"].as_i64().unwrap() >= mm(1.0), "{pair}");
    assert_eq!(pair["distance"], json!(0));
    assert!(pair["reason"].is_null(), "{pair}");

    let single = find(list, "net", "S");
    assert_eq!(single["rule"], json!("Bus"));
    assert_eq!(single["kind"], json!("net"));
    assert_eq!(single["pair"], Value::Null);
    assert_eq!(single["net_id"], json!(4));
    assert_eq!(single["partner"], Value::Null);
    assert_eq!(single["partner_id"], Value::Null);
    assert_eq!(single["current"], json!(mm(20.0)));
    assert_eq!(single["target"], json!(mm(21.0)));
    assert_eq!(single["amount"], json!(mm(1.0)));
    assert_eq!(single["track"], json!(s_track));
    assert_eq!(single["layer"], json!("Top Layer"));
    assert_eq!(single["range"], json!([[0, mm(12.0)], [mm(20.0), mm(12.0)]]));
    assert!(single["room"].as_i64().unwrap() >= mm(1.0), "{single}");
    assert_eq!(single["distance"], json!(0));
    assert!(single["reason"].is_null(), "{single}");

    let side = find(list, "net", "V");
    assert_eq!(side["rule"], json!("Side"));
    assert_eq!(side["amount"], json!(mm(1.0)));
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
    let e = f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "sideways"})).unwrap_err().to_string();
    assert!(e.contains("mode \"sideways\"") && e.contains("\"inter\"") && e.contains("\"intra\""), "{e}");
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

#[test]
fn a_pair_with_no_room_for_its_target_returns_a_reason() {
    const NAMES: [&str; 3] = ["A_P", "A_N", "REF"];
    let mut f = Fixture::new(&NAMES, &[("A", 0, 1)]);
    f.track(0, 0.0, 22.0);
    f.track(1, 0.6, 22.0);
    f.track(2, 6.0, 30.0);
    f.s.project.boards[0].rules.push(matched("Bus", 10, "InNet('A_P') or InNet('A_N') or InNet('REF')", "0.1mm", false));
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let a = find(list, "pair", "A");
    assert_eq!(a["rule"], json!("Bus"));
    assert_eq!(a["current"], json!(mm(22.0)));
    assert_eq!(a["target"], json!(mm(30.0)));
    assert_eq!(a["amount"], json!(mm(8.0)));
    let reason = a["reason"].as_str().unwrap_or_else(|| panic!("{a}"));
    assert!(reason.contains("no room"), "{a}");
    assert!(a["track"].is_null() && a["layer"].is_null() && a["range"].is_null() && a["room"].is_null() && a["distance"].is_null(), "{a}");
}

fn own_limit_board(missing_tolerance: bool) -> Fixture {
    const NAMES: [&str; 5] = ["A_P", "A_N", "B_P", "B_N", "S"];
    let mut f = Fixture::new(&NAMES, &[("A", 0, 1), ("B", 2, 3)]);
    {
        let b = &mut f.s.project.boards[0];
        b.classes = vec![NetClass { name: "Bus".into(), nets: NAMES.iter().map(|n| (*n).into()).collect() }];
    }
    f.track(0, 0.0, 20.0);
    f.track(1, 0.4, 19.9);
    f.track(2, 6.0, 22.0);
    f.track(3, 6.4, 22.0);
    f.track(4, 12.0, 23.0);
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
    assert_eq!(a["target"], json!(mm(23.0)));
    assert_eq!(a["amount"], json!(mm(3.0)));
    let reason = a["reason"].as_str().unwrap_or_else(|| panic!("{a}"));
    assert!(reason.contains("own MatchedLengths limit") && reason.contains("A_N"), "{a}");
    assert_eq!(a["shorter_net"], json!("A_N"));
    assert_eq!(a["shorter_net_id"], json!(1));
    assert!(a["track"].is_null() && a["layer"].is_null() && a["range"].is_null() && a["room"].is_null() && a["distance"].is_null(), "{a}");

    let b = find(list, "pair", "B");
    assert_eq!(b["rule"], json!("Bus"));
    assert_eq!(b["current"], json!(mm(22.0)));
    assert_eq!(b["target"], json!(mm(23.0)));
    assert_eq!(b["amount"], json!(mm(1.0)));
    assert_eq!(b["track"], json!(b_pos_track));
    assert_eq!(b["range"], json!([[0, mm(6.0)], [mm(22.0), mm(6.0)]]));
    assert!(b["room"].as_i64().unwrap() >= mm(1.0), "{b}");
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
    assert_eq!(b["amount"], json!(mm(1.0)));
    assert!(b["reason"].is_null() && b["track"].is_number(), "{b}");
    assert!(b["room"].as_i64().unwrap() >= mm(1.0), "{b}");
}

#[test]
fn violations_respect_tolerance_at_the_boundary_and_just_over() {
    const NAMES: [&str; 2] = ["SHORT", "LONG"];
    let board = |short: i64, tolerance: &str| {
        let mut f = Fixture::new(&NAMES, &[]);
        f.track_nm(0, 0.0, short);
        f.track_nm(1, 1.0, mm(20.0));
        f.s.project.boards[0].rules.push(matched("Bus", 10, "InNet('SHORT') or InNet('LONG')", tolerance, false));
        f
    };
    let mut boundary = board(mm(19.0), "1mm");
    let r = boundary.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    assert_eq!(r["suggestions"], json!([]), "exactly at the tolerance boundary is not a violation: {r}");
    let mut over = board(mm(19.0) - 1, "1mm");
    let r = over.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    assert_eq!(list[0]["net"], json!("SHORT"));
    assert_eq!(list[0]["current"], json!(mm(19.0) - 1));
    assert_eq!(list[0]["target"], json!(mm(20.0)));
    assert_eq!(list[0]["amount"], json!(mm(1.0) + 1));
    let mut tiny = board(mm(20.0) - 500, "0mm");
    let r = tiny.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "a 500 nm violation is not lost to a fixed threshold: {r}");
    assert_eq!(list[0]["amount"], json!(500));
}

#[test]
fn delay_tolerance_is_the_resolved_time_limit_not_a_fixed_length() {
    const NAMES: [&str; 2] = ["A", "B"];
    let board = |b_len: i64| {
        let mut f = Fixture::new(&NAMES, &[]);
        f.track_nm(0, 0.0, mm(20.0));
        f.track_nm(1, 1.0, b_len);
        let b = &mut f.s.project.boards[0];
        b.stack = delay_stack(Some(4.2));
        b.rules.push(delay_matched("Delay", 10, "InNet('A') or InNet('B')", Some(1.0)));
        f
    };
    let probe = board(mm(19.0));
    let groups = coppercraft_drc::length_groups(&probe.s.project.boards[0]);
    let group = groups.iter().find(|g| g.rule == "Delay").unwrap_or_else(|| panic!("no delay group: {groups:?}"));
    let tol = group.net(NetId(1)).and_then(|n| n.tolerance).unwrap_or_else(|| panic!("no delay tolerance: {group:?}"));
    let target = *group.net(NetId(1)).and_then(|n| n.target.as_ref().ok()).unwrap_or_else(|| panic!("no delay target: {group:?}"));
    assert!(tol > 0 && tol < mm(0.2), "{tol}");
    let mut boundary = board(target - tol);
    let r = boundary.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    assert_eq!(r["suggestions"], json!([]), "at the converted delay tolerance: {r}");
    let mut over = board(target - tol - 1);
    let r = over.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    assert_eq!(list[0]["net"], json!("B"));
    assert_eq!(list[0]["target"], json!(target));
    assert_eq!(list[0]["amount"], json!(tol + 1));
}

#[test]
fn only_members_in_scope_are_suggested_and_split_pairs_report_each_rule() {
    const ONE: [&str; 3] = ["A_P", "A_N", "REF"];
    let mut f = Fixture::new(&ONE, &[("A", 0, 1)]);
    f.track_nm(0, 0.0, mm(20.0));
    f.track_nm(1, 3.0, mm(30.0));
    f.track_nm(2, 6.0, mm(25.0));
    f.s.project.boards[0].rules.push(matched("Bus", 10, "InNet('A_P') or InNet('REF')", "0.1mm", false));
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let ap = &list[0];
    assert_eq!(ap["kind"], json!("net"));
    assert_eq!(ap["net"], json!("A_P"));
    assert_eq!(ap["current"], json!(mm(20.0)));
    assert_eq!(ap["target"], json!(mm(25.0)));
    assert_eq!(ap["amount"], json!(mm(5.0)));
    let reason = ap["reason"].as_str().unwrap_or_else(|| panic!("{ap}"));
    assert!(reason.contains("pair A") && reason.contains("A_N") && reason.contains("skew") && reason.contains("gap"), "{ap}");
    assert!(ap["track"].is_null() && ap["layer"].is_null() && ap["range"].is_null() && ap["room"].is_null() && ap["distance"].is_null(), "{ap}");

    const SPLIT: [&str; 4] = ["A_P", "A_N", "REF1", "REF2"];
    let mut f = Fixture::new(&SPLIT, &[("A", 0, 1)]);
    f.track_nm(0, 0.0, mm(20.0));
    f.track_nm(1, 3.0, mm(21.0));
    f.track_nm(2, 6.0, mm(25.0));
    f.track_nm(3, 9.0, mm(22.0));
    let b = &mut f.s.project.boards[0];
    b.rules.push(matched("Bus", 30, "InNet('A_P') or InNet('REF1')", "0.1mm", false));
    b.rules.push(matched("Side", 20, "InNet('A_N') or InNet('REF2')", "0.1mm", false));
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 2, "both rules that cover one member of the pair are reported: {r}");
    let ap = find(list, "net", "A_P");
    assert_eq!(ap["rule"], json!("Bus"));
    assert_eq!(ap["kind"], json!("net"));
    assert_eq!(ap["current"], json!(mm(20.0)));
    assert_eq!(ap["target"], json!(mm(25.0)));
    assert_eq!(ap["amount"], json!(mm(5.0)));
    let reason = ap["reason"].as_str().unwrap_or_else(|| panic!("{ap}"));
    assert!(reason.contains("pair A") && reason.contains("A_N") && reason.contains("skew") && reason.contains("gap"), "{ap}");
    assert!(ap["track"].is_null() && ap["room"].is_null(), "{ap}");
    let an = find(list, "net", "A_N");
    assert_eq!(an["rule"], json!("Side"));
    assert_eq!(an["kind"], json!("net"));
    assert_eq!(an["current"], json!(mm(21.0)));
    assert_eq!(an["target"], json!(mm(22.0)));
    assert_eq!(an["amount"], json!(mm(1.0)));
    let reason = an["reason"].as_str().unwrap_or_else(|| panic!("{an}"));
    assert!(reason.contains("pair A") && reason.contains("A_P") && reason.contains("skew") && reason.contains("gap"), "{an}");
    assert!(an["track"].is_null() && an["room"].is_null(), "{an}");
}

#[test]
fn a_pair_at_target_with_skew_outside_tolerance_reports_an_actionable_conflict() {
    const NAMES: [&str; 3] = ["A_P", "A_N", "REF"];
    let mut f = Fixture::new(&NAMES, &[("A", 0, 1)]);
    f.track_nm(0, 0.0, mm(20.0));
    f.track_nm(1, 3.0, mm(19.0));
    f.track_nm(2, 6.0, mm(20.0));
    f.s.project.boards[0].rules.push(matched("Bus", 10, "InNet('A_P') or InNet('A_N') or InNet('REF')", "0.1mm", false));
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let a = &list[0];
    assert_eq!(a["kind"], json!("pair"));
    assert_eq!(a["current"], json!(mm(20.0)));
    assert_eq!(a["target"], json!(mm(20.0)));
    assert_eq!(a["amount"], json!(0));
    assert_eq!(a["shorter_net"], json!("A_N"));
    assert_eq!(a["shorter_net_id"], json!(1));
    let reason = a["reason"].as_str().unwrap_or_else(|| panic!("{a}"));
    assert!(reason.contains("already at") && reason.contains("A_N") && reason.contains("skew"), "{reason}");
    assert!(a["track"].is_null() && a["layer"].is_null() && a["range"].is_null() && a["room"].is_null() && a["distance"].is_null(), "{a}");
}

#[test]
fn pair_growth_is_checked_against_both_members_intervals() {
    const NAMES: [&str; 3] = ["A_P", "A_N", "REF"];
    let board = |neg: i64| {
        let mut f = Fixture::new(&NAMES, &[("A", 0, 1)]);
        f.track_nm(0, 0.0, mm(20.0));
        f.track_nm(1, 0.4, neg);
        f.track_nm(2, 6.0, mm(21.0));
        f.s.project.boards[0].rules.push(matched("Bus", 10, "InNet('A_P') or InNet('A_N') or InNet('REF')", "0.1mm", false));
        f
    };
    let mut fits = board(mm(19.95));
    let r = fits.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    assert_eq!(list[0]["kind"], json!("pair"));
    assert_eq!(list[0]["target"], json!(mm(21.0)));
    assert_eq!(list[0]["amount"], json!(mm(1.0)));
    let mut conflict = board(mm(19.8));
    let r = conflict.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let a = &list[0];
    assert_eq!(a["shorter_net"], json!("A_N"));
    let reason = a["reason"].as_str().unwrap_or_else(|| panic!("{a}"));
    assert!(reason.contains("equal growth cannot fix") && reason.contains("A_N"), "{reason}");
    assert!(a["track"].is_null() && a["room"].is_null(), "{a}");
}

#[test]
fn a_missing_delay_target_is_reported_for_pairs_and_singles() {
    const NAMES: [&str; 3] = ["A_P", "A_N", "REF"];
    let mut f = Fixture::new(&NAMES, &[("A", 0, 1)]);
    f.track_nm(0, 0.0, mm(20.0));
    f.track_nm(1, 3.0, mm(19.0));
    f.track_nm(2, 6.0, mm(25.0));
    let b = &mut f.s.project.boards[0];
    b.stack = delay_stack(None);
    b.rules.push(delay_matched("Delay", 10, "InNet('A_P') or InNet('A_N') or InNet('REF')", Some(1.0)));
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{r}");
    let pair = find(list, "pair", "A");
    let reason = pair["reason"].as_str().unwrap_or_else(|| panic!("{pair}"));
    assert!(reason.contains("cannot take inter-pair growth yet") && reason.contains("Delay"), "{pair}");
    assert!(pair["track"].is_null() && pair["room"].is_null(), "{pair}");
    let single = find(list, "net", "REF");
    let reason = single["reason"].as_str().unwrap_or_else(|| panic!("{single}"));
    assert!(reason.contains("cannot resolve a target") && reason.contains("Delay"), "{single}");
    assert!(single["track"].is_null() && single["room"].is_null(), "{single}");
}

#[test]
fn a_positive_violation_too_small_to_fit_reports_a_reason_not_room() {
    const NAMES: [&str; 2] = ["SHORT", "LONG"];
    let mut f = Fixture::new(&NAMES, &[]);
    f.track_nm(0, 0.0, mm(0.1));
    f.track_nm(1, 1.0, mm(0.1) + 500);
    f.s.project.boards[0].rules.push(matched("Bus", 10, "InNet('SHORT') or InNet('LONG')", "0mm", false));
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0})).unwrap();
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let s = &list[0];
    assert_eq!(s["net"], json!("SHORT"));
    assert_eq!(s["current"], json!(mm(0.1)));
    assert_eq!(s["target"], json!(mm(0.1) + 500));
    assert_eq!(s["amount"], json!(500));
    assert!(s["reason"].is_string(), "{s}");
    assert!(s["track"].is_null() && s["layer"].is_null() && s["range"].is_null() && s["room"].is_null() && s["distance"].is_null(), "{s}");
}

#[test]
fn intra_mode_reports_the_45_degree_site_and_bounded_run() {
    let (mut f, i1, i2, track) = bend_fixture("0.05mm");
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra"})).unwrap();
    assert_eq!(r["board"], json!(0));
    assert_eq!(r["mode"], json!("intra"));
    let list = r["suggestions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let s = &list[0];
    assert_eq!(s["kind"], json!("intra"));
    assert_eq!(s["pair"], json!("D"));
    assert_eq!(s["net"], json!("D+"));
    assert_eq!(s["net_id"], json!(0));
    assert_eq!(s["partner"], json!("D-"));
    assert_eq!(s["partner_id"], json!(1));
    assert_eq!(s["position"], json!([i1.x, i1.y]));
    assert_eq!(s["layer"], json!("Top Layer"));
    assert_eq!(s["track"], json!(track));
    assert_eq!(s["range"], json!([[i1.x, i1.y], [i2.x, i2.y]]));
    let amount = s["amount"].as_i64().unwrap();
    assert!(amount > 0, "{s}");
    assert_eq!(s["target"].as_i64().unwrap(), s["current"].as_i64().unwrap() + amount);
    assert!(s["room"].as_i64().unwrap() >= amount, "{s}");
    assert_eq!(s["distance"], json!(0));
    assert!(s["reason"].is_null(), "{s}");
}

#[test]
fn intra_mode_unknown_pair_and_board_refuse_with_the_names() {
    let mut f = Fixture::new(&["D+", "D-", "CLK_P", "CLK_N"], &[("D", 0, 1), ("CLK", 2, 3)]);
    let before = f.s.project.clone();
    let e = f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra", "pair": "NOPE"})).unwrap_err().to_string();
    assert!(e.contains("no pair NOPE") && e.contains("D") && e.contains("CLK") && e.contains("Differential Pairs Editor"), "{e}");
    let e = f.s.run("pcb.tuning.suggest", json!({"board": 3, "mode": "intra"})).unwrap_err().to_string();
    assert!(e.contains("no board 3") && e.contains("1"), "{e}");
    assert_eq!(f.s.project, before);
}

#[test]
fn intra_mode_never_changes_the_project_or_session() {
    let (mut f, ..) = bend_fixture("0.05mm");
    let before = f.s.project.clone();
    let state = (f.s.dirty, f.s.edits, f.s.undo.len(), f.s.redo.len(), f.s.selection.clone());
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra", "pair": "D"})).unwrap();
    assert_eq!(f.s.project, before);
    assert_eq!((f.s.dirty, f.s.edits, f.s.undo.len(), f.s.redo.len(), f.s.selection.clone()), state);
    assert_eq!(r, f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra", "pair": "D"})).unwrap(), "deterministic");
}

#[test]
fn intra_mode_opposite_bends_cancel_without_suggestions() {
    let mut f = Fixture::new(&["D+", "D-"], &[("D", 0, 1)]);
    let w = mm(0.25) as f64;
    let gap = mm(0.2) as f64;
    let d = (w + gap) / 2.0 + 2.0;
    let t = (22.5_f64).to_radians().tan();
    let dt = (d * t).round() as i64;
    let dr = d.round() as i64;
    let width = mm(0.25);
    let left = [pt(0, dr), pt(mm(4.0) - dt, dr), pt(mm(6.0) - dt, mm(2.0) + dr), pt(mm(10.0), mm(2.0) + dr)];
    let right = [pt(0, -dr), pt(mm(4.0) + dt, -dr), pt(mm(6.0) + dt, mm(2.0) - dr), pt(mm(10.0), mm(2.0) - dr)];
    for seg in left.windows(2) {
        f.line(0, seg[0], seg[1], width);
    }
    for seg in right.windows(2) {
        f.line(1, seg[0], seg[1], width);
    }
    f.s.project.boards[0].rules.push(matched("Pair skew", 10, "InDifferentialPair('D')", "0.01mm", true));
    let before = f.s.project.clone();
    let r = f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra"})).unwrap();
    assert_eq!(r["mode"], json!("intra"));
    assert_eq!(r["suggestions"], json!([]), "{r}");
    assert_eq!(f.s.project, before);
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

#[test]
fn suggest_reports_nets_done_and_stops_when_cancelled() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let mut f = main_board();
    let heard = Arc::new(Mutex::new(vec![]));
    let to = heard.clone();
    let to: progress::Sink = Arc::new(move |step, done, total| {
        to.lock().unwrap().push((step.to_string(), done, total));
        true
    });
    progress::watch(to, || f.s.run("pcb.tuning.suggest", json!({"board": 0}))).unwrap();
    let heard = heard.lock().unwrap();
    assert!(!heard.is_empty(), "the report says how many nets it has done");
    assert!(heard[0].2 > 1, "{heard:?}");
    let done: Vec<usize> = heard.iter().map(|h| h.1).collect();
    assert_eq!(done, (0..done.len()).collect::<Vec<_>>(), "each net is reported in turn: {heard:?}");
    assert!(heard.iter().all(|h| h.0.contains("nets done")), "{heard:?}");
    drop(heard);

    let before = f.s.project.clone();
    let stop: progress::Sink = Arc::new(|_, _, _| false);
    let e = progress::watch(stop, || f.s.run("pcb.tuning.suggest", json!({"board": 0}))).unwrap_err().to_string();
    assert!(e.contains("cancelled"), "{e}");
    assert_eq!(f.s.project, before, "cancelling the read-only report changes nothing");
}

#[test]
fn suggest_reports_progress_and_cancels_when_there_is_nothing_to_suggest() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let mut f = Fixture::new(&["A"], &[]);
    let before = f.s.project.clone();
    for mode in ["inter", "intra"] {
        let heard = Arc::new(Mutex::new(vec![]));
        let to = heard.clone();
        let stop: progress::Sink = Arc::new(move |step, done, total| {
            to.lock().unwrap().push((step.to_string(), done, total));
            false
        });
        let e = progress::watch(stop, || f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": mode}))).unwrap_err().to_string();
        assert!(e.contains("cancelled"), "{mode}: {e}");
        assert!(!heard.lock().unwrap().is_empty(), "{mode}: the report says what it looked at");
        assert_eq!(f.s.project, before, "{mode}: cancelling the read-only report changes nothing");
    }
}

#[test]
fn intra_suggest_reports_pairs_done_and_stops_when_cancelled() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let (mut f, ..) = bend_fixture("0.05mm");
    let heard = Arc::new(Mutex::new(vec![]));
    let to = heard.clone();
    let to: progress::Sink = Arc::new(move |step, done, total| {
        to.lock().unwrap().push((step.to_string(), done, total));
        true
    });
    progress::watch(to, || f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra"}))).unwrap();
    let heard = heard.lock().unwrap();
    assert!(!heard.is_empty(), "the report says which pair it is working on");
    assert!(heard.iter().all(|h| h.0.contains("pairs done") && h.2 == 1), "{heard:?}");
    assert_eq!(heard.iter().map(|h| h.1).collect::<Vec<_>>(), vec![0], "{heard:?}");
    drop(heard);

    let before = f.s.project.clone();
    let stop: progress::Sink = Arc::new(|_, _, _| false);
    let e = progress::watch(stop, || f.s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra"}))).unwrap_err().to_string();
    assert!(e.contains("cancelled"), "{e}");
    assert_eq!(f.s.project, before, "cancelling the intra report changes nothing");
}
