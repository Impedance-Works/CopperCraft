//! Replace Component keeps the net of every pin, whatever the new symbol looks like, or refuses
//! and says which pins would lose theirs.

use coppercraft_engine::Session;
use coppercraft_model::{Param, geom::Point, param, sch};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const REPLACE: &str = "sch.component.replace";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A library part like RES-0603 with another symbol.
fn variant(s: &mut Session, id: &str, f: impl Fn(&mut sch::Symbol)) {
    let mut p = s.library.get("RES-0603").unwrap().clone();
    p.id = id.into();
    f(&mut p.symbol);
    p.units.iter_mut().for_each(&f);
    s.library.add([p]);
}

/// R1 between R2 (net IN) and R3 (net OUT), in a row and wired, with room above and below.
fn row() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for (d, x) in [("R2", 2000), ("R1", 4000), ("R3", 6000)] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), "3000mil"], "designator": d, "value": "10k"}));
    }
    run(&mut s, "sch.connect", json!({"from": "R2.2", "to": "R1.1"}));
    run(&mut s, "sch.connect", json!({"from": "R1.2", "to": "R3.1"}));
    for (x, text) in [("3000mil", "IN"), ("5000mil", "OUT")] {
        run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": [x, "3000mil"], "text": text}));
    }
    variant(&mut s, "TURNED", |y| {
        let (a, b) = (y.pins[0].number.clone(), y.pins[1].number.clone());
        (y.pins[0].number, y.pins[1].number) = (b, a);
    });
    variant(&mut s, "SHORT", |y| y.pins.iter_mut().for_each(|p| p.at.x /= 2));
    variant(&mut s, "LONG", |y| y.pins.iter_mut().for_each(|p| p.at.x *= 3));
    variant(&mut s, "ASKEW", |y| y.pins[1].at.y += 5_080_000);
    s
}

fn nets(s: &Session) -> BTreeSet<(String, BTreeSet<String>)> {
    coppercraft_connect::netlist(&s.project).nets.iter().map(|n| (n.name.clone(), n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect())).collect()
}

fn part<'a>(s: &'a Session, d: &str) -> &'a sch::Component {
    s.project.sch_components().map(|c| c.1).find(|c| c.designator == d).unwrap()
}

fn hot(s: &Session, d: &str, pin: &str) -> Point {
    let c = part(s, d);
    c.placement.apply(c.symbol.pins.iter().find(|p| p.number == pin).unwrap().hot())
}

#[test]
fn every_net_is_the_same_whatever_the_new_symbol_looks_like() {
    for angle in [0, 90, 180, 270] {
        for id in ["RES-0805", "TURNED", "SHORT", "LONG", "ASKEW"] {
            let mut s = row();
            // Turned, and wired round corners.
            if angle != 0 {
                let mut turned = coppercraft_engine::session();
                turned.library = s.library.clone();
                run(&mut turned, "sch.sheet.add", json!({"name": "Main"}));
                for (d, x, y) in [("R1", 4000, 4000), ("R2", 2000, 6000), ("R3", 6000, 2000)] {
                    run(&mut turned, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), format!("{y}mil")], "rotation": angle, "designator": d}));
                }
                run(&mut turned, "sch.connect", json!({"from": "R1.1", "to": "R2.2"}));
                run(&mut turned, "sch.connect", json!({"from": "R1.2", "to": "R3.1"}));
                s = turned;
            }
            let before = nets(&s);
            let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": id}));
            assert_eq!(nets(&s), before, "{id} at {angle}: {r}");
            assert_eq!(part(&s, "R1").lib_ref, id);
            let r = &r["replaced"][0];
            assert_eq!((&r["pins_off_wire"], &r["pins_new_contacts"]), (&json!([]), &json!([])), "{r}");
            run(&mut s, "edit.undo", json!({}));
            assert!(nets(&s) == before && part(&s, "R1").lib_ref == "RES-0603", "one undo");
        }
    }
}

#[test]
fn a_symbol_with_its_pins_the_other_way_round_is_turned_and_needs_no_wire() {
    let mut s = row();
    let was = [hot(&s, "R1", "1"), hot(&s, "R1", "2")];
    let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "TURNED"}));
    assert_eq!([hot(&s, "R1", "1"), hot(&s, "R1", "2")], was);
    assert_eq!((r["replaced"][0]["wires_added"].clone(), r["replaced"][0]["moved"].as_array().unwrap().len()), (json!([]), 1), "{r}");
    // The same pins: nothing moves.
    let r = run(&mut s, REPLACE, json!({"designators": ["R2"], "part": "RES-0805"}));
    assert_eq!((&r["replaced"][0]["wires_added"], &r["replaced"][0]["moved"]), (&json!([]), &json!([])), "{r}");
}

