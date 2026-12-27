//! Surfaces: a point and its two tangents at (u, v), (u, v) at a point, and where a mesh of the
//! surface needs lines so that it stays within the tolerance.

use super::curve::{Curve, MAX_TURN, divide, turn};
use super::vec::{Frame, Knots, V, add, cross, dist, dot, len, mul, off, sub, unit};
use std::f64::consts::{FRAC_PI_2, TAU};

pub type Uv = [f64; 2];

#[derive(Clone, Debug)]
pub enum Surface {
    Plane(Frame),
    /// A cylinder, or a cone whose radius grows by `slope` for each unit of height.
    Cone { at: Frame, r: f64, slope: f64 },
    Sphere { at: Frame, r: f64 },
    Torus { at: Frame, big: f64, small: f64 },
    /// `u` along the curve, `v` along the unit direction.
    Extruded { curve: Curve, along: V },
    /// `u` round the frame's z axis, `v` along the curve.
    Turned { curve: Curve, at: Frame },
    Spline(Net),
}

#[derive(Clone, Debug)]
pub struct Net {
    knots: [Knots; 2],
    /// Control points times their weight, and the weight; `v` runs fastest.
    points: Vec<[f64; 4]>,
    period: [Option<f64>; 2],
    /// Points spread over the surface, to start a search from.
    seeds: Vec<(Uv, V)>,
}

impl Net {
    pub fn new(knots: [Knots; 2], points: Vec<[f64; 4]>) -> Net {
        let mut net = Net { knots, points, period: [None; 2], seeds: vec![] };
        let along = |k: &Knots, per: usize| -> Vec<f64> {
            let b = k.breaks();
            let per = per.min(64 / b.len()).max(1);
            let mut t: Vec<f64> = b.windows(2).flat_map(|w| (0..per).map(move |i| w[0] + (w[1] - w[0]) * i as f64 / per as f64)).collect();
            t.push(k.domain().1);
            t
        };
        let (us, vs) = (along(&net.knots[0], 4), along(&net.knots[1], 4));
        let seeds: Vec<(Uv, V)> = us.iter().flat_map(|u| vs.iter().map(move |v| [*u, *v])).map(|q| (q, net.at(q).0)).collect();
        let size = seeds.iter().map(|s| dist(s.1, seeds[0].1)).fold(0.0, f64::max);
        let (nu, nv) = (us.len(), vs.len());
        let same = |a: usize, b: usize| dist(seeds[a].1, seeds[b].1) < 1e-6 * size;
        let span = |k: &Knots| k.domain().1 - k.domain().0;
        if (0..nv).all(|j| same(j, (nu - 1) * nv + j)) {
            net.period[0] = Some(span(&net.knots[0]));
        }
        if (0..nu).all(|i| same(i * nv, i * nv + nv - 1)) {
            net.period[1] = Some(span(&net.knots[1]));
        }
        net.seeds = seeds;
        net
    }

    fn inside(&self, axis: usize, t: f64) -> f64 {
        let (lo, hi) = self.knots[axis].domain();
        match self.period[axis] {
            Some(p) if t < lo || t > hi => lo + (t - lo).rem_euclid(p),
            _ => t.clamp(lo, hi),
        }
    }

    fn at(&self, q: Uv) -> (V, V, V) {
        let (fu, nu, du) = self.knots[0].basis(self.inside(0, q[0]));
        let (fv, nv, dv) = self.knots[1].basis(self.inside(1, q[1]));
        let row = self.knots[1].knots.len() - self.knots[1].degree - 1;
        let (mut p, mut a, mut b) = ([0.0; 4], [0.0; 4], [0.0; 4]);
        for i in 0..=self.knots[0].degree {
            let (mut s, mut d) = ([0.0; 4], [0.0; 4]);
            let start = (fu + i) * row + fv;
            for (j, c) in self.points[start..=start + self.knots[1].degree].iter().enumerate() {
                for k in 0..4 {
                    s[k] += c[k] * nv[j];
                    d[k] += c[k] * dv[j];
                }
            }
            for k in 0..4 {
                p[k] += s[k] * nu[i];
                a[k] += s[k] * du[i];
                b[k] += d[k] * nu[i];
            }
        }
        let (q, a) = divide(p, a);
        (q, a, divide(p, b).1)
    }

