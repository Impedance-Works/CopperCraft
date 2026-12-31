//! Polygon building blocks on i_overlay's i64 engine. Every curved shape is approximated from
//! the outside (tangent polygons), so a grown obstacle is never smaller than the true one.

use coppercraft_geom::{Point, distance_to_segment, pt};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::core::relate::IntRelate;
use i_overlay::core::solver::Solver;
use i_overlay::i_float::int::point::IntPoint;
use crate::cross;
use std::borrow::Cow;

pub type Ip = IntPoint<i64>;
pub type Contour = Vec<Ip>;
pub type Shape = Vec<Contour>;
pub type Shapes = Vec<Shape>;

/// Extra nanometres added to every radius, to absorb rounding to the integer grid.
pub const ROUND: f64 = 2.0;

pub fn ip(p: Point) -> Ip {
    IntPoint::new(p.x, p.y)
}

pub fn ipf(x: f64, y: f64) -> Ip {
    IntPoint::new(x.round() as i64, y.round() as i64)
}

pub fn point(p: Ip) -> Point {
    pt(p.x, p.y)
}

pub fn signed_area(c: &[Ip]) -> f64 {
    let mut a = 0.0;
    for i in 0..c.len() {
        let (p, q) = (c[i], c[(i + 1) % c.len()]);
        a += p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64;
    }
    a / 2.0
}

/// A ring as a contour wound counter-clockwise (`ccw`) or clockwise.
pub fn ring(pts: &[Point], ccw: bool) -> Contour {
    let mut c: Contour = pts.iter().map(|p| ip(*p)).collect();
    if (signed_area(&c) > 0.0) != ccw {
        c.reverse();
    }
    c
}

/// Rings of a polygon with holes: outline counter-clockwise, holes clockwise.
pub fn polygon(rings: &[Vec<Point>]) -> Vec<Contour> {
    rings.iter().enumerate().filter(|(_, r)| r.len() >= 3).map(|(i, r)| ring(r, i == 0)).collect()
}

fn segments(r: f64, tol: f64, sweep: f64) -> usize {
    let r = r.max(1.0);
    let step = 2.0 * (1.0 - (tol / r).min(1.0)).acos();
    ((sweep / step.max(1e-3)).ceil() as usize).clamp(8, 512)
}

/// A polygon around a circle: its edges are tangent to the circle, so it contains the circle.
pub fn circle(c: (f64, f64), r: f64, tol: f64) -> Contour {
    let r = r + ROUND;
    let n = segments(r, tol, std::f64::consts::TAU);
    let step = std::f64::consts::TAU / n as f64;
    let big = r / (step / 2.0).cos();
    (0..n).map(|i| {
        let a = step * i as f64;
        ipf(c.0 + big * a.cos(), c.1 + big * a.sin())
    }).collect()
}

/// A rectangle around a segment, `r` either side, counter-clockwise.
pub fn bar(a: (f64, f64), b: (f64, f64), r: f64) -> Option<Contour> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    if len < 1.0 {
        return None;
    }
    let r = r + ROUND;
    let (nx, ny) = (-dy / len * r, dx / len * r);
    Some(vec![ipf(a.0 - nx, a.1 - ny), ipf(b.0 - nx, b.1 - ny), ipf(b.0 + nx, b.1 + ny), ipf(a.0 + nx, a.1 + ny)])
}

/// Every point within `r` of segment `a`..`b`.
pub fn capsule(a: (f64, f64), b: (f64, f64), r: f64, tol: f64, out: &mut Vec<Contour>) {
    if r <= 0.0 {
        return;
    }
    out.push(circle(a, r, tol));
    if let Some(bar) = bar(a, b, r) {
        out.push(bar);
        out.push(circle(b, r, tol));
    }
}

