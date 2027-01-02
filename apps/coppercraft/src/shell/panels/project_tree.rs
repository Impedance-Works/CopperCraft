//! The Projects panel: a small toolbar with the search field, then the project as one compact tree
//! of its documents, libraries, variants and outputs, with narrow check and git marks at
//! the right edge. Altium's right-click menus are on every row that has one.

use super::project_find::Hit;
use super::project_libs::{self, Lib, LibDo, Made};
use super::project_nodes::{At, Facts, Folds, Group, Line, Node, What, flatten, fold_all, tree};
use crate::shell::panel_rows::{Fold, Glyph, ROW, Row, heading, line_text, tool};
use crate::shell::prop_rows;
use crate::shell::footprint_tools::{What as FpAsk, parts_text};
use crate::shell::{DocKind, Page, Shell, convert, gerber_doc, outjob_doc, panel_fields, soon};
use coppercraft_engine::commands::footprint;
use egui::{Id, Key, Modifiers, Response, Stroke, Ui, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;
use std::path::PathBuf;
use std::rc::Rc;

/// What a click asked for, run after the panel is drawn.
enum Do {
    Open(DocKind, usize),
    Stack(usize),
    Rename(DocKind, usize, String),
    Close(DocKind, usize),
    Remove(DocKind, usize),
    DeleteFile(DocKind, usize),
    SaveAll,
    /// What changed in the Altium files.
    Altium,
    OutJob(PathBuf),
    /// A file with no row of its own above.
    File(PathBuf),
    Command(&'static str),
    /// Make a variant active (None: the base design, every part fitted).
    Variant(Option<String>),
    Lib(LibDo),
    /// Click a part or footprint of a library, by its key, with the keys held.
    Pick(String, Modifiers),
    /// Fold (false) or open a row, by its key.
    Fold(String, bool),
    FoldAll,
    Check,
    /// Go to what the search found, by its place in the list.
    Found(usize),
    /// Open the Convert to CopperCraft window.
    Convert,
    /// Hide the project format badge and its Convert offer for this project.
    HideConvert,
}

/// What the tree was made from: it is made again when any of it changes. The project, its save
/// state, the marks, the folder's export sets.
type TreeKey = (Made, u64, bool, u64, Vec<PathBuf>);
/// The tree, the folds, the search text and the edits the search saw.
type LinesKey = (u64, u64, String, u64);

/// What the panel shows, kept from frame to frame.
#[derive(Default)]
pub struct Panel {
    key: Option<TreeKey>,
    made: u64,
    nodes: Rc<Vec<Node>>,
    /// Files not saved.
    unsaved: usize,
    folds: Folds,
    /// Goes up with every fold.
    folded: u64,
    lines: Option<(LinesKey, Rc<Vec<Line>>)>,
    /// The parts and the footprint of the libraries that are selected, by key.
    selected: Vec<String>,
    /// Where a Shift+click starts its run: the part clicked last without Shift.
    anchor: String,
    /// Scroll to the first selected row on the next frame.
    reveal: bool,
    front: Option<(DocKind, Page)>,
}

/// What a line of a library is selected by.
fn pick_key(libs: &[Lib], at: At) -> Option<String> {
    match at {
        At::Part(l, i) => Some(libs[l].row_key(Group::Parts, &libs[l].parts[i].id)),
        At::Footprint(l, i) => Some(libs[l].row_key(Group::Footprints, &libs[l].footprints[i].name)),
        _ => None,
    }
}

impl Panel {
    /// Open the rows `open`, then select and show the ones with these keys.
    pub(super) fn reveal(&mut self, open: impl IntoIterator<Item = String>, keys: Vec<String>) {
        self.folds.extend(open.into_iter().map(|k| (k, true)));
        self.folded += 1;
        (self.selected, self.reveal) = (keys, true);
    }

    #[cfg(test)]
    pub(super) fn selected(&self) -> &[String] {
        &self.selected
    }

    /// A click selects a row alone. Among parts, Ctrl (Cmd on a Mac) adds it or takes it out, and
    /// Shift takes the run from the last one.
    fn pick(&mut self, libs: &[Lib], key: String, held: Modifiers) {
        let part = key.contains("|Parts|");
        if held.command && part {
            self.selected.retain(|k| k.contains("|Parts|"));
            match self.selected.iter().position(|k| *k == key) {
                Some(i) => drop(self.selected.remove(i)),
                None => self.selected.push(key.clone()),
            }
        } else if held.shift && part {
            let rows: Vec<String> = self.lines.iter().flat_map(|l| l.1.iter()).filter(|l| matches!(l.at, At::Part(..))).filter_map(|l| pick_key(libs, l.at)).collect();
            let at = |k: &str| rows.iter().position(|r| r == k);
            if let (Some(a), Some(b)) = (at(&self.anchor), at(&key)) {
                self.selected = rows[a.min(b)..=a.max(b)].to_vec();
                return;
            }
            self.selected = vec![key.clone()];
        } else {
            self.selected = vec![key.clone()];
        }
        self.anchor = key;
    }

    /// The parts selected, `id` among them.
    fn picked_parts(&self, id: &str) -> Vec<String> {
        let mut ids: Vec<String> = self.selected.iter().filter_map(|k| k.split_once("|Parts|")).map(|(_, id)| id.to_string()).collect();
        if !ids.iter().any(|i| i == id) {
            ids = vec![id.into()];
        }
        ids.sort();
        ids.dedup();
        ids
    }
}

impl Panel {
    /// Open the project and the files in its folder that are not part of it.
    pub(in crate::shell) fn show_files(&mut self) {
        self.folds.extend([("project".to_string(), true), ("files".to_string(), true)]);
        self.folded += 1;
    }
}

type Renaming = Option<(DocKind, usize, String)>;

/// How much is not saved, in words.
fn save_status(unsaved: usize, saved_before: bool) -> String {
    match unsaved {
        0 if saved_before => "All files saved".into(),
        0 => "Not saved yet".into(),
        1 => "1 file not saved".into(),
        n => format!("{n} files not saved"),
    }
}

impl Shell {
    /// Each sheet and how deep it sits in the hierarchy, worked out once per edit.
    fn pt_sheets(&mut self) -> Vec<(usize, usize)> {
        let (edits, n) = (self.session.edits, self.session.project.sheets.len());
        if self.pn.sheet_tree.as_ref().is_none_or(|(e, v)| *e != edits || v.len() != n) {
            self.pn.sheet_tree = Some((edits, coppercraft_model::frame::sheet_tree(&self.session.project)));
        }
        self.pn.sheet_tree.as_ref().map(|s| s.1.clone()).unwrap_or_default()
    }

    /// Make the tree again if anything in it changed since the last frame.
    fn pt_tree(&mut self, libs: &[Lib]) {
        let path = self.session.path.clone();
        let dir = outjob_doc::project_dir(path.as_deref());
        let jobs = outjob_doc::list(dir.as_deref());
        let made = self.pn.libs.as_ref().map(|l| l.0.clone()).expect("the libraries are listed first");
        let key: TreeKey = (made, self.session.project_replacement(), self.session.dirty, self.pn.marks.revision, jobs);
        if self.pn.tree.key.as_ref() == Some(&key) {
            return;
        }
        let (names, order, jobs) = (self.pn_names(), self.pt_sheets(), &key.4);
        let p = &self.session.project;
        let changed = |kind, i| self.document_changed(kind, Page::Design(i));
        let docs = (0..p.sheets.len()).filter(|&i| changed(DocKind::Schematic, i)).count() + (0..p.boards.len()).filter(|&i| changed(DocKind::Pcb, i)).count();
        let unsaved = docs + libs.iter().filter(|l| l.dirty()).count();
        // A change to neither, such as a variant, is in the project file itself.
        let own = unsaved == 0 && self.session.dirty && path.is_some();
        let missing = path.as_deref().map(|p| coppercraft_model::file::missing_documents(&self.session.project, p)).unwrap_or_default();
        let facts = Facts { names: &names, order: &order, changed: &changed, libs, jobs, dir: dir.as_deref(), missing: &missing, dirty: own || path.is_none(), checks: &self.pn.marks.checks(&self.session), git: self.pn.marks.git(), folder: &self.pn.marks.folder(), outside: self.pn.marks.outside() };
        let nodes = Rc::new(tree(p, &facts));
        // The project's own file first: the rest are mostly in its folder.
        let files = dir.iter().flat_map(|d| [&names.project].into_iter().chain(&names.sheets).chain(&names.boards).map(|f| d.join(f))).chain(jobs.iter().cloned()).chain(libs.iter().filter_map(|l| l.path.clone()));
        let files = if dir.is_some() { files.collect() } else { vec![] };
        self.pn.marks.watch(files);
        let t = &mut self.pn.tree;
        (t.key, t.nodes, t.unsaved) = (Some(key), nodes, unsaved + usize::from(own));
        t.made += 1;
    }

    /// The rows that show, for the folds and the search text as they are.
    fn pt_lines(&mut self, libs: &[Lib]) -> Rc<Vec<Line>> {
        let want = self.pn.find.trim().to_lowercase();
        self.pn_find(&want);
        let found = self.pn.found.as_ref().filter(|_| !want.is_empty()).map(|f| f.1.as_slice()).unwrap_or_default();
        let t = &mut self.pn.tree;
        let key = (t.made, t.folded, want, self.session.edits);
        if let Some((_, lines)) = t.lines.as_ref().filter(|l| l.0 == key) {
            return lines.clone();
        }
        let lines = Rc::new(flatten(&t.nodes, libs, &t.folds, &key.2, found));
        t.lines = Some((key, lines.clone()));
        lines
    }

    /// The panel with no project open.
    fn pn_no_project(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            ui.weak("No project open");
            ui.add_space(6.0);
            for (label, command) in [("New Project...", "app.new.project"), ("Open Project...", "app.open_project")] {
                if ui.button(label).clicked() {
                    self.dispatch(command);
                }
            }
        });
    }

    pub(in crate::shell) fn pn_projects(&mut self, ui: &mut Ui) {
        if self.nothing_open() {
            return self.pn_no_project(ui);
        }
        let front = if self.home.active { None } else { self.docs.get(self.active).map(|d| (d.kind, d.page)) };
        if self.pn.tree.front.is_some_and(|old| Some(old) != front) {
            self.pn.tree.selected.clear();
        }
        self.pn.tree.front = front;
        let saves = self.session.document_change_revision().1;
        self.pn.marks.poll_git(ui.ctx(), saves);
        let libs = self.pn_libs();
        self.pt_tree(&libs);
        let mut todo = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        let saved = self.session.path.is_some();
        let status = save_status(self.pn.tree.unsaved, saved);
        toolbar(ui, &status, self.pn.tree.unsaved > 0 || !saved, &mut self.pn.find, &mut todo);
        let lines = self.pt_lines(&libs);
        let reveal = if std::mem::take(&mut self.pn.tree.reveal) { self.pn.tree.selected.first().and_then(|k| lines.iter().position(|l| pick_key(&libs, l.at).as_ref() == Some(k))) } else { None };
        let mut renaming = self.pn.renaming.take();
        let mut list = List { shell: self, libs: &libs, status: &status, renaming: &mut renaming, todo: &mut todo };
        let mut area = egui::ScrollArea::vertical().id_salt("pn_project_list").auto_shrink([false, false]);
        if let Some(i) = reveal {
            area = area.vertical_scroll_offset((ROW * i as f32 - ui.available_height() / 2.0).max(0.0));
        }
        area.show_rows(ui, ROW, lines.len(), |ui, shown| {
            for line in &lines[shown] {
                list.line(ui, line);
            }
        });
        self.pn.renaming = renaming;
        if let Some(what) = todo {
            self.pt_do(what);
        }
    }

    fn pt_do(&mut self, what: Do) {
        match what {
            Do::Open(kind, i) => {
                self.pn.tree.selected.clear();
                self.pn_open_doc(kind, i);
            }
            Do::Stack(i) => {
                self.pn.tree.selected.clear();
                self.st_open(i);
            }
            Do::Rename(DocKind::Schematic, i, name) => drop(self.engine("sch.sheet.set", json!({"sheet": i, "name": name}))),
            Do::Rename(DocKind::Pcb, i, name) => drop(self.engine("pcb.board.set", json!({"board": i, "name": name}))),
            Do::Close(kind, i) => {
                if let Some(tab) = self.docs.iter().position(|d| d.kind == kind && d.page == Page::Design(i)) {
                    self.dt_request_single_close(tab);
                }
                if self.pn_none_open() {
                    self.home_show();
                }
            }
            Do::Remove(DocKind::Schematic, i) => drop(self.engine("sch.sheet.remove", json!({"sheet": i}))),
            Do::Remove(DocKind::Pcb, i) => drop(self.engine("pcb.board.remove", json!({"board": i}))),
            Do::DeleteFile(kind, i) => self.ask_delete_file(kind, i),
            Do::Altium => self.altium_ask(),
            Do::SaveAll => self.save_all(|_, _| {}),
            Do::OutJob(job) => self.open_outjob(job),
            // One this app has no tab for is shown in its folder, not started: a project from
            // someone else can hold a program.
            Do::File(path) => if gerber_doc::is_fab(&path) { self.gv_open(path) } else { outjob_doc::reveal(&path) },
            Do::Command(id) => self.dispatch(id),
            Do::Variant(v) => drop(self.engine("project.variant.set_active", json!({"variant": v}))),
            Do::Lib(what) => self.pn_lib_do(what),
            Do::Pick(key, held) => {
                let libs = self.pn_libs();
                self.pn.tree.pick(&libs, key, held);
            }
            Do::Fold(key, open) => {
                self.pn.tree.folds.insert(key, open);
                self.pn.tree.folded += 1;
            }
            Do::FoldAll => {
                let libs = self.pn_libs();
                let t = &mut self.pn.tree;
                fold_all(&t.nodes, &libs, &mut t.folds);
                t.folded += 1;
            }
            Do::Check => self.check_project(),
            Do::Found(i) => {
                if let Some(go) = self.pn.found.as_ref().and_then(|f| f.1.get(i)).map(|h| h.go.clone()) {
                    self.pn_find_go(go);
                }
            }
            Do::Convert => self.convert_open(),
            Do::HideConvert => self.convert.hidden = true,
        }
    }
}

