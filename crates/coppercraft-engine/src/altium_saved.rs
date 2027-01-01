//! What the file of a design had another way when a design with changes that were not saved was
//! sent to Altium. Closed without a save, the design is what that file has: what was sent and is
//! not in it is Altium's then, and nothing that is in it is a change made after it was sent.

use crate::altium_exports::{Drawn, drawn_again, from_sheets};
use crate::altium_names::{Names, rename};
use crate::altium_twins::{by_name, json};
use crate::commands::add_existing::each_id;
use coppercraft_model::pcb::{Board, Item, Kind, Net, NetId};
use coppercraft_model::variant::PartRef;
use coppercraft_model::{Id, Project, Shared, sch};
use coppercraft_vcs::{pcb_object, sch_object};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The two designs, with only what is not the same in both.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Saved {
    /// The files of the design that had it so.
    pub of: BTreeSet<String>,
    /// What was made here and is in the file, by id.
    pub had: BTreeSet<u64>,
    sent: Project,
    was: Project,
    /// The names of the nets that only one of the two has, of each board: of the first, and of the other.
    nets: BTreeMap<Id, [BTreeSet<String>; 2]>,
}

impl Saved {
    /// `sent` was the design here and `was` what `file` had. `ours` are the ids of what was made here.
    pub fn new(file: &str, sent: &Project, was: &Project, ours: &[u64]) -> Saved {
        let mut ids = HashSet::new();
        each_id(&mut was.clone(), &mut |i| { ids.insert(i.0); });
        // Of a part that was put in the place of Altium's only later, the file had Altium's.
        was.sheets.iter().flat_map(|s| &s.items).filter(|i| i.origin.is_some() && !drawn_again(i)).for_each(|i| { ids.remove(&i.id.0); });
        let [mut e, mut s] = [sent, was].map(|p| Project { name: p.name.clone(), params: p.params.clone(), sheets: p.sheets.clone(), boards: p.boards.clone(), variants: p.variants.clone(), harness_types: p.harness_types.clone(), ..Default::default() });
        for b in e.boards.iter_mut().chain(&mut s.boards) {
            let b = &mut **b;
            b.items.iter_mut().chain(b.shelved.iter_mut()).filter(|i| matches!(i.kind, Kind::Pour(_))).for_each(|i| if let Kind::Pour(p) = &mut i.kind {
                (p.fill, p.poured) = Default::default();
            });
        }
        for x in &mut e.sheets {
            if let Some(y) = s.sheets.iter_mut().find(|y| y.id == x.id) {
                differ(&mut x.items, &mut y.items, |i| i.id);
            }
        }
        let mut only = BTreeMap::new();
        for x in &mut e.boards {
            if let Some(y) = s.boards.iter_mut().find(|y| y.id == x.id) {
                let [a, b] = [&*x, &*y].map(|b| b.nets.iter().map(|n| n.name.clone()).collect::<BTreeSet<_>>());
                only.insert(x.id, [&a - &b, &b - &a]);
                let mut nets = vec![];
                one_list(x, &mut nets);
                one_list(y, &mut nets);
                x.nets.clone_from(&nets);
                y.nets = nets;
                differ(&mut x.items, &mut y.items, |i| i.id);
                differ(&mut x.shelved, &mut y.shelved, |i| i.id);
                differ(&mut x.components, &mut y.components, |c| c.id);
            }
        }
        Saved { of: [file.to_string()].into(), had: ours.iter().copied().filter(|i| ids.contains(i)).collect(), sent: e, was: s, nets: only }
    }

    /// With its documents under other names.
    pub fn renamed(&self, to: &Names) -> Saved {
        let mut out = self.clone();
        rename(&mut out.sent, to);
        rename(&mut out.was, to);
        out
    }

