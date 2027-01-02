//! Netlist tests: wires, labels, pins and names.

use super::*;
use coppercraft_model::geom::{Placement, mil, pt};
use coppercraft_model::sch::{self, PowerPort, PowerStyle};
use coppercraft_model::{Id, Project};

mod reach;
mod repeats;

fn place(sheet: &mut sch::Sheet, id: &str, designator: &str, at: (f64, f64), rotation: f64) {
    let part = coppercraft_parts::Library::default().get(id).unwrap().clone();
    sheet.items.push(sch::Item {
        id: Id(sheet.items.len() as u64 + 1),
        origin: None,
        style: Default::default(),
        kind: Kind::Component(sch::Component {
            designator: designator.into(),
            part: 1,
            part_count: 1,
            placement: Placement { at: pt(mil(at.0), mil(at.1)), rotation, mirror: false },
            symbol: part.symbol,
            lib_ref: part.id,
            description: String::new(),
            params: vec![],
            footprints: vec![part.footprint.name],
            unique_id: String::new(),
            shown: None, attrs: Default::default(),
        }),
    }.into());
}
fn wire(sheet: &mut sch::Sheet, pts: &[(f64, f64)]) {
    let points = pts.iter().map(|p| pt(mil(p.0), mil(p.1))).collect();
    sheet.items.push(sch::Item { id: Id(sheet.items.len() as u64 + 1), origin: None, style: Default::default(), kind: Kind::Wire { points, style: Default::default() } }.into());
}
#[test]
fn pin_nets_finds_what_net_of_does() {
    let pin = |d: &str, p: &str| PinRef { designator: d.into(), pin: p.into() };
    let net = |name: &str, pins: Vec<PinRef>| Net { name: name.into(), pins };
    // R2.1 is on two nets, and R1 is drawn once for its channels R1.1 and R1.2.
    let n = Netlist {
        nets: vec![net("A", vec![pin("R1.1", "1"), pin("R2", "1")]), net("B", vec![pin("R2", "1"), pin("R1.2", "1"), pin("R1.1", "2")])],
        first_channel: BTreeMap::from([("R1".into(), "R1.1".into())]),
        ..Default::default()
    };
    let all = PinNets::new(&n);
    for (d, p, want) in [("R2", "1", Some("A")), ("R1.2", "1", Some("B")), ("R1", "1", Some("A")), ("R1", "2", Some("B")), ("R1", "3", None), ("R3", "1", None)] {
        assert_eq!((all.get(d, p).map(|n| n.name.as_str()), n.net_of(d, p)), (want, want), "{d}.{p}");
    }
}
/// Altium's coordinates round to a few nanometres, up to 275 nm on LimeSDR-USB 1v4, so what
/// meets on its sheet can be that far apart here. A real gap stays a gap.
#[test]
fn a_rounding_error_apart_still_connects_and_a_gap_does_not() {
    let nets = |off: i64| {
        let mut p = Project::new("t");
        let mut s = sch::Sheet { name: "a".into(), ..Default::default() };
        place(&mut s, "RES-0603", "R1", (1000.0, 1000.0), 0.0);
        place(&mut s, "RES-0603", "R2", (3000.0, 1000.0), 0.0);
        let end = |s: &sch::Sheet, i: usize, pin: usize| match &s.items[i].kind { Kind::Component(c) => c.placement.apply(c.symbol.pins[pin].hot()), _ => unreachable!() };
        let (a, b) = (end(&s, 0, 1), end(&s, 1, 0));
        let far = end(&s, 1, 1);
        wire(&mut s, &[(0.0, 0.0), (1.0, 0.0)]);
        let Kind::Wire { points, .. } = &mut s.items.last_mut().unwrap().kind else { unreachable!() };
        points.copy_from_slice(&[pt(a.x + off, a.y), pt(b.x, b.y - off)]);
        power(&mut s, "VCC", (0.0, 0.0));
        let Kind::PowerPort(port) = &mut s.items.last_mut().unwrap().kind else { unreachable!() };
        port.at = pt(far.x, far.y + off);
        p.sheets.push(s.into());
        let n = netlist(&p);
        let joined = |a: &str, b: &str| n.nets.iter().any(|n| [a, b].iter().all(|q| n.pins.iter().any(|r| format!("{}.{}", r.designator, r.pin) == *q)));
        let vcc = n.nets.iter().any(|n| n.name == "VCC" && n.pins.len() == 1);
        (joined("R1.2", "R2.1"), vcc)
    };
    for off in [0, 1, 3, 99, 275, -99, 2_540, 40_005] {
        assert_eq!(nets(off), (true, true), "{off} nm apart");
    }
    assert_eq!(nets(73_660), (false, false), "2.9 mil is a gap");
}

