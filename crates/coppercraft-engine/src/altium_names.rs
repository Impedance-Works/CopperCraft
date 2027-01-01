//! Documents of one file name in different folders of an Altium project. An import calls the first
//! of them by its file name alone and the others by their path, so what one is called follows from
//! the order of the list: a document added before another of its name takes that name over. Before
//! two imports are compared, their documents are given one set of names, by where they are.

use crate::altium_exports::Export;
use crate::altium_twins::place;
use coppercraft_connect::top::{TOP_PARAM, top_sheet};
use coppercraft_model::altium_link::{base_name, free_name, outside, plain_path};
use coppercraft_model::geom::Point;
use coppercraft_model::sch::Kind;
use coppercraft_model::{Id, Project};
use coppercraft_vcs::{pcb_object, sch_object};
use std::collections::{HashMap, HashSet};

/// What each document of an import is called in a later one, by its name in small letters.
pub(crate) type Names = HashMap<String, String>;

/// A document of an import.
struct Doc {
    /// Its name in the design, and its path from the folder of the project.
    name: String,
    path: String,
    /// The hash of the file.
    file: Option<String>,
    /// Its parts: the unique id, and the designator with its place.
    parts: Vec<(String, String)>,
    /// Its other objects, by kind and place.
    marks: HashSet<String>,
}

impl Doc {
    /// Whether the two are one document, some edits aside: one file, or mostly one set of parts.
    fn is(&self, other: &Doc) -> bool {
        self.file.is_some() && self.file == other.file || self.shares(other, |a, b| !a.0.is_empty() && a.0 == b.0)
    }

    /// Whether most parts of the one with fewer are in the other.
    fn shares(&self, other: &Doc, one: impl Fn(&(String, String), &(String, String)) -> bool) -> bool {
        2 * self.parts.iter().filter(|a| other.parts.iter().any(|b| one(a, b))).count() > self.parts.len().min(other.parts.len())
    }

    /// Whether much the same is drawn on the two, which unrelated sheets on one company frame have too.
    fn looks_like(&self, other: &Doc) -> bool {
        2 * self.marks.intersection(&other.marks).count() > self.marks.len().min(other.marks.len())
    }

    /// [`Self::is`] for one made here, whose parts can have other unique ids in Altium's files.
    fn became(&self, other: &Doc) -> bool {
        self.is(other) || if self.parts.is_empty() || other.parts.is_empty() { self.looks_like(other) } else { self.shares(other, |a, b| a.1 == b.1) }
    }

    fn one_name(&self, other: &Doc) -> bool {
        base_name(&self.path).eq_ignore_ascii_case(base_name(&other.path))
    }
}

/// The path of the document called `file` in `p`, as far as its Altium link tells.
fn path_in(p: &Project, file: &str) -> String {
    p.altium_path(file).unwrap_or_else(|| file.trim_start_matches("./")).to_string()
}

fn docs(p: &Project) -> Vec<Doc> {
    let doc = |name: &String, parts, marks| {
        let path = path_in(p, name);
        Doc { name: name.clone(), file: p.altium.as_ref().and_then(|l| l.files.get(p.altium_key(name)?).cloned()), path, parts, marks }
    };
    // Where a thing is, its layer and its text, which come through Altium's files as they were.
    fn mark(kind: &str, x: &impl serde::Serialize) -> String {
        let mut at = vec![];
        place(x, &mut at);
        format!("{kind} {at:?}")
    }
    let part = |uid: &String, r: &String, at: Point| (uid.clone(), mark("part", &(r, at)) + r);
    let sheets = p.sheets.iter().map(|s| {
        let parts = s.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some(part(&c.unique_id, &c.designator, c.placement.at)) } else { None });
        let marks = s.items.iter().filter(|i| !matches!(i.kind, Kind::Component(_))).map(|i| mark(sch_object(&i.kind), &i.kind));
        doc(&s.file, parts.collect(), marks.collect())
    });
    let boards = p.boards.iter().map(|b| {
        let marks = b.items.iter().map(|i| mark(pcb_object(&i.kind), &i.kind));
        doc(&b.file, b.components.iter().map(|c| part(&c.unique_id, &c.designator, c.placement.at)).collect(), marks.collect())
    });
    sheets.chain(boards).collect()
}

