//! Drawing a tuning pattern again: the bumps on each straight piece of its run, in the room its
//! old copper had and what is free beside it.

use super::clear::{Planned, Was, apart, bumps_of, clear_as};
use super::fit::{gap, sizes};
use super::old::{beside, near_enough, old_copper, radius, stay};
use super::pattern::{NEAR, SAME, Straightened, cut, lane_length, no_pattern, straighten};
use super::shape::{Bend, Bumps, Frame, Pattern, Place};
use super::{Corners, Path, Piece, Seg, TuneOptions, segs, stretch};
use crate::index::Index;
use crate::pair::least_gap;
use coppercraft_drc::net_length;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, NetId};
use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use coppercraft_model::{Id, Origin};
use std::collections::HashSet;

/// How to draw a pattern again.
pub struct Redraw {
    pub settings: TuningSettings,
    /// Where it runs now, two points along its track; when none, where it is, or further along
    /// its track if it needs more room.
    pub run: Option<(Point, Point)>,
    /// +1 for bumps to the left of the run, -1 to the right; none keeps the side it is on.
    pub side: Option<i8>,
    /// Refuse what does not reach the target, even when it is no worse than what is there.
    pub reach: bool,
}

/// A pattern drawn again.
#[derive(Debug, Clone, PartialEq)]
pub struct Redrawn {
    /// Each net with its length before and after.
    pub nets: Vec<(NetId, Coord, Coord)>,
    /// How many were drawn; 0 when the copper it had is left as it is.
    pub bumps: usize,
    /// How far the longer net is from the target.
    pub short: Coord,
}

/// The ways to draw a pattern's corners, best first, as [`Corners::ways`] has them: those asked
/// for, then smaller ones.
fn ways(s: &TuningSettings) -> Vec<Bend> {
    let (corners, fit) = match s.corners {
        TuningCorners::Square => (Corners::Square, 0.0),
        TuningCorners::Rounded => (Corners::Rounded, 1.0),
        _ if s.miter <= 0.0 => (Corners::Square, 0.0),
        TuningCorners::MiteredArcs => (Corners::Rounded, s.miter / TuningCorners::MOST),
        // At most half of a regular octagon, which is as much as the bumps are ever cut.
        TuningCorners::MiteredLines => (Corners::Lines, (s.miter / 29.3).min(1.0)),
    };
    let smaller = corners.ways().into_iter().filter(|b| b.corners != corners || b.fit < fit);
    std::iter::once(Bend { corners, fit }).chain(smaller).collect()
}

/// One track of the pattern on a straight piece of its run.
struct Track {
    s: Seg,
    net: NetId,
    /// Distance left of the middle of a pair.
    off: f64,
    /// The other track of the pair, by its index on the board.
    partner: Option<usize>,
    /// The copper the pattern has here now.
    was: Was,
    /// Which piece of its lane's base this is.
    piece: usize,
}

/// A straight piece of the run and the measures the bumps are drawn with.
struct Plan<'a> {
    flat: &'a Board,
    ix: &'a Index,
    /// Along the first net's straight track.
    frame: Frame,
    pattern: Pattern,
    tracks: Vec<Track>,
    /// How far left of the first track the middle of a pair is.
    middle: f64,
    /// Where the pattern runs, and how far its straight track goes free of joints.
    run: (f64, f64),
    free: (f64, f64),
    /// Where the old bumps start and end.
    old: Option<(f64, f64)>,
    /// How high the lowest bump may be, if as much as that is asked for.
    low: f64,
    /// The sides to try, the one the bumps are on first.
    sides: Vec<f64>,
    /// Bumps on the other pieces of the run.
    planned: Vec<Planned>,
}

