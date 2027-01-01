//! Component classes through the commands: made and edited, kept on their parts, and used by
//! rooms and Arrange By Sheet.

use coppercraft_engine::Session;
use coppercraft_model::geom::mm;
use serde_json::{Value, json};

fn led_board() -> Session {
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    s
}

fn violations(s: &mut Session, kind: &str) -> Vec<Value> {
    let v = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    v["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == kind).cloned().collect()
}

fn members(s: &Session, class: &str) -> Vec<String> {
    s.project.boards[0].component_classes.iter().find(|c| c.name == class).map(|c| c.components.clone()).unwrap_or_default()
}

#[test]
fn a_class_is_made_changed_renamed_and_deleted() {
    let mut s = led_board();
    let mut d: Vec<String> = s.project.boards[0].components.iter().take(3).map(|c| c.designator.clone()).collect();
    d.sort();
    let e = s.run("pcb.component_class.set", json!({"name": "Grp", "components": ["ZZ9"]})).unwrap_err().to_string();
    assert!(e.contains("no component ZZ9 on the board (update the PCB first)"), "{e}");
    let e = s.run("pcb.component_class.set", json!({"name": "all components", "components": []})).unwrap_err().to_string();
    assert!(e.contains("built in"), "{e}");
    assert!(s.project.boards[0].component_classes.is_empty(), "a refused command left a class behind");
    // Designators are kept as the board spells them, in the order given, each once.
    let r = s.run("pcb.component_class.set", json!({"name": "Grp", "components": [d[1].to_lowercase(), d[0], d[1]]})).unwrap();
    assert_eq!(r, json!({"name": "Grp", "components": [d[1], d[0]]}));
    let r = s.run("pcb.component_class.set", json!({"name": "grp", "add": [d[2]], "remove": [d[0].to_lowercase()]})).unwrap();
    assert_eq!(r, json!({"name": "Grp", "components": [d[1], d[2]]}));
    s.run("pcb.component_class.set", json!({"name": "Other"})).unwrap();
    let e = s.run("pcb.component_class.set", json!({"name": "Grp", "rename": "other"})).unwrap_err().to_string();
    assert!(e.contains("cannot rename Grp"), "{e}");
    // Altium's own classes cannot be made, and nothing can be renamed to one.
    for own in ["All Components", "top side components", "Bottom Side Components", "Inside Board Components", "Outside Board Components"] {
        for params in [json!({"name": own, "components": []}), json!({"name": "Grp", "rename": own})] {
            let e = s.run("pcb.component_class.set", params).unwrap_err().to_string();
            assert!(e.contains("is built in") && e.contains("pick another name"), "{e}");
        }
    }
    let e = s.run("pcb.class.set", json!({"name": "Nets"})).and_then(|_| s.run("pcb.class.set", json!({"name": "Nets", "rename": "all nets"}))).unwrap_err().to_string();
    assert!(e.contains("\"All Nets\" is built in"), "{e}");
    s.run("pcb.component_class.set", json!({"name": "Grp", "rename": "Supply"})).unwrap();
    let list = s.run("pcb.component_class.set", json!({"board": 0})).unwrap();
    assert_eq!(list, json!({"classes": [{"name": "Supply", "components": [d[1], d[2]]}, {"name": "Other", "components": []}]}));
    let e = s.run("pcb.component_class.delete", json!({"name": "Grp"})).unwrap_err().to_string();
    assert!(e.contains("no component class Grp (the board has: Supply, Other)"), "{e}");
    let left = s.run("pcb.component_class.delete", json!({"name": "supply"})).unwrap();
    assert_eq!(left, json!({"classes": [{"name": "Other", "components": []}]}));
    s.undo();
    assert_eq!(members(&s, "Supply"), [d[1].clone(), d[2].clone()]);
}

/// A room placed without `parts` holds the class of its name; without the class it only warns.
#[test]
fn a_room_checks_the_class_of_its_name() {
    let mut s = led_board();
    let d: Vec<String> = s.project.boards[0].components.iter().take(2).map(|c| c.designator.clone()).collect();
    let far = mm(500.0);
    s.run("pcb.place.room", json!({"name": "Away", "a": [far, far], "b": [far + mm(5.0), far + mm(5.0)]})).unwrap();
    assert!(violations(&mut s, "room").is_empty());
    let w = violations(&mut s, "unchecked_scope");
    assert!(w.len() == 1 && w[0]["message"].as_str().unwrap().contains("pcb.component_class.set"), "{w:?}");
    s.run("pcb.component_class.set", json!({"name": "Away", "components": d})).unwrap();
    let v = violations(&mut s, "room");
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v.iter().all(|v| v["message"].as_str().unwrap().contains("is not inside room Away")), "{v:?}");
    assert!(violations(&mut s, "unchecked_scope").is_empty());
    s.run("pcb.component_class.delete", json!({"name": "Away"})).unwrap();
    assert!(violations(&mut s, "room").is_empty());
    assert_eq!(violations(&mut s, "unchecked_scope").len(), 1);
}

