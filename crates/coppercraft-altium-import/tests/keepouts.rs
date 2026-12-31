//! Keepouts drawn on a copper layer in Altium (a flag of the record) are keepouts here, never
//! copper, and stay keepouts in the file. Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{OutlineVertex, PcbDoc, Primitive, PropRecord, Record, Track, build};
use coppercraft_altium_import::writeback::{Report, export, export_new};
use coppercraft_altium_import::{Imported, import};
use coppercraft_model::geom::{Point, Polygon};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, RegionKind};
use std::path::PathBuf;

const FLAG: u16 = 0x200;
const MIL: i32 = 10_000;

/// Two copper layers and U1 on the bottom. Free on the top, and in U1 on the bottom: a track, an
/// arc, a circle, a fill and a region, each once as copper and once `flagged` 5 mm above it.
fn doc(flagged: u16) -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    doc.components_mut().push(PropRecord::from_pairs(&[("X", "1000mil"), ("Y", "1000mil"), ("ROTATION", "90"), ("LAYER", "BOTTOM"), ("SOURCEDESIGNATOR", "U1")]));
    for (part, layer, x) in [(None, 1, 0), (Some(0), 32, 1000 * MIL)] {
        for (y, flags) in [(0, 0), (200 * MIL, flagged)] {
            let mut t = build::track();
            t.set_x1(x); t.set_y1(y); t.set_x2(x + 40 * MIL); t.set_y2(y); t.set_width(10 * MIL);
            let mut a = build::arc();
            a.set_cx(x + 100 * MIL); a.set_cy(y); a.set_radius(20 * MIL); a.set_start_angle(0.0); a.set_end_angle(90.0); a.set_width(4 * MIL);
            let mut c = build::arc();
            c.set_cx(x + 200 * MIL); c.set_cy(y); c.set_radius(20 * MIL); c.set_start_angle(0.0); c.set_end_angle(360.0); c.set_width(4 * MIL);
            let mut f = build::fill();
            f.set_x1(x + 300 * MIL); f.set_y1(y); f.set_x2(x + 360 * MIL); f.set_y2(y + 20 * MIL); f.set_rotation(30.0);
            let v7 = if layer == 1 { "TOP" } else { "BOTTOM" };
            let ring = [(400, 0), (440, 0), (440, 30)].map(|(dx, dy)| OutlineVertex { x: x + dx * MIL, y: y + dy * MIL, arc: None });
            let mut r = build::region(layer, &PropRecord::from_pairs(&[("V7_LAYER", v7), ("KIND", "0")]), &ring, false);
            macro_rules! add {
                ($($p:ident $to:ident),*) => { $($p.set_layer_id(layer); $p.set_component(part); $p.set_flags($p.flags() | flags); doc.$to().push($p);)* };
            }
            add!(t tracks_mut, a arcs_mut, c arcs_mut, f fills_mut, r regions_mut);
        }
    }
    doc
}

fn saved(name: &str, doc: &PcbDoc) -> (tempfile::TempDir, PathBuf, Imported) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("in")).unwrap();
    let src = dir.path().join("in/Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    let got = import(&src).unwrap();
    (dir, src, got)
}

fn back(p: &coppercraft_model::Project, src: &std::path::Path) -> (Report, PcbDoc) {
    let out = src.parent().unwrap().parent().unwrap().join("out");
    let r = export(p, src, &out).unwrap();
    (r, PcbDoc::read(&out.join("Board.PcbDoc")).unwrap())
}

/// How many keepouts and how many other objects, free and in parts.
fn count(b: &Board) -> (usize, usize) {
    let all: Vec<&Item> = b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| &c.footprint.items)).collect();
    let kept = all.iter().filter(|i| matches!(i.kind, Kind::Region { kind: RegionKind::KeepOut, .. })).count();
    (kept, all.len() - kept)
}

fn keepouts(items: &[&Item]) -> Vec<(Layer, Polygon)> {
    items.iter().filter_map(|i| if let Kind::Region { layer, polygon, kind: RegionKind::KeepOut } = &i.kind { Some((*layer, polygon.clone())) } else { None }).collect()
}

/// The flagged records of every kind, on the layer each is on.
fn flagged(d: &PcbDoc) -> Vec<(&'static str, usize, u8)> {
    let mut out = vec![];
    macro_rules! of {
        ($($name:literal $s:ident),*) => { $(out.extend(d.$s().iter().enumerate().filter(|(_, p)| p.flags() & FLAG != 0).map(|(i, p)| ($name, i, p.layer_id())));)* };
    }
    of!("track" tracks, "arc" arcs, "fill" fills, "region" regions);
    out
}

