//! The obstacles of a board in an R-tree per copper layer, and a `Field`: the obstacles as one
//! track (a width, a net, a rule identity) sees them, with exact DRC distances and octagon hulls.

use coppercraft_drc::world::{Keep, Shape, World, nearer};
use coppercraft_drc::{Info, ItemRef};
use coppercraft_geom::{Coord, Point, Rect, convex_hull, pt};
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::rules::{Clearances, ObjectInfo, ObjectKind, RuleKind, of_kind};
use crate::PairGap;
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

type Entry = GeomWithData<Rectangle<[i64; 2]>, usize>;

/// What can be pushed aside: a free straight track or a free via (by board item index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mov {
    Track,
    Via,
}

/// One obstacle on one layer (`None`: every layer, for the board edge).
#[derive(Debug, Clone)]
pub(crate) struct Ob {
    pub layer: Option<usize>,
    pub shape: Shape,
    /// Index into the world's infos; `None` for the board edge.
    pub info: Option<usize>,
    pub net: Option<NetId>,
    pub key: Option<ItemRef>,
    /// Board item index of a free item.
    pub src: Option<usize>,
    pub movable: Option<Mov>,
    /// Set for a keepout or a board cutout region, whose `info` is None.
    pub zone: Option<Keep>,
    /// The kinds of object a keepout takes; none for all.
    pub only: Option<Vec<pcb::KeptOut>>,
}

impl Ob {
    /// The world's info the rules ask about: the copper's, or that of a line on the KeepOut layer.
    fn rule_info(&self) -> Option<usize> {
        self.info.or(match self.zone {
            Some(Keep::Line(info)) => Some(info),
            _ => None,
        })
    }
}

/// Copper our own router adds or moves, which other tracks must keep clear of.
#[derive(Debug, Clone)]
pub(crate) struct Wall {
    pub layer: Option<usize>,
    pub shape: Shape,
    pub info: Info,
    pub net: Option<NetId>,
}

pub(crate) struct Index {
    pub world: World,
    pub obs: Vec<Ob>,
    trees: Vec<RTree<Entry>>,
    /// The largest clearance any rule asks, to widen searches.
    pub max_gap: Coord,
    /// The stretch of arc each chord of one belongs to, and the corners of the octagon round each.
    arc_of: HashMap<usize, usize>,
    stretches: Vec<Vec<Point>>,
    /// The convex hull of each stretch's chord ends: closer than the octagon, but more corners.
    pub(crate) close: Vec<Vec<Point>>,
    /// Obstacles looked at so far, and how many may be before the searches give up.
    pub used: Cell<usize>,
    limit: Cell<usize>,
    gaps: RefCell<Gaps>,
}

/// The clearances asked for so far. Working one out reads every Clearance rule, and one move asks
/// for the same few thousands of times.
#[derive(Default)]
struct Gaps {
    /// Objects the rules cannot tell apart share a number.
    alike: HashMap<Info, usize>,
    /// The number of each of the world's infos seen so far.
    of: Vec<Option<usize>>,
    /// By the number of the one and of the other plus one; 0 is the board edge.
    known: Vec<Vec<Option<Coord>>>,
}

/// The place `i` of a list that grows to hold it.
fn place<T: Default + Clone>(list: &mut Vec<T>, i: usize) -> &mut T {
    if list.len() <= i {
        list.resize(i + 1, T::default());
    }
    &mut list[i]
}

impl Gaps {
    fn number(&mut self, info: &Info) -> usize {
        if let Some(n) = self.alike.get(info) {
            return *n;
        }
        let n = self.alike.len();
        self.alike.insert(info.clone(), n);
        n
    }
}

/// What working out one clearance counts for in [`Index::used`], against looking at an obstacle.
const ASKED: usize = 16;

fn aabb(r: Rect) -> AABB<[i64; 2]> {
    AABB::from_corners([r.min.x, r.min.y], [r.max.x, r.max.y])
}

#[cfg(test)]
thread_local! {
    /// How many indexes this thread has built, for tests of work done once.
    pub(crate) static BUILT: Cell<usize> = const { Cell::new(0) };
}

