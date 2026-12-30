//! The primitives of a board, taken from the cache of the board before it where nothing changed:
//! a drag step then cuts no pour or text into triangles again. The model shares an object between
//! two boards until an edit writes to it, so one that was not touched is known at once.

use super::{Prim, Tess, board_draw, layer_of};
use coppercraft_model::{Id, pcb};
use std::collections::HashMap;

/// A primitive's triangles when they are already known: `None` when they are still to be cut.
pub(super) type Kept = Option<Option<Tess>>;

/// What the cache of an earlier board holds, to take from.
#[derive(Default)]
pub(super) struct Old {
    /// What it was built from.
    pub board: pcb::Board,
    pub prims: Vec<Prim>,
    pub tess: Vec<Option<Tess>>,
}

/// The primitives of `b` as [`board_draw::primitives`] gives them, each with its triangles where
/// `old` has them. `old` must have been built with `special` and the flip `b` has.
pub(super) fn primitives(old: Old, b: &pcb::Board, special: bool) -> (Vec<Prim>, Vec<Kept>) {
    let Old { board: from, prims, tess } = old;
    let parts_len: usize = from.components.iter().map(|c| c.footprint.items.len()).sum();
    let tables = from.items.len()..prims.len().saturating_sub(parts_len);
    let mut start = tables.end;
    let parts: HashMap<Id, (usize, _)> = from.components.iter().map(|c| {
        let at = start;
        start += c.footprint.items.len();
        (c.id, (at, c))
    }).collect();
    let free: HashMap<Id, (usize, _)> = from.items.iter().enumerate().map(|(n, i)| (i.id, (n, i))).collect();
    let mut have: Vec<Option<(Prim, Option<Tess>)>> = prims.into_iter().zip(tess).map(Some).collect();
    let mut out = (vec![], vec![]);
    let mut add = |(prim, tess): (Prim, Kept)| {
        out.0.push(prim);
        out.1.push(tess);
    };
    // `prim`, with the triangles of the primitive at `was` when that drew the same.
    let like = |have: &mut Vec<Option<(Prim, Option<Tess>)>>, was: Option<usize>, prim: Prim| {
        let found = was.and_then(|i| have.get_mut(i)?.take_if(|h| h.0.1 == prim.1));
        (prim, found.map(|h| h.1))
    };
    let whole = |found: (Prim, Option<Tess>)| (found.0, Some(found.1));

    for item in &b.items {
        let was = free.get(&item.id);
        let kept = was.filter(|(_, o)| coppercraft_model::Shared::same(o, item)).and_then(|&(i, _)| have.get_mut(i)?.take());
        add(match kept {
            Some(found) => whole(found),
            None => like(&mut have, was.map(|w| w.0), (layer_of(&item.kind), item.kind.clone(), item.net)),
        });
    }
    // Drill and layer stack tables are drawn from the whole board.
    for (n, kind) in coppercraft_gerber::table::board_kinds(b).into_iter().enumerate() {
        let was = Some(tables.start + n).filter(|i| tables.contains(i));
        add(like(&mut have, was, (layer_of(&kind), kind, None)));
    }
    let flip = b.flip();
    for c in &b.components {
        let was = parts.get(&c.id);
        let same = was.is_some_and(|(_, o)| coppercraft_model::Shared::same(o, c));
        for (n, i) in c.footprint.items.iter().enumerate() {
            let at = was.filter(|(_, o)| o.footprint.items.get(n).is_some_and(|x| x.id == i.id)).map(|w| w.0 + n);
            add(match at.filter(|_| same).and_then(|at| have.get_mut(at)?.take()) {
                Some(found) => whole(found),
                None => like(&mut have, at, board_draw::part_prim(c, i, flip, special)),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests;
