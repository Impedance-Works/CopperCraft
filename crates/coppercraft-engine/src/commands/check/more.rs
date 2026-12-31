//! More electrical checks: buses, floating labels, wires and directives, the sheet hierarchy,
//! harnesses and symbols. Each violation names its object and the point to jump to, and a No ERC
//! marker at that point waives it.

use super::{ErcViolation, PinInfo, SchRef};
use coppercraft_connect::erc_options::{ErcOptions, KINDS};
use coppercraft_model::contact::{Lines, Meeting};
use coppercraft_model::geom::{Point, distance_to_segment, to_mm};
use coppercraft_model::{Project, sch};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

mod bus;
mod drive;
mod floating;
mod grid;
mod harness;
mod hierarchy;
pub(super) mod library;
mod nets;
mod pairs;
mod ports;
mod symbols;
#[cfg(test)]
mod tests;

/// What the checks read.
pub(super) struct Ctx<'a> {
    /// The design as compiled: each use of a repeated sheet is a sheet of its own.
    pub p: &'a Project,
    /// The sheets as drawn, without what compile masks cover. A drawn sheet has the index of its
    /// first use in `p`, which is how `netlist` knows it.
    pub drawing: &'a Project,
    /// The project itself, with the sheets that are not under its top sheet.
    pub whole: &'a Project,
    pub design: &'a coppercraft_connect::channels::Design<'a>,
    pub netlist: &'a coppercraft_connect::Netlist,
    pub pins: &'a BTreeMap<(String, String), PinInfo>,
    pub opts: &'a ErcOptions,
    /// The nets with a power port on them.
    pub powered: &'a HashSet<&'a str>,
}

/// What a No ERC marker can be told to waive, with the name shown for each.
pub static NO_ERC_RULES: LazyLock<Vec<(&'static str, &'static str)>> = LazyLock::new(|| std::iter::once(("connections", "All connection violations")).chain(KINDS.iter().filter(|k| k.waivable).map(|k| (k.id, k.name))).collect());

/// What a `connections` marker covers: the pin and wiring violations.
pub(super) const CONNECTION_KINDS: &[&str] = &["unconnected_pin", "single_pin_net", "undriven_input", "power_without_source", "output_conflict", "pin_conflict", "bus_width_mismatch", "wire_through_pin", "wire_over_pin", "unconnected_wire", "no_driving_source", "no_load", "net_short"];

/// The name of a kind of violation, as Project Options lists it: Altium's where it has one.
pub fn title(id: &str) -> &str {
    coppercraft_connect::erc_options::kind(id).map_or(id, |k| k.name)
}

/// One object on a sheet and the point a violation is at.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub sheet: usize,
    pub id: u64,
    pub at: Point,
}

impl Spot {
    fn item(self) -> SchRef {
        SchRef { sheet: self.sheet, id: self.id, pin: None }
    }
}

/// Add a violation of `kind` and give it back for more items.
pub(super) fn report<'a>(out: &'a mut Vec<ErcViolation>, kind: &'static str, spot: Spot, message: String, fix: impl Into<String>) -> &'a mut ErcViolation {
    let n = out.len();
    out.push(ErcViolation { kind, message, fix: fix.into(), at: Some(spot.at), items: vec![spot.item()], ..Default::default() });
    &mut out[n]
}

/// Whether `at` is on the line through `points`.
pub(super) fn on(points: &[Point], at: Point) -> bool {
    points.windows(2).any(|w| distance_to_segment(at, w[0], w[1]) < 1.0)
}

pub(in crate::commands) fn loc(p: Point) -> String {
    format!("({:.2}mm, {:.2}mm)", to_mm(p.x), to_mm(p.y))
}

/// One drawn sheet, sorted into what the checks ask about.
pub(super) struct View<'a> {
    pub si: usize,
    pub sheet: &'a sch::Sheet,
    pub wires: Lines<u64>,
    pub buses: Lines<u64>,
    pub harnesses: Lines<u64>,
    /// Pin ends, port ends, sheet entries and harness entries: where a wire or power port connects.
    pub anchors: Meeting<()>,
    /// Both ends of every bus entry.
    pub bus_entries: HashSet<Point>,
    /// The wires that carry a net label, power port or port.
    pub named_wires: HashSet<u64>,
}

