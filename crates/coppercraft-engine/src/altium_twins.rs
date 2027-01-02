//! The same thing done here and in Altium is one thing. A design goes to Altium and comes back, so
//! an object made here is in its files too, as Altium writes it: a hair off, as it counts in
//! 2.54 nm, and without what it has no place for.

use crate::altium_merge::{Nets, Obj, Sides, board_pairs, hash, match_up, sheet_pairs};
use crate::altium_saved::{one_list, only_used};
use crate::commands::add_existing::each_id;
use crate::commands::replace::{REPLACED, settle_in_file};
use coppercraft_altium_import::{on_grid, writeback::there_and_back};
use coppercraft_connect::channels::LINK;
use coppercraft_model::expansion::Expansions;
use coppercraft_model::pcb::{self, Board};
use coppercraft_model::sch::{self, Sheet};
use coppercraft_model::variant::{PartRef, StoredVariant};
use coppercraft_model::params::ParamText;
use coppercraft_model::{Id, Param, Project, Shared, param};
use coppercraft_vcs::{pcb_object, sch_object};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Where an object is and what it says, without how it looks.
pub(crate) fn place(v: &impl Serialize, out: &mut Vec<Value>) {
    fn walk(v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::Object(m) => m.iter().for_each(|(k, v)| match (k.as_str(), v) {
                ("x" | "y", Value::Number(n)) => out.push(n.as_i64().map_or(v.clone(), |n| on_grid(n).into())),
                ("layer" | "from" | "to" | "text" | "name" | "net" | "designator", v) if !v.is_object() => out.push(v.clone()),
                ("fill" | "symbol" | "footprint" | "label", _) => {}
                (_, v) => walk(v, out),
            }),
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    walk(&json(v), out);
}

/// A designator that names one part: `R4`, not `R?`.
fn named(d: &str) -> Option<String> {
    (!d.is_empty() && !d.ends_with('?')).then(|| d.to_lowercase())
}

fn sheet_objects(s: &Sheet, new: &impl Fn(Id) -> bool) -> Vec<Obj> {
    let one = |i: &Shared<sch::Item>| {
        let key = match &i.kind {
            sch::Kind::Component(c) => named(&c.designator).map(|d| format!("{d}/{}", c.part)),
            _ => None,
        };
        let mut at = vec![];
        place(&i.kind, &mut at);
        Obj { id: i.id, key, same: hash(&at), kind: sch_object(&i.kind) }
    };
    s.items.iter().filter(|i| new(i.id)).map(one).collect()
}

fn board_objects(b: &Board, nets: &[u32], new: &impl Fn(Id) -> bool) -> [Vec<Obj>; 2] {
    let one = |i: &Shared<pcb::Item>| {
        let mut own = (**i).clone();
        let mut at = vec![];
        own.each_net(|n| at.push(json(&n.take().and_then(|n| nets.get(n.0 as usize)))));
        place(&own.kind, &mut at);
        Obj { id: i.id, key: None, same: hash(&at), kind: pcb_object(&i.kind) }
    };
    let part = |c: &Shared<pcb::Component>| {
        let mut at = vec![];
        place(&(&c.designator, c.placement), &mut at);
        Obj { id: c.id, key: named(&c.designator), same: hash(&at), kind: "component" }
    };
    [b.items.iter().chain(&b.shelved).filter(|i| new(i.id)).map(one).collect(), b.components.iter().filter(|c| new(c.id)).map(part).collect()]
}

/// Find the objects that are new in both `ours` and `theirs`, and are the same ones: parts by
/// their designator, the rest by what they are, where, on which layer and net. `ids` has the id
/// here of each object of `theirs` that is in the base, and gets that of these.
pub fn find(ours: &Project, base: &Project, theirs: &Project, ids: &mut HashMap<u64, u64>) {
    let mut old = HashSet::new();
    each_id(&mut base.clone(), &mut |i| { old.insert(*i); });
    let known: HashSet<u64> = ids.keys().copied().collect();
    let (mine, new) = (|i: Id| !old.contains(&i), |i: Id| !known.contains(&i.0));
    for (i, j) in sheet_pairs(ours, theirs) {
        let (x, y) = (&ours.sheets[i], &theirs.sheets[j]);
        if mine(x.id) == new(y.id) {
            ids.entry(y.id.0).or_insert(x.id.0);
            match_up(&sheet_objects(x, &mine), &sheet_objects(y, &new), false, ids);
        }
    }
    let models = |p: &Project, new: &dyn Fn(Id) -> bool| p.models.iter().filter(|m| new(m.id)).map(|m| Obj { id: m.id, key: None, same: hash(&m.sha256()), kind: "model" }).collect::<Vec<_>>();
    match_up(&models(ours, &mine), &models(theirs, &new), false, ids);
    for (i, j) in board_pairs(ours, theirs) {
        let (x, y) = (&ours.boards[i], &theirs.boards[j]);
        if mine(x.id) != new(y.id) {
            continue;
        }
        ids.entry(y.id.0).or_insert(x.id.0);
        let mut nets = Nets::default();
        let (nx, ny) = (nets.of(x), nets.of(y));
        for (a, b) in board_objects(x, &nx, &mine).iter().zip(&board_objects(y, &ny, &new)) {
            match_up(a, b, false, ids);
        }
        let by_id = |b: &Board| b.components.iter().map(|c| (c.id.0, c.clone())).collect::<HashMap<_, _>>();
        let (own, was) = (by_id(x), base.boards.iter().flat_map(|b| by_id(b)).collect::<HashMap<_, _>>());
        for c in &y.components {
            if let Some(d) = ids.get(&c.id.0).and_then(|i| own.get(i)) {
                // A part of the base has new objects when both have the same other footprint.
                if let Some(b) = was.get(&d.id.0) {
                    if !d.footprint.items.iter().any(|i| mine(i.id)) || !same_footprint(d, c) || same_footprint(b, c) {
                        continue;
                    }
                    c.footprint.items.iter().for_each(|i| { ids.remove(&i.id.0); });
                }
                let of = |c: &pcb::Component| c.footprint.items.iter().map(|i| Obj { id: i.id, key: None, same: hash(&pcb_object(&i.kind)), kind: pcb_object(&i.kind) }).collect::<Vec<_>>();
                match_up(&of(d), &of(c), true, ids);
            }
        }
    }
}

/// The JSON of a board text with its place given as its cell corner, whichever way it is kept, so
/// that both ways compare. `None` for anything else.
fn cell_text(v: &Value) -> Option<Value> {
    let map = v.as_object()?;
    let tagged = map.get("type").is_some_and(|t| t == "text");
    let plain = map.contains_key("text") && map.contains_key("at") && map.contains_key("height") && map.contains_key("stroke");
    if !tagged && !plain {
        return None;
    }
    let mut fields = map.clone();
    fields.remove("type");
    let mut text: pcb::Text = serde_json::from_value(Value::Object(fields)).ok()?;
    text.at = coppercraft_shapes::font::cell_corner(&text);
    text.on_baseline = false;
    serde_json::to_value(&text).ok()
}

/// The same but for what a trip through Altium's files changes: lengths move by a nanometre or two,
/// also a coordinate at 0 when its part is turned, where any other small number is a count or a
/// flag; and text in the plain stroke font comes back in it with Altium's spacing.
pub(crate) fn near(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let (ca, cb) = (cell_text(a), cell_text(b));
            let (x, y) = match (&ca, &cb) {
                (Some(Value::Object(cx)), Some(Value::Object(cy))) => (cx, cy),
                _ => (x, y),
            };
            x.keys().chain(y.keys()).all(|k| {
                let (v, w) = (x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null));
                let same = match k.as_str() {
                    "id" | "net" | "model" => v == w,
                    "x" | "y" => near(v, w) || v.as_i64().zip(w.as_i64()).is_some_and(|(v, w)| v.abs_diff(w) <= 3),
                    _ => near(v, w),
                };
                same || k == "font" && [v, w].iter().all(|f| f.is_null() || f["kind"] == "stroke_altium")
            })
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| near(v, w)),
        (Value::Number(v), Value::Number(w)) => match (v.as_i64(), w.as_i64()) {
            (Some(v), Some(w)) => v == w || v.abs().min(w.abs()) > 1000 && v.abs_diff(w) <= 3,
            _ => v.as_f64().zip(w.as_f64()).is_some_and(|(v, w)| (v - w).abs() < 1e-3),
        },
        _ => a == b,
    }
}

