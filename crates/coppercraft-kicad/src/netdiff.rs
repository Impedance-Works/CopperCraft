//! Where KiCad reads other nets than ours from the schematic we write: nets it leaves apart
//! (signal harnesses, hidden pins) and nets it joins because their names are the same.

use coppercraft_connect::channels::{Design, expand};
use coppercraft_connect::{NetScope, Netlist, PinRef, effective_scope, netlist_of};
use crate::harness::pin_nets;
use crate::labels::escaped;
use coppercraft_model::Project;
use coppercraft_model::pcb::{self, Board, Net, NetId};
use coppercraft_model::sch::{Kind, PinType, PortIo, Sheet};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The netlist with every sheet changed by `edit`, which must leave the items where they are.
fn edited(d: &Design, edit: impl Fn(bool, &mut Sheet)) -> Netlist {
    let mut p = d.project.clone().into_owned();
    for s in p.sheets.iter_mut() {
        let imported = s.is_imported();
        edit(imported, s);
    }
    netlist_of(&Design { project: Cow::Owned(p), instances: d.instances.clone(), issues: vec![], repeats: d.repeats.clone(), drawn: d.drawn.clone() })
}

fn pin_name(p: &PinRef) -> String {
    format!("{}.{}", p.designator, p.pin)
}

/// One warning per kind of difference, naming the nets, pins and sheets.
pub fn warnings(project: &Project, names: &HashMap<String, String>, apart: &[String]) -> Vec<String> {
    let kicad = |n: &str| names.get(n).cloned().unwrap_or_else(|| n.to_string());
    // A hidden pin that connects to a net other than its own name (Altium's Connect To).
    let elsewhere = |p: &coppercraft_model::sch::Pin, imported: bool| p.power_net_on(imported).is_some_and(|n| n != p.name);
    let by_name = |p: &coppercraft_model::sch::Pin, imported: bool| p.power_net_on(imported).is_some() && p.electrical != PinType::Power && !elsewhere(p, imported);
    let design = expand(project);
    let ours = netlist_of(&design);
    let mut out = vec![];
    let mut say = |who: Vec<String>, what: &str| {
        if !who.is_empty() {
            out.push(format!("{}: {what}", who.join(", ")));
        }
    };

    say(apart.to_vec(), "joined only by a signal harness, which KiCad does not have, and no label could join them; put the same global label on each end in KiCad");

    let (powers, joined) = same_names(&design, &ours, &kicad);
    say(powers, "power names (hidden power pins) kept to their own sheets by Strict Hierarchical scope, but KiCad joins them; rename them or join them here");
    say(joined, "the name of more than one net (a net label, port or power port on each), which KiCad joins into one; rename one of them");

    let mut away: BTreeSet<String> = BTreeSet::new();
    for sheet in &project.sheets {
        let imported = sheet.is_imported();
        for i in &sheet.items {
            let Kind::Component(c) = &i.kind else { continue };
            for p in c.symbol.pins.iter().filter(|p| elsewhere(p, imported) && (p.part == 0 || p.part == c.part)) {
                away.insert(format!("{}.{} ({})", c.designator, p.number, p.power_net_on(imported).unwrap_or_default()));
            }
        }
    }
    say(away.into_iter().collect(), "hidden pins connected to a net that is not their own name, which KiCad cannot do; show and wire them in KiCad");

    let has_by_name = project.sheets.iter().any(|s| {
        let imported = s.is_imported();
        s.items.iter().any(|i| matches!(&i.kind, Kind::Component(c) if c.symbol.pins.iter().any(|p| by_name(p, imported))))
    });
    if has_by_name {
        let shown = edited(&design, |imported, s| {
            for i in &mut s.items {
                if let Kind::Component(c) = &mut i.kind {
                    c.symbol.pins.iter_mut().filter(|p| by_name(p, imported)).for_each(|p| p.hidden = false);
                }
            }
        });
        let left = pin_nets(&shown);
        // Nets that still have a power port of the name, which a wired pin may be on anyway.
        let named: BTreeSet<(&str, &str)> = (design.project.sheets.iter().enumerate())
            .flat_map(|(si, s)| s.items.iter().map(move |i| (si, i)))
            .filter_map(|(si, i)| if let Kind::PowerPort(p) = &i.kind { Some((p.net.as_str(), shown.items.get(&(si, i.id))?.as_str())) } else { None })
            .collect();
        let sizes: HashMap<&PinRef, (&str, usize)> = ours.nets.iter().flat_map(|n| n.pins.iter().map(|p| (p, (n.name.as_str(), n.pins.len())))).collect();
        let kept: HashMap<&str, usize> = shown.nets.iter().map(|n| (n.name.as_str(), n.pins.len())).collect();
        let mut lost: BTreeSet<String> = BTreeSet::new();
        for sheet in &design.project.sheets {
            let imported = sheet.is_imported();
            for i in &sheet.items {
                let Kind::Component(c) = &i.kind else { continue };
                for p in c.symbol.pins.iter().filter(|p| by_name(p, imported) && (p.part == 0 || p.part == c.part)) {
                    let r = PinRef { designator: c.designator.clone(), pin: p.number.clone() };
                    let Some(&(net, size)) = sizes.get(&r) else { continue };
                    let now = left.get(&r).copied();
                    if now.map_or(1, |n| kept[n]) < size && !now.is_some_and(|n| named.contains(&(p.name.as_str(), n))) {
                        lost.insert(format!("{} ({})", pin_name(&r), kicad(net)));
                    }
                }
            }
        }
        say(lost.into_iter().collect(), "hidden pins joined to a net by their name, which KiCad only does for pins of type Power; set their type to Power, or show and wire them");
    }
    out
}

