//! pcb.tuning.apply: apply intra-pair and inter-pair or single-net tuning suggestions as editable
//! patterns, atomically.

use coppercraft_engine::Session;
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point, mm, pt};
use coppercraft_model::pcb::{DiffPair, Item, Kind, Layer, Net, NetId, Rule, RuleKind};
use coppercraft_model::rules::RuleValues;
use coppercraft_model::rules::values::MatchedLengths;
use coppercraft_route::{IntraSuggestion, TuneOptions, suggest_intra};
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let b = &mut s.project.boards[0];
    b.nets = vec![Net { name: "D+".into() }, Net { name: "D-".into() }];
    b.pairs = vec![DiffPair { name: "D".into(), positive: "D+".into(), negative: "D-".into() }];
    let mut r = Rule::new(RuleKind::MatchedLengths, "Pair skew", 10);
    r.set_scope1("InDifferentialPair('D')");
    r.set_values(&RuleValues::MatchedLengths(MatchedLengths { within_pair: Some(true), ..Default::default() }));
    r.set("TOLERANCE", "0.05mm");
    b.rules.push(r);
    s
}

fn track(s: &mut Session, net: &str, a: Point, b: Point) -> u64 {
    let id = s.project.new_id();
    let board = &mut s.project.boards[0];
    let n = board.net(net).unwrap();
    board.items.push(Item { id, origin: None, net: Some(n), kind: Kind::Track { layer: Layer::Copper(0), a, b, width: mm(0.254) } }.into());
    id.0
}

fn pad(s: &mut Session, net: &str, at: Point) {
    s.run("pcb.place.pad", json!({"board": 0, "at": [at.x, at.y], "size": ["0.3mm", "0.3mm"], "shape": "round", "name": "1", "net": net})).unwrap();
}

fn offset() -> (Coord, Coord) {
    let w = mm(0.254) as f64;
    let gap = mm(0.254) as f64;
    let d = (w + gap) / 2.0 + 2.0;
    let t = (22.5_f64).to_radians().tan();
    (d.round() as Coord, (d * t).round() as Coord)
}

/// One 45 degree bend, inner net D+ shorter than D-.
fn bend(s: &mut Session) -> (Point, Point) {
    let (d, dt) = offset();
    let sdist = (d as f64 / 2.0_f64.sqrt()).round() as Coord;
    let p0 = pt(0, d);
    let p1 = pt(mm(6.0) - dt, d);
    let p2 = pt(mm(10.0) - sdist, mm(4.0) + sdist);
    let q0 = pt(0, -d);
    let q1 = pt(mm(6.0) + dt, -d);
    let q2 = pt(mm(10.0) + sdist, mm(4.0) - sdist);
    for (a, b) in [(p0, p1), (p1, p2)] { track(s, "D+", a, b); }
    for (a, b) in [(q0, q1), (q1, q2)] { track(s, "D-", a, b); }
    for (net, at) in [("D+", p0), ("D+", p2), ("D-", q0), ("D-", q2)] { pad(s, net, at); }
    (p1, p2)
}

/// Two same-direction 45 degree bends in one pair, each a separate skew site.
fn two_bends(s: &mut Session) {
    let (d, dt) = offset();
    let p0 = pt(0, d);
    let p1 = pt(mm(6.0) - dt, d);
    let p2 = pt(mm(10.0) - d, mm(4.0) + dt);
    let p3 = pt(p2.x, mm(10.0));
    let q0 = pt(0, -d);
    let q1 = pt(mm(6.0) + dt, -d);
    let q2 = pt(mm(10.0) + d, mm(4.0) - dt);
    let q3 = pt(q2.x, mm(10.0));
    for (a, b) in [(p0, p1), (p1, p2), (p2, p3)] { track(s, "D+", a, b); }
    for (a, b) in [(q0, q1), (q1, q2), (q2, q3)] { track(s, "D-", a, b); }
    for (net, at) in [("D+", p0), ("D+", p3), ("D-", q0), ("D-", q3)] { pad(s, net, at); }
}

fn suggestion(s: &Session) -> IntraSuggestion {
    suggest_intra(&s.project.boards[0], NetId(0), NetId(1), &TuneOptions::default())
        .unwrap()
        .into_iter()
        .find(|x| x.track.is_some())
        .expect("an actionable suggestion")
}

fn identity(s: &IntraSuggestion) -> Value {
    let (a, b) = s.range.unwrap();
    json!({
        "net_id": s.net.0,
        "track": s.track.unwrap().0,
        "range": [[a.x, a.y], [b.x, b.y]],
        "amount": s.amount,
        "position": [s.position.x, s.position.y],
    })
}

fn ask(identity: &Value) -> Value {
    let mut p = identity.clone();
    p["board"] = json!(0);
    p["mode"] = json!("intra");
    p["pair"] = json!("D");
    p
}

fn error_kinds(b: &coppercraft_model::pcb::Board) -> Vec<(String, usize)> {
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for v in coppercraft_drc::check(b).into_iter().filter(|v| v.kind.severity() == "error") {
        *kinds.entry(format!("{:?}", v.kind)).or_default() += 1;
    }
    kinds.into_iter().collect()
}

