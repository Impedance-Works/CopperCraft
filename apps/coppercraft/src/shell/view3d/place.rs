//! The same place on the board, at the same scale, in 2D and in 3D: what the camera and a
//! document's 2D view hand each other when the view changes.

use super::{Board, Doc, ray};
use crate::shell::view::NM_PER_MIL;
use coppercraft_3d::{Board3d, Camera, Vec3};
use egui::{Rect, pos2};

const MM_PER_MIL: f32 = NM_PER_MIL / 1_000_000.0;

/// Where the view is drawn, and the part of it no panel covers.
#[derive(Clone, Copy)]
pub(super) struct Canvas {
    pub rect: Rect,
    pub free: Rect,
}

impl Canvas {
    /// The free part's middle from the picture's, in points to the right and down.
    fn off(self) -> egui::Vec2 {
        self.free.center() - self.rect.center()
    }

    fn height(self) -> f64 {
        f64::from(self.rect.height().max(1.0))
    }

    /// Move what is in the middle of the picture to the middle of the free part.
    pub fn centre(self, cam: &mut Camera) {
        cam.pan(f64::from(self.off().x), f64::from(self.off().y), self.height());
    }

    /// Put the place in the middle of the 2D view in the middle of 3D, at the same scale. The
    /// camera keeps the way it looks: straight on, as it was made.
    pub fn look_as(self, cam: &mut Camera, doc: &Doc, b3: &Board3d) {
        let (at, half) = (doc.to_world(self.rect, self.free.center()), self.height() / 2.0 * f64::from(MM_PER_MIL / doc.zoom));
        cam.target = Vec3::new(f64::from(at.x * MM_PER_MIL), f64::from(at.y * MM_PER_MIL), face(b3, -cam.back().z));
        cam.distance *= half / cam.half_height();
        self.centre(cam);
    }

    /// The place on the board in the middle of 3D in the middle of the 2D view, at the same scale.
    pub fn hand_back(self, cam: &Camera, b3: &Board3d, doc: &mut Doc) {
        let at = nearest(b3, ray(cam, self.rect, self.free.center()));
        doc.zoom = ((self.height() / (2.0 * cam.half_height_at(at))) as f32 * MM_PER_MIL).clamp(0.005, 50.0);
        let off = self.off() / doc.zoom;
        doc.centre = pos2(at.x as f32 / MM_PER_MIL - off.x, at.y as f32 / MM_PER_MIL + off.y);
    }

    /// View > Flip Board, with the place in the middle staying there. Gives that place on the
    /// face seen before and on the one seen now.
    pub fn flip(self, cam: &mut Camera, b3: &Board3d) -> Option<[Vec3; 2]> {
        let middle = |cam: &Camera| {
            let (o, d) = ray(cam, self.rect, self.free.center());
            // Edge on, no place is in the middle.
            (d.z.abs() > 0.05).then(|| o + d * ((face(b3, d.z) - o.z) / d.z))
        };
        let was = middle(cam);
        coppercraft_3d::flip_board(cam);
        let (was, now) = (was?, middle(cam)?);
        cam.target += Vec3::new(was.x - now.x, was.y - now.y, 0.0);
        Some([was, Vec3::new(was.x, was.y, now.z)])
    }
}

impl Board {
    /// Leave 3D: a camera that was moved, or a canvas of another size, takes the 2D view to what
    /// 3D shows. Else the 2D view is as it was. A fit asked for since then still comes.
    pub fn hand_back(&self, doc: &mut Doc) {
        let (Some(cam), Some(canvas), Some(b3)) = (self.roll.as_ref().map(|r| r.end()).or(self.cam), self.canvas, self.scene()) else { return };
        if doc.fit.is_none() && self.opened_at != Some((cam, canvas.rect.size())) {
            canvas.hand_back(&cam, b3, doc);
        }
    }
}

/// The height of the face of the board that a view going `down` (less than 0) or up sees.
fn face(b3: &Board3d, down: f64) -> f64 {
    if down <= 0.0 { b3.thickness } else { 0.0 }
}

