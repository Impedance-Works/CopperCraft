//! Symbols that look like the connector they stand for: the outline is its shape and every pin ends
//! in its contact, a fork for a socket and a bar for a post. Pins are on the left, one grid step
//! apart, in the order given.

use super::generate::{Side, ic_symbol, label, line};
use super::{LINE, Library, Part, mil, mils, pin};
use coppercraft_model::geom::Arc;
use coppercraft_model::sch::{Shape, Style, Symbol};

/// The dark red of a part's box, and the pale yellow inside it: a slanted outline is a polygon,
/// which is blue unless it says so.
const BOX: Style = Style { color: Some(0x80_0000), fill: Some(0xFF_FFB0), dash: coppercraft_model::sch::Dash::Solid, hollow: false };

/// A socket contact at the box edge `x`: short enough to end before the pin's name begins.
fn fork(x: f64, y: f64) -> [Shape; 2] {
    let arc = Arc { centre: mils(x + 50.0, y), radius: mil(24.0), start: 90.0, sweep: 180.0 };
    [line((x, y), (x + 26.0, y)), Shape::Arc { arc, width: LINE }]
}

/// A solid bar between two corners.
fn bar(a: (f64, f64), b: (f64, f64)) -> Shape {
    Shape::Polygon { points: vec![mils(a.0, a.1), mils(b.0, a.1), mils(b.0, b.1), mils(a.0, b.1)], width: 0, filled: true }
}

/// A post at the box edge `x`, pointing into the box: right of the edge, or left when `way` is -1.
fn post(x: f64, y: f64, way: f64) -> [Shape; 2] {
    [line((x, y), (x + way * 20.0, y)), bar((x + way * 20.0, y + 15.0), (x + way * 105.0, y - 15.0))]
}

/// The shell or the mounting tabs, which touch no contact of the plug.
fn shell(x: f64, y: f64) -> [Shape; 2] {
    [line((x, y), (x + 40.0, y)), bar((x + 34.0, y + 28.0), (x + 48.0, y - 28.0))]
}

/// `(name, number)` pins of `length` mils down the left edge `x`, the first at `top`.
fn column(pins: &[(&str, &str)], x: f64, top: f64, length: f64) -> Vec<coppercraft_model::sch::Pin> {
    pins.iter().enumerate().map(|(i, (name, number))| pin(number, name, mils(x, top - 100.0 * i as f64), 180.0, mil(length))).collect()
}

/// A USB-C receptacle: the rounded mouth of its shell. The pins are a grid step longer than usual,
/// so that a number such as `A1B12` fits on them.
pub(crate) fn usb_c(pins: &[(&str, &str)]) -> Symbol {
    let (x, top) = (-200.0, 100.0 * (pins.len() / 2) as f64);
    let bottom = top - 100.0 * (pins.len() as f64 - 1.0);
    let mut shapes = vec![Shape::RoundRect { a: mils(x, top + 150.0), b: mils(-x, bottom - 150.0), radius: mils(150.0, 150.0), width: LINE, filled: false }];
    for (i, (name, _)) in pins.iter().enumerate() {
        let y = top - 100.0 * i as f64;
        shapes.extend(if *name == "SHIELD" { shell(x, y) } else { fork(x, y) });
    }
    let mut s = Symbol { pins: column(pins, x, top, 300.0), shapes, ..Default::default() };
    label(&mut s, top + 170.0);
    s
}

/// An HDMI socket: the mouth of its shell, with two slanted corners.
pub(crate) fn hdmi(pins: &[(&str, &str)]) -> Symbol {
    let (x, top) = (-300.0, 100.0 * (pins.len() / 2) as f64);
    let (high, low) = (top + 150.0, top - 100.0 * pins.len() as f64 - 50.0);
    let outline = [(x, high), (-x - 120.0, high), (-x, high - 150.0), (-x, low + 150.0), (-x - 120.0, low), (x, low)];
    let mut shapes = vec![Shape::Polygon { points: outline.iter().map(|p| mils(p.0, p.1)).collect(), width: LINE, filled: false }];
    for (i, (name, _)) in pins.iter().enumerate() {
        let y = top - 100.0 * i as f64;
        shapes.extend(if *name == "SHIELD" { shell(x, y) } else { fork(x, y) });
    }
    let mut s = Symbol { pins: column(pins, x, top, 200.0), shapes, styles: vec![BOX], ..Default::default() };
    label(&mut s, high + 20.0);
    s
}

