#![allow(dead_code)]
//! The nets of a schematic, ours beside KiCad's.

use crate::common::netlist;
use coppercraft_model::Project;
use coppercraft_model::sch::Kind;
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
}

impl fmt::Display for GapSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "gaps: only ours {} (missing {}: absent component pins {} across {} parts, absent pin pins {}, renamed reference pins {} across {} renamed parts in {} groups; subset {}; joined {}; other {}), only KiCad {}; refs ours {}, KiCad {}, only ours {}, only KiCad {}",
            self.only_ours,
            self.missing_groups,
            self.absent_component_pins,
            self.absent_components,
            self.absent_pin_pins,
            self.renamed_reference_pins,
            self.renamed_references,
            self.renamed_reference_groups,
            self.subset_groups,
            self.joined_groups,
            self.other_groups,
            self.only_kicad,
            self.ours_refs,
            self.kicad_refs,
            self.only_ours_refs,
            self.only_kicad_refs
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

/// Classify the connected groups of `ours` that are not exactly in `kicad`, relative to every net
/// of KiCad (including one-pin nets), and count missing references and pins by kind.
pub fn gaps(ours: &BTreeMap<String, Pins>, kicad: &BTreeMap<String, Pins>) -> GapSummary {
    let ours_groups = connected(ours);
    let kicad_groups = connected(kicad);
    let mut out = GapSummary {
        only_ours: ours_groups.difference(&kicad_groups).count(),
        only_kicad: kicad_groups.difference(&ours_groups).count(),
        ..Default::default()
    };
    let kicad_pins: BTreeSet<(String, String)> = kicad.values().flatten().filter(|p| !p.0.starts_with('#')).cloned().collect();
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
            n if n > 1 => out.joined_groups += 1,
            _ => out.other_groups += 1,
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
    pub net_labels: usize,
    pub duplicate_label_names: usize,
    pub extra_duplicate_labels: usize,
    pub cross_sheet_duplicate_names: usize,
}

impl fmt::Display for DesignSignals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "design: sheets {}, sheet symbols {}, repeated sheet files {}, net labels {}, duplicate label names {} (extra {}, across sheets {})",
            self.sheets,
            self.sheet_symbols,
            self.repeated_sheet_files,
            self.net_labels,
            self.duplicate_label_names,
            self.extra_duplicate_labels,
            self.cross_sheet_duplicate_names
        )
    }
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
    out
}

#[cfg(test)]
mod gap_tests {
    use super::*;
    use coppercraft_model::Id;
    use coppercraft_model::sch::{Item, Label, Sheet, SheetSymbol};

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
}