/// Save all, add, check and fold, then the search field.
fn toolbar(ui: &mut Ui, status: &str, can_save: bool, text: &mut String, todo: &mut Option<Do>) {
    let t = Tokens::get();
    let bar = egui::Frame::NONE.inner_margin(egui::Margin { left: 4, right: 6, top: 3, bottom: 3 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            if tool(ui, Glyph::Save, "Save all", &format!("Save all ({status})"), can_save).clicked() {
                *todo = Some(Do::SaveAll);
            }
            let plus = tool(ui, Glyph::Plus, "Add to project", "Add to the project", true);
            egui::Popup::menu(&plus).show(|ui| add_menu(ui, todo));
            if tool(ui, Glyph::Tick, "Check", "Check every sheet (ERC) and board (DRC)", true).clicked() {
                *todo = Some(Do::Check);
            }
            if tool(ui, Glyph::Folds, "Fold or unfold all", "Fold all, or unfold all", true).clicked() {
                *todo = Some(Do::FoldAll);
            }
            ui.add_space(5.0);
            search(ui, text);
        });
    });
    ui.painter().hline(bar.response.rect.x_range(), bar.response.rect.bottom() - 0.5, Stroke::new(1.0, t.border));
}

fn search(ui: &mut Ui, text: &mut String) {
    let r = prop_rows::entry(ui, vec2(ui.available_width(), 22.0), text, "Search", false).on_hover_text("Find files, parts and nets");
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        text.clear();
    }
}

