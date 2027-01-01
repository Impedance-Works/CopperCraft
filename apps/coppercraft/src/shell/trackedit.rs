//! Edit > Move > Break Track, Drag Track End and Component, Edit > Slice Tracks, plus Flip
//! Selection and Snap Selection To Grid. Each click flow ends in one engine command
//! (edit.move.break_track, edit.move.drag_track_end, edit.slice_tracks); a right click or Esc
//! drops the first click, and a second one leaves the tool.

use super::Shell;
use super::tools::{Click, Tool};
use crate::view::{self, on_board};
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb;
use egui::{Color32, Stroke};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// Click a track, then where its new corner goes.
    Break,
    /// Click a track end, then where it goes.
    DragEnd,
    /// Click the two ends of the slice line.
    Slice,
    /// Click a part: it then follows the cursor as Move does.
    Component,
    /// Click a track, arc or via: the run of copper it is part of is selected.
    Physical,
    /// Click a track: its connection is ripped up and routed again.
    ReRoute,
    /// Each selected part in turn follows the cursor; click to put it down.
    Reposition,
}

impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Op::Break => "Break Track",
            Op::DragEnd => "Drag Track End",
            Op::Slice => "Slice Tracks",
            Op::Component => "Move Component",
            Op::Physical => "Select Physical Connection",
            Op::ReRoute => "Re-Route (Auto)",
            Op::Reposition => "Reposition Selected Components",
        }
    }

    pub(super) fn prompt(self, started: bool) -> &'static str {
        match (self, started) {
            (Op::Break, false) => "click a track where it should bend",
            (Op::Break, true) => "click where the new corner goes",
            (Op::DragEnd, false) => "click the end of a track",
            (Op::DragEnd, true) => "click where the end goes",
            (Op::Slice, false) => "click the start of the slice line",
            (Op::Slice, true) => "click the end of the slice line; tracks it crosses are cut",
            (Op::Component, _) => "click a part, move it, click to put it down",
            (Op::Physical, _) => "click a track, arc or via; right-click to stop",
            (Op::ReRoute, _) => "click a track of the connection to route again; right-click to stop",
            (Op::Reposition, true) => "click where the part goes; right-click to stop",
            (Op::Reposition, false) => "right-click again to leave",
        }
    }
}

