//! `project.save_kicad` on a small project of our own.

use super::*;
use coppercraft_kicad::save::Extra;
use coppercraft_model::pcb::{Kind, Rule, RuleKind};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../../../coppercraft-kicad/tests/common/small.rs"]
mod small;
#[path = "../../../coppercraft-kicad/tests/common/page.rs"]
mod page;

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

/// A schematic with one part symbol, so that a symbol can be deleted and undone.
fn with_symbol(from: &Path) {
    let mut p = page::Page::new();
    let root = format!("/{}", p.id);
    p.part("R", (25.4, 25.4), 1, "(fields_autoplaced yes)", &[(&root, "R1", "")]);
    let pins = page::pin("passive", 0.0, "~", "1", "") + &page::pin("passive", 4.0, "~", "2", "");
    p.save(&from.with_extension("kicad_sch"), &[page::symbol("R", "", &[(1, pins)])]);
}

/// The raw KiCad text of the top-level node with `uuid`.
fn raw_node(text: &str, uuid: &str) -> String {
    let doc = coppercraft_kicad::sexpr::Doc::parse(text).unwrap();
    doc.root().lists().find(|n| n.value("uuid").as_deref() == Some(uuid)).unwrap_or_else(|| panic!("no node {uuid}")).raw().to_string()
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
fn a_file_kicad_has_open_is_refused_until_even_if_open() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    let board = from.with_extension("kicad_pcb");
    let sheet = from.with_extension("kicad_sch");
    let lock = board.with_file_name("~small.kicad_pcb.lck");
    std::fs::write(&lock, "").unwrap();
    let before = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("KiCad") && e.contains("small.kicad_pcb") && e.contains("~small.kicad_pcb.lck") && e.contains("close it") && e.contains("even_if_open: true"), "{e}");
    assert_eq!(files(&from), before, "a refused save changed files");
    assert!(!store.join(KICAD_BACKUPS).exists(), "a refused save made a backup");
    // Only the files the save would write are checked: a lock beside a file it leaves alone does not refuse it.
    std::fs::remove_file(&lock).unwrap();
    let quiet = sheet.with_file_name("~small.kicad_sch.lck");
    std::fs::write(&quiet, "").unwrap();
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.kicad_pcb"]));
    std::fs::remove_file(&quiet).unwrap();
    edit(&mut s);
    std::fs::write(&lock, "").unwrap();
    let r = s.run("project.save_kicad", json!({"even_if_open": true})).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb"]), "{r}");
}

#[test]
fn locks_do_not_stop_an_empty_save_and_bad_even_if_open_is_refused() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    let lock = from.with_extension("kicad_pcb").with_file_name("~small.kicad_pcb.lck");
    std::fs::write(&lock, "").unwrap();
    let before = files(&from);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"]), (&json!([]), &json!([])), "{r}");
    assert_eq!(files(&from), before, "an empty save with a lock changed files");
    edit(&mut s);
    let before = files(&from);
    let e = s.run("project.save_kicad", json!({"even_if_open": "yes"})).unwrap_err().to_string();
    assert!(e.contains("bad params") && e.contains("boolean"), "{e}");
    assert_eq!(files(&from), before, "bad params wrote files");
    assert!(s.dirty, "bad params cleared unsaved changes");
    let r = s.run("project.save_kicad", json!({"even_if_open": true})).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb"]), "{r}");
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
    assert!(e.contains("small.ccset") && e.contains("nothing was written") && e.contains("was changed") && e.contains("import the project again"), "{e}");
    assert_eq!(files(&from), held);

    rewrite(&set, "small.kicad_pcb", "gone.kicad_pcb");
    let (s, r) = import(&from, &store);
    assert!(s.project.boards[0].impedance.is_empty());
    let warned = r["warnings"].to_string();
    assert!(warned.contains("matches nothing"), "{r}");
}

#[test]
fn unreadable_sidecars_are_refused_clearly_and_write_nothing() {
    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    std::fs::write(&set, "{\"format\":\"ccset 1\"}\n").unwrap();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    std::fs::remove_file(&set).unwrap();
    std::fs::create_dir(&set).unwrap();
    let before = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("could not be read") && e.contains("import the project again"), "{e}");
    assert!(!e.contains("was deleted"), "an unreadable sidecar was mistaken for a deleted one: {e}");
    assert_eq!(files(&from), before, "a refused save wrote files");

    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    std::fs::create_dir(&set).unwrap();
    let before = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("could not be read") && e.contains("import the project again"), "{e}");
    assert!(!e.contains("was added"), "an unreadable sidecar was mistaken for a newly added one: {e}");
    assert_eq!(files(&from), before, "a refused save wrote files");
}

#[test]
fn deleted_and_newly_added_sidecars_are_refused_differently() {
    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    std::fs::write(&set, "{\"format\":\"ccset 1\"}\n").unwrap();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    std::fs::remove_file(&set).unwrap();
    let before = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("was deleted") && e.contains("import the project again"), "{e}");
    assert_eq!(files(&from), before, "a refused save wrote files");

    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    std::fs::write(&set, "{\"format\":\"ccset 1\"}\n").unwrap();
    let before = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("was added") && e.contains("import the project again"), "{e}");
    assert_eq!(files(&from), before, "a refused save wrote files");
}

