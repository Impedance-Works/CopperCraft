//! The built-in SOT-23, SOIC, diode and inductor parts (and more) got the pads their manufacturers
//! print. A part placed now has them. A board made before keeps the pads it has through open, save and Update PCB, until it is updated from the
//! library, which says first what would change.

use coppercraft_engine::Session;
use coppercraft_model::{pcb::{Footprint, Kind}, sch};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Part, designator, and its former pads.
const OLD: [(&str, &str, Former); 11] = [
    ("SOT23-NPN", "Q1", Former::Sot23(3)),
    ("AO3400A", "Q2", Former::Sot23(3)),
    ("AP2112K-3.3TRG1", "U1", Former::Sot23(5)),
    ("USBLC6-2SC6", "D1", Former::Sot23(6)),
    ("W25Q16JVSNIQ", "U2", Former::Rows(2_475_000, (1_950_000, 600_000))),
    ("TSSOP-20", "U3", Former::Rows(2_862_500, (1_475_000, 400_000))),
    ("MSOP-10", "U4", Former::Rows(2_100_000, (1_500_000, 350_000))),
    ("SOT-363", "U5", Former::Rows(837_500, (1_025_000, 350_000))),
    ("SS34", "D2", Former::Rows(3_400_000, (2_500_000, 3_300_000))),
    ("D-SMA", "D3", Former::Rows(2_000_000, (2_500_000, 1_800_000))),
    ("IND-6x6", "L1", Former::Rows(2_350_000, (1_600_000, 5_700_000))),
];

#[derive(Clone, Copy)]
enum Former {
    /// Worked out from the lead sizes, for this many pins.
    Sot23(usize),
    /// Two rows this far either side of the middle, and the pad size.
    Rows(i64, (i64, i64)),
}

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

fn former_sot23(pins: usize) -> Footprint {
    let mut f = coppercraft_parts::ipc::generate("sot23", &json!({"pins": pins})).unwrap().0;
    f.name = format!("SOT-23-{pins}");
    f
}

/// The footprint `part` had.
fn former(part: &str) -> Footprint {
    let (x, size) = match OLD.iter().find(|o| o.0 == part).unwrap().2 {
        Former::Sot23(pins) => return former_sot23(pins),
        Former::Rows(x, size) => (x, size),
    };
    let mut f = built_in(part).footprint.clone();
    for i in &mut f.items {
        if let Kind::Pad(p) = &mut i.kind {
            p.at.x = x * p.at.x.signum();
            (p.size.x, p.size.y) = size;
        }
    }
    f
}

fn built_in(id: &str) -> &'static coppercraft_parts::Part {
    coppercraft_parts::starter().iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no part {id}"))
}

type Pad = (String, i64, i64, i64, i64);

fn pads(f: &Footprint) -> Vec<Pad> {
    let mut v: Vec<_> = f.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.at.x, p.at.y, p.size.x, p.size.y)) } else { None }).collect();
    v.sort();
    v
}

fn library(id: &str) -> Vec<Pad> {
    pads(&built_in(id).footprint)
}

fn placed(s: &Session, d: &str) -> Vec<Pad> {
    pads(&s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap_or_else(|| panic!("{d} is not on the board")).footprint)
}

fn place(s: &mut Session, part: &str, d: &str, i: usize) {
    run(s, "sch.place.part", json!({"sheet": 0, "part": part, "at": [format!("{}mil", 2000 * i), "2000mil"], "designator": d}));
}

fn put(s: &mut Session, d: &str, i: usize) {
    run(s, "pcb.component.place", json!({"board": 0, "designator": d, "at": [format!("{}mm", 12 * (i + 1)), "10mm"]}));
}

/// Gives component `d` the former pads of `part` on the board and the former name on the sheet.
fn make_old(s: &mut Session, d: &str, part: &str) {
    let old = former(part);
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == d).unwrap();
    let nets: Vec<_> = c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.net)) } else { None }).collect();
    c.footprint = old.clone();
    for i in &mut c.footprint.items {
        if let Kind::Pad(p) = &mut i.kind {
            p.net = nets.iter().find(|n| n.0 == p.name).unwrap().1;
        }
    }
    let c = s.project.sheets[0].items.iter_mut().find_map(|i| if let sch::Kind::Component(c) = &mut i.kind { (c.designator == d).then_some(c) } else { None }).unwrap();
    c.footprints = vec![old.name.clone()];
    // The name a chosen footprint had, when one was chosen.
    c.params.iter_mut().filter(|p| p.name == "_FootprintName").for_each(|p| p.value.clone_from(&old.name));
}

