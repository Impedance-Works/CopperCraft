//! Opening a KiCad project. Each object keeps where it came from: its KiCad file and uuid, and a
//! number where one KiCad object is several of ours. What has no place here is named in a warning.

mod barcode;
mod board;
mod dimension;
mod drawing_sheet;
mod embedded;
mod footprint;
pub(crate) mod graphic;
pub(crate) mod layers;
pub(crate) mod nets;
mod notes;
pub(crate) mod outline;
mod own;
mod pad;
pub(crate) mod pattern;
mod routing;
mod picture;
pub(crate) mod rules;
pub(crate) mod schematic;
mod sheets;
mod stack;
mod symbol;
mod table;
pub(crate) mod text;
mod text_box;
mod tuning;
mod unused;
mod variables;
mod zone;

use crate::sexpr::{Doc, Node};
use crate::util::read_text;
use coppercraft_model::altium_link::fingerprint;
use coppercraft_model::geom::Point;
use coppercraft_model::progress::go_on;
use coppercraft_model::{Origin, Project};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The hash of each file of a KiCad project that an import read, by its path from the project's folder
/// (its full path where it is outside). A save compares them, to see what was done in KiCad since.
pub type Fingerprints = BTreeMap<String, String>;

/// What an import made, and what to tell the user about it.
#[derive(Debug, Default)]
pub struct Imported {
    pub project: Project,
    /// What differs from the KiCad project.
    pub warnings: Vec<String>,
    /// Choices the import made that lose nothing.
    pub info: Vec<String>,
    /// The folder of the KiCad project, which `${KIPRJMOD}` in the names of 3D models stands for.
    pub dir: PathBuf,
    /// What the files were when they were read. Keep it for [`crate::save::save_into`].
    pub read: Fingerprints,
    /// The files of the KiCad project that were read, with their full paths.
    pub(crate) files: Vec<PathBuf>,
    /// KiCad's own names of the board's nets, by their place in its list.
    pub(crate) net_names: Vec<String>,
    /// STEP models embedded in the board, by the name KiCad gives them.
    pub embedded_models: BTreeMap<String, Vec<u8>>,
    /// The file each sheet of the project is from. Two sheets can be from one.
    pub(crate) sheets: Vec<SheetText>,
}

impl Imported {
    /// The file `path` of the project in `dir` was read, and has `text`.
    fn note(&mut self, dir: &Path, path: &Path, text: &str) {
        let (root, path) = (plain(dir), plain(path));
        let name = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        self.read.insert(name, fingerprint(text.as_bytes()));
    }
}

/// A sheet file as it was read.
#[derive(Debug, Clone)]
pub(crate) struct SheetText {
    pub path: PathBuf,
    pub text: Arc<str>,
}

/// Texts to read in the place of files on the disk: the board's, the settings', the custom rules', and
/// those of sheets by full path.
#[derive(Default)]
pub(crate) struct Given<'a> {
    pub board: Option<&'a str>,
    pub settings: Option<&'a str>,
    pub rules: Option<&'a str>,
    pub sheets: HashMap<PathBuf, String>,
}

pub(crate) use board::VARIANT;
pub(crate) use sheets::{SCHEMATIC, plain};
pub(crate) use symbol::placement;

/// Where each object came from: its KiCad file and uuid, and a number for each of the pieces it is here.
struct Origins {
    file: String,
    seen: HashMap<String, u32>,
}

impl Origins {
    fn new(file: &str) -> Origins {
        Origins { file: file.into(), seen: HashMap::new() }
    }

    fn next(&mut self, uuid: &str) -> Origin {
        let n = self.seen.entry(uuid.to_string()).or_default();
        *n += 1;
        Origin { file: self.file.clone(), stream: uuid.to_string(), index: *n - 1 }
    }
}

/// A kind of KiCad file and the formats of it that are read.
pub(crate) struct Format {
    head: &'static str,
    what: &'static str,
    /// The format of KiCad 8, the first ones of 9 and 10, and the newest known.
    oldest: i64,
    nine: i64,
    ten: i64,
    newest: i64,
}

/// The KiCad that saved a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Age {
    Of(u8),
    Newer(i64),
}