/// A name on a sheet: whether it reaches other sheets in KiCad, whether it is a power name, its net.
type Use<'a> = (usize, bool, bool, &'a str);

/// Names KiCad joins and we do not, with their sheets: power ports, and everything else. KiCad joins
/// a name on one sheet whatever kind of object carries it, and global names on every sheet.
fn same_names(design: &Design, ours: &Netlist, kicad: &dyn Fn(&str) -> String) -> (Vec<String>, Vec<String>) {
    let project = &*design.project;
    let scope = effective_scope(project);
    let global_labels = scope == NetScope::Global;
    let global_ports = matches!(scope, NetScope::Global | NetScope::Flat);
    // Under Strict Hierarchical scope a power port is written as a net label of its sheet.
    let global_powers = scope != NetScope::StrictHierarchical;
    let nets = pin_nets(ours);
    let mut uses: BTreeMap<&str, BTreeSet<Use>> = BTreeMap::new();
    for (si, sheet) in project.sheets.iter().enumerate() {
        for i in &sheet.items {
            let on = ours.items.get(&(si, i.id)).map(String::as_str);
            let (name, global, power) = match &i.kind {
                Kind::NetLabel(l) => (&l.text, global_labels, false),
                Kind::Port(p) => (&p.name, global_ports || p.io == PortIo::OffSheet, false),
                Kind::PowerPort(p) => (&p.net, global_powers, true),
                Kind::Component(c) => {
                    for p in c.symbol.pins.iter().filter(|p| p.hidden && p.electrical == PinType::Power && (p.part == 0 || p.part == c.part)) {
                        if let Some(net) = nets.get(&PinRef { designator: c.designator.clone(), pin: p.number.clone() }) {
                            uses.entry(&p.name).or_default().insert((si, true, true, net));
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            if let Some(net) = on {
                uses.entry(name).or_default().insert((si, global, power, net));
            }
        }
    }
    let (mut powers, mut names) = (vec![], vec![]);
    for (name, uses) in uses {
        let mut only_power = true;
        let mut on: BTreeSet<usize> = BTreeSet::new();
        for a in &uses {
            for b in uses.iter().filter(|b| b.3 != a.3 && (a.0 == b.0 || (a.1 && b.1))) {
                on.extend([a.0, b.0]);
                only_power &= a.2 && b.2;
            }
        }
        if !on.is_empty() {
            let sheets: BTreeSet<&str> = on.iter().map(|&s| project.sheets[s].name.as_str()).collect();
            let said = format!("{} (on {})", kicad(name), sheets.into_iter().collect::<Vec<_>>().join(", "));
            if only_power { powers.push(said) } else { names.push(said) }
        }
    }
    (powers, names)
}

/// Parts' designators to the net KiCad gives each of their pins that is on none.
pub(crate) type Lone = HashMap<String, HashMap<String, String>>;

pub(crate) fn lone_pins(design: &Design, ours: &Netlist) -> Lone {
    let on = pin_nets(ours);
    let mut out = Lone::new();
    for c in design.project.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c) } else { None }) {
        for p in c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part) {
            if on.contains_key(&PinRef { designator: c.designator.clone(), pin: p.number.clone() }) {
                continue;
            }
            let name = if matches!(p.name.as_str(), "" | "~") || p.name == p.number { String::new() } else { format!("{}-", escaped(&p.name)) };
            let net = format!("unconnected-({}-{name}Pad{})", c.designator, escaped(&p.number));
            out.entry(c.designator.clone()).or_default().insert(p.number.clone(), net);
        }
    }
    out
}

/// `b` with those nets on the pads that have none, as KiCad's Update PCB from Schematic puts them.
pub(crate) fn name_lone<'a>(b: &'a Board, lone: &Lone) -> Cow<'a, Board> {
    let free = |pad: &pcb::Item, pins: &HashMap<String, String>| match &pad.kind {
        pcb::Kind::Pad(p) if p.net.or(pad.net).is_none() && p.hole.as_ref().is_none_or(|h| h.plated) => pins.get(&p.name).cloned(),
        _ => None,
    };
    let mut out = Cow::Borrowed(b);
    for (ci, c) in b.components.iter().enumerate() {
        let Some(pins) = lone.get(&c.designator) else { continue };
        for (i, pad) in c.footprint.items.iter().enumerate() {
            let Some(name) = free(pad, pins) else { continue };
            let b = out.to_mut();
            let at = b.nets.iter().position(|n| n.name == name).unwrap_or_else(|| {
                b.nets.push(Net { name });
                b.nets.len() - 1
            });
            let item = &mut b.components[ci].footprint.items[i];
            if let pcb::Kind::Pad(p) = &mut item.kind {
                p.net = Some(NetId(at as u32));
            }
        }
    }
    out
}
