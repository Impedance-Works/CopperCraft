//! Startup splash and Help > About. The app starts as a small borderless window showing a
//! card with a rendered board, the logo, the name, the version and a status line; the shell loads behind it.
//! After at least three seconds the window gets its frame back, is maximised for the editor and
//! the splash card fades out over the shell. The shell runs behind the card from the moment it
//! exists, so its expensive first frames (font atlas, icons, layout) are done at splash size,
//! and the window is hidden while it grows and shown again only once a frame has been painted
//! at the new size: no stretched splash frame is ever on screen. `COPPERCRAFT_TIMING=1` logs
//! the load and frame times to stderr (and, unlike the other variables, keeps the splash). `COPPERCRAFT_NO_SPLASH=1` and the dev hooks (any other
//! `COPPERCRAFT_*` variable, e.g. `COPPERCRAFT_SHOT`) skip it; `COPPERCRAFT_SHOT_SPLASH=out.png`
//! saves a screenshot of the splash and exits. `COPPERCRAFT_ABOUT=1` opens About at start.
//! Art: assets/brand (brand.py makes the logo and name, render/splash.py the board).

use crate::shell::Shell;
use egui::{Align2, Color32, FontId, Pos2, Rect, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The board, 1920 px wide: the card at 2x, down to its status bar.
const BOARD: &[u8] = include_bytes!("../assets/brand/splash.jpg");
/// The logo on the card, also at 2x.
const TILE: &[u8] = include_bytes!("../assets/brand/png/logo-168.png");
/// The name in white, so it takes any tint.
pub(crate) const NAME: &[u8] = include_bytes!("../assets/brand/png/name.png");
#[cfg(not(target_os = "macos"))]
const ICON: &[u8] = include_bytes!("../assets/brand/png/logo-256.png");

/// The splash window, 16:9.
const SPLASH: Vec2 = vec2(960.0, 540.0);
/// The editor window size when the splash is skipped, and before maximising.
const MAIN: Vec2 = vec2(1440.0, 900.0);
const MIN_SHOW: Duration = Duration::from_secs(3);
const FADE: f32 = 0.45;
/// The website's colours: copper, black and silk.
const COPPER: Color32 = Color32::from_rgb(0xD9, 0x79, 0x3A);
const BLACK: Color32 = Color32::from_rgb(0x14, 0x11, 0x0F);
const SILK: Color32 = Color32::from_rgb(0xF4, 0xF1, 0xE8);

static ABOUT: AtomicBool = AtomicBool::new(false);

/// Files macOS asks the app to open (Finder double-click, Open With, the Dock icon).
#[cfg(target_os = "macos")]
pub type Inbox = fmv_macos_events::Inbox;
#[cfg(not(target_os = "macos"))]
pub type Inbox = ();

/// Ask for the About box (Help > About); the next frame shows it.
pub fn request_about() {
    ABOUT.store(true, Ordering::Relaxed);
}

/// Whether to show the splash at startup.
pub fn enabled() -> bool {
    if std::env::var_os("COPPERCRAFT_SHOT_SPLASH").is_some() {
        return true;
    }
    // Dev and test hooks (COPPERCRAFT_SHOT, _KEYS, _DOC, ...) and COPPERCRAFT_NO_SPLASH skip it.
    !std::env::vars_os().any(|(k, v)| {
        let k = k.to_string_lossy();
        k.starts_with("COPPERCRAFT_") && k != "COPPERCRAFT_TIMING" && !(k == "COPPERCRAFT_NO_SPLASH" && (v.is_empty() || v == "0"))
    })
}

/// The window icon, from the logo.
#[cfg(not(target_os = "macos"))]
fn icon() -> egui::IconData {
    let img = image::load_from_memory(ICON).expect("bundled logo").to_rgba8();
    let (width, height) = img.dimensions();
    egui::IconData { rgba: img.into_raw(), width, height }
}

/// Nothing: the Dock keeps the bundle's icon, which has Apple's margins and a beta's date stamp.
#[cfg(target_os = "macos")]
fn icon() -> egui::IconData {
    egui::IconData::default()
}

pub(crate) fn texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    let img = image::load_from_memory(bytes).expect("bundled art").to_rgba8();
    let opts = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
    ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()), opts)
}

