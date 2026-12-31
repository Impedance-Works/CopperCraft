//! The Panelize dialog, with a live preview. From a board (File > New > Panel..., or Place >
//! Embedded Board Array/Panelize on a plain board) it makes a new panel document with
//! pcb.panel.new; on a panel it lays that panel out again with pcb.panel.auto. The preview runs
//! the command on a scratch copy of the project, so what it shows is what OK makes, and a refusal
//! shows in the dialog before anything changes.

mod picture;
mod strips;

use super::dialog::{Part, Popup, Size, button, main_button};
use super::{DocKind, Shell};
use coppercraft_model::pcb::Board;
use egui::{Color32, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use strips::{StripText, Values};

const SIDES: &[(&str, &str)] = &[("top_bottom", "Top and bottom"), ("left_right", "Left and right"), ("all", "All four sides"), ("none", "None")];
const SEPS: &[(&str, &str)] = &[("mousebite", "Mouse bites"), ("tab", "Plain tabs"), ("vscore", "V-score")];
/// The width of the form's labels and of its boxes.
const LABEL: f32 = 86.0;
const BOX: f32 = 210.0;

/// The dialog's settings (kept between uses) and the last preview.
pub struct PanelDlg {
    pub open: bool,
    /// The board the panel holds copies of.
    board: usize,
    /// The panel being laid out again; none to make a new one.
    panel: Option<usize>,
    /// The Name box: the default name until the person types one of their own.
    name: String,
    typed: bool,
    /// The Cols x rows box: "3 x 2".
    grid: String,
    gap: String,
    rail: String,
    sides: String,
    separation: String,
    preset: String,
    fiducials: bool,
    /// Dot, mask opening, from the edge and from the end; blank for the default.
    dots: [String; 4],
    tooling: bool,
    /// None: the preset's own choice (JLCPCB asks for the marks).
    vcut_marks: Option<bool>,
    text: StripText,
    /// The text for the next new panel: what the last one was given.
    new_text: StripText,
    /// What the text can show, from the last panel that could be made.
    values: Values,
    /// The params the preview was made from, and what the command made of them on a scratch copy.
    preview: Option<(Value, Result<Made, String>)>,
}

/// The panel the command made: as drawn (its text filled in), the board it holds copies of, and
/// the command's result.
struct Made {
    panel: Board,
    child: Board,
    result: Value,
}

impl Default for PanelDlg {
    fn default() -> Self {
        let s = String::new;
        Self { open: false, board: 0, panel: None, name: s(), typed: false, grid: "3 x 2".into(), gap: s(), rail: s(), sides: "top_bottom".into(), separation: "mousebite".into(), preset: "JLCPCB".into(), fiducials: true, dots: Default::default(), tooling: true, vcut_marks: None, text: StripText::default(), new_text: StripText::default(), values: vec![], preview: None }
    }
}

impl PanelDlg {
    fn command(&self) -> &'static str {
        if self.panel.is_some() { "pcb.panel.auto" } else { "pcb.panel.new" }
    }

    /// The columns and rows asked for; 0 for one that is not a number.
    fn copies(&self) -> (u32, u32) {
        let mut n = self.grid.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap_or(0));
        let two = (n.next().unwrap_or(0), n.next().unwrap_or(0));
        if n.next().is_some() { (0, 0) } else { two }
    }

    /// Whether the panel has a top and bottom strip, for text.
    fn strips(&self) -> bool {
        matches!(self.sides.as_str(), "top_bottom" | "all")
    }

    /// The new panel's default name for the rows and columns asked for.
    fn default_name(&self, project: &coppercraft_model::Project) -> String {
        let (cols, rows) = self.copies();
        project.boards.get(self.board).map_or_else(String::new, |b| coppercraft_engine::commands::panel_name(project, &b.name, rows.saturating_mul(cols)))
    }

    /// `fiducials`: every measure named, so that a box emptied goes back to the default.
    fn dots_param(&self) -> Value {
        let named = DOTS.iter().zip(&self.dots).map(|(d, v)| (d.0.to_string(), json!(if v.trim().is_empty() { "preset" } else { v.trim() })));
        if self.fiducials { Value::Object(named.collect()) } else { json!(false) }
    }

    /// The command's params; blank fields take the preset's numbers.
    fn params(&self) -> Value {
        let (cols, rows) = self.copies();
        let mut rails = json!({"sides": self.sides});
        if !self.rail.trim().is_empty() {
            rails["width"] = json!(self.rail.trim());
        }
        let mut p = json!({"board": self.panel.unwrap_or(self.board), "rows": rows, "cols": cols, "rails": rails, "separation": self.separation, "preset": self.preset,
            "fiducials": self.dots_param(), "tooling_holes": self.tooling, "strip_text": self.text.params(self.strips())});
        if self.panel.is_none() && self.typed && !self.name.trim().is_empty() {
            p["name"] = json!(self.name.trim());
        }
        if !self.gap.trim().is_empty() {
            p["gap"] = json!(self.gap.trim());
        }
        if let (Some(m), "vscore") = (self.vcut_marks, self.separation.as_str()) {
            p["vcut_marks"] = json!(m);
        }
        p
    }
}

