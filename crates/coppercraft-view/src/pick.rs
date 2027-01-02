//! What is under a point of the board, in the order clicks take it: [`under`] is the one list
//! that hover, clicks, double-clicks and drags read.

use super::cover::Cover;
use super::{LayerLook, PadSide, SHOW_BODIES, board_side, layer_of, placed_kind, seen_kind, seg_dist, shape, show_special, text_ring};
use coppercraft_model::geom::{Coord, Point, Rect, ring_area};
use coppercraft_model::{Id, Shared};
use coppercraft_gerber::font;
use coppercraft_model::flip::Flip;
use coppercraft_model::pcb::{Board, Component, Item, Kind, Layer, NetId};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

/// The outlines that are expensive to build when picking on a dense board. Their geometry
/// depends on the committed board; the filter and layers are applied at query time.
#[derive(Default)]
pub struct BoardPickCache {
    key: Option<(u64, usize, bool)>,
    text: HashMap<u64, Outline>,
    parts: HashMap<u64, Part>,
    /// The flip and the special strings [`Self::parts`] were made with.
    made: Option<(Flip, bool)>,
    /// The box round each board item, in the order of the board's items: a click looks closely only
    /// at the few whose box it is in, not at every object of the board.
    boxes: Vec<Rect>,
    /// The id of each board item, in the same order: [`BoardPickCache::item`] reads this short list
    /// and not every object of the board.
    ids: Vec<u64>,
    /// The boxes of each board pour's fill and of its holes: a plane has thousands of holes, and a
    /// click looks closely only at the ones it is by.
    pours: HashMap<u64, Vec<(Rect, Vec<Rect>)>>,
}

struct Part {
    /// The component this was made from: while the board still shares it, this still holds.
    of: Shared<Component>,
    body: Outline,
    /// Its placed texts (designator, comment and others) by footprint item id.
    texts: Vec<(u64, Outline)>,
    /// The box outside which none of its primitives is hit, as [`reach`] tells for each.
    reach: Rect,
}

#[derive(Debug, PartialEq)]
pub(super) struct Outline {
    ring: Vec<Point>,
    bounds: Rect,
}

impl Outline {
    fn new(ring: Vec<Point>) -> Self {
        let bounds = ring.iter().copied().collect();
        Self { ring, bounds }
    }

    fn near(&self, q: Point, tol: Coord) -> bool {
        self.bounds.inflate(tol).contains(q) && shape::near(&self.ring, q, tol)
    }
}

impl Part {
    fn new(c: &Shared<Component>, flip: Flip, special: bool) -> Self {
        let texts = c.footprint.items.iter().filter(|i| matches!(i.kind, Kind::Text(_)));
        let texts = texts.filter_map(|i| if let Kind::Text(t) = placed_kind(c, &i.kind, flip, special) { (!t.text.trim().is_empty()).then(|| (i.id.0, Outline::new(text_ring(&t)))) } else { None });
        // A pad larger inside or at the bottom than on top is part of the body too.
        let deep = c.footprint.items.iter().filter(|i| matches!(&i.kind, Kind::Pad(p) if p.bottom.is_some() || p.mid.is_some()));
        let deep = deep.flat_map(|i| [PadSide::Mid, PadSide::Bottom].map(|s| s.see(&i.kind).into_owned())).filter_map(|k| shape::item_rings(&placed_kind(c, &k, flip, false), 0)).flatten();
        let rings: Vec<_> = shape::component_rings(c, 0).into_iter().chain(deep).collect();
        let reach = c.footprint.items.iter().fold(Rect::EMPTY, |r, i| {
            let k = placed_kind(c, &i.kind, flip, false);
            // A turned pad counts as its whole box to [`on_copper`], which reaches past its outline.
            let turned = if let Kind::Pad(p) = &k {
                let sizes = [Some(p.size), p.mid.map(|m| m.1), p.bottom.map(|b| b.1)];
                let half = sizes.into_iter().flatten().map(|s| (s.x as f64).hypot(s.y as f64) as Coord / 2 + 1).max().unwrap_or(0);
                Rect::new(p.at, p.at).inflate(half)
            } else {
                Rect::EMPTY
            };
            r.union(reach(&k)).union(turned)
        });
        Part { of: c.clone(), body: Outline::new(shape::hull(&rings)), texts: texts.collect(), reach }
    }
}

impl BoardPickCache {
    pub fn is_of(&self, edits: u64, index: usize) -> bool {
        self.key == Some((edits, index, show_special()))
    }

    pub fn update(&mut self, edits: u64, index: usize, b: &Board) {
        let key = (edits, index, show_special());
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.text = b.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some((i.id.0, Outline::new(text_ring(t)))) } else { None }).collect();
        self.boxes = b.items.iter().map(|i| self.text.get(&i.id.0).map_or_else(|| reach(&i.kind), |t| t.bounds)).collect();
        self.ids = b.items.iter().map(|i| i.id.0).collect();
        let bounds = |ring: &Vec<Point>| ring.iter().copied().collect::<Rect>();
        self.pours = b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some((i.id.0, p.fill.iter().map(|f| (bounds(&f.outline), f.holes.iter().map(bounds).collect())).collect())) } else { None }).collect();
        // Outlining a part takes long, so only the parts that changed are outlined again.
        let made = (b.flip(), key.2);
        let mut old = std::mem::take(&mut self.parts);
        if self.made.replace(made) != Some(made) {
            old.clear();
        }
        self.parts = b.components.iter().map(|c| {
            let kept = old.remove(&c.id.0).filter(|p| Shared::same(&p.of, c));
            (c.id.0, kept.unwrap_or_else(|| Part::new(c, made.0, made.1)))
        }).collect();
    }

    /// Whether a primitive of part `c` can be within `tol` of `q`.
    pub(super) fn part_by(&self, c: &Component, q: Point, tol: Coord) -> bool {
        // Twice `tol`: a pad's box inflated by it reaches that far at its corners.
        self.parts.get(&c.id.0).is_none_or(|p| !p.reach.is_empty() && p.reach.inflate(2 * tol + 10).contains(q))
    }

    /// Whether the fill of board pour `id` covers `q`.
    pub(super) fn poured_at(&self, id: u64, p: &coppercraft_model::pcb::Pour, q: Point) -> bool {
        let Some(boxes) = self.pours.get(&id) else { return false };
        p.fill.iter().zip(boxes).any(|(f, (all, holes))| all.contains(q) && shape::contains(&f.outline, q) && !f.holes.iter().zip(holes).any(|(h, r)| r.contains(q) && shape::contains(h, q)))
    }

    /// Board item `id` of `b`, the board this was last updated from.
    pub fn item<'b>(&self, b: &'b Board, id: u64) -> Option<&'b Item> {
        b.items.get(self.ids.iter().position(|i| *i == id)?).map(|i| &**i).filter(|i| i.id.0 == id)
    }
}

/// What to look for near `at` to line up with.
pub struct Nearby<'a> {
    pub at: Rect,
    /// How far from `at` counts as near.
    pub span: Coord,
    pub skip: &'a [Id],
    pub on: &'a dyn Fn(Layer) -> bool,
    /// Vias, track ends and the pads of parts too, not only parts, areas and loose pads.
    pub pads: bool,
    /// Only the middles of pads and vias and the ends of tracks on this net.
    pub net: Option<NetId>,
    /// The outlines of pours too.
    pub pours: bool,
}

