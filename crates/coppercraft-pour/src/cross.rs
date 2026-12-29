//! One set of rings less another, or what both cover, for the small crowded parts a pour is cut
//! into. A general polygon engine looks for crossings until rounding them makes no new ones, going
//! over every edge again each time, and that was most of a pour's work.
//!
//! Here each corner is moved by a random part of a nanometre first, so no two edges lie on each
//! other and no three meet in a point. Each crossing is then found once, and which of them a ring
//! passes in what order says all there is to know: the points are rounded only when they are put
//! out. Where that order is too close to call the answer is None, and the general engine does it.

use crate::geo::{self, Bounds, Contour, Ip, Shapes};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;

/// Parts of a nanometre that corners are moved by.
const PARTS: f64 = 64.0;
/// Points nearer than this to the line between their neighbours are left out, in nanometres.
const FLAT: f64 = 1.0;
/// Edges that run nearer than this to each other, for at least this far, are on each other as far as
/// rounding can tell, in nanometres.
const ON: f64 = 2.0;
const ALONG: f64 = 1000.0;

/// How often the rings of either set wind round a place.
type Winding = [i32; 2];

/// What is in the result.
#[derive(Clone, Copy)]
pub enum Keep {
    /// The first set, where it winds round more than no times, less the second.
    Less,
    /// What both wind round more than no times.
    Both,
    /// The first set, whichever way it winds, less the second.
    LessAnyWay,
}