/// A renamed part stays in its classes, a deleted one leaves them, and undo puts both back.
#[test]
fn classes_follow_a_renamed_and_a_deleted_part() {
    let mut s = led_board();
    let (a, b, b_id) = { let c = &s.project.boards[0].components; (c[0].designator.clone(), c[1].designator.clone(), c[1].id.0) };
    s.run("pcb.component_class.set", json!({"name": "Grp", "components": [a, b]})).unwrap();
    s.run("pcb.component.set", json!({"designator": a, "new_designator": "ZZ7"})).unwrap();
    let want = vec!["ZZ7".to_string(), b.clone()];
    assert_eq!(members(&s, "Grp"), want);
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": b_id}]})).unwrap();
    assert_eq!(members(&s, "Grp"), ["ZZ7"]);
    s.undo();
    assert_eq!(members(&s, "Grp"), want);
}

/// A renamed part keeps its pads in their class and a renamed pour stays in its own; deleting
/// either takes it out, and undo puts it back.
#[test]
fn pad_and_polygon_classes_follow_their_parts_and_pours() {
    use coppercraft_model::pcb::{PadClass, PolygonClass};
    let mut s = led_board();
    let part = s.project.boards[0].components[0].designator.clone();
    let pour = s.run("pcb.pour.add", json!({"board": 0, "layer": "top", "net": "GND", "points": [[0, 0], ["5mm", 0], ["5mm", "5mm"], [0, "5mm"]]})).unwrap()["id"].clone();
    s.run("pcb.pour.set", json!({"board": 0, "id": pour, "name": "rim"})).unwrap();
    s.project.boards[0].pad_classes = vec![PadClass { name: "Hot".into(), pads: vec![format!("{part}-1")] }];
    s.project.boards[0].polygon_classes = vec![PolygonClass { name: "ToEdge".into(), polygons: vec!["rim".into()] }];
    s.run("pcb.component.set", json!({"designator": part, "new_designator": "ZZ7"})).unwrap();
    assert_eq!(s.project.boards[0].pad_classes[0].pads, ["ZZ7-1"]);
    s.run("pcb.pour.set", json!({"board": 0, "id": pour, "name": "edge"})).unwrap();
    assert_eq!(s.project.boards[0].polygon_classes[0].polygons, ["edge"]);
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": pour}]})).unwrap();
    assert!(s.project.boards[0].polygon_classes[0].polygons.is_empty());
    s.undo();
    assert_eq!(s.project.boards[0].polygon_classes[0].polygons, ["edge"]);
}

/// A renamed pad keeps its class, and undo puts the old name back.
#[test]
fn a_renamed_pad_stays_in_its_class_and_undo_puts_it_back() {
    use coppercraft_model::pcb::{Kind, PadClass};
    let dir = std::env::temp_dir().join(format!("cc-pad-class-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    s.project.boards[0].pad_classes = vec![PadClass { name: "Hot".into(), pads: vec!["R1-1".into()] }];
    let id = s.run("part.open", json!({"part": "RES-0603"})).unwrap()["part"].as_str().unwrap().to_string();
    s.run("part.pad.set", json!({"part": id, "pad": "1", "name": "A"})).unwrap();
    s.run("part.save", json!({"part": id})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["R1"], "part": id})).unwrap();
    let b = &s.project.boards[0];
    assert!(b.components[0].footprint.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.name == "A")));
    assert_eq!(b.pad_classes[0].pads, ["R1-A"]);
    assert_eq!((b.pad_classes_of("R1", "A"), b.pad_classes_of("R1", "1")), (vec!["Hot".to_string()], vec![]));
    s.undo();
    let b = &s.project.boards[0];
    assert_eq!(b.pad_classes[0].pads, ["R1-1"]);
    assert_eq!(b.pad_classes_of("R1", "1"), ["Hot"]);
    assert!(b.components[0].footprint.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.name == "1")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Deleting a pad and adding a new one that reuses its item id in another place must not move a
