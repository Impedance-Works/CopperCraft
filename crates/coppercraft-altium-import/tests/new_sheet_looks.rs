//! The colours, line styles, fonts and paper of a new sheet, as the design has them, and Altium's own
//! where it has none (#77).

use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{Record, RecordType as T, SchDoc};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export, export_new};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::params::ParamText;
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch::{Component, Dash, Font, Item, Kind, Label, ParameterSet, Pin, PinType, PowerPort, Shape, Sheet, SheetEntry, SheetSymbol, Style, Symbol, Text};
use coppercraft_model::{Id, Param, Project};
use std::path::PathBuf;

const STEP: i64 = 254_000;

/// An empty folder that is deleted when the test is done.
#[allow(dead_code)]
struct Folder(PathBuf, tempfile::TempDir);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
        Folder(dir.path().to_path_buf(), dir)
    }
}

fn item(kind: Kind, style: Style) -> Item {
    Item { id: Id::default(), origin: None, style, kind }
}

fn plain(kind: Kind) -> Item {
    item(kind, Style::default())
}

fn sheet(items: Vec<Item>) -> Sheet {
    Sheet { name: "Top".into(), file: "Top.SchDoc".into(), size: pt(1000 * STEP, 800 * STEP), items: items.into_iter().map(Into::into).collect(), params: vec![Param { name: "Title".into(), value: "T".into() }], ..Default::default() }
}

fn project(sheet: Sheet) -> Project {
    let mut p = Project::new("P");
    p.sheets.push(sheet.into());
    p
}

/// `sheet` as a new file, and as it is read back from it.
fn written(name: &str, s: Sheet) -> (SchDoc, Sheet) {
    let dir = Folder::new(name);
    export_new(&project(s), &dir.0).unwrap();
    let back = import(&dir.0.join("P.PrjPcb")).unwrap().project;
    let bytes = std::fs::read(dir.0.join("Top.SchDoc")).unwrap();
    (SchDoc::from_compound(Compound::from_bytes(&bytes).unwrap()).unwrap(), (*back.sheets[0]).clone())
}

fn of(doc: &SchDoc, t: T) -> Vec<&Record> {
    doc.objects().iter().filter(|r| r.kind() == Some(t)).collect()
}

fn texts(r: &Record, keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| r.get_str(k).unwrap_or_else(|| format!("no {k}"))).collect()
}

/// The look of the font `r` names under `key`: name, size and rotation.
fn font(doc: &SchDoc, r: &Record, key: &str) -> Vec<String> {
    let n = r.get_i64(key).unwrap();
    texts(&doc.objects()[0], &[&format!("FONTNAME{n}"), &format!("SIZE{n}"), &format!("ROTATION{n}")])
}

fn rect(filled: bool) -> Shape {
    Shape::Rect { a: pt(0, 0), b: pt(10 * STEP, 10 * STEP), width: STEP, filled }
}

fn line() -> Shape {
    Shape::Polyline { points: vec![pt(0, 0), pt(10 * STEP, 0)], width: STEP }
}

fn text(angle: f64) -> Text {
    Text { at: pt(0, 0), text: "Note".into(), size: 10 * STEP, angle, justify: Default::default(), font: Default::default() }
}

/// Red, green and blue differ, so that Altium's turned order shows.
const INK: u32 = 0x11_2233;
const INK_ALTIUM: &str = "3351057";

fn looks() -> Vec<(Shape, Style)> {
    let ink = Style { color: Some(INK), ..Default::default() };
    vec![
        (line(), Style { dash: Dash::Dotted, ..ink }),
        (line(), Style { color: Some(0), ..Default::default() }),
        (rect(false), Style { hollow: true, ..ink }),
        (rect(false), Style { fill: Some(0xFF_FF00), ..ink }),
        (rect(true), Style { fill: Some(INK), ..Default::default() }),
        (rect(false), Style::default()),
        (Shape::Text(text(0.0)), ink),
    ]
}