/// What the documents of `base` are called in `theirs`, a later import of the same project. One
/// that is no longer where it was is the new one of its file name that has its parts, or is gone.
/// Also says which were moved. Refused, naming the files, when several could be it, or when one
/// only looks like it.
pub(crate) fn between(base: &Project, theirs: &Project) -> Result<(Names, Vec<String>), String> {
    let (old, new) = (docs(base), docs(theirs));
    let same = |a: &Doc, b: &Doc| plain_path(&a.path) == plain_path(&b.path);
    let mut names: Names = old.iter().filter_map(|o| Some((o.name.to_lowercase(), new.iter().find(|n| same(o, n))?.name.clone()))).collect();
    let gone: Vec<&Doc> = old.iter().filter(|o| !new.iter().any(|n| same(o, n))).collect();
    let added: Vec<&Doc> = new.iter().filter(|n| !old.iter().any(|o| same(o, n))).collect();
    let mut moved = vec![];
    for g in &gone {
        let to: Vec<&&Doc> = added.iter().filter(|n| g.one_name(n) && g.is(n)).collect();
        let from: Vec<&&Doc> = gone.iter().filter(|o| to.iter().any(|n| o.one_name(n) && o.is(n))).collect();
        let list = |v: &[&&Doc]| v.iter().map(|d| d.path.as_str()).collect::<Vec<_>>().join(" and ");
        if to.is_empty() && let Some(n) = added.iter().find(|n| g.one_name(n) && g.looks_like(n)) {
            return Err(format!("{} is not in the Altium project any more and {} is new there. Much the same is drawn on both, but their parts do not show that they are one document, so it is not clear whether it was moved", g.path, n.path));
        }
        let name = match to[..] {
            // Beside the project it can have the name that another has now.
            [] if outside(&g.path) => {
                let mut taken = new.iter().map(|n| n.name.to_lowercase()).chain(names.values().map(|n| n.to_lowercase())).collect();
                free_name(base_name(&g.path), &mut taken)
            }
            [] if g.path.contains('/') => g.path.clone(),
            [] => format!("./{}", g.path),
            [n] if from.len() == 1 => {
                moved.push(format!("{} is now {}", g.path, n.path));
                n.name.clone()
            }
            _ => return Err(format!("{} {} moved in Altium, and it is not clear which document is which now: {}. They have one file name and much the same in them", list(&from), if from.len() == 1 { "was" } else { "were" }, list(&to))),
        };
        names.insert(g.name.to_lowercase(), name);
    }
    // Nothing goes by capital letters.
    if names.iter().all(|(old, new)| *old == new.to_lowercase()) {
        names.clear();
    }
    Ok((names, moved))
}

/// Give the documents of `p` the names they have in `to`, also where its objects say what file
/// they came from. One made here keeps its name. A top sheet that shares its name, or was named by
/// its file, is then named by the new file.
pub(crate) fn rename(p: &mut Project, to: &Names) {
    if to.is_empty() {
        return;
    }
    let top = top_sheet(p).map(|t| (t, p.sheets[t].file.clone()));
    p.rename_documents(to);
    if let Some((t, was)) = top {
        let file = &p.sheets[t].file;
        let named = |x: &&mut coppercraft_model::Param| x.name.eq_ignore_ascii_case(TOP_PARAM) && (file.contains('/') || x.value.trim().eq_ignore_ascii_case(&was));
        p.params.iter_mut().filter(named).for_each(|x| x.value.clone_from(file));
    }
}

/// What the remembered exports wrote, to know a document made here by when it comes back.
pub(crate) struct Wrote(Vec<(Project, bool)>);

