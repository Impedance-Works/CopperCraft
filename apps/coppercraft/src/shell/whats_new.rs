//! What's New: the card on Home and the window that goes through a release a step at a time, a
//! picture per headline (#1148). The texts are release-notes.toml.
//! The window opens by itself once after an update, when the release has pictures; one without is a
//! single plain page.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::home::{Act, COPPER, heading, load_picture, wrapped};
use super::release_notes::{self, Item, Release};
use super::{Shell, prefs, updates};
use egui::{Frame, Key, Label, Margin, Modifiers, Rect, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2};

/// The items a release without pictures shows on Home.
const FEW: usize = 3;
/// A picture is this many times as wide as it is high.
const SHAPE: f32 = 2.5;
/// The corners of its frame.
const ROUND: f32 = 8.0;

macro_rules! pictures {
    ($($name:literal),*) => { [$(($name, include_bytes!(concat!("../../assets/whats-new/", $name, ".png")) as &[u8])),*] };
}
const PICTURES: [(&str, &[u8]); 16] = pictures!("new-tool-bar", "home-page", "board-colors", "tool-panels", "kicad-open", "layer-stack", "routing-panel", "export-window", "rounded-tuning", "same-place", "both-editors", "align-menu", "altium-changes", "back-to-altium", "dragging", "change-orders");

#[derive(Default)]
pub struct State {
    /// The release shown, and at which step.
    pub(super) open: Option<(&'static Release, usize)>,
    /// To show after an update, once nothing is in its way.
    due: Option<&'static Release>,
    pictures: Vec<Option<TextureHandle>>,
}

impl State {
    fn picture(&mut self, ctx: &egui::Context, item: &Item) -> Option<TextureHandle> {
        if self.pictures.is_empty() {
            self.pictures = PICTURES.iter().map(|(name, png)| load_picture(ctx, name, png)).collect();
        }
        let at = PICTURES.iter().position(|p| item.picture.as_ref().is_some_and(|(name, _)| name == p.0))?;
        self.pictures[at].clone()
    }
}

/// How many steps `release` has: one per headline, or one plain page.
fn steps(release: &Release) -> usize {
    release.headlines().len().max(1)
}

/// `title` inside a sentence: "Better dragging" is "better dragging", "PDF" stays.
fn inside(title: &str) -> String {
    let mut c = title.chars();
    match (c.next(), c.clone().next()) {
        (Some(a), Some(b)) if !b.is_uppercase() => a.to_lowercase().chain(c).collect(),
        _ => title.into(),
    }
}

/// Which version was used before this start: the one whose notes were seen, else the one an update
/// started from whose window never opened, else the one that `ran`. Versions before 0.2.0 noted none
/// of these but left recent projects or settings (`used`): those are an empty one. None on a new install.
pub(super) fn last_ran(p: &prefs::Prefs, ran: Option<&str>, used: bool) -> Option<String> {
    let seen = Some(p.notes_seen.clone()).filter(|v| !v.is_empty());
    seen.or_else(|| p.notes_from.clone()).or_else(|| ran.map(|v| v.trim().to_string())).or_else(|| used.then(String::new))
}

impl Shell {
    /// On the first frame, before the version that ran last is forgotten: whether to show the notes
    /// by themselves. Never on a new install, nor in a run nobody watches.
    pub(super) fn whats_new_after_update(&mut self) {
        if updates::quiet() {
            return;
        }
        let ran = updates::version_file().and_then(|f| std::fs::read_to_string(f).ok());
        let last = last_ran(&prefs::get(), ran.as_deref(), self.home.used);
        self.set_up_after_start(last.is_none());
        self.whats_new_due(release_notes::all(), last.as_deref(), &crate::version_label());
    }

    /// Show the notes of `version` once nothing is in the way, if `last` ran before it and there are any to show.
    fn whats_new_due(&mut self, all: &'static [Release], last: Option<&str>, version: &str) {
        // Kept now: the window may not open in this run, and once it does `notes_seen` is this version.
        if let Some(last) = last.filter(|l| release_notes::updated(all, l, version))
            && prefs::get().notes_from.as_deref() != Some(last)
            && let Err(e) = prefs::set_notes_from(last)
        {
            self.messages.push(e);
        }
        self.whats_new.due = last.and_then(|last| release_notes::to_show(all, last, version));
        if self.whats_new.due.is_none() {
            self.whats_new_seen(version);
        }
    }

    fn whats_new_seen(&mut self, version: &str) {
        let Some((release, _)) = release_notes::for_version(version) else { return };
        if prefs::get().notes_seen != release.version && let Err(e) = prefs::set_notes_seen(&release.version) {
            self.messages.push(e);
        }
    }

    /// Help > Release Notes and the card on Home: the notes of this version from the start.
    pub(super) fn whats_new_show(&mut self) {
        self.whats_new.open = release_notes::for_version(&crate::version_label()).map(|(r, _)| (r, 0));
    }

