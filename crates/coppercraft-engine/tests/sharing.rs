//! Undo snapshots and drag previews share every document an edit leaves alone (#107).

use coppercraft_engine::Session;
use coppercraft_model::Shared;
use serde_json::json;

fn two_sheets_and_a_board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "B"})).unwrap();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s
}

#[test]
fn an_edit_copies_only_what_it_changes_and_undo_restores_the_shared_original() {
    let mut s = two_sheets_and_a_board();
    let before = s.project.clone();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["1500mil", "1000mil"]]})).unwrap();
    assert!(!Shared::same(&before.sheets[0], &s.project.sheets[0]));
    assert!(Shared::same(&before.sheets[1], &s.project.sheets[1]));
    assert!(Shared::same(&before.boards[0], &s.project.boards[0]));
    s.undo().unwrap();
    assert!(Shared::same(&before.sheets[0], &s.project.sheets[0]), "the undo snapshot is the original sheet, not a copy");

    // Within a sheet, the objects an edit leaves alone stay shared too.
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["0mil", "0mil"], ["500mil", "0mil"]]})).unwrap();
    let before = s.project.clone();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["0mil", "500mil"], ["500mil", "500mil"]]})).unwrap();
    let (was, now) = (&before.sheets[0].items, &s.project.sheets[0].items);
    assert_eq!(now.len(), was.len() + 1);
    assert!(was.iter().all(|w| now.iter().any(|n| Shared::same(w, n))));

    let before = s.project.clone();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1000mil", "1000mil"], ["1500mil", "1000mil"]], "width": "10mil"})).unwrap();
    assert!(Shared::same(&before.sheets[0], &s.project.sheets[0]) && Shared::same(&before.sheets[1], &s.project.sheets[1]));
    let (was, now) = (&before.boards[0].items, &s.project.boards[0].items);
    assert_eq!(now.len(), was.len() + 1);
    assert!(was.iter().all(|w| now.iter().any(|n| Shared::same(w, n))));
}

#[test]
fn a_preview_returns_the_edited_copy_and_leaves_the_session_alone() {
    let mut s = two_sheets_and_a_board();
    let (before, edits) = (s.project.clone(), s.edits);
    let p = s.preview("sch.place.wire", json!({"sheet": 1, "points": [["0mil", "0mil"], ["500mil", "0mil"]]})).unwrap();
    assert_eq!(p.sheets[1].items.len(), before.sheets[1].items.len() + 1);
    assert!(Shared::same(&p.sheets[0], &before.sheets[0]) && Shared::same(&p.boards[0], &before.boards[0]));
    assert!(Shared::same(&s.project.sheets[1], &before.sheets[1]));
    assert_eq!(s.edits, edits);
    assert_eq!(s.undo().as_deref(), Some("Add Board"), "a preview adds no undo step");
    assert!(s.preview("sch.place.wire", json!({"sheet": 9, "points": [["0mil", "0mil"], ["1mil", "0mil"]]})).is_err());
}

/// A preview with a result keeps every guard: no project, selection, dirty or history change, on
/// success, command error and refused command alike.
#[test]
fn a_preview_with_result_returns_the_result_and_restores_the_session_after_refusals() {
    let mut s = two_sheets_and_a_board();
    let placed = s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["1500mil", "1000mil"]]})).unwrap();
    let id = placed["id"].as_u64().unwrap();
    s.run("edit.select", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
    s.dirty = false;
    let snapshot = |s: &Session| {
        let (undo, redo) = s.history();
        (s.project.clone(), s.selection.clone(), s.dirty, undo.into_iter().map(str::to_string).collect::<Vec<_>>(), redo.into_iter().map(str::to_string).collect::<Vec<_>>(), s.edits)
    };
    let before = snapshot(&s);
    let (p, result) = s.preview_with_result("sch.place.wire", json!({"sheet": 1, "points": [["0mil", "0mil"], ["500mil", "0mil"]]})).unwrap();
    assert!(result["id"].is_u64(), "{result}");
    assert_eq!(p.sheets[1].items.len(), before.0.sheets[1].items.len() + 1);
    assert_eq!(snapshot(&s), before, "a preview leaves the session as it was");
    s.dirty = true;
    let before = snapshot(&s);
    assert!(s.preview_with_result("sch.place.wire", json!({"sheet": 9, "points": [["0mil", "0mil"], ["1mil", "0mil"]]})).is_err());
    assert_eq!(snapshot(&s), before, "a failed preview restores the session");
    let e = s.preview_with_result("edit.undo", json!({})).unwrap_err().to_string();
    assert!(e.contains("cannot be previewed"), "{e}");
    assert_eq!(snapshot(&s), before, "a refused preview leaves the session as it was");
}

