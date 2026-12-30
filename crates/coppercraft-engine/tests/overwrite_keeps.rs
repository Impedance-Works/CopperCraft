//! Two sessions have one project open and the second saves over the first (#1165): what the first
//! added stays in the project, in its own file.

use crate::spread::spread;
use coppercraft_engine::Session;
use coppercraft_model::{Model, pcb, sch};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn temp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("coppercraft-overwrite-{name}-{}-{t}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn open(file: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.open", json!({"path": file}));
    s
}

/// A saved project with sheet and board `Main`, open in two sessions.
fn two(dir: &Path) -> (Session, Session, PathBuf) {
    let file = dir.join("p.ccprj");
    let mut a = coppercraft_engine::session();
    run(&mut a, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut a, "pcb.board.add", json!({"name": "Main"}));
    run(&mut a, "project.save", json!({"path": file}));
    let b = open(&file);
    (a, b, file)
}

fn part(s: &mut Session, sheet: usize, name: &str) {
    run(s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["100mm", "100mm"], "designator": name}));
}

/// Each sheet with the parts on it, in project order.
fn sheets(s: &Session) -> Vec<(String, Vec<String>)> {
    s.project.sheets.iter().map(|d| (d.name.clone(), d.items.iter().filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None }).collect())).collect()
}

fn boards(s: &Session) -> Vec<(String, usize)> {
    s.project.boards.iter().map(|b| (b.name.clone(), b.items.len())).collect()
}

fn on_disk(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).flat_map(|p| if p.is_dir() { std::fs::read_dir(p).unwrap().flatten().map(|e| e.path()).collect() } else { vec![p] })
        .filter(|p| p.is_file()).map(|p| (p.clone(), std::fs::read(&p).unwrap())).collect()
}

fn of(name: &str, parts: &[&str]) -> (String, Vec<String>) {
    (name.into(), parts.iter().map(|p| p.to_string()).collect())
}

