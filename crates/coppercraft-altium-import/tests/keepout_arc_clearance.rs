//! A keepout arc imported from Altium, poured here and written as a new Altium file: the pour
//! keeps its clearance from the true arc, not just from the chords its keepout region holds.

use coppercraft_altium::pcb::{Arc, PcbDoc, Primitive, Record, build};
use coppercraft_altium_import::writeback::{export, render_new};
use coppercraft_model::geom::{Arc as GArc, Coord, Point, Polygon, pt};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, Layer, LayerStack, Net, NetId, Pour, StackKind, StackLayer};
use coppercraft_model::{Id, Project};

const MM: i64 = 1_000_000;

fn square(a: Point, b: Point) -> Vec<Point> {
    vec![a, pt(b.x, a.y), b, pt(a.x, b.y)]
}

fn project() -> Project {
    let copper = |k: u8, name: &str| StackLayer { altium: None, layer: Some(Layer::Copper(k)), name: name.into(), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None };
    let outline = square(pt(-MM, -MM), pt(11 * MM, 11 * MM));
    let board = Board {
        id: Id(1),
        name: "B".into(),
        file: "B.PcbDoc".into(),
        stack: LayerStack { layers: vec![copper(0, "Top Layer"), copper(1, "Bottom Layer")] },
        outline: (0..4).map(|k| Edge::Line { a: outline[k], b: outline[(k + 1) % 4] }).collect(),
        nets: vec![Net { name: "GND".into() }],
        ..Default::default()
    };
    let mut p = Project::new("P");
    p.boards.push(board.into());
    p
}

fn edges(fill: &[Polygon]) -> Vec<(Point, Point)> {
    let mut v = vec![];
    for g in fill {
        for r in std::iter::once(&g.outline).chain(&g.holes) {
            for i in 0..r.len() {
                v.push((r[i], r[(i + 1) % r.len()]));
            }
        }
    }
    v
}

fn inside(fill: &[Polygon], p: Point) -> bool {
    fill.iter().any(|g| g.contains(p))
}

