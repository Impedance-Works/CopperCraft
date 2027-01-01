//! Finding the bumps of a tuning pattern: how many, how high, on which side and where along the
//! run, without drawing every number of them there could be.

use super::clear::{Planned, apart, bumps_of, clear_as, clear_bumps};
use super::pattern::SAME;
use super::redraw::Plan;
use super::shape::{Bend, Bumps, Pattern, Place, solve};
use super::{Path, Style};
use std::cell::RefCell;
use std::collections::HashMap;

/// The most rows of bumps to draw for one way of drawing them.
const TRIES: usize = 60;

/// What is asked of the bumps on every piece.
pub(super) struct Ask {
    pub ways: Vec<Bend>,
    /// Bumps to both sides in turn.
    pub both: bool,
    /// They may use the straight track outside the run.
    pub grow: bool,
    /// Bumps of different heights where there is not room for all of them alike.
    pub uneven: bool,
    /// Only bumps that add all that is needed are of use.
    pub all: bool,
}

/// One way to draw the bumps.
#[derive(Clone, Copy)]
struct Way {
    bend: Bend,
    side: f64,
    both: bool,
    /// Not only where the pattern runs now.
    grow: bool,
}

/// Bumps that keep clear of everything.
pub(super) struct Drawn {
    pub k: usize,
    pub h: f64,
    pub gain: f64,
    /// As much as the way it is drawn can add, or as much as is needed.
    pub full: bool,
    pub outer: (f64, f64),
    /// For each lane, along its whole straight track.
    pub paths: Vec<Path>,
}

/// A bump that something is in the way of.
struct Block {
    /// Where its first leg is, and its side.
    x: f64,
    side: f64,
    /// As high as it could be there.
    cap: f64,
}

/// Rows of one bump, two, and so on, all drawn one way.
struct Row<'a> {
    plan: &'a Plan<'a>,
    p: Pattern,
    way: Way,
    need: f64,
    zone: (f64, f64),
    /// In the middle of the zone, not from its start.
    middle: bool,
    /// As many as fit with the smallest corners.
    fit: usize,
    /// The fewest that add what is needed, or all that fit.
    start: usize,
    reaches: bool,
    heights: RefCell<HashMap<usize, f64>>,
    /// For the first leg and side of a bump, a height that is clear and one that is not.
    seen: RefCell<HashMap<(i64, bool), (f64, f64)>>,
}

