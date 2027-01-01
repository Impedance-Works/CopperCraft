//! Copper shapes reduced to segments with a radius plus optional filled rings, and the distance
//! between two of them.

use coppercraft_geom::{Point, Rect, distance_to_segment, pt, ring_contains};
use coppercraft_model::pcb::{Hole, PadShape};
use coppercraft_shapes::{self as shapes, Corners, PadOutline, hole_ends};
use std::collections::HashMap;
use std::sync::Arc;

/// A copper shape: segments with a radius, plus optional filled rings.
#[derive(Clone, Debug)]
pub struct Geo {
    pub segs: Vec<(Point, Point)>,
    /// Half width: a track is a segment with a radius, a round pad a zero length one.
    pub r: f64,
    /// Filled rings, even-odd (outline first, then holes). Empty for strokes.
    pub rings: Vec<Vec<Point>>,
    ring_bounds: Vec<Rect>,
    /// Bounds of the segments alone.
    pub core: Rect,
    /// Bounds including the radius.
    pub bbox: Rect,
    /// Edge buckets for a shape with many edges (a plane full of clearance holes).
    pub grid: Option<Arc<Grid>>,
}

/// Shapes with at least this many edges get a [`Grid`].
const GRID_MIN: usize = 256;

/// The edges of one big shape in buckets on a square grid, so a distance or inside test looks at
/// the few buckets near the other shape instead of every edge of a plane.
#[derive(Debug)]
pub struct Grid {
    origin: Point,
    cell: i64,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
    /// The ring each edge belongs to.
    ring: Vec<u32>,
}

impl Grid {
    fn new(segs: &[(Point, Point)], ring: Vec<u32>, core: Rect) -> Grid {
        let (w, h) = (core.width().max(1) as f64, core.height().max(1) as f64);
        let cell = ((w * h / (segs.len() as f64 / 2.0)).sqrt().ceil() as i64).max(1);
        let (cols, rows) = ((w as i64 / cell + 1) as usize, (h as i64 / cell + 1) as usize);
        let mut g = Grid { origin: core.min, cell, cols, rows, cells: vec![vec![]; cols * rows], ring };
        for (i, &(a, b)) in segs.iter().enumerate() {
            let ((c0, r0), (c1, r1)) = g.span(Rect::new(a, b));
            for r in r0..=r1 {
                for c in c0..=c1 {
                    g.cells[r * cols + c].push(i as u32);
                }
            }
        }
        g
    }

    fn col(&self, x: i64) -> usize {
        ((x - self.origin.x).div_euclid(self.cell)).clamp(0, self.cols as i64 - 1) as usize
    }

    fn row(&self, y: i64) -> usize {
        ((y - self.origin.y).div_euclid(self.cell)).clamp(0, self.rows as i64 - 1) as usize
    }

    fn span(&self, r: Rect) -> ((usize, usize), (usize, usize)) {
        ((self.col(r.min.x), self.row(r.min.y)), (self.col(r.max.x), self.row(r.max.y)))
    }

    /// Even-odd inside test over all rings, the same answer as `ring_contains` per ring: only the
    /// buckets on the point's row, from the point rightwards, can cross its ray or touch it.
    fn contains(&self, segs: &[(Point, Point)], p: Point, core: Rect) -> bool {
        if !core.contains(p) {
            return false;
        }
        let (row, c0) = (self.row(p.y), self.col(p.x));
        let mut ids: Vec<u32> = (c0..self.cols).flat_map(|c| self.cells[row * self.cols + c].iter().copied()).collect();
        ids.sort_unstable();
        ids.dedup();
        // Per ring: (on its edge, odd number of crossings).
        let mut rings: HashMap<u32, (bool, bool)> = HashMap::new();
        for i in ids {
            let (a, b) = segs[i as usize];
            let e = rings.entry(self.ring[i as usize]).or_default();
            if distance_to_segment(p, a, b) == 0.0 {
                e.0 = true;
            }
            if (a.y > p.y) != (b.y > p.y) {
                let x = a.x as f64 + (p.y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64;
                if (p.x as f64) < x {
                    e.1 = !e.1;
                }
            }
        }
        rings.values().filter(|(on, odd)| *on || *odd).count() % 2 == 1
    }
}

impl Geo {
    /// A segment of width `width` with round ends.
    pub fn capsule(a: Point, b: Point, width: i64) -> Geo {
        let r = width as f64 / 2.0;
        let core = Rect::new(a, b);
        Geo { segs: vec![(a, b)], r, rings: vec![], ring_bounds: vec![], core, bbox: core.inflate(r.ceil() as i64), grid: None }
    }

