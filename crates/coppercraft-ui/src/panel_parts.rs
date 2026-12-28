//! The parts the side panels are made of, at the Projects panel's size: text 13, notes 12, rows 20. A list
//! row is [`super::panel_rows::Row`]; the bigger header, boxes and folds of Properties are in
//! [`super::prop_rows`].

use super::fonts::bold;
use super::panel_rows::{NOTE, ROW, TEXT, line_text};
use super::{prop_rows, unbuilt};
use egui::{Align, Align2, Color32, CursorIcon, FontId, Id, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;

/// The height of a section's heading and of a box, button or row of choices in a panel.
pub const CONTROL: f32 = 24.0;
/// What a panel whose list fills it leaves under the list for the closed [`coming_soon`].
pub fn soon_room() -> f32 {
    if unbuilt::shown() { CONTROL + 14.0 } else { 0.0 }
}
const CHIP: f32 = 22.0;
/// What a field's label takes, and the least its control is left with beside it.
const LABEL: f32 = 104.0;
const LEAST: f32 = 90.0;

/// A heading's line: a rule above it unless it is the first thing in the panel, its title in bold
/// from `left`, and a dim count. Gives where the count ends.
fn title(ui: &Ui, r: Rect, left: f32, text: &str, count: Option<usize>) -> f32 {
    let t = Tokens::get();
    if r.top() > ui.max_rect().top() + 1.0 {
        ui.painter().hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0, t.dialog_rule));
    }
    let from = |x: f32| Rect::from_min_max(pos2(x, r.top()), pos2(r.right(), r.bottom()));
    let end = left + line_text(ui, from(left), Align::Min, text, bold(ui, TEXT), t.form_ink);
    match count {
        Some(n) => end + 6.0 + line_text(ui, from(end + 6.0), Align::Min, &n.to_string(), FontId::proportional(NOTE), t.form_dim),
        None => end,
    }
}

/// The heading of a part of a panel, with how many things are in it. `action` is a link at the
/// right: its text and what it does. True when that was clicked.
pub fn section(ui: &mut Ui, text: &str, count: Option<usize>, action: Option<(&str, &str)>) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL), Sense::hover());
    title(ui, r, r.left(), text, count);
    let Some((name, tip)) = action else { return false };
    let t = Tokens::get();
    let wide = ui.painter().layout_no_wrap(name.into(), FontId::proportional(TEXT), t.accent).size().x;
    let at = Rect::from_min_max(pos2(r.right() - wide - 4.0, r.top()), r.max);
    let link = ui.interact(at, resp.id.with("action"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
    link.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    line_text(ui, at, Align::Max, name, FontId::proportional(TEXT), if link.hovered() || link.has_focus() { t.form_ink } else { t.accent });
    link.clicked()
}

/// A [`section`] that folds, and stays as it was left. `open` is how it starts, and `end` draws what is at its right.
pub fn fold(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, text: &str, count: Option<usize>, open: bool, end: impl FnOnce(&mut Ui), body: impl FnOnce(&mut Ui)) {
    let id = Id::unique(("panel fold", id));
    let mut open = ui.data_mut(|d| d.get_persisted(id)).unwrap_or(open);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL), Sense::hover());
    let resp = ui.interact(r, id.with("line"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::selected(Role::DisclosureTriangle, true, open, text));
    let t = Tokens::get();
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, t.radius_sm, t.hover);
    }
    super::panel_rows::arrow(ui.painter(), pos2(r.left() + 5.0, r.center().y), open, t.form_dim);
    title(ui, r, r.left() + 14.0, text, count);
    end(&mut ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(Align::Center))));
    if resp.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(id, open));
    }
    if open {
        body(ui);
        ui.add_space(4.0);
    }
}

/// What a panel does not do yet, folded away at its end: Altium's sections and their fields.
pub fn coming_soon<'a>(ui: &mut Ui, id: &str, parts: &[(&'a str, Vec<&'a str>)]) {
    let count: usize = parts.iter().map(|p| p.1.len()).sum();
    if count == 0 {
        return;
    }
    ui.add_space(6.0);
    fold(ui, ("coming soon", id), "Coming soon", Some(count), false, |_| {}, |ui| {
        for (name, fields) in parts {
            if !name.is_empty() {
                super::panel_rows::heading(ui, name, 0);
            }
            fields.iter().for_each(|f| unbuilt::field_row(ui, f));
        }
    });
}

