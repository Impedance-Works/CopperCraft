//! View > Board Planning Mode (key 1; 2 is back to 2D, 3 the 3D view): the board shape drawn
//! filled with no copper, split into regions by split lines, with its own Tool Bar
//! (ui/activebar/planning.txt). Clicking a region selects it; Properties then names it and shows
//! its layer stack. Every edit runs a command: pcb.board.split_line.*, pcb.board.region.set and
//! the pcb.design.board_shape.* tools.

use std::collections::HashMap;

use super::board_edit::Edit;
use super::prop_rows as rows;
use super::tool_rows;
use super::tools::{Click, Tool};
use super::Shell;
use crate::view;
use coppercraft_model::geom::{Point, ring_area};
use coppercraft_model::{pcb, planning};
use egui::{Align2, Color32, FontId, Shape, Stroke, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;

/// A Board Planning Mode tool, as it stands between clicks.
#[derive(Clone, Debug, PartialEq)]
pub enum PlanTool {
    /// Define Split Line: its first point once clicked.
    Split { a: Option<Point> },
    /// Move Board Shape: the point picked up once clicked.
    Move { from: Option<Point> },
    /// Remove Split Line: click on (or near) one.
    Remove,
}

impl PlanTool {
    pub fn name(&self) -> &'static str {
        match self {
            PlanTool::Split { .. } => "Define Split Line",
            PlanTool::Move { .. } => "Move Board Shape",
            PlanTool::Remove => "Remove Split Line",
        }
    }

    fn hint(&self) -> &'static str {
        match self {
            PlanTool::Split { a: None } => "Click outside one edge of the board to start the line.",
            PlanTool::Split { a: Some(_) } => "Click outside the opposite edge to finish; the line is trimmed to the board edge. Esc or right-click starts again.",
            PlanTool::Move { from: None } => "Click a point to pick the board shape up by.",
            PlanTool::Move { from: Some(_) } => "Click where that point goes. Parts and copper stay where they are.",
            PlanTool::Remove => "Click a split line to remove it; the two regions become one.",
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    /// Boards (by index) in Board Planning Mode, each with the selected region's point (a point
    /// inside it, so the selection follows the region when the lines change).
    on: HashMap<usize, Option<Point>>,
    /// The region name being typed: (board, region point, text).
    name: Option<(usize, Point, String)>,
}

impl State {
    /// Whether board `index` is shown in Board Planning Mode.
    pub(super) fn is_on(&self, index: usize) -> bool {
        self.on.contains_key(&index)
    }

    /// Turn Board Planning Mode off for every board, when another project replaces the open one.
    pub(super) fn forget(&mut self) {
        self.on.clear();
        self.name = None;
    }
}

const BOARD: Color32 = Color32::from_rgb(0x2E, 0x6B, 0x3A);
const LIT: Color32 = Color32::from_rgb(0x3F, 0x8F, 0x4E);
const EDGE: Color32 = Color32::from_rgb(0xE8, 0xD4, 0x4D);
const SPLIT: Color32 = Color32::from_rgb(0xFF, 0x9A, 0x3C);

fn ring_line(p: &egui::Painter, xf: &view::Xf, ring: &[Point], s: Stroke) {
    p.add(view::closed_line(ring.iter().map(|q| xf.p(*q)), s));
}

/// Draws board `bi` as Board Planning Mode shows it: each region filled (the selected one lit),
/// the cutouts, the split lines, and each region's name and layer stack.
pub(super) fn draw(p: &egui::Painter, xf: &view::Xf, s: &State, bi: usize, b: &pcb::Board) {
    let selected = s.on.get(&bi).copied().flatten();
    let regions = planning::regions(b);
    if regions.is_empty() {
        p.text(xf.screen, Align2::CENTER_CENTER, "No board shape: Board Shape > Redefine Board Shape draws one", FontId::proportional(14.0), view::on_board(Color32::from_gray(0xB0)));
        return;
    }
    let lit = selected.and_then(|q| planning::region_at(&regions, q));
    for (i, r) in regions.iter().enumerate() {
        view::fill_ring(p, xf, r, if Some(i) == lit { LIT } else { BOARD });
    }
    for c in &b.cutouts {
        let ring: Vec<Point> = c.iter().flat_map(|e| match e {
            pcb::Edge::Line { a, .. } => vec![*a],
            pcb::Edge::Arc { arc } => {
                let mut v = arc.flatten(10_000);
                v.pop();
                v
            }
        }).collect();
        if ring.len() >= 3 {
            view::fill_ring(p, xf, &ring, view::palette().workspace());
            ring_line(p, xf, &ring, Stroke::new(1.5, EDGE));
        }
    }
    ring_line(p, xf, &planning::shape(b), Stroke::new(2.0, EDGE));
    if let Some(r) = lit.map(|i| &regions[i]) {
        ring_line(p, xf, r, Stroke::new(2.0, Color32::WHITE));
    }
    for s in b.options.iter().flat_map(|o| &o.splits) {
        p.extend(view::dashes(p.clip_rect(), &[xf.p(s.a), xf.p(s.b)], Stroke::new(2.0, SPLIT), 10.0, 5.0));
    }
    for (i, r) in regions.iter().enumerate() {
        let at = xf.p(planning::label_point(r));
        p.text(at, Align2::CENTER_BOTTOM, planning::region_name(b, &regions, i), FontId::proportional(15.0), Color32::WHITE);
        p.text(at + vec2(0.0, 2.0), Align2::CENTER_TOP, format!("Board Layer Stack ({} layers)", b.stack.copper_count()), FontId::proportional(11.0), Color32::from_gray(0xC8));
    }
}

impl Shell {
    /// Planning mode shows no parts or copper, so none of them may be selected, carried or have
    /// a tool in hand: only the region and board shape tools work. Every input path passes here.
    pub(super) fn plan_guard(&mut self) {
        if !self.plan_on() {
            return;
        }
        if !self.session.selection.is_empty() {
            let _ = self.session.run("edit.select", json!({"items": []}));
        }
        (self.drag, self.drag_view, self.opts.boxsel, self.opts.drag_text) = (None, None, None, None);
        self.clear_drag_feedback();
        (self.opts.carry, self.opts.plain_move, self.st.selected_entry) = (0, false, None);
        if !matches!(self.tool, Tool::Select | Tool::Plan(_) | Tool::Shape { .. } | Tool::Edit(Edit::Shape { .. })) {
            (self.tool, self.live, self.live_pair) = (Tool::Select, None, None);
        }
    }

    /// Whether planning mode turns `command` down: those that pick, change or place board objects.
    pub(super) fn plan_refuses(&self, command: &str) -> bool {
        const OBJECTS: [&str; 8] = ["edit.", "pcb.place.", "pcb.route.", "pcb.move.", "pcb.select.", "pcb.align.", "pcb.tools.", "pcb.designators."];
        const FINE: [&str; 6] = ["edit.undo", "edit.redo", "edit.undo_history", "edit.properties", "edit.jump.jump_to_origin", "edit.jump.jump_to_location"];
        self.plan_on() && OBJECTS.iter().any(|p| command.starts_with(p)) && !FINE.contains(&command)
    }

    fn plan_board(&self) -> Option<usize> {
        self.board_index()
    }

    /// Whether the active board document is in Board Planning Mode.
    pub(super) fn plan_on(&self) -> bool {
        self.plan_board().is_some_and(|b| self.plan.is_on(b))
    }

    /// Board Planning Mode's commands. The 2D and 3D layout modes leave it and return false, so
    /// the 3D view still takes them.
    pub(super) fn plan_command(&mut self, command: &str) -> bool {
        let board = self.plan_board();
        let tool = match command {
            "view.board_planning_mode" => {
                match board {
                    Some(b) => {
                        self.plan.on.entry(b).or_default();
                        // Planning is a 2D view: leave 3D if it was on.
                        self.v3_command("view.2d_layout_mode");
                        self.tool = Tool::Select;
                        self.plan_guard();
                    }
                    None => self.messages.push("Board Planning Mode: open a PCB document first".into()),
                }
                return true;
            }
            "view.2d_layout_mode" | "view.3d_layout_mode" => {
                if let Some(b) = board {
                    self.plan.on.remove(&b);
                }
                return false;
            }
            "pcb.design.board_shape.define_split_line" => PlanTool::Split { a: None },
            "pcb.design.board_shape.move_board_shape" => PlanTool::Move { from: None },
            "pcb.board.split_line.remove" => PlanTool::Remove,
            _ => return false,
        };
        let Some(b) = board else {
            self.messages.push(format!("{}: open a PCB document first", tool.name()));
            return true;
        };
        // Split lines belong to planning: their tools switch to it, as Altium's do.
        if matches!(tool, PlanTool::Split { .. } | PlanTool::Remove) && !self.plan.is_on(b) {
            self.plan.on.insert(b, None);
            self.v3_command("view.2d_layout_mode");
        }
        self.tool = Tool::Plan(tool);
        self.plan_guard();
        true
    }

    /// A click with a planning tool, or with the select tool in planning mode (which picks a
    /// region, not copper). False for anything else.
    pub(super) fn plan_click(&mut self, raw: Point, at: Point, click: Click) -> bool {
        let Some(bi) = self.plan_board() else { return false };
        match self.tool.clone() {
            Tool::Plan(t) => {
                if click != Click::Left {
                    return true;
                }
                self.tool = Tool::Plan(match t {
                    PlanTool::Split { a: None } => PlanTool::Split { a: Some(at) },
                    PlanTool::Split { a: Some(a) } => {
                        if a != at {
                            self.engine("pcb.board.split_line.add", json!({"board": bi, "a": [a.x, a.y], "b": [at.x, at.y]}));
                        }
                        PlanTool::Split { a: None }
                    }
                    PlanTool::Move { from: None } => PlanTool::Move { from: Some(at) },
                    PlanTool::Move { from: Some(f) } => {
                        self.engine_start("pcb.design.board_shape.move_board_shape", json!({"board": bi, "by": [at.x - f.x, at.y - f.y]}));
                        if let Some(Some(q)) = self.plan.on.get_mut(&bi) {
                            *q = *q + (at - f);
                        }
                        PlanTool::Move { from: None }
                    }
                    PlanTool::Remove => {
                        self.engine("pcb.board.split_line.remove", json!({"board": bi, "at": [raw.x, raw.y]}));
                        PlanTool::Remove
                    }
                });
                true
            }
            // Any other click is swallowed: there is nothing else here to pick or open.
            Tool::Select if self.plan.is_on(bi) => {
                if click != Click::Left {
                    return true;
                }
                let hit = self.session.project.boards.get(bi).map(|b| planning::regions(b)).and_then(|r| planning::region_at(&r, raw).map(|_| raw));
                self.plan.on.insert(bi, hit);
                let _ = self.session.run("edit.select", json!({"items": []}));
                true
            }
            _ => false,
        }
    }

    /// The planning tool's rubber band. False when the tool is not one.
    pub(super) fn plan_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let Tool::Plan(t) = &self.tool else { return false };
        let c = xf.p(at);
        match t {
            PlanTool::Split { a: Some(a) } => p.extend(Shape::dashed_line(&[xf.p(*a), c], Stroke::new(2.0, SPLIT), 10.0, 5.0)),
            PlanTool::Move { from: Some(f) } => {
                if let Some(b) = self.plan_board().and_then(|bi| self.session.project.boards.get(bi)) {
                    let d = at - *f;
                    let ring: Vec<Point> = planning::shape(b).into_iter().map(|q| q + d).collect();
                    if ring.len() >= 3 {
                        p.add(view::closed_line(ring.iter().map(|q| xf.p(*q)), Stroke::new(1.5, EDGE)));
                    }
                }
            }
            _ => {}
        }
        p.line_segment([c - vec2(8.0, 0.0), c + vec2(8.0, 0.0)], Stroke::new(1.0, SPLIT));
        p.line_segment([c - vec2(0.0, 8.0), c + vec2(0.0, 8.0)], Stroke::new(1.0, SPLIT));
        true
    }

    /// Properties in Board Planning Mode: the tool's hint, the selected region's name and layer
    /// stack, and every region. False when the board is not in planning mode.
    pub(super) fn plan_props(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(bi) = self.plan_board().filter(|b| self.plan.is_on(*b)) else { return false };
        if !matches!(self.tool, Tool::Select | Tool::Plan(_)) || !self.session.selection.is_empty() {
            return false;
        }
        let (title, next) = match &self.tool {
            Tool::Plan(t) => (t.name(), t.hint()),
            _ => ("Board Planning Mode", "Click a region to select it."),
        };
        let Some(b) = self.session.project.boards.get(bi) else {
            tool_rows::panel(ui, title, next, |_| {});
            return true;
        };
        let regions = planning::regions(b);
        let names: Vec<String> = (0..regions.len()).map(|i| planning::region_name(b, &regions, i)).collect();
        let layers = b.stack.copper_count();
        let selected = self.plan.on.get(&bi).copied().flatten();
        let lit = selected.and_then(|q| planning::region_at(&regions, q));
        let mut rename: Option<(Point, String)> = None;
        let mut pick: Option<Option<Point>> = None;
        tool_rows::panel(ui, title, next, |ui| {
            if let (Some(i), Some(q)) = (lit, selected) {
                rows::section(ui, |ui| {
                    rows::heading(ui, "Region");
                    if !matches!(&self.plan.name, Some((b2, q2, _)) if *b2 == bi && *q2 == q) {
                        self.plan.name = Some((bi, q, names[i].clone()));
                    }
                    if let Some((_, _, buf)) = self.plan.name.as_mut() {
                        rows::row(ui, "Name", "The name shown on the region", |ui| {
                            let r = rows::entry(ui, vec2(ui.available_width(), rows::CONTROL), buf, "", false);
                            if r.lost_focus() && *buf != names[i] {
                                rename = Some((q, buf.clone()));
                            }
                        });
                    }
                    rows::say(ui, "Area", "The area of the region", &format!("{:.1} mm²", ring_area(&regions[i]).abs() / 1e12), Tokens::get().text);
                    rows::say(ui, "Layer Stack", "The stack of layers every region uses", &format!("Board Layer Stack ({layers} layers)"), Tokens::get().text);
                    super::soon::field_row(ui, "Sub-Stack for this region (rigid-flex)");
                });
            }
            rows::section(ui, |ui| {
                rows::heading(ui, &format!("Board Regions ({})", regions.len()));
                for (i, r) in regions.iter().enumerate() {
                    let text = format!("{}  ·  {:.1} mm²", names[i], ring_area(r).abs() / 1e12);
                    if ui.selectable_label(lit == Some(i), text).clicked() {
                        pick = Some(Some(planning::label_point(r)));
                    }
                }
                if regions.len() < 2 {
                    rows::note(ui, "Split the board into regions with Define Split Line.");
                }
            });
        });
        if let Some(q) = pick {
            self.plan.on.insert(bi, q);
        }
        if let Some((q, name)) = rename {
            self.plan.name = None;
            self.engine("pcb.board.region.set", json!({"board": bi, "at": [q.x, q.y], "name": name}));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 turns a board to planning, 2 and 3 leave it; split lines are drawn with two clicks and
    /// a click with the select tool picks a region.
    #[test]
    fn planning_mode_splits_and_selects_regions() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|d| d.board().is_some()).expect("the new project has a board");
        let bi = shell.board_index().unwrap();
        shell.session.run("pcb.outline.rect", json!({"board": bi, "a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
        assert!(!shell.plan_on());
        shell.dispatch("view.board_planning_mode");
        assert!(shell.plan_on());
        shell.dispatch("pcb.design.board_shape.define_split_line");
        let mm = coppercraft_model::geom::mm;
        shell.plan_click(coppercraft_model::geom::pt(mm(20.0), mm(-5.0)), coppercraft_model::geom::pt(mm(20.0), mm(-5.0)), Click::Left);
        shell.plan_click(coppercraft_model::geom::pt(mm(20.0), mm(35.0)), coppercraft_model::geom::pt(mm(20.0), mm(35.0)), Click::Left);
        assert_eq!(planning::regions(&shell.session.project.boards[bi]).len(), 2);
        shell.tool = Tool::Select;
        shell.plan_click(coppercraft_model::geom::pt(mm(40.0), mm(10.0)), coppercraft_model::geom::pt(mm(40.0), mm(10.0)), Click::Left);
        assert!(shell.plan.on.get(&bi).copied().flatten().is_some());
        shell.dispatch("view.3d_layout_mode");
        assert!(!shell.plan_on());
        shell.dispatch("view.board_planning_mode");
        assert!(shell.plan_on());
        shell.dispatch("view.2d_layout_mode");
        assert!(!shell.plan_on());
    }

    /// Planning mode shows no parts or copper, so nothing of them can be picked, dragged, boxed,
    /// keyed or placed; leaving it gives them back.
    #[test]
    fn planning_mode_leaves_components_and_copper_alone() {
        use coppercraft_model::geom::{mm, pt};
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|d| d.board().is_some()).expect("the new project has a board");
        let bi = shell.board_index().unwrap();
        shell.session.run("pcb.outline.rect", json!({"board": bi, "a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
        shell.session.run("pcb.place.footprint", json!({"board": bi, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R7"})).unwrap();
        let at = pt(mm(10.0), mm(10.0));
        let tol = 100_000;
        let part = shell.pick_at(at, 2_000_000).expect("the part is there in 2D");
        let select = |shell: &mut Shell| shell.session.run("edit.select", json!({"items": [part]})).map(drop).unwrap();
        let untouched = |shell: &Shell, what: &str| {
            let b = &shell.session.project.boards[bi];
            assert_eq!(b.components.len(), 1, "{what}");
            let pl = b.components[0].placement;
            assert_eq!((pl.at, pl.rotation, pl.mirror), (at, 0.0, false), "{what}");
            assert!(shell.session.selection.is_empty(), "{what}: {:?}", shell.session.selection);
        };

        // A selection made before entering is dropped.
        select(&mut shell);
        shell.dispatch("view.board_planning_mode");
        untouched(&shell, "entering");
        assert_eq!(shell.pick_at(at, 2_000_000), None, "no hover or pick");

        for click in [Click::Left, Click::Double, Click::Right, Click::Ctrl] {
            shell.tool_click(at, click, tol);
            untouched(&shell, &format!("{click:?}"));
        }
        // Press and drag on the part, and a box round it.
        shell.drag_begin(at, 2_000_000);
        shell.drag_end(pt(mm(20.0), mm(15.0)));
        untouched(&shell, "drag");
        shell.drag_begin(pt(mm(1.0), mm(1.0)), tol);
        shell.drag_end(pt(mm(30.0), mm(20.0)));
        untouched(&shell, "box");
        // Edit commands from keys and menus, even with a selection put there by a panel.
        for command in ["edit.select.all", "edit.delete", "edit.rotate", "edit.mirror_x", "edit.move.move", "edit.move.component", "edit.move.flip_selection", "edit.cut", "pcb.place.via", "pcb.route.interactive"] {
            select(&mut shell);
            shell.dispatch(command);
            assert_eq!(shell.tool, Tool::Select, "{command}");
            assert_eq!(shell.opts.carry, 0, "{command}");
            untouched(&shell, command);
        }
        // Board shape editing still works.
        shell.dispatch("pcb.design.board_shape.define_split_line");
        assert!(matches!(shell.tool, Tool::Plan(_)));
        shell.dispatch("app.cancel");
        shell.dispatch("pcb.design.board_shape.edit_board_shape");
        assert_ne!(shell.tool, Tool::Select);
        shell.plan_guard();
        assert_ne!(shell.tool, Tool::Select, "the shape tool stays");

        shell.dispatch("view.2d_layout_mode");
        shell.tool = Tool::Select;
        assert_eq!(shell.pick_at(at, 2_000_000), Some(part));
        shell.tool_click(at, Click::Left, 2_000_000);
        assert_eq!(shell.session.selection, vec![part]);
        shell.dispatch("edit.delete");
        assert!(shell.session.project.boards[bi].components.is_empty());
    }
}
