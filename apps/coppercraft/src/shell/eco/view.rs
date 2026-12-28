//! Drawing the change order: chips, the first warning, the table and the footer. Only the rows in
//! view are drawn, so a list of thousands stays quick.

use super::list::{Entry, List, Show};
use super::{Act, Eco, Fix};
use crate::shell::dialog::{Mark, Part, Popup, Size, button, chip, filter_field, main_button, mark};
use egui::{Align, Align2, Color32, FontId, Label, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit::type_face::semibold;

const TEXT: f32 = 13.0;
const ROW: f32 = 28.0;
/// Below this width the table scrolls sideways.
const TABLE: f32 = 800.0;

/// Where each column starts.
const ENABLE: f32 = 13.0;
const TICK: f32 = 31.0;
const ACTION: f32 = 67.0;
const OBJECT: f32 = 181.0;
const CHANGE: f32 = 321.0;
/// The last three, from the right edge.
const DOCUMENT: f32 = 307.0;
const CHECK: f32 = 119.0;
const DONE: f32 = 55.0;

pub(super) fn show(e: &mut Eco, ctx: &egui::Context) -> Act {
    let mut act = Act::default();
    let mut typing = false;
    let subtitle = e.subtitle.clone();
    let shown = Popup { id: "eco", title: "Engineering Change Order", subtitle: &subtitle, size: Size::Large }.show(ctx, |ui, part| {
        ui.style_mut().override_font_id = Some(FontId::proportional(TEXT));
        match part {
            Part::Body => body(e, ui, &mut act, &mut typing),
            Part::Buttons => buttons(e, ui, &mut act),
            Part::Status => status(e, ui),
        }
    });
    act.close |= shown.close;
    // Enter in the filter is not a wish to change the design.
    act.execute |= shown.enter && !typing && e.can_execute();
    act
}

fn body(e: &mut Eco, ui: &mut Ui, act: &mut Act, typing: &mut bool) {
    let t = Tokens::get();
    let bottom = ui.clip_rect().bottom();
    ui.spacing_mut().item_spacing.y = 12.0;
    if e.list.count(e.show) == 0 && (e.show == Show::Errors || (e.show == Show::Warnings && e.notes.is_empty())) {
        e.show = Show::All;
    }
    *typing = chips(e, ui);
    if let Some(why) = &e.error {
        let annotate = why.starts_with("annotate first").then_some("Annotate");
        act.annotate = bar(ui, t.error, "", why, annotate).is_some_and(|r| r.on_hover_text("Number the parts (Tools > Annotate), then make this list again").clicked());
    }
    wiring(e, ui);
    if e.show == Show::Warnings {
        return egui::ScrollArea::vertical().id_salt("eco_notes").auto_shrink(false).max_height(bottom - ui.cursor().top()).show(ui, |ui| {
            for note in &e.notes {
                if ui.horizontal(|ui| note_line(ui, note)).inner { act.fix.clone_from(&note.fix) }
            }
        }).inner;
    }
    if let Some(note) = e.notes.first()
        && bar(ui, t.warning, &note.head, &note.rest, note.fix.as_ref().map(Fix::label)).is_some_and(|r| r.clicked())
    {
        act.fix.clone_from(&note.fix);
    }
    if e.list.rows.is_empty() {
        if e.error.is_none() {
            ui.label(match (&e.library, e.back) {
                (Some(_), _) => "The placed parts already match the library: nothing to change.",
                (None, true) => "The schematic already matches the PCB: nothing to change.",
                (None, false) => "The PCB already matches the schematic: nothing to change.",
            });
        }
        return;
    }
    let height = (bottom - ui.cursor().top() - 4.0).max(4.0 * ROW);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect(rect, 8, t.dialog_bg, Stroke::new(1.0, t.dialog_rule), egui::StrokeKind::Inside);
    table(e, &mut ui.new_child(UiBuilder::new().max_rect(rect.shrink(1.0))));
}

impl Fix {
    fn label(&self) -> &'static str {
        match self {
            Self::ChooseFootprint(_) => "Choose Footprint",
            Self::ShowPart(_) => "Show Part",
        }
    }
}

/// The filters; true while the name is typed in.
fn chips(e: &mut Eco, ui: &mut Ui) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let errors = e.list.count(Show::Errors);
        let all = [
            ("All", Show::All, None),
            ("Add", Show::Only(Mark::Added), Some(Mark::Added)),
            ("Change", Show::Only(Mark::Changed), Some(Mark::Changed)),
            ("Remove", Show::Only(Mark::Removed), Some(Mark::Removed)),
            ("Warnings", Show::Warnings, Some(Mark::Warning)),
            ("Errors", Show::Errors, None),
        ];
        for (text, show, sign) in all.into_iter().filter(|c| c.1 != Show::Errors || errors > 0) {
            let count = if show == Show::Warnings { e.notes.len() } else { e.list.count(show) };
            if chip(ui, text, count, e.show == show, sign).clicked() { e.show = show }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            filter_field(ui, &mut e.name, 152.0, "Filter by name")
        }).inner
    }).inner
}

