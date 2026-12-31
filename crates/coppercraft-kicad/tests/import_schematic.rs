//! KiCad schematics read by us, with the nets KiCad itself finds in the same files.

mod common;
#[path = "common/page.rs"]
mod page;
#[path = "common/nets.rs"]
mod nets;

use common::*;
use coppercraft_kicad::project::Imported;
use coppercraft_model::geom::{Point, mm, pt};
use coppercraft_model::sch::{Component, Justify, Kind, PartType, Shape};
use coppercraft_model::variant::PartRef;
use nets::{apart, kicad_nets, our_nets};
use page::{Page, pin, power, symbol};
use coppercraft_kicad::project::import_project;
use std::path::{Path, PathBuf};

fn sheet_point(x: f64, y: f64) -> Point {
    let grid = 2_540_000;
    let flip = (mm(210.0) + grid / 2) / grid * grid;
    pt(mm(x), flip - mm(y))
}

fn library() -> Vec<String> {
    vec![
        symbol("R", "", &[(0, pin("passive", 0.0, "~", "1", "") + &pin("passive", 4.0, "~", "2", ""))]),
        symbol("TWO", "", &[
            (1, pin("input", 0.0, "IN", "1", "") + &pin("output", 4.0, "OUT", "2", "(alternate \"TX\" bidirectional line)")),
            (2, pin("input", 0.0, "IN", "3", "") + &pin("no_connect", 4.0, "NC", "4", "")),
            (0, pin("power_in", 6.0, "VDD", "[5-6,EP]", "") + &pin("power_in", 8.0, "HID", "8", "(hide yes)")),
        ]),
        power("VCC", ""),
        power("LOC", " local"),
    ]
}

