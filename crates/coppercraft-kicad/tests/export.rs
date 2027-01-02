//! Builds a small project in code, writes it and has kicad-cli load every file.

mod common;
use coppercraft_model::geom::{Arc, Placement, Point, Polygon, mm, pt};
use coppercraft_model::pcb::{self, Board, Edge, Footprint, Hole, Layer, LayerStack, Net, NetClass, NetId, Pad, PadShape, StackKind, StackLayer};
use coppercraft_model::sch::{self, Kind, PowerPort, PowerStyle, Sheet};
use coppercraft_model::{Id, Project, Variant};
use common::*;
use std::path::Path;

fn pwr(id: u64, at: Point) -> sch::Item {
    item(id, Kind::PowerPort(PowerPort { at, net: "GND".into(), style: PowerStyle::PowerGround, angle: 270.0, show_net: true, label: Default::default(), ..Default::default() }))
}

fn sheet(id: u64, name: &str, ref_: &str, with_port: bool) -> Sheet {
    let at = pt(mm(100.0), mm(100.0));
    let p1 = pt(mm(94.92), mm(100.0));
    let p2 = pt(mm(105.08), mm(100.0));
    let gnd = pt(mm(115.08), mm(100.0));
    let mut items = vec![
        item(1, Kind::Component(resistor(ref_, "10k", at, &format!("uid-{ref_}")))),
        wire(2, p2, gnd),
        pwr(3, gnd),
        item(4, Kind::Junction { at: gnd }),
        item(5, Kind::Text(sch::Text { at: pt(mm(60.0), mm(150.0)), text: "note \"quoted\"".into(), size: mm(1.27), angle: 0.0, justify: sch::Justify::BottomLeft, font: Default::default() })),
        item(6, Kind::Shape(sch::Shape::Line { a: pt(mm(10.0), mm(10.0)), b: pt(mm(20.0), mm(20.0)), width: mm(0.2) })),
        item(7, Kind::NoErc { at: pt(mm(150.0), mm(150.0)), violation: None }),
    ];
    if with_port {
        items.push(wire(8, pt(mm(80.0), mm(100.0)), p1));
        items.push(item(9, Kind::Port(sch::Port { at: pt(mm(80.0), mm(100.0)), name: "SIG".into(), io: sch::PortIo::Bidirectional, width: mm(10.0), height: mm(2.0), vertical: false, ..Default::default() })));
    } else {
        items.push(wire(8, pt(mm(80.0), mm(100.0)), p1));
        items.push(label(9, pt(mm(80.0), mm(100.0)), "LOCAL"));
    }
    Sheet { id: Id(id), name: name.into(), file: format!("{name}.SchDoc"), size: pt(mm(297.0), mm(210.0)), items: items.into_iter().map(Into::into).collect::<Vec<_>>(), params: vec![], template: String::new(), ..Default::default() }
}

fn footprint() -> Footprint {
    let pad = |name: &str, x: f64, net: u32| pcb::Item {
        id: Id(0),
        origin: None,
        net: None,
        kind: pcb::Kind::Pad(Pad {
            name: name.into(),
            at: pt(mm(x), 0),
            angle: 0.0,
            layer: Layer::Copper(0),
            shape: PadShape::RoundRect(25),
            size: pt(mm(1.2), mm(1.4)),
            bottom: None, mid: None, expansion: Default::default(),
            hole: None,
            net: Some(NetId(net)),
        }),
    };
    let th = pcb::Item {
        id: Id(0),
        origin: None,
        net: None,
        kind: pcb::Kind::Pad(Pad {
            name: "3".into(),
            at: pt(0, mm(3.0)),
            angle: 90.0,
            layer: Layer::MultiLayer,
            shape: PadShape::Round,
            size: pt(mm(1.8), mm(1.8)),
            bottom: None, mid: None, expansion: Default::default(),
            hole: Some(Hole { diameter: mm(0.9), slot: Some(mm(1.6)), plated: true }),
            net: None,
        }),
    };
    let silk = pcb::Item {
        id: Id(0),
        origin: None,
        net: None,
        kind: pcb::Kind::Track { layer: Layer::TopOverlay, a: pt(mm(-1.0), mm(-1.0)), b: pt(mm(1.0), mm(-1.0)), width: mm(0.12) },
    };
    Footprint { name: "R_0805".into(), description: "test".into(), items: vec![pad("1", -1.0, 1), pad("2", 1.0, 0), th, silk], bodies: vec![] }
}

fn board() -> Board {
    let layer = |l, n: &str, k| StackLayer { layer: Some(l), name: n.into(), kind: k, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let comp = |id, d: &str, at: Point, rot, bottom| pcb::Component { part: Default::default(),
        id: Id(id),
        origin: None,
        designator: d.into(),
        placement: coppercraft_model::geom::BoardPlacement::from_xf(Placement { at, rotation: rot, mirror: bottom }),
        footprint: footprint(),
        params: vec![coppercraft_model::Param { name: "Value".into(), value: "10k".into() }],
        unique_id: format!("uid-{d}"),
        locked: false,
    };
    let it = |net: Option<u32>, kind| pcb::Item { id: Id(100), origin: None, net: net.map(NetId), kind };
    let outline = vec![
        Edge::Line { a: pt(0, 0), b: pt(mm(60.0), 0) },
        Edge::Line { a: pt(mm(60.0), 0), b: pt(mm(60.0), mm(30.0)) },
        Edge::Line { a: pt(mm(60.0), mm(30.0)), b: pt(mm(10.0), mm(30.0)) },
        Edge::Arc { arc: Arc::from_angles(pt(mm(10.0), mm(20.0)), mm(10.0), 90.0, 180.0) },
        Edge::Line { a: pt(0, mm(20.0)), b: pt(0, 0) },
    ];
    Board {
        mechanical_names: Default::default(),
        schematic_constraints: Default::default(),
        copied: Default::default(),
        component_classes: vec![],
        pair_classes: vec![],
        pad_classes: vec![],
        polygon_classes: vec![],
        imported: 0,
        not_held: vec![],
        id: Id(50),
        name: "Main".into(),
        file: "Main.PcbDoc".into(),
        stackup: None,
        stack: LayerStack {
            layers: vec![
                layer(Layer::Copper(0), "Top", StackKind::Signal),
                layer(Layer::Plane(1), "GND", StackKind::Plane),
                layer(Layer::Copper(1), "Bottom", StackKind::Signal),
            ],
        },
        outline,
        cutouts: vec![],
        unions: vec![],
        tunings: vec![],
        silk_over_mask: false,
        stripped: vec![],
        keepout_kinds: vec![],
        own_settings: vec![],
        locked: vec![],
        fab: None,
        arrays: vec![],
        shelved: vec![],
        tables: vec![],
        impedance: vec![],
        layer_pairs: vec![],
        pairs: vec![],
        options: None,
        nets: vec![Net { name: "GND".into() }, Net { name: "SIG".into() }],
        classes: vec![NetClass { name: "Power".into(), nets: vec!["GND".into()] }],
        rules: vec![
            rule(pcb::RuleKind::Clearance, "Clearance", &[("GAP", "0.15mm")]),
            rule(pcb::RuleKind::Width, "Width", &[("MINLIMIT", "0.15mm"), ("PREFEREDWIDTH", "0.25mm"), ("MAXLIMIT", "2mm")]),
        ],
        components: vec![comp(1, "R1", pt(mm(20.0), mm(10.0)), 0.0, false), comp(2, "R2", pt(mm(40.0), mm(10.0)), 90.0, true)].into_iter().map(Into::into).collect::<Vec<_>>(),
        items: vec![
            it(Some(0), pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(21.0), mm(10.0)), b: pt(mm(30.0), mm(10.0)), width: mm(0.25) }),
            it(Some(0), pcb::Kind::Arc { layer: Layer::Copper(0), arc: Arc::from_angles(pt(mm(30.0), mm(15.0)), mm(5.0), 270.0, 360.0), width: mm(0.25) }),
            it(Some(0), pcb::Kind::Via(pcb::Via { at: pt(mm(35.0), mm(15.0)), diameter: mm(0.8), hole: mm(0.4), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() })),
            it(None, pcb::Kind::Text(pcb::Text { layer: Layer::TopOverlay, at: pt(mm(5.0), mm(25.0)), text: "HELLO".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })),
            it(
                None,
                pcb::Kind::Pour(pcb::Pour {
                    name: "gnd".into(),
                    layer: Layer::Copper(1),
                    outline: vec![pt(mm(2.0), mm(2.0)), pt(mm(58.0), mm(2.0)), pt(mm(58.0), mm(18.0)), pt(mm(2.0), mm(18.0))],
                    net: Some(NetId(0)),
                    order: 1,
                    remove_islands: true,
                    settings: Default::default(),
                    fill: vec![Polygon::new(vec![pt(mm(2.0), mm(2.0)), pt(mm(58.0), mm(2.0)), pt(mm(58.0), mm(18.0)), pt(mm(2.0), mm(18.0))])].into(),
                    poured: 0,
                }),
            ),
        ].into_iter().map(Into::into).collect::<Vec<_>>(),
    }
}