    /// Put `base`, what Altium was given, back to what the file had. Only a document for which
    /// `sure` holds is all as it was sent; of another it is what was made here. `main` says so of
    /// the project file. `here` is what the design has though the file did not. Returns the ids that
    /// are no longer in `base`.
    pub fn put_back(&self, base: &mut Project, drawn: &mut Drawn, sure: impl Fn(Id) -> bool, main: bool, here: &HashSet<Id>) -> HashSet<u64> {
        let ids = |p: &Project| {
            let mut out = HashSet::new();
            each_id(&mut p.clone(), &mut |i| { out.insert(i.0); });
            out
        };
        let before = ids(base);
        let mut gone: HashSet<Id> = HashSet::new();
        for e in &self.sent.sheets {
            let s = self.was.sheets.iter().find(|s| s.id == e.id);
            let Some(b) = base.sheets.iter_mut().find(|b| b.id == e.id) else { continue };
            if s.is_none() && !here.contains(&e.id) {
                gone.extend(sure(e.id).then_some(e.id));
                continue;
            }
            let put = Put { sure: sure(e.id), had: &self.had, here };
            let none = vec![];
            put.items(&mut b.items, &e.items, s.map_or(&none, |s| &s.items), |i| i.id);
            if let Some(s) = s.filter(|_| put.sure) {
                let bare = |x: &sch::Sheet| sch::Sheet { items: vec![], ..x.clone() };
                let head = patch(&bare(e), &bare(s), &bare(b));
                **b = sch::Sheet { items: std::mem::take(&mut b.items), ..head };
            }
            // Drawn anew after the save, the part was still the one of Altium's before.
            let part = |i: &sch::Item| if let sch::Kind::Component(c) = &i.kind { Some((i.origin.is_none() || drawn_again(i)).then(|| c.clone())) } else { None };
            for i in s.map_or(&none, |s| &s.items).iter() {
                if !drawn.contains_key(&i.id) {
                    continue;
                }
                match part(i) {
                    Some(Some(c)) => _ = drawn.insert(i.id, c),
                    Some(None) => {
                        drawn.remove(&i.id);
                        if let Some(x) = b.items.iter_mut().find(|x| x.id == i.id) {
                            // Altium's sheets hold no lock.
                            let lock = matches!(&x.kind, sch::Kind::Component(c) if c.attrs.locked);
                            *x = i.clone();
                            if let sch::Kind::Component(c) = &mut x.kind && c.attrs.locked != lock {
                                c.attrs.locked = lock;
                            }
                        }
                    }
                    None => {}
                }
            }
        }
        let certain: HashSet<String> = base.sheets.iter().filter(|s| sure(s.id)).flat_map(|s| &s.items).map(|i| i.id.0.to_string()).collect();
        for e in &self.sent.boards {
            let s = self.was.boards.iter().find(|s| s.id == e.id);
            let Some(b) = base.boards.iter_mut().find(|b| b.id == e.id) else { continue };
            if s.is_none() && !here.contains(&e.id) {
                gone.extend(sure(e.id).then_some(e.id));
                continue;
            }
            let put = Put { sure: sure(e.id), had: &self.had, here };
            let mut had: HashSet<String> = b.nets.iter().map(|n| n.name.clone()).collect();
            if let Some([new, old]) = self.nets.get(&e.id) {
                had.retain(|n| !new.contains(n));
                had.extend(old.iter().filter(|_| put.sure).cloned());
            }
            let mut nets = e.nets.clone();
            one_list(b, &mut nets);
            b.nets = nets;
            let none = Board::default();
            let s_or = s.map_or(&none, |s| s);
            put.items(&mut b.items, &e.items, &s_or.items, |i| i.id);
            put.items(&mut b.shelved, &e.shelved, &s_or.shelved, |i| i.id);
            put.items(&mut b.components, &e.components, &s_or.components, |c| c.id);
            if !put.sure {
                // What the sheets of its parts say is in the files of those.
                let mut w = (**b).clone();
                for c in &mut w.components {
                    if let [Some(e), Some(s)] = [e, s_or].map(|b| b.components.iter().find(|x| x.id == c.id)) {
                        c.params = patch(&e.params, &s.params, &c.params);
                    }
                }
                from_sheets(b, &w, |part| part.rsplit('/').next().is_some_and(|i| certain.contains(i)));
            }
            if let Some(s) = s.filter(|_| put.sure) {
                let bare = |x: &Board| Board { items: vec![], shelved: vec![], components: vec![], nets: vec![], ..x.clone() };
                let head = patch(&bare(e), &bare(s), &bare(b));
                let b = &mut **b;
                *b = Board { items: std::mem::take(&mut b.items), shelved: std::mem::take(&mut b.shelved), components: std::mem::take(&mut b.components), nets: std::mem::take(&mut b.nets), ..head };
            }
            only_used(b, &had);
        }
        // Taken out of the design after the save: gone there, and not one that is new here.
        if main {
            for s in self.was.sheets.iter().filter(|s| !self.sent.sheets.iter().any(|e| e.id == s.id)) {
                base.sheets.retain(|b| b.id != s.id);
                base.sheets.push(s.clone());
            }
            for s in self.was.boards.iter().filter(|s| !self.sent.boards.iter().any(|e| e.id == s.id)) {
                base.boards.retain(|b| b.id != s.id);
                base.boards.push(s.clone());
            }
            let bare = |p: &Project| Project { name: p.name.clone(), params: p.params.clone(), variants: p.variants.clone(), harness_types: p.harness_types.clone(), ..Default::default() };
            let head = patch(&bare(&self.sent), &bare(&self.was), &bare(base));
            (base.name, base.params, base.variants, base.harness_types) = (head.name, head.params, head.variants, head.harness_types);
        }
        base.sheets.retain(|s| !gone.contains(&s.id));
        base.boards.retain(|b| !gone.contains(&b.id));
        let after = ids(base);
        self.variants_back(base, &before, &after);
        before.difference(&after).copied().collect()
    }

