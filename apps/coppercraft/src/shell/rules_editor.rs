//! Design > Rules (D,R): the PCB Rules and Constraints Editor, laid out as Altium's. A tree of
//! folders, kinds and rules on the left (`tree`); on the right the selected rule's name, scopes
//! and constraints, or a kind's rules in the order they win (`pane`, `scope`, `kinds`). The window
//! edits a copy; Apply and OK send it to the board with `rules.replace` (one undo step), and
//! Import / Export use `rules.import` / `rules.export`.

pub(super) mod kinds;
mod pane;
mod scope;
#[cfg(test)]
mod tests;
mod tree;

use super::Shell;
use super::dialog::{self, Part, Popup, Size};
use coppercraft_model::pcb::{Board, Rule, RuleKind};
use coppercraft_model::rules::{RuleSet, parse_length};
use egui::{Rect, RichText, Ui, UiBuilder, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
pub struct RulesEditor {
    pub open: bool,
    board: usize,
    /// The board's rules when the dialog opened or last applied.
    base: Vec<Rule>,
    /// The copy being edited.
    draft: Vec<Rule>,
    sel: Sel,
    /// The row picked in a kind's list.
    row: Option<usize>,
    /// Text in the length boxes of the selected rule that is being typed or cannot be read, by key.
    bufs: HashMap<String, String>,
    /// Which scopes of the selected rule are typed as a query.
    custom: [bool; 2],
    /// The search box over the tree.
    find: String,
    /// The folders and kinds that are open.
    folds: BTreeSet<String>,
    /// The net eyedropper was waiting for a click last frame, so an Esc is its own.
    picking: bool,
    /// Values the form does not show that edits replaced, to tell about once applied.
    replaced: Vec<String>,
    status: Option<(bool, String)>,
}

#[derive(Default, Clone, PartialEq, Debug)]
enum Sel {
    #[default]
    None,
    Kind(RuleKind),
    Rule(usize),
}

enum Action {
    Apply { close: bool },
    Cancel,
    Import,
    Export,
}

/// What was typed into a length field: a bare number is in the dialog's units.
fn read_len(text: &str, mm: bool) -> Option<i64> {
    let t = text.trim();
    if t.chars().last().is_some_and(|c| c.is_ascii_alphabetic()) {
        return parse_length(t);
    }
    let v: f64 = t.parse().ok()?;
    let nm = if mm { v * 1e6 } else { v * 25_400.0 };
    if !nm.is_finite() {
        return None;
    }
    i64::try_from(nm.round() as i128).ok()
}

/// Set `key`, keeping Altium's twin keys in step, and say which hidden values it replaced.
fn set_value(r: &mut Rule, key: &str, value: String) -> Vec<(String, String)> {
    if r.kind() == RuleKind::Clearance && key == "GAP" {
        r.set_gap(&value);
        vec![]
    } else {
        r.set_everywhere(key, &value)
    }
}

/// Whether a rule's scopes cover every object, so it is board-wide.
fn covers_everything(r: &Rule) -> bool {
    let all = |q: &str| q.trim().is_empty() || q.trim().eq_ignore_ascii_case("all");
    all(r.scope1()) && (!r.kind().is_binary() || all(r.scope2()))
}

/// `Name` unused in `rules`: `Clearance`, `Clearance_1`, ...
fn free_name(rules: &[Rule], base: &str) -> String {
    let taken = |n: &str| rules.iter().any(|r| r.name().eq_ignore_ascii_case(n));
    if !taken(base) {
        return base.to_string();
    }
    (1..).map(|i| format!("{base}_{i}")).find(|n| !taken(n)).unwrap_or_default()
}

impl RulesEditor {
    fn dirty(&self) -> bool {
        self.draft != self.base
    }

    /// Set a value of rule `i`, noting any values its form does not show that it replaced.
    fn replace_value(&mut self, i: usize, key: &str, value: String) {
        let lost = set_value(&mut self.draft[i], key, value);
        if lost.is_empty() {
            return;
        }
        let more = if lost.len() > 3 { format!(" and {} more", lost.len() - 3) } else { String::new() };
        let shown: Vec<String> = lost.into_iter().take(3).map(|(k, v)| format!("{k} {v}")).collect();
        let note = format!("rule `{}` had other values of its own ({}{more}). {key} now applies everywhere: Undo brings them back", self.draft[i].name(), shown.join(", "));
        if !self.replaced.contains(&note) {
            self.replaced.push(note);
        }
    }

    /// Show `s`, with the tree open down to it.
    fn select(&mut self, s: Sel) {
        if self.sel == s {
            return;
        }
        self.sel = s;
        self.row = None;
        self.custom = [false; 2];
        self.bufs.clear();
        self.status = None;
        if let Some(k) = self.sel_kind() {
            self.folds.insert(kinds::folder(k.category()).into());
            if matches!(self.sel, Sel::Rule(_)) {
                self.folds.insert(tree::fold_of(&k));
            }
        }
    }

    fn sel_kind(&self) -> Option<RuleKind> {
        match &self.sel {
            Sel::Kind(k) => Some(k.clone()),
            Sel::Rule(i) => self.draft.get(*i).map(Rule::kind),
            Sel::None => None,
        }
    }

    /// Rule indices of `kind`, by priority.
    fn ranked(&self, kind: &RuleKind) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.draft.len()).filter(|&i| &self.draft[i].kind() == kind).collect();
        v.sort_by_key(|&i| self.draft[i].priority());
        v
    }

    /// Put rule `i` at place `at` (0 wins) among its kind, numbering them 1, 2, ...
    fn move_to(&mut self, i: usize, at: usize) {
        let mut order = self.ranked(&self.draft[i].kind());
        let Some(from) = order.iter().position(|&j| j == i) else { return };
        if from != at {
            order.remove(from);
            order.insert(at.min(order.len()), i);
        }
        for (p, j) in order.into_iter().enumerate() {
            self.draft[j].set_priority(p as i64 + 1);
        }
    }

    fn new_rule(&mut self) {
        let Some(kind) = self.sel_kind() else {
            self.status = Some((false, "Pick a kind of rule in the tree first".into()));
            return;
        };
        let order = self.ranked(&kind);
        // Start from the lowest-priority rule of the kind, or the starter rule, as Altium copies defaults.
        let template = order.last().map(|&i| self.draft[i].clone()).or_else(|| RuleSet::starter().rules.into_iter().find(|r| r.kind() == kind));
        let name = free_name(&self.draft, kind.name());
        let priority = order.len() as i64 + 1;
        let mut r = Rule::new(kind.clone(), &name, priority);
        if let Some(t) = template {
            let common = coppercraft_model::rules::rule::COMMON_KEYS;
            for (k, v) in t.props().iter().filter(|(k, _)| !common.contains(&k.as_str()) || k == "NETSCOPE" || k == "LAYERKIND") {
                r.set(k, v.clone());
            }
        }
        self.draft.push(r);
        let i = self.draft.len() - 1;
        let trailing = order.iter().rev().take_while(|&&j| covers_everything(&self.draft[j])).count();
        self.move_to(i, order.len() - trailing);
        self.select(Sel::Rule(i));
    }

    /// Delete rule `i` and show what is left of its kind.
    fn remove(&mut self, i: usize) {
        let kind = self.draft.remove(i).kind();
        self.row = None;
        self.select(Sel::Kind(kind));
    }

    fn delete(&mut self) {
        if let Sel::Rule(i) = self.sel
            && i < self.draft.len()
        {
            self.remove(i);
        }
    }

    /// The tree, a line down the window, and the selected rule or kind.
    fn body(&mut self, ui: &mut Ui, mm: bool, board: &Board) -> Option<Action> {
        let body = ui.available_rect_before_wrap();
        let left = 304.0_f32.min(body.width() * 0.4);
        let x = body.left() + left + 9.0;
        let line = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(body.expand(16.0));
        line.vline(x, body.y_range().expand(16.0), egui::Stroke::new(1.0, Tokens::get().dialog_rule));
        let act = self.tree(&mut ui.new_child(UiBuilder::new().max_rect(body.with_max_x(body.left() + left))), mm);
        let mut pane = body.with_min_x(x + 24.0);
        // What went wrong goes under the pane, so nothing in it moves.
        if let Some((false, why)) = &self.status {
            let text = ui.painter().layout(why.clone(), egui::FontId::proportional(14.0), Tokens::get().error, pane.width());
            pane.max.y -= text.size().y + 8.0;
            let r = ui.put(Rect::from_min_max(egui::pos2(pane.left(), pane.bottom() + 8.0), body.max), egui::Label::new(text));
            r.on_hover_text(why);
        }
        let right = &mut ui.new_child(UiBuilder::new().max_rect(pane));
        egui::ScrollArea::vertical().id_salt(("rules_ed_right", format!("{:?}", self.sel))).auto_shrink(false).show(right, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            self.right_pane(ui, mm, board);
        });
        ui.advance_cursor_after_rect(body);
        act
    }

    /// OK, Cancel and Apply, in Altium's order (the footer is laid out from its right end).
    fn buttons(&self, ui: &mut Ui) -> Option<Action> {
        let mut act = None;
        if ui.add_enabled_ui(self.dirty(), |ui| dialog::button(ui, "Apply")).inner.clicked() {
            act = Some(Action::Apply { close: false });
        }
        if dialog::button(ui, "Cancel").clicked() {
            act = Some(Action::Cancel);
        }
        if dialog::main_button(ui, "OK", true).clicked() {
            act = Some(Action::Apply { close: true });
        }
        act
    }

    /// The left of the footer.
    fn tools(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut act = None;
        ui.visuals_mut().override_text_color = None;
        if super::soon::shown() {
            ui.add_enabled_ui(false, |ui| dialog::button(ui, "Rule Wizard")).inner.on_disabled_hover_text("Coming soon: answer a few questions to make a rule");
            let (r, _) = ui.allocate_exact_size(vec2(36.0, 16.0), egui::Sense::hover());
            super::soon::pill(ui, r.right(), r.center().y);
        }
        let kind = self.sel_kind();
        if ui.add_enabled_ui(kind.is_some(), |ui| dialog::button(ui, "Priorities")).inner.on_hover_text("List the rules of this kind in the order they win").clicked()
            && let Some(kind) = kind
        {
            self.select(Sel::Kind(kind));
        }
        if dialog::button(ui, "Import").on_hover_text("Apply the changes, then read rules from a .RUL or .ccrules file").clicked() {
            act = Some(Action::Import);
        }
        if dialog::button(ui, "Export").on_hover_text("Apply the changes, then write the rules to a .RUL or .ccrules file").clicked() {
            act = Some(Action::Export);
        }
        if let Some((true, said)) = self.status.as_ref().filter(|_| !self.dirty()) {
            ui.add(egui::Label::new(RichText::new(said).size(13.0).color(Tokens::get().form_success)).truncate());
        }
        act
    }
}