/// A line between two parts of a panel.
pub fn rule(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y.floor() + 0.5, Stroke::new(1.0, Tokens::get().dialog_rule));
}

/// Wrapped dim text, such as why a list is empty.
pub fn dim(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(NOTE).color(Tokens::get().form_dim)).wrap());
}

/// A dim label with its control beside it, or under it when the panel is too narrow for both. The
/// control gets the width that is left.
pub fn field<R>(ui: &mut Ui, label: &str, tip: &str, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let name = |ui: &mut Ui, wide: f32| {
        let (r, resp) = ui.allocate_exact_size(vec2(wide, CONTROL), Sense::hover());
        line_text(ui, r, Align::Min, label, FontId::proportional(TEXT), Tokens::get().form_dim);
        if !tip.is_empty() {
            resp.on_hover_text(tip);
        }
    };
    let all = ui.available_width();
    if all < LABEL + LEAST {
        name(ui, all);
        return add(ui, all);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        name(ui, LABEL);
        add(ui, all - LABEL)
    })
    .inner
}

/// A pill that is lit while it is on, with how many things it stands for. Put them in
/// `horizontal_wrapped`. True when it was clicked.
pub fn chip(ui: &mut Ui, label: &str, count: Option<usize>, tip: &str, on: bool) -> bool {
    let t = Tokens::get();
    let ink = if on { t.form_ink } else { t.form_dim };
    let lay = |text: String, ink| ui.painter().layout_no_wrap(text, FontId::proportional(TEXT), ink);
    let (name, count) = (lay(label.into(), ink), lay(count.map(|n| format!(" {n}")).unwrap_or_default(), t.form_dim));
    let text = name.size().x + count.size().x;
    let (r, resp) = ui.allocate_exact_size(vec2(text + 18.0, CHIP), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, format!("{label}{}", count.text())));
    let edge = if on || resp.hovered() || resp.has_focus() { t.accent } else { t.control_border };
    ui.painter().rect(r, CHIP / 2.0, if on { t.accent_soft } else { egui::Color32::TRANSPARENT }, Stroke::new(1.0, edge), StrokeKind::Inside);
    let at = pos2(r.center().x - text / 2.0, r.center().y - name.size().y / 2.0);
    let wide = name.size().x;
    ui.painter().galley(at, name, ink);
    ui.painter().galley(at + vec2(wide, 0.0), count, t.form_dim);
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if tip.is_empty() { resp.clicked() } else { resp.on_hover_text(tip).clicked() }
}

/// `count` rows of [`ROW`] height, of which only those in view are drawn: `add` gets the number of
/// each. It scrolls with the panel around it.
pub fn list(ui: &mut Ui, count: usize, add: impl FnMut(&mut Ui, usize)) {
    list_by(ui, count, |i| i as f32 * ROW, add);
}

/// [`list`] with rows of any height: `top` gives where each one starts, and at `count` where the
/// last one ends.
pub fn list_by(ui: &mut Ui, count: usize, top: impl Fn(usize) -> f32, mut add: impl FnMut(&mut Ui, usize)) {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), top(count)), Sense::hover());
    // How many rows start above `y`.
    let above = |y: f32| {
        let (mut low, mut high) = (0, count);
        while low < high {
            let mid = (low + high) / 2;
            if top(mid) < y - all.top() { low = mid + 1 } else { high = mid }
        }
        low
    };
    let clip = ui.clip_rect();
    let seen = above(clip.top() + 0.5).saturating_sub(1)..above(clip.bottom());
    let at = Rect::from_min_max(pos2(all.left(), all.top() + top(seen.start)), all.max);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(egui::Layout::top_down(Align::Min)));
    child.spacing_mut().item_spacing.y = 0.0;
    seen.for_each(|i| add(&mut child, i));
}

/// A [`table`]'s column. One of width 0 shares what the others leave; numbers go to the `right`.
pub struct Col<'a> {
    pub title: &'a str,
    pub width: f32,
    pub right: bool,
}

/// A cell being typed in: where it is and the text so far.
pub struct Editing {
    pub row: usize,
    pub col: usize,
    pub text: String,
    /// Not drawn yet, so the keyboard is not in it.
    fresh: bool,
}

