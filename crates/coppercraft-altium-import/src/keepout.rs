//! Keepouts drawn on a copper layer. Altium keeps one as an ordinary track, arc, fill or region
//! with a flag; here each is a keepout region of the same shape, so nothing takes it for copper.

use crate::pcb::capsule;
use coppercraft_altium::pcb::{PcbDoc, Primitive, Record, Region};
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, pt};
use coppercraft_model::outline::fill_ring;
use coppercraft_model::pcb::{Board, Item, KeepOutKinds, KeepOutOwner, KeptOut, Kind, Layer, RegionKind};

pub(crate) use coppercraft_model::pcb::KEEPOUT_REV;

/// Every kind of object a keepout can keep out: via, track, copper, SMD pad, through-hole pad.
pub(crate) const ALL: i64 = 0b11111;

/// `kind` as the keepout it is, when its record is `flagged` and it is on a copper layer. `band`
/// is whether an arc's region has the extra room of an import from [`crate::pcb::KEEPOUT_ARC_REV`].
pub(crate) fn read(kind: Kind, flagged: bool, band: bool) -> Kind {
    let (layer, polygon) = match kind {
        Kind::Track { layer, a, b, width } if flagged && layer.is_copper() => (layer, capsule(a, b, width)),
        Kind::Arc { layer, arc, width } if flagged && layer.is_copper() => (layer, thick(arc, width, band)),
        Kind::Fill { layer, a, b, angle } if flagged && layer.is_copper() => (layer, Polygon::new(fill_ring(a, b, angle))),
        kind => return kind,
    };
    Kind::Region { layer, polygon, kind: RegionKind::KeepOut }
}

/// The object of `stream` a keepout `region` on `layer` was read from, the opposite of [`read`].
/// `None` for a region, and when the shape was edited into one that object cannot have.
pub(crate) fn drawn(stream: &str, layer: Layer, region: &Polygon, band: bool) -> Option<Kind> {
    let p = &region.outline;
    let mid = |a: Point, b: Point| pt((a.x + b.x) / 2, (a.y + b.y) / 2);
    let kind = match (stream, p.len()) {
        ("Tracks6", 18) => Kind::Track { layer, a: mid(p[9], p[17]), b: mid(p[0], p[8]), width: p[0].distance(p[8]).round() as Coord },
        ("Fills6", 4) => {
            let (c, side) = (mid(p[0], p[2]), p[1] - p[0]);
            let half = pt((p[0].distance(p[1]) / 2.0).round() as Coord, (p[1].distance(p[2]) / 2.0).round() as Coord);
            Kind::Fill { layer, a: c - half, b: c + half, angle: (side.y as f64).atan2(side.x as f64).to_degrees() }
        }
        ("Arcs6", _) => middle(p, band).map(|(arc, width)| Kind::Arc { layer, arc, width })?,
        _ => return None,
    };
    let Kind::Region { polygon, .. } = read(kind.clone(), true, band) else { return None };
    // A mirrored part turns the ring round, so any order will do.
    let on = |a: &[Point], b: &[Point]| a.iter().all(|p| b.iter().any(|q| p.distance(*q) <= NEAR));
    (region.holes.is_empty() && on(p, &polygon.outline) && on(&polygon.outline, p)).then_some(kind)
}

/// How far rounding to Altium's units and turning with a part can move a point.
const NEAR: f64 = 20.0;

/// Extra room round the true arc in [`thick`], so a chord never cuts into it.
const BAND_ERR: Coord = 1_002;

