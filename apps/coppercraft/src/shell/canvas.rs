//! The canvas: the ground, the grid and the document, with the tool bar over it.

use super::*;

impl Shell {
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        self.age_notice(ui.ctx());
        self.drop_old_layer_notice();
        if self.home.active {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let color = solidcraft_theme::Tokens::get().file_dim;
                    ui.label(egui::RichText::new(home_version_line()).size(12.5).color(color));
                    if let Some(built) = crate::version::built_line() {
                        ui.label(egui::RichText::new(built).size(12.5).color(color));
                    }
                });
                if !self.notice.is_empty() {
                    ui.separator();
                    ui.monospace(&self.notice);
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            let pe = self.pe_status();
            let o = self.be_origin();
            let mm = pe.map_or(self.units_mm, |p| p.0);
            match self.cursor_mils.map(|p| p - egui::vec2(o.x as f32, o.y as f32) / view::NM_PER_MIL) {
                Some(p) if mm => ui.monospace(format!("X:{:.3}mm Y:{:.3}mm", p.x * 0.0254, p.y * 0.0254)),
                Some(p) => ui.monospace(format!("X:{:.0}mil Y:{:.0}mil", p.x, p.y)),
                None => ui.monospace("X:- Y:-"),
            };
            ui.separator();
            let grid = pe.map_or_else(|| if self.kind() == DocKind::Schematic { prefs::sheet_grid() } else { prefs::board_grid() }, |p| p.1);
            ui.monospace(format!("Grid:{}", prefs::grid_label(grid)));
            ui.separator();
            ui.monospace(pe.map_or_else(|| self.mode_name().or_else(|| self.sch_tool_name()).unwrap_or(self.tool.name()), |p| p.2));
            if let Some(mode) = self.route_mode_name() {
                ui.separator();
                ui.monospace(format!("Mode: {mode} (Shift+R)"));
                ui.separator();
                ui.monospace(format!("Corner: {} (Shift+Space, Space)", self.route_posture()));
            }
            let board_view = self.kind() == DocKind::Pcb && !self.dr_is(self.active) && !self.st_is(self.active) && !self.bom_is(self.active);
            if board_view && let Some(rats) = self.rats.lines() {
                ui.separator();
                ui.monospace(format!("Unrouted: {}", rats.len()));
            }
            if self.kind() == DocKind::Pcb {
                self.stale_pours_label(ui);
            }
            if board_view && self.pn.show.single {
                ui.separator();
                ui.monospace(format!("{} (Shift+S)", panels::SINGLE_MODES[self.pn.show.single_mode()]));
            }
            if self.kind() == DocKind::Pcb
                && let Some(net) = &self.hover_net
            {
                ui.separator();
                ui.monospace(if net == "No Net" { net.clone() } else { format!("Net: {net}") });
            }
            self.dr_badges(ui);
            if !self.notice.is_empty() {
                ui.separator();
                ui.monospace(&self.notice);
            }
        });
    }

    pub(super) fn canvas(&mut self, ui: &mut egui::Ui, over_panel: bool) {
        if !self.doc_open() {
            return;
        }
        self.fp_banner(ui);
        let whole = ui.available_rect_before_wrap();
        if self.pe_canvas(ui, over_panel) {
            self.pause_overlay(ui, whole);
            return pointer::refuse_part(ui.ctx(), ui.clip_rect(), over_panel);
        }
        if self.dr_canvas(ui) || self.st_canvas(ui) || self.bom_canvas(ui) || self.gv_canvas(ui, over_panel) || self.oj_canvas(ui) || self.v3_canvas(ui, over_panel) {
            // Nothing here shows a pause, so none is left on.
            self.opts.resume();
            return pointer::refuse_part(ui.ctx(), ui.clip_rect(), over_panel);
        }
        let kind = self.kind();
        self.fp_own_layer();
        self.glide_keep(ui.ctx());
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        focus::take_keyboard(&resp);
        // Net colours need the netlist (kept until the next edit). The boxes on unconnected net labels
        // take the one that comes with the marks, so an edit does not wait for it.
        let net_colours = view::net_colours();
        if net_colours && self.drag_view.is_none() && self.sheet_index().is_some() {
            self.sheet_netlist();
        }
        let cover = self.sheet_index().and_then(|si| self.covered(si));
        let nav_lit = self.sheet_index().map(|si| self.nav_lit(si)).unwrap_or_default();
        self.ready_variant();
        let Some(doc) = self.docs.get_mut(self.active) else { return };
        let project = self.drag_view.as_ref().map_or(&self.session.project, |v| &v.1);
        // The first frame has no panel layout yet: fit on the next one, clear of the panels.
        let free = docking::uncovered().map(|f| f.intersect(rect));
        if free.is_none() && doc.fit.is_some() {
            ui.ctx().request_repaint();
        }
        if let (Some(how), Some(free)) = (doc.fit, free) {
            tiles::fit(doc, project, rect, free, how);
        }
        doc.drawn = Some((rect, free.unwrap_or(rect)));
        // Ctrl+Shift+wheel while routing changes layer (and drops a via) instead of zooming.
        let layer_wheel = !over_panel && !self.opts.paused && resp.hovered() && matches!(self.tool, tools::Tool::Route { .. } | tools::Tool::Pair)
            && ui.input(|i| i.modifiers.shift && (i.modifiers.ctrl || i.modifiers.command) && i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. })));
        doc.navigate(&resp, !over_panel && !layer_wheel);
        self.cursor_mils = resp.hover_pos().map(|hover| doc.to_world(rect, hover));
        let p = ui.painter_at(rect);
        let xf = doc.xf(rect);
        match kind {
            DocKind::Schematic => {
                sheet_ground(&p, rect, doc, project);
                if let Some(si) = doc.sheet()
                    && let Some(sheet) = project.sheets.get(si)
                {
                    let preview = self.drag_view.as_ref().map(|(delta, _)| (*delta, self.opts.preview_plain));
                    let key = Self::sheet_cache_key(self.session.edits, si, sheet, preview);
                    let committed = self.cross.netlist.as_ref()
                        .filter(|_| net_colours && self.drag_view.is_none()).map(|(_, nets)| nets);
                    {
                        let _t = stages::time("view");
                        self.sheet_cache.update(key, project, si, committed, self.rep.marks.built());
                        let nets = self.cross.netlist.as_ref().filter(|(edits, _)| *edits == self.session.edits).map(|(_, nets)| nets);
                        self.sheet_cache.update_diff_pairs(self.session.edits, project, si, nets);
                    }
                    view::load_pictures(p.ctx(), &project.images);
                    let timed = stages::time("drawing");
                    view::sheet_cached(&p, &xf, &self.sheet_cache, sheet);
                    drop(timed);
                    sch_snap::draw_guides(&p, &xf, rect, sheet);
                    if let Some((ids, veil)) = self.pn.sch_masked(si) {
                        view::sheet_mask(&p, &xf, &self.sheet_cache, sheet, ids, veil);
                    }
                    cover::dim(&p, &xf, &self.sheet_cache, sheet, cover.as_deref());
                    view::sheet_glow(&p, &xf, &self.sheet_cache, sheet, &nav_lit, Color32::from_rgba_unmultiplied(0xFF, 0x9A, 0x00, 110), 3.0);
                }
            }
            DocKind::Pcb => {
                board_ground(&p, rect, doc);
                if let Some(bi) = doc.board() {
                    if let Some(board) = project.boards.get(bi).filter(|_| self.plan.is_on(bi)) {
                        planning::draw(&p, &xf, &self.plan, bi, board);
                    } else if let Some(flat::Flat { board, refused }) = self.flats.get(project, bi) {
                        // A panel shows every copy of its Embedded Board Arrays, drawn from the child board.
                        let board = &*board;
                        let time = ui.input(|i| i.time);
                        let (shown, moving) = glide::view(&mut self.glide, board, time, &self.pn);
                        let key = board_key(glide::mark(self.flats.mark(self.session.edits), &moving), bi, board, self.drag_view.as_ref().map(|v| v.0), &self.pn.show);
                        let timed = stages::time("view");
                        let ready = self.board_open.ready(&mut self.board_cache, self.pn.show.rats.then_some(&mut self.rats), ui.ctx(), key, board, &shown);
                        drop(timed);
                        if ready.is_none() {
                            return board_open::notice(ui, rect, &board.name);
                        }
                        if ready == Some(true) {
                            self.layer_views.note(&self.layers);
                            if sync_layers(&mut self.layers, &mut self.active_layer, view::board_layers(board, &self.board_cache.used_layers()), board.stack.copper_count()) {
                                // Panels already drawn this frame named the layers as they were.
                                ui.ctx().request_repaint();
                            }
                            recolor_layers(ui.ctx(), &mut self.layers, board.stack.copper_count());
                            self.layer_views.open(&mut self.layers, board);
                        }
                        let looks = panels::layer_looks(&self.layers, self.active_layer, &self.pn.show);
                        // A net under the pointer while one is being picked only dims the others, so they can still be found.
                        let lit = match net_pick::hover_net(bi, board) {
                            Some(net) => Some(net).into(),
                            None => self.pn.lit(bi, self.net_hl.filter(|h| h.0 == bi).map(|h| h.1)),
                        };
                        let timed = stages::time("drawing");
                        view::board_cached(&p, &xf, &mut self.board_cache, &shown, &looks, self.layers[self.active_layer].id, lit);
                        drop(timed);
                        moving.iter().for_each(|m| view::board(&p, &xf, m, &looks, self.layers[self.active_layer].id, None));
                        let held = self.drag_view.as_ref().and_then(|v| v.1.boards.get(bi)).map(|b| &**b);
                        if let Some(real) = self.session.project.boards.get(bi) {
                            let _t = stages::time("checks");
                            blocked_pours::draw(&p, &xf, &self.blocked.during(real, held, p.ctx()), &self.layers);
                        }
                        if self.pn.show.rats {
                            let _t = stages::time("ratsnest");
                            viewcmds::draw_rats(&p, &xf, board, checks::rats(&mut self.rats, board, self.drag_view.as_ref().and(self.session.project.boards.get(bi)).map(|b| &**b)));
                        }
                        if let Some((_, marks)) = self.drc.as_ref().filter(|d| d.0 == bi) {
                            let mark_hover = (!over_panel && self.tool == tools::Tool::Select).then(|| resp.hover_pos()).flatten();
                            checks::draw_marks(&p, &xf, bi, marks, mark_hover);
                        }
                        if let Some(e) = refused {
                            flat::draw_refusal(&p, rect, &e);
                        }
                    }
                }
            }
        }
        if let Some(si) = self.sheet_index() {
            view::port_xrefs(&p, &xf, &self.session.project, si);
            self.cross_draw_sheet(&p, &xf, si);
            let pointer = self.dev.cursor.map(|q| xf.p(q)).or_else(|| resp.hover_pos()).filter(|_| !over_panel && self.tool == tools::Tool::Select && !self.opts.paused);
            self.sheet_marks_draw(&p, &xf, si, Some(pointer));
        }
        if let Some(index) = self.sheet_index().or_else(|| self.board_index()) {
            self.variant_marks(&p, &xf, kind, index);
        }
        self.compare_draw(&p, xf);
        if layer_wheel {
            self.tool_key("pcb.layer.next_signal");
        }
        if !self.net_pick_frame(&resp, &p, xf) && !self.view_frame(&resp, &p, xf) && !self.measure_frame(&resp, &p, xf) && !self.sch_tool_frame(&resp, &p, xf) {
            self.tool_frame(&resp, &p, xf);
        }
        if !self.opts.paused {
            self.canvas_pointer(&resp, over_panel, &xf);
        }
        self.pause_overlay(ui, rect);
        self.active_bar_overlay(ui, rect);
        self.plane_note_overlay(ui.ctx(), rect);
        self.chord_hint(ui.ctx(), rect.min + vec2(12.0, 44.0));
        self.key_toast(ui.ctx(), rect);
        self.draw_frame_times(&p, free.unwrap_or(rect));
    }
}

