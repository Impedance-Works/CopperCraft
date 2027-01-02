//! What Preferences > General (#841) and the card over the work area (`updates/card.rs`, #929) show
//! about updates, and per system who looks for them and installs them. An automated or headless run
//! never looks, nor notes which version ran. Dev: `COPPERCRAFT_UPDATES=<who>,<state>,<channel>,<version>`
//! shows a state, as if just asked for, without an update to have it: itself, system, system-no-source
//! or never; unchecked, checking, current, downloading, downloading-unknown, ready, offered, installing,
//! installed, not-installed, failed or updated; staging or main; beta or release. `system-manual` is a
//! Linux copy that cannot install by itself.

use super::Shell;
use coppercraft_update::{Channel, State};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[cfg_attr(target_os = "macos", path = "updates/mac.rs")]
#[cfg_attr(windows, path = "updates/windows.rs")]
#[cfg_attr(not(any(target_os = "macos", windows)), path = "updates/linux.rs")]
mod platform;
mod card;

/// What installs an update where the system does it.
pub(super) const UPGRADE: &str = "sudo apt update && sudo apt install coppercraft";

#[derive(Default)]
pub struct Updates {
    platform: platform::Platform,
    started: bool,
    pub(super) cards: card::Cards,
    /// Shown in place of the real state, in tests and pictures.
    pub(super) forced: Option<View>,
}

/// Who installs updates of this copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Nobody, and why.
    Never(&'static str),
    /// CopperCraft, from the channel followed; `built` is the one it came from.
    Itself { built: Channel, followed: Channel },
    /// The system, from this channel, or from none when its software source is gone.
    System(Option<Channel>),
}

#[derive(Clone, Debug)]
pub struct View {
    pub kind: Kind,
    /// This copy's version, saying when it is a beta.
    pub version: String,
    pub beta: bool,
    /// "Built 31 December 2026, 9:05 pm".
    pub built: Option<String>,
    pub state: State,
    /// When a check last succeeded, if that is known.
    pub checked: Option<SystemTime>,
    /// Linux: the Update button can install what is offered.
    pub installs: bool,
}

impl Shell {
    /// Once a frame.
    pub(super) fn updates_frame(&mut self, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.updates.started, true) {
            self.whats_new_after_update();
            if let Ok(names) = std::env::var("COPPERCRAFT_UPDATES") {
                self.updates.show(&names);
            } else if !quiet() && Channel::built().is_some() {
                // Told by the build, since two betas can have one version.
                let changed = version_file().is_some_and(|f| updated(&f, crate::version::identity()));
                self.updates.cards.updated = changed.then(|| crate::version::label().into());
                self.platform_start(ctx);
            }
        }
        self.platform_frame(ctx);
    }

    /// Help > Check for Updates, Check Now and Try Again: the card tells what comes of it.
    pub(super) fn check_for_updates(&mut self) {
        if let Kind::Never(why) = self.update_view().kind {
            return self.messages.push(why.into());
        }
        let ctx = self.jobs.ctx().clone();
        if self.updates.forced.is_none() {
            if quiet() {
                return;
            }
            self.look_for_updates(&ctx);
        }
        self.updates.cards.ask();
        ctx.request_repaint();
    }

    /// Linux: install what is offered. Elsewhere the updaters see to that without being asked.
    pub(super) fn install_offered(&mut self, ctx: &egui::Context) {
        #[cfg(not(any(target_os = "macos", windows)))]
        self.platform_install(ctx);
        #[cfg(any(target_os = "macos", windows))]
        let _ = ctx;
    }

    pub(super) fn update_view(&self) -> View {
        if let Some(view) = &self.updates.forced {
            return view.clone();
        }
        let kind = if Channel::built().is_none() { Kind::Never("This is a development build. It does not update itself.") } else { self.update_kind() };
        let (state, checked) = self.update_state();
        #[cfg(not(any(target_os = "macos", windows)))]
        let installs = self.updates.platform.installs;
        #[cfg(any(target_os = "macos", windows))]
        let installs = false;
        let beta = Channel::built() == Some(Channel::Staging);
        View { kind, version: crate::version::label().into(), beta, built: crate::version::built_line(), state, checked, installs }
    }
}

