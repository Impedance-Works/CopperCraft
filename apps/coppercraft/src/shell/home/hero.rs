//! What Home opens with, one window high and dark in both themes. Somebody new sees the CopperCraft
//! board, the ways to begin and the examples; once there are projects it shows the board of the
//! picked one, the last one opened at first, with the others in a strip that a routed pair of
//! tracks (trace.rs) connects it to. The rest of Home is below it. Nothing moves in automated runs
//! and for people who asked their system for less motion.

use super::launch::{Brand, Launch, during, risen};
use super::stage::{Of, Stages};
use super::wall::{Project, project_menu};
use super::*;
use crate::shell::DocKind;
use egui::emath::easing::cubic_out;
use egui::{Painter, Response, UiBuilder};
use std::time::Duration;

pub(super) const ACCENT: Color32 = Color32::from_rgb(0xF0, 0x91, 0x4A);
const INK: Color32 = Color32::from_rgb(0x14, 0x11, 0x0F);
pub(super) const TEXT: Color32 = Color32::from_rgb(0xF4, 0xF6, 0xF9);
const QUIET: Color32 = Color32::from_rgb(0xD5, 0xDC, 0xE7);
const DIM: Color32 = Color32::from_rgb(0xAE, 0xB9, 0xC8);
const GLASS: Color32 = Color32::from_rgba_premultiplied(10, 13, 18, 153);
const DARK: Color32 = Color32::from_rgb(9, 12, 18);
/// Seconds one picture takes to become the next.
const FADE: f32 = 0.55;
/// Without anybody at the window for this long, the light on the board stops.
const IDLE: f64 = 60.0;

/// What is behind the page.
#[derive(Clone, PartialEq)]
enum Scene {
    Big(Of),
    /// The small picture of a project that has no big one.
    Quick(PathBuf),
    Empty,
}

pub(super) struct Hero {
    pub launch: Launch,
    /// The clock is stopped here.
    stopped: Option<f64>,
    brand: Option<Brand>,
    film: Option<film::Film>,
    /// The project picked in the strip, and when.
    picked: Option<PathBuf>,
    since: f64,
    /// What is shown and since when; before it, what it fades over.
    scenes: Vec<(Scene, f64)>,
    stages: Stages,
    /// When the light last left the chip, and when somebody last did something.
    pulse: f64,
    touched: f64,
    /// The document to show once this project is open.
    want: Option<(PathBuf, DocKind)>,
}

impl Hero {
    pub fn new() -> Self {
        let stopped = launch::stopped();
        let launch = if stopped.is_some() { Launch::Since(0.0) } else { Launch::Over };
        Self { launch, stopped, brand: None, film: None, picked: None, since: 0.0, scenes: vec![], stages: Stages::default(), pulse: 0.0, touched: 0.0, want: None }
    }

    /// A picture it shows is still being read.
    pub fn loading(&self) -> bool {
        self.stages.reading() || (self.stopped.is_some() && self.film.as_ref().is_some_and(film::Film::behind))
    }

    fn moves(&self) -> bool {
        self.stopped.is_some() || crate::shell::view3d::moves()
    }

    /// Seconds since `then`; long ago when nothing moves.
    fn age(&self, now: f64, then: f64) -> f32 {
        if self.moves() { (now - then) as f32 } else { f32::INFINITY }
    }

    fn launched(&self, now: f64) -> f32 {
        self.launch.age(now)
    }

    /// Fade to `scene`; to the new board the film leads.
    fn show(&mut self, scene: Scene, now: f64) {
        if self.scenes.last().is_some_and(|(s, _)| *s == scene) {
            return;
        }
        // Once the picture is there, and after the logo.
        self.pulse = now + f64::from(FADE);
        match (&scene, &self.launch) {
            (Scene::Big(Of::New), Launch::Since(then)) => {
                let film = self.film.get_or_insert_with(film::Film::new);
                self.pulse = then + f64::from(launch::SHOWS + film.seconds() + 0.5);
            }
            (_, Launch::Since(then)) => self.pulse = self.pulse.max(then + f64::from(launch::DOCK[1])),
            _ => {}
        }
        // Nobody saw the last one while the logo was on its own.
        if self.launched(now) < launch::SHOWS || self.stopped.is_some() {
            self.scenes.clear();
        }
        self.scenes.push((scene, now));
        if self.scenes.len() > 2 {
            self.scenes.remove(0);
        }
    }

    /// The next picture of the light, if there is one: it starts again while somebody is there.
    fn pulse(&mut self, ctx: &egui::Context, now: f64) -> Option<f32> {
        if !self.moves() {
            return None;
        }
        let there = ctx.input(|i| i.focused) && now - self.touched < IDLE;
        if there && now - self.pulse > f64::from(stage::PULSE) {
            self.pulse = now;
        }
        let at = (now - self.pulse) as f32 / stage::PULSE;
        if at < stage::LIT {
            ctx.request_repaint_after(Duration::from_millis(if at < 0.0 { 100 } else { 33 }));
            return (at >= 0.0).then_some(at);
        }
        if there {
            ctx.request_repaint_after(Duration::from_secs_f32(((1.0 - at) * stage::PULSE).max(0.03)));
        }
        None
    }
}

