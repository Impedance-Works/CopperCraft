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
        let at = pt((x.round() as Coord).max(mp.x), mp.y);
        out.insert(i, [at].into_iter().chain(h[m..].iter().chain(&h[..m]).copied()).chain([mp, at]));
    }
    (out.points(), left)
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

    /// Where the ray to the right from `p` first crosses an edge, and which edge.
    fn right_of(&self, p: Point) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for &i in &self.bands[self.band(p.y)] {
            let (a, next) = self.points[i];
            let b = self.points[next].0;
            if (a.y <= p.y) == (b.y <= p.y) {
                continue;
            }
            let x = a.x as f64 + (p.y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64;
            if x >= p.x as f64 && best.is_none_or(|(bx, _)| x < bx) {
                best = Some((x, i));
            }
        }
        best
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
