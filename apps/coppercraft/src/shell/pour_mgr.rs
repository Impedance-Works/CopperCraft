//! Tools > Polygon Pours > Polygon Manager (T,G,M), as in Altium: every pour on the board in pour
//! order, with its net, layer and state (poured, out of date, empty or shelved). Tick rows to
//! repour, shelve, unshelve or select them; drag a row by its handle (or Move Up / Move Down) to
//! change the pour order, or press Smallest First. A new order repours nothing: the pours it reaches
//! go out of date.

use super::dialog::{Part, Popup, Size, button};
use super::Shell;
use crate::view;
use coppercraft_engine::commands::pour_manage::{labels, listing};
use coppercraft_model::{Id, pcb};
use egui::{Color32, Sense, Stroke, vec2};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::rc::Rc;

/// One pour as the manager shows it.
#[derive(Clone)]
pub struct Row {
    pub id: u64,
    pub name: String,
    pub net: Option<String>,
    pub layer: String,
    pub state: String,
    /// The pours above it that cover all of it, in words.
    blocked: Option<String>,
    /// The pours of other nets it lies wholly inside, in words.
    inside: Option<String>,
    islands: u64,
    area: f64,
}

#[derive(Default)]
pub struct PourMgr {
    /// Ticked rows, by pour id.
    checked: BTreeSet<u64>,
    /// The row dragged by its handle, and the row it would drop on.
    drag: Option<(usize, usize)>,
    /// The rows for (board, Session::edits, project generation): the out-of-date check is too
    /// slow for every frame.
    cache: Option<(usize, u64, u64, Vec<Row>)>,
    /// The pour order for the same board state, worked out with the status bar's background check.
    order: Option<((usize, u64, u64), Rc<Vec<Id>>)>,
}

impl PourMgr {
    pub(super) fn forget(&mut self) {
        self.cache = None;
        self.order = None;
    }

    /// Another project's pours: no row is ticked or dragged. Undo keeps the ticks.
    pub(super) fn untick(&mut self) {
        self.checked.clear();
        self.drag = None;
    }
}

impl Shell {
    /// The board's pours in pour order, worked out once for each board state. The status bar's
    /// check works it out in the background; while it is still going no order is worked out here,
    /// so a click in a panel never waits on it.
    pub(super) fn pour_order(&mut self, board: usize) -> Rc<Vec<Id>> {
        let key = (board, self.session.edits, self.session.project_generation());
        if let Some((k, ids)) = &self.align.pours.order
            && *k == key
        {
            return ids.clone();
        }
        let Some(b) = self.session.project.boards.get(board) else { return Rc::new(vec![]) };
        if let Some(ids) = self.stale_pours.order(b) {
            let ids = Rc::new(ids.to_vec());
            self.align.pours.order = Some((key, ids.clone()));
            return ids;
        }
        if self.stale_pours.pending(b) {
            return Rc::new(vec![]);
        }
        #[cfg(test)]
        self.stale_pours.order_work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ids = Rc::new(coppercraft_pour::pour_ids(b));
        self.align.pours.order = Some((key, ids.clone()));
        ids
    }

