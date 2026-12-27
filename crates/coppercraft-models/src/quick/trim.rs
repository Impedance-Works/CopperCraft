//! A face's outline carried over to its surface's (u, v), and the part inside it meshed.

use super::curve::{slack, turn};
use super::surface::{Surface, Uv};
use super::vec::{Frame, V, add, cross, dist, dot, len, lerp, mul, sub, unit};
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

type Read<T> = Result<T, &'static str>;

/// The triangles of a body so far.
#[derive(Default, Clone)]
pub struct Soup {
    pub points: Vec<V>,
    pub normals: Vec<V>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Copy, Debug)]
struct Corner {
    q: Uv,
    p: V,
    /// The line to the next corner only closes the outline: no edge of the face runs there.
    bridge: bool,
}

impl Corner {
    fn new(q: Uv, p: V) -> Corner {
        Corner { q, p, bridge: false }
    }
}

/// One closed line round a face.
pub struct Loop {
    pub points: Vec<V>,
    /// It runs along one of its edges both ways: what it encloses is the face, whichever way round
    /// it is written.
    pub seam: bool,
}

/// An outline in (u, v), and how many times it goes round in each direction.
struct Ring {
    corners: Vec<Corner>,
    turns: [i32; 2],
    seam: bool,
}

fn area(c: &[Corner]) -> f64 {
    let o = c.first().map_or([0.0; 2], |c| c.q);
    let cross = |a: Uv, b: Uv| (a[0] - o[0]) * (b[1] - o[1]) - (b[0] - o[0]) * (a[1] - o[1]);
    (0..c.len()).map(|i| cross(c[i].q, c[(i + 1) % c.len()].q)).sum::<f64>() / 2.0
}

fn inside(loops: &[Vec<Corner>], q: Uv) -> bool {
    let mut odd = false;
    for c in loops {
        for i in 0..c.len() {
            let (a, b) = (c[i].q, c[(i + 1) % c.len()].q);
            if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < a[0] + (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) {
                odd = !odd;
            }
        }
    }
    odd
}

/// Meshes the part of `s` inside `outlines` (points in order, seen from the face's outside, the
/// inside on the left). `sense`: the face looks the way the surface's normal does.
pub fn face(s: &Surface, outlines: &[Loop], sense: bool, tol: f64, out: &mut Soup) -> Read<()> {
    if let Surface::Plane(f) = s {
        return flat(f, outlines, sense, tol, out);
    }
    let Surface::Sphere { at, r } = s else { return curved(s, outlines, sense, tol, out) };
    // A sphere can have its poles anywhere: best where the outline is far from them, or goes
    // round one.
    let start = (out.points.len(), out.normals.len(), out.triangles.len());
    let ring = outlines.iter().map(|o| &o.points).find(|o| o.len() > 2);
    let sum = ring.map_or([0.0; 3], |o| (0..o.len()).fold([0.0; 3], |a, i| add(a, cross(sub(o[i], at.o), sub(o[(i + 1) % o.len()], at.o)))));
    let mut frames = vec![];
    if len(sum) > 1e-6 * r * r
        && let (Some(c), Some(ring)) = (unit(sum).map(|c| if sense { c } else { mul(c, -1.0) }), ring)
    {
        let up = Frame::new(at.o, c, None);
        if let Some(up) = up.filter(|_| ring.iter().all(|p| dot(sub(*p, at.o), c) > 0.2 * r)) {
            frames.extend(Frame::new(at.o, up.x, Some(c)));
        }
        frames.extend(up);
    }
    frames.push(*at);
    let mut last = Err("a sphere's outline");
    for at in frames {
        last = curved(&Surface::Sphere { at, r: *r }, outlines, sense, tol, out);
        if last.is_ok() {
            break;
        }
        out.points.truncate(start.0);
        out.normals.truncate(start.1);
        out.triangles.truncate(start.2);
    }
    last
}

