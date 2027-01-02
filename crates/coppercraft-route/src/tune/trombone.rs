//! Trombone bumps: a fold put by hand on one track, folds that tune a whole net, and a
//! pattern drawn again, round the bends of its run.

use super::clear::{Planned, Was, apart, bumps_of, clear, clear_bumps};
use super::fit::{UNBOUNDED, gap};
use super::fold::{Folded, Room, fold, least};
use super::redraw::Plan;
use super::search::{Ask, Drawn};
use super::shape::{Bend, Bumps, Frame, P, Pattern, Place, length};
use super::{Along, Path, PatternOptions, Paths, Piece, Seg, TuneOptions};
use crate::index::Index;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, NetId};

fn mm(v: f64) -> String {
    format!("{:.3}mm", v / 1e6)
}

/// The amplitude as the most a trombone may stand out, if one was given.
fn widest(amp: f64) -> Option<f64> {
    (amp < UNBOUNDED as f64).then_some(amp)
}

/// A space under the clearance rule would let the runs of one net come too close unseen.
fn spaced(space: Option<Coord>, least: Coord) -> Result<(), String> {
    match space {
        Some(s) if s < least - super::clear::ALLOWED.min(1_000) => Err(format!("the runs of a trombone would be {} apart, under the clearance rule's {}: raise the space", mm(s as f64), mm(least as f64))),
        _ => Ok(()),
    }
}

/// The space asked for, or the usual one and then closer ones, never under the clearance rule.
fn spaces(asked: Option<Coord>, w: Coord, rule: Coord) -> Vec<Coord> {
    let mut v = asked.map_or_else(|| vec![(3 * w).max(rule), (2 * w).max(rule), w.max(rule)], |s| vec![s]);
    v.dedup();
    v
}

/// Centred where it was asked to be, or on one side where only that has room.
fn sides_to_fold(form: &PatternOptions) -> &'static [bool] {
    if form.both() { &[true, false] } else { &[false] }
}

/// A trombone from where a track was clicked towards a second point.
pub(super) struct Hand<'a> {
    pub s: &'a Seg,
    pub net: NetId,
    pub partner: Option<(&'a Seg, NetId)>,
    /// The frame of the first track and how far left of it the partner is.
    pub frame: &'a Frame,
    pub e: f64,
    /// The stretch of it free of joints.
    pub free: (f64, f64),
}

/// What [`by_hand`] drew: the number of runs, each track's path, the space between its runs and,
/// when it stops short of the target, why.
pub(super) struct Placed {
    pub runs: usize,
    pub paths: Paths,
    pub space: Coord,
    pub short: Option<String>,
}

