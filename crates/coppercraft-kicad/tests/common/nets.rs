#![allow(dead_code)]
//! The nets of a schematic, ours beside KiCad's.

use crate::common::netlist;
use coppercraft_connect::channels;
use coppercraft_model::Project;
use coppercraft_model::contact::{CONTACT_REACH, ROUNDING, entry_point, port_ends};
use coppercraft_model::geom::{Point, distance_to_segment};
use coppercraft_model::sch::{Kind, PinType, PortIo, Sheet};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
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

/// The connected groups (two or more pins) of a netlist, without power-symbol pins.
pub fn connected(map: &BTreeMap<String, Pins>) -> BTreeSet<Pins> {
    map.values()
        .map(|pins| pins.iter().filter(|p| !p.0.starts_with('#')).cloned().collect::<Pins>())
        .filter(|g| g.len() > 1)
        .collect()
}

/// Aggregate differences between the connected groups of two netlists, with no names.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GapSummary {
    pub only_ours: usize,
    pub only_kicad: usize,
    pub missing_groups: usize,
    pub subset_groups: usize,
    pub joined_groups: usize,
    pub other_groups: usize,
    pub absent_components: usize,
    pub renamed_references: usize,
    pub renamed_reference_groups: usize,
    pub absent_component_pins: usize,
    pub absent_pin_pins: usize,
    pub renamed_reference_pins: usize,
    pub ours_refs: usize,
    pub kicad_refs: usize,
    pub only_ours_refs: usize,
    pub only_kicad_refs: usize,
    pub ours_shared_pins: usize,
    pub kicad_shared_pins: usize,
    pub ours_max_pin_nets: usize,
    pub kicad_max_pin_nets: usize,
    pub joined_singleton_groups: usize,
    pub joined_overlap_groups: usize,
    pub joined_shared_pins: usize,
    pub only_ours_repeated_groups: usize,
    pub only_ours_repeated_pins: usize,
    pub only_kicad_repeated_groups: usize,
    pub only_kicad_repeated_pins: usize,
}

impl fmt::Display for GapSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "gaps: only ours {only_ours} (missing {missing_groups}: absent component pins {absent_component_pins} across {absent_components} parts, absent pin pins {absent_pin_pins}, renamed reference pins {renamed_reference_pins} across {renamed_references} renamed parts in {renamed_reference_groups} groups; subset {subset_groups}; joined {joined_groups} (KiCad singletons {joined_singleton_groups}, connected overlap {joined_overlap_groups}, shared-pin overlap {joined_shared_pins}); other {other_groups}), only KiCad {only_kicad}; refs ours {ours_refs}, KiCad {kicad_refs}, only ours {only_ours_refs}, only KiCad {only_kicad_refs}; pin multiplicity ours {ours_shared_pins} (max {ours_max_pin_nets} nets), KiCad {kicad_shared_pins} (max {kicad_max_pin_nets} nets); repeated sheet only ours {only_ours_repeated_groups} groups with {only_ours_repeated_pins} pins, only KiCad {only_kicad_repeated_groups} groups with {only_kicad_repeated_pins} pins",
            only_ours = self.only_ours,
            missing_groups = self.missing_groups,
            absent_component_pins = self.absent_component_pins,
            absent_components = self.absent_components,
            absent_pin_pins = self.absent_pin_pins,
            renamed_reference_pins = self.renamed_reference_pins,
            renamed_references = self.renamed_references,
            renamed_reference_groups = self.renamed_reference_groups,
            subset_groups = self.subset_groups,
            joined_groups = self.joined_groups,
            joined_singleton_groups = self.joined_singleton_groups,
            joined_overlap_groups = self.joined_overlap_groups,
            joined_shared_pins = self.joined_shared_pins,
            other_groups = self.other_groups,
            only_kicad = self.only_kicad,
            ours_refs = self.ours_refs,
            kicad_refs = self.kicad_refs,
            only_ours_refs = self.only_ours_refs,
            only_kicad_refs = self.only_kicad_refs,
            ours_shared_pins = self.ours_shared_pins,
            ours_max_pin_nets = self.ours_max_pin_nets,
            kicad_shared_pins = self.kicad_shared_pins,
            kicad_max_pin_nets = self.kicad_max_pin_nets,
            only_ours_repeated_groups = self.only_ours_repeated_groups,
            only_ours_repeated_pins = self.only_ours_repeated_pins,
            only_kicad_repeated_groups = self.only_kicad_repeated_groups,
            only_kicad_repeated_pins = self.only_kicad_repeated_pins
        )
    }
}

fn ref_pins(map: &BTreeMap<String, Pins>) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (designator, pin) in map.values().flatten().filter(|p| !p.0.starts_with('#')) {
        out.entry(designator.clone()).or_default().insert(pin.clone());
    }
    out
}

/// How many pins are on more than one net, and the most nets any one pin is on.
fn pin_multiplicity(map: &BTreeMap<String, Pins>) -> (usize, usize) {
    let mut on: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for (name, pins) in map {
        for (r, p) in pins.iter().filter(|p| !p.0.starts_with('#')) {
            on.entry((r.as_str(), p.as_str())).or_default().insert(name.as_str());
        }
    }
    let shared = on.values().filter(|names| names.len() > 1).count();
    let max = on.values().map(BTreeSet::len).max().unwrap_or(0);
    (shared, max)
}

/// Classify the connected groups of `ours` that are not exactly in `kicad`, relative to every net
/// of KiCad (including one-pin nets), and count missing references and pins by kind.
pub fn gaps(ours: &BTreeMap<String, Pins>, kicad: &BTreeMap<String, Pins>) -> GapSummary {
    gaps_with_repeated(ours, kicad, &BTreeSet::new())
}