impl Index {
    pub fn new(board: &Board) -> Index {
        #[cfg(test)]
        BUILT.set(BUILT.get() + 1);
        let world = World::new(board);
        let ids: HashMap<coppercraft_model::Id, usize> = board.items.iter().enumerate().map(|(i, it)| (it.id, i)).collect();
        let locked = board.locked_ids();
        let mut obs = vec![];
        for o in &world.objs {
            if world.infos[o.info].kind() == ObjectKind::Polygon {
                // Pours are refilled after routing, as in other tools.
                continue;
            }
            let src = match &o.key {
                ItemRef::Item(id) => ids.get(id).copied(),
                _ => None,
            };
            let movable = src.and_then(|i| match &board.items[i].kind {
                _ if locked.contains(&board.items[i].id) => None,
                pcb::Kind::Track { .. } => Some(Mov::Track),
                pcb::Kind::Via(_) => Some(Mov::Via),
                _ => None,
            });
            obs.push(Ob { layer: Some(o.layer), shape: o.shape.clone(), info: Some(o.info), net: o.net, key: Some(o.key.clone()), src, movable, zone: None, only: None });
        }
        for &(a, b) in &world.edges {
            obs.push(Ob { layer: None, shape: Shape::capsule(a, b, 0), info: None, net: None, key: None, src: None, movable: None, zone: None, only: None });
        }
        for k in &world.keepouts {
            for &l in &k.layers {
                obs.push(Ob { layer: Some(l), shape: k.shape.clone(), info: None, net: k.net, key: Some(k.key.clone()), src: None, movable: None, zone: Some(k.keep), only: k.only.clone() });
            }
        }
        let n = world.layers.len();
        let trees = (0..n)
            .map(|l| RTree::bulk_load(obs.iter().enumerate().filter(|(_, o)| o.layer.is_none_or(|x| x == l)).map(|(i, o)| GeomWithData::new(Rectangle::from_corners([o.shape.bbox.min.x, o.shape.bbox.min.y], [o.shape.bbox.max.x, o.shape.bbox.max.y]), i)).collect()))
            .collect();
        let outline = of_kind(&world.rules, &RuleKind::BoardOutlineClearance).into_iter().filter_map(|r| r.length("GAP")).map(|l| l.0);
        let max_gap = outline.fold(Clearances::of(&world.rules).reach(), i64::max);
        let (arc_of, stretches, close) = stretches(&obs, n);
        Index { world, obs, trees, max_gap, arc_of, stretches, close, used: Cell::new(0), limit: Cell::new(usize::MAX), gaps: RefCell::default() }
    }

    /// From here on the searches may look at `n` more obstacles in all; None is no limit. This is
    /// what the time of a mouse move goes to, and unlike the time it is the same on every run.
    pub fn allow(&self, n: Option<usize>) {
        self.limit.set(n.map_or(usize::MAX, |n| self.used.get() + n));
    }

    /// `f` with an allowance of its own, `n`, beside the one of the move: what comes of it, and how
    /// much it looked at.
    pub fn aside<T>(&self, n: usize, f: impl FnOnce() -> T) -> (T, usize) {
        let (used, limit) = (self.used.get(), self.limit.get());
        self.allow(Some(n));
        let out = f();
        let cost = self.used.get() - used;
        self.limit.set(limit.saturating_add(cost));
        (out, cost)
    }

    pub fn use_up(&self, n: usize) {
        self.used.set(self.used.get() + n);
    }

    /// Drop what was worked out before, which costs nothing to ask again: from here the searches get
    /// as far as they would have on a new index.
    pub fn forget(&self) {
        self.gaps.borrow_mut().known.clear();
    }

    /// The searches have looked at all they may.
    pub fn spent(&self) -> bool {
        self.used.get() >= self.limit.get()
    }

    /// The clearance between copper `a`, by its number, and board copper or the edge.
    fn gap(&self, a: (usize, &Info), i: usize) -> Coord {
        let Some(i) = self.obs[i].rule_info() else {
            return self.known_gap(a.0, 0, || self.world.edge_clearance(a.1));
        };
        let info = &self.world.infos[i];
        let n = {
            let mut g = self.gaps.borrow_mut();
            let n = place(&mut g.of, i).unwrap_or_else(|| g.number(info));
            g.of[i] = Some(n);
            n
        };
        self.known_gap(a.0, n + 1, || self.world.clearance(a.1, info))
    }

