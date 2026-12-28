//! A KiCad project that is opened and saved with no edit is the same, byte for byte, and a save that
//! cannot be whole leaves nothing.

mod common;
#[path = "common/small.rs"]
mod small;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into};
use coppercraft_model::geom::pt;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Every file in `dir` by its path from there.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let (mut open, mut out) = (vec![dir.to_path_buf()], BTreeMap::new());
    while let Some(d) = open.pop() {
        for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() { open.push(p) } else { drop(out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), std::fs::read(&p).unwrap())) }
        }
    }
    out
}

/// Open the project and save it as it is.
fn unedited(from: &Path, to: &Path) -> Result<Saved, String> {
    let i = import_project(from)?;
    save_into(&i.project, from, &i.read, to)
}

/// The project `from` saved as it is has nothing but its own bytes.
fn same(from: &Path, to: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let was = files(from.parent().unwrap());
    let s = unedited(from, to).unwrap();
    assert!(s.changed.is_empty() && s.unwritten.is_empty(), "{:?} {:?}", s.changed, s.unwritten);
    let now = files(to);
    assert_eq!(now.len(), s.files.len());
    assert!(now.iter().all(|(p, bytes)| was.get(p) == Some(bytes)));
    assert!(files(from.parent().unwrap()) == was, "the original project was changed");
    now
}

fn edit(from: &Path, change: impl Fn(String) -> String) {
    std::fs::write(from, change(std::fs::read_to_string(from).unwrap())).unwrap();
}

