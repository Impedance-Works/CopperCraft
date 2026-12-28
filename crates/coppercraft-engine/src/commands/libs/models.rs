//! The 3D models that the files of a pinned library name: they are committed with it.

use super::{check_local_file, git_output, refuse};
use crate::Result;
use coppercraft_parts::{cclib::Contents, is_beside};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// The models named by the files of a library, from the top of its checkout.
pub(super) struct Named {
    files: BTreeSet<String>,
    /// As the library names them: not there, not a model, or not in the checkout under that name.
    pub missing: BTreeSet<String>,
}

impl Named {
    pub fn of(dir: &Path, libs: &mut [(PathBuf, Contents)]) -> Named {
        let mut named = Named { files: BTreeSet::new(), missing: BTreeSet::new() };
        for (lib, c) in libs {
            for m in c.models_mut().filter(|m| !m.starts_with("${")) {
                match inside(dir, lib, m) {
                    Some(file) => named.files.insert(file),
                    None => named.missing.insert(m.clone()),
                };
            }
        }
        named
    }

    /// Those that the last commit does not have as they are now.
    pub fn changed(&self, dir: &Path) -> Result<BTreeSet<String>> {
        let tracked = for_paths(dir, &["diff", "--name-only", "--no-renames", "-z", "HEAD"], &self.files, None).map_err(refuse)?;
        let new = for_paths(dir, &["ls-files", "--others", "-z"], &self.files, None).map_err(refuse)?;
        Ok(tracked.split_terminator('\0').chain(new.split_terminator('\0')).map(String::from).collect())
    }

    /// What to do after the commit.
    pub fn next(&self) -> String {
        let models = if self.missing.is_empty() { "" } else { "; others will not have the 3D models in `models_missing`: attach each again with part.model.set, save the part and commit once more" };
        format!("save the project to keep the new pin; other projects get the parts with library.update{models}")
    }
}

/// The path in the checkout `dir` of what the library file `lib` names as `model`, when it is a model that others get by that name.
fn inside(dir: &Path, lib: &Path, model: &str) -> Option<String> {
    let mut at = PathBuf::new();
    for c in lib.parent()?.strip_prefix(dir).ok()?.join(model).components() {
        match c {
            Component::Normal(name) => at.push(name),
            Component::ParentDir if at.pop() => {}
            Component::CurDir => {}
            _ => return None,
        }
    }
    let file = coppercraft_models::step_file(dir.join(at));
    let rel = file.strip_prefix(dir).ok()?.to_str()?.replace('\\', "/");
    // Where case does not count, a file can be there by a name that others will not find.
    let named = super::super::carry::spelled(dir, &rel).contains(&rel);
    (is_beside(model) && named && check_local_file(dir, &file).is_ok() && super::super::part_3d::check_step(&file).is_ok()).then_some(rel)
}

/// Run git with `args` for these paths, some at a time as a command line has a limit; what it said.
pub(super) fn for_paths(dir: &Path, args: &[&str], paths: &BTreeSet<String>, index: Option<&Path>) -> std::result::Result<String, String> {
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    paths.chunks(100).map(|some| git_output(Some(dir), &[&["--literal-pathspecs"], args, &["--"], some].concat(), index)).collect()
}
