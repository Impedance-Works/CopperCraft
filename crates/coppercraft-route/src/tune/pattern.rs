//! A tuning pattern after it was placed: put the straight track back, or draw its bumps again
//! with other settings.

use super::shape::{Bend, Bumps, Frame, Pattern, Place};
use super::fit::{gap, sizes};
use super::{Corners, Path, Piece, Seg, Style, TuneOptions, Tuned, clear, off_line, segs, straight, stretch};
use crate::index::Index;
use coppercraft_drc::net_length;
use coppercraft_drc::world::{Shape, distance};
use coppercraft_geom::{Coord, Point, Rect};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, NetId};
use coppercraft_model::tuning::{Lane, Straight, TargetFrom, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle, ends};
use coppercraft_model::{Id, Origin};
use std::collections::HashSet;

/// Two points this close are one: Altium's unit is 2.54 nm.
pub(super) const SAME: f64 = 10.0;

/// A net this close to its target is on it.
pub const NEAR: Coord = 1_000;

impl From<Style> for TuningStyle {
    fn from(s: Style) -> TuningStyle {
        match s {
            Style::Accordion => TuningStyle::Accordion,
            Style::Trombone => TuningStyle::Trombone,
            Style::Sawtooth => TuningStyle::Sawtooth,
        }
    }
}

impl From<TuningStyle> for Style {
    fn from(k: TuningStyle) -> Style {
        match k {
            TuningStyle::Accordion => Style::Accordion,
            TuningStyle::Trombone => Style::Trombone,
            TuningStyle::Sawtooth => Style::Sawtooth,
        }
    }
}

