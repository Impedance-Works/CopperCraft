//! Schematic mouse snapping, as Altium's schematic editor does it: everything lands on the snap
//! grid (shown or not), electrical tools jump to a pin end, wire or port within the electrical
//! grid's range (Shift+E toggles it) and show a hot-spot marker there, parts are held so their
//! pin ends land on the grid, wires and buses follow the corner mode Shift+Space cycles, a drag
//! lands the grabbed pin on the grid, and Space, X and Y turn what is held about its middle.
//! The geometry is `coppercraft_engine::sch_snap`; this is the app side of it.

use super::sch_tools::Tool as SchTool;
use super::tools::Tool;
use super::{DocKind, Shell, prefs, viewcmds};
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_engine::commands::turn_point;
use coppercraft_engine::sch_snap::{self, CORNERS, Hot, PortHold};
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Placement, Point};
use egui::{Color32, Stroke, vec2};
use serde_json::json;

/// What the snapping keeps between frames.
pub struct State {
    /// The wire and bus corner mode, an index into `sch_snap::CORNERS`.
    pub corner: u8,
    /// Space's choice of start or end for the 90 and 45 degree modes, kept through Any Angle.
    pub corner_end: bool,
    /// The wire, bus or harness in progress: its point count after each click, so Backspace
    /// takes back a whole click (the corner with it).
    pub clicks: Vec<usize>,
    /// The drag in hand keeps connections (Ctrl+drag, Move > Drag) instead of breaking them.
    pub keep: bool,
    /// Quarter turns given with Space to the power port or net label being placed.
    pub turn: f64,
    /// Snap Options > Guides: the cursor jumps onto the sheet's guide lines.
    pub guides: bool,
    /// Snap Options > Axes: what is placed, drawn or moved lines up with nearby objects.
    pub axes: bool,
}

impl Default for State {
    fn default() -> Self {
        Self { corner: 0, corner_end: false, clicks: vec![], keep: false, turn: 0.0, guides: false, axes: true }
    }
}

/// The sheet's guide lines, across the whole canvas.
pub(super) fn draw_guides(p: &egui::Painter, xf: &crate::view::Xf, rect: egui::Rect, sheet: &coppercraft_model::sch::Sheet) {
    for g in &sheet.guides {
        let at = xf.p(coppercraft_model::geom::pt(g.at, g.at));
        let ends = if g.vertical { [egui::pos2(at.x, rect.top()), egui::pos2(at.x, rect.bottom())] } else { [egui::pos2(rect.left(), at.y), egui::pos2(rect.right(), at.y)] };
        p.line_segment(ends, Stroke::new(1.0, Color32::from_rgb(0x2E, 0x8B, 0xD8)));
    }
}

impl Shell {
    pub(super) fn snap_sheet(&self) -> Option<&coppercraft_model::sch::Sheet> {
        self.sheet_index().and_then(|i| self.session.project.sheets.get(i).map(|x| &**x))
    }

    /// Whether the active tool places something electrical, so the electrical grid applies.
    fn electrical_tool(&self) -> bool {
        match &self.st.tool {
            Some(t) => matches!(t, SchTool::Port | SchTool::Bus { .. } | SchTool::BusEntry | SchTool::NoErc { .. } | SchTool::SignalHarness { .. }),
            None => matches!(self.tool, Tool::Wire { .. } | Tool::Power { .. } | Tool::Label { .. } | Tool::Junction | Tool::NoErc),
        }
    }

    /// Where a schematic tool puts something for a raw cursor point: the electrical hot spot in
    /// range for electrical tools, else the snap grid point.
    pub(super) fn sch_point(&self, raw: Point) -> Point {
        self.sch_line(raw).0
    }

    /// [`Shell::sch_point`], with what it lined up with.
    pub(super) fn sch_line(&self, raw: Point) -> super::lining::Lined {
        let range = if self.electrical_tool() { prefs::elec_range() } else { 0 };
        self.sch_line_range(raw, range).0
    }

    /// Where Measure Distance snaps on a sheet: the pins, wire ends and ports the electrical grid
    /// reaches, else the grid (or a guide), and what it landed on.
    pub(super) fn sch_measure_point(&self, raw: Point) -> (Point, Option<String>) {
        let (at, hot) = self.sch_line_range(raw, prefs::elec_range());
        let what = hot.map(|h| match h {
            Hot::PinEnd => "Pin end",
            Hot::WireEnd => "Wire end",
            Hot::Wire => "Wire",
            Hot::Object => "Object",
        }.to_string());
        (at.0, what)
    }

