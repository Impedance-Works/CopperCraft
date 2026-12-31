//! What was made here and went to Altium's files with an export. Altium gives a via, track or text
//! no id that a later file could be searched for, so one that was moved there is known only by
//! where the export had put it. The new objects of the last exports are kept beside the copy of
//! the files the design was imported from, as an import reads them, with their ids here.

use crate::altium_merge::{Obj, board_pairs, match_up, renumber, sheet_pairs};
use crate::altium_names::{Names, as_exported, rename};
use crate::altium_twins::find;
use crate::commands::add_existing::each_id;
use coppercraft_altium_import::import;
use coppercraft_model::file::{read_board, read_sheet, write_board, write_sheet};
use coppercraft_model::pcb::{Board, Kind, NetId};
use coppercraft_model::{AltiumLink, Id, Project, sch};
use coppercraft_vcs::{pcb_object, sch_object};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How many exports of one import are remembered.
const KEPT: usize = 5;

/// One export.
#[derive(Clone, Serialize, Deserialize)]
pub struct Export {
    /// The files it wrote, as in an [`AltiumLink`].
    files: BTreeMap<String, String>,
    /// These files were seen where Altium's are.
    taken: bool,
    /// The ids that are ours; other objects in the documents have ids of their own.
    ours: Vec<u64>,
    /// The documents, with only what was new in them.
    sheets: Vec<String>,
    boards: Vec<String>,
    /// The documents as the export left them, with the ids things have here.
    #[serde(default)]
    whole_sheets: Vec<String>,
    #[serde(default)]
    whole_boards: Vec<String>,
}

fn file(link: &AltiumLink, store: &Path) -> PathBuf {
    link.folder(store).join("exports.json")
}

fn save(link: &AltiumLink, store: &Path, all: &[Export]) -> Result<(), String> {
    let text = serde_json::to_vec(all).map_err(|e| e.to_string())?;
    coppercraft_model::file::write_atomic(&file(link, store), &text).map_err(|e| e.to_string())
}

