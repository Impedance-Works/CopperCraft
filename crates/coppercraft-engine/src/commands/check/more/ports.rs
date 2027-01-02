//! Ports and sheet entries: a port name used once, a port or sheet entry nothing is wired to, and
//! a port sharing a net with a pin or port of a type the connection matrix reports, and a power port
//! on the net of a port.

use super::{Ctx, View, loc};
use crate::commands::check::{ErcViolation, SchRef};
use coppercraft_connect::erc_options::{SLOT_NAMES, UNCONNECTED, slot};
use coppercraft_connect::spelling::fold;
use coppercraft_connect::{NetScope, entry_point, port_ends};
use coppercraft_model::contact::Part;
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{self, PinType, PortIo};
use std::collections::{BTreeMap, BTreeSet};

/// The connection matrix slot of a port type; a sheet entry's is four further on.
fn port_slot(io: PortIo) -> usize {
    match io {
        PortIo::Input => 8,
        PortIo::Output => 9,
        PortIo::Bidirectional => 10,
        PortIo::Unspecified | PortIo::OffSheet => 11,
    }
}

pub(super) fn word(io: PortIo) -> &'static str {
    match io {
        PortIo::Input => "input",
        PortIo::Output => "output",
        PortIo::Bidirectional => "bidirectional",
        PortIo::Unspecified => "unspecified",
        PortIo::OffSheet => "off-sheet",
    }
}

/// A port type as `sch.erc.set_matrix` takes it; `what` is `Port` or `Sheet Entry`.
fn matrix_name(io: PortIo, what: &str) -> String {
    let io = ["Input", "Output", "Bidirectional", "Unspecified"][port_slot(io) - 8];
    format!("{io} {what}")
}

/// How often each port name is used in the compiled sheets, when ports join by name; else nothing.
pub(super) fn names(c: &Ctx) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    if matches!(coppercraft_connect::effective_scope(c.p), NetScope::Flat | NetScope::Global) {
        for sheet in &c.p.sheets {
            for item in &sheet.items {
                if let sch::Kind::Port(x) = &item.kind {
                    *out.entry(fold(&x.name)).or_default() += 1;
                }
            }
        }
    }
    out
}

/// Whether anything connects at `at`: a wire, bus or signal harness, a net label or power port, or
/// a pin end, port end or sheet entry of another object than `own`.
fn touched(v: &View, own: &sch::Item, at: Point) -> bool {
    v.wires.near(at, None) || v.buses.near(at, None) || v.harnesses.hit(at) || super::harness::touches(v, own, at)
        || v.sheet.items.iter().any(|i| match &i.kind {
            sch::Kind::NetLabel(l) => l.at == at,
            sch::Kind::PowerPort(x) => x.at == at,
            sch::Kind::HarnessConnector(h) => coppercraft_connect::harness::exit_point(h) == at || h.entries.iter().any(|e| coppercraft_connect::harness::entry_point(h, e) == at),
            _ => false,
        })
}

/// Add a violation of `kind` at the level the connection matrix has for `types`.
fn push(c: &Ctx, out: &mut Vec<ErcViolation>, kind: &'static str, types: [usize; 2], at: Point, items: Vec<SchRef>, [message, fix]: [String; 2]) {
    if let Some(severity) = c.opts.matrix[types[0]][types[1]].report_code() {
        out.push(ErcViolation { kind, severity, message, fix, at: Some(at), types: Some(types.map(|t| SLOT_NAMES[t])), items, ..Default::default() });
    }
}

pub(super) fn check(c: &Ctx, v: &View, names: &BTreeMap<String, usize>, out: &mut Vec<ErcViolation>) {
    let item_ref = |item: &sch::Item| SchRef { sheet: v.si, id: item.id.0, pin: None };
    let ports: Vec<(&sch::Item, &sch::Port)> = v.sheet.items.iter().filter_map(|i| if let sch::Kind::Port(x) = &i.kind { Some((&**i, x)) } else { None }).collect();
    for (item, x) in &ports {
        let place = format!("on {} at {}", v.sheet.name, loc(x.at));
        let mark = |kind: &str| format!("sch.place.no_erc {{\"sheet\": {}, \"at\": [{}, {}], \"violation\": \"{kind}\"}}", v.si, x.at.x, x.at.y);
        if !x.name.is_empty() && names.get(&fold(&x.name)) == Some(&1) {
            super::report(out, "port_no_match", v.spot(item, x.at), format!("port {} {place} is the only port of that name, so it joins nothing", x.name), format!("place a port named {} on the sheet it should reach (sch.place.port), rename this one to match (sch.set_property {{\"name\": \"name\"}}), or mark it as meant with {}", x.name, mark("port_no_match")));
        }
        if !port_ends(x).iter().any(|e| touched(v, item, *e)) {
            push(c, out, "unconnected_object", [port_slot(x.io), UNCONNECTED], x.at, vec![item_ref(item)], [format!("port {} {place} is wired to nothing", x.name), format!("end a wire on the port (sch.place.wire, or sch.connect to a pin), delete the port (sch.delete), or mark it as meant with {}; to stop reporting every such port: sch.erc.set_matrix {{\"a\": \"{}\", \"b\": \"Unconnected\", \"level\": \"No Report\"}}", mark("unconnected_object"), matrix_name(x.io, "Port"))]);
        }
    }
    for item in &v.sheet.items {
        let sch::Kind::SheetSymbol(ss) = &item.kind else { continue };
        for e in &ss.entries {
            let at = entry_point(ss, e);
            if !touched(v, item, at) {
                push(c, out, "unconnected_object", [port_slot(e.io) + 4, UNCONNECTED], at, vec![item_ref(item)], [format!("sheet entry {} of sheet symbol {} on {} at {} is wired to nothing", e.name, ss.name, v.sheet.name, loc(at)), format!("end a wire on the entry (sch.place.wire), remove it from the sheet symbol, or mark it as meant with sch.place.no_erc {{\"sheet\": {}, \"at\": [{}, {}], \"violation\": \"unconnected_object\"}}; to stop reporting every such entry: sch.erc.set_matrix {{\"a\": \"{}\", \"b\": \"Unconnected\", \"level\": \"No Report\"}}", v.si, at.x, at.y, matrix_name(e.io, "Sheet Entry"))]);
            }
        }
    }
    problems(c, v, out);
    power_scope(c, v, &ports, out);
}

