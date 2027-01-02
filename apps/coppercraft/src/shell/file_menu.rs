//! File and Edit menu commands about the project as a whole: Open (a .ccprj or a project folder),
//! Save As (the project with its libraries and job files, `project.save_as`), Recent Projects,
//! Close (asking about unsaved changes first, see `recovery`), and the Undo History window (`edit.undo_history`; its steps go back and forward with `edit.undo` and `edit.redo`).

use super::dialog::{Part, Popup, Size, button};
use super::recovery::{After, Confirm};
use super::{Shell, outline};
use serde_json::json;
use std::path::PathBuf;

#[derive(Default)]
pub struct State {
    /// The Undo History window is open.
    history: bool,
    /// Help > Getting Started is open.
    pub guide: bool,
    /// Help > CopperCraft Help is open, with what is typed in Find.
    pub help: Option<String>,
    /// The control channel agents attach to (shell/control.rs).
    pub control: super::control::State,
    /// The recent list the Recent Projects menus were last built from.
    /// None makes the next frame fill Recent Projects again.
    pub(super) menu_built_from: Option<Vec<PathBuf>>,
}

const RECENT: &str = "app.recent_projects.open.";

/// Whether `command` is one of the Recent Projects entries this module adds to the menus.
pub fn is_recent_entry(command: &str) -> bool {
    recent_entry_index(command).is_some()
}

pub(super) fn recent_entry_index(command: &str) -> Option<usize> {
    command.strip_prefix(RECENT)?.parse().ok()
}

fn node(label: String, command: Option<String>) -> outline::Node {
    outline::Node { label, command, attrs: vec![], children: vec![], separator: false, accel: None }
}

/// The Recent Projects submenu: one row per project, then Clear.
fn recent_menu(recent: &[PathBuf], clear: &outline::Node) -> Vec<outline::Node> {
    let mut v: Vec<outline::Node> = recent
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let folder = p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            node(format!("{}  {name}  ({folder})", i + 1), Some(format!("{RECENT}{i}")))
        })
        .collect();
    if v.is_empty() {
        v.push(node("No recent projects".into(), None));
    }
    v.push(outline::Node { separator: true, ..node(String::new(), None) });
    v.push(clear.clone());
    v
}

fn set_recent(nodes: &mut [outline::Node], recent: &[PathBuf]) {
    for n in nodes {
        if n.label == "Recent Projects" {
            let clear = n.children.iter().find(|c| c.command.as_deref() == Some("app.recent_projects.clear_recent_projects")).cloned();
            let clear = clear.unwrap_or_else(|| node("Clear Recent Projects".into(), Some("app.recent_projects.clear_recent_projects".into())));
            n.children = recent_menu(recent, &clear);
        } else {
            set_recent(&mut n.children, recent);
        }
    }
}

/// What Save As and Save Copy As say about the files that stayed in the old folder, if any did.
pub(super) fn left_behind_note(result: &serde_json::Value) -> Option<String> {
    let names: Vec<&str> = result["left_behind"].as_array()?.iter().filter_map(|n| n.as_str()).collect();
    let count = result["left_behind_count"].as_u64().unwrap_or(names.len() as u64) as usize;
    if count == 0 {
        return None;
    }
    let shown = names.iter().take(8).copied().collect::<Vec<_>>().join(", ");
    let more = if count > names.len().min(8) { format!(" and {} more", count - names.len().min(8)) } else { String::new() };
    Some(format!("{count} other {} in the old folder {} not copied (only the project, its libraries and job files are): {shown}{more}. Copy by hand any you want with the new project", if count == 1 { "item" } else { "items" }, if count == 1 { "was" } else { "were" }))
}

/// Whether the Save dialog that gave `path` already asked "replace?": only when `path` is itself
/// a file, not a folder (or a name with no extension) that a project would be found or made in.
pub(super) fn confirmed(path: &std::path::Path) -> bool {
    path.is_file()
}

