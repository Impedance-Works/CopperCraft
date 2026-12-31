//! Where a board's copper goes when its layer stack changes: every command that sets the copper
//! layers moves what is on them through here.

use super::stackup_apply::{Blocker, in_the_way, is_cu};
use crate::{Error, Result};
use coppercraft_model::copper::position;
use coppercraft_model::impedance::ImpedanceProfile;
use coppercraft_model::pcb::{self, Layer, LayerStack, StackLayer};

/// The copper rows of `stack`, top to bottom.
pub(super) fn copper_rows(stack: &LayerStack) -> Vec<&StackLayer> {
    stack.layers.iter().filter(|l| is_cu(l)).collect()
}

/// What `stack` calls its copper layers; a board with no stack has two.
fn labels(stack: &LayerStack) -> Vec<Layer> {
    let mut out: Vec<Layer> = copper_rows(stack).iter().enumerate().map(|(i, l)| l.layer.unwrap_or(Layer::Copper(i as u8))).collect();
    (out.len()..2).for_each(|i| out.push(Layer::Copper(i as u8)));
    out
}

/// For each of `m` new copper layers, which of the `n` old ones it is: the outer layers stay outside,
/// an inner one stays in its place, and new ones go in above the bottom.
pub(super) fn by_count(n: usize, m: usize) -> Vec<Option<usize>> {
    (0..m).map(|i| if i + 1 == m { Some(n - 1) } else { Some(i).filter(|i| i + 1 < n) }).collect()
}

/// The same for new layers called `names`: an inner layer goes where its name goes. A name the board
/// does not have renames the layer in that place, unless that one is named elsewhere.
pub(super) fn by_names(stack: &LayerStack, names: &[&str]) -> Vec<Option<usize>> {
    let (old, m) = (copper_rows(stack), names.len());
    let n = old.len().max(2);
    let mut named: Vec<Option<usize>> = vec![];
    for (i, name) in names.iter().enumerate() {
        let inner = i > 0 && i + 1 < m;
        named.push((1..n - 1).find(|&p| inner && old[p].name.eq_ignore_ascii_case(name) && !named.contains(&Some(p))));
    }
    by_count(n, m).into_iter().zip(&named).map(|(place, name)| name.or(place.filter(|p| !named.contains(&Some(*p))))).collect()
}

/// The copper layers of a board before and after a change.
pub(super) struct Moves {
    old: Vec<Layer>,
    new: Vec<Layer>,
    /// For each old layer, its place in the new stack; none when it is dropped.
    to: Vec<Option<usize>>,
}

impl Moves {
    /// `from` says which old layer each of the `new` ones is ([`by_count`], [`by_names`]).
    pub(super) fn new(b: &pcb::Board, from: &[Option<usize>], new: Vec<Layer>) -> Moves {
        let old = labels(&b.stack);
        let to = (0..old.len()).map(|p| from.iter().position(|f| *f == Some(p))).collect();
        Moves { old, new, to }
    }

    /// From `b`'s stack to `stack`, by their layer counts.
    pub(super) fn onto(b: &pcb::Board, stack: &LayerStack) -> Moves {
        let new = labels(stack);
        Moves::new(b, &by_count(b.stack.copper_count().max(2), new.len()), new)
    }

    /// How many layers there are afterwards.
    pub(super) fn count(&self) -> usize {
        self.new.len()
    }

    /// The old place of `l`; a bottom-side part (`mirror`) counts its layers from the bottom.
    pub(super) fn place(&self, l: Layer, mirror: bool) -> Option<usize> {
        position(&self.old, l).map(|p| if mirror { self.old.len() - 1 - p } else { p })
    }

    /// Whether the layer in old place `p` is dropped.
    pub(super) fn drops(&self, p: usize) -> bool {
        self.to[p].is_none()
    }

    /// What `l` is called afterwards; none when it is dropped. A layer the old stack does not have
    /// stays as it is, so adding it back mends it.
    fn layer(&self, l: Layer, mirror: bool) -> Option<Layer> {
        let Some(p) = self.place(l, mirror) else { return Some(l) };
        let q = self.to[p]?;
        let q = if mirror { self.new.len() - 1 - q } else { q };
        Some(if position(&self.new, l) == Some(q) { l } else { self.new[q] })
    }

    fn inner(&self, l: Layer) -> bool {
        position(&self.new, l).is_none_or(|q| q > 0 && q + 1 < self.new.len())
    }
}

/// The impedance profiles of `b` afterwards: their layer settings follow the layers. One for a
/// dropped layer goes; so does one that used a dropped layer as a reference, unless it only turns
/// its layer off.
pub(super) fn follow(b: &pcb::Board, moves: &Moves) -> Vec<ImpedanceProfile> {
    let mut out = b.impedance.clone();
    for p in &mut out {
        p.layers.retain_mut(|x| {
            let Some(layer) = moves.layer(x.layer, false) else { return false };
            x.layer = layer;
            let refs = [x.top_ref, x.bottom_ref];
            let now = refs.map(|r| r.and_then(|r| moves.layer(r, false)));
            let whole = refs.iter().zip(&now).all(|(a, b)| a.is_some() == b.is_some());
            (x.top_ref, x.bottom_ref) = if whole { (now[0], now[1]) } else { (None, None) };
            whole || x.off
        });
    }
    out
}

/// Move the copper of `b`, free and in its footprints, and all that names a copper layer. Copper on a
/// layer that is dropped is refused; `refusal` says why, and what to do about it.
pub(super) fn carry(b: &mut pcb::Board, moves: &Moves, refusal: impl Fn(&pcb::Board, &[Blocker]) -> (String, String)) -> Result<()> {
    let blocked = in_the_way(b, moves);
    if !blocked.is_empty() {
        let (why, fix) = refusal(b, &blocked);
        return Err(Error::Refused(format!("{why} {fix}")));
    }
    // Items and parts are shared: copy one only when one of its layers changes.
    let changes = |it: &pcb::Item, mirror: bool| it.kind.layers().into_iter().flatten().any(|l| moves.layer(l, mirror) != Some(l));
    let shift = |it: &mut pcb::Item, mirror: bool| it.kind.layers_mut().into_iter().for_each(|l| *l = moves.layer(*l, mirror).unwrap_or(*l));
    for it in b.items.iter_mut().chain(&mut b.shelved).filter(|it| changes(it, false)) {
        shift(it, false);
    }
    for c in b.components.iter_mut().filter(|c| c.footprint.items.iter().any(|it| changes(it, c.bottom()))) {
        let mirror = c.bottom();
        c.footprint.items.iter_mut().for_each(|it| shift(it, mirror));
    }
    b.impedance = follow(b, moves);
    if let Some(o) = &mut b.options {
        o.hidden_layers = o.hidden_layers.iter().filter_map(|l| moves.layer(*l, false)).collect();
    }
    // Removed pad shapes are on inner layers. One whose layer is dropped, or becomes an outer one, is
    // forgotten: the pad there is a full one.
    for s in &mut b.stripped {
        s.layers = s.layers.iter().filter_map(|l| moves.layer(*l, false)).filter(|l| moves.inner(*l)).collect();
    }
    b.stripped.retain(|s| !s.layers.is_empty());
    Ok(())
}
