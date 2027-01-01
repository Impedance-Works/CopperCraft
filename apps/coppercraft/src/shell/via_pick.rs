//! Place > Via where the via touches copper of two or more nets: a small list at the cursor asks
//! which net it joins, as in Altium (the nets with their colours, then No Net). Up and Down move,
//! Enter or a click places, Esc drops this via and keeps the tool.

use super::Shell;
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::{copper, pcb};
use egui::Color32;
use serde_json::{Value, json};

/// The rule's via size for a board and net, and the state of the design it was read from.
pub type RuleSize = ((usize, Option<String>, u64, u64), (Coord, Coord));

/// A via waiting for its net.
pub struct ViaPick {
    board: usize,
    at: Point,
    /// The candidate nets; the row after the last is No Net.
    nets: Vec<String>,
    sel: usize,
}

/// A colour per net, the same every time for the same net.
pub fn net_colour(name: &str) -> Color32 {
    let h = name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    egui::ecolor::Hsva::new((h % 360) as f32 / 360.0, 0.7, 0.95, 1.0).into()
}

/// This frame's keys for a small list at the cursor, taken from the canvas: Up, Down, Enter, Esc.
pub(super) fn list_keys(ctx: &egui::Context) -> Vec<&'static str> {
    let own = [(egui::Key::ArrowUp, "Up"), (egui::Key::ArrowDown, "Down"), (egui::Key::Enter, "Enter"), (egui::Key::Escape, "Esc")];
    own.iter().filter(|(k, _)| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, *k))).map(|(_, name)| *name).collect()
}

/// The frame of a small list beside `at` on the canvas.
pub(super) fn list_popup(ctx: &egui::Context, id: &str, at: egui::Pos2, min_width: f32, rows: impl FnOnce(&mut egui::Ui)) {
    egui::Area::new(egui::Id::unique(id)).fixed_pos(at + egui::vec2(14.0, 10.0)).constrain(true).order(egui::Order::Foreground).fade_in(false).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_min_width(min_width);
            rows(ui);
        });
    });
}

/// Whether vias `a` and `b` share a copper layer of `board`.
fn share_layers(board: &pcb::Board, a: &pcb::Via, b: &pcb::Via) -> bool {
    let layers = copper::layers(board);
    let span = |v: &pcb::Via| match (copper::position(&layers, v.from), copper::position(&layers, v.to)) {
        (Some(p), Some(q)) => (p.min(q), p.max(q)),
        _ => (0, layers.len() - 1),
    };
    let ((a0, a1), (b0, b1)) = (span(a), span(b));
    a0 <= b1 && b0 <= a1
}

impl Shell {
    /// The preferred via of the RoutingVias rule for `net` (the whole board's with none, 0.6/0.3 mm
    /// without one), read the same way interactive routing and the pair tool do.
    pub(super) fn via_rule_size(&self, board: usize, net: Option<&str>) -> (Coord, Coord) {
        // Asked for every frame while the tool is on, so kept until the design changes.
        let key = (board, net.map(str::to_string), self.session.edits, self.session.project_generation());
        if let Some((k, size)) = &*self.opts.via_rule.borrow() && *k == key {
            return *size;
        }
        let spec = self.session.project.boards.get(board).map(|b| coppercraft_route::preferred_via_for(b, net.and_then(|n| b.net(n))));
        let size = spec.map_or((600_000, 300_000), |v| (v.diameter, v.hole));
        *self.opts.via_rule.borrow_mut() = Some((key, size));
        size
    }

    /// The net under the pointer as the canvas last found it. Cheap enough for every frame, where
    /// `via_net_at` goes through the whole board.
    pub(super) fn via_hover_net(&self) -> Option<String> {
        self.hover_net.clone().filter(|n| n != "No Net")
    }

    /// The net the Via tool uses at `at`: the one net copper right there, else the pointer's net.
    pub(super) fn via_net_at(&self, board: usize, at: Point) -> Option<String> {
        let b = self.session.project.boards.get(board)?;
        match &coppercraft_engine::commands::via_net::touching_nets(b, at, 0)[..] {
            [one] => b.net_name(*one).map(str::to_string),
            [] => self.via_hover_net(),
            _ => None,
        }
    }

