//! Nets of an imported Altium design that have a power port and a port (or the sheet entry made
//! from it) on one sheet while another sheet has that power port: Altium may keep such a net to
//! that sheet while CopperCraft joins every power port of its name. The board tells whether
//! Altium did keep it apart.

use crate::build::{Strength, Uf};
use crate::spelling::fold;
use crate::{Net, NetScope, channels, net_scope};
use coppercraft_model::sch::Kind;
use coppercraft_model::{Id, Project};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What the compiler knows of each sheet's ports, power ports, entries and names.
pub(super) struct Scope<'a> {
    pub from_altium: bool,
    pub project: &'a Project,
    pub names: &'a [(usize, Strength, String, usize)],
    pub items: &'a [(usize, Id, usize)],
    pub port_nodes: &'a [(usize, Id, usize)],
    pub entries: &'a [(usize, usize, String, usize, bool)],
    pub entry_ports: &'a [(usize, String, usize, bool)],
    pub root_name: &'a HashMap<usize, String>,
}

/// Whether a project can have nets that [`find`] looks for.
pub(super) fn might(project: &Project) -> bool {
    project.sheets_from_altium()
        && !matches!(net_scope(project), NetScope::StrictHierarchical | NetScope::KiCad)
        && project.sheets.iter().any(|s| {
            s.items.iter().any(|i| matches!(i.kind, Kind::PowerPort(_)))
                && s.items.iter().any(|i| matches!(&i.kind, Kind::Port(_)) || matches!(&i.kind, Kind::SheetSymbol(ss) if !ss.entries.is_empty()))
        })
}

/// Each net with both a power port and a port (or a sheet entry made from one) on one sheet, by
/// net name, with the sheets. Empty for a design not imported from Altium, one whose power ports
/// stay on their own sheets, or a net whose power port is on no other sheet.
pub(super) fn find(uf: &mut Uf, s: &Scope) -> Vec<(String, Vec<String>)> {
    if !s.from_altium || matches!(net_scope(s.project), NetScope::StrictHierarchical | NetScope::KiCad) {
        return vec![];
    }
    let mut power_items: HashSet<(usize, Id)> = HashSet::new();
    for (si, sh) in s.project.sheets.iter().enumerate() {
        for i in &sh.items {
            if matches!(i.kind, Kind::PowerPort(_)) {
                power_items.insert((si, i.id));
            }
        }
    }
    let mut power: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    let mut port: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for &(si, id, n) in s.items {
        if power_items.contains(&(si, id)) {
            power.entry(uf.find(n)).or_default().insert(si);
        }
    }
    for &(si, _, n) in s.port_nodes {
        port.entry(uf.find(n)).or_default().insert(si);
    }
    let child_ports: HashSet<(usize, String)> = s.entry_ports.iter().map(|(si, name, ..)| (*si, fold(name))).collect();
    for (si, child, name, n, _) in s.entries {
        if child_ports.contains(&(*child, fold(name))) {
            port.entry(uf.find(*n)).or_default().insert(*si);
        }
    }
    let mut fallback: HashMap<usize, (Strength, &str)> = HashMap::new();
    for (n, strength, name, _) in s.names {
        let root = uf.find(*n);
        let keep = fallback.get(&root).is_some_and(|&(old, old_name)| old > *strength || (old == *strength && old_name <= name.as_str()));
        if !keep {
            fallback.insert(root, (*strength, name.as_str()));
        }
    }
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut roots: Vec<usize> = power.keys().copied().collect();
    roots.sort_unstable();
    for root in roots {
        let Some(with_port) = port.get(&root) else { continue };
        let powers = &power[&root];
        if powers.len() < 2 {
            continue;
        }
        let both: Vec<usize> = powers.intersection(with_port).copied().collect();
        if both.is_empty() {
            continue;
        }
        let name = match s.root_name.get(&root) {
            Some(name) => name.clone(),
            None => match fallback.get(&root) {
                Some(&(_, name)) => name.to_string(),
                None => continue,
            },
        };
        found.entry(name).or_default().extend(both.into_iter().map(|si| s.project.sheets[si].name.clone()));
    }
    found.into_iter().map(|(name, sheets)| (name, sheets.into_iter().collect())).collect()
}

/// What the board says of each net [`find`] found: those whose pads on one board are on two or
/// more board nets, with their sheets and the board nets; those no board pad can tell about,
/// with their sheets; and whether there was a board.
pub(super) fn resolve(found: Vec<(String, Vec<String>)>, nets: &[Net], design: &channels::Design) -> (Vec<(String, Vec<String>, Vec<String>)>, Vec<(String, Vec<String>)>, bool) {
    let boards = &design.project.boards;
    if found.is_empty() {
        return (vec![], vec![], !boards.is_empty());
    }
    let shared = crate::board_names::shared_pads(design, nets, boards);
    let (mut apart, mut unknown) = (vec![], vec![]);
    for (name, sheets) in found {
        let Some(k) = nets.iter().position(|n| n.name == name) else {
            unknown.push((name, sheets));
            continue;
        };
        let mut theirs = BTreeSet::new();
        let (mut any, mut split) = (false, false);
        for (b, map) in boards.iter().zip(&shared) {
            let mut here = BTreeSet::new();
            for &(ours, board_net) in map.keys() {
                if ours == k && let Some(n) = b.nets.get(board_net) {
                    here.insert(n.name.clone());
                }
            }
            any |= !here.is_empty();
            if here.len() > 1 {
                split = true;
                theirs.extend(here);
            }
        }
        if !any {
            unknown.push((name, sheets));
        } else if split {
            apart.push((name, sheets, theirs.into_iter().collect()));
        }
    }
    (apart, unknown, !boards.is_empty())
}
