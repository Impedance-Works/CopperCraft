//! What the drawing of a sheet's harness connectors needs from the rest of the sheet: the colour of
//! the harness on each, and which way each signal goes. Only for drawing; nothing is stored.

use crate::harness::{entry_point, exit_point, touches};
use crate::netlist;
use coppercraft_model::contact::CONTACT_REACH;
use coppercraft_model::harness_look::Flow;
use coppercraft_model::sch::{Component, Item, Kind, Pin, PinType, PortIo, Sheet, Symbol};
use coppercraft_model::{Id, Project, Shared};
use std::collections::HashMap;

/// A connector's colour (None: its harness has none, or no harness is on it) and its entries' flows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Connector {
    pub color: Option<u32>,
    pub flows: Vec<Flow>,
}

impl Connector {
    pub fn flow(&self, entry: usize) -> Flow {
        self.flows.get(entry).copied().unwrap_or_default()
    }
}

/// Stands for an entry in the netlist: no real part has this start to its designator.
const MARKER: &str = "~entry";

#[derive(Default, Clone, Copy)]
struct Evidence {
    /// An output pin or an Input port.
    source: bool,
    input_pin: bool,
    out_port: bool,
    two_way: bool,
}

impl Evidence {
    fn pin(&mut self, t: PinType) {
        match t {
            PinType::Output | PinType::PowerOutput | PinType::OpenCollector | PinType::OpenEmitter | PinType::HiZ => self.source = true,
            PinType::Input => self.input_pin = true,
            PinType::Io => self.two_way = true,
            PinType::Passive | PinType::Power => {}
        }
    }

    fn port(&mut self, io: PortIo) {
        match io {
            PortIo::Input => self.source = true,
            PortIo::Output => self.out_port = true,
            PortIo::Bidirectional => self.two_way = true,
            PortIo::Unspecified | PortIo::OffSheet => {}
        }
    }

    fn entry(&mut self, io: PortIo) {
        match io {
            PortIo::Input => self.input_pin = true,
            PortIo::Output => self.source = true,
            PortIo::Bidirectional => self.two_way = true,
            PortIo::Unspecified | PortIo::OffSheet => {}
        }
    }

    fn flow(self) -> Flow {
        match self {
            // Something sends it here and a port says it leaves here: no telling.
            Evidence { source: true, out_port: true, .. } => Flow::Unknown,
            Evidence { source: true, .. } => Flow::In,
            Evidence { two_way: true, .. } => Flow::Both,
            Evidence { out_port: true, .. } | Evidence { input_pin: true, .. } => Flow::Out,
            _ => Flow::Unknown,
        }
    }
}

/// Every harness connector of `sheet`, by item id.
pub fn connectors(sheet: &Sheet) -> HashMap<Id, Connector> {
    let mut out: HashMap<Id, Connector> = HashMap::new();
    let mut entries: Vec<(Id, usize)> = vec![];
    let mut items: Vec<Shared<Item>> = vec![];
    for item in &sheet.items {
        match &item.kind {
            Kind::HarnessConnector(c) => {
                out.insert(item.id, Connector { color: colour_at(sheet, exit_point(c)), flows: vec![Flow::Unknown; c.entries.len()] });
                for (k, e) in c.entries.iter().enumerate() {
                    items.push(marker(item.id, entries.len(), entry_point(c, e)));
                    entries.push((item.id, k));
                }
            }
            // Left out: a harness would join this sheet's entries to each other.
            Kind::SignalHarness { .. } => {}
            _ => items.push(item.clone()),
        }
    }
    if entries.is_empty() {
        return out;
    }
    let mut alone = sheet.clone();
    alone.items = items;
    let project = Project { sheets: vec![alone.into()], ..Default::default() };
    let sheet_items = &project.sheets[0].items;
    let pins: HashMap<(&str, &str), PinType> = sheet_items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c) } else { None })
        .flat_map(|c| c.symbol.pins.iter().map(move |p| ((c.designator.as_str(), p.number.as_str()), p.electrical)))
        .collect();
    let nets = netlist(&project);
    let mut ports: HashMap<&str, Vec<PortIo>> = HashMap::new();
    let mut entry_ios: HashMap<&str, Vec<PortIo>> = HashMap::new();
    for item in sheet_items {
        if let Kind::Port(p) = &item.kind && let Some(net) = nets.items.get(&(0, item.id)) {
            ports.entry(net).or_default().push(p.io);
        }
        if let Kind::SheetSymbol(s) = &item.kind {
            for (k, e) in s.entries.iter().enumerate() {
                if let Some((_, Some(net))) = nets.entries.get(&(0, item.id, k)) {
                    entry_ios.entry(net).or_default().push(e.io);
                }
            }
        }
    }
    for net in &nets.nets {
        let mut seen = Evidence::default();
        let mut here = vec![];
        for pin in &net.pins {
            match pin.designator.strip_prefix(MARKER).and_then(|n| n.parse::<usize>().ok()) {
                Some(n) => here.push(n),
                None => {
                    if let Some(t) = pins.get(&(pin.designator.as_str(), pin.pin.as_str())) {
                        seen.pin(*t);
                    }
                }
            }
        }
        ports.get(net.name.as_str()).into_iter().flatten().for_each(|io| seen.port(*io));
        entry_ios.get(net.name.as_str()).into_iter().flatten().for_each(|io| seen.entry(*io));
        for (id, k) in here.iter().filter_map(|&n| entries.get(n)) {
            if let Some(c) = out.get_mut(id) {
                c.flows[*k] = seen.flow();
            }
        }
    }
    out
}

