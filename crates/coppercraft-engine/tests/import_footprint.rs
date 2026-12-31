//! A part from Altium names its footprint, and CopperCraft may have another one of that name: the
//! design's own is used, and the built-in one only when it is chosen.

use coppercraft_engine::Session;
use coppercraft_model::{Origin, pcb, sch};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

/// A temporary folder, removed when the test ends.
struct Temp(std::path::PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("coppercraft-importfp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    /// The Altium project written here.
    fn altium(&self) -> std::path::PathBuf {
        std::fs::read_dir(self.0.join("altium")).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "PrjPcb")).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Q1 and Q2 of part MYFET, whose footprint SOT-23-3 has other pads than the built-in one, made
/// here, written for Altium and imported again. The board has Q1 only if `on_board`.
fn imported(dir: &Temp, on_board: bool) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "40mm"]}));
    run(&mut s, "project.save", json!({"path": dir.0.join("made/t.ccprj")}));
    run(&mut s, "part.new", json!({"id": "MYFET", "prefix": "Q"}));
    for i in 1..=3 {
        run(&mut s, "part.pin.add", json!({"part": "MYFET", "at": ["-300mil", format!("{}mil", -100 * i)], "side": "left", "name": format!("P{i}")}));
    }
    run(&mut s, "part.pad.array", json!({"part": "MYFET", "at": [0, 0], "count": 3, "pitch": ["2mm", 0], "size": ["1mm", "1mm"]}));
    run(&mut s, "part.set", json!({"part": "MYFET", "footprint": "SOT-23-3"}));
    run(&mut s, "part.save", json!({"part": "MYFET"}));
    let place = |s: &mut Session, d: &str, x: &str| run(s, "sch.place.part", json!({"sheet": 0, "part": "MYFET", "at": [x, "2000mil"], "designator": d}));
    place(&mut s, "Q1", "2000mil");
    if on_board {
        run(&mut s, "pcb.update_from_schematic", json!({}));
        run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "Q1", "at": ["10mm", "10mm"], "rotation": 30}));
    }
    place(&mut s, "Q2", "4000mil");
    run(&mut s, "export.altium", json!({"dir": dir.0.join("altium"), "new_files": true}));
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.import_altium", json!({"path": dir.altium()}));
    // These tests are for a design whose own part is not in the library (the case before the
    // import filled it): leave it out.
    s.library.parts.retain(|p| p.id != "MYFET");
    s.project_parts.retain(|p| p.id != "MYFET");
    s
}

fn pads(f: &pcb::Footprint) -> Vec<(String, i64, i64)> {
    let mut v: Vec<_> = f.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.at.x / 1000, p.at.y / 1000)) } else { None }).collect();
    v.sort();
    v
}

fn on_board<'a>(s: &'a Session, d: &str) -> &'a pcb::Component {
    s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap_or_else(|| panic!("{d} is not on the board"))
}

fn builtin() -> pcb::Footprint {
    coppercraft_parts::starter().iter().find(|p| p.footprint.name == "SOT-23-3").unwrap().footprint.clone()
}

#[test]
fn the_built_in_footprint_of_that_name_is_not_placed_unasked() {
    let dir = Temp::new("ours");
    let mut s = imported(&dir, false);
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!((&up["added"], &up["no_footprint"]), (&json!([]), &json!(["Q1", "Q2"])), "{up}");
    let need = &up["needs_footprint"][0];
    assert_eq!((&need["missing"], &need["same_name"]), (&json!("SOT-23-3"), &json!(true)), "{up}");
    let warned = up["warnings"].to_string();
    for part in ["Q1, Q2", "other pads", "sch.tools.footprint_manager.set", "library.import.altium"] { assert!(warned.contains(part), "{part}: {warned}") }
    let e = s.run("export.gerbers", json!({"dir": dir.0.join("g")})).unwrap_err().to_string();
    assert!(e.contains("Q1") && e.contains("other pads"), "{e}");
    // Chosen on purpose, it is placed.
    run(&mut s, "sch.tools.footprint_manager.set", json!({"designators": ["Q1"], "footprint": "SOT-23-3"}));
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!((&up["added"], &up["no_footprint"]), (&json!(["Q1"]), &json!(["Q2"])), "{up}");
    assert_eq!(pads(&on_board(&s, "Q1").footprint), pads(&builtin()));
}

