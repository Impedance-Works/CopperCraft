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

#[test]
fn an_unknown_value_is_left_or_gets_the_number_mpn_for_gives() {
    let mut s = sheet();
    place_resistor(&mut s, "R1", "10.7k");
    let r = run(&mut s, "sch.component.fill_mpns", json!({}));
    let auto = coppercraft_parts::mpn::mpn_for("RES-0603", "10.7k");
    let c = part(&s, "R1");
    let filled = r["filled"].as_array().unwrap().iter().find(|e| e["designator"] == "R1");
    let left = r["left"].to_string();
    match auto {
        Some((_, number)) => match filled {
            Some(_) => assert_eq!(mpn(c), Some(number.as_str())),
            None => {
                assert_eq!(mpn(c), None);
                assert!(left.contains("R1"), "{r}");
            }
        },
        None => {
            assert_eq!(mpn(c), None);
            assert!(left.contains("R1"), "{r}");
        }
    }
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
