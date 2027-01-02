//! The two vias of a layer change riding with the pointer: every move shows them where a click
//! would put them, and nothing is placed until then. Their middle is on the pointer and their turn
//! is set when they are picked up, so one place of the pointer always gives one answer.

use crate::index::Key;
use crate::live_pair::{InteractivePair, PairProposal, State};
use crate::pair::max_uncoupled;
use crate::pair_ends::mid;
use crate::pair_shape::{along, unit};
use crate::pair_steer::PRESS;
use crate::pair_vias::nearest_first;
use coppercraft_drc::ItemRef;
use coppercraft_geom::{Coord, Point, Rect, pt};
use std::sync::atomic::{AtomicBool, Ordering};
use coppercraft_model::pcb::{Kind, Layer};

/// The widest the two vias are stood apart, centre to centre, and the steps up to it from the
/// rule's closest: wider only where the closest does not go.
const WIDEST: Coord = 1_400_000;
const RUNG: Coord = 100_000;

/// How far from the pointer a free place is looked for, in what steps, and how often the tracks are
/// tried there.
pub const NEAREST: i64 = 2_000_000;
const STEP: i64 = 100_000;
const TRIES: usize = 40;

/// The places around a point, the closest first.
fn rings() -> Vec<Point> {
    let n = NEAREST / STEP;
    let all = (-n..=n).flat_map(|x| (-n..=n).map(move |y| pt(x * STEP, y * STEP)));
    let mut out: Vec<Point> = all.filter(|p| *p != Point::default() && p.distance(Point::default()) <= NEAREST as f64).collect();
    out.sort_by_key(|p| (p.x * p.x + p.y * p.y, p.y, p.x));
    out
}

/// Why the vias cannot go where the pointer is.
#[derive(Clone, Debug)]
pub struct Blocked {
    pub why: String,
    /// What is in the way, to ring on the drawing.
    pub at: Option<Rect>,
}

#[derive(Clone)]
pub(crate) struct Ride {
    next: usize,
    /// What was clicked when the ride began, and how many clicks that was.
    base: (State, usize),
    /// Quarter right angles the vias are turned: kept as the pointer moves.
    hand: u8,
    /// The turn was set with Space: no other is tried.
    turned: bool,
    /// The way of travel when they were picked up, along the grid, in degrees.
    way: Option<f64>,
    at: Option<Point>,
    /// The spacing set by hand; else the closest that goes.
    space: Option<Coord>,
    spots: [Point; 2],
    blocked: Option<Blocked>,
    /// Both tracks have been led to the vias: until then there is only room for them.
    routed: bool,
    /// The difference in length that a turn chosen here leaves, where that breaks the pair's rule.
    skew: Option<Coord>,
}

impl InteractivePair {
    /// Take two vias to `to` on the pointer. The pair stays where it is until [`Self::ride_place`].
    /// Asking for the layer the pair is on takes them off again.
    pub fn ride(&mut self, to: Layer) -> Result<(), String> {
        let next = self.r.ix.world.layer_pos(to).ok_or_else(|| format!("{} is not a copper layer of this board", to.word()))?;
        crate::signal(&self.r.board, to)?;
        let at = self.riding.as_ref().and_then(|r| r.at).or(self.cursor);
        let (hand, turned, way, space) = self.riding.as_ref().map_or((0, false, None, None), |r| (r.hand, r.turned, r.way, r.space));
        self.ride_off();
        if self.st.done {
            return Err("the pair is finished: start again to route more".into());
        }
        if next == self.st.run.layer {
            return Ok(());
        }
        let base = (self.st.clone(), self.undo.len());
        let spots = [self.st.end; 2];
        self.riding = Some(Ride { next, base, hand, turned, way, at: None, space, spots, blocked: None, routed: false, skew: None });
        if let Some(at) = at {
            self.ride_to(at);
        }
        Ok(())
    }

    /// The layer the riding vias go to, and where they are shown, positive first.
    pub fn riding(&self) -> Option<(Layer, [Point; 2], Option<&Blocked>)> {
        let r = self.riding.as_ref()?;
        Some((self.r.ix.world.layers[r.next], r.spots, r.blocked.as_ref()))
    }

