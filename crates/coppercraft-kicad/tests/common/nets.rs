#![allow(dead_code)]
//! The nets of a schematic, ours beside KiCad's.

use crate::common::netlist;
use coppercraft_model::Project;
use coppercraft_model::sch::Kind;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub type Pins = BTreeSet<(String, String)>;

/// The nets by name. Pins without a part, as of power symbols, are left out by KiCad and here.
pub fn by_name(nets: impl IntoIterator<Item = (String, Pins)>) -> BTreeMap<String, Pins> {
    nets.into_iter().filter(|(_, p)| !p.is_empty()).collect()
}

/// A name without the words KiCad's files have for some signs.
pub fn plain(name: &str) -> String {
    [("slash", "/"), ("backslash", "\\"), ("space", " "), ("lt", "<"), ("gt", ">"), ("colon", ":"), ("dblquote", "\"")].iter().fold(name.to_string(), |n, (word, sign)| n.replace(&format!("{{{word}}}"), sign))
}

/// The nets of ours that have parts on them. KiCad's netlist leaves out parts that are not on the
/// board, so they are left out here too.
pub fn our_nets(project: &Project) -> BTreeMap<String, Pins> {
    let list = coppercraft_connect::netlist(project);
    let all = coppercraft_connect::channels::expand(project);
    let off: BTreeSet<&str> = all.project.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let Kind::Component(c) = &i.kind { (!c.attrs.kind.on_board()).then_some(c.designator.as_str()) } else { None }).collect();
    by_name(list.nets.iter().map(|n| (n.name.clone(), n.pins.iter().filter(|p| !p.designator.starts_with('#') && !off.contains(p.designator.as_str())).map(|p| (p.designator.clone(), p.pin.clone())).collect())))
}

pub fn kicad_nets(cli: &Path, sch: &Path, out: &Path) -> BTreeMap<String, Pins> {
    by_name(netlist(cli, sch, out).into_iter().map(|(n, p)| (plain(&n), p.into_iter().collect())))
}

/// What is not the same in the nets of KiCad and ours.
pub fn apart(kicad: &BTreeMap<String, Pins>, ours: &BTreeMap<String, Pins>) -> (Vec<String>, Vec<String>) {
    let groups = |n: &BTreeMap<String, Pins>| n.iter().map(|(name, p)| (p.clone(), name.clone())).collect::<BTreeMap<_, _>>();
    let (k, o) = (groups(kicad), groups(ours));
    let mut pins: Vec<String> = k.iter().filter(|(p, _)| !o.contains_key(*p)).map(|(p, n)| format!("only KiCad: {n} {p:?}")).collect();
    pins.extend(o.iter().filter(|(p, _)| !k.contains_key(*p)).map(|(p, n)| format!("only ours: {n} {p:?}")));
    let names = k.iter().filter_map(|(p, n)| o.get(p).filter(|m| *m != n).map(|m| format!("{n} is {m} here"))).collect();
    (pins, names)
}
