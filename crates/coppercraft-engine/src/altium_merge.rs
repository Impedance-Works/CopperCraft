//! An imported design whose Altium files changed since: what changed in them, what changed here,
//! and the two together.
//!
//! Three designs are compared: `base`, the files as they were imported; `ours`, the design here;
//! and `theirs`, the files as they are now. Each import numbers its objects afresh and an Altium
//! record has no id of its own on a board, so the three are first given one set of ids: the base
//! to ours by the record each object came from, theirs to the base by what the objects are.

use crate::altium_exports::{Drawn, Export, Start, start_from};
use crate::altium_rest::rest;
use crate::{altium_names, altium_net, altium_order};
use crate::altium_heads::heads;
use crate::altium_twins;
use crate::commands::add_existing::{each_id, each_reference};
use coppercraft_pour::{adopt, inner_first, pour_ids};
use coppercraft_altium_import::{BASELINE_REV, DIMENSION_REV, ISLANDS_REV, LOCK_REV, PART_PARAMS_REV, SHAPE_POUR_REV, SPECIAL_REV, TEARDROP_REV, TUNING_REV, board_read_otherwise, board_specials, sheet_read_otherwise, sheet_specials};
use coppercraft_connect::channels::LINK;
use coppercraft_connect::erc_options::is_stock;
use coppercraft_model::altium_link::base_name;
use coppercraft_model::file::{read_board, read_sheet, write_board, write_sheet};
use coppercraft_model::geom::Point;
use coppercraft_model::impedance::BASIS;
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::rules::{Rule, RuleKind};
use coppercraft_model::sch::{self, Sheet};
use coppercraft_model::variant::{PartRef, StoredVariant, map_key};
use coppercraft_model::{Id, Model, Origin, Project, Shared};
use coppercraft_vcs::{Change, ChangeKind, diff, merge::merge_prefer};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// An object made here that may be one Altium's files have in another place, or a document there
/// that may come from an export.
pub struct Ask {
    /// Its id here.
    pub id: Id,
    /// What it is in words.
    pub object: String,
    /// Where it is here, as text.
    pub here: String,
    /// Where the like of it is in Altium's files, as text; empty when not known.
    pub there: String,
    /// It is a document: `here` and `there` are empty.
    pub document: bool,
}

/// The three designs, one object having one id in all of them.
pub struct Sides {
    pub base: Project,
    pub ours: Project,
    pub theirs: Project,
    /// The base with each object as it is in `ours` where only the trip through Altium's files
    /// changed it: what differs from this was changed here.
    pub quiet: Project,
    /// Objects made here that may be ones Altium's files have in another place, and documents there
    /// that seem to come from the last export.
    pub asks: Vec<Ask>,
    /// The other documents changed in Altium that may come from an export or not: it only matters
    /// when something was changed on both sides.
    pub unsure: Vec<Ask>,
    /// The parts drawn by the export that `theirs` comes from, as they were here. The base has them
    /// as that export wrote them.
    pub drawn: Drawn,
    /// What an export leaves in Altium's files, with a warning, when it is deleted here.
    pub left: HashSet<Id>,
    /// What to call a document whose name another has too.
    called: HashMap<Id, String>,
    /// The documents that are in another folder now.
    moved: Vec<String>,
}

impl Sides {
    /// What changed in Altium's files and what changed here, each as [`rows`] has it.
    pub fn rows(&self) -> [(Vec<Change>, Vec<String>); 2] {
        let said = |p| altium_names::said(p, &self.called);
        let (there, theirs) = rows(&said(&self.base), &said(&self.theirs));
        [(there, self.moved.iter().cloned().chain(theirs).collect()), rows(&said(&self.quiet), &said(&self.ours))]
    }

    /// Those of the rows of `mine`, the changes made here, that tell of something removed that the
    /// next export removes in Altium's files too.
    pub(crate) fn removed(&self, mine: &[Change]) -> Vec<String> {
        let said = |p| altium_names::said(p, &self.called);
        let goes = |c: &Change| c.id.map_or(["net", "rule"].contains(&c.object), |id| !self.left.contains(&id));
        lines(&said(&self.quiet), &said(&self.ours), mine.iter().filter(|c| c.change == ChangeKind::Removed && goes(c)))
    }
}

/// The objects of `p` that an export leaves in Altium's files for their kind: dimensions, pours, compile masks, and the harness objects and blankets a sheet has in a stream of their own.
fn left_there(p: &Project) -> HashSet<Id> {
    let boards = p.boards.iter().flat_map(|b| &b.items).filter(|i| matches!(i.kind, pcb::Kind::Dimension(_) | pcb::Kind::Pour(_))).map(|i| i.id);
    let apart = |i: &sch::Item| matches!(i.kind, sch::Kind::CompileMask { .. }) || i.origin.as_ref().is_some_and(|o| o.stream != "FileHeader");
    let sheets = p.sheets.iter().flat_map(|s| s.items.iter()).filter(|i| apart(i)).map(|i| i.id);
    boards.chain(sheets).collect()
}

/// Both sets of changes in one design, and what could not be: changed on both sides.
pub struct Both {
    pub project: Project,
    pub clashes: Vec<String>,
    /// What was removed here, in the words of the rows.
    pub removed: Vec<String>,
}

// ---------------------------------------------------------------- one set of ids

/// One object, for finding it in another design.
pub(crate) struct Obj {
    pub id: Id,
    /// What names it on its own: the record it came from, or Altium's unique id.
    pub key: Option<String>,
    /// A hash of what it is, without its ids.
    pub same: u64,
    pub kind: &'static str,
}

pub(crate) fn hash(v: &impl Serialize) -> u64 {
    let mut h = DefaultHasher::new();
    serde_json::to_string(v).unwrap_or_default().hash(&mut h);
    h.finish()
}

fn different_origins(a: &Obj, b: &Obj) -> bool {
    a.kind == "tuning" && b.kind == "tuning" && a.key.as_ref().zip(b.key.as_ref()).is_some_and(|(x, y)| x != y)
}

/// Which of `a` each of `b` is. With `guess`, objects that changed are found by their place: as
/// many of one kind left over in both lists after the same neighbour are the same ones, in order.
pub(crate) fn match_up(a: &[Obj], b: &[Obj], guess: bool, ids: &mut HashMap<u64, u64>) {
    let mut to: Vec<Option<usize>> = vec![None; b.len()];
    let mut used = vec![false; a.len()];
    let mut pass = |by: &dyn Fn(&Obj) -> Option<(&str, u64)>| {
        let mut free: HashMap<(&str, u64), Vec<usize>> = HashMap::new();
        for (i, x) in a.iter().enumerate().rev().filter(|(i, _)| !used[*i]) {
            if let Some(k) = by(x) {
                free.entry(k).or_default().push(i);
            }
        }
        for (j, y) in b.iter().enumerate() {
            if to[j].is_some() {
                continue;
            }
            let Some(open) = by(y).and_then(|k| free.get_mut(&k)) else { continue };
            let Some(at) = open.iter().rposition(|&i| !different_origins(&a[i], y)) else { continue };
            let i = open.remove(at);
            (to[j], used[i]) = (Some(i), true);
        }
    };
    pass(&|o| Some((o.key.as_deref()?, o.same)));
    pass(&|o| Some((o.key.as_deref()?, 0)));
    pass(&|o| Some((o.kind, o.same)));
    if guess {
        type Place = (Option<usize>, &'static str);
        let mut left: HashMap<Place, (Vec<usize>, Vec<usize>)> = HashMap::new();
        let mut last = None;
        for (i, x) in a.iter().enumerate() {
            if used[i] { last = Some(i) } else { left.entry((last, x.kind)).or_default().0.push(i) }
        }
        last = None;
        for (j, y) in b.iter().enumerate() {
            if to[j].is_some() { last = to[j] } else { left.entry((last, y.kind)).or_default().1.push(j) }
        }
        for (x, y) in left.into_values().filter(|(x, y)| x.len() == y.len()) {
            x.into_iter().zip(y).filter(|(i, j)| !different_origins(&a[*i], &b[*j])).for_each(|(i, j)| to[j] = Some(i));
        }
    }
    ids.extend(to.iter().zip(b).filter_map(|(i, y)| Some((y.id.0, a[(*i)?].id.0))));
}

fn came_from(o: &Option<Origin>) -> Option<String> {
    o.as_ref().map(|o| format!("{}\n{}\n{}", o.file, o.stream, o.index))
}

/// The nets of two boards, numbered by name.
#[derive(Default)]
pub(crate) struct Nets(HashMap<String, u32>);

impl Nets {
    pub(crate) fn of(&mut self, b: &Board) -> Vec<u32> {
        b.nets.iter().map(|n| { let next = self.0.len() as u32; *self.0.entry(n.name.clone()).or_insert(next) }).collect()
    }
}

/// How objects of a board are told apart: its nets by the shared numbers, its models by content.
struct Look<'a> {
    nets: Vec<u32>,
    models: HashMap<Id, &'a str>,
    origins: bool,
}

