//! Area tools on the board: Line, Rectangle, Fill, Solid Region, board and pour cutouts, keepouts (region, fill
//! and track), the polygon pour settings and the Polygon Pour Manager. Each finished shape is
//! one engine command.

use super::Shell;
use super::prop_rows as rows;
use super::tool_rows;
use super::tools::{Click, Tool, len, xy};
use crate::view::{self, on_board};
use coppercraft_model::geom::Point;
use coppercraft_model::pcb;
use egui::{Color32, Shape, Stroke};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

/// What an area tool makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    /// A plain line, and the outline of a rectangle, on the active layer.
    Line,
    Rectangle,
    /// A rectangle on the active layer, from two corners.
    Fill,
    /// A polygon on the active layer.
    Region,
    /// An area pours on the active copper layer leave empty.
    PourCutout,
    /// A hole through the board.
    BoardCutout,
    /// Keepout polygon, rectangle and line.
    Keepout,
    KeepoutFill,
    KeepoutTrack,
}

impl Area {
    pub fn name(self) -> &'static str {
        match self {
            Area::Line => "Line",
            Area::Rectangle => "Rectangle",
            Area::Fill => "Fill",
            Area::Region => "Solid Region",
            Area::PourCutout => "Polygon Pour Cutout",
            Area::BoardCutout => "Solid Region (Board Cutout)",
            Area::Keepout => "Keepout Region",
            Area::KeepoutFill => "Keepout Fill",
            Area::KeepoutTrack => "Keepout Track",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Area::Rectangle | Area::Fill | Area::KeepoutFill => "Click two opposite corners, or drag from one to the other",
            Area::Line | Area::KeepoutTrack => "Click each point of the line; right click or double click ends it",
            _ => "Click each corner; click the first again, or right click, to close",
        }
    }

    pub(super) fn rect(self) -> bool {
        matches!(self, Area::Rectangle | Area::Fill | Area::KeepoutFill)
    }

    /// A line through its points, which never closes into a shape.
    pub(super) fn open(self) -> bool {
        matches!(self, Area::Line | Area::KeepoutTrack)
    }
}

/// Settings the area tools and the pour tool keep between uses.
pub struct Areas {
    /// Net of a fill or solid region on copper.
    pub net: Option<String>,
    /// Keepouts on every layer, not just the active one.
    pub keepout_all: bool,
    pub keepout_width: String,
    /// Width of a plain line or rectangle.
    pub line_width: String,
    /// Polygon pour settings, empty for the board rule.
    pub clearance: String,
    pub remove_islands: bool,
    /// "relief", "relief45", "direct" or "none".
    pub connect: &'static str,
    pub spoke_width: String,
    pub air_gap: String,
    /// The Polygon Pour Manager is open.
    pub manager: bool,
}

impl Default for Areas {
    fn default() -> Self {
        Self { net: None, keepout_all: true, keepout_width: "0.25mm".into(), line_width: "0.25mm".into(), clearance: String::new(), remove_islands: true, connect: "relief", spoke_width: String::new(), air_gap: String::new(), manager: false }
    }
}

impl Areas {
    /// The `settings` object for pcb.pour.add: only what was set.
    pub fn pour_settings(&self) -> Value {
        let mut s = json!({"remove_islands": self.remove_islands, "connect": self.connect});
        for (k, v) in [("clearance", &self.clearance), ("spoke_width", &self.spoke_width), ("air_gap", &self.air_gap)] {
            if !v.trim().is_empty() {
                s[k] = json!(v.trim());
            }
        }
        s
    }
}

/// The engine's name for a board layer. It numbers copper from the top, so an internal plane goes by
/// its place in `copper`, the board's copper layers ([`Shell::layer_arg`] has them).
pub fn layer_arg(l: pcb::Layer, copper: &[pcb::Layer]) -> Value {
    match l {
        pcb::Layer::Copper(n) => json!(n),
        pcb::Layer::Plane(n) => json!(coppercraft_model::copper::position(copper, l).unwrap_or(n.into())),
        pcb::Layer::TopOverlay => json!("top_silk"),
        pcb::Layer::BottomOverlay => json!("bottom_silk"),
        pcb::Layer::TopPaste => json!("top_paste"),
        pcb::Layer::BottomPaste => json!("bottom_paste"),
        pcb::Layer::TopSolder => json!("top_solder"),
        pcb::Layer::BottomSolder => json!("bottom_solder"),
        pcb::Layer::Mechanical(n) => json!(format!("mechanical{n}")),
        pcb::Layer::KeepOut => json!("all"),
        pcb::Layer::DrillGuide => json!("drill_guide"),
        pcb::Layer::DrillDrawing => json!("drill_drawing"),
        pcb::Layer::MultiLayer => json!("multilayer"),
    }
}

