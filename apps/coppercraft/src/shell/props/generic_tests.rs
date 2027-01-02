//! Package and pinout rows of a generic part in Properties.

use super::super::panels::generic_props::{CHOOSE_PACKAGE, CHOOSE_PINOUT};
use super::tests::{has, shell, words};
use super::MIXED;
use crate::shell::{DocKind, Shell};
use coppercraft_engine::Sel;
use coppercraft_model::{param, sch};
use coppercraft_parts::generics::{self, Choice};
use serde_json::json;

fn choice(generic: &str, part: &str) -> &'static Choice {
    generics::by_name(generic).unwrap_or_else(|| panic!("no generic {generic}")).choices.iter().find(|c| c.part == part).unwrap_or_else(|| panic!("{generic} has no {part}"))
}

fn place(s: &mut Shell, part: &str, designator: &str, value: Option<&str>) -> (usize, u64) {
    let sheet = s.sheet_index().expect("a sheet");
    let mut p = json!({"sheet": sheet, "part": part, "at": ["1000mil", "1000mil"], "designator": designator});
    if let Some(v) = value {
        p["value"] = json!(v);
    }
    let id = s.session.run("sch.place.part", p).unwrap()["id"].as_u64().unwrap();
    (sheet, id)
}

fn select(s: &mut Shell, sheet: usize, id: u64) {
    s.session.selection = vec![Sel::Sheet { sheet, id }];
}

fn component<'a>(s: &'a Shell, designator: &str) -> &'a sch::Component {
    s.session.project.sch_components().map(|c| c.1).find(|c| c.designator == designator).unwrap_or_else(|| panic!("no {designator}"))
}

fn multi_pinout_package(generic: &str) -> (String, Vec<&'static Choice>) {
    let g = generics::by_name(generic).unwrap();
    let package = g.choices.iter().find(|c| g.choices.iter().filter(|x| x.package == c.package).count() > 1).expect("a package with several pinouts").package.clone();
    let choices = g.choices.iter().filter(|c| c.package == package).collect();
    (package, choices)
}

#[test]
fn a_resistor_shows_its_package_without_a_pinout_and_changes_to_0805_in_one_step() {
    let mut s = shell(DocKind::Schematic);
    let old = choice("Resistor", "RES-0603");
    let new = choice("Resistor", "RES-0805");
    let (sheet, id) = place(&mut s, &old.part, "R1", Some("10k"));
    let pins = s.session.run("inspect.pins", json!({"designator": "R1"})).unwrap();
    let mut numbers = vec![];
    for (n, (pin, net)) in pins["pins"].as_array().unwrap().iter().zip(["IN", "OUT"]).enumerate() {
        numbers.push(pin["pin"].as_str().unwrap().to_string());
        let (x, y) = (pin["at"]["x"].as_i64().unwrap(), pin["at"]["y"].as_i64().unwrap());
        let end = [x + (n as i64 + 1) * 1_000_000, y];
        s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[x, y], end]})).unwrap();
        s.session.run("sch.place.net_label", json!({"sheet": sheet, "at": end, "text": net})).unwrap();
    }
    let wires = |s: &Shell| s.session.project.sheets[sheet].items.iter().filter(|i| matches!(i.kind, sch::Kind::Wire { .. })).count();
    assert_eq!(wires(&s), 2);
    select(&mut s, sheet, id);
    assert_eq!(s.prop("package").as_deref(), Some(old.package.as_str()));
    assert_eq!(s.prop("pinout"), None);
    assert_eq!(s.prop("value").as_deref(), Some("10k"));

    s.set_prop("package", json!(new.package));
    assert_eq!(component(&s, "R1").lib_ref, new.part);
    assert_eq!(param(&component(&s, "R1").params, "Value"), Some("10k"));
    assert_eq!(s.prop("package").as_deref(), Some(new.package.as_str()));
    let netlist = coppercraft_connect::netlist(&s.session.project);
    assert_eq!(netlist.net_of("R1", &numbers[0]), Some("IN"));
    assert_eq!(netlist.net_of("R1", &numbers[1]), Some("OUT"));
    assert_eq!(wires(&s), 2, "the wires stay");
    assert!(s.messages.items.iter().any(|m| m.sev == crate::shell::msgs::Sev::Warning && m.text.contains("MPN")), "warnings go to Messages");

    s.dispatch("edit.undo");
    assert_eq!(component(&s, "R1").lib_ref, old.part);
    assert_eq!(param(&component(&s, "R1").params, "Value"), Some("10k"));
    assert_eq!(wires(&s), 2, "one undo step brings the package back and keeps the wires");
}

