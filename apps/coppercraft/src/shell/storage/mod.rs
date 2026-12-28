//! History: the project's revisions, change orders and releases in one history, and what
//! the one picked changed. Everything it does to the repository is a `vcs.*` command.

mod detail;
pub mod history;
mod popups;
#[cfg(test)]
mod tests;

use super::Shell;
use super::dialog::Kept;
use super::panel_parts::{self as parts, CONTROL};
use super::panel_rows::{NOTE, ROW, TEXT, line_text, warn_ink};
use super::prop_rows::entry;
use coppercraft_model::Shared;
use coppercraft_model::change_order::ChangeOrder;
use egui::{Align, Color32, FontId, Layout, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use history::{Kind, Pick, Reader, Row, count, today};
use jiff::civil::Date;
use popups::Open;
use serde_json::json;
use solidcraft_theme::Tokens;

/// From these widths the toolbar is on one line, and what is picked is beside the list.
const ONE_LINE: f32 = 900.0;
const BESIDE: f32 = 760.0;

/// What the listed rows are made of: the history's revision, the change orders, the day (for
/// "Today"), the chip and the search text.
type Of = (u64, Shared<Vec<ChangeOrder>>, Date, Kind, String);

/// The rows that show, and how many there are of each kind.
#[derive(Default)]
struct Listed {
    rows: Vec<Row>,
    counts: [usize; 4],
}

#[derive(Default)]
pub struct State {
    pub history: Reader,
    chip: Kind,
    find: String,
    picked: Option<Pick>,
    listed: Kept<Of, Listed>,
    detail: detail::State,
    /// The files a pull stopped on, each with the objects that changed on both sides.
    conflicts: Vec<(String, Vec<String>)>,
    popup: Option<Open>,
    /// Why the open window's command was refused.
    problem: Option<String>,
}

const KINDS: [(Kind, &str); 4] = [(Kind::All, "All"), (Kind::Revision, "Revisions"), (Kind::Order, "Change orders"), (Kind::Release, "Releases")];

fn list(h: Option<&history::History>, of: &Of) -> Listed {
    let all = history::rows(h, &of.1, of.2);
    let counts = KINDS.map(|(k, _)| all.iter().filter(|r| history::shown(r, k, "")).count());
    Listed { rows: all.into_iter().filter(|r| history::shown(r, of.3, &of.4)).collect(), counts }
}

/// The pill that says what a line is: its text's colour and what is behind it.
fn pill_ink(kind: Kind) -> (&'static str, Color32, Color32) {
    let t = Tokens::get();
    let (name, dark, behind, light) = match kind {
        Kind::Order => ("Change order", Color32::from_rgb(0xA9, 0xC8, 0xFF), Color32::from_rgb(0x2B, 0x3D, 0x63), Tokens::light().accent),
        Kind::Release => ("Release", warn_ink(&t), Color32::from_rgb(0x4A, 0x3A, 0x20), warn_ink(&t)),
        _ => ("Revision", Color32::from_rgb(0x7F, 0xD0, 0xA0), Color32::from_rgb(0x23, 0x42, 0x3A), t.form_success),
    };
    if solidcraft_theme::is_dark() { (name, dark, behind) } else { (name, light, light.gamma_multiply(0.15)) }
}

fn pill(ui: &Ui, left: f32, y: f32, kind: Kind, faded: bool) {
    let (name, ink, behind) = pill_ink(kind);
    let fade = if faded { 0.5 } else { 1.0 };
    let text = ui.painter().layout_no_wrap(name.into(), FontId::proportional(NOTE), ink.gamma_multiply(fade));
    let r = Rect::from_min_size(pos2(left, y - 7.5), vec2(text.size().x + 12.0, 15.0));
    ui.painter().rect_filled(r, 7.5, behind.gamma_multiply(fade));
    ui.painter().galley(pos2(r.left() + 6.0, y - text.size().y / 2.0), text, ink);
}

impl Shell {
    /// Keep the history up to date while a panel that shows it is drawn.
    pub(super) fn store_poll(&mut self, ctx: &egui::Context) {
        let saves = self.session.document_change_revision().1;
        self.store.history.poll(ctx, self.session.path.as_deref(), saves);
    }

    /// A command changed the repository, or may have.
    fn store_changed(&mut self) {
        self.store.history.changed();
        self.pn.marks.git_changed();
    }

    /// Every change order, for View All Change Orders.
    pub(super) fn store_show_orders(&mut self) {
        (self.store.chip, self.store.picked) = (Kind::Order, None);
        self.store.find.clear();
        self.show_panel("view.panel.storage_manager");
    }

    /// Project > Version Control and Project > Release Project: History opens, with the
    /// window that asks for the message, name or address.
    pub(super) fn vc_command(&mut self, command: &str) -> bool {
        let item = if command == "project.release_project" { "release" } else { command.strip_prefix("project.version_control.").unwrap_or("") };
        if !matches!(item, "commit" | "show_history" | "push" | "pull" | "set_remote" | "release") {
            return false;
        }
        self.show_panel("view.panel.storage_manager");
        if self.session.path.is_none() {
            self.messages.push("save the project first (File > Save): revisions and the remote belong to its folder".into());
            return true;
        }
        match item {
            "commit" => self.store_open(Open::Revision { message: String::new() }),
            "release" => self.store_open(Open::Release { name: String::new(), notes: String::new() }),
            "push" => self.store_sync("vcs.push"),
            "pull" => self.store_sync("vcs.pull"),
            "set_remote" => self.store_ask_remote(None),
            _ => {}
        }
        true
    }

    /// Push or Pull, first asking where to if that is not known.
    fn store_sync(&mut self, id: &'static str) {
        // Without an address this only reads it.
        let known = match self.store.history.get() {
            Some(h) => h.remote.is_some(),
            None => self.session.run("vcs.remote.set", json!({})).is_ok_and(|v| v["url"].as_str().is_some_and(|u| !u.is_empty())),
        };
        if known {
            self.store_run(id, json!({}), None);
        } else {
            self.store_ask_remote(Some(id));
        }
    }

    pub(super) fn store_panel(&mut self, ui: &mut Ui) {
        self.store_poll(ui.ctx());
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.add_space(4.0);
        let of: Of = (self.store.history.revision, self.session.project.change_orders.clone(), today(), self.store.chip, self.store.find.clone());
        // Taken out so that the shell can be borrowed while its rows are drawn.
        let mut listed = std::mem::take(&mut self.store.listed);
        let history = self.store.history.get().cloned();
        let now = listed.get(of.clone(), || list(history.as_deref(), &of));
        self.store_toolbar(ui, now.counts);
        self.store_notes(ui);
        self.store_body(ui, &now.rows, history.as_deref(), of.2);
        self.store.listed = listed;
    }

    fn store_toolbar(&mut self, ui: &mut Ui, counts: [usize; 4]) {
        if ui.available_width() >= ONE_LINE {
            ui.horizontal(|ui| {
                self.store_chips(ui, counts);
                self.store_find(ui, 154.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.store.history.get().is_some() {
                        self.store_buttons(ui, true);
                        let room = Rect::from_min_max(ui.max_rect().min, pos2(ui.cursor().right() - 4.0, ui.max_rect().bottom()));
                        line_text(ui, room.with_min_x(ui.min_rect().left().min(room.left())), Align::Max, &self.store_status(), FontId::proportional(NOTE), Tokens::get().form_dim);
                    }
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| self.store_chips(ui, counts));
            self.store_find(ui, ui.available_width() - 4.0);
            if self.store.history.get().is_some() {
                ui.horizontal_wrapped(|ui| self.store_buttons(ui, false));
                parts::dim(ui, &self.store_status());
            }
        }
    }

    fn store_chips(&mut self, ui: &mut Ui, counts: [usize; 4]) {
        for ((kind, name), n) in KINDS.into_iter().zip(counts) {
            if parts::chip(ui, name, Some(n), "", self.store.chip == kind) {
                self.store.chip = kind;
            }
        }
    }

    fn store_find(&mut self, ui: &mut Ui, width: f32) {
        entry(ui, vec2(width, CONTROL), &mut self.store.find, "Search history", false);
    }

    /// `back`: they are laid out from the right.
    fn store_buttons(&mut self, ui: &mut Ui, back: bool) {
        for i in 0..4 {
            match if back { 3 - i } else { i } {
                0 => {
                    if parts::button(ui, "Pull", "Get the shared copy's revisions and merge them, part by part").clicked() {
                        self.store_sync("vcs.pull");
                    }
                }
                1 => {
                    if parts::button(ui, "Push", "Send your revisions to the shared copy. Only what is saved in a revision goes.").clicked() {
                        self.store_sync("vcs.push");
                    }
                }
                2 => {
                    if parts::button(ui, "New release", "Check the design, make its fab files and save them as a revision with a name").clicked() {
                        self.store_open(Open::Release { name: String::new(), notes: String::new() });
                    }
                }
                _ => {
                    if parts::main_button(ui, "Save revision", "Save the project and record its files as a revision", 90.0) {
                        self.store_open(Open::Revision { message: String::new() });
                    }
                }
            }
        }
    }

    /// "Branch main, 2 files not saved in a revision".
    fn store_status(&self) -> String {
        let Some(h) = self.store.history.get() else { return String::new() };
        let state = match h.changes.len() {
            0 if self.session.dirty => "changes not saved".to_string(),
            0 => "all saved in a revision".into(),
            n => format!("{} not saved in a revision", count(n, "file")),
        };
        if h.branch.is_empty() { state } else { format!("Branch {}, {state}", h.branch) }
    }

    /// Why there are no revisions, and what a pull stopped on.
    fn store_notes(&mut self, ui: &mut Ui) {
        if self.session.path.is_none() {
            parts::dim(ui, "Save the project to keep its revisions.");
        } else if let Some(Err(why)) = &self.store.history.now {
            let no_repo = why.contains("is not in a git repository yet");
            parts::dim(ui, if no_repo { "This project has no history yet." } else { why });
            if parts::button(ui, "Start version control", "Make this folder a git repository so every revision you save is kept").clicked() && self.engine("vcs.init", json!({})).is_some() {
                self.store_changed();
            }
        }
        if self.store.conflicts.is_empty() {
            return;
        }
        let t = Tokens::get();
        let mut prefer = None;
        egui::Frame::NONE.fill(t.error.gamma_multiply(0.16)).corner_radius(6).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(egui::RichText::new("Pull stopped: these changed on both sides. Nothing was changed here.").size(TEXT)).wrap());
            for (file, objects) in &self.store.conflicts {
                parts::dim(ui, &format!("{file}: {}", objects.join(", ")));
            }
            ui.horizontal_wrapped(|ui| {
                for (name, tip, side) in [("Keep Mine", "Pull again, keeping your version of each of these", "ours"), ("Take Theirs", "Pull again, taking the shared copy's version of each of these", "theirs"), ("Dismiss", "Leave both as they are", "")] {
                    if parts::button(ui, name, tip).clicked() {
                        prefer = Some(side);
                    }
                }
            });
        });
        if let Some(side) = prefer {
            self.store.conflicts.clear();
            if !side.is_empty() {
                self.store_run("vcs.pull", json!({"prefer": side}), None);
            }
        }
    }

    fn store_body(&mut self, ui: &mut Ui, rows: &[Row], history: Option<&history::History>, today: Date) {
        let reading = self.session.path.is_some() && self.store.history.now.is_none();
        if rows.is_empty() {
            let (title, text) = match self.store.chip {
                _ if reading => ("", "Reading the history..."),
                _ if !self.store.find.is_empty() => ("Nothing found", "No line of the history has these words."),
                Kind::Order => ("No change orders", "Design > Update PCB lists its changes here once they are made."),
                Kind::Release => ("No releases", "New release makes the fab files and keeps them with a name."),
                _ => ("No history yet", "Revisions, change orders and releases are listed here."),
            };
            return parts::empty(ui, title, text, |_| {});
        }
        // Something is always picked, the newest to begin with: that is known once git is read.
        if !reading && !self.store.picked.as_ref().is_some_and(|p| rows.iter().any(|r| r.pick == *p)) {
            self.store.picked = Some(rows[0].pick.clone());
        }
        let wide = ui.available_width();
        let height = parts::height_left(ui, 200.0);
        if wide < BESIDE {
            self.store_list(ui, (ROW * (rows.len() + 1) as f32 + 2.0).min((height * 0.55).max(120.0)), rows);
            parts::rule(ui);
            return self.store_detail(ui, history, today);
        }
        let (all, _) = ui.allocate_exact_size(vec2(wide, height), Sense::hover());
        let split = all.left() + (wide * 0.555).floor();
        ui.painter().vline(split, all.y_range(), Stroke::new(1.0, Tokens::get().dialog_rule));
        let mut left = ui.new_child(UiBuilder::new().max_rect(all.with_max_x(split - 6.0)));
        self.store_list(&mut left, height, rows);
        let mut right = ui.new_child(UiBuilder::new().max_rect(all.with_min_x(split + 10.0)));
        egui::ScrollArea::vertical().id_salt("storage detail").auto_shrink([false, false]).show(&mut right, |ui| {
            ui.set_max_width(ui.available_width() - 6.0);
            self.store_detail(ui, history, today);
        });
    }

    fn store_list(&mut self, ui: &mut Ui, height: f32, rows: &[Row]) {
        let col = |title, width| parts::Col { title, width, right: false };
        let wide = ui.available_width();
        let all = [col("Kind", 82.0), col("What happened", 0.0), col("Size", 74.0), col("Who", 72.0), col("When", 88.0), col("ID", 48.0)];
        let few = [col("Kind", 78.0), col("What happened", 0.0), col("When", 88.0)];
        let narrow = wide < 520.0;
        let dim = Tokens::get().form_dim;
        let picked = self.store.picked.as_ref();
        let table = parts::Table {
            id: "storage history",
            cols: if narrow { &few } else { &all },
            rows: rows.len(),
            tip: "",
            selected: |i: usize| picked == Some(&rows[i].pick),
            cell: |i: usize, c| {
                let r = &rows[i];
                match (c, narrow) {
                    (0, _) => pill_ink(r.pick.kind()).0,
                    (1, _) => &r.what,
                    (2, true) | (4, _) => &r.when,
                    (2, _) => &r.size,
                    (3, _) => &r.who,
                    _ => &r.id,
                }
                .to_string()
            },
        };
        // The first column's words are there for a screen reader: the pill is drawn over them.
        let ink = |i: usize, c: usize| if c == 0 { Some(Color32::TRANSPARENT) } else { rows[i].undone.then_some(dim) };
        let mut row = |ui: &mut Ui, i: usize, r: &egui::Response| {
            let line = &rows[i];
            pill(ui, r.rect.left() + 4.0, r.rect.center().y, line.pick.kind(), line.undone);
            r.clone().on_hover_ui(|ui| {
                ui.label(&line.what);
                ui.label(format!("{}, {}, {}, {}", line.id, line.size, line.who, line.when));
            });
        };
        let done = table.show_more(ui, height, None, parts::More { ink: Some(&ink), row: Some(&mut row), ..Default::default() });
        if let Some((i, _)) = done.picked {
            self.store.picked = Some(rows[i].pick.clone());
        }
    }
}
