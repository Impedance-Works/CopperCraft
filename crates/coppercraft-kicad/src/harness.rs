//! KiCad has no signal harness. A net that only a harness joins gets a global label of its name
//! where each harness connector entry is wired. Where a sheet is used more than once and its
//! uses have different nets there, the label is a variable, and the sheet symbol that tells one
//! use from the others carries a field with that use's name (or its channel ending, `.2`).

use crate::labels::{as_drawn, escaped};
use coppercraft_connect::channels::Design;
use coppercraft_connect::{Netlist, PinRef, entry_point, hierarchical, netlist_of};
use coppercraft_model::contact::{ROUNDING, harness_entry_point, harness_entry_side};
use coppercraft_model::geom::{Point, distance_to_segment};
use coppercraft_model::sch::{Kind, Side};
use coppercraft_model::{Id, Project};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The sheet symbol field that holds a channel's ending.
const CHANNEL: &str = "Channel";

/// A sheet symbol as written: its drawn sheet, its item's id, and which of its copies.
type Symbol = (usize, Id, usize);

#[derive(Debug, Default)]
pub struct Bridges {
    /// The global labels of each drawn sheet: place, angle and text.
    pub labels: HashMap<usize, Vec<(Point, f64, String)>>,
    /// The hidden fields of the sheet symbols.
    pub fields: HashMap<Symbol, Vec<(String, String)>>,
    /// The nets that only harnesses join, by our name.
    pub nets: BTreeSet<String>,
}

fn has_harness(project: &Project) -> bool {
    project.sheets.iter().any(|s| s.items.iter().any(|i| matches!(i.kind, Kind::HarnessConnector(_) | Kind::SignalHarness { .. })))
}

pub(crate) fn pin_nets(nl: &Netlist) -> HashMap<&PinRef, &str> {
    nl.nets.iter().flat_map(|n| n.pins.iter().map(|p| (p, n.name.as_str()))).collect()
}

/// The nets that fall into pieces without the harnesses.
fn split(design: &Design, ours: &Netlist) -> BTreeSet<String> {
    let mut p = design.project.clone().into_owned();
    for s in &mut p.sheets {
        for i in &mut s.items {
            match &mut i.kind {
                Kind::HarnessConnector(c) => c.entries.clear(),
                Kind::SignalHarness { points, name } => (*points, *name) = Default::default(),
                _ => {}
            }
        }
    }
    let without = netlist_of(&Design { project: Cow::Owned(p), instances: design.instances.clone(), issues: vec![], repeats: design.repeats.clone(), drawn: design.drawn.clone() });
    let left = pin_nets(&without);
    let pieces = |n: &coppercraft_connect::Net| n.pins.iter().map(|p| left.get(p).copied().ok_or(p)).collect::<BTreeSet<_>>().len();
    ours.nets.iter().filter(|n| pieces(n) > 1).map(|n| n.name.clone()).collect()
}

/// The net at `q` of compiled sheet `k`, by whatever is there.
fn net_at<'a>(design: &Design, ours: &'a Netlist, pins: &HashMap<&PinRef, &'a str>, k: usize, q: Point) -> Option<&'a str> {
    let near = |p: Point| p.distance(q) <= ROUNDING;
    let item = |id| ours.items.get(&(k, id)).map(String::as_str);
    design.project.sheets[k].items.iter().find_map(|i| match &i.kind {
        Kind::Wire { points, .. } if points.windows(2).any(|w| distance_to_segment(q, w[0], w[1]) <= ROUNDING) => item(i.id),
        Kind::NetLabel(l) if near(l.at) => item(i.id),
        Kind::PowerPort(p) if near(p.at) => item(i.id),
        Kind::Component(c) => {
            let pin = c.symbol.pins.iter().find(|p| (p.part == 0 || p.part == c.part) && near(c.placement.apply(p.hot())))?;
            pins.get(&PinRef { designator: c.designator.clone(), pin: pin.number.clone() }).copied()
        }
        Kind::SheetSymbol(ss) => {
            let e = ss.entries.iter().position(|e| near(entry_point(ss, e)))?;
            ours.entries.get(&(k, i.id, e))?.1.as_deref()
        }
        _ => None,
    })
}

