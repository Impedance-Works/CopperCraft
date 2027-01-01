//! Bad input to schematic and general edit commands is refused with a fix and changes nothing,
//! repeated items act once, and paste and find/replace handle awkward values.

use coppercraft_engine::Session;
use serde_json::{Value, json};

fn sheet() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s
}

fn refused(s: &mut Session, id: &str, p: Value, want: &str) {
    let before = serde_json::to_value(&s.project).unwrap();
    let e = s.run(id, p).unwrap_err().to_string();
    assert!(e.contains(want), "{id}: {e}");
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before, "{id} changed the design when refused");
}

#[test]
fn edit_move_rotate_and_delete_check_and_deduplicate_items() {
    let mut s = sheet();
    let r = s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0]]})).unwrap();
    let id = r["ids"][0].as_u64().or(r["id"].as_u64()).expect("a wire id");
    let item = json!({"in": "sheet", "sheet": 0, "id": id});
    s.run("edit.move", json!({"items": [item, item], "dx": "50mil", "dy": 0})).unwrap();
    let at = |s: &Session| match &s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
        coppercraft_model::sch::Kind::Wire { points, .. } => points[0],
        _ => panic!("not a wire"),
    };
    assert_eq!(at(&s), coppercraft_model::geom::pt(1_270_000, 0), "the same item moves once");
    s.run("edit.rotate", json!({"items": [item, item], "angle": 90, "about": [0, 0]})).unwrap();
    assert_eq!(at(&s), coppercraft_model::geom::pt(0, 1_270_000), "the same item turns once");

    let before = s.project.clone();
    let missing = json!({"in": "sheet", "sheet": 0, "id": 999_999});
    let e = s.run("edit.delete", json!({"items": [missing]})).unwrap_err().to_string();
    assert!(e.contains("no item 999999") && e.contains("sheet 0"), "{e}");
    assert_eq!(s.project, before);
    refused(&mut s, "edit.move", json!({"items": [missing], "dx": 1, "dy": 0}), "no item 999999");
    refused(&mut s, "edit.rotate", json!({"items": [missing]}), "no item 999999");

    let mut b = coppercraft_engine::session();
    b.run("pcb.board.add", json!({"name": "B"})).unwrap();
    refused(&mut b, "edit.delete", json!({"items": [{"in": "board", "board": 0, "id": 999_999}]}), "no item 999999");
}

#[test]
fn paste_refuses_a_missing_target_and_a_huge_reference_point() {
    let mut s = coppercraft_engine::session();
    let sheet_clip = json!({"kind": "sheet", "at": [0, 0], "sheet_items": []});
    refused(&mut s, "edit.paste", json!({"clipboard": sheet_clip, "at": [0, 0], "sheet": 3}), "no sheet 3");
    refused(&mut s, "edit.paste_special", json!({"clipboard": sheet_clip, "at": [0, 0], "sheet": 3}), "no sheet 3");
    refused(&mut s, "edit.paste_array", json!({"clipboard": sheet_clip, "at": [0, 0], "count": 1, "sheet": 3}), "no sheet 3");
    let board_clip = json!({"kind": "board", "at": [0, 0], "board_items": []});
    refused(&mut s, "edit.paste", json!({"clipboard": board_clip, "at": [0, 0], "board": 2}), "no board 2");

    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let huge = json!({"kind": "sheet", "at": [i64::MIN, 0], "sheet_items": []});
    for cmd in ["edit.paste", "edit.paste_special"] {
        let before = serde_json::to_value(&s.project).unwrap();
        let e = s.run(cmd, json!({"clipboard": huge, "at": [0, 0], "sheet": 0})).unwrap_err().to_string();
        assert!(e.contains("coordinate range"), "{cmd}: {e}");
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before, "{cmd} changed the design when refused");
    }
}

#[test]
fn pasting_a_locked_part_makes_an_unlocked_copy() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let r = s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "5mm"], "designator": "R1"})).unwrap();
    let id = r["id"].as_u64().unwrap();
    s.run("pcb.lock", json!({"designators": ["R1"]})).unwrap();
    let item = json!({"in": "board", "board": 0, "id": id});
    s.run("edit.select", json!({"items": [item]})).unwrap();
    let r = s.run("edit.duplicate", json!({"offset": ["10mm", 0]})).unwrap();
    assert_eq!(r["duplicated"], 1, "{r}");
    let b = &s.project.boards[0];
    assert_eq!(b.components.len(), 2);
    assert!(b.components.iter().find(|c| c.id.0 == id).unwrap().locked, "the original stays locked");
    let copy = b.components.iter().find(|c| c.id.0 != id).unwrap();
    assert_eq!((copy.designator.as_str(), copy.locked), ("R?", false));
    let clip = s.run("edit.copy", json!({"items": [item]})).unwrap()["clipboard"].clone();
    assert_eq!(s.run("edit.paste", json!({"clipboard": clip, "at": ["30mm", "5mm"]})).unwrap()["pasted"], 1);
    assert_eq!(s.run("edit.paste_special", json!({"clipboard": clip, "at": ["40mm", "5mm"]})).unwrap()["pasted"], 1);
    assert_eq!(s.project.boards[0].components.len(), 4);
    assert!(s.project.boards[0].components.iter().filter(|c| c.id.0 != id).all(|c| !c.locked));
}