/// What is asked of the bumps on every piece.
struct Ask {
    ways: Vec<Bend>,
    /// Bumps to both sides in turn.
    both: bool,
    /// They may use the straight track outside the run.
    grow: bool,
    /// Bumps of different heights where there is not room for all of them alike.
    uneven: bool,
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
struct Drawn {
    k: usize,
    h: f64,
    gain: f64,
    /// As much as the way it is drawn can add, or as much as is needed.
    full: bool,
    outer: (f64, f64),
    /// For each lane, along its whole straight track.
    paths: Vec<Path>,
}

impl Plan<'_> {
    fn draw(&self, way: Way, need: f64) -> Option<Drawn> {
        let p = Pattern { both: way.both, ..self.pattern };
        let zone = if way.grow { self.free } else { self.run };
        let span = zone.1 - zone.0;
        let inset = |h: f64| p.inset(way.bend, h);
        // As many as fit with the smallest corners; what does not fit is dropped below.
        let fit = p.fit(span - 2.0 * inset(0.0) + 1.0);
        let at = |k: usize, h: f64| Bumps::even(way.bend, k, h, p.run(k, span - 2.0 * inset(p.amp)));
        let bumps = |k: usize| at(k, super::solve(need, p.amp, |h| p.gain(at(k, h))));
        let first = (1..=fit).find(|&k| p.gain(at(k, p.amp)) >= need);
        let start = match first {
            Some(1) if fit > 1 && p.pairs_up(bumps(2)) => 2,
            Some(k) => k,
            None => fit,
        };
        // More of them, lower, still reach the length; fewer do not.
        let more = first.map_or(0..0, |_| start..fit + 1);
        more.chain((1..=start).rev()).find_map(|k| {
            let b = bumps(k);
            let (inset, gain) = (inset(b.h), p.gain(b));
            if b.run + 2.0 * inset > span + 1.0 || gain < 1.0 {
                return None;
            }
            // From where the run starts, or in the middle of it when something is close to its ends.
            let from = if way.grow { (self.run.0 + inset).min(zone.1 - inset - b.run).max(zone.0 + inset) } else { zone.0 + inset };
            let middle = (!way.grow).then_some((zone.0 + zone.1 - b.run) / 2.0).filter(|x| x - from > SAME);
            let (x0, paths) = std::iter::once(from).chain(middle).find_map(|x| Some((x, self.paths(&p, b, x, way.side)?)))?;
            let full = gain >= need - 1.0 || need == f64::MAX && k == start;
            Some(Drawn { k, h: b.h, gain, full, outer: if way.grow { (x0 - inset, x0 + b.run + inset) } else { zone }, paths })
        })
    }

    /// More than bumps of the full height next to each other could add.
    fn bound(&self) -> f64 {
        ((self.free.1 - self.free.0) / self.pattern.u + 1.0) * 2.0 * self.pattern.amp
    }

