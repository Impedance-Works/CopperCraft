//! Write export files into a temporary folder first, so they can be listed before they replace
//! anything in the target folder.

use crate::{Error, Result};
use serde_json::{Value, json};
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

/// Run `write` into a temporary folder, list the files it made and copy them into `target` unless
/// `preview` is set. Files named in `keep` are copied from `target` first, so a writer can add to
/// them. `write` returns the writer's own result.
pub(super) fn export<T>(target: &Path, keep: &[&str], preview: bool, write: impl FnOnce(&Path) -> std::result::Result<T, String>) -> Result<(T, Vec<Value>)> {
    if target.exists() && !target.is_dir() {
        return Err(Error::Refused(format!("{} is a file, not a folder", target.display())));
    }
    let temp = make_temp(target)?;
    for name in keep {
        let from = target.join(name);
        if from.is_file() {
            std::fs::copy(&from, temp.0.join(name)).map_err(|e| Error::Refused(format!("could not read {}: {e}", from.display())))?;
        }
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
    if !preview {
        std::fs::create_dir_all(target).map_err(|e| Error::Refused(format!("could not make {}: {e}", target.display())))?;
        check_writable(target)?;
        for (name, rel, _) in &written {
            let to = target.join(rel);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::Refused(format!("could not make {}: {e}", parent.display())))?;
            }
            std::fs::copy(temp.0.join(rel), &to).map_err(|e| Error::Refused(format!("could not write {name} into {}: {e}", target.display())))?;
        }
    }
    Ok((made, list))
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
        let (_, list) = super::export(&preview_target, &[], true, |out| {
            temp = Some(out.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert!(list.is_empty());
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
}
