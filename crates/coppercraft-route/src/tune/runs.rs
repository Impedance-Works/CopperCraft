//! Choosing one legal straight run of track to lengthen for length matching.
//!
//! Selection never changes the board: it gathers straight runs, splits them at branches, pads and
//! vias, asks the real tuning code (`tune_fitted` / `tune_pair`) how much length a run has room
//! for, and ranks the runs that can reach the target.

use super::fit::{gap as track_gap, sizes};
use super::pattern::NEAR;
use super::shape::{Frame, Pattern};
use super::fit::fitted_on;
use super::{Along, Joint, PatternOptions, Seg, Style, TuneOptions, Tuned, free, joints, on, pair_on, segs};
use crate::index::Index;
use coppercraft_drc::net_length;
use coppercraft_geom::{Coord, Point, distance_to_segment};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Kind, Layer, NetId};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BTreeSet;

/// One legal straight run that can add enough length to reach the target.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    /// The existing straight track to lengthen (its stable board id).
    pub track: Id,
    /// The copper layer of the track.
    pub layer: Layer,
    /// Two points on the track that bound the run, clear of branches, pads and vias.
    pub range: (Point, Point),
    /// The most extra length the run can legally add, in nanometres.
    pub room: Coord,
    /// Distance from the site to the run, in nanometres; 0 when there is no site.
    pub distance: Coord,
    /// The chosen run's distance when nearer runs had no room and this one was chosen instead.
    pub fallback_distance: Option<Coord>,
    /// Nearer runs that were skipped for want of room, nearest first, with why.
    pub no_room: Vec<NoRoom>,
}

impl Run {
    /// The run as the interactive tuning command takes it, bumps tried on both sides.
    pub fn along(&self) -> Along {
        Along { track: self.track, from: self.range.0, to: self.range.1, side: None }
    }
}

/// Which way a route runs through the site, to prefer the run after a bend when two are equally
/// near. The stored endpoint order of the board's tracks does not matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteDirection {
    /// The route runs from `from` towards `to`; the points only need to give that direction.
    Route { from: Point, to: Point },
    /// The downstream track `track`, with its endpoints ordered from `from` (upstream) to `to`
    /// (downstream).
    Downstream { track: Id, from: Point, to: Point },
}

impl RouteDirection {
    /// A route direction, from an upstream point towards a downstream point.
    pub fn route(from: Point, to: Point) -> RouteDirection {
        RouteDirection::Route { from, to }
    }

    /// The downstream track `track`, with its endpoints ordered from upstream to downstream.
    pub fn downstream(track: Id, from: Point, to: Point) -> RouteDirection {
        RouteDirection::Downstream { track, from, to }
    }

    fn points(self) -> (Point, Point) {
        match self {
            RouteDirection::Route { from, to } | RouteDirection::Downstream { from, to, .. } => (from, to),
        }
    }

    fn downstream_track(self) -> Option<Id> {
        match self {
            RouteDirection::Downstream { track, .. } => Some(track),
            RouteDirection::Route { .. } => None,
        }
    }
}

/// A straight run that could not add enough length to reach the target.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NoRoom {
    pub track: Id,
    pub layer: Layer,
    pub distance: Coord,
    /// What the clearance, joint or length checks found, in plain words.
    pub reason: String,
}

#[derive(Debug, Clone)]
struct Candidate {
    track: Id,
    layer: Layer,
    range: (Point, Point),
    distance: Coord,
    same_layer: bool,
    forward: bool,
    width: Coord,
    gap: f64,
}

/// Reusable run selection for one unchanged board, borrowing it and owning its obstacle index.
///
/// Build one selector and call [`RunSelector::select`] or [`RunSelector::select_directed`] for
/// each net, so picks for the same board share one index. The borrow keeps the board unchanged
/// while the selector lives; after changing the board, build a new selector.
pub struct RunSelector<'a> {
    board: &'a Board,
    ix: Index,
}