fn power(sheet: &mut sch::Sheet, net: &str, at: (f64, f64)) {
    sheet.items.push(sch::Item {
        id: Id(sheet.items.len() as u64 + 1),
        origin: None,
        style: Default::default(),
        kind: Kind::PowerPort(PowerPort { at: pt(mil(at.0), mil(at.1)), net: net.into(), style: PowerStyle::Bar, angle: 90.0, show_net: true, label: Default::default(), ..Default::default() }),
    }.into());
}

#[test]
fn a_label_and_a_power_port_of_one_name_join_across_sheets_only_with_global_labels() {
    let sheet = |name: &str, designator: &str, mark: fn(&mut sch::Sheet)| {
        let mut s = sch::Sheet { name: name.into(), ..Default::default() };
        place(&mut s, "RES-0603", designator, (1500.0, 1000.0), 0.0); // (1300,1000) (1700,1000)
        wire(&mut s, &[(1100.0, 1000.0), (1300.0, 1000.0)]);
        mark(&mut s);
        s
    };
    let labelled = sheet("One", "R1", |s| label(s, "GND", (1200.0, 1000.0)));
    let powered = sheet("Two", "R2", |s| power(s, "GND", (1100.0, 1000.0)));
    for (scope, one_net) in [("Global", true), ("Hierarchical", false)] {
        for sheets in [[&labelled, &powered], [&powered, &labelled]] {
            let mut p = Project::new("t");
            p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: scope.into() });
            p.sheets = sheets.into_iter().map(|s| s.clone().into()).collect();
            let n = netlist(&p);
            assert_eq!(n.net_of("R1", "1") == n.net_of("R2", "1"), one_net, "{scope:?} {:?} {:?}", n.nets, n.warnings);
            assert!(!n.warnings.iter().any(|w| w.contains("separate nets")), "{:?}", n.warnings);
        }
    }
    // A port and a label of one name still make two nets: with global labels, say so.
    let ported = sheet("Two", "R2", |s| port(s, "GND", (1100.0, 1000.0)));
    let mut p = Project::new("t");
    p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: "Global".into() });
    p.sheets = vec![labelled.into(), ported.into()];
    let n = netlist(&p);
    assert_ne!(n.net_of("R1", "1"), n.net_of("R2", "1"));
    let w = n.warnings.iter().find(|w| w.contains("two separate nets are named GND")).unwrap_or_else(|| panic!("{:?}", n.warnings));
    assert!(w.contains("Two_GND") && w.contains("sheet Two"), "{w}");
}

/// J1 (header) feeds R1 and D1 in series: VCC -> R1 -> D1 -> GND.
#[test]
fn led_circuit() {
    let mut p = Project::new("t");
    let mut s = sch::Sheet::default();
    place(&mut s, "HDR-1x02-2.54", "J1", (1000.0, 1000.0), 0.0); // pin ends (900,1000), (900,900)
    place(&mut s, "RES-0603", "R1", (1500.0, 1200.0), 0.0); // (1300,1200) (1700,1200)
    place(&mut s, "LED-0603", "D1", (2100.0, 1200.0), 0.0); // A (1900,1200) K (2300,1200)
    power(&mut s, "VCC", (800.0, 1000.0));
    wire(&mut s, &[(900.0, 1000.0), (800.0, 1000.0)]);
    wire(&mut s, &[(800.0, 1000.0), (800.0, 1200.0), (1300.0, 1200.0)]);
    wire(&mut s, &[(1700.0, 1200.0), (1900.0, 1200.0)]);
    power(&mut s, "GND", (2300.0, 1200.0));
    power(&mut s, "GND", (900.0, 900.0));
    p.sheets.push(s.into());
    let n = netlist(&p);
    assert_eq!(n.net_of("J1", "1"), Some("VCC"));
    assert_eq!(n.net_of("R1", "1"), Some("VCC"));
    assert_eq!(n.net_of("J1", "2"), Some("GND"));
    assert_eq!(n.net_of("D1", "1"), Some("GND"));
    assert_eq!(n.net_of("R1", "2"), n.net_of("D1", "2"));
    assert_eq!(n.net_of("R1", "2"), Some("NetD1_2"));
    assert_eq!(n.nets.len(), 3, "{:#?}", n.nets);
    assert!(n.warnings.is_empty());
}

