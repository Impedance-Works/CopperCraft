//! Don't Save on closing a tab (#1234): project.discard_changes puts sheets and boards back as
//! they were saved, and refuses what would leave the rest of the design out of step.

use coppercraft_engine::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

struct Rig {
    s: Session,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    /// Sheets Top and Power, each with a resistor, and Board with both, saved.
    fn new(name: &str) -> Rig {
        let dir = std::env::temp_dir().join(format!("cc-discard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut rig = Rig { s: coppercraft_engine::session(), dir };
        rig.s.track_document_saves();
        for (i, sheet) in ["Top", "Power"].iter().enumerate() {
            rig.run("sch.sheet.add", json!({"name": sheet}));
            rig.part(i, &format!("R{}", i + 1));
        }
        rig.run("pcb.board.add", json!({"name": "Board"}));
        rig.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]}));
        rig.run("pcb.update_from_schematic", json!({}));
        let file = rig.dir.join("Work.ccprj");
        rig.run("project.save", json!({"path": file}));
        assert!(!rig.s.dirty && rig.changed().is_empty());
        rig
    }

    fn run(&mut self, id: &str, v: Value) -> Value {
        self.s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn part(&mut self, sheet: usize, name: &str) {
        let x = format!("{}mm", 40 + 20 * self.s.project.sheets[sheet].items.len());
        self.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [x, "80mm"], "designator": name}));
    }

    fn discard(&mut self, documents: &[&str]) -> Result<Value, String> {
        self.s.run("project.discard_changes", json!({"documents": documents})).map_err(|e| e.to_string())
    }

    /// The names of the documents with unsaved changes.
    fn changed(&self) -> Vec<String> {
        let (c, p) = (self.s.document_changes(), &self.s.project);
        let sheets = p.sheets.iter().map(|x| &x.name).zip(c.sheets);
        sheets.chain(p.boards.iter().map(|x| &x.name).zip(c.boards)).filter(|x| x.1).map(|x| x.0.clone()).collect()
    }

    /// What a save writes now, by file name.
    fn saved(&mut self) -> BTreeMap<String, Vec<u8>> {
        self.run("project.save", json!({}));
        std::fs::read_dir(&self.dir).unwrap().flatten().filter(|f| f.path().is_file()).map(|f| (f.file_name().to_string_lossy().into_owned(), std::fs::read(f.path()).unwrap())).collect()
    }
}

#[test]
fn one_of_two_changed_sheets_goes_back_and_undo_brings_the_same_bytes() {
    let mut rig = Rig::new("one");
    let was = rig.s.project.sheets[1].clone();
    rig.part(0, "R8");
    rig.part(1, "R9");
    let mut twin = rig.s.clone();
    let steps = rig.s.undo.len();
    rig.discard(&["power"]).unwrap();
    assert_eq!(rig.changed(), ["Top"], "the other sheet keeps its change");
    assert!(rig.s.dirty && rig.s.project.sheets[1] == was);
    assert_eq!(rig.s.undo.len(), steps + 1, "one undo step");
    rig.s.undo().unwrap();
    assert_eq!(rig.changed(), ["Top", "Power"]);
    let after_undo = rig.saved();
    // The same work saved with no discard in between.
    std::mem::swap(&mut rig.s, &mut twin);
    rig.run("project.save", json!({"overwrite": true}));
    let differs: Vec<_> = rig.saved().into_iter().filter(|(name, bytes)| after_undo.get(name) != Some(bytes)).map(|x| x.0).collect();
    assert!(differs.is_empty(), "{differs:?}");
}

#[test]
fn the_last_change_discarded_leaves_nothing_unsaved() {
    let mut rig = Rig::new("clean");
    let files = rig.saved();
    rig.part(1, "R9");
    rig.discard(&["Power"]).unwrap();
    assert!(!rig.s.dirty && rig.changed().is_empty());
    // Only the counter of the project file moves on: undo still needs the ids it gave out.
    let (mut was, mut now) = (files, rig.saved());
    let [was_project, now_project] = [&mut was, &mut now].map(|f| String::from_utf8(f.remove("Work.ccprj").unwrap()).unwrap());
    assert!(now == was, "the documents' files are as before");
    let before_counter = |s: &str| s.split("\"next_id\"").next().unwrap().to_string();
    assert_eq!(before_counter(&now_project), before_counter(&was_project));
    rig.s.undo().unwrap();
    assert!(rig.s.dirty, "undo after the discard is unsaved work again");
}