impl Keep {
    fn has(self, [a, b]: Winding) -> bool {
        match self {
            Keep::Less => a > 0 && b <= 0,
            Keep::Both => a > 0 && b > 0,
            Keep::LessAnyWay => a != 0 && b <= 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct At {
    x: f64,
    y: f64,
}

struct Edge {
    a: At,
    b: At,
    lo: At,
    hi: At,
}

impl Edge {
    fn of(a: At, b: At) -> Edge {
        Edge { a, b, lo: At { x: a.x.min(b.x), y: a.y.min(b.y) }, hi: At { x: a.x.max(b.x), y: a.y.max(b.y) } }
    }
}

struct Ring {
    /// Its edges, from the corner furthest left.
    first: usize,
    end: usize,
    set: usize,
}

/// Where edge `e` crosses edge `f`, which goes to the left of `e` there if `left`.
struct Cross {
    e: usize,
    f: usize,
    left: bool,
    at: Ip,
    /// Its place in the list of [`Pass`]es, for `e` and for `f`.
    pass: [usize; 2],
}

/// A ring going through a crossing, and what is left of it from there to its next one.
#[derive(Clone, Copy)]
struct Pass {
    edge: usize,
    along: f64,
    cross: usize,
    second: bool,
    after: Winding,
    next: usize,
    before: usize,
}

/// Which side of the line from `a` to `b` the point `p` is on: more than 0 on its left. None: on it.
fn side(a: At, b: At, p: At) -> Option<f64> {
    let (l, r) = ((b.x - a.x) * (p.y - a.y), (b.y - a.y) * (p.x - a.x));
    let d = l - r;
    if d.abs() > (l.abs() + r.abs()) * 4e-16 {
        return Some(d);
    }
    let n = |v: f64| v as i128;
    let d = n(b.x - a.x) * n(p.y - a.y) - n(b.y - a.y) * n(p.x - a.x);
    (d != 0).then_some(d as f64)
}

/// Whether `e` and `f` run on each other, for corners in parts of a nanometre that `unit` make one of.
fn on_each_other(e: &Edge, f: &Edge, unit: f64) -> bool {
    let run = |e: &Edge| (e.b.x - e.a.x, e.b.y - e.a.y);
    let ((ex, ey), (fx, fy)) = (run(e), run(f));
    let (ee, ff, turn) = (ex * ex + ey * ey, fx * fx + fy * fy, ex * fy - ey * fx);
    // Most are too short, or drift apart by more than that on the way.
    let (least, steep) = (ALONG * unit, 2.0 * ON / ALONG);
    if ee.min(ff) < least * least || turn * turn > steep * steep * ee * ff {
        return false;
    }
    let (e, f, len) = if ee >= ff { (e, f, ee.sqrt()) } else { (f, e, ff.sqrt()) };
    let (x, y) = ((e.b.x - e.a.x) / len, (e.b.y - e.a.y) / len);
    // How far along `e` an end of `f` is, and how far off it.
    let at = |p: At| ((p.x - e.a.x) * x + (p.y - e.a.y) * y, (p.y - e.a.y) * x - (p.x - e.a.x) * y);
    let ((u, c), (v, d)) = (at(f.a), at(f.b));
    let (from, to) = (u.min(v).max(0.0), u.max(v).min(len));
    if to - from < ALONG * unit {
        return false;
    }
    let off = |t: f64| (c + (d - c) * (t - u) / (v - u)).abs();
    off(from).max(off(to)) <= ON * unit
}

/// Whether `e` runs far enough inside the box from 0 to `hi` to be on another edge there. What is on
/// each other outside it, as the parts of what blanks out the rest of the board are, is cut off later.
fn inside(e: &Edge, hi: At) -> bool {
    let by = ON * PARTS;
    let (x, y) = (e.hi.x.min(hi.x + by) - e.lo.x.max(-by), e.hi.y.min(hi.y + by) - e.lo.y.max(-by));
    x >= 0.0 && y >= 0.0 && x.max(y) > ALONG / 2.0 * PARTS
}

/// Whether two edges of the `rings` run on each other: a sliver of copper or a gap of no width
/// between them, that is there or not by how the corners were moved. That is only where edges they
/// were made from did, in one of the boxes `on`.
fn slivers(rings: &[Contour], on: &[Bounds]) -> bool {
    let Some(all) = on.iter().copied().reduce(|a, b| a.join(&b)) else { return false };
    let at = |p: Ip| At { x: (p.x - all.lo.x) as f64, y: (p.y - all.lo.y) as f64 };
    let mut edges: Vec<Edge> = rings.iter().flat_map(|c| (0..c.len()).map(|i| (c[i], c[(i + 1) % c.len()]))).filter(|(a, b)| {
        let b = Bounds { lo: Ip::new(a.x.min(b.x), a.y.min(b.y)), hi: Ip::new(a.x.max(b.x), a.y.max(b.y)) };
        all.meets(&b) && on.iter().any(|o| o.meets(&b))
    }).map(|(a, b)| Edge::of(at(a), at(b))).collect();
    edges.sort_unstable_by(|e, f| e.lo.x.total_cmp(&f.lo.x));
    edges.iter().enumerate().any(|(i, e)| edges[i + 1..].iter().take_while(|f| f.lo.x <= e.hi.x + ON).any(|f| f.lo.y <= e.hi.y + ON && e.lo.y <= f.hi.y + ON && on_each_other(e, f, 1.0)))
}

/// The same few parts of a nanometre each time for a pour of the same things.
struct Shake(u64);

impl Shake {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        ((self.0 >> 40) % (PARTS as u64 - 1)) as f64 - (PARTS / 2.0 - 1.0)
    }
}

/// The edges by the square of a grid that they pass through.
struct Grid {
    lo: At,
    size: At,
    /// Squares to the part of a nanometre.
    per: At,
    /// How near an edge must come to a square to count as in it.
    pad: f64,
    n: usize,
    /// Where each square's edges start in `edges`.
    start: Vec<u32>,
    edges: Vec<u32>,
}

impl Grid {
    fn of(edges: &[Edge], lo: At, hi: At, pad: f64) -> Grid {
        let n = ((edges.len() as f64).sqrt() as usize).clamp(1, 512);
        let size = At { x: ((hi.x - lo.x) / n as f64).max(1.0), y: ((hi.y - lo.y) / n as f64).max(1.0) };
        let mut g = Grid { lo, size, per: At { x: 1.0 / size.x, y: 1.0 / size.y }, pad, n, start: vec![0; n * n + 1], edges: vec![] };
        for e in edges {
            g.squares(e, |i, g| g.start[i + 1] += 1);
        }
        for i in 0..n * n {
            g.start[i + 1] += g.start[i];
        }
        g.edges = vec![0; g.start[n * n] as usize];
        let mut to = g.start.clone();
        for (k, e) in edges.iter().enumerate() {
            g.squares(e, |i, g| {
                g.edges[to[i] as usize] = k as u32;
                to[i] += 1;
            });
        }
        g
    }

    /// The row or column of `v`; what is outside counts to the outermost ones.
    fn index(&self, v: f64, lo: f64, per: f64) -> usize {
        (((v - lo) * per) as usize).min(self.n - 1)
    }

    /// Each square that `e` passes through, or nearly.
    fn squares(&mut self, e: &Edge, mut each: impl FnMut(usize, &mut Grid)) {
        let (r0, r1) = (self.index(e.lo.y - self.pad, self.lo.y, self.per.y), self.index(e.hi.y + self.pad, self.lo.y, self.per.y));
        let (c0, c1) = (self.index(e.lo.x - self.pad, self.lo.x, self.per.x), self.index(e.hi.x + self.pad, self.lo.x, self.per.x));
        let slope = (e.b.x - e.a.x) / (e.b.y - e.a.y);
        for r in r0..=r1 {
            let (mut c, mut d) = (c0, c1);
            if r0 != r1 && c0 != c1 && e.hi.y - e.lo.y > 2.0 * self.pad {
                // Where it enters and leaves the row. The outermost rows go on for ever.
                let y = |k: usize| self.lo.y + k as f64 * self.size.y;
                let from = if r == 0 { e.lo.y } else { e.lo.y.max(y(r) - self.pad) };
                let to = if r == self.n - 1 { e.hi.y } else { e.hi.y.min(y(r + 1) + self.pad) };
                let (u, v) = (e.a.x + (from - e.a.y) * slope, e.a.x + (to - e.a.y) * slope);
                let off = self.size.x * 1e-3 + self.pad;
                c = c.max(self.index(u.min(v) - off, self.lo.x, self.per.x));
                d = d.min(self.index(u.max(v) + off, self.lo.x, self.per.x));
            }
            for c in c..=d {
                each(r * self.n + c, self);
            }
        }
    }
}

/// The outlines of what `keep` says of the rings `a` and `b`, with the copper on their left. The
/// corners of `b` stay where they are if it is `fixed`, and so do the points on its level and
/// upright edges. `near` is where most of them are.
pub fn outlines<'a>(a: impl IntoIterator<Item = &'a Contour>, b: &[Contour], keep: Keep, fixed: bool, near: &Bounds) -> Option<Vec<Contour>> {
    let a: Vec<&Contour> = a.into_iter().collect();
    // What is too close to call for one way of moving the corners seldom is for another.
    let (out, close) = [0x9e37_79b9_7f4a_7c15, 0x2545_f491_4f6c_dd1d].into_iter().find_map(|seed| shaken(&a, b, keep, fixed, near, Shake(seed)))?;
    (!slivers(&out, &close)).then_some(out)
}

/// [`outlines`] for one way of moving the corners, and where edges run on each other.
fn shaken(a: &[&Contour], b: &[Contour], keep: Keep, fixed: bool, near: &Bounds, mut shake: Shake) -> Option<(Vec<Contour>, Vec<Bounds>)> {
    let from = near.lo;
    let (mut edges, mut points, mut rings): (Vec<Edge>, Vec<Ip>, Vec<Ring>) = (vec![], vec![], vec![]);
    let mut moved: Vec<At> = vec![];
    let n = a.iter().copied().chain(b).map(Vec::len).sum();
    edges.reserve(n);
    points.reserve(n);
    for (set, c) in a.iter().map(|c| (0, *c)).chain(b.iter().map(|c| (1, c))) {
        moved.clear();
        let first = edges.len();
        let mut last = c.last().copied();
        points.extend(c.iter().copied().filter(|p| last.replace(*p) != Some(*p)));
        moved.extend(points[first..].iter().map(|p| {
            let (x, y) = if fixed && set == 1 { (0.0, 0.0) } else { (shake.next(), shake.next()) };
            At { x: (p.x - from.x) as f64 * PARTS + x, y: (p.y - from.y) as f64 * PARTS + y }
        }));
        let n = moved.len();
        if n < 3 {
            points.truncate(first);
            continue;
        }
        let left = (0..n).min_by(|i, j| moved[*i].x.total_cmp(&moved[*j].x))?;
        moved.rotate_left(left);
        points[first..].rotate_left(left);
        for i in 0..n {
            edges.push(Edge::of(moved[i], moved[(i + 1) % n]));
        }
        rings.push(Ring { first, end: edges.len(), set });
    }
    let (crosses, mut passes, grid, close) = crossings(&edges, near)?;
    let mut of: Vec<u32> = vec![0; edges.len()];
    rings.iter().enumerate().for_each(|(i, r)| of[r.first..r.end].fill(i as u32));
    let mut all = All { edges: &edges, rings: &rings, seen: vec![u32::MAX; edges.len()], of, grid };
    let crosses = follow(&mut all, crosses, &mut passes)?;
    let mut out = vec![];
    // Rings that cross nothing.
    let mut k = 0;
    for (n, r) in rings.iter().enumerate() {
        let own = passes[k..].iter().take_while(|p| p.edge < r.end).count();
        k += own;
        if own == 0 {
            let on_left = all.start(n)?;
            let c = &points[r.first..r.end];
            match (keep.has(on_left), keep.has(beside(on_left, r.set))) {
                (true, false) => out.push(c.to_vec()),
                (false, true) => out.push(c.iter().rev().copied().collect()),
                _ => {}
            }
        }
    }
    trace(&all, &points, &crosses, &passes, keep, &mut out)?;
    out.iter_mut().for_each(flatten);
    out.retain(|c| c.len() > 2 && !thin(c));
    Some((out, close))
}

/// The winding on the right of a ring of `set` that has `left` on its left.
fn beside(mut left: Winding, set: usize) -> Winding {
    left[set] -= 1;
    left
}

fn plus(a: Winding, b: Winding) -> Winding {
    [a[0] + b[0], a[1] + b[1]]
}

/// All crossings, each edge's in the order it passes them, the grid they were found with, and where
/// edges run on each other.
type Crossings = (Vec<Cross>, Vec<Pass>, Grid, Vec<Bounds>);

fn crossings(edges: &[Edge], near: &Bounds) -> Option<Crossings> {
    let hi = At { x: (near.hi.x - near.lo.x) as f64 * PARTS, y: (near.hi.y - near.lo.y) as f64 * PARTS };
    let grid = Grid::of(edges, At { x: 0.0, y: 0.0 }, hi, ON * PARTS);
    let mut seen = vec![u32::MAX; edges.len()];
    let (mut crosses, mut passes): (Vec<Cross>, Vec<Pass>) = (Vec::with_capacity(edges.len()), Vec::with_capacity(2 * edges.len()));
    let mut squares = grid;
    let mut near_it: Vec<u32> = vec![];
    let mut close: Vec<Bounds> = vec![];
    let mut look = |e: &Edge, f: &Edge| {
        if on_each_other(e, f, PARTS) && inside(e, hi) && inside(f, hi) {
            let part = |v: f64, lo: i64, by: f64| lo + (v / PARTS + by).round() as i64;
            let by = ON + 1.0;
            let lo = Ip::new(part(e.lo.x.max(f.lo.x), near.lo.x, -by), part(e.lo.y.max(f.lo.y), near.lo.y, -by));
            let hi = Ip::new(part(e.hi.x.min(f.hi.x), near.lo.x, by), part(e.hi.y.min(f.hi.y), near.lo.y, by));
            close.push(Bounds { lo, hi });
        }
    };
    for (i, e) in edges.iter().enumerate() {
        near_it.clear();
        squares.squares(e, |s, g| {
            // They are in order there, and each pair is looked at from its first.
            for &f in g.edges[g.start[s] as usize..g.start[s + 1] as usize].iter().rev().take_while(|f| **f as usize > i) {
                if std::mem::replace(&mut seen[f as usize], i as u32) != i as u32 {
                    near_it.push(f);
                }
            }
        });
        let len = ((e.b.x - e.a.x).powi(2) + (e.b.y - e.a.y).powi(2)).sqrt();
        for &j in &near_it {
            let f = &edges[j as usize];
            let apart = |by: f64| (e.lo.x > f.hi.x + by) | (f.lo.x > e.hi.x + by) | (e.lo.y > f.hi.y + by) | (f.lo.y > e.hi.y + by);
            if apart(ON * PARTS) {
                continue;
            }
            // An edge shares its ends with the ones next to it, and one of those can only run back.
            if apart(0.0) || e.b == f.a || f.b == e.a {
                look(e, f);
                continue;
            }
            let (p, q) = (side(e.a, e.b, f.a)?, side(e.a, e.b, f.b)?);
            // Of one that runs along `e`, an end is near its line or the ends are on either side.
            if (p > 0.0) == (q > 0.0) {
                if p.abs().min(q.abs()) <= ON * PARTS * len {
                    look(e, f);
                }
                continue;
            }
            look(e, f);
            let (r, s) = (side(f.a, f.b, e.a)?, side(f.a, f.b, e.b)?);
            if (r > 0.0) == (s > 0.0) {
                continue;
            }
            let (on_e, on_f) = (r / (r - s), p / (p - q));
            // On the edge that is level or upright, if one is, so the point is on it exactly.
            let level = |e: &Edge| e.a.x == e.b.x || e.a.y == e.b.y;
            let (g, t) = if level(e) { (e, on_e) } else { (f, on_f) };
            let at = |a: f64, b: f64, lo: i64| lo + ((a + (b - a) * t) / PARTS).round() as i64;
            let at = Ip::new(at(g.a.x, g.b.x, near.lo.x), at(g.a.y, g.b.y, near.lo.y));
            let cross = crosses.len();
            passes.push(Pass { edge: i, along: on_e, cross, second: false, after: [0; 2], next: 0, before: 0 });
            passes.push(Pass { edge: j as usize, along: on_f, cross, second: true, after: [0; 2], next: 0, before: 0 });
            crosses.push(Cross { e: i, f: j as usize, left: q > 0.0, at, pass: [0; 2] });
        }
    }
    let passes = by_edge(&passes, edges.len());
    for (k, p) in passes.iter().enumerate() {
        crosses[p.cross].pass[usize::from(p.second)] = k;
    }
    Some((crosses, passes, squares, close))
}

/// The passes edge by edge, each edge's in the order it goes through them.
fn by_edge(passes: &[Pass], edges: usize) -> Vec<Pass> {
    let mut start = vec![0_u32; edges + 1];
    passes.iter().for_each(|p| start[p.edge + 1] += 1);
    (0..edges).for_each(|e| start[e + 1] += start[e]);
    let mut order = vec![(0.0, 0_u32); passes.len()];
    let mut to = start.clone();
    for (k, p) in passes.iter().enumerate() {
        order[to[p.edge] as usize] = (p.along, k as u32);
        to[p.edge] += 1;
    }
    start.windows(2).filter(|s| s[1] - s[0] > 1).for_each(|s| order[s[0] as usize..s[1] as usize].sort_unstable_by(|a, b| a.0.total_cmp(&b.0)));
    order.iter().map(|o| passes[o.1 as usize]).collect()
}

/// All there is to look through for what a ring winds round.
struct All<'a> {
    edges: &'a [Edge],
    rings: &'a [Ring],
    /// The ring of each edge.
    of: Vec<u32>,
    grid: Grid,
    /// The ring that each edge was last looked at for.
    seen: Vec<u32>,
}

