//! Push and shove: the head walks around what cannot move (pads, footprint copper, arcs, the
//! board edge, anything that failed to move), and other nets' free tracks and vias in its way are
//! pushed aside. A track is pushed as its whole line (the run of segments between pads, vias and
//! branches): the part that collides is rerouted around the head in 45 degree segments and the rest
//! keeps its shape. A via steps away in one of eight directions and its lines follow it.

use crate::index::{Field, Key, Mov, Ob, Wall};
use crate::search;
use crate::{Corner, Head, InteractiveRoute, Moved, Pushed};
use coppercraft_drc::world::{Drill, Shape, distance};
use coppercraft_geom::{Coord, Point, Rect, pt};
use coppercraft_model::pcb;
use std::collections::HashSet;

/// How many times a failed push turns into a fixed obstacle before giving up on shoving.
const ATTEMPTS: usize = 3;
/// How deep a push may chain into further pushes.
pub(crate) const DEPTH: usize = 3;

pub(crate) fn length(p: &[Point]) -> f64 {
    p.windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn is45(a: Point, b: Point) -> bool {
    let d = b - a;
    d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs()
}

/// Reroute the colliding middle of a line (`force_last`: its last segment too, after its end moved)
/// and keep the rest. None when its ends are in the way or the detour is long.
fn repair(f: &Field, pts: &[Point], force_last: bool, slack: f64) -> Option<Vec<Point>> {
    let n = pts.len().checked_sub(1)?;
    let bad: Vec<bool> = (0..n).map(|i| !f.clear(pts[i], pts[i + 1]) || (force_last && i + 1 == n && !is45(pts[i], pts[i + 1]))).collect();
    let (Some(mut i0), Some(mut i1)) = (bad.iter().position(|b| *b), bad.iter().rposition(|b| *b)) else {
        let mut out = pts.to_vec();
        out.dedup();
        return Some(out);
    };
    while i0 > 0 && !f.clear(pts[i0], pts[i0]) {
        i0 -= 1;
    }
    while i1 + 1 < n && !f.clear(pts[i1 + 1], pts[i1 + 1]) {
        i1 += 1;
    }
    let (from, to) = (pts[i0], pts[i1 + 1]);
    if !f.clear(from, from) || !f.clear(to, to) {
        return None;
    }
    let found = search::walkaround_with(f, from, to, Corner::D45, search::PUSH);
    if !found.reached {
        return None;
    }
    let mid = search::gloss(f, &found.path, Corner::D45);
    let mut out: Vec<Point> = pts[..i0].to_vec();
    out.extend(mid);
    out.extend(&pts[i1 + 2..]);
    let out = search::dedup(out);
    (length(&out) <= length(pts) + slack).then_some(out)
}

impl InteractiveRoute {
    pub(crate) fn plan_shove(&self, p: Point) -> Head {
        let corner = self.opts.corner;
        let walls = self.walls_of(&self.moved);
        let moved = &self.moved.items;
        let mut stuck: HashSet<usize> = HashSet::new();
        for _ in 0..ATTEMPTS {
            let skip = |o: &Ob| o.src.is_some_and(|s| moved.contains(&s) || (o.movable.is_some() && !stuck.contains(&s)));
            let f = self.field(self.layer, self.width, &self.infos[self.layer], self.net, &skip, &walls);
            let found = search::walk(&f, self.anchor, p, corner, self.bend_swapped(p));
            // What would not move (or an arc, which never does) may leave no way on that pushes.
            if !found.reached && !stuck.is_empty() {
                let around = self.plan_around(p, &walls);
                if around.reached {
                    return around;
                }
            }
            let victims = self.movables_hit(self.layer, self.width, &self.infos[self.layer], self.net, &found.path, &HashSet::new(), &walls);
            if victims.is_empty() {
                return self.head_from(&f, &found, Pushed::default());
            }
            let mut own = self.own_walls(&found.path);
            own.extend(walls.iter().cloned());
            // Push each victim; collect every one that will not move so one retry covers them all.
            let mut done = Pushed::default();
            let mut failed = vec![];
            for &v in &victims {
                // A line the head crosses cannot be pushed aside: the head must go around it.
                if self.crosses(v, &found.path) {
                    failed.push(v);
                    continue;
                }
                let (keep_walls, keep_done) = (own.len(), done.clone());
                if let Err(it) = self.shove(&mut own, &[v], &mut done, &stuck, DEPTH) {
                    own.truncate(keep_walls);
                    done = keep_done;
                    failed.push(it);
                }
            }
            if failed.is_empty() {
                return self.head_from(&f, &found, done);
            }
            for it in failed {
                stuck.extend(self.line(it).0);
            }
        }
        self.plan_around(p, &walls)
    }

    /// Too crowded to push: walk around everything.
    fn plan_around(&self, p: Point, walls: &[Wall]) -> Head {
        let skip = |o: &Ob| o.src.is_some_and(|s| self.moved.items.contains(&s));
        let f = self.field(self.layer, self.width, &self.infos[self.layer], self.net, &skip, walls);
        let found = search::walk(&f, self.anchor, p, self.opts.corner, self.bend_swapped(p));
        self.head_from(&f, &found, Pushed::default())
    }

    /// Push each victim clear of `walls`; on failure returns an item that would not move. A pushed
    /// pair keeps its own gap.
    pub(crate) fn shove(&self, walls: &mut Vec<Wall>, victims: &[usize], done: &mut Pushed, stuck: &HashSet<usize>, depth: usize) -> Result<(), usize> {
        let from = done.list.len();
        self.shove_on(walls, victims, done, stuck, depth)?;
        self.squeezed(done, from).map_or(Ok(()), Err)
    }

    fn shove_on(&self, walls: &mut Vec<Wall>, victims: &[usize], done: &mut Pushed, stuck: &HashSet<usize>, depth: usize) -> Result<(), usize> {
        for &it in victims {
            if done.items.contains(&it) {
                continue;
            }
            if stuck.contains(&it) {
                return Err(it);
            }
            let next = match &self.board.items[it].kind {
                pcb::Kind::Track { .. } => self.shove_line(walls, it, done, stuck)?,
                pcb::Kind::Via(v) => self.shove_via(walls, it, v, done)?,
                _ => return Err(it),
            };
            if !next.is_empty() {
                if depth == 0 {
                    return Err(next[0]);
                }
                self.shove_on(walls, &next, done, stuck, depth - 1)?;
            }
        }
        Ok(())
    }

    /// True when the line of item `it` (a track on our layer) crosses a head path.
    pub(crate) fn crosses(&self, it: usize, path: &[Point]) -> bool {
        let pcb::Kind::Track { layer, .. } = self.board.items[it].kind else { return false };
        if self.ix.world.layer_pos(layer) != Some(self.layer) {
            return false;
        }
        let (_, pts) = self.line(it);
        let o = |p: Point, q: Point, r: Point| (q - p).cross(r - p).signum();
        pts.windows(2).any(|v| path.windows(2).any(|h| o(h[0], h[1], v[0]) * o(h[0], h[1], v[1]) < 0 && o(v[0], v[1], h[0]) * o(v[0], v[1], h[1]) < 0))
    }

    pub(crate) fn info_of(&self, it: usize) -> Option<coppercraft_drc::Info> {
        self.ix.obs.iter().find(|o| o.src == Some(it)).and_then(|o| o.info).map(|i| self.ix.world.infos[i].clone())
    }

    /// The line a track belongs to: same-net, same-layer, same-width tracks joined end to end where
    /// exactly two meet and no pad or via sits. Items in order, and their points.
    pub(crate) fn line(&self, it: usize) -> (Vec<usize>, Vec<Point>) {
        let pcb::Kind::Track { layer, a, b, width } = self.board.items[it].kind else { return (vec![it], vec![]) };
        let net = self.board.items[it].net;
        let ends = |p: Point| -> Vec<usize> {
            let all = self.ends.get(&(layer, p)).map_or(&[][..], |v| v.as_slice());
            all.iter().copied().filter(|&i| self.board.items[i].net == net && matches!(self.board.items[i].kind, pcb::Kind::Track { width: w, .. } if w == width)).collect()
        };
        let lp = self.ix.world.layer_pos(layer);
        let joint = |p: Point| -> bool {
            let on_via = lp.is_some_and(|l| self.vias_at.get(&p).is_some_and(|v| v.iter().any(|&i| self.board.items[i].net == net && matches!(&self.board.items[i].kind, pcb::Kind::Via(via) if self.via_span(via).contains(&l)))));
            let on_pad = lp.is_some_and(|l| self.pad_at(l, p, net));
            on_via || on_pad
        };
        let other = |i: usize, p: Point| match self.board.items[i].kind {
            pcb::Kind::Track { a, b, .. } => {
                if a == p {
                    b
                } else {
                    a
                }
            }
            _ => p,
        };
        let walk = |start: Point, items: &mut Vec<usize>| {
            let mut pts = vec![start];
            let (mut cur, mut p) = (it, start);
            loop {
                let e = ends(p);
                if e.len() != 2 || joint(p) {
                    break;
                }
                let Some(&nx) = e.iter().find(|&&j| j != cur) else { break };
                if items.contains(&nx) {
                    break;
                }
                items.push(nx);
                p = other(nx, p);
                pts.push(p);
                cur = nx;
            }
            pts
        };
        let mut fwd_items = vec![it];
        let fwd = walk(b, &mut fwd_items);
        let mut all = fwd_items.clone();
        let back = walk(a, &mut all);
        let mut items: Vec<usize> = all[fwd_items.len()..].iter().rev().copied().collect();
        items.extend(&fwd_items);
        let mut pts: Vec<Point> = back.iter().rev().copied().collect();
        pts.extend(fwd);
        (items, pts)
    }

    /// Whether an obstacle is a pad, a footprint's or a free one.
    pub(crate) fn is_pad(&self, o: &crate::index::Ob) -> bool {
        o.key.as_ref().is_some_and(crate::is_pad) || o.src.is_some_and(|s| matches!(self.board.items[s].kind, pcb::Kind::Pad(_)))
    }

    /// Whether a pad of `net`, a footprint's or a free one, is at `p` on layer `lp`.
    fn pad_at(&self, lp: usize, p: Point, net: Option<pcb::NetId>) -> bool {
        let probe = Shape::capsule(p, p, 0);
        self.ix.near(lp, Rect::new(p, p)).any(|i| {
            let o = &self.ix.obs[i];
            let pad = self.is_pad(o);
            o.net == net && pad && distance(&probe, &o.shape).0 <= 0.0
        })
    }

    fn slack(&self, width: Coord) -> f64 {
        8.0 * (width + self.width + 2 * self.ix.max_gap) as f64
    }

    /// True when other copper of the net, besides `gone`, is joined to the line `old` and would not
    /// be at the same place on `new`: a branch, via, arc or pad at its middle or at a corner.
    /// What was pushed before (`done` and earlier) counts where it is now.
    fn parts_company(&self, lp: usize, width: Coord, net: Option<pcb::NetId>, [old, new]: [&[Point]; 2], gone: &HashSet<usize>, done: &Pushed) -> bool {
        let touches = |line: &[Point], s: &Shape| line.windows(2).any(|w| distance(&Shape::capsule(w[0], w[1], width), s).0 <= 0.0);
        let off = |line: &[Point], p: Point| line.windows(2).map(|w| p.distance(closest(p, w[0], w[1]))).fold(f64::MAX, f64::min);
        let bounds = old.iter().fold(Rect::EMPTY, |mut r, &p| {
            r.add(p);
            r
        }).inflate(width / 2);
        // `None` for what goes along with the line itself.
        let now = |s: usize| self.moved.list.iter().chain(&done.list).find(|(items, _)| items.contains(&s)).map(|(_, m)| match m {
            Moved::Line { width, path, .. } => path.windows(2).map(|w| Shape::capsule(w[0], w[1], *width)).collect(),
            Moved::Via { at, .. } => match &self.board.items[s].kind {
                pcb::Kind::Via(v) => vec![Shape::capsule(*at, *at, v.diameter)],
                _ => vec![],
            },
        });
        self.ix.near(lp, bounds).any(|i| {
            let o = &self.ix.obs[i];
            if o.net != net || !touches(old, &o.shape) {
                return false;
            }
            if let Some(s) = o.src.filter(|s| gone.contains(s)) {
                return now(s).is_some_and(|shapes: Vec<Shape>| !shapes.iter().any(|s| touches(new, s)));
            }
            // Where a track, arc or via meets the line, it must still meet it after the push.
            let at = o.src.map_or(vec![], |s| match &self.board.items[s].kind {
                pcb::Kind::Track { a, b, .. } => vec![*a, *b],
                pcb::Kind::Arc { arc, .. } => vec![arc.start_point(), arc.end_point()],
                pcb::Kind::Via(v) => vec![v.at],
                _ => vec![],
            });
            !touches(new, &o.shape) || at.into_iter().any(|p| off(old, p) <= width as f64 / 2.0 && off(new, p) > off(old, p) + 2.0)
        })
    }

    /// Push the line of a track clear of the walls. Returns movable copper it now hits.
    fn shove_line(&self, walls: &mut Vec<Wall>, it: usize, done: &mut Pushed, stuck: &HashSet<usize>) -> Result<Vec<usize>, usize> {
        let pcb::Kind::Track { layer, width, .. } = self.board.items[it].kind else { return Err(it) };
        let (items, pts) = self.line(it);
        let lp = self.ix.world.layer_pos(layer).ok_or(it)?;
        let info = self.info_of(it).ok_or(it)?;
        let net = self.board.items[it].net;
        let mine: HashSet<usize> = items.iter().copied().collect();
        let mate = self.mate(net, lp).map(|m| self.had(m, &pts, width));
        let path = {
            let skip = |o: &Ob| o.src.is_some_and(|s| mine.contains(&s) || done.items.contains(&s) || self.moved.items.contains(&s) || (o.movable == Some(Mov::Track) && !stuck.contains(&s)));
            let along = |pts: &[Point], walls: &[Wall]| repair(&self.field(lp, width, &info, net, &skip, walls), pts, false, self.slack(width));
            let clear = |walls: &[Wall]| along(&pts, walls);
            match &mate {
                Some(mate) => {
                    let clearance = walls.iter().find(|w| w.net == Some(mate.net)).map_or(0, |w| self.ix.world.clearance(&info, &w.info));
                    let ends = self.ends_kept(mate, &pts, width, &info, done);
                    let beside = self.split_beside(mate, &pts, width, done);
                    let kept = |w: &[Wall]| along(beside.as_deref().unwrap_or(&pts), &[w, &ends].concat()).map(search::dedup);
                    let kept = if ends.is_empty() && beside.is_none() { None } else { mate.apart(walls, [width, clearance], kept) };
                    kept.or_else(|| mate.apart(walls, [width, clearance], clear))
                }
                None => clear(walls),
            }.ok_or(it)?
        };
        let gone = mine.iter().chain(&done.items).chain(&self.moved.items).copied().collect();
        if self.parts_company(lp, width, net, [&pts, &path], &gone, done) {
            return Err(it);
        }
        let mut seen = mine.clone();
        seen.extend(done.items.iter().copied());
        let mut hit = self.movables_hit(lp, width, &info, net, &path, &seen, walls);
        if let Some(mate) = &mate {
            hit.extend(self.mates_hit(mate, &path, width, done).into_iter().filter(|i| !hit.contains(i)).collect::<Vec<_>>());
        }
        for w in path.windows(2) {
            walls.push(Wall { layer: Some(lp), shape: Shape::capsule(w[0], w[1], width), info: info.clone(), net });
        }
        let ids = items.iter().map(|&i| self.board.items[i].id).collect();
        done.add(items, Moved::Line { ids, layer, width, path });
        Ok(hit)
    }

    /// Movable copper (by item) a path on layer `lp` would hit, other than `except` and earlier pushes.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn movables_hit(&self, lp: usize, width: Coord, info: &coppercraft_drc::Info, net: Option<pcb::NetId>, path: &[Point], except: &HashSet<usize>, walls: &[Wall]) -> Vec<usize> {
        let skip = |o: &Ob| o.src.is_some_and(|s| except.contains(&s) || self.moved.items.contains(&s));
        let f = self.field(lp, width, info, net, &skip, walls);
        let mut out = vec![];
        for w in path.windows(2) {
            for k in f.hits(w[0], w[1]) {
                if let Key::Ob(i) = k
                    && let Some(s) = self.ix.obs[i].src
                    && self.ix.obs[i].movable.is_some()
                    && !out.contains(&s)
                {
                    out.push(s);
                }
            }
        }
        out
    }

    /// True when copper of its net that is not one of `lines` touches the via `it`: a pad,
    /// another via, an arc, a track, a fill or a region. Moving it would leave those behind.
    fn holds_more(&self, it: usize, v: &pcb::Via, span: &std::ops::RangeInclusive<usize>, lines: &HashSet<usize>) -> bool {
        let (net, copper) = (self.board.items[it].net, Shape::capsule(v.at, v.at, v.diameter));
        let near = span.clone().flat_map(|l| self.ix.near(l, copper.bbox)).map(|i| &self.ix.obs[i]);
        near.filter(|o| o.net == net && o.src.is_none_or(|s| s != it && !lines.contains(&s))).any(|o| {
            let joins = o.src.is_some_and(|s| matches!(self.board.items[s].kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_) | pcb::Kind::Fill { .. } | pcb::Kind::Region { .. }));
            (joins || self.is_pad(o)) && distance(&copper, &o.shape).0 <= 0.0
        })
    }

    /// The copper layers a via spans, by stack position.
    fn via_span(&self, v: &pcb::Via) -> std::ops::RangeInclusive<usize> {
        match (self.ix.world.layer_pos(v.from), self.ix.world.layer_pos(v.to)) {
            (Some(x), Some(y)) => x.min(y)..=x.max(y),
            _ => 0..=self.ix.world.layers.len().saturating_sub(1),
        }
    }

    /// Step a via the shortest way (in one of eight directions) clear of the walls and bring the
    /// lines that end on it along.
    fn shove_via(&self, walls: &mut Vec<Wall>, it: usize, v: &pcb::Via, done: &mut Pushed) -> Result<Vec<usize>, usize> {
        let info = self.info_of(it).ok_or(it)?;
        let net = self.board.items[it].net;
        let span = self.via_span(v);
        // The lines that end on the via, in board order, each oriented to finish there.
        let mut ending: Vec<usize> = self.ends.iter().filter(|((l, p), _)| *p == v.at && self.ix.world.layer_pos(*l).is_some_and(|lp| span.contains(&lp))).flat_map(|(_, items)| items.iter().copied()).collect();
        ending.sort_unstable();
        ending.dedup();
        let conns: Vec<(Vec<usize>, Vec<Point>)> = ending.into_iter().filter(|&i| self.board.items[i].net == net).map(|i| {
            let (items, mut pts) = self.line(i);
            if pts.first() == Some(&v.at) {
                pts.reverse();
            }
            (items, pts)
        }).collect();
        // What was pushed before is no longer where the board has it.
        if conns.iter().any(|(items, _)| items.iter().any(|i| done.items.contains(i) || self.moved.items.contains(i))) {
            return Err(it);
        }
        // Only the lines ending on its centre follow a via, so one holding anything else stays.
        let lines: HashSet<usize> = conns.iter().flat_map(|c| c.0.iter().copied()).collect();
        if self.holds_more(it, v, &span, &lines) {
            return Err(it);
        }
        // Ahead of a drag, else away from our nearest copper first.
        let away = if let Some(d) = self.push_dir { d } else { walls.iter().filter(|w| w.net == self.net).flat_map(|w| w.shape.segs.iter()).map(|&(a, b)| closest(v.at, a, b)).min_by_key(|q| (v.at - *q).length() as i64).map_or(pt(1, 0), |q| v.at - q) };
        let mut dirs = [pt(1, 0), pt(1, 1), pt(0, 1), pt(-1, 1), pt(-1, 0), pt(-1, -1), pt(0, -1), pt(1, -1)];
        dirs.sort_by(|p, q| {
            let s = |d: Point| -(d.x as f64 * away.x as f64 + d.y as f64 * away.y as f64) / d.length();
            s(*p).total_cmp(&s(*q))
        });
        let step = (v.diameter / 4).max(10_000);
        let hole = self.board_hole(self.board.items[it].id);
        let mut pushed = self.moved.clone();
        pushed.extend(done.clone());
        let gone: HashSet<usize> = done.items.iter().copied().chain(self.moved.items.iter().copied()).chain(conns.iter().flat_map(|c| c.0.iter().copied())).chain([it]).collect();
        let skip = |o: &Ob| o.src.is_some_and(|s| gone.contains(&s));
        for d in dirs.into_iter().take(3) {
            'step: for k in 1..=24 {
                let at = v.at + d * (k * step);
                // Past the edge there is room, but no board.
                let way = Shape::capsule(v.at, at, 0);
                if self.ix.world.edges.iter().any(|&(a, b)| distance(&way, &Shape::capsule(a, b, 0)).0 <= 0.0) {
                    break;
                }
                if !span.clone().all(|l| self.field(l, v.diameter, &info, net, &skip, walls).clear(at, at)) {
                    continue;
                }
                let moved_hole = hole.map(|h| Drill { geo: Shape::capsule(at, at, v.hole), ..h.clone() });
                if moved_hole.is_some_and(|h| self.hole_clash(&h, &pushed).is_some()) {
                    continue;
                }
                let mut moves = vec![];
                for (items, pts) in &conns {
                    let pcb::Kind::Track { layer, width, .. } = self.board.items[items[0]].kind else { continue 'step };
                    let (Some(lp), Some(ci)) = (self.ix.world.layer_pos(layer), self.info_of(items[0])) else { continue 'step };
                    let mut ended = pts.clone();
                    if let Some(last) = ended.last_mut() {
                        *last = at;
                    }
                    let f = self.field(lp, width, &ci, net, &skip, walls);
                    let Some(path) = repair(&f, &ended, true, self.slack(width)) else { continue 'step };
                    // The end at the via goes with it (`holds_more` covers that); the rest must stay joined.
                    if self.parts_company(lp, width, net, [pts, &path], &gone, done) {
                        continue 'step;
                    }
                    moves.push((items.clone(), lp, layer, width, ci, path));
                }
                walls.push(Wall { layer: None, shape: Shape::capsule(at, at, v.diameter), info, net });
                done.add(vec![it], Moved::Via { id: self.board.items[it].id, at });
                for (items, lp, layer, width, ci, path) in moves {
                    for w in path.windows(2) {
                        walls.push(Wall { layer: Some(lp), shape: Shape::capsule(w[0], w[1], width), info: ci.clone(), net });
                    }
                    let ids = items.iter().map(|&i| self.board.items[i].id).collect();
                    done.add(items, Moved::Line { ids, layer, width, path });
                }
                return Ok(vec![]);
            }
        }
        Err(it)
    }
}

pub(crate) fn closest(p: Point, a: Point, b: Point) -> Point {
    let d = b - a;
    let len2 = (d.x as f64).powi(2) + (d.y as f64).powi(2);
    if len2 == 0.0 {
        return a;
    }
    let t = (((p.x - a.x) as f64 * d.x as f64 + (p.y - a.y) as f64 * d.y as f64) / len2).clamp(0.0, 1.0);
    pt(a.x + (d.x as f64 * t).round() as Coord, a.y + (d.y as f64 * t).round() as Coord)
}
