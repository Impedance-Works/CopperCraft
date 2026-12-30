//! A new KiCad export (not a save into the originals) writes the project, and the settings KiCad
//! has no place for travel in the `.ccset` sidecar so a reimport has the board's impedance profiles.

mod common;
#[path = "common/small.rs"]
#[allow(dead_code)]
mod small;

use common::*;
use coppercraft_kicad::save::Extra;
use coppercraft_kicad::sexpr;
use coppercraft_model::altium_link::KICAD_BACKUPS;
use coppercraft_model::pcb::Kind;
use serde_json::json;

fn ground_fill(board: &std::path::Path) -> String {
    let root = sexpr::parse(&std::fs::read_to_string(board).unwrap()).unwrap();
    let uuid = small::uid(9);
    let zone = root.find_all("zone").find(|z| z.find("uuid").and_then(|u| u.arg(0)) == Some(uuid.as_str())).unwrap_or_else(|| panic!("the ground zone is missing from {}", board.display()));
    zone.find_all("filled_polygon").map(|f| f.to_text()).collect()
}

fn assert_original_link(s: &coppercraft_engine::Session, from: &std::path::Path) {
    let link = s.project.kicad.as_ref().unwrap_or_else(|| panic!("the imported project has no KiCad link"));
    assert!(!link.elsewhere, "the KiCad link points elsewhere: {link:?}");
    assert_eq!(std::fs::canonicalize(&link.path).unwrap(), std::fs::canonicalize(from).unwrap(), "the KiCad link lost the original project path: {link:?}");
}