const CONNECT: [(&str, &str); 4] = [("relief", "Relief"), ("relief45", "Relief, 45 degrees"), ("direct", "Direct"), ("none", "No Connect")];

/// A Net row of `nets`, with `none` for no choice and the eyedropper that picks one from the canvas.
pub(super) fn net_row(ui: &mut egui::Ui, salt: &str, tip: &str, none: &str, net: &mut Option<String>, nets: &[String]) {
    let mut picked = None;
    rows::row(ui, "Net", tip, |ui| {
        let shown = net.as_deref().unwrap_or(none);
        let choices = std::iter::once((none, net.is_none(), None)).chain(nets.iter().map(|n| (n.as_str(), net.as_deref() == Some(n.as_str()), Some(n.clone()))));
        if let Some(choice) = super::props::choose(ui, ui.available_width() - 30.0, shown, choices) {
            picked = Some(choice);
        }
        if let Some(name) = super::net_pick::button(ui, salt) {
            picked = Some(Some(name));
        }
    });
    if let Some(choice) = picked {
        *net = choice;
    }
}

impl Shell {
    /// The engine's name for layer `l` of the active board.
    pub(super) fn layer_arg(&self, l: pcb::Layer) -> Value {
        layer_arg(l, &self.be_board().map(coppercraft_model::copper::layers).unwrap_or_default())
    }

    /// Start an area tool or the pour manager from a menu or key. False for any other command.
    pub(super) fn area_tool(&mut self, command: &str) -> bool {
        if self.board_index().is_none() {
            return false;
        }
        let kind = match command {
            "pcb.place.line" => Area::Line,
            "pcb.place.rectangle" => Area::Rectangle,
            "pcb.place.fill" => Area::Fill,
            "pcb.place.solid_region" => Area::Region,
            "pcb.place.solid_region_board_cutout" => Area::BoardCutout,
            "pcb.place.polygon_pour_cutout" => Area::PourCutout,
            "pcb.place.keepout.region" => Area::Keepout,
            "pcb.place.keepout.fill" => Area::KeepoutFill,
            "pcb.place.keepout.track" => Area::KeepoutTrack,
            "pcb.tools.polygon_pours.polygon_manager" => {
                self.areas.manager = true;
                return true;
            }
            _ => return false,
        };
        self.show_panel("view.panel.properties");
        self.tool = Tool::Area { kind, points: vec![] };
        true
    }

    /// The layer an area goes on, as the engine names it.
    fn area_layer(&self, kind: Area) -> Value {
        let active = self.layers.get(self.active_layer).map_or(pcb::Layer::Copper(0), |l| l.id);
        match kind {
            Area::Keepout | Area::KeepoutFill | Area::KeepoutTrack if self.areas.keepout_all || !active.is_copper() => json!("all"),
            Area::PourCutout if !active.is_copper() => json!(0),
            _ => self.layer_arg(active),
        }
    }

