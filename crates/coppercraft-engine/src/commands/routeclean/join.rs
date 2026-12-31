//! After an edit, straight tracks of one net, layer and width that continue or overlap each other
//! where it changed something become one, as Smooth Selected Tracks does on request.

use super::auto::{line_box, only_near};
use super::{Joining, Near, Pads, gloss_pass, one_line};
use crate::{Sel, Session};
use coppercraft_drc::world::World;
use coppercraft_model::geom::{Point, Rect};
use coppercraft_model::pcb::{self, Kind, NetId};
use coppercraft_model::{Id, Project, Shared};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The edits after which tracks join. Not Break Track, Slice Tracks, paste or placing tracks by
/// hand: those are there to have the pieces.
const EDITS: &[&str] = &[
    "edit.delete",
    "edit.move.drag_track_end",
    "pcb.drag",
    "pcb.route",
    "pcb.route.diff_pair",
    "pcb.route.diff_pairs_all",
    "pcb.route.interactive",
    "pcb.route.re_route",
    "pcb.route.remove_loops",
    "pcb.route.tune_length",
    "pcb.route.unroute",
    "pcb.tools.equalize_net_lengths",
];

/// How far a joint may be off the line, in nanometres: what rounding to whole ones leaves. More
/// would move copper that is at its clearance.
const OFF: f64 = 5.0;

/// After the edit `id` of the project `before`: join the tracks, and have the selection and the
/// `result` name the ones that are left.
pub(crate) fn after_edit(before: &Project, s: &mut Session, id: &str, result: &mut Value) {
    if !EDITS.contains(&id) {
        return;
    }
    let mut all = BTreeMap::new();
    for k in 0..s.project.boards.len() {
        let now = &s.project.boards[k];
        let Some(old) = before.boards.iter().find(|o| o.id == now.id && !Shared::same(o, now)) else { continue };
        let Some(Joined { into, lines }) = joined(old, now) else { continue };
        let was = now.clone();
        let b = &mut *s.project.boards[k];
        b.items.retain(|i| !into.contains_key(&i.id.0));
        for i in &mut b.items {
            if let Some(kind) = lines.get(&i.id) {
                i.kind = kind.clone();
            }
        }
        let layers: Vec<pcb::Layer> = lines.values().filter_map(|k| if let Kind::Track { layer, .. } = k { Some(*layer) } else { None }).collect();
        coppercraft_pour::same_copper(&was, b, &layers);
        let mut seen = HashSet::new();
        s.selection.retain_mut(|x| match x {
            Sel::Board { board, id } if *board == k => {
                *id = *into.get(id).unwrap_or(id);
                seen.insert(*id)
            }
            _ => true,
        });
        all.extend(into);
    }
    if !all.is_empty() && result.is_object() {
        rename(result, &all);
        result["joined"] = json!(all.keys().collect::<Vec<_>>());
    }
}

/// Name in the `ids`, `changed` and `moved` of `result` the tracks that others are part of now.
fn rename(result: &mut Value, into: &BTreeMap<u64, u64>) {
    match result {
        Value::Array(v) => v.iter_mut().for_each(|x| rename(x, into)),
        Value::Object(m) => for (key, v) in m.iter_mut() {
            match (key.as_str(), v) {
                ("ids" | "changed" | "moved", Value::Array(ids)) if ids.iter().all(Value::is_u64) => {
                    let mut seen = HashSet::new();
                    ids.retain_mut(|x| {
                        let Some(id) = x.as_u64() else { return true };
                        let id = *into.get(&id).unwrap_or(&id);
                        *x = json!(id);
                        seen.insert(id)
                    });
                }
                // What was there before: those ids are gone, or (what a route pushed) were another shape.
                ("moved" | "removed" | "replaced", _) => {}
                (_, v) => rename(v, into),
            }
        },
        _ => {}
    }
}

struct Joined {
    /// The tracks that go, and the one each is part of.
    into: BTreeMap<u64, u64>,
    /// What the ones that stay become.
    lines: HashMap<Id, Kind>,
}

/// A net and the layer of it, or none for a via or pad, which may be on any.
type On = (NetId, Option<pcb::Layer>);

/// Where an item ends tracks: its ends, or all of a via or pad.
fn ends(k: &Kind) -> Vec<Rect> {
    let at = |p: Point, reach| Rect::new(p, p).inflate(reach);
    match k {
        Kind::Track { a, b, .. } => vec![at(*a, 1_000), at(*b, 1_000)],
        Kind::Arc { arc, .. } => vec![at(arc.start_point(), 1_000), at(arc.end_point(), 1_000)],
        Kind::Via(v) => vec![at(v.at, v.diameter / 2)],
        Kind::Pad(p) => vec![at(p.at, p.size.x.max(p.size.y))],
        _ => vec![],
    }
}

/// The routing of `b` that is not as it was on `old`, and that of `old` that is not as it is on `b`.
fn changed<'a>(old: &'a pcb::Board, b: &'a pcb::Board) -> [Vec<&'a pcb::Item>; 2] {
    // Most of a board is the same items in the same order.
    let (p, q) = (&old.items[..], &b.items[..]);
    let start = p.iter().zip(q).take_while(|(x, y)| Shared::same(x, y)).count();
    let (p, q) = (&p[start..], &q[start..]);
    let end = p.iter().rev().zip(q.iter().rev()).take_while(|(x, y)| Shared::same(x, y)).count();
    let (p, q) = (&p[..p.len() - end], &q[..q.len() - end]);
    let without = |these: &'a [Shared<pcb::Item>], those: &'a [Shared<pcb::Item>]| {
        let those: HashMap<Id, &Shared<pcb::Item>> = those.iter().map(|i| (i.id, i)).collect();
        let same = |i: &Shared<pcb::Item>| those.get(&i.id).is_some_and(|o| Shared::same(o, i) || (i.net == o.net && i.kind == o.kind));
        these.iter().filter(|i| i.net.is_some() && matches!(i.kind, Kind::Track { .. } | Kind::Arc { .. } | Kind::Via(_) | Kind::Pad(_)) && !same(i)).map(|i| &**i).collect()
    };
    [without(q, p), without(p, q)]
}

