//! What drives and names a net, hidden pins, and what a marker covers: each check on a sheet that
//! has the mistake, and on an ordinary one that must stay quiet.

use super::*;
use coppercraft_model::sch::PinType;

/// Every placed pin by designator and number.
fn placed(s: &Session) -> std::collections::BTreeMap<(String, String), super::super::super::PinInfo> {
    super::super::super::pins(&s.project)
}

fn part(s: &mut Session, sheet: usize, x: i64, id: &str, designator: &str) {
    s.run("sch.place.part", json!({"sheet": sheet, "at": [x * MIL, 2000 * MIL], "part": id, "designator": designator})).unwrap();
}

fn edit(s: &mut Session, designator: &str, f: impl Fn(&mut sch::Component)) {
    for item in s.project.sheets.iter_mut().flat_map(|x| x.items.iter_mut()) {
        if let sch::Kind::Component(c) = &mut item.kind && c.designator == designator {
            f(c);
        }
    }
}

fn kind_of(s: &mut Session, designator: &str, pin: &str, kind: PinType) {
    edit(s, designator, |c| c.symbol.pins.iter_mut().filter(|p| p.number == pin).for_each(|p| p.electrical = kind));
}

fn join(s: &mut Session, a: &str, b: &str) {
    s.run("sch.connect", json!({"from": a, "to": b})).unwrap();
}

/// Two-pin parts in a row at 2000, 4000, 6000... mil, each joined to the next: pin 2 to pin 1.
fn chain(s: &mut Session, parts: &[(&str, &str)]) {
    for (i, (id, d)) in parts.iter().enumerate() {
        part(s, 0, 2000 + 2000 * i as i64, id, d);
    }
    for w in parts.windows(2) {
        join(s, &format!("{}.2", w[0].1), &format!("{}.1", w[1].1));
    }
}

/// U1 with input pin 2, joined to one side of capacitor C1.
fn only_a_capacitor(s: &mut Session) {
    chain(s, &[("RES-0603", "U1"), ("CAP-0603", "C1")]);
    kind_of(s, "U1", "2", PinType::Input);
}

/// U1 with output pin 1 on a wire named LONELY.
fn output_to_nowhere(s: &mut Session) {
    part(s, 0, 5000, "RES-0603", "R1");
    let p = pin(s, "1");
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.0, p.1], [p.0 - 500 * MIL, p.1]]})).unwrap();
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [p.0 - 300 * MIL, p.1], "text": "LONELY"})).unwrap();
    kind_of(s, "R1", "1", PinType::Output);
}

/// One net that two labels name.
fn two_names(s: &mut Session) {
    let p = pin_wire(s);
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [p.0 - 1000 * MIL, p.1], "text": "N2"})).unwrap();
}

/// Two units of U1 with pin 1 on net A and on net B.
fn split_pin(s: &mut Session) {
    for (x, net) in [(2000, "A"), (5000, "B")] {
        part(s, 0, x, "RES-0603", &format!("R{x}"));
        let at = placed(s)[&(format!("R{x}"), "1".to_string())].at;
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [at.x, at.y], "text": net})).unwrap();
    }
    components(s, |i, c| {
        c.designator = "U1".into();
        (c.part_count, c.part) = (2, i as u32 + 1);
        c.symbol.pins.iter_mut().filter(|p| p.number == "1").for_each(|p| p.part = 0);
    });
}

/// R1 whose pin 1 is hidden and joins VDD by name.
fn hidden(s: &mut Session) {
    part(s, 0, 2000, "RES-0603", "R1");
    edit(s, "R1", |c| {
        c.symbol.pins[0].hidden = true;
        c.symbol.pins[0].hidden_net = Some("VDD".into());
    });
}

/// USB pair on J1 and U1, but the wire of the negative net stops short of U1's pin.
fn half_a_pair(s: &mut Session) {
    for (x, d) in [(3000, "J1"), (7000, "U1")] {
        part(s, 0, x, "RES-0603", d);
        edit(s, d, |c| {
            c.symbol.pins[0].name = "D+".into();
            c.symbol.pins[1].name = "D-".into();
        });
    }
    let pins: Vec<_> = {
        let all = placed(s);
        [("J1", "1"), ("U1", "1"), ("J1", "2")].map(|(d, n)| all[&(d.to_string(), n.to_string())].at).to_vec()
    };
    for (at, net) in [(pins[0], "USB_P"), (pins[1], "USB_P"), (pins[2], "USB_N")] {
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [at.x, at.y], "text": net})).unwrap();
    }
    for (at, polarity) in [(pins[0], "positive"), (pins[2], "negative")] {
        pair(s, (at.x, at.y), "USB", polarity);
    }
}

/// The same, but the negative net is on U1 at a third pin.
fn on_another_pin(s: &mut Session) {
    half_a_pair(s);
    edit(s, "U1", |c| {
        let mut third = c.symbol.pins[1].clone();
        (third.number, third.name) = ("3".into(), "GPIO3".into());
        third.at.y += 1000 * MIL;
        c.symbol.pins.push(third);
    });
    let at = placed(s)[&("U1".to_string(), "3".to_string())].at;
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [at.x, at.y], "text": "USB_N"})).unwrap();
}

