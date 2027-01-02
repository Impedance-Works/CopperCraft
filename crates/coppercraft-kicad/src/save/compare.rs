//! The check after a save: the files are read again and every difference from the design is named.

use super::board::{Key, key, net_of, same_edge};
use super::item::Log;
use super::told::{self, Kinds, Unwritten};
use coppercraft_model::dimension::{DimKind, Dimension};
use coppercraft_model::geom::{Arc, Point, Polygon};
use coppercraft_model::pcb::{Board, Body, COMPONENT_KIND, Component, Edge, Item, KeepOutOwner, Kind, Layer, ModelPlacement, PICK_AND_PLACE, Pad, PadShape, Pour, PourConnect, Text};
use coppercraft_model::{Id, Origin, Param, Project};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Lengths this near are one: KiCad keeps six decimals of a millimetre, and an arc by three points.
const NEAR: i64 = 20;

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= NEAR && (a.y - b.y).abs() <= NEAR
}

/// The fields that hold lengths. Any other whole number is a count, a choice, a layer or an id, and
/// has to be just the same.
const LENGTHS: [&str; 46] = [
    "air_gap", "arrow_len", "at", "clearance", "copper", "diameter", "dz", "edge_clearance", "exit", "expansion", "gap", "grid", "h", "h_bottom", "h_top", "height", "hole",
    "length", "line_width", "margin", "mask", "min_r", "min_width", "name_size", "number_size", "offset", "paste", "r", "rad", "radius", "silk_min_text_height", "silk_min_width",
    "size", "slot", "standoff", "step", "stroke", "text_height", "thickness", "tol", "w", "width", "x", "y", "ring", "circle",
];

/// Whether two values are the same but for `off` nanometres in a length, as writing them in
/// millimetres rounds.
pub(super) fn within(a: &Value, b: &Value, off: u64) -> bool {
    close(a, b, off, false)
}

fn close(a: &Value, b: &Value, off: u64, length: bool) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(x), Some(y)) => x.abs_diff(y) <= if length { off } else { 0 },
            _ => (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() < 0.001,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| close(a, b, off, length)),
        (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).all(|k| field(x, y, k, off)),
        _ => a == b,
    }
}

/// Whether the field `k` of two objects is the same.
fn field(x: &Map<String, Value>, y: &Map<String, Value>, k: &str, off: u64) -> bool {
    close(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), off, LENGTHS.contains(&k))
}

/// The names of what is not the same in two objects.
pub(super) fn fields(a: &Value, b: &Value, skip: &[&str]) -> Vec<String> {
    fields_within(a, b, skip, 5)
}

pub(super) fn fields_within(a: &Value, b: &Value, skip: &[&str], off: u64) -> Vec<String> {
    let (Value::Object(x), Value::Object(y)) = (a, b) else { return if within(a, b, off) { vec![] } else { vec!["kind".into()] } };
    let mut names: Vec<&String> = x.keys().chain(y.keys()).filter(|k| !skip.contains(&k.as_str())).collect();
    names.sort();
    names.dedup();
    names.into_iter().filter(|k| !field(x, y, k, off)).map(|k| match k.as_str() { "at" => "place".into(), k => k.replace('_', " ") }).collect()
}

fn same_arc(a: &Arc, b: &Arc) -> bool {
    same_edge(&Edge::Arc { arc: *a }, &Edge::Arc { arc: *b }) || {
        let ends = |x: &Arc| (x.start_point(), x.end_point());
        let ((a0, a1), (b0, b1)) = (ends(a), ends(b));
        !a.is_circle() && !b.is_circle() && near(a.mid_point(), b.mid_point()) && (near(a0, b0) && near(a1, b1) || near(a0, b1) && near(a1, b0))
    }
}

/// Whether polygons cover the same: a hole is a slit in a KiCad file, so the corners can differ.
fn same_area(a: &[Polygon], b: &[Polygon]) -> bool {
    a == b || coppercraft_pour::cover_the_same(a, b, 3 * NEAR)
}

/// What of a pad is not in `q`, but for how one shape can be told in more than one way.
fn pads(p: &Pad, q: &Pad) -> Vec<String> {
    let (mut p, mut q) = (p.clone(), q.clone());
    for p in [&mut p, &mut q] {
        // A bare hole has no copper for its shape to be of.
        if let Some(h) = p.hole.as_ref().filter(|h| !h.plated) && p.size.x.max(p.size.y) <= h.slot.unwrap_or(h.diameter) {
            p.shape = PadShape::Round;
        }
        // A pad is the same turned half round, and a round one however it is turned.
        let round = p.shape == PadShape::Round && p.size.x == p.size.y && p.bottom.is_none() && p.mid.is_none() && p.hole.as_ref().is_none_or(|h| h.slot.is_none());
        p.angle = if round { 0.0 } else { p.angle.rem_euclid(180.0) };
        if p.angle > 179.999 {
            p.angle = 0.0;
        }
        // However much an opening is shrunk past nothing, there is none.
        let half = p.size.x.min(p.size.y) / 2;
        for e in [&mut p.expansion.mask, &mut p.expansion.paste] {
            *e = e.map(|e| e.max(-half - 1));
        }
        p.net = None;
    }
    let json = |p: &Pad| serde_json::to_value(p).unwrap_or_default();
    fields(&json(&p), &json(&q), &[])
}

