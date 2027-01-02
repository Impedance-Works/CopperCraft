use super::*;
use coppercraft_model::geom::pt;
use coppercraft_model::sch::{Item, Label, Pin, Port, PortAlign, PortStyle, PowerPort, Symbol};

fn part() -> Component {
    Component {
        designator: "R1".into(),
        part: 1,
        part_count: 1,
        placement: Placement { at: pt(25_400_000, 25_400_000), rotation: 90.0, mirror: false },
        symbol: Symbol {
            pins: vec![
                Pin { number: "1".into(), name: "A".into(), at: pt(-2_540_000, 0), length: 2_540_000, angle: 180.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None },
                Pin { number: "2".into(), name: "B".into(), at: pt(2_540_000, 0), length: 2_540_000, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None },
            ],
            shapes: vec![Shape::Rect { a: pt(-2_540_000, -1_016_000), b: pt(2_540_000, 1_016_000), width: 254_000, filled: false }],
            ..Default::default()
        },
        lib_ref: "Resistor".into(),
        description: "Résistance".into(),
        params: vec![coppercraft_model::Param { name: "Comment".into(), value: "10k".into() }],
        footprints: vec!["R0603".into()],
        unique_id: "ABCDEFGH".into(),
        shown: None, attrs: Default::default(),
    }
}

/// A 2x1 pixel 24 bit BMP.
fn bmp() -> Vec<u8> {
    let mut b = b"BM".to_vec();
    b.extend(62u32.to_le_bytes());
    b.extend([0; 4]);
    b.extend(54u32.to_le_bytes());
    b.extend(40u32.to_le_bytes());
    b.extend(2i32.to_le_bytes());
    b.extend(1i32.to_le_bytes());
    b.extend([1, 0, 24, 0]);
    b.extend([0; 24]);
    b.extend([0, 0, 255, 255, 0, 0, 0, 0]);
    b
}

#[test]
fn pictures_go_through_storage_and_back() {
    let png = crate::pictures::to_png(&bmp()).expect("a BMP converts to PNG");
    assert!(png.starts_with(b"\x89PNG"));
    let mut p = Project::new("scratch");
    let hash = p.add_image(png);
    let m = coppercraft_model::sch::Image { a: pt(0, 0), b: pt(20_320_000, 10_160_000), hash: hash.clone(), keep_aspect: true, border: false };
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: vec![Item { id: Default::default(), origin: None, style: Default::default(), kind: Kind::Image(m.clone()) }.into()], ..Default::default() };
    let mut report = Report::default();
    let bytes = sheet_doc(&sheet, &p.images, "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let mut q = Project::new("back");
    let back = crate::sch::sheet(&mut q, &doc, "Main.SchDoc", &mut vec![]);
    assert_eq!(back.items.len(), 1);
    assert_eq!(back.items[0].kind, Kind::Image(m), "the same picture, in the same place");
    assert_eq!(q.images.len(), 1);
    // An Altium file keeps its pictures as BMP: those import as PNG too.
    let stream = storage_stream(None, &[storage_block("logo.bmp", &bmp())]).unwrap();
    let found = crate::pictures::storage(&stream);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].0.as_str(), found[0].1.as_slice()), ("logo.bmp", bmp().as_slice()));
    assert!(crate::pictures::find(&found, "C:\\art\\LOGO.BMP").is_some(), "a record may name the file with its folder");
}

#[test]
fn a_picture_owned_by_the_sheet_template_is_imported() {
    let mut p = Project::new("scratch");
    let hash = p.add_image(crate::pictures::to_png(&bmp()).unwrap());
    let m = coppercraft_model::sch::Image { a: pt(0, 0), b: pt(20_320_000, 10_160_000), hash, keep_aspect: true, border: false };
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: vec![Item { id: Default::default(), origin: None, style: Default::default(), kind: Kind::Image(m) }.into()], ..Default::default() };
    let bytes = sheet_doc(&sheet, &p.images, "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let mut doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    // The title block logo of an Altium sheet is a picture that a template record owns.
    let picture = doc.objects().iter().position(|r| r.kind() == Some(coppercraft_altium::sch::RecordType::Image)).expect("the picture record");
    doc.header.records.push(coppercraft_altium::sch::Record::new_text(vec![("RECORD".into(), b"39".to_vec()), ("FILENAME".into(), b"A3.SchDot".to_vec())]));
    let template = doc.objects().len() - 1;
    doc.objects_mut()[picture].set("OWNERINDEX", template.to_string());
    let mut q = Project::new("back");
    let back = crate::sch::sheet(&mut q, &doc, "Main.SchDoc", &mut vec![]);
    assert_eq!(back.items.len(), 1, "the logo is imported once");
    assert!(matches!(back.items[0].kind, Kind::Image(_)));
    assert_eq!(q.images.len(), 1);
}

