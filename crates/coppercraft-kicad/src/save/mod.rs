//! Saving a design back into the KiCad project it came from. The files are read again as a
//! reference, each object of the design is compared with its twin there, and only what differs is
//! written. Then the new files are read once more, and what they do not say is reported.

mod board;
mod compare;
mod custom;
pub mod extra;
mod files;
mod form;
mod gone;
mod item;
mod json;
pub mod keep;
mod kept;
pub(crate) mod merge;
mod own;
pub mod over;
mod part;
mod restore;
mod rules;
mod settings;
mod shift;
mod sheet;
mod stack;
mod told;
mod written;
#[cfg(test)]
mod tests;

use crate::project::{Age, BOARD, Fingerprints, Format, Given, SCHEMATIC, VARIANT, files as project_files, import_with, read_if_there};
use crate::sexpr::Doc;
use crate::util::read_text;
pub(crate) use sheet::nodes;
use compare::Report;
use coppercraft_model::pcb::{Board, Component};
use coppercraft_model::{KicadRemoved, Origin, Project};
use item::Log;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub use extra::{Entry, Extra, Taken, native_rules, settings_of};
pub use keep::{kept_fingerprints, manifest, pack, pack_if_changed, unpack};
pub use over::{Options, Over, save_over, save_over_with_options, save_over_with_sidecar};
pub use told::{Group, Unwritten, grouped};
pub use written::Written;

/// What a test does to a text.
#[cfg(test)]
type Hurt = Box<dyn Fn(&str) -> String>;

/// The text as a test wants it, `of` the file with this extension; "stack" is the board before its objects are written.
#[cfg(test)]
fn hurt(of: &str, text: String) -> String {
    DAMAGE.with(|d| d.borrow().as_ref().filter(|d| d.0 == of).map(|d| d.1(&text))).unwrap_or(text)
}

#[cfg(not(test))]
fn hurt(_: &str, text: String) -> String {
    text
}