#[test]
fn unreadable_settings_after_a_successful_save_keep_backups_and_dirty_until_restored() {
    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    let (mut s, _) = import(&from, &store);
    s.run("pcb.impedance.profile", json!({"name": "50R", "target": 50})).unwrap();
    edit(&mut s);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb", "small.ccset"]), "{r}");
    let set_bytes = std::fs::read(&set).unwrap();
    let backups = store.join(KICAD_BACKUPS);
    assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1, "the first save should leave one backup");

    edit(&mut s);
    assert!(s.dirty);
    std::fs::remove_file(&set).unwrap();
    std::fs::create_dir(&set).unwrap();
    let before = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.ccset") && e.contains("could not be read") && e.contains("import the project again"), "{e}");
    assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1, "a refused save made another backup");
    assert_eq!(files(&from), before, "a refused save changed files");
    assert!(s.dirty, "a refused save cleared unsaved changes");

    std::fs::remove_dir(&set).unwrap();
    std::fs::write(&set, set_bytes).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb"]), "{r}");
    assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 2, "the retry should make its own backup");
    assert!(!s.dirty, "the retried save did not clear unsaved changes");
}

#[test]
fn three_successive_edits_keep_settings_and_kicad_changes() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    let start = text(&s).1;
    let set = from.with_extension("ccset");
    let board = from.with_extension("kicad_pcb");

    s.run("pcb.impedance.profile", json!({"name": "50R", "target": 50})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.ccset"]), "{r}");
    assert_eq!(r["settings"], json!(["small.kicad_pcb: impedance profiles 50R"]), "{r}");
    let first = concat!(
        "{\"format\":\"ccset 1\"}\n",
        "{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"impedance\",\"value\":[{\"name\":\"50R\",\"target\":50.0}]}\n",
    );
    assert_eq!(std::fs::read_to_string(&set).unwrap(), first, "the saved .ccset should hold only the 50R profile");

    rewrite(&board, "Rev  1", "Rev  2");
    let theirs = files(&from);
    edit(&mut s);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("small.kicad_pcb") && e.contains("import the project again") && e.contains("export.kicad"), "{e}");
    assert_eq!(files(&from), theirs, "a save from the old import overwrote KiCad's edit");

    let unknown = [
        r#"{"on":"gone-uuid","file":"small.kicad_pcb","what":"mystery","value":{"a":[1,2]}}"#,
        r#"{"on":"board","file":"small.kicad_pcb","what":"board-only","value":{"keep":true}}"#,
    ];
    std::fs::write(&set, format!("{first}{}\n{}\n", unknown[0], unknown[1])).unwrap();

    let (mut s, r) = import(&from, &store);
    assert_eq!((text(&s).1.x, text(&s).2), (start.x, "Rev  2".to_string()));
    assert_eq!(s.project.boards[0].impedance.len(), 1);
    let p = &s.project.boards[0].impedance[0];
    assert_eq!((p.name.as_str(), p.target), ("50R", 50.0));
    let said = r["warnings"].to_string();
    assert!(said.contains("gone-uuid") && said.contains("matches nothing"), "{r}");
    assert!(said.contains("board-only") && said.contains("not one this version knows"), "{r}");

    edit(&mut s);
    s.run("pcb.impedance.profile", json!({"name": "90R", "target": 90})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb", "small.ccset"]), "{r}");
    assert_eq!(r["settings"], json!(["small.kicad_pcb: impedance profiles 50R, 90R"]), "{r}");
    let second = concat!(
        "{\"format\":\"ccset 1\"}\n",
        "{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"board-only\",\"value\":{\"keep\":true}}\n",
        "{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"impedance\",\"value\":[{\"name\":\"50R\",\"target\":50.0},{\"name\":\"90R\",\"target\":90.0}]}\n",
        "{\"on\":\"gone-uuid\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":{\"a\":[1,2]}}\n",
    );
    assert_eq!(std::fs::read_to_string(&set).unwrap(), second, "the save changed the .ccset entries");
    assert!(std::fs::read_to_string(&board).unwrap().contains("Rev  2"), "the board lost KiCad's text edit");

    let (s, r) = import(&from, &store);
    assert_eq!((text(&s).1.x, text(&s).2), (start.x + 1_000_000, "Rev  2".to_string()));
    let profiles: Vec<(&str, f64)> = s.project.boards[0].impedance.iter().map(|p| (p.name.as_str(), p.target)).collect();
    assert_eq!(profiles, [("50R", 50.0), ("90R", 90.0)]);
    let said = r["warnings"].to_string();
    assert!(said.contains("gone-uuid") && said.contains("matches nothing"), "{r}");
    assert!(said.contains("board-only") && said.contains("not one this version knows"), "{r}");
}

#[test]
fn save_kicad_preserves_an_invalid_utf8_settings_file_byte_for_byte() {
    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    let bad: &[u8] = b"{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":\"\xff\"}\n";
    std::fs::write(&set, bad).unwrap();
    let (mut s, imported) = import(&from, &store);
    assert!(imported["warnings"].to_string().contains("not text"), "{imported}");
    edit(&mut s);
    let r = save_kicad(&mut s).unwrap();
    let said = r["warnings"].to_string();
    assert!(said.contains("small.ccset") && said.contains("not text") && said.contains("kept verbatim") && said.contains("cannot be merged"), "{r}");
    assert_eq!(r["written"], json!(["small.kicad_pcb"]), "{r}");
    assert_eq!(std::fs::read(&set).unwrap(), bad, "the invalid UTF-8 sidecar changed");
}

#[test]
fn saving_removes_a_bare_canonical_sidecar_and_reports_it_as_removed() {
    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    let bare = b"{\"format\":\"ccset 1\"}\n".to_vec();
    std::fs::write(&set, &bare).unwrap();
    let (mut s, imported) = import(&from, &store);
    assert!(s.project.kicad.as_ref().unwrap().settings.is_some(), "{imported}");
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"]), (&json!([]), &json!(["small.ccset"])), "{r}");
    assert!(!set.exists(), "the bare canonical sidecar stayed: {r}");
    let backup = PathBuf::from(r["backup"].as_str().unwrap());
    assert_eq!(std::fs::read(backup.join("small.ccset")).unwrap(), bare, "{r}");
    assert!(s.project.kicad.as_ref().unwrap().settings.is_none(), "the project still expects the removed sidecar");
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"], &r["backup"]), (&json!([]), &json!([]), &Value::Null), "saving again: {r}");
    assert!(!set.exists(), "saving again put the bare canonical sidecar back: {r}");
}

#[test]
fn a_save_lists_written_and_removed_files_apart_and_backs_both_up() {
    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    let bare = b"{\"format\":\"ccset 1\"}\n".to_vec();
    std::fs::write(&set, &bare).unwrap();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    let board = from.with_extension("kicad_pcb");
    let old_board = std::fs::read(&board).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"]), (&json!(["small.kicad_pcb"]), &json!(["small.ccset"])), "{r}");
    assert!(!set.exists(), "the bare sidecar stayed");
    let backup = PathBuf::from(r["backup"].as_str().unwrap());
    assert_eq!(std::fs::read(backup.join("small.ccset")).unwrap(), bare);
    assert_eq!(std::fs::read(backup.join("small.kicad_pcb")).unwrap(), old_board);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"], &r["backup"]), (&json!([]), &json!([]), &Value::Null), "saving again: {r}");
}

#[test]
fn an_untouched_unsupported_sidecar_stays_untouched_and_is_not_reported() {
    let (_dir, from, store) = bench();
    let set = from.with_extension("ccset");
    let kept = b"{\"format\": \"ccset 1\", \"future\": {\"keep\": true}}\n\n";
    std::fs::write(&set, kept).unwrap();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"]), (&json!(["small.kicad_pcb"]), &json!([])), "{r}");
    assert_eq!(std::fs::read(&set).unwrap(), kept, "the unsupported sidecar changed: {r}");
    let backup = PathBuf::from(r["backup"].as_str().unwrap());
    assert!(!backup.join("small.ccset").exists(), "the untouched sidecar was backed up as changed: {r}");
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"], &r["backup"]), (&json!([]), &json!([]), &Value::Null), "saving again: {r}");
    assert_eq!(std::fs::read(&set).unwrap(), kept, "saving again changed the unsupported sidecar: {r}");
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

fn tall_rule() -> Rule {
    let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
    tall.set("MAXHEIGHT", "5mm");
    tall
}

/// A native KiCad custom rule with the same name as the sidecar's unsupported rule.
fn add_native_tall(from: &Path) {
    std::fs::write(
        from.with_extension("kicad_dru"),
        "(version 1)\n(rule \"Tall\"\n\t(condition \"A.NetName == 'GND' && B.NetName == '/A'\")\n\t(constraint clearance (min 0.35mm)))\n",
    )
    .unwrap();
}

/// The sidecar a previous save left: an unsupported rule named Tall, an unknown key on its item,
/// and an unknown setting that matches nothing.
fn write_conflicting_sidecar(from: &Path, tall: &Rule) {
    let rule = serde_json::to_value(tall).unwrap();
    let mut item = json!({"at": 0, "rule": rule});
    item.as_object_mut().unwrap().insert("future".into(), json!({"keep": true}));
    let mut extra = Extra::default();
    extra.set("board", "small.kicad_pcb", "rules", json!([item]));
    extra.set("gone-uuid", "small.kicad_pcb", "mystery", json!({"keep": true}));
    std::fs::write(from.with_extension("ccset"), extra.text().unwrap()).unwrap();
}

#[test]
fn save_kicad_after_deleting_a_conflicting_native_rule_keeps_the_sidecar_rule_dormant() {
    let (_dir, from, store) = bench();
    add_native_tall(&from);
    let tall = tall_rule();
    write_conflicting_sidecar(&from, &tall);
    let set = from.with_extension("ccset");

    let (mut s, imported) = import(&from, &store);
    let native = s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").cloned().unwrap_or_else(|| panic!("no native Tall rule: {imported}"));
    assert_eq!(native.kind(), RuleKind::Clearance, "the KiCad rule was not the one imported: {imported}");
    let said = imported["warnings"].to_string();
    assert!(said.contains("Tall") && said.contains("another definition"), "{imported}");

    s.run("rules.delete", json!({"board": 0, "name": "Tall"})).unwrap();
    assert!(s.project.boards[0].rules.iter().all(|r| r.name() != "Tall"));
    let r = save_kicad(&mut s).unwrap();
    let said = r["warnings"].to_string();
    assert!(said.contains("Tall") && said.contains("dormant") && said.contains("deleted"), "{r}");
    let first = std::fs::read(&set).unwrap();
    let text = String::from_utf8(first.clone()).unwrap();
    assert!(text.contains("\"dormant\":true") && text.contains("\"future\":{\"keep\":true}") && text.contains("\"what\":\"mystery\""), "{text}");
    let dru = std::fs::read_to_string(from.with_extension("kicad_dru")).unwrap();
    assert!(!dru.contains("(rule \"Tall\""), "the deleted native rule stayed in KiCad's custom rules: {dru}");

    let (mut s, reopened) = import(&from, &store);
    let said = reopened["warnings"].to_string();
    assert!(said.contains("Tall") && said.contains("dormant") && said.contains("not put back"), "{reopened}");
    assert!(s.project.boards[0].rules.iter().all(|r| r.name() != "Tall"), "the dormant sidecar rule became active: {:?}", s.project.boards[0].rules);

    let before = files(&from);
    let r = save_kicad(&mut s).unwrap();
    let said = r["warnings"].to_string();
    assert!(said.contains("Tall") && said.contains("dormant"), "{r}");
    assert_eq!(r["written"], json!([]), "saving again wrote files: {r}");
    assert_eq!(files(&from), before, "saving again changed files");
    assert_eq!(std::fs::read(&set).unwrap(), first, "saving again changed the .ccset");
    let sidecar = Extra::read(&set).unwrap();
    let stored = sidecar.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(stored[0].get("dormant"), Some(&json!(true)), "{stored:?}");
    assert_eq!(stored[0].get("future"), Some(&json!({"keep": true})), "{stored:?}");
    assert_eq!(stored[0].get("rule"), Some(&serde_json::to_value(&tall).unwrap()), "the dormant original changed: {stored:?}");
    assert_eq!(sidecar.get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
}

#[test]
fn save_kicad_after_editing_a_conflicting_native_rule_keeps_the_sidecar_original_unused() {
    let (_dir, from, store) = bench();
    add_native_tall(&from);
    let tall = tall_rule();
    write_conflicting_sidecar(&from, &tall);
    let set = from.with_extension("ccset");
    let original = std::fs::read(&set).unwrap();

    let (mut s, imported) = import(&from, &store);
    assert!(imported["warnings"].to_string().contains("another definition"), "{imported}");
    s.run("rules.set", json!({"board": 0, "name": "Tall", "values": {"GAP": "0.4mm"}})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    let said = r["warnings"].to_string();
    assert!(said.contains("Tall") && said.contains("another definition") && said.contains("stays as it is"), "{r}");
    assert_eq!(std::fs::read(&set).unwrap(), original, "the unused sidecar rule or unknown settings changed");
    let dru = std::fs::read_to_string(from.with_extension("kicad_dru")).unwrap();
    assert!(dru.contains("(min 0.4mm)"), "the edited native rule was not saved: {dru}");

    let (mut s, reopened) = import(&from, &store);
    let said = reopened["warnings"].to_string();
    assert!(said.contains("Tall") && said.contains("another definition"), "{reopened}");
    let native = s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").unwrap_or_else(|| panic!("no saved native Tall rule: {reopened}"));
    assert_eq!(native.get("GAP"), Some("0.4mm"), "the saved KiCad rule did not win on reopen: {reopened}");
    assert_eq!(s.project.boards[0].rules.iter().filter(|r| r.name() == "Tall").count(), 1);

    let before = files(&from);
    let r = save_kicad(&mut s).unwrap();
    let said = r["warnings"].to_string();
    assert!(said.contains("Tall") && said.contains("another definition"), "{r}");
    assert_eq!(r["written"], json!([]), "saving again wrote files: {r}");
    assert_eq!(files(&from), before, "saving again changed files");
    assert_eq!(std::fs::read(&set).unwrap(), original, "saving again changed the .ccset");
    let sidecar = Extra::read(&set).unwrap();
    let stored = sidecar.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(stored[0].get("rule"), Some(&serde_json::to_value(&tall).unwrap()), "the original sidecar definition changed: {stored:?}");
    assert_eq!(stored[0].get("future"), Some(&json!({"keep": true})), "{stored:?}");
    assert_eq!(sidecar.get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
}

#[test]
fn replacing_the_imported_board_refuses_without_touching_the_originals() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    assert_eq!(s.project.kicad.as_ref().and_then(|l| l.board), Some(s.project.boards[0].id), "the import did not remember which board it made");
    s.run("pcb.impedance.profile", json!({"name": "50R", "target": 50})).unwrap();
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.ccset"]));
    let original = files(&from);
    let set_before = std::fs::read(from.with_extension("ccset")).unwrap();
    s.run("pcb.board.remove", json!({"board": 0})).unwrap();
    s.run("pcb.board.add", json!({"name": "small"})).unwrap();
    s.run("pcb.impedance.profile", json!({"name": "90R", "target": 90})).unwrap();
    assert!(s.dirty);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_pcb") && e.contains("import the project again") && e.contains("export.kicad"), "{e}");
    assert_eq!(files(&from), original, "a replacement board changed the original KiCad files");
    assert_eq!(std::fs::read(from.with_extension("ccset")).unwrap(), set_before, "a replacement board changed the settings file");
    assert!(s.dirty, "the refused save cleared unsaved changes");
    assert_eq!(s.project.boards[0].impedance[0].name.as_str(), "90R", "the replacement board's settings were lost");
}

#[test]
fn removing_the_imported_board_keeps_the_originals_and_reports_it_left() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.run("pcb.impedance.profile", json!({"name": "50R", "target": 50})).unwrap();
    assert_eq!(save_kicad(&mut s).unwrap()["written"], json!(["small.ccset"]));
    let original = files(&from);
    s.run("pcb.board.remove", json!({"board": 0})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!((&r["written"], &r["removed"]), (&json!([]), &json!([])), "{r}");
    let said = r["unwritten"].to_string();
    assert!(said.contains("deleted") && said.contains("KiCad files"), "{r}");
    assert_eq!(files(&from), original, "removing the board changed the original KiCad files");
    assert!(s.dirty, "the removed board is still in the KiCad files, so the project is not saved");
}

#[test]
fn adding_a_board_reports_it_and_its_settings_as_unwritten_and_keeps_the_project_dirty() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    edit(&mut s);
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 1, "name": "90R", "target": 90})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb"]), "{r}");
    assert_eq!(r["settings"], json!([]), "{r}");
    let unwritten = r["unwritten"].to_string();
    assert!(unwritten.contains("board that was added") && unwritten.contains("settings") && unwritten.contains("\"B\""), "{r}");
    assert!(s.dirty, "the added board and its settings are not in the KiCad files");
    assert_eq!(s.project.boards.len(), 2, "the added board was lost");
    assert_eq!(s.project.boards[1].impedance[0].name.as_str(), "90R", "the added board's settings were lost");
}

#[test]
fn removing_the_imported_board_beside_another_refuses_without_touching_the_originals() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 1, "name": "90R", "target": 90})).unwrap();
    let original = files(&from);
    s.run("pcb.board.remove", json!({"board": 0})).unwrap();
    assert!(s.dirty);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_pcb") && e.contains("import the project again"), "{e}");
    assert_eq!(files(&from), original, "the remaining board was written over the imported board's original");
    assert!(s.dirty, "the refused save cleared unsaved changes");
    assert_eq!(s.project.boards[0].impedance[0].name.as_str(), "90R");
}