/// A table that draws only the rows in view. `cell` gives the text at (row, column), and `selected`
/// the rows that are lit.
pub struct Table<'a, S, C> {
    pub id: &'a str,
    pub cols: &'a [Col<'a>],
    pub rows: usize,
    pub tip: &'a str,
    pub selected: S,
    pub cell: C,
}

/// What was done to a [`Table`]: the cell that was clicked, and the one with new text.
#[derive(Default)]
pub struct Done {
    pub picked: Option<(usize, usize)>,
    pub changed: Option<(usize, usize, String)>,
    /// With [`More::sort`]: the heading that was clicked, and the column made wider by dragging its edge.
    pub head: Option<usize>,
    pub drag: Option<(usize, f32)>,
}

/// What a [`Table`] can do besides showing text.
#[derive(Default)]
pub struct More<'m> {
    /// A cell's colour where it is not the usual one.
    pub ink: Option<&'m dyn Fn(usize, usize) -> Option<Color32>>,
    /// Gets each row in view with its response: for an icon, a double click, a menu or a tip.
    pub row: Option<&'m mut dyn FnMut(&mut Ui, usize, &Response)>,
    /// The column the rows are sorted by and whether it goes up. The headings can then be clicked
    /// and their edges dragged.
    pub sort: Option<(usize, bool)>,
    /// Scroll to this row.
    pub reveal: Option<usize>,
}

const GAP: f32 = 8.0;
/// What an edit of a [`Table`]'s cells needs: the one being typed in, and which can be.
pub type Edit<'e> = Option<(&'e mut Option<Editing>, &'e dyn Fn(usize, usize) -> bool)>;