#[test]
fn a_board_updated_from_a_sheet_goes_back_only_with_it() {
    let mut rig = Rig::new("update");
    rig.part(0, "R8");
    rig.run("pcb.update_from_schematic", json!({}));
    let orders = rig.s.project.change_orders.len();
    for (one, other) in [("Board", "Top"), ("Top", "Board")] {
        let before = rig.s.project.clone();
        let e = rig.discard(&[one]).unwrap_err();
        assert!(e.contains(&format!("{one} changed together with {other}")), "{e}");
        assert!(rig.s.project == before, "a refusal changes nothing");
    }
    // A sheet that was edited since the update stays out of it.
    rig.part(1, "R9");
    rig.discard(&["Board", "Top"]).unwrap_err();
    rig.discard(&["Board", "Top", "Power"]).unwrap();
    assert!(!rig.s.dirty && rig.changed().is_empty());
    assert_eq!(rig.s.project.change_orders.len(), orders - 1, "the change order went with its board");
    rig.s.undo().unwrap();
    assert_eq!(rig.s.project.change_orders.len(), orders);
    assert!(rig.s.project.change_orders.iter().all(|o| !o.undone), "undo brings the order back as made");
}

#[test]
fn a_sheet_edited_only_after_the_update_goes_back_alone() {
    let mut rig = Rig::new("after");
    rig.part(0, "R8");
    rig.run("pcb.update_from_schematic", json!({}));
    rig.part(1, "R9");
    rig.discard(&["Power"]).unwrap();
    assert_eq!(rig.changed(), ["Top", "Board"]);
}

#[test]
fn a_rename_on_sheet_and_board_goes_back_on_both() {
    let mut rig = Rig::new("rename");
    rig.run("pcb.component.set", json!({"designator": "R1", "new_designator": "R77"}));
    let e = rig.discard(&["Top"]).unwrap_err();
    assert!(e.contains("Board"), "{e}");
    rig.discard(&["Top", "Board"]).unwrap();
    assert!(!rig.s.dirty);
}

#[test]
fn a_file_gone_or_changed_since_is_not_discarded_into() {
    let mut rig = Rig::new("gone");
    rig.part(0, "R8");
    let file = rig.dir.join(&rig.s.project.stamp.files[0]);
    let bytes = std::fs::read(&file).unwrap();
    let before = rig.s.project.clone();
    std::fs::write(&file, [bytes.as_slice(), b"\n"].concat()).unwrap();
    let e = rig.discard(&["Top"]).unwrap_err();
    assert!(e.contains("changed by another program"), "{e}");
    std::fs::remove_file(&file).unwrap();
    let e = rig.discard(&["Top"]).unwrap_err();
    assert!(e.contains("is gone"), "{e}");
    assert!(rig.s.project == before && rig.s.dirty);
    std::fs::write(&file, bytes).unwrap();
    rig.discard(&["Top"]).unwrap();
}

#[test]
fn a_document_never_saved_leaves_only_when_empty_or_agreed() {
    let mut rig = Rig::new("never");
    rig.run("sch.sheet.add", json!({"name": "Empty"}));
    rig.run("sch.sheet.add", json!({"name": "Full"}));
    rig.part(3, "R9");
    assert_eq!(rig.changed(), ["Empty", "Full"]);
    rig.discard(&["Empty"]).unwrap();
    let e = rig.discard(&["Full"]).unwrap_err();
    assert!(e.contains("never saved"), "{e}");
    rig.run("project.discard_changes", json!({"documents": ["Full"], "remove_unsaved": true}));
    assert_eq!(rig.s.project.sheets.len(), 2);
    assert!(!rig.s.dirty);
    rig.s.undo().unwrap();
    assert_eq!(rig.s.project.sheets[2].name, "Full");
}

