//! Place > Via where the via touches copper of two or more nets: a small list at the cursor asks
//! which net it joins, as in Altium (the nets with their colours, then No Net). Up and Down move,
//! Enter or a click places, Esc drops this via and keeps the tool.

use super::Shell;
use crate::view;
use coppercraft_model::geom::Point;
use coppercraft_model::{copper, pcb};
use egui::Color32;
use serde_json::json;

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
    /// A Place > Via click at `at`: one net or none under it places at once, more asks.
    pub(super) fn via_place(&mut self, board: usize, at: Point) {
        if self.align.via.is_some() {
            return;
        }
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
        let d = super::tools::len(&self.opts.via_diameter).unwrap_or(600_000);
        let nets: Vec<String> = coppercraft_engine::commands::via_net::touching_nets(b, at, d).into_iter().filter_map(|n| b.net_name(n).map(str::to_string)).collect();
        match &nets[..] {
            [] | [_] => self.via_put(board, at, nets.first().map_or("", |n| n.as_str()).to_string()),
            _ => self.align.via = Some(ViaPick { board, at, nets, sel: 0 }),
        }
    }

    fn via_put(&mut self, board: usize, at: Point, net: String) {
        // Only an empty field takes the default: mistyped text is refused by the command.
        let size = |text: &str, default: i64| if text.trim().is_empty() { json!(default) } else { json!(text) };
        let p = json!({"board": board, "at": [at.x, at.y], "diameter": size(&self.opts.via_diameter, 600_000), "hole": size(&self.opts.via_hole, 300_000), "net": net});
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
        let d = super::tools::len(&self.opts.via_diameter).unwrap_or(600_000);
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

    fn pcb_shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Pcb).expect("I need a board");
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
        let mut s = pcb_shell();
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
        let mut s = pcb_shell();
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
        let mut s = pcb_shell();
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
        let mut s = pcb_shell();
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
        let mut s = pcb_shell();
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
        let mut s = pcb_shell();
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
