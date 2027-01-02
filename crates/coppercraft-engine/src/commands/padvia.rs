//! Tools menu items for pads, vias and outlines: Outline Selected Objects, Remove Unused Pad
//! Shapes, Convert Via Style and Convert to Standard Via.

use super::convert::picked;
use super::nettools::{layer_label, layer_of, layer_words};
use super::panelize::{Contour, contour};
use super::{Len, board_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_drc::ItemRef;
use coppercraft_drc::world::{Copper as OnBoard, Shape, World, distance_within};
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, distance_to_segment};
use coppercraft_model::{Id, pcb};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

pub fn all() -> Vec<&'static Command> {
    vec![&OUTLINE, &REMOVE_UNUSED, &VIA_STYLE, &STANDARD_VIA]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    items: Option<Vec<u64>>,
    layer: Option<Value>,
    width: Option<Len>,
    gap: Option<Len>,
    #[serde(default)]
    restore: bool,
    #[serde(default)]
    all: bool,
    from: Option<Value>,
    to: Option<Value>,
    diameter: Option<Len>,
    hole: Option<Len>,
}

// ---- outline

const ERR: Coord = 5_000;

fn circle(c: Point, r: Coord) -> Contour {
    let mut pts = Arc { centre: c, radius: r.max(1_000), start: 0.0, sweep: 360.0 }.flatten(ERR);
    pts.pop();
    contour(&pts)
}

/// A segment widened to `r` each side, with round ends.
fn stadium(a: Point, b: Point, r: Coord) -> Contour {
    if a == b {
        return circle(a, r);
    }
    let ang = ((b.y - a.y) as f64).atan2((b.x - a.x) as f64).to_degrees();
    let mut pts = Arc { centre: b, radius: r, start: ang - 90.0, sweep: 180.0 }.flatten(ERR);
    pts.extend(Arc { centre: a, radius: r, start: ang + 90.0, sweep: 180.0 }.flatten(ERR));
    contour(&pts)
}

/// A rectangle `w` by `h` centred on `c`, turned `angle` degrees.
fn rect(c: Point, w: Coord, h: Coord, angle: f64) -> Contour {
    let (s, co) = angle.to_radians().sin_cos();
    let at = |x: f64, y: f64| Point { x: c.x + (x * co - y * s).round() as Coord, y: c.y + (x * s + y * co).round() as Coord };
    let (x, y) = (w as f64 / 2.0, h as f64 / 2.0);
    contour(&[at(-x, -y), at(x, -y), at(x, y), at(-x, y)])
}

/// The outline of one primitive, grown by `gap`.
fn shapes(k: &pcb::Kind, gap: Coord, out: &mut Vec<Contour>) {
    match k {
        pcb::Kind::Track { a, b, width, .. } => out.push(stadium(*a, *b, width / 2 + gap)),
        pcb::Kind::Arc { arc, width, .. } => out.extend(arc.flatten(ERR).windows(2).map(|w| stadium(w[0], w[1], width / 2 + gap))),
        pcb::Kind::Via(v) => out.push(circle(v.at, v.diameter / 2 + gap)),
        pcb::Kind::Pad(p) => {
            let (w, h) = (p.size.x + 2 * gap, p.size.y + 2 * gap);
            match p.shape {
                pcb::PadShape::Round if w == h => out.push(circle(p.at, w / 2)),
                pcb::PadShape::Round => {
                    let (s, c) = p.angle.to_radians().sin_cos();
                    let half = (w.max(h) - w.min(h)) as f64 / 2.0;
                    let (dx, dy) = if w > h { (half * c, half * s) } else { (-half * s, half * c) };
                    let d = |k: f64| Point { x: p.at.x + (k * dx).round() as Coord, y: p.at.y + (k * dy).round() as Coord };
                    out.push(stadium(d(-1.0), d(1.0), w.min(h) / 2));
                }
                _ => out.push(rect(p.at, w, h, p.angle)),
            }
        }
        pcb::Kind::Fill { a, b, angle, .. } => out.push(rect(Point { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }, (b.x - a.x).abs() + 2 * gap, (b.y - a.y).abs() + 2 * gap, *angle)),
        pcb::Kind::Region { polygon, .. } if polygon.outline.len() >= 3 => {
            for p in coppercraft_pour::grown(polygon, gap) {
                out.push(contour(&p.outline));
            }
        }
        pcb::Kind::Pour(p) if p.outline.len() >= 3 => {
            for p in coppercraft_pour::grown(&Polygon::new(p.outline.clone()), gap) {
                out.push(contour(&p.outline));
            }
        }
        _ => {}
    }
}

cmd!(OUTLINE, "pcb.tools.outline_selected_objects", "Outline Selected Objects", "Draw tracks around the outside of the selected objects (tracks, arcs, pads, vias, fills, regions and components' pads and outlines) on `layer` (the current layer in the app; default Mechanical 1), `width` wide (default 0.2mm, above zero) and `gap` away from them (default 0, not negative). Overlapping objects get one outline. Returns the new track `ids`.", edits: true,
    example: json!({"board": 0, "items": [12], "layer": "mechanical1", "width": "0.2mm"}),
    run: |s, v| {
        let a: A = params("pcb.tools.outline_selected_objects", v)?;
        if a.width.is_some_and(|w| w.0 <= 0) {
            return Err(Error::Refused("width must be more than 0 (for example \"0.2mm\")".into()));
        }
        if a.gap.is_some_and(|g| g.0 < 0) {
            return Err(Error::Refused("gap cannot be negative: give a length such as \"0.2mm\", or leave it out".into()));
        }
        let ids = picked(s, a.board, &a.items);
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let l = match &a.layer {
            Some(x) => layer_of(b, x)?,
            None => pcb::Layer::Mechanical(1),
        };
        let width = a.width.map_or(200_000, |w| w.0);
        let gap = a.gap.map_or(0, |g| g.0) + width / 2;
        let flip = b.flip();
        let mut contours: Vec<Contour> = vec![];
        for i in b.items.iter().filter(|i| ids.contains(&i.id.0)) {
            shapes(&i.kind, gap, &mut contours);
        }
        for c in b.components.iter().filter(|c| ids.contains(&c.id.0)) {
            let pl = c.placement.xf();
            for i in c.footprint.items.iter().filter(|i| !matches!(i.kind, pcb::Kind::Text(_))) {
                shapes(&super::convert::placed(&i.kind, &pl, flip, &c.designator), gap, &mut contours);
            }
        }
        if contours.is_empty() {
            return Err(Error::Refused("select the objects to outline first (tracks, pads, vias, fills, regions or components)".into()));
        }
        let mut o: Overlay<i64> = Overlay::new(contours.iter().map(Vec::len).sum());
        for c in &contours {
            o.add_contour(c, ShapeType::Subject);
        }
        let mut segs: Vec<(Point, Point)> = vec![];
        for shape in o.overlay(OverlayRule::Subject, FillRule::NonZero) {
            for c in shape {
                let pts: Vec<Point> = c.iter().map(|p| Point { x: p.x, y: p.y }).collect();
                segs.extend((0..pts.len()).map(|k| (pts[k], pts[(k + 1) % pts.len()])).filter(|(p, q)| p != q));
            }
        }
        let new: Vec<Id> = segs.iter().map(|_| s.project.new_id()).collect();
        let b = board_mut(s, a.board)?;
        for ((p, q), id) in segs.into_iter().zip(&new) {
            b.items.push(pcb::Item { id: *id, origin: None, net: None, kind: pcb::Kind::Track { layer: l, a: p, b: q, width } }.into());
        }
        Ok(json!({"layer": layer_label(b, l), "ids": new.iter().map(|i| i.0).collect::<Vec<_>>()}))
    });