/// The arc and width that [`thick`] made `ring` from. The ring begins with the outer side, so
/// the longest run of points on one circle from its start is that.
fn middle(ring: &[Point], band: bool) -> Option<(Arc, Coord)> {
    let first = *ring.first()?;
    let (centre, end) = (2..ring.len()).rev().find_map(|e| {
        let c = centre(first, ring[e / 2], ring[e])?;
        ring[..=e].iter().all(|p| (p.distance(c) - first.distance(c)).abs() <= NEAR).then_some((c, e))
    })?;
    let outer = first.distance(centre);
    let angle = |p: Point| ((p.y - centre.y) as f64).atan2((p.x - centre.x) as f64).to_degrees();
    // A full circle comes back to its first point, which no circle through three points shows.
    let end = if ring.get(end + 1) == Some(&first) { end + 1 } else { end };
    let sweep: f64 = ring[..=end].windows(2).map(|w| (angle(w[1]) - angle(w[0]) + 180.0).rem_euclid(360.0) - 180.0).sum();
    let inner = ring.iter().map(|p| p.distance(centre)).fold(outer, f64::min);
    let width = (outer - inner - if band { 2.0 * BAND_ERR as f64 } else { 0.0 }).round() as Coord;
    Some((Arc { centre, radius: ((outer + inner) / 2.0).round() as Coord, start: angle(first), sweep }, width))
}

/// The centre of the circle through three points.
fn centre(a: Point, b: Point, c: Point) -> Option<Point> {
    let ((bx, by), (cx, cy)) = [b - a, c - a].map(|p| (p.x as f64, p.y as f64)).into();
    let d = 2.0 * (bx * cy - by * cx);
    let (b2, c2) = (bx * bx + by * by, cx * cx + cy * cy);
    let at = |v: f64| (v / d).round() as Coord;
    (d != 0.0).then(|| a + pt(at(cy * b2 - by * c2), at(bx * c2 - cx * b2)))
}

/// What an arc `width` wide with round ends covers, as one ring: a full circle is cut open where
/// it starts, and one as wide as its radius is the whole disc.
fn thick(arc: Arc, width: Coord, band: bool) -> Polygon {
    const ERR: Coord = 1_000;
    let e = if band { BAND_ERR } else { 0 };
    let half = width / 2;
    let side = |radius: Coord| Arc { radius: radius + e, ..arc }.flatten(ERR);
    let inner_radius = arc.radius - half - e;
    let (outer, mut inner) = (side(arc.radius + half), if arc.radius > half + e { Arc { radius: inner_radius, ..arc }.flatten(ERR) } else { vec![] });
    inner.reverse();
    // The ends of a nearly full circle run into each other: closed, it covers the gap too.
    let gap = (360.0 - arc.sweep.abs()).max(0.0).to_radians() * arc.radius as f64;
    if inner.is_empty() || gap <= width as f64 {
        let full = |radius: Coord| Arc { radius, sweep: 360.0, ..arc }.flatten(ERR);
        let mut ring = full(arc.radius + half + e);
        if !inner.is_empty() {
            ring.extend(full(inner_radius).into_iter().rev());
        }
        return Polygon::new(ring);
    }
    let turn = 180.0_f64.copysign(arc.sweep);
    let cap = |centre: Point, start: f64| Arc { centre, radius: half + e, start, sweep: turn }.flatten(ERR);
    let mut ring = [outer, cap(arc.end_point(), arc.end_angle()), inner, cap(arc.start_point(), arc.start + 180.0)].concat();
    ring.dedup();
    Polygon::new(ring)
}

/// Whether record `i` of `stream` is flagged as a keepout.
pub(crate) fn flagged(doc: &PcbDoc, stream: &str, i: usize) -> bool {
    match stream {
        "Tracks6" => doc.tracks().get(i).is_some_and(Primitive::is_keepout),
        "Arcs6" => doc.arcs().get(i).is_some_and(Primitive::is_keepout),
        "Fills6" => doc.fills().get(i).is_some_and(Primitive::is_keepout),
        "Regions6" => doc.regions().get(i).is_some_and(Primitive::is_keepout),
        "ShapeBasedRegions6" => doc.shape_regions().get(i).is_some_and(Primitive::is_keepout),
        _ => false,
    }
}

/// Altium's bit for each kind of object a keepout can keep out.
const BITS: [(KeptOut, i64); 5] = [(KeptOut::Via, 1), (KeptOut::Track, 2), (KeptOut::Copper, 4), (KeptOut::SmdPad, 8), (KeptOut::ThroughPad, 16)];