impl<'a> Look<'a> {
    fn new(p: &'a Project, b: &Board, nets: &mut Nets, origins: bool) -> Look<'a> {
        Look { nets: nets.of(b), models: p.models.iter().map(|m| (m.id, m.sha256())).collect(), origins }
    }

    fn plain(&self, i: &pcb::Item) -> pcb::Item {
        let mut i = pcb::Item { id: Id(0), origin: None, ..i.clone() };
        i.each_net(|n| *n = n.map(|n| self.nets.get(n.0 as usize).map_or(n, |s| NetId(*s))));
        i
    }

    fn item(&self, i: &pcb::Item) -> Obj {
        Obj { id: i.id, key: came_from(&i.origin).filter(|_| self.origins), same: hash(&self.plain(i)), kind: coppercraft_vcs::pcb_object(&i.kind) }
    }

    fn component(&self, c: &pcb::Component) -> Obj {
        let mut p = pcb::Component { id: Id(0), origin: None, part: String::new(), ..c.clone() };
        p.footprint.items = c.footprint.items.iter().map(|i| self.plain(i)).collect();
        for b in &mut p.footprint.bodies {
            (b.model, b.origin) = (None, None);
        }
        let models: Vec<Option<&&str>> = c.footprint.bodies.iter().map(|b| self.models.get(&b.model?)).collect();
        let own = || Some(c.unique_id.clone()).filter(|u| !u.is_empty() && !u.starts_with(LINK));
        Obj { id: c.id, key: if self.origins { came_from(&c.origin) } else { own() }, same: hash(&(p, models)), kind: "component" }
    }
}

fn sheet_obj(i: &sch::Item, origins: bool) -> Obj {
    let key = match &i.kind {
        _ if origins => came_from(&i.origin),
        sch::Kind::Component(c) if !c.unique_id.is_empty() => Some(format!("{}/{}", c.unique_id, c.part)),
        _ => None,
    };
    Obj { id: i.id, key, same: hash(&sch::Item { id: Id(0), origin: None, ..i.clone() }), kind: coppercraft_vcs::sch_object(&i.kind) }
}

/// The embedded boards, tables, unions and tuning patterns of a board; members go by `to`.
fn others(b: &Board, to: impl Fn(Id) -> Id, origins: bool) -> Vec<Obj> {
    let obj = |id, same, kind| Obj { id, key: None, same, kind };
    let arrays = b.arrays.iter().map(|x| obj(x.id, hash(&pcb::EmbeddedBoard { id: Id(0), ..x.clone() }), "array"));
    let tables = b.tables.iter().map(|x| obj(x.id, hash(&pcb::FabTable { id: Id(0), ..x.clone() }), "table"));
    let unions = b.unions.iter().map(|x| obj(x.id, hash(&x.members.iter().map(|m| to(*m)).collect::<BTreeSet<_>>()), "union"));
    let keys: Vec<Option<String>> = b.tunings.iter().map(|x| came_from(&x.origin).filter(|_| origins)).collect();
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for k in keys.iter().flatten() {
        *uses.entry(k.as_str()).or_default() += 1;
    }
    let tunings = b.tunings.iter().zip(&keys).map(|(x, k)| Obj {
        id: x.id,
        key: k.as_ref().filter(|k| uses.get(k.as_str()) == Some(&1)).cloned(),
        same: hash(&x.members().map(&to).collect::<BTreeSet<_>>()),
        kind: "tuning",
    });
    arrays.chain(tables).chain(unions).chain(tunings).collect()
}

/// Pairs of documents, given as file and name: those with one file, else one name. Two files of one
/// name in different folders are never a pair.
pub(crate) fn pairs(a: &[(String, String)], b: &[(String, String)]) -> Vec<(usize, usize)> {
    let apart = |x: &str, y: &str| x.to_lowercase() != y.to_lowercase() && base_name(x).eq_ignore_ascii_case(base_name(y));
    let mut out: Vec<(usize, usize)> = vec![];
    for by in [|d: &(String, String)| d.0.to_lowercase(), |d: &(String, String)| d.1.to_lowercase()] {
        for (j, y) in b.iter().enumerate() {
            if !out.iter().any(|p| p.1 == j) && let Some(i) = (0..a.len()).find(|i| !by(y).is_empty() && by(&a[*i]) == by(y) && !apart(&a[*i].0, &y.0) && !out.iter().any(|p| p.0 == *i)) {
                out.push((i, j));
            }
        }
    }
    out
}

pub(crate) fn sheet_pairs(a: &Project, b: &Project) -> Vec<(usize, usize)> {
    let names = |p: &Project| p.sheets.iter().map(|s| (s.file.clone(), s.name.clone())).collect::<Vec<_>>();
    pairs(&names(a), &names(b))
}

pub(crate) fn board_pairs(a: &Project, b: &Project) -> Vec<(usize, usize)> {
    let names = |p: &Project| p.boards.iter().map(|b| (b.file.clone(), b.name.clone())).collect::<Vec<_>>();
    pairs(&names(a), &names(b))
}

/// The id in `a` of each object of `b` that is in both. With `origins`, both are of one import and
/// an object is known by its record; otherwise by its unique id, what it is, and its place.
fn same_ids(a: &Project, b: &Project, origins: bool) -> HashMap<u64, u64> {
    let mut ids = HashMap::new();
    for (i, j) in sheet_pairs(a, b) {
        let (x, y) = (&a.sheets[i], &b.sheets[j]);
        ids.insert(y.id.0, x.id.0);
        let of = |s: &Sheet| s.items.iter().map(|i| sheet_obj(i, origins)).collect::<Vec<_>>();
        match_up(&of(x), &of(y), !origins, &mut ids);
    }
    let models = |p: &Project| p.models.iter().map(|m| Obj { id: m.id, key: None, same: hash(&(&m.name, m.sha256())), kind: "model" }).collect::<Vec<_>>();
    match_up(&models(a), &models(b), false, &mut ids);
    for (i, j) in board_pairs(a, b) {
        let (x, y) = (&a.boards[i], &b.boards[j]);
        ids.insert(y.id.0, x.id.0);
        let mut nets = Nets::default();
        let (la, lb) = (Look::new(a, x, &mut nets, origins), Look::new(b, y, &mut nets, origins));
        let free = |b: &Board, l: &Look| b.items.iter().chain(&b.shelved).map(|i| l.item(i)).collect::<Vec<_>>();
        match_up(&free(x, &la), &free(y, &lb), !origins, &mut ids);
        let parts = |b: &Board, l: &Look| b.components.iter().map(|c| l.component(c)).collect::<Vec<_>>();
        match_up(&parts(x, &la), &parts(y, &lb), !origins, &mut ids);
        match_up(&others(x, |i| i, origins), &others(y, |i| Id(ids.get(&i.0).copied().unwrap_or(i.0)), origins), true, &mut ids);
        let own: HashMap<u64, &Shared<pcb::Component>> = x.components.iter().map(|c| (c.id.0, c)).collect();
        for c in &y.components {
            if let Some(d) = ids.get(&c.id.0).and_then(|i| own.get(i)) {
                let of = |c: &pcb::Component, l: &Look| c.footprint.items.iter().map(|i| l.item(i)).collect::<Vec<_>>();
                match_up(&of(d, &la), &of(c, &lb), true, &mut ids);
            }
        }
    }
    ids
}

/// Give every object of `p` its id in `ids`, or a new one from `next`.
pub(crate) fn renumber(p: &mut Project, ids: &mut HashMap<u64, u64>, next: &mut u64) {
    number(p, |id| Id(*ids.entry(id).or_insert_with(|| { *next += 1; *next - 1 })));
    p.next_id = *next;
}

/// Give each object of `p` the id `to` has for its own, also where another names it.
pub(crate) fn number(p: &mut Project, mut to: impl FnMut(u64) -> Id) {
    each_id(p, &mut |i| *i = to(i.0));
    each_reference(p, &mut to);
    for r in p.variants.iter_mut().flat_map(|v| v.not_fitted.iter_mut().chain(&mut v.not_in_bom).chain(&mut v.not_in_pos_files).chain(&mut v.not_on_board).chain(v.overrides.iter_mut().map(|(r, _)| r))) {
        match r {
            PartRef::Part { part, .. } => *part = map_key(part, &mut to),
            PartRef::BoardPart { board_part, .. } => *board_part = to(board_part.0),
            _ => {}
        }
    }
}

/// Where each object of a design came from; a body, which has no id, by its component and place.
/// The sheets and the boards are apart, so that an id both have cannot give one the other's record.
#[derive(Default)]
struct Origins {
    sheets: HashMap<Id, Option<Origin>>,
    boards: HashMap<Id, Option<Origin>>,
    bodies: HashMap<Id, Vec<Option<Origin>>>,
}

impl Origins {
    fn of(p: &Project) -> Origins {
        let mut out = Origins::default();
        out.sheets.extend(p.sheets.iter().flat_map(|s| &s.items).map(|i| (i.id, i.origin.clone())));
        for b in &p.boards {
            out.boards.extend(b.items.iter().chain(&b.shelved).map(|i| (i.id, i.origin.clone())));
            out.boards.extend(b.tunings.iter().map(|t| (t.id, t.origin.clone())));
            for c in &b.components {
                out.boards.insert(c.id, c.origin.clone());
                out.boards.extend(c.footprint.items.iter().map(|i| (i.id, i.origin.clone())));
                out.bodies.insert(c.id, c.footprint.bodies.iter().map(|b| b.origin.clone()).collect());
            }
        }
        out
    }

