//! Filling in MPNs from the BOM tab.

use super::bom_tests::{painted, whole};
use super::{Shell, bom_doc};
use coppercraft_model::param;
use coppercraft_model::sch;
use serde_json::{Value, json};

fn place(s: &mut Shell, part: &str, designator: &str, value: &str, y: i64) {
    let p = json!({"sheet": 0, "part": part, "at": ["1000mil", format!("{y}mil")], "designator": designator, "value": value, "find_mpn": false});
    s.session.run("sch.place.part", p).unwrap_or_else(|e| panic!("{designator}: {e}"));
}

fn component<'a>(s: &'a Shell, designator: &str) -> &'a sch::Component {
    s.session.project.sch_components().map(|c| c.1).find(|c| c.designator == designator).unwrap_or_else(|| panic!("no {designator}"))
}

/// R1 and C1 have no MPN (R1 can be filled, C1 cannot); R2 already has one.
fn shell(ctx: &egui::Context) -> Shell {
    let mut s = Shell::new(ctx, None);
    place(&mut s, "RES-0603", "R1", "10k", 1000);
    place(&mut s, "RES-0603", "R2", "330", 2000);
    place(&mut s, "CAP-0603", "C1", "unobtainium", 3000);
    let sug = s.session.run("library.mpns", json!({"designator": "R2"})).unwrap()["mpns"][0].clone();
    let mut p = serde_json::Map::new();
    p.insert("designators".into(), json!(["R2"]));
    p.insert("mpn".into(), sug["mpn"].clone());
    if let Some(m) = sug["manufacturer"].as_str() {
        p.insert("manufacturer".into(), json!(m));
    }
    s.session.run("sch.component.set_mpn", Value::Object(p)).unwrap();
    s.session.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
    s.session.run("pcb.update_from_schematic", json!({})).unwrap();
    s.rebuild_docs();
    s
}

const SMALL: egui::Vec2 = egui::vec2(1280.0, 800.0);

#[test]
fn opening_and_cancelling_the_dialog_changes_nothing() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    let before = s.session.project.clone();
    let (edits, undo) = (s.session.edits, s.session.undo.len());
    s.fill_mpns_open();
    assert_eq!(s.session.project, before);
    assert_eq!((s.session.edits, s.session.undo.len()), (edits, undo), "preview changes nothing");
    let (designators, filled, left, mpn) = {
        let p = s.fill_mpns.preview.as_ref().expect("the dialog opened");
        (p.designators.clone(), p.filled.len(), p.left.iter().any(|l| l.designators.iter().any(|d| d == "R2") && l.why.contains("already set")), p.filled.first().map(|f| f.mpn.clone()).unwrap_or_default())
    };
    assert_eq!(designators, vec!["R1".to_string()]);
    assert_eq!(filled, 1);
    assert!(left, "R2 is left as it is because it has an MPN");
    let texts = painted(&ctx, SMALL, |ui| s.fill_mpns_dialog(ui.ctx()));
    whole(&texts, &["Fill in", "Cancel", "The board keeps its old fields until the next Update PCB.", mpn.as_str()]);
    s.fill_mpns_cancel();
    assert!(s.fill_mpns.preview.is_none());
    assert_eq!(s.session.project, before);
}

#[test]
fn fill_in_changes_only_the_listed_parts_and_one_undo_takes_it_back() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    let existing = param(&component(&s, "R2").params, "MPN").unwrap().to_string();
    s.fill_mpns_open();
    let (designators, filled_mpn) = {
        let preview = s.fill_mpns.preview.as_ref().expect("the dialog opened");
        (preview.designators.clone(), preview.filled[0].mpn.clone())
    };
    assert_eq!(designators, vec!["R1".to_string()]);
    // A part added after the preview is not listed, so Fill in leaves it alone.
    place(&mut s, "RES-0603", "R4", "4k7", 4000);
    let before = s.session.project.clone();
    s.fill_mpns_apply();
    assert!(s.fill_mpns.preview.is_none());
    assert_eq!(param(&component(&s, "R1").params, "MPN"), Some(filled_mpn.as_str()));
    assert_eq!(param(&component(&s, "R2").params, "MPN"), Some(existing.as_str()), "an MPN already there is never changed");
    assert_eq!(param(&component(&s, "C1").params, "MPN"), None);
    assert_eq!(param(&component(&s, "R4").params, "MPN"), None, "not listed by the preview");

    s.bom_open();
    let bill = bom_doc::read(&mut s.session, json!({"board": 0, "group": false, "include_not_fitted": true, "columns": ["Designator", "MPN"]})).unwrap();
    let line = bill.lines.iter().find(|l| l.parts.iter().any(|d| d == "R1")).expect("R1 in the BOM");
    assert!(line.cells.iter().any(|c| c == &filled_mpn), "{:?}", line.cells);
    let texts = painted(&ctx, SMALL, |ui| {
        s.bom_canvas(ui);
    });
    assert!(texts.iter().any(|t| t.0 == filled_mpn), "the BOM shows the new number: {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>());

    s.dispatch("edit.undo");
    assert_eq!(s.session.project, before, "one undo takes back the fill");
}

#[test]
fn nothing_to_fill_says_so_and_shows_close() {
    let ctx = egui::Context::default();
    let mut s = Shell::new(&ctx, None);
    place(&mut s, "RES-0603", "R2", "330", 1000);
    let sug = s.session.run("library.mpns", json!({"designator": "R2"})).unwrap()["mpns"][0].clone();
    s.session.run("sch.component.set_mpn", json!({"designators": ["R2"], "mpn": sug["mpn"]})).unwrap();
    place(&mut s, "CAP-0603", "C1", "unobtainium", 2000);
    s.session.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
    s.session.run("pcb.update_from_schematic", json!({})).unwrap();
    s.rebuild_docs();
    s.fill_mpns_open();
    {
        let preview = s.fill_mpns.preview.as_ref().expect("the dialog opened");
        assert!(preview.filled.is_empty(), "{:?}", preview.filled.iter().map(|f| &f.mpn).collect::<Vec<_>>());
        assert!(preview.left.iter().any(|l| l.designators.iter().any(|d| d == "C1")), "{:?}", preview.left.iter().map(|l| &l.why).collect::<Vec<_>>());
    }
    let texts = painted(&ctx, SMALL, |ui| s.fill_mpns_dialog(ui.ctx()));
    whole(&texts, &["Nothing to fill in", "Close", "Left as they are"]);
    assert!(!texts.iter().any(|t| t.0 == "Fill in"), "{:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>());
    assert!(!texts.iter().any(|t| t.0 == "Cancel"));
}

#[test]
fn parts_not_numbered_yet_are_each_counted_and_filled() {
    let ctx = egui::Context::default();
    let mut s = Shell::new(&ctx, None);
    for (value, y) in [("10k", 1000), ("10k", 2000), ("22k", 3000)] {
        place(&mut s, "RES-0603", "R?", value, y);
    }
    s.fill_mpns_open();
    whole(&painted(&ctx, SMALL, |ui| s.fill_mpns_dialog(ui.ctx())), &["3 parts to fill in", "R?, R?"]);
    s.fill_mpns_apply();
    let mpns: Vec<String> = s.session.project.sch_components().map(|(_, c)| param(&c.params, "MPN").unwrap_or_default().to_string()).collect();
    assert!(mpns.iter().all(|m| !m.is_empty()) && mpns[0] == mpns[1] && mpns[0] != mpns[2], "{mpns:?}");
}
