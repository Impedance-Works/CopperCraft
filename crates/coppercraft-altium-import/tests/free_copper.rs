//! Copper, cutouts and drawings that belong to no part are in a file written without an Altium
//! original, and so is the copper of a pour (#943). Hand-made boards, and the corpus when there is one.

use coppercraft_altium::pcb::{PcbDoc, Primitive};
use coppercraft_altium_import::writeback::{Report, export_new, render_new};
use coppercraft_model::geom::{Arc, Point, Polygon, pt};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, LayerStack, Layer, Net, NetId, Pad, PadShape, Pour, RegionKind, StackKind, StackLayer};
use coppercraft_model::{Id, Project};

const MM: i64 = 1_000_000;

fn square(x: i64, y: i64, w: i64) -> Vec<Point> {
    [(0, 0), (w, 0), (w, w), (0, w)].map(|(a, b)| pt((x + a) * MM, (y + b) * MM)).to_vec()
}

fn board(kinds: Vec<(Option<u32>, Kind)>) -> Board {
    let copper = |k: u8| StackLayer { altium: None, layer: Some(Layer::Copper(k)), name: format!("L{k}"), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None };
    let c = square(0, 0, 50);
    Board {
        name: "B".into(),
        file: "B.PcbDoc".into(),
        outline: (0..4).map(|k| Edge::Line { a: c[k], b: c[(k + 1) % 4] }).collect(),
        stack: LayerStack { layers: vec![copper(0), copper(1)] },
        nets: vec![Net { name: "GND".into() }, Net { name: "SIG".into() }],
        items: kinds.into_iter().zip(1..).map(|((net, kind), id)| Item { id: Id(id), origin: None, net: net.map(NetId), kind }.into()).collect(),
        ..Default::default()
    }
}

fn project(b: Board) -> Project {
    let mut p = Project::new("P");
    p.boards.push(b.into());
    p
}

fn written(p: &Project) -> (PcbDoc, Report) {
    let (files, r) = render_new(p).unwrap();
    (PcbDoc::from_bytes(&files.iter().find(|f| f.0 == "B.PcbDoc").unwrap().1).unwrap(), r)
}

/// The board as it comes back from the files written for it.
fn back(p: &Project, name: &str) -> Board {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    export_new(p, dir.path()).unwrap();
    let b = coppercraft_altium_import::import(&dir.path().join("B.PcbDoc")).unwrap().project.boards[0].clone();
    (*b).clone()
}

/// Altium's unit is 2.54 nm.
fn same(a: &Polygon, b: &Polygon) -> bool {
    let near = |a: &[Point], b: &[Point]| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p.x - q.x).abs() < 3 && (p.y - q.y).abs() < 3);
    near(&a.outline, &b.outline) && a.holes.len() == b.holes.len() && a.holes.iter().zip(&b.holes).all(|(a, b)| near(a, b))
}

/// The copper of a shape in square millimetres.
fn area(p: &Polygon) -> f64 {
    let ring = |r: &[Point]| (0..r.len()).map(|k| (r[k], r[(k + 1) % r.len()])).map(|(a, b)| (a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64) / 2e12).sum::<f64>().abs();
    ring(&p.outline) - p.holes.iter().map(|h| ring(h)).sum::<f64>()
}

#[test]
fn free_regions_are_written_with_their_net_kind_and_holes() {
    let shapes = [
        (Some(1), Layer::Copper(0), RegionKind::Copper, vec![]),
        (Some(0), Layer::Copper(1), RegionKind::Copper, vec![square(12, 2, 2), square(12, 6, 2)]),
        (None, Layer::Copper(0), RegionKind::Cutout, vec![]),
        (None, Layer::TopOverlay, RegionKind::Copper, vec![square(32, 2, 2)]),
        (None, Layer::BottomSolder, RegionKind::Copper, vec![]),
        (None, Layer::Mechanical(13), RegionKind::Copper, vec![]),
        (None, Layer::Copper(1), RegionKind::KeepOut, vec![]),
    ];
    let items = shapes.into_iter().zip(0..).map(|((net, layer, kind, holes), k)| (net, Kind::Region { layer, polygon: Polygon { outline: square(k * 10 % 40, k / 4 * 12, 9), holes }, kind })).collect();
    let p = project(board(items));
    let (doc, r) = written(&p);
    assert!(!r.warnings.iter().any(|w| w.contains("regions")), "{:?}", r.warnings);
    // Both ways Altium keeps a region, and the holes counted in the record.
    for (regions, shape) in [(doc.regions(), false), (doc.shape_regions(), true)] {
        let of = |r: &coppercraft_altium::pcb::Region| (r.layer_id(), r.net(), r.kind(), r.holes(shape).unwrap().len(), u16::from_le_bytes(r.main()[14..16].try_into().unwrap()));
        assert_eq!(regions.iter().map(of).collect::<Vec<_>>(), [(1, Some(1), Some(0), 0, 0), (32, Some(0), Some(0), 2, 2), (1, None, Some(1), 0, 0), (33, None, Some(0), 1, 1), (38, None, Some(0), 0, 0), (69, None, Some(0), 0, 0), (32, None, Some(0), 0, 0)]);
        assert!(regions.iter().all(|r| r.component().is_none() && r.polygon().is_none()));
        assert_eq!(regions.iter().map(|r| r.is_keepout()).collect::<Vec<_>>(), [false, false, false, false, false, false, true]);
    }
    let again = back(&p, "regions");
    assert_eq!(again.items.len(), p.boards[0].items.len());
    for (a, b) in p.boards[0].items.iter().zip(&again.items) {
        let (Kind::Region { layer, polygon, kind }, Kind::Region { layer: l, polygon: q, kind: k }) = (&a.kind, &b.kind) else { panic!("{:?}", b.kind) };
        assert!((a.net, layer, kind) == (b.net, l, k) && same(polygon, q), "{:?}\n{:?}", a, b);
    }
}

