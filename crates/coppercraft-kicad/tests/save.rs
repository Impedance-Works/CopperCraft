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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SaveFailure {
    FormatBoard,
    FormatSheet,
    Nets,
    Stale,
    UnsafeFolder,
    MissingAsset,
    Other,
}

impl SaveFailure {
    fn label(self) -> &'static str {
        match self {
            Self::FormatBoard => "format board",
            Self::FormatSheet => "format sheet",
            Self::Nets => "nets",
            Self::Stale => "stale",
            Self::UnsafeFolder => "unsafe folder",
            Self::MissingAsset => "missing asset",
            Self::Other => "other",
        }
    }
}

/// The kind of a refused save, without the names or wording of the project it came from.
fn save_error(e: &str) -> SaveFailure {
    let format = e.contains("is a KiCad ") && e.contains(" file, and only KiCad 10 files can be saved back")
        || e.contains("was saved by a newer KiCad (format ");
    if format {
        return if e.contains(".kicad_pcb") {
            SaveFailure::FormatBoard
        } else if e.contains(".kicad_sch") {
            SaveFailure::FormatSheet
        } else {
            SaveFailure::Other
        };
    }
    if e.contains("the nets in the KiCad files") {
        return SaveFailure::Nets;
    }
    if e.contains("is not used or not there any more") || e.contains("No such file or directory") || e.contains("not there;") || e.contains("has neither a board") {
        return SaveFailure::MissingAsset;
    }
    if e.contains("not as it was when it was imported") || e.contains("changed since it was imported") || e.contains("changed on disk") {
        return SaveFailure::Stale;
    }
    if e.contains("the folder of the original KiCad project")
        || e.contains("has files in it")
        || e.contains("is not a folder that can be made")
        || e.contains("outside the project's folder")
        || e.contains("leads out of the project's folder")
        || e.contains("holds the remains of many saves")
        || e.contains("is a link to a file elsewhere")
    {
        return SaveFailure::UnsafeFolder;
    }
    SaveFailure::Other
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

#[cfg(unix)]
#[test]
fn linked_libraries_blocks_and_tables_are_reported_and_left_out() {
    use std::os::unix::fs::symlink;
    let dir = temp_dir("linked-assets");
    let from = small::project(&dir);
    let root = from.parent().unwrap();
    let outside = dir.join("outside");
    std::fs::create_dir_all(outside.join("linked.pretty")).unwrap();
    std::fs::create_dir_all(outside.join("linked.kicad_blocks/alias.kicad_block")).unwrap();
    std::fs::create_dir_all(root.join("blocks.kicad_blocks/amp.kicad_block")).unwrap();
    std::fs::write(outside.join("linked.pretty/secret.kicad_mod"), "OUTSIDE FOOTPRINT\n").unwrap();
    std::fs::write(outside.join("linked.kicad_blocks/alias.kicad_block/alias.kicad_sch"), "OUTSIDE BLOCK\n").unwrap();
    std::fs::write(outside.join("secret.kicad_mod"), "OUTSIDE FILE FOOTPRINT\n").unwrap();
    std::fs::write(outside.join("secret.kicad_sch"), "OUTSIDE BLOCK SHEET\n").unwrap();
    std::fs::write(outside.join("sym-lib-table"), "(sym_lib_table\n  (version 7)\n  (lib (name \"outside\")(type \"KiCad\")(uri \"${KIPRJMOD}/outside.kicad_sym\")(options \"\")(descr \"\"))\n)\n").unwrap();
    std::fs::write(outside.join("outside.kicad_sym"), "OUTSIDE SYMBOL\n").unwrap();
    symlink(&outside, root.join("linked")).unwrap();
    symlink(outside.join("secret.kicad_mod"), root.join("own.pretty/link.kicad_mod")).unwrap();
    symlink(outside.join("secret.kicad_sch"), root.join("blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch")).unwrap();
    symlink(outside.join("sym-lib-table"), root.join("sym-lib-table")).unwrap();
    let fp = "(fp_lib_table\n  (version 7)\n  (lib (name \"own\")(type \"KiCad\")(uri \"${KIPRJMOD}/own.pretty\")(options \"\")(descr \"\"))\n  (lib (name \"linked\")(type \"KiCad\")(uri \"${KIPRJMOD}/linked/linked.pretty\")(options \"\")(descr \"\"))\n)\n";
    std::fs::write(root.join("fp-lib-table"), fp).unwrap();
    let blocks = "(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/blocks.kicad_blocks\")(options \"\")(descr \"\"))\n  (lib (name \"linked\")(type \"KiCad\")(uri \"${KIPRJMOD}/linked/linked.kicad_blocks\")(options \"\")(descr \"\"))\n)\n";
    std::fs::write(root.join("design-block-lib-table"), blocks).unwrap();
    let i = import_project(&from).unwrap();
    let out = dir.join("out");
    let saved = save_into(&i.project, &from, &i.read, &out).unwrap();
    let said = saved.warnings.join("\n");
    for name in ["sym-lib-table", "linked/linked.pretty", "own.pretty/link.kicad_mod", "linked/linked.kicad_blocks", "blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch"] {
        assert!(said.contains(name), "{name} was omitted without a warning: {said}");
    }
    assert!(said.contains("link") && said.contains("not in the copy"), "{said}");
    let got = files(&out);
    for gone in ["sym-lib-table", "linked/linked.pretty/secret.kicad_mod", "own.pretty/link.kicad_mod", "blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch"] {
        assert!(!got.contains_key(Path::new(gone)), "{gone} was copied through a link");
    }
    assert!(got.contains_key(Path::new("own.pretty/one.kicad_mod")) && got.contains_key(Path::new("fp-lib-table")) && got.contains_key(Path::new("design-block-lib-table")));
    for (name, bytes) in &got {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains("OUTSIDE"), "outside contents were copied into {}: {text}", name.display());
    }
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
        coppercraft_skips::skip("the_corpus_keeps_its_bytes", "COPPERCRAFT_KICAD_CORPUS");
        return;
    }
    let (mut run, mut old, mut empty, mut bad, mut copied) = (0, 0, 0, vec![], 0);
    let mut save_failed: BTreeMap<SaveFailure, usize> = BTreeMap::new();
    for b in &boards {
        let p = match import_project(b) {
            Ok(i) => i,
            Err(e) if e.contains("KiCad 7 or older") => { old += 1; continue }
            // A file of a few bytes for a board that is not drawn yet.
            Err(e) if e.contains("has no copper layers") => { empty += 1; continue }
            Err(_) => { run += 1; bad.push("not read".to_string()); continue }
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
            Err(e) => {
                let kind = save_error(&e);
                *save_failed.entry(kind).or_default() += 1;
                bad.push(format!("save {}", kind.label()));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    let counts: Vec<String> = [SaveFailure::FormatBoard, SaveFailure::FormatSheet, SaveFailure::Nets, SaveFailure::Stale, SaveFailure::UnsafeFolder, SaveFailure::MissingAsset, SaveFailure::Other]
        .into_iter().map(|k| format!("{} {}", k.label(), save_failed.get(&k).copied().unwrap_or(0))).collect();
    eprintln!("{run} projects run, {} failed, {old} skipped as older than KiCad 8, {empty} as a board with nothing in it; {copied} files compared; save errors: {}", bad.len(), counts.join(", "));
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn save_errors_tell_the_board_and_sheet_formats_apart() {
    let dir = temp_dir("format-board");
    let from = small::project(&dir);
    edit(&from.with_extension("kicad_pcb"), |t| t.replace("20260206", "20241229"));
    let i = import_project(&from).unwrap();
    let mut p = i.project;
    p.boards[0].components[0].placement.at = pt(1, 1);
    let e = save_into(&p, &from, &i.read, &dir.join("out")).unwrap_err();
    assert_eq!(save_error(&e), SaveFailure::FormatBoard, "{e}");
    assert!(!dir.join("out").exists());
    std::fs::remove_dir_all(dir).unwrap();

    let dir = temp_dir("format-sheet");
    let from = small::project(&dir);
    edit(&from.with_file_name("sub/below.kicad_sch"), |t| t.replace("20260306", "20250114"));
    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let below = p.sheets.iter_mut().find(|s| s.file.ends_with("below.kicad_sch")).unwrap();
    let text = below.items.iter_mut().find_map(|i| if let coppercraft_model::sch::Kind::Text(t) = &mut i.kind { Some(t) } else { None }).unwrap();
    text.text += " changed";
    let e = save_into(&p, &from, &i.read, &dir.join("out")).unwrap_err();
    assert_eq!(save_error(&e), SaveFailure::FormatSheet, "{e}");
    assert!(!dir.join("out").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
