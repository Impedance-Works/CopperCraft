//! #1153: which Altium files on this computer are a project's originals. The project does not say
//! where they are, and others of the same name or contents are never taken for them by a guess.

use coppercraft_engine::{Session, autosave, session};
use serde_json::{Value, json};
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

mod kept;

struct Bench(PathBuf);

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map(|e| e.unwrap().path()) {
        let to = to.join(e.file_name().unwrap());
        if e.is_dir() { copy(&e, &to) } else { std::fs::copy(&e, to).map(|_| ()).unwrap() }
    }
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

impl Bench {
    /// Altium files in `v1`, and in `v2` as they are after an edit.
    fn new(name: &str) -> Bench {
        // Windows answers with `\\?\C:\...`, which the app never shows.
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let root = PathBuf::from(temp.to_str().unwrap().trim_start_matches(r"\\?\")).join(format!("cc-originals-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let b = Bench(root);
        let mut s = b.session();
        run(&mut s, "project.new", json!({"name": "L"}));
        run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
        for (dir, r, x) in [("v1", "R1", "1000mil"), ("v2", "R2", "3000mil")] {
            run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": r}));
            run(&mut s, "export.altium", json!({"dir": b.at(dir)}));
        }
        b
    }

    fn at(&self, p: &str) -> PathBuf {
        self.0.join(p)
    }

    fn session(&self) -> Session {
        let mut s = session();
        s.altium_originals = Some(self.at("store"));
        s
    }

    /// The Altium files of `v1` in `altium`, and a project made from them in `cc`.
    fn convert(&self, altium: &str, cc: &str) {
        copy(&self.at("v1"), &self.at(altium));
        self.import(&format!("{altium}/L.PrjPcb"), cc);
    }

    fn import(&self, prj: &str, cc: &str) {
        let mut s = self.session();
        run(&mut s, "project.import_altium", json!({"path": self.at(prj)}));
        run(&mut s, "project.save", json!({"path": self.at(cc).join("L.ccprj")}));
    }

    fn open(&self, cc: &str) -> Session {
        let mut s = self.session();
        run(&mut s, "project.open", json!({"path": self.at(cc).join("L.ccprj")}));
        s
    }

    fn changes(&self, cc: &str) -> Value {
        run(&mut self.open(cc), "project.altium_changes", json!({}))
    }

    /// The state of the project in `cc`, with the folder its originals are in unless they are missing.
    #[track_caller]
    fn is(&self, cc: &str, state: &str, altium: &str) {
        let (v, altium) = (self.changes(cc), altium.replace('/', MAIN_SEPARATOR_STR));
        assert_eq!(v["state"], state, "{cc}: {v}");
        if state == "missing" {
            assert!(v["why"].as_str().unwrap().contains(&altium), "{cc}: {v}");
        } else {
            assert_eq!(v["path"], json!(self.at(&altium).join("L.PrjPcb")), "{cc}");
        }
    }

    fn edit(&self, altium: &str) {
        copy(&self.at("v2"), &self.at(altium));
    }

    fn rename(&self, from: &str, to: &str) {
        std::fs::create_dir_all(self.at(to).parent().unwrap()).unwrap();
        std::fs::rename(self.at(from), self.at(to)).unwrap();
    }

    /// What `text` is in, of all files under `dir`.
    fn named(&self, dir: &str, text: &str) -> Vec<PathBuf> {
        fn all(dir: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                if e.is_dir() { all(&e, out) } else { out.push(e) }
            }
        }
        let mut files = vec![];
        all(&self.at(dir), &mut files);
        files.retain(|f| String::from_utf8_lossy(&std::fs::read(f).unwrap()).contains(text));
        files
    }
}

/// Two projects from equal files, laid out differently, one of them renamed.
#[test]
fn a_renamed_project_keeps_its_own_originals() {
    let b = Bench::new("renamed");
    b.convert("1/altium", "1/cc");
    b.convert("archive/altium", "2/cc");
    b.rename("1/cc", "1/ccnew");
    b.is("1/ccnew", "same", "1/altium");
    b.edit("archive/altium");
    b.is("1/ccnew", "same", "1/altium");
    b.is("2/cc", "changed", "archive/altium");
    b.edit("1/altium");
    b.is("1/ccnew", "changed", "1/altium");
}

#[test]
fn either_of_two_projects_sees_only_its_own_originals_change() {
    let b = Bench::new("two");
    b.convert("1/altium", "1/cc");
    b.convert("2/altium", "2/cc");
    b.edit("1/altium");
    b.is("1/cc", "changed", "1/altium");
    b.is("2/cc", "same", "2/altium");
    // The edited ones are the likelier, and those of the other are not given in their place.
    b.rename("1/cc", "1/new");
    b.is("1/new", "missing", "CopperCraft can't find L.PrjPcb on this computer");
    assert!(b.open("1/new").run("project.reload_altium", json!({"keep": false})).is_err());
    b.is("2/cc", "same", "2/altium");
}

#[test]
fn a_moved_project_finds_its_originals_only_when_no_others_can_be_meant() {
    let b = Bench::new("moved");
    b.convert("1/altium", "1/cc");
    b.rename("1/cc", "far/away/cc");
    b.is("far/away/cc", "same", "1/altium");
    // It is known from then on, changed files included.
    b.edit("1/altium");
    b.is("far/away/cc", "changed", "1/altium");
    // With its originals.
    std::fs::remove_dir_all(b.at("store")).unwrap();
    b.convert("3/altium", "3/cc");
    b.rename("3", "4");
    b.is("4/cc", "same", "4/altium");
    // Two that are gone.
    b.convert("5/altium", "5/cc");
    b.rename("5/cc", "6/cc");
    b.is("6/cc", "missing", "4/altium");
    b.is("6/cc", "missing", "5/altium");
}

/// A copy is told once where its originals are, as the project it was copied from has its own.
#[test]
fn a_copied_project_does_not_take_the_originals_of_the_first() {
    let b = Bench::new("copied");
    b.convert("1/altium", "1/cc");
    copy(&b.at("1/cc"), &b.at("c"));
    b.is("c", "missing", "1/altium");
    let mut s = b.open("c");
    // Nothing is written over the files that may be its originals.
    let e = s.run("export.altium", json!({"dir": b.at("1/altium"), "new_files": true})).unwrap_err().to_string();
    assert!(e.contains("nothing was written"), "{e}");
    let r = run(&mut s, "export.altium", json!({"dir": b.at("out")}));
    assert!(r["warnings"][0].as_str().unwrap().contains("1/altium".replace('/', MAIN_SEPARATOR_STR).as_str()), "{r}");
    // A Save As of it knows no more, now or later.
    run(&mut s, "project.save_as", json!({"path": b.at("d/L.ccprj")}));
    b.is("d", "missing", "1/altium");
    run(&mut s, "export.altium", json!({"dir": b.at("out2"), "source": b.at("1/altium/L.PrjPcb")}));
    run(&mut s, "project.save", json!({}));
    b.is("d", "same", "1/altium");
    b.edit("1/altium");
    b.is("d", "changed", "1/altium");
    b.is("c", "missing", "1/altium");
}

/// Save As of a project whose originals are known gives the copy the same, and of one whose are
/// gone nothing.
#[test]
fn save_as_keeps_only_a_place_that_is_there() {
    let b = Bench::new("saveas");
    b.convert("1/altium", "1/cc");
    let mut s = b.open("1/cc");
    run(&mut s, "project.save_as", json!({"path": b.at("2/cc/L.ccprj")}));
    b.is("2/cc", "same", "1/altium");
    b.is("1/cc", "same", "1/altium");
    b.rename("1/altium", "gone");
    let mut s = b.open("1/cc");
    run(&mut s, "project.save_as", json!({"path": b.at("3/cc/L.ccprj")}));
    // As JSON writes the path on this system.
    let kept = |cc: &str| b.named("store", &cc.replace('/', &MAIN_SEPARATOR_STR.escape_default().to_string())).len();
    assert_eq!((kept("2/cc"), kept("3/cc")), (1, 0));
    b.rename("gone", "1/altium");
    b.is("1/cc", "same", "1/altium");
    b.is("3/cc", "missing", "1/altium");
}

#[test]
fn a_file_of_the_same_name_beside_the_project_must_be_what_was_imported() {
    let b = Bench::new("beside");
    b.convert("1/altium", "1/cc");
    std::fs::remove_dir_all(b.at("store")).unwrap();
    b.is("1/cc", "missing", "CopperCraft can't find L.PrjPcb on this computer");
    b.edit("1/cc");
    b.is("1/cc", "missing", "beside the project does not hold");
    copy(&b.at("v1"), &b.at("1/cc"));
    b.is("1/cc", "same", "1/cc");
    b.edit("1/cc");
    b.is("1/cc", "changed", "1/cc");
}

/// Originals in the project's own folder are where it says, on every computer.
#[test]
fn originals_in_the_projects_folder_are_exact() {
    for altium in ["cc", "cc/altium"] {
        let b = Bench::new(&format!("inside{}", altium.len()));
        b.convert(altium, "cc");
        assert!(!b.at("store").join("x").exists());
        b.rename("cc", "new");
        let altium = altium.replace("cc", "new");
        b.edit(&altium);
        b.is("new", "changed", &altium);
    }
}

/// The autosave says where the originals are and the project does not, which is no unsaved work.
#[test]
fn an_autosave_that_is_in_the_files_is_not_offered() {
    let b = Bench::new("autosave");
    b.convert("1/altium", "1/cc");
    let mut s = b.open("1/cc");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["5000mil", "1000mil"], "designator": "R9"}));
    autosave::write(&s).unwrap();
    let file = b.at("1/cc/L.ccprj");
    let dir = autosave::dir_of(&s);
    copy(&dir, &b.at("kept"));
    run(&mut s, "project.save", json!({}));
    drop(s);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    let back = |b: &Bench| {
        copy(&b.at("kept"), &dir);
        for f in b.named(dir.strip_prefix(&b.0).unwrap().to_str().unwrap(), "") {
            std::fs::File::options().write(true).open(f).unwrap().set_modified(old).unwrap();
        }
    };
    back(&b);
    let r = run(&mut b.session(), "project.open", json!({"path": file}));
    assert!(r["recovery"].is_null(), "{r}");
    // One with work the files lack still is.
    let mut s = b.open("1/cc");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["7000mil", "1000mil"], "designator": "R10"}));
    run(&mut s, "project.save", json!({}));
    drop(s);
    back(&b);
    let r = run(&mut b.session(), "project.open", json!({"path": file}));
    assert_eq!(r["recovery"]["older_than_files"], json!(true), "{r}");
}

