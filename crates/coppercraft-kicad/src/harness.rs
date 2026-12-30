//! KiCad has no signal harness. A net that only a harness joins gets a global label of its name
//! where each harness connector entry is wired. Where a sheet is used more than once and its
//! uses have different nets there, the label is a variable, and the sheet symbol that tells one
//! use from the others carries a field with that use's name (or its channel ending, `.2`).

use crate::labels::{as_drawn, escaped};
use crate::util::Unique;
use coppercraft_connect::channels::{Design, Instance};
use coppercraft_connect::{Netlist, PinRef, entry_point, hierarchical, netlist_of};
use coppercraft_model::contact::{ROUNDING, harness_entry_point, harness_entry_side};
use coppercraft_model::geom::{Point, distance_to_segment};
use coppercraft_model::sch::{Kind, PinType, Side};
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
fn shared_text(names: &[(&str, &str)], channel: &str) -> Option<String> {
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
        fits.then(|| format!("{}${{{channel}}}{}", escaped(head), escaped(tail)))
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
/// that no use with another value is below. None when some use has no such symbol or a symbol
/// already has another value under that field name.
fn place(fields: &mut HashMap<Symbol, Vec<(String, String)>>, above: &[Vec<Symbol>], name: &str, values: &[(usize, String)]) -> Option<()> {
    let own = |k: usize, value: &str| above[k].iter().find(|s| values.iter().all(|(u, v)| v == value || !above[*u].contains(s)));
    let found: Vec<_> = values.iter().map(|(k, v)| Some((*own(*k, v)?, v))).collect::<Option<_>>()?;
    for (symbol, value) in &found {
        if let Some((_, held)) = fields.get(symbol).and_then(|on| on.iter().find(|f| f.0 == name)) {
            if held.as_str() != value.as_str() {
                return None;
            }
        }
    }
    for (symbol, value) in found {
        let on = fields.entry(symbol).or_default();
        if !on.iter().any(|f| f.0 == name) {
            on.push((name.into(), value.clone()));
        }
    }
    Some(())
}

/// Names for the global labels that join harness nets. A net keeps its own name when no other net
/// or typed name has that name as KiCad writes it; else it gets its name with `_harness` after it.
/// Every label is shared by all entries on its net and takes no existing net, typed name or other
/// label after KiCad's escaping.
struct Free {
    claims: HashMap<String, BTreeSet<Option<String>>>,
    names: Unique,
    labels: BTreeMap<String, String>,
    next_variable: usize,
}

/// Claim a final escaped name for `net`, or for no net when it is on none.
fn claim(claims: &mut HashMap<String, BTreeSet<Option<String>>>, names: &mut Unique, name: &str, net: Option<&str>) {
    let name = escaped(name);
    names.reserve(&name);
    claims.entry(name).or_default().insert(net.map(str::to_string));
}

/// Note a typed name and the net it is on.
fn note(claims: &mut HashMap<String, BTreeSet<Option<String>>>, names: &mut Unique, name: &str, net: Option<&str>) {
    claim(claims, names, name, net);
    for member in coppercraft_connect::expand(name) {
        claim(claims, names, &member, net);
    }
}

impl Free {
    fn new(design: &Design, ours: &Netlist) -> Free {
        let pins = pin_nets(ours);
        let mut claims = HashMap::new();
        let mut names = Unique::default();
        for net in &ours.nets {
            claim(&mut claims, &mut names, &net.name, Some(&net.name));
        }
        for p in &design.project.params {
            names.reserve(&p.name);
        }
        for (k, sheet) in design.project.sheets.iter().enumerate() {
            for p in &sheet.params {
                names.reserve(&p.name);
            }
            for i in &sheet.items {
                match &i.kind {
                    Kind::NetLabel(l) => note(&mut claims, &mut names, &l.text, ours.items.get(&(k, i.id)).map(String::as_str)),
                    Kind::Port(p) => note(&mut claims, &mut names, &p.name, ours.items.get(&(k, i.id)).map(String::as_str)),
                    Kind::PowerPort(p) => note(&mut claims, &mut names, &p.net, ours.items.get(&(k, i.id)).map(String::as_str)),
                    Kind::SheetSymbol(ss) => {
                        for (e, entry) in ss.entries.iter().enumerate() {
                            note(&mut claims, &mut names, &entry.name, ours.entries.get(&(k, i.id, e)).and_then(|x| x.1.as_deref()));
                        }
                    }
                    Kind::Component(c) => {
                        for p in c.symbol.pins.iter().filter(|p| (p.part == 0 || p.part == c.part) && p.hidden && p.electrical == PinType::Power) {
                            let net = pins.get(&PinRef { designator: c.designator.clone(), pin: p.number.clone() }).copied();
                            note(&mut claims, &mut names, &p.name, net);
                        }
                    }
                    _ => {}
                }
            }
        }
        Free { claims, names, labels: BTreeMap::new(), next_variable: 0 }
    }

    /// Whether `net` can use its own name: no other net or typed name has it as KiCad writes it.
    fn own(&self, net: &str) -> bool {
        self.claims.get(&escaped(net)).is_none_or(|nets| nets.iter().all(|n| n.as_deref() == Some(net)))
    }

    /// `base`, or `base_2`, `base_3`, ... when taken, as KiCad writes each.
    fn fresh(&mut self, base: &str) -> String {
        let mut name = base.to_string();
        let mut n = 2;
        loop {
            let final_name = escaped(&name);
            if !self.names.contains(&final_name) {
                self.names.reserve(&final_name);
                return name;
            }
            name = format!("{base}_{n}");
            n += 1;
        }
    }

    /// The label of net `net`, one for all its entries.
    fn label(&mut self, net: &str) -> String {
        if let Some(name) = self.labels.get(net) {
            return name.clone();
        }
        let name = if self.own(net) {
            net.to_string()
        } else {
            self.fresh(&format!("{net}_harness"))
        };
        self.names.reserve(&escaped(&name));
        self.claims.entry(escaped(&name)).or_default().insert(Some(net.to_string()));
        self.labels.insert(net.to_string(), name.clone());
        name
    }

    /// A variable name no net, typed name or label has.
    fn variable(&mut self) -> String {
        loop {
            self.next_variable += 1;
            let name = format!("Net{}", self.next_variable);
            let text = format!("${{{name}}}");
            if !self.names.contains(&name) && !self.names.contains(&text) {
                self.names.reserve(&name);
                self.names.reserve(&text);
                return name;
            }
        }
    }
}

/// How one place of a sheet is labelled in KiCad: by its net name, by its channel ending, or by a
/// variable with one field name of its own on the sheet symbols above.
struct Naming<'a> {
    instances: &'a [Instance],
    split: BTreeSet<String>,
    free: Free,
    above: Vec<Vec<Symbol>>,
    variables: HashMap<Vec<(usize, String)>, String>,
    channels: HashMap<Vec<(usize, String)>, String>,
}

