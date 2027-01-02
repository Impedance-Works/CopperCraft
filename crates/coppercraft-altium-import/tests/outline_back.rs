//! A board outline or cutout edited here is so in the Altium file it came from (#688). Hand-made
//! boards, and public ones when `COPPERCRAFT_CORPUS` names their folder.

use coppercraft_altium::pcb::{OutlineArc, OutlineVertex, PcbDoc, Primitive, PropRecord, Record, Region, build, nm_to_units};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{Report, export_new, render};
use coppercraft_model::geom::{Arc, BoardPlacement, Point, Polygon, pt};
use coppercraft_model::pcb::{Board, Component, Edge, Item, Kind, Layer, RegionKind};
use coppercraft_model::{Id, Project};
use std::path::{Path, PathBuf};

const MM: i64 = 1_000_000;

fn ring(pts: &[(i64, i64)]) -> Vec<Edge> {
    let p = |k: usize| pt(pts[k % pts.len()].0 * MM, pts[k % pts.len()].1 * MM);
    (0..pts.len()).map(|k| Edge::Line { a: p(k), b: p(k + 1) }).collect()
}

/// A 50 by 30 mm outline whose right side is an arc.
fn outline() -> Vec<Edge> {
    let mut e = ring(&[(0, 0), (50, 0), (50, 30), (0, 30)]);
    e[1] = Edge::Arc { arc: Arc { centre: pt(50 * MM, 15 * MM), radius: 15 * MM, start: -90.0, sweep: 180.0 } };
    e
}

fn vertices(e: &[Edge]) -> Vec<OutlineVertex> {
    let u = |p: Point| (nm_to_units(p.x), nm_to_units(p.y));
    e.iter()
        .map(|e| match e {
            Edge::Line { a, .. } => OutlineVertex { x: u(*a).0, y: u(*a).1, arc: None },
            Edge::Arc { arc } => {
                let ((x, y), (cx, cy)) = (u(arc.start_point()), u(arc.centre));
                OutlineVertex { x, y, arc: Some(OutlineArc { cx, cy, radius: nm_to_units(arc.radius), start_angle: 270.0, end_angle: 90.0 }) }
            }
        })
        .collect()
}

/// A board with an outline, `stacks` layer stack regions, two cutouts and a track, as read from
/// the Altium file at the path.
fn board(name: &str, stacks: usize) -> (Project, tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), outline: outline(), ..Default::default() };
    b.cutouts = vec![ring(&[(5, 5), (10, 5), (10, 10), (5, 10)]), ring(&[(20, 5), (25, 5), (20, 10)])];
    b.items.push(Item { id: Id(9000), origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(5 * MM, 0), width: 200_000 } }.into());
    let mut p = Project::new("P");
    p.boards.push(b.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    let mut d = PcbDoc::read(&src).unwrap();
    for _ in 0..stacks {
        let props = PropRecord::from_pairs(&[("LAYER", "KEEPOUT"), ("ISBOARDCUTOUT", "TRUE"), ("LAYERSTACKID", "{1}")]);
        d.board_regions_mut().push(build::region(56, &props, &vertices(&outline()), false));
    }
    d.to_compound().write(&src).unwrap();
    (import(&src).unwrap().project, dir, src)
}

fn written(p: &Project, src: &Path) -> (PcbDoc, Report) {
    let (files, r) = render(p, src).unwrap();
    let name = &p.boards[0].file;
    (PcbDoc::from_bytes(&files.iter().find(|f| f.0.rsplit('/').next() == Some(name.as_str())).unwrap().1).unwrap(), r)
}

fn back(d: &PcbDoc, _src: &Path) -> Project {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("Back.PcbDoc");
    d.to_compound().write(&to).unwrap();
    import(&to).unwrap().project
}

