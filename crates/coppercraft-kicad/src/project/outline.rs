//! The pieces on Edge.Cuts joined into the board's outline and cutouts.

use coppercraft_model::geom::{Arc, Point, Polygon, Rect};
use coppercraft_model::pcb::Edge;
use std::collections::HashSet;

/// Ends this near meet, as KiCad takes them to.
const JOIN: i64 = 10_000;

pub(crate) fn ends(e: &Edge) -> (Point, Point) {
    match e {
        Edge::Line { a, b } => (*a, *b),
        Edge::Arc { arc } => (arc.start_point(), arc.end_point()),
    }
}

/// Two ends within KiCad's rounding of each other.
pub(crate) fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 10 && (a.y - b.y).abs() <= 10
}

/// Whether two edges are one, in either direction.
pub(crate) fn same_edge(a: &Edge, b: &Edge) -> bool {
    match (a, b) {
        (Edge::Line { a, b }, Edge::Line { a: c, b: d }) => near(*a, *c) && near(*b, *d) || near(*a, *d) && near(*b, *c),
        (Edge::Arc { arc: a }, Edge::Arc { arc: b }) => {
            let ends = near(a.start_point(), b.start_point()) && near(a.end_point(), b.end_point()) || near(a.start_point(), b.end_point()) && near(a.end_point(), b.start_point());
            // Three points are an arc. The centre worked out from them is far off for a shallow one.
            match (a.is_circle(), b.is_circle()) {
                (true, true) => near(a.centre, b.centre) && (a.radius - b.radius).abs() <= 10,
                (false, false) => ends && near(a.mid_point(), b.mid_point()),
                _ => false,
            }
        }
        _ => false,
    }
}

fn turned(e: &Edge) -> Edge {
    match *e {
        Edge::Line { a, b } => Edge::Line { a: b, b: a },
        Edge::Arc { arc } => Edge::Arc { arc: Arc { start: arc.start + arc.sweep, sweep: -arc.sweep, ..arc } },
    }
}

