//! The Gerber preview, as Altium's CAMtastic view: File > Open of a fab zip, a folder or a single
//! Gerber or drill file, or Preview beside an Export Set's results, opens a read-only document that
//! draws the files themselves (read back by `coppercraft_gerber::read`, not the board they came from), with
//! a switch for each layer and a top and a bottom view. Nothing here changes the design.

use super::{DocKind, Page, Shell};
use coppercraft_gerber::read::{self, Kind, Layer};
use coppercraft_render::gerber::{self as gr, Px};
use egui::{Color32, Rect, Sense, Ui, pos2, vec2};
use std::path::{Path, PathBuf};

/// The key of the picture drawn for this view.
type ShotKey = (u32, u32, i64, i64, Vec<bool>, bool, u64);

/// The picture last drawn: the view it was drawn for and the area of the files it covers.
struct Shot {
    key: ShotKey,
    world: coppercraft_model::geom::Rect,
    tex: egui::TextureHandle,
}

/// The key of the picture for this view: its size and place, the layers shown, the side and the
/// number of files.
fn shot_key(w: u32, h: u32, zoom: f32, centre: egui::Pos2, shown: &[bool], bottom: bool, layers: usize) -> ShotKey {
    (w, h, (zoom * 1000.0) as i64, ((centre.x * 1000.0) as i64) << 1 ^ (centre.y * 1000.0) as i64, shown.to_vec(), bottom, layers as u64)
}

/// One open preview.
struct Preview {
    path: PathBuf,
    layers: Vec<Layer>,
    shown: Vec<bool>,
    bottom: bool,
    shot: Option<Shot>,
}

#[derive(Default)]
pub(super) struct State {
    open: Vec<Preview>,
}

/// Does File > Open hand this to the preview rather than open it as a project?
pub(super) fn is_fab(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) || read::is_fab_file(&name)
}

/// The file name extensions File > Open offers for the preview.
pub(super) const EXTENSIONS: [&str; 13] = ["zip", "gbr", "drl", "gtl", "gbl", "gts", "gbs", "gto", "gbo", "gtp", "gbp", "gko", "gm1"];

impl State {
    pub(super) fn gv_path(&self, page: Page) -> Option<PathBuf> {
        self.open.get(page.gerber()?).map(|p| p.path.clone())
    }

    /// The tabs of the open previews.
    pub(super) fn docs(&self) -> Vec<(String, DocKind, Page)> {
        self.open.iter().enumerate().map(|(i, p)| (format!("{} (Gerber)", p.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), DocKind::Pcb, Page::Gerber(i))).collect()
    }
}

impl Shell {
    /// Open `path` (a zip, a folder or one file) in a preview tab, or show its tab if it is open.
    pub(super) fn gv_open(&mut self, path: PathBuf) {
        let layers = match read::read_path(&path) {
            // Altium's internal planes are negative: draw the copper they leave.
            Ok(mut l) => {
                coppercraft_outjob::compare::positive(&mut l);
                l
            }
            Err(e) => return self.messages.push(format!("Gerber preview: {e}")),
        };
        let skipped: usize = layers.iter().map(|l| l.skipped).sum();
        self.messages.push(format!("Gerber preview of {}: {} files{}", path.display(), layers.len(), if skipped > 0 { format!(", {skipped} commands not drawn (step and repeat or unknown)") } else { String::new() }));
        self.gv.open.retain(|p| p.path != path);
        let shown = layers.iter().map(|l| !matches!(l.kind, Kind::Paste | Kind::Other)).collect();
        self.gv.open.push(Preview { path, layers, shown, bottom: false, shot: None });
        let i = self.gv.open.len() - 1;
        self.rebuild_docs();
        if let Some(d) = self.docs.iter().position(|d| d.page == Page::Gerber(i)) {
            self.active = d;
            self.home.active = false;
            self.tool = super::tools::Tool::Select;
        }
    }

    /// Whether the tab at `i` is a Gerber preview.
    pub(super) fn gv_is(&self, i: usize) -> bool {
        self.docs.get(i).is_some_and(|d| d.page.gerber().is_some_and(|k| k < self.gv.open.len()))
    }

    /// Close the preview tab at `i`.
    pub(super) fn gv_close(&mut self, i: usize) {
        if let Some(k) = self.docs.get(i).and_then(|d| d.page.gerber()) {
            if k < self.gv.open.len() {
                self.gv.open.remove(k);
            }
            self.rebuild_docs();
        }
    }

