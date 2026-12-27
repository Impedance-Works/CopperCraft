//! Autosave for crash recovery. Unsaved work is written now and then to
//! `.coppercraft/autosave/<project>/` beside the project (git ignores it), or, for a project never
//! saved, to a folder of the session's own in the app's data folder. The project goes there in the
//! normal text format (`autosave.ccprj`), and the symbols and footprints open with unsaved edits
//! in `parts.json`. Saving the project clears its copy, saving a part takes it out of
//! `parts.json`; opening a project whose autosave has parts, or work its files lack, offers it
//! back (`project.recover`), and says so when the files are newer. While that offer waits, or the project is open in another
//! window too, the session's work goes to a folder of its own (`.coppercraft/autosave~2/<project>/`,
//! and so on), so neither is lost.

use crate::Session;
use coppercraft_engine_core::Waiting;
use coppercraft_parts::Part;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use coppercraft_model::file::{Entry, Known, Seen, locate};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use coppercraft_engine_core::app_data;

const PROJECT: &str = "autosave.ccprj";
const PARTS: &str = "parts.json";
/// Which documents of the project on disk the session knew of, and what its files held when it
/// last read or wrote them: 0.2.0 did not write it.
const KNOWN: &str = "known.json";
/// Held, in the folder a session autosaves to, for as long as the program that wrote it runs.
const LOCK: &str = "lock";

/// The autosave folder for the project saved at `path`.
pub fn dir_for(path: &Path) -> PathBuf {
    let file = locate(path).unwrap_or_else(|_| path.to_path_buf());
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    file.parent().unwrap_or(Path::new(".")).join(".coppercraft").join("autosave").join(stem)
}

/// The `n`th autosave folder for the project at `path`, from 1. The number is on the folder above
/// the project's name: beside it, `Board~2` would also be that of a project called `Board~2`.
fn nth(path: &Path, n: usize) -> PathBuf {
    let first = dir_for(path);
    match (first.parent(), first.file_name()) {
        (Some(all), Some(name)) if n > 1 => all.with_file_name(format!("autosave~{n}")).join(name),
        _ => first,
    }
}

/// The autosave folders for the project at `path` with their numbers, the oldest work first:
/// [`dir_for`], and those that are there because it was waiting. One in between may be gone.
fn numbered(path: &Path) -> Vec<(usize, PathBuf)> {
    let first = dir_for(path);
    let beside = first.ancestors().nth(2).and_then(|top| std::fs::read_dir(top).ok()).into_iter().flatten().flatten();
    let mut all: Vec<usize> = beside.filter_map(|e| e.file_name().to_str()?.strip_prefix("autosave~")?.parse().ok()).filter(|n| *n > 1 && nth(path, *n).exists()).collect();
    all.sort_unstable();
    std::iter::once(1).chain(all).map(|n| (n, nth(path, n))).collect()
}

/// Those of them that are the session's own or that no running session holds.
fn dirs(s: &Session, path: &Path) -> impl Iterator<Item = PathBuf> {
    numbered(path).into_iter().map(|(_, d)| d).filter(|d| mine(s, d) || !live(d))
}

/// Where the session autosaves the project at `path`: the folder it holds, or the next one with no
/// work in it that nobody holds, after the one that waits.
fn own_dir(s: &Session, path: &Path) -> PathBuf {
    if let Some((_, held)) = numbered(path).into_iter().find(|(_, d)| mine(s, d)) {
        return held;
    }
    let waits = s.waiting.as_ref().filter(|w| real(&dir_for(&w.path)) == real(&dir_for(path)));
    let mut n = waits.map_or(1, |w| w.number + 1);
    while live(&nth(path, n)) || pending_in(&nth(path, n), None).is_some() {
        n += 1;
    }
    nth(path, n)
}

/// The session's autosave folder: its project's, or its own while the project has no file.
pub fn dir_of(s: &Session) -> PathBuf {
    s.path.as_deref().map_or_else(|| s.unsaved_autosave.clone(), |p| own_dir(s, p))
}

