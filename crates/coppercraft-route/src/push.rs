//! Push after a drag: copper that was just moved by hand (a dragged track segment or via, and the
//! tracks that stretched with it) stays where it was put, and other nets' free tracks and vias it
//! now runs into are pushed aside the same way the interactive router shoves them. As in Altium,
//! what is pushed goes ahead of the drag: the ground the dragged copper swept over stays empty.

use crate::index::{Field, Index, Key, Ob, Wall};
use crate::shove::DEPTH;
use crate::{InteractiveRoute, ItemRef, Mode, Moved, Options, PairGap, Pushed, Start};
use coppercraft_drc::world::{SLACK, Shape, distance};
use coppercraft_geom::{Coord, Point, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board};
use std::collections::{HashMap, HashSet};

/// A track or via the drag changed: its id and where its ends were before (a via's centre twice),
/// None for a piece the drag added.
pub type Dragged = (Id, Option<[Point; 2]>);

/// Push other nets' tracks and vias clear of the items `keep` (tracks and vias already at their new
/// place on `board`). Returns what moved, ready for [`crate::Proposal::apply`] as its `moved`, or
/// the item that is in the way and cannot be pushed (a pad, a part, the board edge, or copper with
/// no room to go); `None` for the board edge or a keepout. `dir` is the drag (zero: unknown): what
/// is pushed goes that way, or to the nearer side when there is no room ahead. Only what is too
/// close to `keep` where it is now is pushed, and what that runs into in turn. With `apart` also
/// the tracks of `keep` that only stretched and are now too close to others of `keep`.
pub fn push_aside(board: &Board, keep: &[Dragged], dir: Point, apart: bool) -> Result<Vec<Moved>, Option<ItemRef>> {
    push_aside_with(board, keep, dir, apart, &[])
}