impl All<'_> {
    /// The winding on the left of the ring `n` where it starts. Nothing of it is further left, so that
    /// takes only what the others wind round its first corner: what passes to the left of that, all of
    /// it in its row of the grid.
    fn start(&mut self, n: usize) -> Option<Winding> {
        let (r, g) = (&self.rings[n], &self.grid);
        let p = self.edges[r.first].a;
        let row = g.index(p.y, g.lo.y, g.per.y) * g.n;
        let mut w = [0; 2];
        for &k in &g.edges[g.start[row] as usize..g.start[row + g.index(p.x, g.lo.x, g.per.x) + 1] as usize] {
            let e = &self.edges[k as usize];
            let up = e.b.y > p.y;
            if (e.a.y > p.y) == up || e.lo.x > p.x || self.of[k as usize] as usize == n || std::mem::replace(&mut self.seen[k as usize], n as u32) == n as u32 {
                continue;
            }
            if e.hi.x < p.x || (side(e.a, e.b, p)? < 0.0) == up {
                w[self.rings[self.of[k as usize] as usize].set] += if up { -1 } else { 1 };
            }
        }
        if side(self.edges[r.end - 1].a, p, self.edges[r.first].b)? > 0.0 {
            w[r.set] += 1;
        }
        Some(w)
    }
}