/// The sizes of the page in a window.
struct Page {
    area: Rect,
    /// 1 in a window of 1600 by 1000.
    scale: f32,
    margin: f32,
    /// The strip: its left edge, its top, how high its pictures are and how many fit.
    side: f32,
    strip: f32,
    high: f32,
    cols: usize,
}

impl Page {
    fn new(area: Rect) -> Self {
        let scale = (area.width() / 1600.0).min(area.height() / 1000.0).clamp(0.62, 1.3);
        let (margin, side) = if area.width() < 1000.0 { (24.0, 24.0) } else { (56.0, 44.0) };
        let high = (128.0 * scale).round();
        let cols = (((area.width() - 2.0 * side + 14.0) / 200.0) as usize).clamp(2, 6);
        Self { area, scale, margin, side, strip: area.bottom() - high - 86.0, high, cols }
    }

    /// The place of the strip's item `i`.
    fn item(&self, i: usize) -> Rect {
        let wide = (self.area.width() - 2.0 * self.side - 14.0 * (self.cols - 1) as f32) / self.cols as f32;
        Rect::from_min_size(pos2(self.area.left() + self.side + i as f32 * (wide + 14.0), self.strip), vec2(wide, self.high + 48.0))
    }

    fn left(&self) -> f32 {
        self.area.left() + self.margin
    }
}

impl Shell {
    /// The app is on screen for the first time, or as good as.
    pub(crate) fn home_launch(&mut self) {
        if self.home.active && self.home.hero.moves() {
            self.home.hero.launch = Launch::Wanted;
        }
    }

    /// The first window of Home.
    pub(super) fn home_hero(&mut self, ui: &mut Ui) -> Option<Act> {
        let size = vec2(ui.available_width(), ui.clip_rect().height().clamp(620.0, 1600.0));
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let page = Page::new(area);
        let ctx = ui.ctx().clone();
        let now = self.home.hero.stopped.unwrap_or(ctx.input(|i| i.time));
        let new = self.home.recent.is_empty();
        let (projects, picked) = self.home_pick(&ctx, area);
        self.home_clock(&ctx, now);
        self.home_scene(&ctx, now, new, projects.get(picked));

        let mut page_ui = ui.new_child(UiBuilder::new().id_salt("hero").max_rect(area));
        let ui = &mut page_ui;
        ui.set_clip_rect(area.intersect(ui.clip_rect()));
        self.home_scenery(ui, area, now);
        let age = self.home.hero.launched(now);
        let act = if new { self.home_new(ui, &page, age) } else { self.home_picked(ui, &page, &projects, picked, now) };
        let words = if new { "More examples and help" } else { "All projects, examples and help" };
        below(ui, area, words, risen(age, 0.5));
        let brand = self.home.hero.brand.get_or_insert_with(|| Brand::load(&ctx));
        brand.paint(ui.painter(), area, area.min + vec2(page.margin, if page.margin < 50.0 { 20.0 } else { 54.0 * page.scale.min(1.0) }), age);
        self.home.hero.launch.dim(ui.painter(), area, now);
        // Behind a window it waits, and has nothing to draw.
        if age < 3.2 && !matches!(self.home.hero.launch, Launch::Wanted) {
            ctx.request_repaint();
        }
        act
    }

    /// The projects in the order of the strip, and the picked one of them.
    fn home_pick(&mut self, ctx: &egui::Context, area: Rect) -> (Vec<Project>, usize) {
        let mut projects = self.home_projects();
        projects.sort_by_key(|p| self.home.pictures.card(&p.path).is_some_and(|c| c.missing.is_some()));
        let at = projects.iter().position(|p| Some(&p.path) == self.home.hero.picked.as_ref()).unwrap_or(0);
        let paths = self.home.recent.clone();
        self.home.pictures.frame(ctx, &paths, projects.get(at).map(|p| p.path.as_path()), stage::pixels(area, ctx.pixels_per_point()));
        self.home.forget_temporary();
        (projects, at)
    }

