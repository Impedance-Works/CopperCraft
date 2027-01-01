//! What takes up room on a side of the board, for silkscreen text looking for a free spot.

use super::super::check::{edge_ring, outline_ring};
use coppercraft_model::Id;
use coppercraft_model::copper;
use coppercraft_model::expansion::{Expansions, MASK_GROWTH};
use coppercraft_model::geom::{Coord, Point, Rect, RectGrid, mm, pt, ring_contains, segment_distance};
use coppercraft_model::pcb::{Board, Component, Item, Kind, Layer, Text, TextFont};
use coppercraft_model::rules::{RuleKind, of_kind};
use coppercraft_shapes::{Place, Shape};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Silk keeps this far from another part's body, and a text from its own part's outline.
const BODY_GAP: Coord = 50_000;
/// Silk stays this far inside the board outline.
const EDGE_GAP: Coord = 300_000;
/// The part index of what is in no part.
pub(super) const FREE: usize = usize::MAX;

/// A point, a segment or a box (turned any way) on the board.
#[derive(Clone, Copy, Debug)]
pub(super) struct Hull {
    p: [Point; 4],
    n: usize,
    pub(super) bbox: Rect,
}

impl Hull {
    pub(super) fn of(points: &[Point]) -> Hull {
        let n = points.len().min(4);
        let mut p = [points[0]; 4];
        p[..n].copy_from_slice(&points[..n]);
        Hull { p, n, bbox: points[..n].iter().copied().collect() }
    }

    pub(super) fn rect(r: Rect) -> Hull {
        Hull::of(&corners(r))
    }

    pub(super) fn moved(mut self, d: Point) -> Hull {
        self.p.iter_mut().for_each(|p| *p = *p + d);
        self.bbox = Rect { min: self.bbox.min + d, max: self.bbox.max + d };
        self
    }

    /// Whether it is its own bounding box.
    fn square(&self) -> bool {
        self.n == 1 || (0..self.n).all(|i| (self.p[i].x == self.p[(i + 1) % self.n].x) || (self.p[i].y == self.p[(i + 1) % self.n].y))
    }

    fn edges(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        (0..if self.n > 2 { self.n } else { 1 }).map(|i| (self.p[i], self.p[(i + 1) % self.n]))
    }

    fn holds(&self, p: Point) -> bool {
        self.n > 2 && ring_contains(&self.p[..self.n], p)
    }

    /// The distance between the two, 0 where they touch.
    pub(super) fn distance(&self, o: &Hull) -> f64 {
        if self.square() && o.square() {
            let (a, b) = (self.bbox, o.bbox);
            let apart = |lo: Coord, hi: Coord| lo.max(hi).max(0) as f64;
            return apart(a.min.x - b.max.x, b.min.x - a.max.x).hypot(apart(a.min.y - b.max.y, b.min.y - a.max.y));
        }
        if self.holds(o.p[0]) || o.holds(self.p[0]) {
            return 0.0;
        }
        self.edges().flat_map(|(a, b)| o.edges().map(move |(c, d)| segment_distance(a, b, c, d))).fold(f64::INFINITY, f64::min)
    }
}