/// What of an item is not in `b` as it is in `a`.
pub(super) fn differences(a: &Kind, b: &Kind) -> Vec<String> {
    let json = |k: &Kind| serde_json::to_value(k).unwrap_or_default();
    let inner = |k: &Kind| match json(k) {
        Value::Object(o) if o.len() == 1 && o.values().all(Value::is_object) => o.into_iter().next().map(|(_, v)| v).unwrap_or_default(),
        v => v,
    };
    match (a, b) {
        (Kind::Track { layer: l, a, b, width: w }, Kind::Track { layer: m, a: c, b: d, width: v }) => {
            let ends = near(*a, *c) && near(*b, *d) || near(*a, *d) && near(*b, *c);
            [("layer", l != m), ("ends", !ends), ("width", (w - v).abs() > 5)].into_iter().filter(|d| d.1).map(|d| d.0.to_string()).collect()
        }
        (Kind::Pad(p), Kind::Pad(q)) => pads(p, q),
        (Kind::Arc { layer: l, arc: x, width: w }, Kind::Arc { layer: m, arc: y, width: v }) => {
            [("layer", l != m), ("arc", !same_arc(x, y)), ("width", (w - v).abs() > 5)].into_iter().filter(|d| d.1).map(|d| d.0.to_string()).collect()
        }
        (Kind::Region { layer: l, polygon: p, kind: k }, Kind::Region { layer: m, polygon: q, kind: n }) => {
            [("layer", l != m), ("shape", !same_area(std::slice::from_ref(p), std::slice::from_ref(q))), ("kind", k != n)].into_iter().filter(|d| d.1).map(|d| d.0.to_string()).collect()
        }
        // An area with straight sides comes back as a region.
        (Kind::Fill { layer: l, a, b, angle }, Kind::Region { layer: m, polygon, .. }) => {
            let ring = crate::pcb::fill_corners(*a, *b, *angle).to_vec();
            if l == m && same_area(&[Polygon::new(ring)], std::slice::from_ref(polygon)) { vec![] } else { vec!["shape".into()] }
        }
        (Kind::Pour(p), Kind::Pour(q)) => {
            let mut out = fields(&inner(a), &inner(b), &["fill", "order", "poured", "net", "outline", "type"]);
            let area = |v: &[Point]| [Polygon::new(v.to_vec())];
            if !same_area(&area(&p.outline), &area(&q.outline)) {
                out.push("outline".into());
            }
            if !same_area(&p.fill, &q.fill) {
                out.push("poured copper".into());
            }
            out
        }
        (Kind::Text(t), Kind::Text(u)) => {
            let field = t.text.starts_with('.');
            // KiCad turns a part's text that would be upside down about its point, ours in its place.
            let turned = ((t.angle - u.angle).rem_euclid(360.0) - 180.0).abs() < 0.001;
            let mut out = fields(&inner(a), &inner(b), if field || turned { &["at", "angle", "type"] } else { &["angle", "type"] });
            if !turned && ((t.angle - u.angle + 180.0).rem_euclid(360.0) - 180.0).abs() > 0.001 {
                out.push("angle".into());
            }
            if turned && !field {
                let middle = |t: &Text| {
                    let w = coppercraft_model::stroke_font::width_spaced(&t.text, t.wide(), false);
                    t.at + Point { x: if t.mirror { -w } else { w } / 2, y: t.height / 2 }.rotated(t.angle)
                };
                let (p, q) = (middle(t), middle(u));
                if p.distance(q) > slack(t) {
                    out.push("place".into());
                }
            }
            out
        }
        (Kind::Dimension(d), Kind::Dimension(f)) => {
            // Measured the other way along the same line, with the line on the other hand, is the same.
            let one_way = |d: &Dimension| {
                let mut d = d.clone();
                d.angle = d.angle.rem_euclid(360.0);
                if d.kind == DimKind::Linear && (179.999..359.999).contains(&d.angle) {
                    (d.angle, d.offset) = (d.angle - 180.0, -d.offset);
                }
                Kind::Dimension(d)
            };
            fields(&inner(&one_way(d)), &inner(&one_way(f)), &["net", "type"])
        }
        _ => fields(&inner(a), &inner(b), &["net", "type"]),
    }
}

/// How far a text that KiCad turned can be from ours: its letters are not as far from a point above
/// them as from one below.
fn slack(t: &Text) -> f64 {
    (t.height as f64 * 0.2).max(0.1e6)
}

/// Whether a field's text is in another place. `says` is what it said when it was read, and what
/// it says in the file: KiCad keeps the point of a text that is centred or ends there, so new words
/// in it may start elsewhere.
fn strayed(a: &Kind, b: &Kind, says: [&str; 2]) -> bool {
    let Kind::Text(t) = a else { return false };
    !stays(a, b, says, slack(t))
}

/// Whether the texts `a` and `b`, which say `says`, start, end or have their middle in one place.
pub(super) fn stays(a: &Kind, b: &Kind, says: [&str; 2], slack: f64) -> bool {
    let (Kind::Text(t), Kind::Text(u)) = (a, b) else { return false };
    // A text that is drawn turned to read has its point where its words put it: turned, it is where
    // KiCad has it whatever they say.
    meet(t, u, says, slack) || meet(&half_turned(t, says[0]), &half_turned(u, says[1]), says, slack)
}

/// Whether `b`, a part's text in the file, is `a` where KiCad draws it once the part's turn puts it
/// upside down, or no longer does. KiCad then turns it about its point, and a text here turns about
/// the middle of its marks, so the point of ours moves by what is between the two.
fn turned_to_read(a: &Item, b: &Item, [was, now]: [&Component; 2], words: Option<(&str, &str)>) -> bool {
    let (Kind::Text(t), Kind::Text(u)) = (&a.kind, &b.kind) else { return false };
    let Some(k) = key(&a.origin) else { return false };
    let Some(old) = was.footprint.items.iter().find_map(|i| if let Kind::Text(o) = &i.kind && key(&i.origin).as_ref() == Some(&k) { Some(o) } else { None }) else { return false };
    let down = |c: &Component, t: &Text| {
        let p = c.placement.xf();
        let angle = (if p.mirror { p.rotation - t.angle } else { p.rotation + t.angle }).rem_euclid(360.0);
        angle > 90.0 && angle <= 270.0
    };
    if down(was, old) == down(now, t) {
        return false;
    }
    let (x, y) = words.unwrap_or((&t.text, &u.text));
    let near = |t: &Text, u: &Text| meet(t, u, [x, y], slack(t));
    near(&half_turned(t, x), u) || near(t, &half_turned(u, y))
}