/// Where a ray meets the board's face, or the place on it nearest to there that is still over
/// what the scene shows: the board, and parts beside it.
pub(super) fn nearest(b3: &Board3d, (o, d): (Vec3, Vec3)) -> Vec3 {
    let z = face(b3, d.z);
    let (lo, hi) = if b3.bounds.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { (b3.bounds.min, b3.bounds.max) };
    // Edge on, the ray never comes to the face: start from where it passes the board's middle.
    let t = if d.z.abs() > 1e-6 { (z - o.z) / d.z } else {
        let to = (lo + hi) * 0.5 - o;
        to.x * d.x + to.y * d.y
    };
    // The stretch of the ray that is over them.
    let (x, y) = (((lo.x - o.x) / d.x, (hi.x - o.x) / d.x), ((lo.y - o.y) / d.y, (hi.y - o.y) / d.y));
    let (from, to) = (x.0.min(x.1).max(y.0.min(y.1)), x.0.max(x.1).min(y.0.max(y.1)));
    let p = o + d * if from <= to { t.clamp(from, to) } else { t };
    Vec3::new(p.x.clamp(lo.x, hi.x), p.y.clamp(lo.y, hi.y), z)
}

#[cfg(test)]
mod tests {
    use super::super::{DocKind, Shell, roll, st};
    use crate::shell::{Fit, docking, popout::fake, view::{self, NM_PER_MIL}};
    use coppercraft_3d::{Board3d, Camera, Vec3};
    use egui::{ColorImage, Event, PointerButton::Secondary, Pos2, Rect, Vec2, pos2, vec2};
    use serde_json::json;

    const MM: f32 = 1_000_000.0 / NM_PER_MIL;

    /// A shell drawn in a window, some of which panels may cover.
    struct Rig {
        ctx: egui::Context,
        shell: Shell,
        window: Rect,
        free: Rect,
        /// The last picture of the scene, as large as the window.
        picture: Option<std::sync::Arc<ColorImage>>,
    }

    impl Rig {
        /// The LED board, looked at in 2D from close by with panels on the left and below.
        fn board() -> Self {
            let mut shell = Shell::new(&egui::Context::default(), None);
            let steps: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../../../examples/led-board/design.json")).unwrap();
            for s in steps.iter().filter(|s| !s["command"].as_str().unwrap().starts_with("export.")) {
                shell.session.run(s["command"].as_str().unwrap(), s["params"].clone()).unwrap();
            }
            shell.rebuild_docs();
            shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
            Self::over(shell)
        }

