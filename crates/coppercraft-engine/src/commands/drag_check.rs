//! What a board drag must leave true: no net pulled apart, and no pair narrower than it was or
//! than its gap rule.

use crate::{Error, Result, Session};
use coppercraft_model::Shared;
use coppercraft_model::geom::{Point, segment_distance};
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use std::collections::{HashMap, HashSet};

type Wire = ((Point, Point), i64);

/// Refuse the drag whenever copper that hung together before hangs apart now.
pub(super) fn kept(before: &[(usize, Shared<Board>)], s: &Session) -> Result<()> {
    for (bi, was) in before {
        let Some(now) = s.project.boards.get(*bi) else { continue };
        let nets = changed_nets(was, now);
        if nets.is_empty() {
            continue;
        }
        if let Some([a, b]) = coppercraft_drc::parted(was, now, &nets) {
            let name = |r: &coppercraft_drc::ItemRef| super::pcb_route::message_name_of(now, r);
            return Err(Error::Refused(format!("the drag would pull {} off {}, leaving its net open: drag less far, or drag one piece at a time", name(&a), name(&b))));
        }
    }
    Ok(())
}

/// The nets of items that changed, appeared or went.
fn changed_nets(was: &Board, now: &Board) -> HashSet<NetId> {
    let old: HashMap<_, _> = was.items.iter().map(|i| (i.id, i)).collect();
    let new: HashMap<_, _> = now.items.iter().map(|i| (i.id, i)).collect();
    let mut nets = HashSet::new();
    for (id, i) in &old {
        if new.get(id).is_none_or(|j| j.kind != i.kind) {
            nets.extend(i.net);
            nets.extend(new.get(id).and_then(|j| j.net));
        }
    }
    for (id, i) in &new {
        if !old.contains_key(id) {
            nets.extend(i.net);
        }
    }
    nets
}

fn lines(b: &Board, net: NetId, layer: Layer) -> Vec<Wire> {
    b.items
        .iter()
        .filter(|i| i.net == Some(net))
        .flat_map(|i| match &i.kind {
            pcb::Kind::Track { layer: l, a, b, width } if *l == layer => vec![((*a, *b), *width)],
            pcb::Kind::Arc { layer: l, arc, width } if *l == layer => arc.flatten(coppercraft_route::ARC_TOLERANCE).windows(2).map(|w| ((w[0], w[1]), *width)).collect(),
            _ => vec![],
        })
        .collect()
}

/// The least room between the edges of the two halves on `layer`.
fn gap(b: &Board, p: &coppercraft_route::Pair, layer: Layer) -> f64 {
    let (a, n) = (lines(b, p.pos, layer), lines(b, p.neg, layer));
    let mut least = f64::INFINITY;
    for &((u, v), w) in &a {
        for &((x, y), z) in &n {
            least = least.min(segment_distance(u, v, x, y) - (w + z) as f64 / 2.0);
        }
    }
    least
}

/// The copper layers of either half of `p` that the drag can have touched.
fn pair_layers(was: &Board, now: &Board, p: &coppercraft_route::Pair) -> Vec<Layer> {
    let mut layers: Vec<Layer> = vec![];
    for b in [was, now] {
        for i in b.items.iter().filter(|i| i.net == Some(p.pos) || i.net == Some(p.neg)) {
            let layer = match &i.kind {
                pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } => *layer,
                _ => continue,
            };
            if layer.is_copper() && !layers.contains(&layer) {
                layers.push(layer);
            }
        }
    }
    layers
}

fn narrowed(before: f64, after: f64, rule: f64) -> Option<String> {
    if before <= 2.5 * rule.max(100_000.0) {
        return (after + 1_000.0 < before).then(|| format!("the drag would narrow the pair from {:.3} mm to {:.3} mm: drag less far, or drag its two halves together", before / 1e6, after / 1e6));
    }
    (after + 1_000.0 < rule).then(|| format!("the drag would take the pair to {:.3} mm, below its {:.3} mm gap rule: drag less far, or drag its two halves together", after / 1e6, rule / 1e6))
}

/// Why `now` has a pair nearer than it was (when coupled) or nearer than its rule, or none.
pub(super) fn pair_gap(was: &Board, now: &Board) -> Option<String> {
    for p in coppercraft_route::pairs(now) {
        for layer in pair_layers(was, now, &p) {
            let (before, after) = (gap(was, &p, layer), gap(now, &p, layer));
            if !before.is_finite() || !after.is_finite() {
                continue;
            }
            let rule = coppercraft_route::pair_rules(was, &p, Some(layer)).gap as f64;
            if let Some(why) = narrowed(before, after, rule) {
                return Some(format!("{}: {why}", p.name));
            }
        }
    }
    None
}
