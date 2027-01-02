//! Path finding over a [`Field`]: corner paths, walkaround (A* over obstacle hull corners, adding
//! obstacles only as they get in the way), stop-at-first-obstacle, and gloss (fewest corners).

use crate::Corner;
use crate::index::{Field, Key};
use coppercraft_geom::{Arc, Coord, Point, pt};
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// The ways to join `a` to `b` in a corner mode (one or two paths, each with `a` and `b`).
pub(crate) fn corner_paths(a: Point, b: Point, corner: Corner) -> Vec<Vec<Point>> {
    let d = b - a;
    if d.x == 0 || d.y == 0 || corner == Corner::Any {
        return vec![vec![a, b]];
    }
    match corner {
        Corner::D90 | Corner::Arc90 => vec![vec![a, pt(b.x, a.y), b], vec![a, pt(a.x, b.y), b]],
        _ => {
            if d.x.abs() == d.y.abs() {
                return vec![vec![a, b]];
            }
            let k = d.x.abs().min(d.y.abs());
            let diag = pt(k * d.x.signum(), k * d.y.signum());
            vec![vec![a, a + diag, b], vec![a, b - diag, b]]
        }
    }
}

/// The second of the two one-bend paths from `a` to `b` turns less from the way `h` than the first.
pub(crate) fn second_is_straighter(h: Point, a: Point, b: Point, corner: Corner) -> bool {
    let paths = corner_paths(a, b, corner);
    // The cosine of the turn into a path, times the length of `h`.
    let turn = |path: &[Point]| {
        let d = path[1] - path[0];
        (h.x as f64 * d.x as f64 + h.y as f64 * d.y as f64) / (d.x as f64).hypot(d.y as f64)
    };
    paths.len() == 2 && turn(&paths[1]) > turn(&paths[0]) + 1.0
}

/// Length of the path between two points in a corner mode.
pub(crate) fn cost(a: Point, b: Point, corner: Corner) -> i64 {
    let (dx, dy) = ((b.x - a.x).abs() as f64, (b.y - a.y).abs() as f64);
    (match corner {
        Corner::Any => dx.hypot(dy),
        Corner::D90 | Corner::Arc90 => dx + dy,
        _ => dx.max(dy) + (std::f64::consts::SQRT_2 - 1.0) * dx.min(dy),
    }) as i64
}

fn path_clear(f: &Field, p: &[Point], found: &mut Vec<Key>) -> bool {
    let mut ok = true;
    for w in p.windows(2) {
        if w[0] == w[1] {
            continue;
        }
        let h = f.hits(w[0], w[1]);
        if !h.is_empty() {
            ok = false;
            found.extend(h);
        }
    }
    ok
}

pub(crate) struct Found {
    /// Every corner, start and end included.
    pub path: Vec<Point>,
    pub reached: bool,
    pub blockers: Vec<Key>,
}

/// How hard a search may try: rounds of learning obstacles, and heap pops per round.
#[derive(Clone, Copy)]
pub(crate) struct Budget {
    pub rounds: usize,
    pub pops: usize,
    /// Obstacles measured (and corners weighed), in all rounds together: what the time goes to.
    pub work: usize,
}

/// For the head: enough to find a way around a crowded board.
pub(crate) const HEAD: Budget = Budget { rounds: 40, pops: 60_000, work: usize::MAX };
/// For a push: a push is local, so give up early.
pub(crate) const PUSH: Budget = Budget { rounds: 6, pops: 4_000, work: usize::MAX };
const MAX_NODES: usize = 3000;

/// Walk from `s` to `e` around everything in the field.
pub(crate) fn walkaround(f: &Field, s: Point, e: Point, corner: Corner) -> Found {
    walkaround_with(f, s, e, corner, HEAD)
}


/// A* queue entry: (estimate, cost so far, node, previous node, round).
type Entry = (i64, i64, usize, usize, usize);
pub(crate) fn walkaround_with(f: &Field, s: Point, e: Point, corner: Corner, budget: Budget) -> Found {
    walkaround_counted(f, s, e, corner, budget).0
}

/// [`walkaround_with`], and the work it took. Arcs get plain octagons round them first, which are
/// cheap to search; only when those leave no way are they hugged closely, out of the same allowance.
fn walkaround_counted(f: &Field, s: Point, e: Point, corner: Corner, budget: Budget) -> (Found, usize) {
    let (plain, used, met_arc) = walkaround_once(f, s, e, corner, budget);
    if plain.reached || !met_arc || used >= budget.work || f.ix.spent() {
        return (plain, used);
    }
    f.set_close(true);
    let (close, more, _) = walkaround_once(f, s, e, corner, Budget { work: budget.work - used, ..budget });
    f.set_close(false);
    (if close.reached { close } else { plain }, used + more)
}