#[test]
fn a_project_keeps_its_bytes() {
    let dir = temp_dir("same");
    let from = small::project(&dir);
    let now: Vec<String> = same(&from, &dir.join("new/folder")).into_keys().map(|p| p.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(now, ["fp-lib-table", "own.pretty/one.kicad_mod", "small.kicad_dru", "small.kicad_pcb", "small.kicad_pro", "small.kicad_sch", "sub/below.kicad_sch"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn windows_line_ends_stay() {
    let dir = temp_dir("crlf");
    let from = small::project(&dir);
    for f in ["small.kicad_pcb", "small.kicad_sch", "sub/below.kicad_sch", "small.kicad_pro", "small.kicad_dru"] {
        edit(&from.with_file_name(f), |t| t.replace('\n', "\r\n"));
    }
    same(&from, &dir.join("out"));
    // And in a file that is changed, also in what is new.
    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let mut new = (*p.boards[0].items[0]).clone();
    (new.id, new.origin) = (p.new_id(), None);
    p.boards[0].items.push(new.into());
    save_into(&p, &from, &i.read, &dir.join("edited")).unwrap();
    let text = std::fs::read_to_string(dir.join("edited/small.kicad_pcb")).unwrap();
    assert!(text.len() > small::board().len() && text.matches('\n').count() == text.matches("\r\n").count());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_board_or_sheet_stays_missing() {
    for gone in ["small.kicad_pcb", "small.kicad_sch", "sub/below.kicad_sch", "small.kicad_pro", "small.kicad_dru"] {
        let dir = temp_dir("missing");
        let from = small::project(&dir);
        std::fs::remove_file(from.with_file_name(gone)).unwrap();
        assert!(!same(&from, &dir.join("out")).contains_key(Path::new(gone)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_sheet_outside_the_folder_is_refused() {
    let dir = temp_dir("outside");
    let from = small::project(&dir);
    std::fs::write(dir.join("shared.kicad_sch"), small::sheet(3000, &[])).unwrap();
    std::fs::write(from.with_extension("kicad_sch"), small::sheet(1000, &["../shared.kicad_sch"])).unwrap();
    let e = unedited(&from, &dir.join("out")).unwrap_err();
    assert!(e.contains("shared.kicad_sch is outside the project's folder") && !e.contains(&*dir.to_string_lossy()), "{e}");
    assert!(!dir.join("out").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_outside_the_folder_is_told_of() {
    let dir = temp_dir("library");
    let from = small::project(&dir);
    std::fs::create_dir_all(dir.join("shared.pretty")).unwrap();
    edit(&from.with_file_name("fp-lib-table"), |t| t.replace("/own.pretty", "/../shared.pretty"));
    let s = unedited(&from, &dir.join("out")).unwrap();
    assert!(s.warnings.iter().any(|w| w.contains("../shared.pretty")), "{:?}", s.warnings);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Files of KiCad 8 and 9 keep their bytes, and are not changed into something neither KiCad wrote.
#[test]
fn older_files_are_copied_but_not_changed() {
    for (board, sheet, v) in [("20240108", "20231120", 8), ("20241229", "20250114", 9)] {
        let dir = temp_dir("older");
        let from = small::project(&dir);
        edit(&from.with_extension("kicad_pcb"), |t| t.replace("20260206", board));
        for s in ["small.kicad_sch", "sub/below.kicad_sch"] {
            edit(&from.with_file_name(s), |t| t.replace("20260306", sheet));
        }
        same(&from, &dir.join("out"));
        let i = import_project(&from).unwrap();
        let mut p = i.project;
        p.boards[0].components[0].placement.at = pt(0, 0);
        let e = save_into(&p, &from, &i.read, &dir.join("edited")).unwrap_err();
        assert!(e.contains(&format!("KiCad {v} file")) && e.contains("open the project in KiCad 10"), "{e}");
        assert!(!dir.join("edited").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn the_originals_and_other_files_are_never_written_over() {
    let dir = temp_dir("over");
    let from = small::project(&dir);
    let (home, before) = (from.parent().unwrap().to_path_buf(), files(&dir));
    for to in [home.clone(), home.join("copy"), home.join("sub/../sub"), home.join("not/there"), dir.clone()] {
        let e = unedited(&from, &to).unwrap_err();
        assert!(e.contains("original KiCad project"), "{e}");
    }
    let full = dir.join("full");
    std::fs::create_dir_all(&full).unwrap();
    std::fs::write(full.join("mine.txt"), "mine").unwrap();
    assert!(unedited(&from, &full).unwrap_err().contains("has files in it"));
    assert!(unedited(&from, &full.join("mine.txt")).is_err());
    std::fs::remove_dir_all(full).unwrap();
    assert!(files(&dir) == before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_link_to_the_originals_is_seen_through() {
    let dir = temp_dir("link");
    let from = small::project(&dir);
    let home = from.parent().unwrap();
    std::os::unix::fs::symlink(home, dir.join("link")).unwrap();
    assert!(unedited(&from, &dir.join("link/new")).unwrap_err().contains("original KiCad project"));
    // A library with a link back to the project does not go on for ever.
    std::os::unix::fs::symlink(home, home.join("own.pretty/back")).unwrap();
    let s = unedited(&from, &dir.join("out")).unwrap();
    assert!(s.files.len() == 7 && s.warnings.iter().any(|w| w.contains("is a link to a folder")), "{:?}", s.warnings);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A write that fails part way leaves no files, and nothing in the way of the next.
#[cfg(unix)]
#[test]
fn a_failed_write_leaves_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("failed");
    let from = small::project(&dir);
    let locked = dir.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Whoever may write everywhere, as the build server's user may, cannot see this fail.
    if std::fs::write(locked.join("try"), "").is_err() {
        assert!(unedited(&from, &locked.join("out")).unwrap_err().starts_with("nothing was written"));
        assert!(files(&locked).is_empty());
    }
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A name that is too long for the disk is only found when the last files are written.
    let long = "x".repeat(255);
    std::fs::write(from.with_file_name("own.pretty").join(&long), "").unwrap();
    let to = dir.join("out");
    std::fs::create_dir_all(&to).unwrap();
    same(&from, &to);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The same for every project of the corpus in a format we read, with its files as they came.
#[test]
fn the_corpus_keeps_its_bytes() {
    let boards = corpus();
    if boards.is_empty() {
        return eprintln!("skipped: COPPERCRAFT_KICAD_CORPUS is not set");
    }
    let (mut run, mut old, mut empty, mut bad, mut copied) = (0, 0, 0, vec![], 0);
    for b in &boards {
        let p = match import_project(b) {
            Ok(i) => i,
            Err(e) if e.contains("KiCad 7 or older") => { old += 1; continue }
            // A file of a few bytes for a board that is not drawn yet.
            Err(e) if e.contains("has no copper layers") => { empty += 1; continue }
            Err(e) => { run += 1; bad.push(format!("not read: {e}")); continue }
        };
        run += 1;
        let dir = temp_dir("corpus");
        let home = b.parent().unwrap();
        match save_into(&p.project, b, &p.read, &dir) {
            Ok(s) => {
                let now = files(&dir);
                copied += now.len();
                let has = |x: &str| now.contains_key(Path::new(b.with_extension(x).file_name().unwrap())) == b.with_extension(x).exists();
                let whole = ["kicad_pcb", "kicad_pro", "kicad_sch", "kicad_dru"].iter().all(|x| has(x));
                if !(whole && s.changed.is_empty() && s.unwritten.is_empty() && now.iter().all(|(p, bytes)| std::fs::read(home.join(p)).unwrap() == *bytes)) {
                    bad.push(format!("changed {}, unwritten {}, whole {whole}", s.changed.len(), s.unwritten.len()));
                }
            }
            Err(e) => bad.push(e.split(':').next().unwrap().to_string()),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    eprintln!("{run} projects run, {} failed, {old} skipped as older than KiCad 8, {empty} as a board with nothing in it; {copied} files compared", bad.len());
    assert!(bad.is_empty(), "{bad:?}");
}