impl Shell {
    /// Place > Embedded Board Array/Panelize and Design > Panelization (lay out the open panel,
    /// or panel the open board) and File > New > Panel... (always a new panel); false for anything else.
    pub(super) fn panelize_command(&mut self, command: &str) -> bool {
        let new = command == "app.new.panel";
        if !new && (!matches!(command, "pcb.place.embedded_board_array_panelize" | "pcb.design.panelization") || self.kind() != DocKind::Pcb) {
            return false;
        }
        let boards = &self.session.project.boards;
        let open = if self.kind() == DocKind::Pcb { self.board_index() } else { None };
        // The open panel's board, the open board, else the project's first plain board.
        let panel = open.filter(|b| !boards[*b].arrays.is_empty());
        let child = |p: usize| boards[p].arrays.first().and_then(|a| coppercraft_model::panel::child(&self.session.project, a).ok()).map(|x| x.0);
        let Some(b) = panel.and_then(child).or(open.filter(|_| panel.is_none())).or_else(|| boards.iter().position(|b| b.arrays.is_empty() && !b.outline.is_empty())) else {
            self.messages.push("Panelize: the project has no board with an outline to panel (Design > Board Shape first)".into());
            return true;
        };
        let d = &mut self.panel_dlg;
        d.board = b;
        d.panel = if new { None } else { panel };
        if let Some(a) = d.panel.and_then(|p| boards[p].arrays.first()) {
            d.grid = format!("{} x {}", a.cols, a.rows);
        }
        if let Some(p) = d.panel {
            let f = coppercraft_engine::commands::Fiducials::of(&boards[p]);
            d.dots = [f.size, f.mask, f.from_edge, f.from_end].map(|v| v.map_or_else(String::new, |v| format!("{}mm", coppercraft_model::geom::to_mm(v))));
        }
        d.text = d.panel.map_or_else(|| d.new_text.clone(), |p| StripText::of(&boards[p]));
        d.values = strips::values(&self.session.project, d.panel.unwrap_or(b));
        self.panel_dlg.typed = false;
        self.panel_dlg.preview = None;
        self.panel_dlg.open = true;
        true
    }