#[test]
fn a_shared_pin_wired_differently_on_two_units_is_a_warning() {
    let mut p = Project::new("t");
    let mut s = sch::Sheet::default();
    // Two units of U1; the pin on the right belongs to both.
    for (unit, y) in [(1, 1000.0), (2, 2000.0)] {
        place(&mut s, "RES-0603", "U1", (1500.0, y), 0.0); // (1300,y) (1700,y)
        let item = s.items.last_mut().unwrap();
        let Kind::Component(c) = &mut item.kind else { unreachable!() };
        (c.part, c.part_count) = (unit, 2);
        let mut left = c.symbol.pins[0].clone();
        (left.part, left.number) = (2, "3".into());
        c.symbol.pins[0].part = 1;
        c.symbol.pins[1].part = 0;
        c.symbol.pins.push(left);
        wire(&mut s, &[(1700.0, y), (1800.0, y)]);
    }
    power(&mut s, "VCC", (1800.0, 1000.0));
    power(&mut s, "VCC", (1800.0, 2000.0));
    p.sheets.push(s.clone().into());
    assert_eq!(netlist(&p).warnings, Vec::<String>::new(), "the same net on both units is fine");
    let item = s.items.last_mut().unwrap();
    let Kind::PowerPort(port) = &mut item.kind else { unreachable!() };
    port.net = "GND".into();
    p.sheets = vec![s.into()];
    let w = netlist(&p).warnings;
    assert!(w.iter().any(|w| w.starts_with("pin U1.2 ") && w.contains("GND") && w.contains("VCC")), "{w:?}");
}

#[test]
fn crossing_wires_need_a_junction() {
    let mut p = Project::new("t");
    let mut s = sch::Sheet::default();
    place(&mut s, "RES-0603", "R1", (0.0, 0.0), 90.0); // ends (0,-200) (0,200)
    place(&mut s, "RES-0603", "R2", (0.0, 600.0), 0.0); // ends (-200,600) (200,600)
    wire(&mut s, &[(0.0, 200.0), (0.0, 800.0)]);
    wire(&mut s, &[(-200.0, 600.0), (-200.0, 500.0), (200.0, 500.0), (200.0, 600.0)]); // crosses x=0 at 500
    p.sheets.push(s.clone().into());
    assert_ne!(netlist(&p).net_of("R1", "2"), netlist(&p).net_of("R2", "1"));
    s.items.push(sch::Item { id: Id(99), origin: None, style: Default::default(), kind: Kind::Junction { at: pt(0, mil(500.0)) } }.into());
    p.sheets[0] = s.into();
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"));
    assert!(n.net_of("R1", "2").is_some());
}

/// Connections are found through a grid of wire segments: a wire much longer than a grid cell,
/// a T into its middle, a label on its middle and wires at negative coordinates all still join.
#[test]
fn long_wires_join_along_their_whole_length() {
    let mut p = Project::new("t");
    let mut s = sch::Sheet::default();
    place(&mut s, "RES-0603", "R1", (0.0, 0.0), 0.0); // ends (-200,0) (200,0)
    place(&mut s, "RES-0603", "R2", (40000.0, 30000.0), 0.0); // ends (39800,30000) (40200,30000)
    place(&mut s, "RES-0603", "R3", (10000.0, 35200.0), 90.0); // ends (10000,35000) (10000,35400)
    place(&mut s, "RES-0603", "R4", (-5000.0, -5000.0), 0.0); // ends (-5200,-5000) (-4800,-5000)
    wire(&mut s, &[(200.0, 0.0), (200.0, 30000.0), (39800.0, 30000.0)]); // about a metre long
    wire(&mut s, &[(10000.0, 30000.0), (10000.0, 35000.0)]); // a T into the middle of it
    s.items.push(sch::Item { id: Id(60), origin: None, style: Default::default(), kind: Kind::NetLabel(sch::Label { at: pt(mil(25000.0), mil(30000.0)), text: "MID".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }) }.into());
    wire(&mut s, &[(-5200.0, -5000.0), (-5200.0, -40000.0), (-30000.0, -40000.0)]);
    power(&mut s, "GND", (-30000.0, -40000.0));
    p.sheets.push(s.into());
    let n = netlist(&p);
    for pin in [("R1", "2"), ("R2", "1"), ("R3", "1")] {
        assert_eq!(n.net_of(pin.0, pin.1), Some("MID"), "{pin:?} {:#?}", n.nets);
    }
    assert_eq!(n.net_of("R4", "1"), Some("GND"));
    assert_eq!(n.net_of("R1", "1"), None);
    assert!(n.warnings.is_empty(), "{:?}", n.warnings);
}