pub(crate) const BOARD: Format = Format { head: "kicad_pcb", what: "board", oldest: 20_240_108, nine: 20_240_300, ten: 20_241_230, newest: 20_260_206 };

/// The board, project settings and rules files of the KiCad project that `path` names: its
/// `.kicad_pro`, its `.kicad_pcb`, its top `.kicad_sch` or its folder.
pub(crate) fn files(path: &Path) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let named = if path.is_dir() {
        let mut found: Vec<PathBuf> = std::fs::read_dir(path).map_err(|e| format!("{}: its folder could not be read ({e}); check that you can read it, or give the path of the project file", path.display()))?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "kicad_pro")).collect();
        found.sort();
        match &found[..] {
            [one] => one.clone(),
            [] => {
                let named = path.extension().and_then(|e| e.to_str()).filter(|e| ["kicad_pro", "kicad_pcb", "kicad_sch", "kicad_sym", "kicad_mod", "kicad_wks", "kicad_dru"].contains(e));
                let folder = named.map_or(String::new(), |e| format!("; {} is a folder, not a {e} file", path.display()));
                return Err(format!("{} holds no .kicad_pro file; give the path of the KiCad project or board{folder}", path.display()));
            }
            many => return Err(format!("{} holds {} KiCad projects; give the path of one of them, such as {}", path.display(), many.len(), many[0].display())),
        }
    } else {
        path.to_path_buf()
    };
    match named.extension().and_then(|e| e.to_str()) {
        Some("kicad_pro" | "kicad_pcb" | "kicad_sch") => Ok((named.with_extension("kicad_pcb"), named.with_extension("kicad_pro"), named.with_extension("kicad_dru"))),
        Some("pro" | "brd" | "sch") => Err(format!("{} is from KiCad 5 or older; open it in KiCad 10, save it, and import the .kicad_pro", named.display())),
        _ => Err(format!("{} is not a KiCad project; give its .kicad_pro, .kicad_pcb or top .kicad_sch file", named.display())),
    }
}

/// The file at `p`, or None when there is none.
pub(crate) fn read_if_there(p: &Path) -> Result<Option<String>, String> {
    if p.exists() { read_text(p).map(Some) } else { Ok(None) }
}

/// Whether every number in `v` is one a KiCad setting can hold.
fn finite_numbers(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|v| v.is_finite() && v.abs() <= 1e15),
        Value::Array(a) => a.iter().all(finite_numbers),
        Value::Object(o) => o.values().all(finite_numbers),
        _ => true,
    }
}

/// A file's tree and the KiCad it is from, refused when it is not one this can read.
fn tree(text: &str, file: &str, f: &Format) -> Result<(Node, Age), String> {
    let doc = Doc::parse(text).map_err(|e| format!("{file} is damaged: {e}; restore it from a backup, or open and save it in KiCad"))?;
    let root = doc.root();
    if root.head() != f.head {
        return Err(format!("{file} is not a KiCad {}; open and save it in KiCad, or give the path of the right file", f.what));
    }
    let version = root.value("version").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    if version < f.oldest {
        return Err(format!("{file} was saved by KiCad 7 or older (format {version}); open it in KiCad 10, save it, and import it again"));
    }
    Ok((root.to_node(), f.age(version)))
}

impl Format {
    pub fn age(&self, version: i64) -> Age {
        match version {
            v if v > self.newest => Age::Newer(v),
            v if v >= self.ten => Age::Of(10),
            v if v >= self.nine => Age::Of(9),
            _ => Age::Of(8),
        }
    }
}

