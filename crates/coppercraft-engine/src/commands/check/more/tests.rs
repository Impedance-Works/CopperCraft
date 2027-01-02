//! Each new kind fires on a small sheet, names the spot, and a No ERC marker there waives it.

use super::bus::{Bus, bus};
use crate::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};

mod harness;
mod nets;

const MIL: i64 = 25_400;

fn top() -> Session {
    let mut s = crate::session();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    s
}

fn violations(s: &mut Session, kind: &str) -> Vec<Value> {
    s.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == kind).cloned().collect()
}

fn kinds(s: &mut Session) -> Vec<String> {
    s.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().map(|v| v["kind"].as_str().unwrap().to_string()).collect()
}

fn wire(s: &mut Session, a: (i64, i64), b: (i64, i64)) {
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[a.0 * MIL, a.1 * MIL], [b.0 * MIL, b.1 * MIL]]})).unwrap();
}

fn label(s: &mut Session, at: (i64, i64), text: &str) {
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [at.0 * MIL, at.1 * MIL], "text": text})).unwrap();
}

/// A wire from (1000, 1000) to (3000, 1000) mil named N, so its ends are meant.
fn named_wire(s: &mut Session) {
    wire(s, (1000, 1000), (3000, 1000));
    label(s, (1100, 1000), "N");
}

fn components(s: &mut Session, mut edit: impl FnMut(usize, &mut sch::Component)) {
    let parts = s.project.sheets[0].items.iter_mut().filter_map(|i| if let sch::Kind::Component(c) = &mut i.kind { Some(c) } else { None });
    for (i, c) in parts.enumerate() {
        edit(i, c);
    }
}

fn pin(s: &Session, pin: &str) -> (i64, i64) {
    let at = super::super::pins(&s.project)[&("R1".to_string(), pin.to_string())].at;
    (at.x, at.y)
}

/// R1 with a wire 3000 mil to the left out of pin 1, named N1: a net with a pin, so directives on
/// it land on a net. Returns pin 1; `x - k * MIL` is on the wire.
fn pin_wire(s: &mut Session) -> (i64, i64) {
    s.run("sch.place.part", json!({"sheet": 0, "at": ["5000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
    let p = pin(s, "1");
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.0, p.1], [p.0 - 3000 * MIL, p.1]]})).unwrap();
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [p.0 - 200 * MIL, p.1], "text": "N1"})).unwrap();
    p
}

fn set(s: &mut Session, at: (i64, i64), params: Value) {
    s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [at.0, at.1], "params": params})).unwrap();
}

fn pair(s: &mut Session, at: (i64, i64), name: &str, polarity: &str) {
    s.run("sch.place.directives.differential_pair", json!({"sheet": 0, "at": [at.0, at.1], "name": name, "polarity": polarity})).unwrap();
}

fn spi(s: &mut Session) -> sch::HarnessConnector {
    s.run("sch.harness.type", json!({"name": "SPI", "signals": ["SCK", "MOSI"]})).unwrap();
    s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "type": "SPI", "side": "right"})).unwrap();
    s.project.sheets[0].items.iter().find_map(|i| if let sch::Kind::HarnessConnector(c) = &i.kind { Some(c.clone()) } else { None }).unwrap()
}

fn connectors(s: &mut Session, type_name: &str) {
    for item in &mut s.project.sheets[0].items {
        if let sch::Kind::HarnessConnector(c) = &mut item.kind {
            c.type_name = type_name.into();
        }
    }
}

/// Two SPI connectors on one signal harness, the first with an entry CS that its type and the other lack.
fn two_connectors(s: &mut Session) {
    s.run("sch.harness.type", json!({"name": "SPI", "signals": ["SCK", "MOSI"]})).unwrap();
    let a = s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI"})).unwrap();
    s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["3000mil", "2000mil"], "type": "SPI", "side": "left"})).unwrap();
    s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["2000mil", "1700mil"], ["3000mil", "1700mil"]]})).unwrap();
    s.run("sch.place.harness_entry", json!({"sheet": 0, "id": a["id"], "name": "CS"})).unwrap();
}

/// A sheet symbol Sub on Top with entry IN, and its sheet below with port IN.
fn child(s: &mut Session) -> Value {
    let sym = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": [{"name": "IN", "side": "left", "offset": "200mil", "io": "input"}]})).unwrap();
    s.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": sym["id"]})).unwrap();
    sym
}

fn port(s: &mut Session, x: i64, io: &str, name: &str) {
    s.run("sch.place.port", json!({"sheet": 0, "at": [x * MIL, 1000 * MIL], "io": io, "name": name})).unwrap();
}

/// An input and an unspecified port named SIG on one wire.
fn two_ports(s: &mut Session) {
    port(s, 1000, "input", "SIG");
    port(s, 2000, "unspecified", "SIG");
    wire(s, (900, 1000), (2500, 1000));
}

/// R1 from a library part whose footprint has lost pad 2.
fn no_pad_2(s: &mut Session) {
    s.run("sch.place.part", json!({"sheet": 0, "at": ["5000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
    let part = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
    part.footprint.items.retain(|i| !matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2"));
}

/// A 4-pin header J1 with a wire named VBUS straight down its first pins: past all but the last,
/// which it ends on, when `stop` is 0. Otherwise it starts and ends on pins 1 and 2.
fn header(s: &mut Session, stop: i64) -> Vec<(i64, i64)> {
    s.run("sch.place.part", json!({"sheet": 0, "at": ["5000mil", "3000mil"], "part": "HDR-1x04-2.54", "designator": "J1"})).unwrap();
    let pins = super::super::pins(&s.project);
    let ends: Vec<(i64, i64)> = ["1", "2", "3", "4"].map(|n| pins[&("J1".to_string(), n.to_string())].at).iter().map(|p| (p.x, p.y)).collect();
    let (first, last) = if stop == 0 { ((ends[0].0, ends[0].1 + 300 * MIL), ends[3]) } else { (ends[0], ends[1]) };
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[first.0, first.1], [last.0, last.1]]})).unwrap();
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [first.0, first.1], "text": "VBUS"})).unwrap();
    ends
}

