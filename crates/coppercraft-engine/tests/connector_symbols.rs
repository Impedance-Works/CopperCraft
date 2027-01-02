//! Connector symbols got the outline of their connector. A part placed now has it. A symbol already
//! on a sheet stays as it is through open, save and Update PCB, until it is updated from the library.

use coppercraft_engine::Session;
use coppercraft_model::sch::{self, Shape, Symbol};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const NEW: [&str; 6] = ["USB-C-RECEPTACLE-16P", "JST-PH-3-SIDE", "JST-SH-4-SIDE", "HDR-2x03-2.54", "HDMI-A-RECEPTACLE", "FFC-10P-0.5"];

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let d = std::env::temp_dir().join(format!("cc-connector-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Temp(d)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn symbol<'a>(s: &'a mut Session, d: &str) -> &'a mut Symbol {
    let found = s.project.sheets.iter_mut().flat_map(|s| &mut s.items).find_map(|i| if let sch::Kind::Component(c) = &mut i.kind { (c.designator == d).then_some(c) } else { None });
    &mut found.unwrap_or_else(|| panic!("{d} is not on a sheet")).symbol
}

fn place(s: &mut Session, part: &str, d: &str, i: usize, turn: (i64, bool)) {
    let at = [format!("{}mil", 2000 * (i % 4 + 1)), format!("{}mil", 2000 * (i / 4 + 1))];
    run(s, "sch.place.part", json!({"sheet": 0, "part": part, "at": at, "designator": d, "rotation": turn.0, "mirror": turn.1}));
}

fn sheet() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    s
}

/// The one box a header had, in place of a square for each pin.
fn plain_box(s: &Symbol) -> Symbol {
    let (x0, y0) = s.pins.iter().fold((0, 0), |(x, y), p| (x.max(p.at.x), y.min(p.at.y)));
    let (a, b) = (coppercraft_model::geom::Point { x: x0, y: 1_270_000 }, coppercraft_model::geom::Point { x: x0 + 3_810_000, y: y0 - 1_270_000 });
    Symbol { shapes: vec![Shape::Rect { a, b, width: 254_000, filled: false }], ..s.clone() }
}

fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() { v.extend(files(&e)) } else { v.push((e.clone(), std::fs::read(&e).unwrap())) }
    }
    v.sort();
    v
}

#[test]
fn a_symbol_on_a_sheet_keeps_its_box_until_it_is_updated_from_the_library() {
    let dir = Temp::new("keep");
    let path = dir.0.join("d.ccprj");
    let mut s = sheet();
    place(&mut s, "HDR-1x04-2.54", "J1", 2, (0, false));
    place(&mut s, "RES-0603", "R1", 0, (0, false));
    run(&mut s, "sch.connect", json!({"from": "J1.2", "to": "R1.1"}));
    let now = symbol(&mut s, "J1").clone();
    let old = plain_box(&now);
    *symbol(&mut s, "J1") = old.clone();
    // The earlier ids, as a sheet or a script names them.
    for (i, id) in ["USB-C-16P", "JST-PH-3", "JST-SH-4"].into_iter().enumerate() {
        place(&mut s, id, &format!("J{}", i + 2), i + 4, (0, false));
        let shapes = drawn(symbol(&mut s, &format!("J{}", i + 2)));
        assert!(shapes.len() == 1 && shapes[0].0.starts_with("rect"), "{id}: {shapes:?}");
    }
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    run(&mut s, "project.save", json!({"path": path}));
    let saved = files(&dir.0);

    let mut s = coppercraft_engine::session();
    run(&mut s, "project.open", json!({"path": path}));
    run(&mut s, "project.save", json!({}));
    assert_eq!(files(&dir.0), saved, "saving again writes the same files");
    let up = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!((&up["added"], &up["warnings"]), (&json!([]), &json!([])), "{up}");
    assert_eq!(*symbol(&mut s, "J1"), old);

    // Asked, the library names the header alone: an earlier id is up to date with its own symbol.
    let p = run(&mut s, "library.update_symbols", json!({}));
    assert_eq!((&p["count"], &p["changes"][0]["designator"]), (&json!(1), &json!("J1")), "{p}");
    assert_eq!(*symbol(&mut s, "J1"), old);
    run(&mut s, "library.update_symbols", json!({"apply": true}));
    assert_eq!(*symbol(&mut s, "J1"), now);
    let nets = coppercraft_connect::netlist(&s.project).nets;
    let on: Vec<Vec<String>> = nets.iter().map(|n| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()).collect();
    assert!(on.contains(&vec!["J1.2".into(), "R1.1".into()]), "the wire still ends on the pin: {on:?}");
}

