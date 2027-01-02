//! The two tracks of a pair from its centreline: offset to each side at half the pitch, with mitred
//! or concentric corners, so the gap is the same through every corner.

use crate::pair::offset;
use crate::search::Piece;
use crate::shove::closest;
use coppercraft_geom::{Arc, Coord, Point, pt};

/// Two nanometres over half the pitch, so rounding never brings the tracks inside the gap.
pub(crate) fn half_pitch(width: Coord, gap: Coord) -> f64 {
    (width + gap) as f64 / 2.0 + 2.0
}

/// The unit vector from `a` to `b`.
pub(crate) fn unit(a: Point, b: Point) -> (f64, f64) {
    let v = b - a;
    let l = v.length().max(1.0);
    (v.x as f64 / l, v.y as f64 / l)
}

pub(crate) fn along(p: Point, d: (f64, f64), t: f64) -> Point {
    pt(p.x + (d.0 * t).round() as Coord, p.y + (d.1 * t).round() as Coord)
}

fn dot(a: (f64, f64), b: (f64, f64)) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

/// The cosine of the sharpest turn: a right angle, with room for points rounded to nanometres.
pub(crate) const SQUARE: f64 = -0.02;

/// No turn past a right angle: an acute corner traps acid, and the outside track runs far beyond it.
pub(crate) fn turns(path: &[Point]) -> bool {
    path.windows(3).all(|w| dot(unit(w[0], w[1]), unit(w[1], w[2])) > SQUARE)
}

/// A track of this `width` a person would draw: no sharp corner, also not one made of two bends with
/// a short piece between them, and no piece that runs back on top of another.
pub(crate) fn clean(path: &[Point], width: Coord) -> bool {
    let segs: Vec<_> = path.windows(2).map(|w| (w[0], w[1], unit(w[0], w[1]))).collect();
    let near = |a: Point, b: Point, c: Point, d: Point| [(a, c, d), (b, c, d), (c, a, b), (d, a, b)].into_iter().any(|(p, x, y)| closest(p, x, y).distance(p) < width as f64);
    turns(path) && segs.iter().enumerate().all(|(i, a)| segs[i + 1..].iter().all(|b| dot(a.2, b.2) > -0.7 || !near(a.0, a.1, b.0, b.1)))
}

/// The first small step to one side in a track that goes on as before, how far it moves: no more
/// than `width`. One right at the start, on the pad, is not seen.
pub(crate) fn step(path: &[Point], width: Coord) -> Option<Point> {
    path.windows(4).find(|w| w[1].distance(w[2]) < width as f64 && dot(unit(w[0], w[1]), unit(w[2], w[3])) > 0.99).map(|w| w[2] - w[1])
}

/// How far a track goes back on itself, left and right and up and down: what it moves one way that
/// it has to move the other way again.
pub(crate) fn detour(path: &[Point]) -> f64 {
    let Some((a, b)) = path.first().zip(path.last()) else { return 0.0 };
    let all: Coord = path.windows(2).map(|w| (w[1].x - w[0].x).abs() + (w[1].y - w[0].y).abs()).sum();
    (all - (b.x - a.x).abs() - (b.y - a.y).abs()) as f64
}

/// A centreline moved sideways by `s` (positive: left). None when a segment is too short for its
/// corners, so that a track would fold back on itself.
pub(crate) fn beside(centre: &[Point], s: f64) -> Option<Vec<Point>> {
    if centre.len() < 2 || !turns(centre) {
        return None;
    }
    let out = offset(centre, s);
    let same = |a: Point, b: Point, c: Point, d: Point| a == b || (b - a).dot(d - c) > 0;
    let (n, m) = (centre.len(), out.len());
    let ends = same(out[0], out[1], centre[0], centre[1]) && same(out[m - 2], out[m - 1], centre[n - 2], centre[n - 1]);
    let all = m != n || (1..m).all(|i| same(out[i - 1], out[i], centre[i - 1], centre[i]));
    // On the inside a short piece between two bends goes, and what is left may be sharp.
    (ends && all && turns(&out)).then_some(out)
}

/// A centreline with arcs moved sideways by `s` (positive: left): its arcs stay concentric.
pub(crate) fn beside_arcs(centre: &[Piece], s: f64) -> Vec<Piece> {
    let moved: Vec<Option<Arc>> = centre
        .iter()
        .map(|p| match p {
            Piece::Arc(a) => Some(Arc { radius: a.radius - (s * a.sweep.signum()).round() as Coord, ..*a }),
            Piece::Line(..) => None,
        })
        .collect();
    let dir = |p: &Piece| match p {
        Piece::Line(a, b) => Some(unit(*a, *b)),
        Piece::Arc(_) => None,
    };
    let corner = |p: Point, before: Option<(f64, f64)>, after: Option<(f64, f64)>| {
        let (a, b) = (before.or(after).unwrap_or((1.0, 0.0)), after.or(before).unwrap_or((1.0, 0.0)));
        let k = (1.0 + dot(a, b)).max(0.2);
        along(p, (-(a.1 + b.1) / k, (a.0 + b.0) / k), s)
    };
    (0..centre.len())
        .map(|i| match (&centre[i], moved[i]) {
            (_, Some(arc)) => Piece::Arc(arc),
            (Piece::Line(a, b), None) => {
                let here = dir(&centre[i]);
                let before = i.checked_sub(1);
                let start = match before.and_then(|j| moved[j]) {
                    Some(arc) => arc.end_point(),
                    None => corner(*a, before.and_then(|j| dir(&centre[j])), here),
                };
                let end = match moved.get(i + 1).copied().flatten() {
                    Some(arc) => arc.start_point(),
                    None => corner(*b, here, centre.get(i + 1).and_then(dir)),
                };
                Piece::Line(start, end)
            }
            (Piece::Arc(a), None) => Piece::Arc(*a),
        })
        .collect()
}

/// Straight pieces along a path.
pub(crate) fn lines(path: &[Point]) -> Vec<Piece> {
    path.windows(2).filter(|w| w[0] != w[1]).map(|w| Piece::Line(w[0], w[1])).collect()
}

/// A piece as straight lines.
pub(crate) fn flat(p: &Piece) -> Vec<Point> {
    match p {
        Piece::Line(a, b) => vec![*a, *b],
        Piece::Arc(a) => a.flatten(1000),
    }
}