/// Whether two chains are the same to within Altium's rounding. A line shorter than
/// 10 nm is no edge: moved, it can be nothing in Altium's units.
fn close(a: &[Edge], b: &[Edge]) -> bool {
    let near = |a: Point, b: Point| a.distance(b) < 200.0;
    let real = |e: &&Edge| !matches!(e, Edge::Line { a, b } if a.distance(*b) < 10.0);
    let (a, b): (Vec<&Edge>, Vec<&Edge>) = (a.iter().filter(real).collect(), b.iter().filter(real).collect());
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| match (a, b) {
            (Edge::Line { a, b }, Edge::Line { a: c, b: d }) => near(*a, *c) && near(*b, *d),
            (Edge::Arc { arc: a }, Edge::Arc { arc: b }) => near(a.centre, b.centre) && near(a.start_point(), b.start_point()) && near(a.end_point(), b.end_point()) && (a.sweep - b.sweep).abs() < 0.01,
            _ => false,
        })
}

fn shift(edges: &mut [Edge], by: Point) {
    let to = |p: &mut Point| *p = pt(p.x + by.x, p.y + by.y);
    for e in edges {
        match e {
            Edge::Line { a, b } => {
                to(a);
                to(b);
            }
            Edge::Arc { arc } => to(&mut arc.centre),
        }
    }
}

/// Every record of the file but the Board6 outline, the layer stack region and board cutouts.
fn rest(d: &PcbDoc) -> Vec<Vec<u8>> {
    let hole = |r: &&Region| r.props().get_bool("ISBOARDCUTOUT") != Some(true) && r.kind() != Some(5);
    let mut out: Vec<Vec<u8>> = vec![];
    macro_rules! raw {
        ($($of:ident),*) => { $(out.extend(d.$of().iter().map(|r| r.raw().to_vec()));)* };
    }
    raw!(tracks, arcs, vias, pads, fills, texts, bodies, shape_bodies, components, nets, classes, polygons, rules);
    out.extend(d.regions().iter().chain(d.shape_regions()).filter(hole).map(|r| r.raw().to_vec()));
    let vertex = |k: &str| ["VX", "VY", "KIND", "CX", "CY", "SA", "EA", "R"].iter().any(|p| k.strip_prefix(p).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())));
    out.extend(d.board().unwrap().pairs().into_iter().filter(|(k, _)| !vertex(k)).map(|(k, v)| format!("{k}={v}").into_bytes()));
    out
}

/// The outline of the layer stack region goes round the same area as the board's.
fn stack_follows(d: &PcbDoc, b: &Board) {
    let area = |v: &[(f64, f64)]| (0..v.len()).map(|k| { let (p, q) = (v[k], v[(k + 1) % v.len()]); (p.0 - v[0].0) * (q.1 - v[0].1) - (q.0 - v[0].0) * (p.1 - v[0].1) }).sum::<f64>().abs() / 2.0;
    let mut pts = vec![];
    for e in &b.outline {
        match e {
            Edge::Line { a, .. } => pts.push(*a),
            Edge::Arc { arc } => pts.extend(arc.flatten(1000)),
        }
    }
    let want = area(&pts.iter().map(|p| (p.x as f64 / 2.54, p.y as f64 / 2.54)).collect::<Vec<_>>());
    let got = area(&d.board_regions()[0].outline(false).iter().map(|v| (v.x, v.y)).collect::<Vec<_>>());
    assert!((got / want - 1.0).abs() < 0.01, "the layer stack region has {got}, the outline {want}");
}

#[test]
fn a_changed_outline_is_written() {
    let (mut p, _dir, src) = board("shape", 1);
    let was = PcbDoc::read(&src).unwrap();
    // The left side gets a step: two more corners.
    let mut o = p.boards[0].outline.clone();
    let k = o.len() - 1;
    o.truncate(k);
    let Edge::Line { b: from, .. } = o[k - 1] else { panic!() };
    o.extend([Edge::Line { a: from, b: pt(0, 20 * MM) }, Edge::Line { a: pt(0, 20 * MM), b: pt(-4 * MM, 20 * MM) }, Edge::Line { a: pt(-4 * MM, 20 * MM), b: pt(0, 0) }]);
    p.boards[0].outline = o;
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!((r.changed.get("Board6"), r.changed.get("BoardRegions")), (Some(&1), Some(&1)));
    assert!(close(&back(&now, &src).boards[0].outline, &p.boards[0].outline));
    assert!(rest(&was) == rest(&now));
    stack_follows(&now, &p.boards[0]);
    assert_eq!(now.board_regions()[0].props().raw(), was.board_regions()[0].props().raw());
    // Fewer corners leave no old ones behind.
    p.boards[0].outline = ring(&[(0, 0), (40, 0), (0, 30)]);
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(close(&back(&now, &src).boards[0].outline, &p.boards[0].outline));
    assert!(rest(&was) == rest(&now));
}