/// The window size of an automated run, the same on every machine so shots and `ui:x,y` clicks
/// line up.
const HEADLESS: Vec2 = vec2(1600.0, 1000.0);

/// `COPPERCRAFT_WINDOW=2560x1440` sets the size of an automated run (logical points), to check how a page lays out.
fn headless_size() -> Vec2 {
    std::env::var("COPPERCRAFT_WINDOW")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(w, h)| Some(vec2(w.trim().parse().ok()?, h.trim().parse().ok()?))))
        .unwrap_or(HEADLESS)
}

/// An automated run (COPPERCRAFT_SHOT, _SHOT_SPLASH, _CLICKS, _KEYS, _FPS, or COPPERCRAFT_NO_PROMPT
/// other than 0): the window must never be seen or take focus. It opens borderless where
/// [`headless_position`] puts it (a hidden window is never painted, so it could not take a
/// screenshot), does not activate, and on macOS the app is an accessory: no Dock icon, no menu
/// bar, never frontmost.
pub fn headless() -> bool {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    std::env::var("COPPERCRAFT_NO_PROMPT").is_ok_and(|v| !v.is_empty() && v != "0") || ["COPPERCRAFT_SHOT", "COPPERCRAFT_SHOT_SPLASH", "COPPERCRAFT_CLICKS", "COPPERCRAFT_KEYS", "COPPERCRAFT_FPS"].iter().any(|k| set(k))
}

/// Where an automated run's window goes on `os`: far off screen, except on Linux, where X11
/// never paints an off-screen window and these runs are on a virtual display.
fn headless_position(os: &str) -> [f32; 2] {
    if os == "linux" { [0.0, 0.0] } else { [-20_000.0, -20_000.0] }
}

/// Where eframe keeps the state of the automated run `pid`. Each run has its own: in one they
/// shared, what an earlier run had folded open was open in every later run of the same build.
fn headless_state(pid: u32) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("coppercraft-headless-{pid}")).join("state.ron")
}

/// Window options: a centred borderless splash, or the editor window straight away; an
/// automated run gets an invisible, non-activating window ([`headless`]).
pub fn native_options(splash: bool) -> eframe::NativeOptions {
    if headless() {
        let viewport = egui::ViewportBuilder::default()
            .with_title("CopperCraft")
            .with_inner_size(if splash { SPLASH } else { headless_size() })
            .with_position(headless_position(std::env::consts::OS))
            .with_decorations(false)
            .with_active(false)
            .with_taskbar(false);
        #[cfg(target_os = "macos")]
        let event_loop_builder: Option<eframe::EventLoopBuilderHook> = Some(Box::new(|b: &mut winit::event_loop::EventLoopBuilder<eframe::UserEvent>| {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            b.with_activation_policy(ActivationPolicy::Accessory).with_default_menu(false).with_activate_ignoring_other_apps(false);
        }));
        #[cfg(not(target_os = "macos"))]
        let event_loop_builder = None;
        // eframe restores window geometry from its storage even with `persist_window` off, and the
        // editor's storage holds the maximised window, which would put the run back on screen at
        // full size (and make every shot a slow 6000 px PNG). A file of its own never holds any.
        let persistence_path = Some(headless_state(std::process::id()));
        let mut options = eframe::NativeOptions { viewport, centered: false, persist_window: false, persistence_path, event_loop_builder, ..Default::default() };
        // A timing run must not wait for the screen: a frame would never take less than its refresh.
        if std::env::var_os("COPPERCRAFT_FPS").is_some() {
            options.wgpu_options.surface.present_mode = eframe::egui_wgpu::wgpu::PresentMode::AutoNoVsync;
        }
        return options;
    }
    let viewport = egui::ViewportBuilder::default().with_title("CopperCraft").with_icon(icon());
    let viewport = if splash {
        viewport.with_inner_size(SPLASH).with_decorations(false).with_resizable(false).with_window_level(egui::WindowLevel::AlwaysOnTop)
    } else {
        viewport.with_inner_size(MAIN).with_min_inner_size([800.0, 500.0])
    };
    // eframe restores the last window geometry from its storage even with `persist_window` off,
    // which would open the splash full size, so a splash start keeps its state in a folder of
    // its own that never holds window geometry (the editor is maximised after the splash).
    let persistence_path = if splash { eframe::storage_dir("Coppercraft").map(|d| d.join("session")) } else { None };
    eframe::NativeOptions { viewport, centered: splash, persist_window: !splash, persistence_path, ..Default::default() }
}