/// Hidden pins join by name; a name of only digits does not on a sheet made here, but an imported
/// sheet keeps Altium's rule.
#[test]
fn hidden_pins_join_by_name_except_digit_names_on_a_sheet_made_here() {
    let hidden = |name: &str, imported: u32, origin: bool| {
        let mut s = named("Own");
        s.imported = imported;
        for (x, d) in [(1000.0, "R1"), (2000.0, "R2")] {
            place(&mut s, "RES-0603", d, (x, 1000.0), 0.0);
            let item = s.items.last_mut().unwrap();
            let Kind::Component(c) = &mut item.kind else { unreachable!() };
            let p = c.symbol.pins.iter_mut().find(|p| p.number == "1").unwrap();
            (p.hidden, p.name) = (true, name.into());
        }
        if origin {
            s.items[0].origin = Some(coppercraft_model::Origin { file: "Own.SchDoc".into(), stream: "1".into(), index: 0 });
        }
        let mut p = Project::new("t");
        p.sheets.push(s.into());
        netlist(&p)
    };
    let gnd = hidden("GND", 0, false);
    assert_eq!(gnd.net_of("R1", "1"), Some("GND"));
    assert_eq!(gnd.net_of("R1", "1"), gnd.net_of("R2", "1"));
    let own = hidden("1", 0, false);
    assert_eq!((own.net_of("R1", "1"), own.net_of("R2", "1")), (None, None));
    for (imported, origin) in [(1, false), (0, true)] {
        let old = hidden("1", imported, origin);
        assert_eq!(old.net_of("R1", "1"), Some("1"));
        assert_eq!(old.net_of("R1", "1"), old.net_of("R2", "1"), "imported {imported}, origin {origin}");
    }
}

/// A net label named like a power port on the same sheet joins the power net.
#[test]
fn a_label_named_like_a_power_port_joins_it() {
    let mut p = Project::new("t");
    let mut s = sch::Sheet::default();
    place(&mut s, "RES-0603", "R1", (1500.0, 1200.0), 0.0); // ends (1300,1200) (1700,1200)
    power(&mut s, "GND", (1300.0, 1200.0));
    s.items.push(sch::Item { id: Id(50), origin: None, style: Default::default(), kind: Kind::NetLabel(sch::Label { at: pt(mil(1700.0), mil(1200.0)), text: "GND".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }) }.into());
    wire(&mut s, &[(1700.0, 1200.0), (1800.0, 1200.0)]);
    p.sheets.push(s.into());
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "1"), Some("GND"));
    assert_eq!(n.net_of("R1", "2"), Some("GND"), "{:#?}", n.nets);
}