impl Shell {
    /// Save the schematic and PCB project off the window's thread, asking for a path on its first
    /// save. `then` hears whether it was saved, and nothing when another task is still running.
    pub(super) fn save_design(&mut self, ask: bool, then: impl FnOnce(&mut Shell, bool) + 'static) {
        if self.job_refuses("Save Project") {
            return self.not_saved();
        }
        if !ask && self.session.path.is_none() && self.session.came_from_kicad() {
            match self.ask_save.answer_for(&self.session) {
                Some(true) => return self.save_kicad_files(then),
                None => {
                    if let Some(backup) = self.session.altium_originals.as_ref().map(|p| p.join(coppercraft_model::altium_link::KICAD_BACKUPS)) {
                        self.ask_save_open(backup, Some(Box::new(then)));
                        return;
                    }
                }
                Some(false) => {}
            }
        }
        let path = if ask || self.session.path.is_none() {
            super::dialog::FileDialog::new()
                .add_filter("CopperCraft project", &["ccprj"])
                .set_file_name(format!("{}.ccprj", self.session.project.name))
                .save_file()
        } else {
            self.session.path.clone()
        };
        let Some(path) = path else { return then(self, false) };
        let picked = self.session.path.as_ref() != Some(&path);
        let changed = if picked { vec![] } else { self.session.changed_on_disk() };
        if !changed.is_empty() {
            self.ask_changed_on_disk(&path, &changed);
            return then(self, false);
        }
        self.engine_job("project.save", json!({"path": path, "overwrite": picked && confirmed(&path)}), move |shell, saved| {
            if saved.is_none() {
                shell.not_saved();
            }
            then(shell, saved.is_some());
        });
    }

    /// Save the design back into the KiCad files it came from; `then` hears whether it was saved.
    pub(super) fn save_kicad_files(&mut self, then: impl FnOnce(&mut Shell, bool) + 'static) {
        if self.job_refuses("Save to KiCad Files") {
            self.not_saved();
            then(self, false);
            return;
        }
        self.engine_job("project.save_kicad", json!({}), move |shell, saved| match saved {
            Some(_) => then(shell, true),
            None => {
                let error = shell.messages.last().cloned().unwrap_or_default();
                if error.contains("even_if_open: true") {
                    shell.confirm(Confirm {
                        title: "KiCad Files Are Open",
                        // The way round for a command is the button here.
                        text: error.replace(", or give even_if_open: true to write it anyway", "").replace(", or give even_if_open: true to write them anyway", ""),
                        yes: "Save Anyway",
                        run: ("project.save_kicad", json!({"even_if_open": true})),
                        reload: None,
                        then: Some(Box::new(move |shell, saved| {
                            if !saved {
                                shell.not_saved();
                            }
                            then(shell, saved);
                        })),
                        other: None,
                    });
                } else {
                    shell.not_saved();
                    then(shell, false);
                }
            }
        });
    }

    /// [`Shell::save_design`] for tests: whether it saved, waited for.
    #[cfg(test)]
    pub(super) fn save_design_now(&mut self) -> bool {
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let to = done.clone();
        self.save_design(false, move |_, saved| to.set(saved));
        assert!(!self.job_running());
        done.get()
    }