/// Textures for the splash card.
struct Art {
    board: TextureHandle,
    logo: TextureHandle,
    name: TextureHandle,
}

impl Art {
    fn load(ctx: &egui::Context) -> Self {
        Self { board: texture(ctx, "splash-board", BOARD), logo: texture(ctx, "splash-logo", TILE), name: texture(ctx, "splash-name", NAME) }
    }
}

/// What the card shows besides the art.
struct Card<'a> {
    status: &'a str,
    progress: Option<f32>,
}

/// Paint the splash card into `rect` (16:9) with `opacity`: light type over the dark side of the board, and a black status bar.
fn paint_card(painter: &egui::Painter, rect: Rect, art: &Art, card: &Card<'_>, opacity: f32) {
    let mut p = painter.clone();
    p.multiply_opacity(opacity);
    let s = rect.width() / SPLASH.x;
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    let font = |size: f32| FontId::proportional(size * s);
    let quiet = SILK.gamma_multiply(0.75);

    // Black behind it all, so no light edge shows where the picture meets the status bar.
    p.rect_filled(rect, 0.0, BLACK);
    let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 48.0 * s), rect.max);
    p.image(art.board.id(), rect.with_max_y(bar.top()), uv, Color32::WHITE);

    let pad = 44.0 * s;
    let (left, right) = (rect.left() + pad, rect.right() - pad);
    p.image(art.logo.id(), Rect::from_min_size(pos2(left, rect.top() + pad), Vec2::splat(84.0 * s)), uv, Color32::WHITE);
    let name = Rect::from_min_size(pos2(left, rect.top() + 150.0 * s), art.name.size_vec2() * (330.0 * s / art.name.size_vec2().x));
    p.image(art.name.id(), name, uv, SILK);
    let line = |y: f32, text: &str, size: f32, color: Color32| p.text(pos2(left, name.bottom() + y * s), Align2::LEFT_TOP, text, font(size), color);
    line(17.0, "Schematic capture and PCB design", 18.0, SILK);
    line(46.0, &format!("Version {}", crate::version::label()), 14.0, quiet);
    if let Some(built) = crate::version::built_line() {
        line(66.0, &built, 14.0, quiet);
    }

    // Status and copyright along the bottom.
    p.rect_filled(bar, 0.0, BLACK);
    p.text(pos2(left, bar.center().y), Align2::LEFT_CENTER, card.status, font(14.0), SILK);
    p.text(pos2(right, bar.center().y), Align2::RIGHT_CENTER, "\u{a9} CopperCraft contributors", font(12.0), quiet);
    if let Some(f) = card.progress {
        let track = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 4.0 * s), rect.max);
        p.rect_filled(track.with_max_x(track.left() + track.width() * f.clamp(0.0, 1.0)), 0.0, COPPER);
    }
}

