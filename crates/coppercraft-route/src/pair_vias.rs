//! A steered pair changing layer: two vias side by side, the tracks spreading to them, and the
//! pair carrying on from them at the sizes of the new layer. See [`crate::live_pair`].

use crate::NewVia;
use crate::index::{Field, Ob, Wall};
use crate::live_pair::{Goal, Head, InteractivePair, State};
use crate::pair_ends::mid;
use crate::pair_shape::{along, unit};
use crate::pair_steer::{MOVE, NEAR, PRESS};
use coppercraft_drc::world::{Drill, Shape, distance};
use coppercraft_geom::{Coord, Point, Rect, pt};
use coppercraft_model::pcb::{Layer, NetId};
use coppercraft_model::rules::{ObjectInfo, RuleKind, applicable, of_kind};

/// How many spacings of the two vias are tried side by side, and how many ways to them.
const SPREADS: usize = 9;
const PLANS: usize = 6;
/// How many places for two vias apart are looked at, of which twice `PLANS` are tried.
const PLACES: usize = 60;
/// How far from the place asked for each via may go on its own, and in what steps.
pub(crate) const REACH: i64 = 1_000_000;
const STEP: i64 = 100_000;
const FINE: i64 = 20_000;
/// How far the pair has to get from its new vias for them to be no dead end.
const LEAVE: i64 = 1_500_000;
const AWAY: f64 = 500_000.0;

/// The two vias of a layer change, positive first, and their ground vias.
pub(crate) type Place = ([Point; 2], Vec<Point>);

impl InteractivePair {
    /// Centre to centre distance of the two vias of a layer change.
    pub fn via_spacing(&self) -> Coord {
        self.opts.via_spacing.unwrap_or(0).max(self.least_spacing())
    }

    /// The closest two vias of the pair may be: copper and drill clearance.
    fn least_spacing(&self) -> Coord {
        let gap = self.r.ix.world.clearance(&self.via_infos[0], &self.via_infos[1]);
        let d = (self.via.0 + gap).max(self.via.1 + self.hole_gap());
        (d + 9).div_euclid(10) * 10
    }

    /// The widest gap between drilled holes a rule asks for.
    fn hole_gap(&self) -> Coord {
        of_kind(&self.r.ix.world.rules, &RuleKind::HoleToHoleClearance).into_iter().filter_map(|r| r.length("GAP")).map(|l| l.0).max().unwrap_or(0)
    }

    /// The place in the stack of `to`, when the pair can change to it.
    pub(crate) fn other_layer(&self, to: Layer) -> Result<usize, String> {
        let next = self.r.ix.world.layer_pos(to).ok_or_else(|| format!("{} is not a copper layer of this board", to.word()))?;
        crate::signal(&self.r.board, to)?;
        if self.st.done {
            return Err("the pair is finished: start again to route more".into());
        }
        if next == self.st.run.layer {
            return Err("the pair is already on that layer".into());
        }
        Ok(next)
    }

    /// Finish this layer on two vias at the end of the head and carry on on `to`.
    pub fn switch_to(&mut self, to: Layer) -> Result<[NewVia; 2], String> {
        let next = self.other_layer(to)?;
        if let Some(vias) = self.turn(next) {
            self.r.flip &= !self.opts.straight_on;
            return Ok(vias);
        }
        self.press = PRESS;
        let cursor = self.cursor;
        let kept = (self.st.clone(), self.undo.clone(), self.head.clone());
        self.take_back();
        let mut out = self.switch_near(next);
        // A click close by that the vias have no room beside is taken back: the tracks go straight
        // to them, as from the pads of a ball grid array the pair could only half leave.
        while let (Err(_), Some(at)) = (&out, cursor) {
            let click = |s: &State| s.vias[0].len() == self.st.vias[0].len() && s.run.layer == self.st.run.layer && !s.done;
            if self.st.run.centre.is_empty() || self.st.end.distance(at) > NEAR as f64 || !self.undo.last().is_some_and(click) {
                break;
            }
            self.st = self.undo.pop().unwrap_or_default();
            self.settle();
            self.restyle();
            self.move_to(at);
            out = self.switch_near(next).or(out);
        }
        if out.is_err() {
            (self.st, self.undo) = (kept.0, kept.1);
            self.settle();
            (self.head, self.cursor) = (kept.2, cursor);
        }
        let vias = out?;
        self.st.dropped = cursor.or(Some(self.st.end));
        self.r.flip &= !self.opts.straight_on;
        Ok(vias)
    }

