//! The two halves of a differential pair dragged as one, their gap and widths kept.

use coppercraft_model::geom::{Point, distance_to_segment, pt, segment_distance};
use coppercraft_model::pairs::{Pair, diff_pairs};
use coppercraft_model::pcb;
use std::cell::RefCell;
use std::collections::HashMap;

use super::super::drag::TOUCH;
use super::corner::chords;
use super::joint::{Whole, joint};
use super::{Line, Plan, Port, Side, Slide};

/// Rounding of the corners, which the gap may lose.
pub(super) const SLACK: f64 = 10.0;

/// Tracks whose distances to a line differ by less than this are on one line.
pub(super) const LEVEL: f64 = 1_000.0;

/// The other half of a dragged track's pair.
pub(in crate::commands) struct Half {
    /// The track beside it.
    pub(in crate::commands) id: u64,
    /// The pair's name.
    pub(in crate::commands) name: String,
}

/// The pairs of a board, and the gaps the rules ask for once looked up: a mouse step asks a few times,
/// and that takes a while on a board of many nets and rules.
#[derive(Default)]
pub(in crate::commands) struct Pairs {
    all: Vec<Pair>,
    gaps: RefCell<HashMap<(pcb::NetId, pcb::Layer), i64>>,
}

impl Pairs {
    pub(in crate::commands) fn of(b: &pcb::Board) -> Pairs {
        Pairs { all: diff_pairs(b), gaps: RefCell::default() }
    }

    pub(in crate::commands) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The name of the pair `net` is one half of, and the other half.
    pub(super) fn twin_of(&self, net: pcb::NetId) -> Option<(String, pcb::NetId)> {
        let pair = self.all.iter().find(|p| p.pos == net || p.neg == net)?;
        Some((pair.name.clone(), if pair.pos == net { pair.neg } else { pair.pos }))
    }

    /// The gap the rules ask for in the pair of `net`, on the top layer.
    pub(super) fn gap(&self, b: &pcb::Board, net: pcb::NetId) -> i64 {
        let Some(pair) = self.all.iter().find(|p| p.pos == net || p.neg == net) else { return 0 };
        let top = pcb::Layer::Copper(0);
        *self.gaps.borrow_mut().entry((pair.pos, top)).or_insert_with(|| coppercraft_route::pair_rules(b, pair, Some(top)).gap)
    }
}

/// The pair that the track or arc `i` is one half of: its name, the nets with that of `i` first, and the
/// gap the rules ask for.
pub(super) fn pair_of(b: &pcb::Board, pairs: &Pairs, i: usize) -> Option<(String, [pcb::NetId; 2], i64)> {
    let layer = match &b.items[i].kind {
        pcb::Kind::Track { layer, a, b, .. } if a != b => *layer,
        pcb::Kind::Arc { layer, .. } => *layer,
        _ => return None,
    };
    let net = b.items[i].net.filter(|_| layer.is_copper())?;
    let pair = pairs.all.iter().find(|p| p.pos == net || p.neg == net)?;
    let other = if pair.pos == net { pair.neg } else { pair.pos };
    let gap = *pairs.gaps.borrow_mut().entry((pair.pos, layer)).or_insert_with(|| coppercraft_route::pair_rules(b, pair, Some(layer)).gap);
    Some((pair.name.clone(), [net, other], gap))
}

/// How far apart the halves can be: farther off than two and a half times the gap they are not coupled.
pub(super) fn most(gap: i64) -> f64 {
    2.5 * gap.max(100_000) as f64
}

/// The track that runs beside track `i` as the other half of its pair.
pub(in crate::commands) fn partner(b: &pcb::Board, pairs: &Pairs, lands: &[Port], i: usize) -> Option<Half> {
    let (name, [_, other], rule) = pair_of(b, pairs, i)?;
    let pcb::Kind::Track { a, b: e, .. } = b.items[i].kind else { return None };
    let (j, gap, _) = beside(b, i, &[(a, e)], other).min_by(|x, y| x.1.total_cmp(&y.1))?;
    if gap > most(rule) {
        return None;
    }
    // Two crests that face opposite ways are not the two halves of one coupled bump.
    if let (CrestCheck::Ok(own), CrestCheck::Ok(theirs)) = (crest_top(b, lands, i), crest_top(b, lands, j))
        && !same_way(own.leg, theirs.leg)
    {
        return None;
    }
    Some(Half { id: b.items[j].id.0, name })
}

