//! Home once there are projects: a picture of each, pinned ones first, a search box, the ways to
//! begin in the header and the examples below.

use super::*;
use super::super::export_window::tilde;

/// The least a project card is wide.
const CARD: f32 = 210.0;
/// The most cards in a row: in a wide window they get larger instead.
const COLUMNS: usize = 5;

/// The cards in a row `width` wide when `n` projects are listed.
fn columns(width: f32, n: usize) -> usize {
    (((width + 12.0) / (CARD + 12.0)) as usize).clamp(1, if n < COLUMNS { COLUMNS - 1 } else { COLUMNS })
}

/// One project as a card says it.
pub(super) struct Project {
    path: PathBuf,
    name: String,
    folder: String,
    when: String,
    pinned: bool,
    open: bool,
}

/// `path` as a card says it.
fn shown(path: &Path) -> String {
    tilde(path, std::env::home_dir().as_deref())
}

impl Shell {
    pub(super) fn home_projects(&mut self) -> Vec<Project> {
        let (open, now) = (self.home_open_now(), now());
        let home = &self.home;
        let needle = home.search.trim().to_lowercase();
        home.recent
            .iter()
            .map(|path| Project {
                name: path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                folder: path.parent().map(shown).unwrap_or_default(),
                when: home.opened.get(path).filter(|s| **s > 0).map(|s| ago(now, *s)).unwrap_or_default(),
                pinned: home.pinned.contains(path),
                open: open.as_ref() == Some(path),
                path: path.clone(),
            })
            .filter(|p| p.name.to_lowercase().contains(&needle) || p.folder.to_lowercase().contains(&needle))
            .collect()
    }

