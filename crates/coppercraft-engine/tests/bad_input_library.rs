//! Refusals with the fix, no half-made changes, for the library and part commands.

use coppercraft_engine::Session;
use coppercraft_model::Id;
use coppercraft_model::geom::pt;
use coppercraft_model::pcb;
use coppercraft_parts::Part;
use serde_json::{Value, json};

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("coppercraft-bad-input-library-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn created(s: &mut Session, id: &str, fps: Value) -> Value {
    let mut v = json!({"mpn": "TEST-LDO-3.3", "pins_csv": "1, VIN, power_in\n2, GND, power_in\n3, EN, in", "footprint": {"generator": "sot23", "pins": 3}, "id": id});
    for (k, val) in fps.as_object().unwrap() {
        v[k] = val.clone();
    }
    s.run("library.create_part", v).unwrap()
}

#[test]
fn pad_arrays_refuse_huge_counts_and_numbers_without_changing_the_part() {
    let mut s = coppercraft_engine::session();
    s.run("part.new", json!({"id": "BIG"})).unwrap();
    let before = s.editing[0].footprint.clone();
    let huge = usize::MAX / 2 + 1;
    let e = s.run("part.pad.array", json!({"part": "BIG", "at": [0, 0], "count": huge, "rows": 2, "row_pitch": ["1mm", 0], "pitch": ["1mm", 0], "size": ["1mm", "1mm"]})).unwrap_err().to_string();
    assert!(e.contains("up to 1000 pads"), "{e}");
    assert_eq!(s.editing[0].footprint, before);
    let e = s.run("part.pad.array", json!({"part": "BIG", "at": [0, 0], "count": 2, "start": u64::MAX, "pitch": ["1mm", 0], "size": ["1mm", "1mm"]})).unwrap_err().to_string();
    assert!(e.contains("smaller `start`"), "{e}");
    assert_eq!(s.editing[0].footprint, before);
    let e = s.run("part.pad.array", json!({"part": "BIG", "at": [0, 0], "count": 3, "pitch": [i64::MAX, 0], "size": ["1mm", "1mm"]})).unwrap_err().to_string();
    assert!(e.contains("smaller `pitch`") || e.contains("too far"), "{e}");
    assert_eq!(s.editing[0].footprint, before);
}

#[test]
fn pad_holes_are_surface_pads_at_zero_and_refuse_negative() {
    let mut s = coppercraft_engine::session();
    s.run("part.new", json!({"id": "H"})).unwrap();
    for (cmd, v) in [
        ("part.pad.add", json!({"part": "H", "at": [0, 0], "size": ["1mm", "1mm"], "hole": "-0.5mm"})),
        ("part.pad.array", json!({"part": "H", "at": ["2mm", 0], "count": 2, "pitch": ["1mm", 0], "size": ["1mm", "1mm"], "hole": "-0.2mm"})),
    ] {
        let e = s.run(cmd, v).unwrap_err().to_string();
        assert!(e.contains("more than 0"), "{cmd}: {e}");
    }
    s.run("part.pad.add", json!({"part": "H", "at": [0, 0], "size": ["1mm", "1mm"], "hole": "0mm"})).unwrap();
    let pad = s.editing[0].footprint.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).unwrap();
    assert!(pad.hole.is_none() && pad.layer == pcb::Layer::Copper(0), "{pad:?}");
    let e = s.run("part.pad.set", json!({"part": "H", "pad": "1", "hole": "-0.1mm"})).unwrap_err().to_string();
    assert!(e.contains("more than 0"), "{e}");
}

#[test]
fn zero_width_and_degenerate_shapes_are_refused_with_nothing_changed() {
    let mut s = coppercraft_engine::session();
    s.run("part.new", json!({"id": "G"})).unwrap();
    let before = s.editing[0].clone();
    let cases = [
        ("part.shape.add", json!({"part": "G", "shape": "line", "a": [0, 0], "b": ["10mm", 0], "width": 0})),
        ("part.shape.add", json!({"part": "G", "shape": "rect", "a": [0, 0], "b": ["10mm", 0]})),
        ("part.shape.add", json!({"part": "G", "shape": "line", "points": [[0, 0], [0, 0]]})),
        ("part.graphic.add", json!({"part": "G", "shape": "line", "a": [0, 0], "b": ["10mm", 0], "width": "-0.1mm"})),
        ("part.graphic.add", json!({"part": "G", "shape": "rect", "a": [0, 0], "b": ["10mm", 0]})),
        ("part.graphic.add", json!({"part": "G", "shape": "line", "points": [[0, 0], [0, 0]]})),
    ];
    for (cmd, v) in cases {
        let e = s.run(cmd, v.clone()).unwrap_err().to_string();
        assert!(e.contains("more than 0") || e.contains("differ both ways") || e.contains("two different"), "{cmd} {v}: {e}");
        assert_eq!(s.editing[0], before, "{cmd} {v} changed the part");
    }
}

