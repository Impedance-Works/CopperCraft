//! Keeping the KiCad files of a project with its `.ccprj`, so an export can still start from them.

use crate::Session;
use coppercraft_kicad::project::Fingerprints;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn ccprj(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ccprj"))
}

fn kept_path(s: &Session) -> Option<PathBuf> {
    s.path.as_deref().filter(|p| ccprj(p)).map(|p| p.with_extension("cckicad"))
}

fn new_or_empty(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut held) => held.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn temp_dir() -> Option<PathBuf> {
    loop {
        let path = std::env::temp_dir().join(format!("coppercraft-kicad-originals-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&path) {
            Ok(()) => return Some(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
}

/// The originals an export starts from, unpacked into a temporary folder when they are kept.
pub(crate) struct Originals {
    pub(crate) source: PathBuf,
    pub(crate) read: Fingerprints,
    temp: Option<PathBuf>,
}

impl Drop for Originals {
    fn drop(&mut self) {
        if let Some(dir) = &self.temp {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The original files for an export into `dir`: unchanged originals, else the kept ones, when there
/// is no board or sheet choice and `dir` is new or empty.
pub(crate) fn originals(s: &Session, dir: &Path, chosen: bool) -> Result<Option<Originals>, String> {
    if chosen || !new_or_empty(dir) {
        return Ok(None);
    }
    let Some(link) = s.project.kicad.as_ref() else {
        return Ok(None);
    };
    if link.differs(&link.path).is_empty() {
        return Ok(Some(Originals { source: link.path.clone(), read: link.files.clone(), temp: None }));
    }
    let Some(kept) = kept_path(s).filter(|p| p.is_file()) else {
        return Ok(None);
    };
    let temp = temp_dir().ok_or_else(|| "the kept KiCad files could not be unpacked: no temporary folder could be made".to_string())?;
    match coppercraft_kicad::save::unpack(&kept, &temp) {
        Ok(source) => Ok(Some(Originals { source, read: link.files.clone(), temp: Some(temp) })),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&temp);
            Err(e)
        }
    }
}

/// The fingerprints kept in `path`, by file, or None when it is not a kept file.
fn kept_prints(path: &Path) -> Option<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut out = BTreeMap::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let line: Value = serde_json::from_str(line).ok()?;
        if let (Some(path), Some(print)) = (line.get("path").and_then(Value::as_str), line.get("fingerprint").and_then(Value::as_str)) {
            out.insert(path.to_string(), print.to_string());
        }
    }
    Some(out)
}

fn holds(path: &Path, files: &BTreeMap<String, String>) -> bool {
    kept_prints(path).is_some_and(|held| files.iter().all(|(file, print)| held.get(file) == Some(print)))
}

/// Keep the KiCad files beside the project's `.ccprj`, and say what was not kept when none could be.
pub(crate) fn keep(s: &Session) -> Option<String> {
    let to = kept_path(s)?;
    let link = s.project.kicad.as_ref()?;
    if holds(&to, &link.files) {
        return None;
    }
    match coppercraft_kicad::save::pack(&link.path, &link.files, &to) {
        Ok(()) => None,
        Err(_) if to.is_file() => None,
        Err(e) => Some(format!("the KiCad files were not kept with this project ({e}): an export to KiCad will be written new")),
    }
}

/// Keep or bring along the kept KiCad files after a save, and tell what could not be kept.
pub(crate) fn after_save(s: &Session, from: Option<&Path>, out: &mut Value) {
    if s.project.kicad.is_some() {
        if let Some((old, new)) = from.filter(|p| ccprj(p)).zip(s.path.as_deref().filter(|p| ccprj(p))) {
            let (old, new) = (old.with_extension("cckicad"), new.with_extension("cckicad"));
            if old.is_file() && old != new && !new.exists() {
                let _ = std::fs::copy(&old, &new);
            }
        }
        if let Some(w) = keep(s) {
            match out["warnings"].as_array_mut() {
                Some(all) => all.push(Value::String(w)),
                None => out["warnings"] = Value::Array(vec![Value::String(w)]),
            }
        }
    }
}