/// Every point within `r` of a closed ring's boundary.
///
/// The bars of the two edges at a vertex already cover the disc around it except for a wedge
/// on the outside of the turn, so each vertex adds only that wedge (a fan tangent to the
/// circle) instead of a whole circle. Fills have thousands of short edges along their arcs,
/// and a full circle at each made the union, and so every pour and DRC, seconds long.
pub fn stroke_ring(c: &[Ip], r: f64, tol: f64, out: &mut Vec<Contour>) {
    if r <= 0.0 {
        return;
    }
    let f = |p: Ip| (p.x as f64, p.y as f64);
    let n = c.len();
    for i in 0..n {
        let (o, p, q) = (f(c[(i + n - 1) % n]), f(c[i]), f(c[(i + 1) % n]));
        if let Some(b) = bar(p, q, r) {
            out.push(b);
        }
        let (e1, e2) = ((p.0 - o.0, p.1 - o.1), (q.0 - p.0, q.1 - p.1));
        if e1.0.hypot(e1.1) < 1.0 || e2.0.hypot(e2.1) < 1.0 {
            out.push(circle(p, r, tol));
            continue;
        }
        let (a1, a2) = (e1.1.atan2(e1.0), e2.1.atan2(e2.0));
        let turn = (a2 - a1 + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        if turn.abs() < 1e-9 {
            continue;
        }
        // The gap is between the two edges' normals on the outside of the turn: the right-hand
        // normals for a left turn, swept counter-clockwise; the left-hand ones for a right turn,
        // swept from the second edge's normal.
        let start = if turn > 0.0 { a1 - std::f64::consts::FRAC_PI_2 } else { a2 + std::f64::consts::FRAC_PI_2 };
        out.push(wedge(p, r, tol, start, turn.abs()));
    }
}

/// How far a ring's points may be from the straight pieces [`thinned`] makes of it, in nanometres.
pub const STRAY: f64 = 2000.0;

/// Whether the ring has many edges far shorter than `r`, as traced artwork and halftone dots have.
/// What is drawn round them all lies on each other.
pub fn tiny_edges(c: &[Ip], r: f64) -> bool {
    let n = c.len();
    n >= 16 && (0..n).map(|i| point(c[i]).distance(point(c[(i + 1) % n]))).sum::<f64>() < n as f64 * r / 4.0
}

/// A clean ring less runs of points that the rest pass within [`STRAY`] of: grown by that much more, it
/// holds all that the exact one does. For crowds of [`tiny_edges`]: a cut pays for every pair of
/// edges that cross, and thousands on one spot take minutes.
pub fn thinned(c: &[Ip]) -> Vec<Ip> {
    const RUN: usize = 200;
    let n = c.len();
    let (mut out, mut i) = (vec![c[0]], 0);
    while i < n {
        let ok = |j: usize| (i + 1..j).all(|k| distance_to_segment(point(c[k]), point(c[i]), point(c[j % n])) <= STRAY);
        let mut j = i + 1;
        while j < n && j - i < RUN && ok(j + 1) {
            j += 1;
        }
        if j < n {
            out.push(c[j]);
        }
        i = j;
    }
    out
}

/// A counter-clockwise fan from `c` around the arc of radius `r` from angle `start` through
/// `sweep`, its outer edges tangent to the circle so it contains the true sector.
fn wedge(c: (f64, f64), r: f64, tol: f64, start: f64, sweep: f64) -> Contour {
    let r = r + ROUND;
    let full = segments(r, tol, std::f64::consts::TAU);
    let k = ((sweep / std::f64::consts::TAU * full as f64).ceil() as usize).max(1);
    let step = sweep / k as f64;
    let big = r / (step / 2.0).cos();
    let mut pts = vec![ipf(c.0, c.1), ipf(c.0 + r * start.cos(), c.1 + r * start.sin())];
    for j in 0..k {
        let a = start + step * (j as f64 + 0.5);
        pts.push(ipf(c.0 + big * a.cos(), c.1 + big * a.sin()));
    }
    let end = start + sweep;
    pts.push(ipf(c.0 + r * end.cos(), c.1 + r * end.sin()));
    pts
}

/// A ring moved by `r` to its right (`out`: a polygon grows, its holes shrink) or its left.
///
/// The result may cross itself, but winds round each point as often as `c` does, plus (out) or
/// minus once for each edge or corner that comes within `r` of the point on that side. So rings of
/// clean shapes moved together make the grown shapes by non-zero winding, and the shrunk ones by
/// positive winding, with an edge for an edge: a fraction of what [`stroke_ring`] draws.
pub fn offset(c: &[Ip], r: f64, tol: f64, out: bool) -> Contour {
    moved(c, r, tol, out, false)
}

/// [`offset`] outwards with its arcs drawn inside the true ones: a shrunk shape grown again stays
/// within what it was.
pub fn regrown(c: &[Ip], r: f64, tol: f64) -> Contour {
    moved(c, r, tol, true, true)
}

fn moved(c: &[Ip], r: f64, tol: f64, out: bool, within: bool) -> Contour {
    let r = r + ROUND;
    let side = if out { 1.0 } else { -1.0 };
    let full = segments(r, tol, std::f64::consts::TAU) as f64;
    let mut c = c.to_vec();
    c.dedup();
    if c.len() > 1 && c.first() == c.last() {
        c.pop();
    }
    let n = c.len();
    if n < 2 {
        return vec![];
    }
    // Each edge's length, its direction and the angle of its side.
    let edge = |i: usize| {
        let (p, q) = (c[i % n], c[(i + 1) % n]);
        let (dx, dy) = ((q.x - p.x) as f64, (q.y - p.y) as f64);
        let len = dx.hypot(dy);
        (len, dx / len, dy / len)
    };
    let mut pts = Vec::with_capacity(n + n / 2);
    let mut before = edge(n - 1);
    for (i, p) in c.iter().enumerate() {
        let next = edge(i);
        let ((l1, x1, y1), (l2, x2, y2)) = (before, next);
        before = next;
        let (x, y) = (p.x as f64, p.y as f64);
        let mut turn = (x1 * y2 - y1 * x2).atan2(x1 * x2 + y1 * y2);
        if turn.abs() > std::f64::consts::PI - 1e-9 {
            // Straight back, as at the end of a track, is a gap on either side.
            turn = std::f64::consts::PI * side;
        }
        let (n1, n2) = ((y1 * side, -x1 * side), (y2 * side, -x2 * side));
        if turn * side >= 0.0 {
            // A gap opens: an arc of edges that touch the circle. The first and last lie on the
            // moved edges, so a slight turn takes one point.
            let k = ((turn.abs() / std::f64::consts::TAU * full).ceil()).max(1.0);
            let step = turn / k;
            let (big, start) = (r / (step / 2.0).cos(), n1.1.atan2(n1.0));
            if within && big - r > 0.5 {
                pts.extend((0..=k as usize).map(|j| {
                    let a = start + step * j as f64;
                    ipf(x + r * a.cos(), y + r * a.sin())
                }));
                continue;
            }
            pts.extend((0..k as usize).map(|j| {
                let a = start + step * (j as f64 + 0.5);
                ipf(x + big * a.cos(), y + big * a.sin())
            }));
            continue;
        }
        let back = r * (turn.abs() / 2.0).tan();
        if back <= l1.min(l2) / 2.0 {
            // The moved edges cross: up to there.
            pts.push(ipf(x + r * n1.0 - back * x1, y + r * n1.1 - back * y1));
        } else {
            pts.extend([ipf(x + r * n1.0, y + r * n1.1), *p, ipf(x + r * n2.0, y + r * n2.1)]);
        }
    }
    pts
}

/// Rings as clean ones, that neither cross nor touch themselves or each other.
pub fn clean(rings: Vec<Contour>) -> Vec<Contour> {
    match &rings[..] {
        [one] if convex(one) => rings,
        _ => cross::sure(&rings, &[], cross::Keep::LessAnyWay, false, &bounds(rings.iter().flatten())),
    }
}

pub fn convex(c: &Contour) -> bool {
    let n = c.len();
    // Turning left all the way, and round only once.
    let side = |i: usize| (c[(i + 1) % n].x - c[i % n].x, c[(i + 1) % n].y - c[i % n].y);
    let up = |d: (i64, i64)| d.1 > 0 || d.1 == 0 && d.0 > 0;
    n > 2 && (0..n).all(|i| { let (a, b) = (side(i), side(i + 1)); i128::from(a.0) * i128::from(b.1) > i128::from(a.1) * i128::from(b.0) }) && (0..n).filter(|i| up(side(*i)) != up(side(i + 1))).count() == 2
}

/// Whether `p` lies between `a` and `b`, within `off` of the line.
pub fn on_line(a: Ip, p: Ip, b: Ip, off: f64) -> bool {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let (px, py) = ((p.x - a.x) as f64, (p.y - a.y) as f64);
    let (len, along) = (dx.hypot(dy), px * dx + py * dy);
    len > 0.0 && along >= 0.0 && along <= len * len && (px * dy - py * dx).abs() <= off * len
}

/// How far `p` is from the line from `a` to `b`.
pub fn apart(a: Ip, b: Ip, p: Ip) -> f64 {
    let (dx, dy, px, py) = ((b.x - a.x) as f64, (b.y - a.y) as f64, (p.x - a.x) as f64, (p.y - a.y) as f64);
    let along = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
    let (x, y) = (px - along * dx, py - along * dy);
    (x * x + y * y).sqrt()
}

/// Resolve loose contours into shapes. Contours combine by non-zero winding, so a clockwise
/// hole only cancels the outline it sits in.
pub fn union(contours: &[Contour]) -> Shapes {
    if contours.is_empty() {
        return vec![];
    }
    let mut o: Overlay<i64> = Overlay::new(contours.iter().map(Vec::len).sum());
    for c in contours {
        o.add_contour(c, ShapeType::Subject);
    }
    o.overlay(OverlayRule::Subject, FillRule::NonZero)
}

/// Loose contours against others, both sides by `fill`. A list suits the small parts a pour is cut
/// into, on a thread each, better than what i_overlay would choose.
pub fn combine<'a>(a: impl IntoIterator<Item = &'a Contour>, b: &[Contour], rule: OverlayRule, fill: FillRule) -> Shapes {
    let mut o: Overlay<i64> = Overlay::new_custom(b.iter().map(Vec::len).sum::<usize>() * 2, Default::default(), Solver::LIST);
    a.into_iter().for_each(|c| o.add_contour(c, ShapeType::Subject));
    b.iter().for_each(|c| o.add_contour(c, ShapeType::Clip));
    o.overlay(rule, fill)
}

