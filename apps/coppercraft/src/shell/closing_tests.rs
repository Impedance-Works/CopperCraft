//! Every way of closing a tab, and the answers to its question (#1234), through real frames.

use super::super::{doc_tabs::CloseTabs, doc_windows, popout::fake};
use super::*;
use egui::{Context, Event, Key, Modifiers, PointerButton, Rect, pos2};

struct Rig {
    ctx: Context,
    s: Shell,
    dir: std::path::PathBuf,
    text: Vec<(String, Rect)>,
    /// The windows beside the main one.
    own: Vec<fake::Seen>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn key(key: Key, modifiers: Modifiers) -> Vec<Event> {
    vec![Event::ModifiersChanged(modifiers), Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]
}

/// A tab's name with no file ending and no star.
fn plain(tab: &str) -> &str {
    tab.trim_end_matches(" *").split('.').next().unwrap_or(tab)
}

impl Rig {
    /// Sheets Top and Power and Board, saved, each with its tab.
    fn new(name: &str) -> Rig {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-closing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        s.session.run("project.new", json!({"name": "Work"})).unwrap();
        s.session.unsaved_autosave = dir.join("unsaved");
        s.session.track_document_saves();
        for (i, sheet) in ["Top", "Power"].iter().enumerate() {
            s.session.run("sch.sheet.add", json!({"name": sheet})).unwrap();
            s.session.run("sch.place.part", json!({"sheet": i, "part": "RES-0603", "at": ["40mm", "80mm"], "designator": format!("R{}", i + 1)})).unwrap();
        }
        s.session.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        s.session.run("pcb.update_from_schematic", json!({})).unwrap();
        s.engine_now("project.save", json!({"path": dir.join("Work.ccprj")})).unwrap();
        s.pn.closed.clear();
        s.docs.clear();
        s.rebuild_docs();
        s.home.active = false;
        s.dev.frame = 1;
        let mut rig = Rig { ctx, s, dir, text: vec![], own: vec![] };
        (0..3).for_each(|_| rig.frame(vec![]));
        assert_eq!(rig.tabs(), ["Top", "Power", "Board"]);
        rig
    }

    /// The same design, as an import leaves it: in no file, and unsaved.
    fn unsaved(name: &str) -> Rig {
        let mut rig = Rig::new(name);
        let import = rig.s.session.project.clone();
        rig.s.session.replace(import, None);
        rig.s.session.dirty = true;
        (0..2).for_each(|_| rig.frame(vec![]));
        rig
    }

    fn frame(&mut self, events: Vec<Event>) {
        let s = &mut self.s;
        (self.text, self.own) = fake::pass(&self.ctx, events, |ui| {
            let ctx = ui.ctx().clone();
            s.jobs_frame(&ctx);
            s.windows_frame(&ctx);
            s.handle_keys(&ctx);
            s.doc_tab_strip(ui);
            s.docks(ui, |s, ui, _, blocked| s.documents(ui, blocked));
            s.recovery(&ctx);
            s.windows_show(&ctx);
            s.finish_key_save(&ctx);
        });
    }

    /// A frame with `events` for the second window.
    fn other(&mut self, events: Vec<Event>) {
        fake::send(events, false);
        self.frame(vec![]);
    }

    /// Put these documents in a second window, the last one in front.
    fn apart(&mut self, names: &[&str]) {
        let first = self.doc(names[0]);
        self.s.window_open(first, doc_windows::beside(&self.ctx));
        for name in &names[1..] {
            let (from, to) = (self.key_of(name), self.key_of(names[0]));
            self.s.tabs_move(&from, &to, true);
        }
        let last = self.doc(names[names.len() - 1]);
        let ctx = self.ctx.clone();
        self.s.work_in(&ctx, last);
        (0..3).for_each(|_| self.frame(vec![]));
        assert_eq!(self.own.len(), 1);
    }

    /// The tab called `name` in the second window.
    fn own_tab(&self, name: &str) -> Option<Rect> {
        self.own.first()?.text.iter().find(|t| plain(&t.0) == name && t.1.center().y < 40.0).map(|t| t.1)
    }