fn flat(f: &Frame, outlines: &[Loop], sense: bool, tol: f64, out: &mut Soup) -> Read<()> {
    let mut loops: Vec<(f64, Vec<Corner>)> = vec![];
    for o in outlines.iter().map(|o| &o.points).filter(|o| o.len() > 2) {
        let mut c = Vec::with_capacity(o.len());
        for p in o {
            let l = f.local(*p);
            if l[2].abs() > slack(tol) {
                return Err("an edge off its plane");
            }
            c.push(Corner::new([l[0], l[1]], *p));
        }
        loops.push((area(&c).abs(), c));
    }
    loops.sort_by(|a, b| b.0.total_cmp(&a.0));
    // No outline with an area: a sliver thinner than the tolerance.
    let whole = loops.first().map_or(0.0, |l| l.0);
    if whole <= 0.0 {
        return if outlines.is_empty() { Err("a plane without an outline") } else { Ok(()) };
    }
    let wanted = whole - loops[1..].iter().map(|l| l.0).sum::<f64>();
    let corners: Vec<Corner> = loops.iter().flat_map(|l| l.1.iter().copied()).collect();
    let xy: Vec<f64> = corners.iter().flat_map(|c| c.q).collect();
    let mut at = 0;
    let starts: Vec<usize> = loops.iter().map(|l| (at, at += l.1.len()).0).skip(1).collect();
    let found = earcutr::earcut(&xy, &starts, 2).unwrap_or_default();
    let size = |t: &[usize]| {
        let (a, b, c) = (corners[t[0]].q, corners[t[1]].q, corners[t[2]].q);
        ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])) / 2.0
    };
    let got: f64 = found.chunks_exact(3).map(|t| size(t).abs()).sum();
    if (got - wanted).abs() > 1e-3 * whole {
        // Several islands, or an outline that crosses itself.
        let loops: Vec<Vec<Corner>> = loops.into_iter().map(|l| l.1).collect();
        return strips(&Surface::Plane(*f), &loops, sense, tol, out);
    }
    let base = out.points.len() as u32;
    let n = if sense { f.z } else { mul(f.z, -1.0) };
    out.points.extend(corners.iter().map(|c| c.p));
    out.normals.extend(corners.iter().map(|_| n));
    out.triangles.extend(found.chunks_exact(3).map(|t| {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| base + i as u32);
        if (size(t) > 0.0) == sense { [a, b, c] } else { [a, c, b] }
    }));
    Ok(())
}

fn curved(s: &Surface, outlines: &[Loop], sense: bool, tol: f64, out: &mut Soup) -> Read<()> {
    let mut rings = vec![];
    // A loop of one vertex marks a pole, which the other outlines imply.
    for o in outlines.iter().filter(|o| o.points.len() > 1) {
        rings.push(ring(s, o, tol)?);
    }
    let loops = outline(s, rings, sense, tol)?;
    strips(s, &loops, sense, tol, out)
}

/// Carries one outline over to (u, v), without a jump where a direction starts again.
fn ring(s: &Surface, Loop { points, seam }: &Loop, tol: f64) -> Read<Ring> {
    let period = s.period();
    let mut found = Vec::with_capacity(points.len());
    let mut near = None;
    for p in points {
        let (q, far) = s.find(*p, near, tol);
        if far.is_nan() || far > slack(tol) {
            return Err("an edge off its surface");
        }
        let pole = s.pole(q, tol);
        if pole.is_none() {
            near = Some(q);
        }
        found.push((q, pole, *p));
    }
    let first = found.iter().position(|f| f.1.is_none()).ok_or("an outline of poles")?;
    found.rotate_left(first);
    let mut out: Vec<Corner> = vec![Corner::new(found[0].0, found[0].2)];
    let start = found[0].0;
    let mut last = start;
    // A pole on the way, and where in `out` the corner after it goes.
    let mut pole: Option<(usize, Uv, V)> = None;
    let mut jump: Option<(usize, usize)> = None;
    let count = found.len();
    let mut turns = [0; 2];
    for i in 1..=count {
        let (mut q, at_pole, p) = found[i % count];
        for k in 0..2 {
            if let Some(w) = period[k] {
                q[k] += ((last[k] - q[k]) / w).round() * w;
                let free = at_pole == Some(k) || pole.is_some_and(|p| p.0 == k);
                if !free && (q[k] - last[k]).abs() > 0.42 * w {
                    return Err("an edge half way round");
                }
            }
        }
        if let Some(axis) = at_pole {
            if pole.is_none() {
                q[axis] = last[axis];
                out.push(Corner::new(q, p));
                pole = Some((axis, q, p));
            }
            continue;
        }
        if let Some((axis, mut at, p)) = pole.take() {
            at[axis] = q[axis];
            jump.get_or_insert((axis, out.len()));
            out.push(Corner::new(at, p));
        }
        if i < count {
            out.push(Corner::new(q, p));
            last = q;
        } else {
            for k in 0..2 {
                turns[k] = period[k].map_or(0, |w| ((q[k] - start[k]) / w).round() as i32);
            }
        }
    }
    // Any step across a pole will do, so take the one that brings the outline back.
    if let Some((axis, from)) = jump
        && let Some(w) = period[axis]
    {
        for c in &mut out[from..] {
            c.q[axis] -= f64::from(turns[axis]) * w;
        }
        turns[axis] = 0;
    }
    Ok(Ring { corners: out, turns, seam: *seam })
}