#[test]
fn a_sheet_added_by_another_session_stays() {
    let dir = temp("sheets");
    let (mut a, mut b, file) = two(&dir);
    run(&mut b, "sch.sheet.add", json!({"name": "Theirs"}));
    part(&mut b, 1, "R1");
    run(&mut b, "project.save", json!({}));
    let theirs = std::fs::read(dir.join("Theirs.ccsch")).unwrap();
    run(&mut a, "sch.sheet.add", json!({"name": "Mine"}));
    part(&mut a, 1, "R2");
    assert_eq!(a.project.sheets[1].id, b.project.sheets[1].id, "the case under test: both sessions gave the same id");
    let e = a.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("keeps Theirs.ccsch in the project") && !e.contains("takes"), "{e}");
    let r = run(&mut a, "project.save", json!({"overwrite": true}));
    assert_eq!((&r["kept"], &r["replaced"]), (&json!(["Theirs.ccsch"]), &Value::Null));
    assert_eq!(std::fs::read(dir.join("Theirs.ccsch")).unwrap(), theirs);
    let want = vec![of("Main", &[]), of("Theirs", &["R1"]), of("Mine", &["R2"])];
    assert_eq!(sheets(&open(&file)), want);
    // Saving again changes nothing, and neither does a save after Undo and Redo.
    let after = on_disk(&dir);
    let r = run(&mut a, "project.save", json!({}));
    assert_eq!(r["kept"], Value::Null);
    assert_eq!(on_disk(&dir), after);
    run(&mut a, "edit.undo", json!({}));
    run(&mut a, "project.save", json!({}));
    assert_eq!(sheets(&open(&file))[1..], [of("Theirs", &["R1"]), of("Mine", &[])]);
    run(&mut a, "edit.redo", json!({}));
    run(&mut a, "project.save", json!({}));
    assert_eq!(sheets(&open(&file)), want);
    // The other session saves over it in turn: now Mine is the one it never had.
    part(&mut b, 0, "R3");
    let r = run(&mut b, "project.save", json!({"overwrite": true}));
    assert_eq!(r["kept"], json!(["Mine.ccsch"]));
    assert_eq!(sheets(&open(&file)), [of("Main", &["R3"]), of("Theirs", &["R1"]), of("Mine", &["R2"])]);
    // Work on Theirs elsewhere is no change to what `a` has.
    let mut c = open(&file);
    run(&mut a, "project.open", json!({"path": file}));
    part(&mut c, 1, "R4");
    run(&mut c, "project.save", json!({}));
    let r = run(&mut a, "project.save", json!({"overwrite": true}));
    assert!(r["replaced"].to_string().contains("Theirs.ccsch") && r["kept"].is_null(), "it has loaded that sheet by now: {r}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_board_added_by_another_session_stays_with_its_model_and_picture() {
    let dir = temp("boards");
    let (mut a, mut b, file) = two(&dir);
    for (s, name, n) in [(&mut b, "Theirs", 1), (&mut a, "Mine", 2)] {
        run(s, "pcb.board.add", json!({"name": name}));
        let model = s.project.new_id();
        s.project.models.push(Model::new(model, name.into(), format!("STEP of {name}").into_bytes()));
        let id = s.project.new_id();
        let mut c = pcb::Component { id, origin: None, designator: "J1".into(), placement: Default::default(), footprint: Default::default(), params: vec![], unique_id: String::new(), locked: false, part: String::new() };
        c.footprint.bodies.push(pcb::Body { model: Some(model), ..pcb::Body::for_model(vec![], None) });
        s.project.boards[1].components.push(c.into());
        for y in 0..n {
            run(s, "pcb.place.line", json!({"board": 1, "layer": 0, "points": [[0, y], ["10mm", y]], "width": "0.2mm"}));
        }
    }
    let hash = b.project.add_image(b"a picture".to_vec());
    run(&mut b, "sch.sheet.add", json!({"name": "Shown"}));
    let id = b.project.new_id();
    let picture = serde_json::from_value(json!({"a": {"x": 0, "y": 0}, "b": {"x": 1000, "y": 1000}, "hash": hash})).unwrap();
    b.project.sheets[1].items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Image(picture) }.into());
    run(&mut b, "project.save", json!({}));
    assert_eq!((a.project.boards[1].id, a.project.models[0].id), (b.project.boards[1].id, b.project.models[0].id), "the case under test");
    let r = run(&mut a, "project.save", json!({"overwrite": true}));
    assert_eq!(r["kept"], json!(["Shown.ccsch", "Theirs.ccpcb"]));
    for _ in 0..2 {
        let c = open(&file);
        assert_eq!(boards(&c), [("Main".to_string(), 0), ("Theirs".into(), 1), ("Mine".into(), 2)]);
        for board in &c.project.boards[1..] {
            let model = board.components[0].footprint.bodies[0].model;
            let step = &c.project.models.iter().find(|m| Some(m.id) == model).expect("its model").step;
            assert_eq!(String::from_utf8_lossy(step), format!("STEP of {}", board.name));
        }
        assert!(c.project.images.contains_key(&hash));
        let before = on_disk(&dir);
        run(&mut a, "project.save", json!({}));
        assert_eq!(on_disk(&dir), before);
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn two_sheets_of_one_name_both_stay() {
    let dir = temp("one-name");
    let (mut a, mut b, file) = two(&dir);
    for (s, r) in [(&mut b, "R1"), (&mut a, "R2")] {
        run(s, "sch.sheet.add", json!({"name": "Power"}));
        run(s, "pcb.board.add", json!({"name": "Power"}));
        part(s, 1, r);
    }
    run(&mut a, "sch.place.sheet_symbol", json!({"sheet": 0, "child_sheet": "Power", "at": ["50mm", "50mm"]}));
    run(&mut b, "project.save", json!({}));
    let r = run(&mut a, "project.save", json!({"overwrite": true}));
    assert!(r["warnings"].to_string().contains("Power, which is new here, is now called Power 2"), "{r}");
    let c = open(&file);
    assert_eq!(sheets(&c), [of("Main", &[]), of("Power", &["R1"]), of("Power 2", &["R2"])]);
    assert_eq!(boards(&c).into_iter().map(|b| b.0).collect::<Vec<_>>(), ["Main", "Power", "Power 2"]);
    let symbol = c.project.sheets[0].items.iter().find_map(|i| if let sch::Kind::SheetSymbol(s) = &i.kind { Some(s) } else { None }).unwrap();
    assert_eq!(coppercraft_connect::child_sheet(&c.project, symbol), Some(2), "the symbol still stands for the sheet it was made for");
    let after = on_disk(&dir);
    run(&mut a, "project.save", json!({}));
    assert_eq!(on_disk(&dir), after);
    std::fs::remove_dir_all(&dir).ok();
}

/// The window goes on while a copy of its session saves: its next save writes the same documents.
#[test]
fn a_change_made_during_the_save_goes_to_the_same_files() {
    let dir = temp("meanwhile");
    let (mut a, mut b, file) = two(&dir);
    run(&mut b, "sch.sheet.add", json!({"name": "Theirs"}));
    run(&mut b, "project.save", json!({}));
    run(&mut a, "sch.sheet.add", json!({"name": "Mine"}));
    let mut copy = a.clone();
    run(&mut copy, "project.save", json!({"overwrite": true}));
    part(&mut a, 1, "R1");
    a.take_save(copy);
    run(&mut a, "project.save", json!({}));
    assert_eq!(sheets(&open(&file)), [of("Main", &[]), of("Theirs", &[]), of("Mine", &["R1"])]);
    std::fs::remove_dir_all(&dir).ok();
}

/// Only what this session never had is kept: a sheet it removed goes, and one both changed is
/// replaced, and the result says so.
#[test]
fn a_sheet_removed_here_is_taken_out_and_a_changed_one_replaced() {
    let dir = temp("removed");
    let (mut a, _, file) = two(&dir);
    run(&mut a, "sch.sheet.add", json!({"name": "Old"}));
    run(&mut a, "project.save", json!({}));
    let mut b = open(&file);
    part(&mut b, 0, "R1");
    run(&mut b, "project.save", json!({}));
    run(&mut a, "sch.sheet.remove", json!({"sheet": "Old"}));
    let e = a.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("replaces Main.ccsch") && e.contains("takes Old.ccsch out of the project"), "{e}");
    let r = run(&mut a, "project.save", json!({"overwrite": true}));
    assert_eq!((&r["replaced"], &r["taken_out"], &r["kept"]), (&json!(["Main.ccsch"]), &json!(["Old.ccsch"]), &Value::Null));
    assert_eq!(sheets(&open(&file)), [of("Main", &[])]);
    assert!(dir.join("Old.ccsch").is_file());
    std::fs::remove_dir_all(&dir).ok();
}

/// Save As onto the project's own file is a save too, and keeps knowing its own new sheets.
#[test]
fn save_as_onto_its_own_file_keeps_theirs() {
    let dir = temp("save-as");
    let (mut a, mut b, file) = two(&dir);
    run(&mut b, "sch.sheet.add", json!({"name": "Theirs"}));
    run(&mut b, "project.save", json!({}));
    run(&mut a, "sch.sheet.add", json!({"name": "Mine"}));
    let r = run(&mut a, "project.save_as", json!({"path": file, "overwrite": true}));
    assert_eq!(r["kept"], json!(["Theirs.ccsch"]));
    run(&mut a, "sch.sheet.add", json!({"name": "Later"}));
    run(&mut a, "project.save_as", json!({"path": file}));
    run(&mut a, "project.save", json!({}));
    assert_eq!(sheets(&open(&file)).into_iter().map(|s| s.0).collect::<Vec<_>>(), ["Main", "Theirs", "Mine", "Later"]);
    std::fs::remove_dir_all(&dir).ok();
}

