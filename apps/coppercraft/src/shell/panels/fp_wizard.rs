//! The Footprint Wizard: pick the picture that looks like the part, then type the datasheet's
//! numbers beside a drawing with the datasheet's letters and watch the footprint. It is a face on
//! `part.footprint.generate` (IPC-7351B); the footprint it makes is never marked verified.

mod drawing;
mod fields;

use super::super::dialog::{Part, Popup, Size, button, main_button};
use super::super::prop_rows::{chevron, text_box};
use super::super::view3d::{Inset, Source};
use super::super::Shell;
use super::SupplierJob;
use super::library::footprint_extent;
use super::partedit::{footprint_source, one_part_board};
use crate::view;
use coppercraft_model::pcb;
use coppercraft_parts::ipc::Density;
use coppercraft_parts::pkgname::Guess;
use drawing::mix;
use egui::{Align, Align2, Color32, FontId, Id, Label, Layout, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use fields::{Ask, Card, Form, Made};
use serde_json::Value;
use solidcraft_theme::Tokens;

/// How many catalogue hits a part number look up reads.
const LOOK_LIMIT: usize = 10;
/// The board the 3D view builds for a footprint.
type ToSource<'a> = dyn Fn(&pcb::Footprint) -> Option<Source> + 'a;
const CARD: Vec2 = vec2(170.0, 140.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Package,
    Numbers,
}

pub(in crate::shell) struct Wizard {
    step: Step,
    card: Option<&'static Card>,
    search: String,
    look: Option<(String, SupplierJob)>,
    /// What the look up said, or what it found.
    note: Option<String>,
    form: Option<Form>,
    /// The number lit on the drawing.
    focus: Option<&'static str>,
    /// Its box takes the keyboard on the next frame: the drawing was clicked.
    grab: bool,
    /// The folded section is open.
    more: bool,
    /// The footprint shows in 3D.
    solid: Option<Inset>,
}

impl Wizard {
    /// The first step: what the part looks like.
    pub fn pick() -> Wizard {
        Wizard { step: Step::Package, card: None, search: String::new(), look: None, note: None, form: None, focus: None, grab: false, more: false, solid: None }
    }

    /// The numbers of a generator kind (`part.wizard:qfn`).
    pub fn new(kind: &str) -> Wizard {
        let mut w = Wizard::pick();
        w.open(Form::new(kind));
        w
    }

    fn open(&mut self, form: Option<Form>) {
        let Some(form) = form else { return };
        self.card = fields::card_of(form.kind);
        self.focus = form.cells.first().map(|c| c.key);
        self.form = Some(form);
        self.step = Step::Numbers;
    }

    /// Go on with the chosen card. Numbers already typed for it stay, unless a package name was typed.
    fn next(&mut self) {
        let Some(card) = self.card else { return };
        let named = fields::read_name(&self.search).filter(|g| card.kinds.contains(&g.kind));
        match (named, &self.form) {
            (Some(g), _) => self.open(Form::from_guess(&g)),
            (None, Some(f)) if card.kinds.contains(&f.kind) => self.step = Step::Numbers,
            _ => self.open(Form::new(card.kinds[0])),
        }
        // A name typed once must not reset the numbers when the user comes back.
        self.search.clear();
    }

    /// `part.wizard.set:pins=32`, `density=A`, `lead_w=0.2, 0.3`.
    pub fn set(&mut self, key: &str, text: &str) {
        if let Some(f) = &mut self.form {
            f.set(key, text);
        }
    }

    /// What `part.footprint.generate` takes, once every number is right.
    pub fn params(&self) -> Option<Value> {
        self.form.as_ref()?.params()
    }

    /// The catalogue's answer for a part number: its package opens the numbers.
    fn found(&mut self, asked: &str, answer: Result<Value, String>) {
        let hits = match answer {
            Ok(v) => v["results"].as_array().cloned().unwrap_or_default(),
            Err(e) => return self.note = Some(format!("The look up failed: {e}")),
        };
        let text = |h: &Value, k: &str| h[k].as_str().unwrap_or_default().trim().to_string();
        let Some(hit) = hits.iter().find(|h| text(h, "mpn").eq_ignore_ascii_case(asked)) else {
            let close: Vec<String> = hits.iter().take(4).map(|h| text(h, "mpn")).collect();
            return self.note = Some(if close.is_empty() { format!("No part {asked} in the catalogue. Pick the picture that looks like it.") } else { format!("No part {asked} in the catalogue. Close ones: {}", close.join(", ")) });
        };
        let package = text(hit, "package");
        let guess: Option<Guess> = fields::read_name(&package);
        self.note = Some(match &guess {
            Some(_) => format!("{} by {} comes in {package}. Check the numbers against its datasheet.", text(hit, "mpn"), text(hit, "manufacturer")),
            None if package.is_empty() => format!("The catalogue has {asked} but not its package. Pick the picture that looks like it."),
            None => format!("{asked} comes in {package}. Pick the picture that looks like it."),
        });
        if let Some(g) = guess {
            self.open(Form::from_guess(&g));
        }
    }
}

/// What the user asked for this frame.
#[derive(Default)]
struct Asked {
    close: bool,
    next: bool,
    back: bool,
    create: bool,
    look: bool,
}

impl Shell {
    /// The Footprint Wizard's window, while it is open.
    pub(super) fn fp_wizard(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.pn.pe.wizard.take() else { return };
        if let Some((_, job)) = &mut w.look
            && let Some(done) = job.poll_done()
            && let Some((asked, _)) = w.look.take()
        {
            let answer = self.supplier_found(done, &asked, LOOK_LIMIT);
            w.found(&asked, answer);
        }
        let mut asked = Asked::default();
        match w.step {
            Step::Package => package_step(ctx, &mut w, &mut asked),
            Step::Numbers => numbers_step(ctx, &mut w, &mut asked, &|fp| {
                let (part, _) = self.pe_active()?;
                Some(footprint_source(&self.session, &coppercraft_parts::Part { footprint: fp.clone(), ..part }))
            }),
        }
        if asked.next {
            w.next();
        }
        if asked.back {
            (w.step, w.note) = (Step::Package, None);
        }
        if asked.look {
            let q = w.search.trim().to_string();
            w.note = None;
            w.look = Some((q.clone(), self.supplier_fetch(ctx, &format!("Looking up {q}"), &q, LOOK_LIMIT)));
        }
        if !asked.close {
            self.pn.pe.wizard = Some(w);
        }
        if asked.create {
            self.pe_command("part.wizard.generate");
        }
    }
}

fn dim(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).size(size).color(Tokens::get().text_dim)
}