/// A menu entry that runs a command.
fn entry(ui: &mut Ui, label: &str, tip: &str, id: &'static str, todo: &mut Option<Do>) {
    let r = ui.button(label);
    let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
    if r.clicked() {
        *todo = Some(Do::Command(id));
        ui.close();
    }
}

/// What can be made new in the project.
fn new_menu(ui: &mut Ui, todo: &mut Option<Do>) {
    entry(ui, "Schematic", "", "app.new.schematic", todo);
    entry(ui, "PCB", "", "app.new.pcb", todo);
    entry(ui, "Schematic Library", "A new part in the project's library, opened in the symbol editor", "project.add_new_to_project.schematic_library", todo);
    entry(ui, "PCB Library", "A new footprint in the project's library, which parts can link to", "project.add_new_to_project.pcb_library", todo);
    ui.menu_button("Export Set", |ui| {
        for (label, id) in [("JLCPCB", "template.outjob.jlcpcb"), ("PCBWay", "template.outjob.pcbway"), ("Custom...", "template.outjob.custom")] {
            entry(ui, label, "", id, todo);
        }
    });
}

/// The toolbar's + menu.
fn add_menu(ui: &mut Ui, todo: &mut Option<Do>) {
    new_menu(ui, todo);
    ui.separator();
    entry(ui, "Add Existing to Project...", "A sheet, a board or a .cclib library from disk", "project.add_existing_to_project", todo);
    entry(ui, "Add Existing Library...", "A .cclib file on this computer", "app.library.add_existing", todo);
    entry(ui, "Variant Management...", "", "project.variants", todo);
}

