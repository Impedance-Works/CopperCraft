//! Compare DRC errors before and after a tuning edit, for both within-pair and inter-pair apply.

use coppercraft_drc::{ItemRef, Kind, Violation};
use coppercraft_model::geom::{Arc, Coord, Point, distance_to_segment, pt};
use coppercraft_model::pcb::{Board, Kind as PcbKind, Layer};

const SAME_GEOMETRY: f64 = 5.0;

pub(super) fn kind_name(kind: Kind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| format!("{kind:?}"))
}

pub(super) fn rule_tag(v: &Violation) -> &str {
    v.message.split_once(": ").map_or(v.message.as_str(), |(tag, _)| tag)
}

pub(super) fn item_nets(b: &Board, v: &Violation) -> Vec<String> {
    let mut nets: Vec<String> = v
        .items
        .iter()
        .map(|item| match item {
            ItemRef::Item(id) => b
                .items
                .iter()
                .find(|i| i.id == *id)
                .and_then(|i| i.net)
                .and_then(|n| b.net_name(n))
                .map_or_else(|| item.to_string(), str::to_string),
            _ => item.to_string(),
        })
        .collect();
    nets.sort();
    nets.dedup();
    nets
}

/// One piece of copper a DiffPair fault affects, with the attributes that identify it on the
/// board: width, layer, net and the span of the item itself. Tuning can split a track into pieces
/// with new ids, so matching compares this copper instead of only the item ids.
#[derive(Clone, Debug, PartialEq)]
struct FaultGeom {
    net: Option<String>,
    layer: Option<Layer>,
    width: Option<Coord>,
    shape: FaultShape,
}

#[derive(Clone, Debug, PartialEq)]
enum FaultShape {
    Line { a: Point, b: Point },
    Arc { arc: Arc },
    Other(String),
}

fn nearest_on_segment(p: Point, a: Point, b: Point) -> Point {
    let ab = b - a;
    let len2 = ab.dot(ab);
    if len2 == 0 {
        return a;
    }
    let t = ((p - a).dot(ab) as f64 / len2 as f64).clamp(0.0, 1.0);
    pt((a.x as f64 + ab.x as f64 * t).round() as Coord, (a.y as f64 + ab.y as f64 * t).round() as Coord)
}

fn nearest_on_arc(arc: &Arc, p: Point) -> Point {
    let q = p - arc.centre;
    if q.x == 0 && q.y == 0 {
        return arc.mid_point();
    }
    let ang = (q.y as f64).atan2(q.x as f64).to_degrees();
    if arc.covers(ang) {
        Point::polar(arc.centre, arc.radius, ang)
    } else {
        let (s, e) = (arc.start_point(), arc.end_point());
        if p.distance(s) <= p.distance(e) { s } else { e }
    }
}

fn line_distance(p: Point, a: Point, b: Point) -> f64 {
    let d = b - a;
    let len = d.length();
    if len == 0.0 {
        return p.distance(a);
    }
    (p - a).cross(d).abs() as f64 / len
}

fn overlap_length(a: Point, b: Point, c: Point, d: Point) -> f64 {
    let ab = b - a;
    let len = ab.length();
    if len == 0.0 {
        return 0.0;
    }
    let (ux, uy) = (ab.x as f64 / len, ab.y as f64 / len);
    let t = |p: Point| (p.x - a.x) as f64 * ux + (p.y - a.y) as f64 * uy;
    let (lo, hi) = (t(c).min(t(d)), t(c).max(t(d)));
    hi.min(len) - lo.max(0.0)
}

impl FaultGeom {
    fn other(text: String) -> FaultGeom {
        FaultGeom { net: None, layer: None, width: None, shape: FaultShape::Other(text) }
    }