/// A project with one of most things: two uses of a sheet, one inside another, buses, two-unit
/// parts, power symbols, parts that are not fitted and a variant.
fn everything(dir: &Path) -> PathBuf {
    let (mut top, mut ch, mut deep) = (Page::new(), Page::new(), Page::new());
    let a = top.sheet("One", "sub/ch.kicad_sch", (30.0, 10.0), "", &["IN", "D[0..1]", "USB{DP DM}"]);
    let b = top.sheet("Two", "sub/ch.kicad_sch", (30.0, 20.0), "(dnp yes)", &["IN", "D[0..1]", "USB{DP DM}"]);
    let c = ch.sheet("Deep", "deep.kicad_sch", (30.0, 10.0), "", &["X"]);
    let root = format!("/{}", top.id);
    let (one, two) = (format!("{root}/{a}"), format!("{root}/{b}"));
    let (one_deep, two_deep) = (format!("{one}/{c}"), format!("{two}/{c}"));
    let r = |p: &mut Page, at, more: &str, uses: &[(&str, &str, &str)]| {
        p.part("R", at, 1, more, uses);
    };

    // A value of a part and its variant; a part that is never fitted; one that is not in the BOM.
    let value = "(property \"Value\" \"10k\" (at 0 0 0) (effects (font (size 1.27 1.27)))) (property \"MPN\" \"RC-${VALUE}\" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))";
    r(&mut top, (10.0, 5.0), value, &[(&root, "R1", "(variant (name \"Lite\") (field (name \"Value\") (value \"47k\")))")]);
    r(&mut top, (14.0, 5.0), "(dnp yes)", &[(&root, "R2", "(variant (name \"Lite\") (dnp no))")]);
    r(&mut top, (18.0, 5.0), "(in_bom no)", &[(&root, "R3", "(variant (name \"Lite\") (dnp yes))")]);
    // The buses of the two uses, joined place by place under other names.
    top.wire((26.0, 11.0), (30.0, 11.0)).label("label", "GO/1", (26.0, 11.0), 0);
    top.wire((26.0, 21.0), (30.0, 21.0)).label("global_label", "Go/1", (26.0, 21.0), 180);
    top.line("bus", (26.0, 12.0), (30.0, 12.0)).label("label", "E[4..5]", (26.0, 12.0), 0);
    top.line("bus", (26.0, 23.0), (30.0, 23.0)).label("label", "V{PAIR}", (26.0, 23.0), 0);
    top.line("bus", (26.0, 13.0), (30.0, 13.0));
    r(&mut top, (6.0, 12.0), "", &[(&root, "R4", "")]);
    top.label("label", "E5", (6.0, 12.0), 0);
    r(&mut top, (6.0, 14.0), "", &[(&root, "R5", "")]);
    top.label("label", "V.DM", (6.0, 14.0), 0);
    // A part of two units and its shared supply pins; VCC is on every sheet and LOC on this one.
    top.part("TWO", (6.0, 30.0), 1, &format!("(pin \"2\" (uuid \"{}\") (alternate \"TX\"))", page::uuid()), &[(&root, "U1", "")]);
    top.part("TWO", (20.0, 30.0), 2, "", &[(&root, "U1", "")]);
    top.part("VCC", (12.0, 30.0), 1, "", &[(&root, "#PWR01", "")]).part("VCC", (26.0, 30.0), 1, "", &[(&root, "#PWR02", "")]);
    top.wire((24.0, 30.0), (24.0, 33.0));
    top.part("LOC", (6.0, 30.0), 1, "", &[(&root, "#PWR03", "")]).part("LOC", (20.0, 30.0), 1, "", &[(&root, "#PWR04", "")]);
    top.add(&format!("(no_connect (at 25.4 76.2) (uuid \"{}\"))", page::uuid()));
    // Only drawn.
    top.add(&format!("(text \"several\\nlines\" (exclude_from_sim no) (at 20 100 0) (effects (font (size 2.54 2.54)) (justify left bottom)) (uuid \"{}\"))", page::uuid()));
    top.add(&format!("(text \"Up ${{SHEETNAME}}\" (exclude_from_sim no) (at 20 120 90) {} (uuid \"{}\"))", page::FONT, page::uuid()));
    top.add(&format!("(text_box \"boxed\" (exclude_from_sim no) (at 40 100 0) (size 20 10) (margins 1 1 1 1) (stroke (width 0) (type solid)) (fill (type none)) {} (uuid \"{}\"))", page::FONT, page::uuid()));
    top.add(&format!("(rule_area (polyline (pts (xy 40 120) (xy 60 120) (xy 60 130) (xy 40 120)) (stroke (width 0) (type dash)) (fill (type none)) (uuid \"{}\")))", page::uuid()));
    top.add(&format!("(arc (start 80 100) (mid 85 95) (end 90 100) (stroke (width 0.5) (type dot)) (fill (type none)) (uuid \"{}\"))", page::uuid()));
    top.add(&format!("(global_label \"FAST\" (shape output) (at 5.08 40.64 0) {} (uuid \"{}\") (property \"Netclass\" \"Quick\" (at 0 0 0) {}))", page::FONT, page::uuid(), page::FONT));
    r(&mut top, (2.0, 16.0), "", &[(&root, "R6", "")]);

    r(&mut ch, (10.0, 10.0), "", &[(&one, "R10", ""), (&two, "R20", "")]);
    r(&mut ch, (10.0, 12.0), "", &[(&one, "R11", ""), (&two, "R21", "")]);
    r(&mut ch, (10.0, 14.0), "", &[(&one, "R12", ""), (&two, "R22", "")]);
    ch.label("hierarchical_label", "IN", (10.0, 10.0), 180).label("label", "D1", (10.0, 12.0), 0).label("label", "USB.DM", (10.0, 14.0), 0);
    ch.line("bus", (4.0, 20.0), (8.0, 20.0)).label("hierarchical_label", "D[0..1]", (4.0, 20.0), 180);
    ch.line("bus", (4.0, 22.0), (8.0, 22.0)).label("hierarchical_label", "USB{DP DM}", (4.0, 22.0), 180);
    ch.wire((26.0, 11.0), (30.0, 11.0));
    r(&mut ch, (22.0, 11.0), "", &[(&one, "R13", ""), (&two, "R23", "")]);
    r(&mut deep, (10.0, 10.0), "", &[(&one_deep, "R14", ""), (&two_deep, "R24", "")]);
    deep.label("hierarchical_label", "X", (10.0, 10.0), 180).part("VCC", (14.0, 10.0), 1, "", &[(&one_deep, "#PWR05", ""), (&two_deep, "#PWR06", "")]);

    std::fs::create_dir_all(dir.join("sub")).unwrap();
    top.save(&dir.join("p.kicad_sch"), &library());
    ch.save(&dir.join("sub/ch.kicad_sch"), &library());
    deep.save(&dir.join("sub/deep.kicad_sch"), &library());
    let pro = dir.join("p.kicad_pro");
    std::fs::write(&pro, "{\"schematic\": {\"bus_aliases\": {\"PAIR\": [\"DP\", \"DM\"]}, \"variants\": [{\"name\": \"Lite\"}]}}").unwrap();
    pro
}

