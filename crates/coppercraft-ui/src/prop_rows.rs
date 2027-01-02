//! The rows and sections Properties is drawn with: a header, ruled sections, a label beside its
//! control, folds with a summary at the right, switches, either/or and chips. A panel starts with
//! [`body`] and draws everything else inside it.

use egui::{Align2, Color32, CursorIcon, FontId, Id, Margin, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Role as WidgetType, ViewportId, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;

use super::fonts::bold;
use super::panel_rows::TEXT;

/// The gap from the panel's edge to its contents.
const PAD: f32 = 16.0;
const LABEL: f32 = 84.0;
const GAP: f32 = 10.0;
pub const CONTROL: f32 = 34.0;
/// A row that only says something is lower than one with a box.
const SAID: f32 = 28.0;
const FOLD: f32 = 44.0;
/// Under this width a label goes above its control instead of beside it.
const NARROW: f32 = 210.0;

/// Ordinary text: a side panel's own size, which the dock sets on every panel, or 14 in a window.
pub fn text_size(ui: &Ui) -> f32 {
    ui.style().override_font_id.as_ref().map_or(14.0, |f| f.size)
}

/// The dim words beside [`text_size`]: units, summaries and notes.
pub fn note_size(ui: &Ui) -> f32 {
    text_size(ui) - 1.0
}

/// The whole panel. The dock keeps 12 at the left and 8 at the right, and this adds the rest of [`PAD`].
pub fn body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .inner_margin(Margin { left: 4, right: 8, top: 0, bottom: 8 })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, 0.0);
            add(ui)
        })
        .inner
}

/// A line across the panel, edge to edge.
fn rule(ui: &Ui) {
    let (x, clip) = (ui.max_rect().x_range().expand(PAD), ui.clip_rect());
    let p = ui.painter().with_clip_rect(Rect::from_x_y_ranges(x, clip.y_range()));
    p.hline(x, ui.cursor().top() + 0.5, Stroke::new(1.0, Tokens::get().dialog_rule));
}

pub fn dim(text: &str, size: f32) -> RichText {
    RichText::new(text).size(size).color(Tokens::get().text_dim)
}

fn elided(ui: &Ui, text: &str, size: f32, colour: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    elided_font(ui, text, FontId::proportional(size), colour, width)
}

fn elided_font(ui: &Ui, text: &str, font: FontId, colour: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(8.0));
    ui.painter().layout_job(job)
}

/// `text` from `left`, centred on the height of `rect`, cut with an ellipsis at `width`.
fn write(ui: &Ui, rect: Rect, left: f32, text: &str, size: f32, colour: Color32, width: f32) -> bool {
    write_font(ui, rect, left, text, FontId::proportional(size), colour, width)
}

/// [`write`] in a font of its own, such as a medium weight. True when the text was cut.
pub fn write_font(ui: &Ui, rect: Rect, left: f32, text: &str, font: FontId, colour: Color32, width: f32) -> bool {
    let galley = elided_font(ui, text, font, colour, width);
    let cut = galley.elided;
    ui.painter().galley(pos2(left, rect.center().y - galley.size().y / 2.0), galley, colour);
    cut
}

/// What the panel is about, a line under it, and an optional button. True when the button was clicked.
pub fn header(ui: &mut Ui, title: &str, under: &str, action: Option<(&str, &str)>) -> bool {
    header_with(ui, title, under, NARROW, action.map(|(text, tip)| move |ui: &mut Ui| button(ui, text, 13.0).on_hover_text(tip).clicked()))
}

/// A [`header`] with a bin at its right that deletes what the panel is about. True when clicked.
pub fn header_delete(ui: &mut Ui, title: &str, under: &str, tip: &str) -> bool {
    header_with(ui, title, under, 0.0, Some(|ui: &mut Ui| bin(ui, tip)))
}

