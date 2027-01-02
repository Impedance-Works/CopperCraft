//! The least gap the rules ask between the two tracks of a pair, measured as DRC measures it: only
//! where they run side by side. Where they come together at an angle the clearance is enough.

use crate::index::{Ob, Wall};
use crate::pair::checked_gap;
use crate::search::Piece;
use crate::{InteractiveRoute, Moved, Pushed};
use coppercraft_drc::world::{SLACK, Shape};
use coppercraft_drc::side_by_side;
use coppercraft_geom::{Coord, Point, Rect, pt};
use coppercraft_model::pcb::{self, Board, NetId};
use std::cell::RefCell;
use std::collections::HashMap;

/// A straight piece of a track.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Line {
    a: Point,
    b: Point,
    width: Coord,
}

pub(crate) fn of_path(path: &[Point], width: Coord) -> Vec<Line> {
    path.windows(2).map(|w| Line { a: w[0], b: w[1], width }).collect()
}

/// The straight pieces of a track. Its arcs are concentric with the other track's.
pub(crate) fn of_pieces(list: &[Piece], width: Coord) -> Vec<Line> {
    list.iter().filter_map(|p| if let Piece::Line(a, b) = p { Some(Line { a: *a, b: *b, width }) } else { None }).collect()
}

/// The free tracks of `net` on a layer among `items`.
pub(crate) fn of_items<'a>(items: impl Iterator<Item = &'a pcb::Item>, net: NetId, on: pcb::Layer) -> Vec<Line> {
    items.filter(|i| i.net == Some(net)).filter_map(|i| match i.kind {
        pcb::Kind::Track { layer, a, b, width } if layer == on => Some(Line { a, b, width }),
        _ => None,
    }).collect()
}

/// The nearest point to `p` exactly on a level, upright or 45 degree piece.
fn on_grid(p: Point, a: Point, b: Point) -> Option<Point> {
    let d = b - a;
    let by = crate::shove::closest(p, a, b) - a;
    let along = by.x.abs().max(by.y.abs());
    (d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs()).then(|| a + pt(d.x.signum() * along, d.y.signum() * along))
}

/// The gap between two pieces where they run side by side. DRC looks along each of the two.
fn gap(p: &Line, q: &Line) -> Option<f64> {
    let ([a, b], half) = ([p, q].map(|l| (l.a, l.b, l.a.distance(l.b))), (p.width + q.width) as f64 / 2.0);
    let off = [side_by_side(a, b), side_by_side(b, a)].into_iter().flatten().map(|s| s.0).reduce(f64::min)?;
    Some(off - half)
}

/// The smallest gap between two tracks where they run side by side.
pub(crate) fn smallest(a: &[Line], b: &[Line]) -> Option<f64> {
    a.iter().flat_map(|p| b.iter().filter_map(|q| gap(p, q))).reduce(f64::min)
}

/// Nowhere do the two run side by side nearer than `least`.
pub(crate) fn holds(a: &[Line], b: &[Line], least: Coord) -> bool {
    no_nearer(a, b, least, SLACK)
}

/// [`holds`], with `slack` less at most.
fn no_nearer(a: &[Line], b: &[Line], least: Coord, slack: f64) -> bool {
    least <= 0 || a.iter().all(|p| b.iter().all(|q| gap(p, q).is_none_or(|g| least as f64 - g <= slack)))
}

/// What counting in floating point may lose of a whole nanometre.
const EXACT: f64 = 0.01;

/// The other net of a net's pair and the gap to keep from it, by net and layer.
pub(crate) type Mates = RefCell<HashMap<(NetId, usize), Option<(NetId, Coord)>>>;

/// A track being pushed, whose net is in a pair.
pub(crate) struct Mate {
    pub net: NetId,
    layer: usize,
    least: Coord,
    /// How much less DRC lets pass. None of that for a pair nearer than its rule: push by push it
    /// would come nearer and nearer.
    slack: f64,
}

impl Mate {
    /// Nowhere do the two tracks `a` and `b` run side by side nearer than they may.
    fn holds(&self, a: &[Line], b: &[Line]) -> bool {
        no_nearer(a, b, self.least, self.slack)
    }