fn copper(b: &Board) -> Vec<(String, String)> {
    coppercraft_gerber::render(b, &Default::default()).into_iter().filter(|f| f.0.contains("_Cu")).map(|f| (f.0, f.1)).collect()
}

#[test]
fn keepouts_on_a_copper_layer_are_not_copper() {
    let (_dir, _, got) = saved("import", &doc(FLAG));
    let b = &got.project.boards[0];
    assert_eq!(count(b), (10, 10));
    // Each covers what was drawn: the track with its round ends, the arc, the ring, the fill.
    let free: Vec<&Item> = b.items.iter().map(|i| &**i).collect();
    let k = keepouts(&free);
    assert!(k.iter().all(|(l, _)| *l == Layer::Copper(0)));
    let mm2 = |p: &Polygon| p.area().abs() / 1e12;
    let mil2 = |a: f64| a * 0.0254 * 0.0254;
    let pi = std::f64::consts::PI;
    let want = [40.0 * 10.0 + pi * 25.0, 20.0 * pi / 2.0 * 4.0 + pi * 4.0, 2.0 * pi * 20.0 * 4.0, 60.0 * 20.0, 600.0].map(mil2);
    for ((_, p), want) in k.iter().zip(want) {
        assert!((mm2(p) - want).abs() < want * 0.03, "{} for {want}", mm2(p));
    }
    let at = |x: f64, y: f64| Point { x: (x * 25_400.0) as i64, y: (y * 25_400.0) as i64 };
    assert!(k[1].1.contains(at(114.0, 214.0)) && !k[1].1.contains(at(86.0, 186.0)), "the arc from 0 to 90 degrees");
    assert!(k[2].1.contains(at(180.0, 200.0)) && !k[2].1.contains(at(200.0, 200.0)), "a ring, open in the middle");
    // U1 is on the bottom, so its own top: and on the board they are over the bottom's.
    let part = &b.components[0];
    let own: Vec<&Item> = part.footprint.items.iter().collect();
    let own = keepouts(&own);
    assert_eq!(own.len(), 5);
    assert!(own.iter().all(|(l, _)| *l == Layer::Copper(0)));
    for ((_, p), (_, q)) in own.iter().zip(&k) {
        let moved: Vec<Point> = p.outline.iter().map(|&p| part.placement.apply(p)).collect();
        let (m, f) = (Polygon::new(moved).bbox().centre(), q.bbox().centre());
        assert!((m.x - f.x - 25_400_000).abs() < 50 && (m.y - f.y).abs() < 50, "{m:?} {f:?}");
    }

    // The copper files are those of the board without them, to the letter.
    let mut without = doc(FLAG);
    without.tracks_mut().retain(|p| p.flags() & FLAG == 0);
    without.arcs_mut().retain(|p| p.flags() & FLAG == 0);
    without.fills_mut().retain(|p| p.flags() & FLAG == 0);
    without.regions_mut().retain(|p| p.flags() & FLAG == 0);
    let (_dir, _, bare) = saved("bare", &without);
    assert_eq!(copper(b), copper(&bare.project.boards[0]));
    assert_ne!(copper(b), copper(&saved("copper", &doc(0)).2.project.boards[0]));
    assert!(!got.warnings.iter().any(|w| w.contains("keepout")), "{:?}", got.warnings);
}

/// Altium can keep out only vias, only pads and so on. That is said, for every kind of object.
#[test]
fn a_keepout_for_some_kinds_of_object_is_named() {
    let mut d = doc(FLAG);
    // A type, a length and the record, as long as Altium writes them now.
    let mut raw = d.tracks()[1].raw().to_vec();
    raw.resize(5 + 49, 0);
    raw[1..5].copy_from_slice(&49u32.to_le_bytes());
    raw[5 + 45] = 24;
    d.tracks_mut()[1] = Track::from_raw(raw);
    let mut r = d.regions()[1].clone();
    let mut p = r.props();
    p.set("KEEPOUTRESTRICTIONS", "7");
    r.set_props(&p);
    d.regions_mut()[1] = r;
    let (_dir, _, got) = saved("some", &d);
    assert_eq!(count(&got.project.boards[0]), (10, 10));
    let said: Vec<&String> = got.warnings.iter().filter(|w| w.contains("keep out only some kinds")).collect();
    assert!(said.len() == 1 && said[0].contains("2 keepout(s)"), "{said:?}");
}