/// A wire drawn across a pin end joins it and gets a dot; one stopping short of the pin does not.
#[test]
fn a_wire_across_a_pin_joins_it() {
    let mut p = Project::new("t");
    let mut s = sch::Sheet::default();
    place(&mut s, "RES-0603", "R1", (1000.0, 1000.0), 0.0); // ends (800,1000) (1200,1000)
    place(&mut s, "RES-0603", "R2", (1000.0, 2000.0), 0.0); // ends (800,2000) (1200,2000)
    wire(&mut s, &[(700.0, 1000.0), (700.0, 2000.0), (800.0, 2000.0)]); // ends on R2.1 only
    wire(&mut s, &[(600.0, 1500.0), (700.0, 1500.0)]);
    p.sheets.push(s.clone().into());
    assert_eq!(netlist(&p).net_of("R1", "1"), None);
    wire(&mut s, &[(800.0, 900.0), (800.0, 1100.0), (600.0, 1100.0), (600.0, 1500.0)]); // crosses R1.1's end
    p.sheets[0] = s.into();
    assert!(sch::junction_points(&p.sheets[0]).contains(&pt(mil(800.0), mil(1000.0))), "a dot where the wire crosses the pin");
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "1"), n.net_of("R2", "1"));
    assert!(n.net_of("R1", "1").is_some());
    // Every wire is mapped to its net, for highlighting on the sheet.
    let wires: Vec<_> = p.sheets[0].items.iter().filter(|i| matches!(i.kind, Kind::Wire { .. })).map(|i| n.items.get(&(0, i.id)).map(String::as_str)).collect();
    assert_eq!(wires, vec![n.net_of("R1", "1"); 3]);
}

