//! Tracks, arcs and vias.

use super::board::Cx;
use super::graphic::{Frame, edges};
use super::layers::names;
use super::unused::{Ends, point};
use crate::import::child_text;
use crate::sexpr::Node;
use coppercraft_model::geom::mm;
use coppercraft_model::pcb::{Edge, Item, Kind, Layer, Sides, Via, ViaMask, ViaProtection};

fn length(n: &Node, name: &str) -> i64 {
    child_text(n, name).and_then(|v| v.parse().ok()).map_or(0, mm)
}

fn flag(v: Option<&str>) -> Option<bool> {
    match v {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    }
}

/// What `(name (front yes)(back no))`, or `(name front back)` of KiCad 9, says of each side.
/// None for a side that it leaves to the board.
fn sides(n: &Node, name: &str) -> (Option<bool>, Option<bool>) {
    let Some(t) = n.find(name) else { return (None, None) };
    if t.find("front").is_some() || t.find("back").is_some() {
        return (flag(child_text(t, "front")), flag(child_text(t, "back")));
    }
    let Node::List(v) = t else { return (None, None) };
    let has = |w: &str| v.iter().skip(1).any(|c| c.text() == Some(w));
    if v.len() < 2 { (None, None) } else { (Some(has("front")), Some(has("back"))) }
}

/// Whether the plot settings cut silkscreen at solder mask openings; absent means they do not.
pub(super) fn cuts_silk(root: &Node) -> bool {
    root.find("setup").and_then(|s| s.find("pcbplotparams")).and_then(|p| child_text(p, "subtractmaskfromsilk")).is_some_and(|v| matches!(v, "yes" | "true"))
}

/// The sides on which the board's vias are covered with mask.
pub(super) fn tented(root: &Node) -> Sides {
    let Some(setup) = root.find("setup") else { return Sides { top: true, bottom: true } };
    let (front, back) = sides(setup, "tenting");
    let open = setup.find("pcbplotparams").and_then(|p| child_text(p, "viasonmask")).is_some_and(|v| matches!(v, "yes" | "true"));
    Sides { top: front.unwrap_or(!open), bottom: back.unwrap_or(!open) }
}

/// What `n` (a via, or the board's setup) says about closing the via up; None follows the board.
#[derive(Clone, Copy, Default)]
pub(super) struct Closure {
    covering: (Option<bool>, Option<bool>),
    plugging: (Option<bool>, Option<bool>),
    filling: Option<bool>,
    capping: Option<bool>,
}

impl Closure {
    fn read(n: &Node) -> Closure {
        Closure {
            covering: sides(n, "covering"),
            plugging: sides(n, "plugging"),
            filling: flag(child_text(n, "filling")),
            capping: flag(child_text(n, "capping")),
        }
    }

    /// The via's own values where it says, and the board's for the rest.
    fn with(self, board: Closure) -> Closure {
        Closure {
            covering: (self.covering.0.or(board.covering.0), self.covering.1.or(board.covering.1)),
            plugging: (self.plugging.0.or(board.plugging.0), self.plugging.1.or(board.plugging.1)),
            filling: self.filling.or(board.filling),
            capping: self.capping.or(board.capping),
        }
    }
}

/// The closure defaults of the board's setup.
pub(super) fn closure(root: &Node) -> Closure {
    root.find("setup").map(Closure::read).unwrap_or_default()
}

fn on_sides(pair: (Option<bool>, Option<bool>)) -> Sides {
    Sides { top: pair.0.unwrap_or(false), bottom: pair.1.unwrap_or(false) }
}

/// The IPC-4761 type these values describe, with `open` its mask openings and `covered` the closed sides with a cover.
fn protection(filled: bool, capped: bool, plugged: Sides, covered: Sides, open: Sides) -> Option<ViaProtection> {
    use ViaProtection::*;
    let closed = Sides { top: !open.top, bottom: !open.bottom };
    let one = |s: Sides| s.top || s.bottom;
    let both = |s: Sides| s.top && s.bottom;
    if filled {
        if capped {
            return Some(VII);
        }
        return Some(match (closed.top, closed.bottom) {
            (true, true) => VIb,
            (false, false) => V,
            _ => VIa,
        });
    }
    if capped {
        return None;
    }
    if one(plugged) {
        return Some(match (closed.top, closed.bottom) {
            (true, true) => IVb,
            (false, false) if both(plugged) => IIIb,
            (false, false) => IIIa,
            _ => IVa,
        });
    }
    one(covered).then(|| if both(covered) { IIb } else { IIa })
}

