//! Board tools beyond routing (the board shape, polygon pours, strings and holes) and the keys
//! that act on whatever is being placed, dragged or routed: Space, L, X, Y, `*`, Shift+Space, Tab.
//! Every change is an engine command.

use super::Shell;
use super::prop_rows as rows;
use super::tool_rows;
use super::tools::{Click, Tool, len, xy};
use crate::view::{self, on_board};
use coppercraft_engine::Sel;
use coppercraft_keymap::Context;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb;
use egui::{Align2, Color32, FontId, Shape, Stroke};
use serde_json::json;

const SHAPE: Color32 = Color32::from_rgb(0xFF, 0xD0, 0x40);

/// Routing corner styles, cycled with Shift+Space in Altium's order.
pub const CORNERS: [&str; 5] = ["45 degree", "45 degree with arc", "90 degree", "90 degree with arc", "Any angle"];

impl Shell {
    /// Start a board tool from a menu or key. False for any other command.
    pub(super) fn board_tool(&mut self, command: &str) -> bool {
        let Some(board) = self.board_index() else { return false };
        self.tool = match command {
            "pcb.design.board_shape.define_from_rectangle" => Tool::Shape { points: vec![], rect: true },
            "pcb.design.board_shape.redefine_board_shape" => Tool::Shape { points: vec![], rect: false },
            "pcb.place.polygon_pour" => {
                self.show_panel("view.panel.properties");
                Tool::Pour { points: vec![] }
            }
            "pcb.tools.component_placement.arrange_within_rectangle" => Tool::Arrange { corner: None },
            "pcb.place.string" => {
                self.show_panel("view.panel.properties");
                Tool::Text
            }
            "pcb.place.hole" => Tool::Hole,
            "pcb.tools.polygon_pours.repour_selected" => {
                let b = &self.session.project.boards[board];
                let pour = |id: &u64| b.items.iter().any(|i| i.id.0 == *id && matches!(i.kind, pcb::Kind::Pour(_)));
                let ids: Vec<u64> = self.session.selection.iter().filter_map(|s| if let Sel::Board { board: at, id } = s { (*at == board).then_some(*id) } else { None }).filter(pour).collect();
                match ids[..] {
                    [] => self.messages.push("Repour Selected: select a polygon pour first (click its edge)".into()),
                    _ => self.engine_start("pcb.pour.repour", json!({"board": board, "ids": ids})),
                }
                return true;
            }
            "pcb.tools.repour_all" => {
                self.engine_start("pcb.pour.repour", json!({"board": board}));
                return true;
            }
            "pcb.tools.convert.create_region_from_selected_primitives" | "pcb.tools.convert.create_board_cutout_from_selected_primitives" | "pcb.tools.convert.create_polygon_from_selected_primitives" | "pcb.tools.polygon_pours.repour_modified" | "pcb.tools.polygon_pours.shelve_selected" | "pcb.tools.polygon_pours.shelve_all_polygons" | "pcb.tools.polygon_pours.restore_all_polygons" => {
                self.engine_start(command, json!({"board": board}));
                return true;
            }
            "pcb.tools.polygon_pours.restore_selected" => {
                // Shelved pours are not drawn, so they cannot be selected: unshelve them all, or list them.
                let n = self.session.project.boards.get(board).map_or(0, |b| b.shelved.len());
                match n {
                    0 => self.messages.push("Unshelve Selected: no polygon pours are shelved".into()),
                    _ => {
                        let ids: Vec<u64> = self.session.project.boards[board].shelved.iter().map(|i| i.id.0).collect();
                        self.engine_start("pcb.tools.polygon_pours.restore_selected", json!({"board": board, "ids": ids}));
                    }
                }
                return true;
            }
            _ => return false,
        };
        true
    }

    /// Whether the board tool in hand puts its points on the grid and not on pads, vias and track ends.
    pub(super) fn grid_tool(&self) -> bool {
        matches!(self.tool, Tool::Shape { .. } | Tool::Pour { .. } | Tool::Text | Tool::Hole | Tool::Arrange { .. } | Tool::Area { .. } | Tool::StitchArea { .. } | Tool::PadArray | Tool::Dimension { .. } | Tool::Track { .. })
    }

