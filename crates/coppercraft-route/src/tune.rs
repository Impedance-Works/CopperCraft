//! Length tuning: lengthen a net with meanders (bumps to one side) in its free straight tracks,
//! keeping the clearance rules, until it reaches a target length.

mod bend;
mod clear;
mod fit;
mod fold;
pub mod group_limits;
pub mod intra;
mod lay;
mod old;
pub mod pattern;
mod redraw;
mod slide;
mod runs;
mod search;
mod shape;
mod trombone;

pub use bend::{RunTuned, tune_run};
pub use fit::{tune_fitted, tune_fitted_with};
pub use runs::{NoRoom, RouteDirection, Run, RunSelector, select_run, select_run_directed};
pub use shape::{Corners, Path, Piece};

use crate::index::{Index, Ob};
use clear::{ALLOWED, Planned, apart, bumps_of, clear};
use coppercraft_drc::net_length;
use coppercraft_drc::world::{Shape, distance};
use coppercraft_geom::{Coord, Point, Rect, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::rules::ObjectKind;
use coppercraft_model::tuning::TuningCorners;
use serde::Serialize;
use shape::{Bend, Bumps, CHORD, Frame, Pattern, Place, corner_ways, length, solve};

#[derive(Debug, Clone, Default)]
pub struct TuneOptions {
    /// The length to reach.
    pub target: Coord,
    /// Most a bump stands out from its track (centreline); default four track widths (ten for a
    /// trombone).
    pub amplitude: Option<Coord>,
    /// Edge to edge space between a bump's legs and the next; default three track widths.
    pub spacing: Option<Coord>,
    /// The shape of the bumps.
    pub style: Style,
    pub corners: Corners,
    /// Interactive tuning: put the bumps on this one track only, see [`Along`].
    pub along: Option<Along>,
}

/// The corners and sides a new pattern is drawn with, as `pcb.tuning.set` changes them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatternOptions {
    /// Bumps on one side of the track only; false alternates them.
    pub single_side: bool,
    pub corners: TuningCorners,
    /// Size of mitered corners, percent of the distance between legs.
    pub miter: f64,
}

impl Default for PatternOptions {
    fn default() -> Self {
        PatternOptions { single_side: true, corners: TuningCorners::Rounded, miter: TuningCorners::MOST }
    }
}

impl PatternOptions {
    /// The options `TuneOptions` alone asked for before these were given separately. A
    /// trombone is centred on its track.
    pub fn from_options(opts: &TuneOptions) -> PatternOptions {
        PatternOptions { single_side: opts.style != Style::Trombone, corners: opts.corners.into(), miter: TuningCorners::MOST }
    }

    /// Bumps to both sides: in turn, or a trombone centred on its track.
    fn both(&self) -> bool {
        !self.single_side
    }

    fn ways(&self) -> Vec<Bend> {
        corner_ways(self.corners, self.miter)
    }

    fn check(&self) -> Result<(), String> {
        if (0.0..=TuningCorners::MOST).contains(&self.miter) {
            Ok(())
        } else {
            Err(format!("miter {} is not from 0 to 50 percent (0 is square, 50 the most)", self.miter))
        }
    }
}

/// The shape of a meander, as Altium's tuning patterns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Bumps side by side.
    #[default]
    Accordion,
    /// The track folded back and forth along its own line: long runs a space apart, joined by
    /// U-turns at the two ends, as many as the target needs.
    Trombone,
    /// Triangular teeth.
    Sawtooth,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Accordion, Style::Trombone, Style::Sawtooth];

    pub fn parse(s: &str) -> Option<Style> {
        Style::ALL.into_iter().find(|x| x.name().eq_ignore_ascii_case(s.trim()))
    }

    pub fn name(self) -> &'static str {
        match self {
            Style::Accordion => "accordion",
            Style::Trombone => "trombone",
            Style::Sawtooth => "sawtooth",
        }
    }

    /// A bump's height when none is given, for a track `w` wide.
    pub fn default_amplitude(self, w: f64) -> f64 {
        if self == Style::Trombone { 10.0 * w } else { 4.0 * w }
    }

    /// How much track `k` bumps take; a trombone's runs take all of `span`.
    fn run(self, k: usize, u: f64, span: f64) -> f64 {
        match self {
            Style::Accordion => (2 * k - 1) as f64 * u,
            Style::Sawtooth => 2.0 * k as f64 * u,
            Style::Trombone => span,
        }
    }

    /// How many bumps fit in `span`.
    fn fit(self, span: f64, u: f64) -> usize {
        match self {
            Style::Accordion => ((span + u) / (2.0 * u)).floor() as usize,
            Style::Sawtooth => (span / (2.0 * u)).floor() as usize,
            Style::Trombone => usize::from(span >= 2.5 * u),
        }
    }
}

/// Bumps on one track, starting where it was clicked and growing towards a second point (the
/// mouse), as many as fit between the two and no more than reach the target. Too little room for
/// all of them is not an error here: the result is simply short of the target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Along {
    pub track: Id,
    pub from: Point,
    pub to: Point,
    /// +1 bumps to the left of the track's direction (a to b), -1 to the right; None tries both.
    pub side: Option<i8>,
}

impl Along {
    /// The sides to try, as signs across the track.
    fn sides(&self) -> &'static [f64] {
        match self.side {
            Some(x) if x < 0 => &[-1.0],
            Some(_) => &[1.0],
            None => &[1.0, -1.0],
        }
    }
}

/// A tuned net, ready for [`Tuned::apply`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tuned {
    pub net: NetId,
    pub before: Coord,
    pub after: Coord,
    pub target: Coord,
    pub bumps: usize,
    /// Tracks replaced by meandered paths (same layer, width and net).
    pub replace: Vec<(Id, Path)>,
    /// The space between the runs of a trombone, where it was worked out.
    #[serde(skip)]
    pub space: Option<Coord>,
    /// Why a trombone put by hand stops short of the target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_short: Option<String>,
}

impl Tuned {
    pub fn ids_needed(&self) -> usize {
        self.replace.iter().map(|(_, p)| p.len().saturating_sub(1)).sum()
    }

    /// Replace each tuned track by its meander; returns the new item ids (the first piece keeps
    /// the old track's id).
    pub fn apply(&self, board: &mut Board, ids: &mut impl Iterator<Item = Id>) -> Vec<Id> {
        let mut out = vec![];
        for (id, path) in &self.replace {
            let Some(i) = board.items.iter().position(|it| it.id == *id) else { continue };
            let pcb::Kind::Track { layer, width, .. } = board.items[i].kind else { continue };
            let net = board.items[i].net;
            let kind = |p: &Piece| match *p {
                Piece::Line(a, b) => pcb::Kind::Track { layer, a, b, width },
                Piece::Arc(arc) => pcb::Kind::Arc { layer, arc, width },
            };
            let Some((first, rest)) = path.split_first() else { continue };
            board.items[i].kind = kind(first);
            for p in rest {
                let nid = ids.next().unwrap_or_default();
                out.push(nid);
                board.items.push(pcb::Item { id: nid, origin: None, net, kind: kind(p) }.into());
            }
        }
        out
    }
}