    /// The Via tool's size for `net`: a size picked by hand wins, else the rule's preferred size.
    pub(super) fn via_size(&self, board: usize, net: Option<&str>) -> (Coord, Coord) {
        let rule = self.via_rule_size(board, net);
        let pick = |text: &str, fallback: Coord| {
            let t = text.trim();
            if t.is_empty() { None } else { Some(super::tools::len(t).unwrap_or(fallback)) }
        };
        let (d, h) = (pick(&self.opts.via_diameter, rule.0), pick(&self.opts.via_hole, rule.1));
        if d.is_none() && h.is_none() && let Some(v) = self.opts.route_via {
            return v;
        }
        (d.unwrap_or(rule.0), h.unwrap_or(rule.1))
    }

    /// The Via tool's size as command values: text the user typed goes as typed (a mistyped one is
    /// refused), and a blank field takes the rule's value for `net`.
    pub(super) fn via_size_params(&self, board: usize, net: Option<&str>) -> (Value, Value) {
        let rule = self.via_rule_size(board, net);
        let field = |text: &str, fallback: Coord| {
            let t = text.trim();
            if t.is_empty() { json!(fallback) } else { json!(t) }
        };
        if self.opts.via_diameter.trim().is_empty() && self.opts.via_hole.trim().is_empty() && let Some((d, h)) = self.opts.route_via {
            return (json!(d), json!(h));
        }
        (field(&self.opts.via_diameter, rule.0), field(&self.opts.via_hole, rule.1))
    }

    /// The active board changed: another board follows its own rule, not a size picked on the old one.
    pub(super) fn via_sync_board(&mut self, board: usize) {
        if self.opts.via_board != Some(board) {
            if self.opts.via_board.is_some() {
                self.via_forget_picked();
            }
            self.opts.via_board = Some(board);
        }
    }

    /// Forget a hand-picked via size, so the tool follows the rule again.
    pub(super) fn via_forget_picked(&mut self) {
        self.opts.route_via = None;
        self.opts.via_diameter.clear();
        self.opts.via_hole.clear();
        self.opts.via_size_pick = None;
        self.opts.via_board = None;
    }

    /// A Via Properties field changed: keep the routing via choice in step with it.
    pub(super) fn via_fields_changed(&mut self) {
        let (d, h) = (super::tools::len(&self.opts.via_diameter), super::tools::len(&self.opts.via_hole));
        self.opts.route_via = match (d, h) {
            (Some(d), Some(h)) if d > 0 && h > 0 && h < d => Some((d, h)),
            _ => None,
        };
    }

    /// A Place > Via click at `at`: one net or none under it places at once, more asks.
    pub(super) fn via_place(&mut self, board: usize, at: Point) {
        if self.align.via.is_some() {
            return;
        }
        self.via_sync_board(board);
        let net = self.via_net_at(board, at);
        let d = self.via_size(board, net.as_deref()).0;
        let Some(b) = self.session.project.boards.get(board) else { return };
        let bottom = pcb::Layer::Copper(b.stack.copper_count().max(2) as u8 - 1);
        let new = pcb::Via { at, diameter: 0, hole: 0, from: pcb::Layer::Copper(0), to: bottom, mask: Default::default() };
        let same = |k: &pcb::Kind| matches!(k, pcb::Kind::Via(v) if v.at == at && share_layers(b, v, &new));
        let clash = b.items.iter().any(|i| same(&i.kind))
            || b.components.iter().any(|c| c.footprint.items.iter().any(|i| same(&view::placed_kind(c, &i.kind, b.flip(), false))));
        if clash {
            self.messages.push("There is already a via there, so no via was placed; click somewhere else to place another.".into());
            return;
        }
        let nets: Vec<String> = coppercraft_engine::commands::via_net::touching_nets(b, at, d).into_iter().filter_map(|n| b.net_name(n).map(str::to_string)).collect();
        match &nets[..] {
            [] | [_] => self.via_put(board, at, nets.first().map_or("", |n| n.as_str()).to_string()),
            _ => self.align.via = Some(ViaPick { board, at, nets, sel: 0 }),
        }
    }