#[test]
fn applies_a_45_degree_bend_suggestion_as_an_editable_pattern() {
    let mut s = session();
    let (i1, i2) = bend(&mut s);
    let sug = suggestion(&s);
    assert_eq!(sug.position, i1);
    assert_eq!(sug.range, Some((i1, i2)));
    let before = s.project.clone();
    let before_len = coppercraft_drc::net_length(&s.project.boards[0], sug.net);
    let r = s.run("pcb.tuning.apply", ask(&identity(&sug))).unwrap();
    assert_eq!(r["mode"], json!("intra"));
    assert_eq!(r["all"], json!(false));
    let applied = &r["applied"][0];
    assert_eq!(applied["net"], json!("D+"));
    assert_eq!(applied["net_id"], json!(sug.net.0));
    assert_eq!(applied["track"], json!(sug.track.unwrap().0));
    assert_eq!(applied["range"], json!([[i1.x, i1.y], [i2.x, i2.y]]));
    assert_eq!(applied["amount"], json!(sug.amount));
    assert_eq!(applied["target"], json!(sug.target));
    let ids: Vec<u64> = r["patterns"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert_eq!(ids.len(), 1, "{r}");
    let b = &s.project.boards[0];
    let t = b.tuning(Id(ids[0])).unwrap();
    assert_eq!(t.settings.target, Some(sug.target));
    assert_eq!(t.lanes.len(), 1);
    assert_eq!(b.lane_on(&t.lanes[0]).and_then(|x| x.0), Some(sug.net));
    let after_len = coppercraft_drc::net_length(b, sug.net);
    assert!(after_len > before_len);
    assert!((after_len - sug.target).abs() <= coppercraft_route::pattern::NEAR);
    let keep = |(k, _): &(String, usize)| k != "MatchedLength" && k != "DiffPair";
    assert_eq!(error_kinds(b).into_iter().filter(keep).collect::<Vec<_>>(), error_kinds(&before.boards[0]).into_iter().filter(keep).collect::<Vec<_>>());
    assert_eq!(coppercraft_drc::check(b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count(), 0);
    s.undo();
    assert_eq!(s.project, before, "applying is one undo step");
}

#[test]
fn the_whole_suggestion_from_the_report_is_accepted_as_is_and_one_undo_restores_copper() {
    let mut s = session();
    bend(&mut s);
    let report = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra", "pair": "D"})).unwrap();
    let suggestion = report["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reason"].is_null() && !x["track"].is_null())
        .cloned()
        .expect("an actionable intra suggestion");
    let before = s.project.clone();
    let net = NetId(suggestion["net_id"].as_u64().unwrap() as u32);
    let before_len = coppercraft_drc::net_length(&before.boards[0], net);

    let wrapped = json!({"board": 0, "mode": "intra", "pair": "D", "suggestion": suggestion.clone()});
    let r = s.run("pcb.tuning.apply", wrapped).unwrap();
    let ids: Vec<u64> = r["patterns"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert_eq!(ids.len(), 1, "{r}");
    assert!(coppercraft_drc::net_length(&s.project.boards[0], net) > before_len);
    s.undo();
    assert_eq!(s.project, before, "one undo restores the copper");

    let r = s.run("pcb.tuning.apply", suggestion).unwrap();
    let ids: Vec<u64> = r["patterns"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert_eq!(ids.len(), 1, "{r}");
    assert!(coppercraft_drc::net_length(&s.project.boards[0], net) > before_len);
    s.undo();
    assert_eq!(s.project, before, "one undo restores the copper when the report suggestion is passed straight in");
}

#[test]
fn a_stale_identity_is_refused_and_changes_nothing() {
    let mut s = session();
    bend(&mut s);
    let sug = suggestion(&s);
    let old_track = sug.track.unwrap();
    let new_id = s.project.new_id();
    for it in s.project.boards[0].items.iter_mut() {
        if it.id == old_track {
            it.id = new_id;
        }
    }
    let before = s.project.clone();
    let e = s.run("pcb.tuning.apply", ask(&identity(&sug))).unwrap_err().to_string();
    assert!(e.contains("stale") && e.contains("changed"), "{e}");
    assert_eq!(s.project, before, "a refused stale identity changes nothing");

    let mut s = session();
    bend(&mut s);
    let sug = suggestion(&s);
    let p = ask(&identity(&sug));
    s.run("pcb.tuning.apply", p.clone()).unwrap();
    let after_apply = s.project.clone();
    let edits = s.edits;
    let e = s.run("pcb.tuning.apply", p).unwrap_err().to_string();
    assert!(e.contains("stale") || e.contains("no intra-pair suggestion"), "{e}");
    assert_eq!(s.project, after_apply);
    assert_eq!(s.edits, edits, "a refusal adds no edit");
}

#[test]
fn a_partial_identity_is_refused_and_changes_nothing() {
    let mut s = session();
    bend(&mut s);
    let sug = suggestion(&s);
    let before = s.project.clone();
    let edits = s.edits;
    let flat = json!({
        "board": 0,
        "mode": "intra",
        "pair": "D",
        "net_id": sug.net.0,
        "track": sug.track.unwrap().0,
    });
    let e = s.run("pcb.tuning.apply", flat).unwrap_err().to_string();
    assert!(e.contains("needs all of") && e.contains("range"), "{e}");
    assert_eq!(s.project, before);
    let mut nested = identity(&sug);
    nested.as_object_mut().unwrap().remove("position");
    let p = json!({"board": 0, "mode": "intra", "pair": "D", "suggestion": nested});
    let e = s.run("pcb.tuning.apply", p).unwrap_err().to_string();
    assert!(e.contains("needs all of") && e.contains("position"), "{e}");
    assert_eq!(s.project, before);
    assert_eq!(s.edits, edits, "a refused partial identity adds no edit");
}

#[test]
fn an_unknown_pair_is_refused_and_changes_nothing() {
    let mut s = session();
    bend(&mut s);
    let before = s.project.clone();
    let e = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "intra", "pair": "NOPE"})).unwrap_err().to_string();
    assert!(e.contains("no differential pair NOPE") && e.contains("D+") && e.contains("D-"), "{e}");
    assert_eq!(s.project, before);
}

