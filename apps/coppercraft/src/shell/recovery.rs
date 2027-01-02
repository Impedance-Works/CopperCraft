//! Not losing work: autosave (every minute or 20 changes, see `coppercraft_engine::autosave`), the offer
//! to recover an autosave newer than the files, the `*` unsaved marker in the title bar, and
//! Save / Don't Save / Cancel before closing the window or the project, or opening another,
//! with unsaved changes.

use super::footprint_tools::save::Then;
use super::{DocKey, Shell};
use coppercraft_engine::autosave;
use egui::ViewportCommand;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct State {
    timer: autosave::Timer,
    /// An autosave to offer back: the project path it belongs to (None: never saved), and it.
    offer: Option<(Option<PathBuf>, autosave::Pending)>,
    /// What to do once unsaved changes are dealt with (asking first when there are some).
    pub(super) closing: Option<After>,
    /// The user chose; let the window close.
    may_close: bool,
    /// Why the last Save from the question failed.
    pub(super) problem: Option<String>,
    /// The second question, after Don't Save for tabs.
    pub(super) sure: Option<super::closing::Sure>,
    /// Tabs to close once the field being typed in has given up its text.
    pub(super) typed: Option<Vec<DocKey>>,
    /// Checked for an autosave of a never-saved project at start-up.
    pub(super) started: bool,
    title: String,
    /// The question waiting for its answer.
    confirm: Option<Confirm>,
    /// The project being opened again as it is on disk: its autosave goes once that worked.
    reloading: Option<PathBuf>,
}