/// The same text turned half round about the middle of its marks.
fn half_turned(t: &Text, words: &str) -> Text {
    let mut t = Text { text: words.into(), ..t.clone() };
    t.at = t.at + coppercraft_shapes::font::twice_middle(&t).rotated(t.angle);
    t.angle = (t.angle + 180.0).rem_euclid(360.0);
    t
}

/// Whether two texts that say `says` start, end or have their middle in one place, as they are set.
fn meet(t: &Text, u: &Text, says: [&str; 2], slack: f64) -> bool {
    // Its start, middle and end, half way up.
    let along = |t: &Text, words: &str| {
        let w = coppercraft_model::stroke_font::width_spaced(words, t.wide(), false);
        [0, w / 2, w].map(|x| t.at + Point { x: if t.mirror { -x } else { x }, y: t.height / 2 }.rotated(t.angle))
    };
    let (p, mut q) = (along(t, says[0]), along(u, says[1]));
    if ((t.angle - u.angle).rem_euclid(360.0) - 180.0).abs() < 0.001 {
        q.reverse();
    }
    p.iter().zip(q).any(|(p, q)| p.distance(q) <= slack)
}

/// What the field text `it` of a part says.
pub(super) fn said<'a>(c: &'a Component, it: &Item) -> Option<&'a str> {
    match &it.kind {
        Kind::Text(t) if t.text == ".Designator" => Some(&c.designator),
        Kind::Text(t) if t.text == ".Comment" => Some(c.params.iter().find(|p| p.name == "Value").map_or("", |p| &p.value)),
        _ => None,
    }
}

/// How a thing is told of: what it is and where.
pub(super) fn describe(it: &Item) -> String {
    let (what, p) = match &it.kind {
        Kind::Track { a, .. } => ("track", *a),
        Kind::Arc { arc, .. } => ("arc", arc.start_point()),
        Kind::Via(v) => ("via", v.at),
        Kind::Pad(p) => return format!("pad {}", p.name),
        Kind::Fill { a, .. } => ("fill", *a),
        Kind::Region { polygon, .. } => ("region", polygon.outline.first().copied().unwrap_or_default()),
        Kind::Text(t) => return format!("text {}", t.text),
        Kind::Pour(p) if !p.name.is_empty() => return format!("polygon {}", p.name),
        Kind::Pour(p) => ("polygon", p.outline.first().copied().unwrap_or_default()),
        Kind::Dimension(d) => ("dimension", d.points.first().copied().unwrap_or_default()),
    };
    format!("{what} at {}, {} mm", p.x as f64 / 1e6, p.y as f64 / 1e6)
}

/// Reports differences in one file.
pub(super) struct Report<'a> {
    pub file: &'a str,
    pub out: Vec<Unwritten>,
    /// The objects whose net is another one in the file.
    pub nets: Vec<String>,
    pub warnings: Vec<String>,
}

impl<'a> Report<'a> {
    pub fn new(file: &'a str) -> Report<'a> {
        Report { file, out: vec![], nets: vec![], warnings: vec![] }
    }

    pub fn say(&mut self, kind: &'static str, object: impl Into<String>, what: impl Into<String>) {
        self.tell(kind, String::new(), object, what);
    }

    /// Say something of the KiCad object `id`, or of a piece of it.
    pub fn tell(&mut self, kind: &'static str, id: String, object: impl Into<String>, what: impl Into<String>) {
        self.out.push(Unwritten { file: self.file.into(), kind, id, object: object.into(), what: what.into() });
    }

    fn differs(&mut self, kind: &'static str, id: String, object: String, names: &[String]) {
        if !names.is_empty() {
            self.tell(kind, id, object, format!("the KiCad file has another {}", names.join(", ")));
        }
    }

    /// Say that a setting is another one in the file, which `changed` says was changed here.
    pub fn setting(&mut self, object: impl Into<String>, changed: bool) {
        self.say(told::setting(changed), object, if changed { "the change is not written to the KiCad files: make it in KiCad too" } else { "it was not changed here and is another one in the KiCad file: check it there" });
    }
}

/// Which KiCad object a thing is, which piece of it, and the how manieth with that id.
type Nth = (String, u32, u32);

#[derive(Default)]
struct Count(HashMap<Key, u32>);

impl Count {
    fn next(&mut self, o: &Option<Origin>) -> Option<Nth> {
        let k = key(o)?;
        let n = self.0.entry(k.clone()).or_default();
        *n += 1;
        Some((k.0, k.1, *n - 1))
    }
}

struct Items<'a> {
    now: &'a Board,
    again: &'a Board,
    log: &'a Log,
    /// The pours as they were read.
    pours: HashMap<Key, &'a Pour>,
    /// What a pour with no settings of its own is poured with.
    rules: coppercraft_pour::Settings,
}