impl Cx<'_> {
    /// A `(segment ..)` or `(arc ..)`.
    pub fn track(&mut self, n: &Node, frame: &Frame, ends: &mut Ends) -> Vec<Item> {
        let uuid = child_text(n, "uuid").unwrap_or("").to_string();
        let net = self.nets.of(n);
        let who = net.map_or("no net", |n| self.nets.name(n)).to_string();
        let width = length(n, "width");
        // Both have the ends of the drawn shape of the same name.
        let line = Edge::Line { a: point(n, "start"), b: point(n, "end") };
        let edge = if n.head() == Some("arc") { edges(&as_drawn(n), &|p| frame.local(p)).pop().unwrap_or(line) } else { line };
        let locked = child_text(n, "locked") == Some("yes");
        let mut out = vec![];
        for name in names(n) {
            let Some(layer) = self.layer(name) else {
                self.notes.fab("a track on a layer that is not on the board is left out", &who);
                continue;
            };
            let grow = if layer.is_copper() { 0 } else { 2 * self.mask_margin(n) };
            let kind = match &edge {
                Edge::Line { a, b } => Kind::Track { layer, a: *a, b: *b, width: width + grow },
                Edge::Arc { arc } => Kind::Arc { layer, arc: *arc, width: width + grow },
            };
            if let (Layer::Copper(l), Some(net)) = (layer, net) {
                ends.entry((usize::from(l), net)).or_default().extend([point(n, "start"), point(n, "end")]);
            }
            let it = self.item(&uuid, kind, net.filter(|_| layer.is_copper()));
            if locked {
                self.locked.push(it.id);
            }
            out.push(it);
        }
        out
    }

    /// What is done to the hole of a pad or via after its first drilling, which has no place here.
    pub fn hole_losses(&mut self, n: &Node, who: &str) {
        if n.find("backdrill").or_else(|| n.find("tertiary_drill")).is_some() {
            self.notes.fab("a backdrill is left out, so its hole stays plated all the way", who);
        }
        if n.find("front_post_machining").or_else(|| n.find("back_post_machining")).is_some() {
            self.notes.fab("a hole's counterbore or countersink is left out", who);
        }
    }

    pub fn via(&mut self, n: &Node) -> Option<Item> {
        let uuid = child_text(n, "uuid").unwrap_or("").to_string();
        let net = self.nets.of(n);
        let at = point(n, "at");
        let who = format!("{} at {}, {} mm", net.map_or("no net", |n| self.nets.name(n)), at.x as f64 / 1e6, -at.y as f64 / 1e6);
        let mut on: Vec<u8> = names(n).into_iter().filter_map(|l| self.copper.iter().position(|c| c == l)).map(|i| i as u8).collect();
        on.sort_unstable();
        let (Some(&from), Some(&to)) = (on.first(), on.last()) else {
            self.notes.fab("a via on layers that are not on the board is left out", &who);
            return None;
        };
        let (front, back) = sides(n, "tenting");
        let open = Sides { top: !front.unwrap_or(self.tented.top), bottom: !back.unwrap_or(self.tented.bottom) };
        let own = Closure::read(n).with(self.closure);
        // KiCad's mask follows the tenting alone, so a cover over an open side is not type II.
        let covered = on_sides(own.covering);
        let covered = Sides { top: covered.top && !open.top, bottom: covered.bottom && !open.bottom };
        let protection = protection(own.filling.unwrap_or(false), own.capping.unwrap_or(false), on_sides(own.plugging), covered, open);
        if own.capping.unwrap_or(false) && !own.filling.unwrap_or(false) {
            self.notes.fab("a via to be capped is a plain via here; tell your fab", &who);
        }
        if n.find("padstack").is_some() {
            self.notes.fab("a via with a size for each layer has its outer size on all of them", &who);
        }
        self.hole_losses(n, &who);
        let locked = child_text(n, "locked") == Some("yes");
        let diameter = length(n, "size");
        let via = Via { at, diameter, hole: length(n, "drill"), from: Layer::Copper(from), to: Layer::Copper(to), mask: ViaMask { open, expansion: None, protection } };
        let item = self.item(&uuid, Kind::Via(via), net);
        if locked {
            self.locked.push(item.id);
        }
        if let Some(mut u) = self.may_be_unused(n, None, at, diameter / 2, net, &who) {
            u.id = item.id;
            u.free.retain(|l| (usize::from(from)..=usize::from(to)).contains(l));
            self.unused.push(u);
        }
        Some(item)
    }
}

/// A track's `(arc ..)` under the name a drawn arc has.
fn as_drawn(n: &Node) -> Node {
    let Node::List(v) = n else { return n.clone() };
    let mut v = v.clone();
    v[0] = Node::Atom("gr_arc".into());
    Node::List(v)
}