fn frame(s: &mut Session, at: (i64, i64)) {
    s.run("sch.place.part", json!({"sheet": 0, "at": [at.0 * MIL, at.1 * MIL], "part": "RES-0603", "designator": "R1"})).unwrap();
}

/// Two directives that set MaxCurrent on one net: to 3, and to 3 as a `second`.
fn typed_twice(s: &mut Session, second: &str) {
    let p = pin_wire(s);
    set(s, (p.0 - 500 * MIL, p.1), json!({"MaxCurrent": "3"}));
    s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [p.0 - 1500 * MIL, p.1], "params": {"MaxCurrent": "3"}, "types": {"maxcurrent": second}})).unwrap();
}

/// R1 with pins 1 and 2 shown, and Alternate 1 drawn with `pins`.
fn second_mode(s: &mut Session, pins: &[&str]) {
    part(s, 0, 2000, "RES-0603", "R1");
    edit(s, "R1", |c| c.symbol.modes = Some(sch::DisplayModes { shown: 0, others: [(1, pins.iter().map(|p| p.to_string()).collect())].into() }));
}

/// A sheet symbol with one entry, and its sheet below where the port of that name is another type.
fn bus_below(s: &mut Session, name: &str, entry: &str, port: &str) {
    let sym = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": [{"name": name, "side": "left", "offset": "200mil", "io": entry}]})).unwrap();
    s.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": sym["id"]})).unwrap();
    let below = s.project.sheets[1].items.iter().find(|i| matches!(i.kind, sch::Kind::Port(_))).unwrap().id.0;
    s.run("sch.set_property", json!({"sheet": 1, "id": below, "name": "io", "value": port})).unwrap();
}

/// One sheet per kind a No ERC marker can waive, for the kinds about nets and whole objects.
pub(super) fn waivable() -> Vec<(&'static str, Fixture)> {
    vec![
        ("no_driving_source", only_a_capacitor),
        ("no_load", output_to_nowhere),
        ("net_short", two_names),
        ("net_name_spelling", two_spellings),
        ("duplicate_nets", two_nets_one_name),
        ("pin_on_two_nets", split_pin),
        ("hidden_pin_mismatch", |s| {
            split_pin(s);
            components(s, |i, c| c.symbol.pins[0].hidden = i == 0);
            components(s, |_, c| c.symbol.pins[0].hidden_net = Some("VDD".into()));
        }),
        ("hidden_net_added", hidden),
        ("hidden_pin_joined", |s| {
            hidden(s);
            s.run("sch.place.power_port", json!({"sheet": 0, "at": ["4000mil", "4000mil"], "net": "VDD"})).unwrap();
            part(s, 0, 6000, "RES-0603", "R2");
            let at = placed(s)[&("R2".to_string(), "1".to_string())].at;
            s.run("sch.place.power_port", json!({"sheet": 0, "at": [at.x, at.y], "net": "VDD"})).unwrap();
        }),
        ("diff_pair_unconnected_pin", half_a_pair),
        ("diff_pair_wrong_pin", on_another_pin),
        ("parameter_type_conflict", |s| typed_twice(s, "Integer")),
        ("extra_mode_pin", |s| second_mode(s, &["1", "2", "3"])),
        ("missing_mode_pin", |s| second_mode(s, &["1"])),
        ("bus_type_mismatch", |s| bus_below(s, "D[0..7]", "output", "input")),
        ("bus_short", |s| {
            // Altium joins the port to the nets of both labels.
            s.project.sheets[0].imported = 1;
            s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]})).unwrap();
            label(s, (1500, 1000), "D[0..3]");
            label(s, (2500, 1000), "D[2..3]");
            s.run("sch.place.port", json!({"sheet": 0, "at": ["3000mil", "1000mil"], "name": "D[0..1]"})).unwrap();
        }),
        ("bus_mixed_labels", |s| {
            s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]})).unwrap();
            label(s, (1500, 1000), "A[0..n]");
            label(s, (2500, 1000), "A[0..7]");
        }),
        ("bus_wire_mismatch", |s| {
            wire(s, (1000, 1000), (3000, 1000));
            label(s, (1500, 1000), "A[0..7]");
        }),
        ("circular_sheets", |s| {
            child(s);
            s.project.sheets[0].file = "Top.SchDoc".into();
            s.run("sch.place.sheet_symbol", json!({"sheet": 1, "at": ["6000mil", "3000mil"], "name": "Up", "file": "Top.SchDoc"})).unwrap();
        }),
        ("harness_type_syntax", |s| {
            spi(s);
            connectors(s, "SPI.A");
        }),
        ("off_grid", |s| s.run("sch.place.port", json!({"sheet": 0, "at": ["1003.3mil", "1000mil"], "name": "P"})).map(|_| ()).unwrap()),
        ("unannotated", |s| {
            frame(s, (2000, 2000));
            edit(s, "R1", |c| c.designator = "R?".into());
        }),
        ("no_footprint", |s| {
            frame(s, (2000, 2000));
            edit(s, "R1", |c| {
                c.lib_ref = "NOT-IN-A-LIBRARY".into();
                c.footprints.clear();
            });
        }),
        ("overlapping_objects", |s| {
            part(s, 0, 2000, "RES-0603", "R1");
            part(s, 0, 2050, "RES-0603", "R2");
        }),
        ("overlapping_text", |s| {
            for _ in 0..2 {
                s.run("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "A NOTE"})).unwrap();
            }
        }),
        ("outside_sheet", |s| {
            s.run("sch.sheet.set", json!({"sheet": 0, "size": "A4"})).unwrap();
            frame(s, (30000, 2000));
        }),
    ]
}