    fn from_item(board: &Board, item: &ItemRef) -> FaultGeom {
        let ItemRef::Item(id) = item else { return FaultGeom::other(item.to_string()) };
        let Some(i) = board.items.iter().find(|i| i.id == *id) else { return FaultGeom::other(item.to_string()) };
        let net = i.net.and_then(|n| board.net_name(n)).map(str::to_string);
        match &i.kind {
            PcbKind::Track { layer, a, b, width } => FaultGeom { net, layer: Some(*layer), width: Some(*width), shape: FaultShape::Line { a: *a, b: *b } },
            PcbKind::Arc { layer, arc, width } => FaultGeom { net, layer: Some(*layer), width: Some(*width), shape: FaultShape::Arc { arc: *arc } },
            _ => FaultGeom { net, layer: None, width: None, shape: FaultShape::Other(item.to_string()) },
        }
    }

    fn distance(&self, p: Point) -> f64 {
        match &self.shape {
            FaultShape::Line { a, b } => distance_to_segment(p, *a, *b),
            FaultShape::Arc { arc } => nearest_on_arc(arc, p).distance(p),
            FaultShape::Other(_) => f64::INFINITY,
        }
    }

    fn reaches(&self, p: Point) -> bool {
        self.distance(p) <= SAME_GEOMETRY
    }

    /// Whether this item and `other` are the same copper near `at`: same net, layer and width,
    /// lying on the same line or circle and reaching the same point at the fault. A piece split
    /// from a longer track matches the longer track because both share the copper at `at`; a
    /// different span elsewhere on the same line does not.
    fn equivalent_at(&self, other: &FaultGeom, at: Point) -> bool {
        if self.net != other.net || self.layer != other.layer || self.width != other.width {
            return false;
        }
        match (&self.shape, &other.shape) {
            (FaultShape::Line { a, b }, FaultShape::Line { a: c, b: d }) => {
                let same_line = line_distance(*c, *a, *b) <= SAME_GEOMETRY
                    && line_distance(*d, *a, *b) <= SAME_GEOMETRY
                    && line_distance(*a, *c, *d) <= SAME_GEOMETRY
                    && line_distance(*b, *c, *d) <= SAME_GEOMETRY;
                let spans_overlap = if *a == *b && *c == *d { (*a).distance(*c) <= SAME_GEOMETRY } else { overlap_length(*a, *b, *c, *d) > SAME_GEOMETRY };
                same_line && spans_overlap && nearest_on_segment(at, *a, *b).distance(nearest_on_segment(at, *c, *d)) <= SAME_GEOMETRY
            }
            (FaultShape::Arc { arc: x }, FaultShape::Arc { arc: y }) => {
                x.centre.distance(y.centre) <= SAME_GEOMETRY
                    && (x.radius as f64 - y.radius as f64).abs() <= SAME_GEOMETRY
                    && nearest_on_arc(x, at).distance(nearest_on_arc(y, at)) <= SAME_GEOMETRY
            }
            (FaultShape::Other(a), FaultShape::Other(b)) => a == b,
            _ => false,
        }
    }
}

/// What a fault's copper is on (layer, net and width), then its shape: the kind, points, angles and text.
type OrderKey = ((Option<Layer>, Option<String>, Option<Coord>), (u8, [i64; 4], [u64; 2], String));

fn order_key(geom: &FaultGeom) -> OrderKey {
    let (rank, x1, y1, x2, y2, bits1, bits2, text) = match &geom.shape {
        FaultShape::Line { a, b } => (0, a.x, a.y, b.x, b.y, 0, 0, String::new()),
        FaultShape::Arc { arc } => (1, arc.centre.x, arc.centre.y, arc.radius, 0, arc.start.to_bits(), arc.sweep.to_bits(), String::new()),
        FaultShape::Other(text) => (2, 0, 0, 0, 0, 0, 0, text.clone()),
    };
    ((geom.layer, geom.net.clone(), geom.width), (rank, [x1, y1, x2, y2], [bits1, bits2], text))
}

