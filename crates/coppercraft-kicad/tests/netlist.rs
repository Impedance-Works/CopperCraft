//! KiCad reads the exported schematic as the same netlist: the same pins joined to each other.

mod common;
use common::*;
use coppercraft_model::geom::{Placement, Point, mm, pt};
use coppercraft_model::sch::{self, Kind, PortIo, Sheet};
use coppercraft_model::{Id, Param, Project};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

type Groups = BTreeSet<BTreeSet<String>>;

/// The groups of two or more joined pins, ours and KiCad's, must be the same.
fn differences(cli: &Path, project: &Project, tag: &str) -> Option<String> {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(project, &dir, "demo").unwrap();
    let ours: Groups = groups(project);
    let theirs = netlist(cli, &files.root_sheet, &dir.join("demo.net"));
    let renamed = other_names(project, &theirs);
    let theirs: Groups = theirs
        .iter()
        .map(|(_, pins)| pins.iter().filter(|(r, _)| !r.starts_with('#')).map(|(r, p)| format!("{r}.{p}")).collect::<BTreeSet<_>>())
        .filter(|g| g.len() > 1)
        .collect();
    if ours == theirs {
        if !renamed.is_empty() {
            return Some(format!("{tag}\n  the same nets, but other names: {}\n", renamed.join(", ")));
        }
        let false_alarm = files.warnings.iter().find(|w| ["signal harness", "KiCad joins", "hidden pins joined"].iter().any(|k| w.contains(k)));
        return false_alarm.map(|w| format!("{tag}\n  the same nets, but warned: {w}\n"));
    }
    let only = |a: &Groups, b: &Groups| a.difference(b).map(|g| format!("{g:?}")).collect::<Vec<_>>().join(" ");
    Some(format!("{tag}\n  only ours:  {}\n  only KiCad: {}\n", only(&ours, &theirs), only(&theirs, &ours)))
}

/// The nets with only one drawn name that KiCad calls something else, where names reach every sheet. The
/// board, the net classes and the design rules all use our name.
fn other_names(project: &Project, theirs: &[(String, Vec<(String, String)>)]) -> Vec<String> {
    let drawn: BTreeSet<&str> = (project.sheets.iter().flat_map(|s| &s.items))
        .filter_map(|i| match &i.kind { Kind::NetLabel(l) => Some(l.text.as_str()), Kind::Port(p) => Some(&p.name), Kind::PowerPort(p) => Some(&p.net), _ => None })
        .collect();
    let named = |r: &str, pin: &str| theirs.iter().find(|n| n.1.iter().any(|p| p.0 == r && p.1 == pin)).map_or("none", |n| &n.0);
    let ours = coppercraft_connect::netlist(project);
    let expected = coppercraft_kicad::kicad_net_names(project);
    // A net that Global scope makes of several names is still called after another one of them.
    let global = coppercraft_connect::net_scope(project) == coppercraft_connect::NetScope::Global;
    let several = |n: &str| global && ours.warnings.iter().any(|w| w.starts_with(&format!("net {n} also named")));
    ours.nets.iter().filter(|n| (drawn.contains(n.name.as_str()) || expected.contains_key(&n.name)) && !several(&n.name)).filter_map(|n| {
        let p = n.pins.first()?;
        let name = named(&p.designator, &p.pin);
        let want = expected.get(&n.name).map_or(n.name.as_str(), String::as_str);
        (name != want).then(|| format!("{} is {name}", n.name))
    }).collect()
}

struct Draw(Sheet);

impl Draw {
    fn new(id: u64, name: &str) -> Draw {
        Draw(Sheet { id: Id(id), name: name.into(), file: format!("{name}.SchDoc"), size: pt(mm(297.0), mm(210.0)), ..Default::default() })
    }
    fn add(&mut self, item: sch::Item) -> &mut Draw {
        self.0.items.push(item.into());
        self
    }
    fn next(&self) -> u64 {
        self.0.items.len() as u64 + 1
    }
    /// A resistor with its pins' wire ends at x - 5.08 and x + 5.08.
    fn r(&mut self, designator: &str, x: f64, y: f64) -> &mut Draw {
        self.add(item(self.next(), Kind::Component(resistor(designator, "1k", pt(mm(x), mm(y)), &format!("uid-{designator}")))))
    }
    fn wire(&mut self, points: &[(f64, f64)]) -> &mut Draw {
        let points = points.iter().map(|&(x, y)| pt(mm(x), mm(y))).collect();
        self.add(item(self.next(), Kind::Wire { points, style: Default::default() }))
    }
    fn label(&mut self, x: f64, y: f64, name: &str) -> &mut Draw {
        self.add(label(self.next(), pt(mm(x), mm(y)), name))
    }
    fn ground(&mut self, x: f64, y: f64) -> &mut Draw {
        let port = sch::PowerPort { at: pt(mm(x), mm(y)), net: "GND".into(), style: sch::PowerStyle::PowerGround, angle: 270.0, show_net: true, label: Default::default(), ..Default::default() };
        self.add(item(self.next(), Kind::PowerPort(port)))
    }
    /// A port 10 mm wide, connecting at x and x + 10.
    fn port(&mut self, x: f64, y: f64, name: &str) -> &mut Draw {
        let port = sch::Port { at: pt(mm(x), mm(y)), name: name.into(), io: PortIo::Bidirectional, width: mm(10.0), height: mm(2.0), vertical: false, ..Default::default() };
        self.add(item(self.next(), Kind::Port(port)))
    }
    fn power(&mut self, x: f64, y: f64, net: &str) -> &mut Draw {
        self.ground(x, y);
        if let Kind::PowerPort(p) = &mut self.0.items.last_mut().unwrap().kind {
            p.net = net.into();
        }
        self
    }
    /// A resistor whose pin 1, unwired, is hidden and called `name`.
    fn hidden(&mut self, designator: &str, x: f64, y: f64, name: &str, electrical: sch::PinType) -> &mut Draw {
        self.r(designator, x, y);
        if let Kind::Component(c) = &mut self.0.items.last_mut().unwrap().kind {
            let pin = &mut c.symbol.pins[0];
            (pin.name, pin.hidden, pin.electrical) = (name.into(), true, electrical);
        }
        self
    }
    /// Two resistors in parallel, wired together at their right pins, (120, y) free to name.
    fn pair(&mut self, a: &str, b: &str, y: f64) -> &mut Draw {
        self.r(a, 100.0, y).r(b, 100.0, y - 10.0).wire(&[(105.08, y), (120.0, y)]).wire(&[(105.08, y - 10.0), (110.0, y - 10.0), (110.0, y)])
    }
    /// A harness connector with entries SCK and MOSI on its left, 5 and 10 mm down.
    fn connector(&mut self, x: f64, y: f64, side: sch::Side) -> &mut Draw {
        let entries = [("SCK", 5.0), ("MOSI", 10.0)].map(|(n, o)| sch::HarnessEntry { name: n.into(), offset: mm(o) }).to_vec();
        self.add(item(self.next(), Kind::HarnessConnector(sch::HarnessConnector { at: pt(mm(x), mm(y)), size: pt(mm(10.0), mm(20.0)), type_name: "SPI".into(), side, entries, exit: None })))
    }
    fn child(&mut self, name: &str, at: Point) -> &mut Draw {
        let entry = sch::SheetEntry { name: "SIG".into(), side: sch::Side::Left, offset: mm(10.0), io: PortIo::Bidirectional, ..Default::default() };
        let symbol = sch::SheetSymbol { at, size: pt(mm(30.0), mm(20.0)), name: name.into(), file: format!("{name}.SchDoc"), entries: vec![entry], ..Default::default() };
        self.add(item(self.next(), Kind::SheetSymbol(symbol)))
    }
}

fn project(sheets: Vec<Draw>) -> Project {
    let mut p = Project::new("demo");
    p.sheets = sheets.into_iter().map(|d| d.0.into()).collect();
    p
}

/// Two sheets and no sheet symbols.
fn flat() -> Project {
    let mut a = Draw::new(1, "A");
    // A T joint with no junction placed: R2's wire ends on the side of R1's.
    a.r("R1", 100.0, 100.0).r("R2", 100.0, 80.0).wire(&[(105.08, 100.0), (130.0, 100.0)]).wire(&[(105.08, 80.0), (115.0, 80.0), (115.0, 100.0)]);
    // A port wired at its right end.
    a.port(60.0, 100.0, "SIG").wire(&[(70.0, 100.0), (94.92, 100.0)]);
    // A label, joined to the other sheet's by name.
    a.r("R3", 100.0, 60.0).wire(&[(105.08, 60.0), (120.0, 60.0)]).label(120.0, 60.0, "NET_A");
    // A port whose right end sits on a pin, with no wire.
    a.port(84.92, 60.0, "DIRECT");
    // A power symbol on the middle of a wire names it.
    a.r("R6", 100.0, 40.0).r("R7", 130.0, 40.0).wire(&[(105.08, 40.0), (124.92, 40.0)]).ground(115.0, 40.0);
    a.r("R8", 100.0, 20.0).ground(105.08, 20.0);
    let mut b = Draw::new(2, "B");
    b.r("R4", 100.0, 100.0).wire(&[(70.0, 100.0), (94.92, 100.0)]).port(60.0, 100.0, "SIG");
    b.r("R5", 100.0, 60.0).wire(&[(105.08, 60.0), (120.0, 60.0)]).label(120.0, 60.0, "NET_A");
    b.port(84.92, 60.0, "DIRECT");
    project(vec![a, b])
}

/// The same, with every name on the second sheet in small letters.
fn spelled() -> Project {
    let mut p = flat();
    for i in &mut p.sheets[1].items {
        match &mut i.kind {
            Kind::Port(x) => x.name = x.name.to_lowercase(),
            Kind::NetLabel(l) => l.text = l.text.to_lowercase(),
            _ => {}
        }
    }
    p
}

/// A sheet symbol with no entries under which ports of one name still join: Automatic scope
/// reads this project as Flat.
fn automatic_flat_ports() -> Project {
    let mut top = Draw::new(1, "Top");
    let symbol = sch::SheetSymbol { at: pt(mm(150.0), mm(110.0)), size: pt(mm(30.0), mm(20.0)), name: "Child".into(), file: "Child.SchDoc".into(), ..Default::default() };
    top.add(item(1, Kind::SheetSymbol(symbol)));
    top.r("R1", 100.0, 100.0).wire(&[(70.0, 100.0), (94.92, 100.0)]).port(60.0, 100.0, "SIG");
    let mut child = Draw::new(2, "Child");
    child.r("R2", 100.0, 100.0).wire(&[(70.0, 100.0), (94.92, 100.0)]).port(60.0, 100.0, "SIG");
    project(vec![top, child])
}

/// Two children that both have a port SIG and a label LOC, each a net of its own.
fn children() -> Project {
    let mut top = Draw::new(1, "Top");
    // The first child's entry sits on the middle of its wire, which both read as joined.
    top.r("R1", 100.0, 100.0).wire(&[(105.08, 100.0), (160.0, 100.0)]).child("A", pt(mm(150.0), mm(110.0)));
    top.r("R2", 100.0, 60.0).wire(&[(105.08, 60.0), (150.0, 60.0)]).child("B", pt(mm(150.0), mm(70.0)));
    let child = |id, name: &str, first: &str, second: &str| {
        let mut d = Draw::new(id, name);
        d.r(first, 100.0, 100.0).wire(&[(70.0, 100.0), (94.92, 100.0)]).port(60.0, 100.0, "SIG");
        d.r(second, 100.0, 80.0).wire(&[(105.08, 100.0), (120.0, 100.0)]).label(120.0, 100.0, "LOC");
        d.wire(&[(105.08, 80.0), (120.0, 80.0)]).label(120.0, 80.0, "LOC");
        d
    };
    project(vec![top, child(2, "A", "R3", "R5"), child(3, "B", "R4", "R6")])
}

/// A sheet symbol with entries on every side, and a child whose ports meet their wires at either
/// end, horizontal and vertical.
fn oriented() -> Project {
    let port = |name: &str, (x, y): (f64, f64), io: PortIo, vertical: bool| sch::Port {
        at: pt(mm(x), mm(y)),
        name: name.into(),
        io,
        width: sch::Port::fit_width(name) + 350_000,
        height: mm(2.54),
        vertical,
        ..Default::default()
    };
    let entry = |name: &str, side: sch::Side, io: PortIo| sch::SheetEntry { name: name.into(), side, offset: mm(10.0), io, ..Default::default() };
    let mut top = Draw::new(1, "Top");
    let symbol = sch::SheetSymbol {
        at: pt(mm(100.0), mm(150.0)),
        size: pt(mm(40.0), mm(40.0)),
        name: "Child".into(),
        file: "Child.SchDoc".into(),
        entries: vec![
            entry("L", sch::Side::Left, PortIo::Input),
            entry("R", sch::Side::Right, PortIo::Output),
            entry("T", sch::Side::Top, PortIo::Bidirectional),
            entry("B", sch::Side::Bottom, PortIo::Input),
        ],
        ..Default::default()
    };
    let id = top.next();
    top.add(item(id, Kind::SheetSymbol(symbol)));
    top.r("R1", 85.0, 140.0).wire(&[(90.08, 140.0), (100.0, 140.0)]);
    top.r("R2", 155.0, 140.0).wire(&[(140.0, 140.0), (149.92, 140.0)]);
    top.r("R3", 104.92, 170.0).wire(&[(110.0, 150.0), (110.0, 170.0)]);
    top.r("R4", 104.92, 90.0).wire(&[(110.0, 110.0), (110.0, 90.0)]);

    let mut child = Draw::new(2, "Child");
    let ports = [
        port("L", (40.0, 150.0), PortIo::Input, false),
        port("R", (40.0, 120.0), PortIo::Output, false),
        port("T", (80.0, 150.0), PortIo::Bidirectional, true),
        port("B", (80.0, 100.0), PortIo::Input, true),
    ];
    for p in ports {
        let id = child.next();
        child.add(item(id, Kind::Port(p)));
    }
    child.r("R5", 60.0, 150.0).wire(&[(50.51, 150.0), (54.92, 150.0)]);
    child.r("R6", 20.0, 120.0).wire(&[(25.08, 120.0), (40.0, 120.0)]);
    child.r("R7", 90.0, 150.0).wire(&[(80.0, 150.0), (84.92, 150.0)]);
    child.r("R8", 90.0, 110.51).wire(&[(80.0, 110.51), (84.92, 110.51)]);
    project(vec![top, child])
}