/// Goes along each ring and notes what it winds round after each crossing.
fn follow(all: &mut All, crosses: Vec<Cross>, passes: &mut [Pass]) -> Option<Vec<Cross>> {
    let rings = all.rings;
    let mut own = vec![0..0; rings.len()];
    // First as if each began outside all others.
    let mut k = 0;
    for (n, r) in rings.iter().enumerate() {
        let from = k;
        while k < passes.len() && passes[k].edge < r.end {
            k += 1;
        }
        if from == k {
            continue;
        }
        own[n] = from..k;
        let mut w = [0; 2];
        for (i, p) in passes.iter_mut().enumerate().take(k).skip(from) {
            let c = &crosses[p.cross];
            // What it crosses goes to its left, or to its right.
            let (other, left) = if p.second { (c.e, !c.left) } else { (c.f, c.left) };
            w[rings[all.of[other] as usize].set] += if left { -1 } else { 1 };
            p.after = w;
            p.next = if i + 1 == k { from } else { i + 1 };
            p.before = if i == from { k - 1 } else { i - 1 };
        }
        if w != [0; 2] {
            return None;
        }
    }
    // Then what one of them winds round where it starts tells it for all that cross it.
    let mut known = vec![false; rings.len()];
    let mut next = vec![];
    for n in 0..rings.len() {
        if known[n] || own[n].is_empty() {
            continue;
        }
        known[n] = true;
        next.push((n, all.start(n)?));
        while let Some((n, begin)) = next.pop() {
            own[n].clone().for_each(|i| passes[i].after = plus(passes[i].after, begin));
            for i in own[n].clone() {
                let c = &crosses[passes[i].cross];
                let other = c.pass[usize::from(!passes[i].second)];
                let m = all.of[passes[other].edge] as usize;
                if std::mem::replace(&mut known[m], true) {
                    continue;
                }
                // Before the crossing the one has on its left what the other has there after it.
                let begin = if c.left == passes[i].second {
                    let [x, y] = passes[passes[other].before].after;
                    plus(passes[i].after, [-x, -y])
                } else {
                    let [x, y] = passes[other].after;
                    plus(passes[passes[i].before].after, [-x, -y])
                };
                next.push((m, begin));
            }
        }
    }
    // Both rings through a crossing must say the same of what is round it.
    let ring = |edge: usize| all.of[edge] as usize;
    let fits = |c: &Cross| {
        let (e, f) = if c.left { (c.pass[0], c.pass[1]) } else { (c.pass[1], c.pass[0]) };
        let (own_e, own_f) = (rings[ring(passes[e].edge)].set, rings[ring(passes[f].edge)].set);
        let (e0, e1, f0, f1) = (passes[passes[e].before].after, passes[e].after, passes[passes[f].before].after, passes[f].after);
        e0 == f1 && e1 == beside(f1, own_f) && f0 == beside(e0, own_e)
    };
    crosses.iter().all(fits).then_some(crosses)
}