/// A question before a command that cannot be taken back.
pub(super) struct Confirm {
    pub title: &'static str,
    pub text: String,
    /// The button that goes ahead.
    pub yes: &'static str,
    /// The command it runs, with its params; empty when the button only closes it.
    pub run: (&'static str, Value),
    /// Offer to open this project again as it is on disk instead.
    pub reload: Option<PathBuf>,
    /// Another way on, beside the main one: its button, and the params for the same command.
    pub other: Option<(&'static str, Value)>,
    /// Told whether the command went ahead, when the caller needs its answer.
    pub then: Option<Box<dyn FnOnce(&mut Shell, bool) + 'static>>,
}

/// Something that replaces or ends the open project.
#[derive(Clone)]
pub(super) enum After {
    /// Close the window (quit).
    Window,
    /// Quit, install the update that is ready, and open the new version.
    Restart,
    /// File > Close: back to an empty project and the Home page.
    Close,
    /// Open this project instead.
    Open(PathBuf),
    /// Open one of the bundled examples.
    Example(usize),
    /// File > New > Project, with the dialog's answers still in it.
    Create,
    /// Replace the project with this Altium one.
    Import(PathBuf),
    /// Open the project as it was at this revision, as a new one.
    Copy(String),
    /// Close only the selected document tabs.
    Tabs(Vec<DocKey>),
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Recover,
    Discard,
    Save,
    DontSave,
    Cancel,
}

/// A scripted, benchmark or screenshot run (COPPERCRAFT_SHOT, _CLICKS, _KEYS, _FPS, or COPPERCRAFT_NO_PROMPT=1):
/// no autosave, no recovery offer and no unsaved-changes prompt, so it runs and exits unattended.
/// `COPPERCRAFT_NO_PROMPT=0` turns the prompts back on in such a run, to take a picture of them.
pub(super) fn automated() -> bool {
    match std::env::var("COPPERCRAFT_NO_PROMPT") {
        Ok(v) if !v.is_empty() => v != "0",
        _ => ["COPPERCRAFT_SHOT", "COPPERCRAFT_CLICKS", "COPPERCRAFT_KEYS", "COPPERCRAFT_FPS"].iter().any(|k| std::env::var_os(k).is_some()),
    }
}

impl State {
    /// Whether a question of this file is open.
    pub(super) fn asks(&self) -> bool {
        self.confirm.is_some() || self.closing.is_some()
    }

    /// Whether a question is open, or one about the unsaved work of an earlier run.
    pub(super) fn waits(&self) -> bool {
        self.offer.is_some() || self.asks()
    }
}

impl Shell {
    /// After opening `path` (None: a new project), offer its autosave if it has work the files lack.
    pub(super) fn offer_recovery(&mut self, path: Option<&Path>) {
        if automated() {
            return;
        }
        let found = path.map_or_else(|| autosave::pending(&self.session, None), |p| autosave::on_open(&self.session, p));
        // It was this window's own while the project was read.
        if let (Some(path), Some(p)) = (path, &found) {
            autosave::wait_for(&mut self.session, path, p);
        }
        self.rec.offer = found.map(|p| (path.map(Path::to_path_buf), p));
    }

    /// The project at `path` was read (`ok`) or could not be: a Reload gives up the autosave only
    /// when it was.
    pub(super) fn reloaded(&mut self, path: &Path, ok: bool) {
        if self.rec.reloading.take().is_some_and(|p| ok && p == path) {
            autosave::discard(&self.session, path);
        }
    }

    /// Close the project, open another, or quit: first asking about unsaved changes (not in automated runs).
    pub(super) fn guard(&mut self, after: After) {
        self.rec.closing = Some(after);
        (self.rec.problem, self.rec.sure) = (None, None);
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn quit_or_replace_waiting(&self) -> bool {
        self.rec.closing.is_some()
    }

    pub(super) fn cancel_pending_tab_close(&mut self) {
        self.rec.typed = None;
        if matches!(self.rec.closing, Some(After::Tabs(_))) {
            (self.rec.closing, self.rec.sure) = (None, None);
        }
    }

    /// Ask first, then run its command.
    pub(super) fn confirm(&mut self, question: Confirm) {
        self.rec.confirm = Some(question);
    }

    /// Ask what to do about files something else changed since the project was opened. What the
    /// save was for (closing, opening another) is dropped: it can be asked for again after.
    pub(super) fn ask_changed_on_disk(&mut self, path: &Path, changed: &[String]) {
        self.rec.closing = None;
        let (files, were) = if let [one] = changed { (one.clone(), "was") } else { (changed.join(", "), "were") };
        let fate = self.session.fate_on_disk();
        if fate.unsure {
            return self.confirm(Confirm {
                title: "Save Over the Project's Files?",
                text: format!("{} If somebody else may have worked on it, choose Cancel, save this one elsewhere with File > Save Project As and compare the two.\n\nSave Over {}. Reload opens the project again as it is on disk, and loses the recovered work.", coppercraft_engine::Fate::UNSURE, fate.text()),
                yes: "Save Over",
                run: ("project.save", json!({"path": path, "overwrite": true})),
                reload: Some(path.to_path_buf()),
                other: None,
                then: None,
            });
        }
        let fate = fate.text();
        let fate = if fate.is_empty() { "keeps what is open here".to_string() } else { fate };
        self.confirm(Confirm {
            title: "Files Changed on Disk",
            text: format!("{files} {were} changed by another program or git since this project was opened. Save Over {fate}. Reload opens the project again as it is on disk, and loses edits you have not saved."),
            yes: "Save Over",
            run: ("project.save", json!({"path": path, "overwrite": true})),
            reload: Some(path.to_path_buf()),
            other: None,
            then: None,
        });
    }

    /// An export refused as the Altium originals are not what was imported (`error`) can still
    /// start from the project's copies, or write new files: offer those.
    pub(super) fn ask_new_altium_files(&mut self, error: &str, mut params: Value) {
        use coppercraft_engine::altium_kept::{NEW_FILES, NOT_THERE, UNUSABLE};
        if !error.contains(NEW_FILES) {
            return;
        }
        let mut tried = false;
        if let Some(p) = params.as_object_mut() {
            p.remove("source");
            tried = p.remove("from_copy").is_some();
        }
        let with = |what: &str| {
            let mut p = params.clone();
            p[what] = json!(true);
            p
        };
        let other = (!tried && coppercraft_engine::altium_kept::has_copies(&self.session)).then(|| ("Use The Copies", with("from_copy")));
        let copies = if other.is_some() { "Use The Copies writes your edits into the project's copies of the files as they were imported, without what was changed in Altium since.\n\n" } else { "" };
        if error.contains(NOT_THERE) {
            return self.confirm(Confirm {
                title: "The Altium Files Were Not Found",
                text: "Nothing was exported. The Altium files this design was imported from were not found, and there is no copy of them.\n\nTo say where they are, close this, right-click the project in the Projects panel and choose Changes In Altium, then Find Originals.\n\nWrite New Files makes new Altium files from this design alone, without what only the originals held.".into(),
                yes: "Write New Files",
                run: ("export.altium", with("new_files")),
                reload: None,
                other: None,
                then: None,
            });
        }
        // Damaged or missing copies: nothing has changed, and they are not offered again.
        if let Some(why) = error.split_once(UNUSABLE).map(|(_, why)| why.split(". Get the folder").next().unwrap_or(why)) {
            // What the reading of a file said is for Messages, which has the whole error.
            let why = why.split_once(" (io: ").map_or_else(|| why.to_string(), |(a, b)| format!("{a}{}", b.split_once(')').map_or("", |x| x.1)));
            return self.confirm(Confirm {
                title: "The Altium Copies Cannot Be Used",
                text: format!("Nothing was exported. The project's copies of the original Altium files cannot be used{why}.\n\nGet the folder altium-originals of the project back from git or a backup, then export again.\n\nWrite New Files makes new Altium files from this design alone, without what only the originals held."),
                yes: "Write New Files",
                run: ("export.altium", with("new_files")),
                reload: None,
                other: None,
                then: None,
            });
        }
        self.confirm(Confirm {
            title: "The Altium Files Have Changed",
            text: format!("Nothing was exported. The Altium files are not the ones this design was imported from, so your edits cannot be matched to them.\n\nTo take in what changed first, close this, right-click the project in the Projects panel and choose Changes In Altium.\n\n{copies}Write New Files makes new Altium files from this design alone, without what only the originals held. The originals are left as they are."),
            yes: "Write New Files",
            run: ("export.altium", with("new_files")),
            reload: None,
            other,
            then: None,
        });
    }

    /// The question asked now, for tests.
    #[cfg(test)]
    pub(super) fn asking(&self) -> Option<&'static str> {
        self.rec.confirm.as_ref().map(|c| c.title)
    }

    /// Draw the question. Enter does not go ahead: that takes a click.
    pub(super) fn confirm_window(&mut self, ctx: &egui::Context) {
        use super::dialog::{Part, Popup, Size, button, main_button};
        let Some(c) = &self.rec.confirm else { return };
        let (mut go, mut reload, mut other, mut cancel) = (false, false, false, false);
        let ok_only = c.run.0.is_empty();
        let shown = Popup { id: "confirm", title: c.title, subtitle: "", size: Size::Small }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                ui.label(&c.text);
            }
            Part::Buttons => {
                go |= main_button(ui, c.yes, true).clicked();
                reload |= c.reload.is_some() && button(ui, "Reload").clicked();
                other |= c.other.as_ref().is_some_and(|(text, _)| button(ui, text).clicked());
                cancel |= !ok_only && button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        if !(go || reload || other || cancel || shown.close) {
            return;
        }
        let Some(mut c) = self.rec.confirm.take() else { return };
        if let Some((_, params)) = c.other.take().filter(|_| other) {
            (c.run.1, go) = (params, true);
        }
        let save_first = c.run.0 == super::outjob_doc::SAVE_FIRST;
        if go && save_first {
            self.oj_save_then();
        } else if go && !c.run.0.is_empty() {
            match c.then.take() {
                Some(then) => self.engine_job(c.run.0, c.run.1, move |shell, saved| then(shell, saved.is_some())),
                None if super::engine_run::slow(c.run.0) => self.engine_start(c.run.0, c.run.1),
                None => {
                    self.engine(c.run.0, c.run.1);
                }
            }
        } else if !go {
            if save_first {
                self.oj_cancel_pending();
            }
            if let Some(path) = c.reload.filter(|_| reload) {
                self.rec.reloading = Some(path.clone());
                self.open_reporting(&path);
            }
            if let Some(then) = c.then.take() {
                then(self, false);
            }
        }
    }

    /// Quitting waits on the unsaved-changes prompt (or has passed it and the window is closing).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn quitting(&self) -> bool {
        matches!(self.rec.closing, Some(After::Window | After::Restart)) || self.rec.may_close
    }

    fn dirty_parts(&self) -> impl Iterator<Item = &str> {
        self.session.editing.iter().zip(self.session.document_changes().parts)
            .filter_map(|(part, (symbol, footprint))| (symbol || footprint).then_some(part.id.as_str()))
    }

    /// The project, or an open part: saving the project leaves part edits open.
    fn unsaved(&mut self) -> bool {
        self.session.dirty || self.dirty_parts().next().is_some()
    }

    /// The last save was refused, as Messages says: say so in the question about closing too.
    pub(super) fn not_saved(&mut self) {
        if self.rec.closing.is_some() {
            self.rec.problem = self.messages.last().cloned();
        }
    }

    /// Save the parts and the project before the session goes. `then` hears false when it is left
    /// unsaved, or waits for the answer to a question about a shared footprint.
    pub(super) fn save_all(&mut self, then: impl FnOnce(&mut Shell, bool) + 'static) {
        // Before the parts are written, too.
        if self.job_refuses("Save All") {
            return self.not_saved();
        }
        if self.session.path.is_some() {
            return self.save_parts_and_design(then);
        }
        self.save_design(false, |shell, saved| if saved { shell.save_parts_and_design(then) } else { then(shell, false) });
    }

    fn save_parts_and_design(&mut self, then: impl FnOnce(&mut Shell, bool) + 'static) {
        let parts: std::collections::BTreeSet<String> = self.dirty_parts().map(str::to_string).collect();
        if self.fp_ask_first(&parts, if self.rec.closing.is_some() { Then::Close } else { Then::All }) {
            return then(self, false);
        }
        if let Err(error) = coppercraft_engine::commands::part::save_for_tab_close(&mut self.session, &parts) {
            self.messages.push(error.to_string());
            self.not_saved();
            return then(self, false);
        }
        // Save after the parts so the project manifest includes any newly written library.
        self.save_design(false, |shell, saved| {
            shell.session.dirty |= !saved;
            then(shell, saved);
        });
    }

    /// [`Shell::save_all`] for tests: whether it saved, waited for.
    #[cfg(test)]
    pub(super) fn save_all_now(&mut self) -> bool {
        let done = std::rc::Rc::new(std::cell::Cell::new(None));
        let to = done.clone();
        self.save_all(move |_, saved| to.set(Some(saved)));
        done.get().expect("the save is over")
    }

    /// Whether `after` would lose work, so must ask first.
    pub(super) fn needs_save(&mut self, after: &After) -> bool {
        match after {
            After::Tabs(docs) => self.dt_need_save(docs),
            // A library or a fab preview opens beside the project.
            After::Open(path) if super::gerber_doc::is_fab(path) || path.extension().is_some_and(|e| e == coppercraft_parts::cclib::EXT) => false,
            _ => self.unsaved(),
        }
    }

    /// Open now if nothing would be lost, else ask first.
    pub(super) fn open_or_ask(&mut self, path: PathBuf) {
        let after = After::Open(path.clone());
        if self.needs_save(&after) {
            self.guard(after);
        } else {
            self.open_reporting(&path);
        }
    }

    fn finish_guard_if_ready(&mut self, ctx: &egui::Context) {
        // Files half written are worth nothing: close once they are done.
        if self.job_writing() {
            return;
        }
        let Some(after) = self.rec.closing.clone() else { return };
        let needs_save = self.needs_save(&after);
        if (!needs_save || automated()) && let Some(after) = self.rec.closing.take() {
            self.carry_out(ctx, after);
        }
    }

    /// Native Quit can arrive while the window has logic frames only. Close a clean window
    /// immediately and restore a dirty one so its existing confirmation can render.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn quit_from_os(&mut self, ctx: &egui::Context) {
        // Already answered: this is the updater asking, to restart.
        if self.rec.may_close {
            return ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.guard(After::Window);
        self.finish_guard_if_ready(ctx);
        if self.rec.closing.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            super::doc_windows::bring_up(ctx, egui::ViewportId::ROOT);
        }
    }

