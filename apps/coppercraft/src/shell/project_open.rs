//! Opening a project, or importing an Altium or KiCad one, without freezing the window: the files are read
//! into a new session as a background task (shell/jobs.rs), whose popup says "Opening <name>". The
//! project on screen stays as it is until the new one is ready, and Cancel keeps it.

use super::Shell;
use coppercraft_engine::Session;
use serde_json::{Value, json};
use std::path::Path;

/// The session a file was read into and what the command that read it said.
pub(super) type Read = Result<(Session, Value), String>;

/// The files a KiCad project is opened by.
pub(super) const KICAD: [&str; 3] = ["kicad_pro", "kicad_pcb", "kicad_sch"];

/// The command that imports this file and its title, for the files of other tools.
fn importer(path: &Path) -> Option<(&'static str, &'static str)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match &*ext {
        "prjpcb" | "schdoc" | "pcbdoc" => Some(("project.import_altium", "Import Altium Project")),
        e if KICAD.contains(&e) => Some(("project.import_kicad", "Import KiCad Project")),
        _ => None,
    }
}

/// Whether `path` is a command script.
fn is_script(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json")
}

/// Read a project, a lone document, a design of another tool or a command script into a new session.
pub(super) fn read(path: &Path) -> Read {
    let mut s = coppercraft_engine::session();
    // Its copies of Altium files are unpacked, or made, here and not while the window waits.
    s.altium_originals = super::originals();
    if is_script(path) {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let script: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        s.run_script(&script).map_err(|e| e.to_string())?;
        s.reset_history();
        return Ok((s, Value::Null));
    }
    // File > Save Project As keeps an import.
    let command = importer(path).map_or("project.open", |(command, _)| command);
    let said = s.run(command, json!({"path": path})).map_err(|e| e.to_string())?;
    Ok((s, said))
}

impl Shell {
    /// Open, saying a failure on the Home page too.
    pub(super) fn open_reporting(&mut self, path: &Path) {
        // A library or a fab preview opens beside the project.
        if super::gerber_doc::is_fab(path) || path.extension().is_some_and(|e| e == coppercraft_parts::cclib::EXT) {
            self.open(path);
        } else {
            self.project_open_start(path, false);
        }
    }

    /// Home > Import Altium Project, once nothing unsaved would be lost.
    pub(super) fn home_import_now(&mut self, path: &Path) {
        self.project_open_start(path, true);
    }

    fn project_open_start(&mut self, path: &Path, import: bool) {
        let (from, path, edits) = (path.to_path_buf(), path.to_path_buf(), self.session.edits);
        let title = title(&path);
        let work = move |w: &super::jobs::Worker<Read>| {
            w.step("Reading the files");
            w.watch(|| read(&from))
        };
        self.run_job(&title, true, work, move |shell, got| shell.project_open_ready(&path, import, edits, got.and_then(|read| read)));
    }

    /// The project has been read; `edits` is the edit count of the one on screen when that began.
    fn project_open_ready(&mut self, path: &Path, import: bool, edits: u64, read: Read) {
        // An agent on the control channel can still edit the project on screen: keep its work.
        let changed = read.is_ok() && self.session.dirty && self.session.edits != edits;
        let read = if changed { Err("the open project was changed meanwhile; save it, then open this one again".into()) } else { read };
        self.project_open_done(path, import, read);
    }

    fn project_open_done(&mut self, path: &Path, import: bool, read: Read) {
        self.project_show(path, import, read);
        self.home.resuming = false;
    }

    fn project_show(&mut self, path: &Path, import: bool, read: Read) {
        if !import {
            self.project_read(path, read);
            if self.home.active {
                self.home.error = self.messages.last().filter(|m| m.starts_with("could not open")).cloned();
            }
            return;
        }
        match read {
            Ok((s, said)) => {
                self.np_use(s, format!("imported {} (File > Save Project As to keep it)", path.display()));
                self.remember_convert_source(path);
                self.transfer_warnings("Imported", importer(path).map_or("Import Altium Project", |(_, title)| title), &said);
            }
            Err(e) => self.home.error = Some(format!("Could not import {}: {e}", path.display())),
        }
    }

    /// Remember the folder Convert starts from: a script names none, so use the folder it imported.
    fn remember_convert_source(&mut self, path: &Path) {
        if super::convert::from_session(&self.session).is_none() {
            return;
        }
        self.convert.source = Some(if is_script(path) {
            super::convert::source_folder(&self.session).unwrap_or_else(|| super::convert::folder_of(path))
        } else {
            super::convert::folder_of(path)
        });
    }

    /// Show the project read from `path`, or say why it could not be read.
    pub(super) fn project_read(&mut self, path: &Path, read: Read) {
        self.reloaded(path, read.is_ok());
        match read {
            Ok((s, opened)) => {
                self.replace_project_session(s);
                self.remember_convert_source(path);
                // The document name, as the tab shows it: the .ccprj file, or the project a script builds.
                let name = self.session.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.session.project.name.clone());
                // A script that leaves parts open in the part editor names them too.
                let parts: Vec<&str> = self.session.editing.iter().map(|p| p.id.as_str()).collect();
                self.messages.push(if parts.is_empty() { format!("opened {name}") } else { format!("opened {name} with {} in the part editor", parts.join(", ")) });
                self.pn_opened();
                self.offer_recovery(Some(path));
                // A folder opens its .ccprj; Recent lists the file.
                self.home_opened(&coppercraft_model::file::locate(path).unwrap_or_else(|_| path.to_path_buf()));
                // project.open answers with `recovery`; an import does not.
                let (done, source) = if opened.get("recovery").is_some() { ("Opened", "Open Project") } else { ("Imported", importer(path).map_or("Open Project", |(_, title)| title)) };
                self.transfer_warnings(done, source, &opened);
            }
            Err(e) => {
                self.messages.push(format!("could not open {}: {e}", path.display()));
                if self.docs.is_empty() && !self.home.active {
                    self.new_project();
                }
                // Opening another tool's design is an import.
                if let Some((_, title)) = importer(path) {
                    self.transfer_failed(title, &e);
                }
            }
        }
    }
}

