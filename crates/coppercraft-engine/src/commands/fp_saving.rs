//! What saving an open part or footprint does to the footprint it shares: the parts that take it,
//! and what is different about it, measured. part.footprint.users answers with it, and the app
//! asks with it before a save changes several parts.

use super::part_3d::track_box;
use super::part_fp::{save_path, shared_in};
use super::selmore::item_layer;
use crate::Session;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Footprint, Hole, Kind, Layer, Pad, PadShape};
use coppercraft_parts::{Part, Trust, cclib};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A part that takes the footprint when it is saved.
#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub part: String,
    /// How it is saved now: a part whose footprint changes turns Unverified.
    pub trust: Trust,
    /// The components placed from it: (board, designator).
    pub placed: Vec<(usize, String)>,
}

/// One difference between the saved footprint and the open one: "Pads 1 to 8, length", "1.95 mm", "1.75 mm".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub what: String,
    pub was: Option<String>,
    pub now: String,
}

#[derive(Debug, Clone, Default)]
pub struct Saving {
    /// The parts whose footprint would change, the open one first. None when it is as saved.
    pub parts: Vec<User>,
    pub changes: Vec<Change>,
}

impl Saving {
    pub(super) fn json(&self) -> (Value, Value) {
        let placed = |u: &User| u.placed.iter().map(|(b, d)| json!({"board": b, "designator": d})).collect::<Vec<_>>();
        (self.parts.iter().map(|u| json!({"part": u.part, "verified": u.trust.label(), "placed": placed(u)})).collect(),
            self.changes.iter().map(|c| json!({"what": c.what, "was": c.was, "now": c.now})).collect())
    }
}

/// What saving the open part or footprint `p` changes in its library.
pub fn saving(s: &Session, p: &Part) -> Saving {
    let Some(path) = save_path(s, &p.id).filter(|f| f.exists()) else { return Saving::default() };
    let all = cclib::load(&path).unwrap_or_default();
    let mut parts = shared_in(&all, &p.id, &p.footprint.name);
    // Of several footprints with the name, footprint.save changes the one that was opened.
    let base = s.footprint_base.get(&p.id).and_then(Option::as_ref);
    parts.retain(|q| q.footprint != p.footprint && base.is_none_or(|b| q.footprint == *b));
    let own = all.iter().find(|q| q.id.eq_ignore_ascii_case(&p.id));
    let old = base.or(own.map(|q| &q.footprint).filter(|f| f.name.eq_ignore_ascii_case(&p.footprint.name))).or(parts.first().map(|q| &q.footprint));
    let changes = old.map(|old| changes(old, &p.footprint)).unwrap_or_default();
    if !super::footprint::is_footprint(&p.id) && (!parts.is_empty() || !changes.is_empty()) {
        parts.insert(0, own.unwrap_or(p));
    }
    let mut placed = super::libupdate::placed_from(s, &p.footprint.name);
    let parts = parts.into_iter().map(|q| User { part: q.id.clone(), trust: q.trust(), placed: placed.remove(&q.id).unwrap_or_default() }).collect();
    Saving { parts, changes }
}

/// Two lengths in mm, with the digits it takes to tell them apart.
fn both(a: Coord, b: Coord) -> (String, String) {
    let digits = match (a - b).abs() { 0 | 10_000.. => 2, 1_000.. => 3, _ => 6 };
    let mm = |n: Coord| format!("{:.digits$}", n as f64 / 1e6);
    (mm(a), mm(b))
}

fn size(a: Point, b: Point) -> (String, String) {
    let (x, y) = (both(a.x, b.x), both(a.y, b.y));
    (format!("{} × {} mm", x.0, y.0), format!("{} × {} mm", x.1, y.1))
}

fn length(a: Coord, b: Coord) -> (Option<String>, String) {
    let (a, b) = both(a, b);
    (Some(format!("{a} mm")), format!("{b} mm"))
}