fn project() -> Project {
    let mut p = Project::new("demo");
    p.sheets = vec![sheet(1, "Power", "R1", true).into(), sheet(2, "Logic", "R2", false).into()];
    p.boards = vec![board().into()];
    p
}

#[test]
fn a_text_width_is_written_to_kicad_and_read_back() {
    let mut p = project();
    let item = p.boards[0].items.iter_mut().find_map(|i| if let pcb::Kind::Text(t) = &mut i.kind { Some(t) } else { None }).unwrap();
    item.width = Some(mm(2.0));
    let dir = temp_dir("text-width");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    assert!(board.contains("(gr_text \"HELLO\"") && board.contains("(size 1 2)"), "{board}");
    let back = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
    let width = back.boards[0].items.iter().find_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some(t.width) } else { None }).unwrap();
    assert_eq!(width, Some(mm(2.0)));
}

#[test]
fn internal_parameters_stay_out_of_the_schematic() {
    let mut r = resistor("R1", "1k", pt(mm(100.0), mm(100.0)), "uid-R1");
    r.params.push(coppercraft_model::Param { name: "_FootprintName".into(), value: "R_0402".into() });
    let mut p = Project::new("demo");
    p.sheets = vec![Sheet { id: Id(1), name: "Main".into(), file: "Main.SchDoc".into(), size: pt(mm(297.0), mm(210.0)), items: vec![item(1, sch::Kind::Component(r)).into()], ..Default::default() }.into()];
    let dir = temp_dir("internal");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let text: String = files.schematics.iter().chain([&files.symbol_lib]).map(|f| std::fs::read_to_string(f).unwrap()).collect();
    assert!(text.contains("\"Tolerance\""), "ordinary parameters are written");
    assert!(!text.contains("_FootprintName"), "internal ones are not");
}

#[test]
fn hidden_directive_parameters_stay_out_of_the_schematic() {
    let param = |name: &str, value: &str| coppercraft_model::Param { name: name.into(), value: value.into() };
    let set = sch::ParameterSet { at: pt(mm(100.0), mm(100.0)), params: vec![param("ClassName", "Fast"), param("DifferentialPair", "True")], hidden: vec!["DifferentialPair".into()], ..Default::default() };
    let all_hidden = sch::ParameterSet { at: pt(mm(50.0), mm(50.0)), params: vec![param("Rule", "Wide")], hidden: vec!["Rule".into()], ..Default::default() };
    let mut p = Project::new("demo");
    p.sheets = vec![Sheet { id: Id(1), name: "Main".into(), file: "Main.SchDoc".into(), size: pt(mm(297.0), mm(210.0)), items: vec![item(1, sch::Kind::ParameterSet(set)).into(), item(2, sch::Kind::ParameterSet(all_hidden)).into()], ..Default::default() }.into()];
    let dir = temp_dir("hidden-params");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let text: String = files.schematics.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
    assert!(text.contains("ClassName=Fast"), "shown parameters are written");
    assert!(!text.contains("DifferentialPair") && !text.contains("Rule=Wide"), "hidden ones are not");
    assert!(!text.contains("(text \"\""), "a directive with nothing to show leaves no empty text");
}

#[test]
fn writes_every_file_and_they_parse() {
    let dir = temp_dir("export");
    let files = coppercraft_kicad::write_project(&project(), &dir, "demo").unwrap();
    for f in files.all() {
        assert!(f.exists(), "{} missing", f.display());
    }
    assert_eq!(files.schematics.len(), 3, "root plus two sheets");
    assert_eq!(files.footprints.len(), 1, "identical footprints are shared");
    for f in files.schematics.iter().chain(&files.boards).chain([&files.symbol_lib]).chain(&files.footprints) {
        let text = std::fs::read_to_string(f).unwrap();
        coppercraft_kicad::sexpr::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        assert!(!text.contains('\u{2014}'));
    }
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&files.project).unwrap()).unwrap();
    assert_eq!(json["net_settings"]["classes"][0]["clearance"], 0.15);
    assert_eq!(json["net_settings"]["netclass_patterns"][0]["pattern"], "GND");
    let lib = std::fs::read_to_string(&files.symbol_lib).unwrap();
    assert_eq!(lib.matches("(power global)").count(), 1, "one power symbol for GND");
    assert_eq!(lib.matches("(symbol \"RES\"").count(), 1, "one resistor symbol shared by both sheets");
}

