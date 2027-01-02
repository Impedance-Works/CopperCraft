//! A small frame timer and graph over the canvas, in development and beta builds only. It times
//! our own work each frame (not the gap between frames, and not the graphics card) and keeps the
//! last 240 frames in a fixed ring buffer. Nothing is drawn or timed when it is turned off, and it
//! never asks for a repaint of its own. `COPPERCRAFT_FRAME_TIMES=1` shows it in a headless picture
//! or timing run with a fixed set of made-up frames, so the picture is always the same.

use super::prefs;
use super::soon;
use egui::{Align2, Color32, FontId, Rect, Stroke, StrokeKind, TextureId, pos2, vec2};
use std::sync::Arc;

/// The View menu item that turns it off and on.
pub(super) const COMMAND: &str = "view.frame_times";
/// The number of frames kept and drawn.
pub(super) const FRAMES: usize = 240;
/// A frame slower than this is drawn in the warning colour.
pub(super) const BUDGET_MS: f32 = 16.7;
/// The top of the graph, from bottom to top.
pub(super) const SCALES: [f32; 5] = [20.0, 50.0, 100.0, 250.0, 1000.0];
const WIDTH: f32 = 280.0;
const GRAPH_H: f32 = 36.0;
const PAD: f32 = 8.0;
const GAP: f32 = 4.0;
const MARGIN: f32 = 10.0;
const HOVER: &str = "Time the app spent on each of the last 240 frames. Does not include the graphics card.";

/// `COPPERCRAFT_FRAME_TIMES=1` shows it in a headless run with fixed frames.
fn demo_env() -> bool {
    std::env::var("COPPERCRAFT_FRAME_TIMES").is_ok_and(|v| v == "1")
}

/// A headless picture or timing run, where the timer stays out unless asked for.
fn headless_env() -> bool {
    std::env::var_os("COPPERCRAFT_SHOT").is_some() || std::env::var_os("COPPERCRAFT_FPS").is_some()
}

/// Whether this build shows it at all: development and beta builds do, a normal release does not.
pub(super) fn available() -> bool {
    soon::shown()
}

/// Whether the View menu item has a tick.
pub(super) fn ticked(command: &str) -> bool {
    command == COMMAND && available() && (demo_env() || prefs::frame_times())
}

/// The last 240 frame times in ms, as a fixed ring buffer.
pub(super) struct Ring {
    frames: [f32; FRAMES],
    len: usize,
    next: usize,
}

impl Default for Ring {
    fn default() -> Self {
        Self { frames: [0.0; FRAMES], len: 0, next: 0 }
    }
}

impl Ring {
    pub(super) fn push(&mut self, ms: f32) {
        let ms = if ms.is_finite() && ms > 0.0 { ms } else { 0.0 };
        self.frames[self.next] = ms;
        self.next = (self.next + 1) % FRAMES;
        self.len = (self.len + 1).min(FRAMES);
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The newest frame, or none before the first.
    pub(super) fn newest(&self) -> Option<f32> {
        (self.len > 0).then(|| self.frames[(self.next + FRAMES - 1) % FRAMES])
    }

    /// The frames from oldest to newest.
    pub(super) fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        let start = (self.next + FRAMES - self.len) % FRAMES;
        (0..self.len).map(move |i| self.frames[(start + i) % FRAMES])
    }
}

/// One frame's line of numbers, in ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stats {
    pub now: f32,
    pub avg: f32,
    pub min: f32,
    pub max: f32,
}

/// The mean, smallest and largest of `frames` in ms. None when there are none.
pub(super) fn mean_min_max(frames: impl Iterator<Item = f32>) -> Option<(f32, f32, f32)> {
    let (mut count, mut sum, mut min, mut max) = (0usize, 0.0f32, f32::INFINITY, f32::NEG_INFINITY);
    for ms in frames.filter(|v| v.is_finite()) {
        count += 1;
        sum += ms;
        min = min.min(ms);
        max = max.max(ms);
    }
    (count > 0).then(|| (sum / count as f32, min, max))
}