    /// Screenshot hooks: `panel:rows=N`, `panel:cols=N`, `panel:name=TEXT`, `panel:sep=vscore`, `panel:sides=all`,
    /// `panel:gap=LEN`, `panel:dots=SIZE,MASK,EDGE,END`, `panel:preset=PCBWay`, `panel:top=TEXT`, `panel:bottom=TEXT`, `panel:side=bottom_silk`,
    /// `panel:align=left`, `panel:height=LEN`, `panel:ok`.
    pub(super) fn panelize_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("panel:") else { return false };
        let d = &mut self.panel_dlg;
        match c.split_once('=') {
            Some(("rows", v)) => d.grid = format!("{} x {v}", d.copies().0),
            Some(("cols", v)) => d.grid = format!("{v} x {}", d.copies().1),
            Some(("top", v)) => d.text.top = v.into(),
            Some(("bottom", v)) => d.text.bottom = v.into(),
            Some(("side", v)) => d.text.layer = v.into(),
            Some(("align", v)) => d.text.align = v.into(),
            Some(("height", v)) => d.text.height = v.into(),
            Some(("name", v)) => (d.name, d.typed) = (v.into(), true),
            Some(("sep", v)) => d.separation = v.into(),
            Some(("sides", v)) => d.sides = v.into(),
            Some(("gap", v)) => d.gap = v.into(),
            Some(("dots", v)) => v.split(',').zip(&mut d.dots).for_each(|(v, to)| *to = v.into()),
            Some(("preset", v)) => d.preset = v.into(),
            _ if c == "ok" => self.panelize_go(),
            _ => return false,
        }
        true
    }

    fn panelize_preview(&mut self) {
        if !self.panel_dlg.typed {
            self.panel_dlg.name = self.panel_dlg.default_name(&self.session.project);
        }
        let p = self.panel_dlg.params();
        if self.panel_dlg.preview.as_ref().is_some_and(|(k, _)| *k == p) {
            return;
        }
        let mut s = coppercraft_engine::session();
        s.project = self.session.project.clone();
        let mut values = None;
        let made = s.run(self.panel_dlg.command(), p.clone()).map_err(|e| e.to_string()).and_then(|r| {
            let pi = r["board"].as_u64().unwrap_or(0) as usize;
            let panel = coppercraft_model::panel::own_text(&s.project, pi).or_else(|| Some((**s.project.boards.get(pi)?).clone())).ok_or("no panel made")?;
            let child = s.project.boards.get(self.panel_dlg.board).map(|b| (**b).clone()).ok_or("no board")?;
            values = Some(strips::values(&s.project, pi));
            Ok(Made { panel, child, result: r })
        });
        if let Some(v) = values {
            self.panel_dlg.values = v;
        }
        self.panel_dlg.preview = Some((p, made));
    }

    pub(super) fn panelize_window(&mut self, ctx: &egui::Context) {
        if !self.panel_dlg.open {
            return;
        }
        if self.session.project.boards.get(self.panel_dlg.board).is_none() {
            self.panel_dlg.open = false;
            return;
        }
        self.panelize_preview();
        let boards = &self.session.project.boards;
        let title = match self.panel_dlg.panel.and_then(|p| boards.get(p)) {
            Some(p) => format!("Lay out {}", p.name),
            None => format!("Panelize {}", boards[self.panel_dlg.board].name),
        };
        let default_name = self.panel_dlg.default_name(&self.session.project);
        let (mut go, mut cancel) = (false, false);
        let d = &mut self.panel_dlg;
        let ready = matches!(d.preview, Some((_, Ok(_))));
        let shown = Popup { id: "panelize", title: &title, subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(LABEL + BOX + 10.0);
                        layout(ui, d, &default_name);
                    });
                    ui.add_space(12.0);
                    // Beside the boxes, where it is seen without scrolling.
                    ui.vertical(|ui| {
                        preview(ui, d.preview.as_ref().map(|x| &x.1));
                        complaints(ui, d.preview.as_ref().map(|x| &x.1));
                    });
                });
                ui.separator();
                let there = d.strips();
                strips::show(ui, &mut d.text, &d.values, there);
            }
            Part::Buttons => {
                go |= main_button(ui, "OK", ready).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        if shown.close || cancel {
            self.panel_dlg.open = false;
        }
        if go || shown.enter && ready {
            self.panelize_go();
        }
    }

    /// Make the panel and show it. The dialog stays open if the engine refuses.
    fn panelize_go(&mut self) {
        let p = self.panel_dlg.params();
        self.engine_job(self.panel_dlg.command(), p, |shell, r| {
            let Some(r) = r else { return };
            let d = &mut shell.panel_dlg;
            d.open = false;
            if d.panel.is_none() {
                d.new_text = d.text.clone();
            }
            let pi = r["board"].as_u64().unwrap_or(0) as usize;
            if let Some(i) = shell.docs.iter().position(|d| d.board() == Some(pi)) {
                shell.active = i;
            }
        });
    }
}