/// [`gaps`], also counting the differing groups and pins that touch parts on repeated sheets.
pub fn gaps_with_repeated(ours: &BTreeMap<String, Pins>, kicad: &BTreeMap<String, Pins>, repeated: &BTreeSet<String>) -> GapSummary {
    let ours_groups = connected(ours);
    let kicad_groups = connected(kicad);
    let (ours_shared_pins, ours_max_pin_nets) = pin_multiplicity(ours);
    let (kicad_shared_pins, kicad_max_pin_nets) = pin_multiplicity(kicad);
    let mut out = GapSummary {
        only_ours: ours_groups.difference(&kicad_groups).count(),
        only_kicad: kicad_groups.difference(&ours_groups).count(),
        ours_shared_pins,
        kicad_shared_pins,
        ours_max_pin_nets,
        kicad_max_pin_nets,
        ..Default::default()
    };
    let count_repeated = |group: &Pins| -> usize { group.iter().filter(|p| repeated.contains(&p.0)).count() };
    for group in ours_groups.difference(&kicad_groups) {
        let n = count_repeated(group);
        if n > 0 {
            out.only_ours_repeated_groups += 1;
            out.only_ours_repeated_pins += n;
        }
    }
    for group in kicad_groups.difference(&ours_groups) {
        let n = count_repeated(group);
        if n > 0 {
            out.only_kicad_repeated_groups += 1;
            out.only_kicad_repeated_pins += n;
        }
    }
    let kicad_pins: BTreeSet<(String, String)> = kicad.values().flatten().filter(|p| !p.0.starts_with('#')).cloned().collect();
    let kicad_sizes: Vec<usize> = kicad.values().map(|pins| pins.iter().filter(|p| !p.0.starts_with('#')).count()).collect();
    let mut kicad_net: BTreeMap<(String, String), BTreeSet<usize>> = BTreeMap::new();
    for (i, pins) in kicad.values().enumerate() {
        for p in pins.iter().filter(|p| !p.0.starts_with('#')) {
            kicad_net.entry(p.clone()).or_default().insert(i);
        }
    }
    let ours_refs = ref_pins(ours);
    let kicad_refs = ref_pins(kicad);
    let mut missing_sig: BTreeMap<BTreeSet<String>, Vec<String>> = BTreeMap::new();
    let mut extra_sig: BTreeMap<BTreeSet<String>, Vec<String>> = BTreeMap::new();
    for (r, pins) in &ours_refs {
        if !kicad_refs.contains_key(r) {
            missing_sig.entry(pins.clone()).or_default().push(r.clone());
        }
    }
    for (r, pins) in &kicad_refs {
        if !ours_refs.contains_key(r) {
            extra_sig.entry(pins.clone()).or_default().push(r.clone());
        }
    }
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    for (sig, from) in &missing_sig {
        if let Some(to) = extra_sig.get(sig) {
            if from.len() == 1 && to.len() == 1 {
                renamed.insert(from[0].clone(), to[0].clone());
            }
        }
    }
    out.ours_refs = ours_refs.len();
    out.kicad_refs = kicad_refs.len();
    out.only_ours_refs = missing_sig.values().map(Vec::len).sum();
    out.only_kicad_refs = extra_sig.values().map(Vec::len).sum();
    out.renamed_references = renamed.len();
    out.absent_components = out.only_ours_refs - renamed.len();

    for group in ours_groups.difference(&kicad_groups) {
        let missing: Vec<&(String, String)> = group.iter().filter(|p| !kicad_pins.contains(*p)).collect();
        if !missing.is_empty() {
            out.missing_groups += 1;
            let mut all_renamed = true;
            for p in missing {
                if kicad_refs.contains_key(&p.0) {
                    out.absent_pin_pins += 1;
                    all_renamed = false;
                } else if let Some(to) = renamed.get(&p.0) {
                    if kicad_pins.contains(&(to.clone(), p.1.clone())) {
                        out.renamed_reference_pins += 1;
                    } else {
                        out.absent_pin_pins += 1;
                        all_renamed = false;
                    }
                } else {
                    out.absent_component_pins += 1;
                    all_renamed = false;
                }
            }
            if all_renamed {
                out.renamed_reference_groups += 1;
            }
            continue;
        }
        let nets: BTreeSet<usize> = group.iter().flat_map(|p| kicad_net.get(p).into_iter().flatten().copied()).collect();
        match nets.len() {
            1 => out.subset_groups += 1,
            n if n > 1 => {
                out.joined_groups += 1;
                let overlap = nets.iter().any(|&i| kicad_sizes.get(i).is_some_and(|&n| n > 1));
                if overlap {
                    out.joined_overlap_groups += 1;
                } else {
                    out.joined_singleton_groups += 1;
                }
                out.joined_shared_pins += group.iter().filter(|p| kicad_net.get(*p).is_some_and(|s| s.len() > 1)).count();
            }
            _ => out.other_groups += 1,
        }
    }
    out
}

/// Why connected groups of ours are split entirely into KiCad singletons, with no names.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SplitCauses {
    pub groups: usize,
    pub endpoint_mismatch: usize,
    pub wire_port: usize,
    pub name_merge: usize,
    pub bus: usize,
    pub no_connect: usize,
    pub other: usize,
}

impl fmt::Display for SplitCauses {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "split singletons: {} groups (endpoint mismatch {}, wire/port {}, name merge {}, bus {}, no-connect {}, other {})",
            self.groups, self.endpoint_mismatch, self.wire_port, self.name_merge, self.bus, self.no_connect, self.other
        )
    }
}

/// Counts of the source labels and exporter mappings in split singleton groups, with no names.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SplitLabels {
    pub groups: usize,
    pub net_label: usize,
    pub port: usize,
    pub off_sheet_port: usize,
    pub power_port: usize,
    pub sheet_entry: usize,
    pub same_sheet: usize,
    pub cross_sheet: usize,
    pub hidden_pins: usize,
    pub power: usize,
    pub mapped_local_label: usize,
    pub mapped_global_label: usize,
    pub mapped_hierarchical_label: usize,
    pub mapped_power_symbol: usize,
    pub mapped_local_power: usize,
    pub mapped_sheet_pin: usize,
    pub mapped_hidden_pin: usize,
    pub unmapped: usize,
}

impl fmt::Display for SplitLabels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "split labels: {} groups (source net label {}, port {}, off-sheet port {}, power port {}, sheet entry {}; same sheet {}, cross sheet {}; hidden pins {}, power {}; mapping local label {}, global label {}, hierarchical label {}, power symbol {}, local power {}, sheet pin {}, hidden pin {}, none {})",
            self.groups,
            self.net_label,
            self.port,
            self.off_sheet_port,
            self.power_port,
            self.sheet_entry,
            self.same_sheet,
            self.cross_sheet,
            self.hidden_pins,
            self.power,
            self.mapped_local_label,
            self.mapped_global_label,
            self.mapped_hierarchical_label,
            self.mapped_power_symbol,
            self.mapped_local_power,
            self.mapped_sheet_pin,
            self.mapped_hidden_pin,
            self.unmapped
        )
    }
}

#[derive(Debug, Default, Clone)]
struct NetSource {
    net_label: bool,
    port: bool,
    off_sheet_port: bool,
    power_port: bool,
    sheet_entry: bool,
    hidden_pin: bool,
    hidden_power: bool,
    label_sheets: BTreeSet<usize>,
    sheets: BTreeSet<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SplitMapping {
    LocalLabel,
    GlobalLabel,
    HierarchicalLabel,
    PowerSymbol,
    LocalPower,
    SheetPin,
    HiddenPin,
}

fn pin_nets(map: &BTreeMap<String, Pins>) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    for (name, pins) in map {
        for p in pins.iter().filter(|p| !p.0.starts_with('#')) {
            out.entry(p.clone()).or_insert_with(|| name.clone());
        }
    }
    out
}

fn netlist_pins(nl: &coppercraft_connect::Netlist) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    for net in &nl.nets {
        for p in net.pins.iter().filter(|p| !p.designator.starts_with('#')) {
            out.entry((p.designator.clone(), p.pin.clone())).or_insert_with(|| net.name.clone());
        }
    }
    out
}

fn all_on_one(nl: &BTreeMap<(String, String), String>, group: &Pins) -> bool {
    let mut first: Option<&String> = None;
    for p in group {
        let Some(net) = nl.get(p) else { return false };
        match first {
            None => first = Some(net),
            Some(one) if one != net => return false,
            _ => {}
        }
    }
    first.is_some()
}

fn recompiled(design: &channels::Design, edit: impl Fn(&mut Sheet)) -> BTreeMap<(String, String), String> {
    let mut p = design.project.clone().into_owned();
    for sheet in &mut p.sheets {
        edit(&mut **sheet);
    }
    let d = channels::Design {
        project: std::borrow::Cow::Owned(p),
        instances: design.instances.clone(),
        issues: design.issues.clone(),
        repeats: design.repeats.clone(),
        drawn: design.drawn.clone(),
    };
    netlist_pins(&coppercraft_connect::netlist_of(&d))
}

#[derive(Default)]
struct NetGeometry {
    points: Vec<(Option<usize>, Point)>,
    segments: Vec<(Option<usize>, Point, Point)>,
    wired_or_port: bool,
}

