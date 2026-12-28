//! The check after a save: the files are read again and every difference from the design is named.

use super::Unwritten;
use super::board::{Key, key, net_of, same_edge};
use super::item::Own;
use coppercraft_model::geom::{Arc, Point, Polygon};
use coppercraft_model::pcb::{Board, COMPONENT_KIND, Component, Edge, Item, Kind, Pad, PadShape, Text};
use coppercraft_model::{Id, Origin, Param, Project};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// Lengths this near are one: KiCad keeps six decimals of a millimetre, and an arc by three points.
const NEAR: i64 = 20;

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= NEAR && (a.y - b.y).abs() <= NEAR
}

/// Whether two values are the same but for what writing them in millimetres rounds off.
pub(super) fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(x), Some(y)) => x.abs_diff(y) <= 5,
            _ => (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() < 0.001,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| close(a, b)),
        (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).all(|k| close(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null))),
        _ => a == b,
    }
}

/// The names of what is not the same in two objects.
pub(super) fn fields(a: &Value, b: &Value, skip: &[&str]) -> Vec<String> {
    let (Value::Object(x), Value::Object(y)) = (a, b) else { return if close(a, b) { vec![] } else { vec!["kind".into()] } };
    let mut names: Vec<&String> = x.keys().chain(y.keys()).filter(|k| !skip.contains(&k.as_str())).collect();
    names.sort();
    names.dedup();
    names.into_iter().filter(|k| !close(x.get(*k).unwrap_or(&Value::Null), y.get(*k).unwrap_or(&Value::Null))).map(|k| match k.as_str() { "at" => "place".into(), k => k.replace('_', " ") }).collect()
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
    if a == b {
        return true;
    }
    let area = |v: &[Polygon]| v.iter().map(|p| p.outline.len().min(1) as f64 * (Polygon::new(p.outline.clone()).area().abs() - p.holes.iter().map(|h| Polygon::new(h.clone()).area().abs()).sum::<f64>())).sum::<f64>();
    let bounds = |v: &[Polygon]| crate::util::bbox_points(v.iter().flat_map(|p| p.outline.iter().copied()));
    let (x, y) = (area(a), area(b));
    let fits = match (bounds(a), bounds(b)) {
        (Some(a), Some(b)) => near(a.0, b.0) && near(a.1, b.1),
        (a, b) => a.is_none() && b.is_none(),
    };
    // A nanometre along an edge of 100 mm is 1e5 of these.
    fits && (x - y).abs() <= 1e-5 * x.abs().max(y.abs()) + 1e7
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
            let mut out = fields(&inner(a), &inner(b), if field || turned { &["at", "angle", "type"] } else { &["type"] });
            if !turned && ((t.angle - u.angle + 180.0).rem_euclid(360.0) - 180.0).abs() > 0.001 && !out.iter().any(|f| f == "angle") {
                out.push("angle".into());
            }
            if turned && !field {
                let middle = |t: &Text| {
                    let w = coppercraft_model::stroke_font::width(&t.text, t.height);
                    t.at + Point { x: if t.mirror { -w } else { w } / 2, y: t.height / 2 }.rotated(t.angle)
                };
                let (p, q) = (middle(t), middle(u));
                if p.distance(q) > slack(t) {
                    out.push("place".into());
                }
            }
            out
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
    let (Kind::Text(t), Kind::Text(u)) = (a, b) else { return false };
    // Its start, middle and end, half way up.
    let along = |t: &Text, words: &str| {
        let w = coppercraft_model::stroke_font::width(words, t.height);
        [0, w / 2, w].map(|x| t.at + Point { x: if t.mirror { -x } else { x }, y: t.height / 2 }.rotated(t.angle))
    };
    let (p, mut q) = (along(t, says[0]), along(u, says[1]));
    if ((t.angle - u.angle).rem_euclid(360.0) - 180.0).abs() < 0.001 {
        q.reverse();
    }
    !p.iter().zip(q).any(|(p, q)| p.distance(q) <= slack(t))
}

/// What the field text `it` of a part says.
fn said<'a>(c: &'a Component, it: &Item) -> Option<&'a str> {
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
}