pub fn op(a: &Shapes, b: &Shapes, rule: OverlayRule) -> Shapes {
    if b.is_empty() {
        return match rule {
            OverlayRule::Intersect => vec![],
            _ => a.clone(),
        };
    }
    if a.is_empty() {
        return match rule {
            OverlayRule::Union => b.clone(),
            _ => vec![],
        };
    }
    Overlay::from_subj_and_clip(a, b).overlay(rule, FillRule::NonZero)
}

/// The outlines of what the ring `now` covers and `was` did not.
pub fn added(was: &[Point], now: &[Point]) -> Vec<Vec<Point>> {
    let shapes = |r| union(&[ring(r, true)]);
    let new = op(&shapes(now), &shapes(was), OverlayRule::Difference);
    new.into_iter().filter_map(|s| Some(s.into_iter().next()?.into_iter().map(point).collect())).collect()
}

pub fn overlaps(a: &Shape, b: &Shapes) -> bool {
    !b.is_empty() && a.interiors_intersect(b)
}

/// Morphological opening by a disc of radius `r`: drops necks and slivers narrower than `2r`.
/// The result never leaves `f`.
pub fn open(f: &Shapes, r: f64, tol: f64) -> Shapes {
    open_in(f, r, tol, None)
}

/// [`open`], of which only the part in the box `within` is wanted.
pub fn open_in(f: &Shapes, r: f64, tol: f64, within: Option<&Bounds>) -> Shapes {
    if f.is_empty() {
        return vec![];
    }
    // Winding round what is outside the box less than once drops it.
    let outside = within.map(|w| w.around(&w.join(&bounds(f.iter().flatten().flatten())).grow(1000))).unwrap_or_default();
    let mut limit: Vec<Contour> = f.iter().flatten().cloned().collect();
    limit.extend(outside.into_iter().map(|mut c| { c.reverse(); c }));
    if r <= 0.0 {
        return if within.is_none() { f.clone() } else { combine(&limit, &[], OverlayRule::Subject, FillRule::Positive) };
    }
    let moved = |s: &Shapes, r: f64, out: bool| s.iter().flatten().map(|c| offset(c, r, tol, out)).collect::<Vec<_>>();
    let eroded = combine(&moved(f, r, false), &[], OverlayRule::Subject, FillRule::Positive);
    if eroded.is_empty() {
        return vec![];
    }
    // A little wider than it was narrowed, so that where nothing goes the edge stays as it was.
    combine(&moved(&eroded, r + 2.0 * ROUND, true), &limit, OverlayRule::Intersect, FillRule::Positive)
}

