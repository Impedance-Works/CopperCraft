//! Dragging one via: the tracks on it stay at 0, 45 or 90 degrees and end on its centre.

use std::collections::BTreeMap;

use coppercraft_model::{
    Id,
    geom::{Point, pt},
    pcb,
};

use super::drag::{TOUCH, cross_point, left_off, ports, same_net, wiring};
use crate::{Result, Sel, Session, commands::board_mut};

type Ends = (Point, Point);

/// The tracks of a board before its one selected via was dragged.
pub(super) struct Before {
    board: usize,
    via: Id,
    tracks: BTreeMap<Id, Ends>,
}

impl Before {
    /// None unless `items` is a single via.
    pub(super) fn of(s: &Session, items: &[Sel]) -> Option<Before> {
        let [Sel::Board { board, id }] = *items else { return None };
        let b = s.project.boards.get(board)?;
        b.items.iter().find(|i| i.id == Id(id) && matches!(i.kind, pcb::Kind::Via(_)))?;
        let tracks = b.items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((i.id, (a, b))) } else { None }).collect();
        Some(Before { board, via: Id(id), tracks })
    }

    /// After the via moved by `d` with the track ends on it: put each of those ends on its centre
    /// and give the track back its direction, by sliding the corner at its far end or, when that
    /// end is held, with a 45 degree piece into the via. Returns how many pieces were added.
    pub(super) fn square_up(&self, s: &mut Session, d: Point) -> Result<usize> {
        if d == Point::ZERO {
            return Ok(0);
        }
        let board = &s.project.boards[self.board];
        let Some((centre, reach)) = board.items.iter().find(|i| i.id == self.via).and_then(|i| if let pcb::Kind::Via(v) = &i.kind { Some((v.at, v.diameter / 2)) } else { None }) else { return Ok(0) };
        let moved: Vec<(Id, usize)> = board.items.iter().filter_map(|i| {
            let pcb::Kind::Track { layer, a, b, .. } = i.kind else { return None };
            let was = self.tracks.get(&i.id);
            let slot = [a, b].iter().position(|&q| was.is_none_or(|w| q != w.0 && q != w.1) && centre.distance(q) <= reach as f64)?;
            // Both ends moved: it went along whole.
            let far = [b, a][slot];
            (layer.is_copper() && was.is_none_or(|w| far == w.0 || far == w.1)).then_some((i.id, slot))
        }).collect();
        let mut added = 0;
        for (id, slot) in moved {
            added += usize::from(settle(s, self.board, id, slot, centre, d)?);
        }
        Ok(added)
    }
}

/// Re-lay track `id`, whose end `slot` came along to the via now at `centre`. True when it took
/// a second piece.
fn settle(s: &mut Session, board: usize, id: Id, slot: usize, centre: Point, d: Point) -> Result<bool> {
    let b = &s.project.boards[board];
    let Some(i) = b.items.iter().position(|x| x.id == id) else { return Ok(false) };
    let net = b.items[i].net;
    let pcb::Kind::Track { layer, a, b: e, width } = b.items[i].kind else { return Ok(false) };
    let (near, far) = if slot == 0 { (a, e) } else { (e, a) };
    let old = near - d;
    let dir = old - far;
    let mut corner = None;
    let mut start = far;
    // Something joined along the track keeps it where it is: only its end moves.
    let lands = ports(b, &[]);
    let near: Vec<_> = lands.iter().filter(|p| p.reaches(layer, net)).collect();
    let tee = b.items.iter().any(|x| x.id != id && same_net(x.net, net) && match &x.kind {
        pcb::Kind::Track { layer: l, a, b, .. } => *l == layer && [*a, *b].iter().any(|&q| between(q, far, old)),
        pcb::Kind::Arc { layer: l, arc, .. } => *l == layer && [arc.start_point(), arc.end_point()].iter().any(|&q| between(q, far, old)),
        _ => false,
    }) || lands.iter().any(|p| between(p.at, far, old) && p.holds(layer, net, p.at) && p.at != centre);
    if dir != Point::ZERO && octilinear(dir) && !tee {
        let on_far: Vec<usize> = (0..b.items.len()).filter(|&j| j != i && match &b.items[j].kind {
            pcb::Kind::Track { layer: l, a, b, .. } => *l == layer && (*a == far || *b == far),
            pcb::Kind::Arc { layer: l, arc, .. } => *l == layer && (arc.start_point() == far || arc.end_point() == far),
            _ => false,
        }).collect();
        if let [j] = on_far[..]
            && let pcb::Kind::Track { a: p, b: q, .. } = b.items[j].kind
            && !lands.iter().any(|l| l.holds(layer, net, far))
        {
            let other = if p == far { q } else { p };
            corner = cross_point(centre, dir, other, far - other)
                .filter(|&x| (x - other).dot(far - other) > 0 && (centre - x).dot(dir) > 0 && left_off(b, &wiring(b, layer, net), &near, &[i, j], layer, (other, far), x).is_none())
                .map(|x| (j, x));
        }
        if corner.is_none() {
            start = elbow(far, dir, centre);
        }
    }
    let items = &mut board_mut(s, board)?.items;
    if let Some((j, x)) = corner {
        if let pcb::Kind::Track { a, b, .. } = &mut items[j].kind {
            *(if *a == far { a } else { b }) = x;
        }
        start = x;
    }
    let split = corner.is_none() && start != far && start != centre;
    let ends = if split { (far, start) } else if corner.is_some() { (start, centre) } else { (far, centre) };
    if let pcb::Kind::Track { a, b, .. } = &mut items[i].kind {
        (*a, *b) = if slot == 0 { (ends.1, ends.0) } else { ends };
    }
    if split {
        let new = s.project.new_id();
        board_mut(s, board)?.items.push(pcb::Item { id: new, origin: None, net, kind: pcb::Kind::Track { layer, a: start, b: centre, width } }.into());
    }
    Ok(split)
}

