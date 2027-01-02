//! The one way to run slow work off the window's thread, and its standard progress popup (#652).
//!
//! [`Job::start`] runs a closure on a named thread and hands back the receiving end. The closure
//! gets a [`Worker`] to say what it is doing (`step`, `progress`), to hand over early results
//! (`part`, as the 3D view's quick preview) and to see that nobody waits for it any more
//! (`cancelled`). The owner calls [`Job::poll`] each frame. A closure that panics, or a thread
//! that could not start, arrives as an ordinary error, so nothing waits for ever.
//!
//! Work the design must not change under goes through [`Shell::run_job`]: one at a time, the
//! window keeps drawing but takes no input, and after 0.3 s the progress popup
//! shows the task, its step, a bar and the time so far.
//! Work that only fills a panel (a supplier search) holds its own [`Job`] and shows its own
//! spinner there.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::{Shell, dialog};
use coppercraft_model::progress;

/// Work quicker than this never shows the popup, so it does not flash.
const DELAY: Duration = Duration::from_millis(300);

/// The threads that watched work shares itself out over. The window draws on rayon's shared ones while
/// it holds egui's lock, which a report has to wait for: on the same threads each would wait for the
/// other for ever.
static THREADS: LazyLock<Option<rayon::ThreadPool>> = LazyLock::new(|| rayon::ThreadPoolBuilder::new().thread_name(|n| format!("coppercraft-work {n}")).build().ok());

/// What a job says it is doing. `total` 0 means the amount of work is not known.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Progress {
    pub step: String,
    pub done: usize,
    pub total: usize,
}

struct Shared {
    title: String,
    cancel: AtomicBool,
    progress: Mutex<Progress>,
    ctx: egui::Context,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut self.progress.lock().unwrap_or_else(|e| e.into_inner()));
        self.ctx.request_repaint();
    }

    fn progress(&self) -> Progress {
        self.progress.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// What a job has sent since the last poll.
pub enum Update<T> {
    /// An early result; more follows.
    Part(T),
    /// The result, or why there is none. Nothing follows.
    Done(Result<T, String>),
}

/// The work's side of a job.
pub struct Worker<T> {
    tx: Sender<Update<T>>,
    shared: Arc<Shared>,
}

impl<T> Worker<T> {
    /// Say what is being done now, in the user's words: "Pouring GND on Layer 3".
    pub fn step(&self, text: impl Into<String>) {
        let text = text.into();
        self.shared.update(|p| p.step = text);
    }

    /// `done` of `total` pieces are finished; the popup's bar and percentage follow.
    pub fn progress(&self, done: usize, total: usize) {
        self.shared.update(|p| (p.done, p.total) = (done, total));
    }

    /// True once the result is no longer wanted (Cancel, or the owner went away): stop early.
    pub fn cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Relaxed)
    }

    /// Run `work` with what the engine says of its progress shown as this job's.
    pub fn watch<R: Send>(&self, work: impl FnOnce() -> R + Send) -> R {
        let shared = self.shared.clone();
        let to = Arc::new(move |step: &str, done, total| {
            shared.update(|p| *p = Progress { step: step.to_string(), done, total });
            !shared.cancel.load(Ordering::Relaxed)
        });
        let work = move || progress::watch(to, work);
        match &*THREADS {
            Some(threads) => threads.install(work),
            None => work(),
        }
    }

    fn send(&self, update: Update<T>) -> bool {
        let sent = self.tx.send(update).is_ok();
        self.shared.ctx.request_repaint();
        sent
    }

    /// Hand over an early result. False when nobody waits for the job any more.
    pub fn part(&self, value: T) -> bool {
        self.send(Update::Part(value))
    }

    /// Finish by hand: tests feed a job without a thread.
    #[cfg(test)]
    pub fn finish(self, value: T) {
        self.send(Update::Done(Ok(value)));
    }
}

