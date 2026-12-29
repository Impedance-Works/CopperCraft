//! Putting the files of a KiCad save over the originals it came from, all or nothing: the save is
//! made in a folder apart first, its checks run there, and the originals are backed up before
//! they are replaced.

use super::{Saved, done_since, save_into};
use crate::project::{Fingerprints, files as project_files};
use coppercraft_model::Project;
use coppercraft_model::altium_link::fingerprint;
use coppercraft_model::date::today;
use coppercraft_model::file;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// What [`save_over`] wrote over the originals of a KiCad project.
#[derive(Debug, Clone)]
pub struct Over {
    /// What the save wrote, as [`save_into`] gave it.
    pub saved: Saved,
    /// The folder in the store with the originals of the files that were replaced; empty when
    /// nothing changed.
    pub backup: PathBuf,
    /// The files written over the originals, at their places in the project.
    pub files: Vec<PathBuf>,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A folder in the system's temporary folder that goes when this is dropped.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
thread_local! {
    static LAST_TEMP: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn temp() -> Result<Temp, String> {
    loop {
        let path = std::env::temp_dir().join(format!("coppercraft-kicad-over-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                #[cfg(test)]
                LAST_TEMP.with(|t| *t.borrow_mut() = Some(path.clone()));
                return Ok(Temp(path));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("could not make a temporary folder for the KiCad save: {e}")),
        }
    }
}

/// The folder of the KiCad project at `source`.
fn root_of(source: &Path) -> Result<PathBuf, String> {
    let (pcb, ..) = project_files(source)?;
    let full = std::path::absolute(&pcb).map_err(|e| format!("{}: could not find the folder of the KiCad project ({e})", source.display()))?;
    Ok(full.parent().map(Path::to_path_buf).unwrap_or_default())
}

/// `name` as a path from the project's folder, refused when it goes out of that folder.
fn inside(name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if name.is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("nothing was written: the KiCad save names {name} outside the project's folder"));
    }
    Ok(path.to_path_buf())
}

/// `root` with `rel` joined, refused when a link in the folders that are there leads out of `root`.
fn place(root: &Path, rel: &Path) -> Result<PathBuf, String> {
    let at = root.join(rel);
    let base = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut parent = at.parent().unwrap_or(root);
    let mut missing = vec![];
    while !parent.exists() {
        let Some(name) = parent.file_name() else { break };
        missing.push(name.to_os_string());
        let Some(up) = parent.parent() else { break };
        parent = up;
    }
    let mut real = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    for name in missing.iter().rev() {
        real.push(name);
    }
    if !real.starts_with(&base) {
        return Err(format!("nothing was written: {} leads out of the project's folder", rel.display()));
    }
    Ok(at)
}

/// A new dated folder in `store` for the originals of this save.
fn dated(store: &Path) -> Result<PathBuf, String> {
    let date = today();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut n = 0u32;
    loop {
        let path = store.join(if n == 0 { format!("{date}-{stamp}") } else { format!("{date}-{stamp}-{n}") });
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n = n.wrapping_add(1),
            Err(e) => return Err(format!("nothing was written: a backup folder could not be made in {} ({e}); check that there is room and that you can write there", store.display())),
        }
    }
}

/// Copy `originals` into a new dated folder in `store`, all of them or none.
fn backup(store: &Path, originals: &[(PathBuf, Vec<u8>)]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(store).map_err(|e| format!("nothing was written: the backup folder {} could not be made ({e}); check that there is room and that you can write there", store.display()))?;
    let dir = dated(store)?;
    for (rel, bytes) in originals {
        let to = dir.join(rel);
        let copied = match to.parent() {
            Some(parent) => std::fs::create_dir_all(parent).and_then(|()| std::fs::write(&to, bytes)),
            None => std::fs::write(&to, bytes),
        };
        if let Err(e) = copied {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("nothing was written: the originals of the KiCad files could not be copied to {} ({e}); check that there is room and that you can write there", dir.display()));
        }
    }
    Ok(dir)
}