/// R1 and R2 on a net with no label, which is named NetR1_2, and a label of that name on R3.
fn two_nets_one_name(s: &mut Session) {
    chain(s, &[("RES-0603", "R1"), ("RES-0603", "R2")]);
    part(s, 0, 8000, "RES-0603", "R3");
    let at = placed(s)[&("R3".to_string(), "1".to_string())].at;
    let name = coppercraft_connect::netlist(&s.project).net_of("R1", "2").unwrap().to_string();
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [at.x, at.y], "text": name})).unwrap();
}

#[test]
fn an_input_is_driven_through_resistors_and_by_supplies_but_not_by_a_capacitor_to_ground() {
    let quiet = |s: &mut Session| assert!(violations(s, "no_driving_source").is_empty(), "{:?}", violations(s, "no_driving_source"));
    let mut s = top();
    only_a_capacitor(&mut s);
    let v = violations(&mut s, "no_driving_source");
    assert_eq!((v.len(), &v[0]["severity"], &v[0]["items"][0]["pin"]), (1, &json!("warning"), &json!("U1.2")));
    assert!(v[0]["message"].as_str().unwrap().contains("U1.2") && v[0]["message"].as_str().unwrap().contains("C1"), "{}", v[0]);
    // The capacitor's other side on ground is no signal; on an output it is AC coupling.
    s.run("sch.place.part", json!({"sheet": 0, "at": ["6000mil", "2000mil"], "part": "RES-0603", "designator": "U2"})).unwrap();
    join(&mut s, "C1.2", "U2.1");
    kind_of(&mut s, "U2", "1", PinType::Output);
    quiet(&mut s);

    // A pull-up through two resistors, a connector and a switch each set a level.
    for last in ["RES-0603", "SW"] {
        let mut s = top();
        chain(&mut s, &[("RES-0603", "U1"), ("RES-0603", "R1"), ("RES-0603", if last == "SW" { "SW1" } else { "R2" })]);
        kind_of(&mut s, "U1", "2", PinType::Input);
        if last != "SW" {
            assert_eq!(violations(&mut s, "no_driving_source").len(), 1, "resistors that end nowhere");
            let at = placed(&s)[&("R2".to_string(), "2".to_string())].at;
            s.run("sch.place.power_port", json!({"sheet": 0, "at": [at.x, at.y], "net": "VCC"})).unwrap();
        }
        quiet(&mut s);
    }
}

#[test]
fn an_output_needs_something_to_receive_it() {
    let mut s = top();
    output_to_nowhere(&mut s);
    let v = violations(&mut s, "no_load");
    assert_eq!((v.len(), &v[0]["severity"]), (1, &json!("warning")));
    assert!(v[0]["message"].as_str().unwrap().contains("LONELY") && v[0]["message"].as_str().unwrap().contains("R1.1"), "{}", v[0]);
    let mut s = top();
    chain(&mut s, &[("RES-0603", "U1"), ("RES-0603", "R1")]);
    kind_of(&mut s, "U1", "2", PinType::Output);
    assert!(violations(&mut s, "no_load").is_empty(), "a resistor is a load");
}

/// Two wires apart, labelled M1_NCS and M1_nCS.
fn two_spellings(s: &mut Session) {
    for (d, x, text) in [("R7", 2000, "M1_NCS"), ("R8", 5000, "M1_nCS")] {
        s.run("sch.place.part", json!({"sheet": 0, "at": [x * MIL, 5000 * MIL], "part": "RES-0603", "designator": d})).unwrap();
        wire(s, (x + 200, 5000), (x + 600, 5000));
        label(s, (x + 400, 5000), text);
    }
}

#[test]
fn one_name_spelled_two_ways_is_one_net_with_a_warning_of_its_own() {
    let mut s = top();
    two_spellings(&mut s);
    let v = violations(&mut s, "net_name_spelling");
    assert_eq!(v.len(), 1, "{:?}", kinds(&mut s));
    assert!(v[0]["severity"] == "warning" && v[0]["message"].as_str().unwrap().starts_with("M1_NCS is also spelled M1_nCS") && v[0]["items"].as_array().unwrap().len() == 2, "{}", v[0]);
    assert!(violations(&mut s, "net_short").is_empty());
}