#[test]
fn variant_flags_are_written_to_kicad_and_read_back() {
    let mut p = project();
    // A variant names a part by item id, so the two resistors need ids of their own.
    let mut sheet = (*p.sheets[1]).clone();
    let mut r2 = (*sheet.items[0]).clone();
    r2.id = Id(101);
    sheet.items[0] = r2.into();
    p.sheets[1] = sheet.into();
    p.variants.push(Variant {
        name: "Lite".into(),
        not_fitted: vec!["R2".into()],
        not_in_bom: vec!["R1".into()],
        not_in_pos_files: vec!["R2".into()],
        ..Default::default()
    }.into());
    coppercraft_connect::variants::load(&mut p);
    let dir = temp_dir("variant-flags");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let text: String = files.schematics.iter().chain(&files.boards).map(|f| std::fs::read_to_string(f).unwrap()).collect();
    assert!(text.contains("(in_bom no)") && text.contains("(in_pos_files no)") && text.contains("(dnp yes)"), "{text}");
    assert!(text.contains("(exclude_from_bom yes)") && text.contains("(exclude_from_pos_files yes)"), "{text}");
    let got = coppercraft_kicad::project::import_project(&files.project).unwrap().project;
    let v = got.variants.iter().find(|v| v.name == "Lite").expect("Lite is written");
    assert_eq!(v.not_in_bom.iter().map(|r| r.was()).collect::<Vec<_>>(), ["R1"]);
    assert_eq!(v.not_in_pos_files.iter().map(|r| r.was()).collect::<Vec<_>>(), ["R2"]);
    assert_eq!(v.not_fitted.iter().map(|r| r.was()).collect::<Vec<_>>(), ["R2"]);
    std::fs::remove_dir_all(&dir).ok();
}

/// An exported KiCad 10 project opens, edits and saves back without its headers being rewritten.
#[test]
fn exported_kicad_10_files_open_edit_and_save() {
    let mut p = project();
    for it in &mut p.boards[0].items {
        if let pcb::Kind::Via(v) = &mut it.kind {
            v.mask.open = pcb::Sides { top: true, bottom: false };
        }
    }
    let dir = temp_dir("export-open-edit-save");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    let board_root = coppercraft_kicad::sexpr::parse(&board).unwrap();
    assert_eq!(board_root.find("version").and_then(|v| v.arg(0)), Some("20260206"), "{board}");
    assert_eq!(board_root.find_all("net").count(), 0, "KiCad 10 names nets where they are used: {board}");
    assert!(board.contains("(net \"GND\")") && !board.contains("(net_name"), "{board}");
    let via = board_root.find_all("via").next().expect("a via");
    let tenting = via.find("tenting").expect("tenting is written");
    assert_eq!((tenting.find("front").and_then(|n| n.arg(0)), tenting.find("back").and_then(|n| n.arg(0))), (Some("no"), Some("yes")), "{board}");
    for file in &files.schematics {
        let text = std::fs::read_to_string(file).unwrap();
        let root = coppercraft_kicad::sexpr::parse(&text).unwrap();
        assert_eq!(root.find("version").and_then(|v| v.arg(0)), Some("20260306"), "{}", file.display());
        assert!(!text.contains("(Datasheet \"~\"") && !text.contains("(name \"~\""), "{}", file.display());
    }
    let got = coppercraft_kicad::project::import_project(&files.project).unwrap();
    assert!(!got.warnings.iter().any(|w| w.contains("KiCad 9")), "{:?}", got.warnings);
    let mut edited = got.project.clone();
    let mut moved = false;
    for it in &mut edited.boards[0].items {
        if let pcb::Kind::Track { width, .. } = &mut it.kind {
            *width = mm(0.35);
            moved = true;
            break;
        }
    }
    assert!(moved, "a track to edit");
    let mut named = false;
    for sheet in &mut edited.sheets {
        for it in &mut sheet.items {
            if let sch::Kind::Component(c) = &mut it.kind {
                if let Some(p) = c.params.iter_mut().find(|p| p.name == "Value") {
                    p.value = "22k".into();
                    named = true;
                    break;
                }
            }
        }
        if named {
            break;
        }
    }
    assert!(named, "a value to edit");
    let out = temp_dir("export-open-edit-save-out");
    let saved = coppercraft_kicad::save::save_into(&edited, &files.project, &got.read, &out).unwrap();
    assert!(saved.changed.iter().any(|f| f.ends_with("demo.kicad_pcb")), "{:?}", saved.changed);
    assert!(saved.changed.iter().any(|f| f.ends_with(".kicad_sch")), "{:?}", saved.changed);
    let saved_board = std::fs::read_to_string(out.join("demo.kicad_pcb")).unwrap();
    let saved_root = coppercraft_kicad::sexpr::parse(&saved_board).unwrap();
    assert_eq!(saved_root.find("version").and_then(|v| v.arg(0)), Some("20260206"), "{saved_board}");
    assert!(saved_board.contains("(width 0.35)") && saved_board.contains("(net \"GND\")"), "{saved_board}");
    let mut sheet_text = String::new();
    for path in saved.files.iter().filter(|p| p.extension().is_some_and(|e| e == "kicad_sch")) {
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(coppercraft_kicad::sexpr::parse(&text).unwrap().find("version").and_then(|v| v.arg(0)), Some("20260306"), "{}", path.display());
        sheet_text.push_str(&text);
    }
    assert!(sheet_text.contains("\"22k\""), "{sheet_text}");
    let again = coppercraft_kicad::project::import_project(&out.join("demo.kicad_pro")).unwrap();
    let width = again.project.boards[0].items.iter().find_map(|i| if let pcb::Kind::Track { width, .. } = &i.kind { Some(*width) } else { None });
    assert!(width == Some(mm(0.35)), "{width:?}");
    assert!(again.project.sheets.iter().flat_map(|s| s.items.iter()).any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.params.iter().any(|p| p.name == "Value" && p.value == "22k"))));
}

fn check_ok(o: &std::process::Output, what: &str) {
    assert!(o.status.success(), "{what} failed: {}", out_text(o));
    let t = out_text(o);
    assert!(!t.contains("Failed to load"), "{what}: {t}");
}

fn nets_have(nets: &[(String, Vec<(String, String)>)], suffix: &str, nodes: &[(&str, &str)]) {
    let (_, got) = nets.iter().find(|(n, _)| n.ends_with(suffix)).unwrap_or_else(|| panic!("net {suffix} missing in {nets:?}"));
    for (r, p) in nodes {
        assert!(got.contains(&(r.to_string(), p.to_string())), "net {suffix} lacks {r}.{p}: {got:?}");
    }
}

