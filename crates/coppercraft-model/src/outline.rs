//! The rings that follow a board object's real shape, for selection and hover highlights and for
//! picking: a track is a capsule, an arc a band, a pad its rotated outline, a part the outlines of
//! its own pads, silk, regions and body. Rings are closed polygons in board nanometres.

use crate::pcb::{Component, Edge, Footprint, Kind, Layer, PadShape};
use coppercraft_geom::{Arc, Coord, Placement, Point, Rect, convex_hull, pt};

pub type Ring = Vec<Point>;

pub fn ring(c: Point, r: Coord) -> Ring {
    (0..32).map(|i| Point::polar(c, r, i as f64 * 360.0 / 32.0)).collect()
}

/// A segment at `r` either side with round ends: how Altium outlines a selected track.
pub fn capsule(a: Point, b: Point, r: Coord) -> Ring {
    let dir = if a == b { 0.0 } else { ((b.y - a.y) as f64).atan2((b.x - a.x) as f64).to_degrees() };
    let mut out = vec![];
    for i in 0..=12 {
        out.push(Point::polar(b, r, dir - 90.0 + i as f64 * 15.0));
    }
    for i in 0..=12 {
        out.push(Point::polar(a, r, dir + 90.0 + i as f64 * 15.0));
    }
    out
}

/// The band an arc track covers at `r` either side, with round ends.
pub fn arc_band(arc: &Arc, r: Coord) -> Ring {
    let n = ((arc.sweep.abs() / 5.0).ceil() as usize).max(2);
    let at = |i: usize, rad: Coord| Point::polar(arc.centre, rad, arc.start + arc.sweep * i as f64 / n as f64);
    let sg = if arc.sweep >= 0.0 { 1.0 } else { -1.0 };
    let (outer, inner) = ((arc.radius + r).max(1), (arc.radius - r).max(0));
    let mut out: Ring = (0..=n).map(|i| at(i, outer)).collect();
    out.extend((1..12).map(|k| Point::polar(arc.end_point(), r, arc.end_angle() + sg * k as f64 * 15.0)));
    out.extend((0..=n).rev().map(|i| at(i, inner)));
    out.extend((1..12).map(|k| Point::polar(arc.start_point(), r, arc.start + 180.0 + sg * k as f64 * 15.0)));
    out
}

/// A rectangle `w` by `h` about `c`, turned `deg`.
pub fn oriented_box(c: Point, w: Coord, h: Coord, deg: f64) -> Ring {
    let (hx, hy) = (w / 2, h / 2);
    [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].iter().map(|(x, y)| c + pt(*x, *y).rotated(deg)).collect()
}

/// A fill's outline: the rectangle from `a` to `b`, turned `angle` about its centre.
pub fn fill_ring(a: Point, b: Point, angle: f64) -> Ring {
    oriented_box(pt((a.x + b.x) / 2, (a.y + b.y) / 2), (b.x - a.x).abs(), (b.y - a.y).abs(), angle)
}

/// Carry a footprint's fill to the board: its centre moves, its half sizes stay and its angle turns.
pub fn place_fill(a: &mut Point, b: &mut Point, angle: &mut f64, pl: &Placement) {
    let c = pl.apply(pt((a.x + b.x) / 2, (a.y + b.y) / 2));
    let half = pt((b.x - a.x).abs() / 2, (b.y - a.y).abs() / 2);
    (*a, *b, *angle) = (c - half, c + half, pl.angle(*angle));
}