#[test]
fn notes_frames_and_hidden_directive_parameters_survive_a_fresh_export() {
    use coppercraft_model::sch::{ParameterSet, TextFrame};
    let frame = |note: bool| TextFrame { a: pt(0, 20_320_000), b: pt(30_480_000, 0), text: "Line one\nLine two".into(), size: 2_032_000, border: !note, fill: false, note, author: if note { "TH".into() } else { String::new() }, font: Default::default(), color: None, style: Default::default() };
    let set = ParameterSet { at: pt(50_800_000, 0), angle: 0.0, name: "Net".into(), params: vec![Param { name: "A".into(), value: "1".into() }, Param { name: "B".into(), value: "2".into() }], hidden: vec!["B".into()], ..Default::default() };
    let kinds = [Kind::TextFrame(frame(false)), Kind::TextFrame(frame(true)), Kind::ParameterSet(set.clone())];
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: kinds.iter().cloned().map(|kind| Item { id: Default::default(), origin: None, style: Default::default(), kind }.into()).collect(), ..Default::default() };
    let mut report = Report::default();
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let back = crate::sch::sheet(&mut Project::new("back"), &doc, "Main.SchDoc", &mut vec![]);
    let got: Vec<&Kind> = back.items.iter().map(|i| &i.kind).collect();
    assert_eq!(got.len(), 3);
    for (want, got) in kinds.iter().zip(got) {
        match (want, got) {
            (Kind::TextFrame(w), Kind::TextFrame(g)) => assert_eq!((&w.text, w.a, w.b, w.note, &w.author, w.border), (&g.text, g.a, g.b, g.note, &g.author, g.border)),
            _ => assert_eq!(want, got),
        }
    }
}

#[test]
fn internal_parameters_stay_out_of_a_new_sheet() {
    let mut c = part();
    c.params.push(Param { name: "_FootprintName".into(), value: "R0402".into() });
    c.params.push(Param { name: "Tolerance".into(), value: "1%".into() });
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: vec![Item { id: Default::default(), origin: None, style: Default::default(), kind: Kind::Component(c) }.into()], ..Default::default() };
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let names: Vec<_> = doc.objects().iter().filter(|r| r.kind() == Some(T::Parameter)).filter_map(|r| r.get_str("NAME")).collect();
    assert!(names.iter().any(|n| *n == "Comment") && names.iter().any(|n| *n == "Tolerance"), "{names:?}");
    assert!(!names.iter().any(|n| n.starts_with('_')), "{names:?}");
}

#[test]
fn a_value_drawn_on_the_sheet_stays_drawn() {
    // A part placed in CopperCraft has a Value and no Comment; its sheet shows the value, and
    // Altium gets a Comment that follows the Value.
    let mut c = part();
    c.params = vec![coppercraft_model::Param { name: "Value".into(), value: "5.1k".into() }];
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: vec![Item { id: Default::default(), origin: None, style: Default::default(), kind: Kind::Component(c) }.into()], ..Default::default() };
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let back = crate::sch::sheet(&mut Project::new("scratch"), &doc, "Main.SchDoc", &mut vec![]);
    let Kind::Component(c) = &back.items[0].kind else { panic!("no part") };
    let shown: Vec<&str> = c.shown.as_ref().unwrap().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(shown, ["Designator", "Value"]);
    assert_eq!(coppercraft_model::param(&c.params, "Comment"), Some("=Value"));
    assert_eq!(coppercraft_model::params::comment(c).as_deref(), Some("5.1k"));
}

#[test]
fn a_blank_comment_is_written_as_the_value_on_a_new_sheet() {
    let mut c = part();
    c.params = vec![coppercraft_model::Param { name: "Comment".into(), value: String::new() }, coppercraft_model::Param { name: "Value".into(), value: "5.1k".into() }];
    let bytes = |c: Component| {
        let sheet = one_sheet(vec![Kind::Component(c)]);
        sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap()
    };
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes(c)).unwrap()).unwrap();
    let back = crate::sch::sheet(&mut Project::new("scratch"), &doc, "Main.SchDoc", &mut vec![]);
    let Kind::Component(c) = &back.items[0].kind else { panic!("no part") };
    assert_eq!(coppercraft_model::param(&c.params, "Comment"), Some("=Value"));
    assert_eq!(coppercraft_model::params::comment(c).as_deref(), Some("5.1k"));
    let again = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes(c.clone())).unwrap()).unwrap();
    assert!(doc.objects() == again.objects(), "exporting the imported sheet again changes nothing");
}