    fn known_gap(&self, a: usize, b: usize, ask: impl FnOnce() -> Coord) -> Coord {
        let mut g = self.gaps.borrow_mut();
        *place(place(&mut g.known, a), b).get_or_insert_with(|| {
            self.use_up(ASKED);
            ask()
        })
    }

    pub fn near(&self, layer: usize, r: Rect) -> impl Iterator<Item = usize> + '_ {
        self.trees[layer].locate_in_envelope_intersecting(&aabb(r)).map(|e| e.data)
    }
}

/// Which stretch each arc obstacle is of, then each stretch's octagon corners and its close hull.
type Stretches = (HashMap<usize, usize>, Vec<Vec<Point>>, Vec<Vec<Point>>);

/// An arc is many short chords. Corners taken from each would swamp the path search, so every run of
/// chords that turns up to 22.5 degrees gets one octagon to walk round.
fn stretches(obs: &[Ob], layers: usize) -> Stretches {
    const MAX_STEP: f64 = 20.0;
    // Half the octagon's 45 degrees: longer stretches lose narrow curved channels.
    const MAX_TURN: f64 = 23.0;
    let heading = |(a, b): (Point, Point)| ((b.y - a.y) as f64).atan2((b.x - a.x) as f64).to_degrees();
    let mut runs: Vec<Vec<usize>> = vec![];
    // The last one-segment obstacle of each layer (and of the board edge): its index, and how far its
    // run has turned and which it is, once it has one.
    let mut last: Vec<Option<(usize, f64, Option<usize>)>> = vec![None; layers + 1];
    for (i, o) in obs.iter().enumerate() {
        let &[(a, b)] = &o.shape.segs[..] else { continue };
        let slot = &mut last[o.layer.unwrap_or(layers)];
        let joins = slot.and_then(|(j, turned, run)| {
            let p = &obs[j];
            if p.shape.segs[0].1 != a || p.shape.r != o.shape.r || p.info != o.info || p.key != o.key {
                return None;
            }
            let turn = ((heading((a, b)) - heading(p.shape.segs[0]) + 540.0) % 360.0 - 180.0).abs();
            (turn > 0.01 && turn < MAX_STEP && turned + turn <= MAX_TURN).then_some((j, turned + turn, run))
        });
        *slot = Some(match joins {
            Some((j, turned, run)) => {
                let r = run.unwrap_or_else(|| {
                    runs.push(vec![j]);
                    runs.len() - 1
                });
                runs[r].push(i);
                (i, turned, Some(r))
            }
            None => (i, 0.0, None),
        });
    }
    let of = runs.iter().enumerate().flat_map(|(n, run)| run.iter().map(move |&i| (i, n))).collect();
    let ends = |run: &Vec<usize>| run.iter().flat_map(|&i| obs[i].shape.segs.iter().flat_map(|&(a, b)| [a, b])).collect::<Vec<_>>();
    let corners = runs.iter().map(|run| bounding_octagon(ends(run).into_iter())).collect();
    let close = runs.iter().map(|run| convex_hull(ends(run))).collect();
    (of, corners, close)
}

/// The corners of the smallest octagon with 45 degree sides that holds the points.
fn bounding_octagon(points: impl Iterator<Item = Point>) -> Vec<Point> {
    // The furthest the points reach east, north-east, north, and so on round.
    let mut far = [Coord::MIN; 8];
    for p in points {
        for (f, v) in far.iter_mut().zip([p.x, p.x + p.y, p.y, p.y - p.x, -p.x, -p.x - p.y, -p.y, p.x - p.y]) {
            *f = (*f).max(v);
        }
    }
    let [e, ne, n, nw, w, sw, s, se] = far;
    vec![pt(e, ne - e), pt(ne - n, n), pt(n - nw, n), pt(-w, nw - w), pt(-w, w - sw), pt(s - sw, -s), pt(se - s, -s), pt(e, e - se)]
}