/// A saved design as it was made before: the former pads on the board, the former name on the sheet.
fn old_design(dir: &Temp) -> PathBuf {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for (i, (part, d, _)) in OLD.iter().enumerate() {
        place(&mut s, part, d, i);
    }
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["160mm", "30mm"]}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for (i, (part, d, _)) in OLD.iter().enumerate() {
        put(&mut s, d, i);
        make_old(&mut s, d, part);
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
        assert_ne!(on, pads(&former_sot23(on.len())), "{id} still has the worked out pads");
    }
}

#[test]
fn a_board_made_before_keeps_its_pads_until_it_is_updated_from_the_library() {
    let dir = Temp::new("keep");
    let path = old_design(&dir);
    let saved = files(&dir.0);
    let kept = |s: &Session, when: &str| {
        for (part, d, _) in OLD {
            assert_ne!(placed(s, d), library(part), "{part} after {when}");
            assert_eq!(placed(s, d), pads(&former(part)), "{part} after {when}");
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
    place(&mut s, "AO3400A", "Q9", OLD.len());
    place(&mut s, "BSS138", "Q10", OLD.len() + 1);
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(up["warnings"], json!([]), "{up}");
    kept(&s, "a new part");
    assert_eq!((placed(&s, "Q9"), placed(&s, "Q10")), (library("AO3400A"), library("BSS138")));

    // Asked what the library would change, it says so for each, and changes nothing.
    let p = run(&mut s, "pcb.tools.update_from_library", json!({}));
    assert_eq!((&p["applied"], &p["count"], &p["up_to_date"], &p["missing"]), (&json!(false), &json!(OLD.len()), &json!(2), &json!([])), "{p}");
    for (part, d, _) in OLD {
        let c = p["changes"].as_array().unwrap().iter().find(|c| c["designator"] == d).unwrap_or_else(|| panic!("{d}: {p}"));
        assert_eq!(c["pads_changed"].as_array().unwrap().len(), library(part).len(), "{c}");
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
    assert_eq!((&p["count"], &p["up_to_date"], &p["missing"]), (&json!(0), &json!(OLD.len() + 2), &json!([])), "{p}");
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
    make_old(&mut s, "Q1", "AO3400A");
    let q1 = json!({"designators": ["Q1"]});
    let p = run(&mut s, "pcb.tools.update_from_library", q1.clone());
    assert_eq!((&p["count"], &p["missing"]), (&json!(1), &json!([])), "{p}");
    assert_eq!(placed(&s, "Q1"), pads(&former("AO3400A")));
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
    place(&mut s, "SOT23-NPN", "Q9", OLD.len());
    run(&mut s, "pcb.update_from_schematic", json!({}));
    put(&mut s, "Q9", OLD.len());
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

/// The JST SH pads were always the ones JST prints, and the part now says so. A project that kept
/// the part with the former note has the same part: nothing is listed as changed, and its files
/// stay as they are.
#[test]
fn a_part_saved_with_another_note_of_its_check_is_not_shown_as_changed() {
    let dir = Temp::new("note");
    let id = coppercraft_parts::starter().iter().find(|p| p.footprint.name.starts_with("JST_SH_SM")).unwrap().id.clone();
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    place(&mut s, &id, "J1", 1);
    let path = dir.0.join("d.ccprj");
    run(&mut s, "project.save", json!({"path": path}));
    let own = dir.0.join("d.cclib");
    let mut parts = coppercraft_parts::cclib::load(&own).unwrap();
    let p = parts.iter_mut().find(|p| p.id == id).unwrap();
    assert!(p.checked_against.starts_with("JST"), "{}", p.checked_against);
    p.checked_against = format!("another library, footprint {}", p.footprint.name);
    p.footprint_source = None;
    assert!(coppercraft_parts::is_builtin(p));
    coppercraft_parts::cclib::save(&own, &parts).unwrap();
    let saved = files(&dir.0);

    let mut s = open(&path);
    assert!(!s.project_parts.contains(&id), "it is the built-in part still");
    assert_eq!(s.library.get(&id), Some(built_in(&id)));
    let r = run(&mut s, "library.update_from", json!({"library": own}));
    assert_eq!(r["changed"], json!([]), "{r}");
    run(&mut s, "project.save", json!({}));
    assert_eq!(files(&dir.0), saved, "saving again writes the same files");
    // A real change is one still.
    parts.iter_mut().find(|p| p.id == id).unwrap().description.push_str(", ours");
    assert!(!parts.iter().filter(|p| p.id == id).any(coppercraft_parts::is_builtin));
    coppercraft_parts::cclib::save(&own, &parts).unwrap();
    assert!(open(&path).project_parts.contains(&id));
}