    /// Start the launch once no window is over Home, and end it at a click or key.
    fn home_clock(&mut self, ctx: &egui::Context, now: f64) {
        let (set_up, reading) = (self.set_up.open.is_some(), self.whats_new.open.is_some());
        let hero = &mut self.home.hero;
        if ctx.input(|i| !i.events.is_empty()) {
            hero.touched = now;
        }
        // A key held since it closed a window, or since the start, is not one pressed now.
        let pressed = |e: &egui::Event| matches!(e, egui::Event::Key { pressed: true, repeat: false, .. });
        if hero.stopped.is_none() {
            if let Some(next) = hero.launch.next(now, set_up, reading) {
                if matches!(next, Launch::Since(_)) {
                    // What was drawn before had a window or the splash over it: the film is still to come.
                    (hero.touched, hero.film) = (now, None);
                    hero.scenes.clear();
                }
                hero.launch = next;
            } else if matches!(hero.launch, Launch::Since(_) | Launch::Dims(_)) && ctx.input(|i| i.pointer.any_pressed() || i.events.iter().any(pressed)) {
                (hero.launch, hero.film) = (Launch::Over, None);
                hero.pulse = hero.pulse.min(now + 0.3);
            }
        }
        if hero.touched == 0.0 {
            hero.touched = now;
        }
    }

    /// Choose what is behind the page. The old picture stays until the next one is here.
    fn home_scene(&mut self, ctx: &egui::Context, now: f64, new: bool, picked: Option<&Project>) {
        let home = &mut self.home;
        let card = picked.and_then(|p| home.pictures.card(&p.path)).filter(|c| c.missing.is_none());
        let of = if new { Some(Of::New) } else { picked.zip(card.and_then(|c| c.big)).map(|(p, big)| Of::Project(p.path.clone(), big)) };
        if let Some(of) = &of {
            home.hero.stages.want(ctx, of, home.pictures.dir());
            if home.hero.stages.get(of).is_none() && home.hero.stages.reading() {
                return;
            }
        }
        let big = of.filter(|of| home.hero.stages.get(of).is_some()).map(Scene::Big);
        let quick = || picked.filter(|_| card.is_some_and(|c| c.texture.is_some())).map(|p| Scene::Quick(p.path.clone()));
        home.hero.show(big.or_else(quick).unwrap_or(Scene::Empty), now);
    }

    /// Paint what is behind the page, and darken it where the words are.
    fn home_scenery(&mut self, ui: &Ui, area: Rect, now: f64) {
        let (ctx, p) = (ui.ctx(), ui.painter());
        let mut back = area.expand(10.0);
        if self.home.hero.moves() {
            let at = ctx.pointer_hover_pos().filter(|at| area.contains(*at)).map_or(Vec2::ZERO, |at| (at - area.center()) / area.size());
            let follow = |name: &str, to: f32| ctx.animate_value_with_time(egui::Id::unique(name), to, 0.5);
            back = back.translate(vec2(follow("home-x", at.x * -14.0), follow("home-y", at.y * -10.0)));
        }
        p.rect_filled(area, 0.0, DARK);
        // Scrolled away or behind a window, it does not keep the page drawing.
        let seen = ui.clip_rect().is_positive() && self.set_up.open.is_none() && self.whats_new.open.is_none();
        let light = if seen { self.home.hero.pulse(ctx, now) } else { None };
        let ages: Vec<f32> = self.home.hero.scenes.iter().map(|(_, since)| self.home.hero.age(now, *since)).collect();
        let last = ages.len().saturating_sub(1);
        if ages.last().is_some_and(|age| *age < 1.2) {
            ctx.request_repaint();
        }
        for (i, age) in ages.into_iter().enumerate() {
            let shown = if i == 0 { 1.0 } else { during(age, 0.0, FADE) };
            if i < last && self.home.hero.age(now, self.home.hero.scenes[last].1) >= FADE {
                continue;
            }
            let mut p = p.clone();
            p.multiply_opacity(shown);
            let near = if i == 0 && last == 0 { 1.0 } else { egui::lerp(1.045..=1.0, cubic_out(during(age, 0.0, 1.1))) };
            self.home_scene_at(ctx, &p, Rect::from_center_size(back.center(), back.size() * near), i, now, light.filter(|_| i == last));
        }
        // Easing out at both ends, or the eye sees an edge where the shade stops.
        let shade = |most: f32, k: f32| DARK.gamma_multiply(most * k * k * (3.0 - 2.0 * k));
        let end = if area.width() < 1000.0 { 0.95 } else { 0.56 };
        let steps = [0.0, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0];
        let across: Vec<Color32> = steps.iter().map(|k| shade(0.85, 1.0 - k)).collect();
        stage::wash(p, area, &steps.map(|k| k * end), &[0.0, 1.0], &[across.clone(), across].concat());
        let down: Vec<Color32> = steps.iter().chain(&[1.0]).flat_map(|k| [shade(0.96, *k); 2]).collect();
        let ys: Vec<f32> = steps.iter().map(|k| 0.55 + 0.30 * k).chain([1.0]).collect();
        stage::wash(p, area, &[0.0, 1.0], &ys, &down);
    }