/// With each box from its lowest corner to its highest: one that was turned or mirrored here has
/// others, Altium's files have these, and all draw the same.
pub(crate) fn json(v: &impl Serialize) -> Value {
    fn boxed(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.values_mut().for_each(boxed);
                if !["rect", "round_rect"].iter().any(|s| m.get("shape").is_some_and(|x| x == s)) && !["fill", "compile_mask"].iter().any(|t| m.get("type").is_some_and(|x| x == t)) {
                    return;
                }
                for k in ["x", "y"] {
                    let at = |c: &str| m.get(c)?.get(k)?.as_i64();
                    if let (Some(a), Some(b)) = (at("a"), at("b")) {
                        (m["a"][k], m["b"][k]) = (a.min(b).into(), a.max(b).into());
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(boxed),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(v).unwrap_or_default();
    boxed(&mut v);
    v
}

/// A box with only its corners told the other way round is no change made in Altium: those of `base`.
pub fn one_way_round(base: &Project, theirs: &mut Project) {
    fn each<T: Clone + PartialEq + Serialize>(b: &[Shared<T>], t: &mut [Shared<T>], id: impl Fn(&T) -> Id) {
        let was: HashMap<Id, &Shared<T>> = b.iter().map(|x| (id(x), x)).collect();
        for t in t {
            if let Some(b) = was.get(&id(t)) && *b != t && json(b) == json(t) {
                *t = (*b).clone();
            }
        }
    }
    for t in &mut theirs.sheets {
        if let Some(b) = base.sheets.iter().find(|b| b.id == t.id && *b != t) {
            each(&b.items, &mut t.items, |i| i.id);
        }
    }
    for t in &mut theirs.boards {
        if let Some(b) = base.boards.iter().find(|b| b.id == t.id && *b != t) && b.nets == t.nets {
            let t = &mut **t;
            each(&b.items, &mut t.items, |i| i.id);
            each(&b.components, &mut t.components, |c| c.id);
        }
    }
}

/// Without where it was read from, for a pour without its fill, which Altium works out itself (and
/// for one of no net that keeps its copper, without the setting for islands, which says nothing), and
/// for a covered via without its mask expansion: it has no opening, and Altium's files give it one.
pub(crate) fn bare(i: &pcb::Item) -> pcb::Item {
    let mut i = pcb::Item { origin: None, ..i.clone() };
    let net = i.net;
    match &mut i.kind {
        pcb::Kind::Pour(p) => {
            (p.fill, p.poured) = Default::default();
            p.remove_islands &= p.net.or(net).is_some() || p.settings.remove_dead;
        }
        pcb::Kind::Via(v) if v.mask.open.is_none() => v.mask.expansion = None,
        _ => {}
    }
    i
}

/// The vias of `b` covered on one side that follow the mask rules, as Altium's files have them:
/// with the expansion the rules give, for its own.
fn half_covered(b: &Board) -> HashMap<Id, pcb::Item> {
    let rules = Expansions::of(b);
    let one = |i: &Shared<pcb::Item>| {
        let mut own = (**i).clone();
        let pcb::Kind::Via(v) = &mut own.kind else { return None };
        if v.mask.expansion.is_some() || v.mask.open.top == v.mask.open.bottom {
            return None;
        }
        v.mask.expansion = Some(rules.of_item(i, None).mask.unwrap_or(101_600).max(-v.diameter));
        Some((i.id, own))
    };
    b.items.iter().filter_map(one).collect()
}

/// Whether the footprints of two parts have the same objects, whatever their ids and nets.
fn same_footprint(a: &pcb::Component, b: &pcb::Component) -> bool {
    let plain = |c: &pcb::Component| {
        let one = |i: &pcb::Item| {
            let mut i = pcb::Item { id: Id(0), ..bare(i) };
            i.each_net(|n| *n = None);
            (pcb_object(&i.kind), json(&i))
        };
        let mut v: Vec<_> = c.footprint.items.iter().map(one).collect();
        v.sort_by_key(|(kind, _)| *kind);
        json(&v)
    };
    near(&plain(a), &plain(b))
}

/// Whether `b`, from Altium's files, is the part `a`. A board file there has no parameters but the
/// height, which is 0 for a part that has none here; that a part was replaced here is not in them.
fn same_part(a: &pcb::Component, b: &pcb::Component) -> bool {
    let height = |p: &Param| p.name == pcb::COMPONENT_HEIGHT;
    let no_params = b.params.iter().all(height);
    let no_height = !a.params.iter().any(height) && param(&b.params, pcb::COMPONENT_HEIGHT) == Some("0mil");
    let plain = |c: &pcb::Component| {
        let mut c = pcb::Component { origin: None, part: if a.part.is_empty() || b.part.is_empty() { String::new() } else { c.part.clone() }, ..c.clone() };
        c.params.retain(|p| p.name != REPLACED && if height(p) { !no_height } else { !no_params });
        // Altium has no order for them.
        c.params.sort_by(|a, b| a.name.cmp(&b.name));
        // A part made here gets its unique id when it is written, and one of a sheet used several
        // times has a link in its place here.
        if [a, b].iter().any(|c| c.unique_id.is_empty() || c.unique_id.starts_with(LINK)) {
            c.unique_id.clear();
        }
        c.footprint.items = c.footprint.items.iter().map(bare).collect();
        c.footprint.items.sort_by_key(|i| i.id);
        c.footprint.bodies.iter_mut().for_each(|b| b.origin = None);
        json(&c)
    };
    near(&plain(a), &plain(b))
}

/// Whether `t`, from Altium's files, is the new item `o` of a sheet: as it is here, or as one of
/// `written`, the items of that sheet as Altium's files have them.
pub(crate) fn same_item(o: &sch::Item, t: &sch::Item, written: &[Shared<sch::Item>]) -> bool {
    let plain = |i: &sch::Item| {
        let mut i = sch::Item { id: Id(0), origin: None, ..i.clone() };
        if let (sch::Kind::Component(c), sch::Kind::Component(was)) = (&mut i.kind, &o.kind) {
            c.params.retain(|p| p.name != REPLACED);
            // Altium's files do not say which of our libraries a part is from.
            c.attrs.library = Default::default();
            if was.unique_id.is_empty() {
                c.unique_id.clear();
            }
        }
        json(&i)
    };
    let t = plain(t);
    // As written, it has the Value for a Comment too, which [`unecho`] took off `t`.
    let mine = if let sch::Kind::Component(c) = &o.kind { valued(&c.params) } else { None };
    near(&plain(o), &t) || written.iter().any(|w| {
        let mut w = (**w).clone();
        if let Some((mine, _)) = mine && echoed(&w) {
            unsay(&mut w, mine);
        }
        near(&plain(&w), &t)
    })
}

/// `t` with what is in `o` wherever Altium did not change `b`.
fn on_top(b: &Value, o: &Value, t: &Value) -> Value {
    match (b, o, t) {
        _ if near(b, t) => o.clone(),
        (Value::Object(b), Value::Object(o), Value::Object(t)) => {
            let of = |m: &serde_json::Map<String, Value>, k: &str| m.get(k).cloned().unwrap_or_default();
            let keys: BTreeSet<&String> = o.keys().chain(t.keys()).collect();
            keys.into_iter().map(|k| (k.clone(), on_top(&of(b, k), &of(o, k), &of(t, k)))).filter(|(_, v)| !v.is_null()).collect()
        }
        _ => {
            // Of a list by name, one that Altium does not have and never had is only here.
            let Some([b, o, t]) = by_name([b, o, t]) else { return t.clone() };
            let of = |v: &Named, k: &Key| v.iter().find(|x| x.0 == *k).map_or(Value::Null, |x| x.1.clone());
            let mut out: Vec<Value> = t.iter().map(|(k, t)| on_top(&of(&b, k), &of(&o, k), t)).filter(|v| !v.is_null()).collect();
            out.extend(o.iter().filter(|(k, _)| ![&b, &t].iter().any(|v| v.iter().any(|x| x.0 == *k))).map(|x| x.1.clone()));
            out.into()
        }
    }
}

/// `b` with what `o` and `t` both have now, the same way: that is no change of one of them only.
fn agreed(b: &Value, o: &Value, t: &Value) -> Value {
    if near(o, t) {
        return o.clone();
    }
    if let (Value::Object(m), Value::Object(_), Value::Object(_)) = (b, o, t) {
        let keys: BTreeSet<&String> = m.keys().chain(o.as_object().into_iter().chain(t.as_object()).flat_map(|m| m.keys())).collect();
        return keys.into_iter().map(|k| (k.clone(), agreed(&b[k], &o[k], &t[k]))).filter(|(_, v)| !v.is_null()).collect();
    }
    let Some([was, o, t]) = by_name([b, o, t]) else { return b.clone() };
    let of = |v: &Named, k: &Key| v.iter().find(|x| x.0 == *k).map_or(Value::Null, |x| x.1.clone());
    let new = o.iter().filter(|x| !was.iter().any(|b| b.0 == x.0));
    was.iter().chain(new).map(|(k, _)| agreed(&of(&was, k), &of(&o, k), &of(&t, k))).filter(|v| !v.is_null()).collect()
}

/// Altium has one comment for a part: one with a Value and no Comment of its own is written with
/// the value as its comment, and comes back with that, as `=Value` on a sheet. Where it does,
/// `base` and `theirs` get what `ours` has, as nobody made that change. A board file holds no
/// Value, so what was written there is returned for each part whose Value is another one now, for
/// [`written_values`].
pub(crate) fn unecho(ours: &Project, base: &mut Project, theirs: &mut Project) -> Vec<(Id, String)> {
    let mut since = vec![];
    for b in &mut base.boards {
        let Some(o) = ours.boards.iter().find(|x| x.id == b.id) else { continue };
        let mut there = theirs.boards.iter_mut().find(|x| x.id == b.id);
        for k in 0..b.components.len() {
            let id = b.components[k].id;
            let Some((mine, value)) = o.components.iter().find(|c| c.id == id).and_then(|c| valued(&c.params)) else { continue };
            let Some(was) = param(&b.components[k].params, "Comment").filter(|v| !v.is_empty()).map(str::to_string) else { continue };
            set_comment(&mut b.components[k].params, mine);
            if let Some(t) = there.as_mut() && let Some(j) = t.components.iter().position(|c| c.id == id && param(&c.params, "Comment") == Some(&was)) {
                set_comment(&mut t.components[j].params, mine);
            }
            if was != value {
                since.push((id, was));
            }
        }
    }
    for s in &mut base.sheets {
        let Some(o) = ours.sheets.iter().find(|x| x.id == s.id) else { continue };
        let mut there = theirs.sheets.iter_mut().find(|x| x.id == s.id);
        for k in 0..s.items.len() {
            let id = s.items[k].id;
            let mine = o.items.iter().find(|i| i.id == id).and_then(|i| if let sch::Kind::Component(c) = &i.kind { valued(&c.params) } else { None });
            let Some((mine, _)) = mine else { continue };
            if !echoed(&s.items[k]) {
                continue;
            }
            unsay(&mut s.items[k], mine);
            if let Some(t) = there.as_mut() && let Some(j) = t.items.iter().position(|i| i.id == id && echoed(i)) {
                unsay(&mut t.items[j], mine);
            }
        }
    }
    since
}

/// Whether the Comment of a part on a sheet is its Value, as one with none is written.
fn echoed(i: &sch::Item) -> bool {
    matches!(&i.kind, sch::Kind::Component(c) if param(&c.params, "Comment") == Some("=Value"))
}

/// [`set_comment`] for a part on a sheet.
fn unsay(i: &mut sch::Item, mine: Option<&str>) {
    if let sch::Kind::Component(c) = &mut i.kind {
        set_comment(&mut c.params, mine);
    }
}

/// A part with a Value and no Comment of its own: its blank Comment if it has one, and the value.
fn valued(params: &[Param]) -> Option<(Option<&str>, &str)> {
    let comment = param(params, "Comment");
    let value = param(params, "Value").filter(|v| !v.is_empty() && comment.is_none_or(str::is_empty))?;
    Some((comment, value))
}

/// Takes the Comment out of `params`, or leaves it blank as `mine` is.
fn set_comment(params: &mut Vec<Param>, mine: Option<&str>) {
    match params.iter().position(|p| p.name.eq_ignore_ascii_case("Comment")) {
        Some(k) if mine.is_some() => params[k].value.clear(),
        Some(k) => drop(params.remove(k)),
        None => {}
    }
}

/// Gives the parts of `quiet` the value they had when [`unecho`] saw them written, so that a
/// value changed here since is a change made here.
pub(crate) fn written_values(quiet: &mut Project, since: &[(Id, String)]) {
    for b in &mut quiet.boards {
        for (id, value) in since {
            if let Some(k) = b.components.iter().position(|c| c.id == *id)
                && let Some(p) = b.components[k].params.iter_mut().find(|p| p.name.eq_ignore_ascii_case("Value"))
            {
                p.value.clone_from(value);
            }
        }
    }
}

/// The texts of a part that says nothing of where they are stand around what is seen of it, so a
/// pin that was hidden when it was sent has moved them. Where they are now for `ours` is where they
/// were in `base` then, and in `theirs` if nobody moved them there.
fn usual_places<'a>(base: &mut [Shared<sch::Item>], ours: &[Shared<sch::Item>], theirs: &mut [Shared<sch::Item>], written: impl Fn() -> &'a [Shared<sch::Item>]) {
    fn shown(i: &mut sch::Item) -> Option<&mut Vec<ParamText>> {
        if let sch::Kind::Component(c) = &mut i.kind { c.shown.as_mut() } else { None }
    }
    let of = |v: &[Shared<sch::Item>]| -> HashMap<Id, usize> { v.iter().enumerate().map(|(k, i)| (i.id, k)).collect() };
    let (here, there) = (of(ours), of(theirs));
    // What was written has ids of its own.
    let one = |c: &sch::Component| (c.designator.clone(), c.part, c.placement.at);
    for b in base.iter_mut() {
        let Some(o) = here.get(&b.id).map(|k| &ours[*k]).filter(|o| *o != b) else { continue };
        let (sch::Kind::Component(oc), sch::Kind::Component(bc)) = (&o.kind, &b.kind) else { continue };
        let hidden = |c: &sch::Component| c.symbol.pins.iter().filter(|p| p.hidden).map(|p| p.number.clone()).collect::<BTreeSet<_>>();
        let t = there.get(&b.id).copied();
        let same_pins = hidden(oc) == hidden(bc) && t.is_none_or(|k| matches!(&theirs[k].kind, sch::Kind::Component(tc) if hidden(tc) == hidden(oc)));
        let (None, Some(was), false) = (&oc.shown, bc.shown.clone(), same_pins) else { continue };
        let Some(mut now) = written().iter().find(|w| matches!(&w.kind, sch::Kind::Component(w) if one(w) == one(oc))).map(|w| (**w).clone()) else { continue };
        let Some(now) = shown(&mut now) else { continue };
        let names = |l: &[ParamText]| l.iter().map(|x| (x.name.clone(), x.show_name, x.size)).collect::<Vec<_>>();
        if names(now) != names(&was) {
            continue;
        }
        for i in [Some(&mut *b), t.map(|k| &mut theirs[k])].into_iter().flatten() {
            if let Some(l) = shown(i).filter(|l| **l == was) {
                l.clone_from(now);
            }
        }
    }
}

/// Where both changed an object of `base`, or both have a new one, and it is the same: `theirs`
/// gets ours. One that only the trip through the files changed there gets the one of `base`, and
/// one that only the trip changed here is as if it was not changed here: Altium's change goes on
/// top of ours. The ids of new ones that are not the same go to `differ`. `same` compares two from
/// Altium's files, `twin` one of ours with one from there.
fn objects<T: Clone + PartialEq + Serialize + DeserializeOwned>(base: &mut [Shared<T>], ours: &[Shared<T>], theirs: &mut [Shared<T>], id: impl Fn(&T) -> Id, same: impl Fn(&T, &T) -> bool, twin: impl Fn(&T, &T) -> bool, differ: &mut Vec<Id>) {
    let at: HashMap<Id, usize> = base.iter().enumerate().map(|(k, x)| (id(x), k)).collect();
    let ours: HashMap<Id, Shared<T>> = ours.iter().map(|x| (id(x), x.clone())).collect();
    for t in theirs {
        let i = id(t);
        let b = at.get(&i).map(|k| &mut base[*k]);
        let Some(o) = ours.get(&i).filter(|o| *o != t && b.as_ref().is_none_or(|b| *b != *o && *b != t)) else { continue };
        // Both can have a part of their changes the same.
        let part = |b: &Shared<T>| serde_json::from_value::<T>(agreed(&json(&**b), &json(&**o), &json(&**t))).ok().filter(|n| *n != **b);
        let b = match b {
            Some(b) if !twin(o, t) && !same(b, t) && !twin(o, b) => {
                if let Some(n) = part(b) {
                    *b = n.into();
                }
                Some(b)
            }
            b => b,
        };
        match b {
            _ if twin(o, t) => *t = o.clone(),
            Some(b) if same(b, t) => *t = b.clone(),
            Some(b) if twin(o, b) => {
                if let Ok(v) = serde_json::from_value::<T>(on_top(&json(&**b), &json(&**o), &json(&**t))) {
                    (*b, *t) = (o.clone(), v.into());
                }
            }
            Some(_) => {}
            None => differ.push(i),
        }
    }
}

/// As [`objects`], for the settings of a sheet or board: field by field, and in a list of named
/// things (rules, classes, pairs) name by name. Gives those of the base and of `theirs`.
fn settings<T: Serialize + DeserializeOwned>(base: T, ours: &T, theirs: T) -> (T, T) {
    let (mut b, mut o, mut t) = (json(&base), json(ours), json(&theirs));
    // When both changed it, and it is the same or only the trip changed it on one side.
    fn settle(b: Option<&mut Value>, o: &Value, t: &mut Value) -> bool {
        match b {
            Some(b) if *b == *o || *b == *t || *o == *t => return false,
            _ if near(o, t) => *t = o.clone(),
            Some(b) if near(b, t) => *t = b.clone(),
            Some(b) if near(b, o) => *b = o.clone(),
            _ => return false,
        }
        true
    }
    fn named<'a>(v: &'a mut Value, n: &Value) -> Option<&'a mut Value> {
        v.as_array_mut()?.iter_mut().find(|x| x["name"] == *n && n.is_string())
    }
    for (k, t) in t.as_object_mut().into_iter().flatten() {
        let Some(o) = o.get_mut(k) else { continue };
        let mut b = b.get_mut(k);
        if settle(b.as_deref_mut(), o, t) {
            continue;
        }
        for t in t.as_array_mut().into_iter().flatten() {
            let name = t["name"].clone();
            if let Some(o) = named(o, &name) {
                settle(b.as_deref_mut().and_then(|b| named(b, &name)), o, t);
            }
        }
    }
    (serde_json::from_value(b).unwrap_or(base), serde_json::from_value(t).unwrap_or(theirs))
}