/// Now, average, minimum and maximum over the frames kept, in ms.
pub(super) fn stats(ring: &Ring) -> Option<Stats> {
    let now = ring.newest()?;
    let (avg, min, max) = mean_min_max(ring.iter())?;
    Some(Stats { now, avg, min, max })
}

/// The smallest scale step that holds `max_ms`, or the top step when a frame is over it.
pub(super) fn scale_for(max_ms: f32) -> f32 {
    SCALES.iter().copied().find(|&s| max_ms <= s).unwrap_or(SCALES[SCALES.len() - 1])
}

/// A bar's height on a graph `height` high at `scale`, cut off at the top when over the scale.
pub(super) fn bar_height(ms: f32, scale: f32, height: f32) -> f32 {
    if !ms.is_finite() || ms <= 0.0 {
        return 0.0;
    }
    (ms / scale).clamp(0.0, 1.0) * height
}

/// A fixed set of frames for a repeatable picture.
fn demo_ring() -> Ring {
    let mut ring = Ring::default();
    for i in 0..FRAMES {
        let phase = (i % 60) as f32;
        let wave = 5.0 + 10.0 * (1.0 - (phase - 30.0).abs() / 30.0);
        let spike = if i % 30 == 17 { 22.0 } else if i % 45 == 5 { 9.0 } else { 0.0 };
        ring.push(wave + spike);
    }
    ring
}

/// Turn the timer off or on; what to say of it.
pub(super) fn toggle() -> String {
    let on = !prefs::frame_times();
    prefs::set_frame_times(on).map_or_else(|e| e, |()| format!("Frame times {}", if on { "on" } else { "off" }))
}

impl super::Shell {
    /// The timer over a sheet or board whose clear part is `free`.
    pub(super) fn draw_frame_times(&mut self, p: &egui::Painter, free: Rect) {
        if self.sheet_index().is_some() || self.board_index().is_some() {
            self.frame_times.draw(p, free);
        }
    }
}

pub(super) struct FrameTimes {
    ring: Ring,
    mesh: Arc<egui::Mesh>,
    demo: bool,
    headless: bool,
}

impl FrameTimes {
    pub(super) fn from_env() -> Self {
        let demo = demo_env();
        Self { ring: if demo { demo_ring() } else { Ring::default() }, mesh: Arc::new(egui::Mesh::default()), demo, headless: headless_env() }
    }

    fn on(&self) -> bool {
        available() && (self.demo || prefs::frame_times() && !self.headless)
    }

    /// Start timing this frame, unless off or showing the fixed set.
    pub(super) fn begin(&self) -> Option<std::time::Instant> {
        (self.on() && !self.demo).then(std::time::Instant::now)
    }

    /// Keep the time from `begin` to here as this frame's work.
    pub(super) fn end(&mut self, at: Option<std::time::Instant>) {
        if let Some(at) = at {
            self.ring.push(at.elapsed().as_secs_f32() * 1000.0);
        }
    }