    /// Paint one of the scenes over `area`.
    fn home_scene_at(&mut self, ctx: &egui::Context, p: &Painter, area: Rect, scene: usize, now: f64, light: Option<f32>) {
        let home = &mut self.home;
        let rect = stage::cover(stage::SHAPE, area, vec2(0.75, 0.40));
        match &home.hero.scenes[scene].0 {
            Scene::Empty => stage::studio(p, area),
            Scene::Quick(path) => {
                stage::studio(p, area);
                let Some((texture, cutout)) = home.pictures.card(path).and_then(|c| Some((c.texture.as_ref()?, c.cutout))) else { return };
                // A sheet is small and stays clear of the shade: it is a picture of a few symbols.
                let (middle, part, round) = if cutout { (stage::MIDDLE, vec2(0.62, 0.58), 0.0) } else { (vec2(0.72, 0.40), vec2(0.30, 0.34), 14.0) };
                let room = Rect::from_center_size(rect.min + rect.size() * middle, rect.size() * part);
                rounded(p, texture, sharp(texture.size_vec2(), room, ctx.pixels_per_point()), round);
            }
            Scene::Big(of) => {
                let Some(stage) = home.hero.stages.get(of) else { return };
                let film = match home.hero.launch {
                    Launch::Since(then) if *of == Of::New => home.hero.film.as_mut().map(|f| ((now - then) as f32 - launch::SHOWS, f)),
                    _ => None,
                };
                let still = film.as_ref().map_or(1.0, |(at, film)| during(*at, film.seconds(), 0.4));
                if let Some((at, film)) = film.filter(|_| still < 1.0) {
                    if let Some(texture) = film.at(ctx, at) {
                        p.image(texture.id(), rect, stage::WHOLE, Color32::WHITE);
                    }
                    ctx.request_repaint();
                }
                if still > 0.0 {
                    p.image(stage.picture.id(), rect, stage::WHOLE, Color32::WHITE.gamma_multiply(still));
                }
                if let Some(at) = light {
                    stage.pulse(p, rect, at);
                }
            }
        }
        if home.hero.film.is_some() && home.hero.scenes.last().is_some_and(|(s, _)| *s == Scene::Big(Of::New)) && now > home.hero.pulse {
            home.hero.film = None;
        }
    }

    /// The words, buttons and examples for somebody new.
    fn home_new(&mut self, ui: &mut Ui, page: &Page, age: f32) -> Option<Act> {
        let mut act = None;
        let (left, s) = (page.left(), page.scale);
        let small = s < 0.8;
        let title = large(ui, "Get started\nwith\nCopperCraft", 70.0 * s, 560.0 * s.max(0.8), 3);
        let about = paragraph(ui, "Draw the circuit, lay out the board, and send the files to a factory.", if small { 16.0 } else { 20.0 }, if small { 310.0 } else { 430.0 });
        let gaps = if small { [14.0, 18.0, 10.0] } else { [24.0, 28.0, 14.0] };
        let high = title.size().y + about.size().y + gaps.iter().sum::<f32>() + BIG + 24.0;
        let (top, bottom) = (page.area.top() + if page.margin < 50.0 { 92.0 } else { 104.0 }, page.strip - 48.0);
        let mut y = (top + (bottom - top - high) / 2.0).max(top - 20.0);
        for (galley, delay, gap, ink) in [(title, 0.12, gaps[0], TEXT), (about, 0.22, gaps[1], QUIET)] {
            let (ui, up) = rising(ui, age, delay);
            let size = galley.size().y;
            ui.painter().galley(pos2(left, y + up), galley, ink);
            y += size + gap;
        }
        let (mut row, up) = rising(ui, age, 0.30);
        let ui = &mut row;
        if up < 17.9 {
            let mut x = left;
            for (i, start) in STARTS.iter().enumerate() {
                if i == 2 {
                    (x, y) = (left, y + BIG + gaps[2]);
                }
                let kind = [Kind::Main, Kind::Big, Kind::Bare, Kind::Bare][i];
                let resp = button(ui, pos2(x, y + up), start.title, start.about, kind);
                x = resp.rect.right() + if kind == Kind::Bare { 24.0 } else { 12.0 };
                if resp.clicked() {
                    act = Some((start.act)());
                }
            }
        }
        if let Some(e) = &self.home.error {
            error(ui, e, pos2(left, y + 40.0), 560.0);
        }
        let (note, up) = rising(ui, age, 0.25);
        line(&note, left, page.strip - 28.0 + up, "Or open a finished board and look around", FontId::proportional(16.0), QUIET, page.area.width());
        for (n, i) in FEATURED.into_iter().chain(other_examples()).take(page.cols).enumerate() {
            let (mut ui, up) = rising(ui, age, 0.25 + n as f32 * 0.06);
            if up > 17.9 {
                continue;
            }
            let e = &EXAMPLES[i];
            let picture = self.home.examples[i].as_ref().map(|t| (t, true));
            let resp = item(&mut ui, page.item(n).translate(vec2(0.0, up)), page.high, picture, e.name, "Example", false, &format!("Open {}: {}", e.name, e.about));
            if resp.on_hover_text(format!("{}\n{}", e.name, e.about)).clicked() {
                act = Some(Act::Example(i));
            }
        }
        act
    }