/// What moves as one when the `picks` (one or two items) are parts of a pair with length matching
/// bumps on it, with the pair's name; or why nothing can. The order of the picks is no matter.
/// `lands` are the pads and vias of the board.
pub(in crate::commands) fn bumpy(b: &pcb::Board, pairs: &Pairs, lands: &[Port], picks: &[usize]) -> Option<(String, Result<Whole, String>)> {
    let mut order = picks.to_vec();
    order.sort_unstable_by_key(|&i| b.items[i].id);
    order.dedup();
    let whole = order.iter().find_map(|&i| {
        let (name, nets, gap) = pair_of(b, pairs, i)?;
        Some((name, joint(b, lands, i, nets, most(gap))?))
    });
    let (name, (whole, beyond)) = whole?;
    let has = |all: &[usize]| order.iter().all(|i| all.contains(i));
    match whole {
        Ok(w) if has(&w.items()) => Some((name, Ok(w))),
        Err(why) if has(&beyond) => Some((name, Err(why))),
        _ if has(&beyond) => Some((name, Err("a via, pad or branch lies between the two picked tracks, and a pair moves only up to there: drag one of them at a time".into()))),
        _ => None,
    }
}

/// The two crests of a coupled U-shaped bump on a pair, moved together so both heights keep to the
/// requested displacement and their feet stay where they are.
pub(in crate::commands) struct Crests {
    pub(in crate::commands) items: [u64; 2],
}

struct Crest {
    item: usize,
    ends: [Point; 2],
    /// Both legs' directions from the crest to their feet, added up so the sign does not depend on
    /// which end comes first.
    leg: Point,
}

enum CrestCheck {
    Not,
    Ok(Crest),
    Unsafe(String),
}

fn close(p: Point, q: Point) -> bool {
    (p.x - q.x).abs() <= TOUCH && (p.y - q.y).abs() <= TOUCH
}

fn inside(q: Point, a: Point, b: Point) -> bool {
    distance_to_segment(q, a, b) < 1.0 && !close(q, a) && !close(q, b)
}

fn nearest(q: Point, a: Point, b: Point) -> Point {
    let d = b - a;
    let len2 = d.dot(d) as f64;
    if len2 == 0.0 {
        return a;
    }
    let t = ((q - a).dot(d) as f64 / len2).clamp(0.0, 1.0);
    a + pt((d.x as f64 * t).round() as i64, (d.y as f64 * t).round() as i64)
}

