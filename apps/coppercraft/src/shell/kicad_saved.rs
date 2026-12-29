//! A small card in the bottom right corner after a save into a project's KiCad files: what was
//! written, what KiCad has no place for, and what could not be written.

use super::dialog;
use egui::{Align, Align2, Context, Id, Key, Layout, Modifiers, Rect, RichText, Ui, vec2};
use serde_json::Value;

const WIDTH: f32 = 360.0;
const MARGIN: f32 = 14.0;
const FILES_SHOWN: usize = 8;
const KINDS_SHOWN: usize = 6;
/// How long it stays when nothing in it has unwritten kinds.
const STAYS: f64 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    name: String,
    written: Vec<String>,
    settings: Vec<String>,
    unwritten: Vec<(String, usize)>,
    backup: Option<String>,
    /// When the time was last looked at, and how long is left before it goes by itself.
    since: Option<f64>,
    left: f64,
}

impl Card {
    pub fn from_answer(name: &str, v: &Value) -> Card {
        let strings = |key: &str| v[key].as_array().map_or_else(Vec::new, |a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
        let unwritten = v["unwritten_by_kind"].as_array().map_or_else(Vec::new, |a| {
            a.iter().filter_map(|g| Some((g["kind"].as_str()?.to_string(), g["count"].as_u64()? as usize))).collect()
        });
        Card {
            name: name.into(),
            written: strings("written"),
            settings: strings("settings"),
            unwritten,
            backup: v["backup"].as_str().map(String::from),
            since: None,
            left: STAYS,
        }
    }

    /// Whether it should go now; being hovered holds its time.
    fn gone(&mut self, now: f64, hovered: bool) -> bool {
        if !self.unwritten.is_empty() {
            return false;
        }
        let since = self.since.replace(now).unwrap_or(now);
        if !hovered {
            self.left -= (now - since).max(0.0);
        }
        self.left <= 0.0
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Act {
    Close,
    Reveal(String),
}

impl Shell {
    #[expect(dead_code, reason = "the save calls it once both are merged")]
    pub(super) fn kicad_saved(&mut self, v: &Value) {
        self.kicad_saved = Some(Card::from_answer(&self.session.project.name, v));
    }

    /// Draw the card, if there is one, over the bottom right of `area`.
    pub(super) fn kicad_saved_card(&mut self, ctx: &Context, area: Rect) {
        if self.kicad_saved.is_none() {
            return;
        }
        if !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.kicad_saved = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let Some(card) = self.kicad_saved.as_ref() else { return };
        let place = egui::Area::new(Id::unique("kicad saved card")).order(egui::Order::Tooltip).pivot(Align2::RIGHT_BOTTOM).fixed_pos(area.right_bottom() - vec2(MARGIN, MARGIN)).fade_in(false);
        let shown = place.show(ctx, |ui| draw(ui, card));
        let hovered = shown.response.contains_pointer();
        let act = shown.inner;
        let Some(card) = self.kicad_saved.as_mut() else { return };
        let gone = card.gone(now, hovered);
        let (left, auto) = (card.left, card.unwritten.is_empty());
        if auto && !gone {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left.max(0.0)));
        }
        let close = matches!(&act, Some(Act::Close)) || gone;
        if let Some(Act::Reveal(path)) = act {
            super::outjob_doc::reveal(std::path::Path::new(&path));
        }
        if close {
            self.kicad_saved = None;
        }
    }
}

fn draw(ui: &mut Ui, card: &Card) -> Option<Act> {
    let t = solidcraft_theme::Tokens::get();
    let mut act = None;
    dialog::frame().corner_radius(6).inner_margin(MARGIN).show(ui, |ui| {
        ui.set_width(WIDTH - 2.0 * MARGIN - 2.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new("Saved to KiCad files").font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false));
            ui.add(egui::Label::new(RichText::new(&card.name).size(t.font_label).color(t.text_dim)).selectable(false));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let cross = egui::Button::new(RichText::new("\u{d7}").size(18.0).color(t.text_dim)).frame(false);
                if ui.add(cross).on_hover_text("Close").clicked() {
                    act = Some(Act::Close);
                }
            });
        });
        if card.written.is_empty() {
            ui.add(egui::Label::new(RichText::new("No file needed a change.").size(t.font_label).color(t.text)).selectable(false).wrap());
        } else {
            files(ui, &card.written);
        }
        if !card.settings.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(format!("In {}.ccset", card.name)).font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false).wrap());
            let line = format!("Settings KiCad has no place for: {}", card.settings.join(", "));
            ui.add(egui::Label::new(RichText::new(line).size(t.font_small).color(t.text_dim)).selectable(false).wrap());
        }
        if !card.unwritten.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Not in the KiCad files").font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false));
            kinds(ui, &card.unwritten);
        }
        if let Some(backup) = &card.backup {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("The files as they were: ").size(t.font_small).color(t.text_dim)).selectable(false));
                if ui.link(RichText::new("Show Backup").size(t.font_small)).clicked() {
                    act = Some(Act::Reveal(backup.clone()));
                }
            });
        }
    });
    act
}

fn kind(file: &str) -> &'static str {
    match std::path::Path::new(file).extension().and_then(|e| e.to_str()) {
        Some("kicad_sch") => "Schematic (.kicad_sch)",
        Some("kicad_pcb") => "Board (.kicad_pcb)",
        Some("kicad_pro") => "Project (.kicad_pro)",
        Some("kicad_dru") => "Design rules (.kicad_dru)",
        Some("ccset") => "CopperCraft settings (.ccset)",
        _ => "File",
    }
}

fn files(ui: &mut Ui, written: &[String]) {
    let t = solidcraft_theme::Tokens::get();
    egui::Frame::NONE.stroke(egui::Stroke::new(1.0, t.control_border)).corner_radius(6).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for file in written.iter().take(FILES_SHOWN) {
            row(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(file).size(t.font_small)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(kind(file)).size(t.font_small).color(t.text_dim)).selectable(false));
                });
            });
        }
        if written.len() > FILES_SHOWN {
            row(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(format!("and {} more", written.len() - FILES_SHOWN)).size(t.font_small).color(t.text_dim)).selectable(false));
            });
        }
    });
}

fn kinds(ui: &mut Ui, kinds: &[(String, usize)]) {
    let t = solidcraft_theme::Tokens::get();
    for (kind, count) in kinds.iter().take(KINDS_SHOWN) {
        ui.horizontal_top(|ui| {
            let width = (ui.available_width() - 32.0).max(40.0);
            ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                ui.add(egui::Label::new(RichText::new(kind).size(t.font_small)).wrap().selectable(false));
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.add(egui::Label::new(RichText::new(count.to_string()).size(t.font_small).color(t.text_dim)).selectable(false));
            });
        });
    }
    if kinds.len() > KINDS_SHOWN {
        ui.add(egui::Label::new(RichText::new(format!("and {} more kinds", kinds.len() - KINDS_SHOWN)).size(t.font_small).color(t.text_dim)).selectable(false));
    }
}

fn row(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(content);
    });
}
