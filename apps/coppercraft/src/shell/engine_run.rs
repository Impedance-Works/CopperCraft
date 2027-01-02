//! Running an engine command from the window and reporting how it went. [`Shell::engine`] runs it
//! here and now; [`Shell::engine_job`] runs one that can be slow off the window's thread, under
//! the standard progress popup (jobs.rs). What follows a command is the same for both.

use super::jobs::Worker;
use super::{Shell, export_anyway, file_menu, msgs, short};
use coppercraft_engine::{Effect, Error, Session};
use serde_json::Value;

type Outcome = Result<Value, Error>;

/// Commands that can take more than about 0.2 s on a large board: the window never waits for these.
const SLOW: &[&str] = &[
    "design.check", "export.altium", "export.gerbers", "export.ipc2581", "export.kicad", "export.pdf.assembly", "export.pdf.bom", "export.pdf.fab_drawing", "export.pdf.schematic", "export.step",
    "outjob.run", "pcb.designators.tidy", "pcb.drc", "pcb.drc.report", "pcb.pour.add", "pcb.pour.repour", "pcb.silk.tidy", "pcb.teardrops", "pcb.tools.polygon_pours.repour_modified", "pcb.update_from_schematic", "pcb.via_shield", "pcb.via_stitch", "project.add_existing_to_project", "project.altium_changes", "project.reload_altium", "project.save", "project.save_as", "project.save_copy", "sch.erc", "sch.update_from_pcb", "vcs.commit", "vcs.pull", "vcs.push", "vcs.release",
];

/// The session as it was when a job took its copy.
#[derive(PartialEq)]
struct Seen {
    edits: u64,
    generation: u64,
    replacement: u64,
    dirty: bool,
    path: Option<std::path::PathBuf>,
}

impl Seen {
    fn of(s: &Session) -> Seen {
        Seen { edits: s.edits, generation: s.project_generation(), replacement: s.project_replacement(), dirty: s.dirty, path: s.path.clone() }
    }
}

/// Whether the window must not wait for command `id`.
pub(super) fn slow(id: &str) -> bool {
    SLOW.contains(&id)
}

/// Whether `e` is the refusal that waits for parts without a footprint.
pub(super) fn waits_for_footprints(e: &Error) -> bool {
    e.to_string().contains(coppercraft_engine::commands::needs::WAIT)
}

impl Shell {
    /// Run an engine command and report the outcome in Messages. The window stands still until it
    /// is done, so a command that can take longer than a blink goes through [`Shell::engine_job`].
    pub(super) fn engine(&mut self, id: &str, params: Value) -> Option<Value> {
        debug_assert!(!SLOW.contains(&id), "{id} can take seconds: run it with engine_job or engine_start");
        let before = (self.session.project_generation(), self.session.project_replacement());
        let result = self.session.run(id, params);
        self.engine_done(id, before, result)
    }

    /// [`Shell::engine`] for a command that can take long: it runs on a copy of the session, off
    /// the window's thread, and the copy takes the session's place when it is done, so until then
    /// (and after an error, a panic or Cancel) the design is as it was. `then` gets the result
    /// once Messages has it. A quick command is over before this returns, like `engine`.
    ///
    /// Cancel is offered unless the command writes files or opens another project.
    pub(super) fn engine_job(&mut self, id: &str, params: Value, then: impl FnOnce(&mut Shell, Option<Value>) + 'static) {
        self.engine_job_known(id, params, vec![], then);
    }