    /// Point the objects of `p` at the records they are now.
    fn give(&self, p: &mut Project) {
        let now = |id: Id| self.sheets.get(&id).cloned().flatten();
        p.sheets.iter_mut().flat_map(|s| s.items.iter_mut()).for_each(|i| i.origin = now(i.id));
        let now = |id: Id| self.boards.get(&id).cloned().flatten();
        for b in &mut p.boards {
            let b = &mut **b;
            b.items.iter_mut().chain(b.shelved.iter_mut()).for_each(|i| i.origin = now(i.id));
            b.tunings.iter_mut().for_each(|t| t.origin = now(t.id));
            for c in &mut b.components {
                c.origin = now(c.id);
                c.footprint.items.iter_mut().for_each(|i| i.origin = now(i.id));
                let bodies = self.bodies.get(&c.id).filter(|v| v.len() == c.footprint.bodies.len());
                for (k, body) in c.footprint.bodies.iter_mut().enumerate() {
                    body.origin = bodies.and_then(|v| v[k].clone());
                }
            }
        }
    }
}

/// The table of a Clearance rule's gaps by object type.
const TABLE: &str = "OBJECTCLEARANCES";

/// What Altium worked a rule's impedance sizes out for ([`BASIS`]) is a note of ours, which a design
/// imported before it was kept has not. It goes with the sizes Altium has now, so all three get the
/// one of `theirs`, or of the base for a rule that is gone there, and it is never a change. Nor is
/// `All` for a scope that is empty in a rule made here, which is how the export writes it.
fn trip_of_rules(base: &mut Project, ours: &mut Project, theirs: &Project) {
    fn twin<'a>(b: Option<&'a Board>, r: &Rule) -> Option<&'a Rule> {
        let rules = || b.into_iter().flat_map(|b| &b.rules).filter(|x| x.kind() == r.kind() && x.unique_id() == r.unique_id());
        // Rules copied in Altium share one unique id, so the name goes first.
        rules().find(|x| x.name() == r.name()).or_else(|| rules().find(|_| !r.unique_id().is_empty()))
    }
    let was = base.clone();
    for p in [base, ours] {
        for b in &mut p.boards {
            let [new, old] = [theirs, &was].map(|p| p.boards.iter().find(|x| x.id == b.id).map(|x| &**x));
            let of = |r: &Rule| r.get("IMPEDANCEPROFILEDRIVEN").and_then(|_| [new, old].iter().find_map(|b| twin(*b, r)?.get(BASIS)));
            let put: Vec<(usize, String)> = b.rules.iter().enumerate().filter_map(|(k, r)| Some((k, of(r).filter(|n| r.get(BASIS) != Some(n))?.to_string()))).collect();
            for (k, note) in put {
                b.rules[k].set(BASIS, note);
            }
            let filled: Vec<(usize, Rule)> = b.rules.iter().enumerate().filter_map(|(k, r)| {
                let (full, t) = (r.clone().with_scopes(), twin(new, r)?);
                (full != *r && (full.scope1(), full.scope2()) == (t.scope1(), t.scope2())).then_some((k, full))
            }).collect();
            for (k, r) in filled {
                b.rules[k] = r;
            }
            // The export gives a rule made here the empty table that Altium always writes.
            for r in b.rules.iter_mut().filter(|r| r.get(TABLE).is_none() && twin(new, r).is_some_and(|t| t.get(TABLE) == Some(""))) {
                r.set(TABLE, "");
            }
        }
    }
}

/// A rule added or removed moves the priority of the others of its kind. When that happened on both
/// sides, all three get the numbers that go with the order of both. Nothing is done when the sides
/// have the same rules in two orders, and one of them is not the order of the base.
fn one_priority([b, o, t]: [&mut Board; 3]) {
    let of = |b: &Board, kind: &RuleKind| {
        let mut all: Vec<&Rule> = b.rules.iter().filter(|r| r.kind() == *kind).collect();
        all.sort_by_key(|r| r.priority());
        all.iter().map(|r| r.name().to_string()).collect::<Vec<_>>()
    };
    let mut kinds: Vec<RuleKind> = vec![];
    for r in &b.rules {
        if !kinds.contains(&r.kind()) {
            kinds.push(r.kind());
        }
    }
    for kind in kinds {
        let [was, here, there] = [&*b, &*o, &*t].map(|x| of(x, &kind));
        let both = |x: &[String], y: &[String]| x.iter().filter(|n| y.contains(n)).cloned().collect::<Vec<_>>();
        let twice = [&was, &here, &there].iter().any(|l| l.iter().collect::<HashSet<_>>().len() < l.len());
        if was == here || was == there || twice || [(&was, &here), (&was, &there), (&here, &there)].iter().any(|(x, y)| both(x, y) != both(y, x)) {
            continue;
        }
        // The new ones of this side come before the rule that they come before here.
        let mut all: Vec<String> = there.iter().filter(|n| here.contains(n) || !was.contains(n)).cloned().collect();
        for (k, n) in here.iter().enumerate().filter(|(_, n)| !there.contains(n) && !was.contains(n)) {
            let at = here[k + 1..].iter().find_map(|m| all.iter().position(|a| a == m)).unwrap_or(all.len());
            all.insert(at, n.clone());
        }
        for x in [&mut *b, &mut *o, &mut *t] {
            for r in x.rules.iter_mut().filter(|r| r.kind() == kind) {
                if let Some(k) = all.iter().position(|n| n == r.name()).map(|k| k as i64 + 1).filter(|k| *k != r.priority()) {
                    r.set_priority(k);
                }
            }
        }
    }
}

/// The rules of `b` in the order `like` has them, those it has not last. Which rule wins goes by its
/// priority, and a new Altium file has its rules in another order, so their order is no change.
fn one_rule_order(b: &mut Shared<Board>, like: &Board) {
    let place = |r: &Rule| like.rules.iter().position(|x| x.kind() == r.kind() && x.name() == r.name()).unwrap_or(usize::MAX);
    if !b.rules.is_sorted_by_key(place) {
        b.rules.sort_by_key(place);
    }
}

/// Put what is on the second of two nets of one name on the first, as saving and opening does: a
/// board file names the net of each object. An Altium board can have two such nets.
pub(crate) fn one_net_a_name(b: &mut Board) {
    let first: Vec<Option<NetId>> = b.nets.iter().map(|n| b.net(&n.name)).collect();
    if first.iter().enumerate().any(|(k, n)| n.is_some_and(|n| n.0 as usize != k)) {
        b.each_net(|n| *n = n.and_then(|n| first.get(n.0 as usize).copied().flatten().or(Some(n))));
    }
}

/// A part on the board whose sheet symbol is gone is read as the one of another symbol of that
/// sheet. Two parts of `side` are the same one then, and each is of the symbol it has in `ours`.
fn same_links(side: &mut Project, ours: &Project) {
    for b in &mut side.boards {
        let Some(o) = ours.boards.iter().find(|o| o.id == b.id) else { continue };
        let mut uses: HashMap<String, usize> = HashMap::new();
        b.components.iter().for_each(|c| *uses.entry(c.part.clone()).or_default() += 1);
        for c in &mut b.components {
            let last = |p: &str| p.rsplit('/').next().map(str::to_string);
            let like = o.components.iter().find(|x| x.id == c.id && x.part != c.part && x.unique_id == c.unique_id && last(&x.part) == last(&c.part));
            if let Some(o) = like.filter(|_| uses[&c.part] > 1) {
                c.part.clone_from(&o.part);
            }
        }
    }
}

/// Give each part of `ours` that has no height the one it has in `base`: a design imported before
/// heights were read has none, nor has a part made here, and that is no change anybody made.
fn give_heights(ours: &mut Project, base: &Project) {
    for b in &mut ours.boards {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        let of = |c: &pcb::Component| c.params.iter().position(|p| p.name == pcb::COMPONENT_HEIGHT);
        let heights: HashMap<Id, _> = from.components.iter().filter_map(|c| of(c).map(|at| (c.id, (at, c.params[at].clone())))).collect();
        for k in 0..b.components.len() {
            let c = &b.components[k];
            if let Some((at, h)) = heights.get(&c.id).filter(|_| of(c).is_none()) {
                let at = c.params.len().min(*at);
                b.components[k].params.insert(at, h.clone());
            }
        }
    }
}

/// Give each text of `ours` that has no box, on a board or in a footprint, the one it has in `base`:
/// a design imported before boxes were read has none, and no command here takes one away.
fn give_boxes(ours: &mut Project, base: &Project) {
    for b in &mut ours.boards {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        let texts = from.items.iter().map(|i| &**i).chain(from.components.iter().flat_map(|c| &c.footprint.items));
        let boxes: HashMap<Id, pcb::TextBox> = texts.filter_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some((i.id, t.text_box?)) } else { None }).collect();
        let lacks = |i: &pcb::Item| matches!(&i.kind, pcb::Kind::Text(t) if t.text_box.is_none()) && boxes.contains_key(&i.id);
        let give = |i: &mut pcb::Item| if let pcb::Kind::Text(t) = &mut i.kind { t.text_box = boxes.get(&i.id).copied() };
        // Only what lacks one is touched: the rest stays shared with the open design.
        if !boxes.is_empty() {
            b.items.iter_mut().filter(|i| lacks(i)).for_each(|i| give(i));
            for c in b.components.iter_mut().filter(|c| c.footprint.items.iter().any(lacks)) {
                c.footprint.items.iter_mut().filter(|i| lacks(i)).for_each(give);
            }
        }
    }
}

