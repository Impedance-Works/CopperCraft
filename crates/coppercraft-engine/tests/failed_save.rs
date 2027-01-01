//! A save that fails leaves the project on disk as it was, and Save can be pressed again (#1128).

use coppercraft_engine::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::temp_project::{run, temp};

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()).map(|p| (p.clone(), std::fs::read(&p).unwrap())).collect()
}

/// Until it is dropped, `file` cannot be written: a folder has the name of its temporary file.
struct Locked(PathBuf);

fn lock(file: &Path) -> Locked {
    let tmp = file.with_file_name(format!(".{}.tmp{}", file.file_name().unwrap().to_string_lossy(), std::process::id()));
    std::fs::create_dir(&tmp).unwrap();
    Locked(tmp)
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn design(dir: &Path) -> (Session, PathBuf) {
    let file = dir.join("p.ccprj");
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "pcb.board.add", json!({"name": "Board"}));
    run(&mut s, "project.save", json!({"path": file}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["100mm", "100mm"], "designator": "R1"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]}));
    (s, file)
}

/// The library is written with the design: when it cannot be, the design is not either.
#[test]
fn a_failed_save_changes_nothing_and_blames_nobody() {
    for name in ["Main.ccsch", "Board.ccpcb", "p.cclib", "p.ccprj"] {
        let dir = temp("each");
        let (mut s, file) = design(&dir.0);
        let (old, project) = (files(&dir.0), s.project.clone());
        let locked = lock(&dir.0.join(name));
        for _ in 0..2 {
            let e = s.run("project.save", json!({})).unwrap_err().to_string();
            assert!(e.contains(&format!("cannot write {name}: ")) && e.contains("Nothing was saved"), "{name}: {e}");
            assert!(files(&dir.0) == old, "{name}");
            assert!(s.dirty && s.project == project, "{name}");
        }
        drop(locked);
        // A change by another program in between is still noticed.
        let sheet = dir.0.join("Main.ccsch");
        std::fs::write(&sheet, [&old[&sheet][..], b"\n"].concat()).unwrap();
        let e = s.run("project.save", json!({})).unwrap_err().to_string();
        assert!(e.contains("Main.ccsch changed on disk"), "{name}: {e}");
        std::fs::write(&sheet, &old[&sheet]).unwrap();
        run(&mut s, "project.save", json!({}));
        assert!(!s.dirty);
        let mut back = coppercraft_engine::session();
        run(&mut back, "project.open", json!({"path": file}));
        assert_eq!((&back.project.sheets, &back.project.boards, &back.project.libraries), (&s.project.sheets, &s.project.boards, &s.project.libraries), "{name}");
        assert!(dir.0.join("p.cclib").is_file() && s.project.libraries.len() == 1);
    }
}

#[test]
fn a_failed_first_save_leaves_the_project_untitled_and_no_files() {
    let dir = temp("first");
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    let (name, file) = (s.project.name.clone(), dir.0.join("mine.ccprj"));
    let locked = lock(&file);
    s.run("project.save", json!({"path": file})).unwrap_err();
    assert_eq!((&s.project.name, &s.path), (&name, &None));
    assert!(files(&dir.0).is_empty());
    drop(locked);
    run(&mut s, "project.save", json!({"path": file}));
    assert_eq!(s.project.name, "mine");
}

#[test]
fn a_project_opens_without_its_logo_and_pictures_and_says_so() {
    let dir = temp("pictures");
    let (mut s, file) = design(&dir.0);
    let png = dir.0.join("in.png");
    // The header of a PNG of 2 by 1 pixels.
    std::fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x01\x08\x02\0\0\0").unwrap();
    run(&mut s, "project.logo", json!({"path": png}));
    run(&mut s, "sch.place.drawing_tools.graphic", json!({"sheet": 0, "path": png, "a": ["1000mil", "1000mil"], "width": "40mm"}));
    run(&mut s, "project.save", json!({}));
    std::fs::remove_file(dir.0.join("logo.png")).unwrap();
    std::fs::remove_dir_all(dir.0.join("images")).unwrap();
    let mut s = coppercraft_engine::session();
    let warnings = |r: &Value| r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect::<Vec<_>>();
    let said = warnings(&run(&mut s, "project.open", json!({"path": file})));
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().any(|w| w.contains("logo.png") && w.contains("project.logo")) && said.iter().any(|w| w.contains("a picture on Main is missing (images/")), "{said:?}");
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "10mm"]}));
    run(&mut s, "project.save", json!({}));
    assert_eq!(warnings(&run(&mut s, "project.open", json!({"path": file}))), said, "a save keeps them named");
    // Without the logo for good.
    run(&mut s, "project.logo", json!({"clear": true}));
    run(&mut s, "project.save", json!({}));
    assert_eq!(warnings(&run(&mut s, "project.open", json!({"path": file}))).len(), 1);
}

