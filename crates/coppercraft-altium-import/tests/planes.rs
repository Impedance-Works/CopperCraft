//! An Altium internal plane is a negative layer: what is drawn on it is a void (R131, R132).
//! Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Layer as AL, OutlineVertex, PcbDoc, Primitive, PropRecord, Record, build};
use coppercraft_altium_import::writeback::export;
use coppercraft_model::geom::{Point, Polygon, pt};
use coppercraft_model::pcb::{Item, Kind, Layer, RegionKind};
use std::path::{Path, PathBuf};

/// Altium units (0.1 mil) to nanometres.
fn nm(mil: i32) -> i64 {
    i64::from(mil) * 25_400
}

/// Top, Internal Plane 1 on GND, Bottom. On the plane: a fill and a copper region, each
/// reaching over a GND via and a VCC via, and `extra` to add to the file.
fn synthetic(name: &str, extra: impl FnOnce(&mut PcbDoc)) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("in")).unwrap();
    let mut doc = PcbDoc::from_compound(Compound::default());
    let mut board: Vec<(String, String)> = [("LAYER1NEXT", "39"), ("LAYER39NEXT", "32"), ("LAYER32NEXT", "0"), ("PLANE1NETNAME", "GND")].map(|(k, v)| (k.into(), v.into())).to_vec();
    let corners = [(0, 0), (3000, 0), (3000, 3000), (0, 3000), (0, 0)];
    for (k, (x, y)) in corners.iter().enumerate() {
        board.extend([(format!("KIND{k}"), "0".into()), (format!("VX{k}"), format!("{x}mil")), (format!("VY{k}"), format!("{y}mil"))]);
    }
    let board: Vec<(&str, String)> = board.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    doc.board_records_mut().push(PropRecord::from_pairs(&board));
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "GND")]));
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "VCC")]));
    for y in [1000, 2000] {
        for (net, x) in [(0, 1000), (1, 1400)] {
            let mut v = build::via();
            v.set_x(x * 10_000);
            v.set_y(y * 10_000);
            v.set_diameter(500_000);
            v.set_hole(250_000);
            v.set_layers(1, 32);
            v.set_net(Some(net));
            doc.vias_mut().push(v);
        }
    }
    let mut f = build::fill();
    f.set_layer(AL::Plane(1));
    f.set_x1(9_000_000);
    f.set_y1(9_500_000);
    f.set_x2(15_000_000);
    f.set_y2(10_500_000);
    doc.fills_mut().push(f);
    let outline: Vec<OutlineVertex> = [(900, 1950), (1500, 1950), (1500, 2050), (900, 2050)].iter().map(|&(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None }).collect();
    doc.regions_mut().push(build::region(39, &PropRecord::from_pairs(&[("V7_LAYER", "PLANE1")]), &outline, false));
    extra(&mut doc);
    let src = dir.path().join("in/Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    (dir, src)
}

/// Whether the plane's Gerber has copper at `p`.
fn plane_copper(b: &coppercraft_model::pcb::Board, p: Point) -> bool {
    let files = coppercraft_gerber::render(b, &coppercraft_gerber::Options::default());
    let (name, text) = files.iter().find(|(n, _)| n.ends_with(".g1") || n.ends_with(".G1") || n.contains("In1") || n.ends_with(".gp1") || n.ends_with(".GP1")).unwrap_or_else(|| panic!("no inner layer in {:?}", files.iter().map(|f| &f.0).collect::<Vec<_>>()));
    coppercraft_gerber::read::read_text(name, text).dark_at(p)
}

fn cutouts(items: &[coppercraft_model::Shared<Item>]) -> usize {
    items.iter().filter(|i| matches!(i.kind, Kind::Region { layer: Layer::Plane(0), kind: RegionKind::Cutout, .. })).count()
}

fn records(path: &Path) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let d = PcbDoc::read(path).unwrap();
    (d.fills().iter().map(|f| f.raw().to_vec()).collect(), d.regions().iter().map(|r| r.raw().to_vec()).collect())
}

