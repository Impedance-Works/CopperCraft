//! Altium keeps the first 50 points of a wire as `X1,Y1`... and the others as `EX51,EY51`...
//! after an `EXTRALOCATIONCOUNT`, and leaves out a coordinate that is 0. Hand-made sheets only.

use coppercraft_altium::sch::{Record, RecordType, SchDoc};
use coppercraft_altium_import::writeback::{Report, export_new, render};
use coppercraft_altium_import::{import, sheet_read_otherwise};
use coppercraft_model::geom::{Placement, Point, pt};
use coppercraft_model::sch::{Component, Item, Kind, Pin, PinType, Shape, Sheet};
use coppercraft_model::{Id, Project};
use std::path::{Path, PathBuf};

const STEP: i64 = 2_540_000;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-long-wires-{}-{name}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Stairs of `n` points, half a unit off Altium's grid so that they need their `_FRAC` parts.
fn stairs(n: usize, y: i64) -> Vec<Point> {
    (0..n as i64).map(|i| pt((10 + (i + 1) / 2) * STEP + STEP / 2, (y + i / 2) * STEP)).collect()
}

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, style: Default::default(), kind }
}

fn wire(id: u64, points: Vec<Point>, bus: bool) -> Item {
    item(id, if bus { Kind::Bus { points, style: Default::default() } } else { Kind::Wire { points, style: Default::default() } })
}

fn outline(n: usize) -> Shape {
    Shape::Polygon { points: stairs(n, 5), width: 254_000, filled: false }
}

