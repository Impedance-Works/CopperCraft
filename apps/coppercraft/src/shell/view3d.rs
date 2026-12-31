//! View > 3D Layout Mode: the board drawn as a real board with its parts (coppercraft-3d, on SolidCraft's
//! viewport camera and rasterizer). Altium's mouse: Shift+right-drag orbits about the point under
//! the cursor, right-drag pans, Ctrl+right-drag zooms, and the wheel zooms as it does in 2D.
//! Keys: 2 back to 2D, 3 into 3D, 0 the top view, V,B flips the board over.
//! The 2D view stays until the whole scene is built, and after an edit the last 3D picture does.
//! A footprint tab has the same view of its footprint on a blank board (panels/partedit/preview3d.rs).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use coppercraft_3d::{Board3d, BodyCache, Camera};
use coppercraft_model::{Project, pcb};
use egui::{Align2, Color32, FontId, Rect, Sense, Ui, pos2};

use super::jobs::{Job, Update};
use super::{Doc, DocKind, Page, Shell};
use coppercraft_engine::Sel;

mod gpu;
mod inset;
mod marker;
mod picture;
mod place;
mod roll;
pub(super) use inset::Inset;
#[cfg(test)]
pub(super) use roll::MOVES;
pub(super) use roll::moves;
use picture::{Draw, Picture, mouse, ray};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod space_mouse;

// A project replacement can reuse edit counts and board indices. The model generation
// distinguishes reloads and the edit count distinguishes ordinary edits and undo.
type BuildKey = (u64, u64);

/// What a 3D view shows.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) enum View {
    /// A board of the project, by index.
    Board(usize),
    /// The footprint of the open part with this id. Not its place in `Session::editing`, which
    /// another part takes when one is closed.
    Footprint(String),
}

/// What a scene is built from.
pub(super) struct Source {
    pub board: coppercraft_model::Shared<pcb::Board>,
    /// Holds only the models the board uses.
    pub project: Project,
    /// Leave out the bodies made up for parts that have neither a model nor a drawn body.
    pub bare: bool,
}

struct SceneBuild {
    scene: Board3d,
    cache: BodyCache,
    elapsed_ms: f64,
}

struct PendingScene {
    view: View,
    key: BuildKey,
    job: Job<SceneBuild>,
    timing_note: &'static str,
    discard: bool,
}

impl PendingScene {
    /// Build the board's scene as a background job.
    fn start(view: View, key: BuildKey, source: Source, cache: BodyCache, ctx: &egui::Context, timing_note: &'static str) -> Self {
        let job = Job::start("Building the 3D view", ctx, move |worker| worker.watch(|| complete(source, cache)));
        Self { view, key, job, timing_note, discard: false }
    }
}

/// The whole scene: copper, drills, silk and bodies. For a worker thread.
fn complete(Source { board, project, bare }: Source, mut cache: BodyCache) -> SceneBuild {
    let t = Instant::now();
    cache.limits = Some(coppercraft_3d::Limits::VIEW);
    // Parts with a STEP model appear once it has been read in the background.
    let mut scene = coppercraft_3d::build_display_cached(&board, &models().models(&project), &mut cache);
    if bare {
        scene.drop_guessed_bodies(&board);
    }
    SceneBuild { scene, cache, elapsed_ms: t.elapsed().as_secs_f64() * 1000.0 }
}

/// A scene built within this comes with nothing said.
const QUIET: Duration = Duration::from_millis(400);

#[derive(Default)]
struct Board {
    cam: Option<Camera>,
    /// The camera made for the 2D view and the size of the canvas then: how 3D opened.
    opened_at: Option<(Camera, egui::Vec2)>,
    /// Where the view was last drawn.
    canvas: Option<place::Canvas>,
    /// The scene and the edit count it was built at.
    built: Option<(BuildKey, Arc<Board3d>)>,
    /// The parts lit when the scene was last current: an older scene keeps them.
    lit: Vec<usize>,
    failed: Option<BuildKey>,
    /// The last scripted rebuild request, so multiple frames cannot request it again.
    benchmark_rebuild: Option<usize>,
    /// Counts the builds, so a scene built again draws again.
    rev: u64,
    /// The bodies of the last build: an edit builds only the parts it changed.
    cache: BodyCache,
    picture: Picture,
    /// The flip in progress.
    roll: Option<roll::Roll>,
    /// The orbit pivot of the drag in progress.
    pivot: Option<coppercraft_3d::Vec3>,
    /// Flip or top-view commands that came before the first frame made the camera.
    queued: Vec<&'static str>,
    /// The models' generation the last build saw, and when it was made: models read since
    /// build the board again, at most once a second while more are coming.
    models_seen: u64,
    built_at: Option<std::time::Instant>,
    /// When the view opened, and whether every model has arrived since (timing runs).
    opened: Option<std::time::Instant>,
    framed: bool,
    ready: bool,
    /// The number of parts over the limits the Messages panel was last told of.
    told: usize,
}

