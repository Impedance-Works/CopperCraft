//! Bus names, and wires that meet a bus.

use super::{Spot, View, loc, report};
use crate::commands::check::ErcViolation;
use coppercraft_connect::spelling::{fold, same};
use coppercraft_model::sch;
use std::collections::{BTreeMap, HashSet};

/// A net name read as a bus.
#[derive(Debug, PartialEq)]
pub(super) enum Bus<'a> {
    Plain,
    /// `D[0..7]`, also with text after the range: `D[0..7]_A` is D0_A to D7_A.
    Range { prefix: &'a str, first: i64, last: i64, suffix: &'a str },
    /// An index is negative: `A[-1..3]`.
    Negative,
    /// More nets than are listed ([`coppercraft_connect::MAX_BUS`]).
    Wide,
    /// An end of the range is a name, as in `A[0..n]`: a bus of any width.
    Generic(&'a str),
    /// Anything else with brackets: `A[0.1]`, `A[..1]`, `A[0,1]`.
    Syntax,
}

pub(super) fn bus(name: &str) -> Bus<'_> {
    let Some((prefix, rest)) = name.split_once('[') else { return if name.contains(']') { Bus::Syntax } else { Bus::Plain } };
    let Some((range, suffix)) = rest.split_once(']') else { return Bus::Syntax };
    let Some((a, b)) = range.split_once("..") else { return Bus::Syntax };
    if prefix.is_empty() || suffix.contains(['[', ']']) {
        return Bus::Syntax;
    }
    match (a.trim().parse::<i64>(), b.trim().parse::<i64>()) {
        (Ok(x), Ok(y)) if x < 0 || y < 0 => Bus::Negative,
        (Ok(first), Ok(last)) if first.abs_diff(last) >= coppercraft_connect::MAX_BUS => Bus::Wide,
        (Ok(first), Ok(last)) => Bus::Range { prefix, first, last, suffix },
        _ if [a, b].iter().all(|x| !x.trim().is_empty() && x.trim().chars().all(|c| c.is_ascii_alphanumeric())) => Bus::Generic(prefix),
        _ => Bus::Syntax,
    }
}

/// A bus range written on a sheet.
struct Range<'a> {
    name: &'a str,
    prefix: &'a str,
    suffix: &'a str,
    first: i64,
    last: i64,
    spot: Spot,
}

impl Range<'_> {
    /// The index `net` has in this bus: 5 for D5 in `D[0..7]`, whether or not the bus is that wide.
    fn index_of(&self, net: &str) -> Option<i64> {
        let net = fold(net);
        let digits = net.strip_prefix(&fold(self.prefix))?.strip_suffix(&fold(self.suffix))?;
        digits.parse::<i64>().ok().filter(|i| digits == i.to_string())
    }
}

/// The names that can be a bus: net labels, ports and sheet entries.
fn names<'a>(v: &View<'a>) -> Vec<(&'a str, Spot)> {
    let mut out = vec![];
    for item in &v.sheet.items {
        match &item.kind {
            sch::Kind::NetLabel(l) => out.push((l.text.as_str(), v.spot(item, l.at))),
            sch::Kind::Port(x) => out.push((x.name.as_str(), v.spot(item, x.at))),
            // `Repeat(D[0..7])` is the bus of each channel.
            sch::Kind::SheetSymbol(ss) => out.extend(ss.entries.iter().map(|e| (coppercraft_connect::channels::port_name(&e.name), v.spot(item, coppercraft_connect::entry_point(ss, e))))),
            _ => {}
        }
    }
    out
}

pub(super) fn check(v: &View, out: &mut Vec<ErcViolation>) {
    let (mut ranges, mut generic) = (vec![], vec![]);
    let syntax = |on: &str, name: &str| (format!("{on} is not a bus range, so it names one net called {name}"), "write a bus as Name[Low..High] or Name[High..Low], like A[0..7] (sch.set_property); a name that is not a bus needs no brackets");
    for (name, spot) in names(v) {
        let on = format!("{name} on {} at {}", v.sheet.name, loc(spot.at));
        match bus(name) {
            Bus::Plain => {}
            Bus::Syntax => {
                let (message, fix) = syntax(&on, name);
                report(out, "bus_range_syntax", spot, message, fix);
            }
            Bus::Generic(prefix) => generic.push((prefix, name, on, spot)),
            Bus::Negative => {
                report(out, "bus_illegal_range", spot, format!("{on} has a negative bus index"), "bus indices are zero or more: rename it so neither end of the range is negative (sch.set_property)");
            }
            Bus::Wide => {
                report(out, "bus_illegal_range", spot, format!("{on} has more than {} nets, the most a bus may have, so its nets do not join through a sheet entry", coppercraft_connect::MAX_BUS), "correct the ends of the range (sch.set_property), or split the bus");
            }
            Bus::Range { prefix, first, last, suffix } => ranges.push(Range { name, prefix, suffix, first, last, spot }),
        }
    }
    for (prefix, name, on, spot) in generic {
        match ranges.iter().find(|r| same(r.prefix, prefix)) {
            Some(r) => {
                report(out, "bus_mixed_labels", spot, format!("{on} gives its range with letters, but {} on the same sheet gives it with numbers, so the two do not join", r.name), format!("write both with numbers: rename {name} to {} (sch.set_property)", r.name));
            }
            None => {
                let (message, fix) = syntax(&on, name);
                report(out, "bus_range_syntax", spot, message, fix);
            }
        }
    }
    ordering(v, &ranges, out);
    indices(v, &ranges, out);
    wire_ends(v, &ranges, out);
}