/// Give each text of `ours` on the boards `older` the baseline place it has in `base`: a design
/// imported before unboxed TrueType text was read from its baseline has it at the cell corner, and
/// that is no change made here.
fn give_baseline(ours: &mut Project, base: &Project, older: &[Id]) {
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        let texts = from.items.iter().map(|i| &**i).chain(from.components.iter().flat_map(|c| &c.footprint.items));
        let on: HashSet<Id> = texts.filter_map(|i| match &i.kind { pcb::Kind::Text(t) if t.on_baseline => Some(i.id), _ => None }).collect();
        if on.is_empty() {
            continue;
        }
        for i in b.items.iter_mut().filter(|i| on.contains(&i.id)) {
            if let pcb::Kind::Text(t) = &mut i.kind {
                t.on_baseline = true;
            }
        }
        for c in b.components.iter_mut() {
            for i in c.footprint.items.iter_mut().filter(|i| on.contains(&i.id)) {
                if let pcb::Kind::Text(t) = &mut i.kind {
                    t.on_baseline = true;
                }
            }
        }
    }
}

/// Give the pours of the boards `older`, imported before the smallest island and the dead copper of
/// a polygon were read, what they have of them in `base`: that is no change anybody made.
fn give_islands(ours: &mut Project, base: &Project, older: &[Id]) {
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        let read: HashMap<Id, pcb::PourSettings> = from.items.iter().filter_map(|i| if let pcb::Kind::Pour(p) = &i.kind { (p.settings.min_island.is_some() || p.settings.remove_dead).then_some((i.id, p.settings)) } else { None }).collect();
        if read.is_empty() {
            continue;
        }
        for i in b.items.iter_mut().filter(|i| read.contains_key(&i.id)) {
            let was = read[&i.id];
            if let pcb::Kind::Pour(p) = &mut i.kind {
                p.settings.min_island = p.settings.min_island.or(was.min_island);
                p.settings.remove_dead |= was.remove_dead;
            }
        }
    }
}

/// [`give_islands`] for which tracks have settings of their own in the file.
fn give_own(ours: &mut Project, base: &Project, older: &[Id]) {
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        if let Some(from) = base.boards.iter().find(|x| x.id == b.id && !x.own_settings.is_empty()) {
            b.own_settings.clone_from(&from.own_settings);
        }
    }
}

/// [`give_islands`] for the length tuning patterns whose copper is still as it was imported.
fn give_tunings(ours: &mut Project, base: &Project, older: &[Id]) {
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id && !x.tunings.is_empty()) else { continue };
        let was: HashMap<Id, &pcb::Item> = from.items.iter().map(|i| (i.id, &**i)).collect();
        let whole: HashSet<Id> = b.items.iter().filter(|i| b.tuning_of(i.id).is_none() && was.get(&i.id).is_some_and(|w| w.kind == i.kind && w.net == i.net)).map(|i| i.id).collect();
        let read: Vec<_> = from.tunings.iter().filter(|t| t.members().all(|m| whole.contains(&m))).cloned().collect();
        b.tunings.extend(read);
    }
}

/// [`give_islands`] for the dimensions, none of which were read.
fn give_dimensions(ours: &mut Project, base: &Project, older: &[Id]) {
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        let have: HashSet<Id> = b.items.iter().map(|i| i.id).collect();
        b.items.extend(from.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Dimension(_)) && !have.contains(&i.id)).cloned());
    }
}

/// [`give_islands`] for the teardrops, which were read as plain copper. In a part only those that are
/// still the record they came from: a footprint put in its place since can have the same ids.
fn give_teardrops(ours: &mut Project, base: &Project, older: &[Id]) {
    let of = |i: &pcb::Item, is: pcb::RegionKind| matches!(&i.kind, pcb::Kind::Region { kind, .. } if *kind == is);
    let mark = |i: &mut pcb::Item| if let pcb::Kind::Region { kind, .. } = &mut i.kind { *kind = pcb::RegionKind::Teardrop };
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        let read: HashSet<Id> = from.items.iter().filter(|i| of(i, pcb::RegionKind::Teardrop)).map(|i| i.id).collect();
        b.items.iter_mut().filter(|i| read.contains(&i.id) && of(i, pcb::RegionKind::Copper)).for_each(|i| mark(i));
        for src in &from.components {
            let drops: Vec<_> = src.footprint.items.iter().filter(|i| i.origin.is_some() && of(i, pcb::RegionKind::Teardrop)).collect();
            if drops.is_empty() {
                continue;
            }
            let Some(c) = b.components.iter_mut().find(|c| c.id == src.id) else { continue };
            c.footprint.items.iter_mut().filter(|i| of(i, pcb::RegionKind::Copper) && drops.iter().any(|d| d.id == i.id && d.origin == i.origin)).for_each(mark);
        }
    }
}

/// [`give_islands`] for the locks of tracks, arcs, vias, fills and polygons.
fn give_locks(ours: &mut Project, base: &Project, older: &[Id]) {
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id && !x.locked.is_empty()) else { continue };
        let ids: Vec<Id> = from.locked.iter().map(|l| l.id).collect();
        b.set_locked_all(&ids, true);
    }
}

/// [`give_islands`] for the copper of shape based and hatched pours, and the regions kept only in
/// ShapeBasedRegions6.
fn give_shape_pour(ours: &mut Project, base: &Project, older: &[Id]) {
    let shape = |i: &pcb::Item| i.origin.as_ref().is_some_and(|o| o.stream == "ShapeBasedRegions6");
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        let mut added = HashSet::new();
        let more: Vec<_> = from.items.iter().filter(|i| shape(i) && !b.items.iter().any(|x| x.id == i.id)).cloned().collect();
        for i in more {
            added.insert(i.id);
            b.items.push(i);
        }
        for c in &from.components {
            let Some(k) = b.components.iter().position(|x| x.id == c.id) else { continue };
            let more: Vec<_> = c.footprint.items.iter().filter(|i| shape(i) && !b.components[k].footprint.items.iter().any(|x| x.id == i.id)).cloned().collect();
            for i in more {
                added.insert(i.id);
                b.components[k].footprint.items.push(i);
            }
        }
        if !added.is_empty() {
            let have: HashSet<Id> = b.keepout_kinds.iter().map(|k| k.id).collect();
            b.keepout_kinds.extend(from.keepout_kinds.iter().filter(|k| added.contains(&k.id) && !have.contains(&k.id)).cloned());
        }
        for i in b.items.iter_mut() {
            if !matches!(&i.kind, pcb::Kind::Pour(p) if p.fill.is_empty()) {
                continue;
            }
            let Some(w) = from.items.iter().find(|x| x.id == i.id) else { continue };
            if let (pcb::Kind::Pour(p), pcb::Kind::Pour(q)) = (&mut i.kind, &w.kind) {
                p.fill.clone_from(&q.fill);
                p.poured = q.poured;
            }
        }
        let n = b.cutouts.len();
        if n < from.cutouts.len() && from.cutouts[..n] == b.cutouts[..] {
            b.cutouts.extend_from_slice(&from.cutouts[n..]);
        }
    }
}

/// [`give_islands`] for the parameters of parts that were not read from PrimitiveParameters.
fn give_part_params(ours: &mut Project, base: &Project, older: &[Id]) {
    for b in ours.boards.iter_mut().filter(|b| older.contains(&b.id)) {
        let Some(from) = base.boards.iter().find(|x| x.id == b.id) else { continue };
        for c in &mut b.components {
            let Some(src) = from.components.iter().find(|x| x.id == c.id) else { continue };
            let missing: Vec<_> = src.params.iter().filter(|p| !c.params.iter().any(|q| q.name.eq_ignore_ascii_case(&p.name))).cloned().collect();
            c.params.extend(missing);
        }
    }
}

/// A board imported before inner pours were put first ([`inner_first`]) has the pour order of the
/// file, as has one where somebody chose that again. That is no change made here or in Altium, so
/// the imports made now get the order of ours.
fn keep_pour_order(ours: &Board, base: &mut Board, theirs: Option<&mut Board>) {
    let orders = |b: &Board| -> HashMap<Id, u32> { b.items.iter().filter_map(|i| if let pcb::Kind::Pour(p) = &i.kind { Some((i.id, p.order)) } else { None }).collect() };
    let (have, read) = (orders(ours), orders(base));
    if read.iter().all(|(id, n)| have.get(id).is_none_or(|h| h == n)) {
        return;
    }
    let give = |b: &mut Board| for i in &mut b.items {
        let n = have.get(&i.id).copied();
        if let (Some(n), pcb::Kind::Pour(p)) = (n, &mut i.kind) {
            // Without the hash, which has the order in it, for `adopt` to make again.
            (p.order, p.poured) = (n, 0);
        }
    };
    // Those of each layer in turn, without the ones deleted here.
    let fill = |b: &Board| {
        let mut v: Vec<(String, Id)> = pour_ids(b).into_iter().filter(|id| have.contains_key(id)).filter_map(|id| b.items.iter().find_map(|i| if let pcb::Kind::Pour(p) = &i.kind { (i.id == id).then(|| (format!("{:?}", p.layer), id)) } else { None })).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    };
    let mut now = base.clone();
    now.items.retain(|i| !matches!(i.kind, pcb::Kind::Pour(_)) || have.contains_key(&i.id));
    give(&mut now);
    if !inner_first(&mut now) || fill(&now) != fill(base) {
        return;
    }
    for b in theirs.into_iter().filter(|t| orders(t) == read).chain([base]) {
        give(b);
        adopt(b);
    }
}