    /// The layer the pair is going to while vias ride, else the one it is on.
    pub fn target_layer(&self) -> Layer {
        self.riding().map_or_else(|| self.layer(), |r| r.0)
    }

    /// Turn the riding vias 45 degrees further.
    pub fn ride_turn(&mut self) {
        let Some(r) = &mut self.riding else { return };
        (r.hand, r.turned) = ((r.hand + 1) % 4, true);
        if let Some(at) = r.at {
            self.ride_to(at);
        }
    }

    /// Stand the riding vias one step wider or narrower by hand. Past the widest or the closest
    /// they go back to standing at the closest spacing that goes. A spacing set this way stays
    /// until they are placed or taken off.
    pub fn ride_space(&mut self, wider: bool) {
        let Some(mut r) = self.riding.take() else { return };
        let now = r.space.unwrap_or_else(|| r.spots[0].distance(r.spots[1]).round() as Coord);
        let rungs = self.rungs(r.next);
        let next = if wider { rungs.into_iter().find(|&d| d > now + RUNG / 10) } else { rungs.into_iter().rev().find(|&d| d < now - RUNG / 10) };
        r.space = next;
        let at = r.at;
        self.riding = Some(r);
        if let Some(at) = at {
            self.ride_to(at);
        }
    }

    /// How far apart the riding vias are shown, and whether that was set by hand.
    pub fn ride_spacing(&self) -> Option<(Coord, bool)> {
        let r = self.riding.as_ref().filter(|r| r.at.is_some())?;
        Some((r.spots[0].distance(r.spots[1]).round() as Coord, r.space.is_some()))
    }

    /// The spacings the vias may stand at for a change to the layer at `next`, the closest first:
    /// the rule's closest, then each step up to [`WIDEST`] that keeps the tracks' spread to the
    /// vias and back within the pair rule's maximum uncoupled length. A spacing the pair was
    /// given is the only one.
    fn rungs(&self, next: usize) -> Vec<Coord> {
        let least = self.via_spacing();
        if self.opts.via_spacing.is_some() {
            return vec![least];
        }
        let split = self.split_limit(next);
        let coupled = self.st.run.width + self.st.run.gap;
        // Each track leaves the other by half the difference at 45 degrees, and comes back.
        let within = move |d: Coord| split.is_none_or(|m| (d - coupled).max(0) as f64 * std::f64::consts::SQRT_2 <= m as f64);
        let wider = (least / RUNG + 1..=WIDEST / RUNG).map(|n| n * RUNG).filter(|&d| within(d));
        std::iter::once(least).chain(wider).collect()
    }

    /// The pair rule's maximum uncoupled length, the tighter of the two layers'.
    fn split_limit(&self, next: usize) -> Option<Coord> {
        [self.st.run.layer, next].into_iter().filter_map(|l| max_uncoupled(&self.r.ix.world, &self.r.board, &self.pair, l)).min()
    }

    /// The pointer is at `at`: the vias there, and whether they have room. Quick enough for every
    /// move; the tracks are led to them by [`Self::ride_route`].
    pub fn ride_to(&mut self, at: Point) -> PairProposal {
        let Some(mut ride) = self.riding.take() else { return self.move_to(at) };
        self.unride(&ride);
        ride.at = Some(at);
        self.cursor = Some(at);
        self.look(&mut ride, at);
        self.riding = Some(ride);
        // No head: it must not end at vias it has not been led to.
        self.placed()
    }

    /// Turn the riding vias as a free place was found, which leaves the turn to be chosen.
    pub fn ride_use_turn(&mut self, hand: u8) {
        if let Some(r) = self.riding.as_mut().filter(|r| !r.turned) {
            r.hand = hand % 4;
        }
    }

