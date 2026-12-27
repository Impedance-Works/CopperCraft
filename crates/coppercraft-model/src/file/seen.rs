//! What a project's files held when it was read or last saved, so a save can tell that another
//! program, or git, has changed them since.

use super::{dir_of, kept::Entry, own_files};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The files of one project and a hash of what each held.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    files: Vec<(PathBuf, u64)>,
    /// The `.ccprj` and what it held itself.
    project: Option<(PathBuf, String)>,
    /// It goes on from an autosave that does not say what the files held: any may have changed.
    unsure: bool,
}

/// What a session knew of its project's files, for one that goes on with its work after a crash.
#[derive(Debug, Serialize, Deserialize)]
pub struct Known {
    /// The documents it had, or had read.
    pub docs: BTreeSet<Entry>,
    /// The hash of the `.ccprj` as it last read or wrote it, and what that held itself.
    header: u64,
    own: Option<String>,
    /// The hash of each sheet and board, by its path from the project folder.
    files: BTreeMap<String, u64>,
    /// See [`Seen::unsure`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unsure: bool,
}

impl Known {
    /// What a session that knows `docs` and saw `seen` of the project at `header` leaves; None
    /// when it saw nothing there.
    pub fn new(docs: BTreeSet<Entry>, seen: &Seen, header: &Path) -> Option<Known> {
        let dir = dir_of(header);
        let ((first, hash), rest) = seen.files.split_first()?;
        let files = rest.iter().map(|(f, h)| Some((f.strip_prefix(&dir).ok()?.to_str()?.to_string(), *h))).collect::<Option<_>>()?;
        (first == header).then(|| Known { docs, header: *hash, own: seen.project.as_ref().map(|p| p.1.clone()), files, unsure: seen.unsure })
    }

    /// What it saw of the project, which is at `header` now.
    pub fn seen(&self, header: &Path) -> Seen {
        let dir = dir_of(header);
        let docs = self.files.iter().map(|(rel, h)| (dir.join(rel), *h));
        Seen { files: std::iter::once((header.to_path_buf(), self.header)).chain(docs).collect(), project: self.own.clone().map(|own| (header.to_path_buf(), own)), unsure: self.unsure }
    }
}

/// What the `.ccprj` at `path` holds itself: all but the lists of documents, models and pictures
/// and the next id, which change with those, and the project's own library, which a save lists.
fn own_content(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut out = String::new();
    for line in text.lines() {
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(serde_json::Value::Object(mut o)) => {
                let own_library = o.get("library").is_some_and(|l| l["name"] == "project" && l["url"] == "");
                if own_library || ["sheet", "board", "model", "image"].iter().any(|k| o.contains_key(*k)) {
                    continue;
                }
                o.remove("next_id");
                out.push_str(&serde_json::Value::Object(o).to_string());
            }
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    Some(out)
}

/// How much of a file is read at once: a board can be 50 MB, and need not all be in memory again.
const PIECE: u64 = 1 << 18;

/// A hash of what the file holds. Every save reads the whole project with it, so it must be fast.
/// An autosave keeps it: one that another version of the program hashes otherwise is a file that
/// changed, so a question too many and never one too few.
pub(super) fn hash(path: &Path) -> Option<u64> {
    use std::hash::{BuildHasher, Hasher};
    let mut file = std::fs::File::open(path).ok()?;
    let mut h = foldhash::quality::FixedState::default().build_hasher();
    let mut piece = Vec::with_capacity(PIECE as usize);
    while file.by_ref().take(PIECE).read_to_end(&mut piece).ok()? > 0 {
        h.write(&piece);
        piece.clear();
    }
    Some(h.finish())
}

/// Whether `file` was last written before `at`: no when either is not known, or both are the same.
pub(super) fn older(file: &Path, at: Option<SystemTime>) -> bool {
    file.metadata().and_then(|m| m.modified()).ok().zip(at).is_some_and(|(saved, at)| saved < at)
}

impl Seen {
    /// The project at `path` as it is on disk now (nothing, when there is none yet).
    pub fn now(path: &Path) -> Seen {
        let files: Vec<_> = own_files(path).into_iter().filter_map(|f| hash(&f).map(|h| (f, h))).collect();
        let project = files.first().filter(|f| super::has_ext(&f.0, super::PROJECT_EXT)).and_then(|(f, _)| Some((f.clone(), own_content(f)?)));
        Seen { files, project, unsure: false }
    }

    /// This session wrote `files` just now, in a save that then failed: what they hold is no other
    /// program's.
    pub fn wrote(&mut self, files: &[PathBuf]) {
        let files: Vec<PathBuf> = files.iter().map(|f| super::place(f)).collect();
        for (file, was) in self.files.iter_mut().filter(|(f, _)| files.contains(&super::place(f))) {
            *was = hash(file).unwrap_or(*was);
        }
    }

    /// Leave out `files`: they are not this session's to write.
    pub fn without(mut self, files: &[PathBuf]) -> Seen {
        self.files.retain(|(f, _)| !files.contains(f));
        self
    }

    /// The project at `path` for a session that left no word of it, only when it was last heard of:
    /// it is unsure of them all, and a file saved since differs. `listed`: so has the `.ccprj`, which lists what it never read.
    /// `own` is the `.ccprj` it wrote itself last.
    pub fn since(path: &Path, at: Option<SystemTime>, listed: bool, own: &Path) -> Seen {
        let mut seen = Seen { unsure: true, ..Seen::now(path) };
        for (n, (file, hash)) in seen.files.iter_mut().enumerate() {
            let changed = !older(file, at);
            if changed || n == 0 && listed {
                *hash = !*hash;
            }
            if n == 0 && changed && let (Some(project), Some(own)) = (&mut seen.project, own_content(own)) {
                project.1 = own;
            }
        }
        seen
    }

    /// Whether it cannot tell which files changed, as the autosave it goes on from does not say.
    pub fn unsure(&self) -> bool {
        self.unsure
    }

    /// The files that a save must ask about: those that hold something else now, or all there are
    /// when it is unsure. One that is gone has nothing left to lose.
    pub fn changed(&self) -> Vec<PathBuf> {
        self.files.iter().filter(|(f, was)| if self.unsure { f.is_file() } else { hash(f).is_some_and(|h| h != *was) }).map(|(f, _)| f.clone()).collect()
    }

    /// Whether a file holds something else now, as far as it can tell.
    pub fn differs(&self) -> bool {
        self.files.iter().any(|(f, was)| hash(f).is_some_and(|h| h != *was))
    }

    /// The files of the project at `path` that hold something else now, or that it never saw, as
    /// far as it can tell: what was saved since.
    pub fn newer(&self, path: &Path) -> Vec<PathBuf> {
        let same = |f: &PathBuf, h: u64| self.files.iter().any(|(g, was)| g == f && *was == h);
        own_files(path).into_iter().filter(|f| hash(f).is_some_and(|h| !same(f, h))).collect()
    }

    /// The `.ccprj`, when what it holds itself (parameters, variants, libraries...) is something
    /// else now or may be, and not only the documents it lists.
    pub fn project_changed(&self) -> Option<&Path> {
        let (file, was) = self.project.as_ref()?;
        (self.unsure || own_content(file).is_some_and(|now| now != *was)).then_some(file)
    }
}