impl Items<'_> {
    /// The pour `a` with the values of the board's rules where it has none of its own, or None for other things.
    /// Its twin `b` in the file has them all.
    fn followed(&self, a: &Item, b: &Item) -> Option<Kind> {
        let (Kind::Pour(p), Kind::Pour(q)) = (&a.kind, &b.kind) else { return None };
        let mut p = p.clone();
        let (own, rules) = (&mut p.settings, &self.rules);
        own.clearance = own.clearance.or(Some(rules.clearance));
        // KiCad pours nothing thinner.
        own.min_width = own.min_width.or(Some(rules.min_width.max(50_000)));
        own.vias = own.vias.or(Some(rules.vias.to_model()));
        own.pads = own.pads.or_else(|| Some(match (rules.pads.to_model(), q.settings.pads) {
            // KiCad's zones have four spokes, at an angle that is not in the file.
            (PourConnect::Relief { width, air_gap, .. }, Some(PourConnect::Relief { spokes, angle, .. })) => PourConnect::Relief { spokes, angle, width, air_gap },
            (own, _) => own,
        }));
        // KiCad has the gap to the board's edge in the rules only: a zone nobody changed follows them.
        let was = key(&a.origin).and_then(|k| self.pours.get(&k)).map(|w| w.settings.edge_clearance);
        if own.edge_clearance.is_none() || was == Some(own.edge_clearance) {
            own.edge_clearance = q.settings.edge_clearance;
        }
        Some(Kind::Pour(p))
    }

    /// Compare items; `who` says what they are in, and `parts` is that part as it was read, as it
    /// is, and in the file.
    fn compare<'b>(&self, ours: impl Iterator<Item = &'b Item>, file: impl Iterator<Item = &'b Item>, who: &str, parts: Option<[&Component; 3]>, r: &mut Report) -> HashMap<Id, Id> {
        let within = parts.map(|p| p[1].id);
        let refused = |i: &Item| i.origin.as_ref().is_some_and(|o| self.log.is_refused(within, &o.stream));
        let (ours, file): (Vec<&Item>, Vec<&Item>) = (ours.filter(|i| !refused(i)).collect(), file.filter(|i| !refused(i)).collect());
        let other = |a: &Item, b: &Item| {
            let mut out = self.followed(a, b).map_or_else(|| differences(&a.kind, &b.kind), |k| differences(&k, &b.kind));
            // Whether islands stay in a zone, and which of its corners KiCad does not round, hangs on
            // what is around it: of a zone that nobody changed that is no difference.
            if let Kind::Pour(p) = &a.kind && let Some(k) = key(&a.origin) && let Some(was) = self.pours.get(&k) {
                let left = !self.log.changed.contains(&k.0) && was.outline == p.outline;
                out.retain(|d| !(d == "remove islands" && was.remove_islands == p.remove_islands || d == "outline" && left));
            }
            if let Some([was, now, file]) = parts {
                let words = said(was, a).zip(said(file, b));
                let readable = || turned_to_read(a, b, [was, now], words);
                if let Some((x, y)) = words && strayed(&a.kind, &b.kind, [x, y]) && !readable() {
                    out.push("place".into());
                } else if words.is_none() && out.iter().any(|d| d == "place") && readable() {
                    out.retain(|d| d != "place");
                }
            }
            out
        };
        let mut there: BTreeMap<Nth, &Item> = BTreeMap::new();
        let mut loose: Vec<&Item> = vec![];
        let mut n = Count::default();
        for i in file {
            match n.next(&i.origin) {
                Some(k) => drop(there.insert(k, i)),
                None => loose.push(i),
            }
        }
        let name = |i: &Item| if who.is_empty() { describe(i) } else { format!("{who}: {}", describe(i)) };
        // The pieces of one KiCad object have its id here too.
        let one = |id: &str, nth: u32| format!("{within:?} {id} {nth}");
        let (mut ids, mut n) = (HashMap::new(), Count::default());
        for i in ours {
            let Kinds { missing, other: unlike, .. } = told::on_board(&i.kind);
            if let Some(uuids) = self.log.placed.get(&(within, i.id)) {
                let id = one(uuids.first().map_or("", |u| u), 0);
                let made: Vec<&Item> = uuids.iter().filter_map(|u| there.remove(&(u.clone(), 0, 0))).collect();
                match &made[..] {
                    [] => r.tell(missing, id, name(i), "is not in the KiCad file"),
                    [one] if uuids.len() == 1 => {
                        ids.insert(i.id, one.id);
                        r.differs(unlike, id, name(i), &other(i, one));
                        self.net(i, one, (name(i), within), r);
                    }
                    many if many.len() < uuids.len() => r.tell(told::PARTLY, id, name(i), "is only partly in the KiCad file"),
                    many => {
                        if !in_pieces(i, many) {
                            r.tell(unlike, id, name(i), "one of the objects it is in the KiCad file is not as it is here");
                        }
                        many.iter().for_each(|m| self.net(i, m, (name(i), within), r));
                    }
                }
                continue;
            }
            let Some(k) = n.next(&i.origin) else {
                let twin = loose.iter().position(|l| super::shift::alike(&i.kind, &l.kind)).or_else(|| loose.iter().position(|l| differences(&i.kind, &l.kind).is_empty()));
                match twin {
                    Some(at) => {
                        let twin = loose.remove(at);
                        ids.insert(i.id, twin.id);
                        self.net(i, twin, (name(i), within), r);
                    }
                    None => r.tell(missing, one(&format!("{:?}", i.id), 0), name(i), "is not in the KiCad file"),
                }
                continue;
            };
            let id = one(&k.0, k.2);
            // The pieces of one KiCad object can come in another order.
            let same = |t: &&Item| super::shift::alike(&i.kind, &t.kind) || differences(&i.kind, &t.kind).is_empty();
            let elsewhere = || there.range((k.0.clone(), 0, 0)..=(k.0.clone(), u32::MAX, u32::MAX)).find(|(_, t)| same(t)).map(|(k, _)| k.clone());
            let at = if there.get(&k).is_some_and(same) { k } else { elsewhere().unwrap_or(k) };
            match there.remove(&at) {
                Some(twin) => {
                    ids.insert(i.id, twin.id);
                    if !super::shift::alike(&i.kind, &twin.kind) {
                        r.differs(unlike, id, name(i), &other(i, twin));
                    }
                    self.net(i, twin, (name(i), within), r);
                }
                None => r.tell(missing, id, name(i), "is not in the KiCad file"),
            }
        }
        let mut left: Vec<(&Item, Option<Nth>)> = there.into_iter().map(|(k, i)| (i, Some(k))).chain(loose.into_iter().map(|i| (i, None))).collect();
        left.sort_by_key(|(i, _)| i.id);
        let held: HashSet<&str> = n.0.keys().map(|k| &*k.0).collect();
        for (i, k) in left {
            // Another piece of the same KiCad object is still here.
            let piece = k.as_ref().is_some_and(|k| held.contains(&*k.0) && !n.0.contains_key(&(k.0.clone(), k.1)));
            let kind = if piece { told::PIECE } else { told::on_board(&i.kind).left };
            r.tell(kind, k.map_or_else(|| one(&format!("{:?}", i.id), 0), |k| one(&k.0, k.2)), name(i), "was taken out here and is still in the KiCad file");
        }
        ids
    }

    fn net(&self, ours: &Item, file: &Item, (name, within): (String, Option<Id>), r: &mut Report) {
        let (a, b) = (net_of(self.now, ours), net_of(self.again, file));
        if !a.is_empty() && b.is_empty() && !matches!(ours.kind, Kind::Pad(_) | Kind::Pour(_)) && within.is_some() && self.log.placed.contains_key(&(within, ours.id)) {
            r.say(told::NO_NET, name, format!("it is on {a} here, and KiCad gives copper that is drawn in a part no net: it joins the pad it touches"));
        } else if a != b {
            let of = |n: &str| if n.is_empty() { "no net".to_string() } else { n.to_string() };
            r.nets.push(format!("{name} is on {} here and on {} in the KiCad file", of(&a), of(&b)));
        }
    }
}

