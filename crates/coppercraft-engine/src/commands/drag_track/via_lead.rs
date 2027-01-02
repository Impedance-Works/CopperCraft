//! The tracks on a dragged via of a pair leave it at 45 degrees and join their straight run
//! farther along, instead of stretching whatever short piece happened to touch the via.

use coppercraft_model::geom::{Point, segment_distance};
use coppercraft_model::{Id, pcb};

use super::STILL;
use super::super::drag::ports;
use crate::Session;

/// Pieces looked through from a via for the straight run: the lead, a step in it, the run.
const REACH: usize = 3;

/// The tracks on one layer from a via to its straight run, as they become.
struct Lead {
    /// The tracks up to the run, the nearest to the via first, and the run itself.
    pieces: Vec<Id>,
    run: Id,
    /// Where the run ends that is not at the via.
    far: Point,
    join: Point,
    layer: pcb::Layer,
    width: i64,
}

/// Move via `id` of `board` to `d` from where it is and lay its tracks anew. None, with nothing
/// changed, when on some layer they have no clean shape there; else how many tracks follow and
/// how many are new.
pub(super) fn move_via(s: &mut Session, board: usize, id: Id, d: Point) -> Option<(usize, usize)> {
    let b = &s.project.boards[board];
    let item = b.items.iter().find(|i| i.id == id)?;
    let pcb::Kind::Via(v) = &item.kind else { return None };
    let (net, from, to, radius) = (item.net?, v.at, v.at + d, v.diameter / 2);
    let mut layers = vec![];
    for i in b.items.iter().filter(|i| i.net == Some(net)) {
        let (layer, ends) = match &i.kind {
            pcb::Kind::Track { layer, a, b, .. } => (*layer, [*a, *b]),
            pcb::Kind::Arc { layer, arc, .. } => (*layer, [arc.start_point(), arc.end_point()]),
            _ => continue,
        };
        // A track that only touches the via, or runs under it, would be left behind.
        let touches = segment_distance(from, from, ends[0], ends[1]) <= radius as f64;
        if touches && !ends.contains(&from) {
            let near_end = ends.iter().any(|e| e.distance(from) <= radius as f64);
            if near_end || matches!(i.kind, pcb::Kind::Track { .. }) {
                return None;
            }
        }
        if ends.contains(&from) && !layers.contains(&layer) {
            layers.push(layer);
        }
    }
    let leads = layers.into_iter().map(|layer| lead(b, net, layer, from, to)).collect::<Option<Vec<_>>>()?;

    let (mut followed, mut added) = (0, 0);
    for l in leads {
        // The pieces in front of the run become the one lead; the others shrink to nothing and go.
        let mut first = l.pieces.first().copied();
        if first.is_none() && to != l.join {
            let new = s.project.new_id();
            let kind = pcb::Kind::Track { layer: l.layer, a: to, b: l.join, width: l.width };
            s.project.boards[board].items.push(pcb::Item { id: new, origin: None, net: Some(net), kind }.into());
            added += 1;
        }
        for item in &mut s.project.boards[board].items {
            let ends = if item.id == l.run {
                (l.join, l.far)
            } else if first == Some(item.id) {
                first = None;
                (to, l.join)
            } else if l.pieces.contains(&item.id) {
                (l.join, l.join)
            } else {
                continue;
            };
            if let pcb::Kind::Track { a, b, .. } = &mut item.kind
                && (*a, *b) != ends
                && (*b, *a) != ends
            {
                (*a, *b) = ends;
                followed += 1;
            }
        }
    }
    let via = s.project.boards[board].items.iter_mut().find(|i| i.id == id)?;
    if let pcb::Kind::Via(v) = &mut via.kind {
        v.at = to;
    }
    Some((followed, added))
}