/// One search, the work it took, and whether an arc was in the way.
fn walkaround_once(f: &Field, s: Point, e: Point, corner: Corner, budget: Budget) -> (Found, usize, bool) {
    if !f.hits(e, e).is_empty() {
        // The cursor is on an obstacle: go as far as we can towards it.
        return (stop(f, s, e, corner, false), 1, false);
    }
    let mut nodes = vec![s, e];
    let mut stretches: HashSet<usize> = HashSet::new();
    let mut have: HashSet<Key> = HashSet::new();
    let mut edges: HashMap<(usize, usize, usize), bool> = HashMap::new();
    let mut blockers: Vec<Key> = vec![];
    let (looked, weighed) = (f.looked.get(), Cell::new(0));
    let work = || f.looked.get() - looked + weighed.get() / 16;
    let mut best: (Vec<usize>, Vec<Vec<Point>>) = (vec![0], vec![]);
    let mut best_cost = cost(s, e, corner);
    for _ in 0..budget.rounds {
        let n = nodes.len();
        let mut came: Vec<Option<(usize, usize)>> = vec![None; n];
        let mut g = vec![i64::MAX; n];
        let mut closed = vec![false; n];
        let mut heap: BinaryHeap<Reverse<Entry>> = BinaryHeap::new();
        g[0] = 0;
        closed[0] = true;
        let mut found: Vec<Key> = vec![];
        let push = |heap: &mut BinaryHeap<_>, u: usize, gu: i64, closed: &[bool]| {
            weighed.set(weighed.get() + n);
            f.ix.use_up(n / 16);
            for v in 1..n {
                if closed[v] {
                    continue;
                }
                let gv = gu + cost(nodes[u], nodes[v], corner);
                let nv = corner_paths(nodes[u], nodes[v], corner).len();
                for var in 0..nv {
                    heap.push(Reverse((gv + cost(nodes[v], e, corner), gv, v, u, var)));
                }
            }
        };
        push(&mut heap, 0, 0, &closed);
        let mut pops = 0;
        let mut closest = (cost(s, e, corner), 0usize);
        while let Some(Reverse((_, gv, v, u, var))) = heap.pop() {
            pops += 1;
            if pops > budget.pops || work() >= budget.work || f.ix.spent() {
                break;
            }
            if closed[v] {
                continue;
            }
            #[cfg(test)]
            crate::count();
            let ok = *edges.entry((u, v, var)).or_insert_with(|| {
                let p = &corner_paths(nodes[u], nodes[v], corner)[var];
                path_clear(f, p, &mut found)
            });
            if !ok {
                continue;
            }
            closed[v] = true;
            g[v] = gv;
            came[v] = Some((u, var));
            let h = cost(nodes[v], e, corner);
            if h < closest.0 {
                closest = (h, v);
            }
            if v == 1 {
                break;
            }
            push(&mut heap, v, gv, &closed);
        }
        let trace = |end: usize| {
            let mut chain = vec![end];
            while let Some((u, _)) = came[*chain.last().unwrap_or(&0)] {
                chain.push(u);
            }
            chain.reverse();
            let legs = chain.windows(2).map(|w| corner_paths(nodes[w[0]], nodes[w[1]], corner)[came[w[1]].map_or(0, |c| c.1)].clone()).collect::<Vec<_>>();
            (chain, legs)
        };
        if closed[1] {
            let (_, legs) = trace(1);
            return (Found { path: join(&legs, s), reached: true, blockers: vec![] }, work(), !stretches.is_empty());
        }
        if closest.0 < best_cost {
            best_cost = closest.0;
            best = trace(closest.1);
        }
        // Learn the obstacles that blocked us and try again with their corners.
        let mut grew = false;
        for k in found {
            if !have.insert(k) {
                continue;
            }
            blockers.push(k);
            // The other chords of a stretch of arc would only add the same corners again.
            if f.stretch(k).is_some_and(|n| !stretches.insert(n)) {
                continue;
            }
            for &p in f.hull(k).iter() {
                if nodes.len() < MAX_NODES && !f.ix.spent() && f.clear(p, p) {
                    nodes.push(p);
                    grew = true;
                }
            }
        }
        if !grew || work() >= budget.work || f.ix.spent() {
            break;
        }
    }
    // Unreachable: as close as we got, then straight on until something is in the way.
    let mut path = join(&best.1, s);
    let last = *path.last().unwrap_or(&s);
    let tail = stop(f, last, e, corner, false);
    path.extend(tail.path.into_iter().skip(1));
    blockers.extend(tail.blockers);
    (Found { path: dedup(path), reached: false, blockers }, work(), !stretches.is_empty())
}

