//! What the net compilers share: what touches on one sheet, and the last checks of a netlist.

use crate::{Net, NetIssue, PinRef, channels};
use coppercraft_model::contact::{Contacts, Part};
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{Kind, Sheet};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The wires of a sheet and what is on them.
pub(crate) struct Joints {
    pub contacts: Contacts<usize>,
    /// Whether a point meets something that names a net: not only net labels and directives.
    pub names_net: HashMap<Point, bool>,
    /// Corners on the side of a wire, which do not join: where, the corner's wire and the other.
    pub corner_on_side: Vec<(Point, usize, usize)>,
    pub wires: HashSet<usize>,
}

/// The first and last point of each line.
pub(crate) fn ends(lines: &[(usize, &[Point])]) -> Vec<(usize, Point)> {
    lines.iter().flat_map(|(n, l)| [l.first(), l.last()].into_iter().flatten().map(|p| (*n, *p))).collect()
}

/// Call `join` for every two nodes that touch: wire ends, pins, labels and ports onto what they
/// touch, corners onto corners, and junctions on crossings. Points are `(node, where, only a note)`.
pub(crate) fn on_sheet(sheet: &Sheet, wires: &[(usize, &[Point])], points: &[(usize, Point, bool)], junctions: &[Point], mut join: impl FnMut(usize, usize, Point)) -> Joints {
    let contacts = Contacts::new(sheet, wires.iter().copied(), points);
    for (n, e) in ends(wires) {
        contacts.touching(n, e, true).into_iter().for_each(|(m, at)| join(n, m, at));
    }
    // What is not a net label or a directive, or meets something that is not: it names a net.
    let mut names_net: HashMap<Point, bool> = HashMap::new();
    for &(_, p, note) in points {
        *names_net.entry(p).or_default() |= !note;
    }
    let mut named = vec![];
    let is_wire: HashSet<usize> = wires.iter().map(|w| w.0).collect();
    for &(n, p, note) in points {
        for (m, at) in contacts.touching(n, p, false) {
            join(n, m, at);
            if is_wire.contains(&m) || names_net[&at] {
                named.push(p);
            } else if !note {
                named.push(at);
            }
        }
    }
    names_net.extend(named.into_iter().map(|p| (p, true)));
    for &j in junctions {
        let hit: Vec<usize> = contacts.wires.through(j).collect();
        hit.windows(2).for_each(|w| join(w[0], w[1], j));
    }
    let mut corner_on_side = vec![];
    for (n, at, m, part) in contacts.wires.corners() {
        if part == Part::Side { corner_on_side.push((at, n, m)) } else { join(n, m, at) }
    }
    Joints { contacts, names_net, corner_on_side, wires: is_wire }
}

/// One pin number is one piece of metal: a pin shared by every unit of a part can only be on one
/// net. Parts not numbered yet (`U?`) are different parts.
pub(crate) fn split_pins(nets: &[Net], warnings: &mut Vec<String>, about: &mut HashMap<String, (NetIssue, String)>) {
    let mut on: BTreeMap<&PinRef, BTreeSet<&str>> = BTreeMap::new();
    for net in nets {
        for pin in &net.pins {
            on.entry(pin).or_default().insert(&net.name);
        }
    }
    for (pin, nets) in on.into_iter().filter(|(p, n)| n.len() > 1 && !p.designator.ends_with('?')) {
        let first = nets.first().unwrap_or(&"").to_string();
        let (d, p) = (&pin.designator, &pin.pin);
        warnings.push(format!("pin {d}.{p} is on {} nets, {}, but it is one pin and the board gives it only one of them; wire it the same on every unit of {d} (if two different parts are both called {d}, rename one)", nets.len(), nets.into_iter().collect::<Vec<_>>().join(" and ")));
        about.insert(warnings[warnings.len() - 1].clone(), (NetIssue::SplitPin, first));
    }
}

/// The first channel's name of each repeated drawn part. A drawn sheet's own index holds its first
/// channel.
pub(crate) fn first_channels(design: &channels::Design) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, _) in design.instances.iter().enumerate().filter(|(k, i)| *k == i.sheet && !i.suffix.is_empty()) {
        for item in &design.project.sheets[k].items {
            if let Kind::Component(c) = &item.kind && let Some(d) = design.drawn.get(&c.designator) {
                out.insert(d.clone(), c.designator.clone());
            }
        }
    }
    out
}