// ---- unused pad shapes

/// The board's inner signal layers (planes keep their own clearances, not pad shapes).
fn inner_layers(b: &pcb::Board) -> Vec<pcb::Layer> {
    let cu: Vec<pcb::Layer> = b.stack.layers.iter().filter(|l| matches!(l.kind, pcb::StackKind::Signal | pcb::StackKind::Plane)).filter_map(|l| l.layer).collect();
    if cu.len() < 3 {
        return vec![];
    }
    cu[1..cu.len() - 1].iter().copied().filter(|l| matches!(l, pcb::Layer::Copper(_))).collect()
}

/// The pad shapes of `wanted`, on the `inner` layers, that copper touches as DRC sees it (tracks,
/// arcs, fills, regions, poured copper, text, other pads and vias, on the board or in a part), and
/// those a pour's outline reaches, poured or not. Copper of another net does not count; copper of
/// no net does, as it may join something.
fn touched_rings(b: &pcb::Board, inner: &[pcb::Layer], wanted: &HashSet<ItemRef>) -> HashSet<(ItemRef, pcb::Layer)> {
    let mut whole = b.clone();
    whole.stripped.clear();
    let world = World::new(&whole);
    let mut out = HashSet::new();
    for &l in inner {
        let Some(pos) = world.layer_pos(l) else { continue };
        let mut on: Vec<&OnBoard> = world.objs.iter().filter(|o| o.layer == pos).collect();
        on.sort_by_key(|o| o.shape.bbox.min.x);
        let pours: Vec<(Option<pcb::NetId>, Shape)> = b.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pour(p) if p.layer == l => Some((p.net.or(i.net), Shape::polygon(vec![p.outline.clone()]))),
            _ => None,
        }).collect();
        for ring in on.iter().filter(|o| wanted.contains(&o.key)) {
            let touches = |net: Option<pcb::NetId>, shape: &Shape| {
                (net == ring.net || net.is_none() || ring.net.is_none()) && shape.bbox.inflate(TOUCH).intersects(&ring.shape.bbox) && distance_within(shape, &ring.shape, TOUCH as f64).is_some()
            };
            let near = &on[..on.partition_point(|o| o.shape.bbox.min.x <= ring.shape.bbox.max.x + TOUCH)];
            if pours.iter().any(|(net, shape)| touches(*net, shape)) || near.iter().any(|o| o.info != ring.info && touches(o.net, &o.shape)) {
                out.insert((ring.key.clone(), l));
            }
        }
    }
    out
}

/// Nearer than this is touching: a nanometre of rounding on each side, no less than DRC allows.
const TOUCH: Coord = 2;

/// Whether KiCad would keep the pad on `l`: copper of `net` that joins a pad or via of radius `r`
/// at `at`. An area joins it where it covers the centre, which is less than [`touched_rings`] keeps.
fn joined(b: &pcb::Board, l: pcb::Layer, net: Option<pcb::NetId>, at: Point, r: Coord) -> bool {
    let Some(net) = net else { return false };
    b.items.iter().any(|i| match &i.kind {
        pcb::Kind::Track { layer, a, b: e, width } => *layer == l && i.net == Some(net) && distance_to_segment(at, *a, *e) <= (r + width / 2) as f64,
        pcb::Kind::Arc { layer, arc, width } => *layer == l && i.net == Some(net) && arc.flatten(ERR).windows(2).any(|w| distance_to_segment(at, w[0], w[1]) <= (r + width / 2) as f64),
        pcb::Kind::Pour(p) => p.layer == l && p.net.or(i.net) == Some(net) && (Polygon::new(p.outline.clone()).contains(at) || p.fill.iter().any(|f| f.contains(at))),
        pcb::Kind::Region { layer, polygon, kind: pcb::RegionKind::Copper | pcb::RegionKind::Teardrop } => *layer == l && i.net == Some(net) && polygon.contains(at),
        pcb::Kind::Fill { layer, a, b: e, angle } => *layer == l && i.net == Some(net) && Polygon::new(coppercraft_model::outline::fill_ring(*a, *e, *angle)).contains(at),
        _ => false,
    })
}

/// Where a [`pcb::Stripped`] entry is: (net, centre, pad radius, hole radius) of each via or
/// pad it names.
type Spot = (Option<pcb::NetId>, Point, Coord, Coord);

fn spots(b: &pcb::Board) -> std::collections::HashMap<(Id, Option<String>), Vec<Spot>> {
    let mut out: std::collections::HashMap<(Id, Option<String>), Vec<Spot>> = Default::default();
    let size = |p: &pcb::Pad| p.size.x.max(p.size.y) / 2;
    let hole = |p: &pcb::Pad| p.hole.as_ref().map_or(0, |h| h.diameter / 2);
    for i in &b.items {
        match &i.kind {
            pcb::Kind::Via(v) => out.entry((i.id, None)).or_default().push((i.net, v.at, v.diameter / 2, v.hole / 2)),
            pcb::Kind::Pad(p) => out.entry((i.id, None)).or_default().push((p.net.or(i.net), p.at, size(p), hole(p))),
            _ => {}
        }
    }
    for c in &b.components {
        for i in &c.footprint.items {
            match &i.kind {
                pcb::Kind::Via(v) => out.entry((i.id, None)).or_default().push((i.net, c.placement.apply(v.at), v.diameter / 2, v.hole / 2)),
                pcb::Kind::Pad(p) => out.entry((c.id, Some(p.name.clone()))).or_default().push((p.net.or(i.net), c.placement.apply(p.at), size(p), hole(p))),
                _ => {}
            }
        }
    }
    out
}

