//! Bad input to schematic placing commands is refused with a fix and changes nothing.

use coppercraft_engine::Session;
use serde_json::{Value, json};

fn sheet() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s
}

fn refused(s: &mut Session, id: &str, p: Value, want: &str) {
    let before = serde_json::to_value(&s.project).unwrap();
    let e = s.run(id, p).unwrap_err().to_string();
    assert!(e.contains(want), "{id}: {e}");
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before, "{id} changed the design when refused");
}

fn bezier_points(s: &Session, r: &Value) -> usize {
    let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == r["id"].as_u64().unwrap()).unwrap();
    let coppercraft_model::sch::Kind::Shape(coppercraft_model::sch::Shape::Bezier { points, .. }) = &item.kind else { panic!("not a bezier") };
    points.len()
}

#[test]
fn drawing_commands_refuse_bad_dimensions() {
    let mut s = sheet();
    for (id, p) in [
        ("sch.place.drawing_tools.line", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0]], "width": 0})),
        ("sch.place.drawing_tools.rectangle", json!({"sheet": 0, "a": [0, 0], "b": ["100mil", "100mil"], "width": "-100mil"})),
        ("sch.place.drawing_tools.rounded_rectangle", json!({"sheet": 0, "a": [0, 0], "b": ["100mil", "100mil"], "width": 0})),
        ("sch.place.drawing_tools.arc", json!({"sheet": 0, "centre": [0, 0], "radius": "100mil", "start": 0, "end": 90, "width": 0})),
        ("sch.place.drawing_tools.full_circle", json!({"sheet": 0, "centre": [0, 0], "radius": "100mil", "width": 0})),
        ("sch.place.drawing_tools.ellipse", json!({"sheet": 0, "centre": [0, 0], "radius": ["100mil", "50mil"], "width": 0})),
        ("sch.place.drawing_tools.polygon", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0], [0, "100mil"]], "width": 0})),
        ("sch.place.drawing_tools.bezier", json!({"sheet": 0, "points": [[0, 0], [0, 0], [0, 0], [0, 0]], "width": 0})),
        ("sch.place.drawing_tools.elliptical_arc", json!({"sheet": 0, "centre": [0, 0], "radius": ["100mil", "50mil"], "width": 0})),
        ("sch.place.drawing_tools.graphic", json!({"sheet": 0, "path": "missing.png", "a": [0, 0], "width": 0})),
    ] {
        refused(&mut s, id, p, "width");
    }
    refused(&mut s, "sch.place.drawing_tools.rounded_rectangle", json!({"sheet": 0, "a": [0, 0], "b": ["100mil", "100mil"], "radius": "-1mil"}), "radius");
    for id in ["sch.place.drawing_tools.text_frame", "sch.place.drawing_tools.note"] {
        refused(&mut s, id, json!({"sheet": 0, "a": [0, 0], "b": ["100mil", "100mil"], "text": "x", "size": 0}), "size");
    }
    // Huge and backwards angles still give one turn of at most four pieces.
    let half = s.run("sch.place.drawing_tools.elliptical_arc", json!({"sheet": 0, "centre": [0, 0], "radius": ["100mil", "50mil"], "start": 0, "end": 3600.0 * 2.0 + 180.0})).unwrap();
    assert_eq!(bezier_points(&s, &half), 7, "a half turn in two pieces");
    let round = s.run("sch.place.drawing_tools.elliptical_arc", json!({"sheet": 0, "centre": [0, 0], "radius": ["100mil", "50mil"], "start": 0, "end": -450})).unwrap();
    assert_eq!(bezier_points(&s, &round), 10, "three quarters counter-clockwise");
}

#[test]
fn names_and_texts_must_not_be_empty() {
    let mut s = sheet();
    refused(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": [0, 0], "text": " "}), "text");
    refused(&mut s, "sch.place.power_port", json!({"sheet": 0, "at": [0, 0], "net": ""}), "net");
    refused(&mut s, "sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": ""}), "text");
    refused(&mut s, "sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "ok", "size": 0}), "size");
    refused(&mut s, "sch.place.parameter", json!({"sheet": 0, "at": [0, 0], "name": "A\tB", "value": "1"}), "parameter name");
    refused(&mut s, "sch.place.parameter", json!({"sheet": 0, "at": [0, 0], "name": "Approved", "value": "TH", "size": 0}), "size");
    assert!(s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "ok"})).is_ok());
}

