//! File > New > Project: a dialog for the project's name and folder, then a project saved on disk
//! with one empty sheet and one board (or the USB LED template), under version control, opened on
//! its schematic. File > New > Schematic and PCB add a document to the open project.
//! Dev: `COPPERCRAFT_NEW_PROJECT=1` opens the dialog at start, for screenshots.

use super::{DocKind, Page, Shell};
use coppercraft_engine::Session;
use egui::RichText;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) const USB_LED_BOARD: &str = include_str!("../../../../examples/usb_led_board.json");

#[derive(Default)]
pub struct Dialog {
    open: bool,
    name: String,
    /// The folder the project's own folder goes in.
    parent: String,
    template: bool,
    sheet: SheetStyle,
    error: Option<String>,
    focus: bool,
}

/// The paper and title block every sheet of the new project starts with.
pub struct SheetStyle {
    pub paper: &'static str,
    pub portrait: bool,
    pub template: String,
}

impl Default for SheetStyle {
    /// The paper, orientation and title block from Preferences > Schematic.
    fn default() -> Self {
        let p = super::prefs::get();
        Self { paper: p.sheet_size, portrait: p.sheet_portrait, template: p.sheet_template }
    }
}

fn parent_from(home: Option<std::ffi::OsString>, profile: Option<std::ffi::OsString>) -> PathBuf {
    let base = home.or(profile).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Documents").join("Coppercraft")
}

