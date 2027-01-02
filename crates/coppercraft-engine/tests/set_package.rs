//! Change Package moves a placed generic part to another of its packages or pinouts, by pin name.

use coppercraft_engine::Session;
use coppercraft_model::{param, pcb, sch};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn part<'a>(s: &'a Session, d: &str) -> &'a sch::Component {
    s.project.sch_components().map(|c| c.1).find(|c| c.designator == d).unwrap_or_else(|| panic!("no {d}"))
}

fn nets(s: &Session) -> BTreeSet<(String, BTreeSet<String>)> {
    coppercraft_connect::netlist(&s.project).nets.iter().map(|n| (n.name.clone(), n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect())).collect()
}

fn label_pins(s: &mut Session, d: &str, names: &[(&str, &str)]) {
    for &(name, net) in names {
        let pins = run(s, "inspect.pins", json!({"designator": d}));
        let at = pins["pins"].as_array().unwrap().iter().find(|p| p["name"] == name).unwrap_or_else(|| panic!("no pin {name} in {pins}"))["at"].clone();
        run(s, "sch.place.net_label", json!({"sheet": 0, "at": [at["x"].clone(), at["y"].clone()], "text": net}));
    }
}

fn npn_pinouts() -> Vec<(String, String)> {
    let g = coppercraft_parts::generics::by_name("NPN transistor").expect("NPN transistor");
    g.choices.iter().filter(|c| c.package == "SOT-23").map(|c| (c.part.clone(), c.pinout.clone())).collect()
}

fn pin_number(s: &Session, part: &str, name: &str) -> String {
    s.library.get(part).unwrap().symbol.pins.iter().find(|p| p.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("no pin {name} on {part}")).number.clone()
}

fn board_net(s: &Session, d: &str, pad: &str) -> Option<String> {
    let b = &s.project.boards[0];
    let c = b.components.iter().find(|c| c.designator == d)?;
    let p = c.footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.name == pad => Some(p), _ => None })?;
    p.net.and_then(|n| b.nets.get(n.0 as usize)).map(|n| n.name.clone())
}

#[test]
fn resistor_keeps_its_value_own_parameters_nets_and_designator() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", "3000mil"], "designator": "R1", "value": "10k"}));
    for (name, value) in [("Shelf", "A3"), ("Tolerance", "1%")] {
        run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": name, "value": value}));
    }
    let at = part(&s, "R1").placement;
    let pins: Vec<Value> = run(&mut s, "inspect.pins", json!({"designator": "R1"}))["pins"].as_array().unwrap().iter().map(|p| p["at"].clone()).collect();
    for (at, net) in pins.iter().zip(["IN", "OUT"]) {
        run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": [at["x"].clone(), at["y"].clone()], "text": net}));
    }
    let before = nets(&s);
    let r = run(&mut s, "sch.component.set_package", json!({"designators": ["R1"], "package": "0805 (2012 metric)"}));
    let c = part(&s, "R1");
    assert_eq!((c.designator.as_str(), c.lib_ref.as_str(), c.placement), ("R1", "RES-0805", at));
    assert_eq!(param(&c.params, "Value"), Some("10k"));
    assert_eq!((param(&c.params, "Shelf"), param(&c.params, "Tolerance")), (Some("A3"), Some("1%")));
    assert_eq!(nets(&s), before);
    let n = coppercraft_connect::netlist(&s.project);
    assert_eq!((n.net_of("R1", "1"), n.net_of("R1", "2")), (Some("IN"), Some("OUT")), "{r}");
    assert_eq!((r["generic"].clone(), r["package"].clone(), r["pinout"].clone()), (json!("Resistor"), json!("0805 (2012 metric)"), json!("")));
}

