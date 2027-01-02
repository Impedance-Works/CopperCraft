//! The last look at a reload that keeps the changes made here: nothing here is gone, back or
//! otherwise than it was, unless Altium's files changed it.

use crate::altium_merge::{Sides, hash, object_words, variant_says};
use crate::altium_twins::{bare, by_name, json, near, written};
use coppercraft_model::pcb::{self, Board};
use coppercraft_model::sch::{self, Sheet};
use coppercraft_model::tuning::Tuning;
use coppercraft_model::{Id, Project};
use coppercraft_vcs::one_net_name_each;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// One thing of a design that can be lost on its own.
enum Thing<'a> {
    Sheet(&'a Sheet),
    Item(&'a sch::Item),
    Board(&'a Board),
    Part(&'a Board, &'a pcb::Component),
    Object(&'a Board, &'a pcb::Item),
}

/// Every thing of a design, by its document and id. In a board's own part of the map the objects of
/// a footprint are apart from the others, as an older design can have an id in both.
type Things<'a> = BTreeMap<(Id, Id, Id), Thing<'a>>;

fn things(p: &Project) -> Things<'_> {
    let mut out = Things::new();
    let none = Id(0);
    for s in &p.sheets {
        out.insert((s.id, none, none), Thing::Sheet(s));
        out.extend(s.items.iter().map(|i| ((s.id, none, i.id), Thing::Item(i))));
    }
    for b in &p.boards {
        out.insert((b.id, none, none), Thing::Board(b));
        out.extend(b.items.iter().chain(&b.shelved).map(|i| ((b.id, none, i.id), Thing::Object(b, i))));
        for c in &b.components {
            out.insert((b.id, c.id, none), Thing::Part(b, c));
            out.extend(c.footprint.items.iter().map(|i| ((b.id, c.id, i.id), Thing::Object(b, i))));
        }
    }
    out
}

impl Thing<'_> {
    fn is(&self, other: &Thing) -> bool {
        match (self, other) {
            (Thing::Item(a), Thing::Item(b)) => a == b,
            (Thing::Part(_, a), Thing::Part(_, b)) => a == b,
            (Thing::Object(x, a), Thing::Object(y, b)) => a == b && x.nets == y.nets,
            _ => false,
        }
    }

    /// What there is to compare: without what is another thing's, and what Altium's files or the
    /// importer say of the thing and not somebody who edits it.
    fn json(&self) -> Value {
        let without = |mut v: Value, keys: &[&str]| {
            if let Some(m) = v.as_object_mut() {
                m.retain(|k, _| !keys.contains(&k.as_str()));
            }
            v
        };
        match self {
            Thing::Sheet(s) => without(json(&Sheet { items: vec![], ..(*s).clone() }), &["id", "imported", "file"]),
            Thing::Item(i) => {
                let mut i = (*i).clone();
                if let sch::Kind::Component(c) = &mut i.kind {
                    c.params.retain(|p| p.name != crate::commands::replace::REPLACED);
                }
                without(json(&i), &["id", "origin"])
            }
            Thing::Board(b) => {
                let mut v = without(json(&Board { items: vec![], shelved: vec![], components: vec![], nets: vec![], tunings: b.tunings.iter().map(|t| Tuning { origin: None, ..t.clone() }).collect(), ..(*b).clone() }), &["id", "imported", "file", "nets", "own_settings", "not_held", "layer_pairs"]);
                // A rule is a list of KEY=VALUE: by its name, as one side can have another one.
                let named = |r: &coppercraft_model::rules::Rule| {
                    let keys = r.props().iter().map(|(k, v)| (k.clone(), json(v)));
                    keys.chain([("name".to_string(), json(&r.name()))]).collect::<Value>()
                };
                v["rules"] = b.rules.iter().map(named).collect();
                v
            }
            Thing::Part(_, c) => {
                let mut c = (*c).clone();
                c.footprint.items.clear();
                c.footprint.bodies.iter_mut().for_each(|b| b.origin = None);
                without(json(&c), &["id", "origin"])
            }
            Thing::Object(b, i) => {
                let mut i = bare(i);
                let mut nets = vec![];
                i.each_net(|n| nets.push(n.take().and_then(|n| b.net_name(n)).map(str::to_string)));
                let mut v = without(json(&i), &["id", "origin"]);
                v["net"] = json(&nets);
                v
            }
        }
    }

    fn name(&self, p: &Project, id: Id) -> String {
        match self {
            Thing::Sheet(s) => format!("sheet {}", s.name),
            Thing::Board(b) => format!("board {}", b.name),
            Thing::Item(i) => match &i.kind {
                sch::Kind::Component(c) => c.designator.clone(),
                _ => object_words(p, id),
            },
            Thing::Part(b, c) => format!("{} on board {}", c.designator, b.name),
            Thing::Object(b, i) => {
                let part = b.components.iter().find(|c| c.footprint.items.iter().any(|x| std::ptr::eq(x, *i)));
                let what = coppercraft_vcs::pcb_object(&i.kind);
                part.map_or_else(|| object_words(p, id), |c| format!("a {what} of {} on board {}", c.designator, b.name))
            }
        }
    }
}

