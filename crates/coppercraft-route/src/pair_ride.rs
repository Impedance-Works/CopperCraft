//! The two vias of a layer change riding with the pointer: every move shows them where a click
//! would put them, and nothing is placed until then. What was chosen last (turn, spacing and how
//! far off the pointer) is tried first, so a small move of the pointer moves them a little.

use crate::index::Key;
use crate::live_pair::{InteractivePair, PairProposal, State};
use crate::pair_ends::mid;
use crate::pair_shape::{along, unit};
use crate::pair_steer::PRESS;
use coppercraft_geom::{Point, Rect, pt};
use coppercraft_model::pcb::Layer;

/// How many places a move may try to route to.
const TRIES: usize = 4;
/// The turns from side by side, tried in this order when the present one no longer fits.
const TURNS: [f64; 4] = [0.0, 45.0, -45.0, 90.0];
/// How far past half way to the next 45 degrees the way has to swing before the vias turn with it.
const STICK: f64 = 10.0;

/// Why the vias cannot go where the pointer is.
#[derive(Clone, Debug)]
pub struct Blocked {
    pub why: String,
    /// What is in the way, to ring on the drawing.
    pub at: Option<Rect>,
}

#[derive(Clone, Copy)]
struct Choice {
    turn: f64,
    spread: usize,
    off: Point,
}

pub(crate) struct Ride {
    next: usize,
    /// What was clicked when the ride began, and how many clicks that was.
    base: (State, usize),
    /// Quarter right angles turned by hand.
    hand: u8,
    /// The way of travel, snapped to 45 degrees, in degrees.
    way: Option<f64>,
    choice: Option<Choice>,
    at: Option<Point>,
    spots: [Point; 2],
    blocked: Option<Blocked>,
}

impl InteractivePair {
    /// Take two vias to `to` on the pointer. The pair stays where it is until [`Self::ride_place`].
    /// Asking for the layer the pair is on takes them off again.
    pub fn ride(&mut self, to: Layer) -> Result<(), String> {
        let next = self.r.ix.world.layer_pos(to).ok_or_else(|| format!("{} is not a copper layer of this board", to.word()))?;
        crate::signal(&self.r.board, to)?;
        let at = self.riding.as_ref().and_then(|r| r.at).or(self.cursor);
        let hand = self.riding.as_ref().map_or(0, |r| r.hand);
        self.ride_off();
        if self.st.done {
            return Err("the pair is finished: start again to route more".into());
        }
        if next == self.st.run.layer {
            return Ok(());
        }
        let base = (self.st.clone(), self.undo.len());
        let spots = [self.st.end; 2];
        self.riding = Some(Ride { next, base, hand, way: None, choice: None, at: None, spots, blocked: None });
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
        (r.hand, r.choice) = ((r.hand + 1) % 4, None);
        if let Some(at) = r.at {
            self.ride_to(at);
        }
    }

    /// The pointer is at `at`: the vias there, with both tracks led to them.
    pub fn ride_to(&mut self, at: Point) -> PairProposal {
        let Some(mut ride) = self.riding.take() else { return self.move_to(at) };
        self.unride(&ride);
        let step = ride.at.map_or(f64::MAX, |was| was.distance(at));
        ride.at = Some(at);
        self.cursor = Some(at);
        self.seek(&mut ride, at, step);
        let blocked = ride.blocked.is_some();
        self.riding = Some(ride);
        if blocked { self.move_to(at) } else { self.proposal() }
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
        let r = self.riding.as_ref().filter(|r| r.blocked.is_none() && r.at.is_some())?;
        let spots = r.spots;
        self.riding = None;
        self.cursor = None;
        Some(spots)
    }

    /// The way of travel to `at`, in degrees along the grid, keeping `was` while it is near enough.
    fn way_to(&self, at: Point, was: Option<f64>) -> f64 {
        let end = self.st.end;
        let c = &self.st.run.centre;
        let (x, y) = if end.distance(at) > self.via_spacing() as f64 {
            unit(end, at)
        } else if let [.., a, b] = c[..] {
            unit(a, b)
        } else {
            unit(mid(self.st.run.ends), at)
        };
        let raw = y.atan2(x).to_degrees();
        let off = |a: f64| ((raw - a + 540.0) % 360.0 - 180.0).abs();
        was.filter(|w| off(*w) <= 22.5 + STICK).unwrap_or_else(|| (raw / 45.0).round() * 45.0)
    }