/// The most objects lined up with at once, the nearest first.
const NEAREST: usize = 60;

/// The box a board item is lined up by: a track by its ends, a via or arc by its centre.
pub fn level_box(k: &Kind) -> Option<Rect> {
    Some(match k {
        Kind::Track { a, b, .. } => Rect::new(*a, *b),
        Kind::Via(v) => Rect::new(v.at, v.at),
        Kind::Arc { arc, .. } => Rect::new(arc.centre, arc.centre),
        Kind::Dimension(_) => return None,
        k => reach(k),
    })
}

impl BoardPickCache {
    /// Whether board item `n` can be within `tol` of `q`.
    pub(super) fn near(&self, n: usize, q: Point, tol: Coord) -> bool {
        self.boxes.get(n).is_none_or(|r| !r.is_empty() && r.inflate(tol).contains(q))
    }

    /// The boxes near a place that something drawn or moved there lines up with.
    pub fn nearby(&self, b: &Board, want: &Nearby) -> Vec<Rect> {
        self.nearby_named(b, want).into_iter().map(|n| n.0).collect()
    }

    /// [`Self::nearby`], each with what it is.
    pub fn nearby_named(&self, b: &Board, want: &Nearby) -> Vec<(Rect, &'static str)> {
        let room = want.at.inflate(want.span);
        let point = |p: Point| Rect::new(p, p);
        let mut out = vec![];
        for (item, _) in b.items.iter().zip(&self.boxes).filter(|(_, r)| room.intersects(r)) {
            if want.skip.contains(&item.id) || !(want.on)(layer_of(&item.kind)) || want.net.is_some_and(|n| item.net != Some(n)) {
                continue;
            }
            match &item.kind {
                Kind::Track { a, b, .. } if want.pads => out.extend([(point(*a), "track"), (point(*b), "track")]),
                Kind::Via(v) if want.pads => out.push((point(v.at), "via")),
                Kind::Pad(p) if want.net.is_some() => out.push((point(p.at), "pad")),
                Kind::Pad(_) => out.push((reach(&item.kind), "pad")),
                Kind::Fill { .. } | Kind::Region { .. } if want.net.is_none() => out.push((reach(&item.kind), "region")),
                Kind::Pour(_) if want.net.is_none() && want.pours => out.push((reach(&item.kind), "pour")),
                _ => {}
            }
        }
        let flip = b.flip();
        let near = |c: &&Component| self.parts.get(&c.id.0).is_some_and(|p| room.intersects(&p.body.bounds)) && !want.skip.contains(&c.id);
        for c in b.components.iter().map(|c| &**c).filter(near) {
            let xf = c.placement.xf();
            let on = |l: Layer| (want.on)(if xf.mirror { l.other_side(flip) } else { l });
            if want.net.is_none() && c.footprint.items.iter().any(|i| on(layer_of(&i.kind))) {
                out.push((coppercraft_engine::commands::footprint_box(&c.footprint, &xf), "part"));
            }
            for i in c.footprint.items.iter().filter(|_| want.pads) {
                let Kind::Pad(p) = &i.kind else { continue };
                let at = xf.apply(p.at);
                if !room.contains(at) || !on(p.layer) || want.net.is_some_and(|n| p.net.or(i.net) != Some(n)) {
                    continue;
                }
                out.push((if want.net.is_some() { point(at) } else { reach(&placed_kind(c, &i.kind, flip, false)) }, "pad"));
            }
        }
        let far = |(r, _): &(Rect, &str)| {
            let gap = |lo: Coord, hi: Coord, a: Coord, b: Coord| (lo - b).max(a - hi).max(0) as i128;
            let (x, y) = (gap(r.min.x, r.max.x, want.at.min.x, want.at.max.x), gap(r.min.y, r.max.y, want.at.min.y, want.at.max.y));
            x * x + y * y
        };
        if out.len() > NEAREST {
            out.sort_by_cached_key(far);
            out.truncate(NEAREST);
        }
        out
    }
}

impl BoardPickCache {
    /// The copper under `q` (pads, vias, tracks, arcs) of `b`, the board this was last updated from:
    /// `Some(net)` when there is any, with `net` None for copper on no net. What `rank` gives no
    /// number is not there, and the least comes first. Asked on every frame, so only what is close
    /// by is looked at in full.
    pub fn copper_at(&self, b: &Board, q: Point, tol: Coord, rank: &dyn Fn(Layer) -> Option<u8>) -> Option<Option<NetId>> {
        self.under(b, q, tol).filter_map(|(l, net, ..)| Some((rank(l)?, net))).min_by_key(|x| x.0).map(|x| x.1)
    }

    /// The middle of the pad or via of `net` under `q`, whatever its shape and angle, the nearest of
    /// several, on the layers `on` lets through.
    pub fn land_on(&self, b: &Board, q: Point, tol: Coord, net: NetId, on: &dyn Fn(Layer) -> bool) -> Option<Point> {
        self.under(b, q, tol).filter(|(l, n, ..)| *n == Some(net) && on(*l)).filter_map(|x| x.2).min_by_key(|at| q.distance(*at) as i64)
    }

    /// Each pad, via, track and arc within `tol` of `q`: its layer, its net, the middle of a pad or
    /// via, and the two layers a via goes between.
    pub fn under<'a>(&'a self, b: &'a Board, q: Point, tol: Coord) -> impl Iterator<Item = (Layer, Option<NetId>, Option<Point>, Option<[Layer; 2]>)> + 'a {
        self.under_drawn(b, q, tol, &|_| true)
    }

    /// [`Self::under`] of the kinds `drawn` lets through.
    pub(super) fn under_drawn<'a>(&'a self, b: &'a Board, q: Point, tol: Coord, drawn: &'a dyn Fn(&Kind) -> bool) -> impl Iterator<Item = (Layer, Option<NetId>, Option<Point>, Option<[Layer; 2]>)> + 'a {
        let ends = |k: &Kind| if let Kind::Via(v) = k { Some([v.from, v.to]) } else { None };
        let middle = |k: &Kind| match k {
            Kind::Pad(p) => Some(p.at),
            Kind::Via(v) => Some(v.at),
            _ => None,
        };
        let flip = b.flip();
        let placed = b.components.iter().rev().filter(move |c| self.part_by(c, q, tol)).flat_map(move |c| {
            let own = c.placement.xf().unapply(q);
            // A little more than `tol` for the rounding of `own`.
            c.footprint.items.iter().rev().filter(move |i| on_copper(&i.kind, own, tol + 10)).filter_map(move |i| {
                let k = seen_kind(c, &i.kind, flip, false);
                let net = if let Kind::Pad(pad) = &k { pad.net.or(i.net) } else { i.net };
                (drawn(&k) && on_copper(&k, q, tol)).then(|| (layer_of(&k), net, middle(&k), ends(&k)))
            })
        });
        // A turned round pad counts as its whole box here, which reaches past its outline.
        let near = move |r: &Rect| r.inflate(tol + (r.max.x - r.min.x).min(r.max.y - r.min.y) / 2).contains(q);
        let loose = b.items.iter().zip(&self.boxes).rev().filter(move |(i, r)| near(r) && drawn(&i.kind) && on_copper(&i.kind, q, tol)).map(move |(i, _)| (layer_of(&i.kind), i.net, middle(&i.kind), ends(&i.kind)));
        placed.chain(loose)
    }
}