    /// Click the x of a tab in the second window.
    fn own_x(&mut self, name: &str) {
        let tab = self.own_tab(name).unwrap_or_else(|| panic!("no tab {name} in the window"));
        fake::click(self.x_of(name, tab)).into_iter().for_each(|e| self.other(e));
        (0..3).for_each(|_| self.frame(vec![]));
    }

    /// The x of the tab called `name`, whose text is at `tab`. In the Mac's top row a changed
    /// document has a dot between the two.
    fn x_of(&self, name: &str, tab: Rect) -> egui::Pos2 {
        let doc = &self.s.docs[self.doc(name)];
        let dot = crate::shell::top_row::used(&self.ctx) && self.s.document_changed(doc.kind, doc.page);
        pos2(tab.right() + if dot { 27.0 } else { 14.0 }, tab.center().y)
    }

    /// Type into the Comment of R1 in the second window's Properties.
    fn type_in_window(&mut self) {
        let id = self.s.session.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id.0;
        self.s.session.selection = vec![coppercraft_engine::Sel::Board { board: 0, id }];
        (0..3).for_each(|_| self.frame(vec![]));
        let label = self.own[0].text.iter().find(|t| t.0 == "Comment").expect("the Comment field").1;
        fake::click(pos2(label.left() + 110.0, label.center().y)).into_iter().for_each(|e| self.other(e));
        self.other(vec![Event::Text("QZX".into())]);
        assert!(self.s.typing() && !self.typed(), "typed, and not in the design yet");
    }

    fn typed(&self) -> bool {
        serde_json::to_string(&self.s.session.project).unwrap().contains("QZX")
    }

    fn tabs(&self) -> Vec<&str> {
        self.s.docs.iter().map(|d| plain(&d.name)).collect()
    }

    fn doc(&self, name: &str) -> usize {
        self.s.docs.iter().position(|d| plain(&d.name) == name).unwrap_or_else(|| panic!("no tab {name}"))
    }

    fn key_of(&self, name: &str) -> DocKey {
        self.s.docs[self.doc(name)].key.clone()
    }

    fn edit(&mut self, sheet: usize) {
        self.s.engine("sch.place.text", json!({"sheet": sheet, "at": ["10mm", "20mm"], "text": "More"})).unwrap();
        self.frame(vec![]);
    }

    /// Where the tab called `name` is, changed or not.
    fn tab(&self, name: &str) -> Rect {
        self.text.iter().find(|t| plain(&t.0) == name && t.1.center().y < 40.0).unwrap_or_else(|| panic!("no tab {name}")).1
    }

    fn asks(&self) -> bool {
        self.s.closing_tabs().is_some()
    }

