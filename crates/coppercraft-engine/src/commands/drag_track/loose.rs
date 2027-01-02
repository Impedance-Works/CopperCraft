//! Picked tracks or arcs of a differential pair that are no single stretch: they move whole, as
//! anything selected does, as far as there is room. So do the two vias of a pair.

use coppercraft_model::geom::{Point, Rect};
use coppercraft_model::{Id, Shared, pcb};
use coppercraft_route::{Room, extent};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

use super::{Check, Line, STILL, half, in_the_way, pair, scaled, via_lead};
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
        let narrowed = half(Some(own), Some(net)).and_then(|h| room.narrowed(like.id, (was_, now_), &gone, h, (pair::most(own.1), pair::SLACK))).map(Some);
        if let Some(it) = narrowed.or_else(|| room.blocker(like.id, was_, now_, &gone, push)) {
            return Some(in_the_way(room.board(), it.as_ref()));
        }
    }
    // Coupled halves keep their gap; ones farther apart may come as close as the rules allow.
    let had = pair::gap(&before);
    let floor = if had <= pair::most(own.1) { had } else { own.1 as f64 };
    (pair::gap(&after) + pair::SLACK < floor).then(|| "the two halves of the pair would come too close to each other any farther: drag one of them at a time".into())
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
    tried(s, board, room.board().clone(), d, |s, d| {
        let out = go(s, d)?;
        Ok(blocker(&room, &s.project.boards[board].items, layer, check, (nets, gap)).map_or(Ok(out), Err))
    }).map(Some)
}

/// Move with `go` as much of `d` as fits, trying on `few`, the copper nearby, in the place of the
/// board; then write what moved to the whole of it.
fn tried(s: &mut Session, board: usize, few: pcb::Board, d: Point, go: impl Fn(&mut Session, Point) -> Result<std::result::Result<Value, String>>) -> Result<Value> {
    let (few, next) = (Shared::new(few), s.project.next_id);
    let whole = std::mem::replace(&mut s.project.boards[board], few.clone());
    let mut to = |t: f64| -> Result<std::result::Result<Value, String>> {
        (s.project.boards[board], s.project.next_id) = (few.clone(), next);
        go(s, scaled(d, t))
    };
    let out = farthest(d, &mut to);
    let near = std::mem::replace(&mut s.project.boards[board], whole);
    let out = out?;
    if out["moved"] == 0 {
        s.project.next_id = next;
        return Ok(out);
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
    Ok(out)
}

/// The via of the other half of the pair that via `id` is one of, and the pair's name: the nearest
/// of that net through the same layers, no farther off than three via widths, that has none of this
/// net nearer.
fn twin(b: &pcb::Board, pairs: &pair::Pairs, id: Id) -> Option<(Id, String)> {
    let via = |i: &pcb::Item| if let pcb::Kind::Via(v) = &i.kind { Some(v.clone()) } else { None };
    let own = b.items.iter().find(|i| i.id == id)?;
    let (v, net) = (via(own)?, own.net?);
    let (name, other) = pairs.twin_of(net)?;
    let nearest = |from: &pcb::Via, of: pcb::NetId| {
        let same = b.items.iter().filter(|i| i.net == Some(of)).filter_map(|i| Some((i.id, via(i)?))).filter(|(_, w)| (w.from, w.to) == (from.from, from.to));
        same.min_by(|x, y| x.1.at.distance(from.at).total_cmp(&y.1.at.distance(from.at)))
    };
    let (j, w) = nearest(&v, other)?;
    let close = w.at.distance(v.at) <= 3.0 * v.diameter.max(w.diameter) as f64;
    (close && nearest(&w, net)?.0 == id).then_some((j, name))
}

/// Drag the via `picks` of `board`, and the other via of its pair when not among them, by `d`, the
/// tracks of both leaving them at 45 degrees; both stop where either runs out of room. None when
/// `picks` are no via of a pair, or there is no clean shape for the tracks there.
pub(in crate::commands) fn drag_vias(s: &mut Session, board: usize, pairs: &pair::Pairs, picks: &[Id], d: Point, check: Check) -> Result<Option<Value>> {
    let Some(b) = s.project.boards.get(board) else { return Ok(None) };
    let Some((other, name)) = picks.first().and_then(|&id| twin(b, pairs, id)) else { return Ok(None) };
    if !picks[1..].iter().all(|&p| p == other) {
        return Ok(None);
    }
    let both = [picks[0], other];
    let mine = |i: &&pcb::Item| both.contains(&i.id);
    let nets: Vec<pcb::NetId> = b.items.iter().map(|i| &**i).filter(mine).filter_map(|i| i.net).collect();
    let Ok(nets) = <[pcb::NetId; 2]>::try_from(nets) else { return Ok(None) };
    let gap = pairs.gap(b, nets[0]);
    // Both vias and all that is on them, where they are and where they are asked to go.
    let ours: Vec<Rect> = b.items.iter().filter(|i| i.net.is_some_and(|n| nets.contains(&n))).filter_map(|i| extent(&i.kind)).collect();
    let near: Vec<Rect> = b.items.iter().map(|i| &**i).filter(mine).filter_map(|i| extent(&i.kind)).collect();
    let hull = ours.into_iter().filter(|r| near.iter().any(|n| n.intersects(r))).reduce(Rect::union);
    let Some(room) = hull.and_then(|h| Room::through(b, &[((h.min, h.max), 0), ((h.min + d, h.max + d), 0)])) else { return Ok(None) };
    let unclean = std::cell::Cell::new(false);
    let mut out = tried(s, board, room.board().clone(), d, |s, d| {
        let (mut followed, mut added) = (0, 0);
        if unclean.get() {
            return Ok(Err(String::new()));
        }
        for id in both {
            let Some((f, a)) = via_lead::move_via(s, board, id, d) else {
                unclean.set(true);
                return Ok(Err("the tracks would have no clean way to the vias any farther".into()));
            };
            (followed, added) = (followed + f, added + a);
        }
        let out = json!({"moved": 2, "tracks_followed": followed, "tracks_added": added});
        Ok(clash(&room, &s.project.boards[board].items, both, (nets, gap), check).map_or(Ok(out), Err))
    })?;
    // No room for the partner stops both; no clean shape leaves it where it is.
    if unclean.get() {
        return Ok(None);
    }
    out["pair"] = json!(name);
    Ok(Some(out))
}

/// What a move of the vias `both` of a pair brings too close to it, from the copper of `room` to `now`.
fn clash(room: &Room, now: &Items, both: [Id; 2], own: ([pcb::NetId; 2], i64), check: Check) -> Option<String> {
    if check == Check::No {
        return None;
    }
    let was = &room.board().items;
    let layers: BTreeSet<pcb::Layer> = changed(was, now).filter_map(|i| if let pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } = now[i].kind { Some(layer) } else { None }).collect();
    let tracks = layers.into_iter().filter(|l| l.is_copper()).find_map(|layer| blocker(room, now, layer, check, own));
    tracks.or_else(|| {
        let gone: HashSet<Id> = changed(was, now).map(|i| now[i].id).collect();
        let push = (check == Check::Fixed).then_some(&own.0[..]);
        both.iter().find_map(|&id| {
            let Some(pcb::Kind::Via(v)) = now.iter().find(|i| i.id == id).map(|i| &i.kind) else { return None };
            room.via_blocker(id, v.at, &gone, push).map(|it| in_the_way(room.board(), it.as_ref()))
        })
    })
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