/// Whether a pad, via, track or arc is within `tol` of `q`. A pad counts as the box round it.
pub(super) fn on_copper(k: &Kind, q: Point, tol: Coord) -> bool {
    let tol = tol as f64;
    match k {
        Kind::Track { a, b, width, .. } => seg_dist(q, *a, *b) <= *width as f64 / 2.0 + tol,
        Kind::Arc { arc, width, .. } => {
            let reach = *width as f64 / 2.0 + tol;
            q.distance(arc.centre) <= arc.radius as f64 + reach + 2.0 && arc.flatten(25_400).windows(2).any(|w| seg_dist(q, w[0], w[1]) <= reach)
        }
        Kind::Via(v) => q.distance(v.at) <= v.diameter as f64 / 2.0 + tol,
        Kind::Pad(pad) => {
            // Into the pad's own frame, where it is an upright box.
            let (d, r) = (q - pad.at, -pad.angle.to_radians());
            let (x, y) = (d.x as f64 * r.cos() - d.y as f64 * r.sin(), d.x as f64 * r.sin() + d.y as f64 * r.cos());
            [Some(pad.size), pad.mid.map(|m| m.1), pad.bottom.map(|b| b.1)].into_iter().flatten()
                .any(|s| x.abs() <= s.x as f64 / 2.0 + tol && y.abs() <= s.y as f64 / 2.0 + tol)
        }
        _ => false,
    }
}

/// How the board is looked at while picking.
pub struct Look<'a> {
    pub cache: &'a BoardPickCache,
    pub active: Option<Layer>,
    pub shown: &'a dyn Fn(Layer) -> bool,
    /// Single layer mode: a part is taken only by what it has on a shown layer, not by its body.
    pub single: bool,
    /// The layers as the board is drawn, for how see-through each is; none: all opaque.
    pub looks: &'a [LayerLook],
    /// Whether the Selection Filter lets a kind through; `None` asks for whole parts.
    pub on: &'a dyn Fn(Option<&Kind>) -> bool,
    /// Whether this kind of object is drawn at all. What is not drawn is neither listed nor covers
    /// anything, unlike what `on` only leaves out.
    pub drawn: &'a dyn Fn(&Kind) -> bool,
}

/// One object under the pointer: a board item or a part by `id`, or with `item` one primitive of
/// that part's footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Under {
    pub id: u64,
    pub item: Option<u64>,
    rank: u8,
    /// Within reach, but not under the pointer itself.
    pub miss: bool,
    /// A whole part taken where a drag should not move it: on the far side of the board, or where only
    /// its courtyard or a layer that is not shown reaches. A click takes it.
    pub bare: bool,
    /// Between the strokes of a text: in its box, with nothing of it painted here.
    pub gap: bool,
    size: f64,
    /// With all layers shown, how it stands among lines and pads, and how high its layer is painted.
    zone: Zone,
    height: usize,
}

/// Where a line, pad or part stands, best first.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    /// On the active layer, or going through it.
    Active,
    /// Silkscreen and part bodies on the active side of the board.
    Near,
    /// Copper of the other layers, what is painted higher first.
    Copper,
    /// Everything else.
    Other,
}

/// Whether something of kind `k` is on layer `l`: a via on every copper layer it joins, a
/// through-hole pad on all of them.
pub(super) fn on_layer(k: &Kind, l: Layer) -> bool {
    match (k, l) {
        (Kind::Via(v), Layer::Copper(n)) => match (v.from, v.to) {
            (Layer::Copper(a), Layer::Copper(b)) => (a.min(b)..=a.max(b)).contains(&n),
            _ => true,
        },
        (Kind::Pad(p), Layer::Copper(_)) if p.layer == Layer::MultiLayer => true,
        _ => layer_of(k) == l,
    }
}

/// Whether text `t` is painted at `q`: on a stroke, or inside a TrueType letter.
fn inked(t: &coppercraft_model::pcb::Text, q: Point) -> bool {
    if t.font.is_stroke() {
        font::board_text(t).iter().any(|(a, b)| seg_dist(q, *a, *b) <= t.stroke as f64 / 2.0)
    } else {
        font::board_outline(t).iter().any(|f| shape::contains(&f.outline, q) && !f.holes.iter().any(|h| shape::contains(h, q)))
    }
}

/// Whether `q` is within `tol` of `k` (as placed on the board). Pours answer for their whole area.
pub(super) fn hit(k: &Kind, text: Option<&Outline>, q: Point, tol: Coord) -> bool {
    match k {
        Kind::Track { a, b, width, .. } => seg_dist(q, *a, *b) <= (width / 2 + tol) as f64,
        Kind::Via(v) => q.distance(v.at) <= (v.diameter / 2 + tol) as f64,
        // Not in its holes, but near their edges.
        Kind::Region { polygon, .. } => shape::near(&polygon.outline, q, tol) && !polygon.holes.iter().any(|h| shape::contains(h, q) && !shape::at_edge(h, q, tol)),
        Kind::Pour(p) => shape::near(&p.outline, q, tol),
        Kind::Arc { arc, width, .. } if !arc.is_circle() => shape::contains(&shape::arc_band(arc, width / 2 + tol), q),
        Kind::Arc { arc, width, .. } => (q.distance(arc.centre) - arc.radius as f64).abs() <= (width / 2 + tol) as f64,
        Kind::Text(t) => text.map_or_else(|| shape::near(&text_ring(t), q, tol), |o| o.near(q, tol)),
        Kind::Dimension(d) => d.shapes().iter().any(|s| hit(s, None, q, tol)),
        k => shape::item_rings(k, 0).is_some_and(|rs| rs.iter().any(|r| shape::near(r, q, tol))),
    }
}

/// The box outside which [`hit`] never takes `k`, but for its `tol`.
fn reach(k: &Kind) -> Rect {
    match k {
        Kind::Track { a, b, width, .. } => Rect::new(*a, *b).inflate(width / 2 + 1),
        Kind::Via(v) => Rect::new(v.at, v.at).inflate(v.diameter / 2 + 1),
        Kind::Region { polygon, .. } => polygon.outline.iter().copied().collect(),
        Kind::Pour(p) => p.outline.iter().copied().collect(),
        Kind::Arc { arc, width, .. } => Rect::new(arc.centre, arc.centre).inflate(arc.radius + width / 2 + 2),
        Kind::Text(t) => text_ring(t).into_iter().collect(),
        // The largest of its copper, whichever side is worked on.
        Kind::Pad(_) => [PadSide::Top, PadSide::Mid, PadSide::Bottom].iter().flat_map(|s| shape::item_rings(&s.see(k), 0).unwrap_or_default()).flatten().collect(),
        Kind::Dimension(d) => {
            let mut r = Rect::EMPTY;
            for s in d.shapes() {
                match s {
                    Kind::Text(t) => text_ring(&t).into_iter().for_each(|p| r.add(p)),
                    s => r = r.union(shape::item_rings(&s, 0).unwrap_or_default().into_iter().flatten().collect()),
                }
            }
            r
        }
        k => shape::item_rings(k, 0).unwrap_or_default().into_iter().flatten().collect(),
    }
}