pub(super) fn corners(r: Rect) -> [Point; 4] {
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum What {
    /// The pads and outline of a part, which hide what is under them once it is soldered.
    Body,
    /// The room a part asks for round its body.
    Courtyard,
    /// Bare of solder mask: silk there is clipped by the fab.
    Opening,
    /// Other silkscreen.
    Ink,
    /// Copper under solder mask: silk prints on it, less sharply.
    Route,
    Edge,
}

struct Thing {
    hull: Hull,
    /// A filled shape whose edges are things of their own.
    ring: Option<Vec<Point>>,
    /// Half its line width, or how far it reaches past the hull.
    half: Coord,
    /// The clearance silk keeps from that.
    gap: Coord,
    part: usize,
    what: What,
}

struct Side {
    things: Vec<Thing>,
    grid: RectGrid,
    bodies: RectGrid,
}

pub(super) struct Space {
    sides: [Side; 2],
    pub(super) outline: Vec<Point>,
    /// The holes cut in the board, each with its box.
    holes: Vec<(Rect, Vec<Point>)>,
    /// Each part's body and courtyard; none for a part that has nothing to stand on the board, or
    /// one that stands round others, as a shield frame does.
    pub(super) bodies: Vec<Option<Hull>>,
    /// The parts that stand round others, and those inside each. Only text of these may be in there.
    frames: HashMap<usize, HashSet<usize>>,
    pub(super) courtyards: Vec<Hull>,
    pub(super) silk_gap: Coord,
    /// The texts put down, by number: side, box and part.
    down: HashMap<usize, (usize, Hull, usize)>,
    /// The same by the squares of the board they are near.
    near: HashMap<(usize, Coord, Coord), Vec<usize>>,
}

/// The size of those squares.
const SQUARE: Coord = 2_000_000;

fn squares(side: usize, r: Rect) -> impl Iterator<Item = (usize, Coord, Coord)> {
    let of = |v: Coord| v.div_euclid(SQUARE);
    (of(r.min.x)..=of(r.max.x)).flat_map(move |x| (of(r.min.y)..=of(r.max.y)).map(move |y| (side, x, y)))
}

pub(super) fn overlay(l: Layer) -> bool {
    matches!(l, Layer::TopOverlay | Layer::BottomOverlay)
}

/// The side (0 top, 1 bottom) a layer of the outside is on, before a part's flip.
fn outside(l: Layer, layers: &[Layer]) -> Option<usize> {
    match l {
        Layer::TopOverlay | Layer::TopSolder => Some(0),
        Layer::BottomOverlay | Layer::BottomSolder => Some(1),
        _ => copper::position(layers, l).and_then(|p| if p == 0 { Some(0) } else { (p + 1 == layers.len()).then_some(1) }),
    }
}

/// The straight pieces of a shape, each with half its width, and the ring of a filled one.
fn pieces(shape: Shape) -> (Vec<Hull>, Coord, Option<Vec<Point>>) {
    match shape {
        Shape::Line(a, b, w) => (vec![Hull::of(&[a, b])], w / 2, None),
        Shape::Arc(arc, w) => (arc.flatten(10_000).windows(2).map(Hull::of).collect(), w / 2, None),
        Shape::Area(g) => (coppercraft_shapes::rings(g.clone()).iter().flat_map(|r| edges(r)).collect(), 0, Some(g.outline)),
    }
}

fn edges(ring: &[Point]) -> Vec<Hull> {
    ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| Hull::of(&[*a, *b])).collect()
}

/// The box a text covers on the board, or none for one that shows nothing. Altium spaces the letters
/// of the stroke font its own way, so the box has room for the wider of the two: the board can
/// go there and back with its texts still apart.
pub(super) fn text_hull(t: &Text, place: Place) -> Option<Hull> {
    let here = Hull::of(&coppercraft_drc::text_box(t, place)?);
    if t.font != TextFont::Stroke {
        return Some(here);
    }
    let there = Hull::of(&coppercraft_drc::text_box(&Text { font: TextFont::StrokeAltium, ..t.clone() }, place)?);
    let width = |h: &Hull| (h.p[1] - h.p[0]).length();
    Some(if width(&there) > width(&here) { there } else { here })
}