/// Checks the graphics of [`looks`] in `doc`, on a sheet or in a part's symbol.
fn have_looks(doc: &SchDoc, part: bool) {
    let lines = of(doc, T::Polyline);
    assert_eq!(texts(lines[0], &["COLOR", "LINESTYLE", "LINESTYLEEXT"]), [INK_ALTIUM, "2", "2"]);
    // Altium leaves black out, as any 0.
    assert_eq!(texts(lines[1], &["COLOR", "LINESTYLE"]), ["no COLOR", "no LINESTYLE"]);
    let boxes: Vec<_> = of(doc, T::Rectangle).iter().map(|r| texts(r, &["COLOR", "ISSOLID", "AREACOLOR"])).collect();
    if part {
        assert_eq!(boxes, [[INK_ALTIUM, "no ISSOLID", "11599871"], [INK_ALTIUM, "T", "65535"], ["128", "T", INK_ALTIUM], ["128", "T", "11599871"]]);
    } else {
        assert_eq!(boxes, [[INK_ALTIUM, "no ISSOLID", "16773352"], [INK_ALTIUM, "T", "65535"], ["16711680", "T", INK_ALTIUM], ["16711680", "no ISSOLID", "16773352"]]);
    }
    assert_eq!(texts(of(doc, T::Label)[0], &["COLOR"]), [INK_ALTIUM]);
}

#[test]
fn graphics_of_a_sheet_keep_their_colours() {
    let items = looks().into_iter().map(|(s, style)| item(Kind::Shape(s), style)).collect();
    let (doc, back) = written("graphics", sheet(items));
    have_looks(&doc, false);
    let styles: Vec<Style> = back.items.iter().map(|i| i.style).collect();
    let was: Vec<Style> = looks().into_iter().map(|l| l.1).collect();
    assert_eq!((styles[0].dash, styles[0].color, styles[1].color), (Dash::Dotted, Some(INK), Some(0)));
    assert_eq!(styles[2..4], was[2..4]);
    assert_eq!(styles[4].fill, Some(INK));
}

fn component(symbol: Symbol, rotation: f64) -> Component {
    let shown = |name: &str| ParamText { name: name.into(), at: pt(0, 20 * STEP), size: 10 * STEP, angle: 0.0, justify: Default::default(), show_name: false, font: None };
    Component {
        designator: "R1".into(),
        part: 1,
        part_count: 1,
        placement: coppercraft_model::geom::Placement { at: pt(100 * STEP, 100 * STEP), rotation, mirror: false },
        symbol,
        lib_ref: "Res".into(),
        description: String::new(),
        params: vec![Param { name: "Value".into(), value: "10k".into() }],
        footprints: vec![],
        unique_id: String::new(),
        shown: Some(vec![shown("Designator"), shown("Value")]),
        attrs: Default::default(),
    }
}

#[test]
fn graphics_of_a_part_keep_their_colours() {
    let (shapes, styles) = looks().into_iter().unzip();
    let (doc, _) = written("part", sheet(vec![plain(Kind::Component(component(Symbol { shapes, styles, ..Default::default() }, 0.0)))]));
    have_looks(&doc, true);
}

/// The shapes without a colour of their own, drawn as the screen draws them.
fn uncoloured_shapes() -> Vec<Shape> {
    vec![
        Shape::Line { a: pt(0, 0), b: pt(10 * STEP, 0), width: STEP },
        Shape::Arc { arc: coppercraft_model::geom::Arc { centre: pt(0, 0), radius: 10 * STEP, start: 0.0, sweep: 90.0 }, width: STEP },
        Shape::Polygon { points: vec![pt(0, 0), pt(10 * STEP, 0), pt(5 * STEP, 5 * STEP)], width: STEP, filled: false },
        Shape::Rect { a: pt(0, 0), b: pt(10 * STEP, 10 * STEP), width: STEP, filled: false },
    ]
}

/// Blue and dark red as the screen draws shapes, and as Altium stores them.
const DRAWING: u32 = 0x0000FF;
const BODY_LINE: u32 = 0x800000;
const DRAWING_ALTIUM: i64 = 16_711_680;
const BODY_LINE_ALTIUM: i64 = 128;

