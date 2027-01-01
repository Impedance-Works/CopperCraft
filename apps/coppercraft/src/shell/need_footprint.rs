//! The parts that still need a footprint (#743). Update PCB opens it before the change order, and a
//! refused fabrication output or Release opens it instead of leaving only a message.

use super::fp_choose::Target;
use super::dialog::{Part, Popup, Size, button, main_button};
use super::outjob_doc::mark;
use super::Shell;
use coppercraft_engine::Session;
use coppercraft_engine::commands::needs::{Need, footprint, needs};
use egui::{Align, Layout, RichText, vec2};
use serde_json::json;
use std::collections::HashSet;

#[derive(Clone, PartialEq)]
enum Why {
    /// Update PCB, for this board.
    Update(usize),
    /// This command's files wait.
    Files(String),
}

enum State {
    Needs(Need),
    /// The footprint it has now.
    Chosen(String),
    NotOnBoard,
}

struct Row {
    designator: String,
    value: String,
    /// Its Type before Not on Board, for Undo.
    was: Option<String>,
    state: State,
}

pub struct NeedFootprint {
    why: Why,
    rows: Vec<Row>,
    /// The session's edits and replacement when `rows` were worked out.
    seen: (u64, u64),
}

#[derive(Clone)]
enum Act {
    Choose(String),
    NotOnBoard(String),
    Undo(String),
    Go,
    Close,
}

impl NeedFootprint {
    fn left(&self) -> usize {
        self.rows.iter().filter(|r| matches!(r.state, State::Needs(_))).count()
    }