/// `base` and `theirs` for putting the changes of both sides together. What was done on both, the
/// same way, is in `theirs` as it is here, and a document that is new on both has an empty one to
/// start from. With the ids of the new objects that both have and that are not the same.
pub fn settle(s: &Sides) -> (Project, Project, Vec<Id>) {
    let (mut base, theirs, differ) = settled(&s.base, &s.ours, &s.theirs, true);
    // What Altium removed was not changed here when only the trip changed it.
    for b in &mut base.sheets {
        let Some(q) = s.quiet.sheets.iter().find(|q| q.id == b.id) else { continue };
        match theirs.sheets.iter().find(|t| t.id == b.id) {
            None => *b = q.clone(),
            Some(t) if s.ours.sheets.iter().any(|o| o == b) || t == b => {}
            Some(t) => removed(&mut b.items, &q.items, &t.items, |i| i.id),
        }
    }
    for b in &mut base.boards {
        let Some(q) = s.quiet.boards.iter().find(|q| q.id == b.id) else { continue };
        match theirs.boards.iter().find(|t| t.id == b.id) {
            None => *b = q.clone(),
            Some(t) if s.ours.boards.iter().any(|o| o == b) || t == b => {}
            Some(t) => {
                removed(&mut b.items, &q.items, &t.items, |i| i.id);
                removed(&mut b.shelved, &q.shelved, &t.shelved, |i| i.id);
                removed(&mut b.components, &q.components, &t.components, |c| c.id);
            }
        }
    }
    (base, theirs, differ)
}