    /// Answer the question with this button, and wait for a save it starts.
    fn answer(&mut self, button: &str) {
        (0..2).for_each(|_| self.frame(vec![]));
        let at = self.text.iter().find(|t| t.0 == button).unwrap_or_else(|| panic!("no {button} in {:?}", self.question())).1.center();
        fake::click(at).into_iter().for_each(|e| self.frame(e));
        let start = std::time::Instant::now();
        while self.s.job_running() {
            assert!(start.elapsed().as_secs() < 60);
            self.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        self.frame(vec![]);
    }

    fn question(&self) -> String {
        self.text.iter().filter(|t| t.0.contains("not saved") || t.0.contains("iscard")).map(|t| t.0.clone()).collect::<Vec<_>>().join("\n")
    }
}

type Way = (&'static str, fn(&mut Rig));

/// What closes the tab Power, which is in front.
const WAYS: [Way; 9] = [
    ("the x", |r| {
        let tab = r.tab("Power");
        let at = r.x_of("Power", tab);
        fake::click(at).into_iter().for_each(|e| r.frame(e));
    }),
    ("a middle click", |r| {
        let at = r.tab("Power").center();
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![fake::button(at, PointerButton::Middle, true)]);
        r.frame(vec![fake::button(at, PointerButton::Middle, false)]);
    }),
    ("the shortcut", |r| r.frame(if cfg!(target_os = "macos") { key(Key::W, Modifiers { mac_cmd: true, ..Modifiers::COMMAND }) } else { key(Key::F4, Modifiers::CTRL) })),
    ("Close in the menus", |r| r.s.dispatch("window.close_document")),
    ("Close All in the menus", |r| r.s.dispatch("window.close_all_documents")),
    ("Close Others on another tab", |r| r.s.dt_close_requested(CloseTabs::Others, 0)),
    ("Close All of a type", |r| r.s.dt_close_requested(CloseTabs::Type, 0)),
    ("Close Documents", |r| {
        let docs = vec![r.key_of("Power"), r.key_of("Board")];
        r.s.dt_close_docs(docs);
    }),
    ("the Projects panel", |r| r.s.dt_request_single_close(1)),
];

#[test]
fn every_way_of_closing_asks_about_a_changed_document() {
    for (way, close) in WAYS {
        let mut rig = Rig::new("ways");
        rig.s.show_doc(1);
        rig.frame(vec![]);
        rig.edit(1);
        close(&mut rig);
        (0..2).for_each(|_| rig.frame(vec![]));
        assert!(rig.asks(), "{way}: closed without asking");
        assert!(rig.question().starts_with("Power.ccsch has changes"), "{way}: {}", rig.question());
        rig.answer("Cancel");
        assert!(!rig.asks() && rig.tabs().contains(&"Power") && rig.s.session.dirty, "{way}");
    }
}

#[test]
fn every_way_of_closing_asks_about_a_design_in_no_file() {
    for (way, close) in WAYS {
        let mut rig = Rig::unsaved("no-file");
        rig.s.pn.closed.clear();
        rig.s.rebuild_docs();
        rig.s.show_doc(1);
        rig.frame(vec![]);
        rig.frame(vec![]);
        close(&mut rig);
        (0..2).for_each(|_| rig.frame(vec![]));
        assert!(rig.asks(), "{way}: closed without asking");
    }
}

#[test]
fn an_unchanged_document_closes_with_no_question() {
    let mut rig = Rig::new("unchanged");
    rig.edit(1);
    for name in ["Top", "Board"] {
        let i = rig.doc(name);
        rig.s.dt_request_single_close(i);
        assert!(!rig.asks(), "{name}");
    }
    assert_eq!(rig.tabs(), ["Power"]);
}

#[test]
fn dont_save_puts_back_one_document_and_leaves_the_other_and_the_autosave() {
    let mut rig = Rig::new("one");
    let was = rig.s.session.project.sheets[1].clone();
    rig.edit(0);
    rig.edit(1);
    autosave::write(&rig.s.session).unwrap();
    rig.s.dt_request_single_close(1);
    rig.answer("Don't Save");
    assert_eq!(rig.tabs(), ["Top", "Board"]);
    assert!(rig.s.session.project.sheets[1] == was && rig.s.session.dirty);
    let file = rig.dir.join("Work.ccprj");
    let kept = coppercraft_model::file::open(&autosave::dir_for(&file)).map(|p| p.sheets.iter().map(|s| s.items.len()).collect::<Vec<_>>());
    assert_eq!(kept.unwrap(), [2, 1], "the autosave has the other sheet's work and not this one's");
    // The last change discarded leaves nothing to recover, and undo brings it back.
    let top = rig.doc("Top");
    rig.s.dt_request_single_close(top);
    rig.answer("Don't Save");
    assert!(!rig.s.session.dirty && !autosave::dir_for(&file).exists());
    rig.s.dispatch("edit.undo");
    assert!(rig.s.session.dirty && rig.s.session.project.sheets[0].items.len() == 2);
}

#[test]
fn save_writes_the_project_and_says_so() {
    let mut rig = Rig::new("save");
    rig.edit(0);
    rig.edit(1);
    rig.s.dt_request_single_close(1);
    (0..2).for_each(|_| rig.frame(vec![]));
    assert!(rig.question().contains("Save writes the whole project, so the changes in Top too"), "{}", rig.question());
    rig.answer("Save");
    assert!(!rig.asks() && !rig.s.session.dirty);
    assert_eq!(rig.tabs(), ["Top", "Board"]);
}

#[test]
fn a_board_after_update_pcb_asks_about_the_sheet_too() {
    let mut rig = Rig::new("update");
    let was = rig.s.session.project.boards[0].clone();
    rig.s.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["80mm", "80mm"], "designator": "R9"})).unwrap();
    rig.s.session.run("pcb.update_from_schematic", json!({})).unwrap();
    for answer in ["Keep Open", "Discard"] {
        let board = rig.doc("Board");
        rig.s.dt_request_single_close(board);
        rig.answer("Don't Save");
        (0..2).for_each(|_| rig.frame(vec![]));
        assert!(rig.question().contains("Board changed together with Top"), "{}", rig.question());
        assert!(rig.s.session.dirty, "nothing is discarded before the answer");
        rig.answer(answer);
        assert!(!rig.asks());
        assert_eq!(rig.tabs().contains(&"Board"), answer == "Keep Open");
    }
    assert!(rig.s.session.project.boards[0] == was && !rig.s.session.dirty);
}

