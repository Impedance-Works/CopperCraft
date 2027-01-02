//! What a board written without an Altium original holds in the records Altium makes itself: the
//! checksum of a 3D model, the place of a body with no model, the fixed values of a text, the
//! locks of nets and polygons, and dimensions (#76). Hand-made boards only.

use coppercraft_altium::pcb::{Data, PcbDoc, Primitive, PropRecord, Record};
use coppercraft_altium_import::writeback::{Report, render_new};
use coppercraft_model::dimension::{DimFormat, DimKind, DimUnit, Dimension};
use coppercraft_model::geom::{BoardPlacement, Point, pt};
use coppercraft_model::pcb::{Board, Body, Component, Footprint, Item, Kind, Layer, Net, Pour, Text};
use coppercraft_model::{Id, Model, Param, Project};

const MIL: i64 = 25_400;

fn board() -> Board {
    Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() }
}

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, net: None, kind }
}

fn part(placement: BoardPlacement, footprint: Footprint) -> Component {
    Component { id: Id(1), origin: None, designator: "U1".into(), placement, footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }
}

fn written(b: Board, models: Vec<Model>) -> (PcbDoc, Report) {
    let mut p = Project::new("P");
    p.models = models.into();
    p.boards.push(b.into());
    let (files, report) = render_new(&p).unwrap();
    (PcbDoc::from_bytes(&files.iter().find(|f| f.0 == "B.PcbDoc").unwrap().1).unwrap(), report)
}

fn all(r: &PropRecord, keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| r.get(k).unwrap_or_else(|| format!("no {k}"))).collect()
}

/// Each byte times its place, counted from 0 but for the first, which counts once.
#[test]
fn a_model_has_the_checksum_altium_gives_it() {
    let mut b = board();
    let square = vec![pt(0, 0), pt(MIL, 0), pt(MIL, MIL), pt(0, MIL)];
    let body = Body { model: Some(Id(9)), height: MIL, ..Body::for_model(square, None) };
    b.components.push(part(BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false }, Footprint { name: "F".into(), bodies: vec![body], ..Default::default() }).into());
    let (doc, _) = written(b, vec![Model::new(Id(9), "m.step".into(), vec![1, 2, 3, 4])]);
    assert_eq!(doc.models()[0].0.get("CHECKSUM").as_deref(), Some("21"));
    assert_eq!(doc.bodies()[0].props().get("MODEL.CHECKSUM").as_deref(), Some("21"));
}

/// Altium puts one on the middle of its outline, not turned with the part.
#[test]
fn a_body_with_no_model_is_on_the_middle_of_its_outline() {
    let outline = vec![pt(100 * MIL, 0), pt(300 * MIL, 0), pt(300 * MIL, 200 * MIL), pt(100 * MIL, 200 * MIL)];
    let body = |kind: &str| Body { standoff: 10 * MIL, height: 210 * MIL, params: vec![Param { name: "MODEL.MODELTYPE".into(), value: kind.into() }], ..Body::for_model(outline.clone(), None) };
    let mut b = board();
    b.components.push(part(BoardPlacement { at: pt(1000 * MIL, 2000 * MIL), rotation: 90.0, mirror: false }, Footprint { name: "F".into(), bodies: ["0", "2", "3"].map(body).into(), ..Default::default() }).into());
    let (doc, _) = written(b, vec![]);
    let place = ["MODEL.2D.X", "MODEL.2D.Y", "MODEL.2D.ROTATION", "MODEL.3D.ROTX", "MODEL.3D.ROTY", "MODEL.3D.ROTZ", "MODEL.3D.DZ"];
    let of = |k: usize| all(&doc.bodies()[k].props(), &place);
    let at = |dz: &str| ["900mil", "2200mil", "0.000", "0.000", "0.000", "0.000", dz].map(String::from).to_vec();
    assert_eq!((of(0), of(1), of(2)), (at("0mil"), at("10mil"), at("110mil")));
    assert_eq!(all(&doc.bodies()[0].props(), &["MODEL.EXTRUDED.MINZ", "MODEL.EXTRUDED.MAXZ"]), ["10mil", "210mil"]);
    assert_eq!(all(&doc.bodies()[1].props(), &["MODEL.CYLINDER.RADIUS", "MODEL.CYLINDER.HEIGHT"]), ["100mil", "200mil"]);
    assert_eq!(all(&doc.bodies()[2].props(), &["MODEL.SPHERE.RADIUS", "MODEL.EXTRUDED.MINZ"]), ["100mil", "no MODEL.EXTRUDED.MINZ"]);
}