/// Save Copy As onto the open project's own file is refused: the next save stays a save, keeping
/// the other session's sheet instead of a copy of one.
#[test]
fn save_copy_onto_the_open_file_is_refused() {
    let dir = temp("copy-own");
    let (mut a, mut b, file) = two(&dir);
    run(&mut b, "sch.sheet.add", json!({"name": "Extra"}));
    part(&mut b, 1, "R1");
    run(&mut b, "project.save", json!({}));
    run(&mut a, "sch.sheet.add", json!({"name": "Extra"}));
    part(&mut a, 1, "R2");
    let held = on_disk(&dir);
    for overwrite in [false, true] {
        let e = a.run("project.save_copy", json!({"path": file, "overwrite": overwrite})).unwrap_err().to_string();
        assert!(e.contains("open project") && e.contains("project.save") && e.contains("instead"), "{e}");
    }
    assert_eq!(on_disk(&dir), held, "a refused copy writes nothing");
    assert_eq!(a.path.as_deref(), Some(file.as_path()));
    let r = run(&mut a, "project.save", json!({"overwrite": true}));
    assert!(r["warnings"].to_string().contains("Extra, which is new here, is now called Extra 2"), "{r}");
    assert_eq!(sheets(&open(&file)).into_iter().map(|s| s.0).collect::<Vec<_>>(), ["Main", "Extra", "Extra 2"]);
    let after = on_disk(&dir);
    run(&mut a, "project.save", json!({}));
    assert_eq!(on_disk(&dir), after);
    std::fs::remove_dir_all(&dir).ok();
}

/// An id this session once saved and gave up can come back as somebody else's sheet or board.
#[test]
fn an_id_known_here_is_not_the_document_known_here() {
    for (add, remove, key, ext) in [("sch.sheet.add", "sch.sheet.remove", "sheet", "ccsch"), ("pcb.board.add", "pcb.board.remove", "board", "ccpcb")] {
        for undo in [false, true] {
            let dir = temp("used-again");
            let (mut a, mut b, file) = two(&dir);
            run(&mut a, add, json!({"name": "Mine"}));
            run(&mut a, "project.save", json!({}));
            let id = |s: &Session| if key == "sheet" { s.project.sheets[1].id } else { s.project.boards[1].id };
            let was = id(&a);
            run(&mut a, remove, json!({key: "Mine"}));
            run(&mut a, "project.save", json!({}));
            run(&mut b, add, json!({"name": "Theirs"}));
            assert_eq!(id(&b), was, "the case under test: the id is used again");
            run(&mut b, "project.save", json!({"overwrite": true}));
            let (theirs, mine) = (dir.join(format!("Theirs.{ext}")), dir.join(format!("Mine.{ext}")));
            let before = std::fs::read(&theirs).unwrap();
            if undo { run(&mut a, "edit.undo", json!({})); } else { part(&mut a, 0, "R9"); }
            let e = a.run("project.save", json!({})).unwrap_err().to_string();
            assert!(e.contains(&format!("keeps Theirs.{ext}")) && !e.contains("takes"), "{e}");
            let r = run(&mut a, "project.save", json!({"overwrite": true}));
            assert_eq!(r["kept"], json!([format!("Theirs.{ext}")]), "{r}");
            assert_eq!(std::fs::read(&theirs).unwrap(), before);
            let c = open(&file);
            let names: Vec<String> = if key == "sheet" { sheets(&c).into_iter().map(|s| s.0).collect() } else { boards(&c).into_iter().map(|b| b.0).collect() };
            assert_eq!(names, if undo { vec!["Main", "Theirs", "Mine"] } else { vec!["Main", "Theirs"] });
            // Back in the file it had, not in a second one beside it.
            assert!(mine.is_file());
            assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|x| x == ext)).count(), 3);
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}

