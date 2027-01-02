//! Board and footprint output.

use crate::layers::{FIXED_LAYERS, LayerMap};
use crate::sexpr::{Node, node};
use crate::slit::bridged;
use crate::netcopper;
use crate::save::merge::ten;
use crate::tidy;
use crate::util::*;
use coppercraft_model::geom::{Arc, Coord, Placement, Point};
use crate::models::Written;
use coppercraft_model::expansion::{Expansions, MASK_GROWTH, PASTE_GROWTH};
use coppercraft_model::{Id, param};
use coppercraft_pour::{Holed, Rings};
use coppercraft_shapes::{Copper, PadOn, Place, slot_length};
use coppercraft_model::pcb::{
    Board, Component, Edge, Expansion, Footprint, Item, KeptOut, Kind, Layer, NetId, Pad, PadShape, Pour, RegionKind, RuleKind, Via, ViaProtection,
};
use std::collections::HashMap;

mod items;

pub(crate) use items::BoardItems;

/// Maps footprint-frame points of one footprint to KiCad's local frame (Y down, unrotated
/// footprint axes). In a library the footprint is unplaced; on a board the placement is baked in
/// (mirrored geometry for the bottom side) and the footprint keeps only its rotation.
pub struct Frame {
    place: Placement,
    pub flip: bool,
}

impl Frame {
    pub fn library() -> Frame {
        Frame { place: Placement::default(), flip: false }
    }
    pub fn placed(p: Placement) -> Frame {
        Frame { place: p, flip: p.mirror }
    }
    /// The footprint's orientation as KiCad stores it. A bottom footprint is flipped top to bottom
    /// in KiCad (local Y negated), which is our left-to-right mirror turned half a revolution.
    pub fn orientation(&self) -> f64 {
        if self.place.mirror { norm_angle(self.place.rotation + 180.0) } else { norm_angle(self.place.rotation) }
    }
    pub fn pt(&self, p: Point) -> (f64, f64) {
        let w = self.place.apply(p);
        let l = (w - self.place.at).rotated(-self.orientation());
        (mm(l.x), -mm(l.y))
    }
    /// An angle of the footprint's frame as KiCad writes it for pads and text: in the board.
    pub fn angle(&self, a: f64) -> f64 {
        norm_angle(if self.place.mirror { -a } else { a } + self.orientation())
    }
}

fn stroke(w: Coord) -> Node {
    node("stroke").child(node("width").num(mm(w))).child(node("type").atom("solid"))
}

fn xyn(name: &str, p: (f64, f64)) -> Node {
    node(name).num(p.0).num(p.1)
}

fn tx(a: &Arc) -> [Point; 3] {
    [a.start_point(), a.mid_point(), a.end_point()]
}

pub struct Nets<'a> {
    pub board: &'a Board,
    /// Our net names to the names KiCad calls them by.
    pub names: &'a HashMap<String, String>,
}

impl Nets<'_> {
    fn id(&self, n: Option<NetId>) -> Option<(i64, String)> {
        let n = n?;
        let name = self.board.net_name(n)?;
        let name = self.names.get(name).cloned().unwrap_or_else(|| name.to_string());
        Some((n.0 as i64 + 1, name))
    }
}

/// The kind of pad and the layers it is on: its copper, the mask openings on the sides it is not
/// tented on, and paste for one without a hole. A pad on any other layer is a shape drawn there.
/// `copper` names the layers a non-plated one has copper on, as KiCad would put it on all of them.
fn pad_layers(lm: &LayerMap, pad: &Pad, flip: bool, copper: Vec<String>) -> (&'static str, Vec<String>) {
    let covered = |side: usize| pad.expansion.tented.on(side, flip);
    let through = pad.hole.is_some() || pad.layer == Layer::MultiLayer;
    if through {
        let bare = pad.hole.as_ref().is_some_and(|h| !h.plated);
        let mask = match (covered(0), covered(1)) {
            (false, false) => Some("*.Mask"),
            (false, true) => Some("F.Mask"),
            (true, false) => Some("B.Mask"),
            (true, true) => None,
        };
        let copper = if bare && (1..lm.copper.len()).contains(&copper.len()) { copper } else { vec!["*.Cu".into()] };
        (if bare { "np_thru_hole" } else { "thru_hole" }, copper.into_iter().chain(mask.map(String::from)).collect())
    } else {
        let on = lm.name(pad.layer, flip);
        let (side, mask, paste) = match on.as_str() {
            "F.Cu" => (0, "F.Mask", "F.Paste"),
            "B.Cu" => (1, "B.Mask", "B.Paste"),
            _ => return ("smd", vec![on]),
        };
        let mask = (!covered(side)).then(|| mask.into());
        let paste = (!(lm.tidy() && tidy::no_paste(pad))).then(|| paste.into());
        ("smd", [on].into_iter().chain(mask).chain(paste).collect())
    }
}

/// KiCad's name for a pad's shape, its size (its hole's when it has none) and its corners.
fn pad_shape(pad: &Pad, shape: PadShape, size: Point) -> (&'static str, Node, Vec<Node>) {
    let (name, corners) = match shape {
        PadShape::Round => (if size.x == size.y { "circle" } else { "oval" }, vec![]),
        PadShape::Rect => ("rect", vec![]),
        PadShape::Octagon => (
            "roundrect",
            vec![
                node("roundrect_rratio").num(0.0),
                node("chamfer_ratio").num(0.29),
                node("chamfer").atom("top_left").atom("top_right").atom("bottom_left").atom("bottom_right"),
            ],
        ),
        PadShape::RoundRect(pct) => ("roundrect", vec![node("roundrect_rratio").num((pct as f64 / 200.0).min(0.5))]),
    };
    let (w, h) = (mm(size.x), mm(size.y));
    let (w, h) = if w <= 0.0 || h <= 0.0 {
        pad.hole.as_ref().map_or((w.max(0.1), h.max(0.1)), |hl| (mm(hl.diameter), mm(hl.diameter)))
    } else {
        (w, h)
    };
    (name, node("size").num(w).num(h), corners)
}