type Fixture = fn(&mut Session);

/// One sheet per kind a No ERC marker can waive.
fn waivable() -> Vec<(&'static str, Fixture)> {
    vec![
        ("bus_range_syntax", |s| {
            named_wire(s);
            label(s, (1500, 1000), "D[0.7]");
        }),
        ("bus_illegal_range", |s| {
            named_wire(s);
            label(s, (1500, 1000), "D[-1..3]");
        }),
        ("bus_ordering", |s| {
            named_wire(s);
            label(s, (1500, 1000), "A[0..7]");
            label(s, (2500, 1000), "A[7..0]");
        }),
        ("bus_index_out_of_range", |s| {
            s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "3000mil"], ["3000mil", "3000mil"]]})).unwrap();
            label(s, (1500, 3000), "P[0..3]");
            s.run("sch.place.bus_entry", json!({"sheet": 0, "at": ["2100mil", "2900mil"], "dir": "up_left"})).unwrap();
            wire(s, (2100, 2900), (2800, 2900));
            label(s, (2500, 2900), "P9");
        }),
        ("bus_wire_mismatch", |s| {
            s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "3000mil"], ["3000mil", "3000mil"]]})).unwrap();
            wire(s, (2000, 3000), (2000, 2000));
        }),
        ("floating_net_label", |s| label(s, (1500, 3000), "LOOSE")),
        ("floating_power_object", |s| {
            s.run("sch.place.power_port", json!({"sheet": 0, "at": ["1500mil", "3000mil"], "net": "VCC"})).unwrap();
        }),
        ("unconnected_wire", |s| wire(s, (1000, 1000), (3000, 1000))),
        ("floating_directive", |s| set(s, (2000 * MIL, 4000 * MIL), json!({"Width": "10mil"}))),
        ("net_parameter_no_name", |s| {
            let p = pin_wire(s);
            // The command refuses an empty name; a file can still hold one.
            set(s, (p.0 - 1000 * MIL, p.1), json!({"Width": "5"}));
            for item in &mut s.project.sheets[0].items {
                if let sch::Kind::ParameterSet(x) = &mut item.kind {
                    x.params[0].name = String::new();
                }
            }
        }),
        ("net_parameter_no_value", |s| {
            let p = pin_wire(s);
            set(s, (p.0 - 1000 * MIL, p.1), json!({"Width": ""}));
        }),
        ("parameter_value_conflict", |s| {
            let p = pin_wire(s);
            set(s, (p.0 - 1000 * MIL, p.1), json!({"Width": "10mil"}));
            set(s, (p.0 - 2000 * MIL, p.1), json!({"Width": "20mil"}));
        }),
        ("diff_pair_missing_negative", |s| {
            let p = pin_wire(s);
            pair(s, (p.0 - 1000 * MIL, p.1), "USB", "positive");
        }),
        ("diff_pair_missing_positive", |s| {
            let p = pin_wire(s);
            pair(s, (p.0 - 1000 * MIL, p.1), "USB", "negative");
        }),
        ("diff_pair_multiple", |s| {
            let p = pin_wire(s);
            pair(s, (p.0 - 1000 * MIL, p.1), "USB", "positive");
            pair(s, (p.0 - 2000 * MIL, p.1), "ETH", "positive");
        }),
        ("diff_pair_polarity_inverted", |s| {
            s.run("sch.place.part", json!({"sheet": 0, "at": ["5000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
            components(s, |_, c| {
                c.symbol.pins[0].name = "D+".into();
                c.symbol.pins[1].name = "D-".into();
            });
            // Pin 1 (D+) gets the negative net, pin 2 (D-) the positive one.
            let (p1, p2) = (pin(s, "1"), pin(s, "2"));
            for (p, other, net, polarity) in [(p1, p2, "USB_N", "negative"), (p2, p1, "USB_P", "positive")] {
                let (dx, dy) = ((p.0 - other.0).signum() * MIL, (p.1 - other.1).signum() * MIL);
                s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.0, p.1], [p.0 + 600 * dx, p.1 + 600 * dy]]})).unwrap();
                s.run("sch.place.net_label", json!({"sheet": 0, "at": [p.0 + 200 * dx, p.1 + 200 * dy], "text": net})).unwrap();
                pair(s, (p.0 + 400 * dx, p.1 + 400 * dy), "USB", polarity);
            }
        }),
        ("missing_child_sheet", |s| {
            s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Nowhere", "file": "Nowhere.SchDoc", "entries": []})).unwrap();
        }),
        ("ambiguous_sheet_path", |s| {
            for name in ["One", "Two"] {
                s.run("sch.sheet.add", json!({"name": name})).unwrap();
            }
            s.project.sheets[1].file = "Sub.SchDoc".into();
            s.project.sheets[2].file = "Sub.kicad_sch".into();
            s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.sch", "entries": []})).unwrap();
        }),
        ("sheet_name_clash", |s| {
            s.run("sch.sheet.add", json!({"name": "Sub"})).unwrap();
            for x in ["1000mil", "5000mil"] {
                s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": [x, "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": []})).unwrap();
            }
        }),
        ("sheet_symbol_duplicate_entry", |s| {
            let entry = |offset: &str| json!({"name": "IN", "side": "left", "offset": offset, "io": "input"});
            s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": [entry("200mil"), entry("400mil")]})).unwrap();
        }),
        ("port_not_linked", |s| {
            child(s);
            s.run("sch.place.port", json!({"sheet": 1, "at": ["3000mil", "1000mil"], "name": "NOPE"})).unwrap();
        }),
        ("duplicate_ports", |s| {
            s.run("sch.erc.set_level", json!({"kind": "duplicate_ports", "level": "Warning"})).unwrap();
            for x in ["1000mil", "3000mil"] {
                s.run("sch.place.port", json!({"sheet": 0, "at": [x, "1000mil"], "name": "CLK"})).unwrap();
            }
        }),
        ("component_duplicate_pins", |s| {
            s.run("sch.place.part", json!({"sheet": 0, "at": ["2000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
            components(s, |_, c| c.symbol.pins.push(c.symbol.pins[0].clone()));
        }),
        ("pin_visibility_mismatch", |s| {
            for (x, d) in [("2000mil", "R1"), ("5000mil", "R2")] {
                s.run("sch.place.part", json!({"sheet": 0, "at": [x, "2000mil"], "part": "RES-0603", "designator": d})).unwrap();
            }
            components(s, |i, c| {
                c.designator = "R1".into();
                c.symbol.pins[0].hidden = i == 0;
            });
        }),
        ("harness_missing_type", |s| {
            spi(s);
            connectors(s, "");
        }),
        ("harness_unknown_type", |s| {
            spi(s);
            connectors(s, "NoSuchType");
        }),
        ("harness_on_wire", |s| {
            s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]})).unwrap();
            wire(s, (2000, 1000), (2000, 2000));
        }),
        ("bus_on_harness", |s| {
            s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]})).unwrap();
            s.run("sch.place.bus", json!({"sheet": 0, "points": [["2000mil", "1000mil"], ["2000mil", "2000mil"]]})).unwrap();
        }),
        ("harness_on_bus", |s| {
            s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]})).unwrap();
            s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["2000mil", "1000mil"], ["2000mil", "2000mil"]]})).unwrap();
        }),
        ("harness_invalid_connection", |s| {
            let e = coppercraft_connect::harness::exit_point(&spi(s));
            s.run("sch.place.wire", json!({"sheet": 0, "points": [[e.x, e.y], [e.x + 500 * MIL, e.y]]})).unwrap();
        }),
        ("harness_unconnected_entry", |s| {
            spi(s);
        }),
        ("port_no_match", |s| port(s, 3000, "input", "LONE")),
        ("unconnected_object", |s| port(s, 3000, "input", "LONE")),
        ("connection_problem", two_ports),
        ("similar_objects", |s| {
            port(s, 1000, "input", "A");
            port(s, 2000, "input", "B");
            wire(s, (900, 1000), (2500, 1000));
        }),
        ("power_scope", |s| {
            port(s, 1000, "unspecified", "VIN");
            wire(s, (1000, 1000), (500, 1000));
            wire(s, (500, 1000), (500, 1500));
            s.run("sch.place.power_port", json!({"sheet": 0, "at": ["500mil", "1500mil"], "net": "VCC"})).unwrap();
            s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
            s.run("sch.place.power_port", json!({"sheet": 1, "at": ["500mil", "1500mil"], "net": "VCC"})).unwrap();
        }),
        ("invalid_pin_mapping", no_pad_2),
        ("harness_entry_unmatched", two_connectors),
        ("harness_type_mismatch", two_connectors),
        ("harness_dangling", |s| {
            s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["500mil", "500mil"], ["900mil", "500mil"]]})).unwrap();
        }),
        ("repeated_sheet", |s| {
            child(s);
            s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "name": "Repeat(Ch, 4, 1)", "file": "Sub.SchDoc", "entries": []})).unwrap();
        }),
        ("duplicate_sheet_index", |s| {
            child(s);
            for (y, name) in [("3000mil", "Repeat(A, 1, 2)"), ("5000mil", "Repeat(B, 2, 3)")] {
                s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", y], "name": name, "file": "Sub.SchDoc", "entries": []})).unwrap();
            }
        }),
        ("under_title_block", |s| {
            let (_, block) = coppercraft_model::frame::drawing_area(&s.project, &s.project.sheets[0]).unwrap();
            let at = [(block.min.x + block.max.x) / 2, (block.min.y + block.max.y) / 2];
            s.run("sch.place.net_label", json!({"sheet": 0, "at": at, "text": "UNDER"})).unwrap();
        }),
        ("missing_unit", |s| {
            s.run("sch.place.part", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "part": "OPAMP-DUAL-SOIC8", "designator": "U1", "unit": 1})).unwrap();
        }),
        ("wire_over_pin", |s| {
            header(s, 0);
            // Leave one pin crossed: a marker waives only its own.
            for pin in ["J1.2", "J1.3"] {
                s.run("sch.place.no_erc", json!({"pin": pin, "violation": "wire_over_pin"})).unwrap();
            }
        }),
        ("corner_on_wire", |s| {
            wire(s, (1000, 1000), (3000, 1000));
            s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "2000mil"], ["2000mil", "1000mil"], ["2500mil", "2000mil"]]})).unwrap();
        }),
    ]
}

