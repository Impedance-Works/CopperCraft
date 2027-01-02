//! Properties for Interactive Routing: width, via, layer, conflict mode, corner style and whether a
//! new route replaces the old one.

use super::panels::with_unit;
use super::prop_rows as rows;
use super::tools::Tool;
use super::{Shell, prefs, tool_rows};
use crate::view;
use coppercraft_engine::line_up::Hold;
use coppercraft_keymap::Context;
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb;
use egui::{Align2, Color32, CursorIcon, FontId, Layout, Rect, Role as WidgetType, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;

#[derive(Clone, Copy)]
enum Icon {
    Walk,
    Push,
    Hug,
    Stop,
    Ignore,
    D45,
    Arc45,
    D90,
    Arc90,
    Any,
}

const MODE_TILES: [(&str, Icon); 5] = [("Around", Icon::Walk), ("Push", Icon::Push), ("Hug", Icon::Hug), ("Stop", Icon::Stop), ("Ignore", Icon::Ignore)];
const CORNER_TILES: [(&str, Icon); 5] = [("45°", Icon::D45), ("45° arc", Icon::Arc45), ("90°", Icon::D90), ("90° arc", Icon::Arc90), ("Any", Icon::Any)];
const HOLD_TILES: [(&str, Icon); 3] = [("45°", Icon::D45), ("90°", Icon::D90), ("Any", Icon::Any)];

fn with_key(tip: &str, chord: Option<&str>) -> String {
    match chord {
        Some(chord) => format!("{tip} ({chord})"),
        None => tip.to_string(),
    }
}

fn keycap_text(chord: &str) -> String {
    if chord.len() > 1 { chord.replace([',', '+'], " ") } else { chord.to_string() }
}

fn keycap_size(ui: &Ui, chord: &str) -> egui::Vec2 {
    let t = Tokens::get();
    ui.painter().layout_no_wrap(keycap_text(chord), FontId::monospace(t.font_small), t.form_ink).size() + vec2(12.0, 4.0)
}

fn keycap(ui: &mut Ui, chord: &str, size: egui::Vec2) {
    let t = Tokens::get();
    let galley = ui.painter().layout_no_wrap(keycap_text(chord), FontId::monospace(t.font_small), t.form_ink);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(r, t.radius_sm, ui.visuals().extreme_bg_color, ui.visuals().widgets.noninteractive.bg_stroke, StrokeKind::Inside);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, t.form_ink);
}

fn caption(ui: &mut Ui, text: &str, chord: Option<&str>) {
    let Some(chord) = chord else {
        rows::heading(ui, text);
        return;
    };
    let size = keycap_size(ui, chord);
    let text_w = ui.painter().layout_no_wrap(text.into(), FontId::proportional(rows::text_size(ui)), Tokens::get().text_dim).size().x;
    if ui.available_width() < text_w + 12.0 + size.x {
        rows::heading(ui, text);
        return;
    }
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            keycap(ui, chord, size);
            ui.with_layout(Layout::left_to_right(egui::Align::Center), |ui| rows::heading(ui, text));
        });
    });
}

fn toggle_with_key(ui: &mut Ui, label: &str, tip: &str, on: bool, chord: Option<&str>) -> Option<bool> {
    let Some(chord) = chord else { return rows::toggle(ui, label, tip, on) };
    let size = keycap_size(ui, chord);
    let t = Tokens::get();
    let label_w = ui.painter().layout_no_wrap(label.into(), FontId::proportional(rows::text_size(ui)), t.text).size().x;
    let room = label_w + 10.0 + 36.0 + 16.0 + size.x;
    if ui.available_width() < room {
        return rows::toggle(ui, label, tip, on);
    }
    let mut changed = None;
    ui.horizontal(|ui| {
        let width = ui.available_width() - size.x - ui.spacing().item_spacing.x;
        ui.scope(|ui| {
            ui.set_max_width(width);
            changed = rows::toggle(ui, label, tip, on);
        });
        keycap(ui, chord, size);
    });
    changed
}