/// A project that lists, before or after its own, two sheets of one name in somebody's folders.
fn shared(name: &str) -> Bench {
    let b = Bench::new(name);
    copy(&b.at("v1"), &b.at("1/altium"));
    for (dir, r) in [("ann/lib", "R7"), ("bob/lib", "R8")] {
        let mut s = b.session();
        run(&mut s, "project.new", json!({"name": "L"}));
        run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": r}));
        run(&mut s, "export.altium", json!({"dir": b.at("made").join(r)}));
        std::fs::create_dir_all(b.at(dir)).unwrap();
        std::fs::copy(b.at("made").join(r).join("Main.SchDoc"), b.at(dir).join("Main.SchDoc")).unwrap();
    }
    std::fs::copy(b.at("ann/lib/Main.SchDoc"), b.at("ann/lib/Top.SchDoc")).unwrap();
    let prj = b.at("1/altium/L.PrjPcb");
    let more: String = [r"..\..\ann\lib\Main.SchDoc", r"..\..\bob\lib\Main.SchDoc", r"..\..\ann\lib\Top.SchDoc"].iter().enumerate().map(|(i, d)| format!("\r\n[Document{}]\r\nDocumentPath={d}\r\n", i + 20)).collect();
    std::fs::write(&prj, std::fs::read_to_string(&prj).unwrap() + &more).unwrap();
    b
}

