//! Library editing around the part editor's document tabs (panels/partedit.rs), shared by its
//! symbol and footprint sides: opening a part at the right tab, and what happens after a save.
//! A library "document" here is a part open in `Session::editing`, or a footprint open there on
//! its own (footprint_tools.rs).
//!
//! The footprint side, as Altium's PCB library editor: File > New > Library > PCB Library, Edit
//! Footprint on a board component or a footprint double-clicked in Components, the PCB chords in
//! a footprint tab (P,P pad, P,L line, P,A arc, E,F,C / E,F,1 / E,F,L Set Reference), Tab while
//! placing, and Update From Library for placed copies after a save.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::footprint_tools::save::Then;
use super::{DocKind, Fit, Shell, prop_rows as rows, tools::Tool};
use coppercraft_engine::commands::{footprint, libupdate::{part_to_edit, placed_symbols, saved_users}, part_fp};
use coppercraft_model::geom::{Coord, Point, pt};
use egui::{RichText, Ui, vec2};
use solidcraft_theme::Tokens;
use serde_json::json;

/// What a save offers to bring up to date.
#[derive(Clone)]
struct Prompt {
    /// The saved library part (None: a footprint saved on its own), and the footprint's name.
    part: Option<String>,
    footprint: String,
    /// The board parts to update (board, designator).
    placed: Vec<(usize, String)>,
    /// The schematic components placed from a saved part.
    symbols: Vec<String>,
    /// Parts with a footprint of that name that come from another library part, so stay as they are.
    others: Vec<String>,
}

impl Prompt {
    /// What was saved, as in "the saved part X".
    fn saved(&self) -> String {
        self.part.as_ref().map_or_else(|| format!("footprint {}", self.footprint), |p| format!("part {p}"))
    }

    /// The components a save offers to update, once each.
    fn names(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.placed.iter().map(|p| p.1.as_str()).chain(self.symbols.iter().map(String::as_str)).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Whether that is all of them.
    fn scope(&self) -> String {
        let base = match &self.part {
            Some(p) if !self.symbols.is_empty() => format!("every placed copy of {p}"),
            _ => format!("every part on the board with footprint {}", self.footprint),
        };
        match self.others.is_empty() {
            true => base,
            false => format!("{base}; {} come from another library part and stay as they are", self.others.join(", ")),
        }
    }
}

#[derive(Clone)]
enum BoardMenu {
    Component(usize, String),
    Pour,
    /// Anything else, and bare board.
    Plain,
    /// A length tuning pattern of a board.
    Pattern(usize, u64),
}

/// A part, its footprint and when its library file was written.
type SharedKey = (String, String, Option<std::time::SystemTime>);

/// What is to happen once a save is through.
type Pending = Box<dyn FnOnce(&mut Shell)>;

#[derive(Default)]
pub(super) struct State {
    /// Set Reference > Location: the next click on the footprint becomes its origin.
    origin_pick: bool,
    /// After a save: the placed parts to bring up to date.
    prompt: Option<Prompt>,
    /// Parts sharing a footprint in its library, by (part, footprint, library file time).
    shared: Option<(SharedKey, Vec<String>)>,
    /// What the canvas menu opened on: a board component or polygon pour.
    menu: Option<BoardMenu>,
    /// Tab while placing: Properties puts the keyboard in its first field.
    focus: bool,
    /// What to do after the save that waits for the shared-footprint question.
    pending: Option<Pending>,
    /// A footprint tab is in front, so the current layer is the footprint's.
    on_footprint: bool,
    /// The current layer of the side not in front: the boards', or the footprints'.
    other_layer: Option<coppercraft_model::pcb::Layer>,
}

fn mm(c: Coord) -> String {
    format!("{}mm", (c as f64 / 1e3).round() / 1e3)
}

/// Set Reference's menu commands (E,F,1 / E,F,C / E,F,L).
const SET_REFERENCE: [&str; 3] = ["edit.set_reference.pin1", "edit.set_reference.center", "edit.set_reference.location"];

/// Starts Edit Footprint's status lines; opening a part takes them off again.
const EDIT_FOOTPRINT: &str = "Edit Footprint";

impl Shell {
    /// Show the open part `id` at its symbol (Schematic) or footprint (Pcb) tab.
    pub(super) fn lib_show(&mut self, id: &str, kind: DocKind) {
        self.rebuild_docs();
        let Some(i) = self.session.editing.iter().position(|p| p.id.eq_ignore_ascii_case(id)) else { return };
        let Some(d) = self.docs.iter().position(|d| d.page.part() == Some(i) && d.kind == kind) else { return };
        self.action_succeeded_for(EDIT_FOOTPRINT);
        self.active = d;
        self.home.active = false;
        if kind == DocKind::Pcb {
            self.fp_default_layer();
        }
        self.tool = Tool::Select;
        self.pn.pe = Default::default();
        self.docs[d].fit = Some(Fit::Objects);
        self.ld.origin_pick = false;
        self.show_panel("view.panel.properties");
    }

    /// Open `id` at its symbol or footprint tab: the open copy if there is one, else from the library.
    pub(super) fn lib_open_part(&mut self, id: &str, kind: DocKind) {
        let open = if self.session.editing.iter().any(|p| p.id == id) {
            Some(id.to_string())
        } else {
            let v = self.engine("part.open", json!({"part": id}));
            if let Some(note) = v.as_ref().and_then(|v| v["note"].as_str()) {
                self.messages.push(note.to_string());
            }
            v.and_then(|v| v["part"].as_str().map(str::to_string))
        };
        if let Some(open) = open {
            if let Some(key) = self.session.editing.iter().find(|p| p.id == open).map(|p| p.key()) {
                self.closed_part_tabs.retain(|(hidden, k)| *hidden != key || *k != kind);
            }
            self.lib_show(&open, kind);
        }
    }

    /// Open the footprint library part `id` links to, or the part at its own footprint tab (a
    /// built-in opens as an editable copy).
    pub(super) fn lib_edit_footprint(&mut self, id: &str) {
        if self.fp_open_linked(id) {
            return;
        }
        // An open part may be in no library yet.
        if self.session.editing.iter().any(|p| p.id == id) {
            return self.lib_open_part(id, DocKind::Pcb);
        }
        if let Some(v) = self.engine("part.open", json!({"part": id}))
            && let Some(open) = v["part"].as_str()
        {
            let open = open.to_string();
            self.lib_show(&open, DocKind::Pcb);
            if v["copy"] == true {
                self.messages.push(format!("{id} is a built-in part, so its footprint opens as the copy {open}; Save puts it in the project's library"));
            } else if let Some(note) = v["note"].as_str() {
                self.messages.push(note.to_string());
            }
        }
    }

    /// The board parts selected, by (board, designator): a pad or text of a part counts as its part.
    fn selected_parts(&self) -> Vec<(usize, String)> {
        let mut seen: Vec<(usize, u64)> = vec![];
        let mut out = vec![];
        for s in &self.session.selection {
            let (board, id) = match *s {
                coppercraft_engine::Sel::Board { board, id } | coppercraft_engine::Sel::Part { board, id, .. } => (board, id),
                _ => continue,
            };
            if seen.contains(&(board, id)) {
                continue;
            }
            if let Some(c) = self.session.project.boards.get(board).and_then(|b| b.components.iter().find(|c| c.id.0 == id)) {
                seen.push((board, id));
                out.push((board, c.designator.clone()));
            }
        }
        out
    }

