//! Tools > Footprint Manager, as in Altium: every schematic component with its footprint on the
//! left (click, Ctrl click and Shift click select several), the library footprints that fit the
//! selection on the right with a preview, and Set as Current to give them all the chosen one.
//! The data comes from sch.tools.footprint_manager and .candidates; the change is
//! sch.tools.footprint_manager.set, which also updates parts already on a board.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::Shell;
use super::panels::{footprint_preview, pick_rows};
use egui::vec2;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// One component row.
#[derive(Clone)]
struct Row {
    designator: String,
    part: String,
    value: String,
    footprint: String,
    sheet: String,
    in_library: bool,
    on_board: bool,
}

/// One footprint that fits the selection.
#[derive(Clone)]
struct Cand {
    footprint: String,
    part: String,
    pads: u64,
    current: bool,
}

#[derive(Default)]
pub struct FpManager {
    project_replacement: u64,
    /// Selected rows, by designator, and the row a Shift click extends from.
    sel: BTreeSet<String>,
    anchor: Option<String>,
    /// Words narrowing the footprints, and the footprint picked among them, by
    /// the part it is from: two footprints can have one name.
    query: String,
    pick: Option<String>,
    /// Rows for Session::edits, and footprints for (edits, selection, query, library size).
    rows: Option<(u64, Vec<Row>)>,
    cands: Option<(String, Result<Vec<Cand>, String>)>,
}

impl Shell {
    /// Tools > Footprint Manager opens it; the rest is in the window.
    pub(super) fn fpm_command(&mut self, command: &str) -> bool {
        if command != "sch.tools.footprint_manager" {
            return false;
        }
        self.pn.fpm = Some(FpManager {
            project_replacement: self.session.project_replacement(),
            sel: self.selected_designators().into_iter().collect(),
            ..FpManager::default()
        });
        true
    }

    /// Designators of the schematic components in the selection.
    pub(super) fn selected_designators(&self) -> Vec<String> {
        let p = &self.session.project;
        self.session.selection.iter().filter_map(|s| match s {
            coppercraft_engine::Sel::Sheet { sheet, id } => p.sheets.get(*sheet)?.items.iter().find(|i| i.id.0 == *id).and_then(|i| match &i.kind {
                coppercraft_model::sch::Kind::Component(c) => Some(c.designator.clone()),
                _ => None,
            }),
            _ => None,
        }).collect()
    }

    fn fpm_rows(&mut self) -> Vec<Row> {
        let edits = self.session.edits;
        let m = self.pn.fpm.as_mut().expect("open");
        if let Some((e, rows)) = &m.rows
            && *e == edits
        {
            return rows.clone();
        }
        let v = self.session.run("sch.tools.footprint_manager", json!({})).unwrap_or_default();
        let sheets: Vec<String> = self.session.project.sheets.iter().map(|s| s.name.clone()).collect();
        let s = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_string();
        let rows: Vec<Row> = v["rows"].as_array().into_iter().flatten().map(|r| Row {
            designator: s(r, "designator"),
            part: s(r, "part"),
            value: s(r, "value"),
            footprint: s(r, "footprint"),
            sheet: r["sheet"].as_u64().and_then(|i| sheets.get(i as usize).cloned()).unwrap_or_default(),
            in_library: r["in_library"].as_bool().unwrap_or(false),
            on_board: r["on_board"].as_bool().unwrap_or(false),
        }).collect();
        // A multi-unit part is one row (its units share the footprint).
        let mut rows = rows;
        rows.dedup_by(|a, b| a.designator == b.designator);
        let m = self.pn.fpm.as_mut().expect("open");
        m.sel.retain(|designator| rows.iter().any(|row| &row.designator == designator));
        m.rows = Some((edits, rows.clone()));
        rows
    }

    fn fpm_cands(&mut self) -> Result<Vec<Cand>, String> {
        let m = self.pn.fpm.as_ref().expect("open");
        if m.sel.is_empty() {
            return Ok(vec![]);
        }
        let key = format!("{}|{:?}|{}|{}", self.session.edits, m.sel, m.query, self.session.library.parts.len());
        if let Some((k, c)) = &m.cands
            && *k == key
        {
            return c.clone();
        }
        let got = self.session.run("sch.tools.footprint_manager.candidates", json!({"designators": m.sel, "query": m.query})).map_err(|e| e.to_string()).map(|v| {
            v["footprints"].as_array().into_iter().flatten().map(|f| Cand {
                footprint: f["footprint"].as_str().unwrap_or("").into(),
                part: f["part"].as_str().unwrap_or("").into(),
                pads: f["pads"].as_u64().unwrap_or(0),
                current: f["current"].as_bool().unwrap_or(false),
            }).collect()
        });
        self.pn.fpm.as_mut().expect("open").cands = Some((key, got.clone()));
        got
    }

