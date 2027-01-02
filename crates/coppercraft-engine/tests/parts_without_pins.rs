//! Parts with no pins: screws, spacers, logos and fiducials save, place and reach the board.

use coppercraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn refused(s: &mut Session, id: &str, v: Value) -> String {
    s.run(id, v).unwrap_err().to_string()
}

fn project(name: &str) -> (Session, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("coppercraft-pinless-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.save", json!({"path": dir.join("t.ccprj")}));
    (s, dir)
}

#[test]
fn a_pinless_part_saves_loads_and_reaches_the_board() {
    let (mut s, dir) = project("board");
    let path = dir.join("t.cclib");
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "part.new", json!({"id": "SPACER", "prefix": "SP", "description": "6 mm spacer"}));
    run(&mut s, "part.shape.add", json!({"part": "SPACER", "shape": "rect", "a": ["-50mil", "50mil"], "b": ["50mil", "-50mil"]}));
    run(&mut s, "part.pad.add", json!({"part": "SPACER", "at": [0, 0], "size": ["2mm", "2mm"]}));
    let saved = run(&mut s, "part.save", json!({"part": "SPACER"}));
    let warning = saved["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("pads with no pin: 1"), "{saved}");
    let first = std::fs::read(&path).unwrap();
    run(&mut s, "part.save", json!({"part": "SPACER"}));
    assert_eq!(std::fs::read(&path).unwrap(), first, "saving twice gives the same bytes");

    let loaded = coppercraft_parts::cclib::load(&path).unwrap();
    let part = loaded.iter().find(|p| p.id == "SPACER").expect("SPACER is in the library");
    assert!(part.pins().next().is_none() && part.symbol.shapes.len() == 1);
    assert_eq!(part.footprint.name, "SPACER");

    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "SPACER", "at": ["1000mil", "1000mil"]}));
    let a = run(&mut s, "sch.tools.annotate", json!({}));
    assert_eq!(a["changes"][0]["to"], "SP1", "{a}");
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]}));
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(up["added"].as_array().unwrap().iter().any(|d| d == "SP1"), "{up}");
    let bom = run(&mut s, "reports.bill_of_materials", json!({"board": 0, "columns": ["Designator"], "group": false}));
    assert!(bom["rows"].to_string().contains("SP1"), "{bom}");
    let pnp = run(&mut s, "reports.pick_place", json!({"board": 0}));
    assert!(pnp["rows"].to_string().contains("SP1"), "{pnp}");
    let erc = run(&mut s, "sch.erc", json!({}));
    assert!(!erc.to_string().contains("SP1"), "{erc}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_two_messages_and_what_an_open_part_needs_to_be_saved() {
    let (mut s, dir) = project("messages");
    run(&mut s, "part.new", json!({"id": "EMPTY", "prefix": "E"}));
    assert_eq!(
        refused(&mut s, "part.save", json!({"part": "EMPTY"})),
        "EMPTY has nothing in it yet: draw a symbol, add pins or choose a footprint first"
    );
    run(&mut s, "part.shape.add", json!({"part": "EMPTY", "shape": "line", "a": ["-50mil", 0], "b": ["50mil", 0]}));
    run(&mut s, "part.save", json!({"part": "EMPTY"}));

    run(&mut s, "part.new", json!({"id": "SCREW", "prefix": "H"}));
    run(&mut s, "part.pad.array", json!({"part": "SCREW", "at": [0, 0], "count": 2, "pitch": ["2mm", 0], "size": ["1mm", "1mm"]}));
    let saved = run(&mut s, "part.save", json!({"part": "SCREW"}));
    let warning = saved["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("pads with no pin: 1, 2"), "{saved}");

    run(&mut s, "part.new", json!({"id": "BODY", "prefix": "B"}));
    run(&mut s, "part.body.add", json!({"part": "BODY", "rect": [["-1mm", "-1mm"], ["1mm", "1mm"]], "height": "2mm"}));
    s.editing.iter_mut().find(|p| p.id == "BODY").unwrap().footprint.name.clear();
    run(&mut s, "part.save", json!({"part": "BODY"}));

    let loaded = coppercraft_parts::cclib::load(&dir.join("t.cclib")).unwrap();
    for id in ["EMPTY", "SCREW", "BODY"] {
        let p = loaded.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("{id} is in the library"));
        assert!(p.pins().next().is_none(), "{id} has pins");
    }

    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "BODY", "at": ["1000mil", "1000mil"], "designator": "B1"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]}));
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(up["added"].as_array().unwrap().iter().any(|d| d == "B1"), "{up}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pinless_part_without_a_footprint_is_reported_and_can_be_given_one() {
    let (mut s, dir) = project("ignite");
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]}));
    run(&mut s, "part.new", json!({"id": "NOTE", "prefix": "N"}));
    run(&mut s, "part.shape.add", json!({"part": "NOTE", "shape": "rect", "a": ["-50mil", "50mil"], "b": ["50mil", "-50mil"]}));
    run(&mut s, "part.save", json!({"part": "NOTE"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "NOTE", "at": ["1000mil", "1000mil"], "designator": "N1"}));
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(up["no_footprint"], json!(["N1"]), "{up}");
    let erc = run(&mut s, "sch.erc", json!({}));
    assert!(erc["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "no_footprint" && v["message"].to_string().contains("N1")), "{erc}");
    let set = run(&mut s, "sch.tools.footprint_manager.set", json!({"designators": ["N1"], "footprint": "RES-0603"}));
    let warning = set["warnings"].to_string();
    assert!(warning.contains("pads with no pin") && warning.contains('1') && warning.contains('2'), "{set}");
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(up["added"].as_array().unwrap().iter().any(|d| d == "N1"), "{up}");
    let _ = std::fs::remove_dir_all(&dir);
}