#[test]
fn a_shape_without_a_colour_comes_back_as_the_screen_draws_it() {
    let want = [DRAWING, DRAWING, DRAWING, DRAWING];
    let items = uncoloured_shapes().into_iter().map(|s| plain(Kind::Shape(s))).collect();
    let (doc, back) = written("sheet-colours", sheet(items));
    let colours: Vec<Option<i64>> = [T::Line, T::Arc, T::Polygon, T::Rectangle].iter().map(|&t| of(&doc, t)[0].get_i64("COLOR")).collect();
    assert_eq!(colours, [Some(DRAWING_ALTIUM); 4]);
    for (i, shape) in back.items.iter().enumerate() {
        assert_eq!((shape.style.color, shape.style.fill), (Some(want[i]), None), "sheet shape {i}");
    }

    let shapes = uncoloured_shapes();
    let (doc, back) = written("part-colours", sheet(vec![plain(Kind::Component(component(Symbol { shapes, ..Default::default() }, 0.0)))]));
    let colours: Vec<Option<i64>> = [T::Line, T::Arc, T::Polygon, T::Rectangle].iter().map(|&t| of(&doc, t)[0].get_i64("COLOR")).collect();
    assert_eq!(colours, [Some(DRAWING_ALTIUM), Some(DRAWING_ALTIUM), Some(DRAWING_ALTIUM), Some(BODY_LINE_ALTIUM)]);
    let Kind::Component(c) = &back.items[0].kind else { panic!("not a part") };
    let want = [DRAWING, DRAWING, DRAWING, BODY_LINE];
    for i in 0..want.len() {
        assert_eq!(c.symbol.style(i).color, Some(want[i]), "part shape {i}");
    }
    assert_eq!(c.symbol.style(3).fill, Some(0xFFFFB0));
}

#[test]
fn a_text_without_a_colour_comes_back_as_the_screen_draws_it() {
    const DESIGNATOR: u32 = 0x000080;
    const DESIGNATOR_ALTIUM: i64 = 8_388_608;
    let (doc, back) = written("sheet-text-colour", sheet(vec![plain(Kind::Shape(Shape::Text(text(0.0))))]));
    assert_eq!(of(&doc, T::Label)[0].get_i64("COLOR"), Some(DESIGNATOR_ALTIUM));
    assert_eq!(back.items[0].style.color, Some(DESIGNATOR));

    let symbol = Symbol { shapes: vec![Shape::Text(text(0.0))], ..Default::default() };
    let (doc, back) = written("part-text-colour", sheet(vec![plain(Kind::Component(component(symbol, 0.0)))]));
    assert_eq!(of(&doc, T::Label)[0].get_i64("COLOR"), Some(DESIGNATOR_ALTIUM));
    let Kind::Component(c) = &back.items[0].kind else { panic!("not a part") };
    assert_eq!(c.symbol.style(0).color, Some(DESIGNATOR));
}

#[test]
fn a_shape_with_its_own_colour_keeps_it() {
    let styles = || vec![Style { color: Some(INK), ..Default::default() }, Style { color: Some(INK), fill: Some(0xFF_FF00), ..Default::default() }];
    let shapes = || vec![Shape::Line { a: pt(0, 0), b: pt(10 * STEP, 0), width: STEP }, Shape::Rect { a: pt(0, 0), b: pt(10 * STEP, 10 * STEP), width: STEP, filled: true }];
    let items = shapes().into_iter().zip(styles()).map(|(s, style)| item(Kind::Shape(s), style)).collect();
    let (_, back) = written("sheet-own-colour", sheet(items));
    assert_eq!(back.items[0].style.color, Some(INK));
    assert_eq!((back.items[1].style.color, back.items[1].style.fill), (Some(INK), Some(0xFF_FF00)));
    let (_, back) = written("part-own-colour", sheet(vec![plain(Kind::Component(component(Symbol { shapes: shapes(), styles: styles(), ..Default::default() }, 0.0)))]));
    let Kind::Component(c) = &back.items[0].kind else { panic!("not a part") };
    assert_eq!(c.symbol.style(0).color, Some(INK));
    assert_eq!((c.symbol.style(1).color, c.symbol.style(1).fill), (Some(INK), Some(0xFF_FF00)));
}

