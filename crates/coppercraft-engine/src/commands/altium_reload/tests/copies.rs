//! The compressed copies of the Altium files beside a project.

use super::*;
use coppercraft_altium::ole::Compound;
use std::collections::BTreeMap;

mod others;
mod review;

const FILES: [&str; 3] = ["L.PrjPcb", "Main.SchDoc", "Board.PcbDoc"];

fn bytes(dir: &Path) -> Vec<Vec<u8>> {
    FILES.iter().map(|f| std::fs::read(dir.join(f)).unwrap()).collect()
}

/// All that the exported files hold. Where an export adds a storage, the file has the time of that
/// too, so its bytes are not the same twice.
fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![("L.PrjPcb".to_string(), std::fs::read(dir.join("L.PrjPcb")).unwrap())];
    for f in &FILES[1..] {
        let file = Compound::read(&dir.join(f)).unwrap();
        out.extend(file.storages.iter().map(|s| (format!("{f} {s}"), vec![])));
        out.extend(file.streams.into_iter().map(|s| (format!("{f} {}", s.path), s.data)));
    }
    out
}

/// The copies in the project folder `cc`: name and contents.
fn copies(cc: &Path) -> BTreeMap<String, Vec<u8>> {
    let all = std::fs::read_dir(cc.join("altium-originals")).into_iter().flatten().flatten();
    all.map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).filter(|(n, _)| n.ends_with(".gz") && !n.starts_with("export-")).collect()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() { copy_dir(&e.path(), &to) } else { std::fs::copy(e.path(), to).map(drop).unwrap() }
    }
}

impl Bench {
    fn cc(&self) -> PathBuf {
        self.root.join("cc")
    }

    /// The project opened on a computer that never saw it: `store` is that computer's own.
    fn elsewhere(&self, project: &Path, store: &str) -> Session {
        let mut s = crate::session();
        s.altium_originals = Some(self.root.join(store));
        s.run("project.open", json!({"path": project})).unwrap();
        s
    }

    /// The same, and told where the Altium files are on that computer.
    fn told(&self, project: &Path, store: &str, prj: &Path) -> Session {
        let mut s = self.elsewhere(project, store);
        s.run("project.find_altium", json!({"source": prj})).unwrap();
        s
    }