    /// With a part that is back in `base` comes what the file said of it, and one that Altium's file
    /// only has the name of is that part again.
    fn variants_back(&self, base: &mut Project, before: &HashSet<u64>, after: &HashSet<u64>) {
        let id = |r: &PartRef| match r {
            PartRef::Part { part, .. } => part.rsplit('/').next()?.split(':').next()?.parse().ok(),
            PartRef::BoardPart { board_part, .. } => Some(board_part.0),
            _ => None,
        };
        // The way to a part that only the board has any more is still what the board says of it.
        let on_board: Vec<(String, u64)> = base.boards.iter().flat_map(|b| &b.components).map(|c| (c.part.clone(), c.id.0)).collect();
        let on_board = |r: &PartRef| on_board.iter().filter(|(p, _)| matches!(r, PartRef::Part { part, .. } if part == p)).map(|x| x.1).collect::<Vec<_>>();
        for v in &mut base.variants {
            let Some(was) = self.was.variants.iter().find(|w| w.name == v.name) else { continue };
            let there: Vec<&PartRef> = was.not_fitted.iter().chain(was.overrides.iter().map(|o| &o.0)).filter(|r| id(r).is_some_and(|i| after.contains(&i)) || !on_board(r).is_empty()).collect();
            for r in v.not_fitted.iter_mut().chain(v.overrides.iter_mut().map(|o| &mut o.0)) {
                if let PartRef::Name { name } = &*r && let Some(is) = there.iter().find(|x| x.was() == name) {
                    *r = (*is).clone();
                }
            }
            let back = |r: &PartRef| id(r).into_iter().chain(on_board(r)).any(|i| after.contains(&i) && !before.contains(&i));
            let not: Vec<_> = was.not_fitted.iter().filter(|r| back(r) && !v.not_fitted.contains(r)).cloned().collect();
            let set: Vec<_> = was.overrides.iter().filter(|o| back(&o.0) && !v.overrides.contains(o)).cloned().collect();
            v.not_fitted.extend(not);
            v.overrides.extend(set);
        }
    }
}

/// Take out of `base`, Altium's files as an export left them, the objects that export made and
/// `ours` never had: they come in from Altium as new, rather than as deleted here. `made` are the
/// ids the export made, and `export_next` is past all of them.
pub(crate) fn drop_not_ours(base: &mut Project, imported: &Project, ours: &Project, made: &[u64], export_next: u64) -> HashSet<u64> {
    let ids = |p: &Project| {
        let mut out = HashSet::new();
        each_id(&mut p.clone(), &mut |i| { out.insert(i.0); });
        out
    };
    let (imported_ids, made): (HashSet<u64>, HashSet<u64>) = (ids(imported), made.iter().copied().collect());
    let mut here: HashMap<u64, (Id, String)> = HashMap::new();
    for s in &ours.sheets {
        for i in &s.items {
            here.insert(i.id.0, (s.id, sch_object(&i.kind).to_string()));
        }
    }
    for b in &ours.boards {
        for i in b.items.iter().chain(&b.shelved) {
            here.insert(i.id.0, (b.id, pcb_object(&i.kind).to_string()));
        }
        for c in &b.components {
            here.insert(c.id.0, (b.id, "component".to_string()));
            for i in &c.footprint.items {
                here.insert(i.id.0, (b.id, format!("footprint:{}", pcb_object(&i.kind))));
            }
        }
    }
    for m in &ours.models {
        here.insert(m.id.0, (Id(0), "model".to_string()));
    }
    let next = ours.next_id.max(1);
    let drop_it = |id: Id, doc: Id, kind: &str| {
        made.contains(&id.0)
            && !imported_ids.contains(&id.0)
            && match here.get(&id.0) {
                None => id.0 >= next,
                Some((d, k)) => *d != doc || k.as_str() != kind || next < export_next,
            }
    };
    let mut gone = HashSet::new();
    for s in &mut base.sheets {
        let doc = s.id;
        s.items.retain(|i| {
            let drop = drop_it(i.id, doc, sch_object(&i.kind));
            if drop {
                gone.insert(i.id.0);
            }
            !drop
        });
    }
    for b in &mut base.boards {
        let b = &mut **b;
        let doc = b.id;
        b.items.retain(|i| {
            let drop = drop_it(i.id, doc, pcb_object(&i.kind));
            if drop {
                gone.insert(i.id.0);
            }
            !drop
        });
        b.shelved.retain(|i| {
            let drop = drop_it(i.id, doc, pcb_object(&i.kind));
            if drop {
                gone.insert(i.id.0);
            }
            !drop
        });
        b.components.retain(|c| {
            let drop = drop_it(c.id, doc, "component");
            if drop {
                gone.insert(c.id.0);
                gone.extend(c.footprint.items.iter().map(|i| i.id.0));
            }
            !drop
        });
        b.stripped.retain(|s| !gone.contains(&s.id.0));
        b.own_settings.retain(|s| !gone.contains(&s.id.0));
        b.prune_keepout_kinds();
        if let Some(w) = imported.boards.iter().find(|x| x.id == b.id) {
            let had: HashSet<String> = w.nets.iter().map(|n| n.name.clone()).collect();
            only_used(b, &had);
        }
    }
    base.models.retain(|m| {
        let drop = drop_it(m.id, Id(0), "model");
        if drop {
            gone.insert(m.id.0);
        }
        !drop
    });
    gone
}