/// Puts together the outlines that go through crossings.
fn trace(&All { rings, ref of, .. }: &All, points: &[Ip], crosses: &[Cross], passes: &[Pass], keep: Keep, out: &mut Vec<Contour>) -> Option<()> {
    // For each stretch from a pass to the next: 1 if it bounds the result on its left, -1 on its right.
    let bounds: Vec<i8> = passes.iter().map(|p| {
        let set = rings[of[p.edge] as usize].set;
        i8::from(keep.has(p.after)) - i8::from(keep.has(beside(p.after, set)))
    }).collect();
    let mut used = vec![false; passes.len()];
    for first in 0..passes.len() {
        if bounds[first] == 0 || used[first] {
            continue;
        }
        let mut c: Contour = vec![];
        let mut at = first;
        while !std::mem::replace(&mut used[at], true) {
            let ahead = bounds[at] > 0;
            let (p, q) = (&passes[at], &passes[passes[at].next]);
            let r = &rings[of[p.edge] as usize];
            c.push(crosses[if ahead { p.cross } else { q.cross }].at);
            // The corners between: all those after the edge of `p`, up to the start of the edge of `q`.
            let n = r.end - r.first;
            let mut count = (q.edge + n - p.edge) % n;
            if count == 0 && (passes[at].next <= at) {
                count = n;
            }
            let corner = |i: usize| points[r.first + (p.edge - r.first + 1 + i) % n];
            if ahead { c.extend((0..count).map(corner)) } else { c.extend((0..count).rev().map(corner)) }
            // Round the crossing it comes to, over what is kept, to the next edge of that.
            let to = if ahead { q } else { p };
            let x = &crosses[to.cross];
            let (e, f) = (x.pass[0], x.pass[1]);
            // The stretches that leave it, counter-clockwise, and whether they go on from it.
            let four = if x.left { [(e, true), (f, true), (passes[e].before, false), (passes[f].before, false)] } else { [(e, true), (passes[f].before, false), (passes[e].before, false), (f, true)] };
            let came = match (to.second, ahead) {
                (false, true) => 2,
                (false, false) => 0,
                (true, true) => if x.left { 3 } else { 1 },
                (true, false) => if x.left { 1 } else { 3 },
            };
            let (next, on) = (1..4).map(|k| four[(came + 4 - k) % 4]).find(|(s, _)| bounds[*s] != 0)?;
            if (bounds[next] > 0) != on {
                return None;
            }
            at = next;
        }
        if at != first {
            return None;
        }
        out.push(c);
    }
    Some(())
}