#[test]
fn a_net_with_two_names_is_a_warning_at_its_labels() {
    let mut s = top();
    pin_wire(&mut s);
    assert!(violations(&mut s, "net_short").is_empty());
    let mut s = top();
    two_names(&mut s);
    let v = violations(&mut s, "net_short");
    assert_eq!((v.len(), &v[0]["severity"]), (1, &json!("warning")));
    assert_eq!(v[0]["items"].as_array().unwrap().len(), 3, "both labels and the wire that joins them: {}", v[0]);
    // A marker anywhere on a wire of the net covers what is about the whole net.
    let p = pin(&s, "1");
    s.run("sch.place.no_erc", json!({"sheet": 0, "at": [p.0 - 2500 * MIL, p.1], "violation": "net_short"})).unwrap();
    assert!(violations(&mut s, "net_short").is_empty());
}

#[test]
fn a_net_short_marker_waives_it_on_the_sheet_where_the_names_meet() {
    let mut s = crate::session();
    for name in ["One", "Two"] {
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
    }
    s.run("sch.set_net_scope", json!({"scope": "Global"})).unwrap();
    part(&mut s, 0, 2000, "RES-0603", "R2");
    let p0 = placed(&s)[&("R2".to_string(), "1".to_string())].at;
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [p0.x, p0.y], "text": "A"})).unwrap();
    part(&mut s, 1, 2000, "RES-0603", "R1");
    let p1 = placed(&s)[&("R1".to_string(), "1".to_string())].at;
    for text in ["A", "B"] {
        s.run("sch.place.net_label", json!({"sheet": 1, "at": [p1.x, p1.y], "text": text})).unwrap();
    }
    let v = violations(&mut s, "net_short");
    assert!(v.len() == 1 && v[0]["at"]["x"] == p1.x && v[0]["at"]["y"] == p1.y, "{v:?}");
    assert_eq!(v[0]["items"][0]["sheet"], json!(1), "{v:?}");
    s.run("sch.place.no_erc", json!({"sheet": 1, "at": [p1.x, p1.y], "violation": "net_short"})).unwrap();
    assert!(violations(&mut s, "net_short").is_empty());
}

#[test]
fn a_hidden_pin_named_only_digits_is_reported_unconnected_unless_no_connect() {
    let mut s = top();
    part(&mut s, 0, 2000, "RES-0603", "R1");
    edit(&mut s, "R1", |c| {
        let p = &mut c.symbol.pins[0];
        (p.hidden, p.name, p.electrical) = (true, "1".into(), PinType::Power);
    });
    let v = violations(&mut s, "unconnected_pin");
    assert_eq!(v.len(), 1, "{v:?}");
    let message = v[0]["message"].as_str().unwrap();
    assert!(message.contains("R1.1") && message.contains("is not connected to anything"), "{message}");
    assert!(violations(&mut s, "hidden_net_added").is_empty());
    assert!(violations(&mut s, "hidden_pin_joined").is_empty());
    edit(&mut s, "R1", |c| c.symbol.pins[0].no_connect = true);
    assert!(violations(&mut s, "unconnected_pin").is_empty());
}

#[test]
fn hidden_pins_are_said_once_for_each_part_and_net() {
    let mut s = top();
    hidden(&mut s);
    edit(&mut s, "R1", |c| {
        c.symbol.pins[1].hidden = true;
        c.symbol.pins[1].hidden_net = Some("VDD".into());
    });
    let v = violations(&mut s, "hidden_net_added");
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0]["message"].as_str().unwrap().contains("hidden pins R1.1, R1.2"), "{}", v[0]);
    // Pins that are drawn are never reported.
    edit(&mut s, "R1", |c| c.symbol.pins.iter_mut().for_each(|p| p.hidden = false));
    let k = kinds(&mut s);
    assert!(!k.iter().any(|k| k.starts_with("hidden_")), "{k:?}");
}

#[test]
fn a_pair_wired_to_both_pins_of_each_part_is_quiet() {
    let mut s = top();
    half_a_pair(&mut s);
    let v = violations(&mut s, "diff_pair_unconnected_pin");
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0]["message"].as_str().unwrap().contains("U1.2 (D-)"), "{}", v[0]);
    let at = placed(&s)[&("U1".to_string(), "2".to_string())].at;
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [at.x, at.y], "text": "USB_N"})).unwrap();
    let k = kinds(&mut s);
    assert!(!k.iter().any(|k| k.starts_with("diff_pair")), "{k:?}");
}

/// A net on the wrong pin of a part is not the same mistake as a net that misses the part.
#[test]
fn a_pair_on_a_wrong_pin_is_said_once_and_names_both_pins() {
    let mut s = top();
    on_another_pin(&mut s);
    let v = violations(&mut s, "diff_pair_wrong_pin");
    assert!(v.len() == 1 && v[0]["severity"] == "error", "{v:?}");
    let message = v[0]["message"].as_str().unwrap();
    assert!(message.contains("net USB_N is on U1.3") && message.contains("pin U1.2 (D-)"), "{message}");
    assert!(violations(&mut s, "diff_pair_unconnected_pin").is_empty());
}

