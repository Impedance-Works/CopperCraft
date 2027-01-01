//! PCB Edit > Select and Deselect: Lasso Select (Tool::Lasso), All on Layer, Free Objects, All
//! Locked, Component Connections and Component Nets, and a board's Inside Area, Outside Area and
//! Toggle Selection (Tool::Pick; a sheet's are in shell/sch_tools.rs). Physical Connection is a pick tool in
//! shell/trackedit.rs. The engine commands are in coppercraft-engine commands/selmore.rs.

use super::Shell;
use super::tools::{Click, Tool};
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb;
use egui::{Color32, Stroke};
use serde_json::json;
use std::collections::HashSet;

/// What a board selects by area or click: the command, its name, and whether it takes a box.
pub(super) const AREAS: [(&str, &str, bool); 6] = [
    ("edit.select.inside_area", "Select Inside Area", true),
    ("edit.select.outside_area", "Select Outside Area", true),
    ("edit.select.toggle_selection", "Toggle Selection", false),
    ("edit.deselect.inside_area", "Deselect Inside Area", true),
    ("edit.deselect.outside_area", "Deselect Outside Area", true),
    ("edit.deselect.toggle_selection", "Toggle Selection", false),
];

/// The colour of a selection box or lasso.
pub(super) const LINE: Color32 = Color32::from_rgb(120, 200, 255);

impl Shell {
    /// The select and deselect menu commands above. False for anything else, or with no board open.
    pub(super) fn selmore_command(&mut self, command: &str) -> bool {
        if command == "edit.select.lasso_select" && (self.board_index().is_some() || self.sheet_index().is_some()) {
            if self.st.tool.take().is_some() {
                self.opts.resume();
            }
            self.tool = Tool::Lasso { points: vec![] };
            self.messages.push("Lasso Select: click around the objects, right-click to close the lasso".into());
            return true;
        }
        let Some(board) = self.board_index() else { return false };
        if let Some(area) = AREAS.iter().position(|a| a.0 == command) {
            self.tool = Tool::Pick { area, corner: None };
            return true;
        }
        match command {
            "edit.select.all_on_layer" | "edit.deselect.all_on_layer" => {
                let l = self.layers.get(self.active_layer).map_or(pcb::Layer::Copper(0), |l| l.id);
                let arg = self.layer_arg(l);
                self.engine(command, json!({"board": board, "layer": arg}));
            }
            "edit.select.free_objects" | "edit.deselect.free_objects" | "edit.select.all_locked" | "edit.deselect.all_locked" | "edit.select.component_connections" | "edit.select.component_nets" => {
                self.engine(command, json!({"board": board}));
            }
            _ => return false,
        }
        true
    }

    /// Take out of the selection what the Selection Filter does not let through, but for what was
    /// selected before (`had`): the filter is for picking more, not for what is picked already.
    fn keep_filtered(&mut self, had: &HashSet<Sel>) {
        let (board_f, sheet_f) = (super::board_props::filter(), super::sch_filter::filter());
        if board_f == super::board_props::ALL && sheet_f == super::sch_filter::ALL {
            return;
        }
        let new: HashSet<Sel> = self.session.selection.iter().copied().filter(|s| !had.contains(s)).collect();
        let mut out: HashSet<Sel> = HashSet::new();
        for (board, b) in self.session.project.boards.iter().enumerate() {
            let on = |k| super::board_props::lets(board_f, k);
            out.extend(b.items.iter().filter(|i| !on(Some(&i.kind))).map(|i| Sel::Board { board, id: i.id.0 }));
            for c in &b.components {
                out.extend((!on(None)).then_some(Sel::Board { board, id: c.id.0 }));
                out.extend(c.footprint.items.iter().filter(|i| !on(Some(&i.kind))).map(|i| Sel::Part { board, id: c.id.0, item: i.id.0 }));
            }
            out.extend(b.arrays.iter().filter(|_| !on(None)).map(|a| Sel::Board { board, id: a.id.0 }));
        }
        for (sheet, s) in self.session.project.sheets.iter().enumerate() {
            out.extend(s.items.iter().filter(|i| sheet_f & (1 << super::sch_filter::object_of(&i.kind)) == 0).map(|i| Sel::Sheet { sheet, id: i.id.0 }));
        }
        let items: Vec<Sel> = self.session.selection.iter().copied().filter(|s| !(new.contains(s) && out.contains(s))).collect();
        if items.len() < self.session.selection.len() {
            let _ = self.session.run("edit.select", json!({"items": items}));
        }
    }

