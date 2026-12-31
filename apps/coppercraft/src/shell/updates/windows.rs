//! Updates on Windows (#841): check at start and every hour, download in the background, and install
//! after the window has closed, so after any question about unsaved work.

use super::super::{Shell, jobs::{Job, Worker}, prefs};
use super::Kind;
use coppercraft_update::{Channel, Installer, State, fetch};
use egui::ViewportCommand;
use std::time::{Duration, Instant, SystemTime};

const EVERY: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub struct Platform {
    job: Option<(Channel, Job<Result<Option<Installer>, String>>)>,
    checked: Option<Instant>,
    ready: Option<(Channel, Installer)>,
    /// What the last check came to, and when one last reached the feed.
    state: State,
    reached: Option<SystemTime>,
    /// Open the new version once it is installed.
    reopen: bool,
}

impl Shell {
    pub(super) fn platform_start(&mut self, _ctx: &egui::Context) {}

    /// Once a frame.
    pub(super) fn platform_frame(&mut self, ctx: &egui::Context) {
        let Some(channel) = channel() else { return };
        let u = &mut self.updates.platform;
        // What another channel offered is no longer wanted.
        u.job.take_if(|(c, _)| *c != channel);
        if u.ready.take_if(|(c, _)| *c != channel).is_some() {
            u.checked = None;
        }
        if let Some(done) = u.job.as_mut().and_then(|(_, job)| job.poll_done()) {
            u.job = None;
            let found = done.and_then(|found| found);
            if found.is_ok() {
                u.reached = Some(SystemTime::now());
            }
            u.state = match found {
                Ok(Some(installer)) => {
                    let state = State::Ready(installer.version());
                    u.ready = Some((channel, installer));
                    state
                }
                Ok(None) => State::Current,
                Err(e) => State::Failed(if e.starts_with("could not connect") { "no connection".into() } else { e }),
            };
        }
        let wait = u.checked.map_or(Duration::ZERO, |t| EVERY.saturating_sub(t.elapsed()));
        if wait.is_zero() && u.job.is_none() {
            u.checked = Some(Instant::now());
            let work = move |worker: &Worker<_>| {
                fetch(channel, &|| worker.cancelled(), &|version, received, total| {
                    worker.step(version);
                    worker.progress(received, total);
                })
            };
            u.job = Some((channel, Job::start("Checking for updates", ctx, work)));
        }
        ctx.request_repaint_after(if wait.is_zero() { EVERY } else { wait });
    }

    pub(super) fn update_kind(&self) -> Kind {
        match Channel::built().zip(channel()) {
            Some((built, followed)) => Kind::Itself { built, followed },
            None => Kind::Never("This copy does not update itself. Install CopperCraft with its installer to get updates."),
        }
    }

    pub(super) fn update_state(&self) -> (State, Option<SystemTime>) {
        let u = &self.updates.platform;
        let state = match (&u.ready, &u.job) {
            // An hourly check that fails, or finds a newer one, leaves this one ready until then.
            (Some((_, installer)), _) => State::Ready(installer.version()),
            (None, Some((_, job))) => super::fetching(job.progress()),
            // About to be asked.
            (None, None) if u.checked.is_none() && channel().is_some() => State::Checking,
            _ => u.state.clone(),
        };
        (state, u.reached)
    }

    /// Check now, unless a check runs already; the state tells what came of it.
    pub(in super::super) fn look_for_updates(&mut self, ctx: &egui::Context) {
        if self.updates.platform.job.is_none() {
            self.updates.platform.checked = None;
            ctx.request_repaint();
        }
    }

    /// Another channel was chosen: what the old one said no longer counts, and the next frame asks the new one.
    pub(in super::super) fn update_channel_changed(&mut self) {
        let reopen = self.updates.platform.reopen;
        self.updates.platform = Platform { reopen, ..Default::default() };
    }

    /// Unsaved work has been dealt with: close, and let [`Self::install_update`] do the rest.
    pub(in super::super) fn restart_to_update(&mut self, ctx: &egui::Context) {
        self.updates.platform.reopen = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// The window has closed for good.
    pub fn install_update(&mut self) {
        let u = &mut self.updates.platform;
        if let Some((_, installer)) = u.ready.take_if(|(c, _)| Some(*c) == channel())
            && let Err(e) = installer.run(u.reopen)
        {
            eprintln!("COPPERCRAFT: {e}");
            if u.reopen {
                let _ = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn());
            }
        }
    }
}

/// The channel this copy follows, if it updates itself at all.
fn channel() -> Option<Channel> {
    if super::quiet() || !coppercraft_update::installed() { None } else { coppercraft_update::channel(prefs::get().update_channel) }
}