#[test]
fn documents_in_other_folders_are_not_named_by_them_and_are_found() {
    let b = shared("outside");
    b.import("1/altium/L.PrjPcb", "1/cc");
    for who in ["ann", "bob"] {
        assert_eq!(b.named("1/cc", &format!("{who}/")), Vec::<PathBuf>::new());
        assert_eq!(b.named("1/cc", &format!("{who}\\")), Vec::<PathBuf>::new());
    }
    let files = |s: &Session| s.project.sheets.iter().map(|s| s.file.clone()).collect::<Vec<_>>();
    assert_eq!(files(&b.open("1/cc")), ["Main.SchDoc", "Main 2.SchDoc", "Main 3.SchDoc", "Top.SchDoc"]);
    b.is("1/cc", "same", "1/altium");
    b.rename("1/cc", "1/new");
    b.is("1/new", "same", "1/altium");
    // Each is followed where it is, and what is loaded goes to its sheet.
    std::fs::copy(b.at("v2/Main.SchDoc"), b.at("bob/lib/Main.SchDoc")).unwrap();
    let v = b.changes("1/new");
    assert_eq!((&v["state"], &v["files"]), (&json!("changed"), &json!(["Main 3.SchDoc"])), "{v}");
    let mut s = b.open("1/new");
    run(&mut s, "project.reload_altium", json!({"keep": false}));
    run(&mut s, "project.save", json!({}));
    assert_eq!(files(&s), ["Main.SchDoc", "Main 2.SchDoc", "Main 3.SchDoc", "Top.SchDoc"]);
    b.is("1/new", "same", "1/altium");
    assert_eq!(b.named("1/new", "bob"), Vec::<PathBuf>::new());
}

