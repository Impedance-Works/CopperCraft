//! The pointer's shape over the canvases, from what the user is doing there. egui starts every
//! frame with the plain arrow, so a shape lasts only while its action does.
use super::tools::Tool;
use super::{Shell, board_edit::Edit, panels::PartDrag, planning::PlanTool, trackedit::Op};
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use egui::CursorIcon;

/// What the pointer is doing over a canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Nothing in hand, and nothing selected under the pointer.
    Idle,
    /// A click places, routes, measures or picks a point, or a selection box is being drawn.
    Aiming,
    /// The view follows the pointer.
    Panning,
    /// A drag here would pan (views with nothing to pick).
    CanPan,
    /// Objects follow the pointer, or would if they were dragged from here.
    Moving,
    /// On or holding a corner of a wire or of the board shape.
    Corner,
    /// On or holding a straight piece that runs from the first point to the second.
    Side(Point, Point),
    /// What is held cannot go here.
    Refused,
    /// A task holds the window. True when it can be cancelled.
    Waiting(bool),
}

/// The pointer's shape for `action`.
pub fn shape(action: Action) -> CursorIcon {
    match action {
        Action::Idle => CursorIcon::Default,
        Action::Aiming => CursorIcon::Crosshair,
        Action::Panning => CursorIcon::Grabbing,
        Action::CanPan => CursorIcon::Grab,
        Action::Moving => CursorIcon::Move,
        Action::Corner => CursorIcon::ResizeNwSe,
        // A side moves across its own length.
        Action::Side(a, b) if (a.x - b.x).abs() >= (a.y - b.y).abs() => CursorIcon::ResizeVertical,
        Action::Side(..) => CursorIcon::ResizeHorizontal,
        Action::Refused => CursorIcon::NotAllowed,
        Action::Waiting(true) => CursorIcon::Progress,
        Action::Waiting(false) => CursorIcon::Wait,
    }
}

/// Show `action`'s shape while the pointer is on the canvas `resp`, or holds a drag that began there.
pub fn show(resp: &egui::Response, over_panel: bool, action: Action) {
    if resp.dragged() || (resp.hovered() && !over_panel) {
        resp.ctx.set_cursor_icon(shape(action));
    }
}

/// A part dragged from the Components panel cannot be put down on this canvas.
pub fn refuse_part(ctx: &egui::Context, canvas: egui::Rect, over_panel: bool) {
    if !over_panel && egui::DragAndDrop::has_payload_of_type::<PartDrag>(ctx) && ctx.pointer_latest_pos().is_some_and(|p| canvas.contains(p)) {
        ctx.set_cursor_icon(shape(Action::Refused));
    }
}

impl Shell {
    /// What the pointer at `raw` is doing on the open sheet or board.
    pub(super) fn canvas_action(&self, raw: Option<Point>, tol: Coord) -> Action {
        if super::net_pick::active() || super::viewcmds::picking() || self.rep.measure.is_some() || self.st.tool.is_some() {
            return Action::Aiming;
        }
        match &self.tool {
            Tool::Select => {}
            Tool::Edit(Edit::Shape { held }) => {
                let handle = held.or_else(|| self.shape_handle(raw?, tol));
                return match handle.and_then(|(i, split)| Some((split, self.be_board()?.outline.get(i)?))) {
                    Some((true, coppercraft_model::pcb::Edge::Line { a, b })) => Action::Side(*a, *b),
                    Some(_) => Action::Corner,
                    None => Action::Idle,
                };
            }
            Tool::Track { op: Op::Component | Op::Reposition | Op::DragEnd, from: Some(_) } | Tool::Plan(PlanTool::Move { from: Some(_) }) => return Action::Moving,
            _ => return Action::Aiming,
        }
        if self.opts.boxsel.is_some() || self.opts.carry == 1 {
            return Action::Aiming;
        }
        if let Some(grip) = self.poly_action(raw, tol) {
            return grip;
        }
        if let Some(grip) = self.tune_action(raw, tol) {
            return grip;
        }
        if self.drag.is_some() {
            return if self.opts.drag_refused.is_some() { Action::Refused } else { self.wire_handle(self.opts.drag_text.as_deref()).unwrap_or(Action::Moving) };
        }
        let Some(raw) = raw.filter(|_| !self.session.selection.is_empty()) else { return Action::Idle };
        let handle = self.grip_at(raw, tol).or_else(|| self.segment_at(raw, tol));
        self.wire_handle(handle.as_deref()).unwrap_or_else(|| match self.press_hit(raw, tol) {
            Some(hit) if self.session.selection.contains(&hit) => Action::Moving,
            _ => Action::Idle,
        })
    }

    /// [`Shell::canvas_action`] shown on the canvas `resp`.
    pub(super) fn canvas_pointer(&self, resp: &egui::Response, over_panel: bool, xf: &view::Xf) {
        let raw = resp.hover_pos().map(|s| xf.world(s));
        let tol = (super::tools::PICK_PX / xf.zoom * view::NM_PER_MIL) as Coord;
        let action = if resp.dragged_by(egui::PointerButton::Secondary) { Action::Panning } else { self.canvas_action(raw, tol) };
        show(resp, over_panel, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{DocKind, tools::Click};
    use coppercraft_engine::Sel;
    use coppercraft_model::geom::pt;
    use serde_json::json;

    const G: Coord = 2_540_000;
    const TOL: Coord = 127_000;

    #[test]
    fn every_action_has_its_shape() {
        let (o, across, up) = (Point::ZERO, pt(G, 0), pt(0, G));
        for (action, want) in [
            (Action::Idle, CursorIcon::Default),
            (Action::Aiming, CursorIcon::Crosshair),
            (Action::Panning, CursorIcon::Grabbing),
            (Action::CanPan, CursorIcon::Grab),
            (Action::Moving, CursorIcon::Move),
            (Action::Corner, CursorIcon::ResizeNwSe),
            (Action::Side(o, across), CursorIcon::ResizeVertical),
            (Action::Side(o, up), CursorIcon::ResizeHorizontal),
            (Action::Refused, CursorIcon::NotAllowed),
            (Action::Waiting(true), CursorIcon::Progress),
            (Action::Waiting(false), CursorIcon::Wait),
        ] {
            assert_eq!(shape(action), want, "{action:?}");
        }
    }

    fn shell(kind: DocKind) -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == kind).unwrap();
        s
    }