#[test]
fn sheet_pins_and_hierarchical_labels_keep_their_side_and_orientation() {
    let p = oriented();
    let dir = temp_dir("oriented");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    let parse_at = |n: &coppercraft_kicad::sexpr::Node| {
        let a = n.find("at").unwrap();
        (a.arg(0).unwrap().parse::<f64>().unwrap(), a.arg(1).unwrap().parse::<f64>().unwrap(), a.arg(2).unwrap().parse::<f64>().unwrap())
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;

    let top = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(&files.root_sheet).unwrap()).unwrap();
    let sheet = top.find("sheet").unwrap();
    let at = sheet.find("at").unwrap();
    let size = sheet.find("size").unwrap();
    let (sx, sy) = (at.arg(0).unwrap().parse::<f64>().unwrap(), at.arg(1).unwrap().parse::<f64>().unwrap());
    let (sw, sh) = (size.arg(0).unwrap().parse::<f64>().unwrap(), size.arg(1).unwrap().parse::<f64>().unwrap());
    let pins: std::collections::BTreeMap<String, (f64, f64, f64)> = sheet.find_all("pin").map(|p| (p.arg(0).unwrap().to_string(), parse_at(p))).collect();
    let pin = |name: &str| *pins.get(name).unwrap_or_else(|| panic!("no sheet pin {name}"));
    for (name, x, y, angle) in [
        ("L", sx, sy + 10.0, 180.0),
        ("R", sx + sw, sy + 10.0, 0.0),
        ("T", sx + 10.0, sy, 90.0),
        ("B", sx + 10.0, sy + sh, 270.0),
    ] {
        let got = pin(name);
        assert!(near(got.0, x) && near(got.1, y) && got.2 == angle, "{name}: {got:?}, want ({x}, {y}, {angle})");
    }

    let child_file = files.schematics.iter().find(|f| std::fs::read_to_string(f.as_path()).is_ok_and(|t| t.contains("(hierarchical_label"))).expect("the child sheet");
    let child = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(child_file).unwrap()).unwrap();
    let labels: std::collections::BTreeMap<String, (f64, f64, f64)> = child.find_all("hierarchical_label").map(|l| (l.arg(0).unwrap().to_string(), parse_at(l))).collect();
    let label = |name: &str| *labels.get(name).unwrap_or_else(|| panic!("no hierarchical label {name}"));
    for (name, x, y, angle) in [("L", 50.51, 60.0, 180.0), ("R", 40.0, 90.0, 0.0), ("T", 80.0, 60.0, 90.0), ("B", 80.0, 99.49, 270.0)] {
        let got = label(name);
        assert!(near(got.0, x) && near(got.1, y) && got.2 == angle, "{name}: {got:?}, want ({x}, {y}, {angle})");
    }

    let back = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
    assert_eq!(groups(&back), groups(&p), "the exported sheets read back as the same nets");
}

#[test]
fn kicad_reads_the_same_netlist() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_reads_the_same_netlist", "kicad-cli") };
    let designs = [
        ("flat", flat()),
        ("flat-scope", scoped(flat(), "Flat")),
        ("spelled", spelled()),
        ("children", children()),
        ("children-global", scoped(children(), "Global")),
        ("automatic-flat-ports", automatic_flat_ports()),
        ("oriented", oriented()),
    ];
    let wrong: String = designs.iter().filter_map(|(tag, p)| differences(&cli, p, tag)).collect();
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn automatic_scope_with_ports_and_empty_sheet_symbols_writes_global_labels() {
    let p = automatic_flat_ports();
    let nl = coppercraft_connect::netlist(&p);
    assert_eq!(nl.net_of("R1", "1"), nl.net_of("R2", "1"), "{:?}", nl.nets);
    assert_eq!(nl.net_of("R1", "1"), Some("SIG"));
    let dir = temp_dir("automatic-flat-ports");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let top = std::fs::read_to_string(dir.join("demo.kicad_sch")).unwrap();
    let child = std::fs::read_to_string(dir.join("Child.kicad_sch")).unwrap();
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    for text in [&top, &child] {
        assert!(text.contains("(global_label \"SIG\""), "{text}");
        assert!(!text.contains("(hierarchical_label \"SIG\""), "{text}");
    }
}

/// Two local labels on different sheets joined only by their flat bus ports are global in KiCad;
/// an unrelated same-name pair not named by a bus port stays local on each sheet.
#[test]
fn flat_bus_ports_join_cross_sheet_labels_in_kicad_too() {
    let mut a = Draw::new(1, "A");
    a.port(50.0, 100.0, "D[0..1]");
    a.r("R1", 100.0, 100.0).wire(&[(105.08, 100.0), (130.0, 100.0)]).label(130.0, 100.0, "D0");
    a.r("R2", 100.0, 60.0).wire(&[(105.08, 60.0), (130.0, 60.0)]).label(130.0, 60.0, "CTRL");
    let mut b = Draw::new(2, "B");
    b.port(50.0, 100.0, "D[0..1]");
    b.r("R3", 100.0, 100.0).wire(&[(105.08, 100.0), (130.0, 100.0)]).label(130.0, 100.0, "D0");
    b.r("R4", 100.0, 60.0).wire(&[(105.08, 60.0), (130.0, 60.0)]).label(130.0, 60.0, "CTRL");
    let p = scoped(project(vec![a, b]), "Flat");
    let nl = coppercraft_connect::netlist(&p);
    assert_eq!(nl.net_of("R1", "2"), nl.net_of("R3", "2"), "{:?}", nl.nets);
    let d0 = nl.net_of("R1", "2").unwrap();
    assert_ne!(nl.net_of("R2", "2"), nl.net_of("R4", "2"), "{:?}", nl.nets);
    assert_ne!(nl.net_of("R2", "2"), Some(d0));
    assert_ne!(nl.net_of("R4", "2"), Some(d0));

    let dir = temp_dir("flat-bus-labels");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let a = std::fs::read_to_string(dir.join("A.kicad_sch")).unwrap();
    let b = std::fs::read_to_string(dir.join("B.kicad_sch")).unwrap();
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    for text in [&a, &b] {
        assert!(text.contains("(global_label \"D0\""), "{text}");
        assert!(!text.contains("(label \"D0\""), "{text}");
        assert!(text.contains("(label \"CTRL\""), "{text}");
        assert!(!text.contains("(global_label \"CTRL\""), "{text}");
    }
    if let Some(cli) = kicad_cli() {
        assert_eq!(differences(&cli, &p, "flat-bus-labels"), None);
    } else {
        coppercraft_skips::skip("flat_bus_ports_join_cross_sheet_labels_in_kicad_too", "kicad-cli");
    }
}

#[test]
fn kicad_reads_the_examples_netlists() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_reads_the_examples_netlists", "kicad-cli") };
    let examples = [
        ("led-board", include_str!("../../../examples/led-board/design.json")),
        ("rp2040-min", include_str!("../../../examples/rp2040-min/design.json")),
        ("rp2040-hierarchy", include_str!("../../../examples/rp2040-hierarchy/design.json")),
        ("usb-4layer", include_str!("../../../examples/usb-4layer/design.json")),
        ("usb-hub", include_str!("../../../examples/usb-hub/design.json")),
        ("usb_led_board", include_str!("../../../examples/usb_led_board.json")),
    ];
    let mut wrong = String::new();
    for (name, script) in examples {
        let script: Value = serde_json::from_str(script).unwrap();
        // The schematic half of the script: the board and fab steps do not change a sheet.
        let dir = temp_dir(name);
        let mut steps: Vec<Value> = script
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| {
                let id = c["command"].as_str().unwrap();
                id.starts_with("sch.") || id.starts_with("part.") || id.starts_with("project.new") || id == "project.save"
            })
            .cloned()
            .collect();
        for c in steps.iter_mut().filter(|c| c["command"] == "project.save") {
            c["params"]["path"] = json!(dir.join(format!("{name}.ccprj")));
        }
        let mut s = coppercraft_engine::session();
        s.run_script(&json!(steps)).unwrap_or_else(|e| panic!("{name}: {e}"));
        wrong += &differences(&cli, &s.project, name).unwrap_or_default();
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The pins joined on a one-sheet schematic by KiCad's rule: only what is on the same point, in
/// whole steps of 100 nm, and what a junction or a label is on.
fn joined_on_sheet(file: &Path) -> Groups {
    use coppercraft_kicad::sexpr::{Node, parse};
    type At = (i64, i64);
    let step = |n: &Node, k: usize| (n.arg(k).unwrap().parse::<f64>().unwrap() * 1e4).round() as i64;
    let xy = |n: &Node, k: usize| (step(n, k), step(n, k + 1));
    let on = |p: At, w: &[At]| (w[1].0 - w[0].0) * (p.1 - w[0].1) == (w[1].1 - w[0].1) * (p.0 - w[0].0) && (p.0 - w[0].0) * (p.0 - w[1].0) + (p.1 - w[0].1) * (p.1 - w[1].1) <= 0;
    let root = parse(&std::fs::read_to_string(file).unwrap()).unwrap();
    // Sets of what is joined: points, names (at no point) and pins.
    let mut sets: Vec<(BTreeSet<At>, BTreeSet<String>, BTreeSet<String>)> = vec![];
    let wires: Vec<Vec<At>> = root.find_all("wire").map(|w| w.find("pts").unwrap().find_all("xy").map(|p| xy(p, 0)).collect()).collect();
    sets.extend(wires.iter().map(|w| (w.iter().copied().collect(), Default::default(), Default::default())));
    let touched = |p: At| wires.iter().filter(|w| on(p, w)).flatten().copied().chain([p]).collect::<BTreeSet<At>>();
    sets.extend(root.find_all("junction").map(|j| (touched(xy(j.find("at").unwrap(), 0)), Default::default(), Default::default())));
    for l in ["label", "global_label", "hierarchical_label"].iter().flat_map(|k| root.find_all(k)) {
        sets.push((touched(xy(l.find("at").unwrap(), 0)), [l.arg(0).unwrap().to_string()].into(), Default::default()));
    }
    let word = |n: &Node, k: &str| n.find(k).and_then(|x| x.arg(0)).unwrap_or("").to_string();
    for s in root.find_all("symbol") {
        let (at, name) = (s.find("at").unwrap(), word(s, "lib_id"));
        let reference = s.find_all("property").find(|p| p.arg(0) == Some("Reference")).and_then(|p| p.arg(1)).unwrap().to_string();
        let turn = Placement { rotation: at.arg(2).unwrap().parse().unwrap(), ..Default::default() };
        let lib = root.find("lib_symbols").unwrap().find_all("symbol").find(|l| l.arg(0) == Some(&name)).unwrap();
        for p in lib.find_all("symbol").flat_map(|u| u.find_all("pin")) {
            let (local, here) = (xy(p.find("at").unwrap(), 0), xy(at, 0));
            let d = turn.apply(pt(local.0, local.1));
            let pin = if reference.starts_with('#') { (Default::default(), [word(p, "name")].into()) } else { ([format!("{reference}.{}", word(p, "number"))].into(), Default::default()) };
            sets.push(([(here.0 + d.x, here.1 - d.y)].into(), pin.1, pin.0));
        }
    }
    let mut done: Vec<(BTreeSet<At>, BTreeSet<String>, BTreeSet<String>)> = vec![];
    for mut s in sets {
        let (meet, apart): (Vec<_>, Vec<_>) = done.into_iter().partition(|d| !d.0.is_disjoint(&s.0) || !d.1.is_disjoint(&s.1));
        for m in meet {
            s.0.extend(m.0);
            s.1.extend(m.1);
            s.2.extend(m.2);
        }
        done = apart;
        done.push(s);
    }
    done.into_iter().map(|d| d.2).filter(|g| g.len() > 1).collect()
}

/// A mil, less than the 2 mil in which things on a sheet still join.
const OFF: f64 = 0.0254;