#[test]
fn a_hierarchy_without_a_loop_and_objects_on_a_millimetre_grid_are_quiet() {
    let mut s = top();
    child(&mut s);
    assert!(violations(&mut s, "circular_sheets").is_empty());
    for (x, y) in [("12.7mm", "10.1mm"), ("1010mil", "990mil"), ("1025mil", "2.5mm")] {
        s.run("sch.place.port", json!({"sheet": 0, "at": [x, y], "name": "P"})).unwrap();
    }
    // 1025 mil by 2.5 mm is on neither grid.
    assert_eq!(violations(&mut s, "off_grid").len(), 1);
}

#[test]
fn a_generic_marker_covers_every_kind_at_its_spot_and_a_list_covers_what_it_names() {
    // Two outputs and a power pin on one net: a conflict of outputs, and one of pin types.
    let build = || {
        let mut s = top();
        chain(&mut s, &[("RES-0603", "U1"), ("RES-0603", "U2")]);
        kind_of(&mut s, "U1", "2", PinType::Output);
        kind_of(&mut s, "U2", "1", PinType::Power);
        kind_of(&mut s, "U1", "1", PinType::Input);
        s
    };
    let mut s = build();
    let found = |s: &mut Session| {
        let mut k = kinds(s);
        k.retain(|k| ["pin_conflict", "unconnected_pin"].contains(&k.as_str()));
        k
    };
    assert_eq!(found(&mut s), ["unconnected_pin", "pin_conflict"]);
    // A generic marker on the output takes it out of the conflict; the open input stays.
    s.run("sch.place.no_erc", json!({"pin": "U1.2"})).unwrap();
    assert_eq!(found(&mut s), ["unconnected_pin"]);
    let mut s = build();
    let id = s.run("sch.place.no_erc", json!({"pin": "U1.2", "violation": ["no_load", "Conflicting pin types"]})).unwrap()["id"].clone();
    assert_eq!(found(&mut s), ["unconnected_pin"]);
    let stored = s.project.sheets[0].items.iter().find(|i| json!(i.id.0) == id).unwrap();
    assert!(matches!(&stored.kind, sch::Kind::NoErc { violation: Some(v), .. } if v == "no_load,pin_conflict"), "{stored:?}");
    let mut s = build();
    let id = s.run("sch.place.no_erc", json!({"pin": "U1.2", "violation": "no_load"})).unwrap()["id"].clone();
    assert_eq!(found(&mut s).len(), 2, "a marker for another kind waives nothing here");
    // What a placed marker waives can be changed, back to everything as well.
    let set = |s: &mut Session, to: serde_json::Value| s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "violation", "value": to})).map_err(|e| e.to_string());
    set(&mut s, json!(["pin_conflict"])).unwrap();
    assert_eq!(found(&mut s), ["unconnected_pin"]);
    assert!(set(&mut s, json!("loud")).unwrap_err().contains("`loud`"));
    set(&mut s, json!("no_load")).unwrap();
    assert_eq!(found(&mut s).len(), 2);
    set(&mut s, json!("")).unwrap();
    assert_eq!(found(&mut s), ["unconnected_pin"]);
    let e = s.run("sch.place.no_erc", json!({"pin": "U1.2", "violation": "no_load, loud"})).unwrap_err().to_string();
    assert!(e.contains("`loud`") && e.contains("sch.erc.options"), "{e}");
}

/// Sheet entries go by the matrix too: against pins, ports and each other.
#[test]
fn a_sheet_entry_is_compared_with_what_shares_its_net() {
    let mut s = top();
    child(&mut s);
    let sheet = &s.project.sheets[0];
    let at = sheet.items.iter().find_map(|i| if let sch::Kind::SheetSymbol(ss) = &i.kind { Some(coppercraft_connect::entry_point(ss, &ss.entries[0])) } else { None }).unwrap();
    // A wire from the input entry to a port, first an input port: a signal passed on downwards.
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[at.x, at.y], [at.x - 1000 * MIL, at.y]]})).unwrap();
    let id = s.run("sch.place.port", json!({"sheet": 0, "at": [at.x - 1000 * MIL, at.y], "name": "FEED", "io": "input"})).unwrap()["id"].clone();
    assert!(violations(&mut s, "connection_problem").is_empty(), "{:?}", violations(&mut s, "connection_problem"));
    s.run("sch.erc.set_matrix", json!({"a": "Input Port", "b": "Input Sheet Entry", "level": "Fatal Error"})).unwrap();
    let v = violations(&mut s, "connection_problem");
    assert_eq!((v.len(), &v[0]["severity"]), (1, &json!("fatal")), "{v:?}");
    let both = v[0]["message"].as_str().unwrap();
    assert!(both.contains("input port FEED") && both.contains("input sheet entry IN of sheet symbol Sub"), "{both}");
    assert!(v[0]["items"].as_array().unwrap().iter().any(|i| i["id"] == id));
}

