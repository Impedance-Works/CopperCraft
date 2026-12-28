//! What a board may hold that KiCad's design check calls broken, put right on the way out.

use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, Layer, Pad};
use std::collections::{HashMap, HashSet};

/// How close two ends are to be the same corner, and how short an edge is to be no edge.
const SAME: Coord = 1_000;

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= SAME && (a.y - b.y).abs() <= SAME
}

/// The two ends of a line or arc drawn on a courtyard layer; none for a full circle.
fn courtyard_ends(kind: &Kind) -> Option<(Layer, [Point; 2])> {
    let (layer, ends) = match kind {
        Kind::Track { layer, a, b, .. } => (*layer, [*a, *b]),
        Kind::Arc { layer, arc, .. } if !arc.is_circle() => (*layer, [arc.start_point(), arc.end_point()]),
        _ => return None,
    };
    matches!(layer, Layer::COURTYARD | Layer::BOTTOM_COURTYARD).then_some((layer, ends))
}

/// The lines and arcs (by index) on a courtyard layer that are no part of a closed loop, such as
/// a crosshair at the part's centre. KiCad calls a courtyard with any of them malformed.
pub(crate) fn open_courtyard(items: &[Item]) -> HashSet<usize> {
    let mut left: Vec<_> = items.iter().enumerate().filter_map(|(i, it)| courtyard_ends(&it.kind).map(|e| (i, e))).collect();
    let mut open = HashSet::new();
    loop {
        // An end nothing else meets, or a line too short to be a side.
        let loose = |&(i, (layer, [a, b])): &(usize, (Layer, [Point; 2]))| {
            let met = |p: Point| left.iter().any(|&(k, (l, ends))| k != i && l == layer && ends.iter().any(|&e| near(e, p)));
            near(a, b) || !met(a) || !met(b)
        };
        let found: HashSet<usize> = left.iter().filter(|x| loose(x)).map(|x| x.0).collect();
        if found.is_empty() {
            return open;
        }
        left.retain(|x| !found.contains(&x.0));
        open.extend(found);
    }
}

/// `edges` without the pieces too short to cut, their neighbours joined across the gap.
pub(crate) fn joined_edges(edges: &[Edge]) -> Vec<Edge> {
    let ends = |e: &Edge| match e {
        Edge::Line { a, b } => [*a, *b],
        Edge::Arc { arc } => [arc.start_point(), arc.end_point()],
    };
    let tiny = |e: &&Edge| {
        let [a, b] = ends(e);
        near(a, b) && !matches!(e, Edge::Arc { arc } if arc.sweep.abs() > 180.0)
    };
    let gone: Vec<[Point; 2]> = edges.iter().filter(tiny).map(ends).collect();
    // Where a left-out piece's far end has moved to: the start of its run.
    let moved = |mut p: Point| {
        for _ in &gone {
            match gone.iter().find(|[a, b]| *b == p && a != b) {
                Some([a, _]) => p = *a,
                None => break,
            }
        }
        p
    };
    edges
        .iter()
        .filter(|e| !tiny(e))
        .map(|e| match e {
            Edge::Line { a, b } => Edge::Line { a: moved(*a), b: moved(*b) },
            arc => arc.clone(),
        })
        .collect()
}

/// Whether `pad`'s paste margin takes the whole opening away, which KiCad wants said by leaving
/// the pad off the paste layer.
pub(crate) fn no_paste(pad: &Pad) -> bool {
    pad.expansion.paste.is_some_and(|m| m.saturating_mul(-2) >= pad.size.x.min(pad.size.y) && pad.size.x.min(pad.size.y) > 0)
}

/// How far a worked-out arc end may be from the point it was drawn to.
const ROUNDING: Coord = 100;

/// The points a board's tracks, vias and pads are at, for arc ends to be moved onto: KiCad joins
/// an arc only where the ends are the very same point.
#[derive(Default)]
pub(crate) struct Corners(HashMap<(Coord, Coord), Vec<Point>>);

impl Corners {
    pub(crate) fn of(b: &Board) -> Corners {
        let mut out = Corners::default();
        for it in &b.items {
            match &it.kind {
                Kind::Track { a, b, .. } => [*a, *b].into_iter().for_each(|p| out.add(p)),
                Kind::Via(v) => out.add(v.at),
                Kind::Pad(p) => out.add(p.at),
                _ => {}
            }
        }
        for c in &b.components {
            let place = c.placement.xf();
            for it in &c.footprint.items {
                if let Kind::Pad(p) = &it.kind {
                    out.add(place.apply(p.at));
                }
            }
        }
        out
    }

    fn cell(p: Point) -> (Coord, Coord) {
        (p.x.div_euclid(ROUNDING), p.y.div_euclid(ROUNDING))
    }

    fn add(&mut self, p: Point) {
        self.0.entry(Corners::cell(p)).or_default().push(p);
    }

    /// The arc's two ends, each on a point within rounding of it where there is one. A later arc
    /// joins to these. An arc too short to tell its ends apart is left as it is.
    pub(crate) fn ends(&mut self, a: Point, b: Point) -> [Point; 2] {
        let close = |p: Point, q: Point, by: Coord| (p.x - q.x).abs() <= by && (p.y - q.y).abs() <= by;
        if close(a, b, 2 * ROUNDING) {
            return [a, b];
        }
        [a, b].map(|p| {
            let (x, y) = Corners::cell(p);
            let around = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, y + j)));
            // The nearest: the point itself where it is one already, not a neighbour's few nanometres off.
            let near = around.filter_map(|c| self.0.get(&c)).flatten().filter(|q| close(p, **q, ROUNDING));
            let found = near.min_by_key(|q| (q.x - p.x).abs() + (q.y - p.y).abs()).copied();
            found.unwrap_or_else(|| {
                self.add(p);
                p
            })
        })
    }
}
