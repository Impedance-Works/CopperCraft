//! Buses on ports and sheet entries: which nets the members of `D[0..7]` are on a sheet.
//!
//! The bus drawn on the port or entry says it, not the name. Altium Designer 25.8 joins members by
//! their place in the ranges, first to first, whatever the names and numbers, and follows every net
//! label of the bus (`tests/bus_entries` of coppercraft-altium-import). Sheets from Altium get that.
//! In a project made here, ranges of one name join by number, and others by place. What joins nothing
//! is said, and so is a join that shorts nets of one bus. Ranges that would short another name's nets
//! by place are left apart in a project made here ([`Bus::clash`]).

use crate::spelling::{fold, same};
use crate::{MAX_BUS, Strength, Uf, at_mm, bus_range, expand};
use coppercraft_model::contact::Lines;
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{Kind, Sheet};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// How a message says that nets join by their place in the two ranges.
pub const BY_PLACE: &str = "in the order of the ranges, not by number";
/// How a message says that nets of one bus are joined to each other.
pub const SHORTED: &str = "are shorted together";

/// How a message says that a port or sheet entry was not joined to others of its bus.
pub const LEFT_APART: &str = "is left apart from";

/// A port or sheet entry with a range name, of no more nets than are listed.
pub(crate) struct End<'a> {
    pub node: usize,
    pub at: Point,
    pub name: &'a str,
    what: &'static str,
    /// It, where it is and the sheet it opens, for messages.
    pub says: String,
}

/// A bus and what is on it.
#[derive(Default)]
struct Bus<'a> {
    /// The range names of its net labels, each once.
    labels: Vec<&'a str>,
    ends: Vec<End<'a>>,
    /// The net labels of the wires that enter it, each once.
    wires: Vec<&'a str>,
    /// It is on a harness entry too, which [`crate::harness_bus`] joins by the names on the sheet.
    harness: bool,
}

/// What a member of an end joins.
#[derive(Clone, PartialEq)]
pub(crate) enum To {
    /// A net label of the sheet.
    Label(String),
    /// A member of another end: its node, and the place in its range.
    Member(usize, usize),
}

/// Something to say of an end.
pub(crate) struct Note {
    pub at: Point,
    /// The port or entry.
    pub node: usize,
    pub message: String,
    /// The ends' members this note says are shorted: `(node, place in its range)`.
    pub shorted: Vec<(usize, usize)>,
}

#[derive(Default)]
pub(crate) struct Joined<'a> {
    /// What each member (an end's node, the place in its range) joins.
    pub joins: Vec<((usize, usize), To)>,
    pub notes: Vec<Note>,
    /// Where Altium makes other nets of a project made here.
    pub differs: Vec<String>,
    pub ends: Vec<End<'a>>,
}

/// The members of `a` and `b` that are one net, by their places in the two ranges: first to first
/// with `place` or when the names differ, else by number.
fn pairs(a: &str, b: &str, place: bool) -> Vec<(usize, usize)> {
    let range = |n| bus_range(n).filter(|r| r.1.abs_diff(r.2) < MAX_BUS);
    let (Some(x), Some(y)) = (range(a), range(b)) else { return vec![] };
    let last = |r: (&str, i64, i64, &str)| r.1.abs_diff(r.2) as usize;
    if place || !one_name(a, b) {
        return (0..=last(x).min(last(y))).map(|i| (i, i)).collect();
    }
    let index = |i: usize| if x.1 <= x.2 { x.1 + i as i64 } else { x.1 - i as i64 };
    (0..=last(x)).filter(|&i| (y.1.min(y.2)..=y.1.max(y.2)).contains(&index(i))).map(|i| (i, index(i).abs_diff(y.1) as usize)).collect()
}

/// Whether two ranges are of one name: `D[0..7]` and `D[8..15]`.
fn one_name(a: &str, b: &str) -> bool {
    matches!((bus_range(a), bus_range(b)), (Some(x), Some(y)) if same(x.0, y.0) && same(x.3, y.3))
}

fn add_once<'a>(list: &mut Vec<&'a str>, name: &'a str) {
    if !list.iter().any(|n| same(n, name)) {
        list.push(name);
    }
}