/// The owner's side of a job. Dropping it tells the work to stop (`Worker::cancelled`) and
/// throws its result away.
pub struct Job<T> {
    rx: Receiver<Update<T>>,
    shared: Arc<Shared>,
    started: Instant,
    over: bool,
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> &str {
    payload.downcast_ref::<&str>().copied().or_else(|| payload.downcast_ref::<String>().map(String::as_str)).unwrap_or("no reason given")
}

impl<T: Send + 'static> Job<T> {
    /// Run `work` on its own thread. `title` names the task for the popup and for errors
    /// ("Opening the LED Board example"); `ctx` is repainted whenever there is news.
    pub fn start(title: &str, ctx: &egui::Context, work: impl FnOnce(&Worker<T>) -> T + Send + 'static) -> Self {
        let (worker, job) = Self::pair(title, ctx);
        let (tx, name) = (worker.tx.clone(), title.to_string());
        let spawned = std::thread::Builder::new().name(format!("coppercraft-job {title}")).spawn(move || {
            let done = catch_unwind(AssertUnwindSafe(|| work(&worker)));
            worker.send(Update::Done(done.map_err(|p| format!("{name} stopped unexpectedly ({}). Try again.", panic_text(&*p)))));
        });
        if let Err(e) = spawned {
            let _ = tx.send(Update::Done(Err(format!("{title} could not start: {e}"))));
        }
        job
    }

    /// A job and its worker, not yet running anywhere.
    pub fn pair(title: &str, ctx: &egui::Context) -> (Worker<T>, Self) {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared { title: title.to_string(), cancel: AtomicBool::new(false), progress: Mutex::default(), ctx: ctx.clone() });
        (Worker { tx, shared: shared.clone() }, Job { rx, shared, started: Instant::now(), over: false })
    }

    fn lost(&self) -> Update<T> {
        Update::Done(Err(format!("{} stopped unexpectedly. Try again.", self.shared.title)))
    }

    /// Tell the work to stop (`Worker::cancelled`); `poll` still says when it has.
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    /// The next thing the job sent, if any. Never waits. After `Done` there is nothing more.
    pub fn poll(&mut self) -> Option<Update<T>> {
        if self.over {
            return None;
        }
        let got = match self.rx.try_recv() {
            Ok(update) => update,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => self.lost(),
        };
        self.over = matches!(got, Update::Done(_));
        Some(got)
    }

    /// The result once the job has finished, for jobs that send no parts.
    pub fn poll_done(&mut self) -> Option<Result<T, String>> {
        loop {
            if let Update::Done(result) = self.poll()? {
                return Some(result);
            }
        }
    }

    /// Wait for the result, for one that is nearly there and sends no parts.
    pub fn wait(self) -> Result<T, String> {
        loop {
            match self.rx.recv() {
                Ok(Update::Part(_)) => {}
                Ok(Update::Done(result)) => return result,
                Err(_) => return Err(format!("{} stopped unexpectedly. Try again.", self.shared.title)),
            }
        }
    }

    /// What the job says it is doing, for one that shows it in its own place.
    pub fn progress(&self) -> Progress {
        self.shared.progress()
    }

    /// What the popup needs of this job.
    pub fn view(&self) -> View {
        View { shared: self.shared.clone(), started: self.started }
    }
}

/// A job as the progress popup sees it: its title, what it says it is doing and when it began.
pub struct View {
    shared: Arc<Shared>,
    started: Instant,
}

fn elapsed_text(secs: u64) -> String {
    match (secs / 60, secs % 60) {
        (0, 1) => "1 second".into(),
        (0, s) => format!("{s} seconds"),
        (m, s) => format!("{m} min {s} s"),
    }
}

impl View {
    pub fn title(&self) -> &str {
        &self.shared.title
    }