    #[test]
    fn a_tool_aims_until_it_is_cancelled() {
        for (kind, commands) in [
            (DocKind::Schematic, ["sch.place.wire", "sch.place.port", "sch.place.bus", "reports.measure_distance", "edit.move.move"]),
            (DocKind::Pcb, ["pcb.route.interactive", "pcb.place.via", "reports.measure_distance", "pcb.reports.measure_distance", "edit.move.move"]),
        ] {
            let mut s = shell(kind);
            for command in commands {
                assert_eq!(s.canvas_action(Some(Point::ZERO), TOL), Action::Idle, "before {command}");
                s.dispatch(command);
                assert_eq!(s.canvas_action(Some(Point::ZERO), TOL), Action::Aiming, "{command}");
                s.dispatch("app.cancel");
                s.dispatch("app.cancel");
            }
            assert_eq!(s.canvas_action(Some(Point::ZERO), TOL), Action::Idle);
        }
    }

    #[test]
    fn selected_objects_and_their_handles_show_what_a_drag_does() {
        let mut s = shell(DocKind::Schematic);
        let id = s.session.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], [10 * G, 0], [10 * G, 5 * G]]})).unwrap()["id"].as_u64().unwrap();
        let (corner, side) = (pt(10 * G, 0), pt(5 * G, 0));
        assert_eq!(s.canvas_action(Some(side), TOL), Action::Idle, "not selected");
        s.session.selection = vec![Sel::Sheet { sheet: 0, id }];
        assert_eq!(s.canvas_action(Some(corner), TOL), Action::Corner);
        assert_eq!(s.canvas_action(Some(side), TOL), Action::Side(Point::ZERO, corner));
        assert_eq!(s.canvas_action(Some(pt(5 * G, 3 * G)), TOL), Action::Idle);
        s.drag_begin(corner, TOL);
        assert_eq!(s.canvas_action(None, TOL), Action::Corner, "held, wherever the pointer is");
        s.drag_end(corner);
        // A part moves whole, and the shape goes back when it is put down.
        let part = s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 20 * G]})).unwrap()["id"].as_u64().unwrap();
        s.session.selection = vec![Sel::Sheet { sheet: 0, id: part }];
        let on = pt(0, 20 * G);
        assert_eq!(s.canvas_action(Some(on), TOL), Action::Moving);
        s.drag_begin(on, TOL);
        assert_eq!(s.canvas_action(Some(on), TOL), Action::Moving);
        s.opts.drag_refused = Some(pt(G, 0));
        assert_eq!(s.canvas_action(Some(on), TOL), Action::Refused);
        s.drag_end(on);
        assert_eq!(s.canvas_action(Some(pt(40 * G, 40 * G)), TOL), Action::Idle);
        // A press on empty paper draws a selection box.
        s.drag_begin(pt(40 * G, 40 * G), TOL);
        assert_eq!(s.canvas_action(None, TOL), Action::Aiming);
    }

    #[test]
    fn board_shape_corners_and_edges_show_resize_arrows() {
        let mut s = shell(DocKind::Pcb);
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "20mm"]})).unwrap();
        s.dispatch("pcb.design.board_shape.edit_board_shape");
        let Some(coppercraft_model::pcb::Edge::Line { a, b }) = s.session.project.boards[0].outline.first().cloned() else { panic!("a straight first edge") };
        let mid = pt((a.x + b.x) / 2, (a.y + b.y) / 2);
        assert_eq!(s.canvas_action(Some(a), TOL), Action::Corner);
        assert_eq!(s.canvas_action(Some(mid), TOL), Action::Side(a, b));
        assert_eq!(s.canvas_action(Some(pt(a.x + 9 * G, a.y + 3 * G)), TOL), Action::Idle);
        s.tool_click(a, Click::Left, TOL);
        assert_eq!(s.canvas_action(None, TOL), Action::Corner);
        s.dispatch("app.cancel");
        s.dispatch("app.cancel");
        assert_eq!(s.canvas_action(Some(a), TOL), Action::Idle);
    }

    #[test]
    fn a_right_drag_grabs_the_canvas_and_letting_go_gives_the_arrow_back() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Schematic).unwrap();
        let mut frame = |events| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| s.canvas(ui, false));
            out.textures_delta.clear();
            out.platform_output.cursor_icon
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
        let (from, to) = (egui::pos2(300.0, 400.0), egui::pos2(360.0, 440.0));
        frame(vec![]);
        assert_eq!(frame(vec![egui::Event::PointerMoved(from)]), CursorIcon::Default);
        frame(vec![button(from, true)]);
        assert_eq!(frame(vec![egui::Event::PointerMoved(to)]), CursorIcon::Grabbing);
        frame(vec![button(to, false)]);
        assert_eq!(frame(vec![]), CursorIcon::Default);
    }
}
