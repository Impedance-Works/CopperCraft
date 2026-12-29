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

#[cfg(test)]
#[path = "../../../coppercraft-kicad/tests/common/small.rs"]
mod small;

#[cfg(test)]
mod tests {
    use super::small;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const ORIGINAL_FILES: [&str; 7] = ["small.kicad_pcb", "small.kicad_sch", "sub/below.kicad_sch", "small.kicad_pro", "small.kicad_dru", "fp-lib-table", "own.pretty/one.kicad_mod"];

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Dir {
        let dir = Dir(std::env::temp_dir().join(format!("cc-kicad-keep-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        dir
    }

    fn project_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
        ORIGINAL_FILES.iter().map(|f| (f.to_string(), std::fs::read(root.join(f)).unwrap())).collect()
    }

    fn import(from: &Path) -> crate::Session {
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": from})).unwrap();
        s
    }

    fn save_project(s: &mut crate::Session, dir: &Path) -> PathBuf {
        let file = dir.join("ours/Copper.ccprj");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        s.run("project.save", json!({"path": &file})).unwrap();
        file
    }

    fn remove_originals(root: &Path) {
        for f in ORIGINAL_FILES {
            std::fs::remove_file(root.join(f)).unwrap();
        }
    }

    fn r1_block(text: &str) -> (usize, usize) {
        let id = small::uid(100);
        let at = text.find(id.as_str()).unwrap();
        let start = text[..at].rfind("\t(footprint ").unwrap();
        let end = at + text[at..].find("\n\t)\n").unwrap() + "\n\t)\n".len();
        (start, end)
    }

    #[test]
    fn a_gone_kicad_project_exports_its_kept_files_byte_for_byte() {
        let dir = scratch("gone");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let was = project_files(root);
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        assert!(ours.with_extension("cckicad").is_file(), "the KiCad files are kept beside the .ccprj");
        remove_originals(root);
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(r["unwritten"], json!([]), "{r}");
        for (f, bytes) in &was {
            assert_eq!(&std::fs::read(out.join(f)).unwrap(), bytes, "{f}");
        }
    }

    #[test]
    fn a_moved_part_exports_its_new_place_and_keeps_every_other_line() {
        let dir = scratch("moved");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let was = project_files(root);
        let mut s = import(&from);
        s.run("pcb.component.set", json!({"board": 0, "designator": "R1", "x": 111_000_000, "y": 105_000_000})).unwrap();
        save_project(&mut s, &dir.0);
        remove_originals(root);
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(r["unwritten"], json!([]), "{r}");
        let before = String::from_utf8(was.get("small.kicad_pcb").unwrap().clone()).unwrap();
        let after = std::fs::read_to_string(out.join("small.kicad_pcb")).unwrap();
        assert!(after.contains("(at 111 105"), "{after}");
        let (bs, be) = r1_block(&before);
        let (as_, ae) = r1_block(&after);
        assert_eq!(&after[..as_], &before[..bs]);
        assert_eq!(&after[ae..], &before[be..]);
        for (f, bytes) in was.iter().filter(|(f, _)| f.as_str() != "small.kicad_pcb") {
            assert_eq!(&std::fs::read(out.join(f)).unwrap(), bytes, "{f}");
        }
    }

    #[test]
    fn an_edited_original_uses_the_kept_file() {
        let dir = scratch("edited");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let before = std::fs::read(root.join("small.kicad_pcb")).unwrap();
        let mut s = import(&from);
        save_project(&mut s, &dir.0);
        let board = root.join("small.kicad_pcb");
        let text = std::fs::read_to_string(&board).unwrap();
        assert!(text.contains("Rev  1"), "{text}");
        std::fs::write(&board, text.replace("Rev  1", "Rev  2")).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let got = std::fs::read(out.join("small.kicad_pcb")).unwrap();
        assert_eq!(got, before);
        assert!(String::from_utf8_lossy(&got).contains("Rev  1"));
    }

    #[test]
    fn save_as_brings_the_kept_kicad_files_along() {
        let dir = scratch("save-as");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let was = project_files(root);
        let mut s = import(&from);
        save_project(&mut s, &dir.0);
        remove_originals(root);
        let two = dir.0.join("two/Two.ccprj");
        s.run("project.save_as", json!({"path": &two})).unwrap();
        assert!(two.with_extension("cckicad").is_file(), "the kept KiCad files came along");
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        for (f, bytes) in &was {
            assert_eq!(&std::fs::read(out.join(f)).unwrap(), bytes, "{f}");
        }
    }

    #[test]
    fn a_project_not_from_kicad_keeps_no_kicad_file() {
        let dir = scratch("native");
        let file = dir.0.join("plain.ccprj");
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("project.save", json!({"path": &file})).unwrap();
        assert!(!file.with_extension("cckicad").exists());
    }
}