impl Report<'_> {
    pub fn say(&mut self, object: impl Into<String>, what: impl Into<String>) {
        self.out.push(Unwritten { file: self.file.into(), object: object.into(), what: what.into() });
    }

    fn differs(&mut self, object: String, names: &[String]) {
        if !names.is_empty() {
            self.say(object, format!("the KiCad file has another {}", names.join(", ")));
        }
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
    placed: &'a HashMap<Own, Vec<String>>,
    /// Whether islands went from each pour as it was read.
    islands: HashMap<Key, bool>,
}

impl Items<'_> {
    /// Compare items; `who` says what they are in, and `parts` is that part as it was read, as it
    /// is, and in the file.
    fn compare<'b>(&self, ours: impl Iterator<Item = &'b Item>, file: impl Iterator<Item = &'b Item>, who: &str, parts: Option<[&Component; 3]>, r: &mut Report) -> HashMap<Id, Id> {
        let within = parts.map(|p| p[1].id);
        let other = |a: &Item, b: &Item| {
            let mut out = differences(&a.kind, &b.kind);
            // Islands stay in a zone that joins nothing on its net, which hangs on what is around it:
            // nobody changed that setting.
            if let Kind::Pour(p) = &a.kind && key(&a.origin).and_then(|k| self.islands.get(&k)) == Some(&p.remove_islands) {
                out.retain(|d| d != "remove islands");
            }
            if let Some([was, _, file]) = parts && let (Some(x), Some(y)) = (said(was, a), said(file, b)) && strayed(&a.kind, &b.kind, [x, y]) {
                out.push("place".into());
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
        let (mut ids, mut n) = (HashMap::new(), Count::default());
        for i in ours {
            if let Some(uuids) = self.placed.get(&(within, i.id)) {
                let made: Vec<&Item> = uuids.iter().filter_map(|u| there.remove(&(u.clone(), 0, 0))).collect();
                match &made[..] {
                    [] => r.say(name(i), "is not in the KiCad file"),
                    [one] => {
                        ids.insert(i.id, one.id);
                        r.differs(name(i), &other(i, one));
                        self.net(i, one, (name(i), within), r);
                    }
                    many => many.iter().for_each(|m| self.net(i, m, (name(i), within), r)),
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
                    None => r.say(name(i), "is not in the KiCad file"),
                }
                continue;
            };
            // The pieces of one KiCad object can come in another order.
            let same = |t: &&Item| super::shift::alike(&i.kind, &t.kind) || differences(&i.kind, &t.kind).is_empty();
            let elsewhere = || there.range((k.0.clone(), 0, 0)..=(k.0.clone(), u32::MAX, u32::MAX)).find(|(_, t)| same(t)).map(|(k, _)| k.clone());
            let at = if there.get(&k).is_some_and(same) { k } else { elsewhere().unwrap_or(k) };
            match there.remove(&at) {
                Some(twin) => {
                    ids.insert(i.id, twin.id);
                    if !super::shift::alike(&i.kind, &twin.kind) {
                        r.differs(name(i), &other(i, twin));
                    }
                    self.net(i, twin, (name(i), within), r);
                }
                None => r.say(name(i), "is not in the KiCad file"),
            }
        }
        let mut left: Vec<&Item> = there.into_values().chain(loose).collect();
        left.sort_by_key(|i| i.id);
        left.into_iter().for_each(|i| r.say(name(i), "was taken out here and is still in the KiCad file"));
        ids
    }

    fn net(&self, ours: &Item, file: &Item, (name, within): (String, Option<Id>), r: &mut Report) {
        let (a, b) = (net_of(self.now, ours), net_of(self.again, file));
        if !a.is_empty() && b.is_empty() && !matches!(ours.kind, Kind::Pad(_) | Kind::Pour(_)) && within.is_some() && self.placed.contains_key(&(within, ours.id)) {
            r.say(name, format!("it is on {a} here, and KiCad gives copper that is drawn in a part no net: it joins the pad it touches"));
        } else if a != b {
            let of = |n: &str| if n.is_empty() { "no net".to_string() } else { n.to_string() };
            r.nets.push(format!("{name} is on {} here and on {} in the KiCad file", of(&a), of(&b)));
        }
    }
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

fn part(a: &Component, b: &Component) -> Vec<String> {
    let turn = (a.placement.rotation - b.placement.rotation + 180.0).rem_euclid(360.0) - 180.0;
    let mut out: Vec<String> = [
        ("designator", a.designator != b.designator),
        ("place", !near(a.placement.at, b.placement.at) || turn.abs() > 0.001),
        ("side", a.placement.mirror != b.placement.mirror),
        ("lock", a.locked != b.locked),
        ("footprint name", a.footprint.name != b.footprint.name),
        ("footprint description", a.footprint.description != b.footprint.description),
    ].into_iter().filter(|d| d.1).map(|d| d.0.to_string()).collect();
    // A part with no symbol is Graphical here, whatever KiCad says of it.
    let lone = b.unique_id.is_empty() && !a.is_net_tie() && !b.is_net_tie();
    out.extend(other_params(&a.params, &b.params).into_iter().filter(|n| !(lone && n == "type")));
    out
}

/// Everything of a board that is not in the file, which was read again as `again`.
pub(super) fn board(was: &Board, now: &Board, again: &Board, placed: &HashMap<Own, Vec<String>>, r: &mut Report) {
    let islands = was.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some((key(&i.origin)?, p.remove_islands)) } else { None }).collect();
    let items = Items { now, again, placed, islands };
    let mut ids = items.compare(now.items.iter().map(|i| &**i), again.items.iter().map(|i| &**i), "", None, r);
    let (mut n, mut m) = (Count::default(), Count::default());
    let mut there: HashMap<Nth, &Component> = again.components.iter().filter_map(|c| Some((n.next(&c.origin)?, &**c))).collect();
    // By their KiCad ids: ours are others when the file was changed since it was imported.
    let before: HashMap<Key, &Component> = was.components.iter().filter_map(|c| Some((key(&c.origin)?, &**c))).collect();
    let mut inner = vec![];
    for c in &now.components {
        let who = if c.designator.is_empty() { c.footprint.name.clone() } else { c.designator.clone() };
        let k = placed.get(&(None, c.id)).and_then(|u| Some((u.last()?.clone(), 0, 0))).or_else(|| m.next(&c.origin));
        let Some(twin) = k.and_then(|k| there.remove(&k)) else {
            r.say(who, "is not in the KiCad file");
            continue;
        };
        ids.insert(c.id, twin.id);
        r.differs(who.clone(), &part(c, twin));
        let was = key(&c.origin).and_then(|k| before.get(&k).copied()).unwrap_or(c);
        inner.extend(items.compare(c.footprint.items.iter(), twin.footprint.items.iter(), &who, Some([was, c, twin]), r));
    }
    // An item of a part can have the id of something on the board, which is the one that is meant.
    inner.into_iter().for_each(|(ours, file)| { ids.entry(ours).or_insert(file); });
    let mut left: Vec<&Component> = there.into_values().collect();
    left.sort_by_key(|c| c.id);
    left.into_iter().for_each(|c| r.say(c.designator.clone(), "was taken out here and is still in the KiCad file"));
    shape(now, again, r);
    order(now, again, &ids, r);
    rest(was, now, again, &ids, r);
}

