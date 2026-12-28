//! Which triangle a ray meets first: a bounding volume tree over the whole scene, in f32.

use std::ops::{Add, AddAssign, Mul, Neg, Sub};

/// A point, direction or colour.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct V(pub f32, pub f32, pub f32);

impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        V(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}

impl AddAssign for V {
    fn add_assign(&mut self, o: V) {
        *self = *self + o;
    }
}

impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        V(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
}

impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        V(self.0 * k, self.1 * k, self.2 * k)
    }
}

/// Colour by colour.
impl Mul for V {
    type Output = V;
    fn mul(self, o: V) -> V {
        V(self.0 * o.0, self.1 * o.1, self.2 * o.2)
    }
}

impl Neg for V {
    type Output = V;
    fn neg(self) -> V {
        self * -1.0
    }
}

impl V {
    pub const ZERO: V = V(0.0, 0.0, 0.0);
    pub const ONE: V = V(1.0, 1.0, 1.0);

    pub fn dot(self, o: V) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }

    pub fn cross(self, o: V) -> V {
        V(self.1 * o.2 - self.2 * o.1, self.2 * o.0 - self.0 * o.2, self.0 * o.1 - self.1 * o.0)
    }

    /// At length 1; straight up when it has no length.
    pub fn unit(self) -> V {
        let l = self.dot(self).sqrt();
        if l > 1e-20 { self * (1.0 / l) } else { V(0.0, 0.0, 1.0) }
    }

    pub fn min(self, o: V) -> V {
        V(self.0.min(o.0), self.1.min(o.1), self.2.min(o.2))
    }

    pub fn max(self, o: V) -> V {
        V(self.0.max(o.0), self.1.max(o.1), self.2.max(o.2))
    }

    pub fn map(self, f: impl Fn(f32) -> f32) -> V {
        V(f(self.0), f(self.1), f(self.2))
    }

    pub fn light(self) -> f32 {
        self.0 * 0.2126 + self.1 * 0.7152 + self.2 * 0.0722
    }

    fn axis(self, i: usize) -> f32 {
        [self.0, self.1, self.2][i]
    }

    /// Two directions that make a right-handed frame with this one.
    pub fn frame(self) -> (V, V) {
        let s = if self.2 >= 0.0 { 1.0 } else { -1.0 };
        let a = -1.0 / (s + self.2);
        let b = self.0 * self.1 * a;
        (V(1.0 + s * self.0 * self.0 * a, s * b, -s * self.0), V(b, s + self.1 * self.1 * a, -self.1))
    }
}

pub struct Tri {
    pub a: V,
    pub ab: V,
    pub ac: V,
    pub normals: [V; 3],
    /// What it is made of: an index the caller gives meaning to.
    pub made_of: u32,
}

#[derive(Clone, Copy)]
struct Node {
    min: V,
    max: V,
    /// The first triangle of a leaf, or where the second child is; the first child comes next.
    at: u32,
    /// Triangles in a leaf; none in a branch.
    count: u32,
}

const NO_NODE: Node = Node { min: V::ZERO, max: V::ZERO, at: 0, count: 0 };

pub struct Tree {
    pub tris: Vec<Tri>,
    /// The triangles by leaf.
    order: Vec<u32>,
    nodes: Vec<Node>,
}

/// Where a ray meets a triangle: how far along, which one, and where in it.
pub struct Hit {
    pub t: f32,
    pub tri: usize,
    u: f32,
    v: f32,
}

const LEAF: usize = 4;
const BINS: usize = 12;
/// Faces this close along a ray are in one place.
const SAME: f32 = 2e-4;

struct Boxed {
    min: V,
    max: V,
}

impl Boxed {
    const NONE: Boxed = Boxed { min: V(f32::MAX, f32::MAX, f32::MAX), max: V(f32::MIN, f32::MIN, f32::MIN) };