    /// The main window is asked to close with unsaved work, or while files are being written: keep it, and bring it up.
    fn hold_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.rec.may_close && (self.job_writing() || self.unsaved()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.guard(After::Window);
            super::doc_windows::bring_up(ctx, egui::ViewportId::ROOT);
        }
    }

    /// What must go on while no window can be seen, when no frame is drawn: autosave, and not
    /// closing on unsaved work.
    pub(crate) fn background(&mut self, ctx: &egui::Context) {
        if automated() {
            return;
        }
        self.rec.timer.every = super::prefs::autosave_every();
        // A save takes the autosave away when it is done: one made meanwhile would be left behind.
        if !self.job_writing() && let Some(Err(e)) = self.rec.timer.tick(&self.session) {
            self.messages.push(e);
        }
        if self.session.dirty {
            ctx.request_repaint_after(self.rec.timer.every);
        }
        if self.rec.timer.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if ctx.input(|i| i.viewport().visible()) == Some(false) {
            self.hold_close(ctx);
        }
    }

    /// Once a frame, after everything else is drawn.
    pub(super) fn recovery(&mut self, ctx: &egui::Context) {
        self.close_typed(ctx);
        self.finish_guard_if_ready(ctx);
        if automated() {
            return self.title(ctx);
        }
        self.home.keep_open(self.session.path.as_deref());
        if !self.rec.started {
            self.rec.started = true;
            if self.session.path.is_none() && self.rec.offer.is_none() && self.dev.frame == 0 {
                self.offer_recovery(None);
            }
        }
        self.title(ctx);
        if !super::native_menu::close_swallowed() {
            self.hold_close(ctx);
        }
        // The Save and Convert windows ask on: this question comes back if they are cancelled.
        if self.job_writing() || self.pn.fp_save.is_some() || self.ask_save.open || self.convert.window.is_some() {
            return;
        }
        let choice = if let Some(tabs) = self.closing_tabs() {
            self.ask_closing(ctx, &tabs)
        } else if let Some(after) = &self.rec.closing {
            let name = self.display_name();
            let doing = match after {
                After::Window => "quitting",
                After::Restart => "restarting to update",
                After::Close => "closing it",
                After::Open(_) => "opening another project",
                After::Example(_) => "opening the example",
                After::Create => "creating the new project",
                After::Import(_) => "importing the Altium project",
                After::Copy(_) => "opening a copy",
                After::Tabs(_) => "closing the tabs",
            };
            let mut text = format!("{name} has changes that are not saved. Save them before {doing}?");
            if let Some(problem) = &self.rec.problem {
                text = format!("Not saved: {problem}\n\n{text}");
            }
            ask(ctx, "Save changes?", &text, &[("Save", Choice::Save), ("Don't Save", Choice::DontSave), ("Cancel", Choice::Cancel)])
        } else if let Some((path, p)) = &self.rec.offer {
            let name = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "A project that was never saved".into());
            ask(ctx, "Recover unsaved work?", &offer_text(&name, p), &[("Recover", Choice::Recover), ("Discard", Choice::Discard)])
        } else {
            None
        };
        match choice {
            Some(Choice::Recover) | Some(Choice::Discard) => {
                let Some((path, _)) = self.rec.offer.take() else { return };
                let discard = matches!(choice, Some(Choice::Discard));
                let done = self.engine("project.recover", json!({"path": path, "discard": discard}));
                // An older one, from before that, is asked about next.
                self.rec.offer = done.and_then(|d| serde_json::from_value(d["recovery"].clone()).ok()).map(|p| (path, p));
            }
            Some(Choice::Save) => {
                self.guard_save(ctx);
            }
            Some(Choice::DontSave) => {
                if let Some(tabs) = self.closing_tabs() {
                    self.dont_save_tabs(tabs);
                } else if let Some(after) = self.rec.closing.take() {
                    autosave::clear(&self.session);
                    self.carry_out(ctx, after);
                }
            }
            Some(Choice::Cancel) => self.guard_cancel(),
            None => {}
        }
    }

    /// Save, the answer to the unsaved changes question, then go on closing.
    pub(super) fn guard_save(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        self.rec.problem = None;
        match self.rec.closing.clone() {
            Some(After::Tabs(docs)) => self.dt_save_before_close(&docs, move |shell| shell.finish_guard_if_ready(&ctx)),
            _ => self.save_all(move |shell, saved| if saved { shell.finish_guard_if_ready(&ctx) }),
        }
    }

    /// Cancel: what was to close stays open.
    pub(super) fn guard_cancel(&mut self) {
        if matches!(self.rec.closing.take(), Some(After::Create)) {
            self.np_reopen();
        }
    }

    fn carry_out(&mut self, ctx: &egui::Context, after: After) {
        // Closing tabs keeps the project open: the autosave can finish behind it.
        if !matches!(after, After::Tabs(_)) && let Some(Err(e)) = self.rec.timer.wait() {
            self.messages.push(e);
        }
        match after {
            After::Window => {
                self.rec.may_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            After::Restart => {
                self.rec.may_close = true;
                self.restart_to_update(ctx);
            }
            After::Close => {
                self.no_project();
                self.home_show();
                self.messages.push("closed the project".into());
            }
            After::Open(path) => self.open_reporting(&path),
            After::Example(i) => self.open_home_example(i),
            After::Create => self.np_create(),
            After::Import(path) => self.home_import_now(&path),
            After::Copy(rev) => self.store_open_copy(&rev),
            After::Tabs(docs) => self.dt_finish_close(docs),
        }
    }

    fn display_name(&self) -> String {
        self.session.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.session.project.name.clone())
    }

    /// "LED Board.ccprj* - Coppercraft": the star marks unsaved changes.
    fn title(&mut self, ctx: &egui::Context) {
        let title = if self.nothing_open() { "CopperCraft".into() } else { format!("{}{} - CopperCraft", self.display_name(), if self.session.dirty { "*" } else { "" }) };
        if title != self.rec.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.rec.title = title;
        }
    }
}