#[test]
fn pins_the_new_part_does_not_have_are_all_named_and_nothing_changes() {
    let mut s = row();
    variant(&mut s, "LETTERS", |y| {
        y.pins[0].number = "A".into();
        y.pins[1].number = "K".into();
    });
    let before = s.project.clone();
    let e = s.run(REPLACE, json!({"designators": ["R1"], "part": "LETTERS"})).unwrap_err().to_string();
    for want in ["R1 pin 1 (net IN)", "R1 pin 2 (net OUT)", "has no pin 1", "`pins`", "\"leave\""] {
        assert!(e.contains(want), "{want}: {e}");
    }
    assert!(s.project == before);

    let e = s.run(REPLACE, json!({"designators": ["R1"], "part": "LETTERS", "pins": {"1": "A", "2": "Z"}})).unwrap_err().to_string();
    assert!(e.contains("old pin 2 on pin Z"), "{e}");
    let e = s.run(REPLACE, json!({"designators": ["R1"], "part": "LETTERS", "pins": {"1": "A", "2": "A"}})).unwrap_err().to_string();
    assert!(e.contains("R1 pin 1") && e.contains("R1 pin 2"), "both nets would be one: {e}");
    assert!(s.project == before);

    run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "LETTERS", "pins": {"1": "K", "2": "A"}}));
    let n = coppercraft_connect::netlist(&s.project);
    assert_eq!((n.net_of("R1", "K"), n.net_of("R1", "A")), (Some("IN"), Some("OUT")));
    // And back, with numbers for text.
    run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "RES-0603", "pins": {"K": 1, "A": 2}}));
    let n = coppercraft_connect::netlist(&s.project);
    assert_eq!((n.net_of("R1", "1"), n.net_of("R1", "2")), (Some("IN"), Some("OUT")));
}

#[test]
fn left_connections_are_left() {
    let mut s = row();
    let (at, items) = (part(&s, "R1").placement, s.project.sheets[0].items.len());
    let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "TURNED", "connections": "leave"}));
    assert_eq!((part(&s, "R1").placement, s.project.sheets[0].items.len()), (at, items));
    assert_eq!(r["replaced"][0]["pins_off_wire"].as_array().unwrap().len(), 2, "{r}");
    assert!(s.run(REPLACE, json!({"designators": ["R1"], "part": "TURNED", "connections": "leave", "pins": {"1": "2"}})).is_err());
}

/// A pin nobody wired must not land on a wire, and a hidden power pin joins its net by name.
#[test]
fn new_pins_join_nothing_but_the_net_they_are_named_after() {
    let mut s = row();
    let third = |hidden: bool| move |y: &mut sch::Symbol| {
        let mut p = y.pins[1].clone();
        (p.number, p.name, p.hidden) = ("3".into(), "IN".into(), hidden);
        // 200 mil further out on the same line, where the wire of pin 2 is.
        p.at.x += if hidden { 0 } else { 5_080_000 };
        y.pins.push(p);
    };
    variant(&mut s, "THREE", third(false));
    let before = nets(&s);
    match s.run(REPLACE, json!({"designators": ["R1"], "part": "THREE"})) {
        Ok(_) => {
            let after: BTreeSet<_> = nets(&s).into_iter().filter(|n| !n.1.contains("R1.3")).collect();
            assert_eq!(after, before);
        }
        Err(e) => assert!(e.to_string().contains("pin 3"), "{e}"),
    }
}

/// A net that only a hidden pin's name gave is lost with the pin, though no wire is.
#[test]
fn a_hidden_power_pin_that_goes_is_named() {
    let mut s = row();
    let power = |hidden: bool| move |y: &mut sch::Symbol| {
        let mut p = y.pins[0].clone();
        (p.number, p.name, p.hidden) = ("3".into(), "OUT".into(), hidden);
        p.at.y += 7_620_000;
        y.pins.push(p);
    };
    variant(&mut s, "HIDDEN", power(true));
    variant(&mut s, "SHOWN", power(false));
    run(&mut s, "sch.place.power_port", json!({"sheet": 0, "at": ["5000mil", "3000mil"], "net": "OUT"}));
    let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "HIDDEN"}));
    assert_eq!(coppercraft_connect::netlist(&s.project).net_of("R1", "3"), Some("OUT"), "{r}");
    let before = s.project.clone();
    let e = s.run(REPLACE, json!({"designators": ["R1"], "part": "SHOWN"})).unwrap_err().to_string();
    assert!(e.contains("R1 pin 3 (net OUT)") && e.contains("connected to nothing") && !e.contains("R1 pin 2"), "{e}");
    assert!(s.project == before);
}

#[test]
fn a_name_that_moves_to_another_number_is_pointed_out() {
    let mut s = row();
    for (id, names) in [("AK", ["A", "K"]), ("KA", ["K", "A"])] {
        variant(&mut s, id, |y| y.pins.iter_mut().zip(names).for_each(|(p, n)| p.name = n.into()));
    }
    let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "AK"}));
    assert!(!r["warnings"].to_string().contains("follow the name"), "{r}");
    let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "KA"}));
    assert!(r["warnings"].to_string().contains("R1 pin 1 was A, which is pin 2 of KA"), "{r}");
}

