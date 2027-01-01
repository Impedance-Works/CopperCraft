//! Opening and running an export from the export window: looking first, then writing.

use super::engine_run::waits_for_footprints;
use super::export_window::{Act, ExportWindow, Kind, State, listing};
use super::jobs::Worker;
use super::{Shell, dialog, export_anyway, outjob_doc, prefs};
use coppercraft_engine::Error;
use serde_json::{Value, json};
use std::path::Path;

const BUSY: &str = "Another task is still running. Wait for it to finish, then try again.";

impl Shell {
    pub(super) fn export_open(&mut self, kind: &'static Kind, params: Value) {
        let key = self.export_key(kind);
        let folder = key.as_deref().and_then(prefs::export_folder).or_else(|| match self.session.path.as_deref() {
            Some(path) if kind.folder.is_empty() => Some(prefs::output_dir(path)),
            path => outjob_doc::project_dir(path).map(|d| d.join(kind.folder)),
        });
        let project = self.project_file();
        self.export = Some(ExportWindow::open(kind, project, folder, params));
        self.export_look();
    }

    /// Open the export window for the Gerber X2 menu, into `folder`.
    pub(super) fn export_open_x2(&mut self, kind: &'static Kind, params: Value, folder: std::path::PathBuf) {
        let project = self.project_file();
        let mut win = ExportWindow::open(kind, project, Some(folder), params);
        win.x2 = true;
        self.export = Some(win);
        self.export_look();
    }

    pub(super) fn export_window(&mut self, ctx: &egui::Context) {
        let Some(mut win) = self.export.take() else { return };
        let act = win.show(ctx);
        self.export = Some(win);
        if let Some(act) = act {
            self.export_act(ctx, act);
        }
    }

    fn export_key(&self, kind: &Kind) -> Option<String> {
        self.session.path.as_ref().map(|p| format!("{} {}", kind.id, p.display()))
    }

    fn export_remember(&mut self, kind: &Kind, folder: &Path) {
        if self.export.as_ref().is_some_and(|w| w.x2) {
            return;
        }
        if let Some(key) = self.export_key(kind)
            && let Err(e) = prefs::set_export_folder(&key, folder)
        {
            self.messages.push(e);
        }
    }

    fn export_act(&mut self, ctx: &egui::Context, act: Act) {
        match act {
            Act::Close => {
                if self.export.as_ref().is_some_and(|w| w.folder.is_some() && matches!(&w.state, State::Looking)) {
                    self.job_drop();
                }
                self.export = None;
            }
            Act::ChangeFolder => {
                let Some((kind, title)) = self.export.as_ref().map(|w| (w.kind, folder_title(w.kind))) else { return };
                let Some(dir) = dialog::FileDialog::new().set_title(title).pick_folder() else { return };
                let Some(win) = self.export.as_mut() else { return };
                win.folder = Some(dir.clone());
                win.state = State::Looking;
                self.export_remember(kind, &dir);
                self.export_look();
            }
            Act::Export => self.export_start(false),
            Act::ExportAnyway => self.export_start(true),
            Act::Reveal => {
                if let Some(folder) = self.export.as_ref().and_then(|w| w.folder.as_deref()) {
                    outjob_doc::reveal(folder);
                }
            }
            Act::CopyMessage => {
                if let Some(State::Failed(msg)) = self.export.as_ref().map(|w| &w.state) {
                    ctx.copy_text(msg.clone());
                }
            }
            Act::TryAgain => self.export_look(),
        }
    }

    fn export_look(&mut self) {
        let Some(win) = self.export.as_ref() else { return };
        let folder = win.folder.clone();
        let (kind, base) = (win.kind, win.params.clone());
        let Some(folder) = folder else {
            if let Some(win) = self.export.as_mut() {
                win.state = State::Looking;
            }
            return;
        };
        if self.export_busy() {
            return;
        }
        let Some(run) = self.export.as_mut().map(|w| {
            w.run += 1;
            w.state = State::Looking;
            w.run
        }) else {
            return;
        };
        let mut params = base;
        params[kind.param] = json!(folder.clone());
        params["preview"] = json!(true);
        self.export_job(kind, params, false, move |shell, got| shell.export_looked(kind, run, &folder, got));
    }

