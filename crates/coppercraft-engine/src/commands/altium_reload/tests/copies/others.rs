//! The files an Altium project lists that are no sheet or board: Output Jobs, libraries and so on.

use super::*;

const OTHERS: [(&str, &str); 4] = [("Fab.OutJob", "[OutputJobFile]\r\none\r\n"), ("L.Annotation", "[Annotation]\r\n"), ("Libs/Parts.PcbLib", "pads\0"), ("Libs/Parts.SchLib", "pins\0")];

/// A bench whose .PrjPcb lists [`OTHERS`], and a report that never was there.
fn bench(name: &str) -> Bench {
    let b = Bench::new(name);
    std::fs::create_dir_all(b.altium().join("Libs")).unwrap();
    OTHERS.iter().for_each(|(f, text)| std::fs::write(b.altium().join(f), text).unwrap());
    list(&b, &["Fab.OutJob", "L.Annotation", "libs\\Parts.PcbLib", "Libs\\Parts.SchLib", "Old\\Report.html"]);
    b
}

/// Add `files` to what the .PrjPcb lists.
fn list(b: &Bench, files: &[&str]) {
    let mut text = std::fs::read_to_string(&b.prj).unwrap();
    for (n, f) in files.iter().enumerate() {
        text += &format!("\r\n[Document{}]\r\nDocumentPath={f}\r\n", n + 50);
    }
    std::fs::write(&b.prj, text).unwrap();
}

fn read(dir: &Path, file: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(file)).ok()
}

/// The list of them beside the copies.
fn list_file(cc: &Path) -> PathBuf {
    let mut all = std::fs::read_dir(cc.join("altium-originals")).unwrap().flatten().map(|e| e.path());
    all.find(|f| f.file_name().unwrap().to_string_lossy().starts_with("listed-")).unwrap()
}

/// The copy of `file` beside the project.
fn copy_of(cc: &Path, file: &str) -> PathBuf {
    let list: BTreeMap<String, String> = serde_json::from_slice(&std::fs::read(list_file(cc)).unwrap()).unwrap();
    cc.join("altium-originals").join(format!("{}.gz", list[file]))
}

/// An export from the copies has every file one from the originals has, on another computer too and
/// with no place to unpack to, and says nothing of one that was never there.
#[test]
fn the_other_files_come_back_from_the_copy() {
    let b = bench("others-back");
    let mut s = b.open();
    let with = export(&mut s, &b.root.join("with"), json!({})).unwrap();
    assert_eq!((&with["started_from"], with["files"].as_array().unwrap().len()), (&json!("originals"), 7), "{with}");
    let kept = all_kept(&b.cc());
    s.run("project.save", json!({})).unwrap();
    assert!(all_kept(&b.cc()) == kept);
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    for store in [Some("store"), Some("other"), None] {
        let mut s = b.elsewhere(&b.cc().join("L.ccprj"), "unused");
        s.altium_originals = store.map(|x| b.root.join(x));
        s.run("project.open", json!({"path": b.cc().join("L.ccprj")})).unwrap();
        let out = b.root.join(format!("out-{}", store.unwrap_or("none")));
        let r = export(&mut s, &out, json!({})).unwrap();
        assert_eq!((&r["started_from"], &r["warnings"], &r["files"]), (&json!("copy"), &json!([]), &with["files"]), "{r}");
        assert!(bytes(&out) == bytes(&b.root.join("with")));
        for (f, text) in OTHERS {
            assert_eq!(read(&out, f).as_deref(), Some(text), "{f}");
        }
    }
}

/// They are no part of the design: one changed in Altium stops no export, and the copy is of the
/// last import. One that is not there any more does not come back after that.
#[test]
fn the_other_files_are_those_of_the_last_import() {
    let b = bench("others-changed");
    let mut s = b.open();
    std::fs::write(b.altium().join("Fab.OutJob"), "[OutputJobFile]\r\ntwo\r\n").unwrap();
    std::fs::remove_file(b.altium().join("L.Annotation")).unwrap();
    assert_eq!(export(&mut s, &b.root.join("now"), json!({})).unwrap()["started_from"], "originals");
    assert!(read(&b.root.join("now"), "Fab.OutJob").unwrap().contains("two"));
    // A colleague who has the project from before.
    copy_dir(&b.cc(), &b.root.join("theirs"));
    let mut them = b.elsewhere(&b.root.join("theirs/L.ccprj"), "other");
    s.run("project.import_altium", json!({"path": b.prj})).unwrap();
    s.run("project.save", json!({"path": b.cc().join("L.ccprj"), "overwrite": true})).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    export(&mut s, &b.root.join("new"), json!({})).unwrap();
    export(&mut them, &b.root.join("old"), json!({})).unwrap();
    assert!(read(&b.root.join("new"), "Fab.OutJob").unwrap().contains("two") && read(&b.root.join("new"), "L.Annotation").is_none());
    assert!(read(&b.root.join("old"), "Fab.OutJob").unwrap().contains("one") && read(&b.root.join("old"), "L.Annotation").is_some());
    // Once they get the newer project, they have its files, and a save of theirs keeps those.
    let mut them = b.elsewhere(&b.cc().join("L.ccprj"), "other");
    let list = std::fs::read(list_file(&b.cc())).unwrap();
    them.run("project.save", json!({})).unwrap();
    assert!(std::fs::read(list_file(&b.cc())).unwrap() == list);
    export(&mut them, &b.root.join("newer"), json!({})).unwrap();
    assert!(read(&b.root.join("newer"), "Fab.OutJob").unwrap().contains("two") && read(&b.root.join("newer"), "L.Annotation").is_none());
}