    fn switch_near(&mut self, next: usize) -> Result<[NewVia; 2], String> {
        // At the cursor when it is near enough for two tracks on their own, though the pair side by
        // side has no room to get there (out from under a ball grid array).
        let near = self.cursor.filter(|c| *c != self.head.end && !self.head.reached && mid(self.run_ends(&self.st.run).unwrap_or(self.st.run.ends)).distance(*c) < NEAR as f64);
        near.map_or(Err(String::new()), |at| self.switch_at(at, next)).or_else(|e| self.switch_at(self.head.end, next).map_err(|f| if e.is_empty() { f } else { e }))
    }

    /// Another layer from the vias just dropped, with the cursor still there: they reach every
    /// layer, so they stay as they are, and go when this is the layer the pair came from.
    fn turn(&mut self, next: usize) -> Option<[NewVia; 2]> {
        let still = |at: Point| self.cursor.is_none_or(|c| c.distance(at) <= self.via_spacing() as f64);
        let from = self.st.runs.last().filter(|_| self.st.run.centre.is_empty() && self.st.dropped.is_some_and(still))?.layer;
        let vias = self.last_vias();
        if from == next {
            let n = self.st.vias[0].len();
            while self.st.vias[0].len() == n && self.back() {}
        } else {
            self.undo.push(self.st.clone());
            self.cursor = None;
            self.open(next, self.st.run.ends);
        }
        Some(vias)
    }

    fn switch_at(&mut self, at: Point, next: usize) -> Result<[NewVia; 2], String> {
        // A click right where the vias go is not a corner: the tracks spread to them before it.
        let clicked = at == self.st.end && !self.st.run.centre.is_empty() && self.undo.last().is_some_and(|u| u.run.alike(&self.st.run));
        let saved = (self.st.clone(), self.head.clone());
        let before = if clicked { self.undo.pop() } else { None };
        if let Some(st) = &before {
            self.stand(st.clone());
        }
        let out = self.vias_at(at, next, &saved.1);
        if out.is_err() {
            self.undo.extend(before);
            self.stand(saved.0);
            self.head = saved.1;
        }
        out
    }