    /// The path of each lane when all of them are clear.
    fn paths(&self, p: &Pattern, b: Bumps, x0: f64, side: f64) -> Option<Vec<Path>> {
        self.tracks.iter().map(|t| {
            let path = p.path(b, &Place { frame: &self.frame, x0, side, middle: self.middle, off: t.off, ends: (t.s.a, t.s.b) })?;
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
        let step = if way.both { p.u } else { 2.0 * p.u };
        let low = self.low.min(p.amp / 2.0);
        let caps: Vec<f64> = (0..k).map(|i| {
            let side = if way.both && i % 2 == 1 { -way.side } else { way.side };
            let fits = |h: f64| self.paths(&p, Bumps::even(way.bend, 1, h, p.run(1, span)), x0 + i as f64 * step, side).is_some();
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
        let b = at(super::solve(need, p.amp, |h| p.gain(at(h))));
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
    fn choose(&self, ask: &Ask, need: f64) -> Option<Drawn> {
        let own = ask.ways.first()?.corners;
        let mut best: Option<Drawn> = None;
        for other in [false, true] {
            if other && best.is_some() && need == f64::MAX {
                break;
            }
            for &side in &self.sides {
                for grow in [false, true].into_iter().take(1 + usize::from(ask.grow)) {
                    for both in [true, false].into_iter().skip(usize::from(!ask.both)) {
                        for bend in ask.ways.iter().copied().filter(|b| (b.corners != own) == other) {
                            let Some(d) = self.draw(Way { bend, side, both, grow }, need) else { continue };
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
        if ask.uneven { self.squeeze(ask, need, best) } else { best }
    }

    /// `best`, or bumps of different heights when they add more.
    fn squeeze(&self, ask: &Ask, need: f64, mut best: Option<Drawn>) -> Option<Drawn> {
        let own = ask.ways.first()?.corners;
        for grow in [false, true].into_iter().take(1 + usize::from(ask.grow)) {
            for both in [true, false].into_iter().skip(usize::from(!ask.both)) {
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
    fn mind(&mut self, others: Vec<Planned>) {
        self.planned = others;
    }

    fn bumps(&self, d: &Drawn) -> Vec<Planned> {
        self.tracks.iter().zip(&d.paths).flat_map(|(t, p)| bumps_of(&t.s, p).collect::<Vec<_>>()).collect()
    }
}

/// Bumps on every piece of the run that together add `need`, each piece as much as it has room
/// for in proportion; none when no piece has room for one.
fn spread(plans: &mut [Plan], ask: &Ask, need: f64) -> Option<Vec<Option<Drawn>>> {
    if let [one] = plans {
        return Some(vec![Some(one.choose(ask, need)?)]);
    }
    let room: Vec<f64> = plans.iter().map(|p| p.choose(ask, f64::MAX).map_or(0.0, |d| d.gain)).collect();
    let mut out: Vec<Option<Drawn>> = plans.iter().map(|_| None).collect();
    let gain = |out: &[Option<Drawn>]| out.iter().flatten().map(|d| d.gain).sum::<f64>();
    // Twice, as a piece can have less room once the one before it has its bumps.
    for again in [false, true] {
        for i in (0..plans.len()).filter(|&i| room[i] > 0.0) {
            let left = need - gain(&out);
            let ask_for = if again {
                left + out[i].as_ref().map_or(0.0, |d| d.gain)
            } else {
                left * (room[i] / room[i..].iter().sum::<f64>()).min(1.0)
            };
            if left < 1.0 {
                break;
            }
            let others = plans.iter().zip(&out).enumerate().filter(|(j, _)| *j != i).filter_map(|(_, (p, d))| Some(p.bumps(d.as_ref()?))).flatten().collect();
            plans[i].mind(others);
            if let Some(d) = plans[i].choose(ask, ask_for).filter(|d| out[i].as_ref().is_none_or(|o| d.gain > o.gain)) {
                out[i] = Some(d);
            }
        }
    }
    out.iter().any(Option::is_some).then_some(out)
}

/// The sizes to try for a pattern: its own, or for Auto those that may bring it to its target.
fn sizes_of(set: &TuningSettings, width: Coord, gap: Coord) -> Vec<(Coord, Coord)> {
    if set.size == TuningSize::Auto && set.clip && set.target.is_some() { sizes(set.style.into(), width, gap) } else { vec![(set.amplitude, set.space)] }
}

fn mm(v: f64) -> String {
    format!("{:.3}mm", v / 1e6)
}

/// The straight pieces of the run of pattern `t`, taken off the board `flat`.
fn plans<'a>(board: &Board, (flat, ix): (&'a Board, &'a Index), t: &Tuning, hosts: &[Straightened], (want, meets): (&Redraw, bool)) -> Result<Vec<Plan<'a>>, String> {
    let id = t.id.0;
    if t.lanes.iter().any(|l| l.base.len() > 1) && want.run.is_some() {
        return Err(format!("tuning pattern {id} goes round a bend, and its run cannot be moved: delete it (pcb.tuning.delete) and tune the straight track where the bumps are to go"));
    }
    let mut was: Vec<_> = t.lanes.iter().map(|l| old_copper(board, l)).collect();
    let mut out = vec![];
    for at in beside(t) {
        let mut tracks = vec![];
        for (k, (h, was)) in hosts.iter().zip(&mut was).enumerate() {
            let piece = at[k];
            let track = *h.pieces.get(piece).ok_or_else(|| no_pattern(board, t.id))?;
            let net = flat.items.iter().find(|i| i.id == track).and_then(|i| i.net).ok_or_else(|| format!("tuning pattern {id} is not on a net"))?;
            let s = segs(flat, ix, net).into_iter().find(|s| s.id == track).ok_or_else(|| format!("tuning pattern {id} is not on a copper layer"))?;
            let mate = least_gap(&ix.world, flat, net, s.layer);
            tracks.push(Track { s, net, off: 0.0, partner: None, was: Was { lines: std::mem::take(&mut was[piece]), mate, meets }, piece });
        }
        let frame = Frame::new(tracks[0].s.a, tracks[0].s.b);
        if let [a, b] = &mut tracks[..] {
            let e = frame.local(b.s.a).1;
            (a.off, b.off) = (-e / 2.0, e / 2.0);
            (a.partner, b.partner) = (Some(b.s.at), Some(a.s.at));
        }
        let along = |a: Point, b: Point| {
            let (a, b) = (frame.local(a).0, frame.local(b).0);
            (a.min(b), a.max(b))
        };
        // Where every track of the pattern has straight copper to work with, and where it runs.
        let base = t.lanes.iter().zip(&at).map(|(l, i)| along(l.base[*i].a, l.base[*i].b));
        let own = base.reduce(|x, y| (x.0.min(y.0), x.1.max(y.1))).unwrap_or_default();
        let whole = tracks.iter().map(|t| along(t.s.a, t.s.b)).reduce(|x, y| (x.0.max(y.0), x.1.min(y.1))).unwrap_or_default();
        let partner = tracks.get(1).map(|t| (&t.s, t.net));
        let (free, _) = stretch(flat, ix, &tracks[0].s, tracks[0].net, partner, whole, (own.0 + own.1) / 2.0);
        let run = want.run.map_or(own, |(a, b)| along(a, b));
        let run = (run.0.clamp(free.0, free.1), run.1.clamp(free.0, free.1));
        // The old bumps: which side they start on, and from where to where.
        let bumps: Vec<(f64, f64)> = tracks[0].was.lines.iter().flat_map(|l| [l.0, l.1]).map(|p| frame.local(p)).filter(|p| p.1.abs() > SAME).collect();
        let now = bumps.first().map_or(1.0, |p| p.1.signum());
        let old = bumps.iter().map(|p| (p.0, p.0)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let sides = want.side.map_or(vec![now, -now], |s| vec![f64::from(s)]);
        let pattern = Pattern::new(&TuneOptions::default(), tracks[0].s.width as f64, 2.0 * tracks[0].off.abs());
        // Lower than half as high as asked is not worth a bump, but in an imported pattern: those
        // have low ones where there is little room.
        let low = if t.origin.is_some() { pattern.least } else { f64::MAX };
        out.push(Plan { flat, ix, frame, pattern, middle: -tracks[0].off, tracks, run, free, old, low, sides, planned: vec![] });
    }
    if out.is_empty() {
        return Err(format!("the two tracks of tuning pattern {id} do not run side by side, so it cannot be drawn again: turn it into tracks (pcb.tuning.convert), or delete it (pcb.tuning.delete) and tune the pair"));
    }
    Ok(out)
}

/// Draw pattern `id` again. Its copper keeps its ids as far as they go; on an error the board is
/// as it was. Where new bumps have no room but the old ones do what is asked for, those stay.
pub fn redraw(board: &mut Board, id: Id, want: &Redraw, fresh: &mut dyn FnMut() -> Id) -> Result<Redrawn, String> {
    let t = board.tuning(id).ok_or_else(|| no_pattern(board, id))?.clone();
    draw_again(board, &t, (want, false), fresh).or_else(|e| meeting(board, &t, want, fresh).ok_or(e)).or_else(|e| stay(board, &t, want).ok_or(e))
}

/// Draw imported pattern `t` with bumps that may touch what its net has beside it, as those of
/// other tools do near a bend or a pad, if none of that is a short cut.
fn meeting(board: &mut Board, t: &Tuning, want: &Redraw, fresh: &mut dyn FnMut() -> Id) -> Option<Redrawn> {
    t.origin.as_ref()?;
    let gain = |b: &Board, t: &Tuning| t.lanes.iter().map(|l| lane_length(b, l) - l.base.iter().map(|s| s.a.distance(s.b)).sum::<f64>()).collect::<Vec<_>>();
    let mut new = board.clone();
    let r = draw_again(&mut new, t, (want, true), fresh).ok()?;
    let gains = gain(board, t).into_iter().zip(gain(&new, new.tuning(t.id)?));
    r.nets.iter().zip(gains).all(|(n, (old, now))| ((n.2 - n.1) as f64 - (now - old)).abs() <= NEAR as f64).then(|| {
        *board = new;
        r
    })
}

/// Take the bumps of pattern `t` off and draw new ones.
fn draw_again(board: &mut Board, t: &Tuning, (want, meets): (&Redraw, bool), fresh: &mut dyn FnMut() -> Id) -> Result<Redrawn, String> {
    let (id, set) = (t.id, &want.settings);
    if set.size == TuningSize::Manual && (set.amplitude <= 0 || set.space <= 0) || !(0.0..=TuningCorners::MOST).contains(&set.miter) {
        return Err("a tuning pattern needs an amplitude and a space above 0, and a miter from 0 to 50 percent".into());
    }
    // The board as it would be without the pattern.
    let mut flat = board.clone();
    let hosts = straighten(&mut flat, id)?;
    let ix = Index::new(&flat);
    let mut plans = plans(board, (&flat, &ix), t, &hosts, (want, meets))?;
    let first = &plans[0].tracks[0].s;
    let sizes = sizes_of(set, first.width, gap(&flat, &ix, plans[0].tracks[0].net, first.layer));
    let auto = sizes.len() > 1;
    let nets: Vec<NetId> = plans[0].tracks.iter().map(|t| t.net).collect();
    let before: Vec<Coord> = nets.iter().map(|n| net_length(board, *n)).collect();
    let longest = nets.iter().map(|n| net_length(&flat, *n)).max().unwrap_or(0);
    let most = before.iter().copied().max().unwrap_or(0);
    let near = near_enough(t, set);
    let target = set.target.filter(|_| set.clip);
    // An imported pattern that is not on its target stays as long as it is until its target or
    // size is changed, and one that was short of it before may be so after.
    let came = t.origin.is_some() && set.clip == t.settings.clip && set.target == t.settings.target && !want.reach;
    let same_size = (set.size, set.amplitude, set.space) == (t.settings.size, t.settings.amplitude, t.settings.space);
    let was_short = came && target.is_some_and(|x| x > most + near);
    let aim = match target {
        // One that fills its run is as long as that made it; only a new size or run fills it again.
        None if came && same_size && !set.clip && want.run.is_none() && most > longest => Some(most),
        _ => target.map(|x| if came && (same_size || x <= longest) { most } else { x }),
    };
    let need = match aim {
        Some(aim) if aim <= longest => return Err(format!("without this pattern the net is already {}, as long as the {} target: delete the pattern (pcb.tuning.delete) or give a longer target", mm(longest as f64), mm(aim as f64))),
        Some(aim) => (aim - longest) as f64,
        None => f64::MAX,
    };
    // An imported pattern can have tighter corners than ours.
    let tight = if t.origin.is_some() { radius(board, t) } else { f64::MAX };
    let mut ask = Ask { ways: ways(set), both: !set.single_side && set.style == TuningStyle::Accordion, grow: t.lanes.iter().all(|l| l.base.len() == 1) && want.run.is_none() && set.clip, uneven: false };
    let mut best: Option<(Vec<Option<Drawn>>, f64, Coord)> = None;
    for (amplitude, space) in sizes {
        let opts = TuneOptions { amplitude: Some(amplitude), spacing: Some(space), style: set.style.into(), ..Default::default() };
        for p in &mut plans {
            let new = Pattern::new(&opts, p.pattern.w, p.pattern.d);
            p.pattern = Pattern { least: new.least.min(tight), ..new };
        }
        // No use looking for the last bit of room when it is refused all the same.
        let hopeless = !was_short && set.clip && need > plans.iter().map(Plan::bound).sum::<f64>();
        for uneven in [false, true].into_iter().take(if auto || hopeless { 1 } else { 2 }) {
            ask.uneven = uneven;
            plans.iter_mut().for_each(|p| p.mind(vec![]));
            let Some(d) = spread(&mut plans, &ask, need) else { continue };
            let gain = d.iter().flatten().map(|d| d.gain).sum::<f64>();
            if best.as_ref().is_none_or(|b| gain > b.1 + 1.0) {
                best = Some((d, gain, space));
            }
            if best.as_ref().is_some_and(|b| need - b.1 <= near as f64) {
                break;
            }
        }
        if best.as_ref().is_some_and(|b| need - b.1 <= near as f64) {
            break;
        }
    }
    let run = plans.iter().map(|p| p.run.1 - p.run.0).fold(0.0, f64::max);
    let (best, gain, space) = best.ok_or_else(|| format!("no room for a bump on this run: legs {} apart need as much straight track clear of other copper, and it has {} ({}move `from` and `to` further apart, or move what is beside it)", mm(plans[0].pattern.u), mm(run), if auto { "" } else { "lower the space or amplitude, " }))?;
    // An imported pattern can be short of its target; a change must not leave it further off.
    let after = longest + gain.round() as Coord;
    let short = aim.map_or(0, |t| (t - after).max(0));
    if set.clip && short > near && !was_short && (auto || want.reach || set.target != t.settings.target || after < most - NEAR) {
        let size = if auto { "" } else { "raise `amplitude`, lower `space`, give `size` \"auto\", " };
        return Err(format!("the bumps there is room for bring the net to {}, {} short of the {} target ({size}set `single_side` false, move `from` and `to` further apart along the track, or give `clip` false to take what fits)", mm(after as f64), mm(short as f64), mm((after + short) as f64)));
    }
    let mut settings = set.clone();
    if auto {
        (settings.amplitude, settings.space) = (best.iter().flatten().map(|d| d.h).fold(0.0, f64::max).round() as Coord, space);
    }
    let next = (0..t.lanes.len()).map(|k| lay(board, &plans, &best, (&t.lanes[k], &hosts[k], k), fresh)).collect();
    if let Some(x) = board.tunings.iter_mut().find(|x| x.id == id) {
        *x = Tuning { settings, lanes: next, ..t.clone() };
    }
    let nets: Vec<_> = nets.into_iter().zip(before).map(|(n, b)| (n, b, net_length(board, n))).collect();
    let short = set.target.map_or(0, |t| (t - nets.iter().map(|n| n.2).max().unwrap_or(0)).max(0));
    Ok(Redrawn { nets, bumps: best.iter().flatten().map(|d| d.k).sum(), short })
}

/// Put one net's new copper on the board in place of the old. The straight tracks before and
/// after are left alone when the pattern still starts and ends where it did, as one round a bend
/// always does.
fn lay(board: &mut Board, plans: &[Plan], best: &[Option<Drawn>], (old, host, k): (&Lane, &Straightened, usize), fresh: &mut dyn FnMut() -> Id) -> Lane {
    let layer = board.lane_on(old).map_or(Layer::Copper(0), |x| x.1);
    let width = old.base[0].width;
    let mut used: Vec<Item> = vec![];
    let (path, base) = match (plans, best) {
        ([plan], [Some(d)]) if old.base.len() == 1 => {
            let (path, from, to) = ends(board, plan, d, (old, host, k), layer, &mut used, fresh);
            (path, vec![Straight { a: from, b: to, width }])
        }
        _ => {
            let drawn = |i: usize| plans.iter().zip(best).find(|(p, _)| p.tracks[k].piece == i).and_then(|(_, d)| Some(d.as_ref()?.paths[k].clone()));
            let path = old.base.iter().enumerate().flat_map(|(i, s)| drawn(i).unwrap_or_else(|| vec![Piece::Line(s.a, s.b)]));
            (path.collect(), old.base.clone())
        }
    };
    let net = plans[0].tracks[k].net;
    // The last id is always new: with that, an edit by hand is told from this.
    let mut spare = old.members.iter().copied().take(old.members.len().saturating_sub(1).min(path.len().saturating_sub(1)));
    let mut members = vec![];
    let gone: HashSet<Id> = old.members.iter().copied().collect();
    board.items.retain(|i| !gone.contains(&i.id));
    for p in path {
        let id = spare.next().unwrap_or_else(&mut *fresh);
        members.push(id);
        let kind = match p {
            Piece::Line(a, b) => Kind::Track { layer, a, b, width },
            Piece::Arc(arc) => Kind::Arc { layer, arc, width },
        };
        used.push(Item { id, origin: None, net: Some(net), kind });
    }
    board.items.extend(used.into_iter().map(Into::into));
    Lane { base, members }
}

/// The path of lane `k` without the straight track outside the pattern, and where it starts and
/// ends. When those moved, that straight track is taken off the board and put in `used` anew.
fn ends(board: &mut Board, plan: &Plan, best: &Drawn, (old, host, k): (&Lane, &Straightened, usize), layer: Layer, used: &mut Vec<Item>, fresh: &mut dyn FnMut() -> Id) -> (Path, Point, Point) {
    let Track { s, net, off, .. } = &plan.tracks[k];
    let mut path = best.paths[k].clone();
    // Its ends in the direction of this track: the other one of a pair may run the other way.
    let y = plan.middle + off;
    let ends = [best.outer.0, best.outer.1].map(|x| plan.frame.world((x, y)));
    let same_way = plan.frame.local(s.a).0 <= plan.frame.local(s.b).0;
    let [a, b] = if same_way { ends } else { [ends[1], ends[0]] };
    let from = cut(&mut path, a, true);
    let to = cut(&mut path, b, false);
    for (end, at, was, tip) in [(0, from, old.base[0].a, s.a), (1, to, old.base[0].b, s.b)] {
        if at == was {
            continue;
        }
        let leads = &host.leads[end];
        let kept: Option<(Id, Option<Origin>)> = leads.first().and_then(|id| board.items.iter().find(|i| i.id == *id)).map(|i| (i.id, i.origin.clone()));
        board.items.retain(|i| !leads.contains(&i.id));
        if at.distance(tip) >= SAME {
            let (id, origin) = kept.unwrap_or_else(|| (fresh(), None));
            let (a, b) = if end == 0 { (tip, at) } else { (at, tip) };
            used.push(Item { id, origin, net: Some(*net), kind: Kind::Track { layer, a, b, width: old.base[0].width } });
        }
    }
    (path, from, to)
}
