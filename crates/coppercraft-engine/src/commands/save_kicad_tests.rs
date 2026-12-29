//! `project.save_kicad` on a small project of our own.

use super::*;
use coppercraft_model::pcb::Kind;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../../../coppercraft-kicad/tests/common/small.rs"]
mod small;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A folder that goes with the test.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The small project in a new folder: the folder, its .kicad_pro and a place for backups.
fn bench() -> (Dir, PathBuf, PathBuf) {
    let dir = Dir(std::env::temp_dir().join(format!("cc-save-kicad-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))));
    let _ = std::fs::remove_dir_all(&dir.0);
    let from = small::project(&dir.0);
    let store = dir.0.join("store");
    (dir, from, store)
}

fn session(store: &Path) -> Session {
    let mut s = crate::session();
    s.altium_originals = Some(store.to_path_buf());
    s
}

fn import(from: &Path, store: &Path) -> (Session, Value) {
    let mut s = session(store);
    let r = s.run("project.import_kicad", json!({"path": from})).unwrap();
    (s, r)
}

fn save_kicad(s: &mut Session) -> Result<Value> {
    s.run("project.save_kicad", json!({}))
}

/// Every file under the project's folder, by name.
fn files(from: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(at).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&path).unwrap());
            }
        }
    }
    let root = from.parent().unwrap();
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// Where the board's free text is.
fn text(s: &Session) -> (u64, coppercraft_model::geom::Point, String) {
    s.project.boards[0].items.iter().find_map(|i| match &i.kind {
        Kind::Text(t) => Some((i.id.0, t.at, t.text.clone())),
        _ => None,
    }).unwrap()
}

/// Move the board's free text 1 mm to the right.
fn edit(s: &mut Session) {
    let (id, at, _) = text(s);
    s.run("pcb.text.set", json!({"items": [{"in": "board", "board": 0, "id": id}], "x": at.x + 1_000_000})).unwrap();
}

fn rewrite(path: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains(from), "{from}");
    std::fs::write(path, text.replace(from, to)).unwrap();
}

#[test]
fn edits_made_here_in_kicad_and_here_again_are_all_kept() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    let start = text(&s).1;
    edit(&mut s);
    let before = files(&from);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["unwritten"]), (&json!(["small.kicad_pcb"]), &json!([])), "{r}");
    let backup = PathBuf::from(r["backup"].as_str().unwrap());
    assert!(backup.starts_with(store.join(KICAD_BACKUPS)), "{r}");
    assert_eq!(std::fs::read(backup.join("small.kicad_pcb")).unwrap(), before["small.kicad_pcb"]);
    let once = files(&from);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["backup"]), (&json!([]), &Value::Null), "a second save writes nothing: {r}");
    assert_eq!(files(&from), once);

    let board = from.with_extension("kicad_pcb");
    rewrite(&board, "Rev  1", "Rev  2");
    edit(&mut s);
    let theirs = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("small.kicad_pcb") && e.contains("import the project again") && e.contains("export.kicad"), "{e}");
    assert_eq!(files(&from), theirs);

    let (mut s, _) = import(&from, &store);
    assert_eq!((text(&s).1.x, text(&s).2), (start.x + 1_000_000, "Rev  2".to_string()));
    edit(&mut s);
    s.run("pcb.impedance.profile", json!({"name": "50R", "target": 50})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb", "small.ccset"]), "{r}");

    let (s, _) = import(&from, &store);
    assert_eq!((text(&s).1.x, text(&s).2), (start.x + 2_000_000, "Rev  2".to_string()));
    assert_eq!(s.project.boards[0].impedance.len(), 1, "the settings file is read on import");
}

