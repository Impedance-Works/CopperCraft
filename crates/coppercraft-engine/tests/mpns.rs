//! Finding, setting and filling in MPNs on placed schematic parts.

use coppercraft_engine::Session;
use coppercraft_model::{param, sch};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn sheet() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    s
}

fn part<'a>(s: &'a Session, d: &str) -> &'a sch::Component {
    s.project.sch_components().map(|c| c.1).find(|c| c.designator == d).unwrap_or_else(|| panic!("no component {d}"))
}

fn mpn(c: &sch::Component) -> Option<&str> {
    param(&c.params, "MPN").filter(|v| !v.is_empty())
}

fn place_resistor(s: &mut Session, d: &str, value: &str) {
    run(s, "sch.place.part", json!({"sheet": 0, "part": "Resistor", "package": "0603", "at": ["1000mil", "1000mil"], "designator": d, "value": value, "find_mpn": false}));
}

#[test]
fn fill_mpns_gives_the_number_sch_place_part_would_have_and_keeps_the_footprint() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    let before = part(&s, "R1").clone();
    assert_eq!(mpn(&before), None);

    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    let want = coppercraft_parts::mpn::mpn_for("RES-0603", "10k").expect("a known number for 10k 0603");
    let c = part(&s, "R1");
    assert_eq!(mpn(c), Some(want.1.as_str()));
    assert_eq!(param(&c.params, "Manufacturer"), Some(want.0));
    assert_eq!(c.footprints, before.footprints);
    assert_eq!(c.symbol, before.symbol);
    assert_eq!(c.designator, "R1");
    assert_eq!(param(&c.params, "Value"), Some("10k"));

    let mut plain = sheet();
    place_resistor(&mut plain, "R1", "10k");
    run(&mut plain, "sch.place.part", json!({"sheet": 0, "part": "Resistor", "package": "0603", "at": ["3000mil", "1000mil"], "designator": "R2", "value": "10k"}));
    let given = part(&plain, "R2");
    let filled = part(&s, "R1");
    for field in ["MPN", "Manufacturer", "LCSC"] {
        assert_eq!(param(&filled.params, field), param(&given.params, field), "{field}");
    }

    let entries = r["filled"].as_array().unwrap();
    let row = entries.iter().find(|e| e["designator"] == "R1").unwrap_or_else(|| panic!("R1 not filled: {r}"));
    assert_eq!(row["mpn"], want.1.as_str());
    assert_eq!(row["manufacturer"], want.0);
    assert_eq!(row["package"], "0603");
    assert_eq!(row["value"], "10k");
}

#[test]
fn fill_mpns_keeps_an_existing_mpn_and_leaves_it_alone() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    let chosen = coppercraft_parts::mpn::mpn_for("RES-0805", "10k").unwrap();
    run(&mut s, "sch.component.set_mpn", json!({"designators": ["R1"], "mpn": chosen.1.as_str(), "manufacturer": chosen.0}));
    let before = part(&s, "R1").clone();
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    let c = part(&s, "R1");
    assert_eq!(mpn(c), Some(chosen.1.as_str()));
    assert_eq!(c.params, before.params);
    assert!(r["filled"].as_array().unwrap().iter().all(|e| e["designator"] != "R1"), "{r}");
    assert!(r["left"].to_string().contains("R1"), "{r}");
}