/// The ring a closed chain of edges draws.
pub(super) fn ring(edges: &[Edge]) -> Vec<Point> {
    let mut out: Vec<Point> = edges.iter().flat_map(|e| match e {
        Edge::Line { a, b } => vec![*a, *b],
        Edge::Arc { arc } => arc.flatten(5_000),
    }).collect();
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// Edges joined end to end: the closed loops, and the chains that stay open.
pub(super) fn chains(edges: Vec<Edge>) -> (Vec<Vec<Edge>>, Vec<Vec<Edge>>) {
    let near = |a: Point, b: Point| (a.x - b.x).abs() <= JOIN && (a.y - b.y).abs() <= JOIN;
    let (mut closed, mut open) = (vec![], vec![]);
    let mut rest: Vec<Option<Edge>> = vec![];
    for e in edges {
        let (a, b) = ends(&e);
        match e {
            Edge::Arc { arc } if arc.is_circle() => closed.push(vec![e]),
            _ if a == b => {}
            _ => rest.push(Some(e)),
        }
    }
    for i in 0..rest.len() {
        let Some(first) = rest[i].take() else { continue };
        let (start, mut end) = ends(&first);
        let mut chain = vec![first];
        while !near(start, end) || chain.len() < 2 {
            // The nearest end of all that are near enough: a short piece can have both of its own.
            let next = rest.iter().enumerate().skip(i + 1).filter_map(|(k, e)| {
                let (a, b) = ends(e.as_ref()?);
                let (flip, p) = if a.distance(end) <= b.distance(end) { (false, a) } else { (true, b) };
                near(p, end).then_some((k, flip, p.distance(end)))
            }).min_by(|a, b| a.2.total_cmp(&b.2));
            let Some((k, flip, _)) = next else { break };
            let Some(e) = rest[k].take() else { break };
            let e = if flip { turned(&e) } else { e };
            end = ends(&e).1;
            chain.push(e);
        }
        if near(start, end) && chain.len() >= 2 { closed.push(chain) } else { open.push(chain) }
    }
    (closed, open)
}

#[derive(Default)]
pub(super) struct Shape {
    pub outline: Vec<Edge>,
    pub cutouts: Vec<Vec<Edge>>,
    /// Loops of the parts `inner` that cut the board.
    pub inner: Vec<(usize, Vec<Edge>)>,
    /// Edges that close no loop.
    pub open: usize,
    /// More loops with board in them, beside the biggest or in an opening of it: the boards of a panel.
    pub apart: usize,
}

/// The board's shape from the edges drawn on it and those in its parts (each with its part).
pub(super) fn shape(board: Vec<Edge>, parts: Vec<(usize, Vec<Edge>)>) -> Shape {
    let mut loops: Vec<(Option<usize>, Vec<Edge>)> = vec![];
    let mut pool = board;
    for (part, edges) in parts {
        let (closed, open) = chains(edges);
        loops.extend(closed.into_iter().map(|l| (Some(part), l)));
        pool.extend(open.into_iter().flatten());
    }
    let (closed, open) = chains(pool);
    loops.extend(closed.into_iter().map(|l| (None, l)));
    let mut loops: Vec<(Option<usize>, Vec<Edge>, Polygon)> = loops.into_iter().map(|(p, l)| {
        let r = ring(&l);
        (p, l, Polygon::new(r))
    }).collect();
    let mut out = Shape { open: open.iter().map(Vec::len).sum(), ..Default::default() };
    loops.sort_by(|a, b| b.2.area().abs().total_cmp(&a.2.area().abs()));
    // The loops each is inside of. In an odd number of them it is an opening, and in an even number
    // board again, as KiCad reads it: a panel has its boards in an opening of its frame.
    let boxes: Vec<Rect> = loops.iter().map(|l| l.2.outline.iter().copied().collect()).collect();
    let around: Vec<Vec<usize>> = loops.iter().enumerate().map(|(i, (_, _, ring))| {
        let holds = |o: &usize| boxes[*o].intersects(&boxes[i]) && ring.outline.iter().filter(|p| loops[*o].2.contains(**p)).count() * 2 > ring.outline.len();
        (0..i).filter(holds).collect()
    }).collect();
    let hold_boards: HashSet<usize> = around.iter().filter(|a| a.len().is_multiple_of(2)).flatten().copied().collect();
    for (i, (part, edges, _)) in loops.into_iter().enumerate() {
        let opening = !around[i].len().is_multiple_of(2);
        match part {
            Some(p) if opening && !hold_boards.contains(&i) => out.inner.push((p, edges)),
            None if opening && !hold_boards.contains(&i) => out.cutouts.push(edges),
            // An opening with boards in it stays in the outline, whose loops count odd and even.
            _ => {
                out.apart += usize::from(i > 0 && !opening);
                out.outline.extend(edges);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    fn square(at: i64, side: i64) -> Vec<Edge> {
        let c = [pt(at, at), pt(at + side, at), pt(at + side, at + side), pt(at, at + side)];
        (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect()
    }

    #[test]
    fn loops_are_found_in_any_order_and_direction() {
        let mut edges = square(0, 50_000_000);
        edges.extend(square(10_000_000, 1_000_000));
        edges.swap(0, 6);
        edges[2] = turned(&edges[2]);
        edges.push(Edge::Arc { arc: Arc { centre: pt(30_000_000, 30_000_000), radius: 1_000_000, start: 0.0, sweep: 360.0 } });
        edges.push(Edge::Line { a: pt(1, 1), b: pt(2_000_000, 1) });
        let s = shape(edges, vec![(3, square(20_000_000, 2_000_000)), (4, square(90_000_000, 1_000_000))]);
        assert_eq!((s.cutouts.len(), s.inner.len(), s.open, s.apart), (2, 1, 1, 1));
        assert_eq!((s.outline.len(), s.inner[0].0), (8, 3));
        let o = &s.outline[..4];
        assert!((0..4).all(|i| ends(&o[i]).1 == ends(&o[(i + 1) % 4]).0));
    }

    #[test]
    fn boards_in_the_frame_of_a_panel_are_board() {
        // A frame, its opening, two boards in that, a hole in one of them and one in the frame.
        let mm = 1_000_000;
        let edges = [(0, 100), (10, 80), (20, 20), (50, 20), (25, 5), (2, 3)].iter().flat_map(|(at, side)| square(at * mm, side * mm)).collect();
        let s = shape(edges, vec![]);
        assert_eq!((s.outline.len(), s.cutouts.len(), s.apart, s.open), (16, 2, 2, 0));
    }
}