/// Something in the way: a board obstacle or one of our walls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Ob(usize),
    Wall(usize),
}

/// How far a slanted track is looked up at once.
const STEP: Coord = 2_000_000;
/// Millimetres and mils differ by this much on the same drawing, in nanometres.
pub(crate) const ROUNDING: Coord = 10;

/// The obstacles as one track sees them.
pub(crate) struct Field<'a> {
    pub ix: &'a Index,
    pub layer: usize,
    pub width: Coord,
    pub info: &'a Info,
    pub net: Option<NetId>,
    /// Board obstacles to look through (moved originals, things to be shoved).
    pub skip: &'a dyn Fn(&Ob) -> bool,
    pub walls: &'a [Wall],
    /// Same-net copper to keep clear of anyway (a pair's other pads on its own nets).
    pub own: Option<&'a dyn Fn(&Ob) -> bool>,
    /// Pair rooms to keep between the two halves, from the push of a drag.
    pub pairs: &'a [PairGap],
    /// Obstacles measured so far: what the time of a search goes to.
    pub looked: Cell<usize>,
    /// How much under its gap copper may measure before it is too close.
    pub slack: Coord,
    /// What [`Gaps`] knows `info` as.
    number: usize,
    /// The same for each wall asked about so far.
    wall_numbers: RefCell<Vec<Option<usize>>>,
    hulls: RefCell<HashMap<Key, std::rc::Rc<Vec<Point>>>>,
    /// Whether the hulls round arcs are the close ones.
    close: Cell<bool>,
}