impl<S: Fn(usize) -> bool, C: Fn(usize, usize) -> String> Table<'_, S, C> {
    /// Each column's width when the table gets `room`.
    fn widths(&self, room: f32) -> Vec<f32> {
        let left = room - self.cols.iter().map(|c| c.width + GAP).sum::<f32>();
        let share = (left / self.cols.iter().filter(|c| c.width == 0.0).count().max(1) as f32).max(30.0);
        self.cols.iter().map(|c| if c.width == 0.0 { share } else { c.width }).collect()
    }

    /// Where cell `col` of the row `r` is.
    fn at(r: Rect, wide: &[f32], col: usize) -> Rect {
        let left = r.left() + GAP / 2.0 + wide[..col].iter().map(|w| w + GAP).sum::<f32>();
        Rect::from_x_y_ranges(left..=left + wide[col], r.y_range())
    }

    fn line(&self, ui: &Ui, r: Rect, wide: &[f32], ink: impl Fn(usize) -> Color32, text: impl Fn(usize) -> String) {
        for (i, c) in self.cols.iter().enumerate() {
            let at = Self::at(r, wide, i);
            // A wide list scrolls sideways: the columns out of view cost nothing.
            if ui.clip_rect().x_range().intersects(at.x_range()) {
                line_text(ui, at, if c.right { Align::Max } else { Align::Min }, &text(i), FontId::proportional(TEXT), ink(i));
            }
        }
        ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, Tokens::get().dialog_rule));
    }

    fn body(&self, ui: &mut Ui, wide: &[f32], edit: Edit, more: &mut More) -> Done {
        let t = Tokens::get();
        let mut done = Done::default();
        let (mut none, mut can): (Option<Editing>, &dyn Fn(usize, usize) -> bool) = (None, &|_, _| false);
        let editing = match edit {
            Some((e, f)) => {
                can = f;
                e
            }
            None => &mut none,
        };
        let mut drawn = false;
        if let Some(row) = more.reveal {
            let top = ui.cursor().top() + row as f32 * ROW;
            ui.scroll_to_rect(Rect::from_x_y_ranges(ui.clip_rect().x_range(), top..=top + ROW), Some(Align::Center));
        }
        list(ui, self.rows, |ui, row| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let resp = ui.interact(r, Id::unique(("panel table", self.id, row)), Sense::click());
            let on = (self.selected)(row);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, (0..self.cols.len()).map(|c| (self.cell)(row, c)).collect::<Vec<_>>().join(", ")));
            if on || resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r, 0.0, if on { t.accent_soft } else { t.hover });
            }
            let typed = editing.as_ref().filter(|e| e.row == row).map(|e| e.col);
            self.line(ui, r, wide, |i| more.ink.and_then(|f| f(row, i)).unwrap_or(t.form_ink), |i| if typed == Some(i) { String::new() } else { (self.cell)(row, i) });
            if let (Some(col), Some(e)) = (typed, editing.as_mut()) {
                drawn = true;
                if let Some(new) = type_in(ui, Self::at(r, wide, col).expand2(vec2(3.0, 0.0)), Id::unique(("panel cell", self.id)), e, self.cols[col].right) {
                    done.changed = new.then(|| (row, col, std::mem::take(&mut e.text)));
                    *editing = None;
                }
            }
            if resp.clicked() {
                let x = resp.interact_pointer_pos().map_or(r.left(), |p| p.x);
                done.picked = Some((row, (0..wide.len()).rfind(|&c| x >= Self::at(r, wide, c).left() - GAP / 2.0).unwrap_or(0)));
            }
            if let Some(f) = &mut more.row {
                f(ui, row, &resp);
            }
            if !self.tip.is_empty() {
                resp.on_hover_text(self.tip);
            }
        });
        // Leaving a cell keeps what was typed: here for another cell, or scrolled out of view.
        let next = done.picked.filter(|p| can(p.0, p.1) && !ui.input(|i| i.modifiers.command));
        if (next.is_some() || !drawn) && let Some(e) = editing.take() {
            done.changed = Some((e.row, e.col, e.text));
        }
        if let Some((row, col)) = next {
            *editing = Some(Editing { row, col, text: (self.cell)(row, col), fresh: true });
            ui.ctx().request_repaint();
        }
        done.changed.take_if(|(row, col, text)| *row >= self.rows || *text == (self.cell)(*row, *col));
        done
    }

    fn head(&self, ui: &mut Ui) -> Rect {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        ui.add_space(-ui.spacing().item_spacing.y);
        r
    }

    /// Draw it `height` high with its headings staying put; a table wider than the panel scrolls
    /// sideways. With `edit`, a click on a cell it allows types in that cell: Enter or a click
    /// elsewhere keeps the text and Esc does not.
    pub fn show_in(&self, ui: &mut Ui, height: f32, edit: Edit) -> Done {
        self.show_more(ui, height, edit, More::default())
    }

    /// [`Self::show_in`] with [`More`].
    pub fn show_more(&self, ui: &mut Ui, height: f32, edit: Edit, mut more: More) -> Done {
        let wide = self.widths(ui.available_width());
        let head = self.head(ui);
        let all = wide.iter().map(|w| w + GAP).sum::<f32>().max(head.width());
        let area = egui::ScrollArea::both().id_salt(("panel table", self.id)).auto_shrink([false, true]).max_height((height - ROW).max(ROW));
        let out = area.show(ui, |ui| {
            ui.set_min_width(all);
            self.body(ui, &wide, edit, &mut more)
        });
        let mut titles = ui.new_child(egui::UiBuilder::new().max_rect(head));
        titles.shrink_clip_rect(head);
        let line = Rect::from_min_size(head.min - vec2(out.state.clamped_offset().x, 0.0), vec2(all, ROW));
        self.line(&titles, line, &wide, |_| Tokens::get().form_dim, |i| self.cols[i].title.to_string());
        if let Some((i, up)) = more.sort.filter(|s| s.0 < self.cols.len()) {
            // The arrow is painted: the font has no arrow glyph.
            let (at, c, ink) = (Self::at(line, &wide, i), &self.cols[i], Tokens::get().form_dim);
            let title = titles.painter().layout_no_wrap(c.title.into(), FontId::proportional(TEXT), ink).size().x + 9.0;
            let (mid, tip) = (pos2(if c.right { at.right() - title } else { at.left() + title }, at.center().y), if up { -2.5 } else { 2.5 });
            titles.painter().add(egui::Shape::convex_polygon(vec![mid + vec2(0.0, tip), mid + vec2(3.5, -tip), mid + vec2(-3.5, -tip)], ink, Stroke::NONE));
        }
        let mut done = out.inner;
        if more.sort.is_some() {
            self.headings(&mut titles, line, &wide, &mut done);
        }
        done
    }

    /// Clicks on the headings and drags of their edges. A column before the one that shares what is
    /// left has its edge at the right, one after it at the left.
    fn headings(&self, ui: &mut Ui, line: Rect, wide: &[f32], done: &mut Done) {
        let share = self.cols.iter().position(|c| c.width == 0.0).unwrap_or(self.cols.len());
        for (i, c) in self.cols.iter().enumerate().filter(|(_, c)| !c.title.is_empty()) {
            let (at, id) = (Self::at(line, wide, i), Id::unique(("panel heading", self.id, i)));
            let r = ui.interact(at, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Sort by this");
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, c.title));
            if r.clicked() {
                done.head = Some(i);
            }
            if i != share {
                let (x, way) = if i < share { (at.right() + GAP / 2.0, 1.0) } else { (at.left() - GAP / 2.0, -1.0) };
                let grip = ui.interact(Rect::from_x_y_ranges(x - 3.0..=x + 3.0, at.y_range()), id.with("edge"), Sense::drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
                if grip.dragged() {
                    done.drag = Some((i, way * grip.drag_delta().x));
                }
            }
        }
    }
}