impl Board {
    /// The scene to draw or measure.
    fn scene(&self) -> Option<&Arc<Board3d>> {
        self.built.as_ref().map(|(_, b3)| b3)
    }
}

/// STEP models for every 3D view, read in the background and kept simplified.
fn models() -> &'static coppercraft_models::background::Background {
    static BG: std::sync::OnceLock<coppercraft_models::background::Background> = std::sync::OnceLock::new();
    BG.get_or_init(|| coppercraft_models::background::Background::new(coppercraft_models::background::BUDGET))
}

/// Timing runs wait for the models before counting frames, so the frames timed show them.
pub(super) fn loading() -> bool {
    timing() && models().pending() > 0
}

/// A shot waits for the scene, as 2D shows until then.
pub(super) fn building() -> bool {
    st().pending.as_ref().is_some_and(|job| !job.discard)
}

#[derive(Default)]
struct State {
    /// Boards and footprints shown in 3D.
    on: HashMap<View, Board>,
    /// Build at most one scene at a time. The worker never holds the viewer's state lock.
    pending: Option<PendingScene>,
    /// The wgpu device eframe draws with; none means the CPU picture.
    rs: Option<eframe::egui_wgpu::RenderState>,
    /// COPPERCRAFT_3D_TIMING: frames timed so far.
    timed: usize,
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    space_mouse: space_mouse::Input,
}

impl State {
    fn clear_views(&mut self) {
        self.on.clear();
        self.timed = 0;
        // The previous worker still owns its snapshot. Preserve the slot until it replies
        // so rapid project changes cannot start several large builds at the same time.
        if let Some(job) = &mut self.pending {
            job.discard = true;
        }
    }

    fn poll_scene(&mut self, key: BuildKey) {
        while let Some(job) = &mut self.pending {
            let Some(update) = job.job.poll() else { return };
            // A build nobody shows any more (the project was replaced, or its view closed) keeps
            // the slot until it ends, so two large builds never run together.
            let Some(board) = self.on.get_mut(&job.view).filter(|_| !job.discard) else {
                if matches!(update, Update::Done(_)) {
                    self.pending = None;
                }
                continue;
            };
            let current = job.key == key;
            let Update::Done(result) = update else { continue };
            match result {
                Ok(SceneBuild { scene, cache, elapsed_ms }) => {
                    board.cache = cache;
                    if current {
                        board.built = Some((key, Arc::new(scene)));
                        board.built_at = Some(Instant::now());
                        board.rev += 1;
                        if timing() {
                            eprintln!("3d-timing build{} {elapsed_ms:.2} ms", job.timing_note);
                        }
                    }
                }
                Err(_) if current => board.failed = Some(key),
                _ => {}
            }
            self.pending = None;
        }
    }
}

thread_local! {
    // Per thread, so parallel tests with their own shells never see each other's 3D boards.
    static STATE: &'static Mutex<State> = Box::leak(Box::default());
}

fn st() -> MutexGuard<'static, State> {
    STATE.with(|s| *s).lock().unwrap_or_else(|e| e.into_inner())
}

/// Flip the board or take the top view; a flip gives the place it turned about ([`place::Canvas::flip`]).
fn camera_cmd(command: &str, cam: &mut Camera, b3: &Board3d, canvas: place::Canvas) -> Option<[coppercraft_3d::Vec3; 2]> {
    if command == "view.flip_board" {
        return canvas.flip(cam, b3);
    }
    coppercraft_3d::top_view(cam, b3, f64::from(cam_aspect()));
    None
}

impl Shell {
    /// The board or footprint the active document can show in 3D.
    pub(super) fn v3_view(&self) -> Option<View> {
        self.v3_view_of(self.active)
    }

    fn v3_view_of(&self, doc: usize) -> Option<View> {
        let page = self.docs.get(doc).filter(|d| d.kind == DocKind::Pcb)?.page;
        match page {
            Page::Design(i) => Some(View::Board(i)),
            Page::Part(i) => self.session.editing.get(i).map(|p| View::Footprint(p.id.clone())),
            Page::Bom | Page::Stack(_) | Page::Report(_) | Page::Gerber(_) | Page::OutputJob(_) => None,
        }
    }

    /// The board a view draws: the project's own, or a temporary one holding the footprint.
    fn v3_source(&mut self, view: &View) -> Option<Source> {
        match view {
            View::Board(i) => {
                // Take only the board and its project model library. Schematic sheets are not used.
                let project = Project { models: self.session.project.models.clone(), ..Default::default() };
                Some(Source { board: self.flats.get(&self.session.project, *i)?.board, project, bare: false })
            }
            View::Footprint(id) => self.session.editing.iter().find(|p| p.id == *id).map(|p| super::panels::footprint_source(&self.session, p)),
        }
    }

    /// Whether a board or footprint document is in 3D.
    pub(super) fn v3_shows(&self, doc: usize) -> bool {
        self.v3_view_of(doc).is_some_and(|b| st().on.contains_key(&b))
    }