fn all_records(path: &Path) -> Vec<(&'static str, Vec<u8>)> {
    let d = PcbDoc::read(path).unwrap();
    let mut out = vec![];
    out.extend(d.tracks().iter().map(|x| ("Tracks6", x.raw().to_vec())));
    out.extend(d.arcs().iter().map(|x| ("Arcs6", x.raw().to_vec())));
    out.extend(d.fills().iter().map(|x| ("Fills6", x.raw().to_vec())));
    out.extend(d.texts().iter().map(|x| ("Texts6", x.raw().to_vec())));
    out.extend(d.regions().iter().map(|x| ("Regions6", x.raw().to_vec())));
    out
}

#[test]
fn a_fill_and_a_region_on_a_plane_are_voids_and_stay_as_they_were_in_altium() {
    let (dir, src) = synthetic("voids", |_| {});
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let b = &p.boards[0];
    assert!(!b.items.iter().any(|i| matches!(i.kind, Kind::Fill { .. } | Kind::Region { kind: RegionKind::Copper, .. })), "no copper on the plane");
    assert_eq!(cutouts(&b.items), 2);
    assert!(plane_copper(b, pt(nm(2500), nm(2500))), "the plane itself");
    // Between the two vias, which are on different nets.
    assert!(!plane_copper(b, pt(nm(1200), nm(1000))), "the fill would short GND to VCC");
    assert!(!plane_copper(b, pt(nm(1200), nm(2000))), "the region would short GND to VCC");

    let r = export(&p, &src, &dir.path().join("same")).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(records(&dir.path().join("same/Board.PcbDoc")) == records(&src));
}

#[test]
fn moving_or_deleting_a_void_from_a_fill_is_named_and_leaves_the_record() {
    let (dir, src) = synthetic("edited", |_| {});
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    for delete in [false, true] {
        let mut p = p.clone();
        edit_void(&mut p, "Fills6", delete, |polygon, _| polygon.outline.iter_mut().for_each(|q| q.x += nm(100)));
        let out = dir.path().join(delete.to_string());
        let r = export(&p, &src, &out).unwrap();
        assert!(r.warnings.iter().any(|w| w.contains("Fills6")), "delete={delete}: {:?}", r.warnings);
        assert!(records(&out.join("Board.PcbDoc")) == records(&src));
    }
}

/// Delete the void read from `stream`, or do `f` to it.
fn edit_void(p: &mut coppercraft_model::Project, stream: &str, delete: bool, f: impl Fn(&mut Polygon, &mut Layer)) {
    let items = &mut p.boards[0].items;
    let k = items.iter().position(|i| i.origin.as_ref().is_some_and(|o| o.stream == stream)).unwrap();
    if delete {
        items.remove(k);
    } else if let Kind::Region { polygon, layer, .. } = &mut items[k].kind {
        f(polygon, layer);
    }
}

#[test]
fn a_void_from_a_region_is_moved_deleted_and_put_on_a_copper_layer() {
    let (dir, src) = synthetic("region-void", |_| {});
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let written = |name: &str, delete: bool, f: &dyn Fn(&mut Polygon, &mut Layer)| {
        let mut p = p.clone();
        edit_void(&mut p, "Regions6", delete, f);
        let out = dir.path().join(name);
        let r = export(&p, &src, &out).unwrap();
        assert!(r.warnings.is_empty(), "{name}: {:?}", r.warnings);
        let to = out.join("Board.PcbDoc");
        assert!(records(&to).0 == records(&src).0, "the fill is left alone");
        (PcbDoc::read(&to).unwrap(), coppercraft_altium_import::import(&to).unwrap().project)
    };
    let (d, back) = written("moved", false, &|q, _| q.outline.iter_mut().for_each(|q| q.x += nm(1000)));
    assert_eq!((d.regions()[0].kind().unwrap_or(0), cutouts(&back.boards[0].items)), (0, 2));
    assert!(plane_copper(&back.boards[0], pt(nm(1200), nm(2000))) && !plane_copper(&back.boards[0], pt(nm(2200), nm(2000))));
    let (d, back) = written("deleted", true, &|_, _| {});
    assert_eq!((d.regions().len(), cutouts(&back.boards[0].items)), (0, 1));
    // On copper it still cuts, and is not copper itself.
    let (d, back) = written("copper", false, &|_, l| *l = Layer::Copper(0));
    assert_eq!((d.regions()[0].kind(), d.regions()[0].v7_layer()), (Some(1), Some(AL::Top)));
    assert!(back.boards[0].items.iter().any(|i| matches!(i.kind, Kind::Region { layer: Layer::Copper(0), kind: RegionKind::Cutout, .. })));
}