#[test]
fn each_new_kind_fires_with_a_place_and_a_fix_and_a_no_erc_marker_waives_it() {
    let cases: Vec<_> = waivable().into_iter().chain(nets::waivable()).collect();
    let mut failures: Vec<String> = vec![];
    for (kind, build) in &cases {
        let mut s = top();
        build(&mut s);
        if ["parameter_value_conflict", "overlapping_text", "overlapping_objects"].contains(kind) {
            assert!(violations(&mut s, kind).is_empty(), "{kind} is off until it is asked for");
            s.run("sch.erc.set_level", json!({"kind": kind, "level": "Warning"})).unwrap();
        }
        let found = violations(&mut s, kind);
        let Some(v) = found.first() else {
            failures.push(format!("{kind}: does not fire: {:?}", kinds(&mut s)));
            continue;
        };
        if v["title"] != super::title(kind) || v["fix"].as_str().is_none_or(str::is_empty) || v["at"].is_null() || v["objects"].as_array().is_none_or(Vec::is_empty) {
            failures.push(format!("{kind}: needs a title, a fix, a place and its objects: {v}"));
        }
        let marker = json!({"sheet": v["items"][0]["sheet"], "at": [v["at"]["x"], v["at"]["y"]], "violation": kind});
        if let Err(e) = s.run("sch.place.no_erc", marker) {
            failures.push(format!("{kind}: marker refused: {e}"));
        } else if violations(&mut s, kind).len() >= found.len() {
            failures.push(format!("{kind}: a No ERC marker at its place does not waive it"));
        }
    }
    assert!(failures.is_empty(), "{} kinds fail:\n{}", failures.len(), failures.join("\n"));
    // Every kind a marker can newly be told to waive has a fixture above.
    let old = ["unconnected_pin", "single_pin_net", "undriven_input", "power_without_source", "output_conflict", "pin_conflict", "wire_through_pin", "sheet_entry_no_port", "bus_width_mismatch", "connections"];
    for (rule, _) in super::NO_ERC_RULES.iter().filter(|r| !old.contains(&r.0)) {
        assert!(cases.iter().any(|c| c.0 == *rule), "no fixture for {rule}");
        assert_ne!(super::title(rule), *rule, "{rule} has a name in Project Options");
    }
}

