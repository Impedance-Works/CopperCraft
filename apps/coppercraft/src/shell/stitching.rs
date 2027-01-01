//! Tools > Teardrops and Tools > Via Stitching/Shielding: dialogs over pcb.teardrops,
//! pcb.via_stitch, pcb.via_shield and pcb.via_stitch.remove. Stitching can be limited to an
//! area picked with two clicks (Tool::StitchArea).

use super::dialog::{Part, Popup, Size, button, main_button};
use super::tools::{Click, Tool, len};
use super::{DocKind, Shell};
use crate::view;
use coppercraft_model::geom::Point;
use egui::{Color32, Stroke};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Win {
    Teardrops,
    Stitch,
    Shield,
    Remove,
}

/// The dialogs' settings, kept between uses.
pub struct Stitching {
    pub win: Option<Win>,
    remove: bool,
    vias: bool,
    tht: bool,
    smd: bool,
    selected: bool,
    length: String,
    width: String,
    net: String,
    grid: String,
    diameter: String,
    hole: String,
    /// Stitch only inside this rectangle (two corners); None stitches every pour of the net.
    area: Option<[Point; 2]>,
    shielded: Vec<String>,
    pitch: String,
    /// The net whose stitching vias Remove takes out; None is every net.
    remove_net: Option<String>,
}

impl Default for Stitching {
    fn default() -> Self {
        let s = String::new;
        Self { win: None, remove: false, vias: true, tht: true, smd: true, selected: false, length: "100".into(), width: "100".into(), net: s(), grid: "2.5mm".into(), diameter: s(), hole: s(), area: None, shielded: vec![], pitch: "1.5mm".into(), remove_net: None }
    }
}

/// An optional length field: blank leaves the engine's default (the net's via rule).
fn opt_len(s: &str) -> Value {
    if s.trim().is_empty() { Value::Null } else { json!(s.trim()) }
}

/// A teardrop size field as a fraction of the pad: "50", "50%" or "50 %" is 0.5, blank is 1.
fn pct(field: &str, t: &str) -> Result<f64, String> {
    let t = t.trim();
    if t.is_empty() {
        return Ok(1.0);
    }
    let num = t.strip_suffix('%').unwrap_or(t).trim();
    match num.parse::<f64>() {
        Ok(f) if (10.0..=500.0).contains(&f) => Ok(f / 100.0),
        Ok(_) => Err(format!("{field} is {num}%: write a percentage between 10 and 500 (100 is 100%)")),
        Err(_) => Err(format!("{field} {t:?} is not a percentage: write a number like 100 or 50%, or leave it blank for 100%")),
    }
}

fn teardrop_ready(s: &Stitching) -> bool {
    (s.vias || s.tht || s.smd) && (s.remove || pct("Length", &s.length).is_ok() && pct("Width", &s.width).is_ok())
}

fn teardrop_status(ui: &mut egui::Ui, win: Win, s: &Stitching) {
    if win == Win::Teardrops && !s.remove && let Err(e) = pct("Length", &s.length).and_then(|_| pct("Width", &s.width)) {
        ui.colored_label(solidcraft_theme::Tokens::get().error, e);
    }
}

fn mm(c: coppercraft_model::geom::Coord) -> String {
    format!("{:.2}", coppercraft_model::geom::to_mm(c))
}

impl Shell {
    fn board_nets(&self) -> Vec<String> {
        self.board_index().and_then(|b| self.session.project.boards.get(b)).map(|b| b.nets.iter().map(|n| n.name.clone()).collect()).unwrap_or_default()
    }

    /// The Tools menu entries; false for anything else.
    pub(super) fn stitch_command(&mut self, command: &str) -> bool {
        let win = match command {
            "pcb.tools.teardrops" => Win::Teardrops,
            "pcb.tools.via_stitching_shielding.add_stitching_to_net" => Win::Stitch,
            "pcb.tools.via_stitching_shielding.add_shielding" => Win::Shield,
            "pcb.tools.via_stitching_shielding.remove_stitching_vias" => Win::Remove,
            _ => return false,
        };
        if self.kind() != DocKind::Pcb {
            return false;
        }
        if self.stitch.net.is_empty() {
            let nets = self.board_nets();
            self.stitch.net = nets.iter().find(|n| n.eq_ignore_ascii_case("GND")).or(nets.first()).cloned().unwrap_or_default();
        }
        self.stitch.win = Some(win);
        true
    }