/// The autosave folder a session holds.
struct Held {
    /// The session, by its [`Session::unsaved_autosave`], which no other has.
    by: PathBuf,
    dir: PathBuf,
    /// Its lock file.
    lock: std::fs::File,
}

/// Closing the file is not enough: a program being started has it open too until it runs, and the
/// lock would last as long.
impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}

/// The folders this program's sessions hold. The system lets go of them when the program ends,
/// however it ends, which is how the next one tells a crash from a session still running.
fn locks() -> std::sync::MutexGuard<'static, Vec<Held>> {
    static HELD: std::sync::Mutex<Vec<Held>> = std::sync::Mutex::new(Vec::new());
    HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn mine(s: &Session, dir: &Path) -> bool {
    let dir = real(dir);
    locks().iter().any(|h| h.by == s.unsaved_autosave && h.dir == dir)
}

/// Whether a running session holds `dir`, here or in another window.
fn live(dir: &Path) -> bool {
    let at = real(dir);
    locks().iter().any(|h| h.dir == at) || std::fs::File::open(dir.join(LOCK)).is_ok_and(|f| {
            let taken = matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock));
            if !taken {
                let _ = f.unlock();
            }
            taken
        })
}

/// Hold `dir` for the session; false when another one does.
fn hold(s: &Session, dir: &Path) -> Result<bool, String> {
    if mine(s, dir) && dir.join(LOCK).exists() {
        return Ok(true);
    }
    std::fs::create_dir_all(dir).map_err(failed(dir))?;
    let lock = std::fs::File::create(dir.join(LOCK)).map_err(failed(dir))?;
    // Where files cannot be locked, the folder only looks abandoned to the next session, which then offers it.
    if matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
        return Ok(false);
    }
    let dir = real(dir);
    let mut all = locks();
    all.retain(|h| h.dir != dir);
    all.push(Held { by: s.unsaved_autosave.clone(), dir, lock });
    Ok(true)
}

/// Hold the session's autosave folder, another one if a window took it first.
fn hold_own(s: &Session) -> Result<PathBuf, String> {
    loop {
        let dir = dir_of(s);
        if hold(s, &dir)? || s.path.is_none() {
            return Ok(dir);
        }
    }
}

/// Let go of the session's autosaves, as when its program ends: it leaves the project, and what is
/// there is offered to who opens it next.
pub fn let_go(s: &Session) {
    locks().retain(|h| h.by != s.unsaved_autosave);
}

/// The open parts with unsaved edits and what the session knows about each, as `parts.json` holds them.
#[derive(Default, Serialize, Deserialize)]
struct Parts {
    parts: Vec<Part>,
    /// The copy each part is compared with to mark it unsaved, by id.
    #[serde(default)]
    saved: HashMap<String, Part>,
    /// The .cclib file part.save writes each back to, by id.
    #[serde(default)]
    files: HashMap<String, PathBuf>,
    #[serde(default)]
    footprint_base: HashMap<String, Option<coppercraft_model::pcb::Footprint>>,
    #[serde(default)]
    copied_from: HashMap<String, String>,
}

fn failed(dir: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("autosave to {}: {e}", dir.display())
}

/// Write `parts.json` in `dir` for the open parts with unsaved edits, or remove it when there are none.
fn write_parts(s: &Session, dir: &Path) -> Result<(), String> {
    let edited = s.edited_parts();
    let file = dir.join(PARTS);
    if edited.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(dir)(e)),
            _ => Ok(()),
        };
    }
    let of = |id: &String| edited.iter().any(|p| p.id == *id);
    let parts = Parts {
        parts: edited.iter().map(|p| (*p).clone()).collect(),
        saved: edited.iter().filter_map(|p| Some((p.id.clone(), s.saved_part(&p.id)?.clone()))).collect(),
        files: s.part_files.iter().filter(|(id, _)| of(id)).map(|(id, f)| (id.clone(), f.clone())).collect(),
        footprint_base: s.footprint_base.iter().filter(|(id, _)| of(id)).map(|(id, f)| (id.clone(), f.clone())).collect(),
        copied_from: s.copied_from.iter().filter(|(id, _)| of(id)).map(|(id, f)| (id.clone(), f.clone())).collect(),
    };
    put(dir, PARTS, &parts)
}

