use super::*;
use coppercraft_model::geom::{BoardPlacement, mm};
use coppercraft_model::pcb::Board;
use coppercraft_parts::Trust;

#[test]
fn a_symbol_with_an_absurd_unit_number_is_skipped_with_the_reason() {
    let lib = |unit: &str| format!(r#"(kicad_symbol_lib (symbol "X" (property "Reference" "U") (symbol "X_{unit}_1" (pin input line (at 0 0 0) (length 1) (name "A") (number "1")))))"#);
    assert_eq!(parse_symbols(&lib("40"), "L").unwrap().0[0].0.part.units.len(), 40);
    let (parts, skipped) = parse_symbols(&lib("5000"), "L").unwrap();
    assert!(parts.is_empty(), "{} units", parts[0].0.part.units.len());
    assert!(skipped[0].1.contains("unit 5000"), "{skipped:?}");
}

#[test]
fn symbol_and_footprint_files_over_the_size_limit_are_refused_before_reading() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let symbols = dir.join("Big.kicad_sym");
    let footprint = dir.join("Big.kicad_mod");
    for path in [&symbols, &footprint] {
        let file = std::fs::File::create(path).unwrap();
        file.set_len(crate::util::MAX_FILE_BYTES + 1).unwrap();
    }
    let e = read_footprint(&footprint).map(|_| ()).unwrap_err();
    assert!(e.contains("Big.kicad_mod") && e.contains("limit") && e.contains("import again"), "{e}");
    let e = import(&symbols, std::slice::from_ref(&dir), &Options::default()).map(|_| ()).unwrap_err();
    assert!(e.contains("Big.kicad_sym") && e.contains("limit") && e.contains("import again"), "{e}");
    let e = pair(&symbols, "R", &footprint).map(|_| ()).unwrap_err();
    assert!(e.contains("Big.kicad_sym") && e.contains("too large"), "{e}");
}

#[test]
fn an_oversized_footprint_refuses_the_library_import_and_pairing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    let symbols = dir.join("Small.kicad_sym");
    std::fs::write(&symbols, r#"(kicad_symbol_lib (version 20241209) (symbol "R" (property "Reference" "R") (property "Value" "R") (property "Footprint" "Fix:Big") (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1")) (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#).unwrap();
    let footprint = dir.join("Big.kicad_mod");
    let file = std::fs::File::create(&footprint).unwrap();
    file.set_len(crate::util::MAX_FILE_BYTES + 1).unwrap();
    drop(file);
    let e = import(&symbols, std::slice::from_ref(&dir), &Options::default()).map(|_| ()).unwrap_err();
    assert!(e.contains("Big.kicad_mod") && e.contains("limit") && e.contains("import again"), "{e}");
    let e = pair(&symbols, "R", &footprint).map(|_| ()).unwrap_err();
    assert!(e.contains("Big.kicad_mod") && e.contains("limit") && e.contains("import again"), "{e}");
}