    /// Bring the rows in line with the design. A part that is settled keeps its place in the list.
    fn refresh(&mut self, s: &Session) {
        self.seen = (s.edits, s.project_replacement());
        let mut now = needs(s);
        self.rows.retain_mut(|r| {
            let Some(c) = s.project.sch_components().map(|(_, c)| c).find(|c| c.designator == r.designator) else { return false };
            r.state = if let Some(i) = now.iter().position(|n| n.designator == r.designator) {
                State::Needs(now.remove(i))
            } else if !c.attrs.kind.on_board() {
                State::NotOnBoard
            } else {
                State::Chosen(footprint(s, &r.designator).unwrap_or_default())
            };
            true
        });
        self.rows.extend(now.into_iter().map(|n| Row { designator: n.designator.clone(), value: n.value.clone(), was: None, state: State::Needs(n) }));
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn title(left: usize) -> String {
    match left {
        0 => "No Parts Need a Footprint".into(),
        1 => "1 Part Needs a Footprint".into(),
        n => format!("{n} Parts Need a Footprint"),
    }
}

fn about(state: &State) -> String {
    match state {
        State::Needs(n) => {
            let fit = match n.fits {
                0 => "no footprint fits".into(),
                f => count(f, "footprint fits", "footprints fit"),
            };
            let gone = n.gone().map_or_else(String::new, |g| format!("; {g}"));
            format!("{}, {fit}{gone}", count(n.pins, "pin", "pins"))
        }
        State::Chosen(name) => format!("{name}, chosen just now"),
        State::NotOnBoard => "Not on the board".into(),
    }
}

impl Shell {
    /// Update PCB: ask about the parts with no footprint first, if there are any.
    pub(super) fn update_pcb(&mut self) {
        let board = self.update_board();
        if self.session.project.boards.get(board).is_none() || !self.need_open(Why::Update(board)) {
            self.open_eco(board);
        }
    }

    fn update_board(&self) -> usize {
        self.board_index().or_else(|| self.docs.iter().find_map(|d| d.board())).unwrap_or(0)
    }

    /// `name` was refused because parts have no footprint: show them.
    pub(super) fn need_for_files(&mut self, name: &str) {
        self.need_open(Why::Files(name.into()));
    }

    fn need_open(&mut self, why: Why) -> bool {
        let mut d = NeedFootprint { why, rows: vec![], seen: (0, 0) };
        d.refresh(&self.session);
        let any = !d.rows.is_empty();
        if any {
            self.align.need = Some(d);
        }
        any
    }

    fn need_act(&mut self, act: Act) {
        match act {
            Act::Choose(d) => self.choose_footprint(Target::Component(d)),
            Act::NotOnBoard(d) => {
                let was = self.engine("sch.component.not_on_board", json!({"designators": [d]})).and_then(|v| v["changed"][0]["was"].as_str().map(String::from));
                if let Some(r) = self.need_row(&d) {
                    r.was = was;
                }
            }
            Act::Undo(d) => {
                let was = self.need_row(&d).and_then(|r| r.was.take()).unwrap_or_else(|| "Standard".into());
                self.engine("sch.component.not_on_board", json!({"designators": [d], "clear": true, "type": was}));
            }
            Act::Go => {
                let Some(d) = self.align.need.take() else { return };
                let board = if let Why::Update(b) = d.why { b } else { self.update_board() };
                self.open_eco(board);
            }
            Act::Close => self.align.need = None,
        }
    }

    fn need_row(&mut self, d: &str) -> Option<&mut Row> {
        self.align.need.as_mut()?.rows.iter_mut().find(|r| r.designator == d)
    }

    pub(super) fn need_window(&mut self, ctx: &egui::Context) {
        // The chooser takes its place until a footprint is chosen: over it, it would hide the chooser.
        if self.align.footprint.is_some() {
            return;
        }
        let Some(mut d) = self.align.need.take() else { return };
        if d.seen != (self.session.edits, self.session.project_replacement()) {
            d.refresh(&self.session);
        }
        if d.rows.is_empty() {
            return;
        }
        let left = d.left();
        let total = self.session.project.sch_components().map(|(_, c)| c.designator.as_str()).filter(|n| !n.is_empty()).collect::<HashSet<_>>().len();
        let project = self.session.project.name.clone();
        let (update, mut act) = (matches!(d.why, Why::Update(_)), None);
        let go = if left == 0 { "Update PCB".into() } else { format!("Update Without {}", count(left, "Part", "Parts")) };
        let shown = Popup { id: "need_footprint", title: &title(left), subtitle: &project, size: Size::Medium }.show(ctx, |ui, at| match at {
            Part::Body => {
                ui.label(match &d.why {
                    Why::Files(name) if left > 0 => format!("{name} was not run, because these parts are not on the board. Give each one a footprint, or say it does not belong on the board."),
                    _ if left > 0 => "These parts cannot go on the board yet. Give each one a footprint, or say it does not belong on the board.".into(),
                    _ => "Nothing is left to choose.".into(),
                });
                egui::Frame::group(ui.style()).inner_margin(0.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, r) in d.rows.iter().enumerate() {
                        act = act.take().or(row(ui, i, r));
                    }
                });
                after(ui, update, left);
            }
            Part::Buttons => {
                if (update || left == 0) && main_button(ui, &go, true).clicked() {
                    act = Some(Act::Go);
                }
                if button(ui, if update { "Cancel" } else { "Close" }).clicked() {
                    act = Some(Act::Close);
                }
            }
            Part::Status => drop(ui.label(format!("{left} of {} left", count(total, "part", "parts")))),
        });
        if act.is_none() && shown.enter && (update || left == 0) {
            act = Some(Act::Go);
        }
        self.align.need = (!shown.close).then_some(d);
        if let Some(a) = act {
            self.need_act(a);
        }
    }

    /// Screenshot hooks: `need:choose=R1`, `need:off=R1`, `need:undo=R1` and `need:go`.
    pub(super) fn need_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("need:").filter(|_| self.align.need.is_some()) else { return false };
        let act = match c.split_once('=') {
            Some(("choose", d)) => Act::Choose(d.into()),
            Some(("off", d)) => Act::NotOnBoard(d.into()),
            Some(("undo", d)) => Act::Undo(d.into()),
            None if c == "go" => Act::Go,
            _ => return false,
        };
        self.need_act(act);
        true
    }
}