    /// The stitching area tool: first corner, then the second, then back to the dialog.
    pub(super) fn stitch_click(&mut self, at: Point, click: Click) -> bool {
        let Tool::StitchArea { first } = self.tool else { return false };
        match (click, first) {
            (Click::Right, _) => {
                self.tool = Tool::Select;
                self.stitch.win = Some(Win::Stitch);
            }
            (_, None) => self.tool = Tool::StitchArea { first: Some(at) },
            (_, Some(a)) => {
                self.stitch.area = Some([a, at]);
                self.tool = Tool::Select;
                self.stitch.win = Some(Win::Stitch);
            }
        }
        true
    }

    pub(super) fn stitch_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let Tool::StitchArea { first } = self.tool else { return false };
        let c = view::on_board(Color32::from_rgb(120, 170, 255));
        let font = egui::FontId::proportional(11.0);
        match first {
            Some(a) => {
                p.rect_stroke(egui::Rect::from_two_pos(xf.p(a), xf.p(at)), 0.0, Stroke::new(1.5, c), egui::StrokeKind::Middle);
                p.text(xf.p(at) + egui::vec2(10.0, 10.0), egui::Align2::LEFT_TOP, "Stitching area: second corner", font, c);
            }
            None => {
                p.text(xf.p(at) + egui::vec2(10.0, 10.0), egui::Align2::LEFT_TOP, "Stitching area: first corner", font, c);
            }
        }
        true
    }

    /// Screenshot hooks: `stitch:ok` presses the open dialog's OK, `stitch:remove` picks Remove
    /// in Teardrops, `stitch:pick` presses Pick area, `stitch:net=NAME`, `stitch:shield=NAME` and `stitch:grid=LEN` fill fields.
    pub(super) fn stitch_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("stitch:") else { return false };
        let s = &mut self.stitch;
        match c {
            "ok" => {
                if let Some(w) = s.win {
                    self.stitch_go(w);
                }
            }
            "remove" => s.remove = true,
            "pick" => {
                s.win = None;
                self.tool = Tool::StitchArea { first: None };
            }
            c => {
                if let Some(n) = c.strip_prefix("net=") {
                    s.net = n.into();
                } else if let Some(n) = c.strip_prefix("shield=") {
                    s.shielded.push(n.into());
                } else if let Some(g) = c.strip_prefix("grid=") {
                    s.grid = g.into();
                }
            }
        }
        true
    }

    pub(super) fn stitch_window(&mut self, ctx: &egui::Context) {
        let Some(win) = self.stitch.win else { return };
        if self.board_index().is_none() {
            self.stitch.win = None;
            return;
        }
        let nets = self.board_nets();
        let (mut go, mut pick, mut ready, mut cancel) = (false, false, false, false);
        let s = &mut self.stitch;
        let title = match win {
            Win::Teardrops => "Teardrops",
            Win::Stitch => "Add Stitching to Net",
            Win::Shield => "Add Shielding",
            Win::Remove => "Remove Stitching Vias",
        };
        let net_combo = |ui: &mut egui::Ui, id: &str, net: &mut String| {
            if let Some(Some(n)) = super::net_pick::combo(ui, id, Some(net.as_str()).filter(|n| !n.is_empty()), &nets, None) {
                *net = n;
            }
        };
        let shown = Popup { id: "stitching", title, subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                match win {
                    Win::Teardrops => {
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.remove, false, "Add");
                            ui.radio_value(&mut s.remove, true, "Remove");
                        });
                        ui.label("Objects");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut s.vias, "Vias");
                            ui.checkbox(&mut s.tht, "Through-hole pads");
                            ui.checkbox(&mut s.smd, "SMD pads");
                        });
                        ui.checkbox(&mut s.selected, "Only the selected objects");
                        ui.add_enabled_ui(!s.remove, |ui| {
                            egui::Grid::new("teardrop_size").num_columns(2).show(ui, |ui| {
                                ui.label("Length (% of pad)");
                                ui.add(egui::TextEdit::singleline(&mut s.length).desired_width(60.0));
                                ui.end_row();
                                ui.label("Width (% of pad)");
                                ui.add(egui::TextEdit::singleline(&mut s.width).desired_width(60.0));
                                ui.end_row();
                            });
                        });
                        ui.weak("Adding replaces the teardrops already there. Repour when you are done.");
                    }
                    Win::Stitch => {
                        egui::Grid::new("stitch").num_columns(2).show(ui, |ui| {
                            ui.label("Net");
                            net_combo(ui, "stitch_net", &mut s.net);
                            ui.end_row();
                            ui.label("Grid");
                            ui.add(egui::TextEdit::singleline(&mut s.grid).desired_width(80.0));
                            ui.end_row();
                            ui.label("Via diameter");
                            ui.add(egui::TextEdit::singleline(&mut s.diameter).hint_text("net rule").desired_width(80.0));
                            ui.end_row();
                            ui.label("Via hole");
                            ui.add(egui::TextEdit::singleline(&mut s.hole).hint_text("net rule").desired_width(80.0));
                            ui.end_row();
                            ui.label("Area");
                            ui.vertical(|ui| {
                                match s.area {
                                    Some([a, b]) => ui.label(format!("({}, {}) to ({}, {}) mm", mm(a.x.min(b.x)), mm(a.y.min(b.y)), mm(a.x.max(b.x)), mm(a.y.max(b.y)))),
                                    None => ui.label("All of the net's pours"),
                                };
                                ui.horizontal(|ui| {
                                    pick = ui.button("Pick area...").clicked();
                                    if s.area.is_some() && ui.button("Whole pour").clicked() {
                                        s.area = None;
                                    }
                                });
                            });
                            ui.end_row();
                        });
                        ui.weak("Vias go only inside the net's pour, clear of other copper.");
                    }
                    Win::Shield => {
                        egui::Grid::new("shield").num_columns(2).show(ui, |ui| {
                            ui.label("Shield with");
                            net_combo(ui, "shield_net", &mut s.net);
                            ui.end_row();
                            ui.label("Nets to fence");
                            ui.vertical(|ui| {
                                s.shielded.retain(|n| nets.contains(n));
                                let mut add = String::new();
                                ui.horizontal(|ui| {
                                    egui::ComboBox::from_id_salt("shield_add").selected_text("Add a net...").height(300.0).show_ui(ui, |ui| {
                                        for n in nets.iter().filter(|n| **n != s.net && !s.shielded.contains(n)) {
                                            ui.selectable_value(&mut add, n.clone(), n);
                                        }
                                    });
                                    if let Some(n) = super::net_pick::button(ui, "shield_add").filter(|n| *n != s.net && !s.shielded.contains(n)) {
                                        add = n;
                                    }
                                });
                                if !add.is_empty() {
                                    s.shielded.push(add);
                                }
                                let mut drop = None;
                                for (i, n) in s.shielded.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.label(n);
                                        if ui.small_button("x").clicked() {
                                            drop = Some(i);
                                        }
                                    });
                                }
                                if let Some(i) = drop {
                                    s.shielded.remove(i);
                                }
                            });
                            ui.end_row();
                            ui.label("Via pitch");
                            ui.add(egui::TextEdit::singleline(&mut s.pitch).desired_width(80.0));
                            ui.end_row();
                            ui.label("Via diameter");
                            ui.add(egui::TextEdit::singleline(&mut s.diameter).hint_text("net rule").desired_width(80.0));
                            ui.end_row();
                            ui.label("Via hole");
                            ui.add(egui::TextEdit::singleline(&mut s.hole).hint_text("net rule").desired_width(80.0));
                            ui.end_row();
                        });
                    }
                    Win::Remove => {
                        ui.label("Removes vias that only join pours: no track or arc on them, and in no pad of their net.");
                        if let Some(n) = super::net_pick::combo(ui, "unstitch_net", s.remove_net.as_deref(), &nets, Some("Every net")) {
                            s.remove_net = n;
                        }
                    }
                }
            }
            Part::Buttons => {
                ready = match win {
                    Win::Teardrops => teardrop_ready(s),
                    Win::Stitch => !s.net.is_empty() && len(&s.grid).is_some_and(|g| g > 0),
                    Win::Shield => !s.net.is_empty() && !s.shielded.is_empty(),
                    Win::Remove => true,
                };
                go |= main_button(ui, "OK", ready).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => teardrop_status(ui, win, s),
        });
        // Removing takes a click, not Enter.
        let removes = win == Win::Remove || win == Win::Teardrops && s.remove;
        go |= shown.enter && ready && !removes;
        if shown.close || cancel {
            self.stitch.win = None;
        }
        if pick {
            self.stitch.win = None;
            self.messages.push("Stitching area: click two corners (right click goes back)".into());
            self.tool = Tool::StitchArea { first: None };
        } else if go {
            self.stitch_go(win);
        }
    }

    /// Run the dialog's command. The dialog stays open if the engine refuses, so the reason
    /// in Messages can be acted on.
    fn stitch_go(&mut self, win: Win) {
        let Some(board) = self.board_index() else { return };
        let sizes = if win == Win::Teardrops && !self.stitch.remove {
            match pct("Length", &self.stitch.length).and_then(|l| pct("Width", &self.stitch.width).map(|w| (l, w))) {
                Ok(sizes) => Some(sizes),
                Err(e) => {
                    self.messages.push(format!("Teardrops: {e}"));
                    return;
                }
            }
        } else {
            None
        };
        let s = &self.stitch;
        let (id, p) = match win {
            Win::Teardrops => {
                let objects: Vec<&str> = [(s.vias, "vias"), (s.tht, "tht"), (s.smd, "smd")].into_iter().filter(|o| o.0).map(|o| o.1).collect();
                let mut p = json!({"board": board, "action": if s.remove { "remove" } else { "add" }, "objects": objects, "scope": if s.selected { "selected" } else { "all" }});
                if let Some((length, width)) = sizes {
                    p["length"] = json!(length);
                    p["width"] = json!(width);
                }
                ("pcb.teardrops", p)
            }
            Win::Stitch => {
                let mut p = json!({"board": board, "net": s.net, "grid": s.grid.trim(), "diameter": opt_len(&s.diameter), "hole": opt_len(&s.hole)});
                if let Some([a, b]) = s.area {
                    p["area"] = json!([[a.x, a.y], [b.x, b.y]]);
                }
                ("pcb.via_stitch", p)
            }
            Win::Shield => ("pcb.via_shield", json!({"board": board, "net": s.net, "nets": s.shielded, "pitch": s.pitch.trim(), "diameter": opt_len(&s.diameter), "hole": opt_len(&s.hole)})),
            Win::Remove => ("pcb.via_stitch.remove", json!({"board": board, "net": s.remove_net})),
        };
        self.engine_job(id, p, |shell, done| {
            if done.is_some() {
                shell.stitch.win = None;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::DocKind;
    use crate::shell::focus::tests::Rig;

    #[test]
    fn teardrop_sizes_are_percentages_and_bad_text_is_refused() {
        assert_eq!(pct("Length", "100"), Ok(1.0));
        assert_eq!(pct("Length", ""), Ok(1.0));
        assert_eq!(pct("Width", "50 %"), Ok(0.5));
        assert_eq!(pct("Width", "50%"), Ok(0.5));
        assert!(pct("Length", "abc").unwrap_err().contains("not a percentage"));
        assert!(pct("Length", "5").unwrap_err().contains("between 10 and 500"));
    }

    #[test]
    fn a_teardrop_size_that_is_not_a_percentage_keeps_the_dialog_open() {
        let mut rig = Rig::new(DocKind::Pcb);
        rig.s.stitch.win = Some(Win::Teardrops);
        rig.s.stitch.length = "abc".into();
        assert!(rig.s.stitch_dev("stitch:ok"));
        assert_eq!(rig.s.stitch.win, Some(Win::Teardrops), "the dialog stays open to mend the field");
        assert!(rig.s.messages.last().is_some_and(|m| m.contains("Length") && m.contains("not a percentage")), "{:?}", rig.s.messages.last());
    }
}