fn part<'a>(got: &'a Imported, name: &str) -> &'a Component {
    got.project.sheets.iter().flat_map(|s| s.items.iter()).find_map(|i| if let Kind::Component(c) = &i.kind { Some(c).filter(|c| c.designator == name) } else { None }).unwrap_or_else(|| panic!("no {name}"))
}

/// A placed symbol with its designator and unit for each use of its sheet.
fn part_units(p: &mut Page, lib: &str, at: (f64, f64), uses: &[(&str, &str, u32)]) {
    let (x, y) = ((at.0 * 254.0).round() / 100.0, (at.1 * 254.0).round() / 100.0);
    let paths: String = uses.iter().map(|(path, name, unit)| format!("(path \"{path}\" (reference \"{name}\") (unit {unit}))")).collect();
    let fields: String = [("Reference", uses[0].1), ("Value", lib)].iter().map(|(n, v)| format!("(property \"{n}\" \"{v}\" (at {x} {y} 0) {})", page::FONT)).collect();
    p.add(&format!("(symbol (lib_id \"T:{lib}\") (at {x} {y} 0) (unit {}) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid \"{}\") {fields} (instances (project \"p\" {paths})))", uses[0].2, page::uuid()));
}

#[test]
fn a_schematic_of_everything_is_read() {
    let dir = temp_dir("everything");
    let got = import_project(&everything(&dir)).unwrap();
    let p = &got.project;
    assert_eq!(p.sheets.iter().map(|s| s.file.as_str()).collect::<Vec<_>>(), ["p.kicad_sch", "ch.kicad_sch", "deep.kicad_sch"]);

    let r1 = part(&got, "R1");
    let param = |c: &Component, n: &str| coppercraft_model::param(&c.params, n).unwrap_or("").to_string();
    assert_eq!((param(r1, "Value"), param(r1, "MPN")), ("10k".into(), "RC-10k".into()));
    let shown: Vec<&str> = r1.shown.iter().flatten().map(|s| s.name.as_str()).collect();
    assert_eq!(shown, ["Designator", "Value"]);
    assert_eq!(part(&got, "R3").attrs.kind, PartType::StandardNoBom);
    let u1 = part(&got, "U1");
    assert_eq!((u1.part, u1.part_count), (1, 2));
    assert_eq!(u1.symbol.pins.iter().map(|p| p.number.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5", "6", "EP", "8"]);
    assert_eq!(u1.symbol.pins[1].name, "TX");

    let names = |v: &str| {
        let v = p.variants.iter().find(|x| x.name == v).unwrap();
        let mut out: Vec<String> = v.not_fitted.iter().map(|r| if let PartRef::Legacy(d) = r { d.clone() } else { panic!("{r:?}") }).collect();
        out.sort();
        out.join(" ")
    };
    assert_eq!(names("KiCad"), "R2 R20 R21 R22 R23 R24");
    assert_eq!(names("Lite"), "R20 R21 R22 R23 R24 R3");
    assert_eq!(p.variants.iter().find(|v| v.name == "Lite").unwrap().overrides.iter().map(|o| o.1.value.as_str()).collect::<Vec<_>>(), ["47k"]);

    let kinds = |k: fn(&Kind) -> bool| p.sheets[0].items.iter().filter(|i| k(&i.kind)).count();
    assert_eq!(kinds(|k| matches!(k, Kind::TextFrame(_))), 2);
    assert_eq!(kinds(|k| matches!(k, Kind::Text(t) if t.text == "Up Root" && t.angle == 90.0)), 1);
    assert_eq!(kinds(|k| matches!(k, Kind::Blanket(_))), 1);
    assert_eq!(kinds(|k| matches!(k, Kind::ParameterSet(s) if s.params[0].value == "Quick")), 1);
    assert_eq!(kinds(|k| matches!(k, Kind::Shape(_))), 1);

    let ours = our_nets(&got.project);
    let on = |d: &str, pin: &str| ours.iter().find(|n| n.1.contains(&(d.into(), pin.into()))).unwrap_or_else(|| panic!("no {d}.{pin}")).0.as_str();
    assert_eq!([on("R10", "1"), on("R20", "1"), on("R11", "1"), on("R4", "1"), on("R22", "1"), on("R5", "1")], ["/GO/1", "Go/1", "/E5", "/E5", "/V.DM", "/V.DM"]);
    assert_eq!([on("U1", "EP"), on("U1", "8"), on("R24", "2"), on("U1", "1"), on("U1", "4")], ["VCC", "HID", "VCC", "/LOC", "unconnected-(U1B-NC-Pad4)"]);

    let told = |what: &str| got.warnings.iter().any(|w| w.contains(what));
    assert!(told("there is no board p.kicad_pcb"), "{:?}", got.warnings);
    assert!(told("a power symbol that names a net on its own sheet only is a net label here (LOC and 1 more)"), "{:?}", got.warnings);
    assert_eq!(got.warnings.len(), 2, "{:?}", got.warnings);

    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("a_schematic_of_everything_is_read", "kicad-cli");
        return;
    };
    let (pins, names) = apart(&kicad_nets(&cli, &dir.join("p.kicad_sch"), &dir.join("k.net")), &ours);
    assert!(pins.is_empty() && names.is_empty(), "{pins:#?} {names:#?}");
}

#[test]
fn a_joint_only_we_make_is_told() {
    let dir = temp_dir("joint");
    let mut top = Page::new();
    let root = format!("/{}", top.id);
    top.part("R", (10.0, 10.0), 1, "", &[(&root, "R1", "")]).part("R", (10.0, 20.0), 1, "", &[(&root, "R2", "")]);
    top.wire((14.0, 10.0), (20.0, 10.0)).wire((14.0, 20.0), (17.0, 20.0)).wire((17.0, 20.0), (17.0, 10.0));
    top.save(&dir.join("p.kicad_sch"), &library());
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    assert!(got.warnings.iter().any(|w| w.contains("without a junction") && w.contains("43.18 mm, 25.4 mm")), "{:?}", got.warnings);
}

#[test]
fn a_sheet_outside_the_project_keeps_only_its_name() {
    let dir = temp_dir("outside");
    let home = dir.join("design");
    for d in [&home, &dir.join("shared")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (mut top, mut sub) = (Page::new(), Page::new());
    top.sheet("Sub", "../shared/sub.kicad_sch", (10.0, 10.0), "", &[]);
    top.sheet("Own", "sub.kicad_sch", (20.0, 10.0), "", &[]);
    top.save(&home.join("p.kicad_sch"), &[]);
    sub.wire((10.0, 10.0), (20.0, 10.0)).save(&dir.join("shared/sub.kicad_sch"), &[]);
    sub.save(&home.join("sub.kicad_sch"), &[]);
    let got = import_project(&home.join("p.kicad_sch")).unwrap();
    let from: std::collections::BTreeSet<&str> = got.project.sheets.iter().flat_map(|s| &s.items).filter_map(|i| i.origin.as_ref()).map(|o| o.file.as_str()).collect();
    assert_eq!(from.into_iter().collect::<Vec<_>>(), ["p.kicad_sch", "sub 2.kicad_sch", "sub.kicad_sch"]);
}

#[test]
fn cells_not_covered_by_another_become_frames() {
    let dir = temp_dir("table");
    let mut top = Page::new();
    let cell = |text: &str, at: (f64, f64), size: (f64, f64), span: (u32, u32)| format!(
        "(table_cell \"{text}\" (exclude_from_sim no) (at {} {} 0) (size {} {}) (margins 1 1 1 1) (span {} {}) (fill (type none)) {} (uuid \"{}\"))",
        at.0, at.1, size.0, size.1, span.0, span.1, page::FONT, page::uuid()
    );
    top.add(&format!(
        "(table (column_count 2) (border (external yes) (header yes) (stroke (width 0) (type solid))) (separators (rows yes) (cols yes) (stroke (width 0) (type solid))) (column_widths 20 30) (row_heights 5 5) (cells {} {} {} {}))",
        cell("A", (10.0, 10.0), (20.0, 10.0), (1, 2)),
        cell("B", (30.0, 10.0), (30.0, 5.0), (1, 1)),
        cell("", (10.0, 15.0), (20.0, 5.0), (0, 0)),
        cell("D", (30.0, 15.0), (30.0, 5.0), (1, 1)),
    ));
    let path = dir.join("p.kicad_sch");
    top.save(&path, &[]);
    // A page 40 mm high, rounded up to KiCad's 2.54 mm grid.
    let text = std::fs::read_to_string(&path).unwrap().replace("(paper \"A4\")", "(paper \"User\" 50 40)");
    std::fs::write(&path, text).unwrap();
    let got = import_project(&path).unwrap();
    let flip = mm(40.64);
    let at = |x: f64, y: f64| pt(mm(x), flip - mm(y));
    let frames: Vec<_> = got.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
        Kind::TextFrame(f) => Some((f.text.clone(), f.a, f.b)),
        _ => None,
    }).collect();
    assert_eq!(frames, vec![
        ("A".into(), at(10.0, 10.0), at(30.0, 20.0)),
        ("B".into(), at(30.0, 10.0), at(60.0, 15.0)),
        ("D".into(), at(30.0, 15.0), at(60.0, 20.0)),
    ]);
    assert!(!got.warnings.iter().any(|w| w.contains("a table is left out")), "{:?}", got.warnings);
}