    /// Filled rings, even-odd (outline first, then holes).
    pub fn polygon(rings: Vec<Vec<Point>>) -> Geo {
        let mut segs = vec![];
        let mut ring_of = vec![];
        let mut core = Rect::EMPTY;
        for (k, ring) in rings.iter().enumerate() {
            for i in 0..ring.len() {
                segs.push((ring[i], ring[(i + 1) % ring.len()]));
                ring_of.push(k as u32);
                core.add(ring[i]);
            }
        }
        let grid = (segs.len() >= GRID_MIN).then(|| Arc::new(Grid::new(&segs, ring_of, core)));
        let ring_bounds = rings.iter().map(|ring| ring.iter().copied().collect()).collect();
        Geo { segs, r: 0.0, rings, ring_bounds, core, bbox: core, grid }
    }

    fn filled_contains(&self, p: Point) -> bool {
        match &self.grid {
            Some(g) => g.contains(&self.segs, p, self.core),
            None => self.rings.iter().zip(&self.ring_bounds).filter(|(ring, bounds)| bounds.contains(p) && ring_contains(ring, p)).count() % 2 == 1,
        }
    }

    /// Whether `p` is on this copper.
    pub fn contains(&self, p: Point) -> bool {
        self.filled_contains(p) || self.r > 0.0 && self.segs.iter().any(|&(a, b)| project(p, a, b).0 <= self.r)
    }

