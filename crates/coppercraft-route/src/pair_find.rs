//! A pair that finds its own way to its last pads, changing layer where it must. A search over a
//! coarse [`Map`] plans the way; the router of [`crate::live_pair`] then follows it, corner by corner
//! and via by via, as if a person had clicked there. Where it cannot follow, that place gets dearer
//! and the search runs again. So a wrong plan costs time, never a wrong track.

use crate::live_pair::{InteractivePair, PairProposal, State};
use crate::pair_ends::{ends_at, layer_title, mid};
use crate::pair_lead::COMPASS;
use crate::pair_map::{FREE, FULL, Map, Sheet, TIGHT};
use crate::pair_steer::NEAR;
use crate::pair_vias::REACH;
use crate::search::corner_paths;
use crate::Corner;
use coppercraft_drc::names;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::pcb::Layer;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};

/// How often it plans again, and how many obstacles the router may look at in all.
const ROUNDS: usize = 24;
const WORK: usize = 12_000_000;
/// What a millimetre costs, and two vias, a bend and a place the router got stuck at.
const MM: u32 = 200;
const VIAS: u32 = 5 * MM;
const APART: u32 = 3 * MM;
/// The same where only the smallest vias of the rules fit.
const SMALL: u32 = 6 * MM;
const BEND: u32 = MM / 5;
const STUCK: u32 = 2 * MM;
/// Open, tight, with room only for thinner tracks, and only for one track at a time: how much dearer a cell is.
const OPEN: u32 = 2;
const SNUG: u32 = 3;
const THIN: u32 = 4;
const SINGLE: u32 = 6;
/// The router got to a place when it is this near.
const THERE: f64 = 250_000.0;
/// The vias of a layer change are at most this far from the place planned for them.
const ASIDE: f64 = 1_500_000.0;
/// Where it got stuck, this much of the way ahead gets dearer, and this far to each side.
const AHEAD: f64 = 1_200_000.0;
const BESIDE: Coord = 250_000;
const VIAS_BESIDE: Coord = 500_000;
/// It gets thin this much before it must be.
const BEFORE: f64 = 1_000_000.0;

/// One step of a way that was found, as a person would do it with the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hop {
    /// A click.
    To(Point),
    /// The vias at a place, and on on that layer.
    Change(Point, Layer),
    /// Tracks this wide from here on; None: as wide as before.
    Width(Option<Coord>),
    /// Vias of this diameter and hole from here on; None: the usual ones.
    Vias(Option<(Coord, Coord)>),
}

/// What the search knows besides the map: the ends, and what was learnt.
struct Search<'a> {
    map: &'a Map,
    start: (usize, usize),
    ends: [Point; 2],
    /// How far from each end other things may lie between its two pads.
    inside: [f64; 2],
    /// The layer of the last pads; None: any.
    last: Option<usize>,
    /// How far apart two vias are, and two of the smallest.
    spacing: [Coord; 2],
    dear: HashMap<(usize, usize), u32>,
    dear_vias: HashMap<usize, u32>,
    /// How often it got stuck at a place.
    stuck: HashMap<Point, i64>,
    /// What two vias at a cell cost, once asked. 0 is not asked yet.
    vias: Vec<u32>,
    /// The flag that tells the search to stop.
    stop: Option<&'a AtomicBool>,
}

/// Why the search gave up: no way on, or it was told to stop.
enum Lost {
    Nowhere(Point, usize),
    Stopped,
}

/// Whether the stop flag, if any, is set.
fn stopped(flag: Option<&AtomicBool>) -> bool {
    flag.is_some_and(|f| f.load(Ordering::Relaxed))
}

/// A cell on a layer, and what it cost to get there.
#[derive(Clone, Copy)]
struct Spot {
    layer: usize,
    cell: usize,
    cost: u32,
}

