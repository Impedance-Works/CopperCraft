//! A project that goes to another computer with what was sent to Altium: the records of the exports
//! are beside it, and say what is ours there too.

use super::*;
use super::named::{begun, find, on_sheet, send};
use super::rounds::{in_altium, labels, no_id_twice, relabel, revalue, value};
use coppercraft_model::sch;
use std::path::Path;

const RELOAD: &str = "project.reload_altium";

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() { copy_dir(&e.path(), &to) } else { std::fs::copy(e.path(), to).map(drop).unwrap() }
    }
}

/// The project folder on a computer that never saw it, and `file` of it opened there.
fn colleague(dir: &Path, file: &str) -> Session {
    _ = std::fs::remove_dir_all(dir.join("two"));
    _ = std::fs::remove_dir_all(dir.join("kept-two"));
    copy_dir(&dir.join("one"), &dir.join("two"));
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(dir.join("kept-two"));
    run(&mut s, "project.open", json!({"path": dir.join("two").join(file)}));
    run(&mut s, "project.find_altium", json!({"source": dir.join("altium/S.PrjPcb")}));
    s
}

/// The project `file` opened again on this computer.
fn opened_at(dir: &Path, file: &str) -> Session {
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(dir.join("kept"));
    run(&mut s, "project.open", json!({"path": dir.join(file)}));
    s
}

fn save(s: &mut Session, dir: &Path) {
    run(s, "project.save", json!({"path": dir.join("one/S.ccprj")}));
}

fn delete_label(s: &mut Session, text: &str) {
    let id = find(s, |k| matches!(k, sch::Kind::NetLabel(l) if l.text == text));
    run(s, "edit.delete", json!({"items": on_sheet(id)}));
}

fn count(s: &Session, text: &str) -> usize {
    labels(s).iter().filter(|l| *l == text).count()
}