#[test]
fn an_unreadable_corner_value_stays_unless_the_outline_changes() {
    let (_, _dir, src) = board("unreadable", 0);
    let mut d = PcbDoc::read(&src).unwrap();
    d.board_records_mut().first_mut().unwrap().set("VX1", "not a length");
    d.to_compound().write(&src).unwrap();
    let before = PcbDoc::read(&src).unwrap();
    let imported = import(&src).unwrap();
    assert!(imported.warnings.iter().any(|w| w.contains("board outline corner 1") && w.contains("not a length") && w.contains("left out")), "{:?}", imported.warnings);
    // Another edit writes the file, but the outline is not edited: the value stays as it was.
    let mut p = imported.project;
    let mut t = (*p.boards[0].items[0]).clone();
    let Kind::Track { width, .. } = &mut t.kind else { panic!("track expected") };
    *width += 10_000;
    p.boards[0].items[0] = t.into();
    let (now, _) = written(&p, &src);
    assert_eq!(now.board().unwrap().raw(), before.board().unwrap().raw());
    // Editing the outline replaces the value it could not read with the edited outline.
    let mut p = import(&src).unwrap().project;
    p.boards[0].outline = ring(&[(0, 0), (40, 0), (40, 25), (0, 25)]);
    let (now, r) = written(&p, &src);
    assert!(r.warnings.iter().any(|w| w.contains("could not be read") && w.contains("replaced")), "{:?}", r.warnings);
    let vals = now.board().unwrap().pairs().into_iter().filter(|(k, _)| k.starts_with("VX") || k.starts_with("VY")).collect::<Vec<_>>();
    assert!(vals.iter().all(|(_, v)| coppercraft_altium::pcb::units::parse_length(v).is_some()), "{vals:?}");
    assert!(close(&back(&now, &src).boards[0].outline, &p.boards[0].outline));
}

#[test]
fn editing_the_outline_back_replaces_an_unreadable_zero_corner() {
    let (_, _dir, src) = board("unreadable-zero", 0);
    let mut d = PcbDoc::read(&src).unwrap();
    d.board_records_mut().first_mut().unwrap().set("VX0", "not a length");
    d.to_compound().write(&src).unwrap();
    let mut p = import(&src).unwrap().project;
    p.boards[0].outline = outline();
    let (now, r) = written(&p, &src);
    assert!(r.warnings.iter().any(|w| w.contains("could not be read") && w.contains("replaced")), "{:?}", r.warnings);
    let vals = now.board().unwrap().pairs().into_iter().filter(|(k, _)| k.starts_with("VX") || k.starts_with("VY")).collect::<Vec<_>>();
    assert!(vals.iter().all(|(_, v)| coppercraft_altium::pcb::units::parse_length(v).is_some()), "{vals:?}");
    assert!(close(&back(&now, &src).boards[0].outline, &p.boards[0].outline));
}

#[test]
fn an_untouched_board_stays_byte_for_byte() {
    let (p, _dir, src) = board("same", 1);
    let (files, r) = render(&p, &src).unwrap();
    assert!(r.warnings.is_empty() && r.changed.is_empty(), "{:?} {:?}", r.warnings, r.changed);
    let written = files.into_iter().find(|f| f.0.rsplit('/').next() == Some(p.boards[0].file.as_str())).unwrap().1;
    assert!(written == std::fs::read(&src).unwrap());
}

#[test]
fn an_outline_that_cannot_be_written_is_a_warning() {
    for (name, stacks, edges, why) in [("two", 2, ring(&[(0, 0), (40, 0), (0, 30)]), "more than one layer stack region"), ("open", 1, ring(&[(0, 0), (40, 0), (0, 30)])[..2].to_vec(), "not closed"), ("none", 1, vec![], "no outline")] {
        let (mut p, _dir, src) = board(name, stacks);
        let was = PcbDoc::read(&src).unwrap();
        p.boards[0].outline = edges;
        let (now, r) = written(&p, &src);
        assert!(r.warnings.len() == 1 && r.warnings[0].contains(why), "{:?}", r.warnings);
        assert_eq!(now.board().unwrap().raw(), was.board().unwrap().raw());
    }
}

