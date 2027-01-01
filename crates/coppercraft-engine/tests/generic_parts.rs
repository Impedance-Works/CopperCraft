//! Placing generic parts by name, and the package and pinout that choose them.

use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn component<'a>(s: &'a Session, d: &str) -> &'a sch::Component {
    s.project.sheets.iter().flat_map(|sh| &sh.items).find_map(|i| match &i.kind {
        sch::Kind::Component(c) if c.designator == d => Some(c),
        _ => None,
    }).unwrap_or_else(|| panic!("no component {d}"))
}

fn param<'a>(c: &'a sch::Component, name: &str) -> Option<&'a str> {
    c.params.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.as_str()).filter(|v| !v.is_empty())
}

fn sheet() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    s
}

#[test]
fn a_generic_part_places_its_library_part_with_value_and_maker_number() {
    let mut s = sheet();
    let r = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "Resistor", "package": "0603", "at": [0, 0], "designator": "R1", "value": "10k"}));
    assert_eq!(r["part"], "RES-0603", "{r}");
    let c = component(&s, "R1");
    assert_eq!(c.lib_ref, "RES-0603");
    assert_eq!(param(c, "Value"), Some("10k"));
    let (maker, mpn) = coppercraft_parts::mpn::mpn_for("RES-0603", "10k").expect("an automatic maker number for RES-0603 10k");
    assert_eq!(param(c, "MPN"), Some(mpn.as_str()));
    assert_eq!(param(c, "Manufacturer"), Some(maker));

    let mut s = sheet();
    let r = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "Resistor", "package": "0603", "at": [0, 0], "designator": "R2", "value": "10k", "find_mpn": false}));
    assert_eq!(r["part"], "RES-0603", "{r}");
    let c = component(&s, "R2");
    assert_eq!(param(c, "Value"), Some("10k"));
    assert_eq!(param(c, "MPN"), None, "{:?}", c.params);
    assert_eq!(param(c, "Manufacturer"), None, "{:?}", c.params);
}

#[test]
fn a_pinout_with_more_than_one_choice_comes_from_the_table() {
    let mut s = sheet();
    let npn = coppercraft_parts::generics::by_name("NPN transistor").unwrap();
    let e = s.run("sch.place.part", json!({"sheet": 0, "part": "NPN transistor", "package": "SOT-23", "at": [0, 0], "designator": "Q1"})).unwrap_err().to_string();
    assert!(e.contains("NPN transistor") && e.contains("pinout"), "{e}");
    assert!(s.project.sheets[0].items.is_empty(), "nothing was placed");

    let choice = coppercraft_parts::generics::choose(npn, "SOT-23", npn.choices.iter().find(|c| c.package == "SOT-23").unwrap().pinout.as_str()).unwrap();
    let r = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "NPN transistor", "package": "SOT-23", "pinout": &choice.pinout, "at": [0, 0], "designator": "Q1"}));
    assert_eq!(r["part"], choice.part.as_str(), "{r}");
    assert_eq!(component(&s, "Q1").lib_ref, choice.part);
}

#[test]
fn later_places_a_symbol_that_needs_its_package_and_pinout_before_the_board() {
    let mut s = sheet();
    run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]}));
    let g = coppercraft_parts::generics::by_name("NPN transistor").unwrap();
    let r = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "NPN transistor", "pinout": "LaTeR", "at": [0, 0], "designator": "Q1"}));
    assert_eq!(r["part"], g.later.as_deref().unwrap(), "{r}");
    assert!(component(&s, "Q1").footprints.is_empty(), "a choose-later part has no footprint");

    let erc = run(&mut s, "sch.erc", json!({}));
    let v = erc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "no_footprint").unwrap_or_else(|| panic!("no no_footprint in {erc}"));
    let text = v.to_string();
    for part in ["Q1 has no package and pinout yet", "sch.component.set_package", "library.generics", "NPN transistor"] {
        assert!(text.contains(part), "{part}: {text}");
    }

    let check = run(&mut s, "sch.tools.component_rule_check", json!({}));
    let finding = check["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "missing_footprint").unwrap_or_else(|| panic!("no missing_footprint in {check}"));
    let text = finding.to_string();
    for part in ["Q1 has no package and pinout yet", "sch.component.set_package", "library.generics", "NPN transistor"] {
        assert!(text.contains(part), "{part}: {text}");
    }

    let e = s.run("sch.tools.footprint_manager.set", json!({"designators": ["Q1"], "footprint": "RES-0603"})).unwrap_err().to_string();
    assert!(e.contains("sch.component.set_package") && e.contains("library.generics"), "{e}");

    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(up["no_footprint"], json!(["Q1"]), "{up}");
    let fix = up["no_footprint_fix"].as_str().unwrap();
    for part in ["Q1 has no package and pinout yet", "sch.component.set_package", "library.generics", "NPN transistor"] {
        assert!(fix.contains(part), "{part}: {up}");
    }
    assert!(s.project.boards[0].components.is_empty(), "the board stays empty");

    let design = run(&mut s, "design.check", json!({})).to_string();
    for part in ["Q1 has no package and pinout yet", "sch.component.set_package", "library.generics"] {
        assert!(design.contains(part), "{part}: {design}");
    }
}

#[test]
fn later_is_refused_when_the_generic_has_one_pinout() {
    let mut s = sheet();
    let e = s.run("sch.place.part", json!({"sheet": 0, "part": "Resistor", "pinout": "later", "at": [0, 0]})).unwrap_err().to_string();
    assert!(e.contains("Resistor has one pinout in every package, so there is nothing to choose later: give a package"), "{e}");
    assert!(s.project.sheets[0].items.is_empty());
}

#[test]
fn package_beside_a_library_part_id_is_refused() {
    let mut s = sheet();
    let e = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "package": "0603", "at": [0, 0]})).unwrap_err().to_string();
    assert!(e.contains("leave") && e.contains("generic"), "{e}");
    assert!(s.project.sheets[0].items.is_empty());
    let e = s.run("sch.place.part", json!({"sheet": 0, "part": "NO-SUCH-PART", "at": [0, 0]})).unwrap_err().to_string();
    assert!(e.contains("no part `NO-SUCH-PART` in the library") && e.contains("library.generics"), "{e}");
}

#[test]
fn a_generic_part_and_the_same_part_by_id_place_alike() {
    let mut s = sheet();
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "Resistor", "package": "0603", "at": [0, 0], "designator": "R1", "value": "10k"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R2", "value": "10k"}));
    let mut a = component(&s, "R1").clone();
    let b = component(&s, "R2").clone();
    a.designator = b.designator.clone();
    a.placement = b.placement.clone();
    assert_eq!(a, b);
}
