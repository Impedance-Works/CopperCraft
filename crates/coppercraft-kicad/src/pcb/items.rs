//! What is on the board itself, as KiCad's nodes.

use super::*;
use std::cell::RefCell;

/// Writes the items of `b` that are not in a part.
pub(crate) struct BoardItems<'a> {
    lm: LayerMap,
    nets: Nets<'a>,
    removed: &'a NoPad<'a>,
    pours: coppercraft_pour::Settings,
    claims: Vec<Id>,
    locked: std::collections::HashSet<Id>,
    /// The points arc ends are moved onto, for a board written whole.
    corners: Option<RefCell<tidy::Corners>>,
}

impl<'a> BoardItems<'a> {
    /// `names` are KiCad's names of our nets, and `removed` gives the layers a via or pad has no shape on.
    pub fn new(lm: &'a LayerMap, b: &'a Board, names: &'a HashMap<String, String>, removed: &'a NoPad<'a>) -> BoardItems<'a> {
        BoardItems { lm: lm.for_board(b), nets: Nets { board: b, names }, removed, pours: coppercraft_pour::Settings::from_board(b), claims: coppercraft_pour::claim_order(b), locked: b.locked.iter().map(|l| l.id).collect(), corners: None }
    }

    /// Arc ends go onto the tracks, vias and pads of `b` they are within rounding of.
    pub fn join_arcs(mut self, b: &Board) -> BoardItems<'a> {
        self.corners = Some(RefCell::new(tidy::Corners::of(b)));
        self
    }

    /// The nodes of `it`, with ids made from `s`. A pad by itself is called H and its place `i` in the list.
    pub fn nodes(&self, it: &Item, i: usize, s: &str) -> Vec<Node> {
        let (lm, nets) = (&self.lm, &self.nets);
        let mut out = vec![];
        let lock = |n: Node| if self.locked.contains(&it.id) { n.child(node("locked").atom("yes")) } else { n };
        let net = nets.id(it.net).map(|(id, _)| id).unwrap_or(0);
        match &it.kind {
            // KiCad has tracks on copper only. It drops them from any other layer without a word.
            Kind::Track { layer, a, b: e, width } if !on_copper(lm, *layer) => {
                out.push(lock(line_node("gr", &frame_pt, [*a, *e], *width, &lm.name(*layer, false), s)));
            }
            Kind::Arc { layer, arc, width } if !on_copper(lm, *layer) => {
                out.push(lock(arc_node("gr", &frame_pt, arc, *width, &lm.name(*layer, false), s)));
            }
            Kind::Track { layer, a, b: e, width } => {
                out.push(lock(
                    node("segment")
                        .child(xyn("start", frame_pt(*a)))
                        .child(xyn("end", frame_pt(*e)))
                        .child(node("width").num(mm(*width)))
                        .child(node("layer").str(&lm.name(*layer, false)))
                        .child(node("net").int(net))
                        .child(node("uuid").str(&uuid(s))),
                ));
            }
            Kind::Arc { layer, arc, width } => {
                let l = lm.name(*layer, false);
                let arcs: Vec<Arc> = if arc.is_circle() {
                    vec![
                        Arc { sweep: 180.0, ..*arc },
                        Arc { start: arc.start + 180.0, sweep: 180.0, ..*arc },
                    ]
                } else {
                    vec![*arc]
                };
                for (k, a) in arcs.iter().enumerate() {
                    let [st, m, e] = tx(a);
                    let [st, e] = self.corners.as_ref().map_or([st, e], |c| c.borrow_mut().ends(st, e));
                    out.push(lock(
                        node("arc")
                            .child(xyn("start", frame_pt(st)))
                            .child(xyn("mid", frame_pt(m)))
                            .child(xyn("end", frame_pt(e)))
                            .child(node("width").num(mm(*width)))
                            .child(node("layer").str(&l))
                            .child(node("net").int(net))
                            .child(node("uuid").str(&uuid(&format!("{s}/{k}")))),
                    ));
                }
            }
            Kind::Via(v) => {
                let mut vn = node("via");
                let pads = (self.removed)(it.id, v.at, None);
                let stack = (!pads.thermal.is_empty()).then(|| {
                    node("padstack").child(node("mode").atom("custom")).children(lm.copper.iter().skip(1).map(|(layer, name, ..)| {
                        node("layer").str(name).child(node("size").num(mm(pads.diameter(*layer).unwrap_or(v.diameter))))
                    }))
                });
                let through = lm.is_through(v.from, v.to);
                if !through {
                    let top = |l: Layer| lm.name(l, false) == "F.Cu";
                    let bot = |l: Layer| lm.name(l, false) == "B.Cu";
                    let outer = top(v.from) || bot(v.from) || top(v.to) || bot(v.to);
                    vn = vn.atom(if outer { "blind" } else { "buried" });
                }
                let (a, z) = (lm.name(v.from, false), lm.name(v.to, false));
                out.push(lock(
                    vn.child(at(mm(v.at.x), -mm(v.at.y)))
                        .child(node("size").num(mm(v.diameter)))
                        .child(node("drill").num(mm(v.hole)))
                        .child(if through { node("layers").str("F.Cu").str("B.Cu") } else { node("layers").str(&a).str(&z) })
                        .children(via_tenting(v))
                        .children(removed_pads(lm, &pads.off))
                        .children(stack)
                        .child(node("net").int(net))
                        .child(node("uuid").str(&uuid(s))),
                ));
            }
            Kind::Pad(p) => out.push(free_pad(lm, nets, p, it.net, i + 1, s, &(self.removed)(it.id, p.at, None))),
            Kind::Fill { layer, a, b: e, angle } => {
                let p: Vec<_> = fill_corners(*a, *e, *angle).iter().map(|&q| frame_pt(q)).collect();
                out.push(lock(netted(poly_node("gr_poly", &p, &lm.name(*layer, false), true, 0, s), net, on_copper(lm, *layer))));
            }
            Kind::Region { layer, polygon, kind } => {
                match kind {
                    RegionKind::Copper | RegionKind::Teardrop => {
                        // Holes are cut out of the fill: filling them in could short nets.
                        let p: Vec<_> = bridged(polygon).iter().map(|&q| frame_pt(q)).collect();
                        out.push(lock(netted(poly_node("gr_poly", &p, &lm.name(*layer, false), true, 0, s), net, on_copper(lm, *layer))));
                    }
                    RegionKind::Cutout | RegionKind::KeepOut => {
                        let kept = lm.kept_out(None, it.id, *kind);
                        let area = if *kind == RegionKind::KeepOut && !kept.is_empty() {
                            nets.id(it.net).map(|(_, name)| name).filter(|name| keepout_rule_net_ok(name)).map(|_| keepout_area_name(it.id))
                        } else {
                            None
                        };
                        out.push(keepout_zone(lm, *layer, false, &bridged(polygon), kept, area.as_deref(), s));
                    }
                    RegionKind::BoardCutout => {
                        let p: Vec<_> = polygon.outline.iter().map(|&q| frame_pt(q)).collect();
                        out.push(poly_node("gr_poly", &p, "Edge.Cuts", false, 50_000, s));
                    }
                }
            }
            Kind::Text(t) => {
                let l = lm.text_name(t.layer, false);
                let (at, angle, effects) = text_effects(coppercraft_shapes::font::cell_corner(t), t.height, t.wide(), t.stroke, t.angle, t.mirror);
                let (x, y) = frame_pt(at);
                out.push(
                    node("gr_text")
                        .str(&t.text)
                        .child(at_angle(x, y, angle))
                        .child(node("layer").str(&l))
                        .child(node("uuid").str(&uuid(s)))
                        .child(effects),
                );
            }
            Kind::Pour(p) => {
                let mut p = p.clone();
                if p.net.is_none() {
                    p.net = it.net;
                }
                let priority = self.claims.iter().rev().position(|id| *id == it.id).unwrap_or(0);
                out.push(lock(zone_node(lm, nets, &p, priority, &self.pours, s)));
            }
            Kind::Dimension(_) => {}
        }
        out
    }
}