/// pad class or a stale net to the new pad; undo brings the old pad and both back.
#[test]
fn a_reused_pad_id_does_not_take_a_class_or_net() {
    use coppercraft_model::pcb::{Kind, PadClass};
    let dir = std::env::temp_dir().join(format!("cc-pad-reuse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    s.run("part.new", json!({"id": "TWO", "prefix": "J"})).unwrap();
    s.run("part.pin.add", json!({"part": "TWO", "at": ["-200mil", 0], "side": "left", "number": "1", "name": "1"})).unwrap();
    s.run("part.pin.add", json!({"part": "TWO", "at": ["200mil", 0], "side": "right", "number": "2", "name": "2"})).unwrap();
    let p1 = s.run("part.pad.add", json!({"part": "TWO", "at": ["-1mm", 0], "size": ["1mm", "1mm"], "name": "1"})).unwrap();
    let p2 = s.run("part.pad.add", json!({"part": "TWO", "at": ["1mm", 0], "size": ["1mm", "1mm"], "name": "2"})).unwrap();
    assert_eq!((p1["id"].as_u64(), p2["id"].as_u64()), (Some(1), Some(2)));
    s.run("part.save", json!({"part": "TWO"})).unwrap();
    s.run("part.close", json!({"part": "TWO"})).unwrap();
    s.run("pcb.place.footprint", json!({"board": 0, "part": "TWO", "at": ["10mm", "10mm"], "designator": "J1"})).unwrap();
    s.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": ["IN", "OUT"], "pads": {"J1.1": "IN", "J1.2": "OUT"}})).unwrap();
    s.project.boards[0].pad_classes = vec![PadClass { name: "Hot".into(), pads: vec!["J1-2".into()] }];
    s.run("part.open", json!({"part": "TWO"})).unwrap();
    s.run("part.pad.remove", json!({"part": "TWO", "pad": "2"})).unwrap();
    let added = s.run("part.pad.add", json!({"part": "TWO", "at": ["3mm", "2mm"], "size": ["1.5mm", "1.5mm"], "name": "A"})).unwrap();
    assert_eq!(added["id"], 2, "the new pad reuses the removed pad's item id");
    s.run("part.save", json!({"part": "TWO"})).unwrap();
    s.run("part.close", json!({"part": "TWO"})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["J1"], "part": "TWO"})).unwrap();
    let pad_net = |s: &Session, pad: &str| -> Option<Option<String>> {
        let b = &s.project.boards[0];
        let c = b.components.iter().find(|c| c.designator == "J1").unwrap();
        c.footprint.items.iter().find_map(|i| match &i.kind {
            Kind::Pad(p) if p.name == pad => Some(p.net.and_then(|n| b.net_name(n)).map(str::to_string)),
            _ => None,
        })
    };
    assert!(s.project.boards[0].pad_classes[0].pads.is_empty(), "{:?}", s.project.boards[0].pad_classes[0].pads);
    assert!(s.project.boards[0].pad_classes_of("J1", "A").is_empty());
    assert_eq!((pad_net(&s, "A"), pad_net(&s, "1"), pad_net(&s, "2")), (Some(None), Some(Some("IN".to_string())), None));
    s.undo();
    assert_eq!(s.project.boards[0].pad_classes[0].pads, ["J1-2"]);
    assert_eq!((pad_net(&s, "A"), pad_net(&s, "2")), (None, Some(Some("OUT".to_string()))));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A renamed part, and two parts whose designators swap in one update, keep their pad classes;
/// undo puts both back.
#[test]
fn part_renames_and_swaps_keep_pad_classes_and_undo_puts_them_back() {
    use coppercraft_model::pcb::PadClass;
    use coppercraft_model::sch;
    let mut s = led_board();
    let part = s.project.boards[0].components[0].designator.clone();
    s.project.boards[0].pad_classes = vec![PadClass { name: "Hot".into(), pads: vec![format!("{part}-1")] }];
    s.run("pcb.component.set", json!({"designator": part, "new_designator": "ZZ7"})).unwrap();
    assert_eq!(s.project.boards[0].pad_classes[0].pads, ["ZZ7-1"]);
    assert_eq!(s.project.boards[0].pad_classes_of("ZZ7", "1"), ["Hot"]);
    assert!(s.project.boards[0].pad_classes_of(&part, "1").is_empty());
    s.undo();
    assert_eq!(s.project.boards[0].pad_classes[0].pads, [format!("{part}-1")]);

    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (d, x) in [("R1", 0), ("R2", 1000)] {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), 0], "designator": d})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    s.project.boards[0].pad_classes = vec![PadClass { name: "Hot".into(), pads: vec!["R1-1".into(), "R2-1".into()] }];
    for item in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut item.kind {
            let old = c.designator.clone();
            c.designator = match old.as_str() {
                "R1" => "R2".into(),
                "R2" => "R1".into(),
                _ => old,
            };
        }
    }
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    let b = &s.project.boards[0];
    assert_eq!(b.pad_classes[0].pads, ["R2-1", "R1-1"]);
    assert_eq!((b.pad_classes_of("R2", "1"), b.pad_classes_of("R1", "1")), (vec!["Hot".to_string()], vec!["Hot".to_string()]));
    s.undo();
    let b = &s.project.boards[0];
    assert_eq!(b.pad_classes[0].pads, ["R1-1", "R2-1"]);
    let mut ds: Vec<&str> = b.components.iter().map(|c| c.designator.as_str()).collect();
    ds.sort();
    assert_eq!(ds, ["R1", "R2"]);
}