/// The rings of one primitive (angles and points as given), `None` for texts and kinds with no outline.
/// `min_r` keeps hairlines visible. `map` carries footprint points to the board.
fn kind_rings(k: &Kind, min_r: Coord, map: &dyn Fn(Point) -> Point) -> Option<Vec<Ring>> {
    let m = |r: Ring| -> Ring { r.into_iter().map(map).collect() };
    Some(match k {
        Kind::Track { a, b, width, .. } => vec![m(capsule(*a, *b, (width / 2).max(min_r)))],
        Kind::Arc { arc, width, .. } if !arc.is_circle() => vec![m(arc_band(arc, (width / 2).max(min_r)))],
        Kind::Arc { arc, width, .. } => {
            let r = (width / 2).max(min_r);
            vec![m(ring(arc.centre, arc.radius + r)), m(ring(arc.centre, (arc.radius - r).max(1)))]
        }
        Kind::Via(v) => vec![m(ring(v.at, (v.diameter / 2).max(min_r)))],
        Kind::Pad(p) => {
            let (w, h) = (p.size.x.max(1), p.size.y.max(1));
            let r = match p.shape {
                PadShape::Round if w == h => ring(p.at, (w / 2).max(min_r)),
                PadShape::Round => {
                    let d = (w - h).abs() / 2;
                    let dir = if w > h { pt(d, 0) } else { pt(0, d) }.rotated(p.angle);
                    capsule(p.at - dir, p.at + dir, (w.min(h) / 2).max(min_r))
                }
                _ => oriented_box(p.at, w, h, p.angle),
            };
            vec![m(r)]
        }
        Kind::Fill { a, b, angle, .. } => vec![m(fill_ring(*a, *b, *angle))],
        Kind::Region { polygon, .. } => vec![m(polygon.outline.clone())],
        Kind::Pour(p) => vec![m(p.outline.clone())],
        Kind::Dimension(d) => d.shapes().iter().filter_map(|s| kind_rings(s, min_r, map)).flatten().collect(),
        Kind::Text(_) => return None,
    })
}

/// The rings a board primitive is outlined with.
pub fn item_rings(k: &Kind, min_r: Coord) -> Option<Vec<Ring>> {
    kind_rings(k, min_r, &|p| p)
}

/// The box of pad `p` on a layer where it has `shape` and `size`, turned as the pad is.
fn pad_box(p: &crate::pcb::Pad, shape: PadShape, size: Point) -> Rect {
    let (w, h) = (size.x.max(1), size.y.max(1));
    match shape {
        PadShape::Round if w == h => Rect::new(p.at, p.at).inflate(w / 2),
        PadShape::Round => {
            let d = (w - h).abs() / 2;
            let dir = if w > h { pt(d, 0) } else { pt(0, d) }.rotated(p.angle);
            Rect::new(p.at - dir, p.at + dir).inflate(w.min(h) / 2)
        }
        _ => oriented_box(p.at, w, h, p.angle).into_iter().collect(),
    }
}

/// The box one board object fills, with `text` giving the box of a text object.
pub fn kind_box(k: &Kind, text: &dyn Fn(&crate::pcb::Text) -> Rect) -> Rect {
    match k {
        Kind::Track { a, b, width, .. } => Rect::new(*a, *b).inflate(width / 2),
        Kind::Arc { arc, width, .. } => arc.bbox().inflate(width / 2),
        Kind::Via(v) => Rect::new(v.at, v.at).inflate(v.diameter / 2),
        // Every size of a pad stack counts, not the top one alone.
        Kind::Pad(p) => p.bottom.iter().chain(&p.mid).fold(pad_box(p, p.shape, p.size), |r, (shape, size)| r.union(pad_box(p, *shape, *size))),
        Kind::Fill { a, b, angle, .. } => fill_ring(*a, *b, *angle).into_iter().collect(),
        Kind::Region { polygon, .. } => polygon.bbox(),
        Kind::Pour(p) => p.outline.iter().copied().collect(),
        Kind::Text(t) => text(t),
        Kind::Dimension(d) => d.bbox(),
    }
}

/// The rings of a placed part: its pads, silkscreen, regions, fills and body outlines, each turned
/// and mirrored with the part. Texts are not included (they depend on the font).
pub fn component_rings(c: &Component, min_r: Coord) -> Vec<Ring> {
    let map = |p: Point| c.placement.apply(p);
    let mut out: Vec<Ring> = vec![];
    for i in &c.footprint.items {
        // Built in the footprint frame, then every point goes through the placement.
        if let Some(r) = kind_rings(&i.kind, min_r, &map) {
            out.extend(r);
        }
    }
    for b in &c.footprint.bodies {
        if b.outline.len() > 2 {
            out.push(b.outline.iter().map(|p| map(*p)).collect());
        }
    }
    out
}

