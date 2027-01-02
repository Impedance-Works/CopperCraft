//! The left of the editor: a search box over Altium's tree of folders, kinds and rules, each with
//! its value at the right.

use super::{Action, RulesEditor, Sel, kinds};
use crate::shell::{prop_rows, soon};
use coppercraft_model::pcb::{Rule, RuleKind};
use egui::{Align2, FontId, Id, Rect, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit::type_face;

const ROW: f32 = 27.0;

/// One line of the tree as it stands: folds and the search applied.
pub(super) struct Line {
    pub level: usize,
    pub text: String,
    /// What is at its right: a count, a value, or Soon.
    pub value: String,
    /// The kind has nothing behind it yet.
    pub soon: bool,
    dim: bool,
    /// Whether it is open, for a line with others under it.
    open: Option<bool>,
    /// What a click selects; a folder opens or closes instead.
    pub sel: Option<Sel>,
    /// The name its fold is kept by.
    fold: String,
}

/// The fold of a kind; a folder's is its own name.
pub fn fold_of(k: &RuleKind) -> String {
    format!("kind {}", k.name())
}

impl RulesEditor {
    /// The lines to draw, top to bottom.
    pub(super) fn lines(&self, mm: bool) -> Vec<Line> {
        let want = self.find.trim().to_lowercase();
        let found = |s: &str| s.to_lowercase().contains(&want);
        let mut out = Vec::new();
        for (cat, folder) in kinds::CATEGORIES {
            let all = found(folder);
            let mut inside = Vec::new();
            for k in kinds::kinds_of(*cat, &self.draft) {
                let label = kinds::label(&k);
                let whole = all || found(label) || found(k.name());
                let ranked = self.ranked(&k);
                let shown: Vec<usize> = ranked.iter().copied().filter(|&i| whole || self.matches(&self.draft[i], &found)).collect();
                let soon = !kinds::built(&k);
                // A release shows such a kind only for the rules a board came with.
                if !whole && shown.is_empty() || soon && ranked.is_empty() && !soon::shown() {
                    continue;
                }
                let fold = fold_of(&k);
                let open = self.folds.contains(&fold) || !(want.is_empty() || whole);
                let value = match ranked.as_slice() {
                    _ if soon && soon::shown() => "Soon".into(),
                    [] => "None".into(),
                    [one] => kinds::summary(&self.draft[*one], mm),
                    many => many.len().to_string(),
                };
                inside.push(Line { level: 1, text: label.into(), value, soon, dim: soon, open: Some(open), sel: Some(Sel::Kind(k.clone())), fold });
                if !open {
                    continue;
                }
                if ranked.is_empty() {
                    inside.push(Line { level: 2, text: "No rules".into(), value: String::new(), soon: false, dim: true, open: None, sel: Some(Sel::Kind(k)), fold: String::new() });
                }
                for i in shown {
                    let r = &self.draft[i];
                    inside.push(Line { level: 2, text: r.name().into(), value: kinds::summary(r, mm), soon: false, dim: !r.enabled(), open: None, sel: Some(Sel::Rule(i)), fold: String::new() });
                }
            }
            if inside.is_empty() {
                continue;
            }
            let open = !want.is_empty() || self.folds.contains(*folder);
            out.push(Line { level: 0, text: folder.to_string(), value: String::new(), soon: false, dim: false, open: Some(open), sel: None, fold: folder.to_string() });
            if open {
                out.append(&mut inside);
            }
        }
        out
    }

    fn matches(&self, r: &Rule, found: &impl Fn(&str) -> bool) -> bool {
        [r.name(), r.comment(), r.scope1(), r.scope2()].into_iter().any(found)
    }

    fn turn(&mut self, fold: String) {
        if !self.folds.remove(&fold) {
            self.folds.insert(fold);
        }
    }

    pub(super) fn tree(&mut self, ui: &mut Ui, mm: bool) -> Option<Action> {
        let mut act = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        let id = Id::unique("rules_ed_find");
        let focused = ui.memory(|m| m.has_focus(id));
        let size = vec2(ui.available_width(), 34.0);
        ui.add_sized(size, prop_rows::text_box(ui, &mut self.find, "Search rules", focused, false).id(id).min_size(size).desired_width(size.x - 20.0));
        ui.add_space(10.0);
        let lines = self.lines(mm);
        egui::ScrollArea::vertical().id_salt("rules_ed_tree").auto_shrink(false).show(ui, |ui| {
            if lines.is_empty() {
                prop_rows::note(ui, "Nothing found. Search by a rule's name, its kind or what it applies to.");
            }
            for (n, line) in lines.into_iter().enumerate() {
                act = self.line(ui, n, line).or(act.take());
            }
        });
        act
    }

    fn line(&mut self, ui: &mut Ui, n: usize, line: Line) -> Option<Action> {
        let t = Tokens::get();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let r = ui.interact(rect, Id::unique(("rules_ed_line", n)), Sense::click());
        let on = line.sel.as_ref() == Some(&self.sel);
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &line.text));
        if on {
            ui.painter().rect_filled(rect, 4.0, t.accent_soft);
        } else if r.hovered() || r.has_focus() {
            ui.painter().rect_filled(rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let indent = 16.0 * line.level as f32;
        let ink = if line.dim && !on { t.text_dim } else { t.text };
        let mut turned = false;
        if let Some(open) = line.open {
            let at = pos2(rect.left() + 14.0 + indent, rect.center().y);
            prop_rows::chevron(ui, at, open, ink);
            if line.sel.is_some() {
                turned = ui.interact(Rect::from_center_size(at, vec2(20.0, ROW)), r.id.with("fold"), Sense::click()).clicked();
            }
        }
        let value = ui.painter().layout_no_wrap(line.value, FontId::proportional(13.0), if line.soon && soon::shown() { t.accent } else if on { t.text } else { t.text_dim });
        let left = rect.left() + 28.0 + indent;
        prop_rows::write_font(ui, rect, left, &line.text, type_face::medium(14.0), ink, rect.right() - 18.0 - value.size().x - left);
        ui.painter().galley(pos2(rect.right() - 10.0 - value.size().x, rect.center().y - value.size().y / 2.0), value, t.text_dim);
        let r = if line.soon { r.on_hover_text(kinds::unused_note()) } else { r };
        let mut act = None;
        match line.sel {
            None if r.clicked() => self.turn(line.fold),
            None => {}
            Some(_) if turned || (r.double_clicked() && line.open.is_some()) => self.turn(line.fold),
            Some(sel) => {
                if r.clicked() || r.secondary_clicked() {
                    self.select(sel.clone());
                }
                r.context_menu(|ui| act = self.line_menu(ui, sel));
            }
        }
        act
    }

    /// Altium's right-click menu of the tree.
    fn line_menu(&mut self, ui: &mut Ui, sel: Sel) -> Option<Action> {
        let mut act = None;
        if ui.button("New Rule").clicked() {
            self.select(sel.clone());
            self.new_rule();
        }
        if ui.add_enabled(matches!(sel, Sel::Rule(_)), egui::Button::new("Delete Rule")).clicked() {
            self.select(sel);
            self.delete();
        }
        ui.separator();
        if ui.button("Import Rules...").clicked() {
            act = Some(Action::Import);
        }
        if ui.button("Export Rules...").clicked() {
            act = Some(Action::Export);
        }
        act
    }
}

/// Text at the right end of a cell, centred on its height.
pub fn right(ui: &Ui, x: f32, y: f32, text: &str, colour: egui::Color32) {
    ui.painter().text(pos2(x, y), Align2::RIGHT_CENTER, text, FontId::proportional(14.0), colour);
}