    /// Boards and footprints each keep their own current layer: swap them when the tab in front
    /// goes from one to the other. A first footprint starts on the top silkscreen, where its outline is drawn.
    pub(super) fn fp_own_layer(&mut self) {
        let here = self.in_part_tab() && self.kind() == DocKind::Pcb;
        if here == self.ld.on_footprint {
            return;
        }
        self.ld.on_footprint = here;
        let now = self.layers.get(self.active_layer).map(|l| l.id);
        let back = std::mem::replace(&mut self.ld.other_layer, now).or(here.then_some(coppercraft_model::pcb::Layer::TopOverlay));
        if let Some(i) = back.and_then(|id| self.layers.iter().position(|l| l.id == id)) {
            self.active_layer = i;
        }
    }

    /// Edit Footprint on a board component: the one a right-click menu came from, or the whole
    /// selection when that one is in it, or there was no right-click.
    fn lib_edit_component(&mut self, from_menu: Option<(usize, String)>) {
        let mut selected = self.selected_parts();
        if let Some(from) = from_menu.filter(|from| !selected.contains(from)) {
            selected = vec![from];
        }
        let parts: Vec<(usize, String, String)> = selected.iter().filter_map(|(board, d)| {
            let c = self.session.project.boards.get(*board)?.components.iter().find(|c| c.designator == *d)?;
            Some((*board, d.clone(), c.footprint.name.clone()))
        }).collect();
        let same_footprint = parts.len() > 1 && parts.iter().all(|p| p.2.eq_ignore_ascii_case(&parts[0].2));
        let Some((board, d)) = selected.first().cloned() else {
            let line = format!("{EDIT_FOOTPRINT}: select a component on the board first (or right-click it)");
            self.notice_action(line.clone());
            self.messages.push(line);
            return;
        };
        if selected.len() > 1 && !same_footprint {
            let list = parts.iter().map(|(_, d, f)| format!("{d} ({f})")).collect::<Vec<_>>().join(", ");
            self.transfer_failed(EDIT_FOOTPRINT, &format!("{list} use different footprints: select one part, or parts that share a footprint"));
            return;
        }
        match part_to_edit(&self.session, board, &d) {
            Ok(id) => self.lib_edit_footprint(&id),
            Err(_) if same_footprint => {
                let name = parts.first().map(|p| p.2.clone()).unwrap_or_default();
                match self.engine("footprint.open", json!({"footprint": name})) {
                    Some(v) => {
                        let id = v["part"].as_str().unwrap_or_default().to_string();
                        if let Some(note) = v["note"].as_str() {
                            self.messages.push(note.to_string());
                        }
                        self.lib_show(&id, DocKind::Pcb);
                    }
                    None => self.notice_error(EDIT_FOOTPRINT, format!("{EDIT_FOOTPRINT} failed: see Messages")),
                }
            }
            Err(e) => self.transfer_failed(EDIT_FOOTPRINT, &e.to_string()),
        }
    }

    /// Save the open part, offer to bring its placed copies up to date, then `then`, saved or not.
    /// When the shared-footprint question comes first, `then` waits for its answer.
    pub(super) fn lib_save(&mut self, id: &str, then: impl FnOnce(&mut Shell) + 'static) {
        let part = id.to_string();
        let save = move |shell: &mut Shell| {
            if shell.fp_ask_first([&part], Then::Save) {
                shell.ld.pending = Some(Box::new(then));
                return;
            }
            shell.lib_save_now(&part);
            then(shell);
        };
        // A new part in an unsaved project has nowhere to go: ask where the project goes, then save.
        if self.session.path.is_none() && !self.session.part_files.contains_key(id) {
            let name = footprint::bare(id);
            self.messages.push(format!("{name} is kept in the project's library, so first choose where to save the project"));
            let unsaved = format!("{name} is not saved: the project needs a place first (Save again to choose one)");
            return self.save_design(false, |shell, saved| if saved { save(shell) } else { shell.messages.push(unsaved) });
        }
        save(self);
    }

    /// The shared-footprint question was answered: do what waited for the save, or drop it when
    /// the save was cancelled.
    pub(super) fn lib_save_answered(&mut self, saved: bool) {
        if let Some(then) = self.ld.pending.take().filter(|_| saved) {
            then(self);
        }
    }

    /// Save it with no question. False when it is refused.
    pub(super) fn lib_save_now(&mut self, id: &str) -> bool {
        self.engine("part.save", json!({"part": id})).inspect(|v| self.lib_saved(id, v)).is_some()
    }

    /// After part `id` was saved: say which others took its footprint too, and offer it to the
    /// placed ones. `v` is the answer of part.save.
    pub(super) fn lib_saved(&mut self, id: &str, v: &serde_json::Value) {
        let fp = v["footprint"].as_str().unwrap_or_default().to_string();
        let ids: Vec<&str> = ["shared_updated", "parts_updated"].iter().filter_map(|k| v[k].as_array()).flatten().filter_map(|x| x.as_str()).collect();
        if !ids.is_empty() {
            self.messages.push(format!("Footprint {fp} is shared, so {} took the saved copy too; they are unverified until checked against their datasheets", ids.join(", ")));
        }
        let part = (!footprint::is_footprint(id)).then(|| id.to_string());
        // Each component then takes it from its own part, so parts from another library keep theirs.
        let placed = if part.is_some() { saved_users(&self.session, id) } else { part_fp::placed(&self.session, &fp) };
        let symbols = if part.is_some() { placed_symbols(&self.session, id) } else { vec![] };
        let others = part_fp::placed(&self.session, &fp).into_iter().filter(|p| !placed.contains(p)).map(|p| p.1).collect();
        let prompt = (!placed.is_empty() || !symbols.is_empty()).then_some(Prompt { part, footprint: fp, placed, symbols, others });
        if let Some(p) = &prompt {
            self.messages.push(format!("Update From Library gives {} the saved {} ({})", p.names().join(", "), p.saved(), p.scope()));
        }
        self.ld.prompt = prompt;
    }

    /// Update From Library for the parts the last save offered: the change order that gives them
    /// the saved part's symbol and footprint.
    fn lib_update_placed(&mut self) {
        let Some(p) = self.ld.prompt.take() else { return };
        let job = match p.part {
            Some(part) => super::update_symbols::Job::Saved { part, symbols: p.symbols, placed: p.placed },
            None => super::update_symbols::Job::Footprints { part: None, placed: p.placed },
        };
        self.open_eco_library(job);
    }