#[test]
fn a_link_without_a_recorded_board_refuses_a_replacement() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.project.kicad.as_mut().unwrap().board = None;
    let original = files(&from);
    s.run("pcb.board.remove", json!({"board": 0})).unwrap();
    s.run("pcb.board.add", json!({"name": "Other"})).unwrap();
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_pcb"), "{e}");
    assert_eq!(files(&from), original, "a replacement board changed the original KiCad files");
    assert!(s.dirty, "the refused save cleared unsaved changes");
}

#[test]
fn a_legacy_link_refuses_a_same_name_replacement_without_touching_the_originals() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.project.kicad.as_mut().unwrap().board = None;
    let ours = from.with_extension("ccprj");
    s.run("project.save", json!({"path": ours})).unwrap();

    let mut s = session(&store);
    s.run("project.open", json!({"path": ours})).unwrap();
    assert_eq!(s.project.kicad.as_ref().and_then(|l| l.board), None);
    let original = files(&from);
    s.run("pcb.board.remove", json!({"board": 0})).unwrap();
    s.run("pcb.board.add", json!({"name": "small"})).unwrap();
    s.project.boards[0].file = "small.ccpcb".into();
    s.run("pcb.impedance.profile", json!({"name": "90R", "target": 90})).unwrap();
    assert!(s.dirty);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains("small.kicad_pcb") && e.contains("import the project again") && e.contains("export.kicad"), "{e}");
    assert!(e.contains("no KiCad origin") && e.contains("removed or replaced"), "{e}");
    assert_eq!(files(&from), original, "a same-name replacement changed the original KiCad files");
    assert!(!store.join(KICAD_BACKUPS).exists(), "the refused save made a backup before deciding which board was imported");
    assert!(s.dirty, "the refused save cleared unsaved changes");
    assert_eq!(s.project.boards[0].impedance[0].name.as_str(), "90R", "the replacement board's settings were lost");
}