    /// A click with an area tool. False when the tool is not one.
    pub(super) fn area_tool_click(&mut self, at: Point, click: Click) -> bool {
        let Tool::Area { kind, mut points } = self.tool.clone() else { return false };
        let Some(board) = self.board_index() else { return false };
        let layer = self.area_layer(kind);
        if kind.rect() {
            match (click, points.first()) {
                (Click::Left, None) => self.tool = Tool::Area { kind, points: vec![at] },
                (Click::Left, Some(&a)) => {
                    let (lo, hi) = ([a.x.min(at.x), a.y.min(at.y)], [a.x.max(at.x), a.y.max(at.y)]);
                    if kind == Area::Rectangle {
                        self.engine_start("pcb.place.rectangle", json!({"board": board, "a": lo, "b": hi, "layer": layer, "width": self.areas.line_width}));
                    } else if kind == Area::Fill {
                        let net = self.areas.net.clone().filter(|_| self.layers.get(self.active_layer).is_some_and(|l| l.id.is_copper()));
                        self.engine_start("pcb.place.fill", json!({"board": board, "a": lo, "b": hi, "layer": layer, "net": net}));
                    } else {
                        self.engine_start("pcb.place.keepout", json!({"board": board, "a": lo, "b": hi, "layer": layer}));
                    }
                    self.tool = Tool::Area { kind, points: vec![] };
                }
                _ => self.tool = Tool::Select,
            }
            return true;
        }
        // Polygons close on the first corner, a double click or a right click; a line ends on
        // a right click or double click.
        let close = click != Click::Left || (!kind.open() && points.len() >= 3 && points[0] == at);
        if !close {
            if points.last() != Some(&at) {
                points.push(at);
            }
            self.tool = Tool::Area { kind, points };
            return true;
        }
        if points.is_empty() {
            self.tool = Tool::Select;
            return true;
        }
        self.area_finish();
        true
    }

    /// Finish the area in progress (Esc or a closing click). Too few points does nothing.
    pub(super) fn area_finish(&mut self) {
        let Tool::Area { kind, points } = self.tool.clone() else { return };
        let board = self.board_index().unwrap_or(0);
        let layer = self.area_layer(kind);
        self.tool = Tool::Area { kind, points: vec![] };
        let p = xy(&points);
        match kind {
            Area::Line if points.len() >= 2 => {
                self.engine_start("pcb.place.drawing_line", json!({"board": board, "points": p, "width": self.areas.line_width, "layer": layer}));
            }
            Area::KeepoutTrack if points.len() >= 2 => {
                self.engine_start("pcb.place.keepout_track", json!({"board": board, "points": p, "width": self.areas.keepout_width, "layer": layer}));
            }
            _ if points.len() < 3 || kind.rect() || kind.open() => {}
            Area::Region => {
                let net = self.areas.net.clone().filter(|_| self.layers.get(self.active_layer).is_some_and(|l| l.id.is_copper()));
                self.engine_start("pcb.place.region", json!({"board": board, "points": p, "layer": layer, "net": net}));
            }
            Area::PourCutout => {
                self.engine_start("pcb.place.region", json!({"board": board, "points": p, "layer": layer, "kind": "pour_cutout"}));
            }
            Area::BoardCutout => {
                self.engine_start("pcb.place.region", json!({"board": board, "points": p, "kind": "board_cutout"}));
            }
            Area::Keepout => {
                self.engine_start("pcb.place.region", json!({"board": board, "points": p, "layer": layer, "kind": "keepout"}));
            }
            _ => {}
        }
    }

