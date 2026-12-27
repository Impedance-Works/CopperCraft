//! Plain vectors, placements and B-spline sums for the quick reader.

pub type V = [f64; 3];

pub fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn len(a: V) -> f64 {
    dot(a, a).sqrt()
}
pub fn dist(a: V, b: V) -> f64 {
    len(sub(a, b))
}
pub fn lerp(a: V, b: V, t: f64) -> V {
    add(a, mul(sub(b, a), t))
}
pub fn unit(a: V) -> Option<V> {
    let l = len(a);
    (l > 1e-12 && l.is_finite()).then(|| mul(a, 1.0 / l))
}
/// The distance of `p` from the segment `a` to `b`.
pub fn off(p: V, a: V, b: V) -> f64 {
    let d = sub(b, a);
    let t = if dot(d, d) > 0.0 { (dot(sub(p, a), d) / dot(d, d)).clamp(0.0, 1.0) } else { 0.0 };
    dist(p, lerp(a, b, t))
}

/// A right-handed placement: three unit axes and an origin.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub x: V,
    pub y: V,
    pub z: V,
    pub o: V,
}

impl Frame {
    pub const HERE: Frame = Frame { x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], o: [0.0; 3] };

    /// `z`, and `x` as near `near` as it can be.
    pub fn new(o: V, z: V, near: Option<V>) -> Option<Frame> {
        let z = unit(z)?;
        let flat = |v: V| unit(sub(v, mul(z, dot(v, z))));
        let x = near.and_then(flat).or_else(|| flat([1.0, 0.0, 0.0]).filter(|_| z[0].abs() < 0.9)).or_else(|| flat([0.0, 1.0, 0.0]))?;
        Some(Frame { x, y: cross(z, x), z, o })
    }
    pub fn turn(&self, v: V) -> V {
        add(add(mul(self.x, v[0]), mul(self.y, v[1])), mul(self.z, v[2]))
    }
    pub fn put(&self, p: V) -> V {
        add(self.turn(p), self.o)
    }
    /// `p` as this frame sees it.
    pub fn local(&self, p: V) -> V {
        let d = sub(p, self.o);
        [dot(d, self.x), dot(d, self.y), dot(d, self.z)]
    }
    /// First `other`, then this.
    pub fn after(&self, other: &Frame) -> Frame {
        Frame { x: self.turn(other.x), y: self.turn(other.y), z: self.turn(other.z), o: self.put(other.o) }
    }
    pub fn back(&self) -> Frame {
        let row = |k: usize| [self.x[k], self.y[k], self.z[k]];
        let turned = Frame { x: row(0), y: row(1), z: row(2), o: [0.0; 3] };
        Frame { o: mul(turned.turn(self.o), -1.0), ..turned }
    }
}

/// The highest B-spline degree read.
pub const MAX_DEGREE: usize = 15;
pub type Basis = [f64; MAX_DEGREE + 1];

/// The knots of one direction, written out in full.
#[derive(Clone, Debug)]
pub struct Knots {
    pub degree: usize,
    pub knots: Vec<f64>,
}

impl Knots {
    pub fn new(degree: usize, points: usize, times: &[f64], values: &[f64]) -> Option<Knots> {
        if times.len() != values.len() || times.iter().any(|t| *t < 1.0 || *t > 1e6) {
            return None;
        }
        let knots: Vec<f64> = times.iter().zip(values).flat_map(|(t, v)| std::iter::repeat_n(*v, *t as usize)).collect();
        Knots { degree, knots }.checked(points)
    }

    /// Even knots, repeated at the ends so the curve reaches its end points.
    pub fn even(degree: usize, points: usize) -> Option<Knots> {
        let spans = points.checked_sub(degree)?;
        let knots = (0..points + degree + 1).map(|i| i.saturating_sub(degree).min(spans) as f64).collect();
        Knots { degree, knots }.checked(points)
    }

    fn checked(self, points: usize) -> Option<Knots> {
        let ok = (1..=MAX_DEGREE).contains(&self.degree) && points > self.degree && self.knots.len() == points + self.degree + 1;
        (ok && self.knots.windows(2).all(|w| w[0] <= w[1]) && self.domain().0 < self.domain().1).then_some(self)
    }

    pub fn domain(&self) -> (f64, f64) {
        (self.knots[self.degree], self.knots[self.knots.len() - 1 - self.degree])
    }

    /// The ends of the spans inside the domain.
    pub fn breaks(&self) -> Vec<f64> {
        let mut b = self.knots[self.degree..self.knots.len() - self.degree].to_vec();
        b.dedup();
        b
    }

    /// The first control point that counts at `t`, the weights there and their derivatives.
    pub fn basis(&self, t: f64) -> (usize, Basis, Basis) {
        let (p, k) = (self.degree, &self.knots);
        let t = t.clamp(self.domain().0, self.domain().1);
        let last = k.len() - p - 2;
        let mut span = k.partition_point(|x| *x <= t).saturating_sub(1).clamp(p, last);
        while span > p && k[span] >= k[span + 1] {
            span -= 1;
        }
        let (mut n, mut lower) = ([0.0; MAX_DEGREE + 1], [0.0; MAX_DEGREE + 1]);
        n[0] = 1.0;
        for j in 1..=p {
            if j == p {
                lower = n;
            }
            let mut saved = 0.0;
            for r in 0..j {
                let (right, left) = (k[span + r + 1], k[span + 1 + r - j]);
                let w = if right > left { n[r] / (right - left) } else { 0.0 };
                n[r] = saved + (right - t) * w;
                saved = (t - left) * w;
            }
            n[j] = saved;
        }
        let mut d = [0.0; MAX_DEGREE + 1];
        for r in 0..p {
            let (right, left) = (k[span + r + 1], k[span + 1 + r - p]);
            let w = if right > left { p as f64 * lower[r] / (right - left) } else { 0.0 };
            d[r] -= w;
            d[r + 1] += w;
        }
        (span - p, n, d)
    }
}