/// A tinted line over the table, its text cut to one line, with a button for what helps.
fn bar(ui: &mut Ui, colour: Color32, head: &str, rest: &str, help: Option<&str>) -> Option<egui::Response> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    ui.painter().rect_filled(rect, 6, colour.gamma_multiply(0.18));
    let mut row = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
    let pressed = help.map(|h| button(&mut row, h));
    row.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.add_space(6.0);
        mark(ui, Mark::Warning, 18.0);
        ui.add(Label::new(sentence(ui, head, rest)).selectable(false).truncate());
    });
    response.on_hover_text(format!("{head}{rest}"));
    pressed
}

/// A bold start and the rest in one run of text.
fn sentence(ui: &Ui, head: &str, rest: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let colour = Tokens::get().text;
    for (text, font) in [(head, bold(ui, TEXT)), (rest, FontId::proportional(TEXT))] {
        job.append(text, 0.0, egui::TextFormat::simple(font, colour));
    }
    job
}

/// The semibold face, or the regular one in a context that has none (a test's).
pub(in crate::shell) fn bold(ui: &Ui, size: f32) -> FontId {
    bold_font(ui.ctx(), size)
}

pub(in crate::shell) fn bold_font(ctx: &egui::Context, size: f32) -> FontId {
    bound(ctx, semibold(size))
}

/// `font`, or the regular face where its family is not installed.
pub(in crate::shell) fn bound(ctx: &egui::Context, font: FontId) -> FontId {
    if ctx.fonts(|f| f.definitions().families.contains_key(&font.family)) { font } else { FontId::proportional(font.size) }
}

/// One warning in full; true when its button was pressed.
fn note_line(ui: &mut Ui, note: &super::Note) -> bool {
    let width = ui.available_width() - 160.0;
    let text = sentence(ui, &note.head, &note.rest);
    ui.allocate_ui_with_layout(vec2(width, 32.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(width);
        mark(ui, Mark::Warning, 18.0);
        ui.add(Label::new(text).wrap());
    });
    note.fix.as_ref().is_some_and(|f| ui.with_layout(Layout::right_to_left(Align::Center), |ui| button(ui, f.label()).clicked()).inner)
}

/// Pins that move on the sheet wait for a yes.
fn wiring(e: &mut Eco, ui: &mut Ui) {
    let Some(l) = e.library.as_mut().filter(|_| !e.done) else { return };
    let parts = l.wiring().join(", ");
    if parts.is_empty() { return }
    let text = format!("Pins move, go or swap on {parts}. Wires stay where they are and may no longer connect.");
    egui::Frame::NONE.fill(Tokens::get().error.gamma_multiply(0.18)).corner_radius(6).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add(Label::new(text).wrap());
        ui.checkbox(&mut l.allow, "Change these pins anyway");
    });
}

fn table(e: &mut Eco, ui: &mut Ui) {
    let t = Tokens::get();
    egui::ScrollArea::horizontal().id_salt("eco_across").auto_shrink(false).show(ui, |ui| {
        let width = ui.available_width().max(TABLE);
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 0.0;
        let (head, _) = ui.allocate_exact_size(vec2(width, 31.0), Sense::hover());
        for (x, text) in [(ENABLE, "Enable"), (ACTION, "Action"), (OBJECT, "Affected Object"), (CHANGE, "Change"), (width - DOCUMENT, "Affected Document"), (width - CHECK, "Check"), (width - DONE, "Done")] {
            ui.painter().text(pos2(head.left() + x, head.center().y), Align2::LEFT_CENTER, text, FontId::proportional(TEXT), t.text_dim);
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, t.dialog_rule));
        let entries = e.list.entries(e.show, &e.name);
        let mut tick: Option<(Vec<usize>, bool)> = None;
        egui::ScrollArea::vertical().id_salt("eco_rows").auto_shrink(false).show_rows(ui, ROW, entries.len(), |ui, range| {
            for entry in &entries[range] {
                let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
                match *entry {
                    Entry::Group { group, rows, on } => {
                        let mut all = on == rows;
                        if group_row(ui, rect, &mut e.list, group, (rows, on), &mut all, !e.done) {
                            // A click on a mixed group ticks all of it.
                            tick = Some((e.list.rows_of(group, e.show, &e.name), on < rows));
                        }
                    }
                    Entry::Row(i) => {
                        let mut on = e.list.rows[i].on;
                        if change_row(ui, rect, &e.list, i, &mut on, !e.done) { tick = Some((vec![i], on)) }
                    }
                }
            }
        });
        if let Some((rows, on)) = tick { e.set(&rows, on) }
        if entries.is_empty() {
            ui.painter().text(head.left_bottom() + vec2(ENABLE, 20.0), Align2::LEFT_CENTER, "No change matches the filter.", FontId::proportional(TEXT), t.text_dim);
        }
    });
}

