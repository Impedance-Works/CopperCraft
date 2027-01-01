//! The compressed copies of the Altium originals beside a project
//! ([`coppercraft_altium_import::kept`]), as open, save and export use them. A stopgap until an
//! export needs no originals; without it, export.altium works with the originals alone again.

use crate::altium_exports::{adopt, hash_of, share, written};
use crate::{Error, Session};
use coppercraft_altium_import::kept::{self, DIR, others};
use coppercraft_model::AltiumLink;
use std::path::{Path, PathBuf};

/// How a refused export says that new files would do, for who offers them.
pub const NEW_FILES: &str = "\"new_files\": true";
/// How one starts to say that the project's copies are of no use.
pub const UNUSABLE: &str = "the project's copy of the Altium files cannot be used";
/// How one goes on to say that neither the originals nor a copy of them are there.
pub const NOT_THERE: &str = "Say where the Altium files are now";

/// The folder `file` is in: `.` for a name alone.
fn folder_of(file: &Path) -> Option<PathBuf> {
    file.parent().map(|d| if d.as_os_str().is_empty() { PathBuf::from(".") } else { d.to_path_buf() })
}

/// The folder of the project file `path`.
fn folder(path: &Path) -> Option<PathBuf> {
    folder_of(&coppercraft_model::file::locate(path).ok()?)
}

/// The other files the Altium project lists (Output Jobs, libraries and so on), from the copies
/// beside the saved project or on this computer, for an export that writes new files, and the names
/// of those without a good copy.
pub fn other_files(s: &Session) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let Some(link) = s.project.altium.as_ref() else { return (vec![], vec![]) };
    let dir = s.path.as_deref().and_then(folder);
    others::copied(link, dir.as_deref(), s.altium_originals.as_deref())
}

/// What to say of the other files the project lists that have no copy, or none.
pub fn no_copy(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| format!("the .PrjPcb lists {}, of which the project has no copy: put {} beside the new files, or take them out of the project in Altium", some(names), if names.len() == 1 { "it" } else { "them" }))
}

/// What the open project has: its link, and its folder once it has one.
fn here(s: &Session) -> Option<(&AltiumLink, PathBuf)> {
    Some((s.project.altium.as_ref()?, folder(s.path.as_deref()?)?))
}

/// After a project was opened: on a computer that has no unpacked copy of its Altium files, make
/// one, and take in what others exported. What cannot be read is said when it is needed, and what
/// cannot be written now.
pub fn opened(s: &Session) -> Option<String> {
    let (Some((link, dir)), Some(store)) = (here(s), &s.altium_originals) else { return None };
    if !link.folder(store).is_dir() && kept::listed(link, &dir) {
        let _ = kept::unpack(link, &dir, store);
    }
    others::follow(link, &dir, store);
    take_in(s, link, store)
}

/// After a project was opened: an older import made the text frames of a sheet's template into
/// plain text, which gets its box back where it is untouched, from the copy of the files. Nothing
/// is written; the next save keeps it.
pub fn box_frames_again(s: &mut Session) {
    if !coppercraft_altium_import::may_need_boxes(&s.project) {
        return;
    }
    if let Ok((prj, _hold)) = copy(s) {
        coppercraft_altium_import::box_again_from(&mut s.project, &prj);
    }
}

/// Take in what others exported, from beside the open project. What to say when that failed.
fn take_in(s: &Session, link: &AltiumLink, store: &Path) -> Option<String> {
    let file = coppercraft_model::file::locate(s.path.as_deref()?).ok()?;
    adopt(link, store, &file, &s.project, s.dirty)
}

/// Before the project is written to `file`: give its folder a copy of each Altium file. What to
/// say when one cannot be had; the save goes on without it.
pub fn before_save(s: &mut Session, file: &Path) -> Option<String> {
    let link = s.project.altium.clone()?;
    let dir = folder_of(file)?;
    let mut looked = s.altium_copies.take().filter(|(d, _)| *d == dir).map(|(_, files)| files).unwrap_or_default();
    let before = s.path.as_deref().and_then(folder);
    let without = kept::keep(&link, &dir, before.as_deref(), s.altium_originals.as_deref(), &mut looked);
    s.altium_copies = Some((dir, looked));
    (!without.is_empty()).then(|| format!("the project is saved, but without a copy of these Altium files in {DIR}: {}. export.altium then needs the originals as they were at the import: {}, and save again", without.join(", "), if link.lost.is_some() { "say where they are with project.find_altium".into() } else { format!("keep them, or put them back at {}", link.path.display()) }))
}