/// The action goes beside the title, or under it when the panel is narrower than `beside`.
fn header_with(ui: &mut Ui, title: &str, under: &str, beside: f32, action: Option<impl FnOnce(&mut Ui) -> bool>) -> bool {
    ui.add_space(12.0);
    let words = |ui: &mut Ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add(egui::Label::new(RichText::new(title).font(bold(ui, 20.0)).strong()).truncate());
            if !under.is_empty() {
                ui.add(egui::Label::new(dim(under, note_size(ui))).truncate());
            }
        });
    };
    let mut clicked = false;
    match action {
        Some(action) if ui.available_width() >= beside => {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    clicked = action(ui);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), words);
                });
            });
        }
        _ => {
            words(ui);
            if let Some(action) = action {
                ui.add_space(GAP);
                clicked = action(ui);
            }
        }
    }
    ui.add_space(if under.is_empty() { 5.0 } else { 14.0 });
    clicked
}

/// A bin, edged while the pointer is on it.
fn bin(ui: &mut Ui, tip: &str) -> bool {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, tip));
    let lit = r.hovered() || r.has_focus();
    let c = if lit { t.error } else { t.text_dim };
    ui.painter().rect_stroke(rect, 6.0, if lit { Stroke::new(1.0, t.error) } else { Stroke::NONE }, StrokeKind::Inside);
    let line = |points: &[(f32, f32)]| {
        ui.painter().line(points.iter().map(|(x, y)| rect.center() + vec2(*x, *y) * 0.85).collect(), Stroke::new(1.2, c));
    };
    line(&[(-6.5, -4.5), (6.5, -4.5)]);
    line(&[(-2.5, -4.5), (-2.5, -7.0), (2.5, -7.0), (2.5, -4.5)]);
    line(&[(-5.0, -4.5), (-4.2, 7.0), (4.2, 7.0), (5.0, -4.5)]);
    line(&[(-1.6, -1.5), (-1.6, 4.0)]);
    line(&[(1.6, -1.5), (1.6, 4.0)]);
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked()
}

/// An edged button as high as the row's other controls (32 with small text).
pub fn button(ui: &mut Ui, text: &str, size: f32) -> Response {
    button_in(ui, text, size, if size < 14.0 { 32.0 } else { CONTROL })
}

/// The one filled button of a panel: what is most often done next. True when it was clicked.
pub fn primary(ui: &mut Ui, text: &str, tip: &str) -> bool {
    let t = Tokens::get();
    filled(ui, text, tip, t.accent, t.on_accent)
}

/// A band across the panel, with a bar at its left, that says what is wrong and holds the fixes.
pub fn warning(ui: &mut Ui, colour: Color32, head: &str, text: &str, fixes: impl FnOnce(&mut Ui)) {
    let under = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    rows(ui, 14.0, 14.0, GAP, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add(egui::Label::new(RichText::new(head).font(bold(ui, text_size(ui))).strong()).wrap());
            ui.add(egui::Label::new(RichText::new(text).size(13.0)).wrap());
        });
        ui.horizontal_wrapped(fixes);
    });
    // The panel shows less than all of the padding.
    let across = ui.max_rect().x_range().expand(PAD).intersection(ui.clip_rect().x_range());
    let band = Rect::from_x_y_ranges(across, top..=ui.cursor().top());
    ui.painter().set(under, egui::Shape::rect_filled(band, 0.0, colour.gamma_multiply(0.08)));
    ui.painter().rect_filled(band.with_max_x(across.min + 4.0), 0.0, colour);
}

/// A button filled with `fill`. True when it was clicked.
pub fn filled(ui: &mut Ui, text: &str, tip: &str, fill: Color32, ink: Color32) -> bool {
    let galley = ui.painter().layout_no_wrap(text.into(), bold(ui, text_size(ui)), ink);
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 26.0, 32.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, text));
    let lit = r.hovered() || r.has_focus();
    ui.painter().rect_filled(rect, 6.0, if lit { fill.gamma_multiply(0.85) } else { fill });
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    if tip.is_empty() { r.clicked() } else { r.on_hover_text(tip).clicked() }
}

