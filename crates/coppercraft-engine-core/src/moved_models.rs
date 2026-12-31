//! The 3D models a library brought along when it was written, and the session's copies of its
//! parts, which name them as the file does.

use crate::Session;
use crate::footprints::same_file;
use coppercraft_parts::{Part, is_beside, whole_paths};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Library `file` was written, and names some models by other paths than before.
#[derive(Debug, Clone)]
pub struct MovedModels {
    pub file: PathBuf,
    /// The folder its relative paths were from, when it was another one.
    pub from: Option<PathBuf>,
    /// Each path as it was, and as it is now.
    pub paths: BTreeMap<String, String>,
    /// The model files copied.
    pub made: Vec<PathBuf>,
}

/// The file that a library part in `dir` names as `model`.
fn file_of(dir: Option<&Path>, model: &str) -> Option<PathBuf> {
    Some(if is_beside(model) { dir?.join(model) } else { model.into() })
}

/// The size of a file and when it was changed and made.
type Stamp = (u64, SystemTime, Option<SystemTime>);

fn stamp(file: &Path) -> Option<Stamp> {
    let m = file.metadata().ok().filter(|m| m.is_file())?;
    Some((m.len(), m.modified().ok()?, m.created().ok()))
}

/// The pairs of model files found to hold the same, each with its [`Stamp`] then: a save reads them
/// again only when one has changed since. A session and its clones share it.
#[derive(Debug, Clone, Default)]
pub struct SameFiles(Arc<Mutex<BTreeMap<[PathBuf; 2], [Stamp; 2]>>>);

impl SameFiles {
    /// Whether two parts with paths from `dir` are one, though they may name the same models in other ways.
    pub(crate) fn alike(&self, dir: Option<&Path>, a: &Part, b: &Part) -> bool {
        let same = |m, n| Some(self.same(&file_of(dir, m)?, &file_of(dir, n)?));
        alike_but_models(a, b) && a.models().zip(b.models()).all(|(m, n)| m == n || same(m, n) == Some(true))
    }

    /// The path from `dir` of a file in there known to hold what `file` does, when neither has changed since.
    pub fn copy_in(&self, dir: &Path, file: &Path) -> Option<String> {
        let (dir, file) = (std::path::absolute(dir).ok()?, std::path::absolute(file).ok()?);
        let known = self.0.lock().ok()?;
        let copies = known.range([file.clone(), dir.clone()]..).take_while(|(pair, _)| pair[0] == file && pair[1].starts_with(&dir));
        let copy = copies.filter(|(pair, was)| stamp(&pair[0]) == Some(was[0]) && stamp(&pair[1]) == Some(was[1])).map(|(pair, _)| &pair[1]).next()?;
        Some(copy.strip_prefix(&dir).ok()?.to_str()?.replace('\\', "/"))
    }

    /// Whether two files hold the same. No when one cannot be read.
    pub fn same(&self, a: &Path, b: &Path) -> bool {
        let stamps = || Some([stamp(a)?, stamp(b)?]);
        let read = || std::fs::read(a).is_ok_and(|a| std::fs::read(b).is_ok_and(|b| a == b));
        let (Some(was), Ok(a_at), Ok(b_at)) = (stamps(), std::path::absolute(a), std::path::absolute(b)) else { return read() };
        let pair = [a_at, b_at];
        if self.0.lock().is_ok_and(|known| known.get(&pair) == Some(&was)) { return true }
        if was[0].0 != was[1].0 || !read() { return false }
        // One changed just now could change again and keep its time: some disks count in steps of two seconds.
        let settled = was.iter().all(|s| s.1.elapsed().is_ok_and(|t| t > Duration::from_secs(2)));
        if settled && stamps() == Some(was) && let Ok(mut known) = self.0.lock() { known.insert(pair, was); }
        true
    }
}

/// Whether two parts differ at most in how they name their models.
pub(crate) fn alike_but_models(a: &Part, b: &Part) -> bool {
    let bare = |p: &Part| {
        let mut p = p.clone();
        p.models_mut().for_each(|m| *m = "model".into());
        p
    };
    a == b || bare(a) == bare(b)
}