/// The square to tick, on its own so that it is found by where it is drawn; true when clicked.
fn tick_box(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, on: &mut bool, mixed: bool, live: bool, hover: &str) -> bool {
    let at = Rect::from_center_size(pos2(rect.left() + TICK + 8.0, rect.center().y), vec2(16.0, 16.0));
    let ui = ui.new_child(UiBuilder::new().id_salt(("eco_tick", egui::Id::unique(id))).max_rect(at));
    let t = Tokens::get();
    let r = ui.interact(at.expand(4.0), ui.scope_id().with("tick"), if live { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, live, *on, hover));
    let full = *on || mixed;
    let edge = if r.has_focus() || r.hovered() && live { t.accent } else { t.control_border };
    ui.painter().rect(at, 4, if full { t.accent } else { t.field }, Stroke::new(1.0, if full { t.accent } else { edge }), egui::StrokeKind::Inside);
    let line: &[(f32, f32)] = if mixed { &[(4.0, 8.0), (12.0, 8.0)] } else if *on { &[(3.5, 8.0), (6.8, 11.5), (12.5, 4.5)] } else { &[] };
    if !line.is_empty() {
        ui.painter().line(line.iter().map(|&(x, y)| at.min + vec2(x, y)).collect(), Stroke::new(1.8, Color32::WHITE));
    }
    let clicked = r.clicked();
    if clicked { *on = !*on }
    if !hover.is_empty() { r.on_hover_text(hover); }
    clicked
}

/// Text in the row from `x` for `width`, cut to fit; hover then has all of it.
fn cell(ui: &Ui, rect: Rect, x: f32, width: f32, text: RichText) -> f32 {
    let galley = egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Truncate), width, FontId::proportional(TEXT));
    let size = galley.size();
    let at = pos2(rect.left() + x, rect.center().y - size.y / 2.0);
    if galley.elided {
        let whole = galley.text().to_string();
        ui.interact(Rect::from_min_size(at, size), ui.scope_id().with((at.x as i32, at.y as i32)), Sense::hover()).on_hover_text(whole);
    }
    ui.painter().galley(at, galley, Tokens::get().text);
    size.x
}

fn group_row(ui: &mut Ui, rect: Rect, list: &mut List, group: usize, (rows, on): (usize, usize), all: &mut bool, live: bool) -> bool {
    let t = Tokens::get();
    ui.painter().rect_filled(rect, 0, t.panel_header);
    let g = &mut list.groups[group];
    let fold = ui.interact(rect, ui.scope_id().with(("eco_fold", &g.title)), Sense::click());
    fold.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &g.title));
    if fold.clicked() { g.closed = !g.closed }
    let c = pos2(rect.left() + 18.0, rect.center().y);
    let points = if g.closed { [vec2(-2.5, -4.0), vec2(-2.5, 4.0), vec2(3.0, 0.0)] } else { [vec2(-4.0, -2.5), vec2(4.0, -2.5), vec2(0.0, 3.0)] };
    ui.painter().add(egui::Shape::convex_polygon(points.map(|p| c + p).to_vec(), t.text_dim, Stroke::NONE));
    let w = cell(ui, rect, 55.0, rect.width() - 100.0, RichText::new(&g.title).font(bold(ui, TEXT)).color(t.text));
    cell(ui, rect, 55.0 + w + 8.0, 80.0, RichText::new(rows.to_string()).color(t.text_dim));
    tick_box(ui, rect, ("group", &g.title), all, on > 0 && on < rows, live, "")
}

