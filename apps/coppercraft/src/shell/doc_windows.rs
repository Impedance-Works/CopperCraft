//! Sheets and boards in windows of their own, so the schematic can be on one screen and the board
//! on another. A tab dragged out of the main window opens its document where it is let go; closing
//! that window puts its tabs back. Every window works on the one session, so a change, the
//! selection, undo and the unsaved marker show in all of them. The active document is the one of
//! the window being worked in: it has the tools and the keyboard; the others are drawn as they are,
//! and a press or a key in one makes it active. A window has its own tabs, tool bar and side
//! panels, while the main window keeps its docking layout.

pub(super) use super::popout::bring_up;
use super::{DocKey, DocKind, Fit, Shell, doc_tabs, docking, popout, tiles, tools};
use egui::{Context, Event, Id, LayerId, Rect, Sense, Ui, Vec2, ViewportId, vec2};

/// How wide a document window's Projects and Properties panels are until dragged, and the least
/// they can be made.
const PANEL_WIDTH: f32 = 260.0;
const PANEL_MIN: f32 = 120.0;

#[derive(Clone, Copy)]
struct Side {
    open: bool,
    width: f32,
}

impl Default for Side {
    fn default() -> Self {
        Self { open: true, width: PANEL_WIDTH }
    }
}

struct Win {
    id: u64,
    keys: Vec<DocKey>,
    shown: DocKey,
    out: popout::Out,
    focused: bool,
    projects: Side,
    properties: Side,
}

#[derive(Default)]
pub struct Windows {
    open: Vec<Win>,
    next: u64,
    /// The document the main window shows while the active one is in a window of its own.
    main: Option<DocKey>,
    /// The document last known to be active: a command that shows another brings its window up.
    shown: Option<DocKey>,
    /// The main window waits for an answer: the Tab pause, or a dialog that blocks the rest.
    asks: bool,
    /// The window whose field has the keyboard, when one does.
    editing: Option<ViewportId>,
    /// End that window's edit at the start of its next pass.
    end_edit: Option<ViewportId>,
    /// The document to turn to once the edit has ended.
    turn: Option<DocKey>,
    /// Windows waiting to close until their field has committed.
    closing: Vec<u64>,
}

impl Windows {
    /// `slot` when its window still exists: the main window always does.
    fn live(&self, slot: Option<ViewportId>) -> Option<ViewportId> {
        slot.filter(|&v| v == ViewportId::ROOT || self.open.iter().any(|w| viewport(w.id) == v))
    }

    /// Forget window `win`'s field and any close waiting for it.
    fn forget_edit(&mut self, win: u64) {
        let view = viewport(win);
        self.editing = self.editing.filter(|&v| v != view);
        self.end_edit = self.end_edit.filter(|&v| v != view);
        self.closing.retain(|&w| w != win);
    }
}

fn id(win: u64) -> Id {
    Id::unique(("document_window", win))
}

fn viewport(win: u64) -> ViewportId {
    ViewportId::from_hash_of(id(win))
}

/// The size of a new window beside the main one.
pub(super) fn size(ctx: &Context) -> Vec2 {
    ctx.viewport_rect().size() * 0.8
}

/// The place of a window opened from a menu: over the main one, a little down and right.
pub(super) fn beside(ctx: &Context) -> popout::Out {
    popout::Out::over(ctx, Rect::from_min_size(ctx.viewport_rect().min + vec2(60.0, 60.0), size(ctx)))
}

fn modal_up(ctx: &Context) -> bool {
    ctx.memory(|m| !m.is_above_modal_layer(LayerId::background()))
}

fn key_pressed(ctx: &Context) -> bool {
    ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. })))
}

/// A side panel of a window: its title with a close button, then the panel's content in its own id
/// scope so its copy in the main window keeps its own widget ids.
fn panel_side(shell: &mut Shell, ui: &mut Ui, win: u64, (id, title): (&'static str, &str), side: egui::Panel, state: &mut Side, close: &mut bool) {
    let resp = side.resizable(true).default_size(state.width).min_size(PANEL_MIN).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong(title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("x").on_hover_text(format!("Close {title}")).clicked() {
                    *close = true;
                }
            });
        });
        ui.separator();
        ui.push_id(("doc_window_panel", win, id), |ui| {
            if id == "view.panel.projects" {
                shell.panel_content(ui, id);
            } else {
                egui::Frame::NONE.inner_margin(egui::Margin { left: 8, right: 4, top: 4, bottom: 4 }).show(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt(("doc_panel", win, id)).auto_shrink([false, false]).show(ui, |ui| shell.panel_content(ui, id));
                });
            }
        });
    });
    state.width = resp.response.rect.width();
}

impl Shell {
    /// Fit document `i` to its new canvas. One in 3D keeps its place.
    pub(super) fn refit(&mut self, i: usize) {
        if !self.v3_shows(i) {
            let doc = &mut self.docs[i];
            doc.fit = Some(if doc.kind == DocKind::Pcb { Fit::Board } else { Fit::Objects });
        }
    }

    pub(super) fn win_index_of(&self, key: &DocKey) -> Option<usize> {
        self.windows.open.iter().position(|w| w.keys.contains(key))
    }

    /// Whether document `i` is in a window of its own.
    pub(super) fn is_out(&self, i: usize) -> bool {
        self.docs.get(i).is_some_and(|d| self.win_index_of(&d.key).is_some())
    }

    fn doc_at(&self, key: &DocKey) -> Option<usize> {
        self.docs.iter().position(|d| d.key == *key)
    }

    /// The document in front in the main window, if one is left there.
    pub(super) fn main_doc(&self) -> Option<usize> {
        if self.active < self.docs.len() && !self.is_out(self.active) {
            return Some(self.active);
        }
        let last = self.windows.main.as_ref().and_then(|key| self.doc_at(key)).filter(|&i| !self.is_out(i));
        last.or_else(|| (0..self.docs.len()).find(|&i| !self.is_out(i)))
    }

    /// Whether tab `i` can have a window of its own: a sheet or board, where there can be two windows.
    pub(super) fn can_leave(&self, ctx: &Context, i: usize) -> bool {
        popout::possible(ctx) && matches!(self.docs[i].key, DocKey::Design(..))
    }

    /// Take document `key` out of the window that holds it, closing that window if it is left empty.
    fn detach(&mut self, key: &DocKey) {
        let Some(wi) = self.win_index_of(key) else { return };
        self.windows.open[wi].keys.retain(|k| k != key);
        if self.windows.open[wi].keys.is_empty() {
            let win = self.windows.open.remove(wi).id;
            self.windows.forget_edit(win);
        } else if &self.windows.open[wi].shown == key {
            let next = self.windows.open[wi].keys[0].clone();
            self.windows.open[wi].shown = next;
        }
    }

    /// Move document `i` to a window of its own.
    pub(super) fn window_open(&mut self, i: usize, out: popout::Out) {
        let Some(key) = self.docs.get(i).map(|d| d.key.clone()) else { return };
        self.refit(i);
        self.detach(&key);
        let win = self.windows.next;
        self.windows.next += 1;
        self.windows.open.push(Win { id: win, keys: vec![key.clone()], shown: key, out, focused: false, projects: Side::default(), properties: Side::default() });
        self.active = i;
        self.tool = tools::Tool::Select;
    }

    /// Put all of a window's documents back among the tabs. The main window keeps the one it shows.
    /// A field being edited there commits first, on the next pass.
    fn window_close(&mut self, ctx: &Context, win: u64) {
        let owner = viewport(win);
        if !self.windows.open.iter().any(|w| w.id == win) {
            self.windows.forget_edit(win);
            return;
        }
        if self.windows.live(self.windows.editing) == Some(owner) || self.windows.live(self.windows.end_edit) == Some(owner) {
            self.end_edit(ctx, owner);
            if !self.windows.closing.contains(&win) {
                self.windows.closing.push(win);
            }
            return;
        }
        let main = self.main_doc();
        let Some(pos) = self.windows.open.iter().position(|w| w.id == win) else { return };
        let gone = self.windows.open.remove(pos);
        self.windows.forget_edit(win);
        for key in &gone.keys {
            if let Some(i) = self.doc_at(key) {
                self.refit(i);
            }
        }
        let active_in = self.docs.get(self.active).is_some_and(|d| gone.keys.contains(&d.key));
        if active_in && !self.home.active {
            let target = main.unwrap_or(self.active);
            if target < self.docs.len() {
                self.work_in(ctx, target);
            }
        }
    }

