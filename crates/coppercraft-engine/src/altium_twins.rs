//! The same thing done here and in Altium is one thing. A design goes to Altium and comes back, so
//! an object made here is in its files too, as Altium writes it: a hair off, as it counts in
//! 2.54 nm, and without what it has no place for.

use crate::altium_merge::{Nets, Obj, Sides, board_pairs, hash, match_up, sheet_pairs};
use crate::commands::add_existing::each_id;
use coppercraft_altium_import::{on_grid, writeback::there_and_back};
use coppercraft_model::expansion::Expansions;
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::sch::{self, Sheet};
use coppercraft_model::{Id, Param, Project, Shared, param};
use coppercraft_vcs::{pcb_object, sch_object};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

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

/// The same but for what a trip through Altium's files changes: lengths move by a nanometre or two,
/// also a coordinate at 0 when its part is turned, where any other small number is a count or a
/// flag; and text in the plain stroke font comes back in it with Altium's spacing.
fn near(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).all(|k| {
            let (v, w) = (x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null));
            let same = match k.as_str() {
                "id" | "net" | "model" => v == w,
                "x" | "y" => near(v, w) || v.as_i64().zip(w.as_i64()).is_some_and(|(v, w)| v.abs_diff(w) <= 3),
                _ => near(v, w),
            };
            same || k == "font" && [v, w].iter().all(|f| f.is_null() || f["kind"] == "stroke_altium")
        }),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| near(v, w)),
        (Value::Number(v), Value::Number(w)) => match (v.as_i64(), w.as_i64()) {
            (Some(v), Some(w)) => v == w || v.abs().min(w.abs()) > 1000 && v.abs_diff(w) <= 3,
            _ => v.as_f64().zip(w.as_f64()).is_some_and(|(v, w)| (v - w).abs() < 1e-3),
        },
        _ => a == b,
    }
}

fn json(v: &impl Serialize) -> Value {
    serde_json::to_value(v).unwrap_or_default()
}

