//! Picked tracks or arcs of a differential pair that are no single stretch: they move whole, as
//! anything selected does, as far as there is room.

use coppercraft_model::geom::{Point, Rect};
use coppercraft_model::{Id, Shared, pcb};
use coppercraft_route::{Room, extent};
use serde_json::{Value, json};
use std::collections::HashSet;

use super::{Check, Line, STILL, half, in_the_way, pair, scaled};
use crate::{Result, Session};

type Copper = Vec<(Line, i64)>;
type Items = [Shared<pcb::Item>];

/// The tracks and arcs of `net` and `layer` among `items`.
fn lines<'a>(items: impl Iterator<Item = &'a Shared<pcb::Item>>, net: pcb::NetId, layer: pcb::Layer) -> Copper {
    items.filter(|i| i.net == Some(net)).flat_map(|i| match &i.kind {
        pcb::Kind::Track { layer: l, a, b, width } if *l == layer => vec![((*a, *b), *width)],
        pcb::Kind::Arc { layer: l, arc, width } if *l == layer => arc.flatten(coppercraft_route::ARC_TOLERANCE).windows(2).map(|w| ((w[0], w[1]), *width)).collect(),
        _ => vec![],
    }).collect()
}

/// Where in `now` there is something else than in `was`, new items at the end too: a move takes none away.
fn changed<'a>(was: &'a Items, now: &'a Items) -> impl Iterator<Item = usize> + Clone + 'a {
    (0..now.len()).filter(|&i| was.get(i).is_none_or(|w| !Shared::same(w, &now[i]) && w.kind != now[i].kind))
}

/// How far apart two halves are still watched: picked tracks of one may not come any closer to the
/// other than they were, however wide the rules let the pair run.
const NEAR: i64 = 10_000_000;

/// What the move from `was`, the copper of `room`, to `now` brings too close to either half, or the
/// halves to each other.
fn blocker(room: &Room, now: &Items, layer: pcb::Layer, check: Check, own: ([pcb::NetId; 2], i64)) -> Option<String> {
    let (nets, was) = (own.0, &room.board().items);
    let changed = changed(was, now);
    let gone: HashSet<Id> = changed.clone().map(|i| now[i].id).collect();
    let before = nets.map(|n| lines(changed.clone().filter_map(|i| was.get(i)), n, layer));
    let after = nets.map(|n| lines(changed.clone().map(|i| &now[i]), n, layer));
    for (net, (was_, now_)) in nets.into_iter().zip(before.iter().zip(&after)) {
        let Some(like) = was.iter().find(|i| i.net == Some(net) && gone.contains(&i.id)) else { continue };
        let push = (check == Check::Fixed).then_some(&nets[..]);
        let narrowed = half(Some(own), Some(net)).and_then(|(net, _)| room.narrowed(like.id, (was_, now_), &gone, (net, NEAR), pair::SLACK)).map(Some);
        if let Some(it) = narrowed.or_else(|| room.blocker(like.id, was_, now_, &gone, push)) {
            return Some(in_the_way(room.board(), it.as_ref()));
        }
    }
    (pair::gap(&after) + pair::SLACK < pair::gap(&before)).then(|| "the two halves of the pair would come too close to each other any farther: drag one of them at a time".into())
}

/// The copper round all that a move of the items `at` of `b` by `d` can reach: they and what touches them.
fn around(b: &pcb::Board, at: &[usize], layer: pcb::Layer, net: impl Fn(&pcb::Item) -> bool, d: Point) -> Option<Room> {
    let picked: Vec<Rect> = at.iter().filter_map(|&i| extent(&b.items[i].kind)).collect();
    let touching = b.items.iter().filter(|i| net(i)).filter_map(|i| extent(&i.kind)).filter(|r| picked.iter().any(|p| p.intersects(r)));
    let hull = touching.reduce(Rect::union)?;
    Room::new(b, layer, &[((hull.min, hull.max), 0), ((hull.min + d, hull.max + d), 0)])
}

/// Drag the tracks and arcs `picks` of `board` by `d` with `go`, as far as there is room; None when they
/// are not all of one pair on one layer. Every try is made on the copper nearby alone, whatever the
/// size of the board, so that a preview ends where the drag does.
pub(in crate::commands) fn drag_loose(s: &mut Session, board: usize, pairs: &pair::Pairs, picks: &[Id], d: Point, check: Check, go: impl Fn(&mut Session, Point) -> Result<Value>) -> Result<Option<Value>> {
    let Some(b) = s.project.boards.get(board) else { return Ok(None) };
    let Some(at) = picks.iter().map(|id| b.items.iter().position(|i| i.id == *id)).collect::<Option<Vec<_>>>() else { return Ok(None) };
    let layer_of = |i: usize| if let pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } = &b.items[i].kind { Some(*layer) } else { None };
    let Some((layer, (_, nets, gap))) = at.first().and_then(|i| Some((layer_of(*i)?, pair::pair_of(b, pairs, *i)?))) else { return Ok(None) };
    let ours = |i: &pcb::Item| i.net.is_some_and(|n| nets.contains(&n));
    if at.iter().any(|&i| layer_of(i) != Some(layer) || !ours(&b.items[i])) {
        return Ok(None);
    }
    let Some(room) = around(b, &at, layer, ours, d) else { return Ok(None) };
    let (few, next) = (Shared::new(room.board().clone()), s.project.next_id);
    let whole = std::mem::replace(&mut s.project.boards[board], few.clone());
    let mut to = |t: f64| -> Result<std::result::Result<Value, String>> {
        (s.project.boards[board], s.project.next_id) = (few.clone(), next);
        let out = go(s, scaled(d, t))?;
        Ok(blocker(&room, &s.project.boards[board].items, layer, check, (nets, gap)).map_or(Ok(out), Err))
    };
    let out = farthest(d, &mut to);
    let near = std::mem::replace(&mut s.project.boards[board], whole);
    let out = out?;
    if out["moved"] == 0 {
        s.project.next_id = next;
        return Ok(Some(out));
    }
    // Only what moved is written: a copy of the rest would count as an edit of it.
    let mut moved: Vec<_> = changed(&few.items, &near.items).map(|i| near.items[i].clone()).collect();
    let items = &mut s.project.boards[board].items;
    for item in items.iter_mut() {
        if let Some(k) = moved.iter().position(|m| m.id == item.id) {
            *item = moved.remove(k);
        }
    }
    items.append(&mut moved);
    Ok(Some(out))
}

/// Move by `d` with `to`, or as much of it as fits, to 1 um.
fn farthest(d: Point, to: &mut impl FnMut(f64) -> Result<std::result::Result<Value, String>>) -> Result<Value> {
    let mut why = match to(1.0)? {
        Ok(out) => return Ok(out),
        Err(why) => why,
    };
    let (mut good, mut bad) = (0.0, 1.0);
    while (bad - good) * d.length() > STILL {
        let t = f64::midpoint(good, bad);
        match to(t)? {
            Ok(_) => good = t,
            Err(w) => (bad, why) = (t, w),
        }
    }
    if scaled(d, good).length() <= STILL {
        return Ok(json!({"moved": 0, "note": why}));
    }
    let mut out = to(good)?.unwrap_or_default();
    out["note"] = json!(format!("stopped short: {why}"));
    Ok(out)
}
