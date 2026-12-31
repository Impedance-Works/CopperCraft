//! Pads and vias with `remove_unused_layers`: KiCad leaves out their copper on layers where nothing
//! joins them. A file says which zone layers it keeps in `zone_layer_connections`; an older one has
//! no list, and then the stored fill tells.

use super::board::Cx;
use crate::import::{child_text, num};
use crate::sexpr::Node;
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::outline::{at_edge, contains};
use coppercraft_model::pcb::{Item, Kind, Layer, NetId, Stripped};
use std::collections::HashMap;

/// A pad or via that may have no copper on the inner layers `free`.
pub(super) struct Unused {
    pub id: Id,
    pub pad: Option<String>,
    pub net: Option<NetId>,
    pub at: Point,
    /// What a track must end in to join it.
    pub reach: Coord,
    pub free: Vec<usize>,
    /// The file has no list of the layers that zones join it on.
    pub unlisted: bool,
}

/// The inner copper layers that `n` may have no copper on; None when it keeps them all.
fn free(n: &Node, copper: &[String]) -> Option<Vec<usize>> {
    let on = n.find("remove_unused_layers").is_some_and(|r| r.arg(0).is_none_or(|v| v == "yes"));
    let kept = |name: &str| n.find("zone_layer_connections").is_some_and(|z| matches!(z, Node::List(v) if v.iter().skip(1).any(|c| c.text() == Some(name))));
    on.then(|| (1..copper.len().saturating_sub(1)).filter(|i| !kept(&copper[*i])).collect())
}

/// Where tracks end, by copper layer and net.
pub(super) type Ends = HashMap<(usize, NetId), Vec<Point>>;

impl Cx<'_> {
    pub fn may_be_unused(&mut self, n: &Node, pad: Option<String>, at: Point, reach: Coord, net: Option<NetId>, who: &str) -> Option<Unused> {
        let free = free(n, &self.copper)?;
        if child_text(n, "keep_end_layers") != Some("yes") && n.find("keep_end_layers").is_none_or(|k| k.arg(0).is_some()) {
            self.notes.note("a pad or via that has no copper on the outer layers where nothing joins it has it here", who);
        }
        (!free.is_empty()).then_some(Unused { id: Id::default(), pad, net, at, reach, free, unlisted: n.find("zone_layer_connections").is_none() })
    }

    /// The pads and vias with copper left out, once all tracks and fills are read.
    pub fn stripped(&self, tracks: &Ends, items: &[Item]) -> Vec<Stripped> {
        let mut out: Vec<Stripped> = vec![];
        for u in &self.unused {
            let joined = |l: usize| u.net.and_then(|n| tracks.get(&(l, n))).is_some_and(|e| e.iter().any(|p| p.distance(u.at) <= u.reach as f64));
            let filled = |l: usize| u.unlisted && items.iter().any(|i| fills(i, u, Layer::Copper(l as u8)));
            let layers: Vec<_> = u.free.iter().filter(|l| !joined(**l) && !filled(**l)).map(|l| Layer::Copper(*l as u8)).collect();
            // Pads of one name in a part are told apart by nothing: they keep what any of them has.
            match out.iter_mut().find(|s| u.pad.is_some() && s.id == u.id && s.pad == u.pad) {
                Some(s) => s.layers.retain(|l| layers.contains(l)),
                None => out.push(Stripped { id: u.id, pad: u.pad.clone(), layers }),
            }
        }
        out.retain(|s| !s.layers.is_empty());
        out
    }
}

/// Whether the stored fill of a zone of its net reaches the pad or via on `layer`.
fn fills(item: &Item, u: &Unused, layer: Layer) -> bool {
    let Kind::Pour(pour) = &item.kind else { return false };
    item.net.or(pour.net) == u.net && u.net.is_some() && pour.layer == layer && pour.fill.iter().any(|f| {
        let inside = contains(&f.outline, u.at) && !f.holes.iter().any(|h| contains(h, u.at));
        inside || std::iter::once(&f.outline).chain(&f.holes).any(|ring| at_edge(ring, u.at, u.reach))
    })
}

/// The point of an `(at x y)`, `(start x y)` or `(end x y)`.
pub(super) fn point(n: &Node, name: &str) -> Point {
    n.find(name).map_or(Point::ZERO, |p| crate::import::fp((num(p, 0), num(p, 1))))
}
