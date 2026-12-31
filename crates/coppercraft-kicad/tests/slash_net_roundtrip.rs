//! Two distinct nets whose names differ only by KiCad's slash escape stay apart through KiCad files.

mod common;
use common::*;
use coppercraft_model::Project;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::sch::{Kind, Port, PortIo, Sheet, SheetEntry, SheetSymbol, Side};
use coppercraft_model::Id;
use std::collections::{BTreeMap, BTreeSet};

type Group = BTreeSet<String>;

fn group(pins: &[&str]) -> Group {
    pins.iter().map(|p| p.to_string()).collect()
}

fn nets(p: &Project) -> BTreeMap<String, Group> {
    coppercraft_connect::netlist(p)
        .nets
        .into_iter()
        .filter(|n| n.pins.len() > 1)
        .map(|n| (n.name, n.pins.into_iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()))
        .collect()
}

/// Two ordinary pairs of pins, one labelled `A/B` and one `A{slash}B`.
fn design() -> Project {
    let at = |x: f64, y: f64| pt(mm(x), mm(y));
    let items = vec![
        item(1, Kind::Component(resistor("R1", "1k", at(100.0, 100.0), "uid-R1"))),
        item(2, Kind::Component(resistor("R2", "1k", at(100.0, 90.0), "uid-R2"))),
        wire(3, at(105.08, 100.0), at(120.0, 100.0)),
        wire(4, at(105.08, 90.0), at(110.0, 90.0)),
        wire(5, at(110.0, 90.0), at(110.0, 100.0)),
        label(6, at(120.0, 100.0), "A/B"),
        item(11, Kind::Component(resistor("R3", "1k", at(100.0, 60.0), "uid-R3"))),
        item(12, Kind::Component(resistor("R4", "1k", at(100.0, 50.0), "uid-R4"))),
        wire(13, at(105.08, 60.0), at(120.0, 60.0)),
        wire(14, at(105.08, 50.0), at(110.0, 50.0)),
        wire(15, at(110.0, 50.0), at(110.0, 60.0)),
        label(16, at(120.0, 60.0), "A{slash}B"),
    ];
    let sheet = Sheet { id: Id(1), name: "A".into(), file: "A.SchDoc".into(), size: at(297.0, 210.0), items: items.into_iter().map(Into::into).collect(), ..Default::default() };
    let mut p = Project::new("demo");
    p.sheets = vec![sheet.into()];
    p
}