#[test]
fn kicad_cli_loads_the_project() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("kicad_cli_loads_the_project", "kicad-cli");
        return;
    };
    let dir = temp_dir("cli");
    let files = coppercraft_kicad::write_project(&project(), &dir, "demo").unwrap();

    let nets = netlist(&cli, &files.root_sheet, &dir.join("demo.net"));
    nets_have(&nets, "GND", &[("R1", "2"), ("R2", "2")]);
    nets_have(&nets, "SIG", &[("R1", "1")]);
    nets_have(&nets, "LOCAL", &[("R2", "1")]);

    let pcb = files.boards[0].to_str().unwrap();
    let svg = dir.join("board.svg");
    let o = run(&cli, &["pcb", "export", "svg", "--layers", "F.Cu,B.Cu,Edge.Cuts,F.SilkS", "--mode-single", "-o", svg.to_str().unwrap(), pcb]);
    check_ok(&o, "svg export");
    assert!(svg.exists());
    let drc = dir.join("drc.json");
    let o = run(&cli, &["pcb", "drc", "--format", "json", "-o", drc.to_str().unwrap(), pcb]);
    check_ok(&o, "drc");
    let report: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&drc).unwrap()).unwrap();
    assert!(report.get("violations").is_some(), "drc report: {report}");
    let types: Vec<&str> = report["violations"].as_array().unwrap().iter().filter_map(|v| v["type"].as_str()).collect();
    assert!(!types.contains(&"lib_footprint_mismatch"), "footprints differ from the library: {types:?}");
    assert!(!types.contains(&"shorting_items") && !types.contains(&"track_dangling"), "{types:?}");
    let o = run(&cli, &["pcb", "export", "pos", "--format", "csv", "-o", dir.join("pos.csv").to_str().unwrap(), pcb]);
    check_ok(&o, "pos export");
    let pos = std::fs::read_to_string(dir.join("pos.csv")).unwrap();
    assert!(pos.contains("R1") && pos.contains("R2"), "{pos}");

    let report = erc_report(&cli, &files.root_sheet, &dir.join("erc.json"));
    assert!(report.get("sheets").is_some(), "erc report: {report}");
}

#[test]
fn hierarchy_connects_sheet_entries_to_ports() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("hierarchy_connects_sheet_entries_to_ports", "kicad-cli");
        return;
    };
    let mut top = Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: pt(mm(297.0), mm(210.0)), items: vec![], params: vec![], template: String::new(), ..Default::default() };
    top.items.push(item(1, Kind::Component(resistor("R1", "1k", pt(mm(60.0), mm(140.0)), "a"))).into());
    top.items.push(wire(2, pt(mm(65.08), mm(140.0)), pt(mm(100.0), mm(140.0))).into());
    top.items.push(item(
        3,
        Kind::SheetSymbol(sch::SheetSymbol {
            at: pt(mm(100.0), mm(150.0)),
            size: pt(mm(30.0), mm(20.0)),
            name: "Child".into(),
            file: "Child.SchDoc".into(),
            entries: vec![sch::SheetEntry { name: "SIG".into(), side: sch::Side::Left, offset: mm(10.0), io: sch::PortIo::Bidirectional, ..Default::default() }],
            ..Default::default()
        }),
    ).into());
    let mut child = Sheet { id: Id(2), name: "Child".into(), file: "Child.SchDoc".into(), size: pt(mm(297.0), mm(210.0)), items: vec![], params: vec![], template: String::new(), ..Default::default() };
    child.items.push(item(1, Kind::Component(resistor("R2", "1k", pt(mm(100.0), mm(100.0)), "b"))).into());
    child.items.push(wire(2, pt(mm(80.0), mm(100.0)), pt(mm(94.92), mm(100.0))).into());
    child.items.push(item(3, Kind::Port(sch::Port { at: pt(mm(80.0), mm(100.0)), name: "SIG".into(), io: sch::PortIo::Bidirectional, width: mm(10.0), height: mm(2.0), vertical: false, ..Default::default() })).into());
    let mut project = Project::new("hier");
    project.sheets = vec![child.into(), top.into()];
    let dir = temp_dir("hier");
    let files = coppercraft_kicad::write_project(&project, &dir, "hier").unwrap();
    assert_eq!(files.schematics.len(), 2, "the top sheet is the root, no synthetic one");
    let nets = netlist(&cli, &files.root_sheet, &dir.join("hier.net"));
    nets_have(&nets, "SIG", &[("R1", "2"), ("R2", "1")]);
}

fn rule(kind: pcb::RuleKind, name: &str, values: &[(&str, &str)]) -> pcb::Rule {
    let mut r = pcb::Rule::new(kind, name, 1);
    for (k, v) in values {
        r.set(k, *v);
    }
    r
}

#[test]
fn board_extras_reach_the_files() {
    let mut p = project();
    let b = &mut p.boards[0];
    b.rules.push(rule(pcb::RuleKind::Clearance, "PowerGap", &[("SCOPE1EXPRESSION", "InNetClass('Power')"), ("SCOPE2EXPRESSION", "All"), ("GAP", "0.4mm")]));
    b.rules.push(rule(pcb::RuleKind::Height, "Tall", &[("MAXHEIGHT", "5mm")]));
    if let Some(pcb::Kind::Pour(pour)) = b.items.iter_mut().find_map(|i| matches!(i.kind, pcb::Kind::Pour(_)).then_some(&mut i.kind)) {
        pour.settings.clearance = Some(mm(0.4));
        pour.settings.pads = Some(pcb::PourConnect::Direct);
        pour.fill = vec![Polygon { outline: vec![pt(mm(2.0), mm(2.0)), pt(mm(58.0), mm(2.0)), pt(mm(58.0), mm(18.0)), pt(mm(2.0), mm(18.0))], holes: vec![vec![pt(mm(10.0), mm(5.0)), pt(mm(20.0), mm(5.0)), pt(mm(20.0), mm(10.0))]] }].into();
    }
    b.items.push(pcb::Item {
        id: Id(101),
        origin: None,
        net: None,
        kind: pcb::Kind::Pad(Pad { name: "".into(), at: pt(mm(5.0), mm(5.0)), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(3.0), mm(3.0)), bottom: None, mid: None, expansion: Default::default(), hole: Some(Hole { diameter: mm(3.0), slot: None, plated: false }), net: None }),
    }.into());
    let dir = temp_dir("extras");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let pcb = std::fs::read_to_string(&files.boards[0]).unwrap();
    coppercraft_kicad::sexpr::parse(&pcb).unwrap();
    assert!(pcb.contains("(clearance 0.4)"), "pour clearance");
    assert!(pcb.contains("(connect_pads yes"), "direct pad connection");
    assert!(pcb.contains("filled_polygon"));
    assert!(pcb.contains("(footprint \"MountingHole\""), "free NPTH pad becomes a mounting hole");
    let dru = std::fs::read_to_string(files.rules.as_ref().expect("a rules file")).unwrap();
    assert!(dru.contains("(constraint clearance (min 0.4mm))"), "{dru}");
    assert!(files.unmapped_rules.iter().any(|r| r.starts_with("Tall")), "{:?}", files.unmapped_rules);
}