/// Give the parts of `p` that the last export drew what the files have of them: their symbols are
/// from the library here, and beside theirs would be an edit for good. Only what is as it was at
/// that export, and what the export could write: all else stays as it is here. Such a part that was
/// put in the place of another is one of the files' own from now on.
pub fn as_in_the_files(p: &mut Project, s: &Sides) {
    for sheet in &mut p.sheets {
        let id = sheet.id;
        let of = |p: &Project| -> HashMap<Id, sch::Component> {
            let items = p.sheets.iter().find(|x| x.id == id).into_iter().flat_map(|x| &x.items).filter(|i| s.drawn.contains_key(&i.id));
            items.filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some((i.id, c.clone())) } else { None }).collect()
        };
        let (wrote, there) = (of(&s.base), of(&s.theirs));
        for k in (0..sheet.items.len()).filter(|&k| there.contains_key(&sheet.items[k].id)).collect::<Vec<_>>() {
            let id = sheet.items[k].id;
            let (Some(h), Some(e), sch::Kind::Component(c)) = (s.drawn.get(&id), wrote.get(&id), &mut sheet.items[k].kind) else { continue };
            if let Ok(new) = serde_json::from_value::<sch::Component>(as_drawn([&json(h), &json(e), &json(c), &json(&there[&id])])) {
                *c = sch::Component { placement: c.placement, ..new };
            }
            if c.lib_ref == h.lib_ref {
                settle_in_file(&mut c.params, &h.params);
            }
        }
    }
}