#[test]
fn a_value_becomes_the_comment_of_a_new_board_part() {
    for blank in [false, true] {
        let mut params = vec![Param { name: "Value".into(), value: "5.1k".into() }];
        if blank {
            params.push(Param { name: "Comment".into(), value: String::new() });
        }
        let c = PcbComponent { id: Default::default(), origin: None, designator: "R1".into(), placement: coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false }, footprint: coppercraft_model::pcb::Footprint { name: "R0402".into(), ..Default::default() }, params, unique_id: String::new(), locked: false, part: String::new() };
        let mut p = Project::new("P");
        p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), components: vec![c.into()], ..Default::default() }.into());
        let (files, _) = render_new(&p).unwrap();
        let bytes = &files.iter().find(|f| f.0 == "B.PcbDoc").unwrap().1;
        let doc = coppercraft_altium::pcb::PcbDoc::from_bytes(bytes).unwrap();
        let comments: Vec<String> = doc.texts().iter().filter(|t| t.prim().sub(0).get(40) == Some(&1)).map(|t| doc.text_string(t)).collect();
        assert_eq!(comments, ["5.1k"], "blank: {blank}");
        let back = crate::board(&mut Project::new("back"), &doc, "B.PcbDoc", &mut vec![]);
        assert_eq!(coppercraft_model::param(&back.components[0].params, "Comment"), Some("5.1k"), "blank: {blank}");
        let mut q = Project::new("Q");
        q.boards.push(back.into());
        let (again, _) = render_new(&q).unwrap();
        let doc2 = coppercraft_altium::pcb::PcbDoc::from_bytes(&again.iter().find(|f| f.0 == "B.PcbDoc").unwrap().1).unwrap();
        let comments2: Vec<String> = doc2.texts().iter().filter(|t| t.prim().sub(0).get(40) == Some(&1)).map(|t| doc2.text_string(t)).collect();
        assert_eq!(comments2, ["5.1k"], "blank: {blank}");
    }
}

#[test]
fn a_sheet_from_scratch_reads_back() {
    let mut p = Project::new("scratch");
    let items = vec![
        Kind::Component(part()),
        Kind::Wire { points: vec![pt(0, 0), pt(25_400_000, 0), pt(25_400_000, 12_700_000)], style: Default::default() },
        Kind::NetLabel(Label { at: pt(5_080_000, 0), text: "VIN".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }),
        Kind::PowerPort(PowerPort { at: pt(0, 0), net: "GND".into(), style: PowerStyle::PowerGround, angle: 270.0, show_net: true, label: Point::ZERO, ..Default::default() }),
        Kind::Junction { at: pt(25_400_000, 0) },
    ];
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: items.into_iter().map(|kind| Item { id: Default::default(), origin: None, style: Default::default(), kind }.into()).collect(), ..Default::default() };
    p.sheets.push(sheet.clone().into());
    let mut report = Report::default();
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let back = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let kinds: Vec<&Kind> = back.items.iter().map(|i| &i.kind).collect();
    assert_eq!(kinds.len(), 5);
    let Kind::Component(c) = kinds[0] else { panic!("no part") };
    let want = part();
    assert_eq!((c.designator.as_str(), c.lib_ref.as_str(), c.description.as_str(), c.unique_id.as_str()), ("R1", "Resistor", "Résistance", "ABCDEFGH"));
    assert_eq!(c.placement, want.placement);
    assert_eq!(c.footprints, want.footprints);
    // Pins come back where they were, as the same connection points.
    for (a, b) in c.symbol.pins.iter().zip(&want.symbol.pins) {
        assert_eq!((a.number.as_str(), a.at, a.length, a.angle), (b.number.as_str(), b.at, b.length, b.angle));
    }
    assert!(matches!(c.symbol.shapes[..], [Shape::Rect { filled: false, .. }]));
    let shown: Vec<&str> = c.shown.as_ref().unwrap().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(shown, ["Designator", "Comment"]);
    assert_eq!(kinds[1], &Kind::Wire { points: vec![pt(0, 0), pt(25_400_000, 0), pt(25_400_000, 12_700_000)], style: Default::default() });
    assert!(matches!(kinds[2], Kind::NetLabel(l) if l.text == "VIN" && l.at == pt(5_080_000, 0)));
    assert!(matches!(kinds[3], Kind::PowerPort(pp) if pp.net == "GND" && pp.style == PowerStyle::PowerGround && pp.angle == 270.0));
    assert_eq!(back.size, sheet.size);
}

fn one_sheet(kinds: Vec<Kind>) -> Sheet {
    Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: kinds.into_iter().map(|kind| Item { id: Default::default(), origin: None, style: Default::default(), kind }.into()).collect(), ..Default::default() }
}

#[test]
fn wire_and_bus_width_and_colour_survive_a_round_trip_with_one_default_each() {
    use coppercraft_model::sch::{LineStyle, LineWidth};
    let line = vec![pt(0, 0), pt(25_400_000, 0)];
    let red = LineStyle { width: Some(LineWidth::Large), color: Some(0xFF0000) };
    let sheet = one_sheet(vec![
        Kind::Wire { points: line.clone(), style: red.clone() },
        // A Large bus is the bus default, which the model stores as no width at all.
        Kind::Bus { points: line.clone(), style: LineStyle { width: Some(LineWidth::Medium), ..red.clone() } },
        Kind::Wire { points: line.clone(), style: Default::default() },
        Kind::Bus { points: line.clone(), style: Default::default() },
    ]);
    let mut p = Project::new("scratch");
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let back = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let kinds: Vec<&Kind> = back.items.iter().map(|i| &i.kind).collect();
    assert_eq!(kinds, sheet.items.iter().map(|i| &i.kind).collect::<Vec<_>>());
}