/// Free text and the copper a footprint draws on an internal plane are gaps there, in the pour,
/// the Gerbers and everything else, and the file keeps its records.
fn text_and_part_graphics_on_plane(doc: &mut PcbDoc) {
    let mut t = build::text("I", 0, None);
    t.set_layer(AL::Plane(1));
    t.set_x(2200 * 10_000);
    t.set_y(1200 * 10_000);
    t.set_height(200 * 10_000);
    t.set_stroke_width(20 * 10_000);
    doc.texts_mut().push(t);
    doc.components_mut().push(PropRecord::from_pairs(&[("SOURCEDESIGNATOR", "U1"), ("PATTERN", "P"), ("LAYER", "TOP"), ("X", "0mil"), ("Y", "0mil"), ("ROTATION", "0")]));
    let mut tr = build::track();
    tr.set_layer(AL::Plane(1));
    tr.set_x1(2100 * 10_000);
    tr.set_y1(2500 * 10_000);
    tr.set_x2(2400 * 10_000);
    tr.set_y2(2500 * 10_000);
    tr.set_width(60 * 10_000);
    tr.set_component(Some(0));
    doc.tracks_mut().push(tr);
    let mut a = build::arc();
    a.set_layer(AL::Plane(1));
    a.set_cx(2600 * 10_000);
    a.set_cy(2500 * 10_000);
    a.set_radius(80 * 10_000);
    a.set_start_angle(0.0);
    a.set_end_angle(90.0);
    a.set_width(40 * 10_000);
    a.set_component(Some(0));
    doc.arcs_mut().push(a);
    let mut f = build::fill();
    f.set_layer(AL::Plane(1));
    f.set_x1(2100 * 10_000);
    f.set_y1(2300 * 10_000);
    f.set_x2(2300 * 10_000);
    f.set_y2(2380 * 10_000);
    f.set_component(Some(0));
    doc.fills_mut().push(f);
    let mut ft = build::text("H", 0, None);
    ft.set_layer(AL::Plane(1));
    ft.set_x(2500 * 10_000);
    ft.set_y(1200 * 10_000);
    ft.set_height(150 * 10_000);
    ft.set_stroke_width(15 * 10_000);
    ft.set_component(Some(0));
    doc.texts_mut().push(ft);
}

#[test]
fn text_and_footprint_graphics_on_a_plane_are_voids_and_stay_as_they_were_in_altium() {
    let (dir, src) = synthetic("art", text_and_part_graphics_on_plane);
    let imp = coppercraft_altium_import::import(&src).unwrap();
    // The file gives no thicknesses, which is said and has nothing to do with the plane.
    assert!(imp.warnings.iter().all(|w| w.contains("does not give all of the layer stack")), "{:?}", imp.warnings);
    let b = &imp.project.boards[0];
    let all: Vec<&Item> = b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| c.footprint.items.iter())).collect();
    assert!(!all.iter().any(|i| match &i.kind {
        Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } => *layer == Layer::Plane(0),
        Kind::Text(t) => t.layer == Layer::Plane(0),
        _ => false,
    }), "no copper drawn on the plane");
    let count = |stream: &str| all.iter().filter(|i| i.origin.as_ref().is_some_and(|o| o.stream == stream) && matches!(i.kind, Kind::Region { layer: Layer::Plane(0), kind: RegionKind::Cutout, .. })).count();
    assert_eq!((count("Fills6"), count("Regions6"), count("Tracks6")), (2, 1, 1));
    assert!(count("Arcs6") >= 1 && count("Texts6") >= 2, "the arc and both texts are cutouts");
    assert!(plane_copper(b, pt(nm(2800), nm(2800))), "the plane itself");
    for at in [pt(nm(2250), nm(2500)), pt(nm(2200), nm(2340)), pt(nm(2600), nm(2580))] {
        assert!(!plane_copper(b, at), "a footprint graphic cuts the plane at {at:?}");
    }
    for it in all.iter().copied().filter(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Texts6")) {
        if let Kind::Region { polygon, .. } = &it.kind {
            assert!(!plane_copper(b, polygon.bbox().centre()), "text cuts the plane");
        }
    }
    let out = dir.path().join("same");
    let r = export(&imp.project, &src, &out).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(all_records(&out.join("Board.PcbDoc")) == all_records(&src));
}