/// A one-pin part with its connection at `at`, so that the netlist says what net the point is on.
fn marker(connector: Id, n: usize, at: coppercraft_model::geom::Point) -> Shared<Item> {
    let pin = Pin {
        number: "1".into(), name: String::new(), at, length: 0, angle: 0.0, electrical: PinType::Passive,
        hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None,
        hidden_net: None, no_connect: false, own_name: None,
    };
    let part = Component {
        designator: format!("{MARKER}{n}"), part: 1, part_count: 1, placement: Default::default(),
        symbol: Symbol { pins: vec![pin], ..Default::default() }, lib_ref: String::new(), description: String::new(),
        params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
    };
    Item { id: connector, origin: None, style: Default::default(), kind: Kind::Component(part) }.into()
}

/// The colour of the signal harness on `p`, or else of one drawn a little off it.
fn colour_at(sheet: &Sheet, p: coppercraft_model::geom::Point) -> Option<u32> {
    let lines = || sheet.items.iter().filter_map(|i| if let Kind::SignalHarness { points, .. } = &i.kind { Some((i, points.as_slice())) } else { None });
    let near = |line: &[coppercraft_model::geom::Point]| line.windows(2).any(|s| coppercraft_model::geom::distance_to_segment(p, s[0], s[1]) <= CONTACT_REACH);
    lines().find(|l| touches(p, l.1)).or_else(|| lines().find(|l| near(l.1)))?.0.style.color
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::{Point, pt};
    use coppercraft_model::sch::{HarnessConnector, HarnessEntry, LineStyle, Port, SheetEntry, SheetSymbol, Side};

    fn mil(x: i64, y: i64) -> Point {
        pt(x * 25_400, y * 25_400)
    }

    fn add(s: &mut Sheet, kind: Kind, color: Option<u32>) -> Id {
        let id = Id(s.items.len() as u64 + 1);
        let style = coppercraft_model::sch::Style { color, ..Default::default() };
        s.items.push(Item { id, origin: None, style, kind }.into());
        id
    }

    fn part(s: &mut Sheet, at: Point, t: PinType) {
        let n = s.items.len();
        let Kind::Component(mut c) = marker(Id(0), n, at).kind.clone() else { unreachable!() };
        c.designator = format!("U{n}");
        let mut symbol = c.symbol.clone();
        symbol.pins[0].electrical = t;
        c.symbol = symbol;
        add(s, Kind::Component(c), None);
    }

    #[test]
    fn each_entry_takes_its_direction_from_what_is_on_its_net() {
        use Flow::*;
        use PinType::*;
        use PortIo as P;
        let cases: [(&[PinType], Option<PortIo>, Flow); 12] = [
            (&[Output, Input], None, In),
            (&[], Some(P::Input), In),
            (&[Input, Input], None, Out),
            (&[], Some(P::Output), Out),
            (&[Input], Some(P::Output), Out),
            (&[Io, Input], None, Both),
            (&[], Some(P::Bidirectional), Both),
            (&[Io, Output], None, In),
            (&[Passive, Passive], None, Unknown),
            (&[Output], Some(P::Output), Unknown),
            (&[], Some(P::Unspecified), Unknown),
            (&[], None, Unknown),
        ];
        let mut sheet = Sheet::default();
        let entries = (0..cases.len()).map(|k| HarnessEntry { name: format!("S{k}"), offset: mil(100 + 100 * k as i64, 0).x }).collect();
        let c = HarnessConnector { at: mil(0, 2000), size: mil(500, 1400), type_name: "T".into(), side: Side::Left, entries, exit: None };
        let harness = vec![exit_point(&c), mil(-500, 1300)];
        let entry_at: Vec<Point> = c.entries.iter().map(|e| entry_point(&c, e)).collect();
        let id = add(&mut sheet, Kind::HarnessConnector(c), None);
        add(&mut sheet, Kind::SignalHarness { points: harness, name: String::new(), width: None }, Some(0x123456));
        for ((pins, port, _), at) in cases.iter().zip(entry_at) {
            let step = |n: i64| at + mil(100 * n, 0);
            add(&mut sheet, Kind::Wire { points: vec![at, step(10)], style: LineStyle::default() }, None);
            for (n, t) in pins.iter().enumerate() {
                part(&mut sheet, step(2 + n as i64), *t);
            }
            if let Some(io) = port {
                add(&mut sheet, Kind::Port(Port { at: step(10), name: format!("P{}", at.y), io: *io, width: mil(300, 0).x, height: mil(100, 0).x, ..Default::default() }), None);
            }
        }
        let found = connectors(&sheet).remove(&id).unwrap();
        assert_eq!(found.color, Some(0x123456));
        for (k, (pins, port, want)) in cases.iter().enumerate() {
            assert_eq!(found.flow(k), *want, "{pins:?} {port:?}");
        }
    }

    #[test]
    fn sheet_entries_also_show_the_way_a_signal_goes() {
        use Flow::*;
        use PortIo as P;
        let ios = [P::Input, P::Output, P::Bidirectional, P::Unspecified, P::OffSheet];
        let mut sheet = Sheet::default();
        let entries = ios.iter().enumerate().map(|(k, _)| HarnessEntry { name: format!("S{k}"), offset: mil(100 + 100 * k as i64, 0).x }).collect();
        let c = HarnessConnector { at: mil(0, 2000), size: mil(500, 1400), type_name: "T".into(), side: Side::Left, entries, exit: None };
        let entry_at: Vec<Point> = c.entries.iter().map(|e| entry_point(&c, e)).collect();
        let id = add(&mut sheet, Kind::HarnessConnector(c), None);
        let symbol = SheetSymbol {
            at: mil(1000, 2000), size: mil(500, 600), name: "Child".into(), file: "Child.SchDoc".into(),
            entries: ios.iter().enumerate().map(|(k, io)| SheetEntry { name: format!("E{k}"), side: Side::Left, offset: mil(100 + 100 * k as i64, 0).x, io: *io, ..Default::default() }).collect(),
            ..Default::default()
        };
        for (k, at) in entry_at.iter().enumerate() {
            let to = coppercraft_model::contact::entry_point(&symbol, &symbol.entries[k]);
            add(&mut sheet, Kind::Wire { points: vec![*at, to], style: LineStyle::default() }, None);
        }
        add(&mut sheet, Kind::SheetSymbol(symbol), None);
        let Some(found) = connectors(&sheet).remove(&id) else { unreachable!("connector missing") };
        for (k, want) in [Out, In, Both, Unknown, Unknown].into_iter().enumerate() {
            assert_eq!(found.flow(k), want, "entry {k}");
        }
    }

    #[test]
    fn a_connector_takes_the_colour_of_the_harness_it_touches() {
        let mut sheet = Sheet::default();
        let c = HarnessConnector { at: mil(0, 2000), size: mil(500, 1400), type_name: "T".into(), side: Side::Left, entries: vec![], exit: None };
        let exit = exit_point(&c);
        add(&mut sheet, Kind::SignalHarness { points: vec![exit + mil(-1, 0), exit + mil(-200, 0)], name: String::new(), width: None }, Some(0xFF0000));
        add(&mut sheet, Kind::SignalHarness { points: vec![exit, exit + mil(-200, 0)], name: String::new(), width: None }, Some(0x0000FF));
        let id = add(&mut sheet, Kind::HarnessConnector(c), None);
        assert_eq!(connectors(&sheet).remove(&id).unwrap().color, Some(0x0000FF));
    }

    #[test]
    fn a_connector_with_no_entries_or_harness_still_gives_unknown() {
        let mut sheet = Sheet::default();
        let c = HarnessConnector { at: mil(0, 0), size: mil(100, 100), type_name: "EMPTY".into(), side: Side::Left, entries: vec![], exit: None };
        let id = add(&mut sheet, Kind::HarnessConnector(c), None);
        let found = connectors(&sheet);
        let Some(found) = found.get(&id) else { unreachable!("connector missing") };
        assert_eq!((found.color, found.flow(0)), (None, Flow::Unknown));
        assert!(connectors(&Sheet::default()).is_empty());
    }
}
