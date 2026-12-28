//! File > Page Setup and Print Preview for schematics: paper, orientation, scale, margins and
//! colour set. The same settings go to Print and Schematic PDF (`export.pdf.schematic`), and the
//! preview draws each sheet on the paper they describe, starting at the current one.

use super::dialog::{self, Part, Popup, Size, button};
use super::{Shell, prefs};
use coppercraft_outjob::{ColourSet, Orientation, Paper, ScaleMode, SchematicPdfSettings};
use egui::{Color32, Stroke, vec2};

const PT_PER_NM: f32 = 72.0 / 25.4 / 1_000_000.0;

#[derive(Default)]
pub struct PageSetup {
    pub setup_open: bool,
    pub preview_open: bool,
    pub settings: SchematicPdfSettings,
    /// The sheet the preview is on.
    page: usize,
    /// The sheet picture the preview shows, with what it was made from.
    tex: Option<((usize, ColourSet, u64), egui::TextureHandle, (f32, f32))>,
}

impl PageSetup {
    /// The Page Setup saved with the preferences.
    pub fn remembered() -> Self {
        Self { settings: prefs::get().page, ..Default::default() }
    }

    pub(super) fn forget(&mut self) {
        self.tex = None;
    }
}

/// The preview's popup id.
const PREVIEW: &str = "print-preview";

impl Shell {
    /// The engine parameters for a schematic PDF with the Page Setup applied.
    pub(super) fn page_setup_params(&self, mut p: serde_json::Value) -> serde_json::Value {
        if let (Some(o), Ok(serde_json::Value::Object(s))) = (p.as_object_mut(), serde_json::to_value(self.page.settings)) {
            o.extend(s);
        }
        p
    }

    /// File > Page Setup and Print Preview. False for any other command.
    pub(super) fn page_setup_command(&mut self, command: &str) -> bool {
        let open = match command {
            "app.page_setup" => &mut self.page.setup_open,
            "app.print_preview" if self.board_index().is_none() => &mut self.page.preview_open,
            _ => return false,
        };
        if self.session.project.sheets.is_empty() {
            self.messages.push("Page Setup: add a schematic sheet first".into());
        } else {
            *open = true;
            self.page.page = self.sheet_index().unwrap_or(0);
        }
        true
    }

    /// Go `by` pages on in the preview, stopping at the first and last sheet.
    fn preview_turn(&mut self, by: isize) {
        self.page.page = self.page.page.saturating_add_signed(by).min(self.session.project.sheets.len().saturating_sub(1));
    }