/// The convex hull of every ring of a part, for picking it by clicking between its pads.
pub fn hull(rings: &[Ring]) -> Ring {
    convex_hull(rings.iter().flatten().copied().collect())
}

/// Whether `q` is inside the closed ring (even-odd).
pub fn contains(ring: &[Point], q: Point) -> bool {
    let mut odd = false;
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if (a.y > q.y) != (b.y > q.y) && (q.x as f64) < a.x as f64 + (q.y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64 {
            odd = !odd;
        }
    }
    odd
}

/// Whether the ring comes within `tol` of `q`: inside it, or near its edge.
pub fn near(ring: &[Point], q: Point, tol: Coord) -> bool {
    contains(ring, q) || at_edge(ring, q, tol)
}

/// Whether `q` is within `tol` of the ring's edge, on either side of it.
pub fn at_edge(ring: &[Point], q: Point, tol: Coord) -> bool {
    ring.iter().enumerate().any(|(i, a)| coppercraft_geom::distance_to_segment(q, *a, ring[(i + 1) % ring.len()]) <= tol as f64)
}

/// Whether the closed rings of a part, or the hull between them, are near `q`.
pub fn component_near(c: &Component, q: Point, tol: Coord) -> bool {
    let hull = hull(&component_rings(c, 0));
    if hull.is_empty() {
        return q.distance(c.placement.at) <= tol as f64;
    }
    near(&hull, q, tol)
}

fn edge_points(e: &Edge, tol: Coord) -> Vec<Point> {
    match e {
        Edge::Line { a, b } => vec![*a, *b],
        Edge::Arc { arc } => arc.flatten(tol),
    }
}

/// Chains of edges, joining ends that meet within a micron, and whether any edge was left over.
fn chains(edges: &[Edge], tol: Coord) -> (Vec<(Vec<Point>, bool)>, bool) {
    let near = |a: Point, b: Point| (a.x - b.x).abs() <= 1000 && (a.y - b.y).abs() <= 1000;
    let mut rest: Vec<Vec<Point>> = edges.iter().map(|e| edge_points(e, tol)).filter(|p| p.len() >= 2).collect();
    let mut stray = rest.len() < edges.len();
    let mut out = vec![];
    while !rest.is_empty() {
        let mut chain = rest.remove(0);
        loop {
            let end = *chain.last().unwrap_or(&Point::ZERO);
            if chain.len() > 2 && near(end, chain[0]) {
                break;
            }
            let Some(i) = rest.iter().position(|p| near(p[0], end) || near(*p.last().unwrap_or(&p[0]), end)) else { break };
            let mut next = rest.remove(i);
            if !near(next[0], end) {
                next.reverse();
            }
            chain.extend(next.into_iter().skip(1));
        }
        let closed = chain.len() > 2 && near(*chain.last().unwrap_or(&Point::ZERO), chain[0]);
        if chain.len() >= 3 {
            out.push((chain, closed));
        } else {
            stray = true;
        }
    }
    (out, stray)
}

/// Edges into closed loops, joining ends that meet within a micron.
pub fn loops(edges: &[Edge], tol: Coord) -> Vec<Vec<Point>> {
    chains(edges, tol).0.into_iter().map(|(chain, _)| chain).collect()
}

/// Whether two closed rings are the same outline, whatever their start point and direction.
fn same_ring(a: &[Point], b: &[Point]) -> bool {
    let n = a.len();
    if n != b.len() {
        return false;
    }
    let near = |p: Point, q: Point| (p.x - q.x).abs() <= 1000 && (p.y - q.y).abs() <= 1000;
    let same = |rev: bool| (0..n).any(|s| (0..n).all(|i| near(a[i], b[if rev { (s + n - i) % n } else { (s + i) % n }])));
    same(false) || same(true)
}