/// The one track of `net` on `layer` that ends at `p`, other than `but`, with its other end.
fn next(b: &pcb::Board, net: pcb::NetId, layer: pcb::Layer, p: Point, but: &[Id]) -> Option<(Id, Point, i64)> {
    let mut at = b.items.iter().filter(|i| i.net == Some(net) && !but.contains(&i.id)).filter_map(|i| match i.kind {
        pcb::Kind::Track { layer: l, a, b, width } if l == layer && (a == p || b == p) => Some((i.id, if a == p { b } else { a }, width)),
        _ => None,
    });
    let found = at.next()?;
    at.next().is_none().then_some(found)
}

/// Whether something else of the net holds the tracks at `p`.
fn held(b: &pcb::Board, net: pcb::NetId, layer: pcb::Layer, p: Point) -> bool {
    b.items.iter().filter(|i| i.net == Some(net)).any(|i| match &i.kind {
        pcb::Kind::Via(v) => v.at == p,
        pcb::Kind::Arc { layer: l, arc, .. } => *l == layer && (arc.start_point() == p || arc.end_point() == p),
        _ => false,
    })
}

/// How the tracks of `layer` go from a via moved from `from` to `to`: 45 degrees onto the longest of
/// the first few pieces, and along it. None when that would fold back or cut past its far end.
fn lead(b: &pcb::Board, net: pcb::NetId, layer: pcb::Layer, from: Point, to: Point) -> Option<Lead> {
    let mut chain: Vec<(Id, Point, Point, i64)> = vec![];
    let mut p = from;
    while chain.len() < REACH {
        let ids: Vec<Id> = chain.iter().map(|c| c.0).collect();
        let Some((id, far, width)) = next(b, net, layer, p, &ids) else { break };
        if chain.first().is_some_and(|c| c.3 != width) {
            break;
        }
        chain.push((id, p, far, width));
        p = far;
        if held(b, net, layer, p) {
            break;
        }
    }
    let length = |c: &(Id, Point, Point, i64)| c.1.distance(c.2);
    let k = (0..chain.len()).max_by(|&x, &y| length(&chain[x]).total_cmp(&length(&chain[y])))?;
    let (run, a, far, width) = chain[k];
    let len = a.distance(far);
    if len <= STILL {
        return None;
    }
    let (ux, uy) = ((far.x - a.x) as f64 / len, (far.y - a.y) as f64 / len);
    let (x, y) = ((to.x - a.x) as f64, (to.y - a.y) as f64);
    // As far along the run as the via is, and as much farther as it is to the side of it.
    let t = x * ux + y * uy + (x * uy - y * ux).abs();
    // Behind where the run starts, it is drawn on back towards the via.
    if t > len - STILL {
        return None;
    }
    let join = a + Point { x: (t * ux).round() as i64, y: (t * uy).round() as i64 };
    // What is joined to a piece that goes, or to the part of the run cut off, would be left behind.
    let mut gone: Vec<(Point, Point)> = chain[..k].iter().map(|c| (c.1, c.2)).collect();
    if t > 0.0 {
        gone.push((a, join));
    }
    let mine = |i: &&pcb::Item| i.net == Some(net) && !chain[..=k].iter().any(|c| c.0 == i.id);
    let ends = b.items.iter().map(|i| &**i).filter(mine).flat_map(|i| match &i.kind {
        pcb::Kind::Track { layer: l, a, b, .. } if *l == layer => vec![*a, *b],
        pcb::Kind::Arc { layer: l, arc, .. } if *l == layer => vec![arc.start_point(), arc.end_point()],
        pcb::Kind::Via(v) => vec![v.at],
        _ => vec![],
    });
    let pads = ports(b, &[]).into_iter().filter(|x| x.holds(layer, Some(net), x.at)).map(|x| x.at);
    let lost = ends.chain(pads).any(|q| q != from && gone.iter().any(|&(c, d)| segment_distance(q, q, c, d) <= width as f64 / 2.0));
    if lost {
        return None;
    }
    Some(Lead { pieces: chain[..k].iter().map(|c| c.0).collect(), run, far, join, layer, width })
}