/// One label text for the net names that the uses of a sheet have at one place, when they agree
/// or differ only in their channel endings.
fn shared_text(names: &[(&str, &str)]) -> Option<String> {
    let (first, suffix) = *names.first()?;
    if names.iter().all(|n| n.0 == first) {
        return Some(escaped(first));
    }
    if suffix.is_empty() {
        return None;
    }
    first.match_indices(suffix).find_map(|(at, _)| {
        let (head, tail) = (&first[..at], &first[at + suffix.len()..]);
        // KiCad reads `\${` as those characters, not as a variable.
        let fits = !head.ends_with('\\') && names.iter().all(|(n, s)| !s.is_empty() && *n == format!("{head}{s}{tail}"));
        fits.then(|| format!("{}${{{CHANNEL}}}{}", escaped(head), escaped(tail)))
    })
}

/// The sheet symbols above each compiled sheet, nearest first.
fn above(design: &Design) -> Vec<Vec<Symbol>> {
    let mut parent: HashMap<usize, (usize, Symbol)> = HashMap::new();
    for (k, sheet) in design.project.sheets.iter().enumerate() {
        let mut copies: HashMap<Id, usize> = HashMap::new();
        for i in &sheet.items {
            let Kind::SheetSymbol(ss) = &i.kind else { continue };
            let m = copies.entry(i.id).or_default();
            if let Some(c) = coppercraft_connect::child_sheet(&design.project, ss).filter(|&c| c != k) {
                parent.entry(c).or_insert((k, (design.instances[k].sheet, i.id, *m)));
            }
            *m += 1;
        }
    }
    let chain = |mut k: usize| {
        let mut out = vec![];
        while let Some(&(p, symbol)) = parent.get(&k).filter(|_| out.len() < parent.len()) {
            out.push(symbol);
            k = p;
        }
        out
    };
    (0..design.project.sheets.len()).map(chain).collect()
}

/// Put field `name` where each use of a sheet finds its own value: on the nearest symbol above it
/// that no use with another value is below. None when some use has no such symbol.
fn place(fields: &mut HashMap<Symbol, Vec<(String, String)>>, above: &[Vec<Symbol>], name: &str, values: &[(usize, String)]) -> Option<()> {
    let own = |k: usize, value: &str| above[k].iter().find(|s| values.iter().all(|(u, v)| v == value || !above[*u].contains(s)));
    let found: Vec<_> = values.iter().map(|(k, v)| Some((*own(*k, v)?, v))).collect::<Option<_>>()?;
    for (symbol, value) in found {
        let on = fields.entry(symbol).or_default();
        if !on.iter().any(|f| f.0 == name) {
            on.push((name.into(), value.clone()));
        }
    }
    Some(())
}

/// The names typed as labels that are not on the net of that name, though a net has it: an
/// automatic name that someone has also typed. A global label of it would join the two.
fn taken<'a>(design: &'a Design, ours: &Netlist) -> BTreeSet<&'a str> {
    let mut typed: BTreeMap<&str, bool> = BTreeMap::new();
    for (k, sheet) in design.project.sheets.iter().enumerate() {
        for i in &sheet.items {
            if let Kind::NetLabel(l) = &i.kind {
                *typed.entry(&l.text).or_default() |= ours.items.get(&(k, i.id)).is_some_and(|net| *net == l.text);
            }
        }
    }
    let nets = |name: &str| ours.nets.iter().filter(|n| n.name == name).count();
    typed.into_iter().filter(|&(name, own)| nets(name) > usize::from(own)).map(|t| t.0).collect()
}