#[test]
fn a_library_still_imports_its_other_parts_when_one_footprint_is_too_large() {
    let dir = std::env::temp_dir().join(format!("coppercraft-kicad-import-large-mixed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let symbols = dir.join("Small.kicad_sym");
    let sym = |name: &str, fp: &str| format!(r#"(symbol "{name}" (property "Reference" "R") (property "Value" "{name}") (property "Footprint" "{fp}") (symbol "{name}_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1")) (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))))"#);
    std::fs::write(&symbols, format!("(kicad_symbol_lib (version 20241209) {} {})", sym("Good", "Fix:Good"), sym("Bad", "Fix:Big"))).unwrap();
    std::fs::write(dir.join("Good.kicad_mod"), MOD).unwrap();
    let big = dir.join("Big.kicad_mod");
    let file = std::fs::File::create(&big).unwrap();
    file.set_len(crate::util::MAX_FILE_BYTES + 1).unwrap();
    drop(file);
    let r = import(&symbols, std::slice::from_ref(&dir), &Options::default()).unwrap();
    let ids: Vec<&str> = r.parts.iter().map(|p| p.part.id.as_str()).collect();
    assert_eq!(ids.len(), 1, "{ids:?} {:?}", r.skipped);
    assert!(r.skipped.iter().any(|(n, why)| n == "Bad" && why.contains("Big.kicad_mod") && why.contains("limit")), "{:?}", r.skipped);
    std::fs::remove_dir_all(&dir).ok();
}

const SYM: &str = r##"(kicad_symbol_lib (version 20241209) (generator "x")
  (symbol "R" (pin_numbers (hide yes)) (pin_names (offset 0))
    (property "Reference" "R" (at 2 0 90))
    (property "Value" "R" (at 0 0 90))
    (property "Footprint" "Fix:RES" (at 0 0 0))
    (property "Datasheet" "~" (at 0 0 0))
    (property "Description" "Resistor" (at 0 0 0))
    (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "R_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects)) (number "1" (effects)))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects)) (number "2" (effects)))))
  (symbol "OA" (property "Reference" "U") (property "Value" "OA") (property "Footprint" "Fix:RES") (property "Datasheet" "https://example.com/oa.pdf")
    (symbol "OA_0_1" (arc (start 0 1) (mid 1 0) (end 0 -1) (stroke (width 0) (type default)) (fill (type none))))
    (symbol "OA_1_1" (pin input line (at -5.08 2.54 0) (length 2.54) (name "+" (effects)) (number "1" (effects))))
    (symbol "OA_2_1" (pin output line (at 5.08 0 180) (length 2.54) (name "~{OUT}" (effects)) (number "2" (effects))))
    (symbol "OA_2_2" (pin output line (at 5.08 0 180) (length 2.54) (name "ALT" (effects)) (number "2" (effects)))))
  (symbol "OA2" (extends "OA") (property "Reference" "U") (property "Value" "OA2"))
  (symbol "GND" (power) (property "Reference" "#PWR") (property "Value" "GND")
    (symbol "GND_1_1" (pin power_in line (at 0 0 270) (length 0) (name "GND" (effects)) (number "1" (effects))))))
"##;

const MOD: &str = r#"(footprint "RES" (version 20241229) (descr "two pads")
  (property "Reference" "REF**" (at 0 -1.5 0) (layer "F.SilkS"))
  (fp_line (start -0.5 -0.8) (end 0.5 -0.8) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
  (fp_rect (start -1.6 -0.8) (end 1.6 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (fp_text user "${REFERENCE}" (at 0 0) (layer "F.Fab"))
  (pad "1" smd roundrect (at -0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
  (pad "2" smd custom (at 0.8 0 90) (size 0.5 0.5) (layers "F.Cu" "F.Mask" "F.Paste")
    (options (clearance outline) (anchor circle))
    (primitives (gr_poly (pts (xy 0 0) (xy 0.4 0) (xy 0.4 0.4)) (width 0) (fill yes))))
  (model "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step" (offset (xyz 0 0 0))))
"#;

fn fixture(name: &str) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let pretty = dir.join("Fix.pretty");
    std::fs::create_dir_all(&pretty).unwrap();
    std::fs::write(dir.join("Fix.kicad_sym"), SYM).unwrap();
    std::fs::write(pretty.join("RES.kicad_mod"), MOD).unwrap();
    (tmp, dir)
}

#[test]
fn a_symbol_and_its_footprint_become_an_unverified_part() {
    let (_tmp, dir) = fixture("basic");
    let r = import(&dir.join("Fix.kicad_sym"), &[dir.join("Fix.pretty")], &Options::default()).unwrap();
    let ids: Vec<_> = r.parts.iter().map(|p| p.part.id.as_str()).collect();
    // The power symbol is skipped, OA2 extends OA.
    assert!(ids.contains(&"Fix_R") && ids.contains(&"Fix_OA") && ids.contains(&"Fix_OA2"), "{ids:?} {:?}", r.skipped);
    assert!(r.skipped.iter().any(|(n, why)| n == "GND" && why.contains("power")));
    let r1 = &r.parts.iter().find(|p| p.part.id == "Fix_R").unwrap().part;
    assert_eq!(r1.trust(), Trust::Unverified);
    assert_eq!(r1.source, "imported from KiCad Fix:R");
    assert_eq!((r1.prefix.as_str(), r1.description.as_str()), ("R", "Resistor"));
    assert!(r1.datasheet.is_empty());
    // The wire end of pin 1 is where KiCad put it (Y up in symbols), and the pin points out of the body.
    let p1 = r1.symbol.pins.iter().find(|p| p.number == "1").unwrap();
    assert_eq!(p1.hot(), pt(0, mm(3.81)));
    assert_eq!(p1.angle, 90.0);
    assert_eq!(p1.name, "");
    assert_eq!(r1.model3d, "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step");
    // Footprint: Y flips, the custom pad keeps its anchor plus a copper polygon, a courtyard is there.
    let pads: Vec<_> = r1.footprint.items.iter().filter_map(|i| match &i.kind { Kind::Pad(p) => Some(p), _ => None }).collect();
    assert_eq!(pads.len(), 2);
    assert_eq!(pads[0].shape, PadShape::RoundRect(50));
    assert_eq!(pads[1].angle, 90.0);
    assert!(r1.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Region { .. })));
    assert!(r1.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Track { layer, .. } if *layer == Layer::COURTYARD)));
    // The part file round-trips.
    assert_eq!(coppercraft_parts::cclib::parse(&coppercraft_parts::cclib::to_text(std::slice::from_ref(r1))).unwrap()[0], *r1);
}

#[test]
fn units_pins_arcs_and_styles() {
    let (_tmp, dir) = fixture("units");
    let r = import(&dir.join("Fix.kicad_sym"), &[dir.join("Fix.pretty")], &Options { only: vec!["OA".into()], ..Default::default() }).unwrap();
    // Pin 2 is only in unit 2's alternate style 1; OA's pad 1 exists but pad 2 too (custom pad). Pairing passes.
    let oa = &r.parts[0];
    assert_eq!(oa.part.units.len(), 2);
    // Unit 1 has the shared arc and pin 1; unit 2 the shared arc and the output pin (style 1 only).
    assert_eq!(oa.part.units[0].pins.len(), 1);
    assert_eq!(oa.part.units[1].pins.len(), 1);
    assert_eq!(oa.part.units[1].pins[0].name, "~{OUT}");
    assert_eq!(oa.part.units[1].pins[0].electrical, PinType::Output);
    assert!(matches!(oa.part.units[0].shapes[0], Shape::Arc { .. }));
    if let Shape::Arc { arc, .. } = oa.part.units[0].shapes[0] {
        // Through (0,1), (1,0), (0,-1): centre at the origin, clockwise.
        assert_eq!(arc.centre, pt(0, 0));
        assert!(arc.sweep < 0.0, "{arc:?}");
    }
    assert!(oa.warnings.iter().any(|w| w.contains("alternate")));
    // A symbol naming no footprint is skipped unless one is given.
}

#[test]
fn a_missing_footprint_skips_the_symbol_with_the_reason() {
    let (_tmp, dir) = fixture("missing");
    let r = import(&dir.join("Fix.kicad_sym"), &[], &Options::default()).unwrap();
    assert!(r.parts.is_empty());
    assert!(r.skipped.iter().any(|(n, why)| n == "R" && why.contains("Fix:RES")), "{:?}", r.skipped);
}

/// A part alone on a board with an outline round it.
fn drc_alone(p: &Part) -> Vec<String> {
    let mut b = Board::default();
    let (lo, hi) = (pt(0, 0), pt(mm(400.0), mm(400.0)));
    let c = [lo, pt(hi.x, lo.y), hi, pt(lo.x, hi.y)];
    b.outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    b.components.push(pcb::Component { part: Default::default(), id: Id(1), origin: None, designator: "U1".into(), placement: BoardPlacement { at: pt(mm(200.0), mm(200.0)), rotation: 0.0, mirror: false }, footprint: p.footprint.clone(), params: vec![], unique_id: String::new(), locked: false }.into());
    coppercraft_drc::check(&b).into_iter().filter(|v| v.kind != coppercraft_drc::Kind::MaskSliver).map(|v| format!("{}: {}", p.id, v.message)).collect()
}

const KICAD: &str = "/Applications/KiCad/KiCad.app/Contents/SharedSupport";

/// KiCad's own libraries, when installed: Device:R, LM358 and SOIC-8 come through and pass DRC alone.
#[test]
fn kicad_standard_libraries_import() {
    let root = Path::new(KICAD);
    if !root.exists() {
        coppercraft_skips::skip("kicad_standard_libraries_import", "KiCad's installed libraries");
        return;
    }
    let (fps, syms) = (root.join("footprints"), root.join("symbols"));
    let mut failures = vec![];
    let cases = [
        ("Device", "R", "Resistor_SMD", "R_0603_1608Metric"),
        ("Device", "C", "Capacitor_SMD", "C_0603_1608Metric"),
        ("Amplifier_Operational", "LM358", "Package_SO", "SOIC-8_3.9x4.9mm_P1.27mm"),
    ];
    for (lib, sym, fplib, fpname) in cases {
        let opts = Options { only: vec![sym.into()], footprint: Some(format!("{fplib}:{fpname}")) };
        let r = import(&syms.join(format!("{lib}.kicad_sym")), &[fps.join(format!("{fplib}.pretty"))], &opts).unwrap();
        let Some(p) = r.parts.first() else {
            failures.push(format!("{lib}:{sym} skipped: {:?}", r.skipped));
            continue;
        };
        let p = &p.part;
        assert_eq!(p.trust(), Trust::Unverified);
        assert!(p.source.contains(&format!("{lib}:{sym}")));
        assert!(p.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Track { layer, .. } if *layer == Layer::COURTYARD)), "{} has no courtyard", p.id);
        failures.extend(drc_alone(p));
        if sym == "LM358" {
            assert_eq!(p.units.len(), 3, "LM358 is two op-amps and a supply unit");
            assert_eq!(p.symbol.pins.len() + p.units[1].pins.len() + p.units[2].pins.len() >= 8, true);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every footprint in a few stock folders parses, and each one alone on a board passes DRC (counts only).
#[test]
fn kicad_footprint_folders_pass_drc_alone() {
    let root = Path::new(KICAD).join("footprints");
    if !root.exists() {
        coppercraft_skips::skip("kicad_footprint_folders_pass_drc_alone", "KiCad's installed libraries");
        return;
    }
    let (mut n, mut bad) = (0, vec![]);
    for dir in ["Package_SO.pretty", "Resistor_SMD.pretty", "Capacitor_SMD.pretty", "Connector_PinHeader_2.54mm.pretty"] {
        let mut files: Vec<_> = std::fs::read_dir(root.join(dir)).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "kicad_mod")).collect();
        files.sort();
        for f in files {
            let parsed = parse_footprint(&std::fs::read_to_string(&f).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
            let part = Part { id: f.file_stem().unwrap().to_string_lossy().into(), footprint: parsed.footprint, ..Part::default() };
            n += 1;
            let v = drc_alone(&part);
            if !v.is_empty() {
                // Thermal-via footprints use 0.2 mm drills, below the default 0.3 mm HoleSize rule: a true finding.
                if !part.id.contains("ThermalVias") {
                    bad.push(format!("{}: {}", part.id, v[0]));
                }
            }
        }
    }
    println!("{n} footprints, {} fail DRC alone", bad.len());
    assert!(bad.is_empty(), "{} of {n} fail DRC alone, e.g. {:?}", bad.len(), bad.iter().take(10).collect::<Vec<_>>());
}

/// Whole stock symbol libraries convert (counts only): every symbol is imported or skipped with a reason.
#[test]
fn kicad_symbol_libraries_convert() {
    let root = Path::new(KICAD).join("symbols");
    if !root.exists() {
        coppercraft_skips::skip("kicad_symbol_libraries_convert", "KiCad's installed libraries");
        return;
    }
    for lib in ["Device", "Amplifier_Operational", "MCU_Microchip_ATmega", "Connector_Generic", "Regulator_Linear", "74xx"] {
        let (ok, skipped) = parse_symbols(&std::fs::read_to_string(root.join(format!("{lib}.kicad_sym"))).unwrap(), lib).unwrap();
        println!("{lib}: {} converted, {} skipped", ok.len(), skipped.len());
        assert!(ok.len() > 10 && ok.iter().all(|(i, _)| !i.part.symbol.pins.is_empty()));
        let multi = ok.iter().filter(|(i, _)| i.part.units.len() > 1).count();
        println!("  {multi} multi-unit");
    }
}

#[test]
fn kicad_fill_types_map_to_our_body_fill() {
    let sym = r##"(kicad_symbol_lib (version 20241209)
  (symbol "F" (property "Reference" "U") (property "Value" "F") (property "Footprint" "Fix:RES")
    (symbol "F_0_1"
      (rectangle (start -5 -5) (end 5 5) (stroke (width 0.254) (type default)) (fill (type background)))
      (rectangle (start 6 -1) (end 8 1) (stroke (width 0.254) (type default)) (fill (type outline)))
      (polyline (pts (xy 0 0) (xy 1 0.5) (xy 1 -0.5) (xy 0 0)) (stroke (width 0) (type default)) (fill (type outline)))
      (polyline (pts (xy -4 -4) (xy 4 -4) (xy 0 4) (xy -4 -4)) (stroke (width 0) (type default)) (fill (type background)))
      (polyline (pts (xy -4 -4) (xy 4 -4) (xy 0 4) (xy -4 -4)) (stroke (width 0) (type default)) (fill (type none))))
    (symbol "F_1_1" (pin passive line (at 0 7 270) (length 1.27) (name "A" (effects)) (number "1" (effects))))))
"##;
    let (_tmp, dir) = fixture("fills");
    std::fs::write(dir.join("Fix.kicad_sym"), sym).unwrap();
    let r = import(&dir.join("Fix.kicad_sym"), &[dir.join("Fix.pretty")], &Options::default()).unwrap();
    let shapes = &r.parts[0].part.symbol.shapes;
    let rects: Vec<bool> = shapes.iter().filter_map(|s| match s { coppercraft_model::sch::Shape::Rect { filled, .. } => Some(*filled), _ => None }).collect();
    // The big background body is the standard (pale) fill, which our rectangle draws when not `filled`; a 2 mm outline square is solid.
    assert_eq!(rects, vec![false, true]);
    let polys: Vec<bool> = shapes.iter().filter_map(|s| match s { coppercraft_model::sch::Shape::Polygon { filled, .. } => Some(*filled), _ => None }).collect();
    // The small outline arrowhead is solid; background and none triangles are only outlined (the body fill shows through).
    assert_eq!(polys, vec![true, false]);
    assert_eq!(shapes.iter().filter(|s| matches!(s, coppercraft_model::sch::Shape::Polyline { .. })).count(), 1);
}

#[test]
fn kicad_power_out_is_a_power_output() {
    assert_eq!(super::pin_type("power_out"), PinType::PowerOutput);
    assert_eq!(super::pin_type("power_in"), PinType::Power);
}

/// A MOSFET as KiCad draws one: the drain's extra pads are hidden pins stacked on the visible one.
const STACKED: &str = r#"(kicad_symbol_lib (version 20241209) (generator "x")
  (symbol "Q" (property "Reference" "Q") (property "Value" "Q")
    (symbol "Q_1_1"
      (pin passive line (at 0 5.08 270) (length 2.54) (name "D") (number "1"))
      (pin passive line (at 0 5.08 270) (length 2.54) (hide yes) (name "D") (number "2"))
      (pin passive line (at 0 5.08 270) (length 2.54) (hide yes) (name "D") (number "5"))
      (pin passive line (at 0 -5.08 90) (length 2.54) (name "S") (number "3"))
      (pin no_connect line (at -5.08 0 0) (length 2.54) (hide yes) (name "NC") (number "6"))
      (pin no_connect line (at -5.08 0 0) (length 2.54) (hide yes) (name "NC") (number "7"))
      (pin power_in line (at 5.08 0 180) (length 2.54) hide (name "VDD") (number "8")))))
"#;

#[test]
fn only_hidden_power_pins_join_by_name() {
    use coppercraft_model::sch::{Component, Item, Kind as S, Label, Sheet};
    let (parsed, _) = parse_symbols(STACKED, "Fix").unwrap();
    let symbol = parsed[0].0.part.symbol.clone();
    let mut sheet = Sheet { id: Id(1), name: "Main".into(), ..Default::default() };
    let mut add = |kind| {
        let id = Id(sheet.items.len() as u64 + 2);
        sheet.items.push(Item { id, origin: None, style: Default::default(), kind }.into());
    };
    for (designator, x) in [("Q1", 0.0), ("Q2", 50.8)] {
        add(S::Component(Component { designator: designator.into(), part: 1, part_count: 1, placement: coppercraft_model::geom::Placement { at: pt(mm(x), 0), rotation: 0.0, mirror: false }, symbol: symbol.clone(), lib_ref: "Q".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: designator.into(), shown: None, attrs: Default::default() }));
        // A labelled wire on the drain, and another over the unconnected pins.
        for (from, to, name) in [((x, 5.08), (x, 12.7), "DRAIN"), ((x - 5.08, 0.0), (x - 12.7, 0.0), "OTHER")] {
            let (a, b) = (pt(mm(from.0), mm(from.1)), pt(mm(to.0), mm(to.1)));
            add(S::Wire { points: vec![a, b], style: Default::default() });
            add(S::NetLabel(Label { at: b, text: format!("{name}_{designator}"), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
        }
    }
    let mut project = coppercraft_model::Project::new("stacked");
    project.sheets = vec![sheet.into()];
    let nets = coppercraft_connect::netlist(&project);
    let members = |d: &str, pin: &str| {
        let net = nets.nets.iter().find(|n| n.pins.iter().any(|p| p.designator == d && p.pin == pin));
        let mut v: Vec<String> = net.map_or_else(Vec::new, |n| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect());
        v.sort();
        v
    };
    assert_eq!(members("Q1", "1"), ["Q1.1", "Q1.2", "Q1.5"]);
    assert_eq!(members("Q2", "1"), ["Q2.1", "Q2.2", "Q2.5"]);
    for pin in ["6", "7"] {
        assert!(members("Q1", pin).len() <= 1, "no_connect pin {pin} joined {:?}", members("Q1", pin));
    }
    assert_eq!(members("Q1", "8"), ["Q1.8", "Q2.8"]);
    // Only the supply pin stays hidden; an unconnected pin is never drawn.
    let hidden: Vec<&str> = symbol.pins.iter().filter(|p| p.hidden).map(|p| p.number.as_str()).collect();
    assert_eq!(hidden, ["6", "7", "8"]);
}

fn pads(f: &Footprint) -> Vec<&Pad> {
    f.items.iter().filter_map(|i| match &i.kind { Kind::Pad(p) => Some(p), _ => None }).collect()
}

#[test]
fn a_slot_along_the_pads_y_turns_the_pad() {
    let text = r#"(footprint "SLOT"
      (pad "1" thru_hole oval (at 0 0) (size 1.0 2.1) (drill oval 0.6 1.7) (layers "*.Cu" "*.Mask"))
      (pad "2" thru_hole rect (at 3 0 90) (size 1.0 2.1) (drill oval 0.6 1.7) (layers "*.Cu" "*.Mask"))
      (pad "3" thru_hole custom (at 6 0) (size 1.0 2.1) (drill oval 0.6 1.7) (layers "*.Cu" "*.Mask")
        (options (anchor rect)) (primitives (gr_poly (pts (xy 0 0) (xy 2 0) (xy 2 1)) (width 0) (fill yes))))
      (pad "4" thru_hole oval (at 9 0) (size 2.1 1.0) (drill oval 1.7 0.6) (layers "*.Cu" "*.Mask")))"#;
    let f = parse_footprint(text).unwrap().footprint;
    let got: Vec<_> = pads(&f).iter().map(|p| (p.angle, p.size, p.hole.as_ref().map(|h| (h.diameter, h.slot)))).collect();
    let slot = Some((mm(0.6), Some(mm(1.7))));
    let size = pt(mm(2.1), mm(1.0));
    assert_eq!(got, [(90.0, size, slot), (180.0, size, slot), (90.0, size, slot), (0.0, size, slot)]);
    // The custom pad's own shapes do not turn with its anchor.
    assert!(f.items.iter().any(|i| matches!(&i.kind, Kind::Region { polygon, .. } if polygon.outline.contains(&pt(mm(8.0), 0)))));
    // Written back as a KiCad footprint it reads the same.
    let lm = crate::layers::LayerMap::new(&Board::default());
    let again = parse_footprint(&crate::pcb::footprint_file(&lm, &f, "SLOT", &Default::default(), &|_| Default::default()).to_text()).unwrap().footprint;
    let back: Vec<_> = pads(&again).iter().map(|p| (p.angle, p.size, p.hole.as_ref().map(|h| (h.diameter, h.slot)))).collect();
    assert_eq!(back, got);
}

/// Whether an SMD pad with this expansion gets no opening.
fn closed(size: Point, grow: Option<i64>) -> bool {
    grow.is_some_and(|g| size.x.min(size.y) + 2 * g <= 0)
}

#[test]
fn pad_layers_decide_copper_mask_and_paste() {
    let text = r#"(footprint "LAYERS"
      (pad "1" smd rect (at 0 0) (size 1 2) (layers "F.Cu" "F.Mask"))
      (pad "2" smd rect (at 3 0) (size 1 2) (layers "F.Cu" "F.Paste"))
      (pad "3" smd rect (at 6 0) (size 1 2) (layers "F.Cu" "F.Mask" "F.Paste"))
      (pad "4" smd rect (at 9 0) (size 1 2) (layers "B.Cu" "B.Mask" "B.Paste"))
      (pad "" smd rect (at 0 4) (size 1 2) (layers "F.Paste"))
      (pad "" smd circle (at 3 4) (size 1 1) (layers "F.Mask"))
      (pad "" smd roundrect (at 6 4) (size 1 2) (layers "B.Paste" "B.Mask")))"#;
    let p = parse_footprint(text).unwrap();
    let got: Vec<_> = pads(&p.footprint).iter().map(|d| (d.name.as_str(), d.layer, closed(d.size, d.expansion.mask), closed(d.size, d.expansion.paste))).collect();
    assert_eq!(got, [("1", Layer::Copper(0), false, true), ("2", Layer::Copper(0), true, false), ("3", Layer::Copper(0), false, false)]);
    let openings = |f: &Footprint| {
        let mut v: Vec<Layer> = f.items.iter().filter_map(|i| match &i.kind { Kind::Region { layer, .. } => Some(*layer), _ => None }).collect();
        v.sort_by_key(|l| format!("{l:?}"));
        v
    };
    let want = [Layer::BottomPaste, Layer::BottomSolder, Layer::TopPaste, Layer::TopSolder];
    assert_eq!(openings(&p.footprint), want);
    // A back pad would land on an inner layer of a four layer board, so it is left out and named.
    assert!(p.warnings.iter().any(|w| w.contains("pad 4") && w.contains("back")), "{:?}", p.warnings);
    let lm = crate::layers::LayerMap::new(&Board::default());
    let again = parse_footprint(&crate::pcb::footprint_file(&lm, &p.footprint, "LAYERS", &Default::default(), &|_| Default::default()).to_text()).unwrap().footprint;
    assert_eq!(openings(&again), want);
    assert_eq!(pads(&again).iter().map(|d| (closed(d.size, d.expansion.mask), closed(d.size, d.expansion.paste))).collect::<Vec<_>>(), [(false, true), (true, false), (false, false)]);
}

#[test]
fn what_a_custom_pad_loses_is_said() {
    let text = r#"(footprint "CUSTOM"
      (pad "1" smd custom (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (options (anchor rect))
        (primitives (gr_poly (pts (xy 0 0) (xy 2 0) (xy 2 1)) (width 0) (fill yes))
          (gr_arc (start 0 0) (mid 1 1) (end 2 0) (width 0.2)))))"#;
    let w = parse_footprint(text).unwrap().warnings;
    assert!(w.iter().any(|w| w.contains("pad 1") && w.contains("mask and paste") && w.contains("anchor")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("pad 1") && w.contains("gr_arc") && w.contains("dropped")), "{w:?}");
}

#[test]
fn custom_pad_unfilled_shapes_keep_their_strokes() {
    let text = r#"(footprint "PORT"
      (pad "1" smd custom (at 0 0) (size 0.3 0.3) (layers "F.Cu" "F.Mask") (options (anchor circle))
        (primitives
          (gr_circle (center 0 0) (end 0.662 0) (width 0.3) (fill no))
          (gr_rect (start 1 -0.5) (end 2 0.5) (width 0.1) (fill no)))))"#;
    let f = parse_footprint(text).unwrap().footprint;
    // A circle drawn as a ring is a stroke, not a disc that would fill the opening inside it.
    assert!(f.items.iter().any(|i| matches!(&i.kind,
        Kind::Arc { layer: Layer::Copper(0), arc, width }
        if *arc == Arc { centre: pt(0, 0), radius: mm(0.662), start: 0.0, sweep: 360.0 } && *width == mm(0.3))), "{:?}", f.items);
    // An unfilled rectangle keeps its four sides.
    let sides = f.items.iter().filter(|i| matches!(&i.kind, Kind::Track { layer: Layer::Copper(0), width, .. } if *width == mm(0.1))).count();
    assert_eq!(sides, 4, "{:?}", f.items);
    // Neither unfilled shape becomes a filled copper region.
    assert!(!f.items.iter().any(|i| matches!(&i.kind, Kind::Region { .. })), "{:?}", f.items);
}

#[test]
fn custom_pad_shapes_with_no_fill_and_no_width_stay_solid() {
    let text = r#"(footprint "OLD"
      (pad "1" smd custom (at 0 0) (size 0.3 0.3) (layers "F.Cu" "F.Mask") (options (anchor circle))
        (primitives
          (gr_circle (center 0 0) (end 0.5 0) (width 0))
          (gr_rect (start 1 -0.5) (end 2 0.5) (width 0)))))"#;
    let f = parse_footprint(text).unwrap().footprint;
    let solid = f.items.iter().filter(|i| matches!(&i.kind, Kind::Region { layer: Layer::Copper(0), .. })).count();
    assert_eq!(solid, 2, "{:?}", f.items);
}