#[test]
fn split_lines_are_named_in_a_warning() {
    let (mut p, _dir, src) = board("split", 1);
    let line = coppercraft_model::pcb::SplitLine { id: Id(7000), a: pt(25 * MM, 0), b: pt(25 * MM, 30 * MM) };
    p.boards[0].options.get_or_insert_default().splits.push(line);
    let new = coppercraft_altium_import::writeback::render_new(&p).unwrap().1;
    for r in [written(&p, &src).1, new] {
        assert!(r.warnings.iter().filter(|w| w.contains("1 split line(s)")).count() == 1, "{:?}", r.warnings);
    }
}

#[test]
fn cutouts_are_moved_reshaped_added_and_deleted() {
    let (p, _dir, src) = board("cutouts", 0);
    let was = PcbDoc::read(&src).unwrap();
    let new = ring(&[(30, 5), (35, 5), (35, 15)]);
    type Edit = fn(&mut Vec<Vec<Edge>>, Vec<Edge>);
    let edits: [(&str, Edit); 4] = [
        ("moved", |c, _| shift(&mut c[0], pt(2 * MM, MM))),
        ("reshaped", |c, _| c[1] = ring(&[(20, 5), (28, 5), (28, 8), (20, 12)])),
        ("added", |c, new| c.push(new)),
        ("deleted", |c, _| _ = c.remove(0)),
    ];
    for (name, edit) in edits {
        let mut p = p.clone();
        edit(&mut p.boards[0].cutouts, new.clone());
        let (now, r) = written(&p, &src);
        assert!(r.warnings.is_empty(), "{name}: {:?}", r.warnings);
        let got = back(&now, &src).boards[0].cutouts.clone();
        assert!(got.len() == p.boards[0].cutouts.len() && got.iter().zip(&p.boards[0].cutouts).all(|(a, b)| close(a, b)), "{name}");
        // The same in the other place Altium has them.
        assert_eq!(now.regions().len(), now.shape_regions().len(), "{name}");
        assert!(now.regions().iter().zip(now.shape_regions()).all(|(a, b)| a.outline(false).iter().zip(b.outline(true)).all(|(a, b)| (a.x - b.x).abs() < 2.0 && (a.y - b.y).abs() < 2.0)), "{name}");
        assert!(now.board_regions().is_empty() && !now.streams.contains_key("BoardRegions"));
        assert!(rest(&was) == rest(&now), "{name}");
    }
}

/// A cutout as the commands place it: a region of its own, not yet one of the board's.
fn drawn(ring: &[Edge]) -> Item {
    let at = |e: &Edge| if let Edge::Line { a, .. } = e { *a } else { unreachable!() };
    Item { id: Id(9100), origin: None, net: None, kind: Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(ring.iter().map(at).collect()), kind: RegionKind::BoardCutout } }
}

