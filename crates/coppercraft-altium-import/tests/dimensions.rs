//! Altium's dimensions read as dimensions, and left as they are in the file they came from.
//! Hand-made files only, with the keys real files have.

use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::{Data, PcbDoc, PropRec, PropRecord, Record, build};
use coppercraft_altium_import::{import, writeback::{export, export_new}};
use coppercraft_model::dimension::{DimFormat, DimKind, DimUnit, Dimension};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Kind, Layer};
use std::path::PathBuf;

const MIL: i64 = 25_400;

fn record(code: u8, pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut kv = vec![("LAYER", "MECHANICAL1"), ("TEXTHEIGHT", "60mil"), ("LINEWIDTH", "10mil"), ("TEXTFORMAT", "10"), ("TEXTDIMENSIONUNIT", "Millimeters"), ("TEXTPRECISION", "2")];
    for &(k, v) in pairs {
        kv.retain(|(have, _)| *have != k);
        kv.push((k, v));
    }
    let code_text = code.to_string();
    kv.push(("DIMENSIONKIND", &code_text));
    let mut raw = PropRec::<2>::from_pairs(&kv).raw().to_vec();
    raw[0] = code;
    raw
}

/// A board with one arc (radius 1.5 mm at 1000, 1000 mil) and the dimensions `records`.
fn file(name: &str, records: &[Vec<u8>]) -> (tempfile::TempDir, PathBuf) {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer")]));
    let mut arc = build::arc();
    arc.set_cx(10_000_000);
    arc.set_cy(10_000_000);
    arc.set_radius(590_551);
    arc.set_end_angle(360.0);
    arc.set_width(100_000);
    doc.arcs_mut().push(arc);
    let mut c = doc.to_compound();
    c.storages.push("/Dimensions6".into());
    c.streams.push(Stream { path: "/Dimensions6/Data".into(), data: records.concat() });
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("in")).unwrap();
    let src = dir.path().join("in/Board.PcbDoc");
    PcbDoc::from_compound(c).to_compound().write(&src).unwrap();
    (dir, src)
}

/// 25 mm up the y axis, the line 300 mil to the left of the first point.
fn linear() -> Vec<u8> {
    record(1, &[("ANGLE", " 9.00000000000000E+0001"), ("X1", "1700mil"), ("Y1", "1000mil"), ("REFERENCE0POINTX", "2000mil"), ("REFERENCE0POINTY", "1000mil"), ("REFERENCE1POINTX", "1900mil"), ("REFERENCE1POINTY", "1984.252mil"), ("TEXTSUFFIX", "mm\u{ff}x\u{ff}2")])
}

fn dimensions(p: &coppercraft_model::Project) -> Vec<Dimension> {
    p.boards[0].items.iter().filter_map(|i| if let Kind::Dimension(d) = &i.kind { Some(d.clone()) } else { None }).collect()
}

fn stream(path: &std::path::Path) -> Vec<u8> {
    let doc = PcbDoc::read(path).unwrap();
    let Some(data @ Data::Rules(_)) = doc.streams.get("Dimensions6") else { panic!("no dimensions") };
    data.encode()
}

