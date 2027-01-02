//! Signal harnesses: what the harness analysis finds, connectors with no usable type, wires and
//! buses joined to a harness as if it were a wire, and lines that end on a connector's box.

use super::{Ctx, View, loc, report};
use super::bus::{Bus, bus};
use crate::commands::check::{ErcViolation, SchRef};
use coppercraft_connect::spelling::fold;
use coppercraft_model::contact::CONTACT_REACH;
use coppercraft_model::geom::Point;
use coppercraft_model::{Id, sch};
use std::collections::HashMap;

/// A port or sheet entry: its sheet, its item there and, in a sheet symbol, the entry.
type End = (usize, usize, usize);

/// The harness type of the ports and sheet entries that are on a harness, or whose other end is.
#[derive(Default)]
pub(super) struct Carried(HashMap<(usize, Id, usize), String>);

impl Carried {
    /// `types` as [`coppercraft_connect::harness::Harnesses::carried`] has them. A port and the
    /// sheet entry above it carry the same thing.
    fn new(c: &Ctx, types: &HashMap<End, String>) -> Carried {
        if types.is_empty() {
            return Carried::default();
        }
        // Every port and sheet entry by the sheet and name they meet under.
        let mut ends: HashMap<(usize, String), Vec<End>> = HashMap::new();
        for (si, sheet) in c.p.sheets.iter().enumerate() {
            for (ii, item) in sheet.items.iter().enumerate() {
                match &item.kind {
                    sch::Kind::Port(x) => ends.entry((si, fold(&x.name))).or_default().push((si, ii, 0)),
                    sch::Kind::SheetSymbol(ss) => {
                        let Some(child) = coppercraft_connect::child_sheet(c.p, ss).filter(|below| *below != si) else { continue };
                        for (k, e) in ss.entries.iter().enumerate() {
                            ends.entry((child, fold(&e.name))).or_default().push((si, ii, k));
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = HashMap::new();
        for met in ends.values() {
            let Some(first) = met.iter().find_map(|e| types.get(e)) else { continue };
            for e in met {
                out.insert((e.0, c.p.sheets[e.0].items[e.1].id, e.2), types.get(e).unwrap_or(first).clone());
            }
        }
        Carried(out)
    }
}

/// Entries nobody answers, mixed types, loose ends. Returns what the ports and sheet entries carry.
pub(super) fn issues(c: &Ctx, out: &mut Vec<ErcViolation>) -> Carried {
    let found = coppercraft_connect::harness::analyse(c.p, coppercraft_connect::hierarchical(c.p));
    for i in found.issues {
        use coppercraft_connect::harness::IssueKind::*;
        let (kind, fix) = match i.kind {
            UnmatchedEntry => ("harness_entry_unmatched", "add the same entry to the other harness connector (sch.place.harness_entry), or delete this one"),
            TypeMismatch => ("harness_type_mismatch", "use one harness type on every connector of the harness (sch.set_property {\"name\": \"type\"}), and keep entries to the type's signals (sch.harness.type)"),
            Dangling => ("harness_dangling", "draw the signal harness between two harness connectors (sch.place.signal_harness), ending on the middle of each connector's exit edge"),
            NoType => ("harness_missing_type", "end the harness on a harness connector on one of the sheets it reaches (sch.place.harness_connector), which gives it its type; or, for a single signal, use a wire instead (sch.place.wire)"),
        };
        out.push(ErcViolation { kind, message: i.message, fix: fix.into(), at: Some(i.at), items: vec![SchRef { sheet: i.sheet, id: i.id.0, pin: None }], ..Default::default() });
    }
    Carried::new(c, &found.carried)
}

/// One harness type defined twice with different signals: which one a connector means is a guess.
pub(super) fn types(c: &Ctx, out: &mut Vec<ErcViolation>) {
    let types = &c.drawing.harness_types;
    for (i, t) in types.iter().enumerate() {
        if let Some(first) = types[..i].iter().find(|o| o.name == t.name && o.signals != t.signals) {
            let message = format!("harness type {} is defined twice, with signals {} and with {}", t.name, first.signals.join(", "), t.signals.join(", "));
            out.push(ErcViolation { kind: "harness_conflicting_definition", message, fix: format!("define it once more with the signals it should have: sch.harness.type {{\"name\": \"{}\", \"signals\": [...]}}", t.name), at: None, items: vec![], ..Default::default() });
        }
    }
}

pub(super) fn check(c: &Ctx, v: &View, carried: &Carried, out: &mut Vec<ErcViolation>) {
    let ends = |points: &[Point]| [points.first().copied(), points.last().copied()].into_iter().flatten();
    for item in &v.sheet.items {
        let on = |at: Point| format!("on {} at {}", v.sheet.name, loc(at));
        match &item.kind {
            sch::Kind::Wire { points, .. } => {
                for end in ends(points).filter(|e| v.harnesses.hit(*e)) {
                    report(out, "harness_on_wire", v.spot(item, end), format!("a wire ends on a signal harness {}, which connects nothing", on(end)), "end the wire on an entry of a harness connector (sch.place.harness_connector lists `entry_points`), not on the harness itself");
                }
            }
            sch::Kind::Bus { points, .. } => {
                for end in ends(points).filter(|e| v.harnesses.hit(*e)) {
                    report(out, "bus_on_harness", v.spot(item, end), format!("a bus ends on a signal harness {}, which connects nothing", on(end)), "a signal harness joins harness connectors only: end the bus on a port or sheet entry, and bring its nets to a harness connector's entries by wire");
                }
            }
            sch::Kind::SignalHarness { points, .. } => {
                for end in ends(points).filter(|e| v.buses.hit(*e)) {
                    report(out, "harness_on_bus", v.spot(item, end), format!("a signal harness ends on a bus {}, which connects nothing", on(end)), "end the signal harness on the exit of a harness connector, a port or a sheet entry (sch.place.harness_connector gives `exit`)");
                }
            }
            sch::Kind::HarnessConnector(hc) => connector(c, v, item, hc, out),
            sch::Kind::NetLabel(l) => named(v, item, None, &format!("net label {}", l.text), &l.text, &[l.at], out),
            sch::Kind::Port(x) => named(v, item, carried.0.get(&(v.si, item.id, 0)), &format!("port {}", x.name), &x.name, &coppercraft_connect::port_ends(x), out),
            sch::Kind::SheetSymbol(ss) => {
                for (k, e) in ss.entries.iter().enumerate() {
                    named(v, item, carried.0.get(&(v.si, item.id, k)), &format!("sheet entry {} of sheet symbol {}", e.name, ss.name), &e.name, &[coppercraft_connect::entry_point(ss, e)], out);
                }
            }
            _ => {}
        }
    }
}

/// A net label, port or sheet entry, which connects at `ends`: a bus name on a harness, or a harness
/// (`carries` is its type) on a wire or a bus.
fn named(v: &View, item: &sch::Item, carries: Option<&String>, what: &str, name: &str, ends: &[Point], out: &mut Vec<ErcViolation>) {
    let on = |at: Point| format!("on {} at {}", v.sheet.name, loc(at));
    if let Some(at) = ends.iter().find(|e| v.harnesses.hit(**e)).filter(|_| matches!(bus(name), Bus::Range { .. } | Bus::Generic(_) | Bus::Wide)) {
        report(out, "bus_on_harness", v.spot(item, *at), format!("{what} {} is on a signal harness but has the name of a bus", on(*at)), "give it a plain name with no range, as a harness carries the signals of its type, or use a bus instead of the harness (sch.place.bus)");
    }
    let Some(carries) = carries else { return };
    for (kind, line, lines) in [("harness_on_wire", "wire", &v.wires), ("harness_on_bus", "bus", &v.buses)] {
        if let Some(at) = ends.iter().find(|e| lines.near(**e, None)) {
            report(out, kind, v.spot(item, *at), format!("{what} {} carries harness {carries}, but a {line} ends on it, which connects none of its signals", on(*at)), format!("draw a signal harness to it (sch.place.signal_harness) in place of the {line}; to use single signals, end the harness on a harness connector (sch.place.harness_connector) and wire its entries"));
        }
    }
}

/// The ends of wires, buses and signal harnesses inside the box of a connector or on its edge, but
/// not on an entry. A signal harness may end on the exit too; a wire there is reported apart.
fn ends_inside(v: &View, hc: &sch::HarnessConnector, exit: Point, out: &mut Vec<ErcViolation>) {
    let (low, high) = (hc.at.y - hc.size.y, hc.at.x + hc.size.x);
    let entries: Vec<Point> = hc.entries.iter().map(|e| coppercraft_connect::harness::entry_point(hc, e)).collect();
    for item in &v.sheet.items {
        let (what, points) = match &item.kind {
            sch::Kind::Wire { points, .. } => ("wire", points),
            sch::Kind::Bus { points, .. } => ("bus", points),
            sch::Kind::SignalHarness { points, .. } => ("signal harness", points),
            _ => continue,
        };
        for end in points.first().into_iter().chain(points.last().filter(|_| points.len() > 1)) {
            let inside = (hc.at.x..=high).contains(&end.x) && (low..=hc.at.y).contains(&end.y);
            if inside && !entries.iter().any(|e| e.distance(*end) <= CONTACT_REACH) && !(what != "bus" && end.distance(exit) <= CONTACT_REACH) {
                report(out, "harness_invalid_connection", v.spot(item, *end), format!("a {what} on {} ends on harness connector {} at {}, but not on one of its entries, so it connects nothing", v.sheet.name, hc.type_name, loc(*end)), "end a wire or bus on an entry (sch.place.harness_connector lists `entry_points`) and a signal harness on the exit (`exit`), or move the line clear of the connector (edit.move)");
            }
        }
    }
}

fn connector(c: &Ctx, v: &View, item: &sch::Item, hc: &sch::HarnessConnector, out: &mut Vec<ErcViolation>) {
    let spot = v.spot(item, hc.at);
    let on = format!("on {} at {}", v.sheet.name, loc(hc.at));
    let set_type = "set its type to one that sch.harness.type defines: sch.set_property {\"name\": \"type\", \"value\": ...}";
    if hc.type_name.trim().is_empty() {
        report(out, "harness_missing_type", spot, format!("a harness connector {on} has no harness type"), set_type);
    } else if !c.drawing.harness_types.iter().any(|t| t.name == hc.type_name) {
        report(out, "harness_unknown_type", spot, format!("harness connector {} {on} has a type the project does not define", hc.type_name), format!("define it with sch.harness.type {{\"name\": \"{}\", \"signals\": [...]}}, or {set_type}", hc.type_name));
    }
    if let Some(bad) = hc.type_name.chars().find(|c| "[]{}.:".contains(*c)).filter(|_| !crate::commands::harness::is_built_in(&hc.type_name)) {
        report(out, "harness_type_syntax", spot, format!("harness connector {} {on} has `{bad}` in its type name, which a harness type cannot have", hc.type_name), "rename the type with letters, digits and underscores only: sch.harness.type to define it, then sch.set_property {\"name\": \"type\"} on each connector");
    }
    let exit = coppercraft_connect::harness::exit_point(hc);
    if v.wires.near(exit, None) {
        report(out, "harness_invalid_connection", v.spot(item, exit), format!("a wire is on the harness exit of connector {} on {} at {}; the exit carries every signal, so a wire there connects nothing", hc.type_name, v.sheet.name, loc(exit)), "draw a signal harness from the exit (sch.place.signal_harness), and wire single signals to the entries on the opposite edge");
    }
    ends_inside(v, hc, exit, out);
    for e in &hc.entries {
        let at = coppercraft_connect::harness::entry_point(hc, e);
        // Another object at the same point (a port, a pin end, a label) connects as a wire does.
        let others = v.sheet.items.iter().any(|i| matches!(&i.kind, sch::Kind::NetLabel(l) if l.at == at) || matches!(&i.kind, sch::Kind::PowerPort(x) if x.at == at));
        if !v.wires.near(at, None) && !others && !touches(v, item, at) {
            report(out, "harness_unconnected_entry", v.spot(item, at), format!("entry {} of harness connector {} on {} at {} is connected to nothing", e.name, hc.type_name, v.sheet.name, loc(at)), format!("wire {} at the entry or put a net label on it (sch.place.net_label), or mark it unused with sch.place.no_erc {{\"sheet\": {}, \"at\": [{}, {}], \"violation\": \"harness_unconnected_entry\"}}", e.name, v.si, at.x, at.y));
        }
    }
}

/// Whether a pin end, port end or sheet entry of another object is at `at`.
pub(super) fn touches(v: &View, own: &sch::Item, at: Point) -> bool {
    v.sheet.items.iter().filter(|i| i.id != own.id).any(|i| match &i.kind {
        sch::Kind::Port(x) => coppercraft_connect::port_ends(x).contains(&at),
        sch::Kind::Component(c) => c.symbol.pins.iter().any(|pin| (pin.part == 0 || pin.part == c.part) && c.placement.apply(pin.hot()) == at),
        sch::Kind::SheetSymbol(ss) => ss.entries.iter().any(|e| coppercraft_connect::entry_point(ss, e) == at),
        _ => false,
    })
}