#[test]
fn a_cutout_drawn_as_a_region_is_written() {
    let (p, _dir, src) = board("region", 1);
    let was = PcbDoc::read(&src).unwrap();
    let new = ring(&[(30, 5), (35, 5), (35, 15)]);
    // Free on the board, and in a part that is turned and moved.
    let mut free = p.clone();
    free.boards[0].items.push(drawn(&new).into());
    let mut part = p.clone();
    let mut c = Component { id: Id(9200), designator: "J1".into(), placement: BoardPlacement { at: pt(40 * MM, 5 * MM), rotation: 90.0, mirror: false }, origin: None, footprint: Default::default(), params: vec![], unique_id: "ABCDEFGH".into(), locked: false, part: String::new() };
    c.footprint.items.push(drawn(&ring(&[(0, 0), (5, 0), (5, 5)])));
    part.boards[0].components.push(c.into());
    let part_cutout = |q: &Project| -> Vec<Edge> {
        let poly = q.boards[0].components[0].footprint.items.iter().find_map(|i| match &i.kind {
            Kind::Region { kind: RegionKind::BoardCutout, polygon, .. } => Some(polygon.outline.clone()),
            _ => None,
        }).expect("the part's cutout");
        (0..poly.len()).map(|k| Edge::Line { a: poly[k], b: poly[(k + 1) % poly.len()] }).collect()
    };
    for (name, p, want) in [("free", free, new), ("part", part, ring(&[(0, 0), (5, 0), (5, 5)]))] {
        let (now, r) = written(&p, &src);
        assert!(!r.warnings.iter().any(|w| w.contains("regions were not written")), "{name}: {:?}", r.warnings);
        let got = back(&now, &src);
        if name == "free" {
            let cuts = got.boards[0].cutouts.clone();
            assert!(cuts.len() == 3 && close(&cuts[2], &want), "{name}: {cuts:?}");
            assert!(cuts[..2] == p.boards[0].cutouts[..], "{name}");
        } else {
            assert!(got.boards[0].cutouts.len() == 2 && got.boards[0].cutouts.iter().zip(&p.boards[0].cutouts).all(|(a, b)| close(a, b)), "{name}: the board's own cutouts");
            assert!(close(&part_cutout(&got), &want), "{name}: the part's cutout");
        }
        assert_eq!((now.regions().len(), now.shape_regions().len()), (was.regions().len() + 1, was.shape_regions().len() + 1), "{name}");
        assert_eq!(now.regions().last().unwrap().component(), (name == "part").then_some(0), "{name}");
        if name == "free" {
            assert!(r.warnings.is_empty() && rest(&was) == rest(&now), "{:?}", r.warnings);
        }
        // New files have it too.
        let (files, _) = coppercraft_altium_import::writeback::render_new(&p).unwrap();
        let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        let got = back(&d, &src);
        if name == "free" {
            assert!(got.boards[0].cutouts.iter().any(|c| close(c, &want)), "{name}: new files");
        } else {
            assert!(close(&part_cutout(&got), &want), "{name}: new files, the part's cutout");
        }
    }
    // One with a hole in it is said, not written without the hole.
    let mut p = p.clone();
    let mut it = drawn(&ring(&[(30, 5), (40, 5), (40, 15)]));
    if let Kind::Region { polygon, .. } = &mut it.kind {
        polygon.holes.push(vec![pt(36 * MM, 6 * MM), pt(39 * MM, 6 * MM), pt(39 * MM, 9 * MM)]);
    }
    p.boards[0].items.push(it.into());
    let (_, r) = written(&p, &src);
    assert!(r.warnings.iter().any(|w| w.contains("a board cutout with a hole in it")), "{:?}", r.warnings);
}

/// On real boards: a cutout is drawn, that cutout is moved in the file it went to, then it is
/// deleted there, and each time every other record is as it was. Only counts are printed.
#[test]
fn corpus_cutouts_come_and_go() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_cutouts_come_and_go", "COPPERCRAFT_CORPUS");
        return;
    }
    for (n, file) in files.into_iter().enumerate() {
        let was = PcbDoc::read(&file).unwrap();
        let mut p = import(&file).unwrap().project;
        let had = p.boards[0].cutouts.clone();
        let Some((from, _)) = p.boards[0].outline.first().map(|e| match e { Edge::Line { a, b } => (*a, *b), Edge::Arc { arc } => (arc.start_point(), arc.end_point()) }) else { continue };
        let mut new = ring(&[(0, 0), (4, 0), (4, 3), (0, 3)]);
        shift(&mut new, from);
        p.boards[0].items.push(drawn(&new).into());
        let (now, r) = written(&p, &file);
        assert!(!r.warnings.iter().any(|w| w.contains("not written")), "board {n}: {:?}", r.warnings.len());
        assert!(rest(&was) == rest(&now), "board {n}: a record of something else changed");
        let dir = tempfile::Builder::new().prefix(&format!("corpus-{n}")).tempdir().unwrap();
        let src = dir.path().join("B.PcbDoc");
        now.to_compound().write(&src).unwrap();
        let there = import(&src).unwrap().project;
        let cut = &there.boards[0].cutouts;
        assert!(cut.len() == had.len() + 1 && cut[..had.len()] == had[..] && close(&cut[had.len()], &new), "board {n}: the new cutout is not there");
        let mut moved = there.clone();
        shift(&mut moved.boards[0].cutouts[had.len()], pt(2 * MM, MM));
        let mut deleted = there.clone();
        deleted.boards[0].cutouts.pop();
        for (name, p) in [("moved", moved), ("deleted", deleted)] {
            let (now, _) = written(&p, &src);
            let got = back(&now, &src).boards[0].cutouts.clone();
            let want = &p.boards[0].cutouts;
            assert!(got.len() == want.len() && got[..had.len()] == had[..] && got.iter().zip(want).all(|(a, b)| close(a, b)), "board {n}: {name}");
            assert!(rest(&was) == rest(&now), "board {n}: {name} changed something else");
        }
        println!("board {n}: {} cutouts before, one drawn, moved and deleted", had.len());
    }
}