        fn over(shell: Shell) -> Self {
            let window = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 480.0));
            let mut rig = Self { ctx: egui::Context::default(), shell, window, free: Rect::from_min_max(pos2(200.0, 0.0), pos2(640.0, 400.0)), picture: None };
            rig.frame();
            rig
        }

        fn frame(&mut self) {
            self.send(1.0 / 60.0, vec![]);
        }

        /// A frame with `events`, so many seconds after the last one.
        fn send(&mut self, after: f64, events: Vec<Event>) {
            docking::set_uncovered(Some(self.free));
            let time = Some(self.ctx.input(|i| i.time) + after);
            let input = egui::RawInput { screen_rect: Some(self.window), time, events, ..Default::default() };
            let shell = &mut self.shell;
            let mut out = self.ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| shell.canvas(ui, false));
            });
            let size = [self.window.width() as usize, self.window.height() as usize];
            for d in std::mem::take(&mut out.textures_delta.set).into_values().flatten() {
                let egui::ImageData::Color(image) = d.image;
                if image.size == size {
                    self.picture = Some(image);
                }
            }
            out.textures_delta.clear();
            shell.v3_poll();
        }

        /// Into 3D, and wait for the whole scene.
        fn enter(&mut self) {
            self.shell.dispatch("view.3d_layout_mode");
            self.settle();
        }

        fn settle(&mut self) {
            for _ in 0..2000 {
                self.frame();
                // The first scene lacks the parts whose models are still being read: wait for the one with them.
                // Pending is read before the generation, as the canvas does.
                let (reading, generation) = (super::super::models().pending() > 0, super::super::models().generation());
                let whole = {
                    let s = st();
                    let v = &s.on[&self.shell.v3_view().unwrap()];
                    s.pending.is_none() && v.models_seen == generation && v.built.as_ref().is_some_and(|(k, _)| *k == self.shell.v3_key())
                };
                if whole && !reading {
                    return self.frame();
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            panic!("no scene");
        }

        fn leave(&mut self) {
            self.shell.dispatch("view.2d_layout_mode");
            self.frame();
        }

        fn cam<R>(&self, f: impl FnOnce(&mut Camera) -> R) -> R {
            f(st().on.get_mut(&self.shell.v3_view().unwrap()).unwrap().cam.as_mut().expect("a camera"))
        }

        fn look(&mut self, centre: Pos2, zoom: f32) {
            let doc = &mut self.shell.docs[self.shell.active];
            (doc.centre, doc.zoom, doc.fit) = (centre, zoom, None);
            self.frame();
        }

        fn view(&self) -> (Pos2, f32) {
            let doc = &self.shell.docs[self.shell.active];
            assert!(doc.fit.is_none());
            (doc.centre, doc.zoom)
        }

        /// The place in the middle of the free part of the 2D view, in mils.
        fn middle(&self) -> Pos2 {
            self.shell.docs[self.shell.active].to_world(self.window, self.free.center())
        }

        /// Where 3D draws a place on the face of the board that is seen.
        fn drawn(&self, at: Pos2) -> Pos2 {
            let t = self.scene().thickness;
            let cam = self.cam(|c| *c);
            let p = Vec3::new(f64::from(at.x / MM), f64::from(at.y / MM), if cam.pitch < 0.0 { 0.0 } else { t });
            let (x, y, _) = cam.to_screen(p, f64::from(self.window.width()), f64::from(self.window.height()), 500.0).unwrap();
            pos2(x as f32, y as f32)
        }

        /// Points of the window per mil in 3D.
        fn scale(&self) -> f32 {
            self.window.height() / (2.0 * self.cam(|c| c.half_height()) as f32) / MM
        }

        fn scene(&self) -> std::sync::Arc<Board3d> {
            st().on[&self.shell.v3_view().unwrap()].built.as_ref().unwrap().1.clone()
        }

        /// The middle of the board.
        fn whole(&self) -> Pos2 {
            let r: coppercraft_model::geom::Rect = crate::view::outline_points(&self.shell.session.project.boards[0]).into_iter().collect();
            pos2(r.centre().x as f32 / NM_PER_MIL, r.centre().y as f32 / NM_PER_MIL)
        }

        #[track_caller]
        fn shows(&self, place: Pos2, zoom: f32) {
            let at = self.drawn(place);
            assert!(at.distance(self.free.center()) < 0.5, "{place:?} is at {at:?}, not {:?}", self.free.center());
            assert!((self.scale() / zoom - 1.0).abs() < 1e-3, "{} for {zoom}", self.scale());
        }
    }

    #[track_caller]
    fn near(a: Pos2, b: Pos2) {
        assert!(a.distance(b) < 0.1, "{a:?} is not {b:?}");
    }

    const CLOSE: Pos2 = pos2(500.0, 400.0);

    #[test]
    fn three_d_opens_on_the_same_place_and_back_is_the_same_view() {
        let mut rig = Rig::board();
        for zoom in [0.3, 4.0] {
            rig.look(CLOSE, zoom);
            let place = rig.middle();
            rig.enter();
            rig.shows(place, zoom);
            rig.leave();
            assert_eq!(rig.view(), (CLOSE, zoom));
        }
    }

    /// #1119: nothing moves at the switch, whatever was done in 3D before.
    #[test]
    fn three_d_opens_straight_on_with_every_point_where_2d_had_it() {
        let mut rig = Rig::board();
        let points = [pos2(300.0, 250.0), pos2(720.0, 520.0), pos2(380.0, 610.0)];
        for turn in [|_: &mut Camera| {}, |c: &mut Camera| c.orbit(90.0, -30.0), coppercraft_3d::flip_board] {
            rig.look(CLOSE, 0.8);
            let flat = points.map(|p| rig.shell.docs[rig.shell.active].to_screen(rig.window, p));
            rig.enter();
            for (at, was) in points.into_iter().zip(flat) {
                assert!(rig.drawn(at).distance(was) < 1.0, "{at:?} is at {:?}, was at {was:?}", rig.drawn(at));
            }
            rig.cam(turn);
            rig.frame();
            rig.leave();
        }
    }

    #[test]
    fn two_d_opens_where_the_3d_view_was_left() {
        let mut rig = Rig::board();
        for turn in [Vec2::ZERO, vec2(90.0, -30.0), vec2(-200.0, -60.0)] {
            rig.look(CLOSE, 1.0);
            rig.enter();
            rig.cam(|c| {
                c.orbit(f64::from(turn.x), f64::from(turn.y));
                c.pan(12.0, -9.0, 480.0);
                c.zoom_at(0.5, None);
            });
            rig.frame();
            let (cam, thickness) = (rig.cam(|c| *c), rig.scene().thickness);
            rig.leave();
            assert!((rig.view().1 - 2.0).abs() < 1e-3);
            let p = rig.middle();
            let (x, y, _) = cam.to_screen(Vec3::new(f64::from(p.x / MM), f64::from(p.y / MM), thickness), 640.0, 480.0, 500.0).unwrap();
            assert!(pos2(x as f32, y as f32).distance(rig.free.center()) < 0.5, "{turn:?}: {x} {y}");
        }
    }

    #[test]
    fn a_flipped_board_shows_the_same_place() {
        let mut rig = Rig::board();
        rig.look(CLOSE, 2.0);
        let place = rig.middle();
        rig.enter();
        rig.shell.dispatch("view.flip_board");
        rig.frame();
        assert!(rig.cam(|c| c.pitch) < 0.0);
        rig.shows(place, 2.0);
        rig.leave();
        near(rig.middle(), place);
        // Flipped before the scene was there.
        rig.shell.dispatch("view.3d_layout_mode");
        rig.shell.dispatch("view.flip_board");
        rig.settle();
        rig.shows(place, 2.0);
        rig.leave();
        near(rig.middle(), place);
    }

    /// #1351: the place a drag turns or zooms about is on the face that is seen, and near.
    #[test]
    fn a_pivot_is_on_the_face_seen_and_over_the_board() {
        let mut rig = Rig::board();
        rig.look(CLOSE, 1.0);
        rig.enter();
        let b3 = rig.scene();
        let (b, mut cam) = (b3.bounds, rig.cam(|c| *c));
        for (pitch, z) in [(0.0, None), (1e-4, Some(b3.thickness)), (-1e-4, Some(0.0)), (-1.2, Some(0.0))] {
            cam.pitch = pitch;
            for at in [pos2(0.0, 0.0), rig.window.center(), pos2(640.0, 480.0)] {
                let p = super::nearest(&b3, super::ray(&cam, rig.window, at));
                assert!(p.x >= b.min.x && p.x <= b.max.x && p.y >= b.min.y && p.y <= b.max.y, "{pitch} {at:?}: {p:?}");
                assert!(z.is_none_or(|z| p.z == z), "{pitch}: {p:?}");
            }
        }
    }

    /// #1351: from below, any point of the board can be brought to the middle; 0 then fits, and
    /// so does View > Fit.
    #[test]
    fn a_board_seen_from_below_can_be_panned_anywhere_and_fitted_again() {
        let mut rig = Rig::board();
        rig.look(CLOSE, 1.0);
        rig.enter();
        rig.cam(|c| super::super::picture::turn(c, 0.0, -400.0, Vec3::ZERO));
        rig.frame();
        assert!(rig.cam(|c| c.pitch) < 0.0);
        let corner = rig.scene().bounds.min;
        let corner = pos2(corner.x as f32 * MM, corner.y as f32 * MM);
        let off = rig.free.center() - rig.drawn(corner);
        rig.cam(|c| c.pan(f64::from(off.x), f64::from(off.y), 480.0));
        assert!(rig.drawn(corner).distance(rig.free.center()) < 0.5);
        rig.cam(|c| c.pan(1e5, 0.0, 480.0));
        rig.shell.dispatch("view.fit_document");
        rig.frame();
        assert!(rig.cam(|c| c.pitch) < 0.0);
        assert!(rig.drawn(rig.whole()).distance(rig.free.center()) < 40.0);
    }

    #[test]
    fn a_view_past_the_board_goes_back_to_its_edge() {
        let mut rig = Rig::board();
        rig.look(CLOSE, 1.0);
        rig.enter();
        let bounds = rig.scene().bounds;
        // Edge on, and far off to the side.
        for (pitch, off) in [(0.0, 0.0), (0.0, 1e5), (1.0, 1e5), (1e-9, 0.0)] {
            rig.shell.dispatch("view.3d_layout_mode");
            rig.settle();
            rig.cam(|c| {
                c.pitch = pitch;
                c.pan(off, 0.0, 480.0);
            });
            rig.frame();
            rig.leave();
            let p = rig.middle() / MM;
            let (x, y) = (f64::from(p.x), f64::from(p.y));
            assert!(x > bounds.min.x - 0.1 && x < bounds.max.x + 0.1 && y > bounds.min.y - 0.1 && y < bounds.max.y + 0.1, "{pitch} {off}: {p:?}");
            assert!(off == 0.0 || x < bounds.min.x + 1.0 || x > bounds.max.x - 1.0 || y < bounds.min.y + 1.0 || y > bounds.max.y - 1.0, "{pitch} {off}: {p:?}");
        }
    }

    /// A part that waits beside the board: a step of zoom in 3D stays on it.
    #[test]
    fn a_place_beside_the_board_is_kept() {
        let mut rig = Rig::board();
        rig.shell.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["-30mm", "10mm"], "designator": "R90"})).unwrap();
        rig.look(pos2(-30.0 * MM, 10.0 * MM), 2.0);
        rig.look(pos2(-30.0 * MM, 10.0 * MM) - (rig.middle() - pos2(-30.0 * MM, 10.0 * MM)), 2.0);
        let place = rig.middle();
        near(place, pos2(-30.0 * MM, 10.0 * MM));
        rig.enter();
        rig.shows(place, 2.0);
        rig.cam(|c| c.zoom_at(0.8, None));
        rig.frame();
        // The zoom is about the window's middle, so the place shown in the free part moves a little.
        let (cam, thickness) = (rig.cam(|c| *c), rig.scene().thickness);
        rig.leave();
        let p = rig.middle();
        assert!(p.distance(place) < 20.0, "{p:?} is not beside the board, at {place:?}");
        let (x, y, _) = cam.to_screen(Vec3::new(f64::from(p.x / MM), f64::from(p.y / MM), thickness), 640.0, 480.0, 500.0).unwrap();
        assert!(pos2(x as f32, y as f32).distance(rig.free.center()) < 0.5, "{x} {y}");
    }

    #[test]
    fn a_scene_still_being_built_keeps_the_place() {
        let mut rig = Rig::board();
        rig.look(CLOSE, 3.0);
        let place = rig.middle();
        rig.shell.dispatch("view.3d_layout_mode");
        rig.leave();
        assert_eq!(rig.view(), (CLOSE, 3.0));
        rig.enter();
        rig.shows(place, 3.0);
        // An edit builds the scene again under the same camera.
        let cam = rig.cam(|c| {
            c.orbit(20.0, 10.0);
            *c
        });
        rig.shell.session.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        rig.settle();
        assert_eq!(rig.cam(|c| *c), cam);
    }

    #[test]
    fn fits_and_the_top_view_are_as_before() {
        let mut rig = Rig::board();
        // Not fitted yet in 2D: 3D shows the whole board.
        let board = rig.shell.active;
        rig.shell.docs[board].fit = Some(Fit::Board);
        rig.shell.dispatch("view.3d_layout_mode");
        rig.settle();
        let (at, b) = (rig.drawn(rig.whole()), rig.cam(|c| *c));
        assert!(at.distance(rig.free.center()) < 40.0 && b.pitch > 1.5, "{at:?} {b:?}");
        rig.leave();
        let fitted = rig.view();
        rig.look(CLOSE, 5.0);
        rig.enter();
        rig.shell.dispatch("view.3d_top_view");
        rig.frame();
        let mut top = rig.cam(|c| *c);
        coppercraft_3d::top_view(&mut top, &rig.scene(), 1.1);
        assert_eq!(rig.cam(|c| *c), top);
        rig.leave();
        // The top view has the middle of the board in the middle of the window.
        let at = rig.shell.docs[board].to_screen(rig.window, rig.whole());
        assert!(at.distance(rig.window.center()) < 1.0, "{at:?}");
        // Fit Board in 3D is for the 2D view, whatever the camera did before.
        rig.enter();
        rig.cam(|c| c.orbit(50.0, 0.0));
        rig.frame();
        rig.shell.dispatch("view.fit_board");
        rig.frame();
        rig.leave();
        assert_eq!(rig.view(), fitted);
    }

    #[test]
    fn a_footprint_keeps_its_place() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.dispatch("app.new.library.pcb_library");
        let mut rig = Rig::over(shell);
        rig.look(pos2(20.0, 10.0), 8.0);
        let place = rig.middle();
        rig.enter();
        rig.shows(place, 8.0);
        rig.leave();
        assert_eq!(rig.view(), (pos2(20.0, 10.0), 8.0));
        rig.enter();
        rig.cam(|c| c.zoom_at(0.5, None));
        rig.frame();
        rig.leave();
        assert!((rig.view().1 - 16.0).abs() < 0.01);
    }

    #[test]
    fn a_window_or_tile_of_another_size_keeps_the_place() {
        let mut rig = Rig::board();
        rig.look(CLOSE, 2.0);
        let place = rig.middle();
        rig.enter();
        // Both fit a document that is in 2D.
        let board = rig.shell.active;
        rig.shell.window_open(board, crate::shell::doc_windows::beside(&rig.ctx));
        rig.shell.dispatch("window.cascade");
        rig.window = Rect::from_min_size(Pos2::ZERO, vec2(500.0, 360.0));
        rig.free = rig.window;
        rig.frame();
        rig.cam(|c| c.pan(1.0, 0.0, 360.0));
        rig.cam(|c| c.pan(-1.0, 0.0, 360.0));
        rig.leave();
        let zoom = rig.view().1;
        assert!((zoom - 2.0 * 360.0 / 480.0).abs() < 1e-2, "{zoom}");
        assert!(rig.window.contains(rig.shell.docs[board].to_screen(rig.window, place)));
    }

    /// 3D Bodies in Layers and Display, on a board and on a footprint.
    #[test]
    fn three_d_bodies_off_shows_the_bare_board_at_once() {
        let _held = view::BODIES_OFF.lock();
        let show = |on: bool| view::SHOW_BODIES.store(on, std::sync::atomic::Ordering::Relaxed);
        let mut board = Rig::board();
        board.look(CLOSE, 1.0);
        let part = board.shell.session.project.boards[0].components[0].clone();
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.dispatch("app.new.library.pcb_library");
        let mut drawn = part.footprint.clone();
        let corner = |x: i64, y: i64| coppercraft_model::geom::pt(x * 500_000, y * 500_000);
        drawn.bodies = vec![coppercraft_model::pcb::Body { outline: vec![corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)], height: 1_000_000, ..coppercraft_model::pcb::Body::for_model(vec![], None) }];
        shell.session.editing[0].footprint = drawn;
        let mut footprint = Rig::over(shell);
        footprint.look(Pos2::ZERO, 4.0);
        for rig in [&mut board, &mut footprint] {
            rig.enter();
            let (whole, scene) = (rig.picture.clone().unwrap(), rig.scene());
            show(false);
            rig.frame();
            let bare = rig.picture.clone().unwrap();
            show(true);
            rig.frame();
            assert!(rig.picture.as_ref() == Some(&whole), "on again brings the parts back");
            let drawn = coppercraft_3d::render(&coppercraft_3d::without_bodies(&scene), &rig.cam(|c| *c), 640, 480);
            assert!(bare != whole && *bare == ColorImage::from_rgba_unmultiplied([drawn.w, drawn.h], &drawn.rgba), "off shows no parts");
            assert!(std::sync::Arc::ptr_eq(&scene, &rig.scene()) && st().pending.is_none(), "from the same scene");
        }
        // A part that is not shown is not picked either.
        let at = board.drawn(pos2(part.placement.at.x as f32 / NM_PER_MIL, part.placement.at.y as f32 / NM_PER_MIL));
        for on in [false, true] {
            show(on);
            fake::click(at).into_iter().for_each(|e| board.send(0.02, e));
            assert_eq!(!board.shell.session.selection.is_empty(), on);
        }
    }

    /// Where the view is in the roll: the camera, and that the place is still in the middle.
    impl Rig {
        fn flips(&self) -> Camera {
            let (mut end, canvas) = (self.cam(|c| *c), st().on[&self.shell.v3_view().unwrap()].canvas.unwrap());
            canvas.flip(&mut end, &self.scene());
            end
        }

        /// The place, halfway through the board, on the screen.
        fn within(&self, at: Pos2) -> Pos2 {
            let p = Vec3::new(f64::from(at.x / MM), f64::from(at.y / MM), self.scene().thickness / 2.0);
            let (x, y, _) = self.cam(|c| *c).to_screen(p, 640.0, 480.0, 500.0).unwrap();
            pos2(x as f32, y as f32)
        }
    }

    #[test]
    fn flip_board_rolls_over_about_the_middle() {
        roll::MOVES.set(true);
        for turn in [Vec2::ZERO, vec2(70.0, -40.0)] {
            let mut rig = Rig::board();
            rig.look(CLOSE, 2.0);
            let place = rig.middle();
            rig.enter();
            if turn != Vec2::ZERO {
                rig.cam(|c| c.orbit(f64::from(turn.x), f64::from(turn.y)));
                rig.cam(|c| c.roll = 0.3);
            }
            rig.frame();
            let (start, end) = (rig.cam(|c| *c), rig.flips());
            let far = |a: &Camera, b: &Camera| [Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 5.0, 1.0)].iter().map(|p| {
                let [a, b] = [a, b].map(|c| c.to_screen(*p, 640.0, 480.0, 500.0).unwrap());
                (a.0 - b.0).hypot(a.1 - b.1)
            }).fold(0.0, f64::max);
            rig.shell.dispatch("view.flip_board");
            rig.frame();
            assert!(far(&rig.cam(|c| *c), &start) < 1e-6, "it starts from the view there was");
            rig.send(0.01, vec![]);
            assert!(far(&rig.cam(|c| *c), &start) < far(&start, &end) / 100.0, "gently");
            rig.send(0.24, vec![]);
            let half = rig.cam(|c| *c);
            assert!(half != start && half != end);
            if turn == Vec2::ZERO {
                assert!(rig.within(place).distance(rig.free.center()) < 0.5, "{:?}", rig.within(place));
                assert!((rig.scale() / 2.0 - 1.0).abs() < 1e-3 && half.pitch.abs() < 0.01, "edge on halfway: {half:?}");
            }
            rig.send(0.24, vec![]);
            assert!(far(&rig.cam(|c| *c), &end) < far(&start, &end) / 100.0, "{turn:?}: ends gently at the flipped view");
            rig.send(0.02, vec![]);
            assert_eq!(rig.cam(|c| *c), end);
            rig.send(0.1, vec![]);
            assert_eq!(rig.cam(|c| *c), end);
        }
    }

    #[test]
    fn a_second_flip_turns_back_and_a_drag_stops_it() {
        roll::MOVES.set(true);
        let mut rig = Rig::board();
        rig.look(CLOSE, 2.0);
        let place = rig.middle();
        rig.enter();
        let (start, end) = (rig.cam(|c| *c), rig.flips());
        let part = |rig: &mut Rig| {
            rig.shell.dispatch("view.flip_board");
            rig.frame();
            rig.send(0.2, vec![]);
            rig.cam(|c| *c)
        };
        let there = part(&mut rig);
        rig.shell.dispatch("view.flip_board");
        rig.frame();
        assert_eq!(rig.cam(|c| *c), there, "back from where it is");
        rig.send(0.5, vec![]);
        assert_eq!(rig.cam(|c| *c), start);
        // The mouse takes over: the roll does not go on after it.
        part(&mut rig);
        let at = rig.free.center();
        rig.send(0.01, vec![Event::PointerMoved(at)]);
        rig.send(0.01, vec![fake::button(at, Secondary, true)]);
        rig.send(0.01, vec![Event::PointerMoved(at + vec2(30.0, 0.0))]);
        let dragged = rig.cam(|c| *c);
        rig.send(0.3, vec![]);
        rig.send(0.3, vec![fake::button(at + vec2(30.0, 0.0), Secondary, false)]);
        assert!(rig.cam(|c| *c) == dragged && dragged != end);
        // The top view jumps, and so does going back to 2D, to the flipped view.
        rig.cam(|c| *c = start);
        part(&mut rig);
        rig.leave();
        near(rig.middle(), place);
        assert!((rig.view().1 - 2.0).abs() < 1e-3);
        rig.enter();
        part(&mut rig);
        rig.shell.dispatch("view.3d_top_view");
        rig.frame();
        let top = rig.cam(|c| *c);
        rig.send(0.3, vec![]);
        assert!(rig.cam(|c| *c) == top && top.pitch.abs() > 1.5, "the top view keeps the face that is up");
    }
}
