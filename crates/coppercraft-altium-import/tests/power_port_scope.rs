//! Import warns about imported Altium nets that have a power port and a port (or the sheet entry
//! made from it) on one sheet, when the board shows Altium kept the net apart (#117).

use coppercraft_altium_import::{Imported, import};
use coppercraft_model::geom::{BoardPlacement, Placement, Point, pt};
use coppercraft_model::pcb::{Board, Component as Placed, Footprint, Item as PcbItem, Kind as PcbKind, Layer, Net as PcbNet, NetId, Pad, PadShape};
use coppercraft_model::sch::{Component, Item, Kind, Pin, PinType, Port, PortIo, PowerPort, Sheet, SheetEntry, SheetSymbol, Side, Symbol};
use coppercraft_model::{Id, Project};

const MIL: i64 = 25_400;
const PIN_LEN: i64 = 100 * MIL;

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, style: Default::default(), kind }
}

fn sheet(id: u64, name: &str, items: Vec<Item>) -> Sheet {
    Sheet { id: Id(id), name: name.into(), file: format!("{name}.SchDoc"), size: pt(279_400_000, 215_900_000), items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

fn wire(id: u64, a: Point, b: Point) -> Item {
    item(id, Kind::Wire { points: vec![a, b], style: Default::default() })
}

fn power(id: u64, at: Point, net: &str) -> Item {
    item(id, Kind::PowerPort(PowerPort { at, net: net.into(), ..Default::default() }))
}

fn port(id: u64, at: Point, name: &str) -> Item {
    item(id, Kind::Port(Port { at, name: name.into(), io: PortIo::Unspecified, width: 100 * MIL, ..Default::default() }))
}

fn part(id: u64, designator: &str, at: Point) -> Item {
    let pin = Pin { number: "1".into(), name: "1".into(), at: pt(0, 0), length: PIN_LEN, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 1, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
    let symbol = Symbol { pins: vec![pin], ..Default::default() };
    let c = Component { designator: designator.into(), part: 1, part_count: 1, placement: Placement { at: pt(at.x - PIN_LEN, at.y), rotation: 0.0, mirror: false }, symbol, lib_ref: "R".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    item(id, Kind::Component(c))
}

fn board(pads: &[(&str, Option<&str>)], nets: &[&str]) -> Board {
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), nets: nets.iter().map(|&n| PcbNet { name: n.into() }).collect(), ..Default::default() };
    for (k, &(designator, net)) in pads.iter().enumerate() {
        let id = 100 + k as u64 * 10;
        let net = net.map(|n| NetId(nets.iter().position(|&x| x == n).unwrap() as u32));
        let pad = Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(500_000, 500_000), bottom: None, mid: None, expansion: Default::default(), hole: None, net };
        let footprint = Footprint { name: "R".into(), items: vec![PcbItem { id: Id(id + 1), origin: None, net, kind: PcbKind::Pad(pad) }], ..Default::default() };
        let c = Placed { id: Id(id), origin: None, designator: designator.into(), placement: BoardPlacement { at: pt(k as i64 * 5_000_000, 0), rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() };
        b.components.push(c.into());
    }
    b
}

fn imported(p: &Project) -> Imported {
    let tmp = tempfile::tempdir().unwrap();
    coppercraft_altium_import::writeback::export_new(p, tmp.path()).unwrap();
    import(&tmp.path().join("P.PrjPcb")).unwrap()
}

fn project(sheet: Sheet) -> Project {
    let mut p = Project::new("P");
    p.sheets.push(sheet.into());
    p
}

fn one_sheet_with_a_power_port_and_a_port_on(a: Point, b: Point, net: &str) -> Project {
    project(sheet(1, "Power", vec![wire(1, a, b), power(2, a, net), port(3, b, net)]))
}

fn supply(id: u64, name: &str, nets: &[&str]) -> Sheet {
    let items: Vec<Item> = nets.iter().enumerate().map(|(k, &net)| power(100 + k as u64, pt(1000 * MIL, (1000 + 500 * k as i64) * MIL), net)).collect();
    sheet(id, name, items)
}

/// R1 on Power and R2 on Supply, both on VIN by power ports, with a port beside R1's power port.
fn split_project() -> Project {
    let (a, b) = (pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL));
    let mut p = project(sheet(1, "Power", vec![wire(1, a, b), power(2, a, "VIN"), port(3, b, "VIN"), part(4, "R1", a)]));
    let (c, d) = (pt(1000 * MIL, 2000 * MIL), pt(3000 * MIL, 2000 * MIL));
    p.sheets.push(sheet(2, "Supply", vec![power(5, c, "VIN"), wire(6, c, d), part(7, "R2", d)]).into());
    p
}

fn said(warnings: &[String]) -> Vec<&String> {
    warnings.iter().filter(|w| w.contains("power port")).collect()
}

#[test]
fn a_net_with_a_power_port_and_a_port_on_one_sheet_is_noted_once_without_a_board() {
    let (a, b) = (pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL));
    let (c, d) = (pt(1000 * MIL, 2000 * MIL), pt(3000 * MIL, 2000 * MIL));
    let mut p = one_sheet_with_a_power_port_and_a_port_on(a, b, "VIN");
    let items = &mut p.sheets[0].items;
    items.push(wire(4, c, d).into());
    items.push(power(5, c, "VIN").into());
    items.push(port(6, d, "VIN").into());
    p.sheets.push(supply(9, "Supply", &["VIN"]).into());
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.info.len(), 1, "{:?}", imp.info);
    let w = &imp.info[0];
    assert!(w.contains("VIN") && w.contains("Power") && w.contains("power port") && w.contains("no board"), "{w}");
}