pub fn area(s: &Shape) -> f64 {
    s.iter().map(|c| signed_area(c)).sum()
}

/// An axis-aligned box on the integer grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub lo: Ip,
    pub hi: Ip,
}

/// The box around some points.
pub fn bounds<'a>(pts: impl IntoIterator<Item = &'a Ip>) -> Bounds {
    let mut b = Bounds { lo: IntPoint::new(i64::MAX, i64::MAX), hi: IntPoint::new(i64::MIN, i64::MIN) };
    for p in pts {
        (b.lo.x, b.lo.y, b.hi.x, b.hi.y) = (b.lo.x.min(p.x), b.lo.y.min(p.y), b.hi.x.max(p.x), b.hi.y.max(p.y));
    }
    b
}

impl Bounds {
    pub fn grow(self, d: i64) -> Self {
        Bounds { lo: IntPoint::new(self.lo.x - d, self.lo.y - d), hi: IntPoint::new(self.hi.x + d, self.hi.y + d) }
    }
    pub fn meets(&self, o: &Bounds) -> bool {
        self.lo.x <= o.hi.x && o.lo.x <= self.hi.x && self.lo.y <= o.hi.y && o.lo.y <= self.hi.y
    }
    pub fn has(&self, p: Ip) -> bool {
        self.lo.x <= p.x && p.x <= self.hi.x && self.lo.y <= p.y && p.y <= self.hi.y
    }
    /// Whether the line from `a` to `b` reaches the box, give or take rounding.
    pub fn crossed(&self, a: Ip, b: Ip) -> bool {
        let (mut from, mut to) = (0.0f64, 1.0f64);
        for (a, b, lo, hi) in [(a.x, b.x, self.lo.x, self.hi.x), (a.y, b.y, self.lo.y, self.hi.y)] {
            if a == b {
                if a < lo || a > hi {
                    return false;
                }
                continue;
            }
            let at = |v: i64| (v - a) as f64 / (b - a) as f64;
            let (u, v) = (at(lo), at(hi));
            (from, to) = (from.max(u.min(v)), to.min(u.max(v)));
        }
        from <= to + 1e-9
    }
    /// The box around both.
    pub fn join(&self, o: &Bounds) -> Self {
        Bounds { lo: IntPoint::new(self.lo.x.min(o.lo.x), self.lo.y.min(o.lo.y)), hi: IntPoint::new(self.hi.x.max(o.hi.x), self.hi.y.max(o.hi.y)) }
    }
    /// Four boxes that cover what of `all` is outside this one, counter-clockwise.
    pub fn around(&self, all: &Bounds) -> Vec<Contour> {
        let (a, b, lo, hi) = (all.lo, all.hi, self.lo, self.hi);
        [(a.x, a.y, lo.x, b.y), (hi.x, a.y, b.x, b.y), (lo.x, a.y, hi.x, lo.y), (lo.x, hi.y, hi.x, b.y)].into_iter()
            .filter(|(x, y, u, v)| x < u && y < v).map(|(x, y, u, v)| Bounds { lo: IntPoint::new(x, y), hi: IntPoint::new(u, v) }.contour()).collect()
    }
    /// The ring `c` without points that cannot matter in the box: of a run past one side of it,
    /// only the ends stay. The edges that reach the box are untouched, and so is how often the
    /// ring winds round each point in it.
    pub fn keep<'a>(&self, c: &'a [Ip]) -> Cow<'a, [Ip]> {
        let mut c = Cow::Borrowed(c);
        for past in [&|p: &Ip| p.x < self.lo.x, &|p: &Ip| p.x > self.hi.x, &|p: &Ip| p.y < self.lo.y, &|p: &Ip| p.y > self.hi.y] as [&dyn Fn(&Ip) -> bool; 4] {
            let n = c.len();
            if c.iter().any(past) {
                c = Cow::Owned((0..n).filter(|i| !(past(&c[*i]) && past(&c[(i + 1) % n]) && past(&c[(i + n - 1) % n]))).map(|i| c[i]).collect());
            }
        }
        c
    }
    /// The box as a counter-clockwise contour.
    pub fn contour(&self) -> Contour {
        vec![self.lo, IntPoint::new(self.hi.x, self.lo.y), self.hi, IntPoint::new(self.lo.x, self.hi.y)]
    }
}