/// A pad, its shape `removed` from those layers. A bare hole is written as KiCad's own are, a round
/// pad of its size on every layer: it gets no copper from KiCad, but does get its mask opening.
fn pad_node(lm: &LayerMap, frame: &Frame, nets: Option<&Nets>, pad: &Pad, item_net: Option<NetId>, seed: &str, removed: &PadLayers) -> Node {
    let stack = Copper(lm.copper.iter().map(|c| c.0).collect());
    let mut on: Vec<PadOn> = stack.pad(pad, Place::at(frame.place)).collect();
    on.sort_by_key(|o| o.at);
    let copper: Vec<_> = on.iter().filter(|o| stack.has_pad(pad, o, &removed.off)).map(|o| lm.copper[o.at].1.clone()).collect();
    let bare = pad.hole.as_ref().filter(|h| !h.plated && copper.is_empty()).map(|h| (PadShape::Round, Point { x: slot_length(h), y: h.diameter }));
    if let Some((shape, size)) = bare {
        on.iter_mut().for_each(|o| (o.shape, o.size) = (shape, size));
    }
    let (kind, layers) = pad_layers(lm, pad, frame.flip, copper);
    let looks = |o: &PadOn| (o.shape, o.size);
    let front = if kind == "smd" { (pad.shape, pad.size) } else { looks(&on[0]) };
    let (shape, size, corners) = pad_shape(pad, front.0, front.1);
    let (x, y) = frame.pt(pad.at);
    let mut n = node("pad").str(&pad.name).atom(kind).atom(shape).child(at_angle(x, y, frame.angle(pad.angle)));
    n = n.child(size);
    if let Some(hl) = &pad.hole {
        let d = mm(hl.diameter);
        n = n.child(match hl.slot.filter(|s| *s > hl.diameter) {
            Some(len) => node("drill").atom("oval").num(mm(len)).num(d),
            None => node("drill").num(d),
        });
    }
    let mut ln = node("layers");
    for l in &layers {
        ln = ln.str(l);
    }
    n = n.child(ln).children(corners);
    if kind != "smd" && (!removed.thermal.is_empty() || on.iter().any(|o| looks(o) != front)) {
        let layer = |name: &str, (shape, size): (PadShape, Point)| {
            let (shape, size, corners) = pad_shape(pad, shape, size);
            node("layer").str(name).child(node("shape").atom(shape)).child(size).children(corners)
        };
        let stack = node("padstack");
        n = n.child(if removed.thermal.is_empty() {
            let inner = if on.len() > 2 { looks(&on[1]) } else { front };
            stack.child(node("mode").atom("front_inner_back")).child(layer("Inner", inner)).child(layer("B.Cu", looks(&on[on.len() - 1])))
        } else {
            stack.child(node("mode").atom("custom")).children(on.iter().skip(1).map(|o| {
                let (id, name, ..) = &lm.copper[o.at];
                let form = removed.diameter(*id).map_or_else(|| looks(o), |d| (PadShape::Round, Point { x: d, y: d }));
                layer(name, form)
            }))
        });
    }
    if let (Some(nets), Some((id, name))) = (nets, nets.and_then(|n| n.id(pad.net.or(item_net)))) {
        let _ = nets;
        n = n.child(node("net").int(id).str(&name));
    }
    if let Some(m) = pad.expansion.mask {
        n = n.child(node("solder_mask_margin").num(mm(m)));
    }
    if let Some(m) = pad.expansion.paste.filter(|_| kind != "smd" || !(lm.tidy() && tidy::no_paste(pad))) {
        n = n.child(node("solder_paste_margin").num(mm(m)));
    }
    n = n.child(node("uuid").str(&uuid(seed)));
    if kind == "thru_hole" { n.children(removed_pads(lm, &removed.off)) } else { n }
}

fn poly_node(head: &str, points: &[(f64, f64)], layer: &str, filled: bool, w: Coord, seed: &str) -> Node {
    node(head)
        .child(pts(points))
        .child(stroke(w))
        .child(node("fill").atom(if filled { "yes" } else { "no" }))
        .child(node("layer").str(layer))
        .child(node("uuid").str(&uuid(seed)))
}

/// A line drawn in a footprint (`of` is `fp`) or on the board (`gr`), its points placed by `place`.
fn line_node(of: &str, place: &dyn Fn(Point) -> (f64, f64), [a, b]: [Point; 2], w: Coord, layer: &str, seed: &str) -> Node {
    node(&format!("{of}_line"))
        .child(xyn("start", place(a)))
        .child(xyn("end", place(b)))
        .child(stroke(w))
        .child(node("layer").str(layer))
        .child(node("uuid").str(&uuid(seed)))
}

/// The same for an arc, or a circle when it goes all the way round.
fn arc_node(of: &str, place: &dyn Fn(Point) -> (f64, f64), arc: &Arc, w: Coord, layer: &str, seed: &str) -> Node {
    arc_node_at(of, place, arc, [arc.start_point(), arc.end_point()], w, layer, seed)
}

/// The same, with its ends moved onto the corners its neighbours end on.
fn arc_node_at(of: &str, place: &dyn Fn(Point) -> (f64, f64), arc: &Arc, ends: [Point; 2], w: Coord, layer: &str, seed: &str) -> Node {
    let shape = if arc.is_circle() {
        let edge = Point { x: arc.centre.x + arc.radius, y: arc.centre.y };
        node(&format!("{of}_circle"))
            .child(xyn("center", place(arc.centre)))
            .child(xyn("end", place(edge)))
            .child(stroke(w))
            .child(node("fill").atom("no"))
    } else {
        node(&format!("{of}_arc")).child(xyn("start", place(ends[0]))).child(xyn("mid", place(arc.mid_point()))).child(xyn("end", place(ends[1]))).child(stroke(w))
    };
    shape.child(node("layer").str(layer)).child(node("uuid").str(&uuid(seed)))
}