/// Give the boards of `ours` the pad, polygon and differential pair classes their files had, where
/// it has none of a kind: it was imported before those were read, as no command here deletes one.
/// Their members follow what was renamed or deleted here since.
fn unread_classes(ours: &mut Project, base: &Project) {
    fn fill<T: Clone>(have: &mut Vec<T>, file: &[T]) -> bool {
        let unread = have.is_empty() && !file.is_empty();
        if unread {
            have.extend_from_slice(file);
        }
        unread
    }
    for (i, j) in board_pairs(ours, base) {
        let was = &base.boards[j];
        let mut b = (*ours.boards[i]).clone();
        let (pads, polygons, pairs) = (fill(&mut b.pad_classes, &was.pad_classes), fill(&mut b.polygon_classes, &was.polygon_classes), fill(&mut b.pair_classes, &was.pair_classes));
        if pads {
            // The component classes have followed already.
            let parts = std::mem::take(&mut b.component_classes);
            b.follow_components(was);
            b.component_classes = parts;
        }
        if polygons {
            b.follow_polygons(was);
        }
        if pads || polygons || pairs {
            ours.boards[i] = b.into();
        }
    }
}

/// Where an object is in `p`.
fn position(p: &Project, id: Id) -> Option<Point> {
    let on_board = |b: &Shared<pcb::Board>| Some(b.items.iter().chain(&b.shelved).find(|i| i.id == id)?.kind.anchor());
    let on_sheet = |s: &Shared<sch::Sheet>| Some(s.items.iter().find(|i| i.id == id)?.kind.anchor());
    p.boards.iter().find_map(on_board).or_else(|| p.sheets.iter().find_map(on_sheet))?
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// What an object of `p` is in words: "Via on GND".
pub(crate) fn object_words(p: &Project, id: Id) -> String {
    for b in &p.boards {
        if let Some(i) = b.items.iter().chain(&b.shelved).find(|i| i.id == id) {
            let kind = capital(coppercraft_vcs::pcb_object(&i.kind));
            let net = match &i.kind { pcb::Kind::Pour(p) => p.net.or(i.net), _ => i.net };
            return match net.and_then(|n| b.net_name(n)) { Some(n) => format!("{kind} on {n}"), None => kind };
        }
    }
    for s in &p.sheets {
        if let Some(i) = s.items.iter().find(|i| i.id == id) {
            return format!("{} on {}", capital(&coppercraft_vcs::sch_object(&i.kind).replace('_', " ")), s.name);
        }
    }
    String::new()
}

/// Give the three designs one set of ids, ours, and theirs' records. `base` and `theirs` are
/// imports made now; the error says why they cannot be compared with `ours`. For `exports` and
/// `from_export` see [`start_from`]. With `mine`, a document that cannot be told from one made
/// here is kept beside it as another.
pub fn line_up(ours: &Project, mut base: Project, mut theirs: Project, exports: &[Export], from_export: Option<bool>, mine: bool) -> Result<Sides, String> {
    let sheets: Vec<_> = sheet_pairs(ours, &base).into_iter().map(|(i, j)| (i, ours.sheets[i].imported, base.sheets[j].imported)).collect();
    let boards: Vec<_> = board_pairs(ours, &base).into_iter().map(|(i, j)| (i, ours.boards[i].imported, base.boards[j].imported)).collect();
    let otherwise = sheets.iter().find_map(|s| sheet_read_otherwise(s.1, &base)).or_else(|| boards.iter().find_map(|b| board_read_otherwise(b.1, &base)));
    if let Some(why) = otherwise {
        return Err(why);
    }
    let mut ours = ours.clone();
    for (i, j) in sheet_pairs(&ours, &base) {
        if (1..SPECIAL_REV).contains(&ours.sheets[i].imported) {
            sheet_specials(&mut ours.sheets[i], &base.sheets[j], &base);
        }
    }
    for (i, j) in board_pairs(&ours, &base) {
        if (1..PART_PARAMS_REV).contains(&ours.boards[i].imported) {
            board_specials(&mut ours.boards[i], &base.boards[j]);
        }
    }
    let older = |rev| boards.iter().filter(|b| b.1 != 0 && b.1 < rev).map(|b| ours.boards[b.0].id).collect::<Vec<Id>>();
    let (islands, tuned, undimensioned) = (older(ISLANDS_REV), older(TUNING_REV), older(DIMENSION_REV));
    let (part_params, shape_pour, plain, baseline) = (older(PART_PARAMS_REV), older(SHAPE_POUR_REV), older(TEARDROP_REV), older(BASELINE_REV));
    let unlocked = older(LOCK_REV);
    // Before the names: only a document made here has no import of its own.
    sheets.into_iter().for_each(|(i, _, now)| ours.sheets[i].imported = now);
    boards.into_iter().for_each(|(i, _, now)| ours.boards[i].imported = now);
    let wrote = altium_names::Wrote::new(exports);
    let aside = altium_names::as_exported(&mut ours, &theirs, Some(&wrote), mine)?;
    let (names, moved) = altium_names::between(&base, &theirs)?;
    altium_names::rename(&mut ours, &names);
    altium_names::rename(&mut base, &names);
    if let Some(why) = altium_names::made_twice(&ours, &theirs, &names, &wrote, &sheet_pairs(&ours, &theirs), &board_pairs(&ours, &theirs)) {
        return Err(why);
    }
    let exports: Vec<Export> = exports.iter().map(|e| e.renamed(&names).without(&aside)).collect();
    // As read now: a board imported before these were kept has none, which is no change made here.
    for (i, j) in board_pairs(&ours, &base) {
        if ours.boards[i].not_held != base.boards[j].not_held {
            ours.boards[i].not_held.clone_from(&base.boards[j].not_held);
        }
    }
    // A level that a check has anyway is no line of Altium's file.
    ours.params.retain(|p| !is_stock(p));
    for p in [&mut base, &mut ours, &mut theirs] {
        coppercraft_connect::variants::load(p);
        p.boards.iter_mut().for_each(|b| one_net_a_name(b));
    }
    // A document made here that came back in Altium's files is one of theirs from now on.
    for (i, j) in sheet_pairs(&ours, &theirs) {
        if ours.sheets[i].imported == 0 {
            ours.sheets[i].imported = theirs.sheets[j].imported;
        }
    }
    for (i, j) in board_pairs(&ours, &theirs) {
        if ours.boards[i].imported == 0 {
            ours.boards[i].imported = theirs.boards[j].imported;
        }
    }
    let mut next = ours.next_id.max(1);
    let mut uses: HashMap<Id, usize> = HashMap::new();
    each_id(&mut ours, &mut |i| {
        next = next.max(i.0 + 1);
        *uses.entry(*i).or_default() += 1;
    });
    // A footprint from a library has the ids it has there, which other objects can have too.
    for i in ours.boards.iter_mut().flat_map(|b| b.components.iter_mut()).flat_map(|c| c.footprint.items.iter_mut()) {
        if uses[&i.id] > 1 {
            (i.id, next) = (Id(next), next + 1);
        }
    }
    // What was sent and is not here any more keeps its id too.
    next = exports.iter().map(Export::next).fold(next, u64::max);
    let mut ids = same_ids(&ours, &base, true);
    renumber(&mut base, &mut ids, &mut next);
    let Start { mut ids, asks, drawn, unsure } = start_from(&exports, from_export, &ours, &mut base, &theirs, |base| same_ids(base, &theirs, false), &mut next);
    give_heights(&mut ours, &base);
    give_boxes(&mut ours, &base);
    give_baseline(&mut ours, &base, &baseline);
    give_islands(&mut ours, &base, &islands);
    give_own(&mut ours, &base, &tuned);
    give_tunings(&mut ours, &base, &tuned);
    give_dimensions(&mut ours, &base, &undimensioned);
    give_part_params(&mut ours, &base, &part_params);
    give_shape_pour(&mut ours, &base, &shape_pour);
    give_teardrops(&mut ours, &base, &plain);
    give_locks(&mut ours, &base, &unlocked);
    unread_classes(&mut ours, &base);
    altium_twins::find(&ours, &base, &theirs, &mut ids);
    let asks: Vec<Ask> = asks.into_iter().map(|(here, there)| Ask {
        id: here,
        object: object_words(&ours, here),
        here: position(&ours, here).map(coppercraft_vcs::place_text).unwrap_or_default(),
        there: position(&theirs, there).map(coppercraft_vcs::place_text).unwrap_or_default(),
        document: false,
    }).collect();
    let documents: Vec<(Id, String)> = theirs.sheets.iter().map(|s| (s.id, format!("sheet {}", s.name))).chain(theirs.boards.iter().map(|b| (b.id, format!("board {}", b.name)))).chain([(Id(0), "the project file".to_string())]).collect();
    let document = |j: usize| Ask { id: documents[j].0, object: documents[j].1.clone(), here: String::new(), there: String::new(), document: true };
    let (likely, unsure): (Vec<_>, Vec<_>) = unsure.into_iter().partition(|u| u.1);
    let asks = asks.into_iter().chain(likely.into_iter().map(|u| document(u.0))).collect();
    let unsure = unsure.into_iter().map(|u| document(u.0)).collect();
    renumber(&mut theirs, &mut ids, &mut next);
    for p in [&mut base, &mut theirs] {
        same_links(p, &ours);
    }
    let origins = Origins::of(&theirs);
    origins.give(&mut base);
    origins.give(&mut ours);
    ours.next_id = next;
    altium_twins::one_way_round(&base, &mut theirs);
    let echoed = altium_twins::unecho(&ours, &mut base, &mut theirs);
    trip_of_rules(&mut base, &mut ours, &theirs);
    for b in &mut base.boards {
        if let Some(like) = ours.boards.iter().find(|x| x.id == b.id) {
            let there = theirs.boards.iter_mut().find(|x| x.id == like.id);
            keep_pour_order(like, b, there.map(|x| &mut **x));
        }
    }
    for b in base.boards.iter_mut().chain(&mut theirs.boards) {
        if let Some(like) = ours.boards.iter().find(|x| x.id == b.id) {
            one_rule_order(b, like);
        }
    }
    for b in &mut base.boards {
        let [o, t] = [&mut ours, &mut theirs].map(|p| p.boards.iter_mut().find(|x| x.id == b.id));
        if let (Some(o), Some(t)) = (o, t) {
            one_priority([&mut **b, &mut **o, &mut **t]);
        }
    }
    // What the import knows nothing of is not a difference.
    for p in [&mut base, &mut theirs] {
        (p.libraries, p.logo, p.templates, p.stamp) = (ours.libraries.clone(), ours.logo.clone(), ours.templates.clone(), ours.stamp.clone());
        p.change_orders = ours.change_orders.clone();
        p.logo_missing = ours.logo_missing;
    }
    let mut quiet = altium_twins::quiet(&base, &ours);
    altium_twins::written_values(&mut quiet, &echoed);
    let called = altium_names::called([&base, &ours, &theirs], &theirs);
    let left = left_there(&quiet);
    Ok(Sides { left, base, ours, theirs, quiet, asks, unsure, drawn, called, moved })
}

// ---------------------------------------------------------------- both together

/// What variant `v` says of the parts that every one of `all` has. Of the others it can say
/// nothing, and what a part was called when it was said is no matter.
pub(crate) fn variant_says(v: &StoredVariant, all: &[&Project]) -> BTreeSet<String> {
    let on_sheet = |p: &Project, id: Id| p.sheets.iter().flat_map(|s| &s.items).any(|i| i.id == id && matches!(i.kind, sch::Kind::Component(_)));
    let on_board = |p: &Project, id: Id| p.boards.iter().flat_map(|b| &b.components).any(|c| c.id == id);
    let board = |id: Id| all.iter().all(|p| on_board(p, id)).then(|| format!("board {}", id.0));
    let key = |r: &PartRef| match r {
        PartRef::Part { part, .. } if part.rsplit('/').next()?.split(':').next()?.parse().is_ok_and(|i| all.iter().all(|p| on_sheet(p, Id(i)))) => Some(part.clone()),
        // One that is gone from the sheets can still be on the board, and Altium's file means that one.
        PartRef::Part { part, .. } => board(all.iter().flat_map(|p| &p.boards).flat_map(|b| &b.components).find(|c| c.part == *part)?.id),
        PartRef::BoardPart { board_part, .. } => board(*board_part),
        PartRef::Name { .. } => None,
        PartRef::Legacy(name) => Some(format!("name {name}")),
    };
    let set = v.overrides.iter().filter_map(|(r, x)| Some(format!("{} {} = {}", key(r)?, x.name, x.value)));
    v.not_fitted.iter().filter_map(|r| Some(format!("{} not fitted", key(r)?))).chain(set).collect()
}

/// The designator of the part a line of [`variant_says`] is of.
fn part_said(p: &Project, line: &str) -> String {
    let id = |s: &str| s.rsplit('/').next()?.split(':').next()?.parse().ok().map(Id);
    let mut words = line.split(' ');
    let (first, second) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let on_board = || p.boards.iter().flat_map(|b| &b.components).find(|c| Some(c.id) == id(second)).map(|c| c.designator.clone());
    let on_sheet = p.sheets.iter().flat_map(|s| &s.items).filter(|i| Some(i.id) == id(first)).find_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None });
    on_sheet.or_else(on_board).unwrap_or_else(|| "a part".into())
}

