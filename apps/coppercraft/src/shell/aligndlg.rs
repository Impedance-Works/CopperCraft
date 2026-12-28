//! Edit > Align: Align To Grid, Move All Components Origin To Grid, the Align... dialog (also
//! Tools > Component Placement > Align Components) and Position Component Text.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::Shell;
use serde_json::json;

/// One axis of the Align dialog: which `edit.align` mode it runs, if any.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Keep,
    Low,
    Centre,
    High,
    Spread,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Win {
    Align,
    Text,
}

pub struct AlignDlg {
    win: Option<Win>,
    h: Axis,
    v: Axis,
    /// Position Component Text: the cell (column, row) for each text, or None to leave it.
    designator: Option<(i8, i8)>,
    comment: Option<(i8, i8)>,
    /// Set by the `align:ok` screenshot hook: press OK on the next frame.
    ok: bool,
    /// Choose Footprint (fp_choose.rs).
    pub(super) footprint: Option<super::fp_choose::Chooser>,
    /// The parts that need a footprint (need_footprint.rs).
    pub(super) need: Option<super::need_footprint::NeedFootprint>,
    /// Contribute Part (contribute.rs).
    pub(super) contribute: Option<super::contribute::Contribute>,
    /// Design > Netlist > Netlist Manager (netdlg.rs).
    pub(super) nets: super::netdlg::NetDlg,
    /// Place > Via on two or more nets: the via waiting for its net (via_pick.rs).
    pub(super) via: Option<super::via_pick::ViaPick>,
    /// Tools > Polygon Pours > Polygon Manager (pour_mgr.rs).
    pub(super) pours: super::pour_mgr::PourMgr,
}

impl Default for AlignDlg {
    fn default() -> Self {
        Self { win: None, h: Axis::Keep, v: Axis::Keep, designator: Some((0, 1)), comment: None, ok: false, footprint: None, need: None, contribute: None, nets: Default::default(), via: None, pours: Default::default() }
    }
}

const CELLS: [[&str; 3]; 3] = [["top-left", "top", "top-right"], ["left", "center", "right"], ["bottom-left", "bottom", "bottom-right"]];

fn cell_name(c: (i8, i8)) -> &'static str {
    CELLS[(1 - c.1) as usize][(c.0 + 1) as usize]
}