/// Whether a model of `part` is away now.
pub(crate) fn lacks_model(dir: Option<&Path>, part: &Part) -> bool {
    let there = |m| file_of(dir, m).is_some_and(|f| f.is_file() && std::fs::File::open(f).is_ok());
    part.models().any(|m| !m.starts_with("${") && !there(m))
}

impl Session {
    /// The folder that the paths of `part`, as the loaded library has it, are from.
    pub fn listed_dir(&self, part: &Part) -> Option<PathBuf> {
        let alone = || self.footprints.iter().find(|f| f.part == *part)?.file.clone();
        let pinned = || self.pinned.get(&part.id).filter(|_| !self.project_parts.contains(&part.id)).map(|(_, f)| f.clone());
        pinned().or_else(alone).or_else(|| self.project_lib_path())?.parent().map(Path::to_path_buf)
    }

    /// `part` of the loaded library with paths that hold in the project's own library too.
    pub fn for_own_library(&self, mut part: Part) -> Part {
        if part.models().any(is_beside) && let Some(dir) = self.listed_dir(&part).filter(|d| !self.is_own_dir(d)) {
            whole_paths(&dir, part.models_mut());
        }
        part
    }

    /// The folder of the project's own library.
    pub fn own_dir(&self) -> Option<PathBuf> {
        self.project_lib_path()?.parent().map(Path::to_path_buf)
    }

    pub(crate) fn is_own_dir(&self, dir: &Path) -> bool {
        self.own_dir().is_some_and(|own| same_file(&own, dir))
    }

    /// Put `change` to every model path of the open part `id`: as it is, as saved, and in each step to undo or redo.
    pub fn each_open_model(&mut self, id: &str, mut change: impl FnMut(&mut String)) {
        let steps = self.undo.iter_mut().chain(&mut self.redo).flat_map(|step| &mut step.2);
        steps.chain(&mut self.editing).chain(self.saved_parts.get_mut(id)).filter(|p| p.id == id).flat_map(Part::models_mut).for_each(&mut change);
        let base = self.footprint_base.get_mut(id).and_then(Option::as_mut);
        base.into_iter().flat_map(|f| &mut f.bodies).map(|b| &mut b.file).filter(|f| !f.is_empty()).for_each(change);
    }

    /// Name the models as the library file just written does.
    pub fn follow_models(&mut self, moved: MovedModels) {
        let own = self.project_lib_path().filter(|own| same_file(own, &moved.file));
        let there = |s: &Session, id: &str| s.part_files.get(id).map_or(own.is_some(), |f| same_file(f, &moved.file));
        let dir = moved.file.parent().unwrap_or(Path::new("")).to_path_buf();
        let name = |m: &mut String| {
            if let Some(now) = moved.paths.get(m) {
                m.clone_from(now);
            } else if let Some(from) = moved.from.as_ref().filter(|_| is_beside(m)) {
                // One that did not come along, such as that of an edit not saved, stays where it was.
                if std::fs::read(from.join(&*m)).is_ok_and(|was| std::fs::read(dir.join(&*m)).ok() != Some(was)) { whole_paths(from, [m]) }
            }
        };
        if !moved.paths.is_empty() || moved.from.is_some() {
            let ids: BTreeSet<String> = self.undo.iter().chain(&self.redo).flat_map(|step| &step.2).chain(&self.editing).map(|p| p.id.clone()).collect();
            for id in ids.iter().filter(|id| there(self, id)).collect::<Vec<_>>() {
                self.each_open_model(id, name);
            }
            if own.is_some() {
                let base = self.library.base;
                let parts = self.library.parts.iter_mut().skip(base).filter(|p| self.project_parts.contains(&p.id));
                parts.chain(self.footprints.iter_mut().filter(|f| f.library == "Project").map(|f| &mut f.part)).flat_map(Part::models_mut).for_each(name);
            }
        }
        self.moved_models.push(moved);
    }
}