/// Loose contours, combined by non-zero winding, to test shapes against.
pub struct Pieces {
    /// Each contour with its box and, where it has one, a grid point well inside it.
    contours: Vec<(Bounds, Contour, Option<Ip>)>,
}

impl Pieces {
    pub fn new(contours: Vec<Contour>) -> Self {
        // A clockwise ring is a hole: a middle in one may not be copper at all.
        let holes: Vec<(Bounds, Contour)> = contours.iter().filter(|c| signed_area(c) <= 0.0).map(|c| (bounds(c), c.clone())).collect();
        let solid = |m: &Ip| !holes.iter().any(|(b, h)| b.has(*m) && inside(std::slice::from_ref(h), *m));
        Pieces { contours: contours.into_iter().map(|c| (bounds(&c), middle(&c).filter(solid), c)).map(|(b, m, c)| (b, c, m)).collect() }
    }

    /// Whether `sh` and the contours share any area. A contour whose middle is inside `sh` settles
    /// it, which almost every piece of a fill finds at once; only the rest pay for an overlay, and
    /// then only with the contours near them.
    pub fn overlap(&self, sh: &Shape) -> bool {
        let b = bounds(sh.iter().flatten());
        if self.contours.iter().any(|(_, _, m)| m.is_some_and(|m| b.has(m) && inside(sh, m))) {
            return true;
        }
        let near: Vec<Contour> = self.contours.iter().filter(|(r, ..)| r.meets(&b)).map(|(_, c, _)| c.clone()).collect();
        overlaps(sh, &union(&near))
    }
}

