//! The popup beside a pin: writing a comment, its thread, and the buttons of its status.

use super::draw::tool_row;
use super::{Open, Shell, colour, shape_json, title};
use coppercraft_model::review::Status;
use coppercraft_ui::popup::{button, button_when, frame, keep_focus, main_button, take_enter};
use egui::{Key, Modifiers, RichText, Ui, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

const WIDTH: f32 = 320.0;
const EDGE: i8 = 12;

/// A small round mark in a status colour.
pub(super) fn dot(ui: &mut Ui, status: Status) {
    let (r, _) = ui.allocate_exact_size(vec2(8.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 3.5, colour(status));
}

/// The status of a comment, as a pill.
pub(super) fn status_chip(ui: &mut Ui, status: Status) {
    let t = Tokens::get();
    egui::Frame::NONE.stroke(egui::Stroke::new(1.0, t.dialog_rule)).corner_radius(10).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            dot(ui, status);
            ui.label(RichText::new(title(status)).size(12.0).color(t.text_dim));
        });
    });
}

fn parsed(at: &str) -> Option<jiff::Timestamp> {
    at.parse().ok()
}

/// `09:12` today, else `31 Dec 09:12`, on this computer's clock.
fn clock(at: &str) -> String {
    let zone = jiff::tz::TimeZone::system();
    let Some(when) = parsed(at).map(|t| t.to_zoned_datetime(zone.clone())) else { return at.into() };
    let today = jiff::Timestamp::now().to_zoned_datetime(zone).date();
    when.strftime(if when.date() == today { "%H:%M" } else { "%-d %b %H:%M" }).to_string()
}

/// `just now`, `2 min ago`, `3 h ago`, `yesterday` or `28 Dec`.
pub(super) fn ago(at: &str) -> String {
    let Some(then) = parsed(at) else { return at.into() };
    match (jiff::Timestamp::now().as_second() - then.as_second()).max(0) {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s if s < 2 * 86_400 => "yesterday".into(),
        _ => then.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%-d %b").to_string(),
    }
}

fn message(ui: &mut Ui, by: &str, at: &str, text: &str) {
    let t = Tokens::get();
    ui.horizontal(|ui| {
        ui.label(RichText::new(by).strong().color(t.text));
        ui.label(RichText::new(clock(at)).size(12.0).color(t.text_dim));
    });
    ui.add(egui::Label::new(RichText::new(text).color(t.text)).wrap());
    ui.add_space(6.0);
}

fn band<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE.inner_margin(EDGE).show(ui, |ui| {
        ui.set_width(WIDTH - 2.0 * f32::from(EDGE));
        add(ui)
    })
    .inner
}

fn rule(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(WIDTH, 1.0), egui::Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1.0, Tokens::get().dialog_rule));
}

/// The title bar. True when its close button was pressed.
fn head(ui: &mut Ui, title: &str, place: &str) -> bool {
    let t = Tokens::get();
    let close = band(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(14.0).strong().color(t.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let close = ui.add(egui::Button::new(RichText::new("\u{d7}").size(18.0).color(t.text_dim)).frame(false)).on_hover_text("Close (Esc)").clicked();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(place).size(12.0).color(t.text_dim)).truncate());
                });
                close
            })
            .inner
        })
        .inner
    });
    rule(ui);
    close
}