#[test]
fn a_missing_file_keeps_the_tab_and_the_changes() {
    let mut rig = Rig::new("missing");
    rig.edit(1);
    std::fs::remove_file(rig.dir.join(&rig.s.session.project.stamp.files[1])).unwrap();
    rig.s.dt_request_single_close(1);
    rig.answer("Don't Save");
    (0..2).for_each(|_| rig.frame(vec![]));
    assert!(rig.question().contains("is gone"), "{}", rig.question());
    rig.answer("Keep Open");
    assert!(rig.tabs().contains(&"Power") && rig.s.session.dirty);
    assert_eq!(rig.s.session.project.sheets[1].items.len(), 2);
}

#[test]
fn a_design_in_no_file_is_taken_out_only_after_a_second_question() {
    let mut rig = Rig::unsaved("take-out");
    rig.s.pn.closed.clear();
    rig.s.rebuild_docs();
    rig.frame(vec![]);
    rig.s.dt_request_single_close(1);
    rig.answer("Don't Save");
    (0..2).for_each(|_| rig.frame(vec![]));
    assert!(rig.question().contains("Never saved: Power, Board"), "the board has its parts: {}", rig.question());
    assert_eq!(rig.s.session.project.sheets.len(), 2);
    rig.answer("Discard");
    let count = |rig: &Rig| (rig.s.session.project.sheets.len(), rig.s.session.project.boards.len());
    assert_eq!(count(&rig), (1, 0));
    rig.s.dispatch("edit.undo");
    assert_eq!(count(&rig), (2, 1));
}