/// Fold the track, or both of a pair, to add `need`: as many runs as that takes, as long at most
/// as from the click to the second point, with the usual space or, where that cannot reach it, a
/// closer one.
pub(super) fn by_hand(board: &Board, ix: &Index, h: Hand, need: f64, (opts, form): (&TuneOptions, &PatternOptions), al: Along) -> Result<Placed, String> {
    let w = h.s.width;
    let d = h.e.abs();
    let rule = gap(board, ix, h.net, h.s.layer);
    spaced(opts.spacing, rule)?;
    let spaces = spaces(opts.spacing, w, rule);
    let lanes: Vec<(&Seg, NetId, f64, Option<usize>)> = match h.partner {
        Some((q, qn)) => vec![(h.s, h.net, -h.e / 2.0, Some(q.at)), (q, qn, h.e / 2.0, Some(h.s.at))],
        None => vec![(h.s, h.net, 0.0, None)],
    };
    let sides: &[f64] = match al.side {
        Some(x) if x < 0 => &[-1.0],
        Some(_) => &[1.0],
        None => &[1.0, -1.0],
    };
    let ways = form.ways();
    let asked = ways.first().map_or(opts.corners, |b| b.corners);
    // Reaching the target, with its space, what it adds, and the fold.
    let mut best: Option<(bool, Coord, Folded<Paths>)> = None;
    let mut smallest = f64::MAX;
    let mut longest = 0.0;
    // The corners asked for at each space in turn, then the cut ones that stand in for them.
    let passes = [false, true].iter().flat_map(|o| spaces.iter().flat_map(move |s| sides_to_fold(form).iter().map(move |b| (*o, *s, *b))));
    'passes: for (other, space, both) in passes {
        let pattern = Pattern { both, ..Pattern::new(&TuneOptions { spacing: Some(space), ..opts.clone() }, w as f64, d) };
        let margin = pattern.u + w as f64 + d / 2.0;
        let (lo, hi) = (h.free.0 + margin, h.free.1 - margin);
        if hi - lo < pattern.u {
            continue;
        }
        let clamp = |p: Point| h.frame.local(p).0.clamp(lo, hi);
        let (t0, t1) = (clamp(al.from), clamp(al.to));
        longest = (t1 - t0).abs();
        let room = Room { zone: (lo, hi), longest, start: Some((t0, t1 >= t0)), about: (t0 + t1) / 2.0, widest: opts.amplitude.and_then(|a| widest(a as f64)) };
        for &bend in ways.iter().filter(|b| (b.corners != asked) == other) {
            smallest = smallest.min(least(&pattern, bend));
            for &side in sides {
                let draw = |b: Bumps<'static>, x0: f64| {
                    let paths: Paths = lanes.iter().map(|(t, _, off, _)| Some((t.id, pattern.path(b, &Place { frame: h.frame, x0, side, middle: h.e / 2.0, off: *off, ends: (t.a, t.b) })?))).collect::<Option<_>>()?;
                    let gain = lanes.iter().zip(&paths).map(|((t, ..), (_, p))| length(p) - t.a.distance(t.b)).fold(0.0, f64::max);
                    lanes.iter().zip(&paths).all(|((t, n, _, skip), (_, p))| clear(board, ix, t, *n, *skip, p)).then_some((gain, paths))
                };
                let Some(f) = fold(&pattern, bend, &room, need, draw) else { continue };
                let full = f.full;
                if best.as_ref().is_none_or(|(was, _, b)| !*was && (full || f.gain > b.gain + 1.0)) {
                    best = Some((full, space, f));
                }
                if full {
                    break 'passes;
                }
            }
        }
    }
    let tid = al.track.0;
    let Some((full, space, f)) = best else {
        return Err(if smallest < f64::MAX && need + 1_000.0 < smallest {
            too_little(smallest, need)
        } else {
            format!("no room beside track {tid} for a trombone: it needs room for three runs a space apart, clear of other copper (move further along the track, move what is beside it, lower the space, or turn Single Side over)")
        });
    };
    let short = (!full).then(|| format!("the trombone stops {} short: {} runs no longer than the {} from the click to the cursor are all that is clear of other copper (move further along, move what is beside the track, or lower the space)", mm(need - f.gain), f.runs, mm(longest)));
    Ok(Placed { runs: f.runs, paths: f.drawn, space, short })
}

fn too_little(smallest: f64, need: f64) -> String {
    format!("a trombone here adds at least {} (three runs a space apart) and only {} is needed: use an accordion or a sawtooth for so little, or lower the space", mm(smallest), mm(need))
}

/// Folds on a net's straight stretches (`parts`, longest first) that together add `need`, one to
/// a track: the stretch, its path and its runs. The error is what there is room for, and a reason
/// where it is not room that is short.
pub(super) fn whole_net(board: &Board, ix: &Index, net: NetId, parts: &[Seg], (opts, form): (&TuneOptions, &PatternOptions), bend: Bend, need: f64) -> Result<(Vec<(usize, Path, usize)>, Coord), (f64, Option<String>)> {
    let w = parts.first().map_or(0, |s| s.width);
    let rule = parts.first().map_or(0, |s| gap(board, ix, net, s.layer));
    spaced(opts.spacing, rule).map_err(|why| (0.0, Some(why)))?;
    let mut nearest = (0.0, None);
    for space in spaces(opts.spacing, w, rule) {
        match at_space(board, ix, net, parts, (&TuneOptions { spacing: Some(space), ..opts.clone() }, form), bend, need) {
            Ok(found) => return Ok((found, space)),
            // The closest space says what the least is.
            Err((have, why)) => nearest = (f64::max(have, nearest.0), why),
        }
    }
    Err(nearest)
}

