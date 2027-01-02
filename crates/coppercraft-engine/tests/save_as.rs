//! Save As copies the project's own files; the undo history reads as data and steps back several at once.

use coppercraft_engine::Session;
use serde_json::{Value, json};

fn temp(name: &str) -> std::path::PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("coppercraft-engine-{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn led() -> Session {
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    s
}

/// A project folder as people really have them: the project's own files among notes, downloads
/// and private papers (a project saved into Documents or onto the Desktop).
fn busy_folder(s: &mut Session, a: &std::path::Path) {
    s.run("project.save", json!({"path": a.join("LED Board.ccprj")})).unwrap();
    s.run("project.add_template", json!({"kind": "outjob", "name": "JLCPCB"})).unwrap();
    let lib = std::fs::read(a.join("LED Board.cclib")).unwrap();
    std::fs::create_dir_all(a.join("libs")).unwrap();
    std::fs::write(a.join("libs/team.cclib"), &lib).unwrap();
    std::fs::write(a.join("libs/datasheet.pdf"), "pdf").unwrap();
    std::fs::write(a.join("spare.cclib"), &lib).unwrap();
    s.run("library.add", json!({"name": "team", "path": "libs/team.cclib"})).unwrap();
    s.run("project.save", json!({})).unwrap();
    for (file, text) in [
        ("fab.OutJob", "altium job"),
        ("JLCPCB 2-layer.ccrules", "rules"),
        ("templates/Ours.ccsheet", "sheet template"),
        ("templates/readme.txt", "about the templates"),
        ("notes/todo.txt", "order parts"),
        ("notes/deep/more/big.bin", "a large download"),
        ("tax return.pdf", "private"),
        ("Stale.ccsch", "a sheet no project lists"),
        ("Project Outputs/top.gbr", "G04*"),
        (".coppercraft/autosave/x", ""),
    ] {
        std::fs::create_dir_all(a.join(file).parent().unwrap()).unwrap();
        std::fs::write(a.join(file), text).unwrap();
    }
}