/// Free text and the copper a footprint draws on an internal plane, plus a region of that part.
fn part_art_with_region(doc: &mut PcbDoc) {
    text_and_part_graphics_on_plane(doc);
    let outline: Vec<OutlineVertex> = [(2150, 2150), (2250, 2150), (2250, 2250), (2150, 2250)].iter().map(|&(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None }).collect();
    let mut r = build::region(39, &PropRecord::from_pairs(&[("V7_LAYER", "PLANE1")]), &outline, false);
    r.set_component(Some(0));
    doc.regions_mut().push(r);
}

/// Moving a part moves the Altium records of its graphics on a plane, which became cutouts here.
#[test]
fn moving_a_part_carries_its_graphics_on_a_plane_in_the_altium_file() {
    let (dir, src) = synthetic("moved-art", part_art_with_region);
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    let d = PcbDoc::read(&src).unwrap();
    let at = p.boards[0].components[0].placement.at;
    p.boards[0].components[0].placement.at = at + pt(nm(100), nm(200));
    let out = dir.path().join("moved");
    let r = export(&p, &src, &out).unwrap();
    assert!(r.warnings.iter().all(|w| !w.contains("is not written back")), "{:?}", r.warnings);
    let now = PcbDoc::read(&out.join("Board.PcbDoc")).unwrap();
    let (dx, dy) = ((nm(100) as f64 / 2.54) as i32, (nm(200) as f64 / 2.54) as i32);
    let near = |a: i32, b: i32, d: i32| (a - b - d).abs() <= 2;
    let (a, b) = (d.tracks().iter().find(|x| x.component() == Some(0)).unwrap(), now.tracks().iter().find(|x| x.component() == Some(0)).unwrap());
    assert!(near(b.x1(), a.x1(), dx) && near(b.y1(), a.y1(), dy) && near(b.x2(), a.x2(), dx) && near(b.y2(), a.y2(), dy), "the part's track on the plane moved");
    let (a, b) = (d.arcs().iter().find(|x| x.component() == Some(0)).unwrap(), now.arcs().iter().find(|x| x.component() == Some(0)).unwrap());
    assert!(near(b.cx(), a.cx(), dx) && near(b.cy(), a.cy(), dy), "the part's arc on the plane moved");
    let (a, b) = (d.fills().iter().find(|x| x.component() == Some(0)).unwrap(), now.fills().iter().find(|x| x.component() == Some(0)).unwrap());
    assert!(near(b.x1(), a.x1(), dx) && near(b.y1(), a.y1(), dy) && near(b.x2(), a.x2(), dx) && near(b.y2(), a.y2(), dy), "the part's fill on the plane moved");
    let (a, b) = (d.texts().iter().find(|x| x.component() == Some(0)).unwrap(), now.texts().iter().find(|x| x.component() == Some(0)).unwrap());
    assert!(near(b.x(), a.x(), dx) && near(b.y(), a.y(), dy), "the part's text on the plane moved");
    let (a, b) = (d.texts().iter().find(|x| x.component().is_none()).unwrap(), now.texts().iter().find(|x| x.component().is_none()).unwrap());
    assert_eq!((b.x(), b.y()), (a.x(), a.y()), "the free text did not move");
    let (a, b) = (d.regions().iter().find(|x| x.component() == Some(0)).unwrap(), now.regions().iter().find(|x| x.component() == Some(0)).unwrap());
    let (ra, rb) = (a.outline(false), b.outline(false));
    assert!(ra.len() == rb.len() && ra.iter().zip(&rb).all(|(p, q)| (q.x - p.x - f64::from(dx)).abs() <= 2.0 && (q.y - p.y - f64::from(dy)).abs() <= 2.0), "the part's region on the plane moved");

    let back = coppercraft_altium_import::import(&out.join("Board.PcbDoc")).unwrap().project;
    assert!(!plane_copper(&back.boards[0], pt(nm(2350), nm(2700))), "the moved track cuts the plane where it is now");
    assert!(plane_copper(&back.boards[0], pt(nm(2350), nm(2500))), "and not where it was");
}

