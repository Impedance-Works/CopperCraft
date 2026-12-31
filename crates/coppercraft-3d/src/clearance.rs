//! The space each component body takes, for the 3D Component Clearance check: per body, the
//! outline of what stands above the top face and of what hangs below the bottom face (a
//! through-hole part's leads), each as a convex hull in board coordinates with its height range.
//! Those only find the pairs that may clash: [`Exact`] then measures the bodies themselves, so a
//! part may stand in the hollow of another (an LED in its light pipe).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use cad_mesh::Mesh;
use cad_values::Vec3;
use coppercraft_geom::{Point, Rect, convex_hull, pt};
use coppercraft_model::pcb;

use crate::geo::Builder;
use crate::{ModelRef, Models, board, bodies};

/// Within this of a face of the board (mm) counts as on it: leads stand on their pads.
const FACE: f64 = 1e-3;

type Tri = [Vec3; 3];
type Bounds = (Vec3, Vec3);

/// One piece of a body: its triangles, each with the box round it, and the box round them all.
struct Piece {
    all: Bounds,
    skin: Vec<(Bounds, Tri)>,
}

type Pieces = Rc<Vec<Piece>>;

impl Piece {
    fn new(skin: impl Iterator<Item = Tri>) -> Self {
        let skin: Vec<_> = skin.map(|t| (bounds(t.iter()), t)).collect();
        Piece { all: around(skin.iter().map(|(b, _)| b)), skin }
    }
}

/// The real shapes of the bodies on a board, each built once when it is first asked for.
pub struct Exact<'a> {
    board: &'a pcb::Board,
    models: &'a dyn Models,
    built: RefCell<HashMap<(usize, SlabKind), Pieces>>,
}

impl<'a> Exact<'a> {
    pub fn new(board: &'a pcb::Board, models: &'a dyn Models) -> Self {
        Exact { board, models, built: RefCell::default() }
    }

    fn pieces(&self, component: usize, kind: SlabKind) -> Pieces {
        // A body is all there is to it, made up or not.
        let kind = if kind == SlabKind::Body { SlabKind::MadeUp } else { kind };
        self.built.borrow_mut().entry((component, kind)).or_insert_with(|| {
            let t = board::thickness(self.board);
            let c = &self.board.components[component];
            let (top, under) = (t + board::COPPER, -board::COPPER);
            let frame = bodies::Frame::new(c, top, under);
            let mut pieces: Vec<Mesh> = if kind == SlabKind::Box { stand_in(c, &frame).into_iter().collect() } else { bodies::shapes(c, &frame, self.models).0 };
            if kind == SlabKind::Leads {
                let out = |z: f64| if c.placement.mirror { z >= top - FACE } else { z <= under + FACE };
                for m in &mut pieces {
                    let keep: HashSet<usize> = parts(m).into_iter().filter(|g| g.iter().any(|&i| out(m.positions[i].z))).flatten().collect();
                    m.triangles.retain(|t| keep.contains(&(t[0] as usize)));
                }
            }
            Rc::new(pieces.iter().map(|m| Piece::new(m.triangles.iter().map(|t| t.map(|i| m.positions[i as usize])))).collect())
        }).clone()
    }

    /// How close the bodies of two components (each with which of its shapes to take) come seen from above (nm), counting only
    /// where they are within `up` of each other in height; `None` when that is more than `reach`.
    pub fn distance(&self, a: (usize, SlabKind), b: (usize, SlabKind), reach: f64, up: f64) -> Option<f64> {
        let (a, b) = (self.pieces(a.0, a.1), self.pieces(b.0, b.1));
        let near = apart(&a, &b, reach / 1e6, up / 1e6);
        let holds = |outer: &[Piece], inner: &[Piece]| inner.iter().filter_map(|p| p.skin.first()).any(|(_, t)| outer.iter().any(|o| inside(t[0], o)));
        near.or_else(|| (holds(&a, &b) || holds(&b, &a)).then_some(0.0)).map(|d| d * 1e6)
    }
}

/// The box round some points.
fn bounds<'t>(points: impl Iterator<Item = &'t Vec3>) -> Bounds {
    points.fold((Vec3::new(f64::MAX, f64::MAX, f64::MAX), Vec3::new(f64::MIN, f64::MIN, f64::MIN)), |(l, h), p| {
        (Vec3::new(l.x.min(p.x), l.y.min(p.y), l.z.min(p.z)), Vec3::new(h.x.max(p.x), h.y.max(p.y), h.z.max(p.z)))
    })
}