    /// [`Shell::sch_line`] with the electrical grid's range passed in.
    fn sch_line_range(&self, raw: Point, range: Coord) -> (super::lining::Lined, Option<Hot>) {
        let sheet = self.snap_sheet();
        let (at, hot) = sch_snap::point(sheet, raw, viewcmds::sheet_step(), range);
        if matches!(self.st.tool, Some(SchTool::NoErc { .. }))
            && let Some(edge) = sheet.and_then(|sheet| sch_snap::blanket_edge(sheet, raw, range))
            && (hot.is_none() || edge.distance(raw) < at.distance(raw))
        {
            return ((edge, vec![]), None);
        }
        // Off a hot spot, a guide line in range wins over lining up with other objects.
        if let (None, Some(sheet)) = (hot, sheet) {
            let range = prefs::elec_range_setting();
            let on_guide = if self.ssnap.guides { sch_snap::guides(sheet, at, range) } else { at };
            return (if on_guide == at { self.sheet_line(sheet, raw, at) } else { (on_guide, vec![]) }, None);
        }
        ((at, vec![]), hot)
    }

    /// The rest of a wire or bus from `last` to `at` in the corner mode (the other corner if
    /// this one would run along a wire).
    pub(super) fn sch_wire_path(&self, last: Point, at: Point) -> Vec<Point> {
        sch_snap::wire_path(self.snap_sheet(), last, at, self.ssnap.corner)
    }

    /// A click of the wire, bus or harness tool at `at`: the first point, or the corner-mode
    /// path to it, remembered for Backspace.
    pub(super) fn sch_wire_click(&mut self, points: &mut Vec<Point>, at: Point) {
        match points.last() {
            None => {
                points.push(at);
                self.ssnap.clicks.clear();
            }
            Some(&last) => points.extend(self.sch_wire_path(last, at)),
        }
        self.ssnap.clicks.push(points.len());
    }

    /// Whether a wire, bus or harness is the active tool, so Space flips its corner.
    pub(super) fn wiring(&self) -> bool {
        match &self.st.tool {
            Some(t) => matches!(t, SchTool::Bus { .. } | SchTool::SignalHarness { .. }),
            None => matches!(self.tool, Tool::Wire { .. }),
        }
    }

    /// A wire click at `at` lands on a pin end, wire or port, so the wire ends there (a T join
    /// gets its junction dot by itself).
    pub(super) fn sch_wire_lands(&self, points: &[Point], at: Point) -> bool {
        points.len() >= 2 && points.first() != Some(&at) && self.snap_sheet().is_some_and(|s| sch_snap::electrical(s, at, 1, 1, &[]).is_some())
    }

    /// Where a part being placed goes: its pin ends on the grid near the cursor point `at`, with
    /// the rotation and the X and Y mirrors chosen while placing (Y is X plus a half turn).
    pub(super) fn sch_part_placement(&self, part: &str, rotation: f64, at: Point) -> Placement {
        let (mx, my) = self.opts.mirror;
        let rotation = (rotation + if my { 180.0 } else { 0.0 }).rem_euclid(360.0);
        let mirror = mx != my;
        let at = match self.session.library.get(part) {
            Some(p) => {
                let unit = self.pn_place_unit(part);
                sch_snap::part_origin(&p.unit(unit), unit, rotation, mirror, at, viewcmds::sheet_step())
            }
            None => at,
        };
        Placement { at, rotation, mirror }
    }

    /// The angle of the power port being placed: ground points down, others up, plus Space turns.
    pub(super) fn sch_power_angle(&self, ground: bool) -> f64 {
        ((if ground { 270.0 } else { 90.0 }) + self.ssnap.turn).rem_euclid(360.0)
    }

    pub(super) fn sch_label_angle(&self) -> f64 {
        self.ssnap.turn.rem_euclid(360.0)
    }

    /// The angle and justification the net label tool places at `at`; the preview and the click
    /// both take them from here.
    pub(super) fn sch_label_place(&self, at: Point) -> (f64, coppercraft_model::sch::Justify) {
        let angle = self.sch_label_angle();
        sch_snap::net_label_place(self.snap_sheet(), at, (angle != 0.0).then_some(angle), self.opts.label_justify)
    }