/// Arrange By Sheet makes the class each sheet's room is scoped to, so the rooms check their
/// parts and hold them.
#[test]
fn arrange_by_sheet_makes_the_class_its_rooms_use() {
    let mut s = led_board();
    let r = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
    let rooms: Vec<String> = r["rooms_made"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert!(!rooms.is_empty() && r["classes_set"] == r["rooms_made"], "{r}");
    let b = &s.project.boards[0];
    let held: usize = b.component_classes.iter().map(|c| c.components.len()).sum();
    assert_eq!(held, r["moved"].as_u64().unwrap() as usize);
    for room in &rooms {
        let rule = b.rules.iter().find(|r| r.name() == room).unwrap();
        assert_eq!(rule.scope1(), format!("InComponentClass('{room}')"));
    }
    assert!(violations(&mut s, "unchecked_scope").is_empty() && violations(&mut s, "room").is_empty());
    // Doing it again changes no class.
    let again = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
    assert_eq!(again["classes_set"], json!([]));
    // A class that already holds exactly a sheet's parts (Altium names one after the sheet
    // symbol) names the room, and is left as it is.
    let parts = members(&s, &rooms[0]);
    let mut s = led_board();
    s.run("pcb.component_class.set", json!({"name": "U_Sheet", "components": parts})).unwrap();
    let r = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
    assert!(r["rooms_made"].as_array().unwrap().contains(&json!("U_Sheet")) && !r["classes_set"].as_array().unwrap().contains(&json!("U_Sheet")), "{r}");
    assert!(members(&s, &rooms[0]).is_empty() && violations(&mut s, "room").is_empty());
}

/// Local test designs (skipped when absent; counts only): the classes Altium made for sheet rooms
/// come in, every room scoped to a class finds it, and Arrange By Sheet names its classes as
/// Altium named them.
#[test]
fn corpus_rooms_find_their_classes() {
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_rooms_find_their_classes", "COPPERCRAFT_CORPUS");
        return;
    }
    let (mut boards, mut classes, mut members, mut on_board, mut rooms, mut found, mut sheets, mut same_name, mut same_parts, mut refused) = (0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    for prj in files {
        let mut s = coppercraft_engine::session();
        if s.run("project.import_altium", json!({"path": prj})).is_err() {
            continue;
        }
        for bi in 0..s.project.boards.len() {
            let b = (*s.project.boards[bi]).clone();
            boards += 1;
            classes += b.component_classes.len();
            for m in b.component_classes.iter().flat_map(|c| &c.components) {
                members += 1;
                on_board += usize::from(b.components.iter().any(|c| c.designator.eq_ignore_ascii_case(m)));
            }
            for (name, _) in coppercraft_model::rooms::rooms(&b) {
                let scope = b.rules.iter().find(|r| r.name() == name).map(|r| r.scope1().to_string()).unwrap_or_default();
                if let Some(class) = scope.strip_prefix("InComponentClass('").and_then(|c| c.strip_suffix("')")) {
                    rooms += 1;
                    found += usize::from(b.component_classes.iter().any(|c| c.name.eq_ignore_ascii_case(class)));
                }
            }
            let Ok(r) = s.run("pcb.arrange.by_sheet", json!({"board": bi})) else {
                refused += 1;
                continue;
            };
            sheets += r["sheets"].as_u64().unwrap_or(0) as usize;
            let set: Vec<&str> = r["classes_set"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let had = |n: &str| b.component_classes.iter().any(|c| c.name.eq_ignore_ascii_case(n));
            let changed = set.iter().filter(|n| had(n)).count();
            let new = set.len() - changed;
            same_name += r["sheets"].as_u64().unwrap_or(0) as usize - new;
            same_parts += r["sheets"].as_u64().unwrap_or(0) as usize - set.len();
        }
    }
    eprintln!("corpus: {boards} boards, {classes} component classes, {on_board}/{members} members name a part on the board, {found}/{rooms} class-scoped rooms find their class; arrange by sheet: {sheets} sheets, {same_name} already had a class of the room's name, {same_parts} with the same parts, {refused} boards refused");
    assert_eq!(on_board, members, "component class members that are not designators on the board");
    assert_eq!(found, rooms, "rooms scoped to a component class the import did not bring");
    assert_eq!(same_parts, same_name, "Arrange By Sheet changed a class that was already there");
}

/// Arrange By Sheet keeps its own classes up to date, and leaves one made by hand alone.
#[test]
fn arrange_by_sheet_refuses_to_take_over_a_class_made_by_hand() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/rp2040-hierarchy/design.json")).unwrap();
    let mut fresh = coppercraft_engine::session();
    fresh.run_script(&script).unwrap();
    let mut s = coppercraft_engine::session_with(fresh.project.clone());
    let r = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
    let rooms: Vec<String> = r["rooms_made"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert!(rooms.len() >= 2, "{r}");
    let (first, second) = (members(&s, &rooms[0]), members(&s, &rooms[1]));
    // Its own class (a room is scoped to it) is put right again.
    s.run("pcb.component_class.set", json!({"name": rooms[0], "remove": [first[0]]})).unwrap();
    let again = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
    assert_eq!(again["classes_set"], json!([rooms[0]]));
    assert_eq!(members(&s, &rooms[0]), first);

    // A class of a sheet's name made by hand, holding other parts: refused, nothing changed.
    let mut s = coppercraft_engine::session_with(fresh.project.clone());
    s.run("pcb.component_class.set", json!({"name": rooms[0], "components": [second[0]]})).unwrap();
    let before = s.project.clone();
    let e = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap_err().to_string();
    assert!(e.contains(&format!("component class {} holds other parts than sheet {} does", rooms[0], rooms[0])) && e.contains("pcb.component_class.delete"), "{e}");
    assert!(s.project == before, "a refused command changed the project");

    // A class called after the second sheet that holds exactly the first sheet's parts: both
    // rooms would be scoped to it.
    let mut s = coppercraft_engine::session_with(fresh.project.clone());
    s.run("pcb.component_class.set", json!({"name": rooms[1], "components": first})).unwrap();
    let before = s.project.clone();
    let e = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap_err().to_string();
    assert!(e.contains(&format!("two sheets would share the room and component class {}", rooms[1])) && e.contains("\"rename\""), "{e}");
    assert!(s.project == before, "a refused command changed the project");
}

#[test]
fn a_component_class_rename_moves_rule_scopes_and_undo_puts_them_back() {
    let mut s = led_board();
    let d = s.project.boards[0].components[0].designator.clone();
    s.run("pcb.component_class.set", json!({"name": "Grp", "components": [d]})).unwrap();
    s.run("rules.set", json!({"name": "GrpGap", "kind": "Clearance", "scope1": "InComponentClass('Grp')", "scope2": "All", "values": {"GAP": "0.2mm"}})).unwrap();
    s.run("pcb.component_class.set", json!({"name": "Grp", "rename": "Supply"})).unwrap();
    let scope = |s: &Session| s.project.boards[0].rules.iter().find(|r| r.name() == "GrpGap").unwrap().scope1().to_string();
    assert_eq!(scope(&s), "InComponentClass('Supply')");
    s.undo();
    assert!(s.project.boards[0].component_classes.iter().any(|c| c.name == "Grp"));
    assert_eq!(scope(&s), "InComponentClass('Grp')");
}
