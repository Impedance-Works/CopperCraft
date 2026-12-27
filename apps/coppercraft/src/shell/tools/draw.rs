//! What a tool shows: the selection, the preview under the pointer and its Properties.

use super::*;

impl Shell {
    /// While dragging, the document as it would be after the drag, drawn instead of the real one.
    pub(in crate::shell) fn drag_preview(&mut self, now: Point) {
        if self.poly_move(now) {
            return;
        }
        let Some(start) = self.drag else { return };
        let d = self.drag_delta(start, now);
        let plain = !self.ssnap.keep;
        if (self.drag_view.as_ref().is_some_and(|v| v.0 == d) || self.opts.drag_refused == Some(d)) && self.opts.preview_plain == plain {
            return;
        }
        self.opts.preview_plain = plain;
        if d == Point::ZERO {
            (self.drag_view, self.opts.drag_refused) = (None, None);
            return;
        }
        let (cmd, params) = self.drag_command(d);
        match self.session.preview(cmd, params) {
            Ok(p) => (self.drag_view, self.opts.drag_refused) = (Some((d, p)), None),
            // Keep showing the last offset that worked (Push Obstacles met a pad or the edge).
            Err(_) => self.opts.drag_refused = Some(d),
        }
    }

    /// The board object to light up, and its line: the row in use of the list of what is under a
    /// click, or else what a click at `hover` would take.
    fn hot_pick(&self, hover: Option<Point>, tol: Coord, colour: Color32) -> Option<(Sel, Stroke)> {
        if let Some(row) = self.pick_list_row() {
            return Some((row, Stroke::new(2.0, Color32::WHITE)));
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
                && let Some(h) = hover.and_then(|q| view::pick_sheet(sh, q, tol)).filter(|h| !ids.contains(h))
            {
                view::sheet_glow(p, xf, &self.sheet_cache, sh, &[h], faint, 2.0);
            }
            if let Some((symbol, entry)) = entry_hover.and_then(|(id, index)| view::sheet_entry_ref(sh, id, index)) {
                view::sheet_entry(p, xf, symbol, entry, true);
            }
            if self.tool == Tool::Select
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
            let stroke = Stroke::new(1.5, view::SELECTED);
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
                    p.rect_stroke(egui::Rect::from_two_pos(xf.p(a), xf.p(at)), 0.0, Stroke::new(1.0, super::super::selmore::LINE), egui::StrokeKind::Middle);
                }
            }
            Tool::Tune(_) => {
                self.tune_draw(p, xf, at);
            }
            Tool::Plan(_) => {
                self.plan_draw(p, xf, at);
            }
            Tool::Route { .. } => {
                self.live_draw(p, xf);
                cross(Color32::WHITE);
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
                cross(if self.board_index().is_some() { Color32::WHITE } else { navy });
            }
            Tool::Power { net, style } => {
                let style = power_style(net, *style);
                let ground = style.is_ground();
                view::power_port(p, xf, &sch::PowerPort { at, net: net.clone(), style, angle: self.sch_power_angle(ground), show_net: true, label: Default::default(), ..Default::default() });
            }
            Tool::Label { text } => {
                cross(navy);
                view::net_label(p, xf, &coppercraft_model::sch::Label { at, text: text.clone(), angle: self.sch_label_angle(), size: 0, justify: self.opts.label_justify, font: self.opts.label_font.clone() });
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
                let d = len(&self.opts.via_diameter).unwrap_or(600_000);
                let h = len(&self.opts.via_hole).unwrap_or(300_000);
                p.circle_filled(c, xf.len(d / 2).max(2.0), Color32::from_gray(0xC0));
                p.circle_filled(c, xf.len(h / 2).max(1.0), Color32::from_gray(0x40));
            }
        }
    }

    /// Properties for the active tool, or for one selected schematic part.
    pub(in crate::shell) fn tool_properties(&mut self, ui: &mut egui::Ui) {
        if self.edit_tool_props(ui) {
            return;
        }
        if self.board_tool_props(ui) || self.pair_tool_props(ui) || self.route_tool_props(ui) || self.tune_props(ui) || self.area_tool_props(ui) || self.dim_props(ui) {
            return;
        }
        if self.tool != Tool::Select {
            ui.strong(self.tool.name());
            // Drawn under the grid, where a sentence wraps.
            let mut hint = None;
            egui::Grid::new("tool_props").num_columns(2).show(ui, |ui| {
                match &mut self.tool {
                    Tool::Power { net, style } => {
                        ui.label("Net");
                        if net_name(ui, net, std::mem::take(&mut self.opts.focus)) {
                            self.opts.power_net = net.clone();
                        }
                        ui.end_row();
                        ui.label("Style");
                        let styles: Vec<(Option<sch::PowerStyle>, &str)> = std::iter::once((None, "Automatic")).chain(sch::PowerStyle::ALL.iter().map(|s| (Some(*s), s.label()))).collect();
                        let name = styles.iter().find(|(candidate, _)| *candidate == *style).map_or("Automatic", |(_, name)| *name);
                        egui::ComboBox::from_id_salt("power_port_style").selected_text(name).show_ui(ui, |ui| {
                            for (value, label) in styles {
                                ui.selectable_value(style, value, label);
                            }
                        });
                    }
                    Tool::Label { text } => {
                        ui.label("Net Name");
                        if net_name(ui, text, std::mem::take(&mut self.opts.focus)) {
                            self.opts.label = text.clone();
                        }
                        ui.end_row();
                        ui.label("Numbering");
                        ui.checkbox(&mut self.opts.increment_label, "Increment numeric suffix");
                        ui.end_row();
                        ui.label("Rotation");
                        let turn = &mut self.ssnap.turn;
                        egui::ComboBox::from_id_salt("label_rotation").selected_text(format!("{:.0} degrees", turn.rem_euclid(360.0))).show_ui(ui, |ui| {
                            for a in [0.0, 90.0, 180.0, 270.0] {
                                ui.selectable_value(turn, a, format!("{a:.0} degrees"));
                            }
                        });
                        ui.end_row();
                        ui.label("Justification");
                        super::super::panels::justify_pick(ui, "label_justify", &mut self.opts.label_justify);
                        ui.end_row();
                        ui.label("");
                        ui.vertical(|ui| {
                            if let Some(f) = super::super::font_pick::picker_as(ui, "label_font", "Font", &self.opts.label_font, "Default") {
                                self.opts.label_font = f;
                            }
                        });
                    }
                    Tool::PlacePart { part, rotation } => {
                        ui.label("Part");
                        ui.label(part.as_str());
                        ui.end_row();
                        ui.label("Rotation");
                        ui.label(format!("{rotation:.0} (Space)"));
                    }
                    Tool::Via => {
                        ui.label("Diameter");
                        ui.text_edit_singleline(&mut self.opts.via_diameter);
                        ui.end_row();
                        ui.label("Hole");
                        ui.text_edit_singleline(&mut self.opts.via_hole);
                    }
                    Tool::Track { op, from } => {
                        hint = Some(op.prompt(from.is_some()));
                    }
                    Tool::Lasso { points } => {
                        hint = Some(if points.len() < 3 { "Click around the objects" } else { "Click to add a corner, right-click to close the lasso" });
                    }
                    Tool::Pick { area, corner } => {
                        hint = Some(match (super::super::selmore::AREAS[*area].2, corner.is_some()) {
                            (false, _) => "Click an object to select it or take it out of the selection",
                            (true, false) => "Click two opposite corners, or drag from one to the other",
                            (true, true) => "Click the opposite corner",
                        });
                    }
                    Tool::Wire { .. } => {
                        ui.label("Width");
                        egui::ComboBox::from_id_salt("wire_width").selected_text(self.opts.wire_width.clone()).show_ui(ui, |ui| {
                            for w in coppercraft_model::sch::LineWidth::ALL {
                                ui.selectable_value(&mut self.opts.wire_width, w.label().to_string(), w.label());
                            }
                        });
                        ui.end_row();
                        ui.label("Colour");
                        let ok = self.opts.wire_color.trim().is_empty() || coppercraft_model::sch_look::parse_hex6(&self.opts.wire_color).is_some();
                        let edit = egui::TextEdit::singleline(&mut self.opts.wire_color).hint_text("#000080 (theme)").desired_width(90.0);
                        ui.add(if ok { edit } else { edit.text_color(egui::Color32::LIGHT_RED) });
                    }
                    _ => {
                        hint = Some("Click to place, Esc to finish");
                    }
                }
                ui.end_row();
            });
            if let Some(hint) = hint {
                super::super::prop_rows::note(ui, hint);
            }
            ui.add_space(8.0);
        }
    }
}

/// The usual supply and ground names, offered beside a net name field.
const COMMON_NETS: &[&str] = &["GND", "VBUS", "+3V3", "+5V", "+12V", "VCC", "AGND", "PGND"];

/// A net name field with the common names in a dropdown; `focus` puts the cursor in it (Tab while
/// placing). Returns true when the name changed.
pub(super) fn net_name(ui: &mut egui::Ui, name: &mut String, focus: bool) -> bool {
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(name).desired_width(110.0));
        if focus {
            r.request_focus();
        }
        let mut changed = r.changed();
        egui::ComboBox::from_id_salt("common_nets").selected_text("").width(24.0).show_ui(ui, |ui| {
            for n in COMMON_NETS {
                if ui.selectable_label(name == n, *n).clicked() {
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
    })
    .inner
}
