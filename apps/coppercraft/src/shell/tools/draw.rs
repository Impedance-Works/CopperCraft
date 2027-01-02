//! What a tool shows: the selection, the preview under the pointer and its Properties.

use super::*;
use super::super::{font_pick, prop_rows as rows, tool_rows};
use coppercraft_keymap::Context;
use coppercraft_model::pcb::TextFont;
use solidcraft_theme::Tokens;

impl Shell {
    /// While dragging, the document as it would be after the drag, drawn instead of the real one.
    pub(in crate::shell) fn drag_preview(&mut self, now: Point) {
        if self.tune_move(now) || self.poly_move(now) {
            return;
        }
        if self.st.entry_drag.is_some() {
            self.entry_drag_preview(now);
            return;
        }
        let Some(start) = self.drag else { return };
        let d = self.drag_delta(start, now);
        let plain = !self.ssnap.keep;
        if (self.drag_view.as_ref().is_some_and(|v| v.0 == d) || self.opts.drag_refused == Some(d)) && self.opts.preview_plain == plain && self.opts.preview_alt == self.opts.alt {
            return;
        }
        (self.opts.preview_plain, self.opts.preview_alt) = (plain, self.opts.alt);
        if d == Point::ZERO {
            (self.drag_view, self.opts.drag_refused, self.opts.drag_feedback) = (None, None, None);
            return;
        }
        let (cmd, params) = self.drag_command(d);
        let timed = crate::shell::stages::time("command");
        let shown = self.session.preview_with_result(cmd, params);
        drop(timed);
        match shown {
            Ok((p, result)) => {
                (self.drag_view, self.opts.drag_refused) = (Some((d, p)), None);
                self.opts.drag_feedback = (cmd == "pcb.drag").then(|| super::drag::LengthFeedback::from_result(&result)).flatten();
            }
            // Keep showing the last offset that worked (Push Obstacles met a pad or the edge),
            // and say why the new one was refused instead of leaving an old length readout.
            Err(e) => {
                self.opts.drag_refused = Some(d);
                self.opts.drag_feedback = Some(super::drag::LengthFeedback::refusal(e.to_string()));
            }
        }
    }

    /// The board object to light up, and its line: the row in use of the list of what is under a
    /// click, or else what a click at `hover` would take.
    fn hot_pick(&self, hover: Option<Point>, tol: Coord, colour: Color32) -> Option<(Sel, Stroke)> {
        if let Some(row) = self.pick_list_row() {
            return Some((row, Stroke::new(2.0, on_board(Color32::WHITE))));
        }
        let (all, next) = self.next_picks(hover?, tol);
        all.get(next).map(|s| (*s, Stroke::new(1.0, colour.gamma_multiply(0.5))))
    }

