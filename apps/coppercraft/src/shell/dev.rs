//! Dev hook for agents and CI: `COPPERCRAFT_SHOT=out.png` saves one screenshot after a few frames
//! and exits; `COPPERCRAFT_DOC=1` picks the document, `COPPERCRAFT_KEYS="P"` types keys first
//! (comma separated strokes, e.g. "P,W" or "Ctrl+Q"; `key:Ctrl+W` sends a raw key event with the
//! physical Ctrl key and no Cmd, as a PC keyboard on a Mac would, through the normal key handling). `COPPERCRAFT_CLICKS` then drives the canvas,
//! `;` separated, in document mils (Y up): `x,y` left click, `r` right click, `d` double click,
//! `@x,y` moves the cursor only (for previews), `k:Esc` presses a key, `drag:x,y>x,y` drags with
//! the select tool and `hold:x,y>x,y` stops before the release (to show the live drag), `c:x,y`
//! Ctrl+clicks (net highlight), `view:x,y,zoom` centres the view (zoom in px per mil) and
//! `shift:on` / `shift:off` holds Shift for the clicks after it (`ctrl:on` / `ctrl:off` Ctrl, for box selection), `cmd:<id>` runs a menu command by id, `outjob:<file>|<Container/Output>` opens an Export Set tab and that output's Configure window, `part:<id>` picks a part as the Components panel does, `doc:N` switches tab, `net:<name>` names the power port or net label being placed (its dropdown), `value:<text>` sets the selected component's Value as its Properties field does, `save:<path>` saves the project there, `eco:validate`, `eco:execute` and `eco:close` press the change order's buttons, `need:choose=R1`, `need:off=R1`, `need:undo=R1` and `need:go` those of Parts Need a Footprint, `contrib:open=ID,ID`, `contrib:to=LIBRARY`, `contrib:preview` and `contrib:send` open and press Contribute Part, `job:demo` and `job:busy` start a task that only waits, to show the progress popup with and without a known amount of work, `remote:push`, `remote:pull`, `remote:ours` and `remote:theirs` press History's (open it with COPPERCRAFT_PANELS), `release:<name>` makes a release there, `dock:<panel>:<left|right|bottom|float|other panel>` drags a panel there by its header (`hold:` stops before the release; see shell/docking.rs). `COPPERCRAFT_WIZARD=params.json` opens Design > Make Part
//! filled from library.create_part params (an array makes them in turn) and the click
//! `wizard:create` presses Create. `COPPERCRAFT_FPS=N` opens the first board (or the tab
//! `COPPERCRAFT_DOC` names), pans and zooms it for N frames, prints frame and canvas times (ms:
//! mean, p50, p95, max) to stderr and exits. `COPPERCRAFT_FPS_MODE=select` instead clicks a
//! different point of the view each frame and `drag` drags what is at `COPPERCRAFT_FPS_AT=x,y`
//! (mils, default the view centre) a little further each frame without dropping it; both also
//! print the time of the click or drag step itself ("op ms"). A "fps stages ms" line gives each
//! stage's mean ms a frame (see stages.rs and docs/performance.md). `tabs` switches to the next
//! schematic tab every 10 frames, and its "op ms" are the frames right after each switch. `zoom`
//! turns the wheel over `COPPERCRAFT_FPS_AT`, from the view to a pad's size and back, and `move` moves
//! the pointer round it (after `COPPERCRAFT_CLICKS="cmd:pcb.route.interactive;x,y"` that routes).
//! Timing runs do not wait for the screen: fps_paint.rs draws and times their frames.
//! The canvas frame timer is left out of these headless runs, unless `COPPERCRAFT_FRAME_TIMES=1`
//! is set: it then shows the same made-up set of frames every time, for a repeatable picture.
//! `ui:x,y` clicks the window at screen point x,y (logical points from the top left, so a
//! button in a dialog) with real pointer events, `dbl:x,y` double-clicks there, `rui:x,y` right-clicks
//! there (a context menu), `type:text` types into the focused field and
//! `press:Enter` presses a key the same way, and `uidrag:x,y>x,y` drags there with the left button; the steps after one wait until it has landed.
//! `open:<path>` opens a project as Home's Recent list does, and `edit:<part>` a library part as
//! the Projects panel does. A project or board that opens in the
//! background is waited for; `COPPERCRAFT_SHOT_OPENING=1` pictures its "Opening" notice
//! instead, and `=task` waits for that but pictures the progress of the last step's command.
//! `COPPERCRAFT_GLIDE=0.4` pictures the texts Tidy Silkscreen moves that many seconds on their way.
//! `COPPERCRAFT_SLOW_FRAME_MS=50` makes a shot run name each step with its frame and every frame
//! that took longer than that, which is how to find what a click costs.
//! A `COPPERCRAFT_FPS` run plays the keys and steps first and does not time them, so they set up
//! what is timed: `COPPERCRAFT_CLICKS="cmd:pcb.view.single_layer_mode"` times single layer mode.
//! A step the runner cannot read (`ctrl:1`, a misspelt step) is refused with the fix on stderr:
//! the steps after it do not run and the shot run exits with status 2.
//! The control channel replaces this later.

use super::Shell;
use super::tools::Click;
use coppercraft_model::geom::{Point, mil};

