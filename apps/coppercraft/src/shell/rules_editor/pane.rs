//! The right of the editor: one rule (its name, where it applies, its constraints), or the list of
//! a kind's rules in the order they win.

use super::kinds::{self, F};
use super::{RulesEditor, Sel, read_len, scope, set_value, show_len, tree::right};
use crate::shell::prop_rows::{self, text_box};
use coppercraft_model::layer_name::{shown_in_scope, stored_in};
use coppercraft_model::pcb::{Board, Rule, RuleKind};
use coppercraft_model::rules::rule::{fmt_bool, parse_bool};
use coppercraft_model::rules::{format_length, parse_length};
use egui::{Align, Align2, Color32, CursorIcon, FontId, Id, Layout, Rect, Response, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit::type_face;

/// The objects of Altium's clearance table.
const OBJECTS: [&str; 7] = ["Track", "SMD Pad", "TH Pad", "Via", "Copper", "Text", "Hole"];
/// A constraint's control, and its picture.
const CONTROL: f32 = 310.0;
const PICTURE: egui::Vec2 = vec2(302.0, 150.0);

/// A line across the pane, with room around it.
fn line(ui: &mut Ui) {
    ui.add_space(6.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, Tokens::get().dialog_rule));
    ui.add_space(6.0);
}

/// A box `width` wide with its unit at the right, whose text the caller keeps.
fn edit(ui: &mut Ui, id: &str, width: f32, text: &mut String, unit: &str, wrong: bool) -> Response {
    let id = Id::unique(("rules_ed", id));
    let size = vec2(width, 34.0);
    let focused = ui.memory(|m| m.has_focus(id));
    let r = ui.add_sized(size, text_box(ui, text, "", focused, wrong).id(id).min_size(size).desired_width(width - 20.0));
    ui.painter().text(pos2(r.rect.right() - 10.0, r.rect.center().y), Align2::RIGHT_CENTER, unit, FontId::proportional(13.0), Tokens::get().text_dim);
    r
}

/// The heading over a connect rule's values for objects with `prefix`.
fn apart_heading(prefix: &str) -> &str {
    match prefix {
        "THPAD." => "Through-Hole Pads",
        "SMDPAD." => "SMD Pads",
        "PAD." => "Pads",
        "VIA." => "Vias",
        _ => prefix,
    }
}

/// The value of `key` under `prefix`, or the common value when the rule has none there.
fn value<'a>(r: &'a Rule, prefix: &str, key: &str) -> Option<&'a str> {
    r.get(&format!("{prefix}{key}")).or_else(|| r.get(key))
}

/// A label `width` wide in front of a control.
fn label(ui: &mut Ui, width: f32, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
    prop_rows::write_font(ui, r, r.left(), text, FontId::proportional(14.0), Tokens::get().text_dim, width);
}

fn label_width(ui: &Ui, texts: impl Iterator<Item = String>) -> f32 {
    texts.map(|s| ui.painter().layout_no_wrap(s, FontId::proportional(14.0), Color32::WHITE).size().x).fold(148.0, f32::max).min(ui.available_width() / 2.0)
}

/// Two bars and the gap between them, as Altium draws a clearance.
fn gap_picture(ui: &Ui, r: Rect, text: &str) {
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 8.0, Color32::from_rgb(0x11, 0x13, 0x18));
    let bar = |y: f32, c: Color32| p.rect_filled(Rect::from_min_size(pos2(r.left() + 24.0, r.top() + y), vec2(r.width() - 48.0, 28.0)), 14.0, c);
    bar(30.0, Color32::from_rgb(0xd9, 0x53, 0x4a));
    bar(92.0, Color32::from_rgb(0x5b, 0x8d, 0xef));
    let (x, top, bottom, ink) = (r.center().x, r.top() + 58.0, r.top() + 92.0, Color32::from_rgb(0xe8, 0xea, 0xee));
    let s = Stroke::new(1.5, ink);
    p.vline(x, top..=bottom, s);
    for y in [top + 0.75, bottom - 0.75] {
        p.hline(x - 6.0..=x + 6.0, y, s);
    }
    p.text(pos2(x + 15.0, r.center().y), Align2::LEFT_CENTER, text, type_face::medium(14.0), ink);
}