/// Whether `made` is all that one thing of ours is drawn as, where KiCad has no such object: the lines
/// and the text of a dimension, copper on every layer, and the halves of a copper circle.
fn in_pieces(it: &Item, made: &[&Item]) -> bool {
    let layer = |i: &Item| match &i.kind {
        Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } => Some(*layer),
        _ => None,
    };
    let kinds = match &it.kind {
        Kind::Dimension(d) => d.shapes(),
        _ if layer(it) == Some(Layer::MultiLayer) => {
            let mut layers: Vec<Layer> = made.iter().filter_map(|m| layer(m)).collect();
            layers.sort_unstable();
            layers.dedup();
            layers.into_iter().map(|l| crate::pcb::on_layer(it, l).kind).collect()
        }
        k => vec![k.clone()],
    };
    let whole: Vec<Kind> = kinds.into_iter().flat_map(|k| match k {
        Kind::Arc { layer, arc, width } if arc.is_circle() && !made.iter().any(|m| matches!(&m.kind, Kind::Arc { arc, .. } if arc.is_circle())) => {
            [0.0, 180.0].map(|on| Kind::Arc { layer, arc: Arc { start: arc.start + on, sweep: 180.0, ..arc }, width }).to_vec()
        }
        k => vec![k],
    }).collect();
    // An arc with no size is a line with no length when it is read.
    let dot = |k: &Kind, m: &Kind| match (k, m) {
        (Kind::Arc { layer: l, arc, width: w }, Kind::Track { layer: m, a, b, width: v }) => arc.radius <= NEAR && l == m && (w - v).abs() <= 5 && near(arc.centre, *a) && near(arc.centre, *b),
        _ => false,
    };
    let mut left = made.to_vec();
    let found = |k: &Kind| left.iter().position(|m| dot(k, &m.kind) || super::shift::alike(k, &m.kind) || differences(k, &m.kind).is_empty()).map(|at| left.swap_remove(at)).is_some();
    whole.len() == made.len() && whole.iter().all(found)
}

fn params(p: &[Param]) -> BTreeMap<&str, &str> {
    p.iter().filter(|p| !p.value.is_empty()).map(|p| (p.name.as_str(), p.value.as_str())).collect()
}

/// The names of the parameters that differ.
pub(super) fn other_params(a: &[Param], b: &[Param]) -> Vec<String> {
    let (a, b) = (params(a), params(b));
    let mut names: Vec<&str> = a.keys().chain(b.keys()).copied().filter(|k| a.get(k) != b.get(k)).collect();
    names.sort_unstable();
    names.dedup();
    names.into_iter().map(|n| if n == COMPONENT_KIND { "type".into() } else { format!("parameter {n}") }).collect()
}

/// Whether the 3D models of two parts are the same files in the same places.
fn same_models(a: &Component, b: &Component) -> bool {
    let of = |c: &Component| c.footprint.bodies.iter().filter(|b| b.has_model()).map(|b| (b.model, b.file.clone(), b.model_place())).collect::<Vec<_>>();
    let (a, mut b) = (of(a), of(b));
    let same = |p: &ModelPlacement, q: &ModelPlacement| {
        let turn = |m: &ModelPlacement| [m.rotation[0], m.rotation[1], m.rotation[2] + m.angle];
        let angles = turn(p).into_iter().zip(turn(q)).all(|(a, b)| ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs() < 0.001);
        angles && near(p.offset, q.offset) && (p.dz - q.dz).abs() <= NEAR && p.scale.into_iter().zip(q.scale).all(|(a, b)| (a - b).abs() < 1e-5)
    };
    a.len() == b.len() && a.iter().all(|x| b.iter().position(|y| (x.0, &x.1) == (y.0, &y.1) && same(&x.2, &y.2)).map(|i| b.swap_remove(i)).is_some())
}

/// What a part's bodies are besides their 3D models.
fn plain_bodies(c: &Component) -> Vec<Body> {
    c.footprint.bodies.iter().map(|b| Body { model: None, file: String::new(), placement: None, ..b.clone() }).collect()
}

