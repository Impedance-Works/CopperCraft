//! Mechanical 17 to 32 have no one byte number of their own: a record has that of Mechanical 16 and
//! names the layer in its full number. They were all read as Mechanical 16 before. Hand-made board.

use coppercraft_altium::pcb::PcbDoc;
use coppercraft_altium_import::writeback::{export_new, render, render_new};
use coppercraft_altium_import::{board_read_otherwise, import};
use coppercraft_model::geom::{Arc, Polygon, pt};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, Layer, Pad, PadShape, RegionKind, Text};
use coppercraft_model::{Id, Project};
use std::path::{Path, PathBuf};

const MM: i64 = 1_000_000;

fn drawn(layer: Layer, y: i64) -> Vec<Kind> {
    let square = [(20, 0), (21, 0), (21, 1), (20, 1)].map(|(x, dy)| pt(x * MM, y + dy * MM)).to_vec();
    vec![
        Kind::Track { layer, a: pt(0, y), b: pt(MM, y), width: 200_000 },
        Kind::Arc { layer, arc: Arc { centre: pt(4 * MM, y), radius: MM, start: 0.0, sweep: 90.0 }, width: 200_000 },
        Kind::Fill { layer, a: pt(8 * MM, y), b: pt(9 * MM, y + MM), angle: 0.0 },
        Kind::Text(Text { layer, at: pt(12 * MM, y), text: "New".into(), height: MM, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false }),
        Kind::Pad(Pad { name: "9".into(), at: pt(16 * MM, y), angle: 0.0, layer, shape: PadShape::Round, size: pt(MM, MM), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }),
        Kind::Region { layer, polygon: Polygon::new(square), kind: RegionKind::Copper },
    ]
}

/// What is on each mechanical layer of the board, by the layer's number.
fn on(p: &Project) -> Vec<(u8, usize)> {
    let mut n = std::collections::BTreeMap::new();
    for l in p.boards[0].items.iter().filter_map(|i| i.kind.layers()[0]) {
        if let Layer::Mechanical(k) = l {
            *n.entry(k).or_default() += 1;
        }
    }
    n.into_iter().collect()
}

/// A board with one object of each kind on Mechanical 16, 17 and 32, read from an Altium file.
fn board(name: &str) -> (Project, tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut p = Project::new("P");
    let c = [(0, 0), (50, 0), (50, 50), (0, 50)].map(|(x, y)| pt(x * MM, y * MM));
    let outline = (0..4).map(|k| Edge::Line { a: c[k], b: c[(k + 1) % 4] }).collect();
    let mut b = Board { id: Id(1), name: "Board".into(), file: "Board.PcbDoc".into(), outline, ..Default::default() };
    let kinds = [16, 17, 32].into_iter().flat_map(|k| drawn(Layer::Mechanical(k), i64::from(k) * MM));
    b.items.extend(kinds.zip(100..).map(|(kind, id)| Item { id: Id(id), origin: None, net: None, kind }.into()));
    p.boards.push(b.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("P.PrjPcb");
    (import(&src).unwrap().project, dir, src)
}

fn back(p: &Project, src: &Path) -> Project {
    let (files, _) = render(p, src).unwrap();
    for (name, bytes) in &files {
        std::fs::write(src.with_file_name(name), bytes).unwrap();
    }
    import(src).unwrap().project
}

#[test]
fn objects_on_mechanical_17_to_32_are_read_on_their_own_layer() {
    let (p, _dir, _) = board("read");
    assert_eq!(on(&p), [(16, 6), (17, 6), (32, 6)]);
}

#[test]
fn an_object_moves_to_a_high_mechanical_layer_and_back() {
    let (mut p, _dir, src) = board("moved");
    for it in p.boards[0].items.iter_mut().filter(|i| !matches!(i.kind, Kind::Region { .. })) {
        for l in it.kind.layers_mut() {
            *l = match *l {
                Layer::Mechanical(16) => Layer::Mechanical(20),
                Layer::Mechanical(17) => Layer::Mechanical(16),
                other => other,
            };
        }
    }
    assert_eq!(on(&back(&p, &src)), [(16, 6), (17, 1), (20, 5), (32, 6)]);
}

/// A board from before has them on Mechanical 16, which is no edit.
#[test]
fn an_older_import_leaves_them_where_the_file_has_them() {
    let (mut p, _dir, src) = board("older");
    let fresh = p.clone();
    p.boards[0].imported = 11;
    for it in p.boards[0].items.iter_mut().filter(|i| !matches!(i.kind, Kind::Region { .. })) {
        it.kind.layers_mut().into_iter().for_each(|l| *l = Layer::Mechanical(16));
    }
    assert_eq!(on(&back(&p, &src)), on(&fresh));
    assert!(board_read_otherwise(11, &fresh).is_some_and(|w| w.contains("Mechanical 17 to 32")));
}

/// What is on a mechanical layer that is off can not be seen in Altium.
#[test]
fn a_new_file_has_the_mechanical_layers_in_use_on() {
    let (mut p, _dir, _) = board("on");
    let on = |p: &Project| {
        let files = render_new(p).unwrap().0;
        let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        let r = doc.board().unwrap().clone();
        let older: Vec<u32> = (1..=16).filter(|n| r.get(&format!("LAYER{}MECHENABLED", 56 + n)).as_deref() == Some("TRUE")).collect();
        let rows = (0..).map_while(|n| Some((r.get(&format!("LAYER_V8_{n}LAYERID"))?.parse::<u32>().unwrap(), r.get(&format!("LAYER_V8_{n}MECHENABLED")))));
        let newer: Vec<u32> = rows.filter(|(id, on)| id >> 16 == 0x0102 && on.as_deref() == Some("TRUE")).map(|(id, _)| id & 0xffff).collect();
        (older, newer)
    };
    // Mechanical 1 is on in every new file.
    assert_eq!(on(&p), (vec![1, 16], vec![1, 16, 17, 32]));
    // Both halves of a pair, with nothing on them.
    p.boards[0].layer_pairs = vec![(5, 6)];
    assert_eq!(on(&p), (vec![1, 5, 6, 16], vec![1, 5, 6, 16, 17, 32]));
    p.boards[0].items.clear();
    p.boards[0].layer_pairs.clear();
    assert_eq!(on(&p), (vec![1], vec![1]));
}

/// Each mechanical layer has one row in a new file, not one for its older keys and another for its own.
#[test]
fn a_new_file_has_one_row_for_each_mechanical_layer() {
    let (p, _dir, _) = board("rows");
    let files = render_new(&p).unwrap().0;
    let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    let r = doc.board().unwrap();
    let ids: Vec<u32> = (0..).map_while(|n| Some(r.get(&format!("LAYER_V8_{n}LAYERID"))?.parse::<u32>().unwrap())).filter(|id| id >> 16 == 0x0102).collect();
    let mut once = ids.clone();
    once.sort();
    once.dedup();
    assert_eq!(ids, once, "one row per mechanical layer: {ids:?}");
}
