//! The Messages panel: a list of problems beside the canvas, and Altium's table (Class, Document,
//! Source, Message, Time, Date, No.) in the bottom dock.

use super::Shell;
use super::dialog::Kept;
use super::msgs::{CHIPS, COLS, Dest, Kind, Msg, View, checked_at, clock, date, icon, utc_offset};
use super::panel_parts::{CONTROL, Col, More, Table, button, chip, dim, empty};
use super::panel_rows::{NOTE, TEXT};
use super::prop_rows;
use coppercraft_model::Id;
use coppercraft_model::geom::Point;
use egui::{Color32, FontId, Rect, Sense, Ui, pos2, text::LayoutJob, vec2};
use solidcraft_theme::Tokens;
use std::collections::HashMap;
use std::rc::Rc;

/// From this width the panel is a table wherever it is.
const WIDE: f32 = 700.0;
/// Where a list row's text starts, the space above and below it, and the height of a line.
const LEFT: f32 = 32.0;
const PAD: f32 = 6.0;
const LINE: f32 = 16.0;
/// The most lines of a problem in the list. An import's or export's warning is shown in full.
const MOST: usize = 3;
/// The chosen message in full, under the rows.
const STRIP: f32 = 46.0;

/// How many messages each chip stands for, and when the last check ran.
#[derive(Clone, Copy, Default)]
struct Counts {
    chips: [usize; CHIPS.len()],
    suppressed: usize,
    all: usize,
    checked: Option<u64>,
}

type Shown = ((u32, usize), [bool; CHIPS.len()], String, (usize, bool), bool);

/// What the panel shows, worked out again only when the messages or what is asked for change.
#[derive(Default)]
pub(super) struct Lists {
    counts: Kept<(u32, usize), Counts>,
    order: Kept<Shown, Rc<Vec<usize>>>,
    /// Each list row's top and, last, the end of them all, for a width.
    tops: Kept<(Shown, u32), Rc<Vec<f32>>>,
}

fn count(items: &[Msg]) -> Counts {
    let mut c = Counts::default();
    for m in items.iter().filter(|m| m.dest() == Dest::Messages) {
        c.all += 1;
        if m.suppressed {
            c.suppressed += 1;
        } else {
            (0..CHIPS.len()).filter(|&i| m.in_chip(i)).for_each(|i| c.chips[i] += 1);
        }
        if matches!(m.kind, Kind::Drc | Kind::Erc) {
            c.checked = c.checked.max(Some(m.secs));
        }
    }
    c
}

/// The rows that show between `min` and `max`, given each row's top and, last, the end of them all.
fn in_view(tops: &[f32], min: f32, max: f32) -> std::ops::Range<usize> {
    let n = tops.len() - 1;
    let end = tops.partition_point(|&t| t < max).min(n);
    tops.partition_point(|&t| t <= min).saturating_sub(1).min(end)..end
}

/// How many lines a text takes in `room`, from the widths of its letters: laying out thousands of
/// rows to know how high each is would be slow.
struct Measure<'a> {
    ui: &'a Ui,
    wide: HashMap<char, f32>,
}

impl Measure<'_> {
    fn width(&mut self, c: char) -> f32 {
        let ui = self.ui;
        *self.wide.entry(c).or_insert_with(|| ui.painter().layout_no_wrap(c.into(), FontId::proportional(TEXT), Color32::WHITE).size().x)
    }

    fn lines(&mut self, text: &str, room: f32) -> usize {
        let (mut lines, mut x) = (1, 0.0);
        for word in text.split_inclusive([' ', '\n']) {
            let solid: f32 = word.trim_end().chars().map(|c| self.width(c)).sum();
            if x > 0.0 && x + solid > room {
                (lines, x) = (lines + 1, 0.0);
            }
            // A word longer than a line is cut.
            lines += (solid / room) as usize;
            x += solid % room + if word.ends_with(' ') { self.width(' ') } else { 0.0 };
            if word.ends_with('\n') {
                (lines, x) = (lines + 1, 0.0);
            }
        }
        lines
    }
}

/// The lines a message gets in the list.
fn most(m: &Msg) -> usize {
    if m.kind == Kind::Transfer { usize::MAX } else { MOST }
}