#[test]
fn drawings_on_the_keepout_layer_are_flagged_as_keepouts() {
    let layer = |l| vec![
        (None, Kind::Track { layer: l, a: pt(MM, MM), b: pt(5 * MM, MM), width: 200_000 }),
        (None, Kind::Arc { layer: l, arc: Arc { centre: pt(9 * MM, 9 * MM), radius: MM, start: 0.0, sweep: 90.0 }, width: 200_000 }),
        (None, Kind::Fill { layer: l, a: pt(12 * MM, MM), b: pt(14 * MM, 2 * MM), angle: 0.0 }),
    ];
    // Last on the overlay: a new track copies one already in the file, but not that it is a keepout.
    let (doc, _) = written(&project(board([layer(Layer::KeepOut), layer(Layer::TopOverlay)].concat())));
    assert_eq!(doc.tracks().iter().map(|p| p.is_keepout()).collect::<Vec<_>>(), [true, false]);
    assert_eq!(doc.arcs().iter().map(|p| p.is_keepout()).collect::<Vec<_>>(), [true, false]);
    assert_eq!(doc.fills().iter().map(|p| p.is_keepout()).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn a_pour_has_its_copper() {
    let pad = Pad { name: "1".into(), at: pt(10 * MM, 10 * MM), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(2 * MM, 2 * MM), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(1)) };
    let pour = |name: &str, x, order| Kind::Pour(Pour { name: name.into(), layer: Layer::Copper(0), outline: square(x, 5, 12), net: Some(NetId(0)), order, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 });
    let mut b = board(vec![(Some(1), Kind::Pad(pad)), (Some(0), pour("Left", 5, 0)), (Some(0), pour("Right", 25, 1))]);
    let (_, r) = written(&project(b.clone()));
    assert_eq!(r.warnings.iter().filter(|w| w.contains("no fill yet")).count(), 2, "{:?}", r.warnings);

    coppercraft_pour::repour_all(&mut b).unwrap();
    let p = project(b.clone());
    let (doc, r) = written(&p);
    assert!(!r.warnings.iter().any(|w| w.contains("Repour All")), "{:?}", r.warnings);
    let of = |r: &coppercraft_altium::pcb::Region| (r.polygon(), r.props().get("SUBPOLYINDEX"), r.net(), r.kind());
    let copper = [(Some(0), Some("0".to_string()), None, Some(0)), (Some(1), Some("0".to_string()), None, Some(0))];
    assert_eq!(doc.regions().iter().map(of).collect::<Vec<_>>(), copper);
    assert_eq!(doc.shape_regions().iter().map(of).collect::<Vec<_>>(), copper);
    let fills = |b: &Board| b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.fill.to_vec()) } else { None }).flatten().collect::<Vec<_>>();
    let (was, now) = (fills(&b), fills(&back(&p, "pour")));
    assert!(was.len() == 2 && was[0].holes.len() == 1 && was.len() == now.len(), "{was:?}\n{now:?}");
    // By area: points a few nanometres apart can fall on one point of Altium's grid.
    assert!(was.iter().zip(&now).all(|(a, b)| a.holes.len() == b.holes.len() && (area(a) - area(b)).abs() < 0.001), "{was:?}\n{now:?}");

    // Copper that no longer suits the board is written as it is, and named.
    let mut moved = (*b.items[0]).clone();
    if let Kind::Pad(p) = &mut moved.kind {
        p.at = pt(12 * MM, 12 * MM);
    }
    b.items[0] = moved.into();
    let (_, r) = written(&project(b));
    let named: Vec<_> = r.warnings.iter().filter(|w| w.contains("Repour All")).collect();
    assert!(named.len() == 1 && named[0].contains("Left"), "{:?}", r.warnings);
}

