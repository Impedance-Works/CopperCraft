//! Autosave and crash recovery on the LED example.

use coppercraft_engine::autosave;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Wait for the timer's background write to finish.
fn finish(timer: &mut autosave::Timer) {
    timer.wait().expect("an autosave is running").expect("the autosave failed");
}

#[test]
fn autosave_is_offered_back_after_a_crash() {
    let dir = std::env::temp_dir().join(format!("coppercraft-engine-recover-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("LED Board.ccprj");
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    s.run("project.save", json!({"path": file})).unwrap();
    assert!(std::fs::read_to_string(dir.join(".gitignore")).unwrap().contains(".coppercraft/"));

    // Nothing to autosave while clean; the 20th change triggers one before the minute is up.
    let mut timer = autosave::Timer::default();
    timer.reset(&s);
    assert!(timer.tick(&s).is_none());
    std::thread::sleep(std::time::Duration::from_millis(20));
    for i in 0..20 {
        s.run("pcb.place.via", json!({"board": 0, "at": [i * 1_000_000, 0], "diameter": 600_000, "hole": 300_000})).unwrap();
        let wrote = timer.tick(&s);
        assert_eq!(wrote.is_some(), i == 19, "change {}", i + 1);
    }
    finish(&mut timer);
    let edited = s.project.clone();
    assert!(dir.join(".coppercraft/autosave/LED Board/autosave.ccprj").exists());
    let repo = coppercraft_vcs::open(&dir).unwrap();
    assert_eq!(repo.root(), dir.canonicalize().unwrap(), "the save made its own repository");
    let seen = repo.status().unwrap();
    assert!(!seen.is_empty() && seen.iter().all(|f| !f.path.starts_with(".coppercraft")), "git does not see the autosave: {seen:?}");

    autosave::let_go(&s);
    // "Crash": a new session opens the project and is told about the autosave.
    let mut again = coppercraft_engine::session();
    let opened = again.run("project.open", json!({"path": file})).unwrap();
    assert!(opened["recovery"]["autosave"].is_string(), "{opened}");
    again.run("project.recover", json!({})).unwrap();
    assert_eq!(again.project, edited);
    assert!(again.dirty && again.path.as_deref() == Some(file.as_path()));

    // Saving makes the files the truth again: nothing left to offer.
    again.run("project.save", json!({})).unwrap();
    assert!(again.run("project.open", json!({"path": file})).unwrap()["recovery"].is_null());
    assert!(again.run("project.recover", json!({})).unwrap_err().to_string().contains("no autosave"));

    // What is in the files already is not lost work; anything else is, and discard throws it away.
    crash(&s);
    assert!(autosave::pending(&s, Some(&file)).is_none());
    s.run("pcb.place.via", json!({"board": 0, "at": [0, 5_000_000], "diameter": 600_000, "hole": 300_000})).unwrap();
    crash(&s);
    std::thread::sleep(std::time::Duration::from_millis(10));
    assert!(autosave::pending(&s, Some(&file)).is_some());
    again.run("project.recover", json!({"path": file, "discard": true})).unwrap();
    assert!(autosave::pending(&s, Some(&file)).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-autosave-{name}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Another window saves the project with one text more.
fn save_elsewhere(file: &std::path::Path, text: &str) {
    let mut s = coppercraft_engine::session();
    s.run("project.open", json!({"path": file})).unwrap();
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": text})).unwrap();
    s.run("project.save", json!({})).unwrap();
}

/// Save what was recovered over what the files got since: refused until that is asked for.
fn save_over(s: &mut coppercraft_engine::Session) -> Value {
    assert!(s.run("project.save", json!({})).unwrap_err().to_string().contains("replaces Main.ccsch"));
    s.run("project.save", json!({"overwrite": true})).unwrap()
}

/// The session's program crashes, after an autosave.
fn crash(s: &coppercraft_engine::Session) {
    autosave::write(s).unwrap();
    autosave::let_go(s);
}

/// A session, as the app's (it tracks what is saved), on a project saved in `dir` with one sheet.
fn saved_project(dir: &std::path::Path) -> (coppercraft_engine::Session, std::path::PathBuf) {
    let mut s = coppercraft_engine::session();
    s.track_document_saves();
    s.unsaved_autosave = dir.join("unsaved/own");
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let file = dir.join("project/Board.ccprj");
    s.run("project.save", json!({"path": file})).unwrap();
    (s, file)
}

/// Open LOCAL-R from a library file beside the project and rename its first pin: an unsaved part edit.
fn edit_part(s: &mut coppercraft_engine::Session, dir: &std::path::Path) -> std::path::PathBuf {
    let library = dir.join("parts.cclib");
    let mut part = s.library.get("RES-0603").unwrap().clone();
    part.id = "LOCAL-R".into();
    coppercraft_parts::cclib::merge_into(&library, [part]).unwrap();
    s.run("part.open", json!({"part": "LOCAL-R", "path": library})).unwrap();
    s.run("part.pin.set", json!({"part": "LOCAL-R", "pin": "1", "name": "IN"})).unwrap();
    library
}

/// #684 point 1: a symbol or footprint being edited is autosaved and comes back with the project.
#[test]
fn an_open_part_with_edits_is_autosaved_and_recovered() {
    let dir = scratch("parts");
    let (mut s, file) = saved_project(&dir);
    let library = edit_part(&mut s, &dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Unsaved"})).unwrap();
    crash(&s);

    let mut again = coppercraft_engine::session();
    again.track_document_saves();
    let opened = again.run("project.open", json!({"path": file})).unwrap();
    assert_eq!(opened["recovery"]["parts"], json!(["LOCAL-R"]), "{opened}");
    let recovered = again.run("project.recover", json!({})).unwrap();
    assert_eq!(recovered["parts"], json!(["LOCAL-R"]), "{recovered}");
    assert_eq!(again.project.sheets, s.project.sheets);
    assert_eq!(again.editing, s.editing, "the part is open again with its edit");
    assert_eq!(again.document_changes().parts, [(true, false)], "and marked unsaved against the library's copy");
    // It still saves into the file it was opened from.
    again.run("part.save", json!({"part": "LOCAL-R"})).unwrap();
    assert_eq!(coppercraft_parts::cclib::load(&library).unwrap().iter().find(|p| p.id == "LOCAL-R").unwrap().symbol.pins[0].name, "IN");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #684 point 1: saving the project leaves a part's edits unsaved, so their autosave stays; saving the part ends it.
#[test]
fn saving_the_project_keeps_the_autosave_of_unsaved_parts() {
    let dir = scratch("parts-after-save");
    let (mut s, file) = saved_project(&dir);
    edit_part(&mut s, &dir);
    s.run("project.save", json!({})).unwrap();
    assert!(!s.dirty);
    let pending = autosave::pending(&s, Some(&file)).expect("the part's edits are still only in memory");
    assert_eq!(pending.parts, ["LOCAL-R"]);

    // A crash now: the project opens as saved, and the part comes back on top of it.
    autosave::let_go(&s);
    let mut again = coppercraft_engine::session();
    again.run("project.open", json!({"path": file})).unwrap();
    again.run("project.recover", json!({})).unwrap();
    assert_eq!(again.editing, s.editing);
    assert_eq!(again.project.sheets, s.project.sheets);

    s.run("part.save", json!({"part": "LOCAL-R"})).unwrap();
    assert!(autosave::pending(&s, Some(&file)).is_none(), "nothing is unsaved any more");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #684 point 1: the timer autosaves a part edit made after the project was saved, and writes no
/// copy of a project that has nothing unsaved.
#[test]
fn the_timer_autosaves_part_edits_alone() {
    let dir = scratch("parts-timer");
    let (mut s, file) = saved_project(&dir);
    let mut timer = autosave::Timer::default();
    timer.reset(&s);
    timer.every = std::time::Duration::ZERO;
    edit_part(&mut s, &dir);
    s.dirty = false;
    assert!(timer.tick(&s).expect("a part edit is due").is_ok());
    finish(&mut timer);
    let pending = autosave::pending(&s, Some(&file)).unwrap();
    assert_eq!(pending.parts, ["LOCAL-R"]);
    assert!(!autosave::dir_for(&file).join("autosave.ccprj").exists(), "the project has no unsaved change to keep");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #684 point 2: Save Copy As writes a copy elsewhere; the original's unsaved work keeps its autosave.
#[test]
fn save_copy_keeps_the_originals_autosave() {
    let dir = scratch("save-copy");
    let (mut s, file) = saved_project(&dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Unsaved"})).unwrap();
    autosave::write(&s).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    s.run("project.save_copy", json!({"path": dir.join("copy/Snap.ccprj")})).unwrap();
    assert!(s.dirty && s.path.as_deref() == Some(file.as_path()));
    assert!(autosave::pending(&s, Some(&file)).is_some(), "the original is still unsaved, so its autosave stays");
    assert!(autosave::pending(&s, Some(&dir.join("copy/Snap.ccprj"))).is_none(), "the copy is all on disk");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #684 point 3: a recovery is hidden only by a newer save of the project's own files, not of a neighbour's.
#[test]
fn a_neighbouring_file_does_not_hide_a_recovery() {
    let dir = scratch("neighbour");
    let (mut s, file) = saved_project(&dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Unsaved"})).unwrap();
    crash(&s);
    std::thread::sleep(std::time::Duration::from_millis(20));
    for other in ["Other.ccprj", "Other.ccsch", "Other.ccpcb"] {
        std::fs::write(file.with_file_name(other), "not this project's").unwrap();
    }
    assert!(autosave::pending(&s, Some(&file)).is_some(), "files the project does not list say nothing about it");
    // Its own sheet saved later (by another window, or git) makes it older than the files (#1036).
    let older = || serde_json::to_value(autosave::pending(&s, Some(&file))).unwrap()["older_than_files"] == json!(true);
    assert!(!older());
    let sheet = file.with_file_name("Main.ccsch");
    std::fs::write(&sheet, std::fs::read(&sheet).unwrap()).unwrap();
    assert!(!older(), "it holds what it did");
    save_elsewhere(&file, "Theirs");
    assert!(older());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #684 point 4: each session that was never saved has its own autosave folder, so the first save
/// of one leaves the others' alone, and a crashed one is offered to the next session.
#[test]
fn unsaved_sessions_do_not_share_an_autosave() {
    let dir = scratch("unsaved");
    let unsaved = |name: &str| {
        let mut s = coppercraft_engine::session();
        s.unsaved_autosave = dir.join("unsaved").join(name);
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
        s
    };
    let (mut a, b) = (unsaved("A"), unsaved("B"));
    assert_ne!(coppercraft_engine::session().unsaved_autosave, coppercraft_engine::session().unsaved_autosave, "one folder per session");
    let kept = autosave::write(&b).unwrap();
    autosave::write(&a).unwrap();
    a.run("project.save", json!({"path": dir.join("a/A.ccprj")})).unwrap();
    assert!(kept.exists(), "saving A must not delete B's autosave");
    assert!(!dir.join("unsaved/A").exists(), "A's own is gone with its save");

    // B is still running (in this process), so a third session is not offered its work.
    let mut c = unsaved("C");
    assert!(autosave::pending(&c, None).is_none(), "a live session's autosave is not a crash");
    assert!(c.run("project.recover", json!({})).unwrap_err().to_string().contains("no autosave"));
    // A session that crashed leaves its folder with nothing holding it: that one is offered.
    let dead = dir.join("unsaved/dead");
    std::fs::create_dir_all(&dead).unwrap();
    for e in std::fs::read_dir(dir.join("unsaved/B")).unwrap().flatten().filter(|e| e.file_name() != "lock") {
        std::fs::copy(e.path(), dead.join(e.file_name())).unwrap();
    }
    assert!(autosave::pending(&c, None).is_some());
    c.run("project.recover", json!({})).unwrap();
    assert_eq!(c.project.sheets, b.project.sheets);
    assert!(c.dirty && c.path.is_none());
    // The work moved to C's own folder: it is not offered twice, and not lost if C crashes next.
    assert!(!dead.exists() && dir.join("unsaved/C/autosave.ccprj").exists());
    assert!(kept.exists(), "B's is untouched");
    // Discarding throws away the crashed session's work, never a live one's.
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::copy(&kept, dead.join("autosave.ccprj")).unwrap();
    c.run("project.recover", json!({"discard": true})).unwrap();
    assert!(!dead.exists() && kept.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Recovering another project closes the open one's parts, as opening it would: they must not be
/// saved into its library.
#[test]
fn recovering_another_project_closes_the_parts_left_open() {
    let dir = scratch("other-parts");
    let (mut s, file) = saved_project(&dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Unsaved"})).unwrap();
    crash(&s);
    let mut other = coppercraft_engine::session();
    other.run("part.open", json!({"part": "RES-0603", "as": "MINE"})).unwrap();
    let out = other.run("project.recover", json!({"path": file})).unwrap();
    assert_eq!(out["parts_closed"], json!(["MINE"]), "{out}");
    assert!(other.editing.is_empty() && other.path.as_deref() == Some(file.as_path()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Files newer than the autosaved project (another window's save, a git pull) stay when only the parts are recovered.
#[test]
fn recovering_parts_does_not_bring_back_an_older_project() {
    let dir = scratch("old-project");
    let (mut s, file) = saved_project(&dir);
    edit_part(&mut s, &dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Old"})).unwrap();
    crash(&s);
    std::thread::sleep(std::time::Duration::from_millis(20));
    save_elsewhere(&file, "Theirs");
    let mut again = coppercraft_engine::session();
    let opened = again.run("project.open", json!({"path": file})).unwrap();
    assert_eq!(opened["recovery"]["parts"], json!(["LOCAL-R"]), "{opened}");
    let on_disk = again.project.clone();
    let recovered = again.run("project.recover", json!({})).unwrap();
    assert_eq!(again.project, on_disk);
    assert_eq!(again.editing, s.editing);
    // The project is asked about by itself, and said to be older than the files (#1036).
    assert_eq!(recovered["recovery"]["older_than_files"], json!(true), "{recovered}");
    again.run("project.recover", json!({})).unwrap();
    assert!(again.project.sheets == s.project.sheets && again.editing == s.editing);

    // Discarding the parts does not throw the project away unasked either.
    crash(&s);
    std::thread::sleep(std::time::Duration::from_millis(20));
    save_elsewhere(&file, "Theirs too");
    let mut third = coppercraft_engine::session();
    third.run("project.open", json!({"path": file})).unwrap();
    let discarded = third.run("project.recover", json!({"discard": true})).unwrap();
    assert!(discarded["recovery"]["older_than_files"] == json!(true) && discarded["recovery"].get("parts").is_none(), "{discarded}");
    assert!(third.run("project.recover", json!({"discard": true})).unwrap().get("recovery").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// vcs.discard drops the unsaved edits on purpose, so their autosave goes with them.
#[test]
fn discarding_changes_drops_their_autosave() {
    let dir = scratch("vcs-discard");
    let (mut s, file) = saved_project(&dir);
    s.run("vcs.commit", json!({"message": "First"})).unwrap();
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Unsaved"})).unwrap();
    autosave::write(&s).unwrap();
    assert!(autosave::pending(&s, Some(&file)).is_some());
    s.run("vcs.discard", json!({})).unwrap();
    assert!(autosave::pending(&s, Some(&file)).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #900: a save keeps the autosave that project.open told of until it is recovered or discarded.
#[test]
fn a_save_keeps_an_autosave_still_waiting() {
    let dir = scratch("waiting");
    let (mut s, file) = saved_project(&dir);
    edit_part(&mut s, &dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Lost"})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    crash(&s);

    let mut again = coppercraft_engine::session();
    again.track_document_saves();
    assert!(again.run("project.open", json!({"path": file})).unwrap()["recovery"].is_object());
    std::thread::sleep(std::time::Duration::from_millis(20));
    for text in ["New", "Newer"] {
        again.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": text})).unwrap();
        let saved = again.run("project.save", json!({})).unwrap();
        assert_eq!(saved["recovery"]["parts"], json!(["LOCAL-R"]), "the save says it is still there: {saved}");
    }
    let recovered = again.run("project.recover", json!({})).unwrap();
    assert_eq!(recovered["parts"], json!(["LOCAL-R"]));
    assert_eq!(again.project.sheets, s.project.sheets, "the sheet comes back as well as the part");

    // Recovered, it is this session's own work: saving that leaves nothing behind.
    again.run("part.save", json!({"part": "LOCAL-R"})).unwrap();
    assert!(save_over(&mut again).get("recovery").is_none());
    assert!(autosave::pending(&again, Some(&file)).is_none() && again.run("project.recover", json!({})).is_err());

    // Discarded, it is not kept either, nor is what the session autosaves itself after that.
    crash(&s);
    again.run("project.open", json!({"path": file})).unwrap();
    again.run("project.recover", json!({"discard": true})).unwrap();
    again.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Own"})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    autosave::write(&again).unwrap();
    assert!(again.run("project.save", json!({})).unwrap().get("recovery").is_none());
    assert!(!file.with_file_name(".coppercraft/autosave/Board").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #978: after Save As the waiting autosave is still the old project's: told with the command that
/// gets it back, and `{}` does not say there is nothing.
#[test]
fn after_save_as_the_old_projects_autosave_is_named() {
    let dir = scratch("save-as");
    let (mut s, file) = saved_project(&dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Lost"})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    crash(&s);
    let mut again = coppercraft_engine::session();
    again.run("project.open", json!({"path": file})).unwrap();
    let new = dir.join("copy/Other.ccprj");
    let saved = again.run("project.save_as", json!({"path": new})).unwrap();
    let back = json!({"path": file}).to_string();
    assert!(saved["next"].as_str().is_some_and(|n| n.contains(&back)), "{saved}");
    again.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Own"})).unwrap();
    autosave::write(&again).unwrap();
    for discard in [false, true] {
        let e = again.run("project.recover", json!({"discard": discard})).unwrap_err().to_string();
        assert!(e.contains(&file.display().to_string()) && again.path.as_deref() == Some(new.as_path()), "{e}");
    }
    again.run("project.recover", json!({"path": file})).unwrap();
    assert!(again.project.sheets == s.project.sheets && again.path.as_deref() == Some(file.as_path()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #978: what a session autosaves while an older autosave waits is kept beside it: neither is lost
/// in the next crash.
#[test]
fn work_autosaved_while_another_autosave_waits_is_kept_beside_it() {
    let dir = scratch("beside");
    let (mut s, file) = saved_project(&dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Lost"})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    crash(&s);
    let open = || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut again = coppercraft_engine::session();
        again.track_document_saves();
        let opened = again.run("project.open", json!({"path": file})).unwrap();
        assert!(opened["recovery"].is_object(), "{opened}");
        (again, opened)
    };
    // An open part with edits is autosaved by the save, as it is when nothing waits.
    let (mut second, _) = open();
    edit_part(&mut second, &dir);
    second.run("project.save", json!({})).unwrap();
    autosave::let_go(&second);
    let (mut third, opened) = open();
    assert_eq!(opened["recovery"]["parts"], json!(["LOCAL-R"]), "{opened}");
    let first = third.run("project.recover", json!({})).unwrap();
    assert!(first["parts"] == json!(["LOCAL-R"]) && first["recovery"].is_object(), "the older one is still there: {first}");
    crash(&third);
    let older = third.run("project.recover", json!({})).unwrap();
    assert!(older.get("recovery").is_none(), "{older}");
    assert_eq!(third.project.sheets, s.project.sheets);
    assert_eq!(third.editing, second.editing);

    // Discarding the one that waits leaves what this session autosaved.
    let (mut fourth, _) = open();
    fourth.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Own"})).unwrap();
    crash(&fourth);
    fourth.run("project.recover", json!({"discard": true})).unwrap();
    let (mut fifth, _) = open();
    let r = fifth.run("project.recover", json!({})).unwrap();
    assert!(r.get("recovery").is_none() && fifth.project.sheets == fourth.project.sheets, "{r}");
    fifth.run("project.recover", json!({"discard": true})).unwrap();
    assert!(autosave::pending(&fifth, Some(&file)).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Lose `text`, added to the project in `s`, in a crash.
fn lose(s: &mut coppercraft_engine::Session, text: &str) {
    std::thread::sleep(std::time::Duration::from_millis(20));
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": text})).unwrap();
    crash(s);
}

/// Open `file`, which has work to offer.
fn offered(file: &std::path::Path) -> coppercraft_engine::Session {
    let mut s = coppercraft_engine::session();
    s.track_document_saves();
    let opened = s.run("project.open", json!({"path": file})).unwrap();
    assert!(opened["recovery"].is_object(), "{opened}");
    s
}

/// A second autosave of Board is never mixed up with that of a project called `Board~2` beside it.
#[test]
fn a_second_autosave_is_not_that_of_a_project_with_a_like_name() {
    let dir = scratch("like-name");
    let (mut s, file) = saved_project(&dir);
    let like = file.with_file_name("Board~2.ccprj");
    let mut other = coppercraft_engine::session();
    other.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
    // Save refuses two projects in one folder, but a folder can come with them.
    coppercraft_model::file::save(&other.project, &like).unwrap();
    other.run("project.open", json!({"path": like})).unwrap();

    // Two of Board: the other project has none.
    lose(&mut s, "Lost");
    let mut second = offered(&file);
    lose(&mut second, "Second");
    assert!(autosave::pending(&second, Some(&like)).is_none(), "the work is Board's");
    // And one of its own, which Board neither offers nor throws away.
    lose(&mut other, "Its own");
    let mut third = offered(&file);
    for left in [&second, &s] {
        let mut again = offered(&file);
        again.run("project.recover", json!({})).unwrap();
        assert!(again.project.sheets == left.project.sheets);
        autosave::let_go(&again);
        third.run("project.recover", json!({"discard": true})).unwrap();
    }
    assert!(autosave::pending(&third, Some(&file)).is_none());
    let mut like_again = offered(&like);
    like_again.run("project.recover", json!({})).unwrap();
    assert!(like_again.project.sheets == other.project.sheets);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With the project open in two windows, a save in one leaves a gap before the other's autosave:
/// that one covers no older work, and both are offered after the gap.
#[test]
fn work_after_a_gap_in_the_autosaves_is_offered() {
    let dir = scratch("gap");
    let (mut s, file) = saved_project(&dir);
    lose(&mut s, "Lost");
    let (mut second, mut third) = (offered(&file), offered(&file));
    for s in [&mut second, &mut third] {
        s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Two windows"})).unwrap();
        autosave::write(s).unwrap();
    }
    second.run("project.save", json!({})).unwrap();
    lose(&mut third, "Third");
    assert!(!file.with_file_name(".coppercraft/autosave~2").exists() && file.with_file_name(".coppercraft/autosave~3/Board").exists());

    let mut fourth = offered(&file);
    let r = fourth.run("project.recover", json!({})).unwrap();
    assert!(r["recovery"].is_object() && fourth.project.sheets == third.project.sheets, "{r}");
    lose(&mut fourth, "Fourth");
    let mut fifth = offered(&file);
    lose(&mut fifth, "Fifth");
    let r = fifth.run("project.recover", json!({"discard": true})).unwrap();
    assert!(r["recovery"].is_object(), "the first is still there: {r}");
    let mut sixth = offered(&file);
    let r = sixth.run("project.recover", json!({})).unwrap();
    assert!(r["recovery"].is_object() && sixth.project.sheets == fifth.project.sheets, "{r}");
    let r = sixth.run("project.recover", json!({})).unwrap();
    assert!(r.get("recovery").is_none() && sixth.project.sheets == s.project.sheets, "{r}");
    sixth.run("project.recover", json!({"discard": true})).unwrap();
    assert!(autosave::pending(&sixth, Some(&file)).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #1030: two windows on one project each keep their own autosave. A save in one leaves the
/// other's, a window still open has none of its work offered or thrown away, and after a crash of
/// both each is offered.
#[test]
fn two_windows_on_a_project_each_keep_their_autosave() {
    let dir = scratch("two-windows");
    let (mut a, file) = saved_project(&dir);
    let open = || {
        let mut s = coppercraft_engine::session();
        s.track_document_saves();
        let opened = s.run("project.open", json!({"path": file})).unwrap();
        assert!(opened["recovery"].is_null(), "that work is still open in its window: {opened}");
        s
    };
    let mut b = open();
    let write = |s: &mut coppercraft_engine::Session, text: &str| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": text})).unwrap();
        autosave::write(s).unwrap()
    };
    let (of_a, of_b) = (write(&mut a, "A"), write(&mut b, "B"));
    assert_ne!(of_a, of_b);
    let mut c = open();
    c.run("project.recover", json!({"discard": true})).unwrap();
    assert!(c.run("project.recover", json!({})).is_err());
    assert!(of_a.exists() && of_b.exists(), "neither is C's to throw away");
    a.run("project.save", json!({})).unwrap();
    assert!(!of_a.exists() && of_b.exists(), "A's save is of A's work only");
    assert_eq!(write(&mut b, "B again"), of_b, "B keeps its place");
    write(&mut a, "A again");

    autosave::let_go(&a);
    autosave::let_go(&b);
    let mut d = offered(&file);
    let mut back = vec![];
    for more in [true, false] {
        let r = d.run("project.recover", json!({})).unwrap();
        assert_eq!(r.get("recovery").is_some(), more, "{r}");
        back.push(d.project.sheets.clone());
    }
    assert!(back.contains(&a.project.sheets) && back.contains(&b.project.sheets));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #1036: work autosaved before another window's save is offered, and said to be older than the
/// files; work that is in the files already is not.
#[test]
fn work_older_than_another_windows_save_is_offered_as_such() {
    older_work_is_offered(true);
    older_work_is_offered(false);
}

/// `fresh`: window A has read what was saved last when it crashes.
fn older_work_is_offered(fresh: bool) {
    let dir = scratch("older-than-files");
    let (mut a, file) = saved_project(&dir);
    let open = || {
        let mut s = coppercraft_engine::session();
        s.track_document_saves();
        let opened = s.run("project.open", json!({"path": file})).unwrap();
        (s, opened["recovery"].clone())
    };
    let edit = |s: &mut coppercraft_engine::Session, text: &str| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": text})).unwrap();
    };
    let (mut b, _) = open();
    edit(&mut b, "Same");
    crash(&b);
    edit(&mut a, "Same");
    a.run("project.save", json!({})).unwrap();
    assert!(open().1.is_null(), "A saved the same work");

    edit(&mut b, "B");
    crash(&b);
    edit(&mut a, "A");
    a.run("project.save", json!({})).unwrap();
    let (mut c, recovery) = open();
    assert_eq!(recovery["older_than_files"], json!(true), "{recovery}");
    assert_eq!(c.project.sheets, a.project.sheets, "the files stay as A saved them until C asks");
    c.run("project.recover", json!({})).unwrap();
    assert_eq!(c.project.sheets, b.project.sheets);
    save_over(&mut c);
    assert!(open().1.is_null(), "the save leaves nothing to offer");

    // Newer work is offered first, whichever window it is from, and the older after it.
    edit(&mut a, "A again");
    autosave::write(&a).unwrap();
    edit(&mut b, "B again");
    crash(&b);
    edit(&mut c, "C");
    c.run("project.save", json!({})).unwrap();
    if fresh {
        a.run("project.open", json!({"path": file})).unwrap();
    }
    edit(&mut a, "A last");
    crash(&a);
    let (mut d, recovery) = open();
    assert!(recovery.is_object() && recovery.get("older_than_files").is_none() == fresh, "{recovery}");
    let next = d.run("project.recover", json!({})).unwrap();
    assert_eq!(d.project.sheets, a.project.sheets);
    assert_eq!(next["recovery"]["older_than_files"], json!(true), "{next}");
    d.run("project.recover", json!({})).unwrap();
    assert_eq!(d.project.sheets, b.project.sheets);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A saved project with the sheets `names`, each with a part of its own.
fn saved_sheets(dir: &Path, names: &[&str]) -> (coppercraft_engine::Session, PathBuf) {
    let mut s = coppercraft_engine::session();
    s.track_document_saves();
    s.unsaved_autosave = dir.join("unsaved/own");
    for name in names {
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
    }
    for (sheet, name) in names.iter().enumerate() {
        let d = format!("PART_{name}");
        s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": d})).unwrap();
    }
    let file = dir.join("project/Board.ccprj");
    s.run("project.save", json!({"path": file})).unwrap();
    (s, file)
}

/// A saved project with sheets A, B and C, each with a part of its own.
fn three_sheets(dir: &Path) -> (coppercraft_engine::Session, PathBuf) {
    saved_sheets(dir, &["A", "B", "C"])
}

/// What somebody else did to the files on disk while the autosave waited, and the files they
/// changed or added.
fn theirs(file: &Path, what: &str) -> Vec<String> {
    let dir = file.parent().unwrap();
    match what {
        "renamed" => {
            let mut b = coppercraft_engine::session();
            b.run("project.open", json!({"path": file})).unwrap();
            b.run("sch.sheet.set", json!({"sheet": 1, "name": "Beta"})).unwrap();
            b.run("project.save", json!({})).unwrap();
            vec!["B.ccsch".to_string()]
        }
        "moved" => {
            std::fs::rename(dir.join("B.ccsch"), dir.join("Beta.ccsch")).unwrap();
            let header = std::fs::read_to_string(file).unwrap();
            assert!(header.contains("\"B.ccsch\""), "{header}");
            std::fs::write(file, header.replace("\"B.ccsch\"", "\"Beta.ccsch\"")).unwrap();
            vec!["Beta.ccsch".to_string(), "Board.ccprj".to_string()]
        }
        "added" => {
            let mut b = coppercraft_engine::session();
            b.run("project.open", json!({"path": file})).unwrap();
            b.run("sch.sheet.add", json!({"name": "X"})).unwrap();
            let x = b.project.sheets.pop().unwrap();
            b.project.sheets.insert(1, x);
            b.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "PART_X"})).unwrap();
            b.run("project.save", json!({})).unwrap();
            vec!["Board.ccprj".to_string(), "X.ccsch".to_string()]
        }
        "removed" => {
            let mut b = coppercraft_engine::session();
            b.run("project.open", json!({"path": file})).unwrap();
            b.run("sch.sheet.remove", json!({"sheet": "A"})).unwrap();
            b.run("project.save", json!({})).unwrap();
            vec!["Board.ccprj".to_string()]
        }
        "reversed" => {
            let mut b = coppercraft_engine::session();
            b.run("project.open", json!({"path": file})).unwrap();
            b.project.sheets.reverse();
            b.run("project.save", json!({})).unwrap();
            vec!["Board.ccprj".to_string()]
        }
        _ => unreachable!(),
    }
}

/// A sheet file and the parts on it.
fn sheet_parts(text: &str) -> (u64, Vec<String>) {
    let sheet = coppercraft_model::file::read_sheet(text).unwrap();
    let parts = sheet.items.iter().filter_map(|i| if let coppercraft_model::sch::Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None }).collect();
    (sheet.id.0, parts)
}

/// The sheet files the `.ccprj` at `file` lists, by sheet id.
fn listed_sheets(file: &Path) -> Vec<(u64, String)> {
    let text = std::fs::read_to_string(file).unwrap();
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| v.get("sheet").cloned()).filter_map(|s| Some((s["id"].as_u64()?, s["path"].as_str()?.to_string()))).collect()
}

/// The sheet `id` is in its file in `listed`, with the parts `want` and none of `other`.
fn check_sheet(listed: &[(u64, String)], folder: &Path, at: &str, id: u64, want: &[&str], other: &[&str]) {
    let (_, path) = listed.iter().find(|e| e.0 == id).unwrap_or_else(|| panic!("{at}: no file for sheet {id}: {listed:?}"));
    let text = std::fs::read_to_string(folder.join(path)).unwrap();
    let (own, parts) = sheet_parts(&text);
    assert_eq!(own, id, "{at}: {id} is in {path}, which holds {own}");
    for p in want {
        assert!(parts.iter().any(|q| q.as_str() == *p), "{at}: sheet {id} lacks {p}: {parts:?}");
    }
    for p in other {
        assert!(parts.iter().all(|q| q.as_str() != *p), "{at}: sheet {id} holds {p}: {parts:?}");
    }
}

/// No sheet in `listed` holds parts of both A and B, and what was only in the autosave is in one.
fn check_unmixed(listed: &[(u64, String)], folder: &Path, at: &str) {
    let mut all = std::collections::BTreeSet::new();
    for (id, path) in listed {
        let (own, parts) = sheet_parts(&std::fs::read_to_string(folder.join(path)).unwrap());
        assert_eq!(own, *id, "{at}: {id} is in {path}, which holds {own}");
        let of = |x: &str| parts.iter().any(|p| p.starts_with(x));
        assert!(!(of("PART_A") && of("PART_B")), "{at}: {path} holds parts of two sheets: {parts:?}");
        all.extend(parts);
    }
    for p in ["PART_A2", "PART_B2"] {
        assert!(all.contains(p), "{at}: {p} is lost: {all:?}");
    }
}

/// #1191: recovering an autosave after sheets were renamed, moved, added, removed or reordered on
/// disk puts each in its own file by id, and names the files newer than the autosave.
#[test]
fn a_recovery_matches_sheets_to_their_files_by_id() {
    for what in ["renamed", "moved", "added", "removed", "reversed"] {
        let dir = scratch(&format!("ids-{what}"));
        let (mut s, file) = three_sheets(&dir);
        let ids = [s.project.sheets[0].id.0, s.project.sheets[1].id.0, s.project.sheets[2].id.0];
        s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["20mm", "10mm"], "designator": "PART_B2"})).unwrap();
        crash(&s);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let newer = theirs(&file, what);
        let mut again = coppercraft_engine::session();
        again.track_document_saves();
        let opened = again.run("project.open", json!({"path": file})).unwrap();
        assert_eq!(opened["recovery"]["older_than_files"], json!(true), "{what}: {opened}");
        assert_eq!(opened["recovery"]["newer"], json!(newer), "{what}: {opened}");
        let recovered = again.run("project.recover", json!({})).unwrap();
        assert_eq!(recovered["newer"], json!(newer), "{what}: {recovered}");
        let e = again.run("project.save", json!({})).unwrap_err().to_string();
        assert!(newer.iter().any(|f| e.contains(f)), "{what}: {e}");
        let beta = std::fs::read(file.with_file_name("Beta.ccsch")).ok();
        again.run("project.save", json!({"overwrite": true})).unwrap();
        assert_eq!(std::fs::read(file.with_file_name("Beta.ccsch")).ok(), beta, "{what}: a file never read stays");

        let listed = listed_sheets(&file);
        let mut seen = std::collections::BTreeSet::new();
        for (id, _) in &listed {
            assert!(seen.insert(*id), "{what}: sheet {id} is listed twice: {listed:?}");
        }
        let check = |id: u64, want: &[&str], other: &[&str]| {
            let (_, path) = listed.iter().find(|e| e.0 == id).unwrap_or_else(|| panic!("{what}: no file for sheet {id}: {listed:?}"));
            let text = std::fs::read_to_string(file.parent().unwrap().join(path)).unwrap();
            let (own, parts) = sheet_parts(&text);
            assert_eq!(own, id, "{what}: {id} is in {path}, which holds {own}");
            for p in want {
                assert!(parts.iter().any(|q| q.as_str() == *p), "{what}: sheet {id} lacks {p}: {parts:?}");
            }
            for p in other {
                assert!(parts.iter().all(|q| q.as_str() != *p), "{what}: sheet {id} holds {p}: {parts:?}");
            }
        };
        check(ids[0], &["PART_A"], &["PART_B", "PART_B2", "PART_C", "PART_X"]);
        // A sheet in a file never read counts as theirs, whatever its id: ours goes beside it with a new one.
        let b = again.project.sheets[1].id.0;
        assert_eq!(b == ids[1], what != "moved", "{what}: {listed:?}");
        check(b, &["PART_B", "PART_B2"], &["PART_A", "PART_C", "PART_X"]);
        check(ids[2], &["PART_C"], &["PART_A", "PART_B", "PART_B2", "PART_X"]);
        let extra: Vec<(u64, &String)> = listed.iter().filter(|(id, _)| ![ids[0], b, ids[1], ids[2]].contains(id)).map(|(id, path)| (*id, path)).collect();
        assert_eq!(extra.len(), if what == "added" { 1 } else { 0 }, "{what}: {listed:?}");
        for (id, path) in extra {
            let text = std::fs::read_to_string(file.parent().unwrap().join(path)).unwrap();
            let (own, parts) = sheet_parts(&text);
            assert_eq!(own, id, "{what}: {path} holds sheet {own}");
            assert_eq!(parts, vec!["PART_X".to_string()], "{what}: sheet {id} holds {parts:?}");
        }
        coppercraft_model::file::open(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// #1191: recovering an autosave after its sheet files swapped names, or a new sheet took one's
/// file name, never puts one sheet into another's file: the files on disk stay as they were left,
/// what was recovered goes beside them, and the files newer than the autosave are named.
#[test]
fn recovering_after_files_change_places_saves_each_sheet_to_its_own_file() {
    // Two files swap names.
    let dir = scratch("swap-files");
    let (mut s, file) = saved_sheets(&dir, &["A", "B"]);
    let ids = [s.project.sheets[0].id.0, s.project.sheets[1].id.0];
    for (sheet, d) in [(0, "PART_A2"), (1, "PART_B2")] {
        s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["20mm", "10mm"], "designator": d})).unwrap();
    }
    crash(&s);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let folder = file.parent().unwrap();
    std::fs::rename(folder.join("A.ccsch"), folder.join("tmp.ccsch")).unwrap();
    std::fs::rename(folder.join("B.ccsch"), folder.join("A.ccsch")).unwrap();
    std::fs::rename(folder.join("tmp.ccsch"), folder.join("B.ccsch")).unwrap();
    let header = std::fs::read_to_string(&file).unwrap();
    let swapped = header.replace("\"A.ccsch\"", "\"tmp.ccsch\"").replace("\"B.ccsch\"", "\"A.ccsch\"").replace("\"tmp.ccsch\"", "\"B.ccsch\"");
    std::fs::write(&file, swapped).unwrap();

    let mut again = coppercraft_engine::session();
    again.track_document_saves();
    let opened = again.run("project.open", json!({"path": file})).unwrap();
    let newer = json!(["A.ccsch", "B.ccsch", "Board.ccprj"]);
    assert_eq!(opened["recovery"]["older_than_files"], json!(true), "{opened}");
    assert_eq!(opened["recovery"]["newer"], newer, "{opened}");
    let recovered = again.run("project.recover", json!({})).unwrap();
    assert_eq!(recovered["newer"], newer, "{recovered}");
    again.run("project.save", json!({"overwrite": true})).unwrap();
    let listed = listed_sheets(&file);
    check_unmixed(&listed, folder, "swapped");
    check_sheet(&listed, folder, "swapped", ids[0], &["PART_A"], &["PART_B", "PART_B2"]);
    check_sheet(&listed, folder, "swapped", ids[1], &["PART_B"], &["PART_A", "PART_A2"]);
    coppercraft_model::file::open(&file).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    // A new sheet takes the first one's file name.
    let dir = scratch("taken-name");
    let (mut s, file) = saved_sheets(&dir, &["A", "B"]);
    let ids = [s.project.sheets[0].id.0, s.project.sheets[1].id.0];
    for (sheet, d) in [(0, "PART_A2"), (1, "PART_B2")] {
        s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["20mm", "10mm"], "designator": d})).unwrap();
    }
    crash(&s);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let folder = file.parent().unwrap();
    std::fs::rename(folder.join("A.ccsch"), folder.join("Core.ccsch")).unwrap();
    let header = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, header.replace("\"A.ccsch\"", "\"Core.ccsch\"")).unwrap();
    let mut other = coppercraft_engine::session();
    other.run("project.open", json!({"path": file})).unwrap();
    other.run("sch.sheet.add", json!({"name": "A"})).unwrap();
    let new_id = other.project.sheets.last().unwrap().id.0;
    other.run("project.save", json!({})).unwrap();
    assert!(folder.join("A.ccsch").is_file(), "the new sheet took the first one's file name");

    let mut again = coppercraft_engine::session();
    again.track_document_saves();
    let opened = again.run("project.open", json!({"path": file})).unwrap();
    let newer = json!(["A.ccsch", "Board.ccprj", "Core.ccsch"]);
    assert_eq!(opened["recovery"]["older_than_files"], json!(true), "{opened}");
    assert_eq!(opened["recovery"]["newer"], newer, "{opened}");
    let recovered = again.run("project.recover", json!({})).unwrap();
    assert_eq!(recovered["newer"], newer, "{recovered}");
    again.run("project.save", json!({"overwrite": true})).unwrap();
    let listed = listed_sheets(&file);
    check_unmixed(&listed, folder, "taken");
    check_sheet(&listed, folder, "taken", ids[0], &["PART_A"], &["PART_B", "PART_B2"]);
    check_sheet(&listed, folder, "taken", ids[1], &["PART_B"], &["PART_A", "PART_A2"]);
    let (_, path) = listed.iter().find(|e| e.0 == new_id).unwrap_or_else(|| panic!("no file for the new sheet {new_id}: {listed:?}"));
    assert_eq!(sheet_parts(&std::fs::read_to_string(folder.join(path)).unwrap()).1, Vec::<String>::new(), "the new sheet stays as it was");
    coppercraft_model::file::open(&file).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Recovering when the saved project cannot be read keeps its documents marked as changed, and
/// discarding is refused instead of taking them for ones that were never saved.
#[test]
fn discarding_a_recovery_whose_saved_file_cannot_be_read_is_refused() {
    let dir = scratch("unreadable-saved");
    let (mut s, file) = saved_project(&dir);
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Unsaved"})).unwrap();
    crash(&s);
    std::fs::write(&file, "not a project").unwrap();

    let mut again = coppercraft_engine::session();
    again.track_document_saves();
    again.run("project.recover", json!({"path": file})).unwrap();
    let recovered = again.project.clone();
    let e = again.run("project.discard_changes", json!({"documents": ["Main"], "remove_unsaved": true})).unwrap_err().to_string();
    assert!(e.contains("cannot be read") && e.contains("Save to keep what is open here"), "{e}");
    assert_eq!(again.project, recovered, "the sheets stay");
    assert_eq!(again.document_changes().sheets, [true]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A readable saved project still puts the recovered documents back when their changes are discarded.
#[test]
fn discarding_a_recovery_with_a_readable_saved_file_still_works() {
    let dir = scratch("readable-saved");
    let (mut s, file) = saved_project(&dir);
    let saved = s.project.sheets.clone();
    s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Unsaved"})).unwrap();
    crash(&s);

    let mut again = coppercraft_engine::session();
    again.track_document_saves();
    again.run("project.recover", json!({"path": file})).unwrap();
    assert_ne!(again.project.sheets, saved);
    again.run("project.discard_changes", json!({"documents": ["Main"]})).unwrap();
    assert_eq!(again.project.sheets, saved);
    assert_eq!(again.document_changes().sheets, [false]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder let go of is free at once, also while the program is starting another one (git, curl),
/// which for a moment has the lock file open too.
#[test]
fn a_folder_let_go_of_is_offered_while_other_programs_start() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = scratch("starting");
    let (mut s, file) = saved_project(&dir);
    let done = AtomicBool::new(false);
    std::thread::scope(|t| {
        for _ in 0..4 {
            t.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let _ = std::process::Command::new("git").arg("--version").output();
                }
            });
        }
        s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "Lost"})).unwrap();
        let other = coppercraft_engine::session();
        let missed = (0..500)
            .filter(|_| {
                autosave::write(&s).unwrap();
                autosave::let_go(&s);
                autosave::pending(&other, Some(&file)).is_none() || autosave::pending(&other, Some(&file)).is_none()
            })
            .count();
        done.store(true, Ordering::Relaxed);
        assert_eq!(missed, 0, "of 500");
    });
    let _ = std::fs::remove_dir_all(&dir);
}