/// The first thing in which `r`, the result, is not as it was `o`urs, though it is the same in the
/// `b`ase and in `t`heirs. `h` is a part as the last export drew it, which the files spell out.
fn otherwise([b, o, r, t]: [&Value; 4], h: Option<&Value>) -> Option<String> {
    if near(o, r) || near(r, t) && (!near(b, t) || h.is_some_and(|h| near(o, h) && written(o, b))) {
        return None;
    }
    let inner = |k: &str, of: [&Value; 4], h: Option<&Value>| otherwise(of, h).map(|w| if w.is_empty() || k.is_empty() { format!("{k}{w}") } else { format!("{k}.{w}") });
    // One with nothing set in it is left out.
    if [o, r].iter().all(|v| v.is_object() || v.is_null()) {
        let keys: BTreeSet<&String> = [o, r].into_iter().filter_map(Value::as_object).flat_map(|m| m.keys()).collect();
        // The unit of a pin that is in all of them, of which the part has one.
        let of_all = |k: &str| k == "part" && o[k] == 0 && h.is_some() && r[k] == t[k];
        return keys.into_iter().filter(|k| !of_all(k)).find_map(|k| inner(k, [&b[k], &o[k], &r[k], &t[k]], h.map(|h| &h[k])));
    }
    let null = Value::Null;
    if let Some(lists) = by_name([b, o, r, t, h.unwrap_or(&null)]) {
        let keys: BTreeSet<_> = lists[1].iter().chain(&lists[2]).map(|x| x.0.clone()).collect();
        return keys.into_iter().find_map(|k| {
            let [b, o, r, t, own] = lists.each_ref().map(|v| v.iter().find(|x| x.0 == k).map_or(&null, |x| x.1));
            inner(&k.0, [b, o, r, t], h.map(|_| own))
        });
    }
    if let (Value::Array(x), Value::Array(y)) = (o, r) && x.len() == y.len() && [b, t].iter().all(|v| v.as_array().is_some_and(|v| v.len() == x.len())) {
        return (0..x.len()).find_map(|k| inner("", [&b[k], &o[k], &r[k], &t[k]], h.map(|h| &h[k])));
    }
    Some(String::new())
}

/// The face a text of sheet `id` that names none is written in; nothing for a board.
fn system_face(p: &Project, id: Id) -> Value {
    let Some(s) = p.sheets.iter().find(|s| s.id == id) else { return Value::Null };
    match &s.system_font.face {
        face @ coppercraft_model::pcb::TextFont::TrueType { .. } => json(face),
        _ => serde_json::json!({ "kind": "true_type", "family": "Times New Roman" }),
    }
}

