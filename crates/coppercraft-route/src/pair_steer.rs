//! Where the head of a steered pair goes on each mouse move: which way out of the pads, around or
//! past what is in the way, and into what it finishes on. See [`crate::live_pair`].

use crate::index::{Field, Key, Ob, Wall};
use crate::live_pair::{Goal, Head, InteractivePair, LeadKey, Run};
use crate::pair_lead::{COMPASS, Lane, Lead, Toward, leads};
use crate::pair_ends::mid;
use crate::pair_gap::of_pieces;
use crate::pair_path::joined;
use crate::pair_shape::{along, clean, detour, flat, half_pitch, turns, unit};
use crate::search::{self, Piece};
use crate::shove::DEPTH;
use crate::{Corner, ItemRef, Mode, NewVia, Pushed};
use coppercraft_drc::world::Shape;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::pcb;
use std::cell::OnceCell;
use std::collections::{HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// The ways out of two ends, and those straight out of ends in line with the pair.
type Leads = [Option<Arc<Vec<Lead>>>; 2];

/// How many ways out of the pads (and into the last ones) are tried on one move.
const TRIES: usize = 4;
/// Two pairs of ends nearer than this may be joined by two tracks on their own.
pub(crate) const NEAR: Coord = 3_000_000;
/// How many obstacles the searches of one move may measure, so the pair keeps up with the cursor;
/// what it cannot find within this takes another click on the way. Each search has at least `FEW`.
const WORK: usize = 20_000;
const FEW: usize = 1_500;
/// The same for everything a move does, ways out of the pads and pushing included, and for what
/// has its turn after that is used up. A layer change is one key press and may take longer.
pub(crate) const MOVE: usize = 20_000;
pub(crate) const PRESS: usize = 30 * MOVE;
/// A click is one press as well: where a move had to stop looking, it looks this much further.
pub(crate) const CLICK: usize = 5 * MOVE;
const LAST: usize = MOVE / 4;
/// And this much before the first click, once, for the ways out of the pads.
pub(crate) const ASIDE: usize = 3 * MOVE;
/// How many clicks back a stuck pair tries again from.
const BACK: usize = 3;
/// A way out of the first ends and one into the last, where there are any.
type OutIn<'a> = (Option<&'a Lead>, Option<&'a Lead>);

/// What the head may pass over, and what else is in its way.
struct Way<'a> {
    skip: &'a dyn Fn(&Ob) -> bool,
    walls: &'a [Wall],
    /// Items that did not move, part of the key for remembered leads.
    stuck: Vec<usize>,
}

impl InteractivePair {
    pub(crate) fn goal(&self, p: Point) -> Goal {
        match self.lands_at(p) {
            Some(ends) if ends != self.st.run.ends && !self.started_on(ends) => Goal::Ends(ends),
            _ => Goal::At(p),
        }
    }

    /// The route already leaves from one of these ends.
    fn started_on(&self, ends: [Point; 2]) -> bool {
        self.st.runs.iter().chain([&self.st.run]).any(|r| r.ends[0] == ends[0] || r.ends[1] == ends[1])
    }

    /// The head to `goal`, looking at no more than `most` obstacles on the way there.
    pub(crate) fn plan(&self, goal: Goal, most: usize) -> Head {
        self.work.set(most.clamp(WORK, CLICK));
        let (before, aside) = (self.r.ix.used.get(), self.aside.get());
        self.grace.set((3, most / 8));
        self.r.ix.allow(Some(most));
        let mut head = self.plan_within(goal);
        self.r.ix.allow(None);
        head.cut = !head.reached && self.r.ix.used.get() - before >= most + aside - self.aside.get();
        head
    }

    /// The head to `goal` from the last click, else, when it is stuck there (it would fold back over
    /// its own copper, or that click ran into a dead end), from the clicks before it on this layer.
    pub(crate) fn plan_back(&mut self, goal: Goal, most: usize) -> Head {
        let mut best = self.plan(goal, most);
        let mut cut = best.cut;
        let left = |h: &Head| h.end.distance(match goal { Goal::At(p) => p, Goal::Ends(e) => mid(e) });
        let last = self.st.clone();
        for back in 1..=BACK.min(self.undo.len()) {
            let st = &self.undo[self.undo.len() - back];
            if best.reached || last.run.centre.is_empty() || st.runs.len() != last.runs.len() || !st.run.alike(&last.run) {
                break;
            }
            self.stand(st.clone());
            let head = self.plan(goal, most / BACK);
            cut |= head.cut;
            if head.reached || left(&head) + (NEAR as f64) < left(&best) {
                best = Head { back, ..head };
            }
        }
        self.stand(last);
        // Not there and no nearer either, as right beside the vias: it stays where it is.
        if !best.reached && best.back == 0 && left(&best) >= left(&self.rest()) {
            best = Head { blocked: best.blocked, reached: false, ..self.rest() };
        }
        best.cut = cut && !best.reached;
        if !best.reached && best.blocked.is_empty() && best.run.centre.is_empty() {
            best.blocked = self.around_ends(&best.run);
        }
        best
    }

