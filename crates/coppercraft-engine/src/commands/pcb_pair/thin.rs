//! Thin stretches of a steered pair, for the `thin` list of `pcb.route.diff_pair`.

use crate::commands::nettools::layer_label;
use coppercraft_model::geom::{Coord, Point, segment_distance, to_mm};
use coppercraft_model::pcb;
use coppercraft_route::{Pair, PairProposal, pair_rules};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Two pieces of the same track meet within this distance, in nanometres.
const TOUCH: f64 = 2_000.0;

/// One laid track or arc of one side of the pair.
struct Piece {
    layer: pcb::Layer,
    width: Coord,
    pos: bool,
    ends: [Point; 2],
    length: f64,
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (find(parent, a), find(parent, b));
    if a != b {
        parent[b] = a;
    }
}

/// Whether two pieces of the same track touch at an end.
fn touching(a: &Piece, b: &Piece) -> bool {
    a.ends.iter().any(|p| b.ends.iter().any(|q| p.distance(*q) <= TOUCH))
}

/// How far two pieces overlap along `dir`.
fn overlap(a: &Piece, b: &Piece, dir: Point) -> f64 {
    let along = |p: Point| (p.x as f64) * (dir.x as f64) + (p.y as f64) * (dir.y as f64);
    let (a0, a1) = (along(a.ends[0]), along(a.ends[1]));
    let (b0, b1) = (along(b.ends[0]), along(b.ends[1]));
    (a0.max(a1).min(b0.max(b1)) - a0.min(a1).max(b0.min(b1))).max(0.0)
}

/// Whether two pieces of the two tracks run beside each other.
fn side_by_side(a: &Piece, b: &Piece, reach: f64) -> bool {
    let d = a.ends[1] - a.ends[0];
    let e = b.ends[1] - b.ends[0];
    let dist = segment_distance(a.ends[0], a.ends[1], b.ends[0], b.ends[1]);
    dist <= reach && ((d.x == 0 && d.y == 0) || overlap(a, b, d) > 0.0) && ((e.x == 0 && e.y == 0) || overlap(a, b, e) > 0.0)
}

/// The ends of the chain of one side in a stretch: the points that occur once.
fn chain_ends(ids: &[usize], pieces: &[Piece], pos: bool) -> Option<[Point; 2]> {
    let mut spots: Vec<(Point, usize)> = vec![];
    for i in ids.iter().filter(|&&i| pieces[i].pos == pos) {
        for p in pieces[*i].ends {
            match spots.iter_mut().find(|(q, _)| q.distance(p) <= TOUCH) {
                Some((_, n)) => *n += 1,
                None => spots.push((p, 1)),
            }
        }
    }
    let mut free = spots.iter().filter(|(_, n)| *n == 1).map(|(p, _)| *p);
    match (free.next(), free.next()) {
        (Some(a), Some(b)) => Some([a, b]),
        _ => ids.iter().find(|&&i| pieces[i].pos == pos).map(|&i| pieces[i].ends),
    }
}

fn len_text(nm: f64) -> String {
    let s = format!("{:.3}", to_mm(nm.round() as Coord));
    format!("{}mm", s.trim_end_matches('0').trim_end_matches('.'))
}

/// Each stretch the pair laid thinner than the usual width of its layer, as `thin` entries.
pub(super) fn stretches(board: &pcb::Board, pair: &Pair, out: &PairProposal, asked: &[Coord]) -> Vec<Value> {
    let mut rules: HashMap<pcb::Layer, (Coord, Coord)> = HashMap::new();
    let mut pieces: Vec<Piece> = vec![];
    let mut add = |layer: pcb::Layer, width: Coord, pos: bool, ends: [Point; 2], length: f64| {
        let (usual, _) = *rules.entry(layer).or_insert_with(|| {
            let r = pair_rules(board, pair, Some(layer));
            (r.width, r.gap)
        });
        if width < usual && !asked.contains(&width) {
            pieces.push(Piece { layer, width, pos, ends, length });
        }
    };
    for (pos, side) in [(true, &out.pos), (false, &out.neg)] {
        for t in &side.tracks {
            add(t.layer, t.width, pos, [t.a, t.b], t.a.distance(t.b));
        }
        for a in &side.arcs {
            let [start, end] = [a.arc.start_point(), a.arc.end_point()];
            add(a.layer, a.width, pos, [start, end], a.arc.radius as f64 * a.arc.sweep.abs().to_radians());
        }
    }
    let mut parent: Vec<usize> = (0..pieces.len()).collect();
    for i in 0..pieces.len() {
        for j in i + 1..pieces.len() {
            let (a, b) = (&pieces[i], &pieces[j]);
            if (a.layer, a.width) != (b.layer, b.width) {
                continue;
            }
            let joined = if a.pos == b.pos {
                touching(a, b)
            } else {
                let gap = rules.get(&a.layer).map_or(0, |r| r.1);
                side_by_side(a, b, (a.width + gap) as f64 * 2.0 + 50_000.0)
            };
            if joined {
                join(&mut parent, i, j);
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..pieces.len() {
        groups.entry(find(&mut parent, i)).or_default().push(i);
    }
    let mut roots: Vec<usize> = groups.keys().copied().collect();
    roots.sort_unstable();
    let mut entries = vec![];
    for root in roots {
        let ids = &groups[&root];
        let (mut pos, mut neg) = (0.0, 0.0);
        for &i in ids {
            if pieces[i].pos {
                pos += pieces[i].length;
            } else {
                neg += pieces[i].length;
            }
        }
        let (longer, pos) = if pos >= neg { (pos, true) } else { (neg, false) };
        if longer <= 0.0 {
            continue;
        }
        let Some([from, to]) = chain_ends(ids, &pieces, pos) else { continue };
        let first = &pieces[ids[0]];
        entries.push(json!({
            "layer": layer_label(board, first.layer),
            "width": len_text(first.width as f64),
            "length": len_text(longer),
            "from": [from.x, from.y],
            "to": [to.x, to.y],
        }));
    }
    entries
}