impl<'a> RunSelector<'a> {
    /// Build a selector and its index for `board`; the board must not change while it is used.
    pub fn new(board: &'a Board) -> RunSelector<'a> {
        RunSelector { board, ix: Index::new(board) }
    }

    /// [`select_run`] using this selector's index.
    pub fn select(&self, net: NetId, partner: Option<NetId>, site: Option<(Point, Layer)>, target: Coord, opts: &TuneOptions) -> Result<Run, String> {
        self.select_directed(net, partner, site, target, opts, None)
    }

    /// [`select_run_directed`] using this selector's index.
    pub fn select_directed(
        &self,
        net: NetId,
        partner: Option<NetId>,
        site: Option<(Point, Layer)>,
        target: Coord,
        opts: &TuneOptions,
        direction: Option<RouteDirection>,
    ) -> Result<Run, String> {
        let board = self.board;
        let ix = &self.ix;
        let name = board.net_name(net).unwrap_or("?").to_string();
        let before = net_length(board, net);
        if before == 0 {
            return Err(format!("{name} has no tracks to tune (route it first)"));
        }
        let mut theirs = 0;
        let need = match partner {
            Some(other) => {
                if other == net {
                    return Err(format!("{name} cannot be its own partner net"));
                }
                let oname = board.net_name(other).unwrap_or("?");
                theirs = net_length(board, other);
                if theirs == 0 {
                    return Err(format!("{oname} has no tracks to tune (route both nets first)"));
                }
                let longest = before.max(theirs);
                if target <= longest {
                    return Err(format!(
                        "{name} and {oname} are {} and {}, already at the {} target (pair tuning lengthens both; give a longer target, or even the two with skew tuning)",
                        millimetres(before as f64),
                        millimetres(theirs as f64),
                        millimetres(target as f64)
                    ));
                }
                (target - longest) as f64
            }
            None => {
                if target < before {
                    return Err(format!(
                        "{name} is already {}, longer than the {} target (tuning only adds length: shorten the route, or tune the other net up to this one)",
                        millimetres(before as f64),
                        millimetres(target as f64)
                    ));
                }
                if target == before {
                    return Err(format!("{name} is already at the {} target (nothing to match)", millimetres(target as f64)));
                }
                (target - before) as f64
            }
        };
        let candidates = candidates(board, ix, net, partner, site, direction);
        if candidates.is_empty() {
            return Err(format!("{name} has no straight track run clear of joints to tune"));
        }
        let inter = partner.is_some() || site.is_none();
        let intra = !inter;
        let copper = board.stack.copper_count().max(2);
        let nets = Nets { own: (net, before), other: partner.map(|other| (other, theirs)) };
        // How much more a run takes, or why it is no use.
        let room_of = |c: &Candidate| -> Result<Coord, String> {
            #[cfg(test)]
            MEASURED.set(MEASURED.get() + 1);
            if intra && !c.same_layer {
                let clicked = site.map_or(c.layer, |(_, l)| l);
                return Err(format!(
                    "track {} is on {}, not on the clicked {} (pick a run on the clicked layer)",
                    c.track.0,
                    c.layer.title(copper),
                    clicked.title(copper)
                ));
            }
            let room = match nets.other {
                Some(other) => room_pair(board, ix, [nets.own, other], c, opts),
                None => room_single(board, ix, nets.own, c, opts),
            }?;
            if room as f64 >= need {
                return Ok(room);
            }
            Err(format!(
                "no room on track {} for the match: room for {} more, {} short of the {} target",
                c.track.0,
                millimetres(room as f64),
                millimetres((need - room as f64).max(0.0)),
                millimetres(target as f64)
            ))
        };
        let mut rest = candidates;
        if intra {
            rest.sort_by_key(|c| (c.distance, !c.forward));
        }
        let mut chosen: Option<(Candidate, Coord)> = None;
        let mut bad: Vec<(Candidate, NoRoom)> = vec![];
        // Within a pair's skew the nearest run that fits wins, ahead of the site before behind it,
        // so no run further on is measured. The other kinds take the most room, of all of them.
        while chosen.is_none() && !rest.is_empty() {
            let first = (rest[0].distance, rest[0].forward);
            let len = if intra { rest.iter().take_while(|c| (c.distance, c.forward) == first).count() } else { rest.len() };
            let mut enough = vec![];
            for c in rest.drain(..len) {
                match room_of(&c) {
                    Ok(room) => enough.push((c, room)),
                    Err(reason) => bad.push(reject(c, reason)),
                }
            }
            if intra {
                enough.sort_by_key(|(c, room)| intra_key(c, *room));
            } else {
                enough.sort_by_key(|(c, room)| inter_key(c, *room, site));
            }
            for (c, room) in enough {
                // Past the choice only a nearer run matters: why it was passed over is reported.
                if chosen.as_ref().is_some_and(|(best, _)| c.distance >= best.distance || priority(&c, site) >= priority(best, site)) {
                    continue;
                }
                // Confirm the exact target still fits this run, not just the probe.
                match exact_fit(board, ix, &nets, &c, target, opts) {
                    Ok(()) => {
                        chosen.get_or_insert((c, room));
                    }
                    Err(reason) => bad.push(reject(c, reason)),
                }
            }
        }
        let Some((chosen, room)) = chosen else {
            bad.sort_by_key(|(c, _)| priority(c, site));
            let reasons: Vec<String> = bad.iter().take(4).map(|(_, r)| r.reason.clone()).collect();
            let more = if bad.len() > reasons.len() { format!(" (and {} more)", bad.len() - reasons.len()) } else { String::new() };
            return Err(format!("no room to match {name} to {}: {}{more}", millimetres(target as f64), reasons.join("; ")));
        };
        let chosen_priority = priority(&chosen, site);
        let mut skipped: Vec<(Candidate, NoRoom)> = bad.into_iter().filter(|(c, _)| priority(c, site) < chosen_priority && c.distance < chosen.distance).collect();
        skipped.sort_by_key(|(c, _)| priority(c, site));
        let fallback_distance = (!skipped.is_empty()).then_some(chosen.distance);
        let no_room: Vec<NoRoom> = skipped.into_iter().map(|(_, r)| r).collect();
        Ok(Run { track: chosen.track, layer: chosen.layer, range: chosen.range, room, distance: chosen.distance, fallback_distance, no_room })
    }
}

/// Pick the best legal straight run of `net` to lengthen to `target`.
///
/// With a single net and a `site`, only runs on the site's layer are considered: the nearest run
/// that can reach the target is chosen (ahead of the site when equally near), falling back to a
/// further run when nearer ones have no room. Without a site, or with a `partner`, the run with
/// the most usable room wins; with a partner the pair is tuned together by `tune_pair`, keeping
/// its gap and skew. `site` is only a preference for ranking a pair; the returned `range` is the
/// full legal run on its stable `track`.
///
/// `opts.along` is ignored and replaced by the selected run. `opts.target` is ignored in favour of
/// the `target` argument. Nothing is mutated.
pub fn select_run(board: &Board, net: NetId, partner: Option<NetId>, site: Option<(Point, Layer)>, target: Coord, opts: &TuneOptions) -> Result<Run, String> {
    RunSelector::new(board).select(net, partner, site, target, opts)
}

/// [`select_run`], with the route's direction or its ordered downstream track, so an equal-distance
/// run after a bend wins regardless of how the board stores its track endpoints or their ids.
pub fn select_run_directed(
    board: &Board,
    net: NetId,
    partner: Option<NetId>,
    site: Option<(Point, Layer)>,
    target: Coord,
    opts: &TuneOptions,
    direction: Option<RouteDirection>,
) -> Result<Run, String> {
    RunSelector::new(board).select_directed(net, partner, site, target, opts, direction)
}

fn reject(c: Candidate, reason: String) -> (Candidate, NoRoom) {
    let no = NoRoom { track: c.track, layer: c.layer, distance: c.distance, reason };
    (c, no)
}

/// The two ends of a range, to put ranges in order.
type RangeKey = (Coord, Coord, Coord, Coord);

fn range_order(c: &Candidate) -> RangeKey {
    let (a, b) = c.range;
    (a.x, a.y, b.x, b.y)
}

fn priority(c: &Candidate, site: Option<(Point, Layer)>) -> (u8, Coord, Id, RangeKey) {
    (u8::from(site.is_some() && !c.same_layer), c.distance, c.track, range_order(c))
}

fn intra_key(c: &Candidate, room: Coord) -> (Coord, u8, Reverse<Coord>, Id, RangeKey) {
    (c.distance, u8::from(!c.forward), Reverse(room), c.track, range_order(c))
}

fn inter_key(c: &Candidate, room: Coord, site: Option<(Point, Layer)>) -> (Reverse<Coord>, u8, Coord, Id, RangeKey) {
    let (layer_penalty, distance, track, range) = priority(c, site);
    (Reverse(room), layer_penalty, distance, track, range)
}

fn ahead(s: &Seg, p: Point, range: (Point, Point), direction: Option<RouteDirection>) -> bool {
    let (from, to) = direction.map_or((s.a, s.b), RouteDirection::points);
    let mid_x = (range.0.x as i128 + range.1.x as i128) / 2;
    let mid_y = (range.0.y as i128 + range.1.y as i128) / 2;
    let dot = (to.x as i128 - from.x as i128) * (mid_x - p.x as i128)
        + (to.y as i128 - from.y as i128) * (mid_y - p.y as i128);
    dot >= 0
}

fn candidates(board: &Board, ix: &Index, net: NetId, partner: Option<NetId>, site: Option<(Point, Layer)>, direction: Option<RouteDirection>) -> Vec<Candidate> {
    let own = segs(board, ix, net);
    let others = partner.map(|p| segs(board, ix, p));
    let mut out = vec![];
    for s in &own {
        let (q, gap) = match (partner, &others) {
            (Some(p), Some(v)) => match partner_beside(s, v) {
                Some((q, e)) => (Some((q, p)), e),
                None => (None, 0.0),
            },
            _ => (None, 0.0),
        };
        let l = s.a.distance(s.b);
        for (lo, hi) in run_spans(board, ix, s, net, q) {
            let (lo, hi) = (lo.clamp(0.0, l), hi.clamp(0.0, l));
            if hi <= lo {
                continue;
            }
            let mut range = (on(s, lo), on(s, hi));
            if range.0 == range.1 {
                continue;
            }
            let layer = ix.world.layers[s.layer];
            let same_layer = site.is_none_or(|(_, l)| l == layer);
            let intra = partner.is_none() && site.is_some();
            let forward = match site {
                Some((p, _)) if intra => {
                    if p.distance(range.1) < p.distance(range.0) {
                        range = (range.1, range.0);
                    }
                    let named = direction.and_then(RouteDirection::downstream_track);
                    named == Some(s.id) || ahead(s, p, range, direction)
                }
                _ => true,
            };
            let distance = site.map_or(0, |(p, _)| distance_to_segment(p, range.0, range.1).round() as Coord);
            out.push(Candidate { track: s.id, layer, range, distance, same_layer, forward, width: s.width, gap });
        }
    }
    out
}

/// The partner track beside `s`: parallel on the same layer, overlapping, nearest, with its offset.
fn partner_beside<'a>(s: &Seg, others: &'a [Seg]) -> Option<(&'a Seg, f64)> {
    let l = s.a.distance(s.b);
    if l <= 0.0 {
        return None;
    }
    let dir = ((s.b.x - s.a.x) as f64 / l, (s.b.y - s.a.y) as f64 / l);
    let near = |q: &Seg| {
        let ql = q.a.distance(q.b);
        if ql <= 0.0 || q.layer != s.layer {
            return None;
        }
        let qd = ((q.b.x - q.a.x) as f64 / ql, (q.b.y - q.a.y) as f64 / ql);
        if (dir.0 * qd.1 - dir.1 * qd.0).abs() > 1e-3 {
            return None;
        }
        let at = |p: Point| ((p.x - s.a.x) as f64 * dir.0 + (p.y - s.a.y) as f64 * dir.1, -(p.x - s.a.x) as f64 * dir.1 + (p.y - s.a.y) as f64 * dir.0);
        let ((ta, e), (tb, _)) = (at(q.a), at(q.b));
        let overlap = ta.max(tb).min(l) - ta.min(tb).max(0.0);
        (overlap > 0.0 && e.abs() < 10.0 * (s.width + q.width) as f64).then_some(e.abs())
    };
    others.iter().filter_map(|q| near(q).map(|e| (e, q))).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(e, q)| (q, e))
}