/// A class's clearance in KiCad is held against everything, so a narrower rule does not set it.
#[test]
fn a_clearance_rule_with_a_narrower_side_is_not_a_class_clearance() {
    let mut p = project();
    for (name, other) in [("PolygonGap", "inPoly"), ("TrackGap", "(InNetClass('Power')) and (iswire)")] {
        p.boards[0].rules.push(rule(pcb::RuleKind::Clearance, name, &[("SCOPE1EXPRESSION", other), ("SCOPE2EXPRESSION", "(InNetClass('Fast') or InNetClass('Power'))"), ("GAP", "0.5mm")]));
    }
    let dir = temp_dir("narrowclass");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&files.project).unwrap()).unwrap();
    assert_eq!(json["net_settings"]["classes"][1]["clearance"], 0.15);
    let dru = std::fs::read_to_string(files.rules.as_ref().unwrap()).unwrap();
    for condition in ["A.Type == 'Zone' && (B.NetClass == 'Fast' || B.NetClass == 'Power')", "A.NetClass == 'Power' && A.Type == 'Track'"] {
        assert!(dru.contains(condition), "{condition}\n{dru}");
    }
}

/// A 10 mm square of copper with a 2 mm square hole in the middle.
fn holed(layer: Layer, kind: pcb::RegionKind) -> pcb::Item {
    let square = |a: f64, b: f64| vec![pt(mm(a), mm(a)), pt(mm(b), mm(a)), pt(mm(b), mm(b)), pt(mm(a), mm(b))];
    let polygon = Polygon { outline: square(0.0, 10.0), holes: vec![square(4.0, 6.0)] };
    pcb::Item { id: Id(200), origin: None, net: None, kind: pcb::Kind::Region { layer, polygon, kind } }
}

/// Points of every `head` polygon in `text`.
fn points(text: &str, head: &str) -> Vec<usize> {
    text.split(&format!("({head}")).skip(1).map(|s| s.split("(stroke").next().unwrap().matches("(xy ").count()).collect()
}

#[test]
fn copper_regions_keep_their_holes() {
    let mut p = project();
    p.boards[0].items.push(holed(Layer::Copper(0), pcb::RegionKind::Copper).into());
    p.boards[0].components[0].footprint.items.push(holed(Layer::Copper(0), pcb::RegionKind::Copper));
    let dir = temp_dir("holes");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    // Four outline corners, the hole walked round from and back to its right end, and the two
    // ends of the slit, on the outline.
    assert_eq!(points(&board, "gr_poly"), [11], "board region");
    assert_eq!(points(&board, "fp_poly"), [11], "footprint region");
    let lib = files.footprints.iter().map(|f| std::fs::read_to_string(f).unwrap()).find(|t| t.contains("(fp_poly")).expect("a library footprint with the region");
    assert_eq!(points(&lib, "fp_poly"), [11], "library footprint");
}

#[test]
fn pads_keep_their_own_mask_and_paste_margins() {
    let mut p = project();
    for i in &mut p.boards[0].components[0].footprint.items {
        if let pcb::Kind::Pad(pad) = &mut i.kind
            && pad.name == "1"
        {
            pad.expansion = pcb::Expansion { mask: Some(mm(0.2)), paste: Some(mm(-0.05)), tented: Default::default() };
        }
    }
    let dir = temp_dir("margins");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    assert_eq!(board.matches("(solder_mask_margin 0.2)").count(), 1, "one pad of R1");
    assert_eq!(board.matches("(solder_paste_margin -0.05)").count(), 1, "one pad of R1");
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
}

/// KiCad has no rule for a pad's margins: the board-wide ones go to the setup, and only the pads a
/// scoped rule makes different carry their own.
#[test]
fn scoped_mask_and_paste_rules_are_written_on_their_pads() {
    let mut p = project();
    let b = &mut p.boards[0];
    b.rules.retain(|r| !matches!(r.kind(), pcb::RuleKind::SolderMaskExpansion | pcb::RuleKind::PasteMaskExpansion));
    let on = |scope: &'static str, by: &'static str, priority| {
        move |kind: pcb::RuleKind, name: &str| {
            let mut r = pcb::Rule::new(kind, name, priority);
            [("SCOPE1EXPRESSION", scope), ("SCOPE2EXPRESSION", "All"), ("EXPANSION", by)].iter().for_each(|(k, v)| r.set(k, *v));
            r
        }
    };
    let (r1, all) = (on("InComponent('R1')", "0.2mm", 1), on("All", "0.05mm", 2));
    b.rules.extend([r1(pcb::RuleKind::SolderMaskExpansion, "MaskR1"), all(pcb::RuleKind::SolderMaskExpansion, "Mask")]);
    b.rules.extend([r1(pcb::RuleKind::PasteMaskExpansion, "PasteR1"), all(pcb::RuleKind::PasteMaskExpansion, "Paste")]);
    let pads = b.components[0].footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count();
    let dir = temp_dir("scoped-margins");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    assert!(board.contains("(pad_to_mask_clearance 0.05)") && board.contains("(pad_to_paste_clearance 0.05)"));
    for head in ["solder_mask_margin", "solder_paste_margin"] {
        assert_eq!(board.matches(&format!("({head} 0.2)")).count(), pads, "every pad of R1: {head}");
        assert_eq!(board.matches(&format!("({head} ")).count(), pads, "and no other: {head}");
    }
    assert!(!files.unmapped_rules.iter().any(|r| r.contains("Mask") || r.contains("Paste")), "{:?}", files.unmapped_rules);

    // With no rule for the whole board, R1's is still only R1's, and the rest get what our Gerbers use.
    p.boards[0].rules.retain(|r| !["Mask", "Paste"].contains(&r.name()));
    let only = temp_dir("scoped-margins-only");
    let files = coppercraft_kicad::write_project(&p, &only, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    assert!(board.contains("(pad_to_mask_clearance 0.05)") && board.contains("(pad_to_paste_clearance 0)"));
    for head in ["solder_mask_margin", "solder_paste_margin"] {
        assert_eq!(board.matches(&format!("({head} 0.2)")).count(), pads, "{head}");
    }
}

#[test]
fn what_cannot_be_written_is_warned_about_by_part() {
    let mut p = project();
    for c in [0, 1] {
        let items = &mut p.boards[0].components[c].footprint.items;
        let item = |kind| pcb::Item { id: Id(201), origin: None, net: None, kind };
        items.push(item(pcb::Kind::Via(pcb::Via { at: pt(0, 0), diameter: mm(0.8), hole: mm(0.4), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() })));
        items.push(item(pcb::Kind::Pour(pcb::Pour { name: "p".into(), layer: Layer::Copper(0), outline: vec![], net: None, order: 1, remove_islands: true, settings: Default::default(), fill: Default::default(), poured: 0 })));
    }
    let dir = temp_dir("warnings");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let all = files.warnings.join("\n");
    for what in ["via", "pour"] {
        let w = files.warnings.iter().find(|w| w.contains(what)).unwrap_or_else(|| panic!("no warning for {what}: {all}"));
        assert!(w.contains("R1, R2"), "{w}");
    }
}

/// `(rule` names of a rules file, in file order.
fn rule_names(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).unwrap().lines().filter_map(|l| l.strip_prefix("(rule \"")).map(|l| l.trim_end_matches('"').to_string()).collect()
}