    /// What stands nearest around the ends of a run, to name when nothing else says why the pair
    /// does not leave them: all that is as near as they are to each other, else the first beyond.
    fn around_ends(&self, run: &Run) -> Vec<ItemRef> {
        let mut walls = self.r.walls_of(&self.st.moved);
        walls.extend(self.own_copper());
        let gone = |o: &Ob| o.src.is_some_and(|s| self.st.moved.items.contains(&s));
        let lane = self.lane(run, &gone, &walls);
        let far = run.ends[0].distance(run.ends[1]);
        let near = |k: f64| {
            let hits: Vec<Key> = (0..2).flat_map(|i| {
                let (f, at) = (lane.track(i, &walls), run.ends[i]);
                let round = COMPASS.map(|(x, y)| along(at, unit(Point::default(), Point { x: x * 1_000_000, y: y * 1_000_000 }), k * far));
                round.into_iter().chain([run.ends[1 - i]]).flat_map(|to| f.hits(at, to)).collect::<Vec<_>>()
            }).collect();
            self.r.keys(&hits)
        };
        [1.0, 2.0, 4.0, 8.0].into_iter().map(near).find(|l| !l.is_empty()).unwrap_or_default()
    }

    fn plan_within(&self, goal: Goal) -> Head {
        let left = |h: &Head| h.end.distance(match goal { Goal::At(p) => p, Goal::Ends(e) => mid(e) });
        // Pushing that does not get there is worth it only where it gets nearer.
        let best = |pushed: Option<Head>, around: Head| pushed.filter(|p| p.reached || left(p) < left(&around)).unwrap_or(around);
        match self.opts.mode {
            Mode::Shove => match self.push(goal) {
                Some(pushed) if pushed.reached => pushed,
                pushed => {
                    self.r.ix.allow(Some(LAST));
                    best(pushed, self.around(goal))
                }
            },
            Mode::HugPush => {
                let around = self.around(goal);
                if around.reached { around } else { best(self.push(goal), around) }
            }
            _ => self.around(goal),
        }
    }

    /// Our own copper so far: both tracks and the vias.
    pub(crate) fn own_copper(&self) -> Vec<Wall> {
        let mut out = vec![];
        for run in &self.st.runs {
            let Some(sides) = self.pieces(run) else { continue };
            let skip = |_: &Ob| false;
            let lane = self.lane(run, &skip, &[]);
            for (i, list) in sides.iter().enumerate() {
                out.extend(list.iter().flat_map(|p| lane.wall(i, &flat(p)).collect::<Vec<_>>()));
            }
        }
        for (i, list) in self.st.vias.iter().enumerate() {
            out.extend(list.iter().map(|v| self.via_wall(i, v)));
        }
        let net = self.ground_net();
        out.extend(self.st.ground.iter().map(|v| Wall { layer: None, shape: Shape::capsule(v.at, v.at, v.diameter), info: self.via_info(net, v.hole), net }));
        out
    }

    /// One of the pair's vias, of the size it was dropped with.
    pub(crate) fn via_wall(&self, side: usize, v: &NewVia) -> Wall {
        let net = Some([self.pair.pos, self.pair.neg][side]);
        let info = if v.hole == self.via.1 { self.via_infos[side].clone() } else { self.via_info(net, v.hole) };
        Wall { layer: None, shape: Shape::capsule(v.at, v.at, v.diameter), info, net }
    }