/// Refuse when the files in the project's folder no longer have the fingerprints they had when
/// imported, as the save would lose what was done in KiCad since.
fn same_source(root: &Path, read: &Fingerprints) -> Result<(), String> {
    let mut changed = vec![];
    let mut gone = vec![];
    for (name, was) in read {
        let path = if Path::new(name).is_absolute() { PathBuf::from(name.as_str()) } else { root.join(name) };
        match std::fs::read(&path) {
            Ok(bytes) if fingerprint(&bytes) == was.as_str() => {}
            Ok(_) => changed.push(name.clone()),
            Err(_) => gone.push(name.clone()),
        }
    }
    if changed.is_empty() && gone.is_empty() {
        return Ok(());
    }
    Err(done_since(&changed, &gone, &[]))
}

/// Save `project` back into the KiCad project `source` it was imported from, writing the changed
/// files over the originals in their folder. The save is made in a temporary folder first, so its
/// checks run before anything is touched; the originals of the files that change are copied into a
/// new dated folder in `store` first. Only files that changed are written, all of them or none.
pub fn save_over(project: &Project, source: &Path, read: &Fingerprints, store: &Path) -> Result<Over, String> {
    let root = root_of(source)?;
    let temp = temp()?;
    let saved = save_into(project, source, read, &temp.0)?;
    let mut writes: Vec<(PathBuf, Vec<u8>)> = vec![];
    let mut originals: Vec<(PathBuf, Vec<u8>)> = vec![];
    for name in &saved.changed {
        let rel = inside(name)?;
        let at = place(&root, &rel)?;
        let bytes = std::fs::read(temp.0.join(&rel)).map_err(|e| format!("nothing was written: the saved copy of {name} could not be read ({e})"))?;
        let old = match at.symlink_metadata() {
            Ok(m) if m.is_file() => Some(std::fs::read(&at).map_err(|e| format!("nothing was written: the KiCad original {} could not be read ({e})", at.display()))?),
            Ok(_) => None,
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(format!("nothing was written: the KiCad original {} could not be read ({e})", at.display())),
        };
        if let Some(old) = old {
            if old.as_slice() == bytes.as_slice() {
                continue;
            }
            originals.push((rel.clone(), old));
        }
        writes.push((at, bytes));
    }
    if writes.is_empty() {
        return Ok(Over { saved, backup: PathBuf::new(), files: vec![] });
    }
    let backup = backup(store, &originals)?;
    same_source(&root, read)?;
    let files: Vec<PathBuf> = writes.iter().map(|(at, _)| at.clone()).collect();
    file::write_all(&writes).map_err(|e| match &e {
        file::Error::Partly { .. } => e.to_string(),
        _ => format!("{e}. The old files are back as they were"),
    })?;
    Ok(Over { saved, backup, files })
}

#[cfg(test)]
mod tests {
    #[path = "../../tests/common/small.rs"]
    mod small;

    use super::*;
    use crate::project::import_project;
    use coppercraft_model::geom::pt;
    use coppercraft_model::pcb::Kind;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The small project in a new folder, imported.
    fn bench(tag: &str) -> (Dir, PathBuf, Project, Fingerprints) {
        let dir = Dir(std::env::temp_dir().join(format!("cc-kicad-over-test-{tag}-{}-{}", std::process::id(), TEST_NEXT.fetch_add(1, Ordering::Relaxed))));
        let _ = std::fs::remove_dir_all(&dir.0);
        let from = small::project(&dir.0);
        let imported = import_project(&from).unwrap();
        (dir, from, imported.project, imported.read)
    }

