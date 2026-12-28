//! Drawing a tuning pattern again: the bumps on each straight piece of its run, in the room its
//! old copper had and what is free beside it.

use super::clear::{Planned, Was};
use super::fit::{gap, sizes};
use super::old::{beside, near_enough, old_copper, radius, stay};
use super::pattern::{NEAR, SAME, Straightened, cut, lane_length, no_pattern, straighten};
use super::search::{Ask, Drawn};
use super::shape::{Bend, Frame, Pattern};
use super::{Corners, Path, Piece, Seg, TuneOptions, segs, stretch};
use crate::index::Index;
use crate::pair::least_gap;
use coppercraft_drc::net_length;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, NetId};
use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use coppercraft_model::{Id, Origin};
use std::cell::RefCell;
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
pub(super) struct Track {
    pub s: Seg,
    pub net: NetId,
    /// Distance left of the middle of a pair.
    pub off: f64,
    /// The plan's frame, turned so that this track is straight in it: the two of a pair can be a
    /// little out of parallel.
    pub frame: Frame,
    /// The other track of the pair, by its index on the board.
    pub partner: Option<usize>,
    /// The copper the pattern has here now.
    pub was: Was,
    /// Which piece of its lane's base this is.
    pub piece: usize,
}

/// A straight piece of the run and the measures the bumps are drawn with.
pub(super) struct Plan<'a> {
    pub flat: &'a Board,
    pub ix: &'a Index,
    /// Along the first net's straight track.
    pub frame: Frame,
    pub pattern: Pattern,
    pub tracks: Vec<Track>,
    /// How far left of the first track the middle of a pair is.
    pub middle: f64,
    /// Where the pattern runs, and how far its straight track goes free of joints.
    pub run: (f64, f64),
    pub free: (f64, f64),
    /// Where the old bumps start and end.
    pub old: Option<(f64, f64)>,
    /// How high the lowest bump may be, if as much as that is asked for.
    pub low: f64,
    /// The sides to try, the one the bumps are on first.
    pub sides: Vec<f64>,
    /// Bumps on the other pieces of the run.
    pub planned: Vec<Planned>,
    /// Where the first leg of a bump had something in the way, and on which side.
    pub trouble: RefCell<Vec<(f64, f64)>>,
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

/// The bumps on each piece of the run, what they add, and the space between their legs.
type Best = (Vec<Option<Drawn>>, f64, Coord);