/// [`push_aside`], keeping the pair rooms `pairs` between the dragged nets and their other halves.
pub fn push_aside_with(board: &Board, keep: &[Dragged], dir: Point, apart: bool, pairs: &[PairGap]) -> Result<Vec<Moved>, Option<ItemRef>> {
    // Arcs of the drag stay as they are, and keep only the plain clearance from the rest of it.
    let arcs: HashSet<usize> = board.items.iter().enumerate().filter(|(_, i)| matches!(i.kind, pcb::Kind::Arc { .. }) && keep.iter().any(|k| k.0 == i.id)).map(|(i, _)| i).collect();
    let mut idx: Vec<(usize, Option<[Point; 2]>)> = keep.iter().filter_map(|(id, was)| board.items.iter().position(|i| i.id == *id && ends(&i.kind).is_some()).map(|i| (i, *was))).collect();
    // The same dragged set pushes the same way whatever order it is listed in.
    idx.sort_by_key(|&(i, _)| (board.items[i].id, i));
    let Some(&(first, _)) = idx.first() else { return Ok(vec![]) };
    let width = if let pcb::Kind::Track { width, .. } = board.items[first].kind { Some(width) } else { None };
    let opts = Options { mode: Mode::Shove, net: board.items[first].net, width, ..Default::default() };
    let mut r = InteractiveRoute::start(board, Start::Item(board.items[first].id), None, opts).map_err(|_| Some(ItemRef::Item(board.items[first].id)))?;
    r.pair_gaps.extend_from_slice(pairs);
    // What was dragged counts as already moved: it is a wall, never a victim.
    let mut kept = Pushed::default();
    for &(i, _) in &idx {
        let m = match board.items[i].kind {
            pcb::Kind::Track { layer, a, b, width } => Moved::Line { ids: vec![board.items[i].id], layer, width, path: vec![a, b] },
            pcb::Kind::Via(ref v) => Moved::Via { id: board.items[i].id, at: v.at },
            _ => continue,
        };
        kept.add(vec![i], m);
    }
    r.moved = kept;
    r.push_dir = (dir != Point::ZERO).then_some(dir);
    let walls = r.walls_of(&r.moved);
    let none = HashSet::new();
    let behind = swept(&r, &idx);
    let mut victims: Vec<usize> = vec![];
    // What was dragged stays where it was put; what stretched may take another way round.
    let stretched: HashSet<usize> = idx.iter().filter(|&&(i, was)| ends(&board.items[i].kind) != was.map(|w| w.map(|p| p + dir))).map(|p| p.0).collect();
    for &(i, _) in &idx {
        let net = board.items[i].net;
        let (Some(info), Some([a, b])) = (r.info_of(i), ends(&board.items[i].kind)) else { continue };
        // Each piece: (layer, width). A via is a dot on every layer it spans.
        let pieces: Vec<(usize, i64)> = match &board.items[i].kind {
            pcb::Kind::Track { layer, width, .. } => r.ix.world.layer_pos(*layer).map(|lp| (lp, *width)).into_iter().collect(),
            pcb::Kind::Via(v) => {
                let span = match (r.ix.world.layer_pos(v.from), r.ix.world.layer_pos(v.to)) {
                    (Some(x), Some(y)) => x.min(y)..=x.max(y),
                    _ => 0..=r.ix.world.layers.len().saturating_sub(1),
                };
                span.map(|lp| (lp, v.diameter)).collect()
            }
            _ => vec![],
        };
        for (lp, w) in pieces {
            // What cannot move (pads, parts' copper, arcs, the edge) stops the drag.
            let fixed = |o: &Ob| o.movable.is_some() || o.src.is_some_and(|s| r.moved.items.contains(&s));
            let f = r.field(lp, w, &info, net, &fixed, &[]);
            let plain = Field::new(&r.ix, lp, w, &info, net, &fixed, &[]);
            let close = |k: &Key| matches!(k, Key::Ob(o) if !r.ix.obs[*o].src.is_some_and(|s| arcs.contains(&s)) || plain.hits(a, b).contains(k));
            if let Some(Key::Ob(o)) = f.hits(a, b).into_iter().find(close) {
                return Err(r.ix.obs[o].key.clone());
            }
            let mut hits = r.movables_hit(lp, w, &info, net, &[a, b], &none, &walls);
            // A lone track takes along the tracks it was dragged right past. One with tracks joined
            // to it needs no such care: those now cross what it passed.
            if let [(_, Some(was))] = idx[..] {
                let lines = steps(was, [a, b], w, 0.0).flat_map(|q| r.movables_hit(lp, w, &info, net, &q, &none, &walls));
                hits.extend(lines.filter(|&h| [h, i].iter().all(|&t| matches!(board.items[t].kind, pcb::Kind::Track { .. }))));
            }
            if apart {
                let held = std::mem::take(&mut r.moved);
                let near = r.movables_hit(lp, w, &info, net, &[a, b], &HashSet::from([i]), &[]);
                r.moved = held;
                // Of two that both stretched, the later one gives way.
                hits.extend(near.into_iter().filter(|h| stretched.contains(h) && (*h > i || !stretched.contains(&i))));
            }
            for h in hits {
                if !victims.contains(&h) {
                    victims.push(h);
                }
            }
        }
    }
    victims.sort_unstable_by_key(|&i| board.items[i].id);
    // First with the swept ground walled off, so what is pushed goes ahead; then the nearer side.
    let mut last = None;
    for back in [true, false] {
        if !back && behind.is_empty() {
            break;
        }
        let mut own: Vec<Wall> = walls.clone();
        if back {
            own.extend(behind.iter().cloned());
        }
        let mut done = Pushed::default();
        match r.shove(&mut own, &victims, &mut done, &none, DEPTH) {
            Ok(()) => return Ok(done.list.into_iter().map(|(_, m)| m).collect()),
            Err(it) => last = Some(it),
        }
    }
    Err(last.map(|it| ItemRef::Item(board.items[it].id)))
}

/// Two of the tracks and vias `changed` (moved, added or gone) that a drag from `before` to `after`
/// left too close to each other, or touching, and that were not before. A fault that was there and
/// is no worse is not told of, also when it is now on the next piece of the same line.
pub fn new_clash(before: &Board, after: &Board, changed: &HashSet<Id>) -> Option<(Id, Id)> {
    let now = clashes(after, changed);
    if now.is_empty() {
        return None;
    }
    let was = clashes(before, changed);
    let old: HashMap<Id, _> = before.items.iter().filter(|i| changed.contains(&i.id)).filter_map(|i| Some((i.id, ends(&i.kind)?))).collect();
    // One piece, or two joined end to end before the drag; the drag put a new one in the line.
    let same = |p: Piece, q: Piece| p.1 == q.1 && (p.0 == q.0 || old.get(&p.0).is_none_or(|e| old.get(&q.0).is_some_and(|f| e.iter().any(|x| f.contains(x)))));
    now.into_iter().find(|&(a, b, d)| !was.iter().any(|&(p, q, e)| e <= d + 2.0 && ((same(a, p) && same(b, q)) || (same(a, q) && same(b, p))))).map(|(a, b, _)| (a.0, b.0))
}