const CELL: Coord = 2_000_000;

/// The tracks, arcs, copper regions and fills among some items, by layer and place, so that each
/// via looks only at what is near it. Pours are left out: a pour never brings a pad back.
#[derive(Default)]
struct Copper<'a> {
    cells: std::collections::HashMap<(pcb::Layer, Coord, Coord), Vec<&'a pcb::Item>>,
    wide: std::collections::HashMap<pcb::Layer, Vec<&'a pcb::Item>>,
}

impl<'a> Copper<'a> {
    fn new(items: impl Iterator<Item = &'a pcb::Item>) -> Self {
        let mut c = Self::default();
        for i in items.filter(|i| i.net.is_some()) {
            let (l, pts, w): (pcb::Layer, Vec<Point>, Coord) = match &i.kind {
                pcb::Kind::Track { layer, a, b, width } => (*layer, vec![*a, *b], width / 2),
                pcb::Kind::Arc { layer, arc, width } => (*layer, arc.flatten(ERR), width / 2),
                pcb::Kind::Region { layer, polygon, kind: pcb::RegionKind::Copper | pcb::RegionKind::Teardrop } => (*layer, polygon.outline.clone(), 0),
                pcb::Kind::Fill { layer, a, b, angle } => (*layer, coppercraft_model::outline::fill_ring(*a, *b, *angle).into_iter().collect(), 0),
                _ => continue,
            };
            let Some(first) = pts.first() else { continue };
            let (mut lo, mut hi) = (*first, *first);
            for q in &pts {
                lo = Point { x: lo.x.min(q.x), y: lo.y.min(q.y) };
                hi = Point { x: hi.x.max(q.x), y: hi.y.max(q.y) };
            }
            let (x0, x1, y0, y1) = ((lo.x - w).div_euclid(CELL), (hi.x + w).div_euclid(CELL), (lo.y - w).div_euclid(CELL), (hi.y + w).div_euclid(CELL));
            if (x1 - x0 + 1) * (y1 - y0 + 1) > 64 {
                c.wide.entry(l).or_default().push(i);
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    c.cells.entry((l, x, y)).or_default().push(i);
                }
            }
        }
        c
    }

    /// Whether any of it, of `net` on `l`, comes within `r` of `at`.
    fn reaches(&self, l: pcb::Layer, net: Option<pcb::NetId>, at: Point, r: Coord) -> bool {
        if net.is_none() {
            return false;
        }
        let near = ((at.x - r).div_euclid(CELL)..=(at.x + r).div_euclid(CELL))
            .flat_map(|x| ((at.y - r).div_euclid(CELL)..=(at.y + r).div_euclid(CELL)).map(move |y| (l, x, y)))
            .filter_map(|k| self.cells.get(&k));
        near.chain(self.wide.get(&l)).flatten().any(|i| i.net == net && touches(&i.kind, at, r))
    }
}

fn touches(kind: &pcb::Kind, at: Point, r: Coord) -> bool {
    let edge = |ring: &[Point]| (0..ring.len()).any(|k| distance_to_segment(at, ring[k], ring[(k + 1) % ring.len()]) <= r as f64);
    match kind {
        pcb::Kind::Track { a, b, width, .. } => distance_to_segment(at, *a, *b) <= (r + width / 2) as f64,
        pcb::Kind::Arc { arc, width, .. } => arc.flatten(ERR).windows(2).any(|w| distance_to_segment(at, w[0], w[1]) <= (r + width / 2) as f64),
        pcb::Kind::Region { polygon, .. } => polygon.contains(at) || edge(&polygon.outline) || polygon.holes.iter().any(|h| edge(h)),
        pcb::Kind::Fill { a, b, angle, .. } => {
            let p = Polygon::new(coppercraft_model::outline::fill_ring(*a, *b, *angle));
            p.contains(at) || edge(&p.outline)
        }
        _ => false,
    }
}

/// Put back the pad of a stripped via or pad on every layer where an edit from `before` to
/// `after` made a track, arc, copper region or fill of its net come to join it, whichever command
/// did it. A layer whose barrel such copper reached already is left as it was, so flags from an
/// Altium file stay as they came.
pub(crate) fn restore_joined_pads(before: &coppercraft_model::Project, after: &mut coppercraft_model::Project) {
    for board in &mut after.boards {
        if board.stripped.is_empty() {
            continue;
        }
        let Some(old) = before.boards.iter().find(|b| b.id == board.id) else { continue };
        if coppercraft_model::Shared::same(old, board) {
            continue;
        }
        let kept: HashSet<*const pcb::Item> = old.items.iter().map(|i| &**i as *const _).collect();
        // Only the copper this edit made or changed can newly join something that stayed put.
        let changed = Copper::new(board.items.iter().map(|i| &**i).filter(|i| !kept.contains(&(*i as *const _))));
        let (all, was_all) = (std::cell::OnceCell::new(), std::cell::OnceCell::new());
        let (now, was) = (spots(board), spots(old));
        let mut back: Vec<(usize, pcb::Layer)> = vec![];
        for (k, s) in board.stripped.iter().enumerate() {
            let key = (s.id, s.pad.clone());
            let Some(at_now) = now.get(&key) else { continue };
            let at_was = was.get(&key);
            let copper = if at_was == Some(at_now) { &changed } else { all.get_or_init(|| Copper::new(board.items.iter().map(|i| &**i))) };
            for l in &s.layers {
                if !at_now.iter().any(|(net, at, r, _)| copper.reaches(*l, *net, *at, *r)) {
                    continue;
                }
                let already = at_was.is_some_and(|w| {
                    let c = was_all.get_or_init(|| Copper::new(old.items.iter().map(|i| &**i)));
                    w.iter().any(|(net, at, _, hole)| c.reaches(*l, *net, *at, *hole))
                });
                if !already {
                    back.push((k, *l));
                }
            }
        }
        if back.is_empty() {
            continue;
        }
        for (k, l) in back {
            board.stripped[k].layers.retain(|x| *x != l);
        }
        board.stripped.retain(|s| !s.layers.is_empty());
    }
}