    pub(super) fn home_wall(&mut self, ui: &mut Ui) -> Option<Act> {
        let paths = self.home.recent.clone();
        self.home.pictures.frame(ui.ctx(), &paths);
        self.home.forget_temporary();
        let mut act = None;
        let full = ui.available_width();
        let (margin, gap) = margins(full);
        let width = full - 2.0 * margin;
        ui.add_space(12.0);
        self.home_header(ui, margin, width, &mut act);
        ui.add_space(14.0);
        self.home_error(ui, margin);
        let side = side_width(full);
        let left = side.map_or(width, |s| width - gap - s);
        ui.horizontal_top(|ui| {
            ui.add_space(margin);
            ui.spacing_mut().item_spacing.x = gap;
            column(ui, left, |ui| act = act.take().or(self.home_grid(ui, left, full < 1400.0)));
            if let Some(side) = side {
                column(ui, side, |ui| act = act.take().or(self.home_side(ui, side)));
            }
        });
        if side.is_none() {
            ui.add_space(gap);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                column(ui, width, |ui| act = act.take().or(self.home_side(ui, width)));
            });
        }
        ui.add_space(24.0);
        act
    }

    /// "Projects", the search box and the ways to begin, on one line when they fit.
    fn home_header(&mut self, ui: &mut Ui, margin: f32, width: f32, act: &mut Option<Act>) {
        let t = Tokens::get();
        let buttons: f32 = STARTS.iter().map(|s| start_width(ui, s) + 10.0).sum::<f32>() - 10.0;
        let search = if width < 1350.0 { 270.0 } else { 400.0 };
        let one_line = 160.0 + search + buttons <= width;
        let id = egui::Id::unique("home-search");
        // "/" goes to the search box, unless something is being typed.
        // Not while a window or a menu is over Home.
        let covered = ui.ctx().memory(|m| m.areas().visible_layer_ids().iter().any(|l| matches!(l.order, egui::Order::Middle | egui::Order::Foreground)));
        if !covered && !ui.ctx().egui_wants_keyboard_input() {
            let slash = |e: &egui::Event| matches!(e, egui::Event::Text(s) if s == "/");
            if ui.input(|i| i.events.iter().any(slash)) {
                ui.input_mut(|i| i.events.retain(|e| !slash(e)));
                ui.ctx().memory_mut(|m| m.request_focus(id));
            }
        }
        let mut starts = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (i, s) in STARTS.iter().enumerate() {
                if start_button(ui, s, i == 0) {
                    *act = Some((s.act)());
                }
            }
        };
        ui.horizontal(|ui| {
            ui.set_min_height(36.0);
            ui.add_space(margin);
            ui.label(RichText::new("Projects").font(title_font(ui, 26.0)).color(t.text));
            ui.add_space(14.0);
            let field = egui::TextEdit::singleline(&mut self.home.search).id(id).hint_text("Search name or folder").align(Align2::LEFT_CENTER).min_size(vec2(search, 36.0)).desired_width(search - 72.0).margin(egui::Margin { left: 36, right: 36, top: 8, bottom: 8 });
            let resp = ui.add(field);
            let edge = if resp.has_focus() { t.accent } else { t.file_border };
            ui.painter().rect_stroke(resp.rect, 6.0, Stroke::new(1.0, edge), StrokeKind::Inside);
            paint_glyph(ui.painter(), Rect::from_center_size(pos2(resp.rect.left() + 20.0, resp.rect.center().y), Vec2::splat(18.0)), "find", t.file_dim);
            resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search name or folder"));
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.home.search.clear();
            }
            if self.home.search.is_empty() && !resp.has_focus() {
                let cap = Rect::from_center_size(pos2(resp.rect.right() - 22.0, resp.rect.center().y), vec2(20.0, 18.0));
                ui.painter().rect_stroke(cap, 4.0, Stroke::new(1.0, t.file_border), StrokeKind::Inside);
                ui.painter().text(cap.center(), Align2::CENTER_CENTER, "/", FontId::monospace(12.0), t.file_dim);
            }
            if one_line {
                ui.add_space((ui.available_width() - margin - buttons).max(0.0));
                starts(ui);
            }
        });
        if !one_line {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                column(ui, width, |ui| {
                    ui.horizontal_wrapped(|ui| starts(ui));
                });
            });
        }
    }

    /// The project cards, then the examples.
    fn home_grid(&mut self, ui: &mut Ui, width: f32, merged: bool) -> Option<Act> {
        let t = Tokens::get();
        let mut act = None;
        let cols = columns(width, self.home.recent.len());
        let w = ((width - 12.0 * (cols - 1) as f32) / cols as f32).floor();
        let mut all = self.home_projects();
        // Pinned ones first, and the ones that cannot be opened last.
        all.sort_by_key(|p| (!p.pinned, self.home.pictures.card(&p.path).is_some_and(|c| c.missing.is_some())));
        let clear = |ui: &mut Ui| ui.link("Clear Recent").clicked();
        if !self.home.search.trim().is_empty() {
            heading(ui, "Matches");
            if all.is_empty() {
                ui.label(RichText::new("No project has that in its name or folder.").color(t.file_dim));
            }
            act = self.home_cards(ui, &all, cols, w);
        } else if merged {
            let title = if all.iter().any(|p| p.pinned) { "Pinned and recent" } else { "Recent" };
            if heading_with(ui, title, clear) {
                act = Some(Act::ClearRecent);
            }
            act = act.or(self.home_cards(ui, &all, cols, w));
        } else {
            let (pinned, recent): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| p.pinned);
            if !pinned.is_empty() {
                heading(ui, "Pinned");
                act = self.home_cards(ui, &pinned, cols, w);
                ui.add_space(8.0);
            }
            if !recent.is_empty() {
                if heading_with(ui, "Recent", clear) {
                    act = Some(Act::ClearRecent);
                }
                act = act.or(self.home_cards(ui, &recent, cols, w));
            }
        }
        ui.add_space(8.0);
        act.or(self.home_example_row(ui, cols, w))
    }

    fn home_cards(&mut self, ui: &mut Ui, projects: &[Project], cols: usize, w: f32) -> Option<Act> {
        let mut act = None;
        ui.spacing_mut().item_spacing.y = 12.0;
        for row in projects.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for p in row {
                    act = act.take().or(self.home_card(ui, p, w));
                }
            });
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        act
    }

    /// One project: its picture, name, folder and when it was opened.
    fn home_card(&mut self, ui: &mut Ui, p: &Project, w: f32) -> Option<Act> {
        let t = Tokens::get();
        let mut act = None;
        let seen = self.home.pictures.card(&p.path);
        // Nothing is said of a picture until its file was looked at.
        let loaded = seen.is_some();
        let gone = seen.and_then(|c| c.missing);
        let making = seen.is_some_and(|c| c.making);
        let missing = gone.is_some();
        let ph = (w * 0.49).round();
        let (name, open) = (if missing { format!("{} (missing)", p.name) } else { p.name.clone() }, if p.open { ", open now" } else { "" });
        let (r, _) = ui.allocate_exact_size(vec2(w, ph + 52.0), Sense::hover());
        let sense = if missing { Sense::hover() } else { Sense::click() };
        let resp = ui.interact(r, ui.scope_id().with(&p.path), sense);
        let label = format!("{name}, {}, {}{open}", p.folder, p.when);
        let resp = if missing { resp } else { named(resp, &label) };
        frame(ui, r, &resp, if p.open { t.accent } else { t.file_border });
        let pic = Rect::from_min_size(r.min + vec2(1.0, 1.0), vec2(w - 2.0, ph));
        let well = egui::CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 };
        ui.painter().rect_filled(pic, well, if missing { t.file_background } else { shade(&t) });
        match seen.and_then(|c| c.texture.as_ref().map(|x| (x, c.cutout))).filter(|_| !missing) {
            Some((tex, true)) => contain(ui, tex, pic.shrink(6.0), false),
            Some((tex, false)) => {
                egui::Image::new((tex.id(), pic.size())).corner_radius(well).paint_at(ui, pic);
            }
            None if !loaded => {}
            None => {
                paint_glyph(ui.painter(), Rect::from_center_size(pic.center() - vec2(0.0, 10.0), Vec2::splat(28.0)), if missing { "gone" } else { "board" }, t.file_dim);
                let words = gone.unwrap_or(if making { "Making the picture" } else { "No picture yet" });
                let words = wrapped(ui, words, 12.5, t.file_dim, w - 16.0, 2);
                ui.painter().galley(pos2(pic.center().x - words.size().x / 2.0, pic.center().y + 12.0), words, t.file_dim);
            }
        }
        if p.open {
            let words = ui.painter().layout_no_wrap("Open now".into(), FontId::proportional(12.5), t.file_primary_ink);
            let badge = Rect::from_min_size(pic.min + vec2(8.0, 8.0), words.size() + vec2(16.0, 6.0));
            ui.painter().rect_filled(badge, 4.0, t.file_primary);
            ui.painter().galley(badge.min + vec2(8.0, 3.0), words, t.file_primary_ink);
        }
        line(ui, r.left() + 11.0, pic.bottom() + 17.0, &name, FontId::proportional(15.0), if missing { t.file_dim } else { t.text }, w - 22.0);
        let when = ui.painter().layout_no_wrap(p.when.clone(), FontId::proportional(12.0), t.file_dim);
        let room = w - 30.0 - when.size().x;
        ui.painter().galley(pos2(r.right() - 11.0 - when.size().x, pic.bottom() + 36.0 - when.size().y / 2.0), when, t.file_dim);
        line(ui, r.left() + 11.0, pic.bottom() + 36.0, &p.folder, FontId::proportional(12.0), t.file_dim, room);
        let resp = resp.on_hover_text(format!("{}\n{}", p.name, shown(&p.path)));
        if resp.clicked() {
            act = Some(Act::Recent(p.path.clone()));
        }
        // The buttons on the picture come after the card, so they are on top and next with Tab.
        let corner = |ui: &mut Ui, at: f32, glyph: &str, words: &str, always: bool| {
            let area = Rect::from_min_size(pos2(pic.right() - at, pic.top() + 8.0), Vec2::splat(24.0));
            let button = named(ui.interact(area, ui.scope_id().with((&p.path, glyph)), Sense::click()), &format!("{words}: {}", p.name));
            if always || resp.contains_pointer() || button.contains_pointer() || button.has_focus() || resp.has_focus() {
                let edge = if button.has_focus() || button.hovered() { t.accent } else { t.file_border };
                ui.painter().rect(area, 5.0, t.file_background, Stroke::new(1.0, edge), StrokeKind::Inside);
                let ink = if glyph == "pin" && p.pinned { COPPER } else { t.file_dim };
                paint_glyph(ui.painter(), area.shrink(5.0), glyph, ink);
            }
            button.on_hover_text(words).clicked()
        };
        let pin = if p.pinned { "Unpin" } else { "Pin" };
        if corner(ui, if missing { 62.0 } else { 32.0 }, "pin", pin, p.pinned) {
            act = Some(Act::Pin(p.path.clone()));
        }
        if missing && corner(ui, 32.0, "remove", "Remove from list", true) {
            act = Some(Act::Forget(p.path.clone()));
        }
        resp.context_menu(|ui| {
            if ui.button(pin).clicked() {
                act = Some(Act::Pin(p.path.clone()));
            }
            if ui.button("Remove from List").clicked() {
                act = Some(Act::Forget(p.path.clone()));
            }
        });
        act
    }

    /// The featured examples as cards, and the rest as a list beside or below them.
    fn home_example_row(&mut self, ui: &mut Ui, cols: usize, w: f32) -> Option<Act> {
        let t = Tokens::get();
        let mut act = None;
        heading(ui, "Examples");
        let beside = cols > FEATURED.len();
        // Beside the list there is a card for every other column.
        let shown: Vec<usize> = FEATURED.into_iter().chain(other_examples()).take(if beside { cols - 1 } else { FEATURED.len() }).collect();
        let rest: Vec<usize> = (0..EXAMPLES.len()).filter(|i| !shown.contains(i)).collect();
        let art = (w * 0.36).max(88.0).round();
        let list = |shell: &mut Self, ui: &mut Ui, act: &mut Option<Act>| {
            column(ui, w, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for &i in &rest {
                    let e = &EXAMPLES[i];
                    let resp = button_area(ui, vec2(w, 34.0), &format!("Open {}: {}", e.name, e.about));
                    let r = resp.rect;
                    if resp.hovered() || resp.has_focus() {
                        ui.painter().rect_filled(r, 5.0, shade(&t));
                    }
                    if let Some(tex) = &shell.home.examples[i] {
                        contain(ui, tex, Rect::from_min_size(r.min + vec2(2.0, 3.0), vec2(40.0, 28.0)), false);
                    }
                    line(ui, r.left() + 50.0, r.center().y, e.name, FontId::proportional(14.0), t.text, w - 52.0);
                    if resp.on_hover_text(format!("{}\n{}", e.name, e.about)).clicked() {
                        *act = Some(Act::Example(i));
                    }
                }
            });
        };
        for (n, row) in shown.chunks(cols).enumerate() {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for &i in row {
                    let e = &EXAMPLES[i];
                    let resp = button_area(ui, vec2(w, art + 74.0), &format!("Open {}: {}", e.name, e.about));
                    let r = resp.rect;
                    frame(ui, r, &resp, t.file_border);
                    if let Some(tex) = &self.home.examples[i] {
                        contain(ui, tex, Rect::from_min_size(r.min + vec2(4.0, 4.0), vec2(w - 8.0, art)), false);
                    }
                    line(ui, r.left() + 11.0, r.top() + art + 18.0, e.name, FontId::proportional(15.0), t.text, w - 22.0);
                    let about = wrapped(ui, e.about, 12.5, t.file_dim, w - 22.0, 2);
                    ui.painter().galley(pos2(r.left() + 11.0, r.top() + art + 30.0), about, t.file_dim);
                    if resp.on_hover_text(format!("{}\n{}", e.name, e.about)).clicked() {
                        act = Some(Act::Example(i));
                    }
                }
                if beside && n == 0 {
                    list(self, ui, &mut act);
                }
            });
        }
        if !beside {
            list(self, ui, &mut act);
        }
        act
    }
}