struct Seg {
    id: Id,
    /// Index in `board.items`.
    at: usize,
    layer: usize,
    a: Point,
    b: Point,
    width: Coord,
}

fn segs(board: &Board, ix: &Index, net: NetId) -> Vec<Seg> {
    let mut v: Vec<Seg> = board
        .items
        .iter()
        .enumerate()
        // The legs of a pattern are its own.
        .filter(|(_, i)| i.net == Some(net) && board.tuning_of(i.id).is_none())
        .filter_map(|(at, i)| match i.kind {
            pcb::Kind::Track { layer, a, b, width } if a != b => Some(Seg { id: i.id, at, layer: ix.world.layer_pos(layer)?, a, b, width }),
            _ => None,
        })
        .collect();
    v.sort_by(|x, y| y.a.distance(y.b).total_cmp(&x.a.distance(x.b)));
    v
}

/// Own-net copper other than track `s` itself: branches, pads, vias, its other tracks.
fn own<'a>(s: &Seg, net: NetId) -> impl Fn(&Ob) -> bool + 'a {
    let at = s.at;
    move |o| o.info.is_some() && o.net == Some(net) && o.src != Some(at)
}

/// The own-net copper touching the straight track `s`.
fn touching<'a>(ix: &'a Index, s: &Seg, net: NetId) -> impl Iterator<Item = &'a Ob> {
    let cap = Shape::capsule(s.a, s.b, s.width);
    let (mine, layer) = (own(s, net), s.layer);
    ix.near(layer, Rect::new(s.a, s.b).inflate(s.width)).map(|i| &ix.obs[i]).filter(move |o| mine(o) && distance(&cap, &o.shape).0 < 0.5)
}

/// Where something joins a track part-way along: the stretch of it (from `a`) the joint covers.
struct Joint {
    lo: f64,
    hi: f64,
    what: String,
}

fn joints(board: &Board, ix: &Index, s: &Seg, net: NetId) -> Vec<Joint> {
    let l = s.a.distance(s.b);
    let step = (s.width as f64 / 2.0).max(1.0);
    let mm = |v: Coord| format!("{:.3}mm", v as f64 / 1e6);
    touching(ix, s, net)
        .filter_map(|o| {
            let hit: Vec<f64> = (0..=(l / step).ceil() as usize)
                .map(|i| (i as f64 * step).min(l))
                .filter(|x| {
                    let p = on(s, *x);
                    distance(&Shape::capsule(p, p, s.width), &o.shape).0 < 0.5
                })
                .collect();
            let (lo, hi) = (hit.first()? - step, hit.last()? + step);
            // What reaches an end is that end's connection, not a joint part-way.
            (lo > 0.0 && hi < l).then(|| {
                let at = on(s, (lo + hi) / 2.0);
                let name = o.key.as_ref().map_or_else(|| "copper".into(), |k| coppercraft_drc::names::describe(board, k));
                Joint { lo, hi, what: format!("{name} joins it at ({}, {}), and bumps keep clear of that", mm(at.x), mm(at.y)) }
            })
        })
        .collect()
}

/// The point `x` along `s` from `a`.
fn on(s: &Seg, x: f64) -> Point {
    let k = x / s.a.distance(s.b);
    pt(s.a.x + ((s.b.x - s.a.x) as f64 * k).round() as Coord, s.a.y + ((s.b.y - s.a.y) as f64 * k).round() as Coord)
}

/// The stretches of `lo..hi` no joint covers.
fn free(lo: f64, hi: f64, joints: &[Joint]) -> Vec<(f64, f64)> {
    let mut taken: Vec<(f64, f64)> = joints.iter().map(|j| (j.lo, j.hi)).collect();
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![];
    let mut x = lo;
    for (a, b) in taken {
        if a.min(hi) > x {
            out.push((x, a.min(hi)));
        }
        x = x.max(b);
    }
    if hi > x {
        out.push((x, hi));
    }
    out
}

/// Whether `p` is off the line of track `s`.
fn off_line(s: &Seg, p: Point) -> bool {
    (((s.b.x - s.a.x) as f64 * (p.y - s.a.y) as f64 - (s.b.y - s.a.y) as f64 * (p.x - s.a.x) as f64) / s.a.distance(s.b)).abs() > 10.0
}

/// Whether a piece lies on the line of track `s`, not in a bump.
fn straight(s: &Seg, p: &Piece) -> bool {
    matches!(p, Piece::Line(a, b) if !off_line(s, *a) && !off_line(s, *b))
}

/// The part of `lo..hi` along track `s` that bumps started at `start` can have, as they stay
/// between the joints of it and of its `partner`; and those joints.
fn stretch(board: &Board, ix: &Index, s: &Seg, net: NetId, partner: Option<(&Seg, NetId)>, (lo, hi): (f64, f64), start: f64) -> ((f64, f64), Vec<Joint>) {
    let frame = Frame::new(s.a, s.b);
    let mut taken = joints(board, ix, s, net);
    if let Some((q, qn)) = partner {
        taken.extend(joints(board, ix, q, qn).into_iter().map(|j| {
            let (x, y) = (frame.local(on(q, j.lo)).0, frame.local(on(q, j.hi)).0);
            Joint { lo: x.min(y), hi: x.max(y), what: j.what }
        }));
    }
    let start = start.clamp(lo, hi);
    let away = |r: &(f64, f64)| (r.0 - start).max(start - r.1).max(0.0);
    (free(lo, hi, &taken).into_iter().min_by(|a, b| away(a).total_cmp(&away(b))).unwrap_or((lo, lo)), taken)
}

