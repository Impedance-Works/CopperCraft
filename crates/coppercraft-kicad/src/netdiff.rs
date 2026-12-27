//! Where KiCad reads other nets than ours from the schematic we write: nets it leaves apart
//! (signal harnesses, hidden pins) and nets it joins because their names are the same.

use coppercraft_connect::channels::{Design, expand};
use coppercraft_connect::{NetScope, Netlist, PinRef, hierarchical, net_scope, netlist_of};
use coppercraft_model::Project;
use coppercraft_model::sch::{Kind, PinType, PortIo, Sheet};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The netlist with every sheet changed by `edit`, which must leave the items where they are.
fn edited(d: &Design, edit: impl Fn(&mut Sheet)) -> Netlist {
    let mut p = d.project.clone().into_owned();
    p.sheets.iter_mut().for_each(|s| edit(s));
    netlist_of(&Design { project: Cow::Owned(p), instances: d.instances.clone(), issues: vec![], repeats: d.repeats.clone(), drawn: d.drawn.clone() })
}

fn pin_nets(nl: &Netlist) -> HashMap<&PinRef, &str> {
    nl.nets.iter().flat_map(|n| n.pins.iter().map(|p| (p, n.name.as_str()))).collect()
}

fn pin_name(p: &PinRef) -> String {
    format!("{}.{}", p.designator, p.pin)
}

/// One warning per kind of difference, naming the nets, pins and sheets.
pub fn warnings(project: &Project, names: &HashMap<String, String>) -> Vec<String> {
    let kicad = |n: &str| names.get(n).cloned().unwrap_or_else(|| n.to_string());
    let has = |f: &dyn Fn(&Kind) -> bool| project.sheets.iter().any(|s| s.items.iter().any(|i| f(&i.kind)));
    // A hidden pin that connects to a net other than its own name (Altium's Connect To).
    let elsewhere = |p: &coppercraft_model::sch::Pin| p.power_net().is_some_and(|n| n != p.name);
    let by_name = |p: &coppercraft_model::sch::Pin| p.hidden && p.electrical != PinType::Power && !elsewhere(p);
    let design = expand(project);
    let ours = netlist_of(&design);
    let mut out = vec![];
    let mut say = |who: Vec<String>, what: &str| {
        if !who.is_empty() {
            out.push(format!("{}: {what}", who.join(", ")));
        }
    };

    if has(&|k| matches!(k, Kind::HarnessConnector(_) | Kind::SignalHarness { .. })) {
        let without = edited(&design, |s| {
            for i in &mut s.items {
                match &mut i.kind {
                    Kind::HarnessConnector(c) => c.entries.clear(),
                    Kind::SignalHarness { points, name } => (*points, *name) = Default::default(),
                    _ => {}
                }
            }
        });
        let left = pin_nets(&without);
        // A pin of each part a net falls into.
        let split = ours.nets.iter().filter_map(|n| {
            let mut parts: BTreeMap<Result<&str, &PinRef>, &PinRef> = BTreeMap::new();
            for p in &n.pins {
                parts.entry(left.get(p).copied().ok_or(p)).or_insert(p);
            }
            (parts.len() > 1).then(|| format!("{} ({})", kicad(&n.name), parts.into_values().map(pin_name).collect::<Vec<_>>().join(" to ")))
        });
        say(split.collect(), "joined only by a signal harness, which KiCad does not have, so it leaves them apart; put the same global label on each end in KiCad");
    }

    let (powers, joined) = same_names(&design, &ours, &kicad);
    say(powers, "power names (hidden power pins) kept to their own sheets by Strict Hierarchical scope, but KiCad joins them; rename them or join them here");
    say(joined, "the name of more than one net (a net label, port or power port on each), which KiCad joins into one; rename one of them");

    let away: BTreeSet<String> = (project.sheets.iter().flat_map(|s| &s.items))
        .filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c) } else { None })
        .flat_map(|c| c.symbol.pins.iter().filter(|p| elsewhere(p) && (p.part == 0 || p.part == c.part)).map(move |p| format!("{}.{} ({})", c.designator, p.number, p.power_net().unwrap_or_default())))
        .collect();
    say(away.into_iter().collect(), "hidden pins connected to a net that is not their own name, which KiCad cannot do; show and wire them in KiCad");

    if has(&|k| matches!(k, Kind::Component(c) if c.symbol.pins.iter().any(by_name))) {
        let shown = edited(&design, |s| {
            for i in &mut s.items {
                if let Kind::Component(c) = &mut i.kind {
                    c.symbol.pins.iter_mut().filter(|p| by_name(p)).for_each(|p| p.hidden = false);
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
        for i in design.project.sheets.iter().flat_map(|s| &s.items) {
            let Kind::Component(c) = &i.kind else { continue };
            for p in c.symbol.pins.iter().filter(|p| by_name(p) && (p.part == 0 || p.part == c.part)) {
                let r = PinRef { designator: c.designator.clone(), pin: p.number.clone() };
                let Some(&(net, size)) = sizes.get(&r) else { continue };
                let now = left.get(&r).copied();
                if now.map_or(1, |n| kept[n]) < size && !now.is_some_and(|n| named.contains(&(p.name.as_str(), n))) {
                    lost.insert(format!("{} ({})", pin_name(&r), kicad(net)));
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
    let global_labels = !hierarchical(project);
    let global_ports = global_labels || net_scope(project) == NetScope::Flat;
    // Under Strict Hierarchical scope a power port is written as a net label of its sheet.
    let global_powers = net_scope(project) != NetScope::StrictHierarchical;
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
