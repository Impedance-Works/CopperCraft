//! Putting the files of a KiCad save over the originals it came from, all or nothing: the save is
//! made in a folder apart first, its checks run there, and the originals are backed up before
//! they are replaced.

use super::{Saved, done_since, save_into_kept};
use crate::project::{Fingerprints, files as project_files};
use coppercraft_model::{KicadRemoved, Project};
use coppercraft_model::altium_link::fingerprint;
use coppercraft_model::date::today;
use coppercraft_model::file;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// What [`save_over`] wrote over the originals of a KiCad project.
#[derive(Debug, Clone)]
pub struct Over {
    /// What the save wrote, as [`save_into`] gave it.
    pub saved: Saved,
    /// The folder in the store with the originals of the files that were replaced; empty when
    /// nothing changed.
    pub backup: PathBuf,
    /// The files written over the originals, at their places in the project.
    pub files: Vec<PathBuf>,
    /// The files taken away from the project's folder, at their places in the project.
    pub removed: Vec<PathBuf>,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A folder in the system's temporary folder that goes when this is dropped.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
type Hook = Box<dyn FnOnce()>;

#[cfg(test)]
thread_local! {
    static LAST_TEMP: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static DURING: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

/// Runs what a test set to happen after the source check and before the pre-write recheck.
#[cfg(test)]
fn during() {
    let hook = DURING.with(|d| d.borrow_mut().take());
    if let Some(f) = hook {
        f();
    }
}

#[cfg(not(test))]
fn during() {}

fn temp() -> Result<Temp, String> {
    loop {
        let path = std::env::temp_dir().join(format!("coppercraft-kicad-over-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                #[cfg(test)]
                LAST_TEMP.with(|t| *t.borrow_mut() = Some(path.clone()));
                return Ok(Temp(path));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("could not make a temporary folder for the KiCad save: {e}")),
        }
    }
}

/// The folder of the KiCad project at `source`.
fn root_of(source: &Path) -> Result<PathBuf, String> {
    let (pcb, ..) = project_files(source)?;
    let full = std::path::absolute(&pcb).map_err(|e| format!("{}: could not find the folder of the KiCad project ({e})", source.display()))?;
    Ok(full.parent().map(Path::to_path_buf).unwrap_or_default())
}

/// `name` as a path from the project's folder, refused when it goes out of that folder.
fn inside(name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if name.is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("nothing was written: the KiCad save names {name} outside the project's folder"));
    }
    Ok(path.to_path_buf())
}

/// `root` with `rel` joined, refused when a link in the folders that are there leads out of `root`.
fn place(root: &Path, rel: &Path) -> Result<PathBuf, String> {
    let at = root.join(rel);
    let base = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut parent = at.parent().unwrap_or(root);
    let mut missing = vec![];
    while !parent.exists() {
        let Some(name) = parent.file_name() else { break };
        missing.push(name.to_os_string());
        let Some(up) = parent.parent() else { break };
        parent = up;
    }
    let mut real = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    for name in missing.iter().rev() {
        real.push(name);
    }
    if !real.starts_with(&base) {
        return Err(format!("nothing was written: {} leads out of the project's folder", rel.display()));
    }
    Ok(at)
}

/// A new dated folder in `store` for the originals of this save.
fn dated(store: &Path) -> Result<PathBuf, String> {
    let date = today();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut n = 0u32;
    loop {
        let path = store.join(if n == 0 { format!("{date}-{stamp}") } else { format!("{date}-{stamp}-{n}") });
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n = n.wrapping_add(1),
            Err(e) => return Err(format!("nothing was written: a backup folder could not be made in {} ({e}); check that there is room and that you can write there", store.display())),
        }
    }
}

/// Copy `originals` into a new dated folder in `store`, all of them or none.
fn backup(store: &Path, originals: &[(PathBuf, Vec<u8>)]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(store).map_err(|e| format!("nothing was written: the backup folder {} could not be made ({e}); check that there is room and that you can write there", store.display()))?;
    let dir = dated(store)?;
    for (rel, bytes) in originals {
        let to = dir.join(rel);
        let copied = match to.parent() {
            Some(parent) => std::fs::create_dir_all(parent).and_then(|()| std::fs::write(&to, bytes)),
            None => std::fs::write(&to, bytes),
        };
        if let Err(e) = copied {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("nothing was written: the originals of the KiCad files could not be copied to {} ({e}); check that there is room and that you can write there", dir.display()));
        }
    }
    Ok(dir)
}

/// Refuse when `sidecar`, the settings file beside the project, is not as the save read it: changed,
/// added or deleted since. `was` is its fingerprint then, None when there was no file.
fn same_sidecar(root: &Path, sidecar: Option<(&str, Option<&str>)>) -> Result<(), String> {
    let Some((name, was)) = sidecar else { return Ok(()) };
    let at = place(root, &inside(name)?)?;
    let now = original(&at)?.as_deref().map(fingerprint);
    if was == now.as_deref() {
        return Ok(());
    }
    let what = match (was, now.as_deref()) {
        (None, Some(_)) => "was added",
        (Some(_), None) => "was deleted",
        _ => "was changed",
    };
    Err(format!("nothing was written: {name} {what} on disk since it was read; save again, and if it was changed in KiCad import the project again first"))
}