#[test]
fn a_legacy_link_with_origins_still_saves_its_edits() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.project.kicad.as_mut().unwrap().board = None;
    let ours = from.with_extension("ccprj");
    s.run("project.save", json!({"path": ours})).unwrap();

    let mut s = session(&store);
    s.run("project.open", json!({"path": ours})).unwrap();
    assert_eq!(s.project.kicad.as_ref().and_then(|l| l.board), None);
    let board = &s.project.boards[0];
    let origin = |o: Option<&coppercraft_model::Origin>| o.is_some_and(|o| o.is_kicad() && o.file.eq_ignore_ascii_case("small.kicad_pcb"));
    assert!(board.items.iter().any(|i| origin(i.origin.as_ref())) || board.components.iter().any(|c| origin(c.origin.as_ref())), "the reopened board lost its KiCad origin data");
    let start = text(&s).1;
    let before = files(&from);
    edit(&mut s);
    assert!(s.dirty);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_pcb"]), "{r}");
    let backup = PathBuf::from(r["backup"].as_str().unwrap());
    assert_eq!(std::fs::read(backup.join("small.kicad_pcb")).unwrap(), before["small.kicad_pcb"], "the backup does not hold the original board");
    assert_ne!(std::fs::read(from.with_extension("kicad_pcb")).unwrap(), before["small.kicad_pcb"], "the legacy board's edit was not written to the KiCad original");
    assert_eq!(text(&s).1.x, start.x + 1_000_000, "the legacy board's edit was lost");
    assert!(!s.dirty, "the saved legacy board is not in the KiCad files");
}