/// One bus written low to high in one place and high to low in another. A range one wide has no
/// direction.
fn ordering(v: &View, ranges: &[Range], out: &mut Vec<ErcViolation>) {
    let mut by_bus: BTreeMap<(String, String), Vec<&Range>> = BTreeMap::new();
    for r in ranges {
        by_bus.entry((fold(r.prefix), fold(r.suffix))).or_default().push(r);
    }
    for list in by_bus.values() {
        let up = list.iter().find(|r| r.first < r.last);
        let down = list.iter().find(|r| r.first > r.last);
        if let (Some(up), Some(down)) = (up, down) {
            report(out, "bus_ordering", down.spot, format!("{} runs high to low but {} on {} runs low to high", down.name, up.name, v.sheet.name), format!("write the range the same way round on every label, port and sheet entry of the bus: rename {} or {} (sch.set_property)", down.name, up.name));
        }
    }
}

/// A net label such as D9 on a wire that joins, through a bus entry, a bus that is only `D[0..7]`.
fn indices(v: &View, ranges: &[Range], out: &mut Vec<ErcViolation>) {
    if ranges.is_empty() {
        return;
    }
    let entry_wires: HashSet<u64> = v.bus_entries.iter().flat_map(|at| v.wires.joined(*at, None)).collect();
    for item in &v.sheet.items {
        let sch::Kind::NetLabel(l) = &item.kind else { continue };
        if !v.wires.joined(l.at, None).into_iter().any(|w| entry_wires.contains(&w)) {
            continue;
        }
        let fits: Vec<(&Range, i64)> = ranges.iter().filter_map(|r| Some((r, r.index_of(&l.text)?))).collect();
        let inside = |(r, i): &(&Range, i64)| (r.first.min(r.last)..=r.first.max(r.last)).contains(i);
        if let Some((r, i)) = fits.first() && !fits.iter().any(inside) {
            report(out, "bus_index_out_of_range", v.spot(item, l.at), format!("{} on {} at {} is index {i}, outside the bus {}", l.text, v.sheet.name, loc(l.at), r.name), format!("rename the label to a net of {} or widen the bus range (sch.set_property)", r.name));
        }
    }
}

/// A wire that ends on a bus with no bus entry there. The two do not join: a wire is one net of
/// the bus by its net label. And a bus's name on a wire, which carries one net.
fn wire_ends(v: &View, ranges: &[Range], out: &mut Vec<ErcViolation>) {
    // The wire from a `Repeat(...)` sheet entry ends on the bus that carries its channels.
    let repeats: HashSet<u64> = v.sheet.items.iter().filter_map(|i| if let sch::Kind::SheetSymbol(ss) = &i.kind { Some(ss) } else { None })
        .flat_map(|ss| ss.entries.iter().filter(|e| coppercraft_connect::channels::repeat_port(&e.name).is_some()).map(move |e| coppercraft_connect::entry_point(ss, e)))
        .flat_map(|at| v.wires.joined(at, None)).collect();
    for r in ranges.iter().filter(|r| r.first != r.last && !v.buses.hit(r.spot.at)) {
        if v.wires.joined(r.spot.at, None).iter().any(|w| !repeats.contains(w)) {
            report(out, "bus_wire_mismatch", r.spot, format!("{} on {} at {} is a bus, but it is on a wire, which carries one net", r.name, v.sheet.name, loc(r.spot.at)), "draw a bus there in place of the wire (sch.place.bus), or give the wire the name of one net (sch.set_property)");
        }
    }
    for item in &v.sheet.items {
        let sch::Kind::Wire { points, .. } = &item.kind else { continue };
        if repeats.contains(&item.id.0) {
            continue;
        }
        for end in [points.first(), points.last()].into_iter().flatten().copied() {
            if v.buses.hit(end) && !v.bus_entries.contains(&end) {
                report(out, "bus_wire_mismatch", v.spot(item, end), format!("a wire on {} ends on a bus at {} without a bus entry", v.sheet.name, loc(end)), "a wire is one net of a bus by its name: give the wire a net label such as D0 (sch.place.net_label) and join the two with a bus entry (sch.place.bus_entry), or end the wire short of the bus");
            }
        }
    }
}
