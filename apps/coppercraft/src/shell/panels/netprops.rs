//! The Net section of Properties for a wire, net label, port or power port: the net's classes and
//! parameters with where each comes from, set through sch.tools.set_net_parameter.

use crate::shell::panel_rows::{self, Glyph};
use crate::shell::prop_rows::{self as rows, Shown};
use crate::shell::Shell;
use coppercraft_engine::commands::{NetInfo, NetValue};
use egui::{Align, Color32, CursorIcon, FontId, Frame, Id, Layout, Rect, Role, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

/// The row being added: (is the net class, name, value).
type Adding = Option<(bool, String, String)>;

const ROW_H: f32 = 28.0;
const GAP: f32 = 4.0;
const ICON: f32 = 14.0;
const CHEVRON: f32 = 16.0;
const REMOVE: f32 = 18.0;
/// How much of a row the right-hand source column may take, at most.
const RIGHT_SHARE: f32 = 0.58;
/// Where that column starts when it needs no more, so the sources line up.
const RIGHT_USUAL: f32 = 0.5;
/// The space between a row's band and its name.
const INSET: f32 = 6.0;
const SOURCE_SHARE: f32 = 0.45;

/// A net parameter's label in Properties: short names for the two that are long.
pub(super) fn value_label(name: &str) -> &str {
    if name.eq_ignore_ascii_case("ClassName") {
        "Net Class"
    } else if ["DifferentialPair", "DifferentialPairs", "Differential Pair", "Differential Pairs"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
        "Pair"
    } else {
        name
    }
}

fn is_class(v: &NetValue) -> bool {
    v.name.eq_ignore_ascii_case("ClassName")
}

/// The note under value `n`, or none while the next value has the same source.
pub(super) fn source_note(values: &[NetValue], n: usize) -> Option<String> {
    let v = values.get(n)?;
    if values.get(n + 1).is_some_and(|w| w.source == v.source && w.fixed.is_some() == v.fixed.is_some() && w.sheet == v.sheet && w.item == v.item) {
        return None;
    }
    Some(if v.fixed.is_some() { format!("{}, shared", v.source) } else { v.source.clone() })
}

/// The width a small note takes, so a row can give its right column the room it needs.
fn note_width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(rows::note_size(ui)), Tokens::get().text_dim).size().x
}

/// A small dashed box, the sign of a blanket or shared directive.
fn dashed_box(ui: &Ui, rect: Rect) {
    let r = rect.shrink(1.0);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    ui.painter().extend(egui::Shape::dashed_line(&pts, Stroke::new(1.1, Tokens::get().text_dim), 2.5, 1.5));
}

/// A small x button at the right of a row. True when clicked.
fn x_button(ui: &mut Ui, rect: Rect, id: Id, tip: &str) -> bool {
    let t = Tokens::get();
    let r = ui.interact(rect, id, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, tip));
    let lit = r.hovered() || r.has_focus();
    if lit {
        ui.painter().rect_filled(rect, 4.0, t.hover);
    }
    let c = rect.center();
    let ink = if lit { t.text } else { t.text_dim };
    ui.painter().line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], Stroke::new(1.3, ink));
    ui.painter().line_segment([c + vec2(3.5, -3.5), c + vec2(-3.5, 3.5)], Stroke::new(1.3, ink));
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked()
}

/// A heading with a small + at the right. True when the + was clicked.
fn heading_plus(ui: &mut Ui, title: &str, name: &str, tip: &str) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            clicked = panel_rows::tool(ui, Glyph::Plus, name, tip, true).clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| rows::heading(ui, title));
        });
    });
    clicked
}