    /// Gauss-Newton from `q`.
    fn close_in(&self, mut q: Uv, p: V) -> (Uv, f64) {
        let mut best = (q, f64::MAX);
        for _ in 0..16 {
            let (s, a, b) = self.at(q);
            let d = sub(p, s);
            let e = len(d);
            if e < best.1 {
                best = (q, e);
            }
            let (aa, ab, bb) = (dot(a, a), dot(a, b), dot(b, b));
            let damp = 1e-10 * (aa + bb) + 1e-300;
            let (aa, bb) = (aa + damp, bb + damp);
            let det = aa * bb - ab * ab;
            if e < 1e-10 || det <= 0.0 {
                break;
            }
            let (x, y) = (dot(d, a), dot(d, b));
            let step = [(x * bb - y * ab) / det, (y * aa - x * ab) / det];
            let mut moved = 0.0f64;
            for k in 0..2 {
                let (lo, hi) = self.knots[k].domain();
                let to = q[k] + step[k].clamp(lo - hi, hi - lo) * if step[k].abs() > (hi - lo) / 4.0 { 0.25 } else { 1.0 };
                let to = if self.period[k].is_some() { to } else { to.clamp(lo, hi) };
                moved = moved.max((to - q[k]).abs() / (hi - lo));
                q[k] = to;
            }
            if moved < 1e-11 {
                break;
            }
        }
        best
    }

    fn find(&self, p: V, near: Option<Uv>, tol: f64) -> (Uv, f64) {
        let first = near.map(|q| self.close_in(q, p));
        if let Some(hit) = first.filter(|h| h.1 < tol * 0.05) {
            return hit;
        }
        let mut starts: Vec<(f64, Uv)> = self.seeds.iter().map(|s| (dist(s.1, p), s.0)).collect();
        let few = starts.len().min(6);
        starts.select_nth_unstable_by(few - 1, |a, b| a.0.total_cmp(&b.0));
        starts.truncate(few);
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best = first.unwrap_or(([0.0; 2], f64::MAX));
        for (_, q) in starts {
            let hit = self.close_in(q, p);
            if hit.1 < best.1 {
                best = hit;
            }
            if best.1 < tol * 0.05 {
                break;
            }
        }
        best
    }

    /// Where the surface needs lines across `axis`.
    fn lines(&self, axis: usize, tol: f64) -> Vec<f64> {
        let breaks = self.knots[axis].breaks();
        if self.knots[axis].degree == 1 {
            return breaks;
        }
        let other = self.knots[1 - axis].breaks();
        let skip = other.len().div_ceil(12);
        let across: Vec<f64> = other.windows(2).step_by(skip).flat_map(|w| [w[0], (w[0] + w[1]) / 2.0]).chain(other.last().copied()).collect();
        let at = |t: f64, o: f64| self.at(if axis == 0 { [t, o] } else { [o, t] });
        let mut out = vec![breaks[0]];
        for w in breaks.windows(2) {
            let mut n = 1.0f64;
            for o in &across {
                let ((a, au, av), (b, bu, bv)) = (at(w[0], *o), at(w[1], *o));
                let far = [0.25, 0.5, 0.75].iter().map(|f| off(at(w[0] + (w[1] - w[0]) * f, *o).0, a, b)).fold(0.0, f64::max);
                n = n.max((far / tol).sqrt().ceil());
                let (da, db) = if axis == 0 { (au, bu) } else { (av, bv) };
                if let (Some(da), Some(db)) = (unit(da), unit(db))
                    && far > tol * 0.2
                {
                    n = n.max((dot(da, db).clamp(-1.0, 1.0).acos() / (2.0 * MAX_TURN)).ceil());
                }
            }
            let n = n.min(32.0);
            out.extend((1..=n as usize).map(|i| w[0] + (w[1] - w[0]) * i as f64 / n));
        }
        out
    }
}