impl From<Corners> for TuningCorners {
    fn from(c: Corners) -> TuningCorners {
        match c {
            Corners::Rounded => TuningCorners::Rounded,
            Corners::Lines => TuningCorners::MiteredLines,
            Corners::Square => TuningCorners::Square,
        }
    }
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

/// Refuse to put bumps on a track that belongs to a pattern.
pub(super) fn not_owned(board: &Board, opts: &TuneOptions) -> Result<(), String> {
    match opts.along.and_then(|al| Some((al.track, board.tuning_of(al.track)?.id))) {
        Some((track, id)) => Err(format!("track {} belongs to length tuning pattern {} (change that with pcb.tuning.set, or remove it with pcb.tuning.delete)", track.0, id.0)),
        None => Ok(()),
    }
}

/// A tuned net and the ids [`Tuned::apply`] gave its new copper.
pub type Applied<'a> = (&'a Tuned, &'a [Id]);

/// Keep the bumps just drawn as patterns: one for each group of bumps on a track, and for a pair
/// (two `lanes`) one with both nets. The straight track before and after stays a track of its own.
pub fn keep(board: &mut Board, lanes: &[Applied], opts: &TuneOptions, (from, size): (TargetFrom, TuningSize), fresh: &mut dyn FnMut() -> Id) -> Vec<Id> {
    let mut found: Vec<(TuningSettings, Vec<Lane>)> = vec![];
    for (n, (t, new)) in lanes.iter().enumerate() {
        let mut new = new.iter().copied();
        let mut group = 0;
        for (first, path) in &t.replace {
            let ids: Vec<Id> = std::iter::once(*first).chain(new.by_ref().take(path.len().saturating_sub(1))).collect();
            let Some(width) = board.items.iter().find(|i| i.id == *first).and_then(|i| width_of(&i.kind)) else { continue };
            let mut settings = TuningSettings {
                size,
                style: opts.style.into(),
                corners: opts.corners.into(),
                amplitude: opts.amplitude.unwrap_or(opts.style.default_amplitude(width as f64).round() as Coord),
                space: opts.spacing.unwrap_or(3 * width),
                target: Some(opts.target),
                target_from: from,
                ..Default::default()
            };
            // Within a pattern the straight pieces between bumps are as long as the legs are apart.
            let most = if lanes.len() > 1 || opts.along.is_some() { f64::MAX } else { 1.5 * (settings.space + width) as f64 };
            for (i, j) in groups(path, most) {
                if size == TuningSize::Auto {
                    settings.amplitude = height(&path[i..=j]);
                }
                let lane = Lane { base: vec![Straight { a: path[i].start(), b: path[j].end(), width }], members: ids[i..=j].to_vec() };
                match found.get_mut(group).filter(|_| n > 0) {
                    Some(l) => l.1.push(lane),
                    None => found.push((settings.clone(), vec![lane])),
                }
                group += 1;
            }
        }
    }
    found.into_iter().map(|(settings, lanes)| {
        let id = fresh();
        board.tunings.push(Tuning { id, origin: None, settings, lanes });
        id
    }).collect()
}

fn width_of(k: &Kind) -> Option<Coord> {
    match k {
        Kind::Track { width, .. } | Kind::Arc { width, .. } => Some(*width),
        _ => None,
    }
}

/// The first and last piece of each group of bumps in `path`: groups are apart where the straight
/// track between them is longer than `most`.
fn groups(path: &[Piece], most: f64) -> Vec<(usize, usize)> {
    let (Some(a), Some(b)) = (path.first(), path.last()) else { return vec![] };
    let line = Seg { id: Id(0), at: 0, layer: 0, a: a.start(), b: b.end(), width: 0 };
    let mut out: Vec<(usize, usize)> = vec![];
    for i in (0..path.len()).filter(|i| !straight(&line, &path[*i])) {
        match out.last_mut() {
            Some(l) if path[l.1].end().distance(path[i].start()) <= most => l.1 = i,
            _ => out.push((i, i)),
        }
    }
    out
}

/// How far the bumps `path` stand out from the line they start on.
fn height(path: &[Piece]) -> Coord {
    let (Some(a), Some(b)) = (path.first(), path.last()) else { return 0 };
    let line = Frame::new(a.start(), b.end());
    path.iter().flat_map(|p| p.chords(super::CHORD)).map(|p| line.local(p).1.abs()).fold(0.0, f64::max).round() as Coord
}

/// What [`straighten`] did for one net.
pub struct Straightened {
    /// The straight track, the first piece of it when the pattern went round a bend.
    pub track: Id,
    /// Tracks in line with it that became part of it, nearest first, before and after.
    leads: [Vec<Id>; 2],
}

/// Take pattern `id` off the board and put back the straight run it replaced, as one track with
/// the straight copper it continues (up to the next corner, joint or change of width). It has the
/// id of the copper before the pattern, which is the track that was tuned.
pub fn straighten(board: &mut Board, id: Id) -> Result<Vec<Straightened>, String> {
    let k = board.tunings.iter().position(|t| t.id == id).ok_or_else(|| no_pattern(board, id))?;
    let t = board.tunings.remove(k);
    let mut laid: Vec<Vec<Id>> = vec![];
    for lane in &t.lanes {
        let (net, layer) = board.lane_on(lane).ok_or_else(|| format!("tuning pattern {} has no copper left", id.0))?;
        let owned: HashSet<Id> = lane.members.iter().copied().collect();
        board.items.retain(|i| !owned.contains(&i.id));
        let ids: Vec<Id> = lane.members.iter().take(lane.base.len()).copied().collect();
        for (s, id) in lane.base.iter().zip(&ids) {
            board.items.push(Item { id: *id, origin: None, net, kind: Kind::Track { layer, a: s.a, b: s.b, width: s.width } }.into());
        }
        laid.push(ids);
    }
    let ix = Index::new(board);
    let mut gone = HashSet::new();
    let mut out = vec![];
    for (lane, ids) in t.lanes.iter().zip(laid) {
        let mut track = *ids.first().ok_or_else(|| format!("tuning pattern {} does not say what track it replaced: turn it into tracks (pcb.tuning.convert)", id.0))?;
        let mut leads = [vec![], vec![]];
        if lane.base.len() == 1 && let Some(at) = board.items.iter().position(|i| i.id == track) {
            for (end, lead) in leads.iter_mut().enumerate() {
                while let Some(j) = in_line(board, &ix, at, end, &gone) {
                    gone.insert(j);
                    lead.push(j);
                }
            }
            if let Some(&j) = leads.iter().flatten().next() {
                track = board.items[j].id;
                let origin = board.items[j].origin.clone();
                let laid = &mut board.items[at];
                (laid.id, laid.origin) = (track, origin);
            }
        }
        out.push(Straightened { track, leads: leads.map(|l| l.into_iter().map(|j| board.items[j].id).collect()) });
    }
    let mut at = 0;
    board.items.retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
    Ok(out)
}

/// Lengthen track `at` at one end over the one track that carries straight on there, if nothing
/// else joins at that point; which track that was.
fn in_line(board: &mut Board, ix: &Index, at: usize, end: usize, gone: &HashSet<usize>) -> Option<usize> {
    let Kind::Track { layer, a, b, width } = board.items[at].kind else { return None };
    let net = board.items[at].net;
    let (tip, back) = if end == 0 { (a, b) } else { (b, a) };
    let line = Seg { id: Id(0), at, layer: 0, a: back, b: tip, width };
    let on = ix.world.layer_pos(layer)?;
    let dot = Shape::capsule(tip, tip, width);
    let mut there = ix.near(on, Rect::new(tip, tip).inflate(width)).map(|i| &ix.obs[i]).filter(|o| o.info.is_some() && o.net == net && o.src != Some(at) && !o.src.is_some_and(|s| gone.contains(&s)) && distance(&dot, &o.shape).0 < 0.5);
    let j = there.next()?.src?;
    if there.any(|o| o.src != Some(j)) {
        return None;
    }
    // What says more of a track holds on to it.
    let id = board.items[j].id;
    if board.tuning_of(id).is_some() || board.own_settings.iter().any(|o| o.id == id) || board.unions.iter().any(|u| u.members.contains(&id)) {
        return None;
    }
    let Kind::Track { a: p, b: q, width: w, .. } = board.items[j].kind else { return None };
    let far = if p.distance(tip) < SAME { q } else if q.distance(tip) < SAME { p } else { return None };
    if w != width || off_line(&line, far) || far.distance(back) < tip.distance(back) {
        return None;
    }
    board.items[at].kind = if end == 0 { Kind::Track { layer, a: far, b, width } } else { Kind::Track { layer, a, b: far, width } };
    Some(j)
}

fn no_pattern(board: &Board, id: Id) -> String {
    let have: Vec<String> = board.tunings.iter().map(|t| t.id.0.to_string()).collect();
    format!("no tuning pattern {} on the board ({})", id.0, if have.is_empty() { "it has none: pcb.route.tune_length makes one".into() } else { format!("it has {}", have.join(", ")) })
}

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
    pub bumps: usize,
    /// How far the longer net is from the target.
    pub short: Coord,
}

