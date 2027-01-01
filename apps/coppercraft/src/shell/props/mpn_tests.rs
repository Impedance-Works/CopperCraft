//! The MPN row of a placed schematic part in Properties.

use super::MIXED;
use super::tests::{frame_texts, has, shell, words};
use crate::shell::focus::tests::Rig;
use crate::shell::{DocKind, Shell};
use coppercraft_engine::Sel;
use coppercraft_model::{param, sch};
use egui::{Event, Key, pos2};
use serde_json::{Value, json};

fn place(s: &mut Shell, part: &str, designator: &str, value: &str) -> (usize, u64) {
    let sheet = s.sheet_index().expect("a sheet");
    let p = json!({"sheet": sheet, "part": part, "at": ["1000mil", "1000mil"], "designator": designator, "value": value, "find_mpn": false});
    let id = s.session.run("sch.place.part", p).unwrap()["id"].as_u64().unwrap();
    (sheet, id)
}

fn select(s: &mut Shell, sheet: usize, ids: &[u64]) {
    s.session.selection = ids.iter().map(|id| Sel::Sheet { sheet, id: *id }).collect();
}

fn component<'a>(s: &'a Shell, designator: &str) -> &'a sch::Component {
    s.session.project.sch_components().map(|c| c.1).find(|c| c.designator == designator).unwrap_or_else(|| panic!("no {designator}"))
}

fn suggestion(s: &mut Shell, designator: &str) -> Value {
    let r = s.session.run("library.mpns", json!({"designator": designator})).unwrap();
    r["mpns"].as_array().and_then(|a| a.first()).cloned().unwrap_or_else(|| panic!("no suggestion for {designator}: {r}"))
}

fn pick_of(s: &Value) -> Value {
    json!({"mpn": s["mpn"], "manufacturer": s["manufacturer"], "lcsc": s["lcsc"]})
}

#[test]
fn a_part_with_no_mpn_shows_none_and_a_suggestion_sets_its_order_fields() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, id) = place(&mut s, "RES-0603", "R1", "10k");
    let before = component(&s, "R1").clone();
    select(&mut s, sheet, &[id]);
    assert_eq!(s.prop("mpn").as_deref(), Some(""));
    let shown = words(&mut s);
    assert!(has(&shown, "None"), "an empty MPN shows None: {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    let sug = suggestion(&mut s, "R1");
    let listed = s.pn.props.as_ref().and_then(|v| v.lists.mpns.as_deref()).expect("suggestions were asked for");
    assert!(listed.iter().any(|x| x["mpn"] == sug["mpn"]), "{listed:?}");

    s.set_prop("mpn", pick_of(&sug));
    let after = component(&s, "R1");
    assert_eq!(param(&after.params, "MPN"), sug["mpn"].as_str());
    assert_eq!(param(&after.params, "Manufacturer"), sug["manufacturer"].as_str());
    if let Some(lcsc) = sug["lcsc"].as_str() {
        assert_eq!(param(&after.params, "LCSC"), Some(lcsc));
    }
    assert_eq!(after.lib_ref, before.lib_ref);
    assert_eq!(after.symbol, before.symbol);
    assert_eq!(after.footprints, before.footprints);
    assert_eq!(after.designator, before.designator);
    assert_eq!(param(&after.params, "Value"), param(&before.params, "Value"));
    assert_eq!(s.prop("mpn").as_deref(), sug["mpn"].as_str());
}

fn pick_component(r: &mut Rig, index: usize) -> u64 {
    let id = r.s.session.project.sheets[0].items.iter().filter(|i| matches!(i.kind, sch::Kind::Component(_))).nth(index).unwrap().id.0;
    r.s.session.selection = vec![Sel::Sheet { sheet: 0, id }];
    for _ in 0..3 {
        r.frame(vec![]);
    }
    id
}

fn focus_mpn(r: &mut Rig) {
    let texts = frame_texts(r, vec![]);
    let rect = texts.iter().find(|t| t.0 == "MPN" && t.1.left() > 700.0).expect("MPN row").1;
    for at in [pos2(rect.left() + 120.0, rect.center().y), pos2(rect.left() + 30.0, rect.bottom() + 20.0)] {
        r.click(at);
        if r.ctx.text_edit_focused() {
            return;
        }
    }
    panic!("the MPN box took no clicks");
}