fn tile(ui: &mut Ui, width: f32, name: &str, selected: bool, tip: &str, paint: impl FnOnce(&egui::Painter, Rect)) -> bool {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(vec2(width, 52.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, selected, name));
    let (fill, edge) = if selected { (t.accent_soft, t.accent) } else { (t.control_fill, t.control_border) };
    ui.painter().rect(rect, 6.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    paint(ui.painter(), Rect::from_center_size(pos2(rect.center().x, rect.top() + 19.0), vec2(44.0, 30.0)));
    ui.painter().text(pos2(rect.center().x, rect.bottom() - 10.0), Align2::CENTER_CENTER, name, FontId::proportional(rows::text_size(ui) - 1.0), t.text);
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked()
}

fn tile_row(ui: &mut Ui, tiles: &[(&str, Icon)], selected: usize, tips: &[String], copper: Color32) -> Option<usize> {
    let mut picked = None;
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - gap * (tiles.len() as f32 - 1.0)) / tiles.len() as f32).floor();
        for (i, &(name, icon)) in tiles.iter().enumerate() {
            if tile(ui, width, name, selected == i, &tips[i], |p, r| paint_icon(p, r, icon, copper)) {
                picked = Some(i);
            }
        }
    });
    picked
}

fn paint_icon(p: &egui::Painter, r: Rect, icon: Icon, copper: Color32) {
    let at = |x: f32, y: f32| r.min + vec2(x, y);
    let stroke = Stroke::new(3.0, copper);
    let grey = Tokens::get().text_dim;
    let path = |p: &egui::Painter, pts: &[(f32, f32)]| {
        p.add(egui::Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect::<Vec<_>>(), stroke));
    };
    let dot = |p: &egui::Painter, x: f32, y: f32| {
        p.circle_filled(at(x, y), 5.0, grey);
    };
    let curve = |p: &egui::Painter, a: (f32, f32), c: (f32, f32), b: (f32, f32)| {
        p.add(egui::epaint::QuadraticBezierShape::from_points_stroke([at(a.0, a.1), at(c.0, c.1), at(b.0, b.1)], false, Color32::TRANSPARENT, stroke));
    };
    match icon {
        Icon::Walk => {
            path(p, &[(4.0, 15.0), (9.0, 15.0), (15.0, 5.0), (29.0, 5.0), (35.0, 15.0), (40.0, 15.0)]);
            dot(p, 22.0, 15.0);
        }
        Icon::Push => {
            path(p, &[(4.0, 10.0), (40.0, 10.0)]);
            dot(p, 22.0, 23.0);
            let arrow = Stroke::new(1.5, grey);
            p.line_segment([at(31.0, 18.0), at(31.0, 25.0)], arrow);
            p.add(egui::Shape::line(vec![at(28.5, 22.5), at(31.0, 25.0), at(33.5, 22.5)], arrow));
        }
        Icon::Hug => {
            path(p, &[(4.0, 13.0), (9.0, 13.0), (14.0, 4.0), (22.0, 4.0), (27.0, 13.0), (40.0, 13.0)]);
            dot(p, 18.0, 14.0);
            dot(p, 34.0, 24.0);
        }
        Icon::Stop => {
            path(p, &[(4.0, 15.0), (11.0, 15.0)]);
            for x in [30.0, 34.0, 38.0] {
                p.line_segment([at(x, 15.0), at(x + 2.0, 15.0)], Stroke::new(3.0, grey));
            }
            dot(p, 22.0, 15.0);
        }
        Icon::Ignore => {
            path(p, &[(4.0, 15.0), (40.0, 15.0)]);
            dot(p, 22.0, 15.0);
        }
        Icon::D45 => path(p, &[(5.0, 25.0), (18.0, 25.0), (32.0, 11.0), (32.0, 4.0)]),
        Icon::Arc45 => {
            path(p, &[(5.0, 25.0), (14.0, 25.0)]);
            curve(p, (14.0, 25.0), (18.0, 25.0), (22.0, 21.0));
            path(p, &[(22.0, 21.0), (28.0, 15.0)]);
            curve(p, (28.0, 15.0), (32.0, 11.0), (32.0, 7.0));
            path(p, &[(32.0, 7.0), (32.0, 4.0)]);
        }
        Icon::D90 => path(p, &[(5.0, 25.0), (32.0, 25.0), (32.0, 4.0)]),
        Icon::Arc90 => {
            path(p, &[(5.0, 25.0), (24.0, 25.0)]);
            curve(p, (24.0, 25.0), (32.0, 25.0), (32.0, 17.0));
            path(p, &[(32.0, 17.0), (32.0, 4.0)]);
        }
        Icon::Any => path(p, &[(5.0, 25.0), (22.0, 18.0), (36.0, 4.0)]),
    }
}

impl Shell {
    fn route_under(&self) -> String {
        let Some(l) = &self.live else { return "Click a pad or track to start".into() };
        let (now, names) = self.route_layers();
        let layer = names.iter().find(|(n, _)| Some(*n) == now).map_or("", |(_, name)| *name);
        let net = l.route().net().and_then(|n| self.be_board()?.net_name(n)).unwrap_or("No net");
        format!("{net}, {layer}")
    }