/// The box round some boxes.
fn around<'t>(boxes: impl Iterator<Item = &'t Bounds>) -> Bounds {
    bounds(boxes.flat_map(|(l, h)| [l, h]))
}

/// The least distance seen from above between the skins of two bodies, no more than `reach`, where
/// they are within `up` in height.
fn apart(a: &[Piece], b: &[Piece], reach: f64, up: f64) -> Option<f64> {
    let meet = |(al, ah): &Bounds, (bl, bh): &Bounds| al.x <= bh.x + reach && bl.x <= ah.x + reach && al.y <= bh.y + reach && bl.y <= ah.y + reach && al.z - bh.z <= up && bl.z - ah.z <= up;
    // Only triangles that reach the other body's box, left to right.
    let near = |ps: &[Piece], other: &[Piece]| {
        let all = around(other.iter().map(|p| &p.all));
        let mut v: Vec<_> = ps.iter().filter(|p| meet(&p.all, &all)).flat_map(|p| &p.skin).filter(|(b, _)| meet(b, &all)).copied().collect();
        v.sort_by(|p, q| p.0.0.x.total_cmp(&q.0.0.x));
        v
    };
    let (a, b) = (near(a, b), near(b, a));
    let widest = b.iter().map(|(b, _)| b.1.x - b.0.x).fold(0.0, f64::max);
    let mut best: Option<f64> = None;
    for (ba, ta) in &a {
        let from = b.partition_point(|(b, _)| b.0.x < ba.0.x - reach - widest);
        for (bb, tb) in b[from..].iter().take_while(|(b, _)| b.0.x <= ba.1.x + reach) {
            if meet(ba, bb) && let Some(d) = tri_distance(ta, tb, up) && d <= best.unwrap_or(reach) {
                if d == 0.0 {
                    return Some(0.0);
                }
                best = Some(d);
            }
        }
    }
    best
}

/// The distance seen from above between the parts of two triangles that are within `up` of each
/// other in height. The differences between their points fill a convex shape: this is how far its
/// slice between -`up` and `up` stays from the vertical through 0.
fn tri_distance(a: &Tri, b: &Tri, up: f64) -> Option<f64> {
    let all: Vec<Vec3> = a.iter().flat_map(|p| b.iter().map(|q| Vec3::new(p.x - q.x, p.y - q.y, p.z - q.z))).collect();
    let mut flat: Vec<(f64, f64)> = all.iter().filter(|p| p.z.abs() <= up).map(|p| (p.x, p.y)).collect();
    if flat.len() < all.len() {
        for (i, p) in all.iter().enumerate() {
            for q in &all[i + 1..] {
                for z in [-up, up] {
                    if (p.z < z) != (q.z < z) {
                        let f = (z - p.z) / (q.z - p.z);
                        flat.push((p.x + (q.x - p.x) * f, p.y + (q.y - p.y) * f));
                    }
                }
            }
        }
    }
    to_origin(flat)
}

/// How far 0,0 is from the convex shape round `p`.
fn to_origin(mut p: Vec<(f64, f64)>) -> Option<f64> {
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    let first = *p.first()?;
    let mut ring: Vec<(f64, f64)> = vec![];
    for pass in 0..2 {
        let start = ring.len();
        for &q in &p {
            while ring.len() >= start + 2 && cross(ring[ring.len() - 2], ring[ring.len() - 1], q) <= 0.0 {
                ring.pop();
            }
            ring.push(q);
        }
        ring.pop();
        if pass == 0 {
            p.reverse();
        }
    }
    if ring.len() < 2 {
        return Some(first.0.hypot(first.1));
    }
    let edges = || (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()]));
    if ring.len() > 2 && edges().all(|(a, b)| cross(a, b, (0.0, 0.0)) >= 0.0) {
        return Some(0.0);
    }
    edges().map(|(a, b)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let f = (-(a.0 * dx + a.1 * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (a.0 + dx * f).hypot(a.1 + dy * f)
    }).min_by(f64::total_cmp)
}