#[test]
fn paste_special_can_move_net_copper_to_a_drawing_layer_without_nets() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "net": "GND", "points": [["2mm", "2mm"], ["6mm", "2mm"]], "width": "0.25mm"})).unwrap();
    let id = r["ids"][0].as_u64().unwrap();
    let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap()["clipboard"].clone();
    let r = s.run("edit.paste_special", json!({"clipboard": clip, "at": ["20mm", "20mm"], "board": 0, "keep_nets": false, "layer": "top_overlay"})).unwrap();
    assert_eq!(r["pasted"], 1, "{r}");
    let new = s.project.boards[0].items.last().unwrap();
    assert!(new.net.is_none());
    assert!(matches!(&new.kind, coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::TopOverlay, .. }));
}

#[test]
fn find_and_replace_refuse_bad_fields_and_see_text_frames() {
    let mut s = coppercraft_engine::session();
    refused(&mut s, "edit.find_text", json!({"text": "x", "in": ["pins"]}), "`in` has `pins`");
    refused(&mut s, "edit.replace_text", json!({"find": "x", "replace": "y", "in": ["pins"]}), "`in` has `pins`");
    s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
    s.run("sch.place.drawing_tools.text_frame", json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["3000mil", "2000mil"], "text": "TODO: check"})).unwrap();
    let r = s.run("edit.find_text", json!({"text": "TODO"})).unwrap();
    assert_eq!(r["count"], 1, "{r}");
    assert_eq!(r["matches"][0]["field"], "text");
    s.run("edit.replace_text", json!({"find": "TODO", "replace": "DONE"})).unwrap();
    assert_eq!(s.run("edit.find_text", json!({"text": "DONE"})).unwrap()["count"], 1);
}

#[test]
fn rotate_survives_an_empty_wire() {
    let mut s = sheet();
    let r = s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0]]})).unwrap();
    let id = r["ids"][0].as_u64().or(r["id"].as_u64()).expect("a wire id");
    let item = s.project.sheets[0].items.iter_mut().find(|i| i.id.0 == id).unwrap();
    if let coppercraft_model::sch::Kind::Wire { points, .. } = &mut item.kind {
        points.clear();
    }
    let r = s.run("edit.rotate", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]}));
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn edit_delete_after_undoing_a_pour_restore_finds_the_selected_pour() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
    s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": 0, "points": [[0, 0], ["20mm", 0], ["20mm", "10mm"], [0, "10mm"]], "settings": {"remove_islands": false}})).unwrap();
    s.run("pcb.tools.polygon_pours.shelve_all_polygons", json!({"board": 0})).unwrap();
    s.run("pcb.tools.polygon_pours.restore_all_polygons", json!({"board": 0})).unwrap();
    assert_eq!(s.selection.len(), 1);
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project.boards[0].shelved.len(), 1);
    let r = s.run("edit.delete", json!({})).unwrap();
    assert_eq!(r["deleted"], 0, "{r}");
    assert!(s.selection.is_empty());
}

#[test]
fn edit_delete_refuses_a_deleted_union_member_again() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["1mm", 0], ["2mm", 0]], "width": "0.2mm"})).unwrap();
    let ids = r["ids"].as_array().unwrap();
    let (a, b) = (ids[0].as_u64().unwrap(), ids[1].as_u64().unwrap());
    s.run("pcb.tools.convert.create_union_from_selected_objects", json!({"board": 0, "items": [a, b]})).unwrap();
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": a}]})).unwrap();
    assert_eq!(s.project.boards[0].unions.len(), 1, "the union stays");
    let e = s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": a}]})).unwrap_err().to_string();
    assert!(e.contains(&format!("no item {a}")), "{e}");
}

#[test]
fn deleting_a_big_selection_checks_each_id_once() {
    use std::time::{Duration, Instant};
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let id = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["1mm", 0]], "width": "0.2mm"})).unwrap()["ids"][0].as_u64().unwrap();
    let proto = (**s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap()).clone();
    s.project.boards[0].items.clear();
    let n = 100_000;
    for _ in 0..n {
        let mut i = proto.clone();
        i.id = s.project.new_id();
        s.project.boards[0].items.push(i.into());
    }
    let items: Vec<Value> = s.project.boards[0].items.iter().map(|i| json!({"in": "board", "board": 0, "id": i.id.0})).collect();
    let start = Instant::now();
    let r = s.run("edit.delete", json!({"items": items})).unwrap();
    let took = start.elapsed();
    assert_eq!(r["deleted"], n as u64, "{r}");
    // Far above the few seconds this takes, as the whole suite runs beside it; one search per id
    // is a minute.
    assert!(took < Duration::from_secs(30), "deleting {n} selected items took {took:?}");
}