#[derive(Default)]
pub struct Dev {
    shot: Option<String>,
    keys: Vec<String>,
    clicks: Vec<String>,
    /// A cursor the clicks set, used when the real pointer is not over the canvas.
    pub cursor: Option<Point>,
    /// Holds Shift for the clicks that follow (`shift:on`, `shift:off`).
    pub shift: bool,
    /// Holds Ctrl (Cmd on a Mac) for the box selections that follow (`ctrl:on`, `ctrl:off`).
    pub ctrl: bool,
    pub frame: u32,
    pub fps: Option<Fps>,
    /// A `ui:`, `type:` or `press:` step being played through raw input, and the frame it reached.
    raw: Option<(Raw, u8)>,
    /// The frame the last step finished on; the shot waits a few frames after it.
    quiet: u32,
    /// When the last raw click was released: the next waits so egui does not count them together.
    clicked: Option<std::time::Instant>,
    /// When the shot run's first frame ran, for the deadline that shoots whatever is pending.
    start: Option<std::time::Instant>,
    /// When the ui last ran, so a logic-only pass can say the window stopped painting.
    last_ui: Option<std::time::Instant>,
    /// Set by docking while a scripted drag holds the frame count.
    pub held: bool,
    warned: bool,
    /// The screenshot is asked for and not yet saved: a hidden window needs asking for that frame too.
    shooting: bool,
    /// A step the run could not read, and what to write instead; a shot run exits on it.
    pub refused: Option<String>,
    /// Since when a timing run has waited for background work without a break.
    waiting: Option<std::time::Instant>,
}

/// The board that is still opening, as `dev_busy` names it.
const OPENING: &str = "opening the document";

/// The longest a timing run waits for background work.
const BUSY_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// A shot run shoots by this many seconds after its first frame even if something still holds
/// it (`COPPERCRAFT_SHOT_DEADLINE` overrides), and the process exits 30 s after that if even the
/// screenshot never lands, so an automated run never hangs.
fn shot_deadline() -> f32 {
    std::env::var("COPPERCRAFT_SHOT_DEADLINE").ok().and_then(|s| s.parse().ok()).unwrap_or(30.0)
}

/// A shot run names every frame that comes more than this many seconds after the one before:
/// 2 s, or `COPPERCRAFT_SLOW_FRAME_MS` to find what a click costs (each step is then named with
/// its frame too).
fn slow_frame() -> f32 {
    slow_frame_ms().map_or(2.0, |ms| ms / 1000.0)
}

fn slow_frame_ms() -> Option<f32> {
    std::env::var("COPPERCRAFT_SLOW_FRAME_MS").ok().and_then(|s| s.parse().ok())
}

enum Raw {
    /// A point and whether to double-click it.
    Click(egui::Pos2, bool),
    /// A right click at a point (opens context menus).
    RightClick(egui::Pos2),
    /// A drag with the left button from one point to another.
    Drag(egui::Pos2, egui::Pos2),
    Text(String),
    Key(egui::Key, egui::Modifiers),
}

/// The largest coordinate a step may give, in mils (a 25 m sheet or board).
const FAR: f64 = 1e6;

/// A number a step gives: finite and within FAR.
fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() <= FAR)
}

/// `x,y` in mils.
fn point(s: &str) -> Option<Point> {
    let (x, y) = s.split_once(',')?;
    Some(Point { x: mil(num(x)?), y: mil(num(y)?) })
}

/// `Enter`, `Ctrl+S`, `Cmd+Shift+Z`: a key egui knows and the modifiers ctrl, shift, alt, cmd.
fn key(k: &str) -> Option<(egui::Key, egui::Modifiers)> {
    let (mods, name) = k.trim().rsplit_once('+').unwrap_or(("", k.trim()));
    let mods: Vec<String> = mods.split('+').filter(|m| !m.is_empty()).map(str::to_ascii_lowercase).collect();
    if mods.iter().any(|m| !["ctrl", "shift", "alt", "cmd"].contains(&m.as_str())) {
        return None;
    }
    let has = |m: &str| mods.iter().any(|x| x == m);
    let command = has("cmd") || (!cfg!(target_os = "macos") && has("ctrl"));
    Some((egui::Key::from_name(name)?, egui::Modifiers { ctrl: has("ctrl"), shift: has("shift"), alt: has("alt"), mac_cmd: has("cmd"), command }))
}

/// The raw input a `ui:`, `dbl:`, `rui:`, `type:` or `press:` step plays, None for any other step
/// and for one of these that cannot be read.
fn raw_step(c: &str) -> Option<Raw> {
    let window = |q: &str| q.split_once(',').and_then(|(x, y)| Some(egui::pos2(num(x)? as f32, num(y)? as f32)));
    if let Some(q) = c.strip_prefix("uidrag:") {
        let (a, b) = q.split_once('>')?;
        Some(Raw::Drag(window(a)?, window(b)?))
    } else if let Some((how, q)) = c.split_once(':').filter(|(h, _)| ["ui", "dbl", "rui"].contains(h)) {
        let p = window(q)?;
        Some(if how == "rui" { Raw::RightClick(p) } else { Raw::Click(p, how == "dbl") })
    } else if let Some(t) = c.strip_prefix("type:") {
        Some(Raw::Text(t.to_string()))
    } else {
        c.strip_prefix("press:").and_then(key).map(|(k, m)| Raw::Key(k, m))
    }
}