/// Drops points that make no difference: all those dropped in a row, not only each, are within
/// [`FLAT`] of the edge that is left.
fn flatten(c: &mut Contour) {
    c.dedup();
    let mut out: Contour = Vec::with_capacity(c.len());
    // How far off those since the last to stay can be, and those before the first.
    let (mut off, mut start) = (0.0, 0.0);
    for (i, p) in c.iter().enumerate() {
        // The first and last to stay are next to each other, whatever was dropped between them.
        let (Some(last), Some(next)) = (out.last().or(c.last()), c.get(i + 1).or(out.first())) else { break };
        if p == last {
            continue;
        }
        let by = off + geo::apart(*last, *next, *p) + if i + 1 == c.len() { start } else { 0.0 };
        if by <= FLAT && geo::on_line(*last, *p, *next, FLAT) {
            off = by;
            continue;
        }
        if out.is_empty() {
            start = off;
        }
        off = 0.0;
        out.push(*p);
    }
    *c = out;
}

/// Whether the ring holds nothing but what rounding leaves.
fn thin(c: &Contour) -> bool {
    let round: f64 = (0..c.len()).map(|i| { let (p, q) = (c[i], c[(i + 1) % c.len()]); ((p.x - q.x) as f64).hypot((p.y - q.y) as f64) }).sum();
    geo::area(&vec![c.clone()]).abs() < round
}

/// [`outlines`] from the general engine where these cannot be told.
pub fn sure<'a>(a: impl IntoIterator<Item = &'a Contour> + Clone, b: &[Contour], keep: Keep, fixed: bool, near: &Bounds) -> Vec<Contour> {
    outlines(a.clone(), b, keep, fixed, near).unwrap_or_else(|| {
        let rule = if matches!(keep, Keep::Both) { OverlayRule::Intersect } else { OverlayRule::Difference };
        let fill = if matches!(keep, Keep::LessAnyWay) { FillRule::NonZero } else { FillRule::Positive };
        geo::combine(a, b, rule, fill).into_iter().flatten().collect()
    })
}

