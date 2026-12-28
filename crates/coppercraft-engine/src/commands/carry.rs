//! Writing a library with the 3D models its parts name: one from outside its folder and the
//! project's is copied into `models/` beside it, so no path in the file is a full one. What
//! cannot be read or copied keeps its path.

use crate::{Error, Result, Session};
use coppercraft_engine_core::{MovedModels, SameFiles, footprints::same_file};
use coppercraft_model::file::sha256_hex;
use coppercraft_parts::cclib::{self, Contents};
use coppercraft_parts::{Part, is_beside};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// The variables that name KiCad's own model folder also where they are not set, the newest first.
const STOCK: [&str; 5] = ["KICAD10_3DMODEL_DIR", "KICAD9_3DMODEL_DIR", "KICAD8_3DMODEL_DIR", "KICAD7_3DMODEL_DIR", "KICAD6_3DMODEL_DIR"];

/// What the libraries of a folder call their models: no new model gets one of these names, as it would pass for
/// one that is missing.
#[derive(Default)]
pub(super) struct Named {
    /// From the folder, in lower case.
    names: BTreeSet<String>,
    /// A library cannot be read, so there may be more.
    unknown: bool,
}

impl Named {
    /// Of these libraries, `None` for one that cannot be read.
    pub fn of(libraries: impl IntoIterator<Item = Option<Contents>>) -> Named {
        let mut named = Named::default();
        for c in libraries {
            let Some(mut c) = c else { named.unknown = true; continue };
            named.add(c.models_mut().map(|m| m.as_str()));
        }
        named
    }

    /// Of every library in the folder `dir`, each as `edit` leaves it.
    pub fn in_folder(dir: &Path, edit: impl Fn(&Path, &mut Contents)) -> Named {
        let files = match std::fs::read_dir(here(dir)) {
            Ok(files) => files,
            Err(e) => return Named { unknown: e.kind() != std::io::ErrorKind::NotFound, ..Default::default() },
        };
        let libraries = files.flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case(cclib::EXT)) && !f.is_dir());
        Named::of(libraries.map(|f| {
            let mut c = cclib::read(&f).ok()?;
            edit(&f, &mut c);
            Some(c)
        }))
    }

    fn add<'a>(&mut self, models: impl IntoIterator<Item = &'a str>) {
        for m in models.into_iter().filter(|m| is_beside(m)) {
            let name = plain(m);
            // A STEP file beside it is shown for a VRML one.
            if let Some(stem) = name.strip_suffix(".wrl") { self.names.extend(["step", "stp"].map(|e| format!("{stem}.{e}"))) }
            self.names.insert(name);
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains(&plain(name))
    }

    /// As [`Named::has`], and yes when not all names are known.
    pub fn may_have(&self, name: &str) -> bool {
        self.unknown || self.has(name)
    }

    /// What to call a new model `stem` that holds `bytes`: with a short hash when not all names are known.
    pub fn stem(&self, stem: &str, bytes: &[u8]) -> String {
        if self.unknown { format!("{stem}-{}", &sha256_hex(bytes)[..8]) } else { stem.into() }
    }
}

/// A model's path in lower case and without detours, to compare.
fn plain(model: &str) -> String {
    let mut at: Vec<&str> = vec![];
    for part in model.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if at.last().is_some_and(|p| *p != "..") => { at.pop(); }
            _ => at.push(part),
        }
    }
    at.join("/").to_lowercase()
}

/// The models brought along by a library about to be written. The copies are taken away again
/// unless it is kept.
pub(super) struct Carry {
    file: PathBuf,
    to: PathBuf,
    /// The folder relative paths are from.
    from: Option<PathBuf>,
    /// Files in here are linked, not copied.
    root: PathBuf,
    paths: BTreeMap<String, Option<String>>,
    /// The names, in lower case, of models that are away: another file there would pass for them.
    away: BTreeSet<String>,
    /// What the libraries there call their models: read once, for the first new name.
    named: Option<Named>,
    /// The copies known from an earlier save.
    pub same: SameFiles,
    /// Files and folders made, in that order.
    made: Vec<PathBuf>,
}

impl Carry {
    /// For the library `file`, whose relative paths are from its own folder.
    pub fn new(s: &Session, file: &Path) -> Carry {
        let to = folder(file);
        let project = s.own_dir().filter(|p| inside(&to, p).is_some());
        let mut carry = Carry::from_to(Some(to), file);
        if let Some(project) = project { carry.root = project }
        carry.same = s.same_files.clone();
        carry
    }

