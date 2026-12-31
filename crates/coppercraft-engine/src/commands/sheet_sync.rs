//! Design > Synchronize Sheet Entries and Ports, one symbol at a time: a preview that pairs
//! a sheet symbol's entries with its child sheet's ports, and an apply that makes the
//! chosen updates in either direction as one undoable step.
//!
//! Matching follows the connectivity compiler: an entry joins every port on the child sheet
//! with exactly its name, off sheet connectors included. `Repeat(SIG)` is an entry for port SIG.

use super::{params, push_sch, sheet_mut};
use crate::{Command, Error, Result, Session};
use coppercraft_connect::channels::port_name;
use coppercraft_model::geom::{Coord, Point, distance_to_segment, mil, pt};
use coppercraft_model::{Id, Project, sch};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_SHEET_SYNC_PREVIEW, &SCH_SHEET_SYNC_APPLY]
}

/// How one entry and its port (or a lone entry or port) compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Same name, same direction (or the port is an off sheet connector).
    Matched,
    /// Same name, different direction.
    IoMismatch,
    /// An entry with no port of its name on the child sheet.
    EntryOnly,
    /// A port with no entry of its name on the symbol.
    PortOnly,
    /// Names that differ only in case, ports of one name with different directions, or two
    /// entries of one name: shown, but nothing is chosen for them by default.
    Ambiguous,
}

/// One line of the preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// The entry's name.
    pub entry: Option<String>,
    pub entry_io: Option<sch::PortIo>,
    /// The port's name.
    pub port: Option<String>,
    /// The direction of its ports, leaving out off sheet connectors (which join by name only).
    pub port_io: Option<sch::PortIo>,
    /// How many ports on the child sheet carry this name.
    pub ports: usize,
    pub status: Status,
    /// Why an ambiguous row is ambiguous.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// What else this port joins besides this symbol: other sheet symbols for the same child
    /// with an entry of its name, and ports on other sheets it reaches as an off sheet connector
    /// (or under a global net scope). Renaming or removing the port would cut them off, so those
    /// updates are refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
}

fn ports(sheet: &sch::Sheet) -> impl Iterator<Item = &sch::Port> {
    sheet.items.iter().filter_map(|it| if let sch::Kind::Port(p) = &it.kind { Some(p) } else { None })
}

/// The symbol `id` on `sheet`, and the index of its child sheet.
fn symbol(project: &Project, sheet: usize, id: u64) -> Result<(&sch::SheetSymbol, usize)> {
    let sh = project.sheets.get(sheet).ok_or_else(|| Error::Refused(format!("no sheet {sheet}")))?;
    let item = sh.items.iter().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
    let sch::Kind::SheetSymbol(ss) = &item.kind else { return Err(Error::Refused(format!("item {id} is not a sheet symbol"))) };
    let child = coppercraft_connect::child_sheet(project, ss).ok_or_else(|| Error::Refused(format!("{} has no sheet (sch.design.create_sheet_from_symbol makes one)", ss.name)))?;
    Ok((ss, child))
}

/// Whether ports named `name` on `child` join same-named ports on other sheets: off sheet
/// connectors always do, every port does under a Global or Flat effective net scope.
fn global(project: &Project, child: usize, name: &str) -> bool {
    use coppercraft_connect::NetScope;
    matches!(coppercraft_connect::effective_scope(project), NetScope::Global | NetScope::Flat) || ports(&project.sheets[child]).any(|p| p.name == name && p.io == sch::PortIo::OffSheet)
}

/// The other sheets with a port that a global port named `name` would join, as "port NAME on Sheet".
fn joined_elsewhere(project: &Project, child: usize, name: &str) -> Vec<String> {
    use coppercraft_connect::NetScope;
    let all = matches!(coppercraft_connect::effective_scope(project), NetScope::Global | NetScope::Flat);
    let mut v = vec![];
    for (si, sh) in project.sheets.iter().enumerate() {
        if si != child && ports(sh).any(|p| p.name == name && (all || p.io == sch::PortIo::OffSheet)) {
            v.push(format!("port {name} on {}", sh.name));
        }
    }
    v
}

