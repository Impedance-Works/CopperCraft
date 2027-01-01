//! The MPN row of a placed schematic part in Properties, with the numbers that fit its value and package.

use crate::shell::prop_rows as rows;
use crate::shell::props::{Field, Lists, MIXED, Set};
use crate::shell::Shell;
use coppercraft_engine::Sel;
use coppercraft_model::Project;
use coppercraft_model::sch;
use egui::{Response, Ui};
use serde_json::{Value, json};

const NO_SUGGESTION: &str = "No MPN is known for this value and package. Type one from your distributor.";

fn value_of(c: &sch::Component) -> String {
    coppercraft_model::param(&c.params, "Value").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).or_else(|| coppercraft_model::params::comment(c)).unwrap_or_default()
}

/// Ask `library.mpns` for the suggestions of the selected components, once when the selection changes.
pub(in crate::shell) fn finish_sheet(shell: &mut Shell, v: &mut crate::shell::props::view::View, sel: &[Sel]) {
    let query = {
        let comps = super::generic_props::selected_components(&shell.session.project, sel);
        match comps.first() {
            None => None,
            Some(&(sheet, id, first)) => {
                let value = value_of(first);
                let same = comps.iter().all(|&(_, _, c)| c.lib_ref.eq_ignore_ascii_case(&first.lib_ref) && value_of(c) == value);
                (comps.len() == 1 || same).then_some((sheet, id))
            }
        }
    };
    v.lists.mpns = match query {
        None => None,
        Some((sheet, id)) => {
            let got = shell.session.run("library.mpns", json!({"sheet": sheet, "id": id})).ok();
            Some(got.and_then(|r| r.get("mpns").and_then(Value::as_array).cloned()).unwrap_or_default())
        }
    };
}

fn menu_button(ui: &mut Ui) -> Response {
    rows::button(ui, "\u{25BE}", 13.0).on_hover_text("MPNs that fit this value and package")
}

fn suggestion_text(s: &Value, on: bool) -> String {
    let mpn = s["mpn"].as_str().unwrap_or_default().trim();
    let mfg = s["manufacturer"].as_str().unwrap_or_default().trim();
    let desc = s["description"].as_str().unwrap_or_default().trim();
    let mut head = mpn.to_string();
    if !mfg.is_empty() {
        head.push_str("  ");
        head.push_str(mfg);
    }
    if on {
        head.push_str("  (in use)");
    }
    if desc.is_empty() { head } else { format!("{head}\n{desc}") }
}

fn picked_value(s: &Value) -> Option<Value> {
    let mpn = s["mpn"].as_str()?.trim();
    if mpn.is_empty() {
        return None;
    }
    let mut o = serde_json::Map::new();
    o.insert("mpn".into(), json!(mpn));
    for key in ["manufacturer", "lcsc"] {
        if let Some(v) = s[key].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            o.insert(key.into(), json!(v));
        }
    }
    Some(Value::Object(o))
}

fn menu(ui: &mut Ui, list: &[Value], current: &Field) -> Option<Value> {
    let mut out = None;
    ui.set_min_width(320.0);
    if list.is_empty() {
        ui.add(egui::Label::new(NO_SUGGESTION).wrap());
        return None;
    }
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for s in list {
            let mpn = s["mpn"].as_str().unwrap_or_default().trim();
            let on = current.now != MIXED && mpn.eq_ignore_ascii_case(current.now.trim());
            if ui.add(egui::Button::selectable(on, suggestion_text(s, on))).clicked() && !on {
                out = picked_value(s);
            }
        }
    });
    out
}

/// The row: a box that sets the MPN on Enter or when left, and a button of suggestions.
pub(in crate::shell) fn row(ui: &mut Ui, id: &str, label: &str, tip: &str, f: &Field, lists: &Lists) -> Option<Value> {
    rows::row(ui, label, tip, |ui| {
        let mut out = None;
        let show_menu = lists.mpns.is_some();
        let width = (ui.available_width() - if show_menu { 40.0 } else { 0.0 }).max(60.0);
        let (value, hint) = if f.now == MIXED {
            ("", "Various")
        } else if f.now.trim().is_empty() {
            ("", "None")
        } else {
            (f.now.as_str(), "")
        };
        if let Some(v) = rows::field(ui, format!("{id}.mpn"), width, rows::Shown { value, hint, unit: "" }) {
            out = Some(json!(v));
        }
        if let Some(list) = &lists.mpns {
            let r = menu_button(ui);
            egui::Popup::menu(&r).show(|ui| {
                if let Some(v) = menu(ui, list, f) {
                    out = Some(v);
                }
            });
        }
        out
    })
}

fn components<'a>(p: &'a Project, items: &[Sel]) -> Vec<(usize, u64, &'a sch::Component)> {
    super::generic_props::selected_components(p, items)
}

/// A typed MPN, an emptied box, or a picked suggestion, on all the selected components.
pub(in crate::shell) fn picked(shell: &mut Shell, items: &[Sel], set: &Set) -> bool {
    let comps: Vec<(usize, u64, String)> = components(&shell.session.project, items).into_iter().map(|(sheet, id, c)| (sheet, id, c.designator.clone())).collect();
    if comps.is_empty() {
        return false;
    }
    let mut names: Vec<String> = vec![];
    for (_, _, d) in &comps {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(d)) {
            names.push(d.clone());
        }
    }
    match &set.value {
        Value::String(text) if !text.trim().is_empty() => {
            shell.engine("sch.component.set_mpn", json!({"designators": names, "mpn": text.trim()}));
        }
        Value::String(_) | Value::Null => {
            for (sheet, id, _) in &comps {
                shell.engine("sch.component.remove_param", json!({"sheet": *sheet, "id": *id, "name": "MPN"}));
            }
        }
        Value::Object(o) => {
            let Some(mpn) = o.get("mpn").and_then(Value::as_str).map(str::trim).filter(|m| !m.is_empty()) else { return true };
            let mut p = serde_json::Map::new();
            p.insert("designators".into(), json!(names));
            p.insert("mpn".into(), json!(mpn));
            for key in ["manufacturer", "lcsc"] {
                if let Some(v) = o.get(key).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()) {
                    p.insert(key.into(), json!(v));
                }
            }
            shell.engine("sch.component.set_mpn", Value::Object(p));
        }
        _ => {}
    }
    true
}