/// A drop-down of `opts` (what the command takes, what the box says).
fn combo(ui: &mut egui::Ui, id: &str, v: &mut String, opts: &[(&str, &str)], width: f32) {
    let shown = opts.iter().find(|o| o.0 == v.as_str()).map_or(v.as_str(), |o| o.1).to_string();
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(width).show_ui(ui, |ui| {
        for (k, label) in opts {
            ui.selectable_value(v, k.to_string(), *label);
        }
    });
}

/// The fiducial boxes: the command's name for each, the label and what it is.
const DOTS: [(&str, &str, &str); 4] = [
    ("size", "Dot", "Across the copper dot"),
    ("mask", "Mask opening", "Across the opening in the solder mask round the dot"),
    ("from_edge", "From edge", "From the panel edge to the dot's centre"),
    ("from_end", "From end", "From the end of the strip to the dot's centre"),
];

/// The form on the left: what goes on the panel and how it comes apart.
fn layout(ui: &mut egui::Ui, d: &mut PanelDlg, default_name: &str) {
    let hinted = |ui: &mut egui::Ui, v: &mut String, hint: &str, on: bool| {
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, Tokens::get().control_border);
        ui.add_enabled(on, egui::TextEdit::singleline(v).hint_text(hint).desired_width(BOX).margin(egui::Margin::symmetric(8, 5))).changed()
    };
    let (gap, strip) = coppercraft_engine::commands::panel_lengths(&d.preset, d.separation == "vscore").unwrap_or_default();
    let of = |v: String| format!("{v} ({})", d.preset);
    let (gap, strip) = (of(gap), of(strip));
    ui.label(egui::RichText::new("Layout").strong());
    egui::Grid::new("panelize_grid").num_columns(2).min_col_width(LABEL).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
        if d.panel.is_none() {
            ui.label("Name");
            d.typed |= hinted(ui, &mut d.name, default_name, true);
            ui.end_row();
        }
        ui.label("Cols x rows");
        hinted(ui, &mut d.grid, "3 x 2", true);
        ui.end_row();
        ui.label("Separation");
        combo(ui, "panel_sep", &mut d.separation, SEPS, BOX);
        ui.end_row();
        ui.label("Gap");
        hinted(ui, &mut d.gap, &gap, d.separation != "vscore");
        ui.end_row();
        ui.label("Strips");
        combo(ui, "panel_sides", &mut d.sides, SIDES, BOX);
        ui.end_row();
        ui.label("Strip width");
        hinted(ui, &mut d.rail, &strip, d.sides != "none");
        ui.end_row();
        ui.label("Preset");
        combo(ui, "panel_preset", &mut d.preset, &[("JLCPCB", "JLCPCB"), ("PCBWay", "PCBWay")], BOX);
        ui.end_row();
    });
    ui.checkbox(&mut d.fiducials, "Fiducials");
    if d.fiducials && d.sides != "none" {
        let own = coppercraft_engine::commands::fiducial_lengths(&d.preset, &d.dots[0]).unwrap_or_default();
        let of = |v: String| format!("{v} ({})", d.preset);
        let hints = [of(own[0].clone()), of(own[1].clone()), "Middle of the strip".into(), of(own[2].clone())];
        egui::Grid::new("panelize_dots").num_columns(2).min_col_width(LABEL).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
            for ((d, v), hint) in DOTS.iter().zip(&mut d.dots).zip(&hints) {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.label(d.1).on_hover_text(d.2);
                });
                hinted(ui, v, hint, true);
                ui.end_row();
            }
        });
    }
    ui.checkbox(&mut d.tooling, "Tooling holes");
    if d.separation == "vscore" {
        let mut on = d.vcut_marks.unwrap_or(d.preset == "JLCPCB");
        if ui.checkbox(&mut on, "Mark V-CUT on the outline layer").changed() {
            d.vcut_marks = Some(on);
        }
    }
    if d.panel.is_some() {
        ui.weak("Laying out again replaces the arrays, outline and what the last layout made; your own objects stay.");
    }
}