    pub(super) fn draw_selection(&mut self, p: &egui::Painter, xf: &view::Xf, hover: Option<Point>, tol: Coord) {
        if !self.session.selection.is_empty() {
            self.st.part_text = None;
        }
        let (sheet, board) = (self.sheet_index(), self.board_index());
        let project = self.drag_view.as_ref().map_or(&self.session.project, |v| &v.1);
        if let Some((index, sheet)) = sheet.and_then(|index| project.sheets.get(index).map(|sheet| (index, sheet))) {
            let preview = self.drag_view.as_ref().map(|(delta, _)| (*delta, self.opts.preview_plain));
            let key = Self::sheet_cache_key(self.session.edits, index, sheet, preview);
            let committed = self.cross.netlist.as_ref()
                .filter(|(edits, _)| *edits == self.session.edits && self.drag_view.is_none())
                .map(|(_, nets)| nets);
            self.sheet_cache.update(key, project, index, committed, self.rep.marks.built());
        }
        let selection = self.box_live().unwrap_or(&self.session.selection);
        // Sheet objects light up along their own lines, text and bodies; wires show a grip at
        // each vertex.
        if let Some(sh) = sheet.and_then(|s| project.sheets.get(s)) {
            let s = sheet.unwrap_or_default();
            let ids: Vec<u64> = selection.iter().filter_map(|q| match *q {
                Sel::Sheet { sheet: k, id } if k == s => Some(id),
                _ => None,
            }).collect();
            let entry_hover = hover.and_then(|q| view::pick_sheet_entry(sh, q, tol));
            let faint = Color32::from_rgba_unmultiplied(0x00, 0xB4, 0xFF, 60);
            if let Some(r) = hover.and_then(|q| view::hovered_label(&self.sheet_cache, sh, q, tol)) {
                view::text_mark(p, xf, r, faint);
            } else if entry_hover.is_none()
                && let Some(h) = hover.and_then(|q| view::pick_sheet_cached(sh, q, tol, &self.sheet_cache)).filter(|h| !ids.contains(h))
            {
                view::sheet_glow(p, xf, &self.sheet_cache, sh, &[h], faint, 2.0);
            }
            if let Some((symbol, entry)) = entry_hover.and_then(|(id, index)| view::sheet_entry_ref(sh, id, index)) {
                view::sheet_entry(p, xf, symbol, entry, true);
            }
            if self.tool == Tool::Select
                && self.st.entry_drag.is_none()
                && let Some((_, _, _, symbol, entry)) = self.selected_sheet_entry()
            {
                view::sheet_entry(p, xf, symbol, entry, true);
            }
            for r in if self.tool == Tool::Select { self.text_marks(sh) } else { vec![] } {
                view::text_mark(p, xf, r, Color32::from_rgba_unmultiplied(0x00, 0xB4, 0xFF, 130));
            }
            view::sheet_glow(p, xf, &self.sheet_cache, sh, &ids, Color32::from_rgba_unmultiplied(0x00, 0xB4, 0xFF, 130), 2.5);
            // The part a text picked alone belongs to.
            let whole: Vec<u64> = self.cross.whole.iter().filter_map(|q| match *q {
                Sel::Sheet { sheet: k, id } if k == s => Some(id),
                _ => None,
            }).collect();
            view::sheet_glow(p, xf, &self.sheet_cache, sh, &whole, faint, 2.5);
            for q in view::label_marks(sh, s, self.cross.netlist.as_ref().map(|(_, n)| n), &ids) {
                view::label_mark(p, xf, q);
            }
            let hot = hover.and_then(|q| view::grip_at(sh, &ids, q, tol));
            for g in view::sheet_grips(sh, &ids) {
                view::draw_grip(p, xf, g.at, hot == Some(g));
            }
        }
        if let Some(index) = board {
            let stroke = Stroke::new(1.5, view::palette().selected());
            let grips = self.poly_shown();
            view::board_selected(p, xf, index, project, selection.iter().filter(|s| Some(**s) != grips), stroke, 40);
            view::board_selected(p, xf, index, project, &self.cross.whole, stroke, 15);
            if let Some(b) = project.boards.get(index).filter(|_| !selection.is_empty()) {
                self.blocked.say_again(p, xf, b, &self.layers);
            }
            if let Some((sel, stroke)) = self.hot_pick(hover, tol, stroke.color).filter(|(s, _)| !selection.contains(s)) {
                view::board_selected(p, xf, index, project, [&sel], stroke, 15);
            }
        }
    }

