//! The Reports menu (Bill of Materials, Component Cross Reference, Report Project Hierarchy and
//! Measure Distance on a sheet or board), Project > Variants, the toolbar's active variant and the
//! marks on not-fitted parts. Every change goes through a project.variant command.

use super::dialog::{Kept, Part, Popup, Size, button};
use super::Shell;
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use egui::{Color32, FontId, Stroke, vec2};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct State {
    xref: bool,
    /// View > Show Variants off: the editors draw every part as fitted.
    pub hide_variants: bool,
    hierarchy: Option<String>,
    /// The rows of Component Cross Reference, with the edit count they were worked out at.
    rows: Option<(u64, Value)>,
    pub marks: super::variant_marks::Marks,
    /// Measure Distance: the first point, and the second once it is clicked.
    pub measure: Option<(Option<Point>, Option<Point>)>,
    /// The document Measure Distance was started on: turning to another one ends it.
    measure_doc: Option<(super::DocKind, super::Page)>,
    /// Design > Templates: the sheet template picker is open.
    templates: bool,
    /// What it lists, by edits and project.
    template_list: Kept<(u64, u64), Value>,
}

fn text(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })
}

fn table(ui: &mut egui::Ui, id: &str, v: &Value) {
    let columns: Vec<String> = v["columns"].as_array().into_iter().flatten().map(text).collect();
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new(id).striped(true).num_columns(columns.len()).spacing(vec2(14.0, 3.0)).show(ui, |ui| {
            for c in &columns {
                ui.strong(c);
            }
            ui.end_row();
            for r in v["rows"].as_array().into_iter().flatten() {
                for c in r.as_array().into_iter().flatten() {
                    let t = text(c);
                    if t == "no" { ui.colored_label(Color32::from_rgb(0xD0, 0x50, 0x40), t) } else { ui.label(t) };
                }
                ui.end_row();
            }
        });
    });
}

/// What was picked in a [`variant_choice`].
pub enum VariantPick {
    /// The base design is `None`.
    Named(Option<String>),
    /// Variant Management.
    Manage,
}

/// The project's variants as a drop-down with `now` picked, and with `manage` the way to change them.
pub fn variant_choice(ui: &mut egui::Ui, id: &str, project: &coppercraft_model::Project, now: Option<&str>, manage: bool) -> Option<VariantPick> {
    let mut pick = None;
    let width = ui.spacing().combo_width.max(150.0);
    egui::ComboBox::from_id_salt(id).selected_text(now.unwrap_or("[No Variations]")).width(width).truncate().show_ui(ui, |ui| {
        if ui.selectable_label(now.is_none(), "[No Variations]").on_hover_text("The base design: every part fitted").clicked() {
            pick = Some(VariantPick::Named(None));
        }
        for v in &project.variants {
            if ui.selectable_label(now == Some(v.name.as_str()), &v.name).clicked() {
                pick = Some(VariantPick::Named(Some(v.name.clone())));
            }
        }
        if manage {
            ui.separator();
            if ui.button("Variants...").clicked() {
                pick = Some(VariantPick::Manage);
            }
        }
    });
    pick
}

