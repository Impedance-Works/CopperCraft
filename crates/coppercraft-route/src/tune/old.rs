//! What a tuning pattern's old copper says about drawing it again.

use super::Piece;
use super::clear::lines;
use super::pattern::NEAR;
use super::redraw::{Redraw, Redrawn};
use super::shape::Frame;
use coppercraft_drc::net_length;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Kind};
use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningSettings, TuningSize};
use std::collections::HashMap;

/// How near the target is near enough.
pub(super) fn near_enough(set: &TuningSettings) -> Coord {
    set.tolerance.max(NEAR)
}

/// Give pattern `t` its new settings and leave its copper, when that is what they ask for: the
/// same length (or as much as fits), and bumps of the same kind that may be higher than they are.
/// Told to end at the target, bumps that do stay too.
pub(super) fn stay(board: &mut Board, t: &Tuning, want: &Redraw) -> Option<Redrawn> {
    let (new, old) = (&want.settings, &t.settings);
    let alike = |s: &TuningSettings| (s.style, s.corners, s.miter, s.single_side, s.space, s.size);
    if want.run.is_some() || want.side.is_some() || !new.clip && old.clip || new.size == TuningSize::Auto || alike(new) != alike(old) || new.amplitude < old.amplitude {
        return None;
    }
    let nets: Vec<_> = t.lanes.iter().filter_map(|l| board.lane_on(l)?.0).map(|n| (n, net_length(board, n), net_length(board, n))).collect();
    let length = nets.iter().map(|n| n.1).max()?;
    // Without `clip` the target does not count.
    let same = !new.clip || !want.reach && t.origin.is_some() && (new.target, new.clip) == (old.target, old.clip);
    if !same && new.target.is_none_or(|x| (x - length).abs() > near_enough(new)) {
        return None;
    }
    board.tunings.iter_mut().find(|x| x.id == t.id)?.settings = new.clone();
    Some(Redrawn { nets, bumps: 0, short: new.target.map_or(0, |x| (x - length).max(0)) })
}

/// The copper of a lane as lines, on the piece of its base each is nearest to, with the tracks
/// that lead to it and on from it.
pub(super) fn old_copper(board: &Board, lane: &Lane, leads: &[Vec<Id>; 2]) -> Vec<Vec<(Point, Point)>> {
    let mut found: HashMap<Id, Option<&Kind>> = lane.members.iter().chain(leads.iter().flatten()).map(|id| (*id, None)).collect();
    for item in &board.items {
        #[cfg(test)]
        crate::count();
        if let Some(slot) = found.get_mut(&item.id) {
            *slot = Some(&item.kind);
        }
    }
    let mut out = vec![vec![]; lane.base.len()];
    let away = |s: &Straight, p: Point| {
        let f = Frame::new(s.a, s.b);
        let (x, y) = f.local(p);
        (x - x.clamp(0.0, s.a.distance(s.b))).hypot(y)
    };
    for m in &lane.members {
        let piece = match found.get(m).copied().flatten() {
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
    for (end, id) in leads.iter().enumerate().flat_map(|(e, l)| l.iter().map(move |id| (e, id))) {
        let at = if end == 0 { 0 } else { out.len() - 1 };
        if let Some(Kind::Track { a, b, .. }) = found.get(id).copied().flatten() {
            out[at].push((*a, *b));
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

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::pcb::{Item, Layer};

    #[test]
    fn old_copper_finds_all_its_members_in_one_pass() {
        let mut b = Board::default();
        for i in 0..2_000u64 {
            let id = Id(10_000 + i);
            b.items.push(Item { id, origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: pt(0, mm(10.0 + i as f64 * 0.01)), b: pt(mm(1.0), mm(10.0 + i as f64 * 0.01)), width: mm(0.1) } }.into());
        }
        let mut members = vec![];
        for i in 0..100u64 {
            let id = Id(1 + i);
            let x0 = mm(i as f64 * 0.1);
            let x1 = mm((i + 1) as f64 * 0.1);
            b.items.push(Item { id, origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: pt(x0, 0), b: pt(x1, 0), width: mm(0.2) } }.into());
            members.push(id);
        }
        let lane = Lane { base: vec![Straight { a: pt(0, 0), b: pt(mm(10.0), 0), width: mm(0.2) }], members };
        crate::WORK.with(|c| c.set(0));
        let out = old_copper(&b, &lane, &[vec![], vec![]]);
        let work = crate::WORK.with(|c| c.get());
        assert_eq!(out[0].len(), 100);
        assert_eq!(work, b.items.len() as u64);
    }
}
