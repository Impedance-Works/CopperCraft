//! KiCad's rules for nets and their names, each on small sheets. The rules were found by running
//! KiCad 10; `coppercraft-kicad` compares whole projects with it.

use super::*;
use crate::kicad::{TEXT_PARAM, TOP_PARAM};
use coppercraft_model::geom::{mil, pt};
use coppercraft_model::sch::{ChannelPart, Component, Item, Label, PartAttrs, PartType, Pin, PinType, Port, PortIo, PowerPort, PowerStyle, Sheet, Side, Symbol};
use coppercraft_model::{Id, Param};

/// What gives a net its name.
#[derive(Clone, Copy)]
enum By<'a> {
    Global(&'a str),
    Power(&'a str),
    Label(&'a str),
    Port(&'a str),
}
use By::{Global, Label as Local, Port as Below, Power};

struct Page {
    sheet: Sheet,
    row: i64,
}

fn at(x: i64, row: i64) -> Point {
    pt(mil(x as f64), mil(row as f64 * -500.0))
}

fn pin(number: &str, name: &str, at: Point) -> Pin {
    Pin { number: number.into(), name: name.into(), at, length: 0, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None }
}

fn part(designator: &str, pins: Vec<Pin>) -> Component {
    Component { designator: designator.into(), part: 1, part_count: 1, placement: Default::default(), symbol: Symbol { pins, ..Default::default() }, lib_ref: "X".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() }
}

impl Page {
    fn new(name: &str) -> Page {
        Page { sheet: Sheet { name: name.into(), file: format!("{name}.kicad_sch"), ..Default::default() }, row: 0 }
    }
    /// The id of the next item. Ids are the project's, so each sheet has its own thousand.
    fn next(&self) -> Id {
        Id(1000 * self.sheet.name.bytes().map(u64::from).sum::<u64>() + self.sheet.items.len() as u64 + 1)
    }
    fn add(&mut self, kind: Kind) -> Id {
        let id = self.next();
        self.sheet.items.push(Item { id, origin: None, style: Default::default(), kind }.into());
        id
    }
    fn name(&mut self, by: By, at: Point) {
        let port = |name: &str, io| Kind::Port(Port { at, name: name.into(), io, width: mil(200.0), height: mil(100.0), vertical: false, font: Default::default(), style: Default::default(), align: Default::default(), text_color: None });
        self.add(match by {
            Global(n) => port(n, PortIo::OffSheet),
            Below(n) => port(n, PortIo::Unspecified),
            Power(n) => Kind::PowerPort(PowerPort { at, net: n.into(), style: PowerStyle::Bar, angle: 90.0, show_net: true, label: Point::ZERO, font: Default::default() }),
            Local(n) => Kind::NetLabel(Label { at, text: n.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }),
        });
    }
    /// A wire on a row of its own, with these names and pin 1 of each of these parts at its start.
    fn net(&mut self, parts: &[&str], names: &[By]) -> Point {
        self.row += 1;
        let here = at(0, self.row);
        self.add(Kind::Wire { points: vec![here, at(-300, self.row)], style: Default::default() });
        for r in parts {
            self.add(Kind::Component(part(r, vec![pin("1", "A", here)])));
        }
        names.iter().for_each(|n| self.name(*n, here));
        here
    }
    /// A bus on a row of its own.
    fn bus(&mut self, names: &[By]) -> Point {
        self.row += 1;
        let here = at(0, self.row);
        self.add(Kind::Bus { points: vec![here, at(-300, self.row)], style: Default::default() });
        names.iter().for_each(|n| self.name(*n, here));
        here
    }
    /// A symbol of the sheet `file` with one entry, at `to`.
    fn below(&mut self, name: &str, file: &str, entry: &str, to: Point) -> Id {
        let entry = SheetEntry { name: entry.into(), side: Side::Left, offset: mil(100.0), io: PortIo::Unspecified, font: Default::default() };
        let kind = SheetSymbol { at: pt(to.x, to.y + mil(100.0)), size: at(1000, -1), name: name.into(), file: format!("{file}.kicad_sch"), entries: vec![entry], name_font: Default::default(), file_font: Default::default() };
        self.add(Kind::SheetSymbol(kind))
    }
}

fn nets<const N: usize>(pages: [Page; N]) -> Netlist {
    let mut p = Project::new("t");
    p.params.push(Param { name: SCOPE_PARAM.into(), value: "KiCad".into() });
    p.sheets.extend(pages.into_iter().map(|p| p.sheet.into()));
    netlist(&p)
}

#[test]
fn the_strongest_name_wins() {
    for (names, want) in [
        (vec![Global("Z"), Power("A"), Local("A"), Below("A")], "Z"),
        (vec![Power("Z"), Local("A"), Below("A")], "Z"),
        (vec![Local("Z"), Below("A")], "/Z"),
        (vec![Below("Z")], "/Z"),
        (vec![Local("B"), Local("A")], "/A"),
        (vec![], "Net-(R1-A)"),
    ] {
        let mut top = Page::new("top");
        top.net(&["R1", "R2"], &names);
        assert_eq!(nets([top]).net_of("R1", "1"), Some(want));
    }
}

#[test]
fn a_higher_sheet_names_a_net_before_the_alphabet_does() {
    for (above, below, want) in [(Power("Z"), Power("A"), "Z"), (Local("Z"), Local("A"), "/Z"), (Local("Z"), Power("A"), "A")] {
        let (mut top, mut low) = (Page::new("top"), Page::new("low"));
        let end = top.net(&["R1"], &[above]);
        top.below("Low", "low", "IN", end);
        low.net(&["R2"], &[Below("IN"), below]);
        let n = nets([top, low]);
        assert_eq!((n.net_of("R1", "1"), n.net_of("R2", "1")), (Some(want), Some(want)));
    }
}

#[test]
fn sheets_that_only_a_name_joins_are_equals() {
    let (mut top, mut low) = (Page::new("top"), Page::new("low"));
    top.net(&["R1"], &[Power("Z")]);
    low.net(&["R2"], &[Power("Z"), Power("A")]);
    let end = top.net(&[], &[]);
    top.below("Low", "low", "IN", end);
    let n = nets([top, low]);
    assert_eq!((n.net_of("R1", "1"), n.net_of("R2", "1")), (Some("A"), Some("A")));
}

#[test]
fn a_part_off_the_board_joins_a_net_and_does_not_name_it() {
    let mut top = Page::new("top");
    let here = top.net(&["R2"], &[]);
    let off = PartAttrs { kind: PartType::Graphical, ..Default::default() };
    top.add(Kind::Component(Component { attrs: off, ..part("A1", vec![pin("1", "OUT", here)]) }));
    assert_eq!(nets([top]).net_of("R2", "1"), Some("Net-(R2-A)"));
}

#[test]
fn a_name_with_the_sheets_name_is_another_in_each_use() {
    let (mut top, mut low) = (Page::new("top"), Page::new("low"));
    for name in ["One", "Two"] {
        let end = top.net(&[], &[]);
        top.below(name, "low", "IN", end);
    }
    top.net(&["R1"], &[Global("One_EN")]);
    top.net(&["R2"], &[Global("Two_EN")]);
    low.net(&["R3"], &[Global("${SHEETNAME}_EN")]);
    let n = nets([top, low]);
    assert_eq!(n.nets.iter().filter(|n| n.name.ends_with("_EN")).map(|n| (n.name.as_str(), n.pins.len())).collect::<Vec<_>>(), [("One_EN", 2), ("Two_EN", 2)]);
}

#[test]
fn one_of_several_top_sheets_is_the_first_step_of_a_path() {
    let (mut one, mut two) = (Page::new("one"), Page::new("two"));
    for (p, name, r) in [(&mut one, "First", "R1"), (&mut two, "Second", "R2")] {
        p.sheet.params.push(Param { name: TOP_PARAM.into(), value: name.into() });
        p.net(&[r], &[Local("SIG")]);
        p.net(&[&format!("{r}0")], &[Global("${SHEETNAME}_EN")]);
    }
    let n = nets([one, two]);
    assert_eq!((n.net_of("R1", "1"), n.net_of("R2", "1")), (Some("/First/SIG"), Some("/Second/SIG")));
    assert_eq!((n.net_of("R10", "1"), n.net_of("R20", "1")), (Some("First_EN"), Some("Second_EN")));
}

/// Every kind of name on a sheet used twice, with a variable that the project's parameters give.
#[test]
fn a_variable_can_differ_in_each_use_of_a_sheet() {
    let (mut top, mut low) = (Page::new("top"), Page::new("low"));
    let mut params = vec![];
    for (name, r) in [("One", "R1"), ("Two", "R2")] {
        let end = top.net(&[r], &[]);
        let id = top.below(name, "low", "${CH}_IN", end);
        params.push(Param { name: format!("{TEXT_PARAM}{}.CH", id.0), value: format!("{name}ch") });
    }
    for (r, name) in [("R3", Global("Onech_G")), ("R4", Global("Twoch_G")), ("R5", Global("Onech_V")), ("R6", Global("Twoch_V")), ("R7", Global("Onech_P")), ("R8", Global("Twoch_P"))] {
        top.net(&[r], &[name]);
    }
    low.net(&["C1"], &[Global("${CH}_G")]);
    low.net(&["C2"], &[Power("${CH}_V")]);
    low.net(&["C3"], &[Below("${CH}_IN")]);
    let here = low.net(&["C4"], &[]);
    low.add(Kind::Component(part("U1", vec![Pin { hidden: true, electrical: PinType::Power, hidden_net: Some("${CH}_P".into()), ..pin("1", "P", here) }])));
    let mut p = Project { sheets: [top, low].into_iter().map(|p| p.sheet.into()).collect(), params, ..Default::default() };
    p.params.push(Param { name: SCOPE_PARAM.into(), value: NetScope::KiCad.name().into() });
    let n = netlist(&p);
    for (a, b, one, two) in [("R3", "R4", "Onech_G", "Twoch_G"), ("R5", "R6", "Onech_V", "Twoch_V"), ("R7", "R8", "Onech_P", "Twoch_P"), ("R1", "R2", "/One/Onech_IN", "/Two/Twoch_IN")] {
        assert_eq!((n.net_of(a, "1"), n.net_of(b, "1")), (Some(one), Some(two)));
        let pins = |net: &str| n.nets.iter().find(|n| n.name == net).unwrap().pins.len();
        assert!(pins(one) >= 2 && pins(one) == pins(two), "{one}");
    }
}

#[test]
fn a_net_of_a_bus_has_the_name_the_bus_gives_it() {
    for (extra, want) in [(vec![], "/X1"), (vec![Local("A")], "/X1"), (vec![Power("VCC")], "VCC")] {
        let (mut top, mut low) = (Page::new("top"), Page::new("low"));
        let end = top.bus(&[Local("X[0..3]")]);
        top.below("Low", "low", "D[0..3]", end);
        top.net(&["R1"], &[Local("X1")]);
        low.bus(&[Below("D[0..3]")]);
        low.net(&["R2"], &[&[Local("D1")][..], &extra].concat());
        let n = nets([top, low]);
        assert_eq!((n.net_of("R1", "1"), n.net_of("R2", "1")), (Some(want), Some(want)));
    }
}

#[test]
fn a_bus_range_can_count_below_zero() {
    let (mut top, mut low) = (Page::new("top"), Page::new("low"));
    let end = top.bus(&[Local("D[-1..1]")]);
    top.below("Low", "low", "D[-1..1]", end);
    top.net(&["R1"], &[Local("D-1")]);
    low.bus(&[Below("D[-1..1]")]);
    low.net(&["R2"], &[Local("D-1")]);
    let n = nets([top, low]);
    assert_eq!((n.net_of("R1", "1"), n.net_of("R2", "1")), (Some("/D-1"), Some("/D-1")));
}

#[test]
fn a_bus_group_with_unbalanced_braces_is_a_plain_net_name() {
    let mut top = Page::new("top");
    top.net(&["R1", "R2"], &[Local("USB{{DP DM}")]);
    assert_eq!(nets([top]).net_of("R1", "1"), Some("/USB{{DP DM}"));
}

#[test]
fn names_that_count_everywhere_join_sheets_and_labels_do_not() {
    let (mut top, mut low) = (Page::new("top"), Page::new("low"));
    let end = top.net(&[], &[]);
    top.below("Low", "low", "IN", end);
    top.net(&["R1"], &[Local("SIG")]);
    low.net(&["R2"], &[Local("SIG")]);
    top.net(&["R3"], &[Global("CLK")]);
    low.net(&["R4"], &[Global("CLK")]);
    top.net(&["R5"], &[Global("clk")]);
    // A hidden power pin with nothing drawn to it.
    low.add(Kind::Component(part("U1", vec![Pin { hidden: true, electrical: PinType::Power, ..pin("8", "VCC", at(3000, 9)) }])));
    top.net(&["R6"], &[Power("VCC")]);
    let n = nets([top, low]);
    assert_eq!((n.net_of("R1", "1"), n.net_of("R2", "1")), (Some("/SIG"), Some("/Low/SIG")));
    assert_eq!(n.net_of("R3", "1"), n.net_of("R4", "1"));
    // KiCad has CLK and clk as two nets. Names here are one whatever their capitals.
    assert_ne!(n.net_of("R3", "1"), n.net_of("R5", "1"));
    assert!(n.warnings.iter().any(|w| w.contains("capitals")), "{:?}", n.warnings);
    assert_eq!((n.net_of("U1", "8"), n.net_of("R6", "1")), (Some("VCC"), Some("VCC")));
}

/// KiCad keeps Altium's rule for hidden pins, even when their name is only digits.
#[test]
fn a_hidden_pin_named_only_digits_joins_its_net_in_kicad() {
    let mut top = Page::new("top");
    for (d, x) in [("U1", 3000), ("U2", 4000)] {
        top.add(Kind::Component(part(d, vec![Pin { hidden: true, electrical: PinType::Power, ..pin("1", "1", at(x, 9)) }])));
    }
    let n = nets([top]);
    assert_eq!(n.net_of("U1", "1"), Some("1"));
    assert_eq!(n.net_of("U1", "1"), n.net_of("U2", "1"));
}

/// The name of the net between pin 1 of `u` and another part's pin that has no name.
fn after(u: Component) -> String {
    let (mut top, r) = (Page::new("top"), u.designator.clone());
    let here = u.symbol.pins[0].at;
    top.add(Kind::Component(u));
    top.add(Kind::Component(part("X9", vec![pin("1", "1", here)])));
    nets([top]).net_of(&r, "1").unwrap().to_string()
}

#[test]
fn a_net_without_a_name_is_called_by_a_pin() {
    let (here, there) = (at(0, 1), at(0, 2));
    assert_eq!(after(part("U1", vec![pin("1", "OUT", here)])), "Net-(U1-OUT)");
    assert_eq!(after(part("U1", vec![pin("1", "1", here)])), "Net-(U1-Pad1)");
    assert_eq!(after(part("U1", vec![pin("1", "IO", here), pin("2", "IO", there)])), "Net-(U1-IO-Pad1)");
    assert_eq!(after(Component { part: 2, part_count: 3, ..part("U1", vec![pin("1", "OUT", here)]) }), "Net-(U1B-OUT)");
    // As KiCad names them on the seven-unit connector of its Jetson baseboard demo.
    assert_eq!(after(Component { part: 2, part_count: 3, ..part("U1", vec![pin("1", "1", here)]) }), "Net-(U1-Pad1)");
    // A pin set to another of its functions keeps the library's name in the net's.
    assert_eq!(after(part("U1", vec![Pin { own_name: Some("PA0".into()), ..pin("1", "TX", here) }])), "Net-(U1-PA0)");
    let mut top = Page::new("top");
    top.net(&["R1"], &[]);
    assert_eq!(nets([top]).net_of("R1", "1"), Some("unconnected-(R1-A-Pad1)"));
}

#[test]
fn a_pin_of_the_unconnected_kind_joins_nothing() {
    let mut top = Page::new("top");
    let here = top.net(&["R1", "R2"], &[Local("SIG")]);
    top.add(Kind::Component(part("U1", vec![Pin { no_connect: true, ..pin("1", "NC", here) }])));
    let n = nets([top]);
    assert_eq!((n.net_of("R1", "1"), n.net_of("U1", "1")), (Some("/SIG"), Some("unconnected-(U1-NC-Pad1)")));
    assert!(n.warnings.iter().any(|w| w.contains("U1.1")), "{:?}", n.warnings);
}

#[test]
fn each_use_of_a_sheet_has_its_own_parts_and_names() {
    let (mut top, mut low) = (Page::new("top"), Page::new("low"));
    let end = top.net(&["R1"], &[]);
    top.below("Left", "low", "IN", end);
    let end = top.net(&["R2"], &[]);
    let right = top.below("Right", "low", "IN", end);
    let here = low.net(&[], &[Below("IN")]);
    let id = low.next();
    let channels = BTreeMap::from([(format!("{}/{}", right.0, id.0), ChannelPart { designator: "C20".into(), part: 1 })]);
    low.add(Kind::Component(Component { attrs: PartAttrs { channels, ..Default::default() }, ..part("C10", vec![pin("1", "A", here)]) }));
    let n = nets([top, low]);
    assert_eq!((n.net_of("C10", "1"), n.net_of("R1", "1")), (Some("/Left/IN"), Some("/Left/IN")));
    assert_eq!((n.net_of("C20", "1"), n.net_of("R2", "1")), (Some("/Right/IN"), Some("/Right/IN")));
}