#[test]
fn project_wide_kinds_fire() {
    let mut s = top();
    s.run("sch.harness.type", json!({"name": "SPI", "signals": ["SCK", "MOSI"]})).unwrap();
    s.project.harness_types.push(sch::HarnessType { name: "SPI".into(), signals: vec!["SCK".into()] });
    let v = violations(&mut s, "harness_conflicting_definition");
    assert_eq!(v.len(), 1, "{:?}", kinds(&mut s));
    assert!(v[0]["message"].as_str().unwrap().contains("SPI") && v[0]["fix"].as_str().unwrap().contains("sch.harness.type"));

    let mut s = top();
    s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
    s.project.sheets[0].file = "One.SchDoc".into();
    s.project.sheets[1].file = "one.schdoc".into();
    assert_eq!(violations(&mut s, "duplicate_project_files").len(), 1);

    // A second sheet with a circuit and no sheet symbol above it, beside a real hierarchy.
    let mut s = top();
    child(&mut s);
    assert!(violations(&mut s, "multiple_top_level").is_empty(), "{:?}", kinds(&mut s));
    s.run("sch.sheet.add", json!({"name": "Stray"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 2, "at": ["2000mil", "2000mil"], "part": "RES-0603", "designator": "R9"})).unwrap();
    let v = violations(&mut s, "multiple_top_level");
    assert_eq!(v.len(), 1);
    assert!(v[0]["message"].as_str().unwrap().contains("Top, Stray"), "{}", v[0]);
}

/// The file is there, but so is one of that name in a folder that no symbol names.
#[test]
fn a_symbol_whose_file_name_two_folders_have_is_in_doubt_until_both_are_named() {
    let mut s = top();
    for name in ["One", "Two"] {
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
    }
    s.project.sheets[1].file = "Sub.SchDoc".into();
    s.project.sheets[2].file = "B/Sub.SchDoc".into();
    let symbol = |s: &mut Session, x: &str, file: &str| s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": [x, "3000mil"], "name": file, "file": file, "entries": []})).unwrap();
    symbol(&mut s, "1000mil", "Sub.SchDoc");
    let found = violations(&mut s, "ambiguous_sheet_path");
    assert!(found.len() == 1 && found[0]["message"].as_str().unwrap().contains("Two in B/Sub.SchDoc"), "{found:?}");
    symbol(&mut s, "5000mil", "B\\Sub.SchDoc");
    assert_eq!(violations(&mut s, "ambiguous_sheet_path"), Vec::<Value>::new());
}

/// A bus on one side of a harness and a wire on the other: said at the wire's connector.
#[test]
fn a_harness_entry_whose_ends_do_not_match_is_said_at_its_connector() {
    let mut s = top();
    for (x, side) in [("1000mil", "right"), ("4000mil", "left")] {
        s.run("sch.place.harness_connector", json!({"sheet": 0, "at": [x, "3000mil"], "size": ["1000mil", "1000mil"], "type": "LCD", "side": side, "entries": ["D[0..1]"]})).unwrap();
    }
    s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["2000mil", "2500mil"], ["4000mil", "2500mil"]]})).unwrap();
    s.run("sch.place.bus", json!({"sheet": 0, "points": [["500mil", "2800mil"], ["1000mil", "2800mil"]]})).unwrap();
    wire(&mut s, (5000, 2800), (5500, 2800));
    let found: Vec<Value> = violations(&mut s, "netlist").into_iter().filter(|v| v["message"].as_str().unwrap().contains("not on a bus")).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["at"], json!({"x": 5000 * MIL, "y": 2800 * MIL}));
    assert!(found[0]["fix"].as_str().unwrap().contains("draw a bus"));
}

