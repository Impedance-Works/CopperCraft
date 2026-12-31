//! Pads. A shape that is not one of ours becomes the largest simple pad that fits in it, which
//! carries the number, hole and net, with the exact shape as copper over it.

use super::board::Cx;
use super::graphic::{Frame, edges, pts_ring};
use super::layers::{names, takes_in};
use crate::import::{child_text, fill_type, num, outline, p2, stroke_of};
use crate::sexpr::Node;
use coppercraft_model::geom::{Coord, Point, Polygon, mm, pt};
use coppercraft_model::outline::{arc_band, capsule};
use coppercraft_model::pcb::{Edge, Expansion, Hole, Item, Kind, Layer, NetId, Pad, PadShape, RegionKind, Sides};

/// The margins of openings where a pad gives none: its part's or the board's.
#[derive(Clone, Copy, Default)]
pub(super) struct Margins {
    pub mask: Coord,
    pub paste: Coord,
    /// Added to the paste margin: this much of the pad's size.
    pub ratio: f64,
}

pub(super) fn number(n: &Node, name: &str) -> Option<f64> {
    child_text(n, name).and_then(|v| v.parse().ok())
}

/// The margins of `n` (a pad or footprint) over those around it.
pub(super) fn margins(n: &Node, around: Margins) -> Margins {
    Margins {
        mask: number(n, "solder_mask_margin").map_or(around.mask, mm),
        paste: number(n, "solder_paste_margin").map_or(around.paste, mm),
        ratio: number(n, "solder_paste_margin_ratio").or_else(|| number(n, "solder_paste_ratio")).unwrap_or(around.ratio),
    }
}

type Look = (PadShape, Point);

/// A pad's shape: ours, and where that is only a part of it, the copper that is the whole.
#[derive(Clone)]
struct Form {
    shape: PadShape,
    size: Point,
    /// In the pad's own frame, Y up, about its hole.
    exact: Vec<Polygon>,
    /// The middle of `exact` when a paste ratio takes a share of the length and of the width. A
    /// share of the shorter one goes all round when None.
    stretch: Option<Point>,
}

fn simple(shape: PadShape, size: Point) -> Form {
    Form { shape, size, exact: vec![], stretch: None }
}

/// The corners of a rectangle with some of them cut or round, as KiCad's chamfered pads have.
fn chamfered(size: Point, cut: f64, corners: &[&str], round: f64) -> Polygon {
    let (w, h) = (size.x as f64 / 2.0, size.y as f64 / 2.0);
    let short = w.min(h) * 2.0;
    let (c, r) = (cut * short, round.min(0.5) * short);
    let mut out = vec![];
    for (q, (name, sx, sy)) in [("top_right", 1.0, 1.0), ("top_left", -1.0, 1.0), ("bottom_left", -1.0, -1.0), ("bottom_right", 1.0, -1.0)].into_iter().enumerate() {
        let at = |x: f64, y: f64| pt((sx * x).round() as i64, (sy * y).round() as i64);
        if corners.contains(&name) {
            let (a, b) = (at(w, h - c), at(w - c, h));
            out.extend(if q % 2 == 0 { [a, b] } else { [b, a] });
        } else if r > 0.0 {
            out.extend((0..=16).map(|k| {
                let a = (q as f64 + f64::from(k) / 16.0) * std::f64::consts::FRAC_PI_2;
                pt((sx * (w - r) + r * a.cos()).round() as i64, (sy * (h - r) + r * a.sin()).round() as i64)
            }));
        } else {
            out.push(at(w, h));
        }
    }
    Polygon::new(out)
}

/// The copper of a custom pad's `(primitives ..)`, in its own frame.
fn primitives(n: &Node) -> Vec<Polygon> {
    let Some(Node::List(v)) = n.find("primitives") else { return vec![] };
    let at = |p: (f64, f64)| pt(mm(p.0), mm(-p.1));
    let mut out = vec![];
    for g in v.iter().filter(|g| g.head().is_some_and(|h| h.starts_with("gr_"))) {
        let half = mm(stroke_of(g).max(0.0)) / 2;
        // KiCad fills a pad's polygon unless told not to, unlike one that is drawn.
        let solid = !matches!(fill_type(g), "no" | "none") || g.head() == Some("gr_poly") && g.find("fill").is_none();
        let lines = edges(g, &at);
        if solid && matches!(g.head(), Some("gr_poly" | "gr_rect" | "gr_circle")) {
            let ring = if g.head() == Some("gr_poly") { pts_ring(g, &at) } else { super::outline::ring(&lines) };
            if ring.len() >= 3 {
                out.extend(coppercraft_pour::grown(&Polygon::new(ring), half));
            }
            continue;
        }
        out.extend(lines.iter().filter(|_| half > 0).flat_map(|e| match e {
            Edge::Line { a, b } => vec![Polygon::new(capsule(*a, *b, half))],
            Edge::Arc { arc } if arc.is_circle() => vec![Polygon { outline: coppercraft_model::geom::Arc { radius: arc.radius + half, ..*arc }.flatten(1_000), holes: vec![coppercraft_model::geom::Arc { radius: (arc.radius - half).max(1), ..*arc }.flatten(1_000)] }],
            Edge::Arc { arc } => vec![Polygon::new(arc_band(arc, half))],
        }));
    }
    out
}