/// The variants of both sides. Which one is shown is not in Altium's files.
fn variants([b, o, t]: [&Project; 3], clashes: &mut Vec<String>) -> Vec<StoredVariant> {
    #[derive(Clone)]
    struct Said(StoredVariant, BTreeSet<String>);
    impl PartialEq for Said {
        fn eq(&self, other: &Said) -> bool {
            self.1 == other.1
        }
    }
    // One side deleted a part, and the other says something new of it.
    for (x, y, gone, changed) in [(o, t, "in Altium", "here"), (t, o, "here", "in Altium")] {
        for v in &x.variants {
            let lost = |v: &StoredVariant| &variant_says(v, &[x, b]) - &variant_says(v, &[x, b, y]);
            let was = b.variants.iter().find(|w| w.name == v.name).map(lost).unwrap_or_default();
            let parts: BTreeSet<String> = lost(v).symmetric_difference(&was).map(|s| part_said(b, s)).collect();
            clashes.extend(parts.into_iter().map(|part| format!("{part} removed {gone}, what variant {} says of it changed {changed}", v.name)));
        }
    }
    let of = |p: &Project| p.variants.iter().map(|v| Said(v.clone(), variant_says(v, &[p]))).collect::<Vec<_>>();
    let mut out: Vec<StoredVariant> = named(&of(b), &of(o), &of(t), "variant", |v| v.0.name.clone(), clashes).into_iter().map(|v| v.0).collect();
    let shown = |p: &Project| p.variants.iter().find(|v| v.active).map(|v| v.name.clone());
    let shown = if shown(o) == shown(b) { shown(t) } else { shown(o) };
    out.iter_mut().for_each(|v| v.active = Some(&v.name) == shown.as_ref());
    out
}

/// A part deleted from the sheets but not from the board is a part of the board alone in Altium's
/// files, and so in `p`. What the variants of `ours` say of it goes on being said of that one.
fn on_the_board(p: &mut Project, ours: &Project) {
    let now: HashMap<Id, &str> = p.boards.iter().flat_map(|b| &b.components).map(|c| (c.id, c.part.as_str())).collect();
    let alone: HashMap<&str, Id> = ours.boards.iter().flat_map(|b| &b.components).filter(|c| !c.part.is_empty() && now.get(&c.id) == Some(&"")).map(|c| (c.part.as_str(), c.id)).collect();
    for r in p.variants.iter_mut().flat_map(|v| v.not_fitted.iter_mut().chain(v.overrides.iter_mut().map(|(r, _)| r))) {
        if let PartRef::Part { part, was } = r && let Some(id) = alone.get(part.as_str()) {
            *r = PartRef::BoardPart { board_part: *id, was: was.clone() };
        }
    }
}

/// Merge two lists of named things changed from `base`.
fn named<T: Clone + PartialEq>(base: &[T], ours: &[T], theirs: &[T], what: &str, name: impl Fn(&T) -> String, clashes: &mut Vec<String>) -> Vec<T> {
    let find = |v: &[T], n: &str| v.iter().find(|x| name(x) == n).cloned();
    let mut seen = HashSet::new();
    let mut out = vec![];
    for n in ours.iter().chain(theirs).map(&name) {
        if !seen.insert(n.clone()) {
            continue;
        }
        let (b, o, t) = (find(base, &n), find(ours, &n), find(theirs, &n));
        if o != t && b != o && b != t {
            clashes.push(format!("{what} {n}"));
        }
        out.extend(if b == o { t } else { o });
    }
    out
}

/// A document of each design by id: ours first, in its order, then those only theirs has.
fn documents<'a, T: Clone + PartialEq>(s: [&'a [Shared<T>]; 3], id: impl Fn(&T) -> Id) -> Vec<[Option<&'a Shared<T>>; 3]> {
    let mut seen = HashSet::new();
    let find = |v: &'a [Shared<T>], i: Id| v.iter().find(|x| id(x) == i);
    s[1].iter().chain(s[2]).map(|d| id(d)).filter(|i| seen.insert(*i)).map(|i| s.map(|v| find(v, i))).collect()
}

/// The document to have when one side alone changed it. `Err` when both did, or when one changed
/// what the other removed (then with that clash).
fn one_side<T: Clone + PartialEq>([b, o, t]: [Option<&Shared<T>>; 3], what: &str) -> Result<Option<Shared<T>>, Option<String>> {
    if b == o {
        return Ok(t.cloned());
    }
    if b == t || o == t {
        return Ok(o.cloned());
    }
    Err(match (o, t) {
        (None, _) => Some(format!("{what} was removed here and changed in Altium")),
        (_, None) => Some(format!("{what} was changed here and removed in Altium")),
        _ => None,
    })
}