#[test]
fn bus_names_are_classified() {
    assert_eq!(bus("D0"), Bus::Plain);
    assert_eq!(bus("D[0..7]"), Bus::Range { prefix: "D", first: 0, last: 7, suffix: "" });
    assert_eq!(bus("D[7..0]"), Bus::Range { prefix: "D", first: 7, last: 0, suffix: "" });
    // The compiler expands text after the range too: D0_A to D7_A.
    assert_eq!(bus("D[0..7]_A"), Bus::Range { prefix: "D", first: 0, last: 7, suffix: "_A" });
    assert_eq!(coppercraft_connect::expand("D[0..7]_A").len(), 8);
    for bad in ["D[0.1]", "D[1-0]", "D[0,1]", "D[..1]", "D[0..]", "D[0..7", "[0..7]", "D0]", "D[0..1][2..3]"] {
        assert_eq!(bus(bad), Bus::Syntax, "{bad}");
    }
    assert_eq!(bus("D[-1..3]"), Bus::Negative);
    assert_eq!((bus("D[0..4096]"), bus("D[0..999999999]")), (Bus::Wide, Bus::Wide));
    assert!(matches!(bus("D[4095..0]"), Bus::Range { .. }));
}

#[test]
fn a_range_one_wide_and_a_bus_with_a_suffix_are_not_bus_mistakes() {
    let mut s = top();
    s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]})).unwrap();
    // One wide has no direction, so it does not run against A[7..0]; a suffix is a valid bus.
    for (x, text) in [(1500, "A[3..3]"), (2000, "A[7..0]"), (2500, "D[0..7]_A")] {
        label(&mut s, (x, 1000), text);
    }
    let k = kinds(&mut s);
    assert!(!k.iter().any(|x| x.starts_with("bus_")), "{k:?}");
}

#[test]
fn labels_and_power_ports_float_only_where_the_netlist_drops_them() {
    let mut s = top();
    s.run("sch.place.part", json!({"sheet": 0, "at": ["5000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
    let (p1, p2) = (pin(&s, "1"), pin(&s, "2"));
    // On a pin end with no wire: both name the pin's net.
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [p1.0, p1.1], "text": "SIG"})).unwrap();
    s.run("sch.place.power_port", json!({"sheet": 0, "at": [p2.0, p2.1], "net": "GND"})).unwrap();
    // A label on a signal harness names the harness.
    s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["1000mil", "5000mil"], ["3000mil", "5000mil"]]})).unwrap();
    label(&mut s, (2000, 5000), "CTRL");
    let k = kinds(&mut s);
    assert!(!k.iter().any(|x| x == "floating_net_label" || x == "floating_power_object"), "{k:?}");
    let nets = coppercraft_connect::netlist(&s.project);
    assert!(nets.get("SIG").is_some() && nets.get("GND").is_some(), "the labels the check accepts are nets");
    // A power port on a signal harness connects nothing: a harness is not a wire.
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["2500mil", "5000mil"], "net": "VCC"})).unwrap();
    assert_eq!(violations(&mut s, "floating_power_object").len(), 1);
}

#[test]
fn ports_that_join_by_name_need_no_sheet_entry() {
    let port = |s: &mut Session, name: &str| s.run("sch.place.port", json!({"sheet": 1, "at": ["3000mil", "1000mil"], "name": name})).unwrap();
    // An off-sheet connector joins its name on every sheet.
    let mut s = top();
    child(&mut s);
    let id = port(&mut s, "LINK")["id"].as_u64().unwrap();
    for item in &mut s.project.sheets[1].items {
        let own = item.id.0 == id;
        if let sch::Kind::Port(x) = &mut item.kind && own {
            x.io = sch::PortIo::OffSheet;
        }
    }
    assert!(violations(&mut s, "port_not_linked").is_empty());
    // With ports global, a port joins its name everywhere; in a hierarchy it needs its entry.
    let mut s = top();
    child(&mut s);
    port(&mut s, "NOPE");
    s.run("sch.set_net_scope", json!({"scope": "Flat"})).unwrap();
    assert!(violations(&mut s, "port_not_linked").is_empty());
    s.run("sch.set_net_scope", json!({"scope": "Hierarchical"})).unwrap();
    let v = violations(&mut s, "port_not_linked");
    assert_eq!(v.len(), 1, "IN has its entry, NOPE has none");
    assert!(v[0]["message"].as_str().unwrap().contains("NOPE") && v[0]["fix"].as_str().unwrap().contains("sch.place.sheet_entry"));
    // No sheet symbol anywhere: ports are how flat sheets join.
    let mut s = top();
    s.run("sch.sheet.add", json!({"name": "Second"})).unwrap();
    port(&mut s, "NOPE");
    assert!(violations(&mut s, "port_not_linked").is_empty());
}