/// What of a part is not in the file, where it is `b`. `was` is the part as it was read. Which part of a
/// library it is from is told in our own files only.
fn part(was: &Component, a: &Component, b: &Component) -> Vec<String> {
    let turn = (a.placement.rotation - b.placement.rotation + 180.0).rem_euclid(360.0) - 180.0;
    let mut out: Vec<String> = [
        ("designator", a.designator != b.designator),
        ("place", !near(a.placement.at, b.placement.at) || turn.abs() > 0.001),
        ("side", a.placement.mirror != b.placement.mirror),
        ("lock", a.locked != b.locked),
        ("footprint name", a.footprint.name != b.footprint.name),
        ("footprint description", a.footprint.description != b.footprint.description),
        ("3D model", !same_models(a, b)),
        ("3D body", a.footprint.bodies.len() != was.footprint.bodies.len() && a.footprint.bodies.iter().any(|b| !b.has_model()) || a.footprint.bodies.len() == was.footprint.bodies.len() && plain_bodies(a) != plain_bodies(was)),
        ("place in the position file", a.in_pick_and_place() != b.in_pick_and_place()),
        ("symbol in the schematic", a.unique_id != was.unique_id && a.unique_id != b.unique_id),
    ].into_iter().filter(|d| d.1).map(|d| d.0.to_string()).collect();
    // A part with no symbol is Graphical here, whatever KiCad says of it.
    let lone = b.unique_id.is_empty() && !a.is_net_tie() && !b.is_net_tie() && a.kind() == was.kind();
    let place = format!("parameter {PICK_AND_PLACE}");
    out.extend(other_params(&a.params, &b.params).into_iter().filter(|n| !(lone && n == "type") && *n != place));
    out
}

/// Everything of a board that is not in the file, which was read again as `again`.
pub(super) fn board(was: &Board, now: &Board, again: &Board, log: &Log, r: &mut Report) {
    let pours = was.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some((key(&i.origin)?, p)) } else { None }).collect();
    let items = Items { now, again, log, pours, rules: coppercraft_pour::Settings::from_board(now) };
    let mut said: Vec<_> = log.refused.iter().collect();
    said.sort_by(|a, b| (a.within, &a.id).cmp(&(b.within, &b.id)));
    for f in said {
        r.say(told::REPEATED, f.object.clone(), "the change is not written: change it in KiCad, or give the object an id of its own there");
    }
    edges(was, now, again, r);
    let mut ids = items.compare(now.items.iter().map(|i| &**i), again.items.iter().map(|i| &**i), "", None, r);
    let refused: HashSet<String> = log.refused.iter().filter(|r| r.within.is_none()).map(|r| r.id.clone()).collect();
    let (mut n, mut m) = (Count::default(), Count::default());
    let mut there: HashMap<Nth, &Component> = again.components.iter().filter_map(|c| Some((n.next(&c.origin)?, &**c))).collect();
    // By their KiCad ids: ours are others when the file was changed since it was imported.
    let before: HashMap<Key, &Component> = was.components.iter().filter_map(|c| Some((key(&c.origin)?, &**c))).collect();
    let (mut inner, mut of_parts) = (vec![], HashMap::new());
    for c in &now.components {
        if c.origin.as_ref().is_some_and(|o| refused.contains(&o.stream)) {
            continue;
        }
        let who = if c.designator.is_empty() { c.footprint.name.clone() } else { c.designator.clone() };
        let k = log.placed.get(&(None, c.id)).and_then(|u| Some((u.last()?.clone(), 0, 0))).or_else(|| m.next(&c.origin));
        let twin = if let Some(twin) = k.as_ref().and_then(|key| there.remove(key)) {
            Some(twin)
        } else {
            // A duplicate that is left after another with its id was taken out has the first place now.
            k.as_ref().and_then(|key| {
                let found: Vec<Nth> = there.iter().filter(|(t, twin)| t.0 == key.0 && twin.placement == c.placement && twin.footprint.name == c.footprint.name).map(|(t, _)| t.clone()).collect();
                match &found[..] {
                    [at] => there.remove(at),
                    _ => None,
                }
            })
        };
        let Some(twin) = twin else {
            r.say(told::PART.missing, who, "is not in the KiCad file");
            continue;
        };
        ids.insert(c.id, twin.id);
        let was = key(&c.origin).and_then(|k| before.get(&k).copied()).unwrap_or(c);
        r.differs(told::PART.other, String::new(), who.clone(), &part(was, c, twin));
        let found = items.compare(c.footprint.items.iter(), twin.footprint.items.iter(), &who, Some([was, c, twin]), r);
        of_parts.extend(found.iter().map(|(&ours, &file)| ((c.id, ours), file)));
        inner.extend(found);
    }
    // An item of a part can have the id of something on the board, which is the one that is meant.
    inner.into_iter().for_each(|(ours, file)| { ids.entry(ours).or_insert(file); });
    // Refused changes kept the file's objects: map them so groups and keepouts stay as they are.
    let by_item: HashMap<Key, Id> = again.items.iter().filter_map(|i| Some((key(&i.origin)?, i.id))).collect();
    let by_part: HashMap<Key, Id> = again.components.iter().filter_map(|c| Some((key(&c.origin)?, c.id))).collect();
    for i in was.items.iter().map(|i| &**i) {
        if i.origin.as_ref().is_some_and(|o| refused.contains(&o.stream))
            && let Some(id) = key(&i.origin).and_then(|k| by_item.get(&k))
        {
            ids.entry(i.id).or_insert(*id);
        }
    }
    for i in now.items.iter().map(|i| &**i) {
        if i.origin.as_ref().is_some_and(|o| refused.contains(&o.stream))
            && let Some(id) = key(&i.origin).and_then(|k| by_item.get(&k))
        {
            ids.entry(i.id).or_insert(*id);
        }
    }
    for c in was.components.iter().map(|c| &**c) {
        if c.origin.as_ref().is_some_and(|o| refused.contains(&o.stream))
            && let Some(id) = key(&c.origin).and_then(|k| by_part.get(&k))
        {
            ids.entry(c.id).or_insert(*id);
        }
    }
    for c in now.components.iter().map(|c| &**c) {
        if c.origin.as_ref().is_some_and(|o| refused.contains(&o.stream))
            && let Some(id) = key(&c.origin).and_then(|k| by_part.get(&k))
        {
            ids.entry(c.id).or_insert(*id);
        }
    }
    there.retain(|_, c| !c.origin.as_ref().is_some_and(|o| refused.contains(&o.stream)));
    let mut left: Vec<&Component> = there.into_values().collect();
    left.sort_by_key(|c| c.id);
    left.into_iter().for_each(|c| r.say(told::PART.left, c.designator.clone(), "was taken out here and is still in the KiCad file"));
    shape(now, again, r);
    order(now, again, &ids, r);
    rest(was, now, again, (&ids, &of_parts), r);
}