/// The picture on the right, with what is on the panel under it.
fn preview(ui: &mut egui::Ui, made: Option<&Result<Made, String>>) {
    let (resp, p) = ui.allocate_painter(vec2(ui.available_width(), 320.0), egui::Sense::hover());
    p.rect_filled(resp.rect, 2.0, picture::GROUND);
    match made {
        Some(Ok(m)) => {
            picture::draw(&p, resp.rect.shrink(12.0), &m.panel, &m.child);
            let r = &m.result;
            let mm = |i: usize| (r["size_mm"][i].as_f64().unwrap_or(0.0) * 100.0).round() / 100.0;
            let parts: Vec<String> = [("tabs", "tabs"), ("vscores", "V-score lines"), ("fiducials", "fiducials"), ("tooling_holes", "tooling holes")]
                .iter()
                .filter_map(|(k, l)| r[*k].as_u64().filter(|n| *n > 0).map(|n| format!("{n} {l}")))
                .collect();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} {}, {} x {} mm", r["copies"], if r["copies"] == 1 { "copy" } else { "copies" }, mm(0), mm(1)));
                ui.weak(parts.join(", "));
            });
        }
        Some(Err(_)) => {
            p.text(resp.rect.center(), egui::Align2::CENTER_CENTER, "No panel", egui::FontId::proportional(14.0), Color32::GRAY);
            ui.weak("Nothing to show yet");
        }
        None => {}
    }
}

