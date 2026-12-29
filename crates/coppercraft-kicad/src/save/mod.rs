//! Saving a design back into the KiCad project it came from. The files are read again as a
//! reference, each object of the design is compared with its twin there, and only what differs is
//! written. Then the new files are read once more, and what they do not say is reported.

mod board;
mod compare;
pub mod extra;
mod files;
mod gone;
mod item;
pub mod keep;
mod kept;
mod merge;
mod own;
pub mod over;
mod part;
mod restore;
mod shift;
mod sheet;
#[cfg(test)]
mod tests;

pub use extra::{Entry, Extra, settings_of};

use crate::project::{Age, BOARD, Fingerprints, Format, Given, SCHEMATIC, VARIANT, files as project_files, import_with};
use crate::sexpr::Doc;
use crate::util::read_text;
use compare::Report;
use coppercraft_model::Project;
use coppercraft_model::pcb::Component;
use item::Log;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub use keep::{pack, unpack};
pub use over::{Over, save_over};

/// What a test does to a text.
#[cfg(test)]
type Hurt = Box<dyn Fn(&str) -> String>;

#[cfg(test)]
thread_local! {
    /// What a test does to the board's text after it is written and before it is checked.
    static DAMAGE: std::cell::RefCell<Option<Hurt>> = const { std::cell::RefCell::new(None) };
}

/// Something of the design that is not in the KiCad files after a save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwritten {
    pub file: String,
    pub object: String,
    pub what: String,
}

/// What a save wrote.
#[derive(Debug, Clone, Default)]
pub struct Saved {
    /// All the files of the project in the new folder.
    pub files: Vec<PathBuf>,
    /// Those that differ from the originals, by their path from the project's folder.
    pub changed: Vec<String>,
    pub warnings: Vec<String>,
    /// What of the design the files do not say.
    pub unwritten: Vec<Unwritten>,
    /// What the original board has and the new one has not, as it was deleted here: show this before
    /// the originals are replaced.
    pub taken_out: Vec<String>,
}

