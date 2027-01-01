//! Properties for a schematic sheet with nothing selected (Altium's Document Options): the title
//! block, the paper, what every sheet shares, then folds for the grid, the Selection Filter, the
//! border and the sheet's parameters. Changes to the sheet are engine commands; the grid and
//! snapping are the editor's own preferences.

use super::panels::len_number;
use super::prop_rows::{self as rows, Shown};
use super::sch_filter::{self, OBJECTS};
use super::{Shell, prefs, props, sel_filter, viewcmds};
use coppercraft_model::frame::{self, Fields, Orientation, PAPERS};
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::TextFont;
use coppercraft_model::{Param, Project, sch};
use egui::Ui;
use serde_json::{Value, json};

/// The title block fields: label, field name, `sch.sheet.set` key.
const TITLE_BLOCK: [(&str, &str, &str); 7] = [
    ("Title", "Title", "title"),
    ("Number", "DocumentNumber", "number"),
    ("Revision", "Revision", "rev"),
    ("Date", "Date", "date"),
    ("Drawn by", "DrawnBy", "drawn_by"),
    ("Checked by", "CheckedBy", "checked_by"),
    ("Subtitle", "Subtitle", "subtitle"),
];

/// The Selection Filter's chips: the button of [`OBJECTS`] and what it is called here.
const CHIPS: [(usize, &str); OBJECTS.len()] = [(0, "Parts"), (1, "Wires"), (2, "Buses"), (5, "Net labels"), (8, "Power ports"), (7, "Ports"), (3, "Sheet symbols"), (4, "Sheet entries"), (9, "Text"), (10, "Drawings"), (6, "Parameters"), (11, "Other")];

const TEMPLATE: &str = "From template";

/// How high the Notes box grows before it scrolls: about eight lines.
const NOTES_HIGH: f32 = 150.0;

/// The commands the panel asked for this frame.
type Run = Vec<(&'static str, Value)>;

/// The folds under the sheet's details. Opening one folds the details away to make room, and
/// closing the last brings them back.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Folds {
    open: [bool; 5],
    details_shut: bool,
}

impl Folds {
    fn flip(&mut self, i: usize) {
        self.open[i] = !self.open[i];
        if self.open[i] {
            self.details_shut = true;
        } else if self.open == [false; 5] {
            self.details_shut = false;
        }
    }
}

const GRID: usize = 0;
const PICK: usize = 1;
const LOOK: usize = 2;
const PARAMS: usize = 3;
const SOON: usize = 4;

/// The active sheet as the panel shows it.
struct Sheet<'a> {
    project: &'a Project,
    index: usize,
    sheet: &'a sch::Sheet,
    /// The title block's own values, and those it falls back to.
    own: Fields,
    shown: Fields,
    mm: bool,
}

impl<'a> Sheet<'a> {
    fn of(project: &'a Project, index: usize, mm: bool) -> Option<Self> {
        let sheet = project.sheets.get(index)?;
        let mut own = Fields::default();
        for p in &sheet.params {
            own.set(&p.name, &p.value);
        }
        Some(Sheet { project, index, sheet, own, shown: Fields::of(project, index), mm })
    }

    fn set(&self, run: &mut Run, key: &str, value: impl Into<Value>) {
        run.push(("sch.sheet.set", json!({"sheet": self.index, key: value.into()})));
    }