fn component_by_id(s: &Shell, id: u64) -> &sch::Component {
    let item = s.session.project.sheets[0].items.iter().find(|i| i.id.0 == id).expect("item");
    match &item.kind {
        sch::Kind::Component(c) => c,
        _ => panic!("not a component"),
    }
}

#[test]
fn typing_sets_the_mpn_and_escape_keeps_the_old_one() {
    let mut r = Rig::new(DocKind::Schematic);
    let first = pick_component(&mut r, 0);
    r.s.session.run("sch.component.set_mpn", json!({"sheet": 0, "ids": [first], "clear": true})).unwrap();
    focus_mpn(&mut r);
    r.frame(vec![Event::Text("TYPED-MPN".into())]);
    r.press(Key::Enter);
    assert_eq!(param(&component_by_id(&r.s, first).params, "MPN"), Some("TYPED-MPN"));
    focus_mpn(&mut r);
    r.frame(vec![Event::Text("X".into())]);
    r.press(Key::Escape);
    assert_eq!(param(&component_by_id(&r.s, first).params, "MPN"), Some("TYPED-MPN"), "Escape puts the old text back");

    let second = pick_component(&mut r, 1);
    let had = param(&component_by_id(&r.s, second).params, "MPN").map(str::to_string);
    focus_mpn(&mut r);
    r.frame(vec![Event::Text("DROPPED-MPN".into())]);
    r.press(Key::Escape);
    assert_eq!(param(&component_by_id(&r.s, second).params, "MPN"), had.as_deref());
    assert!(!serde_json::to_string(&r.s.session.project).unwrap().contains("DROPPED-MPN"));
}

#[test]
fn two_parts_set_an_mpn_in_one_undo_step() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, a) = place(&mut s, "RES-0603", "R1", "10k");
    let (_, b) = place(&mut s, "RES-0603", "R2", "10k");
    select(&mut s, sheet, &[a, b]);
    assert_eq!(s.prop("mpn").as_deref(), Some(""));
    let sug = suggestion(&mut s, "R1");
    let before = s.session.project.clone();
    s.set_prop("mpn", pick_of(&sug));
    for d in ["R1", "R2"] {
        let c = component(&s, d);
        assert_eq!(param(&c.params, "MPN"), sug["mpn"].as_str());
        assert_eq!(param(&c.params, "Manufacturer"), sug["manufacturer"].as_str());
        assert_eq!(c.lib_ref, "RES-0603");
    }
    s.dispatch("edit.undo");
    assert_eq!(s.session.project, before, "one undo takes back both parts");
}

#[test]
fn differing_mpns_show_various_and_no_suggestions_when_the_parts_differ() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, a) = place(&mut s, "RES-0603", "R1", "10k");
    let (_, b) = place(&mut s, "RES-0603", "R2", "4k7");
    let sug = suggestion(&mut s, "R1");
    s.session.run("sch.component.set_mpn", json!({"designators": ["R1"], "mpn": sug["mpn"]})).unwrap();
    select(&mut s, sheet, &[a, b]);
    assert_eq!(s.prop("mpn").as_deref(), Some(MIXED));
    let shown = words(&mut s);
    assert!(has(&shown, "Various"), "{:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    assert!(s.pn.props.as_ref().is_some_and(|v| v.lists.mpns.is_none()), "suggestions need one library part and value");
}

#[test]
fn suggestions_are_not_asked_again_while_nothing_changed() {
    let mut s = shell(DocKind::Schematic);
    let mut custom = s.session.library.get("RES-0603").expect("RES-0603").clone();
    (custom.id, custom.mpn, custom.manufacturer) = ("TEST-RES-0603".into(), "TEST-MPN-1".into(), "Test Manufacturer".into());
    custom.params = vec![coppercraft_model::Param { name: "Value".into(), value: "10k".into() }];
    s.session.library.parts.push(custom);
    let (sheet, id) = place(&mut s, "TEST-RES-0603", "R1", "10k");
    select(&mut s, sheet, &[id]);
    let _ = s.prop("mpn");
    let count = s.pn.props.as_ref().and_then(|v| v.lists.mpns.as_ref()).map_or(0, Vec::len);
    assert!(count > 0, "the custom part has a suggestion");
    s.session.library.parts.retain(|p| p.id != "TEST-RES-0603");
    let _ = s.prop("mpn");
    let after = s.pn.props.as_ref().and_then(|v| v.lists.mpns.as_deref()).unwrap_or_default();
    assert_eq!(after.len(), count, "library.mpns was asked again with nothing changed: {after:?}");
}