    /// The standard progress popup. The window takes no input while it is up, and for the first
    /// 0.3 s nothing is drawn. True when the user asked to stop (Cancel, the close button or
    /// Esc), which only a task that says it `can_cancel` offers.
    pub fn popup(&self, ctx: &egui::Context, can_cancel: bool) -> bool {
        let waited = self.started.elapsed();
        ctx.set_cursor_icon(super::pointer::shape(super::pointer::Action::Waiting(can_cancel)));
        if waited < DELAY {
            dialog::block_input(ctx, "job");
            ctx.request_repaint_after(DELAY - waited);
            return false;
        }
        // The time and the moving bar change without any news from the job.
        ctx.request_repaint_after(Duration::from_millis(50));
        let progress = self.shared.progress();
        let mut cancel = false;
        let popup = dialog::Popup { id: "job", title: self.title(), subtitle: "", size: dialog::Size::Small };
        let shown = popup.show_blocking(ctx, |ui, part| match part {
            dialog::Part::Body => bar(ui, &progress, waited.as_secs_f32()),
            dialog::Part::Buttons => cancel |= can_cancel && dialog::button(ui, "Cancel").clicked(),
            dialog::Part::Status => drop(ui.label(elapsed_text(waited.as_secs()))),
        });
        can_cancel && (cancel || shown.close)
    }
}

/// The step with its percentage, over the bar: filled as far as the work has come, or a piece
/// moving from side to side when the amount of work is not known.
fn bar(ui: &mut egui::Ui, progress: &Progress, time: f32) {
    let t = solidcraft_theme::Tokens::get();
    let known = progress.total > 0;
    let fraction = if known { (progress.done as f32 / progress.total as f32).clamp(0.0, 1.0) } else { 0.0 };
    ui.horizontal(|ui| {
        ui.label(if progress.step.is_empty() { "Working" } else { &progress.step });
        if known {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(egui::RichText::new(format!("{:.0}%", fraction * 100.0)).strong()));
        }
    });
    ui.add_space(4.0);
    let (track, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 8.0), egui::Sense::hover());
    ui.painter().rect_filled(track, 4, t.field);
    let fill = if known {
        egui::Rect::from_min_size(track.min, egui::vec2(track.width() * fraction, track.height()))
    } else {
        // There and back every 2.4 s.
        let phase = (time / 1.2) % 2.0;
        let along = if phase > 1.0 { 2.0 - phase } else { phase };
        let width = track.width() * 0.3;
        egui::Rect::from_min_size(track.min + egui::vec2((track.width() - width) * along, 0.0), egui::vec2(width, track.height()))
    };
    ui.painter().rect_filled(fill, 4, t.accent);
    ui.add_space(4.0);
}

type Then = Box<dyn FnOnce(&mut Shell)>;

/// The task the window is waiting for.
struct Running {
    view: View,
    can_cancel: bool,
    /// It writes files: the window stays open until it is done.
    writes: bool,
    /// What to do with the result, once there is one.
    poll: Box<dyn FnMut() -> Option<Then>>,
}

/// The shell's slot for the one task the design waits for.
pub struct Jobs {
    ctx: egui::Context,
    running: Option<Running>,
    /// How long a task may hold the window before it goes on in the background: what is over by
    /// then feels like any click. Tests wait for the result, so they can look at it straight away.
    patience: Duration,
}

impl Jobs {
    pub fn new(ctx: &egui::Context) -> Self {
        Self { ctx: ctx.clone(), running: None, patience: if cfg!(test) { Duration::MAX } else { Duration::from_millis(40) } }
    }

    /// Whether tests wait for a task, so they can look at its result straight away.
    #[cfg(test)]
    pub(super) fn waits(&self) -> bool {
        !self.patience.is_zero()
    }

    /// The window's context, to start a [`Job`] of one's own with.
    pub(super) fn ctx(&self) -> &egui::Context {
        &self.ctx
    }

    /// Leave every task to later frames, as a slow one is outside the tests.
    #[cfg(test)]
    pub(super) fn wait_not_at_all(&mut self) {
        self.patience = Duration::ZERO;
    }
}

impl Shell {
    /// True while a task holds the window: nothing may edit the design until it is over.
    pub(super) fn job_running(&self) -> bool {
        self.jobs.running.is_some()
    }

    /// Turn `title` down, with a line in Messages, while another task is still running. A save asks
    /// before it reads the disk: a running save's own files look like another program's changes.
    pub(super) fn job_refuses(&mut self, title: &str) -> bool {
        let Some(busy) = &self.jobs.running else { return false };
        self.messages.push(format!("{title} did not start: {} is still running, wait for it to finish", busy.view.title()));
        true
    }