pub(crate) fn fill_corners(a: Point, b: Point, angle: f64) -> [Point; 4] {
    let c = Point { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    let (hx, hy) = ((b.x - a.x).abs() / 2, (b.y - a.y).abs() / 2);
    [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].map(|(x, y)| Point { x, y }.rotated(angle) + c)
}

/// Our board text starts at its lower left corner, or its lower right when mirrored (it runs the
/// other way); KiCad centres text unless told otherwise. Where it would read upside down the
/// Gerbers turn it 180 degrees in place (`font::board_text`), so here the angle turns and the
/// anchor moves to the opposite corner. Returns the point, the angle and the effects to write.
fn text_effects(at: Point, height: Coord, width: Coord, stroke_w: Coord, angle: f64, mirror: bool) -> (Point, f64, Node) {
    let reads = norm_angle(if mirror { -angle } else { angle }).round();
    let turned = reads > 90.0 && reads <= 270.0;
    let h = if height > 0 { height } else { 1_000_000 };
    let w = if width > 0 { width } else { h };
    let t = if stroke_w > 0 { stroke_w } else { h * 3 / 20 };
    let e = node("effects").child(node("font").child(node("size").num(mm(h)).num(mm(w))).child(node("thickness").num(mm(t))));
    let (x, y) = if turned { ("right", "top") } else { ("left", "bottom") };
    let mut justify = node("justify").atom(x).atom(y);
    if mirror {
        justify = justify.atom("mirror");
    }
    // KiCad's letters start a little way from the point.
    let off = crate::project::text::inset(h, w, t, if turned { -1 } else { 1 });
    let off = Point { x: if mirror { -off.x } else { off.x }, y: off.y.abs() };
    (at - off.rotated(angle), norm_angle(if turned { angle + 180.0 } else { angle }), e.child(justify))
}

/// Items with each dimension replaced by the lines and text it draws (KiCad gets them as graphics),
/// and each piece of multi-layer copper by one on every copper layer, which KiCad has no layer for.
pub(crate) fn drawn<I: std::borrow::Borrow<Item>>(lm: &LayerMap, items: &[I]) -> Vec<Item> {
    items
        .iter()
        .map(|it| it.borrow())
        .flat_map(|it| match &it.kind {
            Kind::Dimension(d) => d.shapes().into_iter().map(|kind| Item { id: it.id, origin: None, net: None, kind }).collect(),
            Kind::Track { layer: Layer::MultiLayer, .. } | Kind::Arc { layer: Layer::MultiLayer, .. } | Kind::Fill { layer: Layer::MultiLayer, .. } | Kind::Region { layer: Layer::MultiLayer, kind: RegionKind::Copper | RegionKind::Teardrop, .. } => lm.copper.iter().map(|c| on_layer(it, c.0)).collect(),
            _ => vec![it.clone()],
        })
        .collect()
}

/// Whether KiCad's own layer for `layer` is copper.
fn on_copper(lm: &LayerMap, layer: Layer) -> bool {
    lm.name(layer, false).ends_with(".Cu")
}

/// `it`, drawn copper, on `to` instead.
pub(crate) fn on_layer(it: &Item, to: Layer) -> Item {
    let mut it = it.clone();
    if let Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } = &mut it.kind {
        *layer = to;
    }
    it
}

/// KiCad's setting for a via or through-hole pad with unused pad shapes removed (empty when
/// none are). KiCad works the layers out again from the copper when it refills zones; until then
/// `zone_layer_connections` names the inner layers that keep theirs.
fn removed_pads(lm: &LayerMap, removed: &[Layer]) -> Vec<Node> {
    if removed.is_empty() {
        return vec![];
    }
    let mut kept = node("zone_layer_connections");
    for (_, name, ..) in lm.copper.iter().skip(1).take(lm.copper.len().saturating_sub(2)).filter(|c| !removed.contains(&c.0)) {
        kept = kept.str(name);
    }
    vec![node("remove_unused_layers").atom("yes"), node("keep_end_layers").atom("yes"), kept]
}

/// The shapes of a dimension on the board, turned back into the part's own frame for its
/// footprint graphics. Its text reads and sits as the board shows it before it is turned back.
fn placed_dimension(it: &Item, d: &coppercraft_model::dimension::Dimension, place: &Placement) -> Vec<Item> {
    let mut placed = d.clone();
    placed.transform(place);
    placed.shapes().into_iter().map(|kind| {
        let kind = match kind {
            Kind::Track { layer, a, b, width } => Kind::Track { layer, a: place.unapply(a), b: place.unapply(b), width },
            Kind::Arc { layer, arc, width } => Kind::Arc {
                layer,
                arc: Arc {
                    centre: place.unapply(arc.centre),
                    radius: arc.radius,
                    start: if place.mirror { (180.0 + place.rotation - arc.start).rem_euclid(360.0) } else { (arc.start - place.rotation).rem_euclid(360.0) },
                    sweep: if place.mirror { -arc.sweep } else { arc.sweep },
                },
                width,
            },
            Kind::Text(mut t) => {
                let mirror = t.mirror ^ place.mirror;
                let angle = if place.mirror { (place.rotation - t.angle).rem_euclid(360.0) } else { (t.angle - place.rotation).rem_euclid(360.0) };
                (t.at, t.angle, t.mirror) = (place.unapply(t.at), angle, mirror);
                Kind::Text(t)
            }
            kind => kind,
        };
        Item { id: it.id, origin: it.origin.clone(), net: it.net, kind }
    }).collect()
}