/// A [`button`] of a set height.
pub fn button_in(ui: &mut Ui, text: &str, size: f32, height: f32) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(if size < 14.0 { 10.0 } else { 12.0 }, 0.0);
        let edge = Stroke::new(1.0, Tokens::get().control_border);
        ui.add(egui::Button::new(RichText::new(text).size(size.min(text_size(ui)))).fill(Color32::TRANSPARENT).stroke(edge).corner_radius(6).min_size(vec2(0.0, height)))
    })
    .inner
}

/// A group of rows under a line.
pub fn section(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    rule(ui);
    rows(ui, 14.0, 14.0, GAP, add);
}

/// The rows of an open [`fold`].
pub fn fold_body(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    rows(ui, 2.0, 16.0, 8.0, add);
}

fn rows(ui: &mut Ui, above: f32, below: f32, gap: f32, add: impl FnOnce(&mut Ui)) {
    ui.add_space(above);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, gap);
        add(ui);
    });
    ui.add_space(below);
}

/// A few words under a row, wrapped.
pub fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(dim(text, note_size(ui))).wrap());
}

/// A small heading inside a section.
pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(dim(text, text_size(ui)).font(bold(ui, text_size(ui))));
}

/// A label and its control. The control gets what is left of the width.
pub fn row<R>(ui: &mut Ui, label: &str, tip: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    row_in(ui, CONTROL, label, tip, add)
}

/// A label and a value that cannot be changed here.
pub fn say(ui: &mut Ui, label: &str, tip: &str, text: &str, colour: Color32) -> Response {
    row_in(ui, SAID, label, tip, |ui| ui.add(egui::Label::new(RichText::new(text).size(text_size(ui)).color(colour)).truncate()))
}

fn row_in<R>(ui: &mut Ui, height: f32, label: &str, tip: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let hover = |r: Response, cut: bool| match (cut, tip.is_empty()) {
        (true, true) => r.on_hover_text(label),
        (true, false) => r.on_hover_text(format!("{label}\n{tip}")),
        (false, true) => r,
        (false, false) => r.on_hover_text(tip),
    };
    if ui.available_width() < NARROW {
        return ui
            .vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                hover(ui.label(dim(label, text_size(ui))), false);
                ui.horizontal(add).inner
            })
            .inner;
    }
    ui.horizontal(|ui| {
        let (rect, r) = ui.allocate_exact_size(vec2(LABEL, height), Sense::hover());
        let cut = write(ui, rect, rect.left(), label, text_size(ui), Tokens::get().text_dim, LABEL);
        hover(r, cut);
        add(ui)
    })
    .inner
}

/// A small arrow: down when open, right when not.
pub fn chevron(ui: &Ui, at: egui::Pos2, open: bool, colour: Color32) {
    let points = if open { [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)] } else { [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)] };
    ui.painter().line(points.iter().map(|v| at + *v).collect(), Stroke::new(1.5, colour));
}

/// A line of the panel that opens and closes, with a summary at the right.
pub fn fold(ui: &mut Ui, title: &str, summary: &str, open: bool) -> Response {
    fold_in(ui, title, (if open { "" } else { summary }, Tokens::get().text_dim), open)
}

/// A [`fold`] whose summary has a colour of its own, such as a warning's.
pub fn fold_in(ui: &mut Ui, title: &str, (summary, colour): (&str, Color32), open: bool) -> Response {
    let t = Tokens::get();
    rule(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), FOLD), Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, open, title));
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect.expand2(vec2(6.0, -4.0)), 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    chevron(ui, pos2(rect.left() + 6.0, rect.center().y), open, t.text);
    let name = elided(ui, title, text_size(ui), t.text, rect.width() - 22.0);
    let left = rect.left() + 22.0;
    let end = left + name.size().x + GAP;
    ui.painter().galley(pos2(left, rect.center().y - name.size().y / 2.0), name, t.text);
    if rect.right() - end > 24.0 {
        let galley = elided(ui, summary, note_size(ui), colour, rect.right() - end);
        ui.painter().galley(pos2(rect.right() - galley.size().x, rect.center().y - galley.size().y / 2.0), galley, colour);
    }
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A few words that do something, under the rows they are about. True when clicked.
pub fn link(ui: &mut Ui, text: &str) -> bool {
    let r = ui.add(egui::Label::new(RichText::new(text).size(13.0).color(Tokens::get().accent)).sense(Sense::click()));
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, text));
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// An action at the right of an open [`fold`]. True when it was clicked.
pub fn fold_link(ui: &Ui, fold: &Response, text: &str) -> bool {
    fold_link_tip(ui, fold, text, "")
}