    /// The way `clear` finds round `walls`, further off where it would run too near beside the
    /// other track.
    pub fn apart(&self, walls: &[Wall], [width, clearance]: [Coord; 2], clear: impl Fn(&[Wall]) -> Option<Vec<Point>>) -> Option<Vec<Point>> {
        let (mut path, mut wide) = (clear(walls)?, walls.to_vec());
        let more = (self.least - clearance).max(0) as f64;
        for _ in 0..3 {
            let mine = of_path(&path, width);
            // Against the copper itself: the walls made wider before are still that near.
            let near = |w: &Wall| {
                let beside = |&(a, b): &(Point, Point)| !self.holds(&mine, &[Line { a, b, width: (2.0 * w.shape.r).round() as Coord }]);
                w.net == Some(self.net) && w.layer == Some(self.layer) && w.shape.segs.iter().any(beside)
            };
            let mut found = false;
            for (w, to) in walls.iter().zip(&mut wide).filter(|(w, _)| near(w)) {
                found = true;
                to.shape = Shape::capsule(w.shape.segs[0].0, w.shape.segs[0].1, (2.0 * (w.shape.r + more)).round() as Coord);
            }
            if !found {
                break;
            }
            path = clear(&wide)?;
        }
        Some(path)
    }
}

impl InteractiveRoute {
    /// The pair of a track being pushed, unless its other track is the one being routed.
    pub(crate) fn mate(&self, net: Option<NetId>, layer: usize) -> Option<Mate> {
        let net = net?;
        let find = || checked_gap(&self.ix.world, &self.board, net, layer);
        let (mate, least) = self.mates.borrow_mut().entry((net, layer)).or_insert_with(find).as_ref().copied()?;
        (Some(mate) != self.net).then_some(Mate { net: mate, layer, least, slack: SLACK })
    }

    /// `mate`, with the gap that the line `pts` has from it on the board where that is less than the
    /// rule asks: no push may make it smaller, but none has to mend it.
    pub(crate) fn had(&self, mate: Mate, pts: &[Point], width: Coord) -> Mate {
        let mine = of_path(pts, width);
        let other: Vec<Line> = self.tracks_near(&mate, &mine, |_| true).into_iter().map(|t| t.1).collect();
        match smallest(&mine, &other).map(|was| (was + EXACT) as Coord) {
            Some(was) if was < mate.least => Mate { least: was, slack: EXACT, ..mate },
            _ => mate,
        }
    }

    /// Free tracks of the other net, not pushed so far, that `path` runs too near beside.
    pub(crate) fn mates_hit(&self, mate: &Mate, path: &[Point], width: Coord, done: &Pushed) -> Vec<usize> {
        let path = of_path(path, width);
        self.beside(mate, &path, done).into_iter().filter(|(_, l)| !mate.holds(&path, &[*l])).map(|(i, _)| i).collect()
    }