/// Keep the power ports [`power_scope`] found only where Altium's net would come apart: another sheet
/// has a power port of that name and no port wired to it.
pub(super) fn split_supplies(c: &Ctx, out: &mut Vec<ErcViolation>) {
    let supplies: Vec<Vec<(coppercraft_model::Id, String)>> = c.drawing.sheets.iter().map(|s| s.items.iter().filter_map(|i| if let sch::Kind::PowerPort(x) = &i.kind { Some((i.id, fold(&x.net))) } else { None }).collect()).collect();
    let net = |r: &SchRef| supplies[r.sheet].iter().find(|x| x.0.0 == r.id).map(|x| x.1.as_str());
    let kept: BTreeSet<(&str, usize)> = out.iter().filter(|x| x.kind == "power_scope").filter_map(|x| Some((net(&x.items[0])?, x.items[0].sheet))).collect();
    out.retain(|x| x.kind != "power_scope" || net(&x.items[0]).is_some_and(|n| supplies.iter().enumerate().any(|(si, on)| !kept.contains(&(n, si)) && on.iter().any(|x| x.1 == n))));
}

/// Power ports wired to a port. Altium keeps such a net on its sheet and what the port reaches,
/// while CopperCraft still joins the power port to every other one of its name.
fn power_scope(c: &Ctx, v: &View, ports: &[(&sch::Item, &sch::Port)], out: &mut Vec<ErcViolation>) {
    let power: Vec<(&sch::Item, &sch::PowerPort)> = v.sheet.items.iter().filter_map(|i| if let sch::Kind::PowerPort(x) = &i.kind { Some((&**i, x)) } else { None }).collect();
    if ports.is_empty() || power.is_empty() || matches!(coppercraft_connect::net_scope(c.p), NetScope::StrictHierarchical | NetScope::KiCad) {
        return;
    }
    let mut next: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut join = |a: u64, b: u64| {
        next.entry(a).or_default().push(b);
        next.entry(b).or_default().push(a);
    };
    for (a, _, b, part) in v.wires.corners() {
        if part != Part::Side {
            join(a, b);
        }
    }
    for item in &v.sheet.items {
        let sch::Kind::Wire { points, .. } = &item.kind else { continue };
        for end in points.first().into_iter().chain(points.last()) {
            v.wires.joined(*end, Some(item.id.0)).into_iter().for_each(|o| join(item.id.0, o));
        }
    }
    let mut said = BTreeSet::new();
    for (_, port) in ports {
        let ends = port_ends(port);
        let mut todo: Vec<u64> = ends.iter().flat_map(|e| v.wires.joined(*e, None)).collect();
        let mut seen = BTreeSet::new();
        while let Some(w) = todo.pop() {
            if seen.insert(w) {
                todo.extend(next.get(&w).into_iter().flatten());
            }
        }
        for (item, x) in &power {
            if (ends.contains(&x.at) || v.wires.joined(x.at, None).iter().any(|w| seen.contains(w))) && said.insert(item.id) {
                super::report(out, "power_scope", v.spot(item, x.at), format!("power port {} on {} at {} is on the net of port {} at {}: Altium keeps that net to this sheet and what the port reaches, while CopperCraft joins it to every power port {}", x.net, v.sheet.name, loc(x.at), port.name, loc(port.at), x.net), format!("carry the supply one way: delete the port (edit.delete) and let the power ports join it, or delete the power port and let the port carry it; or mark it as meant with sch.place.no_erc {{\"sheet\": {}, \"at\": [{}, {}], \"violation\": \"power_scope\"}}", v.si, x.at.x, x.at.y));
            }
        }
    }
}

/// A port or a sheet entry, and what it is joined to.
struct End<'a> {
    item: u64,
    at: Point,
    /// "input port A", "output sheet entry TX of sheet symbol MCU".
    what: String,
    slot: usize,
    entry: bool,
    group: Option<usize>,
    net: Option<&'a str>,
}