/// The box of a cell being typed in. Something when it is left: whether to keep the text.
fn type_in(ui: &mut Ui, at: Rect, id: Id, e: &mut Editing, right: bool) -> Option<bool> {
    let end = e.fresh.then(|| egui::text::CCursor::new(e.text.chars().count()));
    let edit = prop_rows::text_box(ui, &mut e.text, "", true, false).font(FontId::proportional(TEXT)).margin(egui::Margin::symmetric(3, 0)).id(id).min_size(at.size()).desired_width(at.width() - 6.0).align(if right { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER });
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(at));
    let r = ui.add(edit.frame(egui::Frame::NONE.fill(Tokens::get().control_fill).inner_margin(egui::Margin::symmetric(3, 0)).stroke(Stroke::new(1.0, Tokens::get().accent))));
    if let Some(end) = end {
        e.fresh = false;
        r.request_focus();
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), id);
        return None;
    }
    (!r.has_focus()).then(|| !ui.input(|i| i.key_pressed(egui::Key::Escape)))
}

/// What is left of a panel's height under the last thing drawn, less the closed [`coming_soon`]:
/// for a list that fills the panel. Never less than `least`.
pub fn height_left(ui: &Ui, least: f32) -> f32 {
    // Not from where it is on the screen: that moves as the panel scrolls.
    let above = ui.cursor().top() - ui.min_rect().top();
    (ui.clip_rect().height() - above - soon_room() - 6.0).max(least)
}

/// A panel with nothing in it: what it is for or why it is empty, and in `add` what to do about it.
pub fn empty<R>(ui: &mut Ui, title: &str, text: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::get();
    ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width().min(300.0));
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(20.0);
        if !title.is_empty() {
            let font = bold(ui, TEXT);
            ui.add(egui::Label::new(RichText::new(title).font(font).color(t.form_ink)).wrap());
        }
        ui.add(egui::Label::new(RichText::new(text).size(NOTE).color(t.form_dim)).wrap());
        add(ui)
    })
    .inner
}

/// A panel that is not built yet, with what it will be for.
pub fn unbuilt(ui: &mut Ui, title: &str, text: &str) {
    empty(ui, title, text, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(36.0, 18.0), Sense::hover());
        unbuilt::pill(ui, r.right(), r.center().y);
    });
}

/// The button that does what the panel is for, filled, `width` wide. True when it was clicked.
pub fn main_button(ui: &mut Ui, text: &str, tip: &str, width: f32) -> bool {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(width, CONTROL), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    ui.painter().rect_filled(r, 6.0, if resp.hovered() || resp.has_focus() { t.accent.gamma_multiply(0.85) } else { t.accent });
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(TEXT), t.on_accent);
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked()
}