impl Search<'_> {
    /// How much dearer than an open board a cell is; None where the pair cannot be.
    fn room(&self, layer: usize, cell: usize) -> Option<u32> {
        let (both, one) = (self.map.both[layer].as_ref()?[cell], self.map.one[layer].as_ref()?[cell]);
        match both {
            FREE => return Some(OPEN),
            TIGHT => return Some(SNUG),
            _ => {}
        }
        if self.map.thin[layer].as_ref().is_some_and(|t| t.1[cell] != FULL) {
            return Some(THIN);
        }
        let at = self.map.at(cell);
        let near = |i: usize| {
            let d = at.distance(self.ends[i]);
            d < self.inside[i] || d < NEAR as f64 && one != FULL
        };
        (near(0) || near(1)).then_some(SINGLE)
    }

    /// The cost of a step to `cell`, `slanted` or not.
    fn step(&self, layer: usize, cell: usize, slanted: bool) -> Option<u32> {
        let base = (self.map.cell as u64 * u64::from(MM) / 1_000_000 / u64::from(OPEN)) as u32;
        let room = self.room(layer, cell)? + self.map.poured[layer].as_ref().map_or(0, |s| u32::from(s[cell]));
        let more = if self.dear.is_empty() { 0 } else { self.dear.get(&(layer, cell)).copied().unwrap_or(0) };
        Some(base * room * if slanted { 7 } else { 5 } / 5 + more)
    }

    /// The cost of two vias at a cell, side by side or each where it has room.
    fn change(&mut self, cell: usize) -> Option<u32> {
        if self.vias[cell] == 0 {
            let small = |m: &Map| m.small.as_ref().and_then(|s| Some(self.look(cell, s, self.spacing[1])? + SMALL));
            self.vias[cell] = self.look(cell, &self.map.via, self.spacing[0]).or_else(|| small(self.map)).unwrap_or(u32::MAX);
        }
        Some(self.vias[cell]).filter(|c| *c != u32::MAX).map(|c| c + self.dear_vias.get(&cell).copied().unwrap_or(0))
    }

    /// Whether only the smallest vias have room at a cell.
    fn only_small(&self, cell: usize) -> bool {
        self.map.small.is_some() && self.look(cell, &self.map.via, self.spacing[0]).is_none()
    }

    fn look(&self, cell: usize, via: &Sheet, spacing: Coord) -> Option<u32> {
        let m = self.map;
        let n = (spacing as f64 / 2.0 / m.cell as f64).ceil() as i64;
        let k = (spacing as f64 / 2.0 / m.cell as f64 * std::f64::consts::FRAC_1_SQRT_2).ceil() as i64;
        let room = |x: i64, y: i64| m.beside(cell, x, y).map_or(FULL, |i| via[i]);
        let side = [(n, 0), (0, n), (k, k), (k, -k)].into_iter().map(|(x, y)| room(x, y).max(room(-x, -y))).min()?;
        if side != FULL {
            return Some(VIAS + if side == TIGHT { MM } else { 0 });
        }
        let free: Vec<Point> = m.disc(cell, REACH).filter(|&i| via[i] != FULL).map(|i| m.at(i)).collect();
        let far = (spacing - m.cell / 2) as f64;
        free.iter().enumerate().any(|(i, a)| free[i + 1..].iter().any(|b| a.distance(*b) >= far)).then_some(VIAS + APART)
    }

    /// The cheapest way from the start to the last pads, cell by cell. When there is none: the place
    /// and layer nearest to them.
    fn way(&mut self) -> Result<Vec<Spot>, Lost> {
        let n = self.map.cells();
        let goal = self.map.cell_of(self.ends[1]);
        let layers: Vec<usize> = (0..self.map.both.len()).filter(|&l| self.map.both[l].is_some()).collect();
        let (gx, gy) = ((goal % self.map.wide) as i64, (goal / self.map.wide) as i64);
        let base = (self.map.cell as u64 * u64::from(MM) / 1_000_000) as u32;
        let last = self.last;
        let wide = self.map.wide;
        let left = |l: usize, c: usize| {
            let (dx, dy) = (((c % wide) as i64 - gx).unsigned_abs() as u32, ((c / wide) as i64 - gy).unsigned_abs() as u32);
            let slanted = dx.min(dy);
            base * (dx.max(dy) - slanted) + base * 7 / 5 * slanted + if last.is_some_and(|w| w != l) { VIAS } else { 0 }
        };
        // What it costs to get to each cell, and from where: a direction, or a layer after those.
        let (mut cost, mut from) = (vec![u32::MAX; n * self.map.both.len()], vec![u8::MAX; n * self.map.both.len()]);
        let mut open = BinaryHeap::new();
        let first = self.start.0 * n + self.start.1;
        cost[first] = 0;
        open.push(Reverse((left(self.start.0, self.start.1), first)));
        let mut nearest = (u32::MAX, first);
        let mut taken = 0;
        while let Some(Reverse((f, i))) = open.pop() {
            taken += 1;
            if taken >= 4096 {
                taken = 0;
                if stopped(self.stop) {
                    return Err(Lost::Stopped);
                }
            }
            let (l, c, g) = (i / n, i % n, cost[i]);
            nearest = nearest.min((left(l, c), i));
            if f > g + left(l, c) {
                continue;
            }
            if c == goal && last.is_none_or(|w| w == l) {
                return Ok(self.back(i, &cost, &from));
            }
            let was = from[i];
            for (d, (x, y)) in COMPASS.into_iter().enumerate() {
                let turn = if was < 8 { (d as u8 + 8 - was) % 8 } else { 0 };
                // Never back over its own track.
                if (3..=5).contains(&turn) {
                    continue;
                }
                let Some(to) = self.map.beside(c, x, y) else { continue };
                let Some(step) = self.step(l, to, d % 2 == 1) else { continue };
                let g = g + step + match turn { 0 => 0, 1 | 7 => BEND, _ => 3 * BEND };
                let j = l * n + to;
                if g < cost[j] {
                    (cost[j], from[j]) = (g, d as u8);
                    open.push(Reverse((g + left(l, to), j)));
                }
            }
            let Some(vias) = self.change(c).filter(|_| was < 8 || was == u8::MAX) else { continue };
            for &to in layers.iter().filter(|&&to| to != l) {
                if self.room(to, c).is_some() && g + vias < cost[to * n + c] {
                    (cost[to * n + c], from[to * n + c]) = (g + vias, 8 + l as u8);
                    open.push(Reverse((g + vias + left(to, c), to * n + c)));
                }
            }
        }
        Err(Lost::Nowhere(self.map.at(nearest.1 % n), nearest.1 / n))
    }

    fn back(&self, mut i: usize, cost: &[u32], from: &[u8]) -> Vec<Spot> {
        let n = self.map.cells();
        let first = self.start.0 * n + self.start.1;
        let mut out = vec![];
        loop {
            out.push(Spot { layer: i / n, cell: i % n, cost: cost[i] });
            if i == first {
                break;
            }
            i = match from[i] {
                d @ 0..8 => {
                    let (x, y) = COMPASS[usize::from(d)];
                    (i as i64 - y * self.map.wide as i64 - x) as usize
                }
                l => usize::from(l - 8) * n + i % n,
            };
        }
        out.reverse();
        out
    }

    /// Whether the pair can go straight to a later spot, with one bend, for no more than the way.
    fn direct(&self, a: Spot, b: Spot) -> bool {
        let most = b.cost - a.cost + BEND;
        let (p, q) = (self.map.at(a.cell), self.map.at(b.cell));
        corner_paths(p, q, Corner::D45).iter().any(|path| {
            let mut sum = 0;
            path.windows(2).all(|w| {
                let d = w[1] - w[0];
                let n = d.x.abs().max(d.y.abs()) / self.map.cell;
                let (x, y) = (d.x.signum(), d.y.signum());
                let from = self.map.cell_of(w[0]);
                (1..=n).all(|k| {
                    let step = self.map.beside(from, x * k, y * k).and_then(|c| self.step(a.layer, c, x != 0 && y != 0));
                    sum += step.unwrap_or(0);
                    step.is_some() && sum <= most
                })
            })
        })
    }

    /// How wide the pair is from each spot of the way on: thin from shortly before it must be until
    /// the next vias. Two thin tracks run too close together to get wide between those.
    fn widths(&self, way: &[Spot]) -> Vec<Option<Coord>> {
        let mut out = vec![];
        for run in way.chunk_by(|a, b| a.layer == b.layer) {
            let layer = run[0].layer;
            let wide = |s: &Spot| self.map.both[layer].as_ref().is_some_and(|b| b[s.cell] != FULL);
            let at = |s: &Spot| self.map.at(s.cell);
            let thin = self.map.thin[layer].as_ref();
            let first = thin.and_then(|t| run.iter().find(|s| !wide(s) && t.1[s.cell] != FULL));
            let from = first.and_then(|f| run.iter().position(|s| at(s).distance(at(f)) < BEFORE)).unwrap_or(run.len());
            out.extend((0..run.len()).map(|k| thin.filter(|_| k >= from).map(|t| t.0)));
        }
        out
    }

    /// The way as the clicks of a person: few corners, each where the pair fits side by side. With
    /// each the number of its spot on the way.
    fn hops(&self, way: &[Spot], layers: &[Layer], last: Point) -> Vec<(Hop, usize)> {
        let mut out = vec![];
        let mut from = 0;
        let widths = self.widths(way);
        let mut width = None;
        while from + 1 < way.len() {
            if widths[from] != width {
                width = widths[from];
                out.push((Hop::Width(width), from));
            }
            let end = (from + 1..way.len()).find(|&k| way[k].layer != way[from].layer).unwrap_or(way.len()) - 1;
            // Another width starts at a corner.
            let end = (from + 1..end).find(|&k| widths[k] != width).unwrap_or(end);
            while from < end {
                let to = (from + 1..=end).rev().find(|&k| k == from + 1 || self.direct(way[from], way[k])).unwrap_or(end);
                from = to;
                let fits = self.map.both[way[to].layer].as_ref().is_some_and(|s| s[way[to].cell] != FULL) || width.is_some() && self.map.thin[way[to].layer].as_ref().is_some_and(|t| t.1[way[to].cell] != FULL);
                let layer_ends = way.get(to + 1).is_none_or(|s| s.layer != way[to].layer);
                if !layer_ends && fits {
                    out.push((Hop::To(self.map.at(way[to].cell)), to));
                }
            }
            if way.get(end + 1).is_some_and(|s| s.layer != way[end].layer) {
                out.push((Hop::Change(self.map.at(way[end].cell), layers[way[end + 1].layer]), end));
                from = end + 1;
            }
        }
        out.push((Hop::To(last), way.len() - 1));
        out
    }
}