    #[cfg(test)]
    pub(super) fn v3_on(&self) -> bool {
        self.v3_shows(self.active)
    }

    /// Takes what the worker has made, as [`Self::v3_frame`] does each frame.
    #[cfg(test)]
    pub(super) fn v3_poll(&self) {
        st().poll_scene(self.v3_key());
    }

    /// The 2D view that leaving 3D would give after a move of the camera.
    #[cfg(test)]
    pub(super) fn v3_middle(&self) -> Option<(egui::Pos2, f32)> {
        let s = st();
        let v = s.on.get(&self.v3_view()?)?;
        let old = &self.docs[self.active];
        let mut doc = Doc::new(old.key.clone(), String::new(), old.kind, old.page);
        v.canvas?.hand_back(v.cam.as_ref()?, v.scene()?, &mut doc);
        Some((doc.centre, doc.zoom))
    }

    fn v3_key(&self) -> BuildKey {
        (self.session.project_generation(), self.flats.mark(self.session.edits))
    }

    pub(super) fn v3_reset(&self) {
        st().clear_views();
    }

    pub(super) fn v3_benchmark_waiting(&self) -> bool {
        let Some(view) = self.v3_view().filter(|_| timing()) else { return false };
        let key = self.v3_key();
        let s = st();
        s.on.get(&view).is_some_and(|board| {
            board.failed != Some(key) && (board.built.as_ref().is_none_or(|(current, _)| *current != key)
                || s.pending.as_ref().is_some_and(|job| job.view == view && !job.discard))
        })
    }

    /// Takes the GPU eframe draws with, for the 3D view (once a frame, before the canvas).
    pub(super) fn v3_frame(&mut self, frame: &eframe::Frame) {
        let mut s = st();
        // A footprint that was closed or renamed keeps no view.
        s.on.retain(|v, _| !matches!(v, View::Footprint(id) if !self.session.editing.iter().any(|p| p.id == *id)));
        s.poll_scene(self.v3_key());
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        {
            let active = self.v3_view().is_some_and(|v| s.on.contains_key(&v))
                && !crate::splash::headless();
            s.space_mouse.activate(active);
        }
        if s.rs.is_none() && std::env::var_os("COPPERCRAFT_3D_CPU").is_none() {
            s.rs = gpu::render_state(frame);
        }
        // COPPERCRAFT_FPS with COPPERCRAFT_3D_TIMING: time the 3D view instead of the 2D board.
        if timing() && self.dev.fps.is_some() && self.dev.frame >= 3
            && let Some(b) = self.v3_view()
            && s.timed == 0
        {
            s.on.entry(b).or_default();
        }
    }

    /// View > Fit with the 3D view open: bring the whole board back, seen from the same side.
    /// The 2D view is fitted too, by the command's usual handling.
    pub(super) fn v3_fit(&self, command: &str) {
        if !command.starts_with("view.fit_") {
            return;
        }
        let Some(view) = self.v3_view() else { return };
        let mut s = st();
        let Some(v) = s.on.get_mut(&view) else { return };
        let (Some(b3), Some(cam), Some(canvas)) = (v.scene().cloned(), v.cam.as_mut(), v.canvas) else { return };
        if let Some(roll) = v.roll.take() {
            *cam = roll.end();
        }
        if cam.fit_aspect(&b3.bounds, f64::from(cam_aspect())) {
            canvas.centre(cam);
        }
    }