#[test]
fn save_kicad_after_deleting_a_consumed_unsupported_rule_keeps_unknown_settings() {
    let (_dir, from, store) = bench();
    let tall = tall_rule();
    write_conflicting_sidecar(&from, &tall);
    let set = from.with_extension("ccset");

    let (mut s, imported) = import(&from, &store);
    assert_eq!(s.project.boards[0].rules.iter().find(|r| r.name() == "Tall"), Some(&tall), "the sidecar rule was not consumed on import: {imported}");
    s.run("rules.delete", json!({"board": 0, "name": "Tall"})).unwrap();
    save_kicad(&mut s).unwrap();
    let first = std::fs::read(&set).unwrap();
    let text = String::from_utf8(first.clone()).unwrap();
    assert!(!text.contains("\"what\":\"rules\""), "the deleted consumed rule stayed in the .ccset: {text}");
    assert!(text.contains("\"what\":\"mystery\""), "an unknown setting was lost: {text}");
    let sidecar = Extra::read(&set).unwrap();
    assert_eq!(sidecar.get("board", "small.kicad_pcb", "rules"), None);
    assert_eq!(sidecar.get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));

    let (mut s, reopened) = import(&from, &store);
    assert!(s.project.boards[0].rules.iter().all(|r| r.name() != "Tall"), "the deleted rule came back: {reopened}");
    assert!(reopened["warnings"].to_string().contains("mystery"), "{reopened}");
    let before = files(&from);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!([]), "saving again wrote files: {r}");
    assert_eq!(files(&from), before, "saving again changed files");
    assert_eq!(std::fs::read(&set).unwrap(), first, "saving again changed the .ccset");
    assert_eq!(Extra::read(&set).unwrap().get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
}

