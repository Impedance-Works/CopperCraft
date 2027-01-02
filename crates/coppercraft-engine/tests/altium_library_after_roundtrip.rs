//! A design written to Altium files and imported again brings the placed parts into the project's
//! own library, so Update PCB finds all of them.

use coppercraft_engine::Session;
use coppercraft_model::pcb::{Footprint, Kind};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn pads(f: &Footprint) -> Vec<String> {
    let mut v: Vec<String> = f.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.name.clone()) } else { None }).collect();
    v.sort();
    v
}

#[test]
fn an_altium_round_trip_fills_the_project_library_from_the_placed_parts() {
    let root = std::env::temp_dir().join(format!("cc-altium-lib-roundtrip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.new", json!({"name": "RoundTrip"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]}));
    run(&mut s, "project.save", json!({"path": root.join("made/made.ccprj")}));
    let attiny = coppercraft_engine::commands::all().into_iter().find(|c| c.id == "library.create_part").map(|c| (c.example)()).unwrap();
    run(&mut s, "library.create_part", attiny);
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "ATTINY85-20SU", "at": ["2000mil", "2000mil"], "designator": "U1", "value": "ATTINY85"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["3000mil", "2000mil"], "designator": "R1", "value": "10k"}));
    run(&mut s, "pcb.update_from_schematic", json!({"board": 0}));
    let placed: BTreeSet<String> = s.project.sch_components().map(|(_, c)| c.lib_ref.clone()).collect();
    let before: BTreeMap<String, (usize, Vec<String>, String)> = placed.iter().map(|id| {
        let p = s.library.get(id).unwrap();
        (id.clone(), (p.symbol.pins.len(), pads(&p.footprint), p.footprint.name.clone()))
    }).collect();
    let r = run(&mut s, "export.altium", json!({"dir": root.join("altium")}));
    let prj = r["files"].as_array().unwrap().iter().filter_map(Value::as_str).find(|f| f.ends_with(".PrjPcb")).unwrap().to_string();

    let mut back = coppercraft_engine::session();
    let imported = run(&mut back, "project.import_altium", json!({"path": root.join("altium").join(&prj)}));
    assert!(!imported["warnings"].to_string().contains("not in the library"), "{imported}");
    for id in &placed {
        let part = back.library.get(id).unwrap_or_else(|| panic!("part {id} is not in the library"));
        let (pins, names, footprint) = &before[id];
        assert_eq!((part.symbol.pins.len(), &pads(&part.footprint), &part.footprint.name), (*pins, names, footprint), "{id}");
    }
    // A built-in part the library already had is left as it was.
    let builtin = coppercraft_parts::starter().iter().find(|p| p.id == "RES-0603").unwrap();
    assert_eq!(back.library.get("RES-0603"), Some(builtin));

    // Saving writes them all into <project>.cclib.
    run(&mut back, "project.save", json!({"path": root.join("back/back.ccprj")}));
    let saved = coppercraft_parts::cclib::load(&root.join("back/back.cclib")).unwrap();
    for id in &placed {
        assert!(saved.iter().any(|p| p.id == *id), "{id} is not in the project library file");
    }

    // A fresh board gets every part from the library and reports nothing missing.
    let designators: BTreeSet<String> = back.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
    back.project.boards[0].components.clear();
    let up = run(&mut back, "pcb.update_from_schematic", json!({"board": 0}));
    assert_eq!(up["no_footprint"], json!([]), "{up}");
    assert!(up.get("needs_footprint").is_none(), "{up}");
    assert!(!up["warnings"].to_string().contains("not in the library"), "{up}");
    let added: BTreeSet<String> = up["added"].as_array().unwrap().iter().filter_map(Value::as_str).map(String::from).collect();
    assert_eq!(added, designators, "{up}");
    let _ = std::fs::remove_dir_all(&root);
}
