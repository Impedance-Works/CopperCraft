//! A temporary folder that removes itself, and a saved project opened in a fresh session.

use coppercraft_engine::Session;
use serde_json::{Value, json};
use std::ops::Deref;
use std::path::{Path, PathBuf};

pub(super) struct Dir(pub PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Deref for Dir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Dir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

pub(super) fn temp(name: &str) -> Dir {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("coppercraft-test-{name}-{}-{t}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Dir(dir)
}

pub(super) fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

pub(super) fn open(file: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.open", json!({"path": file}));
    s
}