    /// The project opened, with a via placed here and saved.
    fn with_via(&self) -> Session {
        let mut s = self.open();
        s.run("pcb.place.via", json!({"board": 0, "at": ["50mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.run("project.save", json!({})).unwrap();
        s
    }

    fn altium(&self) -> &Path {
        self.prj.parent().unwrap()
    }
}

fn export(s: &mut Session, dir: &Path, more: Value) -> Result<Value, String> {
    let mut v = more;
    v["dir"] = json!(dir);
    s.run("export.altium", v).map_err(|e| e.to_string())
}

/// With the originals gone, an export from the project alone gives the same bytes as with them:
/// with no edit, with one, and with no place to unpack to.
#[test]
fn the_project_alone_exports_the_same_files() {
    let b = Bench::new("copies-alone");
    drop(b.open());
    let was = bytes(b.altium());
    assert_eq!(copies(&b.cc()).len(), 3);
    let file = b.cc().join("L.ccprj");
    let mut s = b.told(&file, "with", &b.prj);
    place(&mut s, "R2", "25mm", "10mm");
    let r = export(&mut s, &b.root.join("with-out"), json!({})).unwrap();
    assert_eq!(r["started_from"], "originals", "{r}");
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    for store in [Some("other"), None] {
        let mut s = b.elsewhere(&file, "unused");
        s.altium_originals = store.map(|x| b.root.join(x));
        s.run("project.open", json!({"path": file})).unwrap();
        let link = s.project.altium.clone();
        let out = b.root.join(format!("out-{store:?}").replace('"', ""));
        let r = export(&mut s, &out, json!({})).unwrap();
        assert_eq!((&r["warnings"], &r["started_from"], bytes(&out) == was), (&json!([]), &json!("copy"), true), "{r}");
        // Its place is still the original's, and nothing was changed by looking.
        assert!(s.project.altium == link && !s.dirty);
        place(&mut s, "R2", "25mm", "10mm");
        export(&mut s, &out, json!({})).unwrap();
        assert!(bytes(&out) != was);
        assert!(contents(&out) == contents(&b.root.join("with-out")));
    }
}

/// The hashes come from a file anyone can write: one that is none leads nowhere outside the folder.
#[test]
fn only_hashes_are_names_of_copies() {
    let b = Bench::new("copies-names");
    let s = b.open();
    let (dir, file) = (b.cc().join("altium-originals"), b.cc().join("L.ccprj"));
    let text = std::fs::read_to_string(&file).unwrap();
    let hash = s.project.altium.as_ref().unwrap().files["Main.SchDoc"].clone();
    std::fs::write(&file, text.replace(&hash, "../../secret")).unwrap();
    // Outside the folder, and what the design's own file held: neither read nor written.
    let secret = b.root.join("secret.gz");
    std::fs::rename(dir.join(format!("{hash}.gz")), &secret).unwrap();
    let was = std::fs::read(&secret).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&file, "other");
    let e = export(&mut s, &b.root.join("out"), json!({})).unwrap_err();
    assert!(e.contains("no proper hash") && !b.root.join("out").exists(), "{e}");
    let r = s.run("project.save", json!({})).unwrap();
    assert!(r["warnings"][0].as_str().unwrap().contains("Main.SchDoc"), "{r}");
    assert!(std::fs::read(&secret).unwrap() == was && copies(&b.cc()).len() == 2);
}

/// A save only adds copies: those of an earlier state of the Altium files stay, and so does every
/// file someone else put in the folder, whatever its name. Good copies are not written again.
#[test]
fn a_save_removes_nothing_from_the_copies() {
    let b = Bench::new("copies-stay");
    let mut s = b.open();
    let (dir, key) = (b.cc().join("altium-originals"), "a".repeat(24));
    for n in [format!("{}.gz", "a".repeat(64)), "notes.txt".into(), "export-notes.json".into(), format!("export-{key}-{key}.json")] {
        std::fs::write(dir.join(n), "{}").unwrap();
    }
    let all = || -> BTreeMap<String, (Vec<u8>, std::time::SystemTime)> {
        let of = |e: std::fs::DirEntry| (e.file_name().to_string_lossy().into_owned(), (std::fs::read(e.path()).unwrap(), e.metadata().unwrap().modified().unwrap()));
        std::fs::read_dir(&dir).unwrap().flatten().map(of).collect()
    };
    let mut was = all();
    for x in ["25mm", "26mm"] {
        b.in_altium(|s| place(s, "R2", x, "10mm"));
        s.run("project.reload_altium", json!({})).unwrap();
        s.run("project.save", json!({})).unwrap();
        // Also by a session that has not looked through them yet.
        b.elsewhere(&b.cc().join("L.ccprj"), "store").run("project.save", json!({})).unwrap();
        let now = all();
        assert!(was.iter().all(|(n, f)| now.get(n) == Some(f)) && now.len() == was.len() + 1, "{:?} became {:?}", was.keys(), now.keys());
        was = now;
    }
}

/// The exports a colleague left beside the project stay there while they cannot be taken in here.
#[test]
fn exports_that_cannot_be_taken_in_stay() {
    let b = Bench::new("copies-exports");
    let mut s = b.with_via();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let beside = || std::fs::read_dir(b.cc().join("altium-originals")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("export-")).count();
    assert_eq!(beside(), 1);
    let mut t = b.elsewhere(&b.cc().join("L.ccprj"), "theirs");
    let kept = t.project.altium.as_ref().unwrap().folder(&b.root.join("theirs")).join("exports.json");
    std::fs::remove_file(&kept).unwrap();
    std::fs::create_dir_all(kept.join("in the way")).unwrap();
    t.run("project.save", json!({})).unwrap();
    assert_eq!(beside(), 1);
}

/// A copy that is damaged or gone is made again while there is something to make it from. With
/// nothing, the save names the file, and an export is refused with the ways out.
#[test]
fn a_damaged_copy_is_mended_or_named() {
    let b = Bench::new("copies-damaged");
    drop(b.open());
    let (whole, file) = (copies(&b.cc()), b.cc().join("L.ccprj"));
    let hash = {
        let s = b.elsewhere(&file, "store");
        s.project.altium.unwrap().files["Board.PcbDoc"].clone()
    };
    let bad = b.cc().join(format!("altium-originals/{hash}.gz"));
    let half = |f: &Path| std::fs::write(f, &whole[&format!("{hash}.gz")][..200]).unwrap();
    let away = b.root.join("away");
    // From the originals, then from this computer's own copy.
    for (store, originals) in [("empty", true), ("store", false)] {
        for gone in [false, true] {
            if gone { std::fs::remove_file(&bad).unwrap() } else { half(&bad) }
            if !originals && !away.exists() {
                std::fs::rename(b.altium(), &away).unwrap();
            }
            let mut s = if originals { b.told(&file, store, &b.prj) } else { b.elsewhere(&file, store) };
            let r = s.run("project.save", json!({})).unwrap();
            assert_eq!((&r["warnings"], copies(&b.cc()) == whole), (&json!([]), true), "{store} {gone}: {r}");
        }
    }
    half(&bad);
    let mut s = b.elsewhere(&file, "third");
    let r = s.run("project.save", json!({})).unwrap();
    let w = r["warnings"][0].as_str().unwrap();
    assert!(w.contains("Board.PcbDoc") && !w.contains("Main.SchDoc"), "{r}");
    // Never new files in silence, with the copy damaged or gone, asked for or not.
    let out = b.root.join("out");
    for (gone, says) in [(false, "the copy of Board.PcbDoc is damaged"), (true, "no copy of Board.PcbDoc can be read")] {
        if gone {
            std::fs::remove_file(&bad).unwrap();
        }
        for more in [json!({}), json!({"from_copy": true})] {
            let e = export(&mut s, &out, more).unwrap_err();
            assert!(e.contains(says) && e.contains("altium-originals") && e.contains("`source`") && e.contains("project.find_altium") && e.contains("\"new_files\": true"), "{e}");
            assert!(!out.exists());
        }
    }
    let r = export(&mut s, &b.root.join("told"), json!({"source": away.join("L.PrjPcb")})).unwrap();
    assert_eq!(r["started_from"], "originals", "{r}");
    let r = export(&mut s, &out, json!({"new_files": true})).unwrap();
    assert_eq!(r["started_from"], "new files", "{r}");
}

/// A project saved before there were copies: opening it writes nothing, the next save takes the
/// originals in, and one whose originals are gone saves as before.
#[test]
fn an_older_project_gets_its_copies_at_the_next_save() {
    let b = Bench::new("copies-older");
    drop(b.open());
    let (whole, dir, file) = (copies(&b.cc()), b.cc().join("altium-originals"), b.cc().join("L.ccprj"));
    std::fs::remove_dir_all(&dir).unwrap();
    let mut s = b.told(&file, "other", &b.prj);
    assert!(!dir.exists());
    s.run("project.save", json!({})).unwrap();
    assert!(copies(&b.cc()) == whole);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&file, "third");
    let r = s.run("project.save", json!({})).unwrap();
    assert!(r["warnings"] == json!([]) && !dir.exists(), "{r}");
}

/// Save As and Save Copy As give the new folder all copies, also with the originals gone.
#[test]
fn a_project_saved_elsewhere_has_all_copies() {
    let b = Bench::new("copies-save-as");
    drop(b.open());
    let whole = copies(&b.cc());
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&b.cc().join("L.ccprj"), "other");
    s.altium_originals = None;
    for (id, to) in [("project.save_copy", "copy"), ("project.save_as", "as")] {
        let r = s.run(id, json!({"path": b.root.join(to).join("L.ccprj")})).unwrap();
        assert_eq!((&r["warnings"], &r["left_behind"]), (&json!([]), &json!([])), "{r}");
        assert!(copies(&b.root.join(to)) == whole);
    }
    assert!(copies(&b.cc()) == whole);
}

/// A save writes the copies first, then the `.ccprj` that lists them. So one that stops halfway leaves a project that has all its copies, before and after.
#[test]
fn a_save_that_stops_halfway_leaves_a_project_with_its_copies() {
    let b = Bench::new("copies-crash");
    let mut s = b.open();
    let (before, file) = (copies(&b.cc()), b.cc().join("L.ccprj"));
    let (was, old) = (bytes(b.altium()), std::fs::read(&file).unwrap());
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let changed = bytes(b.altium());
    s.run("project.reload_altium", json!({})).unwrap();
    // The board cannot be written, so the save ends before the `.ccprj`.
    let board = std::fs::read_dir(b.cc()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "ccpcb")).unwrap();
    let text = std::fs::read(&board).unwrap();
    std::fs::remove_file(&board).unwrap();
    std::fs::create_dir_all(board.join("in the way")).unwrap();
    s.run("project.save", json!({"overwrite": true})).unwrap_err();
    std::fs::remove_dir_all(&board).unwrap();
    std::fs::write(&board, text).unwrap();
    assert!(std::fs::read(&file).unwrap() == old);
    let both = copies(&b.cc());
    assert!(before.iter().all(|(n, c)| both.get(n) == Some(c)) && both.len() == 4, "{:?}", both.keys());

    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let alone = |store: &str, was: &[Vec<u8>]| {
        let (mut s, out) = (b.elsewhere(&file, store), b.root.join(store).join("out"));
        let r = export(&mut s, &out, json!({})).unwrap();
        assert_eq!((&r["warnings"], bytes(&out) == was), (&json!([]), true), "{store}: {r}");
    };
    alone("old", &was);
    s.run("project.save", json!({"overwrite": true})).unwrap();
    assert!(copies(&b.cc()) == both);
    alone("new", &changed);
}

