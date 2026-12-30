//! Write export files into a temporary folder first, so they can be listed before they replace
//! anything in the target folder.

use crate::{Error, Result};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_temp(target: &Path) -> Result<Temp> {
    loop {
        let path = std::env::temp_dir().join(format!("coppercraft-staged-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(Temp(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Refused(format!("could not make a temporary folder for {}: {e}", target.display()))),
        }
    }
}

fn gather(root: &Path, at: &Path, target: &Path, out: &mut Vec<(String, PathBuf, u64)>) -> Result<()> {
    let list = |e: &dyn std::fmt::Display| Error::Refused(format!("could not list the files for {}: {e}", target.display()));
    for entry in std::fs::read_dir(at).map_err(|e| list(&e))? {
        let path = entry.map_err(|e| list(&e))?.path();
        if path.is_dir() {
            gather(root, &path, target, out)?;
        } else if path.is_file() {
            let rel = path.strip_prefix(root).map_err(|e| list(&e))?;
            let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            let bytes = std::fs::metadata(&path).map_err(|e| list(&e))?.len();
            out.push((name, rel.to_path_buf(), bytes));
        }
    }
    Ok(())
}

fn check_writable(dir: &Path) -> Result<()> {
    loop {
        let probe = dir.join(format!(".coppercraft-write-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::File::create_new(&probe) {
            Ok(file) => {
                drop(file);
                return std::fs::remove_file(&probe).map_err(|e| Error::Refused(format!("could not write into {}: {e}", dir.display())));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Refused(format!("could not write into {}: {e}", dir.display()))),
        }
    }
}

struct Kept {
    name: String,
    at: PathBuf,
    bytes: Option<Vec<u8>>,
}

/// The exact bytes at `at`, or None when there is no file there. Links and other non-files are
/// refused: writing or removing one would change it rather than a file there.
fn original(at: &Path) -> Result<Option<Vec<u8>>> {
    let unread = |e: std::io::Error| Error::Refused(format!("could not read {}: {e}", at.display()));
    match std::fs::symlink_metadata(at) {
        Ok(m) if m.file_type().is_symlink() => Err(Error::Refused(format!("nothing was written: {} is a link to a file elsewhere; put the file itself there, or export to another folder", at.display()))),
        Ok(m) if m.is_file() => std::fs::read(at).map(Some).map_err(unread),
        Ok(_) => Err(Error::Refused(format!("nothing was written: {} is not a file; move it away or export to another folder", at.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(unread(e)),
    }
}

/// Refuse when a kept file is not as it was when the export read it.
fn check_kept(kept: &[Kept]) -> Result<()> {
    let mut changed = vec![];
    for k in kept {
        let now = original(&k.at)?;
        if now == k.bytes {
            continue;
        }
        let what = match (&k.bytes, &now) {
            (None, Some(_)) => "was added",
            (Some(_), None) => "was deleted",
            _ => "was changed",
        };
        changed.push(format!("{} {what}", k.at.display()));
    }
    if changed.is_empty() {
        return Ok(());
    }
    Err(Error::Refused(format!(
        "nothing was written: {} while the export was being made, so replacing or removing it would lose what is new in it; run the export again to include it, or move it away if it should not be kept",
        changed.join("; ")
    )))
}

/// Run `write` into a temporary folder, list the files it made and the kept files it dropped, and
/// copy them into `target` unless `preview` is set. Files named in `keep` are copied from `target`
/// first, so a writer can add to them. `write` returns the writer's own result.
pub(super) fn export<T>(target: &Path, keep: &[&str], preview: bool, write: impl FnOnce(&Path) -> std::result::Result<T, String>) -> Result<(T, Vec<Value>, Vec<String>)> {
    if target.exists() && !target.is_dir() {
        return Err(Error::Refused(format!("{} is a file, not a folder", target.display())));
    }
    let temp = make_temp(target)?;
    let mut kept = Vec::with_capacity(keep.len());
    for name in keep {
        let at = target.join(name);
        let bytes = original(&at)?;
        if let Some(bytes) = &bytes {
            std::fs::write(temp.0.join(name), bytes).map_err(|e| Error::Refused(format!("could not copy {} to the temporary folder: {e}", at.display())))?;
        }
        kept.push(Kept { name: (*name).to_string(), at, bytes });
    }
    let (temp_text, target_text) = (temp.0.to_string_lossy().into_owned(), target.to_string_lossy().into_owned());
    let made = write(&temp.0).map_err(|e| {
        let e = e.replace(&temp_text, &target_text);
        Error::Refused(if e.contains(&target_text) { e } else { format!("could not export into {}: {e}", target.display()) })
    })?;
    let mut written = vec![];
    gather(&temp.0, &temp.0, target, &mut written)?;
    written.sort_by(|a, b| a.0.cmp(&b.0));
    let list: Vec<Value> = written.iter().map(|(name, rel, bytes)| json!({"name": name, "bytes": bytes, "replaces": target.join(rel).is_file()})).collect();
    let mut gone: Vec<String> = kept.iter().filter(|k| k.bytes.is_some() && !temp.0.join(k.name.as_str()).exists()).map(|k| k.name.clone()).collect();
    gone.sort();
    gone.dedup();
    if !preview {
        check_kept(&kept)?;
        install(target, &temp.0, &written, &gone, &kept)?;
    }
    Ok((made, list, gone))
}

struct Swap {
    name: String,
    to: PathBuf,
    new: Option<PathBuf>,
    source: Option<PathBuf>,
    old: PathBuf,
    had_old: bool,
    moved_old: bool,
    installed: bool,
}

fn hidden(path: &Path, tag: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.{tag}{}", std::process::id()))
}

/// Whether the kept file at `at` existed when the export read it.
fn kept_had_file(kept: &[Kept], at: &Path) -> Option<bool> {
    kept.iter().find(|k| k.at.as_path() == at).map(|k| k.bytes.is_some())
}

/// Remove the new files copied so far.
fn clear_staged(swaps: &[Swap]) {
    for new in swaps.iter().filter_map(|s| s.new.as_deref()) {
        let _ = std::fs::remove_file(new);
    }
}

/// Install only into a vacant path. If another writer won the race, keep the
/// source for the caller's cleanup or recovery, including when restoring a backup.
fn move_to_vacant(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut file = tempfile::TempPath::try_from_path(from)?;
    file.disable_cleanup(true);
    file.persist_noclobber(to).or_else(|e| move_without_the_system(e.error, from, to))
}

/// Some drives, such as an exFAT stick on a Mac, cannot move a file only when its place is vacant.
/// There, look first and then move it. `refused` is what the first try said.
fn move_without_the_system(refused: std::io::Error, from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(to) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && refused.kind() != std::io::ErrorKind::AlreadyExists => std::fs::rename(from, to),
        _ => Err(refused),
    }
}

/// Remove the new files copied so far, and the one that failed.
fn forget(swaps: &[Swap], failed: &Path) {
    clear_staged(swaps);
    let _ = std::fs::remove_file(failed);
}

/// Copy every new file beside its target, then rename them into place. If any step fails, remove
/// what this run made and put the old files back. Files named in `gone` are taken away.
fn install(target: &Path, temp: &Path, written: &[(String, PathBuf, u64)], gone: &[String], kept: &[Kept]) -> Result<()> {
    install_after(target, temp, written, gone, kept, || {})
}

/// Take away the new files that are in place and put the old ones back. Returns the names of
/// those that could not be.
fn put_back(swaps: &[Swap]) -> Vec<String> {
    let mut stuck = vec![];
    for s in swaps.iter().rev() {
        if s.installed {
            match std::fs::symlink_metadata(&s.to) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Ok(m) if m.is_file() => {
                    let ours = match &s.source {
                        Some(source) => matches!((std::fs::read(&s.to), std::fs::read(source)), (Ok(a), Ok(b)) if a == b),
                        None => false,
                    };
                    if ours {
                        if let Err(e) = std::fs::remove_file(&s.to)
                            && e.kind() != std::io::ErrorKind::NotFound
                        {
                            stuck.push(s.name.clone());
                        }
                    } else {
                        stuck.push(s.name.clone());
                    }
                }
                _ => stuck.push(s.name.clone()),
            }
        }
        if s.moved_old {
            match std::fs::symlink_metadata(&s.to) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if move_to_vacant(&s.old, &s.to).is_err() {
                        stuck.push(s.name.clone());
                    }
                }
                _ => stuck.push(s.name.clone()),
            }
        }
        if let Some(new) = &s.new
            && let Err(e) = std::fs::remove_file(new)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            stuck.push(s.name.clone());
        }
    }
    stuck.sort();
    stuck.dedup();
    stuck
}