/// Whether `v`, as placed on the board, passes `l` between its ends.
fn via_on(v: &pcb::Via, b: &pcb::Board, l: pcb::Layer) -> bool {
    let pos = |x: pcb::Layer| b.stack.layers.iter().filter_map(|s| s.layer).position(|y| y == x);
    match (pos(v.from), pos(v.to), pos(l)) {
        (Some(f), Some(t), Some(x)) => f.min(t) < x && x < f.max(t),
        _ => false,
    }
}

cmd!(REMOVE_UNUSED, "pcb.tools.remove_unused_pad_shapes", "Remove Unused Pad Shapes", "Take the pad shape off inner layers where no copper touches a via or through-hole pad, as fabs prefer for dense boards; the hole stays and the Gerbers leave those pads out. A pad shape stays where copper of its net touches it or a pour of its net reaches it, poured or not (`pad_shapes_kept` counts them). Works on `items` or the selection, or every via and through-hole pad with `all: true`. `restore: true` puts the pad shapes back; a pad also comes back by itself on a layer where a track, arc, copper region or fill of its net comes to join it. Needs a board with inner layers.", edits: true,
    example: json!({"board": 0, "all": true}),
    run: |s, v| {
        let a: A = params("pcb.tools.remove_unused_pad_shapes", v)?;
        let ids = picked(s, a.board, &a.items);
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let want = |id: Id| a.all || ids.contains(&id.0);
        if a.restore {
            let b = board_mut(s, a.board)?;
            let n = b.stripped.len();
            b.stripped.retain(|x| !want(x.id));
            return Ok(json!({"restored": n - b.stripped.len()}));
        }
        let inner = inner_layers(b);
        if inner.is_empty() {
            return Err(Error::Refused("the board has no inner signal layers, so there are no unused inner pad shapes (pcb.stackup sets the layer count)".into()));
        }
        // (id, pad name, what the checker calls it, layers it reaches)
        let mut cands: Vec<(Id, Option<String>, ItemRef, Vec<pcb::Layer>)> = vec![];
        let through = |k: &pcb::Kind| matches!(k, pcb::Kind::Pad(p) if p.hole.is_some() && p.layer == pcb::Layer::MultiLayer);
        for i in b.items.iter().filter(|i| want(i.id)) {
            match &i.kind {
                pcb::Kind::Via(v) => cands.push((i.id, None, ItemRef::Item(i.id), inner.iter().copied().filter(|l| via_on(v, b, *l)).collect())),
                k if through(k) => cands.push((i.id, None, ItemRef::Item(i.id), inner.clone())),
                _ => {}
            }
        }
        for c in b.components.iter().filter(|c| want(c.id)) {
            // Pads of a part that share a name share one entry: only what is bare on all of them.
            let names: std::collections::BTreeSet<&str> = c.footprint.items.iter().filter(|i| through(&i.kind)).filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.name.as_str()) } else { None }).collect();
            cands.extend(names.into_iter().map(|n| (c.id, Some(n.to_string()), ItemRef::Pad { designator: c.designator.clone(), pad: n.to_string() }, inner.clone())));
        }
        if cands.is_empty() {
            return Err(Error::Refused(if a.all { "the board has no vias or through-hole pads".into() } else { "select vias, through-hole pads or components first (or give `all: true`)".into() }));
        }
        let touched = touched_rings(b, &inner, &cands.iter().map(|c| c.2.clone()).collect());
        let mut kept = 0;
        let found: Vec<pcb::Stripped> = cands.into_iter().map(|(id, pad, key, mut layers)| {
            let all = layers.len();
            layers.retain(|l| !touched.contains(&(key.clone(), *l)));
            kept += all - layers.len();
            pcb::Stripped { id, pad, layers }
        }).collect();
        let removed: usize = found.iter().map(|x| x.layers.len()).sum();
        let objects = found.iter().filter(|x| !x.layers.is_empty()).count();
        let b = board_mut(s, a.board)?;
        for x in found {
            b.stripped.retain(|y| !(y.id == x.id && y.pad == x.pad));
            if !x.layers.is_empty() {
                b.stripped.push(x);
            }
        }
        b.stripped.sort_by(|x, y| (x.id, &x.pad).cmp(&(y.id, &y.pad)));
        Ok(json!({"objects": objects, "pad_shapes_removed": removed, "pad_shapes_kept": kept}))
    });

/// KiCad removes unused pads itself, keeping a layer only where something connects, so it gives
/// a different answer where a kept layer has nothing on it or a removed one does.
pub(super) fn kicad_pads_warning(p: &coppercraft_model::Project) -> Option<String> {
    let mut n = 0;
    for b in &p.boards {
        let at = spots(b);
        let inner = inner_layers(b);
        let flip = b.flip();
        let in_parts = b.components.iter().flat_map(|c| c.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Via(_))).map(move |i| (i.id, super::convert::placed(&i.kind, &c.placement.xf(), flip, ""))));
        let vias: std::collections::HashMap<Id, pcb::Via> = b.items.iter().map(|i| (i.id, i.kind.clone())).chain(in_parts).filter_map(|(id, k)| match k {
            pcb::Kind::Via(v) => Some((id, v)),
            _ => None,
        }).collect();
        for s in &b.stripped {
            let Some(at) = at.get(&(s.id, s.pad.clone())) else { continue };
            let reach = inner.iter().filter(|l| s.pad.is_some() || vias.get(&s.id).is_none_or(|v| via_on(v, b, **l)));
            n += usize::from(reach.into_iter().any(|l| at.iter().any(|(net, at, r, _)| s.layers.contains(l) == joined(b, *l, *net, *at, *r))));
        }
    }
    (n > 0).then(|| format!("{n} vias or pads keep or lack inner pad shapes differently from how KiCad works them out (only where something connects): refilling zones in KiCad follows its rule"))
}

// ---- via style

/// The selected vias, or every via on the board with `all`.
fn vias(s: &Session, a: &A) -> Result<Vec<Id>> {
    let ids = picked(s, a.board, &a.items);
    let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
    let out: Vec<Id> = b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Via(_)) && (a.all || ids.contains(&i.id.0))).map(|i| i.id).collect();
    if out.is_empty() {
        return Err(Error::Refused("select one or more vias first (or give their ids in `items`, or `all: true`)".into()));
    }
    Ok(out)
}