/// Bumps on track `s`, and with a `partner` (the other net of a pair, beside it) on both, the
/// pair's gap kept: the bumps are drawn on the pair's centreline and each track follows it at half
/// the pitch. Returns the bump count and each track's new path.
fn along(board: &Board, ix: &Index, (s, net): (&Seg, NetId), partner: Option<(&Seg, NetId)>, need: f64, (opts, form): (&TuneOptions, &PatternOptions), al: Along) -> Result<(usize, Paths, Note), String> {
    let mm = |v: f64| format!("{:.3}mm", v / 1e6);
    let style = opts.style;
    let w = s.width as f64;
    let l = s.a.distance(s.b);
    let frame = Frame::new(s.a, s.b);
    let local = |p: Point| frame.local(p);
    // The pair's centreline is half way to the partner; the bumps go where both tracks run.
    let (e, lo, hi) = match partner {
        Some((q, _)) => {
            let ((ta, ea), (tb, _)) = (local(q.a), local(q.b));
            (ea, ta.min(tb).max(0.0), ta.max(tb).min(l))
        }
        None => (0.0, 0.0, l),
    };
    let d = e.abs();
    let pattern = Pattern { both: form.both(), ..Pattern::new(opts, w, d) };
    let (amp, u) = (pattern.amp, pattern.u);
    let margin = u.max(amp) + w + d / 2.0;
    let ((lo, hi), taken) = stretch(board, ix, s, net, partner, (lo, hi), local(al.from).0);
    let why = taken.first().map_or(String::new(), |j| format!(" (on track {}, {})", al.track.0, j.what));
    if style == Style::Trombone {
        let hand = trombone::Hand { s, net, partner, frame: &frame, e, free: (lo, hi) };
        let p = trombone::by_hand(board, ix, hand, need, (opts, form), al).map_err(|e| format!("{e}{why}"))?;
        return Ok((p.runs, p.paths, Some((p.space, p.short))));
    }
    let short = || match partner {
        // This track alone would do: what is short is the other half beside it.
        Some((q, qn)) if l - 2.0 * margin >= u => format!("{} runs straight beside track {} for only {} (track {}), too short for bumps {} apart (pick a track where both run straight, or lower the gap){why}", board.net_name(qn).unwrap_or("the other half"), al.track.0, mm(q.a.distance(q.b)), q.id.0, mm(u)),
        _ => format!("track {} is too short for bumps {} apart (pick a longer track, or lower the gap){why}", al.track.0, mm(u)),
    };
    if hi - lo - 2.0 * margin < u {
        return Err(short());
    }
    let clamp = |p: Point| local(p).0.clamp(lo + margin, hi - margin);
    let (t0, t1) = (clamp(al.from), clamp(al.to));
    let span = (t1 - t0).abs();
    let fit = pattern.fit(span);
    if fit == 0 {
        return Err(format!("move further along track {} to make room for a bump (each takes {} of track){why}", al.track.0, mm(pattern.step())));
    }
    let lanes: Vec<(&Seg, NetId, f64, Option<usize>)> = match partner {
        Some((q, qn)) => vec![(s, net, -e / 2.0, Some(q.at)), (q, qn, e / 2.0, Some(s.at))],
        None => vec![(s, net, 0.0, None)],
    };
    let paths = |b: Bumps, side: f64| -> Option<Paths> {
        let x0 = if t1 >= t0 { t0 } else { t0 - b.run };
        lanes.iter().map(|(t, _, off, _)| Some((t.id, pattern.path(b, &Place { frame: &frame, x0, side, middle: e / 2.0, off: *off, ends: (t.a, t.b) })?))).collect()
    };
    let ok = |v: &[(Id, Path)]| lanes.iter().zip(v).all(|((t, n, _, skip), (_, p))| clear(board, ix, t, *n, *skip, p));
    let sides = al.sides();
    // Whether more track would not help: the bumps already go as far as they can.
    let whole = [lo + margin, hi - margin].iter().any(|x| (t1 - x).abs() < 1.0);
    // The best so far, and whether it reaches the target.
    let mut best: Option<(bool, Fitted)> = None;
    let ways = form.ways();
    let asked = ways.first().map_or(opts.corners, |b| b.corners);
    for bend in ways {
        // Corners of another kind only where they alone reach the target, or nothing else fits.
        let other = bend.corners != asked;
        if other && best.as_ref().is_some_and(|b| b.0) {
            break;
        }
        let want = pattern.count(bend, need, span, fit);
        let run = |k: usize| style.run(k, u, span);
        let height = |k: usize, need: f64| solve(need, amp, |h| pattern.gain(Bumps::even(bend, k, h, run(k))));
        // Bumps that reach the target land on it, all of them a little lower.
        let bumps = |k: usize| Bumps::even(bend, k, if want.is_some_and(|n| k >= n) { height(k, need) } else { amp }, run(k));
        let most = match want {
            Some(1) if fit > 1 && pattern.pairs_up(bumps(2)) => 2,
            Some(n) => n,
            None => fit,
        };
        // Paths are drawn in whole nanometres, where a bump of a few nanometres can add less
        // than its outline does, or nothing at all: measure it, and raise it a little when short.
        let fitted = |k: usize, side: f64| -> Option<Fitted> {
            let target = want.is_some_and(|n| k >= n);
            let mut h = if target { height(k, need) } else { amp };
            let mut best: Option<(f64, f64, Paths)> = None;
            for _ in 0..12 {
                let Some(built) = paths(Bumps::even(bend, k, h, run(k)), side).filter(|p| ok(p)) else { break };
                let (mut gain, mut least) = (f64::NEG_INFINITY, f64::INFINITY);
                for ((t, ..), (_, p)) in lanes.iter().zip(&built) {
                    let g = length(p) - t.a.distance(t.b);
                    gain = gain.max(g);
                    least = least.min(g);
                }
                if best.as_ref().is_none_or(|(g, _, _)| gain > *g) {
                    best = Some((gain, least, built));
                }
                if !target || (gain + 0.5 >= need && least >= 0.5) || h >= amp {
                    break;
                }
                let next = height(k, need + (need - gain)).min(amp);
                let next = if next > h { next } else { (h + 1.0).min(amp) };
                if next <= h {
                    break;
                }
                h = next;
            }
            let (gain, least, built) = best?;
            (gain >= 0.5 && least >= 0.5).then_some(Fitted { k, gain, paths: built })
        };
        let mut found: Option<Fitted> = None;
        for &side in sides {
            let more = |k: usize| found.as_ref().is_none_or(|f| k > f.k);
            let fits = (1..=most).rev().take_while(|&k| more(k)).find_map(|k| fitted(k, side));
            found = fits.or(found);
        }
        // No room for bumps that high: more of them, lower, still reach the target.
        if let Some(n) = want.filter(|&n| found.as_ref().is_none_or(|f| f.k < n)) {
            let lower = (n + 1..=fit).find_map(|k| sides.iter().find_map(|&side| fitted(k, side)));
            found = lower.or(found);
        }
        let Some(f) = found else { continue };
        let reaches = want.is_some_and(|n| f.k >= n);
        let blocked = f.k < most;
        // More bumps than the target needs at full height: smaller corners may do with fewer.
        let done = if reaches { f.k <= most } else { !(whole || blocked) };
        let better = match &best {
            None => true,
            Some((true, b)) => reaches && f.k < b.k,
            Some((false, b)) => reaches || !other && f.gain > b.gain,
        };
        if better {
            best = Some((reaches, f));
        }
        if done {
            break;
        }
    }
    let Some((_, best)) = best else {
        let where_ = if sides.len() == 1 { "on that side (try the other side" } else { "on either side (move the neighbours" };
        return Err(format!("no room beside track {} for a bump up to {} high {where_}, or lower the amplitude){why}", al.track.0, mm(amp)));
    };
    Ok((best.k, best.paths, None))
}