/// The right-hand source of a value shared with other nets: a dashed box, the sheet's name and a
/// > that goes to it. True when the > was clicked.
fn fixed_source(ui: &mut Ui, rect: Rect, id: Id, sheet: &str, reason: &str) -> bool {
    let t = Tokens::get();
    let small = FontId::proportional(rows::note_size(ui));
    let chev_w = CHEVRON.min(rect.width());
    let chev_rect = Rect::from_min_size(pos2(rect.right() - chev_w, rect.top()), vec2(chev_w, rect.height()));
    let rest_w = (rect.width() - chev_w).max(0.0);
    let icon_w = ICON.min(rest_w);
    let icon_rect = Rect::from_min_size(pos2(rect.left(), rect.center().y - icon_w / 2.0), vec2(icon_w, icon_w));
    let gap = if rest_w > icon_w + GAP { GAP } else { 0.0 };
    let text_left = rect.left() + icon_w + gap;
    let text_w = (rect.left() + rest_w - text_left).max(0.0);
    if icon_w >= 6.0 {
        dashed_box(ui, icon_rect);
    }
    let cut = text_w > 0.0 && rows::write_font(ui, rect, text_left, sheet, small, t.text_dim, text_w);
    let tip = match (cut, reason.is_empty()) {
        (true, false) => format!("{sheet}\n{reason}"),
        (true, true) => sheet.to_string(),
        (false, _) => reason.to_string(),
    };
    let src_rect = Rect::from_min_max(rect.min, pos2(chev_rect.left(), rect.bottom()));
    if !tip.is_empty() {
        ui.interact(src_rect, id.with("source"), Sense::hover()).on_hover_text(tip);
    }
    let r = ui.interact(chev_rect, id.with("jump"), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Go to the blanket or directive this comes from"));
    let lit = r.hovered() || r.has_focus();
    if lit {
        ui.painter().rect_filled(chev_rect, 4.0, t.hover);
    }
    rows::chevron(ui, chev_rect.center(), false, if lit { t.text } else { t.text_dim });
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let r = if reason.is_empty() { r } else { r.on_hover_text(reason) };
    r.clicked()
}

/// The right-hand side of the net's own class: "This net" and an x. True when the x was clicked.
fn remove_source(ui: &mut Ui, rect: Rect, id: Id) -> bool {
    let t = Tokens::get();
    let w = REMOVE.min(rect.width());
    let x_rect = Rect::from_min_size(pos2(rect.right() - w, rect.center().y - w / 2.0), vec2(w, w));
    let text_w = (rect.right() - w - GAP - rect.left()).max(0.0);
    let cut = text_w > 0.0 && rows::write_font(ui, rect, rect.left(), "This net", FontId::proportional(rows::note_size(ui)), t.text_dim, text_w);
    if cut {
        let src = Rect::from_min_max(rect.min, pos2(x_rect.left(), rect.bottom()));
        ui.interact(src, id.with("this net"), Sense::hover()).on_hover_text("This net");
    }
    x_button(ui, x_rect, id.with("remove"), "Remove this net class from the net")
}

/// A value's name, editable by clicking it. The new text once typing ends with a change.
fn inline_field(ui: &mut Ui, id: Id, shown: &str, rect: Rect, ink: Color32) -> Option<String> {
    let id = rows::window_id(ui, id);
    let edit = id.with("edit");
    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.to_string());
    let focused = ui.memory(|m| m.has_focus(edit));
    let cut = ui.painter().layout_no_wrap(shown.to_owned(), FontId::proportional(rows::text_size(ui)), Tokens::get().text).size().x > rect.width();
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
    let r = child.add(rows::text_box(&child, &mut text, "", focused, false).frame(Frame::NONE).text_color(ink).id(edit).min_size(rect.size()).desired_width(rect.width()));
    let r = if cut { r.on_hover_text(shown) } else { r };
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        let typed = text.trim();
        return (!typed.is_empty() && typed != shown.trim()).then(|| typed.to_string());
    }
    if r.has_focus() || r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    None
}

/// What a row changes its value to, nothing to remove it. It goes to the row's own directive, as a
/// net can have another with the same parameter.
fn change(v: &NetValue, to: &str) -> Value {
    json!({"sheet": v.sheet, "directive": v.item, "name": v.name, "old_value": v.value, "value": to})
}

/// What the rows of the Net section change: a value to set or remove, or a source to go to.
struct NetCtx<'a> {
    sheet: usize,
    item: u64,
    base: Id,
    sheets: &'a [String],
    set: Option<Value>,
    jump: Option<(usize, u64)>,
}

impl NetCtx<'_> {
    fn sheet_name(&self, sheet: usize) -> &str {
        self.sheets.get(sheet).map_or("", String::as_str)
    }
}

