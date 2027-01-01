//! Reports > Bill of Materials as a document tab, as Altium's ActiveBOM: the lines of the active
//! variant with what is wrong with each, the checks they fail, and the way to put them right. The rows
//! are those of `reports.bill_of_materials`, which every export writes.

use super::bom_table::{Bill, CHECKS, Col, Filter, Line, Look, Status, Table, count, square, title};
use super::prop_rows::arrow_button;
use super::dialog::{Kept, Part, Popup, Size, button, button_when, main_button};
use super::reports::{VariantPick, variant_choice};
use super::{DocKind, Page, Shell, bom_export};
use coppercraft_engine::Session;
use coppercraft_outjob::BomSettings;
use egui::{Align, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::collections::HashSet;
use std::rc::Rc;

/// What a bill was worked out from: the edits, the project, the library and the request.
type Asked = (u64, u64, usize, String);

/// The last bill asked for, worked out again only when the design or the request changes.
#[derive(Default)]
pub struct Report(Kept<Asked, Result<Rc<Bill>, String>>);

impl Report {
    pub fn get(&mut self, s: &mut Session, params: &Value) -> Result<Rc<Bill>, String> {
        let key = (s.edits, s.project_replacement(), s.library.parts.len(), params.to_string());
        self.0.get(key, || read(s, params.clone())).clone()
    }
}

/// The bill `reports.bill_of_materials` gives for `params`.
pub fn read(s: &mut Session, params: Value) -> Result<Rc<Bill>, String> {
    s.run("reports.bill_of_materials", params).map(|v| Rc::new(Bill::read(&v))).map_err(|e| e.to_string())
}

/// What the tab shows and how; the export window starts from it.
pub struct State {
    pub open: bool,
    /// The board it is of, by id: the first when that one is gone.
    pub board: Option<u64>,
    pub flat: bool,
    pub columns: Vec<String>,
    pub group_by: Vec<String>,
    pub filter: Filter,
    /// The first part of the selected line.
    pub line: Option<String>,
    columns_open: bool,
    report: Report,
    table: Table,
    pub export: bom_export::State,
}

impl Default for State {
    fn default() -> Self {
        State {
            open: false,
            board: None,
            flat: false,
            columns: ["Quantity", "Designator", "Comment", "Description", "MPN", "Manufacturer", "Supplier PN"].map(String::from).to_vec(),
            group_by: BomSettings::default_group_by(),
            filter: Filter { not_fitted: true, ..Default::default() },
            line: None,
            columns_open: false,
            report: Default::default(),
            table: Default::default(),
            export: Default::default(),
        }
    }
}

impl State {
    /// Drop what was worked out from the project as it was.
    pub fn forget(&mut self) {
        (self.report, self.export.report) = Default::default();
    }
}

/// The way to put a problem right.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fix {
    /// Another part from the library in place of the one on the schematic.
    Choose,
    UpdatePcb,
    /// The fields of the part on the schematic.
    Edit,
    /// The variant that says it, in Variant Management.
    Variant,
}

impl Fix {
    pub fn label(self) -> &'static str {
        match self {
            Fix::Choose => "Choose Part...",
            Fix::UpdatePcb => "Update PCB...",
            Fix::Edit | Fix::Variant => "Edit...",
        }
    }
}

/// One problem of one line, in words.
pub struct Said {
    pub kind: String,
    pub error: bool,
    /// The parts of the line that have it.
    pub parts: Vec<String>,
    pub text: String,
    /// What it means for the buyer.
    pub more: String,
    pub fix: Fix,
}

/// "R1, R2, R3 and 4 more".
pub fn named(parts: &[String]) -> String {
    const MOST: usize = 8;
    let more = parts.len().saturating_sub(MOST);
    let list = parts[..parts.len().min(MOST)].join(", ");
    if more == 0 { list } else { format!("{list} and {more} more") }
}