/// The title of a column of the second step, all three on one line. Returns its place.
fn column_head(ui: &mut Ui, width: f32, text: &str) -> Rect {
    let (head, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    heading(&mut ui.new_child(UiBuilder::new().max_rect(head).layout(Layout::left_to_right(Align::Center))), text);
    head
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).size(14.0).strong().color(mix(Tokens::get().text_dim, Tokens::get().text, 0.25))).selectable(false));
}

fn package_step(ctx: &egui::Context, w: &mut Wizard, asked: &mut Asked) {
    let shown = Popup { id: "footprint_wizard_package", title: "What does the part look like?", subtitle: "", size: Size::Wide(730) }.show(ctx, |ui, part| match part {
        Part::Body => {
            ui.spacing_mut().item_spacing = vec2(12.0, 0.0);
            search_row(ui, w, asked);
            ui.add_space(20.0);
            // The first two groups are short: they share a row.
            let (top, below) = fields::GROUPS.split_at(2);
            ui.horizontal_top(|ui| {
                for (i, group) in top.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(28.0);
                    }
                    ui.vertical(|ui| group_of_cards(ui, group, w, asked));
                }
            });
            for group in below {
                ui.add_space(20.0);
                group_of_cards(ui, group, w, asked);
            }
        }
        Part::Buttons => {
            asked.next |= main_button(ui, "Next", w.card.is_some()).clicked();
            asked.close |= button(ui, "Cancel").clicked();
        }
        Part::Status => drop(ui.label("The package name is on the last pages of the datasheet, above the drawing with all the dimensions.")),
    });
    asked.close |= shown.close;
    asked.next |= shown.enter && w.card.is_some();
}