impl Updates {
    /// Show what the dev setting names.
    pub(super) fn show(&mut self, names: &str) {
        self.forced = forced(names);
        let Some(view) = self.forced.as_ref().filter(|v| !matches!(v.kind, Kind::Never(_))) else { return };
        match names.split(',').nth(1) {
            Some("updated") => self.cards.updated = Some(view.version.clone()),
            Some("unchecked") => {}
            _ => self.cards.ask(),
        }
    }
}

/// Whether this run leaves updates alone.
pub(super) fn quiet() -> bool {
    super::dialog::automated() || crate::splash::headless()
}

/// Which version ran last, beside the other small notes the app keeps.
pub(super) fn version_file() -> Option<PathBuf> {
    eframe::storage_dir("Coppercraft").map(|d| d.join("version.txt"))
}

/// Whether another build than `build` ran before it; from now on `file` names this one. Not on a
/// first start, or when the note cannot be kept: it would be said at every start.
fn updated(file: &Path, build: &str) -> bool {
    let before = match std::fs::read_to_string(file) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return false,
    };
    if before.as_deref().map(str::trim) == Some(build) {
        return false;
    }
    let kept = file.parent().is_some_and(|dir| std::fs::create_dir_all(dir).and_then(|()| std::fs::write(file, build)).is_ok());
    kept && before.is_some()
}

/// How much of a download is here: "31 of 74 MB", or "31 MB so far" when nobody says of how many.
pub(super) fn amount(received: u64, total: Option<u64>) -> Option<String> {
    let mb = |bytes: u64| bytes / 1_000_000;
    match total.filter(|&t| t >= received) {
        Some(total) => Some(format!("{} of {} MB", mb(received), mb(total + 500_000).max(1))),
        None => (received > 0).then(|| format!("{} MB so far", mb(received))),
    }
}

/// The state of a check that also downloads what it finds: the step it names is the version.
#[cfg(any(windows, test))]
fn fetching(p: super::jobs::Progress) -> State {
    if p.step.is_empty() {
        return State::Checking;
    }
    State::Downloading { version: p.step, received: p.done as u64, total: (p.total > 0).then_some(p.total as u64) }
}

/// The view the dev setting names.
pub(super) fn forced(names: &str) -> Option<View> {
    let mut names = names.split(',');
    let (who, state, channel, beta) = (names.next()?, names.next()?, Channel::from_id(names.next()?)?, names.next()? == "beta");
    let newer = if channel == Channel::Staging { "0.3.0+2026.12.30.624945" } else { "0.1.3" };
    let (state, days) = match state {
        "unchecked" => (State::Unchecked, None),
        "checking" => (State::Checking, Some(0)),
        "current" | "updated" => (State::Current, Some(0)),
        "downloading" => (State::Downloading { version: newer.into(), received: 31_400_000, total: Some(74_200_000) }, Some(0)),
        "downloading-unknown" => (State::Downloading { version: newer.into(), received: 31_400_000, total: None }, Some(0)),
        "ready" => (State::Ready(newer.into()), Some(0)),
        "offered" => (State::Offered(newer.into()), Some(0)),
        "installing" => (State::Installing(newer.into()), Some(0)),
        "installed" => (State::Installed(newer.into()), Some(0)),
        "not-installed" => (State::NotInstalled { version: newer.into(), why: "another program is installing software, so try again when it has finished".into() }, Some(0)),
        "failed" => (State::Failed("no connection".into()), Some(1)),
        _ => return None,
    };
    let kind = match who {
        "itself" => Kind::Itself { built: channel, followed: channel },
        "system" | "system-manual" => Kind::System(Some(channel)),
        "system-no-source" => Kind::System(None),
        "never" => Kind::Never("This is a development build. It does not update itself."),
        _ => return None,
    };
    let checked = days.filter(|_| !who.starts_with("system")).map(|d| SystemTime::now() - Duration::from_secs(d * 86400));
    let (version, built) = if beta { ("0.3.0 beta", "Built 30 December 2026, 6:12 pm") } else { ("0.1.2", "Built 2 December 2026, 10:30 am") };
    Some(View { kind, version: version.into(), beta, built: Some(built.into()), state, checked, installs: who == "system" })
}