#[test]
fn a_text_box_in_a_symbol_becomes_its_box_and_text() {
    let dir = temp_dir("symbol-box");
    let mut top = Page::new();
    let root = format!("/{}", top.id);
    top.part("BOX", (10.0, 10.0), 1, "", &[(&root, "U1", "")]);
    top.part("BOX", (30.0, 10.0), 2, "", &[(&root, "U2", "")]);
    let boxed = "(text_box \"Box\" (at 5 5 0) (size 4 -3) (margins 1 1 1 1) (stroke (width 0.254) (type default) (color 255 0 0 1)) (fill (type none)) (effects (font (size 1.27 1.27) (color 0 0 255 1)) (justify left top)))";
    let lib = symbol("BOX", "", &[(1, boxed.to_string() + &pin("passive", 0.0, "~", "1", "")), (2, pin("passive", 0.0, "~", "2", ""))]);
    top.save(&dir.join("p.kicad_sch"), &[lib]);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    let u1 = part(&got, "U1");
    let shapes = &u1.symbol.shapes;
    assert_eq!(shapes.len(), 2, "{shapes:?}");
    let Shape::Rect { a, b, width, filled } = &shapes[0] else { panic!("no rectangle: {shapes:?}") };
    assert_eq!((*a, *b, *width, *filled), (pt(mm(5.0), mm(5.0)), pt(mm(9.0), mm(2.0)), mm(0.254), false));
    let Shape::Text(t) = &shapes[1] else { panic!("no text: {shapes:?}") };
    assert_eq!((t.text.as_str(), t.at, t.justify, t.angle), ("Box", pt(mm(6.0), mm(4.0)), Justify::TopLeft, 0.0));
    assert_eq!(u1.symbol.styles.len(), shapes.len());
    assert_eq!((u1.symbol.styles[0].color, u1.symbol.styles[1].color), (Some(0xFF_0000), Some(0x00_00FF)));
    assert!(part(&got, "U2").symbol.shapes.is_empty(), "{:?}", part(&got, "U2").symbol.shapes);
    assert!(!got.warnings.iter().any(|w| w.contains("a text box in a symbol is left out")), "{:?}", got.warnings);
}

