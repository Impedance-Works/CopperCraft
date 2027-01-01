//! The question before a save that changes the footprint of several parts: change it for all of
//! them, or keep the change in a copy for one. It is asked once for each time a footprint is
//! opened, and never when one part uses it or nothing about it changed.

use super::super::dialog::{Mark, Part, Popup, Size, button, main_button, mark};
use super::super::{DocKind, Shell};
use super::names;
use coppercraft_engine::commands::fp_saving::{Change, Saving, User, saving};
use coppercraft_engine::commands::{footprint, libupdate::saved_users, part_fp};
use coppercraft_parts::Trust;
use egui::{Align2, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;

/// What was being saved, to go on with after the answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::shell) enum Then {
    /// The open footprint or part alone.
    Save,
    /// Everything open (Save All).
    All,
    /// What the unsaved changes window asked about, and then close it.
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Answer {
    Cancel,
    ForAll,
    Copy,
}

pub(in crate::shell) struct Question {
    /// The open part, or `footprint:NAME`.
    id: String,
    name: String,
    library: String,
    saving: Saving,
    /// Every component that keeps the old one until Update From Library.
    placed: Vec<String>,
    /// The part a copy can be made for: the one it was opened from.
    pub copy_for: Option<String>,
    then: Then,
    pub error: String,
}

const ROW: f32 = 30.0;

/// "Three parts", "12 parts".
fn parts_count(n: usize) -> String {
    let words = ["Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine"];
    n.checked_sub(2).and_then(|i| words.get(i)).map_or_else(|| format!("{n} parts"), |w| format!("{w} parts"))
}

fn checked(t: Trust) -> &'static str {
    match t {
        Trust::Verified => "Verified, will need checking",
        Trust::ReferenceChecked => "Reference checked, will need checking",
        Trust::Unverified => "Not verified",
    }
}

impl Question {
    fn show(&self, ctx: &egui::Context) -> Option<Answer> {
        let mut answer = None;
        let shown = Popup { id: "fp_save", title: &format!("Save {}?", self.name), subtitle: &self.library, size: Size::Medium }.show_modal(ctx, |ui, at| match at {
            Part::Body => self.body(ui),
            Part::Buttons => {
                if main_button(ui, &format!("Save for {} Parts", self.saving.parts.len()), true).clicked() { answer = Some(Answer::ForAll) }
                if let Some(p) = &self.copy_for {
                    let label = if p.chars().count() > 24 { "Copy for This Part Only".into() } else { format!("Copy for {p} Only") };
                    if button(ui, &label).on_hover_text(format!("{p} gets a footprint of its own with this change; the other parts stay as they are")).clicked() { answer = Some(Answer::Copy) }
                }
                if button(ui, "Cancel").clicked() { answer = Some(Answer::Cancel) }
            }
            Part::Status => {
                if !self.error.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&self.error).color(Tokens::get().error)).truncate()).on_hover_text(&self.error);
                }
            }
        });
        answer.or(shown.enter.then_some(Answer::ForAll)).or(shown.close.then_some(Answer::Cancel))
    }

    fn body(&self, ui: &mut Ui) {
        ui.label(format!("{} link to {}. Saving changes all of them, and each needs checking against its datasheet again.", parts_count(self.saving.parts.len()), self.name));
        ui.add_space(4.0);
        table(ui, &self.saving.parts);
        ui.add_space(4.0);
        ui.label(RichText::new("What changed").strong());
        self.saving.changes.iter().for_each(|c| change(ui, c));
        if !self.placed.is_empty() {
            let old = if self.saving.changes.iter().any(|c| c.what.starts_with("Pad")) { "pads" } else { "footprint" };
            egui::Frame::NONE.fill(Tokens::get().accent.gamma_multiply(0.2)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(format!("The board keeps the old {old} on {} until you run Update From Library.", names(&self.placed)));
            });
        }
    }
}

/// The parts that change: how each is verified now, and where it is placed.
fn table(ui: &mut Ui, parts: &[User]) {
    let t = Tokens::get();
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * parts.len() as f32), Sense::hover());
    for (i, u) in parts.iter().enumerate() {
        let r = Rect::from_min_size(pos2(all.left(), all.top() + ROW * i as f32), vec2(all.width(), ROW));
        if i % 2 == 1 { ui.painter().rect_filled(r, 0.0, t.panel_header); }
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_center_size(pos2(r.left() + 21.0, r.center().y), vec2(18.0, 18.0))), |ui| mark(ui, Mark::Changed, 18.0));
        let placed: Vec<String> = u.placed.iter().map(|p| p.1.clone()).collect();
        let text = [(42.0, u.part.as_str(), RichText::new(&u.part).strong().color(t.text)), (182.0, checked(u.trust), RichText::new(checked(u.trust)).color(t.text_dim))];
        let last = if placed.is_empty() { "not placed".to_string() } else if placed.len() < 5 { placed.join(", ") } else { names(&placed) };
        let placed = ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, last, FontId::proportional(13.0), t.text_dim);
        for ((x, whole, words), end) in text.into_iter().zip([r.left() + 174.0, placed.left() - 8.0]) {
            let cell = Rect::from_min_max(pos2(r.left() + x, r.top()), pos2(end.max(r.left() + x), r.bottom()));
            ui.scope_builder(egui::UiBuilder::new().max_rect(cell).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| ui.add(egui::Label::new(words).truncate()).on_hover_text(whole));
        }
    }
    ui.painter().rect_stroke(all, 6.0, Stroke::new(1.0, t.dialog_rule), StrokeKind::Inside);
}