/// The problem `kind` of `parts`, which are on one line; `changed` when the variant says what they are.
fn say(bill: &Bill, kind: &str, parts: &[String], changed: bool) -> Option<Said> {
    let p = bill.problems.iter().find(|p| p.kind == kind && p.parts.iter().any(|d| parts.contains(d)))?;
    let parts: Vec<String> = parts.iter().filter(|d| p.parts.contains(d)).cloned().collect();
    let has = |one: &str, many: &str| format!("{} {}.", named(&parts), if parts.len() == 1 { one } else { many });
    let text = match kind {
        "no_supplier_number" => has("has no supplier part number", "have no supplier part number"),
        "no_part_number" => has("has no part number", "have no part number"),
        "not_on_board" => has("is in the schematic but not on the board", "are in the schematic but not on the board"),
        "not_in_schematic" => has("is on the board but not in the schematic", "are on the board but not in the schematic"),
        _ => {
            let about: Vec<&str> = p.details.iter().filter(|d| d.split([' ', ':', ',']).next().is_some_and(|n| parts.iter().any(|x| x == n))).map(String::as_str).collect();
            match about.len() {
                0 => format!("{}: {}.", title(kind), named(&parts)),
                n => about[..n.min(3)].join(". ").replace('`', "") + &if n > 3 { format!(". And {} more.", n - 3) } else { ".".into() },
            }
        }
    };
    let more = match kind {
        "value_part_number" => "The buyer would order that part.",
        "board_differs" => "This BOM uses the schematic.",
        "no_supplier_number" => "The buyer has to find a supplier.",
        "no_part_number" => "The buyer has to choose the part.",
        "several_part_numbers" => "The buyer cannot tell which one to order.",
        "not_on_board" => "This BOM leaves it out.",
        "alternate_footprint" => "It may not fit the pads on the board.",
        "not_in_schematic" => "This BOM still buys it.",
        "only_on_board" => "This BOM uses it.",
        _ => "",
    };
    let fix = match kind {
        "board_differs" | "not_in_schematic" | "only_on_board" | "not_on_board" => Fix::UpdatePcb,
        "alternate_footprint" => Fix::Variant,
        _ if changed => Fix::Variant,
        "value_part_number" => Fix::Choose,
        _ => Fix::Edit,
    };
    Some(Said { kind: kind.into(), error: p.error, parts, text, more: more.into(), fix })
}

/// The problems of a line, errors first.
fn of_line(bill: &Bill, l: &Line) -> Vec<Said> {
    let mut out: Vec<Said> = l.problems.iter().filter_map(|k| say(bill, k, &l.parts, l.looks.iter().any(|l| l.1 == Look::Changed))).collect();
    out.sort_by_key(|s| !s.error);
    out
}

/// Every problem of the bill, line by line with errors first, then those of the parts on no line.
pub fn everything(bill: &Bill) -> Vec<Said> {
    let mut out: Vec<Said> = bill.lines.iter().flat_map(|l| of_line(bill, l)).collect();
    let listed: HashSet<&str> = bill.lines.iter().flat_map(|l| &l.parts).map(String::as_str).collect();
    out.extend(bill.problems.iter().filter_map(|p| {
        let parts: Vec<String> = p.parts.iter().filter(|d| !listed.contains(d.as_str())).cloned().collect();
        say(bill, &p.kind, &parts, false)
    }));
    out.sort_by_key(|s| !s.error);
    out
}

/// What was clicked, done once the tab is drawn.
enum Act {
    Variant(VariantPick),
    Board(u64),
    Export,
    PickPlace,
    Fix(Fix, String),
    GoTo(String),
    Select(usize),
    FillMpns,
}

impl Shell {
    pub(super) fn bom_docs(&self) -> Option<(String, DocKind, Page)> {
        self.bom.open.then(|| (format!("{} [BOM]", self.session.project.name), DocKind::Pcb, Page::Bom))
    }

    pub(super) fn bom_is(&self, i: usize) -> bool {
        self.docs.get(i).is_some_and(|d| d.page == Page::Bom)
    }

    /// Open (or show) the BOM tab, of the board in front when there is one.
    pub(super) fn bom_open(&mut self) {
        if let Some(b) = self.board_index().and_then(|b| self.session.project.boards.get(b)) {
            self.bom.board = Some(b.id.0);
        }
        self.bom.open = true;
        self.rebuild_docs();
        if let Some(d) = self.docs.iter().position(|d| d.page == Page::Bom) {
            self.active = d;
            self.home.active = false;
            self.tool = super::tools::Tool::Select;
        }
    }

    pub(super) fn bom_close(&mut self) {
        self.bom.open = false;
        self.rebuild_docs();
    }

    /// The board the BOM is of.
    pub(super) fn bom_board(&self) -> usize {
        self.session.project.boards.iter().position(|b| Some(b.id.0) == self.bom.board).unwrap_or(0)
    }

