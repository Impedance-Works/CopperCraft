//! PcbDoc into a [`Board`]. Altium stores every primitive in board space, including those of
//! components; footprint primitives are moved into the footprint's own frame here.

use crate::{id, origin};

mod dimensions;

use coppercraft_altium::pcb::{self as ap, Layer as AL, PcbDoc, Primitive, PropRecord};
use coppercraft_model::flip::Flip;
use coppercraft_model::geom::{Arc, BoardPlacement, Coord, Placement, Point, Polygon, pt};
use coppercraft_model::pcb::*;
use coppercraft_model::{Id, Param, Project};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};

pub(crate) fn nm(v: i32) -> Coord {
    ap::units_to_nm(v)
}

fn p(x: i32, y: i32) -> Point {
    pt(nm(x), nm(y))
}

fn len(s: Option<String>) -> Option<Coord> {
    ap::units::parse_length(&s?).map(nm)
}

/// Altium's angle strings (` 1.80000000000000E+0002`) and plain numbers.
fn num(s: Option<String>) -> f64 {
    s.and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
}

fn norm(a: f64) -> f64 {
    let a = a.rem_euclid(360.0);
    if (a - 360.0).abs() < 1e-9 { 0.0 } else { a }
}

pub(crate) struct Ctx<'a> {
    pub(crate) file: &'a str,
    /// Altium layer ids of the copper stack, top to bottom.
    pub(crate) copper: Vec<u8>,
    /// Whether tracks, arcs, fills, texts and pads on Mechanical 17 to 32 are read there. Before
    /// [`HIGH_REV`] they were read on 16, the layer their one byte id names.
    pub(crate) high: bool,
    /// The board from its other side, for the layers of a flipped part.
    pub(crate) flip: Flip,
}

impl<'a> Ctx<'a> {
    /// Of a board in `d` whose component layer pairs are `pairs`.
    pub(crate) fn new(file: &'a str, d: &PcbDoc, pairs: &[(u8, u8)]) -> Ctx<'a> {
        let copper: Vec<u8> = d.copper_layers().iter().map(|l| l.id).collect();
        let flip = Flip::new(copper.len(), pairs);
        Ctx { file, copper, high: true, flip }
    }

    fn n(&self) -> u8 {
        self.copper.len().max(2) as u8
    }

    /// The layer of a record.
    pub(crate) fn of(&self, r: &impl ap::Primitive) -> Layer {
        self.layer(if self.high { r.layer() } else { AL::from_id(r.layer_id()) })
    }

    pub(crate) fn layer(&self, l: AL) -> Layer {
        let pos = |id: u8| self.copper.iter().position(|&c| c == id).map(|p| p as u8);
        match l {
            AL::Top => Layer::Copper(0),
            AL::Bottom => Layer::Copper(self.n() - 1),
            AL::Mid(k) => Layer::Copper(pos(k + 1).unwrap_or(k).min(self.n() - 1)),
            AL::Plane(k) => Layer::Plane(k.saturating_sub(1)),
            AL::TopOverlay => Layer::TopOverlay,
            AL::BottomOverlay => Layer::BottomOverlay,
            AL::TopPaste => Layer::TopPaste,
            AL::BottomPaste => Layer::BottomPaste,
            AL::TopSolder => Layer::TopSolder,
            AL::BottomSolder => Layer::BottomSolder,
            AL::DrillGuide => Layer::DrillGuide,
            AL::KeepOut => Layer::KeepOut,
            AL::Mechanical(k) => Layer::Mechanical(k),
            AL::DrillDrawing => Layer::DrillDrawing,
            AL::MultiLayer => Layer::MultiLayer,
            AL::Unknown(_) => Layer::Mechanical(0),
        }
    }

    /// The copper layers a via's or pad's removed pad flags `ids` name.
    fn removed(&self, ids: Vec<u8>) -> Vec<Layer> {
        ids.into_iter().filter(|l| self.copper.contains(l)).map(|l| self.layer(AL::from_id(l))).collect()
    }

    /// The layer seen from the other side of the board (for bottom-side footprints).
    pub(crate) fn flip(&self, l: Layer) -> Layer {
        l.other_side(self.flip)
    }

    /// The place of copper layer `l` in the stack, as [`coppercraft_model::copper::position`].
    pub(crate) fn place(&self, l: Layer) -> Option<usize> {
        let layers: Vec<Layer> = self.copper.iter().map(|&id| self.layer(AL::from_id(id))).collect();
        coppercraft_model::copper::position(&layers, l)
    }

    /// Where a via of a bottom-side part ends, counted from the other side: always by its place
    /// in the stack, as the place across from an internal plane may be a signal layer.
    pub(crate) fn flip_via(&self, l: Layer) -> Layer {
        self.flip(self.place(l).map_or(l, |p| Layer::Copper(p as u8)))
    }
}

/// Maps board-space geometry into a footprint's frame (the inverse of its placement).
struct Frame {
    pl: Placement,
}

impl Frame {
    fn p(&self, q: Point) -> Point {
        self.pl.unapply(q)
    }
    fn angle(&self, a: f64) -> f64 {
        let d = a - self.pl.rotation;
        norm(if self.pl.mirror { 180.0 - d } else { d })
    }
    fn arc(&self, a: Arc) -> Arc {
        Arc { centre: self.p(a.centre), radius: a.radius, start: self.angle(a.start), sweep: if self.pl.mirror { -a.sweep } else { a.sweep } }
    }
}

fn net(n: Option<u16>) -> Option<NetId> {
    n.map(|n| NetId(u32::from(n)))
}

/// The shape on `slot` of the per-layer block: 0 top, 1 the first inner layer, 31 bottom.
fn shape(code: u8, raw: &[u8], slot: usize) -> PadShape {
    // Altium 18+ keeps round-rect pads as round in the main record with an alternative shape
    // and corner radius (percent) in the size-and-shape block.
    if raw.len() >= 596 && raw[532 + slot] == 9 {
        return PadShape::RoundRect(raw[564 + slot]);
    }
    match code {
        2 => PadShape::Rect,
        3 => PadShape::Octagon,
        9 => PadShape::RoundRect(50),
        _ => PadShape::Round,
    }
}

/// The bottom's shape as it was read before its own corner radius was: never rounded, and the top's
/// where the two differ in the per-layer block alone. A pad with one shape on every layer has it still.
pub(crate) fn plain_bottom(a: &ap::Pad) -> PadShape {
    let as_top = (a.bottom_shape(), a.bottom_size_x(), a.bottom_size_y()) == (a.top_shape(), a.top_size_x(), a.top_size_y());
    if as_top { shape(a.top_shape(), a.prim().sub(5), 0) } else { shape(a.bottom_shape(), &[], 0) }
}

/// The size and shape the pad has on every inner layer, where its stack gives them their own
/// (mode 1, or 2 with a size for each layer). The error is a stack [`Pad::mid`] cannot hold: the
/// inner layers differ, or the file does not give them all.
pub(crate) fn inner(a: &ap::Pad) -> Result<Option<(PadShape, Point)>, ()> {
    let raw = a.prim().sub(5);
    let size = |x: i32, y: i32| if a.slot_along_y() { p(y, x) } else { p(x, y) };
    let real = |s: &(PadShape, Point)| s.1.x > 0 && s.1.y > 0;
    match a.stack_mode() {
        1 => Ok(Some((shape(a.mid_shape(), raw, 1), size(a.mid_size_x(), a.mid_size_y()))).filter(real)),
        2 => {
            // Entry `k` is Mid-Layer `k + 2`'s, by Altium's number and not by place in the stack. Mid-Layer
            // 1 is the record's own middle size, which [`uneven_pads`] looks at.
            let s = a.size_and_shape().ok_or(())?;
            let at = |k: usize| (shape(s.shape(k), raw, k + 1), size(s.size_x(k), s.size_y(k)));
            let first = at(0);
            if real(&first) && (1..29).all(|k| at(k) == first) { Ok(Some(first)) } else { Err(()) }
        }
        _ => Ok(None),
    }
}

/// Says which through-hole pads have inner layers [`inner`] cannot give; `part` names component `c`.
pub(crate) fn uneven_pads(d: &PcbDoc, file: &str, part: impl Fn(usize) -> String) -> Option<String> {
    let copper = d.copper_layers();
    // Nothing is lost on a board known to have no inner signal layer.
    if copper.len() > 1 && !copper.iter().any(|l| (2..=31).contains(&l.id)) {
        return None;
    }
    let n = d.components().len();
    let name = |a: &ap::Pad| owner(a.component(), n).map_or_else(|| format!("free pad {}", a.name()), |c| format!("{}.{}", part(c), a.name()));
    let mut names: Vec<String> = d.pads().iter().filter(|a| a.layer() == AL::MultiLayer && (inner(a).is_err() || first_apart(d, a))).map(name).collect();
    names.dedup();
    let (count, names) = some_of(&names)?;
    Some(format!("{file}: {count} with different sizes or shapes on the inner layers, or not all of them in the file: {names}. CopperCraft keeps one inner size for a pad, so the inner copper at these pads can be wrong here and in Gerbers, and can short to pours and tracks: do not make fab files from this board in CopperCraft yet"))
}

/// Whether pad `a` has another size or shape on Mid-Layer 1, on a board that has it, than on the layer
/// after: it is not in the block that [`inner`] reads for a stack with a size for each layer.
pub(crate) fn first_apart(d: &PcbDoc, a: &ap::Pad) -> bool {
    let apart = a.stack_mode() == 2 && a.size_and_shape().is_some_and(|s| (s.size_x(0), s.size_y(0), s.shape(0)) != (a.mid_size_x(), a.mid_size_y(), a.mid_shape()));
    let on_board = || { let copper = d.copper_layers(); copper.len() < 2 || copper.iter().any(|l| l.id == 2) };
    apart && on_board()
}

/// How many pads `names` are, and the first few of them; None for none.
pub(crate) fn some_of(names: &[String]) -> Option<(String, String)> {
    let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
    (!names.is_empty()).then(|| (if names.len() == 1 { "1 pad".into() } else { format!("{} pads", names.len()) }, format!("{}{more}", names[..names.len().min(8)].join(", "))))
}

/// Says which pads and vias have what the model has no place for: copper off the hole or in another
/// place on each layer, a square hole, a via with a size for each layer. `part` names component `c`.
pub(crate) fn not_held(d: &PcbDoc, file: &str, part: impl Fn(usize) -> String) -> Option<String> {
    let n = d.components().len();
    let name = |a: &ap::Pad| owner(a.component(), n).map_or_else(|| format!("free pad {}", a.name()), |c| format!("{}.{}", part(c), a.name()));
    let off = |a: &ap::Pad| format!("{} by {:.3} mm", name(a), a.furthest_offset() * 2.54e-6);
    let square = |a: &&ap::Pad| a.hole() > 0 && a.size_and_shape().is_some_and(|s| s.hole_shape() == 1);
    let copper: Vec<u8> = d.copper_layers().iter().map(|l| l.id).collect();
    let origin = d.board().and_then(|r| Some(pt(len(r.get("ORIGINX"))?, len(r.get("ORIGINY"))?))).unwrap_or_default();
    let via = |v: &ap::Via| {
        let (at, net) = (p(v.x(), v.y()) - origin, v.net().and_then(|n| d.nets().get(usize::from(n))?.get("NAME")));
        format!("{} at {:.3}, {:.3} mm", net.as_deref().unwrap_or("no net"), at.x as f64 / 1e6, at.y as f64 / 1e6)
    };
    let vias: Vec<String> = d.vias().iter().filter(|v| v.uneven(copper.iter().copied())).map(via).collect();
    let said: Vec<String> = [
        some_of(&d.pads().iter().filter(|a| a.copper_offset().is_none()).map(off).collect::<Vec<_>>()).map(|(count, names)| format!("{count} with copper that is not centred on the hole, or not in the same place on every layer ({names}): it is drawn centred here, so the copper, solder mask and paste are off by that much")),
        some_of(&d.pads().iter().filter(square).map(name).collect::<Vec<_>>()).map(|(count, names)| format!("{count} with a square hole ({names}): it is round here, so a square pin may not fit")),
        some_of(&vias).map(|(count, names)| format!("{} with different diameters on different layers ({names}): one diameter is used on all of them here, so the inner copper can be wrong here and in Gerbers, and can short to pours and tracks or be too thin", count.replace("pad", "via"))),
    ].into_iter().flatten().collect();
    (!said.is_empty()).then(|| format!("{file}: {}. Do not make fab files from a board with them in CopperCraft yet", said.join("; ")))
}

/// What became of polygon `i`, which is not on copper and so is no pour here; `filled` when its
/// regions were read as shapes. A hatched one is tracks and arcs, which are read as any others.
fn off_copper(d: &PcbDoc, i: usize, filled: bool) -> &'static str {
    let mine = |p: Option<u16>| p.map(usize::from) == Some(i);
    if d.polygons()[i].get_bool("SHELVED") == Some(true) {
        "is shelved and not on a copper layer, so it was left out"
    } else if filled || d.tracks().iter().any(|t| mine(t.polygon())) || d.arcs().iter().any(|a| mine(a.polygon())) {
        "is not on a copper layer, so its fill was kept as a plain shape that no longer repours: to change it, edit the shape"
    } else {
        "is not on a copper layer and has no fill in the file, so it was left out and is missing from Gerbers made here: if it should be there, repour it in Altium, save, and import again"
    }
}

/// What a board read before [`PADS_REV`] has otherwise, that only the file tells: pads with copper
/// off their own place, filled polygons off the copper, and a mechanical layer pair counted from 0,
/// both left out.
pub(crate) fn misplaced(d: &PcbDoc, b: &Board) -> Option<String> {
    let layer = |k: &str| d.board()?.get(k)?.trim().strip_prefix("MECHANICAL")?.parse::<u8>().ok();
    let why = if d.pads().iter().any(|a| a.copper_offset().is_some_and(|o| o != (0, 0))) {
        "put pads whose copper is off their centre in the wrong place on"
    } else if b.items.iter().any(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Regions6" && d.regions()[o.index as usize].polygon().is_some_and(|k| usize::from(k) < d.polygons().len()))) {
        "left out the filled polygons that are not on a copper layer, such as silkscreen or solder mask, of"
    } else if layer("MECHPAIR0L1").zip(layer("MECHPAIR0L2")).is_some_and(|first| b.layer_pairs.first() == Some(&first)) {
        "left out the first pair of mechanical layers of"
    } else {
        return None;
    };
    Some(format!("this design was imported by an older CopperCraft, which {why} {}; import it again", b.name))
}