/// The first of the sizes that adds `need` to within `near`, or the one that adds most. When none
/// can, however much room there is, and that is to be `refuse`d, one that comes near will do.
fn best_size(plans: &mut [Plan], sized: &[(Coord, Vec<Pattern>)], mut ask: Ask, (need, near, refuse): (f64, f64, bool)) -> Option<Best> {
    let put = |plans: &mut [Plan], new: &[Pattern]| plans.iter_mut().zip(new).for_each(|(p, new)| p.pattern = *new);
    let mut order: Vec<(usize, f64)> = (0..sized.len()).map(|i| {
        put(plans, &sized[i].1);
        (i, plans.iter().map(|p| p.bound(&ask)).sum())
    }).collect();
    let hopeless = refuse && order.iter().all(|o| o.1 < need - near);
    let auto = sized.len() > 1;
    let mut best: Option<Best> = None;
    // First only bumps that add it all, the best size first; then what comes nearest, from the
    // size that could add most.
    for all in [true, false] {
        if all && (!auto || plans.len() > 1 || hopeless) {
            continue;
        }
        ask.all = all;
        if !all && plans.len() == 1 {
            order.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        for &(i, bound) in &order {
            if bound < if all { need } else { best.as_ref().map_or(0.0, |b| b.1) } {
                continue;
            }
            put(plans, &sized[i].1);
            for uneven in [false, true].into_iter().take(if auto || hopeless { 1 } else { 2 }) {
                ask.uneven = uneven;
                plans.iter_mut().for_each(|p| p.mind(vec![]));
                let Some(d) = spread(plans, &ask, need) else { continue };
                let gain = d.iter().flatten().map(|d| d.gain).sum::<f64>();
                if best.as_ref().is_none_or(|b| gain > b.1 + 1.0) {
                    best = Some((d, gain, sized[i].0));
                }
                if hopeless || best.as_ref().is_some_and(|b| need - b.1 <= near) {
                    return best;
                }
            }
        }
    }
    best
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
            tracks.push(Track { frame: Frame::new(s.a, s.b), s, net, off: 0.0, partner: None, was: Was { lines: std::mem::take(&mut was[piece]), mate, meets, ..Was::default() }, piece });
        }
        let frame = Frame::new(tracks[0].s.a, tracks[0].s.b);
        if let [a, b] = &mut tracks[..] {
            let e = frame.local(b.s.a).1;
            (a.off, b.off) = (-e / 2.0, e / 2.0);
            (a.partner, b.partner) = (Some(b.s.at), Some(a.s.at));
            let line = if frame.local(b.s.a).0 <= frame.local(b.s.b).0 { Frame::new(b.s.a, b.s.b) } else { Frame::new(b.s.b, b.s.a) };
            let start = (line.local(frame.o).0, -e);
            b.frame = Frame { o: line.world(start), d: line.d };
        }
        let along = |a: Point, b: Point| {
            let (a, b) = (frame.local(a).0, frame.local(b).0);
            (a.min(b), a.max(b))
        };
        // Where every track of the pattern has straight copper to work with, and where it runs.
        let base = t.lanes.iter().zip(&at).map(|(l, i)| along(l.base[*i].a, l.base[*i].b));
        let own = base.reduce(|x, y| (x.0.min(y.0), x.1.max(y.1))).unwrap_or_default();
        let asked = want.run.map_or(own, |(a, b)| along(a, b));
        let whole = tracks.iter().map(|t| along(t.s.a, t.s.b)).reduce(|x, y| (x.0.max(y.0), x.1.min(y.1))).unwrap_or_default();
        let partner = tracks.get(1).map(|t| (&t.s, t.net));
        let (free, joints) = stretch(flat, ix, &tracks[0].s, tracks[0].net, partner, whole, (asked.0 + asked.1) / 2.0);
        let run = (asked.0.clamp(free.0, free.1), asked.1.clamp(free.0, free.1));
        if want.run.is_some() && run.1 - run.0 < tracks[0].s.width as f64 {
            let [a, b] = [free.0, free.1].map(|x| frame.world((x, 0.0))).map(|p| format!("[{}, {}]", mm(p.x as f64), mm(p.y as f64)));
            let why = joints.first().map_or(String::new(), |j| format!(", as {}", j.what));
            return Err(format!("`from` and `to` leave no run on the straight track of tuning pattern {id}, which is free from {a} to {b}{why}: give points on that part, further apart, or delete the pattern (pcb.tuning.delete) and tune the other track"));
        }
        // The old bumps: which side they start on, and from where to where.
        let bumps: Vec<(f64, f64)> = tracks[0].was.lines.iter().flat_map(|l| [l.0, l.1]).map(|p| frame.local(p)).filter(|p| p.1.abs() > SAME).collect();
        let now = bumps.first().map_or(1.0, |p| p.1.signum());
        let old = bumps.iter().map(|p| (p.0, p.0)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let sides = want.side.map_or(vec![now, -now], |s| vec![f64::from(s)]);
        let pattern = Pattern::new(&TuneOptions::default(), tracks[0].s.width as f64, 2.0 * tracks[0].off.abs());
        // Lower than half as high as asked is not worth a bump, but in an imported pattern: those
        // have low ones where there is little room.
        let low = if t.origin.is_some() { pattern.least } else { f64::MAX };
        out.push(Plan { flat, ix, frame, pattern, middle: -tracks[0].off, tracks, run, free, old, low, sides, planned: vec![], trouble: RefCell::default() });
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
    let near = near_enough(set);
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
    let ask = Ask { ways: ways(set), both: !set.single_side && set.style == TuningStyle::Accordion, grow: t.lanes.iter().all(|l| l.base.len() == 1) && want.run.is_none() && set.clip, uneven: false, all: false };
    let sized = sizes.iter().map(|&(amplitude, space)| {
        let opts = TuneOptions { amplitude: Some(amplitude), spacing: Some(space), style: set.style.into(), ..Default::default() };
        let patterns = plans.iter().map(|p| Pattern::new(&opts, p.pattern.w, p.pattern.d)).map(|new| Pattern { least: new.least.min(tight), ..new }).collect();
        (space, patterns)
    });
    let sized: Vec<(Coord, Vec<Pattern>)> = sized.collect();
    // No use looking for the last bit of room when it is refused all the same.
    let refuse = !was_short && set.clip;
    let best = best_size(&mut plans, &sized, ask, (need, near as f64, refuse));
    let run = plans.iter().map(|p| p.run.1 - p.run.0).fold(0.0, f64::max);
    let (best, gain, space) = best.ok_or_else(|| format!("no room for a bump on this run: legs {} apart need as much straight track clear of other copper, and it has {} ({}move `from` and `to` further apart, or move what is beside it)", mm(sized.iter().map(|s| s.1[0].u).fold(f64::MAX, f64::min)), mm(run), if auto { "" } else { "lower the space or amplitude, " }))?;
    // An imported pattern can be short of its target; a change must not leave it further off.
    let after = longest + gain.round() as Coord;
    let missing = |now: Coord| aim.map_or(0, |t| (t - now).max(0));
    let refused = |now: Coord| set.clip && missing(now) > near && !was_short && (auto || want.reach || set.target != t.settings.target || now < most - NEAR);
    let short = missing(after);
    if refused(after) {
        let size = if auto { "" } else { "raise `amplitude`, lower `space`, give `size` \"auto\", " };
        return Err(format!("the bumps there is room for bring the net to {}, {} short of the {} target ({size}set `single_side` false, move `from` and `to` further apart along the track, or give `clip` false to take what fits)", mm(after as f64), mm(short as f64), mm((after + short) as f64)));
    }
    let mut settings = set.clone();
    if auto {
        (settings.amplitude, settings.space) = (best.iter().flatten().map(|d| d.h).fold(0.0, f64::max).round() as Coord, space);
    }
    let was = board.clone();
    let next = (0..t.lanes.len()).map(|k| lay(board, &plans, &best, (&t.lanes[k], &hosts[k], k), fresh)).collect();
    if let Some(x) = board.tunings.iter_mut().find(|x| x.id == id) {
        *x = Tuning { settings, lanes: next, ..t.clone() };
    }
    let nets: Vec<_> = nets.into_iter().zip(before).map(|(n, b)| (n, b, net_length(board, n))).collect();
    let now = nets.iter().map(|n| n.2).max().unwrap_or(0);
    // Copper beside the bumps can be the shorter way once they are there.
    if now < after - NEAR && refused(now) {
        *board = was;
        return Err(format!("with these bumps the net would be {}, {} short of the {} target, as it has another way round that is shorter than the one with the bumps: take that copper away, or tune it as well", mm(now as f64), mm(missing(now) as f64), mm((now + missing(now)) as f64)));
    }
    let short = set.target.map_or(0, |t| (t - now).max(0));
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
    let Track { s, net, off, frame, .. } = &plan.tracks[k];
    let mut path = best.paths[k].clone();
    // Its ends in the direction of this track: the other one of a pair may run the other way.
    let y = plan.middle + off;
    let ends = [best.outer.0, best.outer.1].map(|x| frame.world((x, y)));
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