/// A [`fold_link`] that says what it does when the pointer rests on it.
pub fn fold_link_tip(ui: &Ui, fold: &Response, text: &str, tip: &str) -> bool {
    let galley = elided(ui, text, 13.0, Tokens::get().accent, fold.rect.width());
    let at = Rect::from_min_size(pos2(fold.rect.right() - galley.size().x, fold.rect.center().y - galley.size().y / 2.0), galley.size());
    let r = ui.interact(at.expand(6.0), fold.id.with("link"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, text));
    ui.painter().galley(at.min, galley, Tokens::get().accent);
    if tip.is_empty() { r.clicked() } else { r.on_hover_text(tip).clicked() }
}

fn box_frame(focused: bool, wrong: bool, right: i8) -> egui::Frame {
    let t = Tokens::get();
    let edge = if wrong { t.error } else if focused { t.accent } else { t.control_border };
    egui::Frame::NONE.fill(t.control_fill).stroke(Stroke::new(1.0, edge)).corner_radius(6).inner_margin(Margin { left: 10, right, top: 0, bottom: 0 })
}

/// A dark one-line box, with the edge lit while it is typed in and red while it is wrong.
pub fn text_box<'a>(ui: &Ui, text: &'a mut String, hint: &str, focused: bool, wrong: bool) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text).hint_text(hint.to_string()).font(FontId::proportional(text_size(ui))).align(Align2::LEFT_CENTER).frame(box_frame(focused, wrong, 10))
}

/// A [`text_box`] of a set size, for a popup's form. Its edge is red while `wrong`.
pub fn entry(ui: &mut Ui, size: egui::Vec2, text: &mut String, hint: &str, wrong: bool) -> Response {
    let id = ui.next_auto_id().with("entry");
    let focused = ui.memory(|m| m.has_focus(id));
    let font = FontId::proportional(font_of(ui, size.y));
    ui.add_sized(size, text_box(ui, text, hint, focused, wrong).font(font).id(id).min_size(size).desired_width(size.x - 20.0))
}

/// A box of several lines, the width of its row.
pub fn lines(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    let id = ui.next_auto_id().with("lines");
    let focused = ui.memory(|m| m.has_focus(id));
    let (size, width) = (text_size(ui), ui.available_width());
    ui.add(lines_box(text, hint, focused, size, width).id(id))
}

/// The box of [`lines`], its text `size` high.
pub fn lines_box<'a>(text: &'a mut String, hint: &str, focused: bool, size: f32, width: f32) -> egui::TextEdit<'a> {
    let mut frame = box_frame(focused, false, 10);
    (frame.inner_margin.top, frame.inner_margin.bottom) = (7, 7);
    egui::TextEdit::multiline(text).hint_text(hint.to_string()).font(FontId::proportional(size)).frame(frame).desired_rows(3).desired_width(width)
}

/// A number that is dragged or typed, in a box the width of its row.
pub fn number(ui: &mut Ui, value: egui::DragValue) -> Response {
    let t = Tokens::get();
    let size = vec2(ui.available_width(), CONTROL);
    ui.scope(|ui| {
        let edge = Stroke::new(1.0, t.control_border);
        let w = &mut ui.visuals_mut().widgets;
        for (v, stroke) in [(&mut w.inactive, edge), (&mut w.hovered, Stroke::new(1.0, t.accent)), (&mut w.active, Stroke::new(1.0, t.accent))] {
            (v.weak_bg_fill, v.bg_fill, v.bg_stroke, v.corner_radius, v.expansion) = (t.control_fill, t.control_fill, stroke, 6.into(), 0.0);
        }
        ui.style_mut().drag_value_text_style = egui::TextStyle::Body;
        ui.spacing_mut().button_padding.x = 10.0;
        ui.spacing_mut().interact_size = size;
        ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center).with_main_justify(true).with_main_align(egui::Align::Min), |ui| ui.add(value)).inner
    })
    .inner
}