#[test]
fn linear_leader_radial_and_diameter_are_read() {
    let leader = record(4, &[("TEXTFORMAT", "R0.5\u{ff}typ"), ("SHAPE", "NONE"), ("DOT", "FALSE"), ("REFERENCE0POINTX", "100mil"), ("REFERENCE0POINTY", "100mil"), ("REFERENCE1POINTX", "300mil"), ("REFERENCE1POINTY", "400mil")]);
    let round = |code, prefix| record(code, &[("TEXTPREFIX", prefix), ("REFERENCE0OBJECTSTRING", "Arc"), ("REFERENCE0PRIM", "0"), ("REFERENCE0POINTX", "1000mil"), ("REFERENCE0POINTY", "1000mil"), ("REFERENCE1POINTX", "1500mil"), ("REFERENCE1POINTY", "1000mil")]);
    let (_dir, src) = file("read", &[linear(), leader, round(3, "R="), round(10, "D=")]);
    let r = import(&src).unwrap();
    assert!(r.warnings.iter().all(|w| !w.contains("dimension")), "{:?}", r.warnings);
    let d = dimensions(&r.project);
    assert_eq!(d.iter().map(|d| d.kind).collect::<Vec<_>>(), [DimKind::Linear, DimKind::Leader, DimKind::Radial, DimKind::Diameter]);
    assert_eq!((d[0].label().as_str(), d[0].offset, d[0].angle, d[0].layer, d[0].unit), ("25.00mm x 2", 300 * MIL, 90.0, Layer::Mechanical(1), DimUnit::Mm));
    assert_eq!((d[1].label().as_str(), d[1].points.clone()), ("R0.5 typ", vec![pt(100 * MIL, 100 * MIL), pt(300 * MIL, 400 * MIL)]));
    // The radius and diameter of the arc, not the length of the leader.
    assert_eq!((d[2].label().as_str(), d[3].label().as_str()), ("R=1.50", "D=3.00"));
    assert_eq!(d[2].label_at, Some(pt(1500 * MIL, 1000 * MIL)));
}

#[test]
fn centimetres_and_hand_placed_text_are_kept_or_said() {
    let cm = record(1, &[("ANGLE", "0"), ("X1", "0mil"), ("Y1", "200mil"), ("TEXTDIMENSIONUNIT", "Centimeters"), ("TEXTPOSITION", "Manual"), ("REFERENCE0POINTX", "0mil"), ("REFERENCE0POINTY", "0mil"), ("REFERENCE1POINTX", "1000mil"), ("REFERENCE1POINTY", "0mil")]);
    let inches = record(1, &[("TEXTDIMENSIONUNIT", "Inches")]);
    let (_dir, src) = file("units", &[cm, inches]);
    let r = import(&src).unwrap();
    assert_eq!(dimensions(&r.project).iter().map(Dimension::label).collect::<Vec<_>>(), ["2.54"]);
    let said: Vec<_> = r.warnings.iter().filter(|w| w.contains("dimension")).collect();
    assert!(said.len() == 2 && said[0].contains("1 linear with a unit that is not read (Inches), on Mechanical 1") && said[1].contains("placed by hand"), "{said:?}");
}

#[test]
fn the_records_stay_as_they_are_in_the_file_they_came_from() {
    let (_dir, src) = file("kept", &[linear()]);
    let dir = src.parent().unwrap().parent().unwrap().to_path_buf();
    let mut p = import(&src).unwrap().project;
    let was = stream(&src);

    let r = export(&p, &src, &dir.join("same")).unwrap();
    assert!(r.changed.is_empty() && r.added.is_empty() && r.warnings.is_empty(), "{:?} {:?}", r.changed, r.warnings);
    assert_eq!(stream(&dir.join("same/Board.PcbDoc")), was);

    let Some(Kind::Dimension(d)) = p.boards[0].items.iter_mut().find_map(|i| Some(&mut i.kind).filter(|k| matches!(k, Kind::Dimension(_)))) else { panic!("no dimension") };
    d.precision = 4;
    let r = export(&p, &src, &dir.join("edited")).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("dimensions are not: change them in Altium")), "{:?}", r.warnings);
    assert_eq!(stream(&dir.join("edited/Board.PcbDoc")), was);

    let mut new = p.boards[0].items.iter().find(|i| matches!(i.kind, Kind::Dimension(_))).cloned().expect("a dimension");
    (new.id, new.origin) = (coppercraft_model::Id(9000), None);
    let mut more = p.clone();
    more.boards[0].items.push(new);
    let r = export(&more, &src, &dir.join("new")).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("1 dimension was not written: place")), "{:?}", r.warnings);

    p.boards[0].items.retain(|i| !matches!(i.kind, Kind::Dimension(_)));
    let r = export(&p, &src, &dir.join("deleted")).unwrap();
    assert!(r.deleted.is_empty() && r.warnings.iter().any(|w| w.contains("still in the Altium file")), "{:?}", r.warnings);
    assert_eq!(stream(&dir.join("deleted/Board.PcbDoc")), was);

    // A board an older version imported has none, and that is no change.
    p.boards[0].imported = coppercraft_altium_import::DIMENSION_REV - 1;
    let r = export(&p, &src, &dir.join("old")).unwrap();
    assert!(r.deleted.is_empty() && r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(stream(&dir.join("old/Board.PcbDoc")), was);
}