#[test]
fn sheets_that_cannot_be_opened_are_refused_or_told() {
    let dir = temp_dir("sheets");
    let (mut top, mut sub) = (Page::new(), Page::new());
    top.sheet("Sub", "sub.kicad_sch", (10.0, 10.0), "", &[]);
    top.sheet("Gone", "gone.kicad_sch", (20.0, 10.0), "", &[]);
    top.save(&dir.join("p.kicad_sch"), &[]);
    sub.save(&dir.join("sub.kicad_sch"), &[]);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    assert!(got.warnings.iter().any(|w| w.contains("the sheet Gone opens gone.kicad_sch, which is not there")), "{:?}", got.warnings);
    sub.sheet("Top", "p.kicad_sch", (10.0, 10.0), "", &[]);
    sub.save(&dir.join("sub.kicad_sch"), &[]);
    let e = import_project(&dir.join("p.kicad_sch")).err().unwrap();
    assert!(e.contains("p.kicad_sch opens itself"), "{e}");
    let old = std::fs::read_to_string(dir.join("p.kicad_sch")).unwrap().replace("20260306", "20230121");
    std::fs::write(dir.join("p.kicad_sch"), old).unwrap();
    let e = import_project(&dir.join("p.kicad_sch")).err().unwrap();
    assert!(e.contains("KiCad 7 or older") && e.contains("open it in KiCad 10, save it"), "{e}");
}