#[test]
fn mpns_are_replaced_only_when_they_came_from_the_part_value() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R1", "value": "10k"}));
    let old = coppercraft_parts::mpn::mpn_for("RES-0603", "10k").unwrap().1;
    let new = coppercraft_parts::mpn::mpn_for("RES-0805", "10k").unwrap().1;
    assert_eq!(param(&part(&s, "R1").params, "MPN"), Some(old.as_str()));
    let r = run(&mut s, "sch.component.set_package", json!({"designators": ["R1"], "package": "0805"}));
    assert_eq!(param(&part(&s, "R1").params, "MPN"), Some(new.as_str()));
    assert!(r["warnings"].to_string().contains(&format!("MPN {old} was for the 0603 (1608 metric) package")), "{r}");

    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", "1000mil"], "designator": "R2", "value": "4k7"}));
    run(&mut s, "sch.component.set_param", json!({"designator": "R2", "name": "MPN", "value": "TYPED-BY-ME"}));
    let r = run(&mut s, "sch.component.set_package", json!({"designators": ["R2"], "package": "0805"}));
    assert!(param(&part(&s, "R2").params, "MPN").unwrap_or("").is_empty());
    let said = r["warnings"].to_string();
    assert!(said.contains("R2: MPN TYPED-BY-ME was for the 0603 (1608 metric) package, so it was taken out"), "{r}");

    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["6000mil", "1000mil"], "designator": "R3", "value": "10k"}));
    if let sch::Kind::Component(c) = &mut s.project.sheets[0].items.iter_mut().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R3")).unwrap().kind {
        c.params.retain(|p| !["MPN", "Manufacturer", "LCSC"].iter().any(|n| p.name.eq_ignore_ascii_case(n)));
    }
    run(&mut s, "sch.component.set_package", json!({"designators": ["R3"], "package": "0805"}));
    let c = part(&s, "R3");
    assert_eq!((param(&c.params, "MPN"), param(&c.params, "Manufacturer"), param(&c.params, "LCSC")), (None, None, None));
    assert_eq!(param(&c.params, "Value"), Some("10k"));
}

#[test]
fn an_npn_pinout_change_follows_the_pin_names_not_the_numbers() {
    let choices = npn_pinouts();
    assert!(choices.len() >= 2, "{choices:?}");
    let (part_a, pinout_a) = choices[0].clone();
    let (part_b, pinout_b) = choices[1].clone();
    assert_ne!((&part_a, &pinout_a), (&part_b, &pinout_b));
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": part_a, "at": ["4000mil", "4000mil"], "designator": "Q1"}));
    label_pins(&mut s, "Q1", &[("B", "BASE"), ("C", "COLLECT"), ("E", "EMIT")]);
    let old_b = pin_number(&s, &part_a, "B");
    let new_b = pin_number(&s, &part_b, "B");
    assert_ne!(old_b, new_b, "the test needs the numbers to differ");
    run(&mut s, "sch.component.set_package", json!({"designators": ["Q1"], "package": "SOT-23", "pinout": pinout_b}));
    assert_eq!(part(&s, "Q1").lib_ref.as_str(), part_b.as_str());
    let n = coppercraft_connect::netlist(&s.project);
    for (role, net) in [("B", "BASE"), ("C", "COLLECT"), ("E", "EMIT")] {
        assert_eq!(n.net_of("Q1", &pin_number(&s, &part_b, role)), Some(net), "{role}");
    }
}

#[test]
fn a_choose_later_npn_goes_on_the_board_with_each_pad_on_its_roles_net() {
    let (part_b, pinout_b) = npn_pinouts()[0].clone();
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "NPN-LATER", "at": ["4000mil", "4000mil"], "designator": "Q1"}));
    label_pins(&mut s, "Q1", &[("B", "BASE"), ("C", "COLLECT"), ("E", "EMIT")]);
    run(&mut s, "sch.component.set_package", json!({"designators": ["Q1"], "package": "SOT-23", "pinout": pinout_b}));
    assert_eq!(part(&s, "Q1").lib_ref.as_str(), part_b.as_str());
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for (role, net) in [("B", "BASE"), ("C", "COLLECT"), ("E", "EMIT")] {
        let pad = pin_number(&s, &part_b, role);
        assert_eq!(board_net(&s, "Q1", &pad).as_deref(), Some(net), "{role} on pad {pad}");
    }
}