/// Write `what` to the file `name` in `dir`.
fn put(dir: &Path, name: &str, what: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_string(what).map_err(|e| format!("autosave to {}: {e}", dir.display()))?;
    std::fs::create_dir_all(dir).map_err(failed(dir))?;
    // Whole or not at all: a crash while writing must not cost the last good one.
    let scratch = dir.join(format!("{name}.new"));
    std::fs::write(&scratch, text).and_then(|()| std::fs::rename(&scratch, dir.join(name))).map_err(failed(dir))
}

/// Note in `dir` what the session knows of the project on disk.
fn write_known(s: &Session, dir: &Path) -> Result<(), String> {
    let header = s.path.as_deref().and_then(|p| locate(p).ok());
    match header.and_then(|h| Known::new(s.project.left.known(h.parent()?)?.clone(), &s.on_disk, &h)) {
        Some(known) => put(dir, KNOWN, &known),
        None => match std::fs::remove_file(dir.join(KNOWN)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(dir)(e)),
            _ => Ok(()),
        },
    }
}

/// What [`write_known`] left in `dir`; None when there is nothing, or nothing that can be read.
fn noted(dir: &Path) -> Option<Known> {
    serde_json::from_slice(&std::fs::read(dir.join(KNOWN)).ok()?).ok()
}

/// The documents of the project at `path` that `project`, autosaved in `dir`, had or had read, and
/// what the files held then. What is not among them was saved there by somebody else since.
pub fn known(project: &coppercraft_model::Project, path: &Path, dir: &Path) -> Option<(BTreeSet<Entry>, Seen)> {
    let header = locate(path).ok()?;
    Some(match noted(dir) {
        Some(known) => (known.docs.clone(), known.seen(&header)),
        None => coppercraft_model::file::guess_known(project, &header, &dir.join(PROJECT)),
    })
}

/// Whether the files of the project at `path` were saved by somebody else since the session that
/// autosaved it in `dir`, last at `written`, read or wrote them.
fn outrun(path: &Path, dir: &Path, written: SystemTime) -> bool {
    match noted(dir).zip(locate(path).ok()) {
        Some((known, header)) => known.seen(&header).differs(),
        None => files_saved(path) >= written,
    }
}

/// The names of the files of the project at `path` that [`outrun`] the autosave in `dir`, sorted.
pub fn newer_files(path: &Path, dir: &Path) -> Vec<String> {
    let Some(written) = modified(&dir.join(PROJECT)) else { return vec![] };
    let files = match noted(dir).zip(locate(path).ok()) {
        Some((known, header)) => known.seen(&header).newer(&header),
        None => coppercraft_model::file::own_files(path).into_iter().filter(|f| modified(f).is_some_and(|m| m >= written)).collect(),
    };
    let names: BTreeSet<_> = files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
    names.into_iter().collect()
}

/// The ids of the parts in `dir`'s `parts.json`.
fn part_ids(dir: &Path) -> Vec<String> {
    read_parts(dir).map(|p| p.parts.into_iter().map(|p| p.id).collect()).unwrap_or_default()
}

fn read_parts(dir: &Path) -> Option<Parts> {
    serde_json::from_slice(&std::fs::read(dir.join(PARTS)).ok()?).ok()
}

/// Open the parts autosaved in `dir` again, with their edits, each still unsaved; returns their ids.
pub fn restore_parts(s: &mut Session, dir: &Path) -> Vec<String> {
    let Some(mut found) = read_parts(dir) else { return vec![] };
    let ids: Vec<String> = found.parts.iter().map(|p| p.id.clone()).collect();
    for part in found.parts {
        s.editing.retain(|p| p.id != part.id);
        if let Some(saved) = found.saved.remove(&part.id) {
            s.record_saved_part(&saved);
        }
        s.editing.push(part);
    }
    s.part_files.extend(found.files);
    s.footprint_base.extend(found.footprint_base);
    s.copied_from.extend(found.copied_from);
    if !ids.is_empty() {
        s.dirty = true;
        s.edits += 1;
    }
    ids
}