#[test]
fn empty_pin_numbers_are_refused_and_huge_increments_do_not_overflow() {
    let mut s = coppercraft_engine::session();
    s.run("part.new", json!({"id": "P"})).unwrap();
    for number in ["", "  "] {
        let e = s.run("part.pin.add", json!({"part": "P", "at": [0, 0], "number": number})).unwrap_err().to_string();
        assert!(e.contains("cannot be empty"), "{number:?}: {e}");
    }
    let e = s.run("part.pin.add", json!({"part": "P", "at": [0, 0], "increment": 0})).unwrap_err().to_string();
    assert!(e.contains("not 0"), "{e}");
    s.run("part.pin.add", json!({"part": "P", "at": [0, 0], "number": "1"})).unwrap();
    let e = s.run("part.pin.set", json!({"part": "P", "pin": "1", "number": ""})).unwrap_err().to_string();
    assert!(e.contains("cannot be empty"), "{e}");
    let e = s.run("part.pins.set", json!({"part": "P", "pins": [{"pin": "1", "number": ""}]})).unwrap_err().to_string();
    assert!(e.contains("cannot be empty"), "{e}");
    let r = s.run("part.pin.add", json!({"part": "P", "at": [0, 0], "increment": i64::MAX})).unwrap();
    assert_eq!(r["pin"], "9223372036854775808");
}

