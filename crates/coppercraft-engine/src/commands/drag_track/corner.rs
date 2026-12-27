//! The rounded corners at the ends of a dragged track: each goes along the track beyond it, so that
//! the arc stays tangent to both. A half turn, as at the top of a bump, gets wider or narrower.

use coppercraft_model::geom::{Arc, Point, distance_to_segment, pt, segment_distance};
use coppercraft_model::pcb;

use super::super::drag::{TOUCH, left_off, nearest_on, on_arc};
use super::{Line, Plan, Slide};

/// What is left at least of a straight track between two corners, unless it was shorter.
const KEEP: f64 = 1_000.0;

/// A track shorter than this has no direction to speak of.
const SHORT: f64 = (4 * TOUCH) as f64;

/// How far the lines an arc is checked as may be off it.
const CHORD: i64 = 100;

type V = (f64, f64);

/// An arc between an end of the dragged track and one other track, tangent to both, with nothing
/// else joined to it.
pub(super) struct Corner {
    pub(super) arc: usize,
    pub(super) was: Arc,
    pub(super) width: i64,
    /// The arc starts at the dragged track.
    first: bool,
    /// Its end at the other track.
    q: Point,
    /// The other track, from its far end to the one at the arc.
    pub(super) next: usize,
    far: Point,
    near: Point,
    /// Out of the dragged track, and along the other one towards the arc.
    out: V,
    along: V,
    /// How far out the end at the other track is off that line: rounding that would show as a kink
    /// once that track is short.
    off_line: f64,
    /// From an end of the arc to where the two lines cross, in radii; None for a half turn.
    back: Option<f64>,
}

fn close(p: Point, q: Point) -> bool {
    (p.x - q.x).abs() <= TOUCH && (p.y - q.y).abs() <= TOUCH
}

fn unit(v: Point) -> V {
    let l = v.length().max(1.0);
    (v.x as f64 / l, v.y as f64 / l)
}

fn heading(deg: f64) -> V {
    let (s, c) = deg.to_radians().sin_cos();
    (c, s)
}

fn dot(a: V, b: V) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: V, b: V) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

/// The whole nanometres of the sum of `parts`, each a direction and how far that way.
fn sum(parts: &[(V, f64)]) -> Point {
    let (x, y) = parts.iter().fold((0.0, 0.0), |s, (v, by)| (s.0 + v.0 * by, s.1 + v.1 * by));
    pt(x.round() as i64, y.round() as i64)
}

/// `arc` as lines, each with its width; as Push Obstacles sees them with `push`.
pub(super) fn chords(arc: &Arc, width: i64, push: bool) -> impl Iterator<Item = (Line, i64)> + use<> {
    let slack = if push { super::ARC_SLACK } else { 0 };
    let path = arc.flatten(coppercraft_route::ARC_TOLERANCE.max(slack));
    (1..path.len()).map(move |i| ((path[i - 1], path[i]), width + 2 * slack))
}

/// The corners at the two ends of the track.
pub(super) fn corners(s: &Slide) -> [Option<Corner>; 2] {
    let found = [0, 1].map(|k| corner(s, k));
    // Two at one track leave it no far end that stays.
    if let [Some(a), Some(b)] = &found && a.next == b.next { [None, None] } else { found }
}

fn corner(s: &Slide, k: usize) -> Option<Corner> {
    let p = s.ends[k];
    if !s.layer.is_copper() || s.run.is_some_and(|r| r.stuck[k]) || s.ends[0].distance(s.ends[1]) <= SHORT {
        return None;
    }
    let arc = only(s, p, s.i)?;
    let pcb::Kind::Arc { arc: was, width, .. } = s.b.items[arc].kind else { return None };
    let first = close(was.start_point(), p);
    if first == close(was.end_point(), p) {
        return None;
    }
    let q = if first { was.end_point() } else { was.start_point() };
    let next = only(s, q, arc).filter(|&j| j != s.i)?;
    let pcb::Kind::Track { a, b, .. } = s.b.items[next].kind else { return None };
    let (near, far) = if close(a, q) { (a, b) } else { (b, a) };
    let length = near.distance(far);
    if !close(near, q) || length <= SHORT {
        return None;
    }
    // Which way the arc goes on at either end, coming from the dragged track.
    let turn = 90.0 * was.sweep.signum() * if first { 1.0 } else { -1.0 };
    let (at_p, at_q) = if first { (was.start, was.end_angle()) } else { (was.end_angle(), was.start) };
    let (from, to) = (heading(at_p + turn), heading(at_q + turn));
    let tangent = |v: V, w: V, len: f64| dot(v, w) > 0.0 && cross(v, w).abs() <= 0.005 + SHORT / len;
    let out = unit(Point::ZERO - s.ahead(k));
    if !tangent(out, from, s.ends[0].distance(s.ends[1])) || !tangent(unit(far - near), to, length) {
        return None;
    }
    // A short track says less well which way it runs than the arc does.
    let along = if length > 100_000.0 { unit(near - far) } else { (-to.0, -to.1) };
    let from_far = near - far;
    let off_line = -cross(along, (from_far.x as f64, from_far.y as f64));
    let sweep = was.sweep.abs();
    let half = (sweep - 180.0).abs() < 0.01;
    if !half && (sweep >= 180.0 || cross(along, out).abs() <= 0.02) || tied(s, &was, [arc, next]) {
        return None;
    }
    Some(Corner { arc, was, width, first, q, next, far, near, out, along, off_line: if half { 0.0 } else { off_line / cross(along, out) }, back: (!half).then(|| (sweep / 2.0).to_radians().tan()) })
}

