//! KiCad variant flags: which parts a build leaves out of its BOM, its position files or its board.

use coppercraft_engine::{Session, session};
use serde_json::{Value, json};

fn shunt() -> (Session, Value) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../coppercraft-kicad/fixtures/shunt/Shunt.kicad_pro");
    let mut s = session();
    let r = s.run("project.import_kicad", json!({"path": path})).unwrap();
    let warnings: Vec<String> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str().map(str::to_string)).collect();
    assert!(warnings.iter().all(|w| !w.contains("which it cannot here")), "{warnings:?}");
    (s, r)
}

fn designs(r: &Value) -> Vec<(String, String)> {
    r["rows"].as_array().unwrap().iter().map(|row| (row[0].as_str().unwrap_or("").to_string(), row[1].as_str().unwrap_or("").to_string())).collect()
}

#[test]
fn kicad_variant_flags_drive_the_bom_and_positions() {
    let (mut s, _) = shunt();
    let list = s.run("project.variant.list", json!({})).unwrap();
    let bench = list["variants"].as_array().unwrap().iter().find(|v| v["name"] == "Bench").expect("Bench is a variant");
    assert_eq!((&bench["not_fitted"], &bench["not_in_bom"], &bench["not_in_pos_files"], &bench["not_on_board"]), (&json!(["R2"]), &json!(["R3"]), &json!(["R4"]), &json!(["R5"])), "{bench}");

    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../coppercraft-kicad/fixtures/shunt/matrix.csv")).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let head: Vec<&str> = lines[0].split(',').collect();
    let col = |name: &str| head.iter().position(|h| *h == name).unwrap_or_else(|| panic!("no column {name}"));
    let builds = ["Base", "Trim", "Bench"];
    let mut checked = 0;
    for build in builds {
        let variant = if build == "Base" { "" } else { build };
        let bom = s.run("reports.bill_of_materials", json!({"board": 0, "variant": variant, "group": false, "columns": ["Designator", "Value"]})).unwrap();
        let pos = s.run("reports.pick_place", json!({"board": 0, "variant": variant})).unwrap();
        let (bom, pos) = (designs(&bom), designs(&pos));
        for line in &lines[1..] {
            let c: Vec<&str> = line.split(',').collect();
            if c[col("build")] != build {
                continue;
            }
            checked += 1;
            let d = c[col("ref")];
            // The reports have no choice to keep not-fitted parts, so a DNP part is in neither file.
            let dnp = c[col("dnp")] == "1";
            let want_bom = c[col("bom")] == "1" && !dnp;
            let want_pos = c[col("pos")] == "1" && !dnp;
            let got_bom = bom.iter().find(|(x, _)| x == d);
            let got_pos = pos.iter().find(|(x, _)| x == d);
            assert_eq!(got_bom.is_some(), want_bom, "{build} {d}: BOM {got_bom:?}, want {want_bom}");
            if let Some((_, v)) = got_bom {
                assert_eq!(v, c[col("bom_value")], "{build} {d}: BOM value");
            }
            assert_eq!(got_pos.is_some(), want_pos, "{build} {d}: position {got_pos:?}, want {want_pos}");
            if let Some((_, v)) = got_pos {
                assert_eq!(v, c[col("pos_value")], "{build} {d}: position value");
            }
        }
    }
    assert_eq!(checked, 18);
}

#[test]
fn a_variant_command_sets_the_flags_and_excluded_parts_leave_both_reports() {
    let mut s = session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (d, y) in [("R1", "1000mil"), ("R2", "2000mil")] {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", y], "designator": d, "value": "10k"})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    let r = s.run("project.variant.set_flags", json!({"variant": "Lite", "designators": ["R1"], "in_bom": false, "in_pos_files": false})).unwrap();
    assert_eq!((&r["not_in_bom"], &r["not_in_pos_files"], &r["not_on_board"]), (&json!(["R1"]), &json!(["R1"]), &json!([])), "{r}");
    let bom_names = s.run("reports.bill_of_materials", json!({"board": 0, "variant": "Lite", "group": false, "columns": ["Designator"]})).unwrap();
    let pos_names = s.run("reports.pick_place", json!({"board": 0, "variant": "Lite"})).unwrap();
    assert_eq!(bom_names["rows"], json!([["R2"]]));
    let pos_designators: Vec<&str> = pos_names["rows"].as_array().unwrap().iter().filter_map(|r| r[0].as_str()).collect();
    assert_eq!(pos_designators, ["R2"]);
    // Not on the board is its own flag: it stays in the BOM and in the positions.
    let r = s.run("project.variant.set_flags", json!({"variant": "Lite", "designators": ["R2"], "on_board": false})).unwrap();
    assert_eq!(r["not_on_board"], json!(["R2"]));
    let bom = s.run("reports.bill_of_materials", json!({"board": 0, "variant": "Lite", "group": false, "columns": ["Designator"]})).unwrap();
    let pos = s.run("reports.pick_place", json!({"board": 0, "variant": "Lite"})).unwrap();
    assert!(bom["rows"].to_string().contains("R2") && pos["rows"].to_string().contains("R2"), "{bom} {pos}");
    let r = s.run("project.variant.set_flags", json!({"variant": "Lite", "designators": ["R1"], "in_bom": true, "in_pos_files": true})).unwrap();
    assert_eq!((&r["not_in_bom"], &r["not_in_pos_files"]), (&json!([]), &json!([])));
    s.run("project.variant.exclude", json!({"designators": ["R2"]})).unwrap();
    let list = s.run("project.variant.list", json!({})).unwrap();
    assert_eq!(list["variants"][0]["not_on_board"], json!([]));
}

#[test]
fn exported_kicad_writes_the_variant_flags_back() {
    let (mut s, _) = shunt();
    s.run("project.variant.set_flags", json!({"variant": "Bench", "designators": ["R6"], "in_bom": false, "on_board": false})).unwrap();
    let dir = std::env::temp_dir().join(format!("coppercraft-variant-flags-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    s.run("export.kicad", json!({"dir": &dir})).unwrap();
    let mut back = session();
    back.run("project.import_kicad", json!({"path": dir.join("Shunt.kicad_pro")})).unwrap();
    let list = back.run("project.variant.list", json!({})).unwrap();
    let bench = list["variants"].as_array().unwrap().iter().find(|v| v["name"] == "Bench").expect("Bench is a variant");
    assert!(bench["not_in_bom"].as_array().unwrap().contains(&json!("R6")), "{bench}");
    assert!(bench["not_on_board"].as_array().unwrap().contains(&json!("R6")), "{bench}");
    assert!(bench["not_in_bom"].as_array().unwrap().contains(&json!("R3")), "{bench}");
    assert!(bench["not_in_pos_files"].as_array().unwrap().contains(&json!("R4")), "{bench}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn altium_export_warns_about_flags_it_cannot_write() {
    let mut s = session();
    for (id, params) in [
        ("sch.sheet.add", json!({"name": "Main"})),
        ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})),
        ("pcb.board.add", json!({"name": "Main"})),
        ("project.variant.add", json!({"name": "Lite"})),
        ("project.variant.set_flags", json!({"variant": "Lite", "designators": ["R1"], "in_bom": false})),
    ] {
        s.run(id, params).unwrap();
    }
    let dir = std::env::temp_dir().join(format!("coppercraft-variant-flags-altium-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let r = s.run("export.altium", json!({"dir": &dir})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("R1") && warnings.contains("not in the BOM"), "{warnings}");
    let _ = std::fs::remove_dir_all(&dir);
}