fn row(ui: &mut egui::Ui, i: usize, r: &Row) -> Option<Act> {
    let mut act = None;
    let fill = if i % 2 == 1 { ui.visuals().faint_bg_color } else { egui::Color32::TRANSPARENT };
    egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(10, 5)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            let (at, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
            if matches!(r.state, State::Needs(_)) { super::outjob_doc::warn_icon(ui, at) } else { mark(ui, at, true) }
            let d = r.designator.clone();
            let text = |ui: &mut egui::Ui, w: f32, t: RichText| {
                ui.allocate_ui_with_layout(vec2(w, 26.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(w);
                    ui.add(egui::Label::new(t).truncate());
                });
            };
            text(ui, 64.0, RichText::new(&d).strong());
            text(ui, 130.0, RichText::new(&r.value));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                match &r.state {
                    State::Needs(_) => {
                        if ui.button("Not on Board").on_hover_text("For a logo, a note or anything else that is no part of the PCB. Sets its Type to Graphical.").clicked() {
                            act = Some(Act::NotOnBoard(d.clone()));
                        }
                        if ui.button("Choose...").clicked() {
                            act = Some(Act::Choose(d.clone()));
                        }
                    }
                    State::Chosen(_) => {
                        if ui.button("Change...").clicked() {
                            act = Some(Act::Choose(d.clone()));
                        }
                    }
                    State::NotOnBoard => {
                        if ui.button("Undo").on_hover_text("Put it back among the parts for the board").clicked() {
                            act = Some(Act::Undo(d.clone()));
                        }
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(RichText::new(about(&r.state)).weak()).truncate()));
            });
        });
    });
    act
}