/// Whether the folder `file` is in has no copies yet, asked before a save.
pub fn first_copies(file: &Path) -> bool {
    folder_of(file).is_some_and(|d| !d.join(DIR).is_dir())
}

/// What to tell after the save that first put copies beside the project `file`.
pub fn told(file: &Path) -> Option<String> {
    let all = std::fs::read_dir(folder_of(file)?.join(DIR)).ok()?;
    let bytes: u64 = all.flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    let size = if bytes < 1_000_000 { format!("{} kB", bytes.div_ceil(1000)) } else { format!("{:.1} MB", bytes as f64 / 1e6) };
    Some(format!("Copies of the original Altium files are now kept in {DIR} ({size}): the sheets, boards, libraries and other files the project lists, but not its generated outputs, and anyone you give the project to gets them too"))
}

/// After the project was written to `file`: put the exports made here beside its copies.
pub fn after_save(s: &Session, file: &Path) {
    if let (Some(link), Some(store)) = (&s.project.altium, &s.altium_originals) {
        share(link, store, file, &s.project);
    }
}

/// Put an export just made beside the saved project, as it may go to someone else without another
/// save. With unsaved changes the next save does it.
pub fn exported(s: &Session) {
    let file = s.path.as_deref().filter(|_| !s.dirty).and_then(|p| coppercraft_model::file::locate(p).ok());
    if let (Some(link), Some(store), Some(file)) = (&s.project.altium, &s.altium_originals, file) {
        share(link, store, &file, &s.project);
    }
}

/// The unpacked copy of the Altium files as they were at the import. Where the session has no
/// place of its own for it, it is in the folder that comes with it and goes when that is dropped.
pub fn copy(s: &Session) -> Result<(PathBuf, Option<tempfile::TempDir>), String> {
    let link = s.project.altium.as_ref().ok_or("the design has no link to Altium files")?;
    if let Some(file) = s.altium_originals.as_deref().and_then(|store| link.kept(store)) {
        kept::all_inside(link, &file)?;
        if let Some((_, dir)) = here(s) {
            others::ready(link, &file, &dir);
        }
        return Ok((file, None));
    }
    let dir = here(s).map(|(_, dir)| dir).filter(|d| d.join(DIR).is_dir()).ok_or("the project has no copy of them")?;
    let unpack = |store: &Path| {
        let file = kept::unpack(link, &dir, store).map_err(|e| e.to_string())?;
        kept::all_inside(link, &file).map(|()| file)
    };
    if let Some(store) = &s.altium_originals {
        return Ok((unpack(store)?, None));
    }
    let hold = tempfile::tempdir().map_err(|e| e.to_string())?;
    Ok((unpack(hold.path())?, Some(hold)))
}

/// [`copy`], and what others exported, for looking at what changed in Altium: a session can get its
/// store after the project was opened. Without a copy the look says so.
pub fn ready(s: &Session) -> Option<String> {
    let store = s.altium_originals.as_ref()?;
    let _ = copy(s);
    take_in(s, here(s)?.0, store)
}

/// Whether there is a copy of all the Altium files, by name alone.
pub fn has_copies(s: &Session) -> bool {
    let unpacked = || Some(s.project.altium.as_ref().filter(|l| l.away.is_empty())?.copy_place(s.altium_originals.as_deref()?)?.is_file());
    here(s).is_some_and(|(link, dir)| kept::listed(link, &dir)) || unpacked().unwrap_or(false)
}

/// Whether the project had copies, though they may be damaged or some may be gone.
fn had_copies(s: &Session, link: &AltiumLink) -> bool {
    let unpacked = || s.altium_originals.as_deref().filter(|_| link.away.is_empty()).and_then(|store| link.copy_place(store));
    here(s).is_some_and(|(_, dir)| kept::begun(link, &dir)) || unpacked().is_some_and(|f| f.is_file())
}