/// For a trombone put by hand, the space between its runs and why it stops short.
type Note = Option<(Coord, Option<String>)>;

/// Tracks, each with its new path.
type Paths = Vec<(Id, Path)>;

/// Bumps that fit along a track, and what they add.
struct Fitted {
    k: usize,
    gain: f64,
    paths: Paths,
}

/// Why a net was not lengthened.
struct Short {
    why: String,
    /// The length there is room to add with bumps of this size, when it is their size that matters.
    have: Option<f64>,
}

impl From<String> for Short {
    fn from(why: String) -> Short {
        Short { why, have: None }
    }
}

/// Lengthen `net` to `opts.target` with meanders in its free straight tracks, with the default
/// corners and bumps on one side.
pub fn tune_length(board: &Board, net: NetId, opts: &TuneOptions) -> Result<Tuned, String> {
    let form = PatternOptions::from_options(opts);
    tune_length_with(board, net, opts, &form)
}

/// [`tune_length`], drawing the bumps with `form`: both sides in turn, and mitered corners.
pub fn tune_length_with(board: &Board, net: NetId, opts: &TuneOptions, form: &PatternOptions) -> Result<Tuned, String> {
    attempt(board, &Index::new(board), (net, net_length(board, net)), opts, form, "give a larger amplitude or smaller spacing, or ").map_err(|e| e.why)
}

/// [`tune_length_with`]; `size` is the advice about the size of the bumps when they do not fit.
fn attempt(board: &Board, ix: &Index, (net, before): (NetId, Coord), opts: &TuneOptions, form: &PatternOptions, size: &str) -> Result<Tuned, Short> {
    form.check().map_err(|why| Short { why, have: None })?;
    let name = board.net_name(net).unwrap_or("?").to_string();
    let mm = |c: Coord| format!("{:.3}mm", c as f64 / 1e6);
    pattern::not_owned(board, opts)?;
    let mut out = Tuned { net, before, after: before, target: opts.target, bumps: 0, replace: vec![], space: None, why_short: None };
    if before == 0 {
        return Err(format!("{name} has no tracks to tune (route it first)").into());
    }
    let need = (opts.target - before) as f64;
    if need < 0.0 {
        return Err(format!("{name} is already {}, longer than the {} target (tuning only adds length: shorten the route, or tune the other net up to this one)", mm(before), mm(opts.target)).into());
    }
    if need < 1.0 {
        return Ok(out);
    }
    let segs = segs(board, ix, net);
    if let Some(al) = opts.along {
        let s = segs.iter().find(|s| s.id == al.track).ok_or_else(|| format!("item {} is not a straight track of {name} (click a track of the net)", al.track.0))?;
        let (k, paths, note) = along(board, ix, (s, net), None, need, (opts, form), al).map_err(|why| crowded(board, ix, net, std::slice::from_ref(s)).unwrap_or(why))?;
        if let Some((space, short)) = note {
            (out.space, out.why_short) = (Some(space), short);
        }
        for (_, p) in paths {
            gained_into(&mut out, s, p, k);
        }
        return Ok(out);
    }
    // Each track is tuned in its stretches between joints.
    let mut joint = None;
    let mut parts: Vec<Seg> = vec![];
    for s in &segs {
        let taken = joints(board, ix, s, net);
        if let Some(j) = taken.first() {
            joint.get_or_insert_with(|| format!("; on track {}, {}", s.id.0, j.what));
        }
        parts.extend(free(0.0, s.a.distance(s.b), &taken).into_iter().map(|(x, y)| Seg { id: s.id, at: s.at, layer: s.layer, a: on(s, x), b: on(s, y), width: s.width }));
    }
    parts.sort_by(|x, y| y.a.distance(y.b).total_cmp(&x.a.distance(x.b)));
    // Bumps of one height, as few as reach the target; a single one away from the others only
    // when nothing else does.
    let ways = form.ways();
    let asked = ways.first().map_or(opts.corners, |b| b.corners);
    let own = ways.iter().filter(|b| b.corners == asked).map(|b| (*b, false));
    let mut most = 0.0;
    let mut room = false;
    let (mut small, mut used) = (None, None);
    for (bend, single) in own.chain(ways.iter().map(|b| (*b, true))) {
        let found = if opts.style == Style::Trombone {
            trombone::whole_net(board, ix, net, &parts, (opts, form), bend, need).map(|(found, space)| {
                used = Some(space);
                found
            }).map_err(|(have, why)| {
                small = why;
                have
            })
        } else {
            spread(board, ix, net, &parts, opts, form, bend, need, single)
        };
        match found {
            Ok(done) => {
                for (i, path, k) in done {
                    gained_into(&mut out, &parts[i], path, k);
                }
                stitch(&mut out, &segs);
                out.space = used;
                return Ok(out);
            }
            Err(have) => {
                most = f64::max(most, have.min(need));
                room |= have >= need;
            }
        }
    }
    // Where every stretch that could take a bump is too close to the pair partner, that is why.
    let takes = |s: &&Seg| {
        let p = Pattern { both: form.both(), ..Pattern::new(opts, s.width as f64, 0.0) };
        let amp = if opts.style == Style::Trombone { p.u } else { p.amp };
        s.a.distance(s.b) - 2.0 * (p.u.max(amp) + s.width as f64) >= p.u
    };
    if let Some(why) = crowded(board, ix, net, parts.iter().filter(takes)) {
        return Err(Short { why, have: Some(most) });
    }
    if let Some(why) = small {
        return Err(Short { why: format!("{name}: {why}"), have: Some(0.0) });
    }
    if room {
        return Err(Short { why: format!("the meanders on {name} would break a clearance rule (give a smaller amplitude)"), have: Some(0.0) });
    }
    let why = format!(
        "only room for {} more on {name}, it needs {} more to reach {} ({size}reroute {name} with longer straight runs clear of other copper){}",
        mm(most.round() as Coord),
        mm(need.round() as Coord),
        mm(opts.target),
        joint.unwrap_or_default()
    );
    Err(Short { why, have: Some(most) })
}