fn change(ui: &mut Ui, c: &Change) {
    let t = Tokens::get();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(format!("{}:", c.what));
        if let Some(was) = &c.was {
            ui.label(RichText::new(was).strikethrough().color(t.text_dim));
            // The app's font has no arrow.
            let (r, _) = ui.allocate_exact_size(vec2(14.0, ui.text_style_height(&egui::TextStyle::Body)), Sense::hover());
            ui.painter().arrow(r.left_center(), vec2(r.width(), 0.0), Stroke::new(1.2, t.text_dim));
        }
        ui.label(&c.now);
    });
}

impl Shell {
    /// Before the open parts and footprints `ids` are saved: ask about the first one whose
    /// footprint several parts would take, unless it was asked since it was opened. True when
    /// it asks, and the save waits for the answer.
    pub(in crate::shell) fn fp_ask_first<'a>(&mut self, ids: impl IntoIterator<Item = &'a String>, then: Then) -> bool {
        if super::super::recovery::automated() { return false }
        self.fp_forget_closed();
        let s = &self.session;
        let asked = &self.pn.fp_asked;
        let found = ids.into_iter().filter(|id| !asked.contains(*id)).filter_map(|id| s.editing.iter().find(|p| p.id == *id)).find_map(|p| Some((p, saving(s, p))).filter(|(_, v)| v.parts.len() > 1));
        let Some((p, saving)) = found else { return false };
        let alone = footprint::is_footprint(&p.id);
        let copy_for = if alone { self.pn.fp_from.get(&p.id).filter(|f| saving.parts.iter().any(|u| u.part == **f)).cloned() } else { Some(p.id.clone()) };
        let placed = if alone { part_fp::placed(s, &p.footprint.name) } else { saved_users(s, &p.id) };
        let path = part_fp::save_path(s, &p.id);
        let library = match path.as_ref().and_then(|f| f.file_stem()) {
            Some(_) if path == s.project_lib_path() => format!("{} library", s.project.name),
            Some(stem) => format!("{} library", stem.to_string_lossy()),
            None => String::new(),
        };
        self.pn.fp_save = Some(Question { id: p.id.clone(), name: p.footprint.name.clone(), library, saving, placed: placed.into_iter().map(|p| p.1).collect(), copy_for, then, error: String::new() });
        true
    }

    /// A footprint that was closed is asked about again when it is next opened.
    pub(in crate::shell) fn fp_forget_closed(&mut self) {
        let editing = &self.session.editing;
        self.pn.fp_asked.retain(|id| editing.iter().any(|p| p.id == *id));
    }

    pub(super) fn fp_save_window(&mut self, ctx: &egui::Context) {
        if let Some(answer) = self.pn.fp_save.as_ref().and_then(|q| q.show(ctx)) {
            self.fp_save_answer(ctx, answer);
        }
    }

    pub(super) fn fp_save_answer(&mut self, ctx: &egui::Context, answer: Answer) {
        let Some(mut q) = self.pn.fp_save.take() else { return };
        let done = match (answer, &q.copy_for) {
            (Answer::Cancel, _) => {
                match q.then {
                    Then::Save => self.lib_save_answered(false),
                    Then::All => {}
                    Then::Close => self.guard_cancel(),
                }
                return;
            }
            (Answer::ForAll, _) => {
                self.pn.fp_asked.insert(q.id.clone());
                // The others are saved with what waits, as parts that share one go in order.
                q.then != Then::Save || self.lib_save_now(&q.id)
            }
            (Answer::Copy, Some(part)) => {
                let part = part.clone();
                self.fp_save_copy(&q, &part)
            }
            (Answer::Copy, None) => return,
        };
        if !done {
            self.pn.fp_asked.remove(&q.id);
            q.error = self.messages.items.last().map(|m| m.text.clone()).unwrap_or_default();
            self.pn.fp_save = Some(q);
            return;
        }
        match q.then {
            Then::Save => self.lib_save_answered(true),
            Then::All => self.save_all(|_, _| {}),
            Then::Close => self.guard_save(ctx),
        }
    }

    /// Put the change in a footprint of `part`'s own and save that. False when no copy was made.
    fn fp_save_copy(&mut self, q: &Question, part: &str) -> bool {
        let was_open = self.session.editing.iter().any(|p| p.id == part);
        let Some(copy) = self.fp_take_copy(part, &q.id) else { return false };
        if q.then == Then::Close { self.rebuild_docs() } else { self.lib_show(part, DocKind::Pcb) }
        if self.lib_save_now(part) {
            self.messages.push(format!("{part} has its own footprint now, {copy}; {} stays as it was for the other parts", q.name));
            if q.then == Then::Close && !was_open {
                self.engine("part.close", json!({"part": part}));
                self.rebuild_docs();
            }
        } else if q.then == Then::Close {
            // Messages says why; the copy is open, not saved.
            self.guard_cancel();
            self.lib_show(part, DocKind::Pcb);
        }
        true
    }
}

#[cfg(test)]
mod tests;