/// A library's 3D models live beside it and it names them by path, so they come along with it;
/// other files among them stay and are listed.
#[test]
fn save_as_brings_the_models_its_libraries_name() {
    let (a, b) = (temp("save-as-models-a"), temp("save-as-models-b"));
    let mut s = led();
    s.run("project.save", json!({"path": a.join("p.ccprj")})).unwrap();
    let own = a.join("p.cclib");
    let mut parts = coppercraft_parts::cclib::load(&own).unwrap();
    parts[0].model3d = "models/box.step".into();
    coppercraft_parts::cclib::write(&own, &parts, &[]).unwrap();
    parts[0].model3d = "3d/team.step".into();
    parts[1].model3d = "../secret.step".into();
    std::fs::create_dir_all(a.join("libs/3d")).unwrap();
    coppercraft_parts::cclib::write(&a.join("libs/team.cclib"), &parts, &[]).unwrap();
    std::fs::create_dir_all(a.join("models")).unwrap();
    for f in ["models/box.step", "models/unused.step", "libs/3d/team.step", "secret.step"] {
        std::fs::write(a.join(f), format!("ISO-10303-21; {f}")).unwrap();
    }
    let mut s = coppercraft_engine::session();
    s.run("project.open", json!({"path": a.join("p.ccprj")})).unwrap();
    s.run("library.add", json!({"name": "team", "path": "libs/team.cclib", "use_library": true})).unwrap();
    let out = s.run("project.save_as", json!({"path": b.join("q/q.ccprj")})).unwrap();
    let copy = b.join("q");
    for f in ["models/box.step", "libs/3d/team.step", "libs/team.cclib"] {
        assert_eq!(std::fs::read(copy.join(f)).ok(), std::fs::read(a.join(f)).ok(), "{f}: {out}");
        assert!(copy.join(f).is_file(), "{f}: {out}");
    }
    assert!(!copy.join("models/unused.step").exists() && !copy.join("secret.step").exists());
    assert_eq!(out["left_behind"], json!(["models/unused.step", "secret.step"]), "{out}");
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

fn tree(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.file_name() == ".git" {
            continue;
        }
        if e.path().is_dir() {
            tree(&e.path(), base, out);
        } else {
            out.push(e.path().strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
    out.sort();
}

/// #685: Save As and Save Copy As take the project, its libraries, Output Job and rules files
/// and sheet templates, and nothing else from the old folder; what stays behind is listed.
#[test]
fn save_as_copies_only_the_projects_files_and_lists_what_it_left() {
    for command in ["project.save_as", "project.save_copy"] {
        let (a, b) = (temp("save-as-a"), temp("save-as-b"));
        let mut s = led();
        busy_folder(&mut s, &a);
        let dest = b.join("Copy").join("Blinky.ccprj");
        let out = s.run(command, json!({"path": dest})).unwrap();
        let copy = b.join("Copy");
        let mut got = vec![];
        tree(&copy, &copy, &mut got);
        let sheets: Vec<String> = s.project.sheets.iter().map(|x| format!("{}.ccsch", x.name)).collect();
        let mut want: Vec<String> = [".gitattributes", ".gitignore", "Blinky.cceco", "Blinky.cclib", "Blinky.ccprj", "JLCPCB 2-layer.ccrules", "JLCPCB.ccoutjob", "LED Board.ccpcb", "fab.OutJob", "libs/team.cclib", "spare.cclib", "templates/Ours.ccsheet"].iter().map(|x| x.to_string()).chain(sheets).collect();
        want.sort();
        assert_eq!(got, want, "{command}: {out}");
        assert_eq!(out["left_behind"], json!(["Stale.ccsch", "libs/datasheet.pdf", "notes/", "tax return.pdf", "templates/readme.txt"]), "{command}: {out}");
        assert_eq!(out["left_behind_count"], 5, "{command}: {out}");
        let copied: Vec<String> = out["copied"].as_array().unwrap().iter().map(|c| std::path::Path::new(c.as_str().unwrap()).strip_prefix(copy.canonicalize().unwrap()).unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(copied, [".gitattributes", ".gitignore", "JLCPCB 2-layer.ccrules", "JLCPCB.ccoutjob", "fab.OutJob", "libs/team.cclib", "spare.cclib", "templates/Ours.ccsheet"], "{command}: {out}");
        assert!(copy.join(".git").is_dir() && !out["new_repository"].is_null(), "{out}");
        // The copy opens with its board and its added library.
        let mut again = coppercraft_engine::session();
        again.run("project.open", json!({"path": dest})).unwrap();
        assert_eq!(again.project.boards[0].components.len(), s.project.boards[0].components.len());
        assert!(again.project.libraries.iter().any(|l| l.name == "team" && l.path == "libs/team.cclib"), "{:?}", again.project.libraries);
        // The original is untouched.
        assert!(a.join("LED Board.ccprj").exists() && a.join("notes/todo.txt").exists() && a.join("tax return.pdf").exists());
        if command == "project.save_as" {
            assert_eq!(s.path.as_deref(), Some(dest.as_path()));
            assert!(!s.dirty);
        } else {
            assert_eq!(s.path.as_deref(), Some(a.join("LED Board.ccprj").as_path()));
        }
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }
}

/// A folder with far more in it than the project: the list of what stayed is cut short, with
/// the full count, and nothing below the top folder is read.
#[test]
fn save_as_from_a_crowded_folder_lists_a_capped_count() {
    let (a, b) = (temp("save-as-crowd-a"), temp("save-as-crowd-b"));
    let mut s = coppercraft_engine::session();
    s.run("project.save", json!({"path": a.join("p.ccprj")})).unwrap();
    for n in 0..300 {
        std::fs::write(a.join(format!("photo {n:03}.jpg")), "x").unwrap();
    }
    let out = s.run("project.save_as", json!({"path": b.join("q/q.ccprj")})).unwrap();
    assert_eq!(out["left_behind_count"], 300, "{out}");
    assert_eq!(out["left_behind"].as_array().unwrap().len(), 100);
    assert_eq!(out["copied"].as_array().unwrap().len(), 2, "only the two git settings files: {out}");
    let mut got = vec![];
    tree(&b.join("q"), &b.join("q"), &mut got);
    assert!(got.iter().all(|f| !f.ends_with(".jpg")), "{got:?}");
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn history_lists_changes_and_undo_takes_steps() {
    let mut s = coppercraft_engine::session();
    s.run("project.new", json!({"name": "H"})).unwrap();
    s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
    for x in 0..3 {
        s.run("pcb.place.via", json!({"board": 0, "at": [x * 1_000_000, 0], "diameter": 600_000, "hole": 300_000})).unwrap();
    }
    let h = s.run("edit.history", json!({})).unwrap();
    assert_eq!(h["undo"].as_array().unwrap().len(), 4, "{h}");
    let undone = s.run("edit.undo", json!({"steps": 2})).unwrap();
    assert_eq!(undone["undone"].as_array().unwrap().len(), 2);
    assert_eq!(s.project.boards[0].items.len(), 1);
    let h = s.run("edit.history", json!({})).unwrap();
    assert_eq!((h["undo"].as_array().unwrap().len(), h["redo"].as_array().unwrap().len()), (2, 2), "{h}");
    let e = s.run("edit.redo", json!({"steps": 5})).unwrap_err().to_string();
    assert!(e.contains("only 2 changes can be redone"), "{e}");
    s.run("edit.redo", json!({})).unwrap();
    assert_eq!(s.project.boards[0].items.len(), 2);
    // A plain undo with nothing left is quiet.
    s.run("edit.undo", json!({"steps": 3})).unwrap();
    assert_eq!(s.run("edit.undo", json!({})).unwrap()["undone"], json!([]));
}

/// An Untitled project takes its name from the file, or the folder, it is first saved to; a named one keeps its name.
#[test]
fn untitled_project_is_named_by_its_first_save() {
    let dir = temp("untitled");
    let mut s = coppercraft_engine::session();
    assert_eq!(s.project.name, "Untitled");
    s.run("project.save", json!({"path": dir.join("a").join("rt.ccprj")})).unwrap();
    assert_eq!(s.project.name, "rt");
    assert!(std::fs::read_to_string(dir.join("a").join("rt.ccprj")).unwrap().contains("\"rt\""));
    s.run("project.save_as", json!({"path": dir.join("b").join("other.ccprj")})).unwrap();
    assert_eq!(s.project.name, "rt");

    let mut s = coppercraft_engine::session();
    let r = s.run("project.save", json!({"path": dir.join("Blinky")})).unwrap();
    assert_eq!(s.project.name, "Blinky");
    assert!(r["path"].as_str().unwrap().ends_with("Blinky.ccprj"), "{r}");

    let mut s = coppercraft_engine::session();
    s.run("project.save_as", json!({"path": dir.join("c").join("fresh.ccprj")})).unwrap();
    assert_eq!(s.project.name, "fresh");
    std::fs::remove_dir_all(&dir).ok();
}

/// A Save As that fails part way leaves the open project as it was: its name, libraries and place.
#[test]
fn a_failed_save_as_leaves_the_open_project_alone() {
    let (a, b) = (temp("save-as-fails-a"), temp("save-as-fails-b"));
    let mut s = led();
    s.project.name = "Untitled".into();
    busy_folder(&mut s, &a);
    s.project.name = "Untitled".into();
    let (project, path) = (s.project.clone(), s.path.clone());
    assert!(project.libraries.iter().any(|l| l.name == "project" && l.url.is_empty()), "the case under test");
    // The folder the sheet templates go in is a file there, so the copy stops.
    std::fs::write(b.join("templates"), "in the way").unwrap();
    let e = s.run("project.save_as", json!({"path": b.join("new.ccprj")})).unwrap_err().to_string();
    assert!(e.contains("stopped"), "{e}");
    assert_eq!((&s.project.name, &s.project.libraries, &s.path), (&project.name, &project.libraries, &path));
    assert!(s.project == project);
    s.run("project.save", json!({})).unwrap();
    for d in [a, b] {
        std::fs::remove_dir_all(d).ok();
    }
}

/// Two sessions on one project: the second to save is told, and only `overwrite` replaces the
/// other's work.
#[test]
fn a_save_never_undoes_what_something_else_saved_since() {
    let dir = temp("save-both");
    let file = dir.join("p.ccprj");
    let mut a = led();
    a.run("project.save", json!({"path": file})).unwrap();
    let mut b = coppercraft_engine::session();
    b.run("project.open", json!({"path": file})).unwrap();
    let sheet = |s: &Session| s.project.sheets[0].name.clone();
    let edit = |s: &mut Session, r: &str| s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["200mm", "100mm"], "designator": r})).unwrap();
    edit(&mut b, "R71");
    b.run("project.save", json!({})).unwrap();
    b.run("project.save", json!({})).unwrap();
    edit(&mut a, "R72");
    let on_disk = || std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| (e.file_name(), std::fs::read(e.path()).unwrap())).collect::<std::collections::BTreeMap<_, _>>();
    let before = on_disk();
    for save in [json!({}), json!({"path": file})] {
        let e = a.run("project.save", save).unwrap_err().to_string();
        assert!(e.contains(&format!("{}.ccsch", sheet(&a))) && e.contains("project.open") && e.contains("overwrite"), "{e}");
    }
    assert!(a.run("project.save_as", json!({"path": file})).unwrap_err().to_string().contains("changed on disk"));
    assert_eq!(on_disk(), before, "a refused save writes nothing");
    // A copy elsewhere is no danger to it, and does not make the original's files known.
    a.run("project.save_copy", json!({"path": temp("save-both-copy").join("c.ccprj")})).unwrap();
    assert!(a.run("project.save", json!({})).is_err());
    a.run("project.save", json!({"overwrite": true})).unwrap();
    a.run("project.save", json!({})).unwrap();
    b.run("project.open", json!({"path": file})).unwrap();
    b.run("project.save", json!({})).unwrap();
}

/// Saving over a project file that lists more sheets now keeps them in it, and the refusal names
/// them.
#[test]
fn a_save_over_added_sheets_says_which_it_keeps() {
    let dir = temp("save-over-added");
    let file = dir.join("p.ccprj");
    let mut a = led();
    a.run("project.save", json!({"path": file})).unwrap();
    let mut b = coppercraft_engine::session();
    b.run("project.open", json!({"path": file})).unwrap();
    b.run("sch.sheet.add", json!({"name": "Theirs"})).unwrap();
    b.run("project.save", json!({})).unwrap();
    assert!(dir.join("Theirs.ccsch").is_file());
    a.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["200mm", "100mm"], "designator": "R72"})).unwrap();
    assert_eq!((a.changed_on_disk(), a.fate_on_disk().kept), (vec!["p.ccprj".to_string()], vec!["Theirs.ccsch".to_string()]));
    let e = a.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("keeps Theirs.ccsch in the project") && !e.contains("the files stay"), "{e}");
    a.run("project.save", json!({"overwrite": true})).unwrap();
    assert!(dir.join("Theirs.ccsch").is_file(), "nobody asked to delete it");
    assert!(std::fs::read_to_string(&file).unwrap().contains("Theirs"));
    // With no sheet to take out nothing is said of any.
    let sheet = dir.join(format!("{}.ccsch", a.project.sheets[0].name));
    std::fs::write(&sheet, std::fs::read_to_string(&sheet).unwrap() + "\n").unwrap();
    let e = a.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("changed on disk") && !e.contains("out of the project"), "{e}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A save that could write the design files but not the library writes neither: once the library
