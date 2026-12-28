//! A "Designed in CopperCraft" logo part: on the board, off the BOM and pick and place, and quiet in checks.

use coppercraft_engine::Session;
use coppercraft_model::sch::PartType;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

#[test]
fn a_logo_part_is_on_the_board_but_not_ordered_or_flagged() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "CopperCraft-Logo-M", "at": ["1000mil", "1000mil"], "designator": "LOGO1"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "20mm"]}));
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(up["added"].as_array().unwrap().iter().any(|d| d.as_str() == Some("LOGO1")), "{up}");
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "LOGO1", "at": ["20mm", "10mm"]}));

    let part = s.project.boards[0].components.iter().find(|c| c.designator == "LOGO1").unwrap_or_else(|| panic!("LOGO1 is not on the board"));
    assert_eq!(part.kind(), Some(PartType::StandardNoBom));
    assert!(part.footprint.items.iter().any(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Region { layer: coppercraft_model::pcb::Layer::TopOverlay, .. })));

    let bom = run(&mut s, "reports.bill_of_materials", json!({"board": 0, "columns": ["Designator"], "group": false}));
    assert!(!bom["rows"].to_string().contains("LOGO1"), "{bom}");
    let pnp = run(&mut s, "reports.pick_place", json!({"board": 0}));
    assert!(!pnp["rows"].to_string().contains("LOGO1"), "{pnp}");

    let drc = run(&mut s, "pcb.drc", json!({"board": 0}));
    assert!(!drc.to_string().contains("LOGO1"), "{drc}");
    let erc = run(&mut s, "sch.erc", json!({}));
    assert!(!erc.to_string().contains("LOGO1"), "{erc}");
}