/// Refuse when the files in the project's folder no longer have the fingerprints they had when
/// imported, as the save would lose what was done in KiCad since.
fn same_source(root: &Path, read: &Fingerprints) -> Result<(), String> {
    let mut changed = vec![];
    let mut gone = vec![];
    for (name, was) in read {
        let path = if Path::new(name).is_absolute() { PathBuf::from(name.as_str()) } else { root.join(name) };
        match std::fs::read(&path) {
            Ok(bytes) if fingerprint(&bytes) == was.as_str() => {}
            Ok(_) => changed.push(name.clone()),
            Err(_) => gone.push(name.clone()),
        }
    }
    if changed.is_empty() && gone.is_empty() {
        return Ok(());
    }
    Err(done_since(&changed, &gone, &[]))
}

/// What is at `at` now, if it is a file.
fn original(at: &Path) -> Result<Option<Vec<u8>>, String> {
    let unread = |e: std::io::Error| format!("nothing was written: the KiCad original {} could not be read ({e})", at.display());
    match at.symlink_metadata() {
        // Writing would put a file where the link is, and leave what it leads to.
        Ok(m) if m.is_symlink() => Err(format!("nothing was written: {} is a link to a file elsewhere; put the file itself there, or write a copy with export.kicad", at.display())),
        // A rename would replace it in silence on some systems.
        Ok(m) if m.is_file() && m.permissions().readonly() => Err(format!("nothing was written: {} is read-only; make it writable and save again", at.display())),
        Ok(m) if m.is_file() => std::fs::read(at).map(Some).map_err(unread),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(unread(e)),
    }
}

/// Refuse when a file to write or remove is not as it was when the save looked at it. `before` holds
/// each file's fingerprint, or None where no file was there.
fn still_the_same(root: &Path, before: &[(PathBuf, Option<String>)]) -> Result<(), String> {
    let mut changed = vec![];
    for (at, was) in before {
        let now = original(at)?.as_deref().map(fingerprint);
        if now.as_deref() != was.as_deref() {
            changed.push(at.strip_prefix(root).unwrap_or(at.as_path()).to_string_lossy().replace('\\', "/"));
        }
    }
    if changed.is_empty() {
        return Ok(());
    }
    changed.sort();
    changed.dedup();
    Err(format!("nothing was written: {} changed on disk while saving; save again, and if it was changed in KiCad import the project again first", changed.join(", ")))
}

/// `said`, naming `backup` when one was made, so a refusal does not leave its copy unnamed.
fn naming(said: String, backup: &Path) -> String {
    if backup.as_os_str().is_empty() { said } else { format!("{said}. The files as they were are in {}", backup.display()) }
}

/// Save `project` back into the KiCad project `source` it was imported from, writing the changed
/// files over the originals in their folder. [`save_over_with_sidecar`] with no settings file to
/// check.
pub fn save_over(project: &Project, source: &Path, read: &Fingerprints, store: &Path, also: &[(String, Option<Vec<u8>>)]) -> Result<Over, String> {
    save_over_with_sidecar(project, source, read, store, also, None)
}

/// The files of `writes` that KiCad has open, named by the lock file beside them.
fn open_files(writes: &[(PathBuf, Option<Vec<u8>>)], root: &Path) -> Vec<String> {
    let mut open: Vec<String> = writes.iter().filter(|(_, bytes)| bytes.is_some()).filter_map(|(at, _)| {
        let name = at.file_name()?.to_string_lossy();
        at.with_file_name(format!("~{name}.lck")).symlink_metadata().is_ok().then(|| at.strip_prefix(root).unwrap_or(at.as_path()).to_string_lossy().replace('\\', "/"))
    }).collect();
    open.sort();
    open
}

/// The refusal when KiCad has files the save would write open.
fn open_refusal(open: &[String]) -> String {
    let locks: Vec<String> = open.iter().map(|f| format!("~{}.lck", f.rsplit('/').next().unwrap_or(f))).collect();
    let locks = locks.join(", ");
    if let [one] = open {
        format!("nothing was written: KiCad has {one} open (its lock file {locks} is beside it); close it in KiCad and save again, or give even_if_open: true to write it anyway")
    } else {
        format!("nothing was written: KiCad has {} open (their lock files {locks} are beside them); close them in KiCad and save again, or give even_if_open: true to write them anyway", open.join(", "))
    }
}

/// What else a save into KiCad files is told.
pub struct Options<'a> {
    /// The settings file beside the project and its fingerprint when the save read it.
    pub sidecar: Option<(&'a str, Option<&'a str>)>,
    /// Write even when KiCad has a file the save would write open (a `~<file>.lck` beside it).
    pub even_if_open: bool,
    /// The raw text of the objects earlier saves took out, to put back when the design has them again.
    pub kept: &'a KicadRemoved,
}

