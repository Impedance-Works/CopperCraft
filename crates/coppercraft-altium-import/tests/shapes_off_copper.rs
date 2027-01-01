//! Poured polygons that are not on copper keep their fill as a plain shape on its own layer.
//! Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{OutlineVertex, PcbDoc, Primitive, PropRecord, Record, Region, build};
use coppercraft_altium_import::writeback::{Report, render, render_new};
use coppercraft_altium_import::{Imported, import};
use coppercraft_model::Project;
use coppercraft_model::pcb::{Kind, Layer, RegionKind};
use std::path::PathBuf;

/// The layer of each polygon in the file, whether the file has its fill, and whether it is shelved.
const POLYGONS: [(&str, u8, bool, bool); 8] = [
    ("TOP", 1, true, false),
    ("TOPOVERLAY", 33, true, false),
    ("BOTTOMSOLDER", 38, true, false),
    ("TOPPASTE", 35, true, false),
    ("MECHANICAL3", 59, true, false),
    ("KEEPOUT", 56, true, false),
    ("BOTTOMOVERLAY", 34, false, false),
    ("BOTTOMOVERLAY", 34, true, true),
];

/// Polygons P0 to P7, 1 inch square and 2 inches apart.
fn board(name: &str, polygons: &[(&str, u8, bool, bool)]) -> (tempfile::TempDir, PathBuf, Imported, Vec<u8>) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    for (k, &(layer, id, filled, shelved)) in polygons.iter().enumerate() {
        let corners = [(0, 0), (1000, 0), (1000, 1000), (0, 1000)].map(|(x, y)| (x + 2000 * k as i32, y));
        let name = format!("P{k}").bytes().map(|b| b.to_string()).collect::<Vec<_>>().join(",");
        let mut kv = vec![("LAYER".to_string(), layer.to_string()), ("NAME".into(), name), ("SHELVED".into(), if shelved { "TRUE" } else { "FALSE" }.into())];
        for (n, (x, y)) in corners.iter().chain(corners.first()).enumerate() {
            kv.extend([(format!("KIND{n}"), "0".into()), (format!("VX{n}"), format!("{x}mil")), (format!("VY{n}"), format!("{y}mil"))]);
        }
        doc.polygons_mut().push(PropRecord::from_pairs(&kv));
        if filled {
            let outline: Vec<OutlineVertex> = corners.iter().map(|&(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None }).collect();
            let of = |shape| {
                let mut raw = build::region(id, &PropRecord::from_pairs(&[("V7_LAYER", layer), ("KIND", "0")]), &outline, shape).raw().to_vec();
                // The polygon it fills, after the type, length, layer, flags and net.
                raw[10..12].copy_from_slice(&(k as u16).to_le_bytes());
                Region::from_raw(raw)
            };
            let (a, b) = (of(false), of(true));
            assert_eq!((a.polygon(), b.polygon()), (Some(k as u16), Some(k as u16)));
            doc.regions_mut().push(a);
            doc.shape_regions_mut().push(b);
        }
    }
    let src = dir.path().join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    let (got, bytes) = (import(&src).unwrap(), std::fs::read(&src).unwrap());
    (dir, src, got, bytes)
}

fn shapes(p: &Project) -> Vec<(Layer, i64, RegionKind)> {
    p.boards[0].items.iter().filter_map(|i| if let Kind::Region { layer, polygon, kind } = &i.kind { Some((*layer, (polygon.bbox().min.x as f64 / 50_800_000.0).round() as i64, *kind)) } else { None }).collect()
}

const KEPT: [(Layer, i64, RegionKind); 5] = [
    (Layer::TopOverlay, 1, RegionKind::Copper),
    (Layer::BottomSolder, 2, RegionKind::Copper),
    (Layer::TopPaste, 3, RegionKind::Copper),
    (Layer::Mechanical(3), 4, RegionKind::Copper),
    (Layer::KeepOut, 5, RegionKind::KeepOut),
];

fn pcb(files: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    files.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1
}