#[test]
fn markers_on_a_wire_or_for_connections_cover_more_than_their_own_point() {
    // A marker in the middle of a wire waives the wire's open ends.
    let mut s = top();
    wire(&mut s, (1000, 1000), (3000, 1000));
    assert_eq!(violations(&mut s, "unconnected_wire").len(), 2);
    s.run("sch.place.no_erc", json!({"sheet": 0, "at": ["2000mil", "1000mil"], "violation": "unconnected_wire"})).unwrap();
    assert!(violations(&mut s, "unconnected_wire").is_empty());
    // An end a rounding error off another wire is on it, as in the netlist.
    let mut s = top();
    wire(&mut s, (1000, 1000), (3000, 1000));
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[2000 * MIL, 1000 * MIL + 275], [2000 * MIL, 2000 * MIL]]})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_wire").len(), 3);
    // `connections` waives the pin and wiring kinds at its pin, and nothing else.
    let mut s = top();
    s.run("sch.place.part", json!({"sheet": 0, "at": ["2000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
    label(&mut s, (1500, 4000), "LOOSE");
    s.run("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Error"})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_pin").len(), 2);
    s.run("sch.place.no_erc", json!({"pin": "R1.1", "violation": "connections"})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_pin").len(), 1, "only the marked pin");
    s.run("sch.place.no_erc", json!({"sheet": 0, "at": ["1500mil", "4000mil"], "violation": "connections"})).unwrap();
    assert_eq!(violations(&mut s, "floating_net_label").len(), 1, "a floating label is not a connection violation");
}

#[test]
fn a_marker_on_a_pin_end_stays_on_that_pin() {
    let mut s = top();
    s.run("sch.place.part", json!({"sheet": 0, "at": ["5000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
    let p = pin(&s, "1");
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.0, p.1], [p.0 - 3000 * MIL, p.1]]})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_wire").len(), 1);
    s.run("sch.place.no_erc", json!({"pin": "R1.1"})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_wire").len(), 1, "the marker on the pin does not cover the far end of its wire");
}

#[test]
fn a_wire_that_joins_two_names_has_a_place_and_the_level_set_for_it() {
    let mut s = top();
    pin_wire(&mut s);
    let p = pin(&s, "1");
    // Out of the side of N1 to a wire named DP, 1.5 mil short of it: Altium joins that too.
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.0 - 1000 * MIL, p.1], [p.0 - 1000 * MIL, p.1 + 1000 * MIL - 38_100]]})).unwrap();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.0 - 2000 * MIL, p.1 + 1000 * MIL], [p.0, p.1 + 1000 * MIL]]})).unwrap();
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [p.0 - 1500 * MIL, p.1 + 1000 * MIL], "text": "DP"})).unwrap();
    let v = violations(&mut s, "net_short");
    assert_eq!(v.len(), 1, "{:?}", kinds(&mut s));
    let message = v[0]["message"].as_str().unwrap();
    assert!(message.starts_with("Wire joins DP and N1 at (") && message.ends_with(" on Top"), "{message}");
    assert!(v[0]["severity"] == "warning" && v[0]["at"]["x"] == p.0 - 1000 * MIL && v[0]["items"].as_array().unwrap().len() == 3, "{}", v[0]);
    assert_eq!(violations(&mut s, "unconnected_wire").len(), 0, "an end 1.5 mil off a wire is on it");
    s.project.params.push(coppercraft_model::Param { name: "ErcLevel.net_short".into(), value: "Error".into() });
    assert_eq!(violations(&mut s, "net_short")[0]["severity"], "error");
}

#[test]
fn a_unit_placed_twice_is_a_duplicate_sub_part() {
    let mut s = top();
    for (x, d) in [("2000mil", "U1"), ("5000mil", "U2")] {
        s.run("sch.place.part", json!({"sheet": 0, "at": [x, "2000mil"], "part": "RES-0603", "designator": d})).unwrap();
    }
    components(&mut s, |_, c| {
        c.designator = "U1".into();
        c.part_count = 2;
        c.part = 1;
    });
    let k = kinds(&mut s);
    assert!(k.iter().any(|x| x == "duplicate_sub_parts") && !k.iter().any(|x| x == "duplicate_designator"), "{k:?}");
}