/// The outlines as closed loops in (u, v): inside is inside an odd number of them.
fn outline(s: &Surface, rings: Vec<Ring>, sense: bool, tol: f64) -> Read<Vec<Vec<Corner>>> {
    let period = s.period();
    let whole = matches!(s, Surface::Sphere { .. }) || matches!(s, Surface::Torus { big, small, .. } if big > small);
    let (round, mut holes): (Vec<Ring>, Vec<Ring>) = rings.into_iter().partition(|r| r.turns != [0, 0]);
    let mut loops = if round.is_empty() {
        let big = (0..holes.len()).max_by(|a, b| area(&holes[*a].corners).abs().total_cmp(&area(&holes[*b].corners).abs()));
        let size = big.map_or(0.0, |b| area(&holes[b].corners));
        if whole && size.abs() < 1e-6 {
            // Only a seam, or nothing: all of it.
            holes.clear();
            vec![all(s, 0.0, 0.0, tol)]
        } else if whole && (size > 0.0) != sense && !big.is_some_and(|b| holes[b].seam) {
            // All of it but a hole: start it half way round from the hole.
            let c = &holes[big.unwrap_or(0)].corners;
            let middle = |k: usize| {
                let (lo, hi) = c.iter().fold((f64::MAX, f64::MIN), |a, c| (a.0.min(c.q[k]), a.1.max(c.q[k])));
                (lo + hi) / 2.0 - PI
            };
            vec![all(s, middle(0), middle(1), tol)]
        } else {
            vec![holes.swap_remove(big.ok_or("no outline")?).corners]
        }
    } else {
        bands(s, round, sense, tol)?
    };
    for h in holes {
        let shifts = |k: usize| period[k].map_or(vec![0.0], |w| [0.0, 1.0, -1.0, 2.0, -2.0].map(|n| n * w).to_vec());
        let vs = shifts(1);
        let outer = &loops[..1];
        let mid = Uv::from([0, 1].map(|k| (h.corners[0].q[k] + h.corners[h.corners.len() / 2].q[k]) / 2.0));
        let shift = shifts(0).into_iter().flat_map(|u| vs.iter().map(move |v| [u, *v])).find(|d| inside(outer, [mid[0] + d[0], mid[1] + d[1]]));
        let d = match shift {
            Some(d) => d,
            None if period == [None; 2] || loops.len() > 1 => [0.0; 2],
            None => return Err("a hole outside its face"),
        };
        loops.push(h.corners.into_iter().map(|c| Corner { q: [c.q[0] + d[0], c.q[1] + d[1]], ..c }).collect());
    }
    Ok(loops)
}

/// All of a sphere or a torus, from `u` and (for a torus) from `v`.
fn all(s: &Surface, u: f64, v: f64, tol: f64) -> Vec<Corner> {
    let ball = matches!(s, Surface::Sphere { .. });
    let (v0, v1) = if ball { (-FRAC_PI_2, FRAC_PI_2) } else { (v, v + TAU) };
    let n = if let Surface::Torus { big, small, .. } = s { (TAU / turn(big + small, tol)).ceil() as usize } else { 1 };
    let row = |v: f64| (0..=n).map(move |i| [u + TAU * i as f64 / n as f64, v]);
    row(v0).chain(row(v1).rev()).map(|q| Corner { q, p: s.at(q).0, bridge: true }).collect()
}