#[test]
fn an_npn_shows_both_rows_and_the_other_pinout_gives_the_other_part() {
    let mut s = shell(DocKind::Schematic);
    let (package, choices) = multi_pinout_package("NPN transistor");
    let (a, b) = (choices[0], choices[1]);
    let (sheet, id) = place(&mut s, &a.part, "Q1", None);
    select(&mut s, sheet, id);
    assert_eq!(s.prop("package").as_deref(), Some(package.as_str()));
    assert_eq!(s.prop("pinout").as_deref(), Some(a.pinout.as_str()));
    s.set_prop("pinout", json!(b.pinout));
    assert_eq!(component(&s, "Q1").lib_ref, b.part);
    assert_eq!(s.prop("pinout").as_deref(), Some(b.pinout.as_str()));
}

#[test]
fn a_choose_later_part_waits_for_a_pinout_and_changes_nothing_first() {
    let mut s = shell(DocKind::Schematic);
    let npn = generics::by_name("NPN transistor").unwrap();
    let later = npn.later.as_ref().expect("NPN-LATER");
    let (package, choices) = multi_pinout_package("NPN transistor");
    let (sheet, id) = place(&mut s, later, "Q1", None);
    select(&mut s, sheet, id);
    assert_eq!(s.prop("package").as_deref(), Some(CHOOSE_PACKAGE));
    assert_eq!(s.prop("pinout"), None);
    let shown = words(&mut s);
    assert!(has(&shown, CHOOSE_PACKAGE));
    assert!(has(&shown, "Choose the package and pinout in the datasheet of the part you will buy. It cannot go on the board before that."));
    let before = s.session.project.clone();
    s.set_prop("package", json!(package));
    assert!(s.session.project == before, "the package waits for a pinout");
    assert_eq!(component(&s, "Q1").lib_ref, later.as_str());
    assert_eq!(s.prop("package").as_deref(), Some(package.as_str()));
    assert_eq!(s.prop("pinout").as_deref(), Some(CHOOSE_PINOUT));
    s.set_prop("pinout", json!(choices[0].pinout));
    assert_eq!(component(&s, "Q1").lib_ref, choices[0].part);
}

#[test]
fn choosing_another_part_forgets_the_waiting_package() {
    let mut s = shell(DocKind::Schematic);
    let npn = generics::by_name("NPN transistor").unwrap();
    let later = npn.later.as_ref().expect("NPN-LATER");
    let (package, choices) = multi_pinout_package("NPN transistor");
    let (sheet, id) = place(&mut s, later, "Q1", None);
    let (_, other) = place(&mut s, &choices[0].part, "Q2", None);
    select(&mut s, sheet, id);
    s.set_prop("package", json!(package));
    assert_eq!(s.prop("pinout").as_deref(), Some(CHOOSE_PINOUT));
    select(&mut s, sheet, other);
    let _ = s.prop("package");
    select(&mut s, sheet, id);
    assert_eq!(s.prop("package").as_deref(), Some(CHOOSE_PACKAGE));
    assert_eq!(s.prop("pinout"), None);
}

#[test]
fn a_manufacturer_part_shows_no_package_or_pinout_rows() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, id) = place(&mut s, "RP2040", "U1", None);
    select(&mut s, sheet, id);
    assert_eq!(s.prop("package"), None);
    assert_eq!(s.prop("pinout"), None);
    let shown = words(&mut s);
    assert!(!has(&shown, "Package") && !has(&shown, "Pinout"));
}

#[test]
fn two_resistors_of_different_sizes_change_together_in_one_step() {
    let mut s = shell(DocKind::Schematic);
    let res = generics::by_name("Resistor").unwrap();
    let a = res.choices.iter().find(|c| c.part == "RES-0603").unwrap();
    let b = res.choices.iter().find(|c| c.part == "RES-0805").unwrap();
    let target = res.choices.iter().find(|c| c.part != a.part && c.part != b.part).unwrap();
    let (sheet, id1) = place(&mut s, &a.part, "R1", None);
    let (_, id2) = place(&mut s, &b.part, "R2", None);
    s.session.selection = vec![Sel::Sheet { sheet, id: id1 }, Sel::Sheet { sheet, id: id2 }];
    assert_eq!(s.prop("package").as_deref(), Some(MIXED));
    assert_eq!(s.prop("pinout"), None);
    s.set_prop("package", json!(target.package));
    assert_eq!(component(&s, "R1").lib_ref, target.part);
    assert_eq!(component(&s, "R2").lib_ref, target.part);
    s.dispatch("edit.undo");
    assert_eq!(component(&s, "R1").lib_ref, a.part);
    assert_eq!(component(&s, "R2").lib_ref, b.part);
}

#[test]
fn parts_of_different_generics_show_no_generic_rows() {
    let mut s = shell(DocKind::Schematic);
    let res = choice("Resistor", "RES-0603");
    let (_, npn) = multi_pinout_package("NPN transistor");
    let (sheet, r) = place(&mut s, &res.part, "R1", None);
    let (_, q) = place(&mut s, &npn[0].part, "Q1", None);
    s.session.selection = vec![Sel::Sheet { sheet, id: r }, Sel::Sheet { sheet, id: q }];
    assert_eq!(s.prop("package"), None);
    assert_eq!(s.prop("pinout"), None);
}