    fn bom_bill(&mut self) -> Result<Rc<Bill>, String> {
        if self.session.project.boards.is_empty() {
            return Err("The project has no board yet. A BOM lists the parts placed on a board: add a PCB, then use Design > Update PCB.".into());
        }
        let params = json!({"board": self.bom_board(), "group": !self.bom.flat, "columns": self.bom.columns, "group_by": self.bom.group_by, "include_not_fitted": true});
        self.bom.report.get(&mut self.session, &params)
    }

    /// The BOM tab. False when the active tab is not it.
    pub(super) fn bom_canvas(&mut self, ui: &mut Ui) -> bool {
        if !self.bom_is(self.active) {
            return false;
        }
        let ui = &mut super::stack_doc::page(ui);
        let bill = self.bom_bill();
        let can_fill = bill.as_ref().is_ok_and(|b| b.failing("no_part_number") > 0);
        let mut act = None;
        self.bom_toolbar(ui, &mut act, can_fill);
        ui.add_space(8.0);
        match &bill {
            Ok(bill) => self.bom_body(ui, bill, &mut act),
            Err(e) => {
                ui.add(egui::Label::new(RichText::new(e).weak()).wrap());
            }
        }
        self.bom_columns_window(ui.ctx(), bill.as_ref().ok());
        if let Some(act) = act {
            self.bom_act(act, bill.as_ref().ok());
        }
        true
    }