/// Loops made from the outlines that go all the way round: each pair is the two ends of a
/// tube, and one on its own closes at a pole.
fn bands(s: &Surface, mut rings: Vec<Ring>, sense: bool, tol: f64) -> Read<Vec<Vec<Corner>>> {
    let axis = usize::from(rings[0].turns[0] == 0);
    let over = 1 - axis;
    if rings.iter().any(|r| r.turns[axis].abs() != 1 || r.turns[over] != 0) {
        return Err("an outline round twice");
    }
    let w = s.period()[axis].ok_or("no period")?;
    let level = |r: &Ring| r.corners.iter().map(|c| c.q[over]).sum::<f64>() / r.corners.len() as f64;
    // The face lies on the left of its outline: above one that goes round forwards.
    let above = |r: &Ring| ((r.turns[axis] > 0) == sense) == (axis == 0);
    if let [r] = &rings[..] {
        let (at, up) = (level(r), above(r));
        let pole = s.poles(axis, tol).into_iter().filter(|p| (*p > at) == up).min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
        let pole = pole.ok_or("one outline round a tube")?;
        let mut c = closed(r, axis, w);
        let (first, last) = (c[0].q[axis], c[c.len() - 1].q[axis]);
        for t in [last, first] {
            let mut q = [pole; 2];
            q[axis] = t;
            c.push(Corner { q, p: s.at(q).0, bridge: true });
        }
        return Ok(vec![c]);
    }
    if !rings.len().is_multiple_of(2) {
        return Err("an odd number of outlines round a tube");
    }
    if let Some(v) = s.period()[over] {
        if rings.len() != 2 {
            return Err("several tubes on a ring");
        }
        // The second end lies on the side of the first the face is on.
        let (a, b, up) = (level(&rings[0]), level(&rings[1]), above(&rings[0]));
        let gap = if up { (b - a).rem_euclid(v) } else { -((a - b).rem_euclid(v)) };
        for c in &mut rings[1].corners {
            c.q[over] += a + gap - b;
        }
    }
    rings.sort_by(|a, b| level(a).total_cmp(&level(b)));
    let mut loops = vec![];
    for pair in rings.chunks_exact(2) {
        if pair[0].turns[axis] == pair[1].turns[axis] {
            return Err("both ends of a tube go the same way");
        }
        let mut c = closed(&pair[0], axis, w);
        let back = closed(&pair[1], axis, w);
        let shift = ((c[c.len() - 1].q[axis] - back[0].q[axis]) / w).round() * w;
        c.extend(back.into_iter().map(|mut c| {
            c.q[axis] += shift;
            c
        }));
        loops.push(c);
    }
    Ok(loops)
}

/// The corners of a ring that goes round, with the first again at the end, one turn on.
fn closed(r: &Ring, axis: usize, w: f64) -> Vec<Corner> {
    let mut c = r.corners.clone();
    let mut end = c[0];
    end.q[axis] += f64::from(r.turns[axis]) * w;
    end.bridge = true;
    c.push(end);
    c
}

/// One side of an outline, from its lower end to its upper end along the sweep.
struct Side {
    from: Corner,
    to: Corner,
    bridge: bool,
    /// Sweep positions, one for corners that are only rounding apart.
    s: [f64; 2],
}

/// Meshes the inside of `loops`: cut across `sweep` at every corner and wherever the surface
/// bends, each strip is a stack of four-sided cells.
fn strips(s: &Surface, loops: &[Vec<Corner>], sense: bool, tol: f64, out: &mut Soup) -> Read<()> {
    let spread = |k: usize| {
        let mut v: Vec<f64> = loops.iter().flatten().map(|c| c.q[k]).collect();
        v.sort_by(f64::total_cmp);
        let eps = 1e-7 * (v.last().copied().unwrap_or(0.0) - v.first().copied().unwrap_or(0.0));
        v.dedup_by(|b, a| *b - *a <= eps);
        v
    };
    let (us, vs) = (spread(0), spread(1));
    let sweep = if s.straight(1) || !s.straight(0) && us.len() <= vs.len() { 0 } else { 1 };
    let over = 1 - sweep;
    let (mut cuts, levels) = if sweep == 0 { (us, vs) } else { (vs, us) };
    let ends = |v: &[f64]| (v.first().copied().unwrap_or(0.0), v.last().copied().unwrap_or(0.0));
    if ends(&cuts).0 >= ends(&cuts).1 || ends(&levels).0 >= ends(&levels).1 {
        return Ok(());
    }
    let snap = |t: f64| {
        let i = cuts.partition_point(|c| *c <= t);
        // Corners merged by `spread` sit at or just after the one that stands for them.
        cuts[i.saturating_sub(1)]
    };
    let mut sides = vec![];
    let mut rows = vec![ends(&levels).0, ends(&levels).1];
    for c in loops {
        for i in 0..c.len() {
            let (a, b) = (c[i], c[(i + 1) % c.len()]);
            let (sa, sb) = (snap(a.q[sweep]), snap(b.q[sweep]));
            if sa == sb {
                rows.extend([a.q[over], b.q[over]]);
            } else if sa < sb {
                sides.push(Side { from: a, to: b, bridge: a.bridge, s: [sa, sb] });
            } else {
                sides.push(Side { from: b, to: a, bridge: a.bridge, s: [sb, sa] });
            }
        }
    }
    let gap = 1e-7 * (ends(&levels).1 - ends(&levels).0);
    rows.sort_by(f64::total_cmp);
    rows.dedup_by(|b, a| *b - *a <= gap);
    s.lines(sweep, &mut cuts, ends(&levels), tol);
    s.lines(over, &mut rows, ends(&cuts), tol);
    if cuts.len() > 20_000 || rows.len() > 20_000 || cuts.len() * rows.len() > 4_000_000 {
        return Err("a face with too many cells");
    }
    sides.sort_by(|a, b| a.s[0].total_cmp(&b.s[0]));
    let mut mesh = Mesher { s, sweep, sense, seen: HashMap::new(), out };
    let mut next = 0;
    let mut live: Vec<usize> = vec![];
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        live.retain(|i| sides[*i].s[1] >= b);
        while sides.get(next).is_some_and(|s| s.s[0] <= a) {
            if sides[next].s[1] >= b {
                live.push(next);
            }
            next += 1;
        }
        if !live.len().is_multiple_of(2) {
            return Err("an open outline");
        }
        let at = |i: usize, t: f64| {
            let x = &sides[i];
            let f = (t - x.s[0]) / (x.s[1] - x.s[0]);
            (x.from.q[over] + (x.to.q[over] - x.from.q[over]) * f, (!x.bridge).then(|| lerp(x.from.p, x.to.p, f)))
        };
        let mut here: Vec<[(f64, Option<V>); 2]> = live.iter().map(|i| [at(*i, a), at(*i, b)]).collect();
        here.sort_by(|x, y| (x[0].0 + x[1].0).total_cmp(&(y[0].0 + y[1].0)));
        for cell in here.chunks_exact(2) {
            mesh.cell([a, b], &cell[0], &cell[1], &rows, gap);
        }
    }
    Ok(())
}

