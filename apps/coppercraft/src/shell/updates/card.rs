//! The one card about updates, at the bottom right of the work area (#929). What nobody asked for is
//! only said when there is something to know: a download, an update that waits, a new version that runs.

use super::super::dialog::{bar, button, main_button};
use super::super::{Shell, recovery::After};
use super::{Kind, UPGRADE, View, amount};
use coppercraft_update::State;
use egui::{Align, Layout, Rect, RichText, vec2};
use std::time::{Duration, Instant};

const WIDTH: f32 = 330.0;
const MARGIN: f32 = 14.0;
/// How long "up to date" stays.
const GLANCE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Card {
    Checking,
    Current,
    Downloading { version: String, received: u64, total: Option<u64> },
    Ready(String),
    Offered(String),
    Installing(String),
    Installed(String),
    NotInstalled { version: String, why: String },
    Updated(String),
    Failed(String),
}

/// Which card shows: what was asked, answered and closed.
#[derive(Default)]
pub struct Cards {
    /// Somebody waits for what a check says.
    asked: bool,
    /// What it said when there is no update, and since when that shows.
    answer: Option<(Card, Instant)>,
    /// The version put off until the next start, and the one whose download goes on unseen.
    later: Option<String>,
    unseen: Option<String>,
    /// This version, on its first start in place of another.
    pub updated: Option<String>,
}

impl Cards {
    pub fn ask(&mut self) {
        *self = Self { asked: true, ..Self::default() };
    }

    /// The card to show now, if any.
    pub fn next(&mut self, state: &State, now: Instant) -> Option<Card> {
        match state {
            State::Unchecked | State::Checking => {}
            State::Current | State::Failed(_) if self.asked => {
                let card = if let State::Failed(why) = state { Card::Failed(why.clone()) } else { Card::Current };
                self.answer = Some((card, now));
            }
            // A later check that nobody asked for went well.
            State::Current => _ = self.answer.take_if(|(card, _)| matches!(card, Card::Failed(_))),
            State::Failed(_) => {}
            State::Downloading { .. } | State::Ready(_) | State::Offered(_) | State::Installed(_) | State::NotInstalled { .. } => self.answer = None,
            // It was asked for, so it is said, also about a version that was put off.
            State::Installing(_) => (self.answer, self.updated, self.later) = (None, None, None),
        }
        self.answer.take_if(|(card, since)| *card == Card::Current && now.duration_since(*since) >= GLANCE);
        if matches!(state, State::Unchecked | State::Checking) {
            if self.asked {
                return Some(Card::Checking);
            }
        } else {
            self.asked = false;
        }
        let waiting = match state {
            State::Ready(v) => Some((v, Card::Ready(v.clone()))),
            State::Offered(v) => Some((v, Card::Offered(v.clone()))),
            State::Installed(v) => Some((v, Card::Installed(v.clone()))),
            State::NotInstalled { version, why } => Some((version, Card::NotInstalled { version: version.clone(), why: why.clone() })),
            _ => None,
        };
        if let Some((_, card)) = waiting.filter(|(v, _)| self.later.as_ref() != Some(v)) {
            // It says more than which version runs now.
            self.updated = None;
            return Some(card);
        }
        if let Some((card, _)) = &self.answer {
            return Some(card.clone());
        }
        if let Some(version) = &self.updated {
            return Some(Card::Updated(version.clone()));
        }
        match state {
            State::Downloading { version, received, total } if self.unseen.as_ref() != Some(version) => {
                Some(Card::Downloading { version: version.clone(), received: *received, total: *total })
            }
            State::Installing(version) if self.unseen.as_ref() != Some(version) => Some(Card::Installing(version.clone())),
            _ => None,
        }
    }

    /// How long the card shown stays when nothing else happens.
    fn left(&self, now: Instant) -> Option<Duration> {
        self.answer.as_ref().filter(|(card, _)| *card == Card::Current).map(|(_, since)| GLANCE.saturating_sub(now.duration_since(*since)))
    }

    /// The cross, or Later.
    pub fn close(&mut self, card: &Card) {
        match card {
            Card::Checking => self.asked = false,
            Card::Current | Card::Failed(_) => self.answer = None,
            // That it is ready is still said.
            Card::Downloading { version, .. } | Card::Installing(version) => self.unseen = Some(version.clone()),
            Card::Ready(version) | Card::Offered(version) | Card::Installed(version) | Card::NotInstalled { version, .. } => self.later = Some(version.clone()),
            Card::Updated(_) => self.updated = None,
        }
    }
}

/// What was pressed on a card.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Close,
    Restart,
    Install,
    Again,
    News,
    Copy,
}

impl Shell {
    /// Draw the card, if there is one, over the bottom right of `area`.
    pub(in super::super) fn update_card(&mut self, ctx: &egui::Context, area: Rect) {
        let view = self.update_view();
        let (state, now) = (told(&view), Instant::now());
        let cards = &mut self.updates.cards;
        let Some(card) = cards.next(&state, now) else { return };
        if let Some(left) = cards.left(now) {
            ctx.request_repaint_after(left);
        }
        let Some(act) = draw(ctx, area, &card, &view, view.installs) else { return };
        ctx.request_repaint();
        match act {
            Act::Close => cards.close(&card),
            Act::Restart => self.guard(After::Restart),
            Act::Install => self.install_offered(ctx),
            Act::Again => self.check_for_updates(),
            Act::News => {
                cards.close(&card);
                self.dispatch("help.release_notes");
            }
            Act::Copy => ctx.copy_text(UPGRADE.into()),
        }
    }
}

