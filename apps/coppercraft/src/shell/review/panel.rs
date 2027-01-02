//! The Comments panel: every comment of the project, by status. A click goes to its place.

use super::popup::{ago, status_chip};
use super::{Item, Shell, canvas, colour, title};
use crate::shell::panel_parts::{chip, empty};
use crate::shell::prefs;
use crate::shell::tools::Tool;
use coppercraft_model::review::Status;
use egui::{RichText, Sense, Ui, vec2};
use solidcraft_theme::Tokens;

/// The room the name and Show drawings take under the list.
const FOOT: f32 = 60.0;

/// What the row says on the right: the last answer, or who wrote it and when.
fn latest(item: &Item) -> String {
    let c = &item.shown.comment;
    let answer = c.thread.iter().rev().find(|s| s.status == Some(c.status) && !s.text.is_empty());
    if let Some(s) = answer {
        return format!("{}: {}", s.by, s.text);
    }
    let replies = c.thread.iter().filter(|s| s.status.is_none()).count();
    let replies = match replies {
        0 => String::new(),
        1 => " \u{b7} 1 reply".into(),
        n => format!(" \u{b7} {n} replies"),
    };
    format!("{} \u{b7} {}{replies}", c.by, ago(&c.at))
}

fn row(ui: &mut Ui, item: &Item, on: bool) -> bool {
    let (t, c) = (Tokens::get(), &item.shown.comment);
    let a = &c.anchor;
    let hover = ui.ctx().read_response(egui::Id::unique(("comment row", &c.id))).is_some_and(|r| r.hovered());
    let fill = if on { t.accent_soft } else if hover { t.hover } else { egui::Color32::TRANSPARENT };
    let shown = egui::Frame::NONE.fill(fill).corner_radius(t.radius_sm).inner_margin(6).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(2.0, 2.0) * canvas::PIN, Sense::hover());
            canvas::pin(ui.painter(), r.left_bottom(), colour(c.status), &c.number.to_string(), false);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let line = c.text.lines().next().unwrap_or_default();
                ui.add(egui::Label::new(RichText::new(line).color(t.form_ink)).selectable(false).truncate());
                let place = format!("{} \u{b7} {} {}", item.about, a.doc_name, if a.board { "board" } else { "sheet" });
                ui.add(egui::Label::new(RichText::new(place).size(12.0).color(t.form_dim)).selectable(false).truncate());
                ui.horizontal(|ui| {
                    status_chip(ui, c.status);
                    ui.add(egui::Label::new(RichText::new(latest(item)).size(12.0).color(t.form_dim)).selectable(false).truncate());
                });
            });
        });
    });
    ui.interact(shown.response.rect, egui::Id::unique(("comment row", &c.id)), Sense::click()).clicked()
}

impl Shell {
    pub(in crate::shell) fn comments_panel(&mut self, ui: &mut Ui) {
        let items = self.review.items.clone();
        ui.horizontal_wrapped(|ui| {
            for (i, status) in Status::ALL.into_iter().enumerate() {
                let count = items.iter().filter(|c| c.shown.comment.status == status).count();
                if chip(ui, title(status), Some(count), "Show or hide comments with this status, here and on the design", self.review.filter[i]) {
                    self.review.filter[i] = !self.review.filter[i];
                }
            }
        });
        let unread = self.review.comments.unreadable;
        if unread > 0 {
            ui.label(RichText::new(format!("{unread} lines of the comments file could not be read.")).size(12.0).color(Tokens::get().warning));
        }
        let open = match &self.review.open {
            Some(super::Open::Thread { id, .. }) => Some(id.as_str()),
            _ => None,
        };
        let listed: Vec<&Item> = items.iter().filter(|i| Status::ALL.iter().zip(self.review.filter).any(|(s, on)| on && *s == i.shown.comment.status)).collect();
        let height = (ui.available_height() - FOOT).max(80.0);
        let mut go = None;
        egui::ScrollArea::vertical().id_salt("comments").max_height(height).auto_shrink([false, false]).show(ui, |ui| {
            if items.is_empty() {
                empty(ui, "No comments yet", "Right-click a sheet or board and choose Add Comment.", |_| {});
            }
            for item in listed {
                if row(ui, item, open == Some(item.shown.comment.id.as_str())) {
                    go = Some(item.shown.comment.id.clone());
                }
            }
        });
        ui.separator();
        self.review_settings(ui);
        if let Some(id) = go {
            self.review_go(&id);
        }
    }

    fn review_settings(&mut self, ui: &mut Ui) {
        let p = prefs::get();
        let (mut drawings, mut name) = (p.review_drawings, self.review.name.clone().unwrap_or_else(|| p.review_name.clone()));
        let mut keep = None;
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut drawings, "Show drawings").changed() {
                keep = Some(p.review_name.clone());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(110.0)).on_hover_text("The name put on what you write here");
                ui.label("Your name:");
                if r.lost_focus() {
                    let typed = name.trim();
                    keep = Some(if typed.is_empty() { prefs::REVIEWER.into() } else { typed.into() });
                    self.review.name = None;
                } else if r.has_focus() {
                    self.review.name = Some(name.clone());
                }
            });
        });
        if let Some(name) = keep
            && let Err(e) = prefs::set_review(&name, drawings)
        {
            self.messages.push(format!("Comments: {e}"));
        }
    }

    /// Show a comment's sheet or board with its spot in the middle, and open it.
    fn review_go(&mut self, id: &str) {
        let Some(item) = self.review.item(id) else { return };
        let (spot, board) = (item.shown.spot, item.shown.comment.anchor.board);
        let tab = spot.doc.and_then(|d| self.docs.iter().position(|t| if board { t.board() == Some(d) } else { t.sheet() == Some(d) }));
        if let Some(i) = tab {
            self.show_doc(i);
            self.tool = Tool::Select;
            let mil = |c: i64| c as f32 / crate::view::NM_PER_MIL;
            let d = &mut self.docs[i];
            (d.centre, d.fit) = (egui::pos2(mil(spot.at.x), mil(spot.at.y)), None);
        }
        self.review.open_thread(id);
    }
}
