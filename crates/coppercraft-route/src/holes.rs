//! Room for the holes of new and pushed vias: HoleToHoleClearance as DRC measures it, against
//! every hole of the board, any net, and the vias this route has already placed or pushed.

use crate::{InteractiveRoute, Moved, Pushed};
use coppercraft_drc::ItemRef;
use coppercraft_drc::world::{Drill, HoleClash, Shape, distance};
use coppercraft_geom::{Coord, Point, Rect, to_mm};
use coppercraft_model::{Id, pcb};
use std::collections::HashSet;

impl InteractiveRoute {
    /// The vias `moved` pushed, where they are now, and our own.
    fn new_holes(&self, moved: &Pushed) -> Vec<Drill> {
        let mut out = vec![];
        for (_, m) in &moved.list {
            if let Moved::Via { id, at } = m
                && let Some(h) = self.board_hole(*id)
            {
                out.push(Drill { geo: Shape::capsule(*at, *at, (2.0 * h.geo.r).round() as Coord), ..h.clone() });
            }
        }
        out.extend(self.vias.iter().map(|v| self.ix.world.via_hole(v.at, v.hole, &self.via_info, self.net)));
        out.extend(self.pair_holes.iter().cloned());
        out
    }

    /// The board's holes that are still where they were after `moved`.
    fn still<'a>(&'a self, moved: &Pushed) -> impl Iterator<Item = &'a Drill> {
        let gone: HashSet<Id> = moved.items.iter().map(|&i| self.board.items[i].id).collect();
        self.ix.world.holes.iter().filter(move |h| !matches!(&h.key, ItemRef::Item(id) if gone.contains(id)))
    }

    /// The hole of free board item `id`.
    pub(crate) fn board_hole(&self, id: Id) -> Option<&Drill> {
        self.ix.world.holes.iter().find(|h| h.key == ItemRef::Item(id))
    }

    /// The hole that `new` would come too close to. A board hole never clashes with itself.
    pub(crate) fn hole_clash(&self, new: &Drill, moved: &Pushed) -> Option<HoleClash> {
        let placed = self.new_holes(moved);
        self.ix.world.hole_clash(new, self.still(moved).chain(&placed).filter(|h| h.key != new.key || h.key == ItemRef::Item(Id::default())))
    }

    /// Whether a plated hole of our net already joins our layer to `to` at `at`: in the hole or
    /// anywhere on its copper.
    pub(crate) fn joined_at(&self, at: Point, to: usize, moved: &Pushed) -> bool {
        let Some(net) = self.net else { return false };
        let spans = |h: &Drill| [self.layer, to].iter().all(|l| (h.span.0..=h.span.1).contains(l));
        let probe = Shape::capsule(at, at, 0);
        // What has copper of our net here on a layer.
        let here = |l: usize| -> Vec<&ItemRef> {
            let near = self.ix.near(l, Rect::new(at, at)).map(|i| &self.ix.obs[i]);
            near.filter(|o| o.net == Some(net) && distance(&probe, &o.shape).0 <= 0.0).filter_map(|o| o.key.as_ref()).collect()
        };
        let (from, onto) = (here(self.layer), here(to));
        let board = !from.is_empty() && self.still(moved).any(|h| h.plated && h.net == Some(net) && spans(h) && from.contains(&&h.key) && onto.contains(&&h.key));
        let was_moved = moved.list.iter().any(|(_, m)| match m {
            Moved::Via { id, at: there } => self.board_hole(*id).is_some_and(|h| {
                h.plated && h.net == Some(net) && spans(h) && self.board.items.iter().any(|i| i.id == *id && matches!(&i.kind, pcb::Kind::Via(v) if there.distance(at) <= v.diameter as f64 / 2.0))
            }),
            _ => false,
        });
        let own = self.vias.iter().any(|v| at.distance(v.at) <= v.diameter as f64 / 2.0);
        let pair = self.pair_holes.iter().any(|h| h.plated && h.net == Some(net) && spans(h) && distance(&probe, &h.geo).0 <= 0.0);
        board || was_moved || own || pair
    }

    pub(crate) fn describe_clash(&self, c: &HoleClash) -> String {
        let net = c.net.and_then(|n| self.board.net_name(n)).map(|n| format!(" ({n})")).unwrap_or_default();
        let how = if c.distance <= 0.0 { "overlap".to_string() } else { format!("be {:.3} mm from", to_mm(c.distance.round() as Coord)) };
        let whose = if c.key == ItemRef::Item(Id::default()) { "a via of this route".to_string() } else if let ItemRef::Pad { designator, pad } = &c.key { format!("{}{net}", coppercraft_drc::names::pad_name(designator, pad)) } else { format!("{}{net}", c.key) };
        format!("its hole would {how} the hole of {whose}, and the HoleToHoleClearance rule asks for {:.3} mm", to_mm(c.gap))
    }
}
