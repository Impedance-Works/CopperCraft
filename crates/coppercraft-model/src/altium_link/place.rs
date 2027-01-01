//! Where a project's Altium files are on this computer. The `.ccprj` is shared, so it holds no path
//! that names a user or their folders: one of files elsewhere is kept beside the copies of the
//! originals. Which files are meant is never guessed: other files of the same name may differ.

use super::{AltiumLink, hash, plain_path, real, slashed};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

/// How many projects made from the same files are remembered.
const PLACES: usize = 50;
/// How many places a message names.
const NAMED: usize = 3;

/// Where the originals of one project are.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Place {
    /// Its `.ccprj`.
    project: PathBuf,
    path: PathBuf,
    /// [`AltiumLink::away`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    away: BTreeMap<String, String>,
}

impl Place {
    /// The files that may be meant for a project now in `dir`: those that went along with it, and
    /// those that stayed.
    fn there(&self, dir: &Path) -> Vec<PathBuf> {
        let along = self.project.parent().and_then(|from| Some(real(&dir.join(way(from, &self.path)?))));
        let mut all: Vec<PathBuf> = along.into_iter().chain([self.path.clone()]).filter(|p| p.exists()).collect();
        all.dedup();
        all
    }
}

/// The originals of a project are not known on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    /// What is known.
    pub why: String,
    /// Files that may be the originals of this project, or are those of another.
    pub near: Vec<PathBuf>,
}

/// Whether `file` is a full path, on any system.
pub(crate) fn full(file: &str) -> bool {
    let b = file.as_bytes();
    file.starts_with(['/', '\\']) || b.first().is_some_and(u8::is_ascii_alphabetic) && b.get(1) == Some(&b':') && matches!(b.get(2), Some(b'/' | b'\\'))
}

/// Whether `file`, given from a folder, is outside it, so that its path names other folders.
pub fn outside(file: &str) -> bool {
    let mut depth = 0i32;
    full(file) || file.split(['/', '\\']).any(|s| {
        depth += match s { ".." => -1, "" | "." => 0, _ => 1 };
        depth < 0
    })
}

fn last(file: &str) -> &str {
    file.rsplit(['/', '\\']).next().unwrap_or(file)
}

/// `name`, or `B 2.SchDoc` and so on when it is `taken` (in small letters), which then has it too.
pub fn free_name(name: &str, taken: &mut BTreeSet<String>) -> String {
    let (stem, end) = name.rfind('.').map_or((name, ""), |d| name.split_at(d));
    let mut all = std::iter::once(name.to_string()).chain((2..).map(|n| format!("{stem} {n}{end}")));
    all.find(|n| taken.insert(n.to_lowercase())).unwrap_or_default()
}

/// Whether [`free_name`] may have called the document at `path` so.
fn may_be(name: &str, path: &str) -> bool {
    let (name, file) = (name.to_lowercase(), last(path).to_lowercase());
    let (stem, end) = file.rfind('.').map_or((&file[..], ""), |d| file.split_at(d));
    name == file || name.strip_prefix(stem).and_then(|n| n.strip_suffix(end)?.strip_prefix(' ')).is_some_and(|n| n.parse::<u32>().is_ok())
}

/// What each document of an Altium project, given by its path from the project's folder, is called
/// here: its file name, or for a second one of that name its path. One outside that folder gets a
/// name of its own instead (`B 2.SchDoc`), as its path is not to be shared. One right in the folder has no
/// other name, so it is never the second.
pub fn document_names(files: &[String]) -> Vec<String> {
    let mut taken: BTreeSet<String> = files.iter().filter(|f| !f.contains('/')).map(|f| f.to_lowercase()).collect();
    let first: Vec<Option<String>> = files.iter().map(|f| {
        let name = last(f);
        if !f.contains('/') || taken.insert(name.to_lowercase()) { Some(name.into()) } else { (!outside(f)).then(|| f.clone()) }
    }).collect();
    first.into_iter().zip(files).map(|(n, f)| n.unwrap_or_else(|| free_name(last(f), &mut taken))).collect()
}

