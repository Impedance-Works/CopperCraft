//! The built-in SOT-23 parts got their manufacturers' pads. A part placed now has them. A board made
//! before keeps the pads it has through open, save and Update PCB, until it is updated from the
//! library, which says first what would change.

use coppercraft_engine::Session;
use coppercraft_model::{pcb::{Footprint, Kind}, sch};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Part, designator, pin count.
const OLD: [(&str, &str, usize); 4] = [("SOT23-NPN", "Q1", 3), ("AO3400A", "Q2", 3), ("AP2112K-3.3TRG1", "U1", 5), ("USBLC6-2SC6", "D1", 6)];

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let d = std::env::temp_dir().join(format!("cc-sot23-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Temp(d)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

/// The footprint these parts had: pads worked out from the lead sizes.
fn former(pins: usize) -> Footprint {
    let mut f = coppercraft_parts::ipc::generate("sot23", &json!({"pins": pins})).unwrap().0;
    f.name = format!("SOT-23-{pins}");
    f
}

type Pad = (String, i64, i64, i64, i64);

fn pads(f: &Footprint) -> Vec<Pad> {
    let mut v: Vec<_> = f.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.at.x, p.at.y, p.size.x, p.size.y)) } else { None }).collect();
    v.sort();
    v
}

fn library(id: &str) -> Vec<Pad> {
    pads(&coppercraft_parts::starter().iter().find(|p| p.id == id).unwrap().footprint)
}

fn placed(s: &Session, d: &str) -> Vec<Pad> {
    pads(&s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap_or_else(|| panic!("{d} is not on the board")).footprint)
}

fn place(s: &mut Session, part: &str, d: &str, i: usize) {
    run(s, "sch.place.part", json!({"sheet": 0, "part": part, "at": [format!("{}mil", 2000 * i), "2000mil"], "designator": d}));
}

fn put(s: &mut Session, d: &str, i: usize) {
    run(s, "pcb.component.place", json!({"board": 0, "designator": d, "at": [format!("{}mm", 8 * (i + 1)), "10mm"]}));
}

/// Gives component `d` the former pads on the board and the former name on the sheet.
fn make_old(s: &mut Session, d: &str, pins: usize) {
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == d).unwrap();
    let nets: Vec<_> = c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.net)) } else { None }).collect();
    c.footprint = former(pins);
    for i in &mut c.footprint.items {
        if let Kind::Pad(p) = &mut i.kind {
            p.net = nets.iter().find(|n| n.0 == p.name).unwrap().1;
        }
    }
    let c = s.project.sheets[0].items.iter_mut().find_map(|i| if let sch::Kind::Component(c) = &mut i.kind { (c.designator == d).then_some(c) } else { None }).unwrap();
    c.footprints = vec![format!("SOT-23-{pins}")];
    // The name a chosen footprint had, when one was chosen.
    c.params.iter_mut().filter(|p| p.name == "_FootprintName").for_each(|p| p.value = format!("SOT-23-{pins}"));
}

/// A saved design as it was made before: the former pads on the board, the former name on the sheet.
fn old_design(dir: &Temp) -> PathBuf {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for (i, (part, d, _)) in OLD.iter().enumerate() {
        place(&mut s, part, d, i);
    }
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for (i, (_, d, pins)) in OLD.iter().enumerate() {
        put(&mut s, d, i);
        make_old(&mut s, d, *pins);
    }
    let path = dir.0.join("d.ccprj");
    run(&mut s, "project.save", json!({"path": path}));
    path
}

fn open(path: &PathBuf) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.open", json!({"path": path}));
    s
}

fn files(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() { v.extend(files(&e)) } else { v.push((e.clone(), std::fs::read(&e).unwrap())) }
    }
    v.sort();
    v
}

#[test]
fn every_old_id_placed_now_gets_the_manufacturers_pads() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    let ids: Vec<String> = coppercraft_parts::starter().iter().filter(|p| p.footprint.name.starts_with("SOT-23-")).map(|p| p.id.clone()).collect();
    assert!(ids.len() >= 14, "{ids:?}");
    for (i, id) in ids.iter().enumerate() {
        place(&mut s, id, &format!("U{}", i + 1), i);
    }
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for (i, id) in ids.iter().enumerate() {
        let on = placed(&s, &format!("U{}", i + 1));
        assert_eq!(on, library(id), "{id}");
        assert_ne!(on, pads(&former(on.len())), "{id} still has the worked out pads");
    }
}