/// The stretches of `s` free of its own joints and, for a pair, of the partner's joints too,
/// inside the stretch where both tracks overlap.
fn run_spans(board: &Board, ix: &Index, s: &Seg, net: NetId, partner: Option<(&Seg, NetId)>) -> Vec<(f64, f64)> {
    let l = s.a.distance(s.b);
    let frame = Frame::new(s.a, s.b);
    let mut taken = joints(board, ix, s, net);
    let (lo, hi) = match partner {
        Some((q, qn)) => {
            let ((ta, _), (tb, _)) = (frame.local(q.a), frame.local(q.b));
            taken.extend(joints(board, ix, q, qn).into_iter().map(|j| {
                let (a, b) = (frame.local(on(q, j.lo)).0, frame.local(on(q, j.hi)).0);
                Joint { lo: a.min(b), hi: a.max(b), what: j.what }
            }));
            (ta.min(tb).max(0.0), ta.max(tb).min(l))
        }
        None => (0.0, l),
    };
    let (lo, hi) = (lo.clamp(0.0, l), hi.clamp(0.0, l));
    if hi > lo {
        free(lo, hi, &taken)
            .into_iter()
            .filter_map(|(a, b)| {
                let (a, b) = (a.clamp(0.0, l), b.clamp(0.0, l));
                (b > a).then_some((a, b))
            })
            .collect()
    } else {
        vec![]
    }
}

