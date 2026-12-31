//! A sheet's own settings (parameters, paper, border, title block, zones, colour, system font)
//! and the fonts of its ports, power ports and sheet symbols reach the SchDoc they were imported from (#621). Hand-made sheets, and public ones when
//! `COPPERCRAFT_CORPUS` names their folder.

use coppercraft_altium::sch::{Record, RecordType, SchDoc};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{Report, export_new, render};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch::{Font, Item, Kind, Port, PortIo, PowerPort, PowerStyle, Sheet, SheetEntry, SheetSymbol, Side};
use coppercraft_model::{Id, Param, Project};
use std::path::{Path, PathBuf};

const A4: Point = Point { x: 292_100_000, y: 193_040_000 };

fn param(name: &str, value: &str) -> Param {
    Param { name: name.into(), value: value.into() }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-sheet-settings-{}-{name}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A sheet with a wire and three parameters, as read from a new Altium file.
fn original(dir: &Path) -> (Project, PathBuf) {
    let mut p = Project::new("P");
    let wire = Item { id: Id(2), origin: None, style: Default::default(), kind: Kind::Wire { points: vec![pt(25_400_000, 25_400_000), pt(50_800_000, 25_400_000)], style: Default::default() } };
    let params = vec![param("Title", "Power"), param("Revision", "A"), param("Drawn", "me")];
    p.sheets.push(Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: A4, items: vec![wire.into()], params, ..Default::default() }.into());
    export_new(&p, dir).unwrap();
    let src = dir.join("P.PrjPcb");
    (import(&src).unwrap().project, src)
}

/// Export into a new folder and read it back: the project, the first sheet's file and the report.
fn back(p: &Project, src: &Path, out: &Path) -> (Project, SchDoc, Report) {
    let (files, report) = render(p, src).unwrap();
    for (name, bytes) in &files {
        let to = out.join(name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, bytes).unwrap();
    }
    let read = import(&out.join(src.file_name().unwrap())).unwrap().project;
    (read, SchDoc::read(&out.join("Top.SchDoc")).unwrap(), report)
}

/// The same paper to the smallest step of Altium's units, 2.54 nm.
fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 3 && (a.y - b.y).abs() < 3
}

/// Whether the record is the sheet's own or a parameter of it.
fn setting(r: &Record) -> bool {
    r.kind() == Some(RecordType::Sheet) || (r.kind() == Some(RecordType::Parameter) && r.owner_index().is_none_or(|o| o == 0))
}

/// A port, power port or record of a sheet symbol without its font.
fn no_font(mut r: Record) -> Record {
    use RecordType::{FileName, Port, PowerPort, SheetEntry, SheetName};
    if matches!(r.kind(), Some(Port | PowerPort | SheetName | FileName | SheetEntry)) {
        r.remove("FONTID");
        r.remove("TEXTFONTID");
    }
    r
}

fn head(d: &SchDoc) -> &Record {
    d.objects().iter().find(|r| r.kind() == Some(RecordType::Sheet)).unwrap()
}