impl RulesEditor {
    pub fn right_pane(&mut self, ui: &mut Ui, mm: bool, board: &Board) {
        match self.sel.clone() {
            Sel::Rule(i) if i < self.draft.len() => self.rule_pane(ui, i, mm, board),
            Sel::Kind(k) => self.kind_pane(ui, &k, mm),
            _ => prop_rows::note(ui, "Pick a kind of rule or a rule in the tree."),
        }
    }

    fn rule_pane(&mut self, ui: &mut Ui, i: usize, mm: bool, board: &Board) {
        let kind = self.draft[i].kind();
        ui.spacing_mut().item_spacing = vec2(12.0, 10.0);
        self.head(ui, i);
        line(ui);
        let binary = kind.is_binary();
        let mut texts = [shown_in_scope(self.draft[i].scope1()), shown_in_scope(self.draft[i].scope2())];
        let titles = ["Where The First Object Matches", "Where The Second Object Matches"];
        let mut changed = [false; 2];
        let across = binary && ui.available_width() > 560.0;
        let mut one = |ui: &mut Ui, n: usize| changed[n] = scope::show(ui, ["rq1", "rq2"][n], if binary { titles[n] } else { "Where The Object Matches" }, &mut texts[n], &mut self.custom[n], board);
        if across {
            ui.columns(2, |ui| {
                one(&mut ui[0], 0);
                one(&mut ui[1], 1);
            });
        } else {
            ui.vertical(|ui| one(ui, 0));
            if binary {
                ui.vertical(|ui| one(ui, 1));
            }
        }
        let [first, second] = texts;
        if changed[0] {
            self.draft[i].set_scope1(&stored_in(&first));
        }
        if changed[1] {
            self.draft[i].set_scope2(&stored_in(&second));
        }
        line(ui);
        ui.label(RichText::new("Constraints").size(15.0).strong());
        self.constraints(ui, i, mm);
    }

    /// Name, unique ID, enabled and comment.
    fn head(&mut self, ui: &mut Ui, i: usize) {
        let t = Tokens::get();
        ui.horizontal(|ui| {
            let end = ui.max_rect().right();
            label(ui, 90.0, "Name");
            let same = self.draft.iter().filter(|r| r.name().eq_ignore_ascii_case(self.draft[i].name())).count();
            let mut name = self.draft[i].name().to_string();
            let wrong = same > 1 || name.trim().is_empty();
            if edit(ui, "name", (ui.available_width() - 130.0).clamp(80.0, 229.0), &mut name, "", wrong).changed() {
                self.draft[i].set_name(&name);
            }
            if ui.available_width() > 360.0 {
                ui.add_space(12.0);
                ui.label(RichText::new("Unique ID").size(14.0).color(t.text_dim));
                ui.label(RichText::new(self.draft[i].unique_id()).size(14.0).color(t.text_dim));
            }
            let at = ui.max_rect().with_min_x(end - 120.0);
            let mut ui = ui.new_child(UiBuilder::new().max_rect(at).layout(Layout::left_to_right(Align::Center)));
            if let Some(on) = prop_rows::toggle(&mut ui, "Enabled", "A rule that is off is kept but not used", self.draft[i].enabled()) {
                self.draft[i].set_enabled(on);
            }
        });
        if self.draft.iter().filter(|r| r.name().eq_ignore_ascii_case(self.draft[i].name())).count() > 1 || self.draft[i].name().trim().is_empty() {
            ui.label(RichText::new("Each rule needs its own name").size(13.0).color(t.error));
        }
        ui.horizontal(|ui| {
            label(ui, 90.0, "Comment");
            let mut c = self.draft[i].comment().to_string();
            if edit(ui, "comment", ui.available_width(), &mut c, "", false).changed() {
                self.draft[i].set_comment(&c);
            }
        });
    }