/// Things joined though they are a little off each other, each beside what it must not join.
fn a_little_off() -> Vec<(&'static str, Project)> {
    let draw = |f: &dyn Fn(&mut Draw)| {
        let mut d = Draw::new(1, "A");
        f(&mut d);
        project(vec![d])
    };
    let pair = |d: &mut Draw, x: f64| {
        d.r("R1", 100.0, 100.0).r("R2", 150.0, 100.0).wire(&[(105.08, 100.0), (x, 100.0)]);
    };
    vec![
        ("end-pin", draw(&|d| { pair(d, 144.92 - OFF); })),
        ("end-pin-label", draw(&|d| { d.r("R3", 100.0, 60.0).label(105.08, 60.0, "SIG"); pair(d, 144.92 - OFF); d.label(144.92 - OFF, 100.0, "SIG"); })),
        ("end-side", draw(&|d| { pair(d, 144.92); d.r("R3", 100.0, 80.0).wire(&[(105.08, 80.0), (120.0, 80.0), (120.0, 100.0 - OFF)]); })),
        // The label on the slanted wire's middle is off the straight line to the pin.
        ("slanted", draw(&|d| { d.r("R1", 100.0, 100.0).r("R2", 150.0, 90.0).wire(&[(105.08, 100.0), (144.92 - OFF, 90.0)]).label(125.0, 95.0, "SIG").r("R3", 100.0, 60.0).label(105.08, 60.0, "SIG"); })),
        // A corner on the wire's side joins nothing, also when the wire's end moves.
        ("corner-near", draw(&|d| { pair(d, 144.92 - OFF); d.r("R3", 100.0, 80.0).r("R4", 140.0, 80.0).wire(&[(105.08, 80.0), (115.0, 80.0), (120.0, 100.0), (125.0, 80.0), (134.92, 80.0)]); })),
        ("label-side", draw(&|d| { pair(d, 144.92); d.label(120.0, 100.0 + OFF, "SIG").r("R3", 100.0, 60.0).label(105.08, 60.0 + OFF, "SIG"); })),
        // The short wire to it needs its dot on the long wire, whichever side the label is.
        ("label-below", draw(&|d| { pair(d, 144.92); d.label(120.0, 100.0 - OFF, "SIG").r("R3", 100.0, 60.0).label(105.08, 60.0, "SIG"); })),
        // A dot KiCad rounds off the wire must not bend the wire off the pin of R3.
        ("dot-off", draw(&|d| {
            d.r("R1", 100.0, 100.0).r("R2", 100.0, 60.0).r("R3", 100.0, 80.0).wire(&[(105.08, 100.0), (105.08, 60.0)]);
            d.add(item(d.next(), Kind::Junction { at: pt(mm(105.07994), mm(80.0)) }));
        })),
        ("power", draw(&|d| { pair(d, 144.92); d.ground(120.0, 100.0 - OFF).r("R3", 100.0, 60.0).ground(105.08 + OFF, 60.0); })),
        ("port", draw(&|d| { d.r("R1", 100.0, 100.0).wire(&[(70.0 + OFF, 100.0), (94.92, 100.0)]).port(60.0, 100.0, "SIG").r("R3", 100.0, 60.0).port(105.08, 60.0 + OFF, "SIG"); })),
        ("pin-pin", draw(&|d| { d.r("R1", 100.0, 100.0).r("R2", 110.16 + OFF, 100.0); })),
        // Two ends that meet nothing else.
        ("end-end", draw(&|d| { pair(d, 120.0); d.wire(&[(120.0 + OFF, 100.0), (144.92, 100.0)]); })),
        // On our grid of nanometres KiCad rounds the part and its pin apart: 0.00006 + 0.00006.
        ("rounded", draw(&|d| {
            for (r, x) in [("R1", 100.00006), ("R2", 150.00006)] {
                d.r(r, x, 100.00006);
                if let Kind::Component(c) = &mut d.0.items.last_mut().unwrap().kind {
                    (c.symbol.pins[0].at.x, c.symbol.pins[1].at.x) = (mm(-2.54006), mm(2.54006));
                }
            }
            d.wire(&[(105.08012, 100.00006), (144.92, 100.00006)]).label(120.0, 100.00006, "SIG").r("R3", 100.0, 60.0).label(105.08, 60.0, "SIG");
        })),
    ]
}

#[test]
fn things_a_little_off_each_other_are_written_on_one_point() {
    let cli = kicad_cli();
    let mut wrong = String::new();
    for (tag, p) in a_little_off() {
        let before = p.clone();
        let ours: Groups = coppercraft_connect::netlist(&p).nets.iter().map(|n| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect::<BTreeSet<_>>()).filter(|g| g.len() > 1).collect();
        assert!(!ours.is_empty(), "{tag}: nothing is joined");
        let dir = temp_dir(tag);
        let written = joined_on_sheet(&coppercraft_kicad::write_project(&p, &dir, "demo").unwrap().root_sheet);
        assert_eq!(p, before, "{tag}: the project itself stays as it is");
        if ours != written {
            wrong += &format!("{tag}\n  ours:    {ours:?}\n  written: {written:?}\n");
        }
        wrong += &cli.as_ref().and_then(|c| differences(c, &p, tag)).unwrap_or_default();
    }
    assert!(wrong.is_empty(), "{wrong}");
    if cli.is_none() {
        coppercraft_skips::skip("things_a_little_off_each_other_are_written_on_one_point", "kicad-cli");
    }
}

/// A sheet symbol at (150, y + 10) whose entries are on its left, 10 mm apart from y down.
fn symbol(d: &mut Draw, name: &str, sheet: &str, y: f64, entries: &[&str]) {
    let entries = entries.iter().enumerate().map(|(k, n)| sch::SheetEntry { name: n.to_string(), side: sch::Side::Left, offset: mm(10.0 + 10.0 * k as f64), io: PortIo::Bidirectional, ..Default::default() }).collect();
    let symbol = sch::SheetSymbol { at: pt(mm(150.0), mm(y + 10.0)), size: pt(mm(30.0), mm(30.0)), name: name.into(), file: format!("{sheet}.SchDoc"), entries, ..Default::default() };
    d.add(item(d.next(), Kind::SheetSymbol(symbol)));
}

/// A sheet with R10 on port SIG and R11 on port EN, and a net LOC of its own.
fn channel(id: u64, name: &str) -> Draw {
    let mut d = Draw::new(id, name);
    d.r("R10", 100.0, 100.0).wire(&[(70.0, 100.0), (94.92, 100.0)]).port(60.0, 100.0, "SIG");
    d.r("R11", 100.0, 80.0).wire(&[(70.0, 80.0), (94.92, 80.0)]).port(60.0, 80.0, "EN");
    d.wire(&[(105.08, 100.0), (120.0, 100.0)]).label(120.0, 100.0, "LOC").wire(&[(105.08, 80.0), (120.0, 80.0)]).label(120.0, 80.0, "LOC");
    d
}

/// One sheet under two sheet symbols: its parts are R10.1 and R10.2.
fn twice() -> Project {
    let mut top = Draw::new(1, "Top");
    top.r("R1", 100.0, 100.0).wire(&[(105.08, 100.0), (150.0, 100.0)]).r("R2", 100.0, 90.0).wire(&[(105.08, 90.0), (150.0, 90.0)]);
    symbol(&mut top, "Left", "Ch", 100.0, &["SIG", "EN"]);
    top.r("R3", 100.0, 40.0).wire(&[(105.08, 40.0), (150.0, 40.0)]);
    symbol(&mut top, "Right", "Ch", 40.0, &["SIG"]);
    project(vec![top, channel(2, "Ch")])
}

/// `Repeat(Amp, 1, 3)`: SIG of each channel on its own member of a bus, EN shared by all three.
fn repeated() -> Project {
    let mut top = Draw::new(1, "Top");
    symbol(&mut top, "Repeat(Amp, 1, 3)", "Amp", 100.0, &["Repeat(SIG)", "EN"]);
    top.wire(&[(130.0, 100.0), (150.0, 100.0)]).label(130.0, 120.0, "SIG[1..3]");
    top.add(item(top.next(), Kind::Bus { points: vec![pt(mm(130.0), mm(130.0)), pt(mm(130.0), mm(95.0))], style: Default::default() }));
    top.r("R7", 100.0, 90.0).wire(&[(105.08, 90.0), (150.0, 90.0)]);
    for (k, name) in ["R1", "R2", "R3"].iter().enumerate() {
        let y = 60.0 - 10.0 * k as f64;
        top.r(name, 100.0, y).wire(&[(105.08, y), (120.0, y)]).label(120.0, y, &format!("SIG{}", k + 1));
    }
    project(vec![top, channel(2, "Amp")])
}

/// A sheet repeated inside a sheet that is used twice: R10.1.2 is channel 1 inside channel 2.
fn nested() -> Project {
    let mut top = Draw::new(1, "Top");
    for (k, name) in ["A", "B"].iter().enumerate() {
        let y = 100.0 - 60.0 * k as f64;
        top.r(&format!("R{}", k + 1), 100.0, y).wire(&[(105.08, y), (150.0, y)]);
        symbol(&mut top, name, "Mid", y, &["EN"]);
    }
    let mut mid = Draw::new(2, "Mid");
    mid.port(60.0, 90.0, "EN").wire(&[(70.0, 90.0), (150.0, 90.0)]).r("R5", 100.0, 60.0).wire(&[(94.92, 60.0), (80.0, 60.0), (80.0, 90.0)]);
    symbol(&mut mid, "Repeat(Amp, 1, 2)", "Amp", 100.0, &["Repeat(SIG)", "EN"]);
    mid.wire(&[(130.0, 100.0), (150.0, 100.0)]).label(130.0, 120.0, "SIG[1..2]");
    mid.add(item(mid.next(), Kind::Bus { points: vec![pt(mm(130.0), mm(130.0)), pt(mm(130.0), mm(95.0))], style: Default::default() }));
    mid.r("R6", 100.0, 120.0).wire(&[(105.08, 120.0), (115.0, 120.0)]).label(115.0, 120.0, "SIG2");
    project(vec![top, mid, channel(3, "Amp")])
}

#[test]
fn kicad_reads_repeated_sheets_with_their_channel_names() {
    let designs = [("twice", twice()), ("repeat", repeated()), ("nested", nested()), ("repeat-global", scoped(repeated(), "Global"))];
    for (tag, p) in &designs {
        // The designs are what they are meant to be: every channel has parts of its own.
        let nl = coppercraft_connect::netlist(p);
        // In Global scope the port SIG is one net in every channel, which joins the bus members.
        let joined: &[&str] = if *tag == "repeat-global" { &["net SIG1 also named SIG2, SIG3"] } else { &[] };
        assert_eq!(nl.warnings, joined, "{tag}");
        let want = match *tag {
            "twice" => ("R10.2", "1", "R3"),
            "nested" => ("R11.2.1", "1", "R2"),
            _ => ("R10.3", "1", "R3"),
        };
        let net = nl.net_of(want.0, want.1).unwrap_or_else(|| panic!("{tag}: no {}", want.0));
        assert!(nl.get(net).unwrap().pins.iter().any(|x| x.designator == want.2), "{tag}: {net}");
        let dir = temp_dir(tag);
        let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
        assert!(files.warnings.is_empty(), "{tag}: {:?}", files.warnings);
    }
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_reads_repeated_sheets_with_their_channel_names", "kicad-cli") };
    let wrong: String = designs.iter().filter_map(|(tag, p)| differences(&cli, p, tag)).collect();
    assert!(wrong.is_empty(), "{wrong}");
}

/// A repeated sheet in Global scope: its label joins the channels under the name as drawn, in our netlist and in KiCad's.
#[test]
fn a_repeated_sheets_label_stays_as_drawn_in_global_scope() {
    let mut top = Draw::new(1, "Top");
    symbol(&mut top, "Left", "Ch", 100.0, &[]);
    symbol(&mut top, "Right", "Ch", 40.0, &[]);
    let mut ch = Draw::new(2, "Ch");
    ch.r("R10", 100.0, 100.0).wire(&[(105.08, 100.0), (120.0, 100.0)]).label(120.0, 100.0, "SIG");
    ch.r("R11", 100.0, 80.0).wire(&[(105.08, 80.0), (115.0, 80.0)]).power(115.0, 80.0, "GND");
    let p = scoped(project(vec![top, ch]), "Global");
    let nl = coppercraft_connect::netlist(&p);
    assert_eq!(nl.net_of("R10.1", "2"), nl.net_of("R10.2", "2"));
    assert_eq!(nl.net_of("R11.1", "2"), nl.net_of("R11.2", "2"));
    assert_ne!(nl.net_of("R10.1", "2"), nl.net_of("R11.1", "2"));
    let dir = temp_dir("repeated-label");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let text = std::fs::read_to_string(dir.join("Ch.kicad_sch")).unwrap();
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    let root = coppercraft_kicad::sexpr::parse(&text).unwrap();
    let labels: Vec<_> = ["label", "global_label"].into_iter().flat_map(|k| root.find_all(k).map(move |n| (k, n.arg(0).unwrap_or("").to_string()))).collect();
    assert_eq!(labels, [("global_label", "SIG".to_string())]);
    assert!(text.contains("(power global)"), "{text}");
    assert!(root.find_all("symbol").any(|s| s.find_all("property").any(|f| f.arg(0) == Some("Value") && f.arg(1) == Some("GND"))), "{text}");
    match kicad_cli() {
        Some(cli) => assert_eq!(differences(&cli, &p, "repeated-label"), None),
        None => coppercraft_skips::skip("a_repeated_sheets_label_stays_as_drawn_in_global_scope", "kicad-cli"),
    }
}

/// The symbols of a written sheet by reference: (dnp, on_board, the references of its instances).
fn symbols(dir: &Path, file: &str) -> Vec<(String, String, Vec<String>)> {
    let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(dir.join(file)).unwrap()).unwrap();
    let word = |n: &coppercraft_kicad::sexpr::Node, k: &str| n.find(k).and_then(|x| x.arg(0)).unwrap_or("").to_string();
    root.find_all("symbol")
        .map(|s| {
            let paths = s.find("instances").and_then(|i| i.find("project")).map(|p| p.find_all("path").map(|x| word(x, "reference")).collect()).unwrap_or_default();
            (word(s, "dnp"), word(s, "on_board"), paths)
        })
        .filter(|s: &(String, String, Vec<String>)| !s.2.iter().any(|r| r.starts_with('#')))
        .collect()
}

#[test]
fn a_repeated_sheet_is_one_file_with_a_reference_for_each_channel() {
    let dir = temp_dir("refs");
    let files = coppercraft_kicad::write_project(&repeated(), &dir, "demo").unwrap();
    assert_eq!(files.schematics.len(), 2, "{:?}", files.schematics);
    let mut refs: Vec<Vec<String>> = symbols(&dir, "Amp.kicad_sch").into_iter().map(|s| s.2).collect();
    refs.sort();
    assert_eq!(refs, [["R10.1", "R10.2", "R10.3"], ["R11.1", "R11.2", "R11.3"]]);
    // Three sheets on the parent, each with a pin SIG, on pages of their own.
    let top = std::fs::read_to_string(dir.join("demo.kicad_sch")).unwrap();
    for want in ["\"Amp1\"", "\"Amp2\"", "\"Amp3\"", "(page \"2\")", "(page \"3\")", "(page \"4\")", "(label \"SIG2\"", "(label \"Amp_EN\""] {
        assert!(top.contains(want), "no {want}");
    }
    assert_eq!(top.matches("(pin \"SIG\"").count(), 3);
    assert!(!top.contains("Repeat("), "KiCad has no Repeat");
}