#[test]
fn a_second_export_over_default_shape_colours_changes_nothing() {
    let dir = Folder::new("shape-colours-again");
    let items = uncoloured_shapes().into_iter().map(|s| plain(Kind::Shape(s))).collect();
    let part = plain(Kind::Component(component(Symbol { shapes: uncoloured_shapes(), ..Default::default() }, 0.0)));
    let p = project(sheet(vec![items, vec![part]].into_iter().flatten().collect()));
    let first = dir.0.join("first");
    export_new(&p, &first).unwrap();
    let first_bytes = std::fs::read(first.join("Top.SchDoc")).unwrap();
    let back = import(&first.join("P.PrjPcb")).unwrap().project;
    let second = dir.0.join("second");
    let r = export(&back, &first.join("P.PrjPcb"), &second).unwrap();
    assert!(r.added.is_empty() && r.changed.is_empty() && r.warnings.is_empty(), "{:?} {:?} {:?}", r.added, r.changed, r.warnings);
    assert_eq!(std::fs::read(second.join("Top.SchDoc")).unwrap(), first_bytes, "exporting the read-back sheet again changes nothing");
    let mut open = back.clone();
    for item in &mut open.sheets[0].items {
        item.style = Style::default();
    }
    let again = dir.0.join("again");
    let r = export(&open, &first.join("P.PrjPcb"), &again).unwrap();
    assert!(r.added.is_empty() && r.changed.is_empty() && r.warnings.is_empty(), "{:?} {:?} {:?}", r.added, r.changed, r.warnings);
    assert_eq!(std::fs::read(again.join("Top.SchDoc")).unwrap(), first_bytes, "writing back with default colours changes nothing");
}

/// Altium turns the font of a text that reads upwards, and a net label's by the way it is turned.
#[test]
fn a_turned_text_has_a_turned_font() {
    let label = |angle: f64| plain(Kind::NetLabel(Label { at: Point::ZERO, text: "N".into(), angle, size: 10 * STEP, font: Default::default(), justify: Default::default() }));
    let mut items: Vec<Item> = [0.0, 90.0, 180.0, 270.0].iter().map(|&a| plain(Kind::Shape(Shape::Text(text(a))))).collect();
    items.extend([0.0, 90.0, 270.0].map(label));
    items.push(plain(Kind::Component(component(Symbol::default(), 90.0))));
    let (doc, _) = written("turned", sheet(items));
    let turns = |t: T| of(&doc, t).iter().map(|r| font(&doc, r, "FONTID")[2].clone()).collect::<Vec<_>>();
    assert_eq!(turns(T::Label), ["no ROTATION1", "90", "no ROTATION1", "90"].map(|t| t.replace('1', &of(&doc, T::Label)[0].get_str("FONTID").unwrap())));
    assert_eq!(turns(T::NetLabel)[1..], ["90", "270"]);
    assert_eq!(turns(T::Designator), ["90"]);
    let value = of(&doc, T::Parameter).into_iter().find(|r| r.get_str("NAME").as_deref() == Some("Value")).unwrap();
    assert_eq!(font(&doc, value, "FONTID")[2], "90");
}

/// What Altium gives an object that has no colour of its own here.
#[test]
fn objects_have_altiums_usual_colours() {
    let symbol = SheetSymbol { name: "Child".into(), file: "Child.SchDoc".into(), at: pt(100 * STEP, 500 * STEP), size: pt(100 * STEP, 50 * STEP), entries: vec![SheetEntry { name: "OUT".into(), offset: 10 * STEP, ..Default::default() }], ..Default::default() };
    let set = ParameterSet { name: "PAIR".into(), params: vec![Param { name: "DifferentialPair".into(), value: "True".into() }], ..Default::default() };
    let (doc, _) = written("usual", sheet(vec![plain(Kind::Junction { at: Point::ZERO }), plain(Kind::NoErc { at: Point::ZERO, violation: None }), plain(Kind::SheetSymbol(symbol)), plain(Kind::ParameterSet(set)), plain(Kind::CompileMask { a: Point::ZERO, b: pt(STEP, STEP) }), plain(Kind::PowerPort(PowerPort { net: "GND".into(), ..Default::default() }))]));
    let one = |t: T, keys: &[&str]| texts(of(&doc, t)[0], keys);
    assert_eq!(one(T::Junction, &["COLOR"]), ["128"]);
    assert_eq!(one(T::NoErc, &["COLOR", "SYMBOL", "ISACTIVE", "SUPPRESSALL"]), ["255", "Thin Cross", "T", "T"]);
    assert_eq!(one(T::SheetSymbol, &["COLOR", "AREACOLOR", "ISSOLID", "SYMBOLTYPE"]), ["128", "8454016", "T", "Normal"]);
    assert_eq!(one(T::SheetEntry, &["COLOR", "AREACOLOR", "TEXTCOLOR", "TEXTFONTID", "TEXTSTYLE", "ARROWKIND"]), ["128", "8454143", "128", "1", "Full", "Block & Triangle"]);
    assert_eq!(one(T::SheetName, &["COLOR", "OWNERPARTID"]), ["8388608", "-1"]);
    assert_eq!(one(T::FileName, &["COLOR", "OWNERPARTID"]), ["8388608", "-1"]);
    assert_eq!(one(T::WarningSign, &["COLOR"]), ["255"]);
    assert_eq!(one(T::CompileMask, &["COLOR", "AREACOLOR"]), ["128", "16448250"]);
    assert_eq!(one(T::PowerPort, &["COLOR", "FONTID"]), ["128", "1"]);
    // The parameters of the set and of the sheet.
    for p in of(&doc, T::Parameter) {
        assert_eq!(texts(p, &["COLOR", "FONTID"]), ["8388608", "1"]);
    }
}