/// Remove the autosaved project from `dir`, leaving the parts.
fn remove_project(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, name) = (e.path(), e.file_name());
        if name == PARTS || name == LOCK {
            continue;
        }
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
}

/// Autosave the session: its project if that has unsaved changes, and its open parts that have.
/// Returns the autosave's .ccprj.
pub fn write(s: &Session) -> Result<PathBuf, String> {
    let dir = hold_own(s)?;
    // The folder ignores itself, so git never sees it even without our .gitignore line.
    if let Some(top) = dir.ancestors().find(|a| a.file_name().is_some_and(|n| n == ".coppercraft")) {
        let ignore = top.join(".gitignore");
        if !ignore.exists() {
            let _ = std::fs::write(ignore, "*\n");
        }
    }
    if s.dirty {
        // First: a crash between the two must not leave the project without it.
        write_known(s, &dir)?;
        coppercraft_model::file::save_mirror(&s.project, &dir.join(PROJECT)).map_err(|e| format!("autosave to {}: {e}", dir.display()))?;
    } else {
        remove_project(&dir);
    }
    write_parts(s, &dir)?;
    Ok(dir.join(PROJECT))
}

/// Remove an autosave folder (and let go of its lock first, or Windows keeps the folder).
fn remove(dir: &Path) {
    let at = real(dir);
    locks().retain(|h| h.dir != at);
    let _ = std::fs::remove_dir_all(dir);
    // The numbered folder it was in goes with the last project in it.
    if let Some(all) = dir.parent().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("autosave~"))) {
        let _ = std::fs::remove_dir(all);
    }
}

/// Remove `dir` if the session wrote it: else it has another's work, or none.
fn remove_own(s: &Session, dir: &Path) {
    if mine(s, dir) {
        remove(dir);
    }
}

/// Remove the session's autosave: the user chose to drop its unsaved work.
pub fn clear(s: &Session) {
    remove_own(s, &dir_of(s));
}

/// Throw away what is autosaved of the project at `path`, except in another window.
pub fn discard(s: &Session, path: &Path) {
    dirs(s, path).collect::<Vec<_>>().iter().for_each(|d| remove(d));
}

/// Throw away the autosave in `dir`, one of the project at `path`. What the session autosaved
/// while it waited stays. Returns another one, which then waits.
pub fn throw_away(s: &mut Session, path: &Path, dir: &Path) -> Option<Pending> {
    let waited = waiting(s, dir).is_some();
    let left = parts_only(s, path, dir).then(|| stale(path, dir)).flatten();
    let next = if left.is_some() {
        let _ = std::fs::remove_file(dir.join(PARTS));
        left
    } else {
        let next = after(s, path, dir);
        remove(dir);
        next
    };
    if waited {
        s.waiting = None;
        if let Some(next) = &next {
            wait_for(s, path, next);
        }
    }
    next
}

/// After the autosave in `dir`, one of the project at `path`, became the session's work: it is
/// the session's own autosave now. `left`: only its parts did, and this older project of it, from
/// [`stale`], is left. Returns that or another one, which then waits.
pub fn recovered(s: &mut Session, path: &Path, dir: &Path, left: Option<Pending>) -> Result<Option<Pending>, String> {
    if let Some(left) = left {
        wait_for(s, path, &left);
        write(s)?;
        std::fs::remove_file(dir.join(PARTS)).map_err(failed(dir))?;
        wait_for(s, path, &left);
        return Ok(Some(left));
    }
    let next = after(s, path, dir);
    s.waiting = None;
    if let Some(next) = &next {
        wait_for(s, path, next);
    }
    if numbered(path).iter().any(|(_, d)| mine(s, d) && real(d) != real(dir)) {
        // It has a place already. Parts that were open stay open.
        write(s)?;
        remove(dir);
    } else if !hold(s, dir)? {
        write(s)?;
    }
    Ok(next)
}

