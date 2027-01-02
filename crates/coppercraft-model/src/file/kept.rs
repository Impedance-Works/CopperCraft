//! The sheets and boards that somebody else added to the `.ccprj` since this session read it: a
//! save keeps them there, with their files and the models and pictures they show.

use super::{DocRef, LogoRef, ModelRef, Previous, dir_of, listed_in, locate, parse_board, parse_sheet, removed::Left, seen::{Seen, older}};
use crate::{Id, Project, pcb::Board, sch::Sheet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A sheet or board as the `.ccprj` lists it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Entry {
    pub id: Id,
    pub sheet: bool,
    /// Its path from the project folder.
    pub rel: String,
}

/// What a save keeps of others' work.
#[derive(Default)]
pub struct Keeps {
    pub docs: Vec<Entry>,
    /// The name and file name each of `docs` that can be read gives itself, lower case.
    pub sheet_names: BTreeSet<String>,
    pub board_names: BTreeSet<String>,
    /// The models their boards show: id and path.
    pub models: Vec<(Id, String)>,
    /// The next unused id of the project on disk.
    pub next_id: u64,
    pub(super) model_refs: Vec<ModelRef>,
    pub(super) images: BTreeSet<String>,
}

impl Previous {
    /// Set apart the documents this session never had: they are not its own to write or drop.
    /// Returns a warning for each kept document whose file is not there.
    pub(super) fn set_apart(&mut self, left: &Left, dir: &Path) -> Vec<String> {
        let Some(known) = left.known(dir) else { return vec![] };
        if self.absent {
            // The list is missing or unreadable: the session's own entries stand for it.
            self.order = known.iter().cloned().collect();
            self.files = known.iter().map(|e| e.rel.clone()).collect();
            let own = |sheet: bool| known.iter().rev().filter(|e| e.sheet == sheet).map(|e| (e.id, e.rel.clone())).collect();
            (self.sheets, self.boards) = (own(true), own(false));
            self.kept.clear();
            return vec![];
        }
        let there = |e: &Entry| super::relative(&e.rel).is_ok_and(|r| dir.join(r).exists());
        self.kept = self.order.iter().filter(|e| !known.contains(e)).cloned().collect();
        let warnings = self
            .kept
            .iter()
            .filter(|e| !there(e))
            .map(|e| format!("{} is missing: put it back, or take its line out of the .ccprj file", dir.join(&e.rel).display()))
            .collect();
        // The first of two with one id, as `previous` has it.
        let own = |sheet: bool| self.order.iter().rev().filter(|e| e.sheet == sheet && known.contains(e)).map(|e| (e.id, e.rel.clone())).collect();
        (self.sheets, self.boards) = (own(true), own(false));
        warnings
    }

    /// What goes with the documents set apart. One that cannot be read may show any of it.
    pub(super) fn keeps(&self, dir: &Path) -> Keeps {
        let mut out = Keeps { docs: self.kept.clone(), next_id: self.next_id, ..Default::default() };
        let (mut models, mut unread) = (BTreeSet::new(), false);
        let listed: BTreeSet<&str> = self.sheets.values().chain(self.boards.values()).chain(self.kept.iter().map(|e| &e.rel)).chain(self.models.iter().map(|m| &m.path)).map(String::as_str).collect();
        let picture = |f: &String| f.starts_with("images/") && super::has_ext(Path::new(f), "png") && !listed.contains(f.as_str());
        let mut shown = |text: &str| out.images.extend(self.files.iter().filter(|f| picture(f) && Path::new(f).file_stem().and_then(|h| h.to_str()).is_some_and(|h| text.contains(h))).cloned());
        for e in &self.kept {
            let text = std::fs::read_to_string(dir.join(&e.rel)).unwrap_or_default();
            if e.sheet {
                shown(&text);
                match parse_sheet(&text, &e.rel) {
                    Ok(s) => out.sheet_names.extend([s.name.to_lowercase(), s.file.to_lowercase()]),
                    Err(_) => unread = true,
                }
            } else {
                match parse_board(&text, &e.rel) {
                    Ok(b) => {
                        out.board_names.extend([b.name.to_lowercase(), b.file.to_lowercase()]);
                        models.extend(b.components.iter().flat_map(|c| &c.footprint.bodies).filter_map(|b| b.model));
                    }
                    Err(_) => unread = true,
                }
            }
        }
        if unread {
            out.images.extend(self.files.iter().filter(|f| picture(f)).cloned());
        }
        out.model_refs = self.models.iter().filter(|m| unread || models.contains(&m.id)).cloned().collect();
        out.models = out.model_refs.iter().map(|m| (m.id, m.path.clone())).collect();
        out
    }

    /// `ours` with the entries set apart where the `.ccprj` had them: each after the one before it.
    pub(super) fn in_place(&self, ours: Vec<DocRef>, sheet: bool) -> Vec<DocRef> {
        let (mut out, order) = (ours, self.order.iter().filter(|e| e.sheet == sheet).collect::<Vec<_>>());
        for (n, e) in order.iter().enumerate().filter(|(_, e)| self.kept.contains(e)) {
            let at = order[..n].iter().rev().find_map(|b| out.iter().position(|o| o.path == b.rel)).map_or(0, |i| i + 1);
            out.insert(at, DocRef { id: e.id, path: e.rel.clone() });
        }
        out
    }
}

impl Keeps {
    /// The picture lines of a `.ccprj`: `ours` and the kept ones, in order.
    pub(super) fn images_with(&self, ours: impl Iterator<Item = String>) -> Vec<LogoRef> {
        ours.chain(self.images.iter().cloned()).collect::<BTreeSet<_>>().into_iter().map(|path| LogoRef { path }).collect()
    }
}

/// Whether some of `now` is among `ours` as it is, or it has none.
fn share<'a, T: PartialEq + 'a>(now: impl ExactSizeIterator<Item = &'a T>, mut ours: impl Iterator<Item = &'a T>) -> bool {
    let now: Vec<&T> = now.collect();
    now.is_empty() || ours.any(|o| now.contains(&o))
}

/// Whether the file of `e` has the name that [`super::doc_paths`] gives a document called `name`
/// with its id.
fn named_after(e: &Entry, name: &str, fallback: &str) -> bool {
    let stem = Path::new(&e.rel).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Some(rest) = stem.strip_prefix(&super::sanitise(name, fallback).to_lowercase()) else { return false };
    let again = |n: &str| n.is_empty() || n.strip_prefix('-').is_some_and(|n| !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u32>().is_ok_and(|n| n >= 2));
    rest.is_empty() || rest.strip_prefix(&format!("-{}", e.id.0)).is_some_and(again)
}

/// The documents of the `.ccprj` at `header` that `project`, autosaved at `at`, had too, for an
/// autosave that does not say: those with an id it has, unless they were saved since and hold
/// something else. A wrong no makes a copy, and a wrong yes would lose somebody's work.
/// Known gap: what somebody else saved before `at` cannot be told from what `project` was made
/// from. But one with an id it has not is not its own, nor is one of another name that shares
/// nothing with the one here, which else is that one before it was renamed. One that is as new
/// has nothing to lose; one with only an outline, a sheet size or the like set has. Of one whose
/// file is missing only the file's name can tell.
fn shared_with(project: &Project, header: &Path, at: Option<SystemTime>) -> BTreeSet<Entry> {
    let dir = dir_of(header);
    let had = |e: &Entry| {
        let file = dir.join(super::relative(&e.rel).ok()?);
        if !file.exists() {
            return Some(if e.sheet { project.sheets.iter().any(|s| s.id == e.id && named_after(e, &s.name, "Sheet")) } else { project.boards.iter().any(|b| b.id == e.id && named_after(e, &b.name, "Board")) });
        }
        let text = std::fs::read_to_string(&file).ok()?;
        let (same, ours) = if e.sheet {
            let (now, ours) = (parse_sheet(&text, &e.rel).ok()?, project.sheets.iter().find(|s| s.id == e.id)?);
            (now == **ours, now.name == ours.name || now == Sheet::new(now.id, &now.name, now.file.clone()) || !now.items.is_empty() && share(now.items.iter(), ours.items.iter()))
        } else {
            let (now, ours) = (parse_board(&text, &e.rel).ok()?, project.boards.iter().find(|b| b.id == e.id)?);
            let shares = || !(now.items.is_empty() && now.components.is_empty()) && share(now.items.iter(), ours.items.iter()) && share(now.components.iter(), ours.components.iter());
            (now == **ours, now.name == ours.name || now == Board { file: now.file.clone(), ..Board::new(now.id, &now.name) } || shares())
        };
        Some(same || ours && older(&file, at))
    };
    super::read_previous(header).order.into_iter().filter(|e| had(e) == Some(true)).collect()
}

/// What the session that autosaved `project` to `autosave` knew of the project at `header`, when
/// it left no word of that: its documents there, and the files, which it cannot be sure of.
pub fn guess_known(project: &Project, header: &Path, autosave: &Path) -> (BTreeSet<Entry>, Seen) {
    let at = autosave.metadata().and_then(|m| m.modified()).ok();
    let (docs, dir) = (shared_with(project, header, at), dir_of(header));
    let theirs: Vec<PathBuf> = super::read_previous(header).order.iter().filter(|e| !docs.contains(e)).filter_map(|e| Some(dir.join(super::relative(&e.rel).ok()?))).filter(|f| f.exists()).collect();
    let seen = Seen::since(header, at, !theirs.is_empty()).without(&theirs);
    (docs, seen)
}

/// The name a listed sheet or board is shown by: its file's name, without its folder.
pub fn listed_name(rel: &str) -> String {
    Path::new(rel).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| rel.to_string())
}