/// Of one thing in a part: as it was `h`ere at the export, as that `e`xport wrote it, as it is now
/// with the changes of both sides (`m`), and as i`t` is in the files. See [`as_in_the_files`].
fn as_drawn([h, e, m, t]: [&Value; 4]) -> Value {
    if let (Value::Object(_), Value::Object(_), Value::Object(mm), Value::Object(tt)) = (h, e, m, t) {
        // The colours of the shapes go by their numbers.
        let drawn = ["shapes", "styles"].iter().all(|k| m[k] == h[k] && written(&h[k], &e[k]));
        let keys: BTreeSet<&String> = mm.keys().chain(tt.keys()).collect();
        let one = |k: &String| match k.as_str() {
            "shapes" | "styles" => if drawn { &t[k] } else { &m[k] }.clone(),
            // The unit of a pin that is in all of them, of which the part has one.
            "part" if h[k] == 0 && m[k] == 0 => t[k].clone(),
            _ => as_drawn([&h[k], &e[k], &m[k], &t[k]]),
        };
        return keys.into_iter().map(|k| (k.clone(), one(k))).filter(|(_, v)| !v.is_null()).collect();
    }
    if let Some([h, e, m, t]) = by_name([h, e, m, t]) {
        let of = |v: &Named, k: &Key| v.iter().find(|x| x.0 == *k).map_or(Value::Null, |x| x.1.clone());
        let mut out: Vec<Value> = t.iter().map(|(k, t)| as_drawn([&of(&h, k), &of(&e, k), &of(&m, k), t])).filter(|v| !v.is_null()).collect();
        out.extend(m.iter().filter(|(k, _)| !t.iter().any(|x| x.0 == *k)).map(|x| x.1.clone()));
        return out.into();
    }
    if m == h && written(h, e) { t } else { m }.clone()
}