/// Footprint graphics and pads, in `frame`; `removed` gives the layers a pad has no shape on.
/// `component` is the placed part, or none for a library's footprint.
pub fn footprint_items(
    lm: &LayerMap,
    frame: &Frame,
    component: Option<&Component>,
    nets: Option<&Nets>,
    items: &[Item],
    seed: &str,
    removed: &dyn Fn(&Pad) -> PadLayers,
) -> (Vec<Node>, bool) {
    let mut out = vec![];
    let mut has_hole = false;
    let part = component.map_or(Id(0), |c| c.id);
    let expanded: Vec<Item> = items.iter().flat_map(|it| match &it.kind {
        Kind::Dimension(d) => placed_dimension(it, d, &frame.place),
        _ => vec![it.clone()],
    }).collect();
    let items = drawn(lm, &expanded);
    let repeated = if lm.tidy() { tidy::courtyard_duplicates(&items) } else { Default::default() };
    let open = if lm.tidy() { tidy::open_courtyard(&items) } else { Default::default() };
    let courtyard = if lm.tidy() { tidy::courtyard_joins(&items, &open) } else { Default::default() };
    let joined = if lm.tidy() { netcopper::of_pads(&items) } else { vec![None; items.len()] };
    for (i, it) in items.iter().enumerate() {
        if repeated.contains(&i) {
            continue;
        }
        let s = format!("{seed}/{i}");
        let fl = frame.flip;
        let drawn_on = |l: Layer| if open.contains(&i) { lm.name(l, fl).replace("CrtYd", "Fab") } else { lm.name(l, fl) };
        if let Some(Item { kind: Kind::Pad(pad), net, .. }) = joined[i].map(|p| &items[p]) {
            out.extend(pad_shape_of(lm, frame, nets, it, pad, *net, &s));
            continue;
        }
        match &it.kind {
            Kind::Track { layer, a, b, width } => {
                let [a, b] = courtyard.get(&i).copied().unwrap_or([*a, *b]);
                out.push(line_node("fp", &|p| frame.pt(p), [a, b], *width, &drawn_on(*layer), &s));
            }
            Kind::Arc { layer, arc, width } => {
                let ends = courtyard.get(&i).copied().unwrap_or([arc.start_point(), arc.end_point()]);
                out.push(arc_node_at("fp", &|p| frame.pt(p), arc, ends, *width, &drawn_on(*layer), &s));
            }
            Kind::Pad(p) => {
                has_hole |= p.hole.is_some();
                out.push(pad_node(lm, frame, nets, p, it.net, &s, &removed(p)));
            }
            Kind::Fill { layer, a, b, angle } => {
                let pts_: Vec<_> = fill_corners(*a, *b, *angle).iter().map(|&p| frame.pt(p)).collect();
                out.push(poly_node("fp_poly", &pts_, &lm.name(*layer, fl), true, 0, &s));
            }
            Kind::Region { layer, polygon, kind } => match kind {
                // A hole through the board: KiCad cuts along a footprint's Edge.Cuts graphics.
                RegionKind::BoardCutout => {
                    let pts_: Vec<_> = polygon.outline.iter().map(|&p| frame.pt(p)).collect();
                    out.push(poly_node("fp_poly", &pts_, "Edge.Cuts", false, 50_000, &s));
                }
                // The footprint's own rule areas, which move with it. KiCad keeps their corners in
                // board coordinates, unlike the footprint's graphics and pads.
                RegionKind::Cutout | RegionKind::KeepOut => {
                    let o: Vec<Point> = bridged(polygon).iter().map(|&p| frame.place.apply(p)).collect();
                    out.push(keepout_zone(lm, *layer, fl, &o, lm.kept_out(Some(part), it.id, *kind), None, &s));
                }
                RegionKind::Copper | RegionKind::Teardrop => {
                    let pts_: Vec<_> = bridged(polygon).iter().map(|&p| frame.pt(p)).collect();
                    out.push(poly_node("fp_poly", &pts_, &lm.name(*layer, fl), true, 0, &s));
                }
            },
            Kind::Text(t) => {
                let l = lm.text_name(t.layer, fl);
                // Placed as the Gerbers place it: a part on the bottom mirrors its text and
                // turns it the other way.
                let mirror = t.mirror != frame.place.mirror;
                let angle = if frame.place.mirror { frame.place.rotation - t.angle } else { frame.place.rotation + t.angle };
                let shown = match component {
                    Some(c) if t.text.starts_with('.') => coppercraft_model::part_text::special(c, &t.text),
                    _ => t.text.clone(),
                };
                let placed = coppercraft_model::pcb::Text { at: frame.place.apply(t.at), angle, mirror, text: shown, ..t.clone() };
                let (at, angle, effects) = text_effects(coppercraft_shapes::font::cell_corner(&placed), t.height, t.wide(), t.stroke, angle, mirror);
                let (x, y) = frame.pt(frame.place.unapply(at));
                out.push(
                    node("fp_text")
                        .atom("user")
                        // `.Designator`, `.Comment` and the like read the part's fields.
                        .str(&if t.text.starts_with('.') { crate::symbols::kicad_special(&t.text, true) } else { t.text.clone() })
                        .child(at_angle(x, y, angle))
                        // Stops KiCad turning part text by its own rule.
                        .child(node("unlocked").atom("yes"))
                        .child(node("layer").str(&l))
                        .child(effects)
                        .child(node("uuid").str(&uuid(&s))),
                );
            }
            Kind::Via(_) | Kind::Pour(_) | Kind::Dimension(_) => {}
        }
    }
    (out, has_hole)
}

/// The drawn copper `it` as a further shape of `pad`, with the pad's number and net: copper only,
/// no mask opening or paste, as a drawing has none. Its anchor is a dot inside `pad`.
fn pad_shape_of(lm: &LayerMap, frame: &Frame, nets: Option<&Nets>, it: &Item, pad: &Pad, net: Option<NetId>, seed: &str) -> Option<Node> {
    let (x, y) = frame.pt(pad.at);
    let at = |p: Point| {
        let (px, py) = frame.pt(p);
        // Whole nanometres, as the difference of two is not.
        (((px - x) * 1e6).round() / 1e6, ((py - y) * 1e6).round() / 1e6)
    };
    let (layer, shape) = match &it.kind {
        Kind::Track { layer, a, b, width } => (*layer, node("gr_line").child(xyn("start", at(*a))).child(xyn("end", at(*b))).child(node("width").num(mm(*width)))),
        // A full circle's ends are one point, which no arc can say.
        Kind::Arc { layer, arc, width } if arc.is_circle() => {
            let edge = Point { x: arc.centre.x + arc.radius, y: arc.centre.y };
            (*layer, node("gr_circle").child(xyn("center", at(arc.centre))).child(xyn("end", at(edge))).child(node("width").num(mm(*width))).child(node("fill").atom("no")))
        }
        Kind::Arc { layer, arc, width } => {
            let [a, m, e] = tx(arc);
            (*layer, node("gr_arc").child(xyn("start", at(a))).child(xyn("mid", at(m))).child(xyn("end", at(e))).child(node("width").num(mm(*width))))
        }
        Kind::Fill { layer, a, b, angle } => (*layer, filled(&fill_corners(*a, *b, *angle).map(at))),
        Kind::Region { layer, polygon, .. } => (*layer, filled(&bridged(polygon).iter().map(|&p| at(p)).collect::<Vec<_>>())),
        _ => return None,
    };
    let dot = mm(pad.size.x.min(pad.size.y) / 2);
    let mut n = node("pad").str(&pad.name).atom("smd").atom("custom").child(at_angle(x, y, frame.angle(0.0))).child(node("size").num(dot).num(dot));
    n = n.child(node("layers").str(&lm.name(layer, frame.flip)));
    if let Some((id, name)) = nets.and_then(|n| n.id(pad.net.or(net))) {
        n = n.child(node("net").int(id).str(&name));
    }
    let options = node("options").child(node("clearance").atom("outline")).child(node("anchor").atom("circle"));
    Some(n.child(options).child(node("primitives").child(shape)).child(node("uuid").str(&uuid(seed))))
}