    /// Lead both tracks to the riding vias, which can take far longer than a move: the app does it
    /// on a copy of the pair when the pointer rests.
    pub fn ride_route(&mut self) {
        let Some(mut ride) = self.riding.take() else { return };
        if let (Some(at), false, None) = (ride.at, ride.routed, &ride.blocked) {
            self.reach(&mut ride, at);
        }
        self.riding = Some(ride);
    }

    /// The place closest to the pointer, within [`NEAREST`] of it, where the riding vias can go:
    /// their tracks are led to them there, so a click on it places them. None when none is found,
    /// or `stop` is set. It takes long: for a copy of the pair on a thread of its own.
    pub fn ride_nearest(mut self, stop: &AtomicBool) -> Option<(Point, [Point; 2], u8)> {
        let mut ride = self.riding.take()?;
        let (at, hand) = (ride.at?, ride.hand);
        // Places too far from where the tracks of one just tried could not get to.
        let (mut tries, mut dead): (usize, Vec<Point>) = (0, vec![]);
        for off in rings() {
            let near = at + off;
            if tries == TRIES || stop.load(Ordering::Relaxed) {
                break;
            }
            if dead.iter().any(|d| d.distance(near) < 3.0 * STEP as f64) {
                continue;
            }
            self.unride(&ride);
            // Every place is tried from the turn in use, as a click on it will be.
            ride.hand = hand;
            self.look(&mut ride, near);
            if ride.blocked.is_some() {
                continue;
            }
            tries += 1;
            self.reach(&mut ride, near);
            if ride.routed {
                return Some((near, ride.spots, ride.hand));
            }
            dead.push(near);
        }
        None
    }

    /// Whether the riding vias are known to go, or not: false while the tracks are still to be led.
    pub fn ride_ready(&self) -> bool {
        self.riding.as_ref().is_none_or(|r| r.routed || r.blocked.is_some())
    }

    /// Back to what was clicked when the ride began.
    fn unride(&mut self, ride: &Ride) {
        self.undo.truncate(ride.base.1);
        self.stand(ride.base.0.clone());
        self.settle();
    }

    /// Take the vias off the pointer, placing nothing.
    pub fn ride_off(&mut self) {
        if let Some(r) = self.riding.take() {
            self.unride(&r);
        }
    }

    /// Place the vias as they are shown and carry on on their layer: the spots, positive first, for
    /// [`Self::place_vias`]. None when there is no room there; they stay on the pointer.
    pub fn ride_place(&mut self) -> Option<[Point; 2]> {
        self.ride_route();
        let r = self.riding.as_ref().filter(|r| r.blocked.is_none() && r.at.is_some())?;
        let spots = r.spots;
        self.riding = None;
        self.cursor = None;
        Some(spots)
    }

    /// The way of travel to `at`, in degrees along the grid.
    fn way_to(&self, at: Point) -> f64 {
        let end = self.st.end;
        let c = &self.st.run.centre;
        let (x, y) = if end.distance(at) > self.via_spacing() as f64 {
            unit(end, at)
        } else if let [.., a, b] = c[..] {
            unit(a, b)
        } else {
            unit(mid(self.st.run.ends), at)
        };
        (y.atan2(x).to_degrees() / 45.0).round() * 45.0
    }

    /// The places of the two vias with their middle at `at`, positive via first: turn by turn, each
    /// through its spacings, the closest first. The turn in use comes first; then, unless Space set
    /// it, the others, the nearest first.
    fn pairs_of_spots(&mut self, ride: &mut Ride, at: Point) -> Vec<(u8, [Point; 2])> {
        let way = *ride.way.get_or_insert_with(|| self.way_to(at));
        let spacings = match ride.space {
            Some(d) => vec![d.max(self.via_spacing())],
            None => self.rungs(ride.next),
        };
        let now = ride.hand;
        let turns = [0, 1, 3, 2].iter().take(if ride.turned { 1 } else { 4 }).map(|&t| (now + t) % 4);
        let spot = |hand: u8, d: Coord| {
            let (sin, cos) = (way + 90.0 + f64::from(hand) * 45.0).to_radians().sin_cos();
            (hand, [1.0, -1.0].map(|side| along(at, (cos, sin), side * d as f64 / 2.0)))
        };
        turns.flat_map(|hand| spacings.iter().map(move |&d| spot(hand, d))).collect()
    }