/// An import from before plane graphics were gaps says to import again, when there are any.
#[test]
fn an_older_import_of_plane_art_says_to_import_again() {
    let (_dir, src) = synthetic("old-art", text_and_part_graphics_on_plane);
    let fresh = coppercraft_altium_import::import(&src).unwrap().project;
    let why = coppercraft_altium_import::board_read_otherwise(coppercraft_altium_import::TEARDROP_REV, &fresh).unwrap();
    assert!(why.contains("older CopperCraft") && why.contains("internal plane") && why.contains("import it again"), "{why}");
    assert!(coppercraft_altium_import::board_read_otherwise(coppercraft_altium_import::PLANE_VOID_REV, &fresh).is_none());
    let (_plain_dir, plain) = synthetic("old-plain", |_| {});
    let plain = coppercraft_altium_import::import(&plain).unwrap().project;
    assert!(coppercraft_altium_import::board_read_otherwise(coppercraft_altium_import::TEARDROP_REV, &plain).is_none());
}

#[test]
fn moving_or_deleting_a_void_from_a_text_or_a_part_is_named_and_leaves_the_record() {
    let (dir, src) = synthetic("edited-art", text_and_part_graphics_on_plane);
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    for stream in ["Texts6", "Tracks6"] {
        for delete in [false, true] {
            let mut p = p.clone();
            let b = &mut p.boards[0];
            let is = |i: &Item| {
                i.origin.as_ref().is_some_and(|o| o.stream == stream)
                    && matches!(i.kind, Kind::Region { layer: Layer::Plane(0), kind: RegionKind::Cutout, .. })
            };
            if let Some(k) = b.items.iter().position(|i| is(i)) {
                if delete {
                    b.items.remove(k);
                } else if let Kind::Region { polygon, .. } = &mut b.items[k].kind {
                    polygon.outline.iter_mut().for_each(|q| q.x += nm(100));
                }
            } else {
                for c in &mut b.components {
                    if let Some(k) = c.footprint.items.iter().position(is) {
                        if delete {
                            c.footprint.items.remove(k);
                        } else if let Kind::Region { polygon, .. } = &mut c.footprint.items[k].kind {
                            polygon.outline.iter_mut().for_each(|q| q.x += nm(100));
                        }
                        break;
                    }
                }
            }
            let out = dir.path().join(format!("{stream}-{delete}"));
            let r = export(&p, &src, &out).unwrap();
            assert!(r.warnings.iter().any(|w| w.contains(stream)), "{stream} delete={delete}: {:?}", r.warnings);
            assert!(all_records(&out.join("Board.PcbDoc")) == all_records(&src));
        }
    }
}

