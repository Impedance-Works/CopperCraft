//! Push Obstacles while dragging: after `pcb.drag` moves copper, other nets' tracks and vias that
//! it now runs into are pushed aside the way the interactive router shoves them, or the drag is
//! refused naming what will not move, or which two pieces of the drag itself would clash.

use super::board_mut;
use super::drag_track::ARC_SLACK;
use crate::{Error, Result, Session};
use coppercraft_drc::world::{Shape, distance};
use coppercraft_model::geom::Point;
use coppercraft_model::{Id, pcb};
use std::collections::{HashMap, HashSet};

/// Push other nets' copper clear of every track and via that changed since `before`; returns how
/// many lines and vias moved. What is pushed goes ahead of the drag `d`, as in Altium. With `apart`
/// tracks that stretched too close to another piece of the drag go round it, or it is refused. With
/// `arcs` other copper is pushed clear of the arcs that moved as well.
pub(super) fn push_changed(s: &mut Session, board: usize, was: &pcb::Board, d: Point, apart: bool, arcs: bool) -> Result<usize> {
    let before: HashMap<Id, &pcb::Kind> = was.items.iter().filter(|i| free(i)).map(|i| (i.id, &i.kind)).collect();
    let b = board_mut(s, board)?;
    let keep: Vec<coppercraft_route::Dragged> = b.items.iter().filter(|i| free(i) && before.get(&i.id) != Some(&&i.kind)).map(|i| (i.id, before.get(&i.id).and_then(|k| coppercraft_route::ends(k)))).collect();
    if keep.is_empty() {
        return Ok(0);
    }
    // One net alone cannot clash with itself.
    let net_of: HashMap<Id, _> = b.items.iter().map(|i| (i.id, i.net)).collect();
    let dragged_nets: HashSet<pcb::NetId> = keep.iter().filter_map(|(id, _)| net_of.get(id).copied().flatten()).collect();
    let gaps = pair_gaps(was, &dragged_nets);
    let apart = apart && keep.iter().any(|k| net_of[&k.0] != net_of[&keep[0].0]);
    let dragged = apart.then(|| b.clone());
    let arc = |i: &&pcb::Item| matches!(i.kind, pcb::Kind::Arc { .. });
    let bends: HashMap<Id, &pcb::Kind> = was.items.iter().map(|i| &**i).filter(arc).map(|i| (i.id, &i.kind)).collect();
    let turned = b.items.iter().map(|i| &**i).filter(arc).filter(|i| bends.get(&i.id) != Some(&&i.kind)).map(|i| (i.id, None));
    let keep: Vec<coppercraft_route::Dragged> = keep.into_iter().chain(turned).collect();
    let bent = if arcs { chords(was, board_mut(s, board)?) } else { [const { vec![] }; 3] };
    let n = push(s, board, &keep, &bent, d, false, &gaps)?;
    let Some(dragged) = dragged else { return Ok(n) };
    let Some(clash) = own_clash(was, board_mut(s, board)?, &before) else { return Ok(n) };
    // Two pieces of the drag are too close: once more, and what only stretched goes round the other.
    *board_mut(s, board)? = dragged;
    match push(s, board, &keep, &bent, d, true, &gaps) {
        Ok(n) if own_clash(was, board_mut(s, board)?, &before).is_none() => Ok(n),
        _ => Err(Error::Refused(clash)),
    }
}

/// The room each dragged net's pair keeps on each layer: the rule's gap, capped at the gap the two
/// halves had before the drag.
fn pair_gaps(was: &pcb::Board, dragged: &HashSet<pcb::NetId>) -> Vec<coppercraft_route::PairGap> {
    let mut out = vec![];
    for pair in coppercraft_route::pairs(was).iter().filter(|p| dragged.contains(&p.pos) || dragged.contains(&p.neg)) {
        let (pos, neg) = (lines(was, pair.pos), lines(was, pair.neg));
        for (&layer, p) in &pos {
            let Some(n) = neg.get(&layer) else { continue };
            let had = p.iter().flat_map(|p| n.iter().map(move |q| distance(p, q).0)).fold(f64::INFINITY, f64::min);
            let gap = coppercraft_route::pair_rules(was, pair, Some(layer)).gap.min(had.floor() as i64);
            out.push(coppercraft_route::PairGap { layer, nets: [pair.pos, pair.neg], gap });
        }
    }
    out
}

/// The tracks and arcs of `net`, by layer.
fn lines(b: &pcb::Board, net: pcb::NetId) -> HashMap<pcb::Layer, Vec<Shape>> {
    let mut out: HashMap<_, Vec<_>> = HashMap::new();
    for i in b.items.iter().filter(|i| i.net == Some(net)) {
        match &i.kind {
            pcb::Kind::Track { layer, a, b, width } => out.entry(*layer).or_default().push(Shape::capsule(*a, *b, *width)),
            pcb::Kind::Arc { layer, arc, width } => out.entry(*layer).or_default().extend(arc.flatten(coppercraft_route::ARC_TOLERANCE).windows(2).map(|w| Shape::capsule(w[0], w[1], *width))),
            _ => {}
        }
    }
    out
}

