//! A filled region, a pour cutout or a keepout region edited or deleted here is so in the Altium
//! file it came from, in both places Altium keeps it (#621). A hand-made board, and public ones
//! when `COPPERCRAFT_CORPUS` names their folder.

use coppercraft_altium::pcb::{PcbDoc, Primitive, Record, Region, nm_to_units};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{Report, export_new, render};
use coppercraft_model::geom::{Point, Polygon, distance_to_segment, pt};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, RegionKind};
use coppercraft_model::{Id, Project};
use std::path::{Path, PathBuf};

const MM: i64 = 1_000_000;

fn square(x: i64, y: i64, side: i64) -> Vec<Point> {
    [(0, 0), (side, 0), (side, side), (0, side)].map(|(a, b)| pt((x + a) * MM, (y + b) * MM)).to_vec()
}

/// A board with a filled region that has a hole, a pour cutout, a keepout region and one more
/// filled region, as read from the Altium file at the path.
fn board(name: &str) -> (Project, PathBuf, tempfile::TempDir) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    let mut holed = Polygon::new(square(0, 0, 10));
    holed.holes.push(square(3, 3, 2));
    let shapes = [(holed, RegionKind::Copper), (Polygon::new(square(20, 0, 5)), RegionKind::Cutout), (Polygon::new(square(30, 0, 5)), RegionKind::KeepOut), (Polygon::new(square(40, 0, 5)), RegionKind::Copper)];
    for (k, (polygon, kind)) in shapes.into_iter().enumerate() {
        b.items.push(Item { id: Id(9000 + k as u64), origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon, kind } }.into());
    }
    let mut p = Project::new("P");
    p.boards.push(b.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    let p = import(&src).unwrap().project;
    assert_eq!(regions(&p).len(), 4);
    (p, src, dir)
}

fn regions(p: &Project) -> Vec<(Layer, Polygon, RegionKind)> {
    p.boards[0].items.iter().filter_map(|i| if let Kind::Region { layer, polygon, kind } = &i.kind { Some((*layer, polygon.clone(), *kind)) } else { None }).collect()
}

fn written(p: &Project, src: &Path) -> (PcbDoc, Report) {
    let (files, r) = render(p, src).unwrap();
    let name = src.file_name().unwrap().to_string_lossy();
    (PcbDoc::from_bytes(&files.iter().find(|f| f.0.rsplit('/').next() == Some(&*name)).unwrap().1).unwrap(), r)
}

/// The regions of the file after `edit`, read back, and that both copies say the same.
fn edited(name: &str, edit: impl Fn(&mut Project)) -> (Vec<(Layer, Polygon, RegionKind)>, PcbDoc, Report) {
    let (mut p, src, _dir) = board(name);
    edit(&mut p);
    let want = regions(&p);
    let (d, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    d.to_compound().write(&src).unwrap();
    let got = regions(&import(&src).unwrap().project);
    same(&got, &want);
    assert_eq!(d.regions().len(), d.shape_regions().len());
    for (a, b) in d.regions().iter().zip(d.shape_regions()) {
        let main = |r: &Region| (r.layer_id(), r.v7_layer(), r.kind(), r.is_keepout(), r.net());
        assert_eq!(main(a), main(b));
        let near = |a: &[coppercraft_altium::pcb::Vertex], b: &[coppercraft_altium::pcb::Vertex]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.x - b.x).abs() <= 1.0 && (a.y - b.y).abs() <= 1.0);
        assert!(near(&a.outline(false), &b.outline(true)));
        let (a, b) = (a.holes(false).unwrap(), b.holes(true).unwrap());
        assert!(a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| near(a, b)));
    }
    (got, d, r)
}

fn same(got: &[(Layer, Polygon, RegionKind)], want: &[(Layer, Polygon, RegionKind)]) {
    assert_eq!(got.len(), want.len());
    // Corners less than a file unit (2.54 nm) apart can become one when written, so a real outline
    // may have fewer: then every corner of each must lie on the other, as closely as one by one.
    let on = |a: &[Point], b: &[Point]| a.iter().all(|&q| b.iter().zip(b.iter().cycle().skip(1)).any(|(&s, &e)| distance_to_segment(q, s, e) < 5.0));
    let near = |a: &[Point], b: &[Point]| if a.len() == b.len() { a.iter().zip(b).all(|(a, b)| a.distance(*b) < 5.0) } else { on(a, b) && on(b, a) };
    for (a, b) in got.iter().zip(want) {
        assert!((a.0, a.2) == (b.0, b.2) && near(&a.1.outline, &b.1.outline) && a.1.holes.len() == b.1.holes.len() && a.1.holes.iter().zip(&b.1.holes).all(|(a, b)| near(a, b)), "{a:?}\n{b:?}");
    }
}

fn region(p: &mut Project, k: usize) -> (&mut Layer, &mut Polygon, &mut RegionKind) {
    let Kind::Region { layer, polygon, kind } = &mut p.boards[0].items[k].kind else { unreachable!() };
    (layer, polygon, kind)
}