/// The closed rings of a footprint's courtyard on layers `on`, in the footprint's own frame:
/// every closed run of courtyard lines and arcs, and each region's outline and holes. A ring
/// inside another is a hole in it by even-odd nesting, and an outline drawn twice counts once.
/// None when any line is left over open or no ring closes, so an open or broken courtyard falls
/// back to a box.
pub fn courtyard_rings(fp: &Footprint, on: &dyn Fn(Layer) -> bool, tol: Coord) -> Option<Vec<Vec<Point>>> {
    let (mut edges, mut rings) = (vec![], vec![]);
    for i in &fp.items {
        match &i.kind {
            Kind::Track { layer, a, b, .. } if on(*layer) => edges.push(Edge::Line { a: *a, b: *b }),
            Kind::Arc { layer, arc, .. } if on(*layer) => edges.push(Edge::Arc { arc: *arc }),
            Kind::Region { layer, polygon, .. } if on(*layer) => {
                rings.extend(std::iter::once(&polygon.outline).chain(&polygon.holes).filter(|r| r.len() >= 3).cloned());
            }
            _ => {}
        }
    }
    let (found, stray) = chains(&edges, tol);
    if stray {
        return None;
    }
    let near = |a: Point, b: Point| (a.x - b.x).abs() <= 1000 && (a.y - b.y).abs() <= 1000;
    for (mut ring, closed) in found {
        if !closed {
            return None;
        }
        while ring.len() > 1 && near(ring[0], ring[ring.len() - 1]) {
            ring.pop();
        }
        if ring.len() < 3 {
            return None;
        }
        rings.push(ring);
    }
    let mut unique: Vec<Vec<Point>> = vec![];
    for ring in rings {
        if !unique.iter().any(|u| same_ring(u, &ring)) {
            unique.push(ring);
        }
    }
    (!unique.is_empty()).then_some(unique)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pads_box_is_its_own_outline_turned() {
        let pad = |angle| Kind::Pad(crate::pcb::Pad {
            name: "1".into(),
            at: pt(1_000_000, 2_000_000),
            angle,
            layer: crate::pcb::Layer::Copper(0),
            shape: PadShape::Rect,
            size: pt(4_000_000, 1_000_000),
            bottom: None,
            mid: None,
            expansion: Default::default(),
            hole: None,
            net: None,
        });
        let no_text = |_: &crate::pcb::Text| Rect::EMPTY;
        let flat = kind_box(&pad(0.0), &no_text);
        assert_eq!(flat, Rect::new(pt(-1_000_000, 1_500_000), pt(3_000_000, 2_500_000)));
        let turned = kind_box(&pad(45.0), &no_text);
        assert!((turned.width() - 3_535_534).abs() <= 2 && (turned.height() - 3_535_534).abs() <= 2, "{turned:?}");
        // A bigger bottom side is inside the box too.
        let Kind::Pad(mut p) = pad(0.0) else { unreachable!() };
        p.bottom = Some((PadShape::Rect, pt(6_000_000, 1_000_000)));
        assert_eq!(kind_box(&Kind::Pad(p), &no_text).width(), 6_000_000);
    }

    #[test]
    fn a_part_with_only_an_empty_ring_is_picked_at_its_origin() {
        let at = pt(10_000_000, 20_000_000);
        let c = Component {
            id: crate::Id(1),
            origin: None,
            designator: "U1".into(),
            placement: coppercraft_geom::BoardPlacement { at, rotation: 0.0, mirror: false },
            footprint: Footprint { items: vec![crate::pcb::Item { id: crate::Id(2), origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon: Default::default(), kind: crate::pcb::RegionKind::Copper } }], ..Default::default() },
            params: vec![],
            unique_id: "u".into(),
            locked: false,
            part: String::new(),
        };
        assert!(component_near(&c, at, 0));
        assert!(!component_near(&c, pt(0, 0), 0));
    }

    #[test]
    fn an_arc_band_is_round_at_both_ends() {
        for sweep in [70.0, -70.0] {
            let arc = Arc { centre: Point::ZERO, radius: 2_000_000, start: 20.0, sweep };
            let band = arc_band(&arc, 300_000);
            let back = if sweep > 0.0 { -90.0 } else { 90.0 };
            assert!(contains(&band, Point::polar(arc.start_point(), 250_000, arc.start + back)), "start, {sweep}");
            assert!(contains(&band, Point::polar(arc.end_point(), 250_000, arc.end_angle() - back)), "end, {sweep}");
        }
    }
}