#[test]
fn sheet_parameters_are_changed_renamed_added_and_deleted() {
    let dir = folder("params");
    let (mut p, src) = original(&dir.join("in"));
    let before = SchDoc::read(&dir.join("in/Top.SchDoc")).unwrap();
    // Title changes, Revision gets another name, Drawn goes and two come.
    p.sheets[0].params = vec![param("Title", "Größe"), param("Rev", "A"), param("Checked", "you"), param("Bad", "a|b")];
    let (read, doc, report) = back(&p, &src, &dir.join("out"));
    assert_eq!(read.sheets[0].params, [param("Title", "Größe"), param("Rev", "A"), param("Checked", "you")]);
    assert!(report.warnings.len() == 1 && report.warnings[0].contains("sheet parameters Bad were not"), "{:?}", report.warnings);
    let others = |d: &SchDoc| d.objects().iter().filter(|r| !setting(r)).cloned().collect::<Vec<_>>();
    assert!(others(&doc) == others(&before) && head(&doc) == head(&before));
    assert_eq!(doc.header.records[0].get_i64("WEIGHT"), Some(doc.objects().len() as i64));

    // Fewer than before: the record goes, and the count with it.
    p.sheets[0].params = vec![param("Drawn", "me")];
    let (read, doc, report) = back(&p, &src, &dir.join("fewer"));
    assert_eq!((read.sheets[0].params.clone(), report.warnings), (vec![param("Drawn", "me")], vec![]));
    assert_eq!(doc.objects().len(), before.objects().len() - 2);
    _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paper_border_and_zones_are_written() {
    let dir = folder("paper");
    let (mut p, src) = original(&dir.join("in"));
    let sheet = &mut p.sheets[0];
    (sheet.size, sheet.template) = (pt(420_000_000, 297_000_000), "Edge Border".into());
    (sheet.frame.x_zones, sheet.frame.y_zones, sheet.frame.margin, sheet.frame.sheet_color) = (8, 5, 7_620_000, Some(0x0010_2030));
    let (read, doc, report) = back(&p, &src, &dir.join("custom"));
    let (now, want) = (&read.sheets[0], &p.sheets[0]);
    assert!(close(now.size, want.size) && now.template == want.template, "{:?} {}", now.size, now.template);
    assert_eq!((now.frame.x_zones, now.frame.y_zones, now.frame.margin), (8, 5, 7_620_000));
    assert_eq!(head(&doc).get_i64("AREACOLOR"), Some(0x0030_2010));
    assert_eq!(report.warnings, Vec::<String>::new());

    // A paper that Altium has, with nothing of its own about the frame, is that paper there.
    let sheet = &mut p.sheets[0];
    (sheet.size, sheet.frame, sheet.template) = (pt(A4.y, A4.x), Default::default(), "None".into());
    let (read, doc, _) = back(&p, &src, &dir.join("standard"));
    let h = head(&doc);
    assert_eq!((h.get("USECUSTOMSHEET"), h.get("SHEETSTYLE"), h.get_i64("WORKSPACEORIENTATION")), (None, None, Some(1)));
    assert_eq!((read.sheets[0].size, &*read.sheets[0].template, h.get("BORDERON")), (pt(A4.y, A4.x), "None", None));
    _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_altium_has_no_place_for_is_named() {
    let dir = folder("named");
    let (mut p, src) = original(&dir.join("in"));
    let sheet = &mut p.sheets[0];
    sheet.template = "Compact".into();
    (sheet.frame.border_color, sheet.frame.hide_zones) = (Some(0x00ff_0000), true);
    let (_, _, report) = back(&p, &src, &dir.join("out"));
    let all = report.warnings.join("\n");
    for what in ["no sheet template Compact", "its own standard title block", "border colour, hidden reference zones"] {
        assert!(all.contains(what), "{what}: {all}");
    }
    _ = std::fs::remove_dir_all(&dir);
}

fn font(points: i64, family: &str, bold: bool) -> Font {
    Font { size: points * 254_000, face: TextFont::TrueType { family: family.into(), bold, italic: false } }
}

/// The fonts of the sheet's ports, power ports and sheet symbols, in order.
fn fonts(s: &Sheet) -> Vec<Font> {
    s.items.iter().flat_map(|i| match &i.kind {
        Kind::Port(p) => vec![p.font.clone()],
        Kind::PowerPort(p) => vec![p.font.clone()],
        Kind::SheetSymbol(s) => [&s.name_font, &s.file_font].into_iter().chain(s.entries.iter().map(|e| &e.font)).cloned().collect(),
        _ => vec![],
    }).collect()
}

fn fonts_mut(s: &mut Sheet) -> Vec<&mut Font> {
    s.items.iter_mut().flat_map(|i| match &mut i.kind {
        Kind::Port(p) => vec![&mut p.font],
        Kind::PowerPort(p) => vec![&mut p.font],
        Kind::SheetSymbol(s) => [&mut s.name_font, &mut s.file_font].into_iter().chain(s.entries.iter_mut().map(|e| &mut e.font)).collect(),
        _ => vec![],
    }).collect()
}

/// A sheet with a port, a power port and a sheet symbol of one entry, none with a font of its own.
fn with_fonts(dir: &Path) -> (Project, PathBuf) {
    let (mut p, _) = original(&dir.join("plain"));
    let at = pt(50_800_000, 50_800_000);
    let port = Port { at, name: "OUT".into(), io: PortIo::Output, width: 12_700_000, height: 2_540_000, vertical: false, font: Font::default(), style: Default::default(), align: Default::default(), text_color: None };
    let power = PowerPort { at: pt(25_400_000, 25_400_000), net: "VCC".into(), style: PowerStyle::Bar, angle: 90.0, show_net: true, label: Point::ZERO, font: Font::default() };
    let entry = SheetEntry { name: "IN".into(), side: Side::Left, offset: 2_540_000, io: PortIo::Input, font: Font::default() };
    let symbol = SheetSymbol { at: pt(101_600_000, 101_600_000), size: pt(25_400_000, 25_400_000), name: "Sub".into(), file: "Sub.SchDoc".into(), entries: vec![entry], name_font: Font::default(), file_font: Font::default() };
    for (k, kind) in [Kind::Port(port), Kind::PowerPort(power), Kind::SheetSymbol(symbol)].into_iter().enumerate() {
        p.sheets[0].items.push(Item { id: Id(100 + k as u64), origin: None, style: Default::default(), kind }.into());
    }
    let dir = dir.join("in");
    export_new(&p, &dir).unwrap();
    let src = dir.join("P.PrjPcb");
    (import(&src).unwrap().project, src)
}

#[test]
fn fonts_of_ports_power_ports_and_sheet_symbols_are_written() {
    let dir = folder("fonts");
    let (mut p, src) = with_fonts(&dir);
    assert_eq!(fonts(&p.sheets[0]).len(), 5);
    let want: Vec<Font> = (0..5).map(|k| font(8 + k, "Arial", k % 2 == 0)).collect();
    for (f, w) in fonts_mut(&mut p.sheets[0]).into_iter().zip(&want) {
        *f = w.clone();
    }
    let (read, _, report) = back(&p, &src, &dir.join("out"));
    assert_eq!((fonts(&read.sheets[0]), report.warnings), (want.clone(), vec![]));
    assert_eq!(read.sheets[0].system_font, p.sheets[0].system_font);

    // Written from scratch they are the same.
    p.sheets[0].system_font = font(14, "JetBrains Mono", false);
    export_new(&p, &dir.join("new")).unwrap();
    let read = import(&dir.join("new/P.PrjPcb")).unwrap().project;
    assert_eq!((fonts(&read.sheets[0]), &read.sheets[0].system_font), (want, &p.sheets[0].system_font));
    _ = std::fs::remove_dir_all(&dir);
}

/// A part's shown texts and pins keep their fonts through a write-back, and edits to them are
/// written.
#[test]
fn part_text_and_pin_fonts_are_written_back() {
    let dir = folder("part-fonts");
    let sans = TextFont::TrueType { family: "Arial".into(), bold: true, italic: false };
    let mono = TextFont::TrueType { family: "JetBrains Mono".into(), bold: false, italic: false };
    let shown = |name: &str, font: TextFont| coppercraft_model::params::ParamText { name: name.into(), at: pt(0, 20 * 254_000), size: 10 * 254_000, angle: 0.0, justify: Default::default(), show_name: false, font: Some(font) };
    let pin = coppercraft_model::sch::Pin {
        number: "1".into(), name: "A".into(), at: Point::ZERO, length: 10 * 254_000, angle: 0.0, electrical: coppercraft_model::sch::PinType::Passive, hidden: false, hide_number: false, hide_name: false,
        part: 0, number_size: 5 * 254_000, name_size: 6 * 254_000, number_font: Some(mono.clone()), name_font: Some(sans.clone()), hidden_net: None, no_connect: false, own_name: None,
    };
    let part = coppercraft_model::sch::Component {
        designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: coppercraft_model::sch::Symbol { pins: vec![pin], ..Default::default() }, lib_ref: "RES".into(),
        description: String::new(), params: vec![param("Value", "10k")], footprints: vec![], unique_id: String::new(), shown: Some(vec![shown("Designator", sans.clone()), shown("Value", mono.clone())]), attrs: Default::default(),
    };
    let mut p = Project::new("P");
    p.sheets.push(Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: A4, items: vec![Item { id: Id(2), origin: None, style: Default::default(), kind: Kind::Component(part) }.into()], ..Default::default() }.into());
    let dir = dir.join("in");
    export_new(&p, &dir).unwrap();
    let src = dir.join("P.PrjPcb");
    let before = std::fs::read(dir.join("Top.SchDoc")).unwrap();
    let mut imported = import(&src).unwrap().project;
    let (files, report) = render(&imported, &src).unwrap();
    assert_eq!(report.warnings, Vec::<String>::new());
    assert_eq!(files.iter().find(|f| f.0.ends_with("Top.SchDoc")).unwrap().1, before, "an unedited sheet is unchanged");
    let new_font = TextFont::TrueType { family: "JetBrains Mono".into(), bold: true, italic: false };
    let Kind::Component(c) = &mut imported.sheets[0].items[0].kind else { panic!("not a part") };
    c.shown.as_mut().unwrap()[0].font = Some(new_font.clone());
    c.symbol.pins[0].name_font = Some(new_font.clone());
    let (read, _, report) = back(&imported, &src, &dir.with_file_name("out"));
    assert_eq!(report.warnings, Vec::<String>::new());
    let Kind::Component(c) = &read.sheets[0].items[0].kind else { panic!("not a part") };
    assert_eq!(c.shown.as_ref().unwrap()[0].font, Some(new_font.clone()));
    assert_eq!(c.symbol.pins[0].name_font, Some(new_font));
    _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// In Altium an object that names no font has the system font. Here it keeps the one it had.
#[test]
fn a_new_system_font_changes_no_other_font() {
    let dir = folder("system");
    let (mut p, src) = with_fonts(&dir);
    let before = fonts(&p.sheets[0]);
    p.sheets[0].system_font = font(14, "JetBrains Mono", false);
    // One object of a new font at the same time, and a new port with none of its own.
    *fonts_mut(&mut p.sheets[0])[0] = font(20, "Arial", true);
    let mut copy = p.sheets[0].items.iter().find(|i| matches!(i.kind, Kind::Port(_))).unwrap().clone();
    (copy.id, copy.origin) = (Id(900), None);
    let Kind::Port(q) = &mut copy.kind else { unreachable!() };
    (q.at, q.name, q.font) = (pt(50_800_000, 76_200_000), "NEW".into(), font(9, "Arial", false));
    p.sheets[0].items.push(copy);
    let (read, _, report) = back(&p, &src, &dir.join("out"));
    let now = &read.sheets[0];
    assert_eq!((&now.system_font, &report.warnings), (&p.sheets[0].system_font, &vec![]));
    let all = fonts(now);
    assert_eq!(all[0], font(20, "Arial", true));
    assert_eq!(all[1..5], before[1..]);
    assert_eq!(all[5], font(9, "Arial", false));
    _ = std::fs::remove_dir_all(&dir);
}

/// On every public sheet: a parameter changed, one added, the paper made larger, and the system font
/// and the first font of an object changed. All of it is
/// read back, and no other field of another record changes.
#[test]
fn corpus_sheet_settings_reach_the_file() {
    let Some(root) = coppercraft_altium::corpus_dir() else {
        coppercraft_skips::skip("corpus_sheet_settings_reach_the_file", "COPPERCRAFT_CORPUS");
        return;
    };
    let Some(src) = find(&root, "prjpcb").into_iter().next() else {
        coppercraft_skips::skip("corpus_sheet_settings_reach_the_file", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut p = import(&src).unwrap().project;
    let grown = |s: Point| s + pt(25_400_000, 12_700_000);
    for s in &mut p.sheets {
        s.size = grown(s.size);
        if let Some(x) = s.params.first_mut() {
            x.value = "Changed".into();
        }
        s.params.push(param("Added Here", "7"));
        s.system_font = font(13, "JetBrains Mono", true);
        if let Some(f) = fonts_mut(s).into_iter().next() {
            *f = font(21, "Arial", true);
        }
    }
    let (files, _) = render(&p, &src).unwrap();
    let (mut sheets, mut wrong) = (0, 0);
    for s in &p.sheets {
        // Sheets may sit in folders below the project.
        let (name, bytes) = files.iter().find(|(n, _)| Path::new(&n.replace('\\', "/")).ends_with(s.file.replace('\\', "/"))).unwrap();
        let dir = folder("corpus");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("One.SchDoc");
        std::fs::write(&file, bytes).unwrap();
        let read = import(&file).unwrap().project;
        let now = SchDoc::read(&file).unwrap();
        let was = SchDoc::read(&src.parent().unwrap().join(name)).unwrap();
        // The records whose fonts may change are compared without them.
        let kept = |d: &SchDoc| d.objects().iter().filter(|r| !setting(r)).cloned().map(no_font).collect::<Vec<_>>();
        let same = kept(&was) == kept(&now);
        sheets += 1;
        let (now, want) = (&read.sheets[0], s);
        let found = [same, now.params == want.params, close(now.size, want.size), fonts(now) == fonts(want), now.system_font == want.system_font];
        if found != [true; 5] {
            println!("{}: other records, parameters, paper, fonts, system font as wanted: {found:?}", s.file);
            wrong += 1;
        }
        _ = std::fs::remove_dir_all(&dir);
    }
    println!("{sheets} sheets, {wrong} wrong");
    assert_eq!(wrong, 0);
}

/// Every file of a public design that nobody edited comes back byte for byte.
#[test]
fn corpus_without_edits_is_unchanged() {
    let Some(root) = coppercraft_altium::corpus_dir() else {
        coppercraft_skips::skip("corpus_without_edits_is_unchanged", "COPPERCRAFT_CORPUS");
        return;
    };
    let Some(src) = find(&root, "prjpcb").into_iter().chain(find(&root, "pcbdoc")).next() else {
        coppercraft_skips::skip("corpus_without_edits_is_unchanged", "COPPERCRAFT_CORPUS");
        return;
    };
    let (files, report) = render(&import(&src).unwrap().project, &src).unwrap();
    let differ = files.iter().filter(|(n, bytes)| std::fs::read(src.parent().unwrap().join(n)).unwrap() != *bytes).count();
    println!("{} files without edits, {differ} differ, {} warnings", files.len(), report.warnings.len());
    assert!(!files.is_empty() && differ == 0);
}

fn find(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut found = vec![];
    for e in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
        if e.is_dir() {
            found.extend(find(&e, ext));
        } else if e.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
            found.push(e);
        }
    }
    found.sort();
    found
}

/// The paper's colour, and a title block without a border, are read from the SchDoc and go back to
/// the usual ones; a sheet from an import that did not read them leaves the file's alone.
#[test]
fn paper_colour_and_a_title_block_without_a_border_are_read() {
    let dir = folder("paper-colour");
    let mut p = Project::new("P");
    let mut sheet = Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: A4, template: "Standard".into(), ..Default::default() };
    (sheet.frame.sheet_color, sheet.frame.hide_border) = (Some(0x0010_2030), true);
    p.sheets.push(sheet.into());
    export_new(&p, &dir.join("a")).unwrap();
    let src = dir.join("a/P.PrjPcb");
    let read = import(&src).unwrap().project;
    let of = |p: &Project| (p.sheets[0].template.clone(), p.sheets[0].frame.sheet_color, p.sheets[0].frame.hide_border);
    assert_eq!(of(&read), ("Standard".to_string(), Some(0x0010_2030), true));

    let mut older = read.clone();
    let s = &mut *older.sheets[0];
    (s.imported, s.frame.sheet_color, s.frame.hide_border) = (3, None, false);
    let (kept, _, report) = back(&older, &src, &dir.join("older"));
    assert_eq!(of(&kept), of(&read), "nothing was edited");
    assert!(report.warnings.iter().any(|w| w.contains("the sheet's colour")), "{:?}", report.warnings);
    assert!(coppercraft_altium_import::sheet_read_otherwise(3, &read).is_some_and(|w| w.contains("import it again")));

    let mut usual = read;
    let s = &mut *usual.sheets[0];
    (s.frame.sheet_color, s.frame.hide_border) = (None, false);
    let (usual, _, _) = back(&usual, &src, &dir.join("usual"));
    assert_eq!(of(&usual), ("Standard".to_string(), None, false));
    assert_eq!(coppercraft_altium_import::sheet_read_otherwise(3, &usual), None, "nothing here was read otherwise");
    _ = std::fs::remove_dir_all(&dir);
}