/// Fills follow the copper around them, so two that differ are no clash: where one side only
/// filled a pour again, it is as in the base, and the other's stands.
fn settle_fills(base: &Board, side: &mut Board, other: &Board) {
    fn pours(b: &Board) -> HashMap<Id, &pcb::Item> {
        b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pour(_))).map(|i| (i.id, &**i)).collect()
    }
    let bare = |b: &Board, i: &pcb::Item| {
        let mut i = i.clone();
        let mut nets = vec![];
        i.each_net(|n| nets.push(n.take().and_then(|n| b.net_name(n)).map(str::to_string)));
        if let pcb::Kind::Pour(p) = &mut i.kind {
            (p.fill, p.poured) = (Default::default(), 0);
        }
        (i, nets)
    };
    let (was, others) = (pours(base), pours(other));
    let mut put = vec![];
    for (k, i) in side.items.iter().enumerate() {
        if let (Some(b), Some(o), pcb::Kind::Pour(p)) = (was.get(&i.id), others.get(&i.id), &i.kind)
            && let (pcb::Kind::Pour(pb), pcb::Kind::Pour(po)) = (&b.kind, &o.kind)
            && p.fill != pb.fill && *po != *pb && bare(side, i) == bare(base, b)
        {
            put.push((k, pb.fill.clone(), pb.poured));
        }
    }
    for (k, fill, poured) in put {
        if let pcb::Kind::Pour(p) = &mut side.items[k].kind {
            (p.fill, p.poured) = (fill, poured);
        }
    }
}

/// A clash in plain words: the object as the lists of changes put it, from both sides.
fn clash(id: Option<u64>, said: &str, here: &[Change], there: &[Change]) -> String {
    let of = |v: &[Change]| id.and_then(|id| v.iter().find(|c| c.id == Some(Id(id)))).map(|c| c.summary.clone());
    match (of(here), of(there)) {
        (Some(o), Some(t)) if o == t => o,
        (Some(o), Some(t)) => format!("{o} here, {t} in Altium"),
        _ => said.replace("on our side", "here").replace("on theirs", "in Altium"),
    }
}

/// Sheets draw in list order. Compared, items go by id, so that a new one in the middle is not a
/// change of every item after it.
fn by_id(s: &Sheet) -> Sheet {
    let mut s = s.clone();
    s.items.sort_by_key(|i| i.id);
    s
}