fn shape(now: &Board, again: &Board, r: &mut Report) {
    let all = |b: &Board| b.outline.iter().chain(b.cutouts.iter().flatten()).cloned().collect::<Vec<_>>();
    let (a, mut b) = (all(now), all(again));
    let same = a.len() == b.len() && a.iter().all(|x| b.iter().position(|y| same_edge(x, y)).map(|i| b.swap_remove(i)).is_some());
    if !same {
        r.say("board shape", "the outline or a cutout is another one in the KiCad file");
    }
}

/// Whether the pours that overlap are poured in the same order.
fn order(now: &Board, again: &Board, ids: &HashMap<Id, Id>, r: &mut Report) {
    let of = |b: &Board| b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some((i.id, p.order)) } else { None }).collect::<Vec<_>>();
    let there: HashMap<Id, u32> = of(again).into_iter().collect();
    let mut pairs: Vec<(u32, u32)> = of(now).into_iter().filter_map(|(id, o)| Some((o, *there.get(ids.get(&id)?)?))).collect();
    pairs.sort_unstable();
    if pairs.windows(2).any(|w| w[0].0 < w[1].0 && w[0].1 >= w[1].1) {
        r.say("polygons", "their pour order is another one in the KiCad file");
    }
}

/// What a design has besides its first board, which is all that is written: its sheets, its other
/// boards and its settings. `again` is what the files say after the save.
pub(super) fn project(was: &Project, now: &Project, again: &Project, r: &mut Report) {
    match (was.boards.len(), now.boards.len()) {
        (1, 0) => r.say("board", "was taken out here and is still in the KiCad file"),
        (was, now) if now > was => r.say("board", "a board that was added here is not in the KiCad files, which hold the one they had"),
        _ => {}
    }
    const SHEETS: &str = "the change is not written to the KiCad files: make it in KiCad too";
    let json = |s: &coppercraft_model::sch::Sheet| serde_json::to_value(s).unwrap_or_default();
    for s in &now.sheets {
        match was.sheets.iter().find(|w| w.id == s.id) {
            None => r.say(format!("sheet {}", s.name), "was added here and is not in the KiCad files"),
            Some(w) if w != s && !close(&json(w), &json(s)) => r.say(format!("sheet {}", s.name), SHEETS),
            Some(_) => {}
        }
    }
    for w in was.sheets.iter().filter(|w| !now.sheets.iter().any(|s| s.id == w.id)) {
        r.say(format!("sheet {}", w.name), "was taken out here and is still in the KiCad files");
    }
    // What a save of our own files sets is no change to the design.
    const DONE: [&str; 4] = ["sheets", "boards", "next_id", "models"];
    let json = |p: &Project| serde_json::to_value(Project { sheets: vec![], boards: vec![], ..p.clone() }).unwrap_or_default();
    let (a, b, c) = (json(was), json(now), json(again));
    let changed = fields(&a, &b, &DONE);
    for name in fields(&b, &c, &DONE).into_iter().filter(|n| changed.contains(n)) {
        r.say(format!("project {name}"), SHEETS);
    }
}