/// The labels that join in KiCad what only harnesses join here.
pub fn bridges(design: &Design, ours: &Netlist, drawn: &Project) -> Bridges {
    let mut out = Bridges::default();
    if !has_harness(drawn) {
        return out;
    }
    out.nets = split(design, ours);
    let taken = taken(design, ours);
    let free = |n: &str| if taken.contains(n) { format!("{n}_harness") } else { n.to_string() };
    let (pins, above) = (pin_nets(ours), above(design));
    let hz = (!out.nets.is_empty()).then(|| coppercraft_connect::harness::analyse(&design.project, hierarchical(&design.project)));
    // The variable of each list of names, so entries with the same nets share one.
    let mut variables: HashMap<Vec<(usize, String)>, String> = HashMap::new();
    for (si, sheet) in drawn.sheets.iter().enumerate() {
        let uses: Vec<usize> = design.uses(si).collect();
        for item in &sheet.items {
            let Kind::HarnessConnector(c) = &item.kind else { continue };
            let angle = match harness_entry_side(c) {
                Side::Left => 0.0,
                Side::Right => 180.0,
                Side::Top => 270.0,
                Side::Bottom => 90.0,
            };
            for e in &c.entries {
                let q = harness_entry_point(c, e);
                let found: Vec<Option<&str>> = uses.iter().map(|&k| net_at(design, ours, &pins, k, q)).collect();
                if !found.iter().flatten().any(|n| out.nets.contains(*n)) {
                    continue;
                }
                let written: Vec<Option<String>> = found.iter().map(|n| n.map(free)).collect();
                let names: Vec<(&str, &str)> = uses.iter().zip(&written).filter_map(|(&k, n)| Some((n.as_deref()?, design.instances[k].suffix.as_str()))).collect();
                let endings: Vec<(usize, String)> = uses.iter().map(|&k| (k, design.instances[k].suffix.clone())).collect();
                let by_ending = shared_text(&names).filter(|t| names.len() == uses.len() && (!t.contains("${") || place(&mut out.fields, &above, CHANNEL, &endings).is_some()));
                let text = by_ending.or_else(|| {
                    // A use with nothing there gets a name of its own.
                    let values: Vec<(usize, String)> = uses.iter().zip(&written).map(|(&k, n)| (k, n.clone().unwrap_or_else(|| format!("unused-{si}-{}-{k}", e.name)))).collect();
                    let next = format!("Net{}", variables.len() + 1);
                    let name = variables.entry(values.clone()).or_insert(next).clone();
                    place(&mut out.fields, &above, &name, &values).map(|()| format!("${{{name}}}"))
                });
                if let Some(text) = text {
                    out.labels.entry(si).or_default().push((q, angle, text));
                }
            }
        }
        let Some(hz) = &hz else { continue };
        for item in &sheet.items {
            let Kind::NetLabel(l) = &item.kind else { continue };
            let found: Vec<Option<&str>> = uses.iter().map(|&k| {
                let ii = design.project.sheets[k].items.iter().position(|i| i.id == item.id)?;
                if !hz.signal_of.contains_key(&(k, ii)) {
                    return None;
                }
                ours.items.get(&(k, item.id)).map(String::as_str)
            }).collect();
            if !found.iter().flatten().any(|n| out.nets.contains(*n)) {
                continue;
            }
            let written: Vec<Option<String>> = found.iter().map(|n| n.map(free)).collect();
            let names: Vec<(&str, &str)> = uses.iter().zip(&written).filter_map(|(&k, n)| Some((n.as_deref()?, design.instances[k].suffix.as_str()))).collect();
            let endings: Vec<(usize, String)> = uses.iter().map(|&k| (k, design.instances[k].suffix.clone())).collect();
            let by_ending = shared_text(&names).filter(|t| names.len() == uses.len() && (!t.contains("${") || place(&mut out.fields, &above, CHANNEL, &endings).is_some()));
            let text = by_ending.or_else(|| {
                let values: Vec<(usize, String)> = uses.iter().zip(&written).map(|(&k, n)| (k, n.clone().unwrap_or_else(|| format!("unused-{si}-{}-{k}", l.text)))).collect();
                let next = format!("Net{}", variables.len() + 1);
                let name = variables.entry(values.clone()).or_insert(next).clone();
                place(&mut out.fields, &above, &name, &values).map(|()| format!("${{{name}}}"))
            });
            let Some(text) = text else { continue };
            if !text.contains("${") && text == escaped(&l.text) {
                continue;
            }
            out.labels.entry(si).or_default().push((l.at, as_drawn(l, false).angle, text));
        }
    }
    out
}

/// The nets of `bridges` that KiCad still has in pieces, in the netlist `written` of our sheets,
/// each with a pin of each piece.
pub fn left_apart(bridges: &Bridges, ours: &Netlist, written: &Netlist, kicad: &HashMap<String, String>) -> Vec<String> {
    let mut at: HashMap<&PinRef, BTreeSet<&str>> = HashMap::new();
    written.nets.iter().for_each(|n| n.pins.iter().for_each(|p| { at.entry(p).or_default().insert(&n.name); }));
    let pin_name = |p: &PinRef| format!("{}.{}", p.designator, p.pin);
    let apart = |n: &coppercraft_connect::Net| {
        let mut parts: BTreeMap<Result<&str, &PinRef>, &PinRef> = BTreeMap::new();
        for p in &n.pins {
            match at.get(p) {
                // Parts not yet numbered share a designator, which says nothing here.
                Some(on) if on.len() > 1 => {}
                on => {
                    parts.entry(on.and_then(|o| o.first().copied()).ok_or(p)).or_insert(p);
                }
            }
        }
        let name = kicad.get(&n.name).unwrap_or(&n.name);
        (parts.len() > 1).then(|| format!("{name} ({})", parts.into_values().map(pin_name).collect::<Vec<_>>().join(" to ")))
    };
    ours.nets.iter().filter(|n| bridges.nets.contains(&n.name)).filter_map(apart).collect()
}