    fn vias_at(&mut self, at: Point, next: usize, head: &Head) -> Result<[NewVia; 2], String> {
        let c = &head.run.centre;
        let dir = if c.len() >= 2 { unit(c[c.len() - 2], c[c.len() - 1]) } else { unit(mid(self.st.run.ends), at) };
        // Along the grid, as the pads of the parts are.
        let eighth = std::f64::consts::FRAC_PI_4;
        let (sin, cos) = ((dir.1.atan2(dir.0) / eighth).round() * eighth).sin_cos();
        let dir = (cos, sin);
        // From where the tracks are: the end of the head, or of what was clicked when the head did not get here.
        let now = self.run_ends(if at == head.end { &head.run } else { &self.st.run }).unwrap_or(self.st.run.ends);
        // As close as asked for; when nothing was asked, further apart where the closest has no
        // room (between the pads of a ball grid array).
        let steps = if self.opts.via_spacing.is_some() { 1 } else { SPREADS };
        let spacing = self.via_spacing() as f64;
        let spreads = (0..steps).map(|i| spacing * (1.0 + 0.2 * i as f64));
        // Side by side across the direction of travel, else slanted, else one behind the other.
        let turns = [0.0f64, 45.0, -45.0, 90.0];
        let (mut why, mut plans, mut spare) = (None, 0, None);
        let nudges = nudges();
        let spots = spreads.flat_map(|s| nudges.iter().flat_map(move |n| turns.map(|t| (s / 2.0, *n, t))));
        for (half, nudge, turn) in spots {
            let at = at + nudge;
            let (sin, cos) = (turn + 90.0).to_radians().sin_cos();
            let axis = (dir.0 * cos - dir.1 * sin, dir.0 * sin + dir.1 * cos);
            let spots = [along(at, axis, half), along(at, axis, -half)];
            let ways = match self.orders(spots, now) {
                Ok(w) => w,
                Err(e) => {
                    why.get_or_insert(e);
                    continue;
                }
            };
            if plans >= PLANS || self.press == 0 {
                break;
            }
            plans += 1;
            if self.land(ways, next) && self.good(&mut spare) {
                return Ok(self.last_vias());
            }
            why.get_or_insert_with(|| "no room to bring both tracks to a pair of vias here".into());
        }
        if self.opts.via_spacing.is_none() {
            // Not side by side then: each where there is room for it, as between the balls of a part.
            let list = if self.press == 0 { vec![] } else { self.apart_spots(at, now) };
            // Nor beside a place the pair could not leave from.
            let (mut tries, mut dead) = (0, vec![]);
            for spots in list {
                if tries == 2 * PLANS || spots.iter().any(|s| dead.iter().any(|d| close(*s, *d))) {
                    continue;
                }
                tries += 1;
                if self.orders(spots, now).is_ok_and(|ways| self.land(ways, next)) {
                    if self.good(&mut spare) {
                        return Ok(self.last_vias());
                    }
                    dead.extend(spots);
                }
            }
        }
        if let Some([was, here]) = spare {
            self.undo.push(was);
            self.st = here;
            self.settle();
            return Ok(self.last_vias());
        }
        Err(format!("{} (move on to a more open place, or use a smaller via or spacing)", why.unwrap_or_default()))
    }

    /// Whether the pair can leave the vias just dropped. If not they are taken back, and the first of
    /// these is kept in `spare` (before and after) for when there is nothing better.
    fn good(&mut self, spare: &mut Option<[State; 2]>) -> bool {
        let before = self.r.ix.used.get();
        let good = self.leaves();
        self.press = self.press.saturating_sub(self.r.ix.used.get() - before);
        if !good {
            let was = self.undo.pop().unwrap_or_default();
            let here = std::mem::replace(&mut self.st, was.clone());
            if spare.is_none() {
                // Another place may take as long to find as this one did.
                (*spare, self.press) = (Some([was, here]), PRESS);
            }
            self.settle();
        }
        good
    }

    /// The pair gets from where it is to pads of its own close by, or some way off in any direction.
    pub(crate) fn leaves(&self) -> bool {
        let (at, layer) = (self.st.end, self.st.run.layer);
        let pads = self.own.iter().filter(|o| o.kind == 0 && o.layer.is_none_or(|l| l == layer) && o.at.distance(at) < 2.0 * LEAVE as f64);
        let pads = pads.map(|o| self.goal(o.at)).filter(|g| matches!(g, Goal::Ends(_)));
        let away = (0..8).map(|k| (f64::from(k) * std::f64::consts::FRAC_PI_4).sin_cos()).map(|(y, x)| Goal::At(along(at, (x, y), LEAVE as f64)));
        pads.chain(away).any(|g| {
            let head = self.plan(g, MOVE / 2);
            head.reached || head.end.distance(at) > AWAY
        })
    }