    /// The library editor's commands, run before the part editor's own (pe_command). True when handled.
    pub(super) fn lib_command(&mut self, command: &str) -> bool {
        match command {
            // File > New > Library > PCB Library: a new footprint in the project's .cclib.
            "app.new.library.pcb_library" | "project.add_new_to_project.pcb_library" => {
                self.fp_new(None);
                return true;
            }
            "app.library.add_existing" => {
                self.lib_add_dialog();
                return true;
            }
            // Dev hook for the dialog's answer: `app.library.add_existing:/path/team.cclib`.
            c if c.starts_with("app.library.add_existing:") => {
                self.lib_add(std::path::Path::new(&c["app.library.add_existing:".len()..]));
                return true;
            }
            "sch.design.add_remove_library" => {
                self.pn.libs_open = true;
                return true;
            }
            "pcb.edit_footprint" => {
                self.lib_edit_component(None);
                return true;
            }
            "part.update_placed" => {
                self.lib_update_placed();
                return true;
            }
            "part.update_placed.skip" => {
                self.ld.prompt = None;
                return true;
            }
            c if c.starts_with("part.edit_footprint:") => {
                self.lib_edit_footprint(&c["part.edit_footprint:".len()..]);
                return true;
            }
            _ => {}
        }
        let Some((part, symbol)) = self.pe_active() else {
            if SET_REFERENCE.contains(&command) {
                self.messages.push("Set Reference moves a footprint's origin: open the footprint first (right-click a component > Edit Footprint, or File > New > Library > PCB Library)".into());
                return true;
            }
            if command == "pcb.place.pad_array" && self.board_index().is_none() {
                self.messages.push("Pad Array places a row of pads in a footprint: open one first (right-click a component > Edit Footprint, or File > New > Library > PCB Library)".into());
                return true;
            }
            if command.starts_with("part.tool.") || command.starts_with("part.unit.") || command.starts_with("schlib.place.") {
                self.messages.push("The library editor tools work in a symbol or footprint tab: open a part first (File > New > Library, or right-click a component > Edit Footprint)".into());
                return true;
            }
            if command == "part.wizard" {
                self.messages.push("The Footprint Wizard works in a footprint tab: open one first (right-click a component > Edit Footprint, or File > New > Library > PCB Library)".into());
                return true;
            }
            return false;
        };
        if command.starts_with("part.tool.") {
            self.ld.origin_pick = false;
            return false;
        }
        if matches!(command, "app.save" | "app.save_as" | "part.save") {
            self.lib_save(&part.id, |_| {});
            return true;
        }
        if symbol {
            return false;
        }
        match command {
            // Altium's PCB chords in a footprint tab: P,P pad, P,L line, P,A arc, P,S string, P,F fill, P,R region.
            "pcb.place.pad" => drop(self.pe_command("part.tool.pad")),
            "pcb.place.line" => drop(self.pe_command("part.tool.silk")),
            "pcb.place.arc" | "pcb.place.arc.arc_edge" | "pcb.place.arc.arc_any_angle" | "pcb.place.arc.full_circle" => drop(self.pe_command("part.tool.arc")),
            "pcb.place.string" => drop(self.pe_command("part.tool.text")),
            "pcb.place.fill" => drop(self.pe_command("part.tool.fill")),
            // Its P,R chord is Rectangle on a board.
            "pcb.place.solid_region" | "pcb.place.rectangle" => drop(self.pe_command("part.tool.region")),
            "pcb.place.keepout.region" => drop(self.pe_command("part.tool.keepout")),
            "pcb.place.pad_array" => {
                self.pe_command("part.tool.pad");
                self.pe_command("part.tool.count:4");
                self.pe_command("edit.properties.tool");
                self.messages.push("Pad Array: set Pads per click and the pitch in Properties, then click where pad 1 goes".into());
            }
            "edit.set_reference.pin1" | "edit.set_reference.center" => {
                let to = if command.ends_with("pin1") { "pin1" } else { "centre" };
                if self.engine("part.footprint.origin", json!({"part": part.id, "to": to})).is_some() {
                    self.docs[self.active].fit = Some(Fit::Objects);
                }
            }
            "edit.set_reference.location" | "edit.origin.set" => {
                self.pe_command("part.tool.select");
                self.ld.origin_pick = true;
                self.messages.push("Set Reference: click the point that becomes the footprint's origin".into());
            }
            "app.cancel" if std::mem::take(&mut self.ld.origin_pick) => {}
            "edit.properties.tool" => {
                self.ld.focus = true;
                self.show_panel("view.panel.properties");
            }
            _ => return false,
        }
        true
    }

    /// Tab in a part tab while a placing tool is in hand: pause it and give Properties the
    /// keyboard for what is being placed, as Altium does. False when it is not ours.
    pub(super) fn lib_tab(&mut self) -> bool {
        if self.pe_active().is_none() || self.pn.pe.tool == super::panels::PeTool::Select {
            return false;
        }
        self.opts.paused = true;
        self.ld.focus = true;
        self.show_panel("view.panel.properties");
        true
    }

    /// Properties asks whether to put the keyboard in its first field (once, after Tab).
    pub(super) fn lib_take_focus(&mut self) -> bool {
        std::mem::take(&mut self.ld.focus)
    }

    /// A click on a part canvas, before the part editor's tools: nothing while paused by Tab, and Set
    /// Reference takes its point. False to let the part editor have it.
    pub(super) fn lib_click(&mut self, raw: Point, left: bool) -> bool {
        if self.opts.paused {
            return true;
        }
        if !self.ld.origin_pick {
            return false;
        }
        self.ld.origin_pick = false;
        let Some((part, false)) = self.pe_active() else { return true };
        if left {
            let at = pt((raw.x as f64 / 50_000.0).round() as Coord * 50_000, (raw.y as f64 / 50_000.0).round() as Coord * 50_000);
            if self.engine("part.footprint.origin", json!({"part": part.id, "at": [mm(at.x), mm(at.y)]})).is_some() {
                self.docs[self.active].fit = Some(Fit::Objects);
            }
        }
        true
    }

    /// The other parts sharing `part`'s footprint in the library it saves to (cached by file time).
    pub(super) fn lib_shared(&mut self, part: &coppercraft_parts::Part) -> Vec<String> {
        let Some(path) = part_fp::save_path(&self.session, &part.id) else { return vec![] };
        let key = (part.id.clone(), part.footprint.name.clone(), std::fs::metadata(&path).and_then(|m| m.modified()).ok());
        if let Some(v) = self.ld.shared.as_ref().filter(|(k, _)| *k == key).map(|(_, v)| v.clone()) {
            return v;
        }
        let v: Vec<String> = part_fp::sharing(&path, &part.id, &part.footprint.name).into_iter().map(|p| p.id).collect();
        self.ld.shared = Some((key, v.clone()));
        v
    }