    /// The picked project, the ways to begin and the strip of projects.
    fn home_picked(&mut self, ui: &mut Ui, page: &Page, projects: &[Project], picked: usize, now: f64) -> Option<Act> {
        let age = self.home.hero.launched(now);
        let mut act = None;
        let (mut bar, up) = rising(ui, age, 0.07);
        if up < 17.9 {
            act = self.home_bar(&mut bar, page, up);
        }
        let (mut words, up) = rising(ui, age, 0.14);
        if up < 17.9 {
            act = act.or(self.home_words(&mut words, page, projects.get(picked), up));
        }
        for (i, p) in projects.iter().take(page.cols).enumerate() {
            let (mut ui, up) = rising(ui, age, 0.25 + i as f32 * 0.06);
            if up > 17.9 {
                continue;
            }
            let card = self.home.pictures.card(&p.path);
            let missing = card.and_then(|c| c.missing);
            let picture = card.filter(|c| c.missing.is_none()).and_then(|c| Some((c.texture.as_ref()?, c.cutout)));
            let small = missing.map_or_else(|| if p.open { "Open now".to_string() } else { p.when.clone() }, str::to_string);
            let resp = item(&mut ui, page.item(i).translate(vec2(0.0, up)), page.high, picture, &p.name, &small, i == picked, &format!("Show {}, {small}", p.name));
            if resp.clicked() && i != picked {
                (self.home.hero.picked, self.home.hero.since) = (Some(p.path.clone()), now);
            }
            act = act.or(project_menu(&resp, p));
            if resp.on_hover_text(p.path_shown()).double_clicked() && missing.is_none() {
                act = Some(self.home_way(p).0);
            }
        }
        // The pair of tracks from the words to the picked board.
        if picked < page.cols.min(projects.len()) && risen(age, 0.25) > 0.0 {
            let drawn = match self.home.hero.launch {
                Launch::Since(_) if self.home.hero.since == 0.0 => age - 2.3,
                _ => self.home.hero.age(now, self.home.hero.since),
            };
            trace::paint(ui.painter(), pos2(page.left(), page.strip - 32.0), pos2(page.item(picked).center().x, page.strip - 6.0), ACCENT, drawn);
            if drawn < 1.2 {
                ui.ctx().request_repaint();
            }
        }
        act
    }

    /// The search box and the ways to begin, at the top right; on a line of their own when narrow.
    fn home_bar(&mut self, ui: &mut Ui, page: &Page, up: f32) -> Option<Act> {
        let narrow = page.margin < 50.0;
        let import = if narrow { "Import" } else { "Import Altium or KiCad" };
        let search = if narrow { 200.0 } else { 250.0 };
        let wide = search + [STARTS[0].title, STARTS[1].title, import].iter().map(|t| 10.0 + width(ui, t, Kind::Small)).sum::<f32>();
        let top = page.area.top() + up + if narrow { 76.0 } else { 54.0 * page.scale.min(1.0) };
        let mut x = if narrow { page.left() } else { page.area.right() - page.margin - wide };
        self.home_search(ui, Rect::from_min_size(pos2(x, top), vec2(search, SMALL)));
        x += search + 10.0;
        let mut act = None;
        for start in &STARTS[..2] {
            let resp = button(ui, pos2(x, top), start.title, start.about, Kind::Small);
            x = resp.rect.right() + 10.0;
            if resp.clicked() {
                act = Some((start.act)());
            }
        }
        let resp = button(ui, pos2(x, top), import, "Open a design made in another program", Kind::Small);
        egui::Popup::menu(&resp).show(|ui| {
            for start in &STARTS[2..] {
                if ui.button(start.title).on_hover_text(start.about).clicked() {
                    act = Some((start.act)());
                }
            }
        });
        act
    }

