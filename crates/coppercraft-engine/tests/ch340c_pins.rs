//! CH340C pins 7 and 8 had the names of the crystal pins of the CH340G, T and R. WCH's datasheet gives
//! NC and OUT# for the C. A sheet made before keeps its symbol through open, save and Update PCB,
//! until it is updated from the library, and its wires stay on through that.

use coppercraft_engine::Session;
use coppercraft_model::sch::{self, Pin, PinType};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let d = std::env::temp_dir().join(format!("cc-ch340c-{name}-{}", std::process::id()));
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

fn pins(s: &mut Session) -> &mut Vec<Pin> {
    let find = |i: &mut sch::Item| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "U1");
    let i = s.project.sheets[0].items.iter_mut().find_map(|i| find(i).then_some(i)).unwrap();
    let sch::Kind::Component(c) = &mut i.kind else { unreachable!() };
    &mut c.symbol.pins
}

/// Name and type of pins 7 and 8.
fn two(s: &mut Session) -> Vec<(String, PinType)> {
    ["7", "8"].iter().map(|n| pins(s).iter().find(|p| p.number == *n).map(|p| (p.name.clone(), p.electrical)).unwrap()).collect()
}

fn old() -> Vec<(String, PinType)> {
    vec![("XI".into(), PinType::Passive), ("XO".into(), PinType::Passive)]
}

fn new() -> Vec<(String, PinType)> {
    vec![("NC".into(), PinType::Passive), ("~OUT".into(), PinType::Output)]
}

/// The sheet and board nets of U1 by pin.
fn nets(s: &mut Session) -> Value {
    run(s, "design.netlist", json!({}))
}

fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() { v.extend(files(&e)) } else { v.push((e.clone(), std::fs::read(&e).unwrap())) }
    }
    v.sort();
    v
}

/// A saved design with the former names, and pin 8 wired to a resistor.
fn old_design(dir: &Temp) -> PathBuf {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "CH340C", "at": ["4000mil", "4000mil"], "designator": "U1"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "4000mil"], "designator": "R1"}));
    assert_eq!(two(&mut s), new());
    for (n, (name, kind)) in ["7", "8"].iter().zip(old()) {
        let p = pins(&mut s).iter_mut().find(|p| p.number == *n).unwrap();
        (p.name, p.electrical) = (name, kind);
    }
    run(&mut s, "sch.connect", json!({"from": "U1.8", "to": "R1.1"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    let path = dir.0.join("d.ccprj");
    run(&mut s, "project.save", json!({"path": path}));
    path
}

fn open(path: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.open", json!({"path": path}));
    s
}

#[test]
fn an_old_ch340c_keeps_its_symbol_through_open_and_save() {
    let dir = Temp::new("save");
    let path = old_design(&dir);
    let saved = files(&dir.0);
    let mut s = open(&path);
    assert_eq!(two(&mut s), old());
    run(&mut s, "project.save", json!({}));
    assert_eq!(files(&dir.0), saved, "saving again writes the same files");
}

#[test]
fn an_old_ch340c_keeps_its_symbol_through_update_pcb() {
    let dir = Temp::new("pcb");
    let mut s = open(&old_design(&dir));
    let before = s.project.clone();
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!((&up["added"], &up["warnings"]), (&json!([]), &json!([])), "{up}");
    assert_eq!(s.project.sheets, before.sheets);
    assert_eq!(two(&mut s), old());
    // The footprint did not change, so the board has nothing to take from the library.
    let p = run(&mut s, "pcb.tools.update_from_library", json!({}));
    assert_eq!(p["count"], 0, "{p}");
}

#[test]
fn a_library_update_names_the_two_pins_then_renames_them_and_keeps_the_wire() {
    let dir = Temp::new("library");
    let path = old_design(&dir);
    let mut s = open(&path);
    let wired = nets(&mut s);
    assert!(wired.to_string().contains("U1"), "{wired}");
    let p = run(&mut s, "library.update_symbols", json!({}));
    assert_eq!((&p["applied"], &p["count"]), (&json!(false), &json!(1)), "{p}");
    let c = &p["changes"][0];
    assert_eq!((&c["pins_added"], &c["pins_removed"]), (&json!([]), &json!([])), "{p}");
    assert_eq!(c["pins_changed"], json!([
        {"pin": "7", "changes": ["name XI -> NC"]},
        {"pin": "8", "changes": ["name XO -> ~OUT", "type Passive -> Output"]},
    ]), "{p}");
    assert_eq!(two(&mut s), old(), "a preview changes nothing");

    run(&mut s, "library.update_symbols", json!({"apply": true}));
    assert_eq!(two(&mut s), new());
    assert_eq!(nets(&mut s), wired, "the wire on pin 8 stays on");
    run(&mut s, "project.save", json!({}));
    let mut s = open(&path);
    assert_eq!(two(&mut s), new());
    assert_eq!(run(&mut s, "library.update_symbols", json!({}))["count"], 0);
}