    /// Open the file or project folder dropped on the window, as File > Open does.
    pub(super) fn open_dropped(&mut self, ctx: &egui::Context) {
        let Some(path) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) else { return };
        // One at a time: a question or a running job goes first.
        if self.rec.waits() || self.job_running() {
            return;
        }
        match if path.is_dir() { coppercraft_model::file::locate(&path) } else { Ok(path.clone()) } {
            Ok(file) => self.open_or_ask(file),
            Err(e) => self.messages.push(format!("could not open {}: {e}", path.display())),
        }
    }

    /// Menu commands handled here; false for anything else.
    pub(super) fn file_command(&mut self, command: &str) -> bool {
        match command {
            "app.open" => {
                let picked = crate::shell::dialog::FileDialog::new().add_filter("CopperCraft project", &["ccprj", "ccsch", "ccpcb"]).add_filter("Altium project or document", &["PrjPcb", "SchDoc", "PcbDoc"]).add_filter("KiCad project or board", &super::project_open::KICAD).add_filter("CopperCraft library", &["cclib"]).add_filter("Command script", &["json"]).add_filter("Gerber preview (fab zip, Gerber or drill file)", &super::gerber_doc::EXTENSIONS).pick_file();
                if let Some(path) = picked {
                    if super::gerber_doc::is_fab(&path) {
                        self.gv_open(path);
                        return true;
                    }
                    self.guard(After::Open(path));
                }
            }
            "app.open_project" => {
                if let Some(dir) = crate::shell::dialog::FileDialog::new().set_title("Open the folder of a project (the one holding its .ccprj)").pick_folder() {
                    match coppercraft_model::file::locate(&dir) {
                        Ok(file) => self.guard(After::Open(file)),
                        Err(e) => self.messages.push(format!("could not open {}: {e}", dir.display())),
                    }
                }
            }
            "app.import.altium_library" => {
                if self.session.path.is_none() {
                    // The parts go in the project's own library, beside its file.
                    let line = "Save the project first (File > Save Project As), then File > Import > Altium Library".to_string();
                    self.messages.push(line.clone());
                    self.notice_action(line);
                } else if let Some(files) = crate::shell::dialog::FileDialog::new().set_title("Altium libraries or designs to take parts from").add_filter("Altium library or design", &["SchLib", "PcbLib", "IntLib", "SchDoc", "PcbDoc", "PrjPcb"]).pick_files() {
                    self.import_altium(&files);
                }
            }
            "app.import.kicad_library" | "app.import.kicad_folders" => {
                let folders_mode = command.ends_with("folders");
                let (symbols, fps) = if folders_mode {
                    let sy = crate::shell::dialog::FileDialog::new().set_title("KiCad symbols folder (holds .kicad_sym files, e.g. SharedSupport/symbols)").pick_folder();
                    let fp = sy.as_ref().and_then(|_| crate::shell::dialog::FileDialog::new().set_title("KiCad footprints folder (holds .pretty folders, e.g. SharedSupport/footprints)").pick_folder());
                    (sy, fp.map(|f| vec![f]))
                } else {
                    let sy = crate::shell::dialog::FileDialog::new().set_title("KiCad symbol library (.kicad_sym)").add_filter("KiCad symbol library", &["kicad_sym"]).pick_file();
                    let fp = sy.as_ref().and_then(|_| crate::shell::dialog::FileDialog::new().set_title("KiCad footprint folders (.pretty), pick one or more").pick_folders());
                    (sy, fp)
                };
                if let (Some(symbols), Some(folders)) = (symbols, fps) {
                    self.import_kicad(&symbols, &folders);
                }
            }
            "app.save_as" | "app.save_project_as" => {
                let name = self.session.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| format!("{}.ccprj", self.session.project.name));
                if let Some(path) = crate::shell::dialog::FileDialog::new().set_title("Save the project as (its libraries and job files come along)").add_filter("CopperCraft project", &["ccprj"]).set_file_name(name).save_file() {
                    self.save_as(path);
                }
            }
            "project.save_kicad" => self.save_kicad_files(|_, _| {}),
            "project.convert" => self.convert_command(),
            "app.close" | "app.close_project" => self.guard(After::Close),
            "app.recent_projects.clear_recent_projects" => {
                self.home.clear_recent();
                self.messages.push("cleared the recent projects".into());
            }
            "edit.undo_history" => self.fm.history = !self.fm.history,
            "help.getting_started" => self.fm.guide = !self.fm.guide,
            c if is_recent_entry(c) => {
                let path = recent_entry_index(c).and_then(|i| self.home.recent().get(i).cloned());
                if let Some(path) = path {
                    self.guard(After::Open(path));
                }
            }
            c => return self.vc_command(c),
        }
        true
    }

    pub(super) fn save_as(&mut self, path: PathBuf) {
        if self.job_refuses("Save Project As") {
            return;
        }
        self.engine_job("project.save_as", json!({"path": path, "overwrite": confirmed(&path)}), |_, _| {});
    }

    /// Refresh menu data even when Home is the active tab.
    pub(super) fn sync_recent_menus(&mut self) {
        if self.fm.menu_built_from.as_deref() != Some(self.home.recent()) {
            let recent = self.home.recent().to_vec();
            set_recent(&mut self.ui.sch_menus, &recent);
            set_recent(&mut self.ui.pcb_menus, &recent);
            self.fm.menu_built_from = Some(recent);
            self.invalidate_native_menu();
        }
    }

    pub(super) fn file_menu_ui(&mut self, ctx: &egui::Context) {
        if self.fm.guide {
            self.getting_started(ctx);
        }
        self.help_window(ctx);
        if self.fm.history {
            self.undo_history(ctx);
        }
    }

    /// Every change that can be undone or redone; clicking one goes back (or forward) to just after it.
    fn undo_history(&mut self, ctx: &egui::Context) {
        let (undo, redo): (Vec<String>, Vec<String>) = {
            let (u, r) = self.session.history();
            (u.into_iter().map(String::from).collect(), r.into_iter().map(String::from).collect())
        };
        let mut close = false;
        let mut go: Option<(&str, usize)> = None;
        let undo_key = self.keys.shortcut_or("edit.undo", self.context(), "Ctrl+Z");
        let redo_key = self.keys.shortcut_or("edit.redo", self.context(), "Ctrl+Y");
        let shown = Popup { id: "undo_history", title: "Undo History", subtitle: "", size: Size::Medium }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.weak(format!("Click a step to go back to just after it. {undo_key} undoes one, {redo_key} redoes one."));
                ui.separator();
                egui::ScrollArea::vertical().max_height(ui.available_height()).auto_shrink([false, false]).show(ui, |ui| {
                    if ui.selectable_label(undo.is_empty(), "Opened").on_hover_text("Undo everything").clicked() && !undo.is_empty() {
                        go = Some(("edit.undo", undo.len()));
                    }
                    for (i, title) in undo.iter().enumerate() {
                        let current = i + 1 == undo.len();
                        let r = ui.selectable_label(current, format!("{}. {title}", i + 1));
                        if r.clicked() && !current {
                            go = Some(("edit.undo", undo.len() - 1 - i));
                        }
                    }
                    for (j, title) in redo.iter().enumerate() {
                        let text = egui::RichText::new(format!("{}. {title}", undo.len() + j + 1)).weak().italics();
                        if ui.selectable_label(false, text).on_hover_text("Undone; click to redo up to here").clicked() {
                            go = Some(("edit.redo", j + 1));
                        }
                    }
                });
            }
            Part::Buttons => {
                close = button(ui, "Close").clicked();
            }
            Part::Status => {}
        });
        self.fm.history = !shown.close && !close;
        if let Some((id, steps)) = go {
            self.engine(id, json!({"steps": steps}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::left_behind_note;
    use serde_json::json;

    #[test]
    fn save_as_says_what_stayed_in_the_old_folder() {
        assert_eq!(left_behind_note(&json!({"left_behind": [], "left_behind_count": 0})), None);
        assert_eq!(left_behind_note(&json!({"path": "x"})), None);
        let one = left_behind_note(&json!({"left_behind": ["notes/"], "left_behind_count": 1})).unwrap();
        assert!(one.starts_with("1 other item in the old folder was not copied") && one.contains(": notes/."), "{one}");
        let names: Vec<String> = (0..100).map(|n| format!("f{n}")).collect();
        let many = left_behind_note(&json!({"left_behind": names, "left_behind_count": 300})).unwrap();
        assert!(many.starts_with("300 other items") && many.contains("f7 and 292 more") && !many.contains("f8"), "{many}");
    }

    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }

    #[test]
    fn a_dropped_file_opens_and_waits_for_a_question() {
        let dir = std::env::temp_dir().join(format!("coppercraft-dropped-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let ctx = egui::Context::default();
        let new = |sheet: &str| {
            let mut s = crate::shell::Shell::new(&ctx, None);
            s.engine("sch.sheet.add", json!({"name": sheet})).unwrap();
            s
        };
        let finish = |shell: &mut crate::shell::Shell| {
            while shell.job_running() {
                ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        let mut saved = new("Dropped");
        saved.save_as(dir.join("one.ccprj"));
        finish(&mut saved);
        let drop = |shell: &mut crate::shell::Shell, path: &std::path::Path| {
            let dropped_files: Vec<egui::DroppedFileHandle> = vec![std::sync::Arc::new(Dropped(path.into()))];
            ctx.run_ui(egui::RawInput { dropped_files, ..Default::default() }, |ui| shell.open_dropped(ui.ctx())).textures_delta.clear();
        };
        // The project's folder will do as well as its file.
        for path in [dir.join("one.ccprj"), dir.clone()] {
            let mut shell = crate::shell::Shell::new(&ctx, None);
            drop(&mut shell, &path);
            finish(&mut shell);
            assert!(shell.session.project.sheets.iter().any(|s| s.name == "Dropped"), "{path:?}");
        }
        // Unsaved work is asked about first, and a second file does not change what was asked.
        let mut shell = new("Mine");
        drop(&mut shell, &dir.join("one.ccprj"));
        assert!(shell.rec.waits() && !shell.job_running());
        drop(&mut shell, &dir.join("two.ccprj"));
        assert!(shell.rec.waits() && !shell.job_running() && shell.session.project.sheets.iter().any(|s| s.name == "Mine"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The Save dialog asks "replace?" about a file, never about a folder a project sits in.
    #[test]
    fn a_picked_file_is_replaced_and_a_folder_with_a_project_is_not() {
        let dir = std::env::temp_dir().join(format!("coppercraft-confirmed-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let shell = |sheet: &str| {
            let mut s = crate::shell::Shell::new(&egui::Context::default(), None);
            s.engine("sch.sheet.add", json!({"name": sheet})).unwrap();
            s
        };
        let file = dir.join("a/one.ccprj");
        shell("Theirs").save_as(file.clone());
        assert!(dir.join("a/Theirs.ccsch").exists());
        let mut mine = shell("Mine");
        mine.save_as(dir.join("a"));
        assert!(dir.join("a/Theirs.ccsch").exists() && mine.session.path.is_none());
        mine.save_as(file);
        assert!(!dir.join("a/Theirs.ccsch").exists() && dir.join("a/Mine.ccsch").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