    /// The vias at the closest spacing that has room for them, or what is in the way. Only the turn
    /// in use is shown as the pointer moves: where another has room, the answer waits for the rest.
    fn look(&mut self, ride: &mut Ride, at: Point) {
        let now = self.run_ends(&self.st.run).unwrap_or(self.st.run.ends);
        (ride.routed, ride.skew) = (false, None);
        let spots = self.pairs_of_spots(ride, at);
        let shown = nearest_first(spots[0].1, now);
        if let Some((hand, ways)) = spots.iter().find_map(|&(h, s)| Some((h, self.orders(s, now).ok()?))) {
            (ride.spots, ride.blocked) = (if hand == ride.hand { ways[0].0 } else { shown }, None);
            return;
        }
        ride.spots = shown;
        let (mut why, at) = match self.in_way(ride.spots) {
            Some((name, at)) => (format!("too close to {name}"), Some(at)),
            None => (self.orders(ride.spots, now).err().unwrap_or_else(|| "no room for two vias here".into()), None),
        };
        why.push_str(&self.spacing_note(ride));
        ride.blocked = Some(Blocked { why, at });
    }

    /// Both tracks to vias, of the first turn that keeps the pair within its length rule; where
    /// none does, of the nearest turn they can get to. With no rule, the nearest turn, and of two
    /// as near the one that leaves less difference in length.
    fn reach(&mut self, ride: &mut Ride, at: Point) {
        let now = self.run_ends(&self.st.run).unwrap_or(self.st.run.ends);
        let (hand, spots) = (ride.hand, self.pairs_of_spots(ride, at));
        // One for each turn that gets there: how it stands, and the length it leaves.
        let mut got = vec![];
        for (n, turn) in spots.chunk_by(|a, b| a.0 == b.0).enumerate() {
            for &(turn, spots) in turn {
                let Ok(ways) = self.orders(spots, now) else { continue };
                if self.drop_at(ways[0].0, ride.next).is_ok() {
                    let numbers = self.placed().numbers;
                    let over = numbers.tolerance.is_some_and(|t| numbers.difference > t);
                    got.push((turn, ways[0].0, self.st.clone(), self.undo.split_off(ride.base.1), numbers.difference, over, numbers.tolerance.is_some()));
                    self.unride(ride);
                    break;
                }
            }
            // The two 45 degree turns are as near as each other: with no rule, both are tried.
            let enough = got.last().is_some_and(|g| if g.6 { !g.5 } else { n != 1 });
            if enough || (n == 2 && got.iter().any(|g| !g.6)) {
                break;
            }
        }
        let best = got.iter().position(|g| g.6 && !g.5).unwrap_or_else(|| {
            // 45 degrees either way from the turn in use.
            let near = |turn: u8| (turn + 4 - hand) % 4 % 2 == 1;
            match got.first() {
                Some(g) if !g.6 && near(g.0) => (0..got.len()).filter(|&i| near(got[i].0)).min_by_key(|&i| got[i].4).unwrap_or(0),
                _ => 0,
            }
        });
        if best < got.len() {
            let (turn, spots, state, undo, difference, over, _) = got.swap_remove(best);
            self.undo.extend(undo);
            self.stand(state);
            self.settle();
            (ride.hand, ride.spots, ride.routed) = (turn, spots, true);
            ride.skew = (over && turn != hand).then_some(difference);
            return;
        }
        let why = format!("no way to bring both tracks to vias here{}", self.spacing_note(ride));
        ride.blocked = Some(Blocked { why, at: None });
    }

    /// The difference in length of the pair, start to vias, where the riding vias were turned by
    /// themselves to a place that breaks the length rule.
    pub fn ride_skew(&self) -> Option<Coord> {
        self.riding.as_ref().and_then(|r| r.skew)
    }