/// Of `files`, which an export from `source` (none for new files) is about to write into `dir`, those
/// there that would lose something: neither as they are in the source or were at the import, nor what
/// they will be, nor as any export wrote them. Someone may have worked on them there, or they may be another's. One that cannot be read
/// counts.
pub fn newer(s: &Session, source: Option<&Path>, dir: &Path, files: &[(String, Vec<u8>)]) -> Vec<String> {
    let link = s.project.altium.as_ref();
    let there: Vec<_> = files.iter().filter_map(|(rel, bytes)| {
        let file = dir.join(rel);
        file.symlink_metadata().ok()?;
        let now = hash_of(&file);
        let was = |h: &String| link.and_then(|l| l.files.get(rel)) == Some(h) || source.and_then(|main| hash_of(&main.with_file_name("").join(rel))).as_ref() == Some(h);
        let same = std::fs::read(&file).is_ok_and(|b| b == *bytes) || now.as_ref().is_some_and(was);
        (!same).then_some((rel, now))
    }).collect();
    if there.is_empty() {
        return vec![];
    }
    let wanted: Vec<&String> = there.iter().filter_map(|t| t.1.as_ref()).collect();
    let none = AltiumLink::default();
    let link = link.unwrap_or(&none);
    let ours = written(link, s.altium_originals.as_deref(), here(s).map(|h| h.1).as_deref(), &wanted);
    there.into_iter().filter(|(_, now)| now.as_ref().is_none_or(|h| !ours.contains(h))).map(|(f, _)| f.clone()).collect()
}

/// Whether two paths are one file or folder, by whatever spelling or link.
fn same(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        id(a).is_some() && id(a) == id(b)
    }
    #[cfg(not(unix))]
    {
        a.canonicalize().ok().is_some_and(|x| b.canonicalize().ok() == Some(x))
    }
}

/// Whether an export from `source` into `dir` would write where the Altium originals are, or where
/// files are that may be them.
pub fn holds_originals(link: Option<&AltiumLink>, source: Option<&Path>, dir: &Path) -> bool {
    let known = link.into_iter().flat_map(|l| match &l.lost {
        Some(lost) => lost.near.iter().map(PathBuf::as_path).collect(),
        None => vec![l.path.as_path()],
    });
    let theirs = |main: &Path, f: &str| {
        let file = main.with_file_name("").join(f);
        // A document outside the folder is never written by its path from there, so `..` out of
        // `dir`, which may lead to it, does not count.
        let below = Path::new(f).components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir));
        folder_of(&file).is_some_and(|d| same(&d, dir)) || below && same(&file, &dir.join(f))
    };
    source.into_iter().chain(known).any(|main| {
        folder_of(main).is_some_and(|d| same(&d, dir)) || link.is_some_and(|l| l.files.keys().any(|f| theirs(main, l.place(f))))
    })
}

/// What an export starts from.
#[derive(Default)]
pub struct Start {
    /// The Altium file; none for new files.
    pub source: Option<PathBuf>,
    /// That file is the project's copy.
    pub copied: bool,
    /// What to say with the result.
    pub said: Vec<String>,
    /// A folder that is there until the export is done.
    pub hold: Option<tempfile::TempDir>,
}