/// Why no panel can be made, or what the one shown leaves out.
fn complaints(ui: &mut egui::Ui, made: Option<&Result<Made, String>>) {
    let t = Tokens::get();
    match made {
        Some(Ok(m)) => {
            if let Some(a) = m.result["fiducial_advice"].as_str() {
                ui.weak(a);
            }
            egui::ScrollArea::vertical().id_salt("panelize_warnings").max_height(110.0).show(ui, |ui| {
                for w in m.result["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    ui.colored_label(t.warning, w);
                }
            });
        }
        Some(Err(e)) => {
            ui.colored_label(t.error, e);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Name box follows Rows and Columns until a name is typed, and says what OK will make.
    #[test]
    fn the_name_follows_the_copies_until_one_is_typed() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        let board = shell.session.project.boards[0].name.clone();
        let made = |s: &Shell| s.panel_dlg.preview.as_ref().unwrap().1.as_ref().unwrap().panel.name.clone();
        let named = |s: &mut Shell, set: &[&str]| {
            for c in set {
                assert!(s.panelize_dev(c));
            }
            s.panelize_preview();
            s.panel_dlg.name.clone()
        };
        assert!(shell.panelize_command("app.new.panel"));
        assert_eq!(named(&mut shell, &["panel:rows=3", "panel:cols=4"]), format!("{board}-x12"));
        assert_eq!(named(&mut shell, &["panel:cols=2"]), format!("{board}-x6"));
        assert_eq!(made(&shell), format!("{board}-x6"));
        assert_eq!(named(&mut shell, &["panel:name=Mine", "panel:cols=5"]), "Mine");
        assert_eq!(made(&shell), "Mine");
        // Taken by a panel already in the project.
        shell.session.run("pcb.panel.new", json!({"board": 0, "rows": 3, "cols": 5})).unwrap();
        assert!(shell.panelize_command("app.new.panel"));
        assert_eq!(named(&mut shell, &[]), format!("{board}-x15-2"));
        assert_eq!(made(&shell), format!("{board}-x15-2"));
    }

    /// The fiducial boxes reach the panel, and show what it has when it is laid out again.
    #[test]
    fn the_fiducial_boxes_set_the_dots_and_show_them_again() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        let make = |s: &mut Shell| {
            let (command, p) = (s.panel_dlg.command(), s.panel_dlg.params());
            s.session.run(command, p).unwrap()["board"].as_u64().unwrap() as usize
        };
        assert!(shell.panelize_command("app.new.panel"));
        assert!(shell.panelize_dev("panel:dots=1.5mm,,,12mm"));
        let hint = |dot: &str| coppercraft_engine::commands::fiducial_lengths("JLCPCB", dot).unwrap()[1].clone();
        assert_eq!(["", "1.5mm", "2mm", "mm"].map(hint), ["2mm", "2.5mm", "3mm", "2mm"], "the opening a dot gets");
        let pi = make(&mut shell);
        shell.rebuild_docs();
        shell.active = shell.docs.iter().position(|d| d.board() == Some(pi)).unwrap();
        shell.panel_dlg.dots = Default::default();
        assert!(shell.panelize_command("pcb.design.panelization"));
        assert_eq!(shell.panel_dlg.dots, ["1.5mm", "", "", "12mm"].map(String::from));
        // An emptied box goes back to the default.
        shell.panel_dlg.dots[0].clear();
        make(&mut shell);
        let has = coppercraft_engine::commands::Fiducials::of(&shell.session.project.boards[pi]);
        assert_eq!((has.size, has.from_end), (None, Some(12_000_000)));
    }

    /// The strip boxes: filled in for a new panel, the panel's own when it is laid out again, and
    /// the panel holds what they say.
    #[test]
    fn the_strip_boxes_make_the_text_and_show_it_again() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        let set = |s: &mut Shell, c: &[&str]| c.iter().for_each(|c| assert!(s.panelize_dev(c), "{c}"));
        let shows = |s: &Shell| -> Vec<String> {
            let made = s.panel_dlg.preview.as_ref().unwrap().1.as_ref().unwrap_or_else(|e| panic!("{e}"));
            made.result["strip_text"].as_array().unwrap().iter().map(|t| t["shows"].as_str().unwrap().to_string()).collect()
        };
        assert!(shell.panelize_command("app.new.panel"));
        shell.panelize_preview();
        assert_eq!(shows(&shell).last().unwrap(), "PANEL 124 mm x 76 mm   3 x 2   GAP 2 mm x 2 mm   STEP 42 mm x 32 mm");
        let step = |s: &Shell| s.panel_dlg.values.iter().flat_map(|g| &g.1).find(|v| v.0 == "StepX").unwrap().1.clone();
        assert_eq!(step(&shell), "42 mm");
        set(&mut shell, &["panel:gap=3mm", "panel:top=LOT 7", "panel:bottom={StepX}", "panel:height=1.2mm", "panel:align=left"]);
        shell.panelize_preview();
        assert_eq!((shows(&shell), step(&shell).as_str()), (vec!["LOT 7".into(), "43 mm".into()], "43 mm"));
        // Refused in the window, with the list of values, and the values stay to pick from.
        set(&mut shell, &["panel:top={Nope}"]);
        shell.panelize_preview();
        let refused = shell.panel_dlg.preview.as_ref().unwrap().1.as_ref().err().unwrap().clone();
        assert!(refused.contains("{Nope}") && refused.contains("{StepX}") && step(&shell) == "43 mm", "{refused}");
        // Made, and laid out again: the boxes show what the panel has.
        set(&mut shell, &["panel:top=LOT 7"]);
        let (command, p) = (shell.panel_dlg.command(), shell.panel_dlg.params());
        let pi = shell.session.run(command, p).unwrap()["board"].as_u64().unwrap() as usize;
        let t = StripText::of(&shell.session.project.boards[pi]);
        assert_eq!([t.top, t.bottom, t.height, t.align, t.layer], ["LOT 7", "{StepX}", "1.2mm", "left", "top_silk"].map(String::from));
        // No strip there: no text is asked for, so nothing warns of it.
        set(&mut shell, &["panel:sides=left_right"]);
        shell.panelize_preview();
        assert!(shows(&shell).is_empty());
    }

    #[test]
    fn cols_x_rows_reads_as_people_write_it() {
        let read = |s: &str| PanelDlg { grid: s.into(), ..Default::default() }.copies();
        assert_eq!([read("3 x 2"), read("3x2"), read("4 \u{d7} 5"), read("3, 2")], [(3, 2), (3, 2), (4, 5), (3, 2)]);
        assert_eq!([read(""), read("3"), read("3 x 2 x 1")], [(0, 0), (3, 0), (0, 0)]);
    }
}
