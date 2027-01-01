//! Nets of an imported Altium design that have a power port and a port (or the sheet entry made
//! from it) on one sheet while another sheet has that power port: Altium may keep such a net to
//! that sheet while CopperCraft joins every power port of its name.

use crate::build::{Strength, Uf};
use crate::spelling::fold;
use crate::{NetScope, net_scope};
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