/// What was asked for while drawing.
#[derive(Default)]
struct Acts {
    probe: Option<(usize, Point)>,
    sheet: Option<(Id, Point)>,
    waive: Option<(Id, Point, Option<String>)>,
    waive_drc: Option<(usize, serde_json::Value)>,
    clear: Option<usize>,
    clear_all: bool,
    select: Option<u32>,
    show: Option<Show>,
}

#[derive(Clone, Copy)]
enum Show {
    Chip(usize),
    Suppressed,
}

impl View {
    fn turn(&mut self, show: Show) {
        match show {
            Show::Chip(i) => self.on[i] = !self.on[i],
            Show::Suppressed => self.show_suppressed = !self.show_suppressed,
        }
    }

    /// Errors, Warnings and Info with their counts; then what No ERC markers waive, when there is
    /// any, and DRC or ERC while it is turned off.
    fn chips(&mut self, ui: &mut Ui, c: &Counts) {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        for (i, label) in CHIPS.into_iter().enumerate() {
            let tip = if i < 3 { "Show or hide them" } else { "Hidden: click to show them again" };
            if (i < 3 || !self.on[i]) && chip(ui, label, Some(c.chips[i]), tip, self.on[i]) {
                self.turn(Show::Chip(i));
            }
        }
        if c.suppressed > 0 && chip(ui, "Suppressed", Some(c.suppressed), "Show the ERC violations that No ERC markers waive, greyed", self.show_suppressed) {
            self.turn(Show::Suppressed);
        }
    }