/// can be written, the next save goes through.
#[cfg(unix)]
#[test]
fn a_save_that_cannot_write_the_library_writes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp("save-lib-fails");
    let file = dir.join("p.ccprj");
    let mut s = led();
    s.run("project.save", json!({"path": file})).unwrap();
    // The sheet in a folder of its own, so that it can be written where the library cannot.
    let name = format!("{}.ccsch", s.project.sheets[0].name);
    std::fs::create_dir(dir.join("sheets")).unwrap();
    std::fs::rename(dir.join(&name), dir.join("sheets").join(&name)).unwrap();
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace(&name, &format!("sheets/{name}"))).unwrap();
    s.run("project.open", json!({"path": file})).unwrap();
    // The project file edited above is written anew here. A value leaves it as it is, so the
    // sheet and the missing library are all that the next save has to write.
    s.run("project.save", json!({})).unwrap();
    std::fs::remove_file(dir.join("p.cclib")).unwrap();
    s.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "4k7"})).unwrap();
    let mode = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    // Permissions do not stop root.
    let root = std::fs::write(dir.join("try"), "").is_ok();
    let before = std::fs::read(dir.join("sheets").join(&name)).unwrap();
    let failed = s.run("project.save", json!({}));
    mode(0o755);
    if !root {
        let e = failed.unwrap_err().to_string();
        assert!(e.contains("p.cclib"), "{e}");
        assert_eq!(std::fs::read(dir.join("sheets").join(&name)).unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.join("sheets")).unwrap().count(), 1, "nor is a temporary file left");
        assert_eq!(s.changed_on_disk(), Vec::<String>::new());
        s.run("project.save", json!({})).unwrap();
        assert_ne!(std::fs::read(dir.join("sheets").join(&name)).unwrap(), before);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// #583: a part or footprint open from a library that Save As copies saves into the copy, and