    /// Draw the box in the bottom right of `free`, clear of the panels.
    pub(super) fn draw(&mut self, p: &egui::Painter, free: Rect) {
        if !self.on() {
            return;
        }
        let t = solidcraft_theme::Tokens::get();
        let width = WIDTH.min((free.width() - 2.0 * MARGIN).max(140.0));
        let height = PAD * 2.0 + GRAPH_H + GAP + t.font_micro + 3.0;
        let x = (free.right() - MARGIN - width).max(free.left() + MARGIN);
        let y = (free.bottom() - MARGIN - height).max(free.top() + MARGIN);
        let box_rect = Rect::from_min_size(pos2(x, y), vec2(width, height));
        let plot = Rect::from_min_size(pos2(box_rect.left() + PAD, box_rect.top() + PAD), vec2(box_rect.width() - 2.0 * PAD, GRAPH_H));
        let fill = Color32::from_rgba_unmultiplied(t.panel.r(), t.panel.g(), t.panel.b(), 200);
        p.rect(box_rect, t.radius_sm, fill, Stroke::new(1.0, t.border), StrokeKind::Inside);

        let numbers = stats(&self.ring);
        let scale = scale_for(numbers.map_or(0.0, |s| s.max));
        let budget_y = plot.bottom() - bar_height(BUDGET_MS, scale, plot.height());
        p.line_segment([pos2(plot.left(), budget_y), pos2(plot.right(), budget_y)], Stroke::new(1.0, t.warning.gamma_multiply(0.45)));

        let has_bars = {
            let mesh = Arc::make_mut(&mut self.mesh);
            mesh.vertices.clear();
            mesh.indices.clear();
            mesh.texture_id = TextureId::default();
            if mesh.vertices.capacity() < FRAMES * 4 {
                mesh.reserve_vertices(FRAMES * 4);
                mesh.reserve_triangles(FRAMES * 2);
            }
            let len = self.ring.len();
            let pitch = plot.width() / FRAMES as f32;
            let bar_w = (pitch * 0.75).max(0.5);
            for (i, ms) in self.ring.iter().enumerate() {
                let left = plot.left() + (FRAMES - len + i) as f32 * pitch;
                let h = bar_height(ms, scale, plot.height());
                if h <= 0.0 {
                    continue;
                }
                let bar = Rect::from_min_max(pos2(left, plot.bottom() - h), pos2(left + bar_w, plot.bottom()));
                mesh.add_colored_rect(bar, if ms > BUDGET_MS { t.warning } else { t.accent });
            }
            !mesh.is_empty()
        };
        if has_bars {
            p.add(egui::Shape::Mesh(self.mesh.clone()));
        }

        let (now, avg, min, max) = numbers.map_or((0.0, 0.0, 0.0, 0.0), |s| (s.now, s.avg, s.min, s.max));
        // A column each, so a number is read with the name before it and nothing moves as they change.
        for (i, (name, ms)) in [("now", now), ("avg", avg), ("min", min), ("max", max)].into_iter().enumerate() {
            let decimals = if ms < 100.0 { 1 } else { 0 };
            let unit = if i == 3 { " ms" } else { "" };
            let at = pos2(plot.left() + i as f32 * plot.width() / 4.0, plot.bottom() + GAP);
            p.text(at, Align2::LEFT_TOP, format!("{name} {ms:.decimals$}{unit}"), FontId::monospace(t.font_micro), t.text);
        }

        if !self.demo && !self.headless
            && let Some(ptr) = p.ctx().pointer_hover_pos().filter(|q| box_rect.contains(*q))
        {
            let _ = egui::Tooltip::always_open(p.ctx().clone(), p.layer_id(), egui::Id::unique("frame_times_tip"), ptr).at_pointer().show(|ui| {
                ui.label(HOVER);
                if let Some(why) = coppercraft_view::gpu::plain(ui.ctx()) {
                    ui.label(format!("Boards are drawn without the graphics card: {}.", why.why()));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Shell, outline::Ui};
    use egui::Pos2;

    fn text_shapes(out: &egui::FullOutput) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out_words = vec![];
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut out_words));
        out_words
    }

    fn has_command(menus: &[super::super::outline::Node], command: &str) -> bool {
        let mut all = vec![];
        menus.iter().for_each(|n| n.commands(&mut all));
        all.contains(&command)
    }

    #[test]
    fn one_frame_is_shown_as_itself() {
        let mut ring = Ring::default();
        assert_eq!((ring.len(), ring.newest(), stats(&ring)), (0, None, None));
        ring.push(7.5);
        assert_eq!(ring.len(), 1);
        assert_eq!(ring.iter().collect::<Vec<_>>(), [7.5]);
        assert_eq!(stats(&ring), Some(Stats { now: 7.5, avg: 7.5, min: 7.5, max: 7.5 }));
    }

    #[test]
    fn fewer_than_240_frames_use_only_those_frames() {
        let mut ring = Ring::default();
        for ms in [4.0, 2.0, 8.0] {
            ring.push(ms);
        }
        assert_eq!(ring.len(), 3);
        assert_eq!(ring.iter().collect::<Vec<_>>(), [4.0, 2.0, 8.0]);
        let s = stats(&ring).unwrap();
        assert_eq!((s.now, s.min, s.max), (8.0, 2.0, 8.0));
        assert!((s.avg - 14.0 / 3.0).abs() < 0.001, "{s:?}");
    }

    #[test]
    fn more_than_240_frames_keep_the_newest_240_in_order() {
        let mut ring = Ring::default();
        for i in 1..=300 {
            ring.push(i as f32);
        }
        assert_eq!(ring.len(), FRAMES);
        assert_eq!(ring.newest(), Some(300.0));
        let kept: Vec<f32> = ring.iter().collect();
        assert_eq!(kept.len(), FRAMES);
        assert_eq!((kept[0], kept[FRAMES - 1]), (61.0, 300.0));
        let s = stats(&ring).unwrap();
        assert_eq!((s.now, s.min, s.max), (300.0, 61.0, 300.0));
        assert!((s.avg - (61.0 + 300.0) / 2.0).abs() < 0.001, "{s:?}");
    }

    #[test]
    fn the_scale_climbs_in_steps_and_cuts_frames_above_the_top_off() {
        for (ms, wants) in [(0.0, 20.0), (16.7, 20.0), (20.0, 20.0), (20.1, 50.0), (50.0, 50.0), (50.1, 100.0), (100.0, 100.0), (100.1, 250.0), (250.0, 250.0), (250.1, 1000.0), (1000.0, 1000.0), (1500.0, 1000.0)] {
            assert_eq!(scale_for(ms), wants, "{ms} ms");
        }
        assert_eq!(bar_height(500.0, 1000.0, 40.0), 20.0);
        assert_eq!(bar_height(1500.0, 1000.0, 40.0), 40.0);
    }

    #[test]
    fn a_normal_release_has_neither_the_box_nor_the_menu_item() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let mut ft = FrameTimes::from_env();
        let dev = Shell::new(&egui::Context::default(), None);
        assert!(has_command(&dev.ui.pcb_menus, COMMAND) && has_command(&dev.ui.sch_menus, COMMAND), "a development build has the menu item");
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter_at(rect);
            ft.draw(&p, rect);
        });
        out.textures_delta.clear();
        assert!(text_shapes(&out).iter().any(|t| t.starts_with("now")), "a development build draws the box");

        let _view = soon::release_view::set();
        let release = Shell::new(&egui::Context::default(), None);
        assert!(!has_command(&release.ui.pcb_menus, COMMAND) && !has_command(&release.ui.sch_menus, COMMAND), "a release has no menu item");
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter_at(rect);
            ft.draw(&p, rect);
        });
        out.textures_delta.clear();
        assert!(out.shapes.is_empty(), "a release draws no box: {:?}", text_shapes(&out));
    }

    #[test]
    fn the_view_item_turns_it_off_and_on_and_is_remembered() {
        let before = prefs::frame_times();
        let ticks = |on: bool| {
            prefs::set_frame_times(on).unwrap();
            assert_eq!(ticked(COMMAND), on);
            let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
                let menu = Ui::load().pcb_menus;
                let view = menu.iter().find(|n| n.label == "View").unwrap();
                super::super::show_entries(ui, &view.children, &mut None, &crate::shell::keys::Keys::altium(), coppercraft_keymap::Context::Pcb, &[]);
            });
            out.textures_delta.clear();
            out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Path(p) if p.points.len() == 3)).count()
        };
        let on = ticks(true);
        let off = ticks(false);
        assert_eq!(on, off + 1, "the menu item has one more tick when the timer is on");
        prefs::set_frame_times(before).unwrap();
    }
}
