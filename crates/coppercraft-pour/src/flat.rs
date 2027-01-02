//! A board flattened into world copper shapes per copper layer, from coppercraft-shapes: every
//! shape here covers the true one, so poured copper keeps at least its clearance.

use crate::geo::{self, Contour};
use coppercraft_geom::{Coord, Point, Polygon, pt};
use coppercraft_model::pcb::*;
pub use coppercraft_shapes::Role;
use coppercraft_shapes::{Copper, Corners, Cover, PadOutline, Place, Shape, each_piece, pad_outline, rings};
use std::iter::repeat_n;

#[derive(Clone)]
pub enum Geo {
    /// Every point within `r` of the segment.
    Cap(Point, Point, f64),
    /// Outline then holes.
    Poly(Vec<Vec<Point>>),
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

/// Every copper object of the board, pour fills included.
pub fn flatten(board: &Board, tol: Coord) -> Vec<Cu> {
    flatten_on(board, tol, |_| true)
}

/// [`flatten`], only the copper positions `want` picks.
pub fn flatten_on(board: &Board, tol: Coord, want: impl Fn(usize) -> bool) -> Vec<Cu> {
    let copper = Copper::of(board);
    let mut out = vec![];
    each_piece(board, &copper, want, |p| {
        if p.role == Role::KeepOut {
            let item = match p.component {
                Some(c) => &board.components[c].footprint.items[p.index],
                None => &board.items[p.index],
            };
            if !keeps_out(board.kept_out(p.component.map(|c| board.components[c].id), item.id), KeptOut::Copper) {
                return;
            }
        }
        // A plane's fill passes over the pads listed on it, but they stay part of its stamp: saved
        // planes are still up to date. So do the pads that a non-plated hole takes all of.
        let drilled = p.role == Role::Pad && p.bare && !matches!(copper.0[p.on[0]], Layer::Plane(_));
        let (item, footprint_item) = p.component.map_or((Some(p.index), None), |c| (None, Some((c, p.index))));
        let mut put = |geo: Geo| out.extend(repeat_n(geo, p.on.len()).zip(p.on).map(|(geo, &layer)| Cu { layer, net: p.net, geo, role: p.role, at: p.at, angle: p.angle, item, drilled, footprint_item }));
        match p.cover {
            Cover::Shape(Shape::Line(a, b, width)) => put(Geo::Cap(a, b, width as f64 / 2.0)),
            Cover::Shape(Shape::Arc(arc, width)) => {
                // Chords sit inside the true centre line by at most `tol`; widen to cover it.
                let r = width as f64 / 2.0 + tol as f64;
                arc.flatten(tol).windows(2).for_each(|w| put(Geo::Cap(w[0], w[1], r)));
            }
            Cover::Shape(Shape::Area(g)) => put(Geo::Poly(rings(g))),
            Cover::Pad(shape, size) => pad_geo(p.at, p.angle, shape, size).into_iter().for_each(put),
            Cover::Text(t, place) => text_box(&t, place).into_iter().for_each(put),
        }
    });
    out
}

/// The copper [`flatten`] makes of board pour `item` on copper layer `layer`, if it held `fill`.
pub fn fill(item: &Item, idx: usize, layer: usize, fill: &[Polygon]) -> Vec<Cu> {
    let Kind::Pour(p) = &item.kind else { return vec![] };
    fill.iter().map(|g| {
        let rings = std::iter::once(&g.outline).chain(&g.holes).cloned().collect();
        Cu { layer, net: p.net.or(item.net), geo: Geo::Poly(rings), role: Role::Copper, at: Point::ZERO, angle: 0.0, item: Some(idx), drilled: false, footprint_item: None }
    }).collect()
}

fn pad_geo(at: Point, angle: f64, shape: PadShape, size: Point) -> Option<Geo> {
    Some(match pad_outline(at, angle, shape, size, Corners::Outside(8))? {
        PadOutline::Line(a, b, width) => Geo::Cap(a, b, width as f64 / 2.0),
        PadOutline::Ring(ring) => Geo::Poly(vec![ring]),
    })
}

/// What is plotted of a text as its copper, shaped as the Altium file writes it too: its strokes'
/// width round them, or its outline font's filled outline.
fn text_box(t: &Text, xf: Place) -> Vec<Geo> {
    let t = xf.0.map_or_else(|| t.clone(), |pl| coppercraft_shapes::font::placed_text(t, &pl));
    let mut points: Vec<Point> = vec![];
    let mut stroke = 0.0;
    match &t.font {
        TextFont::Stroke | TextFont::StrokeAltium => {
            let mut add = |u: &Text| points.extend(coppercraft_shapes::font::board_text(u).into_iter().flat_map(|(a, b)| [a, b]));
            add(&t);
            if !t.font.altium_spacing() || t.wide() != t.height {
                add(&Text { font: TextFont::StrokeAltium, width: None, ..t.clone() });
            }
            stroke = t.stroke as f64 / 2.0;
        }
        TextFont::TrueType { .. } => {
            let mut add = |u: &Text| points.extend(coppercraft_shapes::font::board_outline(u).into_iter().flat_map(|g| std::iter::once(g.outline).chain(g.holes).flatten()));
            add(&t);
            if t.width.is_some() {
                add(&Text { width: None, ..t.clone() });
            }
        }
    }
    let hull = coppercraft_geom::convex_hull(points);
    let mut out = vec![];
    match hull.as_slice() {
        [] => {}
        [p] => out.push(Geo::Cap(*p, *p, stroke)),
        [a, b] => out.push(Geo::Cap(*a, *b, stroke)),
        h => {
            out.push(Geo::Poly(vec![h.to_vec()]));
            if stroke > 0.0 {
                out.extend((0..h.len()).map(|i| Geo::Cap(h[i], h[(i + 1) % h.len()], stroke)));
            }
        }
    }
    out
}