impl<'a> Field<'a> {
    pub fn new(ix: &'a Index, layer: usize, width: Coord, info: &'a Info, net: Option<NetId>, skip: &'a dyn Fn(&Ob) -> bool, walls: &'a [Wall]) -> Field<'a> {
        Field { ix, layer, width, info, net, skip, walls, own: None, pairs: &[], looked: Cell::new(0), slack: ROUNDING, number: ix.gaps.borrow_mut().number(info), wall_numbers: RefCell::default(), hulls: RefCell::default(), close: Cell::new(false) }
    }

    fn see(&self, o: &Ob) -> bool {
        // A keepout for some kinds of object only lets the others through.
        if !pcb::keeps_out(o.only.as_deref(), coppercraft_drc::kept_out(self.info)) {
            return false;
        }
        // A keepout on our net lets our copper in.
        if o.zone.is_some() && o.net.is_some() && o.net == self.net {
            return false;
        }
        // Same-net copper is ours to touch (net-less copper too when we have no net), the edge never is.
        if o.info.is_some() && o.net == self.net {
            return self.own.is_some_and(|f| f(o));
        }
        !(self.skip)(o) || self.own.is_some_and(|f| f(o))
    }

    /// The clearance to keep from a key, widened to a pair's room when the two are tracks or arcs of its halves.
    pub fn gap(&self, k: Key) -> Coord {
        // Copper may not touch a keepout (DRC flags within 1 nm).
        if matches!(k, Key::Ob(i) if self.ix.obs[i].info.is_none() && matches!(self.ix.obs[i].zone, Some(Keep::Out))) {
            return 2;
        }
        let gap = match k {
            Key::Ob(i) => self.ix.gap((self.number, self.info), i),
            Key::Wall(i) => {
                let info = &self.walls[i].info;
                let n = *place(&mut self.wall_numbers.borrow_mut(), i).get_or_insert_with(|| self.ix.gaps.borrow_mut().number(info));
                self.ix.known_gap(self.number, n + 1, || self.ix.world.clearance(self.info, info))
            }
        };
        if self.pairs.is_empty() {
            return gap;
        }
        let other = match k {
            Key::Ob(i) => self.ix.obs[i].info.map(|n| (&self.ix.world.infos[n], self.ix.obs[i].net)),
            Key::Wall(i) => Some((&self.walls[i].info, self.walls[i].net)),
        };
        // As in DRC, the gap of a pair is between its tracks and arcs, not its pads, vias or pours.
        let line = |i: &Info| matches!(i.kind, ObjectKind::Track | ObjectKind::Arc);
        let Some((Some(a), Some(b))) = other.filter(|(o, _)| line(self.info) && line(o)).map(|(_, net)| (self.net, net)) else { return gap };
        let layer = self.ix.world.layers.get(self.layer).copied();
        if a == b {
            return gap;
        }
        self.pairs.iter().find(|p| Some(p.layer) == layer && p.nets.contains(&a) && p.nets.contains(&b)).map_or(gap, |p| gap.max(p.gap))
    }

    /// The farthest the searches must look, widened for the pair rooms.
    fn reach(&self) -> Coord {
        self.pairs.iter().fold(self.ix.max_gap, |m, p| m.max(p.gap))
    }

    /// How far copper of this field has to stay from a board obstacle; None when it need not.
    pub fn wants(&self, i: usize) -> Option<Coord> {
        let o = &self.ix.obs[i];
        let gap = self.see(o).then(|| self.gap(Key::Ob(i)))?;
        (gap > 0 || !matches!(o.zone, Some(Keep::Line(_)))).then_some(gap)
    }

    /// The distance below which a key is too close: an imported position is rounded, so copper drawn
    /// exactly at the rule may measure a hair short (DRC allows for that too). Not for the board edge.
    fn least(&self, k: Key) -> f64 {
        let gap = self.gap(k);
        let copper = !matches!(k, Key::Ob(i) if self.ix.obs[i].info.is_none());
        (if copper && gap > self.slack { gap - self.slack } else { gap }) as f64
    }

    /// Whether `cap` is too close to a key.
    fn near_to(&self, cap: &Shape, k: Key) -> bool {
        // A rule with no gap to a line on the KeepOut layer lets copper cross it.
        let open = matches!(k, Key::Ob(i) if matches!(self.ix.obs[i].zone, Some(Keep::Line(_)))) && self.gap(k) <= 0;
        !open && nearer(cap, self.shape(k), self.least(k))
    }

    fn shape(&self, k: Key) -> &Shape {
        match k {
            Key::Ob(i) => &self.ix.obs[i].shape,
            Key::Wall(i) => &self.walls[i].shape,
        }
    }

    /// Everything a track from `a` to `b` would come too close to.
    pub fn hits(&self, a: Point, b: Point) -> Vec<Key> {
        let mut out = vec![];
        self.each_hit(a, b, self.width, |k| {
            out.push(k);
            false
        });
        out
    }

    /// The first thing found that a round spot at `p` would come too close to.
    pub fn first_hit(&self, p: Point) -> Option<Key> {
        let mut out = None;
        self.each_hit(p, p, self.width, |k| {
            out = Some(k);
            true
        });
        out
    }

    /// True when a track from `a` to `b` is clear.
    pub fn clear(&self, a: Point, b: Point) -> bool {
        self.clear_wide(a, b, 0)
    }

    /// [`Field::clear`] for a track wider by `more` on each side.
    pub fn clear_wide(&self, a: Point, b: Point, more: Coord) -> bool {
        let mut ok = true;
        self.each_hit(a, b, self.width + 2 * more, |_| {
            ok = false;
            true
        });
        ok
    }

    /// [`Field::clear`] for part of a track whose hits are known: only these can be in its way.
    pub fn clear_of(&self, hits: &[Key], a: Point, b: Point) -> bool {
        self.ix.use_up(hits.len());
        let cap = Shape::capsule(a, b, self.width);
        !hits.iter().any(|&k| self.near_to(&cap, k))
    }

    /// Calls `f` per hit; `f` returns true to stop.
    fn each_hit(&self, a: Point, b: Point, width: Coord, mut f: impl FnMut(Key) -> bool) {
        let cap = Shape::capsule(a, b, width);
        let around = |a, b| Rect::new(a, b).inflate(width / 2 + self.reach() + 2);
        let q = around(a, b);
        // A long slanted track is looked up in steps: the box around all of it holds half the board.
        let d = b - a;
        let steps = (d.x.abs().min(d.y.abs()) / STEP + 1).min(64);
        let at = |k: Coord| pt(a.x + d.x * k / steps, a.y + d.y * k / steps);
        let mut before: Option<Rect> = None;
        for k in 0..steps {
            let part = around(at(k), at(k + 1));
            for i in self.ix.near(self.layer, part) {
                let o = &self.ix.obs[i];
                self.ix.use_up(1);
                if before.is_some_and(|b| o.shape.bbox.intersects(&b)) || !self.see(o) {
                    continue;
                }
                self.looked.set(self.looked.get() + 1);
                #[cfg(test)]
                crate::count();
                let k = Key::Ob(i);
                if self.near_to(&cap, k) && f(k) {
                    return;
                }
            }
            before = Some(part);
        }
        for (i, w) in self.walls.iter().enumerate() {
            if w.layer.is_some_and(|l| l != self.layer) || (w.net.is_some() && w.net == self.net) || !w.shape.bbox.intersects(&q) {
                continue;
            }
            // It takes as long to measure as an obstacle of the board.
            self.ix.use_up(1);
            #[cfg(test)]
            crate::count();
            let k = Key::Wall(i);
            if self.near_to(&cap, k) && f(k) {
                return;
            }
        }
    }

    /// The stretch of arc a key is a chord of.
    pub fn stretch(&self, k: Key) -> Option<usize> {
        match k {
            Key::Ob(i) => self.ix.arc_of.get(&i).copied(),
            Key::Wall(_) => None,
        }
    }

    /// Take the hulls round arcs close to them, or as the plain octagons.
    pub fn set_close(&self, close: bool) {
        self.close.set(close);
        self.hulls.borrow_mut().clear();
    }

    /// The convex octagon hull our centreline must stay out of, around a key: for a chord of an
    /// arc, around its whole stretch.
    pub fn hull(&self, k: Key) -> std::rc::Rc<Vec<Point>> {
        if let Some(h) = self.hulls.borrow().get(&k) {
            return h.clone();
        }
        let s = self.shape(k);
        let r = (s.r + self.gap(k) as f64 + self.width as f64 / 2.0).ceil() as Coord + 2;
        let h = std::rc::Rc::new(match self.stretch(k) {
            Some(n) if self.close.get() => thin(octagon_hull(self.ix.close[n].iter().copied(), r), 8),
            Some(n) => octagon_hull(self.ix.stretches[n].iter().copied(), r),
            None => octagon_hull(s.segs.iter().flat_map(|&(a, b)| [a, b]), r),
        });
        self.hulls.borrow_mut().insert(k, h.clone());
        h
    }
}

