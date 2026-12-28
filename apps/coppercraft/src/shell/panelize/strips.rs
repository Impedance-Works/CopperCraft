//! "Text on the strips" in the Panelize window: a box for the top and one for the bottom strip,
//! each with a list of the values the text can show and what they are now.

use super::super::dialog::{button, field};
use coppercraft_model::frame::{BOARD_VALUES, Fields, text_values};
use coppercraft_model::panel::{self, Along};
use coppercraft_model::pcb::{Board, Kind, Layer};
use coppercraft_model::{Project, geom::to_mm};
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{Align2, Color32, FontId, Sense, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

const LAYERS: &[(&str, &str)] = &[("top_silk", "Top silkscreen"), ("bottom_silk", "Bottom silkscreen")];
const ALIGNS: &[(&str, &str)] = &[("left", "Left"), ("centre", "Centred"), ("right", "Right")];

/// The boxes of the section.
#[derive(Clone)]
pub(super) struct StripText {
    pub top: String,
    pub bottom: String,
    pub layer: String,
    pub align: String,
    pub height: String,
}

impl Default for StripText {
    /// What a new panel's strips say unless the person changes it.
    fn default() -> Self {
        Self {
            top: "{Board}  REV {Rev}  {Date}".into(),
            bottom: "PANEL {PanelX} x {PanelY}   {Columns} x {Rows}   GAP {GapX} x {GapY}   STEP {StepX} x {StepY}".into(),
            layer: "top_silk".into(),
            align: "centre".into(),
            height: "1.5mm".into(),
        }
    }
}

impl StripText {
    /// The text panel `b` has.
    pub fn of(b: &Board) -> Self {
        let mut s = Self { top: String::new(), bottom: String::new(), ..Self::default() };
        for i in &b.items {
            let (Some((top, along)), Kind::Text(t)) = (panel::strip_text(i), &i.kind) else { continue };
            *(if top { &mut s.top } else { &mut s.bottom }) = t.text.clone();
            s.layer = if t.layer == Layer::BottomOverlay { "bottom_silk" } else { "top_silk" }.into();
            s.align = match along {
                Along::Left => "left",
                Along::Centre => "centre",
                Along::Right => "right",
            }.into();
            s.height = format!("{}mm", to_mm(t.height));
        }
        s
    }

    /// The command's `strip_text`; a panel without a strip there takes no text.
    pub fn params(&self, there: bool) -> Value {
        let text = |s: &str| if there { s.to_string() } else { String::new() };
        let mut p = json!({"top": text(&self.top), "bottom": text(&self.bottom), "layer": self.layer, "align": self.align});
        if !self.height.trim().is_empty() {
            p["height"] = json!(self.height.trim());
        }
        p
    }
}

/// The values board text can show, in groups, and what they are now.
pub(super) type Values = Vec<(&'static str, Vec<(String, String)>)>;

/// The [`Values`] of board `bi`.
pub(super) fn values(project: &Project, bi: usize) -> Values {
    let f = Fields::of_board(project, bi);
    let row = |n: &str| (n.to_string(), f.get(n).unwrap_or_default().to_string());
    let mut out: Values = BOARD_VALUES.iter().map(|(g, names)| (*g, names.iter().map(|n| row(n)).collect())).collect();
    let own: Vec<(String, String)> = Fields::board_names(project).into_iter().skip(out.iter().map(|g| g.1.len()).sum()).map(row).collect();
    if !own.is_empty() {
        out.push(("Project parameters", own));
    }
    out
}

/// `text` with its values in the accent, and those there are none of in red.
fn coloured(text: &str, values: &Values, font: &FontId, plain: Color32, accent: Color32, red: Color32) -> LayoutJob {
    let known = |n: &str| values.iter().flat_map(|g| &g.1).any(|v| coppercraft_model::frame::key(&v.0) == coppercraft_model::frame::key(n));
    let (mut job, mut from) = (LayoutJob::default(), 0);
    let mut add = |s: &str, c: Color32| job.append(s, 0.0, TextFormat::simple(font.clone(), c));
    for (at, name) in text_values(text) {
        add(&text[from..at.start], plain);
        add(&text[at.clone()], if known(name) { accent } else { red });
        from = at.end;
    }
    add(&text[from..], plain);
    job.wrap.max_width = f32::INFINITY;
    job
}

/// Where the text box `id` has its cursor, in characters; none before it is first typed in.
fn cursor(ctx: &egui::Context, id: egui::Id) -> Option<usize> {
    Some(egui::text_edit::TextEditState::load(ctx, id)?.cursor.char_range()?.primary.index.into())
}

/// Put `{name}` into `text` at character `at`, or at its end; the cursor's place after it.
pub(super) fn insert(text: &mut String, at: Option<usize>, name: &str) -> usize {
    let len = text.chars().count();
    let at = at.map_or(len, |i| i.min(len));
    let byte = text.char_indices().nth(at).map_or(text.len(), |x| x.0);
    text.insert_str(byte, &format!("{{{name}}}"));
    at + name.chars().count() + 2
}

/// The list of values; the name of the one picked.
fn list(ui: &mut egui::Ui, values: &Values) -> Option<String> {
    let t = Tokens::get();
    let accent = t.accent;
    let font = FontId::proportional(t.font_label);
    let mut picked = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    let room = ui.ctx().content_rect().height() * 0.8;
    egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
        for (group, rows) in values {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(*group).color(t.text_dim));
            for (name, now) in rows {
                let (r, resp) = ui.allocate_exact_size(vec2(240.0, 20.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 3, t.accent_soft);
                }
                let left = ui.painter().text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, format!("{{{name}}}"), font.clone(), accent);
                let mut job = LayoutJob::simple_singleline(if now.trim().is_empty() { "none".into() } else { now.clone() }, font.clone(), t.text_dim);
                job.wrap = egui::text::TextWrapping::truncate_at_width((r.right() - left.right() - 16.0).max(20.0));
                let value = ui.painter().layout_job(job);
                ui.painter().galley(egui::pos2(r.right() - 8.0 - value.size().x, r.center().y - value.size().y / 2.0), value, t.text_dim);
                if resp.clicked() {
                    picked = Some(name.clone());
                }
            }
        }
    });
    picked
}