#[test]
fn a_text_has_the_fixed_values_altium_writes() {
    let mut b = board();
    b.items.push(item(1, Kind::Text(Text { layer: Layer::TopOverlay, at: pt(0, 0), text: "A".into(), height: MIL * 50, width: None, stroke: MIL * 5, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })).into());
    let (doc, _) = written(b, vec![]);
    let m = doc.texts()[0].prim().sub(0).to_vec();
    let long = |at: usize| i32::from_le_bytes(m[at..at + 4].try_into().unwrap());
    assert_eq!([137, 141, 145, 149].map(long), [10_500_000, 2_100_000, 200_000, 200_000]);
    assert_eq!(m[158..160], [1, 1]);
}

/// A board text's bundled font goes out under the name Altium knows it by, as on a sheet.
#[test]
fn board_text_fonts_are_written_under_altium_names() {
    use coppercraft_model::pcb::TextFont;
    let tt = |family: &str, bold| TextFont::TrueType { family: family.into(), bold, italic: false };
    let text = |font| Kind::Text(Text { layer: Layer::TopOverlay, at: Point::ZERO, text: "A".into(), height: MIL * 40, width: None, stroke: MIL * 6, angle: 0.0, mirror: false, font, text_box: None, on_baseline: false });
    let mut b = board();
    b.items.extend([tt("Liberation Sans", true), tt("JetBrains Mono", false), TextFont::Stroke].into_iter().zip(1..).map(|(font, id)| item(id, text(font)).into()));
    let (doc, _) = written(b, vec![]);
    let fonts: Vec<_> = doc.texts().iter().map(|t| t.true_type()).collect();
    assert_eq!(fonts.iter().map(|f| f.as_ref().map(|(n, b, i)| (n.as_str(), *b, *i))).collect::<Vec<_>>(), [Some(("Arial", true, false)), Some(("Courier New", false, false)), None]);
}

/// Altium opens a net with its objects free and a polygon with them locked to it.
#[test]
fn nets_and_polygons_have_altiums_locks() {
    let mut b = board();
    b.nets.push(Net { name: "GND".into() });
    let outline = vec![pt(0, 0), pt(MIL * 100, 0), pt(0, MIL * 100)];
    let pour = Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: None, order: 0, remove_islands: true, settings: Default::default(), fill: Default::default(), poured: 0 };
    b.items.push(item(1, Kind::Pour(pour)).into());
    let (doc, _) = written(b, vec![]);
    assert_eq!(doc.nets()[0].get("PRIMITIVELOCK").as_deref(), Some("FALSE"));
    assert_eq!(doc.polygons()[0].get("PRIMITIVELOCK").as_deref(), Some("TRUE"));
}

/// The dimensions as (kind in front of the record, record).
fn dimensions(doc: &PcbDoc) -> Vec<(u16, coppercraft_altium::pcb::RuleRecord)> {
    let Some(Data::Rules(all)) = doc.streams.get("Dimensions6") else { return vec![] };
    all.items.iter().map(|r| (u16::from_le_bytes([r.raw()[0], r.raw()[1]]), r.clone())).collect()
}

fn dimension(kind: DimKind, points: Vec<Point>) -> Dimension {
    Dimension::new(kind, Layer::Mechanical(1), points)
}