/// The autosave of the project at `path` to ask about after the one in `dir`: the last from before
/// it, or a later one that is older than the files. Never the session's own.
fn after(s: &Session, path: &Path, dir: &Path) -> Option<Pending> {
    let all: Vec<PathBuf> = dirs(s, path).collect();
    let at = all.iter().position(|d| real(d) == real(dir)).unwrap_or(all.len());
    let other = |d: &&PathBuf| !mine(s, d);
    let later = || all.iter().skip(at + 1).rev().filter(other).find_map(|d| offer(path, d).filter(|p| p.older_than_files));
    all[..at].iter().rev().filter(other).find_map(|d| offer(path, d)).or_else(later)
}

/// Remember the autosave of the project just opened from `path`, found by [`pending`]: it is kept
/// until it is recovered or discarded.
pub fn wait_for(s: &mut Session, path: &Path, found: &Pending) {
    let project = found.autosave.ends_with(PROJECT);
    let dir = if project { found.autosave.with_file_name("") } else { found.autosave.clone() };
    let number = numbered(path).iter().find(|(_, d)| real(d) == real(&dir)).map_or(1, |(n, _)| *n);
    s.waiting = written(&dir).map(|written| Waiting { path: path.to_path_buf(), project, dir, number, written });
}

/// The autosave in `dir` when it is the one project.open told of and still there, untouched.
pub fn waiting<'a>(s: &'a Session, dir: &Path) -> Option<&'a Waiting> {
    s.waiting.as_ref().filter(|w| real(&w.dir) == real(dir) && written(dir) == Some(w.written) && !live(dir))
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// After the project is saved to `s.path`: its autosave, and that of where it was before (`old`:
/// another file, or nowhere), have nothing the files lack, except parts still open with unsaved
/// edits, which stay autosaved. One still [`waiting`] stays as it is, and is returned.
pub fn saved(s: &Session, old: Option<&Path>) -> Option<Pending> {
    let was = old.map_or_else(|| s.unsaved_autosave.clone(), |p| own_dir(s, p));
    let dir = dir_of(s);
    remove_own(s, &was);
    remove_own(s, &dir);
    // Only a session that knows which parts are saved: any other would keep every open part.
    if s.tracks_document_saves() && !s.edited_parts().is_empty() {
        let _ = hold_own(s).and_then(|dir| write_parts(s, &dir));
    }
    s.waiting.as_ref().filter(|w| waiting(s, &w.dir).is_some()).and_then(|w| if w.project { whole(&w.path, &w.dir) } else { offer(&w.path, &w.dir) })
}

/// The project whose autosave waits, when that is not the one open now (after Save As).
pub fn left_at(s: &Session) -> Option<&Path> {
    let w = s.waiting.as_ref().filter(|w| waiting(s, &w.dir).is_some())?;
    (s.path.as_deref().map(dir_for).as_deref().map(real) != Some(real(&dir_for(&w.path)))).then_some(&w.path)
}

/// The command that gets the waiting autosave back.
pub fn get_back(s: &Session) -> String {
    format!("project.recover {}", left_at(s).map_or_else(|| serde_json::json!({}), |p| serde_json::json!({"path": p})))
}

/// After a part is saved or closed: take it out of the autosave, if there is one.
pub fn parts_changed(s: &Session) {
    let dir = dir_of(s);
    if dir.join(PARTS).exists() {
        let _ = write_parts(s, &dir);
        // A folder left with nothing in it is no autosave.
        if written(&dir).is_none() {
            remove_own(s, &dir);
        }
    }
}

/// An autosave waiting to be recovered.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    /// The autosaved project, or the folder when only parts were autosaved.
    pub autosave: PathBuf,
    /// Seconds since the Unix epoch.
    pub saved_at: u64,
    /// The parts that were open with unsaved edits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// The project's files were saved by another window or git since the session it is of read
    /// them: it lacks that newer work, and a save after recovering it asks first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub older_than_files: bool,
    /// The names of those files, sorted: changed or added since.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub newer: Vec<String>,
}