    /// The box that filters the projects. "/" goes to it, unless something is being typed or a
    /// window or a menu is over Home.
    fn home_search(&mut self, ui: &mut Ui, rect: Rect) {
        let id = egui::Id::unique("home-search");
        let covered = ui.ctx().memory(|m| m.areas().visible_layer_ids().iter().any(|l| matches!(l.order, egui::Order::Middle | egui::Order::Foreground)));
        if !covered && !ui.ctx().egui_wants_keyboard_input() {
            let slash = |e: &egui::Event| matches!(e, egui::Event::Text(s) if s == "/");
            if ui.input(|i| i.events.iter().any(slash)) {
                ui.input_mut(|i| i.events.retain(|e| !slash(e)));
                ui.ctx().memory_mut(|m| m.request_focus(id));
            }
        }
        let focused = ui.memory(|m| m.has_focus(id));
        ui.painter().rect(rect, 9.0, GLASS, Stroke::new(1.0, if focused { ACCENT } else { Color32::from_white_alpha(51) }), StrokeKind::Inside);
        let field = egui::TextEdit::singleline(&mut self.home.search).id(id).text_color(TEXT).font(FontId::proportional(15.0)).frame(egui::Frame::NONE).align(egui::Align2::LEFT_CENTER);
        let inner = Rect::from_min_max(rect.min + vec2(40.0, 0.0), rect.max - vec2(if focused { 12.0 } else { 38.0 }, 0.0));
        // The field is dark in the light theme too.
        let resp = ui
            .scope(|ui| {
                ui.visuals_mut().text_cursor.stroke.color = TEXT;
                ui.visuals_mut().selection.bg_fill = ACCENT.gamma_multiply(0.45);
                ui.put(inner, field)
            })
            .inner;
        paint_glyph(ui.painter(), Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), Vec2::splat(17.0)), "find", DIM);
        if self.home.search.is_empty() {
            line(ui, inner.left(), inner.center().y, if rect.width() < 240.0 { "Search" } else { "Search name or folder" }, FontId::proportional(15.0), DIM, inner.width());
        }
        resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search name or folder"));
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.home.search.clear();
        }
        if self.home.search.is_empty() && !focused {
            let cap = Rect::from_center_size(pos2(rect.right() - 23.0, rect.center().y), vec2(20.0, 20.0));
            ui.painter().rect_stroke(cap, 4.0, Stroke::new(1.0, Color32::from_white_alpha(70)), StrokeKind::Inside);
            ui.painter().text(cap.center(), Align2::CENTER_CENTER, "/", FontId::monospace(12.0), DIM);
        }
    }

    /// The main way to open `p`, and the other one when it has both a board and sheets.
    fn home_way(&self, p: &Project) -> (Act, Option<Act>) {
        let doc = |kind| Act::Doc(p.path.clone(), kind);
        let sheet = self.home.pictures.card(&p.path).is_some_and(|c| c.texture.is_some() && !c.cutout);
        match p.path.extension().and_then(|e| e.to_str()) {
            Some("ccpcb") => (doc(DocKind::Pcb), None),
            Some("ccsch") => (doc(DocKind::Schematic), None),
            _ if sheet => (doc(DocKind::Schematic), None),
            _ => (doc(DocKind::Pcb), Some(doc(DocKind::Schematic))),
        }
    }

    /// The picked project's name, when it was opened, and the ways to open it.
    fn home_words(&mut self, ui: &mut Ui, page: &Page, p: Option<&Project>, up: f32) -> Option<Act> {
        let missing = p.and_then(|p| self.home.pictures.card(&p.path)).and_then(|c| c.missing);
        let said = match p {
            None => "No project has that in its name or folder.".to_string(),
            Some(p) => match missing {
                Some(why) => format!("{why}: {}", p.path_shown()),
                None if p.open => format!("You were here {}", p.when),
                None if p.when.is_empty() => p.folder.clone(),
                None => format!("Last opened {}", p.when),
            },
        };
        let wide = (470.0 * page.scale.max(0.8)).min(page.area.width() - 2.0 * page.margin);
        let name = fitted(ui, p.map_or("No matches", |p| &p.name), 62.0 * page.scale, wide);
        let said = paragraph(ui, &said, 17.0, wide);
        let (left, bottom) = (page.left(), page.strip - 76.0 + up);
        let row = bottom - BIG;
        let line = row - 20.0 - said.size().y;
        let top = line - 14.0 - name.size().y;
        ui.painter().galley(pos2(left, top), name, TEXT);
        if let Some(making) = self.home_making(p) {
            let making = paragraph(ui, &making, 14.0, wide);
            ui.painter().galley(pos2(left, top - 10.0 - making.size().y), making, QUIET);
        }
        ui.painter().galley(pos2(left, line), said, QUIET);
        if let Some(e) = &self.home.error {
            error(ui, e, pos2(left, bottom + 6.0), wide);
        }
        let p = p?;
        if missing.is_some() {
            return button(ui, pos2(left, row), "Remove from List", "Take it off this list", Kind::Big).clicked().then(|| Act::Forget(p.path.clone()));
        }
        let mut x = left;
        let (main, other) = self.home_way(p);
        for (act, kind) in [(Some(main), Kind::Main), (other, Kind::Big)] {
            let Some(act) = act else { continue };
            let (title, help) = if matches!(act, Act::Doc(_, DocKind::Pcb)) { ("Open Board", "Open the project at its board") } else { ("Open Schematic", "Open the project at its first sheet") };
            let resp = button(ui, pos2(x, row), title, help, kind);
            x = resp.rect.right() + 12.0;
            if resp.clicked() {
                return Some(act);
            }
        }
        None
    }

    /// What to say while a big picture is being made, with `p` picked.
    fn home_making(&self, p: Option<&Project>) -> Option<String> {
        let (path, done) = self.home.pictures.progress()?;
        let of = if p.is_some_and(|p| p.path == path) { "your board".into() } else { path.file_stem()?.to_string_lossy() };
        Some(format!("Making a picture of {of}{}", done.map_or(String::new(), |d| format!(", {d}%"))))
    }

    /// Open the project at `path` with its board or schematic in front.
    pub(super) fn home_open_doc(&mut self, path: PathBuf, kind: DocKind) {
        if self.home_open_now().as_ref() == Some(&path) {
            self.home_show_doc(kind);
        } else {
            self.home.hero.want = Some((path.clone(), kind));
            self.home_open_recent(path);
        }
    }

    /// A project opened: show the document it was opened for.
    pub(super) fn home_wanted(&mut self) {
        let open = self.home_open_now();
        if let Some((_, kind)) = self.home.hero.want.take().filter(|(path, _)| open.as_ref() == Some(path)) {
            self.home_show_doc(kind);
        }
    }

    /// Show the first document of this kind, or what there is.
    fn home_show_doc(&mut self, kind: DocKind) {
        self.home.active = false;
        self.pn_open_doc(kind, 0);
        if self.pn_none_open() {
            self.pn_open_first();
        }
    }
}

