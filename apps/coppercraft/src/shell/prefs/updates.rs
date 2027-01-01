//! Preferences > General > Updates: the channel, this version, and what is known about a newer one.
//! The channel is a setting like the others, used from OK or Apply on.

use super::super::Shell;
use super::super::dialog::{button, either_or, main_button};
use super::super::recovery::After;
use super::super::updates::{Kind, UPGRADE, View, amount};
use super::Prefs;
use crate::version::offered_full;
use coppercraft_update::{Channel, State};
use egui::{Align, Label, Layout, RichText, vec2};
use std::time::SystemTime;

/// The labels' column, on all of the page.
pub const LABELS: f32 = 116.0;
const SOURCE: &str = "/etc/apt/sources.list.d/coppercraft.sources";

/// What the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Check,
    Restart,
    Install,
}

impl Shell {
    pub(super) fn updates_section(&mut self, ui: &mut egui::Ui, p: &mut Prefs) {
        let view = self.update_view();
        let act = section(ui, &view, &mut p.update_channel);
        match act {
            Some(Act::Check) => self.check_for_updates(),
            Some(Act::Restart) => self.guard(After::Restart),
            Some(Act::Install) => {
                let ctx = ui.ctx().clone();
                self.install_offered(&ctx);
            }
            None => {}
        }
    }
}

fn section(ui: &mut egui::Ui, view: &View, chosen: &mut Option<Channel>) -> Option<Act> {
    let t = solidcraft_theme::Tokens::get();
    let beta = view.beta;
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);
    ui.label(RichText::new("Updates").size(t.font_heading).strong());
    ui.add_space(4.0);
    // The channel looked at, and whether it is only chosen and not used yet.
    let (channel, waits) = match view.kind {
        Kind::Never(why) => {
            row(ui, "This version", |ui| {
                this_version(ui, view);
                note(ui, why);
            });
            return None;
        }
        Kind::Itself { built, followed } => {
            let mut channel = chosen.unwrap_or(built);
            row(ui, "Channel", |ui| {
                if either_or(ui, &mut channel, &[(Channel::Staging, "Staging"), (Channel::Main, "Main")]) {
                    *chosen = Some(channel);
                }
                note(ui, about(channel, beta));
            });
            (channel, channel != followed)
        }
        Kind::System(Some(channel)) => {
            row(ui, "Channel", |ui| {
                value(ui, name(channel));
                note(ui, &format!("{} This follows the software source on this computer.", about(channel, beta)));
            });
            (channel, false)
        }
        Kind::System(None) => {
            row(ui, "Channel", |ui| {
                value(ui, "None");
                note(ui, "The CopperCraft software source is not on this computer, so your system finds no updates.");
                copy(ui, "Copy Command to Add It", format!("sudo cp /usr/share/coppercraft/apt.sources {SOURCE} && {UPGRADE}"));
            });
            row(ui, "This version", |ui| this_version(ui, view));
            return None;
        }
    };
    row(ui, "This version", |ui| this_version(ui, view));
    row(ui, "Status", |ui| {
        if waits {
            line(ui, t.form_dim, &format!("Looks for updates on {} after OK or Apply.", name(channel)), |_| None)
        } else {
            status(ui, view, channel, beta)
        }
    })
}

/// The version that runs, and under it when it was built.
fn this_version(ui: &mut egui::Ui, view: &View) {
    value(ui, &view.version);
    if let Some(built) = &view.built {
        note(ui, built);
    }
}

