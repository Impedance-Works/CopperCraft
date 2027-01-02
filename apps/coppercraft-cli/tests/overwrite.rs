//! `--save` and `convert` never replace a project that was not opened, unless `--overwrite` says so.

use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// What the command says, with a home folder of the test's own.
fn cli_in(home: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_coppercraft-cli")).args(args).env("HOME", home).env("APPDATA", home).env("XDG_DATA_HOME", home).output().unwrap();
    (out.status.success(), [out.stderr, out.stdout].map(|t| String::from_utf8_lossy(&t).into_owned()).concat())
}

fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect()
}

#[test]
fn another_project_is_replaced_only_with_overwrite() {
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-overwrite-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let cli = |args: &[&str]| cli_in(&dir.join("home"), args);
    let path = |p: &str| dir.join(p).to_string_lossy().into_owned();
    let theirs = path("theirs/one.ccprj");
    let sheet = |name: &str| json!({"name": name}).to_string();
    let (ok, text) = cli(&["do", "sch.sheet.add", &sheet("Theirs"), "--save", &theirs]);
    assert!(ok, "{text}");
    let before = files(&dir.join("theirs"));

    // An Altium design to convert, written by the exporter.
    let altium = json!({"dir": path("altium")}).to_string();
    let mine = path("mine/mine.ccprj");
    let (ok, text) = cli(&["do", "sch.sheet.add", &sheet("Mine"), "--save", &mine]);
    assert!(ok, "{text}");
    let (ok, text) = cli(&["do", "export.altium", &altium, "--open", &mine]);
    assert!(ok, "{text}");
    let source = std::fs::read_dir(dir.join("altium")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "PrjPcb")).unwrap();
    let source = source.to_string_lossy();

    let folder = path("theirs");
    let add = sheet("New");
    let save: &[&str] = &["do", "sch.sheet.add", &add, "--save", &theirs];
    let save_folder: &[&str] = &["do", "sch.sheet.add", &add, "--save", &folder];
    let convert: &[&str] = &["convert", &source, &folder];
    for args in [save, save_folder, convert] {
        let (ok, text) = cli(args);
        assert!(!ok && text.contains("--overwrite"), "{args:?}: {text}");
        assert_eq!(files(&dir.join("theirs")), before, "{args:?}");
    }
    // Asked for, the other project's sheet goes and the new one keeps its own name.
    for (args, now) in [(save, "New.ccsch"), (convert, "Mine.ccsch")] {
        let (ok, text) = cli(&[args, &["--overwrite"]].concat());
        assert!(ok, "{args:?}: {text}");
        let sheets: Vec<String> = files(&dir.join("theirs")).into_keys().filter(|f| f.ends_with(".ccsch")).collect();
        assert_eq!(sheets, [now], "{args:?}");
    }
    // The converted project does not say where its Altium files are; this computer knows.
    assert!(!files(&dir.join("theirs")).values().any(|b| String::from_utf8_lossy(b).contains("coppercraft-cli-overwrite")));
    let converted = std::fs::read_dir(dir.join("theirs")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "ccprj")).unwrap();
    let (ok, text) = cli(&["do", "project.altium_changes", "--open", &converted.to_string_lossy()]);
    assert!(ok && text.contains(r#""state": "same""#), "{text}");
    // Saving back to the project that was opened needs no flag.
    let (ok, text) = cli(&["do", "sch.sheet.add", &sheet("More"), "--open", &theirs, "--save", &theirs]);
    assert!(ok, "{text}");
    std::fs::remove_dir_all(&dir).ok();
}

/// `convert` keeps the copy of the Altium files as they were read, so a change made there before
/// the project is first opened is listed by name.
#[test]
fn convert_keeps_the_altium_files_as_they_were_read() {
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-convert-altium-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let cli = |args: &[&str]| cli_in(&dir.join("home"), args);
    let altium = dir.join("altium");
    let run = |s: &mut coppercraft_engine::Session, id: &str, v: serde_json::Value| -> serde_json::Value { s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}")) };
    let mut made = coppercraft_engine::session();
    run(&mut made, "project.new", json!({"name": "Mine"}));
    run(&mut made, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut made, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"}));
    run(&mut made, "export.altium", json!({"dir": &altium}));
    let source = altium.join("Mine.PrjPcb");
    let folder = dir.join("converted");
    let (ok, text) = cli(&["convert", &source.to_string_lossy(), &folder.to_string_lossy()]);
    assert!(ok, "{text}");
    let lib = folder.join("Mine.cclib");
    assert!(lib.is_file() && std::fs::read_to_string(&lib).unwrap().contains("RES-0603"), "convert wrote no project library at {}", lib.display());

    let mut other = coppercraft_engine::session();
    run(&mut other, "project.import_altium", json!({"path": &source}));
    let id = other.project.sheets[0].items.iter().find_map(|i| matches!(i.kind, coppercraft_model::sch::Kind::Component(_)).then_some(i.id)).unwrap();
    run(&mut other, "edit.move", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": "1000mil", "dy": 0}));
    let edited = dir.join("edited");
    run(&mut other, "export.altium", json!({"dir": &edited}));
    for f in std::fs::read_dir(&edited).unwrap().flatten() {
        std::fs::copy(f.path(), altium.join(f.file_name())).unwrap();
    }

    let converted = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "ccprj")).unwrap();
    let (ok, text) = cli(&["do", "project.altium_changes", "--open", &converted.to_string_lossy()]);
    assert!(ok && text.contains(r#""state": "changed""#) && text.contains("R1 moved") && !text.contains("no copy of the files"), "{text}");
    std::fs::remove_dir_all(&dir).ok();
}

/// `delete_file` moves the sheet's file to the system's own Trash, here one in a home of the test's.
#[cfg(target_os = "linux")]
#[test]
fn a_deleted_sheet_file_is_in_the_trash() {
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-trash-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("p/P.ccprj");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_coppercraft-cli")).args(args).env("HOME", &dir).env("XDG_DATA_HOME", dir.join("data")).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    let p = file.to_str().unwrap();
    run(&["do", "sch.sheet.add", &json!({"name": "Main"}).to_string(), "--save", p]);
    run(&["do", "sch.sheet.add", &json!({"name": "Power"}).to_string(), "--open", p, "--save", p]);
    let was = files(&dir.join("p"))["Power.ccsch"].clone();
    run(&["do", "sch.sheet.remove", &json!({"sheet": "Power", "delete_file": true}).to_string(), "--open", p, "--save", p]);
    let left = files(&dir.join("p"));
    assert!(left.contains_key("Main.ccsch") && !left.contains_key("Power.ccsch"), "{:?}", left.keys());
    assert_eq!(files(&dir.join("data/Trash/files"))["Power.ccsch"], was);
    std::fs::remove_dir_all(&dir).ok();
}

/// A library that is already in the folder, with no project beside it, is never lost: its parts stay
/// in it, and one that differs from the design's stops the conversion, `--overwrite` or not.
#[test]
fn convert_keeps_the_parts_of_a_library_already_there() {
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-convert-lib-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let cli = |args: &[&str]| cli_in(&dir.join("home"), args);
    let run = |s: &mut coppercraft_engine::Session, id: &str, v: serde_json::Value| -> serde_json::Value { s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}")) };
    // Two Altium designs of the same name, each with a part of its own.
    let design = |at: &str, part: &str| {
        let mut made = coppercraft_engine::session();
        run(&mut made, "project.new", json!({"name": "Mine"}));
        run(&mut made, "sch.sheet.add", json!({"name": "Main"}));
        run(&mut made, "sch.place.part", json!({"sheet": 0, "part": part, "at": ["1000mil", "1000mil"]}));
        run(&mut made, "export.altium", json!({"dir": dir.join(at)}));
        dir.join(at).join("Mine.PrjPcb").to_string_lossy().into_owned()
    };
    let (first, second) = (design("first", "CAP-0603"), design("second", "RES-0603"));
    let folder = dir.join("converted");
    let (ok, text) = cli(&["convert", &first, &folder.to_string_lossy()]);
    assert!(ok, "{text}");
    let library = folder.join("Mine.cclib");
    let was = std::fs::read_to_string(&library).unwrap();
    // Only the library is left in the folder.
    for f in std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file() && *p != library) {
        std::fs::remove_file(f).unwrap();
    }

    let (ok, text) = cli(&["convert", &second, &folder.to_string_lossy()]);
    assert!(ok, "{text}");
    let both = std::fs::read_to_string(&library).unwrap();
    assert!(both.contains("CAP-0603") && both.contains("RES-0603"), "{both}");

    // The user's own change to a part the design also has.
    let changed = both.replace("\"description\":\"", "\"description\":\"mine ");
    assert_ne!(changed, both, "{both}");
    std::fs::write(&library, &changed).unwrap();
    for f in std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file() && *p != library) {
        std::fs::remove_file(f).unwrap();
    }
    for args in [vec!["convert", &second], vec!["convert", &second, "--overwrite"]] {
        let folder = folder.to_string_lossy();
        let mut args = args;
        args.insert(2, &folder);
        let (ok, text) = cli(&args);
        assert!(!ok && text.contains("already has a part"), "{args:?}: {text}");
        assert_eq!(std::fs::read_to_string(&library).unwrap(), changed, "{args:?}");
    }
    assert!(was.contains("CAP-0603"));
    std::fs::remove_dir_all(&dir).ok();
}