/// The exports remembered for the design behind `link`, the last one last. One whose files are now
/// where Altium's are is marked: what Altium saves there later comes from it.
pub fn exports(link: &AltiumLink, store: &Path) -> Vec<Export> {
    let mut all: Vec<Export> = std::fs::read(file(link, store)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
    let there = |e: &Export| AltiumLink { files: e.files.clone(), ..link.clone() }.differs(&link.path).is_empty();
    if let Some(e) = all.iter_mut().rev().find(|e| there(e)).filter(|e| !e.taken) {
        e.taken = true;
        // Not written, the question of `asks` comes up once more.
        let _ = save(link, store, &all);
    }
    all
}

/// Remember what is new in `p` and is in the Altium files at `main`, which an export just wrote.
pub fn remember(p: &Project, link: &AltiumLink, store: &Path, main: &Path) -> Result<(), String> {
    let mut known = p.clone();
    known.sheets.retain(|s| s.imported > 0);
    known.boards.retain(|b| b.imported > 0);
    known.sheets.iter_mut().for_each(|s| s.items.retain(|i| i.origin.is_some()));
    for b in &mut known.boards {
        b.items.retain(|i| i.origin.is_some());
        b.shelved.retain(|i| i.origin.is_some());
        b.components.retain(|c| c.origin.is_some());
    }
    let as_it_was = || AltiumLink { path: main.into(), ..link.clone() }.differs(main).is_empty();
    if link.kept(store).is_none() || known.sheets == p.sheets && known.boards == p.boards && as_it_was() {
        return Ok(());
    }
    let mut whole = import(main).map_err(|e| e.to_string())?.project;
    let mut there = whole.clone();
    let mut p = p.clone();
    as_exported(&mut p, &there, None)?;
    let p = &p;
    let mut ids: HashMap<u64, u64> = HashMap::new();
    ids.extend(sheet_pairs(&known, &there).into_iter().map(|(i, j)| (there.sheets[j].id.0, known.sheets[i].id.0)));
    ids.extend(board_pairs(&known, &there).into_iter().map(|(i, j)| (there.boards[j].id.0, known.boards[i].id.0)));
    find(p, &known, &there, &mut ids);
    let ours: Vec<u64> = ids.values().copied().collect();
    only(&mut there, |i| ids.contains_key(&i.0));
    let mut next = p.next_id.max(1);
    each_id(&mut p.clone(), &mut |i| next = next.max(i.0 + 1));
    let mut wnext = next;
    let mut wids = ids_here(p, &whole);
    renumber(&mut whole, &mut wids, &mut wnext);
    (whole.models, whole.altium) = Default::default();
    renumber(&mut there, &mut ids, &mut next);
    let text = |e: coppercraft_model::file::Error| e.to_string();
    let export = Export {
        files: there.altium.take().map(|l| l.files).unwrap_or_default(),
        taken: false,
        ours,
        sheets: there.sheets.iter().map(|s| write_sheet(s).map_err(text)).collect::<Result<_, _>>()?,
        boards: there.boards.iter().map(|b| write_board(b).map_err(text)).collect::<Result<_, _>>()?,
        whole_sheets: whole.sheets.iter().map(|s| write_sheet(s).map_err(text)).collect::<Result<_, _>>()?,
        whole_boards: whole.boards.iter().map(|b| write_board(b).map_err(text)).collect::<Result<_, _>>()?,
    };
    let mut all = exports(link, store);
    all.retain(|e| e.files != export.files);
    all.push(export);
    all.drain(..all.len().saturating_sub(KEPT));
    save(link, store, &all)
}

/// The id in `p` of each object of `there`, which an export of `p` just wrote, as far as it can
/// be told by what it is and where.
fn ids_here(p: &Project, there: &Project) -> HashMap<u64, u64> {
    let mut ids = HashMap::new();
    find(p, &Project::default(), there, &mut ids);
    // What could not be written as it is here is found by what is beside it.
    let used: HashSet<u64> = ids.values().copied().collect();
    let mine = |i: Id, kind| Obj { id: i, key: Some(i.0).filter(|i| used.contains(i)).map(|i| i.to_string()), same: 0, kind };
    let found = ids.clone();
    let its = |i: Id, kind| Obj { id: i, key: found.get(&i.0).map(u64::to_string), same: 1, kind };
    let all = |b: &Board, one: &dyn Fn(Id, &'static str) -> Obj| {
        let items = b.items.iter().chain(&b.shelved).map(|i| one(i.id, pcb_object(&i.kind))).collect::<Vec<_>>();
        [items, b.components.iter().map(|c| one(c.id, "component")).collect()]
    };
    for (i, j) in sheet_pairs(p, there) {
        let of = |s: &sch::Sheet, one: &dyn Fn(Id, &'static str) -> Obj| s.items.iter().map(|i| one(i.id, sch_object(&i.kind))).collect::<Vec<_>>();
        match_up(&of(&p.sheets[i], &mine), &of(&there.sheets[j], &its), true, &mut ids);
    }
    for (i, j) in board_pairs(p, there) {
        for (a, b) in all(&p.boards[i], &mine).iter().zip(&all(&there.boards[j], &its)) {
            match_up(a, b, true, &mut ids);
        }
    }
    ids
}

/// Leave in `p` only the documents and objects for which `keep` holds.
fn only(p: &mut Project, keep: impl Fn(Id) -> bool) {
    p.sheets.retain(|s| keep(s.id));
    p.boards.retain(|b| keep(b.id));
    p.sheets.iter_mut().for_each(|s| s.items.retain(|i| keep(i.id)));
    for b in &mut p.boards {
        b.items.retain(|i| keep(i.id));
        b.shelved.retain(|i| keep(i.id));
        b.components.retain(|c| keep(c.id));
        b.arrays.clear();
        b.unions.clear();
        b.tunings.clear();
        b.tables.clear();
    }
}

impl Export {
    /// The documents it wrote, with only what was new in them, and whether they were seen where
    /// Altium's are.
    pub(crate) fn wrote(&self) -> Option<(Project, bool)> {
        let sheets = self.sheets.iter().map(|s| Some(read_sheet(s).ok()?.into())).collect::<Option<_>>()?;
        let boards = self.boards.iter().map(|b| Some(read_board(b).ok()?.into())).collect::<Option<_>>()?;
        Some((Project { sheets, boards, altium: Some(AltiumLink { files: self.files.clone(), ..Default::default() }), ..Default::default() }, self.taken))
    }

    /// The whole of it as the export wrote it, or None when an older CopperCraft kept only what
    /// was new.
    fn whole(&self) -> Option<Project> {
        if self.whole_sheets.is_empty() && self.whole_boards.is_empty() {
            return None;
        }
        let sheets = self.whole_sheets.iter().map(|s| Some(read_sheet(s).ok()?.into())).collect::<Option<_>>()?;
        let boards = self.whole_boards.iter().map(|b| Some(read_board(b).ok()?.into())).collect::<Option<_>>()?;
        Some(Project { sheets, boards, ..Default::default() })
    }

    /// With its documents under other names.
    pub(crate) fn renamed(&self, to: &Names) -> Export {
        let mut out = self.clone();
        // One that cannot be read is left as it is, for `project` to say so.
        if let Some((mut p, _)) = self.wrote().filter(|_| !to.is_empty()) {
            rename(&mut p, to);
            if let (Ok(sheets), Ok(boards)) = (p.sheets.iter().map(|s| write_sheet(s)).collect(), p.boards.iter().map(|b| write_board(b)).collect()) {
                (out.sheets, out.boards) = (sheets, boards);
            }
        }
        if let Some(mut p) = self.whole().filter(|_| !to.is_empty()) {
            rename(&mut p, to);
            if let (Ok(sheets), Ok(boards)) = (p.sheets.iter().map(|s| write_sheet(s)).collect(), p.boards.iter().map(|b| write_board(b)).collect()) {
                (out.whole_sheets, out.whole_boards) = (sheets, boards);
            }
        }
        out
    }

    /// What was new, as a design. Its other ids are new ones from `next`.
    fn project(&self, next: &mut u64) -> Option<Project> {
        let mut p = Project::default();
        for s in &self.sheets {
            p.sheets.push(read_sheet(s).ok()?.into());
        }
        for b in &self.boards {
            p.boards.push(read_board(b).ok()?.into());
        }
        *next = self.ours.iter().map(|i| i + 1).fold(*next, u64::max);
        renumber(&mut p, &mut self.ours.iter().map(|i| (*i, *i)).collect(), next);
        Some(p)
    }
}

/// The objects of a design, each with what it is without its place.
fn shapes(p: &Project) -> Vec<(Id, String)> {
    fn plain(v: Value) -> Value {
        match v {
            Value::Object(m) => m.into_iter().filter(|(k, _)| !matches!(k.as_str(), "x" | "y" | "fill" | "poured")).map(|(k, v)| (k, plain(v))).collect(),
            Value::Array(a) => a.into_iter().map(plain).collect(),
            v => v,
        }
    }
    let mut out = vec![];
    for i in p.sheets.iter().flat_map(|s| &s.items).filter(|i| !matches!(i.kind, sch::Kind::Component(_))) {
        out.push((i.id, format!("{} {}", sch_object(&i.kind), plain(serde_json::to_value(&i.kind).unwrap_or_default()))));
    }
    for b in &p.boards {
        for i in b.items.iter().chain(&b.shelved) {
            let mut i = (**i).clone();
            let mut nets = vec![];
            i.each_net(|n| nets.push(n.take().and_then(|n: NetId| b.net_name(n)).map(str::to_string)));
            if let Kind::Pour(p) = &mut i.kind {
                p.fill = Default::default();
            }
            out.push((i.id, format!("{} {nets:?} {}", pcb_object(&i.kind), plain(serde_json::to_value(&i.kind).unwrap_or_default()))));
        }
    }
    out
}

/// Add the new objects of the export that `theirs` comes from to `base`, which then has what Altium
/// was given. `same` gives each object of `theirs` its id in `base`. `from` says whether `theirs`
/// comes from the last export, for when that cannot be told. The ids of the objects for which it
/// must be told are returned, each with the id of the like of it in `theirs`: exported, not where
/// they were, and one like them is elsewhere.
pub fn start_from(all: &[Export], from: Option<bool>, ours: &Project, base: &mut Project, theirs: &Project, same: impl Fn(&Project) -> HashMap<u64, u64>, next: &mut u64) -> (HashMap<u64, u64>, Vec<(Id, Id)>) {
    let mut ids = same(base);
    let Some(read) = all.iter().map(|e| e.project(next)).collect::<Option<Vec<Project>>>().filter(|r| !r.is_empty()) else { return (ids, vec![]) };
    let last = all.len() - 1;
    // What of an export is just where it was put.
    let found = |e: &Project, base: &Project, ids: &HashMap<u64, u64>| {
        let mut e = e.clone();
        let used: HashSet<u64> = ids.values().copied().collect();
        let docs: HashSet<Id> = e.sheets.iter().map(|s| s.id).chain(e.boards.iter().map(|b| b.id)).collect();
        only(&mut e, |i| docs.contains(&i) || !used.contains(&i.0));
        let mut more = ids.clone();
        find(&e, base, theirs, &mut more);
        more
    };
    let files = |k: usize| theirs.altium.as_ref().is_some_and(|now| all[k].files.iter().any(|(f, h)| {
        now.files.get(f) == Some(h) && ours.altium.as_ref().is_none_or(|l| l.files.get(f) != Some(h)) && all[..k].iter().all(|e| e.files.get(f) != Some(h))
    }));
    let objects = |k: usize| {
        let old: HashSet<u64> = all[..k].iter().flat_map(|e| &e.ours).copied().chain(ids.values().copied()).collect();
        found(&read[k], base, &ids).values().any(|i| !old.contains(i))
    };
    let given = match from {
        Some(true) => Some(last),
        _ => (0..if from.is_some() { last } else { all.len() }).rev().find(|k| all[*k].taken || files(*k) || objects(*k)),
    };
    if let Some(k) = given {
        // When Altium's files are the export's, each document it changed starts from what it
        // wrote: a part it could not redraw stays as the file has it, and only a change made
        // here since the export is one here.
        let whole = all[k].taken || files(k) || from == Some(true);
        if let Some(w) = all[k].whole().filter(|_| whole) {
            let changed = |file: &str| {
                let Some(link) = ours.altium.as_ref() else { return true };
                let Some(key) = ours.altium_key(file) else { return true };
                all[k].files.get(key) != link.files.get(key)
            };
            for s in w.sheets.iter().filter(|s| changed(&s.file)) {
                match base.sheets.iter_mut().find(|b| b.id == s.id) {
                    Some(b) => *b = s.clone(),
                    None => base.sheets.push(s.clone()),
                }
            }
            for b in w.boards.iter().filter(|b| changed(&b.file)) {
                match base.boards.iter_mut().find(|x| x.id == b.id) {
                    Some(x) => *x = b.clone(),
                    None => base.boards.push(b.clone()),
                }
            }
            ids = same(base);
        } else {
            let was = base.clone();
            add(&read[k], ours, base);
            ids = found(&read[k], &was, &same(base));
        }
    }
    let mut asks = vec![];
    if from.is_none() && given != Some(last) {
        let told: HashSet<u64> = given.map(|k| all[k].ours.iter().copied().collect()).unwrap_or_default();
        let there: HashSet<u64> = found(&read[last], base, &ids).values().copied().collect();
        let mut here = HashSet::new();
        each_id(&mut ours.clone(), &mut |i| { here.insert(i.0); });
        let mut new: HashMap<String, Vec<Id>> = HashMap::new();
        for (i, s) in shapes(theirs).into_iter().filter(|(i, _)| !ids.contains_key(&i.0)) {
            new.entry(s).or_default().push(i);
        }
        for (i, s) in shapes(&read[last]) {
            if here.contains(&i.0) && !told.contains(&i.0) && !there.contains(&i.0) && let Some(like) = new.get_mut(&s) {
                // Each gets one of its own, as long as there are enough.
                asks.push((i, if like.len() > 1 { like.remove(0) } else { like[0] }));
            }
        }
    }
    (ids, asks)
}

/// Put what is in `e` into `base`. One whose id is another kind of thing in `ours` was undone here.
fn add(e: &Project, ours: &Project, base: &mut Project) {
    let mut kinds: HashMap<Id, &'static str> = ours.sheets.iter().flat_map(|s| &s.items).map(|i| (i.id, sch_object(&i.kind))).collect();
    for b in &ours.boards {
        kinds.extend(b.items.iter().chain(&b.shelved).map(|i| (i.id, pcb_object(&i.kind))));
        kinds.extend(b.components.iter().map(|c| (c.id, "component")));
    }
    let same = |i: Id, kind: &str| kinds.get(&i).is_none_or(|k| *k == kind);
    for s in &e.sheets {
        match base.sheets.iter_mut().find(|b| b.id == s.id) {
            Some(b) => b.items.extend(s.items.iter().filter(|i| same(i.id, sch_object(&i.kind))).cloned()),
            None => base.sheets.push(s.clone()),
        }
    }
    for x in &e.boards {
        let Some(b) = base.boards.iter_mut().find(|b| b.id == x.id) else {
            base.boards.push(x.clone());
            continue;
        };
        let mut x = (**x).clone();
        let mut to = vec![];
        for n in &x.nets {
            to.push(b.net(&n.name).unwrap_or_else(|| {
                b.nets.push(n.clone());
                NetId(b.nets.len() as u32 - 1)
            }));
        }
        x.each_net(|n| *n = n.and_then(|n| to.get(n.0 as usize).copied()));
        b.items.extend(x.items.into_iter().filter(|i| same(i.id, pcb_object(&i.kind))));
        b.shelved.extend(x.shelved.into_iter().filter(|i| same(i.id, pcb_object(&i.kind))));
        b.components.extend(x.components.into_iter().filter(|c| same(c.id, "component")));
    }
}