/// What else uses port `name` on `child` besides symbol `id` on `sheet`: other symbols for
/// `child` with an entry of the name ("Symbol on Sheet"), and the ports it reaches on other
/// sheets when it is global ("port NAME on Sheet").
fn sharing(project: &Project, sheet: usize, id: u64, child: usize, name: &str) -> Vec<String> {
    let mut v = if global(project, child, name) { joined_elsewhere(project, child, name) } else { vec![] };
    for (si, sh) in project.sheets.iter().enumerate() {
        for it in &sh.items {
            if let sch::Kind::SheetSymbol(ss) = &it.kind
                && !(si == sheet && it.id.0 == id)
                && ss.entries.iter().any(|e| port_name(&e.name) == name)
                && coppercraft_connect::child_sheet(project, ss) == Some(child)
            {
                v.push(format!("{} on {}", ss.name, sh.name));
            }
        }
    }
    v
}

/// What renaming the ports `port` on `child` to `entry` would newly join: other symbols with an
/// entry `entry`, and same-named ports elsewhere when the ports are (or the scope makes them) global.
fn rename_joins(project: &Project, sheet: usize, id: u64, child: usize, port: &str, entry: &str) -> Vec<String> {
    let mut v = sharing(project, sheet, id, child, entry);
    if global(project, child, port) {
        for x in joined_elsewhere(project, child, entry) {
            if !v.contains(&x) {
                v.push(x);
            }
        }
    }
    v
}

/// Pair the entries of symbol `id` on `sheet` with the ports of its child sheet.
pub fn preview(project: &Project, sheet: usize, id: u64) -> Result<(usize, Vec<Row>)> {
    let (ss, child) = symbol(project, sheet, id)?;
    // Ports grouped by name, in sheet order: (name, directions seen apart from off sheet, count).
    let mut groups: Vec<(String, Vec<sch::PortIo>, usize)> = vec![];
    for p in ports(&project.sheets[child]) {
        let k = match groups.iter().position(|g| g.0 == p.name) {
            Some(k) => k,
            None => {
                groups.push((p.name.clone(), vec![], 0));
                groups.len() - 1
            }
        };
        groups[k].2 += 1;
        if p.io != sch::PortIo::OffSheet && !groups[k].1.contains(&p.io) {
            groups[k].1.push(p.io);
        }
    }
    let io_of = |ios: &[sch::PortIo]| ios.first().copied().or(Some(sch::PortIo::OffSheet));
    let mut used = vec![false; groups.len()];
    let mut rows = vec![];
    for e in &ss.entries {
        let wants = port_name(&e.name);
        let twin = ss.entries.iter().filter(|o| port_name(&o.name).eq_ignore_ascii_case(wants)).count() > 1;
        let exact = groups.iter().position(|g| g.0 == wants);
        // A port whose name differs only in case, when no entry has its exact name.
        let near = exact.is_none().then(|| groups.iter().position(|g| g.0.eq_ignore_ascii_case(wants) && !ss.entries.iter().any(|o| port_name(&o.name) == g.0))).flatten();
        let Some(g) = exact.or(near) else {
            let (status, note) = if twin { (Status::Ambiguous, "another entry has this name".to_string()) } else { (Status::EntryOnly, String::new()) };
            // What a new port of this name would join besides this symbol.
            let shared = sharing(project, sheet, id, child, wants);
            rows.push(Row { entry: Some(e.name.clone()), entry_io: Some(e.io), port: None, port_io: None, ports: 0, status, note, shared });
            continue;
        };
        used[g] = true;
        let (name, ios, n) = &groups[g];
        let (status, note) = if twin {
            (Status::Ambiguous, "another entry has this name".to_string())
        } else if near.is_some() {
            (Status::Ambiguous, "the names differ only in case".to_string())
        } else if ios.len() > 1 {
            (Status::Ambiguous, "the ports of this name have different directions".to_string())
        } else if ios.first().is_some_and(|io| *io != e.io) {
            (Status::IoMismatch, String::new())
        } else {
            (Status::Matched, String::new())
        };
        let mut shared = sharing(project, sheet, id, child, name);
        // Renaming the port to the entry's name must not join anything new either.
        if *name != wants {
            for x in rename_joins(project, sheet, id, child, name, wants) {
                if !shared.contains(&x) {
                    shared.push(x);
                }
            }
        }
        rows.push(Row { entry: Some(e.name.clone()), entry_io: Some(e.io), port: Some(name.clone()), port_io: io_of(ios), ports: *n, status, note, shared });
    }
    for (_, (name, ios, n)) in groups.iter().enumerate().filter(|(g, _)| !used[*g]) {
        let (status, note) = if ios.len() > 1 { (Status::Ambiguous, "the ports of this name have different directions".to_string()) } else { (Status::PortOnly, String::new()) };
        let shared = sharing(project, sheet, id, child, name);
        rows.push(Row { entry: None, entry_io: None, port: Some(name.clone()), port_io: io_of(ios), ports: *n, status, note, shared });
    }
    Ok((child, rows))
}