fn join(legs: &[Vec<Point>], s: Point) -> Vec<Point> {
    let mut out = vec![s];
    for l in legs {
        out.extend(l.iter().skip(1));
    }
    dedup(out)
}

/// Drop repeated points and straight-through corners.
pub fn dedup(mut p: Vec<Point>) -> Vec<Point> {
    p.dedup();
    let mut out: Vec<Point> = Vec::with_capacity(p.len());
    for q in p {
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            if (b - a).cross(q - b) == 0 && (b - a).dot(q - b) > 0 {
                out.pop();
            } else {
                break;
            }
        }
        out.push(q);
    }
    out
}

/// Straight towards `e` in the corner mode, stopping just short of the first obstacle.
/// `flip` picks the other corner of a two-segment path.
pub(crate) fn stop(f: &Field, s: Point, e: Point, corner: Corner, flip: bool) -> Found {
    let paths = corner_paths(s, e, corner);
    let p = &paths[usize::from(flip).min(paths.len() - 1)];
    let mut out = vec![s];
    let mut blockers = vec![];
    for w in p.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        let h = f.hits(a, b);
        if h.is_empty() {
            out.push(b);
            continue;
        }
        if !f.clear_of(&h, a, a) {
            blockers = h;
            break;
        }
        // Longest clear prefix along the segment, in whole steps so 45 degree lines stay exact.
        let d = b - a;
        let exact = d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs();
        let n: i64 = if exact { d.x.abs().max(d.y.abs()) } else { 1 << 20 };
        let at = |k: i64| {
            if exact {
                a + pt(d.x.signum() * k, d.y.signum() * k)
            } else {
                a + pt((d.x as f64 * k as f64 / n as f64).round() as Coord, (d.y as f64 * k as f64 / n as f64).round() as Coord)
            }
        };
        let (mut lo, mut hi) = (0i64, n);
        while hi - lo > 1 {
            let m = (lo + hi) / 2;
            if f.clear_of(&h, a, at(m)) { lo = m } else { hi = m }
        }
        out.push(at(lo));
        return Found { path: dedup(out), reached: false, blockers: h };
    }
    let reached = blockers.is_empty() && out.last() == Some(&e);
    Found { path: dedup(out), reached, blockers }
}

/// Walk around from `a` to `b` with as few corners as the obstacles allow; with `flip`, the
/// other posture of a one-bend path (bend at the start instead of the end) when it is clear.
pub(crate) fn walk(f: &Field, a: Point, b: Point, corner: Corner, flip: bool) -> Found {
    walk_with(f, a, b, corner, flip, HEAD).0
}

/// [`walk`] within a budget, and the work it took.
pub(crate) fn walk_with(f: &Field, a: Point, b: Point, corner: Corner, flip: bool, budget: Budget) -> (Found, usize) {
    let cs = corner_paths(a, b, corner);
    if flip && cs.len() == 2 && path_clear(f, &cs[1], &mut vec![]) {
        return (Found { path: dedup(cs[1].clone()), reached: true, blockers: vec![] }, 1);
    }
    let (mut r, used) = walkaround_counted(f, a, b, corner, budget);
    r.path = gloss(f, &r.path, corner);
    (r, used)
}

/// The path with as few corners as the obstacles allow (ends kept).
pub(crate) fn gloss(f: &Field, p: &[Point], corner: Corner) -> Vec<Point> {
    if p.len() <= 2 {
        return p.to_vec();
    }
    let mut out = vec![p[0]];
    let mut i = 0;
    let mut junk = vec![];
    while i + 1 < p.len() {
        let mut j = p.len() - 1;
        loop {
            // Out of time, it stays as it is.
            if j == i + 1 || f.ix.spent() {
                j = i + 1;
                out.push(p[j]);
                break;
            }
            // Prefer the posture the path already has (a flipped bend stays flipped).
            let mut cs = corner_paths(p[i], p[j], corner);
            cs.sort_by_key(|c| c.len() == 3 && !p[i + 1..j].contains(&c[1]));
            if let Some(c) = cs.into_iter().find(|c| path_clear(f, c, &mut junk)) {
                out.extend(c.into_iter().skip(1));
                break;
            }
            j -= 1;
        }
        i = j;
    }
    dedup(out)
}

/// A piece of routed copper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Piece {
    Line(Point, Point),
    Arc(Arc),
}