/// Undo the last step, or do it again.
fn step(s: &mut Session, back: bool) {
    assert!(if back { s.undo().is_some() } else { s.redo().is_some() });
}

/// Save, and see that a second save finds nothing to write and that the files say what the design does.
fn save_twice(s: &mut Session, from: &Path, what: &str) {
    let r = save_kicad(s).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_ne!(r["written"], json!([]), "{what}");
    assert_eq!(r["taken_out"], json!([]), "{what}");
    writes_nothing(s, from, what);
}

fn writes_nothing(s: &mut Session, from: &Path, what: &str) {
    let once = files(from);
    let r = save_kicad(s).unwrap_or_else(|e| panic!("{what}, again: {e}"));
    assert_eq!(r["taken_out"], json!([]), "{what}: {r}");
    let now = files(from);
    for (name, text) in &now {
        let had = once.get(name).map(|t| String::from_utf8_lossy(t).into_owned()).unwrap_or_default();
        let new: Vec<String> = String::from_utf8_lossy(text).lines().filter(|l| !had.lines().any(|h| h == *l)).map(str::to_string).collect();
        assert!(once.get(name) == Some(text), "{what}: a second save wrote {name}: {new:#?}");
    }
    assert_eq!((&r["written"], now.len()), (&json!([]), once.len()), "{what}: {r}");
}

fn note(s: &mut Session, text: &str) {
    s.run("sch.place.text", json!({"at": ["1000mil", "2000mil"], "sheet": 0, "text": text})).unwrap();
}

/// How many times `text` is in the main schematic.
fn on_sheet(from: &Path, text: &str) -> usize {
    std::fs::read_to_string(from.with_extension("kicad_sch")).unwrap().matches(text).count()
}

#[test]
fn a_schematic_that_got_something_new_can_be_saved_again_and_again() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    for text in ["one", "two", "three"] {
        note(&mut s, text);
        save_twice(&mut s, &from, text);
    }
    assert_eq!(["\"one\"", "\"two\"", "\"three\""].map(|t| on_sheet(&from, t)), [1, 1, 1]);
}

#[test]
fn undo_and_redo_after_a_save_reach_the_files() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    note(&mut s, "one");
    save_kicad(&mut s).unwrap();
    for back in [true, false, true] {
        step(&mut s, back);
        save_kicad(&mut s).unwrap();
        assert_eq!(on_sheet(&from, "\"one\""), usize::from(!back));
        writes_nothing(&mut s, &from, "after a step");
    }

    let old = s.project.sheets[0].items.iter().find(|i| format!("{:?}", i.kind).contains("note  1000")).unwrap().id.0;
    s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": old}]})).unwrap();
    let (id, _, _) = text(&s);
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
    save_kicad(&mut s).unwrap();
    assert_eq!(on_sheet(&from, "note  1000"), 0);
    step(&mut s, true);
    step(&mut s, true);
    save_twice(&mut s, &from, "what was deleted is back");
    assert_eq!(on_sheet(&from, "note  1000"), 1);
    assert_eq!(text(&import(&from, &store).0).2, "Rev  1");
}

#[test]
fn a_reopened_project_saves_what_was_new_in_the_last_save() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    let ours = from.with_extension("ccprj");
    s.run("project.save", json!({"path": ours})).unwrap();
    note(&mut s, "one");
    save_kicad(&mut s).unwrap();
    let mut s = session(&store);
    s.run("project.open", json!({"path": ours})).unwrap();
    writes_nothing(&mut s, &from, "opened again");
    note(&mut s, "two");
    save_twice(&mut s, &from, "opened again and changed");
}