/// The pad, with its copper `off` its own place.
fn pad(cx: &Ctx, a: &ap::Pad, off: (i32, i32)) -> Pad {
    let main = a.prim().sub(4);
    let raw = a.prim().sub(5);
    let ss = a.size_and_shape();
    // A slot along the pad's Y: the pad turned a quarter, its sizes swapped, has it along X.
    let turned = a.slot_along_y();
    let size = |x: i32, y: i32| if turned { p(y, x) } else { p(x, y) };
    let top = (shape(a.top_shape(), raw, 0), size(a.top_size_x(), a.top_size_y()));
    let under = if a.stack_mode() == 0 { plain_bottom(a) } else { shape(a.bottom_shape(), raw, 31) };
    let bot = (under, size(a.bottom_size_x(), a.bottom_size_y()));
    let layer = cx.of(a);
    let i32_at = |o: usize| main.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    // Expansion modes (offsets 101, 102): 2 is a manual value (paste at 86, mask at 90).
    let manual = |mode: usize, at: usize| (main.get(mode) == Some(&2)).then(|| i32_at(at).map(nm)).flatten();
    let hole = (a.hole() > 0).then(|| Hole {
        diameter: nm(a.hole()),
        slot: ss.as_ref().filter(|s| s.hole_shape() == 2 && s.slot_size() > a.hole()).map(|s| nm(s.slot_size())),
        plated: a.plated(),
    });
    Pad {
        name: a.name(),
        at: p(a.x() + off.0, a.y() + off.1),
        angle: norm(a.rotation() + if turned { 90.0 } else { 0.0 }),
        layer,
        shape: top.0,
        size: top.1,
        bottom: (layer == Layer::MultiLayer && bot != top).then_some(bot),
        mid: inner(a).ok().flatten().filter(|m| layer == Layer::MultiLayer && *m != top),
        expansion: Expansion { mask: manual(102, 90), paste: manual(101, 86), tented: Default::default() },
        hole,
        net: net(a.net()),
    }
}

/// Outline vertices of a property record (`VXn`, `VYn`, `KINDn` with arc `CXn`, `CYn`, `Rn`,
/// `SAn`, `EAn`): straight or arc edges from each vertex to the next.
fn outline_edges(r: &PropRecord) -> Vec<Edge> {
    numbered_edges(r).into_iter().map(|(_, e)| e).collect()
}

/// [`outline_edges`], each with the number of the vertex it starts from.
pub(crate) fn numbered_edges(r: &PropRecord) -> Vec<(usize, Edge)> {
    let n = r.pairs().iter().filter(|(k, _)| k.strip_prefix("VX").is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))).count();
    let r = r.values();
    let at = |i: usize| -> Option<Point> { Some(pt(len(r.get(&format!("VX{i}")))?, len(r.get(&format!("VY{i}")))?)) };
    // Altium repeats the first vertex at the end of an outline; that closing point is no edge.
    let trailing = n > 1 && r.get(&format!("KIND{}", n - 1)).and_then(|k| k.trim().parse::<i64>().ok()) != Some(1) && at(0).zip(at(n - 1)).is_some_and(|(a, b)| a == b);
    let mut out = vec![];
    for i in 0..n {
        let (Some(a), Some(b)) = (at(i), at((i + 1) % n)) else { continue };
        if r.get(&format!("KIND{i}")).and_then(|k| k.trim().parse().ok()) == Some(1i64) {
            let c = pt(len(r.get(&format!("CX{i}"))).unwrap_or(0), len(r.get(&format!("CY{i}"))).unwrap_or(0));
            let rad = len(r.get(&format!("R{i}"))).unwrap_or(0);
            let arc = Arc::from_angles(c, rad, num(r.get(&format!("SA{i}"))), num(r.get(&format!("EA{i}"))));
            // Run the arc from this vertex to the next.
            let arc = if arc.start_point().distance(a) <= arc.end_point().distance(a) { arc } else { Arc { start: arc.end_angle(), sweep: -arc.sweep, ..arc } };
            if rad > 0 {
                out.push((i, Edge::Arc { arc }));
                continue;
            }
        }
        if !(trailing && i == n - 1) {
            out.push((i, Edge::Line { a, b }));
        }
    }
    out
}

/// Whether a region is a hole through the board.
pub(crate) fn is_cutout(r: &ap::Region) -> bool {
    r.props().get_bool("ISBOARDCUTOUT") == Some(true) || r.kind() == Some(5)
}

/// The Regions6 records of the board's cutouts, in the order the import has them.
pub(crate) fn cutouts(d: &PcbDoc) -> Vec<usize> {
    let (pours, comps) = (d.polygons().len(), d.components().len());
    d.regions().iter().enumerate().filter(|(_, r)| is_cutout(r) && owner(r.component(), comps).is_none() && r.polygon().is_none_or(|p| usize::from(p) >= pours) && region_polygon(r, false).outline.len() >= 3).map(|(i, _)| i).collect()
}