/// That every one of `stretches` of `net` runs closer to its differential pair partner than the
/// clearance rule allows, with both distances of the first.
fn crowded<'a>(board: &Board, ix: &Index, net: NetId, stretches: impl IntoIterator<Item = &'a Seg>) -> Option<String> {
    let pair = coppercraft_drc::diff_pairs(board).into_iter().find(|p| p.pos == net || p.neg == net)?;
    let mate = if pair.pos == net { pair.neg } else { pair.pos };
    let info = |n, l| ix.world.info(board, ObjectKind::Track, Some(n), Some(l), None);
    let capsule = |s: &Seg| Shape::capsule(s.a, s.b, s.width);
    let theirs = segs(board, ix, mate);
    let mut first = None;
    for a in stretches {
        let near = theirs.iter().filter(|b| b.layer == a.layer).find_map(|b| {
            let (have, want) = (distance(&capsule(a), &capsule(b)).0, ix.world.clearance(&info(net, a.layer), &info(mate, b.layer)) as f64);
            (have + (ALLOWED as f64) < want).then_some((have, want))
        })?;
        first.get_or_insert(near);
    }
    let (have, want) = first?;
    let name = |n| board.net_name(n).unwrap_or("?");
    let mm = |v: f64| format!("{:.4}mm", v / 1e6);
    Some(format!("{} runs {} from {}, its pair partner, and the clearance rule asks for {}: move the two further apart first", name(net), mm(have), name(mate), mm(want)))
}

/// Bumps on one stretch of track.
struct Slot<'a> {
    part: usize,
    s: &'a Seg,
    pattern: Pattern,
    frame: Frame,
    /// Bumps used, and how many there is room for.
    k: usize,
    room: usize,
    side: f64,
    usable: f64,
}

impl Slot<'_> {
    fn bumps(&self, bend: Bend, k: usize, h: f64) -> Bumps<'static> {
        Bumps::even(bend, k, h, self.pattern.run(k, self.usable))
    }

    /// The bumps from `x0` along the stretch, in its middle when none.
    fn path(&self, b: Bumps, x0: Option<f64>) -> Option<Path> {
        let x0 = x0.unwrap_or((self.s.a.distance(self.s.b) - b.run) / 2.0).round();
        self.pattern.path(b, &Place { frame: &self.frame, x0, side: self.side, middle: 0.0, off: 0.0, ends: (self.s.a, self.s.b) })
    }
}

/// Bumps that add `need` over the stretches `parts` (longest first): the stretch, its path and
/// its bumps. The error is how much there is room for. With `single` false, one bump on its own
/// in one of several stretches is refused too.
#[allow(clippy::too_many_arguments)]
fn spread(board: &Board, ix: &Index, net: NetId, parts: &[Seg], opts: &TuneOptions, form: &PatternOptions, bend: Bend, need: f64, single: bool) -> Result<Vec<(usize, Path, usize)>, f64> {
    let mut slots: Vec<Slot> = vec![];
    let mut have = 0.0;
    let mut planned: Vec<Planned> = vec![];
    let fits = |s: &Seg, path: &[Piece], planned: &[Planned]| clear(board, ix, s, net, None, path) && apart(board, ix, s, net, path, planned);
    for (part, s) in parts.iter().enumerate() {
        if have >= need {
            break;
        }
        let w = s.width as f64;
        let pattern = Pattern { both: form.both(), ..Pattern::new(opts, w, 0.0) };
        let (amp, u) = (pattern.amp, pattern.u);
        let usable = s.a.distance(s.b) - 2.0 * (u.max(amp) + w);
        if usable < u {
            continue;
        }
        let kmax = pattern.fit(usable);
        let mut slot = Slot { part, s, pattern, frame: Frame::new(s.a, s.b), k: 0, room: 0, side: 1.0, usable };
        let mut taken = None;
        for side in [1.0, -1.0] {
            let try_ = Slot { side, frame: Frame::new(s.a, s.b), pattern, ..slot };
            if let Some((k, path)) = (slot.room + 1..=kmax).rev().find_map(|k| try_.path(try_.bumps(bend, k, amp), None).filter(|p| fits(s, p, &planned)).map(|p| (k, p))) {
                (slot.room, slot.side) = (k, side);
                taken = Some(path);
            }
        }
        if let Some(path) = taken {
            planned.extend(bumps_of(s, &path));
            have += slot.pattern.gain(slot.bumps(bend, slot.room, amp));
            slot.k = slot.room;
            slots.push(slot);
        }
    }
    if have < need {
        return Err(have);
    }
    // The last stretch takes what the others leave.
    let gain = |slots: &[Slot], part: f64| slots.iter().map(|s| s.pattern.gain(s.bumps(bend, s.k, s.pattern.amp * part))).sum::<f64>();
    let (many, last) = (slots.len() > 1, slots.len() - 1);
    while slots[last].k > 1 {
        slots[last].k -= 1;
        if gain(&slots, 1.0) < need {
            slots[last].k += 1;
            break;
        }
    }
    let even = |slots: &[Slot]| solve(need, 1e6, |part| gain(slots, part / 1e6)) / 1e6;
    if slots[last].k == 1 && slots[last].room > 1 {
        slots[last].k = 2;
        let s = &slots[last];
        if !many && !s.pattern.pairs_up(s.bumps(bend, 2, s.pattern.amp * even(&slots))) {
            slots[last].k = 1;
        }
    }
    if many && !single && slots[last].k == 1 {
        return Err(have);
    }
    let mut build = |part: f64| {
        planned.clear();
        let mut out: Vec<(usize, Path, usize)> = vec![];
        let mut added = 0.0;
        for slot in &slots {
            let b = slot.bumps(bend, slot.k, (slot.pattern.amp * part).round().max(1.0));
            // In the middle, else where there was room for the full number.
            let first = (slot.s.a.distance(slot.s.b) - slot.bumps(bend, slot.room, 0.0).run) / 2.0;
            let spare = (slot.room - slot.k) as f64 * slot.pattern.step();
            let path = [None, Some(first), Some(first + spare)].into_iter().find_map(|x0| slot.path(b, x0).filter(|p| fits(slot.s, p, &planned)))?;
            added += length(&path) - slot.s.a.distance(slot.s.b);
            planned.extend(bumps_of(slot.s, &path));
            out.push((slot.part, path, slot.k));
        }
        Some((out, added))
    };
    let mut part = even(&slots);
    let (mut out, mut added) = build(part).ok_or(have)?;
    for _ in 0..8 {
        if added + 0.5 >= need || part >= 1.0 {
            break;
        }
        let next = solve(need + (need - added), 1e6, |p| gain(&slots, p / 1e6)) / 1e6;
        if next <= part {
            break;
        }
        match build(next) {
            Some((o, a)) => (part, out, added) = (next, o, a),
            None => break,
        }
    }
    Ok(out)
}