/// On real boards: the outline and every cutout moved, then a corner cut off, with every other
/// record as it was. Only counts are printed.
#[test]
fn corpus_outlines_come_back() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_outlines_come_back", "COPPERCRAFT_CORPUS");
        return;
    }
    for file in files {
        let was = PcbDoc::read(&file).unwrap();
        let p = import(&file).unwrap().project;
        let b = &p.boards[0];
        if b.outline.is_empty() || was.board_regions().len() > 1 {
            println!("an outline that is not written, {} regions", was.board_regions().len());
            continue;
        }
        let mut moved = p.clone();
        shift(&mut moved.boards[0].outline, pt(3 * MM, -2 * MM));
        moved.boards[0].cutouts.iter_mut().for_each(|c| shift(c, pt(3 * MM, -2 * MM)));
        let mut cut = p.clone();
        let o = &mut cut.boards[0].outline;
        let long = |e: &Edge| matches!(e, Edge::Line { a, b } if a.distance(*b) > 3e6);
        let k = (0..o.len()).find(|&k| long(&o[k])).unwrap();
        let Edge::Line { a, b: end } = o[k] else { unreachable!() };
        let mid = pt((a.x + end.x) / 2 + MM / 5, (a.y + end.y) / 2 + MM / 5);
        o.splice(k..=k, [Edge::Line { a, b: mid }, Edge::Line { a: mid, b: end }]);
        for (name, p) in [("moved", moved), ("cut", cut)] {
            let (now, r) = written(&p, &file);
            let got = back(&now, &file);
            let (got, want) = (&got.boards[0], &p.boards[0]);
            assert!(close(&got.outline, &want.outline), "{name}: the outline is another one");
            assert!(got.cutouts.len() == want.cutouts.len() && got.cutouts.iter().zip(&want.cutouts).all(|(a, b)| close(a, b)), "{name}: a cutout is another one");
            assert!(rest(&was) == rest(&now), "{name}: a record of something else changed");
            if !now.board_regions().is_empty() {
                stack_follows(&now, want);
            }
            let same = was.board_outline().iter().filter(|v| now.board_outline().contains(v)).count();
            println!("{name}: {} vertices of {} kept, {} edges, {} cutouts, {} warnings", same, was.board_outline().len(), want.outline.len(), want.cutouts.len(), r.warnings.len());
        }
    }
}


/// A cutout of a part stays in its footprint through a new file, not among the board's own.
#[test]
fn a_part_cutout_stays_with_its_part_in_a_new_file() {
    let (p, _dir, src) = board("part-cutout", 0);
    let mut part = p;
    let mut c = Component { id: Id(9200), designator: "J1".into(), placement: BoardPlacement { at: pt(40 * MM, 5 * MM), rotation: 90.0, mirror: false }, origin: None, footprint: Default::default(), params: vec![], unique_id: "ABCDEFGH".into(), locked: false, part: String::new() };
    let local = ring(&[(0, 0), (5, 0), (5, 5)]);
    let at = |e: &Edge| if let Edge::Line { a, .. } = e { *a } else { unreachable!() };
    c.footprint.items.push(Item { id: Id(9100), origin: None, net: None, kind: Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(local.iter().map(at).collect()), kind: RegionKind::BoardCutout } });
    part.boards[0].components.push(c.into());
    let (files, _) = coppercraft_altium_import::writeback::render_new(&part).unwrap();
    let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    let got = back(&d, &src);
    assert!(got.boards[0].cutouts.len() == part.boards[0].cutouts.len() && got.boards[0].cutouts.iter().zip(&part.boards[0].cutouts).all(|(a, b)| close(a, b)), "the board's own cutouts stay its own");
    let cutout = got.boards[0].components[0].footprint.items.iter().find_map(|i| match &i.kind {
        Kind::Region { kind: RegionKind::BoardCutout, polygon, .. } => Some(polygon.outline.clone()),
        _ => None,
    }).expect("a cutout in J1");
    let want: Vec<Point> = local.iter().map(at).collect();
    assert!(cutout.len() == want.len() && cutout.iter().zip(&want).all(|(a, b)| a.distance(*b) < 100.0), "{cutout:?}");
}