fn search_row(ui: &mut Ui, w: &mut Wizard, asked: &mut Asked) {
    let t = Tokens::get();
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let busy = w.look.is_some();
            let look = ui.add_enabled_ui(!busy, |ui| button(ui, if busy { "Looking it up..." } else { "Look up a part number" })).inner;
            let search = ui.add_sized(vec2(ui.available_width(), 34.0), text_box(ui, &mut w.search, "Search, or type the name on your datasheet, such as VQFN-16", false, false).id(Id::unique("fpw_search")));
            if search.changed() {
                w.note = None;
                w.card = if w.search.trim().is_empty() { None } else { fields::cards().find(|c| fields::matches(c, &w.search)) };
            }
            if look.on_hover_text("Find the part in the JLC/LCSC catalogue and start from its package").clicked() {
                if w.search.trim().is_empty() {
                    w.note = Some("Type the part number in the search box first, such as TPS62130RGTR.".into());
                    search.request_focus();
                } else {
                    asked.look = true;
                }
            }
        });
    });
    let none = !w.search.trim().is_empty() && w.card.is_none() && w.look.is_none();
    if let Some(note) = w.note.clone().or_else(|| none.then(|| "No package by that name. Pick the picture that looks like your part, or look it up as a part number.".into())) {
        ui.add_space(8.0);
        ui.label(RichText::new(note).size(13.0).color(t.text));
    }
}

fn group_of_cards(ui: &mut Ui, (title, cards): &(&str, &'static [Card]), w: &mut Wizard, asked: &mut Asked) {
    heading(ui, title);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        for card in *cards {
            let on = w.card.is_some_and(|c| c.name == card.name);
            let r = package_card(ui, card, on, fields::matches(card, &w.search));
            if r.clicked() {
                w.card = Some(card);
                // The picture wins over what was typed.
                if !fields::matches(card, &w.search) {
                    w.search.clear();
                }
            }
            asked.next |= r.double_clicked();
        }
    });
}