    fn route_size_props(&mut self, ui: &mut Ui) {
        let width_key = self.keys.shortcut("pcb.route.choose_width", Context::Pcb);
        let mm = self.units_mm;
        let sizes = self.size_rows(false);
        let shown = tool_rows::shown_length(&self.opts.width, mm);
        let mut typed = None;
        let mut picked = None;
        rows::row(ui, "Width", &with_key("Track width", width_key.as_deref()), |ui| {
            let width = if sizes.is_some() { (ui.available_width() - 42.0).max(60.0) } else { ui.available_width() };
            if let Some(text) = rows::field(ui, "route_width", width, rows::Shown { value: &shown, hint: "", unit: "" }) {
                typed = Some(text);
            }
            if let Some((now, list)) = &sizes {
                let sel = list.iter().position(|(s, _)| s == now);
                rows::dropdown(ui, 32.0, "", |ui| {
                    if let Some(i) = super::size_pick::size_list(ui, list, sel, mm) {
                        picked = Some(list[i].0);
                    }
                });
            }
        });
        if let Some(text) = typed {
            self.opts.width = with_unit(&text, mm);
            self.route_width_typed();
        }
        if let Some(size) = picked {
            self.route_width_picked(size);
        }
        self.route_via_props(ui, self.opts.route_via);
        self.route_layer_props(ui, "The copper layer the track is on");
    }

    /// The via size of the track or pair under way, or the one `chosen` for the next.
    pub(super) fn route_via_props(&mut self, ui: &mut Ui, chosen: Option<(Coord, Coord)>) {
        let (via_key, mm) = (self.keys.shortcut("pcb.route.choose_via_size", Context::Pcb), self.units_mm);
        let via = self.size_rows(true);
        let mut via_picked = None;
        rows::row(ui, "Via", &with_key("Via diameter and hole", via_key.as_deref()), |ui| {
            if let Some((now, list)) = &via {
                let sel = list.iter().position(|(s, _)| s == now);
                rows::dropdown(ui, ui.available_width(), &now.text(mm), |ui| {
                    if let Some(i) = super::size_pick::size_list(ui, list, sel, mm) {
                        via_picked = Some(list[i].0);
                    }
                });
            } else if let Some(v) = chosen {
                ui.weak(super::size_pick::via_text(v, mm));
            } else {
                ui.weak("Board rule");
            }
        });
        if let Some(size) = via_picked {
            self.route_via_picked(size);
        }
    }