    fn bom_toolbar(&mut self, ui: &mut Ui, act: &mut Option<Act>, can_fill: bool) {
        let boards: Vec<(u64, String)> = self.session.project.boards.iter().map(|b| (b.id.0, b.name.clone())).collect();
        let now = self.bom_board();
        // The search and the export end the row, or have one of their own when there is no room.
        let wide = ui.available_width() > if boards.len() > 1 { 990.0 } else { 800.0 };
        let mut picked = None;
        let search = &mut self.bom.filter.search;
        let mut end = |ui: &mut Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if main_button(ui, "Export...", !boards.is_empty()).clicked() {
                    *act = Some(Act::Export);
                }
                if button_when(ui, "Fill in MPNs", can_fill).on_hover_text("Find the MPNs that values and packages decide, before anything changes").clicked() {
                    *act = Some(Act::FillMpns);
                }
                let w = (ui.available_width() - 12.0).clamp(60.0, 180.0);
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, Tokens::get().control_border);
                ui.add(egui::TextEdit::singleline(search).id(egui::Id::unique("bom_search")).hint_text("Search").desired_width(w));
            });
        };
        let row = vec2(ui.available_width(), 32.0);
        if !wide {
            ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), &mut end);
        }
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label("Variant");
            if let Some(p) = variant_choice(ui, "bom_variant", &self.session.project, self.session.project.active_variant().map(|v| v.name.as_str()), true) {
                picked = Some(Act::Variant(p));
            }
            if boards.len() > 1 {
                ui.label("Board");
                egui::ComboBox::from_id_salt("bom_board").selected_text(boards.get(now).map_or("", |b| &b.1)).show_ui(ui, |ui| {
                    for (i, (id, name)) in boards.iter().enumerate() {
                        if ui.selectable_label(i == now, name).clicked() {
                            picked = Some(Act::Board(*id));
                        }
                    }
                });
            }
            ui.label("View");
            egui::ComboBox::from_id_salt("bom_view").selected_text(if self.bom.flat { "Flat" } else { "Base" }).width(90.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.bom.flat, false, "Base").on_hover_text("One line for each part number");
                ui.selectable_value(&mut self.bom.flat, true, "Flat").on_hover_text("One line for each part");
                ui.separator();
                if ui.button("Columns...").clicked() {
                    self.bom.columns_open = true;
                }
                if ui.button("Pick and Place...").clicked() {
                    picked = Some(Act::PickPlace);
                }
            });
            ui.checkbox(&mut self.bom.filter.not_fitted, "Show Not Fitted");
            if wide {
                end(ui);
            }
        });
        if let Some(e) = picked {
            *act = Some(e);
        }
    }

    fn bom_body(&mut self, ui: &mut Ui, bill: &Rc<Bill>, act: &mut Option<Act>) {
        let t = Tokens::get();
        let all = ui.available_rect_before_wrap();
        let foot = Rect::from_min_max(pos2(all.left(), all.bottom() - 28.0), all.max);
        // The checks stand beside the table, or under it when the side panels leave it narrow.
        let wide = all.width() > 900.0;
        let (middle, right) = if wide {
            let side = (all.width() * 0.3).min(360.0);
            all.with_max_y(foot.top() - 6.0).split_left_right_at_x(all.right() - side - 8.0)
        } else {
            all.with_max_y(foot.top() - 6.0).split_top_bottom_at_y(foot.top() - 6.0 - (all.height() * 0.4).clamp(120.0, 230.0))
        };
        let cols: Vec<Col> = [Col::Number, Col::Status].into_iter().chain(bill.columns.iter().enumerate().filter(|(_, c)| *c != "Fitted").map(|(i, c)| Col::Cell(i, if c == "Quantity" && !wide { "Qty".into() } else { c.clone() }))).collect();
        let selected = self.bom.line.as_ref().and_then(|d| bill.lines.iter().position(|l| l.parts.contains(d)));
        let mut table = ui.new_child(UiBuilder::new().max_rect(middle).id_salt("bom_table"));
        table.set_clip_rect(middle.intersect(ui.clip_rect()));
        if let Some(i) = self.bom.table.show(&mut table, bill, &self.bom.filter, &cols, selected).and_then(|h| h.line) {
            *act = Some(Act::Select(i));
        }
        if self.bom.table.shown.is_empty() && !bill.lines.is_empty() {
            ui.painter().text(middle.center(), egui::Align2::CENTER_CENTER, "No line matches", egui::TextStyle::Body.resolve(ui.style()), t.text_dim);
        }
        let line = Stroke::new(1.0, t.file_border);
        let check = &mut self.bom.filter.check;
        let mut part = |rect: Rect, draw: &mut dyn FnMut(&mut Ui)| {
            let mut ui = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(rect.left() as i32));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut ui, draw);
        };
        if wide {
            part(right.with_min_x(right.left() + 16.0), &mut |ui| {
                checks(ui, bill, check);
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);
                detail(ui, bill, selected, check.as_deref(), act);
            });
            ui.painter().vline(right.left() + 8.0, right.y_range(), line);
        } else {
            let (left, right) = right.with_min_y(right.top() + 10.0).split_left_right_at_fraction(0.5);
            part(left.with_max_x(left.right() - 12.0), &mut |ui| checks(ui, bill, check));
            part(right.with_min_x(right.left() + 12.0), &mut |ui| detail(ui, bill, selected, check.as_deref(), act));
            ui.painter().hline(all.x_range(), left.top() - 10.0, line);
        }
        let mut status = ui.new_child(UiBuilder::new().max_rect(foot).layout(Layout::left_to_right(Align::Center)));
        ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, t.file_border));
        let (fitted, off) = bill.parts();
        status.label(RichText::new(format!("{}     {fitted} fitted     {off} not fitted", count(bill.lines.len(), "line"))).color(t.text_dim));
        status.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(wrong(bill)).color(t.text_dim)));
        ui.allocate_rect(all, Sense::hover());
    }

    fn bom_act(&mut self, act: Act, bill: Option<&Rc<Bill>>) {
        match act {
            Act::Variant(p) => self.variant_picked(p),
            Act::Board(id) => self.bom.board = Some(id),
            Act::Export => self.bom_export_open(),
            Act::FillMpns => self.fill_mpns_open(),
            Act::PickPlace => self.pn_pick_place(),
            Act::Fix(fix, part) => self.bom_fix(fix, &part),
            Act::GoTo(part) => {
                self.show_part(&part, self.bom_board(), true);
            }
            Act::Select(i) => {
                let Some(l) = bill.and_then(|b| b.lines.get(i)) else { return };
                self.bom.line = l.parts.first().cloned();
                let board = self.bom_board();
                let items: Vec<_> = self.session.project.boards.get(board).into_iter().flat_map(|b| &b.components).filter(|c| l.parts.contains(&c.designator)).map(|c| coppercraft_engine::Sel::Board { board, id: c.id.0 }).collect();
                // Selecting changes nothing in the design, so it is not logged in Messages.
                let _ = self.session.run("edit.select", json!({"items": items}));
            }
        }
    }

    /// Open what puts a problem of `part` right.
    pub(super) fn bom_fix(&mut self, fix: Fix, part: &str) {
        let board = self.bom_board();
        match fix {
            Fix::UpdatePcb => self.open_eco(board),
            Fix::Variant => self.variants_open(Some(part)),
            Fix::Choose if self.show_part(part, board, true) => self.replace_ask(),
            Fix::Edit if self.show_part(part, board, true) => self.show_panel("view.panel.properties"),
            Fix::Choose | Fix::Edit => {}
        }
    }

    /// The Properties panel while the tab is in front: what the selected line says, in full.
    pub(super) fn bom_props(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Bill of Materials").strong());
        let bill = self.bom_bill().ok();
        let line = bill.as_ref().zip(self.bom.line.as_ref()).and_then(|(b, d)| Some((b, b.lines.iter().find(|l| l.parts.contains(d))?)));
        let Some((bill, line)) = line else {
            ui.add(egui::Label::new(RichText::new("Click a line of the BOM to see it here.").weak()).wrap());
            return;
        };
        for (name, value) in bill.columns.iter().zip(&line.cells).filter(|c| !c.1.is_empty()) {
            ui.add_space(4.0);
            ui.label(RichText::new(name).weak());
            ui.add(egui::Label::new(value).wrap());
        }
    }

    /// The columns of the tab, their order, and what makes two parts one line.
    fn bom_columns_window(&mut self, ctx: &egui::Context, bill: Option<&Rc<Bill>>) {
        if !self.bom.columns_open {
            return;
        }
        let (mut close, mut reset) = (false, false);
        let (cols, by) = (&mut self.bom.columns, &mut self.bom.group_by);
        let shown = Popup { id: "bom_columns", title: "BOM Columns", subtitle: "", size: Size::Medium }.show(ctx, |ui, part| match part {
            Part::Body => columns(ui, cols, by, bill.map_or(&[], |b| &b.available)),
            Part::Buttons => {
                close |= main_button(ui, "Close", true).clicked();
                reset |= button(ui, "Reset").on_hover_text("The columns the tab starts with").clicked();
            }
            Part::Status => {}
        });
        if reset {
            let first = State::default();
            (self.bom.columns, self.bom.group_by) = (first.columns, first.group_by);
        }
        self.bom.columns_open = !close && !shown.close && !shown.enter;
    }
}