    /// The user turned to document `i`: it has the tools and the keyboard from here on.
    pub(super) fn work_in(&mut self, ctx: &Context, i: usize) {
        self.show_doc(i);
        let key = self.docs[i].key.clone();
        if let Some(w) = self.windows.open.iter_mut().find(|w| w.keys.contains(&key)) {
            w.shown = key.clone();
        }
        self.windows.shown = Some(key);
        self.bring_board();
        // The selection carried over is there before the press that came with it.
        self.cross_frame();
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Turn to document `i`, a frame later when a field is being edited: its panel must take what
    /// was typed while it still shows what the edit is for.
    fn turn_to(&mut self, ctx: &Context, i: usize) -> bool {
        if let Some(owner) = self.windows.live(self.windows.editing) {
            self.end_edit(ctx, owner);
            self.windows.turn = Some(self.docs[i].key.clone());
            return false;
        }
        self.work_in(ctx, i);
        true
    }

    /// Whether a field of any window has the keyboard.
    pub(super) fn typing(&self) -> bool {
        self.windows.live(self.windows.editing).is_some()
    }

    /// Take the keyboard from it at the start of its window's next pass, so its panel takes what
    /// was typed.
    pub(super) fn end_edit_next_frame(&mut self) {
        self.windows.end_edit = self.windows.live(self.windows.editing);
    }

    pub(super) fn edit_ending(&self) -> bool {
        self.windows.live(self.windows.end_edit).is_some()
    }

    /// Take the keyboard from the field of window `owner`, before its panel draws.
    fn end_edit(&mut self, ctx: &Context, owner: ViewportId) {
        if ctx.viewport_id() == owner {
            ctx.memory_mut(|m| m.stop_text_input());
            if self.windows.live(self.windows.editing) == Some(owner) {
                self.windows.editing = None;
            }
        } else {
            self.windows.end_edit = Some(owner);
        }
        ctx.request_repaint_of(owner);
    }

    /// Remember which window's field has the keyboard. At the start of a pass, `start`, also take
    /// the keyboard from a field asked to end, before its panel draws.
    fn sync_edit(&mut self, ctx: &Context, start: bool) {
        let here = ctx.viewport_id();
        self.windows.editing = self.windows.live(self.windows.editing);
        self.windows.end_edit = self.windows.live(self.windows.end_edit);
        if start && self.windows.end_edit == Some(here) {
            ctx.memory_mut(|m| m.stop_text_input());
            self.windows.end_edit = None;
        }
        if ctx.text_edit_focused() {
            self.windows.editing = Some(here);
        } else if self.windows.editing == Some(here) {
            self.windows.editing = None;
        }
    }

    /// The document to go to after the active one closed: `near` took its place among the tabs.
    /// One in a window of its own is not it, unless there is no other.
    pub(super) fn after_close(&self, near: usize) -> usize {
        let main = self.windows.main.as_ref().and_then(|key| self.doc_at(key));
        main.into_iter().chain([near]).chain(0..self.docs.len()).find(|&i| i < self.docs.len() && !self.is_out(i)).unwrap_or(near)
    }

    fn window_of(&self, i: usize) -> ViewportId {
        match self.docs.get(i).and_then(|d| self.win_index_of(&d.key)) {
            Some(wi) => viewport(self.windows.open[wi].id),
            None => ViewportId::ROOT,
        }
    }

    /// Other windows a tab showing `from` can move to: each menu label and a document in that window.
    pub(super) fn window_moves(&self, from: &DocKey) -> Vec<(String, usize)> {
        if !matches!(from, DocKey::Design(..)) {
            return vec![];
        }
        let here = self.win_index_of(from);
        let mut out = Vec::new();
        if here.is_some() && let Some(i) = self.main_doc() {
            out.push(("Move to Main Window".to_string(), i));
        }
        for (at, win) in self.windows.open.iter().enumerate() {
            if here == Some(at) {
                continue;
            }
            if let Some(i) = self.doc_at(&win.shown) {
                out.push((format!("Move to Window {}", at + 2), i));
            }
        }
        out
    }

    /// Move a tab `from` onto `target`'s tab row (before or after it), within a window, the main
    /// window or from one to another.
    pub(super) fn tabs_move(&mut self, from: &DocKey, target: &DocKey, after: bool) {
        if from == target {
            return;
        }
        let (Some(from_i), Some(target_i)) = (self.doc_at(from), self.doc_at(target)) else { return };
        let (source, dest) = (self.win_index_of(from), self.win_index_of(target));
        if dest.is_some() && !matches!(from, DocKey::Design(..)) {
            return;
        }
        if source == dest {
            if let Some(wi) = dest {
                let win = &mut self.windows.open[wi];
                if let (Some(fp), Some(tp)) = (win.keys.iter().position(|k| k == from), win.keys.iter().position(|k| k == target)) {
                    let slot = tp + usize::from(after);
                    let to = slot - usize::from(fp < slot);
                    let key = win.keys.remove(fp);
                    win.keys.insert(to.min(win.keys.len()), key);
                }
            } else {
                self.dt_move(from_i, target_i, after);
            }
            return;
        }
        self.detach(from);
        if let Some(wi) = self.win_index_of(target) {
            let active_from = self.active == from_i;
            let win = &mut self.windows.open[wi];
            let pos = win.keys.iter().position(|k| k == target).unwrap_or(win.keys.len());
            let at = (pos + usize::from(after)).min(win.keys.len());
            if !win.keys.contains(from) {
                win.keys.insert(at, from.clone());
            }
            if active_from {
                win.shown = from.clone();
            }
        } else {
            let (Some(from_i), Some(target_i)) = (self.doc_at(from), self.doc_at(target)) else { return };
            self.dt_move(from_i, target_i, after);
        }
    }

    /// Once a frame, before the keys: which window is being worked in, and which must come forward.
    pub(super) fn windows_frame(&mut self, ctx: &Context) {
        let (none, docs) = (self.pn_none_open(), &self.docs);
        let mut gone = Vec::new();
        self.windows.open.retain_mut(|w| {
            if none {
                gone.push(w.id);
                return false;
            }
            w.keys.retain(|k| docs.iter().any(|d| k == &d.key));
            if w.keys.is_empty() {
                gone.push(w.id);
                return false;
            }
            if !w.keys.contains(&w.shown) {
                w.shown = w.keys[0].clone();
            }
            true
        });
        for win in gone {
            self.windows.forget_edit(win);
        }
        self.trim_panes(!self.windows.open.is_empty());
        self.bring_board();
        self.sync_edit(ctx, true);
        if (ctx.input(|i| i.pointer.any_pressed()) || key_pressed(ctx)) && let Some(owner) = self.windows.live(self.windows.editing).filter(|v| *v != ctx.viewport_id()) {
            self.end_edit(ctx, owner);
        }
        let Some(key) = self.docs.get(self.active).map(|d| d.key.clone()) else { return };
        if let Some(w) = self.windows.open.iter_mut().find(|w| w.keys.contains(&key)) {
            w.shown = key.clone();
        }
        if self.windows.open.is_empty() {
            (self.windows.main, self.windows.shown) = (Some(key.clone()), Some(key));
            return;
        }
        let asks = self.opts.paused || modal_up(ctx);
        let asked = std::mem::replace(&mut self.windows.asks, asks);
        let turned = self.windows.shown.replace(key.clone()) != Some(key);
        if asks && !asked {
            bring_up(ctx, ViewportId::ROOT);
        } else if !asks && (asked || turned) {
            bring_up(ctx, self.window_of(self.active));
        }
        // A key pressed in the main window is for the document it shows, or for a dialog over it.
        if self.is_out(self.active) && !asks && !popout::dialog_in_main(ctx) && !self.home.active && key_pressed(ctx) && !ctx.egui_wants_keyboard_input()
            && let Some(i) = self.main_doc()
            && !self.turn_to(ctx, i)
        {
            // The field in the window being left commits first; skip the keys for this frame.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_))));
        }
        if !self.is_out(self.active) {
            self.windows.main = self.windows.shown.clone();
        }
    }

    /// Draw the documents that are in windows of their own. Call in every frame, or they vanish.
    pub(super) fn windows_show(&mut self, ctx: &Context) {
        self.sync_edit(ctx, false);
        let blocked = self.annotation.is_some() || self.job_running() || modal_up(ctx);
        let open: Vec<_> = self.windows.open.iter().map(|w| (w.id, w.shown.clone(), w.out)).collect();
        for (win, key, out) in open {
            if !self.windows.open.iter().any(|w| w.id == win) {
                continue;
            }
            let Some(doc) = self.doc_at(&key).map(|i| &self.docs[i]) else { continue };
            let title = format!("{}{}", doc.name, if self.document_changed(doc.kind, doc.page) { " *" } else { "" });
            let closed = popout::window(ctx, id(win), &title, out, false, |ui| self.doc_window(ui, win, blocked));
            if closed || self.windows.closing.contains(&win) {
                self.window_close(ctx, win);
            }
        }
        // An edit asked to end after its window was drawn ends in the next frame.
        if self.edit_ending() {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// The document a window shows.
    fn window_shown_doc(&self, win: u64) -> Option<usize> {
        let key = self.windows.open.iter().find(|w| w.id == win).map(|w| w.shown.clone())?;
        self.doc_at(&key)
    }

    /// A window's row of document tabs, with buttons for its side panels.
    fn window_tab_strip(&mut self, ui: &mut Ui, win: u64) {
        self.update_document_changes();
        let Some(win_state) = self.windows.open.iter().find(|w| w.id == win) else { return };
        let (keys, shown, mut projects, mut properties) = (win_state.keys.clone(), win_state.shown.clone(), win_state.projects.open, win_state.properties.open);
        let here: Vec<usize> = keys.iter().filter_map(|k| self.doc_at(k)).collect();
        let on = self.doc_at(&shown);
        let ctx = ui.ctx().clone();
        let (act, command) = if super::top_row::used(&ctx) {
            self.window_top_row(ui, win, &here, on, (&mut projects, &mut properties))
        } else {
            (self.window_strip(ui, win, &here, on, (&mut projects, &mut properties)), None)
        };
        if let Some(w) = self.windows.open.iter_mut().find(|w| w.id == win) {
            w.projects.open = projects;
            w.properties.open = properties;
        }
        if let Some(act) = act {
            self.tab_act(&ctx, act, Some(win));
        }
        if let Some(command) = command {
            self.dispatch(command);
        }
    }

    /// The row under the title bar of a window of documents, where the system draws that bar.
    fn window_strip(&mut self, ui: &mut Ui, win: u64, here: &[usize], on: Option<usize>, (projects, properties): (&mut bool, &mut bool)) -> Option<doc_tabs::Act> {
        let fill = self.dt_fill_for(on);
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 0 });
        let mut act = None;
        egui::Panel::top(("doc_tabs", win)).frame(frame).show_separator_line(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.push_id(("doc_window_tabs", win), |ui| self.doc_tabs_row(ui, here, on, fill, doc_tabs::Style::Strip, &mut act));
                ui.spacing_mut().item_spacing.x = 8.0;
                let _ = ui.toggle_value(projects, "Projects").on_hover_text("Show or hide the Projects panel");
                let _ = ui.toggle_value(properties, "Properties").on_hover_text("Show or hide the Properties panel");
            });
        });
        act
    }

    /// The Projects and Properties panels of a window, each in a side panel of its own.
    fn window_panels(&mut self, ui: &mut Ui, win: u64) {
        let Some((mut projects, mut properties)) = self.windows.open.iter().find(|w| w.id == win).map(|w| (w.projects, w.properties)) else { return };
        let (mut close_projects, mut close_properties) = (false, false);
        if projects.open {
            panel_side(self, ui, win, ("view.panel.projects", "Projects"), egui::Panel::left(("doc_panel", win, "projects")), &mut projects, &mut close_projects);
        }
        if properties.open {
            panel_side(self, ui, win, ("view.panel.properties", "Properties"), egui::Panel::right(("doc_panel", win, "properties")), &mut properties, &mut close_properties);
        }
        if close_projects {
            projects.open = false;
        }
        if close_properties {
            properties.open = false;
        }
        if let Some(w) = self.windows.open.iter_mut().find(|w| w.id == win) {
            (w.projects, w.properties) = (projects, properties);
        }
    }

    fn doc_window(&mut self, ui: &mut Ui, win: u64, blocked: bool) {
        let ctx = ui.ctx().clone();
        self.sync_edit(&ctx, true);
        let focused = ctx.input(|i| i.viewport().focused) == Some(true);
        let gained = self.windows.open.iter_mut().find(|w| w.id == win).is_some_and(|w| focused && !std::mem::replace(&mut w.focused, focused));
        // A turn asked for a document in this window: show it.
        let turn = self.windows.turn.clone();
        let due_key = self.windows.open.iter().find(|w| w.id == win).and_then(|w| turn.as_ref().filter(|k| w.keys.contains(k)).cloned());
        if let Some(k) = &due_key {
            self.windows.turn = None;
            if let Some(w) = self.windows.open.iter_mut().find(|w| w.id == win) {
                w.shown = k.clone();
            }
        }
        let due = due_key.is_some();
        let Some(i) = self.window_shown_doc(win) else { return };
        let used = ctx.input(|i| i.pointer.any_pressed()) || key_pressed(&ctx);
        if used && !blocked && let Some(owner) = self.windows.live(self.windows.editing).filter(|v| *v != ctx.viewport_id()) {
            self.end_edit(&ctx, owner);
        }
        let turn = if self.active == i { used && self.home.active } else { used || gained };
        if (turn || due) && !blocked && !self.windows.asks {
            self.turn_to(&ctx, i);
        }
        if self.active == i && !self.home.active && !blocked {
            let mut events = ctx.input(|i| i.events.clone());
            if self.pcb_tab_events(&ctx, &mut events) {
                ctx.input_mut(|i| i.events = events);
                ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
            self.handle_keys(&ctx);
        }
        // The keys may have closed or moved the document.
        if self.window_shown_doc(win).is_none() {
            return;
        }
        // Not `add_enabled_ui`: the strips and panels take their room from the ui they are given.
        if blocked {
            ui.disable();
        }
        self.window_tab_strip(ui, win);
        let Some(i) = self.window_shown_doc(win) else { return };
        if self.docs[i].kind == DocKind::Pcb {
            self.layer_strip(ui, i);
        }
        self.window_panels(ui, win);
        let Some(i) = self.window_shown_doc(win) else { return };
        let free = ui.available_rect_before_wrap();
        #[cfg(test)]
        tests::CANVAS.set(free);
        let panels = docking::set_uncovered(Some(free));
        if self.active == i && !self.home.active && !blocked {
            self.canvas(ui, false);
        } else {
            self.watch(ui, i, blocked);
        }
        docking::set_uncovered(panels);
        self.sync_edit(&ctx, false);
    }

    /// The main window's document: the editor when it is the active one, or once it is pressed.
    pub(super) fn main_document(&mut self, ui: &mut Ui, over_panel: bool) {
        let Some(i) = self.main_doc() else {
            return if self.windows.open.is_empty() { self.canvas(ui, over_panel) } else { self.dt_empty(ui) };
        };
        if i != self.active {
            let area = ui.available_rect_before_wrap();
            let pressed = ui.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.any_pressed()));
            let here = |at| area.contains(at) && ui.ctx().layer_id_at(at).is_none_or(|layer| layer == ui.layer_id());
            let due = self.windows.turn.take_if(|k| *k == self.docs[i].key).is_some();
            if self.windows.asks || !due && (over_panel || !pressed.is_some_and(here)) {
                return self.watch(ui, i, over_panel);
            }
            if !self.turn_to(ui.ctx(), i) {
                return self.watch(ui, i, over_panel);
            }
        }
        self.canvas(ui, over_panel);
    }

    /// Document `i` while another is worked in: it can be moved and zoomed, but not edited.
    fn watch(&mut self, ui: &mut Ui, i: usize, blocked: bool) {
        // Reports, part editors and the 3D view draw the active document, so make it that meanwhile.
        let (active, cursor, tool) = (self.active, self.cursor_mils, std::mem::replace(&mut self.tool, tools::Tool::Select));
        self.active = i;
        // A pause is for the tool in the other window.
        let pause = (std::mem::take(&mut self.opts.paused), self.opts.paused_layer, self.opts.pointer);
        let own = !matches!(self.docs[i].key, DocKey::Design(..));
        if own {
            self.canvas(ui, blocked);
        }
        let drawn = own || self.v3_canvas(ui, blocked);
        if self.active == i {
            (self.active, self.tool) = (active, tool);
        }
        self.cursor_mils = cursor;
        (self.opts.paused, self.opts.paused_layer, self.opts.pointer) = pause;
        if drawn {
            return;
        }
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let doc = &mut self.docs[i];
        if let (Some(how), Some(free)) = (doc.fit, docking::uncovered()) {
            tiles::fit(doc, &self.session.project, rect, free.intersect(rect), how);
        }
        doc.navigate(&resp, !blocked);
        self.tile_picture(ui, rect, i);
    }
}