/// Where the pair stands between two hops.
type Stand = (State, Vec<State>, Option<Coord>);

/// Where the pair got to on a hop that failed, and what was in the way.
type Stuck = (Point, String);

impl InteractivePair {
    /// Go on to the pads (via, open end) of the pair at `to` without any help, on whatever layers it
    /// takes. The hops are clicks and layer changes that lead there again. When there is no way
    /// nothing changes, and the text says how far it got.
    pub fn find_to(&mut self, to: Point) -> Result<Vec<Hop>, String> {
        // Its own way is planned the same whether the pair is steered straight on or not.
        let by_hand = std::mem::take(&mut self.opts.straight_on);
        let found = self.find_there(to);
        self.opts.straight_on = by_hand;
        found
    }

    fn find_there(&mut self, to: Point) -> Result<Vec<Hop>, String> {
        if self.st.done {
            return Err("the pair is finished: start again to route more".into());
        }
        let stop = self.stop.clone();
        if stopped(stop.as_deref()) {
            return Err("stopped".into());
        }
        let (ends, last) = ends_at(&self.own, to, None, false).map_err(|m| m.say(&self.r.board, &self.r.ix, &self.pair))?;
        let now = self.run_ends(&self.st.run).unwrap_or(self.st.run.ends);
        let from = if self.st.run.centre.is_empty() { mid(now) } else { self.st.end };
        let spread = |e: [Point; 2]| e[0].distance(e[1]) / 2.0 + 200_000.0;
        let map = self.map([from, mid(ends)]);
        let start = (self.st.run.layer, map.cell_of(from));
        let mut s = Search { start, ends: [from, mid(ends)], inside: [spread(now), spread(ends)], last, spacing: self.spacings(), dear: HashMap::new(), dear_vias: HashMap::new(), stuck: HashMap::new(), vias: vec![0; map.cells()], map: &map, stop: stop.as_deref() };
        let first: Stand = self.stand_here();
        // What was done before is not done again when the next plan starts the same.
        let mut done: Vec<(Hop, Vec<Hop>, Stand)> = vec![];
        let (mut nearest, mut why) = (f64::MAX, None);
        let work = self.r.ix.used.get();
        'rounds: for _ in 0..ROUNDS {
            if stopped(stop.as_deref()) {
                why = Some("stopped".into());
                break;
            }
            let way = match s.way() {
                Ok(way) => way,
                Err(Lost::Nowhere(at, l)) => {
                    let on = layer_title(&self.r.board, &self.r.ix, l);
                    why.get_or_insert_with(|| format!("there is no room for it beyond ({:.2}, {:.2}) mm on {on}", at.x as f64 / 1e6, at.y as f64 / 1e6));
                    break;
                }
                Err(Lost::Stopped) => {
                    why = Some("stopped".into());
                    break;
                }
            };
            let hops = s.hops(&way, &self.r.ix.world.layers, to);
            let same = hops.iter().zip(&done).take_while(|((a, _), (b, ..))| a == b).count();
            done.truncate(same);
            self.stand_at(done.last().map_or(&first, |d| &d.2).clone());
            let mut stuck = None;
            for (k, &(hop, spot)) in hops.iter().enumerate().skip(same) {
                if stopped(stop.as_deref()) {
                    why = Some("stopped".into());
                    break 'rounds;
                }
                if self.r.ix.used.get() - work > WORK {
                    break 'rounds;
                }
                let went = match hop {
                    Hop::Change(at, to) => self.change(at, to, s.only_small(way[spot].cell)),
                    _ => self.hop(hop, k + 1 == hops.len()).map(|()| vec![hop]),
                };
                match went {
                    Ok(went) => done.push((hop, went, self.stand_here())),
                    Err(e) => {
                        stuck = Some((k, e));
                        break;
                    }
                }
                if self.st.done {
                    break;
                }
            }
            if stopped(stop.as_deref()) {
                why = Some("stopped".into());
                break;
            }
            let Some((k, (at, e))) = stuck else {
                return Ok(done.into_iter().flat_map(|d| d.1).collect());
            };
            if at.distance(mid(ends)) < nearest {
                (nearest, why) = (at.distance(mid(ends)), Some(format!("it got to {:.1} mm from them on {}: {e}", at.distance(mid(ends)) / 1e6, layer_title(&self.r.board, &self.r.ix, self.st.run.layer))));
            }
            s.learn(&way, k.checked_sub(1).map_or(0, |k| hops[k].1), hops[k], at);
            if self.r.ix.used.get() - work > WORK {
                break;
            }
        }
        self.stand_at(first);
        let mut why = why.unwrap_or_else(|| "the search took too long".into());
        if let Some(t) = self.wide_target().filter(|_| !stopped(stop.as_deref())) {
            why += &format!("; it keeps its width for the {t} ohm impedance target of its rule");
        }
        Err(why)
    }

    fn stand_here(&self) -> Stand {
        (self.st.clone(), self.undo.clone(), self.opts.width)
    }

    fn stand_at(&mut self, (st, undo, width): Stand) {
        self.stand(st);
        (self.undo, self.opts.width) = (undo, width);
        self.settle();
    }

    fn spacings(&mut self) -> [Coord; 2] {
        let usual = self.via_spacing();
        let Some(small) = self.least_via() else { return [usual; 2] };
        self.set_via(Some(small));
        let least = self.via_spacing();
        self.set_via(None);
        [usual, least]
    }

    /// The vias of a layer change: the usual ones, or the smallest the rules allow where those have
    /// no room (`small`: known before) or the pair cannot go on from them. Returns the hops it took.
    fn change(&mut self, at: Point, to: Layer, small: bool) -> Result<Vec<Hop>, Stuck> {
        let (hop, before, least) = (Hop::Change(at, to), self.stand_here(), self.least_via());
        let usual = (!small || least.is_none()).then(|| self.hop(hop, false));
        if least.is_none() || matches!(usual, Some(Ok(()))) && self.leaves() {
            return usual.unwrap_or(Ok(())).map(|()| vec![hop]);
        }
        let dead = self.stand_here();
        self.stand_at(before);
        self.set_via(least);
        let went = self.hop(hop, false);
        self.set_via(None);
        match (usual, went) {
            (Some(Ok(())), went) if went.is_err() || !self.leaves() => {
                self.stand_at(dead);
                Ok(vec![hop])
            }
            (_, Ok(())) => Ok(vec![Hop::Vias(least), hop, Hop::Vias(None)]),
            (Some(Err(e)), _) | (_, Err(e)) => Err(e),
        }
    }

    /// One hop. When it fails: where the pair got to, and what was in the way.
    fn hop(&mut self, hop: Hop, last: bool) -> Result<(), Stuck> {
        let at = match hop {
            Hop::To(at) => at,
            Hop::Change(at, to) => {
                let head = self.aim(at);
                if !head.reached && head.end.distance(at) > NEAR as f64 {
                    return Err((head.end, self.in_the_way(&head)));
                }
                self.switch_to(to).map_err(|e| (at, e))?;
                // Vias somewhere before it are not those of the way.
                return if self.st.end.distance(at) < ASIDE { Ok(()) } else { Err((self.st.end, "the two tracks do not fit there".into())) };
            }
            Hop::Width(w) => return self.set_size(w, self.opts.gap).map_err(|e| (self.st.end, e)),
            Hop::Vias(v) => {
                self.set_via(v);
                return Ok(());
            }
        };
        let head = self.aim(at);
        if last && !head.finished && !self.head.lands || !last && !head.reached && head.end.distance(at) > THERE {
            return Err((head.end, self.in_the_way(&head)));
        }
        self.fix();
        Ok(())
    }

    fn in_the_way(&self, head: &PairProposal) -> String {
        let by: Vec<String> = head.blocked.iter().take(3).map(|k| names::describe(&self.r.board, k)).collect();
        if by.is_empty() { "the two tracks do not fit there".into() } else { format!("blocked by {}", by.join("; ")) }
    }
}