/// One update, as `sch.design.sheet_sync.apply` takes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// Add an entry for the port `port`, with its direction.
    AddEntry { port: String },
    /// Add a port for the entry `entry` to the child sheet, with its direction.
    AddPort { entry: String },
    /// Give the entry `entry` the direction of the port `port`.
    EntryIoFromPort { entry: String, port: String },
    /// Give every port named `port` (not off sheet connectors) the direction of the entry `entry`.
    PortIoFromEntry { entry: String, port: String },
    /// Rename the entry `entry` to `port` (its place on the symbol, and so its wiring, stays).
    RenameEntry { entry: String, port: String },
    /// Rename every port named `port` to `entry` (they stay where they are).
    RenamePort { entry: String, port: String },
    RemoveEntry { entry: String },
    RemovePort { port: String },
}

fn symbol_mut(s: &mut Session, sheet: usize, id: u64) -> Result<&mut sch::SheetSymbol> {
    let item = sheet_mut(s, sheet)?.items.iter_mut().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
    match &mut item.kind {
        sch::Kind::SheetSymbol(ss) => Ok(ss),
        _ => Err(Error::Refused(format!("item {id} is not a sheet symbol"))),
    }
}

/// The index of the one entry named `name`; refused when there is none, or when another entry
/// has the same name in any case (which one is meant is not clear).
fn entry_index(ss: &sch::SheetSymbol, name: &str) -> Result<usize> {
    let k = ss.entries.iter().position(|e| e.name == name).ok_or_else(|| Error::Refused(format!("{} has no entry {name}", ss.name)))?;
    if ss.entries.iter().filter(|e| e.name.eq_ignore_ascii_case(name)).count() > 1 {
        return Err(Error::Refused(format!("{} has more than one entry named {name}; rename one first (sch.sheet_entry.set)", ss.name)));
    }
    Ok(k)
}

/// The direction of the ports named `name` on `child`, leaving out off sheet connectors.
fn port_io(s: &Session, child: usize, name: &str) -> Result<sch::PortIo> {
    let mut all = ports(&s.project.sheets[child]).filter(|p| p.name == name).peekable();
    if all.peek().is_none() {
        return Err(Error::Refused(format!("the child sheet has no port {name}")));
    }
    let ios: Vec<_> = all.map(|p| p.io).filter(|io| *io != sch::PortIo::OffSheet).collect();
    match ios.first() {
        None => Err(Error::Refused(format!("{name} on the child sheet is only off sheet connectors, which have no direction to copy"))),
        Some(io) if ios.iter().any(|x| x != io) => Err(Error::Refused(format!("the ports named {name} have different directions; set them first with port_io_from_entry"))),
        Some(io) => Ok(*io),
    }
}

/// Refuse giving a port the off sheet direction of entry `entry`: that makes it global, joining
/// every same-named off sheet connector in the design.
fn local(io: sch::PortIo, entry: &str) -> Result<()> {
    if io == sch::PortIo::OffSheet {
        return Err(Error::Refused(format!("the entry {entry} is marked off sheet; a port with that direction would join every off sheet connector named {entry} in the design. Give the entry a direction first (sch.sheet_entry.set)")));
    }
    Ok(())
}

/// Refuse a change to port `port` that would cut off (or, adding it, join) other symbols or
/// sheets that use its name.
fn not_shared(s: &Session, sheet: usize, id: u64, child: usize, port: &str, what: &str) -> Result<()> {
    let others = sharing(&s.project, sheet, id, child, port);
    if others.is_empty() {
        return Ok(());
    }
    let (does, fix) = if what == "add" { ("would also connect", "place it with sch.place.port if that is meant") } else { ("also connects", "change the entry instead, or update those too") };
    Err(Error::Refused(format!("cannot {what} the port {port}: it {does} {}; {fix}", others.join(", "))))
}