fn copper(b: &pcb::Board, v: &Value) -> Result<pcb::Layer> {
    let l = layer_of(b, v)?;
    if !matches!(l, pcb::Layer::Copper(_) | pcb::Layer::Plane(_)) {
        return Err(Error::Refused(format!("{} is not a copper layer: a via runs between copper layers", layer_words(b, l))));
    }
    Ok(l)
}

cmd!(VIA_STYLE, "pcb.tools.convert_via_style", "Convert Via Style", "Change the selected vias: the copper layers they run between (`from` and `to`; top to bottom is a through via, otherwise blind or buried), and their `diameter` and `hole` (both above zero, the hole smaller). Anything not given stays as it is.", edits: true,
    example: json!({"board": 0, "items": [12], "from": "top", "to": "bottom", "diameter": "0.6mm", "hole": "0.3mm"}),
    run: |s, v| {
        let a: A = params("pcb.tools.convert_via_style", v)?;
        if a.diameter.is_some_and(|d| d.0 <= 0) || a.hole.is_some_and(|h| h.0 <= 0) {
            return Err(Error::Refused("`diameter` and `hole` must be more than 0 (for example \"0.6mm\" and \"0.3mm\")".into()));
        }
        let ids = vias(s, &a)?;
        if a.from.is_none() && a.to.is_none() && a.diameter.is_none() && a.hole.is_none() {
            return Err(Error::Refused("give what to change: `from`, `to`, `diameter` or `hole`".into()));
        }
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let from = a.from.as_ref().map(|x| copper(b, x)).transpose()?;
        let to = a.to.as_ref().map(|x| copper(b, x)).transpose()?;
        let b = board_mut(s, a.board)?;
        for i in b.items.iter_mut().filter(|i| ids.contains(&i.id)).map(|i| &mut **i) {
            let pcb::Kind::Via(v) = &mut i.kind else { continue };
            v.from = from.unwrap_or(v.from);
            v.to = to.unwrap_or(v.to);
            v.diameter = a.diameter.map_or(v.diameter, |d| d.0);
            v.hole = a.hole.map_or(v.hole, |h| h.0);
            if v.from == v.to {
                return Err(Error::Refused(format!("via {} would start and end on the same layer: give two different layers", i.id.0)));
            }
            if v.hole >= v.diameter {
                return Err(Error::Refused(format!("via {}: the hole ({} mm) must be smaller than the diameter ({} mm)", i.id.0, v.hole as f64 / 1e6, v.diameter as f64 / 1e6)));
            }
        }
        Ok(json!({"changed": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
    });

cmd!(STANDARD_VIA, "pcb.tools.legacy_tools.convert_to_standard_via", "Convert to Standard Via", "Make the selected vias (or every via with `all: true`) plain through vias, top to bottom, at the size the RoutingVias rule prefers for their net.", edits: true,
    example: json!({"board": 0, "all": true}),
    run: |s, v| {
        let a: A = params("pcb.tools.legacy_tools.convert_to_standard_via", v)?;
        let ids = vias(s, &a)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let bottom = pcb::Layer::Copper((b.stack.copper_count().max(2) - 1) as u8);
        let sizes: Vec<(Id, Coord, Coord)> = b.items.iter().filter(|i| ids.contains(&i.id)).map(|i| {
            let spec = coppercraft_route::preferred_via(b, i.net.unwrap_or(pcb::NetId(u32::MAX)));
            (i.id, spec.diameter, spec.hole)
        }).collect();
        let b = board_mut(s, a.board)?;
        for (id, d, h) in sizes {
            if let Some(pcb::Kind::Via(v)) = b.items.iter_mut().find(|i| i.id == id).map(|i| &mut i.kind) {
                *v = pcb::Via { at: v.at, diameter: d, hole: h, from: pcb::Layer::Copper(0), to: bottom, mask: v.mask };
            }
        }
        Ok(json!({"changed": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
    });

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use coppercraft_model::pcb;
    use serde_json::{Value, json};

    fn usb_led() -> Session {
        let script: Vec<Value> = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        let upto = script.iter().position(|x| x["command"] == "pcb.place.text").unwrap();
        let mut s = crate::session();
        s.run_script(&Value::Array(script[..upto].to_vec())).unwrap();
        s
    }

    fn vias(s: &Session) -> Vec<(u64, pcb::Via)> {
        s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some((i.id.0, v.clone())) } else { None }).collect()
    }

    #[test]
    fn outline_rings_the_selection() {
        let mut s = usb_led();
        let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().clone();
        s.selection = vec![Sel::Board { board: 0, id: r1.id.0 }];
        let r = s.run("pcb.tools.outline_selected_objects", json!({"layer": "mechanical1", "width": "0.1mm", "gap": "0.2mm"})).unwrap();
        let ids: Vec<u64> = r["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        assert!(ids.len() >= 4, "{r}");
        let b = &s.project.boards[0];
        let pads: Vec<_> = r1.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(r1.placement.apply(p.at)) } else { None }).collect();
        for id in &ids {
            let pcb::Kind::Track { layer, a, b: e, width } = b.items.iter().find(|i| i.id.0 == *id).unwrap().kind else { panic!() };
            assert!(layer == pcb::Layer::Mechanical(1) && width == 100_000);
            // Every outline track stays clear of the pad centres.
            assert!(pads.iter().all(|p| coppercraft_model::geom::distance_to_segment(*p, a, e) > 200_000.0));
        }
        assert!(s.run("pcb.tools.outline_selected_objects", json!({"items": []})).is_err());
    }

    #[test]
    fn outline_grows_regions_and_pours_by_the_gap() {
        use coppercraft_model::geom::{Point, distance_to_segment, pt};
        let square = json!([["10mm", "10mm"], ["20mm", "10mm"], ["20mm", "20mm"], ["10mm", "20mm"]]);
        let edge = [pt(10_000_000, 10_000_000), pt(20_000_000, 10_000_000), pt(20_000_000, 20_000_000), pt(10_000_000, 20_000_000)];
        let clearance = |p: Point| (0..4).map(|k| distance_to_segment(p, edge[k], edge[(k + 1) % 4])).fold(f64::INFINITY, f64::min);
        for (command, params) in [
            ("pcb.place.region", json!({"board": 0, "kind": "copper", "layer": "top", "points": square})),
            ("pcb.pour.add", json!({"board": 0, "layer": "top", "points": square})),
        ] {
            let mut s = crate::session();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            let id = s.run(command, params).unwrap()["id"].as_u64().unwrap();
            let r = s.run("pcb.tools.outline_selected_objects", json!({"board": 0, "items": [id], "gap": "0.5mm", "width": "0.2mm", "layer": "mechanical1"})).unwrap();
            let ids: Vec<u64> = r["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
            assert!(!ids.is_empty(), "{command}: {r}");
            let b = &s.project.boards[0];
            for track in ids.iter().map(|id| b.items.iter().find(|i| i.id.0 == *id).unwrap()) {
                let pcb::Kind::Track { a, b: e, .. } = track.kind else { panic!("outline is tracks") };
                assert!(clearance(a) > 500_000.0 && clearance(e) > 500_000.0, "{command}: track {a:?}-{e:?} sits on the outline ({}, {})", clearance(a), clearance(e));
                assert!(clearance(a) < 700_000.0 && clearance(e) < 700_000.0, "{command}: track {a:?}-{e:?} is too far ({}, {})", clearance(a), clearance(e));
            }
        }
    }

    #[test]
    fn via_style_and_standard_via() {
        let mut s = usb_led();
        let (id, v0) = vias(&s)[0].clone();
        s.run("pcb.tools.convert_via_style", json!({"items": [id], "diameter": "0.8mm", "hole": "0.4mm"})).unwrap();
        let v = vias(&s).into_iter().find(|x| x.0 == id).unwrap().1;
        assert!(v.diameter == 800_000 && v.hole == 400_000 && v.from == v0.from && v.to == v0.to);
        assert!(s.run("pcb.tools.convert_via_style", json!({"items": [id], "hole": "0.9mm"})).unwrap_err().to_string().contains("smaller"));
        assert!(s.run("pcb.tools.convert_via_style", json!({"items": [id], "to": "top"})).unwrap_err().to_string().contains("same layer"));
        assert!(s.run("pcb.tools.convert_via_style", json!({"items": [id]})).is_err());
        s.run("pcb.tools.legacy_tools.convert_to_standard_via", json!({"all": true})).unwrap();
        let all = vias(&s);
        assert!(all.iter().all(|(_, v)| v.from == pcb::Layer::Copper(0) && v.to == pcb::Layer::Copper(1) && v.hole < v.diameter));
        assert!(all.iter().find(|x| x.0 == id).unwrap().1.diameter != 800_000, "back to the rule's size");
    }

    #[test]
    fn a_pad_comes_back_when_copper_is_routed_to_it() {
        let mut s = usb_led();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
        let before = s.project.boards[0].stripped.clone();
        let (id, at, net) = {
            let b = &s.project.boards[0];
            let i = b.items.iter().find(|i| i.net.is_some() && matches!(i.kind, pcb::Kind::Via(_)) && !b.stripped_layers(i.id, None).is_empty()).unwrap();
            let pcb::Kind::Via(v) = &i.kind else { unreachable!() };
            (i.id, v.at, b.net_name(i.net.unwrap()).unwrap().to_string())
        };
        let layer = s.project.boards[0].stripped_layers(id, None)[0];
        let pcb::Layer::Copper(n) = layer else { panic!("{layer:?}") };
        // An edit elsewhere leaves every flag alone.
        s.run("pcb.place.line", json!({"board": 0, "layer": n, "points": [[-50_000_000, -50_000_000], [-49_000_000, -50_000_000]], "width": "0.2mm", "net": net})).unwrap();
        assert_eq!(s.project.boards[0].stripped, before);
        s.run("pcb.place.line", json!({"board": 0, "layer": n, "points": [[at.x, at.y], [at.x + 2_000_000, at.y]], "width": "0.2mm", "net": net})).unwrap();
        let b = &s.project.boards[0];
        assert!(!b.stripped_layers(id, None).contains(&layer));
        assert!(before.iter().filter(|x| x.id != id).all(|x| b.stripped.contains(x)));
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.boards[0].stripped, before);
    }

    #[test]
    fn exports_leave_removed_pads_out() {
        let mut s = usb_led();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
        let n = s.project.boards[0].stripped_count();
        let n_objects = s.project.boards[0].stripped.len();
        assert!(n > 0);
        let dir = std::env::temp_dir().join(format!("coppercraft-stripped-exports-{}", std::process::id()));
        // IPC-2581 writes the pads as removed: a stripped via is on the top layer's copper there
        // and not on the inner layer's.
        let file = dir.join("x.xml");
        s.run("export.ipc2581", json!({"path": file})).unwrap();
        let b = &s.project.boards[0];
        let (at, layer) = b.items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Via(v) => b.stripped_layers(i.id, None).first().map(|l| (v.at, *l)),
            _ => None,
        }).unwrap();
        let name = |l: pcb::Layer| b.stack.layers.iter().find(|x| x.layer == Some(l)).unwrap().name.clone();
        let xml = std::fs::read_to_string(&file).unwrap();
        let mm = |v: i64| {
            let t = format!("{:.6}", v as f64 / 1e6).trim_end_matches('0').to_string();
            if t.ends_with('.') { format!("{t}0") } else { t }
        };
        let flash = format!("<Location x=\"{}\" y=\"{}\"/>", mm(at.x), mm(at.y));
        let has = |l: pcb::Layer| xml.split("<LayerFeature ").find(|x| x.starts_with(&format!("layerRef=\"{}\"", name(l)))).is_some_and(|x| x.split("</LayerFeature>").next().unwrap().contains(&flash));
        assert!(has(pcb::Layer::Copper(0)) && !has(layer), "{flash}");
        // KiCad gets its own setting on each, and no warning while it would answer the same.
        let r = s.run("export.kicad", json!({"dir": dir.join("kicad")})).unwrap();
        assert!(!r["warnings"].to_string().contains("vias or pads"), "{r}");
        let board = std::fs::read_to_string(dir.join("kicad").join(r["boards"][0].as_str().unwrap())).unwrap();
        assert!(board.matches("(remove_unused_layers yes)").count() >= n_objects);
        let mut t = s.project.clone();
        t.boards[0].stripped[0].layers.truncate(1);
        assert!(super::kicad_pads_warning(&t).is_some());
        // A new Altium file has them too: nothing to warn of, and the same come back.
        let layers = |b: &pcb::Board| {
            let mut l: Vec<_> = b.stripped.iter().filter(|x| !x.layers.is_empty()).map(|x| (x.pad.clone(), x.layers.clone())).collect();
            l.sort();
            l
        };
        let want = layers(&s.project.boards[0]);
        assert!(want.iter().any(|x| x.0.is_none()) && want.iter().any(|x| x.0.is_some()));
        let r = s.run("export.altium", json!({"dir": dir.join("altium")})).unwrap();
        assert!(!r["warnings"].to_string().contains("inner pads removed"), "{r}");
        let file = std::fs::read_dir(dir.join("altium")).unwrap().map(|f| f.unwrap().path()).find(|f| f.extension().is_some_and(|e| e == "PcbDoc")).unwrap();
        assert_eq!(layers(&coppercraft_altium_import::import(&file).unwrap().project.boards[0]), want);
        // Layer 2 of 4 becomes the bottom of 2: no pad there may stay removed.
        s.run("pcb.stackup", json!({"board": 0, "layers": 2})).unwrap();
        assert!(s.project.boards[0].stripped.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unused_inner_pad_shapes_leave_the_gerbers() {
        let mut s = usb_led();
        assert!(s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap_err().to_string().contains("no inner"));
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        let n = vias(&s).len();
        let inner_flashes = |s: &Session| {
            let c = coppercraft_gerber::collect(&s.project.boards[0], &coppercraft_gerber::Options::default());
            c.copper[1].len() + c.copper[2].len()
        };
        let before = inner_flashes(&s);
        let r = s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
        assert!(r["objects"].as_u64().unwrap() >= n as u64, "{r}");
        assert!(inner_flashes(&s) < before);
        // Saved and read back.
        let dir = std::env::temp_dir().join(format!("coppercraft-stripped-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let back = coppercraft_model::file::open(&coppercraft_model::file::save(&s.project, &dir.join("u.ccprj")).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.boards[0].stripped, s.project.boards[0].stripped);
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true, "restore": true})).unwrap();
        assert_eq!(inner_flashes(&s), before);
    }

    /// A lone board file has no project next id: after one is saved and opened again, ids that
    /// only a split line or a removed pad shape still names must not be handed out again.
    #[test]
    fn a_lone_board_does_not_reuse_ids_it_still_names() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        let split = s.run("pcb.board.split_line.add", json!({"a": ["20mm", "-5mm"], "b": ["20mm", "35mm"]})).unwrap()["id"].as_u64().unwrap();
        let via = s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "SIG"})).unwrap()["id"].as_u64().unwrap();
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"board": 0, "all": true})).unwrap();
        assert!(!s.project.boards[0].stripped_layers(coppercraft_model::Id(via), None).is_empty());
        s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": via}]})).unwrap();

        let dir = std::env::temp_dir().join(format!("coppercraft-lone-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("B.ccpcb");
        s.run("project.save", json!({"path": file})).unwrap();
        let mut back = crate::session();
        back.run("project.open", json!({"path": file})).unwrap();

        let again = back.run("pcb.board.split_line.add", json!({"a": ["40mm", "-5mm"], "b": ["40mm", "35mm"]})).unwrap()["id"].as_u64().unwrap();
        assert_ne!(again, split, "the new split line was given the saved one's id");
        let new_via = back.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "SIG"})).unwrap()["id"].as_u64().unwrap();
        assert_ne!(new_via, via, "the new via was given the deleted via's id");
        assert!(back.project.boards[0].stripped_layers(coppercraft_model::Id(new_via), None).is_empty(), "the deleted via's removed pad shapes came back on the new via");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A via at (5, 10) mm, ring 0.6 mm and hole 0.3 mm, on net SIG of a 4-layer board, then `more`.
    fn one_via(more: &[(&str, Value)]) -> (Session, coppercraft_model::Id) {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        let id = s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "SIG"})).unwrap()["id"].as_u64().unwrap();
        for (command, params) in more {
            s.run(command, params.clone()).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        (s, coppercraft_model::Id(id))
    }

    /// Copper that touches the ring keeps it, however little of the hole it reaches; copper that
    /// stops short of the ring, or is of another net, does not.
    #[test]
    fn a_ring_stays_where_copper_of_its_net_touches_it() {
        let corners = |x: f64| json!([[format!("{x}mm"), "9mm"], ["25mm", "9mm"], ["25mm", "11mm"], [format!("{x}mm"), "11mm"]]);
        let shapes = |x: f64, net: &str| {
            let at = |d: f64| format!("{}mm", x + d);
            [
                ("pcb.place.fill", json!({"board": 0, "layer": 1, "net": net, "a": [at(0.0), "9mm"], "b": ["25mm", "11mm"]})),
                ("pcb.place.region", json!({"board": 0, "kind": "copper", "layer": 1, "net": net, "points": corners(x)})),
                ("pcb.pour.add", json!({"board": 0, "layer": 1, "net": net, "points": corners(x), "settings": {"connect": "direct", "remove_islands": false}})),
                ("pcb.place.line", json!({"board": 0, "layer": 1, "net": net, "points": [[at(0.1), "10mm"], ["25mm", "10mm"]], "width": "0.2mm"})),
                ("pcb.place.pad", json!({"board": 0, "at": [at(0.5), "10mm"], "size": ["1mm", "1mm"], "shape": "rect", "hole": "0.3mm", "name": "1", "net": net})),
            ]
        };
        for (x, net, stays) in [(5.12, "SIG", true), (5.2, "SIG", true), (5.29, "SIG", true), (5.4, "SIG", false), (5.2, "OTHER", false)] {
            for more in shapes(x, net) {
                let (mut s, via) = one_via(std::slice::from_ref(&more));
                let r = s.run("pcb.tools.remove_unused_pad_shapes", json!({"items": [via.0]})).unwrap();
                let pad = more.0 == "pcb.place.pad";
                let want: &[pcb::Layer] = if !stays { &[pcb::Layer::Copper(1), pcb::Layer::Copper(2)] } else if pad { &[] } else { &[pcb::Layer::Copper(2)] };
                assert_eq!(s.project.boards[0].stripped_layers(via, None), want, "{} at {x} on {net}", more.0);
                assert_eq!(r["pad_shapes_removed"], want.len(), "{r}");
                assert_eq!(r["pad_shapes_kept"], 2 - want.len(), "{r}");
            }
        }
    }

    #[test]
    fn a_pour_that_is_not_poured_or_is_out_of_date_keeps_the_ring() {
        let pour = ("pcb.pour.add", json!({"board": 0, "layer": 1, "net": "SIG", "points": [["5.2mm", "9mm"], ["25mm", "9mm"], ["25mm", "11mm"], ["5.2mm", "11mm"]]}));
        for old_fill in [false, true] {
            let (mut s, via) = one_via(std::slice::from_ref(&pour));
            let b: &mut pcb::Board = &mut s.project.boards[0];
            for i in b.items.iter_mut() {
                let pcb::Kind::Pour(p) = &mut i.kind else { continue };
                if old_fill {
                    // Its outline was moved away since: what the Gerbers would plot still touches.
                    assert!(!p.fill.is_empty());
                    p.outline.iter_mut().for_each(|q| q.x += 2_000_000);
                } else {
                    p.fill = Default::default();
                }
            }
            s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
            assert_eq!(s.project.boards[0].stripped_layers(via, None), [pcb::Layer::Copper(2)], "old fill: {old_fill}");
        }
    }

    /// Two overlapping rings can be all that joins a blind via to a through one.
    #[test]
    fn a_ring_stays_where_a_part_or_another_via_touches_it() {
        let (mut s, via) = one_via(&[("pcb.place.via", json!({"board": 0, "at": ["5.5mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "SIG"}))]);
        let blind = vias(&s).iter().map(|v| v.0).find(|id| *id != via.0).unwrap();
        s.run("pcb.tools.convert_via_style", json!({"items": [blind], "from": 0, "to": 1})).unwrap();
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
        assert_eq!(s.project.boards[0].stripped_layers(via, None), [pcb::Layer::Copper(2)]);
        // Copper drawn in a part, on the bottom side: its Copper(2) is the board's Copper(1).
        let (mut s, via) = one_via(&[]);
        let mut part = (*usb_led().project.boards[0].components[0]).clone();
        part.placement = coppercraft_model::geom::BoardPlacement { at: coppercraft_model::geom::pt(5_250_000, 10_000_000), rotation: 0.0, mirror: true };
        let net = s.project.boards[0].net("SIG");
        let end = coppercraft_model::geom::pt(0, 3_000_000);
        part.footprint.items = vec![pcb::Item { id: coppercraft_model::Id(900), origin: None, net, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(2), a: Default::default(), b: end, width: 100_000 } }];
        s.project.boards[0].components.push(part.into());
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"items": [via.0]})).unwrap();
        assert_eq!(s.project.boards[0].stripped_layers(via, None), [pcb::Layer::Copper(2)]);
    }

    #[test]
    fn pads_sharing_a_name_keep_a_layer_any_of_them_uses() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        for x in ["0mm", "5mm"] {
            s.run("pcb.place.pad", json!({"board": 0, "at": [x, 0], "size": ["1.5mm", "1.5mm"], "hole": "0.8mm", "name": "1", "net": "VIN"})).unwrap();
        }
        // The two pads as one part's, with a track on In1 at the first only.
        let id = s.project.boards[0].items[0].id;
        let b: &mut pcb::Board = &mut s.project.boards[0];
        let items = std::mem::take(&mut b.items);
        let mut comp = (*usb_led().project.boards[0].components[0]).clone();
        comp.id = id;
        comp.placement = Default::default();
        comp.footprint.items = items.iter().map(|i| (**i).clone()).collect();
        b.components.push(comp.into());
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [[0, 0], [0, "3mm"]], "width": "0.2mm", "net": "VIN"})).unwrap();
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
        let left = s.project.boards[0].stripped_layers(id, Some("1"));
        assert_eq!(left, [pcb::Layer::Copper(2)]);
    }

    #[test]
    fn routing_to_a_stripped_via_leaves_a_foreign_pour_clear_of_the_pad() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": ["10mm", "10mm"], "net": "A", "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
        // A track over the would-be ring, clear of the barrel, was there before.
        s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": 1, "points": [["1mm", "1mm"], ["19mm", "1mm"], ["19mm", "19mm"], ["1mm", "19mm"]], "settings": {"remove_islands": false}})).unwrap();
        let flags = s.project.boards[0].stripped.clone();
        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert_eq!(s.project.boards[0].stripped, flags, "a pour never brings a pad back");
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["10mm", "10mm"], ["14mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        s.run("pcb.tools.polygon_pours.repour_modified", json!({"board": 0})).unwrap();
        let id = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Via(_))).unwrap().id;
        assert_eq!(s.project.boards[0].stripped_layers(id, None), [pcb::Layer::Copper(2)]);
        let r = s.run("pcb.drc", json!({"board": 0})).unwrap().to_string();
        let found = r.split("\"violations\"").nth(1).unwrap();
        assert!(!found.contains("\"clearance\"") && !found.contains("\"short\""), "{found}");
    }

    #[test]
    fn a_track_over_the_ring_only_does_not_count_as_joined_already() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": ["10mm", "10mm"], "net": "A", "diameter": "1mm", "hole": "0.3mm"})).unwrap();
        s.run("pcb.tools.remove_unused_pad_shapes", json!({"all": true})).unwrap();
        // As from a file: the flag stays although a track crosses the ring.
        let flags = s.project.boards[0].stripped.clone();
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["8mm", "10.45mm"], ["12mm", "10.45mm"]], "width": "0.1mm", "net": "A"})).unwrap();
        s.project.boards[0].stripped = flags;
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["10mm", "10mm"], ["14mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        let id = s.project.boards[0].items[0].id;
        assert_eq!(s.project.boards[0].stripped_layers(id, None), [pcb::Layer::Copper(2)]);
    }

    #[test]
    fn a_pad_is_joined_by_a_turned_fill_where_its_outline_is() {
        use coppercraft_model::geom::{mm, pt};
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["10mm", 0]], "width": "0.25mm", "net": "VIN"})).unwrap();
        s.run("pcb.place.fill", json!({"board": 0, "a": ["3mm", "2.9mm"], "b": ["7mm", "3.1mm"], "net": "VIN"})).unwrap();
        for i in s.project.boards[0].items.iter_mut() {
            if let pcb::Kind::Fill { angle, .. } = &mut i.kind {
                *angle = 45.0;
            }
        }
        let b = &s.project.boards[0];
        let net = b.items.iter().find_map(|i| i.net);
        let joined = |x: f64, y: f64| super::joined(b, pcb::Layer::Copper(0), net, pt(mm(x), mm(y)), mm(0.3));
        assert!(joined(6.4, 4.4), "on the turned end");
        assert!(!joined(6.9, 3.0), "where the fill lay before it turned");
    }
}
