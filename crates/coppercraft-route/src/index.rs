//! The obstacles of a board in an R-tree per copper layer, and a `Field`: the obstacles as one
//! track (a width, a net, a rule identity) sees them, with exact DRC distances and octagon hulls.

use coppercraft_drc::world::{Keep, Shape, World, distance};
use coppercraft_drc::{Info, ItemRef};
use coppercraft_geom::{Coord, Point, Rect, convex_hull, pt};
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::rules::{Clearances, ObjectInfo, ObjectKind, RuleKind, of_kind};
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};
use std::cell::RefCell;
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
}

fn aabb(r: Rect) -> AABB<[i64; 2]> {
    AABB::from_corners([r.min.x, r.min.y], [r.max.x, r.max.y])
}

impl Index {
    pub fn new(board: &Board) -> Index {
        let world = World::new(board);
        let ids: HashMap<coppercraft_model::Id, usize> = board.items.iter().enumerate().map(|(i, it)| (it.id, i)).collect();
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
                pcb::Kind::Track { .. } => Some(Mov::Track),
                pcb::Kind::Via(_) => Some(Mov::Via),
                _ => None,
            });
            obs.push(Ob { layer: Some(o.layer), shape: o.shape.clone(), info: Some(o.info), net: o.net, key: Some(o.key.clone()), src, movable, zone: None });
        }
        for &(a, b) in &world.edges {
            obs.push(Ob { layer: None, shape: Shape::capsule(a, b, 0), info: None, net: None, key: None, src: None, movable: None, zone: None });
        }
        for k in &world.keepouts {
            for &l in &k.layers {
                obs.push(Ob { layer: Some(l), shape: k.shape.clone(), info: None, net: k.net, key: Some(k.key.clone()), src: None, movable: None, zone: Some(k.keep) });
            }
        }
        let n = world.layers.len();
        let trees = (0..n)
            .map(|l| RTree::bulk_load(obs.iter().enumerate().filter(|(_, o)| o.layer.is_none_or(|x| x == l)).map(|(i, o)| GeomWithData::new(Rectangle::from_corners([o.shape.bbox.min.x, o.shape.bbox.min.y], [o.shape.bbox.max.x, o.shape.bbox.max.y]), i)).collect()))
            .collect();
        let outline = of_kind(&world.rules, &RuleKind::BoardOutlineClearance).into_iter().filter_map(|r| r.length("GAP")).map(|l| l.0);
        let max_gap = outline.fold(Clearances::of(&world.rules).reach(), i64::max);
        Index { world, obs, trees, max_gap }
    }

    pub fn near(&self, layer: usize, r: Rect) -> impl Iterator<Item = usize> + '_ {
        self.trees[layer].locate_in_envelope_intersecting(&aabb(r)).map(|e| e.data)
    }
}

/// Something in the way: a board obstacle or one of our walls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Ob(usize),
    Wall(usize),
}

/// The clearance to each kind of thing.
pub(crate) type Gaps = std::rc::Rc<RefCell<HashMap<(u8, Option<usize>), Coord>>>;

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
    /// The clearances looked up so far; fields of one `info` can share them.
    pub gaps: Gaps,
    hulls: RefCell<HashMap<Key, std::rc::Rc<Vec<Point>>>>,
}

impl<'a> Field<'a> {
    pub fn new(ix: &'a Index, layer: usize, width: Coord, info: &'a Info, net: Option<NetId>, skip: &'a dyn Fn(&Ob) -> bool, walls: &'a [Wall]) -> Field<'a> {
        Field { ix, layer, width, info, net, skip, walls, own: None, gaps: Gaps::default(), hulls: RefCell::default() }
    }

    fn see(&self, o: &Ob) -> bool {
        // A line on the KeepOut layer lets its own net in.
        if matches!(o.zone, Some(Keep::Line(_))) && o.net.is_some() && o.net == self.net {
            return false;
        }
        // Same-net copper is ours to touch (net-less copper too when we have no net), the edge never is.
        if o.info.is_some() && o.net == self.net {
            return self.own.is_some_and(|f| f(o));
        }
        !(self.skip)(o) || self.own.is_some_and(|f| f(o))
    }

    /// The clearance to keep from a key.
    pub fn gap(&self, k: Key) -> Coord {
        let ck = match k {
            Key::Ob(i) => match (self.ix.obs[i].info, self.ix.obs[i].zone) {
                (None, Some(Keep::Out)) => (2, None),
                (None, Some(Keep::Line(info))) => (0, Some(info)),
                (info, _) => (0, info),
            },
            Key::Wall(i) => (1, Some(i)),
        };
        if let Some(c) = self.gaps.borrow().get(&ck) {
            return *c;
        }
        let w = &self.ix.world;
        let c = match (k, ck.1) {
            // Copper may not touch a keepout (DRC flags within 1 nm).
            (Key::Ob(_), None) if ck.0 == 2 => 2,
            (Key::Ob(_), Some(info)) => w.clearance(self.info, &w.infos[info]),
            (Key::Ob(_), None) => w.edge_clearance(self.info),
            (Key::Wall(i), _) => w.clearance(self.info, &self.walls[i].info),
        };
        self.gaps.borrow_mut().insert(ck, c);
        c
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

    /// Calls `f` per hit; `f` returns true to stop.
    fn each_hit(&self, a: Point, b: Point, width: Coord, mut f: impl FnMut(Key) -> bool) {
        let cap = Shape::capsule(a, b, width);
        let q = Rect::new(a, b).inflate(width / 2 + self.ix.max_gap + 2);
        for i in self.ix.near(self.layer, q) {
            let o = &self.ix.obs[i];
            if !self.see(o) {
                continue;
            }
            let k = Key::Ob(i);
            let gap = self.gap(k);
            // A rule with no gap to a line on the KeepOut layer lets copper cross it.
            let open = gap <= 0 && matches!(o.zone, Some(Keep::Line(_)));
            if !open && distance(&cap, &o.shape).0 < gap as f64 && f(k) {
                return;
            }
        }
        for (i, w) in self.walls.iter().enumerate() {
            if w.layer.is_some_and(|l| l != self.layer) || (w.net.is_some() && w.net == self.net) || !w.shape.bbox.intersects(&q) {
                continue;
            }
            let k = Key::Wall(i);
            if distance(&cap, &w.shape).0 < self.gap(k) as f64 && f(k) {
                return;
            }
        }
    }

    /// The convex octagon hull our centreline must stay out of, around a key.
    pub fn hull(&self, k: Key) -> std::rc::Rc<Vec<Point>> {
        if let Some(h) = self.hulls.borrow().get(&k) {
            return h.clone();
        }
        let s = self.shape(k);
        let r = (s.r + self.gap(k) as f64 + self.width as f64 / 2.0).ceil() as Coord + 2;
        let h = std::rc::Rc::new(octagon_hull(s.segs.iter().flat_map(|&(a, b)| [a, b]), r));
        self.hulls.borrow_mut().insert(k, h.clone());
        h
    }
}

/// Convex hull of every point grown by an octagon whose sides are all at least `r` out.
pub(crate) fn octagon_hull(points: impl Iterator<Item = Point>, r: Coord) -> Vec<Point> {
    let k = (r as f64 * (std::f64::consts::SQRT_2 - 1.0)).ceil() as Coord + 1;
    let oct = [pt(r, -k), pt(r, k), pt(k, r), pt(-k, r), pt(-r, k), pt(-r, -k), pt(-k, -r), pt(k, -r)];
    let pts: Vec<Point> = points.flat_map(|p| oct.map(|o| p + o)).collect();
    convex_hull(pts)
}