/// Whether a new connection point at `p` on `sheet` would touch anything the compiler joins:
/// a wire or bus anywhere along it, or a pin end, label, power port, port end, sheet entry,
/// harness entry, junction or parameter set at the point.
fn touches(project: &Project, sheet: usize, p: Point) -> bool {
    let on = |a: Point, b: Point| distance_to_segment(p, a, b) < 1.0;
    project.sheets[sheet].items.iter().any(|it| match &it.kind {
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } => points.windows(2).any(|w| on(w[0], w[1])) || points.contains(&p),
        sch::Kind::Junction { at } => *at == p,
        sch::Kind::Component(c) => c.symbol.pins.iter().filter(|pin| pin.part == 0 || pin.part == c.part).any(|pin| c.placement.apply(pin.hot()) == p),
        sch::Kind::NetLabel(l) => l.at == p,
        sch::Kind::PowerPort(q) => q.at == p,
        sch::Kind::ParameterSet(q) => q.at == p,
        sch::Kind::Port(q) => coppercraft_connect::port_ends(q).contains(&p),
        sch::Kind::SheetSymbol(ss) => ss.entries.iter().any(|e| coppercraft_connect::entry_point(ss, e) == p),
        sch::Kind::HarnessConnector(c) => c.entries.iter().any(|e| coppercraft_connect::harness::entry_point(c, e) == p),
        _ => false,
    })
}

/// A free offset for a new entry on `side` of symbol `ss` (on `sheet`): 100 mil clear of the
/// other entries and touching nothing on the sheet. The second value is the taller size the
/// symbol needs when the side is full; refused when growing would move entries on the bottom.
fn free_offset(project: &Project, sheet: usize, ss: &sch::SheetSymbol, side: sch::Side) -> Result<(Coord, Option<Coord>)> {
    let step = mil(100.0);
    let taken: Vec<Coord> = ss.entries.iter().filter(|e| e.side == side).map(|e| e.offset).collect();
    let clear = |o: Coord| taken.iter().all(|t| (t - o).abs() >= step) && !touches(project, sheet, coppercraft_connect::entry_point(ss, &sch::SheetEntry { side, offset: o, ..Default::default() }));
    let bottom = ss.entries.iter().any(|e| e.side == sch::Side::Bottom);
    let mut o = step * 2;
    while o <= ss.size.y + mil(10_000.0) {
        let grows = o > ss.size.y - step;
        if grows && bottom {
            return Err(Error::Refused(format!("{} has no free place for another entry on that side, and making it taller would move the entries on its bottom edge; resize it first", ss.name)));
        }
        if clear(o) {
            return Ok((o, grows.then_some(o + step * 2)));
        }
        o += step * 2;
    }
    Err(Error::Refused(format!("{} has no free place for another entry on that side; clear the wires beside it or resize it first", ss.name)))
}

/// A free place for a new port on `child`: columns from the left, top down, clear of every
/// other port, with neither end touching anything. Refused when the sheet has none.
fn free_port_spot(s: &Session, child: usize) -> Result<Point> {
    let (w, h) = (mil(600.0), mil(100.0));
    let sh = &s.project.sheets[child];
    let taken: Vec<_> = ports(sh).map(|p| (p.at, p.width.max(w))).collect();
    // Inside the drawing area: 500 mil in from its right and top edges, at most 4200 mil up.
    let edge = coppercraft_model::frame::drawing_area(&s.project, sh).map_or(sh.size.x, |(area, block)| if block.min.x >= area.max.x { area.max.x } else { sh.size.x });
    let right = if sh.size.x > 0 { edge - mil(500.0) } else { mil(17_000.0) };
    let top = if sh.size.y > 0 { (sh.size.y - mil(500.0)).min(mil(4200.0)) } else { mil(4200.0) };
    let mut x = mil(1000.0).min(right - w).max(mil(500.0));
    while x + w <= right {
        let mut y = top - top % mil(200.0);
        while y >= mil(200.0) {
            let apart = taken.iter().all(|(at, pw)| (at.y - y).abs() >= h * 2 || at.x + pw <= x || x + w <= at.x);
            if apart && !touches(&s.project, child, pt(x, y)) && !touches(&s.project, child, pt(x + w, y)) {
                return Ok(pt(x, y));
            }
            y -= mil(200.0);
        }
        x += mil(800.0);
    }
    Err(Error::Refused(format!("{} has no free place for a new port; place it with sch.place.port instead", sh.name)))
}