/// The Altium files an export starts from: `given`, or the ones the project remembers, or their
/// copy when those are gone. Refused when the files have changed, as records would be patched that
/// are no longer the same objects, unless `from_copy` asks for the copy.
pub fn start(s: &mut Session, given: Option<PathBuf>, from_copy: bool) -> crate::Result<Start> {
    let refuse = |why: String| Err(Error::Refused(format!("nothing was written: {why}")));
    if from_copy && given.is_some() {
        return refuse("give `source` or `from_copy`, not both".into());
    }
    let Some(link) = s.project.altium.clone() else {
        if from_copy {
            return refuse("this design has no link to Altium files, so there is no copy of them. Leave out `from_copy`".into());
        }
        let lost = given.is_none() && s.came_from_altium();
        let said = lost.then(|| "this design came from Altium, but with no `source` new files were written from scratch: give `source`, the original .PrjPcb, to keep what Altium had".into());
        return Ok(Start { source: given, said: Vec::from_iter(said), ..Default::default() });
    };
    let (own, gone) = (given.is_none(), given.is_none() && !link.there());
    let source = given.unwrap_or_else(|| link.path.clone());
    // The same files in another place: that is where they are from now on.
    let same = source.file_name() == link.path.file_name();
    let moved = if same && !gone { link.at(&source) } else { link.clone() };
    // Of originals that were not found, a file of that name is another's: it says nothing of them.
    let now = if gone { Default::default() } else { moved.differs(&source) };
    if gone || own && !now.is_empty() && (from_copy || now.changed.is_empty()) {
        match copy(s) {
            Ok((file, hold)) => {
                let since = (!now.changed.is_empty()).then(|| format!("written from the project's copy of the Altium files as they were at the import. What was changed in Altium since is not in the result ({})", now.changed.join(", ")));
                // Files that may be the originals are there, and may hold more than the copy.
                let near = link.lost.as_ref().filter(|l| gone && !l.near.is_empty()).map(|l| format!("written from the project's copy of the Altium files as they were at the import. {}: if they are this design's and were changed since, that is not in the result", l.why));
                let out = no_copy(&others::left_out(&file));
                return Ok(Start { source: Some(file), copied: true, said: since.into_iter().chain(near).chain(out).collect(), hold });
            }
            // A copy that is there but damaged never becomes new files that nobody asked for.
            Err(why) if from_copy || gone && had_copies(s, &link) => {
                return refuse(format!("{UNUSABLE}: {why}. Get the folder {DIR} of the project back from git or a backup; or give `source`, where the Altium files are as they were at the import (project.find_altium remembers that place); or pass {NEW_FILES} to write new Altium files from this design alone, with the project's other files from its copies, but without what only the originals held"));
            }
            Err(why) if gone => {
                let first = link.lost.as_ref().map_or_else(|| format!("the Altium original {} is not there any more", link.path.display()), |l| l.why.clone());
                return refuse(format!("{first}, and {why}. {NOT_THERE} with project.find_altium {{\"source\": \"/path/to/it\"}} (or give `source`), or pass {NEW_FILES} to write new Altium files from this design alone, with the project's other files from its copies, but without what only the originals held"));
            }
            Err(_) => {}
        }
    }
    if !now.is_empty() {
        let named = |what: &str, files: &[String]| (!files.is_empty()).then(|| format!("{what}: {}", files.join(", ")));
        let which = [named("changed", &now.changed), named("missing", &now.missing)].into_iter().flatten().collect::<Vec<_>>().join("; ");
        // Those the project knows are looked at as they are; others it must be told of first.
        let first = if same && moved.path != link.path { format!("project.find_altium {} says that they are this design's and lists what changed", serde_json::json!({"source": source})) } else { "project.altium_changes {} lists what changed in them".into() };
        return refuse(format!(
            "the Altium files at {} are not as this design was imported from them ({which}), so the edits made here cannot be matched to them. Look at Changes In Altium first: {first}, project.reload_altium takes it in and keeps the edits made here, and then export again. Or pass \"from_copy\": true to write into another folder from the project's copy of the files as they were at the import, without what was changed in Altium; or give `source`, a copy of those files from a backup or git; or import them again with project.import_altium to take what changed in them (edits made here are lost); or pass {NEW_FILES} to write new Altium files from this design alone",
            source.display()
        ));
    }
    // While files are where they were, or may be, these are a copy, and not to be taken for them.
    let mains = link.mains();
    let copy = !mains.contains(&moved.path) && mains.iter().any(|p| p.exists());
    if moved != link && !copy {
        s.project.altium = Some(moved);
        s.dirty = true;
    }
    Ok(Start { source: Some(source), ..Default::default() })
}

/// The first ten of `files`, and how many more there are.
fn some(files: &[String]) -> String {
    let more = files.len().saturating_sub(10);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("{}{more}", files[..files.len().min(10)].join(", "))
}