/// A small modal question; returns the button pressed this frame. Esc answers Cancel, if asked.
pub(super) fn ask(ctx: &egui::Context, title: &str, text: &str, buttons: &[(&str, Choice)]) -> Option<Choice> {
    use crate::shell::dialog::{button, main_button, Part, Popup, Size};
    let mut picked = None;
    // The first button is the main action.
    let shown = Popup { id: title, title, subtitle: "", size: Size::Small }.show_modal(ctx, |ui, part| match part {
        Part::Body => {
            ui.label(text);
        }
        Part::Buttons => {
            for (i, (label, _)) in buttons.iter().enumerate() {
                let r = if i == 0 { main_button(ui, label, true) } else { button(ui, label) };
                if r.clicked() {
                    picked = Some(i);
                }
            }
        }
        Part::Status => {}
    });
    if shown.enter {
        picked = picked.or(Some(0));
    }
    if shown.close {
        picked = picked.or_else(|| buttons.iter().position(|b| matches!(b.1, Choice::Cancel)));
    }
    picked.map(|i| buttons[i].1)
}

/// The question about an autosave of the project called `name`.
fn offer_text(name: &str, p: &autosave::Pending) -> String {
    let newer = match p.newer.len() {
        0 => "The files were".into(),
        n @ 1..=5 => format!("{} {}", p.newer.join(", "), if n == 1 { "was" } else { "were" }),
        n => format!("{} and {} more files were", p.newer[..4].join(", "), n - 4),
    };
    let older = if p.older_than_files { format!(" {newer} saved elsewhere since, by another window or git: if you recover it, the next save asks before it replaces anything.") } else { String::new() };
    format!("{name} has work from {} that was autosaved but never saved, probably because CopperCraft closed unexpectedly{}.{older} Recover it, or discard it and keep the files as they are?", ago(p.saved_at), with_parts(&p.parts))
}

/// The symbols and footprints an autosave holds, for the question about it.
fn with_parts(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => format!(". It includes edits to the part {one}"),
        many => format!(". It includes edits to the parts {}", many.join(", ")),
    }
}