/// The crest of a U-shaped length matching bump at `i`: its two straight legs, joined to the rest of
/// the net at fixed feet, and no branch, pad or via on the crest or either leg.
fn crest_top(b: &pcb::Board, lands: &[Port], i: usize) -> CrestCheck {
    let pcb::Kind::Track { layer, a, b: e, .. } = b.items[i].kind else { return CrestCheck::Not };
    if !layer.is_copper() || a == e {
        return CrestCheck::Not;
    }
    let Some(net) = b.items[i].net else { return CrestCheck::Not };
    let ends = [a, e];
    let touching = |q: Point| -> Vec<usize> {
        b.items.iter().enumerate().filter_map(|(j, item)| {
            if j == i || item.net != Some(net) {
                return None;
            }
            match &item.kind {
                pcb::Kind::Track { layer: l, a: p, b: r, .. } if *l == layer && (close(*p, q) || close(*r, q)) => Some(j),
                pcb::Kind::Arc { layer: l, arc, .. } if *l == layer && (close(arc.start_point(), q) || close(arc.end_point(), q)) => Some(j),
                _ => None,
            }
        }).collect()
    };
    let hits = ends.map(touching);
    if hits.iter().any(|h| h.is_empty()) {
        return CrestCheck::Not;
    }
    if hits.iter().any(|h| h.len() != 1) {
        return CrestCheck::Unsafe("a branch or junction sits at the end of a length matching bump: move it first, or pass pair: false to drag one half alone".into());
    }
    let mut legs = [0usize; 2];
    let mut feet = [Point::ZERO; 2];
    for (k, j) in hits.iter().map(|h| h[0]).enumerate() {
        match &b.items[j].kind {
            pcb::Kind::Track { a: p, b: r, .. } => {
                let q = ends[k];
                let far = if close(*p, q) { *r } else { *p };
                if close(far, q) {
                    return CrestCheck::Not;
                }
                legs[k] = j;
                feet[k] = far;
            }
            _ => return CrestCheck::Not,
        }
    }
    let dir = e - a;
    let dl = dir.length();
    let [l0, l1] = [feet[0] - a, feet[1] - e];
    let (n0, n1) = (l0.length(), l1.length());
    if n0 <= (4 * TOUCH) as f64 || n1 <= (4 * TOUCH) as f64 {
        return CrestCheck::Not;
    }
    if (l0.cross(l1) as f64).abs() > 0.05 * n0 * n1 || l0.dot(l1) <= 0 {
        return CrestCheck::Not;
    }
    if (l0.cross(dir) as f64).abs() < 0.5 * n0 * dl || (l1.cross(dir) as f64).abs() < 0.5 * n1 * dl || l0.cross(dir).signum() != l1.cross(dir).signum() {
        return CrestCheck::Not;
    }
    let segments = [(a, e), (a, feet[0]), (e, feet[1])];
    for (j, item) in b.items.iter().enumerate() {
        if j == i || legs.contains(&j) || item.net != Some(net) {
            continue;
        }
        let points: Vec<Point> = match &item.kind {
            pcb::Kind::Track { layer: l, a: p, b: r, .. } if *l == layer => vec![*p, *r],
            pcb::Kind::Arc { layer: l, arc, .. } if *l == layer => vec![arc.start_point(), arc.end_point()],
            _ => continue,
        };
        if points.iter().any(|&q| segments.iter().any(|&(p, r)| inside(q, p, r))) {
            return CrestCheck::Unsafe("a branch or other copper touches the middle of a length matching bump: move it first, or pass pair: false to drag one half alone".into());
        }
    }
    for land in lands {
        if land.holds(layer, Some(net), nearest(land.at, a, e)) {
            return CrestCheck::Unsafe("a pad or via sits on the crest of a length matching bump: move it first, or pass pair: false to drag one half alone".into());
        }
        for (&end, &foot) in [a, e].iter().zip(&feet) {
            let q = nearest(land.at, end, foot);
            if !close(q, foot) && land.holds(layer, Some(net), q) {
                return CrestCheck::Unsafe("a pad or via sits on a leg of a length matching bump: move it first, or pass pair: false to drag one half alone".into());
            }
        }
    }
    for (&foot, &leg) in feet.iter().zip(&legs) {
        let joined = b.items.iter().enumerate().any(|(j, item)| {
            if j == i || j == leg || item.net != Some(net) {
                return false;
            }
            match &item.kind {
                pcb::Kind::Track { layer: l, a: p, b: r, .. } if *l == layer => close(*p, foot) || close(*r, foot) || distance_to_segment(foot, *p, *r) < 1.0,
                pcb::Kind::Arc { layer: l, arc, .. } if *l == layer => close(arc.start_point(), foot) || close(arc.end_point(), foot),
                _ => false,
            }
        });
        if !joined && !lands.iter().any(|l| l.holds(layer, Some(net), foot)) {
            return CrestCheck::Unsafe("the foot of a length matching bump is not joined to the rest of its net: drag the track it belongs to first, or pass pair: false".into());
        }
    }
    CrestCheck::Ok(Crest { item: i, ends, leg: l0 + l1 })
}

