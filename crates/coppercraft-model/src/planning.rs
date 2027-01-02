//! Board Planning Mode: the board shape split into regions by straight split lines drawn from
//! edge to edge. Regions are worked out from the shape and the lines whenever they are needed, so
//! they follow every edit of either; a region's name is kept with a point inside it.

use crate::outline::contains;
use crate::pcb::{Board, Edge};
use coppercraft_geom::{Point, pt, ring_area};

/// The board shape as one closed ring (arcs flattened to within 10 um), or empty without one.
pub fn shape(b: &Board) -> Vec<Point> {
    let mut v: Vec<Point> = b
        .outline
        .iter()
        .flat_map(|e| match e {
            Edge::Line { a, .. } => vec![*a],
            Edge::Arc { arc } => {
                let mut p = arc.flatten(10_000);
                p.pop();
                p
            }
        })
        .collect();
    v.dedup();
    if v.len() < 3 { vec![] } else { v }
}

/// Where segment a-b crosses each side of `ring`: (t along a-b, side index, the point).
pub fn crossings(ring: &[Point], a: Point, b: Point) -> Vec<(f64, usize, Point)> {
    let (ax, ay, dx, dy) = (a.x as f64, a.y as f64, (b.x - a.x) as f64, (b.y - a.y) as f64);
    let mut out: Vec<(f64, usize, Point)> = vec![];
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        let (ex, ey) = ((q.x - p.x) as f64, (q.y - p.y) as f64);
        let den = dx * ey - dy * ex;
        if den.abs() < 1e-9 {
            continue;
        }
        let (wx, wy) = (p.x as f64 - ax, p.y as f64 - ay);
        let t = (wx * ey - wy * ex) / den;
        let u = (wx * dy - wy * dx) / den;
        if (0.0..=1.0).contains(&t) && (0.0..1.0).contains(&u) {
            let at = pt((ax + t * dx).round() as i64, (ay + t * dy).round() as i64);
            // A crossing through a corner shows up on both sides that meet there: once is enough.
            if !out.iter().any(|o| (o.2.x - at.x).abs() <= 10 && (o.2.y - at.y).abs() <= 10) {
                out.push((t, i, at));
            }
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

/// The part of segment a-b inside the board shape, end to end on its edge, and how many times it
/// crosses the edge. None when it does not cross twice.
pub fn clip(ring: &[Point], a: Point, b: Point) -> Option<(Point, Point, usize)> {
    let c = crossings(ring, a, b);
    (c.len() >= 2).then(|| (c[0].2, c[c.len() - 1].2, c.len()))
}

/// Segment a-b taken `past` its two ends.
fn longer(a: Point, b: Point, past: f64) -> (Point, Point) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let k = past / dx.hypot(dy).max(1.0);
    (pt(a.x - (dx * k) as i64, a.y - (dy * k) as i64), pt(b.x + (dx * k) as i64, b.y + (dy * k) as i64))
}

/// How far past its ends, which sit on the board edge, a split line still counts as crossing it.
const PAST: f64 = 1_000.0;

/// Split line a-b, taken on to the nearest edge of `ring` at each end when it no longer crosses
/// the shape, as after the outline grew.
fn reaching(ring: &[Point], a: Point, b: Point) -> (Point, Point) {
    let (p, q) = longer(a, b, PAST);
    if crossings(ring, p, q).len() >= 2 {
        return (a, b);
    }
    let far = ring.iter().map(|p| [a, b].map(|e| ((p.x - e.x) as f64).hypot((p.y - e.y) as f64)).into_iter().fold(0.0, f64::max)).fold(0.0, f64::max);
    let (p, q) = longer(a, b, far + PAST);
    let c = crossings(ring, p, q);
    let along = |r: Point| (r.x - a.x) as f64 * (b.x - a.x) as f64 + (r.y - a.y) as f64 * (b.y - a.y) as f64;
    let middle = along(b) / 2.0;
    match (c.iter().rfind(|x| along(x.2) <= middle), c.iter().find(|x| along(x.2) > middle)) {
        (Some(from), Some(to)) => (from.2, to.2),
        _ => (a, b),
    }
}

/// `poly` cut in two by the chord through a-b, when a-b crosses its edge exactly twice.
fn cut(poly: &[Point], a: Point, b: Point) -> Option<[Vec<Point>; 2]> {
    let (a, b) = longer(a, b, PAST);
    let c = crossings(poly, a, b);
    if c.len() != 2 {
        return None;
    }
    let (mut p, mut q) = ((c[0].1, c[0].2), (c[1].1, c[1].2));
    if p.0 > q.0 {
        std::mem::swap(&mut p, &mut q);
    }
    let one: Vec<Point> = std::iter::once(p.1).chain(poly[p.0 + 1..=q.0].iter().copied()).chain(std::iter::once(q.1)).collect();
    let two: Vec<Point> = std::iter::once(q.1).chain(poly[q.0 + 1..].iter().copied()).chain(poly[..=p.0].iter().copied()).chain(std::iter::once(p.1)).collect();
    let tidy = |mut v: Vec<Point>| {
        v.dedup();
        if v.len() > 1 && v[0] == v[v.len() - 1] {
            v.pop();
        }
        v
    };
    let (one, two) = (tidy(one), tidy(two));
    // A chord along an edge cuts off nothing.
    (one.len() >= 3 && two.len() >= 3 && ring_area(&one).abs() > 1.0 && ring_area(&two).abs() > 1.0).then_some([one, two])
}

/// The board's regions: its shape cut by each split line in turn. One region (the whole shape)
/// with no split lines; none without a shape.
pub fn regions(b: &Board) -> Vec<Vec<Point>> {
    let ring = shape(b);
    if ring.is_empty() {
        return vec![];
    }
    let lines: Vec<_> = b.options.iter().flat_map(|o| &o.splits).map(|s| reaching(&ring, s.a, s.b)).collect();
    let mut out = vec![ring];
    for (from, to) in lines {
        let mut next = vec![];
        for r in out {
            match cut(&r, from, to) {
                Some([x, y]) => next.extend([x, y]),
                None => next.push(r),
            }
        }
        out = next;
    }
    out
}

/// The region `q` is in.
pub fn region_at(regions: &[Vec<Point>], q: Point) -> Option<usize> {
    regions.iter().position(|r| contains(r, q))
}

/// A region's name: the one given to it, else "Region n" (from 1).
pub fn region_name(b: &Board, regions: &[Vec<Point>], i: usize) -> String {
    b.options.iter().flat_map(|o| &o.regions).find(|n| regions.get(i).is_some_and(|r| contains(r, n.at))).map_or_else(|| format!("Region {}", i + 1), |n| n.name.clone())
}

/// A point well inside a region, for its label: the middle of the widest horizontal run through
/// its centre height.
pub fn label_point(r: &[Point]) -> Point {
    let (lo, hi) = r.iter().fold((i64::MAX, i64::MIN), |(l, h), p| (l.min(p.y), h.max(p.y)));
    let y = (lo + hi) / 2;
    let mut xs: Vec<f64> = vec![];
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a.y > y) != (b.y > y) {
            xs.push(a.x as f64 + (y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64);
        }
    }
    xs.sort_by(f64::total_cmp);
    let best = xs.chunks(2).filter(|c| c.len() == 2).max_by(|p, q| (p[1] - p[0]).total_cmp(&(q[1] - q[0])));
    match best {
        Some(c) => pt(((c[0] + c[1]) / 2.0) as i64, y),
        None => r.first().copied().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::{BoardOptions, SplitLine};
    use crate::Id;

    fn mm(v: i64) -> i64 {
        v * 1_000_000
    }

    fn rect(w: i64, h: i64) -> Board {
        let c = [pt(0, 0), pt(mm(w), 0), pt(mm(w), mm(h)), pt(0, mm(h))];
        Board { outline: (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect(), ..Default::default() }
    }

    #[test]
    fn split_lines_keep_cutting_after_the_outline_grows() {
        let mut b = rect(40, 20);
        let opts = b.options.get_or_insert_with(BoardOptions::default);
        opts.splits.push(SplitLine { id: Id(1), a: pt(mm(10), 0), b: pt(mm(10), mm(20)) });
        b.outline = rect(100, 50).outline;
        assert_eq!(regions(&b).len(), 2);
        // Grown to the right only, a line across the board is short at one end.
        let mut b = rect(40, 20);
        b.options.get_or_insert_with(BoardOptions::default).splits.push(SplitLine { id: Id(1), a: pt(0, mm(10)), b: pt(mm(40), mm(10)) });
        b.outline = rect(100, 20).outline;
        assert_eq!(regions(&b).len(), 2);
    }

    /// Taken on, the line across one leg of an L would cross the other leg too.
    #[test]
    fn a_split_line_across_one_leg_cuts_that_leg_only() {
        let c = [(0, 0), (40, 0), (40, 10), (10, 10), (10, 30), (40, 30), (40, 40), (0, 40)].map(|(x, y)| pt(mm(x), mm(y)));
        let mut b = Board { outline: (0..8).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 8] }).collect(), ..Default::default() };
        b.options.get_or_insert_with(BoardOptions::default).splits.push(SplitLine { id: Id(1), a: pt(mm(20), 0), b: pt(mm(20), mm(10)) });
        let cut = regions(&b);
        assert_eq!(cut.len(), 2);
        assert!(cut.iter().any(|r| (ring_area(r).abs() - (mm(20) * mm(10)) as f64).abs() < 1.0));
    }

    #[test]
    fn split_lines_cut_the_shape_into_regions() {
        let mut b = rect(40, 20);
        assert_eq!(regions(&b).len(), 1);
        let ring = shape(&b);
        // A line from outside to outside crosses the edge twice; one ending inside does not.
        assert_eq!(clip(&ring, pt(mm(10), mm(-5)), pt(mm(10), mm(25))), Some((pt(mm(10), mm(0)), pt(mm(10), mm(20)), 2)));
        assert_eq!(clip(&ring, pt(mm(10), mm(-5)), pt(mm(10), mm(5))), None);
        let opts = b.options.get_or_insert_with(BoardOptions::default);
        opts.splits.push(SplitLine { id: Id(1), a: pt(mm(10), mm(0)), b: pt(mm(10), mm(20)) });
        let r = regions(&b);
        assert_eq!(r.len(), 2);
        let areas: Vec<f64> = r.iter().map(|x| ring_area(x).abs()).collect();
        assert!(areas.contains(&200e12) && areas.contains(&600e12), "{areas:?}");
        // A second line across both halves makes four; a line along the edge splits nothing.
        let opts = b.options.as_mut().unwrap();
        opts.splits.push(SplitLine { id: Id(2), a: pt(mm(0), mm(10)), b: pt(mm(40), mm(10)) });
        opts.splits.push(SplitLine { id: Id(3), a: pt(0, 0), b: pt(mm(40), mm(0)) });
        let r = regions(&b);
        assert_eq!(r.len(), 4);
        let i = region_at(&r, pt(mm(30), mm(15))).unwrap();
        assert_eq!(region_name(&b, &r, i), format!("Region {}", i + 1));
        b.options.as_mut().unwrap().regions.push(crate::pcb::RegionName { at: pt(mm(25), mm(12)), name: "Flex".into() });
        assert_eq!(region_name(&b, &r, i), "Flex");
        assert!(contains(&r[i], label_point(&r[i])));
    }
}