/// "1 line with errors, 2 lines with warnings": lines, as a line can fail several checks, and the
/// parts that are on no line apart.
pub fn wrong(bill: &Bill) -> String {
    let (errors, warnings) = bill.wrong();
    let off = bill.failing("not_on_board");
    // Those are among the warnings `Bill::wrong` counts.
    let said: Vec<String> = [(errors, "line", "with errors"), (warnings - off, "line", "with warnings"), (off, "part", "not on the board")]
        .into_iter().filter(|s| s.0 > 0).map(|(n, what, how)| format!("{} {how}", count(n, what))).collect();
    if said.is_empty() { "No errors or warnings".into() } else { said.join(", ") }
}

/// The BOM Checks list; a click shows only the lines that fail one, a second click all of them again.
fn checks(ui: &mut Ui, bill: &Bill, picked: &mut Option<String>) {
    let t = Tokens::get();
    ui.horizontal(|ui| {
        ui.label(RichText::new("BOM Checks").strong());
        if !super::soon::shown() {
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = ui.available_rect_before_wrap();
            let wide = super::soon::pill(ui, r.right(), r.center().y);
            ui.add_space(wide + 6.0);
            ui.label(RichText::new("Report Mode...").color(t.text_dim)).on_hover_text("Choosing which checks are errors, warnings or left out is not built yet");
        });
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(6.0);
    let font = egui::TextStyle::Body.resolve(ui.style());
    for (i, (kind, title)) in CHECKS.iter().enumerate() {
        let n = bill.failing(kind);
        if n == 0 && i >= 6 {
            continue;
        }
        let error = bill.problems.iter().any(|p| p.kind == *kind && p.error);
        let (color, said) = if n == 0 { (t.form_success, "Clear".to_string()) } else { (if error { t.error } else { t.warning }, n.to_string()) };
        let on = picked.as_deref() == Some(kind);
        let said = ui.painter().layout_no_wrap(said, font.clone(), if n == 0 { t.text_dim } else { t.text });
        let w = ui.available_width();
        let name = ui.painter().layout(title.to_string(), font.clone(), t.text, w - 28.0 - said.size().x - 20.0);
        let (r, resp) = ui.allocate_exact_size(vec2(w, name.size().y + 12.0), Sense::click());
        if on || resp.hovered() {
            ui.painter().rect_filled(r, 4.0, if on { t.selected_bg } else { t.panel_header });
        }
        square(ui, pos2(r.left() + 14.0, r.center().y), color);
        ui.painter().galley(pos2(r.left() + 28.0, r.top() + 6.0), name, t.text);
        ui.painter().galley(pos2(r.right() - 8.0 - said.size().x, r.center().y - said.size().y / 2.0), said, t.text);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, *title));
        if resp.clicked() {
            *picked = (!on).then(|| kind.to_string());
        }
    }
    ui.spacing_mut().item_spacing.y = 8.0;
}