/// The parameter where `at` (a point and derivative) comes nearest `p`.
fn nearest(curve: &Curve, near: Option<f64>, p: V, tol: f64, at: impl Fn(f64) -> (V, V)) -> f64 {
    let close_in = |mut t: f64| {
        let mut best = (t, f64::MAX);
        for _ in 0..16 {
            let (q, d) = at(t);
            let e = dist(p, q);
            if e < best.1 {
                best = (t, e);
            }
            let step = dot(sub(p, q), d) / dot(d, d).max(1e-300);
            let next = match curve {
                Curve::Spline(s) => (t + step).clamp(s.knots.domain().0, s.knots.domain().1),
                Curve::Ellipse { .. } => t + step.clamp(-0.5, 0.5),
                Curve::Line { .. } | Curve::Hyperbola { .. } => t + step,
            };
            if (next - t).abs() < 1e-12 {
                break;
            }
            t = next;
        }
        best
    };
    let first = near.map(close_in);
    if let Some((t, _)) = first.filter(|h| h.1 < tol * 0.05) {
        return t;
    }
    let starts: Vec<f64> = match curve {
        Curve::Line { .. } | Curve::Hyperbola { .. } => vec![0.0],
        Curve::Ellipse { .. } => (0..16).map(|i| TAU * f64::from(i) / 16.0).collect(),
        Curve::Spline(s) => s.knots.breaks().windows(2).flat_map(|w| (0..=4).map(move |i| w[0] + (w[1] - w[0]) * f64::from(i) / 4.0)).collect(),
    };
    let mut starts: Vec<(f64, f64)> = starts.into_iter().map(|t| (dist(at(t).0, p), t)).collect();
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    starts.iter().take(4).map(|s| close_in(s.1)).chain(first).min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0.0, |b| b.0)
}

impl Surface {
    pub fn at(&self, q: Uv) -> (V, V, V) {
        let [u, v] = q;
        let (s, c) = u.sin_cos();
        match self {
            Surface::Plane(f) => (f.put([u, v, 0.0]), f.x, f.y),
            Surface::Cone { at, r, slope } => {
                let r = r + v * slope;
                (at.put([r * c, r * s, v]), at.turn([-r * s, r * c, 0.0]), at.turn([slope * c, slope * s, 1.0]))
            }
            Surface::Sphere { at, r } => {
                let (sv, cv) = v.sin_cos();
                (at.put([r * cv * c, r * cv * s, r * sv]), at.turn([-r * cv * s, r * cv * c, 0.0]), at.turn([-r * sv * c, -r * sv * s, r * cv]))
            }
            Surface::Torus { at, big, small } => {
                let (sv, cv) = v.sin_cos();
                let r = big + small * cv;
                (at.put([r * c, r * s, small * sv]), at.turn([-r * s, r * c, 0.0]), at.turn([-small * sv * c, -small * sv * s, small * cv]))
            }
            Surface::Extruded { curve, along } => {
                let (p, d) = curve.at(u);
                (add(p, mul(*along, v)), d, *along)
            }
            Surface::Turned { curve, at } => {
                let (p, d) = curve.at(v);
                let (p, d) = (at.local(p), at.local(add(at.o, d)));
                let spin = |a: V| [a[0] * c - a[1] * s, a[0] * s + a[1] * c, a[2]];
                let p = spin(p);
                (at.put(p), at.turn([-p[1], p[0], 0.0]), at.turn(spin(d)))
            }
            Surface::Spline(n) => n.at(q),
        }
    }