/// When the autosave in `dir` was written.
fn written(dir: &Path) -> Option<SystemTime> {
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_name() != LOCK).filter_map(|e| modified(&e.path())).max()
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// What `dir` holds to recover. `over`: the project's own files, which make the autosaved project
/// stale when somebody saved them since (never the parts, which a project save does not write).
fn pending_in(dir: &Path, over: Option<&Path>) -> Option<Pending> {
    let project = dir.join(PROJECT);
    let written = std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_name() != PARTS && e.file_name() != LOCK).filter_map(|e| modified(&e.path())).max();
    let project = written.filter(|w| project.exists() && over.is_none_or(|path| !outrun(path, dir, *w))).map(|w| (project, w));
    let parts = part_ids(dir);
    let parts_at = modified(&dir.join(PARTS)).filter(|_| !parts.is_empty());
    let saved = project.as_ref().map(|p| p.1).max(parts_at)?;
    Some(Pending { autosave: project.map_or_else(|| dir.to_path_buf(), |p| p.0), saved_at: saved.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0), parts, older_than_files: false, newer: vec![] })
}

/// When the files of the project at `path` were last saved.
fn files_saved(path: &Path) -> SystemTime {
    coppercraft_model::file::own_files(path).iter().filter_map(|f| modified(f)).max().unwrap_or(SystemTime::UNIX_EPOCH)
}

/// All that `dir`, an autosave folder of the project at `path`, holds, however old.
fn whole(path: &Path, dir: &Path) -> Option<Pending> {
    let newer = pending_in(dir, Some(path)).is_some_and(|p| p.autosave.ends_with(PROJECT));
    pending_in(dir, None).map(|p| {
        let older = !newer && p.autosave.ends_with(PROJECT);
        Pending { older_than_files: older, newer: if older { newer_files(path, dir) } else { vec![] }, ..p }
    })
}

/// The autosaved project in `dir` when it is older than the files at `path` and has work they lack.
pub fn stale(path: &Path, dir: &Path) -> Option<Pending> {
    whole(path, dir).filter(|p| p.older_than_files && !in_files(path, &p.autosave)).map(|p| Pending { parts: vec![], ..p })
}

/// Whether the design in `autosave` is the one saved at `path`.
fn in_files(path: &Path, autosave: &Path) -> bool {
    use coppercraft_model::file::open;
    let (Ok(mut old), Ok(saved)) = (open(autosave), open(path)) else { return false };
    // A save lists the project's own library; the rest is not design, or is read from the folder.
    if old.libraries.iter().all(|l| saved.libraries.contains(l)) {
        old.libraries.clone_from(&saved.libraries);
    }
    // The autosave says where the Altium files are, and a saved project may not.
    let dir = path.parent().unwrap_or(path);
    let mut saved = saved;
    for p in [&mut old, &mut saved] {
        p.altium = p.altium.take().map(|l| l.shared_from(dir));
    }
    (old.next_id, old.stamp, old.templates) = (saved.next_id, saved.stamp.clone(), saved.templates.clone());
    old == saved
}

/// What to offer of `dir`, an autosave folder of the project at `path`: work newer than the files,
/// or open parts, or else a project older than the files.
fn offer(path: &Path, dir: &Path) -> Option<Pending> {
    pending_in(dir, Some(path)).or_else(|| stale(path, dir))
}

/// Whether only the parts in `dir` were offered: its project is older than the files, and is asked
/// about by itself. One that waited through a save is still what was asked for.
pub fn parts_only(s: &Session, path: &Path, dir: &Path) -> bool {
    !waiting(s, dir).is_some_and(|w| w.project) && offer(path, dir).is_some_and(|p| !p.autosave.ends_with(PROJECT))
}

/// The last autosave of the project at `path` to offer, one older than the files only when there is
/// no other, and then the latest written.
fn last(s: &Session, path: &Path) -> Option<(PathBuf, Pending)> {
    let mut all: Vec<_> = dirs(s, path).filter_map(|d| Some((offer(path, &d)?, d))).map(|(p, d)| (d, p)).collect();
    let at = all.iter().rposition(|(_, p)| !p.older_than_files).or_else(|| (0..all.len()).max_by_key(|&i| written(&all[i].0)))?;
    Some(all.swap_remove(at))
}