/// `rings` as shapes, each outline with the holes in it. Next to a hole on its left is copper, so the
/// first ring there bounds the same shape: its outline, or another hole of it. Where a hole touches
/// another ring, rounding can put that on either side of it, and the general engine sorts them.
pub fn shapes(rings: Vec<Contour>) -> Shapes {
    let (outer, holes): (Vec<Contour>, Vec<Contour>) = rings.into_iter().partition(|c| geo::signed_area(c) > 0.0);
    let mut out: Shapes = outer.into_iter().map(|c| vec![c]).collect();
    if holes.is_empty() || out.len() < 2 {
        if let Some(sh) = out.first_mut() {
            sh.extend(holes);
        }
        return out;
    }
    // All edges by the rows that they pass through, each with its ring: the outlines, then the holes.
    let all = || out.iter().map(|sh| &sh[0]).chain(&holes);
    let at = geo::bounds(all().flatten());
    let rows = (all().map(Vec::len).sum::<usize>() / 32).clamp(1, 2048);
    let tall = (at.hi.y - at.lo.y) / rows as i64 + 1;
    let row = |y: i64| ((y - at.lo.y) / tall) as usize;
    let mut edges: Vec<Vec<(usize, Ip, Ip)>> = vec![vec![]; rows];
    for (n, c) in all().enumerate() {
        for (i, a) in c.iter().enumerate() {
            let b = c[(i + 1) % c.len()];
            if a.y != b.y {
                edges[row(a.y.min(b.y))..=row(a.y.max(b.y))].iter_mut().for_each(|r| r.push((n, *a, b)));
            }
        }
    }
    let whole = |outer: Shapes, holes: Vec<Contour>| geo::union(&outer.into_iter().flatten().chain(holes).collect::<Vec<_>>());
    let touches = holes.iter().enumerate().any(|(h, c)| c.iter().min_by_key(|p| p.x).is_some_and(|p| {
        let rows = row((p.y - 2).max(at.lo.y))..=row((p.y + 2).min(at.hi.y));
        edges[rows].iter().flatten().any(|(n, a, b)| *n != out.len() + h && geo::apart(*a, *b, *p) <= ON)
    }));
    if touches {
        return whole(out, holes);
    }
    let left: Vec<Option<usize>> = holes.iter().enumerate().map(|(h, c)| {
        let p = c.iter().min_by_key(|p| p.x)?;
        let x = |a: Ip, b: Ip| (a.x - p.x) as f64 + (b.x - a.x) as f64 * ((p.y - a.y) as f64 / (b.y - a.y) as f64);
        let to_left = edges[row(p.y)].iter().filter(|(n, a, b)| *n != out.len() + h && (a.y > p.y) != (b.y > p.y) && a.x.min(b.x) <= p.x);
        to_left.map(|(n, a, b)| (x(*a, *b), *n)).filter(|(x, _)| *x <= 0.0).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, n)| n)
    }).collect();
    let home = |h: usize| {
        let mut home = left[h]?;
        for _ in 0..=left.len() {
            if home < out.len() {
                return Some(home);
            }
            home = left[home - out.len()]?;
        }
        None
    };
    let Some(homes) = (0..holes.len()).map(home).collect::<Option<Vec<usize>>>() else { return whole(out, holes) };
    for (home, c) in homes.into_iter().zip(holes) {
        out[home].push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn differ(got: &[Contour], good: &Shapes) -> f64 {
        let good: Vec<Contour> = good.iter().flatten().cloned().collect();
        geo::combine(got, &good, OverlayRule::Xor, FillRule::NonZero).iter().map(|s| geo::area(s).abs()).sum()
    }

    fn poly(p: &[(i64, i64)]) -> Contour {
        p.iter().map(|(x, y)| Ip::new(*x, *y)).collect()
    }

    /// Rings of `corners` corners with the copper on their left, all over a square millimetre. Many
    /// share corners and edges, as those of real copper do.
    fn rings(seed: u64, count: usize, corners: usize) -> Vec<Contour> {
        let mut r = Shake(seed);
        let mut at = |to: i64| ((r.next() + 31.0) as i64 * 61 + (r.next() + 31.0) as i64) * to / 3843;
        (0..count).map(|_| {
            let (x, y, wide) = (at(20) * 50_000, at(20) * 50_000, 50_000 * (1 + at(4)));
            (0..corners).map(|k| {
                let a = std::f64::consts::TAU * k as f64 / corners as f64;
                Ip::new(x + (wide as f64 * a.cos()) as i64, y + (wide as f64 * a.sin()) as i64)
            }).collect()
        }).collect()
    }

    #[test]
    fn agrees_with_the_general_engine() {
        let near = Bounds { lo: Ip::new(-300_000, -300_000), hi: Ip::new(1_300_000, 1_300_000) };
        let mut done = 0;
        for seed in 1..60 {
            let (a, b) = (rings(seed, 12, 4 + seed as usize % 9), rings(seed + 1000, 25, 4 + seed as usize % 7));
            for (keep, rule) in [(Keep::Less, OverlayRule::Difference), (Keep::Both, OverlayRule::Intersect)] {
                let Some(got) = outlines(&a, &b, keep, false, &near) else { continue };
                done += 1;
                let good = geo::combine(&a, &b, rule, FillRule::Positive);
                // A few nanometres along the edges at most.
                assert!(differ(&got, &good) < 2e8, "seed {seed}: {} nm2", differ(&got, &good));
                assert!((shapes(got).iter().map(geo::area).sum::<f64>() - good.iter().map(geo::area).sum::<f64>()).abs() < 2e8, "seed {seed}");
            }
        }
        assert!(done > 100, "only {done} were not too close to call");
    }

    #[test]
    fn edges_on_each_other_leave_no_slivers() {
        let near = Bounds { lo: Ip::new(0, 0), hi: Ip::new(1_000_000, 1_000_000) };
        let mut done = 0;
        for seed in 1..200 {
            let mut r = Shake(seed);
            let mut at = |to: i64| (r.next() + 31.0) as i64 * to / 63;
            // Cuts on a coarse grid share edges with each other and with those of the plate.
            let cuts: Vec<Contour> = (0..1 + seed as usize % 9).map(|_| {
                let (x, y) = (at(9) * 100_000, at(9) * 100_000);
                let (w, h) = (100_000 * (1 + at(3)), 100_000 * (1 + at(3)));
                Bounds { lo: Ip::new(x, y), hi: Ip::new((x + w).min(1_000_000), (y + h).min(1_000_000)) }.contour()
            }).collect();
            for (keep, rule) in [(Keep::Less, OverlayRule::Difference), (Keep::Both, OverlayRule::Intersect)] {
                done += usize::from(outlines(&[near.contour()], &cuts, keep, false, &near).is_some());
                let got = sure(&[near.contour()], &cuts, keep, false, &near);
                assert!(!slivers(&got, &[near]), "seed {seed}: {got:?}");
                assert!(differ(&got, &geo::combine(&[near.contour()], &cuts, rule, FillRule::Positive)) < 1e7, "seed {seed}");
            }
        }
        assert!(done > 20, "only {done} were not too close to call");
    }

    #[test]
    fn a_ring_cut_on_one_edge_goes_all_the_way_round() {
        let square = |x: i64, y: i64, w: i64, h: i64| vec![Ip::new(x, y), Ip::new(x + w, y), Ip::new(x + w, y + h), Ip::new(x, y + h)];
        let near = Bounds { lo: Ip::new(-1000, -1000), hi: Ip::new(11_000, 11_000) };
        // A notch in the edge that ends at the corner where the ring starts, and one in that after it.
        for notch in [square(-500, 4000, 1000, 1000), square(4000, -500, 1000, 1000)] {
            let got = outlines(&[square(0, 0, 10_000, 10_000)], &[notch], Keep::Less, false, &near).unwrap();
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].len(), 8);
            assert!((geo::area(&got) - 99.5e6).abs() < 1e5);
        }
    }

    #[test]
    fn holes_go_to_the_outline_round_them() {
        let square = |x: i64, w: i64, hole: bool| {
            let mut c = vec![Ip::new(x, x), Ip::new(x + w, x), Ip::new(x + w, x + w), Ip::new(x, x + w)];
            if hole { c.reverse() }
            c
        };
        // A plate with a hole, in that an island with two holes in a row, and a plate beside it all.
        let mut row = square(60, 5, true);
        row.iter_mut().for_each(|p| p.x -= 12);
        let sh = shapes(vec![square(0, 100, false), square(20, 70, true), square(40, 40, false), square(60, 5, true), row, square(200, 10, false)]);
        assert_eq!(sh.iter().map(Vec::len).collect::<Vec<_>>(), [2, 3, 1]);
        assert_eq!(sh[0][1], square(20, 70, true));
    }

    #[test]
    fn a_hole_that_touches_its_outline_is_kept() {
        let far = poly(&[(5000, 0), (6000, 0), (6000, 1000), (5000, 1000)]);
        // The hole's furthest corner to the left is on a corner of the outline, or on an edge of it.
        for left in [&[(0, 1000), (400, 500), (0, 0)][..], &[(0, 1000), (0, 0)], &[(400, 1000), (400, 500), (0, 0)], &[(0, 1000), (400, 500), (400, 0)]] {
            let mut plate = vec![(1000, 0), (1000, 1000)];
            plate.extend(left);
            // Rounding can put it a nanometre outside, too.
            for off in [0, 1] {
                let hole = poly(&[(if left.len() == 2 { 0 } else { 400 } - off, 500), (700, 700), (700, 300)]);
                for rings in [vec![poly(&plate), hole.clone(), far.clone()], vec![far.clone(), poly(&plate), hole.clone()]] {
                    let all: f64 = rings.iter().map(|c| geo::signed_area(c)).sum();
                    let got = shapes(rings);
                    assert!((got.iter().map(geo::area).sum::<f64>() - all).abs() < 1000.0, "{left:?} {off}: {got:?}");
                }
            }
        }
    }

    #[test]
    fn a_hole_touching_a_corner_needs_the_touching_guard() {
        let a = poly(&[(0, 0), (100, 0), (100, 100), (0, 100)]);
        let b = poly(&[(-100, 0), (-50, 0), (-50, 150), (-100, 150)]);
        let hole = poly(&[(0, 100), (20, 100), (20, 20)]);
        // Signed areas: 100 * 100 - 20 * 80 / 2 = 9200 and 50 * 150 = 7500.
        let sh = shapes(vec![a, hole, b]);
        let mut areas: Vec<f64> = sh.iter().map(geo::area).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        assert_eq!(areas.len(), 2);
        assert!((areas[0] - 7500.0).abs() < 1.0 && (areas[1] - 9200.0).abs() < 1.0, "{sh:?}");
    }

    #[test]
    fn a_hole_touching_a_level_edge_needs_the_home_fallback() {
        let a = poly(&[(0, 0), (100, 0), (100, 100), (0, 100)]);
        let hole = poly(&[(50, 100), (90, 60), (90, 20)]);
        let far = poly(&[(5000, 0), (6000, 0), (6000, 1000), (5000, 1000)]);
        // Signed areas: 100 * 100 - 40 * 40 / 2 + 1000 * 1000 = 1_009_200.
        let sh = shapes(vec![a, hole, far]);
        assert!((sh.iter().map(geo::area).sum::<f64>() - 1_009_200.0).abs() < 1.0, "{sh:?}");
    }

    #[test]
    fn a_second_try_finds_what_the_first_cannot() {
        // The first six corners belong to a ring far away, so the second ring's first and last
        // corners get offsets 6 and 14. Relative to (0, 0) they become (-33, 264) and (19, -152):
        // (-33) * (-152) - 264 * 19 = 0, and the signs differ, so (0, 0) lies on that edge.
        // The cut's fixed corner at (0, 0) is therefore on it, where side() gives None.
        let pad = poly(&[(0, 20_000), (4_000, 20_000), (6_000, 22_000), (4_000, 24_000), (0, 24_000), (-2_000, 22_000)]);
        let main = poly(&[(-1, 4), (-10_097, 1_392), (-15_827, 9_088), (-25_398, 8_418), (-30_000, 0), (-25_398, -8_418), (-15_827, -9_088), (-10_097, -1_392), (0, -2)]);
        let cut = poly(&[(0, 0), (-100, -100), (-100, 100)]);
        let near = Bounds { lo: Ip::new(-40_000, -30_000), hi: Ip::new(30_000, 30_000) };
        let (a, b) = ([pad, main], [cut]);
        let refs: Vec<&Contour> = a.iter().collect();
        assert!(shaken(&refs, &b, Keep::Less, true, &near, Shake(0x9e37_79b9_7f4a_7c15)).is_none());
        assert!(outlines(&a, &b, Keep::Less, true, &near).is_some());
    }

    #[test]
    fn many_small_steps_do_not_drift() {
        let r = 5_000_000.0;
        for step in [1000.0, 100.0] {
            let n = (std::f64::consts::FRAC_PI_4 * r / step) as usize;
            let mut c: Contour = (0..=n).map(|i| { let a = i as f64 * step / r; Ip::new((r * a.cos()).round() as i64, (r * a.sin()).round() as i64) }).collect();
            c.push(Ip::new(0, 0));
            flatten(&mut c);
            let off = c.windows(2).filter(|w| w.iter().all(|p| *p != Ip::new(0, 0))).map(|w| r - ((w[0].x + w[1].x) as f64 / 2.0).hypot((w[0].y + w[1].y) as f64 / 2.0)).fold(0.0, f64::max);
            // What rounding does to the points comes on top.
            assert!(off < FLAT + 1.5, "{off} nm in steps of {step} nm");
        }
    }
}