    /// For a library that was in the folder `from` and is written to `file`.
    pub fn from_to(from: Option<PathBuf>, file: &Path) -> Carry {
        let to = folder(file);
        Carry { file: file.into(), root: to.clone(), to, from, paths: BTreeMap::new(), away: BTreeSet::new(), named: None, same: SameFiles::default(), made: vec![] }
    }

    fn moving(&self) -> bool {
        self.from.as_ref().is_some_and(|f| !same_file(f, &self.to))
    }

    /// Give no other file the name of one of `models` that is away.
    pub fn reserve<'a>(&mut self, models: impl IntoIterator<Item = &'a str>) {
        let Some(from) = &self.from else { return };
        let away = models.into_iter().filter(|m| is_beside(m) && !coppercraft_models::step_file(from.join(m)).is_file());
        self.away.extend(away.map(|m| m.trim_start_matches("./").to_lowercase()));
    }

    /// Name `models` as the library is to. Without `copy` only those that need no copying.
    pub fn take<'a>(&mut self, models: impl IntoIterator<Item = &'a mut String>, copy: bool) {
        let models: Vec<&mut String> = models.into_iter().collect();
        self.reserve(models.iter().map(|m| m.as_str()));
        for m in models {
            let now = self.paths.get(m).cloned().unwrap_or_else(|| {
                let now = self.place(m, copy);
                if copy || now.is_some() { self.paths.insert(m.clone(), now.clone()); }
                now
            });
            if let Some(now) = now { *m = now }
        }
    }

    /// The path for `model` in the library, when that is another one.
    fn place(&mut self, model: &str, copy: bool) -> Option<String> {
        let beside = is_beside(model);
        if model.starts_with("${") || beside && !self.moving() { return None }
        let whole = if beside { self.from.as_ref()?.join(model) } else { PathBuf::from(model) };
        let file = coppercraft_models::step_file(whole.clone());
        if let Some(name) = stock(&file) { return Some(name) }
        if let Some(rel) = inside(&file, &self.root) {
            let up = inside(&self.to, &self.root).map_or(0, |d| Path::new(&d).components().count());
            return Some(inside(&file, &self.to).unwrap_or_else(|| "../".repeat(up) + &rel));
        }
        if let Some(copy) = self.same.copy_in(&self.to, &file).filter(|_| !beside) { return Some(copy) }
        let within = beside && Path::new(model).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        let bytes = if within { std::fs::read(&file).ok() } else { super::part_3d::check_step(&file).ok() };
        let same = within.then(|| Path::new(model).with_file_name(file.file_name().unwrap_or_default()).to_string_lossy().replace('\\', "/"));
        let read = bytes.is_some();
        let put = bytes.and_then(|b| self.put(same, &file, &b, copy));
        // The same words from the new folder would be no file, or another one.
        let lost = || beside && (read || !within || !spelled(&self.to, model).is_empty());
        put.or_else(|| lost().then(|| whole.to_string_lossy().into_owned())).filter(|now| now != model)
    }

    /// The name in the library's folder of a file that holds `bytes`: `same` if that is free, else one in `models/`.
    fn put(&mut self, same: Option<String>, file: &Path, bytes: &[u8], copy: bool) -> Option<String> {
        let mut stem = file.file_stem()?.to_string_lossy().into_owned();
        // Saving a project clears away models named by their hash that no board has.
        if stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit()) { stem.truncate(12) }
        let ext = file.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
        let (mut same, mut n, mut hashed) = (same, 0, false);
        loop {
            let name = same.take().unwrap_or_else(|| {
                n += 1;
                if n == 1 { format!("models/{stem}{ext}") } else { format!("models/{stem}-{n}{ext}") }
            });
            let dest = self.to.join(&name);
            let mut there = spelled(&self.to, &name);
            there.sort_by_key(|n| *n != name);
            let taken = !there.is_empty() || dest.symlink_metadata().is_ok();
            if let Some(it) = there.into_iter().find(|n| self.same.same(file, &self.to.join(n))) { return Some(it) }
            if taken || self.away.contains(&name.to_lowercase()) { continue }
            let named = self.named.get_or_insert_with(|| Named::in_folder(&self.to, |_, _| ()));
            if named.has(&name) { continue }
            if named.unknown && !hashed {
                (stem, same, n, hashed) = (named.stem(&stem, bytes), None, 0, true);
                continue;
            }
            return (copy && self.copy(&dest, bytes).is_ok()).then_some(name);
        }
    }

    fn copy(&mut self, dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let dir = folder(dest);
        let new: Vec<PathBuf> = dir.ancestors().take_while(|d| !d.as_os_str().is_empty() && !d.exists()).map(Path::to_path_buf).collect();
        self.made.extend(new.into_iter().rev());
        std::fs::create_dir_all(&dir)?;
        let mut out = std::fs::File::create_new(dest)?;
        self.made.push(dest.into());
        std::io::Write::write_all(&mut out, bytes).inspect_err(|_| {
            self.made.pop();
            let _ = std::fs::remove_file(dest);
        })
    }

    /// The library is written: its models stay.
    pub fn keep(mut self) -> MovedModels {
        let from = self.from.take().filter(|f| !same_file(f, &self.to));
        let paths = std::mem::take(&mut self.paths).into_iter().filter_map(|(was, now)| Some((was, now?))).collect();
        let made = std::mem::take(&mut self.made).into_iter().filter(|f| f.is_file()).collect();
        MovedModels { file: std::mem::take(&mut self.file), from, paths, made }
    }

    /// Write the library. [`Session::follow_models`] comes once the session holds what was written.
    pub fn write(mut self, c: &mut Contents) -> Result<MovedModels> {
        self.take(c.models_mut(), true);
        cclib::write(&self.file, &c.parts, &c.footprints).map_err(|e| Error::Refused(format!("cannot write {}: {e}", self.file.display())))?;
        Ok(self.keep())
    }
}