    /// Over a part canvas: in a footprint tab, Set Reference's hint; in either, the Update From Library offer after a save.
    pub(super) fn lib_overlay(&mut self, ui: &mut Ui, canvas: egui::Rect, symbol: bool) {
        let pick = !symbol && self.ld.origin_pick;
        if pick {
            egui::Area::new(egui::Id::unique("lib_fp_note")).fixed_pos(canvas.left_bottom() + vec2(12.0, -40.0)).order(egui::Order::Foreground).fade_in(false).show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).inner_margin(6.0).show(ui, |ui| {
                    ui.label("Set Reference: click the point that becomes the origin (Esc cancels)");
                });
            });
        }
        let Some(p) = self.ld.prompt.clone() else { return };
        let mut choice = None;
        let shown = Popup { id: "update_from_library", title: "Update From Library", subtitle: "", size: Size::Small }.show(ui.ctx(), |ui, part| match part {
            Part::Body => {
                let names = p.names();
                ui.label(format!("Give {} component{} the saved {}?", names.len(), if names.len() == 1 { "" } else { "s" }, p.saved()));
                ui.strong(names.join(", "));
                ui.label(match p.others.is_empty() {
                    true => format!("This is {}. Their pads keep their nets.", p.scope()),
                    false => format!("{}. The updated pads keep their nets.", p.scope()),
                });
            }
            Part::Buttons => {
                if main_button(ui, "Update...", true).on_hover_text("List the changes first (pcb.tools.update_footprint_from_library)").clicked() {
                    choice = Some("part.update_placed");
                }
                if button(ui, "Not Now").clicked() {
                    choice = Some("part.update_placed.skip");
                }
            }
            Part::Status => {}
        });
        if shown.enter {
            choice = Some("part.update_placed");
        } else if shown.close {
            choice = Some("part.update_placed.skip");
        }
        if let Some(c) = choice {
            self.lib_command(c);
        }
    }

    /// The footprint's place in the library for Properties: who shares it and where it is placed.
    pub(super) fn lib_fp_info(&mut self, ui: &mut Ui, part: &coppercraft_parts::Part) {
        let shared = self.lib_shared(part);
        let placed = part_fp::placed(&self.session, &part.footprint.name);
        rows::row(ui, "Shared with", "Parts in the same library naming this footprint: saving changes them too. The button above the drawing makes a copy for this part only.", |ui| {
            let colour = if shared.is_empty() { Tokens::get().text } else { Tokens::get().warning };
            ui.add(egui::Label::new(RichText::new(if shared.is_empty() { "No other part".into() } else { shared.join(", ") }).color(colour)).wrap());
        });
        rows::row(ui, "Placed", "The board components that use this footprint", |ui| {
            ui.add(egui::Label::new(if placed.is_empty() { "On no board".to_string() } else { placed.iter().map(|p| p.1.as_str()).collect::<Vec<_>>().join(", ") }).wrap());
        });
        let to = rows::row(ui, "Reference", "Set Reference: move the footprint's origin", |ui| {
            let choices = [("Pin 1", "The origin goes to pin 1"), ("Centre", "The origin goes to the middle of the pads"), ("Pick", "Click the point that becomes the origin (Location)")];
            rows::segmented(ui, ui.available_width(), usize::MAX, &[0, 1, 2].map(|i| (i, choices[i].0, choices[i].1)))
        });
        if let Some(i) = to {
            self.lib_command(SET_REFERENCE[i]);
        }
    }

    /// Whether board item `id` is a polygon pour.
    fn is_pour(&self, board: usize, id: u64) -> bool {
        matches!(self.board_item(board, id).map(|i| &i.kind), Some(coppercraft_model::pcb::Kind::Pour(_)))
    }

    /// Whether every selected item on `board` is a polygon pour, and there is at least one.
    fn pours_selected(&self, board: usize) -> bool {
        !self.session.selection.is_empty()
            && self.session.selection.iter().all(|s| matches!(*s, coppercraft_engine::Sel::Board { board: at, id } if at == board && self.is_pour(board, id)))
    }

    /// Right-click on a board with the select tool: polygon pour actions over a pour (or with
    /// pours selected), and Edit Footprint on a component. Runs after the canvas has handled the click.
    pub(super) fn lib_board_menu(&mut self, resp: &egui::Response, raw: Option<Point>, tol: Coord) {
        if self.tool != Tool::Select || self.pe_active().is_some() || self.plan_on() {
            return;
        }
        let Some(board) = self.board_index() else { return };
        if resp.secondary_clicked() {
            let hit = raw.and_then(|q| self.pick_at(q, tol));
            if let Some(q) = raw {
                self.review.right_clicked(hit, q, tol);
            }
            if let Some(s @ coppercraft_engine::Sel::Board { board: at, id }) = hit
                && at == board && self.board_item(board, id).is_some() && !self.session.selection.contains(&s)
            {
                let _ = self.session.run("edit.select", json!({"items": [s]}));
            }
            let pour = matches!(hit, Some(coppercraft_engine::Sel::Board { board: at, id }) if at == board && self.is_pour(board, id));
            let component = raw.and_then(|q| {
                let b = self.session.project.boards.get(board)?;
                b.components.iter().filter(|c| crate::view::footprint_box(c).inflate(tol).contains(q)).min_by_key(|c| {
                    let r = crate::view::footprint_box(c);
                    r.width().saturating_mul(r.height())
                }).map(|c| c.designator.clone())
            });
            let pattern = match hit {
                Some(coppercraft_engine::Sel::Board { board: at, id }) if at == board => self.tune_pattern_of(board, id),
                _ => None,
            };
            let menu = if let Some(id) = pattern {
                Some(BoardMenu::Pattern(board, id))
            } else if pour {
                Some(BoardMenu::Pour)
            } else if let Some(d) = component {
                Some(BoardMenu::Component(board, d))
            } else if self.pours_selected(board) {
                Some(BoardMenu::Pour)
            } else {
                Some(BoardMenu::Plain)
            };
            self.ld.menu = menu;
        }
        let Some(menu) = self.ld.menu.clone() else { return };
        let mut chosen = None;
        match menu {
            BoardMenu::Plain => {
                resp.context_menu(|ui| comment_row(ui, &mut chosen));
            }
            BoardMenu::Pattern(board, id) => self.tune_menu(resp, board, id),
            BoardMenu::Component(_, d) => {
                resp.context_menu(|ui| {
                    comment_row(ui, &mut chosen);
                    ui.separator();
                    ui.label(RichText::new(&d).small().weak());
                    if ui.button("Edit Footprint").on_hover_text("Open its part at the footprint tab; Save, then Update From Library").clicked() {
                        chosen = Some("pcb.edit_footprint");
                        ui.close();
                    }
                });
            }
            BoardMenu::Pour => {
                let entries = [
                    ("Repour", "pcb.tools.polygon_pours.repour_selected", "Fill the selected pours again"),
                    ("Repour Modified", "pcb.tools.polygon_pours.repour_modified", "Repour only the pours whose copper is out of date"),
                    ("Shelve", "pcb.tools.polygon_pours.shelve_selected", "Put the selected pours on the shelf until you unshelve them"),
                    ("Polygon Manager...", "pcb.tools.polygon_pours.polygon_manager", "Tools > Polygon Pours > Polygon Manager: every pour in its order"),
                ];
                let shortcuts: Vec<Option<String>> = entries.iter().map(|(_, command, _)| self.keys.shortcut(command, coppercraft_keymap::Context::Pcb)).collect();
                resp.context_menu(|ui| {
                    comment_row(ui, &mut chosen);
                    ui.separator();
                    for (i, ((label, command, tip), shortcut)) in entries.iter().zip(&shortcuts).enumerate() {
                        if matches!(i, 2 | 3) {
                            ui.separator();
                        }
                        let button = match shortcut.as_deref() {
                            Some(keys) => egui::Button::new(*label).shortcut_text(keys),
                            None => egui::Button::new(*label),
                        };
                        if ui.add(button).on_hover_text(*tip).clicked() {
                            chosen = Some(*command);
                            ui.close();
                        }
                    }
                });
            }
        }
        if let Some(c) = chosen {
            let from = match &self.ld.menu {
                Some(BoardMenu::Component(board, d)) => Some((*board, d.clone())),
                _ => None,
            };
            self.ld.menu = None;
            if c == "add_comment" {
                self.review_new();
            } else if c == "comment_draw" {
                self.review_new_drawing();
            } else if c == "pcb.edit_footprint" {
                self.lib_edit_component(from);
            } else {
                self.dispatch(c);
            }
        }
    }
}