fn package_card(ui: &mut Ui, card: &Card, on: bool, found: bool) -> Response {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(CARD, Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, card.name));
    let mut p = ui.painter_at(rect.expand(1.0));
    if !found && !on {
        p.multiply_opacity(0.35);
    }
    let edge = if on || r.has_focus() { t.accent } else if r.hovered() { t.text_dim } else { t.dialog_rule };
    p.rect(rect, 10.0, if on { t.accent_soft } else { t.control_fill }, Stroke::new(1.0, edge), StrokeKind::Inside);
    drawing::thumb(&p, pos2(rect.center().x, rect.top() + 48.0), card.kinds[0]);
    p.text(pos2(rect.center().x, rect.top() + 101.0), Align2::CENTER_CENTER, card.name, FontId::proportional(15.0), t.text);
    p.text(pos2(rect.center().x, rect.top() + 120.0), Align2::CENTER_CENTER, card.sub, FontId::proportional(12.5), if on { t.text } else { t.text_dim });
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn numbers_step(ctx: &egui::Context, w: &mut Wizard, asked: &mut Asked, source: &ToSource) {
    let Some(form) = &mut w.form else { return };
    let made = form.make();
    let title = format!("{} footprint", w.card.map_or("", |c| c.name));
    let mut create = false;
    let shown = Popup { id: "footprint_wizard_numbers", title: &title, subtitle: w.note.as_deref().unwrap_or(""), size: Size::Wide(650) }.show(ctx, |ui, part| match part {
        Part::Body => {
            let body = ui.available_rect_before_wrap();
            let t = Tokens::get();
            let rule = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(body.expand(16.0));
            let (left, right) = (body.left() + drawing::SIZE.x + 16.0, body.right() - 298.0);
            for x in [left, right - 24.0] {
                rule.vline(x, body.y_range().expand(16.0), Stroke::new(1.0, t.dialog_rule));
            }
            let column = |ui: &mut Ui, from: f32, to: f32| ui.new_child(UiBuilder::new().max_rect(Rect::from_x_y_ranges(from..=to, body.y_range())).layout(Layout::top_down(Align::Min)));
            let mut ui1 = column(ui, body.left(), left - 16.0);
            let width = ui1.available_width();
            column_head(&mut ui1, width, "Your datasheet's package drawing");
            if let Some(key) = drawing::show(&mut ui1, form, w.focus) {
                (w.focus, w.grab) = (Some(key), true);
            }
            ui1.add_space(6.0);
            ui1.label(dim("Click a number and its place on the drawing lights up. Your datasheet may use other letters.", 13.0));
            numbers(&mut column(ui, left + 24.0, right - 24.0 - 14.0), form, &made, &mut w.focus, &mut w.grab, &mut w.more);
            result(&mut column(ui, right, body.right()), form, &made, w.more, &mut w.solid, source);
            ui.advance_cursor_after_rect(body);
        }
        Part::Buttons => {
            create |= main_button(ui, "Create footprint", made.footprint.is_some()).clicked();
            asked.close |= button(ui, "Cancel").clicked();
        }
        Part::Status => {
            let quiet = ui.visuals_mut().override_text_color.take();
            asked.back |= button(ui, "Change package").clicked();
            ui.visuals_mut().override_text_color = quiet;
            let drawn = made.footprint.as_ref().is_some_and(|m| !m.1["standard"].as_str().unwrap_or_default().starts_with("IPC"));
            ui.label(if drawn { "The maker's recommended pads, as drawn. Check the result against your datasheet before you order." } else { "IPC-7351B sizes. Check the result against your datasheet before you order." });
        }
    });
    asked.close |= shown.close;
    asked.create = (create || shown.enter) && made.footprint.is_some();
}

/// The middle column: a row of boxes per number, with what is wrong under it.
fn numbers(ui: &mut Ui, form: &mut Form, made: &Made, focus: &mut Option<&'static str>, grab: &mut bool, more: &mut bool) {
    let wide = if form.kind == "usbc" { 100.0 } else { 122.0 };
    ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
    let head = column_head(ui, ui.available_width() - 14.0, "Dimensions, mm");
    if form.cells.iter().any(|c| c.row.ask == Ask::Range) {
        for (x, text) in [(0.75, "Min"), (0.25, "Max")] {
            ui.painter().text(pos2(head.right() - wide * x, head.center().y), Align2::CENTER_CENTER, text, FontId::proportional(13.0), Tokens::get().text_dim);
        }
    }
    ui.add_space(8.0);
    egui::ScrollArea::vertical().id_salt("fpw_numbers").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(head.width());
        // TSSOP and MSOP share a card.
        if let Some(card) = fields::card_of(form.kind).filter(|c| c.kinds.len() > 1) {
            let mut kind = form.kind;
            let names: Vec<(&'static str, String)> = card.kinds.iter().map(|k| (*k, k.to_uppercase())).collect();
            let choices: Vec<(&'static str, &str)> = names.iter().map(|(k, n)| (*k, n.as_str())).collect();
            if super::super::dialog::either_or(ui, &mut kind, &choices)
                && let Some(new) = Form::new(kind)
            {
                *form = Form { density: form.density, ..new };
                return;
            }
            ui.add_space(12.0);
        }
        let mut rows = Rows { form, made, focus, grab, wide, changed: false };
        for i in 0..rows.form.cells.len() {
            if !rows.form.cells[i].row.folded {
                rows.row(ui, i);
            }
        }
        let folded: Vec<usize> = (0..rows.form.cells.len()).filter(|&i| rows.form.cells[i].row.folded).collect();
        if !folded.is_empty() {
            let wrong = folded.iter().any(|&i| made.wrong.get(i).is_some_and(Option::is_some));
            if fold(ui, if folded.len() > 1 { "Solder paste and pad name" } else { "Footprint name" }, *more || wrong) {
                *more = !*more;
            }
            if *more || wrong {
                ui.add_space(10.0);
                for i in folded {
                    rows.row(ui, i);
                }
            } else {
                ui.add_space(10.0);
            }
        }
        if rows.changed {
            rows.form.refill();
        }
        if let Some(source) = form.source(made.footprint.as_ref().map(|m| &m.1)) {
            ui.label(dim(source, 13.0));
        }
    });
}