/// A sheet with one pair of pins per name, each on its own labelled net.
fn labels_sheet(id: u64, name: &str, names: &[&str], mut next: u64) -> Sheet {
    let at = |x: f64, y: f64| pt(mm(x), mm(y));
    let mut items = vec![];
    for (k, text) in names.iter().enumerate() {
        let y = 190.0 - 20.0 * k as f64;
        let (a, b) = (format!("R{}", 2 * k + 1), format!("R{}", 2 * k + 2));
        items.push(item(next, Kind::Component(resistor(&a, "1k", at(100.0, y), &format!("uid-{a}")))));
        next += 1;
        items.push(item(next, Kind::Component(resistor(&b, "1k", at(100.0, y - 10.0), &format!("uid-{b}")))));
        next += 1;
        items.push(wire(next, at(105.08, y), at(120.0, y)));
        next += 1;
        items.push(wire(next, at(105.08, y - 10.0), at(110.0, y - 10.0)));
        next += 1;
        items.push(wire(next, at(110.0, y - 10.0), at(110.0, y)));
        next += 1;
        items.push(label(next, at(120.0, y), text));
        next += 1;
    }
    Sheet { id: Id(id), name: name.into(), file: format!("{name}.SchDoc"), size: at(297.0, 210.0), items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

fn pair_groups(count: usize) -> BTreeSet<Group> {
    (0..count).map(|k| BTreeSet::from([format!("R{}.2", 2 * k + 1), format!("R{}.2", 2 * k + 2)])).collect()
}

fn round_trip_groups(p: &Project, tag: &str) -> BTreeSet<Group> {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
    std::fs::remove_dir_all(&dir).ok();
    nets(&back).into_values().collect()
}

#[test]
fn slash_and_escaped_nets_keep_their_groups_through_a_round_trip() {
    let p = design();
    let want = BTreeMap::from([
        ("A/B".to_string(), group(&["R1.2", "R2.2"])),
        ("A{slash}B".to_string(), group(&["R3.2", "R4.2"])),
    ]);
    assert_eq!(nets(&p), want, "the source pins must start in two separate nets");
    let dir = temp_dir("slash-roundtrip");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
    std::fs::remove_dir_all(&dir).ok();
    let want_groups: BTreeSet<Group> = want.into_values().collect();
    let got_groups: BTreeSet<Group> = nets(&back).into_values().collect();
    assert_eq!(got_groups, want_groups, "export and re-import merged the two nets: {:?}", nets(&back));
}

#[test]
fn private_use_and_escaped_names_keep_their_groups_through_a_round_trip() {
    let names = [
        "A/B", "A{slash}B", "A{brace}B", "A\u{e000}B", "A\u{e001}B",
        "A{slash}\u{e000}B", "{{slash}}", "A{brace}slash}B", "{{brace}\u{e000}}",
    ];
    let mut p = Project::new("demo");
    p.sheets = vec![labels_sheet(1, "A", &names, 1).into()];
    let want = pair_groups(names.len());
    assert_eq!(nets(&p).into_values().collect::<BTreeSet<_>>(), want, "the source pins must start in separate nets: {:?}", nets(&p));
    assert_eq!(round_trip_groups(&p, "private-use-roundtrip"), want, "export and re-import merged nets with private-use characters or escapes");
}

#[test]
fn nested_sheet_names_keep_private_use_and_escapes_apart_through_a_round_trip() {
    let names = ["A/B", "A{slash}B", "A\u{e000}B", "A{brace}B", "A{slash}\u{e001}B"];
    let symbol = SheetSymbol {
        at: pt(mm(150.0), mm(100.0)),
        size: pt(mm(30.0), mm(20.0)),
        name: "Child".into(),
        file: "Child.SchDoc".into(),
        ..Default::default()
    };
    let top = Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: pt(mm(297.0), mm(210.0)), items: vec![item(1, Kind::SheetSymbol(symbol)).into()], ..Default::default() };
    let mut p = Project::new("demo");
    p.sheets = vec![labels_sheet(2, "Child", &names, 10).into(), top.into()];
    let want = pair_groups(names.len());
    assert_eq!(nets(&p).into_values().collect::<BTreeSet<_>>(), want, "the source pins must start in separate nets: {:?}", nets(&p));
    assert_eq!(round_trip_groups(&p, "nested-private-use-roundtrip"), want, "export and re-import merged nested nets with private-use characters or escapes");
}

/// One pin on the child sheet and one on the top sheet, joined only through a port and its entry.
fn hierarchical_design(names: &[&str]) -> Project {
    let at = |x: f64, y: f64| pt(mm(x), mm(y));
    let (mut child_items, mut top_items, mut entries) = (vec![], vec![], vec![]);
    let mut next = 1;
    for (k, name) in names.iter().enumerate() {
        let y = 190.0 - 20.0 * k as f64;
        let child = format!("R{}", 2 * k + 1);
        child_items.push(item(next, Kind::Component(resistor(&child, "1k", at(100.0, y), &format!("uid-{child}")))));
        next += 1;
        child_items.push(wire(next, at(90.0, y), at(94.92, y)));
        next += 1;
        child_items.push(item(next, Kind::Port(Port { at: at(80.0, y), name: (*name).into(), io: PortIo::Bidirectional, width: mm(10.0), height: mm(2.0), vertical: false, ..Default::default() })));
        next += 1;
        let top = format!("R{}", 2 * k + 2);
        top_items.push(item(next, Kind::Component(resistor(&top, "1k", at(60.0, y), &format!("uid-{top}")))));
        next += 1;
        top_items.push(wire(next, at(65.08, y), at(150.0, y)));
        next += 1;
        entries.push(SheetEntry { name: (*name).into(), side: Side::Left, offset: mm(10.0 + 20.0 * k as f64), io: PortIo::Bidirectional, ..Default::default() });
    }
    let symbol = SheetSymbol { at: at(150.0, 200.0), size: pt(mm(30.0), mm(20.0 * names.len() as f64)), name: "Child".into(), file: "Child.SchDoc".into(), entries, ..Default::default() };
    top_items.push(item(next, Kind::SheetSymbol(symbol)));
    let child = Sheet { id: Id(2), name: "Child".into(), file: "Child.SchDoc".into(), size: at(297.0, 210.0), items: child_items.into_iter().map(Into::into).collect(), ..Default::default() };
    let top = Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: at(297.0, 210.0), items: top_items.into_iter().map(Into::into).collect(), ..Default::default() };
    let mut p = Project::new("demo");
    p.sheets = vec![child.into(), top.into()];
    p
}

fn hierarchical_groups(count: usize) -> BTreeSet<Group> {
    (0..count).map(|k| BTreeSet::from([format!("R{}.1", 2 * k + 1), format!("R{}.2", 2 * k + 2)])).collect()
}

#[test]
fn hierarchical_labels_keep_escaped_and_unicode_names_apart_through_a_round_trip() {
    let names = [
        "A/B", "A{slash}B", "A{brace}B", "A{slash}\u{e000}B", "A{brace}slash}B",
        "{{slash}}", "A\u{e000}B", "A\u{e001}B", "A{slash}\u{03a9}B",
    ];
    let p = hierarchical_design(&names);
    let want = hierarchical_groups(names.len());
    assert_eq!(nets(&p).into_values().collect::<BTreeSet<_>>(), want, "the source pins must start in separate hierarchical nets: {:?}", nets(&p));
    assert_eq!(round_trip_groups(&p, "hier-labels-roundtrip"), want, "export and re-import merged hierarchical nets with literal escape words or Unicode");
}