    fn via_put(&mut self, board: usize, at: Point, net: String) {
        self.via_sync_board(board);
        let rule_net = (!net.is_empty()).then_some(net.as_str());
        let (diameter, hole) = self.via_size_params(board, rule_net);
        let p = json!({"board": board, "at": [at.x, at.y], "diameter": diameter, "hole": hole, "net": net});
        self.engine_start("pcb.place.via", p);
    }

    /// The rows the list shows: the nets, then No Net.
    pub(super) fn via_pick_rows(&self) -> Option<(Vec<String>, usize)> {
        self.align.via.as_ref().map(|v| (v.nets.iter().cloned().chain(["No Net".to_string()]).collect(), v.sel))
    }

    /// Choose row `i` (the last is No Net), or None to drop the via.
    fn via_pick_done(&mut self, i: Option<usize>) {
        let Some(v) = self.align.via.take() else { return };
        if let Some(i) = i {
            self.via_put(v.board, v.at, v.nets.get(i).cloned().unwrap_or_default());
        }
    }

    /// One key while the list is open ("Up", "Down", "Enter", "Esc"); true when the list took it.
    pub(super) fn via_pick_key(&mut self, key: &str) -> bool {
        let Some(v) = self.align.via.as_mut() else { return false };
        let n = v.nets.len() + 1;
        match key {
            "Up" | "ArrowUp" => v.sel = (v.sel + n - 1) % n,
            "Down" | "ArrowDown" => v.sel = (v.sel + 1) % n,
            "Enter" => {
                let i = v.sel;
                self.via_pick_done(Some(i));
            }
            "Esc" | "Escape" => self.via_pick_done(None),
            _ => {}
        }
        true
    }