    /// Whether `p` is on this copper or its edge, which a rounded corner may miss by half a nanometre.
    pub fn reaches(&self, p: Point) -> bool {
        self.filled_contains(p) || self.segs.iter().any(|&(a, b)| project(p, a, b).0 <= self.r + 0.5)
    }
}

/// A pad's shape, drawn from inside: see [`Corners`].
pub fn pad_geo(at: Point, angle: f64, shape: PadShape, size: Point) -> Option<Geo> {
    Some(match shapes::pad_outline(at, angle, shape, size, Corners::Inside(6))? {
        PadOutline::Line(a, b, width) => Geo::capsule(a, b, width),
        PadOutline::Ring(ring) => Geo::polygon(vec![ring]),
    })
}

/// The plated barrel of a hole or slot: what is left of a pad on a layer it has no pad on.
pub fn hole_geo(at: Point, angle: f64, h: &Hole) -> Geo {
    let (a, b) = hole_ends(at, angle, h);
    Geo::capsule(a, b, h.diameter)
}

/// The closest pair of points between edges `segs` and `other` (within `other_core`), as the
/// distance between the centre lines and the midpoint of the pair.
fn closest(segs: &[(Point, Point)], other_core: Rect, other: &(impl Iterator<Item = (Point, Point)> + Clone), cap: f64) -> (f64, (f64, f64)) {
    let mut best = (cap, (0.0, 0.0));
    for &(p, q) in segs {
        if rect_gap(Rect::new(p, q), other_core) > best.0 {
            continue;
        }
        for (c, d) in (*other).clone() {
            let r = seg_closest(p, q, c, d);
            if r.0 < best.0 {
                best = r;
            }
        }
    }
    best
}

/// [`closest`] against a shape with a grid. Each edge of the small shape looks at the buckets
/// within `r` of itself, widening `r` until the best found is within it (nothing further out can
/// beat it) or the search covers the whole big shape; once something is found, later edges only
/// look as far as the best so far. Nothing at `cap` or beyond is looked for.
fn closest_gridded(small: &Geo, big: &Geo, cap: f64) -> (f64, (f64, f64)) {
    let g = big.grid.as_ref().expect("gridded shape");
    let mut best = (cap, (0.0, 0.0));
    for &(p, q) in &small.segs {
        let around = Rect::new(p, q);
        if rect_gap(around, big.core) > best.0 {
            continue;
        }
        let mut r = if best.0.is_finite() { best.0.ceil() as i64 } else { g.cell };
        loop {
            let reach = around.inflate(r);
            let ((c0, r0), (c1, r1)) = g.span(reach);
            for row in r0..=r1 {
                for c in c0..=c1 {
                    for &i in &g.cells[row * g.cols + c] {
                        let (a, b) = big.segs[i as usize];
                        let found = seg_closest(p, q, a, b);
                        if found.0 < best.0 {
                            best = found;
                        }
                    }
                }
            }
            let all = reach.min.x <= big.core.min.x && reach.min.y <= big.core.min.y && reach.max.x >= big.core.max.x && reach.max.y >= big.core.max.y;
            if best.0 <= r as f64 || all {
                break;
            }
            r = r.saturating_mul(4);
        }
    }
    best
}

fn rect_gap(a: Rect, b: Rect) -> f64 {
    // Saturating: an empty shape's bounds are the extreme coordinates.
    let dx = a.min.x.saturating_sub(b.max.x).max(b.min.x.saturating_sub(a.max.x)).max(0);
    let dy = a.min.y.saturating_sub(b.max.y).max(b.min.y.saturating_sub(a.max.y)).max(0);
    (dx as f64).hypot(dy as f64)
}

pub(crate) fn project(p: Point, a: Point, b: Point) -> (f64, (f64, f64)) {
    let (ax, ay) = (a.x as f64, a.y as f64);
    let (dx, dy) = (b.x as f64 - ax, b.y as f64 - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 { 0.0 } else { (((p.x as f64 - ax) * dx + (p.y as f64 - ay) * dy) / len2).clamp(0.0, 1.0) };
    let q = (ax + dx * t, ay + dy * t);
    ((p.x as f64 - q.0).hypot(p.y as f64 - q.1), q)
}

fn crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    let o = |p: Point, q: Point, r: Point| (q - p).cross(r - p).signum();
    let (o1, o2, o3, o4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    o1 * o2 < 0 && o3 * o4 < 0
}

/// Distance between two segments and the midpoint of the closest pair of points.
fn seg_closest(a: Point, b: Point, c: Point, d: Point) -> (f64, (f64, f64)) {
    if crosses(a, b, c, d) {
        let (r, s) = (b - a, d - c);
        let den = r.cross(s) as f64;
        let t = (c - a).cross(s) as f64 / den;
        return (0.0, (a.x as f64 + r.x as f64 * t, a.y as f64 + r.y as f64 * t));
    }
    let mut best = (f64::INFINITY, (0.0, 0.0));
    for (p, s, e) in [(a, c, d), (b, c, d), (c, a, b), (d, a, b)] {
        let (dist, q) = project(p, s, e);
        if dist < best.0 {
            best = (dist, ((p.x as f64 + q.0) / 2.0, (p.y as f64 + q.1) / 2.0));
        }
    }
    best
}

/// Whether the shapes touch within a nonnegative tolerance. Skip irrelevant
/// edges and stop at the first contact, since connectivity needs no marker.
pub fn touches(a: &Geo, b: &Geo, tolerance: f64) -> bool {
    if b.segs.first().is_some_and(|&(p, _)| a.filled_contains(p))
        || a.segs.first().is_some_and(|&(p, _)| b.filled_contains(p))
    {
        return true;
    }
    let margin = (a.r + b.r + tolerance).ceil() as i64;
    // Walk the edges of the smaller shape, and look the other's up in its grid.
    let (a, b) = if a.segs.len() > b.segs.len() { (b, a) } else { (a, b) };
    for &(p, q) in &a.segs {
        let bounds = Rect::new(p, q);
        let near = Rect {
            min: pt(bounds.min.x.saturating_sub(margin), bounds.min.y.saturating_sub(margin)),
            max: pt(bounds.max.x.saturating_add(margin), bounds.max.y.saturating_add(margin)),
        };
        if !near.intersects(&b.core) {
            continue;
        }
        let meets = |&(c, d): &(Point, Point)| near.intersects(&Rect::new(c, d)) && seg_closest(p, q, c, d).0 - a.r - b.r <= tolerance;
        let found = match &b.grid {
            Some(g) => {
                let ((c0, r0), (c1, r1)) = g.span(near);
                (r0..=r1).any(|row| g.cells[row * g.cols + c0..=row * g.cols + c1].iter().flatten().any(|&i| meets(&b.segs[i as usize])))
            }
            None => b.segs.iter().any(meets),
        };
        if found {
            return true;
        }
    }
    false
}

/// Edge to edge distance (negative when they overlap) and a point near where it is smallest.
pub fn distance(a: &Geo, b: &Geo) -> (f64, Point) {
    // Nothing to measure from (an empty or degenerate shape) is infinitely far away.
    distance_within(a, b, f64::INFINITY).unwrap_or((f64::INFINITY, Point::ZERO))
}

/// [`distance`] when it is under `limit`, else `None`: a pair far apart costs only the search
/// out to `limit`, not the walk to their closest pieces.
pub fn distance_within(a: &Geo, b: &Geo, limit: f64) -> Option<(f64, Point)> {
    if a.segs.is_empty() || b.segs.is_empty() {
        return None;
    }
    let cap = limit + a.r + b.r;
    let big = |g: &Geo| g.grid.as_ref().map_or(0, |_| g.segs.len());
    let best = if big(a) >= big(b) && big(a) > 0 {
        closest_gridded(b, a, cap)
    } else if big(b) > 0 {
        closest_gridded(a, b, cap)
    } else {
        closest(&a.segs, b.core, &b.segs.iter().copied(), cap)
    };
    let mut d = best.0 - a.r - b.r;
    let mut at = pt(best.1.0.round() as i64, best.1.1.round() as i64);
    // One shape inside the other's fill: the marker goes on the inner shape (the middle of its
    // own bounds), not on the outer one's first corner. Every ring is probed, as a shape with
    // separate loops or a hole can be inside another at any one of them.
    let inside = |inner: &Geo, outer: &Geo| {
        let mut probes = inner.rings.iter().filter_map(|r| r.first().copied()).chain(inner.segs.first().map(|s| s.0));
        !outer.rings.is_empty() && probes.any(|p| outer.filled_contains(p))
    };
    let (b_in_a, a_in_b) = (inside(b, a), inside(a, b));
    if (b_in_a || a_in_b) && d > 0.0 {
        d = 0.0;
        let c = if b_in_a { b.core } else { a.core };
        at = pt((c.min.x + c.max.x) / 2, (c.min.y + c.max.y) / 2);
    }
    (d < limit).then_some((d, at))
}

/// Whether the shapes are less than `limit` apart, as [`distance`] says. What their bounds already
/// show to be further is not measured: most of what a path search looks at.
pub fn nearer(a: &Geo, b: &Geo, limit: f64) -> bool {
    // A nanometre more, so that rounding never decides here.
    let cap = limit + a.r + b.r + 1.0;
    if rect_gap(a.core, b.core) > cap || beside(a, b.core, cap) || beside(b, a.core, cap) {
        return false;
    }
    distance_within(a, b, limit + 1.0).is_some_and(|(d, _)| d < limit)
}

/// All of `r` is further than `cap` from the line that the one segment of `g` lies on.
fn beside(g: &Geo, r: Rect, cap: f64) -> bool {
    let &[(a, b)] = &g.segs[..] else { return false };
    let (dx, dy) = (b.x as f64 - a.x as f64, b.y as f64 - a.y as f64);
    let (x, y) = ((r.min.x as f64 + r.max.x as f64) / 2.0 - a.x as f64, (r.min.y as f64 + r.max.y as f64) / 2.0 - a.y as f64);
    let (w, h) = ((r.max.x as f64 - r.min.x as f64) / 2.0, (r.max.y as f64 - r.min.y as f64) / 2.0);
    // A point has no line: everything is 0 and nothing is beside it.
    (dx * y - dy * x).abs() - dx.abs() * h - dy.abs() * w > cap * (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tracks, pads and filled shapes all over a small place, at limits near their distance.
    #[test]
    fn nearer_says_what_the_distance_says() {
        let mut seed = 7_u64;
        let mut next = |n: i64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as i64 % n
        };
        let mut shapes = vec![plane(), Geo::polygon(vec![])];
        for k in 0..160 {
            let (a, d) = (pt(next(150_000), next(150_000)), 1 + next(40_000));
            shapes.push(match k % 5 {
                0 => Geo::capsule(a, a, next(9_000)),
                1 => Geo::capsule(a, a + pt(d, 0), next(9_000)),
                2 => Geo::capsule(a, a + pt(d, -d), next(9_000)),
                3 => Geo::capsule(a, pt(next(150_000), next(150_000)), next(9_000)),
                _ => Geo::polygon(vec![vec![a, a + pt(d, next(5_000)), a + pt(d / 2, d)]]),
            });
        }
        let mut near = 0;
        for a in &shapes {
            for b in &shapes {
                let d = distance(a, b).0;
                let limits = [0.0, 1.0, 5_000.0, 30_000.0, d - 1.0, d, d + 1e-6, d + 0.5, d + 2.0];
                for limit in limits.into_iter().filter(|l| *l >= 0.0 && l.is_finite()) {
                    assert_eq!(nearer(a, b, limit), d < limit, "{d} under {limit}: {:?} {:?}", a.segs.first(), b.segs.first());
                    near += usize::from(d < limit);
                }
            }
        }
        assert!(near > 10_000, "{near}");
    }

    /// A plane with a 12 x 12 array of square clearance holes: enough edges for a grid.
    fn plane() -> Geo {
        let mut rings = vec![vec![pt(0, 0), pt(130_000, 0), pt(130_000, 130_000), pt(0, 130_000)]];
        for i in 0..12 {
            for j in 0..12 {
                let (x, y) = (5_000 + i * 10_000, 5_000 + j * 10_000);
                rings.push(vec![pt(x, y), pt(x + 4_000, y), pt(x + 4_000, y + 4_000), pt(x, y + 4_000)]);
            }
        }
        Geo::polygon(rings)
    }

    #[test]
    fn touching_a_plane_is_the_same_with_and_without_its_grid() {
        let plane = plane();
        let bare = Geo { grid: None, ..plane.clone() };
        assert!(plane.grid.is_some());
        let mut met = [0, 0];
        for x in (4_000..20_000).step_by(500) {
            for width in [0, 1_000, 3_000] {
                let track = Geo::capsule(pt(x, 6_500), pt(x + 700, 7_500), width);
                let want = touches(&track, &bare, 100.0);
                assert_eq!((touches(&track, &plane, 100.0), touches(&plane, &track, 100.0)), (want, want), "at {x}, {width} wide");
                met[usize::from(want)] += 1;
            }
        }
        assert!(met[0] > 0 && met[1] > 0, "{met:?}");
    }

    /// An empty shape (an imported outline can be one) is infinitely far from anything, in
    /// either order, gridded or not.
    #[test]
    fn an_empty_shape_is_infinitely_far() {
        let shapes = [Geo::capsule(pt(0, 0), pt(10_000, 0), 1_000), plane(), Geo::polygon(vec![]), Geo::polygon(vec![vec![]])];
        for empty in [Geo::polygon(vec![]), Geo::polygon(vec![vec![]])] {
            for g in &shapes {
                assert_eq!(distance(&empty, g).0, f64::INFINITY);
                assert_eq!(distance(g, &empty).0, f64::INFINITY);
                assert!(distance_within(&empty, g, 1e9).is_none() && distance_within(g, &empty, 1e9).is_none());
            }
        }
    }

    #[test]
    fn the_grid_gives_the_same_distances_and_inside_tests_as_every_edge() {
        let fast = plane();
        assert!(fast.grid.is_some());
        let slow = Geo { grid: None, ..fast.clone() };
        for (k, x) in (-20_000..150_000).step_by(3_700).enumerate() {
            for y in (-20_000..150_000).step_by(4_100) {
                let p = pt(x, y);
                assert_eq!(fast.filled_contains(p), slow.filled_contains(p), "inside test at {p:?}");
                let via = Geo::capsule(p, pt(x + (k as i64 % 3) * 500, y + 700), 600);
                let (a, b) = (distance(&fast, &via), distance(&slow, &via));
                assert!((a.0 - b.0).abs() < 1e-6, "distance at {p:?}: {} against {}", a.0, b.0);
                assert!((distance(&via, &fast).0 - b.0).abs() < 1e-6, "either order");
                // With a limit: the same answer under it, nothing at or past it.
                for (g, limit) in [(&fast, 2_000.0), (&slow, 2_000.0), (&fast, 0.5)] {
                    match distance_within(g, &via, limit) {
                        Some(w) => assert!(b.0 < limit && (w.0 - b.0).abs() < 1e-6, "within {limit} at {p:?}"),
                        None => assert!(b.0 >= limit - 1e-6, "missed {} under {limit} at {p:?}", b.0),
                    }
                }
            }
        }
        // On a hole's edge: the outline and the hole both hold it, so it is not in the copper.
        assert_eq!(fast.filled_contains(pt(5_000, 6_000)), slow.filled_contains(pt(5_000, 6_000)));
    }
}


#[cfg(test)]
mod contact_tests {
    use super::*;

    #[test]
    fn contact_query_matches_distance_for_crossings_clearances_and_filled_rings() {
        let square = |lo, hi| vec![pt(lo, lo), pt(lo, hi), pt(hi, hi), pt(hi, lo)];
        let ring = Geo::polygon(vec![square(0, 100), square(25, 75)]);
        assert!(touches(&ring, &Geo::capsule(pt(20, 50), pt(20, 50), 0), 1.0));
        assert!(!touches(&ring, &Geo::capsule(pt(50, 50), pt(50, 50), 0), 1.0));
        let mut shapes = vec![ring, Geo::polygon(vec![square(30, 60)]), Geo::polygon(vec![square(50, 90)])];
        for x in -5..=105 {
            shapes.push(Geo::capsule(pt(x, 50), pt(x, 50), 5));
        }
        shapes.push(Geo::capsule(pt(-20, 50), pt(120, 50), 1));
        shapes.push(Geo::capsule(pt(20, 20), pt(80, 80), 3));
        shapes.push(Geo::capsule(pt(50, -20), pt(50, -4), 6));
        shapes.push(Geo::capsule(pt(50, -20), pt(50, -5), 9));
        for a in &shapes {
            for b in &shapes {
                assert_eq!(touches(a, b, 1.0), distance(a, b).0 <= 1.0, "{a:?} versus {b:?}");
            }
        }
    }

    #[test]
    fn contact_bounds_do_not_overflow_at_coordinate_limits() {
        for x in [i64::MIN, i64::MAX] {
            let point = Geo::capsule(pt(x, 0), pt(x, 0), 0);
            assert!(touches(&point, &point, 1.0));
        }
    }
}