/// A section title that opens and closes. True when it was clicked.
fn fold(ui: &mut Ui, text: &str, open: bool) -> bool {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let c = if r.hovered() { t.text } else { mix(t.text_dim, t.text, 0.4) };
    let at = pos2(rect.left() + 7.0, rect.center().y);
    chevron(ui, at, open, c);
    ui.painter().text(pos2(rect.left() + 20.0, rect.center().y), Align2::LEFT_CENTER, text, FontId::proportional(14.0), c);
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

struct Rows<'a> {
    form: &'a mut Form,
    made: &'a Made,
    focus: &'a mut Option<&'static str>,
    grab: &'a mut bool,
    /// The width of a row's boxes.
    wide: f32,
    changed: bool,
}

impl Rows<'_> {
    fn row(&mut self, ui: &mut Ui, i: usize) {
        if !self.form.shown(&self.form.cells[i]) {
            return;
        }
        let t = Tokens::get();
        let wrong = self.made.wrong.get(i).and_then(Option::as_deref);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let c = &self.form.cells[i];
        let (key, row, name) = (c.key, c.row, c.name());
        let on = *self.focus == Some(key);
        let mut left = rect.left();
        if !row.letter.is_empty() {
            let badge = Rect::from_center_size(pos2(left + 17.0, rect.center().y), vec2(34.0, 24.0));
            let r = ui.interact(badge, Id::unique(("fpw_badge", row.letter)), Sense::click());
            ui.painter().rect_filled(badge, 5.0, if on { t.accent } else { mix(t.dialog_bg, t.text_dim, 0.16) });
            let size = if row.letter.len() > 3 { 11.0 } else { 13.0 };
            ui.painter().text(badge.center(), Align2::CENTER_CENTER, row.letter, FontId::proportional(size), if on { t.on_accent } else { t.text });
            if r.clicked() {
                (*self.focus, *self.grab) = (Some(key), true);
            }
            left += 44.0;
        }
        let boxes = Rect::from_min_max(pos2(rect.right() - self.wide, rect.top()), rect.max);
        let label = Rect::from_min_max(pos2(left, rect.top()), pos2(boxes.left() - 4.0, rect.bottom()));
        if row.ways.is_empty() {
            ui.painter().with_clip_rect(label).text(label.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(14.0), t.text);
        } else {
            self.ways(ui, i, label);
        }
        let halves = if row.ask == Ask::Range { vec![boxes.with_max_x(boxes.center().x - 3.0), boxes.with_min_x(boxes.center().x + 3.0)] } else { vec![boxes] };
        for (n, at) in halves.into_iter().enumerate() {
            let id = Id::unique(("fpw_box", key, n));
            let focused = ui.memory(|m| m.has_focus(id));
            let hint = self.hint(key);
            let c = &mut self.form.cells[i];
            let edit = text_box(ui, if n == 0 { &mut c.min } else { &mut c.max }, &hint, focused, wrong.is_some()).id(id);
            let r = ui.put(at, edit.min_size(at.size()).desired_width(at.width() - 20.0));
            let unit = match row.ask {
                Ask::One => "mm",
                Ask::Percent => "%",
                _ => "",
            };
            ui.painter().text(at.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, unit, FontId::proportional(13.0), t.text_dim);
            if r.changed() {
                c.touched = true;
                self.changed = true;
            }
            if r.has_focus() {
                *self.focus = Some(key);
            }
            if n == 0 && on && *self.grab {
                r.request_focus();
                r.scroll_to_me(None);
                *self.grab = false;
            }
            if matches!(key, "ep_w" | "ep_h") {
                r.on_hover_text("Leave both exposed pad boxes empty if there is none. For a range, type both numbers, such as 1.6, 1.8: the middle is used.");
            }
        }
        if let Some(why) = wrong {
            ui.add_space(4.0);
            ui.label(RichText::new(why).size(13.0).color(t.error));
        }
        ui.add_space(12.0);
    }

    /// What an empty text box stands for.
    fn hint(&self, key: &str) -> String {
        match key {
            "ep_name" => self.form.cell("pins").and_then(|c| c.min.trim().parse::<u32>().ok()).map(|n| (n + 1).to_string()).unwrap_or_default(),
            "name" => self.made.footprint.as_ref().map(|m| m.0.name.clone()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// The name of a distance that land drawings give in different ways, as a choice.
    fn ways(&mut self, ui: &mut Ui, i: usize, label: Rect) {
        let c = &self.form.cells[i];
        let (key, row, name) = (c.key, c.row, c.name());
        let mut pick = None;
        let mut ui = ui.new_child(UiBuilder::new().max_rect(label).layout(Layout::left_to_right(Align::Center)));
        egui::ComboBox::from_id_salt(("fpw_way", row.letter)).width(label.width()).selected_text(name).show_ui(&mut ui, |ui| {
            for (k, name) in row.ways {
                if ui.selectable_label(*k == key, *name).clicked() {
                    pick = Some(*k);
                }
            }
        });
        if let Some(k) = pick {
            self.form.measure(i, k);
            *self.focus = Some(k);
            self.changed = true;
        }
    }
}

/// The right column: the footprint as it will be, and the pad size.
fn result(ui: &mut Ui, form: &mut Form, made: &Made, paste: bool, solid: &mut Option<Inset>, source: &ToSource) {
    let t = Tokens::get();
    ui.spacing_mut().item_spacing.y = 0.0;
    let head = column_head(ui, ui.available_width(), "Footprint");
    view_switch(ui, head, solid);
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 276.0), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, view::palette().picture_ground(Color32::from_rgb(0x11, 0x13, 0x18)));
    ui.add_space(10.0);
    match &made.footprint {
        Some((fp, _)) => {
            match solid {
                Some(view) => view.show(ui, rect, fp, || source(fp)),
                None => preview(&ui.painter_at(rect), rect, fp, paste),
            }
            ui.label(RichText::new(form.title()).size(15.0).strong()).on_hover_text(&fp.name);
            ui.add_space(3.0);
            let exposed = made.footprint.as_ref().and_then(|m| m.1["dims"]["ep_name"].as_str());
            ui.label(dim(fields::pads_in_words(fp, exposed), 13.0));
        }
        None => {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "The footprint shows here\nwhen the numbers are right.", FontId::proportional(13.0), view::on_board(Color32::from_gray(0xA8)));
            if let Some(why) = &made.general {
                ui.label(RichText::new(why).size(13.0).color(t.error));
            }
        }
    }
    ui.add_space(14.0);
    heading(ui, "Pad size");
    ui.add_space(8.0);
    // Pads copied from the maker's own land drawing have no larger or smaller version.
    if matches!(form.kind, "usbc" | "osccc" | "sodfl") {
        ui.label(dim("As the maker's drawing gives them.", 13.0));
        return;
    }
    if form.kind == "header" || form.kind == "bga" {
        ui.label(dim("Set by the numbers. This changes the clear space around the part.", 13.0));
        ui.add_space(8.0);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let each = (ui.available_width() - 12.0) / 3.0;
        for (density, name, sub) in SIZES {
            let on = form.density == density;
            let (r, response) = ui.allocate_exact_size(vec2(each, 52.0), Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
            let edge = if on || response.has_focus() { t.accent } else if response.hovered() { t.text_dim } else { t.dialog_rule };
            ui.painter().rect(r, 6.0, if on { t.accent_soft } else { Color32::TRANSPARENT }, Stroke::new(1.0, edge), StrokeKind::Inside);
            ui.painter().text(r.left_top() + vec2(10.0, 18.0), Align2::LEFT_CENTER, name, FontId::proportional(14.0), t.text);
            ui.painter().text(r.left_top() + vec2(10.0, 36.0), Align2::LEFT_CENTER, sub, FontId::proportional(12.0), if on { t.text } else { t.text_dim });
            if response.on_hover_text(format!("IPC-7351B density {}", density.letter())).clicked() {
                form.density = density;
            }
        }
    });
}