    /// Each frame, before the keys go to the document.
    pub(super) fn whats_new_window(&mut self, ctx: &egui::Context) {
        if self.rec.waits() || self.altium.asks() || self.set_up.open.is_some() {
            return;
        }
        if self.whats_new.due.is_some() && self.rec.started && !self.job_running() {
            self.whats_new.open = self.whats_new.due.take().map(|r| (r, 0));
            // The window says it.
            self.updates.cards.updated = None;
            self.whats_new_seen(&crate::version_label());
        }
        let Some((release, step)) = self.whats_new.open else { return };
        let (heads, steps) = (release.headlines(), steps(release));
        let picture = heads.get(step).and_then(|i| self.whats_new.picture(ctx, i));
        let (plain, last) = (heads.is_empty(), step + 1 == steps);
        let (title, subtitle, size) = match plain {
            true => ("What's New".into(), format!("Version {}, {}", release.version, inside(&release.title)), Size::Edge(760, 460)),
            false => (format!("What's New in {}", release.version), String::new(), Size::Edge(1000, 680)),
        };
        let key = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let (mut next, mut back, mut close) = (key(Key::ArrowRight), key(Key::ArrowLeft), false);
        let mut go = None;
        let shown = Popup { id: "whats_new", title: &title, subtitle: &subtitle, size }.show_blocking(ctx, |ui, part| match part {
            Part::Body => match heads.get(step) {
                Some(item) => headline(ui, item, picture.as_ref()),
                None => _ = Frame::NONE.inner_margin(Margin::symmetric(28, 18)).show(ui, |ui| {
                    if plain {
                        release.items.iter().for_each(|i| entry(ui, i));
                    }
                }),
            },
            Part::Buttons => {
                let label = if last { if plain { "Close".into() } else { "Done".into() } } else { "Next".to_string() };
                if main_button(ui, &label, true).clicked() {
                    if last { close = true } else { next = true }
                }
                back |= step > 0 && button(ui, "Back").clicked();
                if !last {
                    close |= button(ui, "Skip").clicked();
                }
            }
            Part::Status if plain => {}
            Part::Status => go = dots(ui, step, steps),
        });
        close |= shown.close || (shown.enter && last);
        next |= shown.enter;
        let to = go.unwrap_or(if next && !last { step + 1 } else if back { step.saturating_sub(1) } else { step });
        self.whats_new.open = (!close).then_some((release, to));
        if close || to != step {
            ctx.request_repaint();
        }
    }

    /// What's new in the running version, or every release after "All release notes".
    pub(super) fn home_news(&mut self, ui: &mut Ui, w: f32) -> Option<Act> {
        let t = solidcraft_theme::Tokens::get();
        let version = crate::version_label();
        let Some((release, exact)) = release_notes::for_version(&version) else {
            heading(ui, "What's new");
            ui.label(RichText::new("No release notes are bundled with this build.").color(t.file_dim));
            return None;
        };
        let all = self.home.all_notes;
        heading(ui, &if all { "Release notes".to_string() } else { format!("What's new in Version {}", release.version) });
        let picture = release.headlines().first().filter(|_| !all).and_then(|i| self.whats_new.picture(ui.ctx(), i));
        let mut act = None;
        Frame::new().fill(t.file_surface).stroke(Stroke::new(1.0, t.file_border)).corner_radius(8.0).show(ui, |ui| {
            ui.set_width(w - 2.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(p) = &picture {
                // The middle of it, as a strip.
                let (h, part) = (146.0, 146.0 * SHAPE / w / 2.0);
                let uv = Rect::from_min_max(pos2(0.0, 0.5 - part.min(0.5)), pos2(1.0, 0.5 + part.min(0.5)));
                ui.add(egui::Image::new((p.id(), vec2(w - 2.0, h))).uv(uv).corner_radius(egui::CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 }));
            }
            Frame::NONE.inner_margin(Margin { left: 20, right: 16, top: 14, bottom: 14 }).show(ui, |ui| {
                if all {
                    every_release(ui);
                } else {
                    act = card(ui, release);
                }
                if !exact && !all {
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("This is development build {version}; these are the notes for the newest release.")).size(11.5).color(t.file_dim));
                }
                if all && ui.link("Show only this version").clicked() {
                    act = Some(Act::Notes);
                }
            });
        });
        act
    }
}

/// A step: its picture in a frame, the title and the full text.
fn headline(ui: &mut Ui, item: &Item, picture: Option<&TextureHandle>) {
    let t = solidcraft_theme::Tokens::get();
    let w = ui.available_width();
    if let (Some(p), Some((_, about))) = (picture, &item.picture) {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Smaller than the window and in a frame: a picture of a window is not one to click in.
        let (band, _) = ui.allocate_exact_size(vec2(w, w / SHAPE), Sense::hover());
        let r = Rect::from_center_size(band.center(), band.size() * 0.9);
        ui.painter().rect_filled(band, 0.0, t.file_background);
        ui.put(r, egui::Image::new((p.id(), r.size())).corner_radius(ROUND).alt_text(about));
        ui.painter().rect_stroke(r, ROUND, Stroke::new(1.0, t.text_dim), egui::StrokeKind::Outside);
        ui.advance_cursor_after_rect(band);
    }
    Frame::NONE.inner_margin(Margin { left: 28, right: 28, top: 16, bottom: 12 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.label(RichText::new(&item.title).size(24.0).color(t.text));
        ui.label(RichText::new(item.headline.as_deref().unwrap_or_default()).size(15.0).color(COPPER));
        ui.add(Label::new(RichText::new(&item.about).size(15.0).color(t.text)).wrap());
    });
}