    fn size_name(&self) -> &'static str {
        frame::paper_of(self.sheet.size).map_or("Custom", |p| p.label.split(" (").next().unwrap_or(p.label))
    }

    /// "A4, revision A": the details while they are folded away.
    fn summary(&self) -> String {
        match self.shown.get("Revision").filter(|r| !r.is_empty()) {
            Some(rev) => format!("{}, revision {rev}", self.size_name()),
            None => self.size_name().into(),
        }
    }

    fn template(&self) -> &str {
        if self.sheet.template.is_empty() { frame::DEFAULT } else { &self.sheet.template }
    }

    /// Whether this sheet's title block draws notes. Without a place for them there is no Notes
    /// box, and any the sheet has are listed with its parameters.
    fn draws_notes(&self) -> bool {
        let choices = frame::templates(self.project);
        frame::find(&choices, self.template()).or_else(|| frame::find(&choices, frame::DEFAULT)).is_some_and(|t| t.shows_notes())
    }

    /// The sheet's parameters without those the title block rows show.
    fn params(&self) -> Vec<&Param> {
        let notes = self.draws_notes();
        let in_title_block = |p: &Param| {
            let mut one = Fields::default();
            one.set(&p.name, "");
            TITLE_BLOCK.iter().any(|(_, field, _)| one.get(field).is_some()) || notes && frame::in_list(&p.name, "note")
        };
        self.sheet.params.iter().filter(|p| !in_title_block(p)).collect()
    }

    fn title_box(&self, ui: &mut Ui, i: usize, width: f32, run: &mut Run) {
        let (_, name, key) = TITLE_BLOCK[i];
        // The revision shown may come from the revision history.
        let hint = match self.shown.get(if key == "rev" { "CurrentRevision" } else { name }) {
            Some(h) if !h.is_empty() => h,
            _ if key == "number" => "Such as CC-0042",
            _ => "",
        };
        if let Some(v) = rows::field(ui, (self.index, key), width, Shown { value: self.own.get(name).unwrap_or(""), hint, unit: "" }) {
            self.set(run, key, json!(v));
        }
    }

    fn title_block(&self, ui: &mut Ui, run: &mut Run) {
        for i in [0, 6, 1, 2, 4, 5] {
            rows::row(ui, TITLE_BLOCK[i].0, "", |ui| {
                let all = ui.available_width();
                if i != 2 {
                    return self.title_box(ui, i, all, run);
                }
                // Revision and Date share a row.
                let rev = (all * 0.3).clamp(40.0, 64.0);
                self.title_box(ui, 2, rev, run);
                self.title_box(ui, 3, all - rev - 10.0, run);
            });
        }
    }

    /// This sheet's drawing notes, one a line; empty, it shows the project's.
    fn notes(&self, ui: &mut Ui, run: &mut Run) {
        if !self.draws_notes() {
            return;
        }
        let own = self.own.notes().join("\n");
        let inherited = self.shown.notes().join("\n");
        let hint = if inherited.is_empty() { "One note per line" } else { &inherited };
        rows::row(ui, "Notes", "Drawn in this sheet's title block, one note per line", |ui| {
            if let Some(text) = rows::lines_field(ui, (self.index, "notes"), Shown { value: &own, hint, unit: "" }, NOTES_HIGH) {
                let notes: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                // Blank lines alone are not a change, and would still be an undo step.
                if notes.join("\n") != own {
                    self.set(run, "notes", json!(notes));
                }
            }
        });
    }

    fn paper(&self, ui: &mut Ui, run: &mut Run) {
        let now = frame::paper_of(self.sheet.size);
        let orient = Orientation::of(self.sheet.size);
        rows::row(ui, "Size", "", |ui| {
            let all = ui.available_width();
            let turn = ((all - 10.0) * 0.465).clamp(84.0, 120.0);
            rows::dropdown(ui, all - turn - 10.0, self.size_name(), |ui| {
                for p in &PAPERS {
                    if ui.selectable_label(now.is_some_and(|q| q.name == p.name), p.label).clicked() {
                        run.push(("sch.sheet.set", json!({"sheet": self.index, "size": p.name, "orientation": orient.name()})));
                    }
                }
                // Custom: keep the shape but nudge the width off every standard paper, then edit it below.
                if ui.selectable_label(now.is_none(), "Custom").clicked() && now.is_some() {
                    self.set(run, "width", json!(self.sheet.size.x + 1_000_000));
                }
            });
            if let Some(o) = rows::segmented(ui, turn, orient, &[(Orientation::Landscape, "Wide", "Landscape"), (Orientation::Portrait, "Tall", "Portrait")]) {
                self.set(run, "orientation", json!(o.name()));
            }
        });
        if now.is_none() {
            for (label, key, v) in [("Width", "width", self.sheet.size.x), ("Height", "height", self.sheet.size.y)] {
                self.length(ui, (label, "", key), v, "", run);
            }
        }
        rows::row(ui, "Template", "", |ui| {
            rows::dropdown(ui, ui.available_width(), self.template(), |ui| {
                for t in frame::templates(self.project) {
                    if ui.selectable_label(t.name == self.template(), &t.name).clicked() && t.name != self.template() {
                        self.set(run, "template", json!(t.name));
                    }
                }
            });
        });
    }

    fn shared(&self, ui: &mut Ui, run: &mut Run) {
        rows::heading(ui, "Same on every sheet");
        let company = self.project.params.iter().find(|p| p.name.eq_ignore_ascii_case("company")).map_or("", |p| p.value.as_str());
        rows::row(ui, "Company", "", |ui| {
            if let Some(v) = rows::field(ui, "company", ui.available_width(), Shown { value: company, hint: "Your company", unit: "" }) {
                run.push(("sch.sheet.template.apply", json!({"company": v})));
            }
        });
        let choices = frame::templates(self.project);
        let default_logo = frame::find(&choices, self.template()).or_else(|| frame::find(&choices, frame::DEFAULT)).is_some_and(|t| t.has_logo());
        let own = !self.project.logo.is_empty() || self.project.logo_missing;
        rows::row(ui, "Logo", "", |ui| {
            ui.vertical(|ui| {
                if rows::button(ui, if own { "Replace image" } else { "Choose image" }, 14.0).on_hover_text("A PNG for the title block").clicked()
                    && let Some(path) = super::dialog::FileDialog::new().add_filter("PNG image", &["png"]).set_title("Company logo for title blocks").pick_file()
                {
                    run.push(("project.logo", json!({"path": path})));
                }
                if own && rows::button(ui, if default_logo { "Use default" } else { "Remove" }, 14.0).clicked() {
                    run.push(("project.logo", json!({"clear": true})));
                }
            });
        });
    }

    /// A length in the panel's units. Emptied, it goes back to the template's.
    fn length(&self, ui: &mut Ui, (label, tip, key): (&str, &str, &str), now: Coord, hint: &str, run: &mut Run) {
        let value = if now == 0 { String::new() } else { len_number(now, self.mm) };
        rows::row(ui, label, tip, |ui| {
            if let Some(t) = rows::field(ui, (self.index, key), ui.available_width(), Shown { value: &value, hint, unit: unit(self.mm) }) {
                self.set(run, key, if t.trim().is_empty() { json!(0) } else { json!(super::panels::with_unit(&t, self.mm)) });
            }
        });
    }

    /// Nothing about the border, colours or font differs from the template.
    fn is_plain(&self) -> bool {
        self.sheet.frame.is_default() && self.sheet.system_font.face.is_default()
    }

    fn look(&self, ui: &mut Ui, run: &mut Run) {
        let f = &self.sheet.frame;
        for (label, tip, key, on) in [("Show border", "The lines around the sheet", "show_border", !f.hide_border), ("Show zones", "The numbers and letters around the border (Show Reference Zones)", "show_zones", !f.hide_zones)] {
            if let Some(on) = rows::toggle(ui, label, tip, on) {
                self.set(run, key, json!(on));
            }
        }
        for (label, tip, key, v) in [("Zones across", "X Region Count", "x_zones", f.x_zones), ("Zones down", "Y Region Count", "y_zones", f.y_zones)] {
            rows::row(ui, label, tip, |ui| {
                let value = if v > 0 { v.to_string() } else { String::new() };
                if let Some(t) = rows::field(ui, (self.index, key), ui.available_width(), Shown { value: &value, hint: TEMPLATE, unit: "" }) {
                    // What is not a number goes to the command as typed, and it says what is wrong.
                    let t = t.trim();
                    self.set(run, key, if t.is_empty() { json!(0) } else { t.parse::<u32>().map_or(json!(t), |n| json!(n)) });
                }
            });
        }
        self.length(ui, ("Margin", "Margin Width", "margin"), f.margin, TEMPLATE, run);
        for (label, tip, key, colour, hint) in [("Border", "Border color, as #RRGGBB", "border_color", f.border_color, TEMPLATE), ("Paper", "Sheet color, as #RRGGBB", "sheet_color", f.sheet_color, "Usual paper")] {
            rows::row(ui, label, tip, |ui| {
                let value = colour.map_or(String::new(), |c| format!("#{c:06X}"));
                if let Some(t) = rows::field(ui, (self.index, key), ui.available_width(), Shown { value: &value, hint, unit: "" }) {
                    self.set(run, key, if t.trim().is_empty() { Value::Null } else { json!(t.trim()) });
                }
            });
        }
        let family = match &self.sheet.system_font.face {
            TextFont::TrueType { family, .. } => Some(family.as_str()),
            _ => None,
        };
        rows::row(ui, "Font", "Document Font", |ui| {
            rows::dropdown(ui, ui.available_width(), family.unwrap_or("Default"), |ui| {
                if ui.selectable_label(family.is_none(), "Default").on_hover_text("The schematic's stroke look on screen").clicked() {
                    self.set(run, "font", json!("stroke"));
                }
                for f in coppercraft_gerber::ttf::FAMILIES {
                    if ui.selectable_label(family.is_some_and(|n| n.eq_ignore_ascii_case(f)), f).clicked() {
                        self.set(run, "font", json!(f));
                    }
                }
            });
        });
    }

    /// The sheet's own parameters: change a value, remove one, or add one.
    fn parameters(&self, ui: &mut Ui, run: &mut Run) {
        for p in self.params() {
            rows::row(ui, &p.name, &p.name, |ui| {
                let width = (ui.available_width() - 78.0).max(40.0);
                if let Some(v) = rows::field(ui, (self.index, "param", &p.name), width, Shown { value: &p.value, ..Default::default() }) {
                    self.set(run, "params", json!([{"name": p.name, "value": v}]));
                }
                if rows::button(ui, "Remove", 13.0).clicked() {
                    self.set(run, "remove_params", json!([p.name]));
                }
            });
        }
        let id = egui::Id::unique(("sheet-param-new", self.index));
        let mut name = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
        ui.horizontal(|ui| {
            let size = egui::vec2((ui.available_width() - 62.0).max(40.0), 34.0);
            let focused = ui.memory(|m| m.has_focus(id.with("edit")));
            ui.add_sized(size, rows::text_box(ui, &mut name, "New parameter", focused, false).id(id.with("edit")).desired_width(size.x - 20.0));
            if ui.add_enabled_ui(!name.trim().is_empty(), |ui| rows::button(ui, "Add", 14.0)).inner.clicked() {
                self.set(run, "params", json!([{"name": name.trim(), "value": ""}]));
                name.clear();
            }
        });
        ui.data_mut(|d| d.insert_temp(id, name));
    }
}