/// KiCad's DRC of a board: the kind of each violation.
fn drc_types(cli: &Path, board: &Path, dir: &Path) -> Vec<String> {
    let out = dir.join("drc.json");
    let o = run(cli, &["pcb", "drc", "--format", "json", "-o", out.to_str().unwrap(), board.to_str().unwrap()]);
    check_ok(&o, "drc");
    let report: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    report["violations"].as_array().unwrap().iter().filter_map(|v| v["type"].as_str().map(String::from)).collect()
}

fn free_track(net: u32, layer: Layer, a: Point, b: Point) -> pcb::Item {
    pcb::Item { id: Id(400 + u64::from(net)), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer, a, b, width: mm(0.25) } }
}

/// KiCad lets the last matching rule win, so rules go out lowest priority first, whatever order
/// they are stored in, and its own DRC then picks the rule ours does.
#[test]
fn rules_are_written_so_that_the_same_one_wins_in_kicad() {
    let gap = |name: &str, priority: i64, scope: &str, gap: &str| {
        let mut r = pcb::Rule::new(pcb::RuleKind::Clearance, name, priority);
        for (k, v) in [("SCOPE1EXPRESSION", scope), ("SCOPE2EXPRESSION", "All"), ("GAP", gap)] {
            r.set(k, v);
        }
        r
    };
    let near = gap("Near", 1, "InNet('SIG')", "0.1mm");
    let far = gap("Far", 2, "InNetClass('Power')", "2mm");
    let tie = gap("Tie", 2, "InNet('SIG')", "0.3mm");
    let all = |priority| gap("Everywhere", priority, "All", "0.1mm");
    let dir = temp_dir("order");
    let cli = kicad_cli();
    if cli.is_none() {
        coppercraft_skips::skip("rules_are_written_so_that_the_same_one_wins_in_kicad", "kicad-cli");
    }
    for (rules, want, too_close) in [
        (vec![near.clone(), far.clone(), tie.clone(), all(3)], vec!["Tie", "Far", "Near"], false),
        (vec![all(3), tie.clone(), far.clone(), near.clone()], vec!["Far", "Tie", "Near"], false),
        // A board-wide rule that outranks the rest is written too, after them.
        (vec![all(1), far.clone()], vec!["Far", "Everywhere"], false),
        (vec![gap("First", 1, "InNetClass('Power')", "2mm"), tie.clone(), all(3)], vec!["Tie", "First"], true),
    ] {
        let mut p = project();
        let b = &mut p.boards[0];
        b.rules = rules;
        b.components.clear();
        // Two nets 0.75 mm apart: too close for the 2 mm rules alone.
        b.items = vec![
            free_track(0, Layer::Copper(0), pt(mm(25.0), mm(24.0)), pt(mm(35.0), mm(24.0))).into(),
            free_track(1, Layer::Copper(0), pt(mm(25.0), mm(25.0)), pt(mm(35.0), mm(25.0))).into(),
        ];
        let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        assert_eq!(rule_names(files.rules.as_ref().unwrap()), want);
        if let Some(cli) = &cli {
            let types = drc_types(cli, &files.boards[0], &dir);
            assert_eq!(types.iter().any(|t| t == "clearance"), too_close, "{want:?}: {types:?}");
        }
    }
}

/// A footprint's cutout, pour cutout and keepout go out with it, in the right place for a part
/// that is turned and on the bottom: KiCad's DRC finds a track in the keepout and not one beside
/// it, and its Edge.Cuts plot has the hole.
#[test]
fn footprint_cutouts_and_keepouts_reach_kicad() {
    let square = |kind, x: f64| pcb::Item {
        id: Id(200), origin: None, net: None,
        kind: pcb::Kind::Region { layer: if kind == pcb::RegionKind::BoardCutout { Layer::MultiLayer } else { Layer::Copper(0) }, polygon: Polygon::new(vec![pt(mm(x), mm(-4.0)), pt(mm(x + 1.0), mm(-4.0)), pt(mm(x + 1.0), mm(-3.0)), pt(mm(x), mm(-3.0))]), kind },
    };
    let dir = temp_dir("fpcutout");
    let cli = kicad_cli();
    if cli.is_none() {
        coppercraft_skips::skip("footprint_cutouts_and_keepouts_reach_kicad", "kicad-cli");
    }
    for part in [0, 1] {
        let mut p = project();
        let b = &mut p.boards[0];
        b.items.clear();
        b.components[part].footprint.items.extend([square(pcb::RegionKind::KeepOut, 3.0), square(pcb::RegionKind::Cutout, 5.0), square(pcb::RegionKind::BoardCutout, -5.0)]);
        let place = b.components[part].placement.xf();
        let layer = if part == 0 { Layer::Copper(0) } else { Layer::Copper(1) };
        let track = |x: f64| free_track(1, layer, place.apply(pt(mm(x + 0.3), mm(-3.5))), place.apply(pt(mm(x + 0.7), mm(-3.5))));
        for (tracks, hits) in [(vec![3.0], true), (vec![5.0, 1.0], false)] {
            let mut q = p.clone();
            q.boards[0].items.extend(tracks.iter().map(|x| track(*x).into()));
            let files = coppercraft_kicad::write_project(&q, &dir, "demo").unwrap();
            assert!(!files.warnings.iter().any(|w| w.contains("cutout") || w.contains("keepout")), "{:?}", files.warnings);
            let text = std::fs::read_to_string(&files.boards[0]).unwrap();
            assert_eq!((text.matches("(keepout").count(), text.matches("(fp_poly").count()), (2, 1));
            let lib = files.footprints.iter().map(|f| std::fs::read_to_string(f).unwrap()).find(|t| t.contains("(keepout")).expect("a library footprint with the areas");
            assert_eq!((lib.matches("(keepout").count(), lib.matches("\"Edge.Cuts\"").count()), (2, 1));
            let Some(cli) = &cli else { continue };
            let types = drc_types(cli, &files.boards[0], &dir);
            assert_eq!(types.iter().any(|t| t == "items_not_allowed"), hits, "part {part}, tracks at {tracks:?}: {types:?}");
            assert!(!types.iter().any(|t| t == "invalid_outline" || t == "lib_footprint_mismatch"), "part {part}: {types:?}");
        }
    }
}