    fn export_looked(&mut self, kind: &'static Kind, run: u64, folder: &Path, got: Result<Result<Value, Error>, String>) {
        let Some(win) = self.export.as_ref() else { return };
        if win.run != run || win.folder.as_deref() != Some(folder) {
            return;
        }
        let state = match got {
            Ok(Ok(v)) => State::Ready(listing(&v)),
            Ok(Err(e)) if waits_for_footprints(&e) => {
                self.export = None;
                let title = self.session.command(kind.command).map(|c| c.title).unwrap_or(kind.command);
                self.need_for_files(title);
                return;
            }
            Ok(Err(e)) => failed(&e),
            Err(why) => State::Failed(why),
        };
        if let Some(win) = self.export.as_mut() {
            win.state = state;
        }
    }

    fn export_start(&mut self, anyway: bool) {
        let Some(win) = self.export.as_ref() else { return };
        let Some(folder) = win.folder.clone() else { return };
        let (kind, base) = (win.kind, win.params.clone());
        if self.export_busy() {
            return;
        }
        let since = self.jobs.ctx().input(|i| i.time);
        let Some(run) = self.export.as_mut().map(|w| {
            w.run += 1;
            w.state = State::Running { since };
            w.run
        }) else {
            return;
        };
        let mut params = base;
        params[kind.param] = json!(folder.clone());
        if anyway {
            params["export_anyway"] = json!(true);
        }
        let before = (self.session.project_generation(), self.session.project_replacement());
        self.export_job(kind, params, true, move |shell, got| shell.export_exported(kind, run, &folder, before, got));
    }

    fn export_busy(&mut self) -> bool {
        if !self.job_running() {
            return false;
        }
        if let Some(win) = self.export.as_mut() {
            win.run += 1;
            win.state = State::Failed(BUSY.into());
        }
        true
    }

    fn export_job(&mut self, kind: &'static Kind, params: Value, writes: bool, then: impl FnOnce(&mut Shell, Result<Result<Value, Error>, String>) + 'static) {
        if writes {
            // As engine_job does: the copy may write them while undo takes them out here.
            self.session.keep_ids();
        }
        let mut copy = self.session.clone();
        let command = kind.command;
        let work = move |worker: &Worker<Result<Value, Error>>| worker.watch(|| copy.run(command, params));
        self.run_job_writing(kind.title, writes, work, then);
    }

    fn export_exported(&mut self, kind: &'static Kind, run: u64, folder: &Path, before: (u64, u64), got: Result<Result<Value, Error>, String>) {
        let result = match got {
            Ok(result) => result,
            Err(why) => Err(Error::Refused(why)),
        };
        let outcome = match &result {
            Ok(v) => Ok(listing(v)),
            Err(e) => Err(failed(e)),
        };
        let x2 = self.export.as_ref().is_some_and(|w| w.x2);
        let written = match &outcome {
            Ok(list) if x2 && !list.warnings.iter().any(|w| super::msgs::short_warning(w).is_some()) => Some((list.files.len(), list.warnings.len())),
            _ => None,
        };
        // Stopped is a question in the window, not a failure to report.
        if !matches!(outcome, Err(State::Stopped { .. })) {
            self.engine_done(kind.command, before, result);
        }
        let mut remember = false;
        if let Some(win) = self.export.as_mut()
            && win.run == run
            && win.folder.as_deref() == Some(folder)
        {
            match outcome {
                Ok(list) => {
                    win.state = State::Done(list);
                    remember = true;
                }
                Err(state) => win.state = state,
            }
        }
        if remember {
            self.export_remember(kind, folder);
        }
        if let Some((n, warnings)) = written {
            let mut line = format!("Exported {} file{} to {}", n, if n == 1 { "" } else { "s" }, folder.display());
            if warnings > 0 {
                line.push_str(&format!(", {warnings} warning{}: see Messages", if warnings == 1 { "" } else { "s" }));
            }
            self.notice_action(line);
        }
    }
}