#[test]
fn a_package_with_several_pinouts_and_no_pinout_given_is_refused() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "NPN-LATER", "at": ["4000mil", "4000mil"], "designator": "Q1"}));
    let before = s.project.clone();
    let e = s.run("sch.component.set_package", json!({"designators": ["Q1"], "package": "SOT-23"})).unwrap_err().to_string();
    assert!(e.contains("pinout") && e.contains("SOT-23"), "{e}");
    assert!(s.project == before, "a refused change leaves the sheet alone");
}

#[test]
fn a_manufacturer_part_is_refused_until_the_generic_is_named() {
    let (part_b, pinout_b) = npn_pinouts()[0].clone();
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "MMBT3904", "at": ["4000mil", "4000mil"], "designator": "Q1"}));
    let before = s.project.clone();
    let e = s.run("sch.component.set_package", json!({"designators": ["Q1"], "package": "SOT-23", "pinout": pinout_b})).unwrap_err().to_string();
    assert!(e.contains("generic") && e.contains("Resistor") && e.contains("sch.component.replace"), "{e}");
    assert!(s.project == before);
    run(&mut s, "sch.component.set_package", json!({"designators": ["Q1"], "package": "SOT-23", "pinout": pinout_b, "generic": "NPN transistor"}));
    assert_eq!(part(&s, "Q1").lib_ref.as_str(), part_b.as_str());
}

#[test]
fn a_part_on_a_board_takes_its_new_footprint_at_update_pcb_and_undo_restores_all() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1", "value": "10k"}));
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "Shelf", "value": "A3"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    let before = s.project.clone();
    let old_fp = s.library.get("RES-0603").unwrap().footprint.name.clone();
    let new_fp = s.library.get("RES-0805").unwrap().footprint.name.clone();
    run(&mut s, "sch.component.set_package", json!({"designators": ["R1"], "package": "0805"}));
    assert_eq!(s.project.boards[0].components[0].footprint.name, old_fp, "the board waits for Update PCB");
    let u = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(u["swapped_footprints"], json!(["R1"]), "{u}");
    assert_eq!(s.project.boards[0].components[0].footprint.name, new_fp);
    s.undo();
    s.undo();
    assert!(s.project.sheets == before.sheets, "undo brings the sheet and parameters back");
    assert!(s.project.boards == before.boards, "undo brings the board back");
}

#[test]
fn an_order_field_taken_out_is_cleared_on_the_board_too() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1", "value": "10k"}));
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "MPN", "value": "TYPED-BY-ME"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    run(&mut s, "sch.component.set_package", json!({"designators": ["R1"], "package": "0805"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(param(&s.project.boards[0].components[0].params, "MPN").unwrap_or("").is_empty(), "the board kept the old part number");
}

/// `R1` of `part` on a sheet and a board, with an MPN typed for it that the board has too.
fn typed_mpn_on_a_board() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1", "value": "10k"}));
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "MPN", "value": "TYPED-BY-ME"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(param(&s.project.boards[0].components[0].params, "MPN"), Some("TYPED-BY-ME"));
    s
}

#[test]
fn an_mpn_taken_out_is_gone_from_the_board_the_sheet_and_the_bom() {
    for (id, p) in [("sch.component.set_package", json!({"designators": ["R1"], "package": "0805"})), ("sch.component.set_mpn", json!({"designators": ["R1"], "clear": true}))] {
        let mut s = typed_mpn_on_a_board();
        let columns = run(&mut s, "reports.bill_of_materials", json!({"board": 0}))["columns"].clone();
        run(&mut s, id, p);
        run(&mut s, "pcb.update_from_schematic", json!({}));
        assert!(param(&s.project.boards[0].components[0].params, "MPN").unwrap_or("").is_empty(), "{id}: the board kept the old MPN");
        let bom = run(&mut s, "reports.bill_of_materials", json!({"board": 0}));
        assert_eq!(bom["columns"], columns, "{id}: no column more or less");
        assert!(!bom.to_string().contains("TYPED-BY-ME"), "{id}: {bom}");
        let mut c = part(&s, "R1").clone();
        let drawn = coppercraft_model::params::component_params(&c).len();
        c.params.retain(|p| !p.name.eq_ignore_ascii_case("MPN"));
        assert_eq!(coppercraft_model::params::component_params(&c).len(), drawn, "{id}: an empty field draws nothing");
    }
}

/// `part` on a sheet as `d`, a label on each named pin.
fn labelled(part: &str, d: &str, pins: &[(&str, &str)]) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": part, "at": ["2000mil", "2000mil"], "designator": d}));
    label_pins(&mut s, d, pins);
    s
}

