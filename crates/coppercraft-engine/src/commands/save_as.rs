//! Save As: the project to a new place, bringing its libraries and job files, and no more of
//! the old folder than that.

use super::{carry::Named, vcs};
use crate::altium_kept;
use crate::{Command, Error, params};
use coppercraft_engine_core::{MovedModels, ProjectLib};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_SAVE_AS, &PROJECT_SAVE_COPY]
}

/// How many names of files left behind a result lists; the count is always the full one.
const LEFT_LISTED: usize = 100;

fn ext_is(path: &Path, exts: &[&str]) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| exts.iter().any(|e| x.eq_ignore_ascii_case(e)))
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    all.sort();
    all
}

/// A path that stays inside the folder it is relative to.
fn stays_inside(p: &Path) -> bool {
    p.components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// The 3D model files the parts of `lib` name beside it.
fn library_models(lib: &Path) -> Vec<PathBuf> {
    let parts = coppercraft_parts::cclib::load(lib).unwrap_or_default();
    parts.iter().flat_map(|p| p.models()).filter(|m| !m.starts_with("${") && stays_inside(Path::new(m))).map(|m| lib.with_file_name(m)).collect()
}

/// The files of the old project folder that Save As brings along, as paths inside it: part
/// libraries with the 3D models their parts name, Export Set and rules files, git's ignore and
/// attributes lists, sheet templates, and the libraries the project lists by a path inside its
/// folder. Nothing else: the folder may be Documents. The project's own library (`own_lib`) is
/// left out, as it is written again under the new name, but its models are in.
fn carried(s: &crate::Session, old_dir: &Path, own_lib: Option<&Path>) -> Vec<PathBuf> {
    let top = files_in(old_dir).into_iter().filter(|f| ext_is(f, &[coppercraft_parts::cclib::EXT, "ccoutjob", "outjob", "ccrules"]) || f.file_name().is_some_and(|n| n == ".gitignore" || n == ".gitattributes"));
    let templates = files_in(&old_dir.join("templates")).into_iter().filter(|f| ext_is(f, &[coppercraft_model::frame::EXT]));
    let listed = s.project.libraries.iter().filter(|l| l.url.is_empty()).map(|l| Path::new(&l.path)).filter(|p| stays_inside(p)).map(|p| old_dir.join(p));
    let mut files: Vec<PathBuf> = top.chain(templates).chain(listed).collect();
    let models: Vec<PathBuf> = files.iter().filter(|f| ext_is(f, &[coppercraft_parts::cclib::EXT])).flat_map(|f| library_models(f)).collect();
    files.extend(models);
    let mut all: Vec<PathBuf> = files.into_iter().filter(|f| f.is_file() && Some(f.as_path()) != own_lib).filter_map(|f| f.strip_prefix(old_dir).ok().map(Path::to_path_buf)).collect();
    all.sort();
    all.dedup();
    all
}

fn is_model(file: &Path) -> bool {
    ext_is(file, &["step", "stp", "wrl"])
}

/// Copy the `carried` files into `to` without overwriting anything there; returns the files copied,
/// and the libraries that came along with what each now calls its models.
fn copy_carried(from: &Path, to: &Path, carried: &[PathBuf]) -> std::io::Result<(Vec<PathBuf>, Moved)> {
    let (mut copied, mut moved) = (vec![], vec![]);
    let (libs, rest): (Vec<&PathBuf>, Vec<&PathBuf>) = carried.iter().partition(|f| ext_is(f, &[coppercraft_parts::cclib::EXT]));
    for rel in libs {
        let (old, file) = (from.join(rel), to.join(rel));
        let models = if file.exists() {
            MovedModels { from: old.parent().map(Path::to_path_buf), file, paths: Default::default(), made: vec![] }
        } else {
            copied.push(file.clone());
            super::carry::bring(&old, &file, &from.join("models"))?
        };
        copied.extend(models.made.iter().cloned());
        moved.push((old, models));
    }
    let mut named = std::collections::BTreeMap::new();
    for rel in rest {
        let dst = to.join(rel);
        // Nor may one pass for a model that a library there misses, or may miss if it cannot be read: the project's own library brings what it needs.
        if is_model(rel) && rel.ancestors().skip(1).any(|dir| {
            let named = named.entry(dir).or_insert_with(|| Named::in_folder(&to.join(dir), |_, _| ()));
            rel.strip_prefix(dir).is_ok_and(|name| named.may_have(&name.to_string_lossy()))
        }) && !dst.exists() { continue }
        // A model brought with its library may have another name now.
        if dst.exists() || is_model(rel) && !super::carry::spelled(to, &rel.to_string_lossy().replace('\\', "/")).is_empty() {
            continue;
        }
        if let Some(dir) = dst.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::copy(from.join(rel), &dst)?;
        copied.push(dst);
    }
    Ok((copied, moved))
}

/// What stays in the old folder: everything in it, and in the folders files were carried from,
/// that the new place did not get. Folders are named with a `/` and not read; git's data,
/// autosaves, outputs and the old project file (saved under the new name) are not news.
fn left_behind(old_dir: &Path, new_dir: &Path, carried: &[PathBuf], renamed: &[&Path]) -> Vec<String> {
    let mut folders: std::collections::BTreeSet<&Path> = carried.iter().flat_map(|c| c.ancestors().skip(1)).collect();
    // The save writes these itself, with only what the project uses.
    folders.extend(["", "models", "images", coppercraft_altium_import::kept::DIR].map(Path::new).into_iter().filter(|f| new_dir.join(f).is_dir()));
    let mut left = vec![];
    for folder in &folders {
        for path in files_in(&old_dir.join(folder)) {
            let Ok(rel) = path.strip_prefix(old_dir) else { continue };
            let name = rel.to_string_lossy().replace('\\', "/");
            let ours = folder.as_os_str().is_empty() && (matches!(name.as_str(), ".git" | ".coppercraft" | "Project Outputs" | ".DS_Store") || renamed.contains(&path.as_path()));
            if ours || new_dir.join(rel).is_file() || folders.contains(rel) {
                continue;
            }
            left.push(if path.is_dir() { format!("{name}/") } else { name });
        }
    }
    left.sort();
    left
}

/// The visible `.ccprj` files in `dir`.
fn projects_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    entries.flatten().map(|e| e.path()).filter(|p| {
        p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ccprj")) && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
    }).collect()
}

