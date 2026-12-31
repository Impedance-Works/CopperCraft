//! One corner or edge of a closed ring changed: the board outline, a pour, a region, a cutout. The
//! commands and the window's drag share it, so what a drag shows is what its command makes. Pure
//! geometry: nothing here edits.

use crate::commands::board::segments_meet;
use coppercraft_model::geom::{Coord, Point, distance_to_segment, pt, ring_area};
use coppercraft_model::outline::near;

/// What to do. Edge `n` runs from corner `n` to the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Move { corner: usize, to: Point },
    /// Out of the shape by this much, or into it when negative.
    Slide { edge: usize, by: Coord },
    /// Sideways until its line runs through a point.
    SlideTo { edge: usize, to: Point },
    /// A new corner on the edge.
    Split { edge: usize, to: Point },
    Delete { corner: usize },
}

/// The ring after a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reshaped {
    pub ring: Vec<Point>,
    /// The edges that are not as they were.
    changed: Vec<usize>,
    /// The edge that slid, as it is now, or the moved corner twice.
    pub held: [Point; 2],
}

/// Fewer corners than this enclose nothing.
const FEWEST: usize = 3;
/// An edge beside one that turns this little from it (as a sine) cannot stretch to follow it.
const LEVEL: f64 = 0.087;
/// This many pieces of like length, each turning less than [`TURN`] degrees, are an arc.
const PIECES: usize = 3;
const TURN: f64 = 20.0;

/// The way out of `ring` across `edge`, one long. None when both its ends are one point.
pub fn outward(ring: &[Point], edge: usize) -> Option<(f64, f64)> {
    let d = *ring.get((edge + 1) % ring.len().max(1))? - *ring.get(edge)?;
    let (len, side) = (d.length(), ring_area(ring).signum());
    (len > 0.0).then(|| (d.y as f64 / len * side, -d.x as f64 / len * side))
}

/// Whether the piece `b` carries on the arc that `a` is a piece of.
fn bends(a: Point, b: Point) -> bool {
    let (la, lb) = (a.length(), b.length());
    let turn = (a.cross(b) as f64).atan2(a.dot(b) as f64).to_degrees().abs();
    la > 0.0 && lb > 0.0 && turn > 0.01 && turn < TURN && (0.5..=2.0).contains(&(la / lb))
}

/// How one end of a sliding edge follows it.
struct End {
    /// The corners from this end on that move, all by `by`. None: the end stays, and a new corner
    /// `by` from it starts the edge.
    moves: Option<usize>,
    by: Point,
}

/// How the end `at(0)` of an edge follows when that slides `d` along `n`. `at` counts on from
/// there, away from the edge, to its other end. `arcs`: an arc beside it moves along whole.
fn follow(at: &dyn Fn(usize) -> Point, len: usize, n: (f64, f64), d: f64, arcs: bool) -> Result<End, String> {
    let step = |k: usize| at(k + 1) - at(k);
    // Corners on one point go together.
    let mut last = 0;
    while last + 2 < len && at(last + 1) == at(0) {
        last += 1;
    }
    if arcs {
        let run = (last..len.saturating_sub(2)).take_while(|k| bends(step(*k), step(k + 1))).count() + 1;
        if run >= PIECES && last + run + 1 < len {
            last += run;
        }
    }
    let beside = step(last);
    let long = beside.length().max(1.0);
    let across = (beside.x as f64 * n.0 + beside.y as f64 * n.1) / long;
    let by = |x: f64, y: f64| pt(x.round() as Coord, y.round() as Coord);
    if across.abs() < LEVEL {
        return Ok(End { moves: None, by: by(n.0 * d, n.1 * d) });
    }
    let t = d / across;
    if t >= long - 0.5 {
        return Err("there would be nothing left of the edge beside it; slide it less far".into());
    }
    Ok(End { moves: Some(last + 1), by: by(beside.x as f64 / long * t, beside.y as f64 / long * t) })
}

fn slide(ring: &[Point], edge: usize, by: impl FnOnce((f64, f64)) -> f64) -> Result<Reshaped, String> {
    let len = ring.len();
    let n = outward(ring, edge).ok_or_else(|| format!("edge {edge} has no length; delete corner {edge} instead"))?;
    let d = by(n);
    let (on, back) = (|k: usize| (edge + 1 + k) % len, |k: usize| (edge + len - k) % len);
    let ends = |arcs| Ok::<_, String>((follow(&|k| ring[on(k)], len, n, d, arcs)?, follow(&|k| ring[back(k)], len, n, d, arcs)?));
    let mut e = ends(true)?;
    // Arcs all the way round leave nothing to stretch: only the edge's own ends move.
    if e.0.moves.unwrap_or(0) + e.1.moves.unwrap_or(0) >= len {
        e = ends(false)?;
    }
    let (mut new, mut moved) = (ring.to_vec(), vec![false; len]);
    let far = (0..e.0.moves.unwrap_or(0)).map(|k| (on(k), e.0.by));
    for (i, by) in far.chain((0..e.1.moves.unwrap_or(0)).map(|k| (back(k), e.1.by))) {
        (new[i], moved[i]) = (ring[i] + by, true);
    }
    let (a, b) = (ring[edge] + e.1.by, ring[on(0)] + e.0.by);
    if (b - a).dot(ring[on(0)] - ring[edge]) <= 0 {
        return Err("there would be nothing left of the edge; slide it less far".into());
    }
    // New corners go in after the edge's first: the far one first, so the near one ends up before it.
    for (end, at) in [(&e.0, b), (&e.1, a)] {
        if end.moves.is_none() && end.by != Point::ZERO {
            new.insert(edge + 1, at);
            moved.insert(edge + 1, true);
        }
    }
    let count = new.len();
    let changed = (0..count).filter(|i| moved[*i] || moved[(i + 1) % count]).collect();
    Ok(Reshaped { ring: new, changed, held: [a, b] })
}