    /// Which via at which of the `spots`, with the places of their ground vias: only where each has
    /// room as the net it is on. What is in the way when there is no such order.
    pub(crate) fn orders(&self, spots: [Point; 2], now: [Point; 2]) -> Result<Vec<Place>, String> {
        // Each track to the via on its side first: the other way they have to cross.
        let near = nearest_first(spots, now);
        let (mut ways, mut why) = (vec![], None);
        for ends in [near, [near[1], near[0]]] {
            match self.room(ends, unit(ends[1], ends[0])) {
                Ok(ground) => ways.push((ends, ground)),
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        why.filter(|_| ways.is_empty()).map_or(Ok(ways), Err)
    }

    /// Bring both tracks to vias at one of the places `ways` and drop them there. False when they do
    /// not get there.
    pub(crate) fn land(&mut self, ways: Vec<Place>, next: usize) -> bool {
        for (ends, ground) in ways {
            // The tracks to the vias keep clear of the ground vias as well.
            let kept = self.st.ground.len();
            let beside: Vec<_> = ground.iter().map(|&at| self.through(at)).collect();
            self.st.ground.extend(beside);
            // Nor may a via pushed aside on the way there come too near one of their holes.
            let w = &self.r.ix.world;
            let nets = [self.pair.pos, self.pair.neg];
            let mut holes = self.own_holes();
            holes.extend([0, 1].map(|i| w.via_hole(ends[i], self.via.1, &self.via_infos[i], Some(nets[i]))));
            self.r.pair_holes = holes;
            // The first places are the best, but none may use up what the others need.
            let before = self.r.ix.used.get();
            let head = self.plan(Goal::Ends(ends), self.press.min(PRESS / 3));
            self.press = self.press.saturating_sub(self.r.ix.used.get() - before);
            self.st.ground.truncate(kept);
            self.r.pair_holes = self.own_holes();
            if head.reached {
                self.undo.push(self.st.clone());
                self.keep(head);
                self.drop(ends, &ground, next);
                return true;
            }
        }
        false
    }

    /// Places for the two vias near `at` with room for each on its own, the neatest first: near
    /// what was asked for, near the ends of the tracks and near each other.
    fn apart_spots(&self, at: Point, now: [Point; 2]) -> Vec<[Point; 2]> {
        let mut walls = self.r.walls_of(&self.st.moved);
        walls.extend(self.own_copper());
        let grid = |step: i64| {
            let n = REACH / step;
            (-n..=n).flat_map(move |x| (-n..=n).map(move |y| at + pt(x * step, y * step))).filter(|p| p.distance(at) <= REACH as f64)
        };
        let between = self.between_pads(at);
        let near = between.iter().copied().filter(|p| p.distance(at) <= REACH as f64);
        let gone = |o: &Ob| self.gone(o);
        let free = |i: usize, step: i64| -> Vec<Point> {
            let f = self.fields([self.pair.pos, self.pair.neg][i], &self.via_infos[i], &gone, &walls);
            grid(step).chain(near.clone()).filter(|p| self.fits(*p, &f).is_ok()).collect()
        };
        let least = self.via_spacing() as f64;
        let (mut pos, mut neg) = (free(0, STEP), free(1, STEP));
        // A place that is only just big enough lies between the steps.
        if !pos.iter().any(|a| neg.iter().any(|b| a.distance(*b) >= least)) {
            for (i, list) in [&mut pos, &mut neg].into_iter().enumerate().filter(|(_, l)| l.len() < 3) {
                *list = free(i, FINE);
            }
        }
        let nets = [Some(self.pair.pos), Some(self.pair.neg)];
        let pads: Vec<Rect> = self.pads_near(at, REACH).filter(|o| nets.contains(&o.net)).map(|o| o.shape.bbox).collect();
        let mut list: Vec<(f64, [Point; 2])> = vec![];
        for &a in &pos {
            for &b in neg.iter().filter(|b| a.distance(**b) >= least) {
                // On the pair's own pads only when there is nothing else.
                let on = [a, b].iter().filter(|v| pads.iter().any(|p| p.contains(**v))).count() as f64;
                let cost = 2.0 * mid([a, b]).distance(at) + a.distance(b) + a.distance(now[0]) + b.distance(now[1]) + on * 10.0 * REACH as f64;
                list.push((cost, [a, b]));
            }
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<[Point; 2]> = vec![];
        for (_, s) in list {
            if out.len() == PLACES {
                break;
            }
            // One try for each two places, not one for each step around them.
            if !out.iter().any(|o| (0..2).all(|i| close(o[i], s[i]))) {
                out.push(s);
            }
        }
        out
    }

    /// The pads near `at` on every layer: a via goes through them all, and the balls of a part may be
    /// on the layer the pair goes to.
    fn pads_near(&self, at: Point, reach: Coord) -> impl Iterator<Item = &Ob> {
        let ix = &self.r.ix;
        let near = move |l| ix.near(l, Rect::new(at, at).inflate(reach));
        (0..ix.world.layers.len()).flat_map(near).map(|i| &ix.obs[i]).filter(|o| self.r.is_pad(o))
    }

    /// Half way between any two pads near `at`: under a ball grid array there may be room nowhere else.
    fn between_pads(&self, at: Point) -> Vec<Point> {
        let mut pads: Vec<Point> = self.pads_near(at, 2 * REACH).map(|o| o.shape.bbox.centre()).collect();
        // One with a hole is there once for each layer.
        pads.sort_unstable_by_key(|p| (p.x, p.y));
        pads.dedup();
        let mut out: Vec<Point> = pads.iter().enumerate().flat_map(|(i, a)| pads[i + 1..].iter().filter(|b| a.distance(**b) < 2.0 * REACH as f64).map(|b| mid([*a, *b]))).collect();
        out.sort_unstable_by_key(|p| (p.x, p.y));
        out.dedup();
        out
    }

    pub(crate) fn through(&self, at: Point) -> NewVia {
        let w = &self.r.ix.world.layers;
        NewVia { at, diameter: self.via.0, hole: self.via.1, from: w[0], to: w[w.len() - 1] }
    }

    fn drop(&mut self, ends: [Point; 2], ground: &[Point], layer: usize) {
        let beside: Vec<_> = ground.iter().map(|&at| self.through(at)).collect();
        self.st.ground.extend(beside);
        let new = ends.map(|at| self.through(at));
        for (list, v) in self.st.vias.iter_mut().zip(new) {
            list.push(v);
        }
        (self.st.done, self.st.end) = (false, mid(ends));
        self.cursor = None;
        self.open(layer, ends);
    }

    fn last_vias(&self) -> [NewVia; 2] {
        [0, 1].map(|i| self.st.vias[i][self.st.vias[i].len() - 1].clone())
    }

    /// Room on every layer for the two vias (and their ground vias, which it returns), or what is
    /// in the way.
    pub(crate) fn room(&self, spots: [Point; 2], axis: (f64, f64)) -> Result<Vec<Point>, String> {
        let mut walls = self.r.walls_of(&self.st.moved);
        walls.extend(self.own_copper());
        let nets = [self.pair.pos, self.pair.neg];
        let gone = |o: &Ob| self.gone(o);
        for (i, &at) in spots.iter().enumerate() {
            self.fits(at, &self.fields(nets[i], &self.via_infos[i], &gone, &walls))?;
        }
        if !self.opts.ground_vias {
            return Ok(vec![]);
        }
        let net = self.ground_net().ok_or("there is no net named GND for the ground vias (turn them off, or name the ground net GND)")?;
        let info = self.via_info(Some(net), self.via.1);
        let step = self.least_spacing() as f64;
        let beside = [along(spots[0], axis, step), along(spots[1], axis, -step)];
        walls.extend([0, 1].map(|i| self.via_wall(i, &self.through(spots[i]))));
        let fields = self.fields(net, &info, &gone, &walls);
        for at in beside {
            self.fits(at, &fields).map_err(|e| format!("ground via: {e}"))?;
        }
        Ok(beside.to_vec())
    }

    /// Pushed aside, so no longer where the board has it.
    pub(crate) fn gone(&self, o: &Ob) -> bool {
        o.src.is_some_and(|s| self.st.moved.items.contains(&s))
    }

    /// Every layer as a via of `net` sees it.
    pub(crate) fn fields<'a>(&'a self, net: NetId, info: &'a coppercraft_drc::Info, gone: &'a dyn Fn(&Ob) -> bool, walls: &'a [Wall]) -> Vec<Field<'a>> {
        (0..self.r.ix.world.layers.len()).map(|l| Field::new(&self.r.ix, l, self.via.0, info, Some(net), gone, walls)).collect()
    }

    fn fits(&self, at: Point, fields: &[Field]) -> Result<(), String> {
        for f in fields {
            if let Some(k) = f.first_hit(at) {
                return Err(format!("no room for a via here: too close to {}", self.r.describe(k, f.walls)));
            }
            if let Some(o) = f.net.and_then(|net| self.under(f.layer, at, net, f.info)) {
                return Err(format!("no via here: it would lie under {}, which the ViasUnderSMD rule does not allow", self.r.describe(crate::index::Key::Ob(o), f.walls)));
            }
        }
        let Some(f) = fields.first() else { return Ok(()) };
        let w = &self.r.ix.world;
        let hole = w.via_hole(at, self.via.1, f.info, f.net);
        self.r.hole_clash(&hole, &self.st.moved).map_or(Ok(()), |c| Err(format!("no room for a via here: {}", self.r.describe_clash(&c))))
    }

    /// The holes of the vias dropped so far, ground vias as well.
    pub(crate) fn own_holes(&self) -> Vec<Drill> {
        let w = &self.r.ix.world;
        let [pos, neg] = &self.st.vias;
        let lists = [(pos, Some(self.pair.pos)), (neg, Some(self.pair.neg)), (&self.st.ground, self.ground_net())];
        lists.into_iter().flat_map(|(list, net)| list.iter().map(move |v| w.via_hole(v.at, v.hole, &self.via_info(net, v.hole), net))).collect()
    }

    /// The net's own SMD pad on layer `l` that a via at `at` may not lie under.
    fn under(&self, l: usize, at: Point, net: NetId, info: &coppercraft_drc::Info) -> Option<usize> {
        let ix = &self.r.ix;
        let via = Shape::capsule(at, at, self.via.0);
        ix.near(l, via.bbox).find(|&i| {
            let o = &ix.obs[i];
            let pad = o.info.map(|p| &ix.world.infos[p]).filter(|p| self.r.is_pad(o) && o.net == Some(net) && !p.has_hole());
            let rule = pad.and_then(|p| applicable(&ix.world.rules, &RuleKind::ViasUnderSmd, info, Some(p)));
            rule.is_some_and(|r| !r.get("ALLOWED").is_some_and(|a| a.eq_ignore_ascii_case("true"))) && distance(&via, &o.shape).0 <= 0.0
        })
    }

    pub(crate) fn ground_net(&self) -> Option<NetId> {
        self.r.board.nets.iter().position(|n| n.name.eq_ignore_ascii_case("GND")).map(|i| NetId(i as u32))
    }
}

/// As good as the same place for a via.
fn close(a: Point, b: Point) -> bool {
    a.distance(b) < 3.0 * STEP as f64
}

/// The place asked for, then those around it up to 0.3 mm away.
fn nudges() -> Vec<Point> {
    let ring = |r: i64| [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)].map(|(x, y)| pt(x * r, y * r));
    [vec![Point::default()], [100_000, 200_000, 300_000].into_iter().flat_map(ring).collect()].concat()
}

/// `spots` the way round that has each track go to the via on its side, from `now`.
pub(crate) fn nearest_first(spots: [Point; 2], now: [Point; 2]) -> [Point; 2] {
    let far = |e: [Point; 2]| now[0].distance(e[0]) + now[1].distance(e[1]);
    let other = [spots[1], spots[0]];
    if far(other) < far(spots) { other } else { spots }
}