/// "Opening <name>", or "Importing <name>" for the design of another tool.
fn title(path: &Path) -> String {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    format!("{} {name}", if importer(path).is_some() { "Importing" } else { "Opening" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A script that builds a project called `name`, in a folder of its own.
    fn script(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-project-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.json"));
        std::fs::write(&path, json!([{"command": "project.new", "params": crate::shell::prefs::new_project(name)}, {"command": "sch.sheet.add", "params": {"name": "Main"}}]).to_string()).unwrap();
        path
    }

    /// A KiCad 10 project called `name` in `dir`, with board text so an import has a KiCad origin.
    fn kicad_project(dir: &Path, name: &str) -> PathBuf {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "5mm"], "text": "Rev 1"})).unwrap();
        s.run("export.kicad", json!({"dir": dir, "name": name})).unwrap();
        for (end, version) in [("kicad_pcb", "20260206"), ("kicad_sch", "20260306")] {
            let file = dir.join(format!("{name}.{end}"));
            if let Ok(text) = std::fs::read_to_string(&file) {
                let at = text.find("(version ").expect("a version") + 9;
                std::fs::write(&file, format!("{}{version}{}", &text[..at], &text[at + 8..])).unwrap();
            }
        }
        dir.join(format!("{name}.kicad_pro"))
    }

    /// Draw frames until nothing is being opened.
    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the project never opened");
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Opening `name`, held until the test lets it go on.
    fn held(shell: &mut Shell, name: &str) -> std::sync::mpsc::Sender<()> {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let (path, edits) = (script(name), shell.session.edits);
        let from = path.clone();
        let work = move |_: &super::super::jobs::Worker<Read>| {
            let _ = gate.recv();
            read(&from)
        };
        assert!(shell.start_job(&title(&path), true, work, move |shell, got| shell.project_open_ready(&path, false, edits, got.and_then(|read| read))));
        go
    }

    #[test]
    fn a_project_opens_in_the_background_and_the_old_one_stays_until_it_is_read() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let before = shell.session.project.name.clone();
        let go = held(&mut shell, "Later");
        assert_eq!(shell.session.project.name, before);
        let sheets = shell.session.project.sheets.len();
        shell.dispatch("app.new.schematic");
        assert_eq!(shell.session.project.sheets.len(), sheets, "a shortcut cannot change the project that is going away");
        go.send(()).unwrap();
        finish(&ctx, &mut shell);
        assert_eq!(shell.session.project.name, "Later");
    }

    #[test]
    fn work_done_while_a_project_opens_is_not_lost() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let before = shell.session.project.name.clone();
        let go = held(&mut shell, "Other");
        shell.session.run("sch.sheet.add", json!({"name": "FromAnAgent"})).unwrap();
        go.send(()).unwrap();
        finish(&ctx, &mut shell);
        assert_eq!(shell.session.project.name, before);
        assert!(shell.session.project.sheets.iter().any(|s| s.name == "FromAnAgent"));
        assert!(shell.messages.last().is_some_and(|m| m.contains("changed meanwhile")));
    }

    #[test]
    fn a_kicad_board_is_imported_and_says_what_is_not_read() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-project-open-kicad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Thing.kicad_pcb");
        assert_eq!(title(&path), "Importing Thing.kicad_pcb");
        std::fs::write(&path, r#"(kicad_pcb (version 20260206) (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "e")))"#).unwrap();
        shell.open_reporting(&path);
        finish(&ctx, &mut shell);
        assert_eq!((shell.session.project.name.as_str(), shell.session.project.boards.len()), ("Thing", 1));
        assert!(shell.messages.last().is_some_and(|m| m.starts_with("Imported with")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_script_importing_kicad_in_another_folder_uses_that_folder_to_convert() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let root = std::env::temp_dir().join(format!("cc-project-open-script-kicad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let kicad = root.join("kicad");
        let scripts = root.join("scripts");
        std::fs::create_dir_all(&kicad).unwrap();
        std::fs::create_dir_all(&scripts).unwrap();
        assert_ne!(kicad, scripts, "the KiCad project is in its own folder");
        let pro = kicad_project(&kicad, "Thing");
        assert!(pro.is_file(), "the fixture has a .kicad_pro");
        let script = scripts.join("import.json");
        std::fs::write(&script, json!([{"command": "project.import_kicad", "params": {"path": pro.to_string_lossy().into_owned()}}]).to_string()).unwrap();
        shell.open_reporting(&script);
        finish(&ctx, &mut shell);
        assert_eq!((shell.session.project.name.as_str(), shell.session.project.boards.len()), ("Thing", 1), "the script imported: {:?}", shell.messages.last());
        assert!(shell.session.came_from_kicad(), "the imported board has KiCad origins");
        let source = shell.convert.source.as_deref().expect("Convert remembers the imported folder");
        assert_eq!(source.canonicalize().unwrap(), kicad.canonicalize().unwrap());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_file_that_is_not_there_is_refused_and_the_project_stays() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        let before = shell.session.project.name.clone();
        shell.open_reporting(Path::new("/nowhere/none.ccprj"));
        assert_eq!(shell.session.project.name, before);
        assert!(shell.messages.last().is_some_and(|m| m.starts_with("could not open")));
    }
}