#[test]
fn a_hole_without_a_mask_layer_gets_no_mask_opening() {
    let text = r#"(footprint "THERMAL"
      (pad "1" thru_hole circle (at 0 0) (size 0.5 0.5) (drill 0.2) (layers "*.Cu"))
      (pad "2" thru_hole circle (at 2 0) (size 0.5 0.5) (drill 0.2) (layers "*.Cu" "*.Mask"))
      (pad "3" thru_hole circle (at 4 0) (size 0.5 0.5) (drill 0.2) (layers "*.Cu" "F.Mask")))"#;
    let p = parse_footprint(text).unwrap();
    assert_eq!(pads(&p.footprint).iter().map(|d| closed(d.size, d.expansion.mask)).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(p.warnings.len(), 1, "{:?}", p.warnings);
    assert!(p.warnings[0].contains("pad 3") && p.warnings[0].contains("one side"), "{:?}", p.warnings);
}

#[test]
fn a_custom_opening_keeps_its_drawn_shape() {
    let text = r#"(footprint "OPENING"
      (pad "" smd custom (at 1 0) (size 0.15 0.15) (layers "F.Paste") (options (anchor circle))
        (primitives (gr_poly (pts (xy 0.2 -0.1) (xy 0 0.1) (xy -0.2 0.1) (xy -0.2 -0.1)) (width 0) (fill yes))
          (gr_arc (start 0 0) (mid 1 1) (end 2 0) (width 0.2)))))"#;
    let p = parse_footprint(text).unwrap();
    let corner = pt(mm(1.2), mm(0.1));
    assert!(p.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Region { layer: Layer::TopPaste, polygon, .. } if polygon.outline.contains(&corner))));
    assert!(!p.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Region { layer: Layer::Copper(_), .. } | Kind::Pad(_))));
    assert!(p.warnings.iter().any(|w| w.contains("gr_arc")), "{:?}", p.warnings);
}