    /// The 3D view's commands; false when `command` is not one of them.
    pub(super) fn v3_command(&mut self, command: &str) -> bool {
        let view = self.v3_view();
        match command {
            "view.3d_layout_mode" => match view {
                Some(b) => {
                    st().on.entry(b).or_default();
                }
                None => self.messages.push("3D Layout Mode: open a PCB document or a footprint first".into()),
            },
            "view.2d_layout_mode" => {
                if let Some(b) = view {
                    let mut s = st();
                    if let Some(v) = s.on.remove(&b) {
                        v.hand_back(&mut self.docs[self.active]);
                    }
                    if let Some(job) = &mut s.pending && job.view == b {
                        job.discard = true;
                    }
                }
            }
            "view.flip_board" | "view.3d_top_view" => {
                let mut s = st();
                match view.and_then(|b| s.on.get_mut(&b)) {
                    Some(v) => match (v.scene().cloned(), v.cam.as_mut(), v.canvas) {
                        (Some(b3), Some(cam), Some(canvas)) => {
                            let flip = command == "view.flip_board";
                            match v.roll.take() {
                                // A second flip turns back from where the first is.
                                Some(mut roll) if flip => {
                                    roll.turn_back();
                                    v.roll = Some(roll);
                                }
                                Some(roll) => *cam = roll.end(),
                                None => {}
                            }
                            if v.roll.is_none() {
                                let before = *cam;
                                let places = camera_cmd(command, cam, &b3, canvas);
                                if flip && roll::moves() {
                                    v.roll = Some(roll::Roll::new(before, std::mem::replace(cam, before), places));
                                }
                            }
                            self.docs[self.active].fit = None;
                        }
                        _ => v.queued.push(if command == "view.flip_board" { "view.flip_board" } else { "view.3d_top_view" }),
                    },
                    None => {
                        drop(s);
                        let what = if command == "view.flip_board" { "Flip Board" } else { "Top view" };
                        self.messages.push(format!("{what} works in the 3D view: press 3 (View > 3D Layout Mode) first"));
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Over the 2D view while the first scene is built: nothing for a moment, then a small pill
    /// in the middle, clear of the toolbars and their tooltips.
    fn v3_waiting(&mut self, ui: &Ui, waited: Duration) {
        if let Some(left) = QUIET.checked_sub(waited) {
            return ui.ctx().request_repaint_after(left);
        }
        // Detect a disconnected worker even when the view is idle.
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        let rect = ui.available_rect_before_wrap();
        let free = super::docking::uncovered().map(|f| rect.intersect(f)).filter(|f| f.is_positive()).unwrap_or(rect);
        let area = egui::Area::new(ui.scope_id().with("3d-waiting")).order(egui::Order::Middle).pivot(Align2::CENTER_CENTER);
        let stop = area.fixed_pos(free.center()).show(ui.ctx(), |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Building 3D view");
                    ui.button("Cancel").clicked()
                }).inner
            }).inner
        }).inner;
        if stop {
            self.v3_command("view.2d_layout_mode");
        }
    }