/// An edge chain as points, arcs flattened to 1 um.
pub(crate) fn edge_points(edges: &[Edge]) -> Vec<Point> {
    let mut out: Vec<Point> = vec![];
    for e in edges {
        let pts = match e {
            Edge::Line { a, b } => vec![*a, *b],
            Edge::Arc { arc } => arc.flatten(1_000),
        };
        for q in pts {
            if out.last() != Some(&q) {
                out.push(q);
            }
        }
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

fn ring(v: &[ap::Vertex]) -> Vec<Point> {
    let mut out: Vec<Point> = v.iter().map(|q| pt(ap::units::units_f_to_nm(q.x).round() as Coord, ap::units::units_f_to_nm(q.y).round() as Coord)).collect();
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// A polygon's name: Altium writes it as character codes (`71,78,68` is GND).
pub(crate) fn polygon_name(stored: &str) -> String {
    let codes: Option<Vec<u16>> = stored.split(',').map(|c| c.parse().ok().filter(|&c| c >= 32)).collect();
    codes.and_then(|c| String::from_utf16(&c).ok()).unwrap_or_else(|| stored.into())
}

/// [`polygon_name`] the other way.
pub(crate) fn polygon_codes(name: &str) -> String {
    name.encode_utf16().map(|c| c.to_string()).collect::<Vec<_>>().join(",")
}

fn region_polygon(r: &ap::Region, shape_based: bool) -> Polygon {
    if shape_based {
        shape_polygon(r)
    } else {
        Polygon { outline: ring(&r.outline(false)), holes: r.holes(false).unwrap_or_default().iter().map(|h| ring(h)).filter(|h| h.len() > 2).collect() }
    }
}

fn shape_polygon(r: &ap::Region) -> Polygon {
    let mut outline = shape_ring(r);
    if outline.len() > 1 && outline.first() == outline.last() {
        outline.pop();
    }
    Polygon { outline, holes: r.holes(true).unwrap_or_default().iter().map(|h| ring(h)).filter(|h| h.len() > 2).collect() }
}

/// The outline of a ShapeBasedRegions6 record, its arcs flattened to 10 degree chords in nm.
fn shape_ring(r: &ap::Region) -> Vec<Point> {
    let sv = r.shape_outline();
    let n = sv.len().saturating_sub(1);
    let at = |x: f64, y: f64| pt(ap::units::units_f_to_nm(x).round() as Coord, ap::units::units_f_to_nm(y).round() as Coord);
    let mut out = vec![];
    for (i, v) in sv.iter().take(n).enumerate() {
        out.push(at(f64::from(v.x), f64::from(v.y)));
        if !v.is_round || v.radius <= 0 {
            continue;
        }
        let next = sv[(i + 1) % n];
        let (cx, cy, rad) = (f64::from(v.cx), f64::from(v.cy), f64::from(v.radius));
        let angle = |x: f64, y: f64| (y - cy).atan2(x - cx).to_degrees();
        let (from, to) = (angle(f64::from(v.x), f64::from(v.y)), angle(f64::from(next.x), f64::from(next.y)));
        let ccw = (from - v.start_angle).rem_euclid(360.0).min((v.start_angle - from).rem_euclid(360.0)) <= (from - v.end_angle).rem_euclid(360.0).min((v.end_angle - from).rem_euclid(360.0));
        let sweep = if ccw { (to - from).rem_euclid(360.0) } else { -(from - to).rem_euclid(360.0) };
        let sweep = if sweep == 0.0 && v.x == next.x && v.y == next.y { if ccw { 360.0 } else { -360.0 } } else { sweep };
        let steps = (sweep.abs() / 10.0).ceil().max(1.0) as usize;
        for k in 1..steps {
            let t = (from + sweep * k as f64 / steps as f64).to_radians();
            out.push(at(cx + rad * t.cos(), cy + rad * t.sin()));
        }
    }
    out.dedup();
    out
}

/// Every region record, from Regions6 and, from [`SHAPE_POUR_REV`], from ShapeBasedRegions6 those
/// that have no Regions6 twin.
fn region_records(d: &PcbDoc, rev: u32) -> Vec<(&ap::Region, bool, &'static str, usize)> {
    let regions = d.regions();
    let mut out: Vec<_> = regions.iter().enumerate().map(|(i, r)| (r, false, "Regions6", i)).collect();
    if rev < SHAPE_POUR_REV {
        return out;
    }
    let shapes = d.shape_regions();
    let mut used = vec![false; shapes.len()];
    for r in regions {
        let Some(at) = r.start(false) else { continue };
        let like = |s: &ap::Region| {
            s.start(true).is_some_and(|v| (v.x - at.x).abs() < 20.0 && (v.y - at.y).abs() < 20.0)
                && (s.component(), s.polygon(), s.layer_id(), s.kind()) == (r.component(), r.polygon(), r.layer_id(), r.kind())
                && is_cutout(s) == is_cutout(r)
        };
        if let Some((k, _)) = shapes.iter().enumerate().find(|(k, s)| !used[*k] && like(s)) {
            used[k] = true;
        }
    }
    out.extend(shapes.iter().enumerate().filter(|(k, _)| !used[*k]).map(|(k, r)| (r, true, "ShapeBasedRegions6", k)));
    out
}

/// The area a stroke primitive covers, its width counted as half on each side.
fn stroke_polygon(kind: &Kind) -> Option<Polygon> {
    let mut rings = coppercraft_model::outline::item_rings(kind, 0)?.into_iter().filter(|r| r.len() >= 3);
    let outline = rings.next()?;
    Some(Polygon { outline, holes: rings.collect() })
}

/// Keep the area of a primitive that belongs to polygon `pi`, as part of its hatched copper.
fn add_hatch(hatch: &mut BTreeMap<u16, Vec<(Layer, Polygon)>>, pi: u16, layer: Layer, kind: &Kind) {
    if layer.is_copper()
        && let Some(poly) = stroke_polygon(kind)
    {
        hatch.entry(pi).or_default().push((layer, poly));
    }
}

/// What Altium poured for polygon `i` where the import keeps no fill: its hatch lines, at their
/// widths, and its shape based regions (their arcs as chords). Only for telling whether it is out
/// of date.
pub(crate) fn unread_copper(d: &PcbDoc, i: usize) -> Vec<Polygon> {
    let mine = |q: Option<u16>| q.map(usize::from) == Some(i);
    let tracks = d.tracks().iter().filter(|t| mine(t.polygon())).map(|t| Kind::Track { layer: Layer::Copper(0), a: p(t.x1(), t.y1()), b: p(t.x2(), t.y2()), width: nm(t.width()) });
    let arcs = d.arcs().iter().filter(|a| mine(a.polygon())).map(|a| Kind::Arc { layer: Layer::Copper(0), arc: Arc::from_angles(p(a.cx(), a.cy()), nm(a.radius()), a.start_angle(), a.end_angle()), width: nm(a.width()) });
    let mut out: Vec<Polygon> = tracks.chain(arcs).filter_map(|k| coppercraft_model::outline::item_rings(&k, 0)).flatten().filter(|r| r.len() >= 3).map(Polygon::new).collect();
    out.extend(d.shape_regions().iter().filter(|r| mine(r.polygon())).map(shape_polygon).filter(|p| p.outline.len() >= 3));
    out
}

/// The farthest a corner may be from the origin: 10 m, in nm.
const FARTHEST: f64 = 10_000_000_000.0;

/// Whether a corner is not a finite place or lies more than 10 m from the origin.
fn far(x: f64, y: f64) -> bool {
    let side = |v: f64| !v.is_finite() || v.abs() > FARTHEST;
    side(x) || side(y)
}

/// The kind of object in `d` with a corner that is not finite or more than 10 m from the origin: a
/// region, polygon, board outline or 3D body.
fn far_object(d: &PcbDoc) -> Option<&'static str> {
    let ring_far = |v: &[ap::Vertex]| v.iter().any(|q| far(ap::units::units_f_to_nm(q.x), ap::units::units_f_to_nm(q.y)));
    let outline_far = |r: &PropRecord, unreadable: bool| {
        let v = r.values();
        let side_far = |s: String| coppercraft_model::rules::parse_length(&s).map_or(unreadable, |nm| far(nm as f64, 0.0));
        r.pairs().iter().filter_map(|(k, _)| k.strip_prefix("VX").filter(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))).any(|n| ["VX", "VY"].iter().any(|p| v.get(&format!("{p}{n}")).is_some_and(side_far)))
    };
    if d.regions().iter().any(|r| ring_far(&r.outline(false)) || r.holes(false).unwrap_or_default().iter().any(|h| ring_far(h))) {
        return Some("region");
    }
    if d.polygons().iter().any(|r| outline_far(r, true)) {
        return Some("polygon");
    }
    if d.board().is_some_and(|r| outline_far(r, false)) {
        return Some("board outline");
    }
    if d.bodies().iter().any(|b| ring_far(&b.outline(false))) {
        return Some("3D body");
    }
    None
}

/// A damaged board: a corner in a region, polygon, board outline or 3D body is more than 10 m from
/// the origin or not a finite number.
pub(crate) fn damaged(file: &str, d: &PcbDoc) -> Option<crate::Error> {
    let kind = far_object(d)?;
    Some(crate::Error::Read {
        path: file.into(),
        msg: format!("the {kind} has a corner that is more than 10 m from the origin or is not a finite number, so the file is damaged: open the file in Altium and save it again, or use an older copy"),
    })
}

/// The import revision boards are stamped with: 2 reads the whole stack (mask, plies, types), and
/// rules and stack are written back; 3 reads a slot along its pad's Y as the pad turned a quarter;
/// 4 reads component classes; 5 reads a pad's own size on the inner layers; 6 reads it from a pad
/// with a size for each layer too; 7 has the layers of a via in a bottom-side part seen from that
/// part's side ([`coppercraft_model::pcb::VIA_REV`]); 8 reads keepouts on copper layers;
/// 9 reads solder mask openings ([`MASK_REV`]); 10: see [`NAMES_REV`]; 11: see [`PART_NAMES_REV`];
/// 12: see [`SPLIT_REV`], [`HIGH_REV`] and [`TENT_REV`]; 13: see [`PADS_REV`]; 14: see [`ISLANDS_REV`];
/// 15: see [`OWN_REV`]; 16: see [`crate::TUNING_REV`]; 17: see [`DIMENSION_REV`];
/// 18: see [`KEEPOUT_ARC_REV`]; 19 to 21 and 24 are changes not merged here yet; 22: see [`PART_PARAMS_REV`];
/// 23: see [`SHAPE_POUR_REV`]; 25: see [`CHANNEL_REV`]; 26: see [`TEARDROP_REV`];
/// 27 and 28 are not used; 29: see [`PLANE_VOID_REV`]; 30: see [`BASELINE_REV`]; 31: see
/// [`LOCK_REV`].
pub(crate) const BOARD_REV: u32 = LOCK_REV;
/// The [`BOARD_REV`] from which the lock of a track, an arc, a via, a fill and a pour is read.
pub const LOCK_REV: u32 = BASELINE_REV + 1;
/// The [`BOARD_REV`] from which text and the copper of parts drawn on an internal plane are voids.
pub use coppercraft_model::pcb::PLANE_VOID_REV;
/// The [`BOARD_REV`] from which TrueType text without a box has its place on the baseline, where
/// its ink starts ([`coppercraft_model::pcb::Text::on_baseline`]).
pub const BASELINE_REV: u32 = PLANE_VOID_REV + 1;
/// The [`BOARD_REV`] from which copper that Altium marks as a teardrop is one here, not plain copper.
pub const TEARDROP_REV: u32 = CHANNEL_REV + 1;
/// The [`BOARD_REV`] from which a part whose record holds its sheet's name has its channel's
/// ([`coppercraft_connect::channels::name_board`]).
pub(crate) const CHANNEL_REV: u32 = 25;
/// The [`BOARD_REV`] from which copper of pours stored only as shape based regions, and of
/// hatched polygons, is read.
pub const SHAPE_POUR_REV: u32 = 23;
/// The [`BOARD_REV`] from which a part's parameters other than Comment and Description are read
/// from PrimitiveParameters.
pub const PART_PARAMS_REV: u32 = 22;
/// The [`BOARD_REV`] from which a keepout arc on copper is read with room for its chords, so a
/// chord never cuts into the true arc.
pub const KEEPOUT_ARC_REV: u32 = DIMENSION_REV + 1;
/// The [`BOARD_REV`] from which dimensions are read.
pub const DIMENSION_REV: u32 = crate::TUNING_REV + 1;
/// The [`BOARD_REV`] from which a board says which tracks have settings of their own in the file;
/// those in a union from [`crate::TUNING_REV`].
pub const OWN_REV: u32 = ISLANDS_REV + 1;
/// The [`BOARD_REV`] from which a polygon has its smallest island, and one on no net its dead copper
/// removed.
pub const ISLANDS_REV: u32 = PADS_REV + 1;
/// The [`BOARD_REV`] from which a solder mask rule covers vias.
pub(crate) const TENT_REV: u32 = SPLIT_REV;
/// The [`BOARD_REV`] from which a second document of the same name keeps its folder in `file`.
pub(crate) const NAMES_REV: u32 = MASK_REV + 1;
/// The [`BOARD_REV`] from which a part has the board's name for it ([`names`]), not the sheet's.
pub(crate) const PART_NAMES_REV: u32 = NAMES_REV + 1;
/// The [`BOARD_REV`] from which the areas of a split plane are filled ([`planes`]).
pub(crate) const SPLIT_REV: u32 = PART_NAMES_REV + 1;
/// The [`BOARD_REV`] from which objects on Mechanical 17 to 32 are read there, not on 16.
pub(crate) const HIGH_REV: u32 = SPLIT_REV;
/// The [`BOARD_REV`] from which the inner layers a through-hole pad was removed on are read, a pad
/// is where its copper is ([`ap::Pad::copper_offset`]), a text has its box, and the fill of a polygon
/// off the copper is kept.
pub(crate) use coppercraft_model::pcb::PADS_REV;
/// The [`BOARD_REV`] from which a size for each layer is read.
pub(crate) const LAYERS_REV: u32 = 6;
/// The [`BOARD_REV`] from which a pad's own size on the inner layers is read.
pub(crate) const MID_REV: u32 = 5;
/// The [`BOARD_REV`] from which component classes are read.
pub(crate) const CLASS_REV: u32 = 4;
/// The [`BOARD_REV`] from which slotted holes that run across their pads are read turned.
pub(crate) const SLOT_REV: u32 = 3;
/// The first revision that read the whole stack.
pub(crate) const STACK_REV: u32 = 2;

/// A board's stack and the file row behind each of its layers.
pub(crate) struct StackRead {
    pub(crate) file: ap::stack::Stack,
    pub(crate) stack: LayerStack,
    /// For each layer of `stack`, its row in `file`.
    pub(crate) rows: Vec<Option<usize>>,
    /// Values the file does not give, as assumed here.
    assumed: Vec<String>,
    /// Rows of the file that were not brought across.
    skipped: Vec<String>,
}

impl StackRead {
    fn push(&mut self, l: StackLayer, row: Option<usize>) {
        self.stack.layers.push(l);
        self.rows.push(row);
    }
}

pub(crate) fn stack_rows(d: &PcbDoc, cx: &Ctx) -> StackRead {
    use ap::stack::{CORE, PREPREG, Row, RowKind};
    let mut out = StackRead { file: ap::stack::Stack::default(), stack: LayerStack::default(), rows: vec![], assumed: vec![], skipped: vec![] };
    let file = d.stack();
    let thick = |out: &mut StackRead, r: Option<&Row>, name: &str, or: Coord| {
        r.and_then(|r| r.thickness.value).map(nm).unwrap_or_else(|| {
            out.assumed.push(format!("{name} {} um thick", or / 1000));
            or
        })
    };
    let side = |out: &mut StackRead, al: AL, name: &str, kind: StackKind| {
        let at = file.rows.iter().position(|r| r.kind == RowKind::Side(al));
        let r = at.map(|i| &file.rows[i]);
        let mask = r.filter(|_| kind == StackKind::SolderMask);
        let thickness = if kind == StackKind::SolderMask { thick(out, r, name, 10_000) } else { 0 };
        let old = || -> Option<String> { d.board()?.get(&format!("LAYER{}NAME", al.id()?)).map(|v| v.trim().to_string()).filter(|s| !s.is_empty()) };
        let l = StackLayer { layer: Some(cx.layer(al)), name: r.and_then(|r| r.name.value.clone()).or_else(old).unwrap_or_else(|| name.into()), kind, thickness, material: mask.and_then(|r| r.material.value.clone()).unwrap_or_default(), dielectric_constant: mask.and_then(|r| r.constant.value), ply: None, altium: None };
        out.push(l, at);
    };
    side(&mut out, AL::TopOverlay, "Top Overlay", StackKind::Overlay);
    side(&mut out, AL::TopPaste, "Top Paste", StackKind::Paste);
    side(&mut out, AL::TopSolder, "Top Solder", StackKind::SolderMask);
    let is_copper = |r: &Row| matches!(r.kind, RowKind::Copper(_));
    let first = file.rows.iter().position(is_copper).unwrap_or(0);
    let last = file.rows.iter().rposition(is_copper).unwrap_or(0);
    let copper = |name: &str, al: AL, thickness: Coord| StackLayer { layer: Some(cx.layer(al)), name: name.into(), kind: if matches!(al, AL::Plane(_)) { StackKind::Plane } else { StackKind::Signal }, thickness, material: "Copper".into(), dielectric_constant: None, ply: None, altium: al.id() };
    let (mut n, mut plies) = (0usize, 0usize);
    for (i, r) in file.rows.iter().enumerate() {
        match r.kind {
            RowKind::Copper(al) => {
                if n > 0 && plies == 0 {
                    let name = format!("Dielectric {n}");
                    let l = StackLayer { layer: None, thickness: thick(&mut out, None, &name, 200_000), name, kind: StackKind::Dielectric, material: String::new(), dielectric_constant: None, ply: None, altium: None };
                    out.push(l, None);
                }
                let name = r.name.value.clone().unwrap_or_else(|| al.name());
                let t = thick(&mut out, Some(r), &name, 35_000);
                out.push(copper(&name, al, t), Some(i));
                (n, plies) = (n + 1, 0);
            }
            RowKind::Dielectric if i > first && i < last => {
                plies += 1;
                let name = r.name.value.clone().unwrap_or_else(|| if plies == 1 { format!("Dielectric {n}") } else { format!("Dielectric {n}.{plies}") });
                let ply = match r.ply.value {
                    Some(CORE) => Some(Ply::Core),
                    Some(PREPREG) => Some(Ply::Prepreg),
                    _ => None,
                };
                let thickness = thick(&mut out, Some(r), &name, 200_000);
                out.push(StackLayer { layer: None, name, kind: StackKind::Dielectric, thickness, material: r.material.value.clone().unwrap_or_default(), dielectric_constant: r.constant.value, ply, altium: None }, Some(i));
            }
            RowKind::Side(_) => {}
            RowKind::Dielectric | RowKind::Other => out.skipped.push(r.name.value.clone().unwrap_or_else(|| format!("row {}", i + 1))),
        }
    }
    if n == 0 {
        for l in d.copper_layers() {
            out.push(copper(&l.name, AL::from_id(l.id), 35_000), None);
        }
    }
    side(&mut out, AL::BottomSolder, "Bottom Solder", StackKind::SolderMask);
    side(&mut out, AL::BottomPaste, "Bottom Paste", StackKind::Paste);
    side(&mut out, AL::BottomOverlay, "Bottom Overlay", StackKind::Overlay);
    out.file = file;
    out
}

/// Altium checks only the kinds it has rules for. A disabled rule keeps our DRC from filling in a
/// default for the rest, so the imported board passes what it passed in Altium: one for each kind
/// that is not in `rules`.
pub(crate) fn fillers(rules: &[Rule]) -> Vec<Rule> {
    let kinds = [RuleKind::MinimumAnnularRing, RuleKind::BoardOutlineClearance, RuleKind::HoleSize, RuleKind::Width, RuleKind::Clearance, RuleKind::ShortCircuit, RuleKind::UnRoutedNet];
    let missing = kinds.into_iter().filter(|k| !rules.iter().any(|r| r.kind() == *k));
    (rules.len() as i64 + 1..).zip(missing).map(|(n, kind)| {
        let mut r = Rule::new(kind.clone(), &format!("{kind}_NotInAltium"), n);
        r.set_enabled(false);
        r.set("COMMENT", "Not checked in the Altium design. Enable it to check this board for it.");
        r
    }).collect()
}

/// The stack, with a warning for all of it the file did not say.
fn stack(d: &PcbDoc, cx: &Ctx, warnings: &mut Vec<String>) -> LayerStack {
    let r = stack_rows(d, cx);
    let some = |v: &[String]| if v.len() > 8 { format!("{} and {} more", v[..8].join(", "), v.len() - 8) } else { v.join(", ") };
    let fix = "set it under Design > Layer Stack Manager (pcb.stackup.layer)";
    if r.file.copper().count() == 0 {
        warnings.push(format!("{}: the file gives no layer stack, so the board has {} copper layer(s) at assumed thicknesses; {fix}, or pcb.stackup for the layer count", cx.file, r.stack.copper_count()));
    } else if !r.assumed.is_empty() {
        warnings.push(format!("{}: the file does not give all of the layer stack, so these are assumed: {}; {fix}", cx.file, some(&r.assumed)));
    }
    if !r.skipped.is_empty() {
        warnings.push(format!("{}: layer stack rows outside the copper or of a kind not known here were not imported: {}", cx.file, some(&r.skipped)));
    }
    if let Some(b) = d.board().filter(|_| r.file.newer) {
        let (now, older) = (r.file.copper().map(|c| c.0).collect::<Vec<_>>(), ap::stack::Stack::older_copper(b));
        if older.len() > 1 && older != now {
            warnings.push(format!("{}: the file keeps two layer stacks that differ ({} and {} copper layers); the newer one was imported, so check the layers", cx.file, now.len(), older.len()));
        }
    }
    r.stack
}

/// The stack as boards of import revision 1 have it, to tell their edits from what they lack.
pub(crate) fn stack_rev1(d: &PcbDoc, cx: &Ctx) -> LayerStack {
    let b = d.board();
    let key = |k: String| b.and_then(|b| b.get(&k));
    let side = |layer, name: &str, kind, thick: Coord| StackLayer { layer: Some(layer), name: name.into(), kind, thickness: thick, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut layers = vec![
        side(Layer::TopOverlay, "Top Overlay", StackKind::Overlay, 0),
        side(Layer::TopPaste, "Top Paste", StackKind::Paste, 0),
        side(Layer::TopSolder, "Top Solder", StackKind::SolderMask, 10_000),
    ];
    for (i, l) in d.copper_layers().iter().enumerate() {
        let al = AL::from_id(l.id);
        let plane = matches!(al, AL::Plane(_));
        let layer = cx.layer(al);
        layers.push(StackLayer {
            layer: Some(layer),
            name: key(format!("LAYER{}NAME", l.id)).unwrap_or_else(|| l.name.clone()),
            kind: if plane { StackKind::Plane } else { StackKind::Signal },
            thickness: len(key(format!("LAYER{}COPTHICK", l.id))).unwrap_or(35_000),
            material: "Copper".into(),
            dielectric_constant: None,
            ply: None,
            altium: None,
        });
        if i + 1 < cx.copper.len() {
            layers.push(StackLayer {
                layer: None,
                name: format!("Dielectric {}", i + 1),
                kind: StackKind::Dielectric,
                thickness: len(key(format!("LAYER{}DIELHEIGHT", l.id))).unwrap_or(200_000),
                material: key(format!("LAYER{}DIELMATERIAL", l.id)).unwrap_or_default(),
                dielectric_constant: key(format!("LAYER{}DIELCONST", l.id)).and_then(|v| v.trim().parse().ok()),
                ply: None,
                altium: None,
            });
        }
    }
    layers.push(side(Layer::BottomSolder, "Bottom Solder", StackKind::SolderMask, 10_000));
    layers.push(side(Layer::BottomPaste, "Bottom Paste", StackKind::Paste, 0));
    layers.push(side(Layer::BottomOverlay, "Bottom Overlay", StackKind::Overlay, 0));
    LayerStack { layers }
}

/// Where a primitive goes: free on the board, or into component `c`'s footprint.
fn owner(comp: Option<u16>, count: usize) -> Option<usize> {
    comp.map(usize::from).filter(|&c| c < count)
}

/// An Altium TrueType font as the nearest bundled family ([`crate::family_of`]), keeping bold
/// and italic. Stroke and barcode text stay stroke, at Altium's spacing.
fn font_of(tt: Option<(String, bool, bool)>) -> coppercraft_model::pcb::TextFont {
    let Some((name, bold, italic)) = tt else { return coppercraft_model::pcb::TextFont::StrokeAltium };
    coppercraft_model::pcb::TextFont::TrueType { family: crate::family_of(&name).into(), bold, italic }
}

pub fn board(project: &mut Project, d: &PcbDoc, file: &str, warnings: &mut Vec<String>) -> Board {
    board_as(project, d, file, warnings, BOARD_REV, layer_pairs(d))
}

/// The mechanical layers that swap when a part is flipped (the component layer pairs of View
/// Configuration), in the order of the file.
pub(crate) fn layer_pairs(d: &PcbDoc) -> Vec<(u8, u8)> {
    let Some(r) = d.board() else { return vec![] };
    let layer = |n: usize, side: u8| r.get(&format!("MECHPAIR{n}L{side}"))?.trim().strip_prefix("MECHANICAL")?.parse().ok();
    (1..=32).filter_map(|n| Some((layer(n, 1)?, layer(n, 2)?))).collect()
}

/// Write them into the record of a new board. One without pairs of its own is left without, as
/// importing it gives the same board.
pub(crate) fn write_layer_pairs(r: &mut PropRecord, b: &Board) {
    for (n, (one, other)) in (1..).zip(&b.layer_pairs) {
        r.set(&format!("MECHPAIR{n}L1"), &format!("MECHANICAL{one}"));
        r.set(&format!("MECHPAIR{n}L2"), &format!("MECHANICAL{other}"));
    }
}

/// The names the board gives its mechanical layers, where they are not their usual ones.
fn mechanical_names(d: &PcbDoc) -> BTreeMap<u8, String> {
    let mut out = BTreeMap::new();
    let Some(r) = d.board() else { return out };
    for (prefix, sep) in [("V9_STACK_LAYER", "_"), ("LAYER_V8_", "")] {
        let mut found = BTreeMap::new();
        for i in 0.. {
            let Some(id) = r.get(&format!("{prefix}{i}{sep}LAYERID")) else { break };
            if let Ok(v) = id.trim().parse::<u32>()
                && v & 0xFFFF_0000 == 0x0102_0000
                && let Some(name) = r.get(&format!("{prefix}{i}{sep}NAME")).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
            {
                found.insert((v & 0xFF) as u8, name);
            }
        }
        if !found.is_empty() {
            out = found;
            break;
        }
    }
    for n in 1..=16u8 {
        if let Some(name) = r.get(&format!("LAYER{}NAME", 56 + n)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            out.entry(n).or_insert(name);
        }
    }
    out.retain(|n, name| (1..=32).contains(n) && *name != AL::Mechanical(*n).name());
    out
}

/// What the board calls each part: the text of its designator. On a repeated sheet that is the
/// channel's own name (J15A), and `SOURCEDESIGNATOR` is the one on the sheet (J15).
pub(crate) fn names(d: &PcbDoc) -> Vec<Option<String>> {
    let mut out = vec![None; d.components().len()];
    for t in d.texts().iter().filter(|t| t.prim().sub(0).get(41) == Some(&1)) {
        if let Some(c) = owner(t.component(), out.len()).filter(|&c| out[c].is_none()) {
            out[c] = Some(d.text_string(t).trim().to_string()).filter(|n| !n.is_empty() && !n.starts_with('.'));
        }
    }
    out
}

/// The board as import revision `rev` read it, as far as keepouts ([`crate::keepout`]) and the
/// names of parts go. `layer_pairs` are those it flips parts by, which an import before they were
/// read does not have.
pub(crate) fn board_as(project: &mut Project, d: &PcbDoc, file: &str, warnings: &mut Vec<String>, rev: u32, layer_pairs: Vec<(u8, u8)>) -> Board {
    let (mut b, planes) = unpoured(project, d, file, warnings, rev, layer_pairs);
    fill_planes(&mut b, &planes, file, warnings);
    // Altium's stored fills are current as imported: they go stale only when something changes.
    coppercraft_pour::adopt(&mut b);
    b
}

/// [`board_as`] without the slow part: its plane pours, whose ids come with it, are not filled,
/// and no pour has its hash. All else is the same.
pub(crate) fn unpoured(project: &mut Project, d: &PcbDoc, file: &str, warnings: &mut Vec<String>, rev: u32, layer_pairs: Vec<(u8, u8)>) -> (Board, Vec<Id>) {
    let cx = Ctx { high: rev >= HIGH_REV, ..Ctx::new(file, d, &layer_pairs) };
    let mut b = Board { id: id(project), name: crate::base_name(file).trim_end_matches(".PcbDoc").trim_end_matches(".pcbdoc").into(), file: file.into(), stack: stack(d, &cx, warnings), layer_pairs, mechanical_names: mechanical_names(d), imported: BOARD_REV, ..Default::default() };

    let waived = d.compound.stream("/WaivedViolations/Header").and_then(|h| Some(u32::from_le_bytes(h.get(..4)?.try_into().ok()?))).unwrap_or(0);
    if waived > 0 {
        warnings.push(format!("{file}: {waived} waived design rule violation(s) were not imported, so the check here lists them again. Exporting over this file keeps them, but a new Altium file will not have them: waive them again there"));
    }
    if let Some(r) = d.board() {
        for (i, key, text) in r.outline_unreadable() {
            warnings.push(format!("{file}: board outline corner {i} has an unreadable value ({key}{i} is \"{text}\"): that corner was left out of the board outline, so it has a gap there; fix the value in Altium and import again"));
        }
        b.outline = outline_edges(r);
    }
    // The user origin (Edit > Origin > Set): coordinates shown and fabrication outputs are relative to it.
    if let Some(r) = d.board()
        && let (Some(x), Some(y)) = (len(r.get("ORIGINX")), len(r.get("ORIGINY")))
        && (x, y) != (0, 0)
    {
        b.options.get_or_insert_with(Default::default).origin = pt(x, y);
    }
    let there = |l: &AL| !(l.is_copper() || matches!(l, AL::Plane(_))) || l.id().is_some_and(|i| cx.copper.contains(&i));
    let hidden: Vec<Layer> = d.hidden_layers().into_iter().filter(there).map(|l| cx.layer(l)).collect();
    if !hidden.is_empty() {
        b.options.get_or_insert_with(Default::default).hidden_layers = hidden;
    }
    if b.outline.is_empty() {
        warnings.push(format!("{file}: the board has no outline"));
    }
    b.nets = d.nets().iter().map(|n| Net { name: n.get("NAME").unwrap_or_default() }).collect();
    for c in d.classes().iter().filter(|c| c.get_bool("SUPERCLASS") != Some(true)) {
        // Superclasses (All Nets, All Components) are Altium's own, not classes of the design.
        let members = || c.pairs().into_iter().filter(|(k, _)| k.strip_prefix('M').is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit()))).map(|(k, v)| c.get(&k).unwrap_or(v)).collect();
        match c.get_i64("KIND") {
            Some(0) => b.classes.push(NetClass { name: c.get("NAME").unwrap_or_default(), nets: members() }),
            Some(1) => b.component_classes.push(ComponentClass { name: c.get("NAME").unwrap_or_default(), components: members() }),
            Some(3) => b.pad_classes.push(PadClass { name: c.get("NAME").unwrap_or_default(), pads: members() }),
            Some(7) => b.polygon_classes.push(PolygonClass { name: c.get("NAME").unwrap_or_default(), polygons: members() }),
            Some(6) => b.pair_classes.push(PairClass { name: c.get("NAME").unwrap_or_default(), pairs: members() }),
            _ => {}
        }
    }
    b.pairs = d
        .diff_pairs()
        .iter()
        .map(|p| DiffPair { name: p.get("NAME").unwrap_or_default(), positive: p.get("POSITIVENETNAME").unwrap_or_default(), negative: p.get("NEGATIVENETNAME").unwrap_or_default() })
        .collect();
    b.rules = d.rules().iter().map(|r| Rule::from_props(&r.pairs())).collect();
    // Impedance profiles, and the rules that follow one named by Altium's id.
    let profiles = d.board().map(crate::impedance::read_profiles).unwrap_or_default();
    let ids: Vec<(String, String)> = profiles.iter().map(|(id, p)| (id.clone(), p.name.clone())).collect();
    b.impedance = profiles.into_iter().map(|(_, p)| p).collect();
    crate::impedance::from_altium_ids(&mut b.rules, &b.impedance, &ids);
    for r in &mut b.rules {
        if let Some(basis) = coppercraft_model::impedance::basis_of(r, &b.stack, &b.impedance) {
            r.set(coppercraft_model::impedance::BASIS, basis);
        }
    }
    let missing = fillers(&b.rules);
    b.rules.extend(missing);
    batch_drc(d, &mut b.rules);

    // Components and their frames.
    let comps = d.components();
    let mut names = if rev < PART_NAMES_REV { vec![] } else { names(d) };
    names.resize(comps.len(), None);
    let mut frames = vec![];
    for (i, c) in comps.iter().enumerate() {
        let pl = placement(c);
        frames.push(Frame { pl: pl.xf() });
        let mut params = vec![];
        if let Some(v) = c.get("SOURCEDESCRIPTION").filter(|v| !v.is_empty()) {
            params.push(Param { name: "Description".into(), value: v });
        }
        if let Ok(kind) = crate::part_type::read(|k| c.get(k)?.trim().parse().ok())
            && kind != Default::default()
        {
            params.push(Param { name: coppercraft_model::pcb::COMPONENT_KIND.into(), value: kind.label().into() });
        }
        let height = c.get("HEIGHT").filter(|v| !v.trim().is_empty()).unwrap_or_else(|| "0mil".into());
        params.push(Param { name: coppercraft_model::pcb::COMPONENT_HEIGHT.into(), value: height });
        b.components.push(Component { part: Default::default(),
            id: id(project),
            origin: origin(file, "Components6", i),
            designator: names[i].take().or_else(|| d.designator(i)).unwrap_or_else(|| format!("U?{i}")),
            placement: pl,
            footprint: Footprint { name: c.get("PATTERN").unwrap_or_default(), description: c.get("FOOTPRINTDESCRIPTION").unwrap_or_default(), items: vec![], bodies: vec![] },
            params,
            unique_id: c.get("SOURCEUNIQUEID").or_else(|| c.get("UNIQUEID")).unwrap_or_default(),
            locked: c.get_bool("LOCKED").unwrap_or(false),
        }.into());
    }
    let n = comps.len();
    let put = |b: &mut Board, project: &mut Project, comp: Option<usize>, stream: &str, i: usize, netid: Option<NetId>, kind: Kind| {
        let new = id(project);
        let item = Item { id: new, origin: origin(cx.file, stream, i), net: netid, kind };
        match comp {
            Some(c) => b.components[c].footprint.items.push(item),
            None => b.items.push(item.into()),
        }
        new
    };
    // Into the owning footprint's frame, with its layers seen from the top.
    let side = |comp: Option<usize>, l: Layer| match comp {
        Some(c) if frames[c].pl.mirror => cx.flip(l),
        _ => l,
    };
    let kept = |kind: Kind, flagged: bool| crate::keepout::read(kind, flagged && rev >= crate::keepout::KEEPOUT_REV, rev >= KEEPOUT_ARC_REV);
    // The copper of a hatched polygon is its hatching tracks and arcs, with their widths.
    let mut hatch: BTreeMap<u16, Vec<(Layer, Polygon)>> = BTreeMap::new();

    for (i, t) in d.tracks().iter().enumerate() {
        let comp = owner(t.component(), n);
        let (a, bb) = (p(t.x1(), t.y1()), p(t.x2(), t.y2()));
        let (a, bb) = match comp {
            Some(c) => (frames[c].p(a), frames[c].p(bb)),
            None => (a, bb),
        };
        let layer = side(comp, cx.of(t));
        let raw = Kind::Track { layer, a, b: bb, width: nm(t.width()) };
        if rev >= SHAPE_POUR_REV && let Some(pi) = t.polygon() {
            add_hatch(&mut hatch, pi, layer, &raw);
        }
        put(&mut b, project, comp, "Tracks6", i, net(t.net()), kept(raw, t.is_keepout()));
    }
    for (i, t) in d.arcs().iter().enumerate() {
        let comp = owner(t.component(), n);
        let arc = Arc::from_angles(p(t.cx(), t.cy()), nm(t.radius()), t.start_angle(), t.end_angle());
        let arc = comp.map_or(arc, |c| frames[c].arc(arc));
        let layer = side(comp, cx.of(t));
        let raw = Kind::Arc { layer, arc, width: nm(t.width()) };
        if rev >= SHAPE_POUR_REV && let Some(pi) = t.polygon() {
            add_hatch(&mut hatch, pi, layer, &raw);
        }
        put(&mut b, project, comp, "Arcs6", i, net(t.net()), kept(raw, t.is_keepout()));
    }
    for (i, v) in d.vias().iter().enumerate() {
        let comp = owner(v.component(), n);
        let at = p(v.x(), v.y());
        let at = comp.map_or(at, |c| frames[c].p(at));
        let via = Via { at, diameter: nm(v.diameter()), hole: nm(v.hole()), from: cx.layer(v.from_layer()), to: cx.layer(v.to_layer()), mask: if rev >= MASK_REV { crate::mask::of_via(v) } else { Default::default() } };
        let via = if comp.is_some_and(|c| frames[c].pl.mirror) { via.flipped(|l| cx.flip_via(l)) } else { via };
        let new = put(&mut b, project, comp, "Vias6", i, net(v.net()), Kind::Via(via));
        let layers = cx.removed(v.unused_layer_ids());
        if !layers.is_empty() {
            b.stripped.push(Stripped { id: new, pad: None, layers });
        }
    }
    let askew = d.pads().iter().filter(|a| a.slot_angle().is_some_and(|r| r != 0.0 && r != 90.0)).count();
    if askew > 0 {
        warnings.push(format!("{file}: {askew} slotted hole(s) are turned to an angle other than 0 or 90 degrees inside their pad, which is not imported: they were read as running along the pad, so check those slots before making drill files"));
    }
    if rev >= DIMENSION_REV {
        for (i, dim) in dimensions::read(&cx, d, warnings) {
            put(&mut b, project, None, "Dimensions6", i, None, Kind::Dimension(dim));
        }
    }
    if rev >= MASK_REV {
        warnings.extend(crate::mask::not_kept(d).into_iter().map(|w| format!("{file}: {w}")));
    }
    let part = |c: usize| b.components[c].designator.clone();
    b.not_held = uneven_pads(d, file, part).into_iter().chain(not_held(d, file, part)).collect();
    warnings.extend(b.not_held.iter().cloned());
    let mut pins = BTreeMap::<(Id, Option<String>), Vec<Layer>>::new();
    for (i, a) in d.pads().iter().enumerate() {
        let comp = owner(a.component(), n);
        let mut pd = pad(&cx, a, a.copper_offset().filter(|_| rev >= PADS_REV).unwrap_or_default());
        if rev >= MASK_REV {
            let (top, bottom) = a.tented();
            // Only the sides the pad is on: Altium flags the other side of some SMD pads too.
            pd.expansion.tented = Sides { top: top && a.layer() != AL::Bottom, bottom: bottom && a.layer() != AL::Top };
        }
        if let Some(c) = comp {
            pd.at = frames[c].p(pd.at);
            pd.angle = frames[c].angle(pd.angle);
            pd.layer = side(comp, pd.layer);
            // Altium's top and bottom stacks are board sides; the model's are footprint sides.
            if frames[c].pl.mirror {
                pd.swap_sides();
            }
        }
        let netid = pd.net;
        let pin = comp.map(|c| (b.components[c].id, pd.name.clone()));
        let new = put(&mut b, project, comp, "Pads6", i, netid, Kind::Pad(pd));
        // Altium flags surface pads too, which have no inner layers to be removed on.
        if rev >= PADS_REV && a.layer() == AL::MultiLayer {
            let layers = cx.removed(a.unused_layer_ids());
            let (id, pad) = pin.map_or((new, None), |(c, name)| (c, Some(name)));
            // Pads of one name in a part share an entry: only what all of them have removed.
            match pins.entry((id, pad)) {
                Entry::Vacant(e) => drop(e.insert(layers)),
                Entry::Occupied(mut e) => e.get_mut().retain(|l| layers.contains(l)),
            }
        }
    }
    b.stripped.extend(pins.into_iter().filter(|(_, layers)| !layers.is_empty()).map(|((id, pad), layers)| Stripped { id, pad, layers }));
    for (i, f) in d.fills().iter().enumerate() {
        let comp = owner(f.component(), n);
        let (a, bb) = (p(f.x1(), f.y1()), p(f.x2(), f.y2()));
        let (mut a, mut bb, mut angle) = (a, bb, norm(f.rotation()));
        if let Some(c) = comp {
            let fr = &frames[c];
            let centre = fr.p(pt((a.x + bb.x) / 2, (a.y + bb.y) / 2));
            let half = pt((bb.x - a.x).abs() / 2, (bb.y - a.y).abs() / 2);
            (a, bb) = (centre - half, centre + half);
            let d = angle - fr.pl.rotation;
            angle = norm(if fr.pl.mirror { -d } else { d });
        }
        let layer = side(comp, cx.of(f));
        put(&mut b, project, comp, "Fills6", i, net(f.net()), kept(Kind::Fill { layer, a, b: bb, angle }, f.is_keepout()));
    }
    // Texts: designator and comment strings are flagged at bytes 41 and 40 of the main block.
    for (i, t) in d.texts().iter().enumerate() {
        let comp = owner(t.component(), n);
        let main = t.prim().sub(0);
        let (is_comment, is_designator) = (main.get(40) == Some(&1), main.get(41) == Some(&1));
        let mut text = d.text_string(t);
        if let Some(c) = comp {
            let rec = &comps[c];
            if is_designator {
                if rec.get_bool("NAMEON") == Some(false) {
                    continue;
                }
                // A special string such as .Designator is kept as it was typed.
                if !text.starts_with('.') {
                    text = b.components[c].designator.clone();
                }
            }
            if is_comment {
                b.components[c].params.insert(0, Param { name: "Comment".into(), value: text.clone() });
                if rec.get_bool("COMMENTON") != Some(true) {
                    continue;
                }
            }
        }
        let mut tx = Text { layer: cx.of(t), at: p(t.x(), t.y()), text, height: nm(t.height()), width: None, stroke: nm(t.stroke_width()), angle: norm(t.rotation()), mirror: t.mirrored(), font: font_of(t.true_type()), text_box: t.text_box().map(|(w, h, justify)| TextBox { width: nm(w), height: nm(h), justify }), on_baseline: false };
        tx.on_baseline = rev >= BASELINE_REV && !tx.font.is_stroke() && tx.text_box.is_none();
        if let Some(c) = comp {
            let fr = &frames[c];
            tx.at = fr.p(tx.at);
            // The inverse of `font::placed_text`: on a mirrored part a text plots at part - text.
            tx.angle = norm(if fr.pl.mirror { fr.pl.rotation - tx.angle } else { tx.angle - fr.pl.rotation });
            tx.mirror ^= fr.pl.mirror;
            tx.layer = side(comp, tx.layer);
        }
        put(&mut b, project, comp, "Texts6", i, None, Kind::Text(tx));
    }

    // Regions: polygon fills go to their pours; board cutouts to the board; the rest are items, and
    // so is the fill of a polygon off the copper, which has no pour here.
    let polys = d.polygons();
    let on: Vec<Option<Layer>> = polys.iter().map(|pr| pr.get("LAYER").and_then(|l| AL::from_v7_name(&l)).map(|l| cx.layer(l)).filter(|l| l.is_copper())).collect();
    let mut fills: Vec<Vec<Polygon>> = vec![vec![]; polys.len()];
    let mut kept = vec![false; polys.len()];
    for (r, shape_based, stream, idx) in region_records(d, rev) {
        let poly = region_polygon(r, shape_based);
        if poly.outline.len() < 3 {
            continue;
        }
        if let Some(pi) = r.polygon().map(usize::from).filter(|&k| k < polys.len()) {
            if rev < PADS_REV || on[pi].is_some() || polys[pi].get_bool("SHELVED") == Some(true) {
                fills[pi].push(poly);
                continue;
            }
            kept[pi] = true;
        }
        let props = r.props();
        let layer = cx.layer(r.v7_layer().unwrap_or(r.layer()));
        let kind = match r.kind().unwrap_or(0) {
            _ if is_cutout(r) => RegionKind::BoardCutout,
            0 if layer == Layer::KeepOut || crate::keepout::is_region(rev, r.is_keepout(), layer) || props.get_bool("ISKEEPOUT") == Some(true) => RegionKind::KeepOut,
            0 if rev >= TEARDROP_REV && r.is_teardrop() && layer.is_copper() => RegionKind::Teardrop,
            0 => RegionKind::Copper,
            1 => RegionKind::Cutout,
            _ => RegionKind::KeepOut,
        };
        let comp = owner(r.component(), n);
        let poly = match comp {
            Some(c) => Polygon { outline: poly.outline.iter().map(|q| frames[c].p(*q)).collect(), holes: poly.holes.iter().map(|h| h.iter().map(|q| frames[c].p(*q)).collect()).collect() },
            None => poly,
        };
        let layer = side(comp, layer);
        if kind == RegionKind::BoardCutout {
            if comp.is_some() {
                put(&mut b, project, comp, stream, idx, net(r.net()), Kind::Region { layer, polygon: poly, kind });
            } else {
                let o = &poly.outline;
                b.cutouts.push((0..o.len()).map(|k| Edge::Line { a: o[k], b: o[(k + 1) % o.len()] }).collect());
            }
            continue;
        }
        put(&mut b, project, comp, stream, idx, net(r.net()), Kind::Region { layer, polygon: poly, kind });
    }
    b.keepout_kinds = crate::keepout::kinds(d, &b);
    b.own_settings = crate::mask::own_settings(d, &b);
    let partial = b.keepout_kinds.len();
    if partial > 0 {
        warnings.push(format!("{file}: {partial} keepout(s) keep out only some kinds of object (such as vias, or pads) in Altium. The design rule check, pours and routing go by that, and a new Altium file keeps it"));
    }
    for (i, (pr, fill)) in polys.iter().zip(fills).enumerate() {
        let name = pr.get("NAME").map(|n| polygon_name(&n)).unwrap_or_else(|| format!("Polygon {i}"));
        let Some(layer) = on[i] else {
            warnings.push(format!("{file}: polygon {name} on {} {}", pr.get("LAYER").as_deref().unwrap_or("an unknown layer"), off_copper(d, i, kept[i])));
            continue;
        };
        let netid = pr.get_i64("NET").and_then(|v| u32::try_from(v).ok()).filter(|&v| (v as usize) < b.nets.len()).map(NetId);
        let outline = edge_points(&outline_edges(pr));
        let shelved = pr.get_bool("SHELVED") == Some(true);
        let fill: Vec<Polygon> = if shelved {
            vec![]
        } else if !fill.is_empty() {
            fill
        } else if rev >= SHAPE_POUR_REV
            && let Some(v) = u16::try_from(i).ok().and_then(|k| hatch.get(&k)).filter(|v| !v.is_empty())
        {
            v.iter().filter(|(l, _)| *l == layer).map(|(_, p)| p.clone()).collect()
        } else {
            vec![]
        };
        let pour = Pour {
            name,
            layer,
            outline,
            net: netid,
            order: pour_order(pr, i),
            remove_islands: pr.get_bool("REMOVEDEAD").unwrap_or(true),
            settings: if rev >= ISLANDS_REV { PourSettings { remove_dead: netid.is_none() && pr.get_bool("REMOVEDEAD") == Some(true), min_island: smallest_island(pr), ..pour_settings(pr) } } else { pour_settings(pr) },
            fill: fill.into(),
            poured: 0,
        };
        warnings.extend(pour_not_kept(pr).map(|w| format!("{file}: polygon {} {w}", pour.name)));
        put(&mut b, project, None, "Polygons6", i, netid, Kind::Pour(pour));
        if shelved && let Some(it) = b.items.pop() {
            b.shelved.push(it);
        }
    }
    // By its numbers Altium would fill some pours after a larger one they lie in, and it does not.
    coppercraft_pour::inner_first(&mut b);
    bodies(project, d, &cx, &frames, &mut b, warnings);
    let made = planes(d, &cx, &mut b, project, rev, warnings);
    if rev >= MASK_REV {
        if rev >= TENT_REV {
            warnings.extend(crate::mask::tent_by_rule(d, &mut b).map(|w| format!("{file}: {w}")));
        }
        crate::mask::rule_mask_not_manual(&mut b);
        warnings.extend(crate::mask::keep_worked_out(d, &mut b).map(|w| format!("{file}: {w}")));
        let (bare, lost) = crate::mask::left_bare(d, &b);
        for (comp, i, netid, kind) in bare {
            put(&mut b, project, comp, crate::mask::OPENINGS, i, netid, kind);
        }
        warnings.extend(lost.map(|w| format!("{file}: {w}")));
    }
    if rev >= crate::TUNING_REV {
        crate::tuning::read(d, &mut b, project, file, warnings);
    }
    if rev >= PART_PARAMS_REV {
        read_primitive_parameters(d, &mut b);
    }
    if rev >= LOCK_REV {
        read_locks(d, &mut b);
    }
    (b, made)
}