/// One path per track: its tuned stretches in order, with the straight copper between them.
fn stitch(out: &mut Tuned, segs: &[Seg]) {
    let mut tracks: Vec<(Id, Vec<Path>)> = vec![];
    for (id, path) in out.replace.drain(..) {
        match tracks.iter_mut().find(|t| t.0 == id) {
            Some(t) => t.1.push(path),
            None => tracks.push((id, vec![path])),
        }
    }
    for (id, mut paths) in tracks {
        let Some(s) = segs.iter().find(|s| s.id == id) else { continue };
        paths.retain(|p| !p.is_empty());
        paths.sort_by(|x, y| s.a.distance(x[0].start()).total_cmp(&s.a.distance(y[0].start())));
        let mut path: Path = vec![];
        for p in paths.into_iter().flatten().chain([Piece::Line(s.b, s.b)]) {
            // The straight copper before a bump, from where the last one ended.
            match (path.last_mut(), p) {
                (None, Piece::Line(_, b)) => path.push(Piece::Line(s.a, b)),
                (Some(q), Piece::Line(_, b)) if straight(s, q) && straight(s, &p) => *q = Piece::Line(q.start(), b),
                _ => path.push(p),
            }
        }
        path.retain(|p| p.start() != p.end());
        out.replace.push((id, path));
    }
}

/// Lengthen both nets of a pair together with bumps on track `al.track` and the partner's track
/// beside it, keeping the gap, until the longer of the two reaches `opts.target` (the shorter
/// stays short by the skew it had: tune that with skew tuning).
pub fn tune_pair(board: &Board, pos: NetId, neg: NetId, opts: &TuneOptions) -> Result<Vec<Tuned>, String> {
    let form = PatternOptions::from_options(opts);
    tune_pair_with(board, pos, neg, opts, &form)
}

/// [`tune_pair`], drawing the bumps with `form`: both sides in turn, and mitered corners.
pub fn tune_pair_with(board: &Board, pos: NetId, neg: NetId, opts: &TuneOptions, form: &PatternOptions) -> Result<Vec<Tuned>, String> {
    pair_on(board, &Index::new(board), [(pos, net_length(board, pos)), (neg, net_length(board, neg))], opts, form)
}