impl Shell {
    /// Commands this file owns; false for anything else.
    pub(super) fn reports_command(&mut self, command: &str) -> bool {
        if self.rep.measure.is_some() && matches!(command, "window.next_document" | "window.previous_document") {
            (self.rep.measure, self.rep.measure_doc) = (None, None);
        }
        match command {
            "view.show_variants" => {
                self.rep.hide_variants = !self.rep.hide_variants;
                self.messages.push(format!("Show Variants {}", if self.rep.hide_variants { "off: every part is drawn as fitted" } else { "on: the active variant is drawn as built, with parts it does not fit crossed out" }));
            }
            "edit.make_excluded_from_variants" => {
                let p = &self.session.project;
                let mut ds: Vec<String> = self.session.selection.iter().filter_map(|s| match *s {
                    coppercraft_engine::Sel::Sheet { sheet, id } => p.sheets.get(sheet)?.items.iter().find(|i| i.id.0 == id).and_then(|i| match &i.kind {
                        coppercraft_model::sch::Kind::Component(c) => Some(c.designator.clone()),
                        _ => None,
                    }),
                    coppercraft_engine::Sel::Board { board, id } | coppercraft_engine::Sel::Part { board, id, .. } => p.boards.get(board)?.components.iter().find(|c| c.id.0 == id).map(|c| c.designator.clone()),
                }).collect();
                let mut seen = std::collections::BTreeSet::new();
                ds.retain(|d| seen.insert(d.clone()));
                if ds.is_empty() {
                    self.messages.push("Make Excluded From Variants: select the parts every variant fits first".into());
                } else if let Some(r) = self.engine("project.variant.exclude", json!({"designators": ds})) {
                    self.messages.push(format!("{} fitted in every variant", ds.join(", ")) + &r["changed"].as_array().filter(|c| !c.is_empty()).map_or(String::new(), |c| format!(" (changed {})", c.iter().map(text).collect::<Vec<_>>().join(", "))));
                }
            }
            // Design > Templates, as Altium's, on the sheet templates (border and title block).
            "sch.design.template.general_template" | "sch.design.template.set_template_file_name" => self.rep.templates = true,
            "sch.design.template.update_template" | "sch.design.template.remove_current_template" | "sch.design.template.remove_template" => {
                let Some(si) = self.sheet_index() else {
                    self.messages.push("Templates work on a schematic: open a sheet first".into());
                    return true;
                };
                let current = self.session.project.sheets[si].template.clone();
                let (id, params) = match command {
                    "sch.design.template.update_template" => ("sch.sheet.template.apply", json!({"template": if current.is_empty() { coppercraft_model::frame::DEFAULT } else { current.as_str() }})),
                    "sch.design.template.remove_current_template" => ("sch.sheet.set", json!({"sheet": si, "template": "None"})),
                    _ => ("sch.sheet.template.apply", json!({"template": "None"})),
                };
                self.engine(id, params);
            }
            "reports.component_cross_reference" => self.rep.xref = true,
            "reports.report_project_hierarchy" => match self.session.run("reports.report_project_hierarchy", json!({})) {
                Ok(v) => self.rep.hierarchy = Some(text(&v["text"])),
                Err(e) => self.messages.push(format!("Report Project Hierarchy: {e}")),
            },
            "project.variants" | "pcb.design.variants" | "reports.project_variants" => {
                self.variants_open(None);
            }
            "reports.measure_distance" | "pcb.reports.measure_distance" if self.sheet_index().is_some() || self.board_index().is_some() => {
                self.rep.measure = Some((None, None));
                self.rep.measure_doc = self.active_doc();
                self.messages.push("Measure Distance: click the first point, then the second (Esc ends)".into());
            }
            "reports.measure_distance" | "pcb.reports.measure_distance" => self.messages.push("Measure Distance works on a schematic or a board: open one first".into()),
            "app.cancel" if self.rep.measure.is_some() => (self.rep.measure, self.rep.measure_doc) = (None, None),
            _ => return false,
        }
        true
    }