/// Where the record of a track, an arc and a fill says what its keepout keeps out.
pub(crate) const TRACK: usize = 45;
pub(crate) const ARC: usize = 56;
pub(crate) const FILL: usize = 46;

/// The kinds of object `bits` keep out, when they are not all.
fn some(bits: i64) -> Option<Vec<KeptOut>> {
    (bits & ALL != ALL).then(|| BITS.iter().filter(|(_, b)| bits & b != 0).map(|(k, _)| *k).collect())
}

/// The kinds of object keepout `p` keeps out, when they are not all: byte `at` of its record. An
/// older record ends before it and keeps out everything.
fn only<P: Primitive>(p: &P, at: usize) -> Option<Vec<KeptOut>> {
    p.main().get(at).filter(|_| p.is_keepout()).and_then(|&b| some(b.into()))
}

/// The keepouts of `b`, just read from `doc`, that keep out only some kinds of object.
pub(crate) fn kinds(doc: &PcbDoc, b: &Board) -> Vec<KeepOutKinds> {
    let region = |r: &Region| r.props().get_i64(RESTRICTIONS).filter(|_| r.is_keepout()).and_then(some);
    let of = |(owner, it): (KeepOutOwner, &Item)| {
        let o = it.origin.as_ref()?;
        let i = o.index as usize;
        let kinds = match o.stream.as_str() {
            "Tracks6" => only(doc.tracks().get(i)?, TRACK),
            "Arcs6" => only(doc.arcs().get(i)?, ARC),
            "Fills6" => only(doc.fills().get(i)?, FILL),
            "Regions6" => region(doc.regions().get(i)?),
            "ShapeBasedRegions6" => region(doc.shape_regions().get(i)?),
            _ => None,
        };
        Some(KeepOutKinds { id: it.id, kinds: kinds?, owner })
    };
    let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (KeepOutOwner::Component(c.id), i)));
    parts.chain(b.items.iter().map(|i| (KeepOutOwner::Board, &**i))).filter_map(of).collect()
}

/// The property of a region that says what its keepout keeps out.
pub(crate) const RESTRICTIONS: &str = "KEEPOUTRESTRICTIONS";

/// `kinds` as Altium's bits.
pub(crate) fn bits(kinds: &[KeptOut]) -> u8 {
    BITS.iter().filter(|(k, _)| kinds.contains(k)).map(|(_, b)| *b as u8).sum()
}

/// Make new record `p` a keepout of what `bits` say, or not one at all. They go in byte `at`; a
/// record that ends before it keeps out everything, and is made longer to say less.
pub(crate) fn set<P: Primitive + Record>(p: &mut P, keepout: bool, at: usize, bits: u8) {
    p.set_keepout(keepout);
    if !keepout {
        return;
    }
    if p.main().len() <= at && i64::from(bits) != ALL {
        // Altium's records with the byte have three more after it.
        let len = at + 4;
        let mut raw = p.raw().to_vec();
        raw.resize(5 + len, 0);
        raw[1..5].copy_from_slice(&(len as u32).to_le_bytes());
        *p = P::from_raw(raw);
    }
    if p.main().len() > at {
        p.patch(at, &[bits]);
    }
}

/// How far `now` is from `was`, when it is the same shape in another place.
pub(crate) fn shift(now: &Polygon, was: &Polygon) -> Option<Point> {
    let d = *now.outline.first()? - *was.outline.first()?;
    let same = |a: &[Point], b: &[Point]| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| *p - *q == d);
    (same(&now.outline, &was.outline) && now.holes.len() == was.holes.len() && now.holes.iter().zip(&was.holes).all(|(a, b)| same(a, b))).then_some(d)
}

/// Whether a flagged record on `layer` was read as a keepout region by import revision `rev`.
pub(crate) fn is_region(rev: u32, flagged: bool, layer: Layer) -> bool {
    rev >= KEEPOUT_REV && flagged && layer.is_copper()
}
