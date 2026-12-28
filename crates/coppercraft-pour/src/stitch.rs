//! Joins what the tiles of a pour make of it. The shapes of two tiles never overlap: they only meet
//! on the line between them, where the edges of one run back along those of the other. So those
//! cancel out, and what is left goes on from tile to tile.

use crate::geo::{Contour, Ip};
use coppercraft_model::geom::Coord;
use std::collections::{BTreeMap, HashMap};

/// A line between tiles: whether it is upright, and where.
pub type Line = (bool, Coord);

/// A part of an outline from one place on a seam to another.
struct Part {
    points: Vec<Ip>,
    to: Ip,
}

/// The outlines of all `rings` together, which have the copper on their left. `seam` tells the line
/// between tiles that an edge runs on. None if they do not fit together.
pub fn stitch(rings: &[Contour], seam: impl Fn(Ip, Ip) -> Option<Line>) -> Option<Vec<Contour>> {
    let mut lines: BTreeMap<Line, Vec<(Coord, i32)>> = BTreeMap::new();
    let mut parts: Vec<Part> = vec![];
    let mut out: Vec<Contour> = vec![];
    for c in rings {
        let n = c.len();
        let on: Vec<Option<Line>> = (0..n).map(|i| seam(c[i], c[(i + 1) % n])).collect();
        let Some(first) = on.iter().position(Option::is_some) else {
            out.push(c.clone());
            continue;
        };
        let mut part: Vec<Ip> = vec![];
        for i in (first..first + n).map(|i| i % n) {
            let (p, q) = (c[i], c[(i + 1) % n]);
            let Some(line) = on[i] else {
                part.push(p);
                continue;
            };
            if !part.is_empty() {
                parts.push(Part { points: std::mem::take(&mut part), to: p });
            }
            let (a, b) = if line.0 { (p.y, q.y) } else { (p.x, q.x) };
            lines.entry(line).or_default().extend([(a, 1), (b, -1)]);
        }
        if !part.is_empty() {
            parts.push(Part { points: part, to: c[first] });
        }
    }
    for ((upright, at), mut ends) in lines {
        ends.sort_unstable();
        let mut ahead = 0;
        for pair in ends.windows(2) {
            let ((from, way), (to, _)) = (pair[0], pair[1]);
            ahead += way;
            if from == to || ahead == 0 {
                continue;
            }
            let [from, to] = [from, to].map(|v| if upright { Ip::new(at, v) } else { Ip::new(v, at) });
            match ahead {
                1 => parts.push(Part { points: vec![from], to }),
                -1 => parts.push(Part { points: vec![to], to: from }),
                _ => return None,
            }
        }
    }
    let mut leave: HashMap<Ip, Vec<usize>> = HashMap::new();
    for (i, p) in parts.iter().enumerate() {
        leave.entry(p.points[0]).or_default().push(i);
    }
    let mut used = vec![false; parts.len()];
    for first in 0..parts.len() {
        if used[first] {
            continue;
        }
        let mut c: Contour = vec![];
        let mut at = first;
        while !std::mem::replace(&mut used[at], true) {
            let part = &parts[at];
            c.extend(&part.points);
            let from = part.points[part.points.len() - 1];
            // Where more than one goes on, the one furthest to the left keeps round the same copper.
            at = match &leave.get(&part.to)?[..] {
                [one] => *one,
                all => *all.iter().max_by(|a, b| {
                    let turn = |i: usize| turn(from, part.to, parts[i].points.get(1).copied().unwrap_or(parts[i].to));
                    turn(**a).total_cmp(&turn(**b))
                })?,
            };
        }
        if at != first {
            return None;
        }
        out.push(c);
    }
    Some(out)
}

/// How far the way from `a` over `b` to `c` turns left, straight back being the furthest right.
fn turn(a: Ip, b: Ip, c: Ip) -> f64 {
    let ((x, y), (u, v)) = (((b.x - a.x) as f64, (b.y - a.y) as f64), ((c.x - b.x) as f64, (c.y - b.y) as f64));
    let (cross, dot) = (x * v - y * u, x * u + y * v);
    if cross == 0.0 && dot < 0.0 { -std::f64::consts::PI } else { cross.atan2(dot) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo;
    use i_overlay::core::{fill_rule::FillRule::NonZero, overlay_rule::OverlayRule};

    fn ring(points: &[(i64, i64)]) -> Contour {
        points.iter().map(|(x, y)| Ip::new(*x, *y)).collect()
    }

    /// The seams are at x = 100 and y = 100.
    fn seam(p: Ip, q: Ip) -> Option<Line> {
        if p.x == q.x && p.x == 100 { Some((true, 100)) } else { (p.y == q.y && p.y == 100).then_some((false, 100)) }
    }

    #[test]
    fn tiles_join_as_their_union() {
        // A ring round where four tiles meet, one of them split where another's edge goes on.
        let four = [
            ring(&[(0, 0), (100, 0), (100, 50), (50, 50), (50, 100), (0, 100)]),
            ring(&[(100, 0), (200, 0), (200, 100), (150, 100), (150, 50), (100, 50)]),
            ring(&[(150, 100), (200, 100), (200, 200), (100, 200), (100, 150), (150, 150)]),
            ring(&[(0, 100), (50, 100), (50, 150), (100, 150), (100, 170), (0, 170)]),
            ring(&[(20, 170), (100, 170), (100, 200), (20, 200)]),
        ];
        // Two that meet in one point only, and one that a nanometre keeps from lining up.
        let corner = [ring(&[(0, 0), (100, 0), (100, 100), (0, 100)]), ring(&[(100, 100), (200, 100), (200, 200), (100, 200)])];
        let off = [ring(&[(0, 0), (100, 0), (100, 61), (0, 60)]), ring(&[(100, 1), (200, 0), (200, 60), (100, 60)])];
        for (rings, outlines) in [(&four[..4], 2), (&corner[..], 2), (&off[..], 1)] {
            let got = stitch(rings, seam).unwrap();
            assert_eq!(got.len(), outlines);
            let rest = geo::combine(&got, rings, OverlayRule::Xor, NonZero);
            assert!(rest.is_empty(), "{rest:?}");
        }
    }
}