/// Only drags and placements preview: undo, save and the like are refused and change nothing.
#[test]
fn a_preview_refuses_commands_with_other_effects() {
    let mut s = two_sheets_and_a_board();
    let dir = std::env::temp_dir().join(format!("cc-preview-{}", std::process::id()));
    let path = dir.join("p.ccprj");
    for (id, params) in [("edit.undo", json!({})), ("edit.redo", json!({})), ("project.save", json!({"path": path.to_string_lossy()}))] {
        let e = s.preview(id, params).unwrap_err().to_string();
        assert!(e.contains("cannot be previewed"), "{id}: {e}");
    }
    assert!(!path.exists(), "nothing written");
    assert_eq!(s.undo().as_deref(), Some("Add Board"), "the history is as it was");
}

/// A parameter edit or a rename copies only the sheets holding the part's units.
#[test]
fn a_parameter_edit_copies_only_the_sheets_it_changes() {
    let mut s = coppercraft_engine::session();
    for name in ["A", "B", "C"] {
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
    }
    let u1a = s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": ["1000mil", "1000mil"], "designator": "U1"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "OPAMP-DUAL-SOIC8", "at": ["1000mil", "1000mil"], "designator": "U1"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 2, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
    let shared = |a: &coppercraft_model::Project, b: &coppercraft_model::Project| (0..3).map(|i| Shared::same(&a.sheets[i], &b.sheets[i])).collect::<Vec<_>>();
    let mpn = |s: &Session, sheet: usize| s.project.sheets[sheet].items.iter().find_map(|i| match &i.kind { coppercraft_model::sch::Kind::Component(c) => c.params.iter().find(|p| p.name == "MPN").map(|p| p.value.clone()), _ => None });

    let before = s.project.clone();
    s.run("sch.set_param", json!({"sheet": 2, "id": s.project.sheets[2].items[0].id.0, "name": "Value", "value": "10k"})).unwrap();
    assert_eq!(shared(&before, &s.project), [true, true, false]);

    for params in [json!({"designator": "U1", "name": "MPN", "value": "LM358"}), json!({"sheet": 0, "id": u1a["id"], "name": "MPN", "value": "TLV9062"})] {
        let before = s.project.clone();
        s.run("sch.set_param", params).unwrap();
        assert_eq!(shared(&before, &s.project), [false, false, true], "both units change, R1's sheet stays shared");
        assert_eq!(mpn(&s, 0), mpn(&s, 1));
    }
    assert_eq!(mpn(&s, 1).as_deref(), Some("TLV9062"));

    let before = s.project.clone();
    s.run("sch.set_param", json!({"sheet": 0, "id": u1a["id"], "name": "Designator", "value": "U5"})).unwrap();
    assert_eq!(shared(&before, &s.project), [false, false, true]);
    let names: Vec<String> = s.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
    assert_eq!(names.iter().filter(|d| *d == "U5").count(), 2, "{names:?}");
}

/// Three sheets holding one resistor each (R1, R2, R3), every pin on its own named net, and a board
/// made from them.
fn a_resistor_on_each_of_three_sheets() -> Session {
    let mut s = coppercraft_engine::session();
    for (sheet, name) in ["A", "B", "C"].into_iter().enumerate() {
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
        s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": format!("R{}", sheet + 1)})).unwrap();
        for (end, at) in ["800mil", "1200mil"].into_iter().enumerate() {
            s.run("sch.place.net_label", json!({"sheet": sheet, "at": [at, "1000mil"], "text": format!("{name}{end}")})).unwrap();
        }
    }
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    s
}

/// Which of the three sheets are still shared with `before`.
fn still_shared(before: &coppercraft_model::Project, s: &Session) -> Vec<bool> {
    (0..3).map(|i| Shared::same(&before.sheets[i], &s.project.sheets[i])).collect()
}

#[test]
fn back_annotate_copies_only_the_sheets_it_renames_on() {
    let mut s = a_resistor_on_each_of_three_sheets();
    let before = s.project.clone();
    s.run("sch.back_annotate", json!({"mapping": [{"from": "R2", "to": "R9"}]})).unwrap();
    assert_eq!(still_shared(&before, &s), [true, false, true]);
}

/// Update Schematics in Project: each kind of board change copies only the sheet of its part.
#[test]
fn update_from_pcb_copies_only_the_sheets_it_changes() {
    let update = |s: &mut Session, action: &str, shared: [bool; 3]| {
        let before = s.project.clone();
        let r = s.run("sch.update_from_pcb", json!({})).unwrap();
        let actions: Vec<&str> = r["changes"].as_array().unwrap().iter().map(|c| c["action"].as_str().unwrap()).collect();
        assert_eq!(actions, [action], "{r}");
        assert_eq!(still_shared(&before, s), shared, "{action}");
    };
    let mut s = a_resistor_on_each_of_three_sheets();
    s.project.boards[0].components.iter_mut().find(|c| c.designator == "R3").unwrap().designator = "R7".into();
    update(&mut s, "Change Designator", [true, true, false]);
    s.run("pcb.component.set", json!({"designator": "R2", "footprint": "RES-0805"})).unwrap();
    update(&mut s, "Change Footprint", [true, false, true]);
    s.run("pcb.swap_pins", json!({"pins": ["R1.1", "R1.2"]})).unwrap();
    update(&mut s, "Swap Pins", [false, true, true]);
}