#[test]
fn a_board_with_only_an_outline_is_not_empty() {
    let mut rig = Rig::new("outline");
    rig.run("pcb.board.add", json!({"name": "Aux"}));
    rig.run("pcb.outline.rect", json!({"board": 1, "a": [0, 0], "b": ["20mm", "10mm"]}));
    let e = rig.discard(&["Aux"]).unwrap_err();
    assert!(e.contains("never saved"), "{e}");
    rig.run("project.discard_changes", json!({"documents": ["Aux"], "remove_unsaved": true}));
    assert_eq!(rig.s.project.boards.len(), 1);
}

#[test]
fn undone_past_the_save_and_older_than_the_history() {
    let mut rig = Rig::new("history");
    rig.part(0, "R8");
    rig.saved();
    let was = rig.s.project.sheets[0].clone();
    rig.s.undo().unwrap();
    assert_eq!(rig.changed(), ["Top"]);
    rig.discard(&["Top"]).unwrap();
    assert!(rig.s.project.sheets[0] == was && !rig.s.dirty);
    // With the history gone nothing says what belongs together, so all of it does.
    rig.part(0, "R10");
    rig.part(1, "R11");
    rig.s.undo.clear();
    let e = rig.discard(&["Top"]).unwrap_err();
    assert!(e.contains("Power"), "{e}");
}

#[test]
fn a_session_that_does_not_track_saves_reads_the_files() {
    let mut rig = Rig::new("untracked");
    let file = rig.dir.join("Work.ccprj");
    rig.s = coppercraft_engine::session();
    rig.run("project.open", json!({"path": file}));
    let was = rig.s.project.sheets[0].clone();
    rig.part(0, "R8");
    rig.discard(&["Top"]).unwrap();
    assert!(rig.s.project.sheets[0] == was);
}

/// The cause of #1234: an import was compared with itself, so nothing in it counted as unsaved.
#[test]
fn a_design_with_no_file_yet_is_unsaved_from_the_start() {
    let mut rig = Rig::new("import");
    let import = rig.s.project.clone();
    rig.s.replace(import, None);
    assert!(rig.changed().is_empty(), "opened to look at, as an example is");
    let seen = rig.s.document_change_revision();
    rig.s.dirty = true;
    assert_ne!(rig.s.document_change_revision(), seen);
    assert_eq!(rig.changed(), ["Top", "Power", "Board"]);
}

/// Update PCB, saved, then undone: the order is not undone any more once the board is back.
#[test]
fn a_saved_update_undone_since_comes_back_with_its_change_order() {
    let mut rig = Rig::new("order");
    rig.part(0, "R9");
    rig.run("pcb.update_from_schematic", json!({}));
    rig.run("project.save", json!({}));
    let was = rig.s.project.clone();
    let undone = |rig: &Rig| rig.s.project.change_orders.iter().map(|o| o.undone).collect::<Vec<_>>();
    assert_eq!(undone(&rig), [false, false]);
    rig.s.undo().unwrap();
    assert_eq!((rig.changed(), undone(&rig)), (vec!["Board".to_string()], vec![false, true]));
    rig.discard(&["Board"]).unwrap();
    assert!(rig.s.project.boards[0] == was.boards[0] && rig.s.project.change_orders == was.change_orders);
    assert!(!rig.s.dirty && rig.changed().is_empty(), "nothing is left unsaved");
    rig.s.undo().unwrap();
    assert_eq!((rig.changed(), undone(&rig)), (vec!["Board".to_string()], vec![false, true]));
}

/// The CLI and the MCP server do not follow document saves as the app does.
#[test]
fn a_discard_without_the_app_leaves_nothing_unsaved() {
    let mut rig = Rig::new("headless");
    rig.s = coppercraft_engine::session();
    rig.run("project.open", json!({"path": rig.dir.join("Work.ccprj")}));
    rig.part(0, "R8");
    assert!(rig.s.dirty);
    rig.discard(&["Top"]).unwrap();
    assert!(!rig.s.dirty, "the project is what its files hold again");
}