    /// What kept the vias from standing otherwise, to add to why they do not go.
    fn spacing_note(&self, ride: &Ride) -> String {
        match (ride.space.is_some(), ride.turned) {
            (true, true) => return " at the via spacing and turn set by hand".into(),
            (true, false) => return " at the via spacing set by hand".into(),
            (false, true) => return " at the turn set with Space".into(),
            _ => {}
        }
        let top = self.rungs(ride.next).pop().unwrap_or_default();
        match self.split_limit(ride.next) {
            Some(_) if self.opts.via_spacing.is_none() && top < WIDEST - RUNG => format!(" (the pair rule's maximum uncoupled length keeps the vias within {:.2} mm)", top as f64 / 1e6),
            _ => String::new(),
        }
    }

    /// The first thing either via would hit at `spots`: its name and where it is.
    fn in_way(&self, spots: [Point; 2]) -> Option<(String, Rect)> {
        let mut walls = self.r.walls_of(&self.st.moved);
        walls.extend(self.own_copper());
        let gone = |o: &crate::index::Ob| self.gone(o);
        let nets = [self.pair.pos, self.pair.neg];
        spots.iter().enumerate().find_map(|(i, &at)| {
            self.fields(nets[i], &self.via_infos[i], &gone, &walls).iter().find_map(|f| match f.first_hit(at)? {
                Key::Ob(o) => Some((self.named(o), self.r.ix.obs[o].shape.bbox)),
                _ => None,
            })
        })
    }

    /// An obstacle as a person would name it: `pad U3.1 (GND)`, `via (VBUS)`.
    fn named(&self, o: usize) -> String {
        let ob = &self.r.ix.obs[o];
        let what = match (&ob.key, ob.src.map(|i| &self.r.board.items[i].kind)) {
            (None, _) => return "the board edge".into(),
            (Some(k @ ItemRef::Pad { .. }), _) => format!("pad {k}"),
            (Some(ItemRef::Part { designator, .. }), _) => format!("part of {designator}"),
            (_, Some(Kind::Via(_))) => "a via".into(),
            (_, Some(Kind::Track { .. } | Kind::Arc { .. })) => "a track".into(),
            (_, Some(Kind::Pad(_))) => "a pad".into(),
            _ => "copper".into(),
        };
        ob.net.and_then(|n| self.r.board.net_name(n)).map_or(what.clone(), |n| format!("{what} ({n})"))
    }

    /// Both tracks to vias at exactly `ends`, positive first, and on on `to`: what a click on riding
    /// vias keeps.
    pub fn place_vias(&mut self, ends: [Point; 2], to: Layer) -> Result<(), String> {
        let next = self.other_layer(to)?;
        self.drop_at(ends, next)?;
        self.r.flip &= !self.opts.straight_on;
        Ok(())
    }

    fn drop_at(&mut self, ends: [Point; 2], next: usize) -> Result<(), String> {
        // The same from a click on the app as from the command, whatever was looked at before.
        self.r.ix.forget();
        self.settle();
        self.press = PRESS;
        let from = self.st.end;
        let ground = self.room(ends, unit(ends[1], ends[0]))?;
        if !self.land(vec![(ends, ground)], next) {
            return Err("no way to bring both tracks to vias here".into());
        }
        // The pair goes on the way it came, square to its vias.
        let (x, y) = unit(ends[1], ends[0]);
        let ahead = if (-y) * (self.st.end.x - from.x) as f64 + x * (self.st.end.y - from.y) as f64 >= 0.0 { (-y, x) } else { (y, -x) };
        self.st.way = Some(ahead);
        self.st.dropped = Some(self.st.end);
        Ok(())
    }

    /// Just after a layer change, with the pointer still on the vias: straight on the way the pair
    /// was going, not wherever the pointer happens to lie from them.
    pub(crate) fn lead_off(&self, p: Point) -> Point {
        let end = self.st.end;
        match self.st.way.filter(|_| self.st.run.centre.is_empty() && end.distance(p) < self.via_spacing() as f64) {
            Some((x, y)) => along(end, (x, y), (x * (p.x - end.x) as f64 + y * (p.y - end.y) as f64).max(0.0)),
            None => p,
        }
    }
}