#[test]
fn an_untouched_part_writes_back_and_only_a_changed_type_or_lock_is_refused() {
    use coppercraft_model::geom::Placement;
    let sheet = one_sheet(vec![Kind::Component(part())]);
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let mut doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let n = doc.objects().len();
    let kids: Vec<Vec<usize>> = (0..n).map(|i| doc.children(i).collect()).collect();
    let at = (0..n).find(|&i| doc.objects()[i].kind() == Some(coppercraft_altium::sch::RecordType::Component)).unwrap();
    let was = part();
    // Moved, attributes as imported: written.
    let mut moved = part();
    moved.placement = Placement { at: moved.placement.at + pt(2_540_000, 0), ..moved.placement };
    assert_eq!(super::super::sch::component(&mut doc, &kids, at, &was, &moved, &mut Default::default(), &Ends::default()), (vec![], true));
    // Lock changed by the user: refused, naming what could not be written.
    let mut locked = part();
    locked.attrs.locked = true;
    let (left, there) = super::super::sch::component(&mut doc, &kids, at, &was, &locked, &mut Default::default(), &Ends::default());
    assert!(there && left.len() == 1 && left[0].contains("lock"), "{left:?}");
}

#[test]
fn label_colours_and_the_paper_are_written() {
    let label = |k: Kind, color, fill| coppercraft_model::sch::Item { style: coppercraft_model::sch::Style { color, fill, ..Default::default() }, id: Default::default(), origin: None, kind: k };
    let mut sheet = one_sheet(vec![]);
    let port = coppercraft_model::sch::Port { name: "TX".into(), text_color: Some(0x0000FF), ..Default::default() };
    sheet.items = [
        label(Kind::NetLabel(serde_json::from_value(serde_json::json!({"at": [0, 0], "text": "SDA", "angle": 0.0})).unwrap()), Some(0x0000FF), None),
        label(Kind::Port(port), Some(0x0000FF), Some(0x00FF00)),
    ].map(Into::into).into();
    (sheet.frame.sheet_color, sheet.frame.hide_border) = (Some(0x0000FF), true);
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let get = |t: T, k: &str| doc.objects().iter().find(|r| r.kind() == Some(t)).unwrap().get_i64(k);
    // Altium numbers colours blue first.
    let blue = Some(0xFF_0000);
    assert_eq!([get(T::NetLabel, "COLOR"), get(T::Port, "COLOR"), get(T::Port, "TEXTCOLOR"), get(T::Sheet, "AREACOLOR")], [blue; 4]);
    assert_eq!(get(T::Port, "AREACOLOR"), Some(0xFF00));
    assert_ne!(doc.objects()[0].get_bool("BORDERON"), Some(true));
}

#[test]
fn data_the_altium_sheet_cannot_hold_is_refused_by_name() {
    let mut p = Project::new("scratch");
    let mut sheet = one_sheet(vec![Kind::Component(part())]);
    sheet.frame.border_color = Some(0x123456);
    p.sheets.push(sheet.clone().into());
    let e = render_new(&p).unwrap_err().to_string();
    assert!(e.contains("border_color"), "{e}");
    sheet.frame.border_color = None;
    // A Design Item ID is written, so it is not refused.
    let Kind::Component(c) = &mut sheet.items[0].kind else { unreachable!() };
    c.attrs.design_item_id = "RES-1K-0603".into();
    p.sheets[0] = sheet.clone().into();
    let (files, _) = render_new(&p).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&files.iter().find(|f| f.0.ends_with(".SchDoc")).unwrap().1).unwrap()).unwrap();
    let ids: Vec<_> = doc.objects().iter().filter_map(|r| r.get_str("DESIGNITEMID")).collect();
    assert_eq!(ids, ["RES-1K-0603"]);
    let Kind::Component(c) = &mut sheet.items[0].kind else { unreachable!() };
    c.attrs.locked = true;
    p.sheets[0] = sheet.into();
    let e = render_new(&p).unwrap_err().to_string();
    assert!(e.contains("R1"), "{e}");
}

