//! Tools > Component Management, Generate Footprint Report and Supplier Links, and Design > Browse
//! Library, Generate Schematic Library and Import Library. The tables are the engine's
//! `sch.tools.component_management` and `sch.tools.generate_footprint_report`.

use super::Shell;
use super::dialog::{Part, Popup, Size, button, chip, main_button};
use eframe::egui;
use serde_json::{Value, json};
use std::path::PathBuf;

/// The open window: the state its rows are kept to, and the rows of `Session::edits`.
#[derive(Default)]
pub struct ComponentTable {
    only: Option<&'static str>,
    rows: Option<(u64, Value)>,
}

const STATES: [(&str, &str); 3] = [("current", "current"), ("out of date", "out_of_date"), ("not in a library", "not_in_library")];

impl Shell {
    /// Commands this file owns; false for anything else.
    pub(super) fn component_command(&mut self, command: &str) -> bool {
        match command {
            "sch.tools.component_management" => self.pn.components = Some(ComponentTable::default()),
            "sch.tools.generate_footprint_report" => self.footprint_report(),
            "sch.tools.supplier_links" => self.supplier_links(),
            "sch.design.browse_library" => self.show_panel("view.panel.components"),
            // Altium has both names in its menus; here they are one command.
            "sch.design.generate_schematic_library" => self.dispatch("sch.design.make_schematic_library"),
            "sch.design.import_library" => self.import_library(),
            _ => return false,
        }
        true
    }

    fn footprint_report(&mut self) {
        let Some(v) = self.engine("sch.tools.generate_footprint_report", json!({})) else { return };
        let words = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        let rows = v["footprints"].as_array().cloned().unwrap_or_default();
        self.messages.push(format!("Footprint Report: {} footprint(s) in use", rows.len()));
        for r in &rows {
            let pads = r["pads"].as_u64().map_or("not in a loaded library".to_string(), |n| format!("{n} pads"));
            self.messages.push(format!("  {} ({pads}): {} part(s), {}", r["footprint"].as_str().unwrap_or(""), r["parts"], words(&r["designators"])));
        }
        if v["none"].as_array().is_some_and(|n| !n.is_empty()) {
            self.messages.push(format!("  No footprint: {}; choose one in Tools > Footprint Manager", words(&v["none"])));
        }
        self.show_panel("view.panel.log");
    }

    /// Find Parts with the selected part's number filled in. Searching sends that
    /// text to the supplier, so the person presses Search.
    fn supplier_links(&mut self) {
        let picked = self.selected_designators();
        let Some(designator) = picked.first() else {
            self.messages.push("Supplier Links: select a component first, then choose it again to find its supplier number".into());
            self.show_panel("view.panel.log");
            return;
        };
        let rows = self.session.run("sch.tools.component_management", json!({})).unwrap_or_default();
        let row = rows["rows"].as_array().into_iter().flatten().find(|r| r["designator"] == designator.as_str()).cloned().unwrap_or_default();
        let query = ["supplier", "mpn", "value", "part"].iter().filter_map(|k| row[*k].as_str()).find(|t| !t.is_empty()).unwrap_or("").to_string();
        self.messages.push(format!("Supplier Links: press Search to look {query} up, pick a result, then Use for {designator} puts its numbers on it"));
        self.pn.sup_query = query;
        self.show_panel("view.panel.manufacturer_part_search");
    }

