//! The 3D models a library brought along when it was written, and the session's copies of its
//! parts, which name them as the file does.

use crate::Session;
use crate::footprints::same_file;
use coppercraft_parts::{Part, is_beside, whole_paths};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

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

/// What a library part in `dir` names as `model`, when it can be read.
fn held(dir: Option<&Path>, model: &str) -> Option<Vec<u8>> {
    std::fs::read(if is_beside(model) { dir?.join(model) } else { model.into() }).ok()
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

/// Whether two parts with paths from `dir` are one, though they may name the same models in other ways.
pub(crate) fn alike(dir: Option<&Path>, a: &Part, b: &Part) -> bool {
    alike_but_models(a, b) && a.models().zip(b.models()).all(|(m, n)| m == n || held(dir, m).is_some_and(|h| held(dir, n) == Some(h)))
}

/// Whether a model of `part` is away now.
pub(crate) fn lacks_model(dir: Option<&Path>, part: &Part) -> bool {
    part.models().any(|m| !m.starts_with("${") && held(dir, m).is_none())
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
                if held(Some(from), m).is_some_and(|was| held(Some(&dir), m) != Some(was)) { whole_paths(from, [m]) }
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