    /// While the list is open it has the keyboard: true when it took this frame's keys.
    pub(super) fn via_pick_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.align.via.is_none() {
            return false;
        }
        for name in list_keys(ctx) {
            self.via_pick_key(name);
        }
        true
    }

    /// Draw the list beside the via, with the via's outline on the board.
    pub(super) fn via_pick_popup(&mut self, ctx: &egui::Context, p: &egui::Painter, xf: &crate::view::Xf) {
        let (Some(v), Some((rows, sel))) = (self.align.via.as_ref(), self.via_pick_rows()) else { return };
        let c = xf.p(v.at);
        let net = self.via_net_at(v.board, v.at);
        let d = self.via_size(v.board, net.as_deref()).0;
        p.circle_stroke(c, xf.len(d / 2).max(3.0), egui::Stroke::new(1.5, crate::view::on_board(Color32::WHITE)));
        let mut chosen = None;
        list_popup(ctx, "via_pick", c, 140.0, |ui| {
            ui.weak("Choose the via's net");
            for (i, name) in rows.iter().enumerate() {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    if i + 1 < rows.len() {
                        ui.painter().rect_filled(r, 2.0, net_colour(name));
                    } else {
                        ui.painter().rect_stroke(r, 2.0, egui::Stroke::new(1.0, Color32::GRAY), egui::StrokeKind::Inside);
                    }
                    if ui.selectable_label(i == sel, name).clicked() {
                        chosen = Some(i);
                    }
                });
            }
        });
        if let Some(i) = chosen {
            self.via_pick_done(Some(i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Shell;
    use coppercraft_model::{geom::{Point, pt}, pcb};
    use serde_json::json;

    fn vias(s: &Shell) -> Vec<Option<String>> {
        let b = &s.session.project.boards[0];
        b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Via(_))).map(|i| i.net.and_then(|n| b.net_name(n)).map(str::to_string)).collect()
    }

    fn last_via(s: &Shell, board: usize) -> (i64, i64) {
        let b = &s.session.project.boards[board];
        let pcb::Kind::Via(v) = &b.items.iter().rev().find(|i| matches!(i.kind, pcb::Kind::Via(_))).expect("a via is placed").kind else { unreachable!() };
        (v.diameter, v.hole)
    }

    fn board_shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Pcb).expect("the new project has a board");
        s
    }

    fn use_snap(grids: bool, objects: bool) {
        let p = super::super::board_props::Snap { grids, axes: false, objects, distance: 203_200, axis_range: 508_000, kinds: super::super::board_props::ALL_KINDS };
        super::super::board_props::SNAP_ONLY.set(Some(p));
    }

    fn vias_at(s: &Shell) -> Vec<(Point, Option<String>)> {
        let b = &s.session.project.boards[0];
        b.items.iter().filter_map(|i| if let pcb::Kind::Via(v) = &i.kind {
            Some((v.at, i.net.and_then(|n| b.net_name(n)).map(str::to_string)))
        } else {
            None
        }).collect()
    }

    fn click_via(s: &mut Shell, raw: Point) {
        s.tool = super::super::tools::Tool::Via;
        s.tool_click(raw, super::super::tools::Click::Left, 1_000);
    }

    #[test]
    fn a_via_between_two_nets_asks_which() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Pcb).expect("the new project has a board");
        // Two tracks 0.4mm apart, below the board where nothing else is.
        let y = -50_000_000;
        let at = |x: i64, dy: i64| Point { x: x * 1_000_000, y: y + dy };
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, y], ["10mm", y]], "width": "0.25mm", "net": "VX1"})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, y + 400_000], ["10mm", y + 400_000]], "width": "0.25mm", "net": "VX2"})).unwrap();
        let before = vias(&s).len();
        let new = |s: &Shell| vias(s)[before..].to_vec();
        // Two nets: nothing is placed until a row is chosen. Down moves to VX2, Enter places.
        s.via_place(0, at(5, 200_000));
        assert_eq!(s.via_pick_rows().unwrap().0, ["VX1", "VX2", "No Net"]);
        assert!(new(&s).is_empty());
        s.via_pick_key("Down");
        assert!(s.via_pick_key("Enter"));
        assert_eq!(new(&s), [Some("VX2".to_string())]);
        // Esc drops the via; Up from the first row wraps to No Net.
        s.via_place(0, at(2, 200_000));
        s.via_pick_key("Esc");
        assert!(s.via_pick_rows().is_none());
        assert_eq!(new(&s).len(), 1);
        s.via_place(0, at(2, 200_000));
        s.via_pick_key("Up");
        s.via_pick_key("Enter");
        assert_eq!(new(&s)[1], None);
        // One net: placed on it without asking.
        s.via_place(0, at(8, -300_000));
        assert!(s.via_pick_rows().is_none());
        assert_eq!(new(&s)[2], Some("VX1".to_string()));
        assert!(!s.via_pick_key("Down"));
    }

    #[test]
    fn a_track_only_near_a_pour_does_not_open_the_chooser() {
        let mut s = board_shell();
        let (x, y) = (5_000_000, -50_000_000);
        let at = Point { x, y };
        let track_y = y + 500_000;
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": ["-60mm", "-60mm"], "b": ["60mm", "60mm"]})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, track_y], ["10mm", track_y]], "width": "0.25mm", "net": "VX2"})).unwrap();
        s.session.run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "GND", "points": [[0, y - 5_000_000], ["10mm", y - 5_000_000], ["10mm", y + 5_000_000], [0, y + 5_000_000]], "settings": {"remove_islands": false}})).unwrap();
        s.session.run("pcb.class.set", json!({"board": 0, "name": "Power", "nets": ["VX2"]})).unwrap();
        s.session.run("rules.set", json!({"board": 0, "name": "PowerVia", "kind": "RoutingVias", "scope1": "InNetClass('Power')", "values": {"MINWIDTH": "0.9mm", "WIDTH": "1.0mm", "MINHOLEWIDTH": "0.5mm", "HOLEWIDTH": "0.5mm"}})).unwrap();
        // The pointer hovers the track's net within the pick distance, but the via lands on the pour.
        s.hover_net = Some("VX2".into());
        s.via_place(0, at);
        assert!(s.via_pick_rows().is_none(), "one net is under the via's pad, so it places at once");
        assert_eq!(vias_at(&s).last(), Some(&(at, Some("GND".into()))));
    }

    #[test]
    fn a_via_just_off_a_track_takes_its_net_classes_size_and_net() {
        let mut s = board_shell();
        let y = -20_000_000;
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", y], ["10mm", y]], "width": "0.25mm", "net": "SIG"})).unwrap();
        s.session.run("rules.set", json!({"board": 0, "name": "RoutingVias", "values": {"WIDTH": "0.4mm", "MINWIDTH": "0.4mm", "HOLEWIDTH": "0.2mm", "MINHOLEWIDTH": "0.2mm"}})).unwrap();
        s.session.run("pcb.class.set", json!({"board": 0, "name": "Power", "nets": ["SIG"]})).unwrap();
        s.session.run("rules.set", json!({"board": 0, "name": "PowerVia", "kind": "RoutingVias", "scope1": "InNetClass('Power')", "values": {"MINWIDTH": "0.8mm", "WIDTH": "0.8mm", "MINHOLEWIDTH": "0.4mm", "HOLEWIDTH": "0.4mm"}})).unwrap();
        // The pointer is on the track, whose pad the net class makes bigger, though the click is off its copper.
        s.hover_net = Some("SIG".into());
        let at = Point { x: 5_000_000, y: y + 350_000 };
        s.via_place(0, at);
        assert_eq!(vias_at(&s).last(), Some(&(at, Some("SIG".into()))), "the via takes the net the pointer is on");
        assert_eq!(last_via(&s, 0), (800_000, 400_000), "and the net class's via size");
    }

    #[test]
    fn the_via_tool_starts_from_the_routing_vias_rule() {
        let mut s = board_shell();
        s.session.run("rules.set", json!({"board": 0, "name": "RoutingVias", "values": {"WIDTH": "0.5mm", "HOLEWIDTH": "0.3mm"}})).unwrap();
        s.via_place(0, Point { x: 5_000_000, y: -20_000_000 });
        assert_eq!(last_via(&s, 0), (500_000, 300_000));
        // A hand-picked size wins, even after the rule changes.
        s.opts.via_diameter = "0.8mm".into();
        s.opts.via_hole = "0.4mm".into();
        s.session.run("rules.set", json!({"board": 0, "name": "RoutingVias", "values": {"WIDTH": "0.7mm", "HOLEWIDTH": "0.35mm"}})).unwrap();
        s.via_place(0, Point { x: 10_000_000, y: -20_000_000 });
        assert_eq!(last_via(&s, 0), (800_000, 400_000));
        // Empty fields follow the rule again.
        s.opts.via_diameter.clear();
        s.opts.via_hole.clear();
        s.via_place(0, Point { x: 15_000_000, y: -20_000_000 });
        assert_eq!(last_via(&s, 0), (700_000, 350_000));
    }

    #[test]
    fn a_net_class_via_rule_applies_to_a_via_on_that_net() {
        let mut s = board_shell();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "-20mm"], ["10mm", "-20mm"]], "width": "0.25mm", "net": "SIG"})).unwrap();
        s.session.run("pcb.class.set", json!({"board": 0, "name": "Power", "nets": ["SIG"]})).unwrap();
        s.session.run("rules.set", json!({"board": 0, "name": "PowerVia", "kind": "RoutingVias", "scope1": "InNetClass('Power')", "values": {"MINWIDTH": "0.8mm", "WIDTH": "0.8mm", "MINHOLEWIDTH": "0.4mm", "HOLEWIDTH": "0.4mm"}})).unwrap();
        s.via_place(0, Point { x: 5_000_000, y: -20_000_000 });
        assert_eq!(last_via(&s, 0), (800_000, 400_000));
    }

    #[test]
    fn no_routing_vias_rule_keeps_the_old_default_size() {
        let mut s = board_shell();
        s.session.run("rules.delete", json!({"board": 0, "name": "RoutingVias"})).unwrap();
        s.via_place(0, Point { x: 5_000_000, y: -20_000_000 });
        assert_eq!(last_via(&s, 0), (600_000, 300_000));
    }

    #[test]
    fn another_board_uses_its_own_via_rule() {
        let mut s = board_shell();
        s.via_sync_board(0);
        s.opts.via_diameter = "0.8mm".into();
        s.opts.via_hole = "0.4mm".into();
        s.session.run("pcb.board.add", json!({"name": "B2"})).unwrap();
        s.session.run("rules.set", json!({"board": 1, "name": "RoutingVias", "values": {"WIDTH": "0.7mm", "HOLEWIDTH": "0.35mm"}})).unwrap();
        s.via_place(1, Point { x: 5_000_000, y: -20_000_000 });
        assert_eq!(last_via(&s, 1), (700_000, 350_000));
    }

    #[test]
    fn empty_diameter_and_hole_fields_use_the_preview_defaults() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Pcb).expect("the new project has a board");
        s.opts.via_diameter.clear();
        s.opts.via_hole.clear();
        let at = Point { x: 5_000_000, y: -20_000_000 };
        s.via_place(0, at);
        let b = &s.session.project.boards[0];
        let via = b.items.iter().find_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some(v) } else { None }).expect("the via is placed");
        assert_eq!((via.at, via.diameter, via.hole), (at, 600_000, 300_000));
        // A mistyped size is refused, not replaced by the default.
        let before = vias(&s).len();
        s.opts.via_diameter = "0.6 mmm".into();
        s.via_place(0, Point { x: 8_000_000, y: -20_000_000 });
        assert_eq!(vias(&s).len(), before);
    }

    #[test]
    fn via_tool_snaps_a_large_pad_only_within_the_snapping_distance() {
        let mut s = board_shell();
        use_snap(true, true);
        let centre = pt(10_000_000, 10_000_000);
        s.session.run("pcb.place.pad", json!({"board": 0, "at": [centre.x, centre.y], "size": ["2.7mm", "2.7mm"], "shape": "round", "net": "GND"})).unwrap();
        // Off centre, inside the pad but past the snapping distance: the grid point, with the pad's net.
        let raw = centre + pt(638_000, 0);
        let grid = super::super::board_props::step();
        let want = coppercraft_engine::sch_snap::snap(raw, grid);
        assert_ne!(want, centre);
        s.tool = super::super::tools::Tool::Via;
        let shown = s.tool_point(raw, 1_000);
        assert_eq!(shown, want, "the preview shows the grid point");
        s.tool_click(raw, super::super::tools::Click::Left, 1_000);
        let placed = vias_at(&s);
        assert_eq!(placed.last().unwrap(), &(shown, Some("GND".into())), "the click lands where the preview showed");
        // Near the centre: the pad's centre.
        let near = centre + pt(120_000, 0);
        s.tool = super::super::tools::Tool::Via;
        let shown = s.tool_point(near, 1_000);
        assert_eq!(shown, centre);
        s.tool_click(near, super::super::tools::Click::Left, 1_000);
        let placed = vias_at(&s);
        assert_eq!(placed.last().unwrap(), &(centre, Some("GND".into())));
    }

    #[test]
    fn via_tool_still_snaps_a_small_pad_to_its_centre() {
        let mut s = board_shell();
        use_snap(true, true);
        let centre = pt(20_000_000, 10_000_000);
        s.session.run("pcb.place.pad", json!({"board": 0, "at": [centre.x, centre.y], "size": ["0.3mm", "0.3mm"], "shape": "round", "net": "SIG"})).unwrap();
        let raw = centre + pt(120_000, 0);
        s.tool = super::super::tools::Tool::Via;
        assert_eq!(s.tool_point(raw, 1_000), centre);
        s.tool_click(raw, super::super::tools::Click::Left, 1_000);
        assert_eq!(vias_at(&s).last().unwrap(), &(centre, Some("SIG".into())));
    }

    #[test]
    fn via_tool_uses_the_grid_under_a_large_pad_with_grid_snap_on_and_off() {
        let mut s = board_shell();
        let centre = pt(10_000_000, 10_000_000);
        s.session.run("pcb.place.pad", json!({"board": 0, "at": [centre.x, centre.y], "size": ["2.7mm", "2.7mm"], "shape": "round", "net": "GND"})).unwrap();
        // Snap To Grids on: the grid point under the pointer.
        use_snap(true, true);
        let raw = centre + pt(638_000, 0);
        let want = coppercraft_engine::sch_snap::snap(raw, super::super::board_props::step());
        s.tool = super::super::tools::Tool::Via;
        assert_eq!(s.tool_point(raw, 1_000), want);
        s.tool_click(raw, super::super::tools::Click::Left, 1_000);
        assert_eq!(vias_at(&s).last().unwrap(), &(want, Some("GND".into())));
        // Snap To Grids off: the pointer itself.
        use_snap(false, true);
        let raw = centre + pt(-638_000, 200_000);
        s.tool = super::super::tools::Tool::Via;
        assert_eq!(s.tool_point(raw, 1_000), raw);
        s.tool_click(raw, super::super::tools::Click::Left, 1_000);
        assert_eq!(vias_at(&s).last().unwrap(), &(raw, Some("GND".into())));
    }

    #[test]
    fn via_tool_with_snap_to_objects_off_lands_on_the_grid_and_keeps_the_pad_net() {
        let mut s = board_shell();
        use_snap(true, false);
        let centre = pt(10_000_000, 10_000_000);
        s.session.run("pcb.place.pad", json!({"board": 0, "at": [centre.x, centre.y], "size": ["2.7mm", "2.7mm"], "shape": "round", "net": "GND"})).unwrap();
        let raw = centre + pt(58_000, 0);
        let want = coppercraft_engine::sch_snap::snap(raw, super::super::board_props::step());
        assert_ne!(want, centre);
        s.tool = super::super::tools::Tool::Via;
        assert_eq!(s.tool_point(raw, 1_000), want);
        s.tool_click(raw, super::super::tools::Click::Left, 1_000);
        assert_eq!(vias_at(&s).last().unwrap(), &(want, Some("GND".into())));
    }

    #[test]
    fn two_clicks_at_one_place_place_one_via_and_say_so() {
        let mut s = board_shell();
        use_snap(true, true);
        let at = pt(5_000_000, -20_000_000);
        click_via(&mut s, at);
        assert_eq!(vias_at(&s).len(), 1);
        click_via(&mut s, at);
        assert_eq!(vias_at(&s).len(), 1, "the second click places nothing");
        assert!(s.messages.last().is_some_and(|m| m.contains("already a via")), "{:?}", s.messages.last());
    }

    #[test]
    fn a_through_via_over_a_blind_via_refuses_when_their_layers_meet() {
        let mut s = board_shell();
        s.session.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        let at = pt(10_000_000, 10_000_000);
        s.session.run("pcb.place.via", json!({"board": 0, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap();
        {
            let b = &mut *s.session.project.boards[0];
            let item = b.items.iter_mut().find(|i| matches!(i.kind, pcb::Kind::Via(_))).expect("the via");
            let pcb::Kind::Via(v) = &mut item.kind else { unreachable!() };
            (v.from, v.to) = (pcb::Layer::Copper(0), pcb::Layer::Copper(1));
        }
        {
            let b = &*s.session.project.boards[0];
            let blind = pcb::Via { at, diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() };
            let buried = pcb::Via { from: pcb::Layer::Copper(2), to: pcb::Layer::Copper(3), ..blind.clone() };
            let through = pcb::Via { from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(3), ..blind.clone() };
            assert!(super::share_layers(b, &through, &blind), "a through via covers a blind via's layers");
            assert!(!super::share_layers(b, &blind, &buried), "vias on separate layers do not meet");
        }
        use_snap(true, true);
        click_via(&mut s, at);
        assert_eq!(vias_at(&s).len(), 1);
        assert!(s.messages.last().is_some_and(|m| m.contains("already a via")), "{:?}", s.messages.last());
    }
}
