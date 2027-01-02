//! Fab files of a board with connections still to route are made, and say which nets are open.

use serde_json::json;

#[test]
fn fab_exports_say_which_nets_are_open_and_still_make_the_files() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
    let dir = std::env::temp_dir().join(format!("cc-open-nets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let exports = [
        ("export.gerbers", json!({"dir": dir.join("g")})),
        ("export.nc_drill", json!({"dir": dir.join("d")})),
        ("export.ipc2581", json!({"path": dir.join("t.xml")})),
        ("outjob.run", json!({"dir": dir.join("job"), "export_anyway": true})),
    ];
    let said = |r: &serde_json::Value| r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("not fully connected")).map(str::to_string).collect::<Vec<_>>();
    for (cmd, args) in &exports {
        assert!(said(&s.run(cmd, args.clone()).unwrap()).is_empty(), "{cmd}: a routed board");
    }
    std::fs::remove_dir_all(&dir).unwrap();

    let b = &mut s.project.boards[0];
    b.items.retain(|i| !matches!(i.kind, coppercraft_model::pcb::Kind::Track { .. }));
    let mut open: Vec<_> = coppercraft_drc::ratsnest(b).iter().map(|r| r.net).collect();
    open.dedup();
    assert!(!open.is_empty());
    let name = b.net_name(open[0]).unwrap().to_string();
    for (cmd, args) in &exports {
        let w = said(&s.run(cmd, args.clone()).unwrap());
        assert_eq!(w.len(), 1, "{cmd}: {w:?}");
        assert!(w[0].starts_with(&format!("{} net(s)", open.len())) && w[0].contains(&name) && w[0].contains("pcb.drc"), "{cmd}: {}", w[0]);
    }
    assert!(dir.join("g").read_dir().unwrap().count() > 5 && dir.join("t.xml").exists());
    std::fs::remove_dir_all(&dir).ok();
}

fn overlapping_pads(net2: &str) -> coppercraft_engine::Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["10mm", "10mm"]})).unwrap();
    for (name, net) in [("1", "A"), ("2", net2)] {
        s.run("pcb.place.pad", json!({"board": 0, "at": ["5mm", "5mm"], "size": ["1mm", "1mm"], "shape": "round", "name": name, "net": net})).unwrap();
    }
    s
}

/// The object name a `pcb.drc` item is written as, as the check and the fab warning both name it.
fn item_key(v: &serde_json::Value) -> String {
    if let Some(p) = v.get("pad") {
        format!("{}.{}", p["designator"].as_str().unwrap(), p["pad"].as_str().unwrap())
    } else if let Some(p) = v.get("part") {
        format!("{} item {}", p["designator"].as_str().unwrap(), p["id"])
    } else {
        format!("item {}", v["item"])
    }
}

#[test]
fn fab_exports_name_short_circuits_first_and_name_the_same_pairs_as_pcb_drc() {
    let mut s = overlapping_pads("B");
    let dir = std::env::temp_dir().join(format!("cc-shorts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let short = drc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "short").expect("pcb.drc finds the short circuits").clone();
    let pairs: Vec<String> = short["items"].as_array().unwrap().iter().map(item_key).collect();
    let exports = [
        ("export.gerbers", json!({"dir": dir.join("g")})),
        ("export.ipc2581", json!({"path": dir.join("t.xml")})),
        ("outjob.run", json!({"dir": dir.join("job"), "only": "Fabrication"})),
    ];
    for (cmd, args) in &exports {
        let r = s.run(cmd, args.clone()).unwrap();
        let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        let w = warnings.iter().copied().find(|w| w.contains("short circuit")).unwrap_or_else(|| panic!("{cmd}: {warnings:?}"));
        assert_eq!(warnings[0], w, "{cmd}: the short circuit warning comes first: {warnings:?}");
        assert!(w.starts_with("1 short circuit: ") && w.contains("A") && w.contains("B"), "{cmd}: {w}");
        assert!(pairs.iter().all(|p| w.contains(p)), "{cmd}: {w} names {pairs:?}");
        assert!(w.ends_with("A board made from these files has those nets joined: run the board check, fix them, then make the files again"), "{cmd}: {w}");
    }
    assert!(dir.join("g").read_dir().unwrap().count() > 5 && dir.join("t.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_waived_short_is_not_named_in_fab_exports() {
    let mut s = overlapping_pads("B");
    let dir = std::env::temp_dir().join(format!("cc-shorts-waived-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let hit = drc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "short").expect("a short").clone();
    s.run("pcb.drc.waive", json!({"board": 0, "violation": hit, "reason": "meant"})).unwrap();
    for (cmd, args) in [
        ("export.gerbers", json!({"dir": dir.join("g")})),
        ("export.ipc2581", json!({"path": dir.join("t.xml")})),
        ("outjob.run", json!({"dir": dir.join("job"), "only": "Fabrication"})),
    ] {
        let r = s.run(cmd, args).unwrap();
        assert!(!r["warnings"].to_string().contains("short circuit"), "{cmd}: {r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_clean_board_has_no_short_circuit_warning() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["10mm", "10mm"]})).unwrap();
    for (name, x) in [("1", "3mm"), ("2", "7mm")] {
        s.run("pcb.place.pad", json!({"board": 0, "at": [x, "5mm"], "size": ["1mm", "1mm"], "shape": "round", "name": name, "net": "A"})).unwrap();
    }
    let dir = std::env::temp_dir().join(format!("cc-shorts-clean-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let r = s.run("export.gerbers", json!({"dir": dir})).unwrap();
    assert!(!r["warnings"].to_string().contains("short circuit"), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}
