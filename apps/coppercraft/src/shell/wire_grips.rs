//! Point grips on a selected wire, bus, harness, line, polyline, polygon, bezier or blanket, as
//! in Altium (draw_selection draws them): a drag that starts on one moves only that point
//! (`sch.wire.vertex`), landing on a hot spot of something else or the grid when it is a wire,
//! bus or harness, else on the grid. A drag on a segment of the one selected wire moves that
//! segment square to itself, its neighbours stretching to follow. A sheet symbol, harness
//! connector or drawn box has a grip on each corner and edge, which resizes it (`sch.resize`);
//! a port has one at each end.

use super::{Shell, prefs, view, viewcmds};
use coppercraft_engine::Sel;
use coppercraft_engine::commands::Handle;
use coppercraft_engine::sch_snap;
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point, Rect, pt};
use coppercraft_model::sch;

/// The drag label of a held grip: `V:<item id>|<point index>`.
const TAG: &str = "V:";
/// The drag label of a held segment: `S:<wire id>|<segment index>`.
const SEG: &str = "S:";
/// The drag label of a held edge or corner: `R:<box id>|<index in Handle::ALL>`.
const BOX: &str = "R:";

impl Shell {
    fn grip_ids(&self) -> Vec<u64> {
        let si = self.sheet_index();
        self.session.selection.iter().filter_map(|s| match *s {
            Sel::Sheet { sheet, id } if Some(sheet) == si => Some(id),
            _ => None,
        }).collect()
    }

    /// The selected wires, buses and harnesses of the active sheet, with their vertices.
    fn grip_wires<'a>(&self, sheet: &'a sch::Sheet) -> Vec<(u64, &'a [Point])> {
        let ids = self.grip_ids();
        sheet.items.iter().filter(|i| ids.contains(&i.id.0)).filter_map(|i| match &i.kind {
            sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => Some((i.id.0, points.as_slice())),
            _ => None,
        }).collect()
    }

    /// A press at `start` on a point grip of a selected item: the drag label that holds it.
    pub(super) fn grip_at(&self, start: Point, tol: Coord) -> Option<String> {
        let sheet = self.session.project.sheets.get(self.sheet_index()?)?;
        let grip = view::grip_at(sheet, &self.grip_ids(), start, tol)?;
        let tag = if boxed(sheet, grip.id).is_some() { BOX } else { TAG };
        Some(format!("{tag}{}|{}", grip.id, grip.index))
    }

    /// Whether `sel` is a wire, bus or signal harness on its sheet.
    pub(super) fn is_line_sel(&self, sel: Sel) -> bool {
        let Sel::Sheet { sheet, id } = sel else { return false };
        self.session.project.sheets.get(sheet).is_some_and(|s| s.items.iter().any(|i| i.id.0 == id && matches!(i.kind, sch::Kind::Wire { .. } | sch::Kind::Bus { .. } | sch::Kind::SignalHarness { .. })))
    }

    /// A press at `start` on a segment of the one selected wire, bus or harness (off its grips):
    /// the drag label that holds that segment.
    pub(super) fn segment_at(&self, start: Point, tol: Coord) -> Option<String> {
        let sheet = self.session.project.sheets.get(self.sheet_index()?)?;
        let [(id, pts)] = self.grip_wires(sheet)[..] else { return None };
        if self.session.selection.len() != 1 {
            return None;
        }
        pts.windows(2).enumerate()
            .map(|(index, segment)| (index, coppercraft_model::geom::distance_to_segment(start, segment[0], segment[1])))
            .filter(|(_, distance)| *distance <= tol as f64)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| format!("{SEG}{id}|{index}"))
    }

    /// The pointer action for the drag label of a vertex grip or a segment.
    pub(super) fn wire_handle(&self, label: Option<&str>) -> Option<super::pointer::Action> {
        use super::pointer::Action;
        let label = label?;
        if label.starts_with(TAG) {
            return Some(Action::Corner);
        }
        if let Some((_, index)) = label.strip_prefix(BOX).and_then(held) {
            return Some(match Handle::ALL.get(index)?.0.axes() {
                (true, true) => Action::Corner,
                (true, false) => Action::Side(Point::ZERO, pt(0, 1)),
                (false, _) => Action::Side(Point::ZERO, pt(1, 0)),
            });
        }
        let (id, index) = held(label.strip_prefix(SEG)?)?;
        let sheet = self.session.project.sheets.get(self.sheet_index()?)?;
        let (_, points) = self.grip_wires(sheet).into_iter().find(|w| w.0 == id)?;
        Some(Action::Side(*points.get(index)?, *points.get(index + 1)?))
    }

    /// The item id and point index of the grip being dragged.
    pub(super) fn held_grip(&self) -> Option<(u64, usize)> {
        held(self.opts.drag_text.as_deref()?.strip_prefix(TAG)?)
    }

    /// The wire id and segment index of the segment being dragged.
    pub(super) fn held_segment(&self) -> Option<(u64, usize)> {
        held(self.opts.drag_text.as_deref()?.strip_prefix(SEG)?)
    }

    /// The box and the edge or corner of it being dragged.
    pub(super) fn held_handle(&self) -> Option<(u64, (Handle, &'static str))> {
        let (id, index) = held(self.opts.drag_text.as_deref()?.strip_prefix(BOX)?)?;
        Some((id, *Handle::ALL.get(index)?))
    }

    /// How far the held point goes for the cursor at `now`: onto a pin end, wire or port of
    /// something else in the electrical range when it is a wire, bus or harness, else onto the grid.
    pub(super) fn grip_delta(&self, start: Point, now: Point) -> Option<Point> {
        if self.held_segment().is_some() {
            return Some(sch_snap::snap(now - start, viewcmds::sheet_step()));
        }
        let sheet = self.session.project.sheets.get(self.sheet_index()?)?;
        if let Some((id, (handle, _))) = self.held_handle() {
            // The edge lands on the grid, wherever it was before.
            let d = sch_snap::snap(now, viewcmds::sheet_step()) - handle.at(boxed(sheet, id)?);
            let (x, y) = handle.axes();
            return Some(pt(if x { d.x } else { 0 }, if y { d.y } else { 0 }));
        }
        let (id, i) = self.held_grip()?;
        let item = sheet.items.iter().find(|item| item.id.0 == id)?;
        let points = view::vertex_points(&item.kind)?;
        let from = *points.get(i)?;
        let grid = viewcmds::sheet_step();
        let to = match &item.kind {
            sch::Kind::Wire { .. } | sch::Kind::Bus { .. } | sch::Kind::SignalHarness { .. } => sch_snap::electrical(sheet, now, prefs::elec_range(), grid, &[Id(id)]).map_or_else(|| sch_snap::snap(now, grid), |h| h.0),
            _ => sch_snap::snap(now, grid),
        };
        Some(to - from)
    }
}