#[test]
fn fonts_go_into_the_font_table_under_altium_names() {
    use coppercraft_model::pcb::TextFont;
    let tt = |family: &str, bold, italic| TextFont::TrueType { family: family.into(), bold, italic };
    let mut p = Project::new("scratch");
    let items = vec![
        Kind::NetLabel(Label { at: pt(5_080_000, 0), text: "VIN".into(), angle: 0.0, size: 0, justify: Default::default(), font: tt("Inter", true, false) }),
        Kind::Text(coppercraft_model::sch::Text { at: pt(0, 5_080_000), text: "Note".into(), size: 2_540_000, angle: 0.0, justify: Justify::BottomLeft, font: tt("Liberation Sans", false, true) }),
        Kind::NetLabel(Label { at: pt(0, 0), text: "GND".into(), angle: 0.0, size: 0, justify: Default::default(), font: tt("JetBrains Mono", false, false) }),
    ];
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: items.into_iter().map(|kind| Item { id: Default::default(), origin: None, style: Default::default(), kind }.into()).collect(), ..Default::default() };
    let mut report = Report::default();
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let names: Vec<String> = doc.objects()[0].fields().iter().filter(|(k, _)| k.starts_with("FONTNAME")).map(|(_, v)| String::from_utf8_lossy(v).into_owned()).collect();
    assert!(names.iter().any(|n| n == "Arial") && names.iter().any(|n| n == "Courier New") && names.iter().any(|n| n == "Inter"), "{names:?}");
    let back = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let fonts: Vec<TextFont> = back
        .items
        .iter()
        .filter_map(|i| match &i.kind {
            Kind::NetLabel(l) => Some(l.font.clone()),
            Kind::Text(t) => Some(t.font.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(fonts, [tt("Inter", true, false), tt("Arial", false, true), tt("JetBrains Mono", false, false)]);

    // Write-back of a font change: a matching entry is reused, a new look adds one, and
    // the default is Times New Roman.
    let mut doc = doc;
    let count = |doc: &coppercraft_altium::sch::SchDoc| doc.objects()[0].get_i64("FONTIDCOUNT").unwrap();
    let label = |doc: &coppercraft_altium::sch::SchDoc, text: &str| doc.objects().iter().position(|r| r.kind() == Some(T::NetLabel) && r.get_str("TEXT").as_deref() == Some(text)).unwrap();
    let n = count(&doc);
    let vin = label(&doc, "VIN");
    super::super::fonts::set_face(&mut doc, vin, &tt("JetBrains Mono", false, false)).unwrap();
    assert_eq!(count(&doc), n, "the Courier New entry is reused");
    let gnd = label(&doc, "GND");
    super::super::fonts::set_face(&mut doc, gnd, &tt("Liberation Sans", true, false)).unwrap();
    assert_eq!(count(&doc), n + 1);
    assert_eq!(doc.objects()[0].get_str(&format!("FONTNAME{}", n + 1)).as_deref(), Some("Arial"));
    assert_eq!(doc.objects()[0].get_bool(&format!("BOLD{}", n + 1)), Some(true));
    let back = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let font_of = |text: &str| back.items.iter().find_map(|i| match &i.kind {
        Kind::NetLabel(l) if l.text == text => Some(l.font.clone()),
        _ => None,
    });
    assert_eq!(font_of("VIN"), Some(tt("JetBrains Mono", false, false)));
    assert_eq!(font_of("GND"), Some(tt("Arial", true, false)));
}

fn port(name: &str, y: i64, style: PortStyle, align: PortAlign, vertical: bool) -> Kind {
    Kind::Port(Port { at: pt(0, y), name: name.into(), io: PortIo::Input, width: 7_620_000, height: 2_540_000, vertical, style, align, ..Default::default() })
}

#[test]
fn port_style_and_alignment_survive_import_and_write_back() {
    let mut p = Project::new("scratch");
    let want = [
        (PortStyle::None, PortAlign::Left, false),
        (PortStyle::Left, PortAlign::Right, false),
        (PortStyle::Right, PortAlign::Center, false),
        (PortStyle::LeftRight, PortAlign::Left, true),
        (PortStyle::Right, PortAlign::Right, true),
    ];
    let kinds = want.iter().enumerate().map(|(n, &(s, a, v))| port(&format!("P{n}"), n as i64 * 5_080_000, s, a, v)).collect();
    let sheet = one_sheet(kinds);
    let mut report = Report::default();
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    // The records carry Altium's own codes: ALIGNMENT 0 Center, 1 Left, 2 Right.
    let codes: Vec<(i64, i64)> = doc.objects().iter().filter(|r| r.kind() == Some(T::Port)).map(|r| (r.get_i64("STYLE").unwrap_or(0), r.get_i64("ALIGNMENT").unwrap_or(0))).collect();
    assert_eq!(codes, [(0, 1), (1, 2), (2, 0), (7, 1), (6, 2)]);
    let back = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let got: Vec<(PortStyle, PortAlign, bool)> = back.items.iter().filter_map(|i| match &i.kind { Kind::Port(q) => Some((q.style, q.align, q.vertical)), _ => None }).collect();
    assert_eq!(got, want);
}

#[test]
fn a_hidden_pin_net_and_a_compile_mask_survive_a_fresh_export() {
    let mut c = part();
    c.symbol.pins[0].hidden = true;
    c.symbol.pins[0].hidden_net = Some("+3V3".into());
    let mask = Kind::CompileMask { a: pt(0, 0), b: pt(12_700_000, 7_620_000) };
    let sheet = one_sheet(vec![Kind::Component(c), mask.clone()]);
    let mut report = Report::default();
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let back = crate::sch::sheet(&mut Project::new("scratch"), &doc, "Main.SchDoc", &mut vec![]);
    let pins = back.items.iter().find_map(|i| if let Kind::Component(c) = &i.kind { Some(&c.symbol.pins) } else { None }).unwrap();
    assert_eq!((pins[0].hidden_net.as_deref(), pins[1].hidden_net.as_deref()), (Some("+3V3"), None));
    assert!(back.items.iter().any(|i| i.kind == mask));
}

fn hidden_pin_part(designator: &str, number: &str, name: &str, x: i64, uid: &str, electrical: PinType) -> Component {
    let mut c = part();
    c.designator = designator.into();
    c.unique_id = uid.into();
    c.placement.at = pt(x, 25_400_000);
    let p = &mut c.symbol.pins[0];
    (p.number, p.name, p.hidden, p.electrical) = (number.into(), name.into(), true, electrical);
    c.symbol.pins.truncate(1);
    c
}

fn digit_pins_project(imported: u32) -> Project {
    let mut sheet = one_sheet(vec![
        Kind::Component(hidden_pin_part("R1", "5", "5", 0, "AAAAAAAA", PinType::Passive)),
        Kind::Component(hidden_pin_part("R2", "5", "5", 10_000_000, "AAAAAAAB", PinType::Passive)),
        Kind::Component(hidden_pin_part("R3", "1", "GND", 20_000_000, "AAAAAAAC", PinType::Power)),
        Kind::Component(hidden_pin_part("R4", "1", "GND", 30_000_000, "AAAAAAAD", PinType::Power)),
    ]);
    sheet.imported = imported;
    let mut p = Project::new("scratch");
    p.sheets.push(sheet.into());
    p
}

#[test]
fn digit_named_hidden_pins_do_not_join_in_a_new_altium_sheet() {
    let project = digit_pins_project(0);
    let sheet = &*project.sheets[0];
    let bytes = sheet_doc(sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let mut back = Project::new("scratch");
    let sheet = crate::sch::sheet(&mut back, &doc, "Main.SchDoc", &mut vec![]);
    back.sheets.push(sheet.into());
    let net = coppercraft_connect::netlist(&back);
    assert_eq!((net.net_of("R1", "5"), net.net_of("R2", "5")), (None, None));
    assert_eq!(net.net_of("R3", "1"), Some("GND"));
    assert_eq!(net.net_of("R3", "1"), net.net_of("R4", "1"));
}

#[test]
fn an_imported_sheets_digit_named_hidden_pin_exports_as_before() {
    let project = digit_pins_project(1);
    let sheet = &*project.sheets[0];
    let bytes = sheet_doc(sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let mut back = Project::new("scratch");
    let sheet = crate::sch::sheet(&mut back, &doc, "Main.SchDoc", &mut vec![]);
    back.sheets.push(sheet.into());
    let net = coppercraft_connect::netlist(&back);
    assert_eq!(net.net_of("R1", "5"), Some("5"));
    assert_eq!(net.net_of("R1", "5"), net.net_of("R2", "5"));
}

#[test]
fn a_new_ports_colours_are_written() {
    let port = Port { at: pt(0, 0), name: "SIG".into(), io: PortIo::Input, width: 15_240_000, height: 2_540_000, vertical: false, text_color: Some(0x11_2233), ..Default::default() };
    let mut sheet = one_sheet(vec![Kind::Port(port)]);
    (sheet.items[0].style.color, sheet.items[0].style.fill) = (Some(0xFF_0000), Some(0x00_FF00));
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let mut p = Project::new("scratch");
    let back = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    assert_eq!((back.items[0].style.color, back.items[0].style.fill), (Some(0xFF_0000), Some(0x00_FF00)));
    assert!(matches!(&back.items[0].kind, Kind::Port(p) if p.text_color == Some(0x11_2233)));
    // The same colours changed on the imported port go back to its record.
    let (mut doc, mut edited) = (doc, back);
    (edited.items[0].style.color, edited.items[0].style.fill) = (Some(0x00_00FF), None);
    let Kind::Port(q) = &mut edited.items[0].kind else { panic!("a port") };
    q.text_color = Some(0x33_2211);
    let mut report = Report::default();
    crate::writeback::sch::write_sheet(&p, &p, &edited, &mut doc, &mut added::Added::new(&p, &[]), &mut report);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let again = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    assert_eq!((&again.items[0].kind, again.items[0].style.color, again.items[0].style.fill), (&edited.items[0].kind, Some(0x00_00FF), None));
}

#[test]
fn gost_power_ports_and_label_and_note_options_survive_a_round_trip() {
    use coppercraft_model::sch::{FrameStyle, TextFrame};
    // A power port's text is written in the sheet's own font.
    let sheet_font = coppercraft_model::sch::Font { size: 2_540_000, face: coppercraft_model::pcb::TextFont::TrueType { family: "Times New Roman".into(), bold: false, italic: false } };
    let mut kinds: Vec<Kind> = [PowerStyle::GostArrow, PowerStyle::GostPowerGround, PowerStyle::GostEarth, PowerStyle::GostBar]
        .iter()
        .enumerate()
        .map(|(i, &style)| Kind::PowerPort(PowerPort { at: pt(i as i64 * 5_080_000, 0), net: format!("G{i}"), style, angle: 90.0, show_net: true, label: Default::default(), font: sheet_font.clone() }))
        .collect();
    let font = coppercraft_model::pcb::TextFont::TrueType { family: "Arial".into(), bold: true, italic: false };
    kinds.push(Kind::NetLabel(Label { at: pt(0, 25_400_000), text: "SDA".into(), angle: 0.0, size: 2_540_000, justify: Justify::TopRight, font: font.clone() }));
    kinds.push(Kind::TextFrame(TextFrame {
        a: pt(0, 60_960_000), b: pt(30_480_000, 40_640_000), text: "Check".into(), size: 2_540_000, border: true, fill: true, note: true, author: "TH".into(), font, color: Some(0x11_2233),
        style: FrameStyle { underline: true, collapsed: true, border_color: Some(0x44_5566), fill_color: Some(0x77_8899), ..Default::default() },
    }));
    let mut report = Report::default();
    let bytes = sheet_doc(&one_sheet(kinds.clone()), &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let codes: Vec<_> = doc.objects().iter().filter(|r| r.kind() == Some(T::PowerPort)).map(|r| r.get_i64("STYLE")).collect();
    assert_eq!(codes, [Some(7), Some(8), Some(9), Some(10)]);
    let back = crate::sch::sheet(&mut Project::new("back"), &doc, "Main.SchDoc", &mut vec![]);
    assert_eq!(back.items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>(), kinds);
}

#[test]
fn an_imported_notes_move_colour_and_alignment_go_back() {
    use coppercraft_model::sch::TextFrame;
    let note = TextFrame { a: pt(0, 20_320_000), b: pt(30_480_000, 0), text: "Line one\nLine two".into(), size: 2_032_000, border: true, fill: true, note: true, author: "TH".into(), font: Default::default(), color: None, style: Default::default() };
    let sheet = one_sheet(vec![Kind::TextFrame(note)]);
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let mut doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let mut p = Project::new("scratch");
    let mut edited = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let Kind::TextFrame(f) = &mut edited.items[0].kind else { panic!("a note") };
    (f.a, f.b) = (f.a + pt(2_540_000, 5_080_000), f.b + pt(2_540_000, 5_080_000));
    (f.color, f.style.align) = (Some(0x11_22_33), coppercraft_model::sch::FrameAlign::Right);
    let want = f.clone();
    let mut report = Report::default();
    crate::writeback::sch::write_sheet(&p, &p, &edited, &mut doc, &mut added::Added::new(&p, &[]), &mut report);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let back = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    assert_eq!(back.items[0].kind, Kind::TextFrame(want));
}

#[test]
fn a_text_frames_colours_and_wrap_are_written_and_an_object_style_change_is_reported() {
    use coppercraft_model::sch::TextFrame;
    let note = TextFrame { a: pt(0, 20_320_000), b: pt(30_480_000, 0), text: "Note".into(), size: 2_032_000, border: true, fill: true, note: false, author: String::new(), font: Default::default(), color: None, style: Default::default() };
    let bytes = sheet_doc(&one_sheet(vec![Kind::TextFrame(note)]), &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let mut doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let mut p = Project::new("scratch");
    let mut edited = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let Kind::TextFrame(f) = &mut edited.items[0].kind else { panic!("a frame") };
    (f.style.border_color, f.style.fill_color, f.style.no_wrap) = (Some(0xFF_0000), Some(0x00_FF00), true);
    let mut report = Report::default();
    crate::writeback::sch::write_sheet(&p, &p, &edited, &mut doc, &mut added::Added::new(&p, &[]), &mut report);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let frame = doc.objects().iter().find(|r| r.location().is_some() && r.get("CORNER.X").is_some()).expect("the frame record");
    assert_eq!((frame.get_i64("COLOR"), frame.get_i64("AREACOLOR"), frame.get_bool("WORDWRAP").unwrap_or(false)), (Some(0x0000FF), Some(0x00FF00), false));
    let mut edited = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    edited.items[0].style.color = Some(0x12_3456);
    let before = doc.header.records.clone();
    let mut report = Report::default();
    crate::writeback::sch::write_sheet(&p, &p, &edited, &mut doc, &mut added::Added::new(&p, &[]), &mut report);
    assert_eq!(doc.header.records, before);
    assert!(report.warnings.len() == 1 && report.warnings[0].contains("colour, fill and line style"), "{:?}", report.warnings);
}

#[test]
fn an_untouched_project_name_label_is_not_written_back() {
    use coppercraft_model::sch::Text;
    let label = Text { at: pt(2_540_000, 2_540_000), text: "=ProjectName".into(), size: 2_540_000, angle: 0.0, justify: Default::default(), font: Default::default() };
    let bytes = sheet_doc(&one_sheet(vec![Kind::Text(label)]), &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let mut doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let imported = Project::new("Board");
    let mut p = imported.clone();
    let sheet = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    assert!(matches!(&sheet.items[0].kind, Kind::Text(t) if t.text == "=ProjectName"), "{:?}", sheet.items[0].kind);
    let before = doc.header.records.clone();
    for name in ["Board", "Renamed"] {
        p.name = name.into();
        let mut report = Report::default();
        crate::writeback::sch::write_sheet(&p, &imported, &sheet, &mut doc, &mut added::Added::new(&p, &[]), &mut report);
        assert_eq!(doc.header.records, before, "{name}");
        assert!(report.changed.is_empty() && report.warnings.is_empty(), "{name}: {:?}", report.warnings);
    }
}

#[test]
fn a_sheet_from_an_older_import_is_refused_and_nothing_written() {
    let bytes = sheet_doc(&one_sheet(vec![]), &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    let (source, out) = (dir.join("Main.SchDoc"), dir.join("out"));
    std::fs::write(&source, bytes).unwrap();
    let mut p = crate::import(&source).unwrap().project;
    assert!(crate::writeback::render(&p, &source).is_ok());
    // 0.1.0's import, whose unread fields write-back knows.
    p.sheets[0].imported = 1;
    assert!(crate::writeback::render(&p, &source).is_ok());
    p.sheets[0].imported = 0;
    let err = crate::writeback::export(&p, &source, &out).unwrap_err().to_string();
    assert!(err.contains("import it again first"), "{err}");
    assert!(!out.exists(), "nothing was written");
}

#[test]
fn a_port_without_an_alignment_is_centred_like_the_model_default() {
    assert_eq!(PortAlign::default(), PortAlign::Center);
    assert_eq!(PortAlign::from_code(0), PortAlign::default());
}

#[test]
fn editing_an_existing_ports_style_is_refused_naming_the_port() {
    let mut p = Project::new("scratch");
    let sheet = one_sheet(vec![port("CLK", 0, PortStyle::Right, PortAlign::Left, false), port("DATA", 5_080_000, PortStyle::Right, PortAlign::Left, false)]);
    let mut report = Report::default();
    let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut report).unwrap();
    let mut doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
    let mut edited = crate::sch::sheet(&mut p, &doc, "Main.SchDoc", &mut vec![]);
    let before = doc.header.records.clone();
    for it in &mut edited.items {
        if let Kind::Port(q) = &mut it.kind
            && q.name == "CLK"
        {
            q.style = PortStyle::LeftRight;
            q.align = PortAlign::Right;
        }
    }
    let mut report = Report::default();
    super::super::sch::write_sheet(&p, &p, &edited, &mut doc, &mut added::Added::new(&p, &[]), &mut report);
    assert_eq!(doc.header.records, before, "nothing was written for the refused port");
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(report.warnings[0].contains("port CLK") && report.warnings[0].contains("not written back"), "{:?}", report.warnings);
}

#[test]
fn sheet_templates_round_trip_through_the_border_flags() {
    for template in ["Standard", "Edge Border", "None"] {
        let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), template: template.into(), ..Default::default() };
        let bytes = sheet_doc(&sheet, &BTreeMap::new(), "Main.SchDoc", &BTreeMap::new(), &mut Links::default(), &mut Report::default()).unwrap();
        let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap()).unwrap();
        let back = crate::sch::sheet(&mut Project::new("scratch"), &doc, "Main.SchDoc", &mut vec![]);
        assert_eq!(back.template, template, "the border style survives export and import");
    }
}

#[test]
fn a_sheet_symbol_names_its_sheet_whatever_ending_either_has() {
    for (sheet, symbol) in [("Power.ccsch", "Power.ccsch"), ("Power.SchDoc", "Power.ccsch"), ("Power.ccsch", "Power.SchDoc")] {
        let mut p = Project::new("scratch");
        let ss = coppercraft_model::sch::SheetSymbol { size: pt(10_000_000, 10_000_000), name: "Power".into(), file: symbol.into(), ..Default::default() };
        p.sheets.push(one_sheet(vec![Kind::SheetSymbol(ss)]).into());
        p.sheets.push(Sheet { name: "Power".into(), file: sheet.into(), ..Default::default() }.into());
        let (files, _) = render_new(&p).unwrap();
        let main = &files.iter().find(|f| f.0 == "Main.SchDoc").unwrap().1;
        let doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(main).unwrap()).unwrap();
        let back = crate::sch::sheet(&mut Project::new("scratch"), &doc, "Main.SchDoc", &mut vec![]);
        let named: Vec<&str> = back.items.iter().filter_map(|i| if let Kind::SheetSymbol(s) = &i.kind { Some(s.file.as_str()) } else { None }).collect();
        assert_eq!(named, ["Power.SchDoc"], "{sheet} {symbol}");
        assert!(files.iter().any(|f| f.0 == "Power.SchDoc"));
    }
}