/// The mean of the vertices of a convex counter-clockwise contour, if that is strictly inside it.
fn middle(c: &Contour) -> Option<Ip> {
    let n = c.len();
    let turn = |i: usize| {
        let (a, b, d) = (c[i], c[(i + 1) % n], c[(i + 2) % n]);
        i128::from(b.x - a.x) * i128::from(d.y - b.y) - i128::from(b.y - a.y) * i128::from(d.x - b.x)
    };
    if n < 3 || (0..n).any(|i| turn(i) < 0) {
        return None;
    }
    let m = IntPoint::new(c.iter().map(|p| p.x).sum::<i64>() / n as i64, c.iter().map(|p| p.y).sum::<i64>() / n as i64);
    inside(std::slice::from_ref(c), m).then_some(m)
}

/// Whether `p` is strictly inside the rings (outline and holes, even-odd); a point on an edge is not.
pub fn inside(rings: &[Contour], p: Ip) -> bool {
    let mut odd = false;
    for c in rings {
        for i in 0..c.len() {
            let (a, b) = (c[i], c[(i + 1) % c.len()]);
            if a.y.min(b.y) > p.y || a.y.max(b.y) < p.y {
                continue;
            }
            let side = i128::from(b.x - a.x) * i128::from(p.y - a.y) - i128::from(b.y - a.y) * i128::from(p.x - a.x);
            if side == 0 && a.x.min(b.x) <= p.x && p.x <= a.x.max(b.x) {
                return false;
            }
            if (a.y > p.y) != (b.y > p.y) && (side > 0) == (b.y > a.y) {
                odd = !odd;
            }
        }
    }
    odd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_crosses_a_box_only_where_it_reaches_it() {
        let b = Bounds { lo: Ip::new(0, 0), hi: Ip::new(100, 100) };
        for (a, z, crosses) in [((-50, 50), (150, 50), true), ((-10, 120), (120, -10), true), ((-10, 95), (95, 250), false), ((20, 20), (30, 30), true), ((101, 0), (101, 100), false), ((50, 50), (50, 50), true)] {
            assert_eq!(b.crossed(Ip::new(a.0, a.1), Ip::new(z.0, z.1)), crosses, "{a:?} to {z:?}");
        }
    }

    #[test]
    fn a_moved_ring_clears_as_much_as_a_drawn_one() {
        let ring = |p: &[(i64, i64)]| p.iter().map(|(x, y)| Ip::new(x * 1000, y * 1000)).collect::<Contour>();
        // Corners both ways, a slot narrower than the distance, and lines there and back.
        for c in [ring(&[(0, 0), (900, 0), (900, 900), (500, 900), (500, 300), (420, 300), (420, 900), (0, 900)]), ring(&[(0, 0), (700, 0)]), ring(&[(0, 0), (-300, 800)])] {
            for r in [30_000.0, 100_000.0, 400_000.0] {
                let mut drawn = vec![c.clone()];
                stroke_ring(&c, r, 1000.0, &mut drawn);
                let left = op(&union(&drawn), &union(&[offset(&c, r, 1000.0, true)]), OverlayRule::Xor);
                assert!(open(&left, 1100.0, 100.0).is_empty(), "{} points by {r}", c.len());
            }
        }
    }
}