#[test]
fn a_filled_circle_is_a_disc() {
    let text = r#"(footprint "DOT"
      (fp_circle (center 0 0) (end 0.5 0) (stroke (width 0) (type solid)) (fill yes) (layer "F.Paste"))
      (fp_circle (center 3 0) (end 3.5 0) (stroke (width 0.2) (type solid)) (fill yes) (layer "F.Mask"))
      (fp_circle (center 6 0) (end 6.5 0) (stroke (width 0.1) (type solid)) (fill no) (layer "F.SilkS")))"#;
    let f = parse_footprint(text).unwrap().footprint;
    let discs: Vec<(Layer, i64)> = f.items.iter().filter_map(|i| match &i.kind {
        Kind::Region { layer, polygon, .. } => Some((*layer, polygon.outline.iter().map(|q| q.x).max().unwrap() - polygon.outline.iter().map(|q| q.x).min().unwrap())),
        _ => None,
    }).collect();
    assert_eq!(discs, [(Layer::TopPaste, mm(1.0)), (Layer::TopSolder, mm(1.2))]);
    assert_eq!(f.items.iter().filter(|i| matches!(i.kind, Kind::Arc { .. })).count(), 1);
}

/// The footprint's own mask and paste margins reach the pads that set none; what has no
/// equivalent is said.
#[test]
fn footprint_margins_reach_its_pads() {
    let text = r#"(footprint "MARGINS" (solder_mask_margin 0.1) (solder_paste_margin -0.05) (solder_paste_margin_ratio -0.1) (clearance 0.3)
      (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste"))
      (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (solder_mask_margin 0.2) (solder_paste_margin_ratio -0.2)))"#;
    let p = parse_footprint(text).unwrap();
    let got: Vec<(Option<i64>, Option<i64>)> = pads(&p.footprint).iter().map(|p| (p.expansion.mask, p.expansion.paste)).collect();
    assert_eq!(got, [(Some(mm(0.1)), Some(mm(-0.05))), (Some(mm(0.2)), Some(mm(-0.05)))]);
    for what in ["footprint's paste margin as a ratio (-10%)", "footprint's own clearance (0.3 mm)", "pad 2 has a paste margin as a ratio"] {
        assert!(p.warnings.iter().any(|w| w.contains(what)), "nothing said about {what}: {:?}", p.warnings);
    }
    // A footprint with no margins says nothing and leaves its pads to the board's rules.
    let p = parse_footprint(r#"(footprint "PLAIN" (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste")))"#).unwrap();
    assert!(pads(&p.footprint)[0].expansion.is_empty() && p.warnings.is_empty(), "{:?}", p.warnings);
}

/// Rule areas become keepouts and pour cutouts; the ones that cannot be kept are named.
#[test]
fn footprint_rule_areas_become_keepouts_and_cutouts() {
    let zone = |layers: &str, tracks: &str, vias: &str, pour: &str| {
        format!(r#"(zone (net 0) (net_name "") {layers} (hatch edge 0.5)
          (keepout (tracks {tracks}) (vias {vias}) (pads {vias}) (copperpour {pour}) (footprints allowed))
          (polygon (pts (xy 0 0) (xy 2 0) (xy 2 1) (xy 0 1))))"#)
    };
    let text = format!(
        "(footprint \"AREAS\" {} {} {} {} {} (zone (net 1) (net_name \"GND\") (layer \"F.Cu\") (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1)))))",
        zone(r#"(layers "*.Cu")"#, "not_allowed", "not_allowed", "not_allowed"),
        zone(r#"(layer "F.Cu")"#, "allowed", "allowed", "not_allowed"),
        zone(r#"(layers "F.Cu" "B.Cu")"#, "not_allowed", "allowed", "allowed"),
        zone(r#"(layer "B.Cu")"#, "not_allowed", "not_allowed", "not_allowed"),
        zone(r#"(layer "F.Cu")"#, "allowed", "not_allowed", "allowed"),
    );
    let p = parse_footprint(&text).unwrap();
    let areas: Vec<(Layer, RegionKind)> = p.footprint.items.iter().filter_map(|i| match &i.kind {
        Kind::Region { layer, kind, polygon } => {
            // KiCad is Y down.
            assert!(polygon.outline.contains(&pt(mm(2.0), mm(-1.0))), "{:?}", polygon.outline);
            Some((*layer, *kind))
        }
        _ => None,
    }).collect();
    assert_eq!(areas, [(Layer::KeepOut, RegionKind::KeepOut), (Layer::Copper(0), RegionKind::Cutout), (Layer::KeepOut, RegionKind::KeepOut)]);
    for what in ["keeps out tracks was imported as a keepout for all copper", "not on the front copper was dropped", "keeps out only vias, pads or footprints was dropped", "a copper zone in the footprint was dropped"] {
        assert_eq!(p.warnings.iter().filter(|w| w.contains(what)).count(), 1, "{what}: {:?}", p.warnings);
    }
    assert_eq!(p.warnings.len(), 4, "{:?}", p.warnings);
}

/// A through-hole custom pad is its anchor plus drawn copper on every layer the pad is on.
#[test]
fn a_through_hole_custom_pads_shapes_are_on_every_copper_layer() {
    let pad = |layers: &str| format!(r#"(footprint "TAB"
      (pad "1" thru_hole custom (at 0 0) (size 1 1) (drill 0.6) (layers {layers} "*.Mask") (options (anchor circle))
        (primitives (gr_poly (pts (xy 0 0) (xy 2 0) (xy 2 1)) (width 0) (fill yes)) (gr_line (start 0 0) (end -2 0) (width 0.3)))))"#);
    let added = |f: &Footprint| -> Vec<Layer> { f.items.iter().filter_map(|i| match &i.kind { Kind::Region { layer, .. } | Kind::Track { layer, .. } => Some(*layer), _ => None }).filter(|l| l.is_copper()).collect() };
    let p = parse_footprint(&pad("\"*.Cu\"")).unwrap();
    assert_eq!(added(&p.footprint), [Layer::MultiLayer; 2]);
    assert!(!p.warnings.iter().any(|w| w.contains("every copper layer")), "{:?}", p.warnings);
    // KiCad has no all-layers graphic: written back, each shape is on each copper layer, as a
    // further shape of the pad it touches.
    let lm = crate::layers::LayerMap::new(&Board::default());
    let text = crate::pcb::footprint_file(&lm, &p.footprint, "TAB", &Default::default(), &|_| Default::default()).to_text();
    for l in ["F.Cu", "B.Cu"] {
        assert_eq!(text.matches(&format!("(layers \"{l}\")")).count(), 2, "{text}");
    }
    // Copper on the front alone stays there; the outer two layers have no name here but every layer.
    assert_eq!(added(&parse_footprint(&pad("\"F.Cu\"")).unwrap().footprint), [Layer::Copper(0); 2]);
    let outer = parse_footprint(&pad("\"F&B.Cu\"")).unwrap();
    assert_eq!(added(&outer.footprint), [Layer::MultiLayer; 2]);
    assert!(outer.warnings.iter().any(|w| w.contains("pad 1") && w.contains("every copper layer")), "{:?}", outer.warnings);
}

#[test]
fn a_library_file_with_an_absurd_number_is_refused_by_name() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (land, symbols) = (dir.join("R.kicad_mod"), dir.join("L.kicad_sym"));
    std::fs::write(&land, "(footprint \"R\" (layer \"F.Cu\") (tedit 5E300123)\n (pad \"1\" smd rect (at -9e18 0) (size 1 1) (layers \"F.Cu\")))").unwrap();
    std::fs::write(&symbols, "(kicad_symbol_lib (version 20231120)\n (symbol \"R\" (symbol \"R_1_1\" (pin passive line (at inf 0 0) (length 1) (name \"~\") (number \"1\")))))").unwrap();
    let e = read_footprint(&land).err().unwrap();
    assert!(e.contains("R.kicad_mod: ") && e.contains("line 2") && e.contains("-9e18"), "{e}");
    let e = pair(&symbols, "R", &land).unwrap_err();
    assert!(e.contains("L.kicad_sym: ") && e.contains("line 2") && e.contains("inf"), "{e}");
}

#[test]
fn folders_and_non_utf8_library_files_are_refused_in_plain_words() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let sym = dir.join("L.kicad_sym");
    std::fs::create_dir(&sym).unwrap();
    let e = import(&sym, &[], &Options::default()).unwrap_err();
    assert!(e.contains("L.kicad_sym") && e.contains("folder") && e.contains("move"), "{e}");
    std::fs::remove_dir(&sym).unwrap();
    std::fs::write(&sym, [0xffu8, 0x00]).unwrap();
    let e = import(&sym, &[], &Options::default()).unwrap_err();
    assert!(e.contains("L.kicad_sym") && e.contains("UTF-8") && e.contains("backup"), "{e}");
    let fp = dir.join("R.kicad_mod");
    std::fs::create_dir(&fp).unwrap();
    let e = read_footprint(&fp).err().unwrap();
    assert!(e.contains("R.kicad_mod") && e.contains("folder"), "{e}");
    std::fs::remove_dir(&fp).unwrap();
    std::fs::write(&fp, [0xffu8, 0x00]).unwrap();
    let e = read_footprint(&fp).err().unwrap();
    assert!(e.contains("R.kicad_mod") && e.contains("UTF-8"), "{e}");
}

#[test]
fn libraries_from_kicad_7_are_still_read() {
    let (symbols, _) = parse_symbols(r#"(kicad_symbol_lib (version 20220914) (symbol "R" (symbol "R_1_1" (pin passive line (at 0 0 0) (length 2.54) (name "A") (number "1")))))"#, "L").unwrap();
    assert_eq!(symbols.len(), 1);
    assert!(parse_footprint(r#"(footprint "R" (version 20221018) (layer "F.Cu") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))"#).is_ok());
}