#[test]
fn text_on_a_plane_and_a_split_plane_are_warned_about() {
    let (_dir, src) = synthetic("warned", |doc| {
        let mut t = build::text("X", 0, None);
        t.set_layer(AL::Plane(1));
        t.set_x(2200 * 10_000);
        t.set_y(1200 * 10_000);
        t.set_height(200 * 10_000);
        t.set_stroke_width(20 * 10_000);
        doc.texts_mut().push(t);
        doc.polygons_mut().push(PropRecord::from_pairs(&[("LAYER", "PLANE1"), ("NET", "1"), ("KIND0", "0"), ("VX0", "0mil"), ("VY0", "0mil"), ("KIND1", "0"), ("VX1", "500mil"), ("VY1", "0mil"), ("KIND2", "0"), ("VX2", "500mil"), ("VY2", "500mil")]));
    });
    let imp = coppercraft_altium_import::import(&src).unwrap();
    let w = &imp.warnings;
    assert!(!w.iter().any(|w| w.contains("negative") || w.contains("Gerber")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("split") && w.contains("do not make fab files")), "{w:?}");
    let b = &imp.project.boards[0];
    let voids: Vec<_> = b.items.iter().filter(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Texts6") && matches!(i.kind, Kind::Region { kind: RegionKind::Cutout, .. })).collect();
    assert!(!voids.is_empty() && !b.items.iter().any(|i| matches!(i.kind, Kind::Text(_))), "text on the plane is a void");
    let (_dir, plain) = synthetic("plain", |_| {});
    let w = coppercraft_altium_import::import(&plain).unwrap().warnings;
    assert!(!w.iter().any(|w| w.contains("split") || w.contains("negative")), "{w:?}");
}

/// A region on another net may be a piece of a split plane: a void all the same, and said so.
#[test]
fn a_region_on_another_net_is_warned_about_as_a_split_plane() {
    let (_dir, src) = synthetic("other-net", |doc| {
        for (net, y) in [(1, 2300), (0, 2600)] {
            let outline: Vec<OutlineVertex> = [(500, y), (900, y), (900, y + 100), (500, y + 100)].iter().map(|&(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None }).collect();
            let mut r = build::region(39, &PropRecord::from_pairs(&[("V7_LAYER", "PLANE1")]), &outline, false);
            r.set_net(Some(net));
            doc.regions_mut().push(r);
        }
        // A third net's via under the VCC region: copper there would short the two.
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "SIG")]));
        let mut v = build::via();
        v.set_x(700 * 10_000);
        v.set_y(2350 * 10_000);
        v.set_diameter(500_000);
        v.set_hole(250_000);
        v.set_layers(1, 32);
        v.set_net(Some(2));
        doc.vias_mut().push(v);
    });
    let imp = coppercraft_altium_import::import(&src).unwrap();
    let w = &imp.warnings;
    assert!(w.iter().any(|w| w.contains("may be a split plane") && w.contains("Internal Plane 1") && w.contains("VCC") && w.contains("imported as void") && w.contains("unconnected") && w.contains("do not make fab files")), "{w:?}");
    let items = &imp.project.boards[0].items;
    // Both are voids like the others, so neither can short anything.
    assert_eq!(cutouts(items), 4);
    // Inside the region, clear of the via's own pad.
    assert!(!plane_copper(&imp.project.boards[0], pt(nm(580), nm(2350))), "the region would short SIG to VCC");
}