/// `file` in the project's folder or one below it.
fn original(dir: &std::path::Path, file: &str) -> std::path::PathBuf {
    let below = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let found = std::iter::once(dir.to_path_buf()).chain(below).map(|d| d.join(file)).find(|p| p.is_file());
    found.expect("the board file is not in the project's folder")
}

/// On real boards: how many shapes of each kind there are, before and after.
#[test]
fn corpus_shapes_are_all_written() {
    use coppercraft_altium::pcb::Region;
    use std::collections::BTreeMap;
    type Counts = BTreeMap<String, [usize; 2]>;
    fn keepout<P: Primitive>(p: &P) -> bool {
        p.is_keepout() || p.layer_id() == 56
    }
    fn region_kind(r: &Region) -> i64 {
        if r.kind() == Some(1) && r.props().get_bool("ISBOARDCUTOUT") != Some(true) { 1 } else { 0 }
    }
    fn region_keepout(r: &Region) -> bool {
        keepout(r) || r.props().get_bool("ISKEEPOUT") == Some(true)
    }
    fn count<T: Primitive>(out: &mut Counts, at: usize, what: &str, of: &[T], kind: impl Fn(&T) -> i64, keepout: impl Fn(&T) -> bool) {
        for p in of {
            // A filled polygon off the copper comes back as a plain shape, no longer a pour's copper.
            let copper = matches!(p.layer_id(), 1..=32 | 39..=54 | 74);
            let owner = if p.polygon().is_some() && copper { "pour" } else if p.component().is_some() { "part" } else { "free" };
            // What cuts a plane is told apart from copper.
            let plane = if (39..55).contains(&p.layer_id()) { " on a plane" } else { "" };
            out.entry(format!("{what} {owner} kind {}{}{plane}", kind(p), if keepout(p) { " keepout" } else { "" })).or_default()[at] += 1;
        }
    }
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_shapes_are_all_written", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let p = coppercraft_altium_import::import(&prj).unwrap().project;
        let (files, _) = render_new(&p).unwrap();
        for b in &p.boards {
            let was = PcbDoc::read(&original(prj.parent().unwrap(), &b.file)).unwrap();
            let now = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(&b.file)).unwrap().1).unwrap();
            let mut out = Counts::new();
            for (at, d) in [(0, &was), (1, &now)] {
                count(&mut out, at, "region", d.regions(), region_kind, region_keepout);
                count(&mut out, at, "shape region", d.shape_regions(), region_kind, region_keepout);
                count(&mut out, at, "track", d.tracks(), |_| 0, keepout);
                count(&mut out, at, "arc", d.arcs(), |_| 0, keepout);
                count(&mut out, at, "fill", d.fills(), |_| 0, keepout);
            }
            let mut wrong = vec![];
            for (k, [a, b]) in &out {
                let differs = a != b;
                println!("  {}{k}: {a} and {b}", if differs { "DIFF " } else { "" });
                if differs && !k.ends_with(" on a plane") && !k.starts_with("shape region ") {
                    wrong.push(format!("{k}: {a} and {b}"));
                }
            }
            assert!(wrong.is_empty(), "shapes changed outside planes: {}", wrong.join(", "));
            assert_eq!(now.regions().len(), now.shape_regions().len(), "Regions6 and ShapeBasedRegions6 differ");
        }
    }
}