fn install_after(target: &Path, temp: &Path, written: &[(String, PathBuf, u64)], gone: &[String], kept: &[Kept], after_check: impl FnOnce()) -> Result<()> {
    std::fs::create_dir_all(target).map_err(|e| Error::Refused(format!("could not make {}: {e}", target.display())))?;
    check_writable(target)?;
    let mut swaps: Vec<Swap> = Vec::with_capacity(written.len() + gone.len());
    for (name, rel, _) in written {
        let to = target.join(rel);
        let new = hidden(&to, "new");
        if let Some(parent) = to.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            forget(&swaps, &new);
            return Err(Error::Refused(format!("could not make {}: {e}", parent.display())));
        }
        if let Err(e) = std::fs::copy(temp.join(rel), &new) {
            forget(&swaps, &new);
            return Err(Error::Refused(format!("could not write {name} into {}: {e}", target.display())));
        }
        let had_old = kept_had_file(kept, &to).unwrap_or(to.is_file());
        swaps.push(Swap { name: name.as_str().to_string(), old: hidden(&to, "old"), had_old, moved_old: false, installed: false, to, new: Some(new), source: Some(temp.join(rel)) });
    }
    if let Err(e) = check_kept(kept) {
        clear_staged(&swaps);
        return Err(e);
    }
    after_check();
    for name in gone {
        let to = target.join(name);
        if kept_had_file(kept, &to).unwrap_or(to.is_file()) {
            swaps.push(Swap { name: name.clone(), old: hidden(&to, "old"), had_old: true, moved_old: false, installed: false, to, new: None, source: None });
        }
    }
    let mut failure: Option<String> = None;
    for s in &mut swaps {
        if s.had_old {
            if let Err(e) = std::fs::rename(&s.to, &s.old) {
                failure = Some(format!("could not write {} into {}: {e}", s.name, target.display()));
                break;
            }
            s.moved_old = true;
            // Check the exact file we moved, including edits made while earlier
            // files were being installed. Rollback restores these newer bytes.
            if let Some(k) = kept.iter().find(|k| k.at == s.to)
                && !original(&s.old).is_ok_and(|now| now == k.bytes)
            {
                failure = Some(format!("{} changed during export. Run the export again to include the changes.", s.to.display()));
                break;
            }
        }
        if let Some(new) = &s.new {
            if let Err(e) = move_to_vacant(new, &s.to) {
                failure = Some(format!("could not write {} into {}: {e}", s.name, target.display()));
                break;
            }
            s.installed = true;
        }
    }
    if let Some(message) = failure {
        let stuck = put_back(&swaps);
        return Err(Error::Refused(if stuck.is_empty() { message } else { format!("{message}; could not put {} back", stuck.join(", ")) }));
    }
    for s in &swaps {
        if s.moved_old {
            let _ = std::fs::remove_file(&s.old);
        }
    }
    Ok(())
}