/// A track or via and its net.
type Piece = (Id, Option<pcb::NetId>);

/// The pairs of the tracks and vias `ids` on different nets that DRC would call too close or
/// touching, each with its net, and how far apart they are (0 when they touch).
fn clashes(board: &Board, ids: &HashSet<Id>) -> Vec<(Piece, Piece, f64)> {
    // Only those, so that a drag of a few on a large board stays quick.
    let mut few = Board { components: vec![], ..board.clone() };
    few.items.retain(|i| ids.contains(&i.id) && ends(&i.kind).is_some());
    let ix = Index::new(&few);
    let mut out = vec![];
    for o in ix.obs.iter() {
        let (Some(layer), Some(info), Some(src)) = (o.layer, o.info, o.src) else { continue };
        let width = match &few.items[src].kind {
            pcb::Kind::Track { width, .. } => *width,
            pcb::Kind::Via(v) => v.diameter,
            _ => continue,
        };
        let Some([a, b]) = ends(&few.items[src].kind) else { continue };
        // Each pair once.
        let skip = |q: &Ob| q.src <= Some(src);
        let f = Field::new(&ix, layer, width, &ix.world.infos[info], o.net, &skip, &[]);
        for hit in f.hits(a, b) {
            let Key::Ob(k) = hit else { continue };
            let Some(other) = ix.obs[k].src else { continue };
            let d = distance(&o.shape, &ix.obs[k].shape).0.max(0.0);
            if d <= 1.0 || d + SLACK < f.gap(hit) as f64 {
                let of = |i: usize| (few.items[i].id, few.items[i].net);
                out.push((of(src), of(other), d));
            }
        }
    }
    out
}

/// The ends of a track, or a via's centre twice.
pub fn ends(k: &pcb::Kind) -> Option<[Point; 2]> {
    match k {
        pcb::Kind::Track { a, b, .. } => Some([*a, *b]),
        pcb::Kind::Via(v) => Some([v.at, v.at]),
        _ => None,
    }
}

/// The places copper `width` wide passed on its way from `was` to `now`, from the last to the first
/// and `past` further back. An end that did not move stays put.
fn steps(was: [Point; 2], now: [Point; 2], width: Coord, past: f64) -> impl Iterator<Item = [Point; 2]> {
    let lens = [0, 1].map(|e| was[e].distance(now[e]));
    let far = lens[0].max(lens[1]);
    let n = if far == 0.0 { 0 } else { ((far + past) / (width / 2).max(1) as f64).ceil() as usize };
    (1..=n).map(move |k| {
        let t = k as f64 / n as f64;
        [0, 1].map(|e| {
            let v = was[e] - now[e];
            let m = if lens[e] == 0.0 { 0.0 } else { t * (lens[e] + past) / lens[e] };
            now[e] + pt((v.x as f64 * m).round() as Coord, (v.y as f64 * m).round() as Coord)
        })
    })
}

/// Walls over the ground the kept tracks and vias swept to get where they are, a millimetre past
/// where they started.
fn swept(r: &InteractiveRoute, idx: &[(usize, Option<[Point; 2]>)]) -> Vec<Wall> {
    let mut out = vec![];
    for &(i, was) in idx {
        let item = &r.board.items[i];
        let (Some(was), Some(now), Some(info)) = (was, ends(&item.kind), r.info_of(i)) else { continue };
        let (layer, w) = match &item.kind {
            pcb::Kind::Track { layer, width, .. } => (r.ix.world.layer_pos(*layer), *width),
            pcb::Kind::Via(v) => (None, v.diameter),
            _ => continue,
        };
        out.extend(steps(was, now, w, 1_000_000.0).map(|[a, b]| Wall { layer, shape: Shape::capsule(a, b, w), info: info.clone(), net: item.net }));
    }
    out
}
