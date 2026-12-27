//! A small 3D view inside a dialog, of a scene the dialog gives it: the Footprint Wizard's 3D
//! preview. The scene is built on a worker thread, one at a time, and the last one stays on
//! screen until the next is ready, so typing never waits for it.

use super::{Board3d, BodyCache, Camera, Draw, Job, Picture, SceneBuild, Source, Update, backdrop, complete, models, mouse, st};
use crate::shell::pointer;
use coppercraft_model::pcb::Footprint;
use egui::{Align2, Color32, FontId, Rect, Sense, Ui, UiBuilder, Vec2, vec2};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
pub(in crate::shell) struct Inset {
    /// The footprint asked for last, and how many came before it.
    asked: Option<Footprint>,
    key: u64,
    job: Option<(u64, Job<SceneBuild>)>,
    built: Option<(u64, Arc<Board3d>)>,
    failed: Option<u64>,
    cache: BodyCache,
    /// Counts the builds.
    rev: u64,
    /// The camera, and the one that fits the scene it looks at.
    cam: Option<(Camera, Camera)>,
    pivot: Option<coppercraft_3d::Vec3>,
    picture: Picture,
    models_seen: u64,
}

impl Inset {
    /// Draw `footprint` over `rect`: `source` gives the board to build when it is a new one.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, footprint: &Footprint, source: impl FnOnce() -> Option<Source>) {
        if self.asked.as_ref() != Some(footprint) {
            self.asked = Some(footprint.clone());
            self.key += 1;
        }
        let key = self.key;
        let resp = ui.interact(rect, ui.scope_id().with("inset3d"), Sense::click_and_drag());
        self.poll(f64::from(rect.width() / rect.height().max(1.0)));
        if models().pending() > 0 {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        // A model read since the last build shows in the next.
        let arrived = models().generation() != self.models_seen;
        let wanted = arrived || self.built.as_ref().is_none_or(|(k, _)| *k != key);
        if self.job.is_none() && self.failed != Some(key) && wanted && let Some(source) = source() {
            if arrived {
                self.cache.retry();
            }
            self.models_seen = models().generation();
            let cache = std::mem::take(&mut self.cache);
            self.job = Some((key, Job::start("Building the 3D view", ui.ctx(), move |_| complete(source, cache))));
        }
        let p = ui.painter_at(rect);
        if self.failed == Some(key) {
            backdrop(&p, rect);
            let room = Rect::from_center_size(rect.center(), vec2(rect.width() - 40.0, 90.0));
            ui.scope_builder(UiBuilder::new().max_rect(room).layout(egui::Layout::top_down(egui::Align::Center)), |ui| {
                ui.visuals_mut().override_text_color = Some(Color32::from_gray(0xDF));
                ui.label("This computer could not make the 3D view.\nThe 2D view shows the same footprint.");
                ui.add_space(8.0);
                if ui.button("Try again").clicked() {
                    self.failed = None;
                }
            });
            return;
        }
        let (Some((_, b3)), Some((cam, _))) = (&self.built, &mut self.cam) else {
            backdrop(&p, rect);
            p.text(rect.center(), Align2::CENTER_CENTER, "Building 3D view\u{2026}", FontId::proportional(13.0), Color32::from_gray(0xDF));
            return;
        };
        let moving = mouse(ui, &resp, cam, &mut self.pivot, b3, true, true);
        pointer::show(&resp, false, if moving { pointer::Action::Panning } else { pointer::Action::Idle });
        let scroll = ui.input(|i| i.smooth_scroll_delta) != Vec2::ZERO && resp.hovered();
        if scroll {
            // The wheel zooms here: what the view sits in must not scroll too.
            ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
        }
        let rs = st().rs.clone();
        self.picture.paint(ui, rect, rs, &Draw { b3, cam, rev: self.rev, lit: &[], bodies: true, rough: moving || scroll, wait: false, time: false, reselect: false });
        p.text(rect.left_bottom() + vec2(10.0, -8.0), Align2::LEFT_BOTTOM, "Drag to turn, scroll to zoom", FontId::proportional(11.0), Color32::from_gray(0xB8));
    }

    fn poll(&mut self, aspect: f64) {
        let Some((key, job)) = &mut self.job else { return };
        let Some(Update::Done(result)) = job.poll() else { return };
        match result {
            Ok(SceneBuild { scene, cache, .. }) => {
                let fit = coppercraft_3d::camera(&scene, "", aspect).unwrap_or_default();
                // The same side and zoom as before, on a footprint that may have grown.
                let cam = self.cam.take().map_or(fit, |(old, was)| Camera {
                    target: fit.target + (old.target - was.target),
                    distance: fit.distance * old.distance / was.distance.max(1e-9),
                    ..old
                });
                self.cam = Some((cam, fit));
                self.cache = cache;
                self.rev += 1;
                self.built = Some((*key, Arc::new(scene)));
            }
            _ => self.failed = Some(*key),
        }
        self.job = None;
    }
}

#[cfg(test)]
impl Inset {
    /// The scene on screen, and whether it is the footprint asked for last.
    pub fn on_screen(&self) -> Option<(Arc<Board3d>, bool)> {
        self.built.as_ref().map(|(k, b)| (b.clone(), *k == self.key))
    }

    pub fn camera(&self) -> Option<Camera> {
        self.cam.map(|c| c.0)
    }

    /// As when the worker stops: its thread died.
    pub fn fail(&mut self) {
        self.failed = Some(self.key);
    }
}
