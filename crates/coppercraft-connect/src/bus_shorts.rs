//! Nets of one bus that end on one net because of how buses join, whichever joins did it: the joins
//! of buses are kept a second time, apart from wires, net ties and names, which may join on purpose.

use crate::bus_ends::{End, Note, SHORTED};
use crate::{Strength, Uf, expand, group};
use coppercraft_model::geom::Point;
use std::collections::{HashMap, HashSet};

type Key = (Strength, String);

/// A member of the bus on a port or sheet entry, by its node and the place in its range.
pub(crate) fn member(node: usize, i: usize) -> Key {
    (Strength::Entry, format!("{node}/{i}"))
}

/// A port or sheet entry on a bus.
struct On {
    sheet: usize,
    node: usize,
    at: Point,
    nets: Vec<String>,
    says: String,
}

pub(crate) struct BusNets {
    uf: Uf,
    of: HashMap<Key, usize>,
    ends: Vec<On>,
    /// Members on nets that are said to be shorted.
    said: Vec<usize>,
}

impl BusNets {
    pub fn new() -> Self {
        BusNets { uf: Uf(vec![]), of: HashMap::new(), ends: vec![], said: vec![] }
    }

    /// Join two nets of buses, in the netlist and here.
    pub fn join(&mut self, uf: &mut Uf, global: &mut HashMap<Key, usize>, a: Key, b: Key) {
        let own = [&a, &b].map(|k| group(&mut self.uf, &mut self.of, k.clone()));
        self.uf.join(own[0], own[1]);
        let (a, b) = (group(uf, global, a), group(uf, global, b));
        uf.join(a, b);
    }

    /// The ends on `sheet`, once their joins are made. Gives the shorts that `notes` does not say.
    pub fn sheet(&mut self, sheet: usize, mut ends: Vec<End>, notes: &[Note]) -> Vec<Note> {
        for note in notes.iter().filter(|n| !n.shorted.is_empty()) {
            self.said.extend(note.shorted.iter().filter_map(|&(node, i)| self.of.get(&member(node, i)).copied()));
        }
        ends.sort_by_key(|e| (e.at.x, e.at.y));
        let first = self.ends.len();
        self.ends.extend(ends.into_iter().map(|e| On { sheet, node: e.node, at: e.at, nets: expand(e.name), says: e.says }));
        self.shorts(first).into_iter().map(|n| n.1).collect()
    }

    /// The shorts not said yet at the ends from the place `first`, each net once, with the sheet.
    pub fn shorts(&mut self, first: usize) -> Vec<(usize, Note)> {
        let mut said: HashSet<usize> = self.said.iter().map(|n| self.uf.find(*n)).collect();
        let mut notes = vec![];
        for end in &self.ends[first..] {
            let (mut on, mut short) = (HashMap::new(), vec![]);
            for i in 0..end.nets.len() {
                let Some(&n) = self.of.get(&member(end.node, i)) else { continue };
                let net = self.uf.find(n);
                match on.get(&net) {
                    Some(&first) if !said.contains(&net) => short.push((first, i, n, net)),
                    Some(_) => {}
                    None => { on.insert(net, i); }
                }
            }
            if let Some(&(a, b, ..)) = short.iter().min() {
                notes.push((end.sheet, Note { at: end.at, node: end.node, message: format!("{} has several of its nets on one net, because of how the buses are joined, so {} and {} {SHORTED}", end.says, end.nets[a], end.nets[b]), shorted: vec![(end.node, a), (end.node, b)] }));
            }
            said.extend(short.iter().map(|s| s.3));
            self.said.extend(short.iter().map(|s| s.2));
        }
        notes
    }
}