/// A part of the page that comes up `delay` after the first, and how far it is below its place.
fn rising(ui: &mut Ui, age: f32, delay: f32) -> (Ui, f32) {
    let up = risen(age, delay);
    let mut child = ui.new_child(UiBuilder::new().id_salt(("rising", (delay * 100.0) as u32)).max_rect(ui.max_rect()));
    child.multiply_opacity(up);
    (child, 18.0 * (1.0 - up))
}

/// The link to the rest of Home.
fn below(ui: &mut Ui, area: Rect, words: &str, shown: f32) {
    if shown <= 0.0 {
        return;
    }
    let wide = ui.painter().layout_no_wrap(words.into(), FontId::proportional(14.0), DIM).size().x + 26.0;
    let rect = Rect::from_center_size(pos2(area.center().x, area.bottom() - 17.0), vec2(wide + 16.0, 24.0));
    let resp = named(ui.interact(rect, ui.scope_id().with("below"), Sense::click()), words);
    let ink = if resp.hovered() || resp.has_focus() { TEXT } else { DIM }.gamma_multiply(shown);
    line(ui, rect.left() + 8.0, rect.center().y, words, FontId::proportional(14.0), ink, wide);
    let tip = pos2(rect.right() - 14.0, rect.center().y + 3.0);
    ui.painter().line(vec![tip - vec2(5.0, 5.0), tip, tip + vec2(5.0, -5.0)], Stroke::new(1.6, ink));
    if resp.clicked() {
        ui.scroll_to_rect(area.translate(vec2(0.0, area.height())), Some(egui::Align::Min));
    }
}

fn error(ui: &Ui, text: &str, at: Pos2, wide: f32) {
    let words = wrapped(ui, text, 14.0, Color32::from_rgb(255, 150, 130), wide, 3);
    ui.painter().rect_filled(Rect::from_min_size(at, words.size()).expand2(vec2(8.0, 5.0)), 6.0, DARK.gamma_multiply(0.9));
    ui.painter().galley(at, words, TEXT);
}

type Galley = std::sync::Arc<egui::Galley>;

