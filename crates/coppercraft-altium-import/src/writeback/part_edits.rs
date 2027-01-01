//! Edits of a part on a sheet that take other records than those it has: a parameter that was added
//! or deleted, another footprint, and another part in its place.

use super::sch::{descendants, put_text};
use super::new;
use coppercraft_altium::sch::{Record, RecordType as T, SchDoc};
use coppercraft_model::sch::{Component, Item, Kind, Sheet};
use coppercraft_model::{Param, Shared};
use std::collections::{BTreeMap, BTreeSet};

/// Records that parts get and lose, by the numbers their objects have before any of it is done.
#[derive(Default)]
pub(super) struct Later {
    /// The part, and its new records: the first is the part's own, the others are that one's.
    new: Vec<(usize, Vec<Record>)>,
    pub gone: Vec<usize>,
}

/// The parameters `b` has and `a` has not, and the other way round. `None` when a name is there
/// twice, so that it does not say which one is meant.
fn param_changes<'a>(a: &'a [&'a Param], b: &'a [&'a Param]) -> Option<(Vec<&'a Param>, Vec<&'a Param>)> {
    let names = |l: &[&Param]| l.iter().map(|p| p.name.to_lowercase()).collect::<BTreeSet<_>>();
    let (na, nb) = (names(a), names(b));
    let without = |l: &'a [&'a Param], has: &BTreeSet<String>| l.iter().copied().filter(|p| !has.contains(&p.name.to_lowercase())).collect::<Vec<_>>();
    ((na.len(), nb.len()) == (a.len(), b.len())).then(|| (without(b, &na), without(a, &nb)))
}

/// The parameters of `a` and `b` with one name, whatever its capitals. Those with a name that is
/// there twice are left out, as it does not say which one is meant.
pub(super) fn same_params<'a>(a: &[&'a Param], b: &[&'a Param]) -> Vec<(&'a Param, &'a Param)> {
    let only = |l: &[&'a Param], name: &str| {
        let mut named = l.iter().copied().filter(|p| p.name.eq_ignore_ascii_case(name));
        named.next().filter(|_| named.next().is_none())
    };
    b.iter().filter_map(|q| Some((only(a, &q.name)?, only(b, &q.name)?))).collect()
}