/// The one track or arc at `q` besides `but`, if there is nothing else there.
fn only(s: &Slide, q: Point, but: usize) -> Option<usize> {
    let mut at = s.wiring.iter().copied().filter(|&j| j != but).filter(|&j| match &s.b.items[j].kind {
        pcb::Kind::Track { a, b, .. } => close(nearest_on(&[*a, *b], q), q),
        pcb::Kind::Arc { arc, .. } => on_arc(arc, q),
        _ => false,
    });
    at.next().filter(|_| at.next().is_none() && !s.held(q))
}

/// Whether a pad, a via or any track or arc but the dragged one and `own` touches the line of `arc`.
fn tied(s: &Slide, arc: &Arc, own: [usize; 2]) -> bool {
    let path = arc.flatten(CHORD);
    let reach = (arc.radius + 2 * CHORD) as f64;
    let touches = |line: &[Point]| line.windows(2).any(|l| path.windows(2).any(|w| segment_distance(l[0], l[1], w[0], w[1]) <= (CHORD + TOUCH) as f64));
    let wired = s.wiring.iter().filter(|&&j| j != s.i && !own.contains(&j)).any(|&j| match &s.b.items[j].kind {
        pcb::Kind::Track { a, b, .. } => distance_to_segment(arc.centre, *a, *b) <= reach && touches(&[*a, *b]),
        pcb::Kind::Arc { arc: o, .. } => arc.centre.distance(o.centre) <= reach + o.radius as f64 && touches(&o.flatten(CHORD)),
        _ => false,
    });
    wired || s.lands.iter().any(|l| arc.centre.distance(l.at) <= reach + 1.5 * l.reach as f64 && l.holds(s.layer, None, nearest_on(&path, l.at)))
}

impl Corner {
    /// How far along the other track the corner goes when the dragged one moves by `off`.
    fn slide(&self, off: Point) -> f64 {
        cross((off.x as f64, off.y as f64), self.out) / cross(self.along, self.out)
    }

    /// The end `p` of the dragged track moved by `off`, as if the corner were sharp.
    pub(super) fn sharp(&self, p: Point, off: Point) -> Point {
        p + self.back.map_or(off, |back| sum(&[(self.along, self.slide(off)), (self.out, back * self.was.radius as f64)]))
    }

    /// The smallest radius it may get: as length matching draws them, three quarters of the width.
    fn least(&self) -> f64 {
        (self.was.radius as f64).min(0.75 * self.width as f64)
    }

    /// The ends of `arc`, which is this one changed: at the dragged track, and at the other one.
    fn ends(&self, arc: &Arc) -> [Point; 2] {
        if self.first { [arc.start_point(), arc.end_point()] } else { [arc.end_point(), arc.start_point()] }
    }

    /// The halves of a half turn: at the dragged track, and at the other one.
    fn halves(&self) -> [Arc; 2] {
        let (w, half) = (self.was, self.was.sweep / 2.0);
        let two = [Arc { sweep: half, ..w }, Arc { start: (w.start + half).rem_euclid(360.0), sweep: half, ..w }];
        if self.first { two } else { [two[1], two[0]] }
    }
}

