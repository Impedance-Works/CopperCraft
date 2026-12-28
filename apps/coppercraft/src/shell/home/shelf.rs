//! Home for somebody new: the ways to begin, finished boards standing on a shelf, and the rest of
//! the examples.

use super::*;

impl Shell {
    pub(super) fn home_shelf(&mut self, ui: &mut Ui) -> Option<Act> {
        let t = Tokens::get();
        let mut act = None;
        let full = ui.available_width();
        let (margin, gap) = margins(full);
        let width = full - 2.0 * margin;
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.add_space(margin);
            column(ui, width, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(RichText::new("Get started with CopperCraft").font(title_font(ui, 32.0)).color(t.text));
                ui.label(RichText::new("Start with an empty project, or open a finished board and look around.").size(16.0).color(t.file_dim));
                ui.add_space(10.0);
                let cols = if width >= 1150.0 { 4 } else if width >= 560.0 { 2 } else { 1 };
                // The main one is a little wider when all are in one row.
                let more = if cols == 4 { 0.15 } else { 0.0 };
                let w = (width - 12.0 * (cols - 1) as f32) / (cols as f32 + more);
                for (row, part) in STARTS.chunks(cols).enumerate() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for (i, s) in part.iter().enumerate() {
                            let main = row == 0 && i == 0;
                            if start_tile(ui, s, main, vec2(if main { w * (1.0 + more) } else { w }, 72.0)) {
                                act = Some((s.act)());
                            }
                        }
                    });
                }
            });
        });
        ui.add_space(10.0);
        self.home_error(ui, margin);
        act = act.or(self.home_stage(ui, margin, gap));
        ui.add_space(16.0);
        let side = side_width(full);
        let left = side.map_or(width, |s| width - gap - s);
        let mut below = |shell: &mut Self, ui: &mut Ui| {
            ui.horizontal_top(|ui| {
                ui.add_space(margin);
                ui.spacing_mut().item_spacing.x = gap;
                column(ui, left, |ui| act = act.take().or(shell.home_more(ui, left)));
                if let Some(side) = side {
                    column(ui, side, |ui| {
                        act = act.take().or(shell.home_news(ui, side));
                    });
                }
            });
            if side.is_none() {
                ui.add_space(gap);
                ui.horizontal(|ui| {
                    ui.add_space(margin);
                    column(ui, width, |ui| {
                        act = act.take().or(shell.home_news(ui, width));
                    });
                });
            }
        };
        below(self, ui);
        ui.add_space(24.0);
        act
    }

    /// The featured examples, standing on a shelf that runs across the page.
    fn home_stage(&mut self, ui: &mut Ui, margin: f32, gap: f32) -> Option<Act> {
        let t = Tokens::get();
        let mut act = None;
        let full = ui.available_width();
        let col = (full - 2.0 * margin - gap * (FEATURED.len() - 1) as f32) / FEATURED.len() as f32;
        let art = (col * 0.5).clamp(120.0, 290.0);
        // The button goes under the words when they have no room beside it.
        let stacked = col < 380.0;
        let (top, caption) = (art + 44.0, if stacked { 118.0 } else { 80.0 });
        let (r, _) = ui.allocate_exact_size(vec2(full, top + caption), Sense::hover());
        let ledge = r.top() + top;
        let p = ui.painter();
        p.rect_filled(r, 0.0, t.file_background.lerp_to_gamma(Color32::BLACK, if ui.visuals().dark_mode { 0.2 } else { 0.04 }));
        // One mesh for the dots: there are over a thousand.
        let mut dots = egui::Mesh::default();
        let mut y = r.top() + 10.0;
        while y < ledge {
            let mut x = r.left() + 10.0;
            while x < r.right() {
                dots.add_colored_rect(Rect::from_center_size(pos2(x, y), Vec2::splat(2.0)), t.file_border);
                x += 20.0;
            }
            y += 20.0;
        }
        p.add(egui::Shape::mesh(dots));
        p.rect_filled(Rect::from_min_max(pos2(r.left(), ledge), r.max), 0.0, t.file_surface);
        p.hline(r.x_range(), ledge + 1.0, Stroke::new(3.0, COPPER));
        p.hline(r.x_range(), r.top(), Stroke::new(1.0, t.file_border));
        p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.file_border));
        line(ui, r.left() + margin, r.top() + 20.0, "Example boards", title_font(ui, 17.0), t.text, col);
        for (n, &i) in FEATURED.iter().enumerate() {
            let e = &EXAMPLES[i];
            let x = r.left() + margin + n as f32 * (col + gap);
            let area = Rect::from_min_max(pos2(x, r.top() + 34.0), pos2(x + col, r.bottom() - 4.0));
            let resp = named(ui.interact(area, ui.scope_id().with(("featured", i)), Sense::click()), &format!("Open {}: {}", e.name, e.about));
            let hover = resp.hovered() || resp.has_focus();
            if let Some(tex) = &self.home.examples[i] {
                let lift = if hover { 4.0 } else { 0.0 };
                contain(ui, tex, Rect::from_min_max(pos2(x, ledge + 8.0 - lift - art), pos2(x + col, ledge + 8.0 - lift)), true);
            }
            let words = if stacked { col } else { col - 110.0 };
            line(ui, x, ledge + 24.0, e.name, title_font(ui, if col >= 380.0 { 19.0 } else { 16.0 }), t.text, words);
            let about = wrapped(ui, e.about, 13.0, t.file_dim, words, 2);
            ui.painter().galley(pos2(x, ledge + 38.0), about, t.file_dim);
            let at = if stacked { pos2(x, ledge + 80.0) } else { pos2(x + col - 90.0, ledge + 20.0) };
            let button = Rect::from_min_size(at, vec2(90.0, 30.0));
            let ink = start_colours(ui, button, &resp, n == 0);
            ui.painter().text(button.center(), Align2::CENTER_CENTER, "Open", FontId::proportional(14.0), ink);
            if resp.on_hover_text(format!("{}\n{}", e.name, e.about)).clicked() {
                act = Some(Act::Example(i));
            }
        }
        act
    }

    /// Below the shelf: the other examples, Learn and the shortcuts.
    fn home_more(&mut self, ui: &mut Ui, width: f32) -> Option<Act> {
        let t = Tokens::get();
        let mut act = None;
        heading_with(ui, "More examples", |ui| ui.label(RichText::new("Already on this computer").color(t.file_dim)));
        let w = ((width - 12.0 * 2.0) / 3.0).clamp(130.0, 300.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for i in other_examples() {
                let e = &EXAMPLES[i];
                let pic = (w * 0.4).round();
                let resp = button_area(ui, vec2(w, pic + 22.0), &format!("Open {}: {}", e.name, e.about));
                let r = resp.rect;
                let top = Rect::from_min_size(r.min, vec2(w, pic));
                frame(ui, top, &resp, t.file_surface);
                if let Some(tex) = &self.home.examples[i] {
                    contain(ui, tex, top.shrink(6.0), false);
                }
                line(ui, r.left(), r.bottom() - 8.0, e.name, FontId::proportional(13.0), t.text, w);
                if resp.on_hover_text(format!("{}\n{}", e.name, e.about)).clicked() {
                    act = Some(Act::Example(i));
                }
            }
        });
        ui.add_space(10.0);
        let two = width >= 760.0;
        let learn_w = if two { 340.0 } else { width };
        let keys = |ui: &mut Ui, w: f32| {
            column(ui, w, |ui| {
                heading(ui, "Shortcuts");
                shortcuts(ui, w >= 500.0);
            });
        };
        if two {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                column(ui, learn_w, |ui| {
                    heading(ui, "Learn");
                    act = act.take().or(learn(ui));
                });
                keys(ui, width - learn_w - 24.0);
            });
        } else {
            heading(ui, "Learn");
            act = act.take().or(learn(ui));
            keys(ui, width);
        }
        act
    }
}