    /// [`Shell::engine_job`] once the person has seen what is wrong and wants it all the same: the
    /// warnings in `known` are not said again.
    pub(super) fn engine_job_known(&mut self, id: &str, params: Value, known: Vec<String>, then: impl FnOnce(&mut Shell, Option<Value>) + 'static) {
        let Some(command) = self.session.command(id) else {
            let result = self.engine(id, params);
            return then(self, result);
        };
        let writes = matches!(command.effect(), Effect::Files | Effect::Replaces);
        if writes {
            // The copy may save them while undo takes them out here.
            self.session.keep_ids();
        }
        let (seen, mut copy) = (Seen::of(&self.session), self.session.clone());
        // Later frames have a source and document of their own; this result goes under today's.
        let (source, doc) = (self.messages.source.clone(), self.messages.doc.clone());
        let asked = params.clone();
        let work = move |worker: &Worker<(Session, Outcome)>| {
            let result = worker.watch(|| copy.run(command.id, params));
            (copy, result)
        };
        let done = move |shell: &mut Shell, got: Result<(Session, Outcome), String>| {
            let now = (std::mem::replace(&mut shell.messages.source, source), std::mem::replace(&mut shell.messages.doc, doc));
            let result = match got {
                Err(why) => Err(Error::Refused(why)),
                Ok((session, result)) if Seen::of(&shell.session) == seen => {
                    shell.session = session;
                    result
                }
                // Something else changed the design meanwhile, and that is not thrown away. Where the
                // Altium originals were found is no change of the design, and is kept too.
                Ok((_, Ok(_))) if command.effect() == Effect::Edits || command.edits => Err(Error::Refused("the design changed while this ran, so its result was left out: run it again".into())),
                Ok((session, result)) => {
                    let here = &mut shell.session;
                    let same = (here.project_replacement(), &here.path) == (seen.replacement, &seen.path);
                    if same && ["project.save", "project.save_as"].contains(&command.id) {
                        here.take_save(session);
                    } else if same && command.id == "project.save_kicad" && result.is_ok() {
                        here.take_kicad_save(session);
                    } else if same
                        && let (Some(now), Some(found)) = (&mut here.project.altium, session.project.altium)
                        && now.files == found.files && *now != found
                    {
                        *now = found;
                        here.dirty = true;
                    }
                    result
                }
            };
            let before = (seen.generation, seen.replacement);
            match result {
                Err(e) if export_anyway::asks(&e) => shell.stopped = Some(export_anyway::Stopped::new(command, asked, before, e, Box::new(then))),
                mut result => {
                    if let Some(warnings) = result.as_mut().ok().and_then(|v| v.get_mut("warnings")).and_then(Value::as_array_mut) {
                        warnings.retain(|w| !known.iter().any(|k| w == k));
                    }
                    if let ("export.altium", Err(e)) = (command.id, &result) {
                        shell.ask_new_altium_files(&e.to_string(), asked);
                    }
                    let value = shell.engine_done(command.id, before, result);
                    then(shell, value);
                }
            }
            (shell.messages.source, shell.messages.doc) = now;
        };
        self.run_job_writing(command.title, writes, work, done);
    }

    /// [`Shell::engine_job`] for tests: its result, waited for.
    #[cfg(test)]
    pub(super) fn engine_now(&mut self, id: &str, params: Value) -> Option<Value> {
        let got = std::rc::Rc::new(std::cell::RefCell::new(None));
        let to = got.clone();
        self.engine_job(id, params, move |_, value| *to.borrow_mut() = value);
        assert!(!self.job_running());
        got.take()
    }

    /// [`Shell::engine_job`] with nothing more to do once it is done.
    pub(super) fn engine_start(&mut self, id: &str, params: Value) {
        self.engine_job(id, params, |_, _| {});
    }