#[test]
fn no_room_fix_all_is_refused_and_changes_nothing() {
    let mut s = session();
    bend(&mut s);
    s.run("pcb.place.keepout", json!({"board": 0, "layer": "top", "a": ["5mm", "-1mm"], "b": ["11mm", "5mm"]})).unwrap();
    let before = s.project.clone();
    let e = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "intra", "pair": "D", "all": true})).unwrap_err().to_string();
    assert!(e.contains("no room"), "{e}");
    assert_eq!(s.project, before);
}

#[test]
fn a_suggestion_that_adds_a_new_drc_fault_is_refused_and_changes_nothing() {
    let mut s = session();
    bend(&mut s);
    let sug = suggestion(&s);
    let inner = coppercraft_drc::net_length(&s.project.boards[0], sug.net);
    let limit = inner + sug.amount / 2;
    s.run("rules.set", json!({
        "board": 0,
        "name": "D+ max",
        "kind": "Length",
        "scope1": "InNet('D+')",
        "values": {"MAXLIMIT": format!("{:.6}mm", limit as f64 / 1e6)}
    }))
    .unwrap();
    assert!(coppercraft_drc::check(&s.project.boards[0]).iter().all(|v| v.kind != coppercraft_drc::Kind::NetLength));
    let before = s.project.clone();
    let e = s.run("pcb.tuning.apply", ask(&identity(&sug))).unwrap_err().to_string();
    assert!(e.contains("DRC") && e.contains("net_length") && e.contains("nothing was changed"), "{e}");
    assert_eq!(s.project, before);
}

#[test]
fn fix_all_applies_every_site_and_is_one_undo_step() {
    let mut s = session();
    two_bends(&mut s);
    let before = s.project.clone();
    let initial = suggest_intra(&before.boards[0], NetId(0), NetId(1), &TuneOptions::default()).unwrap();
    assert_eq!(initial.iter().filter(|s| s.track.is_some()).count(), 2, "{initial:?}");
    let r = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "intra", "pair": "D", "all": true})).unwrap();
    let applied = r["applied"].as_array().unwrap();
    assert_eq!(applied.len(), 2, "{r}");
    assert_eq!(r["all"], json!(true));
    assert_eq!(r["patterns"].as_array().unwrap().len(), 2, "{r}");
    let b = &s.project.boards[0];
    assert_eq!(b.tunings.len(), 2);
    let limits = coppercraft_route::group_limits(b);
    let pair = limits.pairs.iter().find(|p| p.pair.pos == NetId(0) && p.pair.neg == NetId(1)).unwrap();
    assert!(!pair.over_own_limit && pair.intra_unresolved.is_empty(), "{pair:?}");
    assert_eq!(coppercraft_drc::check(b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count(), 0);
    let keep = |(k, _): &(String, usize)| k != "MatchedLength" && k != "DiffPair";
    let before_kinds = error_kinds(&before.boards[0]).into_iter().filter(keep).collect::<Vec<_>>();
    let after_kinds = error_kinds(b).into_iter().filter(keep).collect::<Vec<_>>();
    assert_eq!(after_kinds, before_kinds);
    s.undo();
    assert_eq!(s.project, before, "Fix All is one undo step");
}

fn inter_session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Inter apply"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": ["-5mm", "-10mm"], "b": ["45mm", "45mm"]})).unwrap();
    s
}

fn inter_straight(s: &mut Session, net: &str, len: Coord, y: Coord) {
    for x in [mm(5.0), mm(5.0) + len] {
        s.run("pcb.place.pad", json!({"board": 0, "at": [x, y], "size": ["0.5mm", "0.2mm"], "shape": "rect", "name": net, "net": net})).unwrap();
    }
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(5.0), y], [mm(5.0) + len, y]], "width": "0.254mm", "net": net})).unwrap();
}

fn inter_pair_at(s: &mut Session, name: &str, pos: &str, neg: &str, pos_len: Coord, neg_len: Coord, y: Coord) {
    inter_straight(s, pos, pos_len, y);
    inter_straight(s, neg, neg_len, y + 508_000);
    s.run("pcb.diff_pair.set", json!({"board": 0, "name": name, "positive": pos, "negative": neg})).unwrap();
}

fn inter_pair(s: &mut Session, name: &str, pos: &str, neg: &str, pos_len: Coord, neg_len: Coord) {
    let y = match name {
        "A" => mm(5.0),
        _ => mm(14.0),
    };
    inter_pair_at(s, name, pos, neg, pos_len, neg_len, y);
}

fn inter_rule(s: &mut Session, nets: &[&str], tolerance: &str) {
    let scope = nets.iter().map(|n| format!("InNet('{n}')")).collect::<Vec<_>>().join(" or ");
    s.run("rules.set", json!({"board": 0, "name": "Bus", "kind": "MatchedLengths", "scope1": scope, "values": {"TOLERANCE": tolerance}})).unwrap();
}