#[test]
fn the_board_part_of_a_channel_points_at_its_own_sheet_instance() {
    let mut p = repeated();
    let part = |d: &str| -> coppercraft_model::pcb::Component {
        serde_json::from_value(json!({"id": 0, "designator": d, "placement": {"at": {"x": 0, "y": 0}, "rotation": 0.0, "mirror": false}, "footprint": {"name": "F", "description": "", "items": []}, "params": [], "unique_id": "", "locked": false})).unwrap()
    };
    p.boards.push(coppercraft_model::pcb::Board { components: ["R10.2", "R10.3", "R7"].map(|d| part(d).into()).into(), ..Default::default() }.into());
    let dir = temp_dir("board");
    coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(dir.join("demo.kicad_pcb")).unwrap()).unwrap();
    let paths: Vec<&str> = board.find_all("footprint").map(|f| f.find("path").and_then(|x| x.arg(0)).expect("a path")).collect();
    // /root/sheet symbol of the channel/part for the channels, /root/part for R7.
    assert_eq!(paths.iter().map(|x| x.matches('/').count()).collect::<Vec<_>>(), [3, 3, 2], "{paths:?}");
    assert_ne!(paths[0], paths[1]);
    assert_eq!(paths[0].rsplit_once('/').unwrap().1, paths[1].rsplit_once('/').unwrap().1, "one symbol, two instances");
}

/// U1 has two units and a pin 8 that belongs to both; only the second unit's is wired.
fn shared_pin() -> Project {
    let mut a = Draw::new(1, "A");
    for unit in [1, 2] {
        let mut u = resistor("U1", "dual", pt(mm(100.0), mm(120.0 - 40.0 * unit as f64)), "uid-U1");
        (u.part, u.part_count) = (unit, 2);
        u.symbol.pins[0].part = 1;
        u.symbol.pins[1].part = 2;
        u.symbol.pins.push(pin("8", pt(0, mm(-2.54)), 270.0));
        a.add(item(a.next(), Kind::Component(u)));
    }
    a.r("R1", 130.0, 34.92).wire(&[(100.0, 34.92), (124.92, 34.92)]);
    a.r("R2", 70.0, 80.0).wire(&[(75.08, 80.0), (94.92, 80.0)]).r("R3", 130.0, 40.0).wire(&[(105.08, 40.0), (124.92, 40.0)]);
    project(vec![a])
}

/// R2 and its wire to R3 are under a compile mask; R1 is not fitted in the active variant.
fn masked_and_not_fitted() -> Project {
    let mut a = Draw::new(1, "A");
    a.r("R1", 100.0, 100.0).r("R2", 100.0, 80.0).r("R3", 140.0, 80.0).r("R4", 140.0, 100.0);
    a.wire(&[(105.08, 100.0), (134.92, 100.0)]).wire(&[(105.08, 80.0), (107.0, 80.0)]).wire(&[(107.0, 80.0), (134.92, 80.0)]).wire(&[(120.0, 80.0), (120.0, 100.0)]);
    a.add(item(90, Kind::CompileMask { a: pt(mm(90.0), mm(75.0)), b: pt(mm(110.0), mm(85.0)) }));
    let mut p = project(vec![a]);
    p.variants.push(coppercraft_model::Variant { name: "Lite".into(), active: true, not_fitted: vec!["R1".into()], ..Default::default() }.into());
    coppercraft_connect::variants::load(&mut p);
    p
}