fn unit(mm: bool) -> &'static str {
    if mm { "mm" } else { "mil" }
}

/// What the Selection Filter `f` lets through, in a few words.
fn picks(f: u16) -> String {
    match f.count_ones() as usize {
        0 => "Nothing".into(),
        n if n == OBJECTS.len() => "Everything".into(),
        n => format!("{n} of {}", OBJECTS.len()),
    }
}

impl Shell {
    /// Whether Properties has only the sheet to show: no tool in hand and nothing selected.
    pub(super) fn sheet_idle(&self) -> bool {
        self.sheet_index().is_some() && self.session.selection.is_empty() && !self.tool_active() && self.st.tool.is_none() && self.selected_sheet_entry().is_none() && !self.has_picked_text()
    }

    /// The sheet's Properties.
    pub(super) fn sheet_panel(&mut self, ui: &mut Ui) {
        // Shown while nothing is selected: a package waiting for its pinout goes with the selection.
        self.pn.generic_pick = None;
        let mut run: Run = vec![];
        rows::body(ui, |ui| self.sheet_rows(ui, &mut run));
        for (id, params) in run {
            self.engine(id, params);
        }
    }

    fn sheet_rows(&mut self, ui: &mut Ui, run: &mut Run) {
        let Some(index) = self.sheet_index() else { return };
        let mm = self.units_mm;
        let id = egui::Id::unique("sheet-panel-folds");
        let was = ui.data(|d| d.get_temp::<Folds>(id)).unwrap_or_default();
        let mut folds = was;
        {
            let Some(s) = Sheet::of(&self.session.project, index, mm) else { return };
            let copy = (!was.details_shut).then_some(("Copy to all sheets", "Give every sheet this size, orientation and template"));
            if rows::header(ui, &s.sheet.name, "Nothing selected", copy) {
                let size = frame::paper_of(s.sheet.size).map_or(Value::Null, |p| json!(p.name));
                run.push(("sch.sheet.template.apply", json!({"template": s.template(), "size": size, "orientation": Orientation::of(s.sheet.size).name()})));
            }
            if was.details_shut {
                if rows::fold(ui, "Sheet details", &s.summary(), false).clicked() {
                    folds.details_shut = false;
                }
            } else {
                rows::section(ui, |ui| {
                    s.title_block(ui, run);
                    s.notes(ui, run);
                });
                rows::section(ui, |ui| s.paper(ui, run));
                rows::section(ui, |ui| s.shared(ui, run));
            }
        }
        let grid = format!("{} {}", len_number(prefs::sheet_grid(), mm), unit(mm));
        if rows::fold(ui, "Grid and snapping", &grid, was.open[GRID]).clicked() {
            folds.flip(GRID);
        }
        if was.open[GRID] {
            rows::fold_body(ui, |ui| self.sheet_grid_rows(ui));
        }
        self.sheet_pick_rows(ui, was.open[PICK], &mut folds);
        let Some(s) = Sheet::of(&self.session.project, index, mm) else { return };
        if rows::fold(ui, "Border, colors and font", if s.is_plain() { TEMPLATE } else { "Changed" }, was.open[LOOK]).clicked() {
            folds.flip(LOOK);
        }
        if was.open[LOOK] {
            rows::fold_body(ui, |ui| s.look(ui, run));
        }
        if rows::fold(ui, "Parameters", &s.params().len().to_string(), was.open[PARAMS]).clicked() {
            folds.flip(PARAMS);
        }
        if was.open[PARAMS] {
            rows::fold_body(ui, |ui| s.parameters(ui, run));
        }
        let soon = props::soon_count("sch.document");
        if soon > 0 && rows::fold(ui, "Coming soon", &soon.to_string(), was.open[SOON]).clicked() {
            folds.flip(SOON);
        }
        if soon > 0 && was.open[SOON] {
            rows::fold_body(ui, |ui| props::coming_soon_rows(ui, "sch.document"));
        }
        if folds != was {
            ui.data_mut(|d| d.insert_temp(id, folds));
            ui.ctx().request_repaint();
        }
    }