    /// A click with the lasso: left adds a corner. False when the tool is not the lasso.
    pub(super) fn lasso_click(&mut self, at: Point, click: Click) -> bool {
        let Tool::Lasso { mut points } = self.tool.clone() else { return false };
        if click == Click::Left {
            points.push(at);
            self.tool = Tool::Lasso { points };
        }
        true
    }

    /// A click with an area or toggle tool. A box puts the tool away, as on a sheet; toggle goes on
    /// to the next object. False when the tool is not one of these.
    pub(super) fn area_pick_click(&mut self, raw: Point, at: Point, click: Click, tol: Coord) -> bool {
        let (Tool::Pick { area, corner }, Some(board)) = (self.tool.clone(), self.board_index()) else { return false };
        let (command, _, boxed) = AREAS[area];
        match corner {
            _ if click != Click::Left => {}
            _ if !boxed => {
                if let Some(&hit) = self.choices_at(raw, tol).first() {
                    self.toggle_clicked_selection(hit);
                }
            }
            None => self.tool = Tool::Pick { area, corner: Some(at) },
            Some(a) => {
                let had = self.session.selection.iter().copied().collect();
                self.engine(command, json!({"board": board, "a": [a.x, a.y], "b": [at.x, at.y]}));
                self.keep_pickable();
                self.keep_filtered(&had);
                self.tool = Tool::Select;
            }
        }
        true
    }

    /// Close the lasso: select what lies inside it, and start a new one. Fewer than three corners
    /// leave the tool.
    pub(super) fn lasso_finish(&mut self) {
        let Tool::Lasso { points } = self.tool.clone() else { return };
        let doc = match (self.board_index(), self.sheet_index()) {
            (Some(b), _) => json!({"board": b}),
            (_, Some(s)) => json!({"sheet": s}),
            _ => return,
        };
        if points.len() < 3 {
            self.tool = Tool::Select;
            return;
        }
        let mut v = doc;
        v["points"] = points.iter().map(|q| json!([q.x, q.y])).collect();
        v["replace"] = json!(true);
        self.engine("edit.select.lasso_select", v);
        self.keep_pickable();
        self.keep_filtered(&HashSet::new());
        self.tool = Tool::Lasso { points: vec![] };
    }

