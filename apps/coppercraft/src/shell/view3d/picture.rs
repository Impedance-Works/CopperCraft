//! Drawing a 3D scene in a rectangle of the window and turning it with the mouse: shared by the
//! board and footprint tabs and by [`super::Inset`].

use super::{backdrop, gpu, place};
use coppercraft_3d::{Board3d, Camera};
use egui::{Color32, Rect, TextureHandle, TextureOptions, Ui, pos2};
use std::sync::Arc;
use std::time::Instant;

/// A scene's picture in the window, and what it was drawn from.
#[derive(Default)]
pub(super) struct Picture {
    /// The scene as drawn, with the selection lit, and the edits and selection it shows.
    shown: Option<(u64, Arc<Board3d>)>,
    tex: Option<TextureHandle>,
    /// What the texture shows: camera, size and edit count; a change draws again.
    drawn: Option<(String, bool)>,
    /// The board's meshes on the GPU, when eframe draws with wgpu.
    gpu: Option<gpu::Gpu>,
}

/// One drawing of a [`Picture`].
pub(super) struct Draw<'a> {
    pub b3: &'a Arc<Board3d>,
    pub cam: &'a Camera,
    /// Counts the builds, so a scene built again draws again.
    pub rev: u64,
    /// The selected parts.
    pub lit: &'a [usize],
    /// Show the parts too, not only the board.
    pub bodies: bool,
    /// The view moves: a quick picture will do.
    pub rough: bool,
    /// Wait for the GPU to finish (timing runs).
    pub wait: bool,
    /// Log what each stage costs, and the highlight.
    pub time: bool,
    pub reselect: bool,
}

impl Picture {
    /// What it holds on the GPU.
    pub fn gpu_bytes(&self) -> u64 {
        self.gpu.as_ref().map_or(0, |g| g.bytes())
    }

