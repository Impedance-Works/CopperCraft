//! Writing the files of a save as one: all of them, or none. A locked file or a full disk leaves
//! what was there as it was.

use super::{Error, dir_of};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What one file is to become.
pub(super) struct Change<'a> {
    pub path: PathBuf,
    /// What it is to hold; None takes it away.
    pub bytes: Option<&'a [u8]>,
    /// The same file under the name it has now, where only the spelling of that changes.
    pub was: Option<PathBuf>,
}

impl<'a> Change<'a> {
    pub fn write(path: PathBuf, bytes: &'a [u8]) -> Self {
        Change { path, bytes: Some(bytes), was: None }
    }
}

/// A change with its new bytes on disk already, under a temporary name.
struct Ready {
    path: PathBuf,
    was: Option<PathBuf>,
    tmp: Option<PathBuf>,
}

/// What was done to a file, to undo it.
enum Done {
    /// There was no such file.
    New(PathBuf),
    /// The file has a second name, the other one, and is still in its place.
    Linked(PathBuf, PathBuf),
    /// The old file is only under the other name now.
    Aside(PathBuf, PathBuf),
}

#[derive(Default)]
struct Writing {
    ready: Vec<Ready>,
    temps: Vec<PathBuf>,
    /// The folders made for the files.
    folders: Vec<PathBuf>,
    done: Vec<Done>,
}

/// Make all of `changes`, in order, or none. Every file is written under a temporary name first,
/// so a full disk or a folder that is read-only is found before anything is replaced. Unchanged
/// files are left alone, so their modification times stay put. Returns the old files that could
/// not be cleaned up.
pub(super) fn write_all(changes: &[Change]) -> Result<Vec<PathBuf>, Error> {
    let mut w = Writing::default();
    let mut failed = changes.iter().find_map(|c| w.prepare(c).err().map(|e| (c.path.clone(), e)));
    for n in 0..w.ready.len() {
        if failed.is_none() {
            failed = w.put(n).err().map(|e| (w.ready[n].path.clone(), e));
        }
    }
    match failed {
        Some((path, e)) => Err(refused(&path, &e, &w.undo())),
        None => {
            let old = w.finish();
            clean_temps(changes);
            Ok(old)
        }
    }
}