impl Shell {
    /// Design > Rules: open the editor on `board` with a copy of its rules.
    pub(super) fn open_rules_editor(&mut self, board: usize) {
        let Some(b) = self.session.project.boards.get(board) else { return };
        let rules = b.rules.clone();
        let first = rules.iter().position(|r| r.kind() == RuleKind::Clearance).map(Sel::Rule).unwrap_or(Sel::Kind(RuleKind::Clearance));
        let folds = ["Electrical", "Routing"].map(String::from).into();
        self.rules_ed = RulesEditor { open: true, board, base: rules.clone(), draft: rules, folds, ..Default::default() };
        self.rules_ed.select(first);
    }

    /// Open the editor at a rule, or at a kind when the board has no such rule. One that is already
    /// open on the board keeps what was changed in it.
    pub(super) fn open_rules_editor_at(&mut self, board: usize, kind: Option<RuleKind>, rule: Option<&str>) {
        if !self.rules_ed.open || self.rules_ed.board != board {
            self.open_rules_editor(board);
        }
        let at = rule.and_then(|name| self.rules_ed.draft.iter().position(|r| r.name() == name)).map(Sel::Rule).or(kind.map(Sel::Kind));
        if let Some(at) = at {
            self.rules_ed.select(at);
        }
    }

    /// The rule the open editor shows.
    #[cfg(test)]
    pub(super) fn rules_open_at(&self) -> Option<String> {
        match self.rules_ed.sel {
            Sel::Rule(i) if self.rules_ed.open => Some(self.rules_ed.draft[i].name().into()),
            _ => None,
        }
    }