/// Lock the tracks, arcs, vias, fills and pours whose records the file holds locked.
fn read_locks(d: &PcbDoc, b: &mut Board) {
    let locked = |i: &Item| {
        let Some(o) = &i.origin else { return false };
        let n = o.index as usize;
        match o.stream.as_str() {
            "Tracks6" => d.tracks().get(n).is_some_and(|t| t.is_locked()),
            "Arcs6" => d.arcs().get(n).is_some_and(|a| a.is_locked()),
            "Vias6" => d.vias().get(n).is_some_and(|v| v.is_locked()),
            "Fills6" => d.fills().get(n).is_some_and(|f| f.is_locked()),
            "Polygons6" => d.polygons().get(n).is_some_and(|p| p.get_bool("LOCKED") == Some(true)),
            _ => false,
        }
    };
    let placed = b.components.iter().flat_map(|c| &c.footprint.items);
    let ids: Vec<Id> = b.items.iter().chain(&b.shelved).map(|i| &**i).chain(placed).filter(|i| locked(i)).map(|i| i.id).collect();
    b.set_locked_all(&ids, true);
}

/// The part a list of PrimitiveParameters names: by its number when it exists, else by its unique
/// id or the last part of the source unique id.
pub(crate) fn primitive_part(head: &PropRecord, comps: &[PropRecord]) -> Option<usize> {
    let id = head.get("PRIMITIVEID");
    head.get("ID").and_then(|v| v.strip_prefix("Component#")?.trim().parse::<usize>().ok())
        .filter(|&k| k < comps.len())
        .or_else(|| id.as_deref().and_then(|id| comps.iter().position(|c| c.get("UNIQUEID").is_some_and(|u| u == id))))
        .or_else(|| id.as_deref().and_then(|id| comps.iter().position(|c| c.get("SOURCEUNIQUEID").is_some_and(|s| s.rsplit('\\').next() == Some(id)))))
}