#[test]
fn a_transistor_is_filled_only_when_its_value_is_the_base_of_the_number() {
    let mut s = sheet();
    let g = coppercraft_parts::generics::by_name("N-channel MOSFET").expect("the generic part");
    let matching = g.choices.iter().find(|c| coppercraft_parts::mpn::mpn_for(&c.part, "2N7002").is_some()).expect("a pinout with a known number");
    let other = g.choices.iter().find(|c| c.package == matching.package && coppercraft_parts::mpn::mpn_for(&c.part, "2N7002").is_none()).expect("another pinout of the package");
    let want = coppercraft_parts::mpn::mpn_for(&matching.part, "2N7002").unwrap();
    for (d, id, value) in [
        ("Q1", matching.part.as_str(), "N-channel MOSFET"),
        ("Q2", matching.part.as_str(), "2N7002"),
        ("Q3", other.part.as_str(), "2N7002"),
        ("Q4", matching.part.as_str(), matching.part.as_str()),
    ] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": id, "at": ["1000mil", "1000mil"], "designator": d, "value": value, "find_mpn": false}));
    }
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(mpn(part(&s, "Q2")), Some(want.1.as_str()));
    let filled = r["filled"].as_array().unwrap();
    assert!(filled.iter().any(|e| e["designator"] == "Q2" && e["mpn"] == want.1.as_str()), "{r}");
    for d in ["Q1", "Q3", "Q4"] {
        assert_eq!(mpn(part(&s, d)), None, "{d}");
        assert!(filled.iter().all(|e| e["designator"] != d), "{d} was filled: {r}");
        assert!(r["left"].to_string().contains(d), "{d} was not left: {r}");
    }
    let q1 = r["left"].as_array().unwrap().iter().find(|g| g["designators"].as_array().is_some_and(|d| d.iter().any(|x| x == "Q1"))).unwrap_or_else(|| panic!("no reason for Q1: {r}"));
    assert!(q1["why"].as_str().is_some_and(|w| !w.is_empty()), "{q1}");
}

#[test]
fn fill_mpns_preview_changes_nothing_and_one_undo_takes_all_back() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "Capacitor", "package": "0603", "at": ["2000mil", "1000mil"], "designator": "C1", "value": "100n", "find_mpn": false}));
    let before = s.project.clone();
    let preview = run(&mut s, "sch.component.fill_mpns", json!({"preview": true}));
    assert_eq!(s.project, before, "preview changed the project");
    let real = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(preview["filled"], real["filled"]);
    assert_eq!(preview["left"], real["left"]);
    assert!(mpn(part(&s, "R1")).is_some());
    assert!(mpn(part(&s, "C1")).is_some());
    s.undo();
    assert_eq!(s.project, before, "one undo did not take all the fills back");
}

fn why(r: &Value, d: &str) -> String {
    let groups = r["left"].as_array().unwrap();
    let g = groups.iter().find(|g| g["designators"].as_array().unwrap().iter().any(|x| x == d)).unwrap_or_else(|| panic!("{d} is not in left: {r}"));
    g["why"].as_str().unwrap().to_string()
}

#[test]
fn a_value_nobody_makes_or_no_value_gets_no_number() {
    let mut s = sheet();
    for (d, v) in [("R1", "1.234k"), ("R2", "banana"), ("R3", "10k 0.1%"), ("R4", "")] {
        place_resistor(&mut s, d, v);
    }
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(r["filled"], json!([]));
    for d in ["R1", "R2", "R3", "R4"] {
        assert_eq!(mpn(part(&s, d)), None, "{d}");
        assert!(!why(&r, d).is_empty());
    }
}

#[test]
fn a_changed_footprint_is_not_given_the_number_of_the_old_one() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    for it in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut it.kind {
            c.footprints = vec!["R_0805_2012Metric".into()];
        }
    }
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(mpn(part(&s, "R1")), None, "{r}");
    assert!(why(&r, "R1").contains("footprint"), "{r}");
    let list = run(&mut s, "library.mpns", json!({"designator": "R1"}));
    assert!(list["mpns"].as_array().unwrap().iter().all(|m| m["mpn"].as_str().unwrap().starts_with("RC0805")), "{list}");
}

#[test]
fn headers_are_filled_only_for_the_pitch_the_number_has() {
    let mut s = sheet();
    for (d, id) in [("J1", "HDR-1x04-2.54"), ("J2", "HDR-1x04-1.27")] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": id, "at": ["1000mil", "1000mil"], "designator": d, "find_mpn": false}));
    }
    // The library part of the 2.54 mm header may hold its number already.
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(mpn(part(&s, "J1")), Some("TSW-104-07-G-S"), "{r}");
    assert_eq!(mpn(part(&s, "J2")), None, "{r}");
}