/// "moved 0.10 mm right and 0.20 mm up".
fn moved(d: Point) -> String {
    let way = |n: Coord, more: &str, less: &str| (n != 0).then(|| format!("{} mm {}", both(n.abs(), 0).0, if n > 0 { more } else { less }));
    format!("moved {}", [way(d.x, "right", "left"), way(d.y, "up", "down")].into_iter().flatten().collect::<Vec<_>>().join(" and "))
}

fn shape(s: PadShape) -> String {
    match s {
        PadShape::Round => "round".into(),
        PadShape::Rect => "rectangle".into(),
        PadShape::Octagon => "octagon".into(),
        PadShape::RoundRect(r) => format!("rectangle with {r}% corners"),
    }
}

/// One difference in a pad: what changed, the value it had (None when there was none) and the
/// value it has now.
type PadChange = (&'static str, Option<String>, String);

/// The shape and size on a bottom side or inner copper layers, against the same side before.
fn stack_changes(out: &mut Vec<PadChange>, bottom: bool, x: Option<(PadShape, Point)>, y: Option<(PadShape, Point)>) {
    let names = if bottom { ("bottom shape", "bottom size", "bottom corner radius") } else { ("inner layers shape", "inner layers size", "inner layers corner radius") };
    let mut add = |what, (was, now)| out.push((what, was, now));
    match (x, y) {
        (Some((sa, za)), Some((sb, zb))) => {
            if sa != sb {
                match (sa, sb) {
                    (PadShape::RoundRect(p), PadShape::RoundRect(q)) => add(names.2, (Some(format!("{p}%")), format!("{q}%"))),
                    _ => add(names.0, (Some(shape(sa)), shape(sb))),
                }
            }
            if za != zb {
                let (was, now) = size(za, zb);
                add(names.1, (Some(was), now));
            }
        }
        (None, Some((sb, zb))) => {
            add(names.0, (Some("none".into()), shape(sb)));
            add(names.1, (Some("none".into()), size(zb, zb).1));
        }
        (Some((sa, za)), None) => {
            add(names.0, (Some(shape(sa)), "none".into()));
            add(names.1, (Some(size(za, za).1), "none".into()));
        }
        (None, None) => {}
    }
}

/// The hole and its plating, against the same hole before.
fn hole_changes(out: &mut Vec<PadChange>, a: &Option<Hole>, b: &Option<Hole>) {
    let mut add = |what, (was, now)| out.push((what, was, now));
    let plated = |on: bool| if on { "plated".to_string() } else { "not plated".to_string() };
    match (a, b) {
        (Some(h), Some(k)) => {
            if h.diameter != k.diameter { add("hole diameter", length(h.diameter, k.diameter)) }
            match (h.slot, k.slot) {
                (Some(x), Some(y)) if x != y => add("slot length", length(x, y)),
                (None, Some(y)) => add("slot length", (Some("round".into()), length(y, y).1)),
                (Some(x), None) => add("slot length", (Some(length(x, x).1), "round".into())),
                _ => {}
            }
            if h.plated != k.plated { add("plating", (Some(plated(h.plated)), plated(k.plated))) }
        }
        (None, Some(k)) => {
            add("hole diameter", (Some("none".into()), length(k.diameter, k.diameter).1));
            if let Some(s) = k.slot { add("slot length", (Some("round".into()), length(s, s).1)) }
            if !k.plated { add("plating", (Some("none".into()), "not plated".into())) }
        }
        (Some(h), None) => {
            add("hole diameter", (Some(length(h.diameter, h.diameter).1), "none".into()));
            if let Some(s) = h.slot { add("slot length", (Some(length(s, s).1), "none".into())) }
            if !h.plated { add("plating", (Some("not plated".into()), "none".into())) }
        }
        (None, None) => {}
    }
}

/// How pad `b` differs from `a`, the same pad as saved: (what, was, now).
pub(super) fn pad_changes(a: &Pad, b: &Pad) -> Vec<PadChange> {
    let mut out = vec![];
    let (long, short) = (|p: Point| p.x.max(p.y), |p: Point| p.x.min(p.y));
    let square = |p: Point| p.x == p.y;
    let mut add = |what, (was, now)| out.push((what, was, now));
    if a.size != b.size {
        if square(a.size) && square(b.size) {
            add("size", length(a.size.x, b.size.x));
        } else if (long(a.size), short(a.size)) == (long(b.size), short(b.size)) {
            let (was, now) = size(a.size, b.size);
            add("size", (Some(was), now));
        } else {
            if long(a.size) != long(b.size) { add("length", length(long(a.size), long(b.size))) }
            if short(a.size) != short(b.size) { add("width", length(short(a.size), short(b.size))) }
        }
    }
    if a.shape != b.shape {
        match (a.shape, b.shape) {
            (PadShape::RoundRect(x), PadShape::RoundRect(y)) => add("corner radius", (Some(format!("{x}%")), format!("{y}%"))),
            _ => add("shape", (Some(shape(a.shape)), shape(b.shape))),
        }
    }
    if a.angle != b.angle { add("angle", (Some(format!("{}°", a.angle)), format!("{}°", b.angle))) }
    if a.at != b.at {
        let at = |p: Point| format!("({:.3}, {:.3}) mm", p.x as f64 / 1e6, p.y as f64 / 1e6);
        add("position", (Some(at(a.at)), at(b.at)));
    }
    stack_changes(&mut out, true, a.bottom, b.bottom);
    stack_changes(&mut out, false, a.mid, b.mid);
    if a.layer != b.layer { add("layer", (Some(a.layer.title(2)), b.layer.title(2))) }
    let mask_default = coppercraft_model::expansion::MASK_GROWTH;
    if a.expansion.mask != b.expansion.mask {
        add("solder mask expansion", length(a.expansion.mask.unwrap_or(mask_default), b.expansion.mask.unwrap_or(mask_default)));
    }
    if a.expansion.paste != b.expansion.paste {
        add("paste expansion", length(a.expansion.paste.unwrap_or(0), b.expansion.paste.unwrap_or(0)));
    }
    for (name, x, y) in [("top", a.expansion.tented.top, b.expansion.tented.top), ("bottom", a.expansion.tented.bottom, b.expansion.tented.bottom)] {
        if x != y {
            let word = |on: bool| if on { "covered".to_string() } else { "open".to_string() };
            let what = if name == "top" { "top solder mask" } else { "bottom solder mask" };
            add(what, (Some(word(x)), word(y)));
        }
    }
    hole_changes(&mut out, &a.hole, &b.hole);
    out
}

/// "Pad 3", "Pads 1 to 8", "Pads 1, 2, A4 and 9 more".
fn pads_text(mut names: Vec<&str>) -> String {
    let key = |n: &&str| (n.parse::<u64>().unwrap_or(u64::MAX), n.to_string());
    names.sort_by_key(key);
    names.dedup();
    let mut runs: Vec<(&str, &str, u64)> = vec![];
    for n in names {
        let number = n.parse::<u64>().ok();
        match (runs.last_mut(), number) {
            (Some(r), Some(k)) if r.1.parse::<u64>().is_ok_and(|last| last + 1 == k) => (r.1, r.2) = (n, r.2 + 1),
            _ => runs.push((n, n, 1)),
        }
    }
    let one = matches!(runs[..], [(_, _, 1)]);
    let runs: Vec<String> = runs.into_iter().flat_map(|(a, b, n)| match n {
        1 => vec![a.to_string()],
        2 => vec![a.to_string(), b.to_string()],
        _ => vec![format!("{a} to {b}")],
    }).collect();
    format!("{} {}", if one { "Pad" } else { "Pads" }, super::footprint::few(&runs))
}

/// The pads by name, those that share one in the order they were made.
fn pads(f: &Footprint) -> BTreeMap<(&str, usize), &Pad> {
    let mut all: Vec<(Id, &Pad)> = f.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((i.id, p)) } else { None }).collect();
    all.sort_by_key(|(id, _)| *id);
    let mut out = BTreeMap::new();
    for (_, p) in all {
        let n = (0..).find(|n| !out.contains_key(&(p.name.as_str(), *n))).unwrap_or_default();
        out.insert((p.name.as_str(), n), p);
    }
    out
}