    /// The board's pours in pour order, then the shelved ones.
    pub(super) fn pour_rows(&mut self, board: usize) -> Vec<Row> {
        let (edits, generation) = (self.session.edits, self.session.project_generation());
        if let Some((b, e, g, rows)) = &self.align.pours.cache
            && (*b, *e, *g) == (board, edits, generation)
        {
            return rows.clone();
        }
        let Some(b) = self.session.project.boards.get(board) else { return vec![] };
        let copper = b.stack.copper_count().max(2);
        let layer = |v: &Value| match v {
            Value::String(s) if s == "top" => view::layer_name(pcb::Layer::Copper(0), copper),
            Value::String(s) if s == "bottom" => view::layer_name(pcb::Layer::Copper(copper as u8 - 1), copper),
            Value::Number(n) => view::layer_name(pcb::Layer::Copper(n.as_u64().unwrap_or(0) as u8), copper),
            v => v.as_str().unwrap_or_default().to_string(),
        };
        let words = |v: &Value| v.as_array().map(|by| labels(b, &by.iter().filter_map(|i| i.as_u64().map(Id)).collect::<Vec<_>>()));
        let rows: Vec<Row> = listing(b)
            .iter()
            .map(|v| Row {
                id: v["id"].as_u64().unwrap_or(0),
                name: v["name"].as_str().unwrap_or("").to_string(),
                net: v["net"].as_str().map(str::to_string),
                layer: layer(&v["layer"]),
                state: v["state"].as_str().unwrap_or("").to_string(),
                blocked: words(&v["blocked_by"]),
                inside: words(&v["inside"]),
                islands: v["islands"].as_u64().unwrap_or(0),
                area: v["area_mm2"].as_f64().unwrap_or(0.0),
            })
            .collect();
        self.align.pours.cache = Some((board, edits, generation, rows.clone()));
        rows
    }

    /// Move the pour in row `from` to row `to` of the pour order, in one undo step.
    pub(super) fn pour_move(&mut self, board: usize, from: usize, to: usize) {
        // Worked out here when the background check is still going: a move is never dropped.
        let Some(b) = self.session.project.boards.get(board) else { return };
        let mut ids: Vec<u64> = self.stale_pours.order(b).map_or_else(|| coppercraft_pour::pour_ids(b), <[Id]>::to_vec).iter().map(|i| i.0).collect();
        if from == to || from >= ids.len() || to >= ids.len() {
            return;
        }
        let id = ids.remove(from);
        ids.insert(to, id);
        self.engine_start("pcb.pour.reorder", json!({"board": board, "ids": ids}));
    }

    /// Tick or untick pour `id`.
    #[cfg(test)]
    pub(super) fn pour_tick(&mut self, id: u64, on: bool) {
        let c = &mut self.align.pours.checked;
        if on { c.insert(id) } else { c.remove(&id) };
    }

    /// A manager button on the ticked rows: "repour", "repour_all", "shelve", "restore", "select",
    /// "smallest", "up" or "down".
    pub(super) fn pour_act(&mut self, board: usize, what: &str) {
        let rows = self.pour_rows(board);
        let ticked = |shelved: bool| -> Vec<u64> { rows.iter().filter(|r| self.align.pours.checked.contains(&r.id) && (r.state == "shelved") == shelved).map(|r| r.id).collect() };
        let (on, off) = (ticked(false), ticked(true));
        match what {
            "repour" if !on.is_empty() => {
                self.engine_start("pcb.pour.repour", json!({"board": board, "ids": on}));
            }
            "repour_all" => {
                self.engine_start("pcb.pour.repour", json!({"board": board}));
            }
            "smallest" => {
                self.engine_start("pcb.pour.smallest_first", json!({"board": board}));
            }
            "shelve" if !on.is_empty() => {
                self.engine_start("pcb.tools.polygon_pours.shelve_selected", json!({"board": board, "ids": on}));
            }
            "restore" if !off.is_empty() => {
                self.engine_start("pcb.tools.polygon_pours.restore_selected", json!({"board": board, "ids": off}));
            }
            "select" if !on.is_empty() => {
                let items: Vec<Value> = on.iter().map(|id| json!({"in": "board", "board": board, "id": id})).collect();
                let _ = self.session.run("edit.select", json!({"items": items}));
            }
            "up" | "down" if on.len() == 1 => {
                let Some(i) = rows.iter().position(|r| r.id == on[0]) else { return };
                let to = if what == "up" { i.checked_sub(1) } else { Some(i + 1) };
                if let Some(to) = to {
                    self.pour_move(board, i, to);
                }
            }
            _ => {}
        }
    }