/// Altium's changes taken in get their copies at the next save, beside the earlier ones. Back at the earlier state, by
/// undo or an older autosave, the earlier files are found again on this computer; on one that
/// never had them the save says which are missing.
#[test]
fn copies_follow_the_changes_from_altium_and_back() {
    let b = Bench::new("copies-changes");
    let mut s = b.open();
    let (before, old) = (copies(&b.cc()), s.project.clone());
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    s.run("project.reload_altium", json!({})).unwrap();
    assert!(copies(&b.cc()) == before);
    s.run("project.save", json!({})).unwrap();
    let after = copies(&b.cc());
    let has = |all: &BTreeMap<String, Vec<u8>>| all.iter().all(|(n, c)| copies(&b.cc()).get(n) == Some(c));
    assert!(has(&before) && after.len() == 4);
    s.run("edit.undo", json!({})).unwrap();
    let r = s.run("project.save", json!({})).unwrap();
    assert_eq!((&r["warnings"], copies(&b.cc()) == after), (&json!([]), true), "{r}");
    s.run("edit.redo", json!({})).unwrap();
    s.run("project.save", json!({})).unwrap();
    assert!(copies(&b.cc()) == after);

    // As recovering an autosave from before the change does: the design is the older one.
    copy_dir(&b.cc(), &b.root.join("saved"));
    let listed: Vec<String> = s.project.altium.as_ref().unwrap().files.values().map(|h| format!("{h}.gz")).collect();
    for (store, found) in [("store", true), ("never", false)] {
        std::fs::remove_dir_all(b.cc()).unwrap();
        copy_dir(&b.root.join("saved"), &b.cc());
        // As when someone deleted by hand what the project did not list.
        before.keys().filter(|n| !listed.contains(*n)).for_each(|n| std::fs::remove_file(b.cc().join("altium-originals").join(n)).unwrap());
        let mut s = b.elsewhere(&b.cc().join("L.ccprj"), store);
        s.project = old.clone();
        s.dirty = true;
        let r = s.run("project.save", json!({})).unwrap();
        let w = r["warnings"].to_string();
        assert_eq!(has(&before), found, "{r}");
        assert!(if found { w == "[]" } else { w.contains("Board.PcbDoc") && !w.contains("Main.SchDoc") }, "{r}");
        assert!(listed.iter().all(|n| copies(&b.cc()).get(n) == Some(&after[n])));
    }
}