fn probe_options(c: &Candidate, base: &TuneOptions, target: Coord) -> TuneOptions {
    TuneOptions { along: Some(Along { track: c.track, from: c.range.0, to: c.range.1, side: None }), target, ..base.clone() }
}

/// A target beyond the most this run can add at this bump size, so tuning draws as many bumps as
/// fit instead of stopping just on a target. Bounded by the run's own length and bump geometry.
fn probe_target(before: Coord, c: &Candidate, opts: &TuneOptions) -> Coord {
    let span = c.range.0.distance(c.range.1);
    let p = Pattern::new(opts, c.width as f64, c.gap);
    let k = p.fit(span).max(1) as f64;
    let each = 4.0 * p.amp + 4.0 * p.u + 8.0 * p.d + 32.0;
    let extra = (k * each).ceil().max(1.0) as Coord;
    before.saturating_add(extra)
}

#[cfg(test)]
thread_local! {
    /// How many runs this thread has measured the room of.
    static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The net tuned and, for a pair, its partner, each with its length.
struct Nets {
    own: (NetId, Coord),
    other: Option<(NetId, Coord)>,
}

fn fitted(board: &Board, ix: &Index, net: (NetId, Coord), opts: &TuneOptions) -> Result<Tuned, String> {
    fitted_on(board, ix, net, opts, &PatternOptions::from_options(opts)).map(|(t, _)| t)
}

fn probe_single(board: &Board, ix: &Index, net: (NetId, Coord), c: &Candidate, base: &TuneOptions, target: Coord) -> Result<Coord, String> {
    fitted(board, ix, net, &probe_options(c, base, target)).map(|t| (t.after - t.before).max(0))
}

fn probe_pair(board: &Board, ix: &Index, pair: [(NetId, Coord); 2], c: &Candidate, base: &TuneOptions, target: Coord) -> Result<Coord, String> {
    let o = probe_options(c, base, target);
    let tuned = pair_on(board, ix, pair, &o, &PatternOptions::from_options(&o))?;
    Ok(tuned.iter().map(|t| (t.after - t.before).max(0)).min().unwrap_or(0))
}

fn room_single(board: &Board, ix: &Index, (net, before): (NetId, Coord), c: &Candidate, opts: &TuneOptions) -> Result<Coord, String> {
    if opts.amplitude.is_some() || opts.spacing.is_some() {
        let room = probe_single(board, ix, (net, before), c, opts, probe_target(before, c, opts)).map_err(|e| format!("no room on track {}: {e}", c.track.0))?;
        return (room > 0).then_some(room).ok_or_else(|| format!("no room on track {}: no bump fits in this run", c.track.0));
    }
    let mut best = 0;
    let mut why = None;
    for (amp, space) in single_sizes(board, ix, net, opts.style) {
        let o = TuneOptions { amplitude: Some(amp), spacing: Some(space), ..opts.clone() };
        match probe_single(board, ix, (net, before), c, &o, probe_target(before, c, &o)) {
            Ok(room) => best = best.max(room),
            Err(e) => {
                if why.is_none() {
                    why = Some(e);
                }
            }
        }
    }
    if best > 0 {
        Ok(best)
    } else {
        Err(format!("no room on track {}: {}", c.track.0, why.unwrap_or_else(|| "no bump fits in this run".into())))
    }
}

fn room_pair(board: &Board, ix: &Index, pair: [(NetId, Coord); 2], c: &Candidate, opts: &TuneOptions) -> Result<Coord, String> {
    let [(net, before), (other, theirs)] = pair;
    let longest = before.max(theirs);
    if opts.amplitude.is_some() || opts.spacing.is_some() {
        let room = probe_pair(board, ix, pair, c, opts, probe_target(longest, c, opts)).map_err(|e| format!("no room on track {}: {e}", c.track.0))?;
        return (room > 0).then_some(room).ok_or_else(|| format!("no room on track {}: no pair bump fits in this run", c.track.0));
    }
    let mut best = 0;
    let mut why = None;
    for (amp, space) in pair_sizes(board, ix, net, other, opts.style) {
        let o = TuneOptions { amplitude: Some(amp), spacing: Some(space), ..opts.clone() };
        match probe_pair(board, ix, pair, c, &o, probe_target(longest, c, &o)) {
            Ok(room) => best = best.max(room),
            Err(e) => {
                if why.is_none() {
                    why = Some(e);
                }
            }
        }
    }
    if best > 0 {
        Ok(best)
    } else {
        Err(format!("no room on track {}: {}", c.track.0, why.unwrap_or_else(|| "no pair bump fits in this run".into())))
    }
}

fn exact_fit(board: &Board, ix: &Index, nets: &Nets, c: &Candidate, target: Coord, opts: &TuneOptions) -> Result<(), String> {
    let o = TuneOptions { along: Some(Along { track: c.track, from: c.range.0, to: c.range.1, side: None }), target, ..opts.clone() };
    let why = |e: String| format!("no room on track {} for the {} target: {e}", c.track.0, millimetres(target as f64));
    let fitted = match nets.other {
        Some(other) => {
            let tuned = pair_on(board, ix, [nets.own, other], &o, &PatternOptions::from_options(&o)).map_err(&why)?;
            let [a, b] = tuned.as_slice() else { return Err(why("pair tuning did not return both nets".into())) };
            fit_pair((a.before, a.after), (b.before, b.after), target)
        }
        None => match fitted(board, ix, nets.own, &o) {
            Ok(t) => fit_target(t.before, t.after, target),
            Err(e) => return Err(why(e)),
        },
    };
    fitted.map_err(why)
}

fn fit_target(before: Coord, after: Coord, target: Coord) -> Result<(), String> {
    if after <= before {
        return Err(format!("bumps added no length ({} -> {})", millimetres(before as f64), millimetres(after as f64)));
    }
    if after < target {
        let short = target - after;
        return (short <= NEAR).then_some(()).ok_or_else(|| format!("bumps only reach {}, {} short", millimetres(after as f64), millimetres(short as f64)));
    }
    let over = after - target;
    (over <= NEAR).then_some(()).ok_or_else(|| format!("bumps reach {}, {} over the {} target", millimetres(after as f64), millimetres(over as f64), millimetres(target as f64)))
}

fn fit_pair(a: (Coord, Coord), b: (Coord, Coord), target: Coord) -> Result<(), String> {
    if a.1 <= a.0 || b.1 <= b.0 {
        return Err(format!(
            "pair bumps must add length to both nets ({} -> {} and {} -> {})",
            millimetres(a.0 as f64),
            millimetres(a.1 as f64),
            millimetres(b.0 as f64),
            millimetres(b.1 as f64)
        ));
    }
    let before_skew = (a.0 - b.0).abs();
    let after_skew = (a.1 - b.1).abs();
    if after_skew > before_skew.saturating_add(NEAR) {
        return Err(format!(
            "pair bumps worsened skew from {} to {} ({} -> {} and {} -> {})",
            millimetres(before_skew as f64),
            millimetres(after_skew as f64),
            millimetres(a.0 as f64),
            millimetres(a.1 as f64),
            millimetres(b.0 as f64),
            millimetres(b.1 as f64)
        ));
    }
    fit_target(a.0.max(b.0), a.1.max(b.1), target)
}

fn single_sizes(board: &Board, ix: &Index, net: NetId, style: Style) -> Vec<(Coord, Coord)> {
    let tracks = || board.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| if let Kind::Track { width, layer, .. } = i.kind { Some((width, layer)) } else { None });
    let width = tracks().map(|t| t.0).max().unwrap_or(0);
    let gap = tracks().filter_map(|t| ix.world.layer_pos(t.1)).collect::<BTreeSet<_>>().into_iter().map(|l| track_gap(board, ix, net, l)).max().unwrap_or(0);
    sizes(style, width, gap)
}

