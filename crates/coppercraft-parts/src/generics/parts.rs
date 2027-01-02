//! Choices of a generic part that differ only in size or in which pin is which. Every pinout
//! here was read from the datasheet that `generics.txt` names beside it.

use crate::generate::{capacitor_symbol, ic, ic_symbol, label, nmos_symbol, npn_symbol, part, pin_header, resistor_symbol};
use crate::devices::{pmos_symbol, pnp_symbol};
use crate::generate::Side::{self, Bottom, Left, Right};
use crate::{Part, packages as pk, stdlib};
use coppercraft_model::pcb::Footprint;
use coppercraft_model::sch::Symbol;

/// The names of `pins` in the order of `names`, as the pin numbers a symbol function takes:
/// "GSD" asked for G, D and S gives 1, 3 and 2.
pub(super) fn numbers<'a>(order: &str, names: [char; 3]) -> [&'a str; 3] {
    names.map(|n| match order.find(n) { Some(0) => "1", Some(1) => "2", Some(2) => "3", _ => panic!("no pin {n} in {order}") })
}

pub(super) fn said(order: &str) -> String {
    order.chars().enumerate().map(|(i, c)| format!("{} {c}", i + 1)).collect::<Vec<_>>().join(", ")
}

/// A part on a footprint typed from a drawing, which it names.
pub(super) fn drawn(id: &str, prefix: &str, description: &str, symbol: Symbol, d: pk::Drawn) -> Part {
    Part {
        footprint_source: Some(serde_json::json!({"kind": "package_drawing", "document": d.source})),
        checked_against: d.source.into(),
        ..ic(id, prefix, description, symbol, d.footprint)
    }
}

type Draw = fn(&str, &str, &str) -> Symbol;
/// Packages, each with the pin orders it comes in.
type Orders = &'static [(&'static str, &'static [&'static str])];

fn transistors(v: &mut Vec<Part>) {
    const BJT: Orders = &[("SOT23", &["BEC", "EBC"]), ("SOT323", &["BEC", "EBC"]), ("SOT223", &["BCE"]), ("TO92", &["EBC", "CBE", "ECB"])];
    const FET: Orders = &[("SOT23", &["GSD", "GDS", "DSG", "SDG"]), ("SOT323", &["GSD"]), ("SOT223", &["GDS"]), ("TO252", &["GDS"]), ("TO263", &["GDS"]), ("TO220", &["GDS"])];
    let kinds: [(&str, &str, Draw, [char; 3], Orders); 4] = [
        ("NPN", "NPN transistor", npn_symbol, ['B', 'C', 'E'], BJT),
        ("PNP", "PNP transistor", pnp_symbol, ['B', 'C', 'E'], BJT),
        ("NMOS", "N-channel MOSFET", nmos_symbol, ['G', 'D', 'S'], FET),
        ("PMOS", "P-channel MOSFET", pmos_symbol, ['G', 'D', 'S'], FET),
    ];
    for (id, name, draw, pins, packages) in kinds {
        for (package, orders) in packages {
            for order in *orders {
                let [a, b, c] = numbers(order, pins);
                v.push(on(package, &format!("{package}-{id}-{order}"), "Q", &|p| format!("{name}, {p}: {}", said(order)), draw(a, b, c)));
            }
        }
    }
}

/// A 3-pin part in `package`; `what` describes it, given the package's name.
fn on(package: &str, id: &str, prefix: &str, what: &dyn Fn(&str) -> String, symbol: Symbol) -> Part {
    match package {
        "SOT23" => drawn(id, prefix, &what("SOT-23"), symbol, pk::sot23_drawn()),
        "SOT323" => drawn(id, prefix, &what("SOT-323"), symbol, pk::sot323()),
        "TO92" => drawn(id, prefix, &what("TO-92"), symbol, pk::to92()),
        "TO220" => drawn(id, prefix, &what("TO-220"), symbol, pk::to220()),
        "TO263" => drawn(id, prefix, &what("D2PAK"), symbol, pk::d2pak()),
        "SOT89" => ic(id, prefix, &what("SOT-89"), symbol, pk::sot89()),
        "SOT223" => ic(id, prefix, &what("SOT-223"), symbol, pk::sot223()),
        "TO252" => ic(id, prefix, &what("DPAK"), symbol, pk::to252()),
        _ => panic!("no 3-pin package {package}"),
    }
}