/// Whether a document in Altium's files is one that was made here.
#[derive(PartialEq)]
enum Ours {
    Yes,
    /// An export wrote it there, but what is there now has nothing that proves it.
    Unsure,
    No,
}

impl Wrote {
    pub fn new(exports: &[Export]) -> Wrote {
        Wrote(exports.iter().filter_map(Export::wrote).collect())
    }

    /// Whether `b`, in Altium's files, is `a`, made here with the id `id`. How the two look is no
    /// proof: another sheet can have the same frame, and a part of the same name in one place.
    fn has(&self, id: Id, a: &Doc, b: &Doc) -> Ours {
        let mut there = false;
        for (p, taken) in &self.0 {
            let ids = p.sheets.iter().map(|s| s.id).chain(p.boards.iter().map(|b| b.id));
            for (_, e) in ids.zip(docs(p)).filter(|(i, _)| *i == id) {
                let one_place = plain_path(&e.path) == plain_path(&b.path);
                if e.is(b) || *taken && one_place {
                    return Ours::Yes;
                }
                there |= one_place;
            }
        }
        if a.is(b) { Ours::Yes } else if there && a.became(b) { Ours::Unsure } else { Ours::No }
    }
}

/// Give each document made here under the name of an imported one the name that an export wrote it
/// under, `Top_2`, where `there` has it. With no `wrote`, `there` is what an export just wrote.
/// Refused, naming both, when it cannot be told whether the one there is it; with `mine`, it is
/// taken as another then. Returns the ids of those made here that have another in their place there.
pub(crate) fn as_exported(p: &mut Project, there: &Project, wrote: Option<&Wrote>, mine: bool) -> Result<Vec<Id>, String> {
    let (here, found) = (docs(p), docs(there));
    let count = p.sheets.len();
    let made = |k: usize| if k < count { p.sheets[k].imported == 0 } else { p.boards[k - count].imported == 0 };
    let id = |k: usize| if k < count { p.sheets[k].id } else { p.boards[k - count].id };
    let written = |name: &str, file: &str| {
        let stem = |f: &str| f.rsplit_once('.').map_or(f, |x| x.0).to_lowercase();
        stem(file).strip_prefix(&format!("{}_", stem(name))).is_some_and(|n| n.parse::<u32>().is_ok())
    };
    let imported = |f: &str| here.iter().enumerate().any(|(i, o)| !made(i) && o.name.eq_ignore_ascii_case(f));
    let (mut to, mut aside): (Vec<(usize, usize)>, Vec<Id>) = (vec![], vec![]);
    for (k, a) in here.iter().enumerate().filter(|(k, a)| made(*k) && imported(&a.name)) {
        let (mut unsure, mut other) = (None, false);
        for (j, b) in found.iter().enumerate() {
            if (k < count) != (j < there.sheets.len()) || !written(&a.name, &b.name) || imported(&b.name) || to.iter().any(|t| t.1 == j) {
                continue;
            }
            match wrote.map_or(if a.became(b) { Ours::Yes } else { Ours::No }, |w| w.has(id(k), a, b)) {
                Ours::Yes => {
                    to.push((k, j));
                    (unsure, other) = (None, false);
                    break;
                }
                Ours::Unsure => unsure = Some(b),
                Ours::No => other = true,
            }
        }
        match unsure {
            Some(b) if !mine => {
                return Err(format!("{} made here was exported as {}, and it is not clear whether the {} in Altium is that one or another: if it is another, give it another file name in Altium", a.name, b.path, b.path));
            }
            None if !other => {}
            // Also when the files come from an export: that one is not what it wrote there.
            _ => aside.push(id(k)),
        }
    }
    for (k, j) in to {
        if k < count {
            let (s, t) = (&mut p.sheets[k], &there.sheets[j]);
            (s.name, s.file) = (t.name.clone(), t.file.clone());
        } else {
            let (b, t) = (&mut p.boards[k - count], &there.boards[j - there.sheets.len()]);
            (b.name, b.file) = (t.name.clone(), t.file.clone());
        }
    }
    Ok(aside)
}

