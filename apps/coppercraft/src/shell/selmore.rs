//! PCB Edit > Select and Deselect: Lasso Select (Tool::Lasso), All on Layer, Free Objects, All
//! Locked, Component Connections and Component Nets, and a board's Inside Area, Outside Area and
//! Toggle Selection (Tool::Pick; a sheet's are in shell/sch_tools.rs). Physical Connection is a pick tool in
//! shell/trackedit.rs. The engine commands are in coppercraft-engine commands/selmore.rs.

use super::Shell;
use super::tools::{Click, Tool};
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb;
use egui::{Color32, Stroke};
use serde_json::{Value, json};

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

/// The engine's name for a layer: its copper number, or a name it reads.
fn layer_arg(l: pcb::Layer) -> Option<Value> {
    Some(match l {
        pcb::Layer::Copper(n) => json!(n),
        pcb::Layer::Mechanical(n) => json!(format!("mechanical{n}")),
        pcb::Layer::Plane(_) => return None,
        pcb::Layer::TopOverlay => json!("top_silk"),
        pcb::Layer::BottomOverlay => json!("bottom_silk"),
        pcb::Layer::TopPaste => json!("top_paste"),
        pcb::Layer::BottomPaste => json!("bottom_paste"),
        pcb::Layer::TopSolder => json!("top_solder"),
        pcb::Layer::BottomSolder => json!("bottom_solder"),
        pcb::Layer::KeepOut => json!("keepout"),
        pcb::Layer::DrillGuide => json!("drill_guide"),
        pcb::Layer::DrillDrawing => json!("drill_drawing"),
        pcb::Layer::MultiLayer => json!("multilayer"),
    })
}

impl Shell {
    /// The select and deselect menu commands above. False for anything else, or with no board open.
    pub(super) fn selmore_command(&mut self, command: &str) -> bool {
        if command == "edit.select.lasso_select" && (self.board_index().is_some() || self.sheet_index().is_some()) {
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
                match layer_arg(l) {
                    Some(arg) => {
                        self.engine(command, json!({"board": board, "layer": arg}));
                    }
                    None => self.messages.push("All on Layer: pick a signal or other layer tab (plane layers hold no objects)".into()),
                }
            }
            "edit.select.free_objects" | "edit.deselect.free_objects" | "edit.select.all_locked" | "edit.deselect.all_locked" | "edit.select.component_connections" | "edit.select.component_nets" => {
                self.engine(command, json!({"board": board}));
            }
            _ => return false,
        }
        true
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
                self.engine(command, json!({"board": board, "a": [a.x, a.y], "b": [at.x, at.y]}));
                self.keep_pickable();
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