fn geometry(design: &channels::Design, base: &coppercraft_connect::Netlist) -> BTreeMap<String, NetGeometry> {
    let pins = netlist_pins(base);
    let mut out: BTreeMap<String, NetGeometry> = BTreeMap::new();
    let mut wire_id = 0usize;
    for (si, sheet) in design.project.sheets.iter().enumerate() {
        for item in &sheet.items {
            match &item.kind {
                Kind::Wire { points, .. } => {
                    let Some(net) = base.items.get(&(si, item.id)).cloned() else { continue };
                    let src = wire_id;
                    wire_id += 1;
                    let g = out.entry(net).or_default();
                    g.wired_or_port = true;
                    g.points.extend(points.iter().map(|&p| (Some(src), p)));
                    g.segments.extend(points.windows(2).map(|w| (Some(src), w[0], w[1])));
                }
                Kind::Bus { .. } => {}
                Kind::Port(p) => {
                    let Some(net) = base.items.get(&(si, item.id)).cloned() else { continue };
                    let g = out.entry(net).or_default();
                    g.wired_or_port = true;
                    g.points.extend(port_ends(p).into_iter().map(|p| (None, p)));
                }
                Kind::NetLabel(l) => {
                    if let Some(net) = base.items.get(&(si, item.id)).cloned() {
                        out.entry(net).or_default().points.push((None, l.at));
                    }
                }
                Kind::PowerPort(p) => {
                    if let Some(net) = base.items.get(&(si, item.id)).cloned() {
                        out.entry(net).or_default().points.push((None, p.at));
                    }
                }
                Kind::SheetSymbol(ss) => {
                    for (k, e) in ss.entries.iter().enumerate() {
                        if let Some((_, Some(net))) = base.entries.get(&(si, item.id, k)) {
                            out.entry(net.clone()).or_default().points.push((None, entry_point(ss, e)));
                        }
                    }
                }
                Kind::Component(c) => {
                    for pin in c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part) {
                        if pin.hidden && pin.power_net().is_none() {
                            continue;
                        }
                        if let Some(net) = pins.get(&(c.designator.clone(), pin.number.clone())) {
                            out.entry(net.clone()).or_default().points.push((None, c.placement.apply(pin.hot())));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn no_connect_nets(design: &channels::Design, pins: &BTreeMap<(String, String), String>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for sheet in &design.project.sheets {
        for item in &sheet.items {
            if let Kind::Component(c) = &item.kind {
                for pin in c.symbol.pins.iter().filter(|p| (p.part == 0 || p.part == c.part) && p.no_connect) {
                    if let Some(net) = pins.get(&(c.designator.clone(), pin.number.clone())) {
                        out.insert(net.clone());
                    }
                }
            }
        }
        for item in &sheet.items {
            let Kind::NoErc { at, violation: None } = &item.kind else { continue };
            for other in &sheet.items {
                let Kind::Component(c) = &other.kind else { continue };
                for pin in c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part) {
                    if c.placement.apply(pin.hot()).distance(*at) <= ROUNDING {
                        if let Some(net) = pins.get(&(c.designator.clone(), pin.number.clone())) {
                            out.insert(net.clone());
                        }
                    }
                }
            }
        }
    }
    out
}

fn near_contact(geometry: &NetGeometry) -> bool {
    let mut points = geometry.points.clone();
    points.sort_by_key(|(_, p)| (p.x, p.y));
    points.dedup_by_key(|(_, p)| (p.x, p.y));
    for i in 0..points.len() {
        let (src, p) = points[i];
        for &(other_src, q) in &points[i + 1..] {
            if q.x - p.x > CONTACT_REACH as i64 {
                break;
            }
            if src.is_some() && src == other_src {
                continue;
            }
            if (q.y - p.y).abs() > CONTACT_REACH as i64 {
                continue;
            }
            let d = p.distance(q);
            if d > 0.0 && d <= CONTACT_REACH {
                return true;
            }
        }
    }
    for &(src, p) in &points {
        for &(seg_src, a, b) in &geometry.segments {
            if src.is_some() && src == seg_src {
                continue;
            }
            if p.x < a.x.min(b.x) - CONTACT_REACH as i64 || p.x > a.x.max(b.x) + CONTACT_REACH as i64 || p.y < a.y.min(b.y) - CONTACT_REACH as i64 || p.y > a.y.max(b.y) + CONTACT_REACH as i64 {
                continue;
            }
            let d = distance_to_segment(p, a, b);
            if d > 0.0 && d <= CONTACT_REACH {
                return true;
            }
        }
    }
    false
}

fn split_singletons(ours: &BTreeMap<String, Pins>, kicad: &BTreeMap<String, Pins>) -> Vec<Pins> {
    let ours_groups = connected(ours);
    let kicad_groups = connected(kicad);
    let kicad_pins: BTreeSet<(String, String)> = kicad.values().flatten().filter(|p| !p.0.starts_with('#')).cloned().collect();
    let kicad_sizes: Vec<usize> = kicad.values().map(|pins| pins.iter().filter(|p| !p.0.starts_with('#')).count()).collect();
    let mut kicad_net: BTreeMap<(String, String), BTreeSet<usize>> = BTreeMap::new();
    for (i, pins) in kicad.values().enumerate() {
        for p in pins.iter().filter(|p| !p.0.starts_with('#')) {
            kicad_net.entry(p.clone()).or_default().insert(i);
        }
    }
    ours_groups
        .difference(&kicad_groups)
        .filter(|group| {
            group.iter().all(|p| kicad_pins.contains(p)) && {
                let nets: BTreeSet<usize> = group.iter().flat_map(|p| kicad_net.get(p).into_iter().flatten().copied()).collect();
                nets.len() > 1 && !nets.iter().any(|&i| kicad_sizes.get(i).is_some_and(|&n| n > 1))
            }
        })
        .cloned()
        .collect()
}

/// Classify the split singleton groups by their source label types, sheet span, hidden pins,
/// power and the KiCad exporter mapping, with counts only.
pub fn split_labels(project: &Project, ours: &BTreeMap<String, Pins>, kicad: &BTreeMap<String, Pins>) -> SplitLabels {
    let split = split_singletons(ours, kicad);
    let mut out = SplitLabels { groups: split.len(), ..Default::default() };
    if split.is_empty() {
        return out;
    }
    let design = channels::expand(project);
    let base = coppercraft_connect::netlist_of(&design);
    let our_pins = pin_nets(ours);
    let base_pins = netlist_pins(&base);
    let scope = coppercraft_connect::effective_scope(&*design.project);
    let mut sources: BTreeMap<String, NetSource> = BTreeMap::new();
    let mut pin_sheets: BTreeMap<(String, String), BTreeSet<usize>> = BTreeMap::new();
    for (si, sheet) in design.project.sheets.iter().enumerate() {
        for item in &sheet.items {
            match &item.kind {
                Kind::NetLabel(_) => {
                    if let Some(net) = base.items.get(&(si, item.id)) {
                        let source = sources.entry(net.clone()).or_default();
                        source.net_label = true;
                        source.label_sheets.insert(si);
                        source.sheets.insert(si);
                    }
                }
                Kind::Port(p) => {
                    if let Some(net) = base.items.get(&(si, item.id)) {
                        let source = sources.entry(net.clone()).or_default();
                        if p.io == PortIo::OffSheet {
                            source.off_sheet_port = true;
                        } else {
                            source.port = true;
                        }
                        source.sheets.insert(si);
                    }
                }
                Kind::PowerPort(_) => {
                    if let Some(net) = base.items.get(&(si, item.id)) {
                        let source = sources.entry(net.clone()).or_default();
                        source.power_port = true;
                        source.sheets.insert(si);
                    }
                }
                Kind::SheetSymbol(ss) => {
                    for (k, _) in ss.entries.iter().enumerate() {
                        if let Some((_, Some(net))) = base.entries.get(&(si, item.id, k)) {
                            let source = sources.entry(net.clone()).or_default();
                            source.sheet_entry = true;
                            source.sheets.insert(si);
                        }
                    }
                }
                Kind::Component(c) => {
                    for pin in c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part) {
                        let key = (c.designator.clone(), pin.number.clone());
                        let Some(net) = base_pins.get(&key) else { continue };
                        pin_sheets.entry(key).or_default().insert(si);
                        if pin.hidden {
                            let source = sources.entry(net.clone()).or_default();
                            source.hidden_pin = true;
                            if pin.electrical == PinType::Power || pin.hidden_net.is_some() {
                                source.hidden_power = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    for group in &split {
        let Some(net) = group.iter().find_map(|p| our_pins.get(p)).cloned() else {
            out.unmapped += 1;
            continue;
        };
        let source = sources.get(&net).cloned().unwrap_or_default();
        let mut sheets = source.sheets.clone();
        for p in group {
            if let Some(on) = pin_sheets.get(p) {
                sheets.extend(on);
            }
        }
        if sheets.len() > 1 {
            out.cross_sheet += 1;
        } else {
            out.same_sheet += 1;
        }
        if source.net_label {
            out.net_label += 1;
        }
        if source.port {
            out.port += 1;
        }
        if source.off_sheet_port {
            out.off_sheet_port += 1;
        }
        if source.power_port {
            out.power_port += 1;
        }
        if source.sheet_entry {
            out.sheet_entry += 1;
        }
        if source.hidden_pin {
            out.hidden_pins += 1;
        }
        if source.power_port || source.hidden_power {
            out.power += 1;
        }
        let mut mappings = BTreeSet::new();
        if source.net_label {
            let global = scope == coppercraft_connect::NetScope::Global;
            let one_sheet = source.label_sheets.len() == 1;
            let once = source.label_sheets.iter().next().is_some_and(|&si| {
                let drawn = design.instances.get(si).map_or(si, |i| i.sheet);
                design.uses(drawn).count() == 1
            });
            mappings.insert(if global && !(one_sheet && once) { SplitMapping::GlobalLabel } else { SplitMapping::LocalLabel });
        }
        if source.port {
            let global = matches!(scope, coppercraft_connect::NetScope::Global | coppercraft_connect::NetScope::Flat);
            mappings.insert(if global { SplitMapping::GlobalLabel } else { SplitMapping::HierarchicalLabel });
        }
        if source.off_sheet_port {
            mappings.insert(SplitMapping::GlobalLabel);
        }
        if source.power_port {
            mappings.insert(if scope == coppercraft_connect::NetScope::StrictHierarchical { SplitMapping::LocalPower } else { SplitMapping::PowerSymbol });
        }
        if source.sheet_entry {
            mappings.insert(SplitMapping::SheetPin);
        }
        if source.hidden_pin {
            mappings.insert(SplitMapping::HiddenPin);
        }
        if mappings.is_empty() {
            out.unmapped += 1;
        }
        for mapping in mappings {
            match mapping {
                SplitMapping::LocalLabel => out.mapped_local_label += 1,
                SplitMapping::GlobalLabel => out.mapped_global_label += 1,
                SplitMapping::HierarchicalLabel => out.mapped_hierarchical_label += 1,
                SplitMapping::PowerSymbol => out.mapped_power_symbol += 1,
                SplitMapping::LocalPower => out.mapped_local_power += 1,
                SplitMapping::SheetPin => out.mapped_sheet_pin += 1,
                SplitMapping::HiddenPin => out.mapped_hidden_pin += 1,
            }
        }
    }
    out
}

/// Classify the connected groups of `ours` that are absent from `kicad` and split into singletons
/// there, with no missing pins, by what joins them here.
pub fn split_causes(project: &Project, ours: &BTreeMap<String, Pins>, kicad: &BTreeMap<String, Pins>) -> SplitCauses {
    let split = split_singletons(ours, kicad);
    let mut out = SplitCauses { groups: split.len(), ..Default::default() };
    if split.is_empty() {
        return out;
    }
    let design = channels::expand(project);
    let base = coppercraft_connect::netlist_of(&design);
    let our_pins = pin_nets(ours);
    let no_connect = no_connect_nets(&design, &our_pins);
    let geometry = geometry(&design, &base);
    let without_bus = recompiled(&design, |sheet| {
        sheet.items.retain(|i| match &i.kind {
            Kind::Bus { .. } | Kind::BusEntry { .. } => false,
            Kind::Port(p) if coppercraft_connect::expand(&p.name).len() > 1 => false,
            _ => true,
        });
        for i in &mut sheet.items {
            if let Kind::SheetSymbol(ss) = &mut i.kind {
                ss.entries.retain(|e| coppercraft_connect::expand(&e.name).len() <= 1);
            }
        }
    });
    let global_ports = !coppercraft_connect::hierarchical(&*design.project) || coppercraft_connect::effective_scope(&*design.project) == coppercraft_connect::NetScope::Flat;
    let without_names = recompiled(&design, |sheet| {
        sheet.items.retain(|i| match &i.kind {
            Kind::NetLabel(_) | Kind::PowerPort(_) => false,
            Kind::Port(p) if p.io == PortIo::OffSheet || global_ports => false,
            _ => true,
        });
        for i in &mut sheet.items {
            if let Kind::Component(c) = &mut i.kind {
                for p in &mut c.symbol.pins {
                    p.hidden = false;
                }
            }
        }
    });
    let has_harness = design.project.sheets.iter().any(|s| s.items.iter().any(|i| matches!(&i.kind, Kind::HarnessConnector(_) | Kind::SignalHarness { .. })));
    let without_harness = has_harness.then(|| {
        recompiled(&design, |sheet| {
            for i in &mut sheet.items {
                match &mut i.kind {
                    Kind::HarnessConnector(c) => c.entries.clear(),
                    Kind::SignalHarness { points, name } => {
                        points.clear();
                        name.clear();
                    }
                    _ => {}
                }
            }
        })
    });
    for group in &split {
        let Some(net) = group.iter().find_map(|p| our_pins.get(p)).cloned() else {
            out.other += 1;
            continue;
        };
        if no_connect.contains(&net) {
            out.no_connect += 1;
        } else if !all_on_one(&without_bus, group) {
            out.bus += 1;
        } else if !all_on_one(&without_names, group) {
            out.name_merge += 1;
        } else if without_harness.as_ref().is_some_and(|m| !all_on_one(m, group)) {
            out.other += 1;
        } else if geometry.get(&net).is_some_and(near_contact) {
            out.endpoint_mismatch += 1;
        } else if geometry.get(&net).is_some_and(|g| g.wired_or_port) {
            out.wire_port += 1;
        } else {
            out.other += 1;
        }
    }
    out
}

/// Aggregate features of a design that can change which names join in KiCad, with no names.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DesignSignals {
    pub sheets: usize,
    pub sheet_symbols: usize,
    pub repeated_sheet_files: usize,
    pub repeated_sheet_uses: usize,
    pub repeated_sheet_parts: usize,
    pub repeated_sheet_pins: usize,
    pub shared_reference_parts: usize,
    pub shared_reference_pins: usize,
    pub net_labels: usize,
    pub duplicate_label_names: usize,
    pub extra_duplicate_labels: usize,
    pub cross_sheet_duplicate_names: usize,
}

impl fmt::Display for DesignSignals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "design: sheets {sheets}, sheet symbols {sheet_symbols}, repeated sheet files {repeated_sheet_files}, repeated uses {repeated_sheet_uses}, repeated parts {repeated_sheet_parts} pins {repeated_sheet_pins}, shared references {shared_reference_parts} parts pins {shared_reference_pins}, net labels {net_labels}, duplicate label names {duplicate_label_names} (extra {extra_duplicate_labels}, across sheets {cross_sheet_duplicate_names})",
            sheets = self.sheets,
            sheet_symbols = self.sheet_symbols,
            repeated_sheet_files = self.repeated_sheet_files,
            repeated_sheet_uses = self.repeated_sheet_uses,
            repeated_sheet_parts = self.repeated_sheet_parts,
            repeated_sheet_pins = self.repeated_sheet_pins,
            shared_reference_parts = self.shared_reference_parts,
            shared_reference_pins = self.shared_reference_pins,
            net_labels = self.net_labels,
            duplicate_label_names = self.duplicate_label_names,
            extra_duplicate_labels = self.extra_duplicate_labels,
            cross_sheet_duplicate_names = self.cross_sheet_duplicate_names
        )
    }
}

/// Designators of the parts on compiled sheets whose drawn sheet is used more than once.
pub fn repeated_designators(project: &Project) -> BTreeSet<String> {
    let design = coppercraft_connect::channels::expand(project);
    let repeated = |drawn: usize| design.instances.iter().filter(|i| i.sheet == drawn).count() > 1;
    let mut out = BTreeSet::new();
    for (sheet, inst) in design.project.sheets.iter().zip(&design.instances) {
        if !repeated(inst.sheet) {
            continue;
        }
        for item in &sheet.items {
            if let Kind::Component(c) = &item.kind {
                out.insert(c.designator.clone());
            }
        }
    }
    out
}

pub fn signals(project: &Project) -> DesignSignals {
    let mut out = DesignSignals { sheets: project.sheets.len(), ..Default::default() };
    let mut files: BTreeMap<String, usize> = BTreeMap::new();
    let mut labels: BTreeMap<&str, (usize, BTreeSet<usize>)> = BTreeMap::new();
    for (si, sheet) in project.sheets.iter().enumerate() {
        for item in &sheet.items {
            match &item.kind {
                Kind::SheetSymbol(ss) => {
                    out.sheet_symbols += 1;
                    *files.entry(ss.file.to_ascii_lowercase()).or_default() += 1;
                }
                Kind::NetLabel(l) => {
                    out.net_labels += 1;
                    let entry = labels.entry(l.text.as_str()).or_default();
                    entry.0 += 1;
                    entry.1.insert(si);
                }
                _ => {}
            }
        }
    }
    out.repeated_sheet_files = files.values().filter(|&&n| n > 1).count();
    out.duplicate_label_names = labels.values().filter(|(n, _)| *n > 1).count();
    out.extra_duplicate_labels = labels.values().filter(|(n, _)| *n > 1).map(|(n, _)| *n - 1).sum();
    out.cross_sheet_duplicate_names = labels.values().filter(|(n, sheets)| *n > 1 && sheets.len() > 1).count();
    let design = coppercraft_connect::channels::expand(project);
    let repeated: BTreeSet<usize> = design
        .instances
        .iter()
        .filter(|i| design.instances.iter().filter(|j| j.sheet == i.sheet).count() > 1)
        .map(|i| i.sheet)
        .collect();
    out.repeated_sheet_uses = design.instances.iter().filter(|i| repeated.contains(&i.sheet)).count();
    let mut owners: BTreeMap<&str, BTreeSet<(usize, u64)>> = BTreeMap::new();
    let mut pin_owners: BTreeMap<(&str, &str), BTreeSet<(usize, u64)>> = BTreeMap::new();
    for (si, sheet) in design.project.sheets.iter().enumerate() {
        let repeated_here = design.instances.get(si).is_some_and(|i| repeated.contains(&i.sheet));
        for item in &sheet.items {
            let Kind::Component(c) = &item.kind else { continue };
            let owner = (si, item.id.0);
            if repeated_here {
                out.repeated_sheet_parts += 1;
            }
            owners.entry(c.designator.as_str()).or_default().insert(owner);
            for p in c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part) {
                if repeated_here {
                    out.repeated_sheet_pins += 1;
                }
                pin_owners.entry((c.designator.as_str(), p.number.as_str())).or_default().insert(owner);
            }
        }
    }
    out.shared_reference_parts = owners.values().filter(|o| o.len() > 1).count();
    out.shared_reference_pins = pin_owners.values().filter(|o| o.len() > 1).count();
    out
}

#[cfg(test)]
mod gap_tests {
    use super::*;
    use coppercraft_model::{Id, Param};
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::sch::{Component, Item, Label, Pin, PinType, Sheet, SheetSymbol, Symbol};

    fn nets(rows: &[(&str, &[&str])]) -> BTreeMap<String, Pins> {
        rows.iter()
            .map(|(name, pins)| {
                let pins: Pins = pins
                    .iter()
                    .map(|p| {
                        let (designator, pin) = p.split_once('.').expect("ref.pin");
                        (designator.to_string(), pin.to_string())
                    })
                    .collect();
                (name.to_string(), pins)
            })
            .collect()
    }

    #[test]
    fn gaps_separates_missing_subset_and_joined_groups() {
        let ours = nets(&[
            ("fx-a", &["R1.1", "R1.2"]),
            ("fx-b", &["R2.1", "R2.2"]),
            ("fx-c", &["R3.1", "R3.2"]),
            ("fx-d", &["R3.3"]),
            ("fx-e", &["R4.1", "R5.1"]),
        ]);
        let kicad = nets(&[
            ("ky-a", &["R1.1", "R1.2"]),
            ("ky-b", &["R3.1", "R3.2", "R3.3"]),
            ("ky-c", &["R4.1"]),
            ("ky-d", &["R5.1"]),
        ]);
        let g = gaps(&ours, &kicad);
        assert_eq!((g.only_ours, g.only_kicad), (3, 1), "{g}");
        assert_eq!((g.missing_groups, g.subset_groups, g.joined_groups, g.other_groups), (1, 1, 1, 0), "{g}");
        assert_eq!((g.absent_component_pins, g.absent_components), (2, 1), "{g}");
        assert_eq!((g.absent_pin_pins, g.renamed_reference_pins, g.renamed_references, g.renamed_reference_groups), (0, 0, 0, 0), "{g}");
        let text = g.to_string();
        for name in ["R1", "R2", "R3", "R4", "R5", "fx-", "ky-", "/"] {
            assert!(!text.contains(name), "{name}: {text}");
        }
    }

    #[test]
    fn gaps_separates_absent_parts_and_pins_from_renamed_references() {
        let ours = nets(&[
            ("fx-a", &["U1.1", "U1.2"]),
            ("fx-b", &["R7.1", "R7.2"]),
            ("fx-c", &["R8.1", "R8.2"]),
            ("fx-d", &["R9.1", "R9.3"]),
        ]);
        let kicad = nets(&[
            ("ky-a", &["U1.1", "U1.2"]),
            ("ky-b", &["U7.1", "U7.2"]),
            ("ky-c", &["R8.1"]),
        ]);
        let g = gaps(&ours, &kicad);
        assert_eq!((g.only_ours, g.only_kicad), (3, 1), "{g}");
        assert_eq!((g.missing_groups, g.subset_groups, g.joined_groups, g.other_groups), (3, 0, 0, 0), "{g}");
        assert_eq!((g.renamed_references, g.renamed_reference_groups), (1, 1), "{g}");
        assert_eq!((g.renamed_reference_pins, g.absent_pin_pins, g.absent_component_pins), (2, 1, 2), "{g}");
        assert_eq!((g.absent_components, g.only_ours_refs, g.only_kicad_refs), (1, 2, 1), "{g}");
        let text = g.to_string();
        for name in ["U1", "U7", "R7", "R8", "R9", "fx-", "ky-", "/"] {
            assert!(!text.contains(name), "{name}: {text}");
        }
    }

    #[test]
    fn signals_counts_hierarchy_and_duplicate_labels_without_names() {
        let sheet = |name: &str, items: Vec<(u64, Kind)>| -> coppercraft_model::Shared<Sheet> {
            let items: Vec<coppercraft_model::Shared<Item>> = items
                .into_iter()
                .map(|(id, kind)| Item { id: Id(id), origin: None, style: Default::default(), kind }.into())
                .collect();
            Sheet { name: name.into(), file: format!("{name}.SchDoc"), items, ..Default::default() }.into()
        };
        let label = |id: u64, text: &str| {
            (id, Kind::NetLabel(Label { at: Default::default(), text: text.into(), angle: 0.0, size: 0, font: Default::default(), justify: Default::default() }))
        };
        let symbol = |id: u64, name: &str, file: &str| (id, Kind::SheetSymbol(SheetSymbol { name: name.into(), file: file.into(), ..Default::default() }));
        let mut p = Project::new("demo");
        p.sheets.push(sheet("Top", vec![label(1, "Alpha"), label(2, "Beta"), symbol(3, "Child", "Child.SchDoc"), symbol(4, "Again", "Child.SchDoc")]));
        p.sheets.push(sheet("Child", vec![label(5, "Beta"), label(6, "Beta")]));
        let s = signals(&p);
        assert_eq!((s.sheets, s.sheet_symbols, s.repeated_sheet_files), (2, 2, 1), "{s}");
        assert_eq!((s.net_labels, s.duplicate_label_names, s.extra_duplicate_labels, s.cross_sheet_duplicate_names), (4, 1, 2, 1), "{s}");
        let text = s.to_string();
        for name in ["Alpha", "Beta", "Top", "Child", "Again", ".SchDoc", "/"] {
            assert!(!text.contains(name), "{name}: {text}");
        }
    }

    #[test]
    fn gaps_distinguishes_kicad_singletons_from_connected_overlap() {
        let ours = nets(&[("oa", &["R1.1", "R2.1"])]);
        let kicad = nets(&[("ka", &["R1.1"]), ("kb", &["R2.1"])]);
        let g = gaps(&ours, &kicad);
        assert_eq!((g.only_ours, g.only_kicad, g.joined_groups), (1, 0, 1), "{g}");
        assert_eq!((g.joined_singleton_groups, g.joined_overlap_groups, g.joined_shared_pins), (1, 0, 0), "{g}");
        assert_eq!((g.ours_shared_pins, g.kicad_shared_pins, g.ours_max_pin_nets, g.kicad_max_pin_nets), (0, 0, 1, 1), "{g}");
        let ours = nets(&[("oa", &["R1.1", "R2.1"])]);
        let kicad = nets(&[("ka", &["R1.1", "R1.2"]), ("kb", &["R2.1", "R2.2"])]);
        let g = gaps(&ours, &kicad);
        assert_eq!((g.joined_groups, g.joined_singleton_groups, g.joined_overlap_groups), (1, 0, 1), "{g}");
    }

    #[test]
    fn gaps_counts_shared_pins_and_their_overlap() {
        let ours = nets(&[("oa", &["R1.1", "R2.1"]), ("ob", &["R1.1", "R3.1"])]);
        let kicad = nets(&[("ka", &["R1.1", "R4.1"]), ("kb", &["R1.1", "R5.1"]), ("kc", &["R2.1"]), ("kd", &["R3.1"])]);
        let g = gaps(&ours, &kicad);
        assert_eq!((g.ours_shared_pins, g.ours_max_pin_nets, g.kicad_shared_pins, g.kicad_max_pin_nets), (1, 2, 1, 2), "{g}");
        assert_eq!((g.joined_groups, g.joined_overlap_groups, g.joined_singleton_groups), (2, 2, 0), "{g}");
        assert_eq!(g.joined_shared_pins, 2, "{g}");
        let text = g.to_string();
        for name in ["R1", "R2", "R3", "R4", "R5", "oa", "ka", "/"] {
            assert!(!text.contains(name), "{name}: {text}");
        }
    }

    #[test]
    fn gaps_with_repeated_counts_groups_and_pins_on_repeated_sheets() {
        let ours = nets(&[("oa", &["R1.1", "R2.1"])]);
        let kicad = nets(&[("ka", &["R1.1"]), ("kb", &["R2.1"]), ("kc", &["R1.3", "R1.4"])]);
        let repeated: BTreeSet<String> = ["R1".to_string()].into_iter().collect();
        let g = gaps_with_repeated(&ours, &kicad, &repeated);
        assert_eq!((g.only_ours, g.only_kicad), (1, 1), "{g}");
        assert_eq!((g.only_ours_repeated_groups, g.only_ours_repeated_pins), (1, 1), "{g}");
        assert_eq!((g.only_kicad_repeated_groups, g.only_kicad_repeated_pins), (1, 2), "{g}");
        let plain = gaps(&ours, &kicad);
        assert_eq!((plain.only_ours_repeated_groups, plain.only_kicad_repeated_groups), (0, 0), "{plain}");
    }

    #[test]
    fn signals_counts_repeated_parts_and_shared_references_without_names() {
        let pin = |number: &str| Pin {
            number: number.into(),
            name: "A".into(),
            at: Default::default(),
            length: 0,
            angle: 0.0,
            electrical: PinType::Passive,
            hidden: false,
            hide_number: false,
            hide_name: false,
            part: 0,
            number_size: 0,
            name_size: 0,
            hidden_net: None,
            no_connect: false,
            own_name: None,
        };
        let part = |id: u64, designator: &str, pins: &[&str]| {
            let symbol = Symbol { pins: pins.iter().map(|p| pin(p)).collect(), ..Default::default() };
            let c = Component {
                designator: designator.into(),
                part: 1,
                part_count: 1,
                placement: Default::default(),
                symbol,
                lib_ref: "X".into(),
                description: String::new(),
                params: vec![],
                footprints: vec![],
                unique_id: String::new(),
                shown: None,
                attrs: Default::default(),
            };
            (id, Kind::Component(c))
        };
        let sheet = |name: &str, items: Vec<(u64, Kind)>| -> coppercraft_model::Shared<Sheet> {
            let items: Vec<coppercraft_model::Shared<Item>> =
                items.into_iter().map(|(id, kind)| Item { id: Id(id), origin: None, style: Default::default(), kind }.into()).collect();
            Sheet { name: name.into(), file: format!("{name}.SchDoc"), items, ..Default::default() }.into()
        };
        let symbol = |id: u64, name: &str, file: &str| (id, Kind::SheetSymbol(SheetSymbol { name: name.into(), file: file.into(), ..Default::default() }));
        let mut p = Project::new("demo");
        p.sheets.push(sheet("Top", vec![symbol(1, "Left", "Ch.SchDoc"), symbol(2, "Right", "Ch.SchDoc"), part(3, "R9", &["1", "2"]), part(4, "R9", &["1"])]));
        p.sheets.push(sheet("Ch", vec![part(5, "R1", &["1", "2"])]));
        let s = signals(&p);
        assert_eq!((s.repeated_sheet_files, s.repeated_sheet_uses, s.repeated_sheet_parts, s.repeated_sheet_pins), (1, 2, 2, 4), "{s}");
        assert_eq!((s.shared_reference_parts, s.shared_reference_pins), (1, 1), "{s}");
        assert_eq!(repeated_designators(&p), BTreeSet::from(["R1.1".to_string(), "R1.2".to_string()]));
        let text = s.to_string();
        for name in ["R1", "R9", "Top", "Left", "Right", "Ch", ".SchDoc", "/"] {
            assert!(!text.contains(name), "{name}: {text}");
        }
    }

    fn split_pin(number: &str, at: Point, no_connect: bool) -> Pin {
        Pin {
            number: number.into(),
            name: number.into(),
            at,
            length: 0,
            angle: 0.0,
            electrical: PinType::Passive,
            hidden: false,
            hide_number: false,
            hide_name: false,
            part: 0,
            number_size: 0,
            name_size: 0,
            hidden_net: None,
            no_connect,
            own_name: None,
        }
    }

    fn split_part(id: u64, designator: &str, pins: Vec<Pin>) -> (u64, Kind) {
        let c = Component {
            designator: designator.into(),
            part: 1,
            part_count: 1,
            placement: Default::default(),
            symbol: Symbol { pins, ..Default::default() },
            lib_ref: "X".into(),
            description: String::new(),
            params: vec![],
            footprints: vec![],
            unique_id: String::new(),
            shown: None,
            attrs: Default::default(),
        };
        (id, Kind::Component(c))
    }

    fn split_sheet(items: Vec<(u64, Kind)>) -> coppercraft_model::Shared<Sheet> {
        let items: Vec<coppercraft_model::Shared<Item>> =
            items.into_iter().map(|(id, kind)| Item { id: Id(id), origin: None, style: Default::default(), kind }.into()).collect();
        Sheet { name: "S".into(), file: "S.SchDoc".into(), items, ..Default::default() }.into()
    }

    fn singleton_kicad(pins: &[(&str, &str)]) -> BTreeMap<String, Pins> {
        pins.iter().enumerate().map(|(i, (r, p))| (format!("k{i}"), Pins::from([(r.to_string(), p.to_string())]))).collect()
    }

    #[test]
    fn split_causes_separates_wire_port_from_endpoint_mismatch() {
        let wire_project = |end: Point| {
            let mut p = Project::new("demo");
            p.sheets.push(split_sheet(vec![
                split_part(1, "QZ1", vec![split_pin("1", pt(0, 0), false)]),
                split_part(2, "QZ2", vec![split_pin("1", pt(mm(10.0), mm(1.0)), false)]),
                (3, Kind::Wire { points: vec![pt(0, 0), end], style: Default::default() }),
            ]));
            p
        };
        let kicad = singleton_kicad(&[("QZ1", "1"), ("QZ2", "1")]);
        let p = wire_project(pt(mm(10.0), mm(1.0)));
        let s = split_causes(&p, &our_nets(&p), &kicad);
        assert_eq!((s.groups, s.wire_port, s.endpoint_mismatch, s.other), (1, 1, 0, 0), "{s}");
        let text = s.to_string();
        assert_eq!(text, "split singletons: 1 groups (endpoint mismatch 0, wire/port 1, name merge 0, bus 0, no-connect 0, other 0)");
        for name in ["QZ1", "QZ2"] {
            assert!(!text.contains(name), "{name}: {text}");
        }
        let p = wire_project(pt(mm(10.0), mm(1.0) - 10_000));
        let s = split_causes(&p, &our_nets(&p), &kicad);
        assert_eq!((s.groups, s.wire_port, s.endpoint_mismatch, s.other), (1, 0, 1, 0), "{s}");
        assert_eq!(s.to_string(), "split singletons: 1 groups (endpoint mismatch 1, wire/port 0, name merge 0, bus 0, no-connect 0, other 0)");
    }

    #[test]
    fn split_causes_reads_automatic_flat_ports_as_a_name_merge() {
        let port = |id: u64, at: Point, name: &str| (id, Kind::Port(coppercraft_model::sch::Port { at, name: name.into(), io: PortIo::Bidirectional, width: mm(10.0), height: mm(2.0), vertical: false, ..Default::default() }));
        let mut top = split_sheet(vec![
            split_part(1, "QZ1", vec![split_pin("1", pt(0, 0), false)]),
            port(2, pt(mm(20.0), 0), "PZ"),
            (3, Kind::SheetSymbol(SheetSymbol { at: pt(mm(60.0), mm(20.0)), size: pt(mm(20.0), mm(20.0)), name: "Child".into(), file: "C.SchDoc".into(), ..Default::default() })),
            (6, Kind::Wire { points: vec![pt(0, 0), pt(mm(20.0), 0)], style: Default::default() }),
        ]);
        top.name = "Top".into();
        let mut child = split_sheet(vec![
            split_part(4, "QZ2", vec![split_pin("1", pt(0, 0), false)]),
            port(5, pt(mm(20.0), 0), "PZ"),
            (7, Kind::Wire { points: vec![pt(0, 0), pt(mm(20.0), 0)], style: Default::default() }),
        ]);
        child.name = "Child".into();
        child.file = "C.SchDoc".into();
        let mut p = Project::new("demo");
        p.sheets.push(top);
        p.sheets.push(child);
        let kicad = singleton_kicad(&[("QZ1", "1"), ("QZ2", "1")]);
        let s = split_causes(&p, &our_nets(&p), &kicad);
        assert_eq!((s.groups, s.name_merge, s.wire_port, s.other), (1, 1, 0, 0), "{s}");
    }

    #[test]
    fn split_causes_separates_name_merge_and_no_connect() {
        let label = |id: u64, at: Point, text: &str| (id, Kind::NetLabel(Label { at, text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
        let mut named = Project::new("demo");
        named.sheets.push(split_sheet(vec![
            split_part(1, "R1", vec![split_pin("1", pt(0, 0), false)]),
            split_part(2, "R2", vec![split_pin("1", pt(mm(10.0), 0), false)]),
            (3, Kind::Wire { points: vec![pt(0, 0), pt(mm(1.0), 0)], style: Default::default() }),
            (4, Kind::Wire { points: vec![pt(mm(10.0), 0), pt(mm(11.0), 0)], style: Default::default() }),
            label(5, pt(mm(1.0), 0), "N"),
            label(6, pt(mm(11.0), 0), "N"),
        ]));
        let kicad = singleton_kicad(&[("R1", "1"), ("R2", "1")]);
        let s = split_causes(&named, &our_nets(&named), &kicad);
        assert_eq!((s.groups, s.name_merge, s.other), (1, 1, 0), "{s}");

        let mut marked = Project::new("demo");
        marked.sheets.push(split_sheet(vec![
            split_part(1, "R1", vec![split_pin("1", pt(0, 0), true)]),
            split_part(2, "R2", vec![split_pin("1", pt(mm(10.0), 0), false)]),
            (3, Kind::Wire { points: vec![pt(0, 0), pt(mm(10.0), 0)], style: Default::default() }),
        ]));
        let s = split_causes(&marked, &our_nets(&marked), &kicad);
        assert_eq!((s.groups, s.no_connect, s.other), (1, 1, 0), "{s}");
    }

    #[test]
    fn split_labels_classifies_source_kinds_sheets_hidden_power_and_mapping() {
        let port = |id: u64, at: Point, name: &str, io: PortIo| {
            (id, Kind::Port(coppercraft_model::sch::Port { at, name: name.into(), io, width: mm(10.0), height: mm(2.0), vertical: false, ..Default::default() }))
        };
        let label = |id: u64, at: Point, text: &str| {
            (id, Kind::NetLabel(Label { at, text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }))
        };
        let power = |id: u64, at: Point, net: &str| {
            (id, Kind::PowerPort(coppercraft_model::sch::PowerPort { at, net: net.into(), style: coppercraft_model::sch::PowerStyle::Bar, angle: 90.0, show_net: true, ..Default::default() }))
        };
        let hidden = |number: &str, name: &str, at: Point, electrical: PinType| Pin { name: name.into(), hidden: true, electrical, ..split_pin(number, at, false) };
        let wire = |id: u64, a: Point, b: Point| (id, Kind::Wire { points: vec![a, b], style: Default::default() });

        let mut top_a = split_sheet(vec![
            (1, Kind::SheetSymbol(SheetSymbol { at: pt(mm(150.0), mm(110.0)), size: pt(mm(30.0), mm(20.0)), name: "ChildQ".into(), file: "ChildQ.SchDoc".into(), ..Default::default() })),
            split_part(2, "QZ1", vec![split_pin("1", pt(0, 0), false)]),
            port(3, pt(mm(20.0), 0), "PAQ", PortIo::Bidirectional),
            wire(4, pt(0, 0), pt(mm(20.0), 0)),
            split_part(5, "QZ2", vec![split_pin("1", pt(0, mm(10.0)), false)]),
            port(6, pt(mm(20.0), mm(10.0)), "OBQ", PortIo::OffSheet),
            wire(7, pt(0, mm(10.0)), pt(mm(20.0), mm(10.0))),
            split_part(8, "QZ3", vec![split_pin("1", pt(0, mm(20.0)), false)]),
            wire(9, pt(0, mm(20.0)), pt(mm(20.0), mm(20.0))),
            power(10, pt(mm(20.0), mm(20.0)), "PCQ"),
            split_part(11, "QZ4", vec![split_pin("1", pt(0, mm(30.0)), false)]),
            wire(12, pt(0, mm(30.0)), pt(mm(20.0), mm(30.0))),
            label(13, pt(mm(20.0), mm(30.0)), "PDQ"),
            split_part(14, "QZ5", vec![split_pin("1", pt(0, mm(40.0)), false)]),
            wire(15, pt(0, mm(40.0)), pt(mm(20.0), mm(40.0))),
            label(16, pt(mm(20.0), mm(40.0)), "PDQ"),
            split_part(17, "QZ6", vec![hidden("1", "PEQ", pt(0, mm(50.0)), PinType::Passive)]),
        ]);
        top_a.name = "TopQ".into();
        top_a.file = "TopQ.SchDoc".into();
        let mut child_a = split_sheet(vec![
            split_part(21, "QZ8", vec![split_pin("1", pt(0, 0), false)]),
            port(22, pt(mm(20.0), 0), "PAQ", PortIo::Bidirectional),
            wire(23, pt(0, 0), pt(mm(20.0), 0)),
            split_part(24, "QZ9", vec![split_pin("1", pt(0, mm(10.0)), false)]),
            port(25, pt(mm(20.0), mm(10.0)), "OBQ", PortIo::OffSheet),
            wire(26, pt(0, mm(10.0)), pt(mm(20.0), mm(10.0))),
            split_part(27, "QZ10", vec![split_pin("1", pt(0, mm(20.0)), false)]),
            wire(28, pt(0, mm(20.0)), pt(mm(20.0), mm(20.0))),
            power(29, pt(mm(20.0), mm(20.0)), "PCQ"),
            split_part(30, "QZ7", vec![hidden("1", "PEQ", pt(0, mm(50.0)), PinType::Passive)]),
        ]);
        child_a.name = "ChildQ".into();
        child_a.file = "ChildQ.SchDoc".into();
        let mut a = Project::new("fixture");
        a.sheets.push(top_a);
        a.sheets.push(child_a);
        let kicad_a = singleton_kicad(&[
            ("QZ1", "1"), ("QZ8", "1"),
            ("QZ2", "1"), ("QZ9", "1"),
            ("QZ3", "1"), ("QZ10", "1"),
            ("QZ4", "1"), ("QZ5", "1"),
            ("QZ6", "1"), ("QZ7", "1"),
        ]);
        let labels_a = split_labels(&a, &our_nets(&a), &kicad_a);
        assert_eq!(labels_a.groups, 5, "{labels_a}");
        assert_eq!(
            labels_a.to_string(),
            "split labels: 5 groups (source net label 1, port 1, off-sheet port 1, power port 1, sheet entry 0; same sheet 1, cross sheet 4; hidden pins 1, power 1; mapping local label 1, global label 2, hierarchical label 0, power symbol 1, local power 0, sheet pin 0, hidden pin 1, none 0)"
        );

        let mut top_b = split_sheet(vec![
            (1, Kind::SheetSymbol(SheetSymbol { at: pt(mm(150.0), mm(110.0)), size: pt(mm(30.0), mm(20.0)), name: "ChildR".into(), file: "ChildR.SchDoc".into(), entries: vec![coppercraft_model::sch::SheetEntry { name: "SIGQ".into(), side: coppercraft_model::sch::Side::Left, offset: mm(10.0), io: PortIo::Bidirectional, ..Default::default() }], ..Default::default() })),
            split_part(2, "TQ1", vec![split_pin("1", pt(mm(105.08), mm(100.0)), false)]),
            wire(3, pt(mm(105.08), mm(100.0)), pt(mm(160.0), mm(100.0))),
            split_part(4, "TQ2", vec![split_pin("1", pt(0, mm(40.0)), false)]),
            split_part(5, "TQ3", vec![split_pin("1", pt(mm(10.0), mm(40.0)), false)]),
            wire(6, pt(0, mm(40.0)), pt(mm(10.0), mm(40.0))),
            power(7, pt(mm(5.0), mm(40.0)), "PWRQ"),
        ]);
        top_b.name = "TopR".into();
        top_b.file = "TopR.SchDoc".into();
        let mut child_b = split_sheet(vec![
            split_part(21, "CQ1", vec![split_pin("1", pt(mm(80.0), mm(100.0)), false)]),
            port(22, pt(mm(60.0), mm(100.0)), "SIGQ", PortIo::Bidirectional),
            wire(23, pt(mm(70.0), mm(100.0)), pt(mm(80.0), mm(100.0))),
        ]);
        child_b.name = "ChildR".into();
        child_b.file = "ChildR.SchDoc".into();
        let mut b = Project::new("fixture");
        b.sheets.push(top_b);
        b.sheets.push(child_b);
        b.params.push(Param { name: coppercraft_connect::SCOPE_PARAM.into(), value: "Strict Hierarchical".into() });
        let kicad_b = singleton_kicad(&[("TQ1", "1"), ("CQ1", "1"), ("TQ2", "1"), ("TQ3", "1")]);
        let labels_b = split_labels(&b, &our_nets(&b), &kicad_b);
        assert_eq!(labels_b.groups, 2, "{labels_b}");
        assert_eq!(
            labels_b.to_string(),
            "split labels: 2 groups (source net label 0, port 1, off-sheet port 0, power port 1, sheet entry 1; same sheet 1, cross sheet 1; hidden pins 0, power 1; mapping local label 0, global label 0, hierarchical label 1, power symbol 0, local power 1, sheet pin 1, hidden pin 0, none 0)"
        );
        for text in [&labels_a.to_string(), &labels_b.to_string()] {
            for name in ["QZ", "TQ", "CQ", "PAQ", "OBQ", "PCQ", "PDQ", "PEQ", "SIGQ", "PWRQ", "TopQ", "ChildQ", "TopR", "ChildR"] {
                assert!(!text.contains(name), "{name} leaked in {text}");
            }
        }
    }
}