fn fault_geoms(b: &Board, v: &Violation) -> Vec<FaultGeom> {
    let mut geoms: Vec<FaultGeom> = v.items.iter().map(|item| FaultGeom::from_item(b, item)).collect();
    geoms.sort_by_key(order_key);
    geoms.dedup();
    geoms
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PairFault {
    rule: String,
    nets: Vec<String>,
    at: Point,
    geoms: Vec<FaultGeom>,
}

impl PairFault {
    fn snapshot(b: &Board, v: &Violation) -> PairFault {
        PairFault { rule: rule_tag(v).to_string(), nets: item_nets(b, v), at: v.at, geoms: fault_geoms(b, v) }
    }

    fn reaches(&self, p: Point) -> bool {
        self.geoms.iter().any(|g| g.reaches(p))
    }

    fn geoms_match(&self, new: &[FaultGeom], at: Point) -> bool {
        if self.geoms.len() != new.len() {
            return false;
        }
        fn assign(old: &[FaultGeom], new: &[FaultGeom], at: Point, i: usize, used: &mut [bool]) -> bool {
            if i == old.len() {
                return true;
            }
            for (j, g) in new.iter().enumerate() {
                if used[j] || !old[i].equivalent_at(g, at) {
                    continue;
                }
                used[j] = true;
                if assign(old, new, at, i + 1, used) {
                    return true;
                }
                used[j] = false;
            }
            false
        }
        assign(&self.geoms, new, at, 0, &mut vec![false; new.len()])
    }

    fn excuses(&self, new: &PairFault, v: &Violation) -> bool {
        if v.kind != Kind::DiffPair || self.rule != new.rule || self.nets != new.nets {
            return false;
        }
        let location_matches = new.at == self.at || (self.reaches(new.at) && new.reaches(new.at));
        if !location_matches {
            return false;
        }
        self.geoms_match(&new.geoms, new.at)
    }
}

/// A typed snapshot of a DRC error, used to compare before and after a tuning edit.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum FaultKey {
    Rule { kind: Kind, rule: String, nets: Vec<String> },
    Pair(PairFault),
    Other { kind: Kind, rule: String, at: Point, message: String, items: Vec<ItemRef> },
}

/// A DRC error that changes message or objects as tuning lengthens a net is compared by kind,
/// rule and net identity; any other error must have the same message and objects as before.
/// DiffPair faults also carry their location and affected copper geometry, including both items,
/// so a new fault elsewhere on the same pair is not hidden by an older one.
pub(super) fn fault_key(b: &Board, v: &Violation) -> FaultKey {
    match v.kind {
        Kind::MatchedLength | Kind::NetLength | Kind::NetAntenna => FaultKey::Rule { kind: v.kind, rule: rule_tag(v).to_string(), nets: item_nets(b, v) },
        Kind::DiffPair => FaultKey::Pair(PairFault::snapshot(b, v)),
        _ => FaultKey::Other { kind: v.kind, rule: rule_tag(v).to_string(), at: v.at, message: v.message.clone(), items: v.items.clone() },
    }
}

pub(super) fn faults(b: &Board) -> Vec<(FaultKey, Violation)> {
    coppercraft_drc::check(b)
        .into_iter()
        .filter(|v| v.kind.severity() == "error")
        .map(|v| {
            let key = fault_key(b, &v);
            (key, v)
        })
        .collect()
}

pub(super) fn new_faults(before: &[(FaultKey, Violation)], after: &[(FaultKey, Violation)]) -> Vec<Violation> {
    let mut used = vec![false; before.len()];
    let old_pairs: Vec<&PairFault> = before
        .iter()
        .filter_map(|(key, v)| match (key, v.kind == Kind::DiffPair) {
            (FaultKey::Pair(pair), true) => Some(pair),
            _ => None,
        })
        .collect();
    let mut out = vec![];
    for (key, v) in after {
        if let Some(i) = before.iter().enumerate().position(|(i, (old_key, _))| !used[i] && old_key == key) {
            used[i] = true;
            continue;
        }
        // An old pair fault can be reported again on pieces after tuning splits a segment. Excuse
        // only a new DiffPair report whose location and affected copper on both items match an old
        // one on the same pair and rule; a fault elsewhere on the pair is new.
        if let FaultKey::Pair(new) = key && old_pairs.iter().any(|old| old.excuses(new, v)) {
            continue;
        }
        out.push(v.clone());
    }
    out
}