    fn of(t: &Tri) -> Boxed {
        let (b, c) = (t.a + t.ab, t.a + t.ac);
        Boxed { min: t.a.min(b).min(c), max: t.a.max(b).max(c) }
    }

    fn add(&mut self, o: &Boxed) {
        self.min = self.min.min(o.min);
        self.max = self.max.max(o.max);
    }

    fn area(&self) -> f32 {
        let d = (self.max - self.min).max(V::ZERO);
        d.0 * d.1 + d.1 * d.2 + d.2 * d.0
    }
}

fn middle(t: &Tri) -> V {
    t.a + (t.ab + t.ac) * (1.0 / 3.0)
}

/// Fills `nodes` (two for each triangle, less one) for the triangles in `order`, which start at `first`.
fn split(tris: &[Tri], order: &mut [u32], first: usize, nodes: &mut [Node], base: usize) {
    let (mut all, mut mid) = (Boxed::NONE, Boxed::NONE);
    for &i in order.iter() {
        let t = &tris[i as usize];
        all.add(&Boxed::of(t));
        let m = middle(t);
        mid.add(&Boxed { min: m, max: m });
    }
    nodes[0] = Node { min: all.min, max: all.max, at: first as u32, count: order.len() as u32 };
    if order.len() <= LEAF {
        return;
    }
    let size = mid.max - mid.min;
    let axis = if size.0 >= size.1 && size.0 >= size.2 { 0 } else if size.1 >= size.2 { 1 } else { 2 };
    let (lo, wide) = (mid.min.axis(axis), size.axis(axis));
    let bin = |t: &Tri| (((middle(t).axis(axis) - lo) / wide * BINS as f32) as usize).min(BINS - 1);
    let mut cut = 0;
    if wide > 0.0 {
        let mut bins: [(Boxed, usize); BINS] = std::array::from_fn(|_| (Boxed::NONE, 0));
        for &i in order.iter() {
            let t = &tris[i as usize];
            let b = &mut bins[bin(t)];
            b.0.add(&Boxed::of(t));
            b.1 += 1;
        }
        // The cost of cutting after each bin, from both ends.
        let (mut cost, mut left, mut n) = ([0.0f32; BINS], Boxed::NONE, 0);
        for (c, b) in cost.iter_mut().zip(&bins) {
            left.add(&b.0);
            n += b.1;
            *c += if n > 0 { left.area() * n as f32 } else { 0.0 };
        }
        let (mut right, mut n) = (Boxed::NONE, 0);
        for i in (1..BINS).rev() {
            right.add(&bins[i].0);
            n += bins[i].1;
            cost[i - 1] += if n > 0 { right.area() * n as f32 } else { 0.0 };
        }
        let best = (0..BINS - 1).min_by(|a, b| cost[*a].total_cmp(&cost[*b])).unwrap_or(0);
        for i in 0..order.len() {
            if bin(&tris[order[i] as usize]) <= best {
                order.swap(cut, i);
                cut += 1;
            }
        }
    }
    if cut == 0 || cut == order.len() {
        // All in one place: any half does.
        cut = order.len() / 2;
    }
    nodes[0].at = (base + 2 * cut) as u32;
    nodes[0].count = 0;
    let (lo, hi) = order.split_at_mut(cut);
    let (a, b) = nodes[1..].split_at_mut(2 * cut - 1);
    let big = lo.len() + hi.len() > 20_000;
    let mut one = || split(tris, lo, first, a, base + 1);
    let mut two = || split(tris, hi, first + cut, b, base + 2 * cut);
    if big {
        rayon::join(one, two);
    } else {
        one();
        two();
    }
}

impl Tree {
    pub fn new(tris: Vec<Tri>) -> Tree {
        let mut order: Vec<u32> = (0..tris.len() as u32).collect();
        let mut nodes = vec![NO_NODE; (2 * tris.len()).max(1)];
        if !tris.is_empty() {
            split(&tris, &mut order, 0, &mut nodes, 0);
        }
        Tree { tris, order, nodes }
    }