/// `ring` with `change` made, or why it cannot be. Look at [`Reshaped::uncrossed`] before using it.
pub fn reshape(ring: &[Point], change: Change) -> Result<Reshaped, String> {
    let n = ring.len();
    let (Change::Move { corner: i, .. } | Change::Slide { edge: i, .. } | Change::SlideTo { edge: i, .. } | Change::Split { edge: i, .. } | Change::Delete { corner: i }) = change;
    if i >= n {
        return Err(format!("the shape has corners 0 to {}, not {i}", n.saturating_sub(1)));
    }
    let (prev, next) = ((i + n - 1) % n, (i + 1) % n);
    let free = |to: Point, near: [usize; 2]| match near.iter().find(|k| ring[**k] == to) {
        Some(k) => Err(format!("corner {k} is there already; put it somewhere else, or delete one of the two")),
        None => Ok(()),
    };
    let mut new = ring.to_vec();
    let out = match change {
        Change::Move { to, .. } => {
            free(to, [prev, next])?;
            new[i] = to;
            Reshaped { ring: new, changed: vec![prev, i], held: [to; 2] }
        }
        Change::Slide { by, .. } => slide(ring, i, |_| by as f64)?,
        Change::SlideTo { to, .. } => slide(ring, i, |n| (to - ring[i]).x as f64 * n.0 + (to - ring[i]).y as f64 * n.1)?,
        Change::Split { to, .. } => {
            free(to, [i, next])?;
            new.insert(i + 1, to);
            Reshaped { ring: new, changed: vec![i, i + 1], held: [to; 2] }
        }
        Change::Delete { .. } => {
            if n <= FEWEST {
                return Err("a shape needs at least three corners".into());
            }
            new.remove(i);
            Reshaped { ring: new, changed: vec![if i == 0 { n - 2 } else { i - 1 }], held: [ring[prev]; 2] }
        }
    };
    if ring_area(&out.ring).abs() < 1.0 {
        return Err("that leaves the shape with no area; move it somewhere else".into());
    }
    Ok(out)
}

impl Reshaped {
    /// Refuse a changed edge that crosses another. `curved`: edges that are really arcs, which this
    /// ring does not follow.
    pub fn uncrossed(self, curved: &dyn Fn(usize) -> bool) -> Result<Reshaped, String> {
        let n = self.ring.len();
        let side = |i: usize| (self.ring[i], self.ring[(i + 1) % n]);
        for &i in self.changed.iter().filter(|i| !curved(**i)) {
            let (a, b) = side(i);
            for j in (0..n).filter(|j| *j != i && (i + 1) % n != *j && (j + 1) % n != i && !curved(*j)) {
                let (c, d) = side(j);
                if segments_meet(a, b, c, d) {
                    return Err(format!("that makes edges {} and {} cross; move it somewhere else", i.min(j), i.max(j)));
                }
            }
        }
        Ok(self)
    }

    /// Refuse a changed edge that meets one of the shape's `holes`, or leaves one outside.
    pub fn clear_of(self, holes: &[Vec<Point>]) -> Result<Reshaped, String> {
        let n = self.ring.len();
        let meets = |h: &[Point]| self.changed.iter().any(|&i| (0..h.len()).any(|k| segments_meet(self.ring[i], self.ring[(i + 1) % n], h[k], h[(k + 1) % h.len()])));
        if holes.iter().any(|h| meets(h) || h.first().is_some_and(|p| !near(&self.ring, *p, 1))) {
            return Err("that cuts into a hole in the shape; keep the hole inside it".into());
        }
        Ok(self)
    }

    /// The ends of the edges that changed.
    pub fn moved(&self) -> impl Iterator<Item = Point> {
        self.changed.iter().flat_map(|i| [self.ring[*i], self.ring[(i + 1) % self.ring.len()]])
    }
}

/// The corner nearest `at`.
pub fn nearest_corner(ring: &[Point], at: Point) -> Option<usize> {
    (0..ring.len()).min_by(|x, y| ring[*x].distance(at).total_cmp(&ring[*y].distance(at)))
}

/// The edge nearest `at`.
pub fn nearest_edge(ring: &[Point], at: Point) -> Option<usize> {
    let far = |i: usize| distance_to_segment(at, ring[i], ring[(i + 1) % ring.len()]);
    (0..ring.len()).min_by(|x, y| far(*x).total_cmp(&far(*y)))
}