/// The parameters of each footprint that its record and texts do not carry, from
/// PrimitiveParameters: a list for a part names its unique id, and sometimes its number too.
fn read_primitive_parameters(d: &PcbDoc, b: &mut Board) {
    let Some(ap::Data::Props(r)) = d.streams.get("PrimitiveParameters") else { return };
    let raw = d.components();
    let mut items = r.items.iter();
    while let Some(head) = items.next() {
        let n = head.get_i64("COUNT").unwrap_or(0).max(0) as usize;
        let k = primitive_part(head, raw).filter(|&k| k < b.components.len());
        for p in items.by_ref().take(n) {
            let Some(k) = k else { continue };
            let (Some(name), Some(value)) = (p.get("NAME"), p.get("VALUE")) else { continue };
            if name.is_empty() || b.components[k].params.iter().any(|q| q.name.eq_ignore_ascii_case(&name)) {
                continue;
            }
            b.components[k].params.push(Param { name, value });
        }
    }
}

/// Give `was`, a board imported before `.Designator` was kept as typed, the footprint text
/// `fresh` has where `was` holds the designator the older import made of it: no edit made here.
pub fn board_specials(was: &mut Board, fresh: &Board) {
    let items: HashMap<(&str, u32), &Item> = fresh.components.iter().flat_map(|c| &c.footprint.items).filter_map(|i| { let o = i.origin.as_ref()?; Some(((o.stream.as_str(), o.index), i)) }).collect();
    let comps: HashMap<(&str, u32), &Component> = fresh.components.iter().filter_map(|c| { let o = c.origin.as_ref()?; Some(((o.stream.as_str(), o.index), &**c)) }).collect();
    for c in &mut was.components {
        let Some(f) = c.origin.as_ref().and_then(|o| comps.get(&(o.stream.as_str(), o.index))).copied() else { continue };
        for it in &mut c.footprint.items {
            let Some(fi) = it.origin.as_ref().and_then(|o| items.get(&(o.stream.as_str(), o.index))).copied() else { continue };
            let (Kind::Text(a), Kind::Text(b)) = (&mut it.kind, &fi.kind) else { continue };
            if b.text.starts_with('.') && a.text == f.designator {
                a.text.clone_from(&b.text);
            }
        }
    }
}