/// The run and the measures the bumps are drawn with.
struct Plan<'a> {
    flat: &'a Board,
    ix: &'a Index,
    /// Along the first net's straight track.
    frame: Frame,
    pattern: Pattern,
    /// Tracks of the pattern: segment, net, distance left of the middle, and the partner's index.
    lanes: Vec<(&'a Seg, NetId, f64, Option<usize>)>,
    /// How far left of the first track the middle of a pair is.
    middle: f64,
    /// Where the pattern runs, and how far its straight track goes free of joints.
    run: (f64, f64),
    free: (f64, f64),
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
        let at = |k: usize, h: f64| Bumps { bend: way.bend, k, h, run: p.run(k, span - 2.0 * inset(p.amp)) };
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
            let x0 = if way.grow { (self.run.0 + inset).min(zone.1 - inset - b.run).max(zone.0 + inset) } else { zone.0 + inset };
            let paths = self.paths(&p, b, x0, way.side)?;
            let full = gain >= need - 1.0 || need == f64::MAX && k == start;
            Some(Drawn { k, h: b.h, gain, full, outer: if way.grow { (x0 - inset, x0 + b.run + inset) } else { zone }, paths })
        })
    }

    /// The path of each lane when all of them are clear.
    fn paths(&self, p: &Pattern, b: Bumps, x0: f64, side: f64) -> Option<Vec<Path>> {
        self.lanes.iter().map(|(s, net, off, skip)| {
            let path = p.path(b, &Place { frame: &self.frame, x0, side, middle: self.middle, off: *off, ends: (s.a, s.b) })?;
            clear(self.flat, self.ix, s, *net, *skip, &path).then_some(path)
        }).collect()
    }

    /// The first way that adds `need`, or the one that adds most: with the corners asked for, on
    /// the side the bumps are, where they are, before anything else.
    fn choose(&self, ways: &[Bend], need: f64, sides: &[f64], both: bool, grow: bool) -> Option<Drawn> {
        let own = ways.first()?.corners;
        let mut best: Option<Drawn> = None;
        for other in [false, true] {
            if other && best.is_some() && need == f64::MAX {
                break;
            }
            for &side in sides {
                for grow in [false, true].into_iter().take(1 + usize::from(grow)) {
                    for both in [true, false].into_iter().skip(usize::from(!both)) {
                        for bend in ways.iter().copied().filter(|b| (b.corners != own) == other) {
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
        best
    }
}

/// The sizes to try for a pattern: its own, or for Auto those that may bring it to its target.
fn sizes_of(set: &TuningSettings, width: Coord, gap: Coord) -> Vec<(Coord, Coord)> {
    if set.size == TuningSize::Auto && set.clip && set.target.is_some() { sizes(set.style.into(), width, gap) } else { vec![(set.amplitude, set.space)] }
}

/// The side of its run the pattern's first bump is on.
fn side_of(board: &Board, t: &Tuning) -> f64 {
    let Some((lane, b)) = t.lanes.first().and_then(|l| Some((l, l.base.first()?))) else { return 1.0 };
    let f = Frame::new(b.a, b.b);
    let out = |m: &Id| {
        let (p, q) = ends(&board.items.iter().find(|i| i.id == *m)?.kind)?;
        [f.local(p).1, f.local(q).1].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs())).filter(|y| y.abs() > SAME)
    };
    lane.members.iter().find_map(out).map_or(1.0, f64::signum)
}

fn mm(v: f64) -> String {
    format!("{:.3}mm", v / 1e6)
}

/// Draw pattern `id` again. Its copper keeps its ids as far as they go; on an error the board is
/// as it was.
pub fn redraw(board: &mut Board, id: Id, want: &Redraw, fresh: &mut dyn FnMut() -> Id) -> Result<Redrawn, String> {
    let t = board.tuning(id).ok_or_else(|| no_pattern(board, id))?.clone();
    if t.lanes.iter().any(|l| l.base.len() != 1) {
        return Err(format!("tuning pattern {} goes round a bend, and drawing one of those again is not built yet: turn it into tracks (pcb.tuning.convert), or delete it (pcb.tuning.delete) and tune the straight track", id.0));
    }
    let set = &want.settings;
    if set.size == TuningSize::Manual && (set.amplitude <= 0 || set.space <= 0) || !(0.0..=TuningCorners::MOST).contains(&set.miter) {
        return Err("a tuning pattern needs an amplitude and a space above 0, and a miter from 0 to 50 percent".into());
    }
    // The board as it would be without the pattern.
    let mut flat = board.clone();
    let hosts = straighten(&mut flat, id)?;
    let ix = Index::new(&flat);
    let mut found = vec![];
    for h in &hosts {
        let net = flat.items.iter().find(|i| i.id == h.track).and_then(|i| i.net).ok_or_else(|| format!("tuning pattern {} is not on a net", id.0))?;
        found.push((segs(&flat, &ix, net).into_iter().find(|s| s.id == h.track).ok_or_else(|| format!("tuning pattern {} is not on a copper layer", id.0))?, net));
    }
    let (lanes, partner) = match &found[..] {
        [(a, n)] => (vec![(a, *n, 0.0, None)], None),
        [(a, n), (b, m)] => {
            let e = Frame::new(a.a, a.b).local(b.a).1;
            (vec![(a, *n, -e / 2.0, Some(b.at)), (b, *m, e / 2.0, Some(a.at))], Some((b, *m)))
        }
        _ => return Err(no_pattern(board, id)),
    };
    let (s, net, off, _) = lanes[0];
    let frame = Frame::new(s.a, s.b);
    let along = |a: Point, b: Point| {
        let (a, b) = (frame.local(a).0, frame.local(b).0);
        (a.min(b), a.max(b))
    };
    // Where every track of the pattern has straight copper to work with, and where it runs.
    let own = t.lanes.iter().map(|l| along(l.base[0].a, l.base[0].b)).reduce(|x, y| (x.0.min(y.0), x.1.max(y.1))).unwrap_or_default();
    let whole = found.iter().map(|(s, _)| along(s.a, s.b)).reduce(|x, y| (x.0.max(y.0), x.1.min(y.1))).unwrap_or_default();
    let (free, _) = stretch(&flat, &ix, s, net, partner, whole, (own.0 + own.1) / 2.0);
    let run = want.run.map_or(own, |(a, b)| along(a, b));
    let run = (run.0.clamp(free.0, free.1), run.1.clamp(free.0, free.1));
    let pattern = |(amplitude, space): (Coord, Coord)| Pattern::new(&TuneOptions { amplitude: Some(amplitude), spacing: Some(space), style: set.style.into(), ..Default::default() }, s.width as f64, 2.0 * off.abs());
    let sizes = sizes_of(set, s.width, gap(&flat, &ix, net, s.layer));
    let auto = sizes.len() > 1;
    let u = pattern(sizes[0]).u;
    let mut plan = Plan { flat: &flat, ix: &ix, frame, pattern: pattern(sizes[0]), middle: -off, lanes, run, free };
    let longest = plan.lanes.iter().map(|l| net_length(&flat, l.1)).max().unwrap_or(0);
    let before: Vec<Coord> = plan.lanes.iter().map(|l| net_length(board, l.1)).collect();
    let need = match set.target.filter(|_| set.clip) {
        Some(target) if target <= longest => return Err(format!("without this pattern the net is already {}, as long as the {} target: delete the pattern (pcb.tuning.delete) or give a longer target", mm(longest as f64), mm(target as f64))),
        Some(target) => (target - longest) as f64,
        None => f64::MAX,
    };
    let now = side_of(board, &t);
    let sides = want.side.map_or(vec![now, -now], |s| vec![f64::from(s)]);
    let both = !set.single_side && set.style == TuningStyle::Accordion;
    // Altium gives every pattern a wide tolerance; only one that was set here says what is near enough.
    let near = if t.origin.is_some() && set.tolerance == t.settings.tolerance { NEAR } else { set.tolerance.max(NEAR) };
    let mut best: Option<(Drawn, Coord)> = None;
    for size in sizes {
        plan.pattern = pattern(size);
        let Some(d) = plan.choose(&ways(set), need, &sides, both, want.run.is_none() && set.clip) else { continue };
        if best.as_ref().is_none_or(|b| d.gain > b.0.gain + 1.0) {
            best = Some((d, size.1));
        }
        if best.as_ref().is_some_and(|b| need - b.0.gain <= near as f64) {
            break;
        }
    }
    let (best, space) = best.ok_or_else(|| format!("no room for a bump on this run: legs {} apart need as much straight track clear of other copper, and it has {} ({}move `from` and `to` further apart, or move what is beside it)", mm(u), mm(run.1 - run.0), if auto { "" } else { "lower the space or amplitude, " }))?;
    // An imported pattern can be short of its target; a change must not leave it further off.
    let after = longest + best.gain.round() as Coord;
    let most = before.iter().copied().max().unwrap_or(0);
    let short = set.target.map_or(0, |t| (t - after).max(0));
    if set.clip && short > near && (auto || want.reach || set.target != t.settings.target || after < most - NEAR) {
        let size = if auto { "" } else { "raise `amplitude`, lower `space`, give `size` \"auto\", " };
        return Err(format!("the bumps there is room for bring the net to {}, {} short of the {} target ({size}set `single_side` false, move `from` and `to` further apart along the track, or give `clip` false to take what fits)", mm(after as f64), mm(short as f64), mm((after + short) as f64)));
    }
    let mut settings = set.clone();
    if auto {
        (settings.amplitude, settings.space) = (best.h.round() as Coord, space);
    }
    let next = (0..t.lanes.len()).map(|k| lay(board, &plan, &best, (&t.lanes[k], &hosts[k], k), fresh)).collect();
    if let Some(x) = board.tunings.iter_mut().find(|x| x.id == id) {
        *x = Tuning { settings, lanes: next, ..t };
    }
    let nets: Vec<_> = plan.lanes.iter().zip(before).map(|(l, b)| (l.1, b, net_length(board, l.1))).collect();
    let short = set.target.map_or(0, |t| (t - nets.iter().map(|n| n.2).max().unwrap_or(0)).max(0));
    Ok(Redrawn { nets, bumps: best.k, short })
}

/// Put one net's new copper on the board in place of the old. The straight tracks before and
/// after are left alone when the pattern still starts and ends where it did.
fn lay(board: &mut Board, plan: &Plan, best: &Drawn, (old, host, k): (&Lane, &Straightened, usize), fresh: &mut dyn FnMut() -> Id) -> Lane {
    let (s, net, off, _) = plan.lanes[k];
    let layer = board.lane_on(old).map_or(Layer::Copper(0), |x| x.1);
    let width = old.base[0].width;
    let mut path = best.paths[k].clone();
    // Its ends in the direction of this track: the other one of a pair may run the other way.
    let y = plan.middle + off;
    let ends = [best.outer.0, best.outer.1].map(|x| plan.frame.world((x, y)));
    let same_way = plan.frame.local(s.a).0 <= plan.frame.local(s.b).0;
    let [a, b] = if same_way { ends } else { [ends[1], ends[0]] };
    // The straight track outside the pattern is not part of it.
    let from = cut(&mut path, a, true);
    let to = cut(&mut path, b, false);
    let mut used: Vec<Item> = vec![];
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
            used.push(Item { id, origin, net: Some(net), kind: Kind::Track { layer, a, b, width } });
        }
    }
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
    Lane { base: vec![Straight { a: from, b: to, width }], members }
}

/// Take the straight track before (or after) `at` off the end of `path`; where it starts then.
fn cut(path: &mut Path, at: Point, start: bool) -> Point {
    let k = if start { 0 } else { path.len() - 1 };
    let Piece::Line(a, b) = path[k] else { return if start { path[k].start() } else { path[k].end() } };
    let (tip, bump) = if start { (a, b) } else { (b, a) };
    if at.distance(bump) < SAME || tip.distance(at) > tip.distance(bump) {
        path.remove(k);
        return bump;
    }
    let at = if at.distance(tip) < SAME { tip } else { at };
    path[k] = if start { Piece::Line(at, bump) } else { Piece::Line(bump, at) };
    at
}

/// How long a lane's copper is.
pub fn lane_length(board: &Board, lane: &Lane) -> f64 {
    board.lane_items(lane).filter_map(|i| match i.kind {
        Kind::Track { a, b, .. } => Some(Piece::Line(a, b).length()),
        Kind::Arc { arc, .. } => Some(Piece::Arc(arc).length()),
        _ => None,
    }).sum()
}