/// The first thing in which `r`, the result, is not as it is in `t`heirs, though it was changed
/// there from the `b`ase. `h` is a part as the last export drew it: that is not Altium's change.
fn dropped([b, t, r]: [&Value; 3], h: Option<&Value>, system: &Value) -> Option<String> {
    if near(b, t) || near(t, r) || h.is_some_and(|h| near(t, h)) {
        return None;
    }
    let inner = |k: &str, of: [&Value; 3], h: Option<&Value>| dropped(of, h, system).map(|w| if w.is_empty() || k.is_empty() { format!("{k}{w}") } else { format!("{k}.{w}") });
    if [t, r].iter().all(|v| v.is_object() || v.is_null()) {
        let keys: BTreeSet<&String> = [b, t, r].into_iter().filter_map(Value::as_object).flat_map(|m| m.keys()).collect();
        // Altium has whole points only, so its files have this for the size it is here.
        // A text that names no font is written in the sheet's system face.
        let default_font = |k: &str| matches!(k, "font" | "name_font" | "number_font") && r[k].is_null() && t[k] == *system;
        let rounded = |k: &str| k == "size" && written(&serde_json::json!({ k: r[k] }), &serde_json::json!({ k: t[k] })) || default_font(k);
        return keys.into_iter().filter(|k| !rounded(k)).find_map(|k| inner(k, [&b[k], &t[k], &r[k]], h.map(|h| &h[k])));
    }
    let null = Value::Null;
    if let Some(lists) = by_name([b, t, r, h.unwrap_or(&null)]) {
        let keys: BTreeSet<_> = lists[..3].iter().flatten().map(|x| x.0.clone()).collect();
        return keys.into_iter().find_map(|k| {
            let [b, t, r, own] = lists.each_ref().map(|v| v.iter().find(|x| x.0 == k).map_or(&null, |x| x.1));
            inner(&k.0, [b, t, r], h.map(|_| own))
        });
    }
    if let (Value::Array(x), Value::Array(y)) = (t, r) && x.len() == y.len() && b.as_array().is_some_and(|v| v.len() == x.len()) {
        return (0..x.len()).find_map(|k| inner("", [&b[k], &t[k], &r[k]], h.map(|h| &h[k])));
    }
    Some(String::new())
}

/// The things of each document of `p`: a hash of each, whatever its ids, with how many of it there are.
pub(crate) fn marks(p: &Project) -> HashMap<Id, HashMap<u64, usize>> {
    let mut out: HashMap<Id, HashMap<u64, usize>> = HashMap::new();
    for (k, t) in things(p).iter().filter(|(_, t)| !matches!(t, Thing::Sheet(_) | Thing::Board(_))) {
        let mut v = t.json();
        if let Thing::Part(..) = t {
            v["part"] = Value::Null;
            v["footprint"]["bodies"] = Value::Null;
        }
        *out.entry(k.0).or_default().entry(hash(&v)).or_default() += 1;
    }
    out
}

/// The designs with each net under the one name it has when both sides are put together: the base,
/// what `quiet` is, ours and theirs. See [`one_net_name_each`].
fn one_name_a_net([b, q, o, t]: [&Project; 4]) -> [Project; 4] {
    let mut all = [b, q, o, t].map(Project::clone);
    for was in &b.boards {
        let at = [b, q, o, t].map(|p| p.boards.iter().position(|x| x.id == was.id));
        let [Some(kb), kq, Some(ko), Some(kt)] = at else { continue };
        let (mut nb, mut no, mut nt) = ((**was).clone(), (*o.boards[ko]).clone(), (*t.boards[kt]).clone());
        if nb.nets == no.nets && nb.nets == nt.nets {
            continue;
        }
        one_net_name_each([&mut nb, &mut no, &mut nt], None);
        if let Some(kq) = kq {
            let mut nq = (*q.boards[kq]).clone();
            for n in &mut nq.nets {
                if let Some(k) = was.net(&n.name) {
                    n.name.clone_from(&nb.nets[k.0 as usize].name);
                }
            }
            all[1].boards[kq] = nq.into();
        }
        (all[0].boards[kb], all[2].boards[ko], all[3].boards[kt]) = (nb.into(), no.into(), nt.into());
    }
    all
}

