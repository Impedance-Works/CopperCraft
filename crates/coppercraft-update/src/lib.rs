//! Which builds an installed copy updates to, and how: through Sparkle in the packaged Mac app, and
//! with [`fetch`] on Windows. On Linux [`apt`] asks the system's package manager,
//! which also checks the signatures and installs.

/// An address under the one place updates come from.
macro_rules! downloads {
    ($path:literal) => {
        concat!("https://downloads.coppercraft.app/", $path)
    };
}

pub mod version;
#[cfg(any(windows, test))]
mod feed;
#[cfg(any(target_os = "linux", test))]
pub mod apt;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Installer, fetch, installed};

/// The builds a copy updates to. Each has its own signed feed in the public downloads repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Every change, as soon as it lands.
    Staging,
    /// Releases only.
    Main,
}

impl Channel {
    pub const ALL: [Self; 2] = [Self::Staging, Self::Main];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Staging => "staging",
            Self::Main => "main",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    /// The only addresses an update is looked for at.
    pub const fn feed(self) -> &'static str {
        match self {
            Self::Staging => downloads!("staging.xml"),
            Self::Main => downloads!("main.xml"),
        }
    }

    /// The channel the packaging job built this copy for; None for a development build, which never updates.
    pub fn built() -> Option<Self> {
        option_env!("COPPERCRAFT_CHANNEL").and_then(Self::from_id)
    }
}

/// What is known about newer versions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Unchecked,
    Checking,
    /// Nothing newer is out.
    Current,
    /// This version is on its way: the bytes so far, and of how many when the server says.
    Downloading { version: String, received: u64, total: Option<u64> },
    /// This version is here, checked, and installs when the app quits.
    Ready(String),
    /// This version is out, but not here yet.
    Offered(String),
    /// Linux: this version is being installed, after the password.
    Installing(String),
    /// Linux: this version is installed, and runs from the next start.
    Installed(String),
    /// Linux: this version is out and could not be installed.
    NotInstalled { version: String, why: String },
    /// Why the last check failed.
    Failed(String),
}

/// The channel this copy follows, given the one chosen in Preferences; None when it does not update.
pub fn channel(chosen: Option<Channel>) -> Option<Channel> {
    Channel::built().map(|built| chosen.unwrap_or(built))
}

/// This copy's build number, which the feeds compare; None for a development build.
pub fn build() -> Option<&'static str> {
    option_env!("COPPERCRAFT_BUILD_NUMBER")
}

#[cfg(target_os = "macos")]
mod mac {
    use super::State;
    use std::ffi::{CStr, CString, c_char, c_int};
    use std::sync::OnceLock;
    use std::time::{Duration, SystemTime};

    unsafe extern "C" {
        fn coppercraft_update_start(feed: *const c_char, changed: extern "C" fn()) -> bool;
        fn coppercraft_update_look();
        fn coppercraft_update_state(checked: *mut f64, received: *mut u64, total: *mut u64, text: *mut c_char, size: usize) -> c_int;
        fn coppercraft_update_restart() -> bool;
    }

    static CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    extern "C" fn changed() {
        if let Some(tell) = CHANGED.get() {
            tell();
        }
    }

    /// Call this whenever [`status`] has news. Say so before [`start`]; only the first one counts.
    pub fn on_change(tell: impl Fn() + Send + Sync + 'static) {
        let _ = CHANGED.set(Box::new(tell));
    }

    /// Follow `channel`: check now, then every hour. False when this app carries no updater.
    pub fn start(channel: super::Channel) -> bool {
        let Ok(feed) = CString::new(channel.feed()) else { return false };
        // The bridge copies the address, and checks the main thread before calling Sparkle.
        unsafe { coppercraft_update_start(feed.as_ptr(), changed) }
    }

    /// Check now; [`status`] tells what came of it.
    pub fn look() {
        // The bridge ignores calls off the main thread or before startup.
        unsafe { coppercraft_update_look() }
    }

    /// What Sparkle found, and when it last reached the feed.
    pub fn status() -> (State, Option<SystemTime>) {
        let (mut checked, mut received, mut total, mut text) = (0.0, 0, 0, [0 as c_char; 512]);
        // The bridge writes at most the size given, and always the zero at the end.
        let (state, text) = unsafe {
            let state = coppercraft_update_state(&raw mut checked, &raw mut received, &raw mut total, text.as_mut_ptr(), text.len());
            (state, CStr::from_ptr(text.as_ptr()).to_string_lossy().into_owned())
        };
        let state = match state {
            1 => State::Checking,
            2 => State::Current,
            3 => State::Ready(text),
            4 => State::Offered(text),
            5 => State::Failed(text),
            6 => State::Downloading { version: text, received, total: (total > 0).then_some(total) },
            _ => State::Unchecked,
        };
        (state, (checked > 0.0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs_f64(checked)))
    }

    /// Quit, install the update that is ready and open the new version. The app is asked to quit in the
    /// usual way and may refuse, after which this can be called again. False when no update is ready.
    pub fn restart() -> bool {
        // As for `look`.
        unsafe { coppercraft_update_restart() }
    }
}
#[cfg(target_os = "macos")]
pub use mac::{look, on_change, restart, start, status};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_is_one_of_two_https_feeds() {
        for c in Channel::ALL {
            assert_eq!(Channel::from_id(c.id()), Some(c));
            assert!(c.feed().starts_with("https://") && c.feed().ends_with(&format!("/{}.xml", c.id())));
        }
        assert_eq!(Channel::from_id("https://example.com/main.xml"), None);
    }

    #[test]
    fn a_development_build_never_updates() {
        assert_eq!((Channel::built(), channel(Some(Channel::Main)), build()), (None, None, None));
    }
}