    /// The manager window, while it is open.
    pub(super) fn pour_manager(&mut self, ctx: &egui::Context) {
        if !self.areas.manager {
            return;
        }
        let Some(board) = self.board_index() else { return };
        let rows = self.pour_rows(board);
        let poured = rows.iter().filter(|r| r.state != "shelved").count();
        let mut st = std::mem::take(&mut self.align.pours);
        st.checked.retain(|id| rows.iter().any(|r| r.id == *id));
        let (mut close, mut act, mut mv): (bool, Option<&'static str>, Option<(usize, usize)>) = (false, None, None);
        let shown = Popup { id: "pour_manager", title: "Polygon Pour Manager", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                if rows.is_empty() {
                    ui.label("No polygon pours on this board. Place one with Place > Polygon Pour.");
                    return;
                }
                ui.weak("Pours fill from the top of the list down: where two overlap, the higher one takes the copper. A pour inside one of another net always fills before it. Drag a row by its handle to change the order, then repour.");
                ui.add_space(4.0);
                let mut handles: Vec<egui::Rect> = vec![];
                let grid = egui::Grid::new("pour_grid").striped(true).num_columns(9).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
                    for h in ["", "", "Order", "Name", "Net", "Layer", "State", "Islands", "Area"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for (i, r) in rows.iter().enumerate() {
                        let mut on = st.checked.contains(&r.id);
                        let tick = ui.checkbox(&mut on, "");
                        if tick.changed() {
                            if on { st.checked.insert(r.id) } else { st.checked.remove(&r.id) };
                        }
                        // The theme's box matches the row stripes: outline it so it shows on every row.
                        let w = ui.spacing().icon_width;
                        let bx = egui::Rect::from_center_size(egui::pos2(tick.rect.left() + w / 2.0, tick.rect.center().y), vec2(w, w));
                        ui.painter().rect_stroke(bx, 2.0, Stroke::new(1.0, ui.visuals().weak_text_color()), egui::StrokeKind::Inside);
                        if i < poured {
                            let (rect, h) = ui.allocate_exact_size(vec2(14.0, 16.0), Sense::drag());
                            let c = if h.hovered() || st.drag.is_some_and(|d| d.0 == i) { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
                            for k in 0..3 {
                                let y = rect.center().y + (k as f32 - 1.0) * 4.0;
                                ui.painter().hline(rect.x_range().shrink(2.0), y, Stroke::new(1.5, c));
                            }
                            if h.drag_started() {
                                st.drag = Some((i, i));
                            }
                            h.on_hover_cursor(egui::CursorIcon::Grab);
                            handles.push(rect);
                            ui.label((i + 1).to_string());
                        } else {
                            ui.label("");
                            ui.label("-");
                        }
                        ui.label(&r.name);
                        ui.horizontal(|ui| {
                            let (sw, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                            match &r.net {
                                Some(n) => ui.painter().rect_filled(sw, 2.0, super::via_pick::net_colour(n)),
                                None => ui.painter().rect_stroke(sw, 2.0, Stroke::new(1.0, Color32::GRAY), egui::StrokeKind::Inside),
                            };
                            ui.label(r.net.as_deref().unwrap_or("No Net"));
                        });
                        ui.label(&r.layer);
                        let colour = match r.state.as_str() {
                            "out of date" => ui.visuals().warn_fg_color,
                            "empty" => ui.visuals().error_fg_color,
                            "shelved" => ui.visuals().weak_text_color(),
                            _ => ui.visuals().text_color(),
                        };
                        match (&r.blocked, &r.inside) {
                            (Some(by), _) => ui.colored_label(ui.visuals().warn_fg_color, format!("covered by {by}")).on_hover_text("It can never fill here: move it above the pours that cover it, or press Smallest First"),
                            (None, Some(by)) => ui.colored_label(colour, format!("{}, inside {by}", r.state)).on_hover_text(format!("It lies wholly inside {by}, so it always fills first: the order between them does nothing")),
                            (None, None) => ui.colored_label(colour, &r.state),
                        };
                        ui.label(r.islands.to_string());
                        ui.label(format!("{:.1} mm²", r.area));
                        ui.end_row();
                    }
                });
                // A drag shows where the row would land; letting go moves it there.
                if st.drag.is_some_and(|d| d.0 >= handles.len()) {
                    st.drag = None;
                }
                if let Some((from, _)) = st.drag {
                    let y = ui.input(|i| i.pointer.interact_pos()).map_or(handles[from].center().y, |p| p.y);
                    let to = (0..handles.len()).min_by(|a, b| (handles[*a].center().y - y).abs().total_cmp(&(handles[*b].center().y - y).abs())).unwrap_or(from);
                    st.drag = Some((from, to));
                    if to != from {
                        let r = handles[to];
                        let line = if to > from { r.bottom() + 3.0 } else { r.top() - 3.0 };
                        ui.painter().hline(grid.response.rect.x_range(), line, Stroke::new(2.0, ui.visuals().selection.stroke.color));
                    }
                    if !ui.input(|i| i.pointer.any_down()) {
                        mv = Some((from, to));
                        st.drag = None;
                    }
                }
                ui.separator();
                let (on, off) = rows.iter().filter(|r| st.checked.contains(&r.id)).fold((0, 0), |(a, b), r| if r.state == "shelved" { (a, b + 1) } else { (a + 1, b) });
                act = pour_actions(ui, on, off, poured);
            }
            Part::Buttons => {
                close = button(ui, "Close").clicked();
            }
            Part::Status => {
                if !rows.is_empty() {
                    let stale = rows.iter().filter(|r| r.state == "out of date").count();
                    ui.label(format!("{} pours, {} out of date, {} shelved", rows.len(), stale, rows.len() - poured));
                }
            }
        });
        self.align.pours = st;
        self.areas.manager = !shown.close && !close;
        if let Some((from, to)) = mv {
            self.pour_move(board, from, to);
        }
        if let Some(a) = act {
            self.pour_act(board, a);
        }
    }
}