/// [`tune_pair_with`] over an index of `board` and the two nets' lengths, which a caller that tries
/// many runs works out once.
fn pair_on(board: &Board, ix: &Index, [(pos, pos_length), (neg, neg_length)]: [(NetId, Coord); 2], opts: &TuneOptions, form: &PatternOptions) -> Result<Vec<Tuned>, String> {
    form.check()?;
    let mm = |c: Coord| format!("{:.3}mm", c as f64 / 1e6);
    let al = opts.along.ok_or("pair tuning works on one track: give the `item`")?;
    pattern::not_owned(board, opts)?;
    let (sp, sn) = (segs(board, ix, pos), segs(board, ix, neg));
    let (s, net, others, other) = match (sp.iter().find(|s| s.id == al.track), sn.iter().find(|s| s.id == al.track)) {
        (Some(s), _) => (s, pos, &sn, neg),
        (_, Some(s)) => (s, neg, &sp, pos),
        _ => return Err(format!("item {} is not a straight track of {} or {} (click a track of the pair)", al.track.0, board.net_name(pos).unwrap_or("?"), board.net_name(neg).unwrap_or("?"))),
    };
    let (name, oname) = (board.net_name(net).unwrap_or("?"), board.net_name(other).unwrap_or("?"));
    // The partner's track beside this one: parallel, on the same layer, overlapping, nearest.
    let l = s.a.distance(s.b);
    let dir = ((s.b.x - s.a.x) as f64 / l, (s.b.y - s.a.y) as f64 / l);
    let near = |q: &Seg| {
        let ql = q.a.distance(q.b);
        let qd = ((q.b.x - q.a.x) as f64 / ql, (q.b.y - q.a.y) as f64 / ql);
        if q.layer != s.layer || (dir.0 * qd.1 - dir.1 * qd.0).abs() > 1e-3 {
            return None;
        }
        let at = |p: Point| ((p.x - s.a.x) as f64 * dir.0 + (p.y - s.a.y) as f64 * dir.1, -(p.x - s.a.x) as f64 * dir.1 + (p.y - s.a.y) as f64 * dir.0);
        let ((ta, e), (tb, _)) = (at(q.a), at(q.b));
        let overlap = ta.max(tb).min(l) - ta.min(tb).max(0.0);
        (overlap > 0.0 && e.abs() < 10.0 * (s.width + q.width) as f64).then_some(e.abs())
    };
    let q = others
        .iter()
        .filter_map(|q| near(q).map(|e| (e, q)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
        .ok_or_else(|| format!("no track of {oname} runs beside track {} (pair tuning needs the pair routed side by side: route it with pcb.route.diff_pair)", al.track.0))?;
    let (lb, ob) = if net == pos { (pos_length, neg_length) } else { (neg_length, pos_length) };
    let longest = lb.max(ob);
    let need = (opts.target - longest) as f64;
    if need < 1.0 {
        return Err(format!(
            "{name} and {oname} are {} and {}, already at the {} target (pair tuning lengthens both; give a longer target, or even the two with skew tuning)",
            mm(lb),
            mm(ob),
            mm(opts.target)
        ));
    }
    let (k, paths, note) = along(board, ix, (s, net), Some((q, other)), need, (opts, form), al)?;
    let mut out = vec![];
    for ((n, seg, before), (_, p)) in [(net, s, lb), (other, q, ob)].into_iter().zip(paths) {
        let mut t = Tuned { net: n, before, after: before, target: opts.target, bumps: 0, replace: vec![], space: None, why_short: None };
        if let Some((space, short)) = &note {
            (t.space, t.why_short) = (Some(*space), short.clone());
        }
        gained_into(&mut t, seg, p, k);
        out.push(t);
    }
    Ok(out)
}

fn gained_into(out: &mut Tuned, s: &Seg, path: Path, k: usize) {
    out.after += (length(&path) - s.a.distance(s.b)).round() as Coord;
    out.bumps += k;
    out.replace.push((s.id, path));
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::mm;

    fn track(b: &mut Board, id: u64, net: u32, a: Point, e: Point) {
        b.items.push(pcb::Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b: e, width: mm(0.2) } }.into());
    }

    fn seg_dist(p: Point, a: Point, b: Point) -> f64 {
        let (dx, dy, px, py) = ((b.x - a.x) as f64, (b.y - a.y) as f64, (p.x - a.x) as f64, (p.y - a.y) as f64);
        let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
        (px - t * dx).hypot(py - t * dy)
    }

    fn board() -> Board {
        let mut b = Board { nets: vec![pcb::Net { name: "D+".into() }, pcb::Net { name: "D-".into() }], ..Default::default() };
        track(&mut b, 1, 0, pt(0, 0), pt(mm(20.0), 0));
        track(&mut b, 2, 1, pt(0, mm(0.4)), pt(mm(20.0), mm(0.4)));
        b
    }

    #[test]
    fn every_style_lands_on_the_target_along_a_track() {
        let b = board();
        for style in Style::ALL {
            // A trombone has at least three runs, so it cannot add as little as the others.
            let more = if style == Style::Trombone { 4.0 } else { 1.0 };
            let mut b = b.clone();
            if style == Style::Trombone {
                b.items.pop();
                let small = TuneOptions { target: mm(21.0), style, along: Some(Along { track: Id(1), from: pt(mm(3.0), 0), to: pt(mm(17.0), 0), side: Some(-1) }), ..Default::default() };
                let e = tune_length(&b, NetId(0), &small).unwrap_err();
                assert!(e.contains("a trombone here adds at least") && e.contains("only 1.000mm is needed"), "{e}");
            }
            let opts = TuneOptions { target: mm(20.0 + more), style, along: Some(Along { track: Id(1), from: pt(mm(3.0), 0), to: pt(mm(17.0), 0), side: Some(-1) }), ..Default::default() };
            let t = tune_length(&b, NetId(0), &opts).unwrap_or_else(|e| panic!("{style:?}: {e}"));
            assert!((t.after - mm(20.0 + more)).abs() < 1000, "{style:?}: {}", t.after);
            assert_eq!(Style::parse(style.name()), Some(style));
        }
    }

    #[test]
    fn a_nanometre_target_in_a_bounded_run_adds_real_length() {
        let mut b = Board { nets: vec![pcb::Net { name: "A".into() }], ..Default::default() };
        track(&mut b, 1, 0, pt(0, 0), pt(mm(20.0), 0));
        let before = net_length(&b, NetId(0));
        // Whole nanometres round the bump's outline; a target 1 nm longer still gains length.
        let opts = TuneOptions { target: before + 1, along: Some(Along { track: Id(1), from: pt(mm(3.0), 0), to: pt(mm(17.0), 0), side: Some(-1) }), ..Default::default() };
        let t = tune_length(&b, NetId(0), &opts).unwrap();
        assert!(t.after > before && t.after - before <= 1000, "{} for {}", t.after, before);
    }

    #[test]
    fn a_pair_tuned_together_keeps_its_gap_and_its_skew() {
        let b = board();
        let opts = TuneOptions { target: mm(22.0), along: Some(Along { track: Id(1), from: pt(mm(3.0), 0), to: pt(mm(17.0), 0), side: None }), ..Default::default() };
        let t = tune_pair(&b, NetId(0), NetId(1), &opts).unwrap();
        assert_eq!(t.len(), 2);
        assert!((t[0].after - t[1].after).abs() < 1000, "{} vs {}", t[0].after, t[1].after);
        assert!((t[0].after - mm(22.0)).abs() < 1000, "{}", t[0].after);
        let e = tune_pair(&b, NetId(0), NetId(1), &TuneOptions { target: mm(20.0), ..opts.clone() }).unwrap_err();
        assert!(e.contains("skew tuning"), "{e}");
    }

    #[test]
    fn pair_tuning_blames_the_partner_when_it_is_the_one_in_short_pieces() {
        let mut b = board();
        b.items.pop();
        track(&mut b, 2, 1, pt(mm(9.0), mm(0.4)), pt(mm(9.8), mm(0.4)));
        let opts = TuneOptions { target: mm(22.0), along: Some(Along { track: Id(1), from: pt(mm(3.0), 0), to: pt(mm(17.0), 0), side: None }), ..Default::default() };
        let e = tune_pair(&b, NetId(0), NetId(1), &opts).unwrap_err();
        assert!(e.starts_with("D- runs straight beside track 1 for only 0.800mm (track 2)"), "{e}");
    }

    /// The path joins up from end to end, turns smoothly at every arc, and as points near it.
    fn flat(p: &[Piece]) -> Vec<Point> {
        for w in p.windows(2) {
            assert!(w[0].end().distance(w[1].start()) <= 3.0, "{w:?} do not meet");
        }
        p.iter().flat_map(|q| q.chords(500)).collect()
    }

    /// The largest turn between one piece and the next, in degrees.
    fn sharpest(p: &[Piece]) -> f64 {
        let dir = |a: Point, b: Point| ((b.y - a.y) as f64).atan2((b.x - a.x) as f64).to_degrees();
        let ways = |q: &Piece| match q {
            Piece::Line(a, b) => (dir(*a, *b), dir(*a, *b)),
            Piece::Arc(a) => (a.start + 90.0 * a.sweep.signum(), a.end_angle() + 90.0 * a.sweep.signum()),
        };
        p.windows(2).map(|w| ((ways(&w[1]).0 - ways(&w[0]).1 + 180.0).rem_euclid(360.0) - 180.0).abs()).fold(0.0, f64::max)
    }

    #[test]
    fn corners_are_round_unless_asked_and_square_only_when_asked() {
        // Along the board, back, and at an angle no grid has.
        for (a, e) in [(pt(0, 0), pt(mm(20.0), 0)), (pt(mm(20.0), 0), pt(0, 0)), (pt(0, 0), pt(mm(12.3), mm(17.7)))] {
            let mut b = Board { nets: vec![pcb::Net { name: "A".into() }], ..Default::default() };
            track(&mut b, 1, 0, a, e);
            for style in Style::ALL {
                for corners in Corners::ALL {
                    let amounts: &[f64] = if style == Style::Trombone { &[4.0, 5.0, 12.0, 30.0] } else { &[0.05, 0.4, 1.0, 3.0] };
                    for &more in amounts {
                        for along in [None, Some(Along { track: Id(1), from: a, to: e, side: Some(-1) })] {
                            let opts = TuneOptions { target: net_length(&b, NetId(0)) + mm(more), style, corners, along, ..Default::default() };
                            let what = format!("{style:?} {corners:?} {more} {along:?}");
                            let t = tune_length(&b, NetId(0), &opts).unwrap_or_else(|e| panic!("{what}: {e}"));
                            let p = &t.replace[0].1;
                            flat(p);
                            assert_eq!((p[0].start(), p[p.len() - 1].end()), (a, e), "{what}");
                            let turn = sharpest(p);
                            match corners {
                                Corners::Rounded => assert!(turn < 0.5, "{what}: {turn}"),
                                Corners::Lines => assert!(turn < 46.0, "{what}: {turn}"),
                                Corners::Square => assert!(p.iter().all(|q| matches!(q, Piece::Line(..))), "{what}"),
                            }
                            let mut done = b.clone();
                            t.apply(&mut done, &mut (100..).map(Id));
                            assert!((net_length(&done, NetId(0)) - opts.target).abs() <= 100, "{what}: {} for {}", net_length(&done, NetId(0)), opts.target);
                            assert_eq!(done.items.len(), p.len());
                        }
                    }
                }
            }
        }
        for c in Corners::ALL {
            assert_eq!(Corners::parse(c.name()), Some(c));
        }
        assert_eq!((Corners::parse("Mitered_Arcs"), Corners::parse("mitered lines")), (Some(Corners::Rounded), Some(Corners::Lines)));
    }

    #[test]
    fn a_pair_keeps_its_gap_all_the_way_round() {
        let b = board();
        for style in Style::ALL {
            for corners in Corners::ALL {
                let amounts: &[f64] = if style == Style::Trombone { &[4.0, 8.0, 20.0] } else { &[0.1, 0.6, 2.0] };
                for &more in amounts {
                    for side in [1, -1] {
                        let opts = TuneOptions { target: mm(20.0 + more), style, corners, along: Some(Along { track: Id(1), from: pt(mm(3.0), 0), to: pt(mm(20.0), 0), side: Some(side) }), ..Default::default() };
                        let what = format!("{style:?} {corners:?} {more} {side}");
                        let t = tune_pair(&b, NetId(0), NetId(1), &opts).unwrap_or_else(|e| panic!("{what}: {e}"));
                        assert!((t[0].after.max(t[1].after) - opts.target).abs() <= 100, "{what}: {} {}", t[0].after, t[1].after);
                        // Square teeth turn unevenly, so only they give the two different lengths.
                        assert!((style, corners) == (Style::Sawtooth, Corners::Square) || (t[0].after - t[1].after).abs() <= 100, "{what}: {} {}", t[0].after, t[1].after);
                        let (p, n) = (flat(&t[0].replace[0].1), flat(&t[1].replace[0].1));
                        let most = if corners == Corners::Rounded { mm(0.4) as f64 + 1000.0 } else { f64::MAX };
                        for q in &p {
                            let d = n.windows(2).map(|v| seg_dist(*q, v[0], v[1])).fold(f64::MAX, f64::min);
                            assert!(d >= mm(0.4) as f64 - 1000.0 && d <= most, "{what}: {q:?} is {d} from D-");
                        }
                        if corners == Corners::Rounded {
                            assert!(t.iter().all(|t| sharpest(&t.replace[0].1) < 0.5), "{what}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn little_room_makes_the_corners_smaller_then_45_degrees() {
        // A straight run with room for a few bumps: the target asks more and more of them.
        let mut b = Board { nets: vec![pcb::Net { name: "A".into() }], ..Default::default() };
        track(&mut b, 1, 0, pt(0, 0), pt(mm(8.0), 0));
        let mut seen = vec![];
        let mut target = mm(8.1);
        while let Ok(t) = tune_length(&b, NetId(0), &TuneOptions { target, ..Default::default() }) {
            let p = &t.replace[0].1;
            assert!(sharpest(p) < 46.0, "never square: {p:?}");
            let r = p.iter().filter_map(|q| if let Piece::Arc(a) = q { Some(a.radius) } else { None }).min();
            if seen.last() != Some(&r) {
                seen.push(r);
            }
            target += mm(0.05);
        }
        let largest = seen.iter().flatten().max().copied().unwrap_or(0);
        assert!((mm(0.39)..=mm(0.4)).contains(&largest) && seen.contains(&Some(mm(0.15))) && seen.last() == Some(&None), "{seen:?}");
    }

    #[test]
    fn bumps_are_the_same_height_with_none_left_on_its_own() {
        // Two runs with a corner between: the first has not enough room.
        let mut b = Board { nets: vec![pcb::Net { name: "A".into() }], ..Default::default() };
        track(&mut b, 1, 0, pt(0, 0), pt(mm(12.0), 0));
        track(&mut b, 2, 0, pt(mm(12.0), 0), pt(mm(12.0), mm(11.0)));
        for target in 24..34 {
            let target = mm(f64::from(target));
            let t = tune_length(&b, NetId(0), &TuneOptions { target, ..Default::default() }).unwrap();
            let tops: Vec<Coord> = t.replace.iter().map(|(id, p)| flat(p).iter().map(|q| if *id == Id(1) { q.y.abs() } else { (q.x - mm(12.0)).abs() }).max().unwrap()).collect();
            assert!(tops.iter().all(|h| (h - tops[0]).abs() <= 2), "{target}: {tops:?}");
            let legs = |p: &Path| p.iter().filter(|q| matches!(q, Piece::Arc(_))).count();
            assert!(t.replace.len() == 1 || t.replace.iter().all(|(_, p)| legs(p) > 4), "{target}: one bump on its own");
        }
    }

    #[test]
    fn bumps_on_a_net_that_doubles_back_do_not_touch_each_other() {
        // Two runs of one net 1.5 mm apart: 0.8 mm bumps facing each other would meet.
        let mut b = Board { nets: vec![pcb::Net { name: "A".into() }], ..Default::default() };
        track(&mut b, 1, 0, pt(0, 0), pt(mm(20.0), 0));
        track(&mut b, 2, 0, pt(mm(20.0), 0), pt(mm(20.0), mm(1.5)));
        track(&mut b, 3, 0, pt(mm(20.0), mm(1.5)), pt(0, mm(1.5)));
        let t = tune_length(&b, NetId(0), &TuneOptions { target: mm(70.0), ..Default::default() }).unwrap();
        assert!(t.replace.len() >= 2, "both runs are needed");
        let pieces: Vec<(Id, Point, Point)> = t.replace.iter().flat_map(|(id, p)| p.iter().flat_map(|q| q.chords(500).windows(2).map(|w| (*id, w[0], w[1])).collect::<Vec<_>>())).collect();
        for (i, a) in pieces.iter().enumerate() {
            for c in pieces[i + 1..].iter().filter(|c| c.0 != a.0) {
                let d = [seg_dist(a.1, c.1, c.2), seg_dist(a.2, c.1, c.2), seg_dist(c.1, a.1, a.2), seg_dist(c.2, a.1, a.2)].into_iter().fold(f64::MAX, f64::min);
                let crosses = |p: Point, q: Point, r: Point| ((q.x - p.x) as f64 * (r.y - p.y) as f64 - (q.y - p.y) as f64 * (r.x - p.x) as f64).signum();
                let cross = crosses(a.1, a.2, c.1) * crosses(a.1, a.2, c.2) < 0.0 && crosses(c.1, c.2, a.1) * crosses(c.1, c.2, a.2) < 0.0;
                assert!(!cross && d > mm(0.2) as f64, "bumps touch: {a:?} and {c:?}");
            }
        }
    }
}