/// The nets that one side deleted while the other put something on them, each as a clash. What was
/// on such a net before is on none, or on another, as that side has it.
pub(crate) fn deleted_nets([b, o, t]: [&Project; 3]) -> Vec<String> {
    let [b, _, o, t] = one_name_a_net([b, b, o, t]);
    let mut out = vec![];
    for was in &b.boards {
        let of = |p: &Project| p.boards.iter().find(|x| x.id == was.id).cloned();
        let (Some(o), Some(t)) = (of(&o), of(&t)) else { continue };
        let on = |b: &Board| -> HashMap<(Id, Id), BTreeSet<String>> {
            let one = |of: Id, i: &pcb::Item| {
                let (mut i, mut nets) = (i.clone(), BTreeSet::new());
                i.each_net(|n| nets.extend(n.and_then(|n| b.net_name(n)).map(str::to_string)));
                ((of, i.id), nets)
            };
            let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| one(c.id, i)));
            b.items.iter().chain(&b.shelved).map(|i| one(Id(0), i)).chain(parts).collect()
        };
        let before = on(was);
        for (gone, used, [where_gone, where_used]) in [(&o, &t, ["here", "in Altium"]), (&t, &o, ["in Altium", "here"])] {
            let lost: BTreeSet<&str> = was.nets.iter().map(|n| n.name.as_str()).filter(|n| gone.net(n).is_none()).collect();
            if lost.is_empty() {
                continue;
            }
            let new = on(used).into_iter().flat_map(|(k, nets)| nets.into_iter().filter(|n| before.get(&k).is_none_or(|b| !b.contains(n))).collect::<Vec<_>>());
            let new: BTreeSet<String> = new.filter(|n| lost.contains(n.as_str())).collect();
            out.extend(new.into_iter().map(|n| format!("net {n} of board {} was deleted {where_gone} and something was put on it {where_used}", was.name)));
        }
    }
    out
}