/// #1128: a Save As or a copy writes its library with the rest, or nothing, and can be done again.
#[test]
fn a_failed_save_elsewhere_writes_nothing_and_works_the_next_time() {
    let a = temp("elsewhere-from");
    let (mut s, file) = design(&a.0);
    run(&mut s, "project.save", json!({}));
    // A footprint that no part names comes along in the same library.
    let own = a.0.join("p.cclib");
    let mut c = coppercraft_parts::cclib::read(&own).unwrap();
    let mut alone = c.parts[0].footprint.clone();
    alone.name = "ALONE".into();
    c.footprints.push(alone);
    coppercraft_parts::cclib::write(&own, &c.parts, &c.footprints).unwrap();
    run(&mut s, "project.open", json!({"path": file}));
    let original = files(&a.0);
    for command in ["project.save_copy", "project.save_as"] {
        for name in ["q.cclib", "q.ccprj"] {
            let b = temp("elsewhere-to");
            let to = b.0.join("q.ccprj");
            let (project, path) = (s.project.clone(), s.path.clone());
            let locked = lock(&b.0.join(name));
            for _ in 0..2 {
                let e = s.run(command, json!({"path": to})).unwrap_err().to_string();
                assert!(e.contains(&format!("cannot write {name}: ")) && e.contains("Nothing was saved"), "{command} {name}: {e}");
                assert!(files(&b.0).is_empty(), "{command} {name}: {:?}", files(&b.0).keys());
                assert!(s.project == project && s.path == path, "{command} {name}");
                assert_eq!(s.changed_on_disk(), Vec::<String>::new());
            }
            drop(locked);
            run(&mut s, command, json!({"path": to}));
            let lib = coppercraft_parts::cclib::read(&b.0.join("q.cclib")).unwrap();
            assert!(lib.parts.iter().any(|p| p.id == "RES-0603") && lib.footprints.iter().any(|f| f.name == "ALONE"), "{command} {name}");
            let mut back = coppercraft_engine::session();
            run(&mut back, "project.open", json!({"path": to}));
            let own: Vec<&str> = back.project.libraries.iter().filter(|l| l.name == "project").map(|l| l.path.as_str()).collect();
            assert_eq!(own, ["q.cclib"], "{command} {name}");
            run(&mut s, "project.open", json!({"path": file}));
        }
    }
    assert!(files(&a.0) == original);
}

/// #1205: a save killed while it replaces the `.ccprj` leaves only a hidden old copy, named on
/// open and put back only when asked.
#[test]
fn a_missing_project_left_as_a_hidden_copy_is_named_and_restored_on_request() {
    let dir = temp("hidden-copy");
    let (s, file) = design(&dir.0);
    let hidden = dir.0.join(format!(".p.ccprj.old{}", std::process::id()));
    std::fs::rename(&file, &hidden).unwrap();
    let mut open = coppercraft_engine::session();
    for path in [file.clone(), dir.0.clone()] {
        let said = open.run("project.open", json!({"path": path})).unwrap_err().to_string();
        assert!(said.contains(&format!(".p.ccprj.old{}", std::process::id())) && said.contains("restore"), "{said}");
        assert!(!file.exists() && hidden.exists(), "opening restores nothing by itself");
    }
    run(&mut open, "project.open", json!({"path": file, "restore": true}));
    assert!(file.is_file() && !hidden.exists());
    assert_eq!((open.project.sheets.len(), open.project.boards.len()), (s.project.sheets.len(), s.project.boards.len()));
    // A hidden copy beside a file that is there replaces nothing.
    let bytes = std::fs::read(&file).unwrap();
    let extra = dir.0.join(".p.ccprj.old777");
    std::fs::write(&extra, "not the project").unwrap();
    run(&mut open, "project.open", json!({"path": dir.0, "restore": true}));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    assert!(extra.is_file());
}

/// #1205: a project opened without its logo does not take the logo of the project it is saved
/// over, and still warns that its logo is missing.
#[test]
fn a_project_without_its_logo_does_not_take_the_logo_it_is_saved_over() {
    let a = temp("logo-missing-from");
    let (mut s, file) = design(&a.0);
    let png = a.0.join("in.png");
    std::fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x01\x08\x02\0\0\0").unwrap();
    run(&mut s, "project.logo", json!({"path": png}));
    run(&mut s, "project.save", json!({}));
    std::fs::remove_file(a.0.join("logo.png")).unwrap();
    let mut bare = coppercraft_engine::session();
    let said = run(&mut bare, "project.open", json!({"path": file}));
    assert!(said["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("logo.png")), "{said}");
    let b = temp("logo-missing-to");
    let (mut other, to) = design(&b.0);
    run(&mut other, "project.logo", json!({"path": png}));
    run(&mut other, "project.save", json!({}));
    assert!(b.0.join("logo.png").is_file());
    run(&mut bare, "project.save_as", json!({"path": to, "overwrite": true}));
    assert!(!b.0.join("logo.png").exists(), "the other project's logo must not become ours");
    let mut back = coppercraft_engine::session();
    let said = run(&mut back, "project.open", json!({"path": to}));
    let warnings: Vec<&str> = said["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(warnings.iter().any(|w| w.contains("logo.png") && w.contains("project.logo")), "{warnings:?}");
}

/// A logo replaced by another window changes no other project file, and a save here must see it.
#[test]
fn a_logo_changed_by_another_window_is_seen_and_saved_over_only_when_asked() {
    let dir = temp("logo-change");
    let (mut a, file) = design(&dir.0);
    let png = |tail: u8| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x01\x08\x02\0\0\0".to_vec();
        b.push(tail);
        b
    };
    let one = dir.0.join("one.png");
    let two = dir.0.join("two.png");
    std::fs::write(&one, png(1)).unwrap();
    std::fs::write(&two, png(2)).unwrap();
    run(&mut a, "project.logo", json!({"path": one}));
    run(&mut a, "project.save", json!({}));
    let mut b = coppercraft_engine::session();
    run(&mut b, "project.open", json!({"path": file}));
    run(&mut b, "project.logo", json!({"path": two}));
    run(&mut b, "project.save", json!({}));
    assert_eq!(std::fs::read(dir.0.join("logo.png")).unwrap(), png(2));
    assert_eq!(a.changed_on_disk(), vec!["logo.png".to_string()]);
    let e = a.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("logo.png") && e.contains("changed on disk"), "{e}");
    run(&mut a, "project.save", json!({"overwrite": true}));
    assert_eq!(std::fs::read(dir.0.join("logo.png")).unwrap(), png(1));
    std::fs::remove_dir_all(&dir.0).ok();
}