/// The buttons under the list, for `on` ticked pours, `off` ticked shelved ones and `poured` in all; the one pressed.
fn pour_actions(ui: &mut egui::Ui, on: usize, off: usize, poured: usize) -> Option<&'static str> {
    let mut act = None;
    ui.horizontal_wrapped(|ui| {
        for (label, what, enabled) in [
            ("Move Up", "up", on == 1 && off == 0),
            ("Move Down", "down", on == 1 && off == 0),
            ("Smallest First", "smallest", poured > 1),
            ("Repour Selected", "repour", on > 0),
            ("Repour All", "repour_all", poured > 0),
            ("Shelve Selected", "shelve", on > 0),
            ("Unshelve Selected", "restore", off > 0),
            ("Select on Board", "select", on > 0),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                act = Some(what);
            }
        }
    });
    act
}

#[cfg(test)]
mod tests {
    use super::super::{DocKind, Shell};
    use serde_json::json;

    fn names(s: &mut Shell) -> Vec<(String, String)> {
        s.pour_rows(0).into_iter().map(|r| (r.net.unwrap_or_default(), r.state)).collect()
    }

    #[test]
    fn the_manager_reorders_shelves_and_restores_pours() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.dispatch("pcb.tools.polygon_pours.polygon_manager");
        assert!(s.areas.manager, "T,G,M opens the manager");
        // The menu underlines E in Unshelve All Polygons, as its shortcut T,G,E says.
        let tools = s.ui.pcb_menus.iter().find(|m| m.label == "Tools").unwrap();
        let pours = tools.children.iter().find(|m| m.label == "Polygon Pours").unwrap();
        let unshelve = pours.children.iter().find(|m| m.label == "Unshelve All Polygons").unwrap();
        assert_eq!(unshelve.attr("path"), Some("T,G,E"));
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        for (net, x0, x1) in [("PA", "2mm", "20mm"), ("PB", "10mm", "28mm")] {
            s.session.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": "top", "points": [[x0, "2mm"], [x1, "2mm"], [x1, "18mm"], [x0, "18mm"]], "settings": {"remove_islands": false}})).unwrap();
        }
        let p = |n: &str, st: &str| (n.to_string(), st.to_string());
        assert_eq!(names(&mut s), [p("PB", "poured"), p("PA", "out of date")]);
        s.pour_act(0, "repour_all");