#[test]
fn kicad_reads_shared_pins_and_leaves_masked_parts_out() {
    let (shared, masked) = (shared_pin(), masked_and_not_fitted());
    let nl = coppercraft_connect::netlist(&shared);
    assert_eq!(nl.net_of("U1", "8"), nl.net_of("R1", "1"), "{:?}", nl.nets);
    let nl = coppercraft_connect::netlist(&masked);
    assert!(nl.net_of("R2", "2").is_none() && nl.net_of("R3", "1") == nl.net_of("R1", "2"), "{:?}", nl.nets);
    for (tag, p) in [("shared", &shared), ("masked", &masked)] {
        let dir = temp_dir(tag);
        let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
        assert!(files.warnings.is_empty(), "{tag}: {:?}", files.warnings);
        if tag == "masked" {
            // Still drawn, but not a part of the board or the bill of materials; R1 is not fitted.
            let mut marks: Vec<(String, String, String)> = symbols(&dir, "demo.kicad_sch").into_iter().map(|s| (s.2[0].clone(), s.0, s.1)).collect();
            marks.sort();
            let want = [("R1", "yes", "yes"), ("R2", "no", "no"), ("R3", "no", "yes"), ("R4", "no", "yes")].map(|(r, dnp, on)| (r.to_string(), dnp.to_string(), on.to_string()));
            assert_eq!(marks, want);
        }
    }
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_reads_shared_pins_and_leaves_masked_parts_out", "kicad-cli") };
    let wrong: String = [("shared", &shared), ("masked", &masked)].iter().filter_map(|(tag, p)| differences(&cli, p, tag)).collect();
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn a_part_marked_as_not_on_the_board_is_left_off_in_kicad_too() {
    use coppercraft_model::sch::PartType;
    let mut a = Draw::new(1, "A");
    a.r("R1", 100.0, 100.0).r("R2", 100.0, 80.0).r("R3", 100.0, 60.0);
    let mut p = project(vec![a]);
    for item in p.sheets.iter_mut().flat_map(|s| &mut s.items) {
        if let Kind::Component(c) = &mut item.kind {
            c.attrs.kind = match c.designator.as_str() { "R2" => PartType::Graphical, "R3" => PartType::Mechanical, _ => PartType::Standard };
        }
    }
    let dir = temp_dir("marked");
    coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let mut marks: Vec<(String, String)> = symbols(&dir, "demo.kicad_sch").into_iter().map(|s| (s.2[0].clone(), s.1)).collect();
    let text = std::fs::read_to_string(dir.join("demo.kicad_sch")).unwrap();
    marks.sort();
    assert_eq!(marks, [("R1", "yes"), ("R2", "no"), ("R3", "no")].map(|(r, on)| (r.to_string(), on.to_string())));
    // A logo is not bought; a mechanical part is.
    assert_eq!(text.matches("(in_bom no)").count(), text.matches("(in_bom ").count() - text.matches("(in_bom yes)").count());
    assert!(text.contains("(in_bom no)"));
}

#[test]
fn a_part_not_fitted_in_only_some_channels_is_warned_about() {
    let variant = |off: &[&str]| {
        let mut p = repeated();
        p.variants.push(coppercraft_model::Variant { name: "Lite".into(), active: true, not_fitted: off.iter().map(|s| s.to_string()).collect(), ..Default::default() }.into());
        coppercraft_connect::variants::load(&mut p);
        let dir = temp_dir("fit");
        let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        let dnp: Vec<String> = symbols(&dir, "Amp.kicad_sch").into_iter().filter(|s| s.0 == "yes").map(|s| s.2[0].clone()).collect();
        (dnp, files.warnings)
    };
    // Every channel: the one symbol is Do Not Populate. One channel: KiCad's symbol cannot say it.
    let (dnp, warnings) = variant(&["R10.1", "R10.2", "R10.3"]);
    assert!(dnp == ["R10.1"] && warnings.is_empty(), "{dnp:?} {warnings:?}");
    let (dnp, warnings) = variant(&["R11.2"]);
    assert!(dnp.is_empty() && warnings.len() == 1 && warnings[0].starts_with("R11.2: not fitted"), "{dnp:?} {warnings:?}");
}

#[test]
fn a_sheet_symbol_that_cannot_be_repeated_is_warned_about() {
    let mut p = repeated();
    if let Kind::SheetSymbol(s) = &mut p.sheets[0].items[0].kind {
        s.name = "Repeat(Amp, 3, 1)".into();
    }
    let dir = temp_dir("bad");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    assert!(files.warnings.iter().any(|w| w.contains("Repeat(Amp, 3, 1)") && w.contains("first channel 3 is after the last 1")), "{:?}", files.warnings);
    let dir = temp_dir("plain");
    let files = coppercraft_kicad::write_project(&flat(), &dir, "demo").unwrap();
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
}

fn scoped(mut p: Project, scope: &str) -> Project {
    p.params.push(Param { name: coppercraft_connect::SCOPE_PARAM.into(), value: scope.into() });
    p
}

/// Designs KiCad may read as other nets, and what the warning must name (nothing: the same nets).
fn renamed() -> Vec<(&'static str, Project, Vec<&'static str>)> {
    let sheet = |id, name: &str, f: &dyn Fn(&mut Draw)| {
        let mut d = Draw::new(id, name);
        f(&mut d);
        d
    };
    let two = |a: &dyn Fn(&mut Draw), b: &dyn Fn(&mut Draw)| project(vec![sheet(1, "A", a), sheet(2, "B", b)]);
    // Two connectors joined by a harness: R1 to R3 is SCK, R2 to R4 is MOSI.
    let harness = |labelled: bool| {
        two(
            &|d| {
                d.connector(150.0, 100.0, sch::Side::Right).connector(200.0, 100.0, sch::Side::Left);
                d.add(item(d.next(), Kind::SignalHarness { points: vec![pt(mm(160.0), mm(90.0)), pt(mm(200.0), mm(90.0))], name: "SPI".into(), width: None }));
                d.r("R1", 100.0, 95.0).wire(&[(105.08, 95.0), (150.0, 95.0)]).r("R2", 100.0, 90.0).wire(&[(105.08, 90.0), (150.0, 90.0)]);
                d.r("R3", 230.0, 95.0).wire(&[(210.0, 95.0), (224.92, 95.0)]).r("R4", 230.0, 90.0).wire(&[(210.0, 90.0), (224.92, 90.0)]);
                if labelled {
                    d.label(120.0, 95.0, "SCK").label(215.0, 95.0, "SCK").label(120.0, 90.0, "MOSI").label(215.0, 90.0, "MOSI");
                }
            },
            &|d| {
                d.r("R9", 100.0, 100.0);
            },
        )
    };
    // One connector, and labels that name its harness and a signal of it.
    let signals = || {
        two(
            &|d| {
                d.connector(150.0, 100.0, sch::Side::Right);
                d.add(item(d.next(), Kind::SignalHarness { points: vec![pt(mm(160.0), mm(90.0)), pt(mm(180.0), mm(90.0))], name: "SPI".into(), width: None }));
                d.r("R1", 100.0, 95.0).wire(&[(105.08, 95.0), (150.0, 95.0)]).r("R2", 100.0, 90.0).wire(&[(105.08, 90.0), (150.0, 90.0)]);
                d.r("R3", 230.0, 95.0).wire(&[(210.0, 95.0), (224.92, 95.0)]).label(215.0, 95.0, "SPI.SCK");
                d.r("R4", 230.0, 90.0).wire(&[(210.0, 90.0), (224.92, 90.0)]).label(215.0, 90.0, "SPI.MOSI");
            },
            &|d| {
                d.r("R9", 100.0, 100.0);
            },
        )
    };
    // A sheet used twice, whose two connectors a harness joins: each channel has its own nets.
    let channels = || {
        let mut top = Draw::new(1, "A");
        let symbol = sch::SheetSymbol { at: pt(mm(150.0), mm(110.0)), size: pt(mm(30.0), mm(20.0)), name: "Repeat(B,1,2)".into(), file: "B.SchDoc".into(), ..Default::default() };
        top.add(item(1, Kind::SheetSymbol(symbol)));
        let mut b = harness(false).sheets.swap_remove(0);
        (b.name, b.file) = ("B".into(), "B.SchDoc".into());
        for i in &mut b.items {
            if let Kind::SignalHarness { name, .. } = &mut i.kind {
                name.clear();
            }
        }
        let mut p = project(vec![top]);
        p.sheets.push(b);
        p
    };
    // The same sheet under two symbols, on nets whose names are not one name with a channel ending.
    let two_names = || {
        let mut top = Draw::new(1, "A");
        for (r, y, name) in [("R1", 100.0, "LEFT"), ("R2", 60.0, "RIGHT")] {
            let entry = sch::SheetEntry { name: "SIG".into(), side: sch::Side::Left, offset: mm(10.0), io: PortIo::Bidirectional, ..Default::default() };
            let symbol = sch::SheetSymbol { at: pt(mm(150.0), mm(y + 10.0)), size: pt(mm(30.0), mm(20.0)), name: format!("B{r}"), file: "B.SchDoc".into(), entries: vec![entry], ..Default::default() };
            top.add(item(top.next(), Kind::SheetSymbol(symbol))).r(r, 100.0, y).wire(&[(105.08, y), (150.0, y)]).label(120.0, y, name);
        }
        let mut b = harness(false).sheets.swap_remove(0);
        (b.name, b.file) = ("B".into(), "B.SchDoc".into());
        let mut port = Draw(Sheet::default());
        port.port(60.0, 95.0, "SIG").wire(&[(70.0, 95.0), (80.0, 95.0), (80.0, 105.0), (120.0, 105.0), (120.0, 95.0)]);
        for (n, mut i) in port.0.items.into_iter().enumerate() {
            i.id = Id(100 + n as u64);
            b.items.push(i);
        }
        let mut p = project(vec![top]);
        p.sheets.push(b);
        p
    };
    let powers = || two(&|d| { d.pair("R1", "R2", 100.0).power(120.0, 100.0, "VCC"); }, &|d| { d.pair("R3", "R4", 100.0).power(120.0, 100.0, "VCC"); });
    // SIG names one net by a port and another by a label.
    let same = || two(&|d| { d.pair("R1", "R2", 100.0).port(120.0, 100.0, "SIG"); d.pair("R3", "R4", 60.0).label(120.0, 60.0, "SIG"); }, &|d| { d.r("R9", 100.0, 100.0); });
    let apart = || two(&|d| { d.pair("R1", "R2", 100.0).port(120.0, 100.0, "SIG"); }, &|d| { d.pair("R3", "R4", 100.0).label(120.0, 100.0, "SIG"); });
    let ports = || two(&|d| { d.pair("R1", "R2", 100.0).port(120.0, 100.0, "SIG"); d.pair("R3", "R4", 60.0).port(120.0, 60.0, "SIG"); }, &|d| { d.r("R9", 100.0, 100.0); });
    let label_power = || two(&|d| { d.pair("R1", "R2", 100.0).label(120.0, 100.0, "VCC"); }, &|d| { d.pair("R3", "R4", 100.0).power(120.0, 100.0, "VCC"); });
    let port_power = || two(&|d| { d.pair("R1", "R2", 100.0).port(120.0, 100.0, "VCC"); }, &|d| { d.pair("R3", "R4", 100.0).power(120.0, 100.0, "VCC"); });
    let port_power_here = || two(&|d| { d.pair("R1", "R2", 100.0).port(120.0, 100.0, "VCC"); d.pair("R3", "R4", 60.0).power(120.0, 60.0, "VCC"); }, &|d| { d.r("R9", 100.0, 100.0); });
    // The parent's own net SIG beside a child's entry SIG.
    let entry = || {
        let mut top = Draw::new(1, "A");
        top.pair("R1", "R2", 100.0).wire(&[(120.0, 100.0), (150.0, 100.0)]).child("B", pt(mm(150.0), mm(110.0)));
        top.pair("R3", "R4", 60.0).label(120.0, 60.0, "SIG");
        let mut b = Draw::new(2, "B");
        b.pair("R5", "R6", 100.0).port(120.0, 100.0, "SIG");
        project(vec![top, b])
    };
    let hidden = |kind| two(&|d| { d.pair("R1", "R2", 100.0).power(120.0, 100.0, "VCC"); d.hidden("R3", 100.0, 60.0, "VCC", kind); }, &|d| { d.hidden("R4", 100.0, 60.0, "VCC", kind); });
    let elsewhere = |kind| {
        let mut p = hidden(kind);
        for i in p.sheets.iter_mut().flat_map(|s| &mut s.items) {
            if let Kind::Component(c) = &mut i.kind && c.symbol.pins[0].hidden {
                (c.symbol.pins[0].name, c.symbol.pins[0].hidden_net) = ("PWR".into(), Some("VCC".into()));
            }
        }
        p
    };
    let wired = || two(&|d| { d.pair("R1", "R2", 100.0).power(120.0, 100.0, "VCC"); d.hidden("R3", 100.0, 60.0, "VCC", sch::PinType::Passive).wire(&[(94.92, 60.0), (80.0, 60.0)]).power(80.0, 60.0, "VCC"); }, &|_| {});
    let hidden_label = || two(&|d| { d.pair("R1", "R2", 100.0).label(120.0, 100.0, "VCC"); d.hidden("R3", 100.0, 60.0, "VCC", sch::PinType::Power).hidden("R4", 100.0, 40.0, "VCC", sch::PinType::Power); }, &|_| {});
    vec![
        ("harness", harness(false), vec![]),
        ("harness-labelled", harness(true), vec![]),
        ("harness-signals", signals(), vec![]),
        ("harness-channels", channels(), vec![]),
        ("harness-two-names", two_names(), vec![]),
        // Power ports that stay on their sheets are written as net labels, which do too.
        ("strict", scoped(powers(), "Strict Hierarchical"), vec![]),
        ("not-strict", scoped(powers(), "Hierarchical"), vec![]),
        ("same-hier", scoped(same(), "Hierarchical"), vec!["more than one net", "SIG (on A)"]),
        ("same-flat", scoped(same(), "Flat"), vec!["more than one net", "SIG (on A)"]),
        ("same-global", scoped(same(), "Global"), vec!["more than one net", "SIG (on A)"]),
        ("apart-hier", scoped(apart(), "Hierarchical"), vec![]),
        ("apart-flat", scoped(apart(), "Flat"), vec![]),
        ("apart-global", scoped(apart(), "Global"), vec!["more than one net", "SIG (on A, B)"]),
        ("ports-hier", scoped(ports(), "Hierarchical"), vec!["more than one net", "SIG (on A)"]),
        ("label-power-hier", scoped(label_power(), "Hierarchical"), vec![]),
        ("label-power-global", scoped(label_power(), "Global"), vec![]),
        ("port-power-hier", scoped(port_power(), "Hierarchical"), vec![]),
        ("port-power-flat", scoped(port_power(), "Flat"), vec!["more than one net", "VCC (on A, B)"]),
        ("port-power-here", scoped(port_power_here(), "Hierarchical"), vec!["more than one net", "VCC (on A)"]),
        ("entry", entry(), vec![]),
        ("hidden-passive", hidden(sch::PinType::Passive), vec!["type Power", "R3.1 (VCC)", "R4.1 (VCC)"]),
        ("hidden-power", hidden(sch::PinType::Power), vec![]),
        ("hidden-elsewhere", elsewhere(sch::PinType::Power), vec!["not their own name", "R3.1 (VCC)", "R4.1 (VCC)"]),
        ("hidden-passive-elsewhere", elsewhere(sch::PinType::Passive), vec!["not their own name", "R3.1 (VCC)", "R4.1 (VCC)"]),
        ("hidden-wired", wired(), vec![]),
        ("hidden-label", scoped(hidden_label(), "Hierarchical"), vec!["more than one net", "VCC (on A)"]),
    ]
}

/// The warnings and KiCad's own netlist agree on which designs come out different.
#[test]
fn nets_kicad_joins_or_leaves_apart_are_warned_about() {
    let cli = kicad_cli();
    let mut wrong = String::new();
    for (tag, p, want) in renamed() {
        let dir = temp_dir(tag);
        let said = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap().warnings;
        let ok = if want.is_empty() { said.is_empty() } else { said.len() == 1 && want.iter().all(|w| said[0].contains(w)) };
        if !ok {
            wrong += &format!("{tag}: wanted {want:?}, warned {said:?}\n");
        }
        if let Some(cli) = &cli {
            let d = differences(cli, &p, tag);
            if d.is_some() == want.is_empty() {
                wrong += &format!("{tag}: KiCad differs: {d:?}\n");
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
    if cli.is_none() {
        coppercraft_skips::skip("nets_kicad_joins_or_leaves_apart_are_warned_about", "kicad-cli");
    }
}

/// The groups of two or more joined pins of a project.
fn groups(p: &Project) -> Groups {
    let pins = |n: &coppercraft_connect::Net| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect::<BTreeSet<_>>();
    coppercraft_connect::netlist(p).nets.iter().map(pins).filter(|g| g.len() > 1).collect()
}

/// The harness designs, and each again with unrelated nets using the generated labels and their
/// first two fallback names.
fn harness_designs() -> Vec<(String, Project)> {
    let mut out = vec![];
    for (tag, p, _) in renamed().into_iter().filter(|d| d.0.starts_with("harness")) {
        let names: Vec<String> = coppercraft_connect::netlist(&p).nets.into_iter().filter(|n| n.pins.len() > 1).map(|n| n.name).collect();
        let mut clash = p.clone();
        let mut d = Draw::new(1, "A");
        for (k, name) in names.iter().enumerate() {
            let y = -120.0 * k as f64;
            d.pair(&format!("X{k}"), &format!("Y{k}"), y).label(120.0, y, name);
            d.pair(&format!("M{k}"), &format!("N{k}"), y - 40.0).power(120.0, y - 40.0, &format!("{name}_harness"));
            d.pair(&format!("P{k}"), &format!("Q{k}"), y - 80.0).label(120.0, y - 80.0, &format!("{name}_harness_2"));
        }
        for (n, mut i) in d.0.items.into_iter().enumerate() {
            i.id = Id(1000 + n as u64);
            clash.sheets[0].items.push(i);
        }
        out.push((tag.to_string(), p));
        out.push((format!("{tag}-clash"), clash));
    }
    out
}

/// A harness written with filled-in global labels joins only its own pins, KiCad keeps that when
/// it loads and saves the sheets, and our import of the sheets reads the same nets.
#[test]
fn harness_labels_survive_kicad_and_come_back() {
    let cli = kicad_cli();
    let mut wrong = String::new();
    for (tag, p) in harness_designs() {
        let dir = temp_dir(&tag);
        let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        let ours = groups(&p);
        let comes_back = |when: &str| {
            let got = groups(&coppercraft_kicad::project::import_project(&files.project).unwrap().project);
            (got != ours).then(|| format!("{tag}{when}: imported as {got:?}, not {ours:?}\n"))
        };
        if let Some(line) = comes_back("") {
            wrong += &line;
        }
        if let Some(cli) = &cli {
            let read = |name: &str| -> Groups {
                let pins = |pins: &[(String, String)]| pins.iter().filter(|p| !p.0.starts_with('#')).map(|(r, p)| format!("{r}.{p}")).collect::<BTreeSet<_>>();
                netlist(cli, &files.root_sheet, &dir.join(name)).iter().map(|n| pins(&n.1)).filter(|g| g.len() > 1).collect()
            };
            let written = read("written.net");
            for sheet in &files.schematics {
                let out = run(cli, &["sch", "upgrade", "--force", sheet.to_str().unwrap()]);
                assert!(out.status.success(), "{tag}: {}", out_text(&out));
            }
            let saved = read("saved.net");
            if let Some(line) = comes_back(" after KiCad") {
                wrong += &line;
            }
            if written != ours || saved != ours {
                wrong += &format!("{tag}: ours {ours:?}\n written {written:?}\n saved {saved:?}\n");
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
    if cli.is_none() {
        coppercraft_skips::skip("harness_labels_survive_kicad_and_come_back", "kicad-cli");
    }
}

/// A harness fallback label takes no member of an expanded bus range: KiCad would join them.
#[test]
fn a_harness_label_avoids_an_expanded_bus_member() {
    let (_, base, _) = renamed().into_iter().find(|d| d.0 == "harness").unwrap();
    let names: Vec<String> = coppercraft_connect::netlist(&base).nets.into_iter().filter(|n| n.pins.len() > 1).map(|n| n.name).collect();
    let fallback = format!("{}_harness", names[0]);
    let at = fallback.find(|c: char| c.is_ascii_digit()).unwrap();
    let digit = fallback[at..].chars().next().unwrap();
    let bus = format!("{}[{digit}..{}]{}", &fallback[..at], digit.to_digit(10).unwrap() + 1, &fallback[at + digit.len_utf8()..]);
    assert!(coppercraft_connect::expand(&bus).contains(&fallback), "{bus} does not include {fallback}");
    let mut clash = base.clone();
    let mut d = Draw::new(1, "A");
    let y = -40.0;
    d.pair("X0", "Y0", y).label(120.0, y, &names[0]);
    let bus_y = y - 40.0;
    d.add(item(d.next(), Kind::Bus { points: vec![pt(mm(80.0), mm(bus_y)), pt(mm(140.0), mm(bus_y))], style: Default::default() }));
    d.label(80.0, bus_y, &bus);
    for (n, mut i) in d.0.items.into_iter().enumerate() {
        i.id = Id(1000 + n as u64);
        clash.sheets[0].items.push(i);
    }
    let dir = temp_dir("harness-bus-member");
    let files = coppercraft_kicad::write_project(&clash, &dir, "demo").unwrap();
    let members = coppercraft_connect::expand(&bus);
    let mut labels = vec![];
    for sheet in &files.schematics {
        let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(sheet).unwrap()).unwrap();
        labels.extend(root.find_all("global_label").filter_map(|n| n.arg(0).map(str::to_string)));
    }
    assert!(!labels.is_empty(), "{bus}: no harness global label was written");
    let clashes: Vec<&String> = labels.iter().filter(|l| members.contains(l)).collect();
    assert!(clashes.is_empty(), "harness labels {clashes:?} are members of bus {bus}");
}

/// A harness label takes no name another net has after KiCad escaping, including literal brace words and private-use characters.
#[test]
fn a_harness_label_avoids_a_name_after_kicad_escaping() {
    let mut d = Draw::new(1, "A");
    d.connector(150.0, 100.0, sch::Side::Right).connector(200.0, 100.0, sch::Side::Left);
    d.add(item(d.next(), Kind::SignalHarness { points: vec![pt(mm(160.0), mm(90.0)), pt(mm(200.0), mm(90.0))], name: "SPI".into(), width: None }));
    d.r("R1", 100.0, 95.0).wire(&[(105.08, 95.0), (150.0, 95.0)]);
    d.r("R3", 230.0, 95.0).wire(&[(210.0, 95.0), (224.92, 95.0)]);
    for i in &mut d.0.items {
        if let Kind::Component(c) = &mut i.kind && c.designator == "R1" {
            c.symbol.pins[1].number = "A/B".into();
        }
    }
    d.pair("R5", "R6", 40.0).label(120.0, 40.0, "NetR1_A{slash}B");
    d.pair("R7", "R8", 20.0).label(120.0, 20.0, "NetR1_A\u{e000}\u{e001}B");
    let p = project(vec![d]);
    let names: BTreeSet<String> = coppercraft_connect::netlist(&p).nets.into_iter().filter(|n| n.pins.len() > 1).map(|n| n.name).collect();
    assert!(names.contains("NetR1_A/B") && names.contains("NetR1_A{slash}B") && names.contains("NetR1_A\u{e000}\u{e001}B"), "{names:?}");
    let dir = temp_dir("harness-escaped");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let mut labels = vec![];
    for sheet in &files.schematics {
        let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(sheet).unwrap()).unwrap();
        for kind in ["label", "global_label"] {
            labels.extend(root.find_all(kind).filter_map(|n| n.arg(0).map(str::to_string)));
        }
    }
    assert!(labels.iter().any(|l| l == "NetR1_A{slash}B"), "harness label is not escaped once: {labels:?}");
    assert!(labels.iter().any(|l| l == "NetR1_A{brace}slash}B"), "a literal escape word is not kept apart: {labels:?}");
    assert!(labels.iter().any(|l| l == "NetR1_A\u{e000}\u{e001}B"), "private-use characters changed: {labels:?}");
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap();
    assert_eq!(groups(&back.project), groups(&p), "a harness label collides with another net after KiCad escaping");
}

/// A harness fallback label skips ordinary names and an expanded bus member after KiCad escaping.
#[test]
fn a_harness_label_suffix_avoids_a_name_after_kicad_escaping() {
    let mut d = Draw::new(1, "A");
    d.connector(150.0, 100.0, sch::Side::Right).connector(200.0, 100.0, sch::Side::Left);
    d.add(item(d.next(), Kind::SignalHarness { points: vec![pt(mm(160.0), mm(90.0)), pt(mm(200.0), mm(90.0))], name: "SPI".into(), width: None }));
    let harness = "NetR1_A{slash}\u{e000}B1";
    d.r("R1", 100.0, 95.0).wire(&[(105.08, 95.0), (150.0, 95.0)]).label(120.0, 95.0, harness);
    d.r("R3", 230.0, 95.0).wire(&[(210.0, 95.0), (224.92, 95.0)]);
    let bus = "NetR1_A{slash}\u{e000}B[0..2]";
    assert!(coppercraft_connect::expand(bus).iter().any(|m| m == harness), "{bus} does not include {harness}");
    let y = -40.0;
    d.add(item(d.next(), Kind::Bus { points: vec![pt(mm(80.0), mm(y)), pt(mm(140.0), mm(y))], style: Default::default() }));
    d.label(80.0, y, bus);
    d.pair("R5", "R6", y - 40.0).label(120.0, y - 40.0, &format!("{harness}_harness"));
    d.pair("R7", "R8", y - 80.0).label(120.0, y - 80.0, &format!("{harness}_harness_2"));
    let p = project(vec![d]);
    let names: BTreeSet<String> = coppercraft_connect::netlist(&p).nets.into_iter().filter(|n| n.pins.len() > 1).map(|n| n.name).collect();
    assert!(names.contains(harness) && names.contains(&format!("{harness}_harness")) && names.contains(&format!("{harness}_harness_2")), "{names:?}");
    let dir = temp_dir("harness-escaped-suffix");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let (mut labels, mut globals) = (vec![], vec![]);
    for sheet in &files.schematics {
        let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(sheet).unwrap()).unwrap();
        for kind in ["label", "global_label"] {
            labels.extend(root.find_all(kind).filter_map(|n| n.arg(0).map(str::to_string)));
        }
        globals.extend(root.find_all("global_label").filter_map(|n| n.arg(0).map(str::to_string)));
    }
    let want = "NetR1_A{brace}slash}\u{e000}B1_harness_3";
    let typed = [
        "NetR1_A{brace}slash}\u{e000}B1".to_string(),
        "NetR1_A{brace}slash}\u{e000}B[0..2]".to_string(),
        "NetR1_A{brace}slash}\u{e000}B1_harness".to_string(),
        "NetR1_A{brace}slash}\u{e000}B1_harness_2".to_string(),
    ];
    let (mut got, mut want_all) = (labels.clone(), typed.to_vec());
    got.sort();
    want_all.extend([want.to_string(), want.to_string()]);
    want_all.sort();
    assert_eq!(got, want_all, "written labels are not the typed names and two harness labels: {labels:?}");
    let generated: Vec<String> = globals.iter().filter(|l| !typed.contains(*l)).cloned().collect();
    assert_eq!(generated.len(), 2, "harness global labels are not two: {globals:?}");
    assert!(generated.iter().all(|l| l.as_str() == want), "harness labels {generated:?}");
    let members: BTreeSet<String> = coppercraft_connect::expand(bus).iter().map(|m| m.replace("{slash}", "{brace}slash}")).collect();
    let clashes: Vec<&String> = generated.iter().filter(|l| members.contains(*l)).collect();
    assert!(clashes.is_empty(), "harness labels {clashes:?} are members of bus {bus}");
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap();
    assert_eq!(groups(&back.project), groups(&p), "a harness label suffix collides with another net after KiCad escaping");
}

/// A harness label stays apart from a hierarchical name after KiCad escaping.
#[test]
fn a_harness_label_avoids_a_hierarchical_name_after_kicad_escaping() {
    let mut top = Draw::new(1, "A");
    top.connector(150.0, 100.0, sch::Side::Right).connector(200.0, 100.0, sch::Side::Left);
    top.add(item(top.next(), Kind::SignalHarness { points: vec![pt(mm(160.0), mm(90.0)), pt(mm(200.0), mm(90.0))], name: "SPI".into(), width: None }));
    top.r("R1", 100.0, 95.0).wire(&[(105.08, 95.0), (150.0, 95.0)]);
    top.r("R3", 230.0, 95.0).wire(&[(210.0, 95.0), (224.92, 95.0)]);
    for i in &mut top.0.items {
        if let Kind::Component(c) = &mut i.kind && c.designator == "R1" {
            c.symbol.pins[1].number = "A/B\u{e000}\u{e001}".into();
        }
    }
    let port = "NetR1_A{slash}B\u{e000}\u{e001}";
    top.r("R5", 100.0, 60.0).wire(&[(105.08, 60.0), (150.0, 60.0)]);
    let entry = sch::SheetEntry { name: port.into(), side: sch::Side::Left, offset: mm(10.0), io: PortIo::Bidirectional, ..Default::default() };
    let symbol = sch::SheetSymbol { at: pt(mm(150.0), mm(70.0)), size: pt(mm(30.0), mm(20.0)), name: "Child".into(), file: "Child.SchDoc".into(), entries: vec![entry], ..Default::default() };
    top.add(item(top.next(), Kind::SheetSymbol(symbol)));
    let mut child = Draw::new(2, "Child");
    child.r("R6", 100.0, 60.0).wire(&[(94.92, 60.0), (70.0, 60.0)]);
    let p = sch::Port { at: pt(mm(60.0), mm(60.0)), name: port.into(), io: PortIo::Bidirectional, width: mm(10.0), height: mm(2.0), vertical: false, ..Default::default() };
    child.add(item(child.next(), Kind::Port(p)));
    let p = project(vec![top, child]);
    let dir = temp_dir("harness-hier-escaped");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let mut labels = vec![];
    for sheet in &files.schematics {
        let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(sheet).unwrap()).unwrap();
        for kind in ["label", "global_label", "hierarchical_label"] {
            labels.extend(root.find_all(kind).filter_map(|n| n.arg(0).map(str::to_string)));
        }
        for s in root.find_all("sheet") {
            labels.extend(s.find_all("pin").filter_map(|n| n.arg(0).map(str::to_string)));
        }
    }
    assert!(labels.iter().any(|l| l == "NetR1_A{slash}B\u{e000}\u{e001}"), "harness label changed: {labels:?}");
    assert!(labels.iter().any(|l| l == "NetR1_A{brace}slash}B\u{e000}\u{e001}"), "hierarchical name changed: {labels:?}");
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap();
    assert_eq!(groups(&back.project), groups(&p), "a harness label collides with a hierarchical net after KiCad escaping");
}

#[test]
fn dotted_harness_signal_joins_in_compiler_and_survives_kicad_reimport() {
    for (top_sck, want_name, tag) in [(true, "SCK", "with-sck"), (false, "SPI0.SCK", "without-sck")] {
        let mut top = Draw::new(1, "Top");
        top.connector(150.0, 100.0, sch::Side::Right);
        top.r("R1", 100.0, 95.0).wire(&[(105.08, 95.0), (150.0, 95.0)]);
        if top_sck {
            top.label(120.0, 95.0, "SCK");
        }
        top.add(item(top.next(), Kind::SignalHarness { points: vec![pt(mm(160.0), mm(90.0)), pt(mm(180.0), mm(90.0))], name: String::new(), width: None }));
        let symbol = sch::SheetSymbol {
            at: pt(mm(180.0), mm(110.0)),
            size: pt(mm(30.0), mm(20.0)),
            name: "Child".into(),
            file: "Child.SchDoc".into(),
            entries: vec![sch::SheetEntry { name: "SPI0".into(), side: sch::Side::Left, offset: mm(20.0), io: PortIo::Bidirectional, ..Default::default() }],
            ..Default::default()
        };
        top.add(item(top.next(), Kind::SheetSymbol(symbol)));
        top.r("R3", 100.0, 60.0).wire(&[(90.0, 60.0), (94.92, 60.0)]).port(80.0, 60.0, "OTHER");
        let mut child = Draw::new(2, "Child");
        child.port(40.0, 110.0, "SPI0");
        child.add(item(child.next(), Kind::SignalHarness { points: vec![pt(mm(50.0), mm(110.0)), pt(mm(100.0), mm(110.0))], name: String::new(), width: None }));
        child.connector(100.0, 120.0, sch::Side::Left);
        child.r("R2", 140.0, 80.0).wire(&[(120.0, 80.0), (134.92, 80.0)]).label(125.0, 80.0, "SPI0.SCK");
        child.r("R4", 140.0, 60.0).wire(&[(120.0, 60.0), (134.92, 60.0)]).port(110.0, 60.0, "OTHER");
        let mut p = scoped(project(vec![top, child]), "Hierarchical");
        p.harness_types.push(sch::HarnessType { name: "SPI".into(), signals: vec!["SCK".into(), "MOSI".into()] });

        let n = coppercraft_connect::netlist(&p);
        assert!(n.net_of("R1", "2").is_some(), "{n:#?}");
        assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"), "{n:#?}");
        assert_eq!(n.net_of("R1", "2"), Some(want_name), "{n:#?}");
        assert!(n.net_of("R3", "1").is_some(), "{n:#?}");
        assert!(n.net_of("R4", "1").is_some(), "{n:#?}");
        assert_ne!(n.net_of("R3", "1"), n.net_of("R4", "1"), "{n:#?}");
        let label = p.sheets[1].items.iter().position(|i| matches!(&i.kind, Kind::NetLabel(l) if l.text == "SPI0.SCK")).unwrap();
        let connector = p.sheets[0].items.iter().position(|i| matches!(&i.kind, Kind::HarnessConnector(_))).unwrap();
        let h = coppercraft_connect::harness::analyse(&p, true);
        assert_eq!(h.group_of.get(&(1, label)), h.group_of.get(&(0, connector)), "{h:#?}");
        assert_eq!(h.signal_of.get(&(1, label)).map(String::as_str), Some("SCK"));

        let dir = temp_dir(&format!("dotted_harness_signal_{tag}"));
        let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        let back = coppercraft_kicad::project::import_project(&files.project).unwrap();
        let reimported = groups(&back.project);
        let back_nets = coppercraft_connect::netlist(&back.project);
        assert_ne!(back_nets.net_of("R3", "1"), back_nets.net_of("R4", "1"), "{back_nets:#?}");
        assert_eq!(reimported, groups(&p), "{tag}: dotted harness signal split on KiCad export: {:?}", files.warnings);
    }
}

/// Generated sheet fields take no name an existing net or project variable has.
#[test]
fn harness_fields_avoid_existing_channel_and_net_names() {
    for (tag, base, next) in [("harness-channels", "Channel", "Channel_2"), ("harness-two-names", "Net1", "Net2")] {
        let (_, mut p, _) = renamed().into_iter().find(|d| d.0 == tag).unwrap();
        p.params.push(Param { name: base.into(), value: "shadow".into() });
        let mut d = Draw::new(1, "A");
        d.pair("X1", "Y1", -60.0).label(120.0, -60.0, base);
        for (n, mut i) in d.0.items.into_iter().enumerate() {
            i.id = Id(2000 + n as u64);
            p.sheets[0].items.push(i);
        }
        let dir = temp_dir(&format!("harness-fields-{tag}"));
        let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        let mut fields = vec![];
        for sheet in &files.schematics {
            let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(sheet).unwrap()).unwrap();
            for s in root.find_all("sheet") {
                fields.extend(s.find_all("property").filter_map(|q| q.arg(0).map(str::to_string)));
            }
        }
        let back = coppercraft_kicad::project::import_project(&files.project).unwrap();
        assert!(fields.iter().any(|f| f.as_str() == next), "{tag}: no {next} field in {fields:?}");
        assert!(fields.iter().all(|f| f.as_str() != base), "{tag}: {base} shadows an existing name in {fields:?}");
        assert_eq!(groups(&back.project), groups(&p), "{tag}: generated fields changed the nets: {:?}", files.warnings);
    }
}

/// Designs whose labels must stay where they are, or stay global, for KiCad to have our nets.
fn kept_labels() -> Vec<(&'static str, Project)> {
    let two = |a: &dyn Fn(&mut Draw), b: &dyn Fn(&mut Draw)| {
        let (mut x, mut y) = (Draw::new(1, "A"), Draw::new(2, "B"));
        a(&mut x);
        b(&mut y);
        project(vec![x, y])
    };
    // R1 and R2 on wires that cross at (120, 100), with only the label there to join them.
    let crossing = |d: &mut Draw| {
        d.r("R1", 100.0, 100.0).wire(&[(105.08, 100.0), (140.0, 100.0)]).r("R2", 125.08, 80.0).wire(&[(120.0, 80.0), (120.0, 120.0)]).label(120.0, 100.0, "CR");
    };
    let elsewhere = |d: &mut Draw| { d.r("R3", 100.0, 100.0).label(105.08, 100.0, "CR"); };
    // A bus drawn first, over the label of the wire between R1 and R2.
    let under_bus = |d: &mut Draw| {
        d.add(item(1, Kind::Bus { points: vec![pt(mm(120.0), mm(80.0)), pt(mm(120.0), mm(120.0))], style: Default::default() }));
        d.r("R1", 100.0, 100.0).r("R2", 150.0, 100.0).wire(&[(105.08, 100.0), (144.92, 100.0)]).label(120.0, 100.0, "CR");
    };
    vec![
        ("crossing", two(&crossing, &elsewhere)),
        ("under-bus", two(&under_bus, &elsewhere)),
        // VCC has a power port of the name elsewhere on the sheet, and another name on its own net.
        ("beside-power", two(&|d| { d.pair("R1", "R2", 100.0).label(115.0, 100.0, "VCC").power(120.0, 100.0, "AAA"); d.pair("R3", "R4", 60.0).power(120.0, 60.0, "VCC"); }, &|d| { d.r("R9", 100.0, 100.0); })),
        ("beside-port", two(&|d| { d.pair("R1", "R2", 100.0).label(112.0, 100.0, "AB").port(120.0, 100.0, "ZZ"); d.pair("R3", "R4", 60.0).power(120.0, 60.0, "AB"); }, &|d| { d.r("R9", 100.0, 100.0); })),
    ]
}

#[test]
fn a_label_that_joins_or_names_a_net_still_does_in_kicad() {
    let cli = kicad_cli();
    let mut wrong = String::new();
    for (tag, p) in kept_labels() {
        let dir = temp_dir(tag);
        coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        let written = joined_on_sheet(&dir.join("A.kicad_sch"));
        let ours: Groups = coppercraft_connect::netlist(&p).nets.iter().map(|n| n.pins.iter().filter(|p| p.designator != "R3" || !matches!(tag, "crossing" | "under-bus")).map(|p| format!("{}.{}", p.designator, p.pin)).collect::<BTreeSet<_>>()).filter(|g| g.len() > 1).collect();
        if ours != written {
            wrong += &format!("{tag}\n  ours:    {ours:?}\n  written: {written:?}\n");
        }
        wrong += &cli.as_ref().and_then(|c| differences(c, &p, tag)).unwrap_or_default();
    }
    assert!(wrong.is_empty(), "{wrong}");
    if cli.is_none() {
        coppercraft_skips::skip("a_label_that_joins_or_names_a_net_still_does_in_kicad", "kicad-cli");
    }
}

/// Two top sheets, so KiCad's root is one we add, with a port and a label on one net of each and a
/// slash in the names.
fn two_tops() -> Project {
    let draw = |id: u64, name: &str, a: &str, b: &str| {
        let mut d = Draw::new(id, name);
        d.pair(a, b, 100.0).port(120.0, 100.0, &format!("PORT{id}")).label(115.0, 100.0, "A/B");
        d
    };
    project(vec![draw(1, "One", "R1", "R2"), draw(2, "My/Leaf", "R3", "R4")])
}

#[test]
fn a_net_kicad_names_by_its_own_rules_has_that_name_on_the_board() {
    // The pins of each net, and KiCad's name for it.
    let named = |p: &Project| {
        let names = coppercraft_kicad::kicad_net_names(p);
        coppercraft_connect::netlist(p).nets.into_iter().map(|n| (n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect::<Vec<_>>().join(" "), names.get(&n.name).cloned().unwrap_or(n.name))).collect::<BTreeSet<_>>()
    };
    let has = |p: &Project, pin: &str, want: &str| {
        let nets = named(p);
        assert!(nets.iter().any(|(pins, n)| pins.split(' ').any(|p| p == pin) && n == want), "{pin} is not {want}: {nets:?}");
    };
    has(&children(), "R1.2", "/A/SIG");
    has(&children(), "R5.2", "/A/LOC");
    has(&scoped(two_tops(), "Hierarchical"), "R3.2", "/My{slash}Leaf/A{slash}B");
    has(&scoped(two_tops(), "Global"), "R1.2", "A{slash}B");
}

#[test]
fn a_design_read_from_kicad_goes_out_with_the_names_it_came_with() {
    let cli = kicad_cli();
    let mut wrong = String::new();
    for (tag, p) in [("back-children", children()), ("back-twice", twice()), ("back-repeat", repeated()), ("back-nested", nested()), ("back-tops", scoped(two_tops(), "Hierarchical")), ("back-flat", flat())] {
        let dir = temp_dir(tag);
        let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        let back = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
        let names = coppercraft_kicad::kicad_net_names(&back);
        let twice: Vec<_> = names.iter().filter(|(ours, k)| **ours != k.replace("{slash}", "/")).collect();
        if !twice.is_empty() {
            wrong += &format!("{tag}: {twice:?}\n");
        }
        wrong += &cli.as_ref().and_then(|c| differences(c, &back, tag)).unwrap_or_default();
        wrong += &cli.as_ref().and_then(|c| differences(c, &p, tag)).unwrap_or_default();
    }
    assert!(wrong.is_empty(), "{wrong}");
    if cli.is_none() {
        coppercraft_skips::skip("a_design_read_from_kicad_goes_out_with_the_names_it_came_with", "kicad-cli");
    }
}

/// KiCad names the net of a pin on nothing, and its parity check wants that name on the pad.
#[test]
fn pads_on_no_net_get_the_names_kicad_gives_them() {
    use coppercraft_model::geom::BoardPlacement;
    use coppercraft_model::pcb;
    let mut a = Draw::new(1, "A");
    a.r("R1", 100.0, 100.0).r("R2", 100.0, 80.0).wire(&[(105.08, 100.0), (115.0, 100.0), (115.0, 80.0), (105.08, 80.0)]);
    a.r("R3", 100.0, 60.0);
    if let Kind::Component(c) = &mut a.0.items.last_mut().unwrap().kind {
        c.symbol.pins[1].name = "IO/3".into();
    }
    let mut p = project(vec![a]);
    let wired = coppercraft_connect::netlist(&p).nets.into_iter().find(|n| n.pins.len() == 2).unwrap().name;
    let mut board = pcb::Board { id: Id(50), name: "Main".into(), nets: vec![pcb::Net { name: wired }], ..Default::default() };
    for (i, designator) in ["R1", "R2", "R3"].into_iter().enumerate() {
        let pad = |name: &str, x: f64| {
            let net = (name == "2" && i < 2).then_some(pcb::NetId(0));
            let pad = pcb::Pad { name: name.into(), at: pt(mm(x), mm(0.0)), angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net };
            pcb::Item { id: Id(60 + u64::from(x > 0.0)), origin: None, net: None, kind: pcb::Kind::Pad(pad) }
        };
        let footprint = pcb::Footprint { name: "R".into(), description: String::new(), items: vec![pad("1", -1.0), pad("2", 1.0)], bodies: vec![] };
        let placement = BoardPlacement::from_xf(Placement { at: pt(mm(10.0), mm(10.0 * (i + 1) as f64)), rotation: 0.0, mirror: false });
        board.components.push(pcb::Component { id: Id(100 + i as u64), origin: None, part: Default::default(), designator: designator.into(), placement, footprint, params: vec![], unique_id: format!("uid-{designator}"), locked: false }.into());
    }
    p.boards = vec![board.into()];
    let dir = temp_dir("lone");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    // R1.1 and R2.1 are on nothing, and both of R3's; the wired pins are pin 2.
    for net in ["unconnected-(R1-Pad1)", "unconnected-(R3-Pad1)", "unconnected-(R3-IO{slash}3-Pad2)"] {
        assert!(text.contains(net), "no {net}");
    }
    let cli = kicad_cli();
    if let Some(cli) = &cli {
        let report = dir.join("drc.json");
        run(cli, &["pcb", "drc", "--schematic-parity", "--format", "json", "-o", report.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
        let report: Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
        let conflicts: Vec<_> = report["schematic_parity"].as_array().unwrap().iter().filter(|v| v["type"] == "net_conflict").collect();
        assert!(conflicts.is_empty(), "{conflicts:#?}");
    }
    if cli.is_none() {
        coppercraft_skips::skip("pads_on_no_net_get_the_names_kicad_gives_them", "kicad-cli");
    }
}

// ---- review of #55: the nets of the written board beside KiCad's netlist ----

/// `p` with a board that has a part for each designator, its pads on the nets of our netlist.
fn with_board(mut p: Project) -> Project {
    use coppercraft_model::pcb::{self, Board, Footprint, Layer, Net, NetId, Pad, PadShape};
    let nl = coppercraft_connect::netlist(&p);
    let mut parts: std::collections::BTreeMap<String, Vec<(String, usize)>> = Default::default();
    for (k, n) in nl.nets.iter().enumerate() {
        n.pins.iter().for_each(|x| parts.entry(x.designator.clone()).or_default().push((x.pin.clone(), k)));
    }
    let pad = |name: &str, x: usize, net: usize| pcb::Item { id: Id(0), origin: None, net: (net != usize::MAX).then_some(NetId(net as u32)), kind: pcb::Kind::Pad(Pad { name: name.into(), at: pt(mm(2.0 * x as f64), 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }) };
    // Every part has both pads, as one symbol of a repeated sheet names one footprint for all of them.
    for pins in parts.values_mut() {
        for n in ["1", "2"] {
            if !pins.iter().any(|p| p.0 == n) {
                pins.push((n.to_string(), usize::MAX));
            }
        }
        pins.sort();
    }
    let comps = parts.iter().enumerate().map(|(i, (d, pins))| pcb::Component {
        part: Default::default(), id: Id(1000 + i as u64), origin: None, designator: d.clone(),
        placement: coppercraft_model::geom::BoardPlacement::from_xf(Placement { at: pt(0, mm(5.0 * i as f64)), rotation: 0.0, mirror: false }),
        footprint: Footprint { name: "R_0805".into(), description: String::new(), items: pins.iter().enumerate().map(|(x, (n, k))| pad(n, x, *k)).collect(), bodies: vec![] },
        params: vec![], unique_id: format!("uid-{d}"), locked: false,
    }.into()).collect();
    p.boards = vec![Board { id: Id(900), nets: nl.nets.iter().map(|n| Net { name: n.name.clone() }).collect(), components: comps, ..Default::default() }.into()];
    p
}

/// Pins whose net on the board is not the one KiCad's netlist has, nets of ours that share a name
/// on the board, and what KiCad's own parity check says.
fn board_against_kicad(cli: &Path, p: &Project, tag: &str) -> String {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let theirs = netlist(cli, &files.root_sheet, &dir.join("demo.net"));
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    let root = coppercraft_kicad::sexpr::parse(&text).unwrap();
    let mut out = String::new();
    let kicad_names = coppercraft_kicad::kicad_net_names(p);
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    p.boards[0].nets.iter().for_each(|n| *seen.entry(kicad_names.get(&n.name).cloned().unwrap_or_else(|| n.name.clone())).or_default() += 1);
    for (n, k) in seen.iter().filter(|x| *x.1 > 1) {
        out += &format!("  MERGED {k} board nets are called {n}\n");
    }
    let mut pads = std::collections::BTreeMap::new();
    for f in root.find_all("footprint") {
        let d = f.find_all("property").find(|x| x.arg(0) == Some("Reference")).and_then(|x| x.arg(1)).unwrap_or("").to_string();
        for pad in f.find_all("pad") {
            pads.insert((d.clone(), pad.arg(0).unwrap_or("").to_string()), pad.find("net").and_then(|n| n.arg(1).or_else(|| n.arg(0))).unwrap_or("").to_string());
        }
    }
    for (name, pins) in &theirs {
        for pin in pins.iter().filter(|x| !x.0.starts_with('#')) {
            match pads.get(pin) {
                Some(b) if b != name => out += &format!("  {}.{} is {b} on the board and {name} in KiCad\n", pin.0, pin.1),
                _ => {}
            }
        }
    }
    let report = dir.join("drc.json");
    run(cli, &["pcb", "drc", "--format", "json", "--schematic-parity", "--severity-all", "-o", report.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
    let json: Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    for v in json["schematic_parity"].as_array().unwrap().iter().filter(|v| v["description"].as_str().is_some_and(|d| d.contains("doesn't match"))) {
        out += &format!("  parity: {}\n", v["description"].as_str().unwrap_or(""));
    }
    // What the export warns of is known to differ.
    if !files.warnings.is_empty() {
        out.clear();
    }
    if out.is_empty() { out } else { format!("{tag}\n{out}") }
}

/// Two parts joined by a wire with no label, their pins called `a` and `b`.
fn pin_names(a: &str, b: &str) -> Project {
    let mut d = Draw::new(1, "A");
    d.pair("R1", "R2", 100.0);
    d.r("R3", 100.0, 40.0);
    for i in &mut d.0.items {
        if let Kind::Component(c) = &mut i.kind {
            c.symbol.pins[0].name = a.into();
            c.symbol.pins[1].name = b.into();
        }
    }
    project(vec![d])
}

/// One child used twice, its port `port` under the labels `above` on the sheet that holds the two
/// uses, in Global scope; `deep` puts that sheet below the top one.
fn under_labels(port: &str, above: [&str; 2], deep: bool) -> Project {
    let mut child = Draw::new(3, "Ch");
    child.r("R10", 100.0, 100.0).wire(&[(70.0, 100.0), (94.92, 100.0)]).port(60.0, 100.0, port);
    let mut holds = Draw::new(if deep { 2 } else { 1 }, if deep { "Mid" } else { "Top" });
    for (k, label) in above.iter().enumerate() {
        let y = 100.0 - 60.0 * k as f64;
        holds.r(&format!("R{}", k + 1), 100.0, y).wire(&[(105.08, y), (150.0, y)]).label(120.0, y, label);
        symbol(&mut holds, &format!("Ch{k}"), "Ch", y, &[port]);
    }
    let mut sheets = vec![holds, child];
    if deep {
        let mut top = Draw::new(1, "Top");
        symbol(&mut top, "Mid", "Mid", 100.0, &[]);
        sheets.insert(0, top);
    }
    scoped(project(sheets), "Global")
}

/// The names KiCad gives a net that a sheet calls one thing and its parent another, and a net with
/// no name where a power port has KiCad's name for it, as experiments with kicad-cli found them.
#[test]
fn nets_named_twice_have_kicads_name() {
    let cli = kicad_cli();
    let mut power = Draw::new(1, "A");
    power.pair("R1", "R2", 100.0).pair("R3", "R4", 60.0).power(120.0, 60.0, "Net-(R1-Pad2)");
    let mut designs = vec![("power".to_string(), project(vec![power]), "Net-(R1-Pad2)_1", "R1")];
    for (port, above, deep, want) in [("SIG", ["ZIG1", "ZIG2"], false, "SIG"), ("ZZZ", ["ZIG", "ZIG"], false, "ZZZ"), ("ZZZ", ["ZIG", "ZIG"], true, "ZIG"), ("SIG", ["AIG1", "AIG2"], true, "AIG1"), ("AAA", ["ZIG1", "ZIG2"], true, "AAA")] {
        designs.push((format!("under-{port}-{}-{deep}", above[0]), under_labels(port, above, deep), want, "R1"));
    }
    for (tag, p, want, part) in [("repeated", scoped(repeated(), "Global"), "SIG", "R1"), ("nested", scoped(nested(), "Global"), "SIG", "R6.1")] {
        designs.push((tag.to_string(), p, want, part));
    }
    let mut wrong = String::new();
    for (tag, p, want, part) in &designs {
        let nl = coppercraft_connect::netlist(p);
        let net = nl.net_of(part, "2").unwrap();
        let name = coppercraft_kicad::kicad_net_names(p).get(net).cloned().unwrap_or_else(|| net.to_string());
        if name != *want {
            wrong += &format!("{tag}: {net} is {name}, not {want}\n");
        }
        let dir = temp_dir(tag);
        let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
        if !files.warnings.is_empty() {
            wrong += &format!("{tag}: {:?}\n", files.warnings);
        }
        wrong += &cli.as_deref().and_then(|c| differences(c, p, tag)).unwrap_or_default();
    }
    assert!(wrong.is_empty(), "{wrong}");
    if cli.is_none() {
        coppercraft_skips::skip("nets_named_twice_have_kicads_name", "kicad-cli");
    }
}

fn odd_designs() -> Vec<(String, Project)> {
    let mut out: Vec<(String, Project)> = vec![];
    for (k, n) in ["A/B", "~{RST}", "D+", "Q'", "\"q\"", "a b", "{x}", "<5V>", "µA", "", "~", "A\\B", "a:b", "R\\S\\T\\", "${X}", "*", "a|b", "(x)", "1/2"].into_iter().enumerate() {
        out.push((format!("pin-{k}[{n}]"), pin_names("X", n)));
        let mut d = Draw::new(1, "A");
        d.pair("R1", "R2", 100.0).label(120.0, 100.0, n).pair("R3", "R4", 60.0);
        if !n.is_empty() {
            out.push((format!("label-{k}[{n}]"), project(vec![d])));
        }
    }
    out.push(("same-pin-names".into(), pin_names("OUT", "OUT")));
    let one = |f: &dyn Fn(&mut Draw)| { let mut d = Draw::new(1, "A"); f(&mut d); project(vec![d]) };
    out.push(("label-like-auto".into(), one(&|d| { d.pair("R1", "R2", 100.0).pair("R3", "R4", 60.0).label(120.0, 60.0, "Net-(R1-Pad2)"); })));
    out.push(("label-like-ours".into(), one(&|d| { d.pair("R1", "R2", 100.0).pair("R3", "R4", 60.0).label(120.0, 60.0, "NetR1_2"); })));
    out.push(("label-like-path".into(), one(&|d| { d.pair("R1", "R2", 100.0).label(120.0, 100.0, "/SDA").pair("R3", "R4", 60.0).label(120.0, 60.0, "SDA"); })));
    out.push(("power-like-auto".into(), one(&|d| { d.pair("R1", "R2", 100.0).pair("R3", "R4", 60.0).power(120.0, 60.0, "Net-(R1-Pad2)"); })));
    out.push(("two-names".into(), one(&|d| { d.pair("R1", "R2", 100.0).label(112.0, 100.0, "B").label(118.0, 100.0, "A").pair("R3", "R4", 60.0).label(120.0, 60.0, "C"); })));
    out.push(("power-and-label".into(), one(&|d| { d.pair("R1", "R2", 100.0).label(112.0, 100.0, "AAA").power(120.0, 100.0, "VCC").pair("R3", "R4", 60.0).power(120.0, 60.0, "GND"); })));
    out.push(("two-powers".into(), one(&|d| { d.pair("R1", "R2", 100.0).power(112.0, 100.0, "VDD").power(120.0, 100.0, "VCC"); })));
    out.push(("case".into(), one(&|d| { d.pair("R1", "R2", 100.0).label(120.0, 100.0, "clk").pair("R3", "R4", 60.0).label(120.0, 60.0, "CLK"); })));
    out.push(("natural-order".into(), one(&|d| { d.pair("R10", "R2", 100.0).pair("R9", "R11", 60.0); })));
    for (t, p) in [("flat", flat()), ("spelled", spelled()), ("children", children()), ("twice", twice()), ("repeated", repeated()), ("nested", nested()), ("two-tops", two_tops())] {
        for s in ["", "Global", "Flat", "Hierarchical", "Strict Hierarchical"] {
            out.push((format!("{t}-{s}"), if s.is_empty() { p.clone() } else { scoped(p.clone(), s) }));
        }
    }
    for (port, above) in [("SIG", ["AIG1", "AIG2"]), ("SIG", ["ZIG1", "ZIG2"]), ("ZZZ", ["ZIG", "ZIG"]), ("AAA", ["ZIG1", "ZIG2"])] {
        for deep in [false, true] {
            out.push((format!("under-{port}-{}-{deep}", above[0]), under_labels(port, above, deep)));
        }
    }
    out.extend(kept_labels().into_iter().map(|(t, p)| (t.to_string(), p)));
    out.extend(renamed().into_iter().map(|(t, p, _)| (format!("renamed-{t}"), p)));
    out
}

#[test]
fn review_the_boards_nets_are_kicads() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("review_the_boards_nets_are_kicads", "kicad-cli") };
    // REVIEW_ONLY=a,b keeps the designs whose names start so: all of them take half an hour.
    let only = std::env::var("REVIEW_ONLY").unwrap_or_default();
    let all: Vec<_> = odd_designs().into_iter().filter(|(t, _)| only.split(',').any(|o| t.starts_with(o))).collect();
    let wrong: Vec<String> = all.iter().map(|(t, p)| board_against_kicad(&cli, &with_board(p.clone()), &t.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "_"))).filter(|w| !w.is_empty()).collect();
    assert!(wrong.is_empty(), "{} of {} designs\n{}", wrong.len(), all.len(), wrong.concat());
}

/// The KiCad 10 net name on each of the `ys` probe segments, one per intended board net, in order.
/// A missing probe, a probe with no net and a probe written twice are errors, not skipped.
fn board_probe_nets(p: &Project, tag: &str, ys: &[i64]) -> Result<Vec<String>, String> {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(&files.boards[0]).unwrap()).unwrap();
    let at = |seg: &coppercraft_kicad::sexpr::Node, which: &str| -> Option<(i64, i64)> {
        let point = seg.find(which)?;
        Some((coppercraft_kicad::sexpr::nanometres(point.arg(0)?)?, coppercraft_kicad::sexpr::nanometres(point.arg(1)?)?))
    };
    let mut found: Vec<Option<String>> = vec![None; ys.len()];
    for seg in root.find_all("segment") {
        let (Some((sx, sy)), Some((ex, ey))) = (at(seg, "start"), at(seg, "end")) else { continue };
        if sx != 0 || ex != mm(5.0) || sy != ey { continue; }
        let Some(k) = ys.iter().position(|&y| -y == sy) else { continue };
        if found[k].is_some() {
            return Err(format!("the probe for board net {k} is written more than once"));
        }
        let name = seg.find("net").and_then(|n| n.arg(0)).filter(|name| !name.is_empty());
        found[k] = Some(name.ok_or_else(|| format!("the probe for board net {k} has no net"))?.to_string());
    }
    found.into_iter().enumerate().map(|(k, name)| name.ok_or_else(|| format!("the probe for board net {k} is missing"))).collect()
}

/// Two nets of the board stay two nets, whatever the schematic calls them.
#[test]
fn review_two_board_nets_never_get_one_name() {
    use coppercraft_model::pcb::Net;
    let mut wrong = String::new();
    let mut check = |tag: &str, p: Project, more: &[&str]| {
        use coppercraft_model::pcb::{Item, Kind as PcbKind, Layer, NetId};
        let mut p = with_board(p);
        p.boards[0].nets.extend(more.iter().map(|n| Net { name: n.to_string() }));
        let ys: Vec<i64> = (0..p.boards[0].nets.len()).map(|k| mm(40.0 + 2.0 * k as f64)).collect();
        for (k, &y) in ys.iter().enumerate() {
            let id = p.new_id();
            let kind = PcbKind::Track { layer: Layer::Copper(0), a: pt(0, y), b: pt(mm(5.0), y), width: mm(0.2) };
            p.boards[0].items.push(Item { id, origin: None, net: Some(NetId(k as u32)), kind }.into());
        }
        let ours: Vec<String> = p.boards[0].nets.iter().map(|n| n.name.clone()).collect();
        let expected = coppercraft_kicad::kicad_net_names(&p);
        match board_probe_nets(&p, tag, &ys) {
            Ok(names) => {
                let mut called: std::collections::BTreeMap<&str, usize> = Default::default();
                for (k, name) in names.iter().enumerate() {
                    let want = expected.get(&ours[k]).map(String::as_str).unwrap_or(&ours[k]);
                    if name != want {
                        wrong += &format!("{tag}: board net {k} ({}) is {name} on the board, not {want}\n", ours[k]);
                    }
                    if let Some(j) = called.insert(name, k) {
                        wrong += &format!("{tag}: board nets {j} ({}) and {k} ({}) are both called {name}\n", ours[j], ours[k]);
                    }
                }
            }
            Err(e) => wrong += &format!("{tag}: {e}\n"),
        }
    };
    let pair = |label: Option<&str>| { let mut d = Draw::new(1, "A"); d.pair("R1", "R2", 100.0); if let Some(l) = label { d.label(120.0, 100.0, l); } project(vec![d]) };
    check("case-label", pair(Some("CLK")), &["clk"]);
    check("case-two", pair(Some("CLK")), &["clk", "Clk"]);
    check("case-auto", pair(None), &["NETR1_2"]);
    check("stale-auto", pair(None), &["Net-(R1-Pad2)"]);
    check("stale-path", pair(Some("SDA")), &["/SDA"]);
    let two = || { let mut d = Draw::new(1, "A"); d.pair("R1", "R2", 100.0).label(112.0, 100.0, "B").label(118.0, 100.0, "A"); project(vec![d]) };
    check("joined-in-sheet", two(), &["A", "B"].into_iter().filter(|n| coppercraft_connect::netlist(&two()).get(n).is_none()).collect::<Vec<_>>());
    assert!(wrong.is_empty(), "{wrong}");
}

/// Parts not numbered yet: each board net keeps a name of its own.
#[test]
fn review_unnumbered_parts_nets_stay_apart() {
    let mut wrong = String::new();
    let mut d = Draw::new(1, "A");
    d.pair("R?", "C1", 100.0).pair("R?", "C2", 60.0).pair("R?", "R?", 20.0).label(120.0, 100.0, "X");
    let one = project(vec![d]);
    let mut d = Draw::new(1, "A");
    d.pair("R?", "R?", 100.0).pair("R?", "R?", 60.0).ground(120.0, 100.0);
    let two = project(vec![d]);
    let mut d = Draw::new(1, "A");
    d.pair("R?", "C1", 100.0).ground(120.0, 100.0).r("R?", 100.0, 60.0).label(105.08, 60.0, "SIG");
    let three = project(vec![d]);
    for (tag, p) in [("un-one", one), ("un-two", two), ("un-three", three)] {
        let nl = coppercraft_connect::netlist(&p);
        let ours: Vec<_> = nl.nets.iter().map(|n| (n.name.clone(), n.pins.len())).collect();
        let k = coppercraft_kicad::kicad_net_names(&p);
        let names: Vec<String> = ours.iter().map(|(n, _)| k.get(n).cloned().unwrap_or(n.clone())).collect();
        eprintln!("{tag}: {ours:?} -> {names:?}");
        if names.iter().collect::<BTreeSet<_>>().len() != names.len() || ours.iter().zip(&names).any(|((o, _), n)| o == "GND" && n != "GND") {
            wrong += &format!("{tag}: {ours:?} -> {names:?}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

fn hidden_digit_project(imported: u32) -> Project {
    let mut d = Draw::new(1, "A");
    d.hidden("R1", 100.0, 100.0, "5", sch::PinType::Power)
        .hidden("R2", 100.0, 80.0, "5", sch::PinType::Power)
        .hidden("R3", 100.0, 60.0, "GND", sch::PinType::Power)
        .hidden("R4", 100.0, 40.0, "GND", sch::PinType::Power);
    let mut p = project(vec![d]);
    p.sheets[0].imported = imported;
    p
}

#[test]
fn digit_named_hidden_pins_do_not_join_in_a_new_kicad_project() {
    let dir = temp_dir("hidden-digits-kicad");
    let files = coppercraft_kicad::write_project(&hidden_digit_project(0), &dir, "demo").unwrap();
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
    let net = coppercraft_connect::netlist(&back);
    assert_ne!(net.net_of("R1", "1"), net.net_of("R2", "1"));
    assert_eq!(net.net_of("R3", "1"), Some("GND"));
    assert_eq!(net.net_of("R3", "1"), net.net_of("R4", "1"));
}

#[test]
fn an_imported_sheets_digit_named_hidden_pin_exports_as_before() {
    let dir = temp_dir("imported-digits-kicad");
    let files = coppercraft_kicad::write_project(&hidden_digit_project(1), &dir, "demo").unwrap();
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
    let net = coppercraft_connect::netlist(&back);
    assert_eq!(net.net_of("R1", "1"), Some("5"));
    assert_eq!(net.net_of("R1", "1"), net.net_of("R2", "1"));
}
