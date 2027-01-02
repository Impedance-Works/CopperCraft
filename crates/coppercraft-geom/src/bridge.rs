//! Copper with holes as the one ring that fab and board files store.

use crate::{Coord, Point, Polygon, pt, ring_area};

/// `poly` as one contour: each hole is joined to the outline by a cut-in, a bridge drawn out and
/// back along the same line (Gerber regions and KiCad's filled polygons allow these). The outline runs counter-clockwise and
/// the holes clockwise, so the bridged contour stays simple. Holes processed right to left, each
/// bridged along a ray to the right from its rightmost point to the nearest edge already in the
/// contour, which no unprocessed hole can lie across. Holes that find no edge (outside the
/// outline: bad input) come back separately.
pub fn bridged(poly: &Polygon) -> (Vec<Point>, Vec<Vec<Point>>) {
    fn ring(r: &[Point], ccw: bool) -> Vec<Point> {
        let mut r: Vec<Point> = r.to_vec();
        r.dedup();
        if r.len() > 1 && r.first() == r.last() {
            r.pop();
        }
        if (ring_area(&r) > 0.0) != ccw {
            r.reverse();
        }
        r
    }
    let out = ring(&poly.outline, true);
    let mut holes: Vec<Vec<Point>> = poly.holes.iter().map(|h| ring(h, false)).filter(|h| h.len() >= 3).collect();
    let right = |h: &Vec<Point>| (0..h.len()).max_by_key(|&i| (h[i].x, h[i].y)).unwrap_or(0);
    holes.sort_by_key(|h| std::cmp::Reverse(h[right(h)].x));
    let mut left = vec![];
    let mut out = Chain::new(out, &holes);
    for h in holes {
        let m = right(&h);
        let mp = h[m];
        let Some((x, i)) = out.right_of(mp) else {
            left.push(h);
            continue;
        };
        let at = pt(x, mp.y);
        let mut bridge: Vec<Point> = [at].into_iter().chain(h[m..].iter().chain(&h[..m]).copied()).chain([mp, at]).collect();
        let (a, next) = out.points[i];
        let b = out.points[next].0;
        if bridge.first() == Some(&a) {
            bridge.remove(0);
        }
        if bridge.last() == Some(&b) {
            bridge.pop();
        }
        bridge.dedup();
        out.insert(i, bridge.into_iter());
    }
    (out.points(), left)
}

/// `num / den` rounded to the nearest integer, ties away from zero, as `f64::round` does.
fn round_div(num: i128, den: i128) -> Coord {
    let (q, r) = (num / den, num % den);
    (if 2 * r.abs() >= den { q + r.signum() } else { q }) as Coord
}

/// A growing contour that finds the edges level with a point without looking at them all: a pour
/// can have thousands of holes, and a hundred thousand edges once they are joined.
struct Chain {
    /// Each point with the number of the one after it. An edge goes by the number of its start.
    points: Vec<(Point, usize)>,
    /// The edges that reach into each band of heights, from `low` up.
    bands: Vec<Vec<usize>>,
    low: Coord,
    height: Coord,
}

impl Chain {
    fn new(outline: Vec<Point>, holes: &[Vec<Point>]) -> Chain {
        let ys = || outline.iter().map(|p| p.y);
        let (low, high) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
        let bands = ((outline.len() + holes.iter().map(Vec::len).sum::<usize>()) / 8).clamp(1, 4096);
        let n = outline.len();
        let mut c = Chain { points: outline.into_iter().enumerate().map(|(i, p)| (p, (i + 1) % n)).collect(), bands: vec![vec![]; bands], low, height: (high - low) / bands as Coord + 1 };
        (0..n).for_each(|i| c.index(i));
        c
    }

    fn band(&self, y: Coord) -> usize {
        ((y - self.low) / self.height).clamp(0, self.bands.len() as Coord - 1) as usize
    }

    fn index(&mut self, i: usize) {
        let (a, next) = self.points[i];
        let (a, b) = (self.band(a.y), self.band(self.points[next].0.y));
        self.bands[a.min(b)..=a.max(b)].iter_mut().for_each(|e| e.push(i));
    }

