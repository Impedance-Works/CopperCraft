//! A new KiCad export (not a save into the originals) writes the project, and the settings KiCad
//! has no place for travel in the `.ccset` sidecar so a reimport has the board's impedance profiles.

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

    let mut back = coppercraft_engine::session();
    let imported = back.run("project.import_kicad", json!({"path": out.join("Demo.kicad_pro")})).unwrap();
    assert_eq!(back.project.boards[0].impedance, wanted, "reimport lost the impedance profiles: {imported}");
    let _ = std::fs::remove_dir_all(&root);
}