fn r9(s: &Session) -> usize {
    s.project.sheets[0].items.iter().filter(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R9")).count()
}

/// Saved and sent here, changed in Altium and loaded there: what Altium changed is one thing, not
/// two, and what was deleted there after it was sent stays deleted.
#[test]
fn what_was_saved_and_sent_is_known_on_another_computer() {
    for sent_first in [false, true] {
        let (mut s, dir) = begun("other-saved");
        super::label(&mut s, 0, 500, 6000, "MINE");
        super::label(&mut s, 0, 500, 7000, "GONE");
        res(&mut s, 0, "R9", 1000, 6000);
        run(&mut s, UPDATE, json!({}));
        if sent_first {
            send(&mut s, &dir);
            save(&mut s, &dir);
        } else {
            save(&mut s, &dir);
            send(&mut s, &dir);
        }
        in_altium(&dir, |d| {
            relabel(d, "MINE", "THEIRS");
            revalue(d, "R1", "25M");
        });
        let mut there = colleague(&dir, "S.ccprj");
        delete_label(&mut there, "GONE");
        run(&mut there, RELOAD, json!({"keep": true}));
        assert_eq!((count(&there, "MINE"), count(&there, "THEIRS"), count(&there, "GONE"), r9(&there)), (0, 1, 0, 1), "sent first: {sent_first}");
        assert_eq!(value(&there, "R1"), "25M");
        no_id_twice(&there, "on the other computer");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// Sent, but not in the project that was saved: on another computer it comes in as Altium's. It is
/// not taken for something that was deleted there.
#[test]
fn what_was_sent_and_not_saved_is_not_lost_on_another_computer() {
    let (mut s, dir) = begun("other-unsaved");
    super::label(&mut s, 0, 500, 7000, "SAVED");
    save(&mut s, &dir);
    super::label(&mut s, 0, 500, 6000, "MINE");
    res(&mut s, 0, "R9", 1000, 6000);
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    // Closed without a save, opened and saved with something else.
    let mut s = opened_at(&dir, "one/S.ccprj");
    super::label(&mut s, 0, 500, 8000, "LATER");
    save(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    let mut there = colleague(&dir, "S.ccprj");
    let r = run(&mut there, RELOAD, json!({"keep": true}));
    assert!(r["loaded"].to_string().contains("R9"), "{r}");
    assert_eq!((count(&there, "SAVED"), count(&there, "MINE"), count(&there, "LATER"), r9(&there)), (1, 1, 1, 1), "{r}");
    no_id_twice(&there, "on the other computer");
    _ = std::fs::remove_dir_all(dir);
}

/// The copy of the originals on this computer is damaged and made again from the project: what was
/// kept of each export is still there.
#[test]
fn a_copy_made_again_keeps_what_was_sent() {
    let (mut s, dir) = begun("other-remade");
    super::label(&mut s, 0, 500, 6000, "MINE");
    res(&mut s, 0, "R9", 1000, 6000);
    run(&mut s, UPDATE, json!({}));
    save(&mut s, &dir);
    send(&mut s, &dir);
    let kept = |f: &str| -> Vec<PathBuf> {
        let folders = std::fs::read_dir(dir.join("kept")).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir());
        folders.flat_map(|d| std::fs::read_dir(d).unwrap().flatten().map(|e| e.path())).filter(|p| p.file_name().unwrap().to_string_lossy().ends_with(f)).collect()
    };
    let whole = kept(".z");
    assert_eq!(whole.len(), 1);
    let copy = kept("Main.SchDoc");
    assert_eq!(copy.len(), 1);
    let good = std::fs::read(&copy[0]).unwrap();
    std::fs::write(&copy[0], "damaged").unwrap();
    in_altium(&dir, |d| relabel(d, "MINE", "THEIRS"));
    let mut s = opened_at(&dir, "one/S.ccprj");
    // With the label itself changed there, the answer says that these are the files that were sent.
    run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
    assert_eq!((count(&s, "MINE"), count(&s, "THEIRS")), (0, 1));
    assert!(std::fs::read(&copy[0]).unwrap() == good && whole[0].is_file());
    _ = std::fs::remove_dir_all(dir);
}

/// The project as it was before it was sent, as an older version in git is: what is not in it is in
/// Altium's files, and the list before the load says that the next export takes it out there.
#[test]
fn an_older_version_of_the_project_says_what_the_next_export_removes() {
    let (mut s, dir) = begun("other-older");
    save(&mut s, &dir);
    copy_dir(&dir.join("one"), &dir.join("older"));
    super::label(&mut s, 0, 500, 6000, "MINE");
    res(&mut s, 0, "R7", 1000, 6000);
    run(&mut s, UPDATE, json!({}));
    save(&mut s, &dir);
    send(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    for e in std::fs::read_dir(dir.join("older")).unwrap().flatten().filter(|e| e.path().is_file()) {
        std::fs::copy(e.path(), dir.join("one").join(e.file_name())).unwrap();
    }
    let mut s = opened_at(&dir, "one/S.ccprj");
    let r = run(&mut s, "project.altium_changes", json!({}));
    let rows: Vec<&str> = r["here"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(rows.contains(&"R7 removed (the next export removes it in Altium too)"), "{r:#}");
    assert!(rows.iter().all(|h| !h.contains("removed") || h.ends_with("in Altium too)")), "{r:#}");
    _ = std::fs::remove_dir_all(dir);
}

/// Save refuses two projects in one folder, but a folder can come with them. Each puts only its own
/// exports there, and knows only those as its own.
#[test]
fn two_projects_that_came_in_one_folder_keep_their_own_exports() {
    let (mut s, dir) = begun("other-two-in-one");
    save(&mut s, &dir);
    // By hand: they share their sheets.
    std::fs::copy(dir.join("one/S.ccprj"), dir.join("one/T.ccprj")).unwrap();
    let mut other = opened_at(&dir, "one/T.ccprj");
    run(&mut other, "project.find_altium", json!({"source": dir.join("altium/S.PrjPcb")}));
    super::label(&mut other, 0, 500, 7000, "SECOND");
    super::label(&mut s, 0, 500, 6000, "MINE");
    save(&mut s, &dir);
    send(&mut s, &dir);
    save(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    // MINE is Altium's for the other project, and not something deleted in it.
    run(&mut other, RELOAD, json!({"keep": true}));
    assert_eq!((count(&other, "MINE"), count(&other, "SECOND"), value(&other, "R1").as_str()), (1, 1, "25M"));
    let mut s = opened_at(&dir, "one/S.ccprj");
    run(&mut s, RELOAD, json!({"keep": true}));
    assert_eq!((count(&s, "MINE"), count(&s, "SECOND"), value(&s, "R1").as_str()), (1, 0, "25M"));
    no_id_twice(&s, "two in one folder");
    _ = std::fs::remove_dir_all(dir);
}