    /// (u, v) at the point nearest `p`, and how far off it is.
    pub fn find(&self, p: V, near: Option<Uv>, tol: f64) -> (Uv, f64) {
        let q = match self {
            Surface::Plane(f) => {
                let l = f.local(p);
                [l[0], l[1]]
            }
            Surface::Cone { at, slope, r } => {
                let l = at.local(p);
                // Below its tip the cone goes on, on the other side of the axis.
                let side = if r + l[2] * slope < 0.0 { -1.0 } else { 1.0 };
                [(l[1] * side).atan2(l[0] * side), l[2]]
            }
            Surface::Sphere { at, .. } => {
                let l = at.local(p);
                [l[1].atan2(l[0]), l[2].atan2(l[0].hypot(l[1]))]
            }
            Surface::Torus { at, big, .. } => {
                let l = at.local(p);
                [l[1].atan2(l[0]), l[2].atan2(l[0].hypot(l[1]) - big)]
            }
            Surface::Extruded { curve, along } => {
                let flat = |a: V| sub(a, mul(*along, dot(a, *along)));
                let u = nearest(curve, near.map(|q| q[0]), flat(p), tol, |t| {
                    let (q, d) = curve.at(t);
                    (flat(q), flat(d))
                });
                [u, dot(sub(p, curve.at(u).0), *along)]
            }
            Surface::Turned { curve, at } => {
                let half = |l: V| [l[0].hypot(l[1]), l[2], 0.0];
                let l = at.local(p);
                let v = nearest(curve, near.map(|q| q[1]), half(l), tol, |t| {
                    let (q, d) = curve.at(t);
                    let (q, d) = (at.local(q), at.local(add(at.o, d)));
                    let r = q[0].hypot(q[1]);
                    (half(q), [if r > 1e-12 { (q[0] * d[0] + q[1] * d[1]) / r } else { d[0].hypot(d[1]) }, d[2], 0.0])
                });
                let c = at.local(curve.at(v).0);
                [l[1].atan2(l[0]) - c[1].atan2(c[0]), v]
            }
            Surface::Spline(n) => return n.find(p, near, tol),
        };
        (q, dist(self.at(q).0, p))
    }

    pub fn period(&self) -> [Option<f64>; 2] {
        match self {
            Surface::Plane(_) => [None; 2],
            Surface::Cone { .. } | Surface::Sphere { .. } => [Some(TAU), None],
            Surface::Torus { .. } => [Some(TAU); 2],
            Surface::Extruded { curve, .. } => [curve.period(), None],
            Surface::Turned { curve, .. } => [Some(TAU), curve.period()],
            Surface::Spline(n) => n.period,
        }
    }

    /// The direction that has no meaning at `q`, because the surface shrinks to a point there.
    pub fn pole(&self, q: Uv, tol: f64) -> Option<usize> {
        let (_, a, b) = self.at(q);
        let small = tol * 0.02;
        match self {
            Surface::Plane(_) | Surface::Extruded { .. } => None,
            Surface::Spline(n) => {
                let span = |k: usize| n.knots[k].domain().1 - n.knots[k].domain().0;
                if len(a) * span(0) < small {
                    Some(0)
                } else {
                    (len(b) * span(1) < small).then_some(1)
                }
            }
            _ => (len(a) < small).then_some(0),
        }
    }

