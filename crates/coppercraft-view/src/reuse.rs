//! The primitives of a board, taken from the cache of the board before it where nothing changed:
//! a drag step then cuts no pour or text into triangles again. The model shares an object between
//! two boards until an edit writes to it, so one that was not touched is known at once.
//! Where the two boards have the same objects, only what changed is put into the cache.

use super::{BoardCache, Prim, Tess, board_draw, budget, cut, entry, gpu, layer_of, paint_group};
use coppercraft_model::{Id, Shared, pcb};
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

impl BoardCache {
    /// Puts only what changed into the cache, when `b` has the objects it was built from in the
    /// same order, as at each step of a drag. False leaves the cache as it was, to be built again.
    pub(super) fn patch(&mut self, b: &pcb::Board, special: bool) -> bool {
        let Some(changed) = self.changes(b, special) else { return false };
        for (i, prim) in changed {
            let (old, tess) = (&self.prims[i].1, &mut self.tess[i]);
            let was = entry(i, old, tess.as_ref());
            let load = budget::load(old, tess.as_ref());
            if *old != prim.1 {
                *tess = cut(&prim.1);
            }
            let now = entry(i, &prim.1, tess.as_ref());
            self.load = self.load - load + budget::load(&prim.1, tess.as_ref());
            self.across[i] = now.as_ref().map_or(0, |n| n.1);
            if let Some((was, _)) = was {
                self.tree.remove(&was);
            }
            if let Some((now, _)) = now {
                self.tree.insert(now);
            }
            if let Some(Ok(kept)) = &mut self.kept && !kept.change(i, &self.prims[i], &prim, self.tess[i].as_ref()) {
                self.kept = None;
            }
            self.prims[i] = prim;
        }
        self.free.get_mut().clear();
        if let Some((from, _)) = &mut self.source {
            if from.same_but_parts(b) {
                from.items.iter_mut().zip(&b.items).filter(|(o, n)| !Shared::same(o, n)).for_each(|(o, n)| o.clone_from(n));
                from.components.iter_mut().zip(&b.components).filter(|(o, n)| !Shared::same(o, n)).for_each(|(o, n)| o.clone_from(n));
            } else {
                from.clone_from(b);
            }
        }
        let edges = std::mem::take(&mut self.edges);
        self.shape_up(b);
        self.kept = match self.kept.take() {
            Some(Ok(mut kept)) => kept.reshape(self, b, edges != self.edges).then_some(Ok(kept)),
            // It may have come back.
            Some(Err(gpu::Plain::Far)) => None,
            other => other,
        };
        true
    }

    /// The primitives `b` draws otherwise, by their places; `None` when the places, the layers or
    /// the order of painting differ, or when so much changed that building again is quicker.
    fn changes(&self, b: &pcb::Board, special: bool) -> Option<Vec<(usize, Prim)>> {
        let (from, was) = self.source.as_ref()?;
        let flip = b.flip();
        if *was != special || from.flip() != flip || from.items.len() != b.items.len() || from.components.len() != b.components.len() {
            return None;
        }
        let mut out = vec![];
        for (i, (o, n)) in from.items.iter().zip(&b.items).enumerate().filter(|(_, (o, n))| !Shared::same(o, n)) {
            if o.id != n.id {
                return None;
            }
            out.push((i, (layer_of(&n.kind), n.kind.clone(), n.net)));
        }
        let tables = coppercraft_gerber::table::board_kinds(b);
        let parts: usize = b.components.iter().map(|c| c.footprint.items.len()).sum();
        if b.items.len() + tables.len() + parts != self.prims.len() {
            return None;
        }
        let mut at = b.items.len();
        for kind in tables {
            out.push((at, (layer_of(&kind), kind, None)));
            at += 1;
        }
        for (o, n) in from.components.iter().zip(&b.components) {
            if !Shared::same(o, n) {
                if o.id != n.id || !o.footprint.items.iter().map(|i| i.id).eq(n.footprint.items.iter().map(|i| i.id)) {
                    return None;
                }
                out.extend(n.footprint.items.iter().enumerate().map(|(k, i)| (at + k, board_draw::part_prim(n, i, flip, special))));
            }
            at += n.footprint.items.len();
        }
        out.retain(|(i, prim)| *prim != self.prims[*i]);
        let painted_alike = |(i, prim): &(usize, Prim)| self.prims[*i].0 == prim.0 && paint_group(&self.prims[*i].1) == paint_group(&prim.1);
        (out.len() <= self.prims.len() / 4 + 64 && out.iter().all(painted_alike)).then_some(out)
    }
}

#[cfg(test)]
mod tests;
