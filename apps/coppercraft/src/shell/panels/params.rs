//! The folds of one schematic part in Properties: its parameters with an eye per row to show one on
//! the sheet, its pins, footprints and links.

use super::cell;
use super::schprops::shown;
use crate::shell::Shell;
use crate::shell::prop_rows as rows;
use crate::shell::props::{dim, fold};
use coppercraft_model::part_text::{self, COMMENT_TEXT, DESIGNATOR_TEXT};
use coppercraft_model::sch::{Component, Pin};
use egui::{Sense, Stroke, Ui, vec2};
use serde_json::{Value, json};

/// An eye: open when the parameter shows on the sheet, struck through when hidden. Click toggles.
pub(in crate::shell) fn eye(ui: &mut Ui, on: bool, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 16.0), Sense::click());
    let ink = if resp.hovered() { ui.visuals().strong_text_color() } else if on { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let p = ui.painter();
    let c = r.center();
    let pts: Vec<egui::Pos2> = (0..=16).map(|i| {
        let t = i as f32 / 16.0 * std::f32::consts::TAU;
        c + vec2(7.0 * t.cos(), 4.0 * t.sin())
    }).collect();
    p.add(egui::Shape::closed_line(pts, Stroke::new(1.2, ink)));
    if on {
        p.circle_filled(c, 2.2, ink);
    } else {
        p.line_segment([c + vec2(-7.0, 5.0), c + vec2(7.0, -5.0)], Stroke::new(1.2, ink));
    }
    resp.on_hover_text(tip).clicked()
}

/// The sch.label.set parameters that lock or free a part's designator or comment text.
fn lock_text(c: &Component, name: &str, locked: bool) -> Value {
    json!({"designator": c.designator, "unit": c.part.max(1), "which": name.to_ascii_lowercase(), "locked": locked})
}

impl Shell {
    /// The folds of the schematic part `c`, which is `id` on `sheet`: its parameters, pins and links.
    pub(in crate::shell) fn pn_sch_params(&mut self, ui: &mut Ui, sheet: usize, id: u64, c: &Component) {
        let own: Vec<&coppercraft_model::Param> = c.params.iter().filter(|p| !p.name.starts_with('_') && !p.name.eq_ignore_ascii_case("Comment") && !p.name.eq_ignore_ascii_case("MPN")).collect();
        let mut out: Vec<(&str, Value)> = vec![];
        let set = |name: &str, key: &str, value: Value| ("sch.component.set_param", json!({"sheet": sheet, "id": id, "name": name, key: value}));
        let cells = &mut self.pn.cells;
        let add = fold(ui, ("params", "Parameters"), (&own.len().to_string(), dim()), false, Some("Add"), |ui| {
            // The comment as typed: `=Value` when the part only has a Value, as Altium shows it.
            let param = |n| coppercraft_model::param(&c.params, n);
            let comment = param("Comment").or(param("Value").map(|_| "=Value")).unwrap_or_default();
            egui::Grid::new(("pn_params", sheet, id)).num_columns(4).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                let wide = ui.available_width() - 168.0;
                let mut see = |ui: &mut Ui, name: &str, on: bool| {
                    if eye(ui, on, if on { "Shown on the sheet: click to hide" } else { "Hidden: click to show on the sheet" }) {
                        out.push(set(name, "visible", json!(!on)));
                    }
                };
                // The designator is above. The comment is built in: not deleted, not renamed.
                see(ui, "Comment", shown(c, "Comment").is_some());
                ui.label("Comment");
                let typed = cell(ui, cells, format!("prm:{id}:Comment"), comment, wide);
                ui.end_row();
                let mut more = vec![];
                more.extend(typed.map(|v| set("Comment", "value", json!(v))));
                for p in &own {
                    let on = shown(c, &p.name);
                    see(ui, &p.name, on.is_some());
                    let name = cell(ui, cells, format!("prm:{id}:{}:name", p.name), &p.name, 84.0);
                    let value = cell(ui, cells, format!("prm:{id}:{}", p.name), &p.value, wide);
                    more.extend(name.map(|n| set(&p.name, "new_name", json!(n))));
                    more.extend(value.map(|v| set(&p.name, "value", json!(v))));
                    ui.horizontal(|ui| {
                        if ui.small_button("x").on_hover_text("Delete this parameter").clicked() {
                            more.push(("sch.component.remove_param", json!({"sheet": sheet, "id": id, "name": p.name})));
                        }
                        if let Some(mut named) = on
                            && ui.toggle_value(&mut named, "N").on_hover_text("Show the name too (Name: value)").clicked()
                        {
                            more.push(set(&p.name, "show_name", json!(named)));
                        }
                    });
                    ui.end_row();
                }
                out.extend(more);
            });
            ui.add_space(6.0);
            let locked = param("DesignatorLocked").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "T");
            if let Some(on) = rows::toggle(ui, "Lock designator", "Annotate keeps this part's designator, even when every part is numbered again", locked) {
                out.push(("sch.set_param", lock_designator(sheet, id, on)));
            }
            for (label, which, text) in [("Hold designator text", "Designator", DESIGNATOR_TEXT), ("Hold comment text", "Comment", COMMENT_TEXT)] {
                if let Some(on) = rows::toggle(ui, label, "Keep this text where it is: it cannot be dragged, and moves only with its part", part_text::get(c, text).locked) {
                    out.push(("sch.label.set", lock_text(c, which, on)));
                }
            }
        });
        if add {
            let n = (1..).find(|k| coppercraft_model::param(&c.params, &format!("Parameter{k}")).is_none()).unwrap_or(1);
            out.push(set(&format!("Parameter{n}"), "value", json!("")));
        }
        let pins: Vec<&Pin> = c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part).collect();
        fold(ui, ("pins", "Pins"), (&pins.len().to_string(), dim()), false, None, |ui| {
            egui::Grid::new(("sch_pins", sheet, id)).num_columns(4).spacing(vec2(10.0, 4.0)).show(ui, |ui| {
                for head in ["Pin", "Name", "Type", "Hidden"] {
                    ui.weak(head);
                }
                ui.end_row();
                for p in pins {
                    ui.label(&p.number);
                    ui.label(&p.name);
                    ui.label(super::partedit::kind_name(p.electrical));
                    let mut hidden = p.hidden;
                    if ui.checkbox(&mut hidden, "").on_hover_text("Do not draw this pin. It still connects, and still counts in checks").changed() {
                        out.push(("sch.component.set_pin", json!({"sheet": sheet, "id": id, "pin": p.number, "hidden": hidden})));
                    }
                    ui.end_row();
                }
            });
        });
        if c.footprints.len() > 1 {
            fold(ui, ("footprints", "Footprints"), (&c.footprints.len().to_string(), dim()), false, None, |ui| {
                for (n, f) in c.footprints.iter().enumerate() {
                    ui.label(if n == 0 { format!("{f} (current)") } else { f.clone() });
                }
            });
        }
        let links: Vec<_> = own.iter().filter(|p| p.value.starts_with("http://") || p.value.starts_with("https://")).collect();
        if !links.is_empty() {
            fold(ui, ("links", "Links"), (&links.len().to_string(), dim()), false, None, |ui| links.iter().for_each(|p| {
                ui.hyperlink_to(&p.name, &p.value);
            }));
        }
        for (cmd, v) in out {
            self.engine(cmd, v);
        }
    }
}