/// A flat cable connector with `n` contacts and its mounting tabs (pin M1): the housing, and the
/// bar that holds the cable.
pub(crate) fn flat_cable(n: usize) -> Symbol {
    let numbers: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
    let mut pins: Vec<(&str, &str)> = numbers.iter().map(|s| (s.as_str(), s.as_str())).collect();
    pins.push(("MP", "M1"));
    let (x, right, top) = (-100.0, 150.0, 100.0 * (pins.len() / 2) as f64);
    let (high, low) = (top + 100.0, top - 100.0 * pins.len() as f64);
    let cell = |x0: f64, x1: f64| Shape::Rect { a: mils(x0, high), b: mils(x1, low), width: LINE, filled: false };
    let mut shapes = vec![cell(x, right), cell(right, right + 70.0)];
    for i in 0..pins.len() {
        let y = top - 100.0 * i as f64;
        shapes.extend(if i < n { fork(x, y) } else { shell(x, y) });
    }
    let mut s = Symbol { pins: column(&pins, x, top, 200.0), shapes, ..Default::default() };
    label(&mut s, high + 20.0);
    s
}

/// A wire-to-board header in a housing with an opening in its front wall, where the plug's lock
/// goes: `n` posts, and the mounting tabs (pin M1) where it has them.
pub(crate) fn wire_header(n: usize, tabs: bool) -> Symbol {
    let numbers: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
    let mut pins: Vec<(&str, &str)> = numbers.iter().map(|s| (s.as_str(), s.as_str())).collect();
    if tabs {
        pins.push(("MP", "M1"));
    }
    let (x, right, top) = (-100.0, 150.0, 100.0 * (pins.len() / 2) as f64);
    let (high, low) = (top + 100.0, top - 100.0 * pins.len() as f64);
    let (cut, wall) = (right - 55.0, 60.0);
    let outline = [(x, high), (right, high), (right, high - wall), (cut, high - wall), (cut, low + wall), (right, low + wall), (right, low), (x, low)];
    let mut shapes = vec![Shape::Polygon { points: outline.iter().map(|p| mils(p.0, p.1)).collect(), width: LINE, filled: false }];
    for i in 0..pins.len() {
        let y = top - 100.0 * i as f64;
        shapes.extend(if i < n { post(x, y, 1.0) } else { shell(x, y) });
    }
    let mut s = Symbol { pins: column(&pins, x, top, 200.0), shapes, styles: vec![BOX], ..Default::default() };
    label(&mut s, high + 20.0);
    s
}

/// A pin header: a square of its plastic for each post. The pins are where they have always been.
pub(crate) fn pin_header(rows: usize, cols: usize) -> Symbol {
    let cell = |x0: f64, x1: f64, y: f64| Shape::Rect { a: mils(x0, y + 50.0), b: mils(x1, y - 50.0), width: LINE, filled: false };
    if rows == 1 {
        let y = |i: usize| -100.0 * i as f64;
        let numbers: Vec<String> = (1..=cols).map(|i| i.to_string()).collect();
        let pins: Vec<(&str, &str)> = numbers.iter().map(|s| (s.as_str(), s.as_str())).collect();
        let shapes = (0..cols).map(|i| cell(0.0, 150.0, y(i))).chain((0..cols).flat_map(|i| post(0.0, y(i), 1.0))).collect();
        return Symbol { pins: column(&pins, 0.0, 0.0, 100.0), shapes, ..Default::default() };
    }
    let names: Vec<String> = (1..=cols * 2).map(|i| i.to_string()).collect();
    let list: Vec<_> = names.iter().enumerate().map(|(i, s)| (s.as_str(), s.as_str(), if i % 2 == 0 { Side::Left } else { Side::Right })).collect();
    let mut s = ic_symbol(&list);
    let (half, top) = (300.0, 100.0 * (cols / 2) as f64);
    let y = |i: usize| top - 100.0 * i as f64;
    s.shapes = (0..cols).flat_map(|i| [cell(-half, 0.0, y(i)), cell(0.0, half, y(i))]).collect();
    s.shapes.extend((0..cols).flat_map(|i| post(-half, y(i), 1.0).into_iter().chain(post(half, y(i), -1.0))));
    label(&mut s, top + 70.0);
    s
}

/// The plain box a wire-to-board header had.
fn plain_wire_header(n: usize, tabs: bool) -> Symbol {
    let numbers: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
    let mut list: Vec<(&str, &str, Side)> = numbers.iter().map(|s| (s.as_str(), s.as_str(), Side::Left)).collect();
    if tabs {
        list.push(("MP", "M1", Side::Bottom));
    }
    ic_symbol(&list)
}

/// The plain box the USB-C receptacle had.
fn plain_usb_c() -> Symbol {
    use Side::{Bottom, Left, Right};
    ic_symbol(&[
        ("VBUS", "A4B9", Left), ("VBUS", "B4A9", Left), ("CC1", "A5", Left), ("CC2", "B5", Left), ("SBU1", "A8", Left), ("SBU2", "B8", Left),
        ("D+", "A6", Right), ("D+", "B6", Right), ("D-", "A7", Right), ("D-", "B7", Right),
        ("GND", "A1B12", Bottom), ("GND", "B1A12", Bottom), ("SHIELD", "S1", Bottom),
    ])
}