/// How the objects of one document are put back.
struct Put<'a> {
    sure: bool,
    had: &'a BTreeSet<u64>,
    here: &'a HashSet<Id>,
}

impl Put<'_> {
    fn items<T: Clone + Serialize + DeserializeOwned>(&self, base: &mut Vec<Shared<T>>, sent: &[Shared<T>], was: &[Shared<T>], id: impl Fn(&T) -> Id) {
        let of = |v: &'_ [Shared<T>]| v.iter().map(|x| (id(x), x.clone())).collect::<HashMap<Id, Shared<T>>>();
        let (e, s) = (of(sent), of(was));
        let mut there = HashSet::new();
        base.retain_mut(|b| {
            let i = id(b);
            there.insert(i);
            match (e.get(&i).filter(|_| self.sure || self.had.contains(&i.0)), s.get(&i)) {
                (Some(_), None) => self.here.contains(&i),
                (Some(e), Some(s)) => {
                    *b = patch::<T>(e, s, b).into();
                    true
                }
                _ => true,
            }
        });
        if self.sure {
            base.extend(was.iter().filter(|x| !there.contains(&id(x)) && !e.contains_key(&id(x))).cloned());
        }
    }
}

/// Leave in both lists what is not the same in the other.
fn differ<T: PartialEq>(a: &mut Vec<Shared<T>>, b: &mut Vec<Shared<T>>, id: impl Fn(&T) -> Id) {
    let there: HashMap<Id, &Shared<T>> = b.iter().map(|x| (id(x), x)).collect();
    let same: HashSet<Id> = a.iter().filter(|x| there.get(&id(x)) == Some(x)).map(|x| id(x)).collect();
    a.retain(|x| !same.contains(&id(x)));
    b.retain(|x| !same.contains(&id(x)));
}

/// Number the nets of `b` as `nets` has them, which gets those it does not have.
pub(crate) fn one_list(b: &mut Board, nets: &mut Vec<Net>) {
    let mut at: HashMap<String, u32> = HashMap::new();
    for (k, n) in nets.iter().enumerate() {
        at.entry(n.name.clone()).or_insert(k as u32);
    }
    let to: Vec<u32> = b.nets.iter().map(|n| *at.entry(n.name.clone()).or_insert_with(|| {
        nets.push(n.clone());
        nets.len() as u32 - 1
    })).collect();
    if to.iter().enumerate().any(|(k, n)| k as u32 != *n) {
        b.each_net(|n| *n = n.and_then(|n| to.get(n.0 as usize)).map(|n| NetId(*n)));
    }
}