/// Two transistors in one SOT-363, each drawn on its own; `pins` are control, upper and lower.
fn duals(v: &mut Vec<Part>) {
    let kinds: [(&str, &str, Draw, [[&str; 3]; 2]); 2] = [
        ("SOT363-DUAL-NPN", "Dual NPN transistor, SOT-363", npn_symbol, [["5", "3", "4"], ["2", "6", "1"]]),
        ("SOT363-DUAL-NMOS", "Dual N-channel MOSFET, SOT-363", nmos_symbol, [["2", "6", "1"], ["5", "3", "4"]]),
    ];
    for (id, what, draw, pins) in kinds {
        let units: Vec<Symbol> = pins.iter().enumerate().map(|(i, [a, b, c])| {
            let mut s = draw(a, b, c);
            s.pins.iter_mut().for_each(|p| p.name = format!("{}{}", p.name, i + 1));
            s
        }).collect();
        v.push(Part { units: units.clone(), ..ic(id, "Q", what, units[0].clone(), pk::sot363()) });
    }
}

/// The parts to place when the pinout is left for later: a symbol whose pins are numbered by what
/// they do, and no footprint, so it cannot go on a board. The value is the generic's name, which
/// still reads well once a pinout is chosen.
pub fn later() -> &'static [Part] {
    static PARTS: std::sync::OnceLock<Vec<Part>> = std::sync::OnceLock::new();
    PARTS.get_or_init(later_parts)
}

fn later_parts() -> Vec<Part> {
    let part = |id: &str, prefix: &str, what: &str, mut symbol: Symbol| {
        symbol.pins.iter_mut().for_each(|p| p.hide_number = true);
        crate::generate::part(id, prefix, &format!("{what}, pinout not chosen yet"), what, symbol, Footprint::default())
    };
    let regulator = |id: &str, what: &str, pins: &[&str]| part(id, "U", what, ic_symbol(&pins.iter().map(|p| (*p, *p, side(p))).collect::<Vec<_>>()));
    let mut v = vec![
        part("NPN-LATER", "Q", "NPN transistor", npn_symbol("B", "C", "E")),
        part("PNP-LATER", "Q", "PNP transistor", pnp_symbol("B", "C", "E")),
        part("NMOS-LATER", "Q", "N-channel MOSFET", nmos_symbol("G", "D", "S")),
        part("PMOS-LATER", "Q", "P-channel MOSFET", pmos_symbol("G", "D", "S")),
        regulator("REG-LATER", "Fixed regulator", &["IN", "GND", "OUT"]),
        regulator("REG-ADJ-LATER", "Adjustable regulator", &["IN", "ADJ", "OUT"]),
        regulator("LDO-EN-LATER", "Regulator with enable", &["IN", "EN", "GND", "OUT"]),
    ];
    v.extend(super::diodes::later(&part));
    v
}

fn side(name: &str) -> Side {
    match name { "IN" | "EN" => Left, "OUT" => Right, _ => Bottom }
}

/// The description's pin list and the symbol of a regulator with `pins` in the order of their numbers.
fn regulator_symbol(pins: &[&str]) -> (String, Symbol) {
    let numbers: Vec<String> = (1..=pins.len()).map(|n| n.to_string()).collect();
    // Inputs first, so they sit above the enable whatever their numbers are.
    let mut rows: Vec<(&str, &str, Side)> = pins.iter().zip(&numbers).map(|(p, n)| (*p, n.as_str(), side(p))).collect();
    rows.sort_by_key(|r| ["IN", "EN", "GND", "ADJ", "NC", "OUT"].iter().position(|n| *n == r.0));
    (pins.iter().zip(&numbers).map(|(p, n)| format!("{n} {p}")).collect::<Vec<_>>().join(", "), ic_symbol(&rows))
}