/// A title and its text, which is never cut short.
fn entry(ui: &mut Ui, item: &Item) {
    let t = solidcraft_theme::Tokens::get();
    let (w, indent) = (ui.available_width(), 14.0);
    let head = wrapped(ui, &item.title, 14.5, t.text, w - indent, 2);
    let body = wrapped(ui, &item.about, 13.0, t.text_dim, w - indent, usize::MAX);
    let (r, _) = ui.allocate_exact_size(vec2(w, head.size().y + 3.0 + body.size().y + 6.0), Sense::hover());
    let edge = Rect::from_min_size(r.min + vec2(0.0, 2.0), vec2(3.0, r.height() - 6.0));
    ui.painter().rect_filled(edge, 1.5, COPPER);
    let below = head.size().y + 3.0;
    ui.painter().galley(r.min + vec2(indent, 0.0), head, t.text);
    ui.painter().galley(r.min + vec2(indent, below), body, t.text_dim);
}

/// The steps as dots, the current one wide. Returns the one clicked.
fn dots(ui: &mut Ui, step: usize, steps: usize) -> Option<usize> {
    let t = solidcraft_theme::Tokens::get();
    let mut go = None;
    ui.spacing_mut().item_spacing.x = 2.0;
    for i in 0..steps {
        let w = if i == step { 22.0 } else { 8.0 };
        let (r, resp) = ui.allocate_exact_size(vec2(w + 6.0, 20.0), Sense::click());
        let ink = if i == step { t.accent } else { t.text_dim.gamma_multiply(0.6) };
        ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(w, 8.0)), 4.0, ink);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            go = Some(i);
        }
    }
    ui.add_space(8.0);
    ui.label(format!("{} of {steps}", step + 1));
    go
}

/// The card: what the release is about, and the way to the rest.
fn card(ui: &mut Ui, release: &Release) -> Option<Act> {
    let t = solidcraft_theme::Tokens::get();
    let mut act = None;
    let (heads, n) = (release.headlines(), release.items.len());
    let more = |shown: usize| if n > shown { format!(" and {} more", n - shown) } else { String::new() };
    if heads.is_empty() {
        ui.label(RichText::new(&release.title).size(15.0).color(COPPER));
        ui.add_space(8.0);
        for i in release.items.iter().take(FEW) {
            let title = wrapped(ui, &i.title, 13.5, t.text, ui.available_width() - 24.0, 2);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), title.size().y + 7.0), Sense::hover());
            let tick = [(0.0, 9.0), (4.0, 13.0), (12.0, 4.0)].map(|(x, y)| r.min + vec2(x, y));
            ui.painter().line(tick.into(), Stroke::new(1.8, t.agent_ok));
            ui.painter().galley(r.min + vec2(24.0, 0.0), title, t.text);
        }
        if n > FEW {
            ui.label(RichText::new(more(FEW).trim_start()).color(t.file_dim));
        }
    } else {
        ui.add(Label::new(RichText::new(&release.title).size(19.0).color(t.text)).wrap());
        ui.add_space(5.0);
        let names: Vec<String> = heads.iter().take(2).enumerate().map(|(i, h)| if i == 0 { h.title.clone() } else { inside(&h.title) }).collect();
        ui.add(Label::new(RichText::new(format!("{}{}", names.join(", "), more(names.len()))).size(13.0).color(t.file_dim)).wrap());
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        if if heads.is_empty() { ui.link("See the notes").clicked() } else { main_button(ui, "See What's New", true).clicked() } {
            act = Some(Act::News);
        }
        if ui.link("All release notes").clicked() {
            act = Some(Act::Notes);
        }
    });
    act
}

/// Every entry of every release, by topic.
fn every_release(ui: &mut Ui) {
    let t = solidcraft_theme::Tokens::get();
    for (n, release) in release_notes::all().iter().enumerate() {
        if n > 0 {
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(8.0);
        }
        ui.label(RichText::new(format!("Version {}", release.version)).size(13.5).strong().color(t.text));
        ui.label(RichText::new(format!("{}  ·  {}", release.title, release.date)).size(12.0).color(COPPER));
        for (topic, items) in release.groups() {
            ui.add_space(8.0);
            ui.label(RichText::new(topic).size(12.0).strong().color(t.file_dim));
            ui.add_space(4.0);
            items.iter().for_each(|i| entry(ui, i));
        }
        ui.add_space(8.0);
    }
}

#[cfg(test)]
#[path = "whats_new_tests.rs"]
mod tests;