#[test]
fn part_set_validates_the_id_and_allows_its_own() {
    let d = dir("part-set");
    let mut s = coppercraft_engine::session();
    s.run("project.save", json!({"path": d.join("d.ccprj")})).unwrap();
    s.run("part.new", json!({"id": "R-1", "prefix": "R"})).unwrap();
    s.run("part.pin.add", json!({"part": "R-1", "at": [0, 0]})).unwrap();
    s.run("part.save", json!({"part": "R-1"})).unwrap();
    let r = s.run("part.set", json!({"part": "R-1", "id": "R-1", "value": "10k"})).unwrap();
    assert_eq!(r["part"], "R-1");
    s.run("part.new", json!({"id": "R-2", "prefix": "R"})).unwrap();
    for id in ["R-2", "r-2"] {
        let e = s.run("part.set", json!({"part": "R-1", "id": id, "value": "22k"})).unwrap_err().to_string();
        assert!(e.contains("already exists"), "{id}: {e}");
    }
    assert_eq!(s.run("part.get", json!({"part": "R-2"})).unwrap()["id"], "R-2");
    assert!(s.run("part.new", json!({"id": "Q\"T"})).unwrap_err().to_string().contains("quotes"));
    for bad in ["", " ", "A/B", "footprint:X", "A\"B"] {
        let e = s.run("part.set", json!({"part": "R-1", "id": bad, "value": "20k"})).unwrap_err().to_string();
        assert!(e.contains("slashes") || e.contains("quotes"), "{bad:?}: {e}");
    }
    assert_eq!(s.editing[0].param("Value"), Some("10k"));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn opening_a_part_refuses_bad_copy_ids_and_records_nothing_on_refusal() {
    let d = dir("part-open");
    let mut part = coppercraft_engine::session().library.get("RES-0603").unwrap().clone();
    part.id = "SRC".into();
    let file = d.join("other.cclib");
    coppercraft_parts::cclib::save(&file, &[part]).unwrap();
    let mut s = coppercraft_engine::session();
    let e = s.run("part.open", json!({"path": file, "as": "RES-0603"})).unwrap_err().to_string();
    assert!(e.contains("already has"), "{e}");
    assert!(s.part_files.is_empty(), "{:?}", s.part_files);
    assert!(s.editing.is_empty());
    let e = s.run("part.open", json!({"part": "RES-0603", "as": ""})).unwrap_err().to_string();
    assert!(e.contains("slashes") || e.contains("quotes"), "{e}");
    assert!(s.editing.is_empty());
    let empty = d.join("empty.cclib");
    coppercraft_parts::cclib::save(&empty, &[]).unwrap();
    let e = s.run("part.open", json!({"path": empty})).unwrap_err().to_string();
    assert!(e.contains("holds no parts"), "{e}");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn part_copy_and_footprint_copy_pick_free_sanitized_names() {
    let mut s = coppercraft_engine::session();
    s.library.parts.push(Part { id: "CAP/ELEC".into(), ..Default::default() });
    s.run("part.new", json!({"id": "CAP-ELEC_1"})).unwrap();
    let out = s.run("part.copy", json!({"part": "CAP/ELEC"})).unwrap();
    assert_eq!(out["part"], "CAP-ELEC_2");

    let mut s = coppercraft_engine::session();
    let fp = |name: &str| pcb::Footprint { name: name.into(), ..Default::default() };
    s.editing.push(Part { id: "OTHER".into(), footprint: fp("F-X-COPY"), ..Default::default() });
    s.editing.push(Part { id: "COPY".into(), footprint: fp("F/X"), ..Default::default() });
    let out = s.run("part.footprint.copy", json!({"part": "COPY"})).unwrap();
    assert_eq!(out["footprint"], "F-X-COPY-2");
    s.editing.push(Part { id: "LEGACY".into(), footprint: fp("footprint:OLD"), ..Default::default() });
    let out = s.run("part.footprint.copy", json!({"part": "LEGACY"})).unwrap();
    assert_eq!(out["footprint"], "OLD-LEGACY");
}

#[test]
fn part_rename_allows_its_own_name() {
    let mut s = coppercraft_engine::session();
    s.run("part.new", json!({"id": "OWN"})).unwrap();
    let r = s.run("part.rename", json!({"part": "OWN", "to": "OWN"})).unwrap();
    assert_eq!(r["part"], "OWN");
    assert_eq!(s.editing[0].id, "OWN");
}

#[test]
fn library_create_part_checks_option_types_ids_and_case_duplicates() {
    let d = dir("create-part");
    let mut s = coppercraft_engine::session();
    s.run("project.save", json!({"path": d.join("d.ccprj")})).unwrap();
    for (field, value) in [("library", json!(123)), ("replace", json!("yes")), ("file", json!(false))] {
        let mut v = json!({"mpn": "TEST-BAD-OPT", "pins_csv": "1, VIN, power_in\n2, GND, power_in\n3, EN, in", "footprint": {"generator": "sot23", "pins": 3}});
        v[field] = value;
        assert!(s.run("library.create_part", v).is_err(), "{field} wrong type was accepted");
    }
    assert!(s.project_parts.is_empty());
    assert!(s.run("library.create_part", json!({"mpn": "TEST-SLASH", "id": "BAD/ID", "pins_csv": "1, VIN, power_in\n2, GND, power_in\n3, EN, in", "footprint": {"generator": "sot23", "pins": 3}})).is_err());
    assert!(s.run("library.create_part", json!({"mpn": "TEST-SPACE", "id": " ", "pins_csv": "1, VIN, power_in\n2, GND, power_in\n3, EN, in", "footprint": {"generator": "sot23", "pins": 3}})).is_err());
    created(&mut s, "TEAM-R2", json!({"mpn": "TEST-MPN-A"}));
    let mut second = json!({"mpn": "TEST-MPN-B", "id": "team-r2", "pins_csv": "1, VIN, power_in\n2, GND, power_in\n3, EN, in", "footprint": {"generator": "sot23", "pins": 3}});
    let e = s.run("library.create_part", second.clone()).unwrap_err().to_string();
    assert!(e.contains("TEAM-R2") && e.contains("already"), "{e}");
    second["replace"] = json!(true);
    assert_eq!(s.run("library.create_part", second).unwrap()["id"], "TEAM-R2");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn import_pins_refuses_empty_and_duplicate_numbers_and_from_pins_checks_wrong_types() {
    let mut s = coppercraft_engine::session();
    for csv in ["1, A, in\n1, B, out", ", A, in"] {
        let e = s.run("library.import_pins", json!({"csv": csv})).unwrap_err().to_string();
        assert!(e.contains("line") || e.contains("twice"), "{csv}: {e}");
    }
    let mut s = coppercraft_engine::session();
    s.run("part.new", json!({"id": "S"})).unwrap();
    let e = s.run("part.symbol.from_pins", json!({"part": "S"})).unwrap_err().to_string();
    assert!(e.contains("give `pins`") && !e.contains("not both"), "{e}");
    let before = s.editing[0].symbol.clone();
    for bad in [json!(null), json!(true), json!(""), json!(["1"])] {
        let e = s.run("part.symbol.from_pins", json!({"part": "S", "pins": [{"number": bad, "name": "A"}]})).unwrap_err().to_string();
        assert!(e.contains("number"), "{bad}: {e}");
        assert_eq!(s.editing[0].symbol, before);
    }
}

#[test]
fn body_standoff_cannot_be_negative() {
    let mut s = coppercraft_engine::session();
    s.run("part.new", json!({"id": "B"})).unwrap();
    s.run("part.pad.add", json!({"part": "B", "at": [0, 0], "size": ["1mm", "1mm"]})).unwrap();
    let e = s.run("part.body.add", json!({"part": "B", "height": "1mm", "standoff": "-0.1mm"})).unwrap_err().to_string();
    assert!(e.contains("zero or more"), "{e}");
    let e = s.run("part.body.add", json!({"part": "B", "height": "1mm", "rect": [[0, 0], ["1mm", 0]]})).unwrap_err().to_string();
    assert!(e.contains("differ both ways"), "{e}");
    s.run("part.body.add", json!({"part": "B", "height": "1mm"})).unwrap();
    let e = s.run("part.body.set", json!({"part": "B", "body": 1, "standoff": "-1mm"})).unwrap_err().to_string();
    assert!(e.contains("zero or more"), "{e}");
}

#[test]
fn editing_an_older_pad_keeps_a_zero_or_negative_hole_unless_a_hole_is_given() {
    let mut s = coppercraft_engine::session();
    for diameter in [0, -500_000] {
        let pad = pcb::Pad {
            name: "1".into(),
            at: pt(0, 0),
            angle: 0.0,
            layer: pcb::Layer::MultiLayer,
            shape: pcb::PadShape::Round,
            size: pt(1_000_000, 1_000_000),
            bottom: Some((pcb::PadShape::Rect, pt(2_000_000, 2_000_000))),
            mid: None,
            expansion: Default::default(),
            hole: Some(pcb::Hole { diameter, slot: None, plated: true }),
            net: None,
        };
        s.editing = vec![Part {
            id: "OLD".into(),
            footprint: pcb::Footprint {
                name: "OLD".into(),
                items: vec![pcb::Item { id: Id(1), origin: None, net: None, kind: pcb::Kind::Pad(pad) }],
                ..Default::default()
            },
            ..Default::default()
        }];
        s.run("part.pad.set", json!({"part": "OLD", "pad": "1", "size": ["2mm", "2mm"]})).unwrap();
        let pcb::Kind::Pad(pad) = &s.editing[0].footprint.items[0].kind else { panic!("not a pad") };
        assert_eq!(pad.size, pt(2_000_000, 2_000_000));
        assert_eq!(pad.hole.as_ref().map(|h| h.diameter), Some(diameter), "{diameter}");
        assert_eq!(pad.layer, pcb::Layer::MultiLayer, "{diameter}");
        assert_eq!(pad.bottom, Some((pcb::PadShape::Rect, pt(2_000_000, 2_000_000))), "{diameter}");
    }
}

#[test]
fn builtin_parts_whose_id_has_a_slash_open_as_a_copy_without_one() {
    let mut s = coppercraft_engine::session();
    let o = s.run("part.open", json!({"part": "MCP1700T-3302E/TT"})).unwrap();
    assert_eq!(o["part"], "MCP1700T-3302E-TT-EDIT");
    assert_eq!(o["copy"], true);
    assert_eq!(s.editing[0].id, "MCP1700T-3302E-TT-EDIT");

    let mut t = coppercraft_engine::session();
    let mut old = t.library.get("MCP1700T-3302E/TT").unwrap().clone();
    old.id = "MCP1700T-3302E/TT-EDIT".into();
    t.library.parts.push(old);
    let o = t.run("part.open", json!({"part": "MCP1700T-3302E/TT"})).unwrap();
    assert_eq!(o["part"], "MCP1700T-3302E/TT-EDIT");
    assert_eq!(o["existing_copy_of"], "MCP1700T-3302E/TT");
}