fn ends<'a>(c: &'a Ctx, v: &View<'a>) -> Vec<End<'a>> {
    let mut out = vec![];
    for item in &v.sheet.items {
        match &item.kind {
            sch::Kind::Port(x) => out.push(End { item: item.id.0, at: x.at, what: format!("{} port {}", word(x.io), x.name), slot: port_slot(x.io), entry: false, group: c.netlist.port_groups.get(&(v.si, item.id)).copied(), net: c.netlist.items.get(&(v.si, item.id)).map(String::as_str) }),
            sch::Kind::SheetSymbol(ss) => out.extend(ss.entries.iter().enumerate().map(|(k, e)| {
                let on = c.netlist.entries.get(&(v.si, item.id, k));
                End { item: item.id.0, at: entry_point(ss, e), what: format!("{} sheet entry {} of sheet symbol {}", word(e.io), e.name, ss.name), slot: port_slot(e.io) + 4, entry: true, group: on.map(|x| x.0), net: on.and_then(|x| x.1.as_deref()) }
            })),
            _ => {}
        }
    }
    out
}

/// What shares the net of each port and sheet entry on its own sheet, by the connection matrix.
/// Across sheets an output meets an input by design. Said once for each type met. In a KiCad
/// project the type of a port is only its shape.
fn problems(c: &Ctx, v: &View, out: &mut Vec<ErcViolation>) {
    if coppercraft_connect::net_scope(c.p) == NetScope::KiCad {
        return;
    }
    let ends = ends(c, v);
    for (i, x) in ends.iter().enumerate() {
        let mut met: BTreeMap<usize, Vec<(String, SchRef)>> = BTreeMap::new();
        for r in x.net.and_then(|n| c.netlist.get(n)).map_or(&[][..], |n| n.pins.as_slice()) {
            if let Some(pi) = c.pins.get(&(r.designator.clone(), r.pin.clone())).filter(|pi| pi.sheet == v.si) {
                let name = format!("{}.{}", r.designator, r.pin);
                met.entry(slot(pi.kind)).or_default().push((format!("{:?} pin {name}", pi.kind), SchRef { sheet: pi.sheet, id: pi.id, pin: Some(name) }));
            }
        }
        for y in ends[i + 1..].iter().filter(|y| x.group.is_some() && y.group == x.group) {
            met.entry(y.slot).or_default().push((y.what.clone(), SchRef { sheet: v.si, id: y.item, pin: None }));
        }
        for (other, met) in met {
            let more = if met.len() > 1 { format!(" and {} more", met.len() - 1) } else { String::new() };
            let message = format!("{} on {} at {} shares a net with {}{more}", x.what, v.sheet.name, loc(x.at), met[0].0);
            let kind = if other == x.slot { "similar_objects" } else { "connection_problem" };
            let supply = if other == slot(PinType::Power) { let through = if x.entry { "sheet entry" } else { "port" }; format!("a supply goes through a {through} whose I/O Type is Unspecified, or joins by a power port of the same name; ") } else { String::new() };
            let fix = format!("{supply}if a type is wrong, change it: a port's with sch.set_property {{\"name\": \"io\"}}, a sheet entry's with sch.sheet_entry.set, a pin's in its library part; if the two are meant to meet, stop reporting the pair with sch.erc.set_matrix {{\"a\": \"{}\", \"b\": \"{}\", \"level\": \"No Report\"}}, or mark this one with sch.place.no_erc {{\"sheet\": {}, \"at\": [{}, {}], \"violation\": \"{kind}\"}}", SLOT_NAMES[x.slot], SLOT_NAMES[other], v.si, x.at.x, x.at.y);
            let items = std::iter::once(SchRef { sheet: v.si, id: x.item, pin: None }).chain(met.into_iter().map(|m| m.1)).collect();
            push(c, out, kind, [x.slot, other], x.at, items, [message, fix]);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn child_used(times: usize, port: &str) -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Sub"})).unwrap();
        for name in ["A", "B"].into_iter().take(times) {
            s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": name, "child_sheet": "Sub"})).unwrap();
        }
        s.run("sch.place.port", json!({"sheet": 1, "at": ["1000mil", "1000mil"], "name": port, "io": "input"})).unwrap();
        s
    }

    fn unmatched(s: &mut Session) -> Vec<String> {
        s.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "port_no_match").map(|v| v["message"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn a_port_on_a_repeated_sheet_is_not_alone() {
        let mut s = child_used(2, "IN");
        s.run("sch.set_net_scope", json!({"scope": "Flat"})).unwrap();
        assert!(unmatched(&mut s).is_empty(), "both uses of the sheet join their IN ports by name");
        s.run("sch.set_net_scope", json!({"scope": "Automatic"})).unwrap();
        assert!(unmatched(&mut s).is_empty(), "Automatic with no entries is Flat");
    }

    #[test]
    fn a_unique_port_is_unmatched_in_automatic_flat_scope() {
        let mut s = child_used(1, "ONLY");
        let found = unmatched(&mut s);
        assert!(found.len() == 1 && found[0].contains("ONLY"), "{found:?}");
    }
}