fn filled(points: &[(f64, f64)]) -> Node {
    node("gr_poly").child(pts(points)).child(node("width").num(0.0)).child(node("fill").atom("yes"))
}

pub(crate) fn field(name: &str, value: &str, layer: &str, hide: bool, seed: &str, mirror: bool) -> Node {
    let mut n = node("property").str(name).str(value).child(at_angle(0.0, 0.0, 0.0)).child(node("layer").str(layer));
    if hide {
        n = n.child(node("hide").atom("yes"));
    }
    let mut fx = node("effects").child(node("font").child(node("size").num(1.0).num(1.0)).child(node("thickness").num(0.15)));
    if mirror {
        fx = fx.child(node("justify").atom("mirror"));
    }
    n.child(node("uuid").str(&uuid(seed))).child(fx)
}

/// A `.kicad_mod` file's content for a unique footprint; `removed` as for [`footprint_items`]: KiCad
/// warns of a part on the board whose pads have the setting where the library's do not.
pub fn footprint_file(lm: &LayerMap, fp: &Footprint, name: &str, models: &Written, removed: &dyn Fn(&Pad) -> PadLayers) -> Node {
    let frame = Frame::library();
    let (items, has_hole) = footprint_items(lm, &frame, None, None, &fp.items, &format!("fp/{name}"), removed);
    node("footprint")
        .str(name)
        .child(node("version").int(20_260_206))
        .child(node("generator").str(GENERATOR))
        .child(node("generator_version").str(GENERATOR_VERSION))
        .child(node("layer").str("F.Cu"))
        .child(node("descr").str(&fp.description))
        .child(field("Reference", "REF**", "F.SilkS", false, &format!("fp/{name}/ref"), false))
        .child(field("Value", name, "F.Fab", false, &format!("fp/{name}/val"), false))
        .child(node("attr").atom(if has_hole { "through_hole" } else { "smd" }))
        .children(items)
        .children(models.nodes(fp))
        .child(node("embedded_fonts").atom("no"))
}

#[derive(Debug, Default)]
pub(crate) struct PadLayers {
    off: Vec<Layer>,
    thermal: Vec<(Layer, Coord)>,
}

impl From<Vec<Layer>> for PadLayers {
    fn from(off: Vec<Layer>) -> Self { Self { off, thermal: vec![] } }
}

impl PadLayers {
    fn diameter(&self, layer: Layer) -> Option<Coord> {
        self.thermal.iter().find(|t| t.0 == layer).map(|t| t.1)
    }
}

/// The layers a via or pad has no shape on, by its or its part's id, its place there and its name.
pub(crate) type NoPad<'a> = dyn Fn(Id, Point, Option<&str>) -> PadLayers + 'a;

/// The layers a via or pad of `b` has no shape on in KiCad: those Remove Unused Pad Shapes took it
/// off, and the planes its ring would touch. Ours clear the hole, not the ring round it.
pub fn no_pad(b: &Board, rings: &Rings, id: Id, at: Point, pad: Option<&str>) -> PadLayers {
    let key = (id, at);
    let thermal = rings.thermal.get(&key).cloned().unwrap_or_default();
    let off = b.stripped_layers(id, pad).iter().chain(rings.off.get(&key).into_iter().flatten().filter(|l| !thermal.iter().any(|t| t.0 == **l))).copied().collect();
    PadLayers { off, thermal }
}

pub(crate) fn component_node(
    lm: &LayerMap,
    nets: &Nets,
    c: &Component,
    lib_name: &str,
    fp_nick: &str,
    path: Option<&str>,
    seed: &str,
    removed: &NoPad,
    models: &Written,
) -> Node {
    let frame = Frame::placed(c.placement.xf());
    let (items, has_hole) = footprint_items(lm, &frame, Some(c), Some(nets), &c.footprint.items, seed, &|p| removed(c.id, p.at, Some(&p.name)));
    let bottom = c.placement.mirror;
    let side = if c.placement.mirror { "B.Cu" } else { "F.Cu" };
    let (silk, fab) = if c.placement.mirror { ("B.SilkS", "B.Fab") } else { ("F.SilkS", "F.Fab") };
    let value = param(&c.params, "Value").or_else(|| param(&c.params, "Comment")).unwrap_or(&c.footprint.name);
    let (x, y) = (mm(c.placement.at.x), -mm(c.placement.at.y));
    let mut n = node("footprint").str(&format!("{fp_nick}:{lib_name}"));
    if c.locked {
        n = n.child(node("locked").atom("yes"));
    }
    n = n
        .child(node("layer").str(side))
        .child(node("uuid").str(&uuid(seed)))
        .child(at_angle(x, y, frame.orientation()))
        .child(node("descr").str(&c.footprint.description))
        // Hidden: the footprint's own text is what the Gerbers plot, and it may be turned off.
        .child(field("Reference", &c.designator, silk, true, &format!("{seed}/ref"), bottom))
        .child(field("Value", value, fab, false, &format!("{seed}/val"), bottom))
        .child(field("Datasheet", "", fab, true, &format!("{seed}/ds"), bottom))
        .child(field("Description", "", fab, true, &format!("{seed}/desc"), bottom));
    if let Some(p) = path {
        n = n.child(node("path").str(p));
    }
    let mut attr = node("attr").atom(if has_hole { "through_hole" } else { "smd" });
    if !c.in_pick_and_place() {
        attr = attr.atom("exclude_from_pos_files");
    }
    if c.kind().is_some_and(|k| !k.in_bom()) {
        attr = attr.atom("exclude_from_bom");
    }
    n.child(attr)
        .children(crate::ties::all_tied(c))
        .children(items)
        .children(models.nodes(&c.footprint))
        .child(node("embedded_fonts").atom("no"))
}

