//! A shelved Altium polygon is shelved here too, not copper, and write-back keeps it that way.
//! Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{OutlineArc, OutlineVertex, PcbDoc, Primitive, PropRecord, Record, Region, build};
use coppercraft_altium_import::writeback::{Report, export};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Kind, Pour};
use coppercraft_model::{Project, Shared};
use std::path::PathBuf;

/// A board with one GND polygon on the top layer and its stored fill.
fn synthetic(name: &str, shelved: &str) -> (PathBuf, Project, tempfile::TempDir) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("in")).unwrap();
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer")]));
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "GND")]));
    let mut kv = vec![("LAYER".to_string(), "TOP".to_string()), ("NET".into(), "0".into()), ("NAME".into(), "71,114,111,117,110,100".into()), ("POURINDEX".into(), "0".into()), ("SHELVED".into(), shelved.into())];
    let corners = [(0, 0), (1000, 0), (1000, 1000), (0, 1000)];
    for (k, (x, y)) in corners.iter().chain(corners.first()).enumerate() {
        kv.extend([(format!("KIND{k}"), "0".into()), (format!("VX{k}"), format!("{x}mil")), (format!("VY{k}"), format!("{y}mil"))]);
    }
    doc.polygons_mut().push(PropRecord::from_pairs(&kv));
    let outline: Vec<OutlineVertex> = corners.iter().map(|&(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None }).collect();
    let region = build::region(1, &PropRecord::from_pairs(&[("V7_LAYER", "TOP")]), &outline, false);
    let mut raw = region.raw().to_vec();
    // The polygon the region fills, in the common header after the type, length, layer, flags and net.
    raw[10..12].copy_from_slice(&0u16.to_le_bytes());
    let region = Region::from_raw(raw);
    assert_eq!(region.polygon(), Some(0));
    doc.regions_mut().push(region);
    let src = dir.path().join("in/Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    let project = coppercraft_altium_import::import(&src).unwrap().project;
    (src, project, dir)
}

fn write_back(p: &Project, src: &PathBuf) -> (Report, PcbDoc, Vec<u8>) {
    let out = src.parent().unwrap().parent().unwrap().join("out");
    let r = export(p, src, &out).unwrap();
    let bytes = std::fs::read(out.join("Board.PcbDoc")).unwrap();
    (r, PcbDoc::from_bytes(&bytes).unwrap(), bytes)
}

fn pours(items: &[Shared<coppercraft_model::pcb::Item>]) -> Vec<&Pour> {
    items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some(p) } else { None }).collect()
}

/// Move the pour from the board to the shelf or back, as shelving and restoring do.
fn flip(p: &mut Project) {
    let b = &mut p.boards[0];
    if let Some(mut it) = b.shelved.pop() {
        let Kind::Pour(pour) = &mut it.kind else { unreachable!() };
        pour.fill = vec![coppercraft_model::geom::Polygon { outline: pour.outline.clone(), holes: vec![] }].into();
        pour.poured = 1;
        b.items.push(it);
    } else {
        let k = b.items.iter().position(|i| matches!(i.kind, Kind::Pour(_))).unwrap();
        let mut it = b.items.remove(k);
        let Kind::Pour(pour) = &mut it.kind else { unreachable!() };
        pour.fill.clear();
        b.shelved.push(it);
    }
}

#[test]
fn an_unchanged_shelved_polygon_is_shelved_here_and_written_back_as_it_was() {
    let (src, p, _dir) = synthetic("same", "TRUE");
    let b = &p.boards[0];
    assert_eq!((pours(&b.items).len(), pours(&b.shelved).len()), (0, 1), "shelved, not copper");
    assert!(pours(&b.shelved)[0].fill.is_empty());
    let (r, _, bytes) = write_back(&p, &src);
    assert!(r.changed.is_empty() && r.deleted.is_empty() && r.added.is_empty() && r.warnings.is_empty(), "{:?} {:?}", r.changed, r.warnings);
    assert!(bytes == std::fs::read(&src).unwrap());
}

#[test]
fn restoring_a_shelved_polygon_clears_shelved() {
    let (src, mut p, _dir) = synthetic("restore", "TRUE");
    flip(&mut p);
    let (r, doc, _) = write_back(&p, &src);
    assert_eq!(doc.polygons()[0].get("SHELVED").as_deref(), Some("FALSE"));
    assert_eq!(r.changed.get("Polygons6"), Some(&1));
    assert!(r.warnings.iter().any(|w| w.contains("Ground") && w.contains("repour")), "{:?}", r.warnings);
}