    /// Each of `commands` in turn, as [`Shell::engine_start`]: one that is refused does not stop the rest.
    pub(super) fn engine_each(&mut self, commands: impl IntoIterator<Item = (&'static str, Value), IntoIter: 'static>) {
        let mut rest = commands.into_iter();
        if let Some((id, params)) = rest.next() {
            self.engine_job(id, params, move |shell, _| shell.engine_each(rest));
        }
    }

    /// Refresh the Components and Agents panels after a command that changes parts or libraries.
    pub(super) fn libraries_changed(&mut self, id: &str) {
        if id.starts_with("part.") || id.starts_with("library.") {
            self.pn_library_changed();
            self.contribute_changed();
        }
    }

    /// What follows an engine command: the refreshes, the line in Messages and the notice.
    /// `before`: the project's generation and replacement before it ran.
    pub(super) fn engine_done(&mut self, id: &str, before: (u64, u64), result: Outcome) -> Option<Value> {
        self.refresh_project_references(before.0, before.1);
        self.libraries_changed(id);
        // A successful Export Set edit changes a file the editor keeps parsed: read that file again.
        if id.starts_with("outjob.") && id != "outjob.run"
            && let Ok(v) = &result
        {
            let job = v["job"].as_str().map(std::path::Path::new);
            self.oj.jobs_changed(job);
        }
        // These have no dialog or tab of their own that says why they were refused.
        let transfer = id.starts_with("export.") || id.starts_with("library.import.") || ["rules.import", "rules.export", "reports.export_csv", "reports.export_xlsx", "reports.test_point_report"].contains(&id);
        let save = ["project.save", "project.save_as", "project.save_copy"].contains(&id);
        match result {
            Ok(v) => {
                self.action_succeeded();
                if save {
                    self.save_succeeded();
                    if let Some(note) = v["note"].as_str() {
                        let note = self.for_people(note);
                        self.notice_action(note.clone());
                        self.messages.note(msgs::Sev::Info, msgs::Kind::General, "", note).source = "Save".into();
                    }
                    // A copy is not the project that is open, so it stays off the Home list.
                    if id != "project.save_copy" && let Some(path) = v["path"].as_str() {
                        self.home_keep(std::path::Path::new(path));
                    }
                } else if id == "project.save_kicad" && let Some(path) = self.session.path.clone() {
                    self.home_keep(&path);
                }
                if transfer || id == "outjob.run" {
                    self.transfer_succeeded();
                }
                let title = self.session.command(id).map(|c| c.title).unwrap_or(id);
                let said = v["summary"].as_str().map_or_else(|| short(&v), str::to_string);
                let said = self.for_people(&said);
                let m = self.messages.note(msgs::Sev::Info, msgs::Kind::General, "", said);
                m.source = title.to_string();
                self.rebuild_docs();
                if save || id == "pcb.pour.repour" {
                    let warnings: Vec<String> = v["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|w| self.for_people(w)).collect();
                    for w in warnings {
                        self.messages.note(msgs::Sev::Warning, msgs::Kind::General, "", w).source = title.to_string();
                    }
                }
                match id {
                    "project.recover" => self.show_recovered(&v),
                    "project.save_kicad" => self.kicad_saved(&v),
                    "export.altium" | "export.kicad" | "export.gerbers" | "export.nc_drill" | "export.pick_and_place" | "export.netlist" | "export.ipc2581" | "export.step" => self.transfer_warnings("Exported", title, &v),
                    "library.import.kicad" | "library.import.altium" => self.transfer_warnings("Imported", title, &v),
                    "project.reload_altium" => self.altium_warnings(v["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string))),
                    "project.add_existing_to_project" | "sch.place.add_sheet_from_file" => self.transfer_warnings("Added", title, &v),
                    "project.save_as" | "project.save_copy" => {
                        if let Some(w) = file_menu::left_behind_note(&v) {
                            let w = self.for_people(&w);
                            self.messages.note(msgs::Sev::Warning, msgs::Kind::General, "", w).source = title.to_string();
                        }
                    }
                    "pcb.tools.update_from_pcb_libraries" | "pcb.tools.update_footprint_from_library" | "pcb.stackup" | "pcb.stackup.layer" | "pcb.stackup.apply" | "pcb.impedance.profile" | "pcb.impedance.delete" | "rules.set" | "rules.replace" | "rules.import" | "pcb.silk.tidy" | "sch.component.set_package" => {
                        let warnings: Vec<String> = v["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).map(|w| self.for_people(w)).collect();
                        for w in warnings {
                            self.messages.note(msgs::Sev::Warning, msgs::Kind::General, "", w).source = title.to_string();
                        }
                    }
                    _ => {}
                }
                Some(v)
            }
            Err(e) => {
                let title = self.session.command(id).map(|c| c.title).unwrap_or(id);
                let why = self.for_people(&e.to_string());
                let m = self.messages.note(msgs::Sev::Error, msgs::Kind::General, "", why);
                m.source = title.to_string();
                if save {
                    self.transfer_failed(msgs::SAVE, &e.to_string());
                } else if transfer {
                    // Named as the menu item that was picked; a panel's button has only the command.
                    let menu = !self.messages.source.is_empty() && !id.starts_with("reports.export");
                    let name = if menu { self.messages.source.clone() } else { title.to_string() };
                    self.transfer_failed(&name, &e.to_string());
                }
                if waits_for_footprints(&e) {
                    self.need_for_files(title);
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tools::{Click, Tool};
    use super::super::{DocKind, Shell};
    use coppercraft_engine::Sel;
    use coppercraft_model::geom::{mm, pt};
    use serde_json::json;
    use std::time::Duration;

    /// A board with a ground pour not poured yet, and its tab on screen.
    fn board(ctx: &egui::Context) -> Shell {
        let mut shell = Shell::new(ctx, None);
        for (id, params) in [
            ("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})),
            ("pcb.place.via", json!({"board": 0, "at": ["10mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VCC"})),
            ("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})),
            ("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "GND", "points": [["1mm", "1mm"], ["39mm", "1mm"], ["39mm", "29mm"], ["1mm", "29mm"]]})),
        ] {
            shell.session.run(id, params).unwrap();
        }
        shell.rebuild_docs();
        shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let board = &mut shell.session.project.boards[0];
        for item in &mut board.items {
            if let coppercraft_model::pcb::Kind::Pour(p) = &mut item.kind {
                p.fill.clear();
            }
        }
        shell
    }

    #[test]
    fn a_stack_change_that_moves_an_impedance_rule_off_altiums_sizes_is_a_warning_row() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.session.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
        shell.session.run("rules.set", json!({"board": 0, "name": "Z", "kind": "Width", "values": {"MINLIMIT": "0.1mm", "MAXLIMIT": "0.1mm"}})).unwrap();
        // As a board from Altium has them.
        let rule = shell.session.project.boards[0].rules.iter_mut().find(|r| r.name() == "Z").unwrap();
        for (k, v) in [("IMPEDANCEPROFILE", "50R"), ("IMPEDANCEPROFILEDRIVEN", "TRUE"), ("IMPEDANCEPROFILEID", "{BDEF7C71-D2E7-4D47-A912-49F6A8C457FD}"), ("IMPEDANCEPROFILEVALUE", "50")] {
            rule.set(k, v);
        }
        let warned = |shell: &Shell| shell.messages.items.iter().any(|m| m.sev == super::msgs::Sev::Warning && m.text.contains("rule `Z`"));
        assert!(!warned(&shell));
        shell.engine("pcb.stackup", json!({"board": 0, "thickness": "0.8mm"}));
        assert!(warned(&shell));
    }

    fn bytes(shell: &Shell) -> String {
        serde_json::to_string(&shell.session.project.boards[0]).unwrap()
    }

    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the command never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn repour_from_the_menu_runs_off_the_windows_thread_and_is_one_undo_step() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let mut direct = shell.session.clone();
        direct.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        let (before, poured, said) = (bytes(&shell), coppercraft_pour::fills_poured(), shell.messages.len());

        shell.jobs.wait_not_at_all();
        shell.dispatch("pcb.tools.repour_all");
        assert!(shell.job_running());
        assert_eq!(bytes(&shell), before, "the window draws the old board until the new one is ready");
        finish(&ctx, &mut shell);

        assert_eq!(coppercraft_pour::fills_poured(), poured, "nothing is poured on the window's thread");
        assert_ne!(bytes(&shell), before);
        assert_eq!(bytes(&shell), serde_json::to_string(&direct.project.boards[0]).unwrap());
        assert_eq!((shell.session.edits, shell.session.dirty), (direct.edits, direct.dirty));
        assert_eq!(shell.messages.len(), said + 1, "one line in Messages, as for any command");
        shell.dispatch("edit.undo");
        assert_eq!(bytes(&shell), before, "one undo takes the whole repour back");
    }

    /// The schematic check of a large project (#652). The Projects panel's tick checks the
    /// schematic and then every board, one task after the other.
    #[test]
    fn the_schematic_check_runs_off_the_windows_thread_and_the_boards_follow_it() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        shell.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})).unwrap();
        shell.rebuild_docs();
        shell.jobs.wait_not_at_all();
        let from = |shell: &Shell, source: &str| shell.messages.items.iter().filter(|m| m.source == source).count();
        shell.dispatch("sch.tools.erc");
        assert!(shell.job_running(), "the window waited for the check");
        finish(&ctx, &mut shell);
        assert!(from(&shell, "Electrical Rules Check") > 0);

        shell.messages.items.clear();
        shell.check_project();
        assert!(shell.job_running(), "the window waited for the check");
        finish(&ctx, &mut shell);
        assert!(from(&shell, "Electrical Rules Check") > 0 && from(&shell, "Design Rule Check") > 0, "both checks ran");
        assert!(!shell.messages.items.iter().any(|m| m.text.contains("did not start")));
    }

    #[test]
    fn a_refused_command_says_why_and_changes_nothing() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let (before, edits) = (bytes(&shell), shell.session.edits);
        shell.jobs.wait_not_at_all();
        let why = shell.session.clone().run("pcb.pour.repour", json!({"board": 7})).unwrap_err().to_string();
        shell.engine_job("pcb.pour.repour", json!({"board": 7}), move |shell, result| {
            assert!(result.is_none());
            assert_eq!(shell.messages.last(), Some(&why));
            shell.messages.push("then".into());
        });
        finish(&ctx, &mut shell);
        assert_eq!(shell.messages.last().map(String::as_str), Some("then"));
        assert_eq!((bytes(&shell), shell.session.edits), (before, edits));
    }

    #[test]
    fn cancel_changes_nothing_and_a_command_runs_after_it() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let before = bytes(&shell);
        shell.jobs.wait_not_at_all();
        shell.dispatch("pcb.tools.repour_all");
        shell.job_cancel();
        assert!(!shell.job_running());
        std::thread::sleep(Duration::from_millis(50));
        finish(&ctx, &mut shell);
        assert_eq!(bytes(&shell), before);
        assert!(shell.messages.last().is_some_and(|m| m.ends_with("cancelled, nothing was changed")));
        shell.dispatch("pcb.tools.repour_all");
        finish(&ctx, &mut shell);
        assert_ne!(bytes(&shell), before);
    }

    #[test]
    fn a_change_made_meanwhile_is_kept() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.jobs.wait_not_at_all();
        shell.dispatch("pcb.tools.repour_all");
        shell.session.run("pcb.place.via", json!({"board": 0, "at": ["20mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VCC"})).unwrap();
        let changed = bytes(&shell);
        finish(&ctx, &mut shell);
        assert_eq!(bytes(&shell), changed);
        assert!(shell.messages.last().is_some_and(|m| m.contains("run it again")));
    }

    #[test]
    fn undo_and_redo_are_refused_when_the_design_changed_meanwhile() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let via = |shell: &mut Shell, x: &str| shell.session.run("pcb.place.via", json!({"board": 0, "at": [x, "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VCC"})).unwrap();
        via(&mut shell, "20mm");
        for id in ["edit.undo", "edit.redo"] {
            if id == "edit.redo" {
                shell.session.run("edit.undo", json!({})).unwrap();
            }
            shell.jobs.wait_not_at_all();
            shell.engine_job(id, json!({}), |_, done| assert!(done.is_none(), "it did not happen"));
            via(&mut shell, "25mm");
            let changed = bytes(&shell);
            finish(&ctx, &mut shell);
            assert_eq!(bytes(&shell), changed, "{id}");
            assert!(shell.messages.last().is_some_and(|m| m.contains("run it again")), "{id}: {:?}", shell.messages.last());
        }
    }

    /// Space, and the click that puts a copy down, pour nothing.
    #[test]
    fn turning_and_pasting_pour_nothing_and_leave_the_parts_selected() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let id = shell.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["20mm", "15mm"], "designator": "R1"})).unwrap()["id"].clone();
        shell.session.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        shell.session.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
        let clip = shell.session.run("edit.copy", json!({})).unwrap()["clipboard"].clone();
        shell.jobs.wait_not_at_all();
        let paste = |shell: &mut Shell| {
            shell.tool = Tool::Paste { clip: clip.clone() };
            shell.tool_click(pt(mm(28.0), mm(15.0)), Click::Left, 1000);
        };
        for (parts, act) in [(1, &(|shell: &mut Shell| shell.dispatch("edit.rotate")) as &dyn Fn(&mut Shell)), (2, &paste)] {
            let (before, poured) = (bytes(&shell), coppercraft_pour::fills_poured());
            act(&mut shell);
            assert!(shell.job_running());
            finish(&ctx, &mut shell);
            assert_eq!(coppercraft_pour::fills_poured(), poured, "nothing is poured on the window's thread");
            let (after, components) = (bytes(&shell), &shell.session.project.boards[0].components);
            assert_eq!(components.len(), parts);
            let last = components.last().unwrap().id.0;
            assert_eq!(shell.session.selection, [Sel::Board { board: 0, id: last }], "what was turned or pasted is selected");
            shell.dispatch("edit.undo");
            assert_eq!(bytes(&shell), before, "one undo takes it back");
            shell.dispatch("edit.redo");
            finish(&ctx, &mut shell);
            assert_eq!(bytes(&shell), after);
            shell.session.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": last}]})).unwrap();
        }
    }

    #[test]
    fn commands_in_a_row_all_run() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.jobs.wait_not_at_all();
        let vias = |shell: &Shell| shell.session.project.boards[0].items.len();
        let before = vias(&shell);
        shell.engine_each(["20mm", "25mm", "30mm"].map(|x| ("pcb.place.via", json!({"board": 0, "at": [x, "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VCC"}))));
        finish(&ctx, &mut shell);
        assert_eq!(vias(&shell), before + 3);
    }
}