    /// The selection, the way to the place and the right-click menu of a row.
    fn row(&self, m: &Msg, r: &egui::Response, counts: &Counts, acts: &mut Acts) {
        let link = m.at.is_some() || m.sch.is_some();
        if link {
            r.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        if r.clicked() || r.secondary_clicked() {
            acts.select = Some(m.no);
        }
        let mut go = r.double_clicked();
        r.context_menu(|ui| {
            let item = |ui: &mut Ui, on: bool, text: &str, tip: &str| {
                let b = ui.add_enabled(on, egui::Button::new(text));
                let hit = if tip.is_empty() { b } else { b.on_hover_text(tip) }.clicked();
                if hit {
                    ui.close();
                }
                hit
            };
            go |= item(ui, link, "Show in Editor", "Go to it on the board or the sheet");
            if item(ui, true, "Copy", "") {
                let off = utc_offset();
                let mut line = [m.level(), &m.doc, &m.from(), &m.text, &clock(m.secs, off), &date(m.secs, off), &m.no.to_string()].join("\t");
                if !m.detail.is_empty() {
                    line += &format!("\t{}", m.detail);
                }
                ui.ctx().copy_text(line);
            }
            if let (Some(v), Some((board, _))) = (&m.violation, m.at) {
                ui.separator();
                if item(ui, true, "Waive...", "Accept this violation, with a reason") {
                    acts.waive_drc = Some((board, v.clone()));
                }
            }
            if let (Some((sheet, at)), Some((kind, place))) = (m.sch, &m.waive) {
                ui.separator();
                let specific = ("Place Specific No ERC for this violation", Some(kind), format!("Marks {place} only, for this kind of violation. Any other pin in the violation is still reported."));
                let generic = ("Place Generic No ERC for this violation", None, format!("Marks {place} only, for every kind of violation."));
                for (label, violation, hover) in [specific, generic] {
                    if item(ui, true, label, &hover) {
                        acts.waive = Some((sheet, at, violation.cloned()));
                    }
                }
            }
            ui.separator();
            ui.menu_button("Show", |ui| {
                for (i, text) in [(3, "DRC violations"), (4, "ERC violations")] {
                    if ui.checkbox(&mut self.on[i].clone(), text).clicked() {
                        acts.show = Some(Show::Chip(i));
                    }
                }
                if ui.checkbox(&mut self.show_suppressed.clone(), "Suppressed by No ERC").clicked() {
                    acts.show = Some(Show::Suppressed);
                }
            });
            ui.menu_button("Clear Class", |ui| {
                for (c, name) in CHIPS.iter().enumerate() {
                    if item(ui, counts.chips[c] > 0, &format!("{name} ({})", counts.chips[c]), "") {
                        acts.clear = Some(c);
                    }
                }
            });
            acts.clear_all |= item(ui, true, "Clear All", "");
        });
        if go {
            (acts.probe, acts.sheet) = (m.at, m.sch);
        }
        r.clone().on_hover_ui(|ui| {
            let off = utc_offset();
            ui.set_max_width(420.0);
            ui.label(&m.text);
            if !m.detail.is_empty() {
                ui.weak(&m.detail);
            }
            ui.weak([m.level(), &m.doc, &m.source, &format!("{} {}", date(m.secs, off), clock(m.secs, off))].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "));
            if link {
                ui.weak("Double-click to go to it");
            }
        });
    }
}

impl Shell {
    fn message_counts(&mut self) -> Counts {
        let items = &self.messages.items;
        *self.msg_lists.counts.get(self.messages.version(), || count(items))
    }

    fn messages_shown(&mut self) -> (Shown, Rc<Vec<usize>>) {
        let v = &self.msg_view;
        let key: Shown = (self.messages.version(), v.on, v.filter.clone(), v.sort, v.show_suppressed);
        let items = &self.messages.items;
        let order = self.msg_lists.order.get(key.clone(), || Rc::new(v.order(items))).clone();
        (key, order)
    }

    pub(super) fn messages_panel(&mut self, ui: &mut Ui) {
        let counts = self.message_counts();
        let height = ui.clip_rect().bottom() - ui.cursor().top();
        if counts.all == 0 {
            return self.no_messages(ui, height);
        }
        let table = ui.available_width() >= WIDE || self.dock_tab[2].as_deref() == Some("view.panel.messages");
        let foot = self.messages_bar(ui, &counts, table);
        let (key, order) = self.messages_shown();
        // The chosen message in full, when a row cannot say all of it.
        let chosen = self.msg_view.sel.and_then(|no| self.messages.items.iter().find(|m| m.no == no)).filter(|m| !m.detail.is_empty() && m.kind != Kind::Drc).cloned();
        let left = ui.clip_rect().bottom() - ui.cursor().top() - 4.0 - if foot { CONTROL + 13.0 } else { 0.0 } - if chosen.is_some() { STRIP } else { 0.0 };
        let left = left.max(60.0);
        let reveal = self.msg_view.reveal.take().and_then(|no| order.iter().position(|&i| self.messages.items[i].no == no));
        let mut acts = Acts::default();
        if order.is_empty() {
            let text = if !self.msg_view.filter.trim().is_empty() {
                "No message matches the search."
            } else if counts.chips[0] + counts.chips[1] == 0 {
                "No errors or warnings. Turn on Info to see what was checked."
            } else {
                "Nothing to show with these chips off."
            };
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), left), Sense::hover());
            dim(&mut ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(6.0))), text);
        } else if table {
            self.message_table(ui, &order, &counts, left, reveal, &mut acts);
        } else {
            self.message_list(ui, key, &order, &counts, left, reveal, &mut acts);
        }
        if let Some(m) = &chosen {
            egui::ScrollArea::vertical().id_salt("messages_detail").max_height(STRIP - 4.0).show(ui, |ui| {
                dim(ui, &m.text);
                dim(ui, &m.detail);
            });
        }
        if foot {
            super::panel_parts::rule(ui);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL), Sense::hover());
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(4.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
            if prop_rows::link(ui, "Check again") {
                self.check_project();
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| dim(ui, &counts.checked.map_or_else(|| "Not checked yet".into(), checked_at)));
        }
        self.message_acts(acts);
        self.waive_prompt(ui.ctx());
    }

    /// The chips, the search and Clear; in a table when it was checked too. True when that is left
    /// for a line under the list.
    fn messages_bar(&mut self, ui: &mut Ui, counts: &Counts, table: bool) -> bool {
        let (mut again, mut clear) = (false, false);
        let when = counts.checked.map(checked_at);
        if table {
            ui.horizontal(|ui| {
                self.msg_view.chips(ui, counts);
                let room = ui.available_width() - 150.0;
                let said = when.filter(|_| room > 280.0);
                let search = (room - if said.is_some() { 180.0 } else { 0.0 }).clamp(60.0, 210.0);
                prop_rows::entry(ui, vec2(search, CONTROL), &mut self.msg_view.filter, "Search messages", false);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    clear = button(ui, "Clear", "Take every message out of the list").clicked();
                    again = button(ui, "Check again", "Validate the project and check every board").clicked();
                    if let Some(said) = said {
                        ui.label(egui::RichText::new(said).size(NOTE).color(Tokens::get().form_dim));
                    }
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| self.msg_view.chips(ui, counts));
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let room = (ui.available_width() - 60.0).max(60.0);
                prop_rows::entry(ui, vec2(room, CONTROL), &mut self.msg_view.filter, "Search messages", false);
                clear = button(ui, "Clear", "Take every message out of the list").clicked();
            });
        }
        ui.add_space(4.0);
        if clear {
            self.messages.clear(Dest::Messages);
            self.msg_view.sel = None;
        }
        if again {
            self.check_project();
        }
        !table
    }

    /// What the panel is for, and the two checks that fill it.
    fn no_messages(&mut self, ui: &mut Ui, height: f32) {
        ui.add_space(((height - 150.0) / 2.0 - 20.0).max(0.0));
        let (mut erc, mut drc) = (false, false);
        empty(ui, "No messages", "Problems found by Validate Project and Design Rule Check are listed here. Double-click one to go to it.", |ui| {
            let names = ["Validate Project", "Design Rule Check"];
            let wide: f32 = names.iter().map(|n| ui.painter().layout_no_wrap((*n).into(), FontId::proportional(TEXT), Color32::WHITE).size().x + 20.0).sum::<f32>() + 8.0;
            let mut both = |ui: &mut Ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                erc = button(ui, names[0], "Check the schematic with the electrical rules").clicked();
                drc = button(ui, names[1], "Check every board against its design rules").clicked();
            };
            if wide <= ui.available_width() {
                ui.allocate_ui_with_layout(vec2(wide, CONTROL), egui::Layout::left_to_right(egui::Align::Center), both);
            } else {
                both(ui);
            }
        });
        if erc {
            self.erc_then(false, |_| {});
        }
        if drc {
            self.check_every_board();
        }
    }

    fn message_table(&mut self, ui: &mut Ui, order: &[usize], counts: &Counts, height: f32, reveal: Option<usize>, acts: &mut Acts) {
        let (view, items) = (&self.msg_view, &self.messages.items);
        // A small table keeps its columns in view: Document and Source give way to the message.
        let fits = (ui.available_width() / 900.0).clamp(0.55, 1.0);
        let cols: Vec<Col> = COLS.iter().zip(view.widths).enumerate().map(|(i, (title, w))| Col { title, width: if matches!(i, 1 | 2) { w * fits } else { w }, right: i > 3 }).collect();
        let off = utc_offset();
        let cell = |row: usize, col: usize| {
            let m = &items[order[row]];
            match col {
                0 => format!("       {}", m.level()),
                1 => m.doc.clone(),
                2 => m.from(),
                3 => m.text.clone(),
                4 => {
                    let time = clock(m.secs, off);
                    time.strip_prefix('0').unwrap_or(&time).into()
                }
                5 => date(m.secs, off),
                _ => m.no.to_string(),
            }
        };
        let ink = |row: usize, _| items[order[row]].suppressed.then(|| Tokens::get().form_dim);
        let mut row = |ui: &mut Ui, i: usize, r: &egui::Response| {
            let m = &items[order[i]];
            icon(ui.painter(), pos2(r.rect.left() + 12.0, r.rect.center().y), m.sev);
            view.row(m, r, counts, acts);
        };
        let table = Table { id: "messages", cols: &cols, rows: order.len(), tip: "", selected: |i: usize| view.sel == Some(items[order[i]].no), cell };
        let done = table.show_more(ui, height, None, More { ink: Some(&ink), row: Some(&mut row), sort: Some(view.sort), reveal });
        if let Some(i) = done.head {
            let sort = &mut self.msg_view.sort;
            *sort = (i, sort.0 != i || !sort.1);
        }
        if let Some((i, by)) = done.drag {
            let w = &mut self.msg_view.widths[i];
            *w = (*w + by).clamp(22.0, 400.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn message_list(&mut self, ui: &mut Ui, key: Shown, order: &[usize], counts: &Counts, height: f32, reveal: Option<usize>, acts: &mut Acts) {
        let (view, items) = (&self.msg_view, &self.messages.items);
        let wide = ui.available_width();
        // A little less than there is, so that egui never needs a line more than was counted.
        let room = (wide - LEFT - 12.0).max(40.0);
        let tops = self.msg_lists.tops.get((key, wide as u32), || {
            let (mut measure, mut top) = (Measure { ui, wide: HashMap::new() }, 0.0);
            Rc::new(std::iter::once(0.0).chain(order.iter().map(|&i| {
                top += 2.0 * PAD + LINE * (measure.lines(&items[i].text, room - 2.0).min(most(&items[i])) + 1) as f32;
                top
            })).collect())
        }).clone();
        let t = Tokens::get();
        let mut area = egui::ScrollArea::vertical().id_salt("messages").max_height(height).auto_shrink([false, false]);
        if let Some(row) = reveal {
            area = area.vertical_scroll_offset(tops[row]);
        }
        // The whole height is allocated for the scroll bar; only the rows in view are drawn.
        area.show_viewport(ui, |ui, seen| {
            ui.set_height(tops[order.len()]);
            let from = ui.max_rect().min;
            for row in in_view(&tops, seen.min.y, seen.max.y) {
                let m = &items[order[row]];
                let r = Rect::from_min_size(from + vec2(0.0, tops[row]), vec2(ui.available_width(), tops[row + 1] - tops[row]));
                let resp = ui.interact(r, egui::Id::unique(("message", m.no)), Sense::click());
                let on = view.sel == Some(m.no);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, on, &m.text));
                if on || resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(r, t.radius_sm, if on { t.accent_soft } else { t.hover });
                }
                icon(ui.painter(), pos2(r.left() + 16.0, r.top() + PAD + LINE / 2.0), m.sev);
                let ink = if m.suppressed { t.form_dim } else if m.kind == Kind::Transfer && m.sev == super::msgs::Sev::Error { t.error } else { t.form_ink };
                let mut job = LayoutJob::simple(m.text.clone(), FontId::proportional(TEXT), ink, room);
                let lines = ((r.height() - 2.0 * PAD) / LINE).round() as usize - 1;
                (job.wrap.max_rows, job.sections[0].format.line_height) = (lines.max(1), Some(LINE));
                ui.painter().galley(r.min + vec2(LEFT, PAD), ui.painter().layout_job(job), ink);
                let under = Rect::from_min_max(pos2(r.left() + LEFT, r.bottom() - PAD - LINE), pos2(r.right() - 6.0, r.bottom() - PAD));
                let says = [m.from(), m.doc.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
                super::panel_rows::line_text(ui, under, egui::Align::Min, &says, FontId::proportional(NOTE), if on { t.form_ink } else { t.form_dim });
                view.row(m, &resp, counts, acts);
            }
        });
    }

    fn message_acts(&mut self, acts: Acts) {
        if let Some(no) = acts.select {
            self.msg_view.sel = Some(no);
        }
        if let Some(show) = acts.show {
            self.msg_view.turn(show);
        }
        if acts.clear_all {
            self.messages.clear(Dest::Messages);
            self.msg_view.sel = None;
        }
        if let Some(c) = acts.clear {
            self.messages.clear_chip(c);
        }
        if let Some((board, at)) = acts.probe {
            self.go_to(board, at);
        }
        if let Some((sheet, at, violation)) = acts.waive {
            self.place_no_erc(sheet, at, violation.as_deref());
        }
        if let Some((board, raw)) = acts.waive_drc {
            self.waive_ask(board, raw);
        }
        if let Some((sheet, at)) = acts.sheet {
            self.go_to_sheet(sheet, at);
        }
    }
}

#[cfg(test)]
#[path = "msgs_panel/tests.rs"]
mod tests;