impl Search<'_> {
    /// The pair got only to `at` on hop `to`, which starts at spot `from` of the way.
    fn learn(&mut self, way: &[Spot], from: usize, (hop, to): (Hop, usize), at: Point) {
        // The vias may go to the same place from a little further on: then it is dearer further around.
        let often = self.stuck.entry(at).or_default();
        *often = (*often + 1).min(5);
        let around = VIAS_BESIDE * *often;
        if matches!(hop, Hop::Change(..)) && at.distance(self.map.at(way[to].cell)) < ASIDE {
            for c in self.map.disc(way[to].cell, around) {
                *self.dear_vias.entry(c).or_default() += VIAS;
            }
            return;
        }
        let place = |k: usize| self.map.at(way[k].cell);
        // Vias it could hardly leave are at the wrong place; a new width may come right after them.
        let vias = [Some(from), from.checked_sub(1)].into_iter().flatten().find(|&k| way.get(k + 1).is_some_and(|s| s.layer != way[k].layer));
        if let Some(vias) = vias.filter(|&k| place(k).distance(at) < AHEAD) {
            for c in self.map.disc(way[vias].cell, around) {
                *self.dear_vias.entry(c).or_default() += VIAS / 2;
            }
        }
        let near = (from..=to).min_by(|&a, &b| place(a).distance(at).total_cmp(&place(b).distance(at))).unwrap_or(from);
        let mut cells: Vec<(usize, usize)> = (near..=to).take_while(|&k| place(k).distance(place(near)) < AHEAD).flat_map(|k| self.map.disc(way[k].cell, BESIDE).map(move |c| (way[k].layer, c))).collect();
        cells.sort_unstable();
        cells.dedup();
        cells.into_iter().for_each(|c| *self.dear.entry(c).or_default() += STUCK / 10);
    }
}
