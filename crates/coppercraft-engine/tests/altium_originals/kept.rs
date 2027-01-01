//! No export writes into a folder the Altium originals are in, whatever it starts from.

use super::*;

/// Every file under `dir`, with what it holds.
fn all(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = vec![];
    for p in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if p.is_dir() { out.extend(all(&p)) } else { out.push((p.clone(), std::fs::read(&p).unwrap())) }
    }
    out.sort();
    out
}

fn edit(s: &mut Session) {
    run(s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["5000mil", "1000mil"], "designator": "R9"}));
}

/// The export `v` is refused by the name of the folder `named`, and nothing in `dir` changes.
#[track_caller]
fn refused(s: &mut Session, v: Value, dir: &Path, named: &Path) {
    let was = all(dir);
    let e = s.run("export.altium", v.clone()).map(|r| r.to_string());
    assert!(all(dir) == was, "{v} changed the originals");
    let e = e.unwrap_err().to_string();
    assert!(e.contains("nothing was written") && e.contains(&named.display().to_string()) && e.contains("another `dir`"), "{e}");
}

/// A project in `1/altium` with its sheet in `Sheets` and a library in `Libs`, and its copy in `copy`.
fn folders(name: &str) -> Bench {
    let b = Bench::new(name);
    copy(&b.at("v1"), &b.at("1/altium"));
    b.rename("1/altium/Main.SchDoc", "1/altium/Sheets/Main.SchDoc");
    std::fs::create_dir_all(b.at("1/altium/Libs")).unwrap();
    std::fs::write(b.at("1/altium/Libs/Parts.PcbLib"), b"a library\0").unwrap();
    let prj = b.at("1/altium/L.PrjPcb");
    let text = std::fs::read_to_string(&prj).unwrap().replace("DocumentPath=Main.SchDoc", r"DocumentPath=Sheets\Main.SchDoc");
    std::fs::write(&prj, text + "\r\n[Document9]\r\nDocumentPath=Libs\\Parts.PcbLib\r\n").unwrap();
    b.import("1/altium/L.PrjPcb", "1/cc");
    copy(&b.at("1/altium"), &b.at("copy"));
    b
}

/// With a copy as `source` the originals are as safe, also once the copy was used.
#[test]
fn a_copy_as_the_source_does_not_open_the_originals() {
    let b = folders("over-copy");
    let (mut s, to, from) = (b.open("1/cc"), b.at("1/altium"), b.at("copy/L.PrjPcb"));
    edit(&mut s);
    refused(&mut s, json!({"dir": to, "source": from}), &to, &to);
    run(&mut s, "export.altium", json!({"dir": b.at("out"), "source": from}));
    for v in [json!({"dir": to}), json!({"dir": to, "source": from}), json!({"dir": to, "new_files": true})] {
        refused(&mut s, v, &to, &to);
    }
    // Edited in Altium since, they are the only ones with that work.
    std::fs::copy(b.at("v2/Main.SchDoc"), b.at("1/altium/Sheets/Main.SchDoc")).unwrap();
    refused(&mut s, json!({"dir": to, "source": from}), &to, &to);
    // An export of ours can be written again.
    run(&mut s, "export.altium", json!({"dir": b.at("out"), "source": from}));
}

/// One document as `source` is written by its name alone, so its own folder is what counts.
#[test]
fn a_sheet_in_a_subfolder_is_not_written_over() {
    let b = folders("over-sub");
    let (mut s, all, to) = (b.open("1/cc"), b.at("1/altium"), b.at("1/altium/Sheets"));
    edit(&mut s);
    refused(&mut s, json!({"dir": to, "source": b.at("copy/Sheets/Main.SchDoc")}), &all, &to);
    refused(&mut s, json!({"dir": to, "new_files": true}), &all, &to);
    refused(&mut s, json!({"dir": b.at("1/altium/Libs"), "new_files": true}), &all, &b.at("1/altium/Libs"));
}

/// Nor is a document outside the project's folder.
#[test]
fn a_document_in_another_folder_is_not_written_over() {
    let b = shared("over-shared");
    b.import("1/altium/L.PrjPcb", "1/cc");
    copy(&b.at("ann/lib"), &b.at("copy"));
    let (mut s, to) = (b.open("1/cc"), b.at("ann/lib"));
    let top = s.project.sheets.iter().position(|s| s.file == "Top.SchDoc").unwrap();
    run(&mut s, "sch.place.part", json!({"sheet": top, "part": "RES-0603", "at": ["5000mil", "1000mil"], "designator": "R9"}));
    refused(&mut s, json!({"dir": to, "source": b.at("copy/Top.SchDoc")}), &to, &to);
}