/// one from a library outside the project folder still saves where it was. Save Copy As moves nothing.
#[test]
fn save_as_points_open_parts_at_the_copied_library() {
    let (a, b, team) = (temp("save-as-open-a"), temp("save-as-open-b"), temp("save-as-open-team"));
    let mut s = led();
    s.run("project.save", json!({"path": a.join("p.ccprj")})).unwrap();
    let part = |id: &str| {
        let mut p = coppercraft_parts::starter().iter().find(|p| p.id == "RES-0603").unwrap().clone();
        (p.id, p.mpn, p.footprint.name) = (id.into(), String::new(), format!("FP-{id}"));
        p
    };
    std::fs::create_dir_all(a.join("libs")).unwrap();
    let (inside, outside) = (a.join("libs/in.cclib"), team.join("out.cclib"));
    coppercraft_parts::cclib::save(&inside, &[part("IN-1"), part("IN-2")]).unwrap();
    coppercraft_parts::cclib::save(&outside, &[part("OUT-1")]).unwrap();
    for (name, path) in [("in", &inside), ("out", &outside)] {
        s.run("library.add", json!({"name": name, "path": path})).unwrap();
    }
    s.run("project.save", json!({})).unwrap();
    s.run("part.open", json!({"part": "IN-1"})).unwrap();
    s.run("part.open", json!({"part": "OUT-1"})).unwrap();
    s.run("footprint.open", json!({"footprint": "FP-IN-2"})).unwrap();
    s.run("part.pin.set", json!({"part": "IN-1", "pin": "1", "name": "IN"})).unwrap();
    s.run("part.pin.set", json!({"part": "OUT-1", "pin": "1", "name": "OUT"})).unwrap();
    s.run("part.pad.set", json!({"part": "footprint:FP-IN-2", "pad": "1", "at": ["-3mm", 0]})).unwrap();
    let files = s.part_files.clone();
    s.run("project.save_copy", json!({"path": b.join("copy/copy.ccprj")})).unwrap();
    assert_eq!(s.part_files, files, "the original stays open");

    let before = std::fs::read(&inside).unwrap();
    s.run("project.save_as", json!({"path": b.join("q/q.ccprj")})).unwrap();
    s.run("part.save", json!({"part": "IN-1"})).unwrap();
    s.run("footprint.save", json!({"footprint": "FP-IN-2"})).unwrap();
    s.run("part.save", json!({"part": "OUT-1"})).unwrap();
    assert_eq!(std::fs::read(&inside).unwrap(), before, "the old folder is left alone");
    let load = |f: &std::path::Path| coppercraft_parts::cclib::load(f).unwrap();
    let copy = load(&b.join("q/libs/in.cclib"));
    let get = |id: &str| copy.iter().find(|p| p.id == id).unwrap();
    assert_eq!(get("IN-1").symbol.pins[0].name, "IN");
    assert_eq!(get("IN-2").footprint, s.editing[2].footprint);
    assert_eq!(load(&outside)[0].symbol.pins[0].name, "OUT");
    assert_eq!(s.library.get("IN-1").unwrap().symbol.pins[0].name, "IN", "the open project reads the copy");
    for dir in [a, b, team] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn saving_under_another_name_replaces_the_project_library_pin() {
    let (a, b) = (temp("own-pin-a"), temp("own-pin-b"));
    let mut s = led();
    s.run("project.save", json!({"path": a.join("old.ccprj")})).unwrap();
    let own = |s: &Session| s.project.libraries.iter().filter(|l| l.name == "project" && l.url.is_empty()).map(|l| l.path.clone()).collect::<Vec<_>>();
    assert_eq!(own(&s), ["old.cclib"]);
    s.run("project.save", json!({"path": b.join("new.ccprj")})).unwrap();
    assert_eq!(own(&s), ["new.cclib"]);
    let mut again = coppercraft_engine::session();
    again.run("project.open", json!({"path": b.join("new.ccprj")})).unwrap();
    assert_eq!(own(&again), ["new.cclib"]);
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

/// #900: undo and redo after Save As keep the library of the project that is open now.
#[test]
fn undo_after_save_as_keeps_the_new_projects_library() {
    let (a, b) = (temp("save-as-undo-a"), temp("save-as-undo-b"));
    let mut s = led();
    s.run("project.save", json!({"path": a.join("old.ccprj")})).unwrap();
    for text in ["One", "Two"] {
        s.run("sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": text})).unwrap();
    }
    s.undo().unwrap();
    s.run("project.save_copy", json!({"path": b.join("copy/copy.ccprj")})).unwrap();
    let own = |s: &Session| s.project.libraries.iter().map(|l| l.path.clone()).collect::<Vec<_>>();
    s.undo().unwrap();
    assert_eq!(own(&s), ["old.cclib"], "Save Copy As leaves the history alone");
    s.redo().unwrap();

    s.run("project.save_as", json!({"path": b.join("new/new.ccprj")})).unwrap();
    s.undo().unwrap();
    assert_eq!(own(&s), ["new.cclib"]);
    s.redo().unwrap();
    s.redo().unwrap();
    assert_eq!(own(&s), ["new.cclib"]);
    for dir in [a, b] {
        let _ = std::fs::remove_dir_all(dir);
    }
}