/// Lock `d`, run the command and check that the part stays where it is, or that the refusal says
/// how to unlock it and nothing changed.
fn stays_when_locked(s: &mut Session, d: &str, id: &str, p: Value) {
    let item = s.project.sheets[0].items.iter().find(|i| matches!(i.kind, sch::Kind::Component(_))).unwrap().id.0;
    run(s, "sch.set_property", json!({"sheet": 0, "id": item, "name": "locked", "value": true}));
    let (at, before) = (part(s, d).placement, nets(s));
    match s.run(id, p.clone()) {
        Ok(r) => assert_eq!(r["replaced"][0]["moved"], json!([]), "{id} {p}"),
        Err(e) => {
            assert!(e.to_string().contains("untick Locked"), "{id} {p}: {e}");
            assert_eq!(nets(s), before, "{id} {p} changed nothing");
        }
    }
    assert_eq!(part(s, d).placement, at, "{id} {p} left it where it was");
}

#[test]
fn a_locked_part_stays_where_it_is_or_is_refused_with_the_way_out() {
    let swap = json!({"designators": ["R1"], "part": "RES-0805", "pins": {"1": "2", "2": "1"}});
    let resistor = || {
        let mut s = labelled("RES-0603", "R1", &[]);
        let pins = run(&mut s, "inspect.pins", json!({"designator": "R1"}))["pins"].clone();
        for (pin, net) in pins.as_array().unwrap().iter().zip(["IN", "OUT"]) {
            run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": [pin["at"]["x"].clone(), pin["at"]["y"].clone()], "text": net}));
        }
        s
    };
    let r = run(&mut resistor(), "sch.component.replace", swap.clone());
    assert_ne!(r["replaced"][0]["moved"], json!([]), "a free part is turned round: {r}");
    stays_when_locked(&mut resistor(), "R1", "sch.component.replace", swap);
    let all = npn_pinouts();
    for (from, to) in all.iter().flat_map(|a| all.iter().map(move |b| (a, b))).filter(|(a, b)| a != b) {
        let mut s = labelled(&from.0, "Q1", &[("B", "BASE"), ("C", "COLL"), ("E", "EMIT")]);
        stays_when_locked(&mut s, "Q1", "sch.component.set_package", json!({"designators": ["Q1"], "pinout": to.1}));
    }
}

#[test]
fn asking_for_the_same_package_says_nothing_would_change() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1", "value": "10k"}));
    let before = s.project.clone();
    let r = run(&mut s, "sch.component.set_package", json!({"designators": ["R1"], "package": "0603 (1608 metric)"}));
    assert_eq!(r["changed"], json!(false), "{r}");
    assert!(r["message"].as_str().unwrap().contains("nothing to change"), "{r}");
    assert!(s.project == before);

    // An MPN typed for this very package stays.
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "MPN", "value": "TYPED-BY-ME"}));
    run(&mut s, "sch.component.set_package", json!({"designators": ["R1"], "package": "0603"}));
    assert_eq!(param(&part(&s, "R1").params, "MPN"), Some("TYPED-BY-ME"));
}

#[test]
fn a_connected_pin_is_never_put_on_another_function() {
    let (_, pinout) = npn_pinouts()[0].clone();
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    let mosfet = coppercraft_parts::generics::by_name("N-channel MOSFET").unwrap().choices.iter().find(|c| c.package == "SOT-23").unwrap().part.clone();
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": mosfet, "at": ["4000mil", "4000mil"], "designator": "Q1"}));
    label_pins(&mut s, "Q1", &[("G", "GATE")]);
    let before = s.project.clone();
    let e = s.run("sch.component.set_package", json!({"designators": ["Q1"], "package": "SOT-23", "pinout": pinout, "generic": "NPN transistor"})).unwrap_err().to_string();
    assert!(e.contains("named G") && e.contains("sch.component.replace"), "{e}");
    assert!(s.project == before);
}

