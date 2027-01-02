//! A tuning pattern after it was placed: put the straight track back, or draw its bumps again
//! with other settings.

use super::shape::Frame;
pub use super::redraw::{Redraw, Redrawn, redraw};
pub use super::slide::{along, along_track, host_lines, point_along, run_ends, side_of, slid};
use super::{Corners, Path, PatternOptions, Piece, Seg, Style, TuneOptions, Tuned, off_line, straight};
use crate::index::Index;
use coppercraft_drc::world::{Shape, distance};
use coppercraft_geom::{Coord, Point, Rect};
use coppercraft_model::pcb::{Board, Item, Kind};
use coppercraft_model::tuning::{Lane, Straight, TargetFrom, ends, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use coppercraft_model::Id;
use std::collections::{HashMap, HashSet};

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

impl From<TuningCorners> for Corners {
    fn from(c: TuningCorners) -> Corners {
        match c {
            TuningCorners::Rounded | TuningCorners::MiteredArcs => Corners::Rounded,
            TuningCorners::MiteredLines => Corners::Lines,
            TuningCorners::Square => Corners::Square,
        }
    }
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
pub fn keep(board: &mut Board, lanes: &[Applied], opts: &TuneOptions, form: &PatternOptions, (from, size): (TargetFrom, TuningSize), fresh: &mut dyn FnMut() -> Id) -> Vec<Id> {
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
                corners: form.corners,
                amplitude: opts.amplitude.unwrap_or(opts.style.default_amplitude(width as f64).round() as Coord),
                space: opts.spacing.unwrap_or(3 * width),
                miter: form.miter,
                single_side: form.single_side,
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
    /// The straight track, one for each piece when the pattern went round a bend.
    pub tracks: Vec<Id>,
    /// Where each of them runs.
    pub lines: Vec<(Point, Point)>,
    /// Tracks in line with it that became part of it, nearest first, before and after.
    pub(super) leads: [Vec<Id>; 2],
}

/// Take pattern `id` off the board and put back the straight run it replaced, as one track (one
/// for each piece round a bend) with the straight copper it continues, up to the next corner,
/// joint or change of width. It has the id of that copper, which is the track that was tuned.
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
    let mut found: HashMap<Id, Option<usize>> = HashMap::new();
    for ids in &laid {
        for id in ids {
            found.insert(*id, None);
        }
    }
    if !found.is_empty() {
        for (i, item) in board.items.iter().enumerate() {
            #[cfg(test)]
            crate::count();
            if let Some(at) = found.get_mut(&item.id) {
                *at = Some(i);
            }
        }
    }
    let ix = Index::new(board);
    let mut gone = HashSet::new();
    let mut out = vec![];
    for ids in laid {
        let last = ids.len().checked_sub(1).ok_or_else(|| format!("tuning pattern {} does not say what track it replaced: turn it into tracks (pcb.tuning.convert)", id.0))?;
        let mut leads = [vec![], vec![]];
        let at: Vec<usize> = ids.iter().map(|id| found.get(id).copied().flatten().ok_or_else(|| no_pattern(board, *id))).collect::<Result<_, _>>()?;
        for (end, lead) in leads.iter_mut().enumerate() {
            let at = at[if end == 0 { 0 } else { last }];
            while let Some(j) = in_line(board, &ix, at, end, &gone) {
                gone.insert(j);
                lead.push(j);
            }
        }
        // From the far end first, so that the track before a pattern of one piece gives the id.
        for (end, lead) in leads.iter().enumerate().rev() {
            if let Some(&j) = lead.first() {
                let (id, origin) = (board.items[j].id, board.items[j].origin.clone());
                let laid = &mut board.items[at[if end == 0 { 0 } else { last }]];
                (laid.id, laid.origin) = (id, origin);
            }
        }
        let tracks = at.iter().map(|&i| board.items[i].id).collect();
        let lines = at.iter().filter_map(|&i| ends(&board.items[i].kind)).collect();
        out.push(Straightened { tracks, lines, leads: leads.map(|l| l.into_iter().map(|j| board.items[j].id).collect()) });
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
    // Where they meet is on the line of the two together.
    let line = Seg { id: Id(0), at, layer: 0, a: back, b: far, width };
    if w != width || far.distance(back) < tip.distance(back) || off_line(&line, tip) {
        return None;
    }
    board.items[at].kind = if end == 0 { Kind::Track { layer, a: far, b, width } } else { Kind::Track { layer, a, b: far, width } };
    Some(j)
}

pub(super) fn no_pattern(board: &Board, id: Id) -> String {
    let have: Vec<String> = board.tunings.iter().map(|t| t.id.0.to_string()).collect();
    format!("no tuning pattern {} on the board ({})", id.0, if have.is_empty() { "it has none: pcb.route.tune_length makes one".into() } else { format!("it has {}", have.join(", ")) })
}

/// Take the straight track before (or after) `at` off the end of `path`; where it starts then.
pub(super) fn cut(path: &mut Path, at: Point, start: bool) -> Point {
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

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::pcb::{Layer, Net, NetId};

    #[test]
    fn straightening_finds_its_tracks_in_one_pass_over_the_board() {
        let mut b = Board { nets: vec![Net { name: "A".into() }, Net { name: "Z".into() }], ..Default::default() };
        let mut next = 1u64;
        let mut add = |b: &mut Board, net: Option<NetId>, kind: Kind| {
            let id = Id(next);
            next += 1;
            b.items.push(Item { id, origin: None, net, kind }.into());
            id
        };
        for i in 0..2_000i64 {
            let x = mm(i as f64 * 0.1);
            let kind = Kind::Track { layer: Layer::Copper(0), a: pt(x, mm(10.0)), b: pt(x, mm(11.0)), width: mm(0.1) };
            add(&mut b, Some(NetId(1)), kind);
        }
        let base: Vec<Straight> = (0..100i64).map(|i| Straight { a: pt(mm(i as f64), 0), b: pt(mm((i + 1) as f64), 0), width: mm(0.2) }).collect();
        let members: Vec<Id> = base.iter().map(|s| add(&mut b, Some(NetId(0)), Kind::Track { layer: Layer::Copper(0), a: s.a, b: s.b, width: s.width })).collect();
        let pid = Id(next);
        b.tunings.push(Tuning { id: pid, origin: None, settings: TuningSettings::default(), lanes: vec![Lane { base, members }] });
        crate::WORK.with(|c| c.set(0));
        let out = straighten(&mut b, pid).unwrap();
        let work = crate::WORK.with(|c| c.get());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].tracks.len(), 100);
        assert_eq!(work, b.items.len() as u64);
    }
}
