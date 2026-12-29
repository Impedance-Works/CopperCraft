//! A new KiCad export (not a save into the originals) writes the project, and the settings KiCad
//! has no place for travel in the `.ccset` sidecar so a reimport has the board's impedance profiles.

use coppercraft_kicad::save::Extra;
use serde_json::json;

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
fn export_refuses_an_unsupported_sidecar_before_writing_anything() {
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
    let e = s.run("export.kicad", json!({"dir": &out, "name": "Demo"})).unwrap_err().to_string();
    assert!(e.contains("Demo.ccset") && e.contains("newer CopperCraft") && e.contains("nothing was written"), "{e}");
    assert_eq!(std::fs::read_to_string(&set).unwrap(), bad, "the refused sidecar changed");
    let names: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["Demo.ccset".to_string()], "the export wrote files before refusing the sidecar: {names:?}");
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
    let names: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["Demo.ccset".to_string()], "the export wrote files before refusing the sidecar: {names:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn write_project_refuses_linked_and_unsupported_sidecars_before_writing() {
    let root = std::env::temp_dir().join(format!("coppercraft-kicad-sidecar-direct-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();

    let bad_dir = root.join("unsupported");
    std::fs::create_dir_all(&bad_dir).unwrap();
    let bad = "{\"format\":\"ccset 2\"}\n";
    std::fs::write(bad_dir.join("Demo.ccset"), bad).unwrap();
    let e = coppercraft_kicad::write_project(&s.project, &bad_dir, "Demo").unwrap_err().to_string();
    assert!(e.contains("Demo.ccset") && e.contains("newer CopperCraft") && e.contains("nothing was written"), "{e}");
    assert_eq!(std::fs::read_to_string(bad_dir.join("Demo.ccset")).unwrap(), bad);
    let names: Vec<String> = std::fs::read_dir(&bad_dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["Demo.ccset".to_string()], "write_project wrote files before refusing the sidecar: {names:?}");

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
        let names: Vec<String> = std::fs::read_dir(&linked_dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["Demo.ccset".to_string()], "write_project wrote files before refusing the sidecar: {names:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
