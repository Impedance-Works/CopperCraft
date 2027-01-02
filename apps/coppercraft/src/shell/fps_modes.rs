//! The parts of a `COPPERCRAFT_FPS` run that go through real input, and the stage "panels": the ui
//! outside the canvas. What comes after the ui is timed in fps_paint.rs.
use super::{Shell, stages};
use eframe::App as _;
use std::time::Instant;

/// The zoom a `zoom` run ends at, in px per mil: a small pad fills a good part of the view.
const CLOSE: f32 = 10.0;
/// Frames of a `zoom` run from the whole board to the pad, and as many back.
const WAY: u32 = 60;

/// The point a run is about, from COPPERCRAFT_FPS_AT=x,y in mils.
pub(super) fn fps_at() -> Option<egui::Pos2> {
    let v = std::env::var("COPPERCRAFT_FPS_AT").ok()?;
    let (x, y) = v.split_once(',')?;
    Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Where the pointer of a `move` run is on frame `k`, in mils: round the point, 100 to 300 px out.
pub(super) fn path(k: u32, centre: egui::Pos2, zoom: f32) -> egui::Pos2 {
    let t = k as f32 * 0.07;
    fps_at().unwrap_or(centre) + egui::vec2(t.cos(), t.sin()) * (200.0 + 100.0 * (t * 0.37).sin()) / zoom
}

impl Shell {
    /// The frame of the whole window. While a run counts, the ui outside the canvas is a stage.
    pub fn timed_ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if !stages::on() {
            return self.ui(ui, frame);
        }
        let drawn = |s: &Self| s.dev.fps.as_ref().map_or(0, |f| f.canvas.len());
        let (began, before) = (Instant::now(), drawn(self));
        self.ui(ui, frame);
        if let Some(f) = self.dev.fps.as_ref() {
            let canvas: f32 = f.canvas.get(before..).unwrap_or_default().iter().sum();
            stages::add("panels", began.elapsed().as_secs_f64() * 1000.0 - canvas as f64);
        }
    }

    /// The pointer and wheel of this frame of a `zoom` or `move` run.
    pub(super) fn fps_raw(&self, raw: &mut egui::RawInput) {
        let Some(f) = self.dev.fps.as_ref().filter(|f| f.left > 0) else { return };
        let (Some((c, z)), Some((canvas, _))) = (f.base, self.docs.get(self.active).and_then(|d| d.drawn)) else { return };
        let k = f.total - f.left;
        let at = match f.mode.as_str() {
            "zoom" => fps_at().unwrap_or(c),
            "move" => path(k, c, z),
            _ => return,
        };
        raw.focused = true;
        raw.events.push(egui::Event::PointerMoved(canvas.center() + egui::vec2(at.x - c.x, c.y - at.y) * z));
        if f.mode == "zoom" {
            // As fingers on a trackpad, which egui does not smooth: every run then draws the same views.
            let turn = (CLOSE / z).ln() / WAY as f32 / super::WHEEL;
            let delta = egui::vec2(0.0, if (k - 1) / WAY % 2 == 0 { turn } else { -turn });
            let wheel = |phase| egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, phase, source: egui::MouseWheelSource::Trackpad, modifiers: egui::Modifiers::NONE };
            if k == 1 {
                raw.events.push(wheel(egui::TouchPhase::Start));
            }
            raw.events.push(wheel(egui::TouchPhase::Move));
        }
    }
}