/// The top sheets of the project and their names: its own schematic, and with KiCad 10 any others it
/// lists.
fn top_sheets(dir: &Path, name: &str, settings: &Value, warnings: &mut Vec<String>) -> Vec<(PathBuf, String)> {
    let listed = settings["schematic"]["top_level_sheets"].as_array().into_iter().flatten().filter_map(|s| Some((s["filename"].as_str()?, s["name"].as_str().unwrap_or(""))));
    let mut out: Vec<(PathBuf, String)> = vec![];
    for (file, title) in listed {
        let path = dir.join(file);
        if path.is_file() {
            out.push((path, title.into()));
        } else if path.is_dir() {
            warnings.push(format!("the top sheet {file} is a folder, not a file, so it was not read; save the sheet file there"));
        } else {
            warnings.push(format!("the top sheet {file} is not there, so its parts and nets are not imported; put the file back, or remove the sheet from the project in KiCad"));
        }
    }
    let own = dir.join(format!("{name}.kicad_sch"));
    if out.is_empty() && own.is_file() {
        out.push((own, String::new()));
    }
    out
}

/// Read the project's own drawing sheet, if it names one by a path from its folder, as the template every
/// imported sheet uses: one for each size of paper, as its objects are placed for that size.
fn drawing_sheet(dir: &Path, settings: &Value, out: &mut Imported) {
    let raw = settings["schematic"]["page_layout_descr_file"].as_str().unwrap_or("").trim();
    if raw.is_empty() {
        return;
    }
    let rest = raw.strip_prefix("${KIPRJMOD}").map(|r| r.trim_start_matches(['/', '\\'])).unwrap_or(raw);
    let absolute = rest.starts_with('/') || rest.starts_with('\\') || rest.len() > 1 && rest.as_bytes()[1] == b':' && rest.as_bytes()[0].is_ascii_alphabetic();
    if rest.is_empty() || raw.starts_with("kicad-embed://") || absolute {
        out.warnings.push(format!("the drawing sheet {raw} is not a file beside the project, so the sheets keep CopperCraft's own; put it beside the project as a relative file, or remove it from the project"));
        return;
    }
    let path = dir.join(rest.replace('\\', "/"));
    let text = match read_if_there(&path) {
        Ok(Some(text)) => {
            out.files.push(path.clone());
            out.note(dir, &path, &text);
            text
        }
        Ok(None) => {
            out.warnings.push(format!("the drawing sheet {raw} is not there, so the sheets keep CopperCraft's own; put the file there, or remove it from the project"));
            return;
        }
        Err(e) => {
            out.warnings.push(format!("the drawing sheet {raw} could not be read: {e}; the sheets keep CopperCraft's own"));
            return;
        }
    };
    let root = match crate::sexpr::parse(&text) {
        Ok(root) if matches!(root.head(), Some("kicad_wks" | "page_layout")) => root,
        Ok(_) => {
            out.warnings.push(format!("the drawing sheet {raw} is not a KiCad drawing sheet, so the sheets keep CopperCraft's own; open and save it in KiCad's Drawing Sheet Editor, or remove it from the project"));
            return;
        }
        Err(e) => {
            out.warnings.push(format!("the drawing sheet {raw} is damaged: {e}; the sheets keep CopperCraft's own"));
            return;
        }
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let name = if stem.is_empty() { "Drawing Sheet".into() } else { stem };
    let mut sizes: Vec<(Point, String)> = vec![];
    for sheet in out.project.sheets.iter_mut() {
        let size = sheet.size;
        if let Some((_, name)) = sizes.iter().find(|(s, _)| *s == size) {
            sheet.template = name.clone();
            continue;
        }
        let name = if sizes.is_empty() { name.clone() } else { format!("{name} {}", sizes.len() + 1) };
        let (template, notes) = drawing_sheet::read(&root, &name, size);
        if sizes.is_empty() {
            out.warnings.extend(notes);
        }
        out.project.templates.push(template);
        sheet.template = name.clone();
        sizes.push((size, name));
    }
}

/// Open the KiCad project at `path` (a `.kicad_pro`, `.kicad_pcb` or `.kicad_sch`, or a folder with
/// one project).
pub fn import_project(path: &Path) -> Result<Imported, String> {
    import_with(path, Given::default())
}

/// [`import_project`], where the files in `given` have the text there.
pub(crate) fn import_with(path: &Path, given: Given) -> Result<Imported, String> {
    let (pcb, pro, dru) = files(path)?;
    let name = pcb.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut out = Imported { project: Project::new(&name), ..Default::default() };
    let dir = std::path::absolute(&pcb).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let here = |p: &Path| dir.join(p.file_name().unwrap_or_default());
    let settings = match given.settings.map_or_else(|| read_if_there(&pro), |t| Ok(Some(t.into())))? {
        Some(text) if text.trim().is_empty() => {
            return Err(format!("{} is damaged: the file is empty; restore it from a backup, or open and save the project in KiCad", pro.display()));
        }
        Some(text) => {
            let settings: Value = serde_json::from_str(&text).map_err(|e| {
                let why = e.to_string();
                let why = if why.contains("recursion limit") { "its lists are nested too deeply".to_string() } else { why };
                format!("{} is damaged: {why}; restore it from a backup, or open and save the project in KiCad", pro.display())
            })?;
            if !settings.is_object() {
                return Err(format!("{} is not a KiCad project file (it holds JSON that is not an object); open and save the project in KiCad, or give its .kicad_pro", pro.display()));
            }
            if !finite_numbers(&settings) {
                return Err(format!("{} is damaged: it has a number that is too large or not finite; restore it from a backup, or open and save the project in KiCad", pro.display()));
            }
            out.note(&dir, &here(&pro), &text);
            settings
        }
        None => {
            out.warnings.push(format!("there is no {name}.kicad_pro beside the board, so its net classes and design rules are KiCad's defaults"));
            Value::Null
        }
    };
    out.files = [&pcb, &pro, &dru].into_iter().filter(|p| p.is_file()).map(|p| here(p)).collect();
    let sheets = top_sheets(&dir, &name, &settings, &mut out.warnings);
    let own_sch = dir.join(format!("{name}.kicad_sch"));
    if !pcb.exists() && sheets.is_empty() {
        if !path.exists() {
            return Err(format!("{} is not there; give the path of the KiCad project, board or top sheet", path.display()));
        }
        if own_sch.is_dir() {
            return Err(format!("{}: it is a folder, not a file; move it aside, then import again", own_sch.display()));
        }
        return Err(format!("{} has neither a board ({name}.kicad_pcb) nor a schematic ({name}.kicad_sch) beside it; put them back there, or give the path of the board or top sheet", path.display()));
    }
    let file = pcb.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if pcb.exists() {
        go_on(&format!("Reading {file}"), 0, 0)?;
        let text = given.board.map_or_else(|| read_text(&pcb), |t| Ok(t.into()))?;
        out.note(&dir, &here(&pcb), &text);
        let (root, age) = tree(&text, &file, &BOARD)?;
        drop(text);
        match age {
            Age::Of(10) => {}
            Age::Of(v) => out.info.push(format!("{file} is in the format of KiCad {v}")),
            Age::Newer(v) => out.warnings.push(format!("{file} was saved by a newer KiCad (format {v}) than this version knows ({}): check the board against KiCad's own", BOARD.newest)),
        }
        let custom = given.rules.map_or_else(|| read_if_there(&dru), |t| Ok(Some(t.into())))?;
        if let Some(text) = &custom {
            out.note(&dir, &here(&dru), text);
        }
        board::import(&root, &board::Source { file: &file, name: &name, settings: &settings, rules: custom.as_deref() }, &mut out)?;
    } else {
        out.warnings.push(format!("there is no board {file}, so only the schematic was read, without the net classes and rules of {name}.kicad_pro"));
    }
    if sheets.is_empty() {
        if own_sch.is_dir() {
            out.warnings.push(format!("{}: it is a folder, not a file, so only the board was read; move it aside and save the schematic there", own_sch.display()));
        } else {
            out.warnings.push(format!("there is no schematic {name}.kicad_sch, so only the board was read"));
        }
    } else {
        go_on("Reading the schematic", 0, 0)?;
        schematic::import(&dir, &name, &sheets, given.sheets, &settings, &mut out)?;
        out.files.extend(out.sheets.iter().map(|s| s.path.clone()));
        for s in out.sheets.clone() {
            out.note(&dir, &s.path, &s.text);
        }
    }
    drawing_sheet(&dir, &settings, &mut out);
    go_on("Reading the 3D models", 0, 0)?;
    out.dir = dir;
    Ok(out)
}

#[cfg(test)]
mod tests;
