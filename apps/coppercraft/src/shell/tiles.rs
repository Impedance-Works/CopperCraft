//! Window > Tile and its companions: the open documents side by side instead of one at a time.
//! The active document's tile is the full editor; the others are drawn, and a click on one makes it
//! the active document. Cascade goes back to one document under the tabs.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::{Doc, DocKey, DocKind, Fit, Layer, Shell, board_ground, board_key, board_open, checks, docking, panels, planning, sheet_ground, sync_layers, viewcmds};
use crate::view;
use coppercraft_model::pcb;
use coppercraft_engine::Sel;
use egui::{Color32, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Layout {
    #[default]
    One,
    /// As near square as the count allows.
    Grid,
    /// One above another.
    Rows,
    /// Side by side.
    Columns,
}

/// More tiles than this are too small to read.
const MOST: usize = 9;
const TITLE: f32 = 22.0;
const GAP: f32 = 4.0;

#[derive(Default)]
struct Pane {
    sheet: view::SheetCache,
    board: view::BoardCache,
    open: board_open::BoardOpen,
    rats: board_open::Rats,
    layers: Vec<Layer>,
    layer: usize,
}

#[derive(Default)]
pub struct Tiles {
    layout: Layout,
    /// The documents tiled in the last frame: a change fits them to their new tiles.
    shown: Vec<DocKey>,
    panes: HashMap<DocKey, Pane>,
    /// Close Documents, while it asks: the documents ticked to close.
    closing: Option<HashSet<DocKey>>,
}

impl Tiles {
    /// Another project, or an undo: what was drawn is kept by edit count, which may come again.
    pub(super) fn forget(&mut self) {
        for pane in self.panes.values_mut() {
            (pane.sheet, pane.board) = Default::default();
        }
    }
}

/// `n` tiles filling `area`, left to right and top to bottom.
fn places(layout: Layout, area: Rect, n: usize) -> Vec<Rect> {
    let cols = match layout {
        Layout::One | Layout::Rows => 1,
        Layout::Columns => n,
        Layout::Grid => (n as f32).sqrt().ceil() as usize,
    }.max(1);
    let rows = n.div_ceil(cols).max(1);
    (0..n).map(|i| {
        let row = i / cols;
        // The last row shares its width among the tiles it has.
        let across = if row + 1 == rows { n - row * cols } else { cols };
        let size = vec2((area.width() - GAP * (across - 1) as f32) / across as f32, (area.height() - GAP * (rows - 1) as f32) / rows as f32);
        Rect::from_min_size(area.min + vec2((i % cols) as f32 * (size.x + GAP), row as f32 * (size.y + GAP)), size)
    }).collect()
}

/// Fit a sheet or board to the part of its canvas `rect` that no panel covers.
pub(super) fn fit(doc: &mut Doc, project: &coppercraft_model::Project, rect: Rect, free: Rect, how: Fit) {
    let mil = |c: i64| c as f32 / view::NM_PER_MIL;
    let corners = |r: coppercraft_model::geom::Rect| (pos2(mil(r.min.x), mil(r.min.y)), pos2(mil(r.max.x), mil(r.max.y)));
    let (min, max) = match (doc.kind, how) {
        (_, Fit::Area(r)) => corners(r.inflate(5_000_000)),
        (DocKind::Schematic, _) => {
            let sheet = doc.sheet().and_then(|i| project.sheets.get(i));
            let size = sheet.map_or(coppercraft_model::geom::pt(279_400_000, 215_900_000), |s| s.size);
            match sheet.map(|s| coppercraft_render::sheet_extent(s)).filter(|r| !r.is_empty() && how == Fit::Objects) {
                Some(r) => corners(r.inflate(12_700_000)),
                None => (pos2(0.0, 0.0), pos2(mil(size.x), mil(size.y))),
            }
        }
        (DocKind::Pcb, _) => {
            let outline = |b: &pcb::Board| -> coppercraft_model::geom::Rect { view::outline_points(b).into_iter().collect() };
            let board = doc.board().and_then(|i| project.boards.get(i)).map(|b| &**b);
            let shape = board.map(outline).filter(|r| how == Fit::Board && !r.is_empty());
            match shape.or_else(|| board.map(view::board_extent)).filter(|r| !r.is_empty()) {
                Some(r) => corners(r.inflate(2_540_000)),
                None => (pos2(0.0, 0.0), pos2(4000.0, 3000.0)),
            }
        }
    };
    // Fit into the part of the canvas no panel covers, and centre it there.
    let free = Some(free).filter(|f| f.width() > 100.0 && f.height() > 100.0).unwrap_or(rect);
    let extent = max - min;
    doc.zoom = (free.width() / extent.x).min(free.height() / extent.y) * 0.94;
    let off = (free.center() - rect.center()) / doc.zoom;
    doc.centre = min + extent / 2.0 + vec2(-off.x, off.y);
    doc.fit = None;
}

impl Shell {
    /// Window menu arrangements and Close Documents; false for anything else.
    pub(super) fn tiles_command(&mut self, command: &str) -> bool {
        let layout = match command {
            "window.tile" => Layout::Grid,
            "window.tile_horizontally" | "window.arrange_all_windows_horizontally" => Layout::Rows,
            "window.tile_vertically" | "window.arrange_all_windows_vertically" => Layout::Columns,
            "window.cascade" => Layout::One,
            "window.close_documents" => {
                if self.docs.is_empty() || self.pn_none_open() {
                    self.messages.push("Close Documents: no document is open".into());
                } else {
                    self.tiles.closing = Some(HashSet::new());
                }
                return true;
            }
            _ => return false,
        };
        self.home.active = false;
        if layout != Layout::One && self.docs.len() < 2 {
            self.messages.push("Tile: open a second document first (double-click it in the Projects panel)".into());
            return true;
        }
        if layout != Layout::One && self.docs.len() > MOST {
            self.messages.push(format!("Tile: showing {MOST} of the {} open documents; Window > Close Documents closes the ones not needed", self.docs.len()));
        }
        self.tiles.layout = layout;
        // Back under the tabs, the active document is fitted to the whole canvas again.
        self.tiles.shown.clear();
        if layout == Layout::One {
            self.fit_all();
        }
        true
    }

    fn fit_all(&mut self) {
        (0..self.docs.len()).for_each(|i| self.refit(i));
    }

    /// Whether document `i` has a tile of its own.
    pub(super) fn is_tiled(&self, i: usize) -> bool {
        self.tiles.layout != Layout::One && self.tiled().contains(&i)
    }

    /// The documents that get a tile: all, or the run of [`MOST`] that holds the active one.
    fn tiled(&self) -> Vec<usize> {
        let here: Vec<usize> = (0..self.docs.len()).filter(|&i| !self.is_out(i)).collect();
        let at = here.iter().position(|&i| Some(i) == self.main_doc()).unwrap_or(0);
        here.into_iter().skip((at + 1).saturating_sub(MOST)).take(MOST).collect()
    }

    /// Draw the document area: the active document, or every tile.
    pub(super) fn documents(&mut self, ui: &mut Ui, over_panel: bool) {
        let shown = self.tiled();
        if self.tiles.layout == Layout::One || shown.len() < 2 {
            return self.main_document(ui, over_panel);
        }
        let keys: Vec<DocKey> = shown.iter().map(|&i| self.docs[i].key.clone()).collect();
        if self.tiles.shown != keys {
            self.fit_all();
            self.tiles.shown = keys;
        }
        let t = solidcraft_theme::Tokens::get();
        let all = ui.available_rect_before_wrap();
        ui.painter().rect_filled(all, 0.0, t.file_background);
        let area = docking::uncovered().map_or(all, |f| f.intersect(all)).shrink(GAP);
        let mut show = None;
        let rects = places(self.tiles.layout, area, shown.len());
        for (i, rect) in shown.into_iter().zip(rects) {
            let (title, body) = rect.split_top_bottom_at_y(rect.top() + TITLE);
            let on = i == self.active;
            let head = ui.interact(title, ui.scope_id().with(("tile-title", i)), Sense::click());
            ui.painter().rect_filled(title, 0.0, if on { t.accent_soft } else { t.panel_header });
            ui.painter().with_clip_rect(title).text(title.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, &self.docs[i].name, egui::FontId::proportional(12.5), if on { t.text } else { t.text_dim });
            if on {
                ui.scope_builder(UiBuilder::new().id_salt("tile-active").max_rect(body), |ui| {
                    ui.set_clip_rect(body);
                    self.canvas(ui, over_panel);
                });
            } else {
                let resp = ui.interact(body, ui.scope_id().with(("tile", i)), Sense::click_and_drag());
                super::focus::take_keyboard(&resp);
                self.tile_picture(ui, body, i);
                if !over_panel && (head.clicked() || resp.is_pointer_button_down_on()) {
                    show = Some(i);
                }
            }
            ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(1.0, if on { t.accent } else { t.dialog_border }), egui::StrokeKind::Inside);
        }
        if let Some(i) = show {
            self.work_in(ui.ctx(), i);
        }
    }

    /// What a document that is not being worked in shows, in a tile or a window: its sheet or board
    /// as last left, with what is selected on it and the parts and net cross-probed from elsewhere.
    pub(super) fn tile_picture(&mut self, ui: &Ui, rect: Rect, i: usize) {
        self.ready_variant();
        let marked = self.marked_on(i);
        let committed = self.cross.netlist.as_ref().filter(|_| view::net_colours()).map(|(_, nets)| nets);
        let project = &self.session.project;
        let p = ui.painter_at(rect);
        let doc = &mut self.docs[i];
        let design = matches!(doc.key, DocKey::Design(..));
        if let Some(how) = doc.fit.filter(|_| design) {
            fit(doc, project, rect, rect, how);
        }
        doc.drawn = Some((rect, docking::uncovered().map_or(rect, |f| f.intersect(rect))));
        let (xf, kind, sheet, board) = (doc.xf(rect), doc.kind, doc.sheet(), doc.board());
        let pane = self.tiles.panes.entry(doc.key.clone()).or_default();
        match kind {
            DocKind::Schematic if design => {
                let Some(si) = sheet else { return };
                let Some(sheet) = project.sheets.get(si) else { return };
                sheet_ground(&p, rect, doc, project);
                pane.sheet.update(Self::sheet_cache_key(self.session.edits, si, sheet, None), project, si, committed, self.rep.marks.built());
                let nets = self.cross.netlist.as_ref().filter(|(edits, _)| *edits == self.session.edits).map(|(_, nets)| nets);
                pane.sheet.update_diff_pairs(self.session.edits, project, si, nets);
                view::load_pictures(p.ctx(), &project.images);
                view::sheet_cached(&p, &xf, &pane.sheet, sheet);
                let ids: Vec<u64> = marked.iter().filter_map(|s| if let Sel::Sheet { id, .. } = *s { Some(id) } else { None }).collect();
                view::sheet_glow(&p, &xf, &pane.sheet, sheet, &ids, Color32::from_rgba_unmultiplied(0x00, 0xB4, 0xFF, 130), 2.5);
                view::port_xrefs(&p, &xf, project, si);
                self.cross_draw_sheet(&p, &xf, si);
                self.sheet_marks_draw(&p, &xf, si, None);
            }
            DocKind::Pcb if design => {
                let Some(bi) = board else { return };
                let Some(board) = project.boards.get(bi) else { return };
                board_ground(&p, rect, doc);
                if self.plan.is_on(bi) {
                    return planning::draw(&p, &xf, &self.plan, bi, board);
                }
                let Some(super::flat::Flat { board, .. }) = self.flats.get(project, bi) else { return };
                let board = &*board;
                // The board the editor drew last is still ready in the editor's own cache.
                let own = self.board_open.last() == Some(board.id.0);
                let (cache, rats, open, layers, layer) = if own {
                    (&mut self.board_cache, &mut self.rats, &mut self.board_open, &mut self.layers, &mut self.active_layer)
                } else {
                    (&mut pane.board, &mut pane.rats, &mut pane.open, &mut pane.layers, &mut pane.layer)
                };
                let (shown, show) = (self.pn.board_view(board), &self.pn.show);
                let key = board_key(self.flats.mark(self.session.edits), bi, board, None, show);
                let off: Vec<_> = match layers.is_empty() {
                    true => self.layer_views.hidden(board),
                    false => layers.iter().filter(|l| !l.visible).map(|l| l.id).collect(),
                };
                let off = super::pickable::undrawn_at_open(board, &off, layers.get(*layer).map(|l| l.id), show);
                let Some(rebuilt) = open.ready(cache, show.rats.then_some(&mut *rats), p.ctx(), key, board, &shown, &off) else {
                    return board_open::notice(ui, rect, &board.name);
                };
                let first = layers.is_empty();
                if rebuilt || first {
                    sync_layers(layers, layer, view::board_layers(board, &cache.used_layers()), board.stack.copper_count());
                }
                if first {
                    super::hide_layers(layers, &self.layer_views.hidden(board));
                }
                super::recolor_layers(p.ctx(), layers, board.stack.copper_count());
                let looks = panels::layer_looks(layers, *layer, show);
                view::board_cached(&p, &xf, cache, &shown, &looks, layers[*layer].id, self.pn.lit(bi, self.net_hl.filter(|h| h.0 == bi).map(|h| h.1)));
                super::blocked_pours::draw(&p, &xf, &self.blocked.of(&project.boards[bi], p.ctx()), layers);
                if show.rats {
                    rats.hide(&super::pickable::undrawn(layers, *layer, show));
                    viewcmds::draw_rats(&p, &xf, board, checks::rats(rats, board, None));
                }
                if let Some((_, marks)) = self.drc.as_ref().filter(|d| d.0 == bi) {
                    checks::draw_marks(&p, &xf, bi, marks, None);
                }
                view::board_selected(&p, &xf, bi, project, &marked, egui::Stroke::new(1.5, view::palette().selected()), 40);
            }
            // Reports, part editors and the like draw themselves only while they are worked in.
            _ => {
                let t = solidcraft_theme::Tokens::get();
                p.rect_filled(rect, 0.0, t.file_background);
                p.text(rect.center(), egui::Align2::CENTER_CENTER, "Click to open here", egui::FontId::proportional(14.0), t.text_dim);
                return;
            }
        }
        let Some(index) = sheet.or(board) else { return };
        self.variant_marks(&p, &xf, kind, index);
    }

    /// The objects lit up on document `i`: those selected there, and the same parts as those
    /// selected in the other kind of document.
    pub(super) fn marked_on(&self, i: usize) -> Vec<Sel> {
        let crossed: &[Sel] = if super::prefs::get().cross_select { &self.cross.sel } else { &[] };
        self.session.selection.iter().chain(&self.cross.whole).chain(crossed).filter(|s| self.on_doc(i, s)).copied().collect()
    }

    /// Swap the editor's board cache and layers with those of the active document's own window or
    /// tile, so a board shown there is not prepared again when it is worked in.
    pub(super) fn bring_board(&mut self) {
        let Some(doc) = self.docs.get(self.active) else { return };
        let (DocKey::Design(DocKind::Pcb, id), last) = (&doc.key, self.board_open.last()) else { return };
        if last == Some(*id) || self.tiles.panes.get(&doc.key).is_none_or(|p| p.layers.is_empty()) {
            return;
        }
        let Some(mut pane) = self.tiles.panes.remove(&doc.key) else { return };
        self.swap_board(&mut pane);
        if let Some(old) = last {
            self.tiles.panes.insert(DocKey::Design(DocKind::Pcb, old), pane);
        }
    }

    fn swap_board(&mut self, pane: &mut Pane) {
        std::mem::swap(&mut self.board_cache, &mut pane.board);
        std::mem::swap(&mut self.board_open, &mut pane.open);
        std::mem::swap(&mut self.rats, &mut pane.rats);
        std::mem::swap(&mut self.layers, &mut pane.layers);
        std::mem::swap(&mut self.active_layer, &mut pane.layer);
    }

    /// The layer tabs under board `i`, worked in or not.
    pub(super) fn layer_strip(&mut self, ui: &mut Ui, i: usize) {
        let key = self.docs[i].key.clone();
        let own = i == self.active || matches!(key, DocKey::Design(_, id) if self.board_open.last() == Some(id));
        let mut pane = (!own).then(|| self.tiles.panes.remove(&key).unwrap_or_default());
        if let Some(pane) = &mut pane {
            self.swap_board(pane);
        }
        egui::Panel::bottom("layer_tabs").show(ui, |ui| self.layer_tabs(ui));
        if let Some(mut pane) = pane {
            self.swap_board(&mut pane);
            self.tiles.panes.insert(key, pane);
        }
    }

    /// Let go of the drawings no window or tile needs.
    pub(super) fn trim_panes(&mut self, windows: bool) {
        let docs = &self.docs;
        if windows || self.tiles.layout != Layout::One {
            self.tiles.panes.retain(|k, _| docs.iter().any(|d| d.key == *k));
        } else {
            self.tiles.panes.clear();
        }
    }

    /// Window > Close Documents: tick the ones to close.
    pub(super) fn close_documents_window(&mut self, ctx: &egui::Context) {
        let Some(mut ticked) = self.tiles.closing.take() else { return };
        let names: Vec<(DocKey, String)> = self.docs.iter().map(|d| (d.key.clone(), d.name.clone())).collect();
        ticked.retain(|k| names.iter().any(|n| n.0 == *k));
        let (mut close, mut cancel) = (false, false);
        let shown = Popup { id: "close_documents", title: "Close Documents", subtitle: "They stay in the project", size: Size::Small }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                let mut all = ticked.len() == names.len();
                if ui.checkbox(&mut all, "All documents").changed() {
                    ticked = if all { names.iter().map(|n| n.0.clone()).collect() } else { HashSet::new() };
                }
                ui.separator();
                for (key, name) in &names {
                    let mut on = ticked.contains(key);
                    if ui.checkbox(&mut on, name).changed() {
                        if on { ticked.insert(key.clone()) } else { ticked.remove(key) };
                    }
                }
            }
            Part::Buttons => {
                close |= main_button(ui, &format!("Close {}", ticked.len()), !ticked.is_empty()).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        if close || shown.enter && !ticked.is_empty() {
            self.dt_close_docs(ticked.into_iter().collect());
        } else if !cancel && !shown.close {
            self.tiles.closing = Some(ticked);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_place_to_look_at_lands_clear_of_the_panels() {
        let (canvas, free) = (Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0)), Rect::from_min_size(pos2(300.0, 60.0), vec2(500.0, 300.0)));
        let via = coppercraft_model::geom::pt(20_000_000, 30_000_000);
        let place = coppercraft_model::geom::Rect::new(via, via).inflate(300_000);
        let mut s = Shell::new(&egui::Context::default(), None);
        fit(&mut s.docs[0], &s.session.project, canvas, free, Fit::Area(place));
        let at = s.docs[0].to_screen(canvas, pos2(20_000_000.0 / view::NM_PER_MIL, 30_000_000.0 / view::NM_PER_MIL));
        assert!(at.distance(free.center()) < 1.0 && s.docs[0].fit.is_none(), "{at:?} is not in the middle of {free:?}");
    }

    #[test]
    fn fitting_a_sheet_to_its_objects_includes_long_text() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0));
        let mut s = Shell::new(&egui::Context::default(), None);
        let words = "A long note extending well past its anchor point ".repeat(4);
        s.engine("sch.place.text", json!({"sheet": 0, "at": ["0mil", "0mil"], "text": words, "size": "20mil"})).unwrap();
        let i = s.docs.iter().position(|d| d.kind == DocKind::Schematic).unwrap();
        fit(&mut s.docs[i], &s.session.project, canvas, canvas, Fit::Objects);
        let text = coppercraft_model::sch::sheet_texts(&s.session.project.sheets[0])[0].rect;
        let at = |q: coppercraft_model::geom::Point| {
            s.docs[i].to_screen(canvas, pos2(q.x as f32 / view::NM_PER_MIL, q.y as f32 / view::NM_PER_MIL))
        };
        let shown = Rect::from_two_pos(at(text.min), at(text.max));
        assert!(canvas.expand(1.0).contains_rect(shown), "the text {shown:?} is clipped by {canvas:?}");
    }

    #[test]
    fn tiles_fill_the_area_without_overlapping() {
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(1000.0, 600.0));
        for (layout, n, first) in [(Layout::Grid, 5, vec2(330.6, 298.0)), (Layout::Rows, 3, vec2(1000.0, 197.3)), (Layout::Columns, 4, vec2(247.0, 600.0))] {
            let r = places(layout, area, n);
            assert_eq!(r.len(), n);
            assert!((r[0].size() - first).length() < 1.0, "{layout:?}: {:?}", r[0].size());
            assert!(r.iter().all(|a| area.expand(0.01).contains_rect(*a)), "{layout:?}");
            assert!(r.iter().enumerate().all(|(i, a)| r[i + 1..].iter().all(|b| !a.shrink(0.1).intersects(*b))), "{layout:?}");
            assert!((r[n - 1].max - area.max).length() < 0.1, "{layout:?} reaches the corner");
        }
    }

    #[test]
    fn window_commands_arrange_and_close_documents() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.engine("sch.sheet.add", json!({"name": "Second"})).unwrap();
        shell.rebuild_docs();
        for (command, layout) in [
            ("window.tile", Layout::Grid), ("window.tile_horizontally", Layout::Rows), ("window.tile_vertically", Layout::Columns),
            ("window.arrange_all_windows_horizontally", Layout::Rows), ("window.arrange_all_windows_vertically", Layout::Columns), ("window.cascade", Layout::One),
        ] {
            shell.dispatch(command);
            assert_eq!(shell.tiles.layout, layout, "{command}");
        }
        shell.dispatch("window.close_documents");
        assert!(shell.tiles.closing.as_ref().is_some_and(HashSet::is_empty), "nothing is ticked at first");
        let (open, key) = (shell.docs.len(), shell.docs[0].key.clone());
        shell.dt_close_docs(vec![key.clone()]);
        assert_eq!(shell.docs.len(), open - 1);
        assert!(shell.docs.iter().all(|d| d.key != key));
        while shell.docs.len() > 1 {
            let key = shell.docs[0].key.clone();
            shell.dt_close_docs(vec![key]);
        }
        shell.dispatch("window.tile");
        assert_eq!(shell.tiles.layout, Layout::One, "one document has nothing to tile with");
    }
}