/// Whether an export wrote `h` as it was: `e` says the same, or something where `h` left it open.
pub(crate) fn written(h: &Value, e: &Value) -> bool {
    match (h, e) {
        (Value::Null, _) => true,
        (Value::Bool(false), Value::Null) => true,
        (Value::Object(x), _) if x.values().all(|v| written(v, &Value::Null)) => true,
        (Value::Object(x), Value::Object(_)) => {
            // A box is the same from any two of its corners.
            let corners = |v: &Value, k: &str| [v["a"][k].as_i64(), v["b"][k].as_i64()];
            let same_box = ["x", "y"].iter().all(|k| {
                let [mut p, mut q] = [corners(h, k), corners(e, k)];
                p.sort();
                q.sort();
                p[0].is_some() && p.iter().zip(&q).all(|(p, q)| near(&json(p), &json(q)))
            });
            x.iter().all(|(k, h)| match k.as_str() {
                "a" | "b" if same_box => true,
                "part" if *h == 0 => true,
                // Altium has whole points only.
                "size" => h.as_f64().zip(e[k].as_f64()).is_some_and(|(h, e)| (h - e).abs() <= 127_000.0),
                _ => written(h, &e[k]),
            })
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x.iter().zip(y).all(|(h, e)| written(h, e)),
        (Value::Array(x), _) => x.is_empty(),
        _ => h.as_str() == Some("") || near(h, e),
    }
}

/// A pin by its number or another thing by its name, with how many of that were before it.
pub(crate) type Key = (String, usize);
pub(crate) type Named<'a> = Vec<(Key, &'a Value)>;