impl Shell {
    /// Menu commands for these tools. False for anything else, or with no board open.
    pub(super) fn track_command(&mut self, command: &str) -> bool {
        let op = match command {
            "edit.move.break_track" => Op::Break,
            "edit.move.drag_track_end" => Op::DragEnd,
            "edit.slice_tracks" | "pcb.route.slice_tracks" => Op::Slice,
            "edit.move.component" => Op::Component,
            "edit.select.physical_connection" => Op::Physical,
            "edit.move.re_route" | "pcb.route.re_route" => {
                let Some(board) = self.board_index() else { return false };
                let b = &self.session.project.boards[board];
                let picked = self.session.selection.iter().any(|s| matches!(s, Sel::Board { board: i, id } if *i == board && b.items.iter().any(|x| x.id.0 == *id && matches!(x.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. }))));
                if picked {
                    self.engine_start("pcb.route.re_route", json!({"board": board}));
                    return true;
                }
                Op::ReRoute
            }
            "pcb.tools.component_placement.reposition_selected_components" => {
                let Some(first) = self.reposition_next(None) else {
                    if self.board_index().is_some() {
                        self.messages.push("Reposition Selected Components: select the parts to place again first".into());
                        return true;
                    }
                    return false;
                };
                self.tool = Tool::Track { op: Op::Reposition, from: Some((Point::ZERO, first)) };
                self.reposition_prompt(first);
                return true;
            }
            "edit.move.flip_selection" | "edit.snap_selection_to_grid" if self.board_index().is_some() => {
                let parts: Vec<Sel> = self.session.selection.iter().copied().filter(|s| matches!(s, Sel::Board { board, id } if self.session.project.boards.get(*board).is_some_and(|b| b.components.iter().any(|c| c.id.0 == *id)))).collect();
                if command == "edit.move.flip_selection" {
                    if parts.is_empty() {
                        self.messages.push("Flip Selection: select the parts to flip to the other side first".into());
                    } else {
                        self.engine_start("pcb.flip", json!({"items": parts}));
                    }
                } else if self.session.selection.is_empty() {
                    self.messages.push("Snap Selection To Grid: select something first".into());
                } else {
                    let grid = super::panels::grid_param(super::board_props::step(), self.units_mm);
                    self.engine_start("edit.align.align_to_grid", json!({"grid": grid}));
                }
                return true;
            }
            "pcb.design.board_shape.define_from_selected_objects" | "pcb.design.board_shape.from_selected" | "pcb.design.board_shape.create_primitives_from_board_shape" => {
                let Some(board) = self.board_index() else { return false };
                let id = if command.ends_with("from_board_shape") { command } else { "pcb.design.board_shape.define_from_selected_objects" };
                self.engine_start(id, json!({"board": board}));
                return true;
            }
            "pcb.route.glossing.gloss_selected" | "pcb.route.glossing.gloss_all" | "pcb.route.retrace_selected" | "pcb.route.remove_loops" | "pcb.tools.reannotate.re_annotate" | "pcb.route.fanout.fan_out_selected_components" | "pcb.design.netlist.create_netlist_from_connected_copper" => {
                let Some(board) = self.board_index() else { return false };
                self.engine_start(command, json!({"board": board}));
                return true;
            }
            "pcb.route.fanout.fan_out_component" | "pcb.route.fanout.component" => {
                let Some(board) = self.board_index() else { return false };
                let b = &self.session.project.boards[board];
                let part = self.session.selection.iter().find_map(|s| match s {
                    Sel::Board { board: i, id } if *i == board => b.components.iter().find(|c| c.id.0 == *id).map(|c| c.designator.clone()),
                    _ => None,
                });
                match part {
                    Some(d) => {
                        self.engine_start("pcb.route.fanout.fan_out_component", json!({"board": board, "component": d}));
                    }
                    None => self.messages.push("Fan Out Component: select the part to fan out first".into()),
                }
                return true;
            }
            "pcb.design.netlist.edit_nets" | "pcb.design.netlist.netlist_manager" => {
                if self.board_index().is_none() {
                    return false;
                }
                self.align.nets.open = true;
                return true;
            }
            "pcb.route.glossing.gloss_net" | "pcb.route.fanout.fan_out_net" => {
                let Some(board) = self.board_index() else { return false };
                // The net of the first selected object that has one.
                let b = &self.session.project.boards[board];
                let net = self.session.selection.iter().find_map(|s| match s {
                    Sel::Board { board: i, id } if *i == board => b.items.iter().find(|x| x.id.0 == *id).and_then(|x| x.net).map(|n| b.nets[n.0 as usize].name.clone()),
                    _ => None,
                });
                match net {
                    Some(net) => {
                        self.engine_start(command, json!({"board": board, "net": net}));
                    }
                    None => self.messages.push(if command.ends_with("gloss_net") { "Smooth Net: select a track of the net to smooth first" } else { "Fan Out Net: select a track or via of the net first" }.into()),
                }
                return true;
            }
            _ => return false,
        };
        if self.board_index().is_none() {
            return false;
        }
        self.tool = Tool::Track { op, from: None };
        self.messages.push(format!("{}: {}", op.name(), op.prompt(false)));
        true
    }

    /// The selected part after `after` in board order (the first with None).
    fn reposition_next(&self, after: Option<u64>) -> Option<u64> {
        let board = self.board_index()?;
        let b = self.session.project.boards.get(board)?;
        let start = after.and_then(|a| b.components.iter().position(|c| c.id.0 == a)).map_or(0, |i| i + 1);
        b.components[start.min(b.components.len())..].iter().find(|c| self.session.selection.contains(&Sel::Board { board, id: c.id.0 })).map(|c| c.id.0)
    }

    fn reposition_prompt(&mut self, id: u64) {
        let d = self.board_index().and_then(|i| self.session.project.boards.get(i)).and_then(|b| b.components.iter().find(|c| c.id.0 == id)).map_or("?".to_string(), |c| c.designator.clone());
        self.messages.push(format!("Reposition Selected Components: {d} follows the cursor; click where it goes, right-click to stop"));
    }

    /// The track under `raw`, if any: its id and ends.
    fn track_at(&self, raw: Point, tol: Coord) -> Option<(u64, Point, Point)> {
        self.board_find(raw, tol, |b, id| b.items.iter().find(|i| i.id.0 == id).and_then(|i| if let pcb::Kind::Track { a, b, .. } = &i.kind { Some((id, *a, *b)) } else { None }))
    }

    /// A click with one of these tools. False when the tool is not one.
    pub(super) fn track_click(&mut self, raw: Point, at: Point, click: Click, tol: Coord) -> bool {
        let Tool::Track { op, from } = self.tool.clone() else { return false };
        let Some(board) = self.board_index() else { return false };
        if click != Click::Left {
            return true;
        }
        let pt2 = |q: Point| json!([q.x, q.y]);
        match (op, from) {
            (Op::Component, _) => {
                let hit = self.board_find(raw, tol, |b, id| b.components.iter().any(|c| c.id.0 == id).then_some(id));
                let Some(id) = hit else {
                    self.messages.push("Move Component: click on a part".into());
                    return true;
                };
                let _ = self.session.run("edit.select", json!({"items": [Sel::Board { board, id }]}));
                self.tool = Tool::Select;
                self.clear_drag_feedback();
                (self.drag, self.drag_view, self.opts.carry) = (Some(raw), None, 2);
            }
            (Op::Physical, _) => {
                self.engine("edit.select.physical_connection", json!({"board": board, "at": pt2(raw), "replace": true}));
            }
            (Op::ReRoute, _) => match self.track_at(raw, tol) {
                Some((id, ..)) => {
                    self.engine_start("pcb.route.re_route", json!({"board": board, "item": id}));
                }
                None => self.messages.push("Re-Route: click on a track of the connection".into()),
            },
            (Op::Reposition, None) => self.tool = Tool::Select,
            (Op::Reposition, Some((_, id))) => {
                let d = self.session.project.boards[board].components.iter().find(|c| c.id.0 == id).map(|c| c.designator.clone());
                if let Some(d) = d {
                    self.engine_start("pcb.component.set", json!({"board": board, "designator": d, "x": at.x, "y": at.y}));
                }
                match self.reposition_next(Some(id)) {
                    Some(next) => {
                        self.tool = Tool::Track { op, from: Some((Point::ZERO, next)) };
                        self.reposition_prompt(next);
                    }
                    None => {
                        self.tool = Tool::Select;
                        self.messages.push("Reposition Selected Components: done".into());
                    }
                }
                return true;
            }
            (Op::Break, None) => match self.track_at(raw, tol) {
                Some((id, ..)) => self.tool = Tool::Track { op, from: Some((raw, id)) },
                None => self.messages.push("Break Track: click on a straight track".into()),
            },
            (Op::Break, Some((q, id))) => {
                self.tool = Tool::Track { op, from: None };
                self.engine_job("edit.move.break_track", json!({"board": board, "item": id, "at": pt2(q), "to": pt2(at)}), move |shell, done| {
                    if done.is_some() {
                        shell.messages.push(format!("{}: {}", op.name(), op.prompt(false)));
                    }
                });
            }
            (Op::DragEnd, None) => {
                let end = self.track_at(raw, tol).map(|(id, a, b)| (if a.distance(raw) <= b.distance(raw) { a } else { b }, id));
                match end {
                    Some(e) => self.tool = Tool::Track { op, from: Some(e) },
                    None => self.messages.push("Drag Track End: click on the end of a track".into()),
                }
            }
            (Op::DragEnd, Some((q, id))) => {
                let p = {
                    let b = &self.session.project.boards[board];
                    let mut p = json!({"board": board, "at": pt2(q), "to": pt2(at), "tolerance": 1});
                    if let Some(layer) = b.items.iter().find(|i| i.id.0 == id).and_then(|i| if let pcb::Kind::Track { layer, .. } = &i.kind { Some(*layer) } else { None }) {
                        p["layer"] = super::areas::layer_arg(layer, &coppercraft_model::copper::layers(b));
                    }
                    p
                };
                self.engine_start("edit.move.drag_track_end", p);
                self.tool = Tool::Track { op, from: None };
            }
            (Op::Slice, None) => self.tool = Tool::Track { op, from: Some((at, 0)) },
            (Op::Slice, Some((q, _))) => {
                self.engine_start("edit.slice_tracks", json!({"board": board, "a": pt2(q), "b": pt2(at)}));
                self.tool = Tool::Track { op, from: None };
            }
        }
        if let Tool::Track { op, from: Some(_) } = self.tool {
            self.messages.push(format!("{}: {}", op.name(), op.prompt(true)));
        }
        true
    }

    /// The preview: the bent track, the stretched ends or the slice line, to the cursor.
    pub(super) fn track_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) {
        let Tool::Track { op, from } = &self.tool else { return };
        let st = Stroke::new(1.5, on_board(Color32::WHITE));
        let Some((q, id)) = *from else {
            p.circle_stroke(xf.p(at), 4.0, st);
            return;
        };
        let b = self.board_index().and_then(|i| self.session.project.boards.get(i));
        match op {
            Op::Break => {
                if let Some(pcb::Kind::Track { a, b: e, .. }) = b.and_then(|b| b.items.iter().find(|i| i.id.0 == id)).map(|i| &i.kind) {
                    p.line_segment([xf.p(*a), xf.p(at)], st);
                    p.line_segment([xf.p(at), xf.p(*e)], st);
                }
            }
            Op::DragEnd => {
                // Every track end at the picked point on the picked track's layer follows the cursor.
                let layer = b.and_then(|b| b.items.iter().find(|i| i.id.0 == id)).and_then(|i| if let pcb::Kind::Track { layer, .. } = &i.kind { Some(*layer) } else { None });
                for i in b.map(|b| b.items.as_slice()).unwrap_or_default() {
                    let pcb::Kind::Track { layer: l, a, b: e, .. } = &i.kind else { continue };
                    if Some(*l) != layer {
                        continue;
                    }
                    if *a == q {
                        p.line_segment([xf.p(at), xf.p(*e)], st);
                    } else if *e == q {
                        p.line_segment([xf.p(*a), xf.p(at)], st);
                    }
                }
            }
            Op::Slice => {
                p.line_segment([xf.p(q), xf.p(at)], Stroke::new(1.5, on_board(Color32::from_rgb(0xFF, 0x60, 0x60))));
            }
            Op::Reposition => {
                // The part's pads, moved so its origin sits on the cursor.
                if let Some(c) = b.and_then(|b| b.components.iter().find(|c| c.id.0 == id)) {
                    let (xfm, o) = (c.placement.xf(), c.placement.at);
                    for i in &c.footprint.items {
                        if let pcb::Kind::Pad(pd) = &i.kind {
                            let w = xfm.apply(pd.at);
                            p.circle_stroke(xf.p(Point { x: w.x - o.x + at.x, y: w.y - o.y + at.y }), 3.0, st);
                        }
                    }
                    p.text(xf.p(at) + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, &c.designator, egui::FontId::proportional(13.0), on_board(Color32::WHITE));
                }
            }
            Op::Component | Op::Physical | Op::ReRoute => {}
        }
        p.circle_stroke(xf.p(at), 4.0, st);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DocKind, Shell, tools::Tool};
    use coppercraft_model::pcb;
    use serde_json::json;

    fn tracks(s: &Shell) -> Vec<(i64, i64, i64, i64)> {
        s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = &i.kind { Some((a.x, a.y, b.x, b.y)) } else { None }).collect()
    }

    fn shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        let mm = |m: i64| m * 1_000_000;
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(25), mm(25)], [mm(50), mm(25)], [mm(50), mm(50)]], "width": "0.25mm"})).unwrap();
        s
    }

    #[test]
    fn break_drag_and_slice_from_the_menu() {
        // Clicks land on the 0.5 mm snap grid, as the tools snap them.
        let mm = |m: f64| (m * 1e6) as i64;
        let p = |x: f64, y: f64| coppercraft_model::geom::pt(mm(x), mm(y));
        let tol = mm(0.25);
        let mut s = shell();
        // Break Track: click the track, then where the corner goes.
        assert!(s.track_command("edit.move.break_track"));
        s.tool_click(p(35.0, 25.0), super::Click::Left, tol);
        assert!(matches!(s.tool, Tool::Track { from: Some(_), .. }));
        s.tool_click(p(35.0, 33.0), super::Click::Left, tol);
        assert!(tracks(&s).contains(&(mm(25.0), mm(25.0), mm(35.0), mm(33.0))), "{:?}", tracks(&s));
        // A right click leaves the tool, as Esc does.
        s.tool_click(p(0.0, 0.0), super::Click::Right, tol);
        assert!(s.tool == Tool::Select);
        // Drag Track End: the shared corner moves and both tracks follow.
        assert!(s.track_command("edit.move.drag_track_end"));
        s.tool_click(p(49.9, 25.1), super::Click::Left, tol);
        s.tool_click(p(52.5, 22.5), super::Click::Left, tol);
        let t = tracks(&s);
        let q = (mm(52.5), mm(22.5));
        assert!(t.iter().filter(|t| (t.0, t.1) == q || (t.2, t.3) == q).count() == 2, "{t:?}");
        // Slice Tracks: a line across the vertical track cuts it in two.
        let n = tracks(&s).len();
        assert!(s.track_command("edit.slice_tracks"));
        s.tool_click(p(47.5, 37.5), super::Click::Left, tol);
        s.tool_click(p(57.5, 37.5), super::Click::Left, tol);
        assert_eq!(tracks(&s).len(), n + 1);
    }

    #[test]
    fn drag_track_end_leaves_another_layers_track_at_a_shared_point() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        // The bottom track is created first, so it comes first in board order at the shared end.
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["10mm", "10mm"], ["20mm", "10mm"]], "width": "0.25mm"})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "10mm"], ["20mm", "20mm"]], "width": "0.25mm"})).unwrap();
        let mm = |m: f64| (m * 1e6) as i64;
        let p = |x: f64, y: f64| coppercraft_model::geom::pt(mm(x), mm(y));
        let tol = mm(0.25);
        assert!(s.track_command("edit.move.drag_track_end"));
        s.tool_click(p(20.0, 10.1), super::Click::Left, tol);
        s.tool_click(p(22.5, 12.5), super::Click::Left, tol);
        let t = tracks(&s);
        assert!(t.contains(&(mm(10.0), mm(10.0), mm(20.0), mm(10.0))), "bottom track stays: {t:?}");
        assert!(t.contains(&(mm(22.5), mm(12.5), mm(20.0), mm(20.0))) || t.contains(&(mm(20.0), mm(20.0), mm(22.5), mm(12.5))), "top track follows: {t:?}");
    }

    #[test]
    fn tab_does_not_select_disconnected_routing_on_the_same_net() {
        let mut s = shell();
        let mm = |m: i64| m * 1_000_000;
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(10), mm(70)], [mm(20), mm(70)], [mm(20), mm(80)]], "width": "0.25mm", "net": "GND"})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(60), mm(70)], [mm(70), mm(70)]], "width": "0.25mm", "net": "GND"})).unwrap();
        let b = &s.session.project.boards[0];
        let first = b.items.iter().find(|i| matches!(&i.kind, pcb::Kind::Track { a, .. } if (a.x, a.y) == (mm(10), mm(70)))).unwrap().id.0;
        s.session.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": first}]})).unwrap();
        // All three stages stay on the connected run even when no via or new layer is reached.
        for _ in 0..3 {
            s.key_command("edit.properties");
            assert_eq!(s.session.selection.len(), 2);
        }
        assert!(s.tool == Tool::Select && !s.opts.paused);
    }

    #[test]
    fn tab_on_a_differential_pair_selects_both_tracks() {
        let mut s = shell();
        let mm = |m: f64| (m * 1e6) as i64;
        for (net, y) in [("USB_P", 70.0), ("USB_N", 70.4), ("OTHER", 70.8)] {
            s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(10.0), mm(y)], [mm(20.0), mm(y)], [mm(25.0), mm(y + 5.0)]], "width": "0.2mm", "net": net})).unwrap();
        }
        let b = &s.session.project.boards[0];
        let on = |net: &str| -> Vec<u64> {
            let n = b.net(net);
            b.items.iter().filter(|i| i.net == n && matches!(i.kind, pcb::Kind::Track { .. })).map(|i| i.id.0).collect()
        };
        let (pos, neg) = (on("USB_P"), on("USB_N"));
        let mut both: Vec<u64> = pos.iter().chain(&neg).copied().collect();
        both.sort_unstable();
        // One half picked, the other half picked, and both picked: always the whole pair.
        for picked in [vec![pos[0]], vec![neg[1]], vec![pos[0], neg[0]]] {
            let items: Vec<_> = picked.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
            s.session.run("edit.select", json!({"items": items})).unwrap();
            for _ in 0..4 {
                s.key_command("edit.properties");
                let mut got: Vec<u64> = s.session.selection.iter().map(|x| match x { coppercraft_engine::Sel::Board { id, .. } => *id, _ => 0 }).collect();
                got.sort_unstable();
                assert_eq!(got, both, "picked {picked:?}");
            }
        }
    }
}