fn apply(s: &mut Session, sheet: usize, id: u64, child: usize, a: &Action) -> Result<()> {
    match a {
        Action::AddEntry { port } => {
            // Off sheet connectors alone carry no direction: the entry is unspecified.
            let only_off = ports(&s.project.sheets[child]).filter(|p| p.name == *port).all(|p| p.io == sch::PortIo::OffSheet);
            let io = if only_off && ports(&s.project.sheets[child]).any(|p| p.name == *port) { sch::PortIo::Unspecified } else { port_io(s, child, port)? };
            let (ss, _) = symbol(&s.project, sheet, id)?;
            if ss.entries.iter().any(|e| port_name(&e.name).eq_ignore_ascii_case(port)) {
                return Err(Error::Refused(format!("{} already has an entry {port}", ss.name)));
            }
            // As the bulk command places them: outputs down the right, the rest down the left.
            let side = if io == sch::PortIo::Output { sch::Side::Right } else { sch::Side::Left };
            let (offset, grow) = free_offset(&s.project, sheet, ss, side)?;
            let ss = symbol_mut(s, sheet, id)?;
            if let Some(h) = grow {
                ss.size.y = h;
            }
            ss.entries.push(sch::SheetEntry { name: port.clone(), side, offset, io, ..Default::default() });
        }
        Action::AddPort { entry } => {
            let ss = symbol_mut(s, sheet, id)?;
            let io = ss.entries[entry_index(ss, entry)?].io;
            local(io, entry)?;
            let entry = port_name(entry);
            if ports(&s.project.sheets[child]).any(|p| p.name.eq_ignore_ascii_case(entry)) {
                return Err(Error::Refused(format!("the child sheet already has a port {entry}")));
            }
            not_shared(s, sheet, id, child, entry, "add")?;
            let at = free_port_spot(s, child)?;
            push_sch(s, child, sch::Kind::Port(sch::Port { at, name: entry.into(), io, width: sch::Port::fit_width(entry).max(mil(600.0)), height: mil(100.0), vertical: false, ..Default::default() }))?;
        }
        Action::EntryIoFromPort { entry, port } => {
            let io = port_io(s, child, port)?;
            let ss = symbol_mut(s, sheet, id)?;
            let k = entry_index(ss, entry)?;
            ss.entries[k].io = io;
        }
        Action::PortIoFromEntry { entry, port } => {
            let ss = symbol_mut(s, sheet, id)?;
            let io = ss.entries[entry_index(ss, entry)?].io;
            local(io, entry)?;
            let mut n = 0;
            for it in &mut s.project.sheets[child].items {
                if let sch::Kind::Port(p) = &mut it.kind
                    && p.name == *port
                    && p.io != sch::PortIo::OffSheet
                {
                    p.io = io;
                    n += 1;
                }
            }
            if n == 0 {
                return Err(Error::Refused(format!("the child sheet has no port {port} with a direction")));
            }
        }
        Action::RenameEntry { entry, port } => {
            if !ports(&s.project.sheets[child]).any(|p| p.name == *port) {
                return Err(Error::Refused(format!("the child sheet has no port {port}")));
            }
            let ss = symbol_mut(s, sheet, id)?;
            let k = entry_index(ss, entry)?;
            if ss.entries.iter().enumerate().any(|(i, e)| i != k && port_name(&e.name).eq_ignore_ascii_case(port)) {
                return Err(Error::Refused(format!("{} already has an entry {port}", ss.name)));
            }
            ss.entries[k].name = if port_name(entry) == entry { port.clone() } else { format!("Repeat({port})") };
        }
        Action::RenamePort { entry, port } => {
            entry_index(symbol_mut(s, sheet, id)?, entry)?;
            let entry = port_name(entry);
            if !ports(&s.project.sheets[child]).any(|p| p.name == *port) {
                return Err(Error::Refused(format!("the child sheet has no port {port}")));
            }
            if ports(&s.project.sheets[child]).any(|p| p.name != *port && p.name.eq_ignore_ascii_case(entry)) {
                return Err(Error::Refused(format!("the child sheet already has a port {entry}")));
            }
            not_shared(s, sheet, id, child, port, "rename")?;
            // Nor may the new name join other symbols' entries, or global ports elsewhere.
            let joins = rename_joins(&s.project, sheet, id, child, port, entry);
            if !joins.is_empty() {
                return Err(Error::Refused(format!("cannot rename the port {port} to {entry}: it would also connect {}; rename the entry instead", joins.join(", "))));
            }
            for it in &mut s.project.sheets[child].items {
                if let sch::Kind::Port(p) = &mut it.kind
                    && p.name == *port
                {
                    p.name = entry.into();
                }
            }
        }
        Action::RemoveEntry { entry } => {
            let ss = symbol_mut(s, sheet, id)?;
            let k = entry_index(ss, entry)?;
            ss.entries.remove(k);
        }
        Action::RemovePort { port } => {
            if !ports(&s.project.sheets[child]).any(|p| p.name == *port) {
                return Err(Error::Refused(format!("the child sheet has no port {port}")));
            }
            not_shared(s, sheet, id, child, port, "remove")?;
            s.project.sheets[child].items.retain(|i| !matches!(&i.kind, sch::Kind::Port(p) if p.name == *port));
        }
    }
    Ok(())
}