/// The state the cards go by: a copy that nobody updates has no news, and without a software source apt
/// has nothing to compare with.
fn told(view: &View) -> State {
    match (view.kind, &view.state) {
        (Kind::Never(_), _) => State::Current,
        (Kind::System(None), State::Current | State::Offered(_)) => State::Failed("the CopperCraft software source is not on this computer. Preferences > General shows how to add it".into()),
        (_, state) => state.clone(),
    }
}

fn title(card: &Card) -> String {
    let named = |version: &String| crate::version::offered(version).0;
    match card {
        Card::Checking => "Checking for updates".into(),
        Card::Current => "CopperCraft is up to date".into(),
        Card::Downloading { version, .. } => format!("Downloading {}", named(version)),
        Card::Ready(version) => format!("{} is ready", named(version)),
        Card::Offered(version) => format!("{} is available", named(version)),
        Card::Installing(version) => format!("Installing {}", named(version)),
        Card::Installed(version) => format!("{} is installed", named(version)),
        Card::NotInstalled { version, .. } => format!("Could not install {}", named(version)),
        Card::Updated(version) => format!("Updated to {version}"),
        Card::Failed(_) => "Could not check for updates".into(),
    }
}

/// The text under the title; `view` is of the copy that runs.
fn body(card: &Card, view: &View, installs: bool) -> String {
    let built = match card {
        // Two betas can have one version, so say when this one was built.
        Card::Updated(_) => return view.built.clone().filter(|_| view.beta).unwrap_or_default(),
        Card::Downloading { version, .. } | Card::Ready(version) | Card::Offered(version) | Card::Installing(version) | Card::Installed(version) => crate::version::offered(version).1,
        Card::NotInstalled { version, .. } => crate::version::offered(version).1,
        _ => None,
    };
    let text = match card {
        Card::Checking | Card::Updated(_) => String::new(),
        Card::Current => view.version.clone(),
        Card::Downloading { received, total, .. } => amount(*received, *total).map(|a| a + ". ").unwrap_or_default() + "You can keep working.",
        Card::Ready(_) => "It installs when you quit. You are asked about unsaved work first.".into(),
        Card::Offered(_) if installs => "It asks for your password. You can keep working.".into(),
        Card::Offered(_) => "Your software updater installs it, or run:".into(),
        Card::Installing(_) => "You can keep working.".into(),
        Card::Installed(_) => "Restart to use it.".into(),
        Card::NotInstalled { why, .. } => sentence(why) + " You can also run:",
        Card::Failed(why) => sentence(why),
    };
    built.map(|at| format!("Built {at}. {text}")).unwrap_or(text)
}

fn sentence(text: &str) -> String {
    let text = text.trim_end_matches('.');
    let mut letters = text.chars();
    letters.next().map(|first| format!("{}{}.", first.to_uppercase(), letters.as_str())).unwrap_or_default()
}

fn draw(ctx: &egui::Context, area: Rect, card: &Card, view: &View, installs: bool) -> Option<Act> {
    let t = solidcraft_theme::Tokens::get();
    let mut act = None;
    // A card of its own per kind, so that each is measured before it is first seen. Over everything, also
    // over Preferences, whose Check Now it answers.
    let id = egui::Id::unique(("update card", std::mem::discriminant(card)));
    let place = egui::Area::new(id).order(egui::Order::Tooltip).pivot(egui::Align2::RIGHT_BOTTOM).fixed_pos(area.right_bottom() - vec2(MARGIN, MARGIN)).fade_in(false);
    place.show(ctx, |ui| {
        super::super::dialog::frame().corner_radius(6).inner_margin(MARGIN).show(ui, |ui| {
            // The frame's line is outside its margin.
            ui.set_width(WIDTH - 2.0 * MARGIN - 2.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(title(card)).font(super::super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cross = egui::Button::new(RichText::new("\u{d7}").size(18.0).color(t.text_dim)).frame(false);
                    if ui.add(cross).on_hover_text("Close").clicked() {
                        act = Some(Act::Close);
                    }
                });
            });
            let text = body(card, view, installs);
            if !text.is_empty() {
                ui.add(egui::Label::new(RichText::new(text).size(t.font_label).color(t.text_dim)).selectable(false).wrap());
            }
            match card {
                Card::Checking | Card::Installing(_) => progress(ui, None),
                Card::Downloading { received, total, .. } => progress(ui, total.filter(|t| t >= received).map(|t| *received as f32 / t.max(1) as f32)),
                Card::Offered(_) if installs => {}
                Card::Offered(_) | Card::NotInstalled { .. } => _ = ui.add(egui::Label::new(RichText::new(UPGRADE).monospace().size(t.font_small).color(t.text)).wrap()),
                _ => {}
            }
            act = act.or(buttons(ui, card, installs));
        });
    });
    act
}

fn progress(ui: &mut egui::Ui, fraction: Option<f32>) {
    ui.add_space(6.0);
    bar(ui, 4.0, fraction);
}

fn buttons(ui: &mut egui::Ui, card: &Card, installs: bool) -> Option<Act> {
    let (main, label, act) = match card {
        Card::Checking | Card::Current | Card::Downloading { .. } | Card::Installing(_) => return None,
        Card::Installed(_) => (true, "Restart", Act::Restart),
        Card::Offered(_) if installs => (true, "Update", Act::Install),
        Card::Ready(_) => (true, "Restart to Update", Act::Restart),
        Card::Offered(_) | Card::NotInstalled { .. } => (false, "Copy Command", Act::Copy),
        Card::Updated(_) => (false, "What's New", Act::News),
        Card::Failed(_) => (false, "Try Again", Act::Again),
    };
    ui.add_space(8.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let pressed = if main { main_button(ui, label, true) } else { button(ui, label) }.clicked();
        let later = main && button(ui, "Later").clicked();
        if later { Some(Act::Close) } else { pressed.then_some(act) }
    })
    .inner
}

#[cfg(test)]
mod tests;