#[test]
fn a_region_is_moved_reshaped_and_put_on_another_layer() {
    let shift = |p: &mut Polygon, d: Point| p.outline.iter_mut().chain(p.holes.iter_mut().flatten()).for_each(|q| *q = *q + d);
    let (_, d, r) = edited("moved", |p| (0..3).for_each(|k| shift(region(p, k).1, pt(MM, 2 * MM))));
    assert_eq!((r.changed.get("Regions6"), r.changed.len(), r.deleted.len()), (Some(&3), 1, 0));
    // The file holds parts of a unit here.
    assert!((d.regions()[0].outline(false)[0].x - f64::from(nm_to_units(MM))).abs() < 1.0);
    edited("shape", |p| {
        region(p, 0).1.outline.insert(1, pt(5 * MM, -MM));
        region(p, 0).1.holes[0][0] = pt(2 * MM, 2 * MM);
        region(p, 0).1.holes.push(square(7, 7, 1));
        region(p, 1).1.outline.pop();
        region(p, 2).1.outline[2] = pt(37 * MM, 7 * MM);
    });
    edited("no holes", |p| region(p, 0).1.holes.clear());
    edited("layer", |p| (0..4).for_each(|k| *region(p, k).0 = Layer::Copper(1)));
    edited("silk", |p| *region(p, 3).0 = Layer::TopOverlay);
}

#[test]
fn a_region_of_another_kind_is_so_in_the_file() {
    edited("kinds", |p| {
        *region(p, 0).2 = RegionKind::KeepOut;
        *region(p, 1).2 = RegionKind::Copper;
        *region(p, 2).2 = RegionKind::Cutout;
        *region(p, 3).2 = RegionKind::KeepOut;
    });
}

#[test]
fn a_deleted_region_is_gone_from_both_places() {
    for k in 0..4 {
        let (_, d, r) = edited(&format!("gone{k}"), |p| _ = p.boards[0].items.remove(k));
        assert_eq!((d.regions().len(), r.deleted.get("Regions6"), r.deleted.get("ShapeBasedRegions6")), (3, Some(&1), Some(&1)));
    }
    let (_, d, _) = edited("all", |p| p.boards[0].items.clear());
    assert!(d.regions().is_empty() && d.shape_regions().is_empty());
}

/// A region the file keeps only in ShapeBasedRegions6 is edited and deleted there.
#[test]
fn a_shape_only_region_is_edited_and_deleted_in_its_file() {
    let (_, src, _dir) = board("shape-only");
    let mut doc = PcbDoc::read(&src).unwrap();
    doc.regions_mut().clear();
    doc.to_compound().write(&src).unwrap();
    let mut p = import(&src).unwrap().project;
    assert_eq!(p.boards[0].items.len(), 4);
    assert!(p.boards[0].items.iter().all(|i| i.origin.as_ref().is_some_and(|o| o.stream == "ShapeBasedRegions6")));
    let Kind::Region { polygon, .. } = &mut p.boards[0].items[0].kind else { unreachable!() };
    polygon.outline.iter_mut().for_each(|q| *q = *q + pt(MM, MM));
    let (d, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!((d.regions().len(), d.shape_regions().len(), r.changed.get("ShapeBasedRegions6")), (0, 4, Some(&1)));
    p.boards[0].items.remove(0);
    let (d, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!((d.regions().len(), d.shape_regions().len(), r.deleted.get("ShapeBasedRegions6")), (0, 3, Some(&1)));
}

/// The free regions of real boards: every third moved, every third reshaped, every third deleted.
#[test]
fn real_regions_are_edited_and_deleted() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("real_regions_are_edited_and_deleted", "COPPERCRAFT_CORPUS");
        return;
    }
    for f in files {
        let d = PcbDoc::read(&f).unwrap();
        let mut p = import(&f).unwrap().project;
        let (mut n, mut gone) = ([0; 3], vec![]);
        let b = &mut *p.boards[0];
        let mut touched = std::collections::BTreeSet::new();
        for (k, i) in b.items.iter_mut().filter(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Regions6")).enumerate() {
            let at = i.origin.as_ref().unwrap().index as usize;
            let Kind::Region { polygon, .. } = &mut i.kind else { continue };
            touched.insert(at);
            n[k % 3] += 1;
            match k % 3 {
                0 => polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|q| *q = *q + pt(MM, MM)),
                1 => polygon.outline[0] = polygon.outline[0] + pt(12_700, 25_400),
                _ => gone.push(i.id),
            }
        }
        let b = &mut *p.boards[0];
        b.items.retain(|i| !gone.contains(&i.id));
        let want = regions(&p);
        let (out, r) = written(&p, &f);
        let named: Vec<&String> = r.warnings.iter().filter(|w| w.contains("Regions6")).collect();
        println!("regions: {} moved, {} reshaped, {} deleted; {} warnings; {} and {} records, before {} and {}", n[0], n[1], n[2], named.len(), out.regions().len(), out.shape_regions().len(), d.regions().len(), d.shape_regions().len());
        assert!(named.is_empty(), "{named:?}");
        assert_eq!((out.regions().len(), out.shape_regions().len()), (d.regions().len() - n[2], d.shape_regions().len() - if d.shape_regions().is_empty() { 0 } else { n[2] }));
        let left: Vec<&Region> = d.regions().iter().enumerate().filter(|(k, _)| !touched.contains(k)).map(|x| x.1).collect();
        let same_bytes = out.regions().iter().filter(|r| left.iter().any(|l| l.raw() == r.raw())).count();
        assert!(same_bytes >= left.len(), "{same_bytes} of {} others are as they were", left.len());
        let back = coppercraft_altium_import::board(&mut Project::new("back"), &out, "Back.PcbDoc", &mut vec![]);
        let mut q = Project::new("q");
        q.boards.push(back.into());
        same(&regions(&q), &want);
    }
}