/// Lists of things with a name or number, by that. None when any of them has something else.
pub(crate) fn by_name<const N: usize>(lists: [&Value; N]) -> Option<[Named<'_>; N]> {
    let mut out = [const { vec![] }; N];
    for (v, out) in lists.iter().zip(&mut out) {
        let mut uses: HashMap<&str, usize> = HashMap::new();
        for x in v.as_array().map(|a| &a[..]).or(v.is_null().then_some(&[]))? {
            let name = x["number"].as_str().or(x["name"].as_str())?;
            let n = uses.entry(name).or_default();
            out.push(((name.to_string(), *n), x));
            *n += 1;
        }
    }
    lists.iter().any(|v| !v.is_null()).then_some(out)
}

/// Those of `base` that `theirs` does not have are as in `quiet`.
fn removed<T: Clone>(base: &mut [Shared<T>], quiet: &[Shared<T>], theirs: &[Shared<T>], id: impl Fn(&T) -> Id) {
    let there: HashSet<Id> = theirs.iter().map(|x| id(x)).collect();
    let quiet: HashMap<Id, &Shared<T>> = quiet.iter().map(|x| (id(x), x)).collect();
    for b in base.iter_mut().filter(|b| !there.contains(&id(b))) {
        if let Some(q) = quiet.get(&id(b)) {
            *b = (*q).clone();
        }
    }
}

/// `base`, from Altium's files, with what `ours` has where the two are the same but for the trip.
pub fn quiet(base: &Project, ours: &Project) -> Project {
    // Beside empty documents everything is new on both sides.
    let sheets = base.sheets.iter().map(|s| Sheet { id: s.id, ..Default::default() }.into()).collect();
    let boards = base.boards.iter().map(|b| Board { id: b.id, ..Default::default() }.into()).collect();
    let mut out = settled(&Project { sheets, boards, ..Default::default() }, ours, base, false).1;
    let gone = gone(ours);
    for b in &mut out.boards {
        let Some(o) = ours.boards.iter().find(|o| o.id == b.id) else { continue };
        for c in &mut b.components {
            if let Some(o) = o.components.iter().find(|o| o.id == c.id && o.part != c.part) && gone(&o.part) && gone(&c.part) {
                called(&mut out.variants, &c.part, &o.part);
                c.part.clone_from(&o.part);
            }
        }
    }
    out
}

/// What the variants say of the part `was` is said of `now`, which is the same part.
fn called(variants: &mut [StoredVariant], was: &str, now: &str) {
    for r in variants.iter_mut().flat_map(|v| v.not_fitted.iter_mut().chain(v.overrides.iter_mut().map(|(r, _)| r))) {
        if let PartRef::Part { part, .. } = r && part == was {
            *part = now.to_string();
        }
    }
}

/// Whether the way to a part goes through something that `p` has not on its sheets.
fn gone(p: &Project) -> impl Fn(&str) -> bool {
    let here: HashSet<u64> = p.sheets.iter().flat_map(|s| &s.items).map(|i| i.id.0).collect();
    move |part| part.split('/').filter_map(|i| i.split(':').next()?.parse().ok()).any(|i: u64| !here.contains(&i))
}

/// A board part of which one side changed parameters and the other the rest: both changes in one.
/// None when both changed one thing.
fn apart(b: &pcb::Component, o: &pcb::Component, t: &pcb::Component) -> Option<pcb::Component> {
    let rest = |c: &pcb::Component| pcb::Component { params: vec![], ..c.clone() };
    let mut out = if same_part(&rest(b), &rest(t)) {
        rest(o)
    } else if same_part(&rest(b), &rest(o)) {
        serde_json::from_value(on_top(&json(&rest(b)), &json(&rest(o)), &json(&rest(t)))).ok()?
    } else {
        return None;
    };
    out.params.extend(o.params.iter().filter(|p| p.name == REPLACED).cloned());
    let has = |c: &pcb::Component, n: &str| c.params.iter().find(|p| p.name == n).cloned();
    let mut names: Vec<&String> = vec![];
    for p in o.params.iter().chain(&t.params).filter(|p| p.name != REPLACED) {
        if names.contains(&&p.name) {
            continue;
        }
        names.push(&p.name);
        let [b, o, t] = [b, o, t].map(|c| has(c, &p.name));
        if b != o && b != t && o != t {
            return None;
        }
        out.params.extend(if b == o { t } else { o });
    }
    Some(out)
}

fn locked(i: &sch::Item) -> bool {
    matches!(&i.kind, sch::Kind::Component(c) if c.attrs.locked)
}