/// What the window shows for an export that was refused: the question, if it can be written all the same.
fn failed(e: &Error) -> State {
    let said = e.to_string();
    if export_anyway::asks(e) {
        let why = coppercraft_engine::commands::export_problems(&said).into_iter().map(str::to_string).collect();
        return State::Stopped { listing: None, why };
    }
    State::Failed(said)
}

fn folder_title(kind: &Kind) -> &'static str {
    match kind.id {
        "kicad" => "Folder for the KiCad project",
        "gerber" => "Folder for Gerber and drill files",
        "drill" => "Folder for the drill files",
        "pnp" => "Folder for the pick and place file",
        "netlist" => "Folder for the netlist",
        "ipc2581" => "Folder for the IPC-2581 file",
        "step" => "Folder for the STEP file",
        _ => "Folder for the files",
    }
}

#[cfg(test)]
mod tests {
    use super::super::export_window::{Act, ExportWindow, KINDS, State};
    use super::*;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the command never finished");
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                shell.jobs_frame(ui.ctx());
                shell.export_window(ui.ctx());
            }).textures_delta.clear();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn board(ctx: &egui::Context) -> Shell {
        let mut shell = Shell::new(ctx, None);
        shell.session.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        shell
    }

    fn open(shell: &mut Shell, kind: &'static Kind, folder: PathBuf, params: Value) {
        shell.export = Some(ExportWindow::open(kind, "p".to_string(), Some(folder), params));
        shell.export_look();
    }

    fn window_texts(ctx: &egui::Context, shell: &mut Shell) -> Vec<String> {
        let screen = || egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
        let mut texts = vec![];
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen()), ..Default::default() }, |ui| shell.export_window(ui.ctx()));
            out.textures_delta.clear();
            texts = out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some(t.galley.text().to_string()) } else { None }).collect();
        }
        texts
    }

    fn kicad_originals(root: &Path) -> PathBuf {
        let kicad = root.join("kicad");
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "5mm"], "text": "Rev 1"})).unwrap();
        s.run("export.kicad", json!({"dir": &kicad, "name": "Demo"})).unwrap();
        kicad.join("Demo.kicad_pro")
    }

    #[test]
    fn opening_another_project_closes_the_export_window() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.export = Some(ExportWindow::open(&KINDS[0], "p".to_string(), None, json!({"board": 0})));
        shell.replace_project_session(coppercraft_engine::session());
        assert!(shell.export.is_none());
    }

    fn files_in(dir: &Path) -> Vec<String> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(base, &path, out);
                } else if let Ok(rel) = path.strip_prefix(base) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut out = Vec::new();
        if dir.is_dir() {
            walk(dir, dir, &mut out);
        }
        out.sort();
        out
    }

    #[test]
    fn opening_a_kicad_export_looks_and_writes_nothing() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let dir = std::env::temp_dir().join(format!("cc-export-run-kicad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let said = shell.messages.len();
        open(&mut shell, &KINDS[0], dir.clone(), json!({}));
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the window is open");
        assert!(matches!(&win.state, State::Ready(_)), "the preview ended ready");
        assert!(!dir.exists(), "the preview made the folder");
        assert_eq!(shell.messages.len(), said, "the preview said nothing in Messages");
    }

    #[test]
    fn export_writes_exactly_the_listed_files() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let dir = std::env::temp_dir().join(format!("cc-export-run-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        open(&mut shell, &KINDS[0], dir.clone(), json!({}));
        finish(&ctx, &mut shell);
        let mut listed: Vec<String> = match &shell.export.as_ref().expect("the window is open").state {
            State::Ready(l) => l.files.iter().map(|f| f.name.replace('\\', "/")).collect(),
            _ => panic!("the preview did not end ready"),
        };
        listed.sort();
        shell.export_start(false);
        finish(&ctx, &mut shell);
        assert!(matches!(&shell.export.as_ref().expect("the window is open").state, State::Done(_)), "the export finished");
        assert_eq!(files_in(&dir), listed, "the files are those the listing named");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_output_kind_opens_lists_writes_and_finishes() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let root = std::env::temp_dir().join(format!("cc-export-run-kinds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = root.join("p.ccprj");
        shell.session.run("project.save", json!({"path": project})).unwrap();
        let out = prefs::output_dir(&project);
        for kind in KINDS.iter().filter(|k| !matches!(k.id, "kicad" | "gerber")) {
            let _ = std::fs::remove_dir_all(&out);
            shell.export_open(kind, json!({"board": 0}));
            finish(&ctx, &mut shell);
            let win = shell.export.as_ref().expect("the window is open");
            let mut listed: Vec<String> = match &win.state {
                State::Ready(l) => l.files.iter().map(|f| f.name.replace('\\', "/")).collect(),
                _ => panic!("{}: the preview did not end ready", kind.id),
            };
            assert!(!listed.is_empty(), "{}: the preview listed files", kind.id);
            assert!(!out.exists(), "{}: the preview wrote nothing", kind.id);
            listed.sort();
            shell.export_start(false);
            finish(&ctx, &mut shell);
            assert!(matches!(&shell.export.as_ref().expect("the window is open").state, State::Done(_)), "{}: the export finished", kind.id);
            assert_eq!(files_in(&out), listed, "{}: the files are those the listing named", kind.id);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stopped_board_writes_nothing_until_export_anyway() {
        const HELD: &str = "L.PcbDoc: 1 pad with a square hole (J1.1)";
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.session.project.boards[0].not_held = vec![HELD.into()];
        let dir = std::env::temp_dir().join(format!("cc-export-run-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let said = shell.messages.len();
        open(&mut shell, &KINDS[1], dir.clone(), json!({"board": 0}));
        finish(&ctx, &mut shell);
        let state = &shell.export.as_ref().expect("the window is open").state;
        assert!(matches!(state, State::Stopped { listing: None, why } if why == &vec![HELD.to_string()]), "the preview stopped with the reason");
        assert!(!dir.exists() && shell.messages.len() == said, "nothing was written or said");
        shell.export_act(&ctx, Act::Export);
        finish(&ctx, &mut shell);
        assert!(!dir.exists(), "Export alone wrote the wrong board");
        assert!(matches!(&shell.export.as_ref().expect("the window is open").state, State::Stopped { .. }) && shell.stopped.is_none(), "one window asks");
        shell.export_act(&ctx, Act::ExportAnyway);
        finish(&ctx, &mut shell);
        assert!(matches!(&shell.export.as_ref().expect("the window is open").state, State::Done(_)), "Export Anyway finished");
        assert!(!files_in(&dir).is_empty(), "Export Anyway wrote the files");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_is_a_file_fails_and_keeps_the_window_open() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let path = std::env::temp_dir().join(format!("cc-export-run-file-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, "not a folder").unwrap();
        open(&mut shell, &KINDS[0], path.clone(), json!({}));
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the window stays open");
        assert!(matches!(&win.state, State::Failed(_)), "the preview failed");
        assert_eq!(win.folder.as_deref(), Some(path.as_path()));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn closing_ready_leaves_no_window_and_no_files() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let dir = std::env::temp_dir().join(format!("cc-export-run-close-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        open(&mut shell, &KINDS[0], dir.clone(), json!({}));
        finish(&ctx, &mut shell);
        assert!(matches!(&shell.export.as_ref().expect("the window is open").state, State::Ready(_)));
        shell.export_act(&ctx, Act::Close);
        assert!(shell.export.is_none(), "the window is closed");
        assert!(!dir.exists(), "closing wrote the files");
    }

    #[test]
    fn kicad_export_preview_shows_copy_and_overwrite_destinations_without_writing_or_answering_save() {
        let root = std::env::temp_dir().join(format!("cc-export-run-kicad-original-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pro = kicad_originals(&root);
        assert!(pro.is_file(), "the synthetic KiCad project has a project file");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.run("project.import_kicad", json!({"path": pro.to_string_lossy().into_owned()})).unwrap();
        shell.session.altium_originals = Some(root.join("store"));
        assert!(shell.session.came_from_kicad(), "the imported project has KiCad originals");
        let kicad = root.join("kicad");
        let snapshot = |dir: &Path| -> std::collections::BTreeMap<String, Vec<u8>> {
            files_in(dir).into_iter().map(|name| { let bytes = std::fs::read(dir.join(&name)).unwrap(); (name, bytes) }).collect()
        };
        let before = snapshot(&kicad);

        let copy = root.join("copy");
        open(&mut shell, &KINDS[0], copy.clone(), json!({}));
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the export window opens");
        match &win.state {
            State::Ready(l) => {
                assert_eq!(l.dir, copy, "the preview names the copy folder");
                assert!(!l.files.is_empty(), "the copy lists the files it would write");
                assert!(l.files.iter().all(|f| !f.replaces), "nothing is replaced in a new folder: {:?}", l.files.iter().map(|f| &f.name).collect::<Vec<_>>());
            }
            _ => panic!("the copy preview did not end ready"),
        }
        assert!(!copy.exists(), "the copy preview wrote nothing");
        let texts = window_texts(&ctx, &mut shell);
        assert!(texts.iter().any(|t| t == "Will be written"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Export"), "a new folder is a copy: {texts:?}");
        assert!(!texts.iter().any(|t| t == "Overwrite and Export"), "{texts:?}");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the copy preview records no Save answer");

        open(&mut shell, &KINDS[0], kicad.clone(), json!({}));
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the export window opens");
        match &win.state {
            State::Ready(l) => {
                assert_eq!(l.dir, kicad, "the preview names the KiCad files' folder");
                assert!(l.files.iter().any(|f| f.replaces), "the existing KiCad files are listed as overwritten: {:?}", l.files.iter().map(|f| (&f.name, f.replaces)).collect::<Vec<_>>());
            }
            _ => panic!("the overwrite preview did not end ready"),
        }
        assert_eq!(snapshot(&kicad), before, "the overwrite preview leaves the KiCad files alone");
        let texts = window_texts(&ctx, &mut shell);
        assert!(texts.iter().any(|t| t == "Will be written"), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("overwritten")), "overwriting is stated: {texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("Overwrites file")), "the row says it overwrites: {texts:?}");
        assert!(texts.iter().any(|t| t == "Overwrite and Export"), "the button says it overwrites: {texts:?}");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the overwrite preview records no Save answer");

        shell.dispatch("app.save");
        assert!(shell.ask_save.open, "the next Save still asks");
        assert_eq!(snapshot(&kicad), before, "opening the Save question writes nothing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_older_result_does_not_change_a_window_whose_folder_changed() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let a = std::env::temp_dir().join(format!("cc-export-run-a-{}", std::process::id()));
        let b = std::env::temp_dir().join(format!("cc-export-run-b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
        shell.jobs.wait_not_at_all();
        open(&mut shell, &KINDS[0], a.clone(), json!({}));
        assert!(shell.job_running(), "the preview is running");
        if let Some(win) = shell.export.as_mut() {
            win.folder = Some(b.clone());
        }
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the window stays open");
        assert_eq!(win.folder.as_deref(), Some(b.as_path()));
        assert!(matches!(&win.state, State::Looking), "the older result changed the window");
        assert!(!a.exists() && !b.exists());
    }

    #[test]
    fn gerber_x2_files_menu_writes_only_gerbers_and_drill_into_the_output_folder() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let root = std::env::temp_dir().join(format!("cc-export-run-gerber-x2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = root.join("p.ccprj");
        shell.session.run("project.save", json!({"path": project})).unwrap();
        let out = prefs::output_dir(&project);
        shell.dispatch("app.fabrication_outputs.gerber_x2_files");
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the export window opens");
        assert_eq!(win.kind.command, "export.gerbers");
        assert_eq!(win.folder.as_deref(), Some(out.as_path()));
        let mut listed: Vec<String> = match &win.state {
            State::Ready(l) => l.files.iter().map(|f| f.name.replace('\\', "/")).collect(),
            _ => panic!("the preview did not end ready"),
        };
        assert!(listed.iter().any(|n| n.ends_with(".gbr")), "{listed:?}");
        assert!(listed.iter().any(|n| n.ends_with(".drl")), "{listed:?}");
        assert!(listed.iter().all(|n| n.ends_with(".gbr") || n.ends_with(".drl") || n.ends_with(".gbrjob")), "only Gerbers and drill: {listed:?}");
        assert!(!out.exists(), "the preview wrote nothing");
        listed.sort();
        shell.export_start(false);
        finish(&ctx, &mut shell);
        assert!(matches!(&shell.export.as_ref().expect("the window stays open").state, State::Done(_)));
        assert_eq!(files_in(&out), listed, "the files are the Gerbers and drill the preview listed");
        assert!(shell.notice.contains(&out.display().to_string()) && shell.notice.contains(&format!("{} files", listed.len())), "the status bar names the folder and count: {}", shell.notice);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gerber_x2_files_keeps_the_short_circuit_warning() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        for (name, net) in [("1", "A"), ("2", "B")] {
            shell.session.run("pcb.place.pad", json!({"board": 0, "at": ["20mm", "15mm"], "size": ["1mm", "1mm"], "shape": "round", "name": name, "net": net})).unwrap();
        }
        let root = std::env::temp_dir().join(format!("cc-export-run-gerber-x2-short-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = root.join("p.ccprj");
        shell.session.run("project.save", json!({"path": project})).unwrap();
        shell.dispatch("app.fabrication_outputs.gerber_x2_files");
        finish(&ctx, &mut shell);
        shell.export_start(false);
        finish(&ctx, &mut shell);
        assert!(matches!(&shell.export.as_ref().expect("the window stays open").state, State::Done(_)));
        assert!(shell.notice.contains("1 short circuit"), "the short circuit warning stays in the status bar: {}", shell.notice);
        assert!(shell.notice.contains("see Messages"), "{}", shell.notice);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gerber_x2_files_leaves_the_file_export_folder_remembered() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let root = std::env::temp_dir().join(format!("cc-export-run-gerber-x2-remembers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = root.join("p.ccprj");
        shell.session.run("project.save", json!({"path": project})).unwrap();
        let key = format!("gerber {}", shell.session.path.as_ref().expect("the project is saved").display());
        let chosen = root.join("chosen");
        prefs::set_export_folder(&key, &chosen).unwrap();
        shell.dispatch("app.export.gerber_files");
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the export window opens");
        assert_eq!(win.folder.as_deref(), Some(chosen.as_path()));
        shell.export_act(&ctx, Act::Close);
        shell.dispatch("app.fabrication_outputs.gerber_x2_files");
        finish(&ctx, &mut shell);
        let out = prefs::output_dir(&project);
        let win = shell.export.as_ref().expect("the export window opens");
        assert_eq!(win.folder.as_deref(), Some(out.as_path()), "Gerber X2 Files still starts in Project Outputs");
        shell.export_start(false);
        finish(&ctx, &mut shell);
        assert!(matches!(&shell.export.as_ref().expect("the window stays open").state, State::Done(_)));
        assert_eq!(prefs::export_folder(&key).as_deref(), Some(chosen.as_path()), "Gerber X2 Files did not change the folder File > Export remembers");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_other_export_lines_are_unchanged() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let root = std::env::temp_dir().join(format!("cc-export-run-other-outputs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = root.join("p.ccprj");
        shell.session.run("project.save", json!({"path": project})).unwrap();
        let out = prefs::output_dir(&project);
        shell.dispatch("app.fabrication_outputs.gerber_files");
        finish(&ctx, &mut shell);
        assert!(shell.export.is_none(), "Gerber Files still runs the whole default job without the window");
        let files = files_in(&out);
        assert!(files.iter().any(|f| f.ends_with(".zip")), "the default job still writes its fab zip: {files:?}");
        assert!(files.iter().any(|f| f.ends_with(".pdf") || f.ends_with(".csv") || f.ends_with(".xlsx")), "the default job still writes its other files: {files:?}");
        shell.dispatch("app.export.gerber_files");
        finish(&ctx, &mut shell);
        let win = shell.export.as_ref().expect("the export window opens for File > Export");
        assert_eq!(win.kind.id, "gerber");
        let gerbers = root.join("gerbers");
        assert_eq!(win.folder.as_deref(), Some(gerbers.as_path()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