#[test]
fn a_change_to_the_project_itself_is_told() {
    let dir = temp("own-content");
    let (mut a, mut b, file) = two(&dir);
    run(&mut b, "sch.sheet.add", json!({"name": "Theirs"}));
    run(&mut b, "project.save", json!({}));
    assert_eq!(a.fate_on_disk().project, None, "a sheet more in the list is no change to it");
    run(&mut b, "project.variant.add", json!({"name": "V"}));
    run(&mut b, "project.save", json!({}));
    part(&mut a, 0, "R9");
    let e = a.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains("in p.ccprj") && e.contains("variants") && e.contains("keeps Theirs.ccsch"), "{e}");
    let r = run(&mut a, "project.save", json!({"overwrite": true}));
    assert_eq!((&r["replaced"], &r["kept"]), (&json!(["p.ccprj"]), &json!(["Theirs.ccsch"])));
    assert!(r["warnings"].to_string().contains("variants"), "{r}");
    assert!(open(&file).project.variants.is_empty(), "what it said");
    let r = run(&mut a, "project.save", json!({}));
    assert!(r["replaced"].is_null() && r["warnings"].as_array().is_none_or(Vec::is_empty), "{r}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A project file that has been deleted or renamed does not hide a document somebody else changed.
#[test]
fn a_missing_project_file_does_not_hide_a_changed_document() {
    for rename in [false, true] {
        let dir = temp("gone-list-changed");
        let (mut a, mut b, file) = two(&dir);
        part(&mut b, 0, "R1");
        run(&mut b, "project.save", json!({}));
        let theirs = std::fs::read(dir.join("Main.ccsch")).unwrap();
        let moved = dir.join("moved.ccprj");
        if rename { std::fs::rename(&file, &moved).unwrap(); } else { std::fs::remove_file(&file).unwrap(); }
        let e = a.run("project.save", json!({})).unwrap_err().to_string();
        assert!(e.contains("Main.ccsch") && e.contains("changed on disk since"), "{rename}: {e}");
        assert_eq!(std::fs::read(dir.join("Main.ccsch")).unwrap(), theirs, "{rename}");
        run(&mut a, "project.save", json!({"overwrite": true}));
        assert!(file.is_file(), "{rename}");
        assert_eq!(sheets(&open(&file)), [of("Main", &[])], "{rename}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `Power.ccsch` and `power.ccsch` are one file on macOS and Windows.
#[test]
fn a_name_that_differs_in_case_from_an_unreadable_sheet_is_taken() {
    let dir = temp("case");
    let (mut a, mut b, file) = two(&dir);
    run(&mut b, "sch.sheet.add", json!({"name": "Power"}));
    run(&mut b, "project.save", json!({}));
    let broken = "<<<<<<< ours\n";
    std::fs::write(dir.join("Power.ccsch"), broken).unwrap();
    run(&mut a, "sch.sheet.add", json!({"name": "power"}));
    run(&mut a, "project.save", json!({"overwrite": true}));
    assert_eq!(std::fs::read_to_string(dir.join("Power.ccsch")).unwrap(), broken);
    let listed: Vec<String> = std::fs::read_to_string(&file).unwrap().lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()?["sheet"]["path"].as_str().map(str::to_lowercase)).collect();
    assert_eq!((listed.len(), listed.iter().collect::<std::collections::BTreeSet<_>>().len()), (3, 3), "{listed:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// `s` autosaves and crashes. Returns the autosave.
fn crash(s: Session) -> PathBuf {
    let autosave = coppercraft_engine::autosave::write(&s).unwrap();
    coppercraft_engine::autosave::let_go(&s);
    autosave
}

/// A new session that opens the project and takes the autosave back.
fn recover(file: &Path) -> Session {
    let mut s = open(file);
    run(&mut s, "project.recover", json!({}));
    s
}

/// As 0.2.0 wrote it: without what the session knew of the project on disk.
fn as_0_2_0(autosave: &Path) {
    let _ = std::fs::remove_file(autosave.with_file_name("known.json"));
}

/// The first save after a recovery with nobody else at work: only one from an autosave of 0.2.0 asks.
fn first_save(s: &mut Session, old: bool) -> Value {
    if old {
        s.run("project.save", json!({})).unwrap_err();
    }
    run(s, "project.save", json!({"overwrite": old}))
}

/// Save what was recovered: `theirs` must stay as they are, and be told of once.
fn save_recovered(s: &mut Session, theirs: &[PathBuf]) {
    let held: Vec<_> = theirs.iter().map(|f| std::fs::read(f).unwrap()).collect();
    let names: Vec<_> = theirs.iter().map(|f| f.file_name().unwrap().to_str().unwrap()).collect();
    let e = s.run("project.save", json!({})).unwrap_err().to_string();
    assert!(e.contains(&format!("keeps {} in the project", names.join(", "))), "{e}");
    let r = run(s, "project.save", json!({"overwrite": true}));
    assert_eq!(r["kept"], json!(names), "{r}");
    assert_eq!(theirs.iter().map(|f| std::fs::read(f).unwrap()).collect::<Vec<_>>(), held);
    assert_eq!(run(s, "project.save", json!({}))["kept"], Value::Null, "told once");
}

#[test]
fn recovering_keeps_what_was_saved_meanwhile() {
    for (old, mine) in [(false, true), (false, false), (true, true), (true, false)] {
        let dir = temp("recover");
        let (mut a, mut b, file) = two(&dir);
        part(&mut a, 0, "R2");
        if mine {
            run(&mut a, "sch.sheet.add", json!({"name": "Mine"}));
            run(&mut a, "pcb.board.add", json!({"name": "Mine"}));
        }
        let autosave = crash(a);
        if old {
            as_0_2_0(&autosave);
        }
        run(&mut b, "sch.sheet.add", json!({"name": "Theirs"}));
        part(&mut b, 1, "R1");
        run(&mut b, "pcb.board.add", json!({"name": "Theirs"}));
        run(&mut b, "project.save", json!({}));
        let mut c = recover(&file);
        save_recovered(&mut c, &[dir.join("Theirs.ccsch"), dir.join("Theirs.ccpcb")]);
        let now = open(&file);
        let mut want = vec![of("Main", &["R2"]), of("Theirs", &["R1"])];
        let mut names = vec!["Main", "Theirs"];
        if mine {
            want.push(of("Mine", &[]));
            names.push("Mine");
        }
        let (mut got, mut got_boards) = (sheets(&now), boards(&now).into_iter().map(|b| b.0).collect::<Vec<_>>());
        for v in [&mut got, &mut want] { v.sort() }
        got_boards.sort();
        names.sort();
        assert_eq!((got, got_boards), (want, names.iter().map(|n| n.to_string()).collect()), "0.2.0: {old}, mine: {mine}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// #1191: the crashed session knew Mine, which somebody else took out before adding a sheet and a
/// board of their own that got the same ids. Theirs are not the known ones moved to another file.
#[test]
fn recovering_keeps_what_got_a_known_id() {
    let dir = temp("recover-known-id");
    let (mut a, mut b, file) = two(&dir);
    add(&mut a, "Mine");
    run(&mut a, "project.save", json!({}));
    let ids = ids_of(&a);
    part(&mut a, 1, "R2");
    crash(a);
    later();
    let mut c = open(&file);
    run(&mut c, "sch.sheet.remove", json!({"sheet": "Mine"}));
    run(&mut c, "pcb.board.remove", json!({"board": "Mine"}));
    run(&mut c, "project.save", json!({}));
    add(&mut b, "Theirs");
    part(&mut b, 1, "R1");
    assert_eq!(ids_of(&b), ids, "the case under test: the ids are used again");
    run(&mut b, "project.save", json!({"overwrite": true}));
    let mut c = open(&file);
    assert_eq!(run(&mut c, "project.recover", json!({}))["newer"], json!(["Theirs.ccpcb", "Theirs.ccsch", "p.ccprj"]));
    save_recovered(&mut c, &[dir.join("Theirs.ccsch"), dir.join("Theirs.ccpcb")]);
    let mut got = sheets(&open(&file));
    got.sort();
    assert_eq!(got, [of("Main", &[]), of("Mine", &["R2"]), of("Theirs", &["R1"])]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #1191: the files changed places in the project since the autosave, as after a git pull: a sheet
/// added first, the others turned round and one renamed. Each sheet and board here is saved to its
/// own file all the same, found by its id.
#[test]
fn recovering_saves_each_document_to_its_own_file() {
    for old in [false, true] {
        let dir = temp("recover-own-file");
        let (mut a, mut b, file) = two(&dir);
        for name in ["Two", "Three"] { add(&mut a, name) }
        run(&mut a, "project.save", json!({}));
        run(&mut b, "project.open", json!({"path": file}));
        let id_in = |f: &str| serde_json::from_str::<Value>(std::fs::read_to_string(dir.join(f)).unwrap().lines().next().unwrap()).unwrap()["id"].clone();
        let files = ["Main.ccsch", "Two.ccsch", "Three.ccsch", "Two.ccpcb", "Three.ccpcb"];
        let ids = files.map(id_in);
        for (k, r) in [(0, "R1"), (1, "R2"), (2, "R3")] { part(&mut a, k, r) }
        let autosave = crash(a);
        if old {
            as_0_2_0(&autosave);
        }
        add(&mut b, "Theirs");
        b.project.sheets.reverse();
        b.project.boards.reverse();
        run(&mut b, "sch.sheet.set", json!({"sheet": 2, "name": "Zwei"}));
        run(&mut b, "project.save", json!({}));
        // A pull gives its files a time of its own: before the autosave, so 0.2.0's says nothing of them.
        let day = std::time::Duration::from_secs(86400);
        for f in std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().is_file()) {
            std::fs::File::options().write(true).open(f.path()).unwrap().set_modified(std::time::SystemTime::now() - day).unwrap();
        }
        let mut c = recover(&file);
        save_recovered(&mut c, &[dir.join("Theirs.ccsch"), dir.join("Theirs.ccpcb")]);
        assert_eq!(files.map(id_in), ids, "0.2.0: {old}");
        let mut got = sheets(&open(&file));
        got.sort();
        assert_eq!(got, [of("Main", &["R1"]), of("Theirs", &[]), of("Three", &["R3"]), of("Two", &["R2"])], "0.2.0: {old}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// #1191: an unsaved change of the sheets' order is work the files lack.
#[test]
fn an_unsaved_order_is_offered_with_the_files_saved_since() {
    for old in [false, true] {
        let dir = temp("recover-order");
        let (mut a, mut b, file) = two_sheets(&dir);
        a.project.sheets.reverse();
        a.dirty = true;
        let autosave = crash(a);
        if old {
            as_0_2_0(&autosave);
        }
        later();
        // Saved with nothing new in it.
        run(&mut b, "project.save", json!({}));
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text + "\n").unwrap();
        let mut c = coppercraft_engine::session();
        let opened = run(&mut c, "project.open", json!({"path": file}));
        assert_eq!(opened["recovery"]["older_than_files"], json!(true), "0.2.0: {old}: {opened}");
        let newer = opened["recovery"]["newer"].clone();
        assert!(newer.as_array().unwrap().contains(&json!("p.ccprj")), "{newer}");
        assert_eq!(run(&mut c, "project.recover", json!({}))["newer"], newer);
        assert_eq!(sheets(&c).iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["Two", "Main"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The same name and the same id: only the record, or the time it was saved, tells them apart.
#[test]
fn recovering_keeps_both_of_one_name() {
    for old in [false, true] {
        let dir = temp("recover-twins");
        let (mut a, mut b, file) = two(&dir);
        for (s, r) in [(&mut a, "R2"), (&mut b, "R1")] {
            run(s, "sch.sheet.add", json!({"name": "Power"}));
            part(s, 1, r);
            run(s, "pcb.board.add", json!({"name": "Power"}));
        }
        run(&mut b, "pcb.place.via", json!({"board": 1, "at": [0, 0], "diameter": 600_000, "hole": 300_000}));
        assert_eq!(a.project.sheets[1].id, b.project.sheets[1].id, "the case under test");
        let autosave = crash(a);
        if old {
            as_0_2_0(&autosave);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        run(&mut b, "project.save", json!({}));
        let mut c = recover(&file);
        save_recovered(&mut c, &[dir.join("Power.ccsch"), dir.join("Power.ccpcb")]);
        let now = open(&file);
        let mut got = sheets(&now);
        got.sort();
        assert_eq!(got, [of("Main", &[]), of("Power", &["R1"]), of("Power 2", &["R2"])], "0.2.0: {old}");
        let mut got = boards(&now);
        got.sort();
        assert_eq!(got.iter().map(|b| (b.0.as_str(), b.1)).collect::<Vec<_>>(), [("Main", 0), ("Power", 1), ("Power 2", 0)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// With nobody else at work, a recovery has nothing to keep: also where a file is not named after
/// its sheet, and a sheet removed before the crash stays removed.
#[test]
fn recovering_alone_makes_no_copies() {
    for old in [false, true] {
        let dir = temp("recover-alone");
        let (mut a, _, file) = two(&dir);
        run(&mut a, "sch.sheet.add", json!({"name": "Gone"}));
        run(&mut a, "project.save", json!({}));
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::rename(dir.join("Main.ccsch"), dir.join("sub/Core.ccsch")).unwrap();
        std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace("Main.ccsch", "sub/Core.ccsch")).unwrap();
        let mut a = open(&file);
        part(&mut a, 0, "R2");
        later();
        if !old {
            run(&mut a, "sch.sheet.remove", json!({"sheet": 1}));
        }
        let autosave = crash(a);
        if old {
            as_0_2_0(&autosave);
        }
        let mut c = recover(&file);
        let r = first_save(&mut c, old);
        assert_eq!(r["kept"], Value::Null, "{r}");
        let mut want = vec![of("Main", &["R2"])];
        want.extend(old.then(|| of("Gone", &[])));
        assert_eq!(sheets(&open(&file)), want, "0.2.0: {old}");
        assert!(dir.join("sub/Core.ccsch").exists() && !dir.join("Main.ccsch").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// File times are in steps of some milliseconds: what comes after this is later.
fn later() {
    std::thread::sleep(std::time::Duration::from_millis(20));
}

/// What a save would ask about: the files that changed, and what becomes of them.
fn asks(s: &Session) -> (Vec<String>, String) {
    let mut changed = s.changed_on_disk();
    changed.sort();
    let fate = if changed.is_empty() { String::new() } else { s.fate_on_disk().text() };
    (changed, fate)
}

type Work = fn(&mut Session);

/// What somebody else may do to a project with the sheets Main and Two.
const THEIRS: [(&str, Work); 5] = [
    ("changed", |b| part(b, 0, "R1")),
    ("variant", |b| { run(b, "project.variant.add", json!({"name": "V"})); }),
    ("removed", |b| { run(b, "sch.sheet.remove", json!({"sheet": "Two"})); }),
    ("renamed", |b| { run(b, "sch.sheet.set", json!({"sheet": 1, "name": "Zwei"})); }),
    ("added", |b| add(b, "Theirs")),
];

/// [`two`] with a sheet Two as well.
fn two_sheets(dir: &Path) -> (Session, Session, PathBuf) {
    let (mut a, _, file) = two(dir);
    run(&mut a, "sch.sheet.add", json!({"name": "Two"}));
    run(&mut a, "project.save", json!({}));
    later();
    (open(&file), open(&file), file)
}

/// A save after a recovery asks about what a save without the crash would have, by the same names,
/// also when they saved before the last autosave, and after a second crash.
#[test]
fn a_save_after_a_recovery_asks_as_without_the_crash() {
    for (what, theirs) in THEIRS {
        for before in [false, true] {
            let dir = temp("recover-asks");
            let (mut a, mut b, file) = two_sheets(&dir);
            part(&mut a, 0, "R2");
            theirs(&mut b);
            if before {
                run(&mut b, "project.save", json!({}));
                later();
            }
            let alive = a.clone();
            crash(a);
            later();
            if !before {
                run(&mut b, "project.save", json!({}));
            }
            let held = on_disk(&dir);
            let want = asks(&alive);
            assert!(!want.0.is_empty(), "the case under test");
            let mut c = coppercraft_engine::session();
            let opened = run(&mut c, "project.open", json!({"path": file}));
            assert_eq!(opened["recovery"]["older_than_files"], json!(true), "{what}, before the autosave: {before}");
            run(&mut c, "project.recover", json!({}));
            assert_eq!(asks(&c), want, "{what}, before the autosave: {before}");
            part(&mut c, 0, "R3");
            crash(c);
            let mut d = recover(&file);
            assert_eq!(asks(&d), want, "{what}, before the autosave: {before}, twice");
            d.run("project.save", json!({})).unwrap_err();
            assert_eq!(on_disk(&dir), held, "a refused save writes nothing");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// An autosave that does not say what the files held, or says it in no way that can be read: the
/// next save asks, whenever somebody saved, whatever time the files have, and also when nobody
/// did. It does not say that the files changed, and asks once.
#[test]
fn a_recovery_that_knows_nothing_asks_once() {
    let nobody: (&str, Work) = ("nothing", |_| ());
    spread(THEIRS.into_iter().chain([nobody]), |(what, theirs)| {
        for (note, before, aged) in [(None, true, false), (None, false, false), (None, false, true), (Some(""), true, false), (Some("{"), false, false), (Some("[]"), true, false), (Some("null"), false, true), (Some("{\"x\":1}"), true, false)] {
            let dir = temp("recover-unknown");
            let (mut a, mut b, file) = two_sheets(&dir);
            part(&mut a, 0, "R2");
            theirs(&mut b);
            if before {
                run(&mut b, "project.save", json!({}));
                later();
            }
            let known = crash(a).with_file_name("known.json");
            match note {
                Some(text) => std::fs::write(&known, text).unwrap(),
                None => std::fs::remove_file(&known).unwrap(),
            }
            later();
            if !before && what != "nothing" {
                run(&mut b, "project.save", json!({}));
            }
            if aged {
                let day = std::time::Duration::from_secs(86400);
                for f in std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().is_file()) {
                    std::fs::File::options().write(true).open(f.path()).unwrap().set_modified(std::time::SystemTime::now() - day).unwrap();
                }
            }
            let case = format!("{what} {note:?}, before: {before}, aged: {aged}");
            let held = on_disk(&dir);
            // A second crash before the answer: still asked.
            crash(recover(&file));
            let mut c = recover(&file);
            for _ in 0..2 {
                let e = c.run("project.save", json!({})).expect_err(&case).to_string();
                assert!(e.contains("cannot tell whether") && e.contains("\"overwrite\": true"), "{case}: {e}");
                assert!(!e.contains("changed on disk since") && !e.contains("which changed") && !e.contains("added there since"), "{case}: {e}");
                assert_eq!(on_disk(&dir), held, "a refused save writes nothing");
            }
            let r = run(&mut c, "project.save", json!({"overwrite": true}));
            assert!(!["changed on disk", "added on disk"].iter().any(|w| r["warnings"].to_string().contains(w)), "{case}: {r}");
            part(&mut c, 0, "R3");
            run(&mut c, "project.save", json!({}));
            part(&mut c, 0, "R4");
            crash(c);
            run(&mut recover(&file), "project.save", json!({}));
            let _ = std::fs::remove_dir_all(&dir);
        }
    });
}

/// A 0.2.0 autosave, and an older board of somebody else with the id of one here: only one as
/// `pcb.board.add` makes it is empty, and the same goes for a sheet.
#[test]
fn an_older_board_with_something_set_is_not_an_empty_one() {
    let sets: [(&str, Work); 5] = [
        ("outline", |b| { run(b, "pcb.outline.rect", json!({"board": 1, "a": [0, 0], "b": ["50mm", "40mm"]})); }),
        ("rules", |b| b.project.boards[1].rules.truncate(1)),
        ("stack", |b| b.project.boards[1].stack.layers[1].thickness += 1),
        ("size", |b| b.project.sheets[1].size.x += 1),
        ("params", |b| { run(b, "sch.sheet.set", json!({"sheet": 1, "title": "Power"})); }),
    ];
    for (what, set) in sets {
        let dir = temp("recover-not-empty");
        let (mut a, mut b, file) = two(&dir);
        add(&mut a, "Mine");
        add(&mut b, "Theirs");
        assert_eq!(ids_of(&a), ids_of(&b), "the case under test");
        set(&mut b);
        run(&mut b, "project.save", json!({}));
        later();
        as_0_2_0(&crash(a));
        let theirs = dir.join(if matches!(what, "size" | "params") { "Theirs.ccsch" } else { "Theirs.ccpcb" });
        let held = std::fs::read(&theirs).unwrap();
        let mut c = recover(&file);
        c.run("project.save", json!({})).unwrap_err();
        let r = run(&mut c, "project.save", json!({"overwrite": true}));
        assert_eq!(r["kept"], json!([theirs.file_name().unwrap().to_str().unwrap()]), "{what}");
        assert_eq!(std::fs::read(&theirs).unwrap(), held, "{what}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A 0.2.0 autosave, and an older file whose sheet has the id of one here but another name: ours
/// renamed when they share something, and else somebody else's, which stays.
#[test]
fn an_older_file_of_another_name_is_ours_only_when_it_shares_something() {
    let dir = temp("recover-other-name");
    let (mut a, mut b, file) = two(&dir);
    for (s, name, r) in [(&mut a, "Mine", "R2"), (&mut b, "Theirs", "R1")] {
        add(s, name);
        part(s, 1, r);
    }
    run(&mut b, "pcb.place.via", json!({"board": 1, "at": [0, 0], "diameter": 600_000, "hole": 300_000}));
    assert_eq!(ids_of(&a), ids_of(&b), "the case under test");
    run(&mut b, "project.save", json!({}));
    later();
    as_0_2_0(&crash(a));
    let mut c = recover(&file);
    save_recovered(&mut c, &[dir.join("Theirs.ccsch"), dir.join("Theirs.ccpcb")]);

    // An item of Mine still has the id of one of Theirs. Opening gives it a new one, and until a
    // save writes that, a 0.2.0 autosave shares nothing with the file and asks (a question too many).
    let mine = || std::fs::read(dir.join("Mine.ccsch")).unwrap();
    let (was, mut b) = (mine(), open(&file));
    run(&mut b, "project.save", json!({}));
    assert_ne!(mine(), was, "the new ids");
    for (sheet, name) in [("Theirs", "New"), ("Mine", "Newer")] {
        let sheet = b.project.sheets.iter().position(|s| s.name == sheet).unwrap();
        run(&mut b, "sch.sheet.set", json!({"sheet": sheet, "name": name}));
        part(&mut b, sheet, if name == "New" { "R7" } else { "R8" });
    }
    let want = sheets(&b);
    later();
    as_0_2_0(&crash(b));
    let r = first_save(&mut recover(&file), true);
    assert_eq!((&r["kept"], sheets(&open(&file))), (&Value::Null, want));
    let _ = std::fs::remove_dir_all(&dir);
}

/// With nobody else at work a save after a recovery never asks, but once without a note of the
/// files, and makes no copies: whatever was done, after one crash or two, and wherever the autosave got its time from.
#[test]
fn a_recovery_alone_never_asks() {
    let mine: [(&str, Work); 4] = [
        ("changed", |a| part(a, 0, "R2")),
        ("renamed", |a| { run(a, "sch.sheet.set", json!({"sheet": 0, "name": "Power"})); part(a, 0, "R2") }),
        ("added", |a| add(a, "Mine")),
        ("removed", |a| { run(a, "sch.sheet.remove", json!({"sheet": "Two"})); }),
    ];
    spread(mine, |(what, work)| {
        // An old autosave does not tell a sheet removed here from one that somebody added.
        for old in [false, true].into_iter().filter(|old| !old || what != "removed") {
            for moved in [None, Some(false), Some(true)].into_iter().filter(|m| !old || m.is_none()) {
                let dir = temp("recover-nobody");
                let (mut a, _, file) = two_sheets(&dir);
                work(&mut a);
                let want = (sheets(&a), boards(&a));
                let autosave = crash(a);
                if old {
                    as_0_2_0(&autosave);
                }
                if let Some(ahead) = moved {
                    let (now, day) = (std::time::SystemTime::now(), std::time::Duration::from_secs(86400));
                    for f in std::fs::read_dir(autosave.parent().unwrap()).unwrap().flatten() {
                        std::fs::File::options().write(true).open(f.path()).unwrap().set_modified(if ahead { now + day } else { now - day }).unwrap();
                    }
                }
                let mut c = coppercraft_engine::session();
                let opened = run(&mut c, "project.open", json!({"path": file}));
                assert!(opened["recovery"].is_object() && opened["recovery"].get("older_than_files").is_none(), "{opened}");
                run(&mut c, "project.recover", json!({}));
                assert_eq!(!asks(&c).0.is_empty(), old, "{what}, 0.2.0: {old}, moved: {moved:?}");
                crash(c);
                let mut d = recover(&file);
                let r = first_save(&mut d, old);
                assert_eq!(r["kept"], Value::Null, "{r}");
                let now = open(&file);
                assert_eq!((sheets(&now), boards(&now)), want, "{what}, 0.2.0: {old}, moved: {moved:?}");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    });
}

/// Three sessions work, save, crash and recover in any order: one that recovered asks what the one
/// that crashed would have, each time.
#[test]
fn random_recoveries_ask_as_without_the_crash() {
    let runs: u64 = std::env::var("RECOVER_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(25);
    let first: u64 = std::env::var("RECOVER_SEED").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let each = spread(first..first + runs, |seed| {
        let (mut recovered, mut asked) = (0, 0);
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1;
        let mut r = |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) % n };
        let dir = temp("recover-random");
        let (a, b, file) = two_sheets(&dir);
        let mut all = [a, b, open(&file)];
        // What each would ask had it never crashed.
        let mut alive: [Option<Session>; 3] = [None, None, None];
        let mut log = vec![];
        for n in 0..20 {
            let w = r(3) as usize;
            let s = &mut all[w];
            let many = s.project.sheets.len() > 1;
            let what = r(12);
            log.push((w, what));
            match what {
                0 | 1 => part(s, 0, &format!("R{n}")),
                2 => add(s, &format!("S{n}")),
                3 => { run(s, "project.variant.add", json!({"name": format!("V{n}")})); }
                4 if many => { run(s, "sch.sheet.remove", json!({"sheet": 1})); }
                5 if many => { run(s, "sch.sheet.set", json!({"sheet": 1, "name": format!("N{n}")})); }
                6..=8 if s.dirty => {
                    let twin = alive[w].take().unwrap_or_else(|| s.clone());
                    crash(s.clone());
                    let mut c = coppercraft_engine::session();
                    let opened = run(&mut c, "project.open", json!({"path": file}));
                    if opened["recovery"].is_null() {
                        // Somebody saved the same: there is nothing to get back.
                        *s = c;
                        continue;
                    }
                    run(&mut c, "project.recover", json!({}));
                    (*s, alive[w]) = (c, Some(twin));
                    recovered += 1;
                }
                _ => {
                    let before = on_disk(&dir);
                    let (changed, _) = asks(s);
                    let refused = s.run("project.save", json!({})).is_err();
                    assert_eq!(refused, !changed.is_empty(), "seed {seed}: {log:?}");
                    if refused {
                        asked += 1;
                        assert_eq!(on_disk(&dir), before, "seed {seed}: {log:?}");
                        run(s, "project.save", json!({"overwrite": true}));
                    }
                    alive[w] = None;
                }
            }
            for (s, twin) in all.iter().zip(&alive).filter_map(|(s, t)| Some((s, t.as_ref()?))) {
                assert_eq!(asks(s).0, asks(twin).0, "seed {seed}: {log:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        (recovered, asked)
    });
    let (recovered, asked) = each.iter().fold((0, 0), |(r, a), (more_r, more_a)| (r + more_r, a + more_a));
    println!("seeds {first} to {}: {recovered} recoveries, {asked} saves asked", first + runs - 1);
    assert!(recovered > 0 && asked > 0);
}

/// Add a sheet and a board called `name`.
fn add(s: &mut Session, name: &str) {
    run(s, "sch.sheet.add", json!({"name": name}));
    run(s, "pcb.board.add", json!({"name": name}));
}

/// `Old` was saved and undone, and `New` added: each must have its own ids and files.
fn old_and_new_apart(s: &mut Session, dir: &Path, old: &[coppercraft_model::Id]) {
    let held = |ext: &str| std::fs::read(dir.join(format!("Old.{ext}"))).unwrap();
    let was = (held("ccsch"), held("ccpcb"));
    add(s, "New");
    let ids = [s.project.sheets[1].id, s.project.boards[1].id];
    assert!(ids.iter().all(|id| !old.contains(id)), "{ids:?} were given before: {old:?}");
    run(s, "project.save", json!({}));
    assert_eq!((held("ccsch"), held("ccpcb")), was, "the undone ones' files stay as they were");
    assert!(dir.join("New.ccsch").exists() && dir.join("New.ccpcb").exists());
    let after = on_disk(dir);
    run(s, "project.save", json!({}));
    assert_eq!(on_disk(dir), after, "saving twice gives the same bytes");
}

fn ids_of(s: &Session) -> Vec<coppercraft_model::Id> {
    s.project.sheets.iter().map(|d| d.id).chain(s.project.boards.iter().map(|b| b.id)).collect()
}

/// #1196: the ids of a sheet and a board that were saved are not given to the next ones after undo.
#[test]
fn ids_that_were_saved_are_not_given_again_after_undo() {
    for save_between in [false, true] {
        let dir = temp("ids");
        let (_, mut a, _) = two(&dir);
        let before = a.project.clone();
        add(&mut a, "Old");
        let old = ids_of(&a);
        run(&mut a, "project.save", json!({}));
        run(&mut a, "edit.undo", json!({"steps": 2}));
        let next_id = a.project.next_id;
        a.project.next_id = before.next_id;
        assert_eq!(a.project, before, "undo gives what was there before, but for the next id");
        a.project.next_id = next_id;
        run(&mut a, "edit.redo", json!({"steps": 2}));
        assert_eq!(ids_of(&a), old, "redo brings the same ones back");
        run(&mut a, "edit.undo", json!({"steps": 2}));
        if save_between {
            run(&mut a, "project.save", json!({}));
        }
        old_and_new_apart(&mut a, &dir, &old);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Nothing was saved: undo winds the next id back, as it did.
#[test]
fn ids_that_were_not_saved_are_given_again() {
    let dir = temp("ids-unsaved");
    let (_, mut a, _) = two(&dir);
    let before = a.project.clone();
    add(&mut a, "Old");
    run(&mut a, "edit.undo", json!({"steps": 2}));
    assert_eq!((a.project.next_id, &a.project), (before.next_id, &before));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window undoes while a copy of its session saves, and only then hears of the save.
#[test]
fn ids_being_saved_are_not_given_again() {
    let dir = temp("ids-meanwhile");
    let (_, mut a, _) = two(&dir);
    add(&mut a, "Old");
    let old = ids_of(&a);
    a.keep_ids();
    let mut copy = a.clone();
    run(&mut copy, "project.save", json!({}));
    run(&mut a, "edit.undo", json!({"steps": 2}));
    a.take_save(copy);
    old_and_new_apart(&mut a, &dir, &old);
    let _ = std::fs::remove_dir_all(&dir);
}
