//! The diodes and the shunt reference: their symbols, and one part for each package and pinout
//! that `generics.txt` lists.

use super::parts::{drawn, numbers, said};
use crate::devices::diode_symbol;
use crate::generate::{ic, label, line};
use crate::{LINE, Part, mils, packages as pk, pin, two_pin_symbol};
use coppercraft_model::geom::mil;
use coppercraft_model::sch::{Pin, Shape, Symbol};

fn triangle(points: [(f64, f64); 3]) -> Shape {
    Shape::Polygon { points: points.iter().map(|p| mils(p.0, p.1)).collect(), width: LINE, filled: true }
}

fn bent_bar(points: [(f64, f64); 4]) -> Shape {
    Shape::Polyline { points: points.iter().map(|p| mils(p.0, p.1)).collect(), width: LINE }
}

/// Anode left, cathode right, with the bar's ends bent.
fn zener_symbol() -> Symbol {
    let mut s = diode_symbol(false);
    s.shapes[1] = bent_bar([(60.0, 65.0), (40.0, 50.0), (40.0, -50.0), (20.0, -65.0)]);
    s
}

fn schottky_symbol() -> Symbol {
    diode_symbol(true)
}

fn plain_symbol() -> Symbol {
    diode_symbol(false)
}

/// Two Zener diodes against one bar: the same either way round.
fn two_way_symbol() -> Symbol {
    let shapes = vec![
        triangle([(-80.0, 50.0), (-80.0, -50.0), (0.0, 0.0)]),
        triangle([(80.0, 50.0), (80.0, -50.0), (0.0, 0.0)]),
        bent_bar([(20.0, 65.0), (0.0, 50.0), (0.0, -50.0), (-20.0, -65.0)]),
    ];
    let mut s = two_pin_symbol(shapes, ["1", "2"], ["1", "2"], 80.0);
    label(&mut s, 90.0);
    s
}

/// The diode symbol `s` with its anode and cathode on other pins, which it then shows.
fn on_pins(mut s: Symbol, anode: &str, cathode: &str) -> Symbol {
    for (p, number) in s.pins.iter_mut().zip([anode, cathode]) {
        p.number = number.into();
        p.hide_number = false;
    }
    s
}

/// The same in a package with a third lead that is connected to nothing.
fn on_three_pins(s: Symbol, anode: &str, unused: &str, cathode: &str) -> Symbol {
    let mut s = on_pins(s, anode, cathode);
    s.pins.push(pin(unused, "NC", mils(0.0, -100.0), 270.0, mil(100.0)));
    s
}

/// Two diodes in a row with their joint on the lower pin. `right` says which of them point right;
/// `pins` are the names and numbers of the left, right and lower pins.
fn pair_symbol(right: [bool; 2], pins: [(&str, &str); 3]) -> Symbol {
    let mut shapes = vec![line((0.0, 0.0), (0.0, -100.0)), Shape::Ellipse { centre: mils(0.0, 0.0), radius: mils(10.0, 10.0), width: LINE, filled: true }];
    for (x, right) in [(-100.0, right[0]), (100.0, right[1])] {
        let d = if right { 40.0 } else { -40.0 };
        shapes.push(triangle([(x - d, 50.0), (x - d, -50.0), (x + d, 0.0)]));
        shapes.push(line((x + d, 50.0), (x + d, -50.0)));
        shapes.push(line((x - 100.0, 0.0), (x - 40.0, 0.0)));
        shapes.push(line((x + 40.0, 0.0), (x + 100.0, 0.0)));
    }
    let place = [((-200.0, 0.0), 180.0), ((200.0, 0.0), 0.0), ((0.0, -100.0), 270.0)];
    let pins = pins.iter().zip(place).map(|((name, number), (at, angle))| Pin { hide_name: true, ..pin(number, name, mils(at.0, at.1), angle, mil(100.0)) }).collect();
    let mut s = Symbol { pins, shapes, ..Default::default() };
    label(&mut s, 80.0);
    s
}

/// A shunt reference such as the TL431: a Zener standing up, with the reference on its left.
pub(super) fn shunt_symbol(reference: &str, anode: &str, cathode: &str) -> Symbol {
    let shapes = vec![
        triangle([(-50.0, -40.0), (50.0, -40.0), (0.0, 40.0)]),
        bent_bar([(-65.0, 20.0), (-50.0, 40.0), (50.0, 40.0), (65.0, 60.0)]),
        line((-100.0, 0.0), (-25.0, 0.0)),
        line((0.0, 40.0), (0.0, 100.0)),
        line((0.0, -40.0), (0.0, -100.0)),
    ];
    let end = |name: &str, number: &str, at: (f64, f64), angle: f64| pin(number, name, mils(at.0, at.1), angle, mil(100.0));
    let mut s = Symbol { pins: vec![end("REF", reference, (-100.0, 0.0), 180.0), end("A", anode, (0.0, -100.0), 270.0), end("K", cathode, (0.0, 100.0), 90.0)], shapes, ..Default::default() };
    s.pins.iter_mut().for_each(|p| p.hide_name = p.name != "REF");
    label(&mut s, 0.0);
    if let Some(Shape::Text(t)) = s.shapes.last_mut() {
        t.at = mils(100.0, 0.0);
        t.justify = coppercraft_model::sch::Justify::BottomLeft;
    }
    s
}