    /// Screenshot hooks: `page:paper=A4`, `page:portrait`, `page:landscape`, `page:fit`, `page:percent=50`,
    /// `page:margin=10`, `page:mono`, `page:gray`, `page:colour`, `page:next`.
    pub(super) fn page_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("page:") else { return false };
        let s = &mut self.page.settings;
        match c {
            "next" => self.preview_turn(1),
            "portrait" => s.orientation = Orientation::Portrait,
            "landscape" => s.orientation = Orientation::Landscape,
            "fit" => s.scale_mode = ScaleMode::Fit,
            "mono" => s.colour_set = ColourSet::Mono,
            "gray" => s.colour_set = ColourSet::Gray,
            "colour" => s.colour_set = ColourSet::Colour,
            c => {
                if let Some(p) = c.strip_prefix("paper=") {
                    s.paper = Paper::ALL.into_iter().find(|x| x.label().eq_ignore_ascii_case(p)).unwrap_or_default();
                } else if let Some(n) = c.strip_prefix("percent=") {
                    (s.scale_mode, s.scale_percent) = (ScaleMode::Percent, n.parse().unwrap_or(100.0));
                } else if let Some(n) = c.strip_prefix("margin=") {
                    s.margin_mm = n.parse().unwrap_or(0.0);
                }
            }
        }
        true
    }

    pub(super) fn page_setup_window(&mut self, ctx: &egui::Context) {
        if self.page.setup_open {
            let (mut preview, mut close) = (false, false);
            let s = &mut self.page.settings;
            let shown = Popup { id: "page_setup", title: "Page Setup", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
                Part::Body => {
                    egui::Grid::new("page_setup_grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Paper");
                        egui::ComboBox::from_id_salt("page_paper").selected_text(s.paper.label()).show_ui(ui, |ui| {
                            for p in Paper::ALL {
                                ui.selectable_value(&mut s.paper, p, p.label());
                            }
                        });
                        ui.end_row();
                        ui.label("Orientation");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.orientation, Orientation::Auto, "As drawn");
                            ui.radio_value(&mut s.orientation, Orientation::Portrait, "Portrait");
                            ui.radio_value(&mut s.orientation, Orientation::Landscape, "Landscape");
                        });
                        ui.end_row();
                        ui.label("Scaling");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.scale_mode, ScaleMode::Fit, "Fit document on page");
                            ui.radio_value(&mut s.scale_mode, ScaleMode::Percent, "Scale");
                            ui.add_enabled(s.scale_mode == ScaleMode::Percent, egui::DragValue::new(&mut s.scale_percent).range(1.0..=1000.0).suffix(" %"));
                        });
                        ui.end_row();
                        ui.label("Margins");
                        ui.add(egui::DragValue::new(&mut s.margin_mm).range(0.0..=100.0).suffix(" mm"));
                        ui.end_row();
                        ui.label("Color set");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.colour_set, ColourSet::Colour, "Color");
                            ui.radio_value(&mut s.colour_set, ColourSet::Gray, "Gray");
                            ui.radio_value(&mut s.colour_set, ColourSet::Mono, "Mono");
                        });
                        ui.end_row();
                    });
                }
                Part::Buttons => {
                    close |= button(ui, "Close").clicked();
                    if button(ui, "Reset").clicked() {
                        *s = SchematicPdfSettings::default();
                    }
                    preview |= button(ui, "Print Preview...").clicked();
                }
                Part::Status => {}
            });
            self.page.preview_open |= preview;
            self.page.setup_open = !shown.close && !close;
        }
        // Saved once a drag has ended (or the dialog closed), not on every step of a drag.
        if !ctx.input(|i| i.pointer.any_down()) && self.page.settings != prefs::get().page
            && let Err(e) = prefs::set_page(self.page.settings)
        {
            self.messages.push(format!("Page Setup: could not remember the settings: {e}"));
        }
        if self.page.preview_open {
            self.page_preview(ctx);
        }
    }

    fn page_preview(&mut self, ctx: &egui::Context) {
        if self.session.project.sheets.is_empty() {
            self.page.preview_open = false;
            return;
        }
        self.preview_turn(0);
        let si = self.page.page;
        let (set, edits) = (self.page.settings, self.session.edits as u64);
        let key = (si, set.colour_set, edits);
        if self.page.tex.as_ref().is_none_or(|t| t.0 != key) {
            let sheet = &self.session.project.sheets[si];
            let extent = coppercraft_render::sheet_extent(sheet);
            let own = if sheet.size.x > 0 && sheet.size.y > 0 { (sheet.size.x as f32, sheet.size.y as f32) } else { (extent.width() as f32, extent.height() as f32) };
            self.page.tex = coppercraft_render::sheet_png(&self.session.project, si, 1400).ok().and_then(|png| image::load_from_memory(&png).ok()).map(|img| {
                let mut img = img.to_rgba8();
                let (w, h) = (img.width() as usize, img.height() as usize);
                if set.colour_set != ColourSet::Colour {
                    for px in img.pixels_mut() {
                        let l = coppercraft_render::pdf::tone(f32::from(px[0]) / 255.0, f32::from(px[1]) / 255.0, f32::from(px[2]) / 255.0, set.colour_set == ColourSet::Mono);
                        let v = (l * 255.0) as u8;
                        px.0 = [v, v, v, px[3]];
                    }
                }
                let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
                (key, ctx.load_texture("page_preview", ci, egui::TextureOptions::LINEAR), own)
            });
        }
        let (mut print, mut close, mut turn) = (false, false, 0);
        let name = self.session.project.sheets[si].name.clone();
        let total = self.session.project.sheets.len();
        let tex = self.page.tex.as_ref().map(|t| (t.1.clone(), t.2));
        let (tex, own) = match tex {
            Some((t, own)) => (Some(t), own),
            None => (None, (297_000_000.0, 210_000_000.0)),
        };
        let (ow, oh) = (own.0 * PT_PER_NM, own.1 * PT_PER_NM);
        let page = set.page_pt((ow, oh));
        let margin = set.margin_mm.max(0.0) * 72.0 / 25.4;
        let scale = coppercraft_render::pdf::place_scale((ow, oh), page, margin, (set.scale_mode == ScaleMode::Percent).then(|| set.scale_percent.max(1.0) / 100.0));
        let subtitle = format!("Page {} of {total}: {name}   |   {:.0} x {:.0} mm   |   scale {:.0} %", si + 1, page.0 * 25.4 / 72.0, page.1 * 25.4 / 72.0, scale * 100.0);
        let shown = Popup { id: PREVIEW, title: "Print Preview", subtitle: &subtitle, size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                // The body scrolls, so its own height has no end: fit the page to what shows of it.
                let avail = vec2(ui.available_width(), ui.clip_rect().height() - 16.0);
                let k = (avail.x / page.0).min(avail.y / page.1).max(0.05);
                let rect = ui.vertical_centered(|ui| ui.allocate_exact_size(vec2(page.0 * k, page.1 * k), egui::Sense::hover()).0).inner;
                let room = vec2((page.0 - 2.0 * margin).max(1.0), (page.1 - 2.0 * margin).max(1.0));
                let p = ui.painter_at(rect);
                p.rect_filled(rect, 0.0, Color32::WHITE);
                let inner = egui::Rect::from_min_size(rect.min + vec2(margin, margin) * k, room * k);
                p.rect_stroke(inner, 0.0, Stroke::new(1.0, Color32::from_gray(190)), egui::StrokeKind::Inside);
                let drawn = egui::Rect::from_center_size(rect.center(), vec2(ow, oh) * scale * k);
                match &tex {
                    Some(tex) => {
                        p.image(tex.id(), drawn, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => {
                        p.rect_stroke(drawn, 0.0, Stroke::new(1.0, Color32::from_gray(150)), egui::StrokeKind::Inside);
                    }
                }
                p.rect_stroke(rect, 0.0, Stroke::new(1.0, Color32::from_gray(90)), egui::StrokeKind::Inside);
            }
            Part::Buttons => {
                print = dialog::main_button(ui, "Print...", true).clicked();
                close = dialog::button(ui, "Close").clicked();
            }
            Part::Status => {
                for (text, by, on) in [("Previous", -1, si > 0), ("Next", 1, si + 1 < total)] {
                    if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                        turn = by;
                    }
                }
            }
        });
        if turn == 0 && total > 1 {
            turn = ctx.input(|i| isize::from(i.key_pressed(egui::Key::PageDown)) - isize::from(i.key_pressed(egui::Key::PageUp)));
        }
        self.preview_turn(turn);
        self.page.preview_open = !shown.close && !close;
        if print || shown.enter {
            self.print_pdf();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_preview_starts_at_the_current_sheet_and_turns_through_all_of_them() {
        let mut session = coppercraft_engine::session();
        for name in ["Main", "Power", "Radio"] {
            session.run("sch.sheet.add", json!({"name": name})).unwrap();
        }
        let mut s = Shell::new(&egui::Context::default(), None);
        s.np_use(session, String::new());
        s.pn_open_doc(crate::shell::DocKind::Schematic, 1);
        s.dispatch("app.print_preview");
        let mut turn = |by| {
            s.preview_turn(by);
            s.page.page
        };
        assert_eq!([0, 1, 1, -1, -1, -1].map(&mut turn), [1, 2, 2, 1, 0, 0]);
    }

    /// On the sheet's own paper the page was taken as nanometres and covered the whole screen.
    #[test]
    fn the_preview_fits_its_window() {
        let mut session = coppercraft_engine::session();
        session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        session.run("sch.place.net_label", json!({"sheet": 0, "at": ["500mil", "500mil"], "text": "D0"})).unwrap();
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.np_use(session, String::new());
        s.pn_open_doc(crate::shell::DocKind::Schematic, 0);
        s.dispatch("app.print_preview");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0));
        let sizes: Vec<_> = (0..20)
            .map(|_| {
                let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| s.page_preview(ui.ctx()));
                out.textures_delta.clear();
                ctx.memory(|m| m.area_rect(egui::Id::unique(("popup", PREVIEW)))).unwrap().size()
            })
            .collect();
        assert!((sizes[19] - sizes[2]).length() < 1.0 && sizes[19].x < 1010.0 && sizes[19].y < 690.0, "{sizes:?}");
        assert!(s.page.tex.is_some() && s.page.preview_open);
    }
}