impl Drop for Carry {
    fn drop(&mut self) {
        for made in self.made.iter().rev() {
            let _ = if made.is_dir() { std::fs::remove_dir(made) } else { std::fs::remove_file(made) };
        }
    }
}

/// Add `parts` to the library `file`, replacing those with their ids; they and the session then name the models as it does.
pub(super) fn merge(s: &mut Session, file: &Path, parts: &mut [Part]) -> Result<()> {
    let mut carry = Carry::new(s, file);
    let mut c = super::footprint::read(file)?;
    carry.reserve(c.models_mut().map(|m| m.as_str()));
    carry.take(parts.iter_mut().flat_map(Part::models_mut), true);
    for p in parts {
        c.parts.retain(|q| q.id != p.id);
        c.parts.push(p.clone());
    }
    let moved = carry.write(&mut c)?;
    s.follow_models(moved);
    Ok(())
}

/// Copy the model `file` beside the library `lib` for its part `id`: what the library is to call it. Its name can be
/// one that is missing there only if nothing but the place it is for, which `clear` empties, has that name.
pub(super) fn attach(s: &Session, lib: &Path, id: &str, file: &Path, bytes: &[u8], clear: impl Fn(&mut Part)) -> Option<String> {
    let mut carry = Carry::new(s, lib);
    let clear_in = |parts: &mut [Part]| parts.iter_mut().filter(|p| p.id == id).for_each(&clear);
    let mut named = Named::in_folder(&carry.to, |f, c| if same_file(f, lib) { clear_in(&mut c.parts) });
    let mut open: Vec<Part> = s.editing.iter().filter(|p| super::part_fp::save_path(s, &p.id).is_some_and(|f| same_file(&folder(&f), &carry.to))).cloned().collect();
    clear_in(&mut open);
    named.add(open.iter().flat_map(Part::models));
    carry.named = Some(named);
    let name = carry.put(None, file, bytes, true)?;
    carry.keep();
    Some(name)
}

fn folder(file: &Path) -> PathBuf {
    here(file.parent().unwrap_or(Path::new(""))).into()
}

/// `dir`, or `.` for the empty one that a bare file name has as its parent: that one cannot be read.
pub(super) fn here(dir: &Path) -> &Path {
    if dir.as_os_str().is_empty() { Path::new(".") } else { dir }
}

/// What `dir` has as `name` when upper and lower case are one, as they are on some systems, each spelled as it is there.
pub(super) fn spelled(dir: &Path, name: &str) -> Vec<String> {
    name.split('/').filter(|part| !matches!(*part, "" | ".")).fold(vec![String::new()], |found, part| {
        let part = part.to_lowercase();
        let names = |at: &String| if part == ".." { vec![part.clone()] } else { std::fs::read_dir(here(&dir.join(at))).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>() };
        found.iter().flat_map(|at| names(at).into_iter().filter(|n| n.to_lowercase() == part).map(move |n| if at.is_empty() { n } else { format!("{at}/{n}") })).collect()
    })
}