    /// The canvas of a preview tab. False when the active tab is not one.
    pub(super) fn gv_canvas(&mut self, ui: &mut Ui, wheel_over_panel: bool) -> bool {
        if !self.gv_is(self.active) {
            return false;
        }
        let Some(k) = self.docs.get(self.active).and_then(|d| d.page.gerber()) else { return false };
        let full = ui.available_rect_before_wrap();
        // The layer list sits at the left of the area no panel covers, and Fit fills what is left of
        // it; before the panels are first laid out, wait a frame to fit.
        let free = super::docking::uncovered().map(|f| f.intersect(full)).filter(|f| f.width() > 80.0 && f.height() > 80.0);
        let room = free.unwrap_or(full);
        let side = Rect::from_min_size(pos2(room.min.x, full.min.y), vec2(220.0_f32.min(room.width() * 0.4), full.height()));
        let rect = Rect::from_min_max(pos2(side.max.x, full.min.y), full.max);
        let fit_to = Rect::from_min_max(pos2(side.max.x, room.min.y), room.max);
        let t = solidcraft_theme::Tokens::get();
        ui.painter().rect_filled(side, 0.0, t.file_background);
        let mut refit = false;
        if let Some(p) = self.gv.open.get_mut(k) {
            ui.scope_builder(egui::UiBuilder::new().max_rect(side.shrink(6.0)), |ui| {
                ui.strong(p.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                ui.weak("Read back from the files: what the fab will see");
                ui.horizontal(|ui| {
                    if ui.selectable_label(!p.bottom, "Top").on_hover_text("Look from above").clicked() {
                        p.bottom = false;
                    }
                    if ui.selectable_label(p.bottom, "Bottom").on_hover_text("Look from below: mirrored, bottom layers in front").clicked() {
                        p.bottom = true;
                    }
                    if ui.button("Fit").clicked() {
                        refit = true;
                    }
                });
                ui.horizontal(|ui| {
                    if ui.small_button("All").clicked() {
                        p.shown.iter_mut().for_each(|v| *v = true);
                    }
                    if ui.small_button("None").clicked() {
                        p.shown.iter_mut().for_each(|v| *v = false);
                    }
                    let side = if p.bottom { read::Side::Bottom } else { read::Side::Top };
                    if ui.small_button("This side").on_hover_text("Only this side's layers, the holes and the outline").clicked() {
                        for (v, l) in p.shown.iter_mut().zip(&p.layers) {
                            *v = l.side == side || matches!(l.kind, Kind::Drill | Kind::Profile);
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().id_salt("gerber-layers").auto_shrink([false, false]).show(ui, |ui| {
                    for (i, l) in p.layers.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let c = gr::colour(l);
                            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            ui.painter().rect_filled(r, 2.0, Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8));
                            let label = l.name.rsplit_once('-').filter(|(a, _)| !a.is_empty()).map_or(l.name.as_str(), |(_, b)| b);
                            ui.checkbox(&mut p.shown[i], label).on_hover_text(format!("{}\n{}{} objects", l.name, if l.function.is_empty() { String::new() } else { format!("{}\n", l.function) }, l.objs.len()));
                        });
                    }
                });
            });
        }
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        let Some((extent, bottom)) = self.gv.open.get(k).map(|p| (gr::extent(&p.layers), p.bottom)) else { return true };
        let doc = &mut self.docs[self.active];
        if free.is_none() && doc.fit.is_some() {
            ui.ctx().request_repaint();
        } else if (doc.fit.take().is_some() || refit) && !extent.is_empty() {
            let mil = |c: i64| c as f32 / crate::view::NM_PER_MIL;
            doc.zoom = (fit_to.width() / (mil(extent.width()) * 1.1)).min(fit_to.height() / (mil(extent.height()) * 1.1));
            // Centre the board in the free area, not in the whole canvas under the panels.
            let off = (fit_to.center() - rect.center()) / doc.zoom;
            let flip = if bottom { -1.0 } else { 1.0 };
            doc.centre = pos2(mil(extent.centre().x) - flip * off.x, mil(extent.centre().y) + off.y);
        }
        let flip = if bottom { -1.0 } else { 1.0 };
        let dragging = resp.dragged();
        super::pointer::show(&resp, wheel_over_panel, if dragging { super::pointer::Action::Panning } else { super::pointer::Action::CanPan });
        if dragging {
            doc.centre -= vec2(flip * resp.drag_delta().x, -resp.drag_delta().y) / doc.zoom;
        }
        let px_of = |zoom: f32, centre: egui::Pos2| {
            let c = coppercraft_model::geom::pt((centre.x * crate::view::NM_PER_MIL) as i64, (centre.y * crate::view::NM_PER_MIL) as i64);
            Px::centred(c, f64::from(zoom * ppp) / f64::from(crate::view::NM_PER_MIL), (rect.width() * ppp) as u32, (rect.height() * ppp) as u32, bottom)
        };
        let mut scrolling = false;
        if !wheel_over_panel && let Some(h) = resp.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                scrolling = true;
                let at = |zoom, centre| px_of(zoom, centre).point((h.x - rect.min.x) * ppp, (h.y - rect.min.y) * ppp);
                let before = at(doc.zoom, doc.centre);
                let zoom = (doc.zoom * (1.0 + scroll * 0.002)).clamp(0.002, 200.0);
                let after = at(zoom, doc.centre);
                doc.zoom = zoom;
                doc.centre += vec2((before.x - after.x) as f32, (before.y - after.y) as f32) / crate::view::NM_PER_MIL;
            }
        }
        let (zoom, centre) = (doc.zoom, doc.centre);
        let px = px_of(zoom, centre);
        let (w, h) = ((rect.width() * ppp) as u32, (rect.height() * ppp) as u32);
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, Color32::BLACK);
        let ctx = ui.ctx().clone();
        if let Some(pv) = self.gv.open.get_mut(k) {
            let key = shot_key(w, h, zoom, centre, &pv.shown, bottom, pv.layers.len());
            let stale = pv.shot.as_ref().is_none_or(|s| s.key != key);
            // Redraw once the view is still; while it moves, the last picture moves with it.
            let flipped = pv.shot.as_ref().is_some_and(|s| s.key.5 != bottom);
            if stale && (!(dragging || scrolling) || pv.shot.is_none() || flipped) && w > 0 && h > 0 {
                // Bottom first from above, top first from below; holes and outline last.
                let rank = |l: &Layer| match (l.kind, l.side, bottom) {
                    (Kind::Drill | Kind::Profile, ..) => 9,
                    (_, read::Side::Bottom, false) | (_, read::Side::Top, true) => 0,
                    (_, read::Side::Inner | read::Side::Both, _) => 1,
                    _ => 2,
                };
                // `read::order` lists the stack from the top down: from above, the far side's legend
                // is drawn first, so reverse it; from below, the top legend is the farthest.
                let mut order: Vec<(usize, &Layer)> = pv.layers.iter().enumerate().filter(|(i, _)| pv.shown[*i]).collect();
                if !bottom {
                    order.reverse();
                }
                order.sort_by_key(|(_, l)| rank(l));
                let list: Vec<(&Layer, u32, u8)> = order.iter().map(|(_, l)| (*l, gr::colour(l), gr::alpha(l))).collect();
                if let Some(pm) = gr::picture(&list, &px, w, h, 0x000000) {
                    let img = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], pm.data());
                    let world = coppercraft_model::geom::Rect::new(px.point(0.0, 0.0), px.point(w as f32, h as f32));
                    let world = coppercraft_model::geom::Rect::new(coppercraft_model::geom::pt(world.min.x.min(world.max.x), world.min.y.min(world.max.y)), coppercraft_model::geom::pt(world.min.x.max(world.max.x), world.min.y.max(world.max.y)));
                    match &mut pv.shot {
                        Some(s) => {
                            s.tex.set(img, egui::TextureOptions::LINEAR);
                            (s.key, s.world) = (key, world);
                        }
                        None => pv.shot = Some(Shot { key, world, tex: ctx.load_texture(format!("gerber-{k}"), img, egui::TextureOptions::LINEAR) }),
                    }
                }
            } else if stale {
                ctx.request_repaint();
            }
            if let Some(s) = &pv.shot {
                // The picture's corners where the current view puts them.
                let to_screen = |q: coppercraft_model::geom::Point| {
                    let (x, y) = px.xy(q);
                    pos2(rect.min.x + x / ppp, rect.min.y + y / ppp)
                };
                let (a, b) = (to_screen(s.world.min), to_screen(s.world.max));
                // The picture was drawn through the same mirror, so it needs no flip of its own.
                p.image(s.tex.id(), Rect::from_two_pos(a, b), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        if let Some(hp) = resp.hover_pos() {
            let q = px.point((hp.x - rect.min.x) * ppp, (hp.y - rect.min.y) * ppp);
            let txt = format!("X {:.3} mm  Y {:.3} mm{}", q.x as f64 / 1e6, q.y as f64 / 1e6, if bottom { "  (from below)" } else { "" });
            p.text(rect.left_bottom() + vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, txt, egui::FontId::monospace(12.0), Color32::from_gray(0xC0));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fab_files_and_zips_go_to_the_preview_and_projects_do_not() {
        for f in ["x/Board.zip", "Board-F_Cu.gbr", "Board-PTH.drl", "OLD.GTL", "a.gm1"] {
            assert!(is_fab(Path::new(f)), "{f}");
        }
        for f in ["Board.ccprj", "Board.ccpcb", "design.json", "Board.PcbDoc"] {
            assert!(!is_fab(Path::new(f)), "{f}");
        }
    }

    #[test]
    fn the_picture_key_tells_layers_past_64_apart() {
        let shown = vec![true; 70];
        let at = egui::pos2(0.0, 0.0);
        let base = shot_key(100, 100, 1.0, at, &shown, false, shown.len());
        for i in [0, 63, 64, 69] {
            let mut changed = shown.clone();
            changed[i] = false;
            assert_ne!(base, shot_key(100, 100, 1.0, at, &changed, false, changed.len()), "toggling layer {i} redraws the picture");
        }
    }
}