fn same_way(a: Point, b: Point) -> bool {
    let (na, nb) = (a.length(), b.length());
    na > 0.0 && nb > 0.0 && a.dot(b) > 0 && (a.cross(b) as f64).abs() <= 0.05 * na * nb
}

/// The crests of `other_net` on `layer` that run beside `crest` and line up with it, or why one of
/// them cannot move with it. `most` is the farthest apart two halves of the pair may be.
fn matching_crests(b: &pcb::Board, lands: &[Port], crest: &Crest, other_net: pcb::NetId, layer: pcb::Layer, most: f64) -> Result<Vec<Crest>, String> {
    let [a, e] = crest.ends;
    let dir = e - a;
    let len = dir.length();
    let line = [(a, e)];
    let near: HashMap<usize, f64> = beside(b, crest.item, &line, other_net).map(|(j, gap, _)| (j, gap)).collect();
    let mut out = vec![];
    for (j, item) in b.items.iter().enumerate() {
        if j == crest.item || item.net != Some(other_net) {
            continue;
        }
        let Some(&gap) = near.get(&j) else { continue };
        if gap > most {
            continue;
        }
        let pcb::Kind::Track { layer: l, a: p, b: q, .. } = &item.kind else { continue };
        if *l != layer {
            continue;
        }
        let way = *q - *p;
        let wlen = way.length();
        if wlen <= (4 * TOUCH) as f64 || (way.cross(dir) as f64).abs() > 0.02 * wlen * len {
            continue;
        }
        let along = |v: Point| (v - a).dot(dir) as f64 / len;
        let (mut lo, mut hi) = (along(*p), along(*q));
        if lo > hi {
            std::mem::swap(&mut lo, &mut hi);
        }
        let overlap = hi.min(len) - lo.max(0.0);
        if overlap + ((2 * TOUCH) as f64) < wlen.min(len) {
            continue;
        }
        match crest_top(b, lands, j) {
            CrestCheck::Ok(c) => {
                if same_way(crest.leg, c.leg) {
                    out.push(c);
                }
            }
            CrestCheck::Unsafe(why) => return Err(format!("the matching bump crest cannot move with this one: {why}")),
            CrestCheck::Not => {}
        }
    }
    Ok(out)
}

/// When the picked track (or both crests of a pair) is the crest of a coupled U-shaped length matching
/// bump, both crests and the pair's name; or why they cannot safely move together. None when no pick
/// is a linked crest, so ordinary drags are unchanged.
pub(in crate::commands) fn crests(b: &pcb::Board, pairs: &Pairs, lands: &[Port], picks: &[usize]) -> Option<(String, Result<Crests, String>)> {
    let mut order = picks.to_vec();
    order.sort_unstable_by_key(|&i| b.items[i].id);
    order.dedup();
    if order.is_empty() || order.len() > 2 {
        return None;
    }
    let mut linked: Option<(String, [usize; 2])> = None;
    for &i in &order {
        let Some((name, nets, rule)) = pair_of(b, pairs, i) else { continue };
        let pcb::Kind::Track { layer, .. } = b.items[i].kind else { continue };
        let crest = match crest_top(b, lands, i) {
            CrestCheck::Not => continue,
            CrestCheck::Unsafe(why) => return Some((name, Err(why))),
            CrestCheck::Ok(c) => c,
        };
        let found = match matching_crests(b, lands, &crest, nets[1], layer, most(rule)) {
            Ok(found) => found,
            Err(why) => return Some((name, Err(why))),
        };
        match found.as_slice() {
            [] => continue,
            [other] => {
                let back = match matching_crests(b, lands, other, nets[0], layer, most(rule)) {
                    Ok(back) => back,
                    Err(why) => return Some((name, Err(why))),
                };
                if back.len() != 1 || back[0].item != i {
                    let (p, n) = (b.net_name(nets[0]).unwrap_or("?"), b.net_name(nets[1]).unwrap_or("?"));
                    return Some((name, Err(format!("the crests of {p} and {n} do not line up one to one, so they cannot safely move together: drag one half at a time, or pass pair: false"))));
                }
                if let Some((was, items)) = &linked
                    && (was != &name || !items.contains(&i) || !items.contains(&other.item))
                {
                    return Some((name, Err("the picked crests are not one coupled pair: drag one crest at a time, or pass pair: false".into())));
                }
                let mut items = [i, other.item];
                items.sort_unstable_by_key(|&j| b.items[j].id);
                linked = Some((name, items));
            }
            _ => {
                let why = format!("more than one crest on the other half of pair {name} lines up with this one: drag one half at a time, or pass pair: false");
                return Some((name, Err(why)));
            }
        }
    }
    if order.len() == 2 {
        if let Some((name, items)) = linked {
            if order.iter().all(|i| items.contains(i)) {
                return Some((name, Ok(Crests { items: items.map(|j| b.items[j].id.0) })));
            }
            return Some((name, Err("a crest and another track of the pair were picked together: drag the crest alone, or pass pair: false".into())));
        }
        return None;
    }
    linked.map(|(name, items)| (name, Ok(Crests { items: items.map(|j| b.items[j].id.0) })))
}