#[test]
fn a_power_port_beside_a_sheet_entry_made_from_a_port_is_noted_without_a_board() {
    let entry = SheetEntry { name: "VIN".into(), side: Side::Right, ..Default::default() };
    let symbol = SheetSymbol { at: pt(1000 * MIL, 3000 * MIL), size: pt(1000 * MIL, 1000 * MIL), name: "Child".into(), file: "Child.SchDoc".into(), entries: vec![entry], ..Default::default() };
    let at = coppercraft_connect::entry_point(&symbol, &symbol.entries[0]);
    let power_at = pt(at.x + 1000 * MIL, at.y);
    let top = sheet(1, "Top", vec![wire(1, at, power_at), power(2, power_at, "VIN"), item(3, Kind::SheetSymbol(symbol))]);
    let child = sheet(2, "Child", vec![port(1, pt(1000 * MIL, 1000 * MIL), "VIN")]);
    let mut p = project(top);
    p.sheets.push(child.into());
    p.sheets.push(supply(9, "Supply", &["VIN"]).into());
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.info.len(), 1, "{:?}", imp.info);
    assert!(imp.info[0].contains("VIN") && imp.info[0].contains("Top") && imp.info[0].contains("no board"), "{}", imp.info[0]);
}

#[test]
fn nets_joined_on_the_board_are_not_warned_about() {
    let mut p = split_project();
    p.boards.push(board(&[("R1", Some("VIN")), ("R2", Some("VIN"))], &["VIN"]).into());
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert!(imp.info.is_empty(), "{:?}", imp.info);
}

#[test]
fn nets_kept_apart_on_the_board_are_warned_about_with_both_net_names() {
    let mut p = split_project();
    p.boards.push(board(&[("R1", Some("VIN")), ("R2", Some("OTHER"))], &["VIN", "OTHER"]).into());
    let imp = imported(&p);
    let found = said(&imp.warnings);
    assert_eq!(found.len(), 1, "{:?}", imp.warnings);
    let w = found[0];
    assert!(w.contains("VIN") && w.contains("OTHER") && w.contains("Power") && w.contains("board nets") && w.contains("rename the power port"), "{w}");
    assert!(imp.info.is_empty(), "{:?}", imp.info);
}

