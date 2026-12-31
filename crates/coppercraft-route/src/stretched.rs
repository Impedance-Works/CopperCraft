//! Which of the tracks a drag stretched are too close to other copper, with one index for all of
//! them: the ones that are not stay as they are, and only the others are worth routing.

use crate::index::{Field, Index, Key, Ob, Wall};
use crate::room::around;
use coppercraft_drc::world::{SLACK, Shape, distance};
use coppercraft_geom::{Coord, Point, Rect};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board};
use coppercraft_model::rules::Clearances;
use rstar::{AABB, RTree, primitives::Rectangle};
use std::collections::{HashMap, HashSet};

/// The copper round stretched tracks. They are all held out to begin with, and join as they are
/// [kept](Stretched::keep) or [laid](Stretched::lay) somewhere else.
pub struct Stretched {
    board: Board,
    ix: Index,
    held: HashSet<Id>,
    /// The obstacle of each stretched track in the index.
    at: HashMap<Id, usize>,
    /// The line each kept track was before the drag.
    before: HashMap<Id, (Point, Point)>,
    walls: Vec<Wall>,
}

impl Stretched {
    /// Look round the tracks `ids` of `board`, which are where the drag left them.
    pub fn new(board: &Board, ids: &[Id]) -> Stretched {
        let held: HashSet<Id> = ids.iter().copied().collect();
        let reach = Clearances::of(&coppercraft_drc::effective_rules(board)).reach() + 1_000_000;
        let boxes: Vec<Rect> = board.items.iter().filter(|i| held.contains(&i.id)).filter_map(|i| if let pcb::Kind::Track { a, b, width, .. } = i.kind { Some(Rect::new(a, b).inflate(width + reach)) } else { None }).collect();
        let on = |l: pcb::Layer| l.is_copper() || l == pcb::Layer::MultiLayer || l == pcb::Layer::KeepOut;
        // A part of a big board stretches a thousand tracks: a tree, as every item asks.
        let corners = |r: &Rect| ([r.min.x, r.min.y], [r.max.x, r.max.y]);
        let boxes = RTree::bulk_load(boxes.iter().map(corners).map(|(a, b)| Rectangle::from_corners(a, b)).collect());
        let near = |r: Rect| boxes.locate_in_envelope_intersecting(&AABB::from_corners(corners(&r).0, corners(&r).1)).next().is_some();
        let few = around(board, &on, &on, &near);
        let ix = Index::new(&few);
        let at = ix.obs.iter().enumerate().filter_map(|(i, o)| Some((few.items[o.src?].id, i))).filter(|(id, _)| held.contains(id)).collect();
        Stretched { ix, board: few, held, at, before: HashMap::new(), walls: vec![] }
    }

    fn item(&self, id: Id) -> Option<&Ob> {
        self.at.get(&id).map(|&i| &self.ix.obs[i])
    }

    /// Whether track `id` can stay the straight line it was stretched to: it comes too close to
    /// nothing, or no closer than the line from `was` it used to be.
    pub fn clean(&self, id: Id, was: (Point, Point)) -> bool {
        let Some(ob) = self.item(id) else { return false };
        let Some((layer, info, src)) = ob.layer.zip(ob.info).zip(ob.src).map(|((l, i), s)| (l, &self.ix.world.infos[i], s)) else { return false };
        let pcb::Kind::Track { a, b, width, .. } = self.board.items[src].kind else { return false };
        let skip = |o: &Ob| o.src.is_some_and(|s| self.held.contains(&self.board.items[s].id));
        let field = Field::new(&self.ix, layer, width, info, ob.net, &skip, &self.walls);
        let (old, new) = (Shape::capsule(was.0, was.1, width), Shape::capsule(a, b, width));
        field.hits(a, b).into_iter().all(|k| {
            let other = match k {
                Key::Ob(o) => &self.ix.obs[o].shape,
                Key::Wall(w) => &self.walls[w].shape,
            };
            let d = distance(&new, other).0;
            if d > 1.0 && d + SLACK >= field.gap(k) as f64 {
                return true;
            }
            // Another stretched track moved too: what counts is how close the two lines were.
            let moved = match k {
                Key::Ob(o) => self.ix.obs[o].src.and_then(|s| match self.board.items[s].kind {
                    pcb::Kind::Track { width, .. } => self.before.get(&self.board.items[s].id).map(|&(a, b)| Shape::capsule(a, b, width)),
                    _ => None,
                }),
                Key::Wall(_) => None,
            };
            d + 2.0 >= distance(&old, moved.as_ref().unwrap_or(other)).0
        })
    }

    /// Track `id` stays where the drag left it, moved from `was`: what comes after has to keep
    /// clear of it.
    pub fn keep(&mut self, id: Id, was: (Point, Point)) {
        self.held.remove(&id);
        self.before.insert(id, was);
    }

    /// Track `like` now runs as `items` instead, which what comes after has to keep clear of.
    pub fn lay<'a>(&mut self, like: Id, items: impl Iterator<Item = &'a pcb::Item>) {
        let Some((info, net)) = self.item(like).and_then(|o| Some((self.ix.world.infos[o.info?].clone(), o.net))) else { return };
        for it in items {
            let (layer, lines, width): (pcb::Layer, Vec<(Point, Point)>, Coord) = match &it.kind {
                pcb::Kind::Track { layer, a, b, width } => (*layer, vec![(*a, *b)], *width),
                pcb::Kind::Arc { layer, arc, width } => (*layer, arc.flatten(crate::ARC_TOLERANCE).windows(2).map(|w| (w[0], w[1])).collect(), *width),
                _ => continue,
            };
            let at = self.ix.world.layer_pos(layer);
            self.walls.extend(lines.into_iter().map(|(a, b)| Wall { layer: at, shape: Shape::capsule(a, b, width), info: info.clone(), net }));
        }
    }
}