#[test]
fn straight_dimensions_and_leaders_are_altiums_own() {
    let mut b = board();
    let across = Dimension { offset: 100 * MIL, text_height: 60 * MIL, ..dimension(DimKind::Linear, vec![pt(0, 0), pt(1000 * MIL, 50 * MIL)]) };
    let up = Dimension { unit: DimUnit::Mil, format: DimFormat::Plain, prefix: "6x R=".into(), ..Dimension { offset: -(100 * MIL), text_height: 60 * MIL, ..dimension(DimKind::Aligned, vec![pt(0, 0), pt(0, 1000 * MIL)]) } };
    let note = Dimension { text: "R1".into(), ..dimension(DimKind::Leader, vec![pt(0, 0), pt(100 * MIL, 100 * MIL)]) };
    b.items.extend([across, up, note].into_iter().zip(1..).map(|(d, id)| item(id, Kind::Dimension(d)).into()));
    let (doc, report) = written(b, vec![]);
    let d = dimensions(&doc);
    assert_eq!(d.iter().map(|d| d.0).collect::<Vec<_>>(), [1, 1, 4]);
    let of = |k: usize, keys: &[&str]| keys.iter().map(|key| d[k].1.get(key).unwrap_or_default().trim().to_string()).collect::<Vec<_>>();
    let ends = ["REFERENCES_COUNT", "REFERENCE0PRIM", "REFERENCE0OBJECTSTRING", "REFERENCE0POINTX", "REFERENCE0POINTY", "REFERENCE1POINTX", "REFERENCE1POINTY", "X1", "Y1", "TEXTX", "TEXTY", "ANGLE"];
    assert_eq!(of(0, &ends), ["2", "-1", "NoObject", "0mil", "0mil", "1000mil", "50mil", "0mil", "100mil", "1000mil", "100mil", "0.00000000000000E+0000"]);
    assert_eq!(of(1, &ends), ["2", "-1", "NoObject", "0mil", "0mil", "0mil", "1000mil", "100mil", "0mil", "100mil", "1000mil", "9.00000000000000E+0001"]);
    // Altium writes a space there as this letter. "25.40 mm" is 8 letters of 60 mil and 12 more.
    let words = ["LAYER", "DIMENSIONKIND", "VINDEXFORSAVE", "TEXTFORMAT", "TEXTDIMENSIONUNIT", "TEXTPREFIX", "TEXTSUFFIX", "TEXTPOSITION", "TEXT1X", "TEXT1Y"];
    assert_eq!(of(0, &words), ["MECHANICAL1", "1", "0", "10", "Millimeters", "", "\u{ff}mm", "Auto", "254mil", "54mil"]);
    assert_eq!(of(1, &words)[..7], ["MECHANICAL1", "1", "1", "10", "Mils", "6x\u{ff}R=", ""]);
    assert_eq!(of(2, &words)[..8], ["MECHANICAL1", "4", "2", "R1", "Mils", "", "", "UniDirectional"]);
    assert_eq!(of(2, &["X1", "Y1", "REFERENCE1POINTX", "REFERENCE1POINTY", "SHAPE", "DOT"]), ["0mil", "0mil", "100mil", "100mil", "NONE", "FALSE"]);
    assert!(doc.tracks().is_empty() && doc.texts().is_empty());
    assert!(!report.warnings.iter().any(|w| w.contains("dimension")), "{:?}", report.warnings);
}

/// One Altium would write in a way that no file shows is drawn, and the report says so.
#[test]
fn other_dimensions_are_drawn_as_lines_and_text() {
    let mut b = board();
    let round = dimension(DimKind::Radial, vec![pt(0, 0), pt(1000 * MIL, 0)]);
    let slanted = dimension(DimKind::Aligned, vec![pt(0, 0), pt(1000 * MIL, 1000 * MIL)]);
    let note = Dimension { text: "two words".into(), ..dimension(DimKind::Leader, vec![pt(0, 0), pt(100 * MIL, 100 * MIL)]) };
    let texts: Vec<String> = [&round, &slanted, &note].iter().map(|d| d.label()).collect();
    b.items.extend([round.clone(), slanted, note].into_iter().zip(1..).map(|(d, id)| item(id, Kind::Dimension(d)).into()));
    let mut f = Footprint { name: "F".into(), ..Default::default() };
    f.items.push(item(4, Kind::Dimension(dimension(DimKind::Linear, vec![pt(0, 0), pt(1000 * MIL, 0)]))));
    b.components.push(part(BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false }, f).into());
    let (doc, report) = written(b, vec![]);
    assert!(dimensions(&doc).is_empty());
    let free: Vec<String> = doc.texts().iter().filter(|t| t.component().is_none()).map(|t| doc.text_string(t)).collect();
    assert_eq!(free, texts);
    assert!(doc.tracks().iter().any(|t| t.component() == Some(0)) && doc.tracks().iter().any(|t| t.component().is_none()));
    let said: Vec<&String> = report.warnings.iter().filter(|w| w.contains("dimension")).collect();
    assert_eq!(said.len(), 1, "{:?}", report.warnings);
    assert!(said[0].contains("4 dimensions"), "{said:?}");
}

#[test]
fn a_text_width_that_altium_cannot_hold_is_warned_about() {
    let text = |width| Text { layer: Layer::TopOverlay, at: Point::ZERO, text: "W".into(), height: 40 * MIL, width, stroke: 6 * MIL, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    let warned = |width| {
        let mut b = board();
        b.items = vec![item(1, Kind::Text(text(width))).into()];
        written(b, vec![]).1.warnings.iter().any(|w| w.contains("holds no width"))
    };
    assert!(warned(Some(80 * MIL)));
    assert!(!warned(None));
}