    /// The preview at the snapped cursor. False when the tool is not an area tool.
    pub(super) fn area_tool_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let Tool::Area { kind, points } = &self.tool else { return false };
        let c = xf.p(at);
        let keep = matches!(kind, Area::Keepout | Area::KeepoutFill | Area::KeepoutTrack);
        let col = match kind {
            _ if keep => on_board(Color32::from_rgb(0xFF, 0x40, 0xC0)),
            Area::BoardCutout => on_board(Color32::from_rgb(0xFF, 0xD0, 0x40)),
            Area::PourCutout => on_board(Color32::from_gray(0xE0)),
            _ => self.layers.get(self.active_layer).map_or(Color32::WHITE, |l| l.color),
        };
        let st = Stroke::new(1.5, col);
        let line = |width: &str| Stroke::new(len(width).map_or(1.5, |w| xf.len(w).max(1.5)), col.gamma_multiply(0.7));
        if kind.rect() {
            if let Some(&a) = points.first() {
                let r = egui::Rect::from_two_pos(xf.p(a), c);
                if *kind == Area::Rectangle {
                    p.rect_stroke(r, 0.0, line(&self.areas.line_width), egui::StrokeKind::Middle);
                } else {
                    p.rect_filled(r, 0.0, col.gamma_multiply(0.35));
                    p.rect_stroke(r, 0.0, st, egui::StrokeKind::Middle);
                }
            }
        } else {
            let mut pts: Vec<egui::Pos2> = points.iter().map(|q| xf.p(*q)).collect();
            pts.push(c);
            if kind.open() {
                p.add(Shape::line(pts, line(if keep { &self.areas.keepout_width } else { &self.areas.line_width })));
            } else {
                if pts.len() >= 3 {
                    p.add(Shape::convex_polygon(pts.clone(), col.gamma_multiply(0.2), Stroke::NONE));
                    p.extend(Shape::dashed_line(&[c, pts[0]], Stroke::new(1.0, col), 6.0, 4.0));
                }
                p.add(Shape::line(pts, st));
            }
            if let Some(first) = points.first().filter(|f| **f == at && points.len() >= 3 && !kind.open()) {
                p.circle_stroke(xf.p(*first), 7.0, Stroke::new(1.5, on_board(Color32::WHITE)));
            }
        }
        p.line_segment([c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)], Stroke::new(1.0, col));
        p.line_segment([c - egui::vec2(0.0, 6.0), c + egui::vec2(0.0, 6.0)], Stroke::new(1.0, col));
        true
    }

    /// Properties for an area tool. False when the tool is not one.
    pub(super) fn area_tool_props(&mut self, ui: &mut egui::Ui) -> bool {
        let Tool::Area { kind, .. } = self.tool else { return false };
        let nets: Vec<String> = self.board_index().and_then(|b| self.session.project.boards.get(b)).map(|b| b.nets.iter().map(|n| n.name.clone()).collect()).unwrap_or_default();
        let active_copper = self.layers.get(self.active_layer).is_some_and(|l| l.id.is_copper());
        let mm = self.units_mm;
        let mut net = self.areas.net.clone();
        let mut keepout_all = self.areas.keepout_all;
        let mut width = if kind == Area::KeepoutTrack { self.areas.keepout_width.clone() } else { self.areas.line_width.clone() };
        tool_rows::panel(ui, kind.name(), kind.hint(), |ui| {
            rows::section(ui, |ui| {
                match kind {
                    Area::BoardCutout => {
                        rows::say(ui, "Layer", "A board cutout cuts through every layer of the board", "Every layer", Tokens::get().text);
                    }
                    Area::Keepout | Area::KeepoutFill | Area::KeepoutTrack => {
                        let all = rows::row(ui, "Layers", "Keep every layer clear, or only the active layer", |ui| {
                            rows::segmented(ui, ui.available_width(), keepout_all, &[(true, "All", "Keep every layer clear"), (false, "This layer", "Keep only the active layer clear")])
                        });
                        if let Some(all) = all {
                            keepout_all = all;
                        }
                        if !keepout_all {
                            self.tool_layer(ui, "The layer the keepout goes on", |_| true);
                        }
                    }
                    _ => {
                        let copper = kind == Area::PourCutout || (matches!(kind, Area::Fill | Area::Region) && active_copper);
                        let tip = if copper { "The copper layer the shape goes on" } else { "The layer the shape goes on" };
                        self.tool_layer(ui, tip, |l| !copper || l.is_copper());
                    }
                }
                let has_net = matches!(kind, Area::Fill | Area::Region) && active_copper;
                let has_width = matches!(kind, Area::Line | Area::Rectangle | Area::KeepoutTrack);
                if has_net {
                    net_row(ui, "area_net", "The net it is on", "No Net", &mut net, &nets);
                }
                if has_width {
                    let tip = match kind {
                        Area::KeepoutTrack => "Width of the keepout line",
                        Area::Rectangle => "Width of the rectangle outline",
                        _ => "Width of the line",
                    };
                    tool_rows::length(ui, "Width", tip, &mut width, "", mm);
                }
            });
        });
        self.areas.net = net;
        self.areas.keepout_all = keepout_all;
        if kind == Area::KeepoutTrack {
            self.areas.keepout_width = width;
        } else {
            self.areas.line_width = width;
        }
        true
    }

    /// The pour tool's extra settings, below its net and layer.
    pub(super) fn pour_props(&mut self, ui: &mut egui::Ui) {
        let mm = self.units_mm;
        let mut clearance = self.areas.clearance.clone();
        let mut connect = self.areas.connect;
        let mut spoke_width = self.areas.spoke_width.clone();
        let mut air_gap = self.areas.air_gap.clone();
        let mut remove_islands = self.areas.remove_islands;
        rows::section(ui, |ui| {
            tool_rows::length(ui, "Clearance", "How far the pour stays from other copper", &mut clearance, "Board rule", mm);
            rows::row(ui, "Pad joins", "How pads on the net join the pour", |ui| {
                let now = CONNECT.iter().find(|c| c.0 == connect).map_or("", |c| c.1);
                rows::dropdown(ui, ui.available_width(), now, |ui| {
                    for (k, label) in CONNECT {
                        if ui.selectable_label(connect == k, label).clicked() {
                            connect = k;
                        }
                    }
                });
            });
            if connect.starts_with("relief") {
                tool_rows::length(ui, "Spokes", "Width of the spokes that join pads to the pour", &mut spoke_width, "Board rule", mm);
                tool_rows::length(ui, "Air gap", "Gap between a pad and the pour around it", &mut air_gap, "Board rule", mm);
            }
            if let Some(on) = rows::toggle(ui, "Remove islands", "Takes away copper that joins nothing", remove_islands) {
                remove_islands = on;
            }
        });
        self.areas.clearance = clearance;
        self.areas.connect = connect;
        self.areas.spoke_width = spoke_width;
        self.areas.air_gap = air_gap;
        self.areas.remove_islands = remove_islands;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An imported board counts its internal planes apart from its other copper, and the engine
    /// numbers copper layers from the top, so what is drawn on a plane goes to its place in the stack.
    #[test]
    fn drawing_on_an_internal_plane_goes_to_its_place_in_the_stack() {
        use coppercraft_model::pcb::{Layer, LayerStack, StackKind, StackLayer};
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Pcb).unwrap();
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let copper = [Layer::Copper(0), Layer::Plane(0), Layer::Plane(1), Layer::Copper(3)];
        s.session.project.boards[0].stack = LayerStack { layers: copper.map(|l| sl(l, if matches!(l, Layer::Plane(_)) { StackKind::Plane } else { StackKind::Signal })).into() };
        assert_eq!(copper.map(|l| s.layer_arg(l)), [json!(0), json!(1), json!(2), json!(3)]);
        assert_eq!(s.layer_arg(Layer::TopOverlay), json!("top_silk"));

        s.active_layer = s.layers.iter().position(|l| l.id == Layer::Copper(0)).unwrap();
        s.layers[s.active_layer].id = Layer::Plane(1);
        let corner = |x: i64, y: i64| Point { x: x * 1_000_000, y: y * 1_000_000 };
        s.tool = Tool::Area { kind: Area::Fill, points: vec![corner(5, 5)] };
        assert!(s.area_tool_click(corner(10, 10), Click::Left));
        s.tool = Tool::Pour { points: vec![corner(20, 5), corner(30, 5), corner(30, 15)] };
        s.board_finish();
        let on: Vec<Layer> = s.session.project.boards[0].items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Fill { layer, .. } => Some(*layer),
            pcb::Kind::Pour(p) => Some(p.layer),
            _ => None,
        }).collect();
        // They are on the layer whose tab they were drawn under (#839).
        assert_eq!(on, [Layer::Plane(1); 2], "{:?}", s.messages.last());
    }

    fn on_layer(l: pcb::Layer) -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.home.active = false;
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Pcb).unwrap();
        s.active_layer = s.layers.iter().position(|x| x.id == l).unwrap();
        s
    }

    fn at(x: i64, y: i64) -> Point {
        Point { x: x * 1_000_000, y: y * 1_000_000 }
    }

    /// Each drawing tool puts what it draws on the current layer, on no net, in one undo step (#1143).
    #[test]
    fn every_drawing_tool_draws_on_the_current_layer() {
        use coppercraft_model::pcb::Layer;
        let tools = [
            ("pcb.place.line", 3),
            ("pcb.place.rectangle", 2),
            ("pcb.place.arc", 3),
            ("pcb.place.arc.arc_edge", 2),
            ("pcb.place.arc.arc_any_angle", 3),
            ("pcb.place.arc.full_circle", 2),
            ("pcb.place.fill", 2),
            ("pcb.place.solid_region", 3),
            ("pcb.place.string", 1),
            ("pcb.place.text_frame", 2),
        ];
        for l in [Layer::Mechanical(1), Layer::TopOverlay, Layer::BottomOverlay, Layer::TopPaste, Layer::BottomSolder, Layer::Copper(0), Layer::Copper(1)] {
            for (tool, clicks) in tools {
                let mut s = on_layer(l);
                s.dispatch(tool);
                for p in [at(20, 20), at(40, 35), at(40, 50)].into_iter().take(clicks) {
                    s.any_click(p, Click::Left, 1_000);
                }
                if matches!(tool, "pcb.place.line" | "pcb.place.solid_region") {
                    s.any_click(at(40, 50), Click::Right, 1_000);
                }
                let items = &s.session.project.boards[0].items;
                assert!(!items.is_empty(), "{tool} on {l:?} drew nothing: {:?}", s.messages.last());
                for i in items {
                    let on = match &i.kind {
                        pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } | pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => *layer,
                        pcb::Kind::Text(t) => t.layer,
                        k => panic!("{tool}: {k:?}"),
                    };
                    assert_eq!((on, i.net), (l, None), "{tool}");
                }
                assert_eq!(s.layers[s.active_layer].id, l, "{tool}: the current layer stays");
                s.dispatch("edit.undo");
                assert!(s.session.project.boards[0].items.is_empty(), "{tool} on {l:?}: one undo");
            }
        }
    }

    /// P,L, P,E and P,R on a board.
    #[test]
    fn the_chords_pick_up_the_line_and_rectangle_tools() {
        for (keys, area) in [(["P", "L"], Area::Line), (["P", "E"], Area::Rectangle), (["P", "R"], Area::Rectangle)] {
            let mut s = on_layer(pcb::Layer::Mechanical(1));
            let command = keys.iter().filter_map(|k| s.press_text(k)).last().expect("a command");
            s.dispatch(&command);
            assert_eq!(s.tool, Tool::Area { kind: area, points: vec![] });
        }
    }

    /// The routing tool never moves to Top copper by itself: it names a layer to pick.
    #[test]
    fn routing_from_a_mechanical_layer_is_refused_and_names_a_layer() {
        let mut s = on_layer(pcb::Layer::Mechanical(1));
        s.dispatch("pcb.route.interactive");
        s.any_click(at(20, 20), Click::Left, 1_000);
        assert!(s.live.is_none());
        let said = s.messages.last().unwrap().clone();
        assert!(said.contains("Mechanical 1") && said.contains("Top Layer"), "{said}");
        assert_eq!(s.notice, "Pick Top Layer to route: Mechanical 1 is not copper", "the status bar says it");
        assert!(matches!(&s.tool, Tool::Route { points, .. } if points.is_empty()), "the tool stays in hand");
        s.active_layer = s.layers.iter().position(|l| l.id == pcb::Layer::Copper(1)).unwrap();
        s.any_click(at(20, 20), Click::Left, 1_000);
        assert!(s.live.is_some() && matches!(s.tool, Tool::Route { layer: 1, .. }));
        assert_eq!(s.notice, "");
    }

    /// "Pick Top Layer to route" goes when another layer is picked or the tool is put down.
    #[test]
    fn the_line_about_a_layer_that_cannot_be_routed_on_does_not_stay() {
        let draw = |s: &mut Shell| {
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(Default::default(), |ui| s.status_bar(ui));
            out.textures_delta.clear();
            s.notice.clone()
        };
        let refused = || {
            let mut s = on_layer(pcb::Layer::Mechanical(1));
            s.dispatch("pcb.route.interactive");
            s.any_click(at(20, 20), Click::Left, 1_000);
            s
        };
        let mut s = refused();
        assert!(draw(&mut s).starts_with("Pick Top Layer"), "it stays until something changes");
        s.active_layer = s.layers.iter().position(|l| l.id == pcb::Layer::Copper(1)).unwrap();
        assert_eq!(draw(&mut s), "");
        let mut s = refused();
        s.tool = Tool::Select;
        assert_eq!(draw(&mut s), "");
        s.notice = "Sent R1 to Parts".into();
        assert_eq!(draw(&mut s), "Sent R1 to Parts", "other lines stay");
    }
}