/// The area an object covers, in square nm.
fn size(k: &Kind) -> f64 {
    let line = |len: f64, width: Coord| (len + width as f64) * width as f64;
    match k {
        Kind::Track { a, b, width, .. } => line(a.distance(*b), *width),
        Kind::Arc { arc, width, .. } => line(arc.radius as f64 * arc.sweep.abs().to_radians(), *width),
        Kind::Text(t) => ring_area(&text_ring(t)).abs(),
        k => shape::item_rings(k, 0).unwrap_or_default().iter().map(|r| ring_area(r).abs()).sum(),
    }
}

/// A look at one point of a board.
struct Scan<'a> {
    q: Point,
    tol: Coord,
    look: &'a Look<'a>,
    flip: Flip,
    /// The side of the board the active layer is on: true for the bottom.
    side: Option<bool>,
    pads: PadSide,
    /// None in single layer mode, which hides and grays layers its own way.
    cover: Option<Cover>,
}

impl Scan<'_> {
    fn rank(&self, k: &Kind) -> u8 {
        let active = self.look.active.is_some_and(|l| on_layer(k, l));
        match (k, layer_of(k)) {
            (Kind::Pour(_), _) => if active { 5 } else { 6 },
            // The keep-out layer counts for every layer, so there the smaller of two comes first.
            (Kind::Region { .. }, l) => if active || l == Layer::KeepOut { 3 } else { 4 },
            _ if active => 0,
            (_, l @ (Layer::TopOverlay | Layer::BottomOverlay)) => self.near_side(l == Layer::BottomOverlay),
            _ => 2,
        }
    }

    fn near_side(&self, bottom: bool) -> u8 {
        if self.side == Some(bottom) { 1 } else { 2 }
    }

    fn zone(&self, k: &Kind) -> Zone {
        match layer_of(k) {
            _ if self.look.active.is_some_and(|l| on_layer(k, l)) => Zone::Active,
            l @ (Layer::TopOverlay | Layer::BottomOverlay) if self.side == Some(l == Layer::BottomOverlay) => Zone::Near,
            Layer::Copper(_) | Layer::Plane(_) | Layer::MultiLayer => Zone::Copper,
            _ => Zone::Other,
        }
    }

    fn height(&self, l: Layer) -> usize {
        self.cover.as_ref().map_or(0, |c| c.height(l))
    }

    fn hidden(&self, l: Layer) -> bool {
        self.cover.as_ref().is_some_and(|c| c.hides(l))
    }

    /// `k` as a candidate, when it is shown, let through and under the point.
    fn see(&self, id: u64, item: Option<u64>, k: &Kind, text: Option<&Outline>) -> Option<Under> {
        let k = &*self.pads.see(k);
        let l = layer_of(k);
        let seen = (self.look.on)(Some(k)) && (self.look.drawn)(k) && (self.look.shown)(l) && hit(k, text, self.q, self.tol) && !self.hidden(l);
        seen.then(|| {
            let gap = matches!(k, Kind::Text(t) if !inked(t, self.q));
            Under { id, item, rank: self.rank(k), miss: !hit(k, text, self.q, 0), size: size(k), zone: self.zone(k), height: self.height(l), bare: false, gap }
        })
    }

    /// Whether the point is inside the body of `c` as it is drawn: what its pads, silkscreen and
    /// drawn 3D bodies go round. Lines of other layers, as a courtyard, do not widen it.
    fn on_body(&self, c: &Component, placed: &[(u64, Kind)]) -> bool {
        let drawn = placed.iter().filter(|(_, k)| {
            let solid = matches!(k, Kind::Pad(_)) || matches!(layer_of(k), Layer::TopOverlay | Layer::BottomOverlay | Layer::Copper(_));
            solid && (self.look.drawn)(k) && (self.look.shown)(layer_of(k))
        });
        let mut rings: Vec<_> = drawn.filter_map(|(_, k)| shape::item_rings(&self.pads.see(k), 0)).flatten().collect();
        let xf = c.placement.xf();
        let bodies = c.footprint.bodies.iter().filter(|b| b.outline.len() > 2 && SHOW_BODIES.load(Ordering::Relaxed));
        let shown = bodies.filter(|b| (self.look.shown)(if xf.mirror { b.layer.other_side(self.flip) } else { b.layer }));
        rings.extend(shown.map(|b| b.outline.iter().map(|p| xf.apply(*p)).collect::<Vec<_>>()));
        !rings.is_empty() && shape::near(&shape::hull(&rings), self.q, 0)
    }

    /// Part `c` and its own primitives.
    fn part(&self, c: &Component, out: &mut Vec<Under>) {
        let Some(part) = self.look.cache.parts.get(&c.id.0) else { return };
        let body = |tol: Coord| if part.body.ring.is_empty() { self.q.distance(c.placement.at) <= tol as f64 } else { part.body.near(self.q, tol) };
        let on = body(self.tol);
        if !on && !part.texts.iter().any(|(_, t)| t.near(self.q, self.tol)) {
            return;
        }
        let silk = if c.bottom() { Layer::BottomOverlay } else { Layer::TopOverlay };
        let zone = if self.side == Some(c.bottom()) { Zone::Near } else { Zone::Other };
        let whole = Under { id: c.id.0, item: None, rank: self.near_side(c.bottom()), miss: !body(0), size: ring_area(&part.body.ring).abs(), zone, height: self.height(silk), bare: false, gap: false };
        let placed: Vec<(u64, Kind)> = c.footprint.items.iter().map(|i| (i.id.0, seen_kind(c, &i.kind, self.flip, show_special()))).collect();
        let text = |id: u64| part.texts.iter().find(|t| t.0 == id).map(|t| &t.1);
        let shows = |(id, k): &(u64, Kind)| (self.look.shown)(layer_of(k)) && (!self.look.single || hit(&self.pads.see(k), text(*id), self.q, self.tol));
        // A body that is painted over still counts where one of its own pieces shows.
        let piece = |(id, k): &(u64, Kind)| {
            let k = self.pads.see(k);
            (self.look.drawn)(&k) && (self.look.shown)(layer_of(&k)) && hit(&k, text(*id), self.q, 0) && !self.hidden(layer_of(&k))
        };
        let covered = self.hidden(silk) && !placed.iter().any(piece);
        // The side looked at is the active layer's, the top for an inner one.
        let far = c.bottom() != self.side.unwrap_or(false);
        let inks = |p: &(u64, Kind)| piece(p) && !matches!(&p.1, Kind::Text(t) if !inked(t, self.q));
        let bare = !placed.iter().any(inks) && (far || !self.on_body(c, &placed));
        let whole = Under { bare, ..whole };
        if on && !covered && (self.look.on)(None) && (placed.iter().any(shows) || (placed.is_empty() && !self.look.single)) {
            out.push(whole);
        }
        for (id, k) in &placed {
            let text = text(*id);
            if matches!(k, Kind::Text(_)) && text.is_none() {
                continue;
            }
            // Pads and texts under the pointer stand on their own; a near miss inside the part, and
            // the lines drawn round it, are the part first.
            out.extend(self.see(c.id.0, Some(*id), k, text).and_then(|u| match k {
                Kind::Pad(_) | Kind::Text(_) | Kind::Via(_) if whole.miss || !u.miss => Some(u),
                _ => (!covered).then_some(Under { size: whole.size + 1.0, item: u.item, bare: u.miss && whole.bare, ..whole }),
            }));
        }
    }
}