#[test]
fn a_visible_field_of_a_label_is_a_text() {
    let dir = temp_dir("label-field");
    let mut top = Page::new();
    top.add(&format!(
        "(global_label \"SIG\" (shape input) (at 50.8 50.8 0) {} (uuid \"{}\") (property \"Note\" \"Keep this\" (at 63.5 38.1 0) (effects (font (size 2.54 2.54)))))",
        page::FONT, page::uuid()
    ));
    top.save(&dir.join("p.kicad_sch"), &[]);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    let texts: Vec<_> = got.project.sheets[0].items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).collect();
    assert_eq!(texts.len(), 1);
    assert_eq!((texts[0].text.as_str(), texts[0].at, texts[0].size), ("Keep this", sheet_point(63.5, 38.1), mm(3.6)));
}

#[test]
fn a_hidden_field_of_a_label_is_left_out() {
    let dir = temp_dir("label-hidden");
    let mut top = Page::new();
    top.add(&format!(
        "(global_label \"SIG\" (shape input) (at 50.8 50.8 0) {} (uuid \"{}\") (property \"Note\" \"Secret\" (at 63.5 38.1 0) (hide yes) {}))",
        page::FONT, page::uuid(), page::FONT
    ));
    top.save(&dir.join("p.kicad_sch"), &[]);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    assert!(!got.project.sheets[0].items.iter().any(|i| matches!(i.kind, Kind::Text(_))));
    assert!(got.warnings.iter().any(|w| w.contains("the hidden field Note of a label is left out")), "{:?}", got.warnings);
}

#[test]
fn a_shown_name_of_a_sheet_field_is_a_text() {
    let dir = temp_dir("sheet-field");
    let (mut top, sub) = (Page::new(), Page::new());
    top.sheet("Sub", "sub.kicad_sch", (10.0, 10.0), "(property \"Note\" \"Keep\" (at 50.8 25.4 0) (show_name yes) (effects (font (size 1.27 1.27))))", &[]);
    top.save(&dir.join("p.kicad_sch"), &[]);
    sub.save(&dir.join("sub.kicad_sch"), &[]);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    let texts: Vec<_> = got.project.sheets[0].items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t.text.as_str()) } else { None }).collect();
    assert_eq!(texts, ["Note: Keep"]);
}

