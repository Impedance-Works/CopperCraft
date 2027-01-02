//! A polygonal cutout crossing a straight board edge twice is an open slot.
//! In a new KiCad file its inside path belongs to the perimeter, not a second loop.
use coppercraft_model::geom::{Point, Rect, ring_area, segment_distance};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, RegionKind};
use coppercraft_model::planning;
use coppercraft_shapes::Place;

/// Only splice a closed polygon with two proper crossings on one straight piece.
/// Leave ambiguous cuts, touching vertices and arcs alone.
pub(crate) fn splice(edges: &mut Vec<Edge>, shape: &[Point], cut: &[Edge]) -> bool {
    if cut.len() < 3 || shape.is_empty() {
        return false;
    }
    let mut ring = Vec::with_capacity(cut.len());
    for (i, edge) in cut.iter().enumerate() {
        let Edge::Line { a, b } = edge else { return false };
        if !matches!(cut[(i + 1) % cut.len()], Edge::Line { a: next, .. } if next == *b) {
            return false;
        }
        ring.push(*a);
    }
    let bounds: Rect = ring.iter().copied().collect();
    let mut hit = None;
    for (i, edge) in edges.iter().enumerate() {
        let touches = |a, b, tol| cut.iter().any(|e| matches!(e, Edge::Line { a: p, b: q } if segment_distance(a, b, *p, *q) <= tol));
        match *edge {
            Edge::Arc { ref arc } if bounds.intersects(&Rect::new(arc.centre, arc.centre).inflate(arc.radius + 1_000)) => {
                if arc.flatten(1_000).windows(2).any(|w| touches(w[0], w[1], 1_000.0)) {
                    return false;
                }
            }
            Edge::Line { a, b } if bounds.intersects(&Rect::new(a, b)) && touches(a, b, 0.0) => {
                if hit.is_some() || ring.iter().any(|p| Rect::new(a, b).contains(*p) && (b - a).cross(*p - a) == 0) {
                    return false;
                }
                let crossings = planning::crossings(&ring, a, b);
                let &[(_, from, start), (_, to, end)] = crossings.as_slice() else { return false };
                if start == a || end == b || start == end {
                    return false;
                }
                hit = Some((i, a, b, from, start, to, end));
            }
            _ => {}
        }
    }
    let Some((i, a, b, from, start, to, end)) = hit else { return false };
    let mut points = vec![a, start];
    // The inside lies to the left of a counter-clockwise perimeter. Determine
    // the side on the exact line, even near an arc flattened in the shape.
    let area = ring_area(shape);
    if area == 0.0 || from == to {
        return false;
    }
    let forward = ((b - a).cross(ring[(from + 1) % ring.len()] - a) > 0) == (area > 0.0);
    let mut k = from;
    while k != to {
        if forward {
            k = (k + 1) % ring.len();
            points.push(ring[k]);
        } else {
            points.push(ring[k]);
            k = (k + ring.len() - 1) % ring.len();
        }
    }
    points.extend([end, b]);
    if points.windows(2).any(|w| w[0].distance(w[1]) <= 1_000.0) {
        return false;
    }
    edges.splice(i..=i, points.windows(2).map(|p| Edge::Line { a: p[0], b: p[1] }));
    true
}

/// Splice the cutout regions of `b`, its own and its parts', that are open slots, and take each
/// one spliced out of `b`: KiCad refuses a closed loop that crosses the perimeter.
pub(crate) fn splice_regions(edges: &mut Vec<Edge>, shape: &[Point], b: &mut Board) {
    let mut open = |it: &Item, place: Place| {
        let Kind::Region { polygon, kind: RegionKind::BoardCutout, .. } = &it.kind else { return false };
        let mut ring = place.ring(&polygon.outline);
        ring.dedup();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        let cut: Vec<_> = (0..ring.len()).map(|i| Edge::Line { a: ring[i], b: ring[(i + 1) % ring.len()] }).collect();
        splice(edges, shape, &cut)
    };
    b.items.retain(|it| !open(it, Place::FREE));
    for c in &mut b.components {
        let place = Place::of(c);
        let gone: Vec<usize> = c.footprint.items.iter().enumerate().filter(|(_, it)| open(it, place)).map(|(i, _)| i).collect();
        for i in gone.into_iter().rev() {
            c.footprint.items.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    fn rect(x: i64, y: i64, width: i64, height: i64) -> Vec<Edge> {
        let points = [pt(x, y), pt(x + width, y), pt(x + width, y + height), pt(x, y + height), pt(x, y)];
        points.windows(2).map(|w| Edge::Line { a: w[0], b: w[1] }).collect()
    }

    #[test]
    fn clockwise_perimeter_keeps_the_inner_path_and_rejects_corner_cuts() {
        let mut edges = rect(0, 0, 20_000, -20_000);
        let shape = [pt(0, 0), pt(20_000, 0), pt(20_000, -20_000), pt(0, -20_000)];
        let old = edges.clone();
        assert!(!splice(&mut edges, &shape, &rect(-5_000, -5_000, 10_000, 10_000)));
        assert_eq!(edges, old);
        assert!(splice(&mut edges, &shape, &rect(5_000, -5_000, 10_000, 10_000)));
        assert_eq!(edges[2], Edge::Line { a: pt(5_000, -5_000), b: pt(15_000, -5_000) });
    }

    #[test]
    fn two_slots_share_one_edge_and_closed_holes_stay_separate() {
        let mut edges = rect(0, 0, 10_000_000, 20_000_000);
        let shape = [pt(0, 0), pt(10_000_000, 0), pt(10_000_000, 20_000_000), pt(0, 20_000_000)];
        for (y, h) in [(2_000_000, 850_000), (8_000_000, -850_000)] {
            assert!(splice(&mut edges, &shape, &rect(-17_023, y, 1_017_023, h)));
        }
        assert_eq!(edges.len(), 12);
        assert!(edges.iter().all(|e| matches!(e, Edge::Line { a, b } if a.x >= 0 && b.x >= 0 && a != b)));
        let old = edges.clone();
        for x in [0, 2_000_000] {
            assert!(!splice(&mut edges, &shape, &rect(x, 12_000_000, 500_000, 500_000)));
        }
        assert_eq!(edges, old);
    }
}
