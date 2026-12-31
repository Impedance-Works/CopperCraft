//! design.check never says ready while the Gerber export would refuse an out-of-date pour.

use crate::stale_export::session;
use coppercraft_engine::Session;
use coppercraft_model::geom::mm;
use coppercraft_model::pcb::Kind;
use coppercraft_model::rules::RuleKind;
use serde_json::{Value, json};

/// What design.check lists under `pours_current`, after comparing it with what export.gerbers does.
fn agree(s: &mut Session, board: usize) -> Vec<Value> {
    let dir = std::env::temp_dir().join(format!("cc-check-stale-{}-{board}", std::process::id()));
    let export = s.run("export.gerbers", json!({"board": board, "dir": dir, "preview": true}));
    let report = s.run("design.check", json!({"board": board})).unwrap();
    let check = report["checks"].as_array().unwrap().iter().find(|c| c["name"] == "pours_current").unwrap();
    assert_eq!(check["ok"], export.is_ok(), "{check} {export:?}");
    let listed = check["details"].as_array().unwrap().clone();
    if let Err(e) = export {
        assert_eq!(report["ready"], false, "{report}");
        assert_eq!(listed, [e.to_string()]);
        assert!(check["fix"].as_str().unwrap().contains("pcb.pour.repour"), "{check}");
    }
    listed
}

#[test]
fn check_and_gerber_export_agree_on_stale_pours() {
    for rule_on in [true, false] {
        let mut s = session();
        for r in &mut s.project.boards[0].rules {
            if r.kind() == RuleKind::ModifiedPolygon {
                r.set_enabled(rule_on);
            }
        }
        assert!(agree(&mut s, 0).is_empty());

        // Fan Out repours the plane it drops vias through. Moving the vias then leaves its clearances
        // in the wrong places; the part alone is on the top layer and would not touch a bottom plane.
        s.run("pcb.fanout", json!({"net": "SIG"})).unwrap();
        assert!(agree(&mut s, 0).is_empty());
        for it in &mut s.project.boards[0].items {
            if let Kind::Via(v) = &mut it.kind {
                v.at.x -= mm(5.0);
            }
        }
        assert!(agree(&mut s, 0)[0].as_str().unwrap().contains("GND plane"));

        // A panel embedding that board is refused for the same pour.
        let panel = s.run("pcb.board.add", json!({"name": "Panel"})).unwrap()["board"].as_u64().unwrap() as usize;
        s.run("pcb.outline.rect", json!({"board": panel, "a": ["0mm", "0mm"], "b": ["80mm", "60mm"]})).unwrap();
        s.run("pcb.place.embedded_board", json!({"board": panel, "child": "T", "at": ["5mm", "5mm"]})).unwrap();
        assert!(agree(&mut s, panel)[0].as_str().unwrap().contains("GND plane"));

        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert!(agree(&mut s, 0).is_empty());
        assert!(agree(&mut s, panel).is_empty());
    }
}