impl<'a> Naming<'a> {
    fn new(design: &'a Design, ours: &Netlist, split: BTreeSet<String>) -> Naming<'a> {
        Naming { instances: &design.instances, split, free: Free::new(design, ours), above: above(design), variables: HashMap::new(), channels: HashMap::new() }
    }

    fn text(&mut self, uses: &[usize], found: &[Option<&str>], fields: &mut HashMap<Symbol, Vec<(String, String)>>, unused: impl Fn(usize) -> String) -> Option<String> {
        if !found.iter().flatten().any(|n| self.split.contains(*n)) {
            return None;
        }
        let written: Vec<Option<String>> = found.iter().map(|n| n.map(|n| self.free.label(n))).collect();
        let names: Vec<(&str, &str)> = uses.iter().zip(&written).filter_map(|(&k, n)| Some((n.as_deref()?, self.instances[k].suffix.as_str()))).collect();
        let endings: Vec<(usize, String)> = uses.iter().map(|&k| (k, self.instances[k].suffix.clone())).collect();
        let by_ending = if names.len() == uses.len() {
            if let Some(field) = self.channels.get(&endings).cloned() {
                shared_text(&names, &field).filter(|t| !t.contains("${") || place(fields, &self.above, &field, &endings).is_some())
            } else {
                match shared_text(&names, CHANNEL) {
                    Some(t) if !t.contains("${") => Some(t),
                    Some(_) => {
                        let field = self.free.fresh(CHANNEL);
                        let text = shared_text(&names, &field);
                        if place(fields, &self.above, &field, &endings).is_some() {
                            self.channels.insert(endings.clone(), field);
                            text
                        } else {
                            None
                        }
                    }
                    None => None,
                }
            }
        } else {
            None
        };
        by_ending.or_else(|| {
            // A use with nothing there gets a name of its own.
            let values: Vec<(usize, String)> = uses.iter().zip(&written).map(|(&k, n)| (k, n.clone().unwrap_or_else(|| self.free.fresh(&unused(k))))).collect();
            let name = match self.variables.get(&values) {
                Some(name) => name.clone(),
                None => {
                    let name = self.free.variable();
                    self.variables.insert(values.clone(), name.clone());
                    name
                }
            };
            place(fields, &self.above, &name, &values).map(|()| format!("${{{name}}}"))
        })
    }
}

/// The labels that join in KiCad what only harnesses join here.
pub fn bridges(design: &Design, ours: &Netlist, drawn: &Project) -> Bridges {
    let mut out = Bridges::default();
    if !has_harness(drawn) {
        return out;
    }
    let split = split(design, ours);
    let hz = (!split.is_empty()).then(|| coppercraft_connect::harness::analyse(&design.project, hierarchical(&design.project)));
    let pins = pin_nets(ours);
    let mut naming = Naming::new(design, ours, split);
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
                if let Some(text) = naming.text(&uses, &found, &mut out.fields, |k| format!("unused-{si}-{}-{k}", e.name)) {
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
            if let Some(text) = naming.text(&uses, &found, &mut out.fields, |k| format!("unused-{si}-{}-{k}", l.text)) {
                out.labels.entry(si).or_default().push((l.at, as_drawn(l, false).angle, text));
            }
        }
    }
    out.nets = naming.split;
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