#[cfg(test)]
thread_local! {
    /// What a test does to the text of the file with this extension after it is written and before it is checked.
    static DAMAGE: std::cell::RefCell<Option<(&'static str, Hurt)>> = const { std::cell::RefCell::new(None) };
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
    /// The KiCad objects that things of the design are now: tell the design once the files are in place.
    pub written: Written,
    /// The raw text of the objects this save took out of the board and sheet files, by file and uuid.
    pub removed_nodes: KicadRemoved,
}

/// The top-level nodes of `text` with an id, by that id.
fn nodes(text: &str) -> Result<BTreeMap<String, String>, String> {
    let doc = Doc::parse(text)?;
    Ok(doc.root().lists().filter_map(|n| Some((n.value("uuid")?.into_owned(), n.raw().to_string()))).collect())
}

/// What `text` has that `new` has not, by id, added to `out`.
fn removed_between(text: &str, new: &str, out: &mut BTreeMap<String, String>) -> Result<(), String> {
    let old = nodes(text)?;
    let now = nodes(new)?;
    for (uuid, raw) in old {
        if !now.contains_key(&uuid) {
            out.insert(uuid, raw);
        }
    }
    Ok(())
}

/// `root` and `path` as the fingerprints name a file of the project.
fn key_of(root: &Path, path: &Path) -> String {
    let (root, path) = (crate::project::plain(root), crate::project::plain(path));
    path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().replace('\\', "/")
}

/// The KiCad ids that objects of `project` have as origins in `file`.
fn origins_in(project: &Project, file: &str) -> HashSet<String> {
    let stream = |o: &Option<Origin>| o.as_ref().filter(|o| o.is_kicad() && o.file.replace('\\', "/") == file).map(|o| o.stream.clone());
    let mut out = HashSet::new();
    for b in &project.boards {
        out.extend(b.items.iter().filter_map(|i| stream(&i.origin)));
        for c in &b.components {
            out.extend(stream(&c.origin));
            out.extend(c.footprint.items.iter().filter_map(|i| stream(&i.origin)));
        }
    }
    for s in &project.sheets {
        out.extend(s.items.iter().filter_map(|i| stream(&i.origin)));
    }
    out
}

/// `text` with the kept nodes of `file` put back when objects of `project` have their ids again and
/// the file no longer has them. None when nothing is put back.
fn put_back(text: &str, file: &str, project: &Project, kept: &KicadRemoved) -> Result<Option<String>, String> {
    let Some(held) = kept.get(file) else { return Ok(None) };
    let has = nodes(text)?;
    let origins = origins_in(project, file);
    let add: Vec<&str> = held.iter().filter(|(u, _)| origins.contains(*u) && !has.contains_key(*u)).map(|(_, r)| r.as_str()).collect();
    if add.is_empty() {
        return Ok(None);
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let doc = Doc::parse(text)?;
    let at = doc.root().range().end - 1;
    // Put the nodes on their own lines before the closing bracket of the file.
    let start = text[..at].rfind('\n').map_or(at, |n| n + 1);
    let start = if text[start..at].trim().is_empty() { start } else { at };
    let mut out = String::with_capacity(text.len() + add.iter().map(|r| r.len() + 2).sum::<usize>());
    out.push_str(&text[..start]);
    if !out.ends_with('\n') {
        out.push_str(newline);
    }
    for raw in add {
        out.push('\t');
        out.push_str(raw);
        out.push_str(newline);
    }
    out.push_str(&text[start..]);
    Ok(Some(out))
}

/// Save `project` into a copy of the KiCad project `source`, which it was imported from, in the new
/// or empty folder `dir`. The originals are only read. What was not changed keeps its bytes. `read` is
/// what the import gave as [`crate::project::Imported::read`]: files that differ from it are refused, as the
/// work done in KiCad since would be lost.
pub fn save_into(project: &Project, source: &Path, read: &Fingerprints, dir: &Path) -> Result<Saved, String> {
    save_into_kept(project, source, read, dir, &KicadRemoved::new())
}

/// [`save_into`], with the raw text of the objects earlier saves took out (`kept`), so that undo can
/// put them back exactly as they were before the ordinary comparison.
pub fn save_into_kept(project: &Project, source: &Path, read: &Fingerprints, dir: &Path, kept: &KicadRemoved) -> Result<Saved, String> {
    let (pcb, pro, dru) = project_files(source)?;
    let root = std::path::absolute(&pcb).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let dir = files::target(&root, dir)?;
    let lost: Vec<String> = read.keys().filter(|f| !root.join(f).is_file()).cloned().collect();
    if !lost.is_empty() {
        return Err(done_since(&[], &lost, &[]));
    }
    // Read once: the text that is changed has to be the one the reference is made from.
    let text = if pcb.exists() { Some(read_text(&pcb)?) } else { None };
    let (settings, custom) = (read_if_there(&pro)?, read_if_there(&dru)?);
    let mut was = import_with(source, Given { board: text.as_deref(), settings: settings.as_deref(), rules: custom.as_deref(), ..Given::default() }).map_err(|e| format!("nothing was written: {e}"))?;
    if was.read != *read {
        let only = |a: &Fingerprints, keep: &dyn Fn(&str, &str) -> bool| a.iter().filter(|(f, h)| keep(f, h)).map(|(f, _)| f.clone()).collect::<Vec<_>>();
        let changed = only(&was.read, &|f, h| read.get(f).is_some_and(|o| o != h));
        let (new, gone) = (only(&was.read, &|f, _| !read.contains_key(f)), only(read, &|f, _| !was.read.contains_key(f)));
        return Err(done_since(&changed, &gone, &new));
    }
    let file = pcb.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // The files as they are on disk: the report and the check that a file was written compare with these.
    let disk_sheets: BTreeMap<PathBuf, String> = was.sheets.iter().map(|s| (s.path.clone(), s.text.to_string())).collect();
    let mut ref_text = text.clone();
    let mut put: HashMap<PathBuf, String> = HashMap::new();
    if let Some(t) = &ref_text
        && let Some(new) = put_back(t, &file, project, kept)?
    {
        ref_text = Some(new);
    }
    for s in &was.sheets {
        if let Some(new) = put_back(&s.text, &key_of(&root, &s.path), project, kept)? {
            put.insert(s.path.clone(), new);
        }
    }
    if !put.is_empty() || ref_text != text {
        was = import_with(source, Given { board: ref_text.as_deref(), settings: settings.as_deref(), rules: custom.as_deref(), sheets: put }).map_err(|e| format!("nothing was written: {e}"))?;
    }
    // The files are what a save from here left, so they can have what is not here any more, and the other way round.
    let ours = project.kicad.as_ref().is_some_and(|l| l.written);
    // What the import command did to the design is no edit.
    let project = &*restore::design(project, &was.project);
    let (mut out, mut log) = (Saved::default(), Log::default());
    let name = pcb.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut sheets = sheet::save(&was, project, (&name, &root), ref_text.as_deref(), ours)?;
    // A sheet whose kept nodes were put back is written even when the reference and the save agree.
    for s in &was.sheets {
        if !sheets.texts.iter().any(|(p, _)| p == &s.path) && disk_sheets.get(&s.path).is_some_and(|old| old.as_str() != s.text.as_ref()) {
            sheets.texts.push((s.path.clone(), s.text.to_string()));
        }
    }
    for (path, _) in &sheets.texts {
        if let Some(old) = was.sheets.iter().find(|s| s.path == *path) {
            may_change(&path.file_name().unwrap_or_default().to_string_lossy(), &old.text, &SCHEMATIC)?;
        }
    }
    let boards = (was.project.boards.first(), project.boards.first());
    let mut set = Settings { old: rules::Files { pro: settings, dru: custom, setup: [0.0; 3] }, ..Settings::default() };
    let mut new = None;
    if let (Some(a), Some(b), Some(disk_text), Some(ref_text)) = (boards.0, boards.1, &text, &ref_text) {
        let (off, now_off) = (not_fitted(&was.project), not_fitted(project));
        let fitted = |now: bool, c: &Component| !(if now { &now_off } else { &off }).contains(&c.designator);
        let path = |c: &Component| sheets.paths.get(&c.designator).cloned();
        set.write(ref_text, a, b, &was.net_names, &mut log)?;
        let (was_variants, variants) = (crate::vars::named(&was.project, Some(0)), crate::vars::named(project, Some(0)));
        let saved = hurt("kicad_pcb", board::save(&set.base, a, b, &was.net_names, &board::Extra { fitted: &fitted, path: &path, was_variants: &was_variants, variants: &variants }, &mut log)?);
        stack::astray(&saved)?;
        if saved != *disk_text || set.new != set.old {
            may_change(&file, disk_text, &BOARD)?;
            new = Some(saved).filter(|s| s != disk_text);
        }
    }
    let again = if new.is_some() || set.new != set.old || !sheets.texts.is_empty() {
        let given = Given { board: new.as_deref().or(text.as_deref()), settings: set.new.pro.as_deref(), rules: set.new.dru.as_deref(), sheets: sheets.texts.iter().cloned().collect() };
        Some(import_with(source, given).map_err(|e| format!("nothing was written: the changed KiCad files could not be read again; please report this: {e}"))?)
    } else {
        None
    };
    let again = again.as_ref().unwrap_or(&was);
    let mut r = Report::new(&file);
    if let (Some(a), Some(b), Some(c)) = (boards.0, boards.1, again.project.boards.first()) {
        compare::board(a, b, c, &log, &mut r);
        stack::compare(b, c, &mut r);
        if let (Some(old), Some(new)) = (&text, &new) {
            stack::kept(old, &set.base, a, b, &mut r)?;
            kept::board(&set.base, new, &log, &mut r)?;
        }
        let named = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (pro, dru) = (named(&pro), named(&dru));
        let mut mine = Report::new(&pro);
        rules::compare(a, b, c, &set.renamed, &mut mine);
        kept::settings(&set.old, &set.new, &mut mine)?;
        let mut custom = Report::new(&dru);
        kept::custom(&set.old, &set.new, a, &set.renamed, &mut custom)?;
        set.stale.iter().for_each(|(rule, what)| custom.say(told::STALE_RULE, format!("rule {rule}"), what.as_str()));
        for mut m in [mine, custom] {
            r.out.append(&mut m.out);
            r.warnings.append(&mut m.warnings);
        }
        out.taken_out = gone::from_board(a, b, c);
    }
    sheet::compare::sheets(&was, project, again, &sheets, &mut r);
    compare::project(&was.project, project, &again.project, &mut r);
    if !r.nets.is_empty() {
        let more = if r.nets.len() > 5 { format!(" and {} more", r.nets.len() - 5) } else { String::new() };
        return Err(format!("nothing was written: the nets in the KiCad files would not be the nets here: {}{more}; check them (Update PCB), or export the project as new KiCad files", r.nets.iter().take(5).cloned().collect::<Vec<_>>().join("; ")));
    }
    out.written = Written::new(&log, &sheets.log, project, &again.project);
    out.unwritten = r.out;
    out.warnings = log.warnings;
    out.warnings.append(&mut r.warnings);
    out.warnings.append(&mut sheets.log.warnings);
    let mut removed = KicadRemoved::new();
    if let (Some(old), Some(new)) = (&ref_text, new.as_deref().or(ref_text.as_deref())) {
        removed_between(old, new, removed.entry(file.clone()).or_default())?;
    }
    for s in &was.sheets {
        let key = key_of(&root, &s.path);
        let new = sheets.texts.iter().find(|(p, _)| p == &s.path).map(|(_, t)| t.as_str()).unwrap_or(s.text.as_ref());
        removed_between(&s.text, new, removed.entry(key).or_default())?;
    }
    let mut changed: Vec<(PathBuf, Vec<u8>)> = new
        .into_iter()
        .map(|text| (root.join(&file), text.into_bytes()))
        .chain(set.changed(&root, &pro, &dru).into_iter().map(|(p, t)| (p, t.into_bytes())))
        .chain(sheets.texts.into_iter().map(|(p, t)| (p, t.into_bytes())))
        .chain(sheets.more.into_iter().map(|(p, t)| (p, t.into_bytes())))
        .collect();
    // A sheet that nothing opens any more is not in the copy.
    let gone: Vec<PathBuf> = was.sheets.iter().map(|s| s.path.clone()).filter(|p| !again.sheets.iter().any(|s| s.path == *p) && !sheets.files.iter().flatten().any(|f| f == p)).collect();
    // The project's own settings sidecar is merged as Save does, keeping unknown settings and edits.
    let mut files = was.files.clone();
    if let Some(sidecar) = pro.file_name().map(|name| settings_of(&root.join(name))) {
        let mut extra = Extra::read(&sidecar).map_err(|e| format!("nothing was written: {e}"))?;
        out.warnings.append(&mut extra.warnings);
        if let (Some(a), Some(b)) = boards {
            let taken = extra.take_for_save(b, &file, || Ok(a.rules.clone())).map_err(|e| format!("nothing was written: {e}"))?;
            out.warnings.extend(taken.warnings);
        }
        if let Some(bytes) = extra.bytes() {
            if !std::fs::read(&sidecar).is_ok_and(|current| current.as_slice() == bytes.as_slice()) {
                changed.push((sidecar.clone(), bytes));
            }
            if !files.iter().any(|p| p == &sidecar) {
                files.push(sidecar);
            }
        }
    }
    files::Copy { root: &root, files: &files, changed: &changed, gone: &gone }.write(&dir, &mut out)?;
    out.removed_nodes = removed;
    Ok(out)
}

/// The rules, net classes and layer stack in the files.
#[derive(Default)]
struct Settings {
    old: rules::Files,
    new: rules::Files,
    /// The board's text with only its stack and setup changed.
    base: String,
    /// The net classes that have another name now.
    renamed: Vec<(String, String)>,
    /// The custom rules to name, each with what to say of it.
    stale: Vec<(String, String)>,
}

impl Settings {
    fn write(&mut self, text: &str, was: &Board, now: &Board, names: &[String], log: &mut Log) -> Result<(), String> {
        self.old.setup = stack::setup(Doc::parse(text)?.root());
        let rules = rules::save(&self.old, was, now, names)?;
        (self.new, self.renamed, self.stale) = (rules.files, rules.renamed, rules.stale);
        self.new.pro = self.new.pro.take().map(|t| hurt("kicad_pro", t));
        self.new.dru = self.new.dru.take().map(|t| hurt("kicad_dru", t));
        self.base = hurt("stack", stack::save(text, was, now, self.new.setup, &mut log.warnings)?);
        Ok(())
    }

    /// The settings files that are other ones now.
    fn changed(&self, root: &Path, pro: &Path, dru: &Path) -> Vec<(PathBuf, String)> {
        let of = |p: &Path, old: &Option<String>, new: &Option<String>| Some((root.join(p.file_name()?), new.clone().filter(|_| old != new)?));
        [of(pro, &self.old.pro, &self.new.pro), of(dru, &self.old.dru, &self.new.dru)].into_iter().flatten().collect()
    }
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