#[cfg(test)]
mod tests {
    use super::popout::fake;
    use super::*;
    use egui::ViewportCommand;
    use coppercraft_engine::{Sel, autosave};
    use coppercraft_model::geom::{Point, pt};
    use egui::{Key, Modifiers, Pos2, pos2};
    use serde_json::{Value, json};

    thread_local! {
        /// The part of the last drawn document window its panels leave to the canvas.
        pub(super) static CANVAS: std::cell::Cell<Rect> = const { std::cell::Cell::new(Rect::NOTHING) };
    }

    /// The LED board example, saved, with its sheet in the main window and its board in another.
    struct Rig {
        ctx: Context,
        shell: Shell,
        dir: std::path::PathBuf,
        sheet: usize,
        board: usize,
        /// Where the middle of each document is drawn in its window.
        middle: [Pos2; 2],
        own: Vec<fake::Seen>,
        text: Vec<(String, Rect)>,
    }

    fn press(key: Key, modifiers: Modifiers) -> Vec<Event> {
        vec![Event::ModifiersChanged(modifiers), Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]
    }

    fn minimised(close: bool) -> egui::RawInput {
        let mut input = fake::main(vec![], close);
        input.viewports.values_mut().for_each(|v| v.minimized = Some(true));
        input
    }

    /// What `Shell::ui` does with the documents, without the menus and the system around it.
    fn draw(shell: &mut Shell, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        shell.cross_frame();
        shell.cross_follow(&ctx);
        shell.jobs_frame(&ctx);
        shell.windows_frame(&ctx);
        shell.handle_keys(&ctx);
        shell.doc_tab_strip(ui);
        if let Some(i) = shell.main_doc().filter(|&i| shell.docs[i].kind == DocKind::Pcb) {
            shell.layer_strip(ui, i);
        }
        shell.docks(ui, |shell, ui, _, blocked| shell.documents(ui, blocked));
        shell.rules_editor(&ctx);
        shell.eco_window(&ctx);
        shell.recovery(&ctx);
        shell.windows_show(&ctx);
        shell.finish_key_save(&ctx);
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let ctx = fake::context();
            let mut shell = Shell::new(&ctx, None);
            let steps: Vec<Value> = serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap();
            for s in steps.iter().filter(|s| !s["command"].as_str().unwrap().starts_with("export.")) {
                shell.session.run(s["command"].as_str().unwrap(), s["params"].clone()).unwrap();
            }
            let dir = std::env::temp_dir().join(format!("cc-doc-windows-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            shell.session.track_document_saves();
            shell.engine_now("project.save", json!({"path": dir.join("Led.ccprj")})).unwrap();
            shell.rebuild_docs();
            shell.home.active = false;
            shell.dev.frame = 1;
            let at = |kind| shell.docs.iter().position(|d| d.kind == kind).unwrap();
            let (sheet, board) = (at(DocKind::Schematic), at(DocKind::Pcb));
            shell.active = sheet;
            let mut rig = Self { ctx, shell, dir, sheet, board, middle: [Pos2::ZERO; 2], own: vec![], text: vec![] };
            (0..3).for_each(|_| rig.main(vec![]));
            rig
        }

        /// With the board in a window of its own.
        fn apart(name: &str) -> Self {
            let mut rig = Self::new(name);
            rig.shell.window_open(rig.board, beside(&rig.ctx));
            (0..3).for_each(|_| rig.main(vec![]));
            let at = pos2(300.0, 200.0);
            rig.other(vec![Event::PointerMoved(at)]);
            rig.middle[1] = rig.middle_from(at);
            // A press beside everything turns to the sheet.
            let at = docking::uncovered().unwrap().left_bottom() + vec2(12.0, -12.0);
            fake::click(at).into_iter().for_each(|e| rig.main(e));
            assert_eq!(rig.shell.active, rig.sheet, "a press in the main window turns to its document");
            rig.middle[0] = rig.middle_from(at);
            rig
        }

        fn middle_from(&self, pointer: Pos2) -> Pos2 {
            let (doc, world) = (&self.shell.docs[self.shell.active], self.shell.cursor_mils.expect("the pointer is on the canvas"));
            pointer - vec2(world.x - doc.centre.x, doc.centre.y - world.y) * doc.zoom
        }

        fn main(&mut self, events: Vec<Event>) {
            (self.text, self.own) = fake::pass(&self.ctx, events, |ui| draw(&mut self.shell, ui));
        }

        /// A frame with `events` for the other window.
        fn other(&mut self, events: Vec<Event>) {
            fake::send(events, false);
            self.main(vec![]);
        }

        /// Click the board or sheet at a place on it, first told of the `held` modifier keys.
        fn click(&mut self, board: bool, at: Point, held: Modifiers) {
            let doc = &self.shell.docs[if board { self.board } else { self.sheet }];
            let mil = |c: i64| c as f32 / crate::view::NM_PER_MIL;
            let at = doc.to_screen(Rect::from_center_size(self.middle[usize::from(board)], Vec2::ZERO), pos2(mil(at.x), mil(at.y)));
            for mut events in fake::click(at) {
                events.insert(0, Event::ModifiersChanged(held));
                if board { self.other(events) } else { self.main(events) }
            }
            self.main(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        }

        fn sheet_part(&self, name: &str) -> (u64, Point) {
            self.shell.session.project.sheets[0].items.iter().find_map(|i| match &i.kind {
                coppercraft_model::sch::Kind::Component(c) if c.designator == name => Some((i.id.0, c.placement.at)),
                _ => None,
            }).unwrap()
        }

        fn board_part(&self, name: &str) -> Option<(u64, Point)> {
            self.shell.session.project.boards[0].components.iter().find(|c| c.designator == name).map(|c| (c.id.0, c.placement.at))
        }

        fn title(&self) -> &str {
            &self.own[0].title
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_tab_dragged_out_opens_there_and_comes_back_when_closed() {
        let mut rig = Rig::new("drag");
        let name = rig.shell.docs[rig.board].name.clone();
        let tab = |rig: &Rig| rig.text.iter().find(|t| t.0.as_str() == name && t.1.center().y < 40.0).map(|t| t.1);
        let to = pos2(fake::MAIN.right() + 400.0, 300.0);
        let from = tab(&rig).expect("the board's tab").center();
        fake::drag(from, to).into_iter().for_each(|e| rig.main(e));
        rig.main(vec![]);
        assert_eq!((rig.own.len(), rig.title()), (1, name.as_str()));
        assert!(rig.own[0].rect.unwrap().expand(1.0).contains(to + vec2(100.0, 50.0)), "opens where it was let go");
        assert!(tab(&rig).is_none(), "its tab went with it");
        assert_eq!((rig.shell.active, rig.shell.main_doc()), (rig.board, Some(rig.sheet)));
        fake::send(vec![], true);
        rig.main(vec![]);
        rig.main(vec![]);
        assert!(rig.own.is_empty() && tab(&rig).is_some(), "the tab is back");
        assert_eq!(rig.shell.active, rig.sheet, "the main window keeps its document");
    }

    /// In a window of its own, or in a tile beside the sheet, 3D and back keep the place.
    #[test]
    fn a_board_in_a_window_or_a_tile_keeps_its_place_in_3d() {
        for tiled in [false, true] {
            let mut rig = if tiled { Rig::new("place-tile") } else { Rig::apart("place-window") };
            if tiled {
                rig.shell.dispatch("window.tile_vertically");
            }
            rig.shell.work_in(&rig.ctx, rig.board);
            (0..3).for_each(|_| rig.main(vec![]));
            let doc = &mut rig.shell.docs[rig.board];
            (doc.centre, doc.zoom, doc.fit) = (pos2(500.0, 400.0), 3.0, None);
            rig.main(vec![]);
            // In a window it is in 3D while the sheet is worked in too. Such a tile shows it in 2D.
            for worked in [rig.board, if tiled { rig.board } else { rig.sheet }] {
                rig.shell.active = rig.board;
                rig.shell.dispatch("view.3d_layout_mode");
                rig.shell.active = worked;
                let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
                let (place, zoom) = loop {
                    rig.main(vec![]);
                    rig.shell.v3_poll();
                    rig.shell.active = rig.board;
                    if let Some(view) = rig.shell.v3_middle() {
                        break view;
                    }
                    rig.shell.active = worked;
                    assert!(std::time::Instant::now() < end, "tiled {tiled}, {worked}: no scene");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                };
                assert!(place.distance(pos2(500.0, 400.0)) < 0.5 && (zoom - 3.0).abs() < 0.01, "tiled {tiled}: {place:?} {zoom}");
                rig.shell.dispatch("view.2d_layout_mode");
                rig.main(vec![]);
                let doc = &rig.shell.docs[rig.board];
                assert_eq!((doc.centre, doc.zoom, doc.fit.is_none()), (pos2(500.0, 400.0), 3.0, true), "tiled {tiled}");
            }
        }
    }

    /// Put the view of document `i` far from everything.
    fn lose(rig: &mut Rig, i: usize) {
        let doc = &mut rig.shell.docs[i];
        (doc.centre, doc.zoom, doc.fit) = (pos2(-90_000.0, -90_000.0), 0.2, None);
        (0..2).for_each(|_| rig.main(vec![]));
    }

    fn view_of(rig: &Rig, i: usize) -> (Pos2, f32) {
        (rig.shell.docs[i].centre, rig.shell.docs[i].zoom)
    }

    /// Whether the middle of the view of document `i` is at `at`, give or take the panels.
    fn looks_at(rig: &Rig, i: usize, at: Point) -> bool {
        let doc = &rig.shell.docs[i];
        let (canvas, free) = doc.drawn.expect("drawn");
        let mil = |c: i64| c as f32 / crate::view::NM_PER_MIL;
        free.contains(doc.to_screen(canvas, pos2(mil(at.x), mil(at.y))))
    }

    fn cross_probing(on: bool) {
        let mut p = super::super::prefs::get();
        p.cross_select = on;
        super::super::prefs::store(&p).unwrap();
    }

    #[test]
    fn the_other_window_moves_to_the_part_and_not_back() {
        let mut rig = Rig::apart("follow");
        let (_, sheet_at) = rig.sheet_part("R1");
        let (_, board_at) = rig.board_part("R1").unwrap();
        let board = rig.board;
        lose(&mut rig, board);
        let sheet_was = view_of(&rig, rig.sheet);
        rig.click(false, sheet_at, Modifiers::NONE);
        rig.main(vec![]);
        assert!(looks_at(&rig, rig.board, board_at), "{:?}", view_of(&rig, rig.board));
        assert_eq!(view_of(&rig, rig.sheet), sheet_was, "the view clicked in stays");
        // Turning to the board's window and picking the same part there moves nothing.
        let board_was = view_of(&rig, rig.board);
        rig.shell.work_in(&rig.ctx, rig.board);
        (0..3).for_each(|_| rig.main(vec![]));
        assert_eq!((view_of(&rig, rig.board), view_of(&rig, rig.sheet)), (board_was, sheet_was));
    }

    #[test]
    fn a_part_in_plain_view_moves_nothing() {
        let mut rig = Rig::apart("still");
        let (_, sheet_at) = rig.sheet_part("R1");
        let (_, board_at) = rig.board_part("R1").unwrap();
        let doc = &mut rig.shell.docs[rig.board];
        let mil = |c: i64| c as f32 / crate::view::NM_PER_MIL;
        (doc.centre, doc.zoom, doc.fit) = (pos2(mil(board_at.x), mil(board_at.y)), 3.0, None);
        rig.main(vec![]);
        let was = view_of(&rig, rig.board);
        rig.click(false, sheet_at, Modifiers::NONE);
        rig.main(vec![]);
        assert_eq!(view_of(&rig, rig.board), was);
    }

    #[test]
    fn nothing_moves_during_a_drag_or_with_cross_probing_off() {
        let mut rig = Rig::apart("hold");
        let (r1, _) = rig.sheet_part("R1");
        let board = rig.board;
        lose(&mut rig, board);
        let was = view_of(&rig, rig.board);
        rig.shell.drag = Some(pt(0, 0));
        rig.shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: 0, id: r1 }]})).unwrap();
        (0..3).for_each(|_| rig.main(vec![]));
        assert_eq!(view_of(&rig, rig.board), was, "a drag is under way");
        rig.shell.drag = None;
        (0..3).for_each(|_| rig.main(vec![]));
        assert_ne!(view_of(&rig, rig.board), was, "let go, it moves");

