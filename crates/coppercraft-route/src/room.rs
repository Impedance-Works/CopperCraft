//! Whether copper that is dragged fits where it goes: the clearances DRC asks for, for arcs too.

use crate::index::{Field, Index, Key, Ob};
use coppercraft_drc::ItemRef;
use coppercraft_drc::world::{SLACK, Shape, distance};
use coppercraft_geom::{Coord, Point, Rect};
use coppercraft_model::{Id, Shared};
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::rules::ObjectKind;
use std::collections::HashSet;

/// Arcs are measured as chords this close to them, as DRC does it.
pub const ARC_TOLERANCE: Coord = coppercraft_drc::ARC_TOLERANCE;

/// Lines of copper, each with its width.
pub type Lines = [((Point, Point), Coord)];

/// The copper of a board near a drag.
pub struct Room {
    board: Board,
    ix: Index,
    area: Rect,
}

fn bounds(lines: &Lines) -> Option<Rect> {
    lines.iter().map(|((a, b), w)| Rect::new(*a, *b).inflate(w / 2)).reduce(Rect::union)
}

/// Whether `kind` can be in the way of copper on the layers `on`. Pours are poured again round what moves.
fn matters(kind: &pcb::Kind, on: impl Fn(pcb::Layer) -> bool) -> bool {
    // What is drawn on the KeepOut layer is a keepout on every copper layer, not copper of its own.
    let drawn = |layer: pcb::Layer| on(layer) || layer == pcb::Layer::KeepOut;
    match kind {
        pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } | pcb::Kind::Fill { layer, .. } => drawn(*layer),
        pcb::Kind::Text(t) => on(t.layer),
        pcb::Kind::Dimension(d) => on(d.layer),
        pcb::Kind::Region { kind: pcb::RegionKind::Copper | pcb::RegionKind::Teardrop, layer, .. } => drawn(*layer),
        pcb::Kind::Pour(p) => p.layer == pcb::Layer::KeepOut,
        _ => true,
    }
}

/// A box round `kind`; None for what is rare enough to always look at.
pub fn extent(kind: &pcb::Kind) -> Option<Rect> {
    let round = |p: Point, r: Coord| Some(Rect::new(p, p).inflate(r));
    match kind {
        pcb::Kind::Track { a, b, width, .. } => Some(Rect::new(*a, *b).inflate(*width)),
        pcb::Kind::Arc { arc, width, .. } => round(arc.centre, arc.radius + width),
        pcb::Kind::Via(v) => round(v.at, v.diameter),
        pcb::Kind::Pad(p) => {
            let hole = p.hole.as_ref().map_or(0, |h| h.diameter + h.slot.unwrap_or(0));
            let size = [p.mid, p.bottom].into_iter().flatten().map(|(_, s)| s.x + s.y).fold(p.size.x + p.size.y, Coord::max);
            round(p.at, size + hole)
        }
        pcb::Kind::Region { polygon, .. } => polygon.outline.iter().map(|p| Rect::new(*p, *p)).reduce(Rect::union),
        _ => None,
    }
}

/// Part `c` with only its copper that `on` and `look` pick: some have pads all over the board. None when it has none there.
fn part(c: &Shared<pcb::Component>, on: &dyn Fn(pcb::Layer) -> bool, look: &dyn Fn(Rect) -> bool) -> Option<Shared<pcb::Component>> {
    let near = |r: Rect| {
        // A box that holds it however the part is turned.
        let mid = c.placement.apply(coppercraft_geom::pt(i64::midpoint(r.min.x, r.max.x), i64::midpoint(r.min.y, r.max.y)));
        look(Rect::new(mid, mid).inflate((r.max.x - r.min.x + r.max.y - r.min.y) / 2 + 1))
    };
    let copper = c.footprint.items.iter().filter(|i| matters(&i.kind, on));
    // One box round all of it first, as most parts are far off.
    if copper.clone().map(|i| extent(&i.kind)).reduce(|a, b| Some(a?.union(b?)))?.is_some_and(|all| !near(all)) {
        return None;
    }
    let items: Vec<_> = copper.filter(|i| extent(&i.kind).is_none_or(near)).cloned().collect();
    let footprint = pcb::Footprint { name: c.footprint.name.clone(), description: String::new(), items, bodies: vec![] };
    (!footprint.items.is_empty()).then(|| Shared::new(pcb::Component {
        footprint, id: c.id, origin: c.origin.clone(), designator: c.designator.clone(), placement: c.placement,
        params: c.params.clone(), unique_id: c.unique_id.clone(), locked: c.locked, part: c.part.clone(),
    }))
}

/// `board` with only what could be in the way of copper: on the layers `on` for free items and `parts` for
/// those of parts, and where `look` says so of the box round it. The items keep their order.
pub(crate) fn around(board: &Board, on: &dyn Fn(pcb::Layer) -> bool, parts: &dyn Fn(pcb::Layer) -> bool, look: &dyn Fn(Rect) -> bool) -> Board {
    let mut few = board.bare();
    few.items = board.items.iter().filter(|i| matters(&i.kind, on) && extent(&i.kind).is_none_or(look)).cloned().collect();
    few.components = board.components.iter().filter_map(|c| part(c, parts, look)).collect();
    few
}

impl Room {
    /// The room round `lines` on `layer` of `board`.
    pub fn new(board: &Board, layer: pcb::Layer, lines: &Lines) -> Option<Room> {
        Room::on(board, &|l| l == layer || l == pcb::Layer::MultiLayer, lines)
    }

    /// The room round `lines` on every copper layer of `board`, as a via needs.
    pub fn through(board: &Board, lines: &Lines) -> Option<Room> {
        Room::on(board, &pcb::Layer::is_copper, lines)
    }