fn push(sheet: &mut sch::Sheet, kind: Kind) {
    sheet.items.push(sch::Item { id: Id(sheet.items.len() as u64 + 1), origin: None, style: Default::default(), kind }.into());
}
fn label(sheet: &mut sch::Sheet, text: &str, at: (f64, f64)) {
    push(sheet, Kind::NetLabel(sch::Label { at: pt(mil(at.0), mil(at.1)), text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
}
fn port(sheet: &mut sch::Sheet, name: &str, at: (f64, f64)) {
    push(sheet, Kind::Port(sch::Port { at: pt(mil(at.0), mil(at.1)), name: name.into(), io: sch::PortIo::Bidirectional, width: mil(100.0), height: mil(100.0), vertical: false, ..Default::default() }));
}
fn named(name: &str) -> sch::Sheet {
    sch::Sheet { name: name.into(), file: format!("{name}.SchDoc"), ..Default::default() }
}
/// A sheet symbol for `child` with its top left at `at`; entries at 200 mil steps down the left.
fn symbol(sheet: &mut sch::Sheet, child: &str, at: (f64, f64), entries: &[&str]) {
    let entries = entries.iter().enumerate().map(|(i, n)| sch::SheetEntry { name: (*n).into(), side: sch::Side::Left, offset: mil(200.0 * (i as f64 + 1.0)), io: sch::PortIo::Bidirectional, ..Default::default() }).collect();
    push(sheet, Kind::SheetSymbol(sch::SheetSymbol { at: pt(mil(at.0), mil(at.1)), size: pt(mil(1000.0), mil(1000.0)), name: child.into(), file: format!("{child}.SchDoc"), entries, ..Default::default() }));
}

/// Two sheets both called Top.SchDoc, the second in folder B, as the Altium import names them.
#[test]
fn a_symbol_opens_the_sheet_of_its_folder_among_sheets_of_one_file_name() {
    let mut p = Project::new("t");
    let mut main = named("Main");
    for (k, name) in ["One", "Two"].into_iter().enumerate() {
        symbol(&mut main, name, (1000.0, 1000.0 + 3000.0 * k as f64), &[]);
    }
    p.sheets = vec![main.into(), named("Top").into(), sch::Sheet { file: "B/Top.SchDoc".into(), ..named("Top") }.into()];
    let ss = |file: &str| SheetSymbol { name: "Any".into(), file: file.into(), ..Default::default() };
    for (file, child) in [("Top.SchDoc", 1), ("B/Top.SchDoc", 2), ("B\\Top.SchDoc", 2), (".\\b\\top.schdoc", 2), ("B\\Top", 2), ("Top", 1)] {
        assert_eq!(child_sheet(&p, &ss(file)), Some(child), "{file}");
    }
}

/// Altium's documentation: labels `abc` and `ABC` are one net.
#[test]
fn names_that_differ_only_in_capital_letters_are_one_net() {
    type Place = fn(&mut sch::Sheet, &str, (f64, f64));
    let named_by = |scope: &str, kinds: [Place; 2], sheets: usize| {
        let mut p = Project::new("t");
        p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: scope.into() });
        let mut drawn = vec![named("One"), named("Two")];
        for (k, (d, name)) in [("R1", "M1_NCS"), ("R2", "M1_nCS")].into_iter().enumerate() {
            let (s, y) = (&mut drawn[k.min(sheets - 1)], 1000.0 + 1000.0 * k as f64);
            place(s, "RES-0603", d, (1000.0, y), 0.0); // pin 2 at (1200,y)
            wire(s, &[(1200.0, y), (1400.0, y)]);
            kinds[k](s, name, (1400.0, y));
        }
        p.sheets = drawn.into_iter().map(Into::into).collect();
        netlist(&p)
    };
    for (scope, kinds, sheets, one) in [
        ("Global", [label as Place, label], 1, true),
        ("Global", [label, label], 2, true),
        ("Hierarchical", [label, label], 2, false),
        ("Hierarchical", [label, power], 1, true),
        ("Hierarchical", [power, power], 2, true),
        ("StrictHierarchical", [power, power], 2, false),
        ("Flat", [port, port], 2, true),
    ] {
        let n = named_by(scope, kinds, sheets);
        let said: Vec<_> = n.warnings.iter().filter(|w| w.contains("is also spelled")).collect();
        assert_eq!(n.net_of("R1", "2") == n.net_of("R2", "2"), one, "{scope} {sheets}: {:?}", n.nets);
        assert_eq!(said.len(), usize::from(one), "{scope} {sheets}: {:?}", n.warnings);
        assert!(!n.warnings.iter().any(|w| w.contains("also named") || w.contains(" and ") && w.contains("joins")), "{:?}", n.warnings);
        if one {
            assert_eq!(n.about[said[0]].0, NetIssue::Spelling);
        } else {
            // Two nets, and names a program that ignores capital letters still tells apart.
            assert!(!same(n.net_of("R1", "2").unwrap(), n.net_of("R2", "2").unwrap()), "{:?}", n.nets);
        }
    }
}

#[test]
fn a_sheet_entry_and_a_bus_reach_the_port_whatever_its_capital_letters() {
    let mut p = two_sheets();
    let before = netlist(&p);
    assert_eq!(before.net_of("R1", "2"), before.net_of("R2", "1"));
    for i in &mut p.sheets[1].items {
        if let Kind::Port(x) = &mut i.kind {
            x.name = x.name.to_lowercase();
        }
    }
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{:?}", n.warnings);
    assert!(!n.warnings.iter().any(|w| w.contains("has no port")), "{:?}", n.warnings);
    assert!(n.warnings.iter().any(|w| w.contains("is also spelled")), "{:?}", n.warnings);
    // One spelling for a program that tells them apart, and the same nets.
    let one = netlist(&spelling::one_way(&p));
    assert_eq!(one.nets.iter().map(|n| &n.pins).collect::<BTreeSet<_>>(), n.nets.iter().map(|n| &n.pins).collect::<BTreeSet<_>>());
    assert!(one.warnings.is_empty(), "{:?}", one.warnings);
}

/// R1.2 -> parent wire -> sheet entry SIG -> child port SIG -> wire -> R2.1.
fn two_sheets() -> Project {
    let mut top = named("Top");
    place(&mut top, "RES-0603", "R1", (1000.0, 1000.0), 0.0); // pins (800,1000) (1200,1000)
    wire(&mut top, &[(1200.0, 1000.0), (1200.0, 1200.0), (1600.0, 1200.0)]);
    symbol(&mut top, "Child", (1600.0, 1400.0), &["SIG"]); // entry at (1600, 1200)
    let mut child = named("Child");
    port(&mut child, "SIG", (500.0, 1000.0));
    wire(&mut child, &[(500.0, 1000.0), (800.0, 1000.0)]);
    place(&mut child, "RES-0603", "R2", (1000.0, 1000.0), 0.0);
    let mut p = Project::new("t");
    p.sheets = vec![top.into(), child.into()];
    p
}

#[test]
fn kicad_net_names_stay_apart_when_a_renamed_name_matches_a_later_one() {
    let mut s = named("Main");
    for (i, (designator, net)) in [("R1", "SIG"), ("R2", "sig"), ("R3", "sig_2")].into_iter().enumerate() {
        let y = 1000.0 * (i as f64 + 1.0);
        place(&mut s, "RES-0603", designator, (1000.0, y), 0.0);
        wire(&mut s, &[(800.0, y), (600.0, y)]);
        power(&mut s, net, (600.0, y));
    }
    let mut p = Project::new("t");
    p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: "KiCad".into() });
    p.sheets = vec![s.into()];
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "1"), Some("SIG"));
    assert_eq!(n.net_of("R2", "1"), Some("sig_2"));
    assert_eq!(n.net_of("R3", "1"), Some("sig_2_2"));
}

