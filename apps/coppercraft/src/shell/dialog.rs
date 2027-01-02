//! Native file dialogs, and opening a file in another program, with a stand-in for
//! automated runs. Tests and headless runs (`recovery::automated`) must never pop a window or
//! launch a program, so there:
//! - a folder or save dialog answers with a fresh folder under the system temp folder,
//! - an open dialog answers the file in COPPERCRAFT_PICK, else "cancelled" (there is no file to pick),
//! - opening a file in another program is skipped,
//!
//! and each one is noted in a per-thread log (`take_log`) so tests can see what a command asked.
//! The builders mirror rfd's, so a call site only swaps `rfd::FileDialog` for `dialog::FileDialog`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// No real dialogs or programs: a test, or a run driven by the COPPERCRAFT_* hooks.
pub fn automated() -> bool {
    cfg!(test) || super::recovery::automated()
}

pub(super) fn note(line: String) {
    LOG.with(|l| l.borrow_mut().push(line));
}

/// What dialogs and launches this thread asked for since the last call, oldest first.
#[cfg_attr(not(test), allow(dead_code))]
pub fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// A new empty folder for one automated answer. A headless run keeps it: the file saved there is
/// what the run was for. A test's folders go when its thread ends.
fn scratch() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    #[cfg(not(test))]
    let parent = std::env::temp_dir().join(format!("coppercraft-auto-{}", std::process::id()));
    #[cfg(test)]
    let parent = {
        thread_local! {
            static DIR: tempfile::TempDir = tempfile::Builder::new().prefix("coppercraft-auto-").tempdir().unwrap();
        }
        DIR.with(|d| d.path().to_path_buf())
    };
    let dir = parent.join(N.fetch_add(1, Ordering::Relaxed).to_string());
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub struct FileDialog {
    inner: rfd::FileDialog,
    title: String,
    name: Option<String>,
    ext: Option<String>,
}

impl FileDialog {
    pub fn new() -> Self {
        Self { inner: rfd::FileDialog::new(), title: String::new(), name: None, ext: None }
    }

    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self.inner = self.inner.set_title(self.title.clone());
        self
    }

    pub fn add_filter(mut self, name: impl Into<String>, extensions: &[impl ToString]) -> Self {
        if self.ext.is_none() {
            self.ext = extensions.first().map(|e| e.to_string());
        }
        self.inner = self.inner.add_filter(name, extensions);
        self
    }

    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.name = Some(name.clone());
        self.inner = self.inner.set_file_name(name);
        self
    }

    pub fn set_directory<P: AsRef<Path>>(mut self, dir: P) -> Self {
        self.inner = self.inner.set_directory(dir);
        self
    }

    fn what(&self) -> &str {
        if self.title.is_empty() { "a file" } else { &self.title }
    }

    /// The file a headless run named for its open dialogs.
    fn automated_pick(&self) -> Option<PathBuf> {
        let file = std::env::var_os("COPPERCRAFT_PICK").map(PathBuf::from);
        note(match &file {
            Some(f) => format!("open: {} -> {}", self.what(), f.display()),
            None => format!("open dialog cancelled: {}", self.what()),
        });
        file
    }

    pub fn pick_file(self) -> Option<PathBuf> {
        if automated() {
            return self.automated_pick();
        }
        self.inner.pick_file()
    }

    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        if automated() {
            return self.automated_pick().map(|p| vec![p]);
        }
        self.inner.pick_files()
    }

    pub fn pick_folder(self) -> Option<PathBuf> {
        if automated() {
            let dir = scratch();
            note(format!("folder: {} -> {}", self.what(), dir.display()));
            return Some(dir);
        }
        self.inner.pick_folder()
    }

    pub fn pick_folders(self) -> Option<Vec<PathBuf>> {
        if automated() {
            let dir = scratch();
            note(format!("folders: {} -> {}", self.what(), dir.display()));
            return Some(vec![dir]);
        }
        self.inner.pick_folders()
    }

    pub fn save_file(self) -> Option<PathBuf> {
        if automated() {
            let name = self.name.clone().unwrap_or_else(|| format!("untitled.{}", self.ext.as_deref().unwrap_or("txt")));
            let path = scratch().join(name);
            note(format!("save: {} -> {}", self.what(), path.display()));
            return Some(path);
        }
        self.inner.save_file()
    }
}

/// Open a file or folder in the system's program for it (Finder, the PDF viewer).
pub fn launch(path: &Path) -> std::io::Result<()> {
    if automated() {
        note(format!("would open {}", path.display()));
        return Ok(());
    }
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(path).spawn().map(drop)
}

pub use super::popup::*;

#[cfg(test)]
mod tests;