/// In one tree, as in a git repository, they are found on another computer too.
#[test]
fn documents_beside_the_altium_folder_are_found_without_a_record() {
    let b = shared("tree");
    b.import("1/altium/L.PrjPcb", ".");
    std::fs::remove_dir_all(b.at("store")).unwrap();
    b.is(".", "same", "1/altium");
    std::fs::copy(b.at("v2/Main.SchDoc"), b.at("ann/lib/Main.SchDoc")).unwrap();
    let v = b.changes(".");
    assert_eq!((&v["state"], &v["files"]), (&json!("changed"), &json!(["Main 2.SchDoc"])), "{v}");
}

/// A project an older version saved, with the paths in it, is as a new one after its next save.
#[test]
fn an_old_project_with_the_paths_in_it_is_cleaned() {
    let b = shared("old");
    b.import("1/altium/L.PrjPcb", "1/cc");
    copy(&b.at("1/cc"), &b.at("clean"));
    std::fs::remove_dir_all(b.at("store")).unwrap();
    let old = [("Main 2.SchDoc", "../../ann/lib/Main.SchDoc"), ("Main 3.SchDoc", "../../bob/lib/Main.SchDoc")];
    for f in b.named("1/cc", ".SchDoc") {
        let mut t = std::fs::read_to_string(&f).unwrap();
        for (new, old) in old {
            t = t.replace(&format!("\"{new}\""), &format!("\"{old}\""));
        }
        if f.ends_with("L.ccprj") {
            t = t.replace(r#""path":"L.PrjPcb","elsewhere":true"#, r#""path":"../altium/L.PrjPcb""#).replace("\"Top.SchDoc\"", "\"../../ann/lib/Top.SchDoc\"");
        }
        std::fs::write(f, t).unwrap();
    }
    assert!(b.named("1/cc", "bob/").len() > 1);
    b.is("1/cc", "same", "1/altium");
    let mut s = b.open("1/cc");
    run(&mut s, "project.save", json!({}));
    for f in b.named("clean", ".SchDoc") {
        let now = b.at("1/cc").join(f.strip_prefix(b.at("clean")).unwrap());
        assert_eq!(std::fs::read_to_string(&now).unwrap(), std::fs::read_to_string(&f).unwrap(), "{}", now.display());
    }
    b.is("1/cc", "same", "1/altium");
}

/// Told where they are, a project takes its originals though they changed since: what changed is
/// listed and loaded, and goes back into them.
#[test]
fn originals_that_changed_are_taken_when_somebody_says_where_they_are() {
    let b = Bench::new("said");
    b.convert("1/altium", "1/cc");
    b.rename("1/cc", "1/new");
    b.edit("1/altium");
    b.is("1/new", "missing", "1/altium");
    let mut s = b.open("1/new");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["5000mil", "1000mil"], "designator": "R9"}));
    let (prj, out) = (b.at("1/altium/L.PrjPcb"), b.at("out"));
    copy(&b.at("1/altium"), &out);
    let e = s.run("export.altium", json!({"dir": out, "source": prj})).unwrap_err().to_string();
    assert!(e.contains("changed: Main.SchDoc") && e.contains(&format!("project.find_altium {}", json!({"source": prj}))) && e.contains("project.reload_altium"), "{e}");
    let file = std::fs::read(b.at("1/new/L.ccprj")).unwrap();
    let r = run(&mut s, "project.find_altium", json!({"source": prj}));
    assert_eq!((&r["state"], &r["files"], &r["theirs"], &r["can_keep"], &r["warnings"]), (&json!("changed"), &json!(["Main.SchDoc"]), &json!(["R2 added"]), &json!(true), &json!([])), "{r}");
    assert_eq!(std::fs::read(b.at("1/new/L.ccprj")).unwrap(), file);
    // Kept without a save, for this project only.
    b.is("1/new", "changed", "1/altium");
    copy(&b.at("1/new"), &b.at("other"));
    b.is("other", "missing", "1/altium");

    run(&mut s, "project.reload_altium", json!({"keep": true}));
    let named = |s: &Session| {
        let mut all: Vec<String> = s.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
        all.sort();
        all
    };
    assert_eq!(named(&s), ["R1", "R2", "R9"]);
    run(&mut s, "project.save", json!({}));
    b.is("1/new", "same", "1/altium");
    run(&mut s, "export.altium", json!({"dir": out}));
    let mut back = b.session();
    run(&mut back, "project.import_altium", json!({"path": out.join("L.PrjPcb")}));
    assert_eq!(named(&back), ["R1", "R2", "R9"]);
}