#[test]
fn bus_ranges_expand_and_join_member_nets() {
    assert_eq!(expand("D[0..3]"), ["D0", "D1", "D2", "D3"]);
    assert_eq!(expand("A[2..0]B"), ["A2B", "A1B", "A0B"]);
    assert_eq!(expand("CLK"), ["CLK"]);
    let mut top = named("Top");
    place(&mut top, "RES-0603", "R1", (1000.0, 1000.0), 0.0); // pin 2 at (1200,1000)
    place(&mut top, "RES-0603", "R3", (1000.0, 2000.0), 0.0); // pin 2 at (1200,2000)
    for (y, name) in [(1000.0, "D0"), (2000.0, "D1")] {
        wire(&mut top, &[(1200.0, y), (1400.0, y)]);
        label(&mut top, name, (1400.0, y));
    }
    // One bus runs down x = 1500 and across to the sheet entry at (1700, 600).
    push(&mut top, Kind::Bus { points: vec![pt(mil(1500.0), mil(2000.0)), pt(mil(1500.0), mil(600.0)), pt(mil(1700.0), mil(600.0))], style: Default::default() });
    for y in [1000.0, 2000.0] {
        push(&mut top, Kind::BusEntry { a: pt(mil(1400.0), mil(y)), b: pt(mil(1500.0), mil(y - 100.0)) });
    }
    symbol(&mut top, "Child", (1700.0, 800.0), &["D[0..1]"]);
    let mut child = named("Child");
    port(&mut child, "D[0..1]", (500.0, 600.0));
    push(&mut child, Kind::Bus { points: vec![pt(mil(600.0), mil(600.0)), pt(mil(1000.0), mil(600.0))], style: Default::default() });
    place(&mut child, "RES-0603", "R2", (1000.0, 1000.0), 0.0); // pin 1 (800,1000)
    place(&mut child, "RES-0603", "R4", (1000.0, 2000.0), 0.0); // pin 1 (800,2000)
    for (y, name) in [(1000.0, "D0"), (2000.0, "D1")] {
        wire(&mut child, &[(800.0, y), (600.0, y)]);
        label(&mut child, name, (600.0, y));
    }
    let mut p = Project::new("t");
    p.sheets = vec![top.into(), child.into()];
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "2"), Some("D0"), "{:#?}", n);
    assert_eq!(n.net_of("R2", "1"), Some("D0"));
    assert_eq!(n.net_of("R3", "2"), Some("D1"));
    assert_eq!(n.net_of("R4", "1"), Some("D1"));
    assert_eq!(n.get("D0").unwrap().pins.len(), 2);
    assert!(n.warnings.is_empty(), "{:?}", n.warnings);
    // Without the bus members joining, hierarchical labels would be separate nets.
    p.sheets[1].items.retain(|i| !matches!(i.kind, Kind::Bus { .. }));
    let n = netlist(&p);
    assert!(n.warnings.iter().any(|w| w.contains("not drawn on a bus")), "{:?}", n.warnings);
}