    fn lane<'a>(&'a self, run: &Run, skip: &'a dyn Fn(&Ob) -> bool, walls: &'a [Wall]) -> Lane<'a> {
        // What it carries on from may be nearer than that already.
        let least = if self.opts.mode == Mode::Ignore { 0 } else { self.asks(run.layer).apart.min(run.gap) };
        Lane { ix: &self.r.ix, layer: run.layer, width: run.width, gap: run.gap, infos: [&self.r.infos[run.layer], &self.neg_infos[run.layer]], nets: [self.pair.pos, self.pair.neg], skip, walls, sag: if run.round.is_some() { 1000 } else { 0 }, least, laid: &self.laid }
    }

    /// Around everything, up to the first thing in the way, or through (by the mode).
    fn around(&self, goal: Goal) -> Head {
        let mut walls = self.r.walls_of(&self.st.moved);
        walls.extend(self.own_copper());
        walls.extend(self.goal_vias(goal));
        let gone = |o: &Ob| o.src.is_some_and(|s| self.st.moved.items.contains(&s));
        // Through everything, but not through each other's pads.
        let others = |o: &Ob| {
            let pad = matches!(o.key, Some(ItemRef::Pad { .. })) || o.src.is_some_and(|s| matches!(self.r.board.items[s].kind, pcb::Kind::Pad(_) | pcb::Kind::Via(_)));
            !pad || o.net != Some(self.pair.pos) && o.net != Some(self.pair.neg)
        };
        if self.opts.mode == Mode::Ignore {
            let mut head = self.steer(goal, &Way { skip: &others, walls: &[], stuck: vec![] });
            let lane = self.lane(&head.run, &gone, &walls);
            let mut hits = vec![];
            for (i, list) in self.pieces(&head.run).iter().flatten().enumerate() {
                let f = lane.track(i, &walls);
                hits.extend(list.iter().flat_map(flat_pairs).flat_map(|(a, b)| f.hits(a, b)));
            }
            if !hits.is_empty() {
                head.blocked = self.r.keys(&hits);
            }
            return head;
        }
        self.steer(goal, &Way { skip: &gone, walls: &walls, stuck: vec![] })
    }

    /// The vias a layer change is about to drop, which are not in the state yet.
    fn goal_vias(&self, goal: Goal) -> Vec<Wall> {
        match goal {
            Goal::Ends(e) if !self.own.iter().any(|o| o.at == e[0]) => vec![self.via_wall(0, &self.through(e[0])), self.via_wall(1, &self.through(e[1]))],
            _ => vec![],
        }
    }

    /// Push other nets' tracks and vias out of the way, as [`crate::InteractiveRoute::plan_shove`] does
    /// for one track. None when it is too crowded for that.
    fn push(&self, goal: Goal) -> Option<Head> {
        let mut walls = self.r.walls_of(&self.st.moved);
        walls.extend(self.own_copper());
        walls.extend(self.goal_vias(goal));
        let nets = [Some(self.pair.pos), Some(self.pair.neg)];
        let mut stuck: HashSet<usize> = HashSet::new();
        for _ in 0..3 {
            if self.r.ix.spent() {
                break;
            }
            let skip = |o: &Ob| o.src.is_some_and(|s| self.st.moved.items.contains(&s) || (o.movable.is_some() && !nets.contains(&o.net) && !stuck.contains(&s)));
            let mut order: Vec<usize> = stuck.iter().copied().collect();
            order.sort_unstable();
            let mut head = self.steer(goal, &Way { skip: &skip, walls: &walls, stuck: [vec![usize::MAX], order].concat() });
            let Some(sides) = self.pieces(&head.run) else { return Some(head) };
            let paths = sides.map(|list| list.iter().map(flat).collect::<Vec<_>>());
            let lane = self.lane(&head.run, &skip, &walls);
            let (mut own, mut victims) = (walls.clone(), vec![]);
            for (i, list) in paths.iter().enumerate() {
                for p in list {
                    own.extend(lane.wall(i, p));
                    for v in self.r.movables_hit(head.run.layer, head.run.width, lane.infos[i], nets[i], p, &self.own_items, &walls) {
                        if !victims.contains(&v) {
                            victims.push(v);
                        }
                    }
                }
            }
            let (mut done, mut failed) = (Pushed::default(), vec![]);
            let mut fixed = stuck.clone();
            fixed.extend(&self.own_items);
            for &v in &victims {
                if self.r.ix.spent() || paths.iter().flatten().any(|p| self.r.crosses(v, p)) {
                    failed.push(v);
                    continue;
                }
                let (keep_walls, keep_done) = (own.len(), done.clone());
                if let Err(it) = self.r.shove(&mut own, &[v], &mut done, &fixed, DEPTH) {
                    own.truncate(keep_walls);
                    done = keep_done;
                    failed.push(if self.own_items.contains(&it) { v } else { it });
                }
            }
            if failed.is_empty() {
                head.moved = done;
                return Some(head);
            }
            for it in failed {
                stuck.extend(self.r.line(it).0);
            }
        }
        None
    }

    /// Ways out of `ends`, remembered: they only depend on what is in the key.
    fn leads(&self, run: &Run, ends: [Point; 2], way: &Way, (gather, hard): (Coord, bool), toward: Option<Toward>) -> Arc<Vec<Lead>> {
        let key: LeadKey = (ends, [run.layer as Coord, run.width, run.gap, gather], toward, hard, self.seen(way).finish(), way.stuck.clone());
        if let Some(l) = self.cache.borrow().get(&key) {
            return l.clone();
        }
        let find = || Arc::new(leads(&Lane { sag: 0, ..self.lane(run, way.skip, way.walls) }, ends, gather, hard, toward, (self.turned(ends), None)));
        // Most clicks need this once, and every move after it. Were it part of the first move, it
        // would be cut short there, and on each move after that again. What is pushed away differs
        // from move to move, so that is part of each, and so are the ways into the last pads.
        let first = self.undo.is_empty() && ends == self.st.run.ends;
        let left = if first && way.stuck.is_empty() { self.aside.get() } else { 0 };
        let (l, cut) = if left > 0 {
            let (l, cost) = self.r.ix.aside(left, find);
            self.aside.set(left.saturating_sub(cost));
            (l, cost >= left)
        } else {
            let l = find();
            (l, self.r.ix.spent())
        };
        // Cut short, it is tried again on the next move.
        if !cut {
            self.cache.borrow_mut().insert(key, l.clone());
        }
        l
    }

    /// One of `ends` is a pad at an angle off the 45s.
    fn turned(&self, ends: [Point; 2]) -> bool {
        self.own.iter().any(|o| o.turned && ends.contains(&o.at))
    }

    /// What stands on the board for `way`, as a hash.
    fn seen(&self, way: &Way) -> std::hash::DefaultHasher {
        let mut seen = std::hash::DefaultHasher::new();
        way.walls.iter().for_each(|w| (w.layer, w.shape.bbox.min.x, w.shape.bbox.min.y, w.shape.bbox.max.x, w.shape.bbox.max.y).hash(&mut seen));
        self.st.moved.items.len().hash(&mut seen);
        seen
    }

    /// The head to `goal`: the shortest of the ways out (and in) that gets there.
    fn steer(&self, goal: Goal, way: &Way) -> Head {
        let run = &self.st.run;
        let gather = self.opts.gather.unwrap_or(0);
        let target = match goal {
            Goal::At(p) => p,
            Goal::Ends(e) => mid(e),
        };
        // Where the pair is as it nears the ends it starts from, and those it finishes on.
        let out_to = Toward::of(run.ends, target, false);
        let from = run.centre.last().copied().unwrap_or(mid(run.ends));
        let mut best: Option<(f64, Head)> = None;
        // The less the better: how far the tracks run back on themselves, and what is missing to the
        // target. One that gets there comes before one that does not, but for a near miss that spares a
        // loop, and one that is no nearer than the start is none.
        let s = half_pitch(run.width, run.gap);
        let score = |h: &Head| {
            let short = if h.reached { 0.0 } else { h.end.distance(target) };
            let none = match goal {
                Goal::Ends(_) => !h.reached,
                Goal::At(p) => !h.reached && short >= self.st.end.distance(p),
            };
            let missed = if none { 1e12 } else if h.reached { 0.0 } else if short > 4.0 * s { 1e10 } else { 8.0 * s };
            self.wasted(&h.run) + 3.0 * short + missed
        };
        // The harder ways are often the simple ones again, and come to no more the second time.
        let mut tried: Vec<(Option<Lead>, Option<Lead>)> = vec![];
        'ways: for hard in [false, true] {
            let at = |ends, toward: Option<Toward>| [Some(self.leads(run, ends, way, (gather, hard), None)), toward.map(|t| self.leads(run, ends, way, (gather, false), Some(t)))];
            let ins = if let Goal::Ends(e) = goal { Some(at(e, Toward::of(e, from, true))) } else { None };
            // No way in: then no way out is worth looking for.
            if ins.as_ref().is_some_and(|l| l.iter().flatten().all(|l| l.is_empty())) {
                continue;
            }
            let outs = run.centre.is_empty().then(|| at(run.ends, out_to));
            let mut ways: VecDeque<_> = self.ways(run, outs.as_ref(), ins.as_ref(), target).into_iter().take(TRIES).collect();
            // Instead of a way that runs to one side and back: straight to the pointer, where the
            // pair can come together in front of it. Looked for when it is wanted.
            let mut ahead = outs.is_some() && !hard && matches!(goal, Goal::At(_));
            let line = OnceCell::new();
            while let Some((out, into)) = ways.pop_front() {
                if hard && tried.iter().any(|t| t.0.as_ref() == out && t.1.as_ref() == into) {
                    continue;
                }
                tried.push((out.cloned(), into.cloned()));
                let head = self.leg(run, out, into, target, way);
                // Never over its own copper: that is no way at all.
                if head.reached && self.doubles(&head.run) {
                    continue;
                }
                let score = score(&head);
                if head.reached && score < run.width as f64 {
                    return head;
                }
                if best.as_ref().is_none_or(|b| score < b.0) {
                    best = Some((score, head));
                }
                if self.r.ix.spent() {
                    break 'ways;
                }
                if std::mem::take(&mut ahead) {
                    let lane = Lane { sag: 0, ..self.lane(run, way.skip, way.walls) };
                    let found = line.get_or_init(|| [Some(Arc::new(leads(&lane, run.ends, gather, false, None, (self.turned(run.ends), Some(target))))), None]);
                    self.ways(run, Some(found), None, target).into_iter().rev().for_each(|w| ways.push_front(w));
                }
            }
            if best.as_ref().is_some_and(|b| b.1.reached || matches!(goal, Goal::At(_))) {
                break;
            }
        }
        let best = best.map(|b| b.1);
        if let Some(head) = best.clone().filter(|b| b.reached) {
            return head;
        }
        if self.r.ix.spent() {
            self.r.ix.allow(Some(LAST));
        }
        if let Goal::Ends(e) = goal
            && let Some(head) = self.alone(run, e, way)
        {
            return head;
        }
        best.unwrap_or_else(|| {
            // Nowhere to come together: say what stands around the pads.
            let lane = self.lane(run, way.skip, way.walls);
            let near = lane.track(0, way.walls);
            Head { run: run.clone(), blocked: self.r.keys(&near.hits(run.ends[0], run.ends[1])), end: self.st.end, ..Default::default() }
        })
    }

    /// Where the leg to `p` by each way out gets to, and whether that is all the way.
    #[cfg(test)]
    pub(crate) fn legs(&self, p: Point) -> Vec<(Point, Point, bool)> {
        let run = &self.st.run;
        let way = Way { skip: &|_| false, walls: &[], stuck: vec![] };
        let outs = self.leads(run, run.ends, &way, (0, false), None);
        self.work.set(CLICK);
        outs.iter().map(|o| (o, self.leg(run, Some(o), None, p, &way))).map(|(o, h)| (o.e, h.end, h.reached)).collect()
    }

    /// The pairings of a way out and a way in with the same side for each net, the best first.
    fn ways<'a>(&self, run: &Run, outs: Option<&'a Leads>, ins: Option<&'a Leads>, target: Point) -> Vec<OutIn<'a>> {
        let s = half_pitch(run.width, run.gap);
        let turn = |d: (f64, f64), a: Point, b: Point| {
            let t = unit(a, b);
            let c = d.0 * t.0 + d.1 * t.1;
            if a.distance(b) < s { 0.0 } else { (1.0 - c) * 2.0 * s + if c < -0.3 { 20.0 * s } else { 0.0 } }
        };
        // Apart is worse than together, but in line with the ends it is no way round.
        let apart = |l: Option<&Lead>| l.map_or(0.0, |l| l.len * if l.in_line { 1.0 } else { 1.5 });
        // Where each track runs past a way out or in, from the pads.
        let lanes = |l: &Lead, to: Point| {
            let d = unit(l.g, l.e);
            let side = (-d.1, d.0);
            let on = |k: f64| along(l.off(to, s), side, if l.left { k } else { -k });
            [[&l.paths[0][..], &[on(s)]].concat(), [&l.paths[1][..], &[on(-s)]].concat()]
        };
        let n = run.centre.len();
        let mut list = vec![];
        let all = |l: Option<&'a Leads>| l.map_or(vec![None], |l| l.iter().flatten().flat_map(|l| l.iter()).map(Some).collect());
        let (froms, intos): (Vec<Option<&Lead>>, Vec<Option<&Lead>>) = (all(outs), all(ins));
        for &out in &froms {
            let (left, at, dir) = match out {
                Some(l) => (l.left, l.e, unit(l.g, l.e)),
                None => (run.left, run.centre[n - 1], unit(run.centre[n - 2], run.centre[n - 1])),
            };
            for &into in &intos {
                // Arriving, the sides are the other way round than leaving.
                if into.is_some_and(|i| i.left == left) {
                    continue;
                }
                let to = into.map_or(target, |i| i.e);
                let mut cost = apart(out) + apart(into) + search::cost(at, to, Corner::D45) as f64 + turn(dir, at, to);
                if let Some(i) = into {
                    cost += turn(unit(i.e, i.g), at, i.e);
                }
                // No track runs off to where it then has to come back from, if another way spares that.
                let (a, b) = (out.map(|l| lanes(l, to)), into.map(|l| lanes(l, l.e)));
                for i in 0..2 {
                    let mut path = a.as_ref().map_or(vec![at], |a| a[i].clone());
                    let off = path[path.len() - 1] - out.map_or(at, |l| l.off(to, s));
                    match &b {
                        Some(b) => path.extend(b[i].iter().rev()),
                        None => path.push(target + off),
                    }
                    cost += if into.is_none() { 2.0 * detour(&path) } else { 0.0 };
                }
                list.push((cost, out, into));
            }
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        list.into_iter().map(|(_, a, b)| (a, b)).collect()
    }

    /// One leg: out along `out`, to `target` or into `into`.
    fn leg(&self, from: &Run, out: Option<&Lead>, into: Option<&Lead>, target: Point, way: &Way) -> Head {
        let mut run = from.clone();
        if let Some(l) = out {
            let to = into.map_or(target, |i| i.e);
            (run.lead, run.centre, run.left) = (Some(l.clone()), vec![l.g, l.off(to, half_pitch(run.width, run.gap))], l.left);
        }
        let to = into.map_or(target, |i| i.e);
        let nets = [Some(self.pair.pos), Some(self.pair.neg)];
        let mut ends = run.ends.to_vec();
        ends.extend(into.iter().flat_map(|i| [i.paths[0][0], i.paths[1][0]]));
        let skip = |o: &Ob| (way.skip)(o) || nets.contains(&o.net);
        // Other pads and vias of the pair's nets are in the way; the ones it runs between are not.
        let own = |o: &Ob| {
            let pad = matches!(o.key, Some(ItemRef::Pad { .. })) || o.src.is_some_and(|s| matches!(self.r.board.items[s].kind, pcb::Kind::Via(_)));
            pad && nets.contains(&o.net) && !ends.iter().any(|&e| o.shape.bbox.contains(e)) && self.opts.mode != Mode::Ignore
        };
        let walls: Vec<Wall> = way.walls.iter().filter(|w| !nets.contains(&w.net) || (w.layer.is_none() && !ends.iter().any(|&e| w.shape.bbox.contains(e)))).cloned().map(|w| Wall { net: w.net.filter(|n| !nets.contains(&Some(*n))), ..w }).collect();
        let lane = self.lane(&run, way.skip, way.walls);
        let base = run.centre.clone();
        let placed = if out.is_none() && self.opts.mode != Mode::Ignore { self.known_clear(&run, &lane, way) } else { Default::default() };
        let start = base[base.len() - 1];
        let mut last = Head { run: run.clone(), end: start, ..Default::default() };
        // A second time a little wider: the outside of a corner reaches beyond the fat track.
        for extra in [0, (half_pitch(run.width, run.gap) * 0.17) as Coord] {
            let mut fat = Field::new(&self.r.ix, run.layer, 2 * run.width + run.gap + extra, &self.r.infos[run.layer], nets[0], &skip, &walls);
            fat.own = Some(&own);
            let tries = self.set_offs(&base, to, half_pitch(run.width, run.gap), &fat);
            for (flip, first) in tries {
                let straight = first.is_empty();
                let walk = |to: Point| {
                    let mut found = self.walk(&fat, first.last().copied().unwrap_or(start), to, flip);
                    if !straight {
                        found.path.splice(0..0, [vec![start], first.clone()].concat());
                    }
                    found
                };
                let fits = |run: &mut Run, path: &[Point]| {
                    run.centre = search::dedup([&base[..], path, &into.map_or(vec![], |i| vec![i.g])].concat());
                    run.tail = into.cloned();
                    if self.opts.mode != Mode::Ignore {
                        self.fit(run, &lane);
                    }
                    turns(&run.centre) && self.check(run, &lane, &placed)
                };
                let mut found = walk(to);
                let mut good = fits(&mut run, &found.path);
                if let Some(i) = into.filter(|_| found.reached && !good) {
                    // Turning right where the two part for the last pads leaves the inside track no
                    // room: that bend goes a little before them.
                    for by in [2.0, 5.0].map(|k| along(i.e, unit(i.g, i.e), k * half_pitch(run.width, run.gap))) {
                        if good || self.r.ix.spent() || !fat.clear(i.e, by) {
                            break;
                        }
                        let mut before = walk(by);
                        before.path.push(i.e);
                        if before.reached && fits(&mut run, &before.path) {
                            (good, found) = (true, before);
                        }
                    }
                }
                let end = into.map_or(*found.path.last().unwrap_or(&start), |_| target);
                if good && (found.reached || into.is_none()) {
                    return Head { run, blocked: self.r.keys(&found.blockers), reached: found.reached, lands: into.is_some(), end, ..Default::default() };
                }
                if into.is_none() {
                    let head = self.shorten(&run, &base, (&lane, &placed), &found);
                    if head.end.distance(target) < last.end.distance(target) {
                        last = head;
                    } else if last.blocked.is_empty() {
                        last.blocked = head.blocked;
                    }
                } else if last.blocked.is_empty() {
                    last.blocked = self.r.keys(&found.blockers);
                }
                // The search went past both bends already.
                if !found.reached && straight || self.r.ix.spent() {
                    return last;
                }
            }
        }
        last
    }

    /// The ways to set off from the end of `base` to `to`, the simplest first: which way the corner
    /// bends, and the places to go by before it.
    fn set_offs(&self, base: &[Point], to: Point, s: f64, fat: &Field) -> Vec<(bool, Vec<Point>)> {
        let start = base[base.len() - 1];
        let swapped = self.bend_swapped(start, to);
        let mut list = vec![(swapped, vec![])];
        if let Some(i) = base.len().checked_sub(2).filter(|_| !self.r.flip) {
            let d = unit(base[i], start);
            // Turning right where the two came together, or beside the pads they came from, may run
            // one track over the other's pad: that bend goes a little further on.
            let mut firsts: Vec<_> = [2.0, 5.0].map(|k| (false, vec![along(start, d, k * s)])).to_vec();
            let t = unit(start, to);
            if (d.0 * t.0 + d.1 * t.1) * start.distance(to) < 2.0 * s {
                // Back past where it came from, or it would be after going on: square to one side
                // first, the nearer one.
                let side = if d.0 * t.1 - d.1 * t.0 < 0.0 { (d.1, -d.0) } else { (-d.1, d.0) };
                // The inside track keeps a piece as long as it is wide between its two corners.
                let on = along(start, d, s.max(fat.width as f64 - 2.0 * s));
                firsts.extend([6.0, 12.0].into_iter().flat_map(|k| [k, -k]).flat_map(|k| [false, true].map(|flip| (flip, vec![on, along(on, side, k * s)]))));
            }
            list.extend(firsts.into_iter().filter(|(_, p)| fat.clear(start, p[0]) && p.windows(2).all(|w| fat.clear(w[0], w[1]))));
        }
        list.push((!swapped, vec![]));
        list
    }

    fn walk(&self, fat: &Field, a: Point, b: Point, flip: bool) -> search::Found {
        let corner = self.opts.corner;
        match self.opts.mode {
            Mode::Ignore => {
                let paths = search::corner_paths(a, b, corner);
                search::Found { path: search::dedup(paths[usize::from(flip).min(paths.len() - 1)].clone()), reached: true, blockers: vec![] }
            }
            Mode::Stop => search::stop(fat, a, b, corner, flip),
            _ => {
                let walk = |b: Point| {
                    let budget = search::Budget { rounds: 12, pops: 4_000, work: self.work.get().max(FEW) };
                    let (mut found, used) = search::walk_with(fat, a, b, corner, flip, budget);
                    self.work.set(self.work.get().saturating_sub(used));
                    if self.more() {
                        found.path = search::gloss(fat, &found.path, corner);
                    }
                    found
                };
                let on = fat.hits(b, b);
                let Some(near) = beside_hits(fat, b, &on).filter(|_| !on.is_empty()) else { return walk(b) };
                // The cursor is on an obstacle: hug it, as near the cursor as there is room.
                let mut found = walk(near);
                found.blockers.extend(on);
                found.reached = false;
                found
            }
        }
    }

    /// Out of work: a little more, a few times, to finish what was begun.
    fn more(&self) -> bool {
        let (times, n) = self.grace.get();
        let on = times > 0 && self.r.ix.spent();
        if on {
            self.grace.set((times - 1, n));
            self.r.ix.allow(Some(n));
        }
        on
    }

    /// The tracks of the run so far, up to its last corner, when they are clear: looked at once, and
    /// not again on every move.
    fn known_clear(&self, run: &Run, lane: &Lane, way: &Way) -> [Vec<Point>; 2] {
        let Some(mut paths) = self.pieces(run).map(joined) else { return Default::default() };
        for p in &mut paths {
            p.pop();
        }
        let mut seen = self.seen(way);
        (&way.stuck, run.layer, run.width, run.gap).hash(&mut seen);
        paths.iter().flatten().for_each(|p| (p.x, p.y).hash(&mut seen));
        let look = || if lane.clear([&paths[0], &paths[1]], [0, 0]) { paths.clone() } else { Default::default() };
        self.placed.borrow_mut().entry(seen.finish()).or_insert_with(look).clone()
    }

    /// The longest start of the head that is clear, when all of it is not.
    /// At the least it is `base`, where the head sets off.
    fn shorten(&self, run: &Run, base: &[Point], (lane, placed): (&Lane, &[Vec<Point>; 2]), found: &search::Found) -> Head {
        let (mut full, set_off) = (run.centre.clone(), base.len() - 1);
        // Straight on, the point it sets off from is no corner; the head may still end there.
        if full.get(set_off) != base.last() {
            full.insert(set_off, base[set_off]);
        }
        let upto = |k: usize, t: f64| {
            let mut c = full[..=k].to_vec();
            if let Some(&next) = full.get(k + 1).filter(|_| t > 0.0) {
                c.push(along(full[k], unit(full[k], next), full[k].distance(next) * t));
            }
            Run { centre: search::dedup(c), tail: None, ..(*run).clone() }
        };
        let fits = |r: &mut Run| {
            self.fit(r, lane);
            turns(&r.centre) && self.check(r, lane, placed)
        };
        let head = |r: Run| Head { end: *r.centre.last().unwrap_or(&self.st.end), run: r, blocked: self.r.keys(&found.blockers), ..Default::default() };
        for k in (set_off..full.len()).rev() {
            let mut whole = upto(k, 0.0);
            if !fits(&mut whole) {
                continue;
            }
            let (mut lo, mut hi, mut best) = (0.0, 1.0, whole);
            if k + 1 < full.len() {
                for _ in 0..7 {
                    if self.r.ix.spent() {
                        break;
                    }
                    let t = (lo + hi) / 2.0;
                    let mut r = upto(k, t);
                    if fits(&mut r) { (lo, best) = (t, r) } else { hi = t }
                }
            }
            return head(best);
        }
        head(upto(set_off, 0.0))
    }

    /// How far the two tracks of a run go back on themselves.
    fn wasted(&self, run: &Run) -> f64 {
        self.pieces(run).map_or(0.0, |p| joined(p).iter().map(|p| detour(p)).sum())
    }

    /// Both tracks of a run look right and keep clear of everything and of each other. `placed` is a
    /// start of them that is known to be clear.
    fn check(&self, run: &Run, lane: &Lane, placed: &[Vec<Point>; 2]) -> bool {
        let Some(sides) = self.pieces(run) else { return false };
        let tracks = [0, 1].map(|i| of_pieces(&sides[i], run.width));
        let paths = joined(sides);
        // Where a lead meets the pair a track may turn more sharply than the centreline does.
        if !paths.iter().all(|p| clean(p, run.width)) {
            return false;
        }
        let done = [0, 1].map(|i| paths[i].iter().zip(&placed[i]).take_while(|(a, b)| a == b).count().saturating_sub(1));
        self.opts.mode == Mode::Ignore || lane.apart(&tracks) && lane.clear([&paths[0], &paths[1]], done)
    }

    /// Two tracks on their own from the run's ends to `to`, when these are near.
    fn alone(&self, run: &Run, to: [Point; 2], way: &Way) -> Option<Head> {
        let from = self.run_ends(run)?;
        // Ends further apart than that cannot be come to side by side: each is as near as the other.
        if mid(from).distance(mid(to)) > (NEAR as f64).max(to[0].distance(to[1])) {
            return None;
        }
        let lane = self.lane(run, way.skip, way.walls);
        // Vias about to be dropped may be too near the tracks that are there already.
        if !run.centre.is_empty() && !self.check(run, &lane, &self.known_clear(run, &lane, way)) {
            return None;
        }
        // The rule may ask for a wider gap between the two than their clearance: kept where there is room.
        let wider = (self.asks(run.layer).least.min(run.gap) - self.r.ix.world.clearance(lane.infos[0], lane.infos[1])).max(0);
        let pieces = self.pieces(run);
        for more in if wider > 0 { vec![wider, 0] } else { vec![0] } {
            // The pair behind them is in the way of each as well.
            let mut behind = way.walls.to_vec();
            for (i, list) in pieces.iter().flatten().enumerate() {
                behind.extend(list.iter().flat_map(|p| lane.wide_wall(i, &flat(p), more).collect::<Vec<_>>()));
            }
            for first in [0, 1] {
                let walk = |i: usize, walls: &[Wall]| {
                    let f = lane.track(i, walls);
                    let r = search::walkaround_with(&f, from[i], to[i], Corner::D45, search::PUSH);
                    (r.reached && r.path.len() > 1).then(|| search::gloss(&f, &r.path, Corner::D45))
                };
                let Some(a) = walk(first, &behind) else { continue };
                let mut walls = behind.clone();
                walls.extend(lane.wide_wall(first, &a, more));
                let Some(b) = walk(1 - first, &walls) else { continue };
                let run = Run { alone: Some(if first == 0 { [a, b] } else { [b, a] }), ..run.clone() };
                let Some(sides) = self.pieces(&run) else { continue };
                if !lane.apart(&[0, 1].map(|i| of_pieces(&sides[i], run.width))) || !joined(sides).iter().all(|p| clean(p, run.width)) {
                    continue;
                }
                return Some(Head { run, reached: true, lands: true, end: mid(to), ..Default::default() });
            }
        }
        None
    }
}

fn flat_pairs(p: &Piece) -> Vec<(Point, Point)> {
    flat(p).windows(2).map(|w| (w[0], w[1])).collect()
}

/// The clear point nearest `p` around the things it is too close to.
fn beside_hits(f: &Field, p: Point, on: &[Key]) -> Option<Point> {
    let mut near: Vec<Point> = vec![];
    for k in on {
        let hull = f.hull(*k);
        for i in 0..hull.len() {
            let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
            near.extend([a, crate::shove::closest(p, a, b)]);
        }
    }
    near.sort_by_key(|q| q.distance(p) as i64);
    near.into_iter().take_while(|_| !f.ix.spent()).find(|q| f.clear(*q, *q))
}