/// Whether `p` is in the solid whose skin is `skin`: going straight up, it leaves the solid more
/// often than it enters it.
fn inside(p: Vec3, Piece { all: (l, h), skin }: &Piece) -> bool {
    if p.x < l.x || p.x > h.x || p.y < l.y || p.y > h.y || p.z < l.z || p.z > h.z {
        return false;
    }
    // A hair aside, so the way up does not run along an edge.
    let (x, y) = (p.x + 1.37e-6, p.y + 2.11e-6);
    skin.iter().map(|(_, [a, b, c])| {
        let side = |a: &Vec3, b: &Vec3| (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x);
        let (u, v, w) = (side(b, c), side(c, a), side(a, b));
        let whole = u + v + w;
        let over = (u > 0.0 && v > 0.0 && w > 0.0) || (u < 0.0 && v < 0.0 && w < 0.0);
        if over && (a.z * u + b.z * v + c.z * w) / whole > p.z { whole.signum() as i32 } else { 0 }
    }).sum::<i32>() != 0
}

/// One side of a body: its convex outline seen from above (nm) and the heights it spans (nm,
/// the board's bottom face at 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Slab {
    /// Index into the board's components.
    pub component: usize,
    pub designator: String,
    pub hull: Vec<Point>,
    pub z: (i64, i64),
    pub kind: SlabKind,
}

/// Where the shape of a [`Slab`] comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlabKind {
    /// A 3D body the part holds: models or extruded shapes, none of them missing.
    Body,
    /// Made up from the footprint, as the 3D view shows a part that holds none, or only some of
    /// the bodies a part holds.
    MadeUp,
    /// What of a made-up body comes out on the side of the board away from the part: its leads.
    Leads,
    /// Altium's stand-in for a part that holds none: the box round all its footprint draws, as
    /// high as its Height. Flat when it has no height. Only where the height is known.
    Box,
}

/// The box round everything a footprint draws but its texts, in its own frame: Altium's DRC
/// bounding box. Courtyard lines count to their middle, pads with a usual mask opening.
fn drawn(c: &pcb::Component) -> Rect {
    use pcb::Kind::*;
    let mut r = Rect::EMPTY;
    let mut add = |b: Rect, by: i64| {
        if !b.is_empty() {
            let b = b.inflate(by);
            r.add(b.min);
            r.add(b.max);
        }
    };
    for i in &c.footprint.items {
        match &i.kind {
            Track { layer, a, b, width } => add([*a, *b].into_iter().collect(), if layer.is_courtyard() { 0 } else { width / 2 }),
            Arc { layer, arc, width } => add(arc.bbox(), if layer.is_courtyard() { 0 } else { width / 2 }),
            Pad(p) => add(bodies::pad_box(p), 100_000),
            Via(v) => add([v.at].into_iter().collect(), v.diameter / 2),
            Fill { a, b, angle, .. } => {
                let mid = pt((a.x + b.x) / 2, (a.y + b.y) / 2);
                add([*a, *b, pt(a.x, b.y), pt(b.x, a.y)].into_iter().map(|p| (p - mid).rotated(*angle) + mid).collect(), 0);
            }
            Region { polygon, .. } => add(polygon.outline.iter().copied().collect(), 0),
            Text(_) | Pour(_) | Dimension(_) => {}
        }
    }
    r
}

/// The [`SlabKind::Box`] of a part, in board space, if it needs one and its height is known.
fn stand_in(c: &pcb::Component, frame: &bodies::Frame) -> Option<Mesh> {
    let height = coppercraft_model::param(&c.params, pcb::COMPONENT_HEIGHT).and_then(bodies::length_mm).filter(|_| c.footprint.bodies.is_empty())?;
    let r = drawn(c);
    let mm = |c: i64| c as f64 / 1e6;
    let mut local = Builder::default();
    if !r.is_empty() {
        local.cuboid(Vec3::new(mm(r.min.x), mm(r.min.y), 0.0), Vec3::new(mm(r.max.x), mm(r.max.y), height));
    }
    let mut out = Builder::default();
    out.append(&local.mesh, |p| frame.p(p), |n| frame.n(n), frame.flips());
    Some(out.mesh)
}