/// `COPPERCRAFT_TIMING=1`: print startup timings to stderr.
fn timing() -> bool {
    std::env::var_os("COPPERCRAFT_TIMING").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Give up waiting for the grown window's first frame after this long and show it anyway.
const GROW_TIMEOUT: Duration = Duration::from_millis(1500);

enum Phase {
    Splash,
    /// Hidden while it grows: since when, and how many frames the shell has painted at a size
    /// other than the splash's.
    Growing(Instant, u32),
    Fading(Instant),
    Done,
}

/// The app: the splash first, then the shell.
pub struct Boot {
    shell: Option<Shell>,
    open: Option<PathBuf>,
    art: Option<Art>,
    phase: Phase,
    start: Instant,
    status: String,
    frame: u32,
    /// Frames the shell has run (the first are the slow ones).
    shell_frames: u32,
    /// COPPERCRAFT_TIMING logs the first fading frame only.
    fade_log: bool,
    shot: Option<String>,
    about: bool,
    inbox: Inbox,
}

/// The shell with `open`, or at the Home page (scripted runs get an empty project to draw in).
fn start(ctx: &egui::Context, open: Option<PathBuf>) -> Shell {
    let home = open.is_none() && crate::shell::starts_at_home();
    let mut shell = Shell::new(ctx, open);
    if home {
        shell.start_at_home();
    }
    shell
}

/// The licences of what CopperCraft is built with, where the installer put them (scripts/third_party.py):
/// beside the program on Windows, and in the Mac app or the Linux package. A development build has none.
fn notices() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let places = ["", "../Resources", "../share/doc/coppercraft"];
    places.map(|p| program.with_file_name(p).join("THIRD-PARTY.txt")).into_iter().find(|p| p.is_file())
}

impl Boot {
    pub fn new(ctx: &egui::Context, open: Option<PathBuf>, splash: bool, inbox: Inbox) -> Self {
        #[cfg(target_os = "macos")]
        {
            let ctx = ctx.clone();
            inbox.set_wake(move || ctx.request_repaint());
        }
        if headless() {
            // One invisible window: nothing may leave it (shell/popout.rs).
            ctx.set_embed_viewports(true);
        }
        let about = std::env::var_os("COPPERCRAFT_ABOUT").is_some();
        let mut boot = Self {
            shell: None,
            open,
            art: None,
            phase: Phase::Done,
            start: Instant::now(),
            status: "Loading menus, keymaps and libraries...".into(),
            frame: 0,
            shell_frames: 0,
            fade_log: true,
            shot: std::env::var("COPPERCRAFT_SHOT_SPLASH").ok(),
            about,
            inbox,
        };
        if splash {
            crate::shell::accent::set_dark(crate::shell::prefs::get().dark);
            solidcraft_theme::apply(ctx);
            boot.art = Some(Art::load(ctx));
            boot.phase = Phase::Splash;
        } else {
            boot.shell = Some(start(ctx, boot.open.take()));
        }
        boot
    }

    /// Run the shell for one frame, timing it under COPPERCRAFT_TIMING.
    fn shell_frame(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame, what: &str) {
        let Some(shell) = &mut self.shell else { return };
        let t = Instant::now();
        eframe::App::ui(shell, ui, frame);
        self.shell_frames += 1;
        if timing() && (self.shell_frames <= 3 || what.ends_with("hidden") || (what == "fading" && std::mem::take(&mut self.fade_log))) {
            let size = ui.ctx().content_rect().size();
            eprintln!("COPPERCRAFT_TIMING: shell frame {} ({what}, {:.0}x{:.0}): {:.1} ms", self.shell_frames, size.x, size.y, t.elapsed().as_secs_f64() * 1e3);
        }
    }