/// The box of item `id` when it is one that resizes by its edges.
fn boxed(sheet: &sch::Sheet, id: u64) -> Option<Rect> {
    sheet.items.iter().find(|i| i.id.0 == id).and_then(|i| view::grip_frame(&i.kind))
}

fn held(l: &str) -> Option<(u64, usize)> {
    let (id, i) = l.split_once('|')?;
    Some((id.parse().ok()?, i.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const G: Coord = 2_540_000;

    #[test]
    fn dragging_a_selected_wires_vertex_moves_only_that_vertex_onto_the_grid() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).unwrap();
        let sheet = s.sheet_index().unwrap();
        let id = s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[0, 0], [10 * G, 0], [10 * G, 5 * G]]})).unwrap()["id"].as_u64().unwrap();
        // Not selected: no grip, so a press there is an ordinary drag.
        assert_eq!(s.grip_at(pt(10 * G, 0), G / 4), None);
        s.session.selection = vec![Sel::Sheet { sheet, id }];
        assert_eq!(s.grip_at(pt(10 * G, 0) + pt(1000, -1000), G / 4).as_deref(), Some(format!("V:{id}|1").as_str()));
        s.drag_begin(pt(10 * G, 0), G / 4);
        // 10 mil off a grid point: it lands on the grid point.
        s.drag_end(pt(12 * G + 254_000, 2 * G - 254_000));
        let pts = s.session.project.sheets[sheet].items.iter().find_map(|i| match &i.kind { sch::Kind::Wire { points, .. } if i.id.0 == id => Some(points.clone()), _ => None }).unwrap();
        assert_eq!(pts, vec![pt(0, 0), pt(12 * G, 2 * G), pt(10 * G, 5 * G)]);
        assert_eq!(s.opts.drag_text, None);
    }

    #[test]
    fn dragging_a_selected_polygons_vertex_moves_only_that_vertex_onto_the_grid() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).unwrap();
        let sheet = s.sheet_index().unwrap();
        let id = s.session.run("sch.place.drawing_tools.polygon", json!({"sheet": sheet, "points": [[0, 0], [10 * G, 0], [10 * G, 5 * G]]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.grip_at(pt(10 * G, 0), G / 4), None);
        s.session.selection = vec![Sel::Sheet { sheet, id }];
        assert_eq!(s.grip_at(pt(10 * G, 0) + pt(1000, -1000), G / 4).as_deref(), Some(format!("V:{id}|1").as_str()));
        s.drag_begin(pt(10 * G, 0), G / 4);
        s.drag_end(pt(12 * G + 254_000, 2 * G - 254_000));
        let pts = s.session.project.sheets[sheet].items.iter().find_map(|i| match &i.kind {
            sch::Kind::Shape(sch::Shape::Polygon { points, .. }) if i.id.0 == id => Some(points.clone()),
            _ => None,
        }).unwrap();
        assert_eq!(pts, vec![pt(0, 0), pt(12 * G, 2 * G), pt(10 * G, 5 * G)]);
        assert_eq!(s.opts.drag_text, None);
    }

    #[test]
    fn a_selected_sheet_symbol_resizes_by_its_handles_onto_the_grid() {
        use super::super::pointer::Action;
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).unwrap();
        let sheet = s.sheet_index().unwrap();
        let entries = json!([{"name": "OUT", "side": "right", "offset": 5 * G}, {"name": "IN", "side": "left", "offset": 2 * G}]);
        let id = s.session.run("sch.place.sheet_symbol", json!({"sheet": sheet, "name": "Power", "file": "Power.SchDoc", "at": [0, 0], "size": [20 * G, 10 * G], "entries": entries})).unwrap()["id"].as_u64().unwrap();
        s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[20 * G, -5 * G], [40 * G, -5 * G]]})).unwrap();
        let state = |s: &Shell| s.session.project.sheets[sheet].items.iter().filter_map(|i| match &i.kind {
            sch::Kind::SheetSymbol(x) => Some(vec![x.at, x.size]),
            sch::Kind::Wire { points, .. } => Some(points.clone()),
            _ => None,
        }).collect::<Vec<_>>();
        let before = state(&s);
        assert_eq!(s.grip_at(pt(20 * G, 0), G / 4), None, "not selected: an ordinary drag");
        s.session.selection = vec![Sel::Sheet { sheet, id }];
        assert_eq!(s.grip_at(pt(20 * G, -5 * G), G / 4), None, "the entry is left to be picked");
        assert_eq!(s.wire_handle(s.grip_at(pt(20 * G, 0), G / 4).as_deref()), Some(Action::Corner));
        assert!(matches!(s.wire_handle(s.grip_at(pt(10 * G, 0), G / 4).as_deref()), Some(Action::Side(..))));
        s.drag_begin(pt(20 * G, 0), G / 4);
        let to = pt(25 * G + 254_000, 3 * G - 254_000);
        let want = vec![vec![pt(0, 3 * G), pt(25 * G, 13 * G)], vec![pt(25 * G, -5 * G), pt(40 * G, -5 * G)]];
        s.drag_preview(to);
        assert_eq!(state(&s), before, "the preview edits nothing");
        s.drag_end(to);
        assert_eq!(state(&s), want);
        assert_eq!(s.session.selection, [Sel::Sheet { sheet, id }]);
        s.session.undo();
        assert_eq!(state(&s), before, "one undo puts it back");
    }

    #[test]
    fn a_selected_port_has_a_grip_at_each_end_and_a_sheet_symbol_eight() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).unwrap();
        let sheet = s.sheet_index().unwrap();
        let symbol = s.session.run("sch.place.sheet_symbol", json!({"sheet": sheet, "name": "Power", "file": "Power.SchDoc", "at": [50 * G, 0], "size": [20 * G, 10 * G]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(view::sheet_grips(&s.session.project.sheets[sheet], &[symbol]).len(), 8, "a sheet symbol keeps its eight grips");
        let mut ports = vec![];
        for vertical in [false, true] {
            let at = if vertical { pt(0, 20 * G) } else { Point::ZERO };
            let id = s.session.run("sch.place.port", json!({"sheet": sheet, "at": [at.x, at.y], "name": "SIG", "width": 8 * G, "vertical": vertical})).unwrap()["id"].as_u64().unwrap();
            let far = at + if vertical { pt(0, 8 * G) } else { pt(8 * G, 0) };
            let grips = view::sheet_grips(&s.session.project.sheets[sheet], &[id]);
            assert_eq!(grips.len(), 2, "a port has two grips");
            assert!(grips.iter().all(|g| g.at == at || g.at == far), "the grips sit at its ends: {grips:?}");
            assert!(grips.iter().any(|g| g.at == at) && grips.iter().any(|g| g.at == far));
            ports.push(id);
        }
        let id = ports[0];
        s.session.selection = vec![Sel::Sheet { sheet, id }];
        let before = s.session.project.sheets[sheet].items.iter().find(|i| i.id.0 == id).unwrap().kind.clone();
        s.drag_begin(pt(8 * G, 0), G / 4);
        let to = pt(12 * G + 254_000, 3 * G - 254_000);
        s.drag_preview(to);
        s.drag_end(to);
        let sch::Kind::Port(p) = s.session.project.sheets[sheet].items.iter().find(|i| i.id.0 == id).unwrap().kind.clone() else { panic!("not a port") };
        assert_eq!((p.at, p.width), (Point::ZERO, 12 * G));
        assert_eq!(s.session.selection, [Sel::Sheet { sheet, id }]);
        s.session.undo();
        assert_eq!(s.session.project.sheets[sheet].items.iter().find(|i| i.id.0 == id).unwrap().kind, before, "one undo puts it back");
    }

    #[test]
    fn a_fast_canvas_drag_uses_the_pointer_press_grip() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        let sheet = shell.sheet_index().unwrap();
        let original = [pt(0, 0), pt(10 * G, 0), pt(10 * G, 5 * G)];
        let id = shell.session.run("sch.place.wire", json!({
            "sheet": sheet, "points": original.map(|point| [point.x, point.y]),
        })).unwrap()["id"].as_u64().unwrap();
        shell.session.selection = vec![Sel::Sheet { sheet, id }];

        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let xf = view::Xf { screen: rect.center(), centre: egui::Pos2::ZERO, zoom: 0.1 };
        let from = xf.p(original[1]);
        let target = pt(13 * G, 2 * G);
        let to = xf.p(target);
        let mut frame = |events| {
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), events, ..Default::default() }, |ui| {
                let response = ui.interact(rect, egui::Id::unique("fast grip drag"), egui::Sense::click_and_drag());
                shell.tool_frame(&response, ui.painter(), xf);
            });
            output.textures_delta.clear();
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        };
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
        frame(vec![egui::Event::PointerMoved(to)]);
        frame(vec![button(to, false)]);
        let points = shell.session.project.sheets[sheet].items.iter().find_map(|item| match &item.kind {
            sch::Kind::Wire { points, .. } if item.id.0 == id => Some(points),
            _ => None,
        }).unwrap();
        assert_eq!(points.as_slice(), [original[0], target, original[2]]);
    }

    #[test]
    fn dragging_a_selected_wires_segment_moves_it_square_with_its_neighbours_on() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).unwrap();
        let sheet = s.sheet_index().unwrap();
        let id = s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[0, 0], [10 * G, 0], [10 * G, 10 * G], [20 * G, 10 * G]]})).unwrap()["id"].as_u64().unwrap();
        s.session.selection = vec![Sel::Sheet { sheet, id }];
        assert_eq!(s.segment_at(pt(10 * G, 5 * G), G / 4).as_deref(), Some(format!("S:{id}|1").as_str()));
        s.drag_begin(pt(10 * G, 5 * G), G / 4);
        // Across and a little down: the upright segment goes across only, onto the grid.
        s.drag_end(pt(13 * G + 254_000, 4 * G));
        let pts = s.session.project.sheets[sheet].items.iter().find_map(|i| match &i.kind { sch::Kind::Wire { points, .. } if i.id.0 == id => Some(points.clone()), _ => None }).unwrap();
        assert_eq!(pts, vec![pt(0, 0), pt(13 * G, 0), pt(13 * G, 10 * G), pt(20 * G, 10 * G)]);
    }
}