/// Whether `q` is on the line from `a` to `b`, away from both ends.
fn between(q: Point, a: Point, b: Point) -> bool {
    a.distance(q) > TOUCH as f64 && b.distance(q) > TOUCH as f64 && super::drag::on_segment(q, (a, b))
}

fn octilinear(v: Point) -> bool {
    v.x.abs() <= TOUCH || v.y.abs() <= TOUCH || (v.x.abs() - v.y.abs()).abs() <= TOUCH
}

/// The corner of the two-piece path from `from` to `to` at 0, 45 and 90 degrees whose first
/// piece runs closest to `dir`.
fn elbow(from: Point, dir: Point, to: Point) -> Point {
    let v = to - from;
    let m = v.x.abs().min(v.y.abs());
    let slant = pt(m * v.x.signum(), m * v.y.signum());
    let ahead = |leg: Point| if leg == Point::ZERO { f64::MIN } else { leg.dot(dir) as f64 / Point::ZERO.distance(leg) };
    let straight = v - slant;
    from + if ahead(straight) >= ahead(slant) { straight } else { slant }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Drag the via at (5000, 0) of a board with these lines by `d`; the tracks afterwards.
    fn dragged(lines: &[&[[i64; 2]]], d: (i64, i64)) -> Vec<Ends> {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        for l in lines {
            s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": l, "width": 100})).unwrap();
        }
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [5000, 0], "diameter": 600, "hole": 300})).unwrap()["id"].clone();
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": via}], "dx": d.0, "dy": d.1})).unwrap();
        s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect()
    }

    #[test]
    fn the_corner_slides_and_the_track_stays_straight() {
        let t = dragged(&[&[[0, 3000], [2000, 0], [5000, 0]]], (200, 600));
        assert_eq!(t.len(), 2);
        assert_eq!(t[1], (pt(1600, 600), pt(5200, 600)));
        assert_eq!(t[0], (pt(0, 3000), pt(1600, 600)));
    }

    #[test]
    fn a_held_track_gets_a_45_degree_piece() {
        assert_eq!(dragged(&[&[[0, 0], [5000, 0]]], (0, -700)), [(pt(0, 0), pt(4300, 0)), (pt(4300, 0), pt(5000, -700))]);
        // Along itself it only gets longer.
        assert_eq!(dragged(&[&[[0, 0], [5000, 0]]], (900, 0)), [(pt(0, 0), pt(5900, 0))]);
    }

    #[test]
    fn an_end_off_the_centre_finishes_on_it() {
        assert_eq!(dragged(&[&[[0, 0], [2000, 2000], [2000, 100], [4900, 100]]], (0, 500))[2], (pt(2000, 500), pt(5000, 500)));
    }

    #[test]
    fn a_track_at_another_angle_only_stretches() {
        assert_eq!(dragged(&[&[[0, 2000], [5000, 0]]], (0, 500)), [(pt(0, 2000), pt(5000, 500))]);
    }

    #[test]
    fn a_corner_pulled_past_its_neighbour_does_not_fold_back() {
        // The neighbour is 400 long and the via goes 900 its way.
        let t = dragged(&[&[[2000, 400], [2000, 0], [5000, 0]]], (0, 900));
        assert_eq!(t.len(), 3, "{t:?}");
        for &(a, b) in &t {
            assert!(octilinear(b - a) && a != b, "{a:?} {b:?}");
        }
        let via = pt(5000, 900);
        assert!(t.iter().any(|&(a, b)| a == via || b == via), "{t:?}");
    }
}