/// The connectors as they were when their symbol was a plain box with the pins elsewhere. No list,
/// search or suggestion shows them, but [`Library::get`] finds them by id, so a script that wires
/// by position and a sheet that names one still get the pins where they expect them.
pub fn plain() -> &'static [Part] {
    static PARTS: std::sync::OnceLock<Vec<Part>> = std::sync::OnceLock::new();
    PARTS.get_or_init(|| {
        let now = Library::default();
        let old = |id: String, new: String, symbol: Symbol| now.parts.iter().find(|p| p.id == new).map(|p| Part { id, symbol, ..p.clone() });
        let wires = (2..=6).flat_map(|n| [("PH", false), ("SH", true)].map(|(series, tabs)| old(format!("JST-{series}-{n}"), format!("JST-{series}-{n}-SIDE"), plain_wire_header(n, tabs))));
        std::iter::once(old("USB-C-16P".into(), "USB-C-RECEPTACLE-16P".into(), plain_usb_c())).chain(wires).flatten().collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: [&str; 3] = ["USB-C-RECEPTACLE-16P", "JST-PH-2-SIDE", "JST-SH-4-SIDE"];

    fn part(id: &str) -> Part {
        Library::default().get(id).unwrap_or_else(|| panic!("no {id}")).clone()
    }

    #[test]
    fn a_contact_ends_before_its_pins_name_and_a_number_fits_on_its_pin() {
        for id in NEW {
            let s = part(id).symbol;
            for p in &s.pins {
                assert!(p.at.y % mil(100.0) == 0 && p.hot().x % mil(100.0) == 0, "{id} pin {} is off the grid", p.number);
                assert!(p.number.len() as i64 * mil(50.0) <= p.length, "{id}: {} is longer than its pin", p.number);
                if p.name == p.number {
                    continue;
                }
                // The name is printed 70 mil inside the box edge.
                let reach = s.shapes[1..].iter().filter_map(|s| match s {
                    Shape::Arc { arc, .. } if arc.centre.y == p.at.y => Some(arc.centre.x),
                    Shape::Polygon { points, .. } if points.iter().map(|q| q.y).sum::<i64>() == 4 * p.at.y => points.iter().map(|q| q.x).max(),
                    _ => None,
                });
                assert!(reach.max().is_some_and(|x| x < p.at.x + mil(60.0)), "{id}: the contact of {} runs into its name", p.name);
            }
        }
    }

    #[test]
    fn every_outline_is_the_dark_red_of_a_parts_box() {
        for id in NEW.into_iter().chain(["HDR-1x04-2.54", "HDR-2x05-2.54", "HDR-1x03-RA-2.54"]) {
            let s = part(id).symbol;
            assert!(matches!(s.shapes[0], Shape::Rect { .. } | Shape::RoundRect { .. }) || s.style(0) == BOX, "{id}");
        }
    }

    /// The pins moved, so the earlier ids keep the earlier symbol, and only a part that names one gets it.
    #[test]
    fn an_earlier_id_keeps_its_symbol_and_pads_but_is_not_offered() {
        let lib = Library::default();
        assert_eq!(plain().len(), 11);
        for old in plain() {
            let found = lib.get(&old.id).unwrap();
            assert_eq!(found, old);
            let now = lib.parts.iter().find(|p| p.footprint == old.footprint && p.mpn == old.mpn).unwrap();
            assert!(now.id.len() > old.id.len() && now.symbol != old.symbol && now.symbol.pins.len() == old.symbol.pins.len(), "{}", old.id);
            assert!(!lib.parts.iter().any(|p| p.id == old.id) && lib.search(&old.id).all(|p| p.id != old.id), "{} is offered", old.id);
            assert!(matches!(old.symbol.shapes[0], Shape::Rect { .. }));
        }
        assert_eq!(lib.get("TYPE-C-31-M-12").unwrap().id, "USB-C-16P");
    }

    #[test]
    fn header_pins_stay_where_they_were() {
        let hot = |id: &str| part(id).symbol.pins.iter().map(|p| (p.hot().x / mil(1.0), p.hot().y / mil(1.0))).collect::<Vec<_>>();
        assert_eq!(hot("HDR-1x03-2.54"), [(-100, 0), (-100, -100), (-100, -200)]);
        assert_eq!(hot("HDR-2x03-2.54"), [(-500, 100), (-500, 0), (-500, -100), (500, 100), (500, 0), (500, -100)]);
    }
}