/// A polygon record on Internal Plane 1, as Altium stores a split area: a finished outline, in mil.
fn split(net: &str, corners: &[(i32, i32)]) -> PropRecord {
    let mut r: Vec<(String, String)> = [("LAYER", "PLANE1"), ("POLYGONTYPE", "Split Plane"), ("NET", net)].map(|(k, v)| (k.into(), v.into())).to_vec();
    for (k, (x, y)) in corners.iter().chain(&corners[..1]).enumerate() {
        r.extend([(format!("KIND{k}"), "0".into()), (format!("VX{k}"), format!("{x}mil")), (format!("VY{k}"), format!("{y}mil"))]);
    }
    PropRecord::from_pairs(&r.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>())
}

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> [(i32, i32); 4] {
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

fn via_at(doc: &mut PcbDoc, net: u16, x: i32, y: i32) {
    let mut v = build::via();
    v.set_x(x * 10_000);
    v.set_y(y * 10_000);
    v.set_diameter(500_000);
    v.set_hole(250_000);
    v.set_layers(1, 32);
    v.set_net(Some(net));
    doc.vias_mut().push(v);
}

/// A drawn split line, 20 mil wide.
fn line(doc: &mut PcbDoc, a: (i32, i32), b: (i32, i32)) {
    let mut t = build::track();
    t.set_layer(AL::Plane(1));
    t.set_x1(a.0 * 10_000);
    t.set_y1(a.1 * 10_000);
    t.set_x2(b.0 * 10_000);
    t.set_y2(b.1 * 10_000);
    t.set_width(200_000);
    doc.tracks_mut().push(t);
}

/// The nets of the pours that have copper on the plane at `(x, y)` mil.
fn nets_at(b: &coppercraft_model::pcb::Board, x: i32, y: i32) -> Vec<&str> {
    let at = pt(nm(x), nm(y));
    b.items.iter().filter_map(|i| match &i.kind {
        Kind::Pour(p) if p.layer == Layer::Plane(0) && p.fill.iter().any(|f| f.contains(at)) => Some(p.net.and_then(|n| b.net_name(n)).unwrap_or("none")),
        _ => None,
    }).collect()
}

fn plane_pours(b: &coppercraft_model::pcb::Board) -> usize {
    b.items.iter().filter(|i| matches!(&i.kind, Kind::Pour(p) if p.layer == Layer::Plane(0))).count()
}

/// Altium says "(No Net)" or "(Multiple Nets)" for a plane that is split, and stores each area.
#[test]
fn each_area_of_a_split_plane_is_filled_on_its_own_net() {
    for (name, folder) in [("(No Net)", "split-none"), ("(Multiple Nets)", "split-many")] {
        let (dir, src) = synthetic(folder, |doc| {
            doc.board_records_mut()[0].set("PLANE1NETNAME", name);
            doc.polygons_mut().push(split("0", &rect(20, 20, 1190, 2980)));
            doc.polygons_mut().push(split("1", &rect(1210, 20, 2980, 2980)));
            line(doc, (1200, 0), (1200, 3000));
            for (net, x, y) in [(0, 600, 500), (1, 600, 700), (1, 2000, 500), (0, 2000, 700)] {
                via_at(doc, net, x, y);
            }
        });
        let imp = coppercraft_altium_import::import(&src).unwrap();
        let b = &imp.project.boards[0];
        assert_eq!(plane_pours(b), 2, "the areas are the plane, so no pour covers all of it");
        assert_eq!((nets_at(b, 300, 300), nets_at(b, 2700, 300)), (vec!["GND"], vec!["VCC"]));
        assert!(nets_at(b, 1200, 300).is_empty(), "the split line");
        // 17 mil from the middle of a 25 mil hole: copper where the hole joins its area, none where it is cleared.
        for (net, x) in [("GND", 600), ("VCC", 2000)] {
            assert_eq!(nets_at(b, x + 17, 500), [net], "the via of the area's net joins it");
            assert!(nets_at(b, x + 17, 700).is_empty(), "the via of the other net does not");
        }
        assert!(plane_copper(b, pt(nm(300), nm(300))) && !plane_copper(b, pt(nm(1200), nm(300))), "the Gerber has it too");
        assert!(coppercraft_pour::stale(b).is_empty(), "the areas are up to date");
        assert!(!imp.warnings.iter().any(|w| w.contains("split") || w.contains("has no net")), "{:?}", imp.warnings);
        assert!(imp.info.iter().any(|i| i.contains("2 internal plane areas were filled")), "{:?}", imp.info);

        // Altium makes the copper of a plane itself, so an edit near one asks for no repour there.
        let mut moved = imp.project.clone();
        let via = moved.boards[0].items.iter().position(|i| matches!(&i.kind, Kind::Via(v) if v.at == pt(nm(600), nm(500)))).unwrap();
        if let Kind::Via(v) = &mut moved.boards[0].items[via].kind {
            v.at.x += nm(100);
        }
        for (project, out) in [(&imp.project, "same"), (&moved, "moved")] {
            let r = export(project, &src, &dir.path().join(out)).unwrap();
            assert!(r.warnings.is_empty(), "{out}: {:?}", r.warnings);
        }
    }
}

/// An area inside another: Altium stores the outer one without a hole, and draws the line between.
#[test]
fn an_island_in_a_split_plane_takes_its_place_from_the_area_around_it() {
    let (_dir, src) = synthetic("island", |doc| {
        doc.board_records_mut()[0].set("PLANE1NETNAME", "(Multiple Nets)");
        doc.polygons_mut().push(split("0", &rect(20, 20, 2980, 2980)));
        doc.polygons_mut().push(split("1", &rect(410, 410, 790, 790)));
        for (a, b) in [((400, 400), (800, 400)), ((800, 400), (800, 800)), ((800, 800), (400, 800)), ((400, 800), (400, 400))] {
            line(doc, a, b);
        }
        via_at(doc, 1, 600, 600);
    });
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let b = &p.boards[0];
    assert_eq!((plane_pours(b), nets_at(b, 450, 450), nets_at(b, 300, 300)), (2, vec!["VCC"], vec!["GND"]));
    assert_eq!(nets_at(b, 617, 600), ["VCC"], "its own via joins it");
    assert!(nets_at(b, 400, 600).is_empty(), "the split line");
}

/// A plane on one net has one area on that net, which is the plane. One whose areas are all on
/// other nets keeps its pour around them, and says that this was not seen in a real file.
#[test]
fn a_plane_with_a_net_is_poured_once() {
    let (_dir, src) = synthetic("whole", |doc| doc.polygons_mut().push(split("0", &rect(20, 20, 2980, 2980))));
    let imp = coppercraft_altium_import::import(&src).unwrap();
    let b = &imp.project.boards[0];
    assert_eq!((plane_pours(b), nets_at(b, 300, 300)), (1, vec!["GND"]));
    assert!(!imp.warnings.iter().any(|w| w.contains("split")), "{:?}", imp.warnings);
    let (_dir, src) = synthetic("around", |doc| doc.polygons_mut().push(split("1", &rect(410, 410, 790, 790))));
    let imp = coppercraft_altium_import::import(&src).unwrap();
    let b = &imp.project.boards[0];
    assert_eq!((plane_pours(b), nets_at(b, 600, 600), nets_at(b, 200, 200)), (2, vec!["VCC"], vec!["GND"]));
    assert!(imp.warnings.iter().any(|w| w.contains("split") && w.contains("do not make fab files")), "{:?}", imp.warnings);
}

/// A plane made a signal layer cannot go over the original, where the layer is still a plane; made
/// a plane again it can, and the file is as it was.
#[test]
fn a_plane_made_a_signal_layer_is_refused_over_the_original() {
    use coppercraft_model::copper::set_plane;
    let (dir, src) = synthetic("made-signal", |_| {});
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    set_plane(&mut p.boards[0], 1, false);
    let e = export(&p, &src, &dir.path().join("signal")).unwrap_err().to_string();
    assert!(e.contains("Internal Plane 1") && e.contains("Board.PcbDoc") && e.contains("export.altium with \"new_files\": true"), "{e}");
    assert!(!dir.path().join("signal/Board.PcbDoc").exists(), "nothing is written");
    // The way out the message gives.
    let new = coppercraft_altium_import::writeback::export_new(&p, &dir.path().join("new")).unwrap();
    let board = new.files.iter().find(|f| f.ends_with(".PcbDoc")).unwrap();
    let back = coppercraft_altium_import::import(&dir.path().join("new").join(board)).unwrap().project;
    assert!(back.boards[0].stack.copper_count() == p.boards[0].stack.copper_count() && !back.boards[0].stack.layers.iter().any(|l| l.kind == coppercraft_model::pcb::StackKind::Plane));
    set_plane(&mut p.boards[0], 1, true);
    export(&p, &src, &dir.path().join("plane")).unwrap();
    assert!(records(&dir.path().join("plane/Board.PcbDoc")) == records(&src));
}