/// Exporting into a folder with a KiCad project keeps the libraries its tables list, however
/// often it is done, and says so when one could not be kept.
#[test]
fn library_tables_already_in_the_folder_are_kept() {
    let dir = temp_dir("tables");
    let table = dir.join("sym-lib-table");
    let theirs = "(sym_lib_table\n  (version 7)\n  (lib (name \"Mine\")(type \"KiCad\")(uri \"${KIPRJMOD}/mine.kicad_sym\")(options \"\")(descr \"my \\\"own\\\" parts\"))\n)\n";
    std::fs::write(&table, theirs).unwrap();
    for _ in 0..2 {
        let files = coppercraft_kicad::write_project(&project(), &dir, "demo").unwrap();
        assert!(files.warnings.is_empty(), "{:?}", files.warnings);
        let text = std::fs::read_to_string(&table).unwrap();
        let root = coppercraft_kicad::sexpr::parse(&text).unwrap();
        let libs: Vec<&str> = root.find_all("lib").filter_map(|l| l.find("name")?.arg(0)).collect();
        assert_eq!(libs, ["Mine", "demo"], "{text}");
        assert!(text.contains("${KIPRJMOD}/mine.kicad_sym") && text.contains("my \\\"own\\\" parts"), "{text}");
    }
    let clash = theirs.replace("Mine", "demo");
    for (old, said) in [("not a table", "could not be read"), (clash.as_str(), "mine.kicad_sym")] {
        std::fs::write(&table, old).unwrap();
        let files = coppercraft_kicad::write_project(&project(), &dir, "demo").unwrap();
        assert!(files.warnings.len() == 1 && files.warnings[0].contains("sym-lib-table") && files.warnings[0].contains(said), "{:?}", files.warnings);
        assert!(std::fs::read_to_string(&table).unwrap().contains("demo.kicad_sym"));
    }
}

/// Every board after the first gets a KiCad project of its own with its classes and rules, and
/// two boards of one name do not overwrite each other.
#[test]
fn every_board_keeps_its_classes_and_rules() {
    let mut p = project();
    for (class, gap) in [("Fast", "0.4mm"), ("Slow", "0.6mm")] {
        let mut b = board();
        b.name = "Panel B".into();
        b.classes = vec![NetClass { name: class.into(), nets: vec!["SIG".into()] }];
        b.rules.push(rule(pcb::RuleKind::Clearance, class, &[("SCOPE1EXPRESSION", "InNet('SIG')"), ("SCOPE2EXPRESSION", "All"), ("GAP", gap)]));
        b.rules.push(rule(pcb::RuleKind::Height, "Tall", &[("MAXHEIGHT", "5mm")]));
        p.boards.push(b.into());
    }
    let dir = temp_dir("boards");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    assert!(files.all().iter().all(|f| f.exists()));
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    for (stem, class, gap) in [("demo_Panel_B", "Fast", "0.4mm"), ("demo_Panel_B_2", "Slow", "0.6mm")] {
        assert!(files.boards.contains(&dir.join(format!("{stem}.kicad_pcb"))));
        let json: serde_json::Value = serde_json::from_str(&read(&format!("{stem}.kicad_pro"))).unwrap();
        assert_eq!(json["net_settings"]["classes"][1]["name"], class);
        assert!(read(&format!("{stem}.kicad_dru")).contains(gap));
        assert!(files.warnings.iter().any(|w| w.contains(&format!("{stem}.kicad_pro"))), "{:?}", files.warnings);
    }
    assert_eq!(files.unmapped_rules.iter().filter(|r| r.starts_with("board Panel B: Tall")).count(), 2, "{:?}", files.unmapped_rules);
}

/// A class's pair width and gap come back from its DiffPairsRouting rule, and the Default class
/// from the board-wide one; a board without pair rules keeps the defaults.
#[test]
fn pair_sizes_of_classes_reach_the_project() {
    let mut p = project();
    let b = &mut p.boards[0];
    b.classes.push(NetClass { name: "Usb".into(), nets: vec!["SIG".into()] });
    b.rules.push(rule(pcb::RuleKind::DiffPairsRouting, "PowerPairs", &[("SCOPE1EXPRESSION", "InNetClass('Power')"), ("TOPLAYER_PREFWIDTH", "0.13mm"), ("MOSTFREQGAP", "0.18mm")]));
    b.rules.push(rule(pcb::RuleKind::DiffPairsRouting, "UsbPairs", &[("SCOPE1EXPRESSION", "InDifferentialPairClass('Usb')"), ("TOPLAYER_PREFWIDTH", "0.11mm"), ("MOSTFREQGAP", "0.16mm")]));
    b.rules.push(rule(pcb::RuleKind::DiffPairsRouting, "Pairs", &[("SCOPE1EXPRESSION", "All"), ("TOPLAYER_PREFWIDTH", "0.3mm"), ("MOSTFREQGAP", "0.4mm")]));
    let dir = temp_dir("pairs");
    let read = |p: &Project, name: &str| -> Vec<(f64, f64)> {
        let files = coppercraft_kicad::write_project(p, &dir, name).unwrap();
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&files.project).unwrap()).unwrap();
        json["net_settings"]["classes"].as_array().unwrap().iter().map(|c| (c["diff_pair_width"].as_f64().unwrap(), c["diff_pair_gap"].as_f64().unwrap())).collect()
    };
    assert_eq!(read(&p, "demo"), vec![(0.3, 0.4), (0.13, 0.18), (0.11, 0.16)]);
    assert_eq!(read(&project(), "plain"), vec![(0.2, 0.25), (0.2, 0.25)]);
}

#[test]
fn pictures_left_out_are_named_by_sheet() {
    let mut p = project();
    p.sheets[1].items.push(item(90, Kind::Image(sch::Image { a: pt(0, 0), b: pt(mm(10.0), mm(10.0)), hash: String::new(), keep_aspect: false, border: false })).into());
    let dir = temp_dir("pictures");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    assert!(files.warnings.len() == 1 && files.warnings[0].contains("sheet Logic: 1 picture"), "{:?}", files.warnings);
}