    /// Set as Current: the picked footprint on every selected component.
    pub(super) fn fpm_apply(&mut self) {
        let Some(m) = &self.pn.fpm else { return };
        if m.project_replacement != self.session.project_replacement() {
            self.pn.fpm = None;
            return;
        }
        let Some(fp) = m.pick.clone() else { return };
        let ds: Vec<String> = m.sel.iter().cloned().collect();
        if let Some(v) = self.engine("sch.tools.footprint_manager.set", json!({"designators": ds, "footprint": fp})) {
            let fp = v["footprint"].as_str().unwrap_or_default();
            let board = v["on_board"].as_array().map_or(0, Vec::len);
            self.messages.push(format!("Footprint Manager: {} now use {fp}{}", ds.join(", "), if board > 0 { format!(" ({board} on the board too)") } else { String::new() }));
        }
    }

    /// The Footprint Manager window, while it is open.
    pub(super) fn fpm_window(&mut self, ctx: &egui::Context) {
        let Some(m) = &self.pn.fpm else { return };
        if m.project_replacement != self.session.project_replacement() {
            self.pn.fpm = None;
            return;
        }
        let rows = self.fpm_rows();
        let cands = self.fpm_cands();
        let err = solidcraft_theme::Tokens::get().error;
        let (mut apply, mut can, mut close) = (false, false, false);
        let session = &self.session;
        let m = self.pn.fpm.as_mut().expect("open");
        let selection = m.sel.clone();
        let query = m.query.clone();
        if m.pick.as_ref().is_none_or(|p| !cands.as_ref().is_ok_and(|c| c.iter().any(|c| &c.part == p))) {
            m.pick = cands.as_ref().ok().and_then(|c| c.first()).map(|c| c.part.clone());
        }
        let shown = Popup { id: "footprint_manager", title: "Footprint Manager", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                let w = ui.available_width();
                ui.horizontal_top(|ui| {
                    // Component List.
                    ui.vertical(|ui| {
                        ui.set_width(w * 0.6);
                        ui.horizontal(|ui| {
                            ui.strong("Component List");
                            let missing = rows.iter().filter(|r| r.footprint.is_empty() || !r.in_library).count();
                            ui.weak(format!("{} components, {} selected{}", rows.len(), m.sel.len(), if missing > 0 { format!(", {missing} need a footprint") } else { String::new() }));
                        });
                        ui.horizontal(|ui| {
                            if ui.small_button("Select All").clicked() {
                                m.sel = rows.iter().map(|r| r.designator.clone()).collect();
                            }
                            let same: Vec<String> = rows.iter().filter(|r| m.sel.contains(&r.designator)).map(|r| r.footprint.clone()).collect();
                            if ui.add_enabled(!same.is_empty(), egui::Button::new("Select Same Footprint").small()).on_hover_text("Add every component with a footprint already selected").clicked() {
                                m.sel.extend(rows.iter().filter(|r| same.contains(&r.footprint)).map(|r| r.designator.clone()));
                            }
                            ui.weak("Click, Ctrl click or Shift click to select several.");
                        });
                        egui::ScrollArea::vertical().id_salt("fpm_rows").max_height(ui.available_height() - 8.0).auto_shrink([false, false]).show(ui, |ui| {
                            egui::Grid::new("fpm_grid").striped(true).num_columns(6).spacing(vec2(12.0, 3.0)).show(ui, |ui| {
                                for h in ["Designator", "Comment", "Part", "Current Footprint", "Sheet", "Status"] {
                                    ui.strong(h);
                                }
                                ui.end_row();
                                let mods = ui.input(|i| i.modifiers);
                                for (i, r) in rows.iter().enumerate() {
                                    let on = m.sel.contains(&r.designator);
                                    let mut hit = false;
                                    for t in [&r.designator, &r.value, &r.part, &r.footprint, &r.sheet] {
                                        hit |= ui.selectable_label(on, t.as_str()).clicked();
                                    }
                                    let (status, bad) = match (r.footprint.is_empty(), r.in_library) {
                                        (true, _) => ("no footprint".to_string(), true),
                                        (false, false) => ("not in a library".to_string(), true),
                                        _ => (if r.on_board { "OK, on board" } else { "OK" }.to_string(), false),
                                    };
                                    if bad { ui.colored_label(err, status) } else { ui.label(status) };
                                    ui.end_row();
                                    if hit {
                                        pick_rows(&mut m.sel, &mut m.anchor, rows.len(), |j| rows[j].designator.clone(), i, mods);
                                    }
                                }
                            });
                        });
                    });
                    ui.separator();
                    // Footprints that fit the selection.
                    ui.vertical(|ui| {
                        ui.strong("Footprints that fit");
                        ui.add(egui::TextEdit::singleline(&mut m.query).hint_text("Search footprints (0805, soic, header)").desired_width(f32::INFINITY));
                        match &cands {
                            _ if m.sel.is_empty() => drop(ui.weak("Select components on the left.")),
                            Err(e) => drop(ui.colored_label(err, e)),
                            Ok(c) if c.is_empty() => drop(ui.weak("No library footprint has pads for exactly these pins. Make one with Tools > Make Part, or select fewer components.")),
                            Ok(c) => {
                                egui::ScrollArea::vertical().id_salt("fpm_cands").max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                                    for f in c {
                                        let label = format!("{}{}  ({} pads, from {})", f.footprint, if f.current { " (current)" } else { "" }, f.pads, f.part);
                                        if ui.selectable_label(m.pick.as_deref() == Some(f.part.as_str()), label).clicked() {
                                            m.pick = Some(f.part.clone());
                                        }
                                    }
                                });
                            }
                        }
                        ui.add_space(6.0);
                        let picked = cands.as_ref().ok().and_then(|c| c.iter().find(|c| Some(&c.part) == m.pick.as_ref()));
                        let part = picked.and_then(|c| session.footprint_source(&c.part));
                        match part {
                            Some(p) => drop(footprint_preview(ui, &p.footprint, vec2(ui.available_width(), 200.0))),
                            None => drop(footprint_preview(ui, &Default::default(), vec2(ui.available_width(), 200.0))),
                        }
                    });
                });
            }
            Part::Buttons => {
                can = !m.sel.is_empty() && m.pick.is_some() && m.sel == selection && m.query == query;
                let picked = cands.as_ref().ok().and_then(|c| c.iter().find(|c| Some(&c.part) == m.pick.as_ref()));
                let tip = match (picked, m.sel.len()) {
                    (Some(f), n) if n > 0 => format!("Give the {n} selected component(s) {}; any already on a board change there too", f.footprint),
                    _ => "Select components and a footprint first".into(),
                };
                apply |= main_button(ui, "Set as Current", can).on_hover_text(tip).clicked();
                close |= button(ui, "Close").clicked();
            }
            Part::Status => {}
        });
        if apply || shown.enter && can {
            self.fpm_apply();
        }
        if shown.close || close {
            self.pn.fpm = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_footprint_manager_sets_one_footprint_on_several_components() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Schematic).unwrap();
        for d in ["R1", "R2"] {
            s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, if d == "R1" { 0 } else { 5_000_000 }], "designator": d})).unwrap();
        }
        s.dispatch("sch.tools.footprint_manager");
        let rows = s.fpm_rows();
        assert!(rows.iter().any(|r| r.designator == "R1") && rows.iter().any(|r| r.designator == "R2"));
        let wide = s.session.library.get("RES-0805").unwrap().footprint.name.clone();
        let m = s.pn.fpm.as_mut().unwrap();
        m.sel = ["R1".to_string(), "R2".to_string()].into();
        let cands = s.fpm_cands().unwrap();
        assert!(cands.iter().any(|c| c.footprint == wide), "the 0805 footprint fits a resistor");
        assert!(cands[0].current, "the current footprint comes first");
        s.pn.fpm.as_mut().unwrap().pick = Some(cands.iter().find(|c| c.footprint == wide).unwrap().part.clone());
        s.fpm_apply();
        let rows = s.fpm_rows();
        assert!(rows.iter().filter(|r| r.designator.starts_with('R')).all(|r| r.footprint == wide), "both changed, and the rows follow the edit");
        s.dispatch("edit.undo");
        assert!(s.fpm_rows().iter().any(|r| r.footprint != wide), "undo puts it back and the table follows");

        s.session.run("project.new", json!({"name": "New project"})).unwrap();
        s.fpm_apply();
        assert!(s.pn.fpm.is_none());
    }

    /// #564: a footprint is picked by its part, so one of two with the same name can be.
    #[test]
    fn either_of_two_footprints_with_one_name_can_be_set() {
        let mut s = Shell::new(&egui::Context::default(), None);
        for (id, more) in [("NARROW", 0), ("WIDE", 400_000)] {
            let mut p = s.session.library.get("RES-0603").unwrap().clone();
            (p.id, p.footprint.name) = (id.into(), "LAND".into());
            for i in &mut p.footprint.items {
                if let coppercraft_model::pcb::Kind::Pad(pad) = &mut i.kind { pad.size.x += more }
            }
            s.session.library.parts.push(p);
        }
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "NARROW", "at": [0, 0], "designator": "R1"})).unwrap();
        s.dispatch("sch.tools.footprint_manager");
        for part in ["WIDE", "NARROW"] {
            s.pn.fpm.as_mut().unwrap().sel = ["R1".to_string()].into();
            let cands = s.fpm_cands().unwrap();
            assert_eq!(cands.iter().filter(|c| c.footprint == "LAND").count(), 2);
            s.pn.fpm.as_mut().unwrap().pick = Some(part.into());
            s.fpm_apply();
            let now = s.fpm_cands().unwrap();
            assert!(now[0].current && now[0].part == part && !now[1].current, "{part}");
        }
    }
}
