//! Import warns about imported Altium nets that have a power port and a port (or the sheet entry
//! made from it) on one sheet, where Altium may keep the net local (#117).

use coppercraft_altium_import::import;
use coppercraft_model::Project;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::sch::{Item, Kind, Port, PortIo, PowerPort, Sheet, SheetEntry, SheetSymbol, Side};
use coppercraft_model::Id;

const MIL: i64 = 25_400;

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

fn written_and_imported(p: &Project) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    coppercraft_altium_import::writeback::export_new(p, tmp.path()).unwrap();
    import(&tmp.path().join("P.PrjPcb")).unwrap().warnings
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

fn said(warnings: &[String]) -> Vec<&String> {
    warnings.iter().filter(|w| w.contains("power port")).collect()
}

#[test]
fn a_net_with_a_power_port_and_a_port_on_one_sheet_is_named_once() {
    let (a, b) = (pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL));
    let (c, d) = (pt(1000 * MIL, 2000 * MIL), pt(3000 * MIL, 2000 * MIL));
    let mut p = one_sheet_with_a_power_port_and_a_port_on(a, b, "VIN");
    let items = &mut p.sheets[0].items;
    items.push(wire(4, c, d).into());
    items.push(power(5, c, "VIN").into());
    items.push(port(6, d, "VIN").into());
    p.sheets.push(supply(9, "Supply", &["VIN"]).into());
    let warnings = written_and_imported(&p);
    let found = said(&warnings);
    assert_eq!(found.len(), 1, "{warnings:?}");
    let w = found[0];
    assert!(w.contains("VIN") && w.contains("Power") && w.contains("Altium's netlist") && w.contains("remove one of the two"), "{w}");
}

#[test]
fn a_power_port_beside_a_sheet_entry_made_from_a_port_is_named() {
    let entry = SheetEntry { name: "VIN".into(), side: Side::Right, ..Default::default() };
    let symbol = SheetSymbol { at: pt(1000 * MIL, 3000 * MIL), size: pt(1000 * MIL, 1000 * MIL), name: "Child".into(), file: "Child.SchDoc".into(), entries: vec![entry], ..Default::default() };
    let at = coppercraft_connect::entry_point(&symbol, &symbol.entries[0]);
    let power_at = pt(at.x + 1000 * MIL, at.y);
    let top = sheet(1, "Top", vec![wire(1, at, power_at), power(2, power_at, "VIN"), item(3, Kind::SheetSymbol(symbol))]);
    let child = sheet(2, "Child", vec![port(1, pt(1000 * MIL, 1000 * MIL), "VIN")]);
    let mut p = project(top);
    p.sheets.push(child.into());
    p.sheets.push(supply(9, "Supply", &["VIN"]).into());
    let warnings = written_and_imported(&p);
    let found = said(&warnings);
    assert_eq!(found.len(), 1, "{warnings:?}");
    assert!(found[0].contains("VIN") && found[0].contains("Top"), "{}", found[0]);
}

#[test]
fn a_net_with_no_power_port_on_another_sheet_says_nothing() {
    let p = one_sheet_with_a_power_port_and_a_port_on(pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL), "VIN");
    let warnings = written_and_imported(&p);
    assert!(said(&warnings).is_empty(), "{warnings:?}");
}

#[test]
fn strict_hierarchical_keeps_power_ports_on_their_own_sheet() {
    let mut p = one_sheet_with_a_power_port_and_a_port_on(pt(1000 * MIL, 1000 * MIL), pt(3000 * MIL, 1000 * MIL), "VIN");
    p.sheets.push(supply(9, "Supply", &["VIN"]).into());
    p.params.push(coppercraft_model::Param { name: coppercraft_connect::SCOPE_PARAM.into(), value: "Strict Hierarchical".into() });
    let warnings = written_and_imported(&p);
    assert!(said(&warnings).is_empty(), "{warnings:?}");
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
    let warnings = written_and_imported(&p);
    assert!(said(&warnings).is_empty(), "{warnings:?}");
}

#[test]
fn more_than_five_nets_are_one_quiet_line() {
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
    let warnings = written_and_imported(&p);
    let found = said(&warnings);
    assert_eq!(found.len(), 1, "{warnings:?}");
    assert!(found[0].contains("6 nets") && found[0].contains("Altium's netlist") && found[0].contains("remove one of the two"), "{}", found[0]);
}