/// Save `project` into a copy of the KiCad project `source`, which it was imported from, in the new
/// or empty folder `dir`. The originals are only read. What was not changed keeps its bytes. `read` is
/// what the import gave as [`crate::project::Imported::read`]: files that differ from it are refused, as the
/// work done in KiCad since would be lost.
pub fn save_into(project: &Project, source: &Path, read: &Fingerprints, dir: &Path) -> Result<Saved, String> {
    let (pcb, ..) = project_files(source)?;
    let root = std::path::absolute(&pcb).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let dir = files::target(&root, dir)?;
    let lost: Vec<String> = read.keys().filter(|f| !root.join(f).is_file()).cloned().collect();
    if !lost.is_empty() {
        return Err(done_since(&[], &lost, &[]));
    }
    // Read once: the text that is changed has to be the one the reference is made from.
    let text = if pcb.exists() { Some(read_text(&pcb)?) } else { None };
    let was = import_with(source, Given { board: text.as_deref(), ..Given::default() }).map_err(|e| format!("nothing was written: {e}"))?;
    if was.read != *read {
        let only = |a: &Fingerprints, keep: &dyn Fn(&str, &str) -> bool| a.iter().filter(|(f, h)| keep(f, h)).map(|(f, _)| f.clone()).collect::<Vec<_>>();
        let changed = only(&was.read, &|f, h| read.get(f).is_some_and(|o| o != h));
        let (new, gone) = (only(&was.read, &|f, _| !read.contains_key(f)), only(read, &|f, _| !was.read.contains_key(f)));
        return Err(done_since(&changed, &gone, &new));
    }
    // What the import command did to the design is no edit.
    let project = &*restore::design(project, &was.project);
    let (mut out, mut log) = (Saved::default(), Log::default());
    let file = pcb.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = pcb.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut sheets = sheet::save(&was, project, &name, &root, text.as_deref())?;
    for (path, _) in &sheets.texts {
        if let Some(old) = was.sheets.iter().find(|s| s.path == *path) {
            may_change(&path.file_name().unwrap_or_default().to_string_lossy(), &old.text, &SCHEMATIC)?;
        }
    }
    let boards = (was.project.boards.first(), project.boards.first());
    let mut new = None;
    if let (Some(a), Some(b), Some(text)) = (boards.0, boards.1, &text) {
        let (off, now_off) = (not_fitted(&was.project), not_fitted(project));
        let fitted = |now: bool, c: &Component| !(if now { &now_off } else { &off }).contains(&c.designator);
        let path = |c: &Component| sheets.paths.get(&c.designator).cloned();
        let saved = board::save(text, a, b, &was.net_names, &board::Extra { fitted: &fitted, path: &path }, &mut log)?;
        #[cfg(test)]
        let saved = DAMAGE.with(|d| d.borrow().as_ref().map(|f| f(&saved))).unwrap_or(saved);
        if saved != *text {
            may_change(&file, text, &BOARD)?;
            new = Some(saved);
        }
    }
    let again = if new.is_some() || !sheets.texts.is_empty() {
        let given = Given { board: new.as_deref().or(text.as_deref()), sheets: sheets.texts.iter().cloned().collect() };
        Some(import_with(source, given).map_err(|e| format!("nothing was written: the changed KiCad files could not be read again; please report this: {e}"))?)
    } else {
        None
    };
    let again = again.as_ref().unwrap_or(&was);
    let mut r = Report { file: &file, out: vec![], nets: vec![] };
    if let (Some(a), Some(b), Some(c)) = (boards.0, boards.1, again.project.boards.first()) {
        compare::board(a, b, c, &log, &mut r);
        if let (Some(old), Some(new)) = (&text, &new) {
            kept::board(old, new, &log, &mut r)?;
        }
        out.taken_out = gone::from_board(a, b, c);
    }
    sheet::compare::sheets(&was, project, again, &sheets, &mut r);
    compare::project(&was.project, project, &again.project, &mut r);
    if !r.nets.is_empty() {
        let more = if r.nets.len() > 5 { format!(" and {} more", r.nets.len() - 5) } else { String::new() };
        return Err(format!("nothing was written: the nets in the KiCad files would not be the nets here: {}{more}; check them (Update PCB), or export the project as new KiCad files", r.nets.iter().take(5).cloned().collect::<Vec<_>>().join("; ")));
    }
    out.unwritten = r.out;
    out.warnings = log.warnings;
    out.warnings.append(&mut sheets.log.warnings);
    let changed: Vec<(PathBuf, String)> = new.into_iter().map(|text| (root.join(&file), text)).chain(sheets.texts).chain(sheets.more).collect();
    // A sheet that nothing opens any more is not in the copy.
    let gone: Vec<PathBuf> = was.sheets.iter().map(|s| s.path.clone()).filter(|p| !again.sheets.iter().any(|s| s.path == *p) && !sheets.files.iter().flatten().any(|f| f == p)).collect();
    files::Copy { root: &root, files: &was.files, changed: &changed, gone: &gone }.write(&dir, &mut out)?;
    Ok(out)
}

/// The refusal of a save when files are not as they were at the import.
fn done_since(changed: &[String], gone: &[String], new: &[String]) -> String {
    let all = |names: &[String], what: [&str; 2]| (!names.is_empty()).then(|| format!("{} {}", names.join(", "), what[usize::from(names.len() > 1)]));
    let said = [all(changed, ["was changed", "were changed"]), all(gone, ["is not used or not there any more", "are not used or not there any more"]), all(new, ["is new", "are new"])];
    format!("nothing was written: the KiCad project is not as it was when it was imported: {}; the save would lose what was done there, so import the project again (project.import_kicad) and make your changes in that, or keep this design as new KiCad files in another folder (export.kicad)", said.into_iter().flatten().collect::<Vec<_>>().join("; "))
}

/// Whether a file of this format can be changed: what is written is as KiCad 10 has it.
fn may_change(file: &str, text: &str, format: &Format) -> Result<(), String> {
    let version = Doc::parse(text)?.root().value("version").and_then(|v| v.parse().ok()).unwrap_or(0);
    match format.age(version) {
        Age::Newer(v) => Err(format!("nothing was written: {file} was saved by a newer KiCad (format {v}) than this version can write; update CopperCraft, or export the project as new KiCad files")),
        Age::Of(v @ ..=9) => Err(format!("nothing was written: {file} is a KiCad {v} file, and only KiCad 10 files can be saved back; open the project in KiCad 10, save the board and every sheet there, and import it again")),
        Age::Of(_) => Ok(()),
    }
}

/// The designators of the parts that KiCad is told not to fit.
fn not_fitted(p: &Project) -> HashSet<String> {
    p.variants.iter().filter(|v| v.name == VARIANT).flat_map(|v| v.as_written().not_fitted).collect()
}