/// The tracks of `b` that the edit made of `old` lets join. None when there are none.
fn joined(old: &pcb::Board, b: &pcb::Board) -> Option<Joined> {
    let [now, was] = changed(old, b);
    let mut spots: HashMap<On, Vec<Rect>> = HashMap::new();
    for i in &was {
        let layer = if let Kind::Track { layer, .. } | Kind::Arc { layer, .. } = i.kind { Some(layer) } else { None };
        spots.entry((i.net?, layer)).or_default().extend(ends(&i.kind));
    }
    let spots: HashMap<On, Near> = spots.into_iter().map(|(n, r)| (n, Near::new(r, 0))).collect();
    let mut hot: HashSet<u64> = now.iter().filter(|i| matches!(i.kind, Kind::Track { .. })).map(|i| i.id.0).collect();
    let nets: HashSet<NetId> = now.iter().filter(|i| hot.contains(&i.id.0)).filter_map(|i| i.net).chain(spots.keys().map(|k| k.0)).collect();
    if nets.is_empty() {
        return None;
    }
    let vacated = |net: NetId, layer: pcb::Layer, p: Point| [None, Some(layer)].iter().any(|l| spots.get(&(net, *l)).is_some_and(|s| s.over(p).next().is_some()));
    // What a union or a tuning pattern holds together keeps its pieces, and a track what its Altium file says of it.
    let held: HashSet<u64> = b.unions.iter().flat_map(|u| &u.members).copied().chain(b.own_settings.iter().map(|o| o.id)).chain(b.tunings.iter().flat_map(|t| t.members())).chain(b.items.iter().filter(|i| b.is_locked(i.id)).map(|i| i.id)).map(|i| i.0).collect();
    let tracks: Vec<_> = b.items.iter().filter(|i| i.net.is_some_and(|n| nets.contains(&n)) && !held.contains(&i.id.0)).filter_map(|i| match i.kind {
        Kind::Track { layer: layer @ pcb::Layer::Copper(_), a, b, width } => Some((i.id.0, (i.net?, layer, width), [a, b])),
        _ => None,
    }).collect();
    // From the changed tracks on along their lines, to look at nothing else.
    let boxes = Near::new(tracks.iter().map(|t| Rect::new(t.2[0], t.2[1]).inflate(1_000)).collect(), 0);
    let mut seen: Vec<bool> = tracks.iter().map(|t| hot.contains(&t.0) || t.2.iter().any(|p| vacated(t.1.0, t.1.1, *p))).collect();
    let mut next: Vec<usize> = (0..tracks.len()).filter(|&t| seen[t]).collect();
    let mut lined = HashSet::new();
    while let Some(t) = next.pop() {
        let (_, like, line) = tracks[t];
        for o in boxes.touching(Rect::new(line[0], line[1]).inflate(1_000)) {
            if o != t && tracks[o].1 == like && one_line(line, tracks[o].2, OFF).is_some() {
                lined.extend([t, o]);
                if !std::mem::replace(&mut seen[o], true) {
                    next.push(o);
                }
            }
        }
    }
    if lined.is_empty() {
        return None;
    }
    let mut lined: Vec<usize> = lined.into_iter().collect();
    lined.sort_unstable();
    let area = Near::new(lined.iter().map(|&t| Rect::new(tracks[t].2[0], tracks[t].2[1]).inflate(tracks[t].1.2)).collect(), 0);
    let nets: std::collections::BTreeSet<NetId> = lined.iter().map(|&t| tracks[t].1.0).collect();
    let mut work = b.clone();
    work.items.retain(|i| match &i.kind {
        Kind::Pad(_) => true,
        Kind::Via(v) => i.net.is_some_and(|n| nets.contains(&n)) && !area.touching(Rect::new(v.at, v.at).inflate(v.diameter / 2)).is_empty(),
        k => i.net.is_some_and(|n| nets.contains(&n)) && line_box(k).is_some_and(|r| !area.touching(r).is_empty()),
    });
    only_near(&mut work, None, &area);
    let world = World::new(&work);
    let pads = Pads::of(&world);
    let old_ids: HashSet<Id> = old.items.iter().map(|i| i.id).collect();
    let mut into: BTreeMap<u64, u64> = BTreeMap::new();
    for net in nets {
        loop {
            let may = |ids: [u64; 2], layer: pcb::Layer, at: &[Point]| !ids.iter().any(|i| held.contains(i)) && (ids.iter().any(|i| hot.contains(i)) || at.iter().any(|p| vacated(net, layer, *p)));
            let gone = gloss_pass(&mut work, &pads, net, &Joining { may: &may, fresh: &|id| !old_ids.contains(&Id(id)), off: OFF, empty: &|_| false });
            if gone.is_empty() {
                break;
            }
            for (id, to) in gone.into_iter().filter_map(|(id, to)| Some((id, to?))) {
                into.values_mut().filter(|t| **t == id).for_each(|t| *t = to);
                into.insert(id, to);
                hot.insert(to);
            }
        }
    }
    let kept: HashSet<u64> = into.values().copied().collect();
    let lines = work.items.iter().filter(|i| kept.contains(&i.id.0)).map(|i| (i.id, i.kind.clone())).collect();
    (!into.is_empty()).then_some(Joined { into, lines })
}

#[cfg(test)]
mod tests;