/// The closest distance between the true circular arc and the edges of `fill`.
fn arc_gap(centre: Point, radius: f64, sweep: f64, fill: &[Polygon]) -> f64 {
    let (cx, cy) = (centre.x as f64, centre.y as f64);
    let in_arc = |x: f64, y: f64| (y - cy).atan2(x - cx).to_degrees().rem_euclid(360.0) <= sweep;
    let mut best = f64::INFINITY;
    for (a, b) in edges(fill) {
        let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = dx * dx + dy * dy;
        let at = |t: f64| (ax + t * dx, ay + t * dy);
        let project = |px: f64, py: f64| if len2 > 0.0 { (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let t = project(cx, cy);
        let (qx, qy) = at(t);
        let d = ((qx - cx).powi(2) + (qy - cy).powi(2)).sqrt();
        if in_arc(qx, qy) && d > radius {
            best = best.min(d - radius);
        }
        for (px, py) in [(ax, ay), (bx, by)] {
            if in_arc(px, py) {
                best = best.min((((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - radius).abs());
            }
        }
        for end in [0.0, sweep] {
            let a = end.to_radians();
            let (px, py) = (cx + radius * a.cos(), cy + radius * a.sin());
            let (rx, ry) = at(project(px, py));
            best = best.min(((rx - px).powi(2) + (ry - py).powi(2)).sqrt());
        }
    }
    best
}

fn empty_doc() -> (Project, PcbDoc) {
    let p = project();
    let (files, _) = render_new(&p).unwrap();
    let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    (p, doc)
}

fn add_keepout_arc(doc: &mut PcbDoc, centre: Point, radius: Coord, sweep: f64, width: Coord) -> Arc {
    let mut a = build::arc();
    a.set_cx(coppercraft_altium::pcb::nm_to_units(centre.x));
    a.set_cy(coppercraft_altium::pcb::nm_to_units(centre.y));
    a.set_radius(coppercraft_altium::pcb::nm_to_units(radius));
    a.set_end_angle(sweep);
    a.set_width(coppercraft_altium::pcb::nm_to_units(width));
    let mut raw = a.raw().to_vec();
    raw.resize(5 + 60, 0);
    raw[1..5].copy_from_slice(&60u32.to_le_bytes());
    let mut a = Arc::from_raw(raw);
    a.set_layer_id(1);
    a.set_keepout(true);
    a.patch(56, &[31]);
    doc.arcs_mut().push(a.clone());
    a
}

/// The keepout region an import before [`coppercraft_altium_import::KEEPOUT_ARC_REV`] made of `arc`.
fn old_region(arc: GArc, width: Coord) -> Polygon {
    const ERR: Coord = 1_000;
    let half = width / 2;
    let side = |radius: Coord| GArc { radius, ..arc }.flatten(ERR);
    let (outer, mut inner) = (side(arc.radius + half), if arc.radius > half { side(arc.radius - half) } else { vec![] });
    inner.reverse();
    let gap = (360.0 - arc.sweep.abs()).max(0.0).to_radians() * arc.radius as f64;
    if inner.is_empty() || gap <= width as f64 {
        let full = |radius: Coord| GArc { radius, sweep: 360.0, ..arc }.flatten(ERR);
        let mut ring = full(arc.radius + half);
        if !inner.is_empty() {
            ring.extend(full(arc.radius - half).into_iter().rev());
        }
        return Polygon::new(ring);
    }
    let turn = 180.0_f64.copysign(arc.sweep);
    let cap = |centre: Point, start: f64| GArc { centre, radius: half, start, sweep: turn }.flatten(ERR);
    let mut ring = [outer, cap(arc.end_point(), arc.end_angle()), inner, cap(arc.start_point(), arc.start + 180.0)].concat();
    ring.dedup();
    Polygon::new(ring)
}

/// A board saved by an import from before keepout arc regions had room for their chords exports
/// with no change: its keepout arc keeps its width over the original and in a new file.
#[test]
fn a_keepout_arc_saved_by_an_older_import_exports_unchanged() {
    let (_p, mut doc) = empty_doc();
    let (centre, radius, sweep, width) = (pt(5 * MM, 5 * MM), 3 * MM, 90.0, MM);
    let a = add_keepout_arc(&mut doc, centre, radius, sweep, width);
    let dir = tempfile::Builder::new().prefix("keepout-arc-old").tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("in")).unwrap();
    let src = dir.path().join("in/B.PcbDoc");
    doc.write(&src).unwrap();
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    let nm = coppercraft_altium::pcb::units_to_nm;
    let arc = GArc::from_angles(pt(nm(a.cx()), nm(a.cy())), nm(a.radius()), a.start_angle(), a.end_angle());
    let old = old_region(arc, nm(a.width()));
    let it = p.boards[0].items.iter_mut().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Arcs6")).unwrap();
    let Kind::Region { polygon, .. } = &mut it.kind else { unreachable!() };
    *polygon = old;
    p.boards[0].imported = coppercraft_altium_import::KEEPOUT_ARC_REV - 1;

    let out = dir.path().join("out");
    let r = export(&p, &src, &out).unwrap();
    assert!(r.changed.is_empty() && r.deleted.is_empty() && r.added.is_empty() && r.warnings.is_empty(), "{:?} {:?} {:?}", r.changed, r.deleted, r.warnings);
    let now = PcbDoc::read(&out.join("B.PcbDoc")).unwrap();
    assert_eq!(now.arcs().len(), 1);
    assert_eq!(now.arcs()[0].width(), a.width());

    let (files, _) = render_new(&p).unwrap();
    let new = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(new.arcs().len(), 1);
    assert_eq!(new.arcs()[0].width(), a.width());
}

#[test]
fn a_keepout_arc_pour_keeps_its_gap_from_the_true_arc() {
    let (_p, mut doc) = empty_doc();
    let (centre, radius, sweep, width) = (pt(5 * MM, 5 * MM), 3 * MM, 90.0, MM);
    let a = add_keepout_arc(&mut doc, centre, radius, sweep, width);
    let want = (a.cx(), a.cy(), a.radius(), a.width());
    let dir = tempfile::Builder::new().prefix("keepout-arc").tempdir().unwrap();
    let src = dir.path().join("B.PcbDoc");
    doc.write(&src).unwrap();
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    assert_eq!(p.boards[0].items.len(), 1);
    let board = &mut p.boards[0];
    let id = Id(board.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1);
    let outline = square(pt(-MM, -MM), pt(11 * MM, 11 * MM));
    board.items.push(Item { id, origin: None, net: Some(NetId(0)), kind: Kind::Pour(Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: Some(NetId(0)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 }) }.into());
    coppercraft_pour::repour_all(board).unwrap();
    let fill: Vec<Polygon> = match &board.items.iter().find(|i| i.id == id).unwrap().kind {
        Kind::Pour(p) => p.fill.to_vec(),
        _ => unreachable!(),
    };
    assert!(!fill.is_empty());
    let clearance = coppercraft_pour::Settings::from_board(board).clearance as f64;
    let gap = arc_gap(centre, (radius + width / 2) as f64, sweep, &fill);
    assert!(gap >= clearance, "the true arc is {gap} nm from the pour, under its clearance {clearance}");
    assert!(gap < clearance + 5000.0, "the pour was cut back {gap} nm, far more than the rule asks");
    assert!(inside(&fill, pt(MM, MM)), "copper far from the arc stays");

    // A new Altium file writes the keepout as the arc it was, not the chords of its region.
    let (files, _) = render_new(&p).unwrap();
    let now = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(now.arcs().len(), 1);
    let got = &now.arcs()[0];
    assert!(got.is_keepout());
    assert!((got.cx() - want.0).abs() <= 20 && (got.cy() - want.1).abs() <= 20 && (got.radius() - want.2).abs() <= 20 && (got.width() - want.3).abs() <= 20, "{got:?}");
}