    /// Design > Import Library: the file's type says which importer reads it.
    fn import_library(&mut self) {
        if self.session.path.is_none() {
            let line = "Save the project first (File > Save Project As): imported parts go in the project's own library beside it".to_string();
            self.messages.push(line.clone());
            self.notice_action(line);
            return;
        }
        let all = ["cclib", "SchLib", "PcbLib", "IntLib", "kicad_sym"];
        let Some(file) = super::dialog::FileDialog::new().set_title("Library to import").add_filter("CopperCraft, Altium or KiCad library", &all).pick_file() else { return };
        let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "cclib" => self.lib_add(&file),
            "kicad_sym" => {
                let folders = super::dialog::FileDialog::new().set_title("KiCad footprint folders (.pretty), pick one or more").pick_folders();
                if let Some(folders) = folders {
                    self.import_kicad(&file, &folders);
                }
            }
            "schlib" | "pcblib" | "intlib" => self.import_altium(&[file]),
            _ => self.messages.push(format!("Import Library reads .cclib, .SchLib, .PcbLib, .IntLib and .kicad_sym files, not {}", file.display())),
        }
    }

    pub(super) fn import_altium(&mut self, files: &[PathBuf]) {
        self.engine_job("library.import.altium", json!({"files": files}), |shell, v| if let Some(v) = v {
            let n = |k: &str| v[k].as_u64().unwrap_or(0);
            shell.messages.push(format!("imported {} Altium parts as Not verified ({} skipped); find them in the Components panel", n("imported"), n("skipped_count")));
        });
    }

    pub(super) fn import_kicad(&mut self, symbols: &std::path::Path, folders: &[PathBuf]) {
        self.messages.push(format!("importing KiCad libraries from {} ...", symbols.display()));
        let t = std::time::Instant::now();
        self.engine_job("library.import.kicad", json!({"symbols": symbols, "footprints": folders}), move |shell, v| if let Some(v) = v {
            let n = |k: &str| v[k].as_u64().unwrap_or(0);
            shell.messages.push(format!("imported {} KiCad parts from {} libraries as Not verified ({} skipped) in {:.1} s; find them in the Components panel", n("imported"), n("libraries"), n("skipped_count"), t.elapsed().as_secs_f32()));
        });
    }

    pub(super) fn component_table(&mut self, ctx: &egui::Context) {
        let Some(mut table) = self.pn.components.take() else { return };
        let edits = self.session.edits;
        if table.rows.as_ref().is_none_or(|(at, _)| *at != edits) {
            table.rows = Some((edits, self.session.run("sch.tools.component_management", json!({})).unwrap_or_default()));
        }
        let data = table.rows.as_ref().map(|r| r.1.clone()).unwrap_or_default();
        let sheets: Vec<String> = self.session.project.sheets.iter().map(|s| s.name.clone()).collect();
        let picked = self.selected_designators();
        let (mut go, mut next, mut done) = (None, None, false);
        let popup = Popup { id: "component_management", title: "Component Management", subtitle: "Every part on the schematic, and whether it still matches its library", size: Size::Large };
        let shown = popup.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.horizontal(|ui| {
                    let all: u64 = STATES.iter().filter_map(|(_, k)| data[*k].as_u64()).sum();
                    if chip(ui, "All", all as usize, table.only.is_none(), None).clicked() {
                        table.only = None;
                    }
                    for (state, key) in STATES {
                        if chip(ui, state, data[key].as_u64().unwrap_or(0) as usize, table.only == Some(state), None).clicked() {
                            table.only = Some(state);
                        }
                    }
                });
                go = go.take().or(component_rows(ui, &data, &sheets, &picked, table.only));
            }
            Part::Buttons => {
                done |= main_button(ui, "Done", true).clicked();
                if button(ui, "Update Symbols...").on_hover_text("Bring parts that are out of date up to their library's symbol").clicked() {
                    next = Some("sch.tools.update_from_libraries");
                }
                if button(ui, "Footprint Manager...").clicked() {
                    next = Some("sch.tools.footprint_manager");
                }
            }
            Part::Status => drop(ui.label("Click a part to select it on its sheet")),
        });
        if let Some((sheet, id)) = go {
            self.show_component(sheet, id);
        }
        if !shown.close && !shown.enter && !done && next.is_none() {
            self.pn.components = Some(table);
        }
        if let Some(command) = next {
            self.dispatch(command);
        }
    }

    /// Open the sheet a component is on and select it.
    fn show_component(&mut self, sheet: usize, id: u64) {
        if let Some(i) = self.docs.iter().position(|d| d.sheet() == Some(sheet)) {
            self.show_doc(i);
        }
        self.engine("edit.select", json!({"items": [coppercraft_engine::Sel::Sheet { sheet, id }]}));
    }
}

/// The table; the clicked row's sheet and id.
fn component_rows(ui: &mut egui::Ui, data: &Value, sheets: &[String], picked: &[String], only: Option<&str>) -> Option<(usize, u64)> {
    let t = solidcraft_theme::Tokens::get();
    let mut hit = None;
    egui::Grid::new("component-management-grid").striped(true).num_columns(8).spacing([16.0, 5.0]).show(ui, |ui| {
        for h in ["Designator", "Comment", "Part", "Library", "Part Number", "Footprint", "Sheet", "State"] {
            ui.strong(h);
        }
        ui.end_row();
        for r in data["rows"].as_array().into_iter().flatten().filter(|r| only.is_none_or(|w| r["state"] == w)) {
            let text = |k: &str| r[k].as_str().unwrap_or("").to_string();
            let sheet = r["sheet"].as_u64().unwrap_or(0) as usize;
            let number = [text("mpn"), text("supplier")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
            let on = picked.contains(&text("designator"));
            for cell in [text("designator"), text("value"), text("part"), text("library"), number, text("footprint"), sheets.get(sheet).cloned().unwrap_or_default()] {
                if ui.selectable_label(on, cell).clicked() {
                    hit = r["id"].as_u64().map(|id| (sheet, id));
                }
            }
            let state = text("state");
            let verified = if r["verified"] == true { ", verified" } else { "" };
            if state == "current" { ui.label(format!("{state}{verified}")) } else { ui.colored_label(t.warning, state) };
            ui.end_row();
        }
    });
    hit
}

#[cfg(test)]
mod tests {
    use super::super::Shell;
    use serde_json::json;

    fn with_part() -> Shell {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|d| d.sheet().is_some()).unwrap();
        let sheet = shell.sheet_index().unwrap();
        shell.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R77"})).unwrap();
        shell
    }

    #[test]
    fn supplier_links_fills_the_search_from_the_selected_part() {
        let mut shell = with_part();
        shell.session.run("edit.select", json!({"items": []})).unwrap();
        shell.dispatch("sch.tools.supplier_links");
        assert!(shell.pn.sup_query.is_empty(), "nothing selected: it says what to do");
        let sheet = shell.sheet_index().unwrap();
        let id = shell.session.project.sheets[sheet].items.last().unwrap().id.0;
        shell.show_component(sheet, id);
        assert_eq!(shell.selected_designators(), ["R77"]);
        shell.dispatch("sch.tools.supplier_links");
        assert_eq!(shell.pn.sup_query, "C98220", "the supplier's own number finds it exactly");
        assert!(shell.pn.sup_job.is_none(), "nothing is sent until Search is pressed");
    }

    #[test]
    fn component_management_opens_and_the_footprint_report_lists_the_part() {
        let mut shell = with_part();
        shell.dispatch("sch.tools.component_management");
        assert!(shell.pn.components.is_some());
        let before = shell.messages.items.len();
        shell.dispatch("sch.tools.generate_footprint_report");
        assert!(shell.messages.items.iter().skip(before).any(|m| m.text.contains("R77")));
    }

    #[test]
    fn import_library_needs_a_saved_project() {
        let mut shell = with_part();
        shell.session.path = None;
        shell.dispatch("sch.design.import_library");
        assert!(shell.notice.contains("Save the project first"));
    }
}