/// `lock`: whether a lock is the same without it, as Altium's sheets hold none.
fn settled(base: &Project, ours: &Project, theirs: &Project, lock: bool) -> (Project, Project, Vec<Id>) {
    let (mut base, mut theirs, mut differ) = (base.clone(), theirs.clone(), vec![]);
    for t in &mut theirs.sheets {
        let Some(o) = ours.sheets.iter().find(|o| o.id == t.id && *o != t) else { continue };
        let k = base.sheets.iter().position(|b| b.id == t.id).unwrap_or_else(|| {
            base.sheets.push(Sheet { items: vec![], ..(**t).clone() }.into());
            base.sheets.len() - 1
        });
        let b = &base.sheets[k];
        if b == o || b == t {
            continue;
        }
        let head = |s: &Sheet| Sheet { items: vec![], ..s.clone() };
        let mut items = t.items.clone();
        let plain = |i: &sch::Item| json(&sch::Item { origin: None, ..i.clone() });
        let written = std::cell::OnceCell::new();
        let written = || &written.get_or_init(|| there_and_back(ours, o).map_or(vec![], |s| s.items))[..];
        let mut was = b.items.clone();
        usual_places(&mut was, &o.items, &mut items, written);
        objects(&mut was, &o.items, &mut items, |i| i.id, |x, y| near(&plain(x), &plain(y)), |o, t| (lock || locked(o) == locked(t)) && same_item(o, t, written()), &mut differ);
        let (b, new) = settings(head(b), &head(o), head(t));
        *t = Sheet { items, ..new }.into();
        base.sheets[k] = Sheet { items: was, ..b }.into();
    }
    let gone = gone(ours);
    for t in &mut theirs.boards {
        let Some(o) = ours.boards.iter().find(|o| o.id == t.id && *o != t) else { continue };
        let k = base.boards.iter().position(|b| b.id == t.id).unwrap_or_else(|| {
            base.boards.push(Board { items: vec![], shelved: vec![], components: vec![], ..(**t).clone() }.into());
            base.boards.len() - 1
        });
        let b = &base.boards[k];
        if b == o || b == t {
            continue;
        }
        // All three with one list of nets: a net that `theirs` does not have is still the same one in
        // the other two.
        let (mut names, mut nets) = (b.nets.clone(), t.nets.clone());
        let half = half_covered(o);
        let (mut b, mut o) = ((**b).clone(), (**o).clone());
        one_list(&mut b, &mut nets);
        one_list(&mut o, &mut nets);
        let head = |b: &Board| Board { items: vec![], shelved: vec![], components: vec![], ..b.clone() };
        let same = |x: &pcb::Item, y: &pcb::Item| near(&json(&bare(x)), &json(&bare(y)));
        let (mut items, mut shelved, mut components) = (t.items.clone(), t.shelved.clone(), t.components.clone());
        let twin = |x: &pcb::Item, y: &pcb::Item| same(x, y) || half.get(&x.id).is_some_and(|h| same(&pcb::Item { net: x.net, ..h.clone() }, y));
        objects(&mut b.items, &o.items, &mut items, |i| i.id, same, twin, &mut differ);
        objects(&mut b.shelved, &o.shelved, &mut shelved, |i| i.id, same, same, &mut differ);
        // The way to a part goes on being told by a sheet symbol that was deleted here, and in
        // Altium's files that has another number.
        for b in &mut b.components {
            if let Some(o) = o.components.iter().find(|o| o.id == b.id && o.part != b.part) && gone(&o.part) && gone(&b.part) {
                if let Some(t) = components.iter_mut().find(|t| t.id == b.id && t.part == b.part) {
                    called(&mut theirs.variants, &t.part, &o.part);
                    t.part.clone_from(&o.part);
                }
                called(&mut base.variants, &b.part, &o.part);
                b.part.clone_from(&o.part);
            }
        }
        objects(&mut b.components, &o.components, &mut components, |c| c.id, same_part, same_part, &mut differ);
        for t in &mut components {
            let own = o.components.iter().find(|o| o.id == t.id);
            if let (Some(o), Some(b)) = (own, b.components.iter_mut().find(|b| b.id == t.id)) && *b != *t && *b != *o && let Some(both) = apart(b, o, t) {
                (*b, *t) = (o.clone(), both.into());
            }
        }
        let (was, new) = settings(head(&b), &head(&o), head(t));
        let mut new = Board { items, shelved, components, nets: nets.clone(), ..new };
        only_used(&mut new, &t.nets.iter().map(|n| n.name.clone()).collect());
        b = Board { items: b.items, shelved: b.shelved, components: b.components, nets, ..was };
        only_used(&mut b, &names.iter().map(|n| n.name.clone()).collect());
        // The base in its own numbers again.
        one_list(&mut b, &mut names);
        b.nets = names;
        base.boards[k] = b.into();
        *t = new.into();
    }
    (base, theirs, differ)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{Item, Layer, Text, TextFont};

    #[test]
    fn a_text_on_its_baseline_is_the_same_as_one_on_the_cell_corner() {
        let font = TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
        let a = Text { layer: Layer::TopOverlay, at: pt(mm(1.0), 0), text: "NOTE".into(), height: mm(1.5), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font, text_box: None, on_baseline: false };
        let b = Text { at: coppercraft_shapes::font::altium_anchor(&a), on_baseline: true, ..a.clone() };
        let item = |text: Text| Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Text(text) };
        assert!(near(&json(&item(a)), &json(&item(b))));
    }
}