    /// Every file and folder under `dir`, by its path from `dir`.
    fn all(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            let Ok(entries) = std::fs::read_dir(at) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(rel) = path.strip_prefix(root) else { continue };
                let name = rel.to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    out.insert(format!("{name}/"), Vec::new());
                    walk(root, &path, out);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    out.insert(name, bytes);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    fn move_text(p: &mut Project) {
        for item in &mut p.boards[0].items {
            if let Kind::Text(t) = &mut item.kind {
                t.at = t.at + pt(1_000_000, 0);
            }
        }
    }

    fn last_temp() -> PathBuf {
        LAST_TEMP.with(|t| t.borrow().clone()).unwrap_or_default()
    }

    #[test]
    fn an_unedited_project_writes_nothing_and_makes_no_backup() {
        let (dir, from, project, read) = bench("same");
        let root = from.parent().unwrap().to_path_buf();
        let before = all(&root);
        let store = dir.0.join("store");
        let r = save_over(&project, &from, &read, &store).unwrap();
        assert!(r.saved.changed.is_empty() && r.files.is_empty(), "{:?} {:?}", r.saved.changed, r.files);
        assert!(r.backup.as_os_str().is_empty());
        assert!(!store.exists(), "no backup folder is made");
        assert_eq!(all(&root), before);
        assert!(!last_temp().exists(), "the temporary folder is gone");
    }

    #[test]
    fn an_edit_changes_only_its_file_and_the_backup_holds_the_old_bytes() {
        let (dir, from, mut project, read) = bench("edit");
        move_text(&mut project);
        let root = from.parent().unwrap().to_path_buf();
        let before = all(&root);
        let store = dir.0.join("store");
        let r = save_over(&project, &from, &read, &store).unwrap();
        assert_eq!(r.saved.changed, ["small.kicad_pcb"]);
        assert_eq!(r.files, [root.join("small.kicad_pcb")]);
        let after = all(&root);
        for (name, old) in &before {
            if name == "small.kicad_pcb" {
                assert_ne!(after.get(name), Some(old), "the edited board changed");
            } else {
                assert_eq!(after.get(name), Some(old), "{name} stays as it was");
            }
        }
        assert!(r.backup.starts_with(store.as_path()), "{:?}", r.backup);
        assert_eq!(all(&r.backup), BTreeMap::from([("small.kicad_pcb".to_string(), before.get("small.kicad_pcb").unwrap().clone())]));
        assert!(!last_temp().exists(), "the temporary folder is gone");
    }

    #[test]
    fn a_source_changed_on_disk_stops_it() {
        let (dir, from, mut project, read) = bench("changed");
        move_text(&mut project);
        let root = from.parent().unwrap().to_path_buf();
        let sheet = from.with_extension("kicad_sch");
        let text = std::fs::read_to_string(&sheet).unwrap().replace("note", "changed");
        std::fs::write(&sheet, text).unwrap();
        let on_disk = all(&root);
        let store = dir.0.join("store");
        let e = save_over(&project, &from, &read, &store).unwrap_err();
        assert!(e.contains("nothing was written") && e.contains("small.kicad_sch"), "{e}");
        assert_eq!(all(&root), on_disk, "the originals stay as they are on disk");
        assert!(!last_temp().exists(), "the temporary folder is gone");
    }

    #[test]
    fn a_file_that_cannot_be_written_leaves_every_file_as_it_was() {
        let (dir, from, _, _) = bench("folder");
        let root = from.parent().unwrap().to_path_buf();
        let mut s = coppercraft_engine::session();
        s.run("project.import_kicad", json!({"path": from})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["127mm", "50.8mm"], "value": "1k", "designator": "R3"})).unwrap();
        let mut project = s.project.clone();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let new = s.project.boards[0].components.iter().find(|c| c.designator == "R3").unwrap().clone();
        project.boards[0].components.push(new);
        let read = import_project(&from).unwrap().read;
        let table = from.with_file_name("fp-lib-table");
        std::fs::remove_file(&table).unwrap();
        std::fs::create_dir(&table).unwrap();
        std::fs::write(table.join("mine.txt"), "mine").unwrap();
        let before = all(&root);
        let store = dir.0.join("store");
        let e = save_over(&project, &from, &read, &store).unwrap_err();
        assert!(e.contains("fp-lib-table") && e.contains("folder") && e.contains("old files are back"), "{e}");
        assert_eq!(all(&root), before);
        assert!(!last_temp().exists(), "the temporary folder is gone");
    }
}
