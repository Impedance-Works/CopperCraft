//! Bad input to the board placing commands is refused with what to do next and changes nothing.

use coppercraft_engine::Session;
use serde_json::{Value, json};

fn board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "40mm"]})).unwrap();
    s
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    s.run(id, p).unwrap_err().to_string()
}

#[test]
fn tracks_and_vias_refuse_bad_sizes_and_points_and_leave_nothing() {
    let mut s = board();
    let before = s.project.clone();
    for (id, p, why) in [
        ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "1mm"], ["5mm", "1mm"]], "width": 0}), "width above zero"),
        ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "1mm"], ["1mm", "1mm"]], "width": "0.2mm"}), "two different"),
        ("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": 0, "hole": -1}), "diameter above zero"),
        ("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": 0}), "hole above zero"),
        ("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.6mm"}), "smaller than"),
    ] {
        let e = refused(&mut s, id, p.clone());
        assert!(e.contains(why), "{id} {p}: {e}");
        assert_eq!(s.project, before, "{id} {p} changed the project");
    }
    let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "1mm"], ["1mm", "1mm"], ["5mm", "1mm"]], "width": "0.2mm"})).unwrap();
    assert_eq!((r["ids"].as_array().unwrap().len(), s.project.boards[0].items.len()), (1, 1));
}

#[test]
fn pads_text_and_frames_refuse_zero_negative_and_bad_values() {
    let mut s = board();
    let before = s.project.clone();
    for (id, p, why) in [
        ("pcb.place.pad", json!({"at": [0, 0], "size": ["1mm", "1mm"], "hole": "-0.5mm"}), "negative"),
        ("pcb.place.pad", json!({"at": [0, 0], "size": ["1mm", "1mm"], "hole": "0.5mm", "layer": "nowhere"}), "not a layer"),
        ("pcb.place.footprint", json!({"part": "RES-0603", "at": [0, 0], "designator": "  "}), "designator"),
        ("pcb.place.text", json!({"at": [0, 0], "text": "A", "stroke": 0}), "stroke"),
        ("pcb.place.text", json!({"at": [0, 0], "text": "A", "stroke": "-0.1mm"}), "stroke"),
        ("pcb.place.text_frame", json!({"a": [0, 0], "b": ["10mm", "5mm"], "text": "Hi", "margin": "-1mm"}), "margin"),
    ] {
        let e = refused(&mut s, id, p.clone());
        assert!(e.contains(why), "{id} {p}: {e}");
        assert_eq!(s.project, before, "{id} {p} changed the project");
    }
    // A zero hole is still a valid through-hole pad (the app uses it).
    s.run("pcb.place.pad", json!({"at": [0, 0], "size": ["1mm", "1mm"], "hole": 0})).unwrap();
    assert_eq!(s.project.boards[0].items.len(), 1);
}

#[test]
fn repeated_corners_close_a_polygon_and_crossing_or_unnamed_rooms_are_refused() {
    let mut s = board();
    let square = json!([["2mm", "2mm"], ["12mm", "2mm"], ["12mm", "8mm"], ["2mm", "8mm"], ["2mm", "2mm"]]);
    s.run("pcb.place.keepout", json!({"board": 0, "points": square})).unwrap();
    assert_eq!(s.project.boards[0].items.len(), 1);
    let r = s.run("pcb.place.room", json!({"board": 0, "name": "Power", "points": square})).unwrap();
    assert_eq!(r["name"], "Power");
    let rooms = coppercraft_model::rooms::rooms(&s.project.boards[0]);
    assert_eq!(rooms.iter().find(|(n, _)| n.as_str() == "Power").unwrap().1.len(), 4);
    let before = s.project.clone();
    for (p, why) in [
        (json!({"board": 0, "name": "Cross", "points": [[0, 0], ["10mm", 0], [0, "10mm"], ["14mm", "10mm"]]}), "sides cross"),
        (json!({"board": 0, "name": "  ", "a": [0, 0], "b": ["5mm", "5mm"]}), "name"),
    ] {
        let e = refused(&mut s, "pcb.place.room", p.clone());
        assert!(e.contains(why), "{p}: {e}");
        assert_eq!(s.project, before, "{p} changed the project");
    }
}