/// Remove old temporary files beside the files written, left by a save that was killed.
fn clean_temps(changes: &[Change]) {
    let now = SystemTime::now();
    let mut wrote: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for c in changes.iter().filter(|c| c.bytes.is_some()) {
        if let Some(name) = c.path.file_name().and_then(|n| n.to_str()) {
            wrote.entry(dir_of(&c.path)).or_default().insert(name.to_string());
        }
    }
    for (dir, names) in wrote {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some((file, pid)) = tmp_file(&name) else { continue };
            if !is_leftover(&name) || !names.contains(file) || pid == std::process::id() {
                continue;
            }
            let path = e.path();
            let Ok(meta) = path.symlink_metadata() else { continue };
            let old = meta.modified().ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age > Duration::from_secs(60 * 60));
            if meta.file_type().is_file() && old {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

impl Writing {
    fn prepare(&mut self, c: &Change) -> io::Result<()> {
        let (path, was) = (c.path.clone(), c.was.clone());
        let Some(bytes) = c.bytes else {
            if there(&path) {
                replaceable(&path)?;
                self.ready.push(Ready { path, was, tmp: None });
            }
            return Ok(());
        };
        if was.is_none() && std::fs::read(&path).is_ok_and(|old| old == bytes) {
            return Ok(());
        }
        replaceable(was.as_ref().unwrap_or(&path))?;
        let dir = dir_of(&path);
        // The outermost first.
        let missing: Vec<PathBuf> = dir.ancestors().take_while(|d| !d.as_os_str().is_empty() && !d.exists()).map(Path::to_path_buf).collect();
        self.folders.extend(missing.into_iter().rev());
        std::fs::create_dir_all(&dir)?;
        let tmp = beside(&path, "tmp");
        self.temps.push(tmp.clone());
        std::fs::write(&tmp, bytes)?;
        fault::at("write", &path)?;
        if let (Ok(old), Ok(new)) = (path.metadata(), tmp.metadata()) && old.permissions() != new.permissions() {
            // Not every disk keeps permissions, and no save should fail for them.
            let _ = std::fs::set_permissions(&tmp, old.permissions());
        }
        self.ready.push(Ready { path, was, tmp: Some(tmp) });
        Ok(())
    }

    fn put(&mut self, n: usize) -> io::Result<()> {
        let Ready { path, was, tmp } = &self.ready[n];
        if let Some(was) = was {
            self.done.push(set_aside(was)?);
        }
        let Some(tmp) = tmp else {
            self.done.push(set_aside(path)?);
            return Ok(());
        };
        let had = there(path);
        if had {
            self.done.push(keep(path)?);
        }
        fault::at("rename", path)?;
        std::fs::rename(tmp, path)?;
        match self.done.pop() {
            Some(Done::Linked(path, old)) if had => self.done.push(Done::Aside(path, old)),
            last => {
                self.done.extend(last);
                if !had {
                    self.done.push(Done::New(path.clone()));
                }
            }
        }
        Ok(())
    }

    /// Put everything back. Returns the files that would not go: each with its old one, if it had any.
    fn undo(&mut self) -> Vec<(PathBuf, Option<PathBuf>)> {
        let mut stuck = vec![];
        for done in self.done.drain(..).rev() {
            match done {
                Done::New(path) => {
                    if fault::at("back", &path).and_then(|()| std::fs::remove_file(&path)).is_err() && there(&path) {
                        stuck.push((path, None));
                    }
                }
                Done::Linked(_, old) => drop(std::fs::remove_file(old)),
                Done::Aside(path, old) => {
                    if fault::at("back", &path).and_then(|()| std::fs::rename(&old, &path)).is_err() {
                        stuck.push((path, Some(old)));
                    }
                }
            }
        }
        for tmp in &self.temps {
            let _ = std::fs::remove_file(tmp);
        }
        // Only an empty folder goes.
        for dir in self.folders.iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
        stuck
    }

    fn finish(self) -> Vec<PathBuf> {
        let old = self.done.into_iter().filter_map(|d| match d {
            Done::Linked(_, old) | Done::Aside(_, old) => Some(old),
            Done::New(_) => None,
        });
        old.filter(|old| std::fs::remove_file(old).is_err() && there(old)).collect()
    }
}

pub(super) fn there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// The hidden name beside `path` for a file of this program's own.
fn beside(path: &Path, what: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.{what}{}", std::process::id()))
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `tail` is the number part of an old file's name: `<pid>` or `<pid>-<n>`.
fn old_tail(tail: &str) -> bool {
    tail.split_once('-').map_or_else(|| digits(tail), |(pid, again)| digits(pid) && digits(again))
}

/// Whether `name` is one that a save or an export gives a file while it writes, so a file with it
/// was left behind when that was stopped: `.Main.ccsch.old4711`, `.p.cclib.tmp4711`. Only for the
/// kinds of file written that way, as `.notes.old2` can be a user's own.
pub fn is_leftover(name: &str) -> bool {
    let Some((inner, tail)) = name.strip_prefix('.').and_then(|n| n.rsplit_once('.')) else { return false };
    let Some((stem, ext)) = inner.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()) else { return false };
    let ext = ext.to_ascii_lowercase();
    let hash = || stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit());
    let ours = match ext.as_str() {
        "ccprj" | "ccsch" | "ccpcb" | "cceco" | "cclib" | "ccset" => true,
        "kicad_pro" | "kicad_pcb" | "kicad_sch" | "kicad_dru" | "kicad_sym" | "kicad_mod" | "kicad_wks" => true,
        "png" => inner == super::LOGO_FILE || hash(),
        "step" => hash(),
        // An export to Altium writes these.
        "prjpcb" | "schdoc" | "pcbdoc" | "schlib" | "pcblib" => return tail == "tmp",
        _ => false,
    };
    let made = |tail: &str| match (tail.strip_prefix("old"), tail.strip_prefix("tmp")) {
        (Some(n), _) => old_tail(n),
        // A library saved on its own ends in six letters and digits.
        (_, Some(n)) => digits(n) || ext == "cclib" && n.len() == 6 && n.bytes().all(|b| b.is_ascii_alphanumeric()),
        _ => false,
    };
    ours && made(tail)
}

/// The file a hidden temporary name belongs to and the process that wrote it: `.X.ccsch.tmp123` is
/// `X.ccsch` and `123`.
fn tmp_file(name: &str) -> Option<(&str, u32)> {
    let (file, tail) = name.strip_prefix('.')?.rsplit_once(".tmp")?;
    if !digits(tail) {
        return None;
    }
    Some((file, tail.parse().ok()?))
}

/// The file a hidden old copy's name belongs to: `.X.ccprj.old123` is `X.ccprj`.
fn old_file(name: &str) -> Option<&str> {
    let rest = name.strip_prefix('.')?;
    let (file, tail) = rest.rsplit_once(".old")?;
    (!file.is_empty() && old_tail(tail)).then_some(file)
}

/// The hidden old copies a stopped save left in `dir`, newest first: each with the file it is a
/// copy of and the copy's own path.
pub(super) fn old_copies(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(std::time::SystemTime, String, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        if !is_leftover(&name) {
            return None;
        }
        let file = old_file(&name)?.to_string();
        let path = e.path();
        if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return None;
        }
        let at = path.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        Some((at, file, path))
    }).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.2.cmp(&a.2)));
    found.into_iter().map(|(_, file, path)| (file, path)).collect()
}

