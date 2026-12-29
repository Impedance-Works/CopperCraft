//! Keeping the KiCad files of a project with its `.ccprj`, so an export can still start from them.

use crate::Session;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

fn ccprj(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ccprj"))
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
    let path = s.path.as_deref().filter(|p| ccprj(p))?;
    let link = s.project.kicad.as_ref()?;
    let to = path.with_extension("cckicad");
    if holds(&to, &link.files) {
        return None;
    }
    match coppercraft_kicad::save::pack(&link.path, &link.files, &to) {
        Ok(()) => None,
        Err(_) if to.is_file() => None,
        Err(e) => Some(format!("the KiCad files were not kept with this project ({e}): an export to KiCad will be written new")),
    }
}