/// Both sets of changes in one design.
pub fn together(s: &Sides, here: &[Change], there: &[Change]) -> Result<Both, String> {
    let (b, t, differ) = altium_twins::settle(s);
    let (b, o, t) = (&b, &s.ours, &t);
    let mut p = o.clone();
    let twin = |i: &Id| here.iter().find(|c| c.id == Some(*i)).map_or_else(|| "something new".into(), |c| c.summary.clone());
    let mut clashes: Vec<String> = differ.iter().map(|i| format!("{} on both sides, but not the same", twin(i))).collect();
    let err = |e: coppercraft_model::file::Error| format!("the two could not be put together ({e})");
    if o.name == b.name {
        p.name.clone_from(&t.name);
    }
    p.params = named(&b.params, &o.params, &t.params, "project parameter", |x| x.name.clone(), &mut clashes);
    p.variants = variants([b, o, t], &mut clashes);
    p.harness_types = named(&b.harness_types, &o.harness_types, &t.harness_types, "harness type", |x| x.name.clone(), &mut clashes);
    // Read from the board's file, so what is there now counts.
    p.net_names.clone_from(&t.net_names);
    let have: HashSet<Id> = o.models.iter().map(|m| m.id).collect();
    let more: Vec<Model> = t.models.iter().filter(|m| !have.contains(&m.id)).cloned().collect();
    if !more.is_empty() {
        p.models.extend(more);
    }
    if t.images.keys().any(|k| !o.images.contains_key(k)) {
        p.images.extend(t.images.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    p.sheets.clear();
    for d in documents([&b.sheets, &o.sheets, &t.sheets], |d| d.id) {
        let name = d.iter().flatten().next().map_or("", |x| s.called.get(&x.id).unwrap_or(&x.name));
        match one_side(d, &format!("sheet {name}")) {
            Ok(one) => p.sheets.extend(one),
            Err(Some(why)) => clashes.push(why),
            Err(None) => {
                let [Some(sb), Some(so), Some(st)] = d else { continue };
                let before = clashes.len();
                let bare = |s: &Sheet| Sheet { items: vec![], ..s.clone() };
                let head = heads([&bare(sb), &bare(so), &bare(st)], &format!("sheet {name}"), &["items", "imported"], &mut clashes)?;
                let text = |s: &Sheet| write_sheet(&by_id(&Sheet { items: s.items.clone(), ..head.clone() })).map_err(err);
                let order = altium_order::joined([sb, so, st]);
                if order.is_none() {
                    clashes.push(format!("the drawing order of sheet {name}"));
                }
                let m = merge_prefer(&text(sb)?, &text(so)?, &text(st)?, None);
                if m.conflicts.is_empty() && clashes.len() == before {
                    let mut new = read_sheet(&m.text).map_err(err)?;
                    let place: HashMap<Id, usize> = order.into_iter().flatten().enumerate().map(|(k, i)| (i, k)).collect();
                    new.items.sort_by_key(|i| place.get(&i.id).copied());
                    p.sheets.push(new.into());
                }
                clashes.extend(m.conflicts.iter().zip(&m.ids).map(|(c, id)| if id.is_none() { format!("sheet {name}: {}", clash(None, c, here, there)) } else { clash(*id, c, here, there) }));
            }
        }
    }
    altium_twins::as_in_the_files(&mut p, s);
    p.boards.clear();
    for d in documents([&b.boards, &o.boards, &t.boards], |d| d.id) {
        let name = d.iter().flatten().next().map_or("", |x| s.called.get(&x.id).unwrap_or(&x.name));
        match one_side(d, &format!("board {name}")) {
            Ok(one) => p.boards.extend(one),
            Err(Some(why)) => clashes.push(why),
            Err(None) => {
                let [Some(bb), Some(bo), Some(bt)] = d else { continue };
                // Edge by edge or layer by layer, two changes can make a shape neither side had.
                let whole = [(bb.outline != bo.outline && bb.outline != bt.outline && bo.outline != bt.outline, "outline"), (bb.cutouts != bo.cutouts && bb.cutouts != bt.cutouts && bo.cutouts != bt.cutouts, "cutouts"), (bb.stack != bo.stack && bb.stack != bt.stack && bo.stack != bt.stack, "layer stack")];
                let whole: Vec<String> = whole.into_iter().filter(|w| w.0).map(|w| format!("the {} of {name}", w.1)).collect();
                if !whole.is_empty() {
                    clashes.extend(whole);
                    continue;
                }
                let before = clashes.len();
                let bare = |b: &Board| Board { id: b.id, name: b.name.clone(), file: b.file.clone(), schematic_constraints: b.schematic_constraints.clone(), imported: b.imported, stackup: b.stackup.clone(), layer_pairs: b.layer_pairs.clone(), not_held: b.not_held.clone(), ..Default::default() };
                let head = heads([&bare(bb), &bare(bo), &bare(bt)], &format!("board {name}"), &["nets", "imported"], &mut clashes)?;
                let with = |b: &Board| Board { name: head.name.clone(), file: head.file.clone(), schematic_constraints: head.schematic_constraints.clone(), imported: head.imported, stackup: head.stackup.clone(), layer_pairs: head.layer_pairs.clone(), not_held: head.not_held.clone(), ..b.clone() };
                let (bb, mut so, mut st) = (&with(bb), with(bo), with(bt));
                settle_fills(bb, &mut so, bt);
                settle_fills(bb, &mut st, &so);
                let m = merge_prefer(&write_board(bb).map_err(err)?, &write_board(&so).map_err(err)?, &write_board(&st).map_err(err)?, None);
                if m.conflicts.is_empty() && clashes.len() == before {
                    let mut new = read_board(&m.text).map_err(err)?;
                    // The merge forgets which schematic part a new part is, as branches can use one
                    // id for two. Here they cannot.
                    let part: HashMap<Id, &String> = bo.components.iter().chain(&bt.components).map(|c| (c.id, &c.part)).collect();
                    for c in new.components.iter_mut().filter(|c| c.part.is_empty()) {
                        if let Some(was) = part.get(&c.id).filter(|w| !w.is_empty()) {
                            c.part.clone_from(was);
                        }
                    }
                    p.boards.push(new.into());
                }
                clashes.extend(m.conflicts.iter().zip(&m.ids).map(|(c, id)| if id.is_none() { format!("board {name}: {}", clash(None, c, here, there)) } else { clash(*id, c, here, there) }));
            }
        }
    }
    // Each document is Altium's now, as this importer reads it, also one that was made here.
    for d in &mut p.sheets {
        if let Some(n) = t.sheets.iter().find(|t| t.id == d.id).map(|t| t.imported).filter(|n| *n != d.imported) {
            d.imported = n;
        }
    }
    for d in &mut p.boards {
        if let Some(n) = t.boards.iter().find(|t| t.id == d.id).map(|t| t.imported).filter(|n| *n != d.imported) {
            d.imported = n;
        }
    }
    clashes.extend(altium_net::deleted_nets([b, o, t]));
    for a in s.asks.iter().filter(|a| a.document) {
        clashes.push(format!("{} may come from the last export and was changed after it: some of what that export changed is there, and some is not", a.object));
    }
    let moved: BTreeSet<String> = s.asks.iter().filter(|a| !a.document).map(|a| twin(&a.id)).collect();
    if !moved.is_empty() {
        clashes.push(format!("{} made here went to Altium's files with an export and may have been moved there: {}", if moved.len() == 1 { "one object" } else { "objects" }, moved.into_iter().collect::<Vec<_>>().join(", ")));
    }
    on_the_board(&mut p, o);
    p.altium.clone_from(&t.altium);
    let mut seen = HashSet::new();
    clashes.retain(|c| seen.insert(c.clone()));
    if clashes.is_empty() {
        altium_net::check(s, &p)?;
    }
    Ok(Both { project: p, clashes, removed: s.removed(here) })
}

// ---------------------------------------------------------------- in a few words

fn many(object: &str) -> String {
    match object {
        "bus" => "buses".into(),
        "bus_entry" => "bus entries".into(),
        "no_erc" => "no-ERC markers".into(),
        o => format!("{}s", o.replace('_', " ")),
    }
}

/// What changed from `a` to `b`, shortest first to read: parts one by one, the rest counted by
/// what it is and the net or sheet it is on.
pub fn rows(a: &Project, b: &Project) -> (Vec<Change>, Vec<String>) {
    let mut changes = diff(a, b);
    changes.extend(rest(a, b, &changes));
    let lines = lines(a, b, changes.iter());
    (changes, lines)
}

/// The rows that tell of `changes` from `a` to `b`.
fn lines<'a>(a: &Project, b: &Project, changes: impl Iterator<Item = &'a Change>) -> Vec<String> {
    let mut nets: HashMap<Id, String> = HashMap::new();
    for board in b.boards.iter().chain(&a.boards) {
        for i in board.items.iter().chain(&board.shelved) {
            let n = match &i.kind { pcb::Kind::Pour(p) => p.net.or(i.net), _ => i.net };
            if let Some(n) = n.and_then(|n| board.net_name(n)) {
                nets.entry(i.id).or_insert_with(|| n.to_string());
            }
        }
    }
    let docs: HashMap<Id, &str> = a.sheets.iter().chain(&b.sheets).map(|s| (s.id, s.name.as_str())).chain(a.boards.iter().chain(&b.boards).map(|b| (b.id, b.name.as_str()))).collect();
    let place = |c: &Change| c.id.and_then(|i| nets.get(&i)).map(String::as_str).or_else(|| docs.get(&c.doc?).copied()).unwrap_or("");
    let verb = |k: ChangeKind| match k { ChangeKind::Added => "added", ChangeKind::Removed => "removed", ChangeKind::Changed => "changed" };
    let (mut parts, mut rest) = (vec![], vec![]);
    let mut groups: BTreeMap<(&str, &str, &str), Vec<&Change>> = BTreeMap::new();
    for c in changes {
        match (c.object, c.change) {
            ("component", ChangeKind::Changed) if c.on == "sheet" => parts.push(format!("{} on {}", c.summary, place(c))),
            ("component", ChangeKind::Changed) => parts.push(c.summary.clone()),
            ("component", k) => parts.push(format!("{} {}", c.summary.split(&format!(" {}", verb(k))).next().unwrap_or(&c.summary), verb(k))),
            _ if c.id.is_none() && c.object != "net" => rest.push(c.summary.clone()),
            _ => groups.entry((c.object, verb(c.change), place(c))).or_default().push(c),
        }
    }
    for ((object, verb, place), v) in groups {
        rest.push(if let [one] = v[..] { one.summary.clone() } else { format!("{} {} {verb}{}{place}", v.len(), many(object), if place.is_empty() { "" } else { " on " }) });
    }
    parts.extend(rest);
    let mut seen = BTreeSet::new();
    parts.retain(|r| seen.insert(r.clone()));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;
    use coppercraft_model::tuning::{Lane, Tuning};

    fn track(id: u64, y: i64) -> pcb::Item {
        pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, y), b: pt(1_000_000, y), width: 100_000 } }
    }

    fn tuning(id: u64, index: u32, members: &[u64]) -> Tuning {
        Tuning {
            id: Id(id),
            origin: Some(Origin { file: "Board.PcbDoc".into(), stream: "SmartUnions".into(), index }),
            settings: Default::default(),
            lanes: vec![Lane { base: vec![], members: members.iter().map(|m| Id(*m)).collect() }],
        }
    }

    fn project(id: u64, items: &[(u64, i64)], tunings: Vec<Tuning>) -> Project {
        let board = Board { id: Id(id), name: "Board".into(), file: "Board.PcbDoc".into(), items: items.iter().map(|&(id, y)| track(id, y).into()).collect(), tunings, ..Default::default() };
        Project { boards: vec![board.into()], ..Default::default() }
    }

    #[test]
    fn tuning_ids_follow_their_origins_when_members_change() {
        let base = project(1, &[(10, 0), (11, 1_000_000), (12, 2_000_000), (13, 3_000_000)], vec![tuning(20, 0, &[10, 11]), tuning(21, 1, &[12, 13])]);
        let theirs = project(2, &[(110, 0), (111, 1_000_000), (112, 2_000_000), (113, 3_000_000)], vec![tuning(220, 1, &[112]), tuning(221, 0, &[110, 111, 113])]);
        let ids = same_ids(&base, &theirs, true);
        assert_eq!((ids.get(&220), ids.get(&221)), (Some(&21), Some(&20)));
    }

    #[test]
    fn untrusted_indexes_do_not_override_member_matches() {
        let base = project(1, &[(10, 0), (11, 1_000_000), (12, 2_000_000), (13, 3_000_000)], vec![tuning(20, 0, &[10, 11]), tuning(21, 1, &[12, 13])]);
        let theirs = project(2, &[(110, 0), (111, 1_000_000), (112, 2_000_000), (113, 3_000_000)], vec![tuning(320, 0, &[112, 113]), tuning(321, 1, &[110, 111])]);
        let ids = same_ids(&base, &theirs, false);
        assert_eq!((ids.get(&320), ids.get(&321)), (Some(&21), Some(&20)));
    }

    #[test]
    fn replaced_tuning_with_its_own_origin_does_not_take_the_deleted_id() {
        let base = project(1, &[(10, 0), (11, 1_000_000)], vec![tuning(20, 0, &[10, 11])]);
        let theirs = project(2, &[(110, 0), (111, 1_000_000)], vec![tuning(220, 2, &[110, 111])]);
        let ids = same_ids(&base, &theirs, true);
        assert_eq!((ids.get(&220), ids.get(&110), ids.get(&111)), (None, Some(&10), Some(&11)));
    }

    #[test]
    fn variant_flags_take_part_in_the_variant_comparison() {
        use coppercraft_model::variant::StoredVariant;
        let base = vec![StoredVariant { name: "Lite".into(), ..Default::default() }];
        for flag in 0..3 {
            let mut ours = base.clone();
            let r = vec![PartRef::Legacy("R1".into())];
            match flag {
                0 => ours[0].not_in_bom = r,
                1 => ours[0].not_in_pos_files = r,
                _ => ours[0].not_on_board = r,
            }
            let mut clashes = vec![];
            let picked = named(&base, &ours, &base, "variant", |v| v.name.clone(), &mut clashes);
            assert!(clashes.is_empty(), "{clashes:?}");
            assert_eq!(picked, ours, "one side's flag is kept");
            let mut theirs = base.clone();
            theirs[0].not_fitted = vec![PartRef::Legacy("R2".into())];
            let mut clashes = vec![];
            let _ = named(&base, &ours, &theirs, "variant", |v| v.name.clone(), &mut clashes);
            assert_eq!(clashes, vec!["variant Lite".to_string()], "different flags on both sides clash");
        }
    }

    /// What two sets of changes give is looked at once more, and does not stand when it lost one.
    #[test]
    fn what_is_put_together_is_checked() {
        let was = project(1, &[(10, 0), (11, 1_000_000)], vec![]);
        let theirs = project(1, &[(10, 0)], vec![]);
        let sides = |quiet: &Project| Sides { left: Default::default(), base: was.clone(), ours: was.clone(), theirs: theirs.clone(), quiet: quiet.clone(), asks: vec![], unsure: vec![], drawn: Default::default(), called: Default::default(), moved: Default::default() };
        let both = together(&sides(&was), &[], &[]).unwrap();
        assert_eq!((both.project.boards[0].items.len(), both.clashes), (1, vec![]));
        // The track that is gone in Altium was moved here, which the merge is not told.
        let why = together(&sides(&project(1, &[(10, 0), (11, 5_000_000)], vec![])), &[], &[]).err().unwrap();
        assert!(why.contains("changed here, it would be gone"), "{why}");
    }
}