    /// The selection on the active sheet, as item ids.
    fn snap_ids(&self) -> Vec<Id> {
        let si = self.sheet_index();
        self.session.selection.iter().filter_map(|s| match *s {
            Sel::Sheet { sheet, id } if Some(sheet) == si => Some(Id(id)),
            _ => None,
        }).collect()
    }

    /// The offset of a schematic drag from `start` to `now`: the grabbed pin end lands on the
    /// grid (or a hot spot of what stays put). None off a sheet or for a dragged part label.
    pub(super) fn sch_drag_delta(&self, start: Point, now: Point) -> Option<super::lining::Lined> {
        if self.opts.drag_text.is_some() {
            return self.grip_delta(start, now).map(|d| (d, vec![]));
        }
        let sheet = self.snap_sheet()?;
        let ids = self.snap_ids();
        let (d, hot) = sch_snap::drag_to(sheet, &ids, start, now, viewcmds::sheet_step(), prefs::elec_range(), prefs::hot_spot());
        Some(if hot { (d, vec![]) } else { self.sheet_drag_line(sheet, &ids, now - start, d) })
    }

    /// The commands snapping owns on a sheet: Shift+Space, Shift+E, Space, X and Y on what is
    /// held or selected, Move and Drag. False for anything else, or off a sheet.
    pub(super) fn snap_command(&mut self, command: &str) -> bool {
        if self.kind() != DocKind::Schematic || self.sheet_index().is_none() {
            return false;
        }
        let command = super::tool_bar::same(command);
        let ids = self.snap_ids();
        let held = self.drag.is_some() && self.opts.drag_text.is_none() && !ids.is_empty();
        match command {
            // Shift+Space: 90 degree, 45 degree, Any Angle; Space flips start and end, as in Altium.
            "edit.cycle_corner_mode" => {
                self.ssnap.corner = match self.ssnap.corner {
                    c @ (0 | 1) => c + 2,
                    2 | 3 => 4,
                    _ => self.ssnap.corner_end as u8,
                };
                self.messages.push(format!("Corner mode: {}", CORNERS[self.ssnap.corner as usize]));
            }
            "edit.rotate" if self.wiring() => {
                if self.ssnap.corner < 4 {
                    self.ssnap.corner ^= 1;
                    self.ssnap.corner_end = self.ssnap.corner & 1 == 1;
                }
                self.messages.push(format!("Corner mode: {}", CORNERS[self.ssnap.corner as usize]));
            }
            "view.grids.toggle_electrical_grid" if self.kind() == super::DocKind::Schematic => {
                let on = prefs::elec_range() == 0;
                let _ = prefs::set_elec_grid(on);
                self.messages.push(format!("Electrical grid {}", if on { "on" } else { "off" }));
            }
            // The Port tool holds its port by either end; X swaps the end it holds.
            "edit.mirror_x" if self.st.tool == Some(SchTool::Port) => {
                let at = match self.opts.pointer {
                    Some(raw) => Some(self.sch_point(raw)),
                    None => None,
                };
                let held = match (self.st.port_hold, at) {
                    (Some(h), _) => h,
                    (None, Some(at)) => sch_snap::port_hold(self.snap_sheet(), at, None),
                    (None, None) => PortHold::Left,
                };
                self.st.port_hold = Some(held.other());
            }
            "edit.rotate" | "edit.move.rotate_selection_clockwise" if self.tool == Tool::Select && self.st.tool.is_none() && self.turn_part_text(if command == "edit.rotate" { 90.0 } else { 270.0 }) => {}
            // Held or selected objects turn about their middle, at a point that keeps pins on the grid.
            "edit.rotate" | "edit.move.rotate_selection_clockwise" | "edit.mirror_x" | "edit.mirror_y" if (held || (self.tool == Tool::Select && self.st.tool.is_none())) && !ids.is_empty() => {
                let about = turn_point(&self.session, &self.session.selection, viewcmds::sheet_step(), command.starts_with("edit.mirror")).unwrap_or_default();
                let about = json!([about.x, about.y]);
                // In a drag that keeps connections (Ctrl+drag) the wires follow the turn too.
                let keep = held && self.ssnap.keep;
                match command {
                    "edit.rotate" if keep => self.engine("sch.drag", json!({"angle": 90, "about": about})),
                    "edit.move.rotate_selection_clockwise" if keep => self.engine("sch.drag", json!({"angle": 270, "about": about})),
                    "edit.mirror_x" | "edit.mirror_y" if keep => self.engine("sch.drag", json!({"mirror": &command[command.len() - 1..], "about": about})),
                    "edit.rotate" => self.engine("edit.rotate", json!({"angle": 90, "about": about})),
                    "edit.move.rotate_selection_clockwise" => self.engine("edit.rotate", json!({"angle": 270, "about": about})),
                    _ => self.engine("edit.mirror", json!({"axis": &command[command.len() - 1..], "about": about})),
                };
                (self.drag_view, self.opts.drag_feedback) = (None, None);
            }
            // Move breaks connections, Drag keeps them, as in Altium.
            "edit.move.move" | "edit.move.move_selection" | "edit.move.drag" => {
                let keep = command == "edit.move.drag";
                (self.opts.plain_move, self.opts.carry, self.ssnap.keep) = (!keep, 1, keep);
                self.messages.push(if keep { "Drag: click the object, move, click to put it down; wires follow (Esc cancels)" } else { "Move: click the object, move, click to put it down; wires stay where they are (Ctrl+drag or Move > Drag keeps them) (Esc cancels)" }.into());
            }
            _ => return false,
        }
        true
    }