/// The text size of a control this high: a window's low ones have a side panel's.
fn font_of(ui: &Ui, height: f32) -> f32 {
    if height < CONTROL { TEXT } else { text_size(ui) }
}

/// What a [`field`] shows: its value, the grey hint of an empty one, and the unit at its right.
#[derive(Clone, Copy, Default)]
pub struct Shown<'a> {
    pub value: &'a str,
    pub hint: &'a str,
    pub unit: &'a str,
}

/// `id` in the main window, or one of its own per window so copies do not share state.
pub fn window_id(ui: &Ui, id: Id) -> Id {
    let viewport = ui.ctx().viewport_id();
    if viewport == ViewportId::ROOT { id } else { id.with(viewport) }
}

/// `key` in the main window, or one of its own per window so copies do not share state.
pub fn window_key(ui: &Ui, key: String) -> String {
    let viewport = ui.ctx().viewport_id();
    if viewport == ViewportId::ROOT { key } else { format!("{key}@{viewport:?}") }
}

/// Put the keyboard in the [`field`] called `id`.
pub fn focus_field(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug) {
    // The id first: asking for the window inside `memory_mut` would wait for itself.
    let id = window_id(ui, Id::unique(("prop-field", id))).with("edit");
    ui.memory_mut(|m| m.request_focus(id));
}

/// Whether the box that just lost the keyboard was left with Esc, which drops what was typed.
pub fn dropped(ui: &Ui) -> bool {
    ui.input(|i| i.key_pressed(egui::Key::Escape))
}

/// An editable box `width` wide with `right` pixels kept clear at its right, where `after` may
/// draw a unit or a menu and return a value of its own instead of the text.
fn edit_box(ui: &mut Ui, id: &Id, width: f32, shown: Shown, right: f32, after: impl FnOnce(&mut Ui, &Response) -> Option<String>) -> Option<String> {
    let id = *id;
    let edit = id.with("edit");
    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.value.to_string());
    let focused = ui.memory(|m| m.has_focus(edit));
    let size = vec2(width, CONTROL);
    let r = ui.add_sized(size, text_box(ui, &mut text, shown.hint, focused, false).frame(box_frame(focused, false, right as i8)).id(edit).min_size(size).desired_width(width - 10.0 - right));
    if let Some(p) = after(ui, &r) {
        ui.data_mut(|d| d.remove::<String>(id));
        return Some(p);
    }
    if r.has_focus() || r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        return (!dropped(ui) && text != shown.value).then_some(text);
    }
    if !r.has_focus() {
        // Left while it was not on screen: what was half typed then is not its value.
        ui.data_mut(|d| d.remove::<String>(id));
    }
    None
}

/// A one-line box `width` wide that returns the new text once typing ends with a change.
/// Esc drops what was typed.
pub fn field(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, width: f32, shown: Shown) -> Option<String> {
    let id = window_id(ui, Id::unique(("prop-field", id)));
    let t = Tokens::get();
    let ink = t.text_dim;
    let unit = elided(ui, shown.unit, note_size(ui), ink, width);
    let right = if shown.unit.is_empty() { 10.0 } else { 16.0 + unit.size().x };
    edit_box(ui, &id, width, shown, right, move |ui, r| {
        ui.painter().galley(pos2(r.rect.right() - 10.0 - unit.size().x, r.rect.center().y - unit.size().y / 2.0), unit, ink);
        None
    })
}

/// A [`field`] with a menu of `choices` at its right: type in it, or pick one. A choice picked is
/// returned at once, and typed text once it changes on Enter or when the box is left; Esc drops what
/// was typed. The menu opens from a click on the box, or at once when `open` is true.
pub fn combo(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, width: f32, shown: Shown, choices: &[&str]) -> Option<String> {
    combo_open(ui, id, width, shown, choices, false)
}