/// Check the shape of a step before any step runs, so a run with a bad step in it does nothing
/// at all. Steps whose meaning depends on the open project (`doc:N`) are checked when they run.
fn lint(c: &str) -> Result<(), String> {
    let bad = |fix: &str| Err(format!("`{c}` is not a step: {fix}"));
    let Some((how, q)) = c.split_once(':') else {
        return match c {
            "" | "r" | "d" => Ok(()),
            _ if point(c.strip_prefix('@').unwrap_or(c)).is_some() => Ok(()),
            _ if c.contains(',') => bad("give a point in mils, finite and within 1000000, as 1000,2000 (or @1000,2000)"),
            _ => Ok(()),
        };
    };
    match how {
        "ui" | "dbl" | "rui" if q.split_once(',').and_then(|(x, y)| Some((num(x)?, num(y)?))).is_none() => bad("give the window point in logical pixels, as ui:120,40"),
        "uidrag" if raw_step(c).is_none() => bad("give two window points in logical pixels, as uidrag:120,40>300,200"),
        "press" if key(q).is_none() => bad("name a key with optional ctrl, shift, alt or cmd, as press:Enter or press:Ctrl+S"),
        "shift" | "ctrl" if !matches!(q.trim(), "on" | "off") => bad(&format!("use {how}:on or {how}:off")),
        // `hold:<panel>:<target>` is docking's held drag (shell/docking.rs).
        "hold" if !q.contains('>') && q.split_once(':').is_some_and(|(p, t)| !p.is_empty() && !t.is_empty()) => Ok(()),
        "drag" | "hold" if q.split_once('>').and_then(|(a, b)| Some((point(a)?, point(b)?))).is_none() => bad(&format!("give two points in mils, as {how}:1000,2000>1500,2000")),
        "c" if point(q).is_none() => bad("give a point in mils, as @1000,2000 or c:1000,2000"),
        "view" => match q.split(',').map(num).collect::<Option<Vec<_>>>().as_deref() {
            // The view keeps the zoom as an f32, where 1e-50 is 0.
            Some([_, _, z]) if *z as f32 > 0.0 => Ok(()),
            _ => bad("give the centre in mils and a zoom above 0 in pixels per mil, as view:4000,3000,0.3"),
        },
        _ => Ok(()),
    }
}

/// A COPPERCRAFT_FPS run: frames left, and per frame the time since the last frame and the time
/// spent drawing the canvas.
pub struct Fps {
    pub(super) left: u32,
    pub(super) total: u32,
    last: Option<std::time::Instant>,
    pub(super) base: Option<(egui::Pos2, f32)>,
    frames: Vec<f32>,
    pub canvas: Vec<f32>,
    /// `pan`, `zoom`, `move`, `select`, `drag` or `tabs` (COPPERCRAFT_FPS_MODE).
    pub(super) mode: String,
    /// The passes egui had run when the count began.
    pub(super) passes: u64,
    /// The time of each frame's click or drag step.
    op: Vec<f32>,
}

impl Fps {
    pub(super) fn has_frames(&self) -> bool {
        self.left > 0
    }
}

fn stats(v: &mut [f32]) -> String {
    if v.is_empty() {
        return "none".into();
    }
    v.sort_by(f32::total_cmp);
    let at = |q: f64| v[((v.len() as f64 * q).ceil() as usize).clamp(1, v.len()) - 1];
    let (mean, _, max) = super::frame_times::mean_min_max(v.iter().copied()).unwrap_or((0.0, 0.0, 0.0));
    format!("mean {mean:.2} p50 {:.2} p95 {:.2} max {max:.2}", at(0.5), at(0.95))
}

impl Dev {
    pub fn from_env() -> Self {
        let keys = std::env::var("COPPERCRAFT_KEYS").map(|k| k.split(',').map(str::to_string).collect()).unwrap_or_default();
        let clicks = std::env::var("COPPERCRAFT_CLICKS").map(|k| k.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        let fps = std::env::var("COPPERCRAFT_FPS").ok().and_then(|n| n.parse().ok()).map(|n| timing(n, std::env::var("COPPERCRAFT_FPS_MODE").unwrap_or_else(|_| "pan".into())));
        Self { shot: std::env::var("COPPERCRAFT_SHOT").ok(), keys, clicks, cursor: None, shift: false, ctrl: false, frame: 0, fps, raw: None, quiet: 0, clicked: None, start: None, last_ui: None, held: false, warned: false, shooting: false, refused: None, waiting: None }
    }
}

/// A run that times `total` frames of `mode`.
fn timing(total: u32, mode: String) -> Fps {
    Fps { left: total, total, last: None, base: None, frames: vec![], canvas: vec![], mode, passes: 0, op: vec![] }
}

impl Shell {
    /// This frame's share of the scripted keys, panels and clicks, which start on frame 5. True
    /// while some are left; `quiet` is the frame the last one was seen on.
    fn dev_script(&mut self, ctx: &egui::Context) -> bool {
        let mut ran = false;
        if self.dev.frame == 5 {
            ran = !self.dev.keys.is_empty() || !self.dev.clicks.is_empty() || std::env::var_os("COPPERCRAFT_PANELS").is_some();
            for k in std::mem::take(&mut self.dev.keys) {
                if let Some(raw) = k.strip_prefix("key:") {
                    raw_key(ctx, raw);
                } else {
                    self.press_run(&k);
                }
            }
            self.pn_dev();
            self.dev_clicks(ctx);
        } else if self.dev.frame > 5 && self.dev.raw.is_none() && !self.dev.clicks.is_empty() && !self.dev_opening(ctx) {
            self.dev_clicks(ctx);
        }
        if self.dev.refused.is_some() {
            std::process::exit(2);
        }
        let left = self.dev.raw.is_some() || !self.dev.clicks.is_empty();
        if left || ran {
            self.dev.quiet = self.dev.frame;
        }
        left
    }

    fn dev_clicks(&mut self, ctx: &egui::Context) {
        if let Err(why) = self.dev.clicks.iter().try_for_each(|c| lint(c.trim())) {
            return self.dev_refuse(why);
        }
        let mut steps = std::mem::take(&mut self.dev.clicks).into_iter();
        while let Some(c) = steps.next() {
            if slow_frame_ms().is_some() {
                eprintln!("COPPERCRAFT_SHOT: frame {} runs step {c}, {:.3} s into the run", self.dev.frame, self.dev.start.map_or(0.0, |s| s.elapsed().as_secs_f32()));
            }
            // Read for each step: a `view:` before it changes how far a click reaches.
            let zoom = self.docs.get(self.active).map(|d| d.zoom).unwrap_or(0.1);
            let nm = crate::view::NM_PER_MIL;
            let tol = (8.0 / zoom * nm).clamp(1.0, FAR as f32 * nm) as coppercraft_model::geom::Coord;
            if let Err(why) = self.dev_step(c.trim(), &mut steps, tol) {
                return self.dev_refuse(why);
            }
            if self.dev.raw.is_some() {
                return;
            }
            // The steps after one that opens a large document wait until it is on screen.
            if self.dev_opening(ctx) {
                self.dev.clicks = steps.collect();
                return;
            }
        }
    }