/// A box for one strip's text, with its + button.
fn row(ui: &mut egui::Ui, (label, id): (&str, &str), text: &mut String, values: &Values) {
    let t = Tokens::get();
    // As high as its button, so the label, the box and the button share a middle line.
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.allocate_ui_with_layout(vec2(super::LABEL, 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(super::LABEL);
            ui.label(label);
        });
        let id = egui::Id::unique(("panel strip text", id));
        let font = egui::TextStyle::Body.resolve(ui.style());
        let (plain, accent) = (ui.visuals().text_color(), t.accent);
        let mut paint = |ui: &egui::Ui, s: &dyn egui::TextBuffer, _: f32| ui.fonts_mut(|f| f.layout_job(coloured(s.as_str(), values, &font, plain, accent, t.error)));
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t.control_border);
        ui.add(egui::TextEdit::singleline(text).id(id).layouter(&mut paint).desired_width(ui.available_width() - 56.0).margin(egui::Margin::symmetric(8, 5)));
        let plus = button(ui, "+").on_hover_text("Insert a value");
        egui::Popup::menu(&plus).show(|ui| {
            let Some(name) = list(ui, values) else { return };
            let at = insert(text, cursor(ui.ctx(), id), &name);
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
            ui.close();
        });
    });
}

/// The section; `there` when the panel has a top or bottom strip.
pub(super) fn show(ui: &mut egui::Ui, s: &mut StripText, values: &Values, there: bool) {
    ui.label(egui::RichText::new("Text on the strips").strong());
    ui.add_enabled_ui(there, |ui| {
        row(ui, ("Top strip", "top"), &mut s.top, values);
        row(ui, ("Bottom strip", "bottom"), &mut s.bottom, values);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(super::LABEL + ui.spacing().item_spacing.x);
            super::combo(ui, "panel_text_layer", &mut s.layer, LAYERS, 130.0);
            super::combo(ui, "panel_text_align", &mut s.align, ALIGNS, 110.0);
            ui.add_space(8.0);
            ui.label("Height");
            field(ui, &mut s.height, 60.0);
            ui.add_space(8.0);
            ui.weak(if there { "Values update when the panel changes." } else { "This panel has no top or bottom strip." });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_goes_in_at_the_cursor_or_at_the_end() {
        let mut s = String::from("\u{e9} REV ");
        assert_eq!((insert(&mut s, None, "Rev"), s.as_str()), (11, "\u{e9} REV {Rev}"));
        assert_eq!((insert(&mut s, Some(1), "Fab"), s.as_str()), (6, "\u{e9}{Fab} REV {Rev}"));
        assert_eq!((insert(&mut s, Some(99), "Date"), s.as_str()), (22, "\u{e9}{Fab} REV {Rev}{Date}"));
    }

    #[test]
    fn an_unknown_value_is_marked() {
        let values: Values = vec![("Project", vec![("Rev".into(), "A".into())])];
        let [plain, blue, red] = [Color32::WHITE, Color32::BLUE, Color32::RED];
        let job = coloured("R {rev} {Lot}", &values, &FontId::default(), plain, blue, red);
        assert_eq!((job.text.as_str(), job.sections.iter().map(|s| s.format.color).collect::<Vec<_>>()), ("R {rev} {Lot}", vec![plain, blue, plain, red, plain]));
    }
}