#[test]
fn transistors_in_different_packages_wait_for_a_common_package_before_a_pinout() {
    let mut s = shell(DocKind::Schematic);
    let a = choice("NPN transistor", "SOT23-NPN-BEC");
    let b = choice("NPN transistor", "SOT323-NPN-EBC");
    let (sheet, id1) = place(&mut s, &a.part, "Q1", None);
    let (_, id2) = place(&mut s, &b.part, "Q2", None);
    s.session.selection = vec![Sel::Sheet { sheet, id: id1 }, Sel::Sheet { sheet, id: id2 }];
    assert_eq!(s.prop("package").as_deref(), Some(MIXED));
    assert_eq!(s.prop("pinout"), None, "no pinout list until the packages agree");
    s.set_prop("package", json!(b.package));
    assert_eq!(s.prop("package").as_deref(), Some(b.package.as_str()));
    assert_eq!(s.prop("pinout").as_deref(), Some(CHOOSE_PINOUT), "the new package needs its pinout");
    s.set_prop("pinout", json!(b.pinout));
    assert_eq!(component(&s, "Q1").lib_ref, b.part);
    assert_eq!(component(&s, "Q2").lib_ref, b.part);
}

#[test]
fn a_resistor_selected_with_a_wire_keeps_its_package_row() {
    let mut s = shell(DocKind::Schematic);
    let old = choice("Resistor", "RES-0603");
    let new = choice("Resistor", "RES-0805");
    let (sheet, id) = place(&mut s, &old.part, "R1", Some("10k"));
    let wire = s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [["100mil", "100mil"], ["200mil", "100mil"]]})).unwrap()["id"].as_u64().unwrap();
    s.session.selection = vec![Sel::Sheet { sheet, id }, Sel::Sheet { sheet, id: wire }];
    assert_eq!(s.prop("package").as_deref(), Some(old.package.as_str()));
    s.set_prop("package", json!(new.package));
    assert_eq!(component(&s, "R1").lib_ref, new.part);
}

#[test]
fn a_waiting_package_goes_when_nothing_is_selected() {
    let mut s = shell(DocKind::Schematic);
    let npn = generics::by_name("NPN transistor").unwrap();
    let (package, _) = multi_pinout_package("NPN transistor");
    let (sheet, id) = place(&mut s, npn.later.as_ref().unwrap(), "Q1", None);
    select(&mut s, sheet, id);
    s.set_prop("package", json!(package));
    assert_eq!(s.prop("pinout").as_deref(), Some(CHOOSE_PINOUT));
    s.session.selection.clear();
    let _ = words(&mut s);
    select(&mut s, sheet, id);
    assert_eq!(s.prop("package").as_deref(), Some(CHOOSE_PACKAGE));
}

/// The title and the rows agree on what a part is when its two ids differ.
#[test]
fn the_title_names_a_generic_only_when_it_has_the_rows() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, id) = place(&mut s, "RES-0603", "R1", Some("10k"));
    select(&mut s, sheet, id);
    assert!(words(&mut s).iter().any(|w| w.0.starts_with("Resistor, on sheet")));
    let sch::Kind::Component(c) = &mut s.session.project.sheets[sheet].items.iter_mut().find(|i| i.id.0 == id).unwrap().kind else { unreachable!() };
    (c.lib_ref, c.attrs.design_item_id) = ("RES".into(), "RES-0603".into());
    s.session.edits += 1;
    assert_eq!(s.prop("package"), None);
    assert!(words(&mut s).iter().any(|w| w.0.starts_with("RES-0603, on sheet")), "{:?}", words(&mut s));
}

#[test]
fn the_note_about_the_board_comes_and_goes_with_update_pcb() {
    let mut s = shell(DocKind::Schematic);
    let old = choice("Resistor", "RES-0603");
    let new = choice("Resistor", "RES-0805");
    let (sheet, id) = place(&mut s, &old.part, "R1", Some("10k"));
    s.session.run("pcb.update_from_schematic", json!({})).unwrap();
    select(&mut s, sheet, id);
    let note = format!("The board still has {}. It changes at the next Update PCB.", old.package);
    let shown = words(&mut s);
    assert!(!shown.iter().any(|(t, _)| t.contains("The board still has")), "no note before the change");
    s.set_prop("package", json!(new.package));
    let shown = words(&mut s);
    assert!(s.pn.props.as_ref().is_some_and(|v| v.notes.iter().any(|(p, n)| *p == "package" && n == &note)), "{:?}", s.pn.props.as_ref().map(|v| &v.notes));
    assert!(shown.iter().any(|(t, _)| t.contains("The board still has")), "the note is drawn");
    s.session.run("pcb.update_from_schematic", json!({})).unwrap();
    let shown = words(&mut s);
    assert!(!s.pn.props.as_ref().is_some_and(|v| v.notes.iter().any(|(_, n)| n == &note)), "the note goes");
    assert!(!shown.iter().any(|(t, _)| t.contains("The board still has")), "the note is no longer drawn");
}