    /// The lasso drawn so far, closed back to its start through the cursor.
    pub(super) fn lasso_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) {
        let Tool::Lasso { points } = &self.tool else { return };
        let st = Stroke::new(1.0, self.canvas_ink(LINE));
        let mut ring: Vec<egui::Pos2> = points.iter().map(|q| xf.p(*q)).collect();
        ring.push(xf.p(at));
        for w in ring.windows(2) {
            p.line_segment([w[0], w[1]], st);
        }
        if ring.len() > 2 {
            p.line_segment([ring[ring.len() - 1], ring[0]], Stroke::new(1.0, st.color.gamma_multiply(0.5)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tools::{Click, Tool};
    use super::super::{DocKind, Shell};
    use coppercraft_model::geom::pt;
    use serde_json::json;

    #[test]
    fn lasso_and_layer_select_from_the_menu() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let mm = 1_000_000;
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[5 * mm, 5 * mm], [15 * mm, 5 * mm]], "width": "0.25mm"})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[30 * mm, 30 * mm], [40 * mm, 30 * mm]], "width": "0.25mm"})).unwrap();
        assert!(s.selmore_command("edit.select.lasso_select"));
        for q in [pt(0, 0), pt(20 * mm, 0), pt(20 * mm, 20 * mm), pt(0, 20 * mm)] {
            s.tool_click(q, Click::Left, mm / 10);
        }
        s.tool_click(pt(0, 0), Click::Right, mm / 10);
        assert_eq!(s.session.selection.len(), 1);
        assert_eq!(s.tool, Tool::Lasso { points: vec![] });
        s.tool_click(pt(0, 0), Click::Right, mm / 10);
        assert_eq!(s.tool, Tool::Select);
        assert!(s.selmore_command("edit.select.all_on_layer"));
        assert_eq!(s.session.selection.len(), 2);
        assert!(s.selmore_command("edit.deselect.free_objects"));
        assert!(s.session.selection.is_empty());
    }

    #[test]
    fn areas_and_toggle_on_a_board() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let mm = 1_000_000;
        for (x, layer) in [(5, 0), (30, 0), (12, 1)] {
            s.session.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": [[x * mm, 5 * mm], [(x + 5) * mm, 5 * mm]], "width": "0.25mm"})).unwrap();
        }
        let ids: Vec<u64> = s.session.project.boards[0].items.iter().rev().take(3).rev().map(|i| i.id.0).collect();
        let boxed = |s: &mut Shell, command: &str| {
            s.dispatch(command);
            s.tool_click(pt(0, 0), Click::Left, mm / 10);
            s.tool_click(pt(20 * mm, 20 * mm), Click::Left, mm / 10);
            assert_eq!(s.tool, Tool::Select, "{command}");
            let mut on: Vec<usize> = s.session.selection.iter().filter_map(|x| ids.iter().position(|i| matches!(x, coppercraft_engine::Sel::Board { id, .. } if id == i))).collect();
            on.sort();
            on
        };
        s.session.selection.clear();
        assert_eq!(boxed(&mut s, "edit.select.inside_area"), [0, 2]);
        assert_eq!(boxed(&mut s, "edit.select.outside_area"), [0, 1, 2]);
        assert_eq!(boxed(&mut s, "edit.deselect.inside_area"), [1]);
        assert_eq!(boxed(&mut s, "edit.deselect.outside_area"), [0usize; 0]);
        // What is on a hidden layer is left alone.
        let bottom = s.layers.iter().position(|l| l.id == coppercraft_model::pcb::Layer::Copper(1)).unwrap();
        s.layers[bottom].visible = false;
        assert_eq!(boxed(&mut s, "edit.select.inside_area"), [0]);
        // Toggle takes one object after another until Esc.
        s.dispatch("edit.select.toggle_selection");
        for (x, left) in [(7, 0), (32, 1), (32, 0)] {
            s.tool_click(pt(x * mm, 5 * mm), Click::Left, mm / 10);
            assert_eq!(s.session.selection.len(), left);
        }
        s.tool_click(pt(0, 0), Click::Right, mm / 10);
        assert_eq!(s.tool, Tool::Select);
    }

    #[test]
    fn select_all_on_layer_takes_a_plane_layers_objects() {
        use coppercraft_model::pcb::{Layer, LayerStack, StackKind, StackLayer};
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let copper = [Layer::Copper(0), Layer::Plane(0), Layer::Copper(1)];
        s.session.project.boards[0].stack = LayerStack { layers: copper.map(|l| sl(l, if matches!(l, Layer::Plane(_)) { StackKind::Plane } else { StackKind::Signal })).into() };
        s.session.run("pcb.place.fill", json!({"board": 0, "layer": 1, "a": ["5mm", "5mm"], "b": ["10mm", "10mm"]})).unwrap();
        let id = s.session.project.boards[0].items.last().unwrap().id.0;
        s.layers[s.active_layer].id = Layer::Plane(0);
        s.session.selection.clear();
        assert!(s.selmore_command("edit.select.all_on_layer"));
        assert_eq!(s.session.selection, [coppercraft_engine::Sel::Board { board: 0, id }], "{:?}", s.messages.last());
    }

    #[test]
    fn menu_selection_respects_the_selection_filter() {
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                super::super::board_props::ONLY.set(None);
                super::super::sch_filter::ONLY.set(None);
            }
        }
        let _restore = Restore;
        super::super::board_props::ONLY.set(Some(super::super::board_props::ALL & !1));
        let mm = 1_000_000;
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[5 * mm, 5 * mm], [15 * mm, 5 * mm]], "width": "0.25mm"})).unwrap();
        s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [10 * mm, 10 * mm], "designator": "R1"})).unwrap();
        let want = [coppercraft_engine::Sel::Board { board: 0, id: s.session.project.boards[0].items.last().unwrap().id.0 }];
        s.dispatch("edit.select.inside_area");
        s.tool_click(pt(0, 0), Click::Left, mm / 10);
        s.tool_click(pt(20 * mm, 20 * mm), Click::Left, mm / 10);
        assert_eq!(s.session.selection, want);
        // A part picked before the filter was set stays, and Deselect takes out only what is inside.
        let part = coppercraft_engine::Sel::Board { board: 0, id: s.session.project.boards[0].components.last().unwrap().id.0 };
        for (command, left) in [("edit.select.inside_area", vec![part, want[0]]), ("edit.deselect.outside_area", vec![part, want[0]])] {
            s.session.selection = vec![part, want[0]];
            s.dispatch(command);
            s.tool_click(pt(0, 0), Click::Left, mm / 10);
            s.tool_click(pt(20 * mm, 20 * mm), Click::Left, mm / 10);
            assert_eq!(s.session.selection, left, "{command}");
        }
        s.session.selection.clear();
        assert!(s.selmore_command("edit.select.lasso_select"));
        for q in [pt(0, 0), pt(20 * mm, 0), pt(20 * mm, 20 * mm), pt(0, 20 * mm)] {
            s.tool_click(q, Click::Left, mm / 10);
        }
        s.tool_click(pt(0, 0), Click::Right, mm / 10);
        assert_eq!(s.session.selection, want);
        let mut sh = Shell::new(&egui::Context::default(), None);
        sh.active = sh.docs.iter().position(|d| d.kind == DocKind::Schematic).unwrap();
        let sheet = sh.sheet_index().unwrap();
        let mil = 25_400;
        sh.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[1000 * mil, 1000 * mil], [2000 * mil, 1000 * mil]]})).unwrap();
        super::super::sch_filter::ONLY.set(Some(super::super::sch_filter::ALL & !(1 << 1)));
        sh.session.selection.clear();
        assert!(sh.selmore_command("edit.select.lasso_select"));
        for q in [pt(500 * mil, 500 * mil), pt(2500 * mil, 500 * mil), pt(1500 * mil, 2000 * mil)] {
            sh.tool_click(q, Click::Left, mil);
        }
        sh.tool_click(pt(0, 0), Click::Right, mil);
        assert!(sh.session.selection.is_empty(), "{:?}", sh.session.selection);
    }

    #[test]
    fn lasso_ends_a_schematic_placement_tool() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Schematic).unwrap();
        let sheet = s.sheet_index().unwrap();
        let mil = 25_400;
        s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[1000 * mil, 1000 * mil], [2000 * mil, 1000 * mil]]})).unwrap();
        s.dispatch("sch.place.port");
        assert!(s.st.tool.is_some());
        s.dispatch("edit.select.lasso_select");
        assert!(s.st.tool.is_none(), "the placement tool is put away");
        assert_eq!(s.tool, Tool::Lasso { points: vec![] });
        s.session.selection.clear();
        for q in [pt(500 * mil, 500 * mil), pt(2500 * mil, 500 * mil), pt(1500 * mil, 2000 * mil)] {
            s.tool_click(q, Click::Left, mil);
        }
        s.tool_click(pt(0, 0), Click::Right, mil);
        assert_eq!(s.session.selection.len(), 1);
    }

    #[test]
    fn lasso_on_a_sheet() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Schematic).unwrap();
        let sheet = s.sheet_index().unwrap();
        let mil = 25_400;
        s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[1000 * mil, 1000 * mil], [2000 * mil, 1000 * mil]]})).unwrap();
        s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[5000 * mil, 5000 * mil], [6000 * mil, 5000 * mil]]})).unwrap();
        s.session.selection.clear();
        assert!(s.selmore_command("edit.select.lasso_select"));
        for q in [pt(500 * mil, 500 * mil), pt(2500 * mil, 500 * mil), pt(1500 * mil, 2000 * mil)] {
            s.tool_click(q, Click::Left, mil);
        }
        s.tool_click(pt(0, 0), Click::Right, mil);
        assert_eq!(s.session.selection.len(), 1);
    }
}