/// One class of the net: its name left, where it comes from right. The net's own is blue: it can be
/// changed here.
fn class_row(ui: &mut Ui, index: usize, v: &NetValue, cx: &mut NetCtx) {
    let t = Tokens::get();
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
    if index % 2 == 1 {
        ui.painter().rect_filled(rect, 4.0, t.text.gamma_multiply(0.04));
    }
    let sheet_name = cx.sheet_name(v.sheet).to_string();
    let row_id = cx.base.with(("class", index, v.sheet, v.item, &v.name));
    let own = t.library_highlights[3];
    let needs = match &v.fixed {
        None => note_width(ui, "This net") + GAP + REMOVE,
        Some(_) => ICON + GAP + note_width(ui, &sheet_name) + GAP + CHEVRON,
    };
    let right_w = needs.clamp(width * RIGHT_USUAL, width * RIGHT_SHARE);
    let right_start = rect.right() - right_w;
    let left = rect.left() + INSET;
    let left_w = (right_start - GAP - left).max(0.0);
    let name_rect = Rect::from_min_max(pos2(left, rect.top()), pos2(left + left_w, rect.bottom()));
    let src_rect = Rect::from_min_max(pos2(right_start, rect.top()), rect.max);
    match &v.fixed {
        None => {
            let edit = if left_w > 4.0 { inline_field(ui, row_id.with("name"), &v.value, name_rect, own) } else { None };
            if remove_source(ui, src_rect, row_id) {
                cx.set = Some(change(v, ""));
            } else if let Some(text) = edit {
                cx.set = Some(change(v, &text));
            }
        }
        Some(why) => {
            let cut = left_w > 0.0 && rows::write_font(ui, rect, left, &v.value, FontId::proportional(rows::text_size(ui)), t.text, left_w);
            if left_w > 0.0 {
                let tip = if cut { format!("{}\n{why}", v.value) } else { why.clone() };
                ui.interact(name_rect, row_id.with("name"), Sense::hover()).on_hover_text(tip);
            }
            if fixed_source(ui, src_rect, row_id, &sheet_name, why) {
                cx.jump = Some((v.sheet, v.item));
            }
        }
    }
}

/// One parameter of the net: a value to edit, its source on hover, or a shared one with its source
/// once at the right.
fn param_row(ui: &mut Ui, index: usize, v: &NetValue, note: Option<&str>, cx: &mut NetCtx) {
    let t = Tokens::get();
    let under = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    let row_id = cx.base.with(("param", index, v.sheet, v.item, &v.name));
    let sheet_name = cx.sheet_name(v.sheet).to_string();
    let field_key = format!("net:{}:{}:{}:{}", cx.sheet, cx.item, index, v.name);
    rows::row(ui, value_label(&v.name), "", |ui| {
        let avail = ui.available_width();
        let (src_w, gap) = match &v.fixed {
            Some(_) => {
                let w = (ICON + GAP + note_width(ui, &sheet_name) + GAP + CHEVRON).min(avail * SOURCE_SHARE).min(avail).max(0.0);
                (w, if w > 0.0 && avail > w { GAP } else { 0.0 })
            }
            None => (0.0, 0.0),
        };
        let field_w = (avail - src_w - gap).max(0.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            match &v.fixed {
                None => {
                    let at = ui.cursor().left_top();
                    if let Some(txt) = rows::field(ui, field_key.as_str(), field_w, Shown { value: &v.value, hint: "", unit: "" }) {
                        cx.set = Some(change(v, &txt));
                    }
                    let field = Rect::from_min_max(at, pos2(at.x + field_w, ui.min_rect().bottom()));
                    ui.interact(field, row_id.with("source"), Sense::hover()).on_hover_text(&v.source);
                }
                Some(why) => {
                    let r = ui.allocate_ui_with_layout(vec2(field_w, rows::CONTROL), Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(&v.value).truncate())).inner;
                    let _ = r.on_hover_text(why.as_str());
                }
            }
            ui.add_space(gap);
            match (note, &v.fixed) {
                (Some(_), Some(why)) => {
                    let (src_rect, _) = ui.allocate_exact_size(vec2(src_w, rows::CONTROL), Sense::hover());
                    if fixed_source(ui, src_rect, row_id, &sheet_name, why) {
                        cx.jump = Some((v.sheet, v.item));
                    }
                }
                _ => {
                    if src_w > 0.0 {
                        ui.add_space(src_w);
                    }
                }
            }
        });
    });
    if index % 2 == 1 {
        let band = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
        ui.painter().set(under, egui::Shape::rect_filled(band, 4.0, t.text.gamma_multiply(0.04)));
    }
}