#[test]
fn everything_new_is_written_once() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    let at = s.project.boards[0].components[0].placement.at;
    let p = |x: i64, y: i64| json!([at.x + x * 1_000_000, at.y + y * 1_000_000]);
    let new = [
        ("pcb.place.line", json!({"layer": "top", "net": "GND", "points": [p(0, 5), p(3, 5)], "width": "0.25mm"})),
        ("pcb.place.via", json!({"at": p(3, 5), "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})),
        ("pcb.place.text", json!({"at": p(0, -8), "height": "1mm", "layer": "top_silk", "text": "NEW"})),
        ("pcb.place.keepout", json!({"a": p(8, -9), "b": p(10, -7), "layer": "all"})),
        ("pcb.pour.add", json!({"layer": "top", "net": "GND", "points": [p(-8, -8), p(-4, -8), p(-4, -4), p(-8, -4)]})),
        ("pcb.place.drawing_line", json!({"layer": "top_silk", "points": [p(0, -6), p(3, -6), p(3, -4)], "width": "0.15mm"})),
        ("sch.place.wire", json!({"points": [["1000mil", "1000mil"], ["1500mil", "1000mil"]], "sheet": 0})),
        ("sch.place.wire", json!({"points": [["1000mil", "3000mil"], ["1500mil", "3000mil"], ["1500mil", "3500mil"]], "sheet": 0})),
        ("sch.place.net_label", json!({"at": ["1000mil", "1000mil"], "text": "N1", "sheet": 0})),
        ("sch.place.part", json!({"at": ["2500mil", "1200mil"], "designator": "R9", "part": "RES-0603", "sheet": 0})),
    ];
    for (command, mut with) in new {
        if command.starts_with("pcb") {
            with["board"] = json!(0);
        }
        s.run(command, with).unwrap_or_else(|e| panic!("{command}: {e}"));
        save_twice(&mut s, &from, command);
    }
}

#[test]
fn a_new_sheet_keeps_its_file() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
    s.run("sch.place.sheet_symbol", json!({"at": ["1600mil", "1400mil"], "child_sheet": "Power", "sheet": 0})).unwrap();
    save_twice(&mut s, &from, "an empty sheet");
    let count = files(&from).len();
    let at = s.project.sheets.iter().position(|s| s.name == "Power").unwrap();
    s.run("sch.place.text", json!({"at": ["1000mil", "2000mil"], "sheet": at, "text": "in it"})).unwrap();
    save_twice(&mut s, &from, "something on the new sheet");
    assert_eq!(files(&from).len(), count);
}

#[test]
fn a_part_with_another_designator_is_written_once() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    s.run("pcb.component.set", json!({"board": 0, "designator": "R1", "new_designator": "R99"})).unwrap();
    let place = |from: &Path| std::fs::read_to_string(from.with_extension("kicad_pcb")).unwrap().split_once("\"Reference\"").unwrap().1.lines().nth(1).unwrap().to_string();
    let there = place(&from);
    save_twice(&mut s, &from, "renamed");
    assert_eq!(place(&from), there, "KiCad keeps the middle of the name in its place");
    for back in [true, false] {
        step(&mut s, back);
        save_twice(&mut s, &from, "renamed and back");
        assert_eq!(place(&from), there);
    }
}

#[test]
fn an_edit_made_while_a_save_runs_is_in_the_next_one() {
    let (_dir, from, store) = bench();
    let (mut s, _) = import(&from, &store);
    let at = s.project.boards[0].components[0].placement.at;
    let line = |y: i64| json!({"board": 0, "layer": "top", "net": "GND", "points": [[at.x, at.y + y * 1_000_000], [at.x + 3_000_000, at.y + y * 1_000_000]], "width": "0.25mm"});
    let tracks = || std::fs::read_to_string(from.with_extension("kicad_pcb")).unwrap().matches("\n\t(segment").count();
    let before = tracks();
    s.run("pcb.place.line", line(5)).unwrap();
    s.keep_ids();
    let mut copy = s.clone();
    copy.run("project.save_kicad", json!({})).unwrap();
    s.run("pcb.place.line", line(7)).unwrap();
    s.take_kicad_save(copy);
    assert!(s.dirty);
    assert_eq!(tracks(), before + 1);
    save_twice(&mut s, &from, "both lines");
    assert_eq!(tracks(), before + 2);
}