/// `D2 of the bus joins nothing`, or how many do.
fn nothing(open: &[&String], of: &str) -> String {
    match open {
        [one] => format!("{one} of the {of} joins nothing"),
        _ => format!("{} nets of the {of} ({} to {}) join nothing", open.len(), open[0], open[open.len() - 1]),
    }
}

/// The joins on one sheet, as Altium makes them with `place`. `names` and `points` are the sheet's
/// own, with their nodes; `harness` are the nodes of its harness entries, and `opens` the sheet below
/// each sheet entry.
#[expect(clippy::too_many_arguments)]
pub(crate) fn on_sheet<'a>(sheet: &Sheet, place: bool, opens: &HashMap<usize, &str>, names: &'a [(usize, Strength, String, usize)], points: &[(usize, Point, bool)], [buses, wires]: [&Lines<usize>; 2], harness: &HashSet<usize>, uf: &mut Uf) -> Joined<'a> {
    let mut out = Joined::default();
    if !names.iter().any(|n| matches!(n.1, Strength::Port | Strength::Entry) && bus_range(&n.2).is_some()) {
        return out;
    }
    let mut bus_at = |p: Point| buses.joined(p, None).first().map(|b| uf.find(*b));
    let mut on: BTreeMap<usize, Bus> = BTreeMap::new();
    let mut at: HashMap<usize, Vec<(usize, Point)>> = HashMap::new(); // the buses of each node, and where: a port has two ends
    for &(n, p, _) in points {
        if let Some(bus) = bus_at(p) {
            let of = at.entry(n).or_default();
            if of.iter().all(|b| b.0 != bus) {
                of.push((bus, p));
            }
            on.entry(bus).or_default().harness |= harness.contains(&n);
        }
    }
    // Wires on a bus, through a bus entry or by an end of their own.
    let mut entered: Vec<(usize, usize)> = vec![];
    for i in &sheet.items {
        let ends = match &i.kind {
            Kind::BusEntry { a, b } => vec![(*a, *b), (*b, *a)],
            Kind::Wire { points, .. } => [points.first(), points.last()].into_iter().flatten().map(|p| (*p, *p)).collect(),
            _ => continue,
        };
        for (p, q) in ends {
            if let Some(bus) = bus_at(p) {
                entered.extend(wires.joined(q, None).into_iter().map(|w| (w, bus)));
            }
        }
    }
    let mut buses_of: HashMap<usize, Vec<usize>> = HashMap::new(); // by the root of the wire
    for (w, bus) in entered {
        buses_of.entry(uf.find(w)).or_default().push(bus);
    }
    let mut apart = HashSet::new(); // the net labels on no bus: a bus with a net of that name has it
    for (n, strength, name, _) in names {
        let range = bus_range(name).is_some();
        let on_buses = at.get(n).map_or(&[][..], |b| b);
        match strength {
            Strength::Label if range => on_buses.iter().for_each(|(bus, _)| add_once(&mut on.entry(*bus).or_default().labels, name)),
            Strength::Port | Strength::Entry if range && expand(name)[0] != *name => for &(bus, at) in on_buses {
                let what = if *strength == Strength::Port { "port" } else { "sheet entry" };
                let below = opens.get(n).map(|s| format!(" (opens {s})")).unwrap_or_default();
                on.entry(bus).or_default().ends.push(End { node: *n, at, name, what, says: format!("{what} {name} at {} on {}{below}", at_mm(at), sheet.name) });
            },
            Strength::Label => match buses_of.get(&uf.find(*n)) {
                Some(buses) => buses.iter().for_each(|bus| add_once(&mut on.entry(*bus).or_default().wires, name)),
                None => { apart.insert(fold(name)); }
            },
            _ => {}
        }
    }
    let joins: Vec<(&Bus, Vec<(usize, usize, To)>)> = on.values().map(|b| (b, b.joins(place, &apart))).collect();
    // A member with two net labels, of one bus or of the buses on the two ends of a port. Altium was
    // asked about the one bus only.
    let mut first: HashMap<(usize, usize), &str> = HashMap::new();
    let mut said: HashSet<usize> = HashSet::new();
    for (bus, js) in joins.iter().filter(|b| !b.0.harness) {
        for (k, i, to) in js {
            let (end, To::Label(net)) = (&bus.ends[*k], to) else { continue };
            let one = *first.entry((end.node, *i)).or_insert(net);
            if !same(one, net) && said.insert(end.node) {
                let mut labels = vec![];
                joins.iter().filter(|b| b.0.ends.iter().any(|e| e.node == end.node)).for_each(|b| b.0.labels.iter().for_each(|l| add_once(&mut labels, l)));
                let of = if labels.len() > 1 { format!("the bus names {}", labels.join(" and ")) } else { "two buses".into() };
                out.notes.push(Note { at: end.at, node: end.node, message: format!("{} is on {of}, and nets join {BY_PLACE}, so {one} and {net} {SHORTED}", end.says), shorted: vec![(end.node, *i)] });
            }
        }
    }
    let joined: HashSet<usize> = joins.iter().flat_map(|(bus, js)| js.iter().flat_map(|(k, _, to)| [Some(bus.ends[*k].node), if let To::Member(n, _) = to { Some(*n) } else { None }])).flatten().collect();
    for (bus, js) in joins.iter().filter(|b| !b.0.harness) {
        bus.shorts(js, &mut said, &mut out.notes);
        if !place && bus.labels.is_empty() {
            bus.apart(&mut said, &mut out.notes);
        }
        bus.left(js, &said, &joined, &mut out.notes);
        if !place {
            let altium = bus.joins(true, &apart);
            let of = |js: &[(usize, usize, To)], k| js.iter().filter(|j| j.0 == k).map(|j| (j.1, match &j.2 { To::Label(n) => (0, 0, fold(n)), To::Member(n, i) => (*n, *i, String::new()) })).collect::<HashSet<_>>();
            out.differs.extend(bus.ends.iter().enumerate().filter(|(k, _)| of(js, *k) != of(&altium, *k)).map(|(_, e)| {
                format!("{} is on a bus {}: Altium joins their nets {BY_PLACE}, and so makes other nets than CopperCraft. Put the {} on a piece of bus of its own, with a net label {}", e.says, bus.with(e), e.what, e.name)
            }));
        }
    }
    out.joins = joins.into_iter().flat_map(|(bus, js)| js.into_iter().map(|(k, i, to)| ((bus.ends[k].node, i), to))).collect();
    out.ends = on.into_values().flat_map(|b| b.ends).collect();
    out
}