/// Closing the second window only puts its tab back; the tab then asks as any other.
#[test]
fn a_document_in_a_second_window_asks_when_its_tab_closes() {
    let mut rig = Rig::new("windows");
    let board = rig.doc("Board");
    rig.s.window_open(board, doc_windows::beside(&rig.ctx));
    (0..3).for_each(|_| rig.frame(vec![]));
    rig.s.engine("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["9mm", "9mm"]})).unwrap();
    fake::send(vec![], true);
    (0..3).for_each(|_| rig.frame(vec![]));
    assert!(rig.tabs().contains(&"Board") && !rig.s.is_out(rig.doc("Board")), "back among the tabs");
    assert!(!rig.asks() && rig.s.session.dirty, "with nothing lost");
    let board = rig.doc("Board");
    rig.s.dt_request_single_close(board);
    assert!(rig.asks());
    // Out in its window it asks too, and closes both.
    rig.answer("Cancel");
    let board = rig.doc("Board");
    rig.s.window_open(board, doc_windows::beside(&rig.ctx));
    (0..3).for_each(|_| rig.frame(vec![]));
    let board = rig.doc("Board");
    rig.s.dt_request_single_close(board);
    rig.answer("Don't Save");
    assert_eq!(rig.tabs(), ["Top", "Power"]);
    assert!(!rig.s.session.dirty);
}

#[test]
fn a_layer_stack_asks_for_its_board_unless_that_stays_open() {
    let mut rig = Rig::new("stack");
    rig.s.engine("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["9mm", "9mm"]})).unwrap();
    let close_stack = |rig: &mut Rig| {
        rig.s.st_open(0);
        rig.frame(vec![]);
        let stack = rig.s.docs.iter().position(|d| matches!(d.key, DocKey::Stack(_))).unwrap();
        rig.s.dt_request_single_close(stack);
    };
    close_stack(&mut rig);
    assert!(!rig.asks(), "the board's own tab still shows the change");
    let board = rig.doc("Board");
    let id = rig.s.pn_doc_id(DocKind::Pcb, rig.s.docs[board].board().unwrap()).unwrap();
    rig.s.pn.closed.insert(id);
    rig.s.rebuild_docs();
    close_stack(&mut rig);
    assert!(rig.asks());
    rig.answer("Save");
    assert!(!rig.asks() && !rig.s.session.dirty, "Save saves its board");
}

/// One of a part's two tabs: Don't Save puts back the side it shows.
#[test]
fn one_side_of_a_part_goes_back_and_the_other_stays() {
    let mut rig = Rig::new("part");
    rig.s.engine("part.open", json!({"part": "RES-0603"})).unwrap();
    rig.s.engine("part.pin.set", json!({"part": "RES-0603-EDIT", "pin": "1", "name": "IN"})).unwrap();
    rig.s.engine("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "1", "at": ["10mm", "2mm"]})).unwrap();
    rig.frame(vec![]);
    let was = rig.s.session.saved_part("RES-0603-EDIT").cloned();
    let part = rig.s.docs.iter().position(|d| matches!(d.key, DocKey::Part(DocKind::Schematic, _))).unwrap();
    rig.s.dt_request_single_close(part);
    assert!(rig.asks());
    rig.answer("Don't Save");
    let (open, was) = (&rig.s.session.editing[0], was.expect("a saved copy"));
    assert_eq!(open.symbol, was.symbol);
    assert_ne!(open.footprint, was.footprint);
}

/// Both tabs of a part: Don't Save closes it, changes and all.
#[test]
fn both_sides_of_a_part_ask_and_go() {
    let mut rig = Rig::new("part-both");
    rig.s.engine("part.open", json!({"part": "RES-0603"})).unwrap();
    rig.s.engine("part.pin.set", json!({"part": "RES-0603-EDIT", "pin": "1", "name": "IN"})).unwrap();
    rig.frame(vec![]);
    let keys: Vec<_> = rig.s.docs.iter().filter(|d| matches!(d.key, DocKey::Part(..))).map(|d| d.key.clone()).collect();
    assert_eq!(keys.len(), 2);
    rig.s.dt_close_docs(keys);
    assert!(rig.asks());
    rig.answer("Don't Save");
    assert!(rig.s.session.editing.is_empty() && !rig.asks());
    assert_eq!(rig.tabs(), ["Top", "Power", "Board"]);
}

/// An export set's changes are not the design's: its tab closes with no question.
#[test]
fn an_output_job_closes_with_no_question() {
    let mut rig = Rig::new("outjob");
    rig.edit(0);
    // The jobs that are open are one list for the whole program, which other tests clear.
    let key = DocKey::OutputJob(rig.dir.join("Fab.ccoutjob"));
    let tab = &mut rig.s.docs[1];
    (tab.key, tab.kind, tab.page) = (key.clone(), DocKind::Schematic, super::super::Page::OutputJob(0));
    assert!(!rig.s.dt_need_save(std::slice::from_ref(&key)) && rig.s.session.dirty);
    let top = rig.key_of("Top");
    rig.s.dt_close_docs(vec![top, key]);
    assert!(rig.asks(), "the sheet beside it does ask");
}

/// What is still being typed in a field is a change of the document that closes.
#[test]
fn text_being_typed_counts_as_a_change() {
    let mut rig = Rig::new("typed");
    rig.s.show_doc(1);
    let id = rig.s.session.project.sheets[1].items[0].id.0;
    rig.s.session.selection = vec![coppercraft_engine::Sel::Sheet { sheet: 1, id }];
    rig.s.show_panel("view.panel.properties");
    (0..3).for_each(|_| rig.frame(vec![]));
    let right = super::super::docking::uncovered().unwrap().right();
    let field = (80..900).step_by(12).find(|&y| {
        fake::click(pos2(right + 180.0, y as f32)).into_iter().for_each(|e| rig.frame(e));
        rig.ctx.text_edit_focused()
    });
    assert!(field.is_some(), "no field in Properties");
    rig.frame(vec![Event::Text("QZX".into())]);
    assert!(!rig.s.session.dirty, "not in the design yet");
    rig.s.dispatch("window.close_document");
    (0..3).for_each(|_| rig.frame(vec![]));
    assert!(rig.s.session.dirty, "the text went into the design");
    assert!(rig.asks(), "and closing asks about it");
}

/// One of two tabs in the second window: the main window asks, and the other tab stays there.
#[test]
fn a_tab_of_the_second_window_asks_and_takes_each_answer() {
    for answer in ["Save", "Don't Save", "Cancel"] {
        let mut rig = Rig::new("own-tab");
        let was = rig.s.session.project.sheets[1].clone();
        rig.apart(&["Board", "Power"]);
        rig.edit(1);
        rig.own_x("Power");
        assert!(rig.asks(), "{answer}: closed without asking");
        assert!(rig.question().starts_with("Power.ccsch has changes"), "{answer}: {}", rig.question());
        rig.answer(answer);
        (0..2).for_each(|_| rig.frame(vec![]));
        let stays = answer == "Cancel";
        assert!(!rig.asks(), "{answer}");
        assert_eq!((rig.tabs().contains(&"Power"), rig.own_tab("Power").is_some()), (stays, stays), "{answer}");
        assert!(rig.own_tab("Board").is_some(), "{answer}: the other tab stays in the window");
        assert_eq!(rig.s.session.dirty, stays, "{answer}");
        assert_eq!(rig.s.session.project.sheets[1] == was, answer == "Don't Save", "{answer}");
    }
}

/// The text goes into the design first, then its tab asks, and Don't Save takes it out again.
#[test]
fn text_being_typed_in_the_second_window_counts_as_a_change() {
    for by_x in [true, false] {
        let mut rig = Rig::new("own-typed");
        let was = rig.s.session.project.boards[0].clone();
        rig.apart(&["Board"]);
        rig.type_in_window();
        if by_x {
            rig.own_x("Board");
        } else {
            rig.s.dispatch("window.close_document");
            (0..4).for_each(|_| rig.frame(vec![]));
        }
        assert!(rig.typed(), "x {by_x}: the text went into the design");
        assert!(rig.asks() && rig.question().starts_with("Board.ccpcb has changes"), "x {by_x}: {}", rig.question());
        rig.answer("Don't Save");
        (0..2).for_each(|_| rig.frame(vec![]));
        assert!(rig.own.is_empty() && !rig.s.typing() && !rig.s.edit_ending(), "x {by_x}: its window is gone and forgotten");
        assert!(rig.s.session.project.boards[0] == was && !rig.s.session.dirty, "x {by_x}");
        assert_eq!(rig.tabs(), ["Top", "Power"], "x {by_x}");
    }
}

/// A window that went away while a field of it had the keyboard holds up no closing.
#[test]
fn a_window_that_is_gone_is_not_being_typed_in() {
    let mut rig = Rig::new("own-gone");
    rig.apart(&["Board"]);
    rig.type_in_window();
    let (board, top) = (rig.key_of("Board"), rig.key_of("Top"));
    rig.s.tabs_move(&board, &top, true);
    assert!(!rig.s.typing());
    rig.edit(0);
    rig.s.dt_close_docs(vec![top]);
    (0..2).for_each(|_| rig.frame(vec![]));
    assert!(rig.asks());
}