#[test]
fn a_new_export_carries_impedance_profiles_to_a_reimport() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "target": 90, "differential": true, "gap": "0.2mm"})).unwrap();
    let wanted = s.project.boards[0].impedance.clone();
    assert_eq!(wanted.len(), 2);

    let made = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    assert!(made.get("kept_original").is_none(), "the test must take the new export path: {made}");
    let listed: Vec<&str> = made["list"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str()).collect();
    assert!(listed.contains(&"Demo.ccset"), "a new export wrote no settings sidecar: {listed:?}");
    let sidecar = made["list"].as_array().unwrap().iter().find(|f| f["name"] == "Demo.ccset").unwrap();
    assert_eq!(sidecar["replaces"], json!(false), "a fresh export replaces an old sidecar: {made}");
    assert!(sidecar["bytes"].as_u64().is_some_and(|b| b > 0), "{made}");

    let mut back = coppercraft_engine::session();
    let imported = back.run("project.import_kicad", json!({"path": out.join("Demo.kicad_pro")})).unwrap();
    assert_eq!(back.project.boards[0].impedance, wanted, "reimport lost the impedance profiles: {imported}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn re_export_merges_profiles_and_keeps_unknown_entries_and_unmatched_ids() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-repeat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "target": 90, "differential": true, "gap": "0.2mm"})).unwrap();
    s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let set = out.join("Demo.ccset");
    assert!(set.is_file(), "the first export wrote no sidecar");
    let original = std::fs::read_to_string(&set).unwrap();
    let unknown = [
        r#"{"on":"gone-uuid","file":"Demo.kicad_pcb","what":"mystery","value":{"a":[1,2]}}"#,
        r#"{"on":"dead-sheet","file":"Demo.kicad_sch","what":"color","value":"blue"}"#,
        r#"{"on":"board","file":"Demo.kicad_pcb","what":"board-only","value":{"keep":true}}"#,
    ];
    std::fs::write(&set, format!("{original}{}\n{}\n{}\n", unknown[0], unknown[1], unknown[2])).unwrap();

    s.run("pcb.impedance.delete", json!({"board": 0, "name": "90R USB"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 75})).unwrap();
    let wanted = s.project.boards[0].impedance.clone();
    assert!(wanted.len() == 1 && (wanted[0].target - 75.0).abs() < 1e-6, "{wanted:?}");

    let made = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let sidecar = made["list"].as_array().unwrap().iter().find(|f| f["name"] == "Demo.ccset").unwrap_or_else(|| panic!("a repeat export left its sidecar out of the manifest: {made}"));
    assert_eq!(sidecar["replaces"], json!(true), "{made}");
    let text = std::fs::read_to_string(&set).unwrap();
    for line in unknown {
        assert!(text.contains(line), "a repeat export lost the setting {line}: {text}");
    }
    assert_eq!(text.matches("\"what\":\"impedance\"").count(), 1, "a repeat export kept a stale profile entry: {text}");

    let mut back = coppercraft_engine::session();
    let imported = back.run("project.import_kicad", json!({"path": out.join("Demo.kicad_pro")})).unwrap();
    assert_eq!(back.project.boards[0].impedance, wanted, "reimport lost the updated profiles: {imported}");
    assert!(imported["warnings"].to_string().contains("matches nothing"), "the unmatched ids were not reported: {imported}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn re_export_removes_the_sidecar_when_profiles_are_emptied_and_nothing_else_is_in_it() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-clear-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    let first = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    assert!(first["list"].as_array().unwrap().iter().any(|f| f["name"] == "Demo.ccset"), "{first}");
    let set = out.join("Demo.ccset");
    assert!(set.is_file(), "the first export wrote no sidecar");
    let notes = out.join("notes.txt");
    std::fs::write(&notes, "keep me").unwrap();

    s.run("pcb.impedance.delete", json!({"board": 0, "name": "50R"})).unwrap();
    let preview = s.run("export.kicad", json!({"dir": &out, "name": "Demo", "preview": true})).unwrap();
    assert_eq!(preview["removed"], json!(["Demo.ccset"]), "the preview did not name the pending sidecar deletion: {preview}");
    assert!(set.is_file(), "the preview removed the sidecar");
    assert!(!preview["list"].as_array().unwrap().iter().any(|f| f["name"] == "Demo.ccset"), "the preview manifest lists a sidecar that would be taken away: {preview}");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep me", "the preview touched an unrelated file");
    let cleared = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    assert_eq!(cleared["removed"], json!(["Demo.ccset"]), "the export did not report the sidecar it took away: {cleared}");
    assert!(!set.exists(), "a stale sidecar stayed after the last profile was cleared: {cleared}");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep me", "removing the sidecar touched an unrelated file");
    assert!(!cleared["list"].as_array().unwrap().iter().any(|f| f["name"] == "Demo.ccset"), "the manifest lists a sidecar that was taken away: {cleared}");
    let mut back = coppercraft_engine::session();
    let imported = back.run("project.import_kicad", json!({"path": out.join("Demo.kicad_pro")})).unwrap();
    assert!(back.project.boards[0].impedance.is_empty(), "cleared profiles came back on reimport: {imported}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn preview_keeps_a_sidecar_with_unknown_entries_and_names_the_one_it_would_remove() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-preview-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let set = out.join("Demo.ccset");
    let notes = out.join("notes.txt");
    std::fs::write(&notes, "keep me").unwrap();
    let unknown = r#"{"on":"gone-uuid","file":"Demo.kicad_pcb","what":"mystery","value":0}"#;
    let held = format!("{}\n{unknown}\n", std::fs::read_to_string(&set).unwrap().trim_end());
    std::fs::write(&set, &held).unwrap();
    s.run("pcb.impedance.delete", json!({"board": 0, "name": "50R"})).unwrap();

    let kept_preview = s.run("export.kicad", json!({"dir": &out, "name": "Demo", "preview": true})).unwrap();
    assert_eq!(kept_preview["removed"], json!([]), "the preview would remove a sidecar that still holds an unknown entry: {kept_preview}");
    let sidecar = kept_preview["list"].as_array().unwrap().iter().find(|f| f["name"] == "Demo.ccset").unwrap_or_else(|| panic!("the kept sidecar is missing from the preview: {kept_preview}"));
    assert_eq!(sidecar["replaces"], json!(true), "{kept_preview}");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), held, "the preview changed the sidecar");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep me", "the preview touched an unrelated file");

    std::fs::write(&set, "{\"format\":\"ccset 1\"}\n").unwrap();
    let gone_preview = s.run("export.kicad", json!({"dir": &out, "name": "Demo", "preview": true})).unwrap();
    assert_eq!(gone_preview["removed"], json!(["Demo.ccset"]), "the preview did not name the pending sidecar deletion: {gone_preview}");
    assert!(set.is_file(), "the preview removed the sidecar");
    assert!(!gone_preview["list"].as_array().unwrap().iter().any(|f| f["name"] == "Demo.ccset"), "the preview manifest lists a sidecar that would be taken away: {gone_preview}");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep me", "the preview touched an unrelated file");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn re_export_keeps_unknown_entries_when_profiles_are_emptied() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-clear-unknown-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let set = out.join("Demo.ccset");
    let unknown = r#"{"on":"gone-uuid","file":"Demo.kicad_pcb","what":"mystery","value":0}"#;
    std::fs::write(&set, format!("{}\n{unknown}\n", std::fs::read_to_string(&set).unwrap().trim_end())).unwrap();

    s.run("pcb.impedance.delete", json!({"board": 0, "name": "50R"})).unwrap();
    let kept = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    assert_eq!(kept["removed"], json!([]), "the kept sidecar was reported removed: {kept}");
    assert!(set.is_file(), "the sidecar was removed though it held an unknown entry: {kept}");
    let sidecar = kept["list"].as_array().unwrap().iter().find(|f| f["name"] == "Demo.ccset").unwrap_or_else(|| panic!("the kept sidecar is missing from the manifest: {kept}"));
    assert_eq!(sidecar["replaces"], json!(true), "{kept}");
    let text = std::fs::read_to_string(&set).unwrap();
    assert!(text.contains(unknown), "an unknown entry was lost when profiles were cleared: {text}");
    assert!(!text.contains("\"what\":\"impedance\""), "a stale profile entry was kept: {text}");
    let mut back = coppercraft_engine::session();
    let imported = back.run("project.import_kicad", json!({"path": out.join("Demo.kicad_pro")})).unwrap();
    assert!(back.project.boards[0].impedance.is_empty(), "cleared profiles came back on reimport: {imported}");
    assert!(imported["warnings"].to_string().contains("matches nothing"), "the unmatched id was not reported: {imported}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn re_export_keeps_design_block_table_and_unknown_sidecar_bytes_through_preview() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-table-preview-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let table = out.join("design-block-lib-table");
    let table_text = "(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\")))\n";
    std::fs::write(&table, table_text).unwrap();
    let set = out.join("Demo.ccset");
    let mut sidecar = Extra::default();
    sidecar.set("gone-uuid", "Demo.kicad_pcb", "mystery", json!({"keep": true}));
    let held = sidecar.text().unwrap();
    std::fs::write(&set, &held).unwrap();
    let notes = out.join("notes.txt");
    std::fs::write(&notes, "keep me").unwrap();

    let preview = s.run("export.kicad", json!({"dir": &out, "name": "Demo", "preview": true})).unwrap();
    assert_eq!(preview["removed"], json!([]), "the preview would remove a kept table or sidecar: {preview}");
    fn list<'a>(r: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
        r["list"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("{name} is missing from the export manifest: {r}"))
    }
    assert_eq!(list(&preview, "design-block-lib-table")["replaces"], json!(true), "{preview}");
    assert_eq!(list(&preview, "Demo.ccset")["replaces"], json!(true), "{preview}");
    assert_eq!(std::fs::read_to_string(&table).unwrap(), table_text, "the preview changed the design block table");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), held, "the preview changed the sidecar");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep me", "the preview touched an unrelated file");

    let made = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    assert_eq!(made["removed"], json!([]), "the re-export removed a kept table or sidecar: {made}");
    assert_eq!(list(&made, "design-block-lib-table")["replaces"], json!(true), "{made}");
    assert_eq!(list(&made, "Demo.ccset")["replaces"], json!(true), "{made}");
    assert_eq!(std::fs::read_to_string(&table).unwrap(), table_text, "the re-export changed the design block table");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), held, "the re-export changed the sidecar");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep me", "the re-export touched an unrelated file");
    let mut back = coppercraft_engine::session();
    let imported = back.run("project.import_kicad", json!({"path": out.join("Demo.kicad_pro")})).unwrap();
    assert!(imported["warnings"].to_string().contains("matches nothing"), "the unknown sidecar entry was not read back: {imported}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn export_warns_about_an_unsaved_rule_and_keeps_the_invalid_and_unknown_settings() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-unsaved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    std::fs::create_dir_all(&out).unwrap();
    let set = out.join("Demo.ccset");
    let old = json!([{"at": 0, "rule": ["bad"], "future": {"keep": true}}]);
    let mut sidecar = Extra::default();
    sidecar.set("board", "Demo.kicad_pcb", "rules", old.clone());
    sidecar.set("gone-uuid", "Demo.kicad_pcb", "mystery", json!({"keep": true}));
    let before = sidecar.text().unwrap();
    std::fs::write(&set, &before).unwrap();

    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("rules.set", json!({"board": 0, "name": "Tall", "kind": "Height", "values": {"MAXHEIGHT": "5mm"}})).unwrap();
    let unsaved = |r: &serde_json::Value| -> Vec<String> {
        r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("Tall") && w.contains("not saved")).map(str::to_string).collect()
    };

    let preview = s.run("export.kicad", json!({"dir": &out, "name": "Demo", "preview": true})).unwrap();
    let said = unsaved(&preview);
    assert_eq!(said.len(), 1, "the preview did not warn once about the unsaved rule: {preview}");
    assert!(said[0].contains("Demo.kicad_pcb") && said[0].contains(".ccset") && said[0].contains("cannot be read"), "{}", said[0]);
    let all: Vec<&str> = preview["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
    assert!(!all.iter().any(|w| w.contains("Tall") && w.contains("is kept in the .ccset file")), "the unsaved rule was also reported as kept: {preview}");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), before, "the preview changed the sidecar");
    let names: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["Demo.ccset".to_string()], "the preview wrote files: {names:?}");

    let made = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let said = unsaved(&made);
    assert_eq!(said.len(), 1, "the export did not warn once about the unsaved rule: {made}");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), before, "the export changed the invalid rules or the unknown settings");
    let kept = Extra::read(&set).unwrap();
    assert_eq!(kept.get("board", "Demo.kicad_pcb", "rules"), Some(&old));
    assert_eq!(kept.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
    let sidecar = made["list"].as_array().unwrap().iter().find(|f| f["name"] == "Demo.ccset").unwrap_or_else(|| panic!("the kept sidecar is missing from the export manifest: {made}"));
    assert_eq!(sidecar["replaces"], json!(true), "{made}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_setting_named_not_saved_is_not_reported_as_a_failure() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-not-saved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "not saved", "target": 50})).unwrap();
    s.run("rules.set", json!({"board": 0, "name": "not saved", "kind": "Height", "values": {"MAXHEIGHT": "5mm"}})).unwrap();
    let made = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let warnings: Vec<&str> = made["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
    assert!(!warnings.iter().any(|w| w.contains("not saved") || w.contains(".ccset")), "a setting named `not saved` was reported as a failure: {warnings:?}");
    let sidecar = Extra::read(&out.join("Demo.ccset")).unwrap();
    assert!(sidecar.get("board", "Demo.kicad_pcb", "impedance").is_some(), "the profile was not saved in the sidecar");
    assert!(sidecar.get("board", "Demo.kicad_pcb", "rules").is_some(), "the rule was not saved in the sidecar");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn sidecar_warnings_name_each_board_once_and_match_between_preview_and_write() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-boards-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    std::fs::create_dir_all(&out).unwrap();
    let old = json!([{"at": 0, "rule": ["bad"], "future": {"keep": true}}]);
    for (name, file) in [("Demo.ccset", "Demo.kicad_pcb"), ("Demo_Second.ccset", "Demo_Second.kicad_pcb")] {
        let mut sidecar = Extra::default();
        sidecar.set("board", file, "rules", old.clone());
        std::fs::write(out.join(name), sidecar.text().unwrap()).unwrap();
    }
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("rules.set", json!({"board": 0, "name": "TallA", "kind": "Height", "values": {"MAXHEIGHT": "5mm"}})).unwrap();
    s.run("pcb.board.add", json!({"name": "Second"})).unwrap();
    s.run("rules.set", json!({"board": 1, "name": "TallB", "kind": "Height", "values": {"MAXHEIGHT": "5mm"}})).unwrap();
    let unsaved = |r: &serde_json::Value| -> Vec<String> {
        let mut said: Vec<String> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains(".ccset") && w.contains("not saved")).map(str::to_string).collect();
        said.sort();
        said
    };
    let preview = s.run("export.kicad", json!({"dir": &out, "name": "Demo", "preview": true})).unwrap();
    let said = unsaved(&preview);
    assert_eq!(said.len(), 2, "the preview did not warn once for each board's unsaved rule: {preview}");
    assert!(said.iter().any(|w| w.contains("Demo.kicad_pcb") && w.contains("TallA")), "{said:?}");
    assert!(said.iter().any(|w| w.contains("Demo_Second.kicad_pcb") && w.contains("TallB")), "{said:?}");
    let made = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    assert_eq!(unsaved(&made), said, "preview and write warnings differ: {made}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn offline_export_does_not_read_the_source_and_keeps_an_unused_rule_dormant() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-offline-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("rules.set", json!({"board": 0, "name": "Tall", "kind": "Height", "values": {"MAXHEIGHT": "5mm"}})).unwrap();
    let mut sidecar = Extra::default();
    sidecar.set("gone-uuid", "Demo.kicad_pcb", "mystery", json!({"keep": true}));
    sidecar.take(&s.project.boards[0], "Demo.kicad_pcb");
    let mut rules = sidecar.get("board", "Demo.kicad_pcb", "rules").unwrap().clone();
    rules.as_array_mut().unwrap()[0].as_object_mut().unwrap().insert("future".into(), json!({"keep": true}));
    sidecar.set("board", "Demo.kicad_pcb", "rules", rules);
    let text = sidecar.text().unwrap();
    std::fs::write(out.join("Demo.ccset"), &text).unwrap();
    s.project.boards[0].rules.retain(|r| r.name() != "Tall");
    s.project.kicad = Some(coppercraft_model::KicadLink { path: root.join("missing.kicad_pro"), ..Default::default() });

    let made = coppercraft_kicad::write_project(&s.project, &out, "Demo").unwrap();
    assert!(made.warnings.iter().any(|w| w.contains("Tall") && w.contains("kept") && w.contains("dormant") && w.contains("could not be checked")), "{:?}", made.warnings);
    let kept = Extra::read(&out.join("Demo.ccset")).unwrap();
    let stored = kept.get("board", "Demo.kicad_pcb", "rules").unwrap();
    assert_eq!(stored.as_array().unwrap()[0].get("dormant"), Some(&json!(true)), "{stored}");
    assert_eq!(stored.as_array().unwrap()[0].get("future"), Some(&json!({"keep": true})), "{stored}");
    assert_eq!(kept.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
    let first = std::fs::read(out.join("Demo.ccset")).unwrap();
    let made_again = coppercraft_kicad::write_project(&s.project, &out, "Demo").unwrap();
    assert!(made_again.warnings.iter().any(|w| w.contains("Tall") && w.contains("dormant")), "{:?}", made_again.warnings);
    assert_eq!(std::fs::read(out.join("Demo.ccset")).unwrap(), first, "a second export changes the dormant .ccset");

    let mut back = coppercraft_engine::session();
    let imported = back.run("project.import_kicad", json!({"path": out.join("Demo.kicad_pro")})).unwrap();
    assert!(imported["warnings"].to_string().contains("dormant"), "{imported}");
    assert!(back.project.boards[0].rules.iter().all(|r| r.name() != "Tall"), "the dormant sidecar rule became active: {imported}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn export_keeps_an_unsupported_sidecar_verbatim_and_warns() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-unsupported-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    std::fs::create_dir_all(&out).unwrap();
    let set = out.join("Demo.ccset");
    let bad = "{\"format\":\"ccset 2\"}\n";
    std::fs::write(&set, bad).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    let r = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("Demo.ccset") && warnings.contains("newer CopperCraft") && warnings.contains("cannot be merged"), "{r}");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), bad, "the unsupported sidecar changed");
    assert!(out.join("Demo.kicad_pro").is_file(), "the export stopped at the unsupported sidecar: {r}");
    let sidecar = r["list"].as_array().unwrap().iter().find(|f| f["name"] == "Demo.ccset").unwrap_or_else(|| panic!("the kept sidecar is missing from the manifest: {r}"));
    assert_eq!(sidecar["replaces"], json!(true), "{r}");
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn export_refuses_a_linked_sidecar_before_writing_anything() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-linked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    std::fs::create_dir_all(&out).unwrap();
    let there = root.join("elsewhere.ccset");
    let held = "{\"format\":\"ccset 1\"}\n{\"on\":\"gone-uuid\",\"file\":\"Demo.kicad_pcb\",\"what\":\"mystery\",\"value\":true}\n";
    std::fs::write(&there, held).unwrap();
    std::os::unix::fs::symlink(&there, out.join("Demo.ccset")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    let e = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap_err().to_string();
    assert!(e.contains("Demo.ccset") && e.contains("link to a file elsewhere") && e.contains("nothing was written"), "{e}");
    assert_eq!(std::fs::read_to_string(&there).unwrap(), held, "the linked sidecar's target changed");
    assert!(out.join("Demo.ccset").is_symlink(), "the linked sidecar was replaced");
    assert_eq!(std::fs::canonicalize(out.join("Demo.ccset")).unwrap(), std::fs::canonicalize(&there).unwrap(), "the linked sidecar no longer points at its target");
    let names: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["Demo.ccset".to_string()], "the export wrote files before refusing the sidecar: {names:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn write_project_refuses_a_linked_sidecar_and_keeps_an_unsupported_one_verbatim() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-direct-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();

    let bad_dir = root.join("unsupported");
    std::fs::create_dir_all(&bad_dir).unwrap();
    let bad = "{\"format\":\"ccset 2\"}\n";
    std::fs::write(bad_dir.join("Demo.ccset"), bad).unwrap();
    let made = coppercraft_kicad::write_project(&s.project, &bad_dir, "Demo").unwrap();
    assert!(made.warnings.iter().any(|w| w.contains("Demo.ccset") && w.contains("newer CopperCraft") && w.contains("cannot be merged")), "{:?}", made.warnings);
    assert_eq!(std::fs::read_to_string(bad_dir.join("Demo.ccset")).unwrap(), bad, "the unsupported sidecar changed");
    assert!(bad_dir.join("Demo.kicad_pro").is_file(), "write_project stopped at the unsupported sidecar: {:?}", made.warnings);

    #[cfg(unix)]
    {
        let linked_dir = root.join("linked");
        std::fs::create_dir_all(&linked_dir).unwrap();
        let there = root.join("elsewhere.ccset");
        let held = "{\"format\":\"ccset 1\"}\n{\"on\":\"gone-uuid\",\"file\":\"Demo.kicad_pcb\",\"what\":\"mystery\",\"value\":true}\n";
        std::fs::write(&there, held).unwrap();
        std::os::unix::fs::symlink(&there, linked_dir.join("Demo.ccset")).unwrap();
        let e = coppercraft_kicad::write_project(&s.project, &linked_dir, "Demo").unwrap_err().to_string();
        assert!(e.contains("Demo.ccset") && e.contains("link to a file elsewhere") && e.contains("nothing was written"), "{e}");
        assert_eq!(std::fs::read_to_string(&there).unwrap(), held, "the linked sidecar's target changed");
        assert!(linked_dir.join("Demo.ccset").is_symlink(), "the linked sidecar was replaced");
        assert_eq!(std::fs::canonicalize(linked_dir.join("Demo.ccset")).unwrap(), std::fs::canonicalize(&there).unwrap(), "the linked sidecar no longer points at its target");
        let names: Vec<String> = std::fs::read_dir(&linked_dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["Demo.ccset".to_string()], "write_project wrote files before refusing the sidecar: {names:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn export_keeps_malformed_header_only_and_formatted_sidecars_verbatim() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-verbatim-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();

    let malformed_dir = root.join("malformed");
    std::fs::create_dir_all(&malformed_dir).unwrap();
    let malformed = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"Demo.kicad_pcb\",\"what\":\"value\",\"value\":}\n";
    std::fs::write(malformed_dir.join("Demo.ccset"), malformed).unwrap();
    let r = s.run("export.kicad", json!({"dir": &malformed_dir, "name": "Demo"})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("Demo.ccset") && warnings.contains("kept verbatim") && warnings.contains("cannot be merged"), "{r}");
    assert_eq!(std::fs::read_to_string(malformed_dir.join("Demo.ccset")).unwrap(), malformed, "the malformed sidecar changed");

    let mut plain = coppercraft_engine::session();
    plain.run("pcb.board.add", json!({"name": "Main"})).unwrap();

    let bare_dir = root.join("bare");
    std::fs::create_dir_all(&bare_dir).unwrap();
    let bare = "{\"format\":\"ccset 1\"}\n";
    std::fs::write(bare_dir.join("Demo.ccset"), bare).unwrap();
    let r = plain.run("export.kicad", json!({"dir": &bare_dir, "name": "Demo"})).unwrap();
    assert_eq!(r["removed"], json!(["Demo.ccset"]), "the bare canonical header-only sidecar was not removed: {r}");
    assert!(!bare_dir.join("Demo.ccset").exists(), "a bare canonical header-only sidecar stayed: {r}");
    assert!(r["warnings"].as_array().unwrap().is_empty(), "{r}");

    let untouched_dir = root.join("untouched");
    std::fs::create_dir_all(&untouched_dir).unwrap();
    let header_only = "{\"format\": \"ccset 1\", \"future\": {\"keep\": true}}\n\n";
    std::fs::write(untouched_dir.join("Demo.ccset"), header_only).unwrap();
    let r = plain.run("export.kicad", json!({"dir": &untouched_dir, "name": "Demo"})).unwrap();
    assert_eq!(std::fs::read_to_string(untouched_dir.join("Demo.ccset")).unwrap(), header_only, "a header-only formatted sidecar changed: {r}");
    assert!(r["warnings"].as_array().unwrap().is_empty(), "{r}");

    let formatted_dir = root.join("formatted");
    std::fs::create_dir_all(&formatted_dir).unwrap();
    let formatted = "{\"format\": \"ccset 1\", \"future\": [1, 2]}\n\n{\"on\": \"gone-uuid\", \"file\": \"Demo.kicad_pcb\", \"what\": \"mystery\", \"value\": {\"x\": 1}, \"note\": \"keep\"}\n";
    std::fs::write(formatted_dir.join("Demo.ccset"), formatted).unwrap();
    let r = plain.run("export.kicad", json!({"dir": &formatted_dir, "name": "Demo"})).unwrap();
    assert_eq!(std::fs::read_to_string(formatted_dir.join("Demo.ccset")).unwrap(), formatted, "an unchanged formatted sidecar changed: {r}");
    assert!(r["warnings"].as_array().unwrap().is_empty(), "{r}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn export_keeps_an_invalid_utf8_sidecar_byte_for_byte() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-invalid-utf8-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let out = root.join("kicad");
    std::fs::create_dir_all(&out).unwrap();
    let set = out.join("Demo.ccset");
    let bad: &[u8] = b"{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"Demo.kicad_pcb\",\"what\":\"mystery\",\"value\":\"\xff\"}\n";
    std::fs::write(&set, bad).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    let r = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("Demo.ccset") && warnings.contains("not text") && warnings.contains("kept verbatim") && warnings.contains("cannot be merged"), "{r}");
    assert_eq!(std::fs::read(&set).unwrap(), bad, "the invalid UTF-8 sidecar changed");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn native_kicad_refill_keeps_settings_and_edits() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("native_kicad_refill_keeps_settings_and_edits", "kicad-cli");
        return;
    };
    let root = temp_dir("sidecar-native");
    let from = small::project(&root);
    let board = from.with_extension("kicad_pcb");
    let set = from.with_extension("ccset");
    let store = root.join("store");
    let text = std::fs::read_to_string(&board).unwrap();
    let marker = "\t(embedded_fonts no)\n)";
    assert_eq!(text.matches(marker).count(), 1, "the small board changed shape");
    let obstacle = format!("\t(segment\n\t\t(start 104 104)\n\t\t(end 105 104)\n\t\t(width 0.25)\n\t\t(layer \"B.Cu\")\n\t\t(net \"/A\")\n\t\t(uuid \"{}\")\n\t)\n", small::uid(900));
    std::fs::write(&board, text.replace(marker, &format!("{obstacle}{marker}"))).unwrap();

    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(store.clone());
    s.run("project.import_kicad", json!({"path": &from})).unwrap();
    assert_original_link(&s, &from);

    let before_save = std::fs::read(&board).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    let first = s.run("project.save_kicad", json!({})).unwrap();
    assert_eq!(first["written"], json!(["small.ccset"]), "{first}");
    assert_eq!(first["settings"], json!(["small.kicad_pcb: impedance profiles 50R"]), "{first}");
    assert!(first["backup"].is_null(), "the first save replaced no file, so it has no backup: {first}");
    assert!(!store.exists(), "the first save replaced no file, so it made no backup folder: {first}");
    assert_eq!(std::fs::read(&board).unwrap(), before_save, "the profile save wrote the board: {first}");
    let first_set = concat!(
        "{\"format\":\"ccset 1\"}\n",
        "{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"impedance\",\"value\":[{\"name\":\"50R\",\"target\":50.0}]}\n",
    );
    assert_eq!(std::fs::read_to_string(&set).unwrap(), first_set);

    let held = std::fs::read(&set).unwrap();
    let fill_before = ground_fill(&board);
    assert!(!fill_before.is_empty(), "the fixture has no ground fill to change");
    let report = root.join("native-drc.txt");
    let out = run(&cli, &["pcb", "drc", "--refill-zones", "--save-board", "-o", report.to_str().unwrap(), board.to_str().unwrap()]);
    assert!(out.status.success(), "native KiCad refill failed: {}", out_text(&out));
    assert!(report.is_file(), "native KiCad wrote no DRC report: {}", out_text(&out));
    assert_ne!(std::fs::read(&board).unwrap(), before_save, "native KiCad --save-board left the board unchanged: {}", out_text(&out));
    let fill_after = ground_fill(&board);
    assert_ne!(fill_after, fill_before, "native KiCad refilled the zone to the same fill: {}", out_text(&out));
    assert_eq!(std::fs::read(&set).unwrap(), held, "native KiCad changed the .ccset sidecar");

    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(store.clone());
    s.run("project.import_kicad", json!({"path": &from})).unwrap();
    assert_original_link(&s, &from);
    let profiles: Vec<(&str, f64)> = s.project.boards[0].impedance.iter().map(|p| (p.name.as_str(), p.target)).collect();
    assert_eq!(profiles, [("50R", 50.0)], "reimport lost the impedance profile");

    let (item, x, wording) = s.project.boards[0].items.iter().find_map(|i| match &i.kind {
        Kind::Text(t) => Some((i.id.0, t.at.x, t.text.clone())),
        _ => None,
    }).unwrap_or_else(|| panic!("the board has no free text"));
    let before_third = std::fs::read(&board).unwrap();
    assert_eq!(ground_fill(&board), fill_after, "the board lost KiCad's refill before the next save");
    s.run("pcb.text.set", json!({"items": [{"in": "board", "board": 0, "id": item}], "x": x + 1_000_000})).unwrap();
    let third = s.run("project.save_kicad", json!({})).unwrap();
    assert_eq!(third["written"], json!(["small.kicad_pcb"]), "{third}");
    assert_eq!(third["settings"], json!(["small.kicad_pcb: impedance profiles 50R"]), "{third}");
    let backup = std::path::Path::new(third["backup"].as_str().unwrap_or_else(|| panic!("replacing the board made no backup: {third}")));
    let backups = std::fs::canonicalize(store.join(KICAD_BACKUPS)).unwrap();
    assert!(std::fs::canonicalize(backup).unwrap().starts_with(&backups), "the backup is not under {}: {third}", backups.display());
    assert_eq!(std::fs::read(backup.join("small.kicad_pcb")).unwrap(), before_third, "the backup does not hold the board bytes that were replaced: {third}");
    assert_eq!(ground_fill(&board), fill_after, "the third save overwrote KiCad's refill: {third}");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), first_set, "the third save changed the settings sidecar: {third}");

    let mut back = coppercraft_engine::session();
    back.altium_originals = Some(store.clone());
    back.run("project.import_kicad", json!({"path": &from})).unwrap();
    assert_original_link(&back, &from);
    let profiles: Vec<(&str, f64)> = back.project.boards[0].impedance.iter().map(|p| (p.name.as_str(), p.target)).collect();
    assert_eq!(profiles, [("50R", 50.0)], "reopen lost the impedance profile");
    let moved = back.project.boards[0].items.iter().find_map(|i| match &i.kind {
        Kind::Text(t) => Some((t.at.x, t.text.clone())),
        _ => None,
    }).unwrap_or_else(|| panic!("the reopened board has no free text"));
    assert_eq!(moved, (x + 1_000_000, wording), "reopen lost the third edit");
    assert_eq!(ground_fill(&board), fill_after, "reopen gave a board without KiCad's refill");
    let _ = std::fs::remove_dir_all(&root);
}
