//! Schematic Tools and Design menu items that ask a question or show a table: Find Component,
//! Swap Parts, Set Net Class, the component rule check, netlist files and the
//! design rules editor. The work itself is engine commands (`sch_audit.rs`, `sch_design.rs`).

use super::dialog::{Part, Popup, Size, keep_focus, main_button};
use super::Shell;
use crate::view;
use egui::pos2;
use serde_json::json;

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Find,
    Swap,
    NetClass,
    NetColor,
}

#[derive(Default)]
pub(super) struct Sx {
    ask: Option<Ask>,
    a: String,
    b: String,
}

const NETLISTS: &[(&str, &str, &str, bool)] = &[
    ("sch.design.netlist_for_project.protel", "protel", "NET", false),
    ("sch.design.netlist_for_document.protel", "protel", "NET", true),
    ("sch.design.simulate.generate_netlist", "json", "json", false),
];

impl Shell {
    /// Commands this file owns; false for anything else.
    pub(super) fn sx_command(&mut self, command: &str) -> bool {
        match command {
            "sch.tools.find_component" => self.sx_ask(Ask::Find, ""),
            "sch.component.replace" => self.replace_ask(),
            "sch.tools.swap_parts" => self.sx_ask(Ask::Swap, ""),
            "sch.tools.set_net_class" => self.sx_ask(Ask::NetClass, ""),
            "sch.tools.net_color_override" => {
                use std::sync::atomic::Ordering::Relaxed;
                let on = !view::NET_OVERRIDE.fetch_xor(true, Relaxed);
                self.messages.push(format!("Net Color Override: {}", if on { "on" } else { "off" }));
                if on && view::NET_COLOR_MAP.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
                    self.sx_ask(Ask::NetColor, "");
                }
            }
            "sch.tools.set_net_color" => self.sx_ask(Ask::NetColor, ""),
            "sch.tools.annotation.number_schematic_sheets" | "sch.tools.reset_unique_identifiers" | "sch.design.make_schematic_library" | "sch.tools.mark_differential_pair_nets" => {
                self.engine(command, json!({}));
            }
            "sch.tools.component_rule_check" => match self.session.run(command, json!({})) {
                Ok(v) => {
                    let list = v["findings"].as_array().cloned().unwrap_or_default();
                    self.messages.push(format!("Component Rule Check: {} finding(s) in {} component(s)", list.len(), self.session.project.sch_components().count()));
                    self.messages.extend(list.iter().map(|f| format!("  {} ({})  fix: {}", f["message"].as_str().unwrap_or(""), f["rule"].as_str().unwrap_or(""), f["fix"].as_str().unwrap_or(""))).collect::<Vec<_>>());
                }
                Err(e) => self.messages.push(format!("Component Rule Check: {e}")),
            },
            "sch.design.design_rules" => match self.session.project.boards.len() {
                0 => self.messages.push("Design Rules: the project has no board yet (Design > Update PCB Document makes one); rules live on the board".into()),
                _ => {
                    let board = self.docs.iter().find_map(|d| d.board()).unwrap_or(0);
                    self.open_rules_editor(board);
                }
            },
            c if NETLISTS.iter().any(|n| n.0 == c) => {
                let Some(&(_, format, ext, document)) = NETLISTS.iter().find(|n| n.0 == c) else { return false };
                let name = self.session.project.name.clone();
                let mut p = json!({"format": format});
                if document && let Some(i) = self.sheet_index() { p["sheet"] = json!(i) }
                if self.session.path.is_some() {
                    p["path"] = json!(format!("Project Outputs/{}.{ext}", if name.is_empty() { "netlist" } else { &name }));
                }
                match self.session.run("sch.design.generate_netlist", p) {
                    Ok(v) => match v["path"].as_str() {
                        Some(path) => self.messages.push(format!("Netlist: wrote {} ({} parts, {} nets) to {path}", format, v["components"], v["nets"])),
                        None => self.messages.push(format!("Netlist: {} parts, {} nets; save the project to write it to a file", v["components"], v["nets"])),
                    },
                    Err(e) => self.messages.push(format!("Netlist: {e}")),
                }
            }
            _ => return false,
        }
        true
    }

    fn sx_ask(&mut self, ask: Ask, text: &str) {
        self.sx.ask = Some(ask);
        self.sx.a = text.into();
        self.sx.b.clear();
    }

    /// The question windows.
    pub(super) fn sx_windows(&mut self, ctx: &egui::Context) {
        let (ask, mut a, mut b) = (self.sx.ask, self.sx.a.clone(), self.sx.b.clone());
        if let Some(kind) = ask {
            let (mut go, mut cancel) = (false, false);
            let (title, hint, button) = match kind {
                Ask::Find => ("Find Component", "part of a designator, value, MPN or part name; * is a wildcard", "Find"),
                Ask::Swap => ("Swap Parts", "library part id for the selected components (same pin numbers), such as RES-0805", "Swap"),
                Ask::NetClass => ("Set Net Class", "net name, then the class", "Set"),
                Ask::NetColor => ("Net Color Override", "net name, then a color (#rrggbb or red, green, blue, yellow, orange, purple, cyan, magenta, grey, black); an empty color clears the net", "Set"),
            };
            let shown = Popup { id: "sch_question", title, subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
                Part::Body => {
                    ui.weak(hint);
                    let r = ui.text_edit_singleline(&mut a);
                    keep_focus(ui, &r);
                    if matches!(kind, Ask::NetClass | Ask::NetColor) {
                        ui.text_edit_singleline(&mut b);
                    }
                }
                Part::Buttons => {
                    go |= main_button(ui, button, true).clicked();
                    cancel |= super::dialog::button(ui, "Cancel").clicked();
                }
                Part::Status => {}
            });
            go |= shown.enter;
            self.sx.a = a.clone();
            self.sx.b = b.clone();
            if shown.close || cancel || go {
                self.sx.ask = None;
            }
            if go {
                self.sx_run(kind, a.trim(), b.trim());
            }
        }
    }

    fn sx_run(&mut self, kind: Ask, a: &str, b: &str) {
        match kind {
            Ask::Find => match self.session.run("sch.tools.find_component", json!({"query": a})) {
                Ok(v) => {
                    let n = v["count"].as_u64().unwrap_or(0);
                    self.messages.push(format!("Find Component: {n} match(es) for `{a}`{}", if n > 0 { ", selected" } else { "" }));
                    if let (Some(sheet), Some(at)) = (v["focus"]["sheet"].as_u64(), v["focus"]["at"].as_array()) {
                        let (x, y) = (at[0].as_f64().unwrap_or(0.0), at[1].as_f64().unwrap_or(0.0));
                        self.sx_show(sheet as usize, x, y);
                    }
                }
                Err(e) => self.messages.push(format!("Find Component: {e}")),
            },
            Ask::Swap => {
                let ds: Vec<String> = self.session.selection.iter().filter_map(|s| match s {
                    coppercraft_engine::Sel::Sheet { sheet, id } => self.session.project.sheets.get(*sheet).and_then(|sh| sh.items.iter().find(|i| i.id.0 == *id)).and_then(|i| match &i.kind {
                        coppercraft_model::sch::Kind::Component(c) => Some(c.designator.clone()),
                        _ => None,
                    }),
                    _ => None,
                }).collect();
                if ds.is_empty() {
                    self.messages.push("Swap Parts: select the components to swap first".into());
                } else {
                    self.engine("sch.tools.swap_parts", json!({"designators": ds, "part": a}));
                }
            }
            Ask::NetClass => {
                self.engine("sch.tools.set_net_class", json!({"net": a, "class": b}));
            }
            Ask::NetColor => {
                if a.is_empty() {
                    self.messages.push("Net Color Override: give the net name".into());
                } else if b.is_empty() {
                    view::NET_COLOR_MAP.lock().unwrap_or_else(|e| e.into_inner()).remove(a);
                    self.messages.push(format!("Net Color Override: cleared the color of {a}"));
                } else if let Some(c) = view::parse_colour(b) {
                    view::NET_COLOR_MAP.lock().unwrap_or_else(|e| e.into_inner()).insert(a.to_string(), c);
                    view::NET_OVERRIDE.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.messages.push(format!("Net Color Override: {a} is #{:02x}{:02x}{:02x}", c[0], c[1], c[2]));
                } else {
                    self.messages.push(format!("Net Color Override: `{b}` is not a color (#rrggbb or a basic name)"));
                }
            }
        }
    }

    /// Show sheet `sheet` centred on (x, y) nanometres, at a zoom that shows detail.
    fn sx_show(&mut self, sheet: usize, x: f64, y: f64) {
        let Some(i) = self.docs.iter().position(|d| d.sheet() == Some(sheet)) else { return };
        let d = &mut self.docs[i];
        d.centre = pos2(x as f32 / view::NM_PER_MIL, y as f32 / view::NM_PER_MIL);
        d.zoom = d.zoom.max(0.5);
        d.fit = None;
        self.active = i;
    }
}