/// The form for adding a class (`name` "ClassName") or a parameter.
fn add_form(ui: &mut Ui, adding: &mut Adding, focus: &Id, set: &mut Option<(String, String)>) {
    let mut enter = false;
    let mut finished = false;
    {
        let Some((class, name, value)) = adding.as_mut() else { return };
        let mut field = |ui: &mut Ui, label: &str, text: &mut String| {
            let r = rows::row(ui, label, "", |ui| rows::entry(ui, vec2(ui.available_width(), 34.0), text, "", false));
            // The first field takes the keyboard when the row opens.
            if ui.data_mut(|d| d.remove_temp::<bool>(*focus)).is_some() {
                r.request_focus();
            }
            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        };
        if !*class {
            field(ui, "Name", name);
        }
        field(ui, if *class { "Net Class" } else { "Value" }, value);
        let (mut ok, mut cancel) = (enter, false);
        ui.horizontal(|ui| {
            ok |= rows::button(ui, "OK", 14.0).clicked();
            cancel = rows::button(ui, "Cancel", 14.0).clicked();
        });
        if ok && !name.trim().is_empty() && !value.trim().is_empty() {
            *set = Some((name.clone(), value.clone()));
            finished = true;
        } else if cancel {
            finished = true;
        }
    }
    if finished {
        *adding = None;
    }
}