/// Pad sizes in place of the IPC density letters.
const SIZES: [(Density, &str, &str); 3] = [(Density::Most, "Larger", "Hand solder"), (Density::Nominal, "Normal", "Reflow"), (Density::Least, "Smaller", "Tight boards")];

/// 2D or 3D, at the right of the column's head.
fn view_switch(ui: &mut Ui, head: Rect, solid: &mut Option<Inset>) {
    let t = Tokens::get();
    let all = Rect::from_min_max(pos2(head.right() - 92.0, head.top()), head.max);
    ui.painter().rect(all, 6.0, t.control_fill, Stroke::new(1.0, t.control_border), StrokeKind::Inside);
    let inner = all.shrink(3.0);
    let (flat, deep) = inner.split_left_right_at_fraction(0.5);
    for (r, name, is_3d) in [(flat, "2D", false), (deep, "3D", true)] {
        let on = solid.is_some() == is_3d;
        let response = ui.interact(r, ui.scope_id().with(name), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
        let edge = if response.has_focus() { Stroke::new(1.0, t.accent) } else { Stroke::NONE };
        ui.painter().rect(r, 4.0, if on { t.accent_soft } else { Color32::TRANSPARENT }, edge, StrokeKind::Inside);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, name, FontId::proportional(14.0), if on || response.hovered() { t.text } else { t.text_dim });
        if response.clicked() && !on {
            *solid = is_3d.then(Inset::default);
        }
    }
}