fn inter_pair_skew(s: &mut Session, pair: &str) {
    let name = format!("{pair} skew");
    let mut r = Rule::new(RuleKind::MatchedLengths, &name, 0);
    r.set_scope1(&format!("InDifferentialPair('{pair}')"));
    r.set_values(&RuleValues::MatchedLengths(MatchedLengths { within_pair: Some(true), ..Default::default() }));
    r.set("TOLERANCE", "0.01mm");
    s.project.boards[0].rules.push(r);
}

fn inter_pair_with_target() -> (Session, Value) {
    let mut s = inter_session();
    inter_pair(&mut s, "A", "A_P", "A_N", mm(20.0), mm(20.0) - 150_000);
    inter_pair(&mut s, "B", "B_P", "B_N", mm(22.0), mm(22.0));
    inter_rule(&mut s, &["A_P", "A_N", "B_P", "B_N"], "0.3mm");
    let r = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
    let suggestion = r["suggestions"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["pair"] == "A" && x["reason"].is_null()))
        .cloned()
        .unwrap_or_else(|| panic!("no fresh pair A suggestion: {r}"));
    (s, suggestion)
}

fn inter_three_pairs() -> Session {
    let mut s = inter_session();
    inter_pair_at(&mut s, "A", "A_P", "A_N", mm(20.0), mm(20.0) - 150_000, mm(5.0));
    inter_pair_at(&mut s, "B", "B_P", "B_N", mm(20.0), mm(20.0) - 150_000, mm(9.0));
    inter_pair_at(&mut s, "C", "C_P", "C_N", mm(22.0), mm(22.0), mm(14.0));
    inter_rule(&mut s, &["A_P", "A_N", "B_P", "B_N", "C_P", "C_N"], "0.3mm");
    s
}

#[test]
fn a_full_inter_pair_suggestion_applies_as_one_undo_step() {
    let (mut s, suggestion) = inter_pair_with_target();
    assert_eq!(suggestion["kind"], json!("pair"));
    assert!(suggestion["track"].is_number(), "{suggestion}");
    let before = s.project.clone();
    let before_undo = s.undo.len();
    let before_drc = coppercraft_drc::check(&before.boards[0]);
    let r = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "suggestion": suggestion.clone()})).unwrap();
    assert_eq!(r["mode"], json!("inter"));
    assert_eq!(r["kind"], json!("pair"));
    assert_eq!(r["rule"], json!("Bus"));
    assert_eq!(r["pair"], json!("A"));
    let ids: Vec<u64> = r["patterns"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert!(!ids.is_empty(), "{r}");
    let b = &s.project.boards[0];
    let t = b.tuning(Id(ids[0])).unwrap();
    assert_eq!(t.settings.target, Some(suggestion["target"].as_i64().unwrap()));
    assert_eq!(t.lanes.len(), 2, "pair pattern covers both lanes");
    assert_eq!(s.undo.len(), before_undo + 1, "one undo step");
    let after_drc = coppercraft_drc::check(b);
    let fresh: Vec<_> = after_drc.iter().filter(|v| !before_drc.iter().any(|old| old.message == v.message)).collect();
    assert!(fresh.is_empty(), "no new DRC after inter pair apply: {fresh:?}");
    assert!(after_drc.iter().all(|v| v.kind != coppercraft_drc::Kind::MatchedLength), "{after_drc:?}");
    s.undo();
    assert_eq!(s.project, before, "one undo restores the copper");
}

#[test]
fn a_full_single_net_inter_suggestion_applies_and_undoes() {
    let mut s = inter_session();
    inter_straight(&mut s, "S", mm(20.0), mm(5.0));
    inter_straight(&mut s, "REF", mm(22.0), mm(12.0));
    inter_rule(&mut s, &["S", "REF"], "0.3mm");
    let r = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
    let suggestion = r["suggestions"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["net"] == "S" && x["reason"].is_null()))
        .cloned()
        .unwrap_or_else(|| panic!("no fresh single-net S suggestion: {r}"));
    assert_eq!(suggestion["kind"], json!("net"));
    let before = s.project.clone();
    let before_undo = s.undo.len();
    let mut flat = suggestion.clone();
    flat["mode"] = json!("inter");
    let r = s.run("pcb.tuning.apply", flat).unwrap();
    assert_eq!(r["mode"], json!("inter"));
    assert_eq!(r["kind"], json!("net"));
    assert_eq!(r["net"], json!("S"));
    let ids: Vec<u64> = r["patterns"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert_eq!(ids.len(), 1, "{r}");
    let b = &s.project.boards[0];
    let after = coppercraft_drc::net_length(b, b.net("S").unwrap());
    let target = suggestion["target"].as_i64().unwrap();
    assert!((after - target).abs() <= coppercraft_route::pattern::NEAR, "single net reaches target: {after} vs {target}");
    assert_eq!(coppercraft_drc::net_length(b, b.net("REF").unwrap()), mm(22.0));
    assert_eq!(s.undo.len(), before_undo + 1, "one undo step");
    assert_eq!(coppercraft_drc::check(b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count(), 0);
    s.undo();
    assert_eq!(s.project, before, "one undo restores the copper");
}

#[test]
fn a_stale_inter_suggestion_is_refused_and_changes_nothing() {
    let (mut s, suggestion) = inter_pair_with_target();
    let before = s.project.clone();
    let edits = s.edits;
    let undo = s.undo.len();
    for (field, wrong_value) in [("target", json!(suggestion["target"].as_i64().unwrap() + 1)), ("track", json!(suggestion["track"].as_u64().unwrap() + 1)), ("rule", json!("Other"))] {
        let mut wrong = suggestion.clone();
        wrong.as_object_mut().unwrap().insert(field.to_string(), wrong_value);
        let e = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "suggestion": wrong})).unwrap_err().to_string();
        assert!(e.contains("stale") && e.contains(field) && e.contains("nothing was changed"), "{field}: {e}");
        assert_eq!(s.project, before, "{field}: stale refusal changes nothing");
        assert_eq!(s.edits, edits, "{field}: stale refusal adds no edit");
        assert_eq!(s.undo.len(), undo, "{field}: stale refusal adds no undo step");
    }
}

