//! Leaves out what obstacles have under one another. Most of the points round tracks that lie side by
//! side are inside a neighbour, and a polygon operation pays for each of their crossings.
//!
//! A corner goes when it and the two next to it are in one convex piece of a larger obstacle: all that
//! changes is the triangle between them, which that piece covers. The largest obstacle over a point
//! never loses it, so all of them together cover what they did.

use crate::geo::{self, Bounds, Contour, Ip};

/// A convex piece of the obstacle of some rank.
pub struct Cover<'a> {
    pub rank: usize,
    pub at: Bounds,
    pub what: Piece<'a>,
}

pub enum Piece<'a> {
    /// All within so far of the line between two points,
    Line(Ip, Ip, f64),
    /// or of a convex ring.
    Ring(&'a [Ip], f64),
    /// The box itself.
    Box,
}

/// The covers, from the largest obstacle down, by the square of a part of the board that they reach
/// into. What is outside the part counts to its outermost squares.
pub struct Covers<'a> {
    all: Vec<Cover<'a>>,
    near: Bounds,
    n: usize,
    squares: Vec<Vec<u32>>,
}

impl<'a> Covers<'a> {
    pub fn of(all: Vec<Cover<'a>>, near: Bounds) -> Covers<'a> {
        let n = ((all.len() as f64).sqrt() as usize).clamp(1, 32);
        let mut c = Covers { all, near, n, squares: vec![vec![]; n * n] };
        for k in 0..c.all.len() {
            for s in c.squares(&c.all[k].at) {
                c.squares[s].push(k as u32);
            }
        }
        c
    }

    fn squares(&self, at: &Bounds) -> impl Iterator<Item = usize> + use<> {
        let (n, near) = (self.n, self.near);
        let index = |v: i64, lo: i64, hi: i64| ((v.clamp(lo, hi) - lo) * n as i64 / (hi - lo).max(1)).min(n as i64 - 1) as usize;
        let (c0, c1) = (index(at.lo.x, near.lo.x, near.hi.x), index(at.hi.x, near.lo.x, near.hi.x));
        (index(at.lo.y, near.lo.y, near.hi.y)..=index(at.hi.y, near.lo.y, near.hi.y)).flat_map(move |r| (c0..=c1).map(move |c| r * n + c))
    }

    /// Those of a lower rank than `rank` that meet `at`, in order.
    fn over(&self, rank: usize, at: &Bounds) -> Vec<&Cover<'a>> {
        let mut found: Vec<u32> = vec![];
        for s in self.squares(at) {
            found.extend(self.squares[s].iter().copied().take_while(|k| self.all[*k as usize].rank < rank).filter(|k| self.all[*k as usize].at.meets(at)));
        }
        found.sort_unstable();
        found.dedup();
        found.into_iter().map(|k| &self.all[k as usize]).collect()
    }
}

impl Cover<'_> {
    fn has(&self, p: Ip) -> bool {
        self.at.has(p) && match &self.what {
            Piece::Box => true,
            Piece::Line(a, b, r) => geo::apart(*a, *b, p) <= *r,
            Piece::Ring(c, r) => {
                let next = |i: usize| c[(i + 1) % c.len()];
                (0..c.len()).all(|i| cross(c[i], next(i), p) >= 0) || (0..c.len()).any(|i| geo::apart(c[i], next(i), p) <= *r)
            }
        }
    }
}

fn cross(a: Ip, b: Ip, p: Ip) -> i128 {
    i128::from(b.x - a.x) * i128::from(p.y - a.y) - i128::from(b.y - a.y) * i128::from(p.x - a.x)
}

/// What is left of the ring `c`, of the obstacle of rank `rank`, under `covers`. `convex` says that it
/// turns left all the way, and `alone` that no other ring belongs to its obstacle.
pub fn trim(mut c: Contour, rank: usize, convex: bool, alone: bool, covers: &Covers) -> Contour {
    let at = geo::bounds(&c);
    let mut under: Vec<bool> = vec![];
    for cover in covers.over(rank, &at) {
        under.clear();
        under.extend(c.iter().map(|p| cover.has(*p)));
        let hidden = under.iter().filter(|u| **u).count();
        if hidden == c.len() {
            return vec![];
        }
        // Only what has both its neighbours under it too can go.
        if hidden < 3 {
            continue;
        }
        let mut again = true;
        while again && c.len() > 3 {
            again = false;
            let n = c.len();
            let mut gone = vec![false; n];
            let mut last = n - 1;
            for i in 0..n {
                let next = (i + 1) % n;
                if under[last] && under[i] && under[next] && !gone[next] && last != next && may_go(&c, &gone, (last, i, next), convex, alone) {
                    gone[i] = true;
                    again = true;
                } else {
                    last = i;
                }
            }
            if again {
                let mut k = 0;
                c.retain(|_| { k += 1; !gone[k - 1] });
                k = 0;
                under.retain(|_| { k += 1; !gone[k - 1] });
            }
        }
        if c.len() < 3 {
            return vec![];
        }
    }
    c
}

/// Whether the ring winds round nothing less than no times without its corner `i`.
fn may_go(c: &[Ip], gone: &[bool], (last, i, next): (usize, usize, usize), convex: bool, alone: bool) -> bool {
    let (u, v, w) = (c[last], c[i], c[next]);
    // Without a corner to the right the ring only covers more.
    if convex || cross(u, v, w) <= 0 {
        return true;
    }
    if !alone {
        return false;
    }
    // Without one to the left it winds round the triangle once less, which is more than nothing if none
    // of its other edges come in there.
    let at = geo::bounds(&[u, v, w]);
    let n = c.len();
    let mut a = next;
    let mut b = next;
    loop {
        b = (b + 1) % n;
        if gone[b] {
            continue;
        }
        let (p, q) = (c[a], c[b]);
        if at.meets(&geo::bounds(&[p, q])) {
            let out = |s: Ip, t: Ip, open: bool| { let (x, y) = (cross(s, t, p), cross(s, t, q)); x <= 0 && y <= 0 && (open || x != 0 || y != 0) };
            if !(out(u, v, false) || out(v, w, false) || out(w, u, true)) {
                return false;
            }
        }
        a = b;
        if b == last {
            return true;
        }
    }
}