/// About where an item of a part at `place` is on the board; nothing for a text.
fn reach(i: &Item, place: Place) -> Rect {
    match &i.kind {
        Kind::Pad(p) => {
            let size = p.bottom.map_or(p.size, |b| pt(p.size.x.max(b.1.x), p.size.y.max(b.1.y)));
            let half = size.x.max(size.y);
            corners(Rect::new(p.at - pt(half, half), p.at + pt(half, half))).map(|q| place.p(q)).into_iter().collect()
        }
        Kind::Via(v) => {
            let q = place.p(v.at);
            Rect::new(q - pt(v.diameter, v.diameter), q + pt(v.diameter, v.diameter))
        }
        Kind::Text(_) => Rect::EMPTY,
        kind => Shape::of(kind, place).map_or(Rect::EMPTY, |(_, shape)| {
            let (hulls, half, _) = pieces(shape);
            hulls.iter().fold(Rect::EMPTY, |r, h| r.union(h.bbox)).inflate(half)
        }),
    }
}

/// A part's pads and silkscreen outline in its footprint's frame, without `skip` or its callout lines.
fn body(c: &Component, skip: impl Fn(&Item) -> bool) -> Rect {
    let callouts: HashSet<Id> = super::callout::lines(c).map(|i| i.id).collect();
    let mut r = Rect::EMPTY;
    for i in c.footprint.items.iter().filter(|i| !skip(i) && !callouts.contains(&i.id)) {
        r = r.union(match &i.kind {
            Kind::Pad(p) => coppercraft_parts::tidy::pad_rect(p),
            Kind::Track { layer, a, b, .. } if overlay(*layer) => Rect::new(*a, *b),
            Kind::Arc { layer, arc, .. } if overlay(*layer) => arc.bbox(),
            Kind::Region { layer, polygon, .. } if overlay(*layer) => polygon.bbox(),
            _ => Rect::EMPTY,
        });
    }
    r
}

/// The most a solder mask opening can grow past its pad or via.
fn mask_growth(b: &Board) -> Coord {
    fn own(i: &Item) -> Coord {
        match &i.kind {
            Kind::Pad(p) => p.expansion.mask.unwrap_or(0),
            Kind::Via(v) => v.mask.expansion.unwrap_or(0),
            _ => 0,
        }
    }
    let rule = of_kind(&b.rules, &RuleKind::SolderMaskExpansion).iter().filter_map(|r| r.length("EXPANSION")).map(|l| l.0).max().unwrap_or(0);
    let item = b.items.iter().map(|i| own(i)).chain(b.components.iter().flat_map(|c| c.footprint.items.iter()).map(|i| own(i))).max().unwrap_or(0);
    rule.max(item).max(0)
}

/// Where on the board [`body`] is.
pub(super) fn body_hull(c: &Component, skip: impl Fn(&Item) -> bool) -> Option<Hull> {
    let (r, place) = (body(c, skip), Place::of(c));
    (!r.is_empty()).then(|| Hull::of(&corners(r).map(|p| place.p(p))))
}

impl Space {
    /// Everything on the board but the footprint items in `skip` (texts to place and the lines of
    /// callouts), as part number and item id.
    pub(super) fn of(b: &Board, skip: &HashSet<(usize, Id)>) -> Space {
        Space::build(b, skip, None)
    }

    /// Only what can lie under text in `areas`, for [`Space::under`] alone: far quicker than the
    /// whole board, which a drag cannot afford on every move.
    pub(super) fn around(b: &Board, areas: &[Rect]) -> Space {
        Space::build(b, &HashSet::new(), Some(areas))
    }