fn pair_sizes(board: &Board, ix: &Index, net: NetId, other: NetId, style: Style) -> Vec<(Coord, Coord)> {
    let width = board
        .items
        .iter()
        .filter(|i| i.net == Some(net) || i.net == Some(other))
        .filter_map(|i| if let Kind::Track { width, .. } = i.kind { Some(width) } else { None })
        .max()
        .unwrap_or(0);
    let layers: BTreeSet<usize> = board
        .items
        .iter()
        .filter(|i| i.net == Some(net) || i.net == Some(other))
        .filter_map(|i| if let Kind::Track { layer, .. } = i.kind { ix.world.layer_pos(layer) } else { None })
        .collect();
    let gap = layers.into_iter().map(|l| track_gap(board, ix, net, l).max(track_gap(board, ix, other, l))).max().unwrap_or(0);
    sizes(style, width, gap)
}

fn millimetres(v: f64) -> String {
    format!("{:.3}mm", v / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::pcb;
    use crate::tune_pair;

    fn board() -> Board {
        Board { nets: vec![pcb::Net { name: "A".into() }, pcb::Net { name: "B".into() }], ..Default::default() }
    }

    fn track_on(b: &mut Board, id: u64, net: u32, layer: Layer, a: Point, e: Point) {
        b.items.push(pcb::Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer, a, b: e, width: mm(0.2) } }.into());
    }

    fn track(b: &mut Board, id: u64, net: u32, a: Point, e: Point) {
        track_on(b, id, net, pcb::Layer::Copper(0), a, e);
    }

    fn clearance(b: &mut Board, gap: &str) {
        let mut r = pcb::Rule::new(pcb::RuleKind::Clearance, "Clearance", 1);
        r.set_gap(gap);
        b.rules.push(r);
    }

    fn opts() -> TuneOptions {
        TuneOptions { amplitude: Some(mm(0.5)), spacing: Some(mm(0.3)), ..Default::default() }
    }

    fn site() -> (Point, Layer) {
        (pt(mm(1.0), 0), pcb::Layer::Copper(0))
    }

    #[test]
    fn the_runs_of_a_search_share_the_selectors_index() {
        let mut b = board();
        for (id, y) in [(1, 0), (2, mm(5.0)), (3, mm(10.0))] {
            track(&mut b, id, 0, pt(0, y), pt(mm(20.0), y));
        }
        let selector = RunSelector::new(&b);
        let (built, measured) = (crate::index::BUILT.get(), MEASURED.get());
        selector.select(NetId(0), None, None, mm(62.0), &TuneOptions::default()).unwrap();
        assert_eq!(MEASURED.get() - measured, 3);
        assert_eq!(crate::index::BUILT.get(), built);
    }

    #[test]
    fn a_search_within_a_pairs_skew_stops_at_the_nearest_run_that_fits() {
        let mut b = board();
        for (id, y) in [(1, 0), (2, mm(5.0)), (3, mm(10.0))] {
            track(&mut b, id, 0, pt(0, y), pt(mm(20.0), y));
        }
        let measured = MEASURED.get();
        let run = select_run(&b, NetId(0), None, Some(site()), mm(62.0), &opts()).unwrap();
        assert_eq!(run.track, Id(1));
        assert_eq!(MEASURED.get() - measured, 1);
    }

    /// A shared index gives each run what a new index of the board gives it, whatever was asked of
    /// it before.
    #[test]
    fn a_shared_index_answers_like_a_new_one() {
        let mut b = board();
        clearance(&mut b, "0.2mm");
        for (id, y) in [(1, 0), (2, mm(8.0))] {
            track(&mut b, id, 0, pt(0, y), pt(mm(20.0), y));
        }
        for (id, y) in [(10, mm(0.8)), (11, -mm(0.8)), (12, mm(9.5))] {
            track(&mut b, id, 1, pt(0, y), pt(mm(20.0), y));
        }
        let shared = Index::new(&b);
        let net = (NetId(0), net_length(&b, NetId(0)));
        for round in 0..2 {
            for id in [1, 2] {
                let along = Some(Along { track: Id(id), from: pt(0, 0), to: pt(mm(20.0), mm(8.0)), side: None });
                for o in [opts(), TuneOptions::default()] {
                    let o = TuneOptions { along, target: net.1 + mm(2.0), ..o };
                    assert_eq!(fitted(&b, &shared, net, &o), fitted(&b, &Index::new(&b), net, &o), "track {id}, round {round}");
                }
            }
        }
    }

    #[test]
    fn blocked_nearest_skips_to_a_clear_run() {
        let mut b = board();
        clearance(&mut b, "0.2mm");
        track(&mut b, 1, 0, pt(0, 0), pt(mm(20.0), 0));
        track(&mut b, 2, 0, pt(0, mm(8.0)), pt(mm(20.0), mm(8.0)));
        for (id, y) in [(10, mm(0.8)), (11, -mm(0.8))] {
            track(&mut b, id, 1, pt(0, y), pt(mm(20.0), y));
        }
        let before = b.clone();
        let run = select_run(&b, NetId(0), None, Some(site()), mm(44.0), &opts()).unwrap();
        assert_eq!(run.track, Id(2));
        assert_eq!(run.layer, pcb::Layer::Copper(0));
        assert_eq!(run.range, (pt(0, mm(8.0)), pt(mm(20.0), mm(8.0))));
        assert!(run.room >= mm(4.0), "room {}", run.room);
        assert_eq!(run.distance, mm(8.0));
        assert_eq!(run.fallback_distance, Some(run.distance));
        assert!(run.no_room.iter().any(|r| r.track == Id(1) && r.reason.contains("no room")), "{:?}", run.no_room);
        assert_eq!(b, before, "selection must not mutate the board");
    }

    #[test]
    fn fallback_reports_its_distance_and_why_the_nearest_had_no_room() {
        let mut b = board();
        track(&mut b, 1, 0, pt(0, 0), pt(mm(1.0), 0));
        track(&mut b, 2, 0, pt(0, mm(5.0)), pt(mm(20.0), mm(5.0)));
        let run = select_run(&b, NetId(0), None, Some((pt(mm(0.5), 0), pcb::Layer::Copper(0))), mm(26.0), &opts()).unwrap();
        assert_eq!(run.track, Id(2));
        assert!(run.distance > 0 && run.fallback_distance == Some(run.distance));
        let skipped = run.no_room.iter().find(|r| r.track == Id(1)).unwrap();
        assert!(skipped.reason.contains("no room"), "{}", skipped.reason);
        assert!(skipped.distance < run.distance);
    }

    #[test]
    fn no_room_reports_every_reason_and_changes_nothing() {
        let mut b = board();
        track(&mut b, 1, 0, pt(0, 0), pt(mm(1.0), 0));
        track(&mut b, 2, 0, pt(0, mm(5.0)), pt(mm(1.0), mm(5.0)));
        let before = b.clone();
        let e = select_run(&b, NetId(0), None, Some(site()), mm(6.0), &opts()).unwrap_err();
        assert!(e.contains("no room"), "{e}");
        assert!(e.contains("track 1") && e.contains("track 2"), "{e}");
        assert_eq!(b, before);
    }

    #[test]
    fn intra_rejects_runs_on_another_layer() {
        let mut b = board();
        track_on(&mut b, 1, 0, pcb::Layer::Copper(1), pt(0, 0), pt(mm(20.0), 0));
        let e = select_run(&b, NetId(0), None, Some(site()), mm(22.0), &opts()).unwrap_err();
        assert!(e.contains("layer") && e.contains("track 1"), "{e}");
        track_on(&mut b, 2, 0, pcb::Layer::Copper(0), pt(0, mm(5.0)), pt(mm(20.0), mm(5.0)));
        let run = select_run(&b, NetId(0), None, Some(site()), mm(42.0), &opts()).unwrap();
        assert_eq!(run.track, Id(2));
        assert_eq!(run.layer, pcb::Layer::Copper(0));
        assert_eq!(run.range, (pt(0, mm(5.0)), pt(mm(20.0), mm(5.0))));
    }

    #[test]
    fn inter_single_net_without_a_site_picks_the_run_with_the_most_room() {
        let mut b = board();
        track(&mut b, 1, 0, pt(0, 0), pt(mm(6.0), 0));
        track(&mut b, 2, 0, pt(0, mm(10.0)), pt(mm(20.0), mm(10.0)));
        let before = b.clone();
        let target = mm(27.0);
        let run = select_run(&b, NetId(0), None, None, target, &opts()).unwrap();
        assert_eq!(run.track, Id(2));
        assert_eq!(run.layer, pcb::Layer::Copper(0));
        assert!(run.room >= target - mm(26.0), "room {}", run.room);
        assert_eq!(b, before, "selection must not mutate the board");
        let mut short_board = b.clone();
        short_board.items.retain(|i| i.id == Id(1));
        let short = select_run(&short_board, NetId(0), None, None, mm(7.0), &opts()).unwrap();
        assert!(run.room > short.room, "{} <= {}", run.room, short.room);
    }

    #[test]
    fn direction_prefers_the_downstream_run_after_a_45_degree_bend() {
        let corner = pt(0, 0);
        let before = pt(-mm(20.0), 0);
        let after = pt(mm(10.0), mm(10.0));
        let clicked = pt(-414_214, 1_000_000);
        let arm_before = distance_to_segment(clicked, before, corner).round() as Coord;
        let arm_after = distance_to_segment(clicked, corner, after).round() as Coord;
        assert_eq!(arm_before, arm_after, "the site is equally distant from both arms");
        for swap_ids in [false, true] {
            let (id_before, id_after) = if swap_ids { (2, 1) } else { (1, 2) };
            for (rev_before, rev_after) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut b = board();
                let (a, e) = if rev_before { (corner, before) } else { (before, corner) };
                track(&mut b, id_before, 0, a, e);
                let (a, e) = if rev_after { (after, corner) } else { (corner, after) };
                track(&mut b, id_after, 0, a, e);
                let target = net_length(&b, NetId(0)) + mm(2.0);
                let site = Some((clicked, pcb::Layer::Copper(0)));
                let what = format!("ids {id_before}/{id_after}, reversed {rev_before}/{rev_after}");
                for direction in [RouteDirection::route(corner, after), RouteDirection::downstream(Id(id_after), corner, after)] {
                    let run = select_run_directed(&b, NetId(0), None, site, target, &opts(), Some(direction)).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(run.track, Id(id_after), "{what}: chose the run before the bend");
                }
            }
        }
    }

    #[test]
    fn fallback_is_not_reported_for_a_tied_distance() {
        let mut b = board();
        track(&mut b, 1, 0, pt(0, mm(5.0)), pt(mm(1.0), mm(5.0)));
        track(&mut b, 2, 0, pt(0, -mm(5.0)), pt(mm(20.0), -mm(5.0)));
        let target = net_length(&b, NetId(0)) + mm(3.0);
        let run = select_run(&b, NetId(0), None, Some((pt(0, 0), pcb::Layer::Copper(0))), target, &opts()).unwrap();
        assert_eq!(run.track, Id(2));
        assert_eq!(run.distance, mm(5.0));
        assert_eq!(run.fallback_distance, None, "the skipped run is tied, not nearer");
        assert!(run.no_room.is_empty(), "{:?}", run.no_room);
    }

    #[test]
    fn exact_fit_needs_positive_gain_and_bounded_error() {
        let base = mm(10.0);
        assert!(fit_target(base, base, base + 1).is_err(), "zero gain must fail");
        assert!(fit_target(base, base - 1, base).is_err(), "shorter must fail");
        assert!(fit_target(base, base + 1, base + 1).is_ok(), "positive gain on target");
        assert!(fit_target(base, base + 1, base + 1 + NEAR).is_ok(), "short within tolerance");
        assert!(fit_target(base, base + 1, base + 1 + NEAR + 1).is_err(), "too short");
        assert!(fit_target(base, base + NEAR, base).is_ok(), "overshoot within tolerance");
        assert!(fit_target(base, base + NEAR + 1, base).is_err(), "overshoot beyond tolerance");
    }

    #[test]
    fn exact_pair_fit_grows_both_nets_without_worsening_skew() {
        let base = mm(10.0);
        let target = base + mm(2.0);
        assert!(fit_pair((base, base + mm(2.0)), (base - mm(1.0), base - mm(1.0) + mm(2.0)), target).is_ok());
        assert!(fit_pair((base, base + mm(2.0)), (base - mm(1.0), base - mm(1.0)), target).is_err(), "one net did not grow");
        assert!(fit_pair((base, base + mm(2.0)), (base, base + mm(1.0)), target).is_err(), "skew worsened");
        assert!(fit_pair((base, base + mm(2.0) + 2 * NEAR), (base, base + mm(2.0) + 2 * NEAR), target).is_err(), "overshoot");
    }

    #[test]
    fn run_selector_reuses_one_index_and_matches_standalone_calls() {
        let mut b = board();
        track(&mut b, 1, 0, pt(0, 0), pt(mm(6.0), 0));
        track(&mut b, 2, 1, pt(0, mm(0.4)), pt(mm(6.0), mm(0.4)));
        track(&mut b, 3, 0, pt(0, mm(10.0)), pt(mm(20.0), mm(10.0)));
        track(&mut b, 4, 1, pt(0, mm(10.4)), pt(mm(20.0), mm(10.4)));
        let before = b.clone();
        let selector = RunSelector::new(&b);
        let single_target = net_length(&b, NetId(0)) + mm(0.5);
        assert_eq!(
            selector.select(NetId(0), None, Some(site()), single_target, &opts()),
            select_run(&b, NetId(0), None, Some(site()), single_target, &opts())
        );
        let pair_target = mm(26.5);
        assert_eq!(
            selector.select(NetId(0), Some(NetId(1)), Some(site()), pair_target, &opts()),
            select_run(&b, NetId(0), Some(NetId(1)), Some(site()), pair_target, &opts())
        );
        let short = mm(10.0);
        assert_eq!(
            selector.select(NetId(0), None, Some(site()), short, &opts()).unwrap_err(),
            select_run(&b, NetId(0), None, Some(site()), short, &opts()).unwrap_err()
        );
        let direction = RouteDirection::route(pt(0, mm(10.0)), pt(mm(20.0), mm(10.0)));
        assert_eq!(
            selector.select_directed(NetId(0), None, None, single_target, &opts(), Some(direction)),
            select_run_directed(&b, NetId(0), None, None, single_target, &opts(), Some(direction))
        );
        assert_eq!(b, before, "selection must not mutate the board");
        let mut changed = b.clone();
        track(&mut changed, 5, 0, pt(0, mm(20.0)), pt(mm(20.0), mm(20.0)));
        let fresh = RunSelector::new(&changed).select(NetId(0), None, Some(site()), single_target, &opts());
        assert_ne!(fresh, selector.select(NetId(0), None, Some(site()), single_target, &opts()));
        assert_eq!(fresh, select_run(&changed, NetId(0), None, Some(site()), single_target, &opts()));
    }

    #[test]
    fn inter_pair_picks_the_run_with_the_most_room_and_keeps_gap_and_skew() {
        let mut b = board();
        // A short pair near the site has some room; the longer pair farther away has more.
        track(&mut b, 1, 0, pt(0, 0), pt(mm(6.0), 0));
        track(&mut b, 2, 1, pt(0, mm(0.4)), pt(mm(6.0), mm(0.4)));
        track(&mut b, 3, 0, pt(0, mm(10.0)), pt(mm(20.0), mm(10.0)));
        track(&mut b, 4, 1, pt(0, mm(10.4)), pt(mm(20.0), mm(10.4)));
        let before = b.clone();
        let target = mm(26.5);
        let run = select_run(&b, NetId(0), Some(NetId(1)), Some(site()), target, &opts()).unwrap();
        assert_eq!(run.track, Id(3));
        assert_eq!(run.layer, pcb::Layer::Copper(0));
        assert_eq!(run.range, (pt(0, mm(10.0)), pt(mm(20.0), mm(10.0))));
        assert!(run.room >= target - mm(26.0), "room {}", run.room);
        assert!(run.distance > 0);
        assert_eq!(b, before, "selection must not mutate the board");
        let pair_opts = TuneOptions { along: Some(run.along()), target, ..opts() };
        let tuned = tune_pair(&b, NetId(0), NetId(1), &pair_opts).unwrap();
        let (l0, l1) = (net_length(&b, NetId(0)), net_length(&b, NetId(1)));
        assert!((tuned[0].after - tuned[0].before - (tuned[1].after - tuned[1].before)).abs() <= 1000);
        assert!(((tuned[0].after - tuned[1].after) - (l0 - l1)).abs() <= 1000, "skew changed");
        assert!(tuned.iter().all(|t| t.after > t.before), "both traces lengthened");
    }
}