/// Under a sheet's drawing: the paper, the grid, then the border and title block from the sheet's
/// template, as the PDF draws them.
pub(super) fn sheet_ground(p: &egui::Painter, rect: Rect, doc: &Doc, project: &coppercraft_model::Project) {
    p.rect_filled(rect, 0.0, Color32::from_gray(0xD8));
    let si = doc.sheet();
    let sheet = si.and_then(|i| project.sheets.get(i));
    let size = sheet.map(|s| s.size).unwrap_or_default();
    let paper = Rect::from_two_pos(doc.to_screen(rect, pos2(0.0, 0.0)), doc.to_screen(rect, pos2(size.x as f32 / view::NM_PER_MIL, size.y as f32 / view::NM_PER_MIL)));
    p.rect_filled(paper, 0.0, view::rgb(sheet.map_or(coppercraft_model::frame::PAPER, |s| coppercraft_model::frame::paper_color(s))));
    if prefs::sheet_grid_visible() {
        grid(p, rect, doc, prefs::sheet_grid() as f32 / view::NM_PER_MIL, Color32::from_gray(0xE4));
    }
    if let Some(i) = si {
        sheet_frame::paint(p, &doc.xf(rect), project, i);
    }
}

/// Under a board's drawing: the workspace, with the Grid Manager's fine and coarse lines (board_props).
pub(super) fn board_ground(p: &egui::Painter, rect: Rect, doc: &Doc) {
    let colors = view::palette();
    p.rect_filled(rect, 0.0, colors.workspace());
    let (fine, coarse) = board_props::visible();
    for (step, color) in [fine, coarse].into_iter().zip(colors.grid()) {
        if let Some(step) = step {
            grid(p, rect, doc, step, color);
        }
    }
}