/// A via's solder mask openings and how its fab closes it up.
fn via_tenting(v: &Via) -> Vec<Node> {
    let say = |name: &str, on: bool| node(name).atom(if on { "yes" } else { "no" });
    let two = |head: &str, top: bool, bottom: bool| node(head).child(say("front", top)).child(say("back", bottom));
    let tenting = || two("tenting", !v.mask.open.top, !v.mask.open.bottom);
    let Some(p) = v.mask.protection else {
        return (!v.mask.open.is_none()).then(tenting).into_iter().collect();
    };
    let mut out = vec![tenting()];
    match p {
        ViaProtection::Ia | ViaProtection::Ib => {}
        ViaProtection::IIa | ViaProtection::IIb => out.push(two("covering", !v.mask.open.top, !v.mask.open.bottom)),
        // The plug is on the closed side, or on top when the mask says nothing.
        ViaProtection::IIIa | ViaProtection::IVa => {
            let bottom = v.mask.open.top && !v.mask.open.bottom;
            out.push(two("plugging", !bottom, bottom));
        }
        ViaProtection::IIIb | ViaProtection::IVb => out.push(two("plugging", true, true)),
        ViaProtection::V | ViaProtection::VIa | ViaProtection::VIb | ViaProtection::VII => {
            out.push(node("filling").atom("yes"));
            if p == ViaProtection::VII {
                out.push(node("capping").atom("yes"));
            }
        }
    }
    out
}

/// KiCad opens the mask over every via by the board's own expansion: a warning for the open vias
/// of `b` that have another.
fn via_openings(b: &Board) -> Option<String> {
    let (wide, expansions) = (wide_expansions(b).0, Expansions::of(b));
    let mut other = b.items.iter().filter_map(|it| match &it.kind {
        Kind::Via(v) if !v.mask.open.is_none() => {
            let own = expansions.of_item(it, None).mask;
            (own.unwrap_or(MASK_GROWTH) != wide && !bares_no_copper(v, own)).then_some(v.at)
        }
        _ => None,
    });
    let first = other.next()?;
    let (n, at) = (1 + other.count(), format!("{}, {} mm", mm(first.x), mm(first.y)));
    let which = if n == 1 { format!("the via at {at} has") } else { format!("{n} vias (the first at {at}) have") };
    Some(format!("{which} a solder mask expansion other than the board's, which KiCad cannot keep: it opens the mask {} mm past every open via; change it for the whole board in KiCad's Board Setup, or cover the vias", mm(wide)))
}

/// A warning for the rings that touch a plane of another net but must stay: copper of their own net
/// needs them. KiCad's own fill clears a pad but not a via, which KiCad gives the net of the plane, and
/// on real boards it also cuts other pours apart.
fn touching(b: &Board, rings: &Rings) -> Option<String> {
    let name = |&(id, at): &Holed| match b.components.iter().find(|c| c.id == id) {
        Some(c) => {
            let pad = c.footprint.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind && p.at == at { Some(p.name.as_str()) } else { None });
            format!("{}.{}", c.designator, pad.unwrap_or_default())
        }
        None => format!("the via or pad at {}, {} mm", mm(at.x), mm(at.y)),
    };
    let (n, named) = (rings.kept.len(), rings.kept.iter().take(3).map(name).collect::<Vec<_>>().join(", "));
    let more = if n > 3 { format!(" and {} more", n - 3) } else { String::new() };
    let what = if n == 1 { "ring of 1 pad or via touches".into() } else { format!("rings of {n} pads or vias touch") };
    (n > 0).then(|| format!("the {what} a plane of another net in the KiCad board: {named}{more}. That is a short, so do not make the board from this file: make the fab files in CopperCraft. Do not count on filling the zones again in KiCad (press B): a via can stay shorted without KiCad's DRC showing it, and other connections can open"))
}

/// What `board_file` cannot write of `b`'s copper and mask: one warning per kind, naming the parts.
pub fn unwritten(b: &Board, rings: &Rings) -> Vec<String> {
    const KINDS: [&str; 2] = [
        "a via inside the footprint is left out; add it on the board in KiCad",
        "a pour inside the footprint is left out; draw it as a zone in KiCad",
    ];
    let mut named: [Vec<String>; 2] = Default::default();
    let mut note = |k: usize, who: &str| {
        if !named[k].iter().any(|n| n == who) {
            named[k].push(who.into());
        }
    };
    for c in &b.components {
        for it in &c.footprint.items {
            match &it.kind {
                Kind::Via(_) => note(0, &c.designator),
                Kind::Pour(_) => note(1, &c.designator),
                _ => {}
            }
        }
    }
    KINDS.iter().zip(named).filter(|(_, n)| !n.is_empty()).map(|(what, n)| format!("{}: {what}", n.join(", "))).chain(via_openings(b)).chain(touching(b, rings)).collect()
}

/// `priority` is KiCad's: the zone with the highest takes its area first.
fn zone_node(lm: &LayerMap, nets: &Nets, pour: &Pour, priority: usize, ps: &coppercraft_pour::Settings, seed: &str) -> Node {
    use coppercraft_pour::Connect;
    let ps = ps.with_pour(&pour.settings);
    let layer = lm.name(pour.layer, false);
    let (nid, nname) = nets.id(pour.net).unwrap_or((0, String::new()));
    let outline: Vec<_> = pour.outline.iter().map(|&p| frame_pt(p)).collect();
    let filled = !pour.fill.is_empty();
    let mut fill = node("fill");
    if filled {
        fill = fill.atom("yes");
    }
    // KiCad has one connection style per zone and always four spokes, whose angle a zone cannot
    // say (KiCad does not open a board that does); the pads' style wins.
    let (mode, gap, bridge) = match ps.pads {
        Connect::Direct => (Some("yes"), 0.5, 0.5),
        Connect::None => (Some("no"), 0.5, 0.5),
        Connect::Relief { conductor_width, air_gap, .. } => (None, mm(air_gap), mm(conductor_width)),
    };
    fill = fill.child(node("thermal_gap").num(gap)).child(node("thermal_bridge_width").num(bridge));
    fill = fill.child(node("island_removal_mode").int(if pour.remove_islands { 0 } else { 1 }));
    let mut connect = node("connect_pads");
    if let Some(m) = mode {
        connect = connect.atom(m);
    }
    connect = connect.child(node("clearance").num(mm(ps.clearance)));
    let mut z = node("zone")
        .child(node("net").int(nid))
        .child(node("net_name").str(&nname))
        .child(node("layer").str(&layer))
        .child(node("uuid").str(&uuid(seed)))
        .child(node("name").str(&pour.name))
        .child(node("hatch").atom("edge").num(0.5))
        .child(node("priority").int(priority as i64))
        .child(connect)
        .child(node("min_thickness").num(mm(ps.min_width.max(50_000))))
        .child(node("filled_areas_thickness").atom("no"))
        .child(fill)
        .child(node("polygon").child(pts(&outline)));
    for f in &pour.fill {
        let o: Vec<_> = bridged(f).iter().map(|&p| frame_pt(p)).collect();
        z = z.child(node("filled_polygon").child(node("layer").str(&layer)).child(pts(&o)));
    }
    z
}