    /// The boxes of the constraints, the picture beside them, and what they come to under them.
    fn constraints(&mut self, ui: &mut Ui, i: usize, mm: bool) {
        let kind = self.draft[i].kind();
        let clearance = kind == RuleKind::Clearance;
        let apart = self.draft[i].is_apart();
        let prefixes: Vec<&'static str> = if apart { kinds::apart_prefixes(&self.draft[i]) } else { vec![""] };
        let from = ui.cursor().min;
        let edge = ui.max_rect().right();
        let fields = kinds::fields(&kind);
        let names = fields.iter().map(|f| match f {
            F::Len(_, l) | F::Time(_, l) | F::Choice(_, l, _) => l.to_string(),
            F::Bool(..) => String::new(),
        });
        let labels = label_width(ui, names);
        let picture = clearance && ui.available_width() >= labels + CONTROL + PICTURE.x + 24.0;
        ui.vertical(|ui| {
            for p in prefixes {
                if apart {
                    ui.label(RichText::new(apart_heading(p)).size(14.0).strong());
                }
                for f in &fields {
                    if !kinds::unused(&self.draft[i], f, p) {
                        self.constraint(ui, i, f, p, labels, mm);
                    }
                }
            }
            if clearance && crate::shell::soon::shown() {
                ui.horizontal(|ui| {
                    label(ui, labels, "Table");
                    let at = ui.cursor().min;
                    let width = CONTROL.min(ui.available_width());
                    prop_rows::segmented(ui, width, true, &[(true, "Simple", "One clearance for every pair of objects"), (false, "Advanced", "Coming soon: a clearance for each pair of objects")]);
                    crate::shell::soon::pill(ui, at.x + width - 10.0, at.y + 17.0);
                });
            }
        });
        let gap = self.draft[i].length("GAP").map(|l| show_len(l.0, mm)).unwrap_or_default();
        if picture {
            gap_picture(ui, Rect::from_min_size(pos2(edge - PICTURE.x, from.y), PICTURE), &format!("{gap} {}", if mm { "mm" } else { "mil" }));
            ui.add_space((from.y + PICTURE.y + 10.0 - ui.cursor().top()).max(0.0));
        }
        if clearance {
            if self.draft[i].get("OBJECTCLEARANCES").is_some_and(|v| !v.trim().is_empty()) {
                prop_rows::note(ui, "This rule came with its own clearance for some pairs of objects. Pours and checks use those, and the minimum clearance for the rest. Changing the minimum clearance makes it the clearance of every pair.");
            }
            clearance_table(ui, &gap);
        }
        self.raw_values(ui, i);
    }

