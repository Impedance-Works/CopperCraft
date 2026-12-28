//! History's small windows: Save Revision, New Release and Set Remote.

use super::history::count;
use crate::shell::Shell;
use crate::shell::dialog::{Part, Popup, Size, button, field, keep_focus, main_button, problem};
use coppercraft_vcs::FileStatus;
use serde_json::json;
use solidcraft_theme::Tokens;

/// The window that is open, with what is typed in it.
pub enum Open {
    Revision { message: String },
    Release { name: String, notes: String },
    /// `then` is the Push or Pull that asked for the address.
    Remote { url: String, then: Option<&'static str> },
}

/// The most changed files Save Revision lists.
const FILES: usize = 12;

impl Open {
    /// What the window does, and whether it can yet.
    fn action(&self) -> (&'static str, bool) {
        match self {
            Open::Revision { message } => ("Save Revision", !message.trim().is_empty()),
            Open::Release { name, .. } => ("Make Release", !name.trim().is_empty()),
            Open::Remote { url, then: None } => (if url.trim().is_empty() { "Remove Remote" } else { "Set Remote" }, true),
            Open::Remote { url, then: Some("vcs.pull") } => ("Set and Pull", !url.trim().is_empty()),
            Open::Remote { url, .. } => ("Set and Push", !url.trim().is_empty()),
        }
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(Tokens::get().form_dim)).wrap());
}

/// A labelled line to type in; `first` gets the keyboard when the window opens.
fn typed(ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str, first: bool) {
    ui.label(label);
    let wide = ui.available_width() - 18.0;
    let r = field(ui, text, wide);
    if text.is_empty() {
        ui.painter().text(r.rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, hint, egui::FontId::proportional(13.0), Tokens::get().form_dim);
    }
    if first {
        keep_focus(ui, &r);
    }
    ui.add_space(4.0);
}

impl Shell {
    pub(super) fn store_ask_remote(&mut self, then: Option<&'static str>) {
        let url = self.store.history.get().and_then(|h| h.remote.clone()).unwrap_or_default();
        self.store_open(Open::Remote { url, then });
    }

    pub(super) fn store_open(&mut self, window: Open) {
        (self.store.popup, self.store.problem) = (Some(window), None);
    }

    /// Open a window again with what was typed, and why it was refused.
    fn store_refused(&mut self, window: Option<Open>) {
        self.store.popup = window;
        self.store.problem = self.messages.last().cloned();
    }

    /// Draw the open window, if any, and do what its button says.
    pub(in crate::shell) fn store_windows(&mut self, ctx: &egui::Context) {
        let Some(mut open) = self.store.popup.take() else { return };
        let title = match &open {
            Open::Revision { .. } => "Save Revision",
            Open::Release { .. } => "New Release",
            Open::Remote { .. } => "Set Remote",
        };
        let history = self.store.history.get().cloned();
        let unsaved = self.session.dirty;
        let (mut go, mut cancel) = (false, false);
        let shown = Popup { id: "store", title, subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => match &mut open {
                Open::Revision { message } => {
                    typed(ui, "What changed", message, "Bigger decoupling capacitors", true);
                    if unsaved {
                        note(ui, "The project is saved first.");
                    }
                    let files = history.as_ref().map_or(&[][..], |h| &h.changes[..]);
                    note(ui, &match files.len() {
                        0 if unsaved => "No file on disk differs from the last revision yet.".to_string(),
                        0 => "Nothing changed since the last revision.".to_string(),
                        n => format!("{} changed since the last revision:", count(n, "file")),
                    });
                    for f in files.iter().take(FILES) {
                        let how = match f.status {
                            FileStatus::Added => "new",
                            FileStatus::Modified => "changed",
                            FileStatus::Deleted => "deleted",
                        };
                        ui.add(egui::Label::new(format!("{}  ({how})", f.path)).truncate());
                    }
                    if files.len() > FILES {
                        note(ui, &format!("and {} more", files.len() - FILES));
                    }
                }
                Open::Release { name, notes } => {
                    typed(ui, "Name", name, "v1.0", true);
                    typed(ui, "Notes (optional)", notes, "First order", false);
                    note(ui, "Checks that the design is ready, runs the export set into Project Outputs, and saves those files as a revision with this name. Save your own changes as a revision first.");
                }
                Open::Remote { url, then } => {
                    typed(ui, "Address", url, "git@server:team/board.git, https://... or a folder", true);
                    note(ui, if then.is_some() { "Where the shared copy of this project is kept. It is asked for once." } else { "Where Push and Pull keep the shared copy of this project. Empty removes it." });
                }
            },
            Part::Buttons => {
                let (text, can) = open.action();
                go |= main_button(ui, text, can).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {
                if let Some(why) = &self.store.problem {
                    problem(ui, why);
                }
            }
        });
        if !(go || shown.enter && open.action().1) {
            self.store.popup = (!shown.close && !cancel).then_some(open);
            return;
        }
        match &open {
            Open::Revision { message } => self.store_run("vcs.commit", json!({"message": message.trim()}), Some(open)),
            Open::Release { name, notes } => {
                let mut params = json!({"name": name.trim()});
                if !notes.trim().is_empty() {
                    params["notes"] = json!(notes.trim());
                }
                self.store_run("vcs.release", params, Some(open));
            }
            Open::Remote { url, then } => {
                let then = *then;
                if self.engine("vcs.remote.set", json!({"url": url.trim()})).is_none() {
                    return self.store_refused(Some(open));
                }
                self.store_changed();
                if let Some(id) = then {
                    self.store_run(id, json!({}), None);
                }
            }
        }
    }

    /// Run a command that changes the repository. If it is refused, `again` opens again with what
    /// was typed; why is in Messages.
    pub(super) fn store_run(&mut self, id: &'static str, params: serde_json::Value, again: Option<Open>) {
        self.engine_job(id, params, move |shell, done| {
            if done.is_none() {
                shell.store_refused(again);
            }
            if id == "vcs.pull" && let Some(v) = &done {
                shell.store.conflicts = conflicts(v);
            }
            shell.store_changed();
        });
    }
}

/// The files a pull stopped on, each with the objects that changed on both sides.
fn conflicts(v: &serde_json::Value) -> Vec<(String, Vec<String>)> {
    let list = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    list(&v["conflicts"]).iter().map(|c| (c["path"].as_str().unwrap_or("?").to_string(), list(&c["objects"]).iter().filter_map(|o| o.as_str().map(String::from)).collect())).collect()
}
