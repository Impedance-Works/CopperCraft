//! Below the first window of Home for somebody new: the other examples, Learn, the shortcuts and
//! What's new.

use super::*;

impl Shell {
    pub(super) fn home_shelf(&mut self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        let full = ui.available_width();
        let (margin, gap) = margins(full);
        let width = full - 2.0 * margin;
        ui.add_space(24.0);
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

    /// The other examples, Learn and the shortcuts.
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
                    contain(ui, tex, top.shrink(6.0));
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