    /// Backspace in the wire, bus and harness tools takes back the last click (its corner too);
    /// in the drawing tools it drops the last vertex.
    pub(super) fn snap_backspace(&mut self) -> bool {
        let clicks = &mut self.ssnap.clicks;
        match (&mut self.st.tool, &mut self.tool) {
            (Some(SchTool::Bus { points, .. } | SchTool::SignalHarness { points }), _) | (None, Tool::Wire { points, .. }) if !points.is_empty() => {
                // Clicks from another wire (or none, for points set some other way) fall back to
                // one point.
                clicks.retain(|&n| n <= points.len());
                if clicks.last() == Some(&points.len()) {
                    clicks.pop();
                }
                let keep = clicks.last().copied().unwrap_or(points.len() - 1);
                points.truncate(keep);
                true
            }
            (Some(SchTool::Draw { points, .. }), _) if !points.is_empty() => {
                points.pop();
                true
            }
            _ => false,
        }
    }

    /// The hot-spot marker where an electrical tool would connect.
    pub(super) fn snap_marker(&self, p: &egui::Painter, xf: &view::Xf, raw: Point) {
        if !self.electrical_tool() {
            return;
        }
        let Some((at, hot)) = self.snap_sheet().and_then(|s| sch_snap::electrical(s, raw, prefs::elec_range(), viewcmds::sheet_step(), &[])) else { return };
        draw_marker(p, xf.p(at), if hot == Hot::Wire { 5.0 } else { 7.0 });
    }
}