#[test]
fn boards_that_call_one_net_by_two_names_are_not_warned_about() {
    let mut p = split_project();
    p.boards.push(board(&[("R1", Some("A")), ("R2", Some("A"))], &["A"]).into());
    let mut second = board(&[("R1", Some("B")), ("R2", Some("B"))], &["B"]);
    second.name = "B2".into();
    second.file = "B2.PcbDoc".into();
    p.boards.push(second.into());
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert!(imp.info.is_empty(), "{:?}", imp.info);
}

#[test]
fn nets_with_no_board_are_noted_in_one_info_line() {
    let p = split_project();
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.info.len(), 1, "{:?}", imp.info);
    assert!(imp.info[0].contains("VIN") && imp.info[0].contains("Power") && imp.info[0].contains("no board"), "{}", imp.info[0]);
}

#[test]
fn a_part_missing_from_the_board_tells_nothing() {
    let mut p = split_project();
    p.boards.push(board(&[("R1", Some("VIN"))], &["VIN"]).into());
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert!(imp.info.is_empty(), "{:?}", imp.info);
}

#[test]
fn a_net_with_no_power_port_on_another_sheet_says_nothing() {
    let p = one_sheet_with_a_power_port_and_a_port_on(pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL), "VIN");
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert!(imp.info.is_empty(), "{:?}", imp.info);
}

#[test]
fn strict_hierarchical_keeps_power_ports_on_their_own_sheet() {
    let mut p = one_sheet_with_a_power_port_and_a_port_on(pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL), "VIN");
    p.sheets.push(supply(9, "Supply", &["VIN"]).into());
    p.params.push(coppercraft_model::Param { name: coppercraft_connect::SCOPE_PARAM.into(), value: "Strict Hierarchical".into() });
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert!(imp.info.is_empty(), "{:?}", imp.info);
}

#[test]
fn a_project_drawn_in_coppercraft_is_not_warned_about() {
    let p = one_sheet_with_a_power_port_and_a_port_on(pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL), "VIN");
    assert!(coppercraft_connect::netlist(&p).port_scope_warnings().is_empty());
}

#[test]
fn a_power_port_and_a_port_on_different_nets_say_nothing() {
    let p = project(sheet(1, "Power", vec![
        wire(1, pt(1000 * MIL, 1000 * MIL), pt(2000 * MIL, 1000 * MIL)),
        power(2, pt(1000 * MIL, 1000 * MIL), "VIN"),
        wire(3, pt(1000 * MIL, 2000 * MIL), pt(2000 * MIL, 2000 * MIL)),
        port(4, pt(1000 * MIL, 2000 * MIL), "SIG"),
    ]));
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert!(imp.info.is_empty(), "{:?}", imp.info);
}

#[test]
fn more_than_five_nets_are_one_quiet_info_line() {
    let mut items = vec![];
    let (mut id, mut y) = (1u64, 1000 * MIL);
    for k in 0..6 {
        let a = pt(1000 * MIL, y);
        let b = pt(3000 * MIL, y);
        let net = format!("V{k}");
        items.push(wire(id, a, b));
        items.push(power(id + 1, a, &net));
        items.push(port(id + 2, b, &net));
        id += 3;
        y += 500 * MIL;
    }
    let mut p = project(sheet(1, "Power", items));
    p.sheets.push(supply(9, "Supply", &["V0", "V1", "V2", "V3", "V4", "V5"]).into());
    let imp = imported(&p);
    assert!(said(&imp.warnings).is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.info.len(), 1, "{:?}", imp.info);
    assert!(imp.info[0].contains("6 nets") && imp.info[0].contains("V0") && imp.info[0].contains("Power") && imp.info[0].contains("no board"), "{}", imp.info[0]);
}