#[test]
fn shelving_a_pour_sets_shelved_and_writes_no_fill() {
    let (src, mut p, _dir) = synthetic("shelve", "FALSE");
    assert_eq!(pours(&p.boards[0].items).len(), 1);
    flip(&mut p);
    let (r, doc, _) = write_back(&p, &src);
    assert_eq!(doc.polygons()[0].get("SHELVED").as_deref(), Some("TRUE"));
    assert!(doc.regions().is_empty(), "no fill");
    assert_eq!((r.changed.get("Polygons6"), r.deleted.get("Regions6")), (Some(&1), Some(&1)));
}

#[test]
fn a_shelved_pour_is_in_an_export_as_new_files() {
    let (src, p, _dir) = synthetic("fresh", "TRUE");
    let out = src.parent().unwrap().parent().unwrap().join("fresh");
    coppercraft_altium_import::writeback::export_new(&p, &out).unwrap();
    let pcb = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().path()).find(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("PcbDoc"))).unwrap();
    let doc = PcbDoc::from_bytes(&std::fs::read(pcb).unwrap()).unwrap();
    assert_eq!(doc.polygons().len(), 1);
    assert_eq!(doc.polygons()[0].get("SHELVED").as_deref(), Some("TRUE"));
}

#[test]
fn a_new_shelved_pour_is_written_shelved() {
    let (src, mut p, _dir) = synthetic("new", "FALSE");
    let mut it = p.boards[0].items.iter().find(|i| matches!(i.kind, Kind::Pour(_))).unwrap().clone();
    it.id = p.new_id();
    it.origin = None;
    let Kind::Pour(pour) = &mut it.kind else { unreachable!() };
    pour.name = "Spare".into();
    pour.fill.clear();
    p.boards[0].shelved.push(it);
    let (r, doc, _) = write_back(&p, &src);
    assert_eq!(doc.polygons().len(), 2);
    assert_eq!(doc.polygons()[1].get("SHELVED").as_deref(), Some("TRUE"));
    assert_eq!(r.added.get("Polygons6"), Some(&1));
}

#[test]
fn an_older_import_that_kept_a_shelved_polygon_on_the_board_leaves_it_shelved() {
    let (src, mut p, _dir) = synthetic("older", "TRUE");
    let b = &mut p.boards[0];
    let it = b.shelved.pop().unwrap();
    b.items.push(it);
    let (r, _, bytes) = write_back(&p, &src);
    assert!(r.changed.is_empty() && r.warnings.is_empty(), "{:?} {:?}", r.changed, r.warnings);
    assert!(bytes == std::fs::read(&src).unwrap());
}

/// R114: the file keeps the copper Altium poured, so a track moved into it sits on top of that
/// copper until the polygon is repoured there, whether or not it was repoured here.
#[test]
fn a_pour_whose_copper_changed_is_named_for_repouring() {
    let (src, _dir) = beside_a_track("stale", false);
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    let (r, _, bytes) = write_back(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(bytes == std::fs::read(&src).unwrap());

    into_the_polygon(&mut p);
    named(&p, &src);
    coppercraft_pour::repour_all(&mut p.boards[0]).unwrap();
    assert!(coppercraft_pour::stale(&p.boards[0]).is_empty());
    named(&p, &src);
}

/// The same for a file that keeps the polygon's copper in ShapeBasedRegions6 alone.
#[test]
fn a_pour_with_only_shape_based_copper_is_named_for_repouring() {
    let (src, _dir) = beside_a_track("shape", true);
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    into_the_polygon(&mut p);
    named(&p, &src);
}

/// Hatch lines and shape based regions can reach past the polygon's outline. Copper put beside
/// that part, too far from the outline to count by itself, still asks for a repour.
#[test]
fn copper_beside_a_hatch_line_or_shape_region_past_the_outline_is_named() {
    for shape in [false, true] {
        let (src, _, _dir) = synthetic(if shape { "past-shape" } else { "past-hatch" }, "FALSE");
        let mut doc = PcbDoc::read(&src).unwrap();
        doc.regions_mut().clear();
        // Both reach x = 1100 mil, 100 mil past the outline.
        if shape {
            let corners = [(900, 0), (1100, 0), (1100, 1000), (900, 1000)];
            let outline: Vec<OutlineVertex> = corners.iter().map(|&(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None }).collect();
            let mut raw = build::region(1, &PropRecord::from_pairs(&[("V7_LAYER", "TOP")]), &outline, true).raw().to_vec();
            raw[10..12].copy_from_slice(&0u16.to_le_bytes());
            doc.shape_regions_mut().push(Region::from_raw(raw));
        } else {
            doc.polygons_mut()[0].set("HATCHSTYLE", "45Degree");
            let x = 10_000_000;
            doc.tracks_mut().push(track(0, [x, 1_000_000, x, 9_000_000, 2_000_000]));
        }
        doc.to_compound().write(&src).unwrap();
        let mut p = coppercraft_altium_import::import(&src).unwrap().project;
        let (r, ..) = write_back(&p, &src);
        assert!(!r.warnings.iter().any(|w| w.contains("still what Altium poured")), "{:?}", r.warnings);

        // A 10 mil track of no net, 5 mil clear of that copper.
        let id = p.new_id();
        let x = 1_110 * 25_400;
        let kind = Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(0), a: pt(x, 5_080_000), b: pt(x, 20_320_000), width: 254_000 };
        p.boards[0].items.push(coppercraft_model::pcb::Item { id, origin: None, net: None, kind }.into());
        named(&p, &src);
    }
}