/// [`save_over`], with `sidecar` the name of the settings file beside the project and its
/// fingerprint when the save read it (None when there was none). A sidecar that was changed, added
/// or deleted since is refused before the originals are backed up or written, so what is new in it
/// is not overwritten.
///
/// The save is made in a temporary folder first, so its checks run before anything is touched; the
/// originals of the files that change are copied into a new dated folder in `store` first. Only files
/// that changed are written, all of them or none. `also` is written with them: files of the same
/// folder by their names, and None takes one away. Before writing it checks the source against
/// `read`, the sidecar against its fingerprint, and each file it would write or remove against what
/// it found, and checks the source and sidecar again after copying the originals; if any differs,
/// it refuses before writing any of them, and names the backup if one was made.
pub fn save_over_with_sidecar(project: &Project, source: &Path, read: &Fingerprints, store: &Path, also: &[(String, Option<Vec<u8>>)], sidecar: Option<(&str, Option<&str>)>) -> Result<Over, String> {
    save_over_with_options(project, source, read, store, also, &Options { sidecar, even_if_open: false, kept: &KicadRemoved::new() })
}

/// [`save_over_with_sidecar`], with the raw text of the objects earlier saves took out (`kept`), so
/// that a save can put them back when the design has them again.
pub fn save_over_with_sidecar_kept(project: &Project, source: &Path, read: &Fingerprints, store: &Path, also: &[(String, Option<Vec<u8>>)], sidecar: Option<(&str, Option<&str>)>, kept: &KicadRemoved) -> Result<Over, String> {
    save_over_with_options(project, source, read, store, also, &Options { sidecar, even_if_open: false, kept })
}

/// [`save_over_with_sidecar`] with [`Options`]: whether KiCad may have the files open, and the raw
/// text of the objects earlier saves took out.
pub fn save_over_with_options(project: &Project, source: &Path, read: &Fingerprints, store: &Path, also: &[(String, Option<Vec<u8>>)], options: &Options) -> Result<Over, String> {
    let root = root_of(source)?;
    same_sidecar(&root, options.sidecar)?;
    let temp = temp()?;
    let saved = save_into_kept(project, source, read, &temp.0, options.kept)?;
    let mut new: Vec<(String, Option<Vec<u8>>)> = vec![];
    for name in &saved.changed {
        if also.iter().any(|(listed, _)| listed == name) {
            continue;
        }
        let bytes = std::fs::read(temp.0.join(inside(name)?)).map_err(|e| format!("nothing was written: the saved copy of {name} could not be read ({e})"))?;
        new.push((name.clone(), Some(bytes)));
    }
    new.extend_from_slice(also);
    let (mut writes, mut originals, mut before) = (vec![], vec![], vec![]);
    for (name, bytes) in new {
        let rel = inside(&name)?;
        let at = place(&root, &rel)?;
        let old = original(&at)?;
        if old == bytes {
            continue;
        }
        before.push((at.clone(), old.as_deref().map(fingerprint)));
        originals.extend(old.map(|old| (rel, old)));
        writes.push((at, bytes));
    }
    if writes.is_empty() {
        return Ok(Over { saved, backup: PathBuf::new(), files: vec![], removed: vec![] });
    }
    if !options.even_if_open {
        let open = open_files(&writes, &root);
        if !open.is_empty() {
            return Err(open_refusal(&open));
        }
    }
    same_source(&root, read)?;
    same_sidecar(&root, options.sidecar)?;
    let backup = if originals.is_empty() { PathBuf::new() } else { backup(store, &originals)? };
    if let Err(e) = same_source(&root, read).and_then(|()| same_sidecar(&root, options.sidecar)) {
        return Err(naming(e, &backup));
    }
    during();
    if let Err(e) = same_sidecar(&root, options.sidecar).and_then(|()| still_the_same(&root, &before)) {
        return Err(naming(e, &backup));
    }
    let files: Vec<PathBuf> = writes.iter().filter(|(_, bytes)| bytes.is_some()).map(|(at, _)| at.clone()).collect();
    let removed: Vec<PathBuf> = writes.iter().filter(|(_, bytes)| bytes.is_none()).map(|(at, _)| at.clone()).collect();
    file::write_all(&writes).map_err(|e| match &e {
        file::Error::Partly { .. } if backup.as_os_str().is_empty() => format!("{e}. No original files were replaced, so there is no backup"),
        file::Error::Partly { .. } => format!("{e}. The files as they were are in {}", backup.display()),
        _ if backup.as_os_str().is_empty() => format!("{e}. The old files are back as they were"),
        _ => format!("{e}. The old files are back as they were. A copy of them as they were is in {}", backup.display()),
    })?;
    Ok(Over { saved, backup, files, removed })
}

#[cfg(test)]
mod tests;