/// Put the old file `copy` back at `path`, unless something is there already. Returns whether it
/// moved it.
pub(super) fn put_back(path: &Path, copy: &Path) -> io::Result<bool> {
    if there(path) {
        return Ok(false);
    }
    std::fs::rename(copy, path)?;
    Ok(true)
}

/// A free name for the old file of `path`: one that is there could be all that is left of an
/// older one that could not be put back.
fn old_name(path: &Path) -> PathBuf {
    let first = beside(path, "old");
    let next = |n: u32| first.with_file_name(format!("{}-{n}", first.file_name().unwrap_or_default().to_string_lossy()));
    std::iter::once(first.clone()).chain((2..).map(next)).find(|p| !there(p)).unwrap_or(first)
}

/// Give the file at `path` a second name, so it is never away from its place; where the disk
/// cannot do that, move it there.
fn keep(path: &Path) -> io::Result<Done> {
    let old = old_name(path);
    fault::at("keep", path)?;
    let link = path.symlink_metadata()?.is_symlink();
    if !link && fault::at("link", path).and_then(|()| std::fs::hard_link(path, &old)).is_ok() {
        return Ok(Done::Linked(path.into(), old));
    }
    set_aside(path)
}

fn set_aside(path: &Path) -> io::Result<Done> {
    let old = old_name(path);
    fault::at("aside", path)?;
    std::fs::rename(path, &old)?;
    Ok(Done::Aside(path.into(), old))
}

/// Whether the file at `path`, if any, can be replaced, as far as that can be told beforehand.
fn replaceable(path: &Path) -> io::Result<()> {
    if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(io::ErrorKind::IsADirectory.into());
    }
    #[cfg(windows)]
    if path.is_file() {
        use std::os::windows::fs::OpenOptionsExt;
        // Asking for the right to delete it, and sharing all, fails when another program has it
        // open and does not allow that; a rename would too.
        const DELETE: u32 = 0x0001_0000;
        std::fs::OpenOptions::new().access_mode(DELETE).share_mode(7).open(path)?;
    }
    Ok(())
}

/// What went wrong with the file at `path`, and what to do. `stuck` are the files that could not
/// be put back.
fn refused(path: &Path, e: &io::Error, stuck: &[(PathBuf, Option<PathBuf>)]) -> Error {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Windows: another program has the file open (32), or a part of it (33).
    let in_use = cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33));
    let (why, todo) = match e.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => ("the disk is full".into(), "make room"),
        io::ErrorKind::IsADirectory => ("a folder has that name".into(), "rename that folder"),
        io::ErrorKind::ReadOnlyFilesystem => ("the disk is read-only".into(), "make it writable"),
        k if in_use || k == io::ErrorKind::PermissionDenied => ("it is open in another program, or it or its folder is read-only".into(), "close it there or make it writable"),
        _ => (e.to_string(), "put that right"),
    };
    let cannot = format!("cannot write {}: {why}", name(path));
    if stuck.is_empty() {
        return Error::Format(format!("{cannot}. Nothing was saved; {todo} and save again"));
    }
    let each: Vec<String> = stuck.iter().map(|(path, old)| match old {
        Some(old) => format!("{} (what it was before is in {})", path.display(), name(old)),
        None => format!("{} (it is new)", path.display()),
    }).collect();
    Error::Partly { said: format!("{cannot}. The save stopped halfway, and these files could not be put back: {}. {} and save again", each.join(", "), upper(todo)), files: stuck.iter().map(|s| s.0.clone()).collect() }
}

fn upper(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

#[cfg(not(any(test, feature = "test-faults")))]
mod fault {
    pub fn at(_: &str, _: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }
}

/// Where a test makes a save fail.
#[cfg(any(test, feature = "test-faults"))]
pub mod fault {
    use std::cell::RefCell;
    use std::path::Path;

    type Fails = Box<dyn FnMut(&str, &Path) -> bool>;
    thread_local!(static FAILS: RefCell<Option<Fails>> = const { RefCell::new(None) });

    pub fn at(step: &str, path: &Path) -> std::io::Result<()> {
        let fails = FAILS.with_borrow_mut(|f| f.as_mut().is_some_and(|f| f(step, path)));
        if fails { Err(std::io::ErrorKind::PermissionDenied.into()) } else { Ok(()) }
    }

    /// Run `f` while each step that `fails` says yes to fails.
    pub fn with<T>(fails: impl FnMut(&str, &Path) -> bool + 'static, f: impl FnOnce() -> T) -> T {
        FAILS.set(Some(Box::new(fails)));
        let out = f();
        FAILS.set(None);
        out
    }
}

#[cfg(test)]
mod tests;