/// The tracks of `net` that run beside the `legs` (tracks along one line, as wide as track `i` and
/// on its layer): each with its gap to them and how much of it is beside the first leg.
pub(super) fn beside<'a>(b: &'a pcb::Board, i: usize, legs: &'a [Line], net: pcb::NetId) -> impl Iterator<Item = (usize, f64, f64)> + 'a {
    let on = if let pcb::Kind::Track { layer, width, .. } = b.items[i].kind { Some((layer, width)) } else { None };
    b.items.iter().enumerate().filter_map(move |(j, item)| {
        let (pcb::Kind::Track { layer, a: p, b: q, width: w }, Some((l, width))) = (&item.kind, on) else { return None };
        let way = *q - *p;
        if *layer != l || item.net != Some(net) || way == Point::ZERO {
            return None;
        }
        let shared = |&(a, e): &Line| {
            let along = |q: Point| (q - a).dot(e - a) as f64 / (e - a).length();
            along(*p).max(along(*q)).min((e - a).length()) - along(*p).min(along(*q)).max(0.0)
        };
        let leg = legs.iter().find(|l| (way.cross(l.1 - l.0) as f64).abs() <= 0.02 * way.length() * (l.1 - l.0).length() && shared(l) > 0.5 * (l.1 - l.0).length().min(way.length()))?;
        let dir = leg.1 - leg.0;
        let gap = ((*p - leg.0).cross(dir) as f64 / dir.length()).abs() - (width + w) as f64 / 2.0;
        (gap > 0.0).then(|| (j, gap, shared(&legs[0])))
    })
}

/// What dragging the halves `a` and `b` by `off` does; None when one would turn inside out or
/// the two would come closer than they were.
pub(super) fn plan(a: &Slide, b: &Slide, off: Point) -> Option<[Plan; 2]> {
    let dir = a.ends[1] - a.ends[0];
    // Along the first half; the second may have been drawn the other way.
    let ends = if (b.ends[1] - b.ends[0]).dot(dir) > 0 { [0, 1] } else { [1, 0] };
    let unit = |v: Point, by: Point| v.dot(by) as f64 / by.length();
    let pitch = unit(b.ends[0] - a.ends[0], off).abs();
    let mut leads = [[0.0; 2]; 2];
    for k in [0, 1] {
        let at = |s: &Slide, k: usize| if let Side::From(c, _) = s.end(k, off, &mut Plan::default()) { Some(c) } else { None };
        let (Some(p), Some(q)) = (at(a, k), at(b, ends[k])) else { continue };
        let (ahead, apart) = (a.ahead(k), unit(q - p, off));
        // Straight out past both pads first, so that neither runs over the other's.
        let out = [(a, p), (b, q)].iter().flat_map(|(s, c)| s.lands.iter().filter(|l| l.holds(s.layer, None, *c))).map(|l| l.reach as f64 + pitch / 2.0).fold(0.0, f64::max);
        let (start, outer) = if apart > 0.0 { (unit(q - p, ahead), 0) } else { (unit(p - q, ahead), 1) };
        // Along from the one on the outside: the other turns first, and two turns at 45 degrees
        // keep their distance when the outer one is this much later.
        let inner = if out > 0.0 { start.max(0.0) + out } else { start };
        let later = (inner + std::f64::consts::SQRT_2 * pitch - apart.abs()).max(out);
        let turns = if outer == 0 { [later, inner - start] } else { [inner - start, later] };
        (leads[0][k], leads[1][ends[k]]) = (turns[0], turns[1]);
    }
    let plans = [a.plan(off, Some(leads[0]))?, b.plan(off, Some(leads[1]))?];
    let (was, now) = ([a, b].map(|s| lines(s, None, false)), [(a, &plans[0]), (b, &plans[1])].map(|(s, p)| lines(s, Some(p), false)));
    // Where they were closer than their run, as between two pads, they may still be.
    let slack = if a.bends() || b.bends() { coppercraft_route::ARC_TOLERANCE as f64 } else { SLACK };
    (apart(&now) >= pitch.min(apart(&was)) - slack).then_some(plans)
}