#[test]
fn pad_arrays_refuse_zero_spacing_and_overflow_without_placing_any() {
    let mut s = board();
    let before = s.project.clone();
    for (p, why) in [
        (json!({"at": [0, 0], "count": 2, "pitch": [0, 0]}), "non-zero `pitch`"),
        (json!({"at": [0, 0], "count": 2, "pitch": ["1mm", 0], "rows": 2, "row_pitch": [0, 0]}), "non-zero `row_pitch`"),
        (json!({"at": [0, 0], "count": 2, "radius": "5mm", "step": 0}), "non-zero `step`"),
        (json!({"at": [0, 0], "count": 2, "pitch": ["1mm", 0], "first": 18446744073709551615_u64}), "too large"),
    ] {
        let e = refused(&mut s, "pcb.place.pad_array", p.clone());
        assert!(e.contains(why), "{p}: {e}");
        assert_eq!(s.project, before, "{p} changed the project");
    }
    s.run("pcb.place.pad", json!({"at": [0, 0], "name": "TP18446744073709551615"})).unwrap();
    let r = s.run("pcb.place.pad_array", json!({"at": [0, 0], "count": 1, "prefix": "TP"})).unwrap();
    assert_eq!(r["names"], json!(["TP18446744073709551615"]));
}

#[test]
fn embedded_board_refuses_rows_or_cols_outside_one_to_fifty() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
    s.run("pcb.board.add", json!({"name": "Panel"})).unwrap();
    let before = s.project.clone();
    for p in [
        json!({"board": 1, "child": "Main", "rows": 0}),
        json!({"board": 1, "child": "Main", "cols": 51}),
    ] {
        let e = refused(&mut s, "pcb.place.embedded_board", p.clone());
        assert!(e.contains("1 to 50"), "{p}: {e}");
        assert_eq!(s.project, before, "{p} changed the project");
    }
    assert_eq!(s.run("pcb.place.embedded_board", json!({"board": 1, "child": "Main", "rows": 2, "cols": 3})).unwrap()["copies"].as_u64(), Some(6));
    // A child with no outline and no spacing says what to do instead of failing to measure it.
    s.run("pcb.board.add", json!({"name": "Bare"})).unwrap();
    let before = s.project.clone();
    let e = refused(&mut s, "pcb.place.embedded_board", json!({"board": 1, "child": "Bare"}));
    assert!(e.contains("no outline"), "{e}");
    assert_eq!(s.project, before);
    s.run("pcb.place.embedded_board", json!({"board": 1, "child": "Bare", "spacing": ["50mm", "50mm"]})).unwrap();
}

#[test]
fn arcs_and_regions_refuse_planes_and_nets_on_other_layers() {
    let mut s = board();
    s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, "Signal 2", "Bottom Layer"]})).unwrap();
    let before = s.project.clone();
    let tri = json!([["1mm", "1mm"], ["5mm", "1mm"], ["5mm", "5mm"]]);
    for (id, p, why) in [
        ("pcb.place.arc", json!({"board": 0, "layer": 1, "centre": [0, 0], "radius": "2mm", "width": "0.2mm"}), "internal plane"),
        ("pcb.place.arc.arc_edge", json!({"board": 0, "layer": "GND", "start": ["1mm", "1mm"], "end": ["3mm", "3mm"]}), "internal plane"),
        ("pcb.place.arc", json!({"board": 0, "layer": "top_silk", "centre": [0, 0], "radius": "2mm", "width": "0.2mm", "net": "GND"}), "only copper carries a net"),
        ("pcb.place.arc.arc_edge", json!({"board": 0, "layer": "top_silk", "start": ["1mm", "1mm"], "end": ["3mm", "3mm"], "net": "GND"}), "only copper carries a net"),
        ("pcb.place.region", json!({"board": 0, "kind": "keepout", "points": tri, "net": "GND"}), "only copper carries a net"),
    ] {
        let e = refused(&mut s, id, p.clone());
        assert!(e.contains(why), "{id} {p}: {e}");
        assert_eq!(s.project, before, "{id} {p} changed the project");
    }
}