/// An edged button as high as a panel's other controls.
pub fn button(ui: &mut Ui, text: &str, tip: &str) -> Response {
    prop_rows::button_in(ui, text, TEXT, CONTROL).on_hover_text(tip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn wheel(by: f32) -> egui::Event {
        egui::Event::MouseWheel { source: egui::MouseWheelSource::Wheel, unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -by), phase: egui::TouchPhase::Move, modifiers: Default::default() }
    }

    #[test]
    fn a_long_table_draws_only_the_rows_in_view() {
        let ctx = egui::Context::default();
        let read = Cell::new(0);
        let frame = |events| {
            read.set(0);
            let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 400.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                let cols = [Col { title: "Name", width: 0.0, right: false }];
                let cell = |row, _| {
                    read.set(read.get() + 1);
                    format!("row {row}")
                };
                Table { id: "long", cols: &cols, rows: 10_000, tip: "", selected: |_| false, cell }.show_in(ui, 400.0, None);
            });
            out.textures_delta.clear();
            super::super::popout::fake::text(&out.shapes).into_iter().filter(|t| t.0.starts_with("row ")).map(|t| t.0).collect::<Vec<_>>()
        };
        let mut tops = Vec::new();
        for by in [0.0, 60_000.0, 1e6] {
            frame(vec![egui::Event::PointerMoved(pos2(100.0, 200.0)), wheel(by)]);
            for _ in 0..60 {
                frame(vec![]);
            }
            let rows = frame(vec![]);
            assert!((18..=24).contains(&rows.len()), "{} rows after {by}", rows.len());
            assert!(read.get() <= 2 * rows.len(), "{} cells read", read.get());
            tops.push(rows);
        }
        assert!(tops[0][0] == "row 0" && !tops[1].contains(&tops[0][0]) && tops[2].last().unwrap() == "row 9999", "{tops:?}");
    }

    /// Frames of a 320 x 400 table of 1,000 rows whose first column can be typed in.
    struct Rig {
        ctx: egui::Context,
        editing: Option<Editing>,
        names: Vec<String>,
    }

    impl Rig {
        fn frame(&mut self, events: Vec<egui::Event>) -> (Vec<(String, Rect)>, Done) {
            let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 400.0)));
            let mut done = Done::default();
            let mut out = self.ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                let cols = [Col { title: "Name", width: 200.0, right: false }, Col { title: "Row", width: 300.0, right: false }];
                let table = Table { id: "typed", cols: &cols, rows: self.names.len(), tip: "", selected: |_| false, cell: |row: usize, col| if col == 0 { self.names[row].clone() } else { format!("{row}") } };
                done = table.show_in(ui, 300.0, Some((&mut self.editing, &|_, col| col == 0)));
            });
            out.textures_delta.clear();
            if let Some((row, _, text)) = &done.changed {
                self.names[*row] = text.clone();
            }
            (super::super::popout::fake::text(&out.shapes), done)
        }

        fn click(&mut self, text: &str) -> Done {
            let pos = self.frame(vec![]).0.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1.center();
            let press = |pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default() };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![press(true)]);
            let done = self.frame(vec![press(false)]).1;
            self.frame(vec![]);
            done
        }

        fn key(&mut self, key: egui::Key) {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
            self.frame(vec![]);
        }
    }

    #[test]
    fn a_cell_keeps_what_is_typed_unless_esc_is_pressed() {
        let mut rig = Rig { ctx: egui::Context::default(), editing: None, names: (0..1000).map(|i| format!("name {i}")).collect() };
        assert_eq!(rig.click("name 3").picked, Some((3, 0)));
        rig.frame(vec![egui::Event::Text("!".into())]);
        rig.key(egui::Key::Enter);
        assert_eq!((rig.names[3].as_str(), rig.editing.is_none()), ("name 3!", true));
        rig.click("name 4");
        rig.frame(vec![egui::Event::Text("!".into())]);
        rig.key(egui::Key::Escape);
        assert_eq!((rig.names[4].as_str(), rig.editing.is_none()), ("name 4", true));
        // From one cell straight into another.
        rig.click("name 5");
        rig.frame(vec![egui::Event::Text("!".into())]);
        rig.click("name 6");
        assert_eq!((rig.names[5].as_str(), rig.editing.as_ref().map(|e| e.row)), ("name 5!", Some(6)));
        // Scrolled away, the text is kept too, and the headings stay.
        rig.frame(vec![egui::Event::Text("!".into())]);
        for _ in 0..4 {
            rig.frame(vec![wheel(2000.0)]);
        }
        let shown = rig.frame(vec![]).0;
        assert_eq!((rig.names[6].as_str(), rig.editing.is_none()), ("name 6!", true));
        assert!(shown.iter().any(|t| t.0 == "Name") && !shown.iter().any(|t| t.0 == "name 5!"));
    }
}