/// Have `p`, the changes of both sides in one design, name the top sheet that the design here has,
/// by its id, unless Altium's files name another one now.
pub(crate) fn keep_top(p: &mut Project, base: &Project, ours: &Project, theirs: &Project) {
    let top = |p: &Project| top_sheet(p).map(|t| p.sheets[t].id);
    let Some(was) = top(ours).filter(|t| top(p) != Some(*t) && top(base) == top(theirs)) else { return };
    if let Some(file) = p.sheets.iter().find(|s| s.id == was).map(|s| s.file.clone()) {
        p.params.iter_mut().filter(|x| x.name.eq_ignore_ascii_case(TOP_PARAM)).for_each(|x| x.value.clone_from(&file));
    }
}

/// Why a document made here cannot be told from one of its file name that Altium has in a folder,
/// or has where an imported one was called that until `to`.
pub(crate) fn made_twice(ours: &Project, theirs: &Project, to: &Names, wrote: &Wrote, sheets: &[(usize, usize)], boards: &[(usize, usize)]) -> Option<String> {
    let (here, there) = (docs(ours), docs(theirs));
    let id = |i: usize| ours.sheets.get(i).map_or_else(|| ours.boards[i - ours.sheets.len()].id, |s| s.id);
    let sheet = sheets.iter().filter(|p| ours.sheets[p.0].imported == 0).copied();
    let board = boards.iter().filter(|p| ours.boards[p.0].imported == 0).map(|(i, j)| (ours.sheets.len() + i, theirs.sheets.len() + j));
    sheet.chain(board).map(|(i, j)| (id(i), &here[i], &there[j])).find(|(id, a, b)| (b.path.contains('/') && plain_path(&a.name) != plain_path(&b.path) || to.contains_key(&a.name.to_lowercase())) && wrote.has(*id, a, b) != Ours::Yes).map(|(_, a, b)| {
        format!("{} was made here, and Altium has another document of that name, {}: give one of them another name", if a.name.is_empty() { base_name(&b.path) } else { &a.name }, b.path)
    })
}

/// What to call the documents of these designs, which have one set of ids, where several have one
/// name: `Top (B/Top.SchDoc)`.
pub(crate) fn called(all: [&Project; 3], theirs: &Project) -> HashMap<Id, String> {
    // A document only here is not at the path of an imported one that has its file name.
    let made: HashSet<Id> = all[1].sheets.iter().filter(|s| s.imported == 0).map(|s| s.id).chain(all[1].boards.iter().filter(|b| b.imported == 0).map(|b| b.id)).collect();
    let mut docs: HashMap<Id, (bool, &str, &str)> = HashMap::new();
    for p in all {
        docs.extend(p.sheets.iter().map(|s| (s.id, (true, s.name.as_str(), s.file.as_str()))));
        docs.extend(p.boards.iter().map(|b| (b.id, (false, b.name.as_str(), b.file.as_str()))));
    }
    let mut uses: HashMap<(bool, String), usize> = HashMap::new();
    docs.values().for_each(|d| *uses.entry((d.0, d.1.to_lowercase())).or_default() += 1);
    docs.iter().filter(|(_, d)| uses[&(d.0, d.1.to_lowercase())] > 1).map(|(id, d)| (*id, if made.contains(id) { format!("{} (made here)", d.1) } else { format!("{} ({})", d.1, path_in(theirs, d.2)) })).collect()
}

/// `p` with its documents named as `called` has them, to say what changed.
pub(crate) fn said(p: &Project, called: &HashMap<Id, String>) -> Project {
    let mut p = p.clone();
    for s in &mut p.sheets {
        if let Some(name) = called.get(&s.id) {
            s.name.clone_from(name);
        }
    }
    for b in &mut p.boards {
        if let Some(name) = called.get(&b.id) {
            b.name.clone_from(name);
        }
    }
    p
}