    /// A project or board is being opened in the background, and the run shows it, not the notice
    /// (`COPPERCRAFT_SHOT_OPENING=1` takes the picture of the notice).
    fn dev_opening(&self, ctx: &egui::Context) -> bool {
        let busy = self.dev_busy(ctx);
        let task = busy.iter().any(|&b| b != OPENING);
        match std::env::var("COPPERCRAFT_SHOT_OPENING").as_deref() {
            Ok("task") => busy.contains(&OPENING) || (task && !self.dev.clicks.is_empty()),
            Ok(_) => false,
            Err(_) => !busy.is_empty(),
        }
    }

    /// What is still being worked out in the background, by name.
    fn dev_busy(&self, ctx: &egui::Context) -> Vec<&'static str> {
        let all = [
            (self.board_open.busy(ctx), OPENING),
            (self.job_running(), "a background task"),
            // Taken in by the tool as it draws.
            (matches!(self.tool, super::tools::Tool::Tune(_)) && (self.tune.preview_try.borrow().busy() || self.tune.edit_try.borrow().busy()), "a tuning preview"),
            (self.oj.checking(), "the export set check"),
            (self.sheet_marks.busy(), "the sheet marks"),
            (self.blocked.busy(), "the marks of the poured copper"),
            (self.project_options.as_ref().is_some_and(|o| o.busy()), "Project Options"),
        ];
        all.into_iter().filter_map(|(on, name)| on.then_some(name)).collect()
    }

