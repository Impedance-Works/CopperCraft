//! A board flattened into world copper shapes per copper layer, from coppercraft-shapes: every
//! shape here covers the true one, so poured copper keeps at least its clearance.

use crate::geo::{self, Contour};
use coppercraft_geom::{Coord, Point, Polygon, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::*;
use coppercraft_shapes::{Copper, Corners, PadOutline, Place, Removed, Shape, hole_ends, pad_outline, rings};

#[derive(Clone)]
pub enum Geo {
    /// Every point within `r` of the segment.
    Cap(Point, Point, f64),
    /// Outline then holes.
    Poly(Vec<Vec<Point>>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Copper,
    Pad,
    Via,
    /// A drilled hole, on every layer; `true` when plated.
    Hole(bool),
    /// Removes pour without clearance (a polygon cutout).
    Cutout,
    /// A keep-out: removes pour with clearance whatever its net.
    KeepOut,
}

#[derive(Clone)]
pub struct Cu {
    pub layer: usize,
    pub net: Option<NetId>,
    pub geo: Geo,
    pub role: Role,
    /// Pad centre and angle, for thermal spokes.
    pub at: Point,
    pub angle: f64,
    /// The board item index for free items, to skip the pour itself.
    pub item: Option<usize>,
    /// A pad its own non-plated hole takes all of. It is no copper, but it is still part of the
    /// stamp of a pour, which clears the hole anyway: saved fills stay up to date.
    pub drilled: bool,
    /// Owning component and source item indexes for footprint primitives.
    pub footprint_item: Option<(usize, usize)>,
}

impl Geo {
    /// Grown by `g`, as contours for a non-zero union.
    pub fn grown(&self, g: f64, tol: f64, out: &mut Vec<Contour>) {
        match self {
            Geo::Cap(a, b, r) => geo::capsule((a.x as f64, a.y as f64), (b.x as f64, b.y as f64), r + g, tol, out),
            Geo::Poly(rings) => {
                let cs = geo::polygon(rings);
                if g > 0.0 {
                    for c in &cs {
                        geo::stroke_ring(c, g, tol, out);
                    }
                }
                out.extend(cs);
            }
        }
    }

    /// [`Geo::grown`], less the contours that stay out of the box `near`: they cannot shape what
    /// is in it, and another plane area's copper has thousands of holes.
    pub fn grown_near(&self, g: f64, tol: f64, near: &geo::Bounds, out: &mut Vec<Contour>) {
        // Round corners reach a little past `g`, by less than the tolerance.
        let wide = near.grow((g.max(0.0) + tol).ceil() as Coord + 1000);
        let from = out.len();
        match self {
            Geo::Cap(..) => {
                let (lo, hi) = self.bounds();
                if wide.meets(&geo::Bounds { lo: geo::ip(lo), hi: geo::ip(hi) }) {
                    self.grown(g, tol, out);
                }
            }
            Geo::Poly(rings) => {
                for c in geo::polygon(rings).into_iter().filter(|c| wide.meets(&geo::bounds(c))) {
                    if g > 0.0 {
                        geo::stroke_ring(&c, g, tol, out);
                    }
                    out.push(c);
                }
            }
        }
        let mut i = 0;
        out.retain(|c| {
            i += 1;
            i <= from || near.meets(&geo::bounds(c))
        });
    }

    /// Lower left and upper right corners of the box around it.
    pub fn bounds(&self) -> (Point, Point) {
        match self {
            Geo::Cap(a, b, r) => {
                let r = r.ceil() as Coord;
                (pt(a.x.min(b.x) - r, a.y.min(b.y) - r), pt(a.x.max(b.x) + r, a.y.max(b.y) + r))
            }
            Geo::Poly(rings) => {
                let o = rings.first().map_or(&[][..], |o| &o[..]);
                let lo = o.iter().fold(pt(Coord::MAX, Coord::MAX), |m, p| pt(m.x.min(p.x), m.y.min(p.y)));
                let hi = o.iter().fold(pt(Coord::MIN, Coord::MIN), |m, p| pt(m.x.max(p.x), m.y.max(p.y)));
                (lo, hi)
            }
        }
    }

    /// How far the shape reaches from `c` along the unit direction `d`.
    pub fn reach(&self, c: Point, d: (f64, f64)) -> f64 {
        let along = |p: Point| (p.x - c.x) as f64 * d.0 + (p.y - c.y) as f64 * d.1;
        match self {
            Geo::Cap(a, b, r) => along(*a).max(along(*b)) + r,
            Geo::Poly(rings) => rings.first().map_or(0.0, |o| o.iter().map(|p| along(*p)).fold(0.0, f64::max)),
        }
    }
}

impl Cu {
    /// Feed everything a pour reads from this object into `h`.
    pub fn hash_into(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.net.hash(h);
        let role: u8 = match self.role {
            Role::Copper => 0,
            Role::Pad => 1,
            Role::Via => 2,
            Role::Hole(false) => 3,
            Role::Hole(true) => 4,
            Role::Cutout => 5,
            Role::KeepOut => 6,
        };
        role.hash(h);
        self.at.hash(h);
        self.angle.to_bits().hash(h);
        match &self.geo {
            Geo::Cap(a, b, r) => (a, b, r.to_bits()).hash(h),
            Geo::Poly(rings) => rings.hash(h),
        }
    }
}

struct Flat<'a> {
    copper: Copper,
    tol: Coord,
    out: Vec<Cu>,
    removed: Removed<'a>,
}

/// Every copper object of the board, pour fills included.
pub fn flatten(board: &Board, tol: Coord) -> Vec<Cu> {
    let mut f = Flat { copper: Copper::of(board), tol, out: vec![], removed: Removed::of(board) };
    for (i, item) in board.items.iter().enumerate() {
        f.item(item, Place::FREE, None, Some(i));
    }
    for (component, comp) in board.components.iter().enumerate() {
        for (index, item) in comp.footprint.items.iter().enumerate() {
            let start = f.out.len();
            f.item(item, Place::of(comp), Some(comp.id), None);
            for copper in &mut f.out[start..] {
                copper.footprint_item = Some((component, index));
            }
        }
    }
    f.out
}

/// The copper [`flatten`] makes of board pour `item` on copper layer `layer`, if it held `fill`.
pub fn fill(item: &Item, idx: Option<usize>, layer: usize, fill: &[Polygon]) -> Vec<Cu> {
    let Kind::Pour(p) = &item.kind else { return vec![] };
    fill.iter().map(|g| {
        let rings = std::iter::once(&g.outline).chain(&g.holes).cloned().collect();
        Cu { layer, net: p.net.or(item.net), geo: Geo::Poly(rings), role: Role::Copper, at: Point::ZERO, angle: 0.0, item: idx, drilled: false, footprint_item: None }
    }).collect()
}

fn pad_geo(at: Point, angle: f64, shape: PadShape, size: Point) -> Option<Geo> {
    Some(match pad_outline(at, angle, shape, size, Corners::Outside(8))? {
        PadOutline::Line(a, b, width) => Geo::Cap(a, b, width as f64 / 2.0),
        PadOutline::Ring(ring) => Geo::Poly(vec![ring]),
    })
}

impl Flat<'_> {
    fn put(&mut self, l: Layer, xf: Place, net: Option<NetId>, geo: Geo, role: Role, item: Option<usize>) {
        // The KeepOut layer keeps pours off every copper layer.
        let (l, role) = if l == Layer::KeepOut { (Layer::MultiLayer, Role::KeepOut) } else { (l, role) };
        for layer in self.copper.targets(l, xf.mirror()) {
            self.out.push(Cu { layer, net, geo: geo.clone(), role, at: Point::ZERO, angle: 0.0, item, drilled: false, footprint_item: None });
        }
    }

    fn item(&mut self, item: &Item, xf: Place, comp: Option<Id>, idx: Option<usize>) {
        let net = item.net;
        match &item.kind {
            Kind::Track { .. } | Kind::Arc { .. } | Kind::Fill { .. } | Kind::Region { .. } => {
                let role = match &item.kind {
                    Kind::Region { kind: RegionKind::Cutout, .. } => Role::Cutout,
                    Kind::Region { kind: RegionKind::KeepOut, .. } => Role::KeepOut,
                    Kind::Region { kind: RegionKind::BoardCutout, .. } => return,
                    _ => Role::Copper,
                };
                let Some((layer, shape)) = Shape::of(&item.kind, xf) else { return };
                match shape {
                    Shape::Line(a, b, width) => self.put(layer, xf, net, Geo::Cap(a, b, width as f64 / 2.0), role, idx),
                    Shape::Arc(arc, width) => {
                        // Chords sit inside the true centre line by at most `tol`; widen to cover it.
                        let r = width as f64 / 2.0 + self.tol as f64;
                        for w in arc.flatten(self.tol).windows(2) {
                            self.put(layer, xf, net, Geo::Cap(w[0], w[1], r), role, idx);
                        }
                    }
                    Shape::Area(g) => self.put(layer, xf, net, Geo::Poly(rings(g)), role, idx),
                }
            }
            Kind::Via(v) => {
                let at = xf.p(v.at);
                let span = self.copper.via(v, xf);
                if let Some((a, b)) = span {
                    let bare = self.removed.item(item.id);
                    for layer in a..=b {
                        let size = if bare.contains(&self.copper.0[layer]) { v.hole } else { v.diameter };
                        self.out.push(Cu { layer, net, geo: Geo::Cap(at, at, size as f64 / 2.0), role: Role::Via, at, angle: 0.0, item: idx, drilled: false, footprint_item: None });
                    }
                }
                // A blind or buried via is drilled through its own layers only; one that names a
                // layer the stack does not have counts as drilled through all.
                let (a, b) = span.unwrap_or((0, self.copper.count() - 1));
                for layer in a..=b {
                    self.out.push(Cu { layer, net, geo: Geo::Cap(at, at, v.hole as f64 / 2.0), role: Role::Hole(true), at, angle: 0.0, item: idx, drilled: false, footprint_item: None });
                }
            }
            Kind::Pad(p) => self.pad(item.id, p, net, xf, comp, idx),
            Kind::Text(t) if t.layer.is_copper() => {
                let t = &xf.words(t);
                // The box of what is plotted: an outline font can be much wider than the stroke font.
                let (lo, hi, s) = match &t.font {
                    TextFont::Stroke | TextFont::StrokeAltium => {
                        let w = coppercraft_model::stroke_font::width_spaced(&t.text, t.height, t.font.altium_spacing());
                        let (x0, x1) = if t.mirror { (-w, 0) } else { (0, w) };
                        // Strokes reach half their width past the glyph box.
                        (pt(x0, -coppercraft_model::stroke_font::depth(&t.text, t.height)), pt(x1, t.height), t.stroke as f64 / 2.0)
                    }
                    TextFont::TrueType { family, bold, italic } => {
                        let drawn = coppercraft_shapes::ttf::outlines(&t.text, family, *bold, *italic, t.height, t.mirror);
                        let points = || drawn.iter().flat_map(|p| p.outline.iter().copied());
                        let Some(first) = points().next() else { return };
                        let lo = points().fold(first, |m, p| pt(m.x.min(p.x), m.y.min(p.y)));
                        let hi = points().fold(first, |m, p| pt(m.x.max(p.x), m.y.max(p.y)));
                        (lo, hi, 0.0)
                    }
                };
                let ring = [lo, pt(hi.x, lo.y), hi, pt(lo.x, hi.y)].iter().map(|p| xf.p(t.at + p.rotated(t.angle))).collect::<Vec<_>>();
                if s > 0.0 {
                    for i in 0..ring.len() {
                        self.put(t.layer, xf, net, Geo::Cap(ring[i], ring[(i + 1) % ring.len()], s), Role::Copper, idx);
                    }
                }
                self.put(t.layer, xf, net, Geo::Poly(vec![ring]), Role::Copper, idx);
            }
            Kind::Pour(p) => {
                for g in &p.fill {
                    self.put(p.layer, xf, p.net.or(net), Geo::Poly(rings(xf.polygon(g))), Role::Copper, idx);
                }
            }
            // The lines, arcs and text a copper dimension plots.
            Kind::Dimension(d) if d.layer.is_copper() => {
                for kind in d.shapes() {
                    self.item(&Item { id: item.id, origin: None, net, kind }, xf, comp, idx);
                }
            }
            _ => {}
        }
    }

    fn pad(&mut self, id: Id, pad: &Pad, item_net: Option<NetId>, xf: Place, comp: Option<Id>, idx: Option<usize>) {
        let at = xf.p(pad.at);
        let angle = xf.angle(pad.angle);
        let net = pad.net.or(item_net);
        // Without a pad on a layer, only its hole (pushed below) is there. A plane's fill passes over
        // the pads listed on it, but they stay part of its stamp: saved planes are still up to date.
        // So do the pads that a non-plated hole takes all of ([`Cu::drilled`]).
        let removed = self.removed.pad(id, comp, &pad.name);
        for on in self.copper.pad(pad, xf).filter(|on| on.here) {
            let plane = matches!(self.copper.0[on.at], Layer::Plane(_));
            let drilled = !plane && !self.copper.has_pad(pad, &on, &[]);
            if !plane && !drilled && !self.copper.has_pad(pad, &on, removed) {
                continue;
            }
            if let Some(geo) = pad_geo(at, angle, on.shape, on.size) {
                self.out.push(Cu { layer: on.at, net, geo, role: Role::Pad, at, angle, item: idx, drilled, footprint_item: None });
            }
        }
        if let Some(h) = &pad.hole {
            let (a, b) = hole_ends(at, angle, h);
            for layer in 0..self.copper.count() {
                self.out.push(Cu { layer, net, geo: Geo::Cap(a, b, h.diameter as f64 / 2.0), role: Role::Hole(h.plated), at, angle, item: idx, drilled: false, footprint_item: None });
            }
        }
    }
}