/// Editing a free cutout on a file whose Regions6 has a part's cutout before it leaves the part's alone.
#[test]
fn editing_a_free_cutout_leaves_a_parts_cutout_alone() {
    let (p, _dir, _) = board("mixed-cutout", 0);
    let mut mixed = p;
    let local = ring(&[(0, 0), (5, 0), (5, 5)]);
    let at = |e: &Edge| if let Edge::Line { a, .. } = e { *a } else { unreachable!() };
    let mut c = Component { id: Id(9200), designator: "J1".into(), placement: BoardPlacement { at: pt(40 * MM, 5 * MM), rotation: 90.0, mirror: false }, origin: None, footprint: Default::default(), params: vec![], unique_id: "ABCDEFGH".into(), locked: false, part: String::new() };
    c.footprint.items.push(Item { id: Id(9100), origin: None, net: None, kind: Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(local.iter().map(at).collect()), kind: RegionKind::BoardCutout } });
    mixed.boards[0].components.push(c.into());
    let dir = tempfile::Builder::new().prefix("mixed-out").tempdir().unwrap();
    export_new(&mixed, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    // Altium's Regions6 order is its own: put the part's cutout first.
    let mut d = PcbDoc::read(&src).unwrap();
    let free = mixed.boards[0].cutouts.len();
    assert_eq!(d.regions().len(), free + 1);
    d.regions_mut().swap(0, free);
    d.shape_regions_mut().swap(0, free);
    d.to_compound().write(&src).unwrap();
    let mut q = import(&src).unwrap().project;
    assert_eq!(q.boards[0].cutouts.len(), free);
    let part_of = |b: &Board| b.components[0].footprint.items.iter().find_map(|i| match &i.kind {
        Kind::Region { kind: RegionKind::BoardCutout, polygon, .. } => Some(polygon.outline.clone()),
        _ => None,
    }).expect("the part's cutout");
    let want_part: Vec<Point> = local.iter().map(at).collect();
    shift(&mut q.boards[0].cutouts[0], pt(MM, MM));
    let want = q.boards[0].cutouts.clone();
    let (now, r) = written(&q, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let got = back(&now, &src);
    assert!(got.boards[0].cutouts.len() == want.len() && got.boards[0].cutouts.iter().zip(&want).all(|(a, b)| close(a, b)), "the free cutouts changed as edited");
    let got_part = part_of(&got.boards[0]);
    assert!(got_part.len() == want_part.len() && got_part.iter().zip(&want_part).all(|(a, b)| a.distance(*b) < 100.0), "the part's cutout stayed in its part: {got_part:?}");
}


/// A board outline keeps every vertex of the design, also one repeated in the list, in a new file.
#[test]
fn a_board_outline_keeps_its_points_in_a_new_file() {
    let dir = tempfile::Builder::new().prefix("points").tempdir().unwrap();
    let m = 254_000i64;
    let pts = [(0, 0), (10, 0), (10, 0), (10, 5), (0, 5)];
    let at = |k: usize| pt(pts[k % pts.len()].0 * m, pts[k % pts.len()].1 * m);
    let outline: Vec<Edge> = (0..pts.len()).map(|k| Edge::Line { a: at(k), b: at(k + 1) }).collect();
    let mut p = Project::new("P");
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), outline: outline.clone(), ..Default::default() }.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    let back = import(&src).unwrap().project;
    assert_eq!(back.boards[0].outline, outline);
}
