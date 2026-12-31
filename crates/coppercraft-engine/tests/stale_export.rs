//! Fab files are never written from an out-of-date pour: Fan Out repours, and exports refuse.

use coppercraft_engine::Session;
use coppercraft_model::geom::{BoardPlacement, Point, mm, pt};
use coppercraft_model::pcb::{Component, Edge, Footprint, Item, Kind, Layer, Net, NetId, Pad, PadShape};
use coppercraft_model::rules::RuleSet;
use serde_json::json;

fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

/// A 30 x 20 mm board with a GND plane poured on the bottom and U1, a two-pad SIG part, on top.
pub fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let b = &mut s.project.boards[0];
    let c = [p(0.0, 0.0), p(30.0, 0.0), p(30.0, 20.0), p(0.0, 20.0)];
    b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    b.rules = RuleSet::starter().rules;
    b.nets = vec![Net { name: "GND".into() }, Net { name: "SIG".into() }];
    let (cid, items) = (s.project.new_id(), [-1.5, 1.5].iter().enumerate().map(|(i, &x)| {
        let pad = Pad { name: (i + 1).to_string(), at: p(x, 0.0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(1.0, 1.0), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NetId(1)) };
        Item { id: s.project.new_id(), origin: None, net: Some(NetId(1)), kind: Kind::Pad(pad) }
    }).collect());
    let footprint = Footprint { name: "TWO".into(), description: String::new(), items, bodies: vec![] };
    s.project.boards[0].components.push(Component { part: Default::default(), id: cid, origin: None, designator: "U1".into(), placement: BoardPlacement { at: p(15.0, 10.0), rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
    s.run("pcb.pour.add", json!({"net": "GND", "layer": "bottom", "name": "GND plane", "points": [["1mm", "1mm"], ["29mm", "1mm"], ["29mm", "19mm"], ["1mm", "19mm"]]})).unwrap();
    s
}

#[test]
fn out_of_date_pours_are_never_exported() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cc-stale-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // Fan Out drops vias through the plane, so it repours it.
    let r = s.run("pcb.fanout", json!({"net": "SIG"})).unwrap();
    assert_eq!(r["repoured"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty());
    s.run("export.gerbers", json!({"dir": dir.join("ok")})).unwrap();

    // Moving the part leaves the plane's clearances where the vias used to need them.
    s.project.boards[0].components[0].placement.at = p(10.0, 6.0);
    for it in &mut s.project.boards[0].items {
        if let Kind::Via(v) = &mut it.kind {
            v.at = v.at + p(-5.0, -4.0);
        }
    }
    for (id, params) in [
        ("export.gerbers", json!({"dir": dir.join("stale")})),
        ("export.ipc2581", json!({"path": dir.join("stale/t.xml")})),
        ("outjob.run", json!({"dir": dir.join("stale")})),
        ("export.kicad", json!({"dir": dir.join("stale")})),
    ] {
        let err = s.run(id, params).expect_err(id).to_string();
        assert!(err.contains("GND plane") && err.contains("pcb.pour.repour"), "{id}: {err}");
        assert!(!dir.join("stale").exists(), "{id} wrote something");
    }

    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    s.run("export.gerbers", json!({"dir": dir.join("stale")})).unwrap();
    s.run("export.kicad", json!({"dir": dir.join("stale")})).unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

/// A leftover polygon with no corners (Altium boards have them) has no copper to be wrong about:
/// it is listed as empty, and neither DRC nor an export asks for a repour that cannot fill it.
#[test]
fn a_pour_with_no_outline_is_listed_as_empty_and_does_not_stop_an_export() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cc-empty-pour-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let id = s.run("pcb.pour.add", json!({"net": "GND", "layer": "top", "name": "Leftover", "points": [["1mm", "1mm"], ["5mm", "1mm"], ["5mm", "5mm"]]})).unwrap()["id"].clone();
    for it in &mut s.project.boards[0].items {
        if let Kind::Pour(p) = &mut it.kind && p.name == "Leftover" {
            (p.outline, p.fill, p.poured) = (vec![], Default::default(), 0);
        }
    }
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert!(!drc["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "unpoured_polygon" || v["kind"] == "pour_out_of_date"), "{drc}");
    let list = s.run("pcb.pour.list", json!({"board": 0})).unwrap();
    assert_eq!(list["pours"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap()["state"], "empty", "{list}");
    s.run("export.gerbers", json!({"dir": dir.join("ok")})).unwrap();
    let said = s.run("pcb.pour.repour", json!({"board": 0, "id": id})).unwrap();
    assert!(said["pours"][0]["warning"].as_str().unwrap().contains("encloses no area"), "{said}");
    std::fs::remove_dir_all(&dir).ok();
}