#[test]
fn objects_keep_colours_of_their_own() {
    let ink = Style { color: Some(INK), fill: Some(0xFF_FF00), ..Default::default() };
    let symbol = SheetSymbol { name: "Child".into(), file: "Child.SchDoc".into(), size: pt(100 * STEP, 50 * STEP), ..Default::default() };
    let kinds = [Kind::Junction { at: Point::ZERO }, Kind::NoErc { at: Point::ZERO, violation: None }, Kind::ParameterSet(ParameterSet::default()), Kind::BusEntry { a: Point::ZERO, b: pt(STEP, STEP) }, Kind::SheetSymbol(symbol)];
    let (doc, _) = written("own", sheet(kinds.into_iter().map(|k| item(k, ink)).collect()));
    for t in [T::Junction, T::NoErc, T::WarningSign, T::BusEntry, T::SheetSymbol] {
        assert_eq!(texts(of(&doc, t)[0], &["COLOR"]), [INK_ALTIUM], "{t:?}");
    }
    assert_eq!(texts(of(&doc, T::SheetSymbol)[0], &["AREACOLOR"]), ["65535"]);
}

/// Black is a colour of its own, not an absent one, and blankets and masks keep theirs too.
#[test]
fn black_and_directive_colours_survive_a_new_export() {
    let black = Style { color: Some(0), ..Default::default() };
    let symbol = SheetSymbol { name: "Child".into(), file: "Child.SchDoc".into(), size: pt(100 * STEP, 50 * STEP), ..Default::default() };
    let blanket = coppercraft_model::sch::Blanket { points: vec![pt(0, 0), pt(100 * STEP, 0), pt(100 * STEP, 100 * STEP)], ..Default::default() };
    let items = vec![
        item(Kind::Junction { at: Point::ZERO }, black),
        item(Kind::NoErc { at: Point::ZERO, violation: None }, black),
        // Clear of the blanket: on its edge it would be the blanket's own.
        item(Kind::ParameterSet(ParameterSet { at: pt(300 * STEP, 300 * STEP), ..Default::default() }), black),
        item(Kind::BusEntry { a: Point::ZERO, b: pt(STEP, STEP) }, black),
        item(Kind::SheetSymbol(symbol), Style { color: Some(0), fill: Some(0), ..Default::default() }),
        item(Kind::Blanket(blanket), Style { color: Some(INK), fill: Some(0), dash: Dash::Dotted, ..Default::default() }),
        item(Kind::CompileMask { a: Point::ZERO, b: pt(STEP, STEP) }, Style { color: Some(INK), fill: Some(0), ..Default::default() }),
    ];
    let mut s = sheet(items);
    s.frame.sheet_color = Some(0);
    let (doc, back) = written("blacks", s);
    let get = |r: &Record, k: &str| r.get_i64(k);
    let one = |t: T| of(&doc, t)[0];
    assert_eq!(get(&doc.objects()[0], "AREACOLOR"), Some(0));
    assert_eq!(get(one(T::Junction), "COLOR"), Some(0));
    assert_eq!(get(one(T::NoErc), "COLOR"), Some(0));
    assert_eq!(get(one(T::WarningSign), "COLOR"), Some(0));
    assert_eq!(get(one(T::BusEntry), "COLOR"), Some(0));
    assert_eq!((get(one(T::SheetSymbol), "COLOR"), get(one(T::SheetSymbol), "AREACOLOR")), (Some(0), Some(0)));
    let ink = INK_ALTIUM.parse::<i64>().unwrap();
    assert_eq!((get(one(T::Blanket), "COLOR"), get(one(T::Blanket), "AREACOLOR"), get(one(T::Blanket), "LINESTYLE")), (Some(ink), Some(0), Some(2)));
    assert_eq!((get(one(T::CompileMask), "COLOR"), get(one(T::CompileMask), "AREACOLOR"), one(T::CompileMask).get_bool("ISSOLID")), (Some(ink), Some(0), Some(true)));
    assert_eq!(back.frame.sheet_color, Some(0));
    let style = |is: fn(&Kind) -> bool| back.items.iter().find(|i| is(&i.kind)).unwrap().style;
    for is in [|k: &Kind| matches!(k, Kind::Junction { .. }), |k: &Kind| matches!(k, Kind::NoErc { .. }), |k: &Kind| matches!(k, Kind::ParameterSet(_)), |k: &Kind| matches!(k, Kind::BusEntry { .. })] {
        assert_eq!(style(is).color, Some(0));
    }
    let of_symbol = style(|k| matches!(k, Kind::SheetSymbol(_)));
    assert_eq!((of_symbol.color, of_symbol.fill), (Some(0), Some(0)));
    let of_blanket = style(|k| matches!(k, Kind::Blanket(_)));
    assert_eq!((of_blanket.color, of_blanket.fill, of_blanket.dash), (Some(INK), Some(0), Dash::Dotted));
    let of_mask = style(|k| matches!(k, Kind::CompileMask { .. }));
    assert_eq!((of_mask.color, of_mask.fill), (Some(INK), Some(0)));
}

