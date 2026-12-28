//! What a tuning pattern's old copper says about drawing it again.

use super::Piece;
use super::clear::lines;
use super::pattern::NEAR;
use super::redraw::{Redraw, Redrawn};
use super::shape::Frame;
use coppercraft_drc::net_length;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::pcb::{Board, Kind};
use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningSettings, TuningSize};

/// How near the target of `t` is near enough. Altium gives every pattern a wide tolerance; only
/// one that was set here counts.
pub(super) fn near_enough(t: &Tuning, set: &TuningSettings) -> Coord {
    if t.origin.is_some() && set.tolerance == t.settings.tolerance { NEAR } else { set.tolerance.max(NEAR) }
}

/// Give pattern `t` its new settings and leave its copper, when that is what they ask for: the
/// same length (or as much as fits), and bumps of the same kind that may be higher than they are.
pub(super) fn stay(board: &mut Board, t: &Tuning, want: &Redraw) -> Option<Redrawn> {
    let (new, old) = (&want.settings, &t.settings);
    let alike = |s: &TuningSettings| (s.style, s.corners, s.miter, s.single_side, s.space, s.size, s.clip);
    if want.run.is_some() || want.side.is_some() || want.reach || new.size == TuningSize::Auto || alike(new) != alike(old) || new.amplitude < old.amplitude {
        return None;
    }
    let nets: Vec<_> = t.lanes.iter().filter_map(|l| board.lane_on(l)?.0).map(|n| (n, net_length(board, n), net_length(board, n))).collect();
    let length = nets.iter().map(|n| n.1).max()?;
    // Without `clip` the target does not count.
    let same = !new.clip || t.origin.is_some() && new.target == old.target;
    if !same && new.target.is_none_or(|x| (x - length).abs() > near_enough(t, new)) {
        return None;
    }
    board.tunings.iter_mut().find(|x| x.id == t.id)?.settings = new.clone();
    Some(Redrawn { nets, bumps: 0, short: new.target.map_or(0, |x| (x - length).max(0)) })
}

/// The copper of a lane as lines, on the piece of its base each is nearest to.
pub(super) fn old_copper(board: &Board, lane: &Lane) -> Vec<Vec<(Point, Point)>> {
    let mut out = vec![vec![]; lane.base.len()];
    let away = |s: &Straight, p: Point| {
        let f = Frame::new(s.a, s.b);
        let (x, y) = f.local(p);
        (x - x.clamp(0.0, s.a.distance(s.b))).hypot(y)
    };
    for m in &lane.members {
        let piece = match board.items.iter().find(|i| i.id == *m).map(|i| &i.kind) {
            Some(Kind::Track { a, b, .. }) => Piece::Line(*a, *b),
            Some(Kind::Arc { arc, .. }) => Piece::Arc(*arc),
            _ => continue,
        };
        for l in lines(&vec![piece]) {
            let far = |s: &Straight| away(s, l.0).max(away(s, l.1));
            if let Some((k, _)) = lane.base.iter().map(far).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)) {
                out[k].push(l);
            }
        }
    }
    out
}

/// The pieces of the lanes of `t` that run side by side: for each, which piece of every lane.
/// The tracks of a pair can have a short jog the other one lacks, where there are no bumps.
pub(super) fn beside(t: &Tuning) -> Vec<Vec<usize>> {
    match &t.lanes[..] {
        [one] => (0..one.base.len()).map(|i| vec![i]).collect(),
        [a, b] => {
            let mut left: Vec<usize> = (0..b.base.len()).collect();
            a.base.iter().enumerate().filter_map(|(i, s)| {
                let f = Frame::new(s.a, s.b);
                let l = s.a.distance(s.b);
                let away = |j: &usize| {
                    let (p, q) = (f.local(b.base[*j].a), f.local(b.base[*j].b));
                    let both = p.0.max(q.0).min(l) - p.0.min(q.0).max(0.0);
                    ((p.1 - q.1).abs() < 1_000.0 && both > l / 2.0).then_some(p.1.abs())
                };
                let j = left.iter().copied().filter(|j| away(j).is_some()).min_by(|x, y| away(x).unwrap_or(f64::MAX).total_cmp(&away(y).unwrap_or(f64::MAX)))?;
                left.retain(|x| *x != j);
                Some(vec![i, j])
            }).collect()
        }
        _ => vec![],
    }
}

/// The largest radius of the arcs in pattern `t`, which has one track.
pub(super) fn radius(board: &Board, t: &Tuning) -> f64 {
    let [lane] = &t.lanes[..] else { return f64::MAX };
    let arcs = board.lane_items(lane).filter_map(|i| if let Kind::Arc { arc, .. } = i.kind { Some(arc.radius as f64) } else { None });
    arcs.reduce(f64::max).unwrap_or(f64::MAX)
}
