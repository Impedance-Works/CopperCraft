//! A net in more than one net class: each class has a directive of its own, or they share one.

use crate::temp_project::{run, temp};
use coppercraft_engine::Session;
use coppercraft_model::sch::{Kind, ParameterSet};
use coppercraft_model::{Id, Param};
use serde_json::{Value, json};

const SET: &str = "sch.tools.set_net_parameter";
const UPDATE: &str = "pcb.update_from_schematic";

/// Two resistors joined by the net SIG, on a sheet and a board. The id is that of the wire.
fn session() -> (Session, u64) {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Top"}));
    for (x, d) in [("1300mil", "R1"), ("2000mil", "R2")] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": d}));
    }
    let wire = run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "1000mil"], ["1800mil", "1000mil"]]}))["id"].as_u64().unwrap();
    run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": ["1600mil", "1000mil"], "text": "SIG"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, UPDATE, json!({}));
    (s, wire)
}

/// The same with SIG in Fast and in Hot. The ids are those of the two directives.
fn two() -> (Session, u64, u64) {
    let (mut s, wire) = session();
    let a = run(&mut s, SET, json!({"sheet": 0, "item": wire, "name": "ClassName", "value": "Fast"}));
    let b = run(&mut s, SET, json!({"sheet": 0, "item": wire, "name": "ClassName", "value": "Hot", "directive": "new"}));
    let id = |v: Value| v["item"].as_u64().unwrap();
    (s, id(a), id(b))
}

fn sets(s: &Session) -> Vec<(u64, &ParameterSet)> {
    s.project.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let Kind::ParameterSet(p) = &i.kind { Some((i.id.0, p)) } else { None }).collect()
}

/// Each directive, with the values on it.
fn drawn(s: &Session) -> Vec<(u64, Vec<&str>)> {
    sets(s).into_iter().map(|(id, p)| (id, p.params.iter().map(|q| q.value.as_str()).collect())).collect()
}

/// The classes on the board that have SIG in them.
fn classes(s: &Session) -> Vec<&str> {
    let mut on: Vec<&str> = s.project.boards[0].classes.iter().filter(|c| c.nets.iter().any(|n| n == "SIG")).map(|c| c.name.as_str()).collect();
    on.sort_unstable();
    on
}

/// What Update PCB is about to do, as its list shows it.
fn preview(s: &mut Session) -> String {
    run(s, UPDATE, json!({"preview": true}))["changes"].to_string()
}

fn refused(s: &mut Session, v: Value) -> String {
    let before = s.project.clone();
    let e = s.run(SET, v).unwrap_err().to_string();
    assert!(s.project == before, "{e}");
    e
}

#[test]
fn a_second_class_has_its_own_directive_and_both_reach_the_board() {
    let (mut s, a, b) = two();
    assert_eq!(drawn(&s), [(a, vec!["Fast"]), (b, vec!["Hot"])]);
    assert_ne!(sets(&s)[0].1.at, sets(&s)[1].1.at, "the two flags do not cover each other");
    let list = preview(&mut s);
    assert!(list.contains("Fast") && list.contains("Hot"), "{list}");
    run(&mut s, UPDATE, json!({}));
    assert_eq!(classes(&s), ["Fast", "Hot"]);
    assert_eq!(preview(&mut s), "[]");
    let board = s.project.boards[0].clone();
    run(&mut s, UPDATE, json!({}));
    assert!(s.project.boards[0] == board, "a second update changes nothing");
}

#[test]
fn one_more_class_is_named_before_the_update_and_taken_out_alone() {
    let (mut s, wire) = session();
    run(&mut s, SET, json!({"sheet": 0, "item": wire, "name": "ClassName", "value": "Fast"}));
    run(&mut s, UPDATE, json!({}));
    let hot = run(&mut s, SET, json!({"net": "SIG", "name": "Net Class", "value": "Hot", "directive": "new"}));
    let list = preview(&mut s);
    assert!(list.contains("Hot") && !list.contains("Fast"), "{list}");
    run(&mut s, UPDATE, json!({}));
    assert_eq!(classes(&s), ["Fast", "Hot"]);
    run(&mut s, SET, json!({"sheet": 0, "directive": hot["item"], "name": "ClassName", "value": ""}));
    let list = preview(&mut s);
    assert!(list.contains("Hot") && !list.contains("Fast"), "{list}");
    run(&mut s, UPDATE, json!({}));
    assert_eq!(classes(&s), ["Fast"]);
}