#[test]
fn an_unwired_supply_pin_warns_unless_the_project_says_otherwise() {
    let mut s = top();
    chain(&mut s, &[("RES-0603", "U1"), ("RES-0603", "U2")]);
    kind_of(&mut s, "U1", "1", PinType::Power);
    let v = violations(&mut s, "unconnected_pin");
    assert_eq!(v.len(), 1, "the supply pin, and not the passive one: {v:?}");
    assert_eq!((v[0]["severity"].as_str(), v[0]["items"][0]["pin"].as_str()), (Some("warning"), Some("U1.1")));
    // A saved matrix keeps what it says.
    s.run("sch.erc.set_matrix", json!({"a": "Power", "b": "Unconnected", "level": "No Report"})).unwrap();
    assert!(s.project.params.iter().any(|p| p.name == "ErcMatrix"));
    assert_eq!(violations(&mut s, "unconnected_pin").len(), 0);
    s.run("sch.erc.set_matrix", json!({"a": "Power", "b": "Unconnected", "level": "Warning"})).unwrap();
    // Wired to a supply, or hidden and joined to one by name, it is not open; nor is a supply's own output.
    let at = placed(&s)[&("U1".to_string(), "1".to_string())].at;
    s.run("sch.place.power_port", json!({"sheet": 0, "at": [at.x, at.y], "net": "VDD"})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_pin").len(), 0);
    kind_of(&mut s, "U2", "2", PinType::PowerOutput);
    assert_eq!(violations(&mut s, "unconnected_pin").len(), 0);
    kind_of(&mut s, "U2", "2", PinType::Power);
    assert_eq!(violations(&mut s, "unconnected_pin").len(), 1);
    edit(&mut s, "U2", |c| {
        let p = c.symbol.pins.iter_mut().find(|p| p.number == "2").unwrap();
        (p.hidden, p.hidden_net) = (true, Some("VDD".into()));
    });
    assert_eq!(violations(&mut s, "unconnected_pin").len(), 0);
}

#[test]
fn a_bus_has_one_type_at_its_entry_and_its_port() {
    let found = |name, entry, port| {
        let mut s = top();
        bus_below(&mut s, name, entry, port);
        violations(&mut s, "bus_type_mismatch")
    };
    let v = found("D[0..7]", "output", "input");
    assert_eq!(v.len(), 1);
    assert_eq!(v[0]["message"], "bus D[0..7] has type output at its sheet entry on Top but input at its port on Sub");
    assert_eq!(found("Repeat(D[0..7])", "bidirectional", "input").len(), 1);
    // The same type on both, a type nobody has chosen, and one net on its own are all fine.
    for (name, entry, port) in [("D[0..7]", "input", "input"), ("D[0..7]", "unspecified", "input"), ("D[0..7]", "output", "unspecified"), ("CLK", "output", "input")] {
        assert_eq!(found(name, entry, port).len(), 0, "{name} {entry} {port}");
    }
}

#[test]
fn display_modes_are_compared_with_normal_whichever_is_shown() {
    let found = |s: &mut Session| ["extra_mode_pin", "missing_mode_pin"].map(|k| violations(s, k).first().map(|v| v["message"].as_str().unwrap().split(" of ").nth(1).unwrap().split_once(' ').unwrap().1.to_string()));
    let mut s = top();
    second_mode(&mut s, &["1", "3", "4"]);
    assert_eq!(found(&mut s), [Some("has 2 extra pins against Normal: 3, 4".to_string()), Some("has 1 missing pin against Normal: 2".to_string())]);
    // The same two drawings with the alternate one shown.
    edit(&mut s, "R1", |c| c.symbol.modes = Some(sch::DisplayModes { shown: 1, others: [(0, vec!["1".into()])].into() }));
    assert_eq!(found(&mut s), [Some("has 1 extra pin against Normal: 2".to_string()), None]);
    // The pins agree, or the part has one mode only.
    let mut s = top();
    second_mode(&mut s, &["2", "1"]);
    assert_eq!(found(&mut s), [None, None]);
    edit(&mut s, "R1", |c| c.symbol.modes = None);
    assert_eq!(found(&mut s), [None, None]);
}

#[test]
fn a_net_parameter_has_one_type() {
    let mut s = top();
    typed_twice(&mut s, "Integer");
    s.run("sch.erc.set_level", json!({"kind": "parameter_value_conflict", "level": "Warning"})).unwrap();
    let v = violations(&mut s, "parameter_type_conflict");
    assert_eq!((v.len(), v[0]["severity"].as_str()), (1, Some("error")));
    assert_eq!(v[0]["message"], "net N1: MaxCurrent is of type String in one directive and Integer in another");
    assert_eq!(violations(&mut s, "parameter_value_conflict").len(), 0, "the values are the same, and types come first");
    // The fix it names leaves one directive with the parameter, and its type.
    s.run("sch.tools.set_net_parameter", json!({"net": "N1", "name": "MaxCurrent", "value": "4", "type": "Integer"})).unwrap();
    assert_eq!(violations(&mut s, "parameter_type_conflict").len(), 0);
    let types = |s: &Session| s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::ParameterSet(p) = &i.kind { Some(p.type_of("maxcurrent")) } else { None }).collect::<Vec<_>>();
    assert_eq!(types(&s), [sch::ParamType::Integer]);
    s.run("sch.tools.set_net_parameter", json!({"net": "N1", "name": "MaxCurrent", "value": "5"})).unwrap();
    assert_eq!(types(&s), [sch::ParamType::Integer], "a new value keeps the type");
    // A value that is not of the type, and a type nobody knows, are refused with what to give.
    for (value, kind, says) in [("lots", "Float", "a number"), ("3", "Boolean", "True or False"), ("3", "Colour", "String, Boolean, Integer or Float")] {
        let e = s.run("sch.tools.set_net_parameter", json!({"net": "N1", "name": "MaxCurrent", "value": value, "type": kind})).unwrap_err().to_string();
        assert!(e.contains("MaxCurrent") && e.contains(says), "{e}");
    }
    // Two directives that agree.
    let mut s = top();
    typed_twice(&mut s, "String");
    assert_eq!(violations(&mut s, "parameter_type_conflict").len(), 0);
}