    /// Where the ray to the right from `p` first crosses an edge, and which edge. A horizontal
    /// edge along the ray counts from its nearest point, so a bridge joins an earlier bridge
    /// instead of running along it.
    fn right_of(&self, p: Point) -> Option<(Coord, usize)> {
        let mut best: Option<(i128, i128, usize)> = None;
        for &i in &self.bands[self.band(p.y)] {
            let (a, next) = self.points[i];
            let b = self.points[next].0;
            let (num, den) = if a.y == b.y {
                if a.y != p.y {
                    continue;
                }
                let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
                if hi < p.x {
                    continue;
                }
                (lo.max(p.x) as i128, 1)
            } else {
                if p.y < a.y.min(b.y) || p.y > a.y.max(b.y) {
                    continue;
                }
                let dy = b.y as i128 - a.y as i128;
                let num = a.x as i128 * dy + (p.y as i128 - a.y as i128) * (b.x as i128 - a.x as i128);
                let (num, den) = if dy > 0 { (num, dy) } else { (-num, -dy) };
                if num < p.x as i128 * den {
                    continue;
                }
                (num, den)
            };
            if best.is_none_or(|(bn, bd, _)| num * bd < bn * den) {
                best = Some((num, den, i));
            }
        }
        best.map(|(num, den, i)| (round_div(num, den).max(p.x), i))
    }

    /// Puts points in the middle of edge `i`.
    fn insert(&mut self, i: usize, new: impl Iterator<Item = Point>) {
        let (from, after) = (self.points.len(), self.points[i].1);
        self.points.extend(new.enumerate().map(|(k, p)| (p, from + k + 1)));
        let last = self.points.len() - 1;
        self.points[last].1 = after;
        self.points[i].1 = from;
        // What is left of the edge itself stays in the bands it was in.
        (from..=last).for_each(|i| self.index(i));
    }

    fn points(self) -> Vec<Point> {
        let mut at = 0;
        self.points.iter().map(|_| { let (p, next) = self.points[at]; at = next; p }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: Coord, y: Coord, w: Coord, h: Coord) -> Vec<Point> {
        vec![pt(x, y), pt(x + w, y), pt(x + w, y + h), pt(x, y + h)]
    }

    fn overlap(a: [Point; 2], b: [Point; 2]) -> bool {
        let turn = |p: Point, q: Point, r: Point| (q - p).cross(r - p);
        if turn(a[0], a[1], b[0]) != 0 || turn(a[0], a[1], b[1]) != 0 {
            return false;
        }
        let along_x = a[0].x != a[1].x;
        let (a0, a1) = if along_x { (a[0].x.min(a[1].x), a[0].x.max(a[1].x)) } else { (a[0].y.min(a[1].y), a[0].y.max(a[1].y)) };
        let (b0, b1) = if along_x { (b[0].x.min(b[1].x), b[0].x.max(b[1].x)) } else { (b[0].y.min(b[1].y), b[0].y.max(b[1].y)) };
        a0.max(b0) < a1.min(b1)
    }

    #[test]
    fn a_bridge_joins_another_holes_vertex_instead_of_crossing_it() {
        let poly = Polygon { outline: square(0, 0, 100, 100), holes: vec![square(20, 20, 10, 10), vec![pt(70, 20), pt(60, 30), pt(50, 20), pt(60, 10)]] };
        let (ring, left) = bridged(&poly);
        assert!(left.is_empty());
        assert_eq!(ring_area(&ring).abs(), 100.0 * 100.0 - 100.0 - 200.0);
        let touch = |a: Point, b: Point| (0..ring.len()).any(|i| (ring[i] == a && ring[(i + 1) % ring.len()] == b) || (ring[i] == b && ring[(i + 1) % ring.len()] == a));
        assert!(touch(pt(60, 30), pt(30, 30)), "the bridge must join the diamond at its top vertex, not cross it: {ring:?}");
    }

    #[test]
    fn aligned_holes_join_without_overlapping_bridges() {
        let poly = Polygon { outline: square(0, 0, 100, 100), holes: vec![square(10, 10, 20, 20), square(50, 10, 20, 20)] };
        let (ring, left) = bridged(&poly);
        assert!(left.is_empty());
        assert_eq!(ring_area(&ring).abs(), 100.0 * 100.0 - 2.0 * 20.0 * 20.0);
        let edges: Vec<_> = (0..ring.len()).map(|i| [ring[i], ring[(i + 1) % ring.len()]]).collect();
        for i in 0..edges.len() {
            for j in i + 1..edges.len() {
                let (a, b) = (edges[i], edges[j]);
                if a[0] == b[1] && a[1] == b[0] {
                    continue;
                }
                assert!(!overlap(a, b), "edges {i} {a:?} and {j} {b:?} overlap");
            }
        }
    }
}