/// What is wrong with the selected line, or with the parts of the picked check that are on no line.
fn detail(ui: &mut Ui, bill: &Bill, selected: Option<usize>, check: Option<&str>, act: &mut Option<Act>) {
    let t = Tokens::get();
    let dim = |ui: &mut Ui, s: &str| ui.add(egui::Label::new(RichText::new(s).color(t.text_dim)).wrap());
    let line = selected.map(|i| &bill.lines[i]);
    let found = match (line, check) {
        (_, Some("not_on_board")) => {
            let parts = bill.problems.iter().find(|p| p.kind == "not_on_board").map(|p| p.parts.as_slice()).unwrap_or_default();
            say(bill, "not_on_board", parts, false).into_iter().collect()
        }
        (Some(l), _) => of_line(bill, l),
        _ => vec![],
    };
    let Some(first) = found.first() else {
        match line {
            None => dim(ui, "Click a line to see what is wrong with it."),
            Some(l) => {
                ui.label(RichText::new(named(&l.parts)).strong());
                dim(ui, if l.status == Status::NotFitted { "Not fitted, so this BOM does not buy it." } else { "Nothing to put right." })
            }
        };
        return;
    };
    let color = if first.error { t.error } else { t.warning };
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        square(ui, r.center(), color);
        ui.add(egui::Label::new(RichText::new(named(line.filter(|_| check != Some("not_on_board")).map_or(&first.parts, |l| &l.parts))).strong()).wrap());
    });
    for s in &found {
        ui.add(egui::Label::new(&s.text).wrap());
        dim(ui, &s.more);
    }
    ui.horizontal_wrapped(|ui| {
        let part = first.parts[0].clone();
        if main_button(ui, first.fix.label(), true).clicked() {
            *act = Some(Act::Fix(first.fix, part.clone()));
        }
        if button(ui, &format!("Go To {part}")).clicked() {
            *act = Some(Act::GoTo(part));
        }
    });
}

pub(super) fn columns(ui: &mut Ui, cols: &mut Vec<String>, by: &mut Vec<String>, available: &[String]) {
    ui.label("The columns of the table, first to last. Parts are one line when every column with Group By is the same.");
    let (mut swap, mut hide) = (None, None);
    let n = cols.len();
    egui::Grid::new("bom_columns").num_columns(5).show(ui, |ui| {
        for (i, name) in cols.iter().enumerate() {
            ui.label(name);
            // Each in a cell of its own, so the grid centres them on the row.
            if arrow_button(ui, i > 0, "\u{2191}", "Move up").clicked() {
                swap = Some((i, i - 1));
            }
            if arrow_button(ui, i + 1 < n, "\u{2193}", "Move down").clicked() {
                swap = Some((i, i + 1));
            }
            let mut on = by.contains(name);
            if ui.checkbox(&mut on, "Group By").changed() {
                if on { by.push(name.clone()) } else { by.retain(|g| g != name) }
            }
            if ui.add_enabled(n > 1, egui::Button::new("Hide")).clicked() {
                hide = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some((a, b)) = swap {
        cols.swap(a, b);
    }
    if let Some(i) = hide {
        cols.remove(i);
    }
    let hidden: Vec<&String> = available.iter().filter(|a| !cols.contains(a)).collect();
    if hidden.is_empty() {
        return;
    }
    ui.separator();
    ui.label("Click a column to show it");
    let mut add = None;
    ui.horizontal_wrapped(|ui| {
        for h in hidden {
            if ui.button(format!("+ {h}")).clicked() {
                add = Some(h.clone());
            }
        }
    });
    cols.extend(add);
}