/// The footprint's `layers` as the board shows them, fitted to `room`. Where a point of it is, and what the drawing covers.
pub(in crate::shell) fn draw_land(p: &egui::Painter, room: Rect, fp: &pcb::Footprint, layers: &[pcb::Layer]) -> (view::Xf, Rect) {
    // The Components panel keeps 0.5 mm clear around a part; here the frame is the margin.
    let ext = footprint_extent(fp).inflate(-450_000);
    let mil = |c: i64| c as f32 / view::NM_PER_MIL;
    let zoom = (room.width() / mil(ext.width()).max(1.0)).min(room.height() / mil(ext.height()).max(1.0));
    let xf = view::Xf { screen: room.center(), centre: pos2(mil(ext.centre().x), mil(ext.centre().y)), zoom };
    let b = one_part_board(String::new(), fp.clone(), vec![]);
    let looks: Vec<view::LayerLook> = layers.iter().map(|l| view::LayerLook::new(*l, view::layer_color(*l, 2), true)).collect();
    view::board(p, &xf, &b, &looks, pcb::Layer::Copper(0), None);
    (xf, Rect::from_two_pos(xf.p(ext.min), xf.p(ext.max)))
}

/// The footprint fitted to `rect`, with the paste windows of an exposed pad outlined while their
/// numbers are open.
fn preview(p: &egui::Painter, rect: Rect, fp: &pcb::Footprint, paste: bool) {
    let (xf, _) = draw_land(p, rect.shrink(12.0), fp, &[pcb::Layer::Copper(0), pcb::Layer::MultiLayer, pcb::Layer::TopOverlay, pcb::Layer::COURTYARD, pcb::Layer::BOARD_EDGE]);
    if paste {
        for i in &fp.items {
            if let pcb::Kind::Fill { layer: pcb::Layer::TopPaste, a, b, .. } = &i.kind {
                p.rect_stroke(Rect::from_two_pos(xf.p(*a), xf.p(*b)), 0.0, Stroke::new(1.0, view::on_board(Color32::from_gray(0xE0))), StrokeKind::Inside);
            }
        }
    }
}

#[cfg(test)]
mod tests;