/// The arcs of `b` that are not where they were in `was`, as tracks along them with ids of their own.
/// Going round many short lines is more than a push tries: then as fewer, wider ones.
fn chords(was: &pcb::Board, b: &pcb::Board) -> [Vec<pcb::Item>; 3] {
    let before: HashMap<Id, &pcb::Kind> = was.items.iter().map(|i| (i.id, &i.kind)).collect();
    // The part of a half turn that stays is a new arc, but no copper is there that was not before.
    let had = |new: &pcb::Item| if let pcb::Kind::Arc { layer, arc, width } = &new.kind {
        was.items.iter().any(|i| i.net == new.net && matches!(&i.kind, pcb::Kind::Arc { layer: l, arc: a, width: w } if (l, w, a.centre, a.radius) == (layer, width, arc.centre, arc.radius) && a.covers(arc.start + arc.sweep / 2.0)))
    } else { false };
    let bent: Vec<_> = b.items.iter().filter(|i| before.get(&i.id) != Some(&&i.kind) && !had(i)).filter_map(|i| if let pcb::Kind::Arc { layer, arc, width } = &i.kind { Some((i.net, *layer, arc, *width)) } else { None }).collect();
    [1, 5, 15].map(|k| {
        let slack = k * ARC_SLACK;
        let lines = bent.iter().flat_map(|&(net, layer, arc, width)| arc.flatten(slack).windows(2).map(|w| (net, pcb::Kind::Track { layer, a: w[0], b: w[1], width: width + 2 * slack })).collect::<Vec<_>>());
        lines.enumerate().map(|(k, (net, kind))| pcb::Item { id: Id(u64::MAX - k as u64), origin: None, net, kind }).collect()
    })
}

/// Push what is in the way of `keep` and of the lines of the first of `bent` that finds room, which are not on the board; `apart` as for [`coppercraft_route::push_aside`].
fn push(s: &mut Session, board: usize, keep: &[coppercraft_route::Dragged], bent: &[Vec<pcb::Item>; 3], d: Point, apart: bool, gaps: &[coppercraft_route::PairGap]) -> Result<usize> {
    let b = board_mut(s, board)?;
    let aside = |bent: &[pcb::Item]| {
        let all: Vec<_> = keep.iter().copied().chain(bent.iter().map(|i| (i.id, None))).collect();
        let with = if bent.is_empty() { None } else { Some(pcb::Board { items: b.items.iter().cloned().chain(bent.iter().cloned().map(Into::into)).collect(), ..b.clone() }) };
        coppercraft_route::push_aside_with(with.as_ref().unwrap_or(b), &all, d, apart, gaps)
    };
    let mut moved = aside(&bent[0]);
    for wider in bent[1..].iter().filter(|w| !w.is_empty()) {
        moved = moved.or_else(|why| aside(wider).map_err(|_| why));
    }
    let moved = moved.map_err(|r| {
        let what = r.map_or_else(|| "the board edge or a keepout".to_string(), |r| super::pcb_route::message_name_of(b, &r));
        Error::Refused(format!("{what} is in the way and cannot be pushed (pads, parts, locked copper and the board edge never move): drag less far, or turn Push Obstacles off with Shift+R"))
    })?;
    let n = moved.len();
    let ch = coppercraft_route::Proposal { net: None, tracks: vec![], arcs: vec![], vias: vec![], moved, blocked: vec![], reached: true, end: Point::ZERO, layer: pcb::Layer::Copper(0) };
    let ids: Vec<Id> = (0..ch.ids_needed()).map(|_| s.project.new_id()).collect();
    ch.apply(board_mut(s, board)?, &mut ids.into_iter());
    Ok(n)
}

/// Why the drag from `was` (its tracks and vias: `before`) to `b` cannot stay: two pieces that it
/// brought too close to each other. Asked after the push, which may have made room between them.
fn own_clash(was: &pcb::Board, b: &pcb::Board, before: &HashMap<Id, &pcb::Kind>) -> Option<String> {
    let after: HashMap<Id, &pcb::Kind> = b.items.iter().filter(|i| free(i)).map(|i| (i.id, &i.kind)).collect();
    // What the drag used up counts too, as it may have had the fault before.
    let changed = after.keys().chain(before.keys()).copied().filter(|id| after.get(id) != before.get(id)).collect();
    let (p, q) = coppercraft_route::new_clash(was, b, &changed)?;
    let name = |id: Id| format!("{}{}", if before.contains_key(&id) { "" } else { "the new " }, super::pcb_route::message_name_of(b, &coppercraft_route::ItemRef::Item(id)));
    Some(format!("{} and {} both move or stretch in this drag and would end up too close to each other or touching: drag less far, or drag one net at a time", name(p), name(q)))
}

fn free(i: &pcb::Item) -> bool {
    matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Via(_))
}