    /// A click with a board tool. False when the tool is not one of these.
    pub(super) fn board_tool_click(&mut self, at: Point, click: Click) -> bool {
        let Some(board) = self.board_index() else { return false };
        let active = self.layers[self.active_layer].id;
        match self.tool.clone() {
            Tool::Shape { mut points, rect: true } => match (click, points.first()) {
                (Click::Left, None) => self.tool = Tool::Shape { points: vec![at], rect: true },
                (Click::Left, Some(&a)) => {
                    points.clear();
                    self.engine_job("pcb.outline.rect", json!({"board": board, "a": [a.x, a.y], "b": [at.x, at.y], "corner_radius": self.opts.corner_radius}), |shell, done| {
                        shell.tool = if done.is_some() { Tool::Select } else { Tool::Shape { points, rect: true } };
                    });
                }
                _ => self.tool = Tool::Select,
            },
            Tool::Shape { mut points, .. } | Tool::Pour { mut points } => {
                // A click on the first corner, a double click or a right click closes the shape.
                let close = click != Click::Left || (points.len() >= 3 && points[0] == at);
                if !close {
                    if points.last() != Some(&at) {
                        points.push(at);
                    }
                    self.tool = match self.tool {
                        Tool::Pour { .. } => Tool::Pour { points },
                        _ => Tool::Shape { points, rect: false },
                    };
                } else {
                    self.board_finish();
                }
            }
            Tool::Arrange { corner } => match (click, corner) {
                (Click::Left, None) => self.tool = Tool::Arrange { corner: Some(at) },
                (Click::Left, Some(a)) => {
                    let (lo, hi) = (Point { x: a.x.min(at.x), y: a.y.min(at.y) }, Point { x: a.x.max(at.x), y: a.y.max(at.y) });
                    self.engine_job("pcb.arrange.within_rectangle", json!({"board": board, "x": lo.x, "y": lo.y, "width": hi.x - lo.x, "height": hi.y - lo.y}), |shell, done| {
                        shell.tool = if done.is_some() { Tool::Select } else { Tool::Arrange { corner: None } };
                    });
                }
                _ => self.tool = Tool::Select,
            },
            Tool::Text if click == Click::Left => {
                let layer = self.layer_arg(active);
                self.engine_start("pcb.place.text", json!({"board": board, "at": [at.x, at.y], "text": self.opts.text, "height": self.opts.text_height, "layer": layer, "rotation": self.opts.text_rotation}));
            }
            Tool::Hole if click == Click::Left => {
                self.engine_start("pcb.place.hole", json!({"board": board, "at": [at.x, at.y], "diameter": self.opts.hole}));
            }
            Tool::Text | Tool::Hole => self.tool = Tool::Select,
            _ => return false,
        }
        true
    }

    /// Close the polygon in progress: the board shape or a pour. Fewer than three corners does nothing.
    pub(super) fn board_finish(&mut self) {
        let board = self.board_index().unwrap_or(0);
        let layer = match self.layers[self.active_layer].id {
            l @ (pcb::Layer::Copper(_) | pcb::Layer::Plane(_)) => self.layer_arg(l),
            _ => json!(0),
        };
        match std::mem::replace(&mut self.tool, Tool::Select) {
            Tool::Shape { points, rect: false } if points.len() >= 3 => {
                self.engine_start("pcb.outline.polygon", json!({"board": board, "points": xy(&points), "corner_radius": self.opts.corner_radius}));
            }
            Tool::Pour { points } if points.len() >= 3 => {
                self.engine_start("pcb.pour.add", json!({"board": board, "layer": layer, "net": self.opts.pour_net, "points": xy(&points), "settings": self.areas.pour_settings()}));
                self.tool = Tool::Pour { points: vec![] };
            }
            Tool::Pour { .. } => self.tool = Tool::Pour { points: vec![] },
            _ => {}
        }
    }