#[test]
fn a_fill_off_the_copper_is_a_shape_on_its_layer_and_is_plotted() {
    let (_dir, src, got, bytes) = board("kept", &POLYGONS);
    let b = &got.project.boards[0];
    assert_eq!(b.items.iter().filter(|i| matches!(i.kind, Kind::Pour(_))).count(), 1, "the one on copper is still a pour");
    assert_eq!(shapes(&got.project), KEPT);
    let said = |name: &str, layer: &str| got.warnings.iter().filter(|w| w.contains(&format!("polygon {name} on {layer} "))).cloned().collect::<Vec<_>>();
    for (k, &(layer, ..)) in POLYGONS.iter().enumerate() {
        let w = said(&format!("P{k}"), layer);
        let want = match k { 0 => { assert!(w.is_empty(), "{w:?}"); continue } 6 => "missing from Gerbers", 7 => "is shelved", _ => "plain shape that no longer repours" };
        assert!(w.len() == 1 && w[0].contains(want), "{k}: {w:?}");
    }
    let plots = coppercraft_gerber::render(b, &coppercraft_gerber::Options::default());
    let regions = |end: &str| plots.iter().find(|p| p.0.ends_with(end)).unwrap().1.matches("G36*").count();
    assert_eq!((regions("F_Silkscreen.gbr"), regions("B_Mask.gbr"), regions("F_Paste.gbr"), regions("F_Mask.gbr"), regions("B_Silkscreen.gbr")), (1, 1, 1, 0, 0));
    let untouched = render(&got.project, &src).unwrap();
    assert!(pcb(untouched.0) == bytes && untouched.1.warnings.is_empty(), "an untouched board changed: {:?}", untouched.1.warnings);
    // A new file has them as shapes of their own.
    let out = src.with_file_name("New.PcbDoc");
    std::fs::write(&out, pcb(render_new(&got.project).unwrap().0)).unwrap();
    assert_eq!(shapes(&import(&out).unwrap().project), KEPT);
}

#[test]
fn a_kept_shape_can_be_moved_and_deleted_in_the_original_file() {
    let (_dir, src, got, _) = board("edit", &POLYGONS[..2]);
    let mut p = got.project.clone();
    for i in &mut p.boards[0].items {
        if let Kind::Region { polygon, .. } = &mut i.kind { polygon.outline.iter_mut().for_each(|q| q.y += 2_540_000) }
    }
    let (files, r) = render(&p, &src).unwrap();
    let said = |r: &Report| matches!(&r.warnings[..], [w] if w.contains("a repour there brings the old shapes back") && w.contains("move or delete these polygons in Altium too: P1 on TOPOVERLAY at 63.500, 12.700 mm"));
    assert!(said(&r), "{:?}", r.warnings);
    let d = PcbDoc::from_bytes(&pcb(files)).unwrap();
    let low = |r: &Region, shape| r.outline(shape).iter().map(|v| v.y).fold(f64::MAX, f64::min).round();
    assert_eq!((low(&d.regions()[1], false), low(&d.shape_regions()[1], true), low(&d.regions()[0], false)), (1_000_000.0, 1_000_000.0, 0.0));
    p.boards[0].items.retain(|i| !matches!(i.kind, Kind::Region { .. }));
    let (files, r) = render(&p, &src).unwrap();
    assert!(said(&r), "{:?}", r.warnings);
    let d = PcbDoc::from_bytes(&pcb(files)).unwrap();
    assert_eq!((d.regions().len(), d.shape_regions().len()), (1, 1));
}

/// A board from before they were kept has none of them: writing it back leaves the file's alone, and
/// it is to be imported again, unless its file has none.
#[test]
fn an_older_import_leaves_them_in_the_file_and_is_to_be_imported_again() {
    let (_dir, src, got, bytes) = board("older", &POLYGONS);
    let mut old = got.project.clone();
    old.boards[0].imported = 12;
    old.boards[0].items.retain(|i| !matches!(i.kind, Kind::Region { .. }));
    let (files, r) = render(&old, &src).unwrap();
    assert!(r.deleted.is_empty() && pcb(files) == bytes, "{:?}", r.deleted);
    let Kind::Pour(pour) = &mut old.boards[0].items[0].kind else { panic!("no pour") };
    pour.name = "GROUND".into();
    let d = PcbDoc::from_bytes(&pcb(render(&old, &src).unwrap().0)).unwrap();
    assert_eq!((d.polygons().len(), d.regions().len(), d.shape_regions().len()), (8, 7, 7), "an edit elsewhere took them away");
    assert!(got.read_otherwise(&old).is_some_and(|w| w.contains("not on a copper layer") && w.contains("import it again")));
    assert_eq!(got.read_otherwise(&got.project), None);

    let (_dir, _src, got, _) = board("plain", &[POLYGONS[0], POLYGONS[6], POLYGONS[7]]);
    let mut old = got.project.clone();
    old.boards[0].imported = 12;
    assert_eq!(got.read_otherwise(&old), None);
}