#[test]
fn waived_violations_are_listed_on_request_and_not_counted() {
    let mut s = top();
    label(&mut s, (1500, 3000), "LOOSE");
    s.run("sch.place.no_erc", json!({"sheet": 0, "at": ["1500mil", "3000mil"], "violation": "floating_net_label"})).unwrap();
    let plain = s.run("sch.erc", json!({})).unwrap();
    assert!(plain.get("suppressed").is_none());
    assert!(!plain["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "floating_net_label"));
    let all = s.run("sch.erc", json!({"show_suppressed": true})).unwrap();
    let waived = all["suppressed"].as_array().unwrap();
    assert_eq!(waived.len(), 1);
    assert_eq!(waived[0]["kind"], "floating_net_label");
    assert_eq!(waived[0]["title"], "Floating net labels");
    assert_eq!(all["violations"], plain["violations"], "waived rows are apart from the live ones");
    assert_eq!((&all["errors"], &all["warnings"]), (&plain["errors"], &plain["warnings"]));
}

#[test]
fn a_lone_port_is_unmatched_and_unconnected_at_the_level_the_project_sets() {
    let mut s = top();
    port(&mut s, 3000, "input", "LONE");
    let (lone, loose) = (violations(&mut s, "port_no_match"), violations(&mut s, "unconnected_object"));
    assert_eq!((lone.len(), loose.len()), (1, 1), "{:?}", kinds(&mut s));
    assert!(lone[0]["message"].as_str().unwrap().contains("port LONE on Top") && lone[0]["fix"].as_str().unwrap().contains("sch.place.port"), "{}", lone[0]);
    // An input port against Unconnected is a warning in the connection matrix; an output port is not reported.
    assert_eq!(loose[0]["severity"], "warning");
    port(&mut s, 6000, "output", "OUT");
    assert_eq!(violations(&mut s, "unconnected_object").len(), 1);
    s.run("sch.erc.set_level", json!({"kind": "port_no_match", "level": "Error"})).unwrap();
    assert_eq!(violations(&mut s, "port_no_match")[0]["severity"], "error");
    // The fix names the matrix cell that stops it for every input port, and that command runs.
    assert!(loose[0]["fix"].as_str().unwrap().contains(r#"sch.erc.set_matrix {"a": "Input Port", "b": "Unconnected", "level": "No Report"}"#), "{}", loose[0]);
    s.run("sch.erc.set_matrix", json!({"a": "Input Port", "b": "Unconnected", "level": "No Report"})).unwrap();
    assert!(violations(&mut s, "unconnected_object").is_empty());
    s.run("sch.erc.set_matrix", json!({"a": "Output Port", "b": "Unconnected", "level": "Error"})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_object")[0]["severity"], "error");
    s.run("sch.erc.set_level", json!({"kind": "unconnected_object", "level": "No Report"})).unwrap();
    assert!(violations(&mut s, "unconnected_object").is_empty());
    // A second port of the name answers the first, and a wire on a port connects it.
    let mut s = top();
    port(&mut s, 1000, "input", "SIG");
    port(&mut s, 2000, "output", "SIG");
    wire(&mut s, (900, 1000), (2500, 1000));
    s.run("sch.erc.set_level", json!({"kind": "connection_problem", "level": "Warning"})).unwrap();
    let k = kinds(&mut s);
    assert!(!k.iter().any(|k| ["port_no_match", "unconnected_object", "connection_problem"].contains(&k.as_str())), "{k:?}");
}

#[test]
fn port_types_are_compared_on_one_sheet_only_and_by_the_connection_matrix() {
    let mut s = top();
    two_ports(&mut s);
    assert_eq!(violations(&mut s, "connection_problem")[0]["severity"], "warning", "the level of the matrix cell");
    s.run("sch.erc.set_level", json!({"kind": "connection_problem", "level": "Error"})).unwrap();
    let bad = violations(&mut s, "connection_problem");
    assert_eq!(bad.len(), 1, "{bad:?}");
    assert_eq!(bad[0]["severity"], "error");
    assert!(bad[0]["message"].as_str().unwrap().contains("input port SIG on Top") && bad[0]["message"].as_str().unwrap().contains("unspecified port SIG"), "{}", bad[0]);
    assert_eq!(bad[0]["items"].as_array().unwrap().len(), 2);
    // A pair the connection matrix does not report is left out.
    s.run("sch.erc.set_matrix", json!({"a": "Input Port", "b": "Unspecified Port", "level": "No Report"})).unwrap();
    assert!(violations(&mut s, "connection_problem").is_empty());
    // An output pin on the sheet of an input port drives what the port brings in.
    let mut s = top();
    pin_wire(&mut s);
    components(&mut s, |_, c| c.symbol.pins.iter_mut().for_each(|p| p.electrical = sch::PinType::Output));
    let p = pin(&s, "1");
    s.run("sch.place.port", json!({"sheet": 0, "at": [p.0 - 3000 * MIL, p.1], "io": "input", "name": "IN"})).unwrap();
    s.run("sch.erc.set_level", json!({"kind": "connection_problem", "level": "Warning"})).unwrap();
    let bad = violations(&mut s, "connection_problem");
    assert_eq!(bad.len(), 1, "{:?}", kinds(&mut s));
    assert!(bad[0]["message"].as_str().unwrap().contains("Output pin R1.1"), "{}", bad[0]);
    assert!(bad[0]["objects"].as_array().unwrap().iter().any(|o| o == "Pin R1.1"), "{}", bad[0]);
    // The same two port types on two sheets are how a signal leaves one and enters the other.
    let mut s = top();
    s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
    port(&mut s, 1000, "input", "SIG");
    s.run("sch.place.port", json!({"sheet": 1, "at": [1000 * MIL, 1000 * MIL], "io": "unspecified", "name": "SIG"})).unwrap();
    s.run("sch.erc.set_level", json!({"kind": "connection_problem", "level": "Warning"})).unwrap();
    assert!(violations(&mut s, "connection_problem").is_empty());
}

#[test]
fn a_sheet_entry_with_no_wire_is_unconnected() {
    let mut s = top();
    child(&mut s);
    let loose = violations(&mut s, "unconnected_object");
    let entries: Vec<&Value> = loose.iter().filter(|v| v["message"].as_str().unwrap().starts_with("sheet entry ")).collect();
    assert!(!entries.is_empty() && entries.iter().all(|v| v["severity"] == "warning" && v["fix"].as_str().unwrap().contains("sch.place.wire")), "{loose:?}");
    let at = entries[0]["at"].clone();
    let (x, y) = (at["x"].as_i64().unwrap(), at["y"].as_i64().unwrap());
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[x, y], [x - 500 * MIL, y]]})).unwrap();
    assert_eq!(violations(&mut s, "unconnected_object").iter().filter(|v| v["at"] == at).count(), 0);
}

#[test]
fn a_pin_with_no_pad_is_reported_once_for_the_footprint_the_part_goes_on_the_board_with() {
    let mut s = top();
    s.run("sch.place.part", json!({"sheet": 0, "at": ["5000mil", "2000mil"], "part": "RES-0603", "designator": "R1"})).unwrap();
    assert!(violations(&mut s, "invalid_pin_mapping").is_empty());
    let mut s = top();
    no_pad_2(&mut s);
    let found = violations(&mut s, "invalid_pin_mapping");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0]["message"].as_str().unwrap().starts_with("R1 has pins with no pad") && found[0]["message"].as_str().unwrap().ends_with(": 2"), "{}", found[0]);
    assert!(found[0]["severity"] == "error" && found[0]["fix"].as_str().unwrap().contains("sch.tools.footprint_manager.set"), "{}", found[0]);
    s.run("sch.erc.set_level", json!({"kind": "invalid_pin_mapping", "level": "Warning"})).unwrap();
    assert_eq!(violations(&mut s, "invalid_pin_mapping")[0]["severity"], "warning");
    // A part in no library has no footprint to read here, so nothing is said about its pads.
    components(&mut s, |_, c| c.lib_ref = "NOT-IN-A-LIBRARY".into());
    assert!(violations(&mut s, "invalid_pin_mapping").is_empty());
}

