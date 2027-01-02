//! Where a pattern can go: along the straight track it sits in.

use super::pattern::{SAME, straighten};
use super::shape::Frame;
use coppercraft_geom::{Coord, Point, pt};
use coppercraft_model::pcb::{Board, Kind};
use coppercraft_model::tuning::{Lane, Tuning, TuningStyle};

fn lane_ends(l: &Lane) -> Option<(Point, Point)> {
    Some((l.base.first()?.a, l.base.last()?.b))
}

fn middle(a: Point, b: Point) -> Point {
    pt((a.x + b.x) / 2, (a.y + b.y) / 2)
}

/// `p` along the direction `d` from `from`, in `d` units.
fn ahead(from: Point, d: Point, p: Point) -> f64 {
    (p.x - from.x) as f64 * d.x as f64 + (p.y - from.y) as f64 * d.y as f64
}

/// The two ends of the straight run a pattern replaced, in the middle of the lanes of a pair.
pub fn run_ends(t: &Tuning) -> Option<(Point, Point)> {
    let (s0, e0) = lane_ends(t.lanes.first()?)?;
    let [_, l1] = t.lanes.as_slice() else { return Some((s0, e0)) };
    let (s1, e1) = lane_ends(l1)?;
    let (s1, e1) = if ahead(s0, e0 - s0, s1) > ahead(s0, e0 - s0, e1) { (e1, s1) } else { (s1, e1) };
    Some((middle(s0, s1), middle(e0, e1)))
}

/// The straight track the pattern sits in, middle of both lanes for a pair, in run order.
pub fn host_lines(b: &Board, t: &Tuning) -> Option<Vec<(Point, Point)>> {
    let mut flat = b.clone();
    let hosts = straighten(&mut flat, t.id).ok()?;
    let l0 = hosts.first()?.lines.as_slice();
    if l0.is_empty() {
        return None;
    }
    match t.lanes.as_slice() {
        [_, _] if hosts.len() >= 2 && hosts[1].lines.len() == l0.len() => {
            let (s0, e0) = lane_ends(&t.lanes[0])?;
            let mut l1: Vec<(Point, Point)> = hosts[1].lines.to_vec();
            if let (Some(first), Some(last)) = (l1.first(), l1.last())
                && ahead(s0, e0 - s0, first.0) > ahead(s0, e0 - s0, last.1)
            {
                l1.reverse();
                for s in &mut l1 {
                    *s = (s.1, s.0);
                }
            }
            Some(l0.iter().zip(&l1).map(|(&(a0, b0), &(a1, b1))| (middle(a0, a1), middle(b0, b1))).collect())
        }
        _ => Some(l0.to_vec()),
    }
}

/// How far along `segments` the point nearest `at` is.
pub fn along(segments: &[(Point, Point)], at: Point) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    let mut base = 0.0;
    for &(a, b) in segments {
        let (d, len) = (b - a, a.distance(b));
        let t = if len == 0.0 { 0.0 } else { (ahead(a, d, at) / (len * len)).clamp(0.0, 1.0) };
        let near = pt(a.x + (d.x as f64 * t).round() as Coord, a.y + (d.y as f64 * t).round() as Coord);
        let off = near.distance(at);
        if best.is_none_or(|x| off < x.0) {
            best = Some((off, base + t * len));
        }
        base += len;
    }
    best.map(|x| x.1)
}

/// The point `coord` along `segments`.
pub fn point_along(segments: &[(Point, Point)], coord: f64) -> Option<Point> {
    let mut base = 0.0;
    for &(a, b) in segments {
        let len = a.distance(b);
        if len > 0.0 && coord <= base + len {
            let t = ((coord - base) / len).clamp(0.0, 1.0);
            return Some(pt(a.x + ((b.x - a.x) as f64 * t).round() as Coord, a.y + ((b.y - a.y) as f64 * t).round() as Coord));
        }
        base += len;
    }
    segments.last().map(|s| s.1)
}

/// The run of `t` moved `by` along its track, toward its end, and no further than that track
/// goes. None when that moves nothing.
pub fn slid(b: &Board, t: &Tuning, by: f64) -> Option<(Point, Point)> {
    let lines = host_lines(b, t)?;
    let (start, end) = run_ends(t)?;
    let (from, to) = (along(&lines, start)?, along(&lines, end)?);
    let total: f64 = lines.iter().map(|&(a, b)| a.distance(b)).sum();
    let by = (if to < from { -by } else { by }).clamp(-from.min(to), (total - from.max(to)).max(0.0));
    if by.abs() < 2.0 {
        return None;
    }
    Some((point_along(&lines, from + by)?, point_along(&lines, to + by)?))
}

/// How far along the track a move by `d` takes pattern `t`: what of it goes along the track.
pub fn along_track(b: &Board, t: &Tuning, d: Point) -> Option<f64> {
    let lines = host_lines(b, t)?;
    let (start, end) = run_ends(t)?;
    let mid = middle(start, end);
    let by = along(&lines, mid + d)? - along(&lines, mid)?;
    Some(if along(&lines, end)? < along(&lines, start)? { -by } else { by })
}

/// Which side of its run the bumps of `t` start on: +1 for the left.
pub fn side_of(b: &Board, t: &Tuning) -> Option<i8> {
    let lane = t.lanes.first()?;
    let (from, to) = (lane.base.first()?.a, lane.base.first()?.b);
    let f = Frame::new(from, to);
    let mut off = b.lane_items(lane).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some([a, b]) } else { None }).flatten().map(|p| f.local(p)).filter(|p| p.1.abs() > SAME);
    // A trombone starts on the side its first step goes to, whichever way it is listed.
    let first = if t.settings.style == TuningStyle::Trombone { off.min_by(|a, b| a.0.total_cmp(&b.0))? } else { off.next()? }.1;
    // A pair is drawn from the middle of its two tracks.
    Some(if first > 0.0 { 1 } else { -1 })
}
