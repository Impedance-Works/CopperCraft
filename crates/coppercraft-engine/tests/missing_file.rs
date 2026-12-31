//! A project whose `.ccprj` lists a sheet or board file that is not on disk opens with the rest,
//! keeps the missing line on save, and refuses only when none of its listed files is there.

use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(name: &str) -> Dir {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("coppercraft-missing-file-{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Dir(dir)
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn saved(dir: &Path) -> (Session, PathBuf) {
    let file = dir.join("p.ccprj");
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["100mm", "100mm"], "designator": "R1"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Extra"}));
    run(&mut s, "sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["100mm", "100mm"], "designator": "R2"}));
    run(&mut s, "project.save", json!({"path": file}));
    (s, file)
}

fn open(file: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.open", json!({"path": file}));
    s
}

fn parts(s: &Session) -> Vec<(String, Vec<String>)> {
    s.project.sheets.iter().map(|d| (d.name.clone(), d.items.iter().filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None }).collect())).collect()
}

#[test]
fn a_missing_sheet_is_left_out_kept_on_save_and_back_when_its_file_is() {
    let t = temp("one");
    let (_, file) = saved(&t.0);
    let (sheet, away) = (t.0.join("Extra.ccsch"), t.0.join("Extra.moved"));
    std::fs::rename(&sheet, &away).unwrap();
    let before = std::fs::read(&file).unwrap();
    let mut s = coppercraft_engine::session();
    let r = run(&mut s, "project.open", json!({"path": file}));
    assert_eq!(r["missing"], json!(["Extra.ccsch"]), "{r}");
    assert_eq!(parts(&s), vec![("Main".to_string(), vec!["R1".to_string()])]);
    run(&mut s, "project.save", json!({}));
    assert_eq!(std::fs::read(&file).unwrap(), before, "the missing line stays unchanged and in place");
    std::fs::rename(&away, &sheet).unwrap();
    let back = open(&file);
    assert_eq!(parts(&back), vec![("Main".to_string(), vec!["R1".to_string()]), ("Extra".to_string(), vec!["R2".to_string()])]);
    let mut again = coppercraft_engine::session();
    let r = run(&mut again, "project.open", json!({"path": file}));
    assert!(r["missing"].is_null(), "{r}");
}

#[test]
fn a_project_with_none_of_its_listed_files_refuses_and_names_them() {
    let t = temp("all");
    let (_, file) = saved(&t.0);
    for name in ["Main.ccsch", "Extra.ccsch"] {
        std::fs::rename(t.0.join(name), t.0.join(format!("{name}.moved"))).unwrap();
    }
    let mut s = coppercraft_engine::session();
    let e = s.run("project.open", json!({"path": file})).unwrap_err().to_string();
    assert_eq!(e, "none of the files this project lists are here: Main.ccsch, Extra.ccsch. Put them back beside the project file and open it again");
}

#[test]
fn a_damaged_file_still_refuses_to_open() {
    let t = temp("damaged");
    let (_, file) = saved(&t.0);
    std::fs::write(t.0.join("Extra.ccsch"), "not a CopperCraft file\n").unwrap();
    let mut s = coppercraft_engine::session();
    let e = s.run("project.open", json!({"path": file})).unwrap_err().to_string();
    assert!(e.contains("Extra.ccsch") && e.contains("not a CopperCraft file"), "{e}");
}

/// The project with `Extra.ccsch` moved away, open in a session that tracks saves as the app does.
fn without_extra(dir: &Path) -> (Session, PathBuf, PathBuf) {
    let (_, file) = saved(dir);
    let away = dir.join("Extra.moved");
    std::fs::rename(dir.join("Extra.ccsch"), &away).unwrap();
    let mut s = tracking(dir);
    run(&mut s, "project.open", json!({"path": file}));
    (s, file, away)
}

fn tracking(dir: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    s.track_document_saves();
    s.unsaved_autosave = dir.join("unsaved/own");
    s
}

/// The saved project with a board holding the parts of both sheets.
fn boarded(dir: &Path) -> (Session, PathBuf) {
    let (mut s, file) = saved(dir);
    run(&mut s, "pcb.board.add", json!({"name": "Main"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    run(&mut s, "project.save", json!({}));
    (s, file)
}

fn place(s: &mut Session, designator: &str) {
    run(s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["150mm", "100mm"], "designator": designator}));
}

fn both() -> Vec<(String, Vec<String>)> {
    vec![("Main".into(), vec!["R1".into(), "R9".into()]), ("Extra".into(), vec!["R2".into()])]
}

#[test]
fn a_missing_sheet_stays_listed_through_a_recovery_and_two_saves() {
    let t = temp("recover");
    let (mut s, file, away) = without_extra(&t.0);
    place(&mut s, "R9");
    coppercraft_engine::autosave::write(&s).unwrap();
    coppercraft_engine::autosave::let_go(&s);
    let mut s = tracking(&t.0);
    let r = run(&mut s, "project.open", json!({"path": file}));
    assert!(r["recovery"]["autosave"].is_string(), "{r}");
    run(&mut s, "project.recover", json!({}));
    assert_eq!(s.sheets_not_opened(), ["Extra.ccsch"]);
    run(&mut s, "project.save", json!({}));
    assert_eq!(s.sheets_not_opened(), ["Extra.ccsch"]);
    run(&mut s, "sch.place.text", json!({"sheet": 0, "at": [0, 0], "text": "more"}));
    run(&mut s, "project.save", json!({}));
    std::fs::rename(&away, t.0.join("Extra.ccsch")).unwrap();
    assert_eq!(parts(&open(&file)), both());
}

#[test]
fn a_sheet_put_back_while_the_project_is_open_survives_a_save() {
    let t = temp("back");
    let (mut s, file, away) = without_extra(&t.0);
    place(&mut s, "R9");
    std::fs::rename(&away, t.0.join("Extra.ccsch")).unwrap();
    run(&mut s, "project.save", json!({}));
    assert_eq!(parts(&open(&file)), both());
}

#[test]
fn a_new_sheet_of_a_missing_ones_name_does_not_take_its_file() {
    let t = temp("name");
    let (mut s, file, away) = without_extra(&t.0);
    run(&mut s, "sch.sheet.add", json!({"name": "Extra"}));
    run(&mut s, "project.save", json!({}));
    assert!(!t.0.join("Extra.ccsch").exists(), "the new sheet took the missing one's file name");
    std::fs::rename(&away, t.0.join("Extra.ccsch")).unwrap();
    let back = parts(&open(&file));
    assert_eq!(back.len(), 3, "{back:?}");
    assert!(back.iter().any(|(_, r)| r == &["R2".to_string()]), "{back:?}");
}

#[test]
fn discarding_a_change_works_beside_a_missing_sheet() {
    let t = temp("discard");
    let (mut s, file, away) = without_extra(&t.0);
    place(&mut s, "R9");
    run(&mut s, "project.discard_changes", json!({"documents": ["Main"]}));
    assert_eq!(parts(&s), vec![("Main".to_string(), vec!["R1".to_string()])]);
    place(&mut s, "R9");
    run(&mut s, "project.save", json!({}));
    std::fs::rename(&away, t.0.join("Extra.ccsch")).unwrap();
    assert_eq!(parts(&open(&file)), both());
}

/// The parts of the first board, and what `design.check` says under `name`.
fn on_board(s: &Session) -> Vec<String> {
    let mut d: Vec<String> = s.project.boards[0].components.iter().map(|c| c.designator.clone()).collect();
    d.sort();
    d
}

fn checked(s: &mut Session, name: &str) -> Value {
    run(s, "design.check", json!({}))["checks"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap().clone()
}

fn refused(s: &mut Session) {
    for id in ["pcb.update_from_schematic", "sch.update_from_pcb"] {
        for v in [json!({}), json!({"preview": true})] {
            let e = s.run(id, v).unwrap_err().to_string();
            assert!(e.contains("Extra.ccsch") && e.contains("open the project again"), "{id}: {e}");
        }
    }
    assert_eq!(on_board(s), ["R1", "R2"]);
}

#[test]
fn a_missing_sheets_parts_stay_on_the_board() {
    let t = temp("board");
    let (mut s, file) = saved(&t.0);
    run(&mut s, "pcb.board.add", json!({"name": "Main"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    run(&mut s, "project.save", json!({}));
    assert_eq!(on_board(&s), ["R1", "R2"]);
    assert_eq!(checked(&mut s, "sheets_opened")["ok"], true);
    let (sheet, away) = (t.0.join("Extra.ccsch"), t.0.join("Extra.moved"));
    std::fs::rename(&sheet, &away).unwrap();

    let mut s = open(&file);
    refused(&mut s);
    let missing = checked(&mut s, "sheets_opened");
    assert!(missing["ok"] == false && missing["details"][0].as_str().unwrap().starts_with("Extra.ccsch "), "{missing}");
    assert!(!checked(&mut s, "board_matches_schematic")["fix"].to_string().contains("update_from_schematic"));
    // Still after a save, and with the file back while the project is open without it.
    run(&mut s, "project.save", json!({}));
    refused(&mut s);
    std::fs::rename(&sheet.with_extension("moved"), &sheet).unwrap();
    refused(&mut s);
    run(&mut s, "project.save", json!({}));
    refused(&mut s);

    let mut s = open(&file);
    run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(on_board(&s), ["R1", "R2"]);
}

#[test]
fn saving_elsewhere_names_the_sheet_that_does_not_come_along() {
    let t = temp("elsewhere");
    let (mut s, file, _) = without_extra(&t.0);
    let own = run(&mut s, "project.save_as", json!({"path": file}));
    assert!(!own["warnings"].to_string().contains("not in the project saved here"), "{own}");
    let new = run(&mut s, "project.save_as", json!({"path": t.0.join("new/q.ccprj")}));
    assert!(new["warnings"].to_string().contains("Extra.ccsch was missing"), "{new}");
}

/// Run the three exports into fresh folders inside `dir`.
fn exports(s: &mut Session, dir: &Path) -> Vec<(String, Value)> {
    ["export.netlist", "export.pick_and_place", "export.altium"]
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let sub = dir.join(format!("out{i}"));
            (id.to_string(), run(s, id, json!({"dir": sub})))
        })
        .collect()
}

#[test]
fn commands_with_a_missing_sheet_name_it_and_drop_board_only_warnings() {
    let t = temp("commands-missing");
    let (_, file) = boarded(&t.0);
    std::fs::rename(t.0.join("Extra.ccsch"), t.0.join("Extra.moved")).unwrap();
    let mut s = open(&file);
    let erc = run(&mut s, "sch.erc", json!({}));
    let missing = erc["missing_sheets"].as_str().unwrap_or_else(|| panic!("{erc}"));
    assert!(missing.contains("Extra.ccsch") && missing.contains("open the project again"), "{erc}");
    assert!(erc["warnings"].is_number(), "{erc}");
    assert!(!erc.to_string().contains("Update PCB"), "{erc}");
    for (id, r) in exports(&mut s, &t.0) {
        let first = r["warnings"][0].as_str().unwrap_or_else(|| panic!("{id}: {r}"));
        assert!(first.contains("Extra.ccsch") && first.contains("open the project again"), "{id}: {r}");
        assert!(!r.to_string().contains("Update PCB"), "{id}: {r}");
    }
}

#[test]
fn commands_with_every_sheet_open_have_no_missing_sheet_warning() {
    let t = temp("commands-open");
    let (_, file) = boarded(&t.0);
    let mut s = open(&file);
    let erc = run(&mut s, "sch.erc", json!({}));
    assert!(erc.get("missing_sheets").is_none(), "{erc}");
    for (id, r) in exports(&mut s, &t.0) {
        assert!(!r.to_string().contains("Extra.ccsch"), "{id}: {r}");
        assert!(!r.to_string().contains("this project was opened without"), "{id}: {r}");
    }
}