pub(super) fn grid(p: &egui::Painter, rect: Rect, doc: &Doc, step: f32, color: Color32) {
    let px = step * doc.zoom;
    if px < 6.0 {
        return;
    }
    let tl = doc.centre + vec2(-rect.width() / 2.0, rect.height() / 2.0) / doc.zoom;
    let br = doc.centre + vec2(rect.width() / 2.0, -rect.height() / 2.0) / doc.zoom;
    let mut x = (tl.x / step).floor() * step;
    while x <= br.x {
        let s = doc.to_screen(rect, pos2(x, 0.0));
        p.vline(s.x, rect.y_range(), Stroke::new(1.0, color));
        x += step;
    }
    let mut y = (br.y / step).floor() * step;
    while y <= tl.y {
        let s = doc.to_screen(rect, pos2(0.0, y));
        p.hline(rect.x_range(), s.y, Stroke::new(1.0, color));
        y += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(s: &mut Shell, ctx: &egui::Context) -> Vec<String> {
        crate::shell::popout::fake::pass(ctx, vec![], |ui| s.status_bar(ui)).0.into_iter().map(|t| t.0).collect()
    }

    #[test]
    fn the_status_bar_shows_a_part_tools_own_name() {
        let ctx = crate::shell::popout::fake::context();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.pad");
        let words = shown(&mut s, &ctx);
        assert!(words.iter().any(|t| t == "SMD Pad"), "{words:?}");
        assert!(!words.iter().any(|t| t == "Select"), "{words:?}");
    }

    #[test]
    fn the_status_bar_shows_the_grid_the_part_editor_snaps_to() {
        let ctx = crate::shell::popout::fake::context();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("app.new.library.pcb_library");
        let words = shown(&mut s, &ctx);
        assert!(words.iter().any(|t| t == "Grid:0.05mm"), "{words:?}");
        s.dispatch("app.new.library.schematic_library");
        let words = shown(&mut s, &ctx);
        assert!(words.iter().any(|t| t == "Grid:50mil"), "{words:?}");
    }

    #[test]
    fn the_status_bar_uses_the_part_fields_own_unit() {
        let ctx = crate::shell::popout::fake::context();
        let mut s = Shell::new(&ctx, None);
        s.units_mm = false;
        s.dispatch("app.new.library.pcb_library");
        s.cursor_mils = Some(egui::pos2(100.0, 50.0));
        let words = shown(&mut s, &ctx);
        assert!(words.iter().any(|t| t == "X:2.540mm Y:1.270mm"), "{words:?}");
        s.dispatch("app.new.library.schematic_library");
        s.cursor_mils = Some(egui::pos2(100.0, 50.0));
        let words = shown(&mut s, &ctx);
        assert!(words.iter().any(|t| t == "X:100mil Y:50mil"), "{words:?}");
    }

    #[test]
    fn switching_tabs_keeps_the_boards_and_the_footprints_own_layer() {
        use crate::shell::focus::tests::Rig;
        use coppercraft_model::pcb::Layer;
        let mut r = Rig::new(DocKind::Pcb);
        let on = |r: &Rig| r.s.layers[r.s.active_layer].id;
        let pick = |r: &mut Rig, l| r.s.active_layer = r.s.layers.iter().position(|x| x.id == l).unwrap();
        let board = r.s.active;
        let board_layer = Layer::Copper(1);
        pick(&mut r, board_layer);
        r.frame(vec![]);
        r.s.dispatch("app.new.library.pcb_library");
        let foot = r.s.active;
        assert_eq!(on(&r), Layer::TopOverlay);
        let foot_layer = Layer::Mechanical(1);
        pick(&mut r, foot_layer);
        r.frame(vec![]);
        r.s.show_doc(board);
        r.frame(vec![]);
        assert_eq!(on(&r), board_layer, "the board gets its own layer back");
        r.s.show_doc(foot);
        r.frame(vec![]);
        assert_eq!(on(&r), foot_layer, "and the footprint keeps the layer it was on");
    }
}
