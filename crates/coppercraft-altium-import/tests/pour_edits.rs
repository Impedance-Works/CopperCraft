//! Deleting a pour, moving it to another layer and changing its neck width, written back into the
//! Altium file it came from. Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Layer as AL, OutlineVertex, PcbDoc, Primitive, PropRecord, Record, Region, build};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{Report, render};
use coppercraft_model::pcb::{Kind, Layer, Pour};
use coppercraft_model::Project;
use std::path::{Path, PathBuf};

/// A two-layer board with one GND polygon on the top layer, its fill in both region streams, and a
/// free track.
fn synthetic(name: &str) -> (PathBuf, Project) {
    let dir = std::env::temp_dir().join(format!("coppercraft-pour-edits-{}", std::process::id())).join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer"), ("LAYER1NEXT", "32"), ("LAYER32NAME", "Bottom Layer"), ("LAYER32NEXT", "0")]));
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "GND")]));
    let mut kv = vec![("LAYER".to_string(), "TOP".to_string()), ("NET".into(), "0".into()), ("NAME".into(), "71,114,111,117,110,100".into()), ("POURINDEX".into(), "0".into()), ("SHELVED".into(), "FALSE".into())];
    let corners = [(0, 0), (1000, 0), (1000, 1000), (0, 1000)];
    for (k, (x, y)) in corners.iter().chain(corners.first()).enumerate() {
        kv.extend([(format!("KIND{k}"), "0".into()), (format!("VX{k}"), format!("{x}mil")), (format!("VY{k}"), format!("{y}mil"))]);
    }
    doc.polygons_mut().push(PropRecord::from_pairs(&kv));
    let outline: Vec<OutlineVertex> = corners.iter().map(|&(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None }).collect();
    for shape in [false, true] {
        let mut raw = build::region(1, &PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("KIND", "0")]), &outline, shape).raw().to_vec();
        // The polygon it fills, after the type, length, layer, flags and net.
        raw[10..12].copy_from_slice(&0u16.to_le_bytes());
        let r = Region::from_raw(raw);
        assert_eq!(r.polygon(), Some(0));
        if shape { doc.shape_regions_mut().push(r) } else { doc.regions_mut().push(r) }
    }
    let mut t = build::track();
    t.set_layer_id(1);
    t.set_x1(2_000_000);
    t.set_y1(3_000_000);
    t.set_x2(4_000_000);
    t.set_y2(3_000_000);
    t.set_width(200_000);
    doc.tracks_mut().push(t);
    let src = dir.join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    let project = import(&src).unwrap().project;
    (src, project)
}

fn pour(p: &mut Project) -> &mut Pour {
    p.boards[0].items.iter_mut().find_map(|i| if let Kind::Pour(p) = &mut i.kind { Some(p) } else { None }).unwrap()
}

fn render_doc(p: &Project, src: &Path) -> (PcbDoc, Report) {
    let (files, r) = render(p, src).unwrap();
    (PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap(), r)
}

fn reopen(doc: &PcbDoc, src: &Path) -> Project {
    doc.to_compound().write(src).unwrap();
    import(src).unwrap().project
}

/// The records of every stream other than `changed` are byte for byte as they were.
fn others_same(before: &PcbDoc, after: &PcbDoc, changed: &[&str]) {
    for (a, b) in before.compound.streams.iter().zip(&after.compound.streams) {
        assert_eq!(a.path, b.path);
        let stream = a.path.trim_start_matches('/').split('/').next().unwrap_or_default();
        if !changed.contains(&stream) {
            assert!(a.data == b.data, "{} changed", a.path);
        }
    }
}

