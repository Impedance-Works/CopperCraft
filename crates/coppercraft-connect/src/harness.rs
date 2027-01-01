//! Signal harnesses: which harness connectors one harness joins, and what is wrong with it.
//!
//! A signal harness is a thick polyline. Its ends land on harness connectors (at the middle of
//! the connector's exit edge) or on other harness segments. Harnesses also join by name: a net
//! label, port or sheet entry on a harness gives it a name, and same-named harnesses are one,
//! across sheets as nets are (ports in a sheet symbol's child sheet carry it down the
//! hierarchy). Every connector of one harness shares its signals: an entry on one connector
//! is the same net as the same-named entry on the others (`netlist` does the joining). A net
//! label with the harness's name and a signal's, as `SPI0.SCK` on a sheet with a harness SPI0,
//! is that signal too, with or without a connector on its sheet.

use crate::spelling::{fold, same};
use crate::{Strength, child_sheet, on};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::sch::{HarnessConnector, Kind, Side};
use coppercraft_model::{Id, Project};
use std::collections::{HashMap, HashSet};

pub use coppercraft_model::contact::{harness_entry_point as entry_point, harness_entry_side as entry_side};

/// Where the signal harness leaves the connector: the middle of its exit edge.
pub fn exit_point(c: &HarnessConnector) -> Point {
    let (x, y) = (c.at.x, c.at.y);
    let (down, across) = (c.exit.unwrap_or(c.size.y / 2), c.exit.unwrap_or(c.size.x / 2));
    match c.side {
        Side::Left => pt(x, y - down),
        Side::Right => pt(x + c.size.x, y - down),
        Side::Top => pt(x + across, y),
        Side::Bottom => pt(x + across, y - c.size.y),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    /// An entry that no other connector on the same harness has.
    UnmatchedEntry,
    /// Connectors of one harness with different types, or an entry the type does not list.
    TypeMismatch,
    /// A harness end touching nothing, or a connector with no harness.
    Dangling,
    /// Ports and sheet entries joined by a harness that reaches no connector, so nothing gives it a type.
    NoType,
}

#[derive(Debug, Clone)]
pub struct Issue {
    pub kind: IssueKind,
    pub sheet: usize,
    pub id: Id,
    pub at: Point,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Harnesses {
    /// Harness group of each connector, by (sheet, index in the sheet's items).
    /// Harness group of each net label that names a harness and a signal of it, the same way.
    pub group_of: HashMap<(usize, usize), usize>,
    /// The harness type each port or sheet entry on a harness carries, by (sheet, index in the
    /// sheet's items, index of the entry; 0 for a port). The connectors on the same sheet
    /// decide, then for an entry those on the sheet below it, then all. Left out where the harness reaches no connector, or
    /// connectors of different types.
    pub carried: HashMap<(usize, usize, usize), String>,
    /// The signal each of those net labels names: `SCK` for `SPI0.SCK`.
    pub signal_of: HashMap<(usize, usize), String>,
    pub issues: Vec<Issue>,
    /// The names each harness has, by group: a signal harness's own name, a net label, port or
    /// sheet entry on it, with the sheet it is on and how strong it is.
    pub(crate) names: HashMap<usize, Vec<(usize, Strength, String)>>,
    /// The (sheet, group) of each harness that a port takes off its sheet.
    pub(crate) leaving: HashSet<(usize, usize)>,
}

struct U(Vec<usize>);
impl U {
    fn add(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a] = b;
    }
}

fn mm(p: Point) -> String {
    format!("({:.2}, {:.2}) mm", p.x as f64 / 1e6, p.y as f64 / 1e6)
}

/// The harness and the signal of it that a net label names: `SPI0.SCK` is SCK of the one harness
/// called SPI0 on the label's sheet. None when no harness there has the name, or several do.
fn signal_named<'a>(text: &'a str, called: &HashMap<String, Vec<usize>>, u: &mut U) -> Option<(usize, &'a str)> {
    let (harnesses, signal) = text.rmatch_indices('.').filter(|(dot, _)| dot + 1 < text.len()).find_map(|(dot, _)| Some((called.get(&fold(&text[..dot]))?, &text[dot + 1..])))?;
    let group = u.find(harnesses[0]);
    harnesses.iter().all(|&h| u.find(h) == group).then_some((group, signal))
}