/// A copper shape with its net, without which KiCad calls a pour of that net too close to it.
fn netted(shape: Node, net: i64, copper: bool) -> Node {
    if net != 0 && copper { shape.child(node("net").int(net)) } else { shape }
}

/// A pad on the board by itself (a mounting hole) is a one-pad footprint in KiCad.
fn free_pad(lm: &LayerMap, nets: &Nets, pad: &Pad, net: Option<NetId>, number: usize, seed: &str, removed: &PadLayers) -> Node {
    let frame = Frame::placed(Placement { at: pad.at, rotation: 0.0, mirror: false });
    let local = Pad { at: Point::ZERO, ..pad.clone() };
    let name = if pad.hole.as_ref().is_some_and(|h| !h.plated) { "MountingHole" } else { "Pad" };
    let (x, y) = frame_pt(pad.at);
    // In a new file it has no library, as its one pad is all there is of it.
    let lib = if lm.tidy() { name.to_string() } else { format!("Coppercraft:{name}") };
    let attr = if lm.tidy() { node("attr").atom("board_only") } else { node("attr") };
    // KiCad adds these two when it saves a footprint without them.
    let empty = |field_name: &str, id: &str| lm.tidy().then(|| field(field_name, "", "F.Fab", true, &format!("{seed}/{id}"), false));
    node("footprint")
        .str(&lib)
        .child(node("layer").str("F.Cu"))
        .child(node("uuid").str(&uuid(seed)))
        .child(at_angle(x, y, 0.0))
        .child(field("Reference", &format!("H{number}"), "F.SilkS", true, &format!("{seed}/ref"), false))
        .child(field("Value", name, "F.Fab", true, &format!("{seed}/val"), false))
        .children(empty("Datasheet", "ds"))
        .children(empty("Description", "desc"))
        .child(attr.atom("exclude_from_pos_files").atom("exclude_from_bom"))
        .child(pad_node(lm, &frame, Some(nets), &local, net, seed, removed))
        .child(node("embedded_fonts").atom("no"))
}