cmd!(SCH_SHEET_SYNC_PREVIEW, "sch.design.sheet_sync.preview", "Preview Sheet Entry and Port Sync", "Compare the entries of the sheet symbol `id` on `sheet` with the ports of its child sheet, without changing anything. An entry joins every port of exactly its name. Each row has `entry`/`entry_io`, `port`/`port_io`, `ports` (how many ports carry the name), `shared` (what else the port connects: other symbols for the same sheet, and ports on other sheets when it is global; renaming or removing it is refused) and a `status`: matched, io_mismatch, entry_only, port_only, or ambiguous (names that differ only in case, ports of one name with different directions, or two entries of one name; `note` says which). sch.design.sheet_sync.apply makes the updates.", edits: false, effect: Reads,
    example: json!({"sheet": 0, "id": 12}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64 }
        let a: A = params("sch.design.sheet_sync.preview", v)?;
        let (child, rows) = preview(&s.project, a.sheet, a.id)?;
        Ok(json!({"child": child, "rows": rows}))
    });

cmd!(SCH_SHEET_SYNC_APPLY, "sch.design.sheet_sync.apply", "Synchronize Sheet Entries and Ports", "Update the sheet symbol `id` on `sheet` and its child sheet, as one undoable step. `actions` is a list run in order, each {action, ...}: add_entry {port}, add_port {entry}, entry_io_from_port {entry, port}, port_io_from_entry {entry, port}, rename_entry {entry, port} (the entry takes the port's name), rename_port {entry, port} (every port of that name takes the entry's name), remove_entry {entry}, remove_port {port}. Renames and direction changes keep entries and ports where they are, so their wiring stays, and new entries and ports go in free places that touch no wire, pin or label (refused when there is none). Renaming or removing a port that something else uses (`shared` in the preview) is refused, as is an action on an entry whose name two entries share, and giving a port the direction of an entry marked off sheet. If any action is refused nothing changes.",
    edits: true,
    example: json!({"sheet": 0, "id": 12, "actions": [{"action": "add_entry", "port": "EN"}, {"action": "entry_io_from_port", "entry": "SDA", "port": "SDA"}]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64, actions: Vec<Action> }
        let a: A = params("sch.design.sheet_sync.apply", v)?;
        if a.actions.is_empty() {
            return Err(Error::Refused("choose at least one update".into()));
        }
        let (_, child) = symbol(&s.project, a.sheet, a.id)?;
        for act in &a.actions {
            apply(s, a.sheet, a.id, child, act)?;
        }
        let (_, rows) = preview(&s.project, a.sheet, a.id)?;
        Ok(json!({"applied": a.actions.len(), "rows": rows}))
    });