/// The project's document `d`, written the Windows way, in `dir`. Windows ignores case, so a name
/// that differs from the file's only in case is that file on every system.
pub fn document(dir: &Path, d: &str) -> PathBuf {
    let slashed = d.replace('\\', "/");
    let exact = dir.join(&slashed);
    if exact.exists() {
        return exact;
    }
    let mut at = dir.to_path_buf();
    for step in slashed.split('/').filter(|s| !s.is_empty() && *s != ".") {
        let to = at.join(step);
        let same = |n: &str| n.to_lowercase() == step.to_lowercase();
        at = if to.exists() { to } else {
            match std::fs::read_dir(&at).into_iter().flatten().flatten().find(|e| e.file_name().to_str().is_some_and(same)) {
                Some(e) => e.path(),
                None => return exact,
            }
        };
    }
    at
}

/// The documents of any kind the `.PrjPcb` at `prj` lists, where they are.
fn documents(prj: &Path) -> Vec<PathBuf> {
    if !prj.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcb")) {
        return vec![];
    }
    let dir = prj.parent().unwrap_or(Path::new(""));
    let text = std::fs::read(prj).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim().eq_ignore_ascii_case("DocumentPath")).map(|(_, v)| document(dir, v.trim())).filter(|p| p.is_file()).collect()
}

/// The sheets and boards the `.PrjPcb` at `prj` lists that are there, by path from its folder.
fn listed(prj: &Path) -> Vec<String> {
    let dir = prj.parent().unwrap_or(Path::new(""));
    let design = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("SchDoc") || e.eq_ignore_ascii_case("PcbDoc"));
    documents(prj).into_iter().filter(design).map(|p| slashed(p.strip_prefix(dir).unwrap_or(&p))).collect()
}

/// The folders of the Altium file `main` and of the documents it lists, links followed: what is
/// in them is not CopperCraft's to write over.
pub fn folders(main: &Path) -> BTreeSet<PathBuf> {
    let files = std::iter::once(main.to_path_buf()).chain(documents(main));
    files.filter_map(|f| std::path::absolute(f).ok()?.parent()?.canonicalize().ok()).collect()
}