#[test]
fn keepouts_are_written_back_as_keepouts() {
    let d = doc(FLAG);
    let (_dir, src, got) = saved("back", &d);
    let p = got.project;
    let was = flagged(&d);
    assert_eq!(was.len(), 10);
    let (r, now) = back(&p, &src);
    assert!(r.changed.is_empty() && r.deleted.is_empty() && r.added.is_empty() && r.warnings.is_empty(), "{:?} {:?}", r.changed, r.warnings);
    assert_eq!(flagged(&now), was);

    // They ride along with a part, turned or on the other side, and read back where they were.
    for (name, mirror) in [("turned", true), ("flipped", false)] {
        let mut q = p.clone();
        let c = &mut q.boards[0].components[0];
        (c.placement.at, c.placement.rotation, c.placement.mirror) = (Point { x: 50_800_000, y: 38_100_000 }, 45.0, mirror);
        let own = |b: &Board| keepouts(&b.components[0].footprint.items.iter().collect::<Vec<_>>());
        let (r, now) = back(&q, &src);
        assert!(r.warnings.is_empty(), "{name}: {:?}", r.warnings);
        assert_eq!(flagged(&now).iter().filter(|f| f.2 == if mirror { 32 } else { 1 }).count(), if mirror { 5 } else { 10 });
        let (_dir2, _, again) = saved(name, &now);
        let (a, b) = (own(&q.boards[0]), own(&again.project.boards[0]));
        assert_eq!(a.len(), b.len());
        for ((l, p), (m, q)) in a.iter().zip(&b) {
            let (x, y) = (p.bbox(), q.bbox());
            let far = |a: Point, b: Point| (a.x - b.x).abs().max((a.y - b.y).abs());
            // An arc is points here, up to 1 um inside it, and they start elsewhere once it has turned.
            assert!(l == m && far(x.min, y.min) < 1_100 && far(x.max, y.max) < 1_100 && (p.area().abs() - q.area().abs()).abs() < p.area().abs() / 100.0, "{name}: {x:?} {y:?}");
        }
    }
}

/// The free keepout track of `d`, 30 mil wide.
fn got_wide(d: &PcbDoc) -> Polygon {
    let mut d = d.clone();
    d.tracks_mut()[1].set_width(30 * MIL);
    let (_dir, _, got) = saved("wide", &d);
    got.project.boards[0].items.iter().find_map(|i| match &i.kind {
        Kind::Region { polygon, .. } if i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6" && o.index == 1) => Some(polygon.clone()),
        _ => None,
    }).unwrap()
}