/// A shape based region whose arcs make its edge: the arcs, not only the points where they meet,
/// reach past the polygon's outline.
#[test]
fn copper_beside_the_arc_of_a_shape_region_past_the_outline_is_named() {
    let (src, _, _dir) = synthetic("past-arc", "FALSE");
    let mut doc = PcbDoc::read(&src).unwrap();
    doc.regions_mut().clear();
    // A 100 mil round fill at x = 1000 mil: its arc reaches x = 1100 mil, past the outline at 1000.
    let arc = |start, end| Some(OutlineArc { cx: 1000 * 10_000, cy: 500 * 10_000, radius: 100 * 10_000, start_angle: start, end_angle: end });
    let outline = vec![
        OutlineVertex { x: 1100 * 10_000, y: 500 * 10_000, arc: arc(0.0, 180.0) },
        OutlineVertex { x: 900 * 10_000, y: 500 * 10_000, arc: arc(180.0, 360.0) },
    ];
    let mut raw = build::region(1, &PropRecord::from_pairs(&[("V7_LAYER", "TOP")]), &outline, true).raw().to_vec();
    raw[10..12].copy_from_slice(&0u16.to_le_bytes());
    doc.shape_regions_mut().push(Region::from_raw(raw));
    doc.to_compound().write(&src).unwrap();
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    let (r, ..) = write_back(&p, &src);
    assert!(!r.warnings.iter().any(|w| w.contains("still what Altium poured")), "{:?}", r.warnings);

    let id = p.new_id();
    let x = 1_110 * 25_400;
    let kind = Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(0), a: pt(x, 5_080_000), b: pt(x, 20_320_000), width: 254_000 };
    p.boards[0].items.push(coppercraft_model::pcb::Item { id, origin: None, net: None, kind }.into());
    named(&p, &src);
}

/// A top layer track record of no net: its ends and width, for polygon `polygon` or none (0xFFFF).
fn track(polygon: u16, at: [i32; 5]) -> coppercraft_altium::pcb::Track {
    let mut d = vec![1u8, 0x0C, 0x00, 0xFF, 0xFF];
    d.extend_from_slice(&polygon.to_le_bytes());
    d.extend_from_slice(&[0xFF; 6]);
    for v in at {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.extend_from_slice(&[0; 12]);
    let mut raw = vec![4u8];
    raw.extend_from_slice(&(d.len() as u32).to_le_bytes());
    raw.extend(d);
    coppercraft_altium::pcb::Track::from_raw(raw)
}

fn named(p: &Project, src: &PathBuf) {
    let (r, ..) = write_back(p, src);
    assert!(r.warnings.iter().any(|w| w.contains("Ground") && w.contains("Repour All")), "{:?}", r.warnings);
}

/// A pour whose copper is stored only in ShapeBasedRegions6 comes in with that fill, current
/// until copper near it changes.
#[test]
fn shape_based_regions_are_read_as_pour_copper() {
    let (src, _, _dir) = synthetic("shape-fill", "FALSE");
    let mut doc = PcbDoc::read(&src).unwrap();
    let r = doc.regions_mut().remove(0);
    let outline: Vec<OutlineVertex> = r.outline(false).iter().map(|v| OutlineVertex { x: v.x as i32, y: v.y as i32, arc: None }).collect();
    let mut raw = build::region(1, &r.props(), &outline, true).raw().to_vec();
    raw[10..12].copy_from_slice(&0u16.to_le_bytes());
    doc.shape_regions_mut().push(Region::from_raw(raw));
    assert_eq!((doc.regions().len(), doc.shape_regions().len()), (0, 1));
    doc.to_compound().write(&src).unwrap();

    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    let (id, fill) = p.boards[0].items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some((i.id, p.fill.len())) } else { None }).unwrap();
    assert_eq!(fill, 1, "the shape-based fill is read");
    assert_eq!(coppercraft_pour::stale(&p.boards[0]), [], "an imported pour is current");
    let track = coppercraft_model::pcb::Item {
        id: p.new_id(), origin: None, net: None,
        kind: Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(0), a: coppercraft_model::geom::pt(5_080_000, 5_080_000), b: coppercraft_model::geom::pt(10_160_000, 5_080_000), width: 254_000 },
    };
    p.boards[0].items.push(track.into());
    assert_eq!(coppercraft_pour::stale(&p.boards[0]), [id], "copper near it makes it out of date");
}