impl Slide<'_> {
    pub(super) fn bends(&self) -> bool {
        self.corners.iter().any(Option::is_some)
    }

    /// Put the rounded corners back where `plan` has the ends of the track with sharp ones; None when
    /// there is no room for one, or something would come loose.
    pub(super) fn bend(&self, off: Point, plan: &mut Plan) -> Option<()> {
        if !self.bends() {
            return Some(());
        }
        let cut = self.cut(off, plan)?;
        for (k, (c, cut)) in self.corners.iter().zip(cut).enumerate() {
            let Some(c) = c else { continue };
            let (p, r) = (self.ends[k], c.was.radius);
            let radius = if cut != 0.0 { (r as f64 - cut).floor() } else { r as f64 };
            if radius < c.least() {
                return None;
            }
            let less = r as f64 - radius;
            let mut arc = Arc { radius: radius as i64, ..c.was };
            let to = if let Some(back) = c.back {
                let v = c.was.centre - if c.first { c.was.start_point() } else { c.was.end_point() };
                let by = sum(&[(c.along, c.slide(off)), (c.out, c.off_line)]);
                arc.centre = c.was.centre + if less > 0.0 { sum(&[(c.along, c.slide(off)), (c.out, c.off_line + less * back), (unit(v), -less)]) } else { by };
                if less > 0.0 { c.ends(&arc) } else { [p + by, c.near + by] }
            } else if cut != 0.0 {
                // The top stays where it is, and the tracks reach on to it.
                arc.centre = c.was.centre + sum(&[((off.x as f64, off.y as f64), 0.5), (c.out, less)]);
                c.ends(&arc)
            } else {
                // Two quarters with a straight piece between them.
                let [mut mine, stays] = c.halves();
                let middle = c.ends(&stays)[0];
                mine.centre = mine.centre + off;
                plan.straight.push(((middle, c.ends(&mine)[1]), c.width));
                plan.bent.push((c.arc, mine));
                plan.curves.push((stays, c.width));
                plan.ends[k] = p + off;
                continue;
            };
            if plan.gone.contains(&c.next) || plan.moved.iter().any(|m| m.0 == c.next) {
                return None;
            }
            plan.moved.push((c.next, c.near, self.keeps(c, to[1], c.ends(&arc)[1])?));
            plan.bent.push((c.arc, arc));
            plan.ends[k] = to[0];
        }
        (self.run.is_some() || (plan.ends[1] - plan.ends[0]).dot(self.ends[1] - self.ends[0]) > 0).then_some(())
    }

    /// How much smaller each radius has to be for the straight tracks beside it to have room, or a
    /// half turn to be as wide as its tracks are apart.
    fn cut(&self, off: Point, plan: &Plan) -> Option<[f64; 2]> {
        let dir = self.ends[1] - self.ends[0];
        let mut cut = [0, 1].map(|k| {
            let Some(c) = &self.corners[k] else { return 0.0 };
            let Some(back) = c.back else {
                let wider = dot((off.x as f64, off.y as f64), unit(self.ends[k] - c.q));
                // Too little for a straight piece makes the turn that much larger.
                return if wider < KEEP { -wider / 2.0 } else { 0.0 };
            };
            let have = c.near.distance(c.far);
            let short = have.min(KEEP) - have - c.slide(off);
            if short > 1.0 { short / back } else { 0.0 }
        });
        if self.run.is_some() {
            return Some(cut);
        }
        // What the corners take of the dragged track.
        let takes = |cut: [f64; 2]| [0, 1].map(|k| self.corners[k].as_ref().and_then(|c| Some((c.was.radius as f64 - cut[k]) * c.back?)).unwrap_or(0.0));
        let [a, b] = takes(cut);
        let left = (plan.ends[1] - plan.ends[0]).dot(dir) as f64 / dir.length() - a - b;
        let short = dir.length().min(KEEP) - left;
        if short > 1.0 {
            if short >= a + b {
                return None;
            }
            for (cut, c) in cut.iter_mut().zip(&self.corners) {
                if let Some(c) = c && c.back.is_some() {
                    *cut += (c.was.radius as f64 - *cut) * short / (a + b);
                }
            }
        }
        Some(cut)
    }

    /// Where to end the other track of `c` so that everything joined to it still is: at `to`, or a
    /// nanometre at most from the `end` of the arc. Later drags do not see a branch that rounding
    /// took off its line, nor a corner whose track and arc drift apart.
    fn keeps(&self, c: &Corner, to: Point, end: Point) -> Option<Point> {
        let beside = (-1..=1).flat_map(|x| (-1..=1).map(move |y| end + pt(x, y)));
        let holds = |to: &Point| left_off(self.b, &self.wiring, &self.lands, &[self.i, c.arc, c.next], self.layer, (c.far, c.near), *to).is_none();
        std::iter::once(to).filter(|&to| close(to, end)).chain(std::iter::once(end)).chain(beside).find(holds)
    }
}