/// KiCad's own plot of the silkscreen: every text starts where our Gerber starts it, on both
/// sides, for board text and part text.
#[test]
fn kicad_plots_silkscreen_text_where_our_gerbers_do() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("kicad_plots_silkscreen_text_where_our_gerbers_do", "kicad-cli");
        return;
    };
    const H: f64 = 2.0;
    let text = |layer, at, angle, mirror| pcb::Text { layer, at, text: "HIH".into(), height: mm(H), width: None, stroke: mm(0.15), angle, mirror, font: Default::default(), text_box: None, on_baseline: false };
    let it = |kind| pcb::Item { id: Id(300), origin: None, net: None, kind };
    let mut p = project();
    let b = &mut p.boards[0];
    let mut template = b.components[0].clone();
    b.components.clear();
    b.items.clear();
    // What our Gerber plots: the layer and the placed text of each case.
    let mut want = Vec::new();
    for (column, angle) in [0.0, 45.0, 90.0, 180.0, 270.0].into_iter().enumerate() {
        let x = 20.0 * column as f64;
        for (row, bottom) in [false, true].into_iter().enumerate() {
            let layer = if bottom { Layer::BottomOverlay } else { Layer::TopOverlay };
            let t = text(layer, pt(mm(x), mm(20.0 * row as f64)), angle, bottom);
            want.push((bottom, t.clone()));
            b.items.push(it(pcb::Kind::Text(t)).into());
            // Part text, in a part turned 90 degrees.
            let local = text(Layer::TopOverlay, pt(mm(3.0), mm(1.0)), angle, false);
            let at = pt(mm(x), mm(40.0 + 20.0 * row as f64));
            let place = Placement { at, rotation: 90.0, mirror: bottom };
            want.push((bottom, coppercraft_gerber::font::placed_text(&local, &place)));
            // The usual designator text: KiCad's own reference field must not print a second one.
            template.designator = "HIH".into();
            template.placement = coppercraft_model::geom::BoardPlacement::from_xf(place);
            template.footprint = Footprint { name: "T".into(), description: String::new(), items: vec![it(pcb::Kind::Text(local))], bodies: vec![] };
            b.components.push(template.clone());
        }
    }
    let dir = temp_dir("silk");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let out = dir.join("gerbers");
    let o = run(&cli, &["pcb", "export", "gerbers", "--layers", "F.SilkS,B.SilkS", "--no-protel-ext", "-o", out.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
    check_ok(&o, "gerber export");
    let plot = |suffix: &str| -> Vec<(f64, f64)> {
        let file = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().ends_with(suffix)).unwrap();
        let number = |s: &str| s.parse::<f64>().unwrap() / 1e6;
        std::fs::read_to_string(file)
            .unwrap()
            .lines()
            .filter_map(|l| {
                let (x, rest) = l.strip_prefix('X')?.split_once('Y')?;
                Some((number(x), number(&rest[..rest.find(['D', 'I'])?])))
            })
            .collect()
    };
    let (top, bottom) = (plot("F_Silkscreen.gbr"), plot("B_Silkscreen.gbr"));
    let mut wrong = Vec::new();
    for (under, t) in &want {
        // The box in the text's own frame: x along the reading direction, y up the letters.
        let (sin, cos) = t.angle.to_radians().sin_cos();
        let (ax, ay) = (t.at.x as f64 / 1e6, t.at.y as f64 / 1e6);
        let local = |(x, y): (f64, f64)| {
            let (dx, dy) = (x - ax, y - ay);
            let u = dx * cos + dy * sin;
            (if t.mirror { -u } else { u }, dy * cos - dx * sin)
        };
        let points: Vec<_> = if *under { &bottom } else { &top }.iter().map(|&p| local(p)).filter(|&(u, v)| u.abs() < 6.0 && v.abs() < 6.0).collect();
        let low = points.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
        let high = points.iter().fold((f64::MIN, f64::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
        // The fonts differ, so only the anchored corner and the letter height are the same.
        // KiCad's glyphs sit a side bearing (0.3 of the height) in from the corner; centred
        // text would be a whole height or more out.
        let near = |a: f64, b: f64, within: f64| (a - b).abs() < within * H;
        if points.is_empty() || !(near(low.0, 0.0, 0.35) && near(low.1, 0.0, 0.2) && near(high.1, H, 0.2) && high.0 > H) {
            wrong.push(format!("{:?} at {},{} angle {} mirror {}: {low:.2?} to {high:.2?}", t.layer, ax, ay, t.angle, t.mirror));
        }
    }
    assert!(wrong.is_empty(), "{} of {} texts moved:\n{}", wrong.len(), want.len(), wrong.join("\n"));
}

#[test]
fn kicad_never_prints_a_reference_of_its_own() {
    // A part whose designator is turned off has no silkscreen text, and our Gerbers print none.
    let dir = temp_dir("reference");
    let files = coppercraft_kicad::write_project(&project(), &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    let references: Vec<&str> = board.split("(property \"Reference\"").skip(1).map(|s| s.split("(property").next().unwrap()).collect();
    assert_eq!(references.len(), 2);
    assert!(references.iter().all(|r| r.contains("(hide yes)")), "{references:?}");
}

#[test]
fn parts_say_when_they_are_left_out_of_bom_or_pick_and_place() {
    let mut p = project();
    p.boards[0].components.truncate(1);
    p.boards[0].components[0].footprint.items.retain(|i| !matches!(&i.kind, pcb::Kind::Pad(p) if p.hole.is_some()));
    let base = p.boards[0].components[0].clone();
    let param = |name: &str, value: &str| coppercraft_model::Param { name: name.into(), value: value.into() };
    let part = |d: &str, kind: Option<&str>, pick: Option<&str>| {
        let mut c = base.clone();
        c.designator = d.into();
        c.unique_id = format!("uid-{d}");
        if let Some(k) = kind {
            c.params.push(param(pcb::COMPONENT_KIND, k));
        }
        if let Some(v) = pick {
            c.params.push(param(pcb::PICK_AND_PLACE, v));
        }
        c
    };
    p.boards[0].components.extend([
        part("R2", Some("Standard (No BOM)"), None),
        part("R3", None, Some("No")),
        part("R4", Some("Standard (No BOM)"), Some("No")),
    ]);
    let dir = temp_dir("part-attr");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    let attrs: Vec<&str> = board.split("(attr ").skip(1).map(|s| s.split(')').next().unwrap()).collect();
    assert_eq!(attrs, ["smd", "smd exclude_from_bom", "smd exclude_from_pos_files", "smd exclude_from_pos_files exclude_from_bom"]);
}

/// A TrueType footprint text on its baseline is placed from the words it shows, not the special
/// string it is written as.
#[test]
fn a_true_type_footprint_text_uses_the_words_it_shows() {
    let font = pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
    let text = |words: &str| pcb::Item { id: Id(400), origin: None, net: None, kind: pcb::Kind::Text(pcb::Text { layer: Layer::TopOverlay, at: pt(mm(1.0), mm(2.0)), text: words.into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: font.clone(), text_box: None, on_baseline: true }) };
    let exported = |p: &Project, name: &str| {
        let dir = temp_dir(name);
        let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
        std::fs::read_to_string(&files.boards[0]).unwrap()
    };
    let fp_at = |board: &str| {
        let start = board.find("(fp_text user").expect("the footprint text");
        let rest = &board[start..];
        let at = rest.find("(at ").expect("its place");
        rest[at + 4..].split(')').next().unwrap().to_string()
    };
    let mut p = project();
    p.boards[0].components[0].footprint.items.push(text(".Designator"));
    let board = exported(&p, "fp-baseline-special");
    let at = fp_at(&board);
    if let pcb::Kind::Text(t) = &mut p.boards[0].components[0].footprint.items.last_mut().unwrap().kind {
        t.text = "R1".into();
    }
    let board = exported(&p, "fp-baseline-literal");
    assert_eq!(fp_at(&board), at, "the special string moved the text");
}

/// A part's `.Designator` and `.Comment` text follow the part in KiCad too.
#[test]
fn special_strings_in_a_footprint_become_kicad_variables() {
    let mut p = project();
    let text = |k: u64, words: &str| pcb::Item { id: Id(300 + k), origin: None, net: None, kind: pcb::Kind::Text(pcb::Text { layer: Layer::Mechanical(13), at: pt(0, 0), text: words.into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false }) };
    p.boards[0].components[0].footprint.items.extend([text(0, ".Designator"), text(1, ".comment"), text(2, "PLAIN")]);
    let dir = temp_dir("fpspecial");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    for words in ["${REFERENCE}", "${VALUE}", "PLAIN"] {
        assert!(board.contains(&format!("(fp_text user \"{words}\"")), "{words}");
    }
}