/// Everything under `q` within `tol`, in the order clicks take it, as in Altium. Nothing on a
/// hidden layer is listed.
///
/// With all layers shown, only what is seen at `q` is listed: what solid copper paints over there is
/// left out. Lines, pads and parts come before regions, and pours last, so that neither hides what
/// lies on it. Among each, what is right under `q` comes before a near miss. Of lines, pads and parts
/// the active layer's come first, then parts and silkscreen on its side of the board, then the other
/// copper as it is painted, highest first. Within a layer the smallest comes first, and of equals the
/// newest; a part's own lines come straight after the part.
///
/// In single layer mode the order is the active layer, its side's parts and silkscreen, the rest,
/// regions and pours.
pub fn under(b: &Board, q: Point, tol: Coord, look: &Look) -> Vec<Under> {
    let pads = PadSide::of(b, look.active);
    let cover = (!look.single).then(|| Cover::at(b, q, look, &pads));
    let scan = Scan { q, tol, look, flip: b.flip(), side: board_side(b, look.active), pads, cover };
    let (mut out, mut lines, mut via) = (vec![], vec![], 0.0_f64);
    for (_, i) in b.items.iter().enumerate().rev().filter(|(n, _)| look.cache.near(*n, q, tol)) {
        let Some(u) = scan.see(i.id.0, None, &i.kind, look.cache.text.get(&i.id.0)) else { continue };
        match i.kind {
            Kind::Track { .. } | Kind::Arc { .. } => lines.push(u),
            Kind::Via(_) if !u.miss => {
                via = via.max(u.size);
                out.push(u);
            }
            _ => out.push(u),
        }
    }
    // A via covers the ends of the tracks on it, however short they are.
    out.extend(lines.into_iter().map(|u| Under { size: u.size.max(via), ..u }));
    b.components.iter().rev().for_each(|c| scan.part(c, &mut out));
    if look.single {
        out.sort_by(|a, b| (a.rank, a.miss).cmp(&(b.rank, b.miss)).then(a.size.total_cmp(&b.size)));
    } else {
        sort_seen(&mut out);
    }
    out
}

