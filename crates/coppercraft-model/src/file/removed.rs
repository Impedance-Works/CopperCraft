//! What becomes of the file of a sheet or board that is taken out of the project. It stays where
//! it is unless its deletion was asked for: then the next save moves it to the system's Trash.

use super::{Entry, Previous, dir_of, in_folder, listed_in, locate, projects_in, read_previous, relative, seen::hash, whole::there};
use crate::{Id, Project};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A document taken out of the project whose file the next save moves to the Trash.
#[derive(Debug, Clone, PartialEq)]
pub struct Doomed {
    pub id: Id,
    /// The file that was agreed to, as [`DocFile::path`] gives it: no other one is touched.
    pub file: PathBuf,
}

/// Where documents that the `.ccprj` in `dir` does not list had their files, and what each held
/// then (nothing for one that is gone). Undo after a save brings a document back: it is saved to
/// its own file again, unless that has been changed since.
#[derive(Debug, Clone, Default)]
pub struct Left {
    dir: PathBuf,
    docs: BTreeMap<Id, (String, Option<u64>)>,
    /// The names the sheets had when their files were last read or saved.
    names: BTreeMap<Id, String>,
    /// The documents this session read from the `.ccprj` in `dir`, or left in it with its last save.
    /// Any other it lists is somebody else's, also one with an id that was known: ids are used
    /// again. None when that is not known, as outside a session.
    known: Option<BTreeSet<Entry>>,
}

/// About the files, not the design: two projects that differ only in this are the same.
impl PartialEq for Left {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Left {
    /// Note that document `id` has the file `rel`, a path from the project folder `dir`, as it is now.
    pub fn note(&mut self, dir: &Path, id: Id, rel: &str) {
        let dir = real(dir);
        if self.dir != dir {
            *self = Left { dir, ..Default::default() };
        }
        let holds = hash(&self.dir.join(rel));
        self.docs.insert(id, (rel.into(), holds));
    }

    /// Note the file and name of each document the `.ccprj` at `header` lists.
    pub fn remember(&mut self, header: &Path, sheets: &[(Id, String)]) {
        let dir = dir_of(header);
        if self.dir != real(&dir) {
            *self = Left { dir: real(&dir), ..Default::default() };
        }
        for e in read_previous(header).order {
            if !self.docs.contains_key(&e.id) && super::relative(&e.rel).is_ok() {
                self.note(&dir, e.id, &e.rel);
            }
        }
        for (id, name) in sheets {
            self.names.entry(*id).or_insert_with(|| name.clone());
        }
    }

    /// Remember that sheet `id` is now called `name`, after a save.
    pub fn named(&mut self, dir: &Path, id: Id, name: &str) {
        let dir = real(dir);
        if self.dir != dir {
            *self = Left { dir, ..Default::default() };
        }
        self.names.insert(id, name.to_string());
    }

    /// The name sheet `id` had when the project in `dir` was last read or saved.
    pub fn was_named(&self, dir: &Path, id: Id) -> Option<&str> {
        if self.dir != real(dir) {
            return None;
        }
        self.names.get(&id).map(String::as_str)
    }

    /// Whether the file of document `id` at `rel` changed since it was last read or saved: None
    /// when that is not known.
    pub fn changed_since(&self, dir: &Path, id: Id, rel: &str) -> Option<bool> {
        if self.dir != real(dir) {
            return None;
        }
        let (was, held) = self.docs.get(&id)?;
        if was.as_str() != rel {
            return None;
        }
        Some(match hash(&self.dir.join(rel)) {
            Some(now) => *held != Some(now),
            None => held.is_some(),
        })
    }

    /// This session has just read the `.ccprj` at `header`, or saved to it: it knows what that
    /// lists but for `kept`.
    pub fn know(&mut self, header: &Path, kept: &[Entry]) {
        let dir = real(&dir_of(header));
        if self.dir != dir {
            *self = Left { dir, ..Default::default() };
        }
        self.known = Some(read_previous(header).order.into_iter().filter(|e| !kept.contains(e)).collect());
    }

    /// This session goes on from another that knew `known` of what the `.ccprj` at `header` lists.
    pub fn knew(&mut self, header: &Path, known: BTreeSet<Entry>) {
        self.know(header, &[]);
        self.known = Some(known);
    }

    /// The documents in `ids` have new ids: their files go with them.
    pub fn renumber(&mut self, ids: &BTreeMap<Id, Id>) {
        self.docs = std::mem::take(&mut self.docs).into_iter().map(|(id, file)| (ids.get(&id).copied().unwrap_or(id), file)).collect();
        self.names = std::mem::take(&mut self.names).into_iter().map(|(id, name)| (ids.get(&id).copied().unwrap_or(id), name)).collect();
    }

