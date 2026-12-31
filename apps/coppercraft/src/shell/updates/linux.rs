//! Updates on Linux: check at start and every hour without rights, and install through apt as root,
//! after the password, when asked. The system's own updater installs the package too.

use super::super::{Shell, jobs::Job};
use super::Kind;
use coppercraft_update::{Channel, State, apt};
use egui::ViewportCommand;
use std::time::{Duration, Instant, SystemTime};

const EVERY: Duration = Duration::from_secs(3600);
/// Where the package puts the app. The running one's own path is gone once the package is replaced.
const APP: &str = "/usr/bin/coppercraft";

#[derive(Default)]
pub struct Platform {
    /// This copy looks by itself: a packaged one, in a run that a person opened.
    follows: bool,
    pub(super) installs: bool,
    job: Option<Job<Result<apt::Known, String>>>,
    /// Somebody waits for this check; the hourly ones say nothing until they are done.
    asked: bool,
    checked: Option<Instant>,
    reached: Option<SystemTime>,
    known: Option<Result<apt::Known, String>>,
    installing: Option<(String, Job<apt::Outcome>)>,
    /// How the last install ended.
    ended: Option<State>,
    /// Open the new version once this one has closed.
    reopen: bool,
}

impl Platform {
    fn check(&mut self, ctx: &egui::Context) {
        self.checked = Some(Instant::now());
        self.job.get_or_insert_with(|| Job::start("Checking for updates", ctx, |_| apt::look()));
    }

    fn installed(&self) -> bool {
        matches!(self.ended, Some(State::Installed(_)))
    }
}

impl Shell {
    pub(super) fn platform_start(&mut self, _ctx: &egui::Context) {
        let u = &mut self.updates.platform;
        u.follows = apt::packaged();
        u.installs = u.follows && apt::can_install();
    }

    /// Once a frame.
    pub(super) fn platform_frame(&mut self, ctx: &egui::Context) {
        let u = &mut self.updates.platform;
        if let Some(done) = u.job.as_mut().and_then(Job::poll_done) {
            u.job = None;
            u.asked = false;
            let known = done.and_then(|known| known);
            if known.is_ok() {
                u.reached = Some(SystemTime::now());
            }
            u.known = Some(known);
        }
        if let Some(done) = u.installing.as_mut().and_then(|(_, job)| job.poll_done())
            && let Some((version, _)) = u.installing.take()
        {
            u.ended = match done.unwrap_or_else(apt::Outcome::Failed) {
                apt::Outcome::Installed => Some(State::Installed(version)),
                apt::Outcome::Cancelled => None,
                apt::Outcome::Failed(why) => Some(State::NotInstalled { version, why }),
            };
        }
        // Once installed, the next version is for the next start.
        if u.follows && u.installing.is_none() && !u.installed() {
            let wait = u.checked.map_or(Duration::ZERO, |t| EVERY.saturating_sub(t.elapsed()));
            if wait.is_zero() {
                u.check(ctx);
            }
            ctx.request_repaint_after(if wait.is_zero() { EVERY } else { wait });
        }
    }

    pub(super) fn update_kind(&self) -> Kind {
        if std::env::var_os("APPIMAGE").is_some() && std::env::var_os("APPDIR").is_some_and(|d| std::env::current_exe().is_ok_and(|e| e.starts_with(d))) {
            return Kind::Never("The AppImage does not update itself. Download the new one from coppercraft.app and replace this file.");
        }
        if Channel::built().is_none() || !apt::packaged() {
            return Kind::Never("This copy does not update itself. Install the CopperCraft package to get updates.");
        }
        Kind::System(match &self.updates.platform.known {
            Some(Ok(known)) => known.channel,
            _ => apt::followed(),
        })
    }

    pub(super) fn update_state(&self) -> (State, Option<SystemTime>) {
        let u = &self.updates.platform;
        let state = match (&u.installing, &u.ended, &u.known) {
            (Some((version, _)), ..) => State::Installing(version.clone()),
            (None, Some(ended), _) => ended.clone(),
            (None, None, Some(Ok(known))) if !u.asked => known.state.clone(),
            _ if u.job.is_some() => State::Checking,
            (None, None, Some(Err(e))) => State::Failed(e.clone()),
            _ => State::Unchecked,
        };
        (state, u.reached)
    }

    /// Check now; the state tells what came of it.
    pub(in super::super) fn look_for_updates(&mut self, ctx: &egui::Context) {
        let u = &mut self.updates.platform;
        if super::quiet() || u.installing.is_some() || u.installed() {
            return;
        }
        (u.ended, u.asked) = (None, true);
        u.check(ctx);
    }

    /// Install the version offered, or try again.
    pub(super) fn platform_install(&mut self, ctx: &egui::Context) {
        let (State::Offered(version) | State::NotInstalled { version, .. }) = self.update_state().0 else { return };
        if super::quiet() {
            return;
        }
        let u = &mut self.updates.platform;
        u.ended = None;
        u.installing = Some((version, Job::start("Installing the update", ctx, |_| apt::install())));
    }

    /// The channel is in the apt source here, not in Preferences.
    pub(in super::super) fn update_channel_changed(&mut self) {}

    /// Unsaved work has been dealt with: close, and let [`Self::install_update`] open the new version.
    pub(in super::super) fn restart_to_update(&mut self, ctx: &egui::Context) {
        self.updates.platform.reopen = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// The window has closed for good. The new version is installed already.
    pub fn install_update(&mut self) {
        if std::mem::take(&mut self.updates.platform.reopen)
            && let Err(e) = std::process::Command::new(APP).spawn()
        {
            eprintln!("COPPERCRAFT: {APP} did not start: {e}");
        }
    }
}
