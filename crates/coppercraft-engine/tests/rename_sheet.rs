//! Renaming a sheet renames its file at the next save, keeping shared or changed files.

use crate::temp_project::{open, run, temp};
use coppercraft_engine::Session;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn saved(dir: &Path) -> (Session, PathBuf) {
    let file = dir.join("P.ccprj");
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Power"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["2000mil", "1000mil"]]}));
    run(&mut s, "project.save", json!({"path": &file}));
    (s, file)
}

fn sheets_in(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".ccsch")).collect();
    all.sort();
    all
}

#[test]
fn renaming_a_sheet_renames_its_file_at_the_next_save() {
    let dir = temp("rename");
    let (mut s, file) = saved(&dir);
    run(&mut s, "sch.sheet.set", json!({"sheet": 0, "name": "Supply"}));
    assert!(dir.join("Power.ccsch").is_file(), "the file stays until the save");
    let r = run(&mut s, "project.save", json!({}));
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(sheets_in(&dir), ["Main.ccsch", "Supply.ccsch"]);
    let back = open(&file);
    assert_eq!((back.project.sheets[0].name.as_str(), back.project.sheets[0].items.len()), ("Supply", 1));
}

#[test]
fn a_renamed_sheet_leaves_a_file_another_project_shares() {
    let dir = temp("rename-shared");
    let (_s, file) = saved(&dir);
    let other = dir.join("Q.ccprj");
    std::fs::copy(&file, &other).unwrap();
    let old = std::fs::read(dir.join("Power.ccsch")).unwrap();
    let mut s = open(&file);
    run(&mut s, "sch.sheet.set", json!({"sheet": 0, "name": "Supply"}));
    let r = run(&mut s, "project.save", json!({}));
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(std::fs::read(dir.join("Power.ccsch")).unwrap(), old, "the shared file is neither renamed nor deleted");
    assert!(dir.join("Supply.ccsch").is_file());
    assert_eq!(open(&other).project.sheets[0].name, "Power");
    assert_eq!(open(&file).project.sheets[0].name, "Supply");
}

#[test]
fn a_renamed_sheet_keeps_an_old_file_changed_on_disk() {
    let dir = temp("rename-changed");
    let (_s, file) = saved(&dir);
    let mut s = open(&file);
    let old = dir.join("Power.ccsch");
    let mut changed = std::fs::read(&old).unwrap();
    changed.extend_from_slice(b"\n");
    std::fs::write(&old, &changed).unwrap();
    run(&mut s, "sch.sheet.set", json!({"sheet": 0, "name": "Supply"}));
    let e = s.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("Power.ccsch changed on disk"), "{e}");
    assert_eq!(std::fs::read(&old).unwrap(), changed);
    assert!(!dir.join("Supply.ccsch").exists());
    let r = run(&mut s, "project.save", json!({"overwrite": true}));
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(std::fs::read(&old).unwrap(), changed, "the changed old file is not deleted");
    assert!(dir.join("Supply.ccsch").is_file());
    assert_eq!(open(&file).project.sheets[0].name, "Supply");
}

#[test]
fn a_renamed_sheet_keeps_a_changed_file_after_recovery() {
    let dir = temp("rename-recovered");
    let (mut s, file) = saved(&dir);
    run(&mut s, "sch.place.text", json!({"sheet": 1, "at": [0, 0], "text": "Unsaved"}));
    coppercraft_engine::autosave::write(&s).unwrap();
    coppercraft_engine::autosave::let_go(&s);
    let mut back = open(&file);
    run(&mut back, "project.recover", json!({}));
    let old = dir.join("Power.ccsch");
    let mut changed = std::fs::read(&old).unwrap();
    changed.extend_from_slice(b"\n");
    std::fs::write(&old, &changed).unwrap();
    run(&mut back, "sch.sheet.set", json!({"sheet": 0, "name": "Supply"}));
    let e = back.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("Power.ccsch changed on disk"), "{e}");
    let r = run(&mut back, "project.save", json!({"overwrite": true}));
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(std::fs::read(&old).unwrap(), changed, "the changed old file is not deleted");
    assert_eq!(sheets_in(&dir), ["Main.ccsch", "Power.ccsch", "Supply.ccsch"]);
    assert_eq!(open(&file).project.sheets[0].name, "Supply");
}

#[test]
fn a_rename_interrupted_before_the_old_file_goes_opens_with_one_sheet() {
    let dir = temp("rename-crash");
    let (mut s, file) = saved(&dir);
    let (old_list, old_sheet) = (std::fs::read(&file).unwrap(), std::fs::read(dir.join("Power.ccsch")).unwrap());
    run(&mut s, "sch.sheet.set", json!({"sheet": 0, "name": "Supply"}));
    run(&mut s, "project.save", json!({}));
    // A crash after the new file was written and listed, before the old file was removed.
    std::fs::write(dir.join("Power.ccsch"), &old_sheet).unwrap();
    let mut back = open(&file);
    let names = |s: &Session| s.project.sheets.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&back), ["Supply", "Main"], "one sheet, not two");
    assert_eq!(back.project.sheets[0].items.len(), 1);
    run(&mut back, "project.save", json!({}));
    assert_eq!(names(&open(&file)), ["Supply", "Main"], "no stray sheet in the project");
    // A crash after the new file was written, before the .ccprj listed it.
    std::fs::write(&file, &old_list).unwrap();
    let back = open(&file);
    assert_eq!(names(&back), ["Power", "Main"]);
    assert_eq!(back.project.sheets[0].items.len(), 1);
}

#[test]
fn git_sees_the_sheet_rename() {
    if Command::new("git").arg("--version").output().is_err() {
        coppercraft_skips::skip("git_sees_the_sheet_rename", "git");
        return;
    }
    let dir = temp("rename-git");
    let (mut s, _file) = saved(&dir);
    run(&mut s, "vcs.commit", json!({"message": "before"}));
    run(&mut s, "sch.sheet.set", json!({"sheet": 0, "name": "Supply"}));
    run(&mut s, "project.save", json!({}));
    run(&mut s, "vcs.commit", json!({"message": "rename"}));
    let out = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).current_dir(&*dir).args(["diff", "--name-status", "-M", "HEAD~1", "HEAD"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stdout);
    let line = said.lines().find(|l| l.contains("Power.ccsch")).unwrap_or("");
    assert!(line.starts_with('R') && line.contains("Supply.ccsch"), "git did not see a rename: {said}");
}