/// The order of what is seen, as [`under`] tells it.
fn sort_seen(out: &mut [Under]) {
    // The rank of regions and pours: lines, pads and parts have less.
    let flat = |u: &Under| u.rank >= 3;
    // Copper of the active layer that the pointer only just misses goes before a part body.
    let near_miss = out.iter().any(|u| !flat(u) && u.miss && u.zone == Zone::Active);
    let key = |u: &Under| {
        if flat(u) {
            // Regions before pours, the active layer's (and keep-outs) first.
            let (class, other) = if u.rank < 5 { (1, u.rank - 3) } else { (2, u.rank - 5) };
            let height = if other == 0 { 0 } else { u.height };
            return (class, u8::from(u.miss), other, std::cmp::Reverse(height));
        }
        let place = match u.zone {
            Zone::Active => 0,
            Zone::Near => 2,
            Zone::Copper => 4,
            Zone::Other => 6,
        };
        let place = match u.zone {
            // Right after the active layer's near misses.
            Zone::Near if !u.miss && near_miss => 11,
            _ if u.miss => place + 10,
            _ => place,
        };
        let height = if u.zone == Zone::Copper { u.height } else { 0 };
        (0, 0, place, std::cmp::Reverse(height))
    };
    out.sort_by(|a, b| key(a).cmp(&key(b)).then(a.size.total_cmp(&b.size)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::Id;
    use coppercraft_model::geom::{BoardPlacement, Polygon, pt};
    use coppercraft_model::pcb::{Footprint, Pad, PadShape, Pour, RegionKind, Text, Via};

    const MM: i64 = 1_000_000;

    fn item(id: u64, kind: Kind) -> Item {
        Item { id: Id(id), origin: None, net: None, kind }
    }

    fn track(id: u64, layer: Layer, len: i64) -> Item {
        item(id, Kind::Track { layer, a: pt(0, 0), b: pt(len, 0), width: MM / 4 })
    }

    /// Everything at the origin: tracks on both sides, a top pour, and U1 (id 9) with a pad (1),
    /// its designator (2) and an outline (3) there.
    fn board() -> Board {
        let text = |text: &str| Kind::Text(Text { layer: Layer::TopOverlay, at: pt(-MM / 2, -MM / 2), text: text.into(), height: MM, width: None, stroke: MM / 10, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false });
        let pad = Kind::Pad(Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(MM / 2, MM / 2), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None });
        let line = Kind::Track { layer: Layer::TopOverlay, a: pt(-3 * MM, 0), b: pt(3 * MM, 0), width: MM / 10 };
        let edge = Kind::Track { layer: Layer::TopOverlay, a: pt(-3 * MM, 3 * MM), b: pt(3 * MM, 3 * MM), width: MM / 10 };
        let footprint = Footprint { items: vec![item(1, pad), item(2, text(".Designator")), item(3, line), item(4, edge)], ..Default::default() };
        let part = Component { part: Default::default(), id: Id(9), origin: None, designator: "U1".into(), placement: BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false };
        let outline = vec![pt(-9 * MM, -9 * MM), pt(9 * MM, -9 * MM), pt(9 * MM, 9 * MM), pt(-9 * MM, 9 * MM)];
        let pour = Kind::Pour(Pour { name: "P".into(), layer: Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 });
        Board { items: [track(20, Layer::Copper(0), 8 * MM), track(21, Layer::Copper(1), 6 * MM), item(22, pour)].map(Into::into).into(), components: vec![part.into()], ..Default::default() }
    }

    /// A through pad 1 mm on top, 2 mm inside and 4 mm at the bottom is picked as the active layer has it,
    /// loose, in a part, and the other way up in a flipped part.
    #[test]
    fn a_pad_is_picked_by_the_size_it_has_on_the_active_layer() {
        let size = |mm: i64| (PadShape::Rect, pt(mm * MM, mm * MM));
        let hole = Some(coppercraft_model::pcb::Hole { diameter: MM / 2, slot: None, plated: true });
        let pad = Kind::Pad(Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Rect, size: size(1).1, bottom: Some(size(4)), mid: Some(size(2)), expansion: Default::default(), hole, net: None });
        let mut b = board();
        b.items = [item(30, pad.clone())].map(Into::into).into();
        let mut part = (*b.components[0]).clone();
        part.footprint.items = vec![item(1, pad)];
        let (loose, mut flipped) = (Board { components: vec![], ..b.clone() }, part.clone());
        flipped.placement.mirror = true;
        let with = |c: Component| Board { items: vec![], components: vec![c.into()], ..b.clone() };
        let layers = [Layer::Copper(0), Layer::Plane(0), Layer::Copper(1)];
        for (b, want) in [(loose, [1, 2, 4]), (with(part), [1, 2, 4]), (with(flipped), [4, 2, 1])] {
            let mut cache = BoardPickCache::default();
            cache.update(0, 0, &b);
            let half = |l| (1..=5).rev().find(|n| {
                let look = Look { cache: &cache, active: Some(l), shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|k| k.is_some() };
                !under(&b, pt(n * MM / 2 - MM / 10, 0), 0, &look).is_empty()
            });
            assert_eq!(layers.map(half), want.map(Some));
        }
    }

    #[test]
    fn copper_under_a_point_follows_a_pads_middle_and_bottom_shapes() {
        let size = |mm: i64| (PadShape::Rect, pt(mm * MM, mm * MM));
        let hole = Some(coppercraft_model::pcb::Hole { diameter: MM / 2, slot: None, plated: true });
        let pad = Kind::Pad(Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Rect, size: size(1).1, bottom: Some(size(4)), mid: Some(size(2)), expansion: Default::default(), hole, net: Some(NetId(7)) });
        let mut b = board();
        let piece = Item { net: Some(NetId(7)), ..item(30, pad.clone()) };
        b.items = [piece.clone()].map(Into::into).into();
        let mut part = (*b.components[0]).clone();
        part.footprint.items = vec![piece];
        let (loose, mut flipped) = (Board { components: vec![], ..b.clone() }, part.clone());
        flipped.placement.mirror = true;
        let with = |c: Component| Board { items: vec![], components: vec![c.into()], ..b.clone() };
        for (name, b) in [("loose", loose), ("part", with(part)), ("flipped", with(flipped))] {
            let mut cache = BoardPickCache::default();
            cache.update(0, 0, &b);
            let found = |mm: i64| cache.under(&b, pt(mm * MM / 10, 0), 0).next().is_some();
            assert!(found(8), "{name}: inside the middle shape");
            assert!(found(18), "{name}: inside the bottom shape");
            assert!(!found(21), "{name}: outside every shape");
            assert_eq!(cache.land_on(&b, pt(17 * MM / 10, 0), 0, NetId(7), &|_| true), Some(pt(0, 0)), "{name}: the pad is where a route lands");
        }
    }

    /// A crowded board: turned and flipped parts with pads, lines and arcs over loose copper.
    fn crowded() -> Board {
        let mut seed = 7_u64;
        let mut r = |n: i64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) as i64) % n
        };
        let mut b = Board::default();
        let mut kinds = |count: usize, span: i64| -> Vec<Item> {
            (0..count).map(|n| {
                let (at, layer) = (pt(r(span) - span / 2, r(span) - span / 2), [Layer::Copper(0), Layer::Copper(1), Layer::TopOverlay, Layer::MultiLayer][r(4) as usize]);
                let kind = match r(4) {
                    0 => Kind::Track { layer, a: at, b: at + pt(r(4 * MM) - 2 * MM, r(4 * MM) - 2 * MM), width: MM / 5 },
                    1 => Kind::Arc { layer, arc: coppercraft_model::geom::Arc { centre: at, radius: MM + r(MM), start: r(360) as f64, sweep: r(700) as f64 - 350.0 }, width: MM / 5 },
                    2 => Kind::Via(Via { at, diameter: MM / 2, hole: MM / 4, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }),
                    _ => Kind::Pad(Pad { name: "1".into(), at, angle: r(360) as f64, layer, shape: [PadShape::Rect, PadShape::Round][r(2) as usize], size: pt(MM / 2 + r(MM), MM / 2 + r(MM)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }),
                };
                Item { net: Some(NetId(r(50) as u32)), ..item(1 + n as u64, kind) }
            }).collect()
        };
        b.items = kinds(150, 30 * MM).into_iter().map(Into::into).collect::<Vec<_>>().into();
        let parts: Vec<Vec<Item>> = (0..12).map(|_| kinds(8, 6 * MM)).collect();
        for (n, items) in (0_i64..).zip(parts) {
            let placement = BoardPlacement { at: pt((n % 4 - 2) * 7 * MM, (n / 4 - 1) * 8 * MM), rotation: (n * 37) as f64, mirror: n % 2 == 1 };
            b.components.push(Component { part: Default::default(), id: Id(1000 + n as u64), origin: None, designator: format!("U{n}"), placement, footprint: Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false }.into());
        }
        b
    }

    #[test]
    fn looking_only_close_by_finds_what_the_whole_board_would_give() {
        let b = crowded();
        let mut cache = BoardPickCache::default();
        cache.update(0, 0, &b);
        let rank = |l: Layer| match l {
            Layer::TopOverlay => None,
            Layer::Copper(1) => Some(0),
            _ => Some(1),
        };
        let every = super::super::primitives(&b, false);
        let pads = super::super::pads(&b, &|_| true, &|_| true);
        let mut found = 0;
        for (n, tol) in (0..6400_i64).zip([0, 100_000, 400_000].into_iter().cycle()) {
            let q = pt((n % 80 - 40) * 397_001, (n / 80 - 40) * 397_003);
            let whole = every.iter().rev().filter(|x| on_copper(&x.1, q, tol)).filter_map(|x| Some((rank(x.0)?, x.2))).min_by_key(|x| x.0).map(|x| x.1);
            assert_eq!(cache.copper_at(&b, q, tol, &rank), whole, "{q:?} within {tol}");
            found += usize::from(whole.is_some());
            let near: Vec<_> = pads.iter().filter(|p| q.distance(p.0) <= p.1.max(tol) as f64).copied().collect();
            let mut got = super::super::pads_near(&b, &|_| true, &|_| true, Some((q, tol)));
            got.retain(|p| q.distance(p.0) <= p.1.max(tol) as f64);
            assert_eq!(got, near, "pads by {q:?} within {tol}");
        }
        assert!((1000..5400).contains(&found), "{found} places on copper");
    }

    fn at_origin(b: &Board, active: Layer, shown: &dyn Fn(Layer) -> bool) -> Vec<(u64, Option<u64>)> {
        let mut cache = BoardPickCache::default();
        cache.update(0, 0, b);
        under(b, pt(0, 0), 10_000, &Look { cache: &cache, active: Some(active), shown, single: false, looks: &[], drawn: &|_| true, on: &|_| true }).iter().map(|u| (u.id, u.item)).collect()
    }

    /// [`at_origin`] with every layer see-through, so that nothing is hidden and only the order shows.
    fn through(b: &Board, active: Layer) -> Vec<(u64, Option<u64>)> {
        let mut cache = BoardPickCache::default();
        cache.update(0, 0, b);
        let see = super::super::Color32::from_rgba_unmultiplied(200, 0, 0, 128);
        let looks: Vec<LayerLook> = super::super::board_layers(b, &[]).into_iter().map(|l| LayerLook::new(l.0, see, true)).collect();
        under(b, pt(0, 0), 10_000, &Look { cache: &cache, active: Some(active), shown: &|_| true, single: false, looks: &looks, drawn: &|_| true, on: &|_| true }).iter().map(|u| (u.id, u.item)).collect()
    }

    #[test]
    fn the_active_layer_comes_first_then_the_smallest() {
        let b = board();
        let (pad, text, line, part, top, bottom, pour) = ((9, Some(1)), (9, Some(2)), (9, Some(3)), (9, None), (20, None), (21, None), (22, None));
        assert_eq!(through(&b, Layer::Copper(0)), [pad, top, text, part, line, bottom, pour]);
        assert_eq!(through(&b, Layer::Copper(1)), [bottom, pad, top, text, part, line, pour]);
        assert_eq!(through(&b, Layer::TopOverlay), [text, part, line, pad, top, bottom, pour]);
        // Solid copper hides what it is painted over: here the bottom track, then all but it.
        assert_eq!(at_origin(&b, Layer::Copper(0), &|_| true), [pad, top, text, part, line, pour]);
        assert_eq!(at_origin(&b, Layer::Copper(1), &|_| true), [bottom]);
    }

    #[test]
    fn nothing_on_a_hidden_layer_is_listed() {
        let b = board();
        let silk = at_origin(&b, Layer::Copper(0), &|l| l == Layer::TopOverlay);
        assert_eq!(silk, [(9, Some(2)), (9, None), (9, Some(3))]);
        assert_eq!(at_origin(&b, Layer::Copper(0), &|l| l == Layer::Copper(1)), [(21, None)], "a part with every layer hidden is not there");
    }

    #[test]
    fn of_two_pours_or_regions_the_one_on_the_active_layer_comes_first() {
        let mut b = board();
        let mut inner = item(23, b.items[2].kind.clone());
        if let Kind::Pour(p) = &mut inner.kind {
            p.layer = Layer::Copper(1);
            p.outline.iter_mut().for_each(|q| *q = pt(q.x / 2, q.y / 2));
        }
        b.items.push(inner.into());
        b.items.push(region(30, RegionKind::Copper, Layer::Copper(0), 7 * MM).into());
        b.items.push(region(31, RegionKind::Copper, Layer::Copper(1), 5 * MM).into());
        for (active, want) in [(0, [30, 31, 22, 23]), (1, [31, 30, 23, 22])] {
            let list = through(&b, Layer::Copper(active));
            assert_eq!(list[list.len() - 4..].iter().map(|u| u.0).collect::<Vec<_>>(), want, "layer {active}");
        }
    }

    fn region(id: u64, kind: RegionKind, layer: Layer, half: i64) -> Item {
        let square = |h: i64| vec![pt(-h, -h), pt(h, -h), pt(h, h), pt(-h, h)];
        let hole = square(MM).into_iter().map(|q| q + pt(3 * MM, 3 * MM)).collect();
        item(id, Kind::Region { layer, kind, polygon: Polygon { outline: square(half), holes: vec![hole] } })
    }

    #[test]
    fn a_pour_is_picked_on_every_edge_and_within_the_tolerance() {
        let mut b = board();
        let pour = b.items[2].clone();
        b.items = vec![pour];
        b.components.clear();
        let mut cache = BoardPickCache::default();
        cache.update(0, 0, &b);
        let picks = |q: Point, tol: i64| !under(&b, q, tol, &Look { cache: &cache, active: None, shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|_| true }).is_empty();
        for q in [pt(9 * MM, 0), pt(0, 9 * MM), pt(-9 * MM, 0), pt(0, -9 * MM)] {
            assert!(picks(q, 0), "on the outline at {q:?}");
        }
        let tol = MM / 4;
        for q in [pt(9 * MM + tol / 2, 0), pt(0, 9 * MM + tol / 2), pt(-9 * MM - tol / 2, 0), pt(0, -9 * MM - tol / 2)] {
            assert!(picks(q, tol), "just outside the outline at {q:?}");
        }
        assert!(!picks(pt(9 * MM + tol * 2, 0), tol), "past the tolerance");
    }

    #[test]
    fn regions_come_after_everything_on_them_smallest_first() {
        let mut b = board();
        b.items.push(region(30, RegionKind::Copper, Layer::Copper(0), 7 * MM).into());
        b.items.push(region(31, RegionKind::KeepOut, Layer::KeepOut, 6 * MM).into());
        b.items.push(region(32, RegionKind::Cutout, Layer::Copper(1), 5 * MM).into());
        // The other layers' regions as they are painted, not by size.
        for (active, regions) in [(Layer::Copper(0), [31, 30, 32]), (Layer::KeepOut, [31, 30, 32]), (Layer::TopOverlay, [31, 30, 32])] {
            let list = through(&b, active);
            assert_eq!(list[list.len() - 4..], [(regions[0], None), (regions[1], None), (regions[2], None), (22, None)], "{active:?}");
            assert_eq!(list.len(), 10);
        }
        assert!(!at_origin(&b, Layer::Copper(0), &|l| l != Layer::KeepOut).contains(&(31, None)), "hidden");
        // Alone it is taken by a click inside or near its edge, but not in its hole or outside.
        let mut b = Board { items: [region(30, RegionKind::Copper, Layer::Copper(0), 7 * MM)].map(Into::into).into(), ..Default::default() };
        let hit = |b: &Board, q: Point| {
            let mut cache = BoardPickCache::default();
            cache.update(0, 0, b);
            under(b, q, MM / 10, &Look { cache: &cache, active: None, shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|_| true }).len()
        };
        for (x, y, want) in [(0, 0, 1), (7 * MM + MM / 20, 0, 1), (8 * MM, 0, 0), (3 * MM, 3 * MM, 0), (4 * MM - MM / 20, 3 * MM, 1)] {
            assert_eq!(hit(&b, pt(x, y)), want, "{x}, {y}");
        }
        b.items.clear();
        assert_eq!(hit(&b, pt(0, 0)), 0);
    }

    /// A click on a big board looks closely at what is near it, not at every object: the cost of a
    /// click must not grow with the board.
    #[test]
    fn a_click_looks_only_at_what_is_near_it() {
        let far = |n: i64| item(100 + n as u64, Kind::Track { layer: Layer::Copper(0), a: pt(n * MM, 50 * MM), b: pt(n * MM, 60 * MM), width: MM / 4 });
        let looks = |extra: i64| {
            let mut b = board();
            b.items.extend((0..extra).map(|n| far(n).into()));
            let (mut cache, looks) = (BoardPickCache::default(), std::cell::Cell::new(0));
            cache.update(0, 0, &b);
            let on = |_: Option<&Kind>| { looks.set(looks.get() + 1); true };
            assert_eq!(under(&b, pt(0, 0), 10_000, &Look { cache: &cache, active: None, shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &on }).len(), 6);
            looks.get()
        };
        assert_eq!(looks(0), looks(5_000));
    }

    /// The boxes only save time: with and without them the same things are under every point.
    #[test]
    fn the_boxes_hide_nothing_a_click_would_take() {
        use coppercraft_model::geom::Arc;
        let mut b = board();
        let arc = |id, start, sweep| item(id, Kind::Arc { layer: Layer::Copper(0), arc: Arc { centre: pt(4 * MM, -2 * MM), radius: 3 * MM, start, sweep }, width: MM / 3 });
        let pad = |id, shape, hole| Kind::Pad(Pad { name: "1".into(), at: pt(id * MM, 5 * MM), angle: 33.0, layer: Layer::Copper(0), shape, size: pt(2 * MM, MM), bottom: None, mid: None, expansion: Default::default(), hole, net: None });
        let text = Kind::Text(Text { layer: Layer::TopOverlay, at: pt(-6 * MM, -6 * MM), text: "ABC".into(), height: MM, width: None, stroke: MM / 10, angle: 40.0, mirror: true, font: Default::default(), text_box: None, on_baseline: false });
        let more = [
            arc(40, 20.0, 130.0), arc(41, 200.0, -75.0), arc(42, 0.0, 360.0),
            item(43, pad(-5, PadShape::Rect, None)), item(44, pad(-2, PadShape::Round, None)), item(45, pad(2, PadShape::Octagon, None)),
            item(46, text),
            item(47, Kind::Fill { layer: Layer::Copper(0), a: pt(5 * MM, 5 * MM), b: pt(8 * MM, 6 * MM), angle: 25.0 }),
            item(48, Kind::Via(Via { at: pt(-7 * MM, 0), diameter: MM, hole: MM / 2, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() })),
            region(49, RegionKind::Copper, Layer::Copper(0), 5 * MM),
            region(50, RegionKind::Copper, Layer::Copper(0), 0),
        ];
        b.items.extend(more.map(Into::into));
        let (mut boxed, mut plain) = (BoardPickCache::default(), BoardPickCache::default());
        boxed.update(0, 0, &b);
        plain.update(0, 0, &b);
        plain.boxes.clear();
        let mut found = std::collections::HashSet::new();
        for tol in [0, MM / 7, MM] {
            for (x, y) in (-50..=50).flat_map(|x| (-50..=50).map(move |y| (x, y))) {
                let at = |cache| under(&b, pt(x * MM / 5, y * MM / 5), tol, &Look { cache, active: Some(Layer::Copper(0)), shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|_| true });
                let list = at(&boxed);
                assert_eq!(list, at(&plain), "{x}, {y} within {tol}");
                found.extend(list.iter().map(|u| u.id));
            }
        }
        assert!((40..50).all(|id| found.contains(&id)), "{found:?}");
    }

    #[test]
    fn an_item_is_found_by_its_id() {
        let (mut b, mut cache) = (board(), BoardPickCache::default());
        cache.update(0, 0, &b);
        for i in b.items.iter() {
            assert!(std::ptr::eq(cache.item(&b, i.id.0).unwrap(), &**i));
        }
        assert!(cache.item(&b, 9).is_none(), "a part is not a board item");
        // Never another object, even when the board has moved on.
        b.items.remove(0);
        assert!(cache.item(&b, 21).is_none_or(|i| i.id.0 == 21));
        cache.update(1, 0, &b);
        assert_eq!(cache.item(&b, 21).map(|i| i.id.0), Some(21));
    }

    #[test]
    fn a_pad_only_near_the_pointer_comes_after_the_part_it_is_in() {
        let (b, mut cache) = (board(), BoardPickCache::default());
        cache.update(0, 0, &b);
        let list = under(&b, pt(MM, MM), 2 * MM, &Look { cache: &cache, active: Some(Layer::Copper(0)), shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|_| true });
        let at = |item| list.iter().position(|u| u.id == 9 && u.item == item).unwrap();
        assert!(at(None) < at(Some(1)), "{list:?}");
    }

    #[test]
    fn a_via_comes_before_the_short_track_that_ends_on_it() {
        let mut b = board();
        b.items = [track(20, Layer::Copper(0), MM / 10), item(23, Kind::Via(Via { at: pt(0, 0), diameter: 2 * MM, hole: MM, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }))].map(Into::into).into();
        b.components.clear();
        assert_eq!(at_origin(&b, Layer::Copper(0), &|_| true), [(23, None), (20, None)]);
    }

    #[test]
    fn a_dimensions_value_is_picked_where_it_is_written() {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", serde_json::json!({"name": "B"})).unwrap();
        let r = s.run("pcb.place.dimension", serde_json::json!({"board": 0, "a": [0, 0], "b": ["10mm", 0], "offset": "3mm", "direction": "horizontal"})).unwrap();
        let id = r["id"].as_u64().unwrap();
        let b = &s.project.boards[0];
        let Some(Kind::Dimension(d)) = b.items.iter().find(|i| i.id.0 == id).map(|i| &i.kind) else { panic!("no dimension {id}") };
        let shapes = d.shapes();
        let Some(t) = shapes.iter().find_map(|k| match k { Kind::Text(t) => Some(t), _ => None }) else { panic!("no value on dimension {id}") };
        let text: Rect = text_ring(t).into_iter().collect();
        let q = text.centre();
        assert!(shapes.iter().all(|k| match k { Kind::Text(_) => true, s => !hit(s, None, q, 0) }), "the value is clear of the lines");
        let mut cache = BoardPickCache::default();
        cache.update(0, 0, b);
        let look = Look { cache: &cache, active: Some(Layer::Copper(0)), shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|_| true };
        assert_eq!(under(b, q, 0, &look).first().map(|u| u.id), Some(id));
    }

    #[test]
    fn what_is_kept_for_picking_is_what_one_built_from_nothing_has() {
        let mut s = coppercraft_engine::session();
        s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
        let mut kept = BoardPickCache::default();
        let mut mark = 0;
        // Returns how many parts were outlined again: those that lost the mark put on each before.
        let mut check = |s: &coppercraft_engine::Session, step: &str| {
            mark += 1;
            kept.parts.values_mut().for_each(|p| p.texts.push((u64::MAX, Outline::new(vec![]))));
            let b = &s.project.boards[0];
            kept.update(mark, 0, b);
            let mut again = 0;
            for p in kept.parts.values_mut() {
                again += usize::from(p.texts.pop_if(|t| t.0 == u64::MAX).is_none());
            }
            let mut fresh = BoardPickCache::default();
            fresh.update(mark, 0, b);
            let parts = |c: &BoardPickCache| c.parts.iter().map(|(id, p)| (*id, format!("{:?} {:?}", p.body, p.texts))).collect::<std::collections::BTreeMap<_, _>>();
            assert_eq!(parts(&kept), parts(&fresh), "{step}");
            assert_eq!((&kept.text, &kept.boxes, &kept.ids), (&fresh.text, &fresh.boxes, &fresh.ids), "{step}");
            again
        };
        let parts = s.project.boards[0].components.len();
        assert_eq!(check(&s, "the first board"), parts);
        let run = |s: &mut coppercraft_engine::Session, id: &str, p: serde_json::Value| drop(s.run(id, p).unwrap());
        run(&mut s, "pcb.component.place", serde_json::json!({"board": 0, "designator": "R1", "at": ["14mm", "9mm"], "rotation": 90}));
        assert_eq!(check(&s, "a part moved and turned"), 1);
        run(&mut s, "pcb.component.set", serde_json::json!({"board": 0, "designator": "R1", "new_designator": "R100"}));
        assert_eq!(check(&s, "a part renamed"), 1);
        s.undo().unwrap();
        assert_eq!(check(&s, "undo"), 1);
        s.redo().unwrap();
        assert_eq!(check(&s, "redo"), 1);
        run(&mut s, "pcb.component.place", serde_json::json!({"board": 0, "designator": "R100", "at": ["14mm", "9mm"], "bottom": true}));
        assert_eq!(check(&s, "a part on the other side"), 1);
        run(&mut s, "pcb.place.via", serde_json::json!({"board": 0, "at": ["2mm", "2mm"], "net": "GND", "diameter": "0.6mm", "hole": "0.3mm"}));
        assert_eq!(check(&s, "a via"), 0);
        let mut pairs = s.project.boards[0].clone();
        pairs.layer_pairs = vec![(1, 2)];
        s.project.boards[0] = pairs;
        assert_eq!(check(&s, "other layer pairs"), parts);
    }
}