/// The marker of every tool that snaps: a ring of radius `r` and a cross at `c`, white with a dark
/// edge so it shows on copper of any colour and on a white sheet.
pub(super) fn draw_marker(p: &egui::Painter, c: egui::Pos2, r: f32) {
    for pen in [Stroke::new(4.0, Color32::from_gray(0x10)), Stroke::new(2.0, Color32::WHITE)] {
        p.circle_stroke(c, r, pen);
        p.line_segment([c - vec2(r, r), c + vec2(r, r)], pen);
        p.line_segment([c + vec2(-r, r), c + vec2(r, -r)], pen);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tools::Click;
    use super::*;
    use coppercraft_model::geom::{Coord, pt};
    use coppercraft_model::sch;

    // Keep the geometry fixtures spaced at 100 mil. Assert snapping using the editor preference.
    const G: Coord = 2_540_000;
    const MIL: Coord = 25_400;
    const TOL: Coord = 100_000;

    fn shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Schematic).expect("the new project has a sheet");
        s
    }

    fn sheet(s: &Shell) -> &sch::Sheet {
        &s.session.project.sheets[s.sheet_index().unwrap()]
    }

    fn wires(s: &Shell) -> Vec<Vec<Point>> {
        sheet(s).items.iter().filter_map(|i| if let sch::Kind::Wire { points, .. } = &i.kind { Some(points.clone()) } else { None }).collect()
    }

    fn part(s: &Shell, id: u64) -> sch::Component {
        sheet(s).items.iter().find_map(|i| match &i.kind {
            sch::Kind::Component(c) if i.id.0 == id => Some(c.clone()),
            _ => None,
        }).unwrap()
    }

    #[test]
    fn a_net_label_preview_and_click_agree_on_a_left_pin() {
        let mut s = shell();
        let si = s.sheet_index().unwrap();
        let id = s.session.run("sch.place.part", json!({"sheet": si, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
        let c = part(&s, id);
        let pins: Vec<(Point, bool)> = c.symbol.pins.iter().map(|p| {
            let (body, hot) = (c.placement.apply(p.at), c.placement.apply(p.hot()));
            (hot, body.x > hot.x)
        }).collect();
        let left = pins.iter().find(|(_, l)| *l).unwrap().0;
        let label = |s: &Shell| sheet(s).items.iter().find_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some((l.angle, l.justify)) } else { None }).unwrap();
        s.opts.label = "SIG".into();
        s.dispatch("sch.place.net_label");
        let shown = s.sch_label_place(left);
        assert_eq!(shown, (0.0, sch::Justify::BottomRight));
        s.tool_click(left, Click::Left, TOL);
        assert_eq!(label(&s), shown, "the click places what the preview showed");
        s.dispatch("edit.undo");
        // Turned with Space: the label keeps the default justification.
        s.ssnap.turn = 0.0;
        s.dispatch("edit.rotate");
        let shown = s.sch_label_place(left);
        assert_eq!(shown, (90.0, sch::Justify::BottomLeft));
        s.tool_click(left, Click::Left, TOL);
        assert_eq!(label(&s), shown, "a turned label is placed as shown");
    }

    #[test]
    fn space_turns_a_part_text_selected_or_held() {
        for which in ["designator", "comment"] {
            let mut s = shell();
            let si = s.sheet_index().unwrap();
            let id = s.session.run("sch.place.part", json!({"sheet": si, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1", "value": "10k"})).unwrap()["id"].as_u64().unwrap();
            s.session.run("edit.select", json!({"items": []})).unwrap();
            let drawn = |s: &Shell| {
                let c = sheet(s).items.iter().find_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c) } else { None }).unwrap();
                let (d, k) = sch::LabelRoom::new(sheet(s)).labels(c);
                if which == "comment" { k.unwrap() } else { d }
            };
            let angle = |s: &Shell| drawn(s).angle.rem_euclid(180.0);
            let on = |s: &Shell| sch::label_rect(&drawn(s)).centre();
            let was = angle(&s);
            assert!(s.select_part_text(on(&s), 50_000), "{which}");
            s.dispatch("edit.rotate");
            assert_eq!(angle(&s), (was + 90.0) % 180.0, "{which} selected");
            assert!(s.has_picked_text(), "it stays selected for the next Space");
            // Its box turns about the anchor with the letters: upwards and to the left of it.
            let (l, r) = (drawn(&s), sch::label_rect(&drawn(&s)));
            if l.anchor == (0.0, 0.0) {
                assert_eq!((r.max.x, r.min.y), (l.at.x, l.at.y), "{which}");
            }
            let (from, before) = (on(&s), drawn(&s).at);
            s.drag_begin(from, 50_000);
            s.drag_preview(from + pt(2_540_000, 0));
            s.dispatch("edit.rotate");
            assert!(s.drag.is_some() && s.drag_view.is_some(), "still held");
            s.drag_end(from + pt(2_540_000, 0));
            assert_eq!(angle(&s), was, "{which} held");
            assert_ne!(drawn(&s).at, before);
            assert_eq!(part(&s, id).placement.rotation, 0.0);
            // Automatic placement leaves it until it is reset.
            let by_hand = drawn(&s);
            s.engine("sch.labels.tidy", json!({}));
            assert_eq!((drawn(&s).at, drawn(&s).angle), (by_hand.at, by_hand.angle));
        }
    }

    /// The middle of a part's pin ends, on its body.
    fn mid(c: &sch::Component) -> Point {
        let e: Vec<Point> = sch_snap::pin_ends(c).collect();
        pt((e[0].x + e[1].x) / 2, (e[0].y + e[1].y) / 2)
    }

    /// A resistor put down by the engine 30 mil right and 10 mil up of a grid point, off the grid.
    fn odd_resistor(s: &mut Shell) -> u64 {
        let sh = s.sheet_index().unwrap();
        s.session.run("sch.place.part", json!({"sheet": sh, "part": "RES-0603", "at": [20 * G + 30 * MIL, 20 * G + 10 * MIL]})).unwrap()["id"].as_u64().unwrap()
    }

    #[test]
    fn a_placed_part_has_its_pin_ends_on_the_grid_after_space_and_x() {
        let mut s = shell();
        s.pick_part("RES-0603".into());
        s.dispatch("edit.rotate");
        s.dispatch("edit.mirror_x");
        // A cursor nowhere near a grid point.
        s.tool_click(pt(10 * G + 37 * MIL, 8 * G - 41 * MIL), Click::Left, TOL);
        let c = sheet(&s).items.iter().find_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c.clone()) } else { None }).expect("placed");
        assert_eq!((c.placement.rotation, c.placement.mirror), (90.0, true), "Space and X while placing are kept");
        assert!(sch_snap::off_grid_pins(sheet(&s), super::super::prefs::sheet_grid()).is_empty(), "pins off the grid: {:?}", sch_snap::off_grid_pins(sheet(&s), super::super::prefs::sheet_grid()));
    }

    #[test]
    fn a_wire_snaps_to_a_pin_end_in_range_and_ends_there() {
        let mut s = shell();
        let id = odd_resistor(&mut s);
        let end = sch_snap::pin_ends(&part(&s, id)).next().unwrap();
        s.dispatch("sch.place.wire");
        s.tool_click(end + pt(-5 * G, 3 * G), Click::Left, TOL);
        // 30 mil off the pin end: the electrical grid takes it there and the wire ends.
        s.tool_click(end + pt(-20 * MIL, 25 * MIL), Click::Left, TOL);
        let w = wires(&s);
        assert_eq!(w.len(), 1, "the wire was placed when it reached the pin");
        assert_eq!(*w[0].last().unwrap(), end);
        assert!(sch_snap::orthogonal(&w[0]), "{:?}", w[0]);
        assert!(matches!(&s.tool, Tool::Wire { points, .. } if points.is_empty()), "the wire tool is ready for the next wire");
    }

    #[test]
    fn space_flips_the_wire_corner_and_shift_space_cycles_its_mode() {
        let mut s = shell();
        s.dispatch("sch.place.wire");
        s.dispatch("edit.rotate");
        s.tool_click(pt(5 * G, 5 * G), Click::Left, TOL);
        s.tool_click(pt(8 * G, 9 * G), Click::Left, TOL);
        s.tool_click(pt(8 * G, 9 * G), Click::Right, TOL);
        assert_eq!(wires(&s), vec![vec![pt(5 * G, 5 * G), pt(5 * G, 9 * G), pt(8 * G, 9 * G)]], "Space: 90 degree end, vertical first");
        // Shift+Space: 45 degree (still the end), Any Angle, then back to 90 degree end.
        let mut seen = vec![];
        for _ in 0..3 {
            s.dispatch("edit.cycle_corner_mode");
            seen.push(CORNERS[s.ssnap.corner as usize]);
        }
        assert_eq!(seen, ["45 Degree End", "Any Angle", "90 Degree End"]);
        assert!(s.tool != Tool::Select, "the wire tool stays");
    }

    #[test]
    fn a_wire_ending_on_a_wire_makes_a_t_with_a_junction() {
        let mut s = shell();
        let sh = s.sheet_index().unwrap();
        s.session.run("sch.place.wire", json!({"sheet": sh, "points": [[0, 0], [10 * G, 0]]})).unwrap();
        s.dispatch("sch.place.wire");
        s.tool_click(pt(4 * G, -5 * G), Click::Left, TOL);
        s.tool_click(pt(4 * G + 20 * MIL, -15 * MIL), Click::Left, TOL);
        assert_eq!(wires(&s).len(), 2, "the wire ended on the other wire");
        let expected = super::super::tools::snap(pt(4 * G + 20 * MIL, 0), super::super::prefs::sheet_grid());
        assert!(sch::junction_points(sheet(&s)).contains(&expected));
    }

    #[test]
    fn ctrl_drag_keeps_wires_orthogonal_and_a_plain_drag_breaks_them() {
        let mut s = shell();
        let id = odd_resistor(&mut s);
        let sh = s.sheet_index().unwrap();
        let ends: Vec<Point> = sch_snap::pin_ends(&part(&s, id)).collect();
        s.session.run("sch.place.wire", json!({"sheet": sh, "points": [[ends[0].x, ends[0].y], [ends[0].x - 4 * G, ends[0].y]]})).unwrap();
        let body = mid(&part(&s, id));
        s.opts.ctrl = true;
        s.drag_begin(body, TOL);
        s.drag_end(body + pt(2 * G + 13 * MIL, 3 * G - 22 * MIL));
        s.opts.ctrl = false;
        let ends: Vec<Point> = sch_snap::pin_ends(&part(&s, id)).collect();
        assert!(ends.iter().all(|p| sch_snap::on_grid(*p, super::super::prefs::sheet_grid())), "the drag put the pins on the grid: {ends:?}");
        let w = wires(&s);
        assert!(sch_snap::orthogonal(&w[0]) && ends.contains(&w[0][0]), "the wire followed, square: {w:?}");
        // A plain drag moves the part alone.
        let body = mid(&part(&s, id));
        s.drag_begin(body, TOL);
        s.drag_end(body + pt(0, 2 * G));
        let ends: Vec<Point> = sch_snap::pin_ends(&part(&s, id)).collect();
        assert!(!ends.contains(&wires(&s)[0][0]), "a move leaves the wire behind");
    }

    #[test]
    fn space_while_dragging_turns_about_the_middle() {
        let mut s = shell();
        let id = odd_resistor(&mut s);
        let body = mid(&part(&s, id));
        // Held by one end, it still turns about its middle.
        let held = sch_snap::pin_ends(&part(&s, id)).next().unwrap() + pt(10 * MIL, 0);
        s.drag_begin(held, TOL);
        s.drag_preview(held + pt(G, 0));
        s.dispatch("edit.rotate");
        s.drag_end(held + pt(G + 10 * MIL, -7 * MIL));
        let c = part(&s, id);
        assert_eq!(c.placement.rotation, 90.0);
        assert!(mid(&c).distance(body + pt(G, 0)) <= 2.0 * super::super::prefs::sheet_grid() as f64, "{:?} from {body:?}", mid(&c));
        assert!(sch_snap::pin_ends(&c).all(|p| sch_snap::on_grid(p, super::super::prefs::sheet_grid())), "pins on the grid after turning while dragging");
    }

    #[test]
    fn space_and_x_in_a_ctrl_drag_keep_the_wires_on_the_pins() {
        let mut s = shell();
        let id = odd_resistor(&mut s);
        let sh = s.sheet_index().unwrap();
        let ends: Vec<Point> = sch_snap::pin_ends(&part(&s, id)).collect();
        for (e, dx) in [(ends[0], -4 * G), (ends[1], 4 * G)] {
            s.session.run("sch.place.wire", json!({"sheet": sh, "points": [[e.x, e.y], [e.x + dx, e.y]]})).unwrap();
        }
        let body = mid(&part(&s, id));
        s.opts.ctrl = true;
        s.drag_begin(body, TOL);
        s.drag_preview(body + pt(G, G));
        s.dispatch("edit.rotate");
        s.dispatch("edit.mirror_x");
        s.drag_end(body + pt(2 * G, 3 * G));
        s.opts.ctrl = false;
        let c = part(&s, id);
        assert_eq!(c.placement.rotation, 270.0);
        let ends: Vec<Point> = sch_snap::pin_ends(&c).collect();
        let w = wires(&s);
        assert_eq!(w.len(), 2, "{w:?}");
        for (wire, end) in w.iter().zip(ends) {
            assert!(sch_snap::orthogonal(wire), "square: {wire:?}");
            assert_eq!(wire[0], end, "the original numbered pin stays connected: {wire:?}");
        }
    }

    #[test]
    fn space_on_a_selection_keeps_its_pins_on_the_grid() {
        let mut s = shell();
        s.pick_part("RES-0603".into());
        s.tool_click(pt(10 * G, 10 * G), Click::Left, TOL);
        s.tool_click(pt(14 * G, 10 * G), Click::Left, TOL);
        s.dispatch("app.cancel");
        s.dispatch("app.cancel");
        let sh = s.sheet_index().unwrap();
        let ids: Vec<_> = sheet(&s).items.iter().filter(|i| matches!(i.kind, sch::Kind::Component(_))).map(|i| json!({"in": "sheet", "sheet": sh, "id": i.id.0})).collect();
        s.session.run("edit.select", json!({"items": ids})).unwrap();
        for c in ["edit.rotate", "edit.mirror_y", "edit.rotate", "edit.mirror_x"] {
            s.dispatch(c);
            assert!(sch_snap::off_grid_pins(sheet(&s), super::super::prefs::sheet_grid()).is_empty(), "after {c}");
        }
    }

    #[test]
    fn move_and_drag_from_the_menu() {
        let mut s = shell();
        s.dispatch("edit.move.drag");
        assert!(s.ssnap.keep && s.opts.carry == 1);
        s.dispatch("app.cancel");
        s.dispatch("edit.move.move");
        assert!(!s.ssnap.keep && s.opts.plain_move);
    }

    #[test]
    fn active_bar_move_controls_reuse_menu_behavior() {
        let mut s = shell();
        for (command, keep) in [("sch.move.drag", true), ("sch.move.move", false), ("sch.move.selection", false)] {
            assert!(super::super::soon::is_built(command));
            s.dispatch(command);
            assert_eq!(s.ssnap.keep, keep, "{command}");
            assert_eq!(s.opts.plain_move, !keep, "{command}");
            assert_eq!(s.opts.carry, 1, "{command}");
            s.dispatch("app.cancel");
        }
    }

    #[test]
    fn backspace_drops_the_last_bus_corner() {
        let mut s = shell();
        s.dispatch("sch.place.bus");
        s.sch_tool_click(pt(0, 0), Click::Left);
        s.sch_tool_click(pt(3 * G, 2 * G), Click::Left);
        assert!(s.snap_backspace());
        assert!(matches!(&s.st.tool, Some(SchTool::Bus { points, .. }) if points == &[pt(0, 0)]), "the whole click goes, its corner too");
    }

    #[test]
    fn backspace_takes_back_a_wire_click_with_its_corner() {
        let mut s = shell();
        s.dispatch("sch.place.wire");
        s.tool_click(pt(5 * G, 5 * G), Click::Left, TOL);
        s.tool_click(pt(8 * G, 9 * G), Click::Left, TOL);
        s.tool_click(pt(10 * G, 7 * G), Click::Left, TOL);
        s.key_command("place.backspace");
        assert!(matches!(&s.tool, Tool::Wire { points, .. } if points == &[pt(5 * G, 5 * G), pt(8 * G, 5 * G), pt(8 * G, 9 * G)]), "{:?}", s.tool);
        s.key_command("place.backspace");
        assert!(matches!(&s.tool, Tool::Wire { points, .. } if points == &[pt(5 * G, 5 * G)]), "{:?}", s.tool);
        s.key_command("place.backspace");
        assert!(matches!(&s.tool, Tool::Wire { points, .. } if points.is_empty()), "{:?}", s.tool);
        assert!(wires(&s).is_empty());
    }

    #[test]
    fn a_second_click_on_the_last_point_ends_the_wire_and_a_wire_leaves_a_wire_square() {
        let mut s = shell();
        s.dispatch("sch.place.wire");
        s.tool_click(pt(0, 0), Click::Left, TOL);
        s.tool_click(pt(10 * G, 0), Click::Left, TOL);
        s.tool_click(pt(10 * G, 0), Click::Left, TOL);
        assert_eq!(wires(&s), vec![vec![pt(0, 0), pt(10 * G, 0)]], "clicking the end again places the wire");
        assert!(matches!(&s.tool, Tool::Wire { points, .. } if points.is_empty()));
        // Started on that wire, horizontal first would double it: the wire goes up first.
        s.tool_click(pt(3 * G, 0), Click::Left, TOL);
        s.tool_click(pt(7 * G, 4 * G), Click::Left, TOL);
        assert!(matches!(&s.tool, Tool::Wire { points, .. } if points == &[pt(3 * G, 0), pt(3 * G, 4 * G), pt(7 * G, 4 * G)]), "{:?}", s.tool);
    }
}