fn at_space(board: &Board, ix: &Index, net: NetId, parts: &[Seg], (opts, form): (&TuneOptions, &PatternOptions), bend: Bend, need: f64) -> Result<Vec<(usize, Path, usize)>, (f64, Option<String>)> {
    let pattern = |s: &Seg, both| Pattern { both, ..Pattern::new(opts, s.width as f64, 0.0) };
    let mut smallest = f64::MAX;
    let mut one = |part: usize, ask: f64, planned: &[Planned]| {
        let s = &parts[part];
        let frame = Frame::new(s.a, s.b);
        let mut best: Option<Folded<Path>> = None;
        for (both, side) in sides_to_fold(form).iter().flat_map(|b| [(*b, 1.0), (*b, -1.0)]) {
            let p = pattern(s, both);
            smallest = smallest.min(least(&p, bend));
            let (l, margin) = (s.a.distance(s.b), p.u + s.width as f64);
            let room = Room { zone: (margin, l - margin), longest: l, start: None, about: l / 2.0, widest: opts.amplitude.and_then(|a| widest(a as f64)) };
            let found = fold(&p, bend, &room, ask, |b, x0| {
                let path = p.path(b, &Place { frame: &frame, x0, side, middle: 0.0, off: 0.0, ends: (s.a, s.b) })?;
                (clear(board, ix, s, net, None, &path) && apart(board, ix, s, net, &path, planned)).then(|| (length(&path) - l, path))
            });
            if let Some(f) = found.filter(|f| best.as_ref().is_none_or(|b| f.gain > b.gain + 1.0)) {
                let full = f.full;
                best = Some(f);
                if full {
                    break;
                }
            }
        }
        best
    };
    // One fold that does it all, on the longest stretch that can.
    let mut most = 0.0;
    for part in 0..parts.len() {
        if let Some(f) = one(part, need, &[]) {
            if f.full {
                return Ok(vec![(part, f.drawn, f.runs)]);
            }
            most = f64::max(most, f.gain);
        }
    }
    let mut out: Vec<(usize, Path, usize, f64)> = vec![];
    let (mut left, mut planned) = (need, vec![]);
    for part in 0..parts.len() {
        if out.iter().any(|o| parts[o.0].id == parts[part].id) {
            continue;
        }
        let Some(f) = one(part, left, &planned) else { continue };
        planned.extend(bumps_of(&parts[part], &f.drawn));
        out.push((part, f.drawn, f.runs, f.gain));
        if f.full {
            return Ok(out.into_iter().map(|o| (o.0, o.1, o.2)).collect());
        }
        left -= f.gain;
    }
    let have = (need - left).max(most);
    let small = out.is_empty() && most == 0.0 && need + 1_000.0 < smallest && smallest < f64::MAX;
    Err((have, small.then(|| too_little(smallest, need))))
}

/// A stretch of the run of a pattern: the middle of its lanes, in the order the route runs.
struct Leg {
    plan: usize,
    a: Point,
    b: Point,
}

/// Where the middle of the lanes of `plan` is between `over`, as two points along it.
fn middle(plan: &Plan, over: (f64, f64)) -> (Point, Point) {
    (plan.frame.world((over.0, plan.middle)), plan.frame.world((over.1, plan.middle)))
}