    fn constraint(&mut self, ui: &mut Ui, i: usize, f: &F, prefix: &str, labels: f32, mm: bool) {
        ui.horizontal(|ui| match *f {
            F::Len(key, name) => {
                label(ui, labels, name);
                self.length(ui, i, key, prefix, mm);
            }
            F::Time(key, name) => {
                label(ui, labels, name);
                let own = format!("{prefix}{key}");
                let at = if self.draft[i].get(&own).is_some() { own.as_str() } else { key };
                let shown = kinds::time(&self.draft[i], at).unwrap_or_default();
                let mut buf = self.bufs.remove(&own).unwrap_or(shown);
                let read = |t: &str| t.trim().parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0);
                let wrong = |t: &str| !t.trim().is_empty() && read(t).is_none();
                let bad = wrong(&buf);
                let r = edit(ui, &own, CONTROL.min(ui.available_width()), &mut buf, "ps", bad);
                if r.changed() && read(&buf).is_some() {
                    set_value(&mut self.draft[i], &own, buf.trim().to_string());
                }
                if r.has_focus() || wrong(&buf) {
                    self.bufs.insert(own, buf);
                }
            }
            F::Choice(key, name, choices) => {
                label(ui, labels, name);
                let own = format!("{prefix}{key}");
                let now = value(&self.draft[i], prefix, key).unwrap_or("").to_string();
                let width = CONTROL.min(ui.available_width());
                prop_rows::dropdown(ui, width, kinds::worded(choices, &now), |ui| {
                    for (value, words) in choices {
                        if ui.selectable_label(now == *value, *words).clicked() {
                            set_value(&mut self.draft[i], &own, value.to_string());
                        }
                    }
                });
            }
            F::Bool(key, name) => {
                let own = format!("{prefix}{key}");
                let on = value(&self.draft[i], prefix, key).and_then(parse_bool).unwrap_or(false);
                ui.set_max_width(labels + 12.0 + CONTROL);
                if let Some(on) = prop_rows::toggle(ui, name, "", on) {
                    set_value(&mut self.draft[i], &own, fmt_bool(on).into());
                }
            }
        });
    }

    fn length(&mut self, ui: &mut Ui, i: usize, key: &'static str, prefix: &str, mm: bool) {
        let own = format!("{prefix}{key}");
        let shown = value(&self.draft[i], prefix, key).and_then(parse_length).map(|nm| show_len(nm, mm)).unwrap_or_default();
        let mut buf = self.bufs.remove(&own).unwrap_or(shown);
        let wrong = |buf: &str| !buf.trim().is_empty() && read_len(buf, mm).is_none();
        let width = CONTROL.min(ui.available_width());
        let bad = wrong(&buf);
        let r = edit(ui, &own, width, &mut buf, if mm { "mm" } else { "mil" }, bad);
        if r.changed()
            && let Some(nm) = read_len(&buf, mm)
        {
            set_value(&mut self.draft[i], &own, format_length(nm));
        }
        // Keep what is being typed, and what cannot be read; else show the stored value again.
        if r.has_focus() || wrong(&buf) {
            self.bufs.insert(own, buf);
        }
    }

    /// The values with no box of their own, by Altium's key.
    fn raw_values(&mut self, ui: &mut Ui, i: usize) {
        let keys = kinds::raw(&self.draft[i]);
        let form = !kinds::fields(&self.draft[i].kind()).is_empty();
        if keys.is_empty() {
            if !form {
                prop_rows::note(ui, "This kind has no values: it applies wherever its scope matches.");
            }
            return;
        }
        prop_rows::note(ui, "Values by Altium's key. Lengths take a unit, such as 10mil or 0.25mm.");
        let labels = label_width(ui, keys.iter().map(|(k, _)| k.clone()));
        for (k, v) in keys {
            ui.horizontal(|ui| match v.as_str() {
                "TRUE" | "FALSE" => {
                    ui.set_max_width(labels + 12.0 + CONTROL);
                    if let Some(on) = prop_rows::toggle(ui, k.trim_end_matches("_V5"), "", v == "TRUE") {
                        self.draft[i].set(&k, fmt_bool(on));
                    }
                }
                _ => {
                    label(ui, labels, &k);
                    let mut text = v.clone();
                    if edit(ui, &k, CONTROL.min(ui.available_width()), &mut text, "", false).changed() {
                        self.draft[i].set(&k, text);
                    }
                }
            });
        }
    }

    /// A kind of rule: its rules in the order they win.
    fn kind_pane(&mut self, ui: &mut Ui, kind: &RuleKind, mm: bool) {
        let order = self.ranked(kind);
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let row = self.row.filter(|i| order.contains(i));
                let delete = ui.add_enabled_ui(row.is_some(), |ui| prop_rows::button(ui, "Delete Rule", 14.0)).inner;
                if delete.on_disabled_hover_text("Click a rule in the list first").clicked()
                    && let Some(i) = row
                {
                    self.remove(i);
                }
                if prop_rows::button(ui, "New Rule", 14.0).clicked() {
                    self.new_rule();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(kinds::label(kind)).size(20.0).strong()).truncate());
                });
            });
        });
        // A rule was just added or deleted: draw the list as it is now, next frame.
        if self.ranked(kind) != order {
            return ui.ctx().request_repaint();
        }
        ui.add_space(12.0);
        self.list(ui, kind, &order, mm);
        ui.add_space(12.0);
        prop_rows::note(ui, match order.len() {
            0 => "No rules of this kind. New Rule adds one.",
            _ => "Priority 1 wins when several rules match. Drag a row to change its priority, double-click to open it.",
        });
        if !kinds::built(kind) {
            ui.add_space(8.0);
            prop_rows::note(ui, kinds::unused_note());
        }
    }

    fn list(&mut self, ui: &mut Ui, kind: &RuleKind, order: &[usize], mm: bool) {
        const HEAD: f32 = 34.0;
        const ROW: f32 = 45.0;
        let t = Tokens::get();
        let mut columns = vec![(0.0, "Name"), (0.21, "Priority"), (0.325, "Enabled"), (0.45, if kind.is_binary() { "First object" } else { "Applies to" }), (0.86, kinds::measure(kind))];
        if kind.is_binary() {
            columns.insert(4, (0.675, "Second object"));
        }
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD + ROW * order.len() as f32), Sense::hover());
        // Column `n` of the row at `row`: its text is cut where the next one starts.
        let cell = |row: Rect, n: usize| {
            let x = |n: usize| columns.get(n).map_or(row.right(), |c| row.left() + 12.0 + c.0 * (row.width() - 12.0));
            Rect::from_x_y_ranges(x(n)..=x(n + 1) - 8.0, row.y_range())
        };
        let put = |ui: &Ui, r: Rect, text: &str, font: FontId, c: Color32| prop_rows::write_font(ui, r, r.left(), text, font, c, r.width());
        let head = all.with_max_y(all.top() + HEAD);
        for (n, (_, text)) in columns.iter().enumerate() {
            put(ui, cell(head, n), text, FontId::proportional(13.0), t.text_dim);
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, t.dialog_rule));
        let row_at = |n: usize| Rect::from_min_size(pos2(all.left(), head.bottom() + ROW * n as f32), vec2(all.width(), ROW));
        let mut to = None;
        for (n, &i) in order.iter().enumerate() {
            let rect = row_at(n);
            let r = ui.interact(rect, Id::unique(("rules_ed_row", n)), Sense::click_and_drag());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.row == Some(i), self.draft[i].name()));
            let flip = ui.interact(cell(rect, 2), r.id.with("on"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Click to turn this rule on or off");
            if self.row == Some(i) {
                ui.painter().rect_filled(rect.shrink2(vec2(0.0, 1.0)), 4.0, t.accent_soft);
            } else if r.hovered() || flip.hovered() || r.has_focus() {
                ui.painter().rect_filled(rect.shrink2(vec2(0.0, 1.0)), 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
            }
            let rule = &self.draft[i];
            let (on, plain) = (rule.enabled(), FontId::proportional(14.0));
            let ink = if on { t.text } else { t.text_dim };
            let mut texts = vec![(rule.name().to_string(), ink), ((n + 1).to_string(), ink), (if on { "On" } else { "Off" }.into(), if on { t.form_success } else { t.text_dim }), (shown_in_scope(rule.scope1()), ink)];
            if kind.is_binary() {
                texts.push((shown_in_scope(rule.scope2()), ink));
            }
            texts.push((kinds::summary(rule, mm), ink));
            for (c, (text, ink)) in texts.into_iter().enumerate() {
                put(ui, cell(rect, c), &text, if c == 0 { type_face::medium(14.0) } else { plain.clone() }, ink);
            }
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, t.dialog_rule));
            if flip.clicked() {
                self.draft[i].set_enabled(!on);
            }
            if r.clicked() || r.drag_started() {
                self.row = Some(i);
            }
            // A click on On just before makes egui count three.
            if r.double_clicked() || r.triple_clicked() {
                self.select(Sel::Rule(i));
            }
            if (r.dragged() || r.drag_stopped())
                && let Some(p) = r.interact_pointer_pos()
            {
                let at = (((p.y - head.bottom()) / ROW).floor().max(0.0) as usize).min(order.len() - 1);
                if at != n {
                    let y = if at > n { row_at(at).bottom() } else { row_at(at).top() };
                    ui.painter().hline(all.x_range(), y, Stroke::new(2.0, t.accent));
                }
                if r.drag_stopped() {
                    to = Some((i, at));
                }
            }
            r.context_menu(|ui| {
                if ui.button("Open").clicked() {
                    self.select(Sel::Rule(i));
                }
                if ui.add_enabled(n > 0, egui::Button::new("Increase Priority")).clicked() {
                    to = Some((i, n - 1));
                }
                if ui.add_enabled(n + 1 < order.len(), egui::Button::new("Decrease Priority")).clicked() {
                    to = Some((i, n + 1));
                }
            });
        }
        if let Some((i, at)) = to {
            self.move_to(i, at);
        }
    }
}

/// The clearance between each pair of objects: one number for all of them.
fn clearance_table(ui: &mut Ui, gap: &str) {
    const ROW: f32 = 29.0;
    let t = Tokens::get();
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * (OBJECTS.len() + 1) as f32), Sense::hover());
    let small = FontId::proportional(13.0);
    let x = |n: usize| all.left() + all.width() * (0.256 + 0.122 * n as f32);
    for (n, name) in OBJECTS.iter().enumerate() {
        ui.painter().text(pos2(x(n), all.top() + ROW / 2.0), Align2::RIGHT_CENTER, name, small.clone(), t.text_dim);
        let y = all.top() + ROW * (n + 1) as f32;
        ui.painter().hline(all.x_range(), y, Stroke::new(1.0, t.dialog_rule));
        ui.painter().text(pos2(all.left() + 10.0, y + ROW / 2.0), Align2::LEFT_CENTER, name, small.clone(), t.text_dim);
        for c in 0..=n {
            right(ui, x(c), y + ROW / 2.0, gap, t.text);
        }
    }
    ui.painter().hline(all.x_range(), all.bottom(), Stroke::new(1.0, t.dialog_rule));
}