#[test]
fn pair_tuning_example_reports_then_applies_intra_and_inter_suggestions() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/pair-tuning/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();

    let nets = ["A_P", "A_N", "B_P", "B_N"];
    let lengths = |s: &Session| -> Vec<Coord> {
        let b = &s.project.boards[0];
        nets.iter().map(|n| coppercraft_drc::net_length(b, b.net(n).unwrap_or_else(|| panic!("no net {n}")))).collect()
    };
    let pads = |s: &Session| -> Vec<Id> {
        let mut ids: Vec<Id> = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Pad(_))).map(|i| i.id).collect();
        ids.sort_by_key(|id| id.0);
        ids
    };
    let before = s.project.clone();
    let before_lengths = lengths(&s);
    let before_pads = pads(&s);
    assert_eq!(before_pads.len(), 8, "the example has eight pads");
    let before_drc = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    assert_eq!(before_drc["capped"], json!(false), "{before_drc}");
    let found = before_drc["violations"].as_array().unwrap();
    assert!(!found.is_empty(), "the example starts with matched-length violations: {before_drc}");
    assert!(found.iter().all(|v| v["kind"] == "matched_length"), "only matched-length violations before tuning: {before_drc}");
    assert!(before_drc["errors"].as_u64().unwrap() > 0, "{before_drc}");
    let undo = s.undo.len();

    let intra = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra", "pair": "A"})).unwrap();
    assert_eq!(intra["board"], json!(0));
    assert_eq!(intra["mode"], json!("intra"));
    let skew = intra["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reason"].is_null() && !x["track"].is_null())
        .cloned()
        .expect("an actionable intra-pair suggestion for A");
    assert_eq!(skew["kind"], json!("intra"));
    assert_eq!(skew["pair"], json!("A"));
    assert_eq!(skew["net"], json!("A_P"));
    assert_eq!(skew["partner"], json!("A_N"));
    assert!(skew["target"].as_i64().unwrap() > skew["current"].as_i64().unwrap());
    assert!(skew["amount"].as_i64().unwrap() > 0);
    let intra_applied = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "intra", "pair": "A", "all": true})).unwrap();
    assert_eq!(intra_applied["mode"], json!("intra"));
    assert_eq!(intra_applied["all"], json!(true));
    assert!(!intra_applied["patterns"].as_array().unwrap().is_empty(), "{intra_applied}");
    assert_eq!(s.undo.len(), undo + 1, "intra Fix All is one undo step");

    let inter = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
    assert_eq!(inter["board"], json!(0));
    assert_eq!(inter["mode"], json!("inter"));
    let pair = inter["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "pair" && x["pair"] == "A")
        .cloned()
        .expect("a pair A suggestion for the Bus group");
    assert_eq!(pair["rule"], json!("Bus"));
    assert_eq!(pair["net"], json!("A_P"));
    assert_eq!(pair["partner"], json!("A_N"));
    assert!(pair["reason"].is_null(), "{pair}");
    assert!(pair["target"].as_i64().unwrap() > pair["current"].as_i64().unwrap());
    assert!(pair["track"].is_number() && pair["range"].as_array().map(|r| r.len()) == Some(2), "{pair}");
    let inter_applied = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "group": "Bus", "all": true})).unwrap();
    assert_eq!(inter_applied["mode"], json!("inter"));
    assert_eq!(inter_applied["all"], json!(true));
    assert_eq!(inter_applied["group"], json!("Bus"));
    let applied = inter_applied["applied"].as_array().unwrap();
    assert!(applied.iter().any(|x| x["kind"] == "pair" && x["pair"] == "A"), "{inter_applied}");
    assert!(!inter_applied["patterns"].as_array().unwrap().is_empty(), "{inter_applied}");
    assert_eq!(s.undo.len(), undo + 2, "group Fix All is one undo step");
    let done = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
    assert!(done["suggestions"].as_array().unwrap().is_empty(), "{done}");

    let after_lengths = lengths(&s);
    for (i, name) in nets.iter().enumerate() {
        assert!(after_lengths[i] >= before_lengths[i], "copper must not go missing on {name}: {} -> {}", before_lengths[i], after_lengths[i]);
        assert!(after_lengths[i] > 0, "net {name} still has copper");
    }
    assert!(after_lengths[0] > before_lengths[0] && after_lengths[1] > before_lengths[1], "pair A grew: {before_lengths:?} -> {after_lengths:?}");
    assert_eq!(pads(&s), before_pads, "no pad went missing");
    let after_drc = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    assert_eq!(after_drc["capped"], json!(false), "{after_drc}");
    assert_eq!(after_drc["count"], json!(0), "{after_drc}");
    assert_eq!(after_drc["errors"], json!(0), "{after_drc}");
    assert_eq!(after_drc["violations"].as_array().map(|v| v.len()), Some(0), "the pair example is DRC clean after Fix All: {after_drc}");

    s.undo();
    s.undo();
    assert_eq!(s.project, before, "undo restores the example board and its copper");
}