#[test]
fn a_new_file_from_an_imported_board_writes_them_once_and_says_nothing_was_deleted() {
    let (_dir, src) = file("new-file", &[linear()]);
    let dir = src.parent().unwrap().parent().unwrap().to_path_buf();
    let p = import(&src).unwrap().project;

    let r = export_new(&p, &dir.join("fresh")).unwrap();
    assert!(r.warnings.iter().all(|w| !w.contains("still in the Altium file")), "{:?}", r.warnings);
    let back = import(&dir.join("fresh/Board.PcbDoc")).unwrap().project;
    assert_eq!(dimensions(&back).iter().map(Dimension::label).collect::<Vec<_>>(), ["25.00mm x 2"]);
}

/// Each kind that is written as an Altium dimension is the same one when the new file is read.
#[test]
fn dimensions_altium_gets_as_its_own_come_back_the_same() {
    let (_dir, src) = file("round-trip", &[linear()]);
    let dir = src.parent().unwrap().parent().unwrap().to_path_buf();
    let mut p = import(&src).unwrap().project;
    let of = |kind, points: [(i64, i64); 2]| Dimension { format: DimFormat::Plain, text_height: 60 * MIL, ..Dimension::new(kind, Layer::Mechanical(1), points.map(|(x, y)| pt(x * MIL, y * MIL)).to_vec()) };
    let written = [
        Dimension { offset: 100 * MIL, ..of(DimKind::Linear, [(0, 0), (1000, 50)]) },
        Dimension { offset: -(100 * MIL), unit: DimUnit::Mil, prefix: "6x R=".into(), ..of(DimKind::Aligned, [(0, 0), (0, 1000)]) },
        Dimension { offset: 100 * MIL, unit: DimUnit::Cm, suffix: " cm".into(), angle: 90.0, ..of(DimKind::Linear, [(0, 0), (50, 1000)]) },
        Dimension { text: "R1".into(), ..of(DimKind::Leader, [(0, 0), (100, 100)]) },
    ];
    p.boards[0].items.retain(|i| !matches!(i.kind, Kind::Dimension(_)));
    let first = p.boards[0].items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1;
    for (d, id) in written.iter().zip(first..) {
        let item = coppercraft_model::pcb::Item { id: coppercraft_model::Id(id), origin: None, net: None, kind: Kind::Dimension(d.clone()) };
        p.boards[0].items.push(item.into());
    }
    export_new(&p, &dir.join("fresh")).unwrap();
    let back = dimensions(&import(&dir.join("fresh/Board.PcbDoc")).unwrap().project);
    // An aligned dimension along an axis is a linear one there, with the same line.
    let what = |d: &Dimension| (if d.kind == DimKind::Leader { DimKind::Leader } else { DimKind::Linear }, d.points.clone(), d.offset, d.label(), d.unit, d.layer, d.text_height, d.line_width);
    assert_eq!(back.iter().map(what).collect::<Vec<_>>(), written.iter().map(what).collect::<Vec<_>>());
    assert_eq!(back.iter().map(|d| d.angle).collect::<Vec<_>>(), [0.0, 90.0, 90.0, 0.0]);
}