/// Leave in `b` the nets that something is on and those that it `had`.
pub(crate) fn only_used(b: &mut Board, had: &HashSet<String>) {
    let mut used: HashSet<u32> = HashSet::new();
    let mut take = |i: &Item| i.clone().each_net(|n| used.extend(n.map(|n| n.0)));
    b.items.iter().chain(&b.shelved).for_each(|i| take(i));
    b.components.iter().flat_map(|c| &c.footprint.items).for_each(&mut take);
    let all = std::mem::take(&mut b.nets);
    let mut nets = vec![];
    let to: Vec<Option<u32>> = all.into_iter().enumerate().map(|(k, n)| (used.contains(&(k as u32)) || had.contains(&n.name)).then(|| {
        nets.push(n);
        nets.len() as u32 - 1
    })).collect();
    b.each_net(|n| *n = n.and_then(|n| to.get(n.0 as usize).copied().flatten()).map(NetId));
    b.nets = nets;
}

/// `base` with what is not the same in `sent` and `was` as `was` has it.
fn patch<T: Clone + Serialize + DeserializeOwned>(sent: &T, was: &T, base: &T) -> T {
    serde_json::from_value(put(&json(sent), &json(was), &json(base))).unwrap_or_else(|_| was.clone())
}

/// Lists of things with an id, by that.
fn by_number(lists: [&Vec<Value>; 3]) -> Option<[Vec<(u64, &Value)>; 3]> {
    let [x, y, z] = lists.map(|l| l.iter().map(|v| Some((v["id"].as_u64()?, v))).collect::<Option<Vec<_>>>());
    Some([x?, y?, z?]).filter(|l| l.iter().any(|l| !l.is_empty()))
}

fn put(e: &Value, s: &Value, b: &Value) -> Value {
    // What Altium's file does not hold is not in it for the design that was saved either.
    if e == s || b.as_i64() == Some(0) && e.is_number() && e != b {
        return b.clone();
    }
    if let (Value::Object(x), Value::Object(y), Value::Object(z)) = (e, s, b) {
        let keys: BTreeSet<&String> = x.keys().chain(y.keys()).chain(z.keys()).collect();
        let of = |m: &serde_json::Map<String, Value>, k: &String| m.get(k).cloned().unwrap_or_default();
        // Of a part that was put in the place of another, the file has nothing of the other but how
        // it is locked.
        let another = x.get("lib_ref") != y.get("lib_ref");
        // With no list a part shows two of its texts, and the file has a list of those.
        let own = |k: &String| Some(z.get(k)?.as_array()?.iter().filter(|t| ["Designator", "Comment", "Value"].iter().any(|n| t["name"] == *n)).cloned().collect());
        let listed = |k: &String| k == "shown" && of(y, k).is_null() && !of(x, k).is_null();
        let one = |k: &String| if let Some(two) = own(k).filter(|_| listed(k)) { two } else if another && k != "attrs" { of(y, k) } else { put(&of(x, k), &of(y, k), &of(z, k)) };
        return keys.into_iter().map(|k| (k.clone(), one(k))).filter(|(k, v)| !v.is_null() || [y, z].iter().any(|m| m.get(k).is_some_and(Value::is_null))).collect();
    }
    if let (Value::Array(x), Value::Array(y), Value::Array(z)) = (e, s, b) {
        // A file has the items of a part in an order of its own.
        if let Some([x, y, z]) = by_number([x, y, z]) {
            let of = |v: &[(u64, &Value)], n: u64| v.iter().find(|x| x.0 == n).map_or(Value::Null, |x| x.1.clone());
            let has = |v: &[(u64, &Value)], n: u64| v.iter().any(|x| x.0 == n);
            // One that differs and is not to be found in the file has no place to be put back in.
            if y.iter().any(|n| has(&x, n.0) && !has(&z, n.0) && of(&x, n.0) != *n.1) {
                return s.clone();
            }
            let new = y.iter().filter(|n| !has(&z, n.0) && !has(&x, n.0));
            return z.iter().chain(new).map(|n| put(&of(&x, n.0), &of(&y, n.0), &of(&z, n.0))).filter(|v| !v.is_null()).collect();
        }
        if x.len() == y.len() && y.len() == z.len() {
            return (0..x.len()).map(|k| put(&x[k], &y[k], &z[k])).collect();
        }
        if let Some([x, y, z]) = by_name([e, s, b]) {
            let mut names: Vec<_> = z.iter().map(|n| &n.0).collect();
            names.extend(y.iter().map(|n| &n.0).filter(|n| !z.iter().any(|z| z.0 == **n)));
            let of = |v: &[(_, &Value)], n: &_| v.iter().find(|x| x.0 == *n).map_or(Value::Null, |x| x.1.clone());
            return names.into_iter().map(|n| put(&of(&x, n), &of(&y, n), &of(&z, n))).filter(|v| !v.is_null()).collect();
        }
    }
    s.clone()
}