#[test]
fn what_described_the_old_part_does_not_stay_beside_the_new_value() {
    let mut s = row();
    for (n, v) in [("Resistance", "10k"), ("Tolerance", "1%"), ("Nominal", "10k"), ("Shelf", "A3")] {
        run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": n, "value": v}));
    }
    let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "RES-0805", "value": "4k7"}));
    let c = part(&s, "R1");
    let get = |n: &str| param(&c.params, n).unwrap_or("").to_string();
    assert_eq!((get("Value"), get("Shelf")), ("4k7".into(), "A3".into()));
    let old: Vec<&Param> = c.params.iter().filter(|p| p.value == "10k" || p.name == "Nominal" && !p.value.is_empty()).collect();
    assert!(old.is_empty(), "{old:?}");
    let cleared = r["replaced"][0]["cleared_parameters"].to_string();
    assert!(cleared.contains("Nominal") && r["warnings"].to_string().contains("Nominal (was 10k)"), "{r}");
}

/// A parameter of the user's own is not emptied for a word it shares with a rating.
#[test]
fn only_a_whole_name_says_that_a_parameter_described_the_old_part() {
    let own = ["Use case", "Current revision", "CurrentRevision", "Packaged by", "Test case", "Voltage domain", "Temperature sensor", "Power supply", "Showcase"];
    let old = [
        "Case", "Package / Case", "Case Size", "PackageType", "Tolerance", "Resistance (Ohms)", "DC Resistance (DCR) (Max)", "Rated Voltage", "VoltageRating", "Voltage - Rated", "Voltage - DC Reverse (Vr) (Max)", "Drain to Source Voltage (Vdss)",
        "Current - Continuous Drain (Id) @ 25\u{b0}C", "Current - Output", "MAX_CURRENT", "Power", "Power (Watts)", "Power Rating", "Power - Max", "Operating Temperature", "Temperature Coefficient", "Dielectric Material", "Impedance @ Frequency", "Wattage",
    ];
    let mut s = row();
    for n in own.iter().chain(&old) {
        run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": n, "value": "as it was"}));
    }
    run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "RES-0805", "value": "4k7"}));
    let c = part(&s, "R1");
    let with = |v: &str, names: &[&str]| names.iter().filter(|n| param(&c.params, n).unwrap_or_default() != v).map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!((with("as it was", &own), with("", &old)), (vec![], vec![]));
}

/// The parts of an imported design can be a few nanometres off their wires: R92 of LimeSDR-PCIe is,
/// and the netlist joins it all the same.
#[test]
fn a_pin_a_nanometre_off_its_wire_is_connected_too() {
    for (dx, dy) in [(1, 0), (0, 7), (-400, 300)] {
        for connections in ["keep", "leave"] {
            let mut s = row();
            s.project.sheets[0].items.iter_mut().for_each(|i| if let sch::Kind::Component(c) = &mut i.kind && c.designator == "R1" { c.placement.at = c.placement.at + Point { x: dx, y: dy } });
            let before = nets(&s);
            assert!(before.iter().any(|n| n.0 == "OUT" && n.1.contains("R1.2")));
            let r = run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "SHORT", "connections": connections}));
            if connections == "keep" {
                assert_eq!(nets(&s), before, "{r}");
            } else {
                assert_eq!(r["replaced"][0]["pins_off_wire"].as_array().unwrap().len(), 2, "{r}");
            }
        }
    }
}

/// Swapped with `connections`: "leave", the lost pins are still named after the swap itself.
#[test]
fn update_pcb_lists_the_pins_that_a_swap_left_without_their_net() {
    let mut s = row();
    run(&mut s, "pcb.board.add", json!({"name": "Main"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    run(&mut s, REPLACE, json!({"designators": ["R1"], "part": "SHORT", "connections": "leave"}));
    let list = run(&mut s, "pcb.update_from_schematic", json!({"preview": true}));
    for (pin, net) in [("R1.1", "IN"), ("R1.2", "OUT")] {
        let c = list["changes"].as_array().unwrap().iter().find(|c| c["id"] == format!("change_pad_net:{pin}")).unwrap_or_else(|| panic!("{pin}: {list}"));
        assert_eq!((&c["from"], &c["to"]), (&json!(net), &json!("No Net")), "{c}");
    }
    let check = run(&mut s, "design.check", json!({}));
    let differs = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "board_matches_schematic").unwrap();
    for said in ["R1.1 is on IN on the board but no net in the schematic", "R1.2 is on OUT on the board but no net in the schematic"] {
        assert!(differs["details"].as_array().unwrap().contains(&json!(said)), "{said}: {differs}");
    }
}