    pub fn known(&self, dir: &Path) -> Option<&BTreeSet<Entry>> {
        self.known.as_ref().filter(|_| self.dir == real(dir))
    }

    /// Whether the file of `e` was not there when it was last looked at.
    pub(super) fn was_gone(&self, e: &Entry) -> bool {
        self.docs.get(&e.id).is_some_and(|(rel, held)| *rel == e.rel && held.is_none())
    }

    /// Whether both are of one project folder.
    pub fn same_place(&self, other: &Left) -> bool {
        self.dir == other.dir
    }

    /// Document `id` is a copy of a file, not that file itself.
    pub fn forget(&mut self, id: Id) {
        self.docs.remove(&id);
    }

    /// The path of document `id` from the project folder `dir`, when its file still holds what it
    /// did, or is gone.
    pub fn path(&self, dir: &Path, id: Id) -> Option<&str> {
        let (rel, held) = self.docs.get(&id)?;
        if self.dir != real(dir) {
            return None;
        }
        let file = self.dir.join(rel);
        (!there(&file) || held.is_some() && hash(&file) == *held).then_some(rel)
    }
}

/// Moves a file to the system's Trash, or leaves it where it is and says why it could not.
pub type Trash<'a> = &'a dyn Fn(&Path) -> Result<(), String>;

/// What [`super::save_own`] did.
pub struct Saved {
    /// The file written, which is the path to open it again.
    pub file: PathBuf,
    /// For [`Project::left`] from now on.
    pub left: Left,
    /// The files that should have gone to the Trash and are still there, and why.
    pub warnings: Vec<String>,
}

/// The file of one document of a saved project.
#[derive(Debug, Clone, PartialEq)]
pub struct DocFile {
    pub path: PathBuf,
    /// It is not in the project's own folder.
    pub outside: bool,
    /// What else has the same file: another document of this project, or another project.
    pub shared: Option<String>,
}

fn real(path: &Path) -> PathBuf {
    // The folder of a bare `p.ccprj` is "", the current one.
    let path = if path.as_os_str().is_empty() { Path::new(".") } else { path };
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The full path of a file, with its folder's links followed and its own not.
pub fn place(path: &Path) -> PathBuf {
    path.file_name().map_or_else(|| real(path), |name| real(&dir_of(path)).join(name))
}

impl Previous {
    /// Give the documents of `project` that the `.ccprj` in `dir` does not list the files they had.
    pub(super) fn recall(&mut self, project: &Project, dir: &Path) {
        let ids = project.sheets.iter().map(|s| (s.id, true)).chain(project.boards.iter().map(|b| (b.id, false)));
        for (id, sheet) in ids {
            let listed = if sheet { &self.sheets } else { &self.boards };
            if listed.contains_key(&id) {
                continue;
            }
            let Some(rel) = project.left.path(dir, id) else { continue };
            let is = |other: &String| other.to_lowercase() == rel.to_lowercase();
            if !self.sheets.values().chain(self.boards.values()).chain(self.kept.iter().map(|e| &e.rel)).any(is) {
                let docs = if sheet { &mut self.sheets } else { &mut self.boards };
                docs.insert(id, rel.into());
            }
        }
    }

    fn docs(&self) -> impl Iterator<Item = (Id, &String)> {
        self.sheets.iter().chain(&self.boards).map(|(id, rel)| (*id, rel))
    }
}

/// The file of the document `id` of the project saved at `saved`, there or not. None for one that
/// was never saved, and for a document opened without a project.
pub fn doc_file(project: &Project, saved: &Path, id: Id) -> Option<DocFile> {
    let header = locate(saved).ok()?;
    let dir = dir_of(&header);
    let prev = listed_in(project, &header);
    // Not `recall`: a file that two documents have must be found for both.
    let path = |id: Id| {
        let rel = prev.docs().find(|d| d.0 == id).map(|d| d.1.as_str()).or_else(|| project.left.path(&dir, id))?;
        Some(place(&dir.join(relative(rel).ok()?)))
    };
    let file = path(id)?;
    let names = project.sheets.iter().map(|s| (s.id, format!("sheet {}", s.name))).chain(project.boards.iter().map(|b| (b.id, format!("board {}", b.name))));
    let twin = names.filter(|n| n.0 != id).find(|n| path(n.0).is_some_and(|p| real(&p) == real(&file))).map(|n| n.1);
    Some(DocFile { outside: !file.starts_with(real(&dir)), shared: twin.or_else(|| other_project(&header, &file)), path: file })
}

/// Another project, in the folder of `header` or of `file`, that lists `file`.
pub fn other_project(header: &Path, file: &Path) -> Option<String> {
    let folders = BTreeSet::from([real(&dir_of(header)), real(&dir_of(file))]);
    let own = real(header);
    folders.iter().flat_map(|d| projects_in(d).unwrap_or_default()).filter(|p| real(p) != own).find(|p| {
        read_previous(p).docs().any(|(_, rel)| relative(rel).is_ok_and(|rel| real(&dir_of(p).join(rel)) == real(file)))
    }).map(|p| format!("the project {}", p.display()))
}

/// After a save to `header`: see to the files of the documents that `project` no longer has.
/// `written` are the files it saved.
pub(super) fn settle(project: &Project, header: &Path, prev: &Previous, written: &BTreeSet<PathBuf>, trash: Trash) -> (Left, Vec<String>) {
    let dir = dir_of(header);
    let has = |id: Id| project.sheets.iter().any(|s| s.id == id) || project.boards.iter().any(|b| b.id == id);
    let before = &project.left;
    let mut gone: BTreeMap<Id, String> = before.docs.keys().filter_map(|id| Some((*id, before.path(&dir, *id)?.to_string()))).collect();
    gone.extend(prev.docs().map(|(id, rel)| (id, rel.clone())));
    let mut left = if before.dir == real(&dir) { before.clone() } else { Left::default() };
    let mut warnings = vec![];
    for (id, rel) in gone.into_iter().filter(|(id, _)| !has(*id)) {
        let file = place(&dir.join(&rel));
        let asked = project.doomed.iter().any(|d| d.id == id && d.file == file);
        if asked && there(&file) && !written.contains(&real(&file)) {
            let done = match other_project(header, &file) {
                Some(other) => Err(format!("{other} has it too")),
                None => trash(&file),
            };
            let why = done.err().or_else(|| there(&file).then(|| "it is still there".into()));
            warnings.extend(why.map(|why| format!("{} was not deleted: {why}. The project no longer lists it. The next save tries again, or delete it yourself", file.display())));
        }
        left.note(&dir, id, &rel);
    }
    left.know(header, &prev.kept);
    (left, warnings)
}

/// The pictures that a sheet file in the project folder `dir` still shows, though the project
/// does not list that sheet: it could not be added back without them.
pub(super) fn still_shown(dir: &Path, prev: &Previous, pictures: &[&String]) -> BTreeSet<String> {
    if pictures.is_empty() {
        return BTreeSet::new();
    }
    let beside = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| super::has_ext(p, super::SHEET_EXT));
    let sheets: BTreeSet<PathBuf> = beside.chain(prev.sheets.values().filter(|r| in_folder(r)).map(|r| dir.join(r))).collect();
    let texts: Vec<String> = sheets.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
    let shown = |p: &str| Path::new(p).file_stem().and_then(|h| h.to_str()).is_some_and(|h| texts.iter().any(|t| t.contains(h)));
    pictures.iter().filter(|p| shown(p)).map(|p| p.to_string()).collect()
}

/// The sheets and boards that a save of `project` to `path`, its own file, takes out of the
/// `.ccprj` without having been asked to delete them: it lists them, and `project` has them no more.
pub fn unlisted_by_save(project: &Project, path: &Path) -> Vec<PathBuf> {
    let names = super::doc_names(project, Some(path));
    let kept: BTreeSet<String> = names.sheets.iter().chain(&names.boards).map(|n| n.to_lowercase()).collect();
    let Ok(file) = locate(path) else { return vec![] };
    let dir = dir_of(&file);
    listed_in(project, &file).docs().filter(|(_, rel)| in_folder(rel) && !kept.contains(&rel.to_lowercase())).map(|(id, rel)| (id, dir.join(rel)))
        .filter(|(id, f)| f.is_file() && !project.doomed.iter().any(|d| d.id == *id && d.file == place(f))).map(|d| d.1).collect()
}

/// Bring in the pictures that the sheets of `project`, opened from a lone file in `dir`, show.
pub fn load_pictures(project: &mut Project, dir: &Path) {
    let shown: BTreeSet<String> = project.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let crate::sch::Kind::Image(m) = &i.kind { Some(m.hash.clone()) } else { None }).collect();
    for hash in shown.into_iter().filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) {
        if !project.images.contains_key(&hash)
            && let Ok(png) = std::fs::read(dir.join(super::IMAGE_DIR).join(format!("{hash}.png")))
            && super::sha256_hex(&png) == hash
        {
            project.images.insert(hash, png);
        }
    }
}