/// The comment rows, first in every board right-click menu.
pub(super) fn comment_row(ui: &mut egui::Ui, chosen: &mut Option<&'static str>) {
    for (label, command) in [("Add Comment", "add_comment"), ("Comment and Draw", "comment_draw")] {
        if ui.button(label).clicked() {
            *chosen = Some(command);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{focus::tests::Rig, props::tests::frame_texts};
    use egui::{Event, Modifiers, PointerButton, Pos2};

    fn right_click(r: &mut Rig, at: Pos2) -> Vec<(String, egui::Rect)> {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        frame_texts(r, vec![Event::PointerMoved(at)]);
        frame_texts(r, vec![button(true)]);
        frame_texts(r, vec![button(false)]);
        frame_texts(r, vec![]);
        frame_texts(r, vec![])
    }

    fn at(r: &mut Rig, q: Point) -> Pos2 {
        let probe = super::super::docking::uncovered().unwrap().center() + egui::vec2(0.0, 250.0);
        frame_texts(r, vec![Event::PointerMoved(probe)]);
        let m = r.s.cursor_mils.expect("the pointer is over the board");
        let zoom = r.s.docs[r.s.active].zoom;
        probe + egui::vec2(q.x as f32 / crate::view::NM_PER_MIL - m.x, m.y - q.y as f32 / crate::view::NM_PER_MIL) * zoom
    }

    #[test]
    fn the_board_menu_has_pour_actions_over_a_pour_and_not_over_a_region() {
        let mut r = Rig::new(DocKind::Pcb);
        let square = |x0: &str, y0: &str, x1: &str, y1: &str| json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
        let pour = r.s.session.run("pcb.pour.add", json!({"board": 0, "layer": 0, "points": square("10mm", "10mm", "20mm", "20mm")})).unwrap()["id"].as_u64().unwrap();
        r.s.session.run("pcb.place.region", json!({"board": 0, "kind": "copper", "points": square("30mm", "10mm", "40mm", "20mm")})).unwrap();
        r.s.session.selection.clear();
        let d = &mut r.s.docs[r.s.active];
        (d.fit, d.centre, d.zoom) = (None, egui::pos2(800.0, 400.0), 0.5);
        let over_pour = at(&mut r, pt(15_000_000, 15_000_000));
        let over_region = at(&mut r, pt(35_000_000, 15_000_000));
        let entries = ["Repour", "Repour Modified", "Shelve", "Polygon Manager..."];
        let menu = right_click(&mut r, over_pour);
        for label in entries {
            assert!(menu.iter().any(|t| t.0 == label), "{label} is missing from {:?}", menu.iter().map(|t| &t.0).collect::<Vec<_>>());
        }
        assert_eq!(r.s.session.selection, [coppercraft_engine::Sel::Board { board: 0, id: pour }], "the pour is selected");
        let menu = right_click(&mut r, over_region);
        for label in entries {
            assert!(!menu.iter().any(|t| t.0 == label), "{label} shows over a region");
        }
    }

    fn shell() -> Shell {
        Shell::new(&egui::Context::default(), None)
    }

    fn fp_tab(s: &Shell) -> bool {
        s.pe_active().is_some_and(|(_, symbol)| !symbol)
    }

    fn pads(s: &Shell) -> Vec<(String, i64, i64)> {
        let (p, _) = s.pe_active().unwrap();
        p.footprint.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(q) = &i.kind { Some((q.name.clone(), q.at.x, q.at.y)) } else { None }).collect()
    }

    #[test]
    fn a_pcb_library_starts_a_footprint_on_its_own_and_the_chords_draw() {
        let mut s = shell();
        s.dispatch("app.new.library.pcb_library");
        assert!(fp_tab(&s), "File > New > Library > PCB Library shows the footprint tab");
        assert_eq!(s.pe_active().unwrap().0.id, "footprint:PCBComponent_1");
        // P,P, then two clicks: two pads, numbered 1 and 2.
        s.dispatch("pcb.place.pad");
        assert_eq!(s.pn.pe.tool, super::super::panels::PeTool::Pad);
        s.pe_click(pt(0, 0), true, 10_000);
        s.pe_click(pt(2_000_000, 0), true, 10_000);
        assert_eq!(pads(&s).iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        // Tab pauses placing for Properties: a click then places nothing.
        assert!(s.lib_tab());
        assert!(s.opts.paused);
        s.pe_click(pt(4_000_000, 0), true, 10_000);
        assert_eq!(pads(&s).len(), 2);
        s.resume_tool();
        // P,L draws an overlay line; P,A an arc by centre, start and end.
        s.dispatch("pcb.place.line");
        s.pe_click(pt(-1_000_000, 1_000_000), true, 10_000);
        s.pe_click(pt(3_000_000, 1_000_000), true, 10_000);
        s.pe_click(pt(0, 0), false, 10_000);
        s.dispatch("pcb.place.arc");
        assert_eq!(s.pn.pe.tool, super::super::panels::PeTool::Arc);
        for q in [pt(1_000_000, -1_000_000), pt(1_500_000, -1_000_000), pt(500_000, -1_000_000)] {
            s.pe_click(q, true, 10_000);
        }
        let (p, _) = s.pe_active().unwrap();
        assert!(p.footprint.items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::TopOverlay, .. })));
        assert!(p.footprint.items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Arc { layer: coppercraft_model::pcb::Layer::TopOverlay, .. })));
        // E,F,C centres the origin on the pads; E,F,L takes a clicked point.
        s.dispatch("edit.set_reference.center");
        assert_eq!(pads(&s)[0], ("1".into(), -1_000_000, 0));
        s.dispatch("edit.set_reference.location");
        s.pe_click(pt(-1_000_000, 0), true, 10_000);
        assert_eq!(pads(&s)[0], ("1".into(), 0, 0));
        assert_eq!(s.pe_active().unwrap().0.trust().label(), "no");
        // In a board, the same chords are the board's own again.
        s.dispatch("part.close");
        assert!(s.pe_active().is_none());
    }

    #[test]
    fn a_footprint_tab_places_strings_fills_regions_and_keepouts() {
        use coppercraft_model::pcb::{Kind, Layer, RegionKind};
        let mut s = shell();
        s.dispatch("app.new.library.pcb_library");
        assert_eq!(s.layers[s.active_layer].id, Layer::TopOverlay, "a footprint opens on its silkscreen");
        // P,S places text on the active layer; P,F a fill from two corners.
        s.dispatch("pcb.place.string");
        s.pe_click(pt(0, 2_000_000), true, 10_000);
        s.dispatch("pcb.place.fill");
        s.pe_click(pt(0, 0), true, 10_000);
        s.pe_click(pt(1_000_000, 500_000), true, 10_000);
        // P,R and Place > Solid Region take corners until a right click.
        let chord = ["P", "R"].iter().filter_map(|k| s.press_text(k)).last().expect("P,R runs a command");
        for (cmd, x) in [(chord.as_str(), 9_000_000), ("pcb.place.solid_region", 3_000_000)] {
            s.dispatch(cmd);
            for q in [pt(x, 0), pt(x + 1_000_000, 0), pt(x, 1_000_000)] {
                s.pe_click(q, true, 10_000);
            }
            s.pe_click(pt(0, 0), false, 10_000);
        }
        // A keepout goes on the Keep-Out layer or a copper layer: choose its tab first.
        s.active_layer = s.layers.iter().position(|l| l.id == Layer::KeepOut).unwrap();
        let keep = "pcb.place.keepout.region";
        s.dispatch(keep);
        for q in [pt(6_000_000, 0), pt(7_000_000, 0), pt(6_000_000, 1_000_000)] {
            s.pe_click(q, true, 10_000);
        }
        s.pe_click(pt(0, 0), false, 10_000);
        let (p, _) = s.pe_active().unwrap();
        let has = |f: &dyn Fn(&Kind) -> bool| p.footprint.items.iter().any(|i| f(&i.kind));
        assert!(has(&|k| matches!(k, Kind::Text(t) if t.layer == Layer::TopOverlay && t.text == "Text")));
        assert!(has(&|k| matches!(k, Kind::Fill { layer: Layer::TopOverlay, .. })));
        assert!(has(&|k| matches!(k, Kind::Region { kind: RegionKind::Copper, layer: Layer::TopOverlay, .. })));
        assert!(has(&|k| matches!(k, Kind::Region { kind: RegionKind::KeepOut, layer: Layer::KeepOut, .. })));
        assert_eq!(p.footprint.items.iter().filter(|i| matches!(i.kind, Kind::Region { kind: RegionKind::Copper, .. })).count(), 2, "P,R draws a region too");
        // The new keepout is selected, so Delete removes it.
        let n = p.footprint.items.len();
        s.dispatch("edit.delete");
        let p = s.pe_active().unwrap().0;
        assert_eq!(p.footprint.items.len(), n - 1);
        assert!(!p.footprint.items.iter().any(|i| matches!(i.kind, Kind::Region { kind: RegionKind::KeepOut, .. })));
    }

    #[test]
    fn edit_footprint_on_a_board_component_opens_its_part() {
        let mut s = shell();
        s.active = s.docs.iter().position(|d| d.board().is_some()).expect("the new project has a board");
        s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R7"})).unwrap();
        assert_eq!(part_to_edit(&s.session, 0, "R7").unwrap(), "RES-0603");
        let id = s.session.project.boards[0].components.iter().find(|c| c.designator == "R7").unwrap().id.0;
        s.session.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
        s.dispatch("pcb.edit_footprint");
        let (p, symbol) = s.pe_active().expect("a part tab");
        assert!(!symbol);
        assert_eq!(p.id, "RES-0603-EDIT");
    }

    /// The part shown by Edit Footprint on `d`, else what the Messages panel said.
    fn edit_from_board(s: &mut Shell, d: &str) -> Result<String, String> {
        s.session.editing.clear();
        s.messages.items.clear();
        s.active = s.docs.iter().position(|d| d.board().is_some()).expect("the board");
        let id = s.session.project.boards[0].components.iter().find(|c| c.designator == d).unwrap().id.0;
        s.session.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
        s.dispatch("pcb.edit_footprint");
        if let Some(p) = s.session.editing.first() {
            assert_eq!(s.notice, "", "an opened part takes the last refusal off the status bar");
            return Ok(p.id.clone());
        }
        assert_eq!(s.notice, "Edit Footprint failed: see Messages");
        assert_eq!(s.messages.design_len(), 1, "one row in the Messages panel");
        assert_eq!(s.messages.items.last().unwrap().sev, super::super::msgs::Sev::Error);
        Err(s.messages.last().cloned().unwrap())
    }

    #[test]
    fn edit_footprint_opens_the_components_own_part_or_names_the_candidates() {
        let mut s = shell();
        for (d, x) in [("R1", "0mil"), ("R2", "1000mil")] {
            s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, 0], "designator": d})).unwrap();
        }
        // Three parts with one footprint name; TWIN-LAST is the one a lookup by name finds.
        for id in ["TWIN-CHOSEN", "TWIN-LAST"] {
            let mut p = s.session.library.get("RES-0603").unwrap().clone();
            p.id = id.into();
            s.session.library.add([p]);
        }
        s.session.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "TWIN-CHOSEN"})).unwrap();
        s.session.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s.rebuild_docs();
        let opened = |r: Result<String, String>| r.unwrap().trim_end_matches("-EDIT").to_string();
        assert_eq!(opened(edit_from_board(&mut s, "R1")), "TWIN-CHOSEN");
        assert_eq!(opened(edit_from_board(&mut s, "R2")), "RES-0603");

        // Placed on the board only, so nothing says which part it came from.
        s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R7"})).unwrap();
        let e = edit_from_board(&mut s, "R7").unwrap_err();
        assert!(["R7", "RES-0603", "TWIN-CHOSEN", "TWIN-LAST"].iter().all(|w| e.contains(w)), "{e}");

        // Its own part is gone and two others share the name.
        s.session.library.parts.retain(|p| p.id != "RES-0603");
        let e = edit_from_board(&mut s, "R2").unwrap_err();
        assert!(["R2", "TWIN-CHOSEN", "TWIN-LAST"].iter().all(|w| e.contains(w)), "{e}");
        // The chosen part is gone: its name is known, so another part is never opened for it.
        s.session.library.parts.retain(|p| p.id != "TWIN-CHOSEN");
        let e = edit_from_board(&mut s, "R1").unwrap_err();
        assert!(e.contains("R1") && e.contains("TWIN-CHOSEN"), "{e}");
        // One part left with that footprint: no doubt which.
        assert_eq!(opened(edit_from_board(&mut s, "R2")), "TWIN-LAST");

        // In no library at all.
        s.session.library.parts.retain(|p| p.id != "TWIN-LAST");
        let e = edit_from_board(&mut s, "R2").unwrap_err();
        assert!(e.contains("R2") && e.contains("PCB Library"), "{e}");

        // Nothing selected: the status line says what to do. Another command's failure stays put.
        s.active = s.docs.iter().position(|d| d.board().is_some()).unwrap();
        s.session.selection.clear();
        s.dispatch("pcb.edit_footprint");
        assert!(s.notice.contains("select a component"), "{}", s.notice);
        s.lib_edit_footprint("CAP-0603");
        assert_eq!(s.notice, "");
        s.transfer_failed("Gerber Files", "no outline");
        s.lib_edit_footprint("CAP-0603");
        assert_eq!(s.notice, "Gerber Files failed: no outline");
    }

    #[test]
    fn a_builtins_edited_footprint_reaches_the_board_and_a_second_edit_keeps_the_first() {
        let dir = std::env::temp_dir().join(format!("cc-libdoc-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = shell();
        for (d, x) in [("R1", "0mil"), ("R2", "1000mil")] {
            s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, 0], "designator": d})).unwrap();
        }
        s.session.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s.session.run("project.save", json!({"path": dir.join("d.ccprj")})).unwrap();
        s.rebuild_docs();
        let widths = |s: &Shell| -> Vec<i64> {
            s.session.project.boards[0].components.iter().map(|c| c.footprint.items.iter().find_map(|i| if let coppercraft_model::pcb::Kind::Pad(p) = &i.kind { Some(p.size.x) } else { None }).unwrap()).collect()
        };
        let old = widths(&s);
        assert_eq!(edit_from_board(&mut s, "R1").unwrap(), "RES-0603-EDIT");
        s.session.run("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "1", "size": ["1.7mm", "1mm"]})).unwrap();
        s.dispatch("part.save");
        assert!(s.messages.last().unwrap().contains("every part"), "{:?}", s.messages.last());
        assert_eq!(widths(&s), old, "nothing changes before Update");
        // Tools > Update From PCB Libraries before that says why nothing changed, on a row of its own.
        let id = s.docs.iter().position(|d| d.board().is_some()).expect("the board");
        let part_tab = std::mem::replace(&mut s.active, id);
        s.dispatch("pcb.tools.update_from_pcb_libraries");
        assert!(["R1, R2 still use", "RES-0603-EDIT"].iter().all(|w| s.messages.last().unwrap().contains(w)), "{:?}", s.messages.last());
        s.active = part_tab;
        s.dispatch("part.update_placed");
        assert_eq!(widths(&s), old, "the change order lists it first");
        let listed: Vec<_> = s.eco.list.rows.iter().map(|r| (r.line.action.as_str(), r.line.object.as_str())).collect();
        assert!([("Set Footprint", "R1 on the schematic"), ("Change Pad", "R1.1"), ("Change Pad", "R2.1")].iter().all(|w| listed.contains(w)), "{listed:?}");
        s.eco_execute();
        assert_eq!(widths(&s), [1_700_000, 1_700_000]);
        // The built-in itself, opened again: the saved copy, not a fresh one.
        s.session.editing.clear();
        s.lib_edit_footprint("RES-0603");
        assert_eq!(s.session.editing[0].footprint, s.session.library.get("RES-0603-EDIT").unwrap().footprint);
        assert!(s.messages.last().unwrap().contains("already"), "{:?}", s.messages.last());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn click_text(ctx: &egui::Context, s: &mut Shell, text: &str) {
        let frame = |s: &mut Shell, events| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| s.fp_prompt(ui.ctx()));
            out.textures_delta.clear();
            coppercraft_ui::popout::fake::text(&out.shapes)
        };
        frame(s, vec![]);
        let seen = frame(s, vec![]);
        let at = seen.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {:?}", seen.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
        for events in coppercraft_ui::popout::fake::click(at) {
            frame(s, events);
        }
        frame(s, vec![]);
    }

    #[test]
    fn edit_footprint_uses_the_selection_and_handles_several_parts_and_children() {
        use coppercraft_model::pcb;
        let mut s = shell();
        for (d, p, x) in [("R1", "RES-0603", "0mil"), ("R2", "RES-0603", "1000mil"), ("C1", "CAP-0603", "2000mil")] {
            s.session.run("sch.place.part", json!({"sheet": 0, "part": p, "at": [x, 0], "designator": d})).unwrap();
        }
        s.session.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s.rebuild_docs();
        let select = |s: &mut Shell, ds: &[&str]| {
            let items: Vec<serde_json::Value> = ds.iter().map(|d| {
                let id = s.session.project.boards[0].components.iter().find(|c| c.designator == *d).unwrap().id.0;
                json!({"in": "board", "board": 0, "id": id})
            }).collect();
            s.session.run("edit.select", json!({"items": items})).unwrap();
        };
        let open = |s: &mut Shell| -> Result<String, String> {
            s.session.editing.clear();
            s.messages.items.clear();
            s.notice.clear();
            s.active = s.docs.iter().position(|d| d.board().is_some()).unwrap();
            s.dispatch("pcb.edit_footprint");
            if let Some(p) = s.session.editing.first() {
                assert_eq!(s.notice, "");
                return Ok(p.id.clone());
            }
            assert_eq!(s.notice, "Edit Footprint failed: see Messages");
            Err(s.messages.last().cloned().unwrap())
        };
        // The selection wins over an old right-click menu.
        select(&mut s, &["C1"]);
        s.ld.menu = Some(BoardMenu::Component(0, "R1".into()));
        assert_eq!(open(&mut s).unwrap(), "CAP-0603-EDIT");
        // A child of a part selects its part, even with a menu on another part.
        let c = s.session.project.boards[0].components.iter().find(|c| c.designator == "C1").unwrap();
        let cid = c.id.0;
        let item = c.footprint.items.iter().find(|i| matches!(i.kind, pcb::Kind::Pad(_))).unwrap().id.0;
        s.session.run("edit.select", json!({"items": [{"in": "part", "board": 0, "id": cid, "item": item}]})).unwrap();
        s.ld.menu = Some(BoardMenu::Component(0, "R1".into()));
        assert_eq!(open(&mut s).unwrap(), "CAP-0603-EDIT");
        // Several parts that share a footprint open that footprint once.
        select(&mut s, &["R1", "R2"]);
        assert_eq!(open(&mut s).unwrap(), "RES-0603-EDIT");
        // Different footprints are refused, naming the parts and their footprints.
        select(&mut s, &["R1", "C1"]);
        let e = open(&mut s).unwrap_err();
        assert!(["R1 (R_0603", "C1 (C_0603", "different footprints"].iter().all(|w| e.contains(w)), "{e}");
        // With no selection, a right-click menu opens the part it was over.
        s.session.selection.clear();
        assert_eq!(open_right_click(&mut s, "R2"), "RES-0603-EDIT");
        // A right-click acts on the part under it, whatever else is selected.
        select(&mut s, &["C1"]);
        assert_eq!(open_right_click(&mut s, "R1"), "RES-0603-EDIT");
        // On one of several selected parts it acts on them all.
        select(&mut s, &["R1", "R2"]);
        assert_eq!(open_right_click(&mut s, "R2"), "RES-0603-EDIT");
    }

    #[test]
    fn the_board_gets_its_own_layer_back_after_a_footprint() {
        use coppercraft_model::pcb::Layer;
        let mut s = shell();
        let on = |s: &Shell| s.layers[s.active_layer].id;
        let pick = |s: &mut Shell, l| s.active_layer = s.layers.iter().position(|x| x.id == l).unwrap();
        pick(&mut s, Layer::Copper(1));
        s.dispatch("app.new.library.pcb_library");
        let footprint = s.active;
        assert_eq!(on(&s), Layer::TopOverlay);
        pick(&mut s, Layer::Mechanical(1));
        s.active = s.docs.iter().position(|d| d.board().is_some()).unwrap();
        s.fp_own_layer();
        assert_eq!(on(&s), Layer::Copper(1), "the board's layer, not the footprint's");
        s.active = footprint;
        s.fp_own_layer();
        assert_eq!(on(&s), Layer::Mechanical(1), "the footprint's layer is kept too");
    }

    #[test]
    fn switching_back_to_a_footprint_tab_keeps_its_own_layer() {
        use coppercraft_model::pcb::Layer;
        let mut r = Rig::new(DocKind::Pcb);
        r.s.active_layer = r.s.layers.iter().position(|l| l.id == Layer::Copper(1)).unwrap();
        r.s.dispatch("app.new.library.pcb_library");
        let footprint = r.s.active;
        assert_eq!(r.s.layers[r.s.active_layer].id, Layer::TopOverlay);
        r.s.active_layer = r.s.layers.iter().position(|l| l.id == Layer::Mechanical(1)).unwrap();
        let board = r.s.docs.iter().position(|d| d.board().is_some()).unwrap();
        r.s.show_doc(board);
        r.frame(vec![]);
        assert_eq!(r.s.layers[r.s.active_layer].id, Layer::Copper(1), "the board keeps its own layer");
        r.s.show_doc(footprint);
        r.frame(vec![]);
        assert_eq!(r.s.layers[r.s.active_layer].id, Layer::Mechanical(1), "the footprint keeps its own layer");
    }

    fn open_right_click(s: &mut Shell, d: &str) -> String {
        s.session.editing.clear();
        s.messages.items.clear();
        s.notice.clear();
        s.active = s.docs.iter().position(|doc| doc.board().is_some()).unwrap();
        s.lib_edit_component(Some((0, d.into())));
        if let Some(p) = s.session.editing.first() {
            assert_eq!(s.notice, "");
            p.id.clone()
        } else {
            panic!("no part opened: {:?} {:?}", s.notice, s.messages.last());
        }
    }

    #[test]
    fn every_footprint_drawing_tool_draws_on_the_active_layer() {
        use coppercraft_model::pcb::{Kind, Layer};
        let layers = [Layer::Mechanical(1), Layer::TopOverlay, Layer::BottomOverlay, Layer::TopPaste, Layer::BottomSolder, Layer::Copper(0), Layer::Copper(1)];
        let tools = [("pcb.place.line", 2, true), ("pcb.place.rectangle", 3, true), ("pcb.place.arc", 3, false), ("pcb.place.arc.full_circle", 3, false), ("pcb.place.fill", 2, false), ("pcb.place.solid_region", 3, true), ("pcb.place.string", 1, false)];
        for l in layers {
            for (tool, clicks, finish) in tools {
                let mut s = shell();
                s.dispatch("app.new.library.pcb_library");
                s.active_layer = s.layers.iter().position(|x| x.id == l).unwrap();
                s.dispatch(tool);
                let pts = [pt(0, 0), pt(2_000_000, 1_000_000), pt(0, 2_000_000)];
                if tool == "pcb.place.fill" {
                    s.pe_click(pts[0], true, 10_000);
                    s.pe_click(pt(2_000_000, 2_000_000), true, 10_000);
                } else {
                    for q in pts.iter().take(clicks) {
                        s.pe_click(*q, true, 10_000);
                    }
                }
                if finish {
                    s.pe_click(pt(0, 0), false, 10_000);
                }
                let p = s.pe_active().unwrap().0;
                assert!(!p.footprint.items.is_empty(), "{tool} on {l:?} drew nothing: {:?}", s.messages.last());
                for i in &p.footprint.items {
                    let on = match &i.kind {
                        Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } => *layer,
                        Kind::Text(t) => t.layer,
                        k => panic!("{tool}: {k:?}"),
                    };
                    assert_eq!(on, l, "{tool}");
                }
                assert_eq!(s.layers[s.active_layer].id, l, "{tool}: the current layer stays");
                s.dispatch("edit.undo");
                assert!(s.pe_active().unwrap().0.footprint.items.is_empty(), "{tool} on {l:?}: one undo");
            }
        }
    }

    #[test]
    fn a_footprint_tool_refuses_a_layer_that_cannot_hold_it() {
        use coppercraft_model::pcb::Layer;
        let mut s = shell();
        s.dispatch("app.new.library.pcb_library");
        assert_eq!(s.layers[s.active_layer].id, Layer::TopOverlay);
        s.dispatch("pcb.place.keepout.region");
        for q in [pt(0, 0), pt(2_000_000, 0), pt(0, 2_000_000)] {
            s.pe_click(q, true, 10_000);
        }
        s.pe_click(pt(0, 0), false, 10_000);
        assert!(s.pe_active().unwrap().0.footprint.items.is_empty());
        let w = s.messages.last().unwrap();
        assert!(["keepout goes on", "Top Silkscreen", "copper", "Keep-Out"].iter().all(|x| w.contains(x)), "{w}");
        // A line does not go on Multi-Layer.
        s.active_layer = s.layers.iter().position(|x| x.id == Layer::MultiLayer).unwrap();
        s.dispatch("pcb.place.line");
        s.pe_click(pt(0, 0), true, 10_000);
        s.pe_click(pt(2_000_000, 0), true, 10_000);
        assert!(s.pe_active().unwrap().0.footprint.items.is_empty());
        let w = s.messages.last().unwrap();
        assert!(["Multi-Layer", "one layer", "pick a layer tab"].iter().all(|x| w.contains(x)), "{w}");
        // Text does not go on the Keep-Out layer.
        s.active_layer = s.layers.iter().position(|x| x.id == Layer::KeepOut).unwrap();
        s.dispatch("pcb.place.string");
        s.pe_click(pt(0, 0), true, 10_000);
        assert!(s.pe_active().unwrap().0.footprint.items.is_empty());
        let w = s.messages.last().unwrap();
        assert!(["text goes on", "Keep-Out", "pick"].iter().all(|x| w.contains(x)), "{w}");
    }

    #[test]
    fn update_schematics_waits_for_a_shared_footprint_save_question() {
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("cc-libdoc-shared-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Shell::new(&ctx, None);
        s.session.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        s.session.run("footprint.new", json!({"name": "LAND"})).unwrap();
        s.session.run("part.pad.add", json!({"part": "footprint:LAND", "at": [0, 0], "size": ["1mm", "1mm"]})).unwrap();
        s.session.run("footprint.save", json!({"footprint": "LAND"})).unwrap();
        s.session.run("part.close", json!({"part": "footprint:LAND"})).unwrap();
        for id in ["A", "B"] {
            s.session.run("part.new", json!({"id": id})).unwrap();
            s.session.run("part.pin.add", json!({"part": id, "at": [0, 0], "side": "left", "number": "1"})).unwrap();
            s.session.run("part.footprint.use", json!({"part": id, "from": "footprint:LAND"})).unwrap();
            s.session.run("part.save", json!({"part": id})).unwrap();
            s.session.run("part.close", json!({"part": id})).unwrap();
        }
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "A", "at": ["1000mil", "2000mil"], "designator": "R1"})).unwrap();
        s.lib_open_part("A", DocKind::Schematic);
        s.session.run("part.pad.add", json!({"part": "A", "at": ["3mm", 0], "size": ["1mm", "1mm"]})).unwrap();
        s.session.run("part.set", json!({"part": "A", "description": "changed"})).unwrap();
        s.dispatch("schlib.tools.update_schematics");
        assert!(s.pn.fp_save.is_some(), "the shared footprint asks before saving");
        assert!(!s.eco.open, "nothing is listed before the save is answered");
        click_text(&ctx, &mut s, "Cancel");
        assert!(s.pn.fp_save.is_none() && s.ld.pending.is_none(), "cancelling drops what waited");
        assert!(!s.eco.open, "and lists nothing");
        s.dispatch("schlib.tools.update_schematics");
        assert!(s.pn.fp_save.is_some(), "it asks again");
        click_text(&ctx, &mut s, "Save for 2 Parts");
        assert!(s.pn.fp_save.is_none(), "the question is answered");
        let pads = |id: &str| s.session.library.get(id).unwrap().footprint.items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).count();
        assert_eq!((pads("A"), pads("B")), (2, 2), "the answer saves both parts");
        assert!(s.eco.open, "the updates are listed after the save");
        assert!(s.eco.list.rows.iter().all(|r| r.line.object == "R1"), "{:?}", s.eco.list.rows);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