#[test]
fn undoing_a_deleted_part_symbol_and_track_puts_their_kicad_text_back() {
    let (_dir, from, store) = bench();
    with_symbol(&from);
    let board_path = from.with_extension("kicad_pcb");
    let sheet_path = from.with_extension("kicad_sch");
    // A setting only KiCad keeps, so that a rewritten track cannot be the same text.
    rewrite(&board_path, &format!("\t\t(net \"/A\")\n\t\t(uuid \"{}\")", small::uid(6)), &format!("\t\t(net \"/A\")\n\t\t(locked yes)\n\t\t(uuid \"{}\")", small::uid(6)));
    let before = (std::fs::read_to_string(&board_path).unwrap(), std::fs::read_to_string(&sheet_path).unwrap());
    let (mut s, _) = import(&from, &store);
    let part_id = s.project.boards[0].components.iter().find(|c| c.origin.as_ref().is_some_and(|o| o.stream == small::uid(100))).unwrap().id.0;
    let track_id = s.project.boards[0].items.iter().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == small::uid(6))).unwrap().id.0;
    let symbol = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(_))).expect("the schematic symbol");
    let symbol_id = symbol.id.0;
    let symbol_uuid = symbol.origin.as_ref().unwrap().stream.clone();
    let (part_raw, track_raw) = (raw_node(&before.0, &small::uid(100)), raw_node(&before.0, &small::uid(6)));
    let symbol_raw = raw_node(&before.1, &symbol_uuid);
    s.run("edit.delete", json!({"items": [
        {"in": "board", "board": 0, "id": part_id},
        {"in": "board", "board": 0, "id": track_id},
        {"in": "sheet", "sheet": 0, "id": symbol_id},
    ]})).unwrap();
    let first = save_kicad(&mut s).unwrap();
    assert!(first["written"].to_string().contains("small.kicad_pcb") && first["written"].to_string().contains("small.kicad_sch"), "{first}");
    assert!(!std::fs::read_to_string(&board_path).unwrap().contains(&part_raw), "the part was not taken out");
    assert!(!std::fs::read_to_string(&board_path).unwrap().contains(&track_raw), "the track was not taken out");
    assert!(!std::fs::read_to_string(&sheet_path).unwrap().contains(&symbol_raw), "the symbol was not taken out");
    step(&mut s, true);
    save_twice(&mut s, &from, "undo delete");
    let board_now = std::fs::read_to_string(&board_path).unwrap();
    let sheet_now = std::fs::read_to_string(&sheet_path).unwrap();
    assert!(board_now.contains(&part_raw), "the part lost KiCad's own text: {board_now}");
    assert!(board_now.contains(&track_raw), "the track lost KiCad's own text: {board_now}");
    assert!(sheet_now.contains(&symbol_raw), "the symbol lost KiCad's own text: {sheet_now}");
}

#[test]
fn a_deleted_part_is_listed_and_its_kicad_text_survives_a_refused_undo_save() {
    let (_dir, from, store) = bench();
    let board_path = from.with_extension("kicad_pcb");
    let before = std::fs::read_to_string(&board_path).unwrap();
    let raw = raw_node(&before, &small::uid(200));
    let (mut s, _) = import(&from, &store);
    let part_id = s.project.boards[0].components.iter().find(|c| c.origin.as_ref().is_some_and(|o| o.stream == small::uid(200))).unwrap().id.0;
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": part_id}]})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["taken_out"], json!(["part R2"]), "{r}");
    assert!(!std::fs::read_to_string(&board_path).unwrap().contains(&raw), "the part was not taken out");
    writes_nothing(&mut s, &from, "the part is gone");

    step(&mut s, true);
    let lock = board_path.with_file_name("~small.kicad_pcb.lck");
    std::fs::write(&lock, "").unwrap();
    let before_lock = files(&from);
    let e = save_kicad(&mut s).unwrap_err().to_string();
    assert!(e.contains("small.kicad_pcb") && e.contains("~small.kicad_pcb.lck"), "{e}");
    assert_eq!(files(&from), before_lock, "a refused undo save changed files");
    assert!(!std::fs::read_to_string(&board_path).unwrap().contains(&raw), "a refused undo save put the part back");
    std::fs::remove_file(&lock).unwrap();

    save_twice(&mut s, &from, "undo delete");
    assert!(std::fs::read_to_string(&board_path).unwrap().contains(&raw), "the part lost KiCad's own text");

    step(&mut s, false);
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["taken_out"], json!(["part R2"]), "{r}");
    assert!(!std::fs::read_to_string(&board_path).unwrap().contains(&raw), "the part was not taken out again");
    writes_nothing(&mut s, &from, "delete again");

    step(&mut s, true);
    save_twice(&mut s, &from, "undo delete again");
    assert!(std::fs::read_to_string(&board_path).unwrap().contains(&raw), "the part lost its KiCad text on the second undo");
}

#[test]
fn undoing_a_title_that_was_not_there_leaves_no_empty_title() {
    let (_dir, from, store) = bench();
    let sheet = from.with_extension("kicad_sch");
    let before = std::fs::read(&sheet).unwrap();
    let (mut s, _) = import(&from, &store);
    s.run("sch.sheet.set", json!({"sheet": 0, "title": "Mine"})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_sch"]), "{r}");
    let with_title = std::fs::read_to_string(&sheet).unwrap();
    assert!(with_title.contains("(title \"Mine\")"), "{with_title}");
    step(&mut s, true);
    save_twice(&mut s, &from, "undo title");
    assert_eq!(std::fs::read(&sheet).unwrap(), before, "the undo left a title block behind");
}

#[test]
fn clearing_a_title_keeps_a_field_added_with_it() {
    let (_dir, from, store) = bench();
    let sheet = from.with_extension("kicad_sch");
    rewrite(&sheet, "\t(paper \"A4\")\n", "\t(paper \"A4\")\n\t(title_block\n\t\t(title \"Old\")\n\t)\n");
    let (mut s, _) = import(&from, &store);
    s.run("sch.sheet.set", json!({"sheet": 0, "title": "", "drawn_by": "AB"})).unwrap();
    let r = save_kicad(&mut s).unwrap();
    assert_eq!(r["written"], json!(["small.kicad_sch"]), "{r}");
    let now = std::fs::read_to_string(&sheet).unwrap();
    assert!(now.contains("(comment 2 \"AB\")"), "the new title block field was dropped: {now}");
    assert!(!now.contains("(title \"Old\")") && !now.contains("(title \"\")"), "the cleared title stayed: {now}");
}
