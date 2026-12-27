//! The sheet hierarchy: sheet symbols and the sheets below them, entries and ports, and sheets
//! nothing refers to.

use super::bus::{Bus, bus};
use super::ports::word;
use super::{Ctx, Spot, View, loc, report};
use crate::commands::check::{ErcViolation, SchRef};
use coppercraft_connect::{channels::port_name, spelling::{fold, same}, top};
use coppercraft_model::sch::{self, PortIo};
use std::collections::{BTreeMap, HashSet};

/// A bus name without its range, so `D[0..7]` and `D[0..3]` are the same signal.
fn base(name: &str) -> &str {
    name.split('[').next().unwrap_or(name)
}

/// Whether a port of this type says which way its signal goes.
fn directed(io: PortIo) -> bool {
    matches!(io, PortIo::Input | PortIo::Output | PortIo::Bidirectional)
}

/// Every sheet entry needs the port of the same name below it, and a bus the same width and type.
pub(super) fn entries(c: &Ctx, out: &mut Vec<ErcViolation>) {
    let p = c.p;
    for (si, sheet) in p.sheets.iter().enumerate() {
        for item in &sheet.items {
            let sch::Kind::SheetSymbol(ss) = &item.kind else { continue };
            let Some(ci) = coppercraft_connect::child_sheet(p, ss).filter(|&c| c != si) else { continue };
            let child = &p.sheets[ci];
            let below: Vec<(&str, PortIo)> = child.items.iter().filter_map(|i| if let sch::Kind::Port(x) = &i.kind { Some((x.name.as_str(), x.io)) } else { None }).collect();
            let ports: Vec<&str> = below.iter().map(|x| x.0).collect();
            for e in &ss.entries {
                // `Repeat(SIG)` is port SIG of each channel.
                let name = port_name(&e.name);
                let at = coppercraft_connect::entry_point(ss, e);
                if ports.iter().any(|x| same(x, name)) {
                    // An unspecified port or entry says nothing of its type, so it differs from none.
                    let port = below.iter().find(|x| same(x.0, name)).map(|x| x.1).filter(|_| below.iter().filter(|x| same(x.0, name)).all(|x| directed(x.1) && x.1 != e.io));
                    if let Some(io) = port && directed(e.io) && matches!(bus(name), Bus::Range { .. }) {
                        report(out, "bus_type_mismatch", Spot { sheet: si, id: item.id.0, at }, format!("bus {name} has type {} at its sheet entry on {} but {} at its port on {}", word(e.io), sheet.name, word(io), child.name), format!("give both the type the bus has for sheet {}: change the entry with sch.sheet_entry.set, or the port with sch.set_property {{\"name\": \"io\"}}", child.name));
                    }
                    continue;
                }
                let items = vec![SchRef { sheet: si, id: item.id.0, pin: None }];
                let width = coppercraft_connect::expand(name).len();
                if width > 1 && let Some(other) = ports.iter().find(|n| same(base(n), base(name)) && coppercraft_connect::expand(n).len() != width) {
                    out.push(ErcViolation { kind: "bus_width_mismatch", message: format!("sheet entry {} on {} is {width} wide but port {other} on {} is {} wide", e.name, sheet.name, child.name, coppercraft_connect::expand(other).len()), fix: format!("make both the same range: rename the entry or the port (sch.set_property {{\"name\": \"name\"}}) so they read alike, for example {}", e.name), at: Some(at), items, ..Default::default() });
                } else {
                    out.push(ErcViolation { kind: "sheet_entry_no_port", message: format!("sheet entry {} on {} has no port {name} on sheet {}", e.name, sheet.name, child.name), fix: format!("place a port named {name} on sheet {} (sch.place.port), or remove the entry", child.name), at: Some(at), items, ..Default::default() });
                }
            }
        }
    }
}