/// The least distance between the middles of the two halves.
fn apart([a, b]: &[Vec<(Line, i64)>; 2]) -> f64 {
    a.iter().flat_map(|p| b.iter().map(|q| segment_distance(p.0.0, p.0.1, q.0.0, q.0.1))).fold(f64::INFINITY, f64::min)
}

/// The least room between the edges of the two halves.
pub(super) fn gap([a, b]: &[Vec<(Line, i64)>; 2]) -> f64 {
    a.iter().flat_map(|p| b.iter().map(|q| segment_distance(p.0.0, p.0.1, q.0.0, q.0.1) - (p.1 + q.1) as f64 / 2.0)).fold(f64::INFINITY, f64::min)
}

/// The dragged track and what meets it with their widths, as they were or as planned; `push` as for
/// [`Run::lines`](super::Run::lines).
pub(super) fn lines(s: &Slide, plan: Option<&Plan>, push: bool) -> Vec<(Line, i64)> {
    let mut near: Vec<usize> = s.met.iter().flat_map(|m| m.next.iter().map(|n| n.0)).chain(s.corners.iter().flatten().map(|c| c.next)).collect();
    let Some(plan) = plan else {
        let own = s.run.map_or_else(|| vec![((s.ends[0], s.ends[1]), s.width)], |r| r.lines(s.b, None, push));
        let arcs = s.corners.iter().flatten().flat_map(|c| chords(&c.was, c.width, push));
        return near.into_iter().filter_map(|j| track(s, j)).chain(own).chain(arcs).collect();
    };
    near.extend(plan.moved.iter().map(|m| m.0));
    near.sort_unstable();
    near.dedup();
    let left = near.into_iter().filter(|j| !plan.gone.contains(j)).filter_map(|j| {
        let ((mut p, mut q), width) = track(s, j)?;
        for m in plan.moved.iter().filter(|m| m.0 == j) {
            if p == m.1 { p = m.2 } else { q = m.2 }
        }
        Some(((p, q), width))
    });
    let own = s.run.map_or_else(|| vec![((plan.ends[0], plan.ends[1]), s.width)], |r| r.lines(s.b, Some(plan), push));
    let width = |j: usize| s.corners.iter().flatten().find(|c| c.arc == j).map_or(s.width, |c| c.width);
    let arcs = plan.bent.iter().map(|(j, arc)| (*arc, width(*j))).chain(plan.curves.iter().copied()).flat_map(|(arc, w)| chords(&arc, w, push));
    left.chain(arcs).chain(plan.add.iter().map(|l| (*l, s.width))).chain(plan.straight.iter().copied()).chain(own).collect()
}