/// A hatched polygon's copper is its hatching tracks and arcs, each as wide as its own width,
/// read as the pour's fill and current until copper near it changes.
#[test]
fn hatched_pour_copper_counts_the_width_of_its_hatch_lines() {
    let (src, _, _dir) = synthetic("hatch-fill", "FALSE");
    let mut doc = PcbDoc::read(&src).unwrap();
    doc.regions_mut().clear();
    doc.polygons_mut()[0].set("HATCHSTYLE", "45Degree");
    // A 10 mil hatch line from 300 to 500 mil at y = 500 mil, belonging to polygon 0.
    let mut d = vec![1u8, 0x0C, 0x00, 0xFF, 0xFF];
    d.extend_from_slice(&[0x00; 2]);
    d.extend_from_slice(&[0xFF; 2]);
    d.extend_from_slice(&[0xFF; 4]);
    for v in [3_000_000i32, 5_000_000, 5_000_000, 5_000_000, 100_000] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.extend_from_slice(&[0; 12]);
    let mut raw = vec![4u8];
    raw.extend_from_slice(&(d.len() as u32).to_le_bytes());
    raw.extend(d);
    let line = coppercraft_altium::pcb::Track::from_raw(raw);
    assert_eq!(line.polygon(), Some(0));
    doc.tracks_mut().push(line);
    doc.to_compound().write(&src).unwrap();

    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    let (id, fill) = p.boards[0].items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some((i.id, p.fill.clone())) } else { None }).unwrap();
    let lo = fill.iter().flat_map(|f| f.outline.iter().map(|q| q.x)).min().unwrap();
    assert!(fill.len() == 1 && (lo - 7_493_000).abs() < 2_000, "the hatch line's half width is in the fill: {lo}");
    assert_eq!(coppercraft_pour::stale(&p.boards[0]), [], "an imported hatched pour is current");
    let track = coppercraft_model::pcb::Item {
        id: p.new_id(), origin: None, net: None,
        kind: Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(0), a: coppercraft_model::geom::pt(5_080_000, 20_320_000), b: coppercraft_model::geom::pt(20_320_000, 20_320_000), width: 254_000 },
    };
    p.boards[0].items.push(track.into());
    assert_eq!(coppercraft_pour::stale(&p.boards[0]), [id], "copper near it makes it out of date");
}