#[test]
fn a_new_inter_drc_fault_rolls_back_the_whole_apply() {
    let (mut s, suggestion) = inter_pair_with_target();
    let before_len = {
        let b = &s.project.boards[0];
        coppercraft_drc::net_length(b, b.net("A_P").unwrap())
    };
    let limit = before_len + suggestion["amount"].as_i64().unwrap() / 2;
    s.run("rules.set", json!({
        "board": 0,
        "name": "A_P max",
        "kind": "Length",
        "scope1": "InNet('A_P')",
        "values": {"MAXLIMIT": format!("{:.6}mm", limit as f64 / 1e6)}
    }))
    .unwrap();
    assert!(coppercraft_drc::check(&s.project.boards[0]).iter().all(|v| v.kind != coppercraft_drc::Kind::NetLength));
    let before = s.project.clone();
    let edits = s.edits;
    let undo = s.undo.len();
    let e = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "suggestion": suggestion})).unwrap_err().to_string();
    assert!(e.contains("DRC") && e.contains("net_length") && e.contains("nothing was changed"), "{e}");
    assert_eq!(s.project, before, "rollback restores the copper and rules");
    assert_eq!(s.edits, edits, "a refused apply adds no edit");
    assert_eq!(s.undo.len(), undo, "a refused apply adds no undo step");
}

#[test]
fn inter_group_fix_all_applies_every_suggestion_and_is_one_undo_step() {
    let mut s = inter_three_pairs();
    let before = s.project.clone();
    let edits = s.edits;
    let undo = s.undo.len();
    let r = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "group": "Bus", "all": true})).unwrap();
    assert_eq!(r["mode"], json!("inter"));
    assert_eq!(r["all"], json!(true));
    assert_eq!(r["rule"], json!("Bus"));
    assert_eq!(r["group"], json!("Bus"));
    let applied = r["applied"].as_array().unwrap();
    assert_eq!(applied.len(), 2, "{r}");
    assert_eq!(r["patterns"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(s.edits, edits + 1, "Fix All is one command edit");
    assert_eq!(s.undo.len(), undo + 1, "Fix All is one undo step");
    let b = &s.project.boards[0];
    assert_eq!(coppercraft_drc::check(b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count(), 0);
    let fresh = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
    assert!(fresh["suggestions"].as_array().unwrap().is_empty(), "group Fix All leaves no stale viable suggestion: {fresh}");
    s.undo();
    assert_eq!(s.project, before, "one undo restores the board");
}

#[test]
fn inter_group_fix_all_failure_after_success_restores_state_and_redo_history() {
    let mut s = inter_three_pairs();
    let b_p = s.project.boards[0].net("B_P").unwrap();
    let limit = coppercraft_drc::net_length(&s.project.boards[0], b_p) + mm(1.0);
    s.run(
        "rules.set",
        json!({
            "board": 0,
            "name": "B_P max",
            "kind": "Length",
            "scope1": "InNet('B_P')",
            "values": {"MAXLIMIT": format!("{:.6}mm", limit as f64 / 1e6)}
        }),
    )
    .unwrap();
    s.run(
        "rules.set",
        json!({
            "board": 0,
            "name": "Dummy",
            "kind": "Length",
            "scope1": "InNet('C_P')",
            "values": {"MAXLIMIT": "50mm"}
        }),
    )
    .unwrap();
    s.undo();
    let first_id = s.project.boards[0].items.first().map(|i| i.id.0).unwrap();
    s.selection = vec![coppercraft_engine::Sel::Board { board: 0, id: first_id }];
    let report = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
    let before = s.project.clone();
    let edits = s.edits;
    let undo: Vec<String> = s.undo.iter().map(|(name, ..)| name.clone()).collect();
    let redo: Vec<_> = s.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
    let selection = s.selection.clone();
    let dirty = s.dirty;
    assert!(!redo.is_empty(), "the test has redo history to lose");

    let e = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "group": "Bus", "all": true})).unwrap_err().to_string();
    assert!(e.contains("DRC") && e.contains("nothing was changed"), "{e}");
    assert_eq!(s.project, before, "rollback removes the earlier applied suggestion");
    assert_eq!(s.edits, edits, "a refused Fix All adds no edit");
    assert_eq!(s.undo.iter().map(|(name, ..)| name.clone()).collect::<Vec<_>>(), undo, "undo history unchanged");
    assert_eq!(s.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), redo, "existing redo history unchanged");
    assert_eq!(s.selection, selection, "selection unchanged");
    assert_eq!(s.dirty, dirty, "dirty state unchanged");
    let after = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
    assert_eq!(after, report, "refused Fix All leaves fresh suggestion state unchanged");
}