impl<'a> Row<'a> {
    fn new(plan: &'a Plan<'a>, way: Way, need: f64, zone: (f64, f64), middle: bool) -> Row<'a> {
        let p = Pattern { both: way.both, ..plan.pattern };
        let fit = p.fit(zone.1 - zone.0 - 2.0 * p.inset(way.bend, 0.0) + 1.0);
        let mut row = Row { plan, p, way, need, zone, middle, fit, start: fit, reaches: false, heights: RefCell::default(), seen: RefCell::default() };
        let (mut lo, mut hi) = (1, fit + 1);
        while lo < hi {
            let k = (lo + hi) / 2;
            if p.gain(row.even(k, p.amp)) >= need { hi = k } else { lo = k + 1 }
        }
        if lo <= fit {
            row.reaches = true;
            row.start = if lo == 1 && fit > 1 && p.pairs_up(row.bumps(2)) { 2 } else { lo };
        }
        row
    }

    fn even(&self, k: usize, h: f64) -> Bumps<'static> {
        Bumps::even(self.way.bend, k, h, self.p.run(k, self.zone.1 - self.zone.0 - 2.0 * self.p.inset(self.way.bend, self.p.amp)))
    }

    /// `k` bumps as high as adds what is needed.
    fn bumps(&self, k: usize) -> Bumps<'static> {
        let h = *self.heights.borrow_mut().entry(k).or_insert_with(|| solve(self.need, self.p.amp, |h| self.p.gain(self.even(k, h))));
        self.even(k, h)
    }

    /// Where the first leg of a row `run` long goes.
    fn from(&self, inset: f64, run: f64) -> f64 {
        let (zone, own) = (self.zone, self.plan.run.0);
        if self.middle {
            (zone.0 + zone.1 - run) / 2.0
        } else if self.way.grow {
            (own + inset).min(zone.1 - inset - run).max(zone.0 + inset)
        } else {
            zone.0 + inset
        }
    }

    /// Bump `j` of a row from `x0`: its first leg and its side.
    fn slot(&self, x0: f64, j: usize) -> (f64, f64) {
        let side = if self.way.both && j % 2 == 1 { -self.way.side } else { self.way.side };
        (x0 + j as f64 * self.p.step(), side)
    }

    /// Whether `k` bumps of the full height have one where `b` is.
    fn has(&self, k: usize, b: &Block) -> bool {
        let x0 = self.from(self.p.inset(self.way.bend, self.p.amp), self.even(k, self.p.amp).run);
        let step = self.p.step();
        let j = ((b.x - x0) / step).round();
        j >= 0.0 && j < k as f64 && { let (x, side) = self.slot(x0, j as usize); (x - b.x).abs() < 1_000.0 && side == b.side }
    }

    /// Whether a bump `h` high is clear at `x`; one that is lower than a clear one is too.
    fn clear(&self, h: f64, x: f64, side: f64) -> bool {
        let at = (x.round() as i64, side > 0.0);
        let (low, high) = self.seen.borrow().get(&at).copied().unwrap_or((0.0, f64::MAX));
        if h <= low || h >= high {
            return h <= low;
        }
        let ok = self.plan.one(&self.p, self.way.bend, h, x, side);
        self.seen.borrow_mut().insert(at, if ok { (h, high) } else { (low, h) });
        ok
    }

    /// The most a bump at `x` that is not clear at height `h` can stand out; 0 when it cannot.
    fn cap(&self, h: f64, x: f64, side: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, h);
        for _ in 0..6 {
            let m = (lo + hi) / 2.0;
            if self.clear(m, x, side) { lo = m } else { hi = m }
        }
        lo
    }

    /// A bump of a row of `k` from `x0` that is not clear. Where other rows had one is looked at
    /// first, as most rows meet the same copper.
    fn blocked(&self, k: usize, h: f64, x0: f64) -> Option<(f64, f64)> {
        let step = self.p.step();
        let near = |&(x, side): &(f64, f64)| {
            let j = ((x - x0) / step).round();
            [j, j - 1.0, j + 1.0].into_iter().filter(|j| *j >= 0.0 && *j < k as f64).map(|j| self.slot(x0, j as usize)).find(|s| s.1 == side && !self.clear(h, s.0, s.1))
        };
        let known = self.plan.trouble.borrow().iter().rev().find_map(near);
        known.or_else(|| {
            let new = (0..k).map(|j| self.slot(x0, j)).find(|(x, side)| !self.clear(h, *x, *side))?;
            self.plan.trouble.borrow_mut().push(new);
            Some(new)
        })
    }

    /// `k` bumps when all are clear; else the first that is not, if it is one bump's fault.
    fn draw(&self, k: usize) -> Result<Drawn, Option<Block>> {
        let b = self.bumps(k);
        let (inset, gain) = (self.p.inset(self.way.bend, b.h), self.p.gain(b));
        if b.run + 2.0 * inset > self.zone.1 - self.zone.0 + 1.0 || gain < 1.0 {
            return Err(None);
        }
        let x0 = self.from(inset, b.run);
        if self.p.style != Style::Trombone && let Some((x, side)) = self.blocked(k, b.h, x0) {
            return Err(Some(Block { x, side, cap: self.cap(b.h, x, side) }));
        }
        let paths = self.plan.paths(&self.p, b, x0, self.way.side).ok_or(None)?;
        // Whole nanometres of height bring many bumps a few nanometres short.
        let full = if self.need == f64::MAX { k == self.start } else { self.reaches && k >= self.start };
        let outer = if self.way.grow { (x0 - inset, x0 + b.run + inset) } else { self.plan.run };
        Ok(Drawn { k, h: b.h, gain, full, outer, paths })
    }

    /// The first row that is clear: more bumps, lower, still reach the length, fewer do not.
    /// Rows with a bump where one was not clear are passed over, and so are those that add no more
    /// than `floor`.
    fn search(&self, all: bool, floor: f64) -> Option<Drawn> {
        let mut blocks: Vec<Block> = vec![];
        let mut tries = 0;
        let mut k = self.start;
        while self.reaches && k <= self.fit && tries < TRIES {
            tries += 1;
            match self.draw(k) {
                Ok(d) => return Some(d),
                Err(b) => blocks.extend(b),
            }
            k += 1;
            // They get lower with their number, so low enough for a block is so from some number on.
            for b in &blocks {
                if k <= self.fit && self.has(k, b) && self.bumps(k).h > b.cap {
                    let (mut lo, mut hi) = (k + 1, self.fit + 1);
                    while lo < hi {
                        let m = (lo + hi) / 2;
                        if self.bumps(m).h <= b.cap { hi = m } else { lo = m + 1 }
                    }
                    k = (k + 1..lo).find(|k| !self.has(*k, b)).unwrap_or(lo);
                }
            }
        }
        if all {
            return None;
        }
        let from = if self.reaches { self.start - 1 } else { self.start };
        let mut tries = 0;
        for k in (1..=from).rev() {
            if tries == TRIES {
                break;
            }
            if blocks.iter().any(|b| b.cap < self.bumps(k).h && self.has(k, b)) {
                continue;
            }
            if self.p.gain(self.bumps(k)) <= floor {
                break;
            }
            tries += 1;
            match self.draw(k) {
                Ok(d) => return Some(d),
                Err(b) => blocks.extend(b),
            }
        }
        None
    }
}