/// A blanket drawn here, with no looks of its own, is dashed and filled as Altium draws a new one.
#[test]
fn a_plain_blanket_is_written_dashed_and_filled() {
    let blanket = coppercraft_model::sch::Blanket { points: vec![pt(0, 0), pt(100 * STEP, 0), pt(100 * STEP, 100 * STEP)], ..Default::default() };
    let (doc, _) = written("plain-blanket", sheet(vec![plain(Kind::Blanket(blanket))]));
    let r = of(&doc, T::Blanket)[0];
    assert_eq!((r.get_i64("LINESTYLE"), r.get_bool("ISSOLID")), (Some(1), Some(true)));
}

/// The system font is the first one, which everything without a font of its own uses.
#[test]
fn the_first_font_is_the_system_font() {
    let system_font = Font { size: 12 * 254_000, face: TextFont::TrueType { family: "Arial".into(), bold: true, italic: false } };
    let (doc, back) = written("system", Sheet { system_font: system_font.clone(), ..sheet(vec![]) });
    assert_eq!(texts(&doc.objects()[0], &["SYSTEMFONT", "FONTNAME1", "SIZE1", "BOLD1"]), ["1", "Arial", "12", "T"]);
    assert_eq!(back.system_font, system_font);
}

/// A text or pin with no face of its own is written in the sheet's system face, and a part's
/// designator or comment in the face chosen for it.
#[test]
fn part_texts_and_pins_use_the_sheet_system_font_unless_chosen() {
    let arial = TextFont::TrueType { family: "Arial".into(), bold: false, italic: false };
    let pin = Pin { number: "1".into(), name: "A".into(), at: Point::ZERO, length: 10 * STEP, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 5 * STEP, name_size: 6 * STEP, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
    let mut c = component(Symbol { pins: vec![pin], ..Default::default() }, 0.0);
    let bold = TextFont::TrueType { family: "Arial".into(), bold: true, italic: false };
    coppercraft_model::part_text::set(&mut c, coppercraft_model::part_text::DESIGNATOR_TEXT, &coppercraft_model::part_text::PartText { font: bold, ..Default::default() });
    let (doc, _) = written("part-fonts", Sheet { system_font: Font { size: 10 * STEP, face: arial }, ..sheet(vec![plain(Kind::Component(c))]) });
    let value = of(&doc, T::Parameter).into_iter().find(|r| r.get_str("NAME").as_deref() == Some("Value")).unwrap();
    assert_eq!(font(&doc, value, "FONTID")[..2].join(" "), "Arial 10");
    let designator = of(&doc, T::Designator)[0];
    let id = designator.get_str("FONTID").unwrap();
    assert_eq!(font(&doc, designator, "FONTID")[..2].join(" "), "Arial 10");
    assert_eq!(doc.objects()[0].get_bool(&format!("BOLD{id}")), Some(true));
    assert_eq!([font(&doc, of(&doc, T::Pin)[0], "DESIGNATOR_CUSTOMFONTID")[..2].join(" "), font(&doc, of(&doc, T::Pin)[0], "NAME_CUSTOMFONTID")[..2].join(" ")], ["Arial 5", "Arial 6"]);
}

#[test]
fn a_standard_paper_size_is_named() {
    let head = |name: &str, s: Sheet| {
        let (doc, back) = written(name, s.clone());
        assert_eq!(back.size, s.size, "{name}");
        texts(&doc.objects()[0], &["USECUSTOMSHEET", "SHEETSTYLE", "WORKSPACEORIENTATION"])
    };
    let sized = |x: i64, y: i64| Sheet { size: pt(x * STEP, y * STEP), ..sheet(vec![]) };
    assert_eq!(head("a4", sized(1150, 760)), ["no USECUSTOMSHEET", "no SHEETSTYLE", "no WORKSPACEORIENTATION"]);
    assert_eq!(head("a3 upright", sized(1110, 1550)), ["no USECUSTOMSHEET", "1", "1"]);
    assert_eq!(head("custom", sized(1000, 800)), ["T", "no SHEETSTYLE", "no WORKSPACEORIENTATION"]);
    // Zones of its own are only a custom sheet's.
    let mut zoned = sized(1150, 760);
    (zoned.frame.x_zones, zoned.frame.y_zones, zoned.frame.margin) = (3, 2, 30 * STEP);
    assert_eq!(head("zoned", zoned), ["T", "no SHEETSTYLE", "no WORKSPACEORIENTATION"]);
}

/// The templates Altium reads from its border flags survive a new export, with or without the
/// border lines.
#[test]
fn sheet_templates_survive_a_new_export() {
    for (template, hide_border) in [("Standard", false), ("Standard", true), ("Edge Border", false), ("None", false)] {
        let mut s = sheet(vec![]);
        s.template = template.into();
        s.frame.hide_border = hide_border;
        let (doc, back) = written("templates", s);
        assert_eq!((back.template.as_str(), back.frame.hide_border), (template, hide_border));
        let h = &doc.objects()[0];
        assert_eq!(h.get_bool("BORDERON").unwrap_or(false), template != "None" && !hide_border);
        assert_eq!(h.get_bool("TITLEBLOCKON").unwrap_or(false), template == "Standard");
    }
}

/// Shown part texts and pins keep their own fonts in a new sheet, and read back the same.
#[test]
fn part_text_and_pin_fonts_are_written_to_new_sheets() {
    let sans = TextFont::TrueType { family: "Arial".into(), bold: true, italic: false };
    let mono = TextFont::TrueType { family: "JetBrains Mono".into(), bold: false, italic: true };
    let pin = Pin {
        number: "1".into(), name: "A".into(), at: Point::ZERO, length: 10 * STEP, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false,
        part: 0, number_size: 5 * STEP, name_size: 6 * STEP, name_font: Some(sans.clone()), number_font: Some(mono.clone()), hidden_net: None, no_connect: false, own_name: None,
    };
    let mut c = component(Symbol { pins: vec![pin], ..Default::default() }, 0.0);
    if let Some(shown) = &mut c.shown {
        shown[0].font = Some(sans.clone());
        shown[1].font = Some(mono.clone());
    }
    let (doc, back) = written("part-fonts", sheet(vec![plain(Kind::Component(c))]));
    let designator = of(&doc, T::Designator)[0];
    assert_eq!(font(&doc, designator, "FONTID")[..2].join(" "), "Arial 10");
    let value = of(&doc, T::Parameter).into_iter().find(|r| r.get_str("NAME").as_deref() == Some("Value")).unwrap();
    assert_eq!(font(&doc, value, "FONTID")[..2].join(" "), "Courier New 10");
    let pin = of(&doc, T::Pin)[0];
    assert_eq!(font(&doc, pin, "DESIGNATOR_CUSTOMFONTID")[..2].join(" "), "Courier New 5");
    assert_eq!(font(&doc, pin, "NAME_CUSTOMFONTID")[..2].join(" "), "Arial 6");
    let Kind::Component(c) = &back.items[0].kind else { panic!("not a part") };
    let shown = c.shown.as_ref().unwrap();
    assert_eq!((&shown[0].font, &shown[1].font), (&Some(sans.clone()), &Some(mono.clone())));
    assert_eq!((&c.symbol.pins[0].name_font, &c.symbol.pins[0].number_font), (&Some(sans), &Some(mono)));
}

/// A shown text and a pin that name no font draw in the sheet's system font, so they are written
/// in it, and read back drawing the same.
#[test]
fn part_texts_and_pins_with_no_font_are_written_in_the_system_font() {
    let arial = TextFont::TrueType { family: "Arial".into(), bold: false, italic: false };
    let pin = Pin {
        number: "1".into(), name: "A".into(), at: Point::ZERO, length: 10 * STEP, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false,
        part: 0, number_size: 5 * STEP, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None,
    };
    let c = component(Symbol { pins: vec![pin], ..Default::default() }, 0.0);
    let mut s = sheet(vec![plain(Kind::Component(c))]);
    s.system_font = coppercraft_model::sch::Font { size: 10 * STEP, face: arial.clone() };
    let system = s.system_font.clone();
    let (doc, back) = written("system-face", s);
    let value = of(&doc, T::Parameter).into_iter().find(|r| r.get_str("NAME").as_deref() == Some("Value")).unwrap();
    assert_eq!(font(&doc, value, "FONTID")[..2].join(" "), "Arial 10");
    assert_eq!(font(&doc, of(&doc, T::Pin)[0], "DESIGNATOR_CUSTOMFONTID")[..2].join(" "), "Arial 5");
    let Kind::Component(c) = &back.items[0].kind else { panic!("not a part") };
    for text in c.shown.iter().flatten() {
        assert_eq!(coppercraft_model::params::param_font(text, &back.system_font.face), arial, "{}", text.name);
    }
    assert_eq!(c.symbol.pins[0].number_face(&system), &arial);
    assert_eq!(c.symbol.pins[0].name_face(&system), &arial);
}

/// Appended to a sheet that is there, every font number is that sheet's own.
#[test]
fn an_object_added_to_a_sheet_names_the_fonts_of_that_sheet() {
    let dir = Folder::new("added");
    let first = Text { size: 20 * STEP, ..text(0.0) };
    export_new(&project(sheet(vec![plain(Kind::Shape(Shape::Text(first)))])), &dir.0.join("in")).unwrap();
    let mut p = import(&dir.0.join("in/P.PrjPcb")).unwrap().project;
    let arial = |size: i64| Font { size: size * 254_000, face: TextFont::TrueType { family: "Arial".into(), bold: false, italic: false } };
    let symbol = SheetSymbol { name: "Child".into(), file: "Child.SchDoc".into(), at: pt(100 * STEP, 500 * STEP), size: pt(100 * STEP, 50 * STEP), entries: vec![SheetEntry { name: "OUT".into(), offset: 10 * STEP, font: arial(9), ..Default::default() }], name_font: arial(11), file_font: arial(13) };
    let pin = Pin { number: "1".into(), name: "A".into(), at: Point::ZERO, length: 10 * STEP, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 5 * STEP, name_size: 6 * STEP, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
    for (id, kind) in [Kind::SheetSymbol(symbol), Kind::Component(component(Symbol { pins: vec![pin], ..Default::default() }, 0.0))].into_iter().enumerate() {
        p.sheets[0].items.push(Item { id: Id(1 << 40 | id as u64), ..plain(kind) }.into());
    }
    export(&p, &dir.0.join("in/P.PrjPcb"), &dir.0.join("out")).unwrap();
    let doc = SchDoc::read(&dir.0.join("out/Top.SchDoc")).unwrap();
    let is = |t: T, key: &str| font(&doc, of(&doc, t)[0], key)[..2].join(" ");
    assert_eq!([is(T::SheetName, "FONTID"), is(T::FileName, "FONTID"), is(T::SheetEntry, "TEXTFONTID")], ["Arial 11", "Arial 13", "Arial 9"]);
    assert_eq!([is(T::Pin, "DESIGNATOR_CUSTOMFONTID"), is(T::Pin, "NAME_CUSTOMFONTID")], ["Times New Roman 5", "Times New Roman 6"]);
}