/// [`combo`] that opens its menu on this frame when `open` is true.
pub fn combo_open(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, width: f32, shown: Shown, choices: &[&str], open: bool) -> Option<String> {
    let id = window_id(ui, Id::unique(("prop-combo", id)));
    let out = edit_box(ui, &id, width, shown, 26.0, |ui, r| {
        let mut pick = None;
        let popup = if open { egui::Popup::menu(r).open_memory(Some(egui::SetOpenCommand::Bool(true))) } else { egui::Popup::menu(r) };
        popup.show(|ui| {
            ui.set_min_width(width);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for choice in choices {
                    if ui.selectable_label(shown.value.eq_ignore_ascii_case(choice), *choice).clicked() {
                        pick = Some((*choice).to_string());
                    }
                }
            });
        });
        chevron(ui, pos2(r.rect.right() - 16.0, r.rect.center().y), true, Tokens::get().text);
        pick
    });
    if out.is_some() {
        egui::Popup::close_all(ui.ctx());
    }
    out
}

/// A [`field`] of several lines, the width of its row: it grows with its text up to `most` high and
/// then scrolls. Enter starts a new line, leaving the box returns the text, and Esc drops it.
pub fn lines_field(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, shown: Shown, most: f32) -> Option<String> {
    let id = window_id(ui, Id::unique(("prop-field", id)));
    let edit = id.with("edit");
    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.value.to_string());
    let focused = ui.memory(|m| m.has_focus(edit));
    let (size, width) = (text_size(ui), ui.available_width());
    // The frame stays put around the lines that scroll.
    let mut frame = box_frame(focused, false, 10);
    (frame.inner_margin.top, frame.inner_margin.bottom) = (7, 7);
    let mut scroll = |ui: &mut Ui| {
        egui::ScrollArea::vertical().id_salt(id).max_height(most).min_scrolled_height(most).show(ui, |ui| ui.add(lines_box(&mut text, shown.hint, focused, size, width - 22.0).frame(egui::Frame::NONE).id(edit))).inner
    };
    // Upright: in a row the box would sit in the middle of all the height it may grow to.
    let r = frame.show(ui, |ui| ui.vertical(&mut scroll).inner).inner;
    if r.has_focus() || r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        return (!dropped(ui) && text != shown.value).then_some(text);
    }
    if !r.has_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    None
}

/// How `width` is shared by choices whose names are this wide: equally when every name fits with
/// room at its sides, else each its name and an equal part of what is left. None when that is too
/// little to tell them apart.
fn shares(width: f32, names: Vec<f32>) -> Option<Vec<f32>> {
    let count = names.len() as f32;
    if names.iter().all(|n| n + 12.0 <= width / count) {
        return Some(vec![width / count; names.len()]);
    }
    let spare = (width - names.iter().sum::<f32>()) / count;
    (spare >= 5.0).then(|| names.into_iter().map(|n| n + spare).collect())
}

/// A box that opens a menu of choices.
pub fn dropdown(ui: &mut Ui, width: f32, now: &str, menu: impl FnOnce(&mut Ui)) {
    dropdown_in(ui, vec2(width, CONTROL), now, menu);
}

/// A [`dropdown`] whose words have a colour of their own, such as a warning's.
pub fn dropdown_ink(ui: &mut Ui, width: f32, now: &str, ink: Color32, menu: impl FnOnce(&mut Ui)) {
    let size = vec2(width, CONTROL);
    let r = opener_in_ink(ui, size, now, ink);
    egui::Popup::menu(&r).show(|ui| {
        ui.set_min_width(width);
        egui::ScrollArea::vertical().max_height(360.0).show(ui, menu);
    });
}

/// A [`dropdown`] of a set size.
pub fn dropdown_in(ui: &mut Ui, size: egui::Vec2, now: &str, menu: impl FnOnce(&mut Ui)) {
    let r = opener_in(ui, size, now);
    let width = size.x;
    egui::Popup::menu(&r).show(|ui| {
        ui.set_min_width(width);
        // A long list, like the fonts, scrolls.
        egui::ScrollArea::vertical().max_height(360.0).show(ui, menu);
    });
}