/// The folder an export goes to can lead to the originals under another name.
#[cfg(unix)]
#[test]
fn a_symbolic_link_does_not_lead_to_the_originals() {
    let b = folders("over-link");
    let (mut s, to, from) = (b.open("1/cc"), b.at("1/altium"), b.at("copy/L.PrjPcb"));
    edit(&mut s);
    std::os::unix::fs::symlink(&to, b.at("whole")).unwrap();
    refused(&mut s, json!({"dir": b.at("whole"), "source": from}), &to, &b.at("whole"));
    std::fs::create_dir_all(b.at("part")).unwrap();
    std::os::unix::fs::symlink(to.join("Sheets"), b.at("part/Sheets")).unwrap();
    for v in [json!({"dir": b.at("part"), "source": from}), json!({"dir": b.at("part")})] {
        refused(&mut s, v, &to, &b.at("part/Sheets"));
    }
    assert!(!b.at("part/L.PrjPcb").exists());
}

/// A project that does not know its originals takes none that may be them for a folder to write to.
#[test]
fn originals_that_were_not_found_are_not_written_over() {
    let b = folders("over-lost");
    copy(&b.at("1/cc"), &b.at("c"));
    b.is("c", "missing", "1/altium");
    let (mut s, all, from) = (b.open("c"), b.at("1/altium"), b.at("copy/L.PrjPcb"));
    edit(&mut s);
    let sub = all.join("Sheets");
    for _ in 0..2 {
        refused(&mut s, json!({"dir": all, "source": from}), &all, &all);
        refused(&mut s, json!({"dir": all, "new_files": true}), &all, &all);
        refused(&mut s, json!({"dir": sub, "source": b.at("copy/Sheets/Main.SchDoc")}), &all, &sub);
        // The copy is not taken for them by this.
        run(&mut s, "export.altium", json!({"dir": b.at("out"), "source": from}));
    }
    // Nothing on this computer says where they are: files that hold what was imported are them.
    std::fs::remove_dir_all(b.at("store")).unwrap();
    let mut s = b.open("c");
    edit(&mut s);
    refused(&mut s, json!({"dir": all, "source": from}), &all, &all);
}

/// Originals in a folder that was renamed are not found, and are still not written over.
#[test]
fn renamed_originals_are_not_written_over() {
    let b = Bench::new("renamed-folder");
    copy(&b.at("v1"), &b.at("1/alt"));
    b.import("1/alt/L.PrjPcb", "1/cc");
    let mut s = b.open("1/cc");
    edit(&mut s);
    run(&mut s, "project.save", json!({}));
    b.rename("1/alt", "1/renamed");
    let to = b.at("1/renamed");
    refused(&mut s, json!({"dir": to}), &to, &to);
    // Also by the project opened again.
    let mut s = b.open("1/cc");
    refused(&mut s, json!({"dir": to}), &to, &to);
}

/// A folder an export once filled can hold the originals later: what counts is whether each file
/// is still the one the export wrote.
#[test]
fn originals_moved_into_an_export_folder_are_not_written_over() {
    let b = folders("moved-in");
    let (mut s, to) = (b.open("1/cc"), b.at("out"));
    edit(&mut s);
    run(&mut s, "export.altium", json!({"dir": to}));
    std::fs::remove_dir_all(&to).unwrap();
    b.rename("1/altium", "out");
    copy(&b.at("1/cc"), &b.at("c"));
    let mut s = b.open("c");
    edit(&mut s);
    for _ in 0..2 {
        refused(&mut s, json!({"dir": to}), &to, &to);
    }
}

/// An export's own files are written again while the originals are not found.
#[test]
fn an_export_folder_is_written_again_without_the_originals() {
    let b = Bench::new("export-again");
    copy(&b.at("v1"), &b.at("1/alt"));
    b.import("1/alt/L.PrjPcb", "1/cc");
    let (mut s, to) = (b.open("1/cc"), b.at("out"));
    run(&mut s, "export.altium", json!({"dir": to}));
    b.rename("1/alt", "gone");
    edit(&mut s);
    run(&mut s, "export.altium", json!({"dir": to}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["6000mil", "1000mil"], "designator": "R10"}));
    run(&mut s, "export.altium", json!({"dir": to}));
    // Also by the project opened again.
    run(&mut s, "project.save", json!({}));
    let mut s = b.open("1/cc");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["7000mil", "1000mil"], "designator": "R11"}));
    run(&mut s, "export.altium", json!({"dir": to}));
}