/// The slabs of component `i`'s bodies with `models`.
fn component_slabs(i: usize, c: &pcb::Component, models: &dyn Models, top: f64, under: f64) -> Vec<Slab> {
    let frame = bodies::Frame::new(c, top, under);
    let (shapes, held) = bodies::shapes(c, &frame, models);
    let stand_in = stand_in(c, &frame);
    let mut out = vec![];
    // Each connected part of the mesh (a moulded body, one lead) on its own, so the space
    // between a through-hole part's leads under the board stays free.
    let shown = shapes.iter().map(|m| (m, if held { SlabKind::Body } else { SlabKind::MadeUp }));
    for (m, kind) in shown.chain(stand_in.iter().map(|m| (m, SlabKind::Box))) {
        for group in parts(m) {
            let (mut above, mut below) = (vec![], vec![]);
            for v in group.iter().map(|&i| m.positions[i]) {
                if v.z >= top - FACE {
                    above.push(v);
                } else if v.z <= under + FACE {
                    below.push(v);
                }
            }
            // A lead through the board has vertices only at its ends: each side still reaches
            // the face it comes out of.
            let spans = !above.is_empty() && !below.is_empty();
            for (vs, face, far) in [(above, top, c.placement.mirror), (below, under, !c.placement.mirror)] {
                if vs.len() < 3 {
                    continue;
                }
                let nm = |f: f64| (f * 1e6).round() as i64;
                let start = if spans { (face, face) } else { (f64::MAX, f64::MIN) };
                let (lo, hi) = vs.iter().fold(start, |(lo, hi), v| (lo.min(v.z), hi.max(v.z)));
                let hull = convex_hull(vs.iter().map(|v| pt(nm(v.x), nm(v.y))).collect());
                if hull.len() >= 3 {
                    out.push(Slab { component: i, designator: c.designator.clone(), hull, z: (nm(lo), nm(hi)), kind: if far && kind == SlabKind::MadeUp { SlabKind::Leads } else { kind } });
                }
            }
        }
    }
    out
}

/// A model source that returns the rough mesh through [`Models::mesh`].
struct Rough<'a>(&'a dyn Models);

impl Models for Rough<'_> {
    fn mesh(&self, model: &ModelRef) -> Option<Arc<Mesh>> {
        self.0.rough(model)
    }
}

/// The rough box and heights of a component's bodies, and how far its rough mesh may be off.
struct Reach {
    rect: Rect,
    z: (i64, i64),
    err: i64,
    models: bool,
}

/// The largest horizontal gap and finite vertical gap the Component Clearance rules ask; a
/// missing vertical gap on any rule means no height can rule a pair out.
fn rules_reach(b: &pcb::Board) -> (i64, Option<i64>) {
    let rules: Vec<&pcb::Rule> = b.rules.iter().filter(|r| r.kind() == pcb::RuleKind::ComponentClearance).collect();
    if rules.is_empty() {
        return (254_000, None);
    }
    let gap = rules.iter().filter_map(|r| r.length("GAP")).map(|l| l.0).max().unwrap_or(0).max(0);
    let mut vertical: Option<i64> = None;
    for r in &rules {
        let Some(v) = r.length("VERTICALGAP") else { return (gap, None) };
        vertical = Some(vertical.unwrap_or(i64::MIN).max(v.0));
    }
    (gap, Some(vertical.unwrap_or(0).max(0)))
}

/// The board outline as the DRC check sees it (arcs flattened to 2 um).
fn edge_ring(b: &pcb::Board) -> Vec<Point> {
    let mut ring = vec![];
    for e in &b.outline {
        match e {
            pcb::Edge::Line { a, .. } => ring.push(*a),
            pcb::Edge::Arc { arc } => {
                let pts = arc.flatten(2000);
                ring.extend(&pts[..pts.len().saturating_sub(1)]);
            }
        }
    }
    ring
}

/// Whether `r` is wholly inside the ring, clear of its edge.
fn away_from_edge(ring: &[Point], r: Rect) -> bool {
    if r.is_empty() || !coppercraft_geom::ring_contains(ring, r.min) {
        return false;
    }
    let n = ring.len();
    (0..n).all(|i| !Rect::new(ring[i], ring[(i + 1) % n]).intersects(&r))
}