#[test]
fn the_footprint_on_the_board_is_used() {
    let dir = Temp::new("board");
    let mut s = imported(&dir, true);
    let own = pads(&on_board(&s, "Q1").footprint);
    assert_ne!(own, pads(&builtin()));
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!((&up["added"], up.get("needs_footprint")), (&json!(["Q2"]), None), "{up}");
    let q2 = on_board(&s, "Q2");
    assert_eq!(pads(&q2.footprint), own);
    let texts: Vec<&str> = q2.footprint.items.iter().filter_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some(t.text.as_str()) } else { None }).collect();
    assert!(!texts.contains(&"Q1"), "{texts:?}");
    // Two on the board with other pads each: there is no telling which.
    run(&mut s, "edit.undo", json!({}));
    let mut other = on_board(&s, "Q1").clone();
    other.designator = "Q9".into();
    if let Some(pcb::Kind::Pad(p)) = other.footprint.items.iter_mut().map(|i| &mut i.kind).find(|k| matches!(k, pcb::Kind::Pad(_))) { p.at.x += 500_000 }
    s.project.boards[0].components.push(other.into());
    assert_eq!(coppercraft_engine::commands::needs::footprint(&s, "Q2"), None);
}

#[test]
fn the_footprint_of_the_projects_library_is_used() {
    let dir = Temp::new("library");
    let mut s = imported(&dir, true);
    let own = pads(&on_board(&s, "Q1").footprint);
    run(&mut s, "project.save", json!({"path": dir.0.join("in/t.ccprj")}));
    run(&mut s, "library.import.altium", json!({"files": dir.altium()}));
    // The sheet names a part that is in no library: only the footprint's name is left.
    for i in s.project.sheets.iter_mut().flat_map(|sheet| &mut sheet.items) {
        if let sch::Kind::Component(c) = &mut i.kind { c.lib_ref = "ELSEWHERE".into() }
    }
    s.project.boards[0].components.clear();
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(up["added"], json!(["Q1", "Q2"]), "{up}");
    assert_eq!(pads(&on_board(&s, "Q2").footprint), own);
    // Reloading takes it too, and does what it can: R1's is in no library but the built-in one.
    let mut r1 = on_board(&s, "Q1").clone();
    (r1.designator, r1.footprint.name) = ("R1".into(), "SOT-23-5".into());
    let kept = pads(&r1.footprint);
    s.project.boards[0].components.push(r1.into());
    for i in &mut s.project.boards[0].components[0].footprint.items {
        if let pcb::Kind::Pad(p) = &mut i.kind { p.at.x += 500_000 }
    }
    let r = run(&mut s, "pcb.tools.update_from_pcb_libraries", json!({"board": 0}));
    assert_eq!((&r["updated"], &r["missing"][0]["designator"]), (&json!(["Q1"]), &json!("R1")), "{r}");
    assert_eq!((pads(&on_board(&s, "Q1").footprint), pads(&on_board(&s, "R1").footprint)), (own, kept));
}

#[test]
fn updating_footprints_from_the_library_leaves_them_alone() {
    let dir = Temp::new("reload");
    let mut s = imported(&dir, true);
    let own = pads(&on_board(&s, "Q1").footprint);
    for id in ["pcb.tools.update_footprint_from_library", "pcb.tools.update_from_pcb_libraries", "pcb.tools.update_from_library"] {
        let v = if id.ends_with("update_from_library") { json!({"board": 0, "apply": true}) } else if id.ends_with("footprint_from_library") { json!({"board": 0, "designators": ["Q1"]}) } else { json!({"board": 0}) };
        let r = run(&mut s, id, v);
        assert_eq!(pads(&on_board(&s, "Q1").footprint), own, "{id}: {r}");
        assert!(r["warnings"].to_string().contains("other pads"), "{id}: {r}");
    }
    let e = coppercraft_engine::commands::libupdate::part_to_edit(&s, 0, "Q1").unwrap_err().to_string();
    assert!(e.contains("it came from an import"), "{e}");
    // The built-in one, chosen for it on purpose, is given.
    let id = coppercraft_parts::starter().iter().find(|p| p.footprint.name == "SOT-23-3").unwrap().id.clone();
    run(&mut s, "pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["Q1"], "part": id}));
    assert_eq!(pads(&on_board(&s, "Q1").footprint), pads(&builtin()));
}

/// A sheet part with the name of a built-in part could have been linked to it: it is placed, and said.
#[test]
fn a_part_with_the_name_of_a_built_in_one_is_placed_with_a_warning() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    for (d, x) in [("R1", "2000mil"), ("R2", "3000mil")] { run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "2000mil"], "designator": d})); }
    let first = s.project.sheets[0].items.iter_mut().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R1")).unwrap();
    first.origin = Some(Origin { file: "Main.SchDoc".into(), stream: String::new(), index: 0 });
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(up["added"], json!(["R1", "R2"]), "{up}");
    let warned: Vec<&str> = up["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("other pads")).collect();
    assert!(warned.len() == 1 && warned[0].contains("R1") && !warned[0].contains("R2"), "{up}");
    // Said when it is placed, not on each update after that.
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(!up["warnings"].to_string().contains("other pads"), "{up}");
}