/// The box of a [`dropdown`], for a choice made in a window of its own.
pub fn opener(ui: &mut Ui, width: f32, now: &str) -> Response {
    opener_in(ui, vec2(width, CONTROL), now)
}

fn opener_in(ui: &mut Ui, size: egui::Vec2, now: &str) -> Response {
    opener_in_ink(ui, size, now, Tokens::get().text)
}

fn opener_in_ink(ui: &mut Ui, size: egui::Vec2, now: &str, ink: Color32) -> Response {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::ComboBox, true, now));
    let edge = if r.hovered() || r.has_focus() { t.accent } else { t.control_border };
    ui.painter().rect(rect, 6.0, t.control_fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    write(ui, rect, rect.left() + 11.0, now, font_of(ui, size.y), ink, size.x - 36.0);
    chevron(ui, pos2(rect.right() - 16.0, rect.center().y), true, t.text);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// The way an arrow points. The fonts have no arrows, so they are drawn.
fn arrow(name: &str) -> Option<egui::Vec2> {
    Some(match name {
        "\u{2190}" => vec2(-1.0, 0.0),
        "\u{2192}" => vec2(1.0, 0.0),
        "\u{2191}" => vec2(0.0, -1.0),
        "\u{2193}" => vec2(0.0, 1.0),
        _ => return None,
    })
}

fn paint_arrow(ui: &Ui, at: egui::Pos2, to: egui::Vec2, color: egui::Color32) {
    let (tip, side) = (at + to * 5.5, to.rot90() * 4.0);
    ui.painter().line_segment([at - to * 5.5, tip], Stroke::new(1.5, color));
    ui.painter().line(vec![tip - to * 4.0 + side, tip, tip - to * 4.0 - side], Stroke::new(1.5, color));
}

/// A small button that is one arrow, which `tip` says in words.
pub fn arrow_button(ui: &mut Ui, enabled: bool, name: &str, tip: &str) -> egui::Response {
    let r = ui.add_enabled(enabled, egui::Button::new("").min_size(vec2(26.0, 24.0))).on_hover_text(tip);
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, tip));
    let t = Tokens::get();
    paint_arrow(ui, r.rect.center(), arrow(name).unwrap_or_default(), if enabled { t.text } else { t.text_dim.gamma_multiply(0.5) });
    r
}

/// Either/or in one box, the chosen one filled. Each choice is its value, name and hover text. A
/// name that is one arrow is drawn as one.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, width: f32, now: T, choices: &[(T, &str, &str)]) -> Option<T> {
    segmented_in(ui, vec2(width, CONTROL), now, choices)
}

/// [`segmented`] of a set size.
pub fn segmented_in<T: PartialEq + Copy>(ui: &mut Ui, size: egui::Vec2, now: T, choices: &[(T, &str, &str)]) -> Option<T> {
    let t = Tokens::get();
    let font = FontId::proportional(font_of(ui, size.y));
    let names = choices.iter().map(|(_, name, _)| ui.painter().layout_no_wrap((*name).into(), font.clone(), t.text).size().x).collect();
    let Some(widths) = shares(size.x - 6.0 - 2.0 * (choices.len() as f32 - 1.0), names) else {
        let mut out = None;
        dropdown_in(ui, size, choices.iter().find(|(value, ..)| *value == now).map_or("", |(_, name, _)| *name), |ui| {
            for (value, name, tip) in choices {
                if ui.selectable_label(*value == now, *name).on_hover_text(*tip).clicked() && *value != now {
                    out = Some(*value);
                }
            }
        });
        return out;
    };
    let (rect, base) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(rect, 6.0, t.control_fill, Stroke::new(1.0, t.control_border), StrokeKind::Inside);
    let inner = rect.shrink(3.0);
    let mut left = 0.0;
    let mut out = None;
    for (i, (value, name, tip)) in choices.iter().enumerate() {
        let at = Rect::from_min_size(inner.min + vec2(left, 0.0), vec2(widths[i], inner.height()));
        left += widths[i] + 2.0;
        let r = ui.interact(at, base.id.with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(*tip);
        let on = *value == now;
        r.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, on, if name.is_ascii() { *name } else { *tip }));
        if on {
            ui.painter().rect_filled(at, 4.0, t.accent_soft);
        }
        if r.has_focus() {
            ui.painter().rect_stroke(at, 4.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
        }
        let c = if on || r.hovered() { t.text } else { t.text.lerp_to_gamma(t.text_dim, 0.4) };
        match arrow(name) {
            Some(to) => paint_arrow(ui, at.center(), to, c),
            None => {
                ui.painter().text(at.center(), Align2::CENTER_CENTER, name, font.clone(), c);
            }
        }
        if r.clicked() && !on {
            out = Some(*value);
        }
    }
    out
}