/// Add a short line to a save's `note`, beside one it already has.
pub(super) fn add_note(out: &mut serde_json::Value, note: &str) {
    let old = out.get("note").and_then(serde_json::Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
    let text = match old {
        Some(old) => format!("{old} {note}"),
        None => note.to_string(),
    };
    out["note"] = json!(text);
}

/// Add the `note` of a save that first put copies of the Altium files beside the project.
pub(super) fn tell_copies(out: &mut serde_json::Value, first: bool, file: &Path) {
    if first && let Some(note) = altium_kept::told(file) {
        add_note(out, &note);
    }
}

/// The file this session's project was opened from or last saved to.
fn current(s: &crate::Session) -> Option<PathBuf> {
    s.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok()).and_then(|p| p.canonicalize().ok())
}

/// Whether a save to `dest` would replace a file that is not this project's own.
fn replaces(s: &crate::Session, dest: &Path) -> bool {
    dest.is_file() && dest.canonicalize().ok() != current(s)
}

/// Whether `dest` is in the folder of the project this session was opened from or last saved to.
fn in_own_folder(s: &crate::Session, dest: &Path) -> bool {
    let dir = |p: &Path| {
        let folder = if p.is_dir() { p } else { p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")) };
        folder.canonicalize().ok()
    };
    s.path.as_deref().and_then(dir).is_some_and(|own| dir(dest).as_ref() == Some(&own))
}

/// Save the project to `path`, over another project's file when that is what it is. Returns the
/// file written, and a line for each thing done here that the user would not expect: a file that
/// should have gone to the Trash and is still there, a document that made way for somebody else's.
/// `lib` is written with it: all of the files are, or none, and then the design is as it was. Last
/// comes what [`crate::Session::follow_models`] is to be told once the project is at its new place.
pub(super) fn save_to(s: &mut crate::Session, path: &Path, mut lib: Option<&mut ProjectLib>) -> crate::Result<(PathBuf, Vec<String>, Option<MovedModels>)> {
    s.moved_models.clear();
    let carry = lib.as_mut().map(|l| {
        let mut carry = super::carry::Carry::from_to(s.own_dir(), &l.path);
        carry.same = s.same_files.clone();
        carry.take(l.contents.models_mut(), true);
        carry
    });
    let (file, said) = write_to(s, path, lib.as_deref())?;
    Ok((file, said, carry.map(|c| c.keep())))
}

fn write_to(s: &mut crate::Session, path: &Path, lib: Option<&ProjectLib>) -> crate::Result<(PathBuf, Vec<String>)> {
    use coppercraft_model::file;
    let refuse = |e: file::Error| Error::Refused(e.to_string());
    let dest = file::destination(&s.project, path).map_err(refuse)?;
    let text = lib.map(|l| coppercraft_parts::cclib::text_with(&l.contents.parts, &l.contents.footprints)).unwrap_or_default();
    let library = lib.map(|l| (l.path.as_path(), text.as_str()));
    s.keep_ids();
    let before = (s.project.clone(), s.undo.clone(), s.redo.clone());
    if let Some(lib) = lib {
        s.list_project_lib(&lib.path);
    }
    // Before the `.ccprj` that lists them, so that a save which stops halfway leaves none without.
    let project = ext_is(&dest, &["ccprj"]);
    let lacks = if project { altium_kept::before_save(s, &dest) } else { None };
    if replaces(s, &dest) {
        s.way = None;
        let saved = file::save_replacing_with(&s.project, path, library).map_err(|e| {
            s.project = before.0;
            refuse(e)
        })?;
        s.project.left.know(&dest, &[]);
        let mut said = saved.warnings;
        said.extend(remember_originals(s, &saved.file));
        said.extend(lacks);
        if project {
            altium_kept::after_save(s, &saved.file);
        }
        return Ok((saved.file, said));
    }
    let renamed = s.make_way(&dest);
    s.keep_ids();
    let saved = match file::save_own_with(&s.project, path, &s.trash, library) {
        Ok(saved) => saved,
        Err(e) => {
            (s.project, s.undo, s.redo) = before;
            s.way = None;
            // What it could not put back is its own work, not another program's.
            if let file::Error::Partly { files, .. } = &e {
                s.on_disk.wrote(files);
            }
            return Err(refuse(e));
        }
    };
    s.project.left = saved.left;
    let mut said = saved.warnings;
    said.extend(renamed.into_iter().map(|(was, now)| format!("{was}, which is new here, is now called {now}: the project on disk has another {was}")));
    said.extend(remember_originals(s, &saved.file));
    said.extend(lacks);
    if project {
        altium_kept::after_save(s, &saved.file);
    }
    Ok((saved.file, said))
}

/// Keep on this computer where the Altium originals are, when the project just saved as `file` does
/// not say it. What to say when that fails.
fn remember_originals(s: &crate::Session, file: &Path) -> Vec<String> {
    let (Some(link), Some(store)) = (s.project.altium.as_ref().filter(|_| ext_is(file, &["ccprj"])), &s.altium_originals) else { return vec![] };
    let e = link.remember(store, file).err().map(|e| e.to_string()).or_else(|| crate::altium_exports::saved_as(&s.project, link, store, &crate::altium_exports::holder(s), file).err());
    e.map(|e| format!("where the Altium files are could not be kept in {} ({e}). Once the project is opened again, give project.find_altium that place as `source`", store.display())).into_iter().collect()
}

/// What a save to `path` had no place for, though it was saved.
pub(super) fn not_saved(s: &crate::Session, path: &Path) -> Vec<String> {
    let lone = !ext_is(path, &["ccprj"]);
    let link = s.project.altium.as_ref().filter(|_| lone).map(|l| format!("{} holds one document and not the link to the Altium file it came from, {}. Once it is opened again, export.altium needs that file as `source`; save it as a project (.ccprj) to keep the link", path.file_name().unwrap_or_default().to_string_lossy(), l.path.display()));
    let kicad = s.project.kicad.as_ref().filter(|_| lone).map(|l| format!("{} holds one document and not the link to the KiCad project it came from, {}. Save it as a project (.ccprj) to keep the link", path.file_name().unwrap_or_default().to_string_lossy(), l.path.display()));
    link.into_iter().chain(kicad).collect()
}

/// Refuse to replace a file that is not this project's own unless `overwrite` asks for it: from
/// the CLI or MCP nothing else asks first, and the other project's documents are removed.
fn check_replace(s: &crate::Session, dest: &Path, overwrite: bool) -> crate::Result<()> {
    if overwrite || !replaces(s, dest) {
        return Ok(());
    }
    Err(Error::Refused(format!(
        "nothing was saved: {} already exists and this project was not opened from it. Choose another name or folder, open it with project.open to work on it, or pass \"overwrite\": true to replace it and its sheets and boards",
        dest.display()
    )))
}

/// Refuse a copy onto the open project's own file: that is a save, and Save Copy As leaves the
/// open project where it was.
fn check_copy(s: &crate::Session, dest: &Path) -> crate::Result<()> {
    if current(s).is_none() || !dest.is_file() || replaces(s, dest) {
        return Ok(());
    }
    Err(Error::Refused(format!(
        "nothing was saved: {} is the open project's own file. Use Save (project.save) instead, or choose another name or folder",
        dest.display()
    )))
}

/// Of a save over files that something else changed, to put in its result: what it did to each
/// document. Asked before the save. Nothing for any other save.
pub(super) fn over(s: &crate::Session, dest: &Path) -> Option<crate::Fate> {
    (dest.is_file() && !replaces(s, dest) && !s.changed_on_disk().is_empty()).then(|| s.fate_on_disk())
}

/// Tell in the result of a save what [`over`] found.
pub(super) fn tell(out: &mut serde_json::Value, fate: Option<crate::Fate>) {
    let Some(fate) = fate else { return };
    if !fate.kept.is_empty() && let Some(warnings) = out["warnings"].as_array_mut() {
        let why = if fate.unsure { "it is not in what is open here" } else { "added on disk since it was opened here" };
        warnings.push(json!(format!("{} stayed in the project: {why}", fate.kept.join(", "))));
    }
    if !fate.unsure && let Some(project) = &fate.project && let Some(warnings) = out["warnings"].as_array_mut() {
        warnings.push(json!(format!("{project} itself had changed on disk too (its {}), and now has what is open here", crate::Fate::PROJECT_HOLDS)));
    }
    for (key, files) in [("replaced", fate.project.into_iter().chain(fate.replaced).collect()), ("trashed", fate.trashed), ("taken_out", fate.out), ("kept", fate.kept)] {
        if !files.is_empty() {
            out[key] = json!(files);
        }
    }
}

/// Refuse to save over what another program or git wrote to this project's files since they were
/// read, unless `overwrite` asks for it.
pub(super) fn check_disk(s: &crate::Session, dest: &Path, overwrite: bool) -> crate::Result<()> {
    if overwrite || replaces(s, dest) || !dest.is_file() && !in_own_folder(s, dest) {
        return Ok(());
    }
    let changed = s.changed_on_disk();
    if changed.is_empty() {
        return Ok(());
    }
    let fate = s.fate_on_disk();
    if fate.unsure {
        return Err(Error::Refused(format!(
            "nothing was saved: {} If nobody else worked on this project since, pass \"overwrite\": true to project.save. If somebody may have, save this one elsewhere with project.save_as and compare the two, or open the project again with project.open to go on from its files (the recovered work is lost). A save with \"overwrite\": true {}. It is asked once",
            crate::Fate::UNSURE, fate.text()
        )));
    }
    let fate = fate.text();
    let also = if fate.is_empty() { String::new() } else { format!(". That {fate}") };
    Err(Error::Refused(format!(
        "nothing was saved: {} changed on disk since this project was opened, by another program or git, and saving would undo that. Open the project again with project.open to take those changes (edits made here since the last save are lost), save this one elsewhere with project.save_as, or pass \"overwrite\": true to project.save to keep what is open here{also}",
        changed.join(", ")
    )))
}

/// Refuse a save to a new place in a folder that holds another project: sheets and boards are
/// named after themselves, so the two projects would write to the same files. `dest` is the
/// file the save would write; saving to the project's current file is always allowed.
pub(super) fn check_folder(s: &crate::Session, dest: &Path, overwrite: bool) -> crate::Result<()> {
    check_replace(s, dest, overwrite)?;
    if !dest.extension().is_some_and(|x| x.eq_ignore_ascii_case("ccprj")) {
        return Ok(());
    }
    let real = |p: &Path| p.canonicalize().ok();
    let dest_real = real(dest);
    if dest_real.is_some() && dest_real == current(s) {
        return Ok(());
    }
    let dir = dest.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Some(other) = projects_in(dir).into_iter().find(|p| dest_real.is_none() || real(p) != dest_real) else { return Ok(()) };
    let stem = dest.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let own = (1..).map(|n| if n == 1 { stem.clone() } else { format!("{stem}-{n}") }).map(|n| dir.join(&n)).find(|d| !d.exists() || d.is_dir() && projects_in(d).is_empty());
    let suggestion = own.map(|d| d.join(format!("{stem}.ccprj"))).unwrap_or_default();
    Err(Error::Refused(format!(
        "nothing was saved: this folder already holds `{}`, and two projects in one folder would write to the same sheets and boards. Save it in a folder of its own, such as {}",
        other.file_name().unwrap_or_default().to_string_lossy(),
        suggestion.display()
    )))
}

/// Refuse, before anything is written, a save to `to` that would lose library parts: the library
/// there (or one copied there from the old folder) must take the design's parts, and the old
/// project's own library must be readable, or its parts would be left behind. Returns the project's
/// own library for the new place.
fn check_libs(s: &mut crate::Session, to: &Path, old_dir: Option<&Path>, old_lib: Option<&Path>, overwrite: bool, copy: bool) -> crate::Result<Option<ProjectLib>> {
    let name = s.project.name.clone();
    super::name_from_path(s, to);
    let dest = coppercraft_model::file::destination(&s.project, to).map_err(|e| Error::Refused(e.to_string()));
    s.project.name = name;
    let dest = dest?;
    if copy {
        check_copy(s, &dest)?;
    }
    check_folder(s, &dest, overwrite)?;
    check_disk(s, &dest, overwrite)?;
    let new_lib = dest.with_extension(coppercraft_parts::cclib::EXT);
    // The library's footprints that no part names come along too.
    let mut alone = vec![];
    if let Some(old) = old_lib.filter(|f| *f != new_lib && f.is_file()) {
        alone = coppercraft_parts::cclib::read(old).map_err(|e| Error::Refused(format!("nothing was saved: cannot read {}: {e}, so its parts would be left behind. Mend the file or move it elsewhere, then save again", old.display())))?.footprints;
    }
    let file = new_lib.file_name().unwrap_or_default();
    let copied = old_dir.filter(|_| !new_lib.is_file() && old_lib.and_then(Path::file_name) != Some(file)).map(|d| d.join(file)).filter(|f| f.is_file());
    s.project_lib_from(&new_lib, copied.as_deref().unwrap_or(&new_lib), alone)
}

/// The library files a save to a new place brought along: where each was, and the one there now.
type Moved = Vec<(PathBuf, MovedModels)>;

/// Save the project to the new place in `v` and move the session there; the result, where the
/// session was before, and the libraries that moved with it. The autosaves are left to the caller. When it fails the session stays
/// as it was.
fn save_elsewhere(s: &mut crate::Session, v: serde_json::Value, copy: bool) -> crate::Result<(serde_json::Value, Option<PathBuf>, Moved)> {
    let (project, path, on_disk) = (s.project.clone(), s.path.clone(), s.on_disk.clone());
    s.way = None;
    let moved = move_to(s, v, copy);
    if moved.is_err() {
        if s.path != path {
            s.on_disk = on_disk;
        }
        // Reading the parts again would drop the unplaced ones of a project with no folder yet.
        let reload = path.is_some() && s.path != path;
        s.put_back(project);
        s.path = path;
        if reload {
            s.load_project_parts();
        }
    }
    moved
}

fn move_to(s: &mut crate::Session, v: serde_json::Value, copy: bool) -> crate::Result<(serde_json::Value, Option<PathBuf>, Moved)> {
    #[derive(Deserialize)]
    struct A { path: PathBuf, #[serde(default)] overwrite: bool }
    let a: A = params("project.save_as", v)?;
    let old_dir = s.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok()).and_then(|f| f.parent().map(Path::to_path_buf)).and_then(|d| d.canonicalize().ok());
    let old = s.path.clone();
    let old_lib = s.project_lib_path();
    let mut lib = check_libs(s, &a.path, old_dir.as_deref(), old_lib.as_deref(), a.overwrite, copy)?;
    s.project.libraries.retain(|l| !(l.name == "project" && l.url.is_empty()));
    if let Some(dir) = a.path.parent().filter(|d| !d.as_os_str().is_empty() && a.path.extension().is_some()) {
        std::fs::create_dir_all(dir).map_err(|e| Error::Refused(format!("could not make the folder {}: {e}", dir.display())))?;
    } else if a.path.extension().is_none() {
        std::fs::create_dir_all(&a.path).map_err(|e| Error::Refused(format!("could not make the folder {}: {e}", a.path.display())))?;
    }
    super::name_from_path(s, &a.path);
    let fate = coppercraft_model::file::destination(&s.project, &a.path).ok().and_then(|to| over(s, &to));
    let mut absent = s.sheets_not_opened();
    let first_copies = coppercraft_model::file::destination(&s.project, &a.path).is_ok_and(|to| altium_kept::first_copies(&to));
    let (path, kept, models) = save_to(s, &a.path, lib.as_mut())?;
    let still = coppercraft_model::file::sheets_not_opened(&s.project, &path);
    absent.retain(|n| !still.contains(n));
    let new_dir = path.parent().unwrap_or(Path::new(".")).canonicalize().unwrap_or_else(|_| path.parent().unwrap_or(Path::new(".")).to_path_buf());
    // The old project's own library was written under the new name, not carried.
    let own_lib = old_lib.as_deref().map(|l| l.canonicalize().unwrap_or_else(|_| l.to_path_buf()));
    let (mut copied, mut left, mut moved) = (vec![], vec![], vec![]);
    if let Some(old_dir) = old_dir.filter(|d| *d != new_dir) {
        let carried = carried(s, &old_dir, own_lib.as_deref());
        (copied, moved) = copy_carried(&old_dir, &new_dir, &carried)
            .map_err(|e| Error::Refused(format!("saved to {}, but copying the project's other files from {} stopped: {e}", path.display(), old_dir.display())))?;
        let old_file = current(s);
        let orders = old_file.as_deref().map(coppercraft_model::change_order::path_of);
        let comments = old_file.as_deref().map(coppercraft_model::review::path_of);
        let renamed: Vec<&Path> = [old_file.as_deref(), own_lib.as_deref(), orders.as_deref(), comments.as_deref()].into_iter().flatten().collect();
        left = left_behind(&old_dir, &new_dir, &carried, &renamed);
    }
    let comments = super::review::saved(s, old.as_deref(), &path);
    let (repo, driver) = vcs::ensure_repo(&path)?;
    s.path = Some(path.clone());
    if let Some(models) = models {
        copied.extend(models.made.iter().cloned());
        // The open project goes on where it was after a copy.
        if !copy { s.follow_models(models) }
    }
    copied.sort();
    if let Some(lib) = lib {
        s.wrote_project_lib(lib);
    }
    s.see_disk();
    s.load_project_parts();
    let count = left.len();
    let warnings: Vec<String> = not_saved(s, &path).into_iter().chain(kept)
        .chain(absent.iter().map(|n| format!("{n} was missing when the project was opened, so it is not in the project saved here, and Update PCB there takes its parts off the board. To bring it along, put its file back, open the old project and save it here again")))
        .chain(s.tell_clashes(true))
        .chain(comments)
        .collect();
    left.truncate(LEFT_LISTED);
    let mut out = json!({"path": path, "copied": copied, "left_behind": left, "left_behind_count": count, "new_repository": repo, "warnings": warnings});
    tell(&mut out, fate);
    tell_copies(&mut out, first_copies, &path);
    if driver {
        add_note(&mut out, super::vcs::DRIVER_NOTE);
    }
    super::kicad_keep::after_save(s, old.as_deref(), &mut out);
    Ok((out, old, moved))
}

cmd!(PROJECT_SAVE_AS, "project.save_as", "Save Project As", "Save the project under a new name or in a new folder (`path`: a .ccprj, or a folder for <name>.ccprj) and carry on working there. A folder holds one project, so a folder that already has another is refused, and so is a file that already exists unless `overwrite` is true. Only the project's own files come along from the old folder: its sheets, boards and 3D models, part libraries (.cclib) with the 3D models their parts name, Export Set and rules files, sheet templates and git's ignore list. Notes, datasheets, git history, autosaves, Project Outputs and anything else there stay where they are: `left_behind` names them (the first 100, folders ending in `/`; `left_behind_count` is how many), so copy by hand what you still want. Files already at the new place are kept. A part or footprint open from a library that came along then saves into the copy; one from a library outside the project folder still saves there. A new folder outside any git repository becomes one. `note` says when the save sets up the merge driver of a git repository that was there before or first keeps copies of the Altium files.", edits: false, effect: Files,
    example: json!({"path": "/path/to/copy/design.ccprj"}),
    run: |s, v| {
        let (mut out, old, moved) = save_elsewhere(s, v, false)?;
        s.move_history();
        // Parts and footprints open from a library that came along now save into the copy.
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        for (id, file) in s.part_files.clone() {
            if let Some((_, new)) = moved.iter().find(|(old, _)| real(old) == real(&file)) {
                s.record_part_file(&id, &new.file);
            }
        }
        for (_, models) in moved {
            if s.part_files.values().any(|f| *f == models.file) { s.follow_models(models) }
        }
        s.dirty = false;
        if let Some(waiting) = crate::autosave::saved(s, old.as_deref()) {
            out["recovery"] = json!(waiting);
            out["next"] = json!(crate::autosave::get_back(s));
        }
        s.refresh_stamp();
        Ok(out)
    });

cmd!(PROJECT_SAVE_COPY, "project.save_copy", "Save Copy As", "Write a copy of the project to `path` (a .ccprj, or a folder for <name>.ccprj), with its libraries, Export Set and rules files as project.save_as copies them and the same `left_behind` list of what stayed (in a folder of its own: beside another project it is refused, and the open project's own file is refused too: use project.save for that), and keep working on the original: the open project, where it saves and its unsaved changes stay as they were. Use it for a snapshot to send or to try something in. `note` says when the save sets up the merge driver of a git repository that was there before or first keeps copies of the Altium files.", edits: false, effect: Files,
    example: json!({"path": "/path/to/snapshot/design.ccprj"}),
    run: |s, v| {
        let (project, path, dirty, on_disk) = (s.project.clone(), s.path.clone(), s.dirty, s.on_disk.clone());
        let copy = save_elsewhere(s, v, true);
        // The copy's files are new; the original's unsaved work, and its autosave, are as they were.
        if let Some(copy) = s.path.as_deref().filter(|p| copy.is_ok() && Some(*p) != path.as_deref()) {
            crate::autosave::discard(s, copy);
        }
        (s.project, s.path, s.dirty, s.on_disk) = (project, path, dirty, on_disk);
        s.load_project_parts();
        copy.map(|(out, ..)| out)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// Save Copy As writes the copy and leaves the open project where it was, unsaved changes included.
    #[test]
    fn save_copy_keeps_the_original_open() {
        let dir = std::env::temp_dir().join(format!("coppercraft-save-copy-{}", std::process::id()));
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("project.save", json!({"path": dir.join("a/orig.ccprj")})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        assert!(s.dirty);
        let r = s.run("project.save_copy", json!({"path": dir.join("b/snap.ccprj")})).unwrap();
        assert!(dir.join("b/snap.ccprj").exists(), "{r}");
        assert!(s.path.as_ref().unwrap().ends_with("a/orig.ccprj"), "{:?}", s.path);
        assert!(s.dirty);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Save Copy As onto the open project's own file is refused before anything is written: that
    /// file is the open project, so Save (project.save) is what writes it. Every spelling of the
    /// same path counts.
    #[test]
    fn a_copy_onto_the_open_projects_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("coppercraft-copy-own-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        let file = dir.join("a/orig.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        let refused = |s: &mut crate::Session, path: &std::path::Path| {
            let before = files(&dir.join("a"));
            for overwrite in [false, true] {
                let e = s.run("project.save_copy", json!({"path": path, "overwrite": overwrite})).unwrap_err().to_string();
                assert!(e.contains("open project") && e.contains("project.save") && e.contains("instead"), "{path:?}: {e}");
                assert_eq!(files(&dir.join("a")), before, "{path:?}: nothing written");
            }
            assert_eq!(s.path.as_deref(), Some(file.as_path()));
        };
        let relative = {
            let (from, to) = (std::env::current_dir().unwrap().canonicalize().unwrap(), file.canonicalize().unwrap());
            let (mut a, mut b) = (from.components().peekable(), to.components().peekable());
            while a.peek().is_some() && a.peek().map(|c| c.as_os_str()) == b.peek().map(|c| c.as_os_str()) {
                a.next();
                b.next();
            }
            let mut out = std::path::PathBuf::new();
            for _ in a {
                out.push("..");
            }
            for c in b {
                out.push(c.as_os_str());
            }
            out
        };
        let mut paths = vec![file.clone(), dir.join("a/../a/orig.ccprj"), relative];
        paths.push(dir.join("a"));
        #[cfg(unix)]
        {
            let link = dir.join("link");
            std::os::unix::fs::symlink(dir.join("a"), &link).unwrap();
            paths.push(link.join("orig.ccprj"));
            paths.push(link);
        }
        let upper = dir.join("a/ORIG.CCPRJ");
        if upper.is_file() {
            paths.push(upper);
        }
        for path in &paths {
            refused(&mut s, path);
        }
        // A folder holding two projects gives the command a name to add, and it is the open one.
        std::fs::copy(&file, dir.join("a/twin.ccprj")).unwrap();
        refused(&mut s, &dir.join("a"));
        std::fs::remove_dir_all(&dir).ok();
    }

    fn files(dir: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect()
    }

    #[cfg(unix)]
    #[test]
    fn save_as_carries_comments_when_git_cannot_be_set_up() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("coppercraft-save-as-attributes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("b")).unwrap();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("project.save", json!({"path": dir.join("a/one.ccprj")})).unwrap();
        s.run("review.add", json!({"board": 0, "at": [0, 0], "text": "kept"})).unwrap();
        let attrs = dir.join("b/.gitattributes");
        std::fs::write(&attrs, "*.txt text\n").unwrap();
        std::fs::set_permissions(&attrs, std::fs::Permissions::from_mode(0o444)).unwrap();
        // Permissions do not stop root.
        let protected = std::fs::OpenOptions::new().write(true).open(&attrs).is_err();
        let result = s.run("project.save_as", json!({"path": dir.join("b/two.ccprj")}));
        std::fs::set_permissions(&attrs, std::fs::Permissions::from_mode(0o644)).unwrap();
        if protected {
            let refusal = result.unwrap_err().to_string();
            assert!(refusal.contains("git repository"), "{refusal}");
            assert_eq!(coppercraft_model::review::load(&dir.join("b/two.ccprj")).unwrap().entries.len(), 1);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Two projects in one folder would share sheet and board files, so a save that would make
    /// that is refused before anything is written, and names a path that works.
    #[test]
    fn a_save_beside_another_project_is_refused() {
        let dir = std::env::temp_dir().join(format!("coppercraft-shared-folder-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("project.save", json!({"path": dir.join("orig.ccprj")})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        let before = files(&dir);
        for command in ["project.save_copy", "project.save_as", "project.save"] {
            let e = s.run(command, json!({"path": dir.join("orig copy.ccprj")})).unwrap_err().to_string();
            assert!(e.contains("orig.ccprj") && e.contains("folder of its own"), "{e}");
        }
        let mut other = crate::session();
        other.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        other.run("project.save", json!({"path": dir.join("new.ccprj")})).unwrap_err();
        assert_eq!(files(&dir), before, "nothing written or changed");
        assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_dir() && e.file_name().to_string_lossy().starts_with("orig")).count(), 0, "no folder made");
        assert!(s.dirty);
        // The suggested path works, and the plain save still does.
        s.run("project.save_copy", json!({"path": dir.join("orig copy/orig copy.ccprj")})).unwrap();
        s.run("project.save", json!({"path": dir.join("orig.ccprj")})).unwrap();
        s.run("project.save", json!({})).unwrap();
        // A folder that already holds two projects can still be saved where it was opened.
        std::fs::copy(dir.join("orig.ccprj"), dir.join("twin.ccprj")).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "10mm"]})).unwrap();
        s.run("project.save", json!({})).unwrap();
        s.run("project.save", json!({"path": dir.join("orig.ccprj")})).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    /// From the CLI or MCP nothing asks "replace?": a save onto a file that is not this
    /// project's own is refused until `overwrite` says so.
    #[test]
    fn a_save_never_replaces_another_project_unasked() {
        let dir = std::env::temp_dir().join(format!("coppercraft-replace-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let session = |sheet: &str| {
            let mut s = crate::session();
            s.run("sch.sheet.add", json!({"name": sheet})).unwrap();
            s
        };
        session("Theirs").run("project.save", json!({"path": dir.join("a/one.ccprj")})).unwrap();
        session("Lone").run("project.save", json!({"path": dir.join("b/lone.ccsch")})).unwrap();
        let before = files(&dir.join("a"));
        let lone = std::fs::read(dir.join("b/lone.ccsch")).unwrap();
        let mut s = session("Mine");
        for command in ["project.save", "project.save_as", "project.save_copy"] {
            for path in [dir.join("a/one.ccprj"), dir.join("a"), dir.join("b/lone.ccsch")] {
                let e = s.run(command, json!({"path": path})).unwrap_err().to_string();
                assert!(e.contains("overwrite"), "{command} {path:?}: {e}");
            }
        }
        assert_eq!(files(&dir.join("a")), before);
        assert_eq!(std::fs::read(dir.join("b/lone.ccsch")).unwrap(), lone);
        assert!(s.path.is_none());
        // Asked for, it replaces; after that the file is this project's own.
        s.run("project.save", json!({"path": dir.join("a/one.ccprj"), "overwrite": true})).unwrap();
        assert!(!dir.join("a/Theirs.ccsch").exists() && dir.join("a/Mine.ccsch").exists());
        s.run("project.save", json!({"path": dir.join("a/one.ccprj")})).unwrap();
        s.run("project.save", json!({"path": dir.join("a")})).unwrap();
        let mut again = crate::session();
        again.run("project.open", json!({"path": dir.join("a")})).unwrap();
        again.run("project.save", json!({"path": dir.join("a/one.ccprj")})).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }
}