fn frame_pt(p: Point) -> (f64, f64) {
    (mm(p.x), -mm(p.y))
}

/// The prefix of the deterministic name of a rule area written for a net-specific keepout.
pub(crate) const KEEPOUT_AREA_PREFIX: &str = "CopperCraft_Keepout_";

/// The deterministic KiCad area name of the board keepout `id`.
pub(crate) fn keepout_area_name(id: Id) -> String {
    format!("{KEEPOUT_AREA_PREFIX}{}", id.0)
}

/// The name of the custom rule that writes the net exception of the keepout `id`.
pub(crate) fn keepout_rule_name(id: Id) -> String {
    format!("CopperCraft keepout {}", id.0)
}

/// Whether a net's exported name can be compared in a KiCad custom rule without wildcards or escapes.
pub(crate) fn keepout_rule_net_ok(name: &str) -> bool {
    !name.is_empty() && !name.contains(['\'', '"', '*', '?', '\\']) && !name.contains("${")
}

/// A rule area over `outline` (board points) on `layer`, or on the other side when `flip`, that
/// keeps out the kinds of copper in `kept`. In a new file parts may sit over it, as they may here.
/// When `exception` is some area name, the zone allows all copper so KiCad's own keepout does not
/// forbid every net; a named custom rule carries the restricted kinds and the allowed net instead.
fn keepout_zone(lm: &LayerMap, layer: Layer, flip: bool, outline: &[Point], kept: &[KeptOut], exception: Option<&str>, seed: &str) -> Node {
    let o: Vec<_> = outline.iter().map(|&p| frame_pt(p)).collect();
    let (l, layers_all) = (lm.name(layer, flip), !layer.is_copper() || layer == Layer::MultiLayer);
    let exceptional = exception.is_some();
    // KiCad has one setting for both kinds of pad.
    let allow = |a: &str, of: &[KeptOut]| {
        let governed_here = !exceptional || !matches!(a, "tracks" | "vias" | "pads" | "copperpour");
        node(a).atom(if governed_here && of.iter().any(|k| kept.contains(k)) { "not_allowed" } else { "allowed" })
    };
    let mut z = node("zone").child(node("net").int(0)).child(node("net_name").str(""));
    z = if layers_all {
        let mut ln = node("layers");
        for (_, name, _, _) in &lm.copper {
            ln = ln.str(name);
        }
        z.child(ln)
    } else {
        z.child(node("layer").str(&l))
    };
    z.child(node("uuid").str(&uuid(seed)))
        .child(node("name").str(exception.unwrap_or("keepout")))
        .child(node("hatch").atom("edge").num(0.5))
        .child(node("connect_pads").child(node("clearance").num(0.0)))
        .child(node("min_thickness").num(0.2))
        .child(node("filled_areas_thickness").atom("no"))
        .child(
            node("keepout")
                .child(allow("tracks", &[KeptOut::Track]))
                .child(allow("vias", &[KeptOut::Via]))
                .child(allow("pads", &[KeptOut::SmdPad, KeptOut::ThroughPad]))
                .child(allow("copperpour", &[KeptOut::Copper]))
                // A save says of parts what it always has: all but a polygon cutout keeps them out.
                .child(allow("footprints", if lm.tidy() || kept == [KeptOut::Copper] { &[] } else { kept })),
        )
        .child(node("fill").child(node("thermal_gap").num(0.5)).child(node("thermal_bridge_width").num(0.5)))
        .child(node("polygon").child(pts(&o)))
}

fn edge_nodes(edges: &[Edge], seed: &str) -> Vec<Node> {
    tidy::joined_edges(edges).iter().enumerate().map(|(i, e)| edge_node_at(&e.edge, e.ends, 50_000, &format!("{seed}/{i}"))).collect()
}

fn edge_node_at(e: &Edge, ends: [Point; 2], width: Coord, seed: &str) -> Node {
    match e {
        Edge::Line { .. } => line_node("gr", &frame_pt, ends, width, "Edge.Cuts", seed),
        Edge::Arc { arc } => arc_node_at("gr", &frame_pt, arc, ends, width, "Edge.Cuts", seed),
    }
}

/// A line of the board's shape.
pub(crate) fn edge_node(e: &Edge, width: Coord, seed: &str) -> Node {
    match e {
        Edge::Line { a, b } => line_node("gr", &frame_pt, [*a, *b], width, "Edge.Cuts", seed),
        Edge::Arc { arc } => arc_node("gr", &frame_pt, arc, width, "Edge.Cuts", seed),
    }
}

/// Everything the board writer needs about the footprint library.
pub struct FpNames<'a> {
    pub nick: &'a str,
    /// Per (board component index) its name in the library.
    pub lib_name: &'a dyn Fn(&Component) -> String,
    /// Schematic instance path by component unique id.
    pub paths: &'a HashMap<String, String>,
    /// The same by designator: a part of a repeated sheet is R1.2 on the board and in its sheet's
    /// second instance.
    pub refs: &'a HashMap<String, String>,
    /// The fields of the symbol at each path.
    pub fields: &'a HashMap<String, Vec<(String, String)>>,
    pub models: &'a Written,
    pub rings: &'a Rings,
    /// The project's named variants, by designator.
    pub variants: &'a [(String, coppercraft_model::Variant)],
}