pub(super) fn track(s: &Slide, j: usize) -> Option<(Line, i64)> {
    if let pcb::Kind::Track { a, b, width, .. } = s.b.items[j].kind { Some(((a, b), width)) } else { None }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::{Point, pt, segment_distance};
    use coppercraft_model::{Id, pcb};
    use serde_json::{Value, json};

    const UM: i64 = 1_000;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": ["-20mm", "-20mm"], "b": ["20mm", "20mm"]})).unwrap();
        s
    }

    /// Tracks of `net` through the given micrometres; their ids.
    fn line(s: &mut Session, net: &str, pts: &[(i64, i64)]) -> Vec<u64> {
        let pts: Vec<_> = pts.iter().map(|p| json!([p.0 * UM, p.1 * UM])).collect();
        let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": pts, "width": "0.2mm", "net": net})).unwrap();
        r["ids"].as_array().unwrap().iter().map(|i| i.as_u64().unwrap()).collect()
    }

    fn pad(s: &mut Session, net: &str, at: (i64, i64)) {
        s.run("pcb.place.pad", json!({"board": 0, "at": [at.0 * UM, at.1 * UM], "size": ["0.25mm", "0.25mm"], "name": "1", "net": net})).unwrap();
    }

    fn drag(s: &mut Session, id: u64, by: (i64, i64)) -> Value {
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": by.0 * UM, "dy": by.1 * UM, "mode": "shove"})).unwrap()
    }

    fn ends(s: &Session, id: u64) -> (Point, Point) {
        s.project.boards[0].items.iter().find_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { (i.id == Id(id)).then_some((a, b)) } else { None }).unwrap()
    }

    fn all(s: &Session, net: &str) -> Vec<(Point, Point)> {
        let b = &s.project.boards[0];
        b.items.iter().filter(|i| i.net == b.net(net)).filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect()
    }

    fn apart(s: &Session) -> f64 {
        let (p, n) = (all(s, "USB_P"), all(s, "USB_N"));
        p.iter().flat_map(|p| n.iter().map(|n| segment_distance(p.0, p.1, n.0, n.1))).fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn dragging_one_half_of_a_pair_takes_the_other_along_at_the_same_gap() {
        for (by, half) in [(1000, 0), (-1000, 0), (1000, 1), (-1000, 1)] {
            let mut s = board();
            // Along, up at 45 degrees and along, 0.35 mm apart; the second half drawn backwards.
            let p = line(&mut s, "USB_P", &[(-9000, 0), (0, 0), (4000, 4000), (9000, 4000)]);
            let mut n = line(&mut s, "USB_N", &[(9000, 4350), (3855, 4350), (-145, 350), (-9000, 350)]);
            n.reverse();
            let before = s.project.boards.clone();
            let gap = apart(&s);
            let r = drag(&mut s, [&p, &n][half][1], (by, 0));
            assert_eq!((r["moved"].clone(), r["pair"].clone(), r["tracks_added"].clone()), (json!(2), json!("USB"), json!(0)), "{r}");
            assert_eq!(ends(&s, p[1]), (pt(by * UM, 0), pt((4000 + by) * UM, 4000 * UM)));
            assert_eq!(ends(&s, n[1]), (pt((3855 + by) * UM, 4350 * UM), pt((by - 145) * UM, 350 * UM)));
            assert!((apart(&s) - gap).abs() < 5.0);
            s.undo();
            assert_eq!(s.project.boards, before, "one undo step");
        }
    }

    #[test]
    fn a_pair_from_pads_keeps_its_gap_round_the_new_corners() {
        for (x, by) in [(0, 1500), (0, -1500), (300, 1500), (300, -1500), (-300, 1500), (0, 9000)] {
            let mut s = board();
            for (net, at, y) in [("USB_P", 0, 0), ("USB_N", x, 500)] {
                pad(&mut s, net, (at, y));
                pad(&mut s, net, (12000 + at, y));
                line(&mut s, net, &[(at, y), (12000 + at, y)]);
            }
            let id = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Track { .. })).unwrap().id.0;
            let r = drag(&mut s, id, (0, by));
            assert_eq!(r["moved"], 2, "{r}");
            assert!(apart(&s) >= 499_980.0, "{x} {by}: {} {:?} {:?}", apart(&s), all(&s, "USB_P"), all(&s, "USB_N"));
            let top = |net: &str| all(&s, net).iter().map(|l| l.0.y).max_by_key(|y| y.abs()).unwrap();
            assert_eq!(top("USB_N") - top("USB_P"), 500 * UM);
            assert!(top("USB_P").abs() >= 1500 * UM);
            let v = s.run("pcb.drc", json!({})).unwrap();
            assert!(v["violations"].as_array().unwrap().iter().all(|v| v["kind"] != "unrouted" && v["kind"] != "clearance"), "{v}");
        }
    }

    #[test]
    fn only_the_coupled_part_of_a_pair_moves_together() {
        let mut s = board();
        // Together, then each to its own pad.
        let p = line(&mut s, "USB_P", &[(-9000, 0), (0, 0), (3000, -3000), (9000, -3000)]);
        let n = line(&mut s, "USB_N", &[(-9000, 350), (0, 350), (3000, 3350), (9000, 3350)]);
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": p[2]}], "dx": 0, "dy": "-0.5mm"})).unwrap();
        assert_eq!(r["moved"], 1, "{r}");
        assert_eq!(ends(&s, n[2]), (pt(3000 * UM, 3350 * UM), pt(9000 * UM, 3350 * UM)));
        // Told to, one half moves alone; so does a track with another net beside it.
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": p[0]}], "dx": 0, "dy": "-0.3mm", "pair": false})).unwrap();
        assert_eq!(ends(&s, n[0]), (pt(-9000 * UM, 350 * UM), pt(0, 350 * UM)));
        let mut s = board();
        let a = line(&mut s, "A", &[(-9000, 0), (0, 0)]);
        line(&mut s, "B", &[(-9000, 350), (0, 350)]);
        assert_eq!(drag(&mut s, a[0], (0, -500))["moved"], 1);
    }

    /// The search for the run looks at what is near each piece once, however far the drag goes, how
    /// many places it tries on the way and how much else is on the board.
    #[test]
    fn the_run_is_looked_for_once_in_a_drag() {
        for (bumps, mode) in [(10, "ignore"), (40, "ignore"), (40, "stop"), (40, "shove")] {
            let mut s = board();
            let p = line(&mut s, "USB_P", &[(-19_000, 0), (19_000, 0)]);
            let mut n = vec![(-19_000, -400)];
            for x in (0..bumps).map(|k| -18_000 + k * 900) {
                n.extend([(x, -400), (x, -1_000), (x + 450, -1_000), (x + 450, -400)]);
            }
            n.push((19_000, -400));
            let n = line(&mut s, "USB_N", &n);
            // It stops short here, so it looks for the last place that fits.
            pad(&mut s, "X", (-17_800, -2_000));
            for picks in [vec![p[0]], vec![n[0]], vec![n[0], p[0]]] {
                let looks = || super::super::run::looks::LOOKS.with(std::cell::Cell::get);
                let drag = |s: &mut Session| {
                    let before = looks();
                    let items: Vec<_> = picks.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
                    let r = s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": "-1.5mm", "mode": mode})).unwrap();
                    assert_eq!(r["bumps"], bumps, "{r}");
                    assert_eq!(r["note"].is_null(), mode == "ignore", "{r}");
                    s.undo();
                    looks() - before
                };
                let alone = drag(&mut s);
                assert!(alone > 0 && alone <= 25 * (p.len() + n.len()), "{alone} looks for {} pieces", p.len() + n.len());
                // Copper with no net could join any, so it is looked at where it is near, and only there.
                let mut full = crate::session();
                full.project = s.project.clone();
                for k in 0..2_000 {
                    let (x, y) = (-18_000 + k % 100 * 360, 5_000 + k / 100 * 500);
                    let kind = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(x * UM, y * UM), b: pt((x + 100) * UM, y * UM), width: 100 * UM };
                    full.project.boards[0].items.push(pcb::Item { id: Id(1_000_000 + k.unsigned_abs()), origin: None, net: None, kind }.into());
                }
                assert_eq!(drag(&mut full), alone);
            }
        }
    }
}