/// The stretches of a run with bends, end to end, free from its start to its end.
fn legs(plans: &[Plan], grow: bool) -> Vec<Leg> {
    let spans: Vec<(f64, f64)> = plans.iter().map(|p| if grow && p.grows { p.free } else { p.run }).collect();
    let mid = |a: Point, b: Point| Point { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    let mut out: Vec<Leg> = vec![];
    for (i, plan) in plans.iter().enumerate() {
        let (mut a, mut b) = middle(plan, spans[i]);
        let flip = match out.last() {
            Some(l) => b.distance(l.b) < a.distance(l.b),
            None => plans.get(1).is_some_and(|next| {
                let (p, q) = middle(next, next.run);
                a.distance(mid(p, q)) < b.distance(mid(p, q))
            }),
        };
        if flip {
            std::mem::swap(&mut a, &mut b);
        }
        out.push(Leg { plan: i, a, b });
    }
    out
}

/// The line the run follows, in the frame of its first stretch: each corner with how far along it
/// is, from the start to the end.
fn route(legs: &[Leg], frame: &Frame) -> Option<Vec<(f64, P)>> {
    let mut points: Vec<P> = vec![frame.local(legs.first()?.a)];
    for w in legs.windows(2) {
        let [p, q, r, s] = [w[0].a, w[0].b, w[1].a, w[1].b].map(|x| frame.local(x));
        let (d, e) = ((q.0 - p.0, q.1 - p.1), (s.0 - r.0, s.1 - r.1));
        let cross = d.0 * e.1 - d.1 * e.0;
        if cross.abs() < 1e-6 * d.0.hypot(d.1) * e.0.hypot(e.1) {
            return None;
        }
        let t = ((r.0 - p.0) * e.1 - (r.1 - p.1) * e.0) / cross;
        points.push((p.0 + d.0 * t, p.1 + d.1 * t));
    }
    points.push(frame.local(legs.last()?.b));
    let mut at = 0.0;
    let mut last = points[0];
    Some(points.into_iter().map(|p| {
        at += (p.0 - last.0).hypot(p.1 - last.1);
        last = p;
        (at, p)
    }).collect())
}

/// Draw a trombone again on the stretches of its run: none when nothing of it fits.
pub(super) fn again(plans: &[Plan], ask: &Ask, need: f64) -> Option<Vec<Option<Drawn>>> {
    let first = plans.first()?;
    let grow = ask.grow;
    let mut best: Option<(bool, Vec<Option<Drawn>>, f64)> = None;
    let boths: &[bool] = if ask.both { &[true, false] } else { &[false] };
    let own = ask.ways.first()?.corners;
    for &both in boths {
        let p = Pattern { both, ..first.pattern };
        for &bend in &ask.ways {
            if bend.corners != own && best.as_ref().is_some_and(|b| b.0) {
                break;
            }
            for &side in &first.sides {
                let found = if let [one] = plans { straight(one, &p, bend, side, grow, need) } else { bent(plans, &p, bend, side, grow, need) };
                let Some((full, drawn, gain)) = found else { continue };
                if best.as_ref().is_none_or(|b| !b.0 && (full || gain > b.2 + 1.0)) {
                    best = Some((full, drawn, gain));
                }
                if best.as_ref().is_some_and(|b| b.0) {
                    return best.map(|b| b.1);
                }
            }
        }
    }
    best.map(|b| b.1)
}

type Found = Option<(bool, Vec<Option<Drawn>>, f64)>;

fn straight(plan: &Plan, p: &Pattern, bend: Bend, side: f64, grow: bool, need: f64) -> Found {
    let grow = grow && plan.grows;
    let zone = if grow { plan.free } else { plan.run };
    let room = Room { zone, longest: zone.1 - zone.0, start: None, about: (plan.run.0 + plan.run.1) / 2.0, widest: widest(p.amp) };
    let f = fold(p, bend, &room, need, |b, x0| {
        let paths = plan.paths(p, b, x0, side)?;
        let gain = plan.tracks.iter().zip(&paths).map(|(t, path)| length(path) - t.s.a.distance(t.s.b)).fold(0.0, f64::max);
        Some((gain, paths))
    })?;
    let inset = p.inset(bend, f.top);
    let outer = if grow { (f.x0 - inset, f.x0 + f.run + inset) } else { plan.run };
    let drawn = Drawn { k: f.runs, h: f.top, gain: f.gain, full: f.full, outer, paths: f.drawn };
    Some((f.full, vec![Some(drawn)], f.gain))
}

/// The same round the bends: one fold over the stretches it covers, each track's path given to
/// one of them and nothing to the others.
fn bent(plans: &[Plan], p: &Pattern, bend: Bend, side: f64, grow: bool, need: f64) -> Found {
    let legs = legs(plans, grow);
    let frame = Frame::new(legs.first()?.a, legs.first()?.b);
    let route = route(&legs, &frame)?;
    let total = route.last()?.0;
    // Whether the route runs the way the first track's frame does: sides and lanes turn if not.
    let turn = if frame.d.0 * plans[0].frame.d.0 + frame.d.1 * plans[0].frame.d.1 < 0.0 { -1.0 } else { 1.0 };
    let (flat, first) = (plans[0].flat, &plans[0]);
    // The board without the straight tracks the fold takes the place of.
    let hosts: Vec<Id> = plans.iter().flat_map(|p| p.tracks.iter().map(|t| t.s.id)).collect();
    let mut open = flat.clone();
    open.items.retain(|i| !hosts.contains(&i.id));
    let ix = Index::new(&open);
    let was: Vec<Was> = (0..first.tracks.len()).map(|k| Was { lines: plans.iter().flat_map(|p| p.tracks[k].was.lines.iter().copied()).collect(), mate: first.tracks[k].was.mate, meets: first.tracks[k].was.meets, ..Was::default() }).collect();
    let on_host = |k: usize, piece: &Piece| matches!(piece, Piece::Line(a, b) if plans.iter().any(|p| { let s = &p.tracks[k].s; !super::off_line(s, *a) && !super::off_line(s, *b) }));
    let room = Room { zone: (0.0, total), longest: total, start: None, about: total / 2.0, widest: widest(p.amp) };
    let last_leg = route.len() - 2;
    let leg_at = |s: f64| (1..=last_leg).take_while(|&j| route[j].0 <= s).last().unwrap_or(0);
    let f = fold(p, bend, &room, need, |b, x0| {
        let (from, to) = (leg_at(x0 - p.u), leg_at(x0 + b.run + p.u));
        let rel: Vec<(f64, P)> = route.iter().map(|&(s, v)| (s - x0, (v.0 - x0, v.1))).collect();
        let b = Bumps { route: &rel, ..b };
        let mut paths = vec![];
        let mut gain = 0.0_f64;
        for (k, track) in first.tracks.iter().enumerate() {
            let off = track.off * turn;
            // The far ends of the first and last tracks the fold is on.
            let far = |leg: usize, start: bool| {
                let s = &plans[legs[leg].plan].tracks[k].s;
                let along = (legs[leg].b.x - legs[leg].a.x) as f64 * (s.b.x - s.a.x) as f64 + (legs[leg].b.y - legs[leg].a.y) as f64 * (s.b.y - s.a.y) as f64;
                if (along >= 0.0) == start { s.a } else { s.b }
            };
            let path = p.path(b, &Place { frame: &frame, x0, side: side * turn, middle: 0.0, off, ends: (far(from, true), far(to, false)) })?;
            let replaced: f64 = (from..=to).map(|j| { let s = &plans[legs[j].plan].tracks[k].s; s.a.distance(s.b) }).sum();
            gain = gain.max(length(&path) - replaced);
            let new: Path = path.iter().copied().filter(|piece| !on_host(k, piece)).collect();
            if !clear_bumps(&open, &ix, (&track.s, track.net, None), &new, &was[k]) {
                return None;
            }
            paths.push(path);
        }
        Some((gain, (from, to, paths)))
    })?;
    let (from, to, paths) = f.drawn;
    let mut drawn: Vec<Option<Drawn>> = plans.iter().map(|_| None).collect();
    let inset = p.inset(bend, f.top);
    let (start, end) = (f.x0 - inset, f.x0 + f.run + inset);
    for j in from..=to {
        let i = legs[j].plan;
        let plan = &plans[i];
        // How far the fold reaches along this stretch's own frame.
        let reach = |s: f64, leg: usize| {
            let (s0, v) = route[leg];
            let (s1, w) = route[leg + 1];
            let t = (s - s0) / (s1 - s0).max(1.0);
            plan.frame.local(frame.world((v.0 + (w.0 - v.0) * t, v.1 + (w.1 - v.1) * t))).0
        };
        let mut outer = plan.run;
        for x in [(j == from).then(|| reach(start, j)), (j == to).then(|| reach(end, j))].into_iter().flatten() {
            outer = (outer.0.min(x), outer.1.max(x));
        }
        drawn[i] = Some(Drawn { k: 0, h: 0.0, gain: 0.0, full: f.full, outer, paths: vec![vec![]; paths.len()] });
    }
    for (k, path) in paths.into_iter().enumerate() {
        // The whole path goes where this lane's first piece is, in the order its pieces run.
        let piece = |j: usize| plans[legs[j].plan].tracks[k].piece;
        let holder = if piece(from) <= piece(to) { from } else { to };
        let path = if holder == to && from != to { path.iter().rev().map(|p| p.reversed()).collect() } else { path };
        drawn[legs[holder].plan].as_mut()?.paths[k] = path;
    }
    if let Some(d) = drawn[legs[from].plan].as_mut() {
        (d.k, d.h, d.gain) = (f.runs, f.top, f.gain);
    }
    Some((f.full, drawn, f.gain))
}