/// Takes edges off a convex polygon until at most `n` corners are left: the two sides next to an
/// edge are run on until they meet, so the result still holds all of the polygon. Every corner is a
/// node of the path search. The edge that adds the least area goes first.
fn thin(mut h: Vec<Point>, n: usize) -> Vec<Point> {
    while h.len() > n {
        let len = h.len();
        let cut = (0..len)
            .filter_map(|i| {
                let [a, b, c, d] = [len - 1, 0, 1, 2].map(|k| h[(i + k) % len]);
                let (u, v) = (b - a, c - d);
                let den = u.cross(v);
                if den >= 0 {
                    return None;
                }
                let t = (c - b).cross(v) as f64 / den as f64;
                // Rounded away from the start of the side, so never into the polygon.
                let out = |from: Coord, d: Coord| from + (d as f64 * t).abs().ceil() as Coord * d.signum();
                let x = pt(out(b.x, u.x), out(b.y, u.y));
                Some(((x - b).cross(c - b).unsigned_abs(), i, x))
            })
            .min_by_key(|&(area, ..)| area);
        let Some((_, i, x)) = cut else { break };
        h[i] = x;
        h.remove((i + 1) % len);
    }
    convex_hull(h)
}

/// Convex hull of every point grown by an octagon whose sides are all at least `r` out.
pub(crate) fn octagon_hull(points: impl Iterator<Item = Point>, r: Coord) -> Vec<Point> {
    let k = (r as f64 * (std::f64::consts::SQRT_2 - 1.0)).ceil() as Coord + 1;
    let oct = [pt(r, -k), pt(r, k), pt(k, r), pt(-k, r), pt(-r, k), pt(-r, -k), pt(-k, -r), pt(k, -r)];
    let pts: Vec<Point> = points.flat_map(|p| oct.map(|o| p + o)).collect();
    convex_hull(pts)
}