    /// The status bar's name for a mode this file runs, which takes over from the tool's.
    pub(super) fn mode_name(&self) -> Option<&'static str> {
        self.rep.measure.filter(|_| self.rep.measure_doc.is_none_or(|d| Some(d) == self.active_doc())).map(|_| "Measure Distance")
    }

    /// The open document's kind and page, or None on Home.
    fn active_doc(&self) -> Option<(super::DocKind, super::Page)> {
        self.docs.get(self.active).map(|d| (d.kind, d.page))
    }

    /// Whether Measure Distance is in hand on the document it was started on; turning to another
    /// one ends it.
    fn measure_ready(&mut self) -> bool {
        if self.rep.measure.is_none() {
            return false;
        }
        if self.rep.measure_doc.is_some_and(|doc| Some(doc) != self.active_doc()) {
            (self.rep.measure, self.rep.measure_doc) = (None, None);
            return false;
        }
        true
    }

    /// A click while measuring: the first point, then the second (which reports the distance),
    /// then a new first point.
    pub(super) fn measure_click(&mut self, raw: Point, tol: Coord) -> bool {
        if !self.measure_ready() {
            return false;
        }
        let Some((a, b)) = self.rep.measure else { return false };
        if self.board_index().is_none() && self.sheet_index().is_none() {
            (self.rep.measure, self.rep.measure_doc) = (None, None);
            return false;
        }
        let at = self.measure_snap(raw, tol).0;
        match (a, b) {
            (Some(a), None) => {
                self.rep.measure = Some((Some(a), Some(at)));
                if let Ok(v) = self.session.run("reports.measure_distance", json!({"a": [a.x, a.y], "b": [at.x, at.y]})) {
                    let f = |k: &str| v[k].as_f64().unwrap_or(0.0);
                    self.messages.push(format!(
                        "Measure Distance: {:.3}mm ({:.1}mil), X {:.3}mm ({:.1}mil), Y {:.3}mm ({:.1}mil)",
                        f("distance_mm"), f("distance_mil"), f("dx_mm"), f("dx_mil"), f("dy_mm"), f("dy_mil")
                    ));
                }
            }
            _ => self.rep.measure = Some((Some(at), None)),
        }
        true
    }

    /// Where a measuring point goes for a raw cursor point, and what it snapped to: an object
    /// (Snap To Objects), else the grid as the placement tools have it.
    pub(super) fn measure_snap(&self, raw: Point, tol: Coord) -> (Point, Option<String>) {
        if self.sheet_index().is_some() {
            return self.sch_measure_point(raw);
        }
        let Some(b) = self.board_index().and_then(|i| self.session.project.boards.get(i)) else { return (raw, None) };
        let o = super::board_props::snap();
        let seen = |l| self.can_pick(l);
        match super::measure_snap::find(b, raw, tol, &o, self.layers.get(self.active_layer).map(|l| l.id), &seen) {
            Some(hit) => (hit.at, Some(hit.what)),
            None => (o.free(raw, super::prefs::board_grid()), None),
        }
    }

    /// Both measured points, once both are clicked.
    #[cfg(test)]
    pub(super) fn measured(&self) -> Option<(Point, Point)> {
        match self.rep.measure {
            Some((Some(a), Some(b))) => Some((a, b)),
            _ => None,
        }
    }

    /// The Measure Distance tool on the canvas. Returns true while it is active.
    pub(super) fn measure_frame(&mut self, resp: &egui::Response, p: &egui::Painter, xf: view::Xf) -> bool {
        if !self.measure_ready() {
            return false;
        }
        let raw = self.dev.cursor.or_else(|| resp.hover_pos().map(|s| xf.world(s)));
        let tol = (super::tools::PICK_PX / xf.zoom * view::NM_PER_MIL) as Coord;
        self.canvas_drag(resp, &xf, raw, tol);
        if self.right_clicked(resp) {
            (self.rep.measure, self.rep.measure_doc) = (None, None);
            return true;
        }
        if resp.clicked()
            && let Some(raw) = raw
        {
            self.measure_click(raw, tol);
        }
        let ink = Color32::from_rgb(0xFF, 0xE0, 0x40);
        // What the next click would take, marked and named beside the cursor.
        let next = raw.map(|r| self.measure_snap(r, tol));
        if let Some((at, Some(what))) = &next {
            let q = xf.p(*at);
            super::sch_snap::draw_marker(p, q, 7.0);
            let g = p.layout_no_wrap(what.clone(), FontId::proportional(12.0), ink);
            let at = q + vec2(10.0, 10.0);
            p.rect_filled(egui::Rect::from_min_size(at - vec2(3.0, 2.0), g.size() + vec2(6.0, 4.0)), 3.0, Color32::from_black_alpha(200));
            p.galley(at, g, ink);
        }
        let Some((Some(a), b)) = self.rep.measure else { return true };
        let Some(b) = b.or(next.map(|n| n.0)) else { return true };
        let (pa, pb) = (xf.p(a), xf.p(b));
        let line = Stroke::new(1.5, self.canvas_ink(ink));
        p.line_segment([pa, pb], line);
        for q in [pa, pb] {
            p.circle_stroke(q, 4.0, line);
        }
        let (dx, dy) = ((b.x - a.x) as f64 / 1e6, (b.y - a.y) as f64 / 1e6);
        let d = dx.hypot(dy);
        let label = format!("{d:.3}mm ({:.1}mil)\nX {dx:.3}mm  Y {dy:.3}mm", d / 0.0254);
        let at = pa + (pb - pa) / 2.0 + vec2(8.0, -8.0);
        let g = p.layout_no_wrap(label, FontId::monospace(12.0), ink);
        p.rect_filled(egui::Rect::from_min_size(at - vec2(3.0, g.size().y + 3.0), g.size() + vec2(6.0, 6.0)), 3.0, Color32::from_black_alpha(200));
        p.galley(at - vec2(0.0, g.size().y), g, ink);
        true
    }

    /// The toolbar's variant chooser, at the right of the document tabs.
    pub(super) fn variant_combo(&mut self, ui: &mut egui::Ui) {
        let p = &self.session.project;
        let pick = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let pick = variant_choice(ui, "active_variant", p, p.active_variant().map(|v| v.name.as_str()), true);
            ui.weak("Variant");
            pick
        });
        if let Some(pick) = pick.inner {
            self.variant_picked(pick);
        }
    }

    /// Make the picked variant the project's active one, or open Variant Management.
    pub(super) fn variant_picked(&mut self, pick: VariantPick) {
        match pick {
            VariantPick::Manage => {
                self.reports_command("project.variants");
            }
            VariantPick::Named(n) if n.as_deref() != self.session.project.active_variant().map(|v| v.name.as_str()) => {
                self.engine("project.variant.set_active", json!({"variant": n}));
            }
            VariantPick::Named(_) => {}
        }
    }

    /// The Reports and Variants windows.
    pub(super) fn reports_windows(&mut self, ctx: &egui::Context) {
        self.xref_window(ctx);
        if let Some(t) = self.rep.hierarchy.clone() {
            let mut close = false;
            let shown = Popup { id: "project_hierarchy", title: "Project Hierarchy", subtitle: "", size: Size::Medium }.show(ctx, |ui, part| match part {
                Part::Body => {
                    ui.weak("Each sheet under the sheet whose sheet symbol places it");
                    egui::ScrollArea::both().show(ui, |ui| ui.monospace(t.as_str()));
                }
                Part::Buttons => {
                    close = button(ui, "Close").clicked();
                }
                Part::Status => {}
            });
            if shown.close || close {
                self.rep.hierarchy = None;
            }
        }
        self.variants_window(ctx);
        self.templates_window(ctx);
    }

    /// Design > Templates > General Templates: pick a sheet template for this sheet or every sheet.
    fn templates_window(&mut self, ctx: &egui::Context) {
        if !self.rep.templates {
            // The project's own templates are files: look again the next time it opens.
            self.rep.template_list = Kept::default();
            return;
        }
        let (mut close, mut run) = (false, None);
        let si = self.sheet_index();
        let key = (self.session.edits, self.session.project_generation());
        let list = self.rep.template_list.get(key, || self.session.run("sch.sheet.template.list", json!({})).unwrap_or_default());
        let current = si.and_then(|i| self.session.project.sheets.get(i)).map(|s| if s.template.is_empty() { coppercraft_model::frame::DEFAULT.to_string() } else { s.template.clone() });
        let shown = Popup { id: "sheet_templates", title: "Sheet Templates", subtitle: "", size: Size::Medium }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.weak("The border and title block a sheet is drawn with. A project's own templates/*.ccsheet come first.");
                ui.separator();
                // Long descriptions wrap: the name and the two buttons take the rest of the row.
                let wide = (ui.available_width() - 260.0).max(120.0);
                egui::Grid::new("sheet-templates").striped(true).num_columns(4).max_col_width(wide).show(ui, |ui| {
                    for tp in list["templates"].as_array().into_iter().flatten() {
                        let name = text(&tp["name"]);
                        if current.as_deref() == Some(name.as_str()) { ui.strong(&name) } else { ui.label(&name) };
                        ui.weak(text(&tp["description"]));
                        if ui.add_enabled(si.is_some(), egui::Button::new("This Sheet")).on_hover_text("Use it on the open sheet").clicked() {
                            run = Some(("sch.sheet.set", json!({"sheet": si, "template": name})));
                        }
                        if ui.button("All Sheets").on_hover_text("Use it on every sheet of the project").clicked() {
                            run = Some(("sch.sheet.template.apply", json!({"template": name})));
                        }
                        ui.end_row();
                    }
                });
            }
            Part::Buttons => {
                close = button(ui, "Close").clicked();
            }
            Part::Status => {}
        });
        if let Some((id, params)) = run {
            self.engine(id, params);
        }
        self.rep.templates &= !shown.close && !close;
    }

    pub(super) fn export_csv(&mut self, report: &str, name: &str, extra: Value) {
        if let Some(path) = crate::shell::dialog::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(name).save_file() {
            let mut params = json!({"report": report, "path": path});
            if let (Some(o), Some(x)) = (params.as_object_mut(), extra.as_object()) {
                o.extend(x.clone());
            }
            self.engine_start("reports.export_csv", params);
        }
    }

    fn xref_window(&mut self, ctx: &egui::Context) {
        if !self.rep.xref {
            return;
        }
        let (mut close, mut export) = (false, false);
        let v = self.variant_rows();
        let shown = Popup { id: "cross_reference", title: "Component Cross Reference", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                table(ui, "xref_dialog", &v);
            }
            Part::Buttons => {
                close |= button(ui, "Close").clicked();
                export |= button(ui, "Export CSV...").clicked();
            }
            Part::Status => {
                ui.label(format!("{} components, by sheet; Fitted follows the active variant", v["rows"].as_array().map_or(0, Vec::len)));
            }
        });
        if export {
            let name = format!("{}-Cross-Reference.csv", self.session.project.name);
            self.export_csv("component_cross_reference", &name, json!({}));
        }
        self.rep.xref &= !shown.close && !close;
    }

    /// Drop the rows of the project as it was.
    pub(super) fn forget_variant_rows(&mut self) {
        self.rep.rows = None;
        self.rep.marks = Default::default();
    }

    /// Another project: close the hierarchy report and end Measure Distance. Undo keeps both.
    pub(super) fn end_reports(&mut self) {
        self.rep.hierarchy = None;
        (self.rep.measure, self.rep.measure_doc) = (None, None);
    }

    /// The parts Component Cross Reference lists, worked out once per edit: a design with repeated sheets
    /// is compiled for it.
    pub(super) fn variant_rows(&mut self) -> Value {
        let edits = self.session.edits;
        if self.rep.rows.as_ref().is_none_or(|x| x.0 != edits) {
            self.rep.rows = Some((edits, self.session.run("reports.component_cross_reference", json!({})).unwrap_or_default()));
        }
        self.rep.rows.as_ref().map(|x| x.1.clone()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn measure_distance_snaps_to_pins_on_a_sheet_and_esc_ends_it() {
        use coppercraft_model::geom::{Point, pt};
        let mut s = crate::shell::Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).expect("the new project has a sheet");
        let sheet = s.sheet_index().expect("the sheet");
        let id = s.session.run("sch.place.part", serde_json::json!({"sheet": sheet, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1", "value": "10k"})).unwrap()["id"].as_u64().unwrap();
        let pins: Vec<Point> = s.session.project.sheets[sheet].items.iter().find_map(|i| match &i.kind {
            coppercraft_model::sch::Kind::Component(c) if i.id.0 == id => Some(coppercraft_engine::sch_snap::pin_ends(c).collect()),
            _ => None,
        }).expect("R1 on the sheet");
        s.dispatch("reports.measure_distance");
        assert!(s.measure_click(pins[0] + pt(100_000, 60_000), 0));
        assert!(s.measure_click(pins[1] + pt(-100_000, -60_000), 0));
        assert_eq!(s.measured(), Some((pins[0], pins[1])));
        s.dispatch("app.cancel");
        assert!(s.rep.measure.is_none(), "Esc ends Measure Distance");
    }

    /// A part selected both whole and by one of its items is excluded once.
    #[test]
    fn excluding_a_part_selected_twice_lists_it_once() {
        use coppercraft_engine::Sel;
        let mut s = crate::shell::Shell::new(&egui::Context::default(), None);
        let sheet = s.docs.iter().position(|d| d.sheet().is_some()).expect("the new project has a sheet");
        for (d, x) in [("R1", "2000mil"), ("R2", "3000mil")] {
            s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [x, "2000mil"], "designator": d, "value": "10k"})).unwrap();
        }
        s.session.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s.session.run("project.variant.add", json!({"name": "A", "active": true})).unwrap();
        let comps = &s.session.project.boards[0].components;
        let r1 = comps.iter().find(|c| c.designator == "R1").expect("R1 on the board").id.0;
        let r2 = comps.iter().find(|c| c.designator == "R2").expect("R2 on the board").id.0;
        s.session.selection = vec![Sel::Board { board: 0, id: r1 }, Sel::Board { board: 0, id: r2 }, Sel::Part { board: 0, id: r1, item: 0 }];
        s.dispatch("edit.make_excluded_from_variants");
        assert_eq!(s.messages.last().map(String::as_str), Some("R1, R2 fitted in every variant"));
    }

    #[test]
    fn undo_keeps_the_hierarchy_report_and_measure_distance_and_another_project_ends_them() {
        use crate::shell::DocKind;
        let mut s = crate::shell::Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.outline.rect", serde_json::json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.dispatch("reports.report_project_hierarchy");
        assert!(s.rep.hierarchy.is_some(), "the hierarchy report is open");
        s.dispatch("reports.measure_distance");
        assert_eq!(s.mode_name(), Some("Measure Distance"));
        let edits = s.session.edits;
        s.dispatch("edit.undo");
        assert_ne!(s.session.edits, edits, "the outline was undone");
        assert!(s.rep.hierarchy.is_some(), "undo keeps the hierarchy report");
        assert_eq!(s.mode_name(), Some("Measure Distance"), "undo keeps Measure Distance");
        s.new_project();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        assert!(s.rep.hierarchy.is_none(), "the old hierarchy report is gone");
        assert!(s.rep.measure.is_none() && s.mode_name().is_none(), "Measure Distance ended with the old project");
    }

    /// Sheet Templates keeps its size: a long description wraps rather than widening it.
    #[test]
    fn sheet_templates_wraps_long_descriptions() {
        use crate::shell::popout::fake;
        let ctx = fake::context();
        let mut s = crate::shell::Shell::new(&ctx, None);
        s.rep.templates = true;
        let text = (0..4).map(|_| fake::pass(&ctx, vec![], |ui| s.templates_window(ui.ctx())).0).last().unwrap();
        let x = |what: &str| text.iter().find(|t| t.0 == what).expect(what).1;
        let wide = x("Close").right() - x("Sheet Templates").left();
        assert!(wide < crate::shell::dialog::Size::Medium.of(&ctx).x, "{wide} wide");
    }
}