/// Leave out of a net's names the labels that say which signal of a harness it is (`signals`, by
/// sheet and text), when it has a name of its own. Two different signals on one net stay, to be
/// told as any two names are.
pub(crate) fn drop_addresses<'a>(names: &mut Vec<(Strength, &'a str, usize)>, signals: &HashMap<(usize, &'a str), &'a str>) {
    let signal = |n: &(Strength, &'a str, usize)| (n.0 == Strength::Label).then(|| signals.get(&(n.2, n.1)).copied()).flatten();
    let mut said = names.iter().filter_map(signal);
    let Some(first) = said.next() else { return };
    if said.all(|s| same(s, first)) && names.iter().any(|n| n.0 > Strength::Entry && signal(n).is_none()) {
        names.retain(|n| signal(n).is_none());
    }
}

/// Group the harness connectors of `project` and find what is wrong. `hier` says whether net
/// labels stay on their sheet (the same flag `netlist` works out).
pub fn analyse(project: &Project, hier: bool) -> Harnesses {
    let global_ports = !hier || crate::effective_scope(project) == crate::NetScope::Flat;
    analyse_scoped(project, hier, global_ports)
}

/// A port or entry on a harness, the sheet below the entry, and its node.
type Held = ((usize, usize, usize), Option<usize>, usize);

pub(crate) fn analyse_scoped(project: &Project, local_labels: bool, global_ports: bool) -> Harnesses {
    let mut u = U(vec![]);
    let mut keys: HashMap<String, usize> = HashMap::new();
    let mut key = |u: &mut U, k: String| *keys.entry(k).or_insert_with(|| u.add());
    let label_key = |si: usize, t: &str| if local_labels { format!("L/{si}/{}", fold(t)) } else { format!("L/{}", fold(t)) };
    let mut conns: Vec<(usize, usize, usize)> = vec![]; // (sheet, item, node)
    let mut held: Vec<Held> = vec![];
    let mut called: Vec<HashMap<String, Vec<usize>>> = vec![]; // the harnesses of each name on each sheet
    let mut dotted: Vec<(usize, usize, &str)> = vec![]; // net labels that may name a signal of one
    let mut found: Vec<(usize, Strength, String, usize)> = vec![]; // names of harnesses, with their sheet and node
    let mut out = Harnesses::default();

    for (si, sheet) in project.sheets.iter().enumerate() {
        let mut lines: Vec<(usize, usize, &[Point])> = vec![];
        let mut named: HashMap<String, Vec<usize>> = HashMap::new();
        for (ii, item) in sheet.items.iter().enumerate() {
            match &item.kind {
                Kind::SignalHarness { points, name } => {
                    let n = u.add();
                    if !name.is_empty() {
                        let k = key(&mut u, label_key(si, name));
                        u.join(n, k);
                        named.entry(fold(name)).or_default().push(n);
                        found.push((si, Strength::Label, name.clone(), n));
                    }
                    lines.push((n, ii, points));
                }
                Kind::HarnessConnector(_) => {
                    let n = u.add();
                    conns.push((si, ii, n));
                }
                _ => {}
            }
        }
        let touch = |p: Point, l: &(usize, usize, &[Point])| l.2.windows(2).any(|w| on(p, w[0], w[1])) || l.2.len() == 1 && l.2[0].distance(p) < 1.0;
        for &(csi, ii, n) in conns.iter().filter(|c| c.0 == si) {
            let Kind::HarnessConnector(c) = &project.sheets[csi].items[ii].kind else { continue };
            let ex = exit_point(c);
            for l in &lines {
                if touch(ex, l) {
                    u.join(n, l.0);
                }
            }
        }
        for a in &lines {
            for b in &lines {
                if a.0 != b.0 && [a.2.first(), a.2.last()].into_iter().flatten().any(|e| touch(*e, b)) {
                    u.join(a.0, b.0);
                }
            }
        }
        // Names carried by labels, ports and sheet entries sitting on a harness.
        for (ii, item) in sheet.items.iter().enumerate() {
            let mut carry = |at: &[Point], keys_: Vec<String>, name: Option<(&str, Strength)>, entry: Option<(usize, Option<usize>)>, u: &mut U| {
                for l in &lines {
                    if at.iter().any(|p| touch(*p, l)) {
                        held.extend(entry.map(|(e, below)| ((si, ii, e), below, l.0)));
                        if let Some((name, strength)) = name {
                            // A sheet entry's name says what the harness is called, not what
                            // `NAME.SIGNAL` labels may use.
                            if strength != Strength::Entry {
                                named.entry(fold(name)).or_default().push(l.0);
                            }
                            found.push((si, strength, name.to_string(), l.0));
                        }
                        for k in &keys_ {
                            let kn = key(u, k.clone());
                            u.join(l.0, kn);
                        }
                    }
                }
            };
            match &item.kind {
                Kind::NetLabel(l) if lines.iter().any(|h| touch(l.at, h)) => carry(&[l.at], vec![label_key(si, &l.text)], Some((&l.text, Strength::Label)), None, &mut u),
                Kind::NetLabel(l) if l.text.contains('.') && crate::bus_range(&l.text).is_none() => dotted.push((si, ii, &l.text)),
                Kind::Port(p) => {
                    let mut ks = vec![format!("P/{si}/{}", fold(&p.name))];
                    if global_ports {
                        ks.push(format!("PG/{}", fold(&p.name)));
                    }
                    carry(&crate::port_ends(p), ks, Some((&p.name, Strength::Port)), Some((0, None)), &mut u)
                }
                Kind::SheetSymbol(ss) => {
                    if let Some(child) = child_sheet(project, ss).filter(|&c| c != si) {
                        for (k, e) in ss.entries.iter().enumerate() {
                            carry(&[crate::entry_point(ss, e)], vec![format!("P/{child}/{}", fold(&e.name))], Some((&e.name, Strength::Entry)), Some((k, Some(child))), &mut u);
                        }
                    }
                }
                _ => {}
            }
        }
        // A port or sheet entry sitting right on a connector's exit, with no harness line between.
        for &(_, ci, n) in conns.iter().filter(|c| c.0 == si) {
            let Kind::HarnessConnector(c) = &sheet.items[ci].kind else { continue };
            let ex = exit_point(c);
            for (ii, item) in sheet.items.iter().enumerate() {
                let ks = match &item.kind {
                    Kind::Port(p) if crate::port_ends(p).iter().any(|q| q.distance(ex) < 1.0) => {
                        held.push(((si, ii, 0), None, n));
                        let mut ks = vec![format!("P/{si}/{}", fold(&p.name))];
                        if global_ports {
                            ks.push(format!("PG/{}", fold(&p.name)));
                        }
                        ks
                    }
                    Kind::SheetSymbol(ss) => match child_sheet(project, ss).filter(|&c| c != si) {
                        Some(child) => {
                            let here: Vec<_> = ss.entries.iter().enumerate().filter(|(_, e)| crate::entry_point(ss, e).distance(ex) < 1.0).collect();
                            held.extend(here.iter().map(|(k, _)| ((si, ii, *k), Some(child), n)));
                            for (_, e) in &here {
                                found.push((si, Strength::Entry, e.name.clone(), n));
                            }
                            here.iter().map(|(_, e)| format!("P/{child}/{}", fold(&e.name))).collect()
                        }
                        None => continue,
                    },
                    _ => continue,
                };
                for k in ks {
                    let kn = key(&mut u, k);
                    u.join(n, kn);
                }
                if let Kind::Port(p) = &item.kind {
                    named.entry(fold(&p.name)).or_default().push(n);
                    found.push((si, Strength::Port, p.name.clone(), n));
                }
            }
        }
        called.push(named);
        // A harness end that touches nothing.
        for l in &lines {
            let Some(first) = l.2.first() else { continue };
            let last = l.2.last().unwrap();
            let mut free = vec![];
            for (k, e) in [first, last].into_iter().enumerate() {
                if l.2.len() < 2 && k == 1 {
                    continue;
                }
                let on_conn = conns.iter().filter(|c| c.0 == si).any(|&(_, ii, _)| matches!(&sheet.items[ii].kind, Kind::HarnessConnector(c) if exit_point(c).distance(*e) < 1.0));
                let on_line = lines.iter().any(|o| o.0 != l.0 && touch(*e, o));
                let on_port = sheet.items.iter().any(|i| match &i.kind {
                    Kind::Port(p) => crate::port_ends(p).iter().any(|q| q.distance(*e) < 1.0),
                    Kind::SheetSymbol(ss) => ss.entries.iter().any(|en| crate::entry_point(ss, en).distance(*e) < 1.0),
                    _ => false,
                });
                if !(on_conn || on_line || on_port) {
                    free.push(*e);
                }
            }
            for e in free {
                out.issues.push(Issue { kind: IssueKind::Dangling, sheet: si, id: sheet.items[l.1].id, at: e, message: format!("signal harness on {} has a loose end at {}; connect it to a harness connector", sheet.name, mm(e)) });
            }
        }
    }

    out.leaving = keys.iter().filter_map(|(k, n)| Some((k.strip_prefix("P/")?.split_once('/')?.0.parse().ok()?, u.find(*n)))).collect();
    // Hierarchy: a port below a sheet entry is on the same harness as the entry (keys already
    // match by name). Group the connectors.
    let mut groups: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    for &(si, ii, n) in &conns {
        let r = u.find(n);
        out.group_of.insert((si, ii), r);
        groups.entry(r).or_default().push((si, ii));
    }
    let mut labels: HashMap<usize, Vec<(usize, usize, &str)>> = HashMap::new();
    for (si, ii, text) in dotted {
        let Some((group, signal)) = signal_named(text, &called[si], &mut u) else { continue };
        out.group_of.insert((si, ii), group);
        out.signal_of.insert((si, ii), signal.to_string());
        labels.entry(group).or_default().push((si, ii, signal));
    }
    for (si, strength, name, n) in found {
        let group = u.find(n);
        out.names.entry(group).or_default().push((si, strength, name));
    }
    let mut untyped = HashSet::new();
    for (key, below, n) in held {
        let group = u.find(n);
        let Some(members) = groups.get(&group) else {
            let item = &project.sheets[key.0].items[key.1];
            let (what, at) = match &item.kind {
                Kind::SheetSymbol(ss) => (format!("sheet entry {} of sheet symbol {}", ss.entries[key.2].name, ss.name), crate::entry_point(ss, &ss.entries[key.2])),
                Kind::Port(p) => (format!("port {}", p.name), p.at),
                _ => continue,
            };
            if untyped.insert(group) {
                out.issues.push(Issue { kind: IssueKind::NoType, sheet: key.0, id: item.id, at, message: format!("the signal harness at {what} on {} at {} reaches no harness connector, so it has no harness type and carries nothing", project.sheets[key.0].name, mm(at)) });
            }
            continue;
        };
        let one = |on: Option<usize>| {
            let mut types = members.iter().filter(|m| on.is_none_or(|s| m.0 == s)).map(|&m| connector(project, m).type_name.as_str());
            types.next().filter(|t| !t.is_empty() && types.all(|x| x == *t))
        };
        if let Some(t) = one(Some(key.0)).or_else(|| below.and_then(|s| one(Some(s)))).or_else(|| one(None)) {
            out.carried.insert(key, t.to_string());
        }
    }
    group_issues(project, &groups, &labels, &mut out.issues);
    out
}

fn connector(project: &Project, (si, ii): (usize, usize)) -> &HarnessConnector {
    match &project.sheets[si].items[ii].kind {
        Kind::HarnessConnector(c) => c,
        _ => unreachable!(),
    }
}

/// What is wrong with each harness: `groups` has its connectors and `labels` the net labels that name
/// a signal of it, both by (sheet, item).
fn group_issues(project: &Project, groups: &HashMap<usize, Vec<(usize, usize)>>, labels: &HashMap<usize, Vec<(usize, usize, &str)>>, out: &mut Vec<Issue>) {
    let conn = |at| connector(project, at);
    let mut roots: Vec<_> = groups.keys().copied().collect();
    roots.sort();
    for r in roots {
        let members = &groups[&r];
        let first = members[0];
        let labels = labels.get(&r).map_or(&[][..], Vec::as_slice);
        for &(si, ii, signal) in labels {
            if !members.iter().any(|&m| conn(m).entries.iter().any(|e| same(&e.name, signal)))
                && let Kind::NetLabel(l) = &project.sheets[si].items[ii].kind
            {
                let message = format!("net label {} on {} names {signal}, which no {} harness connector on its harness has as an entry", l.text, project.sheets[si].name, conn(first).type_name);
                out.push(Issue { kind: IssueKind::UnmatchedEntry, sheet: si, id: project.sheets[si].items[ii].id, at: l.at, message });
            }
        }
        let at_of = |m: (usize, usize)| (project.sheets[m.0].items[m.1].id, conn(m).at);
        if members.len() < 2 && labels.is_empty() {
            let (id, at) = at_of(first);
            let c = conn(first);
            let touching = project.sheets[first.0].items.iter().any(|i| matches!(&i.kind, Kind::SignalHarness { points, .. } if points.windows(2).any(|w| on(exit_point(c), w[0], w[1]))));
            let msg = if touching { format!("harness connector {} on {} is not joined to another connector; draw the harness to one", c.type_name, project.sheets[first.0].name) } else { format!("harness connector {} on {} has no signal harness at {}; draw one from the {:?} edge", c.type_name, project.sheets[first.0].name, mm(exit_point(c)), c.side) };
            out.push(Issue { kind: IssueKind::Dangling, sheet: first.0, id, at, message: msg });
            continue;
        }
        let mut types: Vec<&str> = members.iter().map(|&m| conn(m).type_name.as_str()).collect();
        types.sort();
        types.dedup();
        if types.len() > 1 {
            let (id, at) = at_of(first);
            out.push(Issue { kind: IssueKind::TypeMismatch, sheet: first.0, id, at, message: format!("one signal harness joins connectors of different types ({}); give them one harness type", types.join(", ")) });
        }
        for &m in members {
            let c = conn(m);
            let (id, at) = at_of(m);
            let sheet_name = &project.sheets[m.0].name;
            let def = project.harness_types.iter().find(|t| t.name == c.type_name);
            for e in &c.entries {
                if let Some(d) = def
                    && !d.signals.iter().any(|s| same(s, &e.name))
                {
                    out.push(Issue { kind: IssueKind::TypeMismatch, sheet: m.0, id, at, message: format!("entry {} on the {} harness connector on {sheet_name} is not a signal of type {} ({}); rename it or add it to the type", e.name, c.type_name, d.name, d.signals.join(", ")) });
                }
                let others = members.iter().filter(|&&o| o != m).filter(|&&o| conn(o).entries.iter().any(|x| same(&x.name, &e.name))).count();
                if others == 0 && !labels.iter().any(|l| same(l.2, &e.name)) {
                    out.push(Issue { kind: IssueKind::UnmatchedEntry, sheet: m.0, id, at, message: format!("entry {} on the {} harness connector on {sheet_name} has no matching entry on the other side of the harness", e.name, c.type_name) });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist;
    use coppercraft_model::geom::{Placement, mil};
    use coppercraft_model::sch::{self, HarnessEntry, PortIo, SheetEntry, SheetSymbol};

    fn push(s: &mut sch::Sheet, kind: Kind) {
        s.items.push(sch::Item { id: Id(s.items.len() as u64 + 1), origin: None, style: Default::default(), kind }.into());
    }
    fn res(s: &mut sch::Sheet, d: &str, at: (f64, f64)) {
        let part = coppercraft_parts::Library::default().get("RES-0603").unwrap().clone();
        push(s, Kind::Component(sch::Component { designator: d.into(), part: 1, part_count: 1, placement: Placement { at: pt(mil(at.0), mil(at.1)), rotation: 0.0, mirror: false }, symbol: part.symbol, lib_ref: part.id, description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() }));
    }
    fn wire(s: &mut sch::Sheet, pts: &[(f64, f64)]) {
        push(s, Kind::Wire { points: pts.iter().map(|p| pt(mil(p.0), mil(p.1))).collect(), style: Default::default() });
    }
    fn harness(s: &mut sch::Sheet, pts: &[(f64, f64)], name: &str) {
        push(s, Kind::SignalHarness { points: pts.iter().map(|p| pt(mil(p.0), mil(p.1))).collect(), name: name.into() });
    }
    fn connector(s: &mut sch::Sheet, ty: &str, at: (f64, f64), side: Side, names: &[&str]) {
        let entries = names.iter().enumerate().map(|(i, n)| HarnessEntry { name: (*n).into(), offset: mil(200.0 * (i as f64 + 1.0)) }).collect();
        push(s, Kind::HarnessConnector(HarnessConnector { at: pt(mil(at.0), mil(at.1)), size: pt(mil(1000.0), mil(1000.0)), type_name: ty.into(), side, entries, exit: None }));
    }
    fn named(n: &str) -> sch::Sheet {
        sch::Sheet { name: n.into(), file: format!("{n}.SchDoc"), ..Default::default() }
    }

    /// Two connectors on one sheet, joined by one harness: R1 -> SCK ... SCK -> R2.
    fn one_sheet() -> Project {
        let mut s = named("Main");
        connector(&mut s, "SPI", (1000.0, 2000.0), Side::Right, &["SCK", "MOSI"]); // entries (1000,1800) (1000,1600); exit (2000,1500)
        connector(&mut s, "SPI", (3000.0, 2000.0), Side::Left, &["SCK", "MOSI"]); // exit (3000,1500); entries at x=4000
        harness(&mut s, &[(2000.0, 1500.0), (3000.0, 1500.0)], "");
        res(&mut s, "R1", (400.0, 1800.0)); // pins (200,1800) (600,1800)
        wire(&mut s, &[(600.0, 1800.0), (1000.0, 1800.0)]);
        res(&mut s, "R2", (4400.0, 1800.0)); // pins (4200,1800) (4600,1800)
        wire(&mut s, &[(4000.0, 1800.0), (4200.0, 1800.0)]);
        res(&mut s, "R3", (4400.0, 1600.0));
        wire(&mut s, &[(4000.0, 1600.0), (4200.0, 1600.0)]);
        let mut p = Project::new("t");
        p.harness_types.push(sch::HarnessType { name: "SPI".into(), signals: vec!["SCK".into(), "MOSI".into()] });
        p.sheets.push(s.into());
        p
    }

    #[test]
    fn a_harness_joins_same_named_entries() {
        let p = one_sheet();
        let n = netlist(&p);
        assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
        assert!(n.net_of("R1", "2").is_some());
        assert_ne!(n.net_of("R2", "1"), n.net_of("R3", "1"), "SCK and MOSI stay apart");
        assert!(analyse(&p, false).issues.is_empty(), "{:?}", analyse(&p, false).issues);
        // The same with one connector's entries in small letters, which is worth a word.
        let mut p = p;
        let last = p.sheets[0].items.iter_mut().rev().find_map(|i| if let Kind::HarnessConnector(c) = &mut i.kind { Some(c) } else { None }).unwrap();
        last.entries.iter_mut().for_each(|e| e.name = e.name.to_lowercase());
        let small = netlist(&p);
        assert_eq!(small.nets, n.nets);
        assert_eq!(small.warnings.iter().filter(|w| w.contains("is also spelled")).count(), 2, "{:?}", small.warnings);
        assert!(analyse(&p, false).issues.is_empty(), "{:?}", analyse(&p, false).issues);
    }

    #[test]
    fn spi_crosses_a_sheet_symbol_by_port_and_entry() {
        let mut top = named("Top");
        connector(&mut top, "SPI", (1000.0, 2000.0), Side::Right, &["SCK", "MOSI"]);
        res(&mut top, "R1", (400.0, 1800.0));
        wire(&mut top, &[(600.0, 1800.0), (1000.0, 1800.0)]);
        // The harness runs to the left edge of a sheet symbol, where the entry SPI0 sits.
        harness(&mut top, &[(2000.0, 1500.0), (3000.0, 1500.0)], "");
        push(&mut top, Kind::SheetSymbol(SheetSymbol { at: pt(mil(3000.0), mil(1700.0)), size: pt(mil(1000.0), mil(1000.0)), name: "Child".into(), file: "Child.SchDoc".into(), entries: vec![SheetEntry { name: "SPI0".into(), side: Side::Left, offset: mil(200.0), io: PortIo::Bidirectional, ..Default::default() }], ..Default::default() }));
        let mut child = named("Child");
        push(&mut child, Kind::Port(sch::Port { at: pt(mil(500.0), mil(1000.0)), name: "SPI0".into(), io: PortIo::Bidirectional, width: mil(100.0), height: mil(100.0), vertical: false, ..Default::default() }));
        harness(&mut child, &[(600.0, 1000.0), (1000.0, 1000.0)], "");
        connector(&mut child, "SPI", (1000.0, 1500.0), Side::Left, &["SCK", "MOSI"]); // exit (1000,1000); entries at x=2000
        res(&mut child, "R2", (2400.0, 1300.0));
        wire(&mut child, &[(2000.0, 1300.0), (2200.0, 1300.0)]);
        let mut p = Project::new("t");
        p.sheets = vec![top.into(), child.into()];
        let n = netlist(&p);
        assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
        assert!(n.net_of("R2", "1").is_some());
        let h = analyse(&p, true);
        assert!(h.issues.is_empty(), "{:?}", h.issues);
        // Without the port the harness stops at the sheet symbol and the signals are apart.
        p.sheets[1].items.retain(|i| !matches!(i.kind, Kind::Port(_)));
        let n = netlist(&p);
        assert!(n.net_of("R1", "2").is_none() || n.net_of("R1", "2") != n.net_of("R2", "1"));
    }

    /// As Altium draws it: the child's port touches the connector's exit, set off the middle,
    /// with no harness line between.
    #[test]
    fn a_port_on_an_offset_exit_needs_no_harness_line() {
        let mut top = named("Top");
        connector(&mut top, "SPI", (1000.0, 2000.0), Side::Right, &["SCK"]);
        res(&mut top, "R1", (400.0, 1800.0));
        wire(&mut top, &[(600.0, 1800.0), (1000.0, 1800.0)]);
        harness(&mut top, &[(2000.0, 1500.0), (3000.0, 1500.0)], "");
        push(&mut top, Kind::SheetSymbol(SheetSymbol { at: pt(mil(3000.0), mil(1700.0)), size: pt(mil(1000.0), mil(1000.0)), name: "Child".into(), file: "Child.SchDoc".into(), entries: vec![SheetEntry { name: "SPI0".into(), side: Side::Left, offset: mil(200.0), io: PortIo::Bidirectional, ..Default::default() }], ..Default::default() }));
        let mut child = named("Child");
        connector(&mut child, "SPI", (1000.0, 1500.0), Side::Left, &["SCK"]);
        if let Kind::HarnessConnector(c) = &mut child.items[0].kind {
            c.exit = Some(mil(300.0));
            assert_eq!(exit_point(c), pt(mil(1000.0), mil(1200.0)));
        }
        push(&mut child, Kind::Port(sch::Port { at: pt(mil(900.0), mil(1200.0)), name: "SPI0".into(), io: PortIo::Bidirectional, width: mil(100.0), height: mil(100.0), vertical: false, ..Default::default() }));
        res(&mut child, "R2", (2400.0, 1300.0));
        wire(&mut child, &[(2000.0, 1300.0), (2200.0, 1300.0)]);
        let mut p = Project::new("t");
        p.sheets = vec![top.into(), child.into()];
        let n = netlist(&p);
        assert!(n.net_of("R2", "1").is_some());
        assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
        assert!(analyse(&p, true).issues.is_empty(), "{:?}", analyse(&p, true).issues);
    }

    #[test]
    fn a_net_label_names_a_harness_across_sheets_in_flat_designs() {
        let mut a = named("A");
        connector(&mut a, "SPI", (1000.0, 2000.0), Side::Right, &["SCK"]);
        harness(&mut a, &[(2000.0, 1500.0), (2500.0, 1500.0)], "");
        push(&mut a, Kind::NetLabel(sch::Label { at: pt(mil(2500.0), mil(1500.0)), text: "SPI0".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
        res(&mut a, "R1", (400.0, 1800.0));
        wire(&mut a, &[(600.0, 1800.0), (1000.0, 1800.0)]);
        let mut b = named("B");
        connector(&mut b, "SPI", (3000.0, 2000.0), Side::Left, &["SCK"]);
        harness(&mut b, &[(2500.0, 1500.0), (3000.0, 1500.0)], "SPI0");
        res(&mut b, "R2", (4400.0, 1800.0));
        wire(&mut b, &[(4000.0, 1800.0), (4200.0, 1800.0)]);
        let mut p = Project::new("t");
        p.sheets = vec![a.into(), b.into()];
        let n = netlist(&p);
        assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
    }

    #[test]
    fn erc_finds_unmatched_entries_mismatched_types_and_loose_ends() {
        let mut p = one_sheet();
        // A third signal only on the first connector.
        if let Kind::HarnessConnector(c) = &mut p.sheets[0].items[0].kind {
            c.entries.push(HarnessEntry { name: "CS".into(), offset: mil(600.0) });
        }
        let h = analyse(&p, false);
        assert!(h.issues.iter().any(|i| i.kind == IssueKind::UnmatchedEntry && i.message.contains("CS")), "{:?}", h.issues);
        assert!(h.issues.iter().any(|i| i.kind == IssueKind::TypeMismatch && i.message.contains("not a signal of type SPI")), "{:?}", h.issues);
        if let Kind::HarnessConnector(c) = &mut p.sheets[0].items[1].kind {
            c.type_name = "I2C".into();
        }
        assert!(analyse(&p, false).issues.iter().any(|i| i.kind == IssueKind::TypeMismatch && i.message.contains("different types")));
        // A harness end in mid air.
        push(&mut p.sheets[0], Kind::SignalHarness { points: vec![pt(mil(2500.0), mil(1500.0)), pt(mil(2500.0), mil(1000.0))], name: String::new() });
        let h = analyse(&p, false);
        assert!(h.issues.iter().any(|i| i.kind == IssueKind::Dangling && i.message.contains("loose end")), "{:?}", h.issues);
        // The first harness's own ends are fine: no loose-end report for it.
        assert_eq!(h.issues.iter().filter(|i| i.message.contains("loose end")).count(), 1);
    }

    fn label(s: &mut sch::Sheet, at: (f64, f64), text: &str) {
        push(s, Kind::NetLabel(sch::Label { at: pt(mil(at.0), mil(at.1)), text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
    }

    /// A harness called SPI0 with one connector, and R2 and R3 on wires labelled as its signals.
    #[test]
    fn a_label_with_the_harness_name_is_that_signal_of_it() {
        let build = |sck: &str| {
            let mut s = named("Main");
            connector(&mut s, "SPI", (1000.0, 2000.0), Side::Right, &["SCK", "MOSI"]);
            harness(&mut s, &[(2000.0, 1500.0), (2500.0, 1500.0)], "");
            label(&mut s, (2500.0, 1500.0), "SPI0");
            for (r, y) in [("R1", 1800.0), ("R4", 1600.0)] {
                res(&mut s, r, (400.0, y));
                wire(&mut s, &[(600.0, y), (1000.0, y)]);
            }
            for (r, y, text) in [("R2", 3000.0, sck), ("R3", 3500.0, "SPI0.MOSI")] {
                res(&mut s, r, (4400.0, y));
                wire(&mut s, &[(3800.0, y), (4200.0, y)]);
                label(&mut s, (3800.0, y), text);
            }
            let mut p = Project::new("t");
            p.sheets.push(s.into());
            p
        };
        for sck in ["SPI0.SCK", "spi0.sck"] {
            let p = build(sck);
            let n = netlist(&p);
            assert!(n.net_of("R1", "2").is_some());
            assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
            assert_eq!(n.net_of("R4", "2"), n.net_of("R3", "1"), "{n:#?}");
            assert_ne!(n.net_of("R2", "1"), n.net_of("R3", "1"), "SCK and MOSI stay apart");
            assert!(!analyse(&p, false).issues.iter().any(|i| i.kind == IssueKind::UnmatchedEntry || i.message.contains("not joined to another")), "{:?}", analyse(&p, false).issues);
        }
        // Another harness's name, or no harness of the name, joins nothing.
        for other in ["SPI1.SCK", "SCK", "SPI0SCK"] {
            let n = netlist(&build(other));
            assert_ne!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{other}: {n:#?}");
        }
        // A signal the harness has not got is worth a word.
        let h = analyse(&build("SPI0.CLK"), false);
        assert!(h.issues.iter().any(|i| i.kind == IssueKind::UnmatchedEntry && i.message.contains("SPI0.CLK")), "{:?}", h.issues);
    }

    #[test]
    fn two_signals_of_a_harness_on_one_net_are_told() {
        let mut p = one_sheet();
        let s = &mut *p.sheets[0];
        label(s, (2500.0, 1500.0), "SPI0");
        for (r, y) in [("R5", 3000.0), ("R6", 3400.0)] {
            res(s, r, (4400.0, y));
            wire(s, &[(3800.0, y), (4200.0, y)]);
            label(s, (3800.0, y), "SPI0.SCK");
        }
        let n = netlist(&p);
        assert_eq!(n.net_of("R5", "1"), n.net_of("R2", "1"));
        assert_eq!(n.warnings, Vec::<String>::new());
        label(&mut p.sheets[0], (4100.0, 3000.0), "SPI0.MOSI");
        let n = netlist(&p);
        assert_eq!(n.net_of("R3", "1"), n.net_of("R2", "1"), "the wire does join them");
        assert!(n.warnings.iter().any(|w| w.contains("SPI0.SCK") && w.contains("SPI0.MOSI")), "{:?}", n.warnings);
    }

    /// As AFC v4 draws its RTM harness: the connector is on one sheet, and two sheets away there
    /// are only labels.
    #[test]
    fn labels_reach_their_harness_through_ports_and_entries() {
        let port = |s: &mut sch::Sheet, at: (f64, f64), name: &str| push(s, Kind::Port(sch::Port { at: pt(mil(at.0), mil(at.1)), name: name.into(), io: PortIo::Bidirectional, width: mil(100.0), height: mil(100.0), vertical: false, ..Default::default() }));
        let symbol = |s: &mut sch::Sheet, x: f64, name: &str, side: Side| push(s, Kind::SheetSymbol(SheetSymbol { at: pt(mil(x), mil(1700.0)), size: pt(mil(1000.0), mil(1000.0)), name: name.into(), file: format!("{name}.SchDoc"), entries: vec![SheetEntry { name: "RTM".into(), side, offset: mil(200.0), io: PortIo::Bidirectional, ..Default::default() }], ..Default::default() }));
        let mut top = named("Top");
        symbol(&mut top, 1000.0, "Con", Side::Right);
        symbol(&mut top, 3000.0, "Mid", Side::Left);
        harness(&mut top, &[(2000.0, 1500.0), (3000.0, 1500.0)], "");
        let mut con = named("Con");
        connector(&mut con, "RTM", (1000.0, 2000.0), Side::Right, &["TX", "RX"]);
        harness(&mut con, &[(2000.0, 1500.0), (2500.0, 1500.0)], "");
        port(&mut con, (2500.0, 1500.0), "RTM");
        res(&mut con, "R1", (400.0, 1800.0));
        wire(&mut con, &[(600.0, 1800.0), (1000.0, 1800.0)]);
        label(&mut con, (800.0, 1800.0), "TX");
        let mut mid = named("Mid");
        port(&mut mid, (500.0, 1500.0), "RTM");
        harness(&mut mid, &[(600.0, 1500.0), (3000.0, 1500.0)], "");
        symbol(&mut mid, 3000.0, "Low", Side::Left);
        let mut low = named("Low");
        port(&mut low, (500.0, 1000.0), "RTM");
        harness(&mut low, &[(600.0, 1000.0), (1000.0, 1000.0)], "");
        for (r, y, text) in [("R2", 3000.0, "RTM.TX"), ("R3", 3500.0, "RTM.RX")] {
            res(&mut low, r, (4400.0, y));
            wire(&mut low, &[(3800.0, y), (4200.0, y)]);
            label(&mut low, (3800.0, y), text);
        }
        let mut p = Project::new("t");
        p.sheets = vec![top.into(), con.into(), mid.into(), low.into()];
        let n = netlist(&p);
        assert!(n.net_of("R1", "2").is_some());
        assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
        assert_ne!(n.net_of("R2", "1"), n.net_of("R3", "1"));
        // RTM.TX says which signal it is: it is no second name for the net TX.
        assert_eq!(n.net_of("R1", "2"), Some("TX"));
        assert!(!n.warnings.iter().any(|w| w.contains("RTM.TX")), "{:?}", n.warnings);
        assert!(!analyse(&p, true).issues.iter().any(|i| i.message.contains("not joined to another")), "{:?}", analyse(&p, true).issues);
        // Without the port on the way the labels are on their own again.
        p.sheets[2].items.retain(|i| !matches!(i.kind, Kind::Port(_)));
        let n = netlist(&p);
        assert_ne!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
    }

    #[test]
    fn a_connector_without_a_harness_is_dangling() {
        let mut p = one_sheet();
        p.sheets[0].items.retain(|i| !matches!(i.kind, Kind::SignalHarness { .. }));
        let h = analyse(&p, false);
        assert_eq!(h.issues.iter().filter(|i| i.kind == IssueKind::Dangling).count(), 2, "{:?}", h.issues);
    }

    /// A resistor whose pin 2 is on a short wire with net label `net`.
    fn labelled(s: &mut sch::Sheet, d: &str, at: (f64, f64), net: &str) {
        res(s, d, at);
        wire(s, &[(at.0 + 200.0, at.1), (at.0 + 500.0, at.1)]);
        label(s, (at.0 + 400.0, at.1), net);
    }

    fn bus(s: &mut sch::Sheet, pts: &[(f64, f64)]) {
        push(s, Kind::Bus { points: pts.iter().map(|p| pt(mil(p.0), mil(p.1))).collect(), style: Default::default() });
    }

    /// A harness from Top to Child whose entry D[0..1] is a bus on both, labelled `top` and `child`.
    /// R1 and R2 are on bits 0 and 1 of the top's bus, R3 and R4 on those of the child's.
    fn bus_in_a_harness(top: &str, child: &str) -> Project {
        let bits = |bus: &str| crate::expand(bus);
        let mut a = named("Top");
        connector(&mut a, "LCD", (1000.0, 2000.0), Side::Right, &["D[0..1]", "CS"]); // entry (1000,1800); exit (2000,1500)
        bus(&mut a, &[(600.0, 1800.0), (1000.0, 1800.0)]);
        label(&mut a, (700.0, 1800.0), top);
        harness(&mut a, &[(2000.0, 1500.0), (3000.0, 1500.0)], "");
        push(&mut a, Kind::SheetSymbol(SheetSymbol { at: pt(mil(3000.0), mil(1700.0)), size: pt(mil(1000.0), mil(1000.0)), name: "Child".into(), file: "Child.SchDoc".into(), entries: vec![SheetEntry { name: "LCD".into(), side: Side::Left, offset: mil(200.0), io: PortIo::Bidirectional, ..Default::default() }], ..Default::default() }));
        let mut b = named("Child");
        push(&mut b, Kind::Port(sch::Port { at: pt(mil(500.0), mil(1000.0)), name: "LCD".into(), io: PortIo::Bidirectional, width: mil(100.0), height: mil(100.0), vertical: false, ..Default::default() }));
        harness(&mut b, &[(600.0, 1000.0), (1000.0, 1000.0)], "");
        connector(&mut b, "LCD", (1000.0, 1500.0), Side::Left, &["D[0..1]", "CS"]); // entry (2000,1300)
        bus(&mut b, &[(2000.0, 1300.0), (2400.0, 1300.0)]);
        label(&mut b, (2200.0, 1300.0), child);
        for (sheet, bus, parts) in [(&mut a, top, ["R1", "R2"]), (&mut b, child, ["R3", "R4"])] {
            for (k, (d, net)) in parts.into_iter().zip(bits(bus)).enumerate() {
                labelled(sheet, d, (5000.0, 5000.0 + 500.0 * k as f64), &net);
            }
        }
        let mut p = Project::new("t");
        p.sheets = vec![a.into(), b.into()];
        p
    }

    #[test]
    fn a_bus_on_a_harness_entry_joins_its_nets_across_sheets() {
        // The labels say the bits, whatever the bus is called on each sheet.
        for (top, child) in [("D[0..1]", "D[0..1]"), ("D[0..1]", "DATA[0..1]")] {
            let n = netlist(&bus_in_a_harness(top, child));
            for (a, b) in [("R1", "R3"), ("R2", "R4")] {
                assert!(n.net_of(a, "2").is_some());
                assert_eq!(n.net_of(a, "2"), n.net_of(b, "2"), "{top} {child} {n:#?}");
            }
            assert_ne!(n.net_of("R1", "2"), n.net_of("R2", "2"));
            assert!(n.warnings.iter().all(|w| !w.contains("harness")), "{:?}", n.warnings);
        }
    }

    #[test]
    fn buses_of_a_harness_entry_that_do_not_match_are_named_and_not_guessed() {
        for child in ["D[1..0]", "D[2..3]", "D[0..3]"] {
            let n = netlist(&bus_in_a_harness("D[0..1]", child));
            assert_ne!(n.net_of("R1", "2"), n.net_of("R3", "2"), "{child}");
            assert!(n.warnings.iter().any(|w| w.contains("D[0..1]") && w.contains(child) && w.contains("Child")), "{child}: {:?}", n.warnings);
        }
        // One end drawn as a wire: nothing says which bit it is.
        let mut p = bus_in_a_harness("D[0..1]", "D[0..1]");
        for i in &mut p.sheets[1].items {
            if let Kind::Bus { points, style } = i.kind.clone() {
                i.kind = Kind::Wire { points, style };
            }
        }
        let n = netlist(&p);
        assert!(n.warnings.iter().any(|w| w.contains("D[0..1]") && w.contains("not on a bus") && w.contains("Child")), "{:?}", n.warnings);
        // Not wired at all there: that sheet does not use it.
        p.sheets[1].items.retain(|i| !matches!(&i.kind, Kind::Wire { points, .. } if points[0].y == mil(1300.0)) && !matches!(&i.kind, Kind::NetLabel(l) if l.at.y == mil(1300.0)));
        assert!(netlist(&p).warnings.iter().all(|w| !w.contains("not on a bus")));
    }

    #[test]
    fn a_harness_named_only_by_a_port_leaves_the_nets_as_they_are() {
        let mut p = one_sheet();
        {
            let s = &mut *p.sheets[0];
            push(s, Kind::Port(sch::Port { at: pt(mil(2500.0), mil(1500.0)), name: "SPI0".into(), io: PortIo::Bidirectional, width: mil(100.0), height: mil(100.0), vertical: false, ..Default::default() }));
            label(s, (800.0, 1800.0), "SCK");
        }
        p.sheets[0].imported = 1;
        let n = netlist(&p);
        assert_eq!((n.net_of("R1", "2"), n.net_of("R2", "1")), (Some("SCK"), Some("SCK")), "{:#?}", n.nets);
        assert!(!n.net_of("R3", "1").is_some_and(|net| net.starts_with("SPI0.")), "{:#?}", n.nets);
    }

    /// A net label on the harness names it, and so its signals.
    #[test]
    fn altium_harness_nets_take_the_harness_and_entry_names() {
        let make = |imported: bool| {
            let mut p = one_sheet();
            {
                let s = &mut *p.sheets[0];
                label(s, (2500.0, 1500.0), "SPI0");
                label(s, (800.0, 1800.0), "SCK");
            }
            if imported {
                p.sheets[0].imported = 1;
            }
            p
        };
        let n = netlist(&make(true));
        assert_eq!(n.net_of("R1", "2"), Some("SPI0.SCK"), "{:#?}", n.nets);
        assert_eq!(n.net_of("R2", "1"), Some("SPI0.SCK"));
        assert_eq!(n.net_of("R3", "1"), Some("SPI0.MOSI"));
        // A design made here keeps its own net label.
        let n = netlist(&make(false));
        assert_eq!((n.net_of("R1", "2"), n.net_of("R2", "1")), (Some("SCK"), Some("SCK")));
        assert!(!n.net_of("R3", "1").is_some_and(|net| net.starts_with("SPI0.")), "{:#?}", n.nets);
    }
}
