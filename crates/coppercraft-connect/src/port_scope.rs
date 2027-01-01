//! Nets of an imported Altium design that have a power port and a port (or the sheet entry made
//! from it) on one sheet: Altium may keep such a net to that sheet while CopperCraft joins every
//! power port of its name.

use crate::build::{Strength, Uf};
use crate::spelling::same;
use coppercraft_model::sch::Kind;
use coppercraft_model::{Id, Project};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What the compiler knows of each sheet's ports, power ports, entries and names.
pub(super) struct Scope<'a> {
    pub project: &'a Project,
    pub names: &'a [(usize, Strength, String, usize)],
    pub items: &'a [(usize, Id, usize)],
    pub port_nodes: &'a [(usize, Id, usize)],
    pub entries: &'a [(usize, usize, String, usize, bool)],
    pub entry_ports: &'a [(usize, String, usize, bool)],
    pub root_name: &'a HashMap<usize, String>,
}

/// Each net with both a power port and a port (or a sheet entry made from one) on one sheet, by
/// net name, with the sheets. Empty for a design not imported from Altium.
pub(super) fn find(uf: &mut Uf, s: &Scope) -> Vec<(String, Vec<String>)> {
    if !s.project.sheets_from_altium() {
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
    let mut power: HashMap<usize, BTreeSet<String>> = HashMap::new();
    let mut port: HashMap<usize, BTreeSet<String>> = HashMap::new();
    for &(si, id, n) in s.items {
        if power_items.contains(&(si, id)) {
            power.entry(uf.find(n)).or_default().insert(s.project.sheets[si].name.clone());
        }
    }
    for &(si, _, n) in s.port_nodes {
        port.entry(uf.find(n)).or_default().insert(s.project.sheets[si].name.clone());
    }
    for (si, child, name, n, _) in s.entries {
        if s.entry_ports.iter().any(|(psi, pname, ..)| psi == child && same(pname, name)) {
            port.entry(uf.find(*n)).or_default().insert(s.project.sheets[*si].name.clone());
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
        let both: Vec<String> = power[&root].intersection(with_port).cloned().collect();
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
        found.entry(name).or_default().extend(both);
    }
    found.into_iter().map(|(name, sheets)| (name, sheets.into_iter().collect())).collect()
}