/// What a board has besides its objects.
fn rest(was: &Board, now: &Board, again: &Board, ids: &HashMap<Id, Id>, r: &mut Report) {
    const DONE: [&str; 11] = ["id", "file", "outline", "cutouts", "nets", "components", "items", "unions", "stripped", "keepout_kinds", "not_held"];
    let json = |b: &Board| {
        // The objects are compared already, and are the most of it.
        let bare = Board { items: vec![], components: vec![], ..b.clone() };
        serde_json::to_value(bare).unwrap_or_default()
    };
    let (a, b, c) = (json(was), json(now), json(again));
    for name in fields(&b, &c, &DONE).into_iter().filter(|n| fields(&a, &b, &DONE).contains(n)) {
        r.say(format!("board {name}"), "the change is not written to the KiCad files: make it in KiCad too");
    }
    let to = |id: &Id| ids.get(id).copied();
    let unions = |b: &Board, map: &dyn Fn(&Id) -> Option<Id>| {
        let mut all: Vec<Vec<Id>> = b.unions.iter().map(|u| { let mut m: Vec<Id> = u.members.iter().filter_map(map).collect(); m.sort(); m }).filter(|m| m.len() > 1).collect();
        all.sort();
        all
    };
    if unions(now, &to) != unions(again, &|i| Some(*i)) {
        r.say("unions", "which objects are in a union is not the same in KiCad's groups");
    }
    let kinds = |b: &Board, map: &dyn Fn(&Id) -> Option<Id>| {
        let mut all: Vec<(Id, String)> = b.keepout_kinds.iter().filter_map(|k| Some((map(&k.id)?, format!("{:?}", k.kinds)))).collect();
        all.sort();
        all
    };
    if kinds(now, &to) != kinds(again, &|i| Some(*i)) {
        r.say("keepouts", "what a keepout keeps out is not the same in the KiCad file");
    }
    let stripped = |b: &Board, map: &dyn Fn(&Id) -> Option<Id>| {
        let mut all: Vec<(Id, String)> = b.stripped.iter().filter_map(|k| Some((map(&k.id)?, format!("{:?} {:?}", k.pad, k.layers)))).collect();
        all.sort();
        all
    };
    if stripped(now, &to) != stripped(again, &|i| Some(*i)) {
        r.say("unused pads", "which pads have their unused shapes removed is not the same in the KiCad file");
    }
}
