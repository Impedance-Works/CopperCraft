//! Choices of a generic part that differ only in size or in which pin is which. Every pinout
//! here was read from the datasheet that `generics.txt` names beside it.

use crate::generate::{capacitor_symbol, ic, ic_symbol, label, nmos_symbol, npn_symbol, part, pin_header, resistor_symbol, sot23};
use crate::devices::{pmos_symbol, pnp_symbol};
use crate::generate::Side::{self, Bottom, Left, Right};
use crate::{Part, packages as pk, stdlib};
use coppercraft_model::pcb::Footprint;
use coppercraft_model::sch::Symbol;

/// The names of `pins` in the order of `names`, as the pin numbers a symbol function takes:
/// "GSD" asked for G, D and S gives 1, 3 and 2.
fn numbers<'a>(order: &str, names: [char; 3]) -> [&'a str; 3] {
    names.map(|n| match order.find(n) { Some(0) => "1", Some(1) => "2", Some(2) => "3", _ => panic!("no pin {n} in {order}") })
}

fn said(order: &str) -> String {
    order.chars().enumerate().map(|(i, c)| format!("{} {c}", i + 1)).collect::<Vec<_>>().join(", ")
}

type Draw = fn(&str, &str, &str) -> Symbol;

fn transistors(v: &mut Vec<Part>) {
    let kinds: [(&str, &str, Draw, [char; 3], &[&str]); 4] = [
        ("NPN", "NPN transistor", npn_symbol, ['B', 'C', 'E'], &["EBC"]),
        ("PNP", "PNP transistor", pnp_symbol, ['B', 'C', 'E'], &["BEC", "EBC"]),
        ("NMOS", "N-channel MOSFET", nmos_symbol, ['G', 'D', 'S'], &["GDS", "DSG", "SDG"]),
        ("PMOS", "P-channel MOSFET", pmos_symbol, ['G', 'D', 'S'], &["GSD", "GDS", "DSG", "SDG"]),
    ];
    for (id, name, draw, pins, orders) in kinds {
        for order in orders {
            let [a, b, c] = numbers(order, pins);
            v.push(ic(&format!("SOT23-{id}-{order}"), "Q", &format!("{name}, SOT-23: {}", said(order)), draw(a, b, c), sot23(3)));
        }
    }
}

/// The parts to place when the pinout is left for later: a symbol whose pins are numbered by what
/// they do, and no footprint, so it cannot go on a board.
pub fn later() -> &'static [Part] {
    static PARTS: std::sync::OnceLock<Vec<Part>> = std::sync::OnceLock::new();
    PARTS.get_or_init(later_parts)
}

fn later_parts() -> Vec<Part> {
    let part = |id: &str, prefix: &str, what: &str, mut symbol: Symbol| {
        symbol.pins.iter_mut().for_each(|p| p.hide_number = true);
        ic(id, prefix, &format!("{what}, pinout not chosen yet"), symbol, Footprint::default())
    };
    let regulator = |id: &str, what: &str, pins: &[&str]| part(id, "U", what, ic_symbol(&pins.iter().map(|p| (*p, *p, side(p))).collect::<Vec<_>>()));
    vec![
        part("NPN-LATER", "Q", "NPN transistor", npn_symbol("B", "C", "E")),
        part("PNP-LATER", "Q", "PNP transistor", pnp_symbol("B", "C", "E")),
        part("NMOS-LATER", "Q", "N-channel MOSFET", nmos_symbol("G", "D", "S")),
        part("PMOS-LATER", "Q", "P-channel MOSFET", pmos_symbol("G", "D", "S")),
        regulator("REG-LATER", "Fixed regulator", &["IN", "GND", "OUT"]),
        regulator("REG-ADJ-LATER", "Adjustable regulator", &["IN", "ADJ", "OUT"]),
        regulator("LDO-EN-LATER", "Regulator with enable", &["IN", "EN", "GND", "OUT"]),
    ]
}

fn side(name: &str) -> Side {
    match name { "IN" | "EN" => Left, "OUT" => Right, _ => Bottom }
}