impl Shell {
    pub(super) fn align_command(&mut self, command: &str) -> bool {
        let board = self.board_index();
        match command {
            "edit.align.align_to_grid" => {
                if self.session.selection.is_empty() {
                    self.messages.push("Align To Grid: select something first".into());
                    return true;
                }
                let grid = super::panels::grid_param(if board.is_some() { super::prefs::board_grid() } else { super::prefs::sheet_grid() }, self.units_mm);
                self.engine_start("edit.align.align_to_grid", json!({"grid": grid}));
            }
            "edit.align.move_all_components_origin_to_grid" => {
                let Some(b) = board else { return false };
                let grid = super::panels::grid_param(super::prefs::board_grid(), self.units_mm);
                self.engine_start("edit.align.move_all_components_origin_to_grid", json!({"board": b, "grid": grid}));
            }
            "pcb.designators.tidy" | "pcb.silk.tidy" => {
                let Some(b) = board else { return false };
                self.engine_start(command, json!({"board": b}));
            }
            "edit.align.align" | "pcb.tools.component_placement.align_components" => self.align.win = Some(Win::Align),
            "edit.align.position_component_text" => {
                if board.is_none() {
                    return false;
                }
                self.align.win = Some(Win::Text);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn align_window(&mut self, ctx: &egui::Context) {
        self.nets_window(ctx);
        self.need_window(ctx);
        self.contribute_window(ctx);
        self.footprint_window(ctx);
        let Some(win) = self.align.win else { return };
        let board = self.board_index();
        if win == Win::Text && board.is_none() {
            self.align.win = None;
            return;
        }
        let a = &mut self.align;
        let (mut go, mut cancel) = (std::mem::take(&mut a.ok), false);
        let title = if win == Win::Align { "Align Objects" } else { "Position Component Text" };
        let shown = Popup { id: "align_dlg", title, subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                match win {
                    Win::Align => {
                        ui.columns(2, |cols| {
                            cols[0].strong("Horizontal");
                            for (x, l) in [(Axis::Keep, "No change"), (Axis::Low, "Left"), (Axis::Centre, "Centre"), (Axis::High, "Right"), (Axis::Spread, "Space equally")] {
                                cols[0].radio_value(&mut a.h, x, l);
                            }
                            cols[1].strong("Vertical");
                            for (x, l) in [(Axis::Keep, "No change"), (Axis::High, "Top"), (Axis::Centre, "Centre"), (Axis::Low, "Bottom"), (Axis::Spread, "Space equally")] {
                                cols[1].radio_value(&mut a.v, x, l);
                            }
                        });
                        ui.weak("Lines up the selected objects by their outlines. Space equally needs three or more.");
                    }
                    Win::Text => {
                        ui.weak("Moves the text of the selected parts (every part when none is selected) around each part's courtyard.");
                        ui.columns(2, |cols| {
                            let [c0, c1] = cols else { return };
                            for (ui, name, slot) in [(c0, "Designator", &mut a.designator), (c1, "Comment", &mut a.comment)] {
                                ui.strong(name);
                                egui::Grid::new(("pct", name)).spacing([4.0, 4.0]).show(ui, |ui| {
                                    for row in [1i8, 0, -1] {
                                        for col in [-1i8, 0, 1] {
                                            let on = *slot == Some((col, row));
                                            let (rect, r) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                                            let v = ui.style().interact_selectable(&r, on);
                                            let c = if on { ui.visuals().selection.stroke.color } else { v.fg_stroke.color };
                                            if on { ui.painter().circle_filled(rect.center(), 6.0, c); } else { ui.painter().circle_stroke(rect.center(), 6.0, egui::Stroke::new(1.5, c)); }
                                            if r.on_hover_text(cell_name((col, row))).clicked() {
                                                *slot = Some((col, row));
                                            }
                                        }
                                        ui.end_row();
                                    }
                                });
                                let mut keep = slot.is_none();
                                if ui.checkbox(&mut keep, "No change").changed() {
                                    *slot = if keep { None } else { Some((0, 1)) };
                                }
                            }
                        });
                    }
                }
            }
            Part::Buttons => {
                go |= main_button(ui, "OK", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        go |= shown.enter;
        if shown.close || cancel {
            self.align.win = None;
        }
        if !go {
            return;
        }
        match win {
            Win::Align => {
                let (h, v) = (self.align.h, self.align.v);
                let hm = match h {
                    Axis::Low => Some("left"),
                    Axis::Centre => Some("hcenter"),
                    Axis::High => Some("right"),
                    Axis::Spread => Some("distribute_h"),
                    Axis::Keep => None,
                };
                let vm = match v {
                    Axis::Low => Some("bottom"),
                    Axis::Centre => Some("vcenter"),
                    Axis::High => Some("top"),
                    Axis::Spread => Some("distribute_v"),
                    Axis::Keep => None,
                };
                self.engine_each([hm, vm].into_iter().flatten().map(|m| ("edit.align", json!({"mode": m}))));
            }
            Win::Text => {
                let Some(b) = board else { return };
                let mut p = json!({"board": b});
                if let Some(c) = self.align.designator {
                    p["designator"] = json!(cell_name(c));
                }
                if let Some(c) = self.align.comment {
                    p["comment"] = json!(cell_name(c));
                }
                if p.get("designator").is_none() && p.get("comment").is_none() {
                    self.messages.push("Position Component Text: pick a spot for the designator or the comment".into());
                    return;
                }
                self.engine_start("edit.align.position_component_text", p);
            }
        }
        self.align.win = None;
    }

    /// Screenshot hooks: `align:h=left|centre|right|spread`, `align:v=...`, `align:ok`,
    /// `pct:designator=top-left|...|none`, `pct:comment=...`.
    pub(super) fn align_dev(&mut self, c: &str) -> bool {
        if self.footprint_dev(c) || self.need_dev(c) || self.contribute_dev(c) || self.nets_dev(c) {
            return true;
        }
        let axis = |v: &str| match v {
            "left" | "bottom" => Axis::Low,
            "centre" | "center" => Axis::Centre,
            "right" | "top" => Axis::High,
            "spread" => Axis::Spread,
            _ => Axis::Keep,
        };
        let cell = |v: &str| CELLS.iter().enumerate().find_map(|(r, row)| row.iter().position(|n| *n == v).map(|col| (col as i8 - 1, 1 - r as i8)));
        if let Some(v) = c.strip_prefix("align:h=") {
            self.align.h = axis(v);
        } else if let Some(v) = c.strip_prefix("align:v=") {
            self.align.v = axis(v);
        } else if c == "align:ok" {
            self.align.ok = true;
        } else if let Some(v) = c.strip_prefix("pct:designator=") {
            self.align.designator = cell(v);
        } else if let Some(v) = c.strip_prefix("pct:comment=") {
            self.align.comment = cell(v);
        } else {
            return false;
        }
        true
    }
}
