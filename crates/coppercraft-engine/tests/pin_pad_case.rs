//! A pin and a pad whose names differ only in capitals (pin a5, pad A5) are one connection.

use coppercraft_engine::Session;
use coppercraft_model::{pcb, sch};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

/// R1 (1 on IN, 2 on MID) and R2 (1 on MID, 2 on OUT), on the sheet and on the board.
fn board() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for (d, x) in [("R1", 2000), ("R2", 3000)] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), "2000mil"], "designator": d, "value": "10k"}));
    }
    for (net, from, to) in [("IN", 1400, 1800), ("MID", 2200, 2800), ("OUT", 3200, 3600)] {
        run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [[format!("{from}mil"), "2000mil"], [format!("{to}mil"), "2000mil"]]}));
        run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": [format!("{}mil", from + 100), "2000mil"], "text": net}));
    }
    run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    s
}

/// Rename R1's pins 1 and 2 on the sheet, and its pads on the board.
fn rename(s: &mut Session, pins: [&str; 2], pads: [&str; 2]) {
    let to = |n: &str, names: [&str; 2]| names[usize::from(n == "2")].to_string();
    for item in s.project.sheets.iter_mut().flat_map(|sheet| &mut sheet.items) {
        if let sch::Kind::Component(c) = &mut item.kind && c.designator == "R1" {
            for p in &mut c.symbol.pins { p.number = to(&p.number, pins) }
        }
    }
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
    for item in &mut c.footprint.items {
        if let pcb::Kind::Pad(p) = &mut item.kind { p.name = to(&p.name, pads) }
    }
}

/// R1's pads with the net each is on.
fn nets(s: &Session) -> Vec<(String, Option<String>)> {
    let b = &s.project.boards[0];
    let c = b.components.iter().find(|c| c.designator == "R1").unwrap();
    c.footprint.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) => Some((p.name.clone(), p.net.and_then(|n| b.net_name(n)).map(str::to_string))),
        _ => None,
    }).collect()
}

fn mismatches(s: &mut Session) -> Vec<String> {
    let v = run(s, "design.check", json!({}));
    let c = v["checks"].as_array().unwrap().iter().find(|c| c["name"] == "board_matches_schematic").unwrap();
    c["details"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect()
}

fn on(pads: [(&str, Option<&str>); 2]) -> Vec<(String, Option<String>)> {
    pads.map(|(p, n)| (p.to_string(), n.map(str::to_string))).to_vec()
}

#[test]
fn an_update_keeps_the_nets_of_pads_that_differ_in_capitals() {
    let mut s = board();
    rename(&mut s, ["a5", "b5"], ["A5", "B5"]);
    let good = on([("A5", Some("IN")), ("B5", Some("MID"))]);
    assert_eq!(nets(&s), good);
    let mut checked = board();
    rename(&mut checked, ["a5", "b5"], ["A5", "B5"]);
    let r = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(nets(&s), good, "{r}");
    assert_eq!(mismatches(&mut checked), Vec::<String>::new());
}

#[test]
fn a_pad_on_a_wrong_net_is_still_found_and_put_right() {
    let mut s = board();
    rename(&mut s, ["a5", "b5"], ["B5", "A5"]);
    let d = mismatches(&mut s);
    assert!(d.len() == 2 && d.iter().any(|d| d == "Pad R1-A5 is on MID on the board but IN in the schematic"), "{d:?}");
    run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(nets(&s), on([("B5", Some("MID")), ("A5", Some("IN"))]));
    assert_eq!(mismatches(&mut s), Vec::<String>::new());
}

#[test]
fn a_pad_with_a_pin_of_its_own_name_takes_no_other_pin() {
    // Pins a5 and A5 are two pins of a large BGA. The pad called A5 is for the second alone.
    let mut s = board();
    rename(&mut s, ["a5", "A5"], ["X1", "A5"]);
    run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(nets(&s), on([("X1", None), ("A5", Some("MID"))]));
}