/// While Altium's files are changed an export is refused and names both ways on. From the copy it
/// is written only when asked, says what is not in it, and never goes over the changed files.
#[test]
fn an_export_from_the_copy_is_asked_for() {
    let b = Bench::new("copies-asked");
    let mut s = b.open();
    let was = bytes(b.altium());
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let changed = bytes(b.altium());
    let out = b.root.join("asked");
    let e = export(&mut s, &out, json!({})).unwrap_err();
    assert!(e.contains("changed: Board.PcbDoc)") && e.contains("project.reload_altium") && e.contains("from_copy"), "{e}");
    assert!(!out.exists());
    let r = export(&mut s, &out, json!({"from_copy": true})).unwrap();
    let w = r["warnings"][0].as_str().unwrap();
    assert_eq!(r["started_from"], "copy", "{r}");
    assert!(w.contains("changed in Altium since is not in the result (Board.PcbDoc)"), "{r}");
    assert!(bytes(&out) == was);

    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut over = vec![b.altium().to_path_buf(), b.root.join("cc/../altium"), b.altium().join(".")];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(b.altium(), b.root.join("link")).unwrap();
        over.push(b.root.join("link"));
        // A folder of its own whose board is a link to the changed one.
        std::fs::create_dir_all(b.root.join("half")).unwrap();
        std::os::unix::fs::symlink(b.altium().join("Board.PcbDoc"), b.root.join("half/Board.PcbDoc")).unwrap();
        over.push(b.root.join("half"));
    }
    for dir in over {
        for more in [json!({"from_copy": true}), json!({"new_files": true})] {
            let e = export(&mut s, &dir, more).unwrap_err();
            assert!(e.contains("the folder the Altium originals are in"), "{}: {e}", dir.display());
        }
        assert!(bytes(b.altium()) == changed);
    }
    let e = export(&mut s, &out, json!({"from_copy": true, "source": b.prj})).unwrap_err();
    assert!(e.contains("not both"), "{e}");
}