/// A board imported before shape based and hatched pour copper was read keeps its file byte for
/// byte, with no warning that its copper changed.
#[test]
fn an_older_import_leaves_shape_based_and_hatched_pour_copper_alone() {
    for shape in [false, true] {
        let (src, _, _dir) = synthetic(if shape { "old-shape" } else { "old-hatch" }, "FALSE");
        let mut doc = PcbDoc::read(&src).unwrap();
        if shape {
            let r = doc.regions_mut().remove(0);
            let outline: Vec<OutlineVertex> = r.outline(false).iter().map(|v| OutlineVertex { x: v.x as i32, y: v.y as i32, arc: None }).collect();
            let mut raw = build::region(1, &r.props(), &outline, true).raw().to_vec();
            raw[10..12].copy_from_slice(&0u16.to_le_bytes());
            doc.shape_regions_mut().push(Region::from_raw(raw));
        } else {
            doc.regions_mut().clear();
            doc.polygons_mut()[0].set("HATCHSTYLE", "45Degree");
            doc.tracks_mut().push(track(0, [3_000_000, 5_000_000, 5_000_000, 5_000_000, 100_000]));
        }
        doc.to_compound().write(&src).unwrap();
        let original = std::fs::read(&src).unwrap();
        let mut p = coppercraft_altium_import::import(&src).unwrap().project;
        for it in p.boards[0].items.iter_mut() {
            if let Kind::Pour(q) = &mut it.kind {
                (q.fill, q.poured) = (Default::default(), 0);
            }
        }
        p.boards[0].imported = coppercraft_altium_import::SHAPE_POUR_REV - 1;
        let (r, _, bytes) = write_back(&p, &src);
        assert!(r.changed.is_empty() && r.deleted.is_empty() && r.added.is_empty() && r.warnings.is_empty(), "{shape}: {:?}", r.warnings);
        assert!(bytes == original, "{shape}: an older import changed its file");
    }
}

/// A polygon with no fill of its own does not take ordinary copper drawn inside it.
#[test]
fn an_outline_only_polygon_does_not_take_ordinary_copper() {
    let (src, _, _dir) = synthetic("outline-only", "FALSE");
    let mut doc = PcbDoc::read(&src).unwrap();
    doc.regions_mut().clear();
    doc.polygons_mut()[0].set("HATCHSTYLE", "None");
    doc.tracks_mut().push(track(0xFFFF, [3_000_000, 5_000_000, 5_000_000, 5_000_000, 100_000]));
    doc.to_compound().write(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let fill = p.boards[0].items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.fill.len()) } else { None }).unwrap();
    assert_eq!(fill, 0, "an outline-only polygon has no copper of its own");
}

/// Move the track of [`beside_a_track`] into the polygon.
fn into_the_polygon(p: &mut Project) {
    for it in &mut p.boards[0].items {
        if let Kind::Track { a, b, .. } = &mut it.kind {
            (a.y, b.y) = (a.y - 38_100_000, b.y - 38_100_000);
        }
    }
}

/// The board of [`synthetic`] with a track of no net well above the polygon, whose copper is only
/// in ShapeBasedRegions6 when `shape_based`.
fn beside_a_track(name: &str, shape_based: bool) -> (PathBuf, tempfile::TempDir) {
    let (src, _, dir) = synthetic(name, "FALSE");
    let mut doc = PcbDoc::read(&src).unwrap();
    // 100 mil long at y = 2000 mil.
    doc.tracks_mut().push(track(0xFFFF, [1_000_000, 20_000_000, 2_000_000, 20_000_000, 100_000]));
    if shape_based {
        let r = doc.regions_mut().remove(0);
        let outline: Vec<OutlineVertex> = r.outline(false).iter().map(|v| OutlineVertex { x: v.x as i32, y: v.y as i32, arc: None }).collect();
        let mut raw = build::region(1, &r.props(), &outline, true).raw().to_vec();
        raw[10..12].copy_from_slice(&0u16.to_le_bytes());
        doc.shape_regions_mut().push(Region::from_raw(raw));
        assert_eq!((doc.regions().len(), doc.shape_regions()[0].polygon()), (0, Some(0)));
    }
    doc.to_compound().write(&src).unwrap();
    (src, dir)
}

/// Altium stores a polygon's name as character codes.
#[test]
fn a_polygon_name_is_read_from_its_character_codes_and_written_back_as_them() {
    let (src, mut p, _dir) = synthetic("name", "FALSE");
    assert_eq!(pours(&p.boards[0].items)[0].name, "Ground");
    let raw = |d: &PcbDoc| d.polygons()[0].get("NAME").unwrap();
    let (r, doc, _) = write_back(&p, &src);
    assert_eq!((raw(&doc).as_str(), r.changed.get("Polygons6")), ("71,114,111,117,110,100", None));
    let rename = |p: &mut Project, name: &str| p.boards[0].items.iter_mut().for_each(|i| if let Kind::Pour(p) = &mut i.kind { p.name = name.into() });
    // A project imported before the codes were read has them as the name: nothing changed.
    rename(&mut p, "71,114,111,117,110,100");
    assert_eq!(write_back(&p, &src).0.changed.get("Polygons6"), None);
    rename(&mut p, "5 \u{3a9}");
    assert_eq!(raw(&write_back(&p, &src).1), "53,32,937");
}