/// The sheet symbols and ports of one drawn sheet.
pub(super) fn symbols(c: &Ctx, v: &View, out: &mut Vec<ErcViolation>) {
    let mut names: HashSet<String> = HashSet::new();
    let mut ports: HashSet<String> = HashSet::new();
    let kicad = coppercraft_connect::net_scope(c.p) == coppercraft_connect::NetScope::KiCad;
    for item in &v.sheet.items {
        match &item.kind {
            sch::Kind::SheetSymbol(ss) => {
                let spot = v.spot(item, ss.at);
                files(c, v, ss, spot, out);
                if !ss.name.is_empty() && !names.insert(ss.name.to_lowercase()) {
                    report(out, "sheet_name_clash", spot, format!("two sheet symbols on {} are both named {}", v.sheet.name, ss.name), "give each sheet symbol on a sheet its own name (sch.set_property {\"name\": \"name\"}); to use one sheet several times, name one symbol Repeat(Name, 1, 4)");
                }
                let mut seen: HashSet<String> = HashSet::new();
                for (i, e) in ss.entries.iter().enumerate().filter(|(_, e)| !seen.insert(fold(&e.name))) {
                    let at = coppercraft_connect::entry_point(ss, e);
                    report(out, "sheet_symbol_duplicate_entry", v.spot(item, at), format!("sheet symbol {} on {} has two entries named {}; both are port {} of the sheet below, so they are one net", ss.name, v.sheet.name, e.name, port_name(&e.name)), format!("rename one: sch.sheet_entry.set {{\"sheet\": {}, \"id\": {}, \"entry\": {i}, \"name\": ...}}, or delete it", v.si, item.id.0));
                }
            }
            // KiCad's labels are its ports, and are repeated as net labels are.
            sch::Kind::Port(x) if !kicad && !x.name.is_empty() && !ports.insert(fold(&x.name)) => {
                report(out, "duplicate_ports", v.spot(item, x.at), format!("sheet {} has port {} more than once at {}; ports of one name on a sheet are one net", v.sheet.name, x.name, loc(x.at)), "nothing to do when that is meant; otherwise rename one (sch.set_property {\"name\": \"name\"}) or delete it");
            }
            _ => {}
        }
    }
}

/// A sheet symbol with nothing below it, or with a file name that several sheets fit.
fn files(c: &Ctx, v: &View, ss: &sch::SheetSymbol, spot: Spot, out: &mut Vec<ErcViolation>) {
    let sheets = &c.drawing.sheets;
    if coppercraft_connect::child_sheet(c.drawing, ss).is_none() {
        let file = if ss.file.is_empty() { "it names no file".to_string() } else { format!("no sheet is stored as {} or named {}", ss.file, ss.name) };
        report(out, "missing_child_sheet", spot, format!("sheet symbol {} on {} has no sheet to open: {file}", ss.name, v.sheet.name), format!("make its sheet with sch.design.create_sheet_from_symbol {{\"sheet\": {}, \"id\": {}}}, or point it at a sheet of the project (sch.set_property {{\"name\": \"file\"}})", v.si, spot.id));
        return;
    }
    let fits: Vec<String> = coppercraft_model::frame::sheets_in_doubt(c.drawing, ss).into_iter().map(|i| format!("{} in {}", sheets[i].name, sheets[i].file)).collect();
    if fits.len() > 1 {
        report(out, "ambiguous_sheet_path", spot, format!("sheet symbol {} on {}: file {} fits {} sheets ({}), and the first one is used", ss.name, v.sheet.name, ss.file, fits.len(), fits.join(", ")), "write the file in full, as the sheet you mean has it (sch.set_property {\"name\": \"file\"}); if the first is right, give the other sheet a sheet symbol with its full file, or another file name");
    }
}

/// A sheet symbol and where it is.
struct Parent<'a> {
    sheet: usize,
    id: u64,
    symbol: &'a sch::SheetSymbol,
}

/// What the whole project gets wrong: ports no entry answers, several top sheets, one file twice.
pub(super) fn documents(c: &Ctx, out: &mut Vec<ErcViolation>) {
    let p = c.drawing;
    let mut parents: BTreeMap<usize, Vec<Parent>> = BTreeMap::new();
    for (si, sheet) in p.sheets.iter().enumerate() {
        for item in &sheet.items {
            if let sch::Kind::SheetSymbol(symbol) = &item.kind
                && let Some(child) = coppercraft_connect::child_sheet(p, symbol).filter(|&child| child != si)
            {
                parents.entry(child).or_default().push(Parent { sheet: si, id: item.id.0, symbol });
            }
        }
    }
    circular(c, out);
    // Off-sheet connectors join by name everywhere, as every port does when the scope makes ports global.
    if coppercraft_connect::hierarchical(p) && coppercraft_connect::net_scope(p) != coppercraft_connect::NetScope::Flat {
        unlinked_ports(c, &parents, out);
        top_sheets(c, &parents, out);
    }
    for (i, sheet) in p.sheets.iter().enumerate() {
        if !sheet.file.is_empty() && let Some(first) = p.sheets[..i].iter().find(|o| o.file.eq_ignore_ascii_case(&sheet.file)) {
            out.push(ErcViolation { kind: "duplicate_project_files", message: format!("sheets {} and {} are both stored as {}, so saving one overwrites the other", first.name, sheet.name, sheet.file), fix: format!("rename {} so each sheet has a file of its own (sch.sheet.set {{\"sheet\": {i}, \"name\": ...}})", sheet.name), at: None, items: sheet.items.first().map(|it| SchRef { sheet: i, id: it.id.0, pin: None }).into_iter().collect(), ..Default::default() });
        }
    }
}