/// Write the library `from`, with the models beside it, as `to`, where there is none yet. A model whose
/// name another file has there gets a name of its own, and the library follows. Of the files above its
/// folder only those in `models`, the project's, come along, and one that another file there would pass for.
pub(super) fn bring(from: &Path, to: &Path, models: &Path) -> std::io::Result<MovedModels> {
    std::fs::create_dir_all(folder(to))?;
    let mut carry = Carry::from_to(Some(folder(from)), to);
    if let Ok(mut c) = cclib::read(from) {
        let ours = |m: &str| Path::new(m).components().all(|c| c != Component::ParentDir) || inside(&folder(from).join(m), models).is_some() || !spelled(&carry.to, m).is_empty();
        let mine: Vec<&mut String> = c.models_mut().filter(|m| is_beside(m) && ours(m)).collect();
        carry.take(mine, true);
        if carry.paths.values().any(Option::is_some) {
            cclib::write(to, &c.parts, &c.footprints).map_err(std::io::Error::other)?;
            return Ok(carry.keep());
        }
    }
    std::fs::copy(from, to)?;
    Ok(carry.keep())
}

/// The path of `file` from `dir`, when it is in there.
fn inside(file: &Path, dir: &Path) -> Option<String> {
    let rel = file.canonicalize().ok()?.strip_prefix(here(dir).canonicalize().ok()?).ok()?.to_string_lossy().replace('\\', "/");
    Some(rel)
}

/// `file` by the variable for KiCad's own model folder, when it is one of those an installed KiCad
/// brought: every KiCad has them. A variable may be set to a folder of the user's own instead.
pub(super) fn stock(file: &Path) -> Option<String> {
    stock_in(file, &coppercraft_models::kicad_folders(), coppercraft_models::expand)
}

fn stock_in(file: &Path, installed: &[PathBuf], expand: impl Fn(&str) -> Option<PathBuf>) -> Option<String> {
    let rest = installed.iter().find_map(|dir| inside(file, dir))?;
    STOCK.iter().map(|v| format!("${{{v}}}/{rest}")).find(|name| expand(name).is_some_and(|f| same_file(&f, file)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_taken_however_it_is_written() {
        let part = |m: &str| Part { model3d: m.into(), ..Default::default() };
        let named = Named::of([Some(Contents { parts: vec![part("./Models/x/../Box.step"), part("models/lid.wrl"), part("/far/models/a.step")], ..Default::default() })]);
        for name in ["models/box.step", "models/lid.step", "models/lid.stp"] { assert!(named.has(name), "{name}") }
        assert!(!named.has("models/a.step"));
        assert_eq!(named.stem("box", b"x"), "box");
        assert_eq!(Named::of([None]).stem("box", b"x").len(), "box-12345678".len());
    }

    #[test]
    fn the_folder_of_a_bare_file_name_is_read() {
        // Tests run in the folder of the crate.
        assert_eq!(spelled(Path::new(""), "cargo.toml"), ["Cargo.toml"]);
        assert_eq!(inside(Path::new("Cargo.toml"), Path::new("")).as_deref(), Some("Cargo.toml"));
        assert_eq!(folder(Path::new("L.cclib")), Path::new("."));
    }

    #[test]
    fn a_library_not_written_leaves_no_copies_and_kicads_own_models_are_not_copied() {
        let dir = tempfile::tempdir().unwrap();
        let at = |f: &str| dir.path().join(f);
        for d in ["far", "lib"] { std::fs::create_dir(at(d)).unwrap() }
        std::fs::write(at("far/a.step"), "ISO-10303-21;").unwrap();
        let whole = at("far/a.step").to_string_lossy().into_owned();
        let mut carry = Carry::from_to(None, &at("lib/x.cclib"));
        let mut m = whole.clone();
        carry.take([&mut m], true);
        assert_eq!(m, "models/a.step");
        assert!(at("lib/models/a.step").is_file());
        drop(carry);
        assert!(!at("lib/models").exists());
        // The library cannot be written: its place is a folder.
        std::fs::create_dir(at("lib/x.cclib")).unwrap();
        let part = Part { model3d: whole, ..Default::default() };
        assert!(Carry::from_to(None, &at("lib/x.cclib")).write(&mut Contents { parts: vec![part], ..Default::default() }).is_err());
        assert!(!at("lib/models").exists());
        // KiCad 10's variable is on a folder of the user's own, and the others are where KiCad is.
        let expand = |name: &str| Some(at(&name.replace("${KICAD10_3DMODEL_DIR}", "lib").replace("${KICAD9_3DMODEL_DIR}", "far")));
        assert_eq!(stock_in(&at("far/a.step"), &[at("none"), at("far")], expand).as_deref(), Some("${KICAD9_3DMODEL_DIR}/a.step"));
        assert_eq!(stock_in(&at("far/a.step"), &[at("lib")], expand), None);
        assert_eq!(stock_in(&at("far/a.step"), &[at("far")], |_| Some(at("lib/a.step"))), None);
    }
}