/// A part whose one pin ends at `at`, with an outline of 120 points.
fn part(id: u64, designator: &str, at: Point) -> Item {
    let pin = Pin { number: "1".into(), name: "1".into(), at: pt(0, 0), length: STEP, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_name: false, hide_number: false, part: 1, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
    let mut c = Component { designator: designator.into(), part: 1, part_count: 1, placement: Placement::default(), symbol: Default::default(), lib_ref: "TP".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    c.placement.at = at - pin.hot();
    c.symbol.pins.push(pin);
    c.symbol.shapes.push(outline(120));
    item(id, Kind::Component(c))
}

/// A new Altium project with a wire of `n` points from TP1 to TP2 and a bus of as many.
fn original(n: usize, dir: &Path) -> (Project, PathBuf) {
    let mut p = Project::new("P");
    let points = stairs(n, 10);
    let items = [part(2, "TP1", points[0]), part(3, "TP2", points[n - 1]), wire(4, points, false), wire(5, stairs(n, 100), true), item(6, Kind::Shape(outline(n)))];
    p.sheets.push(Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: pt(400_000_000, 500_000_000), items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into());
    export_new(&p, dir).unwrap();
    let src = dir.join("P.PrjPcb");
    (import(&src).unwrap().project, src)
}

/// The points of the wires, or of the buses.
fn points(p: &Project, bus: bool) -> Vec<Vec<Point>> {
    p.sheets[0].items.iter().filter_map(|i| match &i.kind {
        Kind::Wire { points, .. } if !bus => Some(points.clone()),
        Kind::Bus { points, .. } if bus => Some(points.clone()),
        _ => None,
    }).collect()
}

fn set_points(p: &mut Project, change: impl Fn(&mut Vec<Point>)) {
    for i in &mut p.sheets[0].items {
        if let Kind::Wire { points, .. } | Kind::Bus { points, .. } = &mut i.kind {
            change(points);
        }
    }
}

/// The points of the outlines: on the sheet, and in its parts.
fn outlines(p: &mut Project) -> Vec<&mut Vec<Point>> {
    let shapes = p.sheets[0].items.iter_mut().flat_map(|i| match &mut i.kind {
        Kind::Shape(s) => vec![s],
        Kind::Component(c) => c.symbol.shapes.iter_mut().collect(),
        _ => vec![],
    });
    shapes.filter_map(|s| if let Shape::Polygon { points, .. } = s { Some(points) } else { None }).collect()
}

/// Every wire and bus in the file is in Altium's form, with its counts before its points.
fn in_altiums_form(doc: &SchDoc, counts: &[usize]) {
    let lines: Vec<&Record> = doc.objects().iter().filter(|r| matches!(r.kind(), Some(RecordType::Wire | RecordType::Bus))).collect();
    assert_eq!(lines.len(), counts.len());
    for (r, &n) in lines.into_iter().zip(counts) {
        let at = |key: &str| r.fields().iter().position(|(k, _)| k == key);
        assert_eq!((r.count("LOCATIONCOUNT"), r.count("EXTRALOCATIONCOUNT")), (n.min(50) as i64, n.saturating_sub(50) as i64));
        assert_eq!((r.vertices().len(), at("X51"), at("EX50"), at(&format!("EX{}", n + 1))), (n, None, None, None));
        assert_eq!(at("EXTRALOCATIONCOUNT").is_some(), n > 50);
        if n > 50 {
            assert!(at("Y50") < at("EXTRALOCATIONCOUNT") && at("EXTRALOCATIONCOUNT") < at("EX51") && at(&format!("EY{n}")).is_some());
        }
    }
}

/// Export over the original and read it back: the project, the sheet's file and the report.
fn back(p: &Project, src: &Path, out: &Path) -> (Project, SchDoc, Report) {
    let (files, report) = render(p, src).unwrap();
    std::fs::create_dir_all(out).unwrap();
    files.iter().for_each(|(name, bytes)| std::fs::write(out.join(name), bytes).unwrap());
    (import(&out.join("P.PrjPcb")).unwrap().project, SchDoc::read(&out.join("Top.SchDoc")).unwrap(), report)
}

fn unchanged(p: &Project, src: &Path) -> Report {
    let (files, report) = render(p, src).unwrap();
    let (_, bytes) = files.iter().find(|f| f.0.ends_with("Top.SchDoc")).unwrap();
    assert!(*bytes == std::fs::read(src.with_file_name("Top.SchDoc")).unwrap(), "the SchDoc changed");
    report
}

#[test]
fn a_wire_of_any_length_is_read_whole_and_joins_its_pins() {
    for n in [50, 51, 120] {
        let dir = folder(&format!("read-{n}"));
        let (mut p, src) = original(n, &dir);
        in_altiums_form(&SchDoc::read(&dir.join("Top.SchDoc")).unwrap(), &[n, n]);
        assert_eq!((points(&p, false), points(&p, true)), (vec![stairs(n, 10)], vec![stairs(n, 100)]));
        let mut lengths: Vec<usize> = outlines(&mut p).iter().map(|o| o.len()).collect();
        lengths.sort_unstable();
        assert_eq!(lengths, [n, 120, 120]);
        let nets = coppercraft_connect::netlist(&p).nets;
        assert!(nets.iter().any(|net| net.pins.len() == 2), "TP2 is on the last point of {n}");
        assert!(unchanged(&p, &src).warnings.is_empty());
        _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn an_edited_or_new_long_wire_is_written_whole() {
    let dir = folder("edit");
    for (from, to) in [(120, 120), (120, 60), (120, 50), (60, 120), (50, 51), (30, 120), (51, 2)] {
        let (mut p, src) = original(from, &dir.join(format!("{from}-{to}")));
        set_points(&mut p, |w| *w = stairs(to, w[0].y / STEP + 3));
        p.sheets[0].items.push(wire(90, stairs(70, 180), false).into());
        let (read, doc, report) = back(&p, &src, &dir.join(format!("out-{from}-{to}")));
        in_altiums_form(&doc, &[to, to, 70]);
        assert_eq!((points(&read, false), points(&read, true)), (points(&p, false), points(&p, true)), "{from} to {to}: {:?}", report.warnings);
    }
    _ = std::fs::remove_dir_all(&dir);
}

/// Before `POINTS_REV` only the first 50 points were read. That is no edit, so the file keeps its
/// wire, whichever version imported it.
#[test]
fn an_older_import_does_not_cut_the_wire_in_the_file() {
    let dir = folder("older");
    let (read, src) = original(120, &dir);
    for rev in 1..5 {
        let mut older = read.clone();
        older.sheets[0].imported = rev;
        set_points(&mut older, |w| w.truncate(50));
        outlines(&mut older).into_iter().for_each(|o| o.truncate(50));
        let report = unchanged(&older, &src);
        assert!(report.warnings.iter().any(|w| w.contains("a wire of 120 points")), "{rev}: {:?}", report.warnings);
        assert!(sheet_read_otherwise(rev, &read).is_some_and(|w| rev == 1 || w.contains("did not read every point of a wire")));

        // An edit beside it is written, and one of a part takes its whole outline along.
        let mut beside = older.clone();
        for i in &mut beside.sheets[0].items {
            if let Kind::Component(c) = &mut i.kind && c.designator == "TP1" {
                c.placement.at.x += 7 * STEP;
            }
        }
        let (_, doc, _) = back(&beside, &src, &dir.join(format!("beside-{rev}")));
        let was = SchDoc::read(&dir.join("Top.SchDoc")).unwrap();
        in_altiums_form(&doc, &[120, 120]);
        let moved: Vec<_> = was.objects().iter().zip(doc.objects()).filter(|(_, b)| b.kind() == Some(RecordType::Polygon)).map(|(a, b)| a.vertices().iter().zip(b.vertices()).map(|(a, b)| b.0 - a.0).collect::<Vec<_>>()).collect();
        assert_eq!(moved.iter().filter(|m| **m == [70_000_000; 120]).count(), 1, "{rev}");
        assert_eq!(moved.iter().filter(|m| **m == [0; 120]).count(), 2, "{rev}");

        set_points(&mut older, |w| w.iter_mut().for_each(|p| p.x += STEP));
        let report = unchanged(&older, &src);
        assert!(report.warnings.iter().any(|w| w.contains("changed here") && w.contains("import it again")), "{rev}: {:?}", report.warnings);
    }
    let mut short = read;
    set_points(&mut short, |w| w.truncate(50));
    assert_eq!(sheet_read_otherwise(4, &short), None);
    _ = std::fs::remove_dir_all(&dir);
}

/// A new wire can be made as a copy of a long one in the file, and has none of its points.
#[test]
fn a_new_wire_beside_a_long_one_has_only_its_own_points() {
    let dir = folder("copy");
    let (mut p, src) = original(60, &dir);
    let new = vec![pt(10 * STEP, 5 * STEP), pt(20 * STEP, 5 * STEP)];
    p.sheets[0].items.push(wire(90, new.clone(), false).into());
    let (read, doc, _) = back(&p, &src, &dir.join("out"));
    in_altiums_form(&doc, &[60, 60, 2]);
    assert_eq!(points(&read, false)[1], new);
    _ = std::fs::remove_dir_all(&dir);
}

/// An older CopperCraft wrote `LOCATIONCOUNT=60` with `X51`. It is read, and written right once edited.
#[test]
fn a_long_wire_from_an_older_export_is_read_and_put_right() {
    let dir = folder("plain");
    let (whole, src) = original(60, &dir);
    let file = dir.join("Top.SchDoc");
    let mut doc = SchDoc::read(&file).unwrap();
    for r in doc.objects_mut().iter_mut().filter(|r| r.count("EXTRALOCATIONCOUNT") > 0) {
        let plain = r.fields().iter().filter(|(k, _)| k != "EXTRALOCATIONCOUNT").map(|(k, v)| match k.as_str() {
            "LOCATIONCOUNT" => (k.clone(), b"60".to_vec()),
            _ => (k.strip_prefix('E').filter(|k| k.starts_with(['X', 'Y'])).unwrap_or(k).to_string(), v.clone()),
        });
        *r = Record::new_text(plain.collect());
    }
    doc.write(&file).unwrap();
    let mut p = import(&src).unwrap().project;
    assert_eq!((points(&p, false), points(&p, true)), (points(&whole, false), points(&whole, true)));
    p.sheets[0].imported = 4;
    unchanged(&p, &src);
    set_points(&mut p, |w| w[55].x += STEP);
    let (read, doc, _) = back(&p, &src, &dir.join("out"));
    in_altiums_form(&doc, &[60, 60]);
    assert_eq!((points(&read, false), points(&read, true)), (points(&p, false), points(&p, true)));
    _ = std::fs::remove_dir_all(&dir);
}

/// A sheet with one wire between two pins, as Altium writes it: without its coordinates of 0.
fn on_the_edge(wire_points: &[Point], dir: &Path) -> (Project, PathBuf) {
    let mut p = Project::new("P");
    let items = [part(2, "TP1", wire_points[0]), part(3, "TP2", *wire_points.last().unwrap()), wire(4, wire_points.to_vec(), false)];
    p.sheets.push(Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: pt(400_000_000, 500_000_000), items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into());
    export_new(&p, dir).unwrap();
    let file = dir.join("Top.SchDoc");
    let mut doc = SchDoc::read(&file).unwrap();
    for r in doc.objects_mut().iter_mut().filter(|r| r.kind() == Some(RecordType::Wire)) {
        let zeros: Vec<String> = r.fields().iter().filter(|(k, v)| k.starts_with(['X', 'Y']) && v == b"0").map(|f| f.0.clone()).collect();
        assert!(!zeros.is_empty());
        zeros.iter().for_each(|k| r.remove(k));
    }
    doc.write(&file).unwrap();
    let src = dir.join("P.PrjPcb");
    (import(&src).unwrap().project, src)
}

#[test]
fn a_wire_on_the_sheets_edge_keeps_its_points_and_nets() {
    let at = |p: &[(i64, i64)]| p.iter().map(|p| pt(p.0 * STEP, p.1 * STEP)).collect::<Vec<_>>();
    let dir = folder("edge");
    for (n, w) in [at(&[(20, 10), (0, 10), (0, 30), (20, 30)]), at(&[(20, 10), (0, 10)]), at(&[(20, 10), (20, 30), (0, 30)]), at(&[(10, 20), (10, 0), (30, 0), (30, 20)]), at(&[(20, 10), (0, 10), (0, 0)])].into_iter().enumerate() {
        let (p, src) = on_the_edge(&w, &dir.join(format!("{n}")));
        assert_eq!(points(&p, false), std::slice::from_ref(&w));
        assert!(coppercraft_connect::netlist(&p).nets.iter().any(|net| net.pins.len() == 2), "{n}");
        assert!(unchanged(&p, &src).warnings.is_empty());

        // Moved, one point moved, and a point added in front.
        for (e, edit) in [(|w| w.iter_mut().for_each(|p| p.x += STEP)) as fn(&mut Vec<Point>), |w| w[1].y += 3 * STEP, |w| w.insert(0, pt(25 * STEP, 0))].into_iter().enumerate() {
            let mut q = p.clone();
            set_points(&mut q, edit);
            let (read, _, report) = back(&q, &src, &dir.join(format!("out-{n}-{e}")));
            assert_eq!(points(&read, false), points(&q, false), "{n} {e}: {:?}", report.warnings);
        }

        // As 0.2 read it: without the points on the edge. That is no edit.
        for rev in 1..5 {
            let mut older = p.clone();
            older.sheets[0].imported = rev;
            set_points(&mut older, |w| w.retain(|p| p.x != 0 && p.y != 0));
            let report = unchanged(&older, &src);
            assert!(report.warnings.iter().any(|t| t.contains(&format!("a wire of {} points", w.len()))), "{n} {rev}: {:?}", report.warnings);
            assert!(sheet_read_otherwise(rev, &p).is_some());
            // Its colour is written, unless only one point was read, and its points stay.
            let mut red = older.clone();
            for i in &mut red.sheets[0].items {
                if let Kind::Wire { style, .. } = &mut i.kind {
                    style.color = Some(0xFF_0000);
                }
            }
            let (read, doc, report) = back(&red, &src, &dir.join(format!("red-{n}-{rev}")));
            assert_eq!(points(&read, false), std::slice::from_ref(&w));
            let written = doc != SchDoc::read(&src.with_file_name("Top.SchDoc")).unwrap();
            let refused = report.warnings.iter().any(|t| t.contains("wires with fewer than two points"));
            assert_eq!((written, refused), if points(&older, false)[0].len() < 2 { (false, true) } else { (true, false) }, "{n} {rev}: {:?}", report.warnings);
            set_points(&mut older, |w| w.iter_mut().for_each(|p| p.x += STEP));
            let report = unchanged(&older, &src);
            assert!(report.warnings.iter().any(|w| w.contains("changed here") && w.contains("import it again")), "{n} {rev}: {:?}", report.warnings);
        }
    }
    _ = std::fs::remove_dir_all(&dir);
}