/// The status line, its button, and what happens next.
fn status(ui: &mut egui::Ui, view: &View, channel: Channel, beta: bool) -> Option<Act> {
    let t = solidcraft_theme::Tokens::get();
    let system = matches!(view.kind, Kind::System(_));
    let last = view.checked.map(|c| format!(" Last checked {}.", when(c, &jiff::ZonedDateTime::now()))).unwrap_or_default();
    let (colour, text) = match &view.state {
        State::Unchecked => (t.form_dim, "Not checked yet.".into()),
        State::Checking => (t.form_dim, "Checking for updates.".into()),
        State::Current if beta && channel == Channel::Main => (t.warning, "Waiting for the next release.".into()),
        State::Current => (t.form_success, format!("Up to date.{last}")),
        State::Downloading { version, received, total } => {
            let so_far = amount(*received, *total).map(|a| format!(": {a}")).unwrap_or_default();
            (t.accent, format!("Downloading {}{so_far}.", offered_full(version)))
        }
        State::Ready(version) => (t.accent, subject(version, "is ready")),
        State::Offered(version) => (t.accent, subject(version, "is available")),
        State::Installing(version) => (t.accent, format!("Installing {}.", offered_full(version))),
        State::Installed(version) => (t.accent, subject(version, "is installed")),
        State::NotInstalled { version, why } => (t.warning, format!("Could not install {}: {}.", offered_full(version), why.trim_end_matches('.'))),
        State::Failed(why) => (t.form_dim, format!("Could not check: {}.{last}", why.trim_end_matches('.'))),
    };
    let act = line(ui, colour, &text, |ui| match view.state {
        State::Ready(_) => main_button(ui, "Restart to Update", true).clicked().then_some(Act::Restart),
        State::Installed(_) => main_button(ui, "Restart", true).clicked().then_some(Act::Restart),
        State::Offered(_) if view.installs => main_button(ui, "Update", true).clicked().then_some(Act::Install),
        State::NotInstalled { .. } => button(ui, "Try Again").clicked().then_some(Act::Install),
        State::Checking | State::Downloading { .. } | State::Installing(_) => None,
        _ => button(ui, "Check Now").clicked().then_some(Act::Check),
    });
    match &view.state {
        State::Downloading { .. } => note(ui, "You can keep working. It installs when you quit."),
        State::Ready(_) => note(ui, "It installs when you quit. You are asked about unsaved work first."),
        State::Installing(_) => note(ui, "You can keep working."),
        State::Installed(_) => note(ui, "Restart to use it."),
        State::Offered(_) if view.installs => note(ui, "It asks for your password. You can keep working."),
        State::Offered(_) if system => {
            note(ui, "Your system's software updater installs it with your other updates, or run:");
            command(ui);
        }
        State::NotInstalled { .. } => {
            note(ui, "You can also run:");
            command(ui);
        }
        _ if system => note(ui, "It checks when it starts and every hour. Your system's software updater installs updates too."),
        _ => note(ui, "It checks when it starts and every hour."),
    }
    if system {
        let to = if channel == Channel::Main { Channel::Staging } else { Channel::Main };
        let command = format!("sudo sed -i -E '{}' {SOURCE} && {UPGRADE}", switch(channel, to));
        copy(ui, &format!("Copy Command to Switch to {}", name(to)), command);
    }
    act
}

/// A sentence about an offered version: "0.3.0 beta, built 31 December, 9:05 pm, is ready."
fn subject(version: &str, says: &str) -> String {
    let what = offered_full(version);
    let comma = if what.contains(", built ") { "," } else { "" };
    format!("{what}{comma} {says}.")
}

fn command(ui: &mut egui::Ui) {
    let t = solidcraft_theme::Tokens::get();
    ui.add(Label::new(RichText::new(UPGRADE).monospace().size(t.font_small).color(t.form_ink)).wrap());
}

/// The `sed -E` script that moves the source to another channel: the end of its Suites line, which is
/// `main/`, or for a source from before 0.2 `raw/branch/main/apt/main/`.
fn switch(from: Channel, to: Channel) -> String {
    format!(r"s,^(Suites: *(.*/)?){}(/?) *$,\1{}\3,", from.id(), to.id())
}

fn name(channel: Channel) -> &'static str {
    match channel {
        Channel::Staging => "Staging",
        Channel::Main => "Main",
    }
}

fn about(channel: Channel, beta: bool) -> &'static str {
    match channel {
        Channel::Staging => "Every change, as soon as it lands. Expect rough edges.",
        Channel::Main if beta => "Finished releases only. You keep this beta until a newer release is out.",
        Channel::Main => "Finished releases only.",
    }
}

/// The height of a row's first line, which its label is centred on: that of the buttons.
const LINE: f32 = 30.0;

fn row<R>(ui: &mut egui::Ui, label: &str, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let shown = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.allocate_ui_with_layout(vec2(LABELS, LINE), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_size(vec2(LABELS, LINE));
            ui.label(label);
        });
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width().clamp(200.0, 460.0));
            content(ui)
        })
        .inner
    });
    ui.add_space(2.0);
    shown.inner
}

/// A text that is a row's first line.
fn value(ui: &mut egui::Ui, text: &str) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), LINE), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(LINE);
        ui.label(text);
    });
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).color(solidcraft_theme::Tokens::get().form_dim).small()).wrap());
}

/// A coloured dot and a text, with an optional button at the right.
fn line(ui: &mut egui::Ui, colour: egui::Color32, text: &str, action: impl FnOnce(&mut egui::Ui) -> Option<Act>) -> Option<Act> {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), LINE), Layout::right_to_left(Align::Center), |ui| {
        let act = action(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, colour);
            ui.add(Label::new(text).wrap());
        });
        act
    })
    .inner
}

fn copy(ui: &mut egui::Ui, label: &str, command: String) {
    ui.add_space(4.0);
    if button(ui, label).on_hover_text(&command).clicked() {
        ui.ctx().copy_text(command);
    }
}

/// "today at 14:05".
fn when(at: SystemTime, now: &jiff::ZonedDateTime) -> String {
    let Ok(at) = jiff::Timestamp::try_from(at) else { return "at an unknown time".into() };
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let day = if at.date() == now.date() {
        "today".into()
    } else if now.date().yesterday().is_ok_and(|d| d == at.date()) {
        "yesterday".into()
    } else {
        at.strftime("on %-d %B").to_string()
    };
    format!("{day} at {}", at.strftime("%H:%M"))
}

#[cfg(test)]
mod tests;