struct Mesher<'a> {
    s: &'a Surface,
    sweep: usize,
    sense: bool,
    seen: HashMap<[u64; 2], u32>,
    out: &'a mut Soup,
}

impl Mesher<'_> {
    fn corner(&mut self, s: f64, t: f64, p: Option<V>, inward: Uv) -> u32 {
        let q = if self.sweep == 0 { [s, t] } else { [t, s] };
        *self.seen.entry([s.to_bits(), t.to_bits()]).or_insert_with(|| {
            let p = p.unwrap_or_else(|| self.s.at(q).0);
            // At a pole, the direction the face has just beside it.
            let to = if self.sweep == 0 { inward } else { [inward[1], inward[0]] };
            let beside = |f: f64| [q[0] + (to[0] - q[0]) * f, q[1] + (to[1] - q[1]) * f];
            let n = self.s.normal(q).or_else(|| self.s.normal(beside(1e-3))).or_else(|| self.s.normal(beside(0.1))).unwrap_or([0.0, 0.0, 1.0]);
            self.out.points.push(p);
            self.out.normals.push(if self.sense { n } else { mul(n, -1.0) });
            self.out.points.len() as u32 - 1
        })
    }

    /// The cell between two sides, over the strip `s`, cut at `rows`.
    fn cell(&mut self, s: [f64; 2], low: &[(f64, Option<V>); 2], high: &[(f64, Option<V>); 2], rows: &[f64], gap: f64) {
        let mid = [(s[0] + s[1]) / 2.0, (low[0].0 + low[1].0 + high[0].0 + high[1].0) / 4.0];
        let mut ladder = [vec![], vec![]];
        for k in 0..2 {
            let (a, b) = (low[k], high[k]);
            ladder[k].push((a.0, self.corner(s[k], a.0, a.1, mid)));
            let from = rows.partition_point(|r| *r <= a.0 + gap);
            for r in rows[from..].iter().take_while(|r| **r < b.0 - gap) {
                ladder[k].push((*r, self.corner(s[k], *r, None, mid)));
            }
            if b.0 > a.0 + gap {
                ladder[k].push((b.0, self.corner(s[k], b.0, b.1, mid)));
            }
        }
        let [l, r] = ladder;
        let (mut i, mut j) = (0, 0);
        while i + 1 < l.len() || j + 1 < r.len() {
            let left = j + 1 >= r.len() || i + 1 < l.len() && l[i + 1].0 <= r[j + 1].0;
            let t = if left { [l[i].1, r[j].1, l[i + 1].1] } else { [l[i].1, r[j].1, r[j + 1].1] };
            if left { i += 1 } else { j += 1 }
            let p = t.map(|k| self.out.points[k as usize]);
            if dist(p[0], p[1]) > 0.0 && dist(p[1], p[2]) > 0.0 && dist(p[2], p[0]) > 0.0 {
                self.out.triangles.push(if self.sense == (self.sweep == 0) { t } else { [t[0], t[2], t[1]] });
            }
        }
    }
}