fn altium_entry(ui: &mut Ui, todo: &mut Option<Do>) {
    if ui.button("Changes In Altium...").clicked() {
        *todo = Some(Do::Altium);
        ui.close();
    }
    ui.separator();
}

/// Altium's right-click menu of a project.
fn project_menu(ui: &mut Ui, todo: &mut Option<Do>) {
    entry(ui, "Validate PCB Project", "", "project.compile_pcb_project", todo);
    ui.menu_button("Add New to Project", |ui| new_menu(ui, todo));
    entry(ui, "Add Existing to Project...", "A sheet, a board or a .cclib library from disk", "project.add_existing_to_project", todo);
    entry(ui, "Save Project", "", "app.save_project", todo);
    entry(ui, "Project Options...", "", "project.project_options", todo);
    // What is not built yet sits below the built actions, so the top of the menu always works.
    let soon = panel_fields::soon_entries("panel.projects", "Project Tree");
    if !soon.is_empty() {
        ui.separator();
    }
    let w = soon.iter().map(|l| soon::row_width(ui, l, None, false)).fold(180.0, f32::max);
    for l in &soon {
        soon::menu_row(ui, w, None, l, None, None, false);
    }
}

/// The rows as they are drawn: what they read, and what they ask for.
struct List<'a> {
    shell: &'a Shell,
    libs: &'a [Lib],
    status: &'a str,
    renaming: &'a mut Renaming,
    todo: &'a mut Option<Do>,
}