/// A switch across the row. The whole row takes the click, and it returns the new state. With
/// None it says Mixed and sits in the middle, and a click turns it on.
pub fn toggle(ui: &mut Ui, label: &str, tip: &str, on: impl Into<Option<bool>>) -> Option<bool> {
    toggle_in(ui, 30.0, label, tip, on)
}

/// A [`toggle`] of a set height. Its switch is two thirds of that.
pub fn toggle_in(ui: &mut Ui, height: f32, label: &str, tip: &str, on: impl Into<Option<bool>>) -> Option<bool> {
    let t = Tokens::get();
    let (font, high) = (text_size(ui), height / 1.5);
    let wide = high * 1.8;
    let state = on.into();
    let on = state == Some(true);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::CheckBox, true, on, label));
    let mixed = if state.is_none() { "Mixed" } else { "" };
    let mixed = elided(ui, mixed, note_size(ui), t.text_dim, 60.0);
    write(ui, rect, rect.left(), label, font, t.text, rect.width() - wide - 10.0 - mixed.size().x);
    ui.painter().galley(pos2(rect.right() - wide - 10.0 - mixed.size().x, rect.center().y - mixed.size().y / 2.0), mixed, t.text_dim);
    let track = Rect::from_center_size(pos2(rect.right() - wide / 2.0, rect.center().y), vec2(wide, high));
    ui.painter().rect_filled(track, high / 2.0, if on { t.accent } else { t.text_dim.gamma_multiply(0.5) });
    if r.has_focus() || r.hovered() {
        ui.painter().rect_stroke(track, high / 2.0, Stroke::new(1.0, t.accent), StrokeKind::Outside);
    }
    let x = match state {
        Some(true) => track.right() - high / 2.0,
        Some(false) => track.left() + high / 2.0,
        None => track.center().x,
    };
    ui.painter().circle_filled(pos2(x, track.center().y), high * 0.4, Color32::WHITE);
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked().then_some(!on)
}

/// A pill that is lit while it is on. Put them in `horizontal_wrapped`.
pub fn chip(ui: &mut Ui, label: &str, tip: &str, on: bool) -> bool {
    chip_in(ui, label, tip, on).clicked()
}

/// A [`chip`] to hang a menu on.
pub fn chip_in(ui: &mut Ui, label: &str, tip: &str, on: bool) -> Response {
    let t = Tokens::get();
    let c = if on { t.text } else { t.text_dim };
    let galley = ui.painter().layout_no_wrap(label.into(), FontId::proportional(TEXT), c);
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, 28.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::CheckBox, true, on, label));
    let edge = if on || r.hovered() || r.has_focus() { t.accent } else { t.control_border };
    ui.painter().rect(rect, 14.0, if on { t.accent_soft } else { Color32::TRANSPARENT }, Stroke::new(1.0, edge), StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, c);
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_cut_name_is_marked_for_its_hover() {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 100.0))), ..Default::default() };
        let mut frame = ctx.run_ui(input, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(84.0, 20.0), Sense::hover());
            let short = write(ui, rect, rect.left(), "Width", 14.0, Color32::WHITE, 84.0);
            let long = write(ui, rect, rect.left(), "Differential Pairs Routing", 14.0, Color32::WHITE, 84.0);
            assert!(!short, "a short name fits");
            assert!(long, "a long name is cut");
        });
        frame.textures_delta.clear();
    }
}