#[test]
fn deleting_a_pour_removes_it_and_its_fill_and_nothing_else() {
    let (src, mut p) = synthetic("delete");
    let before = PcbDoc::read(&src).unwrap();
    p.boards[0].items.retain(|i| !matches!(i.kind, Kind::Pour(_)));
    let (doc, r) = render_doc(&p, &src);
    assert_eq!((r.deleted.get("Polygons6"), r.deleted.get("Regions6"), r.deleted.get("ShapeBasedRegions6")), (Some(&1), Some(&1), Some(&1)), "{r:?}");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!((doc.polygons().len(), doc.regions().len(), doc.shape_regions().len()), (0, 0, 0));
    others_same(&before, &doc, &["Polygons6", "Regions6", "ShapeBasedRegions6"]);
    let back = reopen(&doc, &src);
    let b = &back.boards[0];
    assert!(b.items.iter().all(|i| !matches!(i.kind, Kind::Pour(_) | Kind::Region { .. })), "the pour and its copper are gone");
    assert_eq!(b.items.iter().filter(|i| matches!(i.kind, Kind::Track { .. })).count(), 1, "the track stays");
    std::fs::remove_dir_all(src.parent().unwrap()).ok();
}

#[test]
fn a_pour_moved_to_another_layer_moves_its_fill_and_nothing_else() {
    let (src, mut p) = synthetic("layer");
    let before = PcbDoc::read(&src).unwrap();
    pour(&mut p).layer = Layer::Copper(1);
    let (doc, r) = render_doc(&p, &src);
    assert_eq!(r.changed.get("Polygons6"), Some(&1), "{r:?}");
    assert!(r.warnings.iter().all(|w| w.contains("repour")), "{:?}", r.warnings);
    assert_eq!(doc.polygons()[0].get("LAYER").as_deref(), Some("BOTTOM"));
    for shape in [false, true] {
        let region = if shape { &doc.shape_regions()[0] } else { &doc.regions()[0] };
        assert_eq!((region.v7_layer(), region.layer_id()), (Some(AL::Bottom), 32), "the fill moved too");
    }
    others_same(&before, &doc, &["Polygons6", "Regions6", "ShapeBasedRegions6"]);
    let mut back = reopen(&doc, &src);
    assert_eq!(pour(&mut back).layer, Layer::Copper(1));
    assert_eq!(pour(&mut back).fill.len(), 1, "the fill comes back with it");
    std::fs::remove_dir_all(src.parent().unwrap()).ok();
}

#[test]
fn an_edited_pours_neck_width_is_written_and_read_back() {
    let (src, mut p) = synthetic("neck");
    assert_eq!(pour(&mut p).settings.min_width, None);
    pour(&mut p).settings.min_width = Some(254_000);
    let (doc, r) = render_doc(&p, &src);
    assert_eq!(r.changed.get("Polygons6"), Some(&1), "{r:?}");
    assert!(!r.warnings.iter().any(|w| w.contains("pour settings")), "{:?}", r.warnings);
    assert_eq!(doc.polygons()[0].get("REMOVENECKS").as_deref(), Some("TRUE"));
    assert_eq!(doc.polygons()[0].get("NECKWIDTHTHRESHOLD").as_deref(), Some("10mil"));
    let mut back = reopen(&doc, &src);
    assert_eq!(pour(&mut back).settings.min_width, Some(254_000));

    pour(&mut back).settings.min_width = Some(0);
    let (doc, _) = render_doc(&back, &src);
    assert_eq!(doc.polygons()[0].get("REMOVENECKS").as_deref(), Some("FALSE"));
    let mut back = reopen(&doc, &src);
    assert_eq!(pour(&mut back).settings.min_width, Some(0));

    pour(&mut back).settings.min_width = None;
    let (doc, _) = render_doc(&back, &src);
    assert_eq!((doc.polygons()[0].get("REMOVENECKS"), doc.polygons()[0].get("NECKWIDTHTHRESHOLD")), (None, None));
    let mut back = reopen(&doc, &src);
    assert_eq!(pour(&mut back).settings.min_width, None);
    std::fs::remove_dir_all(src.parent().unwrap()).ok();
}