#[test]
fn inter_group_fix_all_refuses_mixed_blocked_and_viable_reports_and_rolls_back() {
    let mut blocked_first = vec![];
    for pair in ["A", "B"] {
        let mut s = inter_three_pairs();
        inter_pair_skew(&mut s, pair);
        s.run(
            "rules.set",
            json!({
                "board": 0,
                "name": "Dummy",
                "kind": "Length",
                "scope1": "InNet('C_P')",
                "values": {"MAXLIMIT": "50mm"}
            }),
        )
        .unwrap();
        s.undo();
        let first_id = s.project.boards[0].items.first().map(|i| i.id.0).unwrap();
        s.selection = vec![coppercraft_engine::Sel::Board { board: 0, id: first_id }];
        let report = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
        let list = report["suggestions"].as_array().unwrap();
        let blocked_at = list.iter().position(|v| v["reason"].is_string()).unwrap_or_else(|| panic!("no blocked suggestion for pair {pair}: {report}"));
        let viable_at = list.iter().position(|v| v["reason"].is_null() && v["track"].is_number()).unwrap_or_else(|| panic!("no viable sibling for pair {pair}: {report}"));
        blocked_first.push(blocked_at < viable_at);

        let before = s.project.clone();
        let edits = s.edits;
        let undo: Vec<String> = s.undo.iter().map(|(name, ..)| name.clone()).collect();
        let redo: Vec<_> = s.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
        let selection = s.selection.clone();
        let dirty = s.dirty;
        assert!(!redo.is_empty(), "the test has redo history to lose");

        let e = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "group": "Bus", "all": true})).unwrap_err().to_string();
        assert!(e.contains("own MatchedLengths limit") && e.contains("nothing was changed"), "{e}");
        assert_eq!(s.project, before, "rollback restores the mixed-report Fix All state for pair {pair}");
        assert_eq!(s.edits, edits, "a refused mixed-report Fix All adds no edit");
        assert_eq!(s.undo.iter().map(|(name, ..)| name.clone()).collect::<Vec<_>>(), undo, "undo history unchanged");
        assert_eq!(s.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), redo, "existing redo history unchanged");
        assert_eq!(s.selection, selection, "selection unchanged");
        assert_eq!(s.dirty, dirty, "dirty state unchanged");
        let after = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap();
        assert_eq!(after, report, "refused mixed-report Fix All leaves fresh suggestion state unchanged");
    }
    assert!(blocked_first.contains(&true) && blocked_first.contains(&false), "both mixed report orders are covered: {blocked_first:?}");
}

#[test]
fn inter_group_fix_all_refuses_without_a_group() {
    let (mut s, _) = inter_pair_with_target();
    let before = s.project.clone();
    let e = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "all": true})).unwrap_err().to_string();
    assert!(e.contains("group") && e.contains("rule") && e.contains("nothing was changed"), "{e}");
    assert_eq!(s.project, before);
}

#[test]
fn inter_group_fix_all_undo_restores_the_board_at_the_history_cap() {
    let mut s = inter_three_pairs();
    let nets = ["A_P", "A_N", "B_P", "B_N", "C_P", "C_N"];
    let mut tolerance = "0.31mm";
    while s.undo.len() < coppercraft_engine::UNDO_LIMIT {
        inter_rule(&mut s, &nets, tolerance);
        tolerance = if tolerance == "0.3mm" { "0.31mm" } else { "0.3mm" };
    }
    inter_rule(&mut s, &nets, "0.3mm");
    assert_eq!(s.undo.len(), coppercraft_engine::UNDO_LIMIT, "the fixture fills the undo history to its cap");
    let before = s.project.clone();
    let edits = s.edits;
    let r = s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "rule": "Bus", "all": true})).unwrap();
    assert_eq!(r["applied"].as_array().unwrap().len(), 2, "the small group completes in two edits: {r}");
    assert_eq!(s.edits, edits + 1, "Fix All is one command edit");
    assert_eq!(s.undo.len(), coppercraft_engine::UNDO_LIMIT, "Fix All adds one undo step even at the history cap");
    assert_eq!(coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count(), 0);
    s.undo();
    assert_eq!(s.project, before, "one undo restores the board");
}

#[test]
fn fix_all_reports_rounds_and_cancelling_restores_the_board() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let mut s = inter_three_pairs();
    let heard = Arc::new(Mutex::new(vec![]));
    let to = heard.clone();
    let to: progress::Sink = Arc::new(move |step, done, total| {
        to.lock().unwrap().push((step.to_string(), done, total));
        true
    });
    let r = progress::watch(to, || s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "group": "Bus", "all": true})));
    assert!(r.is_ok(), "{r:?}");
    let heard = heard.lock().unwrap();
    assert!(heard.iter().any(|h| h.0.contains("round 1 of")), "{heard:?}");
    assert!(heard.iter().any(|h| h.0.contains("nets done")), "{heard:?}");
    drop(heard);

    let mut s = inter_three_pairs();
    let before = s.project.clone();
    let edits = s.edits;
    let stop: progress::Sink = Arc::new(|step, _, _| !step.contains("round 2"));
    let e = progress::watch(stop, || s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "group": "Bus", "all": true}))).unwrap_err().to_string();
    assert!(e.contains("cancelled"), "{e}");
    assert_eq!(s.project, before, "cancelling Fix All restores the board");
    assert_eq!(s.edits, edits, "cancelling Fix All adds no edit");

    let mut s = session();
    two_bends(&mut s);
    let before = s.project.clone();
    let edits = s.edits;
    let stop: progress::Sink = Arc::new(|step, _, _| !step.contains("round 2"));
    let e = progress::watch(stop, || s.run("pcb.tuning.apply", json!({"board": 0, "mode": "intra", "pair": "D", "all": true}))).unwrap_err().to_string();
    assert!(e.contains("cancelled"), "{e}");
    assert_eq!(s.project, before, "cancelling intra Fix All restores the board");
    assert_eq!(s.edits, edits, "cancelling intra Fix All adds no edit");
}

