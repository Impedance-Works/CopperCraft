//! A blind via is never drilled right through: IPC-2581 and the output job give its span its own
//! drill layer and file.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{Edge, Item, Kind, Layer, StackKind, StackLayer, Via};
use serde_json::json;

#[test]
fn blind_vias_keep_their_span_in_ipc2581_and_output_jobs() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let id = s.project.new_id();
    let b = &mut s.project.boards[0];
    let c = [pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(20.0)), pt(0, mm(20.0))];
    b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    b.stack.layers = [(0, "Top"), (2, "In1"), (3, "In2"), (1, "Bottom")].into_iter().map(|(i, n)| StackLayer { layer: Some(Layer::Copper(i)), name: n.into(), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }).collect();
    let via = Via { at: pt(mm(8.0), mm(3.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(2), mask: Default::default() };
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Via(via) }.into());

    let dir = std::env::temp_dir().join(format!("cc-blind-drill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    s.run("export.ipc2581", json!({"path": dir.join("t.xml")})).unwrap();
    let xml = std::fs::read_to_string(dir.join("t.xml")).unwrap();
    assert!(xml.contains("<Layer name=\"Drill_L1-L2\" layerFunction=\"DRILL\"") && xml.contains("<Span fromLayer=\"Top\" toLayer=\"In1\"/>"), "no span layer");
    assert!(xml.contains("<LayerFeature layerRef=\"Drill_L1-L2\">") && !xml.contains("<LayerFeature layerRef=\"Drill\">"));

    let r = s.run("outjob.run", json!({"dir": dir.join("job")})).unwrap().to_string();
    assert!(r.contains("-L1-L2.drl"), "{r}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn footprint_vias_follow_the_stack_and_stray_vias_refuse_export() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
    let id = s.project.new_id();
    let b = &mut s.project.boards[0];
    let c = [pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(20.0)), pt(0, mm(20.0))];
    b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let via = Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() };
    b.components[0].footprint.items.push(Item { id, origin: None, net: None, kind: Kind::Via(via) });
    let span = |s: &Session| {
        let kind = &s.project.boards[0].components[0].footprint.items.iter().find(|i| matches!(i.kind, Kind::Via(_))).unwrap().kind;
        let Kind::Via(v) = kind else { panic!("not a via") };
        (v.from, v.to)
    };
    s.run("pcb.stackup", json!({"layers": 4})).unwrap();
    assert_eq!(span(&s), (Layer::Copper(0), Layer::Copper(3)));
    s.run("pcb.stackup", json!({"layers": 2})).unwrap();
    assert_eq!(span(&s), (Layer::Copper(0), Layer::Copper(1)));

    let Kind::Via(v) = &mut s.project.boards[0].components[0].footprint.items.iter_mut().find(|i| matches!(i.kind, Kind::Via(_))).unwrap().kind else { panic!("not a via") };
    v.to = Layer::Copper(3);
    let dir = std::env::temp_dir().join(format!("cc-stray-via-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (cmd, args) in [("export.gerbers", json!({"dir": dir.join("g")})), ("export.ipc2581", json!({"path": dir.join("t.xml")})), ("outjob.run", json!({"dir": dir.join("job")})), ("export.kicad", json!({"dir": dir.join("k")}))] {
        let said = s.run(cmd, args).unwrap_err().to_string();
        assert!(said.contains("in R1's footprint) from copper layer 1 to copper layer 4"), "{cmd}: {said}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn exports_with_blind_vias_say_so_and_name_the_parts() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.stackup", json!({"layers": 4})).unwrap();
    s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
    let b = &mut s.project.boards[0];
    let c = [pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(20.0)), pt(0, mm(20.0))];
    b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let dir = std::env::temp_dir().join(format!("cc-blind-said-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let exports = [("export.gerbers", json!({"dir": dir.join("g")})), ("export.ipc2581", json!({"path": dir.join("t.xml")})), ("outjob.run", json!({"dir": dir.join("job")}))];
    for (cmd, args) in &exports {
        assert!(!s.run(cmd, args.clone()).unwrap().to_string().contains("blind or buried"), "{cmd}");
    }
    let id = s.project.new_id();
    let via = Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() };
    s.project.boards[0].components[0].footprint.items.push(Item { id, origin: None, net: None, kind: Kind::Via(via) });
    for (cmd, args) in &exports {
        let r = s.run(cmd, args.clone()).unwrap().to_string();
        assert!(r.contains("blind or buried vias: 1 (L1-L2), some in the footprints of R1."), "{cmd}: {r}");
    }
    std::fs::remove_dir_all(&dir).ok();
}