    /// The colour `c` of a mark that is drawn on boards and sheets alike, for the one in front.
    pub(super) fn canvas_ink(&self, c: Color32) -> Color32 {
        if self.board_index().is_some() { on_board(c) } else { c }
    }

    pub(super) fn copper_count(&self) -> usize {
        self.board_index().and_then(|b| self.session.project.boards.get(b)).map_or(2, |b| b.stack.copper_count().max(2))
    }

    /// The preview of a board tool at the snapped cursor. False when the tool is not one of these.
    pub(super) fn board_tool_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let (c, shape) = (xf.p(at), on_board(SHAPE));
        let cross = |col: Color32| {
            p.line_segment([c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)], Stroke::new(1.0, col));
            p.line_segment([c - egui::vec2(0.0, 6.0), c + egui::vec2(0.0, 6.0)], Stroke::new(1.0, col));
        };
        match &self.tool {
            Tool::Shape { points, rect: true } => {
                if let Some(&a) = points.first() {
                    p.rect_stroke(egui::Rect::from_two_pos(xf.p(a), c), 0.0, Stroke::new(1.5, shape), egui::StrokeKind::Middle);
                    let size = |v: Coord| super::panels::len_text(v.abs(), self.units_mm);
                    p.text(c + egui::vec2(10.0, 10.0), Align2::LEFT_TOP, format!("{} x {}", size(at.x - a.x), size(at.y - a.y)), FontId::proportional(12.0), shape);
                }
                cross(shape);
            }
            Tool::Arrange { corner } => {
                if let Some(a) = *corner {
                    p.rect_stroke(egui::Rect::from_two_pos(xf.p(a), c), 0.0, Stroke::new(1.5, shape), egui::StrokeKind::Middle);
                }
                cross(shape);
            }
            Tool::Shape { points, .. } | Tool::Pour { points } => {
                let col = if matches!(self.tool, Tool::Pour { .. }) { self.layers[self.active_layer].color } else { shape };
                let mut pts: Vec<egui::Pos2> = points.iter().map(|q| xf.p(*q)).collect();
                pts.push(c);
                p.add(Shape::line(pts.clone(), Stroke::new(1.5, col)));
                if pts.len() >= 3 {
                    p.extend(Shape::dashed_line(&[c, pts[0]], Stroke::new(1.0, col), 6.0, 4.0));
                }
                if let Some(first) = points.first().filter(|f| **f == at && points.len() >= 3) {
                    p.circle_stroke(xf.p(*first), 7.0, Stroke::new(1.5, on_board(Color32::WHITE)));
                }
                cross(col);
            }
            Tool::Text => {
                let board = self.board_index().unwrap_or(0);
                let h = len(&self.opts.text_height).unwrap_or(1_000_000);
                let layer = self.layers[self.active_layer].id;
                if let Some(t) = coppercraft_engine::commands::board_text_at(&self.session, board, at, &self.opts.text, h, layer, self.opts.text_rotation) {
                    view::board_text(p, xf, &t, self.layers[self.active_layer].color);
                }
                cross(on_board(Color32::WHITE));
            }
            Tool::Hole => {
                let d = len(&self.opts.hole).unwrap_or(3_200_000);
                p.circle_filled(c, xf.len(d / 2).max(2.0), view::palette().hole());
                p.circle_stroke(c, xf.len(d / 2).max(2.0), Stroke::new(1.0, view::palette().metal()));
                cross(on_board(Color32::WHITE));
            }
            _ => return false,
        }
        true
    }

    /// Properties for a board tool. False when the tool is not one of these.
    pub(super) fn board_tool_props(&mut self, ui: &mut egui::Ui) -> bool {
        if matches!(self.tool, Tool::Shape { .. }) {
            let (title, hint) = if matches!(self.tool, Tool::Shape { rect: true, .. }) {
                ("Board Shape", "Click two opposite corners, or drag from one to the other")
            } else {
                ("Board Shape", "Click each corner; click the first again, or right click, to close")
            };
            let mm = self.units_mm;
            let mut radius = self.opts.corner_radius.clone();
            tool_rows::panel(ui, title, hint, |ui| {
                rows::section(ui, |ui| {
                    tool_rows::length(ui, "Radius", "Corner radius of the board outline", &mut radius, "", mm);
                });
            });
            self.opts.corner_radius = radius;
            return true;
        }
        if matches!(self.tool, Tool::Pour { .. }) {
            let nets: Vec<String> = self.board_index().and_then(|b| self.session.project.boards.get(b)).map(|b| b.nets.iter().map(|n| n.name.clone()).collect()).unwrap_or_default();
            let mut net = self.opts.pour_net.clone();
            tool_rows::panel(ui, "Polygon Pour", "Click each corner; click the first again or right click to pour", |ui| {
                rows::section(ui, |ui| {
                    super::areas::net_row(ui, "pour_net", "The net it is on", "No Net", &mut net, &nets);
                    // A pour goes on a copper layer, or the top layer when the active layer is not copper (board_finish).
                    self.tool_layer(ui, "The copper layer the pour goes on", |l| matches!(l, pcb::Layer::Copper(_) | pcb::Layer::Plane(_)));
                });
                rows::section(ui, |ui| self.hold_props(ui));
                self.pour_props(ui);
            });
            self.opts.pour_net = net;
            return true;
        }
        if matches!(self.tool, Tool::Arrange { .. }) {
            tool_rows::panel(ui, "Arrange Within Rectangle", "Select the parts first, then click two opposite corners of the area", |_| {});
            return true;
        }
        if matches!(self.tool, Tool::Text) {
            let mm = self.units_mm;
            let mut text = self.opts.text.clone();
            let mut height = self.opts.text_height.clone();
            let mut rotation = self.opts.text_rotation;
            let turn = match self.keys.shortcut("edit.rotate", Context::Pcb) {
                Some(key) => format!("Turn the text ({key})"),
                None => "Turn the text".into(),
            };
            tool_rows::panel(ui, "String", "Click to place the string", |ui| {
                rows::section(ui, |ui| {
                    tool_rows::text(ui, "Text", "The text to place", &mut text, "", false);
                    self.tool_layer(ui, "The layer the text goes on", |_| true);
                    tool_rows::length(ui, "Height", "Height of the characters", &mut height, "", mm);
                    tool_rows::angle(ui, "Rotation", &turn, &mut rotation, "");
                });
            });
            self.opts.text = text;
            self.opts.text_height = height;
            self.opts.text_rotation = rotation;
            return true;
        }
        if matches!(self.tool, Tool::Hole) {
            let mm = self.units_mm;
            let mut hole = self.opts.hole.clone();
            tool_rows::panel(ui, "Hole", "Click to place a non-plated hole", |ui| {
                rows::section(ui, |ui| {
                    tool_rows::length(ui, "Diameter", "Diameter of the hole through the board", &mut hole, "", mm);
                });
            });
            self.opts.hole = hole;
            return true;
        }
        false
    }

    /// Keys that act on what is being placed, dragged or routed, before their usual meaning.
    pub(super) fn tool_key(&mut self, command: &str) -> bool {
        if self.pair_key(command) || self.route_key(command) {
            return true;
        }
        let board = self.board_index();
        if let Some(which) = command.strip_prefix("view.switch_layer.").filter(|_| board.is_some() && !self.layers.is_empty()) {
            let (n, at) = (self.layers.len(), self.active_layer);
            let to = match which {
                "next_layer" => Some((at + 1) % n),
                "previous_layer" | "previous_signal_layer" => Some((at + n - 1) % n),
                _ => self.end_signal_layer(which).and_then(|n| self.layers.iter().position(|l| l.id == pcb::Layer::Copper(n))),
            };
            if let Some(i) = to {
                self.active_layer = i;
            }
            return to.is_some();
        }
        match (command, &mut self.tool) {
            ("edit.rotate", Tool::Text) => self.opts.text_rotation = (self.opts.text_rotation + 90.0) % 360.0,
            ("pcb.layer.flip", Tool::PlacePart { .. }) if board.is_some() => self.opts.bottom = !self.opts.bottom,
            ("edit.mirror_x" | "edit.mirror_y", Tool::PlacePart { .. }) => {
                if board.is_some() {
                    self.messages.push("A footprint is mirrored by putting it on the bottom side: press L".into());
                } else if command.ends_with('x') {
                    self.opts.mirror.0 = !self.opts.mirror.0;
                } else {
                    self.opts.mirror.1 = !self.opts.mirror.1;
                }
            }
            ("edit.cycle_corner_mode", Tool::Route { .. } | Tool::Pair) => {
                let next = (self.opts.corner + 1) % CORNERS.len() as u8;
                self.set_route_corner(next);
            }
            ("pcb.route.cycle_conflict_mode", _) if board.is_some() => self.cycle_route_mode(),
            ("pcb.route.replace_old", _) if board.is_some() => self.toggle_replace_old_routes(),
            ("pcb.route.choose_width", _) if board.is_some() => self.size_pick_open(false),
            ("pcb.route.choose_via_size", _) if board.is_some() => self.size_pick_open(true),
            ("place.backspace", Tool::Route { points, .. }) if !points.is_empty() => self.live_back(),
            ("pcb.layer.next_signal", Tool::Route { points, .. }) if !points.is_empty() => self.route_layer_switch(),
            ("pcb.layer.flip", Tool::Route { points, .. }) if !points.is_empty() => self.route_layer_flip(),
            ("edit.rotate", Tool::Route { .. } | Tool::Pair) => self.route_flip(),
            // While routing, or for the next track.
            ("pcb.route.arc_smaller", _) if board.is_some() => self.route_arc(0.8),
            ("pcb.route.arc_larger", _) if board.is_some() => self.route_arc(1.25),
            ("pcb.route.via_spacing_narrower", _) if board.is_some() => self.pair_via_spacing(false),
            ("pcb.route.via_spacing_wider", _) if board.is_some() => self.pair_via_spacing(true),
            ("edit.properties", tool) if *tool != Tool::Select => {
                self.opts.focus = matches!(tool, Tool::Power { .. } | Tool::Label { .. } | Tool::Tune(_) | Tool::Via)
                    || (board.is_none() && matches!(tool, Tool::PlacePart { .. }));
                self.show_panel("view.panel.properties");
            }
            ("place.backspace", Tool::Shape { points, .. } | Tool::Pour { points } | Tool::Area { points, .. }) => {
                points.pop();
            }
            _ if (self.drag.is_some() && self.opts.drag_text.is_none()) || (board.is_some() && command == "pcb.layer.flip") => {
                // While a drag is held (or on a selection, for L), act on the selection.
                let has_parts = board.and_then(|b| self.session.project.boards.get(b)).is_some_and(|b| self.session.selection.iter().any(|s| matches!(s, Sel::Board { id, .. } if b.components.iter().any(|c| c.id.0 == *id))));
                match command {
                    "edit.rotate" | "edit.move.rotate_selection_clockwise" => {
                        let angle = if command == "edit.rotate" { 90 } else { 270 };
                        self.engine("edit.rotate", json!({"angle": angle}));
                    }
                    "pcb.layer.flip" if has_parts && self.drag.is_none() => {
                        self.engine_start("pcb.flip", json!({}));
                    }
                    // The held parts go on following the pointer, so this one is waited for.
                    "pcb.layer.flip" if has_parts => {
                        self.engine("pcb.flip", json!({}));
                    }
                    "edit.mirror_x" | "edit.mirror_y" => {
                        self.engine("edit.mirror", json!({"axis": &command[command.len() - 1..]}));
                    }
                    _ => return false,
                }
                self.redo_drag_preview();
            }
            _ => return false,
        }
        true
    }
}