fn singles(v: &mut Vec<Part>) {
    let kinds: [(&str, &str, fn() -> Symbol); 3] = [("D", "Diode", plain_symbol), ("SCHOTTKY", "Schottky diode", schottky_symbol), ("ZENER", "Zener diode", zener_symbol)];
    for (id, name, symbol) in kinds {
        if id != "D" {
            // The plain diodes in these packages are older and come from `devices`.
            marked(v, id, name, symbol);
        }
        for (package, d) in [("MiniMELF", pk::minimelf()), ("DO-35", pk::diode_axial("DO-35")), ("DO-41", pk::diode_axial("DO-41"))] {
            v.push(drawn(&format!("{id}-{}", package.to_uppercase()), "D", &format!("{name} in {package}, 1 cathode, 2 anode"), symbol(), d));
        }
        for (pins, [anode, unused, cathode]) in [("A-NC-K", ["1", "2", "3"]), ("NC-K-A", ["3", "1", "2"])] {
            let order = format!("{anode} anode, {cathode} cathode");
            v.push(drawn(&format!("{id}-SOT23-{pins}"), "D", &format!("{name}, SOT-23: {order}"), on_three_pins(symbol(), anode, unused, cathode), pk::sot23_drawn()));
        }
        v.push(drawn(&format!("{id}-SOT323-A-NC-K"), "D", &format!("{name}, SOT-323: 1 anode, 3 cathode"), on_three_pins(symbol(), "1", "2", "3"), pk::sot323()));
    }
}

fn marked(v: &mut Vec<Part>, id: &str, name: &str, symbol: fn() -> Symbol) {
    for (package, footprint) in [("SOD-323", pk::sod323()), ("SOD-123", pk::sod123()), ("SMA", pk::sma()), ("SMB", pk::smb()), ("SMC", pk::smc())] {
        v.push(ic(&format!("{id}-{package}"), "D", &format!("{name} in {package}, 1 cathode, 2 anode"), symbol(), footprint));
    }
}

fn pairs(v: &mut Vec<Part>) {
    for (package, draw) in [("SOT23", pk::sot23_drawn as fn() -> pk::Drawn), ("SOT323", pk::sot323)] {
        let said = package.replace("SOT", "SOT-");
        let mut add = |id: &str, what: &str, order: &str, symbol: Symbol| v.push(drawn(&format!("{id}-{package}{}", if id == "DUAL-SERIES" { format!("-{}", order.replace(' ', "-")) } else { String::new() }), "D", &format!("Dual diode, {what}, {said}"), symbol, draw()));
        for (order, a, k) in [("A K KA", "1", "2"), ("K A KA", "2", "1")] {
            add("DUAL-SERIES", "in series", order, pair_symbol([true, true], [("A", a), ("K", k), ("KA", "3")]));
        }
        add("DUAL-CC", "common cathode", "", pair_symbol([true, false], [("A1", "1"), ("A2", "2"), ("K", "3")]));
        add("DUAL-CA", "common anode", "", pair_symbol([false, true], [("K1", "1"), ("K2", "2"), ("A", "3")]));
    }
}

/// `order` is R for the reference, A and K.
fn shunts(v: &mut Vec<Part>) {
    for (package, order) in [("SOT23", "KRA"), ("SOT23", "RKA"), ("SOT89", "RAK"), ("SOT89", "KAR"), ("TO92", "RAK")] {
        let [r, a, k] = numbers(order, ['R', 'A', 'K']);
        let names = said(order).replace('R', "REF");
        let id = format!("SHUNT-{package}-{}", order.chars().map(|c| if c == 'R' { "REF".into() } else { c.to_string() }).collect::<Vec<_>>().join("-"));
        let what = format!("Shunt reference, {}: {names}", package.replacen("SOT", "SOT-", 1).replace("TO9", "TO-9"));
        let symbol = shunt_symbol(r, a, k);
        v.push(match package {
            "SOT23" => drawn(&id, "U", &what, symbol, pk::sot23_drawn()),
            "TO92" => drawn(&id, "U", &what, symbol, pk::to92()),
            _ => ic(&id, "U", &what, symbol, pk::sot89()),
        });
    }
}

pub(super) fn all(v: &mut Vec<Part>) {
    singles(v);
    marked(v, "TVS", "TVS diode, one way", zener_symbol);
    for package in ["SOD-323", "SOD-123", "SMA", "SMB", "SMC"] {
        v.push(ic(&format!("TVS-BI-{package}"), "D", &format!("TVS diode, two way, {package}"), two_way_symbol(), pk::unmarked(package)));
    }
    pairs(v);
    shunts(v);
}

/// The diodes and the shunt reference with no pinout yet.
pub(super) fn later(part: &dyn Fn(&str, &str, &str, Symbol) -> Part) -> Vec<Part> {
    vec![
        part("DIODE-LATER", "D", "Diode", on_pins(plain_symbol(), "A", "K")),
        part("SCHOTTKY-LATER", "D", "Schottky diode", on_pins(schottky_symbol(), "A", "K")),
        part("ZENER-LATER", "D", "Zener diode", on_pins(zener_symbol(), "A", "K")),
        part("DUAL-SERIES-LATER", "D", "Dual diode, in series", pair_symbol([true, true], [("A", "A"), ("K", "K"), ("KA", "KA")])),
        part("SHUNT-LATER", "U", "Shunt reference", shunt_symbol("REF", "A", "K")),
    ]
}