#[test]
fn suggestions_for_several_parts_need_one_library_part_and_value() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, a) = place(&mut s, "RES-0603", "R1", "10k");
    let (_, b) = place(&mut s, "RES-0603", "R2", "10k");
    select(&mut s, sheet, &[a, b]);
    let _ = s.prop("mpn");
    assert!(s.pn.props.as_ref().is_some_and(|v| v.lists.mpns.as_ref().is_some_and(|l| !l.is_empty())));
}

#[test]
fn emptying_the_box_takes_the_number_and_what_goes_with_it_away_in_one_step() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, a) = place(&mut s, "RES-0603", "R1", "10k");
    let (_, b) = place(&mut s, "RES-0603", "R2", "10k");
    s.session.run("sch.component.set_mpn", json!({"designators": ["R1", "R2"], "mpn": "OLD-1", "lcsc": "C1"})).unwrap();
    select(&mut s, sheet, &[a, b]);
    let before = s.session.project.clone();
    s.set_prop("mpn", json!(""));
    for d in ["R1", "R2"] {
        let c = component(&s, d);
        assert_eq!((param(&c.params, "MPN"), param(&c.params, "LCSC")), (Some(""), Some("")));
    }
    assert_eq!(s.prop("mpn").as_deref(), Some(""));
    s.dispatch("edit.undo");
    assert_eq!(s.session.project, before);
}

#[test]
fn a_part_on_another_sheet_is_set_and_taken_back_in_the_same_undo_step() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, a) = place(&mut s, "RES-0603", "R1", "10k");
    s.session.run("sch.sheet.add", json!({"name": "Second"})).expect("a second sheet");
    let p = json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R2", "value": "10k", "find_mpn": false});
    let b = s.session.run("sch.place.part", p).expect("R2 places")["id"].as_u64().expect("an id");
    select(&mut s, sheet, &[a]);
    s.session.selection.push(Sel::Sheet { sheet: 1, id: b });
    // Not numbered yet, so only the ids tell them apart.
    for sh in &mut s.session.project.sheets {
        for i in &mut sh.items {
            if let sch::Kind::Component(c) = &mut i.kind { c.designator = "R?".into() }
        }
    }
    let before = s.session.project.clone();
    s.set_prop("mpn", json!("X1"));
    for (sheet, id) in [(sheet, a), (1, b)] {
        let item = s.session.project.sheets[sheet].items.iter().find(|i| i.id.0 == id).expect("the part");
        let sch::Kind::Component(c) = &item.kind else { panic!("not a component") };
        assert_eq!(param(&c.params, "MPN"), Some("X1"));
    }
    s.dispatch("edit.undo");
    assert_eq!(s.session.project, before, "one undo takes back both sheets");
}

#[test]
fn suggestions_need_the_same_footprint_and_ratings_on_every_selected_part() {
    let offered = |change: fn(&mut sch::Component)| {
        let mut s = shell(DocKind::Schematic);
        let (sheet, a) = place(&mut s, "RES-0603", "R1", "10k");
        let (_, b) = place(&mut s, "RES-0603", "R2", "10k");
        let item = s.session.project.sheets[sheet].items.iter_mut().find(|i| i.id.0 == b).expect("R2");
        let sch::Kind::Component(c) = &mut item.kind else { panic!("not a component") };
        change(c);
        select(&mut s, sheet, &[a, b]);
        let _ = s.prop("mpn");
        s.pn.props.as_ref().is_some_and(|v| v.lists.mpns.as_ref().is_some_and(|l| !l.is_empty()))
    };
    assert!(offered(|_| {}), "two equal parts share a suggestion");
    assert!(!offered(|c| c.footprints = vec!["R_0805_2012Metric".into()]), "a 0603 part and an 0805 part share none");
    assert!(!offered(|c| c.params.push(coppercraft_model::Param { name: "Tolerance".into(), value: "5%".into() })), "nor do two tolerances");
}