/// The place in the pour order that polygon record `i` gives itself.
pub(crate) fn pour_order(r: &PropRecord, i: usize) -> u32 {
    r.get_i64("POURINDEX").and_then(|v| u32::try_from(v).ok()).unwrap_or(i as u32)
}

/// A model's name without the folders it was picked from, which are somebody's own.
fn model_name(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or_default().to_string()
}

/// Component bodies, with their embedded STEP models kept as they are (saved once each under
/// `models/`, named by content) and the model's placement in the footprint frame.
fn bodies(project: &mut Project, d: &PcbDoc, cx: &Ctx, frames: &[Frame], b: &mut Board, warnings: &mut Vec<String>) {
    let models = d.models();
    // Each model is unpacked once, found or not.
    let mut ids: Vec<Option<Option<Id>>> = vec![None; models.len()];
    let mut left = coppercraft_altium::MAX_UNPACKED;
    let mut loose = 0;
    for (i, bd) in d.bodies().iter().enumerate() {
        let Some(c) = owner(bd.component(), frames.len()) else {
            loose += 1;
            continue;
        };
        let fr = &frames[c];
        let props = bd.props();
        let model = bd.model_id().and_then(|mid| models.iter().position(|m| m.id().is_some_and(|x| x.eq_ignore_ascii_case(&mid)))).and_then(|k| {
            *ids[k].get_or_insert_with(|| {
                let step = d.model_step_within(k, left)?;
                left -= step.len();
                let existing = project.models.iter().find(|m| m.step == step).map(|m| m.id);
                Some(existing.unwrap_or_else(|| {
                    let mid = id(project);
                    project.models.push(coppercraft_model::Model::new(mid, model_name(&models[k].name().unwrap_or_default()), step));
                    mid
                }))
            })
        });
        let standoff = bd.standoff_height().map(nm).unwrap_or(0);
        let placement = model.map(|_| {
            let (rx, ry, rz) = bd.model_rotation().unwrap_or_default();
            let at = pt(len(props.get("MODEL.2D.X")).unwrap_or(0), len(props.get("MODEL.2D.Y")).unwrap_or(0));
            ModelPlacement { offset: fr.p(at), angle: fr.angle(num(props.get("MODEL.2D.ROTATION"))), rotation: [rx, ry, rz], dz: len(props.get("MODEL.3D.DZ")).unwrap_or(standoff), ..Default::default() }
        });
        let layer = cx.layer(bd.v7_layer().unwrap_or(bd.layer()));
        let layer = if fr.pl.mirror { cx.flip(layer) } else { layer };
        let keep = ["IDENTIFIER", "NAME", "MODEL.NAME", "MODEL.MODELTYPE", "BODYCOLOR3D", "BODYOPACITY3D", "MODEL.CYLINDER.RADIUS", "MODEL.CYLINDER.HEIGHT"];
        let params = keep.iter().filter_map(|k| props.get(k).filter(|v| !v.is_empty()).map(|v| Param { name: (*k).into(), value: v })).collect();
        b.components[c].footprint.bodies.push(Body {
            model,
            layer,
            outline: ring(&bd.outline(false)).into_iter().map(|q| fr.p(q)).collect(),
            standoff,
            height: bd.overall_height().map(nm).unwrap_or(0),
            params,
            placement,
            file: String::new(),
            origin: origin(cx.file, "ComponentBodies6", i),
        });
    }
    let lost = ids.iter().enumerate().filter(|(k, i)| **i == Some(None) && models[*k].embedded()).count();
    if lost > 0 {
        warnings.push(format!("{}: {lost} embedded 3D models were left out, as they are damaged or the board's models unpack to more than {} MB: give those footprints a STEP file of their own", cx.file, coppercraft_altium::MAX_UNPACKED >> 20));
    }
    if loose > 0 {
        warnings.push(format!("{}: {loose} 3D bodies belong to no component and were skipped", cx.file));
    }
}

/// A closed outline around a stroke from `a` to `b` of width `w` (round ends).
/// Altium's batch DRC checks only the rule kinds in `RULESETTOCHECK` (Design Rule Checker
/// Options6). Rules of a kind it leaves out keep guiding routing but get `DRCCHECK=FALSE`, so
/// our DRC passes what Altium's passed. Indices are Altium's rule kind enumeration.
fn batch_drc(d: &PcbDoc, rules: &mut [Rule]) {
    let Some(checked) = checked_kinds(d) else { return };
    for r in rules.iter_mut() {
        if r.kind().rules6_code().is_some_and(|i| !checked.contains(&i)) {
            r.set("DRCCHECK", "FALSE");
        }
    }
}

/// The rule kinds Altium's batch DRC checks, when the file says.
pub(crate) fn checked_kinds(d: &PcbDoc) -> Option<Vec<u16>> {
    let text: String = d.compound.stream("/Design Rule Checker Options6/Data")?.iter().map(|&b| b as char).collect();
    let set = text.split(['|', '\0']).find_map(|kv| kv.strip_prefix("RULESETTOCHECK="))?;
    Some(set.split(',').filter_map(|n| n.trim().parse().ok()).collect())
}

pub(crate) fn capsule(a: Point, b: Point, w: Coord) -> Polygon {
    let r = w as f64 / 2.0;
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let base = dy.atan2(dx).to_degrees();
    let mut outline = vec![];
    for (c, from) in [(b, base - 90.0), (a, base + 90.0)] {
        for k in 0..=8 {
            let t = (from + 22.5 * k as f64).to_radians();
            outline.push(pt(c.x + (r * t.cos()).round() as Coord, c.y + (r * t.sin()).round() as Coord));
        }
    }
    Polygon { outline, holes: vec![] }
}

/// Internal planes as positive copper: a pour over the board on the plane's net, kept back
/// from the edge by the plane's pullback, with PlaneClearance and PlaneConnect as its settings,
/// for [`fill_planes`] to fill. Altium images a plane in negative: lines, fills, regions, texts and
/// the copper of footprints drawn on it are voids, so they become cutouts. A region on another net
/// is warned about: it may be part of a split.
/// Altium stores each area of a split plane as a polygon on its layer, pulled back and with the
/// split line taken out of it. Those areas are the plane, each on its own net, so they are to fill
/// and the plane gets no pour of its own ([`split_whole`]).
/// Each plane's pour carries only the pullback and no minimum width: its clearances and
/// connections come from the board's PlaneClearance and PlaneConnect rules, hole by hole, when it
/// is filled. Returns the pours to fill.
fn planes(d: &PcbDoc, cx: &Ctx, b: &mut Board, project: &mut Project, rev: u32, warnings: &mut Vec<String>) -> Vec<Id> {
    let rec = d.board();
    let key = |k: String| rec.and_then(|r| r.get(&k));
    let mut made = vec![];
    for l in d.copper_layers() {
        let AL::Plane(k) = AL::from_id(l.id) else { continue };
        let layer = cx.layer(AL::Plane(k));
        let name = key(format!("PLANE{k}NETNAME")).or_else(|| key(format!("LAYER{}NETNAME", l.id))).filter(|n| !n.is_empty() && n != "(No Net)");
        let netid = name.as_ref().and_then(|n| b.nets.iter().position(|x| &x.name == n)).map(|i| NetId(i as u32));
        let areas = if rev >= SPLIT_REV { areas_on(b, layer) } else { vec![] };
        let whole = split_whole(b, &areas, netid);
        if netid.is_none() && !whole {
            warnings.push(format!("{}: plane {} has no net, so it fills as unconnected copper (set the pour's net, then pcb.pour.repour)", cx.file, l.name));
        }
        warn_plane(d, b, cx.file, k, &l.name, netid, whole, warnings);
        // The pullback is kept per plane as PLANE<i>PULLBACK, with PLANE<i>PULLBACK.LAYER naming the plane.
        let named = (1..=32).find(|i| key(format!("PLANE{i}PULLBACK.LAYER")).is_some_and(|v| v.eq_ignore_ascii_case(&format!("PLANE{k}"))));
        let pullback = named.and_then(|i| len(key(format!("PLANE{i}PULLBACK")))).or_else(|| len(key(format!("LAYER{}PULLBACKDISTANCE", l.id))));
        let settings = PourSettings { edge_clearance: Some(pullback.unwrap_or(508_000)), min_width: PLANE_MIN_WIDTH, ..Default::default() };
        for &i in &areas {
            let it = &mut *b.items[i];
            if let Kind::Pour(p) = &mut it.kind {
                (p.settings, p.remove_islands) = (settings, false);
                made.push(it.id);
            }
        }
        plane_voids_as(b, project, layer, rev >= PLANE_VOID_REV);
        if !whole {
            made.push(add_plane(b, project, cx.file, layer, &l.name, netid, settings));
        }
    }
    made
}

/// The split areas on plane `layer`, which come from the file with no copper of their own.
fn areas_on(b: &Board, layer: Layer) -> Vec<usize> {
    let area = |it: &Item| matches!(&it.kind, Kind::Pour(p) if p.layer == layer && p.fill.is_empty());
    b.items.iter().enumerate().filter(|(_, it)| area(it)).map(|(i, _)| i).collect()
}

/// Whether the `areas` are all of a plane on `net`. They are when the plane has no net of its own
/// (Altium says "(No Net)" or "(Multiple Nets)"), or when one that is in no other is on its net.
/// Otherwise the plane is what is left around them.
fn split_whole(b: &Board, areas: &[usize], net: Option<NetId>) -> bool {
    let pour = |i: usize| if let Kind::Pour(p) = &b.items[i].kind { Some(p) } else { None };
    let inside = |p: &Pour, q: &Pour| p.outline.first().is_some_and(|&c| Polygon { outline: q.outline.clone(), holes: vec![] }.contains(c));
    let outer = |i: usize| pour(i).is_some_and(|p| p.net == net && !areas.iter().any(|&j| j != i && pour(j).is_some_and(|q| inside(p, q))));
    !areas.is_empty() && (net.is_none() || areas.iter().any(|&i| outer(i)))
}