/// The form a `(pad ..)` or a layer of its padstack describes.
fn form(n: &Node, shape: &str) -> Form {
    let s = p2(n, "size");
    let size = pt(mm(s.0), mm(s.1));
    let ratio = number(n, "roundrect_rratio").unwrap_or(0.25);
    let round = |r: f64| PadShape::RoundRect((r * 200.0).round().clamp(0.0, 100.0) as u8);
    let corners: Vec<&str> = match n.find("chamfer") {
        Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).collect(),
        _ => vec![],
    };
    match shape {
        "circle" => simple(PadShape::Round, pt(size.x, size.x)),
        "oval" => simple(PadShape::Round, size),
        "roundrect" if !corners.is_empty() => {
            let cut = number(n, "chamfer_ratio").unwrap_or(0.2);
            let less = (cut.max(ratio * 0.6) * size.x.min(size.y) as f64).round() as i64;
            Form { shape: PadShape::Rect, size: pt((size.x - less).max(1), (size.y - less).max(1)), exact: vec![chamfered(size, cut, &corners, ratio)], stretch: Some(Point::ZERO) }
        }
        "roundrect" if ratio <= 0.0 => simple(PadShape::Rect, size),
        "roundrect" => simple(round(ratio), size),
        "trapezoid" => {
            let d = p2(n, "rect_delta");
            let (dy, dx) = (mm(d.0) / 2, mm(d.1) / 2);
            let (w, h) = (size.x / 2, size.y / 2);
            // As drawn, Y up: the first number narrows one of the upright sides, the second one
            // of the level ones.
            let ring = vec![pt(-w - dx, -h - dy), pt(w + dx, -h + dy), pt(w - dx, h - dy), pt(-w + dx, h + dy)];
            Form { shape: PadShape::Rect, size: pt((size.x - 2 * dx.abs()).max(1), (size.y - 2 * dy.abs()).max(1)), exact: vec![Polygon::new(ring)], stretch: None }
        }
        "custom" => {
            let circle = n.find("options").and_then(|o| child_text(o, "anchor")) != Some("rect");
            let base = if circle { simple(PadShape::Round, pt(size.x, size.x)) } else { simple(PadShape::Rect, size) };
            Form { exact: primitives(n), ..base }
        }
        _ => simple(PadShape::Rect, size),
    }
}

/// One pad's facts while its items are made.
struct Read<'a> {
    n: &'a Node,
    frame: &'a Frame,
    who: String,
    uuid: &'a str,
    /// On the board, degrees.
    angle: f64,
    at: (f64, f64),
    layers: Vec<&'a str>,
    net: Option<NetId>,
    margins: Margins,
}

impl Read<'_> {
    /// A shape in the pad's own frame (Y up) in the footprint's.
    fn placed(&self, p: &Polygon, orientation: f64) -> Polygon {
        let at = self.frame.local(self.at);
        let turn = self.angle - orientation;
        let put = |q: &Point| {
            let r = q.rotated(turn);
            at + if self.frame.place.mirror { pt(r.x, -r.y) } else { r }
        };
        Polygon { outline: p.outline.iter().map(put).collect(), holes: p.holes.iter().map(|h| h.iter().map(put).collect()).collect() }
    }

    /// All of a pad's copper, moved by `offset`.
    fn whole(&self, f: &Form, offset: Point) -> Vec<Polygon> {
        if !f.exact.is_empty() {
            let base = self.n.find("primitives").map(|_| Polygon::new(outline(f.shape, f.size, offset, 0.0, 0)));
            return base.into_iter().chain(f.exact.iter().map(|p| Polygon { outline: p.outline.iter().map(|q| *q + offset).collect(), holes: p.holes.iter().map(|h| h.iter().map(|q| *q + offset).collect()).collect() })).collect();
        }
        vec![Polygon::new(outline(f.shape, f.size, offset, 0.0, 0))]
    }
}