#[test]
fn cancelling_during_a_fix_all_rule_check_restores_the_board() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let cancelling = |s: &mut Session, params: Value, stop_on: &str| {
        let heard = Arc::new(Mutex::new(vec![]));
        let to = heard.clone();
        let want = stop_on.to_string();
        let stop: progress::Sink = Arc::new(move |step, done, total| {
            to.lock().unwrap().push((step.to_string(), done, total));
            !step.contains(&want)
        });
        let e = progress::watch(stop, || s.run("pcb.tuning.apply", params)).unwrap_err().to_string();
        assert!(e.contains("cancelled"), "{e}");
        let heard = heard.lock().unwrap();
        assert!(heard.iter().any(|h| h.0.contains(&stop_on)), "the rule check reports progress: {heard:?}");
    };
    for stop_on in ["checking design rules after tuning", "checked design rules after tuning"] {
        let mut s = session();
        two_bends(&mut s);
        let before = s.project.clone();
        let (edits, undo) = (s.edits, s.undo.len());
        cancelling(&mut s, json!({"board": 0, "mode": "intra", "pair": "D", "all": true}), stop_on);
        assert_eq!(s.project, before, "{stop_on}: cancelling the intra rule check restores the board");
        assert_eq!((s.edits, s.undo.len()), (edits, undo), "{stop_on}: cancelling the intra rule check adds no edit or undo step");
        let mut s = inter_three_pairs();
        let before = s.project.clone();
        let (edits, undo) = (s.edits, s.undo.len());
        cancelling(&mut s, json!({"board": 0, "mode": "inter", "group": "Bus", "all": true}), stop_on);
        assert_eq!(s.project, before, "{stop_on}: cancelling the inter rule check restores the board");
        assert_eq!((s.edits, s.undo.len()), (edits, undo), "{stop_on}: cancelling the inter rule check adds no edit or undo step");
    }
}

#[test]
fn cancelling_during_a_single_apply_rule_check_restores_the_board() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let cancelling = |s: &mut Session, params: Value, stop_on: &str| {
        let heard = Arc::new(Mutex::new(vec![]));
        let to = heard.clone();
        let want = stop_on.to_string();
        let stop: progress::Sink = Arc::new(move |step, done, total| {
            to.lock().unwrap().push((step.to_string(), done, total));
            !step.contains(&want)
        });
        let e = progress::watch(stop, || s.run("pcb.tuning.apply", params)).unwrap_err().to_string();
        assert!(e.contains("cancelled"), "{e}");
        let heard = heard.lock().unwrap();
        assert!(heard.iter().any(|h| h.0.contains(&stop_on)), "the rule check reports progress: {heard:?}");
    };
    for stop_on in [
        "checking design rules before tuning",
        "checked design rules before tuning",
        "checking design rules after tuning",
        "checked design rules after tuning",
    ] {
        let mut s = session();
        bend(&mut s);
        let sug = suggestion(&s);
        let before = s.project.clone();
        let (edits, undo, redo, dirty, selection) = (s.edits, s.undo.len(), s.redo.len(), s.dirty, s.selection.clone());
        cancelling(&mut s, ask(&identity(&sug)), stop_on);
        assert_eq!(s.project, before, "{stop_on}: cancelling intra single apply restores the board");
        assert_eq!((s.edits, s.undo.len(), s.redo.len(), s.dirty), (edits, undo, redo, dirty), "{stop_on}: cancelling intra single apply adds no edit or undo step");
        assert_eq!(s.selection, selection, "{stop_on}: selection unchanged");

        let (mut s, suggestion) = inter_pair_with_target();
        let before = s.project.clone();
        let (edits, undo, redo, dirty, selection) = (s.edits, s.undo.len(), s.redo.len(), s.dirty, s.selection.clone());
        cancelling(&mut s, json!({"board": 0, "mode": "inter", "suggestion": suggestion}), stop_on);
        assert_eq!(s.project, before, "{stop_on}: cancelling inter single apply restores the board");
        assert_eq!((s.edits, s.undo.len(), s.redo.len(), s.dirty), (edits, undo, redo, dirty), "{stop_on}: cancelling inter single apply adds no edit or undo step");
        assert_eq!(s.selection, selection, "{stop_on}: selection unchanged");
    }
}

#[test]
fn cancelling_suggest_inside_an_apply_is_reported_as_cancelled() {
    use coppercraft_model::progress;
    use std::sync::Arc;
    let stop: progress::Sink = Arc::new(|step, _, _| !step.contains("Suggesting length tuning"));
    let (mut s, suggestion) = inter_pair_with_target();
    let before = s.project.clone();
    let (edits, undo) = (s.edits, s.undo.len());
    let e = progress::watch(stop.clone(), || s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "suggestion": suggestion}))).unwrap_err().to_string();
    assert_eq!(e, "cancelled", "single inter apply reports Cancel, not a stale suggestion");
    assert_eq!(s.project, before, "cancelling during the suggestion report restores the board");
    assert_eq!((s.edits, s.undo.len()), (edits, undo), "cancelling during the suggestion report adds no edit or undo step");
    let mut s = inter_three_pairs();
    let before = s.project.clone();
    let (edits, undo) = (s.edits, s.undo.len());
    let e = progress::watch(stop, || s.run("pcb.tuning.apply", json!({"board": 0, "mode": "inter", "group": "Bus", "all": true}))).unwrap_err().to_string();
    assert_eq!(e, "cancelled", "inter Fix All reports Cancel, not a malformed or failed group");
    assert_eq!(s.project, before, "cancelling during a Fix All report restores the board");
    assert_eq!((s.edits, s.undo.len()), (edits, undo), "cancelling during a Fix All report adds no edit or undo step");
}