/// Why `new`, both sides put together, cannot stand: what it lost, brought back or changed that
/// Altium's files did not.
pub fn check(s: &Sides, new: &Project) -> Result<(), String> {
    let named = one_name_a_net([&s.base, &s.quiet, &s.ours, &s.theirs]);
    let [base, quiet, ours, theirs] = named.each_ref().map(things);
    let now = things(new);
    let mut wrong = vec![];
    // A variant can say nothing of a part that is gone now, so that is no change of it.
    let lists = |p: &Project| {
        let of = |what: &str, name: &str, v: Value| (format!("{what} {name}"), v);
        let params = p.params.iter().map(|x| of("project parameter", &x.name, json(&x.value)));
        params.rev().chain(p.variants.iter().rev().map(|x| of("variant", &x.name, json(&variant_says(x, &[p, new]))))).collect::<BTreeMap<_, _>>()
    };
    let [b, o, t, r] = [&s.base, &s.ours, &s.theirs, new].map(lists);
    for k in b.keys().chain(o.keys()).chain(t.keys()).collect::<BTreeSet<_>>() {
        let [b, o, t, r] = [&b, &o, &t, &r].map(|m| m.get(k));
        if r != o && r != t || o != t && (r == o && b == o || r == t && b == t) {
            wrong.push(format!("{k} (a change of it would be lost)"));
        }
    }
    for (k, o) in &ours {
        let id = if k.2 != Id(0) { k.2 } else { k.1 };
        let (b, t) = (base.get(k), theirs.get(k));
        let Some(r) = now.get(k) else {
            // With its document or its part it is gone too, which is said once.
            let with = [(k.0, Id(0), Id(0)), (k.0, k.1, Id(0))];
            if with.iter().any(|w| w != k && !now.contains_key(w)) {
                continue;
            }
            if b.is_none() || t.is_some() {
                wrong.push(format!("{} (it would be gone)", o.name(&s.ours, id)));
            } else if quiet.get(k).is_some_and(|q| !near(&q.json(), &o.json())) {
                wrong.push(format!("{} (changed here, it would be gone)", o.name(&s.ours, id)));
            }
            continue;
        };
        if o.is(r) {
            continue;
        }
        let of = |x: Option<&Thing>| x.map_or(Value::Null, Thing::json);
        let h = s.drawn.get(&id).map(|c| serde_json::json!({ "kind": json(c) }));
        if let Some(what) = otherwise([&of(b), &o.json(), &r.json(), &of(t)], h.as_ref()) {
            let what = if what.is_empty() { "it".into() } else { format!("its {what}") };
            wrong.push(format!("{} ({what} would change)", o.name(&s.ours, id)));
        }
    }
    for (k, r) in now.iter().filter(|(k, _)| !ours.contains_key(*k)) {
        let id = if k.2 != Id(0) { k.2 } else { k.1 };
        let whole = k.1 == Id(0) || k.2 == Id(0) || ours.contains_key(&(k.0, k.1, Id(0)));
        if whole && (base.contains_key(k) || !theirs.contains_key(k)) {
            wrong.push(format!("{} (deleted here, it would be back)", r.name(new, id)));
        }
    }
    for (k, t) in theirs.iter().filter(|(k, _)| ![&base, &ours, &now].iter().any(|m| m.contains_key(*k))) {
        let id = if k.2 != Id(0) { k.2 } else { k.1 };
        wrong.push(format!("{} (new in Altium, it would not be loaded)", t.name(&s.theirs, id)));
    }
    // What was changed or deleted in Altium is so here too.
    for (k, b) in &base {
        let id = if k.2 != Id(0) { k.2 } else { k.1 };
        match (theirs.get(k), now.get(k)) {
            (Some(t), Some(r)) if !b.is(t) && !t.is(r) => {
                // A PcbDoc holds no other parameters of a part than these.
                let held = |x: &Thing| {
                    let mut v = x.json();
                    if let (Thing::Part(..), Some(all)) = (x, v["params"].as_array_mut()) {
                        all.retain(|p| p["name"] == "Comment" || p["name"] == "COMPONENT_HEIGHT");
                    }
                    v
                };
                let [was, mut there, here] = [b, t, r].map(held);
                // The part on the sheet is gone, not the one on the board.
                if there["part"].as_str().unwrap_or_default().is_empty() {
                    there["part"] = here["part"].clone();
                }
                let h = s.drawn.get(&id).map(|c| serde_json::json!({ "kind": json(c) }));
                if let Some(what) = dropped([&was, &there, &here], h.as_ref(), &system_face(new, k.0)) {
                    let what = if what.is_empty() { "a change".into() } else { format!("a change of its {what}") };
                    wrong.push(format!("{} ({what} in Altium would not be loaded)", b.name(&s.base, id)));
                }
            }
            (None, Some(_)) if ours.contains_key(k) && [(k.0, Id(0), Id(0)), (k.0, k.1, Id(0))].iter().all(|w| w == k || theirs.contains_key(w)) => {
                wrong.push(format!("{} (deleted in Altium, it would still be here)", b.name(&s.base, id)));
            }
            _ => {}
        }
    }
    if wrong.is_empty() {
        return Ok(());
    }
    let more = wrong.len().saturating_sub(12);
    wrong.truncate(12);
    if more > 0 {
        wrong.push(format!("and {more} more"));
    }
    Err(format!("that would change what Altium did not: {}. This is a fault in CopperCraft and not in your design: save the project and report it", wrong.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::altium_merge::line_up;
    use coppercraft_model::Shared;
    use serde_json::json;

    fn part<'a>(p: &'a mut Project, des: &str) -> &'a mut sch::Component {
        let of = |i: &Shared<sch::Item>| matches!(&i.kind, sch::Kind::Component(c) if c.designator == des);
        let i = p.sheets[0].items.iter_mut().find(|i| of(i)).unwrap();
        let sch::Kind::Component(c) = &mut i.kind else { unreachable!() };
        c
    }

    /// Two resistors and a wire on a sheet, and the two on a board.
    fn project() -> Project {
        let mut s = crate::session();
        for (id, params) in [
            ("project.new", json!({"name": "Net"})),
            ("sch.sheet.add", json!({"name": "Main"})),
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["10mm", "20mm"], "designator": "R1"})),
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["30mm", "20mm"], "designator": "R2"})),
            ("sch.place.wire", json!({"sheet": 0, "points": [["10mm", "40mm"], ["30mm", "40mm"]]})),
            ("pcb.board.add", json!({"name": "Board"})),
            ("pcb.update_from_schematic", json!({})),
        ] {
            s.run(id, params).unwrap();
        }
        // As an import has it.
        let (pid, thread) = (std::process::id(), std::thread::current().id());
        let dir = std::env::temp_dir().join(format!("coppercraft-altium-net-{pid}-{thread:?}"));
        let files = coppercraft_altium_import::writeback::export_new(&s.project, &dir).unwrap().files;
        let p = coppercraft_altium_import::import(&dir.join(files.iter().find(|f| f.ends_with(".PrjPcb")).unwrap())).unwrap().project;
        _ = std::fs::remove_dir_all(dir);
        p
    }

    #[test]
    fn a_text_with_no_font_is_only_the_same_as_one_in_the_system_face() {
        let face = |f: &str| json!({ "kind": "true_type", "family": f });
        for key in ["font", "name_font", "number_font"] {
            let [base, theirs, now] = [json!({ key: face("Courier New") }), json!({ key: face("Times New Roman") }), json!({})];
            assert_eq!(dropped([&base, &theirs, &now], None, &face("Times New Roman")), None);
            assert_eq!(dropped([&base, &theirs, &now], None, &face("Arial")), Some(format!("{key}.family")));
            assert_eq!(dropped([&base, &theirs, &now], None, &Value::Null), Some(format!("{key}.family")));
        }
    }

    #[test]
    fn what_altium_did_not_change_stays() {
        let was = project();
        let (mut ours, mut theirs) = (was.clone(), was.clone());
        part(&mut ours, "R1").attrs.locked = true;
        part(&mut theirs, "R2").lib_ref = "47k".into();
        let wire = ours.sheets[0].items.iter().position(|i| matches!(i.kind, sch::Kind::Wire { .. })).unwrap();
        let wire = ours.sheets[0].items.remove(wire);
        let sides = line_up(&ours, was, theirs, &[], None, false).unwrap();
        let why = |change: &dyn Fn(&mut Project)| {
            let mut new = ours.clone();
            part(&mut new, "R2").lib_ref = "47k".into();
            change(&mut new);
            check(&sides, &new).err().unwrap_or_default()
        };
        assert_eq!(why(&|_| {}), "");
        let said = why(&|p| part(p, "R1").attrs.locked = false);
        assert!(said.contains("R1 (its kind.attrs."), "{said}");
        assert!(why(&|p| p.sheets[0].items.push(wire.clone())).contains("(deleted here, it would be back)"));
        assert!(why(&|p| p.sheets.clear()).contains("(it would be gone)"));
        assert!(why(&|p| p.sheets[0].items.retain(|i| !matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R2"))).contains("R2 (it would be gone)"));
        assert!(why(&|p| p.boards[0].components.retain(|c| c.designator != "R1")).contains("R1 on board"));
        assert!(why(&|p| { p.boards[0].components[0].footprint.items.remove(0); }).contains("(it would be gone)"));
    }

    #[test]
    fn what_altium_did_change_is_taken() {
        let was = project();
        let (mut ours, mut theirs) = (was.clone(), was.clone());
        let rev = |v: &str| coppercraft_model::Param { name: "Rev".into(), value: v.into() };
        part(&mut ours, "R1").attrs.locked = true;
        ours.params.push(rev("A"));
        part(&mut theirs, "R2").lib_ref = "47k".into();
        let sides = line_up(&ours, was.clone(), theirs, &[], None, false).unwrap();
        let mut loaded = ours.clone();
        part(&mut loaded, "R2").lib_ref = "47k".into();
        assert_eq!(check(&sides, &loaded), Ok(()));
        let said = check(&sides, &ours).unwrap_err();
        assert!(said.contains("R2 (a change of its kind.lib_ref in Altium would not be loaded)"), "{said}");
        // A parameter of the project that only this side has.
        loaded.params.retain(|p| p.name != "Rev");
        let said = check(&sides, &loaded).unwrap_err();
        assert!(said.contains("project parameter Rev (a change of it would be lost)"), "{said}");

        // Deleted there: a part that nobody touched here goes, and one with an edit does not.
        let gone = |p: &mut Project| p.sheets[0].items.retain(|i| !matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R1"));
        let mut theirs = was.clone();
        gone(&mut theirs);
        // As an import reads a board part that no sheet has.
        theirs.boards[0].components.iter_mut().filter(|c| c.designator == "R1").for_each(|c| c.part.clear());
        let mut loaded = ours.clone();
        gone(&mut loaded);
        let said = check(&line_up(&ours, was.clone(), theirs.clone(), &[], None, false).unwrap(), &loaded).unwrap_err();
        assert!(said.contains("R1 (changed here, it would be gone)"), "{said}");
        let mut loaded = was.clone();
        gone(&mut loaded);
        assert_eq!(check(&line_up(&was, was.clone(), theirs, &[], None, false).unwrap(), &loaded), Ok(()));
    }
}