    /// Draw the scene over `rect`. Gives how it was drawn and whether the scene is new.
    pub fn paint(&mut self, ui: &Ui, rect: Rect, rs: Option<eframe::egui_wgpu::RenderState>, d: &Draw) -> (&'static str, bool) {
        let (p, ppp) = (ui.painter_at(rect), ui.ctx().pixels_per_point());
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if let Some(rs) = rs {
            // On the GPU: the meshes go up once per build; a new camera or selection only redraws.
            let t = Instant::now();
            let fresh = self.gpu.as_ref().is_none_or(|g| g.scene != d.rev);
            let g = self.gpu.get_or_insert_with(|| gpu::Gpu::new(&rs, d.b3, d.rev));
            g.set_scene(d.b3, d.rev);
            if d.time && fresh {
                eprintln!("3d-timing upload {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
            }
            let t = Instant::now();
            g.set_lit(d.lit);
            if d.time && d.reselect {
                eprintln!("3d-timing highlight {:.3} ms", t.elapsed().as_secs_f64() * 1000.0);
            }
            let (w, h) = ((rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32);
            backdrop(&p, rect);
            // Drawn every frame: the texture is the GPU's own and a redraw costs microseconds.
            let id = g.draw(d.b3, d.cam, [w, h], d.bodies, d.wait);
            p.image(id, rect, whole, Color32::WHITE);
            return ("gpu", fresh);
        }
        // Without wgpu, the CPU picture: at half resolution while it moves, sharp once it stops.
        let scene = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (d.rev, d.lit, d.bodies).hash(&mut h);
            h.finish()
        };
        let cam = d.cam;
        let key = format!("{:?} {:?} {scene}", (cam.target, cam.yaw, cam.pitch, cam.roll, cam.distance), rect.size());
        let scale = if d.rough { 0.5 } else { ppp.min(2.0) };
        let (w, h) = ((rect.width() * scale).round().max(1.0) as usize, (rect.height() * scale).round().max(1.0) as usize);
        let fresh = self.shown.as_ref().is_none_or(|(k, _)| *k != scene);
        if self.tex.is_none() || self.drawn.as_ref().is_none_or(|(k, r)| *k != key || (*r && !d.rough)) {
            if fresh {
                self.shown = Some((scene, match (d.bodies, d.lit) {
                    (false, _) => Arc::new(coppercraft_3d::without_bodies(d.b3)),
                    (true, []) => d.b3.clone(),
                    (true, lit) => Arc::new(coppercraft_3d::highlighted(d.b3, lit)),
                }));
            }
            let shown = self.shown.as_ref().map_or(d.b3, |(_, b3)| b3);
            let canvas = coppercraft_3d::render(shown, cam, w, h);
            let img = egui::ColorImage::from_rgba_unmultiplied([canvas.w, canvas.h], &canvas.rgba);
            match self.tex.as_mut() {
                Some(t) => t.set(img, TextureOptions::LINEAR),
                None => self.tex = Some(ui.ctx().load_texture("board-3d", img, TextureOptions::LINEAR)),
            }
            self.drawn = Some((key, d.rough));
            if d.rough {
                ui.ctx().request_repaint();
            }
        }
        if let Some(t) = &self.tex {
            p.image(t.id(), rect, whole, Color32::WHITE);
        }
        ("cpu", fresh)
    }
}

/// The ray under the cursor in a view of `rect`.
pub(super) fn ray(cam: &Camera, rect: Rect, at: egui::Pos2) -> (coppercraft_3d::Vec3, coppercraft_3d::Vec3) {
    cam.ray(f64::from(at.x - rect.min.x), f64::from(at.y - rect.min.y), f64::from(rect.width()), f64::from(rect.height().max(1.0)))
}

/// Turn by a drag about `pivot`, which keeps its place on screen. It goes on over the top and
/// under the bottom: every side of the board can be turned to.
pub(super) fn turn(cam: &mut Camera, dx: f64, dy: f64, pivot: coppercraft_3d::Vec3) {
    let keep = cam.frame_coords(pivot);
    cam.orbit_unlimited_through_roll(dx, dy);
    cam.place(pivot, keep);
}

/// Altium's 3D mouse: Shift+right-drag orbits about the point under the cursor, Ctrl+right-drag
/// zooms, right-drag pans, and with `wheel` the wheel zooms. `left_turns`: a plain drag orbits
/// too. True while a drag moves the view.
pub(super) fn mouse(ui: &Ui, resp: &egui::Response, cam: &mut Camera, pivot: &mut Option<coppercraft_3d::Vec3>, b3: &Board3d, wheel: bool, left_turns: bool) -> bool {
    use egui::PointerButton::{Primary, Secondary};
    let (rect, h) = (resp.rect, f64::from(resp.rect.height().max(1.0)));
    let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
    // On the face that is seen, and never far from the board, however flat the view.
    let anchor = |cam: &Camera, at: egui::Pos2| place::nearest(b3, ray(cam, rect, at));
    let turning = left_turns && resp.dragged_by(Primary);
    if resp.drag_started_by(Secondary) {
        *pivot = resp.interact_pointer_pos().map(|p| anchor(cam, p));
    }
    let moving = turning || resp.dragged_by(Secondary);
    if moving {
        let d = resp.drag_delta();
        let (x, y) = (f64::from(d.x), f64::from(d.y));
        if turning {
            turn(cam, x, y, coppercraft_3d::centre(b3));
        } else if shift {
            turn(cam, x, y, pivot.unwrap_or_else(|| coppercraft_3d::centre(b3)));
        } else if ctrl {
            cam.zoom_at((1.0 + y * 0.01).clamp(0.5, 2.0), *pivot);
        } else {
            cam.pan(x, y, h);
        }
    }
    if wheel && let Some(hover) = resp.hover_pos() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            let a = anchor(cam, hover);
            cam.zoom_at((1.0 - f64::from(scroll) * 0.002).clamp(0.5, 2.0), Some(a));
        }
    }
    moving
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_3d::Vec3;

    /// #1351: turning goes past both poles, and the pivot stays where it is on screen.
    #[test]
    fn a_turn_goes_on_past_the_poles_and_keeps_the_pivot() {
        let mut cam = Camera::default();
        cam.set_view(coppercraft_3d::StandardView::Top);
        let pivot = Vec3::new(7.0, -3.0, 1.6);
        let screen = |c: &Camera| c.to_screen(pivot, 600.0, 400.0, 100.0).map(|(x, y, _)| (x, y)).unwrap();
        let was = screen(&cam);
        for dy in [10.0, -10.0] {
            let (mut below, mut inverted) = (false, false);
            // Two whole turns of a drag, up and then down.
            for _ in 0..160 {
                turn(&mut cam, 0.0, dy, pivot);
                below |= cam.pitch < 0.0;
                inverted |= cam.basis().1.z < -0.5;
                let now = screen(&cam);
                assert!((now.0 - was.0).abs() < 1e-6 && (now.1 - was.1).abs() < 1e-6, "{now:?} for {was:?}");
            }
            assert!(below && inverted, "{dy}: {cam:?}");
        }
    }
}
