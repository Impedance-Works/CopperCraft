//! Putting the new copper of a tuning pattern on the board, and the straight track it no longer
//! covers before and after it.

use super::pattern::{SAME, Straightened, cut};
use super::redraw::Plan;
use super::search::Drawn;
use super::{Path, Piece};
use coppercraft_geom::Point;
use coppercraft_model::pcb::{Board, Item, Kind, Layer};
use coppercraft_model::tuning::Lane;
use coppercraft_model::{Id, Origin};
use std::collections::HashSet;

/// Where a pattern starts or ends now: on the piece of this plan, so far along its frame, or at
/// the corner it has there.
pub(super) type End = (usize, Option<f64>);

/// A pattern as it is to be laid: its bumps, if any, on each piece of the run, and its two ends
/// along the first lane where they moved.
pub(super) struct Laying<'a> {
    pub plans: &'a [Plan<'a>],
    pub best: &'a [Option<Drawn>],
    pub ends: [Option<End>; 2],
}

impl Laying<'_> {
    /// Where end `end` of a lane is: the piece of its base, and the point on it.
    fn at(&self, at: End, k: usize, end: usize) -> (usize, Point) {
        let plan = &self.plans[at.0];
        let t = &plan.tracks[k];
        let corner = if end == 0 { t.s.a } else { t.s.b };
        (t.piece, at.1.map_or(corner, |x| t.frame.world((x, plan.middle + t.off))))
    }

    /// Put lane `k` on the board in place of the old one. The straight tracks before and after
    /// are left alone when it still starts and ends where it did.
    pub(super) fn lay(&self, board: &mut Board, (old, host, k): (&Lane, &Straightened, usize), fresh: &mut dyn FnMut() -> Id) -> Lane {
        let layer = board.lane_on(old).map_or(Layer::Copper(0), |x| x.1);
        let t = &self.plans[0].tracks[k];
        // The other track of a pair can run the other way.
        let frame = &self.plans[0].frame;
        let [first, last] = if frame.local(t.s.a).0 <= frame.local(t.s.b).0 { self.ends } else { [self.ends[1], self.ends[0]] };
        let most = old.base.len() - 1;
        // An end that is where it was to within rounding has not moved.
        let or_old = |at: (usize, Point), was: (usize, Point)| if at.0 == was.0 && at.1.distance(was.1) < SAME { was } else { at };
        let (start, end) = ((0, old.base[0].a), (most, old.base[most].b));
        let (i, a) = first.map_or(start, |e| or_old(self.at(e, k, 0), start));
        let (j, b) = last.map_or(end, |e| or_old(self.at(e, k, 1), end));
        let drawn = |i: usize| self.plans.iter().zip(self.best).find(|(p, _)| p.tracks[k].piece == i).and_then(|(_, d)| Some(d.as_ref()?.paths[k].clone()));
        let mut path: Path = (i..=j).flat_map(|i| drawn(i).unwrap_or_else(|| vec![Piece::Line(host.lines[i].0, host.lines[i].1)])).collect();
        let mut trim = |at: Point, was: Point, start: bool| {
            let cut_at = cut(&mut path, at, start);
            // The drawing's own end can be off the old one by rounding too.
            if at != was || cut_at.distance(was) >= SAME {
                return cut_at;
            }
            match (start, if start { path.first_mut() } else { path.last_mut() }) {
                (true, Some(Piece::Line(a, _))) => *a = was,
                (false, Some(Piece::Line(_, b))) => *b = was,
                // An arc keeps its own rounded end: it touches the track all the same.
                _ => {}
            }
            was
        };
        let from = trim(a, start.1, true);
        let to = trim(b, end.1, false);
        let mut base = old.base[i..=j].to_vec();
        base[0].a = from;
        base[j - i].b = to;
        // An end moved on to the corner leaves nothing of its piece.
        if i < j {
            base.retain(|s| s.a.distance(s.b) >= SAME);
        }
        // The last id is always new: with that, an edit by hand is told from this.
        let mut spare = old.members.iter().copied().take(old.members.len().saturating_sub(1).min(path.len().saturating_sub(1)));
        let gone: HashSet<Id> = old.members.iter().copied().collect();
        board.items.retain(|i| !gone.contains(&i.id));
        let mut used = vec![];
        for (end, moved) in [from != old.base[0].a, to != old.base[most].b].into_iter().enumerate() {
            if !moved {
                continue;
            }
            // The straight track outside the pattern, from the far end of it.
            let outside: Vec<(Point, Point)> = if end == 0 {
                host.lines[..i].iter().copied().chain([(host.lines[i].0, from)]).collect()
            } else {
                host.lines[j + 1..].iter().rev().copied().chain([(to, host.lines[j].1)]).collect()
            };
            let leads = &host.leads[end];
            let mut kept: Option<(Id, Option<Origin>)> = leads.first().and_then(|id| board.items.iter().find(|i| i.id == *id)).map(|i| (i.id, i.origin.clone()));
            board.items.retain(|i| !leads.contains(&i.id));
            for (a, b) in outside.into_iter().filter(|(a, b)| a.distance(*b) >= SAME) {
                let (id, origin) = kept.take().unwrap_or_else(|| (fresh(), None));
                used.push(Item { id, origin, net: Some(t.net), kind: Kind::Track { layer, a, b, width: old.base[0].width } });
            }
        }
        let mut members = vec![];
        for p in path {
            let id = spare.next().unwrap_or_else(&mut *fresh);
            members.push(id);
            let kind = match p {
                Piece::Line(a, b) => Kind::Track { layer, a, b, width: old.base[0].width },
                Piece::Arc(arc) => Kind::Arc { layer, arc, width: old.base[0].width },
            };
            used.push(Item { id, origin: None, net: Some(t.net), kind });
        }
        board.items.extend(used.into_iter().map(Into::into));
        Lane { base, members }
    }
}

/// The two ends asked for on the straight pieces `lines` of a run, in its order: for each the
/// piece it is nearest to and how far along that. An end that would leave less of a piece than it
/// is wide goes to the corner.
pub(super) fn asked(lines: &[(Point, Point)], (a, b): (Point, Point), width: f64) -> [(usize, Option<f64>); 2] {
    let on = |p: Point| {
        let near = |l: &(Point, Point)| {
            let f = super::shape::Frame::new(l.0, l.1);
            let (x, y) = f.local(p);
            let to = x.clamp(0.0, l.0.distance(l.1));
            (to, (x - to).hypot(y))
        };
        lines.iter().map(near).enumerate().min_by(|a, b| a.1.1.total_cmp(&b.1.1)).map_or((0, 0.0), |(i, n)| (i, n.0))
    };
    let (p, q) = (on(a), on(b));
    let (p, q) = if (p.0, p.1) <= (q.0, q.1) { (p, q) } else { (q, p) };
    let long = |i: usize| lines[i].0.distance(lines[i].1);
    let mut out = [(p.0, Some(p.1)), (q.0, Some(q.1))];
    if p.0 < q.0 && long(p.0) - p.1 < width {
        out[0] = (p.0 + 1, None);
    }
    if out[0].0 < q.0 && q.1 < width {
        out[1] = (q.0 - 1, None);
    }
    out
}