/// ~/Documents/Coppercraft, or %USERPROFILE%\Documents\Coppercraft on Windows.
fn default_parent() -> PathBuf {
    parent_from(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

/// A step that writes files: outputs, the save itself, and export set templates (which go in the
/// project folder, so they wait for the save).
fn writes_files(step: &Value) -> bool {
    let c = step["command"].as_str().unwrap_or("");
    c == "outjob.run" || c == "project.save" || c.starts_with("export.") || (c == "project.add_template" && step["params"]["kind"] == "outjob")
}

/// A bundled command script without the steps that write files, so it runs from anywhere.
pub(super) fn script(text: &str) -> Value {
    let mut v: Value = serde_json::from_str(text).expect("bundled script");
    if let Some(steps) = v.as_array_mut() {
        steps.retain(|s| !writes_files(s));
    }
    v
}

/// The bundled script's export set templates, added once the project is saved.
fn templates_after_save(text: &str) -> Vec<Value> {
    let v: Value = serde_json::from_str(text).expect("bundled script");
    v.as_array().into_iter().flatten().filter(|s| s["command"] == "project.add_template" && writes_files(s)).cloned().collect()
}

/// Run a script into a fresh session with no undo history and nothing unsaved. The project has no
/// file yet, so a part the script saves stays in the session; the first save writes it to the
/// project's library.
pub(super) fn session_from(script: &Value) -> Result<Session, String> {
    let mut s = coppercraft_engine::session();
    let steps = script.as_array().ok_or("a script is a JSON array of steps")?;
    for run in steps.split_inclusive(|step| step["command"] == "part.save") {
        let (last, before) = run.split_last().expect("a run has a step");
        if last["command"] != "part.save" {
            s.run_script(&json!(run)).map_err(|e| e.to_string())?;
            continue;
        }
        s.run_script(&json!(before)).map_err(|e| e.to_string())?;
        let id = last["params"]["part"].as_str().unwrap_or_default();
        let part = coppercraft_engine::commands::part::open_part(&mut s, id).map_err(|e| e.to_string())?.clone();
        s.add_project_part(part);
    }
    s.reset_history();
    s.dirty = false;
    Ok(s)
}

/// The template renamed to the project, or one empty sheet and a board with no shape yet: Update
/// PCB parks the parts at the origin, and Design > Board Shape > Define from Rectangle draws the
/// outline around them (a preset 50 x 50 mm shape left them parked beside it).
fn steps(name: &str, template: bool) -> Value {
    if !template {
        return json!([
            {"command": "project.new", "params": super::prefs::new_project(name)},
            {"command": "sch.sheet.add", "params": super::prefs::new_sheet("Main")},
            {"command": "pcb.board.add", "params": {"name": name}},
        ]);
    }
    let mut v = script(USB_LED_BOARD);
    for s in v.as_array_mut().into_iter().flatten() {
        if matches!(s["command"].as_str(), Some("project.new" | "pcb.board.add")) {
            s["params"]["name"] = json!(name);
        }
    }
    v
}

fn creates(parent: &str, name: &str) -> (String, String) {
    let path = Path::new(parent).join(name.trim());
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    (format!("Creates {}", super::export_window::short_path(&path, home.as_deref())), path.display().to_string())
}

/// Make `dir`, build the project in it, save `<name>.ccprj` and start version control.
/// Returns the session, the project file and a note if version control could not start.
pub(super) fn create(name: &str, dir: &Path, template: bool, sheet: &SheetStyle) -> Result<(Session, PathBuf, Option<String>), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the project a name.".into());
    }
    if name.contains(['/', '\\', ':']) || name.starts_with('.') {
        return Err(format!("\"{name}\" can't be a file name: leave out / \\ : and a leading dot."));
    }
    let file = dir.join(format!("{name}.ccprj"));
    if file.exists() {
        return Err(format!("{} already exists. Choose another name or folder.", file.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let mut s = session_from(&steps(name, template))?;
    let orientation = if sheet.portrait { "portrait" } else { "landscape" };
    s.run("sch.sheet.template.apply", json!({"template": sheet.template, "size": sheet.paper, "orientation": orientation})).map_err(|e| e.to_string())?;
    s.run("project.save", json!({"path": file})).map_err(|e| e.to_string())?;
    for step in templates_after_save(if template { USB_LED_BOARD } else { "[]" }) {
        s.run("project.add_template", step["params"].clone()).map_err(|e| e.to_string())?;
    }
    let vcs = s.run("vcs.init", json!({})).err().map(|e| format!("version control was not started: {e}"));
    s.reset_history();
    s.dirty = false;
    Ok((s, file, vcs))
}

impl Shell {
    /// File > New > Project.
    pub(super) fn np_show(&mut self) {
        let parent = default_parent();
        let name = (1..).map(|n| format!("Board{n}")).find(|n| !parent.join(n).exists()).unwrap_or_default();
        self.np = Dialog { open: true, name, parent: parent.display().to_string(), template: false, sheet: SheetStyle::default(), error: None, focus: true };
    }

    /// Replace the open project with `s`, show its first schematic and leave Home.
    pub(super) fn np_use(&mut self, s: Session, note: String) {
        self.replace_project_session(s);
        self.pn = Default::default();
        // The parts an example's script made stay open to be saved with it, without tabs of their own.
        self.closed_part_tabs = self.session.editing.iter().flat_map(|p| [DocKind::Schematic, DocKind::Pcb].map(|k| (p.id.clone(), k))).collect();
        self.rebuild_docs();
        self.pn_show_first();
        self.tool = super::tools::Tool::Select;
        self.home.active = false;
        self.messages.push(note);
    }

    /// File > New > Schematic or PCB: the next free SheetN or PCBN, added to the open project.
    pub(super) fn add_document(&mut self, kind: DocKind) {
        let name = match kind {
            DocKind::Schematic => self.next_schematic_name(),
            DocKind::Pcb => (1..).map(|n| format!("PCB{n}")).find(|name| {
                !self.session.project.boards.iter().any(|board| board.name.eq_ignore_ascii_case(name))
            }).expect("finite board list"),
        };
        let made = match kind {
            DocKind::Schematic => self.engine("sch.sheet.add", super::prefs::new_sheet(&name)).and_then(|v| v["sheet"].as_u64()),
            DocKind::Pcb => self.engine("pcb.board.add", json!({"name": name})).and_then(|v| v["board"].as_u64()),
        };
        if let Some(i) = made
            && let Some(at) = self.docs.iter().position(|d| d.kind == kind && d.page == Page::Design(i as usize))
        {
            self.active = at;
            self.home.active = false;
        }
    }

    pub(super) fn new_project_dialog(&mut self, ctx: &egui::Context) {
        if std::env::var_os("COPPERCRAFT_NEW_PROJECT").is_some() && self.dev.frame == 1 && !self.np.open {
            self.np_show();
        }
        if !self.np.open {
            return;
        }
        let (mut go, mut cancel) = (false, false);
        let t = solidcraft_theme::Tokens::get();
        let d = &mut self.np;
        use crate::shell::dialog::{button, field, main_button, Part, Popup, Size};
        let shown = Popup { id: "new-project", title: "New Project", subtitle: "", size: Size::Medium }.show_blocking(ctx, |ui, part| match part {
            Part::Body => {
                egui::Grid::new("np-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Name");
                    let r = field(ui, &mut d.name, 420.0);
                    if d.focus {
                        r.request_focus();
                        d.focus = false;
                    }
                    ui.end_row();
                    ui.label("Location");
                    ui.horizontal(|ui| {
                        field(ui, &mut d.parent, 330.0);
                        if ui.button("Browse...").clicked()
                            && let Some(dir) = crate::shell::dialog::FileDialog::new().set_title("Folder for the new project").set_directory(&d.parent).pick_folder()
                        {
                            d.parent = dir.display().to_string();
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    let (shown, full) = creates(&d.parent, &d.name);
                    ui.allocate_ui_with_layout(egui::vec2(420.0, 0.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_width(420.0);
                        ui.add(egui::Label::new(RichText::new(shown).color(t.form_dim).small()).truncate()).on_hover_text(full);
                    });
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.label("Start from");
                ui.radio_value(&mut d.template, false, "An empty project: one schematic sheet and a two-layer board (draw its shape once the parts are on it)");
                ui.radio_value(&mut d.template, true, "A template: USB-C 5 V input, 3.3 V LDO and an LED, placed and routed");
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    use coppercraft_model::frame::{self, PAPERS};
                    ui.label("Sheets");
                    let label = |n: &str| PAPERS.iter().find(|p| p.name == n).map_or(n.to_string(), |p| p.label.to_string());
                    egui::ComboBox::from_id_salt("np-paper").selected_text(label(d.sheet.paper)).width(170.0).show_ui(ui, |ui| {
                        for p in &PAPERS {
                            ui.selectable_value(&mut d.sheet.paper, p.name, p.label);
                        }
                    });
                    egui::ComboBox::from_id_salt("np-orient").selected_text(if d.sheet.portrait { "Portrait" } else { "Landscape" }).width(100.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.sheet.portrait, false, "Landscape");
                        ui.selectable_value(&mut d.sheet.portrait, true, "Portrait");
                    });
                    egui::ComboBox::from_id_salt("np-template").selected_text(d.sheet.template.clone()).width(110.0).show_ui(ui, |ui| {
                        for t in frame::templates(&Default::default()) {
                            ui.selectable_value(&mut d.sheet.template, t.name.clone(), t.name);
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(RichText::new("The folder becomes a git repository, so every saved revision can be compared and restored.").color(t.form_dim).small());
            }
            Part::Buttons => {
                go |= main_button(ui, "Create", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {
                if let Some(e) = &d.error {
                    ui.label(RichText::new(e).color(t.error));
                }
            }
        });
        go |= shown.enter;
        if cancel || shown.close {
            self.np.open = false;
            return;
        }
        if !go {
            return;
        }
        self.np_go();
    }
}

impl Shell {
    #[cfg(test)]
    pub(super) fn np_fill(&mut self, name: &str, parent: &Path) {
        self.np.name = name.into();
        self.np.parent = parent.display().to_string();
    }

    /// The dialog's Create button.
    pub(super) fn np_go(&mut self) {
        // Ask about unsaved work before anything is written.
        let after = super::recovery::After::Create;
        if self.needs_save(&after) {
            self.np.open = false;
            self.guard(after);
        } else {
            self.np_create();
        }
    }

    /// The question was cancelled: back to the dialog.
    pub(super) fn np_reopen(&mut self) {
        self.np.open = true;
    }

    /// Make the folder and open the new project. A failure brings the dialog back with why.
    pub(super) fn np_create(&mut self) {
        let dir = Path::new(&self.np.parent).join(self.np.name.trim());
        match create(&self.np.name, &dir, self.np.template, &self.np.sheet) {
            Ok((s, file, vcs)) => {
                self.np.open = false;
                self.np_use(s, format!("created {}", file.display()));
                self.messages.extend(vcs);
                self.home_keep(&file);
            }
            Err(e) => {
                self.np.open = true;
                self.np.error = Some(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog_frame(ctx: &egui::Context, s: &mut Shell, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        super::super::popout::fake::pass(ctx, events, |ui| s.new_project_dialog(ui.ctx())).0
    }

    #[test]
    fn a_long_project_path_shortens_in_the_middle_within_the_field() {
        let long = Path::new("start").join("x".repeat(120)).join("Boards");
        let (short, full) = creates(&long.display().to_string(), "Board1");
        let target = Path::new("Boards").join("Board1").display().to_string();
        assert!(short.starts_with("Creates start") && short.contains("...") && short.ends_with(&target), "{short}");
        assert_eq!(full, long.join("Board1").display().to_string());
        let ctx = super::super::popout::fake::context();
        let mut s = Shell::new(&ctx, None);
        s.np_show();
        s.np.name = "Board1".into();
        s.np.parent = long.display().to_string();
        dialog_frame(&ctx, &mut s, vec![]);
        let texts = dialog_frame(&ctx, &mut s, vec![]);
        let (text, rect) = texts.iter().find(|t| t.0.starts_with("Creates ")).expect("the Creates preview");
        assert_eq!(text, &short);
        assert!(rect.width() <= 421.0, "the preview stays inside the field: {}", rect.width());
    }

    #[test]
    fn a_click_outside_keeps_the_new_project_fields_and_escape_and_cancel_close_it() {
        use super::super::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.np_show();
        s.np.name = "My Board".into();
        s.np.parent = "somewhere".into();
        dialog_frame(&ctx, &mut s, vec![]);
        dialog_frame(&ctx, &mut s, vec![]);
        for events in fake::click(egui::pos2(10.0, 10.0)) {
            dialog_frame(&ctx, &mut s, events);
        }
        assert!(s.np.open, "a click beside the dialog leaves it open");
        assert_eq!((s.np.name.as_str(), s.np.parent.as_str()), ("My Board", "somewhere"));
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        dialog_frame(&ctx, &mut s, vec![esc]);
        assert!(!s.np.open, "Escape still closes it");
        s.np_show();
        dialog_frame(&ctx, &mut s, vec![]);
        let seen = dialog_frame(&ctx, &mut s, vec![]);
        let cancel = seen.iter().find(|t| t.0 == "Cancel").expect("the Cancel button").1.center();
        for events in fake::click(cancel) {
            dialog_frame(&ctx, &mut s, events);
        }
        assert!(!s.np.open, "Cancel still closes it");
    }

    #[test]
    fn the_new_project_folder_is_absolute_without_home() {
        let profile = std::env::temp_dir().join("sam");
        let from_profile = parent_from(None, Some(profile.clone().into_os_string()));
        assert!(from_profile.is_absolute(), "{}", from_profile.display());
        assert_eq!(from_profile, profile.join("Documents").join("Coppercraft"));
        let home = std::env::temp_dir().join("sam-home");
        assert_eq!(parent_from(Some(home.clone().into_os_string()), Some(profile.into_os_string())), home.join("Documents").join("Coppercraft"));
        assert!(default_parent().is_absolute());
    }

    #[test]
    fn creates_both_starts_on_disk() {
        let root = std::env::temp_dir().join(format!("cc-new-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (name, template) in [("Blank", false), ("Usb Start", true)] {
            let dir = root.join(name);
            let (s, file, vcs) = create(name, &dir, template, &SheetStyle { paper: "A3", portrait: true, template: "Compact".into() }).unwrap();
            assert!(s.project.sheets.iter().all(|x| x.template == "Compact" && (x.size.x, x.size.y) == (297_000_000, 420_000_000)), "every sheet takes the chosen paper");
            assert!(vcs.is_none(), "{vcs:?}");
            assert_eq!(file, dir.join(format!("{name}.ccprj")));
            for f in [format!("{name}.ccprj"), "Main.ccsch".into(), format!("{name}.ccpcb"), ".git".into()] {
                assert!(dir.join(&f).exists(), "{f} missing in {}", dir.display());
            }
            assert_eq!((s.project.sheets.len(), s.project.boards.len(), s.dirty), (1, 1, false));
            assert_eq!(dir.join("JLCPCB.ccoutjob").exists(), template, "the USB start brings its fab's export set");
            assert_eq!(s.project.boards[0].outline.is_empty(), !template, "an empty start has no board shape until one is drawn");
            assert!(create(name, &dir, template, &SheetStyle::default()).is_err(), "a second project of the same name is refused");
        }
        assert!(create("a/b", &root.join("x"), false, &SheetStyle::default()).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every card on Home opens, built the way a click builds it.
    #[test]
    fn examples_build() {
        std::thread::scope(|scope| {
            for e in &crate::shell::home::EXAMPLES {
                scope.spawn(move || {
                    let s = session_from(&script(e.source)).unwrap_or_else(|err| panic!("{}: {err}", e.name));
                    assert!(!s.project.boards.is_empty() && s.path.is_none() && !s.dirty, "{}", e.name);
                });
            }
        });
    }

    #[test]
    fn an_example_opens_without_its_library_tabs() {
        let ctx = eframe::egui::Context::default();
        for e in &crate::shell::home::EXAMPLES {
            let mut shell = Shell::new(&ctx, None);
            shell.np_use(session_from(&script(e.source)).unwrap(), String::new());
            assert!(shell.docs.iter().all(|d| matches!(d.page, Page::Design(_))), "{}: a library tab is open", e.name);
            assert!(!shell.docs[shell.active].name.is_empty(), "{}: nothing is shown", e.name);
            if let Some(id) = shell.session.editing.first().map(|p| p.id.clone()) {
                shell.pe_open(json!({"part": id}));
                assert!(matches!(shell.docs[shell.active].page, Page::Part(_)), "{}: {id} does not open", e.name);
            }
        }
    }

    #[test]
    fn an_examples_own_part_is_saved_with_the_project() {
        let source = crate::shell::home::EXAMPLES.iter().find(|e| e.path.contains("usb-hub")).unwrap().source;
        let mut s = session_from(&script(source)).unwrap();
        assert_eq!(s.part_source("USB2514B"), "Project");
        let root = std::env::temp_dir().join(format!("cc-example-part-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        s.run("project.save", json!({"path": root.join("hub.ccprj")})).unwrap();
        let parts = coppercraft_parts::cclib::load(&root.join("hub.cclib")).unwrap();
        assert_eq!(parts.iter().find(|p| p.id == "USB2514B").map(|p| p.pins().count()), Some(37));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rp2040_example_opens_with_hierarchy_and_routing() {
        use coppercraft_model::{pcb, sch};

        let session = session_from(&script(crate::shell::home::EXAMPLES.iter().find(|e| e.path.contains("rp2040-hierarchy")).unwrap().source)).unwrap();
        let project = &session.project;
        assert!(session.path.is_none() && !session.dirty && session.can_undo().is_none());
        assert_eq!(project.sheets.len(), 6);
        let overview = &project.sheets[0];
        assert_eq!(overview.name, "Overview");
        let mut linked_sheets: Vec<_> = overview.items.iter().filter_map(|item| {
            let sch::Kind::SheetSymbol(symbol) = &item.kind else { return None };
            coppercraft_connect::child_sheet(project, symbol)
        }).collect();
        linked_sheets.sort_unstable();
        assert_eq!(linked_sheets, [1, 2, 3, 4, 5]);
        assert_eq!(coppercraft_connect::netlist(project).nets.len(), 26);

        let [board] = project.boards.as_slice() else { panic!("expected one PCB") };
        assert_eq!(board.components.len(), 33);
        assert!(board.items.iter().any(|item| matches!(item.kind, pcb::Kind::Track { .. })));
        assert_eq!(project.variants[0].name, "No Power LED");
    }
}