/// Whether `suffix` is a file that only some boards get, as [`coppercraft_gerber::plot`] names them:
/// an inner copper layer, a mechanical layer, the V-score lines or the holes between two layers.
fn comes_and_goes(suffix: &str) -> bool {
    let number = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit());
    if let Some(layer) = suffix.strip_suffix(".gbr") {
        return layer == "V_Score" || layer.strip_prefix("Mechanical_").is_some_and(number) || layer.strip_prefix("In").and_then(|t| t.strip_suffix("_Cu")).is_some_and(number);
    }
    let span = suffix.strip_suffix(".drl").and_then(|t| t.strip_prefix('L')).and_then(|t| t.split_once("-L"));
    span.is_some_and(|(a, b)| number(a) && number(b))
}

/// Names of files directly in `target` that an earlier Gerber export of this board wrote and this
/// run no longer writes. The whole name has to match, so another board's files (`Main-2` beside
/// `Main`) stay, and the file has to say that CopperCraft made it.
pub(super) fn stale(target: &Path, written: &[String]) -> Vec<String> {
    let Some(stem) = written.iter().find_map(|n| n.strip_suffix("job.gbrjob")) else { return vec![] };
    let Ok(entries) = std::fs::read_dir(target) else { return vec![] };
    let ours = |path: PathBuf| {
        let mut head = vec![];
        std::fs::File::open(path).and_then(|f| f.take(2048).read_to_end(&mut head)).is_ok() && String::from_utf8_lossy(&head).contains("CopperCraft")
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, path)| !written.contains(name) && name.strip_prefix(stem).is_some_and(comes_and_goes) && ours(path.clone()))
        .map(|(name, _)| name)
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("coppercraft-staged-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn listed(r: &serde_json::Value) -> Vec<(String, u64)> {
        r["list"].as_array().unwrap().iter().map(|f| (f["name"].as_str().unwrap().to_string(), f["bytes"].as_u64().unwrap())).collect()
    }

    fn files(dir: &Path) -> BTreeMap<String, String> {
        std::fs::read_dir(dir).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap())).collect()
    }

    fn to_folder(file: &Path) -> Result<(), String> {
        let trash = file.parent().unwrap().join("trash");
        std::fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
        std::fs::rename(file, trash.join(file.file_name().unwrap())).map_err(|e| e.to_string())
    }

    #[test]
    fn a_drive_without_exclusive_moves_still_gets_the_file_and_keeps_another_writers() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("new"), dir.path().join("there"));
        let unsupported = || std::io::Error::from(std::io::ErrorKind::Unsupported);
        std::fs::write(&from, "ours").unwrap();
        super::move_without_the_system(unsupported(), &from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"ours");
        assert!(!from.exists());
        std::fs::write(&from, "newer").unwrap();
        assert!(super::move_without_the_system(unsupported(), &from, &to).is_err());
        assert_eq!((std::fs::read(&to).unwrap(), std::fs::read(&from).unwrap()), (b"ours".to_vec(), b"newer".to_vec()));
    }

    #[test]
    fn a_kicad_preview_lists_what_the_real_run_writes_and_leaves_nothing() {
        let root = scratch("kicad-preview");
        let target = root.join("kicad");
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let before = s.project.clone();
        let undo = s.undo.len();
        let preview = s.run("export.kicad", json!({"dir": target, "name": "Demo", "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!target.exists(), "the preview made the target folder");
        assert_eq!((&s.project, s.undo.len()), (&before, undo), "the preview changed the project");
        let real = s.run("export.kicad", json!({"dir": target, "name": "Demo"})).unwrap();
        assert_eq!(listed(&preview), listed(&real));
        assert!(listed(&real).iter().any(|(n, _)| n == "Demo.kicad_pcb"));
        assert!(real["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(false)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_temporary_folder_is_removed_on_success_and_failure() {
        let root = scratch("temp");
        let target = root.join("out");
        let mut temp = None;
        let e = super::export(&target, &[], false, |out| -> std::result::Result<(), String> {
            temp = Some(out.to_path_buf());
            Err("boom".to_string())
        });
        let e = e.unwrap_err().to_string();
        assert!(e.contains(&target.display().to_string()), "{e}");
        assert!(!temp.unwrap().exists(), "the temporary folder stayed after a failure");
        let mut temp = None;
        super::export(&target, &[], false, |out| {
            temp = Some(out.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert!(!temp.unwrap().exists(), "the temporary folder stayed");
        assert!(target.is_dir());
        let preview_target = root.join("preview");
        let mut temp = None;
        let (_, list, gone) = super::export(&preview_target, &[], true, |out| {
            temp = Some(out.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert!(list.is_empty() && gone.is_empty());
        assert!(!temp.unwrap().exists(), "the temporary folder stayed after a preview");
        assert!(!preview_target.exists(), "the preview made the target folder");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_run_replaces_every_file_and_keeps_libraries_added_to_the_table() {
        let root = scratch("kicad-replace");
        let target = root.join("kicad");
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let first = s.run("export.kicad", json!({"dir": target, "name": "Demo"})).unwrap();
        assert!(first["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(false)));
        let table = target.join("sym-lib-table");
        let text = std::fs::read_to_string(&table).unwrap();
        let body = text.trim_end().strip_suffix(')').unwrap();
        std::fs::write(&table, format!("{body}\n\t(lib (name \"Extra\")(type \"KiCad\")(uri \"${{KIPRJMOD}}/Extra.kicad_sym\")(options \"\")(descr \"\"))\n)\n")).unwrap();
        let second = s.run("export.kicad", json!({"dir": target, "name": "Demo"})).unwrap();
        assert!(second["list"].as_array().unwrap().iter().all(|f| f["replaces"] == json!(true)));
        assert!(std::fs::read_to_string(&table).unwrap().contains("Extra"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_the_export_does_not_write_are_untouched() {
        let root = scratch("kicad-other");
        let target = root.join("kicad");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let r = s.run("export.kicad", json!({"dir": target, "name": "Demo"})).unwrap();
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        assert!(!listed(&r).iter().any(|(n, _)| n == "notes.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gerbers_preview_then_real_match_export_directly() {
        let root = scratch("gerbers");
        let target = root.join("out");
        let direct = root.join("direct");
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        let preview = s.run("export.gerbers", json!({"dir": target, "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!target.exists(), "the preview made the target folder");
        let real = s.run("export.gerbers", json!({"dir": target})).unwrap();
        assert_eq!(listed(&preview), listed(&real));
        let flat = coppercraft_model::panel::flatten(&s.project, 0).unwrap();
        coppercraft_gerber::export(&flat, &direct, &coppercraft_gerber::Options::default()).unwrap();
        let (a, b) = (files(&target), files(&direct));
        assert_eq!(a.len(), b.len());
        let undated = |s: &str| s.lines().filter(|l| !l.contains("date ")).collect::<Vec<_>>().join("\n");
        for (name, text) in &a {
            let other = b.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(undated(text), undated(other), "{name}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_target_path_that_is_a_file_is_refused_and_nothing_changes() {
        let root = scratch("target-file");
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("out");
        std::fs::write(&target, "a file").unwrap();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        let before = s.project.clone();
        let undo = s.undo.len();
        for (cmd, params) in [("export.kicad", json!({"dir": target, "name": "Demo"})), ("export.gerbers", json!({"dir": target}))] {
            let e = s.run(cmd, params).unwrap_err().to_string();
            assert!(e.contains(&target.display().to_string()), "{cmd}: {e}");
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "a file");
            assert_eq!((&s.project, s.undo.len()), (&before, undo), "{cmd} changed something");
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_replace_puts_the_old_files_back_and_removes_new_ones() {
        let root = scratch("rollback");
        let target = root.join("out");
        std::fs::create_dir_all(target.join("b.txt")).unwrap();
        std::fs::write(target.join("a.txt"), "old a").unwrap();
        let e = super::export(&target, &[], false, |out| {
            std::fs::write(out.join("a.txt"), "new a").unwrap();
            std::fs::write(out.join("b.txt"), "new b").unwrap();
            std::fs::write(out.join("c.txt"), "new c").unwrap();
            Ok(())
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("b.txt"), "{e}");
        assert_eq!(std::fs::read_to_string(target.join("a.txt")).unwrap(), "old a");
        assert!(target.join("b.txt").is_dir());
        assert!(!target.join("c.txt").exists());
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_removed_kept_file_leaves_unrelated_files_alone() {
        let root = scratch("kept-removed");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("old.txt"), "old kept").unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        super::export(&target, &["old.txt"], false, |out| {
            std::fs::remove_file(out.join("old.txt")).unwrap();
            std::fs::write(out.join("new.txt"), "new").unwrap();
            Ok(())
        })
        .unwrap();
        assert!(!target.join("old.txt").exists(), "the kept file the writer dropped stayed");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me", "an unrelated file changed");
        assert_eq!(std::fs::read_to_string(target.join("new.txt")).unwrap(), "new");
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_kept_file_is_refused_and_leaves_unrelated_files_and_link_targets_alone() {
        let root = scratch("kept-linked");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        std::os::unix::fs::symlink(target.join("notes.txt"), target.join("linked.txt")).unwrap();
        let e = super::export(&target, &["linked.txt"], false, |_| -> std::result::Result<(), String> {
            panic!("the writer ran after refusing a linked kept file");
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("linked.txt") && e.contains("link to a file elsewhere") && e.contains("nothing was written"), "{e}");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me", "the link target changed");
        assert!(target.join("linked.txt").is_symlink(), "the linked kept file was replaced or removed");
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_externally_changed_kept_file_is_refused_and_no_other_target_file_changes() {
        let root = scratch("kept-changed");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("sidecar.txt"), "old sidecar").unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        let e = super::export(&target, &["sidecar.txt"], false, |out| {
            std::fs::write(out.join("sidecar.txt"), "updated sidecar").unwrap();
            std::fs::write(out.join("new.txt"), "new").unwrap();
            std::fs::write(target.join("sidecar.txt"), "edited elsewhere").unwrap();
            Ok(())
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("nothing was written") && e.contains("sidecar.txt") && e.contains("was changed") && e.contains("run the export again"), "{e}");
        assert_eq!(std::fs::read_to_string(target.join("sidecar.txt")).unwrap(), "edited elsewhere");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        assert!(!target.join("new.txt").exists(), "the refused export installed another file");
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_externally_added_kept_file_is_refused_and_no_other_target_file_changes() {
        let root = scratch("kept-added");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        let e = super::export(&target, &["sidecar.txt"], false, |out| {
            std::fs::write(out.join("sidecar.txt"), "new sidecar").unwrap();
            std::fs::write(out.join("new.txt"), "new").unwrap();
            std::fs::write(target.join("sidecar.txt"), "made elsewhere").unwrap();
            Ok(())
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("nothing was written") && e.contains("sidecar.txt") && e.contains("was added") && e.contains("run the export again"), "{e}");
        assert_eq!(std::fs::read_to_string(target.join("sidecar.txt")).unwrap(), "made elsewhere");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        assert!(!target.join("new.txt").exists(), "the refused export installed another file");
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_externally_deleted_kept_file_is_refused_and_no_other_target_file_changes() {
        let root = scratch("kept-deleted");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("sidecar.txt"), "old sidecar").unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        let e = super::export(&target, &["sidecar.txt"], false, |out| {
            std::fs::remove_file(out.join("sidecar.txt")).unwrap();
            std::fs::write(out.join("new.txt"), "new").unwrap();
            std::fs::remove_file(target.join("sidecar.txt")).unwrap();
            Ok(())
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("nothing was written") && e.contains("sidecar.txt") && e.contains("was deleted") && e.contains("run the export again"), "{e}");
        assert!(!target.join("sidecar.txt").exists(), "the refused export put the deleted file back");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        assert!(!target.join("new.txt").exists(), "the refused export installed another file");
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["notes.txt".to_string()], "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_preview_with_a_kept_file_leaves_it_and_the_rest_of_the_target_alone() {
        let root = scratch("kept-preview");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("sidecar.txt"), "old sidecar").unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        let (_, list, gone) = super::export(&target, &["sidecar.txt"], true, |out| {
            std::fs::write(out.join("sidecar.txt"), "updated sidecar").unwrap();
            std::fs::write(out.join("new.txt"), "new").unwrap();
            Ok(())
        })
        .unwrap();
        assert!(gone.is_empty());
        assert!(list.iter().any(|f| f["name"] == "sidecar.txt" && f["replaces"] == json!(true)), "{list:?}");
        assert_eq!(std::fs::read_to_string(target.join("sidecar.txt")).unwrap(), "old sidecar");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        assert!(!target.join("new.txt").exists(), "the preview wrote a file");
        let (_, _, gone) = super::export(&target, &["sidecar.txt"], true, |out| {
            std::fs::remove_file(out.join("sidecar.txt")).unwrap();
            std::fs::write(out.join("new.txt"), "new").unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(gone, vec!["sidecar.txt".to_string()]);
        assert_eq!(std::fs::read_to_string(target.join("sidecar.txt")).unwrap(), "old sidecar", "the preview removed the sidecar");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        assert!(!target.join("new.txt").exists(), "the preview wrote a file");
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_replace_puts_kept_files_back_with_their_exact_bytes() {
        let root = scratch("rollback-kept");
        let target = root.join("out");
        std::fs::create_dir_all(target.join("zblocker.txt")).unwrap();
        std::fs::write(target.join("sidecar.txt"), "original sidecar").unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        let e = super::export(&target, &["sidecar.txt"], false, |out| {
            std::fs::write(out.join("sidecar.txt"), "updated sidecar").unwrap();
            std::fs::write(out.join("zblocker.txt"), "cannot replace a folder").unwrap();
            Ok(())
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("zblocker.txt"), "{e}");
        assert_eq!(std::fs::read_to_string(target.join("sidecar.txt")).unwrap(), "original sidecar");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        assert!(target.join("zblocker.txt").is_dir());
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_kept_target_that_is_not_a_file_is_refused_before_the_writer_runs() {
        let root = scratch("kept-folder");
        let target = root.join("out");
        std::fs::create_dir_all(target.join("sidecar.txt")).unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        let e = super::export(&target, &["sidecar.txt"], false, |_| -> std::result::Result<(), String> {
            panic!("the writer ran after refusing a kept folder");
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("sidecar.txt") && e.contains("is not a file") && e.contains("nothing was written"), "{e}");
        assert!(target.join("sidecar.txt").is_dir());
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_kept_file_changed_after_staging_refuses_and_clears_the_staged_copies() {
        let root = scratch("kept-after-staging");
        let target = root.join("out");
        let temp = root.join("temp");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::write(target.join("sidecar.txt"), "edited elsewhere").unwrap();
        std::fs::write(temp.join("sidecar.txt"), "updated sidecar").unwrap();
        std::fs::write(temp.join("new.txt"), "new").unwrap();
        let kept = vec![super::Kept { name: "sidecar.txt".to_string(), at: target.join("sidecar.txt"), bytes: Some(b"old sidecar".to_vec()) }];
        let written = vec![("sidecar.txt".to_string(), PathBuf::from("sidecar.txt"), 15u64), ("new.txt".to_string(), PathBuf::from("new.txt"), 3u64)];
        let e = super::install(&target, &temp, &written, &[], &kept).unwrap_err().to_string();
        assert!(e.contains("nothing was written") && e.contains("sidecar.txt") && e.contains("was changed") && e.contains("run the export again"), "{e}");
        assert_eq!(std::fs::read_to_string(target.join("sidecar.txt")).unwrap(), "edited elsewhere");
        assert!(!target.join("new.txt").exists());
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["sidecar.txt".to_string()], "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_edit_to_the_next_target_after_the_group_check_survives_install() {
        let root = scratch("changed-before-swap");
        let name = "sidecar.txt";
        for (case, existed, remove) in [("replace", true, false), ("delete", true, true), ("create", false, false)] {
            let target = root.join(case);
            let temp = root.join("temp");
            std::fs::create_dir_all(&target).unwrap();
            std::fs::create_dir_all(&temp).unwrap();
            let at = target.join(name);
            if existed {
                std::fs::write(&at, "old").unwrap();
            }
            std::fs::write(temp.join(name), "ours").unwrap();
            std::fs::write(temp.join("first.txt"), "first").unwrap();
            let kept = [super::Kept { name: name.into(), at: at.clone(), bytes: existed.then(|| b"old".to_vec()) }];
            let mut written = vec![("first.txt".into(), PathBuf::from("first.txt"), 5)];
            let mut gone = vec![];
            if remove {
                gone.push(name.into());
            } else {
                written.push((name.into(), PathBuf::from(name), 4));
            }
            let result = super::install_after(&target, &temp, &written, &gone, &kept, || {
                std::fs::write(&at, "external").unwrap();
            });
            assert!(result.is_err(), "{case} should have refused a concurrent edit");
            assert_eq!(std::fs::read(&at).unwrap(), b"external", "{case}");
            assert_eq!(std::fs::read_dir(&target).unwrap().count(), 1, "{case} left a partial export");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_late_failure_leaves_an_untouched_kept_file_changed_by_another_writer() {
        let root = scratch("rollback-untouched-kept");
        let target = root.join("out");
        let temp = root.join("temp");
        std::fs::create_dir_all(target.join("zblocker.txt")).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::write(target.join("sidecar.txt"), "original sidecar").unwrap();
        std::fs::write(target.join("notes.txt"), "keep me").unwrap();
        std::fs::write(temp.join("sidecar.txt"), "updated sidecar").unwrap();
        std::fs::write(temp.join("zblocker.txt"), "cannot replace a folder").unwrap();
        let kept = vec![
            super::Kept { name: "sidecar.txt".to_string(), at: target.join("sidecar.txt"), bytes: Some(b"original sidecar".to_vec()) },
            super::Kept { name: "notes.txt".to_string(), at: target.join("notes.txt"), bytes: Some(b"keep me".to_vec()) },
        ];
        let written = vec![("sidecar.txt".to_string(), PathBuf::from("sidecar.txt"), 15u64), ("zblocker.txt".to_string(), PathBuf::from("zblocker.txt"), 24u64)];
        let e = super::install_after(&target, &temp, &written, &[], &kept, || {
            std::fs::write(target.join("notes.txt"), "changed elsewhere").unwrap();
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("zblocker.txt"), "{e}");
        assert_eq!(std::fs::read_to_string(target.join("sidecar.txt")).unwrap(), "original sidecar");
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "changed elsewhere", "rollback put an untouched kept file back over a writer's change");
        assert!(target.join("zblocker.txt").is_dir());
        let names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_export_moves_old_files_it_no_longer_writes_to_the_trash() {
        use coppercraft_model::geom::{mm, pt};
        use coppercraft_model::pcb::{Edge, Item, Kind, Layer, Via};
        let root = scratch("stale");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("notes.drl"), "my notes").unwrap();
        std::fs::write(target.join("B-L2-L3.drl.txt"), "keep").unwrap();
        let mut s = crate::session();
        s.trash = to_folder;
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"layers": 4})).unwrap();
        let id = s.project.new_id();
        let b = &mut s.project.boards[0];
        let c = [pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(20.0)), pt(0, mm(20.0))];
        b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let via = Via { at: pt(mm(8.0), mm(3.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(1), to: Layer::Copper(2), mask: Default::default() };
        b.items.push(Item { id, origin: None, net: None, kind: Kind::Via(via) }.into());
        let first = s.run("export.gerbers", json!({"dir": target})).unwrap();
        assert!(target.join("B-L2-L3.drl").is_file());
        // Another board's files, whose name starts the same.
        std::fs::copy(target.join("B-L2-L3.drl"), target.join("B-2-L2-L3.drl")).unwrap();
        std::fs::copy(target.join("B-In1_Cu.gbr"), target.join("B-2-In1_Cu.gbr")).unwrap();
        assert_eq!(first["removed"], json!([]));
        s.project.boards[0].items.retain(|i| !matches!(i.kind, Kind::Via(_)));
        let preview = s.run("export.gerbers", json!({"dir": target, "preview": true})).unwrap();
        assert_eq!(preview["removed"], json!(["B-L2-L3.drl"]));
        assert!(target.join("B-L2-L3.drl").is_file(), "the preview moved a file");
        let second = s.run("export.gerbers", json!({"dir": target})).unwrap();
        assert_eq!(second["removed"], json!(["B-L2-L3.drl"]));
        assert!(!target.join("B-L2-L3.drl").exists());
        assert!(target.join("trash/B-L2-L3.drl").is_file());
        assert!(target.join("B-2-L2-L3.drl").is_file() && target.join("B-2-In1_Cu.gbr").is_file(), "another board's files went");
        assert_eq!(std::fs::read_to_string(target.join("notes.drl")).unwrap(), "my notes");
        assert_eq!(std::fs::read_to_string(target.join("B-L2-L3.drl.txt")).unwrap(), "keep");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stale_file_the_trash_refuses_stays_and_is_named() {
        let root = scratch("stale-refused");
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        let old = target.join("B-L2-L3.drl");
        std::fs::write(&old, "M48\n; DRILL file {CopperCraft}\n").unwrap();
        let mut s = crate::session();
        s.trash = |_| Err("there is no Trash on this disk".into());
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        let r = s.run("export.gerbers", json!({"dir": target})).unwrap();
        assert_eq!(r["removed"], json!([]));
        assert!(old.is_file());
        assert!(r["warnings"].to_string().contains("B-L2-L3.drl"), "{r}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