/// The place is about this computer, not the design, so undo and redo leave it as it is.
#[test]
fn undo_and_redo_keep_the_place_somebody_gave() {
    let b = Bench::new("undone");
    b.convert("1/altium", "1/cc");
    b.rename("1/cc", "1/new");
    b.edit("1/altium");
    let mut s = b.open("1/new");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["5000mil", "1000mil"], "designator": "R9"}));
    let prj = b.at("1/altium/L.PrjPcb");
    run(&mut s, "project.find_altium", json!({"source": prj}));
    let found = s.project.altium.clone();
    for step in ["edit.undo", "edit.redo"] {
        run(&mut s, step, json!({}));
        assert_eq!(s.project.altium, found, "{step}");
        assert_eq!(run(&mut s, "project.altium_changes", json!({}))["state"], "changed", "{step}");
        run(&mut s, "project.save", json!({}));
        b.is("1/new", "changed", "1/altium");
    }
    let mut s = b.open("1/new");
    run(&mut s, "project.reload_altium", json!({"keep": true}));
    let out = b.at("out");
    copy(&b.at("1/altium"), &out);
    run(&mut s, "export.altium", json!({"dir": out}));
    let mut back = b.session();
    run(&mut back, "project.import_altium", json!({"path": out.join("L.PrjPcb")}));
    let mut all: Vec<String> = back.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
    all.sort();
    assert_eq!(all, ["R1", "R2", "R9"]);
}

#[test]
fn files_that_cannot_be_the_originals_are_refused_and_not_kept() {
    let b = Bench::new("wrong");
    b.convert("1/altium", "1/cc");
    b.rename("1/cc", "1/new");
    b.edit("1/altium");
    std::fs::create_dir_all(b.at("wrong")).unwrap();
    std::fs::copy(b.at("v1/L.PrjPcb"), b.at("wrong/L.PrjPcb")).unwrap();
    std::fs::copy(b.at("v1/L.PrjPcb"), b.at("wrong/Other.PrjPcb")).unwrap();
    let store = |b: &Bench| b.named("store", "").into_iter().map(|f| (f.clone(), std::fs::read(f).unwrap())).collect::<Vec<_>>();
    let (before, mut s) = (store(&b), b.open("1/new"));
    let link = s.project.altium.clone();
    for (source, says) in [("wrong", "Main.SchDoc"), ("wrong/L.PrjPcb", "Main.SchDoc"), ("wrong/Other.PrjPcb", "L.PrjPcb"), ("v1/Main.SchDoc", "L.PrjPcb"), ("store", "L.PrjPcb"), ("nowhere", "L.PrjPcb")] {
        let e = s.run("project.find_altium", json!({"source": b.at(source)})).unwrap_err().to_string();
        assert!(e.contains("is not the Altium original") && e.contains(says), "{source}: {e}");
        assert!(s.project.altium == link && !s.dirty && store(&b) == before, "{source}");
    }
    b.is("1/new", "missing", "1/altium");
    // The folder will do, and so do files that did not change.
    let r = run(&mut s, "project.find_altium", json!({"source": b.at("v1")}));
    assert_eq!((&r["state"], &r["warnings"], s.dirty), (&json!("same"), &json!([]), false), "{r}");
    b.is("1/new", "same", "v1");
}