fn row_id(ui: &Ui, key: impl std::hash::Hash + std::fmt::Debug) -> Id {
    prop_rows::window_id(ui, Id::unique(("pn_project_row", key)))
}

impl List<'_> {
    fn line(&mut self, ui: &mut Ui, line: &Line) {
        match line.at {
            At::Node(i) => self.node(ui, &self.shell.pn.tree.nodes[i], line),
            At::Group(lib, group, n) => self.group(ui, lib, group, n, line),
            At::Part(lib, i) => self.part(ui, lib, i, line),
            At::Inside(lib, i, kind) => self.inside(ui, lib, i, kind, line.depth),
            At::Footprint(lib, i) => self.footprint(ui, lib, i, line.depth),
            At::More(n) => heading(ui, &format!("{n} more: search for them"), line.depth),
            At::Heading(title) => heading(ui, title, 0),
            At::Found(i) => self.found(ui, i),
            At::Nothing => heading(ui, "Nothing found", 0),
        }
    }

    /// The document in the front tab.
    fn front(&self) -> Option<&crate::shell::Doc> {
        self.shell.docs.get(self.shell.active).filter(|_| !self.shell.home.active)
    }

    fn node(&mut self, ui: &mut Ui, n: &Node, line: &Line) {
        if matches!(n.what, What::Missing) {
            return self.missing(ui, n);
        }
        let (mut open, mut selected) = (true, false);
        if let What::Doc(kind, i) = n.what {
            if self.renaming.as_ref().is_some_and(|r| r.0 == kind && r.1 == i) {
                return rename_row(ui, n.depth, &self.shell.name_of(kind, i), self.renaming, self.todo);
            }
            open = self.shell.pn_doc_id(kind, i).is_some_and(|id| !self.shell.pn.closed.contains(&id));
            selected = open && self.shell.pn.tree.selected.is_empty() && self.front().is_some_and(|d| d.kind == kind && d.page == Page::Design(i));
        } else if let What::Stack(i) = n.what {
            selected = self.shell.pn.tree.selected.is_empty() && self.front().is_some_and(|d| self.shell.st_board_of(d.page) == Some(i));
        }
        // An open library shows its parts, not how many.
        let note = if line.fold == Fold::Open && matches!(n.what, What::Lib(_)) { "" } else if line.outside { "Changed" } else { &n.note };
        let badge = if n.what == What::Project && self.shell.offered() && !self.shell.convert.hidden { convert::from_session(&self.shell.session) } else { None };
        let row = Row { depth: n.depth, fold: line.fold, selected, strong: n.what == What::Project, dirty: n.dirty, badge: badge.map(|f| f.name()), note, warn: line.outside, check: line.check, git: line.git, ..Row::new(n.glyph, &n.label) };
        let (r, badge_resp) = row.show_badged(ui, row_id(ui, &n.key), || format!("{}{}", self.tip(n, open), if line.outside { "\nChanged in Altium: click Changed to see what" } else { "" }));
        if let (Some(br), Some(from)) = (badge_resp.as_ref(), badge)
            && let Some(act) = convert::badge_menu(br, from)
        {
            *self.todo = Some(match act {
                convert::BadgeAct::Convert => Do::Convert,
                convert::BadgeAct::Hide => Do::HideConvert,
            });
        }
        let on_badge = badge_resp.is_some_and(|b| b.clicked());
        if r.clicked() && !on_badge && line.outside && Row::on_note(&r) {
            *self.todo = Some(Do::Altium);
        } else if r.clicked() && !on_badge {
            *self.todo = self.click(n, line.fold, line.fold != Fold::Leaf && Row::on_fold(&r, n.depth)).or(self.todo.take());
        }
        r.context_menu(|ui| {
            if line.outside && n.what != What::Project {
                altium_entry(ui, self.todo);
            }
            self.menu(ui, n, open);
        });
    }

    /// A listed file that was not on disk when the project opened. A click does nothing.
    fn missing(&self, ui: &mut Ui, n: &Node) {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), egui::Sense::hover());
        let left = r.left() + Row::indent(n.depth);
        let text = format!("{} (missing)", n.label);
        line_text(ui, egui::Rect::from_min_max(egui::pos2(left, r.top()), r.max), egui::Align::Min, &text, egui::FontId::proportional(crate::shell::panel_rows::TEXT), ui.visuals().weak_text_color());
        let _ = resp.on_hover_text(format!("{} is missing: put it back beside the project file and open the project again", n.file));
    }

    fn tip(&self, n: &Node, open: bool) -> String {
        let unsaved = if n.dirty { " (not saved)" } else { "" };
        match &n.what {
            What::Project => format!("{}\n{}\nRight-click for the project's menu", n.file, self.status),
            What::Sources => "The project's sheets, boards and panels".into(),
            What::Doc(..) => format!("{}{unsaved}{}", n.file, if open { "" } else { "\nClosed: click to open" }),
            What::Stack(_) => "The board's layers, materials and thicknesses\nClick to open".into(),
            What::Missing => format!("{} is missing", n.file),
            What::Libraries => "The project's own library, and the ones added to it".into(),
            What::Lib(i) if self.libs[*i].remove.is_some() && self.libs[*i].parts.is_empty() && self.libs[*i].footprints.is_empty() => format!("{}\nNothing in it: the library file is missing or empty", n.file),
            What::Lib(_) => format!("{}{unsaved}", n.file),
            What::Variants => "Which parts are fitted. Right-click for Variant Management".into(),
            What::Variant(_) => format!("{}{}", n.file, if n.note.is_empty() { "\nClick to make current" } else { "" }),
            What::Outputs => "The project's Export Sets, which write the Gerber, drill and assembly files".into(),
            What::Job(_) => format!("{}\nClick to open it, where Generate All writes the fab files", n.file),
            What::Files => "What else is in the project's folder".into(),
            What::Dir(_) => n.file.clone(),
            What::File(_) => format!("{}\nClick to open it. A file this app cannot open is shown in its folder", n.file),
        }
    }

    fn click(&self, n: &Node, fold: Fold, arrow: bool) -> Option<Do> {
        match &n.what {
            What::Doc(kind, i) if !arrow => Some(Do::Open(*kind, *i)),
            What::Stack(i) if !arrow => Some(Do::Stack(*i)),
            What::Missing => None,
            What::Variant(v) => n.note.is_empty().then(|| Do::Variant(v.clone())),
            What::Job(j) => Some(Do::OutJob(j.clone())),
            What::File(f) => Some(Do::File(f.clone())),
            // A search shows everything open.
            _ if fold == Fold::Leaf || !self.shell.pn.find.trim().is_empty() => None,
            _ => Some(Do::Fold(n.key.clone(), fold == Fold::Shut)),
        }
    }

    fn menu(&mut self, ui: &mut Ui, n: &Node, open: bool) {
        let mut ask = None;
        match &n.what {
            What::Project => {
                if self.shell.altium_differs() {
                    altium_entry(ui, self.todo);
                }
                project_menu(ui, self.todo);
            }
            What::Sources => {
                entry(ui, "Add New Schematic", "", "app.new.schematic", self.todo);
                entry(ui, "Add New PCB", "", "app.new.pcb", self.todo);
                entry(ui, "Add Existing to Project...", "A sheet, a board or a .cclib library from disk", "project.add_existing_to_project", self.todo);
            }
            What::Doc(kind, i) => self.doc_menu(ui, *kind, *i, open),
            What::Stack(i) => {
                if ui.button("Open").clicked() {
                    *self.todo = Some(Do::Stack(*i));
                    ui.close();
                }
            }
            What::Missing => {}
            What::Libraries => project_libs::library_menu(ui, None, &mut ask),
            What::Lib(i) => project_libs::lib_menu(ui, &self.libs[*i], &mut ask),
            What::Variants | What::Variant(_) => entry(ui, "Variant Management...", "", "project.variants", self.todo),
            What::Outputs | What::Job(_) => entry(ui, "New Export Set", "", "app.new.output_job_file", self.todo),
            What::Files => {}
            What::Dir(p) | What::File(p) => {
                if ui.button("Show in Folder").clicked() {
                    outjob_doc::reveal(p);
                    ui.close();
                }
            }
        }
        if let Some(what) = ask {
            *self.todo = Some(Do::Lib(what));
        }
    }

    fn doc_menu(&mut self, ui: &mut Ui, kind: DocKind, i: usize, open: bool) {
        if ui.button("Rename").clicked() {
            *self.renaming = Some((kind, i, self.shell.name_of(kind, i)));
            ui.close();
        }
        if ui.add_enabled(open, egui::Button::new("Close")).clicked() {
            *self.todo = Some(Do::Close(kind, i));
            ui.close();
        }
        let p = &self.shell.session.project;
        let others = p.sheets.len() + p.boards.len() > 1;
        let last = "A project keeps at least one document";
        if ui.add_enabled(others, egui::Button::new("Remove from Project")).on_hover_text("Its file stays on disk").on_disabled_hover_text(last).clicked() {
            *self.todo = Some(Do::Remove(kind, i));
            ui.close();
        }
        // One that was never saved has no file.
        if self.shell.doc_file(kind, i).is_some() && ui.add_enabled(others, egui::Button::new("Delete File...")).on_disabled_hover_text(last).clicked() {
            *self.todo = Some(Do::DeleteFile(kind, i));
            ui.close();
        }
    }

    /// Whether the part or footprint `id` is in the front tab.
    fn in_front(&self, id: &str) -> bool {
        self.front().and_then(|d| d.page.part()).and_then(|i| self.shell.session.editing.get(i)).is_some_and(|p| p.id.eq_ignore_ascii_case(id))
    }

    fn ask(&mut self, what: Option<LibDo>) {
        if let Some(what) = what {
            *self.todo = Some(Do::Lib(what));
        }
    }

    /// The Parts or the Footprints of a library, with how many it lists.
    fn group(&mut self, ui: &mut Ui, lib: usize, group: Group, n: usize, line: &Line) {
        let key = self.libs[lib].row_key(group, "");
        let tip = || match group {
            Group::Parts => "The parts of this library. Each links to a footprint",
            Group::Footprints => "The footprints of this library. Several parts can link to one",
        };
        let r = Row { depth: line.depth, fold: line.fold, note: &n.to_string(), ..Row::new(None, group.title()) }.show(ui, row_id(ui, &key), || tip().into());
        if r.clicked() && line.fold != Fold::Leaf && self.shell.pn.find.trim().is_empty() {
            *self.todo = Some(Do::Fold(key, line.fold == Fold::Shut));
        }
    }

    /// Select a clicked row; a right-click on one that is selected keeps them all.
    fn pick(&mut self, ui: &Ui, r: &Response, key: &str, selected: bool) {
        if r.clicked() || r.secondary_clicked() && !selected {
            *self.todo = Some(Do::Pick(key.into(), if r.clicked() { ui.input(|i| i.modifiers) } else { Modifiers::NONE }));
        }
    }

    fn part(&mut self, ui: &mut Ui, lib: usize, i: usize, line: &Line) {
        let part = &self.libs[lib].parts[i];
        let key = self.libs[lib].row_key(Group::Parts, &part.id);
        let picked = self.shell.pn.tree.selected.contains(&key);
        let linked = if part.symbol_only { "No footprint" } else { &part.footprint };
        // Open, its footprint is on a row of its own.
        let note = if line.fold == Fold::Open { "" } else { linked };
        let selected = if self.shell.pn.tree.selected.is_empty() { self.in_front(&part.id) } else { picked };
        let row = Row { depth: line.depth, fold: line.fold, selected, dirty: part.dirty, note, warn: part.symbol_only, ..Row::new(Glyph::Part, &part.id) };
        let tip = || format!("{}{}{}\nDouble-click to open its symbol; right-click for the rest", part.id, if linked.is_empty() { String::new() } else { format!(": {linked}") }, if part.dirty { " (not saved)" } else { "" });
        let r = row.show(ui, row_id(ui, &key), tip);
        self.pick(ui, &r, &key, picked);
        let mut ask = r.double_clicked().then(|| LibDo::Open(part.id.clone(), DocKind::Schematic));
        if r.clicked() && ask.is_none() && Row::on_fold(&r, line.depth) {
            *self.todo = Some(Do::Fold(key, line.fold == Fold::Shut));
        }
        r.context_menu(|ui| project_libs::part_menu(ui, part, self.shell.pn.tree.picked_parts(&part.id), &mut ask));
        self.ask(ask);
    }

    /// What an open part holds: its symbol, and the footprint it links to.
    fn inside(&mut self, ui: &mut Ui, lib: usize, i: usize, kind: DocKind, depth: usize) {
        let part = &self.libs[lib].parts[i];
        let (glyph, label, note, tip) = match kind {
            DocKind::Schematic => (Glyph::Symbol, "Symbol", "", "Double-click to open it"),
            DocKind::Pcb if part.footprint.is_empty() => (Glyph::Footprint, "No footprint", "", "Double-click to draw one"),
            DocKind::Pcb => (Glyph::Footprint, part.footprint.as_str(), "Link", "Double-click to open the footprint it links to"),
        };
        let key = self.libs[lib].row_key(Group::Parts, &part.id);
        let r = Row { depth, note, ..Row::new(glyph, label) }.show(ui, row_id(ui, (key, label)), || tip.into());
        self.ask(r.double_clicked().then(|| LibDo::Open(part.id.clone(), kind)));
    }

    fn footprint(&mut self, ui: &mut Ui, lib: usize, i: usize, depth: usize) {
        let l = &self.libs[lib];
        let f = &l.footprints[i];
        let key = l.row_key(Group::Footprints, &f.name);
        let picked = self.shell.pn.tree.selected.contains(&key);
        let selected = if self.shell.pn.tree.selected.is_empty() { self.in_front(&footprint::id_of(&f.name)) } else { picked };
        let row = Row { depth, selected, dirty: f.dirty, note: &project_libs::used(f), ..Row::new(Glyph::Footprint, &f.name) };
        let r = row.show(ui, row_id(ui, (&key, i)), || match f.parts.is_empty() {
            true => format!("{}: no part links to it\nDouble-click to open it", f.name),
            false => format!("{} to {}\nDouble-click to open it", parts_text(&f.parts, "links", "link"), f.name),
        });
        self.pick(ui, &r, &key, picked);
        let mut ask = r.double_clicked().then(|| LibDo::OpenFootprint(f.which.clone()));
        if r.clicked() {
            r.request_focus();
        }
        if r.has_focus() {
            // F2 and Delete work on the row clicked last, while the pointer stays in the panel.
            let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
            if key(Key::F2) {
                ask = Some(project_libs::ask(FpAsk::Rename, l, f));
            } else if key(Key::Delete) || key(Key::Backspace) {
                ask = Some(project_libs::ask(if f.parts.is_empty() { FpAsk::Delete } else { FpAsk::InUse }, l, f));
            } else if !ui.rect_contains_pointer(ui.clip_rect()) {
                r.surrender_focus();
            }
        }
        r.context_menu(|ui| project_libs::footprint_menu(ui, l, f, &mut ask));
        self.ask(ask);
    }

    /// A placed part or net the search found.
    fn found(&mut self, ui: &mut Ui, i: usize) {
        let Some(h): Option<&Hit> = self.shell.pn.found.as_ref().and_then(|f| f.1.get(i)) else { return };
        let row = Row { depth: 1, note: &h.note, ..Row::new(if h.net { Glyph::Net } else { Glyph::Part }, &h.name) };
        let r: Response = row.show(ui, row_id(ui, ("found", i)), || "Click to select it and zoom to it".into());
        if r.clicked() {
            *self.todo = Some(Do::Found(i));
        }
    }
}

/// The field a document's name is typed in: Enter renames it, and clicking away or Esc does not.
fn rename_row(ui: &mut Ui, depth: usize, was: &str, renaming: &mut Renaming, todo: &mut Option<Do>) {
    let Some((kind, index, text)) = renaming else { return };
    let r = ui
        .horizontal(|ui| {
            ui.add_space(Row::indent(depth));
            prop_rows::entry(ui, vec2(ui.available_width(), ROW), text, "", false)
        })
        .inner;
    // Read Enter before asking for focus again: the request would hide that it was lost.
    if r.lost_focus() {
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.trim().is_empty() && text.trim() != was {
            *todo = Some(Do::Rename(*kind, *index, text.trim().to_string()));
        }
        *renaming = None;
    } else {
        r.request_focus();
    }
}

#[cfg(test)]
#[path = "project_tree_tests.rs"]
mod tests;
