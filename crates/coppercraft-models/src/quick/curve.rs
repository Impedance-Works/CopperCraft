//! Curves: a point and tangent at a parameter, the parameter at a point, and even enough steps.

use super::vec::{Frame, Knots, V, add, dist, dot, len, mul, off, sub, unit};
use std::f64::consts::{PI, TAU};

/// The widest step round a circle.
pub const MAX_TURN: f64 = PI / 8.0;

#[derive(Clone, Debug)]
pub enum Curve {
    Line { o: V, d: V },
    /// A circle when both radii are the same.
    Ellipse { at: Frame, a: f64, b: f64 },
    /// The branch on the side of the frame's x axis.
    Hyperbola { at: Frame, a: f64, b: f64 },
    Spline(Spline),
}

#[derive(Clone, Debug)]
pub struct Spline {
    pub knots: Knots,
    /// Control points times their weight, and the weight.
    pub points: Vec<[f64; 4]>,
}

/// A rational point and its derivative from their weighted sums.
pub fn divide(s: [f64; 4], d: [f64; 4]) -> (V, V) {
    let p = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
    (p, mul(sub([d[0], d[1], d[2]], mul(p, d[3])), 1.0 / s[3]))
}

/// The angle step that keeps a chord of radius `r` within `tol`.
pub fn turn(r: f64, tol: f64) -> f64 {
    let c = 1.0 - tol / r.abs().max(1e-12);
    if c <= 0.0 { MAX_TURN } else { (2.0 * c.acos()).clamp(TAU / 256.0, MAX_TURN) }
}

/// How far an edge may lie off its curve or surface: a gap too small to see.
pub fn slack(tol: f64) -> f64 {
    (4.0 * tol).max(0.01)
}

impl Curve {
    pub fn at(&self, t: f64) -> (V, V) {
        match self {
            Curve::Line { o, d } => (add(*o, mul(*d, t)), *d),
            Curve::Ellipse { at, a, b } => {
                let (s, c) = t.sin_cos();
                (at.put([a * c, b * s, 0.0]), at.turn([-a * s, b * c, 0.0]))
            }
            Curve::Hyperbola { at, a, b } => {
                let (s, c) = (t.sinh(), t.cosh());
                (at.put([a * c, b * s, 0.0]), at.turn([a * s, b * c, 0.0]))
            }
            Curve::Spline(s) => {
                let (first, n, dn) = s.knots.basis(t);
                let (mut p, mut d) = ([0.0; 4], [0.0; 4]);
                for (i, c) in s.points[first..=first + s.knots.degree].iter().enumerate() {
                    for k in 0..4 {
                        p[k] += c[k] * n[i];
                        d[k] += c[k] * dn[i];
                    }
                }
                divide(p, d)
            }
        }
    }

    pub fn period(&self) -> Option<f64> {
        match self {
            Curve::Line { .. } | Curve::Hyperbola { .. } => None,
            Curve::Ellipse { .. } => Some(TAU),
            Curve::Spline(s) => {
                let (a, b) = s.knots.domain();
                let size = s.points.iter().map(|p| dist(self.at(a).0, [p[0] / p[3], p[1] / p[3], p[2] / p[3]])).fold(0.0, f64::max);
                (dist(self.at(a).0, self.at(b).0) < 1e-6 * size).then_some(b - a)
            }
        }
    }

    /// The parameter of the point nearest `p`, and how far off it is.
    pub fn find(&self, p: V) -> (f64, f64) {
        let t = match self {
            Curve::Line { o, d } => dot(sub(p, *o), *d) / dot(*d, *d),
            Curve::Ellipse { at, a, b } => {
                let l = at.local(p);
                (l[1] * a).atan2(l[0] * b)
            }
            Curve::Hyperbola { at, b, .. } => (at.local(p)[1] / b).asinh(),
            Curve::Spline(s) => return s.find(self, p),
        };
        (t, dist(self.at(t).0, p))
    }

    /// Parameters from `a` to `b` (either way round) that keep the chords within `tol`.
    pub fn steps(&self, a: f64, b: f64, tol: f64) -> Vec<f64> {
        match self {
            Curve::Line { .. } => vec![a, b],
            Curve::Ellipse { a: ra, b: rb, .. } => {
                let n = ((b - a).abs() / turn(ra.max(*rb), tol) - 1e-9).ceil().max(1.0);
                (0..=n as usize).map(|i| a + (b - a) * i as f64 / n).collect()
            }
            Curve::Hyperbola { .. } | Curve::Spline(_) => {
                let (lo, hi) = (a.min(b), a.max(b));
                let (degree, breaks) = if let Curve::Spline(s) = self { (s.knots.degree, s.knots.breaks()) } else { (2, vec![]) };
                let mut ts = vec![lo];
                ts.extend(breaks.into_iter().filter(|t| *t > lo + 1e-9 * (hi - lo) && *t < hi - 1e-9 * (hi - lo)));
                ts.push(hi);
                let mut out = vec![lo];
                for w in ts.windows(2) {
                    if degree > 1 {
                        self.halve(w[0], w[1], tol, 0, &mut out);
                    }
                    out.push(w[1]);
                }
                if a > b {
                    out.reverse();
                }
                out
            }
        }
    }

    /// The steps strictly between `a` and `b`.
    fn halve(&self, a: f64, b: f64, tol: f64, depth: usize, out: &mut Vec<f64>) {
        let ((pa, da), (pb, db)) = (self.at(a), self.at(b));
        let at = |f: f64| self.at(a + (b - a) * f).0;
        let bent = match (unit(da), unit(db)) {
            (Some(x), Some(y)) => dot(x, y) < (2.0 * MAX_TURN).cos(),
            _ => false,
        };
        let far = [0.25, 0.5, 0.75].iter().any(|f| off(at(*f), pa, pb) > tol);
        // A sharp turn smaller than the tolerance can't be seen.
        if depth >= 7 || !(far || bent && len(sub(pb, pa)) > tol) {
            return;
        }
        let m = (a + b) / 2.0;
        self.halve(a, m, tol, depth + 1, out);
        out.push(m);
        self.halve(m, b, tol, depth + 1, out);
    }
}

impl Spline {
    fn find(&self, c: &Curve, p: V) -> (f64, f64) {
        let breaks = self.knots.breaks();
        let (lo, hi) = self.knots.domain();
        let ends = if dist(c.at(lo).0, p) <= dist(c.at(hi).0, p) { lo } else { hi };
        let mut best = (ends, dist(c.at(ends).0, p));
        let per = self.knots.degree.max(2) + 1;
        let mut near: Vec<(f64, f64)> = breaks.windows(2).flat_map(|w| (0..per).map(move |i| w[0] + (w[1] - w[0]) * i as f64 / per as f64))
            .map(|t| (t, dist(c.at(t).0, p))).collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (mut t, _) in near.into_iter().take(4) {
            for _ in 0..12 {
                let (q, d) = c.at(t);
                let e = dist(q, p);
                if e < best.1 * (1.0 - 1e-6) {
                    best = (t, e);
                }
                let step = dot(sub(p, q), d) / dot(d, d).max(1e-300);
                let next = (t + step).clamp(lo, hi);
                if (next - t).abs() < 1e-12 * (hi - lo) {
                    break;
                }
                t = next;
            }
        }
        best
    }
}