    /// Whether a timing run waits for background work. After `BUSY_LIMIT` in one go it gives up
    /// and says what is still busy, so a run always ends.
    fn fps_waits(&mut self, ctx: &egui::Context) -> bool {
        if !self.dev_opening(ctx) {
            self.dev.waiting = None;
            return false;
        }
        if self.dev.waiting.get_or_insert_with(std::time::Instant::now).elapsed() >= BUSY_LIMIT {
            let busy = self.dev_busy(ctx).join(", ");
            self.dev_refuse(format!("gave up after {} s: still busy with {busy}", BUSY_LIMIT.as_secs()));
            if let Some(f) = self.dev.fps.as_mut() {
                f.left = 0;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        true
    }

    fn dev_refuse(&mut self, why: String) {
        eprintln!("COPPERCRAFT_CLICKS: {why}");
        self.messages.push(why.clone());
        (self.dev.refused, self.dev.clicks, self.dev.raw) = (Some(why), vec![], None);
    }

    /// The steps that are one fixed word. False when `c` is not one of them.
    fn dev_word(&mut self, c: &str) -> bool {
        match c {
            "wizard:create" => self.wizard_create(),
            "find:go" => self.find_go(),
            "replace:go" => self.replace_go(),
            "eco:validate" => self.eco_validate(),
            "eco:execute" => self.eco_execute(),
            "eco:close" => self.eco.open = false,
            "job:demo" => self.job_demo(true),
            "job:busy" => self.job_demo(false),
            _ => return false,
        }
        true
    }

    /// One `COPPERCRAFT_CLICKS` step. A step it cannot read is refused with the fix, so a typo
    /// never passes silently as a step that did nothing.
    fn dev_step(&mut self, c: &str, steps: &mut std::vec::IntoIter<String>, tol: coppercraft_model::geom::Coord) -> Result<(), String> {
        let bad = |fix: &str| -> Result<(), String> { Err(format!("`{c}` is not a step: {fix}")) };
        let c = c.to_string();
        if c.is_empty() {
            return Ok(());
        }
        let at = self.dev.cursor.unwrap_or_default();
        if let Some(raw) = raw_step(&c) {
            // Played over the next frames by dev_raw_input; the rest wait for it.
            self.dev.raw = Some((raw, 0));
            self.dev.clicks = steps.collect();
            return Ok(());
        }
        if let Some((key, v)) = c.split_once(':').filter(|(k, _)| *k == "shift" || *k == "ctrl") {
            let on = v.trim() == "on";
            if key == "shift" { (self.dev.shift, self.opts.shift) = (on, on) } else { self.dev.ctrl = on }
        } else if let Some(k) = c.strip_prefix("k:") {
            self.press_run(k);
        } else if self.dev_word(&c) || self.dock_dev(&c) || self.bpaste_dev(&c) || self.page_dev(&c) || self.stitch_dev(&c) || self.pad_array_dev(&c) || self.dim_dev(&c) || self.align_dev(&c) || self.panelize_dev(&c) {
        } else if let Some((how, rest)) = c.split_once(':').filter(|(h, _)| *h == "drag" || *h == "hold") {
            let Some((a, b)) = rest.split_once('>').and_then(|(a, b)| Some((point(a)?, point(b)?))) else { return bad(&format!("give two points in mils, as {how}:1000,2000>1500,2000")) };
            self.drag_begin(a, tol);
            self.dev.cursor = Some(b);
            if how == "drag" {
                self.drag_end(b);
            } else {
                self.drag_preview(b);
            }
        } else if c == "r" || c == "d" {
            self.any_click(at, if c == "r" { Click::Right } else { Click::Double }, tol);
        } else if let Some(t) = c.strip_prefix("find:") {
            self.findbox.open = true;
            self.findbox.text = t.to_string();
        } else if let Some(t) = c.strip_prefix("replace:") {
            self.open_find(true);
            self.findbox.with = t.to_string();
        } else if let Some(path) = c.strip_prefix("save:") {
            self.engine_start("project.save", serde_json::json!({"path": path.trim(), "overwrite": true}));
        } else if let Some(path) = c.strip_prefix("open:") {
            self.open_or_ask(path.trim().into());
        } else if let Some(id) = c.strip_prefix("edit:") {
            self.lib_open_part(id.trim(), super::DocKind::Schematic);
        } else if let Some(id) = c.strip_prefix("part:") {
            self.pn_place(id.trim().to_string());
        } else if let Some(n) = c.strip_prefix("doc:") {
            match n.trim().parse::<usize>().ok().filter(|n| *n < self.docs.len()) {
                Some(n) => self.active = n,
                None => return bad(&format!("there are {} documents, doc:0 to doc:{}", self.docs.len(), self.docs.len().saturating_sub(1))),
            }
        } else if let Some(n) = c.strip_prefix("net:") {
            self.pick_net(n.trim());
        } else if let Some(v) = c.strip_prefix("value:") {
            if let [coppercraft_engine::Sel::Sheet { sheet, id }] = self.session.selection.as_slice() {
                let (sheet, id) = (*sheet, *id);
                self.engine("sch.set_param", serde_json::json!({"sheet": sheet, "id": id, "name": "Value", "value": v.trim()}));
            }
        } else if let Some(spec) = c.strip_prefix("outjob:") {
            self.dev_outjob(spec);
        } else if let Some(id) = c.strip_prefix("cmd:") {
            self.dispatch(id.trim());
        } else if let Some(b) = c.strip_prefix("remote:") {
            match b.trim() {
                "push" => self.dispatch("project.version_control.push"),
                "pull" => self.dispatch("project.version_control.pull"),
                side @ ("ours" | "theirs") => self.engine_start("vcs.pull", serde_json::json!({"prefer": side})),
                _ => return bad("give remote:push, remote:pull, remote:ours or remote:theirs"),
            }
        } else if let Some(n) = c.strip_prefix("release:") {
            self.engine_start("vcs.release", serde_json::json!({"name": n.trim()}));
        } else if let Some(v) = c.strip_prefix("view:") {
            let n: Vec<f32> = v.split(',').filter_map(num).map(|x| x as f32).collect();
            match (n.as_slice(), self.docs.get_mut(self.active)) {
                ([x, y, z], Some(doc)) => (doc.centre, doc.zoom, doc.fit) = (egui::pos2(*x, *y), *z, None),
                _ => return bad("give the centre in mils and the zoom in pixels per mil, as view:4000,3000,0.3"),
            }
        } else if let Some(q) = c.strip_prefix("c:").or_else(|| c.strip_prefix('@')) {
            let Some(q) = point(q) else { return bad("give a point in mils, as @1000,2000 or c:1000,2000") };
            self.dev.cursor = Some(q);
            if c.starts_with("c:") {
                self.any_click(q, Click::Ctrl, tol);
            }
        } else if let Some(q) = point(&c) {
            self.dev.cursor = Some(q);
            self.any_click(q, Click::Left, tol);
        } else {
            return bad("see the list of steps at the top of apps/coppercraft/src/shell/dev.rs");
        }
        Ok(())
    }

    /// Frame `k` of a `tabs` run: every 10th frame switch to the next schematic tab, and note the
    /// time of the frame after each switch.
    fn fps_tabs(&mut self, k: u32) {
        if k % 10 == 1
            && let Some(f) = self.dev.fps.as_mut()
            && let Some(&last) = f.frames.last()
        {
            f.op.push(last);
        }
        let n = self.docs.len();
        if k.is_multiple_of(10)
            && let Some(i) = (1..=n).map(|d| (self.active + d) % n).find(|&i| self.docs[i].kind == super::DocKind::Schematic)
        {
            self.active = i;
        }
    }

    /// One frame of a COPPERCRAFT_FPS run: the scripted steps, then pan in a
    /// circle while zooming in and out about the view they left, or click or drag in it
    /// (COPPERCRAFT_FPS_MODE).
    fn fps_frame(&mut self, ctx: &egui::Context) {
        let waiting = self.v3_benchmark_waiting();
        let Some(f) = self.dev.fps.as_mut().filter(|f| f.left > 0) else { return };
        // The run's window sits off screen: keep eframe painting it, as a shot run does.
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
        if waiting {
            f.last = None;
            return;
        }
        // The steps need the document that is still opening. Asked every frame, so that the limit
        // also covers the waits between steps.
        let busy = self.fps_waits(ctx);
        if busy && (self.dev.frame == 4 || self.dev.refused.is_some()) {
            return;
        }
        self.dev.frame += 1;
        if self.dev.frame == 2 {
            if std::env::var_os("COPPERCRAFT_HOME").is_none() {
                self.home.active = false;
            }
            if std::env::var_os("COPPERCRAFT_DOC").is_none()
                && let Some(i) = self.docs.iter().position(|d| d.kind == super::DocKind::Pcb)
            {
                self.active = i;
            }
            return;
        }
        // The steps and panels (COPPERCRAFT_PANELS) set up what is timed, so they come first.
        if self.dev_script(ctx) {
            return;
        }
        // A 3D timing run counts its frames once the models are in.
        if self.dev.frame < self.dev.quiet + 5 || super::view3d::loading() || busy {
            return;
        }
        let Some(f) = self.dev.fps.as_mut() else { return };
        let now = std::time::Instant::now();
        if let Some(last) = f.last.replace(now) {
            f.frames.push((now - last).as_secs_f32() * 1000.0);
        }
        let Some(doc) = self.docs.get(self.active) else {
            eprintln!("fps: no document is available for timing");
            f.left = 0;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        let (c, z) = *f.base.get_or_insert((doc.centre, doc.zoom));
        let k = f.total - f.left;
        let mode = f.mode.clone();
        f.left -= 1;
        if k == 0 {
            super::stages::start();
            f.passes = ctx.cumulative_pass_nr();
        }
        let tol = (8.0 / z * crate::view::NM_PER_MIL) as coppercraft_model::geom::Coord;
        let at = |q: egui::Pos2| Point { x: mil(q.x as f64), y: mil(q.y as f64) };
        let timed = |this: &mut Self, step: &dyn Fn(&mut Self)| {
            let t = std::time::Instant::now();
            step(this);
            if let Some(f) = this.dev.fps.as_mut() {
                f.op.push(t.elapsed().as_secs_f32() * 1000.0);
            }
        };
        match mode.as_str() {
            // Every 10th frame, switch to the next schematic tab; `op` times the frame after each switch.
            "tabs" => self.fps_tabs(k),
            // Click a 10 by 10 spread of points over the middle of the view, one a frame.
            "select" => {
                let q = c + egui::vec2((k % 10) as f32 - 4.5, (k / 10 % 10) as f32 - 4.5) * 50.0 / z;
                timed(self, &|s| s.any_click(at(q), Click::Left, tol));
            }
            // Press on the object, then move it a further 50 mil each frame, back and forth.
            "drag" => {
                let from = super::fps_modes::fps_at().unwrap_or(c);
                if k == 0 {
                    self.drag_begin(at(from), tol);
                    if self.drag.is_none() {
                        eprintln!("fps drag: nothing to drag at {:.0},{:.0} mil", from.x, from.y);
                    }
                }
                let step = (k % 40) as f32;
                let to = from + egui::vec2(50.0 * if step < 20.0 { step } else { 40.0 - step }, 0.0);
                timed(self, &|s| s.drag_preview(at(to)));
            }
            // The wheel turns in `fps_raw`, as real input.
            "zoom" => {}
            "move" => self.dev.cursor = Some(at(super::fps_modes::path(k, c, z))),
            _ => {
                let Some(doc) = self.docs.get_mut(self.active) else { return };
                // Pan a circle of 300 px about the fitted view while zooming between 1x and 8x of it.
                let t = k as f32 / 60.0;
                doc.zoom = z * 8f32.powf(0.5 - 0.5 * (t * 0.8).cos());
                doc.centre = c + egui::vec2(t.cos(), t.sin()) * 300.0 / doc.zoom;
            }
        }
        if self.dev.fps.as_ref().is_some_and(|f| f.left == 0) {
            // Leave nothing behind: a drag is never dropped.
            (self.drag, self.drag_view) = (None, None);
            let why = if self.home.active {
                " (the Home page was showing)"
            } else if self.pn_none_open() {
                " (no document was open)"
            } else {
                ""
            };
            let kind = self.docs.get(self.active).map(|d| format!("{:?}", d.kind)).unwrap_or_default();
            let Some(f) = self.dev.fps.as_mut() else { return };
            let canvas = stats(&mut f.canvas);
            eprintln!("fps stages ms {}", super::stages::take(f.frames.len()));
            eprintln!(
                "fps {} {kind} frames {} frame ms {} canvas ms {canvas}{} op ms {} passes {:.2}",
                f.mode,
                f.frames.len(),
                stats(&mut f.frames),
                if canvas == "none" { why } else { "" },
                stats(&mut f.op),
                (ctx.cumulative_pass_nr() - f.passes) as f32 / f.total.max(2).saturating_sub(1) as f32
            );
            // A timing run with COPPERCRAFT_SHOT ends with a picture of what it timed.
            match self.dev.shot.take() {
                Some(path) => {
                    self.dev.shooting = true;
                    shoot(ctx, path);
                    ctx.request_repaint();
                }
                None => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }

    pub(super) fn dev_frame(&mut self, ctx: &egui::Context) {
        if self.dev.fps.is_some() {
            return self.fps_frame(ctx);
        }
        if self.dev.shot.is_none() && !self.dev.shooting {
            return;
        }
        self.dev.frame += 1;
        ctx.request_repaint();
        // The headless window sits off screen, and macOS may report it occluded part way through
        // a run; eframe then runs only App::logic and the count below would never advance.
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        let now = std::time::Instant::now();
        // A gap this long is a frozen ui (a slow command in the frame) or a hidden window: name it.
        if let Some(gap) = self.dev.last_ui.map(|t| now - t).filter(|g| g.as_secs_f32() > slow_frame()) {
            let at = self.dev.start.map_or(0.0, |s| s.elapsed().as_secs_f32());
            eprintln!("COPPERCRAFT_SHOT: frame {} came {:.3} s after the one before, {at:.3} s into the run", self.dev.frame, gap.as_secs_f32());
        }
        self.dev.last_ui = Some(now);
        let start = *self.dev.start.get_or_insert_with(|| {
            let deadline = shot_deadline();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs_f32(deadline + 30.0));
                eprintln!("COPPERCRAFT_SHOT: no screenshot {:.0} s after the deadline; exiting", 30.0);
                std::process::exit(3);
            });
            now
        });
        self.dev_script(ctx);
        let late = start.elapsed().as_secs_f32() > shot_deadline();
        if late && self.dev.shot.is_some() && self.dev.frame < 10.max(self.dev.quiet + 5) {
            eprintln!(
                "COPPERCRAFT_SHOT: deadline of {:.0} s passed at frame {}; shooting anyway. Still pending: raw step {:?}, {} clicks {:?}, scripted dock drag {}, last step at frame {}",
                shot_deadline(), self.dev.frame, self.dev.raw.as_ref().map(|r| r.1), self.dev.clicks.len(), self.dev.clicks.first(), self.dev.held, self.dev.quiet
            );
        }
        // A shot waits for the 3D scene and models and the pictures on Home, which arrive in the background.
        if (late || (self.dev.frame >= 10.max(self.dev.quiet + 5) && !super::view3d::loading() && !super::view3d::building() && !self.home.loading() && !self.dev_opening(ctx)))
            && let Some(path) = self.dev.shot.take()
        {
            self.dev.shooting = true;
            shoot(ctx, path);
        }
    }
}

/// Save the next painted frame to `path`, then close the app.
fn shoot(ctx: &egui::Context, path: String) {
    let ctx2 = ctx.clone();
    let save = move |img: std::sync::Arc<egui::ColorImage>| {
        let [w, h] = img.size;
        let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
        image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8).expect("write screenshot");
        ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
    };
    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(save)));
}

