//! Bad input to board editing commands is refused with the fix and changes nothing.

use coppercraft_engine::{Sel, Session};
use coppercraft_model::pcb;
use serde_json::json;

fn board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s
}

#[test]
fn track_and_via_placement_refuse_zero_or_negative_sizes() {
    let mut s = board();
    for width in ["0mm", "-0.2mm"] {
        let e = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["1mm", 0]], "width": width})).unwrap_err().to_string();
        assert!(e.contains("width"), "{width}: {e}");
        assert!(s.project.boards[0].items.is_empty());
    }
    for (diameter, hole) in [("0mm", "0mm"), ("-0.6mm", "0.3mm"), ("0.6mm", "0mm"), ("0.6mm", "-0.3mm"), ("0.6mm", "0.6mm")] {
        let e = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": diameter, "hole": hole})).unwrap_err().to_string();
        assert!(e.contains("diameter") || e.contains("hole"), "{diameter}/{hole}: {e}");
        assert!(s.project.boards[0].items.is_empty());
    }
    assert!(s.run("pcb.place.via", json!({"board": 0, "at": ["1mm", 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].is_number());
}

#[test]
fn pad_hole_negative_is_refused_and_zero_is_a_surface_pad() {
    let mut s = board();
    let e = s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "hole": "-0.2mm"})).unwrap_err().to_string();
    assert!(e.contains("hole") && e.contains("above zero"), "{e}");
    assert!(s.project.boards[0].items.is_empty());
    let id = s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "hole": 0})).unwrap()["id"].as_u64().unwrap();
    let pad = s.project.boards[0].items.iter().find(|i| i.id.0 == id).and_then(|i| match &i.kind {
        pcb::Kind::Pad(p) => Some(p),
        _ => None,
    }).unwrap();
    assert!(pad.hole.is_none() && pad.layer == pcb::Layer::Copper(0));
}

#[test]
fn outline_vertex_needs_a_corner_to_edit() {
    let mut s = board();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["10mm", "5mm"]})).unwrap();
    let before = s.project.clone();
    for p in [json!({"board": 0, "to": ["20mm", "20mm"]}), json!({"board": 0, "delete": true}), json!({"board": 0, "split": true, "to": ["5mm", "0mm"]})] {
        let e = s.run("pcb.outline.vertex", p).unwrap_err().to_string();
        assert!(e.contains("index") && e.contains("at"), "{e}");
        assert_eq!(s.project, before);
    }
    assert_eq!(s.run("pcb.outline.vertex", json!({"board": 0})).unwrap()["corners"].as_array().unwrap().len(), 4);
}

#[test]
fn net_is_only_set_on_copper_items() {
    let mut s = board();
    let text = s.run("pcb.place.text", json!({"board": 0, "at": [0, 0], "text": "X"})).unwrap()["id"].as_u64().unwrap();
    let dim = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["10mm", 0], "direction": "horizontal"})).unwrap()["id"].as_u64().unwrap();
    let before = s.project.clone();
    for id in [text, dim] {
        let items = json!([{"in": "board", "board": 0, "id": id}]);
        for cmd in ["pcb.items.set", "pcb.set_net"] {
            let e = s.run(cmd, json!({"items": items, "net": "GND"})).unwrap_err().to_string();
            assert!(e.contains("has no net"), "{cmd} {id}: {e}");
            assert_eq!(s.project, before);
        }
    }
}

#[test]
fn component_lists_and_gaps_refuse_bad_values() {
    let mut s = board();
    s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
    for cmd in ["pcb.lock", "pcb.unlock"] {
        let e = s.run(cmd, json!({"board": 0, "designators": []})).unwrap_err().to_string();
        assert!(e.contains("no parts") || e.contains("designators"), "{cmd}: {e}");
    }
    let e = s.run("pcb.arrange.within_rectangle", json!({"board": 0, "designators": [], "x": 0, "y": 0, "width": "10mm", "height": "10mm"})).unwrap_err().to_string();
    assert!(e.contains("no parts") || e.contains("designators"), "{e}");
    for (cmd, p) in [
        ("pcb.arrange.within_rectangle", json!({"board": 0, "designators": ["R1"], "x": 0, "y": 0, "width": "10mm", "height": "10mm", "gap": "-1mm"})),
        ("pcb.arrange.by_sheet", json!({"board": 0, "gap": "-1mm"})),
        ("edit.align.position_component_text", json!({"board": 0, "designator": "top", "gap": "-1mm"})),
    ] {
        let e = s.run(cmd, p).unwrap_err().to_string();
        assert!(e.contains("gap"), "{cmd}: {e}");
    }
    let e = s.run("edit.align.position_component_text", json!({"board": 0, "designator": "top", "designators": []})).unwrap_err().to_string();
    assert!(e.contains("no parts") || e.contains("designators"), "{e}");
    let e = s.run("pcb.arrange.within_rectangle", json!({"board": 0, "designators": ["R1"], "x": 0, "y": 0, "width": 0, "height": "10mm"})).unwrap_err().to_string();
    assert!(e.contains("width"), "{e}");
}