#[test]
fn save_does_not_touch_the_kicad_files_and_a_reopened_project_can() {
    let (dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    let before = files(&from);
    let ours = from.with_extension("ccprj");
    s.run("project.save", json!({"path": ours})).unwrap();
    let mut after = files(&from);
    after.retain(|name, _| before.contains_key(name));
    assert_eq!(after, before);

    let mut s = session(&store);
    s.run("project.open", json!({"path": ours})).unwrap();
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.kicad_pcb"]));
    assert!(!s.dirty, "the project is saved with what the files now hold");
    let mut s = session(&store);
    s.run("project.open", json!({"path": ours})).unwrap();
    edit(&mut s);
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.kicad_pcb"]));

    // Saved elsewhere, the project keeps no path to the KiCad files.
    let away = dir.0.join("away").join("copy.ccprj");
    s.run("project.save", json!({"path": away})).unwrap();
    let mut s = session(&store);
    s.run("project.open", json!({"path": away})).unwrap();
    edit(&mut s);
    let held = files(&from);
    if s.project.kicad.as_ref().unwrap().elsewhere {
        let e = save_kicad(&mut s).unwrap_err().to_string();
        assert!(e.contains("`source`"), "{e}");
        assert_eq!(files(&from), held);
    }
    let r = s.run("project.save_kicad", json!({"source": from})).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb"]), "{r}");
}

#[test]
fn what_cannot_be_written_or_backed_up_leaves_every_file_as_it_was() {
    let (dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    let before = files(&from);

    std::fs::write(&store, "a file where the backups would go").unwrap();
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("backup"), "{e}");
    assert_eq!(files(&from), before);
    std::fs::remove_file(&store).unwrap();

    let board = from.with_extension("kicad_pcb");
    let mode = std::fs::metadata(&board).unwrap().permissions();
    let mut locked = mode.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&board, locked).unwrap();
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("read-only"), "{e}");
    assert_eq!(files(&from), before);
    std::fs::set_permissions(&board, mode).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let root = from.parent().unwrap();
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Root writes all the same.
        if std::fs::write(root.join("probe"), "").is_err() {
            let e = save_kicad(&mut s).unwrap_err().to_string();
            assert!(e.contains("cannot write small.kicad_pcb"), "{e}");
            assert_eq!(files(&from), before);
        }
        let _ = std::fs::remove_file(root.join("probe"));
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(dir.0.is_dir());
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.kicad_pcb"]));
}

#[test]
fn the_settings_file_keeps_what_it_does_not_know_and_stops_when_changed() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.run("pcb.impedance.profile", json!({"name": "50R", "target": 50})).unwrap();
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.ccset"]));
    let set = from.with_extension("ccset");
    let mine = std::fs::read_to_string(&set).unwrap();

    let mut s2 = import(&from, &store).0;
    std::fs::write(&set, format!("{mine}\n")).unwrap();
    s2.run("pcb.impedance.profile", json!({"name": "90R", "target": 90})).unwrap();
    let held = files(&from);
    let e = save_kicad(&mut s2).unwrap_err().to_string();
    assert!(e.contains("small.ccset") && e.contains("nothing was written"), "{e}");
    assert_eq!(files(&from), held);

    rewrite(&set, "small.kicad_pcb", "gone.kicad_pcb");
    let (s, r) = import(&from, &store);
    assert!(s.project.boards[0].impedance.is_empty());
    let warned = r["warnings"].to_string();
    assert!(warned.contains("matches nothing"), "{r}");
}

#[test]
fn saving_into_the_kicad_files_clears_unsaved_changes() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.dirty = true;
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!([]));
    assert!(!s.dirty, "nothing to write: the KiCad files already hold the design");
    edit(&mut s);
    assert!(s.dirty);
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.kicad_pcb"]));
    assert!(!s.dirty, "the KiCad files now hold the design");
}

#[test]
fn what_kicad_cannot_hold_leaves_unsaved_changes() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.run("sch.sheet.set", json!({"sheet": 0, "size": "A3"})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert!(!r["unwritten"].as_array().unwrap().is_empty(), "{r}");
    assert!(s.dirty, "some of the work is not in the files");
}

#[test]
fn a_design_that_did_not_come_from_kicad_is_refused() {
    let mut s = crate::session();
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("export.kicad"), "{e}");
}

#[test]
fn unwritten_objects_are_named_by_kind() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    let one = &r["unwritten"][0];
    let kind = one["kind"].as_str().unwrap_or_else(|| panic!("{r}"));
    assert!(kind.contains("board"), "{r}");
    let g = &r["unwritten_by_kind"][0];
    assert_eq!((g["kind"].as_str(), g["count"].as_u64()), (Some(kind), Some(1)), "{r}");
    assert_eq!(g["files"], json!(["small.kicad_pcb"]), "{r}");
    assert!(g["examples"].as_array().is_some_and(|a| !a.is_empty()), "{r}");
}
