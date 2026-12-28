//! The 3D models that the files of a pinned library name: they are committed with it.

use super::{check_local_file, git_output, refuse};
use crate::Result;
use coppercraft_engine_core::footprints::same_file;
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

/// Before `rev` is checked out: files that it brings and that are already there without git knowing them. Those that
/// are the same go into the index, so that git goes on, and are returned; another one is never replaced.
pub(super) fn make_way(dir: &Path, rev: &str) -> Result<BTreeSet<String>> {
    // What git cannot tell here, the checkout itself refuses.
    let coming = git_output(Some(dir), &["diff", "--name-only", "--no-renames", "--diff-filter=A", "-z", "HEAD", rev], None).unwrap_or_default();
    let mut there: BTreeSet<String> = coming.split_terminator('\0').filter(|f| dir.join(f).symlink_metadata().is_ok()).map(String::from).collect();
    if !there.is_empty() {
        // Where case does not count, it can be the file that git has by the name in other letters.
        let tracked = git_output(Some(dir), &["ls-files", "-z"], None).map_err(refuse)?;
        there.retain(|f| !tracked.split_terminator('\0').any(|t| t != f && t.to_lowercase() == f.to_lowercase() && same_file(&dir.join(t), &dir.join(f))));
    }
    let (mut same, mut other) = (BTreeSet::new(), vec![]);
    for f in there {
        let is = |args: &[&str]| git_output(Some(dir), args, None).ok();
        let file = dir.join(&f).symlink_metadata().is_ok_and(|m| m.is_file());
        if file && is(&["hash-object", "--", &f]).is_some_and(|h| is(&["rev-parse", &format!("{rev}:{f}")]) == Some(h)) { same.insert(f); } else { other.push(f) }
    }
    if !other.is_empty() {
        return Err(refuse(format!("{} in {} would be replaced: git does not have it there, and the library now brings a different one of that name. To keep yours, rename it (attach a renamed 3D model again with part.model.set where your parts name it); if you do not need it, delete it. Then run this again", other.join(", "), dir.display())));
    }
    for_paths(dir, &["add", "-f"], &same, None).map_err(refuse)?;
    Ok(same)
}