    /// The live preview of the item under construction, at the snapped cursor.
    pub(super) fn draw_tool(&self, p: &egui::Painter, xf: &view::Xf, at: Point) {
        let c = xf.p(at);
        let navy = Color32::from_rgb(0x00, 0x00, 0x80);
        let cross = |col: Color32| {
            p.line_segment([c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)], Stroke::new(1.0, col));
            p.line_segment([c - egui::vec2(0.0, 6.0), c + egui::vec2(0.0, 6.0)], Stroke::new(1.0, col));
        };
        match &self.tool {
            Tool::Select => {}
            Tool::Wire { points, .. } => {
                cross(navy);
                if let Some(&last) = points.last() {
                    let mut all = points.clone();
                    all.extend(self.sch_wire_path(last, at));
                    p.add(Shape::line(all.iter().map(|q| xf.p(*q)).collect(), Stroke::new(xf.len(254_000).max(1.5), navy)));
                }
            }
            Tool::Shape { .. } | Tool::Pour { .. } | Tool::Text | Tool::Hole | Tool::Arrange { .. } => {
                self.board_tool_draw(p, xf, at);
            }
            Tool::DiffPair { .. } => {
                self.pair_tool_draw(p, xf, at);
            }
            Tool::Pair => self.pair_draw(p, xf, at),
            Tool::Area { .. } => {
                self.area_tool_draw(p, xf, at);
            }
            Tool::Edit(_) => self.edit_tool_draw(p, xf, at),
            Tool::Reference { .. } | Tool::Array { .. } => {
                self.bpaste_draw(p, xf, at);
            }
            Tool::PadArray => {
                self.pad_array_draw(p, xf, at);
            }
            Tool::StitchArea { .. } => {
                self.stitch_draw(p, xf, at);
            }
            Tool::Dimension { .. } => {
                self.dim_draw(p, xf, at);
            }
            Tool::Track { .. } => self.track_draw(p, xf, at),
            Tool::Lasso { .. } => self.lasso_draw(p, xf, at),
            Tool::Pick { corner, .. } => {
                if let Some(a) = *corner {
                    p.rect_stroke(egui::Rect::from_two_pos(xf.p(a), xf.p(at)), 0.0, Stroke::new(1.0, self.canvas_ink(super::super::selmore::LINE)), egui::StrokeKind::Middle);
                }
            }
            Tool::Tune(_) => {
                self.tune_draw(p, xf, at);
                self.tune_suggest_draw(p, xf, at);
            }
            Tool::Plan(_) => {
                self.plan_draw(p, xf, at);
            }
            Tool::Route { .. } => {
                self.live_draw(p, xf);
                cross(on_board(Color32::WHITE));
            }
            Tool::PlacePart { part: id, rotation } => {
                match self.session.library.get(id) {
                    Some(part) if self.board_index().is_some() => view::footprint_ghost(p, xf, &part.footprint, &Placement { at: self.board_part_origin(id, *rotation, at), rotation: *rotation, mirror: self.opts.bottom }, &format!("{}?", part.prefix)),
                    Some(part) => {
                        if let Some(ghost) = self.pn_place_ghost(part, self.sch_part_placement(id, *rotation, at)) {
                            let fallback = sch::Font::default();
                            let pins = self.sheet_index().and_then(|i| self.session.project.sheets.get(i))
                                .map_or(&fallback, |sheet| &sheet.system_font);
                            view::component_ghost(p, xf, &ghost, pins);
                        }
                    }
                    None => {}
                }
                cross(if self.board_index().is_some() { on_board(Color32::WHITE) } else { navy });
            }
            Tool::Power { net, style } => {
                let style = power_style(net, *style);
                let ground = style.is_ground();
                view::power_port(p, xf, &sch::PowerPort { at, net: net.clone(), style, angle: self.sch_power_angle(ground), show_net: true, label: Default::default(), ..Default::default() });
            }
            Tool::Label { text } => {
                cross(navy);
                let (angle, justify) = self.sch_label_place(at);
                view::net_label(p, xf, &coppercraft_model::sch::Label { at, text: text.clone(), angle, size: 0, justify, font: self.opts.label_font.clone() });
                view::label_mark(p, xf, at);
            }
            Tool::Paste { clip } => {
                if !self.paste_ghost_draw(p, xf, clip, at) {
                    self.board_ghost_draw(p, xf, clip, self.paste_point(clip, at));
                }
                cross(navy);
                let n = ["sheet_items", "board_items", "components"].iter().filter_map(|k| clip[k].as_array()).map(Vec::len).sum::<usize>();
                p.text(c + egui::vec2(8.0, 8.0), Align2::LEFT_TOP, format!("Paste {n}"), FontId::proportional(11.0), navy);
            }
            Tool::Junction => {
                p.circle_filled(c, xf.len(crate::view::JUNCTION_R).max(2.5), navy);
            }
            Tool::NoErc => {
                let (r, stroke) = (xf.len(1_016_000).max(4.0), egui::Stroke::new(2.0, Color32::RED));
                p.line_segment([c - egui::vec2(r, r), c + egui::vec2(r, r)], stroke);
                p.line_segment([c + egui::vec2(-r, r), c + egui::vec2(r, -r)], stroke);
            }
            Tool::Via => {
                let board = self.board_index().unwrap_or(0);
                let net = self.via_hover_net();
                let (d, h) = self.via_size(board, net.as_deref());
                p.circle_filled(c, xf.len(d / 2).max(2.0), view::palette().metal());
                p.circle_filled(c, xf.len(h / 2).max(1.0), view::palette().hole());
            }
        }
    }

    /// Properties for the active tool, or for one selected schematic part.
    pub(in crate::shell) fn tool_properties(&mut self, ui: &mut egui::Ui) {
        if self.edit_tool_props(ui) {
            return;
        }
        if self.board_tool_props(ui) || self.pair_props(ui) || self.pair_tool_props(ui) || self.route_tool_props(ui) || self.area_tool_props(ui) || self.dim_props(ui) {
            return;
        }
        if self.tune_props(ui) {
            self.tune_suggest_properties(ui);
            return;
        }
        if self.tool == Tool::Select {
            return;
        }
        let title = self.tool.name();
        match self.tool.clone() {
            Tool::Power { mut net, mut style } => {
                let focus = std::mem::take(&mut self.opts.focus);
                let styles: Vec<(Option<sch::PowerStyle>, &str)> = std::iter::once((None, "Automatic")).chain(sch::PowerStyle::ALL.iter().map(|s| (Some(*s), s.label()))).collect();
                let mut renamed = false;
                tool_rows::panel(ui, title, "Click to place a power port; Esc ends.", |ui| {
                    rows::section(ui, |ui| {
                        rows::row(ui, "Net", "The net the power port names", |ui| {
                            if net_name(ui, &mut net, focus) {
                                renamed = true;
                            }
                        });
                        let name = styles.iter().find(|(candidate, _)| *candidate == style).map_or("Automatic", |(_, name)| *name);
                        rows::row(ui, "Style", "The shape of the power port", |ui| {
                            rows::dropdown(ui, ui.available_width(), name, |ui| {
                                for &(value, label) in &styles {
                                    if ui.selectable_label(style == value, label).clicked() {
                                        style = value;
                                    }
                                }
                            });
                        });
                    });
                });
                if renamed {
                    self.opts.power_net = net.clone();
                }
                self.tool = Tool::Power { net, style };
            }
            Tool::Label { mut text } => {
                let focus = std::mem::take(&mut self.opts.focus);
                let mut increment = self.opts.increment_label;
                let mut turn = self.ssnap.turn;
                let was_justify = self.opts.label_justify;
                let mut justify = was_justify.unwrap_or_default();
                let mut font = self.opts.label_font.clone();
                let rotate_key = self.keys.shortcut("edit.rotate", Context::Schematic);
                let rotate_tip = rotate_key.as_deref().map_or("Turn the label".to_string(), |key| format!("Turn the label ({key})"));
                let mut renamed = false;
                tool_rows::panel(ui, title, "Click to place a net label; Esc ends.", |ui| {
                    rows::section(ui, |ui| {
                        rows::row(ui, "Net name", "The net the label names", |ui| {
                            if net_name(ui, &mut text, focus) {
                                renamed = true;
                            }
                        });
                        if let Some(on) = rows::toggle(ui, "Numbering", "Add one to the number at the end of each label placed", increment) {
                            increment = on;
                        }
                        rows::row(ui, "Rotation", rotate_tip.as_str(), |ui| {
                            let now = turn.rem_euclid(360.0);
                            if let Some(a) = rows::segmented(ui, ui.available_width(), now, &[
                                (0.0, "0", "Read to the right"),
                                (90.0, "90", "Turned a quarter to the left"),
                                (180.0, "180", "Upside down"),
                                (270.0, "270", "Turned a quarter to the right"),
                            ]) {
                                turn = a;
                            }
                        });
                        rows::row(ui, "Justify", "Which point of the label sits on the anchor", |ui| {
                            super::super::panels::justify_pick(ui, &mut justify);
                        });
                        rows::row(ui, "Font", "The font of the label", |ui| {
                            let now = font.clone();
                            rows::dropdown(ui, ui.available_width(), font_pick::name(&now, "Default"), |ui| {
                                if let Some(f) = font_pick::choices(ui, Some(&now), "Default") {
                                    font = f;
                                }
                            });
                        });
                        if let TextFont::TrueType { family, bold, italic } = &mut font {
                            if coppercraft_gerber::ttf::has_bold(family)
                                && let Some(on) = rows::toggle(ui, "Bold", "", *bold)
                            {
                                *bold = on;
                            }
                            if let Some(on) = rows::toggle(ui, "Italic", "", *italic) {
                                *italic = on;
                            }
                        }
                    });
                });
                if renamed {
                    self.opts.label = text.clone();
                }
                self.tool = Tool::Label { text };
                self.opts.increment_label = increment;
                self.ssnap.turn = turn;
                if justify != was_justify.unwrap_or_default() {
                    self.opts.label_justify = Some(justify);
                }
                self.opts.label_font = font;
            }
            Tool::Via => {
                let mm = self.units_mm;
                if let Some(b) = self.board_index() {
                    self.via_sync_board(b);
                }
                let board = self.board_index().unwrap_or(0);
                let net = self.via_hover_net();
                let (rd, rh) = self.via_size(board, net.as_deref());
                let shown = |text: &str, rule: Coord| if text.trim().is_empty() { super::super::panels::len_text(rule, mm) } else { text.to_string() };
                let mut diameter = shown(&self.opts.via_diameter, rd);
                let mut hole = shown(&self.opts.via_hole, rh);
                let focus = std::mem::take(&mut self.opts.focus);
                let paused = self.opts.paused;
                let (mut changed_d, mut changed_h) = (false, false);
                tool_rows::panel(ui, title, "Click to place a via; Esc ends.", |ui| {
                    rows::section(ui, |ui| {
                        rows::say(ui, "Net", "The net of the copper the via lands on", "From what is under it", Tokens::get().text);
                        changed_d = tool_rows::length_focus(ui, "Diameter", "The diameter of the via's copper", &mut diameter, "Rule preferred", mm, focus && paused);
                        changed_h = tool_rows::length_focus(ui, "Hole", "The diameter of the drilled hole", &mut hole, "Rule preferred", mm, false);
                    });
                });
                if changed_d {
                    self.opts.via_diameter = diameter;
                }
                if changed_h {
                    self.opts.via_hole = hole;
                }
                if changed_d || changed_h {
                    self.via_fields_changed();
                }
            }
            Tool::Wire { .. } => {
                let mut width = self.opts.wire_width.clone();
                let mut color = self.opts.wire_color.clone();
                tool_rows::panel(ui, title, "Click to place wire corners; right-click or Esc ends the wire.", |ui| {
                    rows::section(ui, |ui| {
                        let now = sch::LineWidth::parse(&width).unwrap_or(sch::LineWidth::Small);
                        rows::row(ui, "Width", "The width of the wire", |ui| {
                            if let Some(w) = rows::segmented(ui, ui.available_width(), now, &[
                                (sch::LineWidth::Smallest, "Smallest", "The thinnest line"),
                                (sch::LineWidth::Small, "Small", "A thin line"),
                                (sch::LineWidth::Medium, "Medium", "A medium line"),
                                (sch::LineWidth::Large, "Large", "The thickest line"),
                            ]) {
                                width = w.label().to_string();
                            }
                        });
                        tool_rows::color(ui, "Color", "A color as #RRGGBB; leave empty for the theme color", &mut color, Color32::from_rgb(0, 0, 0x80));
                    });
                });
                self.opts.wire_width = width;
                self.opts.wire_color = color;
            }
            Tool::Track { op, from } => {
                let prompt = op.prompt(from.is_some());
                let mut c = prompt.chars();
                let sentence = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
                tool_rows::panel(ui, title, &sentence, |_| {});
            }
            Tool::Lasso { points } => {
                let sentence = if points.len() < 3 { "Click around the objects" } else { "Click to add a corner, right-click to close the lasso" };
                tool_rows::panel(ui, title, sentence, |_| {});
            }
            Tool::Pick { area, corner } => {
                let sentence = match (super::super::selmore::AREAS[area].2, corner.is_some()) {
                    (false, _) => "Click an object to select it or take it out of the selection",
                    (true, false) => "Click two opposite corners, or drag from one to the other",
                    (true, true) => "Click the opposite corner",
                };
                tool_rows::panel(ui, title, sentence, |_| {});
            }
            Tool::Junction => {
                tool_rows::panel(ui, title, "Click where two wires cross to join them. Esc ends.", |_| {});
            }
            Tool::NoErc => {
                tool_rows::panel(ui, title, "Click a pin or wire the check should leave alone. Esc ends.", |_| {});
            }
            _ => {
                tool_rows::panel(ui, title, "Click to place, Esc to finish", |_| {});
            }
        }
    }
}

/// The usual supply and ground names, offered beside a net name field.
const COMMON_NETS: &[&str] = &["GND", "VBUS", "+3V3", "+5V", "+12V", "VCC", "AGND", "PGND"];

/// A net name field with the common names in a dropdown; `focus` puts the cursor in it (Tab while
/// placing). Returns true when the name changed.
pub(super) fn net_name(ui: &mut egui::Ui, name: &mut String, focus: bool) -> bool {
    let gap = ui.spacing().item_spacing.x;
    let width = (ui.available_width() - 52.0 - gap * 2.0).max(60.0);
    let r = rows::entry(ui, egui::vec2(width, rows::CONTROL), name, "", false);
    if focus {
        r.request_focus();
    }
    let mut changed = r.changed();
    rows::dropdown(ui, 32.0, "", |ui| {
        for &n in COMMON_NETS {
            if ui.selectable_label(name == n, n).clicked() {
                *name = n.to_string();
                changed = true;
            }
        }
    });
    if let Some(n) = super::super::net_pick::button(ui, "sch_net_name") {
        *name = n;
        changed = true;
    }
    changed
}