/// What is on `keep` layers and no pad, without ids.
fn drawn(f: &Footprint, keep: impl Fn(Layer) -> bool) -> Vec<&Kind> {
    f.items.iter().map(|i| &i.kind).filter(|k| !matches!(k, Kind::Pad(_)) && item_layer(k).is_none_or(&keep)).collect()
}

/// The size of the courtyard, if it has one.
fn courtyard(f: &Footprint) -> Option<Point> {
    let r = track_box(f, &[Layer::COURTYARD]);
    (!r.is_empty()).then(|| Point { x: r.width(), y: r.height() })
}

/// What is different about `new`, in the words of a change list: pads first, alike changes together.
fn changes(old: &Footprint, new: &Footprint) -> Vec<Change> {
    let mut found: Vec<(PadChange, Vec<&str>)> = vec![];
    let mut add = |name, change| match found.iter_mut().find(|(c, _)| *c == change) {
        Some((_, names)) => names.push(name),
        None => found.push((change, vec![name])),
    };
    let (a, b) = (pads(old), pads(new));
    for (k, p) in &a {
        match b.get(k) {
            Some(q) => pad_changes(p, q).into_iter().for_each(|c| add(k.0, c)),
            None => add(k.0, ("", None, "removed".into())),
        }
    }
    b.keys().filter(|k| !a.contains_key(k)).for_each(|k| add(k.0, ("", None, "added".into())));
    let mut out: Vec<Change> = found.into_iter().map(|((what, was, now), names)| {
        let pads = pads_text(names);
        Change { what: if what.is_empty() { pads } else { format!("{pads}, {what}") }, was, now }
    }).collect();
    let mut say = |what: &str, was: Option<String>, now: &str| out.push(Change { what: what.into(), was, now: now.into() });
    match (courtyard(old), courtyard(new)) {
        (Some(a), Some(b)) if a != b => {
            let (was, now) = size(a, b);
            say("Courtyard", Some(was), &now);
        }
        (None, Some(b)) => say("Courtyard", None, &format!("{} added", size(b, b).0)),
        (Some(_), None) => say("Courtyard", None, "removed"),
        _ if drawn(old, |l| l == Layer::COURTYARD) != drawn(new, |l| l == Layer::COURTYARD) => say("Courtyard", None, "redrawn"),
        _ => {}
    }
    let silk = |l| matches!(l, Layer::TopOverlay | Layer::BottomOverlay);
    if drawn(old, silk) != drawn(new, silk) { say("Silkscreen", None, "redrawn") }
    let rest = |l| !silk(l) && l != Layer::COURTYARD;
    if drawn(old, rest) != drawn(new, rest) { say("Other layers", None, "redrawn") }
    let tall = |f: &Footprint| f.bodies.iter().map(|b| b.standoff.max(0) + b.height).max().unwrap_or(0);
    if tall(old) != tall(new) && !old.bodies.is_empty() && !new.bodies.is_empty() {
        let (was, now) = length(tall(old), tall(new));
        say("Height", was, &now);
    } else if old.bodies != new.bodies {
        say("3D body", None, "changed");
    }
    if old.description != new.description { say("Description", None, "changed") }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_are_named_in_runs() {
        assert_eq!(pads_text(vec!["3"]), "Pad 3");
        assert_eq!(pads_text(vec!["2", "10", "1", "3", "9"]), "Pads 1 to 3, 9, 10");
        assert_eq!(pads_text(vec!["1", "1", "EP"]), "Pads 1, EP");
    }

    #[test]
    fn close_lengths_get_the_digits_that_tell_them_apart() {
        assert_eq!(both(1_950_000, 1_750_000), ("1.95".into(), "1.75".into()));
        assert_eq!(both(1_950_000, 1_952_000), ("1.950".into(), "1.952".into()));
        assert_eq!(moved(Point { x: -100_000, y: 0 }), "moved 0.10 mm left");
        assert_eq!(moved(Point { x: 100_000, y: 250_000 }), "moved 0.10 mm right and 0.25 mm up");
    }
}
