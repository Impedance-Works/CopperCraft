//! Drawing a tuning pattern again: the bumps on each straight piece of its run, in the room its
//! old copper had and what is free beside it.

use super::clear::{Planned, Was};
use super::fit::{gap, sizes};
use super::lay::{End, Laying, asked};
use super::old::{beside, near_enough, old_copper, radius, stay};
use super::pattern::{NEAR, SAME, Straightened, lane_length, no_pattern, straighten};
use super::search::{Ask, Drawn};
use super::shape::{Bend, Frame, Pattern};
use super::{Seg, Style, TuneOptions, segs, stretch};
use crate::index::Index;
use crate::pair::least_gap;
use coppercraft_drc::net_length;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::pcb::{Board, NetId};
use coppercraft_model::tuning::{Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use coppercraft_model::Id;
use std::cell::RefCell;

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
    /// Keep the side the bumps are on, and in turn on both only if they are now, and take what
    /// fits, even short of the target: for a change of height along a run that stays.
    pub hold: bool,
    /// The net length to end at whatever the target and `clip` say, with the bumps' size as it
    /// is: for sliding a pattern that fills its run, which would otherwise take all it finds.
    pub length: Option<Coord>,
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

/// The ways to draw a pattern's corners, best first, as [`super::shape::corner_ways`] has them:
/// those asked for, then smaller ones.
fn ways(s: &TuningSettings) -> Vec<Bend> {
    super::shape::corner_ways(s.corners, s.miter)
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
    /// Whether the pattern may go on past the run here.
    pub grows: bool,
    /// Where the old bumps start and end.
    pub old: Option<(f64, f64)>,
    /// How high the lowest bump may be, if as much as that is asked for.
    pub low: f64,
    /// The sides to try, the one the bumps are on first.
    pub sides: Vec<f64>,
    /// The old bumps go to both sides.
    pub alternates: bool,
    /// Bumps on the other pieces of the run.
    pub planned: Vec<Planned>,
    /// Where the first leg of a bump had something in the way, and on which side.
    pub trouble: RefCell<Vec<(f64, f64)>>,
}

/// Bumps on every piece of the run that together add `need`, each piece as much as it has room
/// for in proportion; none when no piece has room for one.
fn spread(plans: &mut [Plan], ask: &Ask, need: f64) -> Option<Vec<Option<Drawn>>> {
    if plans.first().is_some_and(|p| p.pattern.style == Style::Trombone) {
        return super::trombone::again(plans, ask, need);
    }
    if let [one] = plans {
        return Some(vec![Some(one.choose(ask, need)?)]);
    }
    let room: Vec<f64> = plans.iter().map(|p| p.choose(ask, f64::MAX).map_or(0.0, |d| d.gain)).collect();
    let mut out: Vec<Option<Drawn>> = plans.iter().map(|_| None).collect();
    let gain = |out: &[Option<Drawn>]| out.iter().flatten().map(|d| d.gain).sum::<f64>();
    // Twice, as a piece can have less room once the one before it has its bumps, and then over the
    // straight track before and after the run.
    let inside = Ask { grow: false, ways: ask.ways.clone(), ..*ask };
    for (again, ask) in [(false, &inside), (true, &inside), (true, ask)].into_iter().take(if ask.grow { 3 } else { 2 }) {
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
    let auto = sized.len() > 1;
    // A size that reaches the target in the run the pattern already has keeps its run.
    if auto && plans.len() == 1 && ask.grow {
        let inside = Ask { ways: ask.ways.clone(), both: ask.both, grow: false, uneven: false, all: true };
        for (space, new) in sized {
            put(plans, new);
            plans.iter_mut().for_each(|p| p.mind(vec![]));
            if let Some(d) = spread(plans, &inside, need) {
                let gain = d.iter().flatten().map(|d| d.gain).sum::<f64>();
                if need - gain <= near {
                    return Some((d, gain, *space));
                }
            }
        }
    }
    let hopeless = refuse && order.iter().all(|o| o.1 < need - near);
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
    // A trombone takes its runs from the run it is given, so without a target too.
    if set.size == TuningSize::Auto && (set.style == TuningStyle::Trombone || set.clip && set.target.is_some()) { sizes(set.style.into(), width, gap) } else { vec![(set.amplitude, set.space)] }
}

fn mm(v: f64) -> String {
    format!("{:.3}mm", v / 1e6)
}

/// The straight pieces of the run of pattern `t`, taken off the board `flat`, and where its ends
/// are to be when that is asked for.
fn plans<'a>(board: &Board, (flat, ix): (&'a Board, &'a Index), t: &Tuning, hosts: &[Straightened], (want, meets): (&Redraw, bool)) -> Result<(Vec<Plan<'a>>, [Option<End>; 2]), String> {
    let id = t.id.0;
    let mut at = beside(t);
    let ends = want.run.zip(t.lanes[0].base.first()).map(|(run, s)| asked(&hosts[0].lines, run, s.width as f64));
    if let Some([a, b]) = ends {
        at.retain(|p| (a.0..=b.0).contains(&p[0]));
    }
    // What is left of the run goes along the pieces of the other track in order as well.
    if ends.is_some() && !at.is_sorted_by(|p, q| p.last() < q.last()) && !at.is_sorted_by(|p, q| p.last() > q.last()) {
        at.clear();
    }
    let mut was: Vec<_> = t.lanes.iter().zip(hosts).map(|(l, h)| old_copper(board, l, &h.leads)).collect();
    let single = t.lanes.iter().all(|l| l.base.len() == 1);
    let mut out: Vec<Plan> = vec![];
    // Why there is no run left, until a piece has some.
    let mut nothing = None;
    let count = at.len();
    for (n, at) in at.iter().enumerate() {
        let mut tracks = vec![];
        for (k, (h, was)) in hosts.iter().zip(&mut was).enumerate() {
            let piece = at[k];
            let track = *h.tracks.get(piece).ok_or_else(|| no_pattern(board, t.id))?;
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
        let base = t.lanes.iter().zip(at).map(|(l, i)| along(l.base[*i].a, l.base[*i].b));
        let own = base.reduce(|x, y| (x.0.min(y.0), x.1.max(y.1))).unwrap_or_default();
        let from = ends.and_then(|e| e[0].1.filter(|_| e[0].0 == at[0]));
        let to = ends.and_then(|e| e[1].1.filter(|_| e[1].0 == at[0]));
        let asked = (from.unwrap_or(own.0), to.unwrap_or(own.1));
        let whole = tracks.iter().map(|t| along(t.s.a, t.s.b)).reduce(|x, y| (x.0.max(y.0), x.1.min(y.1))).unwrap_or_default();
        let partner = tracks.get(1).map(|t| (&t.s, t.net));
        let (free, joints) = stretch(flat, ix, &tracks[0].s, tracks[0].net, partner, whole, (asked.0 + asked.1) / 2.0);
        let run = (asked.0.clamp(free.0, free.1), asked.1.clamp(free.0, free.1));
        if run.1 - run.0 >= tracks[0].s.width as f64 {
            nothing = Some(None);
        } else if want.run.is_some() && nothing.is_none() {
            let [a, b] = [free.0, free.1].map(|x| frame.world((x, 0.0))).map(|p| format!("[{}, {}]", mm(p.x as f64), mm(p.y as f64)));
            let why = joints.first().map_or(String::new(), |j| format!(", as {}", j.what));
            nothing = Some(Some(format!("`from` and `to` leave no run on the straight track of tuning pattern {id}, which is free from {a} to {b}{why}: give points on that part, further apart, or delete the pattern (pcb.tuning.delete) and tune the other track")));
        }
        // The old bumps: which side they start on, and from where to where.
        let bumps: Vec<(f64, f64)> = tracks[0].was.lines.iter().flat_map(|l| [l.0, l.1]).map(|p| frame.local(p)).filter(|p| p.1.abs() > SAME).collect();
        // A trombone starts on the side its first step goes to, whichever way it is listed.
        let lead = if t.settings.style == TuningStyle::Trombone { bumps.iter().min_by(|a, b| a.0.total_cmp(&b.0)) } else { bumps.first() };
        let now = lead.map_or(1.0, |p| p.1.signum());
        let old = bumps.iter().map(|p| (p.0, p.0)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let w = tracks[0].s.width as f64;
        let grows = single || n == 0 && free.0 < run.0 - w || n + 1 == count && free.1 > run.1 + w;
        let sides = want.side.map_or(if want.hold { vec![now] } else { vec![now, -now] }, |s| vec![f64::from(s)]);
        let alternates = want.hold && [now, -now].iter().all(|side| bumps.iter().any(|p| p.1 * side > SAME));
        let pattern = Pattern::new(&TuneOptions::default(), tracks[0].s.width as f64, 2.0 * tracks[0].off.abs());
        // Lower than half as high as asked is not worth a bump, but in an imported pattern: those
        // have low ones where there is little room.
        let low = if t.origin.is_some() { pattern.least } else { f64::MAX };
        out.push(Plan { flat, ix, frame, pattern, middle: -tracks[0].off, tracks, run, free, grows, old, low, sides, alternates, planned: vec![], trouble: RefCell::default() });
    }
    if out.is_empty() {
        return Err(format!("the two tracks of tuning pattern {id} do not run side by side, so it cannot be drawn again: turn it into tracks (pcb.tuning.convert), or delete it (pcb.tuning.delete) and tune the pair"));
    }
    if let Some(Some(why)) = nothing {
        return Err(why);
    }
    let last = out.len() - 1;
    let end = |e: usize, p: usize, x: f64| ends.map(|a| (p, (a[e].0 == at[p][0] && a[e].1.is_some()).then_some(x)));
    let ends = [end(0, 0, out[0].run.0), end(1, last, out[last].run.1)];
    Ok((out, ends))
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

/// Whether the size given for a trombone holds three runs, no closer than the clearance rule.
fn trombone_fits(board: &Board, t: &Tuning, set: &TuningSettings) -> Result<(), String> {
    let Some((net, layer)) = t.lanes.first().and_then(|l| board.lane_on(l)) else { return Ok(()) };
    let ix = Index::new(board);
    let (Some(net), Some(layer), Some(s)) = (net, ix.world.layer_pos(layer), t.lanes[0].base.first()) else { return Ok(()) };
    let least = gap(board, &ix, net, layer);
    if set.space + (SAME as Coord) < least {
        return Err(format!("the runs of a trombone would be {} apart, under the clearance rule's {}: raise `space`", mm(set.space as f64), mm(least as f64)));
    }
    let apart = t.lanes.get(1).and_then(|l| l.base.first()).map_or(0, |m| {
        let (dx, dy) = ((s.b.x - s.a.x) as f64, (s.b.y - s.a.y) as f64);
        (((m.a.x - s.a.x) as f64 * dy - (m.a.y - s.a.y) as f64 * dx).abs() / dx.hypot(dy).max(1.0)).round() as Coord
    });
    let u = set.space + s.width + apart;
    let narrowest = if set.single_side { 2 * u } else { u };
    if set.amplitude + apart / 2 < narrowest {
        return Err(format!("a trombone has at least three runs {} apart, so it stands out at least {}: raise `amplitude` to that or lower `space`", mm(set.space as f64), mm((narrowest - apart / 2) as f64)));
    }
    Ok(())
}

/// Take the bumps of pattern `t` off and draw new ones.
fn draw_again(board: &mut Board, t: &Tuning, (want, meets): (&Redraw, bool), fresh: &mut dyn FnMut() -> Id) -> Result<Redrawn, String> {
    let (id, set) = (t.id, &want.settings);
    if set.size == TuningSize::Manual && set.style == TuningStyle::Trombone && (set.amplitude, set.space) != (0, 0) {
        trombone_fits(board, t, set)?;
    }
    if set.size == TuningSize::Manual && (set.amplitude <= 0 || set.space <= 0) || !(0.0..=TuningCorners::MOST).contains(&set.miter) {
        return Err("a tuning pattern needs an amplitude and a space above 0, and a miter from 0 to 50 percent".into());
    }
    // The board as it would be without the pattern.
    let mut flat = board.clone();
    let hosts = straighten(&mut flat, id)?;
    let ix = Index::new(&flat);
    let (mut plans, mut ends) = plans(board, (&flat, &ix), t, &hosts, (want, meets))?;
    let least = plans[0].pattern.least;
    if want.hold && (set.amplitude as f64) < least {
        return Err(format!("a bump on a track this wide cannot be lower than {}", mm(least)));
    }
    let first = &plans[0].tracks[0].s;
    let sizes = match want.length {
        Some(_) => vec![(set.amplitude, set.space)],
        None => sizes_of(set, first.width, gap(&flat, &ix, plans[0].tracks[0].net, first.layer)),
    };
    let auto = sizes.len() > 1;
    let nets: Vec<NetId> = plans[0].tracks.iter().map(|t| t.net).collect();
    let before: Vec<Coord> = nets.iter().map(|n| net_length(board, *n)).collect();
    let longest = nets.iter().map(|n| net_length(&flat, *n)).max().unwrap_or(0);
    let most = before.iter().copied().max().unwrap_or(0);
    let near = near_enough(set);
    let target = want.length.or(set.target.filter(|_| set.clip));
    // An imported pattern that is not on its target stays as long as it is until its target or
    // size is changed, and one that was short of it before may be so after.
    let came = t.origin.is_some() && set.clip == t.settings.clip && set.target == t.settings.target && !want.reach;
    let same_size = (set.size, set.amplitude, set.space) == (t.settings.size, t.settings.amplitude, t.settings.space);
    // One of ours that fills its run does too, while only its look changes.
    let looks = same_size && !want.reach && want.side.is_none() && (set.single_side, set.clip, set.target) == (t.settings.single_side, t.settings.clip, t.settings.target);
    let keeps = want.run.is_none() && if set.clip { came && same_size } else { came && same_size || looks };
    let was_short = came && target.is_some_and(|x| x > most + near);
    let aim = match target {
        // One that fills its run is as long as that made it; only a new size or run fills it again.
        None if keeps && most > longest => Some(most),
        _ => target.map(|x| if came && (same_size || x <= longest) { most } else { x }),
    };
    let need = match aim {
        Some(aim) if aim <= longest => return Err(format!("without this pattern the net is already {}, as long as the {} target: delete the pattern (pcb.tuning.delete) or give a longer target", mm(longest as f64), mm(aim as f64))),
        Some(aim) => (aim - longest) as f64,
        None => f64::MAX,
    };
    // An imported pattern can have tighter corners than ours.
    let tight = if t.origin.is_some() { radius(board, t) } else { f64::MAX };
    // The corners stay as set: smaller ones would reach further, which is not what was asked,
    // unless the ends of the run are being moved.
    let mut set_corners = ways(set);
    if want.hold || want.run.is_none() {
        set_corners.truncate(1);
    }
    let ask = Ask { ways: set_corners, both: !set.single_side && (!want.hold || t.settings.single_side || plans.iter().any(|p| p.alternates)), grow: want.run.is_none() && set.clip, uneven: false, all: false };
    let sized = sizes.iter().map(|&(amplitude, space)| {
        let opts = TuneOptions { amplitude: Some(amplitude), spacing: Some(space), style: set.style.into(), ..Default::default() };
        let patterns = plans.iter().map(|p| Pattern::new(&opts, p.pattern.w, p.pattern.d)).map(|new| Pattern { least: new.least.min(tight), ..new }).collect();
        (space, patterns)
    });
    let sized: Vec<(Coord, Vec<Pattern>)> = sized.collect();
    // No use looking for the last bit of room when it is refused all the same.
    let refuse = !want.hold && (keeps || !was_short && set.clip);
    let best = best_size(&mut plans, &sized, ask, (need, near as f64, refuse));
    let run = plans.iter().map(|p| p.run.1 - p.run.0).fold(0.0, f64::max);
    let (best, gain, space) = best.ok_or_else(|| format!("no room for a bump on this run: legs {} apart need as much straight track clear of other copper, and it has {} ({}move `from` and `to` further apart, or move what is beside it)", mm(sized.iter().map(|s| s.1[0].u).fold(f64::MAX, f64::min)), mm(run), if auto { "" } else { "lower the space or amplitude, " }))?;
    // An imported pattern can be short of its target; a change must not leave it further off.
    let after = longest + gain.round() as Coord;
    let missing = |now: Coord| aim.map_or(0, |t| (t - now).max(0));
    let refused = |now: Coord| !want.hold && missing(now) > near && (keeps || set.clip && !was_short && (auto || want.reach || set.target != t.settings.target || now < most - NEAR));
    let short = missing(after);
    if refused(after) && keeps {
        return Err(format!("drawn like this the bumps have room to bring the net to {}, {} short of the {} it is now (raise `amplitude`, lower `space`, set `single_side` false, or give the length you want as `target`)", mm(after as f64), mm(short as f64), mm((after + short) as f64)));
    }
    if refused(after) {
        let size = if auto { "" } else { "raise `amplitude`, lower `space`, give `size` \"auto\", " };
        return Err(format!("the bumps there is room for bring the net to {}, {} short of the {} target ({size}set `single_side` false, move `from` and `to` further apart along the track, or give `clip` false to take what fits)", mm(after as f64), mm(short as f64), mm((after + short) as f64)));
    }
    let mut settings = set.clone();
    if auto {
        (settings.amplitude, settings.space) = (best.iter().flatten().map(|d| d.h).fold(0.0, f64::max).round() as Coord, space);
    }
    let was = board.clone();
    // The ends of a straight pattern go where its bumps do, those round a bend only outwards.
    let single = t.lanes.iter().all(|l| l.base.len() == 1);
    let last = plans.len() - 1;
    if let Some(d) = best[0].as_ref().filter(|d| want.run.is_none() && (single || d.outer.0 < plans[0].run.0 - SAME)) {
        ends[0] = Some((0, Some(d.outer.0)));
    }
    if let Some(d) = best[last].as_ref().filter(|d| want.run.is_none() && (single || d.outer.1 > plans[last].run.1 + SAME)) {
        ends[1] = Some((last, Some(d.outer.1)));
    }
    let laying = Laying { plans: &plans, best: &best, ends };
    let next = (0..t.lanes.len()).map(|k| laying.lay(board, (&t.lanes[k], &hosts[k], k), fresh)).collect();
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