#[test]
fn track_edits_refuse_bad_gap_tolerance_and_corner() {
    let mut s = board();
    let track = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["10mm", 0]], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();
    let before = s.project.clone();
    for p in [
        json!({"board": 0, "a": ["5mm", "-1mm"], "b": ["5mm", "1mm"], "gap": "-1mm"}),
        json!({"board": 0, "a": ["5mm", "-1mm"], "b": ["5mm", "1mm"], "gap": "20mm"}),
    ] {
        let e = s.run("edit.slice_tracks", p).unwrap_err().to_string();
        assert!(e.contains("gap"), "{e}");
        assert_eq!(s.project, before);
    }
    let e = s.run("edit.move.drag_track_end", json!({"board": 0, "at": ["0mm", "0mm"], "to": ["1mm", "1mm"], "tolerance": "-1mm"})).unwrap_err().to_string();
    assert!(e.contains("tolerance"), "{e}");
    assert_eq!(s.project, before);
    for to in [json!([0, 0]), json!(["10mm", 0])] {
        let e = s.run("edit.move.break_track", json!({"board": 0, "item": track, "at": ["4mm", 0], "to": to})).unwrap_err().to_string();
        assert!(e.contains("end"), "{to}: {e}");
        assert_eq!(s.project, before);
    }
    assert_eq!(s.run("edit.slice_tracks", json!({"board": 0, "a": ["5mm", "-1mm"], "b": ["5mm", "1mm"], "gap": "1mm"})).unwrap()["cut"], 1);
}

#[test]
fn via_style_and_outline_refuse_bad_sizes() {
    let mut s = board();
    let via = s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].as_u64().unwrap();
    let before = s.project.clone();
    for p in [
        json!({"board": 0, "items": [via], "diameter": "0mm"}),
        json!({"board": 0, "items": [via], "diameter": "-0.6mm"}),
        json!({"board": 0, "items": [via], "hole": "0mm"}),
        json!({"board": 0, "items": [via], "hole": "-0.3mm"}),
    ] {
        let e = s.run("pcb.tools.convert_via_style", p).unwrap_err().to_string();
        assert!(e.contains("more than 0"), "{e}");
        assert_eq!(s.project, before);
    }
    for p in [
        json!({"board": 0, "items": [via], "width": "0mm"}),
        json!({"board": 0, "items": [via], "width": "-0.2mm"}),
        json!({"board": 0, "items": [via], "gap": "-1mm"}),
    ] {
        let e = s.run("pcb.tools.outline_selected_objects", p).unwrap_err().to_string();
        assert!(e.contains("width") || e.contains("gap"), "{e}");
        assert_eq!(s.project, before);
    }
}

#[test]
fn convert_commands_refuse_bad_error_and_duplicate_names() {
    let mut s = board();
    let arc = s.run("pcb.place.arc", json!({"board": 0, "layer": 0, "centre": [0, 0], "radius": "1mm", "start": 0, "end": 90})).unwrap()["id"].as_u64().unwrap();
    let before = s.project.clone();
    for max_error in ["0mm", "-0.1mm"] {
        let e = s.run("pcb.tools.convert.convert_selected_arcs_to_tracks", json!({"board": 0, "items": [arc], "max_error": max_error})).unwrap_err().to_string();
        assert!(e.contains("max_error"), "{e}");
        assert_eq!(s.project, before);
    }
    s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
    let count = s.project.boards[0].components[0].footprint.items.len();
    let before = s.project.clone();
    let r = s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({"board": 0, "designators": ["R1", "R1"]})).unwrap();
    assert_eq!(r["exploded"]["R1"].as_array().unwrap().len(), count);
    assert_eq!(s.project.boards[0].components.len(), 0);
    assert_eq!(s.project.boards[0].items.len() - before.boards[0].items.len(), count);
    let mut s = board();
    let track = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["1mm", 0]], "width": "0.2mm"})).unwrap()["ids"][0].as_u64().unwrap();
    let e = s.run("pcb.tools.convert.create_union_from_selected_objects", json!({"board": 0, "items": [track, track]})).unwrap_err().to_string();
    assert!(e.contains("two or more"), "{e}");
    assert!(s.project.boards[0].unions.is_empty());
}

#[test]
fn footprint_designator_must_not_be_empty() {
    let mut s = board();
    let before = s.project.clone();
    let e = s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [0, 0], "designator": "  "})).unwrap_err().to_string();
    assert!(e.contains("designator"), "{e}");
    assert_eq!(s.project, before);
}

#[test]
fn pcb_drag_refuses_schematic_items() {
    let mut s = board();
    s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
    let id = s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], ["10mm", 0]]})).unwrap()["id"].as_u64().unwrap();
    let before = s.project.clone();
    let e = s.run("pcb.drag", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": "1mm", "dy": 0})).unwrap_err().to_string();
    assert!(e.contains("board"), "{e}");
    assert_eq!(s.project, before);
}

#[test]
fn re_route_keeps_selection_when_it_fails() {
    let mut s = board();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
    for (d, x) in [("R1", "10mm"), ("R2", "30mm")] {
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [x, "15mm"], "designator": d})).unwrap();
    }
    s.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": ["N"], "pads": {"R1.2": "N", "R2.1": "N"}})).unwrap();
    s.run("pcb.route", json!({"from": "R1.2", "to": "R2.1", "width": "0.3mm"})).unwrap();
    let track = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Track { .. })).unwrap().id.0;
    let chosen = vec![Sel::Board { board: 0, id: track }];
    s.selection = chosen.clone();
    let before = s.project.clone();
    let e = s.run("pcb.route.re_route", json!({"board": 0, "item": track, "through": ["nowhere"]})).unwrap_err().to_string();
    assert!(e.contains("through"), "{e}");
    assert_eq!(s.selection, chosen);
    assert_eq!(s.project, before);
}