    /// Find the place for the vias near `at`: exactly there, or no further off than their radius.
    fn seek(&mut self, ride: &mut Ride, at: Point, step: f64) {
        let way = self.way_to(at, ride.way);
        ride.way = Some(way);
        let spacing = self.via_spacing() as f64;
        let spreads = if self.opts.via_spacing.is_some() { 1 } else { 3 };
        let spots = |c: Choice| {
            let half = spacing * (1.0 + 0.2 * c.spread as f64) / 2.0;
            let (sin, cos) = (way + 90.0 + f64::from(ride.hand) * 45.0 + c.turn).to_radians().sin_cos();
            [along(at + c.off, (cos, sin), half), along(at + c.off, (cos, sin), -half)]
        };
        // The present choice first, its offset shrinking as the pointer moves on.
        let present = ride.choice.map(|c| {
            let len = Point::default().distance(c.off);
            let keep = if len > step { (len - step) / len } else { 0.0 };
            let off = pt((c.off.x as f64 * keep) as i64, (c.off.y as f64 * keep) as i64);
            [Choice { off, ..c }, c]
        });
        let turns: &[f64] = if ride.hand == 0 { &TURNS } else { &TURNS[..1] };
        let offs = offsets(self.via.0 / 2);
        let mut others: Vec<Choice> = offs.iter().flat_map(|&off| (0..spreads).flat_map(move |spread| turns.iter().map(move |&turn| Choice { turn, spread, off }))).collect();
        // After the present one, whatever moves the vias least from where they are shown.
        // Vias that were shown with room never jump further than half their spacing past the
        // pointer's own step: it is better to say there is no room.
        let was = ride.choice.filter(|_| ride.blocked.is_none()).map(|_| ride.spots);
        let moved = |c: Choice| {
            let (Some(was), [a, b]) = (was, spots(c)) else { return 0.0 };
            let straight = a.distance(was[0]).max(b.distance(was[1]));
            straight.min(a.distance(was[1]).max(b.distance(was[0])))
        };
        others.sort_by_cached_key(|&c| moved(c) as i64);
        others.retain(|&c| moved(c) <= step + spacing / 2.0);
        let now = self.run_ends(&self.st.run).unwrap_or(self.st.run.ends);
        // Where there was no room a move ago, look less hard: a failed place costs the most.
        let most = if ride.blocked.is_some() { TRIES / 2 } else { TRIES };
        let (mut why, mut tries) = (None, 0);
        for c in present.into_iter().flatten().chain(others) {
            if tries == most {
                break;
            }
            let ways = match self.orders(spots(c), now) {
                Ok(w) => w,
                Err(e) => {
                    why.get_or_insert(e);
                    continue;
                }
            };
            tries += 1;
            let ends = ways[0].0;
            match self.drop_at(ends, ride.next) {
                Ok(()) => {
                    (ride.choice, ride.spots, ride.blocked) = (Some(c), ends, None);
                    return;
                }
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        // Where they were asked for, to be shown in red.
        let asked = ride.choice.map_or(Choice { turn: 0.0, spread: 0, off: Point::default() }, |c| Choice { off: Point::default(), ..c });
        ride.spots = spots(asked);
        let in_way = self.in_way(ride.spots);
        ride.blocked = Some(Blocked { why: why.unwrap_or_else(|| "no room for two vias here".into()), at: in_way });
    }

    /// The first thing either via would hit at `spots`.
    fn in_way(&self, spots: [Point; 2]) -> Option<Rect> {
        let mut walls = self.r.walls_of(&self.st.moved);
        walls.extend(self.own_copper());
        let gone = |o: &crate::index::Ob| self.gone(o);
        let nets = [self.pair.pos, self.pair.neg];
        spots.iter().enumerate().find_map(|(i, &at)| {
            self.fields(nets[i], &self.via_infos[i], &gone, &walls).iter().find_map(|f| match f.first_hit(at)? {
                Key::Ob(o) => Some(self.r.ix.obs[o].shape.bbox),
                _ => None,
            })
        })
    }

    /// Both tracks to vias at exactly `ends`, positive first, and on on `to`: what a click on riding
    /// vias keeps.
    pub fn place_vias(&mut self, ends: [Point; 2], to: Layer) -> Result<(), String> {
        let next = self.r.ix.world.layer_pos(to).ok_or_else(|| format!("{} is not a copper layer of this board", to.word()))?;
        crate::signal(&self.r.board, to)?;
        if self.st.done {
            return Err("the pair is finished: start again to route more".into());
        }
        if next == self.st.run.layer {
            return Err("the pair is already on that layer".into());
        }
        self.drop_at(ends, next)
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
    pub(crate) fn straight_on(&self, p: Point) -> Point {
        let end = self.st.end;
        match self.st.way.filter(|_| self.st.run.centre.is_empty() && end.distance(p) < self.via_spacing() as f64) {
            Some((x, y)) => along(end, (x, y), (x * (p.x - end.x) as f64 + y * (p.y - end.y) as f64).max(0.0)),
            None => p,
        }
    }
}

/// On the pointer, then around it up to `radius` away.
fn offsets(radius: i64) -> Vec<Point> {
    let ring = |r: i64| [(1, 0), (0, 1), (-1, 0), (0, -1)].map(|(x, y)| pt(x * r, y * r));
    [vec![Point::default()], ring(radius / 2).to_vec(), ring(radius).to_vec()].concat()
}