/// A dimension keeps its line width in a new Altium file.
#[test]
fn a_dimensions_line_width_comes_back_in_a_new_file() {
    let wide = record(1, &[("ANGLE", " 9.00000000000000E+0001"), ("X1", "1700mil"), ("Y1", "1000mil"), ("LINEWIDTH", "5mil"), ("REFERENCE0POINTX", "2000mil"), ("REFERENCE0POINTY", "1000mil"), ("REFERENCE1POINTX", "1900mil"), ("REFERENCE1POINTY", "1984.252mil"), ("TEXTSUFFIX", "mm\u{ff}x\u{ff}2")]);
    let (_dir, src) = file("line-width", &[wide]);
    let dir = src.parent().unwrap().parent().unwrap().to_path_buf();
    let p = import(&src).unwrap().project;
    assert_eq!(dimensions(&p).iter().map(|d| d.line_width).collect::<Vec<_>>(), [5 * MIL]);
    export_new(&p, &dir.join("fresh")).unwrap();
    let back = import(&dir.join("fresh/Board.PcbDoc")).unwrap().project;
    assert_eq!(dimensions(&back).iter().map(|d| (d.line_width, d.label())).collect::<Vec<_>>(), [(5 * MIL, "25.00mm x 2".to_string())]);
}

/// A leader with bends is one dimension still.
#[test]
fn a_leader_with_bends_comes_back_as_one_dimension() {
    let bent = record(4, &[("TEXTFORMAT", "R1"), ("SHAPE", "NONE"), ("DOT", "FALSE"), ("REFERENCE0POINTX", "100mil"), ("REFERENCE0POINTY", "100mil"), ("REFERENCE1POINTX", "300mil"), ("REFERENCE1POINTY", "200mil"), ("REFERENCE2POINTX", "500mil"), ("REFERENCE2POINTY", "200mil")]);
    let (_dir, src) = file("bends", &[bent]);
    let dir = src.parent().unwrap().parent().unwrap().to_path_buf();
    let p = import(&src).unwrap().project;
    assert_eq!(dimensions(&p).iter().map(|d| (d.kind, d.points.clone(), d.text.clone())).collect::<Vec<_>>(), [(DimKind::Leader, vec![pt(100 * MIL, 100 * MIL), pt(300 * MIL, 200 * MIL), pt(500 * MIL, 200 * MIL)], "R1".to_string())]);
    export_new(&p, &dir.join("fresh")).unwrap();
    let back = import(&dir.join("fresh/Board.PcbDoc")).unwrap().project;
    assert_eq!(dimensions(&back).iter().map(|d| (d.kind, d.points.clone(), d.text.clone())).collect::<Vec<_>>(), [(DimKind::Leader, vec![pt(100 * MIL, 100 * MIL), pt(300 * MIL, 200 * MIL), pt(500 * MIL, 200 * MIL)], "R1".to_string())]);
}

/// A leader whose last point doubles back past its last bend keeps the note on the bend's side.
#[test]
fn a_bent_leaders_note_is_on_the_side_of_its_last_bend() {
    let bent = record(4, &[("TEXTFORMAT", "R1"), ("SHAPE", "NONE"), ("DOT", "FALSE"), ("REFERENCE0POINTX", "500mil"), ("REFERENCE0POINTY", "100mil"), ("REFERENCE1POINTX", "700mil"), ("REFERENCE1POINTY", "300mil"), ("REFERENCE2POINTX", "600mil"), ("REFERENCE2POINTY", "300mil")]);
    let (_dir, src) = file("bent-note", &[bent]);
    let dir = src.parent().unwrap().parent().unwrap().to_path_buf();
    let p = import(&src).unwrap().project;
    export_new(&p, &dir.join("fresh")).unwrap();
    let doc = PcbDoc::read(&dir.join("fresh/Board.PcbDoc")).unwrap();
    let Some(Data::Rules(all)) = doc.streams.get("Dimensions6") else { panic!("no dimension record") };
    let text_x = all.items[0].get("TEXT1X").and_then(|v| coppercraft_altium::pcb::units::parse_length(&v)).expect("text x");
    assert!(coppercraft_altium::pcb::units_to_nm(text_x) < 600 * MIL, "the note sits left of its text point at 600mil, not past the bend at 700mil: {:?}", all.items[0].get("TEXT1X"));
}