/// "3 minutes ago" from a Unix time.
fn ago(t: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(t);
    match now.saturating_sub(t) {
        s if s < 90 => "a minute ago".into(),
        s if s < 90 * 60 => format!("{} minutes ago", s / 60),
        s if s < 36 * 3600 => format!("{} hours ago", s / 3600),
        s => match s / 86400 {
            1 => "1 day ago".into(),
            d => format!("{d} days ago"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::Shell;
    use super::{ViewportCommand, automated};

    /// Cmd+Q and File > Exit ask about unsaved changes, as the window's close button does.
    #[test]
    fn quitting_with_changes_asks_first() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.dirty = true;
        assert!(!s.quitting());
        s.dispatch("app.exit");
        assert!(s.quitting(), "app.exit waits for Save / Don't Save / Cancel");
        assert!(!s.rec.may_close, "the window may not close before the answer");
    }

    /// Remove from Project asks in a popup: Enter does not answer it, Cancel keeps the sheet and
    /// the button removes it.
    #[test]
    fn removing_a_document_takes_a_click_on_remove() {
        use super::super::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Schematic).unwrap();
        let sheets = |s: &Shell| s.session.project.sheets.len();
        let before = sheets(&s);
        let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.confirm_window(ui.ctx())).0;
        for (button, left) in [("Cancel", before), ("Remove", before - 1)] {
            s.dispatch("project.remove_from_project");
            assert_eq!(s.asking(), Some("Remove from Project"));
            frame(&mut s, vec![]);
            let key = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            let text = frame(&mut s, vec![key]);
            assert!(s.asking().is_some() && sheets(&s) == before, "Enter does not answer it");
            let at = text.iter().find(|t| t.0 == button).expect("the button").1.center();
            for events in fake::click(at) {
                frame(&mut s, events);
            }
            assert_eq!((s.asking(), sheets(&s)), (None, left), "{button}");
        }
    }

    /// A refused export offers new files, and only when the refusal says they would do.
    #[test]
    fn an_export_beside_changed_altium_files_offers_new_ones() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.ask_new_altium_files("the folder cannot be written", serde_json::json!({"dir": "out"}));
        assert_eq!(s.asking(), None);
        s.ask_new_altium_files("L.PcbDoc has changed. {\"new_files\": true} writes new files", serde_json::json!({"dir": "out", "source": "L.PrjPcb"}));
        assert_eq!(s.asking(), Some("The Altium Files Have Changed"));
        let run = s.rec.confirm.as_ref().map(|c| c.run.clone());
        assert_eq!(run, Some(("export.altium", serde_json::json!({"dir": "out", "new_files": true}))));
    }

    /// With the originals gone and the project's copy of them damaged, the refused export still
    /// ends with a way out on screen. The save that first made the copies said so.
    #[test]
    fn an_export_from_a_damaged_copy_offers_new_files() {
        let dir = std::env::temp_dir().join(format!("cc-damaged-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.engine_now("export.altium", serde_json::json!({"dir": dir.join("altium"), "new_files": true})).unwrap();
        let prj = std::fs::read_dir(dir.join("altium")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "PrjPcb")).unwrap();
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.altium_originals = Some(dir.join("store"));
        s.engine_now("project.import_altium", serde_json::json!({"path": prj})).unwrap();
        s.engine_now("project.save", serde_json::json!({"path": dir.join("cc/L.ccprj")})).unwrap();
        assert!(s.notice.starts_with("Copies of the original Altium files are now kept in altium-originals ("), "{}", s.notice);
        std::fs::remove_dir_all(dir.join("altium")).unwrap();
        for f in std::fs::read_dir(dir.join("cc/altium-originals")).unwrap().flatten() {
            std::fs::write(f.path(), b"damaged").unwrap();
        }
        s.session.altium_originals = Some(dir.join("elsewhere"));
        s.engine_now("export.altium", serde_json::json!({"dir": dir.join("out"), "from_copy": true}));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(s.asking(), Some("The Altium Copies Cannot Be Used"));
        let asked = s.rec.confirm.as_ref().map(|c| (c.run.clone(), c.other.is_some()));
        assert_eq!(asked, Some((("export.altium", serde_json::json!({"dir": dir.join("out"), "new_files": true})), false)));
        let text = &s.rec.confirm.as_ref().unwrap().text;
        assert!(text.contains("is damaged") && !text.contains("(io:"), "{text}");
        assert!(s.messages.items.iter().any(|m| m.text.contains("(io:")), "Messages has all of it");
    }

    /// With the originals gone and no copy of them, the refused export says how to find them.
    #[test]
    fn an_export_without_originals_or_copies_offers_new_files() {
        use coppercraft_engine::altium_kept::{NEW_FILES, NOT_THERE};
        let mut s = Shell::new(&egui::Context::default(), None);
        s.ask_new_altium_files(&format!("nothing was written: gone. {NOT_THERE} with project.find_altium, or pass {NEW_FILES}"), serde_json::json!({"dir": "out"}));
        assert_eq!(s.asking(), Some("The Altium Files Were Not Found"));
        assert_eq!(s.rec.confirm.as_ref().map(|c| c.run.clone()), Some(("export.altium", serde_json::json!({"dir": "out", "new_files": true}))));
    }

    /// Write New Files says in Messages what the import could not hold, which the new files have wrong too.
    #[test]
    fn new_altium_files_say_what_is_wrong_in_them() {
        let dir = std::env::temp_dir().join(format!("cc-new-altium-{}", std::process::id()));
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.session.project.boards[0].not_held = vec!["L.PcbDoc: 1 pad with a square hole (J1.1)".into()];
        s.engine_now("export.altium", serde_json::json!({"dir": dir, "new_files": true})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let said = s.messages.items.iter().filter(|m| m.level() == "Warning" && m.text.contains("square hole (J1.1)")).count();
        assert!(said == 1 && s.notice.contains("see Messages"), "{said}: {}", s.notice);
    }

    /// An autosave of 0.2.0 does not say what the files held: the save after it asks once, and
    /// does not say that they changed.
    #[test]
    fn a_save_after_an_old_autosave_asks_once() {
        use super::super::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-old-autosave-{}", std::process::id()));
        let file = dir.join("Work.ccprj");
        std::fs::create_dir_all(&dir).unwrap();
        s.engine_now("project.save", serde_json::json!({"path": file})).unwrap();
        let mut crashed = coppercraft_engine::session();
        crashed.run("project.open", serde_json::json!({"path": file})).unwrap();
        crashed.run("sch.sheet.add", serde_json::json!({"name": "Mine"})).unwrap();
        let autosave = coppercraft_engine::autosave::write(&crashed).unwrap();
        coppercraft_engine::autosave::let_go(&crashed);
        std::fs::remove_file(autosave.with_file_name("known.json")).unwrap();
        s.engine_now("project.recover", serde_json::json!({"path": file})).unwrap();
        assert!(!s.save_design_now());
        assert_eq!(s.asking(), Some("Save Over the Project's Files?"));
        assert!(!s.rec.confirm.as_ref().unwrap().text.contains("changed by another"));
        let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.confirm_window(ui.ctx())).0;
        frame(&mut s, vec![]);
        let text = frame(&mut s, vec![]);
        let at = text.iter().find(|t| t.0 == "Save Over").expect("the button").1.center();
        for events in fake::click(at) {
            frame(&mut s, events);
        }
        assert!(dir.join("Mine.ccsch").exists());
        assert!(s.save_design_now() && s.asking().is_none(), "asked once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saving over files something else changed asks: Cancel leaves both as they are, Reload opens
    /// what is on disk, and Save Over writes what is open.
    #[test]
    fn a_save_over_changed_files_asks_first() {
        use super::super::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-changed-on-disk-{}", std::process::id()));
        let file = dir.join("Work.ccprj");
        std::fs::create_dir_all(&dir).unwrap();
        s.engine_now("project.save", serde_json::json!({"path": file})).unwrap();
        let sheet = dir.join(&s.session.project.stamp.files[0]);
        let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.confirm_window(ui.ctx())).0;
        for button in ["Cancel", "Reload", "Save Over"] {
            let theirs = format!("{}\n", std::fs::read_to_string(&sheet).unwrap());
            std::fs::write(&sheet, &theirs).unwrap();
            s.session.dirty = true;
            s.guard(super::After::Window);
            assert!(!s.save_all_now() && !s.quitting(), "the quit waits to be asked for again");
            assert_eq!(s.asking(), Some("Files Changed on Disk"));
            assert!(!s.rec.confirm.as_ref().unwrap().text.contains("the files stay"));
            frame(&mut s, vec![]);
            let text = frame(&mut s, vec![]);
            let at = text.iter().find(|t| t.0 == button).expect("the button").1.center();
            for events in fake::click(at) {
                frame(&mut s, events);
            }
            assert_eq!(s.asking(), None, "{button}");
            assert_eq!(std::fs::read_to_string(&sheet).unwrap() == theirs, button != "Save Over", "{button}");
            assert_eq!(s.session.changed_on_disk().is_empty(), button != "Cancel", "{button}");
        }
        assert!(s.save_design_now(), "nothing left to ask about");
        // Sheets that something else added are named, as Save Over keeps them.
        let mut other = coppercraft_engine::session();
        other.run("project.open", serde_json::json!({"path": file})).unwrap();
        other.run("sch.sheet.add", serde_json::json!({"name": "Theirs"})).unwrap();
        other.run("project.save", serde_json::json!({})).unwrap();
        assert!(!s.save_design_now());
        assert!(s.rec.confirm.take().unwrap().text.contains("keeps Theirs.ccsch in the project"));
        s.engine_now("project.save", serde_json::json!({"overwrite": true})).unwrap();
        assert!(dir.join("Theirs.ccsch").exists() && std::fs::read_to_string(&file).unwrap().contains("Theirs"));
        // A Reload keeps the autosave until the files have opened.
        let (autosaved, good) = (coppercraft_engine::autosave::dir_for(&file), std::fs::read_to_string(&sheet).unwrap());
        for (text, kept) in [("<<<<<<< ours\n", true), (good.as_str(), false)] {
            std::fs::create_dir_all(&autosaved).unwrap();
            std::fs::write(&sheet, text).unwrap();
            s.rec.reloading = Some(file.clone());
            s.open_reporting(&file);
            assert_eq!(autosaved.exists(), kept, "{text}");
        }
        s.rec.reloading = Some(file.clone());
        s.job_cancel();
        assert!(s.rec.reloading.is_none(), "a cancelled Reload is over");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two autosaves, one made while the other waited, are asked about one after the other.
    #[test]
    fn an_older_autosave_is_asked_about_next() {
        use super::super::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-two-autosaves-{}", std::process::id()));
        let file = dir.join("Work.ccprj");
        std::fs::create_dir_all(&dir).unwrap();
        s.engine_now("project.save", serde_json::json!({"path": file})).unwrap();
        for left in [2, 1] {
            // Work here is lost in a crash, and the project is opened again.
            std::thread::sleep(std::time::Duration::from_millis(20));
            s.session.dirty = true;
            coppercraft_engine::autosave::write(&s.session).unwrap();
            s.session.dirty = false;
            s.open_reporting(&file);
            assert!(s.rec.offer.is_some(), "{left}");
        }
        for more in [true, false] {
            fake::pass(&ctx, vec![], |ui| s.recovery(ui.ctx()));
            let text = fake::pass(&ctx, vec![], |ui| s.recovery(ui.ctx())).0;
            let at = text.iter().find(|t| t.0 == "Discard").expect("the button").1.center();
            for events in fake::click(at) {
                fake::pass(&ctx, events, |ui| s.recovery(ui.ctx()));
            }
            assert_eq!(s.rec.offer.is_some(), more);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1036: work from before the files were last saved is offered, and the question says so.
    #[test]
    fn work_older_than_the_files_is_offered_as_such() {
        use super::super::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-older-autosave-{}", std::process::id()));
        let file = dir.join("Work.ccprj");
        std::fs::create_dir_all(&dir).unwrap();
        s.engine_now("project.save", serde_json::json!({"path": file})).unwrap();
        s.engine("sch.sheet.add", serde_json::json!({"name": "Lost"})).unwrap();
        coppercraft_engine::autosave::write(&s.session).unwrap();
        s.session.dirty = false;
        let mut asked = || {
            s.open_reporting(&file);
            fake::pass(&ctx, vec![], |ui| s.recovery(ui.ctx()));
            let text = fake::pass(&ctx, vec![], |ui| s.recovery(ui.ctx())).0;
            text.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(" ")
        };
        let text = asked();
        assert!(text.contains("never saved") && !text.contains("saved elsewhere since"), "{text}");
        let mut other = coppercraft_engine::session();
        for (command, params) in [("project.open", serde_json::json!({"path": file})), ("sch.sheet.add", serde_json::json!({"name": "Theirs"})), ("project.save", serde_json::json!({}))] {
            other.run(command, params).unwrap();
        }
        let text = asked();
        assert!(text.contains("saved elsewhere since"), "{text}");
        assert!(text.contains("Theirs.ccsch, Work.ccprj"), "the files are named: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The question about the work a crash left is answered with `button`; returns what it said.
    fn answer(ctx: &egui::Context, s: &mut Shell, button: &str) -> String {
        use super::super::popout::fake;
        fake::pass(ctx, vec![], |ui| s.recovery(ui.ctx()));
        let text = fake::pass(ctx, vec![], |ui| s.recovery(ui.ctx())).0;
        let at = text.iter().find(|t| t.0 == button).expect("the button").1.center();
        for events in fake::click(at) {
            fake::pass(ctx, events, |ui| s.recovery(ui.ctx()));
        }
        text.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(" ")
    }

    /// The document in front, when it has a tab and Home is not over it.
    fn in_front(s: &Shell) -> Option<(super::super::DocKind, super::super::Page)> {
        let doc = s.docs.get(s.active).filter(|_| !s.home.active && !s.pn_none_open())?;
        Some((doc.kind, doc.page))
    }

    /// #1286: a saved project opens with its tabs closed, and behind Home at start. Recover shows
    /// it; Discard leaves that as it is.
    #[test]
    fn recovering_a_saved_project_shows_it() {
        use super::super::{DocKind, Page};
        for (resuming, button) in [(false, "Recover"), (true, "Recover"), (true, "Discard")] {
            let ctx = super::super::popout::fake::context();
            let mut s = Shell::new(&ctx, None);
            let dir = std::env::temp_dir().join(format!("cc-recover-shown-{resuming}-{button}-{}", std::process::id()));
            let file = dir.join("Work.ccprj");
            std::fs::create_dir_all(&dir).unwrap();
            s.engine_now("project.save", serde_json::json!({"path": file})).unwrap();
            s.engine("sch.place.text", serde_json::json!({"sheet": 0, "at": [0, 0], "text": "Lost"})).unwrap();
            coppercraft_engine::autosave::write(&s.session).unwrap();
            s.no_project();
            s.home_show();
            s.home.resuming = resuming;
            s.open_reporting(&file);
            assert!(s.pn_none_open() && s.home.active == resuming, "the case under test");
            answer(&ctx, &mut s, button);
            let recovered = button == "Recover";
            assert_eq!(s.session.project.sheets[0].items.len(), usize::from(recovered));
            assert_eq!(in_front(&s), recovered.then_some((DocKind::Schematic, Page::Design(0))), "{button}, at start: {resuming}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// #1286: the same for a project that was never saved, and for a part open without a project.
    #[test]
    fn recovering_what_was_never_saved_shows_it() {
        use super::super::{DocKind, Page};
        for part in [false, true] {
            let ctx = super::super::popout::fake::context();
            let mut s = Shell::new(&ctx, None);
            let dir = std::env::temp_dir().join(format!("cc-recover-unsaved-{part}-{}", std::process::id()));
            let mut crashed = coppercraft_engine::session();
            crashed.unsaved_autosave = dir.join("crashed");
            let work = if part { ("part.new", serde_json::json!({"id": "LOST-1", "prefix": "U"})) } else { ("pcb.board.add", serde_json::json!({"name": "Lost"})) };
            crashed.run(work.0, work.1).unwrap();
            crashed.dirty = !part;
            coppercraft_engine::autosave::write(&crashed).unwrap();
            coppercraft_engine::autosave::let_go(&crashed);
            s.no_project();
            s.session.unsaved_autosave = dir.join("own");
            s.home_show();
            s.offer_recovery(None);
            answer(&ctx, &mut s, "Recover");
            let (kind, page) = in_front(&s).unwrap_or_else(|| panic!("nothing in front, a part: {part}"));
            assert!(if part { matches!(page, Page::Part(_)) } else { (kind, page) == (DocKind::Pcb, Page::Design(0)) }, "{part}: {page:?}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A shell on a project saved in a folder of its own, with a change not saved yet.
    fn changed(name: &str) -> (egui::Context, Shell, std::path::PathBuf) {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-save-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        s.engine_now("project.save", serde_json::json!({"path": dir.join("Work.ccprj")})).unwrap();
        s.session.run("sch.sheet.add", serde_json::json!({"name": "First"})).unwrap();
        s.jobs.wait_not_at_all();
        (ctx, s, dir)
    }

    /// Frames until the running task is over; `closing`: the window is asked to close in each.
    fn finish(ctx: &egui::Context, s: &mut Shell, closing: bool) {
        let start = std::time::Instant::now();
        while s.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the save never finished");
            let mut input = egui::RawInput::default();
            if closing {
                input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            }
            ctx.run_ui(input, |ui| {
                s.hold_close(ui.ctx());
                assert!(!s.rec.may_close, "the window closed while files were written");
                s.jobs_frame(ui.ctx());
            }).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn sheets_on_disk(dir: &std::path::Path) -> Vec<String> {
        let mut disk = coppercraft_engine::session();
        disk.run("project.open", serde_json::json!({"path": dir.join("Work.ccprj")})).unwrap();
        disk.project.sheets.iter().map(|s| s.name.clone()).collect()
    }

    /// #652: the files hold the design as it was when Save was picked, whatever comes meanwhile,
    /// and the design keeps what came.
    #[test]
    fn a_change_or_a_second_save_during_a_save_mixes_nothing() {
        let (ctx, mut s, dir) = changed("meanwhile");
        let first: Vec<String> = s.session.project.sheets.iter().map(|x| x.name.clone()).collect();
        s.dispatch("app.save");
        assert!(s.job_running(), "the window waited for the save");
        // Neither a second Save nor an edit from a menu starts while it runs.
        s.dispatch("app.save");
        s.dispatch("app.new.schematic");
        s.save_design(false, |_, _| panic!("a second save ran"));
        assert!(s.messages.last().unwrap().contains("did not start"));
        assert_eq!(s.session.project.sheets.len(), first.len());
        // One that gets past that all the same is kept, unsaved.
        s.session.run("sch.sheet.add", serde_json::json!({"name": "Later"})).unwrap();
        finish(&ctx, &mut s, false);
        assert_eq!(sheets_on_disk(&dir), first);
        assert!(s.session.dirty && s.session.project.sheets.iter().any(|x| x.name == "Later"));
        assert!(s.session.changed_on_disk().is_empty(), "the files are this window's own");
        s.dispatch("app.save");
        finish(&ctx, &mut s, false);
        assert_eq!(s.asking(), None);
        assert!(!s.session.dirty);
        assert_eq!(sheets_on_disk(&dir).last().unwrap(), "Later");
        s.session.undo();
        assert_eq!(s.session.project.sheets.len(), first.len(), "undo goes on as before");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A save has written files, and the window has not heard of it yet: the disk holds something
    /// else than what the window read, as from the first file written until the next frame.
    fn saving(s: &mut Shell) {
        s.dispatch("app.save");
        let start = std::time::Instant::now();
        while s.session.changed_on_disk().is_empty() {
            assert!(start.elapsed().as_secs() < 60, "the save wrote nothing");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(s.job_writing(), "no frame came since");
    }

    /// The window's own save is not taken for another program's: every way to save again is turned
    /// down before it looks at the disk or writes a part.
    #[test]
    fn a_save_during_a_save_does_not_ask_about_its_files() {
        use serde_json::json;
        let (ctx, mut s, dir) = changed("twice");
        let library = dir.join("Own.cclib");
        let mut part = s.session.library.get("RES-0603").unwrap().clone();
        part.id = "LOCAL-R".into();
        coppercraft_parts::cclib::merge_into(&library, [part]).unwrap();
        s.pe_open(json!({"part": "LOCAL-R", "path": library}));
        s.session.run("part.pin.set", json!({"part": "LOCAL-R", "pin": "1", "name": "IN"})).unwrap();
        let part_tab = s.docs[std::mem::take(&mut s.active)].key.clone();
        assert!(s.needs_save(&super::After::Tabs(vec![part_tab.clone()])));
        let held = std::fs::read(&library).unwrap();
        saving(&mut s);
        let ways: [(&str, fn(&mut Shell, &egui::Context)); 5] = [
            ("Save", |s, _| s.save_design(false, |_, _| panic!("a second save ran"))),
            ("Save All", |s, _| s.save_all(|_, _| panic!("a second save ran"))),
            ("Save As", |s, _| s.save_as(s.session.path.clone().unwrap())),
            ("Save, asked on closing", |s, ctx| s.guard_save(ctx)),
            ("Save, asked on closing the part's tab", |s, ctx| s.guard_save(ctx)),
        ];
        for (way, save) in ways {
            s.guard(if way.contains("tab") { super::After::Tabs(vec![part_tab.clone()]) } else { super::After::Window });
            let said = s.messages.len();
            save(&mut s, &ctx);
            assert_eq!(s.asking(), None, "{way}");
            assert!(s.rec.closing.is_some() && !s.rec.may_close, "{way}: closing still waits");
            assert!(s.messages.len() == said + 1 && s.messages.last().unwrap().contains("did not start"), "{way}");
            assert_eq!(std::fs::read(&library).unwrap(), held, "{way}: the part waits too");
        }
        s.rec.closing = None;
        finish(&ctx, &mut s, false);
        assert!(!s.session.dirty && s.session.changed_on_disk().is_empty());
        s.save_all(|_, saved| assert!(saved));
        finish(&ctx, &mut s, false);
        assert_ne!(std::fs::read(&library).unwrap(), held, "the part is saved once the other save is over");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Neither closing nor the autosave does anything with files half written.
    #[test]
    fn closing_and_autosave_wait_for_a_save_that_has_written_files() {
        let (ctx, mut s, dir) = changed("autosave");
        let file = dir.join("Work.ccprj");
        saving(&mut s);
        for i in 0..25 {
            s.session.run("sch.sheet.add", serde_json::json!({"name": format!("Later {i}")})).unwrap();
        }
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| s.background(ctx));
        assert!(coppercraft_engine::autosave::pending(&s.session, Some(&file)).is_none(), "no autosave beside a save");
        s.quit_from_os(&ctx);
        assert_eq!((s.quitting(), s.rec.may_close, s.asking()), (true, false, None));
        s.rec.closing = None;
        finish(&ctx, &mut s, false);
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| s.background(ctx));
        coppercraft_engine::autosave::let_go(&s.session);
        assert!(coppercraft_engine::autosave::pending(&s.session, Some(&file)).is_some(), "what came meanwhile is autosaved after it");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The first save of a project changed meanwhile: it still knows its file.
    #[test]
    fn a_first_save_with_a_change_meanwhile_keeps_the_place() {
        let (ctx, mut s, dir) = changed("first");
        s.session.path = None;
        s.session.see_disk();
        let file = dir.join("new").join("New.ccprj");
        s.engine_start("project.save", serde_json::json!({"path": file}));
        s.session.run("sch.sheet.add", serde_json::json!({"name": "Later"})).unwrap();
        finish(&ctx, &mut s, false);
        assert_eq!(s.session.path.as_deref(), Some(file.as_path()));
        assert!(s.session.dirty && s.session.changed_on_disk().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #652: closing the window during a save waits for its files, then closes with no question.
    #[test]
    fn closing_the_window_waits_for_the_save() {
        let (ctx, mut s, dir) = changed("closing");
        let first: Vec<String> = s.session.project.sheets.iter().map(|x| x.name.clone()).collect();
        s.dispatch("app.save");
        assert!(s.job_writing());
        finish(&ctx, &mut s, true);
        assert!(s.quitting() && !s.session.dirty);
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| s.finish_guard_if_ready(ctx));
        assert!(s.rec.may_close, "it closes once the files are written");
        assert_eq!(sheets_on_disk(&dir), first);
        // With nothing unsaved only the files being written hold it: neither a click on Close nor a
        // quit already asked for goes on.
        s.rec = Default::default();
        s.engine_start("project.save", serde_json::json!({"path": dir.join("Work.ccprj")}));
        assert!(s.job_writing() && !s.unsaved());
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        let _ = ctx.run_logic(&input, |ctx| s.hold_close(ctx));
        let held = s.quitting();
        s.guard(super::After::Window);
        s.finish_guard_if_ready(&ctx);
        assert_eq!((held, s.rec.may_close), (true, false), "the click was held, and the quit went on");
        finish(&ctx, &mut s, true);
        // The answer Save to the question goes the same way.
        let (ctx, mut s, dir2) = changed("answer");
        s.guard(super::After::Window);
        s.guard_save(&ctx);
        assert!(s.job_writing() && !s.rec.may_close);
        finish(&ctx, &mut s, false);
        assert!(s.rec.may_close && !s.session.dirty);
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(dir2));
    }

    /// #652: a save that fails says so, leaves the design changed and the window open.
    #[test]
    fn a_failed_save_says_so_and_keeps_the_changes() {
        let (ctx, mut s, dir) = changed("fails");
        // A folder where the new sheet is written before it gets its name: that cannot work.
        let blocks = ["SchDoc", "ccsch"].map(|end| dir.join(format!(".First.{end}.tmp{}", std::process::id())));
        blocks.iter().for_each(|b| std::fs::create_dir(b).unwrap());
        s.guard(super::After::Window);
        s.guard_save(&ctx);
        assert!(s.job_running());
        finish(&ctx, &mut s, false);
        assert!(s.session.dirty && !s.rec.may_close);
        // The reason itself, where it fits on the line (the words are the system's own on Windows).
        let why = s.notice.strip_prefix("Save failed: ").expect("it says the save failed");
        assert!(why == "see Messages" || s.messages.last().is_some_and(|m| m.to_string().contains(why)), "{why}");
        assert_eq!(s.rec.problem, s.messages.last().cloned(), "the question says why");
        assert!(s.rec.problem.is_some() && s.rec.closing.is_some());
        assert!(s.session.project.sheets.iter().any(|x| x.name == "First"));
        // With the way free it saves.
        blocks.iter().for_each(|b| std::fs::remove_dir(b).unwrap());
        s.guard_save(&ctx);
        finish(&ctx, &mut s, false);
        assert!(s.rec.may_close && !s.session.dirty);
        assert_eq!(sheets_on_disk(&dir).last().unwrap(), "First");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn opening_a_home_example_waits_for_unsaved_changes() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let previous = shell.session.project.name.clone();
        shell.session.dirty = true;
        shell.guard(super::After::Example(0));
        if !automated() {
            let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| shell.finish_guard_if_ready(ctx));
            assert_eq!(shell.session.project.name, previous);
            assert!(matches!(shell.rec.closing, Some(super::After::Example(0))));
        }

        shell.session.dirty = false;
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| shell.finish_guard_if_ready(ctx));
        assert_eq!(shell.session.project.name, "LED Board");
        assert!(shell.rec.closing.is_none());
    }

    #[test]
    fn opening_an_example_saves_working_library_parts_from_the_schematic() {
        use serde_json::json;

        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-example-part-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join("Working.ccprj");
        let library = dir.join("Working.cclib");
        shell.session.path = Some(project.clone());
        let mut part = shell.session.library.get("RES-0603").unwrap().clone();
        part.id = "LOCAL-R".into();
        coppercraft_parts::cclib::merge_into(&library, [part]).unwrap();

        shell.session.run("part.open", json!({"part": "LOCAL-R", "path": library})).unwrap();
        shell.session.run("part.pin.set", json!({"part": "LOCAL-R", "pin": "1", "name": "IN"})).unwrap();
        shell.session.run("project.save", json!({"path": project})).unwrap();
        assert!(!shell.session.dirty);
        assert_eq!(shell.dirty_parts().collect::<Vec<_>>(), ["LOCAL-R"]);

        shell.guard(super::After::Example(0));
        if !automated() {
            let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| shell.finish_guard_if_ready(ctx));
            assert!(matches!(shell.rec.closing, Some(super::After::Example(0))));
        }
        assert!(shell.save_all_now());
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| shell.finish_guard_if_ready(ctx));
        assert_eq!(shell.session.project.name, "LED Board");
        let saved = coppercraft_parts::cclib::load(&library).unwrap();
        assert_eq!(saved.iter().find(|part| part.id == "LOCAL-R").unwrap().symbol.pins[0].name, "IN");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Quit, Close and Open must not drop part edits that saving the project left open.
    #[test]
    fn quitting_closing_and_opening_save_part_edits() {
        use serde_json::json;

        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-quit-part-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join("Working.ccprj");
        let library = dir.join("Working.cclib");
        let mut part = shell.session.library.get("RES-0603").unwrap().clone();
        part.id = "LOCAL-R".into();
        coppercraft_parts::cclib::merge_into(&library, [part]).unwrap();

        shell.session.run("part.open", json!({"part": "LOCAL-R", "path": library})).unwrap();
        shell.session.run("part.pin.set", json!({"part": "LOCAL-R", "pin": "1", "name": "IN"})).unwrap();
        shell.session.run("project.save", json!({"path": project})).unwrap();
        assert!(!shell.session.dirty);
        for after in [super::After::Window, super::After::Close, super::After::Open(project.clone())] {
            assert!(shell.needs_save(&after), "part edits are unsaved");
        }

        assert!(shell.save_all_now());
        assert!(!shell.needs_save(&super::After::Window));
        let saved = coppercraft_parts::cclib::load(&library).unwrap();
        assert_eq!(saved.iter().find(|part| part.id == "LOCAL-R").unwrap().symbol.pins[0].name, "IN");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A new part in a project never saved has nowhere to go until the project has a file.
    /// One that cannot be saved yet keeps the question up.
    #[test]
    fn saving_before_quit_keeps_a_new_part_with_no_library() {
        use serde_json::json;

        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.run("part.new", json!({"id": "NEW-1", "prefix": "U"})).unwrap();
        shell.session.dirty = false;
        assert!(shell.needs_save(&super::After::Window));

        assert!(!shell.save_all_now(), "a part with nothing in it cannot be saved");
        assert!(shell.messages.last().unwrap().contains("NEW-1 has nothing in it yet: draw a symbol, add pins or choose a footprint first"), "{:?}", shell.messages.last());
        assert!(shell.needs_save(&super::After::Window));

        shell.session.run("part.pin.add", json!({"part": "NEW-1", "at": [0, 0], "name": "A"})).unwrap();
        assert!(shell.save_all_now());
        assert!(!shell.needs_save(&super::After::Window));
        let library = shell.session.project_lib_path().unwrap();
        assert!(coppercraft_parts::cclib::load(&library).unwrap().iter().any(|part| part.id == "NEW-1"));
    }

    /// A shell with a saved project and an unsaved edit to a library part.
    fn with_part_edit(name: &str) -> (egui::Context, Shell, std::path::PathBuf) {
        use serde_json::json;
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-replace-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let library = dir.join("parts.cclib");
        let mut part = shell.session.library.get("RES-0603").unwrap().clone();
        part.id = "LOCAL-R".into();
        coppercraft_parts::cclib::merge_into(&library, [part]).unwrap();
        shell.session.run("part.open", json!({"part": "LOCAL-R", "path": library})).unwrap();
        shell.session.run("part.pin.set", json!({"part": "LOCAL-R", "pin": "1", "name": "IN"})).unwrap();
        shell.session.run("project.save", json!({"path": dir.join("Working.ccprj")})).unwrap();
        (ctx, shell, dir)
    }

    #[test]
    fn a_new_project_asks_before_making_its_folder() {
        let (_ctx, mut shell, dir) = with_part_edit("create");
        let previous = shell.session.path.clone();
        shell.np_fill("Fresh", &dir);
        shell.np_go();
        assert!(matches!(shell.rec.closing, Some(super::After::Create)));
        assert!(!dir.join("Fresh").exists());
        assert_eq!(shell.session.path, previous);
        assert!(shell.save_all_now());
        let _ = _ctx.run_logic(&egui::RawInput::default(), |ctx| shell.finish_guard_if_ready(ctx));
        assert_eq!(shell.session.path, Some(dir.join("Fresh").join("Fresh.ccprj")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn recent_import_and_finder_ask_before_replacing_the_project() {
        let (ctx, mut shell, dir) = with_part_edit("routes");
        let previous = shell.session.path.clone();
        let other = dir.join("Other.ccprj");

        shell.home_open_recent(other.clone());
        assert!(matches!(&shell.rec.closing, Some(super::After::Open(p)) if *p == other));
        shell.rec.closing = None;

        let altium = dir.join("Board.PrjPcb");
        shell.home_import(altium.clone());
        assert!(matches!(&shell.rec.closing, Some(super::After::Import(p)) if *p == altium));
        shell.rec.closing = None;

        shell.open_from_os(&ctx, &other);
        assert!(matches!(&shell.rec.closing, Some(super::After::Open(p)) if *p == other));
        shell.rec.closing = None;

        // A library is added to the project, so there is nothing to ask.
        assert!(!shell.needs_save(&super::After::Open(dir.join("parts.cclib"))));
        assert_eq!(shell.session.path, previous);
        assert_eq!(shell.session.editing.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn native_quit_can_close_or_restore_the_window_without_painting() {
        for dirty in [false, true] {
            let ctx = egui::Context::default();
            let mut s = Shell::new(&ctx, None);
            s.session.dirty = dirty;
            let out = ctx.run_logic(&egui::RawInput::default(), |ctx| s.quit_from_os(ctx));
            let commands = &out.viewport_commands[&egui::ViewportId::ROOT];
            if dirty && !automated() {
                assert!(s.quitting() && !s.rec.may_close);
                assert!(commands.contains(&ViewportCommand::Visible(true)));
                assert!(commands.contains(&ViewportCommand::Minimized(false)));
                assert!(commands.contains(&ViewportCommand::Focus));
                assert!(!commands.contains(&ViewportCommand::Close));
            } else {
                assert!(s.rec.may_close);
                assert!(commands.contains(&ViewportCommand::Close));
            }
        }
    }

    #[test]
    fn ago_uses_singular_for_one_day_and_plural_for_many() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(super::ago(now - 40 * 3600), "1 day ago");
        assert_eq!(super::ago(now - 72 * 3600), "3 days ago");
    }
}