    /// Send the dialog's copy to the board (one undo step). False if it was refused.
    fn rules_apply(&mut self) -> bool {
        let ed = &mut self.rules_ed;
        if let Some(text) = ed.bufs.values().find(|t| !t.trim().is_empty() && read_len(t, self.units_mm).is_none()) {
            ed.status = Some((false, format!("`{text}` is not a length: type a number, or one with a unit such as 10mil or 0.25mm")));
            return false;
        }
        if !ed.dirty() {
            return true;
        }
        let rules: Vec<serde_json::Value> = ed.draft.iter().map(|r| serde_json::to_value(r).unwrap_or_default()).collect();
        match self.session.run("rules.replace", json!({"board": ed.board, "rules": rules})) {
            Ok(_) => {
                let (len, board) = (self.rules_ed.draft.len(), self.rules_ed.board);
                let notes = std::mem::take(&mut self.rules_ed.replaced);
                self.messages.push(format!("Rules: applied {len} rules to board {board}"));
                for note in &notes {
                    self.messages.push(format!("Rules: warning: {note}"));
                }
                self.rules_ed.base = self.rules_ed.draft.clone();
                self.rules_ed.status = Some((true, if notes.is_empty() { "Applied".into() } else { "Applied with warnings: see Log".into() }));
                true
            }
            Err(e) => {
                self.rules_ed.status = Some((false, e.to_string()));
                false
            }
        }
    }