fn regulators(v: &mut Vec<Part>) {
    let (fixed, adjustable, negative) = ("Fixed regulator", "Adjustable regulator", "Negative regulator");
    for (id, what, package, pins) in [
        ("LDO-SOT23-3", fixed, "SOT23", ["GND", "OUT", "IN"]),
        ("LDO-SOT23-3", fixed, "SOT23", ["OUT", "IN", "GND"]),
        ("REG-SOT89", fixed, "SOT89", ["GND", "IN", "OUT"]),
        ("REG-SOT89", fixed, "SOT89", ["OUT", "GND", "IN"]),
        ("REG-SOT223", fixed, "SOT223", ["GND", "OUT", "IN"]),
        ("REG-SOT223", fixed, "SOT223", ["IN", "GND", "OUT"]),
        ("REG-TO252", fixed, "TO252", ["GND", "OUT", "IN"]),
        ("REG-TO263", fixed, "TO263", ["GND", "OUT", "IN"]),
        ("REG-TO263", fixed, "TO263", ["IN", "GND", "OUT"]),
        ("REG-TO220", fixed, "TO220", ["IN", "GND", "OUT"]),
        ("REG-TO220", fixed, "TO220", ["GND", "OUT", "IN"]),
        ("REG-TO92", fixed, "TO92", ["OUT", "GND", "IN"]),
        ("REG-SOT223", adjustable, "SOT223", ["ADJ", "OUT", "IN"]),
        ("REG-TO252", adjustable, "TO252", ["ADJ", "OUT", "IN"]),
        ("REG-TO263", adjustable, "TO263", ["ADJ", "OUT", "IN"]),
        ("REG-TO220", adjustable, "TO220", ["ADJ", "OUT", "IN"]),
        ("REG-NEG-TO263", negative, "TO263", ["GND", "IN", "OUT"]),
        ("REG-NEG-TO220", negative, "TO220", ["GND", "IN", "OUT"]),
    ] {
        let (said, symbol) = regulator_symbol(&pins);
        v.push(on(package, &format!("{id}-{}", pins.join("-")), "U", &|p| format!("{what}, {p}: {said}"), symbol));
    }
    for pins in [["OUT", "GND", "IN", "NC", "EN"], ["GND", "IN", "OUT", "NC", "EN"]] {
        let (said, symbol) = regulator_symbol(&pins);
        v.push(drawn(&format!("LDO-SOT23-5-{}", pins.join("-")), "U", &format!("Regulator with enable, SOT-23-5: {said}"), symbol, pk::sot23_5_6(5)));
    }
}

/// The chip sizes that had parts for single values only, on the same pads as those.
fn chips(v: &mut Vec<Part>) {
    let resistors = ("RES", "Resistor", "10k", resistor_symbol(), ["0201", "1210", "1812", "2010", "2512"].as_slice());
    let capacitors = ("CAP", "Capacitor", "100n", capacitor_symbol(), ["0201", "1210", "1812"].as_slice());
    for (id, name, value, drawing, sizes) in [resistors, capacitors] {
        for size in sizes {
            let (footprint, source) = stdlib::chip_fp(size);
            let mut symbol = drawing.clone();
            label(&mut symbol, 80.0);
            v.push(Part { footprint_source: Some(source), ..part(&format!("{id}-{size}"), &id[..1], &format!("{name}, {size}"), value, symbol, footprint) });
        }
    }
}

pub(crate) fn all() -> Vec<Part> {
    let mut v = vec![];
    chips(&mut v);
    transistors(&mut v);
    duals(&mut v);
    super::diodes::all(&mut v);
    regulators(&mut v);
    // The sizes `generate::all` leaves out, from the same function.
    for (rows, cols) in (1..=2).flat_map(|r| (1..=40).map(move |c| (r, c))) {
        if !(rows == 1 && (2..=4).contains(&cols) || rows == 2 && [3, 4, 5, 8].contains(&cols)) { v.push(pin_header(rows, cols)) }
    }
    v
}