#[test]
fn tracks_arcs_vias_and_fills_keep_their_lock_in_new_files_and_writeback() {
    use coppercraft_model::pcb::Via;
    let kinds = vec![
        (None, Kind::Track { layer: Layer::Copper(0), a: pt(2 * MM, 2 * MM), b: pt(8 * MM, 2 * MM), width: 200_000 }),
        (None, Kind::Arc { layer: Layer::Copper(0), arc: Arc { centre: pt(10 * MM, 10 * MM), radius: MM, start: 0.0, sweep: 90.0 }, width: 200_000 }),
        (None, Kind::Via(Via { at: pt(15 * MM, 10 * MM), diameter: 600_000, hole: 300_000, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() })),
        (None, Kind::Fill { layer: Layer::Copper(0), a: pt(20 * MM, 2 * MM), b: pt(24 * MM, 4 * MM), angle: 0.0 }),
    ];
    let mut b = board(kinds);
    let ids: Vec<Id> = b.items.iter().map(|i| i.id).collect();
    for id in &ids {
        b.set_locked(*id, true);
    }
    let p = project(b);
    let dir = std::env::temp_dir().join(format!("coppercraft-altium-lock-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    export_new(&p, &dir).unwrap();
    let prj = dir.join("P.PrjPcb");
    let mut back = coppercraft_altium_import::import(&prj).unwrap().project;
    let bb: &mut Board = &mut back.boards[0];
    assert_eq!(bb.locked.len(), 4, "{:?}", bb.locked);
    let count = |b: &Board, k: fn(&Kind) -> bool| b.items.iter().filter(|i| k(&i.kind) && b.is_locked(i.id)).count();
    assert_eq!(
        (count(bb, |k| matches!(k, Kind::Track { .. })), count(bb, |k| matches!(k, Kind::Arc { .. })), count(bb, |k| matches!(k, Kind::Via(_))), count(bb, |k| matches!(k, Kind::Fill { .. }))),
        (1, 1, 1, 1)
    );
    let track = bb.items.iter().find(|i| matches!(i.kind, Kind::Track { .. })).unwrap().id;
    bb.set_locked(track, false);
    let out = dir.join("out");
    coppercraft_altium_import::writeback::export(&back, &prj, &out).unwrap();
    let again = coppercraft_altium_import::import(&out.join("P.PrjPcb")).unwrap().project;
    let ab: &Board = &again.boards[0];
    let locked = |k: fn(&Kind) -> bool| ab.items.iter().any(|i| k(&i.kind) && ab.is_locked(i.id));
    assert!(!ab.items.iter().any(|i| matches!(i.kind, Kind::Track { .. }) && ab.is_locked(i.id)), "the unlocked track stayed locked");
    assert!(locked(|k| matches!(k, Kind::Arc { .. })) && locked(|k| matches!(k, Kind::Via(_))) && locked(|k| matches!(k, Kind::Fill { .. })));
    std::fs::remove_dir_all(&dir).ok();
}

/// A board imported before locks were read still takes a lock made here to the file.
#[test]
fn a_lock_made_on_an_older_import_is_written_back() {
    let b = board(vec![(None, Kind::Track { layer: Layer::Copper(0), a: pt(2 * MM, 2 * MM), b: pt(8 * MM, 2 * MM), width: 200_000 })]);
    let dir = std::env::temp_dir().join(format!("coppercraft-altium-lock-older-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    export_new(&project(b), &dir).unwrap();
    let prj = dir.join("P.PrjPcb");
    let mut older = coppercraft_altium_import::import(&prj).unwrap().project;
    let bb: &mut Board = &mut older.boards[0];
    bb.imported = coppercraft_altium_import::TEARDROP_REV;
    let track = bb.items.iter().find(|i| matches!(i.kind, Kind::Track { .. })).unwrap().id;
    bb.set_locked(track, true);
    let out = dir.join("out");
    coppercraft_altium_import::writeback::export(&older, &prj, &out).unwrap();
    let again = coppercraft_altium_import::import(&out.join("P.PrjPcb")).unwrap().project;
    let ab: &Board = &again.boards[0];
    assert!(ab.items.iter().any(|i| matches!(i.kind, Kind::Track { .. }) && ab.is_locked(i.id)), "the lock was dropped");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_pour_keeps_its_lock_both_ways() {
    let outline = vec![pt(2 * MM, 2 * MM), pt(20 * MM, 2 * MM), pt(20 * MM, 12 * MM), pt(2 * MM, 12 * MM)];
    let pour = coppercraft_model::pcb::Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
    let mut b = board(vec![(None, Kind::Pour(pour))]);
    let id = b.items[0].id;
    b.set_locked(id, true);
    let dir = std::env::temp_dir().join(format!("coppercraft-altium-pour-lock-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    export_new(&project(b), &dir).unwrap();
    let prj = dir.join("P.PrjPcb");
    let mut back = coppercraft_altium_import::import(&prj).unwrap().project;
    let pour_of = |b: &Board| b.items.iter().find(|i| matches!(i.kind, Kind::Pour(_))).map(|i| i.id).unwrap();
    assert!(back.boards[0].is_locked(pour_of(&back.boards[0])), "not locked in the new file");
    for (round, on) in [false, true].into_iter().enumerate() {
        let id = pour_of(&back.boards[0]);
        back.boards[0].set_locked(id, on);
        let out = dir.join(format!("out{round}"));
        coppercraft_altium_import::writeback::export(&back, &dir.join("P.PrjPcb"), &out).unwrap();
        let again = coppercraft_altium_import::import(&out.join("P.PrjPcb")).unwrap().project;
        assert_eq!(again.boards[0].is_locked(pour_of(&again.boards[0])), on, "round {round}");
    }
    std::fs::remove_dir_all(&dir).ok();
}