#[test]
fn a_do_not_fit_part_is_left_alone() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "DNP", "value": "Yes"}));
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(mpn(part(&s, "R1")), None);
    assert!(why(&r, "R1").contains("DNP"), "{r}");
}

#[test]
fn library_mpns_suggests_fitting_parts_and_says_what_to_do_when_none_is_known() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    let before = s.project.clone();
    let r = run(&mut s, "library.mpns", json!({"designator": "R1"}));
    assert_eq!(s.project, before, "library.mpns changed the project");
    let want = coppercraft_parts::mpn::mpn_for("RES-0603", "10k").unwrap().1;
    let other = coppercraft_parts::mpn::mpn_for("RES-0805", "10k").unwrap().1;
    let list = r["mpns"].as_array().unwrap();
    assert_eq!(list[0]["mpn"], want.as_str());
    assert!(list.iter().all(|m| m["mpn"] != other.as_str()), "an 0805 part was suggested: {r}");
    assert!(list[0]["trust"].is_string(), "{r}");
    assert!(r.get("current").is_none(), "{r}");
    assert!(r.get("note").is_none(), "{r}");

    let by_part = run(&mut s, "library.mpns", json!({"part": "RES-0603", "value": "10k"}));
    assert_eq!(by_part["mpns"][0]["mpn"], want.as_str());

    run(&mut s, "sch.component.set_mpn", json!({"designators": ["R1"], "mpn": want.as_str(), "manufacturer": "Yageo"}));
    let id = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R1")).unwrap().id.0;
    let now = run(&mut s, "library.mpns", json!({"sheet": 0, "id": id}));
    assert_eq!(now["current"], want.as_str());

    let none = run(&mut s, "library.mpns", json!({"part": "RES-0603", "value": "banana"}));
    assert!(none["mpns"].as_array().unwrap().is_empty(), "{none}");
    let note = none["note"].as_str().unwrap_or_else(|| panic!("no note: {none}"));
    assert!(note.contains("MPN") && note.contains("sch.set_param"), "{note}");
}

#[test]
fn set_mpn_changes_only_the_order_fields_whatever_footprint_the_number_comes_from() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    let before = part(&s, "R1").clone();
    let (manufacturer, other) = coppercraft_parts::mpn::mpn_for("RES-0805", "10k").unwrap();
    let lcsc = coppercraft_parts::lcsc::lcsc_for(&other).map(str::to_string);
    let mut args = json!({"designators": ["R1"], "mpn": other.as_str(), "manufacturer": manufacturer});
    if let Some(l) = &lcsc {
        args["lcsc"] = json!(l);
    }
    run(&mut s, "sch.component.set_mpn", args);
    let c = part(&s, "R1");
    assert_eq!(mpn(c), Some(other.as_str()));
    assert_eq!(param(&c.params, "Manufacturer"), Some(manufacturer));
    if let Some(l) = &lcsc {
        assert_eq!(param(&c.params, "LCSC"), Some(l.as_str()));
    }
    assert_eq!(c.symbol, before.symbol);
    assert_eq!(c.footprints, before.footprints);
    assert_eq!(c.designator, before.designator);
    assert_eq!(param(&c.params, "Value"), Some("10k"));
}