/// The pours keep the gap to the board's edge that they were read with, and KiCad's zones follow the rule.
fn edges(was: &Board, now: &Board, again: &Board, r: &mut Report) {
    let gap = |b: &Board| b.items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { p.settings.edge_clearance.filter(|_| i.origin.is_some()) } else { None });
    if let (Some(old), Some(new)) = (gap(was), gap(again)) && old != new && gap(now) == Some(old) {
        let mm = |v: i64| v as f64 / 1e6;
        r.warnings.push(format!("KiCad fills its zones up to {} mm from the board's edge, as the rule is now; the polygons here still keep {} mm: change it in their properties for the same copper", mm(new), mm(old)));
    }
}

fn shape(now: &Board, again: &Board, r: &mut Report) {
    let all = |b: &Board| b.outline.iter().chain(b.cutouts.iter().flatten()).cloned().collect::<Vec<_>>();
    let (a, mut b) = (all(now), all(again));
    let same = a.len() == b.len() && a.iter().all(|x| b.iter().position(|y| same_edge(x, y)).map(|i| b.swap_remove(i)).is_some());
    if !same {
        r.say(told::SHAPE, "board shape", "the outline or a cutout is another one in the KiCad file");
    }
}

/// Whether the pours that overlap are poured in the same order.
fn order(now: &Board, again: &Board, ids: &HashMap<Id, Id>, r: &mut Report) {
    let of = |b: &Board| b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some((i.id, p.order)) } else { None }).collect::<Vec<_>>();
    let there: HashMap<Id, u32> = of(again).into_iter().collect();
    let mut pairs: Vec<(u32, u32)> = of(now).into_iter().filter_map(|(id, o)| Some((o, *there.get(ids.get(&id)?)?))).collect();
    pairs.sort_unstable();
    if pairs.windows(2).any(|w| w[0].0 < w[1].0 && w[0].1 >= w[1].1) {
        r.say(told::ORDER, "polygons", "their pour order is another one in the KiCad file");
    }
}

/// What a design has besides its first board and its sheets: its other boards and its settings. `again` is what the files say after the save.
pub(super) fn project(was: &Project, now: &Project, again: &Project, r: &mut Report) {
    if was.boards.len() == 1 && now.boards.is_empty() {
        r.say(told::BOARD_LEFT, "board", "was taken out here and is still in the KiCad file");
    }
    for b in now.boards.iter().skip(was.boards.len()) {
        let who = if b.name.trim().is_empty() { "board".to_string() } else { b.name.clone() };
        r.say(told::BOARD_NEW, who, "a board that was added here and its settings are not in the KiCad files, which hold the one they had");
    }
    // What a save of our own files sets is no change to the design.
    const DONE: [&str; 5] = ["sheets", "boards", "next_id", "models", "variants"];
    let json = |p: &Project| serde_json::to_value(Project { sheets: vec![], boards: vec![], ..p.clone() }).unwrap_or_default();
    let (a, b, c) = (json(was), json(now), json(again));
    settings("project", [&a, &b, &c], &DONE, r);
}

/// Name what differs in the settings of a design or a board: as it was read, as it is, and in the files.
fn settings(of: &str, [was, now, again]: [&Value; 3], done: &[&str], r: &mut Report) {
    // The ids of rules and the like are given anew each time the files are read.
    fn bare(v: &Value) -> Value {
        match v {
            Value::Object(o) => o.iter().filter(|(k, _)| *k != "id").map(|(k, v)| (k.clone(), bare(v))).collect(),
            Value::Array(a) => a.iter().map(bare).collect(),
            v => v.clone(),
        }
    }
    let changed = fields(&bare(was), &bare(now), done);
    for name in fields(&bare(now), &bare(again), done) {
        r.setting(format!("{of} {name}"), changed.contains(&name));
    }
}