#[test]
fn a_board_made_before_keeps_its_pads_until_it_is_updated_from_the_library() {
    let dir = Temp::new("keep");
    let path = old_design(&dir);
    let saved = files(&dir.0);
    let kept = |s: &Session, when: &str| {
        for (part, d, pins) in OLD {
            assert_eq!(placed(s, d), pads(&former(pins)), "{part} after {when}");
        }
    };
    let mut s = open(&path);
    kept(&s, "open");
    run(&mut s, "project.save", json!({}));
    assert_eq!(files(&dir.0), saved, "saving again writes the same files");

    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    kept(&s, "Update PCB");
    assert_eq!((&up["added"], &up["warnings"]), (&json!([]), &json!([])), "{up}");
    // A new one beside the old ones gets the new pads, and the old ones stay.
    place(&mut s, "AO3400A", "Q9", 6);
    place(&mut s, "BSS138", "Q10", 7);
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(up["warnings"], json!([]), "{up}");
    kept(&s, "a new part");
    assert_eq!((placed(&s, "Q9"), placed(&s, "Q10")), (library("AO3400A"), library("BSS138")));

    // Asked what the library would change, it says so for each, and changes nothing.
    let p = run(&mut s, "pcb.tools.update_from_library", json!({}));
    assert_eq!((&p["applied"], &p["count"], &p["up_to_date"], &p["missing"]), (&json!(false), &json!(4), &json!(2), &json!([])), "{p}");
    for (_, d, pins) in OLD {
        let c = p["changes"].as_array().unwrap().iter().find(|c| c["designator"] == d).unwrap_or_else(|| panic!("{d}: {p}"));
        assert_eq!(c["pads_changed"].as_array().unwrap().len(), pins, "{c}");
        assert!(c["pads_changed"][0]["changes"].as_array().is_some_and(|w| !w.is_empty()), "{c}");
    }
    kept(&s, "the preview");

    let a = run(&mut s, "pcb.tools.update_from_library", json!({"apply": true}));
    assert_eq!(a["applied"], true, "{a}");
    let updated = |s: &Session| for (part, d, _) in OLD { assert_eq!(placed(s, d), library(part), "{part} updated") };
    updated(&s);
    // Then all is up to date, here and after the next save and Update PCB.
    run(&mut s, "project.save", json!({}));
    let mut s = open(&path);
    updated(&s);
    let p = run(&mut s, "pcb.tools.update_from_library", json!({}));
    assert_eq!((&p["count"], &p["up_to_date"], &p["missing"]), (&json!(0), &json!(6), &json!([])), "{p}");
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(up["warnings"], json!([]), "{up}");
    updated(&s);
}

/// A footprint chosen from another part before that part got its own pads is found under both names.
#[test]
fn a_footprint_chosen_from_an_old_part_updates_from_that_part() {
    let dir = Temp::new("chosen");
    let mut s = open(&old_design(&dir));
    run(&mut s, "sch.tools.footprint_manager.set", json!({"designators": ["Q1"], "footprint": "AO3400A"}));
    make_old(&mut s, "Q1", 3);
    let q1 = json!({"designators": ["Q1"]});
    let p = run(&mut s, "pcb.tools.update_from_library", q1.clone());
    assert_eq!((&p["count"], &p["missing"]), (&json!(1), &json!([])), "{p}");
    assert_eq!(placed(&s, "Q1"), pads(&former(3)));
    run(&mut s, "pcb.tools.update_from_library", json!({"designators": ["Q1"], "apply": true}));
    assert_eq!(placed(&s, "Q1"), library("AO3400A"));
    let p = run(&mut s, "pcb.tools.update_from_library", q1);
    assert_eq!((&p["count"], &p["up_to_date"], &p["missing"]), (&json!(0), &json!(1), &json!([])), "{p}");
}

/// The former footprint and the new one share a name. Written for another tool and read again,
/// each part keeps the pads it has.
#[test]
fn old_and_new_pads_under_one_name_survive_an_export() {
    let dir = Temp::new("export");
    let path = old_design(&dir);
    let mut s = open(&path);
    place(&mut s, "SOT23-NPN", "Q9", 6);
    run(&mut s, "pcb.update_from_schematic", json!({}));
    put(&mut s, "Q9", 5);
    let (old, new) = (placed(&s, "Q1"), placed(&s, "Q9"));
    assert_ne!(old, new);
    let sizes = |v: &[Pad]| v.iter().map(|p| (p.0.clone(), p.3, p.4)).collect::<Vec<_>>();
    let find = |dir: PathBuf, ext: &str| files(&dir).into_iter().map(|f| f.0).find(|p| p.extension().is_some_and(|e| e == ext)).unwrap_or_else(|| panic!("no {ext}"));
    run(&mut s, "export.altium", json!({"dir": dir.0.join("altium"), "new_files": true}));
    run(&mut s, "export.kicad", json!({"dir": dir.0.join("kicad")}));
    for (id, file) in [("project.import_altium", find(dir.0.join("altium"), "PrjPcb")), ("project.import_kicad", find(dir.0.join("kicad"), "kicad_pro"))] {
        let mut back = coppercraft_engine::session();
        run(&mut back, id, json!({"path": file}));
        for (d, want) in [("Q1", &old), ("Q9", &new)] {
            let got = sizes(&placed(&back, d));
            assert!(got.len() == want.len() && got.iter().zip(sizes(want)).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 300 && (a.2 - b.2).abs() < 300), "{id} {d}: {got:?}, not {:?}", sizes(want));
        }
    }
}