    /// Start `work` off the window's thread; `then` gets its result on the window's thread, or
    /// the error if it failed or panicked. `can_cancel` offers Cancel, which throws the result
    /// away without calling `then`, so only work that changes nothing until `then` may allow it.
    /// False, with a line in Messages, when another task is still running.
    pub(super) fn start_job<T: Send + 'static>(
        &mut self, title: &str, can_cancel: bool, work: impl FnOnce(&Worker<T>) -> T + Send + 'static, then: impl FnOnce(&mut Shell, Result<T, String>) + 'static,
    ) -> bool {
        if self.job_refuses(title) {
            return false;
        }
        let mut job = Job::start(title, &self.jobs.ctx, work);
        let view = job.view();
        let mut then = Some(then);
        let poll = move || {
            let result = job.poll_done()?;
            let then = then.take()?;
            Some(Box::new(move |shell: &mut Shell| then(shell, result)) as Then)
        };
        self.jobs.running = Some(Running { view, can_cancel, writes: false, poll: Box::new(poll) });
        true
    }

    /// [`Shell::start_job`] for callers: a quick task is over before this returns.
    pub(super) fn run_job<T: Send + 'static>(
        &mut self, title: &str, can_cancel: bool, work: impl FnOnce(&Worker<T>) -> T + Send + 'static, then: impl FnOnce(&mut Shell, Result<T, String>) + 'static,
    ) {
        if self.start_job(title, can_cancel, work, then) {
            self.job_wait();
        }
    }

    /// [`Shell::run_job`] for an engine command: one that `writes` files cannot be cancelled, and
    /// the window does not close under it.
    pub(super) fn run_job_writing<T: Send + 'static>(
        &mut self, title: &str, writes: bool, work: impl FnOnce(&Worker<T>) -> T + Send + 'static, then: impl FnOnce(&mut Shell, Result<T, String>) + 'static,
    ) {
        if self.start_job(title, !writes, work, then) {
            if let Some(running) = &mut self.jobs.running {
                running.writes = writes;
            }
            self.job_wait();
        }
    }

    /// Whether the running task writes files.
    pub(super) fn job_writing(&self) -> bool {
        self.jobs.running.as_ref().is_some_and(|r| r.writes)
    }

    fn job_wait(&mut self) {
        if self.jobs.patience.is_zero() {
            return; // Not even one look: a task that was over at once would be handed over here.
        }
        let began = Instant::now();
        while !self.job_poll() && began.elapsed() < self.jobs.patience {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Hand a finished task its result. True when no task is running any more.
    fn job_poll(&mut self) -> bool {
        let Some(then) = self.jobs.running.as_mut().map(|r| (r.poll)()) else { return true };
        let Some(then) = then else { return false };
        self.jobs.running = None;
        (self.drag_view, self.poly.held, self.tune.held, self.opts.drag_feedback) = (None, None, None, None);
        then(self);
        true
    }

    /// Each frame: finish the running task, or keep the window closed to input and show the
    /// progress popup. Cancel drops the task, and what it was building with it.
    pub(super) fn jobs_frame(&mut self, ctx: &egui::Context) {
        let over = self.job_poll();
        super::popout::set_busy(ctx, !over);
        self.tune_poll(ctx);
        self.tune_suggest_frame();
        if over {
            return;
        }
        let Some(running) = &self.jobs.running else { return };
        if self.export.is_some() {
            return;
        }
        if running.view.popup(ctx, running.can_cancel) {
            self.job_cancel();
        }
    }

    /// Drop the running task without saying anything in Messages.
    pub(super) fn job_drop(&mut self) {
        if self.jobs.running.take().is_some() {
            (self.drag_view, self.poly.held, self.tune.held, self.opts.drag_feedback) = (None, None, None, None);
        }
    }

    /// Drop the running task. Nothing has changed yet: that is what `then` would have done.
    pub(super) fn job_cancel(&mut self) {
        let title = self.jobs.running.as_ref().map(|r| r.view.title().to_string());
        self.home.resuming = false;
        self.reloaded(std::path::Path::new(""), false);
        self.job_drop();
        if let Some(title) = title {
            self.messages.push(format!("{title}: cancelled, nothing was changed"));
        }
    }

    /// `job:demo` and `job:busy` in COPPERCRAFT_CLICKS: a task that only waits, to look at the
    /// popup with a known amount of work and without one.
    pub(super) fn job_demo(&mut self, known: bool) {
        let work = move |w: &Worker<()>| {
            for rule in 0..600 {
                if w.cancelled() {
                    return;
                }
                if known {
                    w.step(format!("Clearance, rule {} of 8", rule / 75 + 1));
                    w.progress(rule, 600);
                } else {
                    w.step("Reading the board");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        self.start_job(if known { "Checking Design Rules" } else { "Opening Project" }, true, work, |_, _| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, mut draw: impl FnMut(&egui::Context)) -> Vec<String> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| draw(ui.ctx()));
        out.textures_delta.clear();
        texts(&out.shapes)
    }

    /// The window draws on rayon's shared threads while it holds egui's lock, and saying how far the
    /// work has come waits for that lock: work on those same threads would wait for the window,
    /// and the window for it, for ever.
    #[test]
    fn work_that_reports_from_every_thread_leaves_the_window_its_own() {
        let ctx = egui::Context::default();
        let (reporting, reports) = channel();
        let job = Job::start("Repour", &ctx, move |worker: &Worker<()>| {
            worker.watch(|| {
                let to = progress::sink().expect("watched");
                rayon::broadcast(|_| {
                    let _ = reporting.send(());
                    to("Pouring", 0, 0);
                });
            });
        });
        // Less than the 10 s after which a debug egui gives up on its lock, and frees the threads.
        let wait = Duration::from_secs(5);
        let drawn = ctx.memory_mut(|_| {
            for _ in 0..rayon::current_num_threads() {
                reports.recv_timeout(wait).expect("a thread of the work reports");
            }
            let (tx, rx) = channel();
            rayon::spawn(move || _ = tx.send(()));
            rx.recv_timeout(wait).is_ok()
        });
        assert!(drawn, "the window could not draw while the work reported");
        drop(job);
    }

    #[test]
    fn a_job_that_panics_gives_an_error_and_does_not_wedge_the_window() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let got = std::rc::Rc::new(std::cell::RefCell::new(None));
        let seen = got.clone();
        let work = |_: &Worker<u32>| -> u32 { panic!("the board has no outline") };
        assert!(shell.start_job("Checking Design Rules", false, work, move |_, r| *seen.borrow_mut() = Some(r)));
        // The window keeps running frames while the task dies, and is free again afterwards.
        let started = Instant::now();
        while shell.job_running() {
            assert!(started.elapsed() < Duration::from_secs(20), "the window is still waiting for a task that panicked");
            frame(&ctx, vec![], |ctx| shell.jobs_frame(ctx));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(got.borrow().clone(), Some(Err("Checking Design Rules stopped unexpectedly (the board has no outline). Try again.".to_string())));
        // The next task starts and finishes as usual.
        let seen = got.clone();
        shell.run_job("Annotating", false, |_| 7, move |_, r| *seen.borrow_mut() = Some(r));
        assert_eq!(got.borrow().clone(), Some(Ok(7)));
        assert!(!shell.job_running());
    }

    #[test]
    fn a_worker_that_goes_away_without_a_result_is_an_error() {
        let (worker, mut job) = Job::<u32>::pair("Opening Project", &egui::Context::default());
        assert!(job.poll().is_none());
        assert!(worker.part(1));
        assert!(matches!(job.poll(), Some(Update::Part(1))));
        drop(worker);
        assert!(matches!(job.poll(), Some(Update::Done(Err(e))) if e == "Opening Project stopped unexpectedly. Try again."));
        assert!(job.poll().is_none(), "nothing follows the result");
    }

    #[test]
    fn dropping_a_job_tells_the_work_to_stop() {
        let (worker, job) = Job::<u32>::pair("Opening Project", &egui::Context::default());
        assert!(!worker.cancelled());
        drop(job);
        assert!(worker.cancelled());
        assert!(!worker.part(1), "nobody is waiting for parts either");
    }

    #[test]
    fn a_second_task_is_refused_while_one_runs() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        let (release, wait) = channel::<()>();
        assert!(shell.start_job("Checking Design Rules", false, move |_| wait.recv().is_ok(), |_, _| {}));
        assert!(!shell.start_job("Repouring", false, |_| (), |_, _| {}));
        assert_eq!(shell.messages.last().map(String::as_str), Some("Repouring did not start: Checking Design Rules is still running, wait for it to finish"));
        drop(release);
        while !shell.job_poll() {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn old_view(worker: &Worker<()>, job: &Job<()>, age: Duration) -> View {
        worker.step("Clearance, Top Layer");
        worker.progress(3, 4);
        View { started: Instant::now().checked_sub(age).expect("the clock is past its first seconds"), ..job.view() }
    }

    #[test]
    fn the_popup_waits_a_moment_then_shows_the_step_the_bar_and_the_time() {
        let ctx = egui::Context::default();
        let (worker, job) = Job::<()>::pair("Checking Design Rules", &ctx);
        let quick = old_view(&worker, &job, Duration::ZERO);
        assert_eq!(frame(&ctx, vec![], |ctx| _ = quick.popup(ctx, true)), Vec::<String>::new(), "quick work must not flash a popup");
        let slow = old_view(&worker, &job, Duration::from_secs(8));
        // egui only measures a new popup in its first frame.
        frame(&ctx, vec![], |ctx| _ = slow.popup(ctx, true));
        let seen = frame(&ctx, vec![], |ctx| _ = slow.popup(ctx, true));
        for text in ["Checking Design Rules", "Clearance, Top Layer", "75%", "8 seconds", "Cancel"] {
            assert!(seen.iter().any(|s| s == text), "{text} is missing from {seen:?}");
        }
        // Work whose size is not known shows no percentage, and work that cannot stop no Cancel.
        worker.progress(0, 0);
        let seen = frame(&ctx, vec![], |ctx| _ = slow.popup(ctx, false));
        assert!(!seen.iter().any(|s| s.ends_with('%') || s == "Cancel"), "{seen:?}");
    }

    #[test]
    fn esc_cancels_only_a_task_that_can_stop() {
        let esc = || vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        let ctx = egui::Context::default();
        let (worker, job) = Job::<()>::pair("Checking Design Rules", &ctx);
        let view = old_view(&worker, &job, Duration::from_secs(1));
        let mut asked = false;
        frame(&ctx, vec![], |ctx| _ = view.popup(ctx, true));
        frame(&ctx, esc(), |ctx| asked = view.popup(ctx, false));
        assert!(!asked, "Esc must not stop a task that cannot be cancelled");
        frame(&ctx, esc(), |ctx| asked = view.popup(ctx, true));
        assert!(asked);
    }

    #[test]
    fn cancel_drops_the_task_and_never_runs_its_ending() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let (release, wait) = channel::<()>();
        assert!(shell.start_job("Opening the LED Board example", true, move |_| wait.recv().is_ok(), |_, _| panic!("a cancelled task must not deliver")));
        let Some(running) = &mut shell.jobs.running else { panic!("the task is running") };
        running.view.started = Instant::now().checked_sub(Duration::from_secs(1)).expect("the clock is past its first second");
        // A click beside the popup is not Cancel.
        let pos = egui::pos2(5.0, 5.0);
        let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        for events in [vec![], vec![egui::Event::PointerMoved(pos), press(true)], vec![press(false)], vec![]] {
            frame(&ctx, events, |ctx| shell.jobs_frame(ctx));
        }
        assert!(shell.job_running());
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&ctx, vec![esc], |ctx| shell.jobs_frame(ctx));
        assert!(!shell.job_running());
        assert_eq!(shell.messages.last().map(String::as_str), Some("Opening the LED Board example: cancelled, nothing was changed"));
        drop(release);
    }

    #[test]
    fn the_time_so_far_reads_as_words() {
        assert_eq!([0, 1, 8, 59, 65].map(elapsed_text), ["0 seconds", "1 second", "8 seconds", "59 seconds", "1 min 5 s"]);
    }
}