    /// The nearest triangle ahead, closer than `far`. With `any`, the first one found.
    pub fn meets(&self, from: V, dir: V, far: f32, any: bool) -> Option<Hit> {
        if self.tris.is_empty() {
            return None;
        }
        let inverse = dir.map(|d| 1.0 / if d.abs() < 1e-12 { 1e-12 } else { d });
        let mut best = Hit { t: far, tri: usize::MAX, u: 0.0, v: 0.0 };
        let enters = |n: &Node, far: f32| {
            let (a, b) = ((n.min - from) * inverse, (n.max - from) * inverse);
            let (near, away) = (a.min(b), a.max(b));
            let t = near.0.max(near.1).max(near.2).max(0.0);
            (t <= away.0.min(away.1).min(away.2).min(far)).then_some(t)
        };
        let mut waiting = [(0u32, 0.0f32); 96];
        let mut n = 0;
        let mut at = 0u32;
        enters(&self.nodes[0], far)?;
        loop {
            let node = self.nodes[at as usize];
            if node.count > 0 {
                for &i in &self.order[node.at as usize..(node.at + node.count) as usize] {
                    self.meet(i as usize, from, dir, &mut best);
                }
                if any && best.tri != usize::MAX {
                    return Some(best);
                }
            } else {
                let (one, two) = (at + 1, node.at);
                match (enters(&self.nodes[one as usize], best.t + SAME), enters(&self.nodes[two as usize], best.t + SAME)) {
                    (Some(a), Some(b)) => {
                        let (close, later) = if a <= b { (one, (two, b)) } else { (two, (one, a)) };
                        if n < waiting.len() {
                            waiting[n] = later;
                            n += 1;
                        }
                        at = close;
                        continue;
                    }
                    (Some(_), None) => {
                        at = one;
                        continue;
                    }
                    (None, Some(_)) => {
                        at = two;
                        continue;
                    }
                    (None, None) => {}
                }
            }
            loop {
                if n == 0 {
                    return (best.tri != usize::MAX).then_some(best);
                }
                n -= 1;
                if waiting[n].1 < best.t + SAME {
                    at = waiting[n].0;
                    break;
                }
            }
        }
    }

    /// Moller and Trumbore, either side facing.
    fn meet(&self, i: usize, from: V, dir: V, best: &mut Hit) {
        let t = &self.tris[i];
        let p = dir.cross(t.ac);
        let det = t.ab.dot(p);
        if det.abs() < 1e-12 {
            return;
        }
        let (inverse, s) = (1.0 / det, from - t.a);
        let u = s.dot(p) * inverse;
        if !(0.0..=1.0).contains(&u) {
            return;
        }
        let q = s.cross(t.ab);
        let v = dir.dot(q) * inverse;
        let along = t.ac.dot(q) * inverse;
        // Of faces in one place the last piece wins, so a surface never flickers between two.
        let ahead = along < best.t - SAME || (along < best.t + SAME && best.tri != usize::MAX && (t.made_of > self.tris[best.tri].made_of));
        if v >= 0.0 && u + v <= 1.0 && along > 0.0 && ahead {
            *best = Hit { t: along, tri: i, u, v };
        }
    }

    /// The flat and the smooth normal at `h`, both on the side `dir` came from.
    pub fn normals(&self, h: &Hit, dir: V) -> (V, V) {
        let t = &self.tris[h.tri];
        let mut flat = t.ab.cross(t.ac).unit();
        if flat.dot(dir) > 0.0 {
            flat = -flat;
        }
        let mut smooth = (t.normals[0] * (1.0 - h.u - h.v) + t.normals[1] * h.u + t.normals[2] * h.v).unit();
        if smooth.dot(flat) < 0.0 {
            smooth = -smooth;
        }
        (flat, if smooth.dot(dir) < -0.01 { smooth } else { flat })
    }
}