    /// The copper layer routed on.
    pub(super) fn route_layer_props(&mut self, ui: &mut Ui, tip: &str) {
        let layer_key = self.keys.shortcut("pcb.layer.next_signal", Context::Pcb);
        let (now, layers) = self.route_layers();
        let layer_name = layers.iter().find(|(n, _)| Some(*n) == now).map_or("", |(_, name)| *name);
        let copper = self.copper_count();
        let mut layer_picked = None;
        rows::row(ui, "Layer", &with_key(tip, layer_key.as_deref()), |ui| {
            rows::dropdown(ui, ui.available_width(), layer_name, |ui| {
                for (n, name) in &layers {
                    let on = Some(*n) == now;
                    let r = ui
                        .horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                            ui.painter().rect_filled(rect, 2.0, view::layer_color(pcb::Layer::Copper(*n), copper));
                            ui.selectable_label(on, *name)
                        })
                        .inner;
                    if r.clicked() && !on {
                        layer_picked = Some(*n);
                    }
                }
            });
        });
        if let Some(n) = layer_picked {
            self.route_layer_picked(n);
        }
    }

    /// The corner style drawn outlines keep (pours, board shape and area tools): 45, 90 or any.
    pub(super) fn hold_props(&mut self, ui: &mut Ui) {
        let key = self.keys.shortcut("edit.cycle_corner_mode", Context::Pcb);
        let holds = [Hold::Eighths, Hold::Quarters, Hold::Any];
        let at = holds.iter().position(|h| *h == self.corner_hold()).unwrap_or(0);
        let tips: Vec<String> = holds.iter().map(|h| with_key(h.name(), key.as_deref())).collect();
        let copper = self.layers.get(self.active_layer).map_or(view::palette().selected(), |l| l.color);
        caption(ui, "Corners", key.as_deref());
        if let Some(i) = tile_row(ui, &HOLD_TILES, at, &tips, copper) {
            self.set_corner_hold(holds[i]);
        }
    }

    /// What happens at obstacles, and how corners are made.
    pub(super) fn route_style_props(&mut self, ui: &mut Ui) {
        let mode_key = self.keys.shortcut("pcb.route.cycle_conflict_mode", Context::Pcb);
        let corner_key = self.keys.shortcut("edit.cycle_corner_mode", Context::Pcb);
        let space_key = self.keys.shortcut("edit.rotate", Context::Pcb);
        let (layer, _) = self.route_layers();
        let copper = view::layer_color(pcb::Layer::Copper(layer.unwrap_or(0)), self.copper_count());
        caption(ui, "Obstacles", mode_key.as_deref());
        let mode_tips: Vec<String> = (0..MODE_TILES.len()).map(|i| with_key(super::live_route::MODES[i].2, mode_key.as_deref())).collect();
        let mode = self.opts.route_mode as usize % MODE_TILES.len();
        if let Some(i) = tile_row(ui, &MODE_TILES, mode, &mode_tips, copper) {
            self.set_route_mode(i as u8);
        }
        caption(ui, "Corners", corner_key.as_deref());
        let corner_tips: Vec<String> = (0..CORNER_TILES.len()).map(|i| with_key(super::boardtools::CORNERS[i], corner_key.as_deref())).collect();
        let corner = self.opts.corner as usize % CORNER_TILES.len();
        if let Some(i) = tile_row(ui, &CORNER_TILES, corner, &corner_tips, copper) {
            self.set_route_corner(i as u8);
        }
        let corner = self.opts.corner as usize % CORNER_TILES.len();
        if corner != 4 {
            let tip = with_key("Which leg of a corner comes first", space_key.as_deref());
            let (first, second, first_tip, second_tip) = if corner >= 2 {
                ("Across", "Up/down", "Across first", "Up/down first")
            } else {
                ("Diagonal", "Straight", "Diagonal first", "Straight first")
            };
            let first_tip = with_key(first_tip, space_key.as_deref());
            let second_tip = with_key(second_tip, space_key.as_deref());
            let flip = self.opts.route_flip;
            let mut changed = false;
            rows::row(ui, "First leg", &tip, |ui| {
                changed = rows::segmented(ui, ui.available_width(), flip, &[(false, first, first_tip.as_str()), (true, second, second_tip.as_str())]).is_some();
            });
            if changed {
                self.route_flip();
            }
        }
    }

    fn route_replace_props(&mut self, ui: &mut Ui) {
        let key = self.keys.shortcut("pcb.route.replace_old", Context::Pcb);
        let tip = with_key("A new route between two places that are already joined takes the old one away. Off keeps both", key.as_deref());
        if toggle_with_key(ui, "Replace old routes", &tip, prefs::get().remove_loops, key.as_deref()).is_some() {
            self.toggle_replace_old_routes();
        }
        rows::note(ui, "A new route between two places that are already joined takes the old one away. Off keeps both.");
    }

    /// Turn Replace Old Routes over, save it and say which way it is now.
    pub(super) fn toggle_replace_old_routes(&mut self) {
        let mut p = prefs::get();
        p.remove_loops = !p.remove_loops;
        let on = p.remove_loops;
        if let Err(why) = prefs::store(&p) {
            self.messages.push(why);
        }
        self.messages.push(format!("Replace old routes: {}", if on { "on" } else { "off" }));
    }

    /// Properties for Interactive Routing. False when the tool is not this one.
    pub(super) fn route_tool_props(&mut self, ui: &mut Ui) -> bool {
        if !matches!(self.tool, Tool::Route { .. }) {
            return false;
        }
        let under = self.route_under();
        rows::body(ui, |ui| {
            rows::header(ui, "Interactive Routing", &under, None);
            rows::section(ui, |ui| self.route_size_props(ui));
            rows::section(ui, |ui| self.route_style_props(ui));
            rows::section(ui, |ui| self.route_replace_props(ui));
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::live_route::MODES;
    use super::super::{DocKind, Shell, prefs, tools::Tool};
    use coppercraft_model::geom::{Point, mm, pt};
    use coppercraft_model::pcb;
    use serde_json::json;

    fn p(x: f64, y: f64) -> Point {
        pt(mm(x), mm(y))
    }

    fn routing() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.dispatch("pcb.route.interactive");
        s
    }

    fn pass(ctx: &egui::Context, s: &mut Shell, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        super::super::popout::fake::pass(ctx, events, |ui| {
            s.tool_properties(ui);
        })
        .0
    }

    fn row_value(shown: &[(String, egui::Rect)], label: &str) -> (String, egui::Rect) {
        let (_, l) = shown.iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("no {label}: {shown:?}"));
        shown
            .iter()
            .filter(|(_, r)| r.center().y >= l.top() - 2.0 && r.center().y <= l.bottom() + 2.0 && r.center().x > l.right())
            .min_by(|a, b| a.1.center().x.total_cmp(&b.1.center().x))
            .map(|(t, r)| (t.clone(), *r))
            .unwrap_or_else(|| panic!("no value beside {label}: {shown:?}"))
    }

    fn type_in(ctx: &egui::Context, s: &mut Shell, at: egui::Pos2, text: &str) {
        for events in super::super::popout::fake::click(at) {
            pass(ctx, s, events);
        }
        let all = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        pass(ctx, s, vec![all, egui::Event::Text(text.into())]);
        let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        pass(ctx, s, vec![key(true)]);
        pass(ctx, s, vec![key(false)]);
        pass(ctx, s, vec![]);
    }

    #[test]
    fn the_width_shows_in_the_boards_unit_and_takes_a_typed_unit() {
        for mm in [false, true] {
            let ctx = egui::Context::default();
            let mut s = routing();
            s.units_mm = mm;
            let shown = pass(&ctx, &mut s, vec![]);
            let (value, at) = row_value(&shown, "Width");
            assert_eq!(value, super::super::panels::len_text(250_000, mm), "the box shows the board's unit");
            let other = if mm { "10mil" } else { "0.3mm" };
            type_in(&ctx, &mut s, at.center(), other);
            let want = if mm { 254_000 } else { 300_000 };
            assert_eq!(super::super::tools::len(&s.opts.width), Some(want), "the typed length is taken");
            let shown = pass(&ctx, &mut s, vec![]);
            let (value, _) = row_value(&shown, "Width");
            assert_eq!(value, super::super::panels::len_text(want, mm), "and then shown in the board's unit");
        }
    }

    #[test]
    fn mode_and_corner_setters_keep_an_unfinished_route() {
        let mut s = routing();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 25.0));
        assert!(s.live.is_some());
        s.set_route_mode(2);
        assert_eq!(s.opts.route_mode, 2);
        assert_eq!(s.route_mode_name(), Some(MODES[2].2));
        assert!(s.live.is_some() && matches!(&s.tool, Tool::Route { points, .. } if !points.is_empty()));
        s.set_route_corner(2);
        assert_eq!(s.opts.corner, 2);
        assert!(s.route_posture().starts_with("90 degree"), "{}", s.route_posture());
        assert!(s.live.is_some() && matches!(&s.tool, Tool::Route { points, .. } if !points.is_empty()));
    }

    #[test]
    fn the_command_turns_replacing_off_and_on_and_off_keeps_the_older_track() {
        let mut s = routing();
        let before = prefs::get();
        let mut p0 = before.clone();
        p0.remove_loops = true;
        prefs::store(&p0).unwrap();
        let pad = |s: &mut Shell, name: &str, x: &str| {
            s.session.run("pcb.place.pad", json!({"board": 0, "at": [x, "10mm"], "layer": 0, "name": name, "net": "N", "size": ["0.6mm", "0.6mm"]})).unwrap();
        };
        pad(&mut s, "A", "10mm");
        pad(&mut s, "B", "20mm");
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "10mm"], ["20mm", "10mm"]], "width": "0.25mm", "net": "N"})).unwrap();
        s.dispatch("pcb.route.replace_old");
        assert!(!prefs::get().remove_loops);
        assert_eq!(s.messages.last().map(|m| m.to_string()).as_deref(), Some("Replace old routes: off"));
        s.dispatch("pcb.route.replace_old");
        assert!(prefs::get().remove_loops);
        assert_eq!(s.messages.last().map(|m| m.to_string()).as_deref(), Some("Replace old routes: on"));
        s.dispatch("pcb.route.replace_old");
        s.live_click(p(10.0, 10.0), Some(Some("N".into())));
        s.live_move(p(10.0, 15.0));
        s.live_click(p(10.0, 15.0), None);
        s.live_move(p(20.0, 10.0));
        s.live_click(p(20.0, 10.0), Some(Some("N".into())));
        s.live_finish();
        let old = s.session.project.boards[0].items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { a, b, .. } if (*a == p(10.0, 10.0) && *b == p(20.0, 10.0)) || (*a == p(20.0, 10.0) && *b == p(10.0, 10.0))));
        assert!(old, "turning it off keeps the older track: {:?}", s.messages.last());
        let _ = prefs::store(&before);
    }
}
