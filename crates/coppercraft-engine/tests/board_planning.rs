//! Board Planning Mode: split lines cut the board shape into regions, regions take names, the
//! shape moves with its splits, every edit undoes, and bad lines are refused with the fix.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb;
use serde_json::json;

fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("project.new", json!({"name": "Plan"})).unwrap();
    s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
    s
}

fn refused(s: &mut Session, id: &str, v: serde_json::Value, has: &str) {
    let e = s.run(id, v).unwrap_err().to_string();
    assert!(e.contains(has), "{id}: {e}");
}

#[test]
fn split_name_move_and_undo() {
    let mut s = session();
    refused(&mut s, "pcb.board.split_line.add", json!({"a": ["20mm", "-5mm"], "b": ["20mm", "35mm"]}), "no shape");
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
    assert_eq!(s.run("pcb.board.regions", json!({})).unwrap()["regions"].as_array().unwrap().len(), 1);

    // A line drawn past both edges is trimmed to the edge and makes two regions.
    let r = s.run("pcb.board.split_line.add", json!({"a": ["20mm", "-5mm"], "b": ["20mm", "35mm"]})).unwrap();
    assert_eq!(r["regions"], 2);
    assert_eq!(r["a"], json!([mm(20.0), 0]));
    assert_eq!(r["b"], json!([mm(20.0), mm(30.0)]));
    let first = r["id"].as_u64().unwrap();
    s.run("pcb.board.split_line.add", json!({"a": ["40mm", "-5mm"], "b": ["40mm", "35mm"]})).unwrap();

    // Refusals change nothing.
    refused(&mut s, "pcb.board.split_line.add", json!({"a": ["10mm", "-5mm"], "b": ["10mm", "10mm"]}), "start and end it outside");
    refused(&mut s, "pcb.board.split_line.add", json!({"a": ["-5mm", 0], "b": ["65mm", 0]}), "does not cross");
    refused(&mut s, "pcb.board.split_line.add", json!({"a": ["20mm", "-5mm"], "b": ["20mm", "35mm"]}), "splits no region");
    refused(&mut s, "pcb.board.region.set", json!({"at": ["70mm", "10mm"], "name": "X"}), "not inside the board");
    refused(&mut s, "pcb.board.region.set", json!({"at": ["30mm", "10mm"], "layer_stack": "Flex 2L"}), "Board Layer Stack");

    // Name the middle one; renaming replaces the name rather than adding a second.
    s.run("pcb.board.region.set", json!({"at": ["30mm", "10mm"], "name": "Flx"})).unwrap();
    let named = s.run("pcb.board.region.set", json!({"at": ["25mm", "20mm"], "name": "Flex"})).unwrap();
    assert_eq!(named["name"], "Flex");
    assert_eq!(named["area_mm2"], 600.0);
    assert_eq!(named["layer_stack"], "Board Layer Stack");
    let regs = s.run("pcb.board.regions", json!({})).unwrap();
    let names: Vec<&str> = regs["regions"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 3);
    assert_eq!(names.iter().filter(|n| **n == "Flex").count(), 1, "{names:?}");
    assert_eq!(s.project.boards[0].options.as_ref().unwrap().regions.len(), 1);

    // Moving the shape takes the split lines and names with it.
    s.run("pcb.design.board_shape.move_board_shape", json!({"by": ["5mm", "-2mm"]})).unwrap();
    let regs = s.run("pcb.board.regions", json!({})).unwrap();
    let sl = &regs["split_lines"][0];
    assert_eq!(sl["a"], json!([mm(25.0), mm(-2.0)]));
    assert!(regs["regions"].as_array().unwrap().iter().any(|r| r["name"] == "Flex" && r["area_mm2"] == 600.0));
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.run("pcb.board.regions", json!({})).unwrap()["split_lines"][0]["a"], json!([mm(20.0), 0]));

    // Remove by id and by a point near the line; undo brings it back.
    s.run("pcb.board.split_line.remove", json!({"id": first})).unwrap();
    assert_eq!(s.run("pcb.board.regions", json!({})).unwrap()["regions"].as_array().unwrap().len(), 2);
    let r = s.run("pcb.board.split_line.remove", json!({"at": ["41mm", "15mm"]})).unwrap();
    assert_eq!(r["regions"], 1);
    refused(&mut s, "pcb.board.split_line.remove", json!({"id": 1}), "no split lines");
    s.run("edit.undo", json!({"steps": 2})).unwrap();
    assert_eq!(s.run("pcb.board.regions", json!({})).unwrap()["regions"].as_array().unwrap().len(), 3);
}

#[test]
fn moving_the_shape_moves_cutouts_drawn_as_regions() {
    let mut s = session();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
    let id = s.run("pcb.place.region", json!({"kind": "board_cutout", "points": [["10mm", "10mm"], ["20mm", "10mm"], ["20mm", "20mm"], ["10mm", "20mm"]]})).unwrap()["id"].as_u64().unwrap();
    s.run("pcb.design.board_shape.move_board_shape", json!({"by": ["5mm", "-2mm"]})).unwrap();
    let item = s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap();
    let pcb::Kind::Region { polygon, .. } = &item.kind else { panic!("not a region") };
    assert_eq!(polygon.outline[0], pt(mm(15.0), mm(8.0)));
}

#[test]
fn regions_survive_save_and_load() {
    let mut s = session();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
    s.run("pcb.board.split_line.add", json!({"a": ["20mm", "-5mm"], "b": ["20mm", "35mm"]})).unwrap();
    s.run("pcb.board.region.set", json!({"at": ["10mm", "10mm"], "name": "Rigid"})).unwrap();
    let dir = std::env::temp_dir().join(format!("coppercraft-planning-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = coppercraft_model::file::save(&s.project, &dir.join("Plan.ccprj")).unwrap();
    let back = coppercraft_model::file::open(&path).unwrap();
    assert_eq!(back.boards[0].options, s.project.boards[0].options);
    assert_eq!(coppercraft_model::planning::regions(&back.boards[0]).len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}