/// Round the corners of a path with arcs where they fit, at `least` that radius, and stay clear.
pub(crate) fn fillet(f: &Field, p: &[Point], radius: Coord, least: Coord, keep: &[Point]) -> Vec<Piece> {
    let mut out = vec![];
    let mut from = p[0];
    // No arc fits a corner: keep it, or the track would cut across it unchecked.
    let sharp = |out: &mut Vec<Piece>, from: &mut Point, c: Point| {
        if *from != c {
            out.push(Piece::Line(*from, c));
        }
        *from = c;
    };
    for i in 1..p.len().saturating_sub(1) {
        let (a, c, b) = (p[i - 1], p[i], p[i + 1]);
        let unit = |v: Point| {
            let l = v.length();
            (v.x as f64 / l, v.y as f64 / l)
        };
        let (d1, d2) = (unit(c - a), unit(b - c));
        let cross = d1.0 * d2.1 - d1.1 * d2.0;
        let turn = (d1.0 * d2.0 + d1.1 * d2.1).clamp(-1.0, 1.0).acos();
        let half = (turn / 2.0).tan();
        let room = (c.distance(a).min(c.distance(b)) / 2.0).min(c.distance(from));
        let mut t = radius as f64 * half;
        if !(1e-3..=3.0).contains(&turn) || t < 1.0 || keep.contains(&c) {
            sharp(&mut out, &mut from, c);
            continue;
        }
        t = t.min(room);
        let r = t / half;
        let t1 = pt((c.x as f64 - d1.0 * t).round() as Coord, (c.y as f64 - d1.1 * t).round() as Coord);
        let t2 = pt((c.x as f64 + d2.0 * t).round() as Coord, (c.y as f64 + d2.1 * t).round() as Coord);
        let n = if cross > 0.0 { (-d1.1, d1.0) } else { (d1.1, -d1.0) };
        let centre = pt((t1.x as f64 + n.0 * r).round() as Coord, (t1.y as f64 + n.1 * r).round() as Coord);
        let start = ((t1.y - centre.y) as f64).atan2((t1.x - centre.x) as f64).to_degrees();
        let sweep = turn.to_degrees() * cross.signum();
        let arc = Arc { centre, radius: r.round() as Coord, start, sweep };
        let pts = arc.flatten(1000);
        let mut junk = vec![];
        if r < least as f64 || !path_clear(f, &pts, &mut junk) || !f.clear(from, t1) {
            sharp(&mut out, &mut from, c);
            continue;
        }
        if from != t1 {
            out.push(Piece::Line(from, t1));
        }
        out.push(Piece::Arc(arc));
        from = t2;
    }
    let last = *p.last().unwrap_or(&from);
    if from != last {
        out.push(Piece::Line(from, last));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Index, Ob};
    use coppercraft_geom::mm;
    use coppercraft_model::Id;
    use coppercraft_model::pcb::{self, Board, Layer, Net, NetId};
    use coppercraft_model::rules::{ObjectKind, RuleSet};

    fn p(x: f64, y: f64) -> Point {
        pt(mm(x), mm(y))
    }

    fn wall(board: &mut Board, id: u64, a: Point, b: Point) {
        board.items.push(pcb::Item { id: Id(id), origin: None, net: Some(NetId(1)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a, b, width: mm(0.6) } }.into());
    }

    fn run(board: &Board, budget: Budget) -> (Found, usize) {
        let ix = Index::new(board);
        let info = ix.world.info(board, ObjectKind::Track, Some(NetId(0)), Some(0), None);
        let none = |_: &Ob| false;
        let f = Field::new(&ix, 0, mm(0.25), &info, Some(NetId(0)), &none, &[]);
        walkaround_counted(&f, p(5.0, 10.0), p(25.0, 10.0), Corner::D45, budget)
    }

    #[test]
    fn a_round_with_no_work_keeps_the_best_path_before_it() {
        let mut board = Board { nets: ["A", "B"].iter().map(|n| Net { name: (*n).into() }).collect(), rules: RuleSet::starter().rules, ..Default::default() };
        wall(&mut board, 1, p(12.0, 6.0), p(12.0, 14.0));
        wall(&mut board, 2, p(13.0, 12.0), p(36.0, 12.0));
        wall(&mut board, 3, p(13.0, 8.0), p(36.0, 8.0));
        let (first, work) = run(&board, Budget { rounds: 2, pops: 60_000, work: usize::MAX });
        let went_round = |f: &Found| f.path.iter().any(|q| q.y > mm(11.0) || q.y < mm(9.0));
        assert!(!first.reached && went_round(&first), "{:?}", first.path);
        let (second, _) = run(&board, Budget { rounds: 8, pops: 60_000, work: work + 1 });
        assert!(went_round(&second), "the starved third round lost the path found before it: {:?}", second.path);
    }
}