#[test]
fn sheet_and_harness_entries_refuse_bad_input() {
    let mut s = sheet();
    refused(&mut s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": [0, 0], "name": " ", "file": "X.ccsch"}), "name");
    refused(&mut s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": [0, 0], "name": "X", "file": "X.ccsch", "entries": [{"name": "", "offset": "100mil"}]}), "name");
    refused(&mut s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": [0, 0], "name": "X", "file": "X.ccsch", "entries": [{"name": "IN", "offset": "-100mil"}]}), "offset");
    refused(&mut s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": [0, 0], "name": "X", "file": "X.ccsch", "size": [0, "100mil"]}), "size");
    refused(&mut s, "sch.place.port", json!({"sheet": 0, "at": [0, 0], "name": "P", "width": 0}), "width");
    refused(&mut s, "sch.place.port", json!({"sheet": 0, "at": [0, 0], "name": "P", "height": "-100mil"}), "height");
    refused(&mut s, "sch.place.off_sheet_connector", json!({"sheet": 0, "at": [0, 0], "name": "P", "width": 0}), "width");
    let sym = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": [0, 0], "name": "X", "file": "X.ccsch"})).unwrap()["id"].clone();
    refused(&mut s, "sch.place.sheet_entry", json!({"sheet": 0, "id": sym, "name": " ", "offset": "100mil"}), "name");
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": sym, "name": "IN", "offset": "100mil"})).unwrap();
    refused(&mut s, "sch.place.sheet_entry", json!({"sheet": 0, "id": sym, "name": "in", "offset": "200mil"}), "already has an entry");
    refused(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": [0, 0], "type": " ", "entries": ["A"]}), "type");
    refused(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": [0, 0], "type": "X", "entries": ["A", ""]}), "name");
    refused(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": [0, 0], "type": "X", "entries": ["A", "a"]}), "two entries");
    refused(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": [0, 0], "type": "X", "entries": ["A"], "size": [0, "100mil"]}), "size");
    s.run("sch.harness.type", json!({"name": "DUP", "signals": ["A", "a"]})).unwrap();
    refused(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": [0, 0], "type": "DUP"}), "two entries");
    assert!(s.run("sch.place.harness_connector", json!({"sheet": 0, "at": [0, 0], "type": "X", "entries": ["A", "B"]})).is_ok());
    let connector = a_id(&s);
    refused(&mut s, "sch.place.harness_entry", json!({"sheet": 0, "id": connector, "name": "a", "offset": "400mil"}), "already has an entry");
}

fn a_id(s: &Session) -> u64 {
    s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
        coppercraft_model::sch::Kind::HarnessConnector(c) if c.type_name == "X" => Some(i.id.0),
        _ => None,
    }).unwrap()
}

#[test]
fn directives_refuse_bad_input() {
    let mut s = sheet();
    refused(&mut s, "sch.place.directives.parameter_set", json!({"sheet": 0, "at": [0, 0], "params": {"": "x"}}), "name");
    refused(&mut s, "sch.place.directives.blanket", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0], ["200mil", 0]]}), "area");
    refused(&mut s, "sch.place.directives.blanket", json!({"sheet": 0, "a": [0, 0], "b": ["1000mil", "1000mil"], "params": {"": "x"}}), "name");
    refused(&mut s, "sch.place.directives.differential_pair", json!({"sheet": 0, "at": [0, 0], "name": "USB", "polarity": "up"}), "polarity");
    s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": [0, 0], "b": ["1000mil", "1000mil"]})).unwrap();
    refused(&mut s, "sch.place.directives.differential_pair", json!({"sheet": 0, "at": [0, 0], "name": "", "polarity": "up"}), "polarity");
    assert!(s.run("sch.place.directives.differential_pair", json!({"sheet": 0, "at": [0, 0], "name": "", "polarity": "positive"})).is_ok());
}

#[test]
fn a_part_parameter_override_wins_over_the_library_datasheet() {
    let mut s = sheet();
    let r = s.run("sch.place.part", json!({"sheet": 0, "part": "RP2040", "at": ["1000mil", "1000mil"], "params": [{"name": "Datasheet", "value": "mine.pdf"}]})).unwrap();
    let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == r["id"].as_u64().unwrap()).unwrap();
    let coppercraft_model::sch::Kind::Component(c) = &item.kind else { panic!("not a component") };
    assert_eq!(coppercraft_model::param(&c.params, "Datasheet"), Some("mine.pdf"));
    refused(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": " "}), "designator");
    refused(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "params": [{"name": " ", "value": "1"}]}), "name");
}

#[test]
fn a_picture_height_rounds_to_nearest_and_refuses_too_tall() {
    let mut s = sheet();
    let dir = std::env::temp_dir().join(format!("coppercraft-sch-picture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let png = |w: u32, h: u32| {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, b'I', b'H', b'D', b'R'];
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v
    };
    let wide = dir.join("3x2.png");
    std::fs::write(&wide, png(3, 2)).unwrap();
    let r = s.run("sch.place.drawing_tools.graphic", json!({"sheet": 0, "path": wide, "a": [0, 0], "width": "1mm"})).unwrap();
    let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == r["id"].as_u64().unwrap()).unwrap();
    let coppercraft_model::sch::Kind::Image(m) = &item.kind else { panic!("not an image") };
    assert_eq!(m.b.y - m.a.y, 666_667, "the height is rounded, not cut short");
    let tall = dir.join("1x2.png");
    std::fs::write(&tall, png(1, 2)).unwrap();
    refused(&mut s, "sch.place.drawing_tools.graphic", json!({"sheet": 0, "path": tall, "a": [0, 0], "width": "100000000000nm"}), "too tall");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn adding_a_library_as_a_sheet_leaves_the_library_alone() {
    let dir = std::env::temp_dir().join(format!("coppercraft-sch-place-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("parts.cclib");
    let seed = coppercraft_engine::session();
    let mut part = seed.library.get("RES-0603").unwrap().clone();
    part.id = "FROM-FILE".into();
    coppercraft_parts::cclib::save(&file, std::slice::from_ref(&part)).unwrap();
    let mut s = sheet();
    let before = serde_json::to_value(&s.project).unwrap();
    let e = s.run("sch.place.add_sheet_from_file", json!({"sheet": 0, "at": [0, 0], "path": file})).unwrap_err().to_string();
    assert!(e.contains(".cclib"), "{e}");
    assert!(s.library.get("FROM-FILE").is_none(), "the refused command left the parts library loaded");
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}