impl Shell {
    /// Draw a held drag again after a command changed what is held.
    pub(super) fn redo_drag_preview(&mut self) {
        let at = self.drag.zip(self.drag_view.take()).map(|(start, preview)| start + preview.0);
        self.opts.drag_refused = None;
        self.opts.drag_feedback = None;
        if let Some(at) = at {
            // Canvas painting precedes the next pointer frame.
            self.drag_preview(at);
        }
    }
}

#[cfg(test)]
mod rotation_tests {
    use super::*;
    use coppercraft_model::geom::{mm, pt};

    #[test]
    fn rotating_a_held_footprint_keeps_the_current_drag_preview() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.kind == super::super::DocKind::Pcb).unwrap();
        let start = pt(mm(20.0), mm(20.0));
        let end = pt(mm(25.0), mm(25.0));
        let id = shell.session.run("pcb.place.footprint", json!({
            "board": 0, "part": "RES-0603", "at": [start.x, start.y], "designator": "R1",
        })).unwrap()["id"].as_u64().unwrap();
        shell.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id }]})).unwrap();
        shell.drag = Some(start);
        shell.opts.plain_move = true;

        shell.drag_preview(end);
        assert_eq!(shell.drag_view.as_ref().unwrap().1.boards[0].components[0].placement.at, end);
        shell.dispatch("edit.rotate");
        let preview = shell.drag_view.as_ref().unwrap().1.boards[0].components[0].placement.clone();
        assert_eq!(preview.at, end);
        assert_eq!(preview.rotation, 90.0);
        shell.drag_end(end);
        assert_eq!(shell.session.project.boards[0].components[0].placement, preview);
    }

    #[test]
    fn space_turns_a_board_designator_selected_or_held() {
        use super::super::part_item::tests::{board_with_covered_designator, designator};
        let (mut s, board, part) = board_with_covered_designator();
        let (_, id, item) = designator(&s, 0);
        let text = |s: &Shell| match crate::view::part_item(&s.session.project.boards[board], id, item).unwrap().1 {
            coppercraft_model::pcb::Kind::Text(t) => (t.at, t.angle.rem_euclid(360.0)),
            _ => unreachable!(),
        };
        let at = text(&s).0;
        s.session.run("edit.select", json!({"items": [Sel::Part { board, id, item }]})).unwrap();
        s.dispatch("edit.rotate");
        assert_eq!(text(&s).1, 90.0);
        s.dispatch("edit.move.rotate_selection_clockwise");
        assert_eq!(text(&s).1, 0.0);
        s.session.run("edit.select", json!({"items": []})).unwrap();
        let (from, d) = (at + pt(400_000, 400_000), pt(mm(2.0), 0));
        s.drag_begin(from, 50_000);
        s.drag_preview(from + d);
        s.dispatch("edit.rotate");
        assert!(s.drag_view.is_some(), "still held");
        s.drag_end(from + d);
        assert_eq!(text(&s).1, 90.0);
        assert_ne!(text(&s).0, at);
        // Placed by hand: Autoposition shows off, and turning it on puts the text back upright.
        s.session.run("edit.select", json!({"items": [Sel::Part { board, id, item }]})).unwrap();
        assert_eq!(s.prop("autoposition").as_deref(), Some("false"));
        s.engine("pcb.text.set", json!({"autoposition": true}));
        assert_eq!((s.prop("autoposition").as_deref(), text(&s).1), (Some("true"), 0.0));
        s.session.run("edit.select", json!({"items": [part]})).unwrap();
        assert_eq!(s.prop("autoposition"), None);
    }

    #[test]
    fn the_preview_of_a_bottom_side_string_is_the_placed_text() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|doc| doc.kind == super::super::DocKind::Pcb).unwrap();
        s.active_layer = s.layers.iter().position(|l| l.id == pcb::Layer::BottomOverlay).unwrap();
        let at = pt(mm(20.0), mm(20.0));
        s.tool = Tool::Text;
        s.opts.text = "REV A".into();
        s.opts.text_height = "1mm".into();
        s.opts.text_rotation = 90.0;
        let xf = view::Xf { screen: egui::pos2(350.0, 350.0), centre: egui::pos2(at.x as f32 / view::NM_PER_MIL as f32, at.y as f32 / view::NM_PER_MIL as f32), zoom: 10.0 };
        let preview = view::scene(|p| assert!(s.board_tool_draw(p, &xf, at)));
        s.board_tool_click(at, Click::Left);
        let t = s.session.project.boards[0].items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Text(t) => Some(t.clone()),
            _ => None,
        }).expect("the placed string");
        assert!(t.mirror, "bottom-side text is mirrored");
        let color = s.layers[s.active_layer].color;
        let placed = view::scene(|p| view::board_text(p, &xf, &t, color));
        assert_eq!(preview.len(), placed.len() + 2, "the preview is the text and the cross");
        assert_eq!(format!("{:?}", &preview[..placed.len()]), format!("{:?}", &placed[..]), "preview and placed text are the same outline");
    }

    #[test]
    fn the_shown_angle_is_the_placed_angle() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.active = s.docs.iter().position(|doc| doc.kind == super::super::DocKind::Pcb).unwrap();
        s.tool = Tool::Text;
        s.opts.text_rotation = 45.0;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 500.0));
        fn shown(ctx: &egui::Context, s: &mut Shell, screen: egui::Rect) -> Vec<String> {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| assert!(s.board_tool_props(ui)));
            out.textures_delta.clear();
            fn words(shape: &Shape, out: &mut Vec<String>) {
                match shape {
                    Shape::Text(t) => out.push(t.galley.text().to_string()),
                    Shape::Vec(v) => v.iter().for_each(|s| words(s, out)),
                    _ => {}
                }
            }
            let mut found = vec![];
            out.shapes.iter().for_each(|c| words(&c.shape, &mut found));
            found
        }
        assert!(shown(&ctx, &mut s, screen).iter().any(|w| w == "45"), "the panel shows the angle the tool keeps");
        s.board_tool_click(pt(mm(20.0), mm(20.0)), Click::Left);
        let placed = |s: &Shell| s.session.project.boards[0].items.iter().rev().find_map(|i| match &i.kind {
            pcb::Kind::Text(t) => Some(t.angle),
            _ => None,
        }).expect("the placed string");
        assert_eq!(placed(&s), 45.0);
        s.dispatch("edit.rotate");
        assert_eq!(s.opts.text_rotation, 135.0);
        assert!(shown(&ctx, &mut s, screen).iter().any(|w| w == "135"), "Space turns the shown angle too");
        s.board_tool_click(pt(mm(30.0), mm(20.0)), Click::Left);
        assert_eq!(placed(&s), 135.0);
    }

    #[test]
    fn mirroring_a_held_footprint_says_why_and_keeps_the_drag() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.kind == super::super::DocKind::Pcb).unwrap();
        let (start, end) = (pt(mm(20.0), mm(20.0)), pt(mm(25.0), mm(25.0)));
        let id = shell.session.run("pcb.place.footprint", json!({
            "board": 0, "part": "RES-0603", "at": [start.x, start.y], "designator": "R1",
        })).unwrap()["id"].as_u64().unwrap();
        shell.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id }]})).unwrap();
        shell.drag = Some(start);
        shell.opts.plain_move = true;
        shell.drag_preview(end);
        for command in ["edit.mirror_x", "edit.mirror_y"] {
            shell.messages.items.clear();
            shell.dispatch(command);
            assert!(shell.messages.items.iter().any(|m| m.text.contains("R1 is a placed part and cannot be mirrored")), "{command}");
            assert!(shell.drag.is_some(), "{command} dropped the drag");
            assert_eq!(shell.drag_view.as_ref().unwrap().1.boards[0].components[0].placement.at, end);
        }
        shell.drag_end(end);
        assert_eq!(shell.session.project.boards[0].components[0].placement.at, end);
    }
}
