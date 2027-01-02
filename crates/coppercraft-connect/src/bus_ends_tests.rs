//! Buses through ports and sheet entries: which members are one net.

use super::*;
use coppercraft_model::Id;
use coppercraft_model::geom::{Placement, mil, pt};
use coppercraft_model::sch::{Component, Item, Label, Port, PortIo, Sheet, Side};

/// A bus: its net labels, the wires that enter it as (net label, part), and what else is on it: a
/// port `D[0..1]`, or `A:D[0..1]` for that entry of the sheet symbol of sheet A.
struct Bus<'a>(&'a [&'a str], &'a [(&'a str, &'a str)], &'a [&'a str]);

fn add(s: &mut Sheet, kind: Kind) {
    let id = Id(s.items.len() as u64 + 1);
    s.items.push(Item { id, origin: None, style: Default::default(), kind }.into());
}

fn at(x: f64, y: f64) -> Point {
    pt(mil(x), mil(y))
}

fn label(s: &mut Sheet, text: &str, at: Point) {
    add(s, Kind::NetLabel(Label { at, text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
}

fn sheet(name: &str, buses: &[Bus]) -> Sheet {
    let mut s = Sheet { name: name.into(), file: format!("{name}.SchDoc"), ..Default::default() };
    for (k, Bus(labels, wires, ends)) in buses.iter().enumerate() {
        let x = 5000.0 * k as f64;
        add(&mut s, Kind::Bus { points: vec![at(x, 0.0), at(x, 9000.0)], style: Default::default() });
        for (i, l) in labels.iter().enumerate() {
            label(&mut s, l, at(x, 100.0 * i as f64 + 50.0));
        }
        for (i, (net, part)) in wires.iter().enumerate() {
            let y = 1000.0 + 300.0 * i as f64;
            add(&mut s, Kind::BusEntry { a: at(x, y), b: at(x + 100.0, y + 100.0) });
            add(&mut s, Kind::Wire { points: vec![at(x + 100.0, y + 100.0), at(x + 800.0, y + 100.0)], style: Default::default() });
            label(&mut s, net, at(x + 300.0, y + 100.0));
            resistor(&mut s, part, at(x + 1000.0, y + 100.0));
        }
        for (i, end) in ends.iter().enumerate() {
            let y = 5000.0 + 1000.0 * i as f64;
            add(&mut s, match end.split_once(':') {
                Some((child, entry)) => symbol(child, entry, at(x, y)),
                None => Kind::Port(Port { at: at(x, y), name: (*end).into(), io: PortIo::Bidirectional, width: mil(100.0), height: mil(100.0), ..Default::default() }),
            });
        }
    }
    s
}

/// A symbol of the sheet `child` with its one entry at `at`.
fn symbol(child: &str, entry: &str, at: Point) -> Kind {
    let entry = SheetEntry { name: entry.into(), side: Side::Left, offset: mil(200.0), io: PortIo::Bidirectional, ..Default::default() };
    Kind::SheetSymbol(SheetSymbol { at: pt(at.x, at.y + mil(200.0)), size: pt(mil(800.0), mil(600.0)), name: child.into(), file: format!("{child}.SchDoc"), entries: vec![entry], ..Default::default() })
}

/// A resistor with its pin 1 200 mil left of `at`.
fn resistor(s: &mut Sheet, designator: &str, at: Point) {
    let symbol = coppercraft_parts::Library::default().get("RES-0603").unwrap().symbol.clone();
    add(s, Kind::Component(Component {
        designator: designator.into(), part: 1, part_count: 1, placement: Placement { at, rotation: 0.0, mirror: false }, symbol, lib_ref: "RES-0603".into(),
        description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
    }));
}

fn project(sheets: Vec<Sheet>) -> Project {
    let mut p = Project::new("t");
    p.sheets = sheets.into_iter().map(Into::into).collect();
    p
}

/// The parts that are on one net, as `a0 m0`, in order; and the warnings, but for a net with two names.
fn read(p: &Project) -> (Vec<String>, Vec<String>) {
    let n = netlist(p);
    let mut nets: Vec<String> = n.nets.iter().map(|n| n.pins.iter().filter(|p| p.pin == "1").map(|p| p.designator.as_str()).collect::<Vec<_>>()).filter(|n| n.len() > 1).map(|n| n.join(" ")).collect();
    nets.sort();
    (nets, n.warnings.into_iter().filter(|w| !w.contains(" also named ")).collect())
}

fn nets(sheets: Vec<Sheet>) -> (Vec<String>, Vec<String>) {
    read(&project(sheets))
}

/// The same for a project from Altium.
fn altium(mut sheets: Vec<Sheet>) -> (Vec<String>, Vec<String>) {
    sheets[0].imported = 1;
    nets(sheets)
}

/// Where the export says that Altium makes other nets.
fn differs(sheets: Vec<Sheet>) -> Vec<String> {
    netlist(&project(sheets)).altium_differs.into_iter().collect()
}

/// A sheet with one bus `name` on a port of that name, and the parts `a0`, `a1`... on its nets.
fn child(sheet_name: &str, name: &str) -> Sheet {
    let nets = expand(name);
    let parts: Vec<String> = (0..nets.len()).map(|i| format!("{}{i}", sheet_name.to_lowercase())).collect();
    let wires: Vec<(&str, &str)> = nets.iter().zip(&parts).map(|(n, p)| (n.as_str(), p.as_str())).collect();
    sheet(sheet_name, &[Bus(&[name], &wires, &[name])])
}

/// The top's bus `label` with parts t0, t1... on its nets, on the entry `entry` of sheet A.
fn below(label: &str, entry: &str) -> Vec<Sheet> {
    let (nets_, parts) = (expand(label), ["t0", "t1", "t2", "t3"]);
    let wires: Vec<(&str, &str)> = nets_.iter().map(String::as_str).zip(parts).collect();
    vec![sheet("Top", &[Bus(&[label], &wires, &[&format!("A:{entry}")])]), child("A", entry)]
}

const NONE: [String; 0] = [];

#[test]
fn two_entries_of_one_name_follow_their_own_buses() {
    let top = |a: &[&str], b: &[&str]| sheet("Top", &[Bus(a, &[("MA0", "p0"), ("MA1", "p1")], &["A:D[0..1]"]), Bus(b, &[("MB0", "q0"), ("MB1", "q1")], &["B:D[0..1]"])]);
    let children = || [child("A", "D[0..1]"), child("B", "D[0..1]")];
    let (n, w) = nets([top(&["MA[0..1]"], &["MB[0..1]"])].into_iter().chain(children()).collect());
    assert_eq!(n, ["a0 p0", "a1 p1", "b0 q0", "b1 q1"]);
    assert_eq!(w, NONE);
    // Without the labels nothing says which wire is which, and still the two are apart.
    let (n, w) = nets([top(&[], &[])].into_iter().chain(children()).collect());
    assert_eq!(n, NONE);
    assert!(w.len() == 2 && w[0].contains("has no net label, so MA0 on it does not join D[0..1]"), "{w:?}");
}

#[test]
fn a_bus_with_no_label_joins_its_entries_by_place() {
    let top = |ends: &[&str]| sheet("Top", &[Bus(&[], &[], ends)]);
    let two = |a: &str, b: &str| vec![top(&[&format!("A:{a}"), &format!("B:{b}")]), child("A", a), child("B", b)];
    let run = |a: &str, b: &str| nets(two(a, b));
    assert_eq!(run("TXD[0..1]", "RXD[0..1]"), (vec!["a0 b0".into(), "a1 b1".into()], vec![]));
    assert_eq!(run("TXD[0..1]", "RXD[1..0]").0, ["a0 b0", "a1 b1"], "a1 is TXD1 and b1 is RXD0");
    // One name goes by number, b0 is D1, but not in Altium.
    assert_eq!(altium(two("D[0..1]", "D[1..0]")).0, ["a0 b0", "a1 b1"]);
    assert!(differs(two("D[0..1]", "D[1..0]"))[0].contains("sheet entry D[1..0] at") && differs(two("TXD[0..1]", "RXD[1..0]")).is_empty());
    assert_eq!(run("D[0..1]", "D[1..0]").0, ["a0 b1", "a1 b0"]);
    let (n, w) = run("TXD[0..1]", "RXD[0..3]");
    assert_eq!(n, ["a0 b0", "a1 b1"]);
    assert!(w.len() == 1 && w[0].contains("RXD[0..3] at") && w[0].contains("on a bus with TXD[0..1] of 2, so 2 nets of the sheet entry (RXD2 to RXD3) join nothing"), "{w:?}");
    // Nothing in common: apart here, and in Altium DE0 is on DE2.
    let (n, w) = run("DE[0..1]", "DE[2..3]");
    assert_eq!(n, NONE);
    assert!(w.len() == 2 && w[0].contains("none of its nets join"), "{w:?}");
    let (n, w) = altium(two("DE[0..1]", "DE[2..3]"));
    assert_eq!(n, ["a0 b0", "a1 b1"]);
    assert!(w.len() == 1 && w[0].contains("so DE0 and DE2 are shorted together"), "{w:?}");
    // Two halves of a wider bus.
    let (n, w) = nets(vec![top(&["A:D[0..1]", "B:D[2..3]", "C:D[0..3]"]), child("A", "D[0..1]"), child("B", "D[2..3]"), child("C", "D[0..3]")]);
    assert_eq!((n, w), (vec!["a0 c0".into(), "a1 c1".into(), "b0 c2".into(), "b1 c3".into()], vec![]));
}

/// Each case in a project made here and in one from Altium (see tests/bus_entries of
/// coppercraft-altium-import), with what the warning says.
#[test]
fn one_name_joins_by_number_here_and_by_place_in_altium() {
    let place = ["a0 t0", "a1 t1"];
    for (label, entry, here, says, in_altium) in [
        ("MA[0..1]", "D[0..1]", place, None, None),
        ("MA[8..9]", "D[0..1]", place, None, None),
        ("MA[1..0]", "D[0..1]", place, None, None),
        ("d[0..1]", "D[0..1]", place, None, None),
        ("D[1..0]", "D[0..1]", ["a0 t1", "a1 t0"], None, Some("D0 of the sheet entry joins D1 of the bus")),
        ("D[0..3]", "D[2..3]", ["a0 t2", "a1 t3"], None, Some("D2 of the sheet entry joins D0 of the bus")),
        ("D[0..1]", "D[8..9]", place, Some("D8 of the sheet entry joins D0 of the bus"), Some("D8 of the sheet entry joins D0 of the bus")),
    ] {
        for ((n, w), nets, says) in [(nets(below(label, entry)), here, says), (altium(below(label, entry)), place, in_altium)] {
            assert_eq!(n, nets, "{label} {entry}");
            let w: Vec<_> = w.iter().filter(|w| !w.contains("is also spelled") && !w.contains("of the bus (D2 to D3) join nothing")).collect();
            assert_eq!(w.len(), says.is_some() as usize, "{w:?}");
            assert!(says.is_none_or(|m| w[0].contains(m) && w[0].contains(&format!("sheet entry {entry} at")) && w[0].contains("on Top (opens A)") && w[0].contains(label)), "{w:?}");
        }
        let d = differs(below(label, entry));
        assert_eq!(d.len(), (here != place) as usize, "{d:?}");
        assert!(d.iter().all(|d| d.contains(&format!("a net label {entry}")) && d.contains(&format!("labelled {label}"))), "{d:?}");
    }
    assert_eq!(nets(below("MA[3..3]", "D[0..0]")), (vec!["a0 t0".into()], vec![]));
    let mut from_altium = below("D[1..0]", "D[0..1]");
    from_altium[1].imported = 1;
    assert_eq!(nets(from_altium.clone()).0, place, "one sheet from Altium is enough");
    assert!(differs(from_altium).is_empty());
}

#[test]
fn nets_left_over_are_said() {
    for (label, entry, open) in [
        ("MA[0..1]", "D[0..3]", "has 4 nets and is on a bus labelled MA[0..1] of 2, so 2 nets of the sheet entry (D2 to D3) join nothing"),
        ("D[0..1]", "D[0..3]", "2 nets of the sheet entry (D2 to D3) join nothing"),
        ("MA[0..2]", "D[0..1]", "MA2 of the bus joins nothing"),
    ] {
        for (n, w) in [nets(below(label, entry)), altium(below(label, entry))] {
            assert_eq!(n, ["a0 t0", "a1 t1"], "{label} {entry}");
            assert!(w.len() == 1 && w[0].contains(open), "{w:?}");
        }
    }
    assert_eq!(nets(below("D[0..3]", "D[0..1]")), (vec!["a0 t0".into(), "a1 t1".into()], vec![]), "a part of the bus with its own numbers");
}

/// Two halves of a bus on one piece of it: Altium puts both on its first nets.
#[test]
fn halves_of_a_bus_are_shorted_in_altium_only() {
    let wires = [("D0", "t0"), ("D1", "t1"), ("D2", "t2"), ("D3", "t3")];
    let sheets = || vec![sheet("Top", &[Bus(&["D[0..3]"], &wires, &["A:D[0..1]", "B:D[2..3]"])]), child("A", "D[0..1]"), child("B", "D[2..3]")];
    assert_eq!(nets(sheets()), (vec!["a0 t0".into(), "a1 t1".into(), "b0 t2".into(), "b1 t3".into()], vec![]));
    assert!(differs(sheets()).len() == 1 && differs(sheets())[0].contains("D[2..3] at"));
    let (n, w) = altium(sheets());
    assert_eq!(n, ["a0 b0 t0", "a1 b1 t1"]);
    assert_eq!(w.len(), 1, "{w:?}");
    for says in ["sheet entry D[0..1] at", "(opens A)", "sheet entry D[2..3] at", "(opens B)", "labelled D[0..3]", "so D0 and D2 are shorted together", "2 nets of the bus (D2 to D3) join nothing"] {
        assert!(w[0].contains(says), "{says}: {w:?}");
    }
}

/// One bus with the labels D[0..3] and D[2..3]: Altium follows both.
#[test]
fn two_labels_on_a_bus_short_it_in_altium_only() {
    let sheets = || vec![sheet("Top", &[Bus(&["D[0..3]", "D[2..3]"], &[("D0", "t0"), ("D2", "t2")], &["A:D[0..1]"])]), child("A", "D[0..1]")];
    assert_eq!(nets(sheets()).0, ["a0 t0"]);
    let (n, w) = altium(sheets());
    assert_eq!(n, ["a0 t0 t2"]);
    assert!(w.len() == 1 && w[0].contains("sheet entry D[0..1] at") && w[0].contains("is on the bus names D[0..3] and D[2..3]") && w[0].contains("D0 and D2 are shorted together"), "{w:?}");
}

/// One end has two shorted pairs from two labels; saying the first does not hide the second.
#[test]
fn a_second_short_on_a_bus_end_is_still_said_when_the_first_is() {
    let (n, w) = altium(vec![sheet("Top", &[Bus(&["D[0..3]", "D[2..3]"], &[], &["D[0..3]"])])]);
    assert_eq!(n, NONE);
    let w = shorted(&w);
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w.iter().any(|w| w.contains("D0 and D2 are shorted together")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("D1 and D3 are shorted together")), "{w:?}");
}

/// A port with a bus on each end is on both, whichever is on the left, and it is said that this
/// joins their nets. Altium was not asked about this one.
#[test]
fn a_port_joins_the_buses_on_both_its_ends() {
    for (left, right) in [("MA", "MB"), ("D", "MB")] {
        let ranges = [format!("{left}[0..1]"), format!("{right}[0..1]")];
        let names: Vec<String> = [left, right].iter().flat_map(|n| [format!("{n}0"), format!("{n}1")]).collect();
        let mut a = sheet("A", &[Bus(&[&ranges[0]], &[(&names[0], "a0"), (&names[1], "a1")], &["D[0..1]"]), Bus(&[&ranges[1]], &[(&names[2], "b0"), (&names[3], "b1")], &[])]);
        for i in &mut a.items {
            if let Kind::Port(p) = &mut i.kind {
                p.width = mil(5000.0);
            }
        }
        let sheets = || vec![sheet("Top", &[Bus(&["D[0..1]"], &[("D0", "t0"), ("D1", "t1")], &["A:D[0..1]"])]), a.clone()];
        for (n, w) in [nets(sheets()), altium(sheets())] {
            assert_eq!(n, ["a0 b0 t0", "a1 b1 t1"], "{left} {right}");
            let w: Vec<_> = w.iter().filter(|w| w.contains(crate::bus_ends::SHORTED)).collect();
            assert!(w.len() == 1 && w[0].contains("port D[0..1] at") && w[0].contains(&ranges[0]) && w[0].contains(&ranges[1]) && w[0].contains(&format!("{left}0 and {right}0")), "{w:?}");
        }
    }
}

/// The wires with the entry's names are on another bus: the entry stays apart, and that is said.
#[test]
fn an_entry_that_joins_nothing_is_said() {
    for labels in [&[][..], &["D"]] {
        let sheets = || vec![sheet("Top", &[Bus(labels, &[], &["A:D[0..1]"]), Bus(&[], &[("D0", "t0"), ("D1", "t1")], &[])]), child("A", "D[0..1]")];
        for (n, w) in [nets(sheets()), altium(sheets())] {
            assert_eq!(n, NONE);
            assert!(w.len() == 1 && w[0].contains("sheet entry D[0..1] at") && w[0].contains("none of its nets join"), "{w:?}");
        }
    }
}

/// What the warning says to do: a piece of bus with the entry's range joins by number.
#[test]
fn a_piece_of_bus_of_its_own_joins_by_number() {
    let top = sheet("Top", &[Bus(&["D[0..3]"], &[("D0", "t0"), ("D1", "t1"), ("D2", "t2"), ("D3", "t3")], &[]), Bus(&["D[2..3]"], &[], &["A:D[2..3]"])]);
    assert_eq!(nets(vec![top, child("A", "D[2..3]")]), (vec!["a0 t2".into(), "a1 t3".into()], vec![]));
}

#[test]
fn a_bus_with_several_other_names_joins_nothing() {
    // Two names of the right width, neither the entry's.
    let two = |labels: &[&str]| nets(vec![sheet("Top", &[Bus(labels, &[("MA0", "t0"), ("MB1", "t1")], &["A:D[0..1]"])]), child("A", "D[0..1]")]);
    let (n, w) = two(&["MA[0..1]", "MB[0..1]"]);
    assert_eq!(n, NONE);
    assert!(w.len() == 1 && w[0].contains("labelled MA[0..1] and MB[0..1], so none of its nets join"), "{w:?}");
    // One of another width is no candidate.
    assert_eq!(two(&["MA[0..1]", "MB[0..7]"]), (vec!["a0 t0".into()], vec![]));
}

#[test]
fn an_entry_with_nothing_drawn_on_it_joins_nothing() {
    let mut top = sheet("Top", &[Bus(&["D[0..1]"], &[("D0", "t0"), ("D1", "t1")], &["A:D[0..1]"])]);
    let run = |top: &Sheet| nets(vec![top.clone(), child("A", "D[0..1]")]);
    assert_eq!(run(&top).0, ["a0 t0", "a1 t1"]);
    for i in &mut top.items {
        if let Kind::SheetSymbol(s) = &mut i.kind {
            s.at.x -= mil(3000.0);
        }
    }
    let (n, w) = run(&top);
    assert_eq!(n, NONE);
    assert!(w.len() == 1 && w[0].contains("not drawn on a bus at both ends, so its nets are not joined"), "{w:?}");
}

/// The port of the middle sheet and its own entry are on one bus, and the child's bus has a name of its own.
#[test]
fn a_bus_goes_down_two_sheets_through_other_names() {
    let top = sheet("Top", &[Bus(&["M[4..5]"], &[("M4", "t0"), ("M5", "t1")], &["Mid:Q[0..1]"])]);
    let inner = |labels: &[&str]| sheet("Mid", &[Bus(labels, &[], &["Q[0..1]", "A:D[0..1]"])]);
    let low = || sheet("A", &[Bus(&["MEM[0..1]"], &[("MEM0", "a0"), ("MEM1", "a1")], &["D[0..1]"])]);
    for labels in [&[][..], &["Z[1..2]"]] {
        assert_eq!(nets(vec![top.clone(), inner(labels), low()]), (vec!["a0 t0".into(), "a1 t1".into()], vec![]));
    }
}

/// One sheet used twice: each use has the nets of its own bus.
#[test]
fn each_use_of_a_repeated_sheet_follows_its_own_bus() {
    let mut top = sheet("Top", &[Bus(&["MA[0..1]"], &[("MA0", "p0"), ("MA1", "p1")], &["A:D[0..1]"]), Bus(&["MB[0..1]"], &[("MB0", "q0"), ("MB1", "q1")], &["A:D[0..1]"])]);
    for (k, i) in top.items.iter_mut().filter(|i| matches!(i.kind, Kind::SheetSymbol(_))).enumerate() {
        let Kind::SheetSymbol(s) = &mut i.kind else { continue };
        s.name = ["One", "Two"][k].into();
    }
    let (n, w) = nets(vec![top, child("A", "D[0..1]")]);
    assert_eq!(w, NONE);
    let ends: Vec<(char, char)> = n.iter().map(|n| (n.chars().next().unwrap(), n.chars().last().unwrap())).collect();
    assert_eq!((n.len(), ends), (4, vec![('a', '0'), ('a', '0'), ('a', '1'), ('a', '1')]), "{n:?}");
}

/// Global net labels reach every sheet by themselves, and a bus still carries other names.
#[test]
fn with_global_labels_the_bus_still_says_the_nets() {
    let mut p = project(vec![sheet("Top", &[Bus(&["MA[0..1]"], &[("MA0", "t0"), ("MA1", "t1")], &["A:D[0..1]"])]), child("A", "D[0..1]")]);
    p.params = vec![coppercraft_model::Param { name: SCOPE_PARAM.into(), value: "Global".into() }];
    assert_eq!(read(&p), (vec!["a0 t0".into(), "a1 t1".into()], vec![]));
}

/// A wire on one net of the bus, and an off-sheet connector on that wire, are on the entry's net.
#[test]
fn single_nets_of_the_bus_go_on_from_it() {
    let mut top = sheet("Top", &[Bus(&["MA[0..1]"], &[("MA0", "t0")], &["A:D[0..1]"])]);
    let mut other = Sheet { name: "Other".into(), ..Default::default() };
    for (s, x) in [(&mut top, 200.0), (&mut other, 0.0)] {
        add(s, Kind::Port(Port { at: at(x, 1100.0), name: "OUT".into(), io: PortIo::OffSheet, ..Default::default() }));
    }
    resistor(&mut other, "o0", at(200.0, 1100.0));
    assert_eq!(nets(vec![top, child("A", "D[0..1]"), other]), (vec!["a0 o0 t0".into()], vec![]));
}

/// The nets a directive on a bus with no label sets are those of the entry.
#[test]
fn a_directive_on_an_unlabelled_bus_sets_the_entrys_nets() {
    let mut top = sheet("Top", &[Bus(&[], &[], &["A:TXD[0..1]", "B:RXD[0..1]"])]);
    add(&mut top, Kind::ParameterSet(coppercraft_model::sch::ParameterSet { at: at(0.0, 3000.0), params: vec![coppercraft_model::Param { name: "ClassName".into(), value: "Fast".into() }], ..Default::default() }));
    let n = netlist(&project(vec![top, child("A", "TXD[0..1]"), child("B", "RXD[0..1]")]));
    let got: Vec<(&str, Vec<(&str, &str)>)> = n.params.iter().map(|(k, ps)| (k.as_str(), ps.iter().map(|p| (p.name.as_str(), p.value.as_str())).collect())).collect();
    assert_eq!(got, vec![("RXD0", vec![("ClassName", "Fast")]), ("RXD1", vec![("ClassName", "Fast")])], "{:?} {:?}", n.params, n.warnings);
}

/// Two sheets with no symbols: the port D[0..1] on buses of the names `a` and `b`, in `scope`.
fn by_port(scope: &str, io: PortIo, a: &str, b: &str) -> (Vec<String>, Vec<String>) {
    let one = |name: &str, bus: &str, parts: [&str; 2]| {
        let nets = expand(bus);
        let mut s = sheet(name, &[Bus(&[bus], &[(&nets[0], parts[0]), (&nets[1], parts[1])], &["D[0..1]"])]);
        for i in &mut s.items {
            if let Kind::Port(p) = &mut i.kind {
                p.io = io;
            }
        }
        s
    };
    let mut p = project(vec![one("A", a, ["a0", "a1"]), one("B", b, ["b0", "b1"])]);
    p.params = vec![coppercraft_model::Param { name: SCOPE_PARAM.into(), value: scope.into() }];
    read(&p)
}

#[test]
fn ports_that_join_by_name_follow_their_buses_too() {
    let both = (vec!["a0 b0".to_string(), "a1 b1".to_string()], vec![]);
    for (scope, io) in [("Flat", PortIo::Bidirectional), ("Global", PortIo::Bidirectional), ("Hierarchical", PortIo::OffSheet), ("Strict Hierarchical", PortIo::OffSheet)] {
        for (a, b) in [("D[0..1]", "D[0..1]"), ("D[0..1]", "MA[0..1]"), ("MA[0..1]", "MB[4..5]")] {
            assert_eq!(by_port(scope, io, a, b), both, "{scope} {a} {b}");
        }
        let (n, w) = by_port(scope, io, "D[0..1]", "MA[0..3]");
        assert_eq!(n, both.0, "{scope}");
        assert!(w.len() == 1 && w[0].contains("port D[0..1] at") && w[0].contains("MA[0..3]"), "{w:?}");
    }
    assert_eq!(by_port("Hierarchical", PortIo::Bidirectional, "D[0..1]", "D[0..1]").0, NONE, "a port joins only its entry");
}

/// One bus with the entries `ranges` of the sheets A, B, C..., drawn in `order`, and `labels`.
fn entries(labels: &[&str], wires: &[(&str, &str)], ranges: &[&str], order: &[usize]) -> Vec<Sheet> {
    let of = |k: usize| ["A", "B", "C", "D"][k];
    let ends: Vec<String> = order.iter().map(|&k| format!("{}:{}", of(k), ranges[k])).collect();
    let top = sheet("Top", &[Bus(labels, wires, &ends.iter().map(String::as_str).collect::<Vec<_>>())]);
    std::iter::once(top).chain(order.iter().map(|&k| child(of(k), ranges[k]))).collect()
}

const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];

fn shorted(w: &[String]) -> Vec<&String> {
    w.iter().filter(|w| w.contains(crate::bus_ends::SHORTED)).collect()
}

/// The entry of another name would join D0 to D7: it stays apart, and the label the message names joins it.
#[test]
fn a_join_by_place_never_shorts_a_bus_joined_by_number() {
    for (ranges, joined, says, label, with_label) in [
        (["W[0..7]", "D[0..7]", "D[7..0]"], (0..8).map(|i| format!("b{i} c{}", 7 - i)).collect::<Vec<_>>(), "is left apart from D[0..7] and D[7..0] on its bus", "D[0..7]", (0..8).map(|i| format!("a{i} b{i} c{}", 7 - i)).collect::<Vec<_>>()),
        (["MB[4..5]", "D[3..0]", "D[0..1]"], vec!["b2 c1".into(), "b3 c0".into()], "is left apart from D[0..1] and D[3..0] on its bus", "D[0..3]", vec!["a0 b3 c0".into(), "a1 b2 c1".into()]),
        (["W[0..1]", "D[0..1]", "D[2..3]"], vec![], "is left apart from D[0..1] and D[2..3] on its bus", "D[0..3]", vec!["a0 b0".into(), "a1 b1".into()]),
    ] {
        for order in ORDERS {
            let (n, w) = nets(entries(&[], &[], &ranges, &order));
            assert_eq!(n, joined, "{ranges:?} {order:?}");
            let apart: Vec<_> = w.iter().filter(|w| w.contains(crate::bus_ends::LEFT_APART)).collect();
            assert!(apart.len() == 1 && shorted(&w).is_empty(), "{w:?}");
            for part in [&format!("sheet entry {} at", ranges[0]), "on Top (opens A)", says, &format!("Put the net label {label} on the bus")] {
                assert!(apart[0].contains(part), "{part}: {w:?}");
            }
            let (n, w) = nets(entries(&[label], &[], &ranges, &order));
            assert_eq!(n, with_label, "{ranges:?} {order:?}");
            assert!(shorted(&w).is_empty(), "{w:?}");
        }
    }
}

#[test]
fn two_names_that_both_run_both_ways_stay_apart() {
    let (n, w) = nets(entries(&[], &[], &["W[0..1]", "W[1..0]", "D[0..1]", "D[1..0]"], &[0, 2, 1, 3]));
    assert_eq!(n, ["a0 b1", "a1 b0", "c0 d1", "c1 d0"]);
    assert!(w.len() == 4 && w.iter().all(|w| w.contains("Put it on a piece of bus of its own")), "{w:?}");
}

/// Entries that agree are joined to every other name, as before, and nothing is said.
#[test]
fn a_clean_bus_of_three_entries_says_nothing_new() {
    for ranges in [["W[0..3]", "D[0..3]", "D[0..3]"], ["W[3..0]", "D[0..3]", "V[4..7]"], ["D[3..0]", "D[0..3]", "D[3..0]"]] {
        for order in ORDERS {
            let (n, w) = nets(entries(&[], &[], &ranges, &order));
            assert!(n.len() == 4 && n.iter().all(|n| n.split(' ').count() == 3), "{ranges:?}: {n:?}");
            assert_eq!(w, NONE);
        }
    }
}

/// Altium joins them all the same, by place and by the labels of the wires, and the short is said once.
#[test]
fn nets_of_one_entry_that_altium_shorts_are_said() {
    let wires = [("D0", "t0"), ("D1", "t1"), ("D2", "t2"), ("D3", "t3")];
    for order in [[0, 1], [1, 0]] {
        let (n, w) = altium(entries(&[], &wires, &["D[0..3]", "D[3..0]"], &order));
        assert_eq!(n, ["a0 a3 b0 b3 t0 t3", "a1 a2 b1 b2 t1 t2"]);
        let w = shorted(&w);
        assert!(w.len() == 1 && w[0].contains("on Top (opens") && (w[0].contains("D0 and D3 are") || w[0].contains("D3 and D0 are")), "{w:?}");
    }
    // By place alone nothing is shorted.
    let (n, w) = altium(entries(&[], &[], &["W[0..3]", "D[0..3]", "D[3..0]"], &[0, 1, 2]));
    assert_eq!(n, ["a0 b0 c0", "a1 b1 c1", "a2 b2 c2", "a3 b3 c3"]);
    assert!(shorted(&w).is_empty(), "{w:?}");
}

/// One bus goes to two sheets, whose labels join them the other way round: no one sheet is at fault.
#[test]
fn a_short_through_several_sheets_is_said() {
    let top = sheet("Top", &[Bus(&["M[0..1]"], &[], &["A:P[0..1]", "B:Q[0..1]"])]);
    let a = sheet("A", &[Bus(&["X[0..1]"], &[("X0", "a0"), ("X1", "a1")], &["P[0..1]"])]);
    let b = sheet("B", &[Bus(&["X[1..0]"], &[], &["Q[0..1]"])]);
    for sheets in [[top.clone(), a.clone(), b.clone()], [b, a, top]] {
        let mut p = project(sheets.into());
        p.params = vec![coppercraft_model::Param { name: SCOPE_PARAM.into(), value: "Global".into() }];
        let (n, w) = read(&p);
        assert_eq!(n, ["a0 a1"]);
        assert_eq!(shorted(&w).len(), 1, "{w:?}");
    }
}

/// Two labels on one wire join two nets of the bus on purpose.
#[test]
fn nets_joined_by_a_wire_are_no_bus_short() {
    for wired in [false, true] {
        let mut sheets = entries(&["D[0..1]"], &[("D0", "t0"), ("D1", "t1")], &["D[0..1]"], &[0]);
        if wired {
            label(&mut sheets[0], "D1", at(500.0, 1100.0));
        }
        for (n, w) in [nets(sheets.clone()), altium(sheets)] {
            assert_eq!(n.len(), if wired { 1 } else { 2 }, "{n:?}");
            assert!(shorted(&w).is_empty(), "{w:?}");
        }
    }
}