/// What of internal plane `k` the import cannot bring across as Altium images it.
#[allow(clippy::too_many_arguments)]
fn warn_plane(d: &PcbDoc, b: &Board, file: &str, k: u8, name: &str, netid: Option<NetId>, whole: bool, warnings: &mut Vec<String>) {
    let net = |n: NetId| b.nets.get(n.0 as usize).map_or("?", |n| n.name.as_str());
    let on = netid.map_or_else(|| "no net".to_string(), |n| format!("net {}", net(n)));
    // No file with these was seen, so a region that could be a piece of a split is warned about.
    // The import has made the plane's regions voids by now: their nets are read from the file.
    let others: std::collections::BTreeSet<&str> = d.regions().iter().chain(d.shape_regions()).filter(|r| r.polygon().is_none() && r.v7_layer().unwrap_or(r.layer()) == AL::Plane(k)).filter_map(|r| r.net().map(|n| NetId(n.into())).filter(|&n| Some(n) != netid).map(net)).collect();
    if !others.is_empty() {
        let others = others.into_iter().collect::<Vec<_>>().join(", ");
        warnings.push(format!("{file}: plane {name} ({on}) has region(s) on net {others}: this may be a split plane, which is not imported properly. They were imported as voids, as Altium reads a plane as negative, so anything meant to connect to {others} there is unconnected; do not make fab files from this board before checking that layer"));
    }
    let split = d.polygons().iter().filter(|p| p.get("LAYER").and_then(|l| AL::from_v7_name(&l)) == Some(AL::Plane(k))).count();
    if split > 0 && !whole {
        warnings.push(format!("{file}: plane {name} ({on}) is split, and none of its {split} area(s) is the plane itself, which was not seen in a real file yet: each area was filled on its own net and the rest of the plane on {on}; do not make fab files from this board before checking that layer"));
    }
}

/// A fill drawn on a plane, as the rectangle it covers.
fn fill_void(a: Point, b: Point, angle: f64) -> Polygon {
    let (c, (s, co)) = (((a.x + b.x) as f64 / 2.0, (a.y + b.y) as f64 / 2.0), angle.to_radians().sin_cos());
    let (hw, hh) = ((b.x - a.x).abs() as f64 / 2.0, (b.y - a.y).abs() as f64 / 2.0);
    let outline = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| pt((c.0 + x * co - y * s).round() as Coord, (c.1 + x * s + y * co).round() as Coord));
    Polygon { outline: outline.to_vec(), holes: vec![] }
}

/// The gap text `t` makes in a plane, in the coordinates `t` has. None for text that covers
/// nothing, as one with no stroke width does: it stays a text.
fn text_voids(t: &Text) -> Option<Vec<Polygon>> {
    let polys: Vec<Polygon> = if t.font.is_stroke() {
        if t.stroke <= 0 {
            return None;
        }
        coppercraft_shapes::font::board_text(t).into_iter().map(|(a, b)| capsule(a, b, t.stroke)).collect()
    } else {
        coppercraft_shapes::font::board_outline(t)
    };
    (!polys.is_empty()).then_some(polys)
}

/// The void that `kind`, drawn on plane `layer`, makes in Altium: a gap of its own shape, strokes
/// with their width. None for anything else.
fn void_polygons(kind: &Kind, layer: Layer, texts: bool) -> Option<Vec<Polygon>> {
    match kind {
        Kind::Track { layer: x, a, b, width } if *x == layer => Some(vec![capsule(*a, *b, *width)]),
        Kind::Arc { layer: x, arc, width } if *x == layer => Some(arc.flatten(1_000).windows(2).map(|w| capsule(w[0], w[1], *width)).collect()),
        Kind::Fill { layer: x, a, b, angle } if *x == layer => Some(vec![fill_void(*a, *b, *angle)]),
        Kind::Region { layer: x, polygon, kind: RegionKind::Copper | RegionKind::Teardrop } if *x == layer => Some(vec![polygon.clone()]),
        Kind::Text(t) if texts && t.layer == layer => text_voids(t),
        _ => None,
    }
}

/// The split lines (strokes), fills, regions, texts and footprint copper on plane `layer` become
/// cutouts.
pub(crate) fn plane_voids(b: &mut Board, project: &mut Project, layer: Layer) {
    plane_voids_as(b, project, layer, true);
}

/// [`plane_voids`], with the texts and the copper of parts too when `texts`.
fn plane_voids_as(b: &mut Board, project: &mut Project, layer: Layer, texts: bool) {
    let mut cuts = vec![];
    b.items.retain(|it| match void_polygons(&it.kind, layer, texts) {
        Some(polys) => {
            cuts.extend(polys.into_iter().map(|p| (it.origin.clone(), p)));
            false
        }
        None => true,
    });
    for (o, polygon) in cuts {
        b.items.push(Item { id: id(project), origin: o, net: None, kind: Kind::Region { layer, polygon, kind: RegionKind::Cutout } }.into());
    }
    if !texts {
        return;
    }
    for c in &mut b.components {
        let pl = c.placement.xf();
        let placed: Vec<Option<Vec<Polygon>>> = {
            let place = coppercraft_shapes::Place::of(c);
            c.footprint.items.iter().map(|it| match &it.kind {
                Kind::Text(t) if t.layer == layer => text_voids(&place.text(t)).map(|polys| {
                    polys
                        .into_iter()
                        .map(|poly| Polygon {
                            outline: poly.outline.into_iter().map(|q| pl.unapply(q)).collect(),
                            holes: poly.holes.into_iter().map(|h| h.into_iter().map(|q| pl.unapply(q)).collect()).collect(),
                        })
                        .collect()
                }),
                _ => None,
            }).collect()
        };
        let items = std::mem::take(&mut c.footprint.items);
        let mut kept = Vec::with_capacity(items.len());
        for (it, polys) in items.into_iter().zip(placed) {
            let Some(polys) = polys.or_else(|| void_polygons(&it.kind, layer, true)) else {
                kept.push(it);
                continue;
            };
            for (k, polygon) in polys.into_iter().enumerate() {
                let new = if k == 0 { it.id } else { id(project) };
                kept.push(Item { id: new, origin: it.origin.clone(), net: None, kind: Kind::Region { layer, polygon, kind: RegionKind::Cutout } });
            }
        }
        c.footprint.items = kept;
    }
}

/// The pour standing for all of plane `layer`.
fn add_plane(b: &mut Board, project: &mut Project, file: &str, layer: Layer, name: &str, netid: Option<NetId>, settings: PourSettings) -> Id {
    let pour = Pour { name: format!("{name} plane"), layer, outline: edge_points(&b.outline), net: netid, order: 0, remove_islands: false, settings, fill: Default::default(), poured: 0 };
    let pid = id(project);
    b.items.push(Item { id: pid, origin: origin(file, "Board6", 0), net: netid, kind: Kind::Pour(pour) }.into());
    pid
}

/// A polygon's own pour settings. Its neck width is the pour's minimum width: copper narrower
/// than it is removed, and with necks kept nothing is.
fn pour_settings(pr: &PropRecord) -> PourSettings {
    let min_width = match pr.get_bool("REMOVENECKS") {
        Some(false) => Some(0),
        _ => len(pr.get("NECKWIDTHTHRESHOLD")).filter(|w| *w >= 0),
    };
    PourSettings { min_width, ..Default::default() }
}

/// The area below which a polygon leaves out a piece of copper, in nm². Newer files have it in
/// `AREATHRESHOLD`, in squares of a ten-thousandth of a mil; older ones in `ISLANDAREATHRESHOLD`,
/// in squares of a thousandth.
fn smallest_island(pr: &PropRecord) -> Option<i64> {
    if pr.get_bool("REMOVEISLANDSBYAREA") != Some(true) {
        return None;
    }
    let read = |key: &str, nm: f64| pr.get(key)?.trim().parse::<f64>().ok().filter(|a| *a > 0.0 && *a < 1e17).map(|a| (a * nm * nm).round() as i64);
    read("AREATHRESHOLD", 2.54).or_else(|| read("ISLANDAREATHRESHOLD", 25.4))
}

/// What a polygon is set to do that a repour here does differently, so its stored copper is
/// right only until then: a hatched or outline-only fill, and not pouring over its own net.
fn pour_not_kept(pr: &PropRecord) -> impl Iterator<Item = String> {
    let hatch = pr.get("HATCHSTYLE").filter(|h| !h.eq_ignore_ascii_case("Solid")).map(|h| {
        let how = if h.eq_ignore_ascii_case("None") { "outline only, with no fill".to_string() } else { format!("hatched ({h})") };
        format!("is {how} in Altium, which is not imported: its copper came in as separate tracks and arcs, and repouring it here (pcb.pour.repour) fills it solid, so leave it as imported or check the copper after a repour")
    });
    // POUROVERSTYLE: 0 pours over nothing of its net, 1 over everything, 2 over polygons only.
    // Older files have only POUROVER (TRUE is 1).
    let style = pr.get_i64("POUROVERSTYLE").or_else(|| pr.get_bool("POUROVER").map(i64::from));
    let over = style.filter(|s| *s != 1).map(|s| {
        let what = if s == 2 { "only polygons of its own net, not tracks or pads" } else { "nothing of its own net" };
        format!("pours over {what} in Altium, which is not imported: a repour here (pcb.pour.repour) joins everything on its net, so the copper around same-net tracks changes; check it after a repour")
    });
    hatch.into_iter().chain(over)
}

/// An Altium plane keeps every neck of copper between its anti-pads, so its pour has no minimum
/// width, on import and on every repour (the pass was also most of a large board's import time).
/// Polygon pours keep the minimum width from their rules.
pub(crate) const PLANE_MIN_WIDTH: Option<Coord> = Some(0);

/// How many internal planes on this board were filled whole (their pours come from the Board6
/// record), and how many areas of split ones.
/// A plane whose fill failed keeps no pour stamp and is left out: its warning says why.
pub(crate) fn planes_filled(b: &Board) -> [usize; 2] {
    let filled = |i: &&coppercraft_model::Shared<Item>| matches!(&i.kind, Kind::Pour(p) if p.poured != 0 && matches!(p.layer, Layer::Plane(_)));
    ["Board6", "Polygons6"].map(|s| b.items.iter().filter(filled).filter(|i| i.origin.as_ref().is_some_and(|o| o.stream == s)).count())
}

pub(crate) fn fill_planes(b: &mut Board, made: &[Id], file: &str, warnings: &mut Vec<String>) {
    let s = coppercraft_pour::Settings::from_board(b);
    // All at once flattens the board once. If one cannot be filled the others still are.
    if coppercraft_pour::repour_many(b, made, &s).is_ok() {
        return;
    }
    for &pid in made {
        if let Err(e) = coppercraft_pour::repour(b, pid, &s) {
            warnings.push(format!("{file}: a plane could not be filled: {e}"));
        }
    }
}