impl Cx<'_> {
    /// The items of one `(pad ..)` of a part.
    pub fn pad(&mut self, n: &Node, frame: &Frame, around: Margins, part: &str, more: bool) -> Vec<Item> {
        let (kind, shape) = (n.arg(1).unwrap_or("smd"), n.arg(2).unwrap_or("rect"));
        let name = n.arg(0).unwrap_or("").to_string();
        let at = n.find("at");
        let r = Read {
            n,
            frame,
            who: if name.is_empty() { part.to_string() } else { format!("{part}.{name}") },
            uuid: child_text(n, "uuid").unwrap_or(""),
            angle: at.map_or(0.0, |a| num(a, 2)),
            at: at.map_or((0.0, 0.0), |a| (num(a, 0), num(a, 1))),
            layers: names(n),
            net: self.nets.of(n),
            margins: margins(n, around),
        };
        let mut form = form(n, shape);
        let copper: Vec<Layer> = (0..self.copper.len()).filter(|i| takes_in(&r.layers, &self.copper[*i])).map(|i| Layer::Copper(i as u8)).collect();
        if more {
            let on: Vec<Layer> = copper.iter().map(|l| frame.layer(*l)).collect();
            return self.exact_copper(&r, &form, &on);
        }
        self.pad_losses(n, &r.who);
        let (hole, turned) = drill(n, kind);
        let offset = n.find("drill").and_then(|d| d.find("offset")).map_or(Point::ZERO, |o| pt(mm(num(o, 0)), mm(-num(o, 1))));
        if offset != Point::ZERO {
            // The hole is at the pad's point and the copper beside it.
            if form.exact.is_empty() || form.stretch.is_some() {
                form.stretch = Some(offset);
            }
            form.exact = r.whole(&form, offset);
            if let Some(h) = &hole {
                let room = form.size.x.min(form.size.y) - 2 * offset.x.abs().max(offset.y.abs());
                let d = room.max(h.diameter);
                (form.shape, form.size) = (PadShape::Round, pt(d.max(h.slot.unwrap_or(0)), d));
            } else {
                (form.shape, form.size) = (PadShape::Rect, pt(1, 1));
            }
        }
        if let Some(h) = &hole
            && (form.size.x <= 0 || form.size.y <= 0)
        {
            form.size = pt(h.slot.unwrap_or(h.diameter), h.diameter);
        }
        let layer = match &copper[..] {
            _ if hole.is_some() => Layer::MultiLayer,
            [] => return self.openings(&r, &form),
            [one] => frame.layer(*one),
            many if many.len() == self.copper.len() => Layer::MultiLayer,
            many => {
                self.notes.fab("a pad with no hole that is on some of the copper layers is only on the first of them", &r.who);
                frame.layer(many[0])
            }
        };
        if layer == Layer::MultiLayer {
            let (at, reach) = (frame.place.apply(frame.local(r.at)), form.size.x.max(form.size.y) / 2);
            let unused = self.may_be_unused(n, Some(name.clone()), at, reach, r.net, &r.who);
            self.unused.extend(unused);
        }
        self.pad_says(n, &r.who, hole.is_some(), !form.exact.is_empty(), (r.net, frame.place.apply(frame.local(r.at)), copper.clone()));
        let mut out = self.copper_pad(&r, name, &form, hole, turned, layer);
        if !form.exact.is_empty() {
            let on: Vec<Layer> = if layer == Layer::MultiLayer && !copper.is_empty() && copper.len() < self.copper.len() { copper.iter().map(|l| frame.layer(*l)).collect() } else { vec![layer] };
            out.extend(self.exact_copper(&r, &form, &on));
        }
        out
    }

    /// What of a pad has no place here.
    fn pad_losses(&mut self, n: &Node, who: &str) {
        self.hole_losses(n, who);
        if n.find("padstack").is_some_and(|p| child_text(p, "mode") != Some("front_inner_back")) {
            self.notes.fab("a pad with a shape for each layer has the shape of the top one on all of them", who);
        }
        if child_text(n, "property").is_some_and(|p| p == "pad_prop_castellated") {
            self.notes.note("a castellated pad is a plain plated pad here; tell your fab", who);
        }
    }

    fn copper_pad(&mut self, r: &Read, name: String, form: &Form, hole: Option<Hole>, turned: bool, layer: Layer) -> Vec<Item> {
        let on = |l: &str| r.layers.is_empty() || takes_in(&r.layers, l);
        let mirror = r.frame.place.mirror;
        let open = Sides { top: on("F.Mask"), bottom: on("B.Mask") };
        let open = if mirror { open.swapped() } else { open };
        let through = layer == Layer::MultiLayer;
        let top = through || layer == Layer::Copper(0);
        let last = self.copper.len().saturating_sub(1) as u8;
        let bottom = through || layer == Layer::Copper(last);
        let tented = Sides { top: top && !open.top, bottom: bottom && !open.bottom };
        let own = |name: &str| number(r.n, name).map(mm);
        let size = form.size;
        // Shrinking the opening to nothing is how one is left off, by so much that it is still off
        // when the pad is made twice as large.
        let none = -size.x.max(size.y) - 1;
        let pasted = if (layer == Layer::Copper(0)) != mirror { on("F.Paste") } else { on("B.Paste") };
        let sized = r.margins.ratio != 0.0;
        let paste = if through || !pasted || sized { (!through).then_some(none) } else { own("solder_paste_margin").or((r.margins.paste != self.margins.paste).then_some(r.margins.paste)) };
        let mask = own("solder_mask_margin").or((r.margins.mask != self.margins.mask).then_some(r.margins.mask));
        let (bottom, mid) = self.stack_shapes(r);
        let turn = |s: Point| if turned { pt(s.y, s.x) } else { s };
        let mut pad = Pad {
            name,
            at: r.frame.local(r.at),
            angle: r.frame.angle(r.angle + if turned { 90.0 } else { 0.0 }),
            layer,
            shape: form.shape,
            size: turn(size),
            bottom: bottom.map(|(s, z)| (s, turn(z))),
            mid: mid.map(|(s, z)| (s, turn(z))),
            mid_layers: None,
            expansion: Expansion { mask, paste, tented },
            hole,
            net: r.net,
        };
        if mirror && pad.bottom.is_some() {
            pad.swap_sides();
            pad.expansion.tented = tented;
        }
        let mut out = vec![self.item(r.uuid, Kind::Pad(pad), r.net)];
        // Paste a through-hole pad asks for, or by a share of the pad, is drawn, and so are the
        // openings on a side that the pad's copper is not on.
        let base = Form { exact: vec![], ..form.clone() };
        let ours = |side: bool| through || (if side == mirror { layer == Layer::Copper(last) } else { layer == Layer::Copper(0) });
        for (l, side, top) in [("F.Mask", Layer::TopSolder, true), ("B.Mask", Layer::BottomSolder, false), ("F.Paste", Layer::TopPaste, true), ("B.Paste", Layer::BottomPaste, false)] {
            let drawn = !ours(top) || l.ends_with("Paste") && (through || sized);
            if drawn && takes_in(&r.layers, l) {
                out.extend(self.opening(r, &base, side));
            }
        }
        out
    }

    /// The bottom and inner shapes of a pad that has them.
    fn stack_shapes(&mut self, r: &Read) -> (Option<Look>, Option<Look>) {
        let Some(stack) = r.n.find("padstack").filter(|p| child_text(p, "mode") == Some("front_inner_back")) else { return (None, None) };
        let mut of = |name: &str| {
            let l = stack.find_all("layer").find(|l| l.arg(0) == Some(name))?;
            let f = form(l, child_text(l, "shape").unwrap_or("rect"));
            if !f.exact.is_empty() {
                self.notes.fab("a pad's shape on other layers than the top is simplified", &r.who);
            }
            Some((f.shape, f.size))
        };
        (of("B.Cu"), of("Inner"))
    }

    /// The exact copper of a pad on `layers`, with its mask and paste openings.
    fn exact_copper(&mut self, r: &Read, form: &Form, layers: &[Layer]) -> Vec<Item> {
        let o = r.frame.place.rotation;
        let mut out = vec![];
        for p in &form.exact {
            for layer in layers {
                let polygon = r.placed(p, o);
                out.push(self.item(r.uuid, Kind::Region { layer: *layer, polygon, kind: RegionKind::Copper }, r.net));
            }
        }
        for (name, side) in [("F.Mask", Layer::TopSolder), ("B.Mask", Layer::BottomSolder), ("F.Paste", Layer::TopPaste), ("B.Paste", Layer::BottomPaste)] {
            if takes_in(&r.layers, name) {
                out.extend(self.opening(r, form, side));
            }
        }
        out
    }

    /// The pad's shape as an opening on the mask or paste layer `side` of the board.
    fn opening(&mut self, r: &Read, form: &Form, side: Layer) -> Vec<Item> {
        let paste = matches!(side, Layer::TopPaste | Layer::BottomPaste);
        let (grow, ratio) = if paste { (r.margins.paste, r.margins.ratio) } else { (r.margins.mask, 0.0) };
        let layer = r.frame.layer(side);
        let more = |s: i64| (s as f64 * (1.0 + 2.0 * ratio)).round() as i64;
        let shapes: Vec<Polygon> = if form.exact.is_empty() {
            vec![Polygon::new(outline(form.shape, pt(more(form.size.x), more(form.size.y)), Point::ZERO, 0.0, grow))]
        } else if let Some(c) = form.stretch {
            let ring = |r: &Vec<Point>| r.iter().map(|p| c + pt(more(p.x - c.x), more(p.y - c.y))).collect();
            form.exact.iter().flat_map(|p| coppercraft_pour::grown(&Polygon::new(ring(&p.outline)), grow)).collect()
        } else {
            let size = p2(r.n, "size");
            let share = mm(size.0.min(size.1) * ratio);
            form.exact.iter().flat_map(|p| coppercraft_pour::grown(p, grow + share)).collect()
        };
        let o = r.frame.place.rotation;
        shapes.iter().filter(|p| p.outline.len() >= 3).map(|p| r.placed(p, o)).collect::<Vec<_>>().into_iter()
            .map(|polygon| self.item(r.uuid, Kind::Region { layer, polygon, kind: RegionKind::Copper }, None)).collect()
    }

    /// A pad with no copper: openings of the mask or paste, which no margin changes.
    fn openings(&mut self, r: &Read, form: &Form) -> Vec<Item> {
        let r = &Read { margins: Margins::default(), layers: r.layers.clone(), who: r.who.clone(), ..*r };
        let mut out = vec![];
        for (name, side) in [("F.Mask", Layer::TopSolder), ("B.Mask", Layer::BottomSolder), ("F.Paste", Layer::TopPaste), ("B.Paste", Layer::BottomPaste)] {
            if takes_in(&r.layers, name) {
                if !form.exact.is_empty() {
                    let base = Form { exact: vec![], ..form.clone() };
                    out.extend(self.opening(r, &base, side));
                }
                out.extend(self.opening(r, form, side));
            }
        }
        if out.is_empty() {
            self.notes.fab("a pad with no copper, mask or paste is left out", &r.who);
        }
        out
    }
}