/// The button a popup's footer had pressed, and what it asks for.
enum Press {
    Run(&'static str, Value),
    Decline(bool),
}

impl Shell {
    pub(in crate::shell) fn review_popup(&mut self, ctx: &egui::Context) {
        let Some(open) = &self.review.open else { return };
        // Beside its pin; a comment whose sheet or board is gone has none, so in the middle.
        let beside = match (self.review.beside, open) {
            (Some(b), _) => Some(b),
            (None, Open::Thread { id, .. }) if self.review.item(id).is_some_and(|i| i.shown.spot.doc.is_none()) => None,
            (None, Open::Thread { id, .. }) if self.review.item(id).is_none() => {
                self.review.close();
                return;
            }
            _ => return,
        };
        if self.review.pencil.is_some() {
            if let Some((_, canvas)) = beside {
                self.review_bar(ctx, canvas);
            }
            return;
        }
        let at = match beside {
            Some((pin, canvas)) => {
                let right = pin.right() + 10.0;
                let x = if right + WIDTH <= canvas.right() { right } else { pin.left() - WIDTH - 48.0 };
                pos2(x.max(canvas.left()), (pin.top() - 12.0).min(canvas.bottom() - 340.0).max(canvas.top() + 8.0))
            }
            None => ctx.content_rect().center() - vec2(WIDTH / 2.0, 150.0),
        };
        let id = egui::Id::unique(("review popup", self.review.popups));
        egui::Window::new("Comment")
            .id(id)
            .title_bar(false)
            .resizable(false)
            .fade_in(false)
            .order(egui::Order::Foreground)
            .frame(frame())
            .default_pos(at)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.set_width(WIDTH);
                match &self.review.open {
                    Some(Open::New { .. }) => self.review_writing(ui),
                    Some(Open::Thread { id, declining }) => {
                        let (id, declining) = (id.clone(), *declining);
                        self.review_thread(ui, &id, declining);
                    }
                    None => {}
                }
            });
    }

    fn review_writing(&mut self, ui: &mut Ui) {
        let Some(Open::New { place, params, shapes, .. }) = &self.review.open else { return };
        let (place, mut params) = (place.clone(), params.clone());
        params["markup"] = shapes.iter().map(|s| shape_json("", s)).collect();
        let t = Tokens::get();
        let mut close = head(ui, "New Comment", &place);
        let saved = self.session.path.is_some();
        let mut add = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        let picked = band(ui, |ui| {
            let r = ui.add(egui::TextEdit::multiline(&mut self.review.draft).hint_text("What should change?").desired_rows(4).desired_width(f32::INFINITY));
            keep_focus(ui, &r);
            close |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            ui.add_space(4.0);
            tool_row(ui)
        });
        rule(ui);
        let ready = saved && !self.review.draft.trim().is_empty();
        band(ui, |ui| {
            ui.horizontal(|ui| {
                let hint = match (saved, cfg!(target_os = "macos")) {
                    (false, _) => "Save the project first",
                    (true, true) => "\u{2318}\u{21a9} to add",
                    (true, false) => "Ctrl+Enter to add",
                };
                ui.label(RichText::new(hint).size(12.0).color(if saved { t.text_dim } else { t.error }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    add |= main_button(ui, "Add Comment", ready).clicked();
                    close |= button(ui, "Cancel").clicked();
                });
            });
        });
        if let Some(kind) = picked {
            self.review_pencil(kind);
        } else if add && ready {
            params["text"] = json!(self.review.draft.trim());
            if self.review_run("review.add", params) {
                self.review.close();
            }
        } else if close {
            self.review.close();
        }
    }

    fn review_thread(&mut self, ui: &mut Ui, id: &str, declining: bool) {
        let items = self.review.items.clone();
        let Some(item) = items.iter().find(|i| i.shown.comment.id == id) else { return };
        let c = &item.shown.comment;
        let t = Tokens::get();
        let mut close = head(ui, &format!("Comment {}", c.number), &item.place());
        let words = self.review.draft.trim().to_string();
        let mut press = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)).then(|| match c.status {
            _ if declining => Press::Run("review.decline", json!({"reason": words})),
            _ => Press::Run("review.reply", json!({"text": words})),
        });
        let picked = band(ui, |ui| {
            egui::ScrollArea::vertical().max_height(260.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                message(ui, &c.by, &c.at, &c.text);
                for step in &c.thread {
                    let Some(status) = step.status else {
                        message(ui, &step.by, &step.at, &step.text);
                        continue;
                    };
                    let did = match status {
                        Status::Open => "reopened it",
                        Status::Accepted => "accepted",
                        Status::Declined => "declined",
                        Status::Done => "marked it done",
                        Status::Closed => "closed it",
                    };
                    ui.horizontal(|ui| {
                        dot(ui, status);
                        ui.label(RichText::new(format!("{} {did} \u{b7} {}", step.by, clock(&step.at))).size(12.0).color(t.text_dim));
                    });
                    if !step.text.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&step.text).color(t.text)).wrap());
                    }
                    ui.add_space(6.0);
                }
            });
            let hint = match c.status {
                _ if declining => "Why not?",
                Status::Accepted => "What changed?",
                _ => "Reply...",
            };
            let r = ui.add(egui::TextEdit::singleline(&mut self.review.draft).hint_text(hint).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 6)));
            if declining {
                keep_focus(ui, &r);
            }
            close |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            if take_enter(ui, &r) && !words.is_empty() {
                press = Some(match c.status {
                    _ if declining => Press::Run("review.decline", json!({"reason": words})),
                    _ => Press::Run("review.reply", json!({"text": words})),
                });
            }
            (c.status == Status::Open && !declining).then(|| {
                ui.add_space(4.0);
                tool_row(ui)
            })
            .flatten()
        });
        rule(ui);
        let said = !words.is_empty();
        let note = || json!({"note": words});
        band(ui, |ui| {
            ui.horizontal(|ui| {
                if declining {
                    ui.label(RichText::new("Declining needs a reason").size(12.0).color(t.text_dim));
                } else {
                    status_chip(ui, c.status);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if declining {
                        if main_button(ui, "Decline", said).clicked() {
                            press = Some(Press::Run("review.decline", json!({"reason": words})));
                        }
                        if button(ui, "Back").clicked() {
                            press = Some(Press::Decline(false));
                        }
                        return;
                    }
                    let reply = |ui: &mut Ui| button_when(ui, "Reply", said).clicked().then(|| Press::Run("review.reply", json!({"text": words})));
                    let pressed = match c.status {
                        Status::Open => {
                            let accept = main_button(ui, "Accept", true).clicked().then(|| Press::Run("review.accept", note()));
                            let decline = button(ui, "Decline...").clicked().then_some(Press::Decline(true));
                            accept.or(decline).or_else(|| reply(ui))
                        }
                        Status::Accepted => {
                            let done = main_button(ui, "Mark Done", said).on_disabled_hover_text("Say what changed first").clicked();
                            done.then(|| Press::Run("review.done", note())).or_else(|| reply(ui))
                        }
                        Status::Done => {
                            let shut = main_button(ui, "Close", true).clicked().then(|| Press::Run("review.close", note()));
                            shut.or_else(|| button(ui, "Reopen").clicked().then(|| Press::Run("review.reopen", note())))
                        }
                        Status::Declined => {
                            let again = main_button(ui, "Reopen", true).clicked().then(|| Press::Run("review.reopen", note()));
                            again.or_else(|| button(ui, "Close").clicked().then(|| Press::Run("review.close", note())))
                        }
                        Status::Closed => main_button(ui, "Reopen", true).clicked().then(|| Press::Run("review.reopen", note())),
                    };
                    if pressed.is_some() {
                        press = pressed;
                    }
                });
            });
        });
        match press {
            Some(Press::Run(command, mut params)) => {
                params["comment"] = json!(id);
                if self.review_run(command, params) {
                    self.review.draft.clear();
                    self.review.open = Some(Open::Thread { id: id.into(), declining: false });
                }
            }
            Some(Press::Decline(on)) => self.review.open = Some(Open::Thread { id: id.into(), declining: on }),
            None => {}
        }
        if let Some(kind) = picked {
            self.review_pencil(kind);
        }
        if close {
            self.review.close();
        }
    }
}