/// Which components have a body close enough (in plan or height, with room for the rough
/// reader's error) to another body or the board edge that a violation is possible.
fn needed(b: &pcb::Board, approx: &[Vec<Slab>]) -> Vec<bool> {
    let reach: Vec<Option<Reach>> = approx.iter().enumerate().map(|(i, slabs)| {
        let (mut rect, mut z) = (Rect::EMPTY, (i64::MAX, i64::MIN));
        for s in slabs {
            s.hull.iter().for_each(|p| rect.add(*p));
            z = (z.0.min(s.z.0), z.1.max(s.z.1));
        }
        if rect.is_empty() {
            return None;
        }
        let (w, h, d) = (rect.width() as f64 / 1e6, rect.height() as f64 / 1e6, (z.1 - z.0) as f64 / 1e6);
        // The quick reader's chords may fall inside the precise shape by a share of its size,
        // with a floor for small parts.
        let err = ((w.hypot(h).max(d) * 0.02 + 0.1) * 1e6).ceil() as i64;
        Some(Reach { rect, z, err, models: !bodies::models_of(&b.components[i]).is_empty() })
    }).collect();
    let (gap, vertical) = rules_reach(b);
    let mut out = vec![false; b.components.len()];
    for i in 0..reach.len() {
        let Some(a) = &reach[i] else { continue };
        for j in i + 1..reach.len() {
            let Some(c) = &reach[j] else { continue };
            if (!a.models && !c.models) || !a.rect.inflate(a.err + gap + c.err).intersects(&c.rect) {
                continue;
            }
            if let Some(vgap) = vertical {
                let dz = ((a.z.0 - a.err) - (c.z.1 + c.err)).max((c.z.0 - c.err) - (a.z.1 + a.err));
                if dz >= vgap {
                    continue;
                }
            }
            out[i] |= a.models;
            out[j] |= c.models;
        }
    }
    let ring = edge_ring(b);
    if ring.len() >= 3 {
        for (i, r) in reach.iter().enumerate() {
            if let Some(r) = r && r.models && !away_from_edge(&ring, r.rect.inflate(r.err)) {
                out[i] = true;
            }
        }
    }
    out
}

/// The slabs of every component body on `b` (no board meshes are built). Bodies far from
/// everything else use the quick reader's rough bounds; only those that could break a clearance
/// or overhang the edge are meshed precisely.
pub fn slabs(b: &pcb::Board, models: &dyn Models) -> Vec<Slab> {
    let t = board::thickness(b);
    let (top, under) = (t + board::COPPER, -board::COPPER);
    let refs: Vec<ModelRef> = b.components.iter().flat_map(|c| bodies::models_of(c)).map(|(r, _)| r).collect();
    models.prefetch_rough(&refs);
    let rough = Rough(models);
    let approx: Vec<Vec<Slab>> = b.components.iter().enumerate().map(|(i, c)| component_slabs(i, c, &rough, top, under)).collect();
    let needed = needed(b, &approx);
    let wanted: Vec<ModelRef> = b.components.iter().enumerate().filter(|(i, _)| needed[*i]).flat_map(|(_, c)| bodies::models_of(c)).map(|(r, _)| r).collect();
    if !wanted.is_empty() {
        models.prefetch(&wanted);
    }
    let mut out = vec![];
    for ((i, c), rough_slabs) in b.components.iter().enumerate().zip(approx) {
        if needed[i] {
            out.extend(component_slabs(i, c, models, top, under));
        } else {
            out.extend(rough_slabs);
        }
    }
    out
}