    fn build(b: &Board, skip: &HashSet<(usize, Id)>, areas: Option<&[Rect]>) -> Space {
        // Past a part's own reach by what a mask opening can grow.
        let margin = mask_growth(b).max(mm(2.0)) + mm(1.0);
        let near = |r: Rect| areas.is_none_or(|a| a.iter().any(|a| a.inflate(margin).intersects(&r)));
        let side = || Side { things: vec![], grid: RectGrid::new(mm(2.0)), bodies: RectGrid::new(mm(2.0)) };
        let widest = |kind: RuleKind, key: &str, usual: Coord| of_kind(&b.rules, &kind).iter().filter_map(|r| r.length(key)).map(|l| l.0).max().unwrap_or(usual);
        let silk_gap = widest(RuleKind::SilkToSilkClearance, "SILKTOSILKCLEARANCE", 254_000) + 6_000;
        let mask_gap = widest(RuleKind::SilkToSolderMaskClearance, "MINSILKSCREENTOMASKGAP", 150_000);
        let mut s = Space { sides: [side(), side()], outline: outline_ring(b), holes: vec![], bodies: vec![], frames: HashMap::new(), courtyards: vec![], silk_gap, down: HashMap::new(), near: HashMap::new() };
        let (layers, expansions) = (copper::layers(b), Expansions::of(b));
        let wanted = |i: &Item| areas.is_none() || !matches!(i.kind, Kind::Text(_));
        for i in b.items.iter().filter(|i| wanted(i) && (areas.is_none() || near(reach(i, Place::FREE)))) {
            s.item(i, None, FREE, &layers, &expansions, mask_gap);
        }
        for (ci, c) in b.components.iter().enumerate() {
            let skipped = |i: &Item| skip.contains(&(ci, i.id));
            if areas.is_some() {
                let place = Place::of(c);
                if !near(c.footprint.items.iter().filter(|i| wanted(i)).fold(Rect::EMPTY, |r, i| r.union(reach(i, place)))) {
                    // Its number stays its own.
                    s.bodies.push(None);
                    s.courtyards.push(Hull::of(&[c.placement.at]));
                    continue;
                }
            }
            c.footprint.items.iter().filter(|i| !skipped(i) && wanted(i)).for_each(|i| s.item(i, Some(c), ci, &layers, &expansions, mask_gap));
            s.part(c, skipped);
        }
        s.frames(b);
        if areas.is_some() {
            return s;
        }
        let cuts = b.cutouts.iter().map(|c| edge_ring(c)).chain(coppercraft_shapes::cutouts(b));
        s.holes = cuts.map(|r| (r.iter().copied().collect(), r)).collect();
        let cut: Vec<Hull> = s.holes.iter().map(|h| &h.1).chain([&s.outline]).flat_map(|r| edges(r)).collect();
        for e in cut {
            for side in 0..2 {
                s.put(side, Thing { hull: e, ring: None, half: 0, gap: EDGE_GAP, part: FREE, what: What::Edge });
            }
        }
        s
    }

    fn put(&mut self, side: usize, t: Thing) {
        let s = &mut self.sides[side];
        let reach = t.ring.iter().flatten().copied().collect::<Rect>().union(t.hull.bbox).inflate(t.half + t.gap);
        s.grid.insert(s.things.len(), reach);
        s.things.push(t);
    }

    /// Silkscreen put on the board since, as a line of half width `half` or a text.
    pub(super) fn ink(&mut self, side: usize, hull: Hull, half: Coord, part: usize) {
        self.put(side, Thing { hull, ring: None, half, gap: self.silk_gap, part, what: What::Ink });
    }

    /// Text `n` is here now.
    pub(super) fn set_down(&mut self, side: usize, hull: Hull, part: usize, n: usize) {
        self.lift(n);
        for q in squares(side, hull.bbox.inflate(self.silk_gap)) {
            self.near.entry(q).or_default().push(n);
        }
        self.down.insert(n, (side, hull, part));
    }

    /// Take text `n` up.
    pub(super) fn lift(&mut self, n: usize) {
        let Some((side, hull, _)) = self.down.remove(&n) else { return };
        for q in squares(side, hull.bbox.inflate(self.silk_gap)) {
            if let Some(texts) = self.near.get_mut(&q) {
                texts.retain(|&m| m != n);
            }
        }
    }

    /// The texts too close to `h`, a text of part `me` or a line to it `2 * half` wide.
    fn close<'a>(&'a self, side: usize, h: &'a Hull, half: Coord, me: usize) -> impl Iterator<Item = usize> + 'a {
        squares(side, h.bbox.inflate(half)).filter_map(|q| self.near.get(&q)).flatten().copied().filter(move |n| {
            let (_, hull, part) = &self.down[n];
            let gap = if *part == me && me != FREE { BODY_GAP } else { self.silk_gap };
            hull.distance(h) < (half + gap) as f64
        })
    }