/// Whether `n` is drawn copper that a file of ours wrote as a further shape of a pad of `part`:
/// a custom pad on one copper layer alone, its anchor a dot inside another pad of the number at
/// the same point. Read as a pad, it would be one pad more after every export.
pub(super) fn more_of_a_pad(n: &Node, part: &Node) -> bool {
    let shape_only = |p: &Node| p.arg(2) == Some("custom") && matches!(names(p)[..], [l] if l.ends_with(".Cu"));
    if n.arg(1) != Some("smd") || !shape_only(n) || n.find("options").and_then(|o| child_text(o, "anchor")) != Some("circle") {
        return false;
    }
    let at = |p: &Node| p.find("at").map(|a| (num(a, 0), num(a, 1)));
    let dot = p2(n, "size").0;
    part.find_all("pad").any(|o| o.arg(0) == n.arg(0) && !shape_only(o) && at(o) == at(n) && takes_in(&names(o), names(n)[0]) && p2(o, "size").0.min(p2(o, "size").1) >= dot)
}

/// A pad's hole, and whether its slot runs along the pad's Y: ours run along X.
fn drill(n: &Node, kind: &str) -> (Option<Hole>, bool) {
    let Some(d) = n.find("drill") else { return (None, false) };
    let oval = d.arg(0) == Some("oval");
    let (a, b) = if oval { (num(d, 1), if d.arg(2).is_some() { num(d, 2) } else { num(d, 1) }) } else { (num(d, 0), num(d, 0)) };
    let (short, long) = (a.min(b), a.max(b));
    if short <= 0.0 {
        return (None, false);
    }
    (Some(Hole { diameter: mm(short), slot: (long > short).then(|| mm(long)), plated: kind != "np_thru_hole" }), b > a)
}