    fn splash_frame(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.frame += 1;
        ctx.request_repaint();
        let elapsed = self.start.elapsed();
        // Warm the shell up behind the card, so its first frames are not paid after the grow.
        self.shell_frame(ui, frame, "warm-up");
        if let Some(art) = &self.art {
            let progress = (elapsed.as_secs_f32() / MIN_SHOW.as_secs_f32()).min(if self.shell.is_some() { 1.0 } else { 0.6 });
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("splash-card")));
            paint_card(&painter, ctx.content_rect(), art, &Card { status: &self.status, progress: Some(progress) }, 1.0);
        }
        // Build the shell once the first status line is on screen; it blocks this frame.
        if self.shell.is_none() && self.frame >= 3 {
            let what = match &self.open {
                Some(p) => format!("Opening {}...", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                None => "Starting...".into(),
            };
            let t = Instant::now();
            self.shell = Some(start(&ctx, self.open.take()));
            if timing() {
                eprintln!("COPPERCRAFT_TIMING: Shell::new {:.1} ms, {:.0} ms after start", t.elapsed().as_secs_f64() * 1e3, self.start.elapsed().as_secs_f64() * 1e3);
            }
            self.status = what;
        } else if self.shell.is_some() && elapsed + Duration::from_millis(600) >= MIN_SHOW {
            self.status = "Ready".into();
        }
        if self.frame == 12
            && let Some(path) = self.shot.take()
        {
            let ctx2 = ctx.clone();
            let save = move |img: std::sync::Arc<egui::ColorImage>| {
                let [w, h] = img.size;
                let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8).expect("write screenshot");
                ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(save)));
        }
        if self.shell.is_some() && elapsed >= MIN_SHOW && self.shot.is_none() && self.frame > 12 {
            if headless() {
                // Stay borderless and off screen: no frame, no maximise, no focus, never hidden
                // (a hidden window would not paint the shots).
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(headless_size()));
                self.fade();
            } else {
                Self::grow(&ctx);
                self.phase = Phase::Growing(Instant::now(), 0);
            }
        }
    }

    /// Fade the splash away over the shell, whose Home page plays its launch.
    fn fade(&mut self) {
        self.phase = Phase::Fading(Instant::now());
        if let Some(shell) = &mut self.shell {
            shell.home_launch();
        }
    }

    /// Hide the window, give it its frame back and maximise it for the editor. It is shown
    /// again by [`Self::growing_frame`] once the shell has painted at the new size.
    fn grow(ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
        // On X11 a window that opened with a fixed size keeps that size as its maximum when it becomes resizable.
        ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(Vec2::INFINITY));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(vec2(800.0, 500.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(MAIN));
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
    }

    /// While hidden and growing: paint the shell, and once it has painted twice at the new size
    /// (maximised, or the size has settled) show the window. A frame already sits in the surface
    /// at that size, so the first thing on screen is the editor, never a stretched splash.
    fn growing_frame(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame, since: Instant, painted: u32) {
        let ctx = ui.ctx().clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
        let size = ctx.content_rect().size();
        let grown = (size - SPLASH).length() > 2.0;
        self.shell_frame(ui, frame, if grown { "grown, hidden" } else { "growing, hidden" });
        let painted = painted + grown as u32;
        let maximised = ctx.input(|i| i.viewport().maximized) == Some(true);
        let settled = painted >= 2 && (maximised || since.elapsed() > Duration::from_millis(400));
        let late = since.elapsed() > GROW_TIMEOUT;
        if settled || late {
            if timing() {
                eprintln!("COPPERCRAFT_TIMING: hidden {:.0} ms while growing to {:.0}x{:.0} (maximised {maximised}, {})", since.elapsed().as_secs_f64() * 1e3, size.x, size.y, if late { "timed out" } else { "painted" });
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            if !maximised {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.fade();
        } else {
            self.phase = Phase::Growing(since, painted);
        }
    }

    /// Open what Finder sent (before the shell exists, it opens with it), and quit when asked.
    #[cfg(target_os = "macos")]
    fn apple_events(&mut self, ctx: &egui::Context) {
        for event in self.inbox.drain() {
            match event {
                fmv_macos_events::Event::Open(paths) => {
                    for p in paths {
                        match &mut self.shell {
                            Some(shell) => shell.open_from_os(ctx, &p),
                            None => self.open = Some(p),
                        }
                    }
                }
                fmv_macos_events::Event::Quit => match &mut self.shell {
                    Some(shell) => shell.quit_from_os(ctx),
                    None => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                },
                _ => {}
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn apple_events(&mut self, _ctx: &egui::Context) {}

    fn about_box(&mut self, ctx: &egui::Context) {
        if ABOUT.swap(false, Ordering::Relaxed) {
            self.about = true;
        }
        if !self.about {
            return;
        }
        let art = self.art.get_or_insert_with(|| Art::load(ctx));
        use crate::shell::dialog::{Part, Popup, Size, button, launch, main_button};
        let notices = notices();
        let mut ok = false;
        let shown = Popup { id: "about", title: "About CopperCraft", subtitle: "", size: Size::Medium }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                let w = ui.available_width().min(SPLASH.x);
                let (rect, _) = ui.allocate_exact_size(vec2(w, w * SPLASH.y / SPLASH.x), egui::Sense::hover());
                paint_card(ui.painter(), rect, art, &Card { status: "", progress: None }, 1.0);
            }
            Part::Buttons => ok = main_button(ui, "Close", true).clicked(),
            Part::Status => {
                if let Some(path) = &notices
                    && button(ui, "Third-Party Licences").on_hover_text("The software and fonts CopperCraft is built with").clicked()
                {
                    let _ = launch(path);
                }
                if button(ui, "Source Code").on_hover_text(env!("CARGO_PKG_REPOSITORY")).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(env!("CARGO_PKG_REPOSITORY")));
                }
                ui.label(concat!("Free software, no warranty: ", env!("CARGO_PKG_LICENSE")));
            }
        });
        if ok || shown.enter || shown.close {
            self.about = false;
        }
    }
}