/// A regulator with `pins` in the order of their numbers.
fn regulator(id: &str, what: &str, package: &str, pins: &[&str], footprint: Footprint) -> Part {
    let numbers: Vec<String> = (1..=pins.len()).map(|n| n.to_string()).collect();
    // Inputs first, so they sit above the enable whatever their numbers are.
    let mut rows: Vec<(&str, &str, Side)> = pins.iter().zip(&numbers).map(|(p, n)| (*p, n.as_str(), side(p))).collect();
    rows.sort_by_key(|r| ["IN", "EN", "GND", "ADJ", "NC", "OUT"].iter().position(|n| *n == r.0));
    let said = pins.iter().zip(&numbers).map(|(p, n)| format!("{n} {p}")).collect::<Vec<_>>().join(", ");
    ic(id, "U", &format!("{what}, {package}: {said}"), ic_symbol(&rows), footprint)
}

fn regulators(v: &mut Vec<Part>) {
    let (fixed, adjustable, enable) = ("Fixed regulator", "Adjustable regulator", "Regulator with enable");
    v.push(regulator("LDO-SOT23-3-OUT-IN-GND", fixed, "SOT-23-3", &["OUT", "IN", "GND"], sot23(3)));
    v.push(regulator("REG-SOT89-GND-IN-OUT", fixed, "SOT-89", &["GND", "IN", "OUT"], pk::sot89()));
    v.push(regulator("REG-SOT223-GND-OUT-IN", fixed, "SOT-223", &["GND", "OUT", "IN"], pk::sot223()));
    v.push(regulator("REG-SOT223-IN-GND-OUT", fixed, "SOT-223", &["IN", "GND", "OUT"], pk::sot223()));
    v.push(regulator("REG-TO252-GND-OUT-IN", fixed, "DPAK", &["GND", "OUT", "IN"], pk::to252()));
    v.push(regulator("REG-SOT223-ADJ-OUT-IN", adjustable, "SOT-223", &["ADJ", "OUT", "IN"], pk::sot223()));
    v.push(regulator("REG-TO252-ADJ-OUT-IN", adjustable, "DPAK", &["ADJ", "OUT", "IN"], pk::to252()));
    v.push(regulator("LDO-SOT23-5-OUT-GND-IN-NC-EN", enable, "SOT-23-5", &["OUT", "GND", "IN", "NC", "EN"], sot23(5)));
    v.push(regulator("LDO-SOT23-5-GND-IN-OUT-NC-EN", enable, "SOT-23-5", &["GND", "IN", "OUT", "NC", "EN"], sot23(5)));
}

/// The chip sizes that had parts for single values only, on the same pads as those.
fn chips(v: &mut Vec<Part>) {
    let kinds: [(&str, &str, &str, fn() -> Symbol, &[&str]); 2] = [
        ("RES", "Resistor", "10k", resistor_symbol, &["0201", "1210", "1812", "2010", "2512"]),
        ("CAP", "Capacitor", "100n", capacitor_symbol, &["0201", "1210", "1812"]),
    ];
    for (id, name, value, draw, sizes) in kinds {
        for size in sizes {
            let (footprint, source) = stdlib::chip_fp(size);
            let mut symbol = draw();
            label(&mut symbol, 80.0);
            v.push(Part { footprint_source: Some(source), ..part(&format!("{id}-{size}"), &id[..1], &format!("{name}, {size}"), value, symbol, footprint) });
        }
    }
}

pub(crate) fn all() -> Vec<Part> {
    let mut v = vec![];
    chips(&mut v);
    transistors(&mut v);
    regulators(&mut v);
    // The sizes `generate::all` leaves out, from the same function.
    for (rows, cols) in (1..=2).flat_map(|r| (1..=40).map(move |c| (r, c))) {
        if !(rows == 1 && (2..=4).contains(&cols) || rows == 2 && [3, 4, 5, 8].contains(&cols)) { v.push(pin_header(rows, cols)) }
    }
    v
}