    fn on(board: &Board, on: &dyn Fn(pcb::Layer) -> bool, lines: &Lines) -> Option<Room> {
        let reach = coppercraft_model::rules::Clearances::of(&coppercraft_drc::effective_rules(board)).reach();
        // A little more than the lines, as the next place asked for is near.
        let area = bounds(lines)?.inflate(1_000_000);
        let look = area.inflate(reach + 1_000);
        let few = around(board, on, &pcb::Layer::is_copper, &|r| r.intersects(&look));
        Some(Room { ix: Index::new(&few), board: few, area })
    }

    /// The copper that was looked at, as a board of its own: the items keep their order.
    pub fn board(&self) -> &Board {
        &self.board
    }

    /// Whether all that could be in the way of `lines` was looked at.
    pub fn covers(&self, lines: &Lines) -> bool {
        bounds(lines).is_none_or(|r| self.area.contains(r.min) && self.area.contains(r.max))
    }

    /// The track or arc of the other half of a pair, on `net`, that the lines `now` would come closer
    /// to than `gap`, the rules' gap, or than the lines `was` were to that half when that is less.
    /// `rounding` is what the corners may take of it.
    ///
    /// Lines that were already within `keep` of that half may come no closer than they were.
    pub fn narrowed(&self, like: Id, (was, now): (&Lines, &Lines), gone: &HashSet<Id>, (net, gap): (NetId, Coord), (keep, rounding): (f64, f64)) -> Option<ItemRef> {
        let layer = self.item(like)?.layer?;
        let was: Vec<Shape> = was.iter().map(|((a, b), w)| Shape::capsule(*a, *b, *w)).collect();
        let before = |o: &Ob| was.iter().map(|w| distance(w, &o.shape).0).fold(f64::INFINITY, f64::min);
        let wiring = |o: &&Ob| o.layer == Some(layer) && o.net == Some(net) && o.info.is_some_and(|i| matches!(self.ix.world.infos[i].kind, ObjectKind::Track | ObjectKind::Arc));
        let had = std::cell::LazyCell::new(|| self.ix.obs.iter().filter(wiring).map(before).fold(f64::INFINITY, f64::min));
        now.iter().find_map(|&((a, b), width)| {
            let new = Shape::capsule(a, b, width);
            let stays = |o: &&Ob| wiring(o) && !o.src.is_some_and(|s| gone.contains(&self.board.items[s].id));
            self.ix.near(layer, new.bbox.inflate(gap.max(keep.ceil() as Coord))).map(|o| &self.ix.obs[o]).filter(stays).find(|o| {
                let d = distance(&new, &o.shape).0;
                let floor = if *had <= keep { *had } else { gap as f64 };
                d + rounding < floor && d + 2.0 < before(o) && d + rounding < *had
            })?.key.clone()
        })
    }

    fn item(&self, id: Id) -> Option<&Ob> {
        self.ix.obs.iter().find(|o| matches!(&o.key, Some(ItemRef::Item(i)) if *i == id))
    }

    /// What `now`, where the lines `was` of the net of item `like` go, would be too close to and was
    /// not, or not as close; `Some(None)` is the board edge. The items `gone` have moved too. What
    /// can be pushed aside is no matter with `push`, unless it is of one of the nets given there.
    pub fn blocker(&self, like: Id, was: &Lines, now: &Lines, gone: &HashSet<Id>, push: Option<&[NetId]>) -> Option<Option<ItemRef>> {
        self.hits(self.item(like)?, was, now, gone, push)
    }

    /// What the round via `id`, moved to `to`, would be too close to on any of its layers and was
    /// not, or not as close, as [`Room::blocker`] tells it.
    pub fn via_blocker(&self, id: Id, to: Point, gone: &HashSet<Id>, push: Option<&[NetId]>) -> Option<Option<ItemRef>> {
        let via = |o: &&Ob| matches!(&o.key, Some(ItemRef::Item(i)) if *i == id);
        self.ix.obs.iter().filter(via).find_map(|ob| {
            let (min, max) = (ob.shape.bbox.min, ob.shape.bbox.max);
            let at = Point { x: i64::midpoint(min.x, max.x), y: i64::midpoint(min.y, max.y) };
            self.hits(ob, &[((at, at), max.x - min.x)], &[((to, to), max.x - min.x)], gone, push)
        })
    }

    /// [`Room::blocker`] for copper on the layer of `ob`, ruled as it is.
    fn hits(&self, ob: &Ob, was: &Lines, now: &Lines, gone: &HashSet<Id>, push: Option<&[NetId]>) -> Option<Option<ItemRef>> {
        let info = &self.ix.world.infos[ob.info?];
        // Pushing keeps the full clearance; the check lets a rounding of it go.
        let slack = if push.is_some() { 0.0 } else { SLACK };
        let pushed = |o: &Ob| o.movable.is_some() && push.is_some_and(|own| !o.net.is_some_and(|n| own.contains(&n)));
        let skip = |o: &Ob| pushed(o) || o.src.is_some_and(|s| gone.contains(&self.board.items[s].id));
        now.iter().find_map(|&((a, b), width)| {
            let field = Field::new(&self.ix, ob.layer?, width, info, ob.net, &skip, &[]);
            let new = Shape::capsule(a, b, width);
            field.hits(a, b).into_iter().find_map(|k| {
                let Key::Ob(o) = k else { return None };
                let hit = &self.ix.obs[o];
                let d = distance(&new, &hit.shape).0;
                if d > 1.0 && d + slack >= field.gap(k) as f64 {
                    return None;
                }
                let before = was.iter().map(|((a, b), w)| distance(&Shape::capsule(*a, *b, *w), &hit.shape).0).fold(f64::INFINITY, f64::min);
                (d + 2.0 < before).then(|| hit.key.clone())
            })
        })
    }
}