/// The way from the folder `dir` to `path`, both in full. `None` when they share no folder.
fn way(dir: &Path, path: &Path) -> Option<PathBuf> {
    let (a, b): (Vec<Component>, Vec<Component>) = (dir.components().collect(), path.components().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    a[..same].iter().any(|c| matches!(c, Component::Normal(_))).then(|| {
        let up = std::iter::repeat_n("..".to_string(), a.len() - same);
        up.chain(b[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned())).collect::<Vec<_>>().join("/").into()
    })
}

/// The file's name alone.
pub(crate) fn name(file: &Path) -> String {
    file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `path` as a `.ccprj` in `dir` holds it: relative to `dir` when inside, else only its name.
pub(crate) fn shared(path: &Path, elsewhere: bool, dir: &Path) -> (PathBuf, bool) {
    let inside = real(path).strip_prefix(real(dir)).ok().filter(|_| !elsewhere).map(slashed);
    let elsewhere = inside.is_none();
    (inside.map(PathBuf::from).unwrap_or_else(|| name(path).into()), elsewhere)
}

/// `path` as an autosave in `dir` holds it, which stays on this computer.
pub(crate) fn local(path: &Path, elsewhere: bool, dir: &Path) -> PathBuf {
    let path = real(path);
    if elsewhere { name(&path).into() } else { way(&real(dir), &path).unwrap_or(path) }
}

/// `path` as a `.ccprj` in `dir` holds it, in full. A full path of another system is no place here:
/// that flag says so.
pub(crate) fn read(path: &Path, dir: &Path) -> (PathBuf, bool) {
    let text = path.to_string_lossy();
    let foreign = full(&text) && !path.is_absolute();
    let path = if foreign { dir.join(last(&text)) } else { dir.join(path) };
    (real(&path), foreign)
}

impl AltiumLink {
    /// Where the document `file` of [`AltiumLink::files`] is, from the folder of the imported file.
    pub fn place<'a>(&'a self, file: &'a str) -> &'a str {
        self.away.get(file).map_or(file, String::as_str)
    }

    /// Whether the originals are known and there.
    pub fn there(&self) -> bool {
        self.lost.is_none() && self.path.exists()
    }

    /// The files that are the originals of this design, or may be them.
    pub fn mains(&self) -> Vec<PathBuf> {
        self.lost.as_ref().map_or_else(|| vec![self.path.clone()], |l| l.near.clone())
    }

    /// The folders of the originals: of what they list now, and of what they held at the import.
    pub fn folders(&self) -> BTreeSet<PathBuf> {
        self.mains().iter().flat_map(|main| {
            let there = self.at(main);
            let dir = main.parent().unwrap_or(Path::new(""));
            let held: Vec<PathBuf> = there.files.keys().filter_map(|f| dir.join(there.place(f)).parent()?.canonicalize().ok()).collect();
            folders(main).into_iter().chain(held)
        }).collect()
    }

    /// As the `.ccprj` in `dir` holds it: only the file's name when it is outside that folder.
    pub fn shared_from(&self, dir: &Path) -> AltiumLink {
        let (path, elsewhere) = shared(&self.path, self.elsewhere, dir);
        AltiumLink { path, elsewhere, files: self.files.clone(), ..Default::default() }
    }

    /// As an autosave in `dir` holds it, which stays on this computer.
    pub(crate) fn local_from(&self, dir: &Path) -> AltiumLink {
        AltiumLink { path: local(&self.path, self.elsewhere, dir), lost: None, ..self.clone() }
    }

    /// The link a `.ccprj` in `dir` holds, with its path in full. A full path of another system is
    /// no place here: of that one only the name counts.
    pub(crate) fn read_in(self, dir: &Path) -> AltiumLink {
        let (path, foreign) = read(&self.path, dir);
        AltiumLink { path, elsewhere: self.elsewhere || foreign, ..self }
    }

    /// This link with the originals at `source`, and what it lists outside its folder found from there.
    pub fn at(&self, source: &Path) -> AltiumLink {
        let mut link = AltiumLink { path: real(source), elsewhere: false, lost: None, ..self.clone() };
        let dir = link.path.parent().unwrap_or(Path::new("")).to_path_buf();
        link.away.retain(|_, p| dir.join(p).is_file());
        link.find_away();
        link
    }

    /// Find the documents outside the folder of the originals, of which a `.ccprj` holds only a
    /// name: by what they hold, else by the order in a project file that is as it was, else when
    /// there is only one it can be.
    fn find_away(&mut self) {
        let dir = self.path.parent().unwrap_or(Path::new("")).to_path_buf();
        let mut unknown: Vec<String> = self.files.keys().filter(|f| !f.contains('/') && !self.away.contains_key(*f) && !dir.join(f).exists()).cloned().collect();
        if unknown.is_empty() || !self.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcb")) {
            return;
        }
        let all = listed(&self.path);
        let mut left: Vec<(&String, String)> = all.iter().zip(document_names(&all)).filter(|(f, _)| outside(f) && !self.away.values().any(|a| a == *f)).collect();
        let mut take = |unknown: &mut Vec<String>, away: &mut BTreeMap<String, String>, fits: &dyn Fn(&str, &str, &str, usize) -> bool| unknown.retain(|name| {
            let could = left.iter().filter(|(f, _)| may_be(name, f)).count();
            let k = left.iter().position(|(f, called)| may_be(name, f) && fits(name, f, called, could));
            k.map(|k| away.insert(name.clone(), left.remove(k).0.clone())).is_none()
        });
        let was = &self.files;
        take(&mut unknown, &mut self.away, &|name, f, _, _| hash(&dir.join(f)).as_ref() == was.get(name));
        if hash(&self.path).as_ref() == was.get(&name(&self.path)) {
            take(&mut unknown, &mut self.away, &|name, _, called, _| called == name);
        }
        let one = |f: &str| unknown.iter().filter(|n| may_be(n, f)).count() == 1;
        let single: BTreeSet<String> = all.iter().filter(|f| one(f)).cloned().collect();
        take(&mut unknown, &mut self.away, &|_, f, _, could| could == 1 && single.contains(f));
    }

    /// Of `files`, those the project file still lists though they are not where they were: by the
    /// name alone of one outside its folder it cannot be told that it was removed.
    pub fn still_listed(&self, files: &[String]) -> Vec<String> {
        let all = listed(&self.path);
        files.iter().filter(|name| !name.contains('/') && !self.away.contains_key(*name) && all.iter().any(|f| outside(f) && may_be(name, f))).cloned().collect()
    }

    fn places_file(&self, store: &Path) -> PathBuf {
        store.join(format!("{}.json", self.key()))
    }

    fn places(&self, store: &Path) -> Vec<Place> {
        std::fs::read(self.places_file(store)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
    }

    /// Remember in `store` where the originals of the project just saved as `project` are, if its
    /// file does not say it. Of originals that were not found nothing is remembered, and what is
    /// there of another project that was replaced goes.
    pub fn remember(&self, store: &Path, project: &Path) -> std::io::Result<()> {
        let (project, path) = (real(project), real(&self.path));
        let own = |p: &Place| p.project == project;
        if !self.there() {
            let known = !self.elsewhere && self.places(store).iter().any(|p| own(p) && p.path == path);
            return if known { Ok(()) } else { self.record(store, &project, None) };
        }
        let said = path.starts_with(project.parent().unwrap_or(&project)) && self.away.is_empty();
        self.record(store, &project, (!said && path.file_name().is_some()).then_some(path))
    }

    /// This link with the originals at `source`, the imported file or the folder it is in, as
    /// somebody who knows says: they may have changed since. Refused when the files there are not
    /// called as those that were imported.
    pub fn given(&self, source: &Path) -> Result<AltiumLink, String> {
        let wanted = name(&self.path);
        let file = if source.is_dir() { source.join(&wanted) } else { source.to_path_buf() };
        if name(&file) != wanted || !file.is_file() {
            return Err(format!("{} is not the Altium original: this design was imported from {wanted}, so choose that file, or the folder it is in", source.display()));
        }
        let link = self.at(&file);
        let dir = file.parent().unwrap_or(Path::new(""));
        let documents: Vec<&str> = link.files.keys().filter(|f| **f != wanted).map(|f| link.place(f)).collect();
        if !documents.is_empty() && !documents.iter().any(|f| dir.join(f).is_file()) {
            let named = documents.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
            let more = documents.len().saturating_sub(NAMED);
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            return Err(format!("{} is not the Altium original: none of the documents this design was imported from is with it ({named}{more})", file.display()));
        }
        Ok(link)
    }

    /// Keep in `store` that the originals of the project saved as `project` are where this link
    /// has them. False when that file says something else, which counts until its next save.
    pub fn keep_place(&self, store: &Path, project: &Path, was: &AltiumLink) -> std::io::Result<bool> {
        let project = real(project);
        let dir = project.parent().unwrap_or(&project);
        self.record(store, &project, Some(self.path.clone()))?;
        Ok(self.shared_from(dir) == was.shared_from(dir))
    }

    /// Make `path` the place of the originals of `project`, or forget the one it has.
    fn record(&self, store: &Path, project: &Path, path: Option<PathBuf>) -> std::io::Result<()> {
        let was = self.places(store);
        let place = path.map(|path| Place { project: project.into(), path, away: self.away.clone() });
        if place.as_ref().is_some_and(|p| was.contains(p)) {
            return Ok(());
        }
        let mut all: Vec<Place> = was.iter().filter(|p| p.project != project).cloned().chain(place).collect();
        all.drain(..all.len().saturating_sub(PLACES));
        if all == was {
            return Ok(());
        }
        let text = serde_json::to_vec(&all)?;
        crate::file::write_atomic(&self.places_file(store), &text).map_err(|e| std::io::Error::other(e.to_string()))
    }

    /// [`AltiumLink::found`], and what was worked out is remembered as the place of this project.
    pub fn find(self, store: Option<&Path>, project: Option<&Path>) -> AltiumLink {
        let (link, new) = self.look(store, project);
        if let (true, Some(store), Some(project)) = (new, store, project) {
            // Not written, the next save does it and says so when it cannot.
            let _ = link.record(store, &real(project), Some(link.path.clone()));
        }
        link
    }

    /// This link, read from the `.ccprj` at `project`, with the originals where they are on this
    /// computer: where that file says, or where `store` has them for this project. Else what they hold
    /// must be what was imported: the file of that name beside the project, or the only one that projects no
    /// longer there had, as this may be one of them, moved. Otherwise they are [`Lost`].
    pub fn found(self, store: Option<&Path>, project: Option<&Path>) -> AltiumLink {
        self.look(store, project).0
    }

    /// [`AltiumLink::found`], and whether the place was worked out rather than known.
    fn look(mut self, store: Option<&Path>, project: Option<&Path>) -> (AltiumLink, bool) {
        self.lost = None;
        let all = store.map(|s| self.places(s)).unwrap_or_default();
        let project = project.map(real);
        let own = all.iter().find(|p| Some(&p.project) == project.as_ref());
        if !self.elsewhere && self.path.exists() {
            if let Some(p) = own.filter(|p| p.path == self.path && !p.away.is_empty()) {
                self.away.clone_from(&p.away);
            }
            self.find_away();
            return (self, false);
        }
        let known = own.map(|p| AltiumLink { path: p.path.clone(), away: p.away.clone(), elsewhere: false, ..self.clone() });
        if let Some(known) = known.clone().filter(AltiumLink::there) {
            return (known, false);
        }
        let as_imported = |path: &Path, away: &BTreeMap<String, String>| Some(AltiumLink { away: away.clone(), ..self.clone() }.at(path)).filter(|l| l.differs(&l.path).is_empty());
        let dir = project.as_deref().and_then(Path::parent);
        let beside = dir.map(|d| d.join(name(&self.path))).filter(|p| p.exists());
        if let Some(l) = beside.as_ref().and_then(|p| as_imported(p, &self.away)) {
            return (l, true);
        }
        // Its own place is not forgotten while a disk is not connected.
        if let Some(known) = known {
            return (known, false);
        }
        // Those of a project that is still there are its own. One that is gone may be this one,
        // moved: only when no other can be, whether or not its files are there now.
        let mut gone: Vec<(PathBuf, &Place)> = vec![];
        for p in all.iter().filter(|p| dir.is_some() && !p.project.exists()) {
            let there = dir.map(|d| p.there(d)).filter(|t| !t.is_empty()).unwrap_or_else(|| vec![p.path.clone()]);
            gone.extend(there.into_iter().map(|t| (t, p)));
        }
        gone.sort_by(|a, b| a.0.cmp(&b.0));
        gone.dedup_by(|a, b| a.0 == b.0);
        if let [(path, p)] = &gone[..] && let Some(l) = as_imported(path, &p.away) {
            return (l, true);
        }
        if self.elsewhere {
            self.path = dir.map_or_else(|| name(&self.path).into(), |d| d.join(name(&self.path)));
            self.lost = Some(self.lost(&all, dir, beside));
        }
        (self, false)
    }

    /// What is known of originals that were not found.
    fn lost(&self, all: &[Place], dir: Option<&Path>, beside: Option<PathBuf>) -> Lost {
        let name = name(&self.path);
        let mut why = format!("CopperCraft can't find {name} on this computer");
        if beside.is_some() {
            why += &format!(" (the {name} beside the project does not hold what this design was imported from)");
        }
        let mut near: Vec<PathBuf> = vec![];
        for p in all.iter().rev().flat_map(|p| p.there(dir.unwrap_or(Path::new("/")))) {
            if !near.contains(&p) {
                near.push(p);
            }
        }
        if !near.is_empty() {
            let named: Vec<String> = near.iter().take(NAMED).map(|p| p.display().to_string()).collect();
            why += &format!(". Projects made from the same files have them at {}", named.join(" and "));
        }
        near.extend(beside);
        Lost { why, near }
    }
}

/// Give the sheet symbols of `sheet` that name a file outside the project's folder the name that
/// document has here, by its place in `away`, or else only the file's own.
pub fn plain_symbols(sheet: &mut crate::sch::Sheet, away: &BTreeMap<String, String>) {
    for i in &mut sheet.items {
        if let crate::sch::Kind::SheetSymbol(s) = &mut i.kind && outside(&s.file) {
            let named = away.iter().find(|(_, p)| plain_path(p) == plain_path(&s.file)).map_or_else(|| last(&s.file).to_string(), |(n, _)| n.clone());
            s.file = named;
        }
    }
}

impl crate::Project {
    /// Give imported documents other names, by the old ones in small letters, also where objects
    /// say what file they came from.
    pub fn rename_documents(&mut self, to: &HashMap<String, String>) {
        let now = |file: &mut String| if let Some(new) = to.get(&file.to_lowercase()) { file.clone_from(new) };
        let origin = |o: &mut Option<crate::Origin>| if let Some(o) = o { now(&mut o.file) };
        for s in &mut self.sheets {
            if s.imported > 0 {
                now(&mut s.file);
            }
            s.items.iter_mut().for_each(|i| origin(&mut i.origin));
        }
        for b in &mut self.boards {
            let b = &mut **b;
            if b.imported > 0 {
                now(&mut b.file);
            }
            b.items.iter_mut().chain(b.shelved.iter_mut()).for_each(|i| origin(&mut i.origin));
            for c in &mut b.components {
                origin(&mut c.origin);
                c.footprint.items.iter_mut().for_each(|i| origin(&mut i.origin));
                c.footprint.bodies.iter_mut().for_each(|b| origin(&mut b.origin));
            }
        }
    }

    /// Older versions called a document outside the folder of the Altium project by its path. Give
    /// it the name it would get now, so that the next save does not hold the path.
    pub(crate) fn plain_documents(&mut self) {
        let docs: Vec<String> = self.sheets.iter().map(|s| s.file.clone()).chain(self.boards.iter().map(|b| b.file.clone())).collect();
        let link = self.altium.clone().unwrap_or_default();
        let symbols = |s: &crate::sch::Sheet| s.items.iter().any(|i| matches!(&i.kind, crate::sch::Kind::SheetSymbol(s) if outside(&s.file)));
        if !docs.iter().chain(link.files.keys()).any(|f| outside(f)) && !self.sheets.iter().any(|s| symbols(s)) {
            return;
        }
        let mut taken: BTreeSet<String> = docs.iter().chain(link.files.keys()).filter(|f| !outside(f) && !f.contains('/')).map(|f| f.to_lowercase()).collect();
        let mut to = HashMap::new();
        for f in docs.iter().filter(|f| outside(f)) {
            to.entry(f.to_lowercase()).or_insert_with(|| free_name(last(f), &mut taken));
        }
        let (mut files, mut away) = (link.files.clone(), link.away.clone());
        for (f, h) in link.files.iter().filter(|(f, _)| outside(f)) {
            let second = to.iter().find(|(old, _)| plain_path(old) == plain_path(f)).map(|(_, n)| n.clone());
            // The first of its name has only that.
            let first = || docs.iter().find(|d| !outside(d) && !link.files.contains_key(*d) && self.altium_path(d) == Some(f)).cloned();
            let name = second.or_else(first).unwrap_or_else(|| free_name(last(f), &mut taken));
            files.remove(f);
            files.insert(name.clone(), h.clone());
            if !full(f) || Path::new(f).is_absolute() {
                away.insert(name, f.clone());
            }
        }
        self.rename_documents(&to);
        for s in self.sheets.iter_mut().filter(|s| symbols(s)) {
            plain_symbols(s, &away);
        }
        // The top sheet is named by its file.
        for x in &mut self.params {
            if let Some(new) = to.get(&x.value.to_lowercase()) {
                x.value.clone_from(new);
            }
        }
        if let Some(l) = &mut self.altium {
            (l.files, l.away) = (files, away);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(files: &[&str]) -> Vec<String> {
        document_names(&files.iter().map(|f| f.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_document_outside_the_folder_has_no_path_for_a_name() {
        assert_eq!(names(&["sub/A.SchDoc", "../ann/A.SchDoc", "x/A.SchDoc", "A 2.SchDoc", "/Users/ann/a.SchDoc"]), ["A.SchDoc", "A 3.SchDoc", "x/A.SchDoc", "A 2.SchDoc", "a 4.SchDoc"]);
        assert_eq!(names(&["../ann/A.SchDoc", "A.SchDoc", r"C:\ann\B.SchDoc"]), ["A 2.SchDoc", "A.SchDoc", "B.SchDoc"]);
        for (f, out) in [("sub/../A", false), ("sub/../../ann/A", true), ("../A", true), (r"..\A", true), ("home/ann/A", false), (r"\\server\A", true), ("D:/A", true), ("...A", false)] {
            assert_eq!(outside(f), out, "{f}");
        }
        assert!(may_be("A 3.SchDoc", "../ann/a.schdoc") && !may_be("AB 3.SchDoc", "../ann/A.SchDoc") && !may_be("A x.SchDoc", "../A.SchDoc"));
    }

    /// A project from another system names the original by a path that means nothing here.
    #[test]
    fn a_path_of_another_system_leaves_only_the_name() {
        let dir = real(&std::env::temp_dir());
        #[cfg(not(windows))]
        let others = [r"C:\Users\ann\Altium\P.PrjPcb", "C:/Users/ann/P.PrjPcb", r"\\server\ann\P.PrjPcb"];
        #[cfg(windows)]
        let others = ["/Users/ann/P.PrjPcb", "/home/ann/Altium/P.PrjPcb"];
        for other in others {
            let l = AltiumLink { path: other.into(), ..Default::default() }.read_in(&dir);
            let saved = l.shared_from(&dir);
            assert_eq!((l.path, saved.path, saved.elsewhere), (dir.join("P.PrjPcb"), "P.PrjPcb".into(), true), "{other}");
        }
    }
}