        cross_probing(false);
        lose(&mut rig, board);
        let was = view_of(&rig, rig.board);
        let (c1, _) = rig.sheet_part("C1");
        rig.shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: 0, id: c1 }]})).unwrap();
        (0..3).for_each(|_| rig.main(vec![]));
        assert_eq!(view_of(&rig, rig.board), was, "cross probing is off");
        cross_probing(true);
    }

    #[test]
    fn a_double_click_centres_the_part_even_in_plain_view() {
        let mut rig = Rig::apart("double");
        let (_, sheet_at) = rig.sheet_part("R1");
        let (_, board_at) = rig.board_part("R1").unwrap();
        let mil = |c: i64| c as f32 / crate::view::NM_PER_MIL;
        let doc = &mut rig.shell.docs[rig.board];
        (doc.centre, doc.zoom, doc.fit) = (pos2(mil(board_at.x) + 20.0, mil(board_at.y)), 3.0, None);
        // Past the time a press would count as more of the clicks before.
        (0..30).for_each(|_| rig.main(vec![]));
        let was = view_of(&rig, rig.board);
        rig.click(false, sheet_at, Modifiers::NONE);
        rig.main(vec![]);
        assert_eq!(view_of(&rig, rig.board), was, "one click leaves a part that is in view");
        rig.click(false, sheet_at, Modifiers::NONE);
        (0..2).for_each(|_| rig.main(vec![]));
        assert_ne!(view_of(&rig, rig.board), was);
        assert!(looks_at(&rig, rig.board, board_at), "{:?}", view_of(&rig, rig.board));
        assert_eq!(rig.shell.active, rig.sheet, "and opens nothing");
    }

    #[test]
    fn the_button_opens_the_other_document_at_the_part_in_its_own_window_or_tab() {
        // Cross probing off: the button is asked for.
        cross_probing(false);
        for apart in [false, true] {
            let mut rig = if apart { Rig::apart("button-apart") } else { Rig::new("button") };
            let ((sheet_r1, _), (board_r1, at)) = (rig.sheet_part("R1"), rig.board_part("R1").unwrap());
            if apart {
                let board = rig.board;
                lose(&mut rig, board);
            }
            rig.shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: 0, id: sheet_r1 }]})).unwrap();
            (0..2).for_each(|_| rig.main(vec![]));
            rig.shell.show_parts(&[Sel::Board { board: 0, id: board_r1 }]);
            (0..4).for_each(|_| rig.main(vec![]));
            assert_eq!(rig.shell.active, rig.board);
            assert_eq!(rig.shell.is_out(rig.board), apart, "the window that has it");
            assert_eq!(rig.shell.session.selection, [Sel::Board { board: 0, id: board_r1 }]);
            assert_eq!(rig.shell.marked_on(rig.board), [Sel::Board { board: 0, id: board_r1 }]);
            assert!(looks_at(&rig, rig.board, at), "apart {apart}: {:?}", view_of(&rig, rig.board));
        }
        cross_probing(true);
    }

    #[test]
    fn properties_of_a_part_offers_the_other_document() {
        let mut rig = Rig::new("offer");
        let shown = |rig: &mut Rig, sel: Sel| {
            rig.shell.session.run("edit.select", json!({"items": [sel]})).unwrap();
            let ctx = egui::Context::default();
            let shell = &mut rig.shell;
            crate::shell::bom_tests::painted(&ctx, egui::vec2(320.0, 1200.0), |ui| shell.show_other_button(ui)).into_iter().map(|t| t.0).collect::<Vec<_>>()
        };
        let ((sheet_r1, _), (board_r1, _)) = (rig.sheet_part("R1"), rig.board_part("R1").unwrap());
        assert_eq!(shown(&mut rig, Sel::Sheet { sheet: 0, id: sheet_r1 }), ["Show on Board"]);
        assert_eq!(shown(&mut rig, Sel::Board { board: 0, id: board_r1 }), ["Show on Schematic"]);
    }

    #[test]
    fn a_piece_of_a_part_lights_the_whole_part_on_both_sides() {
        let mut rig = Rig::apart("piece");
        let ((sheet_r1, _), (board_r1, _)) = (rig.sheet_part("R1"), rig.board_part("R1").unwrap());
        let (sheet, board) = (Sel::Sheet { sheet: 0, id: sheet_r1 }, Sel::Board { board: 0, id: board_r1 });
        // The designator on the sheet.
        rig.shell.pick_texts(vec!["D:R1".into()]);
        (0..2).for_each(|_| rig.main(vec![]));
        assert_eq!(rig.shell.marked_on(rig.sheet), [sheet]);
        assert_eq!(rig.shell.marked_on(rig.board), [board]);
        // A pad or a text of the footprint on the board.
        let item = rig.shell.session.project.boards[0].components.iter().find(|c| c.id.0 == board_r1).unwrap().footprint.items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).unwrap().id.0;
        rig.shell.work_in(&rig.ctx, rig.board);
        rig.shell.session.run("edit.select", json!({"items": [Sel::Part { board: 0, id: board_r1, item }]})).unwrap();
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(rig.shell.marked_on(rig.board).contains(&board), "{:?}", rig.shell.marked_on(rig.board));
        assert_eq!(rig.shell.marked_on(rig.sheet), [sheet]);
    }

    #[test]
    fn parts_and_nets_picked_in_one_window_light_up_in_the_other() {
        let mut rig = Rig::apart("probe");
        let (sheet_r1, _) = rig.sheet_part("R1");
        let (board_r1, at) = rig.board_part("R1").unwrap();
        rig.click(true, at, Modifiers::NONE);
        assert_eq!(rig.shell.active, rig.board, "the first click turns to that window");
        assert_eq!(rig.shell.session.selection, [Sel::Board { board: 0, id: board_r1 }], "and selects");
        assert_eq!(rig.shell.marked_on(rig.sheet), [Sel::Sheet { sheet: 0, id: sheet_r1 }]);

        let ((sheet_c1, at), (board_c1, _)) = (rig.sheet_part("C1"), rig.board_part("C1").unwrap());
        let before = rig.own[0].shapes;
        rig.click(false, at, Modifiers::NONE);
        assert_eq!((rig.shell.active, rig.shell.main_doc()), (rig.sheet, Some(rig.sheet)));
        assert!(rig.shell.session.selection.contains(&Sel::Sheet { sheet: 0, id: sheet_c1 }), "{:?}", rig.shell.session.selection);
        assert_eq!(rig.shell.marked_on(rig.board), [Sel::Board { board: 0, id: board_c1 }]);
        assert!(before > 20 && rig.own[0].shapes > 20, "the board stays drawn: {before}, {}", rig.own[0].shapes);

        // Ctrl+click on the track between J1 and C1, then on the ground wire under J1.
        rig.click(true, pt(6_500_000, 8_770_000), Modifiers::COMMAND);
        assert_eq!((rig.shell.active, rig.shell.cross.net.as_deref()), (rig.board, Some("VIN")));
        let mil = 25_400;
        rig.click(false, pt(4300 * mil, 4000 * mil), Modifiers::COMMAND);
        assert_eq!((rig.shell.active, rig.shell.cross.net.as_deref()), (rig.sheet, Some("GND")));
        let ground = rig.shell.session.project.boards[0].net("GND");
        assert_eq!(rig.shell.net_hl.map(|h| h.1), ground, "lit on the board too");
    }

    #[test]
    fn keys_act_on_the_window_they_are_pressed_in_and_undo_and_saving_show_in_both() {
        let mut rig = Rig::apart("keys");
        let (_, at) = rig.board_part("R1").unwrap();
        rig.click(true, at, Modifiers::NONE);
        rig.other(press(Key::Delete, Modifiers::NONE));
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(rig.board_part("R1").is_none(), "deleted from its window");
        assert!(rig.title().ends_with(" *") && rig.shell.session.dirty, "{}", rig.title());
        rig.main(press(Key::Z, Modifiers::COMMAND | Modifiers::CTRL));
        assert_eq!(rig.shell.active, rig.sheet, "a key in the main window is for its document");
        assert!(rig.board_part("R1").is_some(), "undone from the other window");
        rig.shell.session.dirty = true;
        rig.shell.engine_now("project.save", json!({"path": rig.dir.join("Led.ccprj")})).unwrap();
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(!rig.title().ends_with('*'), "{}", rig.title());

        // The same key on the sheet leaves the board alone.
        let (_, at) = rig.sheet_part("C1");
        rig.click(false, at, Modifiers::NONE);
        rig.main(press(Key::Delete, Modifiers::NONE));
        assert!(rig.board_part("C1").is_some());
        assert!(!rig.shell.session.project.sheets[0].items.iter().any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "C1")));
    }

    #[test]
    fn closing_a_document_window_with_unsaved_changes_keeps_them() {
        let mut rig = Rig::apart("close-own");
        rig.shell.engine("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["12mm", "9mm"]})).unwrap();
        rig.main(vec![]);
        assert!(rig.title().ends_with(" *"));
        fake::send(vec![], true);
        rig.main(vec![]);
        rig.main(vec![]);
        assert!(rig.own.is_empty() && !rig.shell.quitting());
        assert!(rig.shell.session.dirty && rig.shell.document_changed(DocKind::Pcb, crate::shell::Page::Design(0)));
        assert_eq!(rig.board_part("R1").unwrap().1, pt(12_000_000, 9_000_000));
        assert!(rig.shell.docs.iter().any(|d| d.kind == DocKind::Pcb), "still open, as a tab");
    }

    #[test]
    fn closing_the_main_window_with_unsaved_changes_asks_and_keeps_every_window() {
        for hidden in [false, true] {
            let mut rig = Rig::apart(if hidden { "close-hidden" } else { "close-main" });
            rig.shell.engine("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["12mm", "9mm"]})).unwrap();
            let commands = if hidden {
                let out = rig.ctx.run_logic(&minimised(true), |ctx| rig.shell.background(ctx));
                out.viewport_commands[&ViewportId::ROOT].clone()
            } else {
                let mut out = rig.ctx.run_ui(fake::main(vec![], true), |ui| draw(&mut rig.shell, ui));
                out.textures_delta.clear();
                out.viewport_output[&ViewportId::ROOT].commands.clone()
            };
            assert!(commands.contains(&ViewportCommand::CancelClose), "hidden {hidden}: {commands:?}");
            assert!(commands.contains(&ViewportCommand::Minimized(false)) && commands.contains(&ViewportCommand::Focus));
            (0..3).for_each(|_| rig.main(vec![]));
            assert!(rig.shell.quitting() && rig.shell.session.dirty);
            assert!(rig.text.iter().any(|t| t.0 == "Save changes?"), "the main window asks");
            assert_eq!(rig.own.len(), 1, "the board's window stays");
        }
    }

    #[test]
    fn autosave_goes_on_with_the_windows_minimised() {
        let mut rig = Rig::apart("autosave");
        let file = rig.dir.join("Led.ccprj");
        for i in 0..25 {
            rig.shell.engine("pcb.component.place", json!({"board": 0, "designator": "R1", "at": [format!("{}mm", 10.0 + 0.1 * f64::from(i)), "9mm"]})).unwrap();
        }
        assert!(autosave::pending(&rig.shell.session, Some(&file)).is_none());
        let _ = rig.ctx.run_logic(&minimised(false), |ctx| rig.shell.background(ctx));
        assert!(autosave::pending(&rig.shell.session, Some(&file)).is_some(), "saved without a frame being drawn");
    }

    /// Type into the value of R1 in Properties, which is in the main window.
    fn type_value(rig: &mut Rig, board: bool) {
        let at = if board { rig.board_part("R1").unwrap().1 } else { rig.sheet_part("R1").1 };
        rig.click(board, at, Modifiers::NONE);
        rig.shell.show_panel("view.panel.properties");
        (0..3).for_each(|_| rig.main(vec![]));
        let right = docking::uncovered().unwrap().right();
        for y in (80..900).step_by(12) {
            fake::click(pos2(right + 180.0, y as f32)).into_iter().for_each(|e| rig.main(e));
            if rig.ctx.text_edit_focused() {
                return rig.main(vec![Event::Text("QZX".into())]);
            }
        }
        panic!("no field in Properties");
    }

    fn typed(rig: &Rig) -> usize {
        serde_json::to_string(&rig.shell.session.project).unwrap().matches("QZX").count()
    }

    /// Type "QZX" into the Comment of R1 in the board window's Properties, without committing it.
    fn type_in_window(rig: &mut Rig) {
        let (_, at) = rig.board_part("R1").unwrap();
        rig.click(true, at, Modifiers::NONE);
        (0..3).for_each(|_| rig.main(vec![]));
        let label = rig.own[0].text.iter().find(|t| t.0 == "Comment").expect("the Comment field in the window's Properties").1;
        let at = pos2(label.left() + 110.0, label.center().y);
        for events in fake::click(at) {
            rig.other(events);
        }
        rig.other(vec![Event::Text("QZX".into())]);
    }

    #[test]
    fn a_press_in_another_window_keeps_what_was_being_typed() {
        // From the sheet to the board's window, in the window already worked in, and back to the main one.
        for (field, press) in [(false, true), (true, true), (true, false)] {
            let mut rig = Rig::apart(&format!("typed-{field}-{press}"));
            type_value(&mut rig, field);
            assert_eq!(typed(&rig), 0);
            let at = if press { rig.board_part("C1").unwrap().1 } else { rig.sheet_part("C1").1 };
            rig.click(press, at, Modifiers::NONE);
            (0..3).for_each(|_| rig.main(vec![]));
            assert!(typed(&rig) > 0, "{field} {press}: the edit is lost");
            assert!(!rig.ctx.text_edit_focused(), "{field} {press}: the field still has the keyboard");
            assert_eq!(rig.shell.active, if press { rig.board } else { rig.sheet }, "{field} {press}");
            let c1 = if press { rig.board_part("C1").unwrap().0 } else { rig.sheet_part("C1").0 };
            let picked = |s: &Sel| matches!(*s, Sel::Board { id, .. } | Sel::Sheet { id, .. } if id == c1);
            assert!(rig.shell.session.selection.iter().any(picked), "{field} {press}: the same click selects");
        }
    }

    /// The board's window with a track under way, and Tab pressed.
    fn paused(rig: &mut Rig) {
        let (_, at) = rig.board_part("C1").unwrap();
        rig.click(true, at, Modifiers::NONE);
        rig.shell.dispatch("pcb.route.interactive");
        rig.shell.live_click(pt(6_500_000, 8_770_000), None);
        rig.other(press(Key::Tab, Modifiers::NONE));
        assert!(rig.shell.opts.paused && rig.shell.live.is_some(), "Tab pauses it");
        (0..3).for_each(|_| rig.main(vec![]));
    }

    fn says_paused(text: &[(String, Rect)]) -> bool {
        text.iter().any(|t| t.0.starts_with("Paused."))
    }

    #[test]
    fn a_paused_track_waits_in_its_window_whatever_the_main_one_shows() {
        for stack in [false, true] {
            let mut rig = Rig::apart(&format!("paused-{stack}"));
            if stack {
                rig.shell.st_open(0);
                (0..3).for_each(|_| rig.main(vec![]));
                assert_eq!(rig.shell.main_doc(), Some(rig.shell.active));
            }
            paused(&mut rig);
            assert!(rig.shell.opts.paused && rig.shell.live.is_some(), "stack {stack}: still paused");
            assert!(says_paused(&rig.own[0].text) && !says_paused(&rig.text), "stack {stack}: said in the board's window only: {:?}", rig.own[0].text);
            rig.other(press(Key::Escape, Modifiers::NONE));
            rig.main(vec![]);
            assert!(!rig.shell.opts.paused && rig.shell.live.is_some(), "stack {stack}: Esc in that window carries on");
            assert_eq!(rig.shell.active, rig.board);
        }
    }

    #[test]
    fn closing_a_document_goes_to_one_of_the_same_window_and_opening_it_again_makes_a_tab() {
        let mut rig = Rig::apart("close-next");
        rig.shell.engine("sch.sheet.add", json!({"name": "Two"})).unwrap();
        rig.shell.rebuild_docs();
        let two = rig.shell.docs.iter().position(|d| d.name.contains("Two")).unwrap();
        assert!(two > rig.board && rig.board > rig.sheet, "the board is between the sheets");
        rig.shell.work_in(&rig.ctx.clone(), two);
        rig.main(vec![]);
        rig.shell.dt_finish_close(vec![rig.shell.docs[two].key.clone()]);
        (0..2).for_each(|_| rig.main(vec![]));
        assert_eq!((rig.shell.active, rig.own.len()), (rig.sheet, 1), "not the board, which is in the other window");

        // The board's own window closes with its document; the main window keeps what it shows.
        rig.shell.pn_open_doc(DocKind::Schematic, 1);
        rig.shell.work_in(&rig.ctx.clone(), rig.sheet);
        rig.main(vec![]);
        let (_, at) = rig.board_part("R1").unwrap();
        rig.click(true, at, Modifiers::NONE);
        assert_eq!(rig.shell.active, rig.board);
        rig.shell.dt_finish_close(vec![rig.shell.docs[rig.board].key.clone()]);
        (0..2).for_each(|_| rig.main(vec![]));
        assert_eq!((rig.shell.active, rig.own.len()), (rig.sheet, 0));
        rig.shell.pn_open_doc(DocKind::Pcb, 0);
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(rig.own.is_empty() && rig.shell.kind() == DocKind::Pcb && rig.shell.main_doc() == Some(rig.shell.active));
    }

    #[test]
    fn a_dialog_opened_from_a_document_window_comes_forward_and_leaves_that_document_active() {
        for (open, title) in [((|s| s.open_rules_editor(0)) as fn(&mut Shell), "PCB Rules and Constraints Editor"), (|s| s.open_eco(0), "Review Changes")] {
            let mut rig = Rig::apart(&format!("dialog-{}", title.len()));
            let (_, at) = rig.board_part("R1").unwrap();
            rig.click(true, at, Modifiers::NONE);
            assert_eq!(rig.shell.active, rig.board);
            let own = rig.shell.window_of(rig.board);
            open(&mut rig.shell);
            let mut forward = 0;
            for _ in 0..100 {
                let mut input = fake::main(vec![], false);
                input.viewports.insert(own, egui::ViewportInfo { focused: Some(true), ..Default::default() });
                let mut out = rig.ctx.run_ui(input, |ui| draw(&mut rig.shell, ui));
                out.textures_delta.clear();
                forward += out.viewport_output[&ViewportId::ROOT].commands.iter().filter(|c| **c == ViewportCommand::Focus).count();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let up = |rig: &mut Rig| {
                rig.main(vec![Event::PointerMoved(fake::MAIN.center())]);
                rig.text.iter().any(|t| t.0.starts_with(title))
            };
            assert!(up(&mut rig), "{title} is in the main window: {:?}", rig.text);
            assert_eq!(forward, 1, "{title} brings the main window forward, once");
            rig.main(press(Key::Escape, Modifiers::NONE));
            assert!(!up(&mut rig), "Esc closes {title}");
            assert_eq!(rig.shell.active, rig.board, "the key was for {title}, not for the sheet behind it");
        }
    }

    #[test]
    fn the_list_of_what_a_click_could_mean_is_in_the_window_that_was_clicked() {
        let mut rig = Rig::apart("picker");
        let (_, at) = rig.board_part("R1").unwrap();
        let mm = |nm: i64| format!("{}mm", nm as f64 / 1e6);
        rig.shell.engine("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(at.x - 3_000_000), mm(at.y)], [mm(at.x + 3_000_000), mm(at.y)]], "width": "0.25mm"})).unwrap();
        (0..3).for_each(|_| rig.main(vec![]));
        rig.click(true, at, Modifiers::NONE);
        assert!(rig.shell.pick_list_live(), "{:?}", rig.shell.session.selection);
        let says = |text: &[(String, Rect)]| text.iter().any(|t| t.0.contains("R1") && t.0.len() > 2);
        assert!(!says(&rig.text), "not in the main window");
        let first = rig.shell.session.selection.clone();
        rig.other(press(Key::Tab, Modifiers::NONE));
        rig.main(vec![]);
        assert!(rig.shell.pick_list_live() && rig.shell.session.selection != first, "Tab takes the next one");
        rig.other(press(Key::ArrowDown, Modifiers::NONE));
        rig.main(vec![]);
        let next = rig.shell.pick_list_row().expect("Down lights another");
        assert!(!rig.ctx.egui_wants_keyboard_input());
        rig.other(press(Key::Enter, Modifiers::NONE));
        rig.main(vec![]);
        assert!(!rig.shell.pick_list_live());
        assert_eq!(rig.shell.session.selection, [next], "Enter takes it");
    }

    #[test]
    fn recovery_asks_in_the_main_window_and_the_document_windows_wait() {
        let mut rig = Rig::apart("recover");
        let file = rig.dir.join("Led.ccprj");
        rig.shell.engine("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["12mm", "9mm"]})).unwrap();
        autosave::write(&rig.shell.session).unwrap();
        rig.shell.offer_recovery(Some(&file));
        (0..3).for_each(|_| rig.main(vec![]));
        assert!(rig.text.iter().any(|t| t.0 == "Recover unsaved work?"));
        let (_, at) = rig.board_part("C1").unwrap();
        rig.click(true, at, Modifiers::NONE);
        assert_eq!((rig.shell.active, rig.own.len()), (rig.sheet, 1), "the board waits for the answer");
        let button = rig.text.iter().find(|t| t.0 == "Recover").expect("its button").1.center();
        fake::click(button).into_iter().for_each(|e| rig.main(e));
        (0..3).for_each(|_| rig.main(vec![]));
        assert_eq!(rig.board_part("R1").unwrap().1, pt(12_000_000, 9_000_000));
        assert!(rig.shell.session.dirty && rig.own.len() == rig.shell.windows.open.len());
    }

    #[test]
    fn a_command_that_shows_a_document_brings_its_window_up() {
        let mut rig = Rig::apart("front");
        rig.shell.pn_open_doc(DocKind::Pcb, 0);
        let mut out = rig.ctx.run_ui(fake::main(vec![], false), |ui| draw(&mut rig.shell, ui));
        out.textures_delta.clear();
        let own = rig.shell.window_of(rig.board);
        assert!(own != ViewportId::ROOT && out.viewport_output[&own].commands.contains(&ViewportCommand::Focus));
    }

    /// #1121: going to 3D and back leaves the panels as they were, with Layers and Display in
    /// front, docked or floating, and with the board in a window of its own.
    #[test]
    fn three_d_and_back_keeps_the_panels() {
        for (float, apart) in [(false, false), (true, false), (false, true)] {
            let mut rig = if apart { Rig::apart("vc") } else { Rig::new("vc") };
            rig.shell.work_in(&rig.ctx, rig.board);
            rig.shell.show_panel("view.panel.view_configuration");
            let settle = |rig: &mut Rig| for _ in 0..25 {
                rig.shell.auto_panels();
                rig.main(vec![]);
                rig.shell.v3_poll();
            };
            settle(&mut rig);
            if float {
                rig.shell.docking.as_mut().unwrap().float_for_test("view.panel.view_configuration");
                settle(&mut rig);
            }
            let was = rig.shell.panel_state();
            assert!(was.1.iter().any(|p| p == "view.panel.view_configuration"), "in front: {:?}", was.1);
            for (key, in_3d) in [(Key::Num3, true), (Key::Num2, false), (Key::Num3, true), (Key::Num2, false)] {
                // Pressed and let go: a key still down counts as repeating.
                for pressed in [true, false] {
                    let event = vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }];
                    if apart { rig.other(event) } else { rig.main(event) }
                }
                settle(&mut rig);
                assert_eq!(rig.shell.v3_shows(rig.board), in_3d, "float {float} apart {apart}");
                assert_eq!(rig.shell.panel_state(), was, "float {float} apart {apart}: {}", key.name());
            }
            rig.shell.v3_reset();
        }
    }

    #[test]
    fn a_second_document_moved_into_a_window_is_a_tab_and_closing_brings_both_back() {
        let mut rig = Rig::apart("tabs");
        let (sheet, board) = (rig.sheet, rig.board);
        let (sheet_key, board_key) = (rig.shell.docs[sheet].key.clone(), rig.shell.docs[board].key.clone());
        let (sheet_name, board_name) = (rig.shell.docs[sheet].name.clone(), rig.shell.docs[board].name.clone());
        rig.shell.tabs_move(&sheet_key, &board_key, false);
        (0..3).for_each(|_| rig.main(vec![]));
        assert!(rig.shell.is_out(sheet) && rig.shell.is_out(board) && rig.shell.windows.open.len() == 1, "both are in the window");
        let tab = |rig: &Rig, name: &str| rig.own[0].text.iter().find(|t| t.0.as_str() == name && t.1.center().y < 40.0).map(|t| t.1);
        assert!(tab(&rig, &sheet_name).is_some() && tab(&rig, &board_name).is_some(), "both are tabs: {:?}", rig.own[0].text);
        let at = tab(&rig, &board_name).unwrap().center();
        for events in fake::click(at) {
            rig.other(events);
        }
        (0..2).for_each(|_| rig.main(vec![]));
        assert_eq!(rig.shell.active, board, "the clicked tab is shown");
        assert_eq!(rig.shell.windows.open[0].shown, board_key);
        fake::send(vec![], true);
        rig.main(vec![]);
        rig.main(vec![]);
        assert!(rig.own.is_empty() && !rig.shell.is_out(sheet) && !rig.shell.is_out(board), "closing the window puts both back");
        let main_tab = |rig: &Rig, name: &str| rig.text.iter().any(|t| t.0.as_str() == name && t.1.center().y < 40.0);
        assert!(main_tab(&rig, &sheet_name) && main_tab(&rig, &board_name), "both tabs are in the main window: {:?}", rig.text);
    }

    #[test]
    fn a_value_typed_in_the_windows_properties_changes_the_part() {
        let mut rig = Rig::apart("window-props");
        type_in_window(&mut rig);
        let (_, c1) = rig.board_part("C1").unwrap();
        rig.click(true, c1, Modifiers::NONE);
        (0..3).for_each(|_| rig.main(vec![]));
        assert!(typed(&rig) > 0, "the part's value changed");
    }

    #[test]
    fn the_tool_bar_is_in_the_document_window_when_it_is_active() {
        let mut rig = Rig::apart("toolbar");
        rig.shell.work_in(&rig.ctx, rig.board);
        (0..3).for_each(|_| rig.main(vec![]));
        let rect = rig.own[0].rect.expect("the window");
        let own = rig.shell.window_of(rig.board);
        let mut bar = None;
        let mut input = egui::RawInput { viewport_id: own, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, rect.size())), ..Default::default() };
        input.viewports.insert(own, egui::ViewportInfo::default());
        let mut out = rig.ctx.run_ui(input, |ui| bar = ui.ctx().memory(|m| m.area_rect(Id::unique(("active_bar", "pcb")))));
        out.textures_delta.clear();
        let bar = bar.expect("the tool bar");
        assert!(bar.width() > 20.0 && bar.height() > 10.0, "{bar:?}");
        assert!(bar.min.x >= PANEL_WIDTH && bar.max.x <= rect.width() - PANEL_WIDTH + 1.0, "{bar:?} is between the panels");
        assert!(bar.min.y >= 20.0 && bar.max.y < rect.height() - 40.0, "{bar:?} is over the drawing");
    }

    #[test]
    fn the_canvas_of_a_window_is_between_its_panels_and_strips() {
        let mut rig = Rig::new("canvas-room");
        for i in [rig.board, rig.sheet] {
            rig.shell.window_open(i, beside(&rig.ctx));
            (0..3).for_each(|_| rig.main(vec![]));
            let (free, whole) = (CANVAS.get(), rig.own[0].rect.expect("the window"));
            assert!(free.left() >= PANEL_WIDTH - 1.0 && free.right() <= whole.width() - PANEL_WIDTH + 1.0, "{free:?} is between the panels of {whole:?}");
            assert!(free.width() > 200.0 && free.height() > whole.height() * 0.7, "{free:?} has room in {whole:?}");
            let win = rig.shell.windows.open[0].id;
            rig.shell.window_close(&rig.ctx.clone(), win);
        }
    }

    #[test]
    fn a_report_tab_stays_in_the_main_window() {
        let mut rig = Rig::apart("report-stays");
        rig.shell.bom_open();
        (0..2).for_each(|_| rig.main(vec![]));
        let report = rig.shell.docs.iter().map(|d| d.key.clone()).find(|k| !matches!(k, DocKey::Design(..))).expect("a tab that is no sheet or board");
        assert!(rig.shell.window_moves(&report).is_empty(), "its menu offers no other window");
        let board = rig.shell.docs[rig.board].key.clone();
        rig.shell.tabs_move(&report, &board, true);
        assert!(rig.shell.win_index_of(&report).is_none(), "dropping it on the window's tabs does nothing");
    }

    #[test]
    fn two_windows_with_the_same_panels_have_no_id_clash() {
        let mut rig = Rig::new("two-panels");
        let (sheet, board) = (rig.sheet, rig.board);
        rig.shell.window_open(board, beside(&rig.ctx));
        rig.shell.window_open(sheet, beside(&rig.ctx));
        (0..3).for_each(|_| rig.main(vec![]));
        assert_eq!(rig.own.len(), 2, "both windows are drawn");
        let clash = |text: &[(String, Rect)]| text.iter().any(|t| t.0.contains('🔥') || t.0.contains("Double use") || t.0.contains("First use") || t.0.contains("Second use"));
        assert!(!clash(&rig.text), "main: {:?}", rig.text);
        for (at, own) in rig.own.iter().enumerate() {
            assert!(!clash(&own.text), "window {at}: {:?}", own.text);
            assert!(own.text.iter().any(|t| t.0 == "Projects" || t.0 == "Properties"), "panels are in window {at}");
        }
    }

    #[test]
    fn closing_a_window_while_typing_keeps_the_value_and_the_main_window_works() {
        let mut rig = Rig::apart("close-typing");
        type_in_window(&mut rig);
        assert_eq!(typed(&rig), 0, "not committed yet");
        fake::send(vec![], true);
        (0..3).for_each(|_| rig.main(vec![]));
        assert!(rig.own.is_empty(), "the window closed");
        assert!(typed(&rig) > 0, "the value typed is kept");
        assert!(rig.shell.windows.editing.is_none() && rig.shell.windows.end_edit.is_none(), "the closed window is forgotten");
        let (sheet_c1, at) = rig.sheet_part("C1");
        rig.click(false, at, Modifiers::NONE);
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(rig.shell.session.selection.contains(&Sel::Sheet { sheet: 0, id: sheet_c1 }), "a click in the main window works");
    }

    #[test]
    fn a_key_in_the_main_window_commits_the_windows_text() {
        let mut rig = Rig::apart("key-commits");
        type_in_window(&mut rig);
        assert_eq!(typed(&rig), 0);
        rig.main(press(Key::Delete, Modifiers::NONE));
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(typed(&rig) > 0, "the window's text is kept");
        assert!(rig.board_part("R1").is_some(), "the key did not act on the board's window");
        assert_eq!(rig.shell.active, rig.sheet, "the main window's document is active");
    }

    #[test]
    fn a_modal_question_blocks_the_windows_properties() {
        let mut rig = Rig::apart("modal-props");
        rig.shell.engine("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["12mm", "9mm"]})).unwrap();
        let (_, at) = rig.board_part("R1").unwrap();
        rig.click(true, at, Modifiers::NONE);
        (0..3).for_each(|_| rig.main(vec![]));
        let mut out = rig.ctx.run_ui(fake::main(vec![], true), |ui| draw(&mut rig.shell, ui));
        out.textures_delta.clear();
        (0..3).for_each(|_| rig.main(vec![]));
        assert!(rig.text.iter().any(|t| t.0 == "Save changes?"), "the main window asks");
        let label = rig.own[0].text.iter().find(|t| t.0 == "Comment").expect("the Comment field in the window's Properties").1;
        let at = pos2(label.left() + 110.0, label.center().y);
        for events in fake::click(at) {
            rig.other(events);
        }
        rig.other(vec![Event::Text("QZX".into())]);
        (0..2).for_each(|_| rig.main(vec![]));
        assert_eq!(typed(&rig), 0, "the Properties field is disabled while the question is open");
        assert!(rig.text.iter().any(|t| t.0 == "Save changes?"), "the question stays open");
    }

    #[test]
    fn a_part_parameter_is_edited_in_the_main_window_while_the_window_shows_properties() {
        let mut rig = Rig::apart("param-panels");
        let (r1, _) = rig.sheet_part("R1");
        rig.shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: 0, id: r1 }]})).unwrap();
        rig.shell.show_panel("view.panel.properties");
        (0..3).for_each(|_| rig.main(vec![]));
        for in_window in [false, true] {
            let at = if in_window {
                rig.own[0].text.iter().find(|t| t.0 == "Parameters").expect("the window's Parameters fold").1.center()
            } else {
                rig.text.iter().find(|t| t.0 == "Parameters").expect("the main window's Parameters fold").1.center()
            };
            for events in fake::click(at) {
                if in_window {
                    rig.other(events);
                } else {
                    rig.main(events);
                }
            }
            (0..2).for_each(|_| rig.main(vec![]));
        }
        let has = |text: &[(String, Rect)]| text.iter().any(|t| t.0 == "Comment");
        assert!(has(&rig.text) && has(&rig.own[0].text), "both Properties panels show the Comment parameter");
        let label = rig.text.iter().find(|t| t.0 == "Comment").unwrap().1;
        let at = pos2(label.left() + 110.0, label.center().y);
        for events in fake::click(at) {
            rig.main(events);
        }
        assert!(rig.ctx.text_edit_focused(), "the main window's parameter has the keyboard");
        rig.main(vec![Event::Text("QZX".into())]);
        for pressed in [true, false] {
            rig.main(vec![Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
        }
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(typed(&rig) > 0, "the parameter is kept while the other window draws Properties");
    }

    #[test]
    fn the_tab_menu_moves_a_tab_to_another_window() {
        let mut rig = Rig::apart("menu-move");
        let (sheet, board) = (rig.sheet, rig.board);
        let sheet_name = rig.shell.docs[sheet].name.clone();
        let tab = rig.text.iter().find(|t| t.0.as_str() == sheet_name && t.1.center().y < 40.0).expect("the sheet's tab").1.center();
        rig.main(vec![Event::PointerMoved(tab)]);
        rig.main(vec![fake::button(tab, egui::PointerButton::Secondary, true)]);
        rig.main(vec![fake::button(tab, egui::PointerButton::Secondary, false)]);
        (0..2).for_each(|_| rig.main(vec![]));
        let item = rig.text.iter().find(|t| t.0 == "Move to Window 2").expect("the menu's move entry").1.center();
        for events in fake::click(item) {
            rig.main(events);
        }
        (0..2).for_each(|_| rig.main(vec![]));
        assert!(rig.shell.is_out(sheet), "the sheet moved into the window");
        let sheet_key = rig.shell.docs[sheet].key.clone();
        assert!(rig.shell.windows.open.iter().any(|w| w.keys.contains(&sheet_key)), "it is a tab in the window");
        assert!(rig.shell.is_out(board), "the board stays in its window");
        assert!(rig.own.iter().any(|own| own.text.iter().any(|t| t.0.as_str() == sheet_name && t.1.center().y < 40.0)), "its tab is in the window");
    }
}