/// Where a component sits, with Altium's numbers: a bottom footprint flips top to bottom (y) and
/// then turns by ROTATION.
fn placement(c: &PropRecord) -> BoardPlacement {
    let mirror = c.get("LAYER").is_some_and(|l| l.eq_ignore_ascii_case("BOTTOM"));
    BoardPlacement { at: pt(len(c.get("X")).unwrap_or(0), len(c.get("Y")).unwrap_or(0)), rotation: norm(num(c.get("ROTATION"))), mirror }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plane_fills_positive_with_clearance_and_split_lines() {
        let mm = |v: f64| (v * 1e6) as Coord;
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let mut b = Board { stack: LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Copper(2), StackKind::Signal)] }, ..Default::default() };
        let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        b.outline = (0..4).map(|k| Edge::Line { a: c[k], b: c[(k + 1) % 4] }).collect();
        b.nets = vec![Net { name: "GND".into() }, Net { name: "SIG".into() }];
        let mut project = Project::default();
        for (at, n) in [(pt(mm(5.0), mm(5.0)), 0), (pt(mm(15.0), mm(15.0)), 1)] {
            let pad = Pad { name: "1".into(), at, angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.6), mm(1.6)), bottom: None, mid: None, expansion: Default::default(), hole: Some(Hole { diameter: mm(0.8), slot: None, plated: true }), net: Some(NetId(n)) };
            b.items.push(Item { id: id(&mut project), origin: None, net: Some(NetId(n)), kind: Kind::Pad(pad) }.into());
        }
        // A split line across the plane at y = 10mm.
        b.items.push(Item { id: id(&mut project), origin: None, net: None, kind: Kind::Track { layer: Layer::Plane(0), a: pt(0, mm(10.0)), b: pt(mm(20.0), mm(10.0)), width: mm(0.5) } }.into());
        // A fill on the plane, on the plane's own net: Altium images it as a void.
        b.items.push(Item { id: id(&mut project), origin: None, net: Some(NetId(0)), kind: Kind::Fill { layer: Layer::Plane(0), a: pt(mm(2.0), mm(14.0)), b: pt(mm(4.0), mm(18.0)), angle: 0.0 } }.into());
        let settings = PourSettings { edge_clearance: Some(mm(0.5)), ..Default::default() };
        plane_voids(&mut b, &mut project, Layer::Plane(0));
        let pid = add_plane(&mut b, &mut project, "t", Layer::Plane(0), "Plane1", Some(NetId(0)), settings);
        let mut w = vec![];
        fill_planes(&mut b, &[pid], "t", &mut w);
        assert!(w.is_empty(), "{w:?}");
        assert!(!b.items.iter().any(|i| matches!(i.kind, Kind::Track { .. })), "the split line is a cutout now");
        let fill = b.items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.fill.clone()) } else { None }).unwrap();
        let inside = |q: Point| fill.iter().any(|p| p.contains(q));
        assert!(inside(pt(mm(2.0), mm(2.0))), "copper in the open");
        assert!(!inside(pt(mm(15.0), mm(15.0) + mm(0.5))), "the SIG hole is cleared");
        assert!(inside(pt(mm(15.0), mm(15.0) + mm(1.0))), "the antipad is measured from the hole, not the pad");
        assert!(!inside(pt(mm(10.0), mm(10.0))), "the split line cuts the plane");
        assert!(!inside(pt(mm(3.0), mm(16.0))) && inside(pt(mm(5.0), mm(16.0))), "a fill on the plane is a void");
        assert!(!b.items.iter().any(|i| matches!(i.kind, Kind::Fill { .. })), "and not copper in the Gerber");
        assert!(!inside(pt(mm(0.2), mm(2.0))), "pulled back from the edge");
        // The inner (plane) Gerber carries the fill as positive regions.
        let files = coppercraft_gerber::render(&b, &coppercraft_gerber::Options::default());
        let inner = files.iter().find(|(n, _)| n.contains("In1")).map(|(_, t)| t.as_str()).unwrap_or_default();
        assert!(inner.contains("G36") && inner.contains("%LPD*%"), "{:?}", files.iter().map(|f| &f.0).collect::<Vec<_>>());
    }

    /// A plane keeps a neck of copper narrower than the polygon minimum width between two
    /// anti-pads, as Altium does, and still has it after a repour.
    #[test]
    fn a_plane_keeps_its_necks_through_a_repour() {
        let mm = |v: f64| (v * 1e6) as Coord;
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let fill = |min_width| {
            let mut b = Board { stack: LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Copper(2), StackKind::Signal)] }, ..Default::default() };
            let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
            b.outline = (0..4).map(|k| Edge::Line { a: c[k], b: c[(k + 1) % 4] }).collect();
            b.nets = vec![Net { name: "GND".into() }, Net { name: "SIG".into() }];
            let mut project = Project::default();
            // Two SIG pads whose 0.2 mm clearances leave an 0.08 mm neck of plane between them (the
            // hole is the pad's size, so the anti-pad is the same whether it follows the pad or the hole).
            for y in [mm(8.0), mm(8.0) + mm(2.08)] {
                let pad = Pad { name: "1".into(), at: pt(mm(10.0), y), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.6), mm(1.6)), bottom: None, mid: None, expansion: Default::default(), hole: Some(Hole { diameter: mm(1.6), slot: None, plated: true }), net: Some(NetId(1)) };
                b.items.push(Item { id: id(&mut project), origin: None, net: Some(NetId(1)), kind: Kind::Pad(pad) }.into());
            }
            let settings = PourSettings { clearance: Some(mm(0.2)), edge_clearance: Some(mm(0.5)), min_width, ..Default::default() };
            plane_voids(&mut b, &mut project, Layer::Plane(0));
            let pid = add_plane(&mut b, &mut project, "t", Layer::Plane(0), "Plane1", Some(NetId(0)), settings);
            fill_planes(&mut b, &[pid], "t", &mut vec![]);
            (b, pid)
        };
        let neck = |b: &Board| b.items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.fill.iter().any(|f| f.contains(pt(mm(10.0), mm(9.04))))) } else { None }).unwrap();
        // A polygon's minimum width (the default) removes the neck; a plane keeps it.
        assert!(!neck(&fill(None).0), "the test neck is narrower than the polygon minimum width");
        let (mut b, pid) = fill(PLANE_MIN_WIDTH);
        assert!(neck(&b), "the plane keeps the neck");
        assert_eq!(planes_filled(&b), [1, 0]);
        // A plane that was never filled (its repour failed) is not counted as filled.
        let mut unfilled = b.clone();
        if let Some(Kind::Pour(p)) = unfilled.items.iter_mut().find(|i| i.id == pid).map(|i| &mut i.kind) { p.poured = 0; }
        assert_eq!(planes_filled(&unfilled), [0, 0]);
        let rules = coppercraft_pour::Settings::from_board(&b);
        coppercraft_pour::repour(&mut b, pid, &rules).unwrap();
        assert!(neck(&b), "and keeps it after a repour");
    }

    #[test]
    fn a_bottom_part_lands_where_altium_puts_it() {
        let c = PropRecord::from_pairs(&[("X", "100mil"), ("Y", "200mil"), ("ROTATION", "90"), ("LAYER", "BOTTOM")]);
        let pl = placement(&c);
        // The model keeps Altium's numbers: rotation 90 on the bottom side.
        assert_eq!((pl.rotation, pl.mirror), (90.0, true));
        // Altium: pad 1 at (10, 5) mil in the footprint is flipped to (10, -5) and turned 90 degrees.
        let at = pl.apply(pt(254_000, 127_000));
        let want = pt(2_540_000 + 127_000, 5_080_000 + 254_000);
        assert!((at.x - want.x).abs() <= 1 && (at.y - want.y).abs() <= 1, "{at:?}");
    }

    #[test]
    fn frame_round_trips_through_placement() {
        for mirror in [false, true] {
            let fr = Frame { pl: Placement { at: pt(1000, 2000), rotation: 90.0, mirror } };
            let q = pt(1500, 2700);
            let back = fr.pl.apply(fr.p(q));
            assert!((back.x - q.x).abs() <= 1 && (back.y - q.y).abs() <= 1);
            let a = fr.angle(30.0);
            assert!((fr.pl.angle(a) - 30.0).abs() < 1e-9);
        }
    }

    #[test]
    fn outline_arcs_run_vertex_to_vertex() {
        // A 10 mil square with its last edge an arc bulging outwards, given end to start.
        let r = PropRecord::from_pairs(&[
            ("VX0", "0mil"), ("VY0", "0mil"), ("KIND0", "0"),
            ("VX1", "10mil"), ("VY1", "0mil"), ("KIND1", "0"),
            ("VX2", "10mil"), ("VY2", "10mil"), ("KIND2", "1"), ("CX2", "5mil"), ("CY2", "10mil"), ("R2", "5mil"), ("SA2", "0"), ("EA2", "180"),
            ("VX3", "0mil"), ("VY3", "10mil"), ("KIND3", "0"),
        ]);
        let e = outline_edges(&r);
        assert_eq!(e.len(), 4);
        let Edge::Arc { arc } = &e[2] else { panic!("arc expected") };
        assert!(arc.start_point().distance(pt(254_000, 254_000)) < 2.0);
        assert!(arc.end_point().distance(pt(0, 254_000)) < 2.0);
    }

    /// A board outline corner whose value is not a length is left out with a warning; a corner
    /// more than 10 m away still refuses the board.
    #[test]
    fn a_board_outline_corner_that_cannot_be_read_is_left_out_with_a_warning() {
        let make = |bad: &str| {
            let mut d = PcbDoc::from_compound(Default::default());
            d.board_records_mut().push(PropRecord::from_pairs(&[
                ("LAYER1NEXT", "32"), ("LAYER32NEXT", "0"),
                ("VX0", "0mil"), ("VY0", "0mil"),
                ("VX1", bad), ("VY1", "0mil"),
                ("VX2", "100mil"), ("VY2", "100mil"),
                ("VX3", "0mil"), ("VY3", "100mil"),
            ]));
            d
        };
        let doc = make("not a length");
        assert!(damaged("Board.PcbDoc", &doc).is_none(), "an unreadable value is not damage");
        let mut warnings = vec![];
        let mut project = Project::default();
        let b = board(&mut project, &doc, "Board.PcbDoc", &mut warnings);
        assert!(warnings.iter().any(|w| w.contains("board outline corner 1") && w.contains("not a length") && w.contains("left out")), "{warnings:?}");
        assert_eq!(b.outline.len(), 2, "the corner and its two edges are left out");
        let far = damaged("Board.PcbDoc", &make("11000mm")).expect("a far corner is still damage").to_string();
        assert!(far.contains("board outline") && far.contains("more than 10 m"), "{far}");
    }

    /// A far corner in a region is damage; a normal region still imports.
    #[test]
    fn a_region_corner_more_than_10_m_away_is_damage() {
        use coppercraft_altium::pcb::{OutlineVertex, build};
        let props = PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("KIND", "0")]);
        let ring = [(0, 0), (400_000, 0), (400_000, 400_000)].map(|(x, y)| OutlineVertex { x, y, arc: None });
        let region = |at: f64| {
            let mut r = build::region(1, &props, &ring, false);
            assert!(r.set_vertex(false, 0, at, at));
            r
        };
        let doc = || {
            let mut d = PcbDoc::from_compound(Default::default());
            d.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
            d
        };
        let mut far_doc = doc();
        far_doc.regions_mut().push(region(4_000_000_000.0));
        let e = damaged("Board.PcbDoc", &far_doc).expect("damaged").to_string();
        assert!(e.contains("Board.PcbDoc") && e.contains("region") && e.contains("more than 10 m from the origin") && e.contains("file is damaged") && e.contains("Altium") && e.contains("older copy"), "{e}");
        let mut nan_doc = doc();
        nan_doc.regions_mut().push(region(f64::NAN));
        assert!(damaged("Board.PcbDoc", &nan_doc).is_some(), "a non-finite corner is damage");
        let mut good = doc();
        good.regions_mut().push(region(0.0));
        assert!(damaged("Board.PcbDoc", &good).is_none());
        let mut project = Project::default();
        let b = board(&mut project, &good, "Board.PcbDoc", &mut vec![]);
        assert!(b.items.iter().any(|i| matches!(i.kind, Kind::Region { .. })));
    }
}

#[cfg(test)]
mod font_tests {
    use super::{Board, PcbDoc, PropRecord, misplaced};
    use coppercraft_model::pcb::TextFont;

    #[test]
    fn altium_fonts_map_to_the_nearest_bundled_family() {
        let tt = |f: &str, b, i| TextFont::TrueType { family: f.into(), bold: b, italic: i };
        assert_eq!(super::font_of(None), TextFont::StrokeAltium);
        assert_eq!(super::font_of(Some(("Arial".into(), true, false))), tt("Arial", true, false));
        assert_eq!(super::font_of(Some(("Inter".into(), false, false))), tt("Inter", false, false));
        assert_eq!(super::font_of(Some(("Courier New".into(), false, true))), tt("JetBrains Mono", false, true));
        assert_eq!(super::font_of(Some(("Consolas".into(), false, false))), tt("JetBrains Mono", false, false));
    }

    /// A polygon's neck width is its pour's minimum width, so a repour removes what Altium did.
    #[test]
    fn a_polygons_neck_width_is_its_minimum_width() {
        let width = |pairs: &[(&str, &str)]| super::pour_settings(&super::PropRecord::from_pairs(pairs)).min_width;
        assert_eq!(width(&[("REMOVENECKS", "TRUE"), ("NECKWIDTHTHRESHOLD", "5mil")]), Some(127_000));
        assert_eq!(width(&[("NECKWIDTHTHRESHOLD", "3.937mil")]).map(|w| (w as f64 / 100.0).round()), Some(1000.0));
        assert_eq!(width(&[("REMOVENECKS", "FALSE"), ("NECKWIDTHTHRESHOLD", "5mil")]), Some(0), "necks are kept");
        assert_eq!(width(&[]), None, "nothing said: the board's rules decide");
    }

    /// 2500 square mils, as Altium's dialog has it: read only where the polygon uses it.
    #[test]
    fn a_polygons_smallest_island_is_read_where_it_is_on() {
        let least = |pairs: &[(&str, &str)]| super::smallest_island(&super::PropRecord::from_pairs(pairs));
        let area = ("AREATHRESHOLD", "250000000000.000000");
        let old = ("ISLANDAREATHRESHOLD", "2500000000");
        let want = Some((2500.0 * 25_400.0 * 25_400.0) as i64);
        assert_eq!(least(&[("REMOVEISLANDSBYAREA", "TRUE"), area]), want);
        assert_eq!(least(&[("REMOVEISLANDSBYAREA", "TRUE"), old]), want);
        assert_eq!(least(&[("REMOVEISLANDSBYAREA", "FALSE"), area]), None);
        assert_eq!(least(&[("REMOVEISLANDSBYAREA", "FALSE"), old]), None);
        assert_eq!((least(&[area]), least(&[("REMOVEISLANDSBYAREA", "TRUE"), ("AREATHRESHOLD", "x")])), (None, None));
    }

    /// Hatching and the pour-over mode are not imported, and each is said by name with what a
    /// repour will do. A solid polygon that pours over its net has nothing to say.
    #[test]
    fn hatching_and_pour_over_modes_are_warned_about() {
        let said = |pairs: &[(&str, &str)]| super::pour_not_kept(&super::PropRecord::from_pairs(pairs)).collect::<Vec<_>>();
        assert!(said(&[("HATCHSTYLE", "Solid"), ("POUROVER", "TRUE"), ("POUROVERSTYLE", "1")]).is_empty());
        assert!(said(&[("HATCHSTYLE", "Solid"), ("POUROVER", "TRUE")]).is_empty(), "older files have no style");
        assert!(said(&[]).is_empty());
        let w = said(&[("HATCHSTYLE", "45Degree"), ("POUROVERSTYLE", "1")]);
        assert!(w.len() == 1 && w[0].contains("hatched (45Degree)") && w[0].contains("fills it solid"), "{w:?}");
        let w = said(&[("HATCHSTYLE", "None")]);
        assert!(w.len() == 1 && w[0].contains("outline only"), "{w:?}");
        let w = said(&[("HATCHSTYLE", "Solid"), ("POUROVER", "FALSE"), ("POUROVERSTYLE", "2")]);
        assert!(w.len() == 1 && w[0].contains("only polygons of its own net") && w[0].contains("repour"), "{w:?}");
        let w = said(&[("POUROVER", "FALSE")]);
        assert!(w.len() == 1 && w[0].contains("nothing of its own net"), "{w:?}");
        assert_eq!(said(&[("HATCHSTYLE", "90Degree"), ("POUROVERSTYLE", "0")]).len(), 2);
    }

    /// Only a board that has the pair in its file and now has it here is to be read again for it.
    #[test]
    fn a_first_mechanical_pair_left_out_before_is_said() {
        let read = |keys: &[(&str, &str)], pairs: Vec<(u8, u8)>| {
            let mut d = PcbDoc::from_compound(Default::default());
            d.board_records_mut().push(PropRecord::from_pairs(keys));
            misplaced(&d, &Board { layer_pairs: pairs, ..Default::default() })
        };
        let first = [("MECHPAIR0L1", "MECHANICAL2"), ("MECHPAIR0L2", "MECHANICAL3")];
        assert!(read(&first, vec![(2, 3)]).is_some_and(|w| w.contains("first pair of mechanical layers")));
        assert_eq!((read(&first, vec![]), read(&[("MECHPAIR1L1", "MECHANICAL2"), ("MECHPAIR1L2", "MECHANICAL3")], vec![(2, 3)])), (None, None));
    }
}