/// `overwrite` writes over originals that were changed, after a copy of each file it replaces, the
/// unchanged ones too. Without a copy nothing is written.
#[test]
fn what_overwrite_replaces_is_copied_first() {
    let b = Bench::new("overwrite-backup");
    copy(&b.at("v1"), &b.at("1/alt"));
    b.import("1/alt/L.PrjPcb", "1/cc");
    let mut s = b.open("1/cc");
    edit(&mut s);
    b.rename("1/alt", "1/moved");
    let to = b.at("1/moved");
    let mut project = std::fs::read(to.join("L.PrjPcb")).unwrap();
    project.extend_from_slice(b"\r\n[Mine]\r\nKept=1\r\n");
    std::fs::write(to.join("L.PrjPcb"), &project).unwrap();
    let sheet = std::fs::read(to.join("Main.SchDoc")).unwrap();
    // No copy can be made: a file is where the folder of them would be.
    std::fs::create_dir_all(b.at("store")).unwrap();
    std::fs::write(b.at("store/altium-backups"), "in the way").unwrap();
    let was = all(&to);
    let e = s.run("export.altium", json!({"dir": to, "overwrite": true})).unwrap_err().to_string();
    assert!(e.starts_with("nothing was written") && e.contains("backup"), "{e}");
    assert!(all(&to) == was);
    std::fs::remove_file(b.at("store/altium-backups")).unwrap();
    let r = run(&mut s, "export.altium", json!({"dir": to, "overwrite": true}));
    let backup = PathBuf::from(r["backup"].as_str().unwrap());
    assert!(backup.starts_with(b.at("store/altium-backups")), "{r}");
    assert_eq!(std::fs::read(backup.join("L.PrjPcb")).unwrap(), project);
    assert_eq!(std::fs::read(backup.join("Main.SchDoc")).unwrap(), sheet);
}

/// A write that fails after the copy was made says where the copy is.
#[test]
fn a_write_that_fails_after_the_backup_names_it() {
    let b = Bench::new("backup-named");
    copy(&b.at("v1"), &b.at("1/alt"));
    b.import("1/alt/L.PrjPcb", "1/cc");
    let mut s = b.open("1/cc");
    edit(&mut s);
    b.rename("1/alt", "1/moved");
    let to = b.at("1/moved");
    let mut project = std::fs::read(to.join("L.PrjPcb")).unwrap();
    project.extend_from_slice(b"\r\n[Mine]\r\nKept=1\r\n");
    std::fs::write(to.join("L.PrjPcb"), &project).unwrap();
    // The sheet is written beside its place first, and a folder is in that place.
    std::fs::create_dir(to.join(".Main.SchDoc.tmp")).unwrap();
    let was = all(&to);
    let e = s.run("export.altium", json!({"dir": to, "overwrite": true})).unwrap_err().to_string();
    assert!(all(&to) == was);
    let backup = std::fs::read_dir(b.at("store").join("altium-backups")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read(backup.join("L.PrjPcb")).unwrap(), project);
    assert!(e.starts_with("could not write the Altium files") && e.contains(&backup.display().to_string()), "{e}");
}

/// The backup holds every file the export would replace, also one still as an export wrote it.
#[test]
fn a_backup_holds_files_an_export_wrote_before() {
    let b = Bench::new("backup-made");
    // `v1` was written by an export, so the marks of its files as exported are remembered.
    b.import("v1/L.PrjPcb", "1/cc");
    let mut s = b.open("1/cc");
    edit(&mut s);
    b.rename("v1", "1/moved");
    let to = b.at("1/moved");
    let mut project = std::fs::read(to.join("L.PrjPcb")).unwrap();
    project.extend_from_slice(b"\r\n[Mine]\r\nKept=1\r\n");
    std::fs::write(to.join("L.PrjPcb"), &project).unwrap();
    let sheet = std::fs::read(to.join("Main.SchDoc")).unwrap();
    std::fs::create_dir(to.join(".Main.SchDoc.tmp")).unwrap();
    let was = all(&to);
    let e = s.run("export.altium", json!({"dir": to, "overwrite": true})).unwrap_err().to_string();
    assert!(all(&to) == was);
    let backup = std::fs::read_dir(b.at("store").join("altium-backups")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read(backup.join("L.PrjPcb")).unwrap(), project);
    assert_eq!(std::fs::read(backup.join("Main.SchDoc")).unwrap(), sheet);
    assert!(e.contains(&backup.display().to_string()), "{e}");
}
