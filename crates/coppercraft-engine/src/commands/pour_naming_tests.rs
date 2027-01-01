use crate::Session;
use coppercraft_model::geom::pt;
use coppercraft_model::pcb;
use serde_json::{Value, json};

const AREA: i64 = 8_000_000;

fn board(name: &str) -> Session {
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": name})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
    s
}

fn area(x: i64) -> Value {
    json!([[x, 2_000_000], [x + AREA, 2_000_000], [x + AREA, 2_000_000 + AREA], [x, 2_000_000 + AREA]])
}

fn add(s: &mut Session, board: usize, name: Option<&str>, layer: &str, x: i64) -> u64 {
    let mut p = json!({"board": board, "layer": layer, "points": area(x), "settings": {"remove_islands": false}});
    if let Some(name) = name {
        p["name"] = json!(name);
    }
    s.run("pcb.pour.add", p).unwrap()["id"].as_u64().unwrap()
}

fn names(s: &Session, board: usize) -> Vec<String> {
    let mut v: Vec<String> = s.project.boards[board].items.iter().chain(&s.project.boards[board].shelved).filter_map(|i| match &i.kind {
        pcb::Kind::Pour(p) => Some(p.name.clone()),
        _ => None,
    }).collect();
    v.sort();
    v
}

fn name_of(s: &Session, board: usize, id: u64) -> String {
    s.project.boards[board].items.iter().chain(&s.project.boards[board].shelved).find(|i| i.id.0 == id).and_then(|i| match &i.kind {
        pcb::Kind::Pour(p) => Some(p.name.clone()),
        _ => None,
    }).unwrap()
}

fn pasted_id(s: &Session) -> u64 {
    match s.selection[0] {
        crate::Sel::Board { id, .. } => id,
        _ => unreachable!("a pasted board item is selected"),
    }
}

#[test]
fn a_new_pour_takes_the_next_name_above_every_pour_in_use() {
    let mut s = board("B");
    let first = add(&mut s, 0, None, "top", 2_000_000);
    assert_eq!(name_of(&s, 0, first), "Polygon 1");
    assert_eq!(name_of(&s, 0, add(&mut s, 0, None, "top", 2_000_000)), "Polygon 2");
    s.run("pcb.pour.remove", json!({"board": 0, "id": first})).unwrap();
    assert_eq!(name_of(&s, 0, add(&mut s, 0, None, "top", 2_000_000)), "Polygon 3", "no two pours share a name after a delete");
    assert_eq!(name_of(&s, 0, add(&mut s, 0, Some("GND plane"), "top", 2_000_000)), "GND plane", "a given name is left alone");
    assert_eq!(name_of(&s, 0, add(&mut s, 0, None, "top", 2_000_000)), "Polygon 4");
    let shelved = add(&mut s, 0, None, "top", 2_000_000);
    s.run("pcb.tools.polygon_pours.shelve_selected", json!({"board": 0, "ids": [shelved]})).unwrap();
    assert_eq!(name_of(&s, 0, add(&mut s, 0, None, "top", 2_000_000)), "Polygon 6", "a shelved pour's name is still in use");
}

#[test]
fn a_copied_pour_takes_a_free_name_on_the_same_board_and_keeps_it_where_free() {
    let mut s = board("B");
    let id = add(&mut s, 0, Some("Polygon 1"), "top", 2_000_000);
    let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap()["clipboard"].clone();
    let r = s.run("edit.paste", json!({"clipboard": clip, "at": ["20mm", "20mm"], "board": 0})).unwrap();
    assert_eq!(r["pasted"], 1);
    assert_eq!(name_of(&s, 0, pasted_id(&s)), "Polygon 2");
    // Rubber Stamp pastes the same copy again: each one needs its own name.
    s.run("edit.paste", json!({"clipboard": clip, "at": ["25mm", "20mm"], "board": 0})).unwrap();
    assert_eq!(name_of(&s, 0, pasted_id(&s)), "Polygon 3");
    // Pasting onto another board where the name is free keeps the name.
    s.run("pcb.board.add", json!({"name": "B2"})).unwrap();
    s.run("edit.paste", json!({"clipboard": clip, "at": ["20mm", "20mm"], "board": 1})).unwrap();
    assert_eq!(name_of(&s, 1, pasted_id(&s)), "Polygon 1");
}

#[test]
fn a_duplicated_pour_takes_a_new_name() {
    let mut s = board("B");
    let id = add(&mut s, 0, Some("Polygon 1"), "top", 2_000_000);
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
    let r = s.run("edit.duplicate", json!({"offset": ["10mm", 0]})).unwrap();
    assert_eq!(r["duplicated"], 1);
    assert_eq!(name_of(&s, 0, pasted_id(&s)), "Polygon 2");
}

#[test]
fn pasted_array_pours_each_take_a_new_name() {
    let mut s = board("B");
    let id = add(&mut s, 0, Some("Polygon 1"), "top", 2_000_000);
    let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap()["clipboard"].clone();
    let r = s.run("edit.paste_array", json!({"clipboard": clip, "at": ["20mm", "20mm"], "count": 3, "step": ["2mm", 0], "board": 0})).unwrap();
    assert_eq!(r["copies"], 3);
    assert_eq!(names(&s, 0), ["Polygon 1", "Polygon 2", "Polygon 3", "Polygon 4"]);
}