/// Without where it was read from, for a pour without its fill, which Altium works out itself (and
/// for one of no net that keeps its copper, without the setting for islands, which says nothing), and
/// for a covered via without its mask expansion: it has no opening, and Altium's files give it one.
fn bare(i: &pcb::Item) -> pcb::Item {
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
/// height, which is 0 for a part that has none here.
fn same_part(a: &pcb::Component, b: &pcb::Component) -> bool {
    let height = |p: &Param| p.name == pcb::COMPONENT_HEIGHT;
    let no_params = b.params.iter().all(height);
    let no_height = !a.params.iter().any(height) && param(&b.params, pcb::COMPONENT_HEIGHT) == Some("0mil");
    let plain = |c: &pcb::Component| {
        let mut c = pcb::Component { origin: None, part: if a.part.is_empty() || b.part.is_empty() { String::new() } else { c.part.clone() }, ..c.clone() };
        c.params.retain(|p| if height(p) { !no_height } else { !no_params });
        // Altium has no order for them.
        c.params.sort_by(|a, b| a.name.cmp(&b.name));
        // A part made here gets its unique id when it is written.
        if a.unique_id.is_empty() || b.unique_id.is_empty() {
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
fn same_item(o: &sch::Item, t: &sch::Item, written: &[Shared<sch::Item>]) -> bool {
    let plain = |i: &sch::Item| {
        let mut i = sch::Item { id: Id(0), origin: None, ..i.clone() };
        if let (sch::Kind::Component(c), sch::Kind::Component(was)) = (&mut i.kind, &o.kind) && was.unique_id.is_empty() {
            c.unique_id.clear();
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
            let keys: std::collections::BTreeSet<&String> = o.keys().chain(t.keys()).collect();
            keys.into_iter().map(|k| (k.clone(), on_top(&of(b, k), &of(o, k), &of(t, k)))).filter(|(_, v)| !v.is_null()).collect()
        }
        _ => t.clone(),
    }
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
            if let Some(t) = there.as_mut()
                && let Some(j) = t.components.iter().position(|c| {
                    c.id == id && {
                        let now = param(&c.params, "Comment").filter(|v| !v.is_empty());
                        now.is_some_and(|v| v == was.as_str() || param(&c.params, "Value") == Some(v))
                    }
                })
            {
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
/// things (rules, classes, pairs) name by name.
fn settings<T: Serialize + DeserializeOwned>(base: &T, ours: &T, theirs: T) -> T {
    let (b, o, mut t) = (json(base), json(ours), json(&theirs));
    // What stands for `t` when both changed it, and it is the same or only the trip changed it.
    let settled = |b: Option<&Value>, o: &Value, t: &Value| {
        let both = b != Some(o) && b != Some(t) && o != t;
        if both && near(o, t) { Some(o.clone()) } else { b.filter(|b| both && near(b, t)).cloned() }
    };
    let named = |v: &Value, n: &Value| v.as_array()?.iter().find(|x| x["name"] == *n && n.is_string()).cloned();
    for (k, t) in t.as_object_mut().into_iter().flatten() {
        let Some(o) = o.get(k) else { continue };
        if let Some(v) = settled(b.get(k), o, t) {
            *t = v;
        } else if let Some(v) = t.as_array_mut() {
            for t in v {
                let old = b.get(k).and_then(|b| named(b, &t["name"]));
                if let Some(v) = named(o, &t["name"]).and_then(|o| settled(old.as_ref(), &o, t)) {
                    *t = v;
                }
            }
        }
    }
    serde_json::from_value(t).unwrap_or(theirs)
}

/// `base` and `theirs` for putting the changes of both sides together. What was done on both, the
/// same way, is in `theirs` as it is here, and a document that is new on both has an empty one to
/// start from. With the ids of the new objects that both have and that are not the same.
pub fn settle(s: &Sides) -> (Project, Project, Vec<Id>) {
    let (mut base, theirs, differ) = settled(&s.base, &s.ours, &s.theirs);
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
    settled(&Project { sheets, boards, ..Default::default() }, ours, base).1
}

fn settled(base: &Project, ours: &Project, theirs: &Project) -> (Project, Project, Vec<Id>) {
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
        objects(&mut was, &o.items, &mut items, |i| i.id, |x, y| near(&plain(x), &plain(y)), |o, t| same_item(o, t, written()), &mut differ);
        *t = Sheet { items, ..settings(&head(b), &head(o), head(t)) }.into();
        base.sheets[k] = Sheet { items: was, ..(**b).clone() }.into();
    }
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
        // With the nets numbered as in `theirs`. One it does not have gets a number of its own.
        let as_theirs = |b: &Board, own: u32| {
            let to: Vec<NetId> = b.nets.iter().zip(own..).map(|(n, k)| t.net(&n.name).unwrap_or(NetId(k))).collect();
            let mut b = b.clone();
            b.each_net(|n| *n = n.and_then(|n| to.get(n.0 as usize).copied()));
            b
        };
        let names = b.nets.clone();
        let half = half_covered(o);
        let (mut b, o) = (as_theirs(b, 1 << 30), as_theirs(o, 1 << 31));
        let head = |b: &Board| Board { items: vec![], shelved: vec![], components: vec![], ..b.clone() };
        let same = |x: &pcb::Item, y: &pcb::Item| near(&json(&bare(x)), &json(&bare(y)));
        let (mut items, mut shelved, mut components) = (t.items.clone(), t.shelved.clone(), t.components.clone());
        let twin = |x: &pcb::Item, y: &pcb::Item| same(x, y) || half.get(&x.id).is_some_and(|h| same(&pcb::Item { net: x.net, ..h.clone() }, y));
        objects(&mut b.items, &o.items, &mut items, |i| i.id, same, twin, &mut differ);
        objects(&mut b.shelved, &o.shelved, &mut shelved, |i| i.id, same, same, &mut differ);
        objects(&mut b.components, &o.components, &mut components, |c| c.id, same_part, same_part, &mut differ);
        let new = Board { items, shelved, components, nets: t.nets.clone(), ..settings(&head(&b), &head(&o), head(t)) };
        // The base in its own numbers again.
        let own: HashMap<NetId, NetId> = (0..names.len() as u32).rev().zip(names.iter().rev()).map(|(k, n)| (t.net(&n.name).unwrap_or(NetId((1 << 30) + k)), NetId(k))).collect();
        b.each_net(|n| *n = n.and_then(|n| own.get(&n).copied()));
        base.boards[k] = b.into();
        *t = new.into();
    }
    (base, theirs, differ)
}
