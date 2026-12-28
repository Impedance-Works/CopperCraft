//! Copper with holes as the one ring KiCad stores.

use coppercraft_model::geom::{Point, Polygon, Rect};

/// A stretch of the ring and the box around it. A plane has thousands of holes and its ring grows with each of them,
/// so only the stretches near a hole are searched for its slit.
struct Run {
    around: Rect,
    points: Vec<Point>,
}

fn around(points: &[Point]) -> Rect {
    let mut r = Rect::EMPTY;
    points.iter().for_each(|&p| r.add(p));
    r
}

fn runs(points: &[Point]) -> impl Iterator<Item = Run> {
    points.chunks(64).map(|c| Run { around: around(c), points: c.to_vec() })
}

fn squared(dx: i64, dy: i64) -> i128 {
    dx as i128 * dx as i128 + dy as i128 * dy as i128
}

/// The squared distance between two boxes: nothing in them is nearer.
fn apart(a: &Rect, b: &Rect) -> i128 {
    squared((a.min.x - b.max.x).max(b.min.x - a.max.x).max(0), (a.min.y - b.max.y).max(b.min.y - a.max.y).max(0))
}

/// The first nearest pair of `ring` and `hole`: its squared distance and both indexes.
fn nearest(ring: &[Point], hole: &[Point]) -> (i128, usize, usize) {
    let mut best = (i128::MAX, 0, 0);
    for (i, o) in ring.iter().enumerate() {
        for (j, h) in hole.iter().enumerate() {
            let d = squared(o.x - h.x, o.y - h.y);
            if d < best.0 {
                best = (d, i, j);
            }
        }
    }
    best
}

/// Whether a ring runs counter-clockwise.
fn left_round(ring: &[Point]) -> bool {
    let next = ring.iter().cycle().skip(1);
    ring.iter().zip(next).map(|(a, b)| a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128).sum::<i128>() > 0
}

/// One KiCad filled polygon from a fill piece: holes are joined to the outline by a zero-width
/// slit (the form KiCad itself stores), through the nearest pair of vertices. A hole runs the
/// other way round than the outline, or it would be filled in.
pub fn bridged(poly: &Polygon) -> Vec<Point> {
    let mut ring: Vec<Run> = runs(&poly.outline).collect();
    let outer = left_round(&poly.outline);
    for hole in poly.holes.iter().filter(|h| h.len() >= 3) {
        let turned: Vec<Point>;
        let hole = if left_round(hole) == outer { turned = hole.iter().rev().copied().collect(); &turned } else { hole };
        let here = around(hole);
        let Some(close) = ring.iter().min_by_key(|r| apart(&r.around, &here)) else { break };
        // The nearest pair is no further than this one. Of pairs as near, the first on the ring is used.
        let mut best = (nearest(&close.points, hole).0 + 1, 0, 0, 0);
        for (r, run) in ring.iter().enumerate() {
            if apart(&run.around, &here) < best.0 {
                let (d, i, j) = nearest(&run.points, hole);
                if d < best.0 {
                    best = (d, r, i, j);
                }
            }
        }
        let (_, r, i, j) = best;
        let all_round: Vec<Point> = (0..=hole.len()).map(|k| hole[(j + k) % hole.len()]).collect();
        let points = std::mem::take(&mut ring[r].points);
        ring.splice(r..=r, runs(&points[..=i]).chain(runs(&all_round)).chain(runs(&points[i..])));
    }
    ring.into_iter().flat_map(|r| r.points).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    /// The same by looking at every pair.
    fn plainly(poly: &Polygon) -> Vec<Point> {
        let mut ring = poly.outline.clone();
        for hole in poly.holes.iter().filter(|h| h.len() >= 3) {
            let (_, i, j) = nearest(&ring, hole);
            let slit: Vec<Point> = (0..=hole.len()).map(|k| hole[(j + k) % hole.len()]).chain([ring[i]]).collect();
            ring.splice(i + 1..i + 1, slit);
        }
        ring
    }

    #[test]
    fn the_nearest_vertices_are_found_without_looking_at_them_all() {
        // Holes on a grid are as near to one neighbour as to the next; every fifth is off it.
        let hole = |k: i64| {
            let (x, y) = (1000 * (k % 20) + 500 + 37 * i64::from(k % 5 == 0), 1000 * (k / 20) + 500);
            [(300, 0), (200, -200), (0, -300), (-200, -200), (-300, 0), (-200, 200), (0, 300), (200, 200)].map(|(dx, dy)| pt(x + dx, y + dy)).to_vec()
        };
        let mut outline: Vec<Point> = (0..200).map(|k| pt(100 * k, 0)).collect();
        outline.extend([pt(20_000, 0), pt(20_000, 15_000), pt(0, 15_000)]);
        let mut poly = Polygon { outline, holes: (0..300).map(|k| hole(k * 7 % 300)).collect() };
        poly.holes.push(vec![pt(1, 1), pt(2, 2)]); // not a hole
        let ring = bridged(&poly);
        assert_eq!(ring.len(), 203 + 300 * 10);
        assert_eq!(ring, plainly(&poly));
        assert!(bridged(&Polygon { outline: vec![], holes: vec![hole(0)] }).is_empty());
    }

    #[test]
    fn a_hole_is_cut_out_whichever_way_it_runs() {
        let square = |a: i64, b: i64| vec![pt(a, a), pt(b, a), pt(b, b), pt(a, b)];
        let mut poly = Polygon { outline: square(0, 5000), holes: vec![square(1000, 2000)] };
        for _ in 0..2 {
            assert_eq!(Polygon::new(bridged(&poly)).area().abs(), 24e6);
            poly.holes[0].reverse();
        }
    }
}