#[test]
fn an_edited_keepout_is_written() {
    let d = doc(FLAG);
    let (_dir, src, got) = saved("edit", &d);
    let p = got.project;
    let edit = |f: &dyn Fn(&mut Polygon, &mut Layer, &mut RegionKind)| {
        let mut q = p.clone();
        for i in q.boards[0].items.iter_mut().filter(|i| i.origin.as_ref().is_some_and(|o| o.stream != "Regions6")) {
            if let Kind::Region { polygon, layer, kind } = &mut i.kind {
                f(polygon, layer, kind);
            }
        }
        back(&q, &src)
    };
    // Moved whole: the track, both arcs and the fill move.
    let (r, now) = edit(&|p, _, _| p.outline.iter_mut().for_each(|q| q.x += 2_540_000));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(flagged(&now), flagged(&d));
    assert_eq!([now.tracks()[1].x1() - d.tracks()[1].x1(), now.arcs()[2].cx() - d.arcs()[2].cx(), now.arcs()[3].cx() - d.arcs()[3].cx(), now.fills()[1].x2() - d.fills()[1].x2()], [100 * MIL; 4]);
    assert_eq!((now.arcs()[3].start_angle(), now.arcs()[3].end_angle()), (0.0, 360.0));
    // On another layer each is still what it was drawn as, and nothing else of it changes.
    let (r, now) = edit(&|_, l, _| *l = Layer::Copper(1));
    assert!(r.warnings.is_empty() && r.deleted.is_empty() && r.added.is_empty(), "{:?}", r.warnings);
    let want: Vec<_> = flagged(&d).into_iter().enumerate().map(|(k, (s, i, l))| (s, i, if s != "region" && [0, 2, 3, 6].contains(&k) { 32 } else { l })).collect();
    assert_eq!(flagged(&now), want);
    assert_eq!((now.tracks()[1].x1(), now.arcs()[2].radius(), now.fills()[1].rotation()), (d.tracks()[1].x1(), d.arcs()[2].radius(), d.fills()[1].rotation()));
    // A wider track is a track still.
    let mut q = p.clone();
    let wide = q.boards[0].items.iter_mut().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6" && o.index == 1)).unwrap();
    let Kind::Region { polygon, .. } = &mut wide.kind else { unreachable!() };
    *polygon = got_wide(&d);
    let (r, now) = back(&q, &src);
    assert!(r.warnings.is_empty() && r.deleted.is_empty() && r.added.is_empty(), "{:?}", r.warnings);
    assert_eq!(flagged(&now), flagged(&d));
    assert!((now.tracks()[1].width() - 30 * MIL).abs() < 10 && (now.tracks()[1].x1() - d.tracks()[1].x1()).abs() < 10);
    // One with a shape those cannot have is a region from then on, and copper is copper.
    for (kind, keepouts) in [(RegionKind::KeepOut, 10), (RegionKind::Copper, 6)] {
        let (r, now) = edit(&|p, _, k| {
            p.outline[0].x += 1_000_000;
            *k = kind;
        });
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!((r.deleted.values().sum::<usize>(), r.added.get("Regions6")), (4, Some(&4)));
        assert_eq!((flagged(&now).len(), now.regions().len() - d.regions().len()), (keepouts, 4));
    }
    // Deleted here is deleted there.
    let mut q = p.clone();
    q.boards[0].items.retain(|i| !matches!(i.kind, Kind::Region { kind: RegionKind::KeepOut, .. }) || i.origin.as_ref().is_some_and(|o| o.stream == "Regions6"));
    let (r, now) = back(&q, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(flagged(&now).len(), 6);
}

/// Written as a new Altium design each is a keepout again, drawn as what it was: also in a part
/// that is turned and on the bottom.
#[test]
fn keepouts_go_into_a_new_altium_file() {
    let was = doc(FLAG);
    let (_dir, src, got) = saved("new", &was);
    let again = |name: &str, p: &coppercraft_model::Project| {
        let out = src.parent().unwrap().join(name);
        let r = export_new(p, &out).unwrap();
        assert!(!r.warnings.iter().any(|w| w.contains("regions")), "{:?}", r.warnings);
        let file = out.join(r.files.iter().find(|f| f.ends_with(".PcbDoc")).unwrap());
        (PcbDoc::read(&file).unwrap(), import(&file).unwrap().project)
    };
    let kinds = |d: &PcbDoc| flagged(d).iter().map(|f| (f.0, f.2)).collect::<Vec<_>>();
    let (now, p) = again("new", &got.project);
    assert_eq!(kinds(&now), kinds(&was));
    assert_eq!([now.tracks().len(), now.arcs().len(), now.fills().len(), now.regions().len()], [4, 8, 4, 4]);
    // The same shapes: every corner of each is on one of the other's.
    let shapes = |p: &coppercraft_model::Project| {
        let b = &p.boards[0];
        [keepouts(&b.items.iter().map(|i| &**i).collect::<Vec<_>>()), keepouts(&b.components[0].footprint.items.iter().collect::<Vec<_>>())]
    };
    for (a, b) in shapes(&got.project).iter().zip(&shapes(&p)) {
        assert_eq!(a.len(), 5);
        for (a, b) in a.iter().zip(b) {
            assert!(a.0 == b.0 && a.1.outline.len() == b.1.outline.len() && a.1.outline.iter().all(|p| b.1.outline.iter().any(|q| p.distance(*q) < 30.0)), "{a:?}\n{b:?}");
        }
    }

    // One edited into another shape stays a keepout, as the region it now is.
    let mut p = got.project.clone();
    for it in &mut p.boards[0].items {
        if let Kind::Region { polygon, kind: RegionKind::KeepOut, .. } = &mut it.kind {
            polygon.outline[1].x += 500_000;
        }
    }
    let (now, _) = again("edited", &p);
    assert_eq!(kinds(&now).iter().filter(|k| **k == ("region", 1)).count(), 5);
}

/// A project from before keepouts were read has them as copper: the file keeps them as keepouts,
/// and the board is named.
#[test]
fn an_older_project_leaves_the_keepouts_and_is_named() {
    let d = doc(FLAG);
    let (_dir, src, got) = saved("old", &d);
    let mut p = got.project;
    // What it read then: everything as copper.
    let (_dir, _, old_got) = saved("old-copper", &doc(0));
    let mut old = old_got.project;
    std::mem::swap(&mut p.boards[0], &mut old.boards[0]);
    p.boards[0].imported = 7;
    let (r, now) = back(&p, &src);
    assert!(r.changed.is_empty() && r.deleted.is_empty(), "{:?} {:?}", r.changed, r.deleted);
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("10 keepout(s)") && r.warnings[0].contains("import it again"), "{:?}", r.warnings);
    assert_eq!(flagged(&now), flagged(&d));
}