/// Someone else gets the project after an export was put in Altium's place: what was made here is
/// there once, whether Altium left it or moved it.
#[test]
fn a_colleague_does_not_get_new_objects_twice() {
    for moved in [false, true] {
        for saved in [true, false] {
            let b = Bench::new(&format!("copies-colleague-{moved}-{saved}"));
            let mut s = b.open();
            s.run("pcb.place.via", json!({"board": 0, "at": ["50.123456mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
            let n = vias(&s);
            s.run("project.save", json!({})).unwrap();
            b.to_altium(&mut s, false);
            if saved {
                // The app sees the export where Altium's files are, and the project is saved once more.
                changes(&mut s);
                s.run("project.save", json!({})).unwrap();
            }
            copy_dir(&b.root.join("cc"), &b.root.join("theirs/cc"));
            b.in_altium(|s| {
                place(s, "R2", "25mm", "10mm");
                if moved {
                    let i = s.project.boards[0].items.iter_mut().rfind(|i| matches!(i.kind, Kind::Via(_))).unwrap();
                    if let Kind::Via(v) = &mut i.kind {
                        v.at.x += 3_000_000;
                    }
                }
            });
            copy_dir(b.altium(), &b.root.join("theirs/altium"));
            let mut t = b.told(&b.root.join("theirs/cc/L.ccprj"), "their-store", &b.root.join("theirs/altium/L.PrjPcb"));
            let r = changes(&mut t);
            if moved && !saved {
                // Nobody saw the export arrive there, so it is asked, as on the first computer.
                assert!(r["can_keep"] == false && r["next"].as_str().unwrap().contains("from_export"), "{r:#}");
                t.run("project.reload_altium", json!({"keep": true, "from_export": true})).unwrap();
            } else {
                assert_eq!(r["can_keep"], true, "{moved} {saved}: {r:#}");
                t.run("project.reload_altium", json!({"keep": true})).unwrap();
            }
            assert_eq!((vias(&t), at(&t, "R2")), (n, (25, 10)), "{moved} {saved}: {r:#}");
        }
    }
}

/// Files that were moved and changed in Altium since are not written over, by whatever start; what
/// an export wrote itself is, as often as wanted.
#[test]
fn an_export_writes_over_no_newer_altium_files() {
    let b = Bench::new("copies-newer");
    let mut s = b.open();
    let out = b.root.join("out-again");
    for x in ["26mm", "27mm", "28mm"] {
        place(&mut s, "R2", x, "10mm");
        export(&mut s, &out, json!({})).unwrap();
    }
    // Also from another session, and after Altium's changes were taken in.
    s.run("project.save", json!({})).unwrap();
    let mut s = b.elsewhere(&b.cc().join("L.ccprj"), "store");
    b.in_altium(|s| place(s, "R3", "35mm", "10mm"));
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    export(&mut s, &out, json!({})).unwrap();
    s.run("project.save", json!({})).unwrap();

    b.in_altium(|s| place(s, "R1", "15mm", "10mm"));
    let changed = bytes(b.altium());
    let moved = b.root.join("moved");
    std::fs::rename(b.altium(), &moved).unwrap();
    for more in [json!({}), json!({"from_copy": true}), json!({"new_files": true})] {
        let e = export(&mut s, &moved, more).unwrap_err();
        assert!(e.contains("Board.PcbDoc") && !e.contains("Main.SchDoc") && e.contains("another `dir`") && e.contains("\"overwrite\": true"), "{e}");
        assert!(bytes(&moved) == changed);
    }
    export(&mut s, &moved, json!({"overwrite": true})).unwrap();
    assert!(bytes(&moved) != changed);
    // It never goes over the originals in their own place.
    std::fs::rename(&moved, b.altium()).unwrap();
    let there = bytes(b.altium());
    let e = export(&mut s, b.altium(), json!({"overwrite": true, "from_copy": true})).unwrap_err();
    assert!(e.contains("the folder the Altium originals are in") && bytes(b.altium()) == there, "{e}");
}

/// Everything in the folder of the copies, by name.
fn all_kept(cc: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(cc.join("altium-originals")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    all.sort();
    all
}

/// A project saved over another one, whether or not it came from Altium itself, leaves the copies
/// and the exports of the other.
#[test]
fn a_save_over_another_project_keeps_its_copies() {
    let b = Bench::new("copies-over");
    let mut s = b.with_via();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let was = all_kept(&b.cc());
    assert_eq!(was.len(), 4);
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    copy_dir(&b.cc(), &b.root.join("before"));
    for linked in [false, true] {
        std::fs::remove_dir_all(b.cc()).unwrap();
        copy_dir(&b.root.join("before"), &b.cc());
        let mut s = b.session();
        if linked {
            s.run("project.import_altium", json!({"path": b.prj})).unwrap();
        } else {
            s.run("project.new", json!({"name": "New"})).unwrap();
            s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        }
        let to = json!({"path": b.cc().join("L.ccprj"), "overwrite": true});
        s.run("project.save_as", to).unwrap();
        // Also not by the saves after it: the project never listed them.
        s.run("project.save", json!({})).unwrap();
        let now = all_kept(&b.cc());
        assert!(was.iter().all(|f| now.contains(f)), "{linked}: {now:?}");
        assert_eq!(copies(&b.cc()).len(), if linked { 4 } else { 3 });
    }
}

/// The project was changed on disk by someone else, and is saved over: the copies it listed there stay.
#[test]
fn a_save_over_someone_elses_version_keeps_its_copies() {
    let b = Bench::new("copies-theirs");
    let mut mine = b.open();
    let mut theirs = b.told(&b.cc().join("L.ccprj"), "theirs", &b.prj);
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    theirs.run("project.reload_altium", json!({})).unwrap();
    theirs.run("project.save", json!({})).unwrap();
    let was = copies(&b.cc());
    mine.run("project.save", json!({"overwrite": true})).unwrap();
    let now = copies(&b.cc());
    assert!(was.keys().all(|f| now.contains_key(f)) && now.len() == 4, "{:?}", now.keys());
}

/// The app gives a session its store after the project was opened: what others exported is known all the same.
#[test]
fn exports_are_taken_in_when_the_store_comes_later() {
    let b = Bench::new("copies-later");
    let mut s = b.open();
    s.run("pcb.place.via", json!({"board": 0, "at": ["50.123456mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    let n = vias(&s);
    s.run("project.save", json!({})).unwrap();
    b.to_altium(&mut s, false);
    changes(&mut s);
    s.run("project.save", json!({})).unwrap();
    b.in_altium(|s| {
        let i = s.project.boards[0].items.iter_mut().rfind(|i| matches!(i.kind, Kind::Via(_))).unwrap();
        if let Kind::Via(v) = &mut i.kind {
            v.at.x += 3_000_000;
        }
    });
    let mut t = crate::session();
    t.run("project.open", json!({"path": b.cc().join("L.ccprj")})).unwrap();
    t.altium_originals = Some(b.root.join("their-store"));
    t.run("project.find_altium", json!({"source": b.prj})).unwrap();
    let r = changes(&mut t);
    assert_eq!(r["can_keep"], true, "{r:#}");
    t.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(vias(&t), n);
}

/// One file has no copy: later saves look for that one alone, name it each time, and find it once
/// it is back.
#[test]
fn a_missing_copy_is_looked_for_alone() {
    let b = Bench::new("copies-missing");
    drop(b.open());
    let (whole, file) = (copies(&b.cc()), b.cc().join("L.ccprj"));
    let hash = b.elsewhere(&file, "x").project.altium.unwrap().files["Board.PcbDoc"].clone();
    std::fs::remove_file(b.cc().join(format!("altium-originals/{hash}.gz"))).unwrap();
    let away = b.root.join("away");
    std::fs::rename(b.altium(), &away).unwrap();
    let mut s = b.elsewhere(&file, "third");
    for _ in 0..2 {
        let r = s.run("project.save", json!({})).unwrap();
        assert!(r["warnings"][0].as_str().unwrap().contains("Board.PcbDoc"), "{r}");
        let (_, looked) = s.altium_copies.as_ref().expect("the good ones are not read again");
        assert_eq!(looked.keys().collect::<Vec<_>>(), ["L.PrjPcb", "Main.SchDoc"]);
    }
    std::fs::rename(&away, b.altium()).unwrap();
    s.run("project.find_altium", json!({"source": b.prj})).unwrap();
    let r = s.run("project.save", json!({})).unwrap();
    assert_eq!((&r["warnings"], copies(&b.cc()) == whole), (&json!([]), true), "{r}");
}

/// An edit made while a copy of the session saves: the copies that save looked through are not read
/// again by the next one, and those of a changed Altium file are.
#[test]
fn a_save_beside_an_edit_looks_through_the_copies_once() {
    let b = Bench::new("copies-beside");
    drop(b.open());
    let mut s = b.told(&b.cc().join("L.ccprj"), "other", &b.prj);
    assert!(s.altium_copies.is_none());
    let mut saving = s.clone();
    saving.run("project.save", json!({})).unwrap();
    place(&mut s, "R2", "25mm", "10mm");
    s.take_save(saving);
    assert!(s.dirty && s.altium_copies.as_ref().is_some_and(|(_, looked)| *looked == s.project.altium.as_ref().unwrap().files));
    b.in_altium(|s| place(s, "R3", "35mm", "10mm"));
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    let r = s.run("project.save", json!({})).unwrap();
    assert_eq!((&r["warnings"], copies(&b.cc()).len()), (&json!([]), 4), "{r}");
    assert!(s.altium_copies.as_ref().is_some_and(|(_, looked)| *looked == s.project.altium.as_ref().unwrap().files));
}

/// Two people save one project in turn, each with exports of their own, and no save removes the
/// record of the other's: also not on a computer that cannot store it, where it is nowhere else.
#[test]
fn two_people_saving_in_turn_keep_each_others_exports() {
    for blocked in [false, true] {
        let b = Bench::new(&format!("copies-turns-{blocked}"));
        drop(b.open());
        let file = b.cc().join("L.ccprj");
        let records = || -> Vec<String> { all_kept(&b.cc()).into_iter().filter(|n| n.starts_with("export-")).collect() };
        // Opened anew each time, as the other saved since; an edit, a save and an export, then a save.
        let turn = |who: &str, x: &str| {
            let mut s = b.elsewhere(&file, who);
            if blocked && who == "second" {
                let kept = s.project.altium.as_ref().unwrap().folder(&b.root.join(who)).join("exports.json");
                if kept.is_file() {
                    std::fs::remove_file(&kept).unwrap();
                }
                std::fs::create_dir_all(kept.join("in the way")).unwrap();
            }
            s.run("pcb.place.via", json!({"board": 0, "at": [x, "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
            s.run("project.save", json!({})).unwrap();
            export(&mut s, &b.root.join(format!("out-{who}-{x}")), json!({})).unwrap();
            s.run("project.save", json!({})).unwrap();
        };
        let mut was: Vec<String> = vec![];
        for (who, x, new) in [("first", "50mm", 1), ("second", "51mm", usize::from(!blocked)), ("first", "52mm", 1), ("second", "53mm", usize::from(!blocked))] {
            turn(who, x);
            let now = records();
            assert!(was.iter().all(|r| now.contains(r)), "{blocked} {who} {x}: {was:?} became {now:?}");
            assert_eq!(now.len(), was.len() + new, "{blocked} {who} {x}: {now:?}");
            was = now;
        }
    }
}

/// What an export record beside a project holds.
fn record(file: &Path) -> Value {
    serde_json::from_reader(flate2::read::GzDecoder::new(std::fs::File::open(file).unwrap())).unwrap()
}

/// Two people export in turn past the number of exports that are kept: the oldest records beside the
/// project go, files that are no records of ours stay, and no one gets an object twice from what a
/// kept export made.
#[test]
fn dropped_export_records_give_a_colleague_no_object_twice() {
    use crate::altium_exports::KEPT;
    let b = Bench::new("copies-dropped");
    drop(b.open());
    let file = b.cc().join("L.ccprj");
    let records = || -> Vec<String> { all_kept(&b.cc()).into_iter().filter(|n| n.starts_with("export-") && n.ends_with(".json.gz")).collect() };
    let turns = KEPT + 4;
    let mut all = 0;
    for n in 0..turns {
        let mut s = b.elsewhere(&file, ["first", "second"][n % 2]);
        s.run("pcb.place.via", json!({"board": 0, "at": [format!("{}mm", 30 + n), "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        all = vias(&s);
        s.run("project.save", json!({})).unwrap();
        export(&mut s, &b.root.join(format!("turn-{n}")), json!({})).unwrap();
        s.run("project.save", json!({})).unwrap();
        if n == 0 {
            // Named as a record, but not one.
            let own = records()[0].split('-').nth(1).unwrap().to_string();
            std::fs::write(b.cc().join(format!("altium-originals/export-{own}-mine.json.gz")), b"notes").unwrap();
        }
        assert_eq!(records().len(), (n + 1).min(KEPT) + 1, "{n}");
    }
    assert!(records().iter().any(|r| r.ends_with("-mine.json.gz")));
    // The last export, and the oldest that is still kept, saved by Altium in turn.
    for n in [turns - 1, turns - KEPT] {
        for f in std::fs::read_dir(b.root.join(format!("turn-{n}"))).unwrap().flatten() {
            std::fs::copy(f.path(), b.altium().join(f.file_name())).unwrap();
        }
        let mut t = b.told(&file, &format!("third-{n}"), &b.prj);
        let r = changes(&mut t);
        let keep = if r["can_keep"] == true { json!({"keep": true}) } else { json!({"keep": true, "from_export": true}) };
        t.run("project.reload_altium", keep).unwrap();
        assert_eq!(vias(&t), all, "{n}: {r:#}");
    }
}

/// The first save that puts copies beside a project says so, with their size; later ones do not.
#[test]
fn the_first_copies_beside_a_project_are_told() {
    let b = Bench::new("copies-told");
    let mut s = b.session();
    s.run("project.import_altium", json!({"path": b.prj})).unwrap();
    let r = s.run("project.save", json!({"path": b.cc().join("L.ccprj")})).unwrap();
    let note = r["note"].as_str().unwrap_or_default();
    assert!(note.starts_with("Copies of the original Altium files are now kept in altium-originals (") && note.contains("B): the sheets, boards, libraries"), "{r}");
    assert!(note.contains("not its generated outputs") && note.contains("anyone you give the project to"), "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
    let r = s.run("project.save", json!({})).unwrap();
    assert!(r.get("note").is_none(), "{r}");
    let r = s.run("project.save_as", json!({"path": b.root.join("as/L.ccprj")})).unwrap();
    assert!(r["note"].is_string(), "{r}");
}

/// Someone who has as many exports as are remembered opens the project after a colleague exported:
/// the newest is the colleague's, so the oldest one is forgotten and not that, here and beside the
/// project.
#[test]
fn a_full_list_lets_go_of_the_oldest_export_not_a_colleagues() {
    let b = Bench::new("copies-full");
    drop(b.open());
    let file = b.cc().join("L.ccprj");
    let records = || -> Vec<String> { all_kept(&b.cc()).into_iter().filter(|n| n.starts_with("export-")).collect() };
    let one = |s: &mut Session, who: &str, n: usize| {
        s.run("pcb.place.via", json!({"board": 0, "at": [format!("{}mm", 50 + n), "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.run("project.save", json!({})).unwrap();
        export(s, &b.root.join(format!("out-{who}-{n}")), json!({})).unwrap();
        s.run("project.save", json!({})).unwrap();
    };
    let mut s = b.elsewhere(&file, "first");
    one(&mut s, "first", 0);
    let oldest = records();
    let gone = record(&b.cc().join("altium-originals").join(&oldest[0]))["files"].clone();
    (1..crate::altium_exports::KEPT).for_each(|n| one(&mut s, "first", n));
    let was = records();
    assert_eq!(was.len(), crate::altium_exports::KEPT);
    one(&mut b.elsewhere(&file, "second"), "second", 40);
    let now = records();
    let theirs: Vec<&String> = now.iter().filter(|r| !was.contains(r)).collect();
    assert_eq!((theirs.len(), now.len(), now.contains(&oldest[0])), (1, crate::altium_exports::KEPT, false), "{was:?} became {now:?}");
    let files = |text: Vec<u8>| -> Value { serde_json::from_slice(&text).unwrap() };
    let of = |n: &String| record(&b.cc().join("altium-originals").join(n))["files"].clone();
    let colleagues = of(theirs[0]);
    let mut s = b.elsewhere(&file, "first");
    for _ in 0..2 {
        s.run("project.save", json!({})).unwrap();
        assert_eq!(records(), now);
        let kept = files(std::fs::read(s.project.altium.as_ref().unwrap().folder(&b.root.join("first")).join("exports.json")).unwrap());
        let kept: Vec<&Value> = kept.as_array().unwrap().iter().map(|e| &e["files"]).collect();
        assert_eq!((kept.len(), kept.contains(&&colleagues), kept.contains(&&gone)), (crate::altium_exports::KEPT, true, false));
    }
}

/// A design with a sheet outside the Altium project's folder: an export cannot write that back, so
/// there are no copies to start from, nothing is said at the save, and nothing is swapped or
/// written outside the folder asked for, on another computer too.
#[test]
fn a_design_with_a_sheet_outside_its_folder_keeps_no_copies() {
    let b = Bench::new("copies-outside");
    let shared = b.root.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::rename(b.altium().join("Main.SchDoc"), shared.join("Main.SchDoc")).unwrap();
    let text = std::fs::read_to_string(&b.prj).unwrap();
    assert!(text.contains("DocumentPath=Main.SchDoc"));
    std::fs::write(&b.prj, text.replace("DocumentPath=Main.SchDoc", "DocumentPath=..\\shared\\Main.SchDoc")).unwrap();
    let mut s = b.session();
    s.run("project.import_altium", json!({"path": b.prj})).unwrap();
    assert_eq!(s.project.altium.as_ref().unwrap().away.len(), 1);
    let file = b.cc().join("L.ccprj");
    let r = s.run("project.save", json!({"path": file})).unwrap();
    assert_eq!((&r["warnings"], b.cc().join("altium-originals").exists()), (&json!([]), false), "{r}");
    let e = export(&mut s, &b.root.join("no"), json!({})).unwrap_err();
    assert!(e.contains("outside the project's folder"), "{e}");
    // `..` from this folder leads to the sheet too, which new files do not write.
    std::fs::create_dir_all(b.root.join("beside")).unwrap();
    export(&mut s, &b.root.join("beside"), json!({"new_files": true})).unwrap();
    let sheet = std::fs::read(shared.join("Main.SchDoc")).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut there = b.elsewhere(&file, "other");
    for (s, to) in [(&mut s, "here"), (&mut there, "there")] {
        let e = export(s, &b.root.join(to), json!({})).unwrap_err();
        assert!(e.contains("project.find_altium") && e.contains("new_files"), "{to}: {e}");
        let r = export(s, &b.root.join(to), json!({"new_files": true})).unwrap();
        assert_eq!(r["started_from"], "new files", "{to}: {r}");
        let e = export(s, &b.root.join("no"), json!({"from_copy": true})).unwrap_err();
        assert!(e.contains("cannot be used"), "{e}");
        assert!(b.root.join(to).join("Main.SchDoc").is_file() && !b.root.join("no").exists());
        s.run("project.save", json!({})).unwrap();
        assert!(!b.cc().join("altium-originals").exists());
    }
    assert!(std::fs::read(shared.join("Main.SchDoc")).unwrap() == sheet);
    assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 1);
}

/// The .Harness files have the signals of the harnesses on the sheets, so the copies have them too,
/// but not one outside the project's folder: with that there would be no copy of the others.
#[test]
fn the_harness_files_come_back_from_the_copy() {
    let b = Bench::new("copies-harness");
    let harness = b.altium().join("Main.Harness");
    std::fs::write(&harness, "SPI=SCK,MOSI\r\n").unwrap();
    std::fs::write(b.root.join("Shared.Harness"), "I2C=SCL,SDA\r\n").unwrap();
    let text = std::fs::read_to_string(&b.prj).unwrap();
    std::fs::write(&b.prj, format!("{text}\r\n[Document8]\r\nDocumentPath=Main.Harness\r\n[Document9]\r\nDocumentPath=..\\Shared.Harness\r\n")).unwrap();
    let mut s = b.open();
    assert_eq!(copies(&b.cc()).len(), 4);
    // One changed in Altium is taken in as a sheet is, and then nothing stands in the way.
    std::fs::write(&harness, "SPI=SCK,MOSI,CS\r\n").unwrap();
    let e = export(&mut s, &b.root.join("early"), json!({})).unwrap_err();
    assert!(e.contains("changed: Main.Harness"), "{e}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    s.run("project.save", json!({})).unwrap();
    export(&mut s, &b.root.join("with"), json!({})).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let r = export(&mut s, &b.root.join("without"), json!({})).unwrap();
    assert_eq!((&r["started_from"], &r["warnings"]), (&json!("copy"), &json!([])), "{r}");
    for dir in ["with", "without"] {
        assert_eq!(std::fs::read_to_string(b.root.join(dir).join("Main.Harness")).unwrap(), "SPI=SCK,MOSI,CS\r\n", "{dir}");
    }
    assert!(bytes(&b.root.join("with")) == bytes(&b.root.join("without")));
}

/// A project file from anyone can list any name and hash: neither takes an export or a save out of
/// its folders, and a folder of copies that is a link is left alone.
#[test]
fn a_project_file_cannot_send_copies_elsewhere() {
    let b = Bench::new("copies-hostile");
    drop(b.open());
    let file = b.cc().join("L.ccprj");
    let text = std::fs::read_to_string(&file).unwrap();
    let hash = b.elsewhere(&file, "x").project.altium.unwrap().files["Board.PcbDoc"].clone();
    std::fs::write(b.root.join("mine.gz"), "mine").unwrap();
    for (from, to) in [("\"Board.PcbDoc\":".to_string(), "\"../../../Board.PcbDoc\":".to_string()), (hash, "../../mine".into())] {
        std::fs::write(&file, text.replacen(&from, &to, 1)).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap() != text);
        let mut s = b.elsewhere(&file, "deep/er/still/store");
        let _ = export(&mut s, &b.root.join("deep/er/still/out"), json!({}));
        let _ = s.run("project.save", json!({}));
        assert_eq!(std::fs::read(b.root.join("mine.gz")).unwrap(), b"mine");
        for d in ["", "deep", "deep/er", "deep/er/still", "deep/er/still/store"] {
            assert!(!b.root.join(d).join("Board.PcbDoc").exists(), "{to}: {d}");
        }
    }
}

/// Neither the project nor the record of what its exports wrote says where the Altium files
/// or anything else is on this computer.
#[test]
fn the_exports_beside_a_project_name_no_folder() {
    let b = Bench::new("copies-private");
    let mut s = b.open();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["5000mil", "1000mil"], "designator": "R9"})).unwrap();
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
    // A model file by its full path, as someone picks one.
    let model = b.root.join("somebody/r.step");
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    std::fs::write(&model, "ISO-10303-21;").unwrap();
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R9").unwrap();
    let square = [[-1, -1], [1, -1], [1, 1], [-1, 1]].map(|[x, y]| coppercraft_model::geom::Point { x: x * 500_000, y: y * 500_000 });
    let body = coppercraft_model::pcb::Body::for_model(square.to_vec(), None);
    c.footprint.bodies.push(coppercraft_model::pcb::Body { file: model.to_string_lossy().into_owned(), height: 500_000, ..body });
    s.dirty = true;
    s.run("project.save", json!({})).unwrap();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    s.run("project.save", json!({})).unwrap();
    // The board names the model by the path given above; what is sent along with it must not.
    let mut records = vec![std::fs::read_to_string(b.cc().join("L.ccprj")).unwrap()];
    let dir = b.cc().join("altium-originals");
    records.extend(all_kept(&b.cc()).iter().filter(|n| n.starts_with("export-")).map(|n| record(&dir.join(n)).to_string()));
    assert!(records.len() == 2 && records[1].contains("R9"), "{}", records.len());
    let root = b.root.file_name().unwrap().to_str().unwrap();
    assert!(records.iter().all(|t| !t.contains(root) && !t.contains("somebody")), "{records:?}");
}

/// The unique ids that the exported file `f` gives to its objects.
fn unique_ids(f: &Path) -> Vec<String> {
    let mut ids = vec![];
    for s in Compound::read(f).unwrap().streams {
        let text = String::from_utf8_lossy(&s.data).to_uppercase();
        ids.extend(text.split("|UNIQUEID=").skip(1).map(|r| r.split(['|', '\0']).next().unwrap().to_string()).filter(|i| !i.is_empty()));
    }
    ids
}

/// No export gives an object an id that another one in the file has: not two in a row from the
/// same copy, and not one after the last became the design's Altium files.
#[test]
fn exports_in_a_row_give_no_id_twice() {
    let b = Bench::new("copies-ids");
    let mut s = b.open();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let add = |s: &mut Session, r: &str, n: usize| {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{}mil", 1000 * n), "3000mil"], "designator": r})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[format!("{}mil", 1000 * n), "4000mil"], [format!("{}mil", 1000 * n + 500), "4000mil"]]})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        place(s, r, &format!("{}mm", 5 * n), "20mm");
        s.run("pcb.place.via", json!({"board": 0, "at": [format!("{}mm", 5 * n), "25mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    };
    let check = |dir: &Path, more: usize| {
        for (f, least) in [("Main.SchDoc", 3 + more), ("Board.PcbDoc", more)] {
            let mut ids = unique_ids(&dir.join(f));
            let all = ids.len();
            ids.sort();
            let twice: Vec<String> = ids.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0].clone()).collect();
            assert!(twice.is_empty() && all >= least, "{} {f}: {all} ids, twice {twice:?}", dir.display());
        }
    };
    let out = |n: usize| b.root.join(format!("row-{n}"));
    for n in 1..=2 {
        add(&mut s, &format!("R1{n}"), n);
        let r = export(&mut s, &out(n), json!({})).unwrap();
        assert_eq!(r["started_from"], "copy", "{r}");
        check(&out(n), n);
    }
    // The same objects keep their ids from one to the next.
    let (one, two) = (unique_ids(&out(1).join("Main.SchDoc")), unique_ids(&out(2).join("Main.SchDoc")));
    assert!(one.iter().all(|i| two.contains(i)), "{one:?} {two:?}");
    let mut s = b.session();
    s.run("project.import_altium", json!({"path": out(2).join("L.PrjPcb")})).unwrap();
    let i = s.project.sheets[0].items.iter().rposition(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R11")).unwrap();
    s.project.sheets[0].items.remove(i);
    for n in 3..=4 {
        add(&mut s, &format!("R1{n}"), n);
        export(&mut s, &out(n), json!({})).unwrap();
        check(&out(n), n - 1);
    }
}