    /// The other texts too close to a text of part `me` at `h`, each once.
    pub(super) fn touching(&self, side: usize, h: &Hull, me: usize) -> Vec<usize> {
        let mut out: Vec<usize> = self.close(side, h, 0, me).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether other texts leave room for one of part `me`, or a line to it.
    pub(super) fn apart(&self, side: usize, h: &Hull, half: Coord, me: usize) -> bool {
        self.close(side, h, half, me).next().is_none()
    }

    fn item(&mut self, i: &Item, c: Option<&Component>, part: usize, layers: &[Layer], expansions: &Expansions, mask_gap: Coord) {
        let place = c.map_or(Place::FREE, Place::of);
        let on = |s: usize| if place.mirror() { 1 - s } else { s };
        match &i.kind {
            Kind::Pad(p) => {
                let e = expansions.of_item(i, c);
                let grown = e.mask.unwrap_or(MASK_GROWTH).max(0);
                let hull = |size: Point| Hull::of(&corners(Rect::new(pt(-size.x / 2, -size.y / 2), pt(size.x / 2, size.y / 2))).map(|q| place.p(q.rotated(p.angle) + p.at)));
                let sides = if p.layer == Layer::MultiLayer { vec![0, 1] } else { outside(p.layer, layers).map(on).into_iter().collect() };
                for s in sides {
                    let tented = e.tented.on(s, place.mirror());
                    // A pad through the board can be another size on the footprint's bottom side.
                    let hull = hull(p.bottom.filter(|_| on(s) == 1).map_or(p.size, |b| b.1));
                    self.put(s, Thing { hull, ring: None, half: if tented { 0 } else { grown }, gap: mask_gap, part, what: What::Opening });
                }
            }
            Kind::Via(v) => {
                let e = expansions.of_item(i, c);
                let ends = [v.from, v.to].map(|l| if l == Layer::MultiLayer { None } else { outside(l, layers) });
                for s in 0..2 {
                    if !ends.contains(&Some(s)) && ends != [None, None] {
                        continue;
                    }
                    let (s, r) = (on(s), v.diameter / 2);
                    let bare = !e.tented.on(s, place.mirror());
                    let (half, gap, what) = if bare { (r + e.mask.unwrap_or(MASK_GROWTH), mask_gap, What::Opening) } else { (r, BODY_GAP, What::Route) };
                    self.put(s, Thing { hull: Hull::of(&[place.p(v.at)]), ring: None, half, gap, part, what });
                }
            }
            Kind::Text(t) if overlay(t.layer) => {
                if let (Some(hull), Some(s)) = (text_hull(t, place), outside(t.layer, layers)) {
                    self.ink(on(s), hull, 0, part);
                }
            }
            kind => {
                let Some((layer, shape)) = Shape::of(kind, place) else { return };
                let Some(s) = outside(layer, layers).map(on) else { return };
                let (gap, what) = match layer {
                    l if overlay(l) => (self.silk_gap, What::Ink),
                    Layer::TopSolder | Layer::BottomSolder => (mask_gap, What::Opening),
                    _ if matches!(kind, Kind::Track { .. } | Kind::Arc { .. }) => (BODY_GAP, What::Route),
                    _ => return,
                };
                let (hulls, half, mut ring) = pieces(shape);
                for hull in hulls {
                    self.put(s, Thing { hull, ring: ring.take(), half, gap, part, what });
                }
            }
        }
    }

    fn part(&mut self, c: &Component, skipped: impl Fn(&Item) -> bool) {
        let place = Place::of(c);
        let (n, side) = (self.bodies.len(), usize::from(c.placement.mirror));
        let Some(hull) = body_hull(c, &skipped) else {
            self.bodies.push(None);
            self.courtyards.push(Hull::of(&[c.placement.at]));
            return;
        };
        let drawn: Rect = coppercraft_model::outline::courtyard_rings(&c.footprint, &Layer::is_courtyard, coppercraft_drc::ARC_TOLERANCE)
            .map(|rings| rings.into_iter().flatten().collect())
            .unwrap_or_else(|| c.footprint.items.iter().filter_map(|i| if let Kind::Track { layer, a, b, .. } = &i.kind { layer.is_courtyard().then_some([*a, *b]) } else { None }).flatten().collect());
        let courtyard = if drawn.is_empty() { body(c, &skipped).inflate(coppercraft_parts::tidy::COURTYARD_EXCESS) } else { drawn };
        self.bodies.push(Some(hull));
        self.courtyards.push(Hull::of(&corners(courtyard).map(|p| place.p(p))));
        self.sides[side].bodies.insert(n, hull.bbox);
    }

    /// Put down the bodies. One with parts less than half its size inside it is a frame, which is in
    /// the way of all but itself and the parts in it.
    fn frames(&mut self, b: &Board) {
        let area = |h: &Hull| h.bbox.width() as f64 * h.bbox.height() as f64;
        for (n, h) in self.bodies.iter().enumerate().filter_map(|(n, h)| Some((n, (*h)?))) {
            let side = usize::from(b.components[n].placement.mirror);
            let (mut inside, mut frame) = (HashSet::from([n]), false);
            self.sides[side].bodies.any_candidate(h.bbox, |m, _| {
                if let Some(o) = self.bodies[m].filter(|o| m != n && area(o) < area(&h) && h.holds(o.bbox.centre())) {
                    inside.insert(m);
                    frame |= area(&o) * 2.0 < area(&h);
                }
                false
            });
            if frame {
                self.frames.insert(n, inside);
            }
        }
        for n in 0..self.bodies.len() {
            let Some(body) = self.bodies[n] else { continue };
            let side = usize::from(b.components[n].placement.mirror);
            self.put(side, Thing { hull: body, ring: None, half: 0, gap: BODY_GAP, part: n, what: What::Body });
            self.put(side, Thing { hull: self.courtyards[n], ring: None, half: 0, gap: 0, part: n, what: What::Courtyard });
            if self.frames.contains_key(&n) {
                self.bodies[n] = None;
            }
        }
    }

    /// Whether `t` is a frame that all of `parts` are inside, so it is not in their way.
    fn round(&self, t: &Thing, parts: &[usize]) -> bool {
        matches!(t.what, What::Body | What::Courtyard) && self.frames.get(&t.part).is_some_and(|inside| parts.iter().all(|p| inside.contains(p)))
    }

    fn inside(&self, h: &Hull) -> bool {
        (self.outline.len() < 3 || h.p[..h.n].iter().all(|p| ring_contains(&self.outline, *p)))
            && !self.holes.iter().any(|(r, hole)| r.contains(h.p[0]) && ring_contains(hole, h.p[0]))
    }

    /// Whether text of part `me` can be read at `h`, whatever texts are there now. With `roomy` it
    /// also keeps out of other parts' courtyards and off routing.
    pub(super) fn open(&self, side: usize, h: &Hull, me: usize, roomy: bool) -> bool {
        self.open_for(side, h, me, &[me], roomy)
    }

    /// The same for what belongs to all of `parts`.
    fn open_for(&self, side: usize, h: &Hull, me: usize, parts: &[usize], roomy: bool) -> bool {
        self.free(side, h, 0, |t| match t.what {
            _ if self.round(t, parts) => None,
            What::Courtyard => (roomy && t.part != me).then_some(t.gap),
            What::Route => roomy.then_some(t.gap),
            What::Ink if t.part == me && me != FREE => Some(BODY_GAP),
            _ => Some(t.gap),
        })
    }

    /// The same, and off other texts.
    pub(super) fn clear(&self, side: usize, h: &Hull, me: usize, roomy: bool) -> bool {
        self.apart(side, h, 0, me) && self.open(side, h, me, roomy)
    }

    /// Whether a box for the texts of `parts` has room there.
    pub(super) fn clear_box(&self, side: usize, h: &Hull, parts: &[usize], roomy: bool) -> bool {
        self.apart(side, h, 0, FREE) && self.open_for(side, h, FREE, parts, roomy)
    }

    /// Whether a line of half width `half` can be drawn there, to one of `mine`.
    pub(super) fn clear_line(&self, side: usize, h: &Hull, half: Coord, mine: usize) -> bool {
        self.apart(side, h, half, mine)
            && self.free(side, h, half, |t| match t.what {
                What::Courtyard | What::Route => None,
                _ if self.round(t, &[mine]) => None,
                What::Ink if t.part == mine => Some(BODY_GAP),
                _ => Some(t.gap),
            })
    }

    /// The parts a text of part `me` lies on, and whether on their pads (its own count for those).
    pub(super) fn under(&self, side: usize, h: &Hull, me: usize) -> Vec<(usize, bool)> {
        let s = &self.sides[side];
        let mut on = BTreeMap::new();
        s.grid.any_candidate(h.bbox, |i, _| {
            let t = &s.things[i];
            let hides = t.what == What::Opening || t.what == What::Body && t.part != me && !self.round(t, &[me]);
            if hides && t.hull.distance(h) <= t.half as f64 {
                *on.entry(t.part).or_insert(true) &= t.what == What::Opening;
            }
            false
        });
        on.into_iter().collect()
    }

    /// The same as [`Space::under`] by the glyph outlines of text `t` at `place`, not the box round it.
    pub(super) fn under_text(&self, side: usize, t: &Text, place: Place, area: &Hull, me: usize) -> Vec<(usize, bool)> {
        let placed = place.text(t);
        let half = if placed.font.is_stroke() { placed.stroke / 2 } else { 0 };
        let glyphs: Vec<Hull> = coppercraft_shapes::font::board_text(&placed).into_iter().map(|(a, b)| Hull::of(&[a, b])).collect();
        if glyphs.is_empty() {
            return self.under(side, area, me);
        }
        let s = &self.sides[side];
        let mut on = BTreeMap::new();
        s.grid.any_candidate(area.bbox, |i, _| {
            let thing = &s.things[i];
            let hides = thing.what == What::Opening || thing.what == What::Body && thing.part != me && !self.round(thing, &[me]);
            if hides && glyphs.iter().any(|g| thing.hull.distance(g) <= (thing.half + half) as f64) {
                *on.entry(thing.part).or_insert(true) &= thing.what == What::Opening;
            }
            false
        });
        on.into_iter().collect()
    }

    /// Whether nothing is closer than the gap `keep` asks for (none is no matter).
    fn free(&self, side: usize, h: &Hull, half: Coord, keep: impl Fn(&Thing) -> Option<Coord>) -> bool {
        let s = &self.sides[side];
        self.inside(h)
            && !s.grid.any_candidate(h.bbox.inflate(half), |i, _| {
                let t = &s.things[i];
                keep(t).is_some_and(|gap| {
                    let need = (half + t.half + gap) as f64;
                    t.ring.as_ref().is_some_and(|r| ring_contains(r, h.p[0])) || t.hull.distance(h) < need
                })
            })
    }

    /// Whether `h` is nearer to part `me` than to any other, so it is read as that part's.
    pub(super) fn nearest(&self, side: usize, h: &Hull, me: usize) -> bool {
        let Some(own) = self.bodies[me] else { return true };
        let d = own.distance(h);
        d <= mm(0.1) as f64 || !self.sides[side].bodies.any_candidate(h.bbox.inflate(d as Coord), |n, _| n != me && self.bodies[n].is_some_and(|o| o.distance(h) + 1_000.0 < d))
    }
}