    /// Draws the active board or footprint in 3D when it is in 3D mode and there is something to
    /// show; false otherwise, and the 2D view is drawn.
    pub(super) fn v3_canvas(&mut self, ui: &mut Ui, wheel_over_panel: bool) -> bool {
        let Some(view) = self.v3_view() else { return false };
        let mut s = st();
        if !s.on.contains_key(&view) {
            return false;
        }
        let timing_enabled = timing();
        // Timing runs: rebuild every 30th frame as an edit would, and select another part and
        // pick at the centre every 10th, as a click does.
        let sample = self.dev.fps.as_ref().is_none_or(|fps| fps.has_frames());
        let rebuild = timing_enabled && sample && s.timed % 30 == 29;
        let reselect = timing_enabled && s.timed % 10 == 9;
        let fake_sel = s.timed / 10;
        // Every other timed rebuild starts from an empty cache, as every build did before it.
        let cold = rebuild && (s.timed / 30) % 2 == 0;
        let (worker_free, frame) = (s.pending.is_none(), s.timed);
        let Some(v) = s.on.get_mut(&view) else { return false };
        let opened = *v.opened.get_or_insert_with(std::time::Instant::now);
        // Read pending first so the final completion either changes generation now
        // or leaves this frame scheduled to check again.
        let (models_pending, generation) = (models().pending(), models().generation());
        if models_pending > 0 {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let arrived = generation != v.models_seen && (models_pending == 0 || v.built_at.is_none_or(|t| t.elapsed().as_secs_f64() > 1.0));
        let key = self.v3_key();
        let rebuild = rebuild && v.benchmark_rebuild != Some(frame);
        if worker_free && v.failed != Some(key) && (rebuild || arrived || v.built.as_ref().is_none_or(|(e, _)| *e != key)) {
            let Some(source) = self.v3_source(&view) else { return false };
            if rebuild {
                v.benchmark_rebuild = Some(frame);
            }
            let cache = if cold { BodyCache::default() } else { std::mem::take(&mut v.cache) };
            let mut cache = cache;
            if arrived {
                cache.retry();
            }
            v.models_seen = generation;
            let note = if cold { " (all parts)" } else if rebuild { " (cached parts)" } else { "" };
            s.pending = Some(PendingScene::start(view.clone(), key, source, cache, ui.ctx(), note));
        }
        // Time orbit frames separately from the background builds the benchmark requests.
        let timing = timing_enabled && !s.pending.as_ref().is_some_and(|job| job.view == view && !job.discard);
        let reselect = reselect && timing;
        let v = s.on.get_mut(&view).unwrap();
        // Read again: the build has just queued the models it wants.
        if timing && models().pending() == 0 && !v.ready {
            v.ready = true;
            eprintln!("3d-timing models ready {:.2} ms", opened.elapsed().as_secs_f64() * 1000.0);
        }
        // The scene of this edit, or the one before it while this one is built.
        let failed = v.failed == Some(key);
        let Some((built, b3)) = v.built.as_ref().filter(|(built, _)| *built == key || !failed).map(|(built, scene)| (*built, scene.clone())) else {
            drop(s);
            if !failed {
                self.v3_waiting(ui, opened.elapsed());
                return false;
            }
            let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
            crate::shell::focus::take_keyboard(&resp);
            self.cursor_mils = None;
            let p = ui.painter_at(rect);
            backdrop(&p, rect);
            let free = super::docking::uncovered().map(|f| rect.intersect(f)).filter(|f| f.is_positive()).unwrap_or(rect);
            let start = free.center() - egui::vec2(0.0, 35.0);
            let area = Rect::from_min_max(pos2(free.min.x, start.y.max(free.min.y)), free.max);
            let (back, retry) = ui.scope_builder(
                egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Center)),
                |ui| {
                    ui.label("Couldn’t build the 3D view");
                    let retry = ui.button("Retry").clicked();
                    (ui.button("Return to 2D").clicked(), retry)
                },
            ).inner;
            if back {
                self.v3_command("view.2d_layout_mode");
            } else if retry {
                if let Some(v) = st().on.get_mut(&view) {
                    v.failed = None;
                }
                ui.ctx().request_repaint();
            }
            return true;
        };
        let stale = built != key;
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        let motion = s.space_mouse.motion(ui.ctx());
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        let device_moving = motion.is_some();
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        let device_moving = false;
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        crate::shell::focus::take_keyboard(&resp);
        self.cursor_mils = None;
        // An edit made here to a heavy board is prepared before 2D is drawn again, never over a blank one.
        if let View::Board(i) = view {
            self.board_open.keep(self.session.project.boards[i].id.0, ui.ctx());
        }
        let v = s.on.get_mut(&view).unwrap();
        if !stale && b3.capped != v.told {
            if b3.capped > 0 {
                self.messages.push(format!("3D: {} of {} parts show a plain body instead of their 3D model, to keep the 3D view within its memory limit", b3.capped, b3.bodies.len()));
            }
            v.told = b3.capped;
        }
        // The selected parts lit, keyed by the build and the selection.
        // A footprint has one part, always itself, so there is nothing to select.
        let (bi, comps) = match view {
            View::Board(i) => (i, self.session.project.boards[i].components.as_slice()),
            View::Footprint(_) => (0, [].as_slice()),
        };
        let mut lit: Vec<usize> = comps.iter().enumerate().filter(|(_, c)| self.session.selection.contains(&Sel::Board { board: bi, id: c.id.0 })).map(|(i, _)| i).collect();
        // A part of a copy is its array's.
        let arrays = if matches!(view, View::Board(_)) { super::panels::arrays::part_ranges(&self.session.project, bi) } else { vec![] };
        lit.extend(arrays.iter().filter(|(_, s)| self.session.selection.contains(s)).flat_map(|(r, _)| r.clone()));
        if timing && !comps.is_empty() {
            lit = vec![fake_sel % comps.len()];
        }
        // The parts of an older scene may no longer be numbered as the board's are.
        if stale {
            lit.clone_from(&v.lit);
        } else {
            v.lit.clone_from(&lit);
        }
        // Fit to the part of the canvas no panel covers, centred there.
        let free = super::docking::uncovered().map(|f| f.intersect(rect)).filter(|f| f.width() > 80.0 && f.height() > 80.0).unwrap_or(rect);
        set_aspect(free.width() / free.height().max(1.0));
        let h = f64::from(rect.height().max(1.0));
        let canvas = place::Canvas { rect, free };
        v.canvas = Some(canvas);
        let doc = &mut self.docs[self.active];
        if v.cam.is_none() {
            // Straight on from above, as the 2D view looks: nothing moves but the models appearing.
            let (spec, aspect) = (std::env::var("COPPERCRAFT_3D_VIEW").unwrap_or_default(), f64::from(free.width() / free.height().max(1.0)));
            let mut c = coppercraft_3d::camera(&b3, if spec.is_empty() { "top" } else { &spec }, aspect).unwrap_or_default();
            // A 2D view still to be fitted has no place yet: the whole board, as fitted.
            if doc.fit.is_none() {
                canvas.look_as(&mut c, doc, &b3);
            } else {
                canvas.centre(&mut c);
            }
            v.opened_at = Some((c, rect.size()));
            v.cam = Some(c);
        }
        let Some(cam) = v.cam.as_mut() else { return true };
        let was = *cam;
        for command in std::mem::take(&mut v.queued) {
            camera_cmd(command, cam, &b3, canvas);
        }
        if let Some(roll) = &mut v.roll {
            let (now, done) = roll.step(ui.input(|i| i.time));
            *cam = now;
            if done {
                v.roll = None;
            }
            ui.ctx().request_repaint();
        }
        let rolled = *cam;
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        if let Some((axes, seconds)) = motion {
            space_mouse::navigate(cam, axes, seconds, h);
        }
        // Some 3DxWare profiles also send wheel events for the same cap motion.
        let wheel = !device_moving && !wheel_over_panel;
        let moving = mouse(ui, &resp, cam, &mut v.pivot, &b3, wheel, false);
        if moving || *cam != rolled {
            // The hand takes over from where the roll is.
            v.roll = None;
        }
        if *cam != was {
            // The camera moved after any fit asked for: 2D follows the camera.
            doc.fit = None;
        }
        super::pointer::show(&resp, wheel_over_panel, if moving { super::pointer::Action::Panning } else { super::pointer::Action::Idle });
        // 3D Bodies in Layers and Display: off shows the bare board, from the same scene.
        let bodies = super::view::SHOW_BODIES.load(std::sync::atomic::Ordering::Relaxed);
        // A click picks the part under the cursor, as in 2D: Shift or Ctrl adds or removes it,
        // a click on nothing clears. The selection is the board's, so 2D and the schematic follow.
        let mut select: Option<Vec<Sel>> = None;
        if !stale && matches!(view, View::Board(_)) && resp.clicked_by(egui::PointerButton::Primary)
            && let Some(at) = resp.interact_pointer_pos()
        {
            let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
            let (o, d) = ray(cam, rect, at);
            let hit = bodies.then(|| coppercraft_3d::pick(&b3, o, d)).flatten().and_then(|i| match comps.get(i) {
                Some(c) => Some(Sel::Board { board: bi, id: c.id.0 }),
                None => arrays.iter().find(|(r, _)| r.contains(&i)).map(|(_, s)| *s),
            });
            let mut sel: Vec<Sel> = if shift || ctrl { self.session.selection.clone() } else { vec![] };
            match hit {
                Some(s) if (shift || ctrl) && sel.contains(&s) => sel.retain(|x| *x != s),
                Some(s) => sel.push(s),
                None => {}
            }
            select = Some(sel);
        }
        if reselect {
            let t = std::time::Instant::now();
            let (o, d) = ray(cam, rect, rect.center());
            let hit = coppercraft_3d::pick(&b3, o, d);
            eprintln!("3d-timing pick {:.2} ms ({})", t.elapsed().as_secs_f64() * 1000.0, if hit.is_some() { "hit" } else { "miss" });
        }
        // COPPERCRAFT_3D_TIMING: turn the board a little every frame and log what drawing costs.
        if timing {
            cam.orbit(6.0, 0.0);
            ui.ctx().request_repaint();
        }
        let started = std::time::Instant::now();
        let p = ui.painter_at(rect);
        let rs = s.rs.clone();
        let Some(v) = s.on.get_mut(&view) else { return false };
        let Some(cam) = v.cam.as_ref() else { return false };
        let rough = moving || v.roll.is_some() || device_moving || (!wheel_over_panel && ui.input(|i| i.smooth_scroll_delta != egui::Vec2::ZERO));
        let draw = Draw { b3: &b3, cam, rev: v.rev, lit: &lit, bodies, rough, wait: timing, time: timing, reselect };
        let (path, _) = v.picture.paint(ui, rect, rs, &draw);
        let busy = if stale { Some("Updating 3D view…") } else { (b3.loading > 0).then_some("Loading component models…") };
        if let Some(text) = busy {
            // Detect a disconnected worker even when the view is idle.
            ui.ctx().request_repaint_after(Duration::from_millis(250));
            p.text(free.left_top() + egui::vec2(12.0, 12.0), Align2::LEFT_TOP, text, FontId::proportional(13.0), Color32::from_gray(0xDF));
        }
        if let View::Board(i) = view
            && let Some(e) = self.flats.get(&self.session.project, i).and_then(|f| f.refused)
        {
            super::flat::draw_refusal(&p, free, &e);
        }
        if timing {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let n = b3.pieces.iter().map(|p| p.mesh.triangles.len()).sum::<usize>();
            let gpu = s.on.get(&view).map_or(0, |v| v.picture.gpu_bytes() >> 20);
            if let Some(v) = s.on.get_mut(&view).filter(|v| !v.framed) {
                v.framed = true;
                eprintln!("3d-timing first frame {:.2} ms after the view opened", v.opened.map_or(0.0, |o| o.elapsed().as_secs_f64() * 1000.0));
            }
            if !loading() {
                eprintln!("3d-timing {path} frame {} {ms:.2} ms ({n} triangles, {gpu} MB on the GPU, {} capped, {:.0}x{:.0} pt)", s.timed, b3.capped, rect.width(), rect.height());
                s.timed += 1;
            }
        }
        let Some(cam) = s.on.get(&view).and_then(|v| v.cam.as_ref()) else { return true };
        // The origin, on the face that is seen. A footprint's is the middle of its coordinates.
        let options = match view {
            View::Board(i) => self.session.project.boards[i].options.as_ref(),
            View::Footprint(_) => None,
        };
        let on = super::viewcmds::ORIGIN_MARKER.load(std::sync::atomic::Ordering::Relaxed);
        if let Some(at) = marker::place(options, on, if cam.pitch < 0.0 { 0.0 } else { b3.thickness }) {
            marker::paint(&p, cam, rect, at);
        }
        let flipped = cam.pitch < 0.0;
        let side = if flipped { "Bottom side up" } else { "Top side up" };
        let click = if matches!(view, View::Board(_)) { "Click selects, " } else { "" };
        let tip = format!("3D  {side}   {click}Shift+right-drag orbit, right-drag pan, wheel zoom, 0 top view, V,B flip, 2 for 2D");
        p.text(pos2(free.min.x + 10.0, free.max.y - 10.0), Align2::LEFT_BOTTOM, tip, FontId::proportional(11.0), Color32::from_gray(0xB8));
        drop(s);
        if let Some(items) = select {
            self.engine("edit.select", serde_json::json!({"items": items}));
        }
        true
    }
}