/// The sheets and boards that the `.ccprj` at `path` lists whose files were not there when `project` was opened.
pub fn missing_documents(project: &Project, path: &Path) -> Vec<Entry> {
    let Ok(header) = locate(path) else { return vec![] };
    let dir = dir_of(&header);
    super::read_previous(&header).order.into_iter().filter(|e| !super::relative(&e.rel).is_ok_and(|r| dir.join(r).exists())).filter(|e| project.left.path(&dir, e.id) == Some(e.rel.as_str())).collect()
}

/// The names of the sheets that the `.ccprj` at `path` lists and `project` does not hold because
/// their files were not there: also those put back since, until the project is opened again.
pub fn sheets_not_opened(project: &Project, path: &Path) -> Vec<String> {
    let Ok(header) = locate(path) else { return vec![] };
    let dir = dir_of(&header);
    let absent = |e: &Entry| project.left.was_gone(e) || !super::relative(&e.rel).is_ok_and(|r| dir.join(r).exists());
    listed_in(project, &header).kept.iter().filter(|e| e.sheet && absent(e)).map(|e| listed_name(&e.rel)).collect()
}

/// What a save of `project` to `path`, its own file, keeps of others' work.
pub fn keeps(project: &Project, path: &Path) -> Keeps {
    let Ok(header) = locate(path) else { return Keeps::default() };
    listed_in(project, &header).keeps(&dir_of(&header))
}

/// The files of the documents that a save of `project` to `path`, its own file, keeps in the
/// `.ccprj` though `project` never had them.
pub fn kept_files(project: &Project, path: &Path) -> Vec<PathBuf> {
    let Ok(header) = locate(path) else { return vec![] };
    let dir = dir_of(&header);
    listed_in(project, &header).kept.iter().map(|e| dir.join(&e.rel)).collect()
}