impl Shell {
    pub(in crate::shell) fn pn_sch_net(&mut self, ui: &mut Ui, sheet: usize, id: u64, info: &NetInfo) {
        let slot = ui.make_persistent_id(("sch_net_add", sheet, id));
        let base = ui.make_persistent_id(("sch_net_rows", sheet, id));
        let mut adding: Adding = ui.data(|d| d.get_temp(slot)).flatten();
        let focus = slot.with("focus");
        let names: Vec<String> = self.session.project.sheets.iter().map(|s| s.name.clone()).collect();
        let classes: Vec<usize> = info.values.iter().enumerate().filter(|(_, v)| is_class(v)).map(|(n, _)| n).collect();
        let params: Vec<NetValue> = info.values.iter().filter(|v| !is_class(v)).cloned().collect();
        let mut added = None;
        let mut cx = NetCtx { sheet, item: id, base, sheets: &names, set: None, jump: None };
        rows::section(ui, |ui| {
            rows::heading(ui, "Net");
            rows::row(ui, "Net Name", "", |ui| ui.label(&info.net));
        });
        rows::section(ui, |ui| {
            if heading_plus(ui, "Net classes", "Add net class", "Put this net in a PCB net class on the next Update PCB") {
                adding = Some((true, "ClassName".into(), String::new()));
                ui.data_mut(|d| d.insert_temp(focus, true));
            }
            if !classes.is_empty() {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (row, &n) in classes.iter().enumerate() {
                        class_row(ui, row, &info.values[n], &mut cx);
                    }
                });
            } else if !matches!(&adding, Some((true, ..))) {
                ui.label(rows::dim("None", rows::note_size(ui)));
            }
            if matches!(&adding, Some((true, ..))) {
                add_form(ui, &mut adding, &focus, &mut added);
            }
        });
        rows::section(ui, |ui| {
            if heading_plus(ui, "Parameters", "Add parameter", "Give this net a parameter") {
                adding = Some((false, String::new(), String::new()));
                ui.data_mut(|d| d.insert_temp(focus, true));
            }
            if !params.is_empty() {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (row, v) in params.iter().enumerate() {
                        let note = source_note(&params, row);
                        param_row(ui, row, v, note.as_deref(), &mut cx);
                    }
                });
            }
            if matches!(&adding, Some((false, ..))) {
                add_form(ui, &mut adding, &focus, &mut added);
            }
        });
        ui.data_mut(|d| d.insert_temp(slot, adding));
        let NetCtx { set, jump, .. } = cx;
        let add = |(name, value): (String, String)| {
            let mut p = json!({"sheet": sheet, "item": id, "name": name, "value": value});
            // One more class, beside those the net has.
            if name == "ClassName" {
                p["directive"] = json!("new");
            }
            p
        };
        if let Some(p) = set.or_else(|| added.map(add)) {
            self.engine("sch.tools.set_net_parameter", p);
        } else if let Some((si, item)) = jump {
            self.nav_go(si, vec![item], true, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::popout::fake;

    fn value(name: &str, source: &str, fixed: bool) -> NetValue {
        NetValue { name: name.into(), value: "x".into(), source: source.into(), fixed: fixed.then(|| "shared with other nets".into()), sheet: 0, item: 0 }
    }

    #[test]
    fn a_source_line_shows_once_under_its_last_value() {
        let values = [value("A", "Directive on Main", false), value("B", "Directive on Main", false), value("C", "Blanket on Main", true)];
        let notes: Vec<_> = (0..values.len()).filter_map(|n| source_note(&values, n)).collect();
        assert_eq!(notes, ["Directive on Main", "Blanket on Main, shared"]);
    }

    #[test]
    fn long_parameter_names_fit_their_label() {
        assert_eq!(value_label("ClassName"), "Net Class");
        for name in ["DifferentialPair", "DifferentialPairs", "Differential Pair"] {
            assert_eq!(value_label(name), "Pair");
        }
        assert_eq!(value_label("Voltage"), "Voltage");
    }

    /// The Net section of a wire on the net SIG, drawn and clicked.
    struct Panel {
        ctx: egui::Context,
        shell: Shell,
        wire: u64,
    }

    impl Panel {
        fn new() -> Self {
            let ctx = fake::context();
            let mut shell = Shell::new(&ctx, None);
            let mut run = |id: &str, v: Value| shell.session.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"));
            run("sch.sheet.add", json!({"name": "Top"}));
            for (x, d) in [("1300mil", "R1"), ("2000mil", "R2")] {
                run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": d}));
            }
            let wire = run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "1000mil"], ["1800mil", "1000mil"]]}))["id"].as_u64().unwrap();
            run("sch.place.net_label", json!({"sheet": 0, "at": ["1600mil", "1000mil"], "text": "SIG"}));
            run("sch.tools.set_net_parameter", json!({"net": "SIG", "name": "ClassName", "value": "Fast"}));
            Panel { ctx, shell, wire }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            let (shell, wire) = (&mut self.shell, self.wire);
            fake::pass(&self.ctx, events, |ui| {
                let nl = coppercraft_connect::netlist(&shell.session.project);
                let info = coppercraft_engine::commands::net_info(&shell.session.project, &nl, 0, coppercraft_model::Id(wire)).unwrap();
                shell.pn_sch_net(ui, 0, wire, &info);
            }).0
        }

        fn at(&mut self, what: &str) -> Rect {
            self.frame(vec![]);
            let text = self.frame(vec![]);
            text.iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no `{what}` in {text:#?}")).1
        }

        fn click(&mut self, p: egui::Pos2) {
            for events in fake::click(p) {
                self.frame(events);
            }
        }

        /// The classes of SIG's directives, in the order they were placed.
        fn classes(&self) -> Vec<&str> {
            let sets = self.shell.session.project.sheets[0].items.iter().filter_map(|i| if let coppercraft_model::sch::Kind::ParameterSet(p) = &i.kind { Some(p) } else { None });
            sets.flat_map(|p| &p.params).map(|p| p.value.as_str()).collect()
        }

        /// Click the x of the row that says `class`: the rightmost thing there that does something.
        fn remove(&mut self, class: &str) {
            let (row, before) = (self.at(class), self.classes().len());
            let mut x = self.ctx.content_rect().right();
            while self.classes().len() == before {
                x -= REMOVE / 3.0;
                assert!(x > row.right(), "no x in the row of {class}");
                self.click(pos2(x, row.center().y));
            }
        }
    }

    #[test]
    fn plus_adds_a_second_class_and_a_row_changes_only_its_own() {
        let mut ui = Panel::new();
        let title = ui.at("Net classes");
        let mut x = ui.ctx.content_rect().right();
        while !ui.frame(vec![]).iter().any(|t| t.0 == "OK") {
            x -= REMOVE / 3.0;
            assert!(x > title.right(), "no + in the heading");
            ui.click(pos2(x, title.center().y));
        }
        ui.frame(vec![egui::Event::Text("Hot".into())]);
        let ok = ui.at("OK").center();
        ui.click(ok);
        assert_eq!(ui.classes(), ["Fast", "Hot"]);

        let hot = ui.at("Hot").center();
        ui.click(hot);
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        ui.frame(vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        ui.frame(vec![egui::Event::Text("Warm".into())]);
        ui.frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        assert_eq!(ui.classes(), ["Fast", "Warm"]);

        ui.remove("Fast");
        assert_eq!(ui.classes(), ["Warm"]);
        ui.shell.engine("edit.undo", json!({})).unwrap();
        assert_eq!(ui.classes(), ["Fast", "Warm"]);
    }
}