/// What a board has besides its objects.
fn rest(was: &Board, now: &Board, again: &Board, (ids, of_parts): (&HashMap<Id, Id>, &HashMap<(Id, Id), Id>), r: &mut Report) {
    const DONE: [&str; 17] = ["pad_classes", "rules", "classes", "stack", "stackup", "fab", "id", "file", "outline", "cutouts", "nets", "components", "items", "unions", "stripped", "keepout_kinds", "not_held"];
    let json = |b: &Board| {
        // The objects are compared already, and are the most of it.
        let mut bare = Board { items: vec![], components: vec![], ..b.clone() };
        // The target of a tuning can be the length its net has (see `project::tuning`), which
        // hangs on where the pads are: of one that nobody changed that is no difference.
        if was.tunings == now.tunings {
            bare.tunings.iter_mut().for_each(|t| t.settings.target = None);
        }
        serde_json::to_value(bare).unwrap_or_default()
    };
    let (a, b, c) = (json(was), json(now), json(again));
    settings("board", [&a, &b, &c], &DONE, r);
    super::own::classes_and_rules(was, now, again, r);
    let to = |id: &Id| ids.get(id).copied();
    let unions = |b: &Board, map: &dyn Fn(&Id) -> Option<Id>| {
        let mut all: Vec<Vec<Id>> = b.unions.iter().map(|u| { let mut m: Vec<Id> = u.members.iter().filter_map(map).collect(); m.sort(); m }).filter(|m| m.len() > 1).collect();
        all.sort();
        all
    };
    if unions(now, &to) != unions(again, &|i| Some(*i)) {
        r.say(told::UNIONS, "unions", "which objects are in a union is not the same in KiCad's groups");
    }
    let kinds = |b: &Board, map: &dyn Fn(KeepOutOwner, Id) -> Option<(KeepOutOwner, Id)>| {
        let mut all: Vec<((KeepOutOwner, Id), Vec<String>)> = b.keepout_kinds.iter().filter_map(|k| {
            let mut kinds: Vec<String> = k.kinds.iter().map(|x| format!("{x:?}")).collect();
            kinds.sort();
            kinds.dedup();
            Some((map(k.owner, k.id)?, kinds))
        }).collect();
        all.sort();
        all
    };
    let there = |owner, id| match owner {
        KeepOutOwner::Component(c) => Some((KeepOutOwner::Component(to(&c)?), *of_parts.get(&(c, id))?)),
        owner => Some((owner, to(&id)?)),
    };
    if kinds(now, &there) != kinds(again, &|owner, id| Some((owner, id))) {
        r.say(told::KEEPOUTS, "keepouts", "what a keepout keeps out is not the same in the KiCad file");
    }
    let stripped = |b: &Board, map: &dyn Fn(&Id) -> Option<Id>| {
        let mut all: Vec<(Id, String)> = b.stripped.iter().filter_map(|k| Some((map(&k.id)?, format!("{:?} {:?}", k.pad, k.layers)))).collect();
        all.sort();
        all
    };
    if stripped(now, &to) != stripped(again, &|i| Some(*i)) {
        r.say(told::UNUSED, "unused pads", "which pads have their unused shapes removed is not the same in the KiCad file");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::import_project;
    use crate::save::save_into;

    /// A part's texts that its turn puts upside down are where KiCad has them, and one that is
    /// moved as well is not.
    #[test]
    fn a_text_turned_to_read_is_told_from_a_moved_one() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-to-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let from = dir.join("from");
        std::fs::create_dir_all(&from).unwrap();
        let text = |head: &str, y: i32| format!("({head} (at 0 {y} 90) (layer \"F.SilkS\") (uuid \"t{y}\") (effects (font (size 1 1) (thickness 0.15))))");
        let texts = [text("property \"Reference\" \"R1\"", 2), text("property \"Value\" \"10p gyp\"", 4), text("fp_text user \"K\"", 6)].concat();
        let board = format!("(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user) (25 \"Edge.Cuts\" user)) (footprint \"L:P\" (layer \"F.Cu\") (uuid \"f\") (at 10 10) {texts} (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"p\"))))");
        std::fs::write(from.join("b.kicad_pcb"), board).unwrap();
        std::fs::write(from.join("b.kicad_pro"), "{}").unwrap();
        let mut i = import_project(&from.join("b.kicad_pro")).unwrap();
        let was = i.project.boards[0].components[0].clone();
        i.project.boards[0].components[0].placement.rotation = 30.0;
        let saved = save_into(&i.project, &from.join("b.kicad_pro"), &i.read, &dir.join("out")).unwrap();
        assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten);
        let (now, file) = (&i.project.boards[0].components[0], import_project(&dir.join("out/b.kicad_pro")).unwrap().project);
        let file = &file.boards[0].components[0];
        let mut seen = 0;
        for a in now.footprint.items.iter().filter(|a| matches!(a.kind, Kind::Text(_))) {
            let b = file.footprint.items.iter().find(|b| key(&b.origin) == key(&a.origin)).unwrap();
            let words = said(now, a).zip(said(file, b));
            assert!(turned_to_read(a, b, [&was, now], words), "{:?} {:?}", a.kind, b.kind);
            assert!(!turned_to_read(a, b, [now, now], words), "the part was not turned");
            for d in [Point { x: 1_000_000, y: 0 }, Point { x: 0, y: 1_000_000 }, Point { x: 400_000, y: 400_000 }] {
                let mut b = Item::clone(b);
                let Kind::Text(t) = &mut b.kind else { unreachable!() };
                t.at = t.at + d;
                assert!(!turned_to_read(a, &b, [&was, now], words), "{d:?} {:?}", a.kind);
            }
            seen += 1;
        }
        assert_eq!(seen, 3);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_dimension_measured_the_other_way_is_the_same() {
        let d = |angle: f64, offset: i64| Kind::Dimension(Dimension { angle, offset, ..Dimension::new(DimKind::Linear, Layer::TopOverlay, vec![Point::ZERO, Point { x: 5_000_000, y: 2_000_000 }]) });
        assert!(differences(&d(90.0, 3_000_000), &d(-90.0, -3_000_000)).is_empty());
        assert!(differences(&d(0.0, 3_000_000), &d(180.0, -3_000_000)).is_empty());
        assert_eq!(differences(&d(0.0, 3_000_000), &d(180.0, 3_000_000)), ["offset"]);
        assert_eq!(differences(&d(0.0, 3_000_000), &d(90.0, 3_000_000)), ["angle"]);
    }
}