        // Dragging PA above PB is one engine step that pours nothing, undone in one.
        let fills = coppercraft_pour::fills_poured();
        s.pour_move(0, 1, 0);
        assert_eq!(names(&mut s), [p("PA", "out of date"), p("PB", "out of date")]);
        assert_eq!(coppercraft_pour::fills_poured(), fills);
        s.session.undo().unwrap();
        assert_eq!(names(&mut s), [p("PB", "poured"), p("PA", "poured")]);

        // Tick PB: Move Down, then shelve it and bring it back.
        let pb = s.pour_rows(0)[0].id;
        s.pour_tick(pb, true);
        s.pour_act(0, "down");
        s.pour_act(0, "repour_all");
        assert_eq!(names(&mut s), [p("PA", "poured"), p("PB", "poured")]);
        s.pour_act(0, "shelve");
        assert_eq!(names(&mut s), [p("PA", "poured"), p("PB", "shelved")]);
        s.pour_act(0, "restore");
        assert_eq!(names(&mut s).len(), 2);
        assert!(names(&mut s).iter().all(|(_, st)| st == "poured"));
    }

    #[test]
    fn smallest_first_puts_a_covered_pour_on_top() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        // GND and VIN side by side, VCC across both, and SIG inside GND.
        for (net, [x0, y0, x1, y1], order) in [("GND", ["1mm", "1mm", "8mm", "19mm"], 0), ("VIN", ["8mm", "1mm", "19mm", "19mm"], 1), ("VCC", ["5mm", "5mm", "10mm", "10mm"], 2), ("SIG", ["2mm", "12mm", "4mm", "15mm"], 3)] {
            s.session.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": "top", "order": order, "points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]], "settings": {"remove_islands": false}})).unwrap();
        }
        let rows = s.pour_rows(0);
        assert_eq!(rows.iter().map(|r| (r.net.as_deref().unwrap(), r.blocked.as_deref(), r.inside.as_deref())).collect::<Vec<_>>(), [("SIG", None, Some("GND")), ("GND", None, None), ("VIN", None, None), ("VCC", Some("GND and VIN"), None)]);
        s.pour_act(0, "smallest");
        let rows = s.pour_rows(0);
        assert_eq!(rows.iter().map(|r| (r.net.as_deref().unwrap(), r.blocked.as_deref())).collect::<Vec<_>>(), [("SIG", None), ("VCC", None), ("GND", None), ("VIN", None)]);
    }

    /// Shelve and unshelve the same pours over and over, from the menu or the manager, with an
    /// undo and redo of each step: every round finds them, and fills them the same.
    #[test]
    fn pours_shelve_and_unshelve_any_number_of_times_from_the_menu_and_the_manager() {
        use coppercraft_engine::Sel;
        let pours = |s: &Shell| -> Vec<(u64, String)> { s.session.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pour(_))).map(|i| (i.id.0, serde_json::to_string(&**i).unwrap())).collect() };
        for (off, on) in [("shelve_selected", "restore_selected"), ("shelve_selected", "restore_all_polygons"), ("shelve_all_polygons", "restore_all_polygons"), ("shelve", "restore")] {
            for undo in [false, true] {
                let mut s = Shell::new(&egui::Context::default(), None);
                s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
                s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
                for (net, x0, x1) in [("PA", "2mm", "20mm"), ("PB", "10mm", "28mm")] {
                    s.session.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": "top", "points": [[x0, "2mm"], [x1, "2mm"], [x1, "18mm"], [x0, "18mm"]], "settings": {"remove_islands": false}})).unwrap();
                }
                // Two pours of one place in the order: the one drawn first fills first.
                for i in &mut s.session.project.boards[0].items {
                    if let coppercraft_model::pcb::Kind::Pour(p) = &mut i.kind { p.order = 0 }
                }
                s.session.run("pcb.pour.repour", json!({"board": 0})).unwrap();
                let first = pours(&s);
                s.session.selection = vec![Sel::Board { board: 0, id: first[0].0 }];
                s.pour_tick(first[0].0, true);
                let act = |s: &mut Shell, what: &str| if off == "shelve" { s.pour_act(0, what) } else { s.dispatch(&format!("pcb.tools.polygon_pours.{what}")) };
                let left = if off.ends_with("polygons") { 0 } else { 1 };
                for round in 1..=4 {
                    for (what, count) in [(off, left), (on, 2)] {
                        act(&mut s, what);
                        if undo {
                            s.dispatch("edit.undo");
                            assert_eq!(pours(&s).len(), left + 2 - count, "round {round}: {what} undone");
                            // The step again: a shelving taken back leaves the pour selected.
                            if round % 2 == 0 { s.dispatch("edit.redo") } else { act(&mut s, what) }
                        }
                        assert_eq!(pours(&s).len(), count, "round {round}: {what}: {:?}", s.messages.last());
                        assert_eq!(s.pour_rows(0).iter().filter(|r| r.state != "shelved").count(), count, "round {round}: {what}");
                    }
                    assert_eq!(pours(&s), first, "round {round} of {off}: other fills, or in another place");
                }
            }
        }
    }

    #[test]
    fn a_new_project_starts_with_no_pours_ticked() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.session.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "top", "points": [["2mm", "2mm"], ["20mm", "2mm"], ["20mm", "18mm"], ["2mm", "18mm"]], "settings": {"remove_islands": false}})).unwrap();
        let id = s.pour_rows(0)[0].id;
        s.pour_tick(id, true);
        s.align.pours.drag = Some((0, 0));
        s.new_project();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.session.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "top", "points": [["2mm", "2mm"], ["20mm", "2mm"], ["20mm", "18mm"], ["2mm", "18mm"]], "settings": {"remove_islands": false}})).unwrap();
        assert_eq!(s.pour_rows(0)[0].id, id, "the new project gives its pour the same id");
        assert!(!s.align.pours.checked.contains(&id), "nothing is ticked in the new project");
        assert!(s.align.pours.drag.is_none(), "no row is being dragged");
    }

    #[test]
    fn a_pour_command_with_nothing_selected_says_so() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        for (what, says) in [("shelve_selected", "no polygon pour is selected"), ("restore_selected", "no polygon pours are shelved"), ("restore_all_polygons", "no polygon pours are shelved")] {
            s.dispatch(&format!("pcb.tools.polygon_pours.{what}"));
            assert!(s.messages.last().is_some_and(|m| m.contains(says)), "{what}: {:?}", s.messages.last());
        }
    }

    #[test]
    fn a_pour_started_on_copper_takes_its_net() {
        use super::super::tools::Click;
        use coppercraft_model::{geom::Point, pcb};
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "10mm"], ["25mm", "10mm"]], "width": "0.5mm", "net": "GND"})).unwrap();
        s.dispatch("pcb.place.polygon_pour");
        assert_eq!(s.opts.pour_net, None, "no net until the first click");
        let mm = |x: i64, y: i64| Point { x: x * 1_000_000, y: y * 1_000_000 };
        for p in [mm(10, 10), mm(26, 4), mm(26, 16), mm(10, 10)] {
            s.tool_click(p, Click::Left, 100_000);
        }
        assert_eq!(s.opts.pour_net.as_deref(), Some("GND"));
        let b = &s.session.project.boards[0];
        let gnd = b.net("GND");
        let pour = b.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pour(p) => Some(p), _ => None }).expect("the pour was drawn");
        assert!(pour.net == gnd && !pour.fill.is_empty(), "a GND pour with copper: {:?}", pour.net);
        assert_eq!(b.nets.iter().filter(|n| n.name == "GND").count(), 1, "no second GND");
    }
}