/// Two resistors whose pins 2 are named DP and DN, and wires across from the first net to the second.
#[test]
fn the_wire_that_joins_two_named_nets_is_named() {
    let mut s = top();
    part(&mut s, 0, 2000, "RES-0603", "R1");
    let p = pin(&s, "2");
    s.run("sch.place.part", json!({"sheet": 0, "at": [2000 * MIL, 3000 * MIL], "part": "RES-0603", "designator": "R2"})).unwrap();
    let wire = |s: &mut Session, a: (i64, i64), b: (i64, i64)| s.run("sch.place.wire", json!({"sheet": 0, "points": [[a.0, a.1], [b.0, b.1]]})).unwrap();
    let up = 1000 * MIL;
    for (name, y) in [("DN", p.1), ("DP", p.1 + up)] {
        wire(&mut s, (p.0, y), (p.0 + 3000 * MIL, y));
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [p.0 + 500 * MIL, y], "text": name})).unwrap();
    }
    let across = |s: &mut Session, dx: i64| {
        wire(s, (p.0 + dx * MIL, p.1), (p.0 + dx * MIL, p.1 + up));
        s.project.sheets[0].items.last().map(|i| i.id.0)
    };
    let short = |s: &mut Session| crate::commands::check::erc(&s.project).into_iter().find(|v| v.kind == "net_short").expect("DP and DN are one net");
    let one = across(&mut s, 2000);
    let v = short(&mut s);
    assert_eq!(v.items.last().map(|r| r.id), one, "{v:?}");
    assert!(v.message.starts_with("Wire joins DN and DP at (") && v.fix.contains("delete that wire"), "{v:?}");
    // With a second wire across, neither alone joins them, so none is blamed.
    across(&mut s, 2500);
    let v = short(&mut s);
    assert!(!v.fix.contains("delete that wire"), "{v:?}");
}

/// Two ports of one type have a kind and a level of their own, and older markers still cover them.
#[test]
fn two_input_ports_on_one_net_are_similar_objects() {
    let mut s = top();
    for (x, name) in [(1000, "A"), (2000, "B")] {
        port(&mut s, x, "input", name);
    }
    wire(&mut s, (900, 1000), (2500, 1000));
    let v = violations(&mut s, "similar_objects");
    assert_eq!((v.len(), &v[0]["types"], v[0]["items"].as_array().unwrap().len()), (1, &json!(["Input Port", "Input Port"]), 2), "{v:?}");
    assert!(violations(&mut s, "connection_problem").is_empty());
    s.run("sch.erc.set_level", json!({"kind": "similar_objects", "level": "Fatal Error"})).unwrap();
    assert_eq!(violations(&mut s, "similar_objects")[0]["severity"], "fatal");
    s.run("sch.place.no_erc", json!({"sheet": 0, "at": [v[0]["at"]["x"], v[0]["at"]["y"]], "violation": "connection_problem"})).unwrap();
    assert!(violations(&mut s, "similar_objects").is_empty());
}

/// Only the power ports wired to a port on their sheet, however the wires go, and not where power
/// ports stay on their sheet anyway.
#[test]
fn a_power_port_wired_to_a_port_is_named_with_it() {
    let mut s = top();
    port(&mut s, 1000, "unspecified", "VIN");
    for (a, b) in [((1000, 1000), (500, 1000)), ((500, 500), (500, 1500)), ((3000, 1000), (3000, 1500))] {
        wire(&mut s, a, b);
    }
    for (x, y) in [(500, 1500), (500, 500), (3000, 1500)] {
        s.run("sch.place.power_port", json!({"sheet": 0, "at": [x * MIL, y * MIL], "net": "VCC"})).unwrap();
    }
    // Nothing comes apart until a sheet has the supply by a power port alone.
    assert!(violations(&mut s, "power_scope").is_empty());
    s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
    s.run("sch.place.power_port", json!({"sheet": 1, "at": [500 * MIL, 500 * MIL], "net": "VCC"})).unwrap();
    let v = violations(&mut s, "power_scope");
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v.iter().all(|v| v["severity"] == "warning" && v["at"]["x"] == 500 * MIL && v["message"].as_str().unwrap().contains("port VIN")), "{v:?}");
    s.run("sch.set_net_scope", json!({"scope": "StrictHierarchical"})).unwrap();
    assert!(violations(&mut s, "power_scope").is_empty());
}