#[test]
fn a_new_mpn_takes_the_order_fields_of_the_old_one_away() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    run(&mut s, "sch.component.set_mpn", json!({"designators": ["R1"], "mpn": "OLD-1", "manufacturer": "Old", "lcsc": "C1"}));
    // The same number again keeps what goes with it.
    let r = run(&mut s, "sch.component.set_mpn", json!({"designators": ["R1"], "mpn": "OLD-1"}));
    assert!(r.get("cleared").is_none(), "{r}");
    assert_eq!(param(&part(&s, "R1").params, "LCSC"), Some("C1"));
    let r = run(&mut s, "sch.component.set_mpn", json!({"designators": ["R1"], "mpn": "NEW-1", "manufacturer": "New"}));
    assert_eq!(r["cleared"], json!(["LCSC"]), "{r}");
    let c = part(&s, "R1");
    assert_eq!((mpn(c), param(&c.params, "Manufacturer"), param(&c.params, "LCSC")), (Some("NEW-1"), Some("New"), Some("")));
}

#[test]
fn clearing_an_mpn_known_by_another_name_lasts() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "Manufacturer Part Number", "value": "OLD-1"}));
    assert_eq!(run(&mut s, "library.mpns", json!({"designator": "R1"}))["current"], "OLD-1");
    run(&mut s, "sch.component.set_mpn", json!({"designators": ["R1"], "clear": true}));
    assert!(run(&mut s, "library.mpns", json!({"designator": "R1"})).get("current").is_none());
    let mut params = part(&s, "R1").params.clone();
    coppercraft_model::order::fill_order(&mut params);
    assert_eq!(param(&params, "MPN"), Some(""), "the BOM shows none either");
    let e = s.run("sch.component.set_mpn", json!({"designators": ["R1"], "mpn": " "})).unwrap_err().to_string();
    assert!(e.contains("clear"), "{e}");
}

#[test]
fn an_unnumbered_part_is_set_by_its_id_alone() {
    let mut s = sheet();
    place_resistor(&mut s, "R?", "10k");
    place_resistor(&mut s, "R?", "22k");
    let ids: Vec<u64> = s.project.sheets[0].items.iter().filter(|i| matches!(i.kind, sch::Kind::Component(_))).map(|i| i.id.0).collect();
    run(&mut s, "sch.component.set_mpn", json!({"sheet": 0, "ids": [ids[0]], "mpn": "ONE"}));
    let set: Vec<Option<&str>> = s.project.sch_components().map(|c| mpn(c.1)).collect();
    assert_eq!(set.iter().filter(|m| **m == Some("ONE")).count(), 1, "{set:?}");
    let e = s.run("sch.component.set_mpn", json!({"designators": ["R?"], "mpn": "TWO"})).unwrap_err().to_string();
    assert!(e.contains("not numbered"), "{e}");
}

#[test]
fn an_unknown_id_says_how_to_find_the_right_one() {
    let mut s = sheet();
    let e = s.run("sch.component.set_mpn", json!({"sheet": 0, "ids": [999], "mpn": "ONE"})).unwrap_err().to_string();
    assert!(e.contains("no component with id 999 on sheet 0") && e.contains("inspect.list"), "{e}");
}

#[test]
fn fill_mpns_says_what_a_number_is_rated_for() {
    let mut s = sheet();
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "CAP-0603", "at": ["2000mil", "2000mil"], "designator": "C1", "value": "100n", "find_mpn": false}));
    let r = run(&mut s, "sch.component.fill_mpns", json!({"preview": true}));
    let c = &r["filled"][0];
    assert_eq!(c["mpn"], "GRM188R71H104KA93D", "{r}");
    assert!(c["ratings"].as_str().is_some_and(|t| t.contains("50V") && t.contains("X7R")), "{r}");
}

#[test]
fn fill_mpns_keeps_the_ratings_the_part_states() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10k");
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "value": "5%"}));
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(mpn(part(&s, "R1")), None, "a 1 % part was filled for a 5 % resistor: {r}");
    assert!(!why(&r, "R1").is_empty());
    place_resistor(&mut s, "R2", "10k");
    run(&mut s, "sch.component.set_param", json!({"designator": "R2", "name": "Tolerance", "value": "1%"}));
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    assert_eq!(mpn(part(&s, "R2")), Some("RC0603FR-0710KL"), "{r}");
}