/// A copy that is damaged or gone does not hold the design back: the file is named, not given out.
/// A project without these copies gets them at its next save, while the originals are there.
#[test]
fn a_file_without_a_good_copy_is_named() {
    let b = bench("others-damaged");
    drop(b.open());
    std::fs::write(copy_of(&b.cc(), "Fab.OutJob"), "bad").unwrap();
    std::fs::remove_file(copy_of(&b.cc(), "Libs/Parts.SchLib")).unwrap();
    copy_dir(&b.cc(), &b.root.join("older"));
    std::fs::remove_file(list_file(&b.root.join("older"))).unwrap();
    let mut old = b.told(&b.root.join("older/L.ccprj"), "third", &b.prj);
    assert_eq!(old.run("project.save", json!({})).unwrap()["warnings"], json!([]));
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();

    let mut s = b.elsewhere(&b.cc().join("L.ccprj"), "other");
    let r = export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let said = r["warnings"][0].as_str().unwrap();
    assert!(r["started_from"] == "copy" && said.contains("Fab.OutJob, Libs/Parts.SchLib, of which the project has no copy") && !said.contains("Report.html"), "{r}");
    assert!(read(&b.root.join("out"), "Fab.OutJob").is_none() && read(&b.root.join("out"), "L.Annotation").is_some());
    let r = s.run("project.save", json!({})).unwrap();
    assert!(r["warnings"][0].as_str().unwrap().contains("Fab.OutJob"), "{r}");
    let r = export(&mut old, &b.root.join("old"), json!({})).unwrap();
    assert_eq!((&r["warnings"], read(&b.root.join("old"), "Fab.OutJob").as_deref()), (&json!([]), Some(OTHERS[0].1)), "{r}");
}

/// The list may come from anyone: no name in it leads out of the folder or takes the place of a
/// file of the design, and one that is none is passed over.
#[test]
fn a_list_cannot_put_files_elsewhere() {
    let b = bench("others-hostile");
    drop(b.open());
    let file = list_file(&b.cc());
    let list: BTreeMap<String, String> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let good = &list["Fab.OutJob"];
    let names = ["../up.txt", "a/../../up.txt", "/up.txt", "C:\\up.txt", "x\\..\\..\\up.txt", "MAIN.schdoc", "./Main.SchDoc", "Main.SchDoc.", "Board.PcbDoc:x", "listed.json", "exports.json", "", "Libs//x", "../../../other/up.txt"];
    let bad: BTreeMap<&str, &str> = names.iter().map(|n| (*n, good.as_str())).chain([("Fab.OutJob", "../../secret"), ("L.Annotation", good)]).collect();
    std::fs::write(&file, serde_json::to_vec(&bad).unwrap()).unwrap();
    std::fs::write(b.root.join("secret.gz"), "mine").unwrap();
    let was = bytes(b.altium());
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&b.cc().join("L.ccprj"), "deep/store");
    let r = export(&mut s, &b.root.join("deep/out"), json!({})).unwrap();
    assert!(r["started_from"] == "copy" && bytes(&b.root.join("deep/out")) == was, "{r}");
    s.run("project.save", json!({})).unwrap();
    let mut found = vec![];
    fn walk(dir: &Path, found: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            found.push(e.file_name().to_string_lossy().into_owned());
            if e.path().is_dir() { walk(&e.path(), found) }
        }
    }
    walk(&b.root, &mut found);
    assert!(!found.iter().any(|f| f.contains("up.txt")) && !Path::new("/up.txt").exists(), "{found:?}");
    assert_eq!(read(&b.root, "secret.gz").as_deref(), Some("mine"));
}