/// A wire drawn past the pins of a part with three or more joins them all, so ERC names the part,
/// the pins and the net. Pins a wire ends on, and pins that share a name, are meant.
#[test]
fn a_wire_over_the_pins_of_a_bigger_part_is_named() {
    let mut s = top();
    let ends = header(&mut s, 0);
    let v = violations(&mut s, "wire_over_pin");
    assert_eq!(v.len(), 1, "{:?}", kinds(&mut s));
    let message = v[0]["message"].as_str().unwrap();
    assert!(message.contains("J1.1, J1.2, J1.3") && message.contains("VBUS") && !message.contains("J1.4"), "{message}");
    assert!(v[0]["fix"].as_str().unwrap().contains("J1.1") && v[0]["severity"] == "warning", "{}", v[0]);
    components(&mut s, |_, c| c.symbol.pins.iter_mut().for_each(|p| p.name = "GND".into()));
    assert!(violations(&mut s, "wire_over_pin").is_empty(), "pins of one name are joined on purpose");

    let mut s = top();
    header(&mut s, 1);
    assert!(violations(&mut s, "wire_over_pin").is_empty(), "the wire ends on both pins");

    // The command the fix names: a corner on each pin crossed.
    let mut s = top();
    header(&mut s, 0);
    let wire = v[0]["items"][0]["id"].as_u64().unwrap();
    for (i, end) in ends[..3].iter().enumerate() {
        s.run("sch.wire.vertex", json!({"sheet": 0, "id": wire, "index": i, "split": true, "to": [end.0, end.1]})).unwrap();
    }
    assert!(violations(&mut s, "wire_over_pin").is_empty(), "the wire has a corner on every pin");
}

/// A junction or power port on a crossed pin shows the connection is meant, so only pins without
/// one warn. A junction a grid step away is not on the pin and does not settle it.
#[test]
fn a_junction_or_power_port_on_a_crossed_pin_settles_the_warning() {
    let mut s = top();
    header(&mut s, 0);
    assert_eq!(violations(&mut s, "wire_over_pin").len(), 1, "a wire over a pin alone still warns");

    let mut s = top();
    let ends = header(&mut s, 0);
    for &(x, y) in &ends[..3] {
        s.run("sch.place.manual_junction", json!({"sheet": 0, "at": [x, y]})).unwrap();
    }
    assert!(violations(&mut s, "wire_over_pin").is_empty(), "{:?}", kinds(&mut s));
    let nets = coppercraft_connect::netlist(&s.project);
    for n in ["1", "2", "3"] {
        assert_eq!(nets.net_of("J1", n), Some("VBUS"), "J1.{n} is on the wire's net through its junction");
    }

    let mut s = top();
    let ends = header(&mut s, 0);
    for &(x, y) in &ends[..3] {
        s.run("sch.place.power_port", json!({"sheet": 0, "at": [x, y], "net": "VBUS"})).unwrap();
    }
    assert!(violations(&mut s, "wire_over_pin").is_empty(), "{:?}", kinds(&mut s));
    let nets = coppercraft_connect::netlist(&s.project);
    for n in ["1", "2", "3"] {
        assert_eq!(nets.net_of("J1", n), Some("VBUS"), "J1.{n} is on the wire's net through its power port");
    }

    let mut s = top();
    let ends = header(&mut s, 0);
    for &(x, y) in &ends[..3] {
        s.run("sch.place.manual_junction", json!({"sheet": 0, "at": [x + 100 * MIL, y]})).unwrap();
    }
    let v = violations(&mut s, "wire_over_pin");
    assert_eq!(v.len(), 1, "a junction one grid step away is not on the pin: {:?}", kinds(&mut s));
    assert!(v[0]["message"].as_str().unwrap().contains("J1.1, J1.2, J1.3"), "{}", v[0]);

    let mut s = top();
    let ends = header(&mut s, 0);
    s.run("sch.place.manual_junction", json!({"sheet": 0, "at": [ends[0].0, ends[0].1]})).unwrap();
    let v = violations(&mut s, "wire_over_pin");
    assert_eq!(v.len(), 1, "{:?}", kinds(&mut s));
    let message = v[0]["message"].as_str().unwrap();
    assert!(message.contains("J1.2, J1.3") && !message.contains("J1.1"), "{message}");
}

/// A No ERC marker on one crossed pin waives that pin only: the others are still reported (#825).
#[test]
fn a_no_erc_marker_waives_only_its_own_pin_under_a_wire() {
    let mut s = top();
    header(&mut s, 0);
    s.run("sch.place.no_erc", json!({"pin": "J1.2", "violation": "wire_over_pin"})).unwrap();
    let v = violations(&mut s, "wire_over_pin");
    assert_eq!(v.len(), 1, "{:?}", kinds(&mut s));
    let message = v[0]["message"].as_str().unwrap();
    assert!(message.contains("J1.1, J1.3") && !message.contains("J1.2") && !v[0]["fix"].as_str().unwrap().contains("J1.2"), "{}", v[0]);
    s.run("sch.place.no_erc", json!({"pin": "J1.1", "violation": "wire_over_pin"})).unwrap();
    s.run("sch.place.no_erc", json!({"pin": "J1.3", "violation": "connections"})).unwrap();
    assert!(violations(&mut s, "wire_over_pin").is_empty(), "every crossed pin is waived");
}