impl<'a> View<'a> {
    fn new(si: usize, sheet: &'a sch::Sheet) -> View<'a> {
        let (mut wires, mut buses, mut harnesses) = (vec![], vec![], vec![]);
        let (mut anchors, mut bus_entries, mut names) = (HashSet::<Point>::new(), HashSet::new(), vec![]);
        for item in &sheet.items {
            match &item.kind {
                sch::Kind::Wire { points, .. } => wires.push((item.id.0, points.as_slice())),
                sch::Kind::Bus { points, .. } => buses.push((item.id.0, points.as_slice())),
                sch::Kind::SignalHarness { points, .. } => harnesses.push((item.id.0, points.as_slice())),
                sch::Kind::BusEntry { a, b } => bus_entries.extend([*a, *b]),
                sch::Kind::NetLabel(l) => names.push(l.at),
                sch::Kind::PowerPort(x) => names.push(x.at),
                sch::Kind::Port(x) => {
                    anchors.extend(coppercraft_connect::port_ends(x));
                    names.extend(coppercraft_connect::port_ends(x));
                }
                sch::Kind::Component(c) => anchors.extend(c.symbol.pins.iter().filter(|pin| pin.part == 0 || pin.part == c.part).map(|pin| c.placement.apply(pin.hot()))),
                sch::Kind::SheetSymbol(ss) => anchors.extend(ss.entries.iter().map(|e| coppercraft_connect::entry_point(ss, e))),
                sch::Kind::HarnessConnector(c) => anchors.extend(c.entries.iter().map(|e| coppercraft_connect::harness::entry_point(c, e))),
                _ => {}
            }
        }
        let wires = Lines::new(wires);
        let named_wires = names.iter().flat_map(|at| wires.joined(*at, None)).collect();
        View { si, sheet, wires, buses: Lines::new(buses), harnesses: Lines::new(harnesses), anchors: anchors.into_iter().map(|p| ((), p)).collect(), bus_entries, named_wires }
    }

    pub(super) fn spot(&self, item: &sch::Item, at: Point) -> Spot {
        Spot { sheet: self.si, id: item.id.0, at }
    }
}

/// A parameter set directive whose tip is on a net.
pub(super) struct Directive<'a> {
    pub spot: Spot,
    pub set: &'a sch::ParameterSet,
    pub net: &'a str,
}

/// Every directive on a net, in sheet order; one on a bus once for each of its nets.
fn directives<'a>(c: &'a Ctx) -> Vec<Directive<'a>> {
    let mut out = vec![];
    for (si, sheet) in c.drawing.sheets.iter().enumerate() {
        for item in &sheet.items {
            if let sch::Kind::ParameterSet(set) = &item.kind
            {
                let (at, spot) = ((si, item.id), Spot { sheet: si, id: item.id.0, at: set.at });
                let nets = c.netlist.directives.get(&at).into_iter().chain(c.netlist.bus_directives.get(&at).into_iter().flatten());
                out.extend(nets.map(|net| Directive { spot, set, net }));
            }
        }
    }
    out
}

/// Wires with a corner on the side of another net's wire. Altium's own boards do not show whether it
/// joins those, so say so instead of guessing.
fn corners(c: &Ctx, out: &mut Vec<ErcViolation>) {
    for u in &c.netlist.unsure {
        let message = format!("a wire turns on the side of another wire on {} at {}, but the two do not join", c.p.sheets[u.sheet].name, loc(u.at));
        report(out, "corner_on_wire", Spot { sheet: u.sheet, id: u.corner.0, at: u.at }, message, "to join them, put a junction there (sch.place.manual_junction) or end the wire there; to keep them apart, move the corner off the other wire (sch.wire.vertex)").items.push(SchRef { sheet: u.sheet, id: u.side.0, pin: None });
    }
}

/// Every violation these checks find, before No ERC markers and the levels of Project Options.
pub(super) fn run(c: &Ctx) -> Vec<ErcViolation> {
    let mut out = vec![];
    let carried = harness::issues(c, &mut out);
    hierarchy::entries(c, &mut out);
    nets::check(c, &mut out);
    drive::check(c, &mut out);
    corners(c, &mut out);
    let port_names = ports::names(c);
    for (si, sheet) in c.drawing.sheets.iter().enumerate() {
        let v = View::new(si, sheet);
        bus::check(&v, &mut out);
        ports::check(c, &v, &port_names, &mut out);
        floating::check(c, &v, &mut out);
        harness::check(c, &v, &carried, &mut out);
        hierarchy::symbols(c, &v, &mut out);
        symbols::pins(&v, &mut out);
        symbols::modes(&v, &mut out);
        grid::check(&v, &mut out);
    }
    ports::split_supplies(c, &mut out);
    floating::parameters(c, &mut out);
    pairs::check(c, &mut out);
    symbols::visibility(c, &mut out);
    hierarchy::documents(c, &mut out);
    harness::types(c, &mut out);
    out
}

/// Every violation with `true` for the ones a No ERC marker waives, which [`super::erc`] leaves out.
pub fn erc_with_suppressed(p: &Project) -> Vec<(ErcViolation, bool)> {
    let live: Vec<(&'static str, Option<Point>, String)> = super::erc(p).into_iter().map(|v| (v.kind, v.at, v.message)).collect();
    super::erc_marked(p, &ErcOptions::from_params(&p.params), false).into_iter().map(|v| {
        let suppressed = !live.iter().any(|(k, at, m)| *k == v.kind && *at == v.at && *m == v.message);
        (v, suppressed)
    }).collect()
}