/// `sch.set_param` arguments that lock or free the designator of the part `id` (every unit of it).
fn lock_designator(sheet: usize, id: u64, locked: bool) -> Value {
    json!({"sheet": sheet, "id": id, "name": "DesignatorLocked", "value": if locked { "true" } else { "" }})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_designator_survives_reannotating() {
        let mut session = coppercraft_engine::session();
        session.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let id = session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R7"})).unwrap()["id"].as_u64().unwrap();
        session.run("sch.set_param", lock_designator(0, id, true)).unwrap();
        session.run("sch.tools.annotation.force_annotate_all_schematics", json!({})).unwrap();
        let name = |s: &coppercraft_engine::Session| s.project.sch_components().map(|(_, c)| c.designator.clone()).collect::<Vec<_>>();
        assert_eq!(name(&session), ["R7"]);
        session.run("sch.set_param", lock_designator(0, id, false)).unwrap();
        session.run("sch.tools.annotation.force_annotate_all_schematics", json!({})).unwrap();
        assert_eq!(name(&session), ["R1"]);
    }

    #[test]
    fn the_lock_beside_the_designator_and_comment_holds_that_text_only() {
        let mut session = coppercraft_engine::session();
        session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap();
        let part = |s: &coppercraft_engine::Session| s.project.sch_components().next().unwrap().1.clone();
        let locks = |s: &coppercraft_engine::Session| [DESIGNATOR_TEXT, COMMENT_TEXT].map(|t| part_text::get(&part(s), t).locked);
        session.run("sch.label.set", lock_text(&part(&session), "Comment", true)).unwrap();
        assert_eq!(locks(&session), [false, true]);
        session.run("sch.label.set", lock_text(&part(&session), "Designator", true)).unwrap();
        session.run("sch.label.set", lock_text(&part(&session), "Comment", false)).unwrap();
        assert_eq!(locks(&session), [true, false]);
    }
}