#[test]
fn name_priority_is_label_then_power_then_port_then_entry() {
    // One wire carrying a label, a power port and a port: the label wins, and the other
    // two names are reported.
    let mut s = named("S");
    place(&mut s, "RES-0603", "R1", (1000.0, 1000.0), 0.0);
    place(&mut s, "RES-0603", "R2", (1600.0, 1000.0), 0.0); // pin 1 at (1400,1000)
    wire(&mut s, &[(1200.0, 1000.0), (1400.0, 1000.0)]);
    power(&mut s, "VCC", (1300.0, 1000.0));
    port(&mut s, "IN", (1250.0, 1000.0));
    let mut p = Project::new("t");
    p.sheets = vec![s.into()];
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "2"), Some("VCC"), "power beats port");
    assert_eq!(n.warnings.len(), 1);
    assert_eq!(n.warnings, ["Wire joins VCC and IN at (31.75mm, 25.40mm) on S"]);
    label(&mut p.sheets[0], "SIG", (1350.0, 1000.0));
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "2"), Some("SIG"), "label beats power");
    assert!(n.warnings[0].starts_with("SIG and IN touch at ") && n.warnings[1].starts_with("Wire joins SIG and VCC at "), "{:?}", n.warnings);
    // An entry beats the Net<designator>_<pin> fallback.
    let mut p = two_sheets();
    p.sheets[1].items.retain(|i| !matches!(i.kind, Kind::Port(_)));
    assert_eq!(netlist(&p).net_of("R1", "2"), Some("SIG"), "the entry names the net when nothing stronger does");
    p.sheets[0].items.retain(|i| !matches!(i.kind, Kind::SheetSymbol(_)));
    p.sheets[0].items.push(sch::Item { id: Id(99), origin: None, style: Default::default(), kind: Kind::Wire { points: vec![pt(mil(1200.0), mil(1000.0)), pt(mil(1200.0), mil(1200.0))], style: Default::default() } }.into());
    place(&mut p.sheets[0], "RES-0603", "R9", (1000.0, 1400.0), 90.0); // pin ends (1000,1200) and (1000,1600)
    wire(&mut p.sheets[0], &[(1000.0, 1200.0), (1200.0, 1200.0)]);
    assert_eq!(netlist(&p).net_of("R1", "2"), Some("NetR1_2"));
}
#[test]
fn a_wire_end_a_rounding_error_off_another_wire_joins_it() {
    // LimeSDR-USB has two such ends, 275 nm off, that Altium's board has as one net.
    let joined = |off: i64| {
        let mut s = sch::Sheet::default();
        for (id, x, y) in [(1, 0.0, 0.0), (2, 2000.0, 1000.0)] {
            place(&mut s, "RES-0603", &format!("R{id}"), (x, y), 0.0);
        }
        let pin = |n: usize| match &s.items[n].kind { Kind::Component(c) => c.placement.apply(c.symbol.pins[1 - n].hot()), _ => unreachable!() };
        let (a, b) = (pin(0), pin(1));
        let corner = pt(b.x, a.y);
        let wires = [vec![a, corner + pt(mil(500.0), 0)], vec![b, corner + pt(0, off)]];
        for (i, points) in wires.into_iter().enumerate() {
            s.items.push(sch::Item { id: Id(20 + i as u64), origin: None, style: Default::default(), kind: Kind::Wire { points, style: Default::default() } }.into());
        }
        let mut p = Project::new("t");
        p.sheets.push(s.into());
        let n = netlist(&p);
        n.net_of("R1", "2").is_some_and(|x| n.net_of("R2", "1") == Some(x))
    };
    assert!(joined(0) && joined(275) && joined(mil(1.0)));
    assert!(!joined(mil(2.9)));
}

#[test]
fn a_label_is_loose_until_it_touches_a_wire_bus_or_pin() {
    let mut p = two_sheets();
    let s = &mut p.sheets[0];
    s.items.clear();
    push(s, Kind::Wire { points: vec![pt(0, 0), pt(mil(1000.0), 0)], style: Default::default() });
    push(s, Kind::Bus { points: vec![pt(0, mil(500.0)), pt(mil(1000.0), mil(500.0))], style: Default::default() });
    let mut at = |text: &str, x: f64, y: f64| {
        label(s, text, (x, y));
        s.items.last().unwrap().id
    };
    let (wire, bus) = (at("A", 500.0, 0.0), at("D[0..3]", 300.0, 500.0));
    let off = [at("B", 500.0, 25.0), at("C", 2000.0, 0.0), at("C2", 2000.0, 0.0)];
    push(s, Kind::PowerPort(sch::PowerPort { at: pt(mil(3000.0), 0), ..sch::PowerPort::default() }));
    label(s, "P", (3000.0, 0.0));
    let n = netlist(&p);
    assert_eq!(n.loose_labels, off.into_iter().map(|id| (0, id)).collect());
    assert!(!n.loose_labels.contains(&(0, wire)) && !n.loose_labels.contains(&(0, bus)));
}