impl eframe::App for Boot {
    fn persist_egui_memory(&self) -> bool {
        !headless()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apple_events(ctx);
        if let Phase::Growing(since, _) = self.phase {
            // Hidden while it grows: eframe runs only this unless asked to paint anyway.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
            if since.elapsed() > GROW_TIMEOUT + Duration::from_millis(500) {
                // The hidden window never painted: show it anyway rather than stay invisible.
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.fade();
            }
        }
        if let Some(shell) = &mut self.shell {
            shell.dev_logic(ctx);
            shell.background(ctx);
        } else if headless() {
            // Still loading: keep a hidden headless window's ui running so the splash finishes.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn on_exit(&mut self) {
        if let Some(shell) = &mut self.shell {
            shell.install_update();
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The shell runs behind the splash card: clicks and keys there are not for it.
        if matches!(self.phase, Phase::Splash | Phase::Growing(..)) {
            raw.events.clear();
        }
        if let Some(shell) = &mut self.shell {
            shell.raw_input_hook(ctx, raw);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        match self.phase {
            Phase::Splash => return self.splash_frame(ui, frame),
            Phase::Growing(since, painted) => return self.growing_frame(ui, frame, since, painted),
            Phase::Fading(t) => {
                let f = t.elapsed().as_secs_f32() / FADE;
                if f >= 1.0 {
                    self.phase = Phase::Done;
                }
                self.shell_frame(ui, frame, "fading");
                let ctx = ui.ctx().clone();
                if let Some(art) = &self.art {
                    let rect = Rect::from_center_size(ctx.content_rect().center(), SPLASH);
                    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("splash-fade")));
                    let ease = 1.0 - (1.0 - f.min(1.0)).powi(2);
                    paint_card(&painter, rect, art, &Card { status: "Ready", progress: Some(1.0) }, 1.0 - ease);
                }
                ctx.request_repaint();
            }
            Phase::Done => {
                if self.shell_frames < 3 {
                    // A start without the splash: its first frames, for COPPERCRAFT_TIMING.
                    self.shell_frame(ui, frame, "first");
                } else if let Some(shell) = &mut self.shell {
                    shell.timed_ui(ui, frame);
                }
            }
        }
        let ctx = ui.ctx().clone();
        self.about_box(&ctx);
    }
}

#[cfg(test)]
mod position_tests {
    use super::{headless_position, headless_state};

    #[test]
    fn automated_runs_do_not_share_what_is_folded_open() {
        assert_ne!(headless_state(1), headless_state(2));
    }

    #[test]
    fn automated_runs_stay_off_screen_except_on_linux() {
        assert_eq!(headless_position("linux"), [0.0, 0.0]);
        for os in ["macos", "windows"] {
            assert!(headless_position(os).iter().all(|v| *v <= -20_000.0), "{os}");
        }
    }
}