impl Later {
    /// Give part `i` the parameters it has in `b` and not in `a`, and take the others away.
    pub fn params(&mut self, doc: &SchDoc, i: usize, a: &[&Param], b: &[&Param]) -> Result<(), &'static str> {
        let (add, lost) = param_changes(a, b).ok_or("added, deleted, renamed and changed parameters of a part with two of one name")?;
        for p in lost {
            self.gone.extend(doc.children(i).find(|&k| doc.objects()[k].kind() == Some(T::Parameter) && doc.objects()[k].get_str("NAME").is_some_and(|n| n.eq_ignore_ascii_case(&p.name))));
        }
        let mut refused = Ok(());
        for p in add {
            let mut r = new::param_record(&doc.objects()[i]);
            match put_text(&mut r, "NAME", &p.name).and_then(|()| put_text(&mut r, "TEXT", &p.value)) {
                Ok(()) => self.new.push((i, vec![r])),
                Err(e) => refused = Err(e),
            }
        }
        refused
    }

    /// Make `footprint` the one part `i` has: one of those in its list, or another in place of the
    /// one that was in use.
    pub fn footprint(&mut self, doc: &mut SchDoc, i: usize, footprint: &str) -> Result<(), &'static str> {
        let lists: Vec<usize> = doc.children(i).filter(|&k| doc.objects()[k].kind() == Some(T::ImplementationList)).collect();
        let is_footprint = |r: &Record| r.kind() == Some(T::Implementation) && r.get_str("MODELTYPE").is_some_and(|t| t.eq_ignore_ascii_case("PCBLIB"));
        let all: Vec<usize> = lists.iter().flat_map(|&l| doc.children(l)).filter(|&k| is_footprint(&doc.objects()[k])).collect();
        let named = |doc: &SchDoc, k: usize| doc.objects()[k].get_str("MODELNAME").is_some_and(|n| n == footprint);
        let current = |doc: &SchDoc, k: usize| doc.objects()[k].get_bool("ISCURRENT") == Some(true);
        let Some(&used) = all.iter().find(|&&k| named(doc, k)).or_else(|| all.iter().find(|&&k| current(doc, k))).or(all.first()) else {
            let mut records = new::footprint_records(footprint);
            if !lists.is_empty() {
                return Err("footprints of parts with an empty list of models");
            }
            put_text(&mut records[1], "MODELNAME", footprint)?;
            self.new.push((i, records.to_vec()));
            return Ok(());
        };
        if !named(doc, used) {
            let r = &mut doc.objects_mut()[used];
            put_text(r, "MODELNAME", footprint)?;
            // The rest says where Altium had the old one from.
            let [_, fresh, ..] = new::footprint_records(footprint);
            for key in r.fields().iter().map(|(k, _)| k.clone()).filter(|k| { let k = k.to_ascii_uppercase(); k.contains("DESCRIPTION") || k.contains("DATAFILE") || k.contains("LIBRARY") }).collect::<Vec<_>>() {
                r.remove(&key);
            }
            for (k, v) in fresh.fields().iter().filter(|(k, _)| k.contains("DATAFILE")) {
                r.set(k, v.clone());
            }
        }
        for k in all {
            if k != used && current(doc, k) {
                doc.objects_mut()[k].remove("ISCURRENT");
            }
        }
        doc.objects_mut()[used].set("ISCURRENT", "T");
        Ok(())
    }

    /// The records part `i` itself is to get.
    pub fn records(&mut self, i: usize) -> impl Iterator<Item = &mut Record> {
        self.new.iter_mut().filter(move |n| n.0 == i).filter_map(|n| n.1.first_mut())
    }

    pub fn is_empty(&self) -> bool {
        self.new.is_empty()
    }

    /// Put the new records in `doc`, each behind the other records of its part, and return how many.
    /// The objects `del` are gone already.
    pub fn insert(self, doc: &mut SchDoc, del: &BTreeSet<usize>) -> usize {
        let mut added = 0;
        // From the last part back, so that the numbers of the others stay.
        let mut new = self.new;
        new.sort_by_key(|n| std::cmp::Reverse(n.0));
        for (part, records) in new {
            let part = part - del.range(..part).count();
            let mut kids: Vec<Vec<usize>> = vec![vec![]; doc.objects().len()];
            for (k, r) in doc.objects().iter().enumerate() {
                if let Some(o) = r.owner_index().filter(|&o| o < kids.len()) {
                    kids[o].push(k);
                }
            }
            let at = descendants(&kids, part).last().copied().unwrap_or(part).max(part) + 1;
            let n = records.len();
            for r in doc.objects_mut() {
                if let Some(o) = r.owner_index().filter(|&o| o >= at) {
                    r.set("OWNERINDEX", (o + n).to_string());
                }
            }
            // Under the first, a list of models, is its link to a footprint, and the rest is under that.
            let own = records.into_iter().enumerate().map(|(k, mut r)| {
                r.set("OWNERINDEX", [part, at, at + 1][k.min(2)].to_string());
                r
            });
            // The stream's first record is its header, which is no object.
            doc.header.records.splice(at + 1..at + 1, own);
            added += n;
        }
        added
    }
}

/// Whether part `b` was put in the place of `a` here, and is to be drawn again. The mark for that
/// stays on the part until a reload finds the new one in the file. Without a mark, a sheet that an
/// older CopperCraft imported may only have been read otherwise.
pub(super) fn replaced(a: &Component, b: &Component) -> bool {
    let (name, symbol) = (a.lib_ref != b.lib_ref, a.symbol != b.symbol);
    name && symbol || (name || symbol) && is_replaced(b) && !is_replaced(a)
}

/// What the mark of a replaced part starts with once the file has the new part.
pub const IN_FILE: char = '=';

/// Whether `c` was put in the place of another part, which the file may still have.
pub fn is_replaced(c: &Component) -> bool {
    coppercraft_model::param(&c.params, "_Replaced").is_some_and(|v| !v.is_empty() && !v.starts_with(IN_FILE))
}

/// The items of `sheet` that are drawn anew and have the unique id they came with: the new parts and
/// those `again` in the place of a record of the file. Every such id is in `ids` from here on, so no
/// new object gets it, nor does a new part when another object has it.
pub(super) fn own_ids(doc: &SchDoc, sheet: &Sheet, again: &BTreeMap<usize, (String, usize)>, ids: &mut BTreeSet<String>) -> BTreeSet<usize> {
    let own = |(n, it): (usize, &Shared<Item>)| {
        let Kind::Component(c) = &it.kind else { return None };
        let was = again.get(&n);
        if c.unique_id.is_empty() || it.origin.is_some() && was.is_none() {
            return None;
        }
        let id = super::altium_id(&c.unique_id);
        let has = was.is_some_and(|k| doc.objects()[k.1].get_str("UNIQUEID").as_deref() == Some(&id));
        // The parts of a multi-part component can share one.
        (ids.insert(id) || has || c.part_count > 1).then_some(n)
    };
    sheet.items.iter().enumerate().filter_map(own).collect()
}