    /// `pts` with a corner on each side of where the other track was pushed, so that this one is
    /// led round there only and the two stay together. None when the other was not pushed.
    pub(crate) fn split_beside(&self, mate: &Mate, pts: &[Point], width: Coord, done: &Pushed) -> Option<Vec<Point>> {
        let of_mate = |(items, m): &(Vec<usize>, Moved)| match m {
            Moved::Line { layer, width, path, .. } if self.ix.world.layer_pos(*layer) == Some(mate.layer) => {
                let &i = items.first().filter(|&&i| self.board.items[i].net == Some(mate.net))?;
                Some((self.line(i).1, path.clone(), *width))
            }
            _ => None,
        };
        let (old, new, other) = done.list.iter().rev().chain(self.moved.list.iter().rev()).find_map(of_mate)?;
        let changed = |p: &Point| !old.contains(p);
        let (first, last) = (new.iter().position(changed)?, new.iter().rposition(changed)?);
        // On the inside of its turn this track bends sooner than the other.
        let sooner = (width + other) / 2 + mate.least;
        let mut out = pts.to_vec();
        for (at, from) in [(first, first.checked_sub(1)), (last, Some(last + 1))] {
            let Some(&to) = from.and_then(|i| new.get(i)) else { continue };
            let by = (sooner as f64 / new[at].distance(to)).min(1.0);
            let p = new[at] + pt(((to.x - new[at].x) as f64 * by).round() as Coord, ((to.y - new[at].y) as f64 * by).round() as Coord);
            let near = out.windows(2).enumerate().filter_map(|(i, w)| Some((i + 1, on_grid(p, w[0], w[1])?)));
            if let Some((i, q)) = near.min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))) {
                out.insert(i, q);
            }
        }
        Some(out)
    }

    /// Walls that keep the gap round the ends of the other track's lines, which stay where they are
    /// when it is pushed in its turn. Only those that `path` has the gap from now.
    pub(crate) fn ends_kept(&self, mate: &Mate, path: &[Point], width: Coord, info: &coppercraft_drc::Info, done: &Pushed) -> Vec<Wall> {
        let path = of_path(path, width);
        let (mut seen, mut out) = (vec![], vec![]);
        for (i, l) in self.beside(mate, &path, done) {
            if seen.contains(&i) {
                continue;
            }
            let (items, pts) = self.line(i);
            seen.extend(items);
            let Some(other) = self.info_of(i) else { continue };
            let more = (mate.least - self.ix.world.clearance(info, &other)).max(0);
            for &p in pts.first().into_iter().chain(pts.last()) {
                let shape = Shape::capsule(p, p, l.width + 2 * more);
                let now = path.iter().map(|q| p.distance(crate::shove::closest(p, q.a, q.b))).fold(f64::MAX, f64::min);
                if more > 0 && now - (width + l.width) as f64 / 2.0 >= mate.least as f64 - SLACK {
                    out.push(Wall { layer: Some(mate.layer), shape, info: other.clone(), net: Some(mate.net) });
                }
            }
        }
        out
    }

    /// The free tracks of the other net round `path` that stand where the board has them.
    fn beside(&self, mate: &Mate, path: &[Line], done: &Pushed) -> Vec<(usize, Line)> {
        self.tracks_near(mate, path, |s| !done.items.contains(&s) && !self.moved.items.contains(&s))
    }

    /// The free tracks of the other net round `path` on the board, of those that `want` takes.
    fn tracks_near(&self, mate: &Mate, path: &[Line], want: impl Fn(usize) -> bool) -> Vec<(usize, Line)> {
        let ends = path.iter().flat_map(|l| [l.a, l.b]);
        let Some(r) = ends.map(|p| Rect::new(p, p)).reduce(|a, b| Rect::new(pt(a.min.x.min(b.min.x), a.min.y.min(b.min.y)), pt(a.max.x.max(b.max.x), a.max.y.max(b.max.y)))) else { return vec![] };
        let far = pt(mate.least, mate.least) * 2;
        let free = |o: &Ob| o.src.filter(|&s| o.net == Some(mate.net) && want(s));
        let mut out: Vec<usize> = self.ix.near(mate.layer, Rect::new(r.min - far, r.max + far)).filter_map(|i| free(&self.ix.obs[i])).collect();
        out.sort_unstable();
        out.dedup();
        out.into_iter().filter_map(|s| match self.board.items[s].kind {
            pcb::Kind::Track { a, b, width, .. } => Some((s, Line { a, b, width })),
            _ => None,
        }).collect()
    }

    /// The first track pushed in `done` that now runs nearer beside the other of its pair than both
    /// the rule asks and it did before.
    pub(crate) fn squeezed(&self, done: &Pushed, from: usize) -> Option<usize> {
        done.list[from..].iter().find_map(|(items, m)| {
            let Moved::Line { layer, width, path, .. } = m else { return None };
            let first = *items.first()?;
            let mate = self.mate(self.board.items[first].net, self.ix.world.layer_pos(*layer)?)?;
            let now = of_path(path, *width);
            let mut other: Vec<Line> = self.beside(&mate, &now, done).into_iter().map(|b| b.1).collect();
            let moved = done.list.iter().chain(&self.moved.list).filter(|(i, _)| i.first().is_some_and(|&i| self.board.items[i].net == Some(mate.net)));
            other.extend(moved.flat_map(|(_, m)| match m {
                Moved::Line { layer: l, width, path, .. } if l == layer => of_path(path, *width),
                _ => vec![],
            }));
            if mate.holds(&now, &other) {
                return None;
            }
            (!self.had(mate, &self.line(first).1, *width).holds(&now, &other)).then_some(first)
        })
    }
}

/// The gap DRC asks between the two tracks of `net`'s pair on layer `l`; 0 when it asks for none.
pub(crate) fn asked(w: &coppercraft_drc::world::World, board: &Board, net: NetId, l: usize) -> Coord {
    checked_gap(w, board, net, l).map_or(0, |g| g.1)
}