fn change_row(ui: &mut Ui, rect: Rect, list: &List, i: usize, on: &mut bool, live: bool) -> bool {
    let t = Tokens::get();
    let r = &list.rows[i];
    let bad = r.problem.as_ref().filter(|_| r.on);
    if bad.is_some() {
        ui.painter().rect_filled(rect, 0, t.error.gamma_multiply(0.22));
    }
    let waits = if r.followed { format!("Off because this is off: {}", list.waits_for(i)) } else { String::new() };
    let clicked = tick_box(ui, rect, ("row", i), on, false, live, &waits);
    let mut row = ui.new_child(UiBuilder::new().id_salt(("eco_row", i)).max_rect(rect));
    if !r.on { row.multiply_opacity(0.5) }
    let ui = &mut row;
    let sign = |ui: &mut Ui, x: f32, kind: Mark| drop(mark(&mut ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(rect.left() + x, rect.center().y - 9.0), vec2(18.0, 18.0)))), kind, 18.0));
    sign(ui, ACTION, r.line.mark());
    cell(ui, rect, ACTION + 26.0, OBJECT - ACTION - 30.0, RichText::new(r.line.verb()).color(t.text));
    cell(ui, rect, OBJECT, CHANGE - OBJECT - 12.0, RichText::new(&r.line.object).font(bold(ui, TEXT)).color(t.text));
    let room = rect.width() - DOCUMENT - CHANGE - 16.0;
    // A reason too long for its column runs on over the document's: why it cannot be made matters more.
    let long = bad.is_some_and(|why| ui.painter().layout_no_wrap(why.clone(), FontId::proportional(TEXT), t.error).size().x > room);
    match (bad, &r.line.from, &r.line.to) {
        (Some(why), ..) => drop(cell(ui, rect, CHANGE, if long { rect.width() - CHECK - CHANGE - 12.0 } else { room }, RichText::new(why).color(t.error))),
        (None, Some(from), Some(to)) => {
            let w = cell(ui, rect, CHANGE, room * 0.45, RichText::new(from).color(t.text_dim).strikethrough());
            let (x, y) = (rect.left() + CHANGE + w + 8.0, rect.center().y);
            let stroke = Stroke::new(1.3, t.text_dim);
            ui.painter().hline(x..=x + 12.0, y, stroke);
            ui.painter().line(vec![pos2(x + 8.0, y - 4.0), pos2(x + 12.0, y), pos2(x + 8.0, y + 4.0)], stroke);
            cell(ui, rect, CHANGE + w + 28.0, room - w - 28.0, RichText::new(to).color(t.text));
        }
        _ => drop(cell(ui, rect, CHANGE, room, RichText::new(r.line.detail()).color(t.text))),
    }
    if !long {
        cell(ui, rect, rect.width() - DOCUMENT, DOCUMENT - CHECK - 12.0, RichText::new(&r.document).color(t.text_dim));
    }
    if bad.is_some() {
        let c = pos2(rect.right() - CHECK + 18.0, rect.center().y);
        for s in [-1.0, 1.0] {
            ui.painter().line_segment([c + vec2(-4.5, -4.5 * s), c + vec2(4.5, 4.5 * s)], Stroke::new(1.8, t.error));
        }
    } else if r.on && r.checked {
        sign(ui, rect.width() - CHECK + 9.0, Mark::Checked);
    }
    if r.done { sign(ui, rect.width() - DONE + 7.0, Mark::Checked) }
    clicked
}

fn buttons(e: &Eco, ui: &mut Ui, act: &mut Act) {
    act.close = button(ui, "Close").clicked();
    let n = if e.done { 0 } else { e.list.ticked().count() };
    let execute = match n {
        0 => "Execute Changes".to_string(),
        1 => "Execute 1 Change".to_string(),
        n => format!("Execute {n} Changes"),
    };
    act.execute = main_button(ui, &execute, e.can_execute()).clicked();
    act.validate = ui.add_enabled_ui(e.can_validate(), |ui| button(ui, "Validate Changes")).inner.on_hover_text("Try the ticked changes on a copy of the design and mark each one that can be made").clicked();
    act.report = ui.add_enabled_ui(!e.list.rows.is_empty(), |ui| button(ui, "Report Changes...")).inner.on_hover_text("Write this list to a CSV or text file").clicked();
    act.history = button(ui, "View All ECOs").on_hover_text("Every change order made in this project, in Storage Manager").clicked();
}

fn status(e: &Eco, ui: &mut Ui) {
    let t = Tokens::get();
    let (good, head, rest) = e.status();
    let mut job = egui::text::LayoutJob::default();
    let colour = match good {
        Some(true) => t.form_success,
        Some(false) => t.error,
        None => t.text_dim,
    };
    job.append(&head, 0.0, egui::TextFormat::simple(FontId::proportional(TEXT), colour));
    job.append(&rest, 0.0, egui::TextFormat::simple(FontId::proportional(TEXT), t.text_dim));
    ui.add(Label::new(job).selectable(false).truncate()).on_hover_text(format!("{head}{rest}"));
}