    fn sheet_pick_rows(&mut self, ui: &mut Ui, open: bool, folds: &mut Folds) {
        let f = sch_filter::filter();
        let r = rows::fold(ui, "What you can select", &picks(f), open);
        let every = f == sch_filter::ALL;
        if open && rows::fold_link(ui, &r, if every { "Select none" } else { "Select all" }) {
            sch_filter::set_filter(if every { 0 } else { sch_filter::ALL });
        } else if r.clicked() {
            folds.flip(PICK);
        }
        if !open {
            return;
        }
        rows::fold_body(ui, |ui| {
            if let Some(f) = sel_filter::chips(ui, CHIPS.into_iter(), "Whether clicks and box selection pick", f) {
                sch_filter::set_filter(f);
            }
        });
    }

    /// Units, the grid and what points snap to: editor preferences, not part of the design.
    fn sheet_grid_rows(&mut self, ui: &mut Ui) {
        let mm = self.units_mm;
        let mut saved = Ok(());
        if let Some(mm) = rows::row(ui, "Units", "", |ui| rows::segmented(ui, ui.available_width(), mm, &[(true, "mm", "Millimetres"), (false, "mil", "Thousandths of an inch")])) {
            self.units_mm = mm;
            saved = prefs::set_units(mm);
        }
        if let Some(nm) = self.step_row(ui, "Grid", "Snap Grid", prefs::sheet_grid(), prefs::SHEET_STEPS) {
            self.vw_set_grid(nm);
        }
        if let Some(on) = rows::toggle(ui, "Show grid", "Draw the grid lines on sheets (Visible Grid)", prefs::sheet_grid_visible()) {
            saved = prefs::set_sheet_grid_visible(on);
        }
        if let Some(on) = rows::toggle(ui, "Snap to grid", "Points land on the snap grid", viewcmds::sheet_snap_on()) {
            viewcmds::set_sheet_snap(on);
        }
        if let Some(on) = rows::toggle(ui, "Snap to pins and wires", "Jump onto a nearby pin end, wire or port (Objects hotspots)", prefs::elec_range() > 0) {
            saved = prefs::set_elec_grid(on);
        }
        if let Some(nm) = self.step_row(ui, "Snap within", "Snap Distance", prefs::elec_range_setting(), prefs::SHEET_STEPS) {
            saved = prefs::set_elec_range(nm);
        }
        if let Some(on) = rows::toggle(ui, "Snap to guides", "Jump onto the sheet's guide lines (add one with sch.guide.add)", self.ssnap.guides) {
            self.ssnap.guides = on;
        }
        if let Some(on) = rows::toggle(ui, "Snap to axes", "Line up with the centres, edges and equal gaps of nearby objects, shown by thin lines. Parts and wires stay on the grid", self.ssnap.axes) {
            self.ssnap.axes = on;
        }
        if let Err(e) = saved {
            self.messages.push(e);
        }
    }