pub fn board_file(b: &Board, bi: usize, fpn: &FpNames, names: &HashMap<String, String>) -> Node {
    let wide = wide_expansions(b);
    let mut b = with_scoped_expansions(b, wide);
    // The library keeps a part's notch, so its name there comes from the whole footprint.
    let lib_names: Vec<String> = b.components.iter().map(|c| (fpn.lib_name)(c)).collect();
    let mut perimeter = b.outline.clone();
    let shape = coppercraft_model::planning::shape(&b);
    crate::slots::splice_regions(&mut perimeter, &shape, &mut b);
    let b = &b;
    let lm = LayerMap::new(b);
    let nets = Nets { board: b, names };
    let removed = |id: Id, at: Point, pad: Option<&str>| no_pad(b, fpn.rings, id, at, pad);
    let writer = BoardItems::new(&lm, b, names, &removed).join_arcs(b);
    let mut layers = node("layers");
    for (id, name, plane, user) in lm.declared() {
        let mut l = node("").int(id).str(&name).atom(if plane { "power" } else { "signal" });
        if let Some(u) = user {
            l = l.str(&u);
        }
        layers = layers.child(strip_head(l));
    }
    for (id, name, kind, user) in FIXED_LAYERS {
        let mut l = node("").int(*id).str(name).atom(kind);
        if let Some(u) = user {
            l = l.str(u);
        }
        layers = layers.child(strip_head(l));
    }
    for k in 1..=9i64 {
        layers = layers.child(strip_head(node("").int(37 + 2 * k).str(&format!("User.{k}")).atom("user")));
    }
    let mut n = node("kicad_pcb")
        .child(node("version").int(20_260_206))
        .child(node("generator").str(GENERATOR))
        .child(node("generator_version").str(GENERATOR_VERSION))
        .child(node("general").child(node("thickness").num(1.6)).child(node("legacy_teardrops").atom("no")))
        .child(node("paper").str("A3"))
        .child(layers)
        .child(
            node("setup")
                .child(node("pad_to_mask_clearance").num(mm(wide.0)))
                .child(node("pad_to_paste_clearance").num(mm(wide.1)))
                .child(node("pcbplotparams").child(node("subtractmaskfromsilk").atom(if b.silk_over_mask { "no" } else { "yes" }))),
        );
    for (ci, c) in b.components.iter().enumerate() {
        let path = fpn.paths.get(&c.unique_id).or_else(|| fpn.refs.get(&c.designator)).map(String::as_str);
        let seed = format!("pcb/{bi}/c/{ci}");
        let mut footprint = component_node(&lm, &nets, c, &lib_names[ci], fpn.nick, path, &seed, &removed, fpn.models);
        if let Some(symbol) = path.and_then(|p| fpn.fields.get(p)) {
            let fab = if c.placement.mirror { "B.Fab" } else { "F.Fab" };
            crate::fields::on_footprint(&mut footprint, symbol, |i, name, value| field(name, value, fab, true, &format!("{seed}/field/{i}"), c.placement.mirror));
        }
        let vars = crate::vars::board(fpn.variants, &c.designator, false);
        n = n.child(footprint.children(vars));
    }
    let holes: Vec<_> = b.cutouts.iter().enumerate()
        .filter(|(_, cut)| !crate::slots::splice(&mut perimeter, &shape, cut))
        .collect();
    n = n.children(edge_nodes(&perimeter, &format!("pcb/{bi}/edge")));
    for (k, cut) in holes {
        n = n.children(edge_nodes(cut, &format!("pcb/{bi}/cut/{k}")));
    }
    for (i, it) in drawn(&lm, &b.items).iter().enumerate() {
        n = n.children(writer.nodes(it, i, &format!("pcb/{bi}/i/{i}")));
    }
    let kicad_names: Vec<String> = b.nets.iter().map(|net| names.get(&net.name).cloned().unwrap_or_else(|| net.name.clone())).collect();
    ten(n.child(node("embedded_fonts").atom("no")), &kicad_names).expect("a board is not a net")
}

/// The board-wide solder mask and paste expansions (KiCad's pad to mask and paste clearance), from
/// rules on every object, else what our Gerbers use: a scoped rule goes on its pads.
fn wide_expansions(b: &Board) -> (Coord, Coord) {
    let wide = |k: RuleKind| coppercraft_model::rules::board_wide(&b.rules, &k).filter(|r| r.queries().0.is_all()).and_then(|r| r.length("EXPANSION")).map(|l| l.0);
    (wide(RuleKind::SolderMaskExpansion).unwrap_or(MASK_GROWTH), wide(RuleKind::PasteMaskExpansion).unwrap_or(PASTE_GROWTH))
}

/// Whether a via's mask opening ends inside its hole. A KiCad via has no mask margin of its own, it
/// opens by the board's, so such a via is written covered.
fn bares_no_copper(v: &Via, expansion: Option<Coord>) -> bool {
    v.diameter + 2 * expansion.unwrap_or(MASK_GROWTH) <= v.hole
}

/// `b` with the expansion a scoped rule gives a pad written on the pad: KiCad has no rule for it.
/// A pad that follows the board-wide value (`wide`) is left to follow it.
fn with_scoped_expansions(b: &Board, (mask, paste): (Coord, Coord)) -> Board {
    let mut out = coppercraft_model::expansion::applied(b);
    let keep = |to: &mut Item, from: &Item| {
        if let (Kind::Pad(to), Kind::Pad(from)) = (&mut to.kind, &from.kind) {
            let own = |now: Option<Coord>, was: Option<Coord>, wide: Coord, unruled: Coord| Some(now.unwrap_or(unruled)).filter(|v| was.is_some() || *v != wide);
            to.expansion = Expansion { mask: own(to.expansion.mask, from.expansion.mask, mask, MASK_GROWTH), paste: own(to.expansion.paste, from.expansion.paste, paste, PASTE_GROWTH), ..to.expansion };
        }
        if let Kind::Via(v) = &mut to.kind
            && bares_no_copper(v, v.mask.expansion)
        {
            v.mask.open = Default::default();
        }
    };
    out.items.iter_mut().zip(&b.items).for_each(|(to, from)| keep(to, from));
    for (to, from) in out.components.iter_mut().zip(&b.components) {
        to.footprint.items.iter_mut().zip(&from.footprint.items).for_each(|(to, from)| keep(to, from));
    }
    out
}

/// Layer table rows are bare lists `(0 "F.Cu" signal)`: drop the empty head.
fn strip_head(n: Node) -> Node {
    match n {
        Node::List(mut v) => {
            v.remove(0);
            Node::List(v)
        }
        o => o,
    }
}