impl Plan<'_> {
    /// Bumps drawn one way: from where the run starts, in the middle of it, or from the first
    /// place that has room for a bump when something is close to its ends. Only what adds more
    /// than `floor` is of use.
    fn draw(&self, way: Way, need: f64, all: bool, floor: f64) -> Option<Drawn> {
        let zone = if way.grow { self.free } else { self.run };
        let row = Row::new(self, way, need, zone, false);
        if row.fit == 0 || all && !row.reaches {
            return None;
        }
        let better = |a: Option<Drawn>, b: Option<Drawn>| match (a, b) {
            (Some(a), Some(b)) => Some(if b.gain > a.gain + 1.0 { b } else { a }),
            (a, b) => a.or(b),
        };
        let over = |best: &Option<Drawn>| best.as_ref().map_or(floor, |d| floor.max(d.gain + 1.0));
        let mut best = row.search(all, floor);
        if (way.grow && row.p.style != Style::Trombone) || best.as_ref().is_some_and(|d| d.full) {
            return best;
        }
        // A trombone fills the span, so centring it alone leaves both legs at the
        // joints. Leave straight leads when a pad or the next bend blocks a leg.
        if row.p.style == Style::Trombone {
            let room = (zone.1 - zone.0 - row.p.u) / 2.0 - row.p.inset(way.bend, row.p.amp);
            for lead in [row.p.u, 2.0 * row.p.u, room] {
                if lead <= 0.0 || lead > room {
                    continue;
                }
                let inner = (zone.0 + lead, zone.1 - lead);
                let got = Row::new(self, way, need, inner, true).search(all, over(&best));
                best = better(best, got);
                if best.as_ref().is_some_and(|d| d.full) {
                    break;
                }
            }
            return best;
        }
        let floor = over(&best);
        best = better(best, Row::new(self, way, need, zone, true).search(all, floor));
        if best.as_ref().is_some_and(|d| d.full) {
            return best;
        }
        let inset = row.p.inset(way.bend, row.p.amp);
        let step = self.pattern.w / 2.0;
        let steps = ((zone.1 - zone.0 - 2.0 * inset - row.p.run(1, 0.0)) / step).max(0.0) as usize;
        let inward = (0..=steps.min(TRIES)).map(|i| i as f64 * step).find(|x| self.one(&row.p, way.bend, row.p.amp, zone.0 + inset + x, way.side));
        match inward {
            Some(x) if x > 0.0 => {
                let floor = over(&best);
                better(best, Row::new(self, way, need, (zone.0 + x, zone.1), false).search(all, floor))
            }
            _ => best,
        }
    }

    /// More than bumps of the full height next to each other could add.
    pub(super) fn bound(&self, ask: &Ask) -> f64 {
        let zone = if ask.grow && self.grows { self.free } else { self.run };
        let most = |both: bool, bend: Bend| {
            let p = Pattern { both, ..self.pattern };
            match p.fit(zone.1 - zone.0 - 2.0 * p.inset(bend, 0.0) + 1.0) {
                0 => 0.0,
                k => p.gain(Bumps::even(bend, k, p.amp, p.run(k, zone.1 - zone.0))),
            }
        };
        [ask.both, false].iter().flat_map(|b| ask.ways.iter().map(|w| most(*b, *w))).fold(0.0, f64::max)
    }

    /// Whether one bump `h` high, with its first leg at `x`, is clear on every lane.
    fn one(&self, p: &Pattern, bend: Bend, h: f64, x: f64, side: f64) -> bool {
        let b = Bumps::even(bend, 1, h, p.run(1, 0.0));
        self.tracks.iter().all(|t| {
            let ends = [x - p.u, x + b.run + p.u].map(|x| t.frame.world((x, self.middle + t.off)));
            p.path(b, &Place { frame: &t.frame, x0: x, side, middle: self.middle, off: t.off, ends: (ends[0], ends[1]) }).is_some_and(|path| {
                clear_bumps(self.flat, self.ix, (&t.s, t.net, t.partner), &path, &t.was) && (self.planned.is_empty() || apart(self.flat, self.ix, &t.s, t.net, &path, &self.planned))
            })
        })
    }

    /// The path of each lane when all of them are clear.
    fn paths(&self, p: &Pattern, b: Bumps, x0: f64, side: f64) -> Option<Vec<Path>> {
        self.tracks.iter().map(|t| {
            let path = p.path(b, &Place { frame: &t.frame, x0, side, middle: self.middle, off: t.off, ends: (t.s.a, t.s.b) })?;
            (clear_as(self.flat, self.ix, (&t.s, t.net, t.partner), &path, &t.was) && (self.planned.is_empty() || apart(self.flat, self.ix, &t.s, t.net, &path, &self.planned))).then_some(path)
        }).collect()
    }

    /// Bumps each as high as there is room for, from the ones `at` starts with, and none where
    /// there is too little.
    fn uneven(&self, way: Way, need: f64, x0: f64) -> Option<Drawn> {
        let p = Pattern { both: way.both, ..self.pattern };
        let zone = if way.grow { self.free } else { self.run };
        let inset = p.inset(way.bend, p.amp);
        let span = zone.1 - inset - x0 + 1.0;
        if x0 < zone.0 + inset - 1.0 || span < p.u {
            return None;
        }
        let k = p.fit(span);
        let step = p.step();
        let low = self.low.min(p.amp / 2.0);
        let caps: Vec<f64> = (0..k).map(|i| {
            let side = if way.both && i % 2 == 1 { -way.side } else { way.side };
            let fits = |h: f64| if p.style == Style::Trombone { self.paths(&p, Bumps::even(way.bend, 1, h, p.run(1, span)), x0, side).is_some() } else { self.one(&p, way.bend, h, x0 + i as f64 * step, side) };
            if fits(p.amp) {
                return p.amp;
            }
            if !fits(low) {
                return 0.0;
            }
            let (mut lo, mut hi) = (low, p.amp);
            for _ in 0..6 {
                let h = (lo + hi) / 2.0;
                if fits(h) { lo = h } else { hi = h }
            }
            lo.floor()
        }).collect();
        let run = p.run(k, span);
        let at = |h: f64| Bumps { bend: way.bend, k, h, run, caps: &caps };
        let b = at(solve(need, p.amp, |h| p.gain(at(h))));
        let gain = p.gain(b);
        if k == 0 || gain < 1.0 {
            return None;
        }
        let paths = self.paths(&p, b, x0, way.side)?;
        let outer = if way.grow { (self.run.0.min(x0 - inset), self.run.1.max(x0 + run + inset)) } else { zone };
        Some(Drawn { k: caps.iter().filter(|c| **c > 0.0).count(), h: b.h, gain, full: gain >= need - 1.0, outer, paths })
    }

    /// The first way that adds `need`, or the one that adds most: with the corners asked for, on
    /// the side the bumps are, where they are, before anything else.
    pub(super) fn choose(&self, ask: &Ask, need: f64) -> Option<Drawn> {
        let own = ask.ways.first()?.corners;
        let mut best: Option<Drawn> = None;
        for other in [false, true] {
            if other && best.is_some() && need == f64::MAX {
                break;
            }
            for &side in &self.sides {
                for grow in [false, true].into_iter().take(1 + usize::from(ask.grow && self.grows)) {
                    for both in [true, false].into_iter().skip(usize::from(!ask.both)).take(if self.alternates { 1 } else { 2 }) {
                        for bend in ask.ways.iter().copied().filter(|b| (b.corners != own) == other) {
                            // Other corners only come in when these can do it all, or nothing did.
                            let floor = match &best {
                                Some(_) if other => need - 1.0,
                                Some(b) if need < f64::MAX => b.gain + 1.0,
                                _ => 0.0,
                            };
                            let Some(d) = self.draw(Way { bend, side, both, grow }, need, ask.all, floor) else { continue };
                            if d.full {
                                return Some(d);
                            }
                            if best.as_ref().is_none_or(|b| !other && d.gain > b.gain + 1.0) {
                                best = Some(d);
                            }
                        }
                    }
                }
            }
        }
        if ask.uneven && !ask.all { self.squeeze(ask, need, best) } else { best }
    }

    /// `best`, or bumps of different heights when they add more.
    fn squeeze(&self, ask: &Ask, need: f64, mut best: Option<Drawn>) -> Option<Drawn> {
        let own = ask.ways.first()?.corners;
        for grow in [false, true].into_iter().take(1 + usize::from(ask.grow && self.grows)) {
            for both in [true, false].into_iter().skip(usize::from(!ask.both)).take(if self.alternates { 1 } else { 2 }) {
                // The corners asked for, and the smallest of their kind.
                let mut bends: Vec<Bend> = ask.ways.iter().copied().filter(|b| b.corners == own).collect();
                bends.drain(1..bends.len().max(2) - 1);
                for bend in bends {
                    let zone = if grow { self.free } else { self.run };
                    let p = Pattern { both, ..self.pattern };
                    let inset = p.inset(bend, p.amp);
                    let start = zone.0 + inset;
                    if zone.1 - inset - start + 1.0 < p.u {
                        continue;
                    }
                    let mut from = vec![start];
                    if let Some((a, b)) = self.old {
                        let span = (b - a - 2.0 * inset + 1.0).max(p.u);
                        from.extend([a + inset, (a + b - p.run(p.fit(span).max(1), span)) / 2.0]);
                    }
                    from.push(zone.1 - inset - p.run(p.fit(zone.1 - start - inset + 1.0).max(1), zone.1 - start - inset));
                    from.dedup_by(|a, b| (*a - *b).abs() < SAME);
                    for (&side, x0) in self.sides.iter().flat_map(|s| from.iter().map(move |x| (s, *x))) {
                        let Some(d) = self.uneven(Way { bend, side, both, grow }, need, x0) else { continue };
                        if d.full {
                            return Some(d);
                        }
                        if best.as_ref().is_none_or(|b| d.gain > b.gain + 1.0) {
                            best = Some(d);
                        }
                    }
                }
            }
        }
        best
    }

    /// Keep the bumps of the `others` in mind.
    pub(super) fn mind(&mut self, others: Vec<Planned>) {
        self.planned = others;
    }

    pub(super) fn bumps(&self, d: &Drawn) -> Vec<Planned> {
        self.tracks.iter().zip(&d.paths).flat_map(|(t, p)| bumps_of(&t.s, p).collect::<Vec<_>>()).collect()
    }
}