    /// Where along the other direction `axis` has a pole.
    pub fn poles(&self, axis: usize, tol: f64) -> Vec<f64> {
        let ends = match self {
            Surface::Cone { r, slope, .. } if slope.abs() > 1e-9 => vec![-r / slope],
            Surface::Sphere { .. } => vec![-FRAC_PI_2, FRAC_PI_2],
            Surface::Turned { curve: Curve::Spline(s), .. } => vec![s.knots.domain().0, s.knots.domain().1],
            Surface::Turned { curve, at } => {
                // Where a line or a circle meets the axis.
                let off_axis = |t: f64| {
                    let l = at.local(curve.at(t).0);
                    (l[0].hypot(l[1]), l)
                };
                match curve {
                    Curve::Line { o, d } => {
                        let (o, d) = (at.local(*o), at.local(add(at.o, *d)));
                        let t = -(o[0] * d[0] + o[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-300);
                        if off_axis(t).0 < tol { vec![t] } else { vec![] }
                    }
                    _ => vec![],
                }
            }
            Surface::Spline(n) => {
                let (lo, hi) = n.knots[1 - axis].domain();
                let middle = n.knots[axis].domain();
                let middle = (middle.0 + middle.1) / 2.0;
                return [lo, hi].into_iter().filter(|t| self.pole(if axis == 0 { [middle, *t] } else { [*t, middle] }, tol) == Some(axis)).collect();
            }
            _ => vec![],
        };
        if axis == 0 { ends.into_iter().filter(|v| self.pole([0.0, *v], tol) == Some(0)).collect() } else { vec![] }
    }

    /// True when the surface is straight along `axis`, so it needs no lines across it.
    pub fn straight(&self, axis: usize) -> bool {
        match self {
            Surface::Plane(_) => true,
            Surface::Cone { .. } => axis == 1,
            Surface::Extruded { curve, .. } => axis == 1 || matches!(curve, Curve::Line { .. }),
            Surface::Turned { curve, .. } => axis == 1 && matches!(curve, Curve::Line { .. }),
            _ => false,
        }
    }

    /// Adds to the sorted `have` the lines across `axis` a mesh needs between its ends.
    /// `far` is the largest radius the face reaches.
    pub fn lines(&self, axis: usize, have: &mut Vec<f64>, across: (f64, f64), tol: f64) {
        let (Some(lo), Some(hi)) = (have.first().copied(), have.last().copied()) else { return };
        let radius = |v: f64| len(self.at([0.0, v]).1);
        let step = match (self, axis) {
            _ if self.straight(axis) => return,
            (Surface::Sphere { r, .. }, _) | (Surface::Torus { small: r, .. }, 1) => turn(*r, tol),
            (Surface::Torus { big, small, .. }, 0) => turn(big + small, tol),
            (Surface::Cone { .. } | Surface::Turned { .. }, 0) => {
                turn((0..=8).map(|i| radius(across.0 + (across.1 - across.0) * f64::from(i) / 8.0)).fold(0.0, f64::max), tol)
            }
            (Surface::Extruded { curve, .. } | Surface::Turned { curve, .. }, _) => {
                let all = match curve {
                    Curve::Spline(s) => curve.steps(s.knots.domain().0, s.knots.domain().1, tol),
                    Curve::Hyperbola { .. } => curve.steps(lo, hi, tol),
                    _ => curve.steps(0.0, TAU, tol),
                };
                return weave(have, &all, curve.period(), lo, hi);
            }
            (Surface::Spline(n), _) => return weave(have, &n.lines(axis, tol), n.period[axis], lo, hi),
            _ => return,
        };
        let gaps: Vec<f64> = have.windows(2).flat_map(|w| {
            let n = ((w[1] - w[0]) / step - 1e-6).ceil().max(1.0);
            let (a, d) = (w[0], (w[1] - w[0]) / n);
            (1..n as usize).map(move |i| a + d * i as f64)
        }).collect();
        have.extend(gaps);
        have.sort_by(f64::total_cmp);
    }

    pub fn normal(&self, q: Uv) -> Option<V> {
        let (_, a, b) = self.at(q);
        let n = cross(a, b);
        if len(n) < 1e-9 * len(a).max(len(b)).powi(2) { None } else { unit(n) }
    }
}

/// Adds the lines of `all` that lie between `lo` and `hi` and aren't close to one there already.
fn weave(have: &mut Vec<f64>, all: &[f64], period: Option<f64>, lo: f64, hi: f64) {
    let turns = match (period, all.first()) {
        (Some(p), Some(a)) => ((lo - a) / p).floor() as i64 - 1..=((hi - a) / p).ceil() as i64 + 1,
        _ => 0..=0,
    };
    let mut more = vec![];
    for k in turns {
        let shift = k as f64 * period.unwrap_or(0.0);
        for (i, t) in all.iter().enumerate() {
            let gap = |j: usize| all.get(j).map_or(f64::MAX, |o| (o - t).abs());
            let room = 0.3 * gap(i + 1).min(if i > 0 { gap(i - 1) } else { f64::MAX });
            let t = t + shift;
            let at = have.partition_point(|h| *h < t);
            let clear = have.get(at).is_none_or(|h| h - t > room) && (at == 0 || t - have[at - 1] > room);
            if t > lo && t < hi && clear {
                more.push(t);
            }
        }
    }
    have.extend(more);
    have.sort_by(f64::total_cmp);
    have.dedup();
}