/// The 3D view's backdrop, the same dark gradient the CPU picture has.
fn backdrop(p: &egui::Painter, rect: Rect) {
    let (top, bottom) = (Color32::from_rgb(58, 64, 76), Color32::from_rgb(22, 24, 30));
    let mut m = egui::Mesh::default();
    for (pos, c) in [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), bottom), (rect.left_bottom(), bottom)] {
        m.colored_vertex(pos, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(m);
}

/// COPPERCRAFT_3D_TIMING: log what each stage of the 3D view costs (with COPPERCRAFT_FPS, the
/// FPS run times the 3D view of its board).
fn timing() -> bool {
    std::env::var_os("COPPERCRAFT_3D_TIMING").is_some()
}

static ASPECT: Mutex<f32> = Mutex::new(1.5);

fn set_aspect(a: f32) {
    *ASPECT.lock().unwrap_or_else(|e| e.into_inner()) = a;
}

fn cam_aspect() -> f32 {
    *ASPECT.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::jobs::Worker;

    /// A build in the worker slot that the test feeds by hand.
    fn pend(state: &mut State, view: View, key: BuildKey) -> Worker<SceneBuild> {
        let (worker, job) = Job::pair("Building the 3D view", &egui::Context::default());
        state.pending = Some(PendingScene { view, key, job, timing_note: "", discard: false });
        worker
    }

    #[test]
    fn pending_scene_yields_and_delivers_only_the_current_board_revision() {
        let mut state = State::default();
        state.on.insert(View::Board(0), Board::default());
        let key = (0, 1);
        let tx = pend(&mut state, View::Board(0), key);
        state.poll_scene(key);
        assert!(state.pending.is_some());
        assert!(state.on[&View::Board(0)].built.is_none());

        let scene = coppercraft_3d::build(&pcb::Board::default(), &coppercraft_3d::NoModels);
        tx.finish(SceneBuild { scene: scene.clone(), cache: BodyCache::default(), elapsed_ms: 0.0 });
        let edited = (0, 2);
        state.poll_scene(edited);
        assert!(state.pending.is_none());
        assert!(state.on[&View::Board(0)].built.is_none());

        let tx = pend(&mut state, View::Board(0), edited);
        tx.finish(SceneBuild { scene, cache: BodyCache::default(), elapsed_ms: 0.0 });
        state.poll_scene(edited);
        assert_eq!(state.on[&View::Board(0)].built.as_ref().unwrap().0, edited);
        assert_eq!(state.on[&View::Board(0)].rev, 1);
    }

    #[test]
    fn replacing_the_project_keeps_the_worker_slot_until_the_old_build_finishes() {
        let mut state = State::default();
        let key = (0, 0);
        let tx = pend(&mut state, View::Board(0), key);
        state.clear_views();
        state.on.insert(View::Board(0), Board::default());
        state.poll_scene(key);
        assert!(state.pending.as_ref().unwrap().discard);
        let scene = coppercraft_3d::build(&pcb::Board::default(), &coppercraft_3d::NoModels);
        tx.finish(SceneBuild { scene, cache: BodyCache::default(), elapsed_ms: 0.0 });
        state.poll_scene(key);
        assert!(state.pending.is_none());
        assert!(state.on[&View::Board(0)].built.is_none());
    }

    #[test]
    fn leaving_3d_discards_the_finished_scene_and_a_disconnected_worker_can_be_retried() {
        let mut state = State::default();
        let key = (0, 1);
        let tx = pend(&mut state, View::Board(0), key);
        let scene = coppercraft_3d::build(&pcb::Board::default(), &coppercraft_3d::NoModels);
        tx.finish(SceneBuild { scene, cache: BodyCache::default(), elapsed_ms: 0.0 });
        state.poll_scene(key);
        assert!(state.pending.is_none());
        assert!(state.on.is_empty());

        state.on.insert(View::Board(0), Board::default());
        let tx = pend(&mut state, View::Board(0), key);
        drop(tx);
        state.poll_scene(key);
        assert!(state.pending.is_none());
        assert_eq!(state.on[&View::Board(0)].failed, Some(key));
    }

    #[test]
    fn a_panel_is_built_with_the_parts_of_every_copy() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        let project = &shell.session.project;
        let (b, n) = project.boards.iter().enumerate().map(|(i, b)| (i, b.components.len())).max_by_key(|x| x.1).unwrap();
        let made = shell.session.run("pcb.panel.new", serde_json::json!({"board": b, "rows": 2, "cols": 3})).unwrap();
        let view = View::Board(made["board"].as_u64().unwrap() as usize);
        let source = shell.v3_source(&view).unwrap();
        assert!(n > 0 && source.board.components.len() == 6 * n);
        // The build key does not change while nothing is edited, so neither may the board.
        assert!(coppercraft_model::Shared::same(&source.board, &shell.v3_source(&view).unwrap().board));
    }

    /// What one frame of the canvas draws: how many shapes, the 3D backdrop, a picture, its words.
    struct Drawn {
        shapes: usize,
        backdrop: bool,
        picture: bool,
        text: Vec<String>,
        /// The middle of each text, up and down.
        rows: Vec<f32>,
    }

    fn drawn(ctx: &egui::Context, shell: &mut Shell) -> Drawn {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0))), ..Default::default() };
        let mut frame = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| shell.canvas(ui, false));
        });
        frame.textures_delta.clear();
        fn walk(shape: &egui::Shape, out: &mut Drawn) {
            out.shapes += 1;
            match shape {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => out.picture = true,
                egui::Shape::Mesh(m) if m.vertices.first().is_some_and(|v| v.color == Color32::from_rgb(58, 64, 76)) => out.backdrop = true,
                egui::Shape::Text(t) => {
                    out.text.push(t.galley.job.text.clone());
                    out.rows.push(t.visual_bounding_rect().center().y);
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Drawn { shapes: 0, backdrop: false, picture: false, text: vec![], rows: vec![] };
        frame.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    #[test]
    fn switching_between_2d_and_3d_never_draws_an_empty_frame() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.v3_reset();
        shell.active = shell.docs.iter().position(|d| d.board().is_some()).expect("the new project has a board");
        let view = shell.v3_view().unwrap();
        drawn(&ctx, &mut shell);
        let flat = drawn(&ctx, &mut shell);
        assert!(!flat.picture && !flat.backdrop);
        let says = |d: &Drawn, text: &str| d.text.iter().any(|t| t.starts_with(text));
        let scene = |worker: Worker<SceneBuild>| {
            let scene = coppercraft_3d::build(&pcb::Board::default(), &coppercraft_3d::NoModels);
            worker.finish(SceneBuild { scene, cache: BodyCache::default(), elapsed_ms: 0.0 });
        };

        // Waiting: the 2D view as it was, and after a moment the pill over it.
        shell.v3_command("view.3d_layout_mode");
        let worker = pend(&mut st(), view.clone(), shell.v3_key());
        let first = drawn(&ctx, &mut shell);
        assert!(shell.v3_on() && !first.picture && !first.backdrop);
        assert_eq!(first.shapes, flat.shapes);
        st().on.get_mut(&view).unwrap().opened = Instant::now().checked_sub(QUIET * 2);
        drawn(&ctx, &mut shell);
        let late = drawn(&ctx, &mut shell);
        assert!(says(&late, "Building 3D view") && says(&late, "Cancel") && !late.backdrop && !late.picture);
        assert!(late.shapes > flat.shapes);
        let row = late.rows[late.text.iter().position(|t| t == "Building 3D view").unwrap()];
        assert!((row - 240.0).abs() < 10.0, "the pill is in the middle, not at {row}");

        scene(worker);
        shell.v3_poll();
        assert!(drawn(&ctx, &mut shell).picture);

        // An edit in 3D: the last picture stays while the board is built again.
        shell.session.run("pcb.place.pad", serde_json::json!({"at": ["1mm", "1mm"]})).unwrap();
        let worker = pend(&mut st(), view.clone(), shell.v3_key());
        let edited = drawn(&ctx, &mut shell);
        assert!(edited.picture && says(&edited, "Updating 3D view"));
        scene(worker);
        shell.v3_poll();
        let again = drawn(&ctx, &mut shell);
        assert!(again.picture && !says(&again, "Updating"));

        shell.v3_command("view.2d_layout_mode");
        let back = drawn(&ctx, &mut shell);
        assert!(!back.picture && !back.backdrop && back.shapes >= flat.shapes);

        // A build that fails says so.
        shell.v3_command("view.3d_layout_mode");
        drop(pend(&mut st(), view, shell.v3_key()));
        shell.v3_poll();
        assert!(says(&drawn(&ctx, &mut shell), "Couldn’t build the 3D view"));
        shell.v3_command("view.2d_layout_mode");
    }

    /// 3 turns a board document to 3D and 2 back; flip and top view need 3D first.
    #[test]
    fn three_d_toggles_per_board() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|d| d.board().is_some()).expect("the new project has a board");
        assert!(!shell.v3_on());
        shell.dispatch("view.3d_layout_mode");
        assert!(shell.v3_on());
        shell.dispatch("view.2d_layout_mode");
        assert!(!shell.v3_on());
        shell.dispatch("view.flip_board");
        assert!(shell.messages.last().is_some_and(|m| m.contains("press 3")));
    }
}