/// The autosave folder of a never-saved session that ended without saving or discarding it
/// (the newest, when there are several), and what it holds. Never `s`'s own, nor that of a
/// session still running, here or in another window.
fn abandoned(s: &Session) -> Option<(PathBuf, Pending)> {
    let root = s.unsaved_autosave.parent()?;
    // Before each session had a folder, the autosave lay in the shared one itself.
    let folders = std::fs::read_dir(root).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir() && *p != s.unsaved_autosave && !live(p));
    std::iter::once(root.to_path_buf()).chain(folders).filter_map(|dir| Some((pending_in(&dir, None)?, dir))).max_by_key(|(p, _)| p.saved_at).map(|(p, dir)| (dir, p))
}

/// The autosave to offer back: for the project at `path`, one with parts or with work its own
/// files lack, newer than them if there is one; with no `path`, what a never-saved session left when it crashed.
pub fn pending(s: &Session, path: Option<&Path>) -> Option<Pending> {
    match path {
        Some(path) => last(s, path).map(|(_, p)| p),
        None => abandoned(s).map(|(_, p)| p),
    }
}

/// [`pending`] for the project being opened from `path`. An autosaved project that is in the files
/// already goes, or it would be offered as lost work once they change again.
pub fn on_open(s: &Session, path: &Path) -> Option<Pending> {
    for dir in dirs(s, path).collect::<Vec<_>>() {
        if whole(path, &dir).is_some_and(|p| p.older_than_files && in_files(path, &p.autosave)) {
            remove_project(&dir);
            if part_ids(&dir).is_empty() {
                remove(&dir);
            }
        }
    }
    pending(s, Some(path))
}

/// The folder of the autosave to recover: the one that waits, or the one [`pending`] offers.
pub fn pending_dir(s: &Session, path: Option<&Path>) -> Option<PathBuf> {
    match path {
        Some(path) => dirs(s, path).find(|d| waiting(s, d).is_some()).or_else(|| last(s, path).map(|(dir, _)| dir)),
        None => abandoned(s).map(|(dir, _)| dir),
    }
}

/// Remove an autosave another session left (found by [`pending_dir`]): the shared folder of
/// older versions loses only its own files, never the sessions' folders in it.
pub fn remove_abandoned(s: &Session, dir: &Path) {
    if s.unsaved_autosave.parent() == Some(dir) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| !e.path().is_dir()) {
            let _ = std::fs::remove_file(e.path());
        }
    } else {
        remove(dir);
    }
}

/// When to autosave: every `every` or every `commands` changes, whichever comes first, and
/// only while the project or an open part has unsaved changes.
pub struct Timer {
    last: std::time::Instant,
    edits: u64,
    pub every: std::time::Duration,
    pub commands: u64,
}

impl Default for Timer {
    fn default() -> Self {
        Timer { last: std::time::Instant::now(), edits: 0, every: std::time::Duration::from_secs(60), commands: 20 }
    }
}

impl Timer {
    /// Autosave if due. Returns the file written, or the error to show.
    /// Count from now: as after a save, or when another project is opened.
    pub fn reset(&mut self, s: &Session) {
        self.last = std::time::Instant::now();
        self.edits = s.edits;
    }

    pub fn tick(&mut self, s: &Session) -> Option<Result<PathBuf, String>> {
        if s.edits < self.edits {
            self.reset(s);
        }
        let changed = s.edits != self.edits;
        let due = changed && (self.last.elapsed() >= self.every || s.edits >= self.edits + self.commands);
        if !due {
            return None;
        }
        // A saved project can still have a part open with edits that no file has.
        if !s.dirty && s.edited_parts().is_empty() {
            self.reset(s);
            return None;
        }
        self.last = std::time::Instant::now();
        self.edits = s.edits;
        Some(write(s))
    }
}