    /// Apply the editor's changes, then read rules from `path` into board `board`.
    fn rules_import(&mut self, board: usize, path: &std::path::Path) {
        if !self.rules_apply() {
            return;
        }
        if self.engine("rules.import", json!({"board": board, "path": path})).is_some() {
            self.open_rules_editor(board);
            self.rules_ed.status = Some((true, format!("Imported {}", path.display())));
        }
    }

    /// Draw the editor when it is open (once a frame).
    pub(super) fn rules_editor(&mut self, ctx: &egui::Context) {
        if !self.rules_ed.open {
            return;
        }
        let mm = self.units_mm;
        let title = format!("PCB Rules and Constraints Editor [{}]", if mm { "mm" } else { "mil" });
        let ed = &mut self.rules_ed;
        let board = ed.board;
        let Some(b) = self.session.project.boards.get(board) else {
            ed.open = false;
            return;
        };
        let (mut act, mut esc, mut typing) = (None, false, false);
        let shown = Popup { id: "pcb_rules_editor", title: &title, subtitle: "", size: Size::Wide(800) }.show(ctx, |ui, part| {
            let done = match part {
                Part::Body => {
                    (esc, typing) = (ui.input(|i| i.key_pressed(egui::Key::Escape)), ui.ctx().text_edit_focused());
                    ed.body(ui, mm, b)
                }
                Part::Buttons => ed.buttons(ui),
                Part::Status => ed.tools(ui),
            };
            act = act.take().or(done);
        });
        // The board stays usable behind the window, so a key pressed over the board is the board's.
        let here = !shown.rect.is_positive() || ctx.pointer_hover_pos().is_some_and(|p| shown.rect.contains(p));
        let picking = std::mem::replace(&mut ed.picking, super::net_pick::active());
        if shown.close && !esc {
            act = Some(Action::Cancel);
        } else if shown.close && here && !typing && !picking {
            if ed.dirty() {
                ed.status = Some((false, "There are changes that are not applied. OK keeps them, Cancel drops them.".into()));
            } else {
                act = Some(Action::Cancel);
            }
        } else if shown.enter && here && !typing {
            act = Some(Action::Apply { close: true });
        }
        match act {
            Some(Action::Apply { close }) => {
                if self.rules_apply() && close {
                    self.rules_ed.open = false;
                }
            }
            Some(Action::Cancel) => self.rules_ed.open = false,
            Some(Action::Import) => {
                let Some(path) = crate::shell::dialog::FileDialog::new().add_filter("Rules", &["RUL", "rul", "ccrules"]).pick_file() else { return };
                self.rules_import(board, &path);
            }
            Some(Action::Export) => {
                let Some(path) = crate::shell::dialog::FileDialog::new().add_filter("Altium rules", &["RUL"]).add_filter("CopperCraft rules", &["ccrules"]).set_file_name("rules.RUL").save_file() else { return };
                if self.rules_apply() && self.engine("rules.export", json!({"board": board, "path": path})).is_some() {
                    self.rules_ed.status = Some((true, format!("Exported {}", path.display())));
                }
            }
            None => {}
        }
    }
}