impl Shell {
    /// Runs from App::logic, which eframe calls instead of the ui while the window is hidden or
    /// occluded: a shot run asks for the ui to run anyway, and says once if it has stalled.
    pub fn dev_logic(&mut self, ctx: &egui::Context) {
        if self.dev.fps.as_ref().is_some_and(|fps| fps.left > 0) {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        if self.dev.shot.is_none() && !self.dev.shooting {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
        if !self.dev.warned && self.dev.last_ui.is_some_and(|t| t.elapsed().as_secs_f32() > 2.0) {
            self.dev.warned = true;
            eprintln!("COPPERCRAFT_SHOT: eframe is running only App::logic 2 s after frame {} (window hidden or occluded); asked it to paint while hidden", self.dev.frame);
        }
    }
}

/// Queue a raw key press such as "Ctrl+Shift+W" for this frame's key handling. Ctrl is the physical
/// Ctrl key (not Cmd), so this checks the path a PC keyboard takes on a Mac. (Dev hook.)
fn raw_key(ctx: &egui::Context, stroke: &str) {
    let (mods, name) = stroke.rsplit_once('+').unwrap_or(("", stroke));
    let Some(key) = egui::Key::from_name(name) else { return eprintln!("COPPERCRAFT_KEYS: no key {name}") };
    let has = |m: &str| mods.split('+').any(|x| x.eq_ignore_ascii_case(m));
    let modifiers = egui::Modifiers { ctrl: has("ctrl"), shift: has("shift"), alt: has("alt"), mac_cmd: false, command: !cfg!(target_os = "macos") && has("ctrl") };
    ctx.input_mut(|i| i.events.push(egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }));
}

impl Shell {
    /// Play a `ui:`, `type:` or `press:` step as raw input: move, press and release over three
    /// frames for a click, one frame for text or a key, then a frame for the UI to answer.
    pub(super) fn dev_raw_input(&mut self, raw: &mut egui::RawInput) {
        self.fps_raw(raw);
        let Some((step, n)) = self.dev.raw.as_mut() else { return };
        let click = matches!(step, Raw::Click(..) | Raw::RightClick(..) | Raw::Drag(..));
        if click && *n == 0 && self.dev.clicked.is_some_and(|t| t.elapsed().as_secs_f32() < 0.5) {
            return;
        }
        if click && *n == if matches!(step, Raw::Drag(..)) { 4 } else { 2 } {
            self.dev.clicked = Some(std::time::Instant::now());
        }
        // A headless shot window never has focus, and the panel host ignores input without it
        // (the docking script does the same), so clicks and typing in panel cards would be lost.
        raw.focused = true;
        let ev = &mut raw.events;
        match (&*step, *n) {
            (Raw::Click(p, _) | Raw::RightClick(p), 0) => ev.push(egui::Event::PointerMoved(*p)),
            (Raw::RightClick(p), 1 | 2) => ev.push(egui::Event::PointerButton { pos: *p, button: egui::PointerButton::Secondary, pressed: *n == 1, modifiers: egui::Modifiers::NONE }),
            (Raw::Click(p, double), 1 | 2) => {
                // A double-click sends its second click in the same frame as the first release:
                // headless frames are slower than egui's double-click window.
                let presses: &[bool] = if *n == 1 { &[true] } else if *double { &[false, true, false] } else { &[false] };
                for &pressed in presses {
                    ev.push(egui::Event::PointerButton { pos: *p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                }
            }
            // Press, halfway, there, release: egui then sees a drag.
            (Raw::Drag(a, _), 0) => ev.push(egui::Event::PointerMoved(*a)),
            (Raw::Drag(a, b), 2 | 3) => ev.push(egui::Event::PointerMoved(if *n == 2 { a.lerp(*b, 0.5) } else { *b })),
            (Raw::Drag(a, b), 1 | 4) => ev.push(egui::Event::PointerButton { pos: if *n == 1 { *a } else { *b }, button: egui::PointerButton::Primary, pressed: *n == 1, modifiers: egui::Modifiers::NONE }),
            (Raw::Text(t), 0) => ev.push(egui::Event::Text(t.clone())),
            (Raw::Key(key, modifiers), 0) => {
                for pressed in [true, false] {
                    ev.push(egui::Event::Key { key: *key, physical_key: Some(*key), pressed, repeat: false, modifiers: *modifiers });
                }
            }
            _ => {}
        }
        let last = match step {
            Raw::Drag(..) => 5,
            _ if click => 3,
            _ => 1,
        };
        *n += 1;
        if *n > last {
            self.dev.raw = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DocKind, Shell, tools::Tool};
    use coppercraft_model::pcb;

    fn run(s: &mut Shell, clicks: &str) {
        s.dev.clicks = clicks.split(';').map(str::to_string).collect();
        s.dev_clicks(&egui::Context::default());
    }

    fn tracks(s: &Shell) -> usize {
        s.session.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count()
    }

    #[test]
    fn right_click_ends_the_track_then_leaves_the_tool() {
        // No window: the shell is driven through the same click hook as COPPERCRAFT_CLICKS.
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        run(&mut s, "cmd:pcb.route.interactive;100,100;600,100");
        assert!(matches!(&s.tool, Tool::Route { points, .. } if !points.is_empty()));
        // The first right click keeps the track and waits for the next start, as Esc does.
        run(&mut s, "r");
        assert!(matches!(&s.tool, Tool::Route { points, .. } if points.is_empty()));
        assert!(s.live.is_none() && tracks(&s) >= 1);
        // The second leaves the tool.
        run(&mut s, "r");
        assert!(s.tool == Tool::Select);
        // Esc twice does the same.
        let before = tracks(&s);
        run(&mut s, "cmd:pcb.route.interactive;100,300;600,300;k:Esc");
        assert!(matches!(&s.tool, Tool::Route { points, .. } if points.is_empty()) && tracks(&s) > before);
        run(&mut s, "k:Esc");
        assert!(s.tool == Tool::Select);
        // A right click halfway through a board shape rectangle drops the corner, then leaves.
        run(&mut s, "cmd:pcb.design.board_shape.define_from_rectangle;100,100;r");
        assert!(matches!(&s.tool, Tool::Shape { points, rect: true } if points.is_empty()));
        run(&mut s, "r");
        assert!(s.tool == Tool::Select);
    }

    #[test]
    fn a_click_after_a_view_step_reaches_as_far_as_that_zoom_shows() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.place.pad", serde_json::json!({"board": 0, "name": "1", "at": ["2000mil", "2000mil"], "size": ["0.5mm", "0.5mm"], "shape": "round", "net": "A"})).unwrap();
        s.docs[s.active].zoom = 0.05;
        // 40 mil from the pad is 120 pixels at 3 pixels per mil: the track starts where clicked.
        run(&mut s, "view:2000,2000,3;cmd:pcb.route.interactive;2040,2000");
        let pad = coppercraft_model::geom::pt(50_800_000, 50_800_000);
        assert!(matches!(&s.tool, Tool::Route { points, .. } if points.first().is_some_and(|p| *p != pad)), "the start jumped to the pad");
    }

    #[test]
    fn a_click_after_a_tiny_view_zoom_still_reaches_the_pad() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.place.pad", serde_json::json!({"board": 0, "name": "1", "at": ["2000mil", "2000mil"], "size": ["0.5mm", "0.5mm"], "shape": "round", "net": "A"})).expect("place the pad");
        run(&mut s, "view:2000,2000,1e-30;2040,2000");
        assert!(s.dev.refused.is_none(), "{:?}", s.dev.refused);
        assert!(!s.session.selection.is_empty(), "the click picked nothing");
    }

    #[test]
    fn a_step_it_cannot_read_is_refused_with_the_fix_and_the_rest_are_dropped() {
        let mut s = Shell::new(&egui::Context::default(), None);
        run(&mut s, "ctrl:on;shift:on;@10,20;view:0,0,0.5");
        assert!(s.dev.ctrl && s.dev.shift && s.dev.refused.is_none(), "{:?}", s.dev.refused);
        assert_eq!([super::lint("hold:properties:left"), super::lint("hold:1,2>3,4"), super::lint("view:0,0,1e-30")], [Ok(()), Ok(()), Ok(())], "docking's held drag and a tiny zoom are steps");
        run(&mut s, "ctrl:off;;shift:off");
        assert!(!s.dev.ctrl && !s.dev.shift && s.dev.refused.is_none(), "an empty step is skipped");
        for (step, fix) in [("ctrl:1", "use ctrl:on or ctrl:off"), ("doc:9", "doc:0 to"), ("drag:1,2>3", "two points"), ("@1,x", "a point"), ("view:1,2", "zoom"), ("view:1,2,0", "zoom above 0"), ("view:1,2,1e-50", "zoom above 0"), ("hold:1,2", "two points"), ("view:NaN,2,1", "zoom"), ("@inf,2", "a point"), ("1e300,5", "finite"), ("ui:NaN,4", "logical pixels"), ("uidrag:1,2", "two window points"), ("press:Enetr", "name a key"), ("press:Hyper+S", "name a key"), ("clikc:1,2", "list of steps")] {
            s.dev.refused = None;
            run(&mut s, &format!("{step};ctrl:on"));
            let why = s.dev.refused.clone().unwrap_or_default();
            assert!(why.contains(&format!("`{step}` is not a step")) && why.contains(fix), "{step}: {why}");
            assert!(!s.dev.ctrl && s.dev.clicks.is_empty(), "{step}: the steps after it do not run");
            // A step whose shape is wrong stops the steps before it too.
            if step == "doc:9" || step == "clikc:1,2" {
                continue;
            }
            s.dev.refused = None;
            run(&mut s, &format!("ctrl:on;{step}"));
            assert!(!s.dev.ctrl && s.dev.refused.is_some(), "{step}: nothing runs before a bad step");
        }
    }

    #[test]
    fn a_small_run_reports_its_highest_frame_as_p95() {
        assert_eq!(super::stats(&mut [1.0, 100.0]), "mean 50.50 p50 1.00 p95 100.00 max 100.00");
        assert_eq!(super::stats(&mut [1.0, 2.0, 3.0]), "mean 2.00 p50 2.00 p95 3.00 max 3.00");
    }

    #[test]
    fn a_timing_run_gives_up_on_work_that_never_ends_and_names_it() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.dev.fps = Some(super::timing(3, "pan".into()));
        s.job_demo(false);
        s.fps_frame(&ctx);
        assert!(s.dev.refused.is_none(), "it waits first");
        s.dev.waiting = std::time::Instant::now().checked_sub(super::BUSY_LIMIT);
        s.fps_frame(&ctx);
        let why = s.dev.refused.clone().unwrap_or_default();
        assert!(why.contains("still busy with a background task"), "{why}");
        assert_eq!(s.dev.fps.as_ref().unwrap().left, 0, "the run is over");
    }

    #[test]
    fn a_timing_run_plays_its_steps_before_it_times_a_frame() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.dev.fps = Some(super::timing(3, "pan".into()));
        s.dev.clicks = ["ctrl:on", "cmd:pcb.view.single_layer_mode"].map(String::from).into();
        for _ in 0..100 {
            s.fps_frame(&ctx);
            if s.dev.fps.as_ref().unwrap().left < 3 {
                assert!(s.pn.show.single && s.dev.ctrl && s.dev.clicks.is_empty(), "the first timed frame came before the steps");
                return;
            }
        }
        panic!("no frame was timed");
    }
}
