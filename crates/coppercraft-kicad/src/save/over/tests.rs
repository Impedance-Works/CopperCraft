#[path = "../../../tests/common/small.rs"]
mod small;

use super::*;
use crate::project::import_project;
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Kind, Layer};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_NEXT: AtomicUsize = AtomicUsize::new(0);

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The small project in a new folder, imported.
fn bench(tag: &str) -> (Dir, PathBuf, Project, Fingerprints) {
    let dir = Dir(std::env::temp_dir().join(format!("cc-kicad-over-test-{tag}-{}-{}", std::process::id(), TEST_NEXT.fetch_add(1, Ordering::Relaxed))));
    let _ = std::fs::remove_dir_all(&dir.0);
    let from = small::project(&dir.0);
    let imported = import_project(&from).unwrap();
    (dir, from, imported.project, imported.read)
}

/// Every file and folder under `dir`, by its path from `dir`.
fn all(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(at) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(rel) = path.strip_prefix(root) else { continue };
            let name = rel.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                out.insert(format!("{name}/"), Vec::new());
                walk(root, &path, out);
            } else if let Ok(bytes) = std::fs::read(&path) {
                out.insert(name, bytes);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn move_text(p: &mut Project) {
    let mut moved = 0;
    for item in &mut p.boards[0].items {
        if let Kind::Text(t) = &mut item.kind {
            t.at = t.at + pt(1_000_000, 0);
            moved += 1;
        }
    }
    assert!(moved > 0, "the small board has text to edit");
}

/// Put a copper line drawn in a part on a net, which KiCad's footprints have no place for.
fn net_a_part_line(p: &mut Project) {
    let gnd = p.boards[0].net("GND").expect("the small board has GND");
    let line = p.boards[0].components.iter_mut().flat_map(|c| c.footprint.items.iter_mut()).find(|i| matches!(&i.kind, Kind::Track { .. })).expect("a line drawn in a part");
    line.net = Some(gnd);
    if let Kind::Track { layer, .. } = &mut line.kind {
        *layer = Layer::Copper(0);
    }
}

fn last_temp() -> PathBuf {
    LAST_TEMP.with(|t| t.borrow().clone()).unwrap_or_default()
}

#[test]
fn an_unedited_project_writes_nothing_and_makes_no_backup() {
    let (dir, from, project, read) = bench("same");
    let root = from.parent().unwrap().to_path_buf();
    let before = all(&root);
    let store = dir.0.join("store");
    let r = save_over(&project, &from, &read, &store, &[]).unwrap();
    assert!(r.saved.changed.is_empty() && r.files.is_empty(), "{:?} {:?}", r.saved.changed, r.files);
    assert!(r.backup.as_os_str().is_empty());
    assert!(!store.exists(), "no backup folder is made");
    assert_eq!(all(&root), before);
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn an_edit_changes_only_its_file_and_the_backup_holds_the_old_bytes() {
    let (dir, from, mut project, read) = bench("edit");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let before = all(&root);
    let store = dir.0.join("store");
    let r = save_over(&project, &from, &read, &store, &[]).unwrap();
    assert_eq!(r.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(r.files, [root.join("small.kicad_pcb")]);
    let after = all(&root);
    for (name, old) in &before {
        if name == "small.kicad_pcb" {
            assert_ne!(after.get(name), Some(old), "the edited board changed");
        } else {
            assert_eq!(after.get(name), Some(old), "{name} stays as it was");
        }
    }
    assert!(r.backup.starts_with(store.as_path()), "{:?}", r.backup);
    assert_eq!(all(&r.backup), BTreeMap::from([("small.kicad_pcb".to_string(), before.get("small.kicad_pcb").unwrap().clone())]));
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_source_changed_on_disk_stops_it() {
    let (dir, from, mut project, read) = bench("changed");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let sheet = from.with_extension("kicad_sch");
    let text = std::fs::read_to_string(&sheet).unwrap().replace("note", "changed");
    std::fs::write(&sheet, text).unwrap();
    let on_disk = all(&root);
    let store = dir.0.join("store");
    let e = save_over(&project, &from, &read, &store, &[]).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_sch"), "{e}");
    assert_eq!(all(&root), on_disk, "the originals stay as they are on disk");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

/// Makes `f` happen while the next save is between checking the originals and writing.
fn during_save(f: impl FnOnce() + 'static) {
    DURING.with(|d| *d.borrow_mut() = Some(Box::new(f)));
}

#[test]
fn a_net_change_that_cannot_be_written_refuses_the_save_without_a_backup() {
    let (dir, from, mut project, read) = bench("net-change");
    net_a_part_line(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let before = all(&root);
    let store = dir.0.join("store");
    let e = save_over(&project, &from, &read, &store, &[]).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("the nets in the KiCad files would not be the nets here"), "{e}");
    assert!(e.contains("GND") && e.contains("no net"), "{e}");
    assert_eq!(all(&root), before, "the source bytes are unchanged");
    assert!(!store.exists(), "no backup folder is made when the net refusal happens first");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_file_that_appears_while_saving_is_not_replaced() {
    let (dir, from, project, read) = bench("appears");
    let root = from.parent().unwrap().to_path_buf();
    let appeared = root.join("new.ccset");
    let path = appeared.clone();
    during_save(move || std::fs::write(&path, "theirs").unwrap());
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [("new.ccset".to_string(), Some(b"mine".to_vec()))];
    let e = save_over(&project, &from, &read, &store, &also).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("new.ccset"), "{e}");
    let mut after = all(&root);
    assert_eq!(after.remove("new.ccset"), Some(b"theirs".to_vec()));
    assert_eq!(after, before, "nothing else was written");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

fn sidecar_setting(what: &str, value: u8) -> Vec<u8> {
    format!("{{\"format\":\"ccset 1\"}}\n{{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"{what}\",\"value\":{value}}}\n").into_bytes()
}

#[test]
fn a_sidecar_changed_since_it_was_read_is_not_overwritten() {
    let (dir, from, mut project, read) = bench("sidecar-changed");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let set = root.join("small.ccset");
    let old = sidecar_setting("mine", 1);
    let newer = sidecar_setting("theirs", 2);
    std::fs::write(&set, &old).unwrap();
    let was = fingerprint(&old);
    std::fs::write(&set, &newer).unwrap();
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [("small.ccset".to_string(), Some(sidecar_setting("mine", 3)))];
    let e = save_over_with_sidecar(&project, &from, &read, &store, &also, Some(("small.ccset", Some(was.as_str())))).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("was changed"), "{e}");
    assert_eq!(all(&root), before, "the newer sidecar and every other file stay as they are");
    assert!(!store.exists(), "no backup is made before the refusal");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_sidecar_added_since_it_was_read_is_not_overwritten() {
    let (dir, from, mut project, read) = bench("sidecar-added");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let set = root.join("small.ccset");
    std::fs::write(&set, sidecar_setting("theirs", 2)).unwrap();
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [("small.ccset".to_string(), Some(sidecar_setting("mine", 3)))];
    let e = save_over_with_sidecar(&project, &from, &read, &store, &also, Some(("small.ccset", None))).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("was added"), "{e}");
    assert_eq!(all(&root), before, "the added sidecar and every other file stay as they are");
    assert!(!store.exists(), "no backup is made before the refusal");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_sidecar_deleted_since_it_was_read_is_not_recreated() {
    let (dir, from, mut project, read) = bench("sidecar-deleted");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let set = root.join("small.ccset");
    let old = sidecar_setting("mine", 1);
    std::fs::write(&set, &old).unwrap();
    let was = fingerprint(&old);
    std::fs::remove_file(&set).unwrap();
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [("small.ccset".to_string(), Some(sidecar_setting("mine", 3)))];
    let e = save_over_with_sidecar(&project, &from, &read, &store, &also, Some(("small.ccset", Some(was.as_str())))).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("was deleted"), "{e}");
    assert_eq!(all(&root), before, "the deleted sidecar stays deleted and every other file is unchanged");
    assert!(!store.exists(), "no backup is made before the refusal");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_sidecar_that_changes_while_saving_is_not_replaced() {
    let (dir, from, mut project, read) = bench("sidecar-during");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let set = root.join("small.ccset");
    let old = sidecar_setting("mine", 1);
    let newer = sidecar_setting("theirs", 2);
    std::fs::write(&set, &old).unwrap();
    let was = fingerprint(&old);
    let path = set.clone();
    let theirs = newer.clone();
    during_save(move || std::fs::write(&path, &theirs).unwrap());
    let before = all(&root);
    let mut expected = before.clone();
    expected.remove("small.ccset");
    let store = dir.0.join("store");
    let also = [("small.ccset".to_string(), Some(sidecar_setting("mine", 3)))];
    let e = save_over_with_sidecar(&project, &from, &read, &store, &also, Some(("small.ccset", Some(was.as_str())))).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("was changed"), "{e}");
    let mut after = all(&root);
    assert_eq!(after.remove("small.ccset"), Some(newer), "the change made during the save stays");
    assert_eq!(after, expected, "the project edit is not written and nothing else changed");
    let backup = std::fs::read_dir(&store).unwrap().flatten().next().unwrap().path();
    assert!(e.contains(&backup.display().to_string()), "the refusal names the backup it left: {e}");
    assert_eq!(std::fs::read(backup.join("small.ccset")).unwrap(), old, "the backup holds the old sidecar");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_source_that_changes_while_saving_is_not_replaced() {
    let (dir, from, mut project, read) = bench("changes");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let board = from.with_extension("kicad_pcb");
    let path = board.clone();
    during_save(move || {
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{text}\n")).unwrap();
    });
    let before = all(&root);
    let store = dir.0.join("store");
    let e = save_over(&project, &from, &read, &store, &[]).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_pcb"), "{e}");
    let mut theirs = before.clone();
    theirs.get_mut("small.kicad_pcb").unwrap().push(b'\n');
    assert_eq!(all(&root), theirs, "the change made during the save stays");
    let backup = std::fs::read_dir(&store).unwrap().flatten().next().unwrap().path();
    assert_eq!(std::fs::read(backup.join("small.kicad_pcb")).unwrap().as_slice(), before["small.kicad_pcb"].as_slice());
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_source_changed_before_the_save_keeps_an_older_backup_and_makes_no_new_one() {
    let (dir, from, mut project, read) = bench("older-import");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let store = dir.0.join("store");
    let older = store.join("older-backup");
    std::fs::create_dir_all(&older).unwrap();
    let sentinel = b"older backup".to_vec();
    std::fs::write(older.join("small.kicad_pcb"), &sentinel).unwrap();
    let board = from.with_extension("kicad_pcb");
    let text = std::fs::read_to_string(&board).unwrap();
    std::fs::write(&board, format!("{text}\n")).unwrap();
    let on_disk = all(&root);
    let e = save_over(&project, &from, &read, &store, &[]).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_pcb"), "{e}");
    assert!(!e.contains(&older.display().to_string()), "the older backup is not named as this save's: {e}");
    assert_eq!(all(&root), on_disk, "the changed source is left as it is");
    let backups: Vec<PathBuf> = std::fs::read_dir(&store).unwrap().flatten().map(|entry| entry.path()).collect();
    assert_eq!(backups, vec![older.clone()], "no new backup is made for a refusal before backup");
    assert_eq!(std::fs::read(older.join("small.kicad_pcb")).unwrap(), sentinel, "the older backup is not overwritten");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_refusal_after_the_backup_keeps_it_named_beside_the_older_one() {
    let (dir, from, mut project, read) = bench("older-backup");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let board = from.with_extension("kicad_pcb");
    let before = all(&root);
    let store = dir.0.join("store");
    let older = store.join("older-backup");
    std::fs::create_dir_all(&older).unwrap();
    let sentinel = b"older backup".to_vec();
    std::fs::write(older.join("small.kicad_pcb"), &sentinel).unwrap();
    let path = board.clone();
    during_save(move || {
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{text}\n")).unwrap();
    });
    let e = save_over(&project, &from, &read, &store, &[]).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_pcb"), "{e}");
    let mut theirs = before.clone();
    theirs.get_mut("small.kicad_pcb").unwrap().push(b'\n');
    assert_eq!(all(&root), theirs, "the change made while saving stays and no other source file changed");
    let backups: Vec<PathBuf> = std::fs::read_dir(&store).unwrap().flatten().map(|entry| entry.path()).filter(|path| path != &older).collect();
    assert_eq!(backups.len(), 1, "one new backup holds the files about to be replaced: {backups:?}");
    let backup = &backups[0];
    assert!(e.contains(&backup.display().to_string()), "the refusal names the backup it left: {e}");
    assert_eq!(std::fs::read(backup.join("small.kicad_pcb")).unwrap().as_slice(), before["small.kicad_pcb"].as_slice(), "the new backup holds the bytes from before the change");
    assert_eq!(std::fs::read(older.join("small.kicad_pcb")).unwrap(), sentinel, "the older backup is not overwritten");
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_removed_sidecar_is_reported_apart_from_written_files() {
    let (dir, from, mut project, read) = bench("removed-sidecar");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let set = root.join("small.ccset");
    let old = sidecar_setting("mine", 1);
    std::fs::write(&set, &old).unwrap();
    let was = fingerprint(&old);
    let store = dir.0.join("store");
    let also = [("small.ccset".to_string(), None)];
    let r = save_over_with_sidecar(&project, &from, &read, &store, &also, Some(("small.ccset", Some(was.as_str())))).unwrap();
    assert_eq!(r.files, [root.join("small.kicad_pcb")]);
    assert_eq!(r.removed, [set.clone()]);
    assert!(!set.exists(), "the removed sidecar stayed");
    assert_eq!(std::fs::read(r.backup.join("small.ccset")).unwrap(), old, "the removed sidecar was not backed up");
}

#[test]
fn a_file_to_remove_that_changes_while_saving_is_not_removed() {
    let (dir, from, mut project, read) = bench("removed");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let notes = root.join("notes.txt");
    let path = notes.clone();
    during_save(move || std::fs::write(&path, "changed while saving").unwrap());
    let before = all(&root);
    assert!(before.contains_key("notes.txt"), "the file to remove is there before saving");
    let store = dir.0.join("store");
    let also = [("notes.txt".to_string(), None)];
    let e = save_over(&project, &from, &read, &store, &also).unwrap_err();
    assert!(e.contains("nothing was written") && e.contains("notes.txt"), "{e}");
    let mut expected = before.clone();
    expected.insert("notes.txt".to_string(), b"changed while saving".to_vec());
    let after = all(&root);
    assert_eq!(after.get("small.kicad_pcb"), before.get("small.kicad_pcb"), "the project edit is not written");
    assert_eq!(after.get("notes.txt"), expected.get("notes.txt"), "the changed file to remove stays");
    assert_eq!(after, expected, "the changed file stays and nothing else is written");
    let backup = std::fs::read_dir(&store).unwrap().flatten().next().unwrap().path();
    assert_eq!(
        all(&backup),
        BTreeMap::from([
            ("notes.txt".to_string(), before["notes.txt"].clone()),
            ("small.kicad_pcb".to_string(), before["small.kicad_pcb"].clone()),
        ]),
        "the backup holds the old bytes of both edits the save had staged",
    );
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_partial_rollback_without_originals_does_not_point_at_an_empty_backup() {
    let (dir, from, project, read) = bench("no-originals");
    let root = from.parent().unwrap().to_path_buf();
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [
        ("new".to_string(), Some(b"one".to_vec())),
        ("new/inner".to_string(), Some(b"two".to_vec())),
    ];
    let e = save_over(&project, &from, &read, &store, &also).unwrap_err();
    assert!(e.contains("The save stopped halfway") && e.contains("could not be put back"), "{e}");
    assert!(!store.exists(), "there were no originals, so no backup folder was made");
    assert!(e.contains("there is no backup") && !e.contains("The files as they were are in"), "no empty backup path is named: {e}");
    let after = all(&root);
    for (name, old) in &before {
        assert_eq!(after.get(name), Some(old), "{name} stays as it was");
    }
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_partial_rollback_with_originals_names_the_backup_that_holds_them() {
    let (dir, from, mut project, read) = bench("partial-backup");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [
        ("notes.txt".to_string(), None),
        ("new".to_string(), Some(b"one".to_vec())),
        ("new/inner".to_string(), Some(b"two".to_vec())),
    ];
    let e = save_over(&project, &from, &read, &store, &also).unwrap_err();
    assert!(e.contains("The save stopped halfway") && e.contains("could not be put back"), "{e}");
    assert!(e.contains("save again"), "the recovery instruction says what to do next: {e}");
    assert!(e.contains("The files as they were are in") && !e.contains("there is no backup") && !e.contains("old files are back as they were"), "a partial rollback names its backup and does not claim everything is back: {e}");
    let backups: Vec<PathBuf> = std::fs::read_dir(&store).unwrap().flatten().map(|entry| entry.path()).collect();
    assert_eq!(backups.len(), 1, "one backup folder was made: {backups:?}");
    let backup = &backups[0];
    assert!(backup.is_dir() && e.contains(&backup.display().to_string()), "the message names the real backup folder: {e}");
    assert_eq!(
        all(backup),
        BTreeMap::from([
            ("notes.txt".to_string(), before["notes.txt"].clone()),
            ("small.kicad_pcb".to_string(), before["small.kicad_pcb"].clone()),
        ]),
        "the backup holds the old bytes of every replaced or removed file",
    );
    let after = all(&root);
    for (name, old) in &before {
        assert_eq!(after.get(name), Some(old), "{name} stays as it was");
    }
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_partial_rollback_without_originals_does_not_point_at_an_empty_backup() {
    let (dir, from, project, read) = bench("no-originals");
    let root = from.parent().unwrap().to_path_buf();
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [
        ("new".to_string(), Some(b"one".to_vec())),
        ("new/inner".to_string(), Some(b"two".to_vec())),
    ];
    let e = save_over(&project, &from, &read, &store, &also).unwrap_err();
    assert!(e.contains("The save stopped halfway") && e.contains("could not be put back"), "{e}");
    assert!(!store.exists(), "there were no originals, so no backup folder was made");
    assert!(e.contains("there is no backup") && !e.contains("The files as they were are in"), "no empty backup path is named: {e}");
    let after = all(&root);
    for (name, old) in &before {
        assert_eq!(after.get(name), Some(old), "{name} stays as it was");
    }
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_partial_rollback_with_originals_names_the_backup_that_holds_them() {
    let (dir, from, mut project, read) = bench("partial-backup");
    move_text(&mut project);
    let root = from.parent().unwrap().to_path_buf();
    let before = all(&root);
    let store = dir.0.join("store");
    let also = [
        ("notes.txt".to_string(), None),
        ("new".to_string(), Some(b"one".to_vec())),
        ("new/inner".to_string(), Some(b"two".to_vec())),
    ];
    let e = save_over(&project, &from, &read, &store, &also).unwrap_err();
    assert!(e.contains("The save stopped halfway") && e.contains("could not be put back"), "{e}");
    assert!(e.contains("save again"), "the recovery instruction says what to do next: {e}");
    assert!(e.contains("The files as they were are in") && !e.contains("there is no backup") && !e.contains("old files are back as they were"), "a partial rollback names its backup and does not claim everything is back: {e}");
    let backups: Vec<PathBuf> = std::fs::read_dir(&store).unwrap().flatten().map(|entry| entry.path()).collect();
    assert_eq!(backups.len(), 1, "one backup folder was made: {backups:?}");
    let backup = &backups[0];
    assert!(backup.is_dir() && e.contains(&backup.display().to_string()), "the message names the real backup folder: {e}");
    assert_eq!(
        all(backup),
        BTreeMap::from([
            ("notes.txt".to_string(), before["notes.txt"].clone()),
            ("small.kicad_pcb".to_string(), before["small.kicad_pcb"].clone()),
        ]),
        "the backup holds the old bytes of every replaced or removed file",
    );
    let after = all(&root);
    for (name, old) in &before {
        assert_eq!(after.get(name), Some(old), "{name} stays as it was");
    }
    assert!(!last_temp().exists(), "the temporary folder is gone");
}

#[test]
fn a_file_that_cannot_be_written_leaves_every_file_as_it_was() {
    let (dir, from, _, _) = bench("folder");
    let root = from.parent().unwrap().to_path_buf();
    let mut s = coppercraft_engine::session();
    s.run("project.import_kicad", json!({"path": from})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["127mm", "50.8mm"], "value": "1k", "designator": "R3"})).unwrap();
    let mut project = s.project.clone();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    let new = s.project.boards[0].components.iter().find(|c| c.designator == "R3").unwrap().clone();
    project.boards[0].components.push(new);
    let read = import_project(&from).unwrap().read;
    let table = from.with_file_name("fp-lib-table");
    std::fs::remove_file(&table).unwrap();
    std::fs::create_dir(&table).unwrap();
    std::fs::write(table.join("mine.txt"), "mine").unwrap();
    let before = all(&root);
    let store = dir.0.join("store");
    let e = save_over(&project, &from, &read, &store, &[]).unwrap_err();
    assert!(e.contains("fp-lib-table") && e.contains("folder") && e.contains("old files are back"), "{e}");
    assert_eq!(all(&root), before);
    assert!(!last_temp().exists(), "the temporary folder is gone");
}