#[test]
fn an_exploded_pour_takes_a_free_name() {
    let mut s = board("B");
    add(&mut s, 0, Some("Polygon 1"), "top", 2_000_000);
    let comp = s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["20mm", "10mm"], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
    let id = s.project.new_id();
    let outline = vec![pt(0, 0), pt(2_000_000, 0), pt(2_000_000, 2_000_000), pt(0, 2_000_000)];
    let k = s.project.boards[0].components.iter().position(|c| c.id.0 == comp).unwrap();
    s.project.boards[0].components[k].footprint.items.push(pcb::Item {
        id,
        origin: None,
        net: None,
        kind: pcb::Kind::Pour(pcb::Pour { name: "Polygon 1".into(), layer: pcb::Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 }),
    });
    let r = s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({"board": 0, "designators": ["R1"]})).unwrap();
    let ids: Vec<u64> = r["exploded"]["R1"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
    let pour = ids.into_iter().find(|id| s.project.boards[0].items.iter().any(|i| i.id.0 == *id && matches!(i.kind, pcb::Kind::Pour(_)))).unwrap();
    assert_eq!(name_of(&s, 0, pour), "Polygon 2");
}

#[test]
fn a_name_another_pour_has_is_refused_for_a_new_or_renamed_pour() {
    let mut s = board("B");
    let first = add(&mut s, 0, None, "top", 2_000_000);
    let second = add(&mut s, 0, Some("GND"), "bottom", 2_000_000);
    let e = s.run("pcb.pour.add", json!({"board": 0, "layer": "top", "points": area(2_000_000), "name": "Polygon 1", "settings": {"remove_islands": false}})).unwrap_err().to_string();
    assert!(e.contains("\"Polygon 1\"") && e.contains(&format!("id {first}")) && e.contains("choose another name"), "{e}");
    assert_eq!(names(&s, 0), ["GND", "Polygon 1"]);
    let e = s.run("pcb.pour.set", json!({"board": 0, "id": second, "name": "Polygon 1"})).unwrap_err().to_string();
    assert!(e.contains("\"Polygon 1\"") && e.contains(&format!("id {first}")) && e.contains("rename that one first"), "{e}");
    s.run("pcb.pour.set", json!({"board": 0, "id": second, "name": "GND"})).unwrap();
    s.run("pcb.pour.set", json!({"board": 0, "id": second, "name": "GND plane"})).unwrap();
    assert_eq!(name_of(&s, 0, second), "GND plane");
    s.run("pcb.tools.polygon_pours.shelve_selected", json!({"board": 0, "ids": [first]})).unwrap();
    let e = s.run("pcb.pour.set", json!({"board": 0, "id": second, "name": "Polygon 1"})).unwrap_err().to_string();
    assert!(e.contains("\"Polygon 1\"") && e.contains(&format!("id {first}")), "{e}");
    let e = s.run("pcb.pour.add", json!({"board": 0, "layer": "top", "points": area(2_000_000), "name": "Polygon 1", "settings": {"remove_islands": false}})).unwrap_err().to_string();
    assert!(e.contains("already called \"Polygon 1\""), "{e}");
    let third = add(&mut s, 0, None, "top", 2_000_000);
    let e = s.run("pcb.pour.set", json!({"board": 0, "ids": [second, third], "name": "Shared"})).unwrap_err().to_string();
    assert!(e.contains("several pours") && e.contains("Shared"), "{e}");
}

#[test]
fn design_check_tells_apart_pours_that_share_a_name() {
    let mut s = board("B");
    let ids = [s.project.new_id(), s.project.new_id()];
    let outline = vec![pt(1_000_000, 1_000_000), pt(10_000_000, 1_000_000), pt(10_000_000, 10_000_000), pt(1_000_000, 10_000_000)];
    let b = &mut *s.project.boards[0];
    b.nets.push(pcb::Net { name: "GND".into() });
    b.nets.push(pcb::Net { name: "VCC".into() });
    for (id, layer, net) in [(ids[0], pcb::Layer::Copper(0), 0u32), (ids[1], pcb::Layer::Copper(1), 1u32)] {
        let item = pcb::Item { id, origin: None, net: Some(pcb::NetId(net)), kind: pcb::Kind::Pour(pcb::Pour { name: "GND".into(), layer, outline: outline.clone(), net: Some(pcb::NetId(net)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 }) };
        b.items.push(item.into());
    }
    let report = s.run("design.check", json!({"board": 0})).unwrap();
    let check = report["checks"].as_array().unwrap().iter().find(|c| c["name"] == "pours_current").unwrap();
    let details = check["details"].as_array().unwrap();
    assert_eq!(details.len(), 1);
    let msg = details[0].as_str().unwrap();
    assert!(msg.contains("\"GND\" (Top Layer, GND)") && msg.contains("\"GND\" (Bottom Layer, VCC)"), "{msg}");

    // Unique names keep their message unchanged.
    let mut s = board("B");
    let id = add(&mut s, 0, Some("GND"), "top", 2_000_000);
    let b = &mut *s.project.boards[0];
    if let pcb::Kind::Pour(p) = &mut b.items.iter_mut().find(|i| i.id.0 == id).unwrap().kind {
        p.fill.clear();
        p.poured = 1;
    }
    let report = s.run("design.check", json!({"board": 0})).unwrap();
    let check = report["checks"].as_array().unwrap().iter().find(|c| c["name"] == "pours_current").unwrap();
    let msg = check["details"][0].as_str().unwrap();
    assert!(msg.starts_with("out-of-date pour \"GND\" on board \"B\","), "{msg}");
    assert!(!msg.contains("(Top Layer"), "{msg}");
}