#[test]
fn a_value_that_was_only_the_library_id_follows_the_package() {
    let pinouts = npn_pinouts();
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for (d, id) in [("Q1", pinouts[0].0.as_str()), ("Q2", "NPN-LATER")] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": id, "at": [if d == "Q1" { "2000mil" } else { "4000mil" }, "4000mil"], "designator": d}));
    }
    run(&mut s, "sch.component.set_package", json!({"designators": ["Q1", "Q2"], "package": "SOT-23", "pinout": pinouts[1].1}));
    let value = |d: &str| coppercraft_model::param(&part(&s, d).params, "Value").map(str::to_string);
    assert_eq!(value("Q1").as_deref(), Some(pinouts[1].0.as_str()));
    assert_eq!(value("Q2").as_deref(), Some("NPN transistor"));
}

fn label_item_pins(s: &mut Session, id: u64, names: &[(&str, &str)]) {
    let comp = s.project.sheets[0].items.iter().find_map(|it| match &it.kind {
        sch::Kind::Component(c) if it.id.0 == id => Some(c.clone()),
        _ => None,
    }).unwrap_or_else(|| panic!("no component with id {id}"));
    for &(name, net) in names {
        let pin = comp.symbol.pins.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no pin {name}"));
        let at = comp.placement.apply(pin.hot());
        run(s, "sch.place.net_label", json!({"sheet": 0, "at": [at.x, at.y], "text": net}));
    }
}

#[test]
fn unnumbered_parts_each_keep_their_own_pin_map() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    let a = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "SOT23-NPN-BEC", "at": ["4000mil", "4000mil"]}));
    let b = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "SOT23-NPN-EBC", "at": ["8000mil", "4000mil"]}));
    let (ida, idb) = (a["id"].as_u64().unwrap(), b["id"].as_u64().unwrap());
    label_item_pins(&mut s, ida, &[("B", "A_BASE"), ("E", "A_EMIT"), ("C", "A_COLLECT")]);
    label_item_pins(&mut s, idb, &[("B", "B_BASE"), ("E", "B_EMIT"), ("C", "B_COLLECT")]);
    run(&mut s, "sch.component.set_package", json!({"sheet": 0, "ids": [ida, idb], "package": "SOT-323", "pinout": "1 B, 2 E, 3 C"}));
    run(&mut s, "sch.tools.annotate", json!({}));
    let n = coppercraft_connect::netlist(&s.project);
    for (id, prefix) in [(ida, "A"), (idb, "B")] {
        let d = s.project.sheets[0].items.iter().find_map(|it| match &it.kind {
            sch::Kind::Component(c) if it.id.0 == id => Some(c.designator.clone()),
            _ => None,
        }).unwrap();
        for (role, net) in [("B", format!("{prefix}_BASE")), ("E", format!("{prefix}_EMIT")), ("C", format!("{prefix}_COLLECT"))] {
            let pin = pin_number(&s, "SOT323-NPN-BEC", role);
            assert_eq!(n.net_of(&d, &pin), Some(net.as_str()), "{d} pin {role} is on the wrong net");
        }
    }
}

#[test]
fn unnumbered_parts_each_keep_their_own_value() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    let ids: Vec<u64> = [("10k", "1000mil"), ("22k", "3000mil")].into_iter().map(|(value, x)| {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "value": value}))["id"].as_u64().unwrap()
    }).collect();
    run(&mut s, "sch.component.set_package", json!({"sheet": 0, "ids": ids, "package": "0805 (2012 metric)"}));
    let values: Vec<(&str, Option<&str>)> = s.project.sch_components().map(|(_, c)| (c.lib_ref.as_str(), coppercraft_model::param(&c.params, "Value"))).collect();
    assert_eq!(values, [("RES-0805", Some("10k")), ("RES-0805", Some("22k"))]);
}