#[test]
fn a_directive_is_changed_and_removed_alone_and_undone() {
    let (mut s, a, b) = two();
    let r = run(&mut s, SET, json!({"sheet": 0, "directive": b, "name": "ClassName", "value": "Warm"}));
    assert_eq!((&r["net"], &r["nets"], r["item"].as_u64()), (&json!("SIG"), &json!(["SIG"]), Some(b)));
    assert_eq!(drawn(&s), [(a, vec!["Fast"]), (b, vec!["Warm"])]);
    run(&mut s, SET, json!({"sheet": 0, "directive": a, "name": "ClassName", "value": ""}));
    assert_eq!(drawn(&s), [(b, vec!["Warm"])]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(drawn(&s), [(a, vec!["Fast"]), (b, vec!["Warm"])]);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(drawn(&s), [(a, vec!["Fast"])]);
}

/// KiCad labels and newer Altium sheets can have several classes on one directive.
#[test]
fn two_classes_on_one_directive_are_told_apart_by_their_value() {
    let (mut s, a, b) = two();
    run(&mut s, SET, json!({"sheet": 0, "directive": b, "name": "ClassName", "value": ""}));
    let item = s.project.sheets[0].items.iter_mut().find(|i| i.id == Id(a)).unwrap();
    let Kind::ParameterSet(p) = &mut item.kind else { unreachable!() };
    p.params.push(Param { name: "ClassName".into(), value: "Hot".into() });
    run(&mut s, UPDATE, json!({}));
    assert_eq!(classes(&s), ["Fast", "Hot"]);
    let e = refused(&mut s, json!({"sheet": 0, "directive": a, "name": "ClassName", "value": "Warm"}));
    assert!(e.contains("old_value") && e.contains("`Fast` and `Hot`"), "{e}");
    run(&mut s, SET, json!({"sheet": 0, "directive": a, "name": "ClassName", "old_value": "Hot", "value": "Warm"}));
    assert_eq!(drawn(&s), [(a, vec!["Fast", "Warm"])]);
    run(&mut s, SET, json!({"sheet": 0, "directive": a, "name": "ClassName", "old_value": "Fast", "value": ""}));
    assert_eq!(drawn(&s), [(a, vec!["Warm"])]);
    run(&mut s, UPDATE, json!({}));
    assert_eq!(classes(&s), ["Warm"]);
}

#[test]
fn what_cannot_be_done_is_refused_with_the_reason() {
    let (mut s, a, _) = two();
    let wire = s.project.sheets[0].items.iter().find(|i| matches!(i.kind, Kind::Wire { .. })).unwrap().id.0;
    for (v, says) in [
        (json!({"net": "SIG", "name": "ClassName", "value": "Hot", "directive": "new"}), "already in net class `Hot`"),
        (json!({"net": "SIG", "name": "ClassName", "value": "", "directive": "new"}), "needs a `value`"),
        (json!({"net": "SIG", "name": "ClassName", "value": "X", "directive": "other"}), "or \"new\""),
        (json!({"net": "SIG", "name": "ClassName", "value": "X", "old_value": "Hot"}), "as `directive` too"),
        (json!({"sheet": 0, "directive": wire, "name": "ClassName", "value": "X"}), "is not a Parameter Set directive"),
        (json!({"sheet": 0, "item": wire, "directive": a, "name": "ClassName", "value": "X"}), "not both"),
        (json!({"sheet": 0, "directive": a, "name": "Voltage", "value": ""}), "nothing to remove"),
        (json!({"sheet": 0, "directive": a, "name": "ClassName", "old_value": "Hot", "value": "X"}), "no `ClassName` of `Hot`"),
        (json!({"net": "OTHER", "directive": a, "name": "ClassName", "value": "X"}), "not on `OTHER`"),
    ] {
        let e = refused(&mut s, v.clone());
        assert!(e.contains(says), "{v}: {e}");
    }
    run(&mut s, SET, json!({"net": "SIG", "name": "Voltage", "value": "5"}));
    let e = refused(&mut s, json!({"net": "SIG", "name": "Voltage", "value": "6", "directive": "new"}));
    assert!(e.contains("only net classes"), "{e}");
}

#[test]
fn a_call_without_a_directive_still_sets_the_one_class() {
    let (mut s, a, _) = two();
    run(&mut s, SET, json!({"net": "SIG", "name": "ClassName", "value": "Only"}));
    assert_eq!(drawn(&s), [(a, vec!["Only"])]);
    run(&mut s, SET, json!({"net": "SIG", "name": "ClassName", "value": ""}));
    assert!(drawn(&s).is_empty());
}

#[test]
fn a_blanket_can_give_its_nets_two_classes() {
    let (mut s, _) = session();
    let blanket = run(&mut s, "sch.place.directives.blanket", json!({"sheet": 0, "a": ["1400mil", "800mil"], "b": ["1900mil", "1200mil"]}))["id"].clone();
    for (x, class) in [("1500mil", "Fast"), ("1700mil", "Hot")] {
        run(&mut s, "sch.place.directives.parameter_set", json!({"sheet": 0, "at": [x, "800mil"], "params": {"ClassName": class}}));
    }
    let r = run(&mut s, "sch.blanket.nets", json!({"sheet": 0, "id": blanket}));
    assert_eq!((&r["class"], &r["more_classes"]), (&json!("Fast"), &json!(["Hot"])));
    let list = preview(&mut s);
    assert!(list.contains("Fast") && list.contains("Hot"), "{list}");
    run(&mut s, UPDATE, json!({}));
    assert_eq!(classes(&s), ["Fast", "Hot"]);
    assert_eq!(preview(&mut s), "[]");
}

#[test]
fn an_altium_sheet_with_two_gives_both() {
    let (mut s, ..) = two();
    let dir = temp("two-net-classes");
    let r = run(&mut s, "export.altium", json!({"dir": &*dir}));
    let prj = r["files"].as_array().unwrap().iter().filter_map(Value::as_str).find(|f| f.ends_with(".PrjPcb")).unwrap();
    let mut back = coppercraft_engine::session();
    run(&mut back, "project.import_altium", json!({"path": dir.join(prj)}));
    assert_eq!(drawn(&back).into_iter().map(|(_, v)| v).collect::<Vec<_>>(), [["Fast"], ["Hot"]]);
    for b in &mut back.project.boards {
        b.classes.clear();
    }
    run(&mut back, UPDATE, json!({}));
    assert_eq!(classes(&back), ["Fast", "Hot"]);
    assert_eq!(preview(&mut back), "[]");
}