impl Bus<'_> {
    /// What each member (the place of its end, and its own in the range) joins.
    fn joins(&self, place: bool, apart: &HashSet<String>) -> Vec<(usize, usize, To)> {
        let mut out = vec![];
        for (k, end) in self.ends.iter().enumerate() {
            let members = expand(end.name);
            if self.harness {
                out.extend(members.into_iter().enumerate().map(|(i, m)| (k, i, To::Label(m))));
                continue;
            }
            let named: Vec<&str> = self.labels.iter().copied().filter(|l| one_name(l, end.name)).collect();
            let before = out.len();
            if self.labels.is_empty() || !place && !named.is_empty() {
                out.extend(members.iter().enumerate().filter(|(_, m)| apart.contains(&fold(m)) || self.wires.iter().any(|w| same(w, m))).map(|(i, m)| (k, i, To::Label(m.clone()))));
            }
            let own = out.len() > before;
            let labels = if place || self.labels.len() == 1 {
                self.labels.clone()
            } else if named.is_empty() {
                let fits: Vec<&str> = self.labels.iter().copied().filter(|l| expand(l).len() == members.len()).collect();
                if fits.len() == 1 { fits } else { vec![] }
            } else {
                named
            };
            for l in &labels {
                let (nets, mut to) = (expand(l), pairs(end.name, l, place));
                if to.is_empty() && !own && self.labels.len() == 1 {
                    to = pairs(end.name, l, true);
                }
                out.extend(to.into_iter().map(|(i, j)| (k, i, To::Label(nets[j].clone()))));
            }
            for other in self.ends[..k].iter().filter(|o| self.labels.is_empty() && o.node != end.node && (place || !self.clashes(o.name, end.name))) {
                out.extend(pairs(end.name, other.name, place).into_iter().map(|(i, j)| (k, i, To::Member(other.node, j))));
            }
        }
        out
    }

    /// Two nets named like `name` that are at one place in their ranges on this bus, where a range
    /// `by` reaches: joined to it by place, they would be shorted. Ranges of one name differ in their
    /// first two places or in none.
    fn clash(&self, name: &str, by: &str) -> Option<(i64, i64)> {
        let number = |n: &str, i: u64| bus_range(n).filter(|r| i <= r.1.abs_diff(r.2)).map(|r| if r.1 <= r.2 { r.1 + i as i64 } else { r.1 - i as i64 });
        let of = |n| self.ends.iter().map(|e| e.name).filter(move |e| one_name(e, n));
        let at = |i| of(name).filter_map(|e| number(e, i)).filter(|_| of(by).any(|e| number(e, i).is_some())).collect::<BTreeSet<_>>();
        (0..2).map(at).find(|n| n.len() > 1).and_then(|n| Some((*n.first()?, *n.last()?)))
    }

    fn clashes(&self, a: &str, b: &str) -> bool {
        !one_name(a, b) && (self.clash(a, b).is_some() || self.clash(b, a).is_some())
    }

    /// Say which ends are not joined to those of another name, whose nets that would short.
    fn apart(&self, said: &mut HashSet<usize>, notes: &mut Vec<Note>) {
        for end in &self.ends {
            let others = self.ends.iter().filter(|o| !one_name(o.name, end.name));
            let Some((other, (a, b))) = others.filter_map(|o| Some((o.name, self.clash(o.name, end.name)?))).min_by_key(|o| fold(o.0)) else { continue };
            let mut ranges: Vec<&str> = vec![];
            self.ends.iter().filter(|o| one_name(o.name, other)).for_each(|o| add_once(&mut ranges, o.name));
            ranges.sort_unstable();
            let numbers = ranges.iter().filter_map(|r| bus_range(r)).flat_map(|r| [r.1, r.2]);
            let (Some((name, .., tail)), Some(low), Some(high)) = (bus_range(other), numbers.clone().min(), numbers.max()) else { continue };
            let fix = if self.ends.iter().any(|o| self.clash(end.name, o.name).is_some() && !one_name(o.name, end.name)) {
                format!("Put it on a piece of bus of its own, with a net label {}", end.name)
            } else {
                format!("Put the net label {name}[{low}..{high}]{tail} on the bus, and {} joins {name}{low}{tail}, and so on in order", expand(end.name)[0])
            };
            let message = format!("{} {LEFT_APART} {} on its bus: the bus has no net label, and to join them in order would short {name}{a}{tail} to {name}{b}{tail}. {fix}", end.says, ranges.join(" and "));
            notes.push(Note { at: end.at, node: end.node, message, shorted: vec![] });
            said.insert(end.node);
        }
    }

    /// What is on the bus, as seen from `end`.
    fn with(&self, end: &End) -> String {
        let others: Vec<&str> = self.ends.iter().filter(|o| o.node != end.node).map(|o| o.name).collect();
        match (&self.labels[..], &others[..]) {
            ([one], _) => format!("labelled {one} of {}", expand(one).len()),
            ([], []) => "with no net label".into(),
            ([], [one]) => format!("with {one} of {}", expand(one).len()),
            ([], _) => format!("with {}", others.join(" and ")),
            _ => format!("labelled {}", self.labels.join(" and ")),
        }
    }

    /// The label's nets that no end `of` it has.
    fn spare(&self, js: &[(usize, usize, To)], of: impl Fn(usize) -> bool) -> Vec<String> {
        let [label] = self.labels[..] else { return vec![] };
        expand(label).into_iter().filter(|n| !js.iter().any(|(k, _, to)| of(*k) && matches!(to, To::Label(l) if same(l, n)))).collect()
    }

    /// Say where two ends of one name have other numbers on one net: `D[0..7]` and `D[8..15]`.
    fn shorts(&self, js: &[(usize, usize, To)], said: &mut HashSet<usize>, notes: &mut Vec<Note>) {
        let ends = |n| bus_range(n).map(|r| (r.1.min(r.2), r.1.max(r.2)));
        for (k, end) in self.ends.iter().enumerate() {
            let members = expand(end.name);
            for (o, other) in self.ends[..k].iter().enumerate().filter(|o| one_name(o.1.name, end.name) && ends(o.1.name) != ends(end.name)) {
                let theirs = expand(other.name);
                let meets = |to: &To| match to {
                    To::Member(n, j) => (*n == other.node).then_some(*j),
                    label => js.iter().find(|j| j.0 == o && j.2 == *label).map(|j| j.1),
                };
                let short = js.iter().filter(|j| j.0 == k).find_map(|j| {
                    let other_i = meets(&j.2)?;
                    Some((&theirs[other_i], &members[j.1], other_i, j.1)).filter(|(a, b, ..)| !same(a, b))
                });
                if let Some((a, b, other_i, i)) = short {
                    let spare = self.spare(js, |_| true);
                    let rest = if spare.is_empty() { String::new() } else { format!(", and {}", nothing(&spare.iter().collect::<Vec<_>>(), "bus")) };
                    let bus = if self.labels.is_empty() { "with no net label".into() } else { self.with(end) };
                    notes.push(Note { at: end.at, node: end.node, message: format!("{} and {} are on one bus {bus}, and nets join {BY_PLACE}, so {a} and {b} {SHORTED}{rest}", other.says, end.says), shorted: vec![(other.node, other_i), (end.node, i)] });
                    said.extend([end.node, other.node]);
                }
            }
        }
    }

    /// Say which numbers of one name differ, and what joins nothing.
    fn left(&self, js: &[(usize, usize, To)], said: &HashSet<usize>, joined: &HashSet<usize>, notes: &mut Vec<Note>) {
        // Wires on a bus that nothing names, of which no port or entry has the net.
        let stray = self.wires.iter().find(|w| self.labels.is_empty() && !js.iter().any(|j| matches!(&j.2, To::Label(l) if same(l, w))));
        if let (Some(wire), Some(end)) = (stray, self.ends.first()) {
            notes.push(Note { at: end.at, node: end.node, message: format!("the bus on {} has no net label, so {wire} on it does not join {}", end.says, end.name), shorted: vec![] });
        }
        for (k, end) in self.ends.iter().enumerate().filter(|e| !said.contains(&e.1.node)) {
            let members = expand(end.name);
            let mut say = |what: String| notes.push(Note { at: end.at, node: end.node, message: format!("{} {what}", end.says), shorted: vec![] });
            let moved = js.iter().filter(|j| j.0 == k).find_map(|(_, i, to)| {
                let (net, of) = match to {
                    To::Label(net) => (net.clone(), "the bus".into()),
                    To::Member(n, j) => self.ends.iter().find(|o| o.node == *n).map(|o| (expand(o.name)[*j].clone(), format!("{} {}", o.what, o.name)))?,
                };
                let named = |m: &str| m.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
                let one = self.labels.iter().copied().chain(self.ends.iter().map(|o| o.name)).any(|l| one_name(l, end.name) && expand(l).iter().any(|n| same(n, &net)));
                (one && !same(&members[*i], &net) && (self.labels.is_empty() || same(&named(&members[*i]), &named(&net)))).then(|| format!("{} of the {} joins {net} of {of}", members[*i], end.what))
            });
            if let Some(m) = &moved {
                say(format!("is on a bus {}, and their nets join {BY_PLACE}, so {m}", self.with(end)));
            }
            let has = |i| js.iter().any(|j| j.0 == k && j.1 == i || matches!(j.2, To::Member(n, m) if n == end.node && m == i));
            let open: Vec<&String> = members.iter().enumerate().filter(|(i, _)| !has(*i)).map(|m| m.1).collect();
            let alone = self.labels.is_empty() && self.ends.iter().all(|o| o.node == end.node);
            let nets = members.len();
            if !open.is_empty() && (!alone || open.len() == nets && stray.is_none() && !joined.contains(&end.node)) {
                let which = if open.len() == nets { "none of its nets join".into() } else { nothing(&open, end.what) };
                say(format!("has {nets} nets and is on a bus {}, so {which}", self.with(end)));
            }
            // A part of a bus on an entry of the same nets is as meant.
            let spare = self.spare(js, |j| j == k);
            if open.is_empty() && !spare.is_empty() && (moved.is_some() || !one_name(self.labels[0], end.name)) {
                say(format!("has {nets} nets and is on a bus {}, so {}", self.with(end), nothing(&spare.iter().collect::<Vec<_>>(), "bus")));
            }
        }
    }
}