#[test]
fn a_sheet_used_with_other_units_gets_a_sheet_of_its_own() {
    let dir = temp_dir("units-split");
    let (mut top, mut sub) = (Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let a = format!("{root}/{}", top.sheet("One", "sub.kicad_sch", (30.0, 10.0), "", &[]));
    let b = format!("{root}/{}", top.sheet("Two", "sub.kicad_sch", (30.0, 20.0), "", &[]));
    part_units(&mut sub, "U", (10.0, 10.0), &[(&a, "U1", 1), (&b, "U2", 2)]);
    sub.wire((10.0, 10.0), (6.0, 10.0)).label("label", "ONE", (6.0, 10.0), 180);
    sub.wire((14.0, 10.0), (18.0, 10.0)).label("label", "TWO", (18.0, 10.0), 0);
    let lib = vec![symbol("U", "", &[(1, pin("passive", 0.0, "~", "1", "")), (2, pin("passive", 4.0, "~", "2", ""))])];
    top.save(&dir.join("p.kicad_sch"), &lib);
    sub.save(&dir.join("sub.kicad_sch"), &lib);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    assert_eq!(got.project.sheets.iter().map(|s| s.file.as_str()).collect::<Vec<_>>(), ["p.kicad_sch", "sub.kicad_sch", "sub (2).kicad_sch"]);
    let active = |c: &Component| c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part).map(|p| p.number.to_string()).collect::<Vec<_>>();
    let (u1, u2) = (part(&got, "U1"), part(&got, "U2"));
    assert_eq!((u1.part, active(u1)), (1, vec!["1".to_string()]));
    assert_eq!((u2.part, active(u2)), (2, vec!["2".to_string()]));
    let ours = our_nets(&got.project);
    let net_of = |d: &str, pin: &str| ours.iter().find(|(_, pins)| pins.contains(&(d.into(), pin.into()))).map(|(n, _)| n.as_str()).unwrap_or_else(|| panic!("no {d}.{pin}"));
    assert!(net_of("U1", "1").contains("ONE") && net_of("U2", "2").contains("TWO") && net_of("U1", "1") != net_of("U2", "2"), "{} {}", net_of("U1", "1"), net_of("U2", "2"));
    assert!(!got.warnings.iter().any(|w| w.contains("another unit")), "{:?}", got.warnings);
}

#[test]
fn a_sheet_used_with_the_same_units_still_shares_one_sheet() {
    let dir = temp_dir("units-shared");
    let (mut top, mut sub) = (Page::new(), Page::new());
    let root = format!("/{}", top.id);
    let a = format!("{root}/{}", top.sheet("One", "sub.kicad_sch", (30.0, 10.0), "", &[]));
    let b = format!("{root}/{}", top.sheet("Two", "sub.kicad_sch", (30.0, 20.0), "", &[]));
    part_units(&mut sub, "U", (10.0, 10.0), &[(&a, "U1", 1), (&b, "U2", 1)]);
    sub.wire((10.0, 10.0), (6.0, 10.0)).label("label", "ONE", (6.0, 10.0), 180);
    let lib = vec![symbol("U", "", &[(1, pin("passive", 0.0, "~", "1", "")), (2, pin("passive", 4.0, "~", "2", ""))])];
    top.save(&dir.join("p.kicad_sch"), &lib);
    sub.save(&dir.join("sub.kicad_sch"), &lib);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    assert_eq!(got.project.sheets.iter().map(|s| s.file.as_str()).collect::<Vec<_>>(), ["p.kicad_sch", "sub.kicad_sch"]);
    assert!(!got.warnings.iter().any(|w| w.contains("another unit")), "{:?}", got.warnings);
}

#[test]
fn a_netclass_field_still_makes_a_directive_and_no_text() {
    let dir = temp_dir("label-netclass");
    let mut top = Page::new();
    top.add(&format!(
        "(label \"SIG\" (at 50.8 50.8 0) {} (uuid \"{}\") (property \"Netclass\" \"Quick\" (at 50.8 50.8 0) {}))",
        page::FONT, page::uuid(), page::FONT
    ));
    top.save(&dir.join("p.kicad_sch"), &[]);
    let got = import_project(&dir.join("p.kicad_sch")).unwrap();
    let sets: Vec<_> = got.project.sheets[0].items.iter().filter_map(|i| if let Kind::ParameterSet(s) = &i.kind { Some(s) } else { None }).collect();
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].params[0].value, "Quick");
    assert!(!got.project.sheets[0].items.iter().any(|i| matches!(i.kind, Kind::Text(_))));
}