/// Parts still called `U?` are different parts, so their pins are not one pin; annotated, they are.
#[test]
fn parts_without_a_number_do_not_share_their_pins() {
    let mut s = top();
    split_pin(&mut s);
    assert_eq!(violations(&mut s, "pin_on_two_nets").len(), 1);
    components(&mut s, |_, c| c.designator = "U?".into());
    assert!(violations(&mut s, "pin_on_two_nets").is_empty());
}

#[test]
fn a_supply_on_a_port_or_sheet_entry_explains_the_unspecified_type_or_power_port() {
    let port_hint = "a supply goes through a port whose I/O Type is Unspecified, or joins by a power port of the same name";
    let entry_hint = "a supply goes through a sheet entry whose I/O Type is Unspecified, or joins by a power port of the same name";
    let mut s = top();
    pin_wire(&mut s);
    kind_of(&mut s, "R1", "1", PinType::Power);
    let p = pin(&s, "1");
    s.run("sch.place.port", json!({"sheet": 0, "at": [p.0 - 3000 * MIL, p.1], "io": "input", "name": "SUP"})).unwrap();
    let v = violations(&mut s, "connection_problem");
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0]["message"].as_str().unwrap().contains("input port SUP") && v[0]["message"].as_str().unwrap().ends_with("shares a net with Power pin R1.1"), "{}", v[0]);
    assert!(v[0]["fix"].as_str().unwrap().starts_with(port_hint), "{}", v[0]);

    let mut s = top();
    let sym = child(&mut s);
    s.run("sch.sheet_entry.set", json!({"sheet": 0, "id": sym["id"], "entry": 0, "io": "output"})).unwrap();
    let at = s.project.sheets[0].items.iter().find_map(|i| if let sch::Kind::SheetSymbol(ss) = &i.kind { Some(coppercraft_connect::entry_point(ss, &ss.entries[0])) } else { None }).unwrap();
    pin_wire(&mut s);
    kind_of(&mut s, "R1", "1", PinType::Power);
    let p = pin(&s, "1");
    let end = (p.0 - 3000 * MIL, p.1);
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[end.0, end.1], [at.x, end.1]]})).unwrap();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[at.x, end.1], [at.x, at.y]]})).unwrap();
    let v = violations(&mut s, "connection_problem");
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0]["message"].as_str().unwrap().contains("output sheet entry IN of sheet symbol Sub") && v[0]["message"].as_str().unwrap().ends_with("shares a net with Power pin R1.1"), "{}", v[0]);
    assert!(v[0]["fix"].as_str().unwrap().starts_with(entry_hint), "{}", v[0]);

    let mut s = top();
    pin_wire(&mut s);
    kind_of(&mut s, "R1", "1", PinType::Output);
    let p = pin(&s, "1");
    s.run("sch.place.port", json!({"sheet": 0, "at": [p.0 - 3000 * MIL, p.1], "io": "input", "name": "SIG"})).unwrap();
    let v = violations(&mut s, "connection_problem");
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0]["message"].as_str().unwrap().contains("input port SIG") && v[0]["message"].as_str().unwrap().ends_with("shares a net with Output pin R1.1"), "{}", v[0]);
    assert!(!v[0]["fix"].as_str().unwrap().contains("a supply goes through"), "{}", v[0]);
}

/// Joined by place, W0 would join D0 to D3. Altium does so with labelled wires, and that is a short.
#[test]
fn a_bus_that_would_be_shorted_is_said_with_what_to_do() {
    let mut s = crate::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["1000mil", "8000mil"]]})).unwrap();
    for (y, name) in [(2000, "W[0..3]"), (4000, "D[0..3]"), (6000, "D[3..0]")] {
        s.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", format!("{y}mil")], "name": name})).unwrap();
    }
    let said = |s: &mut Session, what: &str| s.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| v["message"].as_str().unwrap().contains(what)).cloned().collect::<Vec<_>>();
    let apart = said(&mut s, "is left apart from");
    assert!(apart.len() == 1 && apart[0]["message"].as_str().unwrap().starts_with("port W[0..3] at") && apart[0]["fix"].as_str().unwrap().contains("the net label the message names"), "{apart:?}");
    assert!(said(&mut s, "shorted together").is_empty());
    s.project.sheets[0].imported = 1;
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "7000mil"], ["2000mil", "7000mil"]]})).unwrap();
    label(&mut s, (1500, 7000), "D0");
    let short = said(&mut s, "shorted together");
    assert!(short.len() == 1 && short[0]["kind"] == "bus_short" && short[0]["severity"] == "error" && short[0]["message"].as_str().unwrap().contains("W0 and W3 are"), "{short:?}");
}