/// The vertices of each connected part of a mesh: triangles that share a corner (by index, or
/// by position to 1 um) are one part.
fn parts(m: &Mesh) -> Vec<Vec<usize>> {
    let n = m.positions.len();
    let mut up: Vec<usize> = (0..n).collect();
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let join = |up: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (root(up, a), root(up, b));
        if ra != rb {
            up[ra] = rb;
        }
    };
    // A board's models hold millions of corners, so the hash is a fast one.
    let mut at: HashMap<(i64, i64, i64), usize, foldhash::fast::FixedState> = HashMap::with_capacity_and_hasher(n, Default::default());
    for (i, v) in m.positions.iter().enumerate() {
        let k = ((v.x * 1e3).round() as i64, (v.y * 1e3).round() as i64, (v.z * 1e3).round() as i64);
        let first = *at.entry(k).or_insert(i);
        join(&mut up, i, first);
    }
    for t in &m.triangles {
        join(&mut up, t[0] as usize, t[1] as usize);
        join(&mut up, t[0] as usize, t[2] as usize);
    }
    // In the order of their first vertex.
    let mut out: Vec<Vec<usize>> = vec![];
    let mut group = vec![usize::MAX; n];
    for i in 0..n {
        let r = root(&mut up, i);
        if group[r] == usize::MAX {
            group[r] = out.len();
            out.push(vec![]);
        }
        out[group[r]].push(i);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoModels;
    use coppercraft_model::{Id, Param};

    /// An outline and the heights it spans.
    type Prism<'a> = (&'a [(f64, f64)], f64, f64);

    /// A part at `x`, 0 mm with an extruded body of this outline (mm) and heights, or none.
    fn part(x: f64, body: Option<Prism>, params: Vec<Param>) -> pcb::Component {
        let mm = |v: f64| (v * 1e6) as i64;
        let bodies = body.into_iter().map(|(o, from, to)| pcb::Body { standoff: mm(from), height: mm(to), ..pcb::Body::for_model(o.iter().map(|p| pt(mm(p.0), mm(p.1))).collect(), None) }).collect();
        let pad = pcb::Kind::Fill { layer: pcb::Layer::Copper(0), a: pt(mm(-0.5), mm(-0.5)), b: pt(mm(0.5), mm(0.5)), angle: 0.0 };
        let items = vec![pcb::Item { id: Id(0), origin: None, net: None, kind: pad }];
        let placement = coppercraft_model::geom::BoardPlacement { at: pt(mm(x), 0), rotation: 0.0, mirror: false };
        pcb::Component { part: String::new(), id: Id(0), origin: None, designator: "U1".into(), placement, footprint: pcb::Footprint { items, bodies, ..Default::default() }, params, unique_id: String::new(), locked: false }
    }

    /// The distance between the bodies of two parts, um.
    fn apart(a: pcb::Component, b: pcb::Component, reach: f64, up: f64) -> Option<i64> {
        let board = pcb::Board { components: vec![a.into(), b.into()], ..Default::default() };
        let e = Exact::new(&board, &NoModels);
        let (d, back) = (e.distance((0, SlabKind::Body), (1, SlabKind::Body), reach * 1e6, up * 1e6), e.distance((1, SlabKind::Body), (0, SlabKind::Body), reach * 1e6, up * 1e6));
        assert_eq!(d.map(|d| d.round()), back.map(|d| d.round()));
        d.map(|d| (d / 1e3).round() as i64)
    }

    const SMALL: &[(f64, f64)] = &[(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];

    #[test]
    fn a_part_in_the_hollow_of_another_is_measured_to_its_walls() {
        // A U, open to the right, 3 mm wide inside: its outline hull covers the hollow.
        const U: &[(f64, f64)] = &[(-3.0, -2.5), (3.0, -2.5), (3.0, -1.5), (-2.0, -1.5), (-2.0, 1.5), (3.0, 1.5), (3.0, 2.5), (-3.0, 2.5)];
        let at = |x, reach| apart(part(0.0, Some((U, 0.0, 5.0)), vec![]), part(x, Some((SMALL, 0.0, 1.0)), vec![]), reach, 0.1);
        assert_eq!(at(0.0, 0.9), None);
        assert_eq!(at(0.0, 1.1), Some(1000));
        // Pushed into the back wall.
        assert_eq!(at(-1.7, 0.01), Some(0));
    }

    #[test]
    fn heights_count_only_within_the_vertical_gap() {
        let roof = || part(0.0, Some((&[(-3.0, -3.0), (3.0, -3.0), (3.0, 3.0), (-3.0, 3.0)], 2.0, 3.0)), vec![]);
        let under = || part(0.0, Some((SMALL, 0.0, 1.5)), vec![]);
        assert_eq!(apart(roof(), under(), 0.01, 0.4), None);
        assert_eq!(apart(roof(), under(), 0.01, 0.6), Some(0));
        // No limit in height.
        assert_eq!(apart(roof(), under(), 0.01, 1e9), Some(0));
    }

    #[test]
    fn a_part_wholly_inside_another_touches_it() {
        let big = part(0.0, Some((&[(-3.0, -3.0), (3.0, -3.0), (3.0, 3.0), (-3.0, 3.0)], 0.0, 5.0)), vec![]);
        let inner = part(0.0, Some((SMALL, 2.0, 3.0)), vec![]);
        assert_eq!(apart(big, inner, 0.01, 0.01), Some(0));
    }

    #[test]
    fn a_part_without_a_body_gets_a_box_only_when_its_height_is_known() {
        let boxes = |height: Option<&str>, body| {
            let params = height.map(|h| Param { name: pcb::COMPONENT_HEIGHT.into(), value: h.into() }).into_iter().collect();
            let b = pcb::Board { components: vec![part(0.0, body, params).into()], ..Default::default() };
            slabs(&b, &NoModels).into_iter().filter(|s| s.kind == SlabKind::Box).map(|s| (s.z.1 - s.z.0, s.hull.into_iter().collect::<Rect>().width())).collect::<Vec<_>>()
        };
        assert_eq!(boxes(Some("50mil"), None), [(1_270_000, 1_000_000)]);
        assert_eq!(boxes(Some("0mil"), None), [(0, 1_000_000)]);
        assert!(boxes(None, None).is_empty());
        assert!(boxes(Some("50mil"), Some((SMALL, 0.0, 1.0))).is_empty());
    }

    /// Reads the model file `box.step` as a 1 mm cube, and no other. Counts how often it is asked.
    #[derive(Default)]
    struct OneBox(std::cell::Cell<usize>);

    impl Models for OneBox {
        fn mesh(&self, m: &bodies::ModelRef) -> Option<std::sync::Arc<Mesh>> {
            self.0.set(self.0.get() + 1);
            let mut b = Builder::default();
            b.cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0));
            (*m == bodies::ModelRef::Path("box.step".into())).then(|| b.mesh.into())
        }
    }

    #[test]
    fn a_part_holds_its_body_only_when_every_one_of_them_has_a_shape() {
        let kind = |files: &[&str]| {
            let mut c = part(0.0, None, vec![]);
            c.footprint.bodies = files.iter().map(|f| pcb::Body { file: (*f).into(), height: 1_000_000, ..pcb::Body::for_model(SMALL.iter().map(|p| pt((p.0 * 9e6) as i64, (p.1 * 9e6) as i64)).collect(), None) }).collect();
            let b = pcb::Board { components: vec![c.into()], ..Default::default() };
            let models = OneBox::default();
            let kinds: Vec<_> = slabs(&b, &models).into_iter().map(|s| s.kind).collect();
            // Looking a model up reads all of its file, so once for each is enough.
            assert_eq!(models.0.get(), files.iter().filter(|f| !f.is_empty()).count());
            assert!(!kinds.is_empty() && kinds.iter().all(|k| *k == kinds[0]), "{kinds:?}");
            kinds[0]
        };
        assert_eq!(kind(&["box.step"]), SlabKind::Body);
        assert_eq!(kind(&["box.step", "box.step"]), SlabKind::Body);
        // Extruded shapes alone.
        assert_eq!(kind(&["", ""]), SlabKind::Body);
        // An extruded shape beside a model, which the 3D view does not draw.
        assert_eq!(kind(&["box.step", ""]), SlabKind::Body);
        // One is missing.
        assert_eq!(kind(&["box.step", "missing.step"]), SlabKind::MadeUp);
    }

    /// A plain extrusion beside a model, and an embedded model that cannot be read, are tested by
    /// the outline and heights the file gives them.
    #[test]
    fn every_body_with_an_outline_is_part_of_the_shape() {
        for unread in [None, Some(coppercraft_model::Id(7))] {
            let mut c = part(0.0, None, vec![]);
            let ring = |r: i64| [(-r, -r), (r, -r), (r, r), (-r, r)].map(|p| pt(p.0 * 1_000_000, p.1 * 1_000_000)).to_vec();
            let small = pcb::Body { file: "box.step".into(), height: 1_000_000, ..pcb::Body::for_model(ring(1), None) };
            c.footprint.bodies = vec![small, pcb::Body { height: 2_000_000, model: unread, ..pcb::Body::for_model(ring(9), None) }];
            let b = pcb::Board { components: vec![c.into()], ..Default::default() };
            let wide = slabs(&b, &OneBox::default()).into_iter().map(|s| (s.hull.into_iter().collect::<Rect>().width(), s.kind)).max_by_key(|s| s.0);
            assert_eq!(wide, Some((18_000_000, SlabKind::Body)), "{unread:?}");
        }
    }
}