/// What comes next, under the list.
fn after(ui: &mut egui::Ui, update: bool, left: usize) {
    let note = match (left, update) {
        (0, true) => "Update PCB puts the parts with a new footprint on the board.",
        (0, false) => "Update the PCB to put the parts with a new footprint on the board, then make the files again.",
        (_, true) => "You can carry on without them. Fabrication files and Release wait until this list is clear.",
        (_, false) => "Fabrication files and Release wait until this list is clear.",
    };
    let t = solidcraft_theme::Tokens::get();
    egui::Frame::NONE.fill(t.accent.gamma_multiply(0.2)).corner_radius(5.0).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(note);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R1 has a footprint; U1 and LOGO1 have none.
    fn shell(ctx: &egui::Context) -> Shell {
        let mut shell = Shell::new(ctx, None);
        shell.session.run("project.new", json!({"name": "Sensor Board"})).unwrap();
        let mut bare = shell.session.library.get("RES-0603").unwrap().clone();
        (bare.id, bare.footprint, bare.mpn) = ("BARE".into(), Default::default(), String::new());
        shell.session.library.add([bare]);
        for (id, params) in [
            ("sch.sheet.add", json!({"name": "Main"})),
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})),
            ("sch.place.part", json!({"sheet": 0, "part": "BARE", "at": ["2000mil", "1000mil"], "designator": "U1", "value": "SHUNT"})),
            ("sch.place.part", json!({"sheet": 0, "part": "BARE", "at": ["3000mil", "1000mil"], "designator": "LOGO1", "value": "LOGO"})),
            ("pcb.board.add", json!({"name": "PCB1"})),
        ] {
            shell.session.run(id, params).unwrap();
        }
        shell.rebuild_docs();
        shell
    }

    fn list(shell: &mut Shell) -> Vec<String> {
        let mut d = shell.align.need.take().expect("the window is open");
        d.refresh(&shell.session);
        let out = d.rows.iter().map(|r| format!("{} {}", r.designator, about(&r.state).split(',').next_back().unwrap().trim())).collect();
        shell.align.need = Some(d);
        out
    }

    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the command never finished");
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                shell.jobs_frame(ui.ctx());
                shell.export_window(ui.ctx());
            }).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn update_pcb_asks_about_parts_with_no_footprint_first() {
        let ctx = egui::Context::default();
        let mut shell = shell(&ctx);
        shell.dispatch("sch.design.update_pcb");
        assert!(!shell.eco.open);
        assert!(list(&mut shell).iter().all(|r| r.ends_with("fit") || r.ends_with("fits")), "{:?}", list(&mut shell));
        assert_eq!(title(shell.align.need.as_ref().unwrap().left()), "2 Parts Need a Footprint");

        assert!(shell.need_dev("need:off=LOGO1"));
        assert!(list(&mut shell).contains(&"LOGO1 Not on the board".to_string()));
        assert!(shell.need_dev("need:undo=LOGO1"));
        list(&mut shell);
        assert_eq!(shell.align.need.as_ref().unwrap().left(), 2);

        assert!(shell.need_dev("need:off=LOGO1") && shell.need_dev("need:choose=U1") && shell.footprint_dev("fpc:sel=RES-0603") && shell.footprint_dev("fpc:ok"));
        ctx.run_ui(egui::RawInput::default(), |ui| shell.align_window(ui.ctx())).textures_delta.clear();
        assert_eq!(list(&mut shell), ["LOGO1 Not on the board", "U1 chosen just now"]);
        assert_eq!(shell.align.need.as_ref().unwrap().left(), 0);
        assert!(shell.need_dev("need:go"));
        assert!(shell.align.need.is_none() && shell.eco.open, "the change order comes next");
        assert!(shell.eco.list.rows.iter().any(|r| r.line.action == "Add Component" && r.line.object == "U1"));
    }

    #[test]
    fn a_board_with_every_footprint_goes_straight_to_the_change_order() {
        let ctx = egui::Context::default();
        let mut shell = shell(&ctx);
        shell.session.run("sch.component.not_on_board", json!({"designators": ["U1", "LOGO1"]})).unwrap();
        shell.dispatch("sch.design.update_pcb");
        assert!(shell.align.need.is_none() && shell.eco.open);
    }

    #[test]
    fn a_refused_fabrication_output_or_release_opens_the_same_window() {
        let ctx = egui::Context::default();
        let mut shell = shell(&ctx);
        let dir = std::env::temp_dir().join(format!("cc-need-footprint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        shell.session.run("project.save", json!({"path": dir.join("p.ccprj")})).unwrap();
        shell.active = shell.docs.iter().position(|d| d.board().is_some()).unwrap();
        for command in ["app.fabrication_outputs.nc_drill_files", "app.fabrication_outputs.ipc_2581_files", "app.assembly_outputs.generate_pick_and_place_files", "app.assembly_outputs.assembly_drawings"] {
            shell.dispatch(command);
            finish(&ctx, &mut shell);
            assert!(matches!(shell.align.need.take().map(|d| d.why), Some(Why::Files(_))), "{command}");
        }
        shell.fab_outputs(0);
        finish(&ctx, &mut shell);
        assert!(shell.align.need.take().is_some());
        assert!(shell.engine("reports.test_point_report", json!({"board": 9})).is_none());
        assert!(matches!(shell.align.need.take().map(|d| d.why), Some(Why::Files(_))), "the test point report waits for the missing footprints");
        // Once the footprints are settled, files that are not for fabrication are made, and other refusals open nothing.
        shell.session.run("sch.component.not_on_board", json!({"designators": ["U1", "LOGO1"]})).unwrap();
        shell.dispatch("app.export.netlist");
        finish(&ctx, &mut shell);
        assert!(shell.align.need.is_none(), "a netlist does not wait for footprints");
        let out = shell.engine("export.netlist", json!({})).expect("the netlist is written");
        let files: Vec<&str> = out["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).collect();
        assert!(!files.is_empty(), "the netlist wrote a file: {out}");
        assert!(files.iter().all(|f| std::fs::metadata(*f).is_ok()), "{files:?}");
        assert!(shell.engine("reports.test_point_report", json!({"board": 9})).is_none());
        assert!(shell.align.need.is_none(), "a board-9 refusal opens no footprint window");
        assert!(shell.engine("sch.tools.footprint_manager.set", json!({"designators": ["R9"], "footprint": "RES-0603"})).is_none());
        assert!(shell.align.need.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