/// The shapes, rounded to a hundredth of a grid step, and the line and fill colours of boxes and
/// outlines. Contacts have no colour of their own, and a file names one for them.
fn drawn(s: &Symbol) -> Vec<(String, Option<(u32, u32)>)> {
    let near = |v: i64| (v as f64 / 25_400.0).round() as i64;
    let p = |p: &coppercraft_model::geom::Point| (near(p.x), near(p.y));
    let mut out: Vec<_> = s.shapes.iter().enumerate().filter(|(_, sh)| !matches!(sh, Shape::Text(_))).map(|(i, sh)| {
        let what = match sh {
            Shape::Rect { a, b, .. } => format!("rect {:?} {:?}", (near(a.x.min(b.x)), near(a.y.min(b.y))), (near(a.x.max(b.x)), near(a.y.max(b.y)))),
            Shape::RoundRect { a, b, radius, .. } => format!("round {:?} {:?} {}", (near(a.x.min(b.x)), near(a.y.min(b.y))), (near(a.x.max(b.x)), near(a.y.max(b.y))), near(radius.x)),
            // The same arc may be told from its other end.
            Shape::Arc { arc, .. } => format!("arc {:?} {} {} {}", p(&arc.centre), near(arc.radius), (arc.start + arc.sweep.min(0.0)).rem_euclid(360.0).round(), arc.sweep.abs().round()),
            Shape::Line { a, b, .. } => format!("line {:?}", { let mut v = [p(a), p(b)]; v.sort(); v }),
            Shape::Polyline { points, .. } if points.len() == 2 => format!("line {:?}", { let mut v = [p(&points[0]), p(&points[1])]; v.sort(); v }),
            Shape::Polygon { points, filled, .. } => format!("polygon {filled} {:?}", { let mut v: Vec<_> = points.iter().map(p).collect(); v.sort(); v.dedup(); v }),
            other => format!("{other:?}"),
        };
        let (style, plain) = (s.style(i), matches!(sh, Shape::Rect { .. } | Shape::RoundRect { .. }));
        let colours = style.color.or(plain.then_some(0x80_0000)).zip(style.fill.or(plain.then_some(0xFF_FFB0)));
        (what, colours)
    }).collect();
    out.sort();
    out
}

#[test]
fn outlines_turn_and_mirror_and_survive_an_export() {
    let dir = Temp::new("export");
    let mut s = sheet();
    let turns = [(0, false), (90, false), (180, false), (0, true)];
    for (k, id) in NEW.iter().enumerate() {
        for (i, turn) in turns.iter().enumerate() {
            place(&mut s, id, &format!("J{}", 4 * k + i + 1), 4 * k + i, *turn);
        }
    }
    run(&mut s, "project.save", json!({"path": dir.0.join("d.ccprj")}));
    run(&mut s, "export.altium", json!({"dir": dir.0.join("altium"), "new_files": true}));
    run(&mut s, "export.kicad", json!({"dir": dir.0.join("kicad")}));
    let find = |sub: &str, ext: &str| files(&dir.0.join(sub)).into_iter().map(|f| f.0).find(|p| p.extension().is_some_and(|e| e == ext)).unwrap_or_else(|| panic!("no {ext}"));
    for (id, file) in [("project.import_altium", find("altium", "PrjPcb")), ("project.import_kicad", find("kicad", "kicad_pro"))] {
        let mut back = coppercraft_engine::session();
        run(&mut back, id, json!({"path": file}));
        for j in 1..=4 * NEW.len() {
            let d = format!("J{j}");
            let (want, got) = (drawn(symbol(&mut s, &d)), drawn(symbol(&mut back, &d)));
            assert_eq!(got.iter().map(|g| &g.0).collect::<Vec<_>>(), want.iter().map(|w| &w.0).collect::<Vec<_>>(), "{id} {d}");
            assert!(want.iter().zip(&got).all(|(w, g)| w.1.is_none() || w.1 == g.1), "{id} {d}: {want:?} came back as {got:?}");
        }
    }
}