/// A link in the Altium folder can lead to any file of whoever imports it: that file does not go
/// into the project, which others get.
#[cfg(unix)]
#[test]
fn a_link_out_of_the_folder_is_not_copied() {
    let b = bench("others-link");
    std::fs::write(b.root.join("key"), "secret").unwrap();
    std::os::unix::fs::symlink(b.root.join("key"), b.altium().join("Notes.txt")).unwrap();
    list(&b, &["Notes.txt"]);
    let mut s = b.open();
    assert!(!std::fs::read_to_string(list_file(&b.cc())).unwrap().contains("Notes"));
    assert_eq!(copies(&b.cc()).len(), 7);
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let r = export(&mut s, &b.root.join("out"), json!({})).unwrap();
    assert!(r["warnings"][0].as_str().unwrap().contains("lists Notes.txt, of which"), "{r}");
}

/// An Output Job or library someone worked on where the export goes is not written over.
#[test]
fn an_export_writes_over_no_newer_other_file() {
    let b = bench("others-newer");
    let mut s = b.open();
    let out = b.root.join("out");
    export(&mut s, &out, json!({})).unwrap();
    // What an export wrote may be written over, also with what was changed in the originals.
    std::fs::write(b.altium().join("Fab.OutJob"), "[OutputJobFile]\r\ntwo\r\n").unwrap();
    export(&mut s, &out, json!({})).unwrap();
    std::fs::write(out.join("Libs/Parts.PcbLib"), "more pads\0").unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let e = export(&mut s, &out, json!({})).unwrap_err();
    assert!(e.contains("Parts.PcbLib") && !e.contains("Fab.OutJob") && e.contains("\"overwrite\": true"), "{e}");
    assert_eq!(read(&out, "Libs/Parts.PcbLib").as_deref(), Some("more pads\0"));
    export(&mut s, &out, json!({"overwrite": true})).unwrap();
    assert_eq!(read(&out, "Libs/Parts.PcbLib").as_deref(), Some("pads\0"));
}

/// New files name the Output Jobs and libraries they have no good copy of, as an export from the
/// copies does, and leave them out.
#[test]
fn new_files_name_an_other_file_without_a_good_copy() {
    let b = bench("others-new-missing");
    drop(b.open());
    std::fs::write(copy_of(&b.cc(), "Fab.OutJob"), "bad").unwrap();
    std::fs::remove_file(copy_of(&b.cc(), "Libs/Parts.SchLib")).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&b.cc().join("L.ccprj"), "other");
    let out = b.root.join("out");
    let r = export(&mut s, &out, json!({"new_files": true})).unwrap();
    let said = r["warnings"][0].as_str().unwrap();
    assert!(said.contains("Fab.OutJob, Libs/Parts.SchLib") && said.contains("no copy") && !said.contains("Report.html"), "{r}");
    assert!(read(&out, "Fab.OutJob").is_none() && read(&out, "Libs/Parts.SchLib").is_none() && read(&out, "L.Annotation").is_some());
}

/// Without the originals, new files bring the Output Jobs and libraries the project kept copies
/// of, list them in the new project, and read back to the same design.
#[test]
fn new_files_bring_the_output_jobs_and_libraries() {
    let b = bench("others-new-files");
    drop(b.open());
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    for store in [Some("new-store"), None] {
        let out = b.root.join(format!("new-{}", store.unwrap_or("none")));
        let mut s = crate::session();
        s.altium_originals = store.map(|x| b.root.join(x));
        s.run("project.open", json!({"path": b.cc().join("L.ccprj")})).unwrap();
        let r = export(&mut s, &out, json!({"new_files": true})).unwrap();
        assert_eq!(r["started_from"], "new files", "{r}");
        for (f, text) in OTHERS {
            assert_eq!(read(&out, f).as_deref(), Some(text), "{f}");
        }
        let prj = out.join("L.PrjPcb");
        // Windows keeps a folder as the project file spells it, so letter case may differ.
        let listed = std::fs::read_to_string(&prj).unwrap();
        for (f, _) in OTHERS {
            let line = format!("DocumentPath={}", f.replace('/', "\\"));
            assert!(listed.to_lowercase().contains(&line.to_lowercase()), "{f} is not listed in {listed}");
        }
        let imp = coppercraft_altium_import::import(&prj).unwrap();
        let link = imp.project.altium.clone().unwrap();
        let got = coppercraft_altium_import::kept::others::now(&link, &prj);
        for (f, _) in OTHERS {
            assert!(got.iter().any(|(k, h)| k.eq_ignore_ascii_case(f) && !h.is_empty()), "{f} is not read back: {got:?}");
        }
    }
}