/// A sheet that opens itself, straight or through the sheets below it. Each loop is said once, at
/// the sheet symbol that closes it.
fn circular(c: &Ctx, out: &mut Vec<ErcViolation>) {
    let sheets = &c.drawing.sheets;
    let below: Vec<Vec<(usize, Spot)>> = sheets.iter().enumerate().map(|(si, sheet)| sheet.items.iter().filter_map(|item| {
        let sch::Kind::SheetSymbol(ss) = &item.kind else { return None };
        // A symbol named like its own sheet is a slip in the name unless its file says so too.
        let child = coppercraft_connect::child_sheet(c.drawing, ss).filter(|&x| x != si || !ss.file.is_empty() && ss.file.eq_ignore_ascii_case(&sheet.file))?;
        Some((child, Spot { sheet: si, id: item.id.0, at: ss.at }))
    }).collect()).collect();
    // Walk down from every sheet, keeping the way there.
    let mut done = vec![false; sheets.len()];
    for top in 0..sheets.len() {
        let mut way: Vec<(usize, usize)> = if done[top] { vec![] } else { vec![(top, 0)] };
        while let Some((at, next)) = way.last_mut() {
            let Some(&(child, spot)) = below[*at].get(*next) else {
                done[*at] = true;
                way.pop();
                continue;
            };
            *next += 1;
            if let Some(start) = way.iter().position(|w| w.0 == child) {
                let names: Vec<&str> = way[start..].iter().map(|w| w.0).chain([child]).map(|i| sheets[i].name.as_str()).collect();
                report(out, "circular_sheets", spot, format!("sheet {} contains itself: {}", sheets[child].name, names.join(" > ")), "a sheet cannot be below itself: delete this sheet symbol (edit.delete), or point it at another sheet (sch.set_property {\"name\": \"file\"})");
            } else if !done[child] {
                way.push((child, 0));
            }
        }
    }
}

/// A port on a child sheet that no sheet entry above names: it reaches nothing outside its sheet.
fn unlinked_ports(c: &Ctx, parents: &BTreeMap<usize, Vec<Parent>>, out: &mut Vec<ErcViolation>) {
    let p = c.drawing;
    for (&ci, ups) in parents {
        let named: HashSet<String> = ups.iter().flat_map(|up| up.symbol.entries.iter().map(|e| fold(base(port_name(&e.name))))).collect();
        let up = &ups[0];
        for item in &p.sheets[ci].items {
            let sch::Kind::Port(port) = &item.kind else { continue };
            if port.io == sch::PortIo::OffSheet || named.contains(&fold(base(&port.name))) {
                continue;
            }
            let spot = Spot { sheet: ci, id: item.id.0, at: port.at };
            report(out, "port_not_linked", spot, format!("port {} on {} has no sheet entry on sheet symbol {} ({}), so it connects to nothing above", port.name, p.sheets[ci].name, up.symbol.name, p.sheets[up.sheet].name), format!("add the entry: sch.place.sheet_entry {{\"sheet\": {}, \"id\": {}, \"name\": \"{}\"}}, or delete the port (edit.delete)", up.sheet, up.id, port.name));
        }
    }
}

/// More than one sheet with a circuit on it that no sheet symbol refers to, in a design that has
/// a hierarchy: only one can be the top.
fn top_sheets(c: &Ctx, parents: &BTreeMap<usize, Vec<Parent>>, out: &mut Vec<ErcViolation>) {
    let p = c.whole;
    let tops = top::candidates(p);
    if parents.is_empty() || tops.len() < 2 {
        return;
    }
    let names: Vec<&str> = tops.iter().map(|&i| p.sheets[i].name.as_str()).collect();
    let items = tops.iter().filter_map(|&i| p.sheets[i].items.first().map(|it| SchRef { sheet: i, id: it.id.0, pin: None })).collect();
    let (what, choose) = match top::top_sheet(p) {
        Some(t) => (format!("{} is used as the top, and what is not under it is in no netlist, BOM or board: {}", p.sheets[t].name, top::left_out_names(p).join(", ")), "; to use another sheet as the top, sch.set_top_sheet"),
        None => ("Only one can be the top of the design, and the ports of the others join nothing".to_string(), ", or name the top to leave the others out (sch.set_top_sheet {\"sheet\": ...})"),
    };
    out.push(ErcViolation { kind: "multiple_top_level", message: format!("{} sheets have no sheet symbol above them: {}. {what}", tops.len(), names.join(", ")), fix: format!("place a sheet symbol for each of the others on the sheet above it (sch.place.sheet_symbol {{\"child_sheet\": ...}}), or remove a sheet that is not part of the design (sch.sheet.remove){choose}"), at: None, items, ..Default::default() });
}