    /// A length of the editor. What cannot be one is refused in Messages and changes nothing.
    pub(super) fn step_row(&mut self, ui: &mut Ui, label: &str, tip: &str, now: Coord, range: std::ops::RangeInclusive<Coord>) -> Option<Coord> {
        let mm = self.units_mm;
        let typed = rows::row(ui, label, tip, |ui| rows::field(ui, ("sheet-step", label), ui.available_width(), Shown { value: &len_number(now, mm), hint: "", unit: unit(mm) }))?;
        let nm = self.pn_parse(&typed).filter(|nm| range.contains(nm));
        if nm.is_none() {
            self.messages.push(format!("{label}: \"{typed}\" is not a length from {}mm to {}mm. Type one such as 25mil or 0.5mm.", *range.start() as f64 / 1e6, *range.end() as f64 / 1e6));
        }
        nm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(shell: &mut Shell, width: f32) -> Vec<String> {
        fn texts(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 1400.0))), ..Default::default() };
        let mut out = vec![];
        let mut frame = ctx.run_ui(input, |ui| shell.sheet_panel(ui));
        frame.textures_delta.clear();
        frame.shapes.iter().for_each(|s| texts(&s.shape, &mut out));
        out
    }

    #[test]
    fn opening_a_fold_makes_room_and_closing_the_last_brings_the_details_back() {
        let mut f = Folds::default();
        f.flip(GRID);
        f.flip(PICK);
        assert!(f.details_shut);
        f.flip(GRID);
        assert!(f.details_shut, "one is still open");
        f.flip(PICK);
        assert_eq!(f, Folds::default());
    }

    #[test]
    fn every_selection_filter_button_has_one_chip() {
        let mut seen: Vec<usize> = CHIPS.iter().map(|c| c.0).collect();
        seen.sort();
        assert_eq!(seen, (0..OBJECTS.len()).collect::<Vec<_>>());
        assert_eq!((picks(sch_filter::ALL), picks(0), picks(0b101)), ("Everything".to_string(), "Nothing".to_string(), "2 of 12".to_string()));
    }

    fn power_shell(ctx: &egui::Context) -> Shell {
        let mut shell = Shell::new(ctx, None);
        shell.engine("sch.sheet.add", json!({"name": "Power"}));
        let index = shell.session.project.sheets.len() - 1;
        let key = shell.doc_key(crate::shell::DocKind::Schematic, crate::shell::Page::Design(index)).unwrap();
        shell.docs = vec![super::super::Doc::new(key, "Power".into(), crate::shell::DocKind::Schematic, crate::shell::Page::Design(index))];
        shell.active = 0;
        shell
    }

    /// One frame of the panel, with the keyboard first put in the field called `focus`.
    fn typed(ctx: &egui::Context, shell: &mut Shell, focus: Option<&str>, events: Vec<egui::Event>) {
        let index = shell.sheet_index().unwrap();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 1400.0))), events, focused: true, ..Default::default() };
        let mut frame = ctx.run_ui(input, |ui| {
            if let Some(name) = focus {
                rows::focus_field(ui, (index, name));
            }
            shell.sheet_panel(ui);
        });
        frame.textures_delta.clear();
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }

    /// Type `lines` over what the Notes box holds, then `leave` it.
    fn write_notes(ctx: &egui::Context, shell: &mut Shell, lines: &[&str], leave: Option<egui::Event>) {
        typed(ctx, shell, Some("notes"), vec![]);
        let all = egui::Modifiers::COMMAND;
        let mut events = vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: all }, key(egui::Key::Backspace)];
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                events.push(key(egui::Key::Enter));
            }
            events.push(egui::Event::Text((*line).into()));
        }
        typed(ctx, shell, None, events);
        match leave {
            Some(event) => typed(ctx, shell, None, vec![event]),
            None => typed(ctx, shell, Some("title"), vec![]),
        }
        typed(ctx, shell, None, vec![]);
    }

    fn own_notes(shell: &Shell) -> Vec<(String, String)> {
        let sheet = &shell.session.project.sheets[shell.sheet_index().unwrap()];
        sheet.params.iter().filter(|p| frame::in_list(&p.name, "note")).map(|p| (p.name.clone(), p.value.clone())).collect()
    }

    #[test]
    fn typed_notes_are_one_undo_step_and_clearing_them_brings_back_the_projects() {
        let ctx = egui::Context::default();
        let mut shell = power_shell(&ctx);
        shell.engine("sch.sheet.template.apply", json!({"notes": ["For every sheet", "And this"]}));
        let steps = |shell: &Shell| shell.session.history().0.len();
        let before = steps(&shell);
        let note = |n: usize, v: &str| (format!("Note{n}"), v.to_string());

        write_notes(&ctx, &mut shell, &["First", "", "Second"], None);
        assert_eq!(own_notes(&shell), [note(1, "First"), note(2, "Second")]);
        assert_eq!(steps(&shell), before + 1);
        let index = shell.sheet_index().unwrap();
        assert_eq!(Fields::of(&shell.session.project, index).notes(), ["First", "Second"], "none of the project's");
        assert!(Sheet::of(&shell.session.project, index, false).unwrap().params().is_empty(), "not listed again as parameters");
        shell.engine("edit.undo", json!({}));
        assert!(own_notes(&shell).is_empty(), "one undo takes both lines back");

        write_notes(&ctx, &mut shell, &["Dropped"], Some(key(egui::Key::Escape)));
        assert!(own_notes(&shell).is_empty(), "Esc drops what was typed");
        let before = steps(&shell);
        write_notes(&ctx, &mut shell, &["", ""], None);
        assert_eq!(steps(&shell), before, "blank lines alone change nothing");

        write_notes(&ctx, &mut shell, &["Only here"], None);
        write_notes(&ctx, &mut shell, &[], None);
        assert!(own_notes(&shell).is_empty());
        assert_eq!(Fields::of(&shell.session.project, index).notes(), ["For every sheet", "And this"]);

        // A template with no place for notes has no box, and lists what the sheet already has.
        shell.engine("sch.sheet.set", json!({"sheet": index, "template": "Standard", "notes": ["Kept"]}));
        let text = drawn(&mut shell, 320.0);
        assert!(!text.iter().any(|t| t == "Notes"), "{text:?}");
        let s = Sheet::of(&shell.session.project, index, false).unwrap();
        assert_eq!(s.params().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Note1"]);
        shell.engine("sch.sheet.set", json!({"sheet": index, "template": "Column"}));
        assert!(drawn(&mut shell, 320.0).iter().any(|t| t == "Notes"));
    }

    #[test]
    fn cancelling_keeps_existing_notes_and_redo_brings_back_an_undone_edit() {
        let ctx = egui::Context::default();
        let mut shell = power_shell(&ctx);
        let index = shell.sheet_index().unwrap();
        shell.engine("sch.sheet.set", json!({"sheet": index, "notes": ["Keep one", "Keep two"]}));
        shell.engine("sch.sheet.template.apply", json!({"notes": ["For every sheet"]}));
        let steps = |shell: &Shell| shell.session.history().0.len();
        let note = |n: usize, v: &str| (format!("Note{n}"), v.to_string());
        let kept = [note(1, "Keep one"), note(2, "Keep two")];
        let before = steps(&shell);

        write_notes(&ctx, &mut shell, &["Dropped"], Some(key(egui::Key::Escape)));
        assert_eq!(own_notes(&shell), kept, "Esc keeps the sheet's notes");
        assert_eq!(steps(&shell), before, "cancelling changes nothing");

        write_notes(&ctx, &mut shell, &["", "Keep one", "  ", "\t", "Keep two", ""], None);
        assert_eq!(own_notes(&shell), kept, "blank lines and whitespace-only lines do not change the list");
        assert_eq!(steps(&shell), before, "nor make an undo step");

        write_notes(&ctx, &mut shell, &["Keep one", "Keep two", "Third"], None);
        assert_eq!(own_notes(&shell), [note(1, "Keep one"), note(2, "Keep two"), note(3, "Third")]);
        assert_eq!(steps(&shell), before + 1);
        shell.engine("edit.undo", json!({}));
        assert_eq!(own_notes(&shell), kept);
        assert_eq!(Fields::of(&shell.session.project, index).notes(), ["Keep one", "Keep two"]);
        shell.engine("edit.redo", json!({}));
        assert_eq!(own_notes(&shell), [note(1, "Keep one"), note(2, "Keep two"), note(3, "Third")]);

        write_notes(&ctx, &mut shell, &["  ", "\t"], None);
        assert!(own_notes(&shell).is_empty(), "whitespace-only text clears the sheet's notes");
        assert_eq!(steps(&shell), before + 2);
        assert_eq!(Fields::of(&shell.session.project, index).notes(), ["For every sheet"]);
        shell.engine("edit.undo", json!({}));
        assert_eq!(own_notes(&shell), [note(1, "Keep one"), note(2, "Keep two"), note(3, "Third")], "undo restores the cleared notes");
        assert_eq!(Fields::of(&shell.session.project, index).notes(), ["Keep one", "Keep two", "Third"]);
    }

    #[test]
    fn the_panel_summarises_the_sheet_and_title_block_values_are_not_parameters() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.engine("sch.sheet.add", json!({"name": "Power", "size": "A4"}));
        let index = shell.session.project.sheets.len() - 1;
        shell.engine("sch.sheet.set", json!({"sheet": index, "rev": "B", "params": [{"name": "Assembly", "value": "yes"}]}));
        let s = Sheet::of(&shell.session.project, index, false).unwrap();
        assert_eq!(s.summary(), "A4, revision B");
        assert_eq!(s.params().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Assembly"]);
        assert!(s.is_plain());
        shell.engine("sch.sheet.set", json!({"sheet": index, "margin": "10mm"}));
        assert!(!Sheet::of(&shell.session.project, index, false).unwrap().is_plain());
        let key = shell.doc_key(crate::shell::DocKind::Schematic, crate::shell::Page::Design(index)).unwrap();
        shell.docs = vec![super::super::Doc::new(key, "Power".into(), crate::shell::DocKind::Schematic, crate::shell::Page::Design(index))];
        shell.active = 0;
        for width in [180.0, 280.0, 360.0] {
            let text = drawn(&mut shell, width);
            for want in ["Power", "Nothing selected", "Title", "Same on every sheet", "Coming soon"] {
                assert!(text.iter().any(|t| t == want), "{want} at {width}: {text:?}");
            }
        }
    }
}