fn large(ui: &Ui, text: &str, size: f32, wide: f32, rows: usize) -> Galley {
    let mut job = egui::text::LayoutJob::simple(text.into(), title_font(ui, size), TEXT, wide);
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = false;
    job.sections.iter_mut().for_each(|s| s.format.line_height = Some(size * 1.04));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// A project's name on two lines at most, smaller when it is long and cut as a last resort.
fn fitted(ui: &Ui, text: &str, size: f32, wide: f32) -> Galley {
    let fits = |g: &Galley| !g.elided && g.size().x <= wide;
    let mut sizes = [1.0, 0.8, 0.65, 0.52].map(|k| (size * k).max(24.0)).into_iter();
    sizes.find_map(|size| Some(large(ui, text, size, wide, 2)).filter(fits)).unwrap_or_else(|| {
        let mut job = egui::text::LayoutJob::simple(text.into(), title_font(ui, (size * 0.52).max(24.0)), TEXT, wide);
        (job.wrap.max_rows, job.wrap.break_anywhere) = (2, true);
        ui.fonts_mut(|f| f.layout_job(job))
    })
}

fn paragraph(ui: &Ui, text: &str, size: f32, wide: f32) -> Galley {
    let mut job = egui::text::LayoutJob::simple(text.into(), FontId::proportional(size), QUIET, wide);
    job.wrap.max_rows = 3;
    job.sections.iter_mut().for_each(|s| s.format.line_height = Some(size * 1.5));
    ui.fonts_mut(|f| f.layout_job(job))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Main,
    Big,
    Small,
    /// Words alone.
    Bare,
}

const BIG: f32 = 52.0;
const SMALL: f32 = 44.0;

impl Kind {
    /// How high it is, its letters, and the room beside them.
    fn sizes(self) -> (f32, f32, f32) {
        match self {
            Self::Main | Self::Big => (BIG, 17.0, 24.0),
            Self::Small => (SMALL, 15.0, 18.0),
            Self::Bare => (24.0, 15.0, 0.0),
        }
    }
}

fn width(ui: &Ui, text: &str, kind: Kind) -> f32 {
    let (_, size, pad) = kind.sizes();
    ui.painter().layout_no_wrap(text.into(), FontId::proportional(size), TEXT).size().x + 2.0 * pad
}

fn button(ui: &mut Ui, at: Pos2, text: &str, help: &str, kind: Kind) -> Response {
    let (high, size, pad) = kind.sizes();
    let rect = Rect::from_min_size(at, vec2(width(ui, text, kind), high));
    let resp = named(ui.interact(rect, ui.scope_id().with(text), Sense::click()), text);
    let lit = resp.hovered() || resp.has_focus();
    let ink = match kind {
        Kind::Main => INK,
        Kind::Bare if !lit => QUIET,
        _ => TEXT,
    };
    let edge = if resp.has_focus() { Stroke::new(2.0, TEXT) } else { Stroke::new(1.0, Color32::from_white_alpha(51)) };
    match kind {
        Kind::Main => drop(ui.painter().rect(rect, 9.0, if lit { ACCENT.lerp_to_gamma(TEXT, 0.18) } else { ACCENT }, if resp.has_focus() { edge } else { Stroke::NONE }, StrokeKind::Inside)),
        Kind::Bare => drop(ui.painter().hline(rect.x_range(), rect.bottom() - 2.0, Stroke::new(1.0, ink.gamma_multiply(if lit { 1.0 } else { 0.45 })))),
        _ => drop(ui.painter().rect(rect, 9.0, if lit { Color32::from_rgba_unmultiplied(48, 58, 74, 204) } else { GLASS }, edge, StrokeKind::Inside)),
    }
    line(ui, rect.left() + pad, rect.center().y, text, FontId::proportional(size), ink, rect.width());
    resp.on_hover_text(help)
}

/// Where a picture of `size` pixels goes in `room`: as large as fits, but never stretched.
fn sharp(size: Vec2, room: Rect, pixels_per_point: f32) -> Rect {
    Rect::from_center_size(room.center(), size * (room.width() / size.x).min(room.height() / size.y).min(1.0 / pixels_per_point))
}

/// The picture of a sheet is paper: toned down a little here, with round corners.
fn rounded(p: &Painter, texture: &TextureHandle, at: Rect, round: f32) {
    let ink = if round > 0.0 { Color32::from_gray(225) } else { Color32::WHITE };
    p.add(egui::epaint::RectShape::filled(at, round, ink).with_texture(texture.id(), stage::WHOLE));
}

/// One board of the strip: its picture, name and a small line under it.
#[allow(clippy::too_many_arguments)]
fn item(ui: &mut Ui, rect: Rect, high: f32, picture: Option<(&TextureHandle, bool)>, name: &str, small: &str, picked: bool, label: &str) -> Response {
    let resp = named(ui.interact(rect, ui.scope_id().with(label), Sense::click()), label);
    let lit = resp.hovered() || resp.has_focus();
    let lift = if crate::shell::view3d::moves() { ui.ctx().animate_bool_with_time(resp.id.with("lift"), lit, 0.18) } else { f32::from(lit) };
    let room = Rect::from_min_size(rect.min, vec2(rect.width(), high)).shrink2(vec2(((rect.width() - high * 1.5625) / 2.0).max(0.0), 0.0));
    let room = Rect::from_center_size(room.center() - vec2(0.0, 9.0 * lift), room.size() * (1.0 + 0.05 * lift));
    match picture {
        Some((texture, true)) => contain(ui, texture, room),
        Some((texture, false)) => {
            let (room, size) = (room.shrink(high * 0.12), texture.size_vec2());
            rounded(ui.painter(), texture, Rect::from_center_size(room.center(), size * (room.width() / size.x).min(room.height() / size.y)), 6.0);
        }
        None => paint_glyph(ui.painter(), Rect::from_center_size(room.center(), Vec2::splat(30.0)), "board", DIM),
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, 9.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    }
    let middle = |y: f32, text: &str, size: f32, ink: Color32| {
        let wide = ui.painter().layout_no_wrap(text.into(), FontId::proportional(size), ink).size().x.min(rect.width() - 8.0);
        line(ui, rect.center().x - wide / 2.0, rect.top() + high + y, text, FontId::proportional(size), ink, wide + 1.0);
    };
    middle(15.0, name, 15.0, if picked { ACCENT } else { TEXT });
    middle(35.0, small, 13.0, DIM);
    resp
}

#[cfg(test)]
mod tests;
