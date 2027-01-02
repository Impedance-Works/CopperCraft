//! Projects on disk: one text file per thing, like Altium's documents, made to live in git, diff
//! line by line and merge.
//!
//! ```text
//! LED Board.ccprj       the project (like .PrjPcb): name, parameters, variants, libraries,
//!                       next free id, and its documents by path relative to this file
//! Main.ccsch            a schematic sheet (like .SchDoc)
//! LED Board.ccpcb       a board (like .PcbDoc)
//! models/<sha256>.step  3D model bytes, named by content
//! altium-originals/     compressed copies of the Altium files it was imported from, written by
//!                       the engine's save, not here
//! ```
//!
//! Documents may live anywhere the project's relative paths point. A new sheet or board is
//! written next to the `.ccprj`, named from its sheet or board name; a board the previous
//! `.ccprj` already listed keeps its path on every later save, even after a rename, and so does a
//! sheet until it is renamed: then its new file is written and listed before the old one is
//! removed, unless another project shares the old file or it changed on disk. Part libraries
//! (`.cclib`, one file each; the project's own is listed in the `.ccprj`), export sets (`.ccoutjob`)
//! and rules (`.ccrules`) are their own files, owned by their crates; saving a project never touches them.
//!
//! Every text file is line-oriented canonical JSON. Line 1 is a header object whose first key is
//! the format tag (`{"format":"ccsch 1",...}`); after it comes exactly one line per object, each
//! a one-key object naming its kind (`{"item":{...}}`, `{"component":{...}}`). Objects with an
//! [`Id`] (schematic items, board components and items) are sorted by Id within their kind (a
//! schematic item drawn out of Id order, after Bring To Front, carries its drawing layer `z`);
//! ordered lists without ids (stack layers, outline edges, nets, whose position is their
//! [`pcb::NetId`], classes, rules, and the project's sheets, boards and models) keep their
//! order. A footprint stays on its component's line, so one component is one line, and an
//! imported object's [`crate::Origin`] sits inline on its line. Keys follow the struct field
//! order, coordinates are integers, floats are printed shortest round-trip, lines end in LF and
//! every file ends in one. Saving the same project twice gives the same bytes, and changing one
//! object changes one line.
//!
//! Saving writes every file to a temporary name and renames it into place, the `.ccprj` last,
//! then removes the models and pictures the previous `.ccprj` listed that the project no longer
//! has. A sheet or board that was taken out keeps its file, unless its deletion was asked for: see
//! [`removed`]. Files it never listed are never touched. A lone `.ccsch` or `.ccpcb` opens as a project of that one document and saves back to it.

use crate::variant::key_names;
use crate::{Id, LibraryPin, Model, Param, Project, StepHash, StoredVariant, change_order, pcb, sch};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};
use whole::Change;

mod format;
mod kept;
mod missing;
mod removed;
mod seen;
mod whole;
pub use kept::{Entry, Keeps, guess_known, kept_files, keeps, listed_name, missing_documents, sheets_not_opened};
pub use removed::{DocFile, Doomed, Left, Saved, Trash, doc_file, load_pictures, other_project, place, unlisted_by_save};
pub use missing::missing_pictures;
pub use seen::{Known, Seen};
#[cfg(feature = "test-faults")]
pub use whole::fault;
pub use whole::is_leftover;

pub const PROJECT_EXT: &str = "ccprj";
pub const SHEET_EXT: &str = "ccsch";
pub const BOARD_EXT: &str = "ccpcb";
/// The newest formats of a project, a sheet and a board. A file has the lowest number that keeps
/// all it holds: see [`format`].
pub const PROJECT_FORMAT: &str = "ccprj 4";
pub const SHEET_FORMAT: &str = "ccsch 4";
pub const BOARD_FORMAT: &str = "ccpcb 6";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Format(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// A save stopped halfway, and `files` could not be put back as they were.
    #[error("{said}")]
    Partly { said: String, files: Vec<PathBuf> },
}

pub(crate) fn format_err(msg: impl Into<String>) -> Error {
    Error::Format(msg.into())
}

// ---- line types

#[derive(Serialize, Deserialize)]
struct ProjectHeader {
    format: String,
    name: String,
    next_id: u64,
    /// In the header, where a build that does not know it still opens the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    altium: Option<crate::AltiumLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kicad: Option<crate::KicadLink>,
    #[serde(default, skip_serializing_if = "pcb::TextFont::is_default")]
    font: pcb::TextFont,
}

#[derive(Serialize, Deserialize)]
struct DocRef {
    id: Id,
    path: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct ModelRef {
    id: Id,
    name: String,
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kicad: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ProjectLine {
    Param(Param),
    Variant(StoredVariant),
    Library(LibraryPin),
    HarnessType(crate::sch::HarnessType),
    NetName(crate::NetName),
    Sheet(DocRef),
    Board(DocRef),
    Model(ModelRef),
    Logo(LogoRef),
    Image(LogoRef),
}

#[derive(Serialize, Deserialize)]
struct LogoRef {
    path: String,
}

/// Where a project's logo is saved, next to its `.ccprj`.
pub const LOGO_FILE: &str = "logo.png";
/// Where pictures placed on sheets are saved, next to the `.ccprj`.
pub const IMAGE_DIR: &str = "images";

/// The path of a 3D model's file from the `.ccprj`, as a save writes it.
pub fn model_path(model: &Model) -> String {
    format!("models/{}.step", model.sha256())
}

/// The path of a picture's file from the `.ccprj`, as a save writes it.
pub fn image_path(hash: &str) -> String {
    format!("{IMAGE_DIR}/{hash}.png")
}

pub(crate) fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize)]
struct SheetHeader {
    format: String,
    id: Id,
    name: String,
    file: String,
    size: crate::geom::Point,
    #[serde(default)]
    params: Vec<Param>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    template: String,
    #[serde(default, skip_serializing_if = "sch::Font::is_default")]
    system_font: sch::Font,
    #[serde(default, skip_serializing_if = "sch::SheetFrame::is_default")]
    frame: sch::SheetFrame,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    port_xrefs: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    imported: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    guides: Vec<sch::Guide>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    device_items: std::collections::BTreeMap<Id, sch::DeviceItem>,
    /// Not a reason for a newer format: an export works it out where an older version dropped it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display_unit: Option<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SheetLine {
    Item(Stacked<sch::Item>),
}

/// A schematic item line with its drawing layer `z`. Lines are sorted by Id, but a sheet draws
/// its items in list order (Bring To Front, Send To Back), so each item also carries the layer
/// it draws in: items draw by `z`, then by Id. An ascending sheet writes no `z`. An initial
/// restack changes only the moved line when the unchanged run remains the longest.
#[derive(Serialize, Deserialize)]
struct Stacked<T> {
    #[serde(flatten)]
    item: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    z: Option<i64>,
    /// The ids the item had before a merge gave it this one because the other branch used it too
    /// (see [`own_item_ids`]). Never saved: opening the project settles what still has the old id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    was: Vec<u64>,
}

/// The items of a sheet that a merge gave a new id, with the ids they had.
type Was = BTreeMap<Id, Vec<u64>>;

/// Assign each ascending run its own layer, with the earliest longest run at layer zero.
fn layers(ids: &[Id]) -> Vec<Option<i64>> {
    let mut run = 0;
    let mut length = 0;
    let mut longest = (0, 0);
    let mut layers = Vec::with_capacity(ids.len());
    for (index, id) in ids.iter().enumerate() {
        if index > 0 && *id < ids[index - 1] {
            run += 1;
            length = 0;
        }
        length += 1;
        if length > longest.1 {
            longest = (run, length);
        }
        layers.push(run);
    }
    layers.into_iter().map(|layer| (layer != longest.0).then_some(layer - longest.0)).collect()
}

/// A `room` line of boards saved before rooms became RoomDefinition rules: read, never written.
#[derive(Deserialize)]
struct OldRoom {
    name: String,
    bottom: bool,
    outline: Vec<crate::geom::Point>,
}

#[derive(Serialize, Deserialize)]
struct BoardHeader {
    format: String,
    id: Id,
    name: String,
    file: String,
    #[serde(default, skip_serializing_if = "pcb::SchematicConstraints::is_empty")]
    schematic_constraints: pcb::SchematicConstraints,
    #[serde(default, skip_serializing_if = "is_zero")]
    imported: u32,
    /// In the header, which older versions read past, not on a line of its own, which they refuse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stackup: Option<pcb::ChosenStackup>,
    /// In the header for the same reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    layer_pairs: Vec<(u8, u8)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    not_held: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum BoardLine {
    Stack(pcb::StackLayer),
    Fab(pcb::FabSpec),
    Outline(pcb::Edge),
    Cutout(Vec<pcb::Edge>),
    Net(pcb::Net),
    Class(pcb::NetClass),
    ComponentClass(pcb::ComponentClass),
    Pair(pcb::DiffPair),
    PairClass(pcb::PairClass),
    PadClass(pcb::PadClass),
    PolygonClass(pcb::PolygonClass),
    Options(pcb::BoardOptions),
    Rule(pcb::Rule),
    Component(pcb::Component),
    Item(pcb::Item),
    Array(pcb::EmbeddedBoard),
    Room(OldRoom),
    Union(pcb::Union),
    Tuning(crate::tuning::Tuning),
    Stripped(pcb::Stripped),
    KeepoutKinds(pcb::KeepOutKinds),
    OwnSettings(pcb::OwnSettings),
    Shelved(pcb::Item),
    Table(pcb::FabTable),
    Impedance(crate::impedance::ImpedanceProfile),
}

// ---- writing

/// A text document being built line by line.
#[derive(Default)]
pub(crate) struct Doc(pub(crate) String);

impl Doc {
    pub(crate) fn header<T: Serialize>(&mut self, v: &T) -> Result<(), Error> {
        self.0.push_str(&serde_json::to_string(v)?);
        self.0.push('\n');
        Ok(())
    }

    /// Append a value that serialises to its own one-key object.
    pub(crate) fn raw<T: Serialize>(&mut self, v: &T) -> Result<(), Error> {
        self.0.push_str(&serde_json::to_string(v)?);
        self.0.push('\n');
        Ok(())
    }

    /// Append `{"key":value}`.
    pub(crate) fn line<T: Serialize>(&mut self, key: &str, v: &T) -> Result<(), Error> {
        self.0.push_str("{\"");
        self.0.push_str(key);
        self.0.push_str("\":");
        self.0.push_str(&serde_json::to_string(v)?);
        self.0.push_str("}\n");
        Ok(())
    }
}

fn sheet_text(sheet: &sch::Sheet) -> Result<String, Error> {
    merged_sheet_text(sheet, &Was::new())
}

fn merged_sheet_text(sheet: &sch::Sheet, was: &Was) -> Result<String, Error> {
    let mut doc = Doc::default();
    let format = format::of_sheet(sheet);
    doc.header(&SheetHeader { format: format.into(), id: sheet.id, name: sheet.name.clone(), file: sheet.file.clone(), size: sheet.size, params: sheet.params.clone(), template: sheet.template.clone(), system_font: sheet.system_font.clone(), frame: sheet.frame, port_xrefs: sheet.port_xrefs, imported: sheet.imported, guides: sheet.guides.clone(), device_items: sheet.device_items.clone(), display_unit: sheet.display_unit })?;
    let z = layers(&sheet.items.iter().map(|i| i.id).collect::<Vec<_>>());
    let mut items: Vec<Stacked<&sch::Item>> = sheet.items.iter().zip(z).map(|(item, z)| Stacked { item: &**item, z, was: was.get(&item.id).cloned().unwrap_or_default() }).collect();
    items.sort_by_key(|i| i.item.id);
    for item in items {
        doc.line("item", &item)?;
    }
    Ok(format::for_fonts(doc.0, format::of_sheet(sheet).max("ccsch 3")))
}

fn board_text(board: &pcb::Board) -> Result<String, Error> {
    let mut doc = Doc::default();
    doc.header(&BoardHeader { format: format::of_board(board).into(), id: board.id, name: board.name.clone(), file: board.file.clone(), schematic_constraints: board.schematic_constraints.clone(), imported: board.imported, stackup: board.stackup.clone(), layer_pairs: board.layer_pairs.clone(), not_held: board.not_held.clone() })?;
    for l in &board.stack.layers {
        doc.line("stack", l)?;
    }
    if let Some(f) = &board.fab {
        doc.line("fab", f)?;
    }
    for e in &board.outline {
        doc.line("outline", e)?;
    }
    for c in &board.cutouts {
        doc.line("cutout", c)?;
    }
    for n in &board.nets {
        doc.line("net", n)?;
    }
    for c in &board.classes {
        doc.line("class", c)?;
    }
    for c in &board.component_classes {
        doc.line("component_class", c)?;
    }
    for d in &board.pairs {
        doc.line("pair", d)?;
    }
    for c in &board.pair_classes {
        doc.line("pair_class", c)?;
    }
    for c in &board.pad_classes {
        doc.line("pad_class", c)?;
    }
    for c in &board.polygon_classes {
        doc.line("polygon_class", c)?;
    }
    if let Some(o) = &board.options {
        doc.line("options", o)?;
    }
    for r in &board.rules {
        doc.line("rule", r)?;
    }
    let mut comps: Vec<&pcb::Component> = board.components.iter().map(|x| &**x).collect();
    comps.sort_by_key(|c| c.id);
    for c in comps {
        doc.line("component", c)?;
    }
    let mut items: Vec<&pcb::Item> = board.items.iter().map(|x| &**x).collect();
    items.sort_by_key(|i| i.id);
    for item in items {
        doc.line("item", item)?;
    }
    let mut arrays: Vec<&pcb::EmbeddedBoard> = board.arrays.iter().collect();
    arrays.sort_by_key(|a| a.id);
    for a in arrays {
        doc.line("array", a)?;
    }
    let mut unions: Vec<&pcb::Union> = board.unions.iter().collect();
    unions.sort_by_key(|u| u.id);
    for u in unions {
        doc.line("union", u)?;
    }
    let mut tunings: Vec<&crate::tuning::Tuning> = board.tunings.iter().collect();
    tunings.sort_by_key(|t| t.id);
    for t in tunings {
        doc.line("tuning", t)?;
    }
    let mut stripped: Vec<&pcb::Stripped> = board.stripped.iter().collect();
    stripped.sort_by(|a, b| (a.id, &a.pad).cmp(&(b.id, &b.pad)));
    for x in stripped {
        doc.line("stripped", x)?;
    }
    let mut kinds: Vec<&pcb::KeepOutKinds> = board.keepout_kinds.iter().collect();
    kinds.sort_by_key(|k| (k.id, k.owner));
    for k in kinds {
        doc.line("keepout_kinds", k)?;
    }
    let mut own: Vec<&pcb::OwnSettings> = board.own_settings.iter().collect();
    own.sort_by_key(|o| o.id);
    for o in own {
        doc.line("own_settings", o)?;
    }
    let mut shelved: Vec<&pcb::Item> = board.shelved.iter().map(|x| &**x).collect();
    shelved.sort_by_key(|i| i.id);
    for i in shelved {
        doc.line("shelved", i)?;
    }
    let mut tables: Vec<&pcb::FabTable> = board.tables.iter().collect();
    tables.sort_by_key(|t| t.id);
    for t in tables {
        doc.line("table", t)?;
    }
    // Profiles keep the order they were made in: rules refer to them by name.
    for p in &board.impedance {
        doc.line("impedance", p)?;
    }
    Ok(format::for_fonts(doc.0, format::of_board(board).max("ccpcb 4")))
}

/// A file name from a user's name: anything that is not a letter, digit, space, `-`, `_`, `.`,
/// `(` or `)` becomes `_`.
fn sanitise(name: &str, fallback: &str) -> String {
    let ok = |c: char| c.is_alphanumeric() || " -_.()".contains(c);
    let s: String = name.trim().chars().map(|c| if ok(c) { c } else { '_' }).take(80).collect();
    let s = s.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    if s.is_empty() { fallback.into() } else { s }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Paths the previous `.ccprj` gave each sheet and board, by Id (the first, if two share one:
/// [`own_ids`] gives the other a new Id).
#[derive(Default)]
struct Previous {
    sheets: BTreeMap<Id, String>,
    boards: BTreeMap<Id, String>,
    /// Every document and model it listed, for removing what the project no longer has.
    files: Vec<String>,
    /// Every sheet and board, in its order.
    order: Vec<Entry>,
    models: Vec<ModelRef>,
    next_id: u64,
    /// The documents the project being saved never had: see [`Previous::set_apart`].
    kept: Vec<Entry>,
    /// The file was missing or unreadable, so [`Previous::set_apart`] takes `known` for its list.
    absent: bool,
}

fn read_previous(header: &Path) -> Previous {
    match std::fs::read(header) {
        Ok(b) => previous(&String::from_utf8_lossy(&b)),
        Err(_) => Previous { absent: true, ..Default::default() },
    }
}

/// What the `.ccprj` at `header` lists, as a save of `project` over it takes it.
fn listed_in(project: &Project, header: &Path) -> Previous {
    let mut prev = read_previous(header);
    prev.set_apart(&project.left, &dir_of(header));
    prev
}

fn previous(header: &str) -> Previous {
    let mut out = Previous::default();
    let parsed: Result<(ProjectHeader, Vec<ProjectLine>), Error> = parse_doc(header, PROJECT_FORMAT, "");
    let Ok((head, lines)) = parsed else {
        out.absent = true;
        return out;
    };
    out.next_id = head.next_id;
    for l in lines {
        match l {
            ProjectLine::Sheet(r) if relative(&r.path).is_ok() => {
                out.files.push(r.path.clone());
                out.order.push(Entry { id: r.id, sheet: true, rel: r.path.clone() });
                out.sheets.entry(r.id).or_insert(r.path);
            }
            ProjectLine::Board(r) if relative(&r.path).is_ok() => {
                out.files.push(r.path.clone());
                out.order.push(Entry { id: r.id, sheet: false, rel: r.path.clone() });
                out.boards.entry(r.id).or_insert(r.path);
            }
            ProjectLine::Model(m) if relative(&m.path).is_ok() => {
                out.files.push(m.path.clone());
                out.models.push(m);
            }
            ProjectLine::Logo(l) | ProjectLine::Image(l) if relative(&l.path).is_ok() => out.files.push(l.path),
            _ => {}
        }
    }
    out
}

/// The name in a sheet file's header, if it can be read.
fn sheet_file_name(path: &Path) -> Option<String> {
    use std::io::BufRead;
    #[derive(Deserialize)]
    struct Head { name: String }
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(path).ok()?).read_line(&mut line).ok()?;
    serde_json::from_str::<Head>(line.trim()).ok().map(|h| h.name)
}

/// Whether sheet `sheet` got another name since its file `old` was last read or saved.
fn sheet_renamed(project: &Project, dir: Option<&Path>, old: &str, sheet: &sch::Sheet) -> bool {
    let Some(dir) = dir else { return false };
    if let Some(was) = project.left.was_named(dir, sheet.id) {
        return was != sheet.name.as_str();
    }
    let stem = old.rsplit(['/', '\\']).next().unwrap_or(old);
    let stem = stem.rsplit_once('.').map_or(stem, |x| x.0);
    if stem == sheet.name || stem == sanitise(&sheet.name, "Sheet") {
        return false;
    }
    sheet_file_name(&dir.join(old)).is_some_and(|was| was != sheet.name.as_str())
}

struct Taken<'a> {
    taken: BTreeSet<String>,
    listed: BTreeSet<String>,
    dir: Option<&'a Path>,
}

impl Taken<'_> {
    /// A free path for a new or renamed document in `folder`.
    fn free(&mut self, folder: &str, base: &str, ext: &str, id: Id, allow: &dyn Fn(&str) -> bool) -> String {
        let mut path = format!("{folder}{base}.{ext}");
        let mut n = 1;
        while (!allow(&path) && !self.listed.contains(&path.to_lowercase()) && self.dir.is_some_and(|d| d.join(&path).exists())) || !self.taken.insert(path.to_lowercase()) {
            path = if n == 1 { format!("{folder}{base}-{}.{ext}", id.0) } else { format!("{folder}{base}-{}-{n}.{ext}", id.0) };
            n += 1;
        }
        path
    }
}

struct SheetMove {
    id: Id,
    old: String,
}

struct DocPaths {
    sheets: Vec<String>,
    boards: Vec<String>,
    moves: Vec<SheetMove>,
}

/// The path, relative to the `.ccprj`, that each sheet and board is saved at: the one the
/// previous `.ccprj` gave it, or a new one from its name that no file in `dir` has but the
/// `listed` ones: any other is not its to replace. A sheet renamed since its file was last read
/// or saved takes its new name for its file, in the same folder; `moves` names the files that
/// leaves behind to remove.
fn doc_paths(project: &Project, prev: &Previous, listed: &[String], dir: Option<&Path>) -> DocPaths {
    let renamed: Vec<bool> = project.sheets.iter().map(|s| prev.sheets.get(&s.id).is_some_and(|old| sheet_renamed(project, dir, old, s))).collect();
    // Kept paths first, so a new document never takes a name an existing one keeps.
    let taken: BTreeSet<String> = project
        .sheets
        .iter()
        .zip(&renamed)
        .filter(|(_, moved)| !**moved)
        .filter_map(|(s, _)| prev.sheets.get(&s.id))
        .chain(project.boards.iter().filter_map(|b| prev.boards.get(&b.id)))
        // Another document's, also where only upper and lower case differ: that is one file on some disks.
        .chain(prev.kept.iter().map(|e| &e.rel))
        .map(|p| p.to_lowercase())
        .collect();
    let mut paths = Taken { taken, listed: listed.iter().map(|p| p.to_lowercase()).collect(), dir };
    let (mut sheets, mut moves) = (Vec::with_capacity(project.sheets.len()), vec![]);
    for (sheet, moved) in project.sheets.iter().zip(renamed) {
        let old = prev.sheets.get(&sheet.id);
        if !moved {
            let path = match old {
                Some(p) => p.clone(),
                None => paths.free("", &sanitise(&sheet.name, "Sheet"), SHEET_EXT, sheet.id, &|_| false),
            };
            sheets.push(path);
            continue;
        }
        let from = old.expect("renamed sheets were listed before");
        let cut = from.rfind(['/', '\\']).map_or(0, |i| i + 1);
        let (folder, file) = from.split_at(cut);
        let ext = file.rsplit_once('.').map_or(SHEET_EXT, |x| x.1);
        let path = paths.free(folder, &sanitise(&sheet.name, "Sheet"), ext, sheet.id, &|p| p.eq_ignore_ascii_case(from.as_str()));
        moves.push(SheetMove { id: sheet.id, old: from.clone() });
        sheets.push(path);
    }
    let boards = project.boards.iter().map(|d| match prev.boards.get(&d.id) {
        Some(p) => p.clone(),
        None => paths.free("", &sanitise(&d.name, "Board"), BOARD_EXT, d.id, &|_| false),
    }).collect();
    DocPaths { sheets, boards, moves }
}

/// The file names a project has, or would have if saved now.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DocNames {
    /// The `.ccprj` (or the lone `.ccsch`/`.ccpcb`) file name.
    pub project: String,
    /// Each sheet's path, relative to the project file, in project order.
    pub sheets: Vec<String>,
    /// Each board's path, relative to the project file, in project order.
    pub boards: Vec<String>,
}

/// The names `save` gives the project's files. `saved` is where it was opened from or last saved
/// (a `.ccprj`, a lone document, or nothing for a new project).
pub fn doc_names(project: &Project, saved: Option<&Path>) -> DocNames {
    let file_name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match saved.and_then(|p| target(project, p).ok()) {
        Some(Target::Lone(doc)) => {
            let name = file_name(&doc);
            let one = |n: usize| if n == 1 { vec![name.clone()] } else { vec![] };
            DocNames { project: name.clone(), sheets: one(project.sheets.len()), boards: one(project.boards.len()) }
        }
        Some(Target::Project(header)) => {
            let mut prev = listed_in(project, &header);
            prev.recall(project, &dir_of(&header));
            let DocPaths { sheets, boards, .. } = doc_paths(project, &prev, &[], Some(&dir_of(&header)));
            DocNames { project: file_name(&header), sheets, boards }
        }
        None => {
            let DocPaths { sheets, boards, .. } = doc_paths(project, &Previous::default(), &[], None);
            DocNames { project: format!("{}.{PROJECT_EXT}", sanitise(&project.name, "Project")), sheets, boards }
        }
    }
}

/// Every file of the project by path relative to the `.ccprj`, and the `.ccprj` text.
struct Rendered {
    header: String,
    files: BTreeMap<String, Vec<u8>>,
    /// Files the project names but was opened without: never written, nor removed if they are back.
    missing: BTreeSet<String>,
    /// Each document's id and path, and the sheet files left behind by renames.
    docs: Vec<(Id, String)>,
    moves: Vec<SheetMove>,
}

/// `local`: the files stay on this computer, so they may name its folders.
fn render(project: &Project, prev: &Previous, listed: &[String], dir: &Path, local: bool) -> Result<Rendered, Error> {
    let mut head = Doc::default();
    head.header(&ProjectHeader { format: format::of_project(project).into(), name: project.name.clone(), next_id: project.next_id, altium: project.altium.as_ref().map(|l| if local { l.local_from(dir) } else { l.shared_from(dir) }), kicad: project.kicad.as_ref().map(|l| if local { l.local_from(dir) } else { l.shared_from(dir) }), font: project.font.clone() })?;
    for p in &project.params {
        head.line("param", p)?;
    }
    for v in &project.variants {
        head.line("variant", v)?;
    }
    for l in &project.libraries {
        head.line("library", l)?;
    }
    for t in &project.harness_types {
        head.line("harness_type", t)?;
    }
    for n in &project.net_names {
        head.line("net_name", n)?;
    }
    let (mut files, mut missing, mut docs) = (BTreeMap::new(), BTreeSet::new(), vec![]);
    let DocPaths { sheets: sheet_paths, boards: board_paths, moves } = doc_paths(project, prev, listed, Some(dir));
    let keeps = prev.keeps(dir);
    let mut listed = vec![];
    for (sheet, path) in project.sheets.iter().zip(sheet_paths) {
        listed.push(DocRef { id: sheet.id, path: path.clone() });
        docs.push((sheet.id, path.clone()));
        files.insert(path, sheet_text(sheet)?.into_bytes());
    }
    for r in prev.in_place(listed, true) {
        head.line("sheet", &r)?;
    }
    let mut listed = vec![];
    for (board, path) in project.boards.iter().zip(board_paths) {
        listed.push(DocRef { id: board.id, path: path.clone() });
        docs.push((board.id, path.clone()));
        files.insert(path, board_text(board)?.into_bytes());
    }
    for r in prev.in_place(listed, false) {
        head.line("board", &r)?;
    }
    for m in &project.models {
        let path = model_path(m);
        head.line("model", &ModelRef { id: m.id, name: m.name.clone(), path: path.clone(), kicad: m.kicad.clone() })?;
        if m.missing() {
            missing.insert(path);
        } else {
            files.insert(path, m.step.clone());
        }
    }
    for m in &keeps.model_refs {
        if !project.models.iter().any(|o| o.id == m.id) {
            head.line("model", m)?;
        }
        missing.insert(m.path.clone());
    }
    if !project.logo.is_empty() {
        head.line("logo", &LogoRef { path: LOGO_FILE.into() })?;
        files.insert(LOGO_FILE.into(), project.logo.to_vec());
    }
    let lost = missing_pictures(project);
    if lost.contains_key(LOGO_FILE) {
        head.line("logo", &LogoRef { path: LOGO_FILE.into() })?;
    }
    // Only pictures a sheet still uses are saved.
    let used: std::collections::BTreeSet<&str> = project.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let sch::Kind::Image(m) = &i.kind { Some(m.hash.as_str()) } else { None }).collect();
    for (hash, png) in project.images.iter() {
        if used.contains(hash.as_str()) {
            files.insert(image_path(hash), png.clone());
        }
    }
    for l in keeps.images_with(files.keys().filter(|f| f.starts_with("images/") && f.ends_with(".png")).chain(lost.keys().filter(|f| *f != LOGO_FILE)).cloned()) {
        head.line("image", &l)?;
    }
    missing.extend(keeps.images);
    missing.extend(lost.into_keys());
    Ok(Rendered { header: head.0, files, missing, docs, moves })
}

// ---- reading

/// Split a document into its header and lines, checking the format tag.
pub(crate) fn parse_doc<H: DeserializeOwned, L: DeserializeOwned>(text: &str, format: &str, path: &str) -> Result<(H, Vec<L>), Error> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let (_, first) = lines.next().ok_or_else(|| format_err(format!("{path}: empty file")))?;
    check_format(&format_of(first, path)?, format, path)?;
    let header: H = serde_json::from_str(first).map_err(|e| format_err(format!("{path}:1: {e}")))?;
    let mut out = Vec::new();
    for (n, line) in lines {
        out.push(serde_json::from_str(line).map_err(|e| format_err(format!("{path}:{}: {e}", n + 1)))?);
    }
    Ok((header, out))
}

/// The format tag on a header line.
fn format_of(first: &str, path: &str) -> Result<String, Error> {
    #[derive(Deserialize)]
    struct Tag {
        format: String,
    }
    let tag: Tag = serde_json::from_str(first).map_err(|e| format_err(format!("{path}: not a CopperCraft file ({e})")))?;
    Ok(tag.format)
}

fn check_format(found: &str, want: &str, path: &str) -> Result<(), Error> {
    if found == want {
        return Ok(());
    }
    let number = |v: &str| v.parse::<u32>().unwrap_or(0);
    let (want_kind, want_ver) = want.split_once(' ').expect("format tags are `kind N`");
    match found.split_once(' ') {
        Some((kind, ver)) if kind == want_kind && (1..=number(want_ver)).contains(&number(ver)) => Ok(()),
        Some((kind, ver)) if kind == want_kind && number(ver) > number(want_ver) => {
            Err(format_err(format!("{path} was saved by a newer CopperCraft and holds things this version would lose (format `{found}`, this build reads `{want}`): update CopperCraft to open it")))
        }
        _ => Err(format_err(format!("{path}: format `{found}` is not `{want}`"))),
    }
}

/// A document path from a `.ccprj`: relative to it (it may climb out with `..`), never absolute.
fn relative(path: &str) -> Result<&Path, Error> {
    let p = Path::new(path);
    let ok = !path.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_) | Component::ParentDir)) && p.components().any(|c| matches!(c, Component::Normal(_)));
    if !ok {
        return Err(format_err(format!("`{path}` is not a path relative to the project")));
    }
    Ok(p)
}

/// Reads a file's bytes: the disk for [`open`], or anything else (a git revision) for [`open_with`].
pub type Read<'a> = &'a dyn Fn(&Path) -> std::io::Result<Vec<u8>>;

fn read_bytes(read: Read, dir: &Path, rel: &str) -> Result<Vec<u8>, Error> {
    let path = dir.join(relative(rel)?);
    read(&path).map_err(|e| format_err(format!("{}: {e}", path.display())))
}

/// Read a listed document, or None when its file is not there: a missing one is left out of the project.
fn read_text_if_present(read: Read, dir: &Path, rel: &str) -> Result<Option<String>, Error> {
    let path = dir.join(relative(rel)?);
    match read(&path) {
        Ok(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| format_err(format!("{rel} is not UTF-8 text"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format_err(format!("{}: {e}", path.display()))),
    }
}

fn parse_sheet(text: &str, path: &str) -> Result<sch::Sheet, Error> {
    Ok(parse_merged_sheet(text, path)?.0)
}

fn parse_merged_sheet(text: &str, path: &str) -> Result<(sch::Sheet, Was), Error> {
    let (h, items): (SheetHeader, Vec<SheetLine>) = parse_doc(text, SHEET_FORMAT, path)?;
    let mut items: Vec<Stacked<sch::Item>> = items.into_iter().map(|SheetLine::Item(i)| i).collect();
    if items.iter().any(|item| item.z.is_some()) {
        items.sort_by_key(|item| (item.z.unwrap_or(0), item.item.id));
    }
    let was = items.iter_mut().filter(|i| !i.was.is_empty()).map(|i| (i.item.id, std::mem::take(&mut i.was))).collect();
    let items = items.into_iter().map(|i| i.item.into()).collect();
    let sheet = sch::Sheet { id: h.id, name: h.name, file: h.file, size: h.size, items, params: h.params, template: h.template, system_font: h.system_font, frame: h.frame, port_xrefs: h.port_xrefs, imported: h.imported, guides: h.guides, device_items: h.device_items, display_unit: h.display_unit };
    Ok((sheet, was))
}

fn parse_board(text: &str, path: &str) -> Result<pcb::Board, Error> {
    Ok(parse_board_noting(text, path)?.0)
}

/// The board, and the ids [`pcb::Board::own_keepout_kinds`] dropped.
fn parse_board_noting(text: &str, path: &str) -> Result<(pcb::Board, Vec<Id>), Error> {
    let (h, lines): (BoardHeader, Vec<BoardLine>) = parse_doc(text, BOARD_FORMAT, path)?;
    let mut b = pcb::Board { id: h.id, name: h.name, file: h.file, schematic_constraints: h.schematic_constraints, imported: h.imported, stackup: h.stackup, layer_pairs: h.layer_pairs, not_held: h.not_held, ..Default::default() };
    let mut old_rooms = vec![];
    for l in lines {
        match l {
            BoardLine::Stack(v) => b.stack.layers.push(v),
            BoardLine::Fab(v) => b.fab = Some(v),
            BoardLine::Outline(v) => b.outline.push(v),
            BoardLine::Cutout(v) => b.cutouts.push(v),
            BoardLine::Net(v) => b.nets.push(v),
            BoardLine::Class(v) => b.classes.push(v),
            BoardLine::ComponentClass(v) => b.component_classes.push(v),
            BoardLine::Pair(v) => b.pairs.push(v),
            BoardLine::PairClass(v) => b.pair_classes.push(v),
            BoardLine::PadClass(v) => b.pad_classes.push(v),
            BoardLine::PolygonClass(v) => b.polygon_classes.push(v),
            BoardLine::Options(v) => b.options = Some(v),
            BoardLine::Rule(v) => b.rules.push(v),
            BoardLine::Component(v) => b.components.push(v.into()),
            BoardLine::Item(v) => b.items.push(v.into()),
            BoardLine::Array(v) => b.arrays.push(v),
            BoardLine::Room(v) => old_rooms.push(v),
            BoardLine::Union(v) => b.unions.push(v),
            BoardLine::Tuning(v) => b.tunings.push(v),
            BoardLine::Stripped(v) => b.stripped.push(v),
            BoardLine::KeepoutKinds(v) => b.keepout_kinds.push(v),
            BoardLine::OwnSettings(v) => b.own_settings.push(v),
            BoardLine::Shelved(v) => b.shelved.push(v.into()),
            BoardLine::Table(v) => b.tables.push(v),
            BoardLine::Impedance(v) => b.impedance.push(v),
        }
    }
    // Rooms are RoomDefinition rules: older versions kept them on lines of their own.
    // Rule names are unique, so one whose name is taken gets a free one, and keeps its own class.
    for r in &old_rooms {
        let used = |b: &pcb::Board, n: &str| b.rules.iter().any(|r| r.name() == n);
        let free = used(&b, &r.name).then(|| (2..).map(|k| format!("{} {k}", r.name)).find(|n| !used(&b, n) && old_rooms.iter().all(|o| o.name != *n))).flatten();
        crate::rooms::add(&mut b, free.as_ref().unwrap_or(&r.name), r.bottom, &r.outline).ok();
        if let (Some(_), Some(rule)) = (free, b.rules.last_mut()) {
            rule.set_scope1(&format!("InComponentClass('{}')", r.name.replace('\'', "''")));
            rule.set("COMMENT", format!("This room was called {} until rooms became rules: another rule has that name.", r.name));
        }
    }
    // A merge can leave a pattern that is not the one its copper was drawn as, or without some of
    // its copper: that copper is plain tracks.
    if !b.tunings.is_empty() {
        let items = b.items.iter().map(|i| (i.id, &**i)).collect();
        let fit: Vec<bool> = b.tunings.iter().map(|t| t.fits(&items)).collect();
        let mut fit = fit.into_iter();
        b.tunings.retain(|_| fit.next() == Some(true));
    }
    let dropped = b.own_keepout_kinds();
    // The outer layers always have their pads: older versions could leave a flag there.
    if !b.stripped.is_empty() {
        let cu: Vec<pcb::Layer> = b.stack.layers.iter().filter(|l| matches!(l.kind, pcb::StackKind::Signal | pcb::StackKind::Plane)).filter_map(|l| l.layer).collect();
        for s in &mut b.stripped {
            s.layers.retain(|l| Some(l) != cu.first() && Some(l) != cu.last());
        }
        b.stripped.retain(|s| !s.layers.is_empty());
    }
    Ok((b, dropped))
}

/// Parse a `.ccprj` and the documents it lists, relative to its folder `dir`.
fn parse_project(read: Read, dir: &Path, header: &str, header_name: &str) -> Result<Project, Error> {
    let (head, lines): (ProjectHeader, Vec<ProjectLine>) = parse_doc(header, PROJECT_FORMAT, header_name)?;
    let mut p = Project { name: head.name, next_id: head.next_id, altium: head.altium.map(|l| l.read_in(dir)), kicad: head.kicad.map(|l| l.read_in(dir)), font: head.font, ..Default::default() };
    let mut listed = vec![];
    let mut were = BTreeSet::new();
    let (mut found, mut missing) = (0, vec![]);
    for line in lines {
        match line {
            ProjectLine::Param(v) => p.params.push(v),
            ProjectLine::Variant(v) => p.variants.push(v),
            ProjectLine::Library(v) => p.libraries.push(v),
            ProjectLine::HarnessType(v) => p.harness_types.push(v),
            ProjectLine::NetName(v) => p.net_names.push(v),
            ProjectLine::Sheet(r) => match read_text_if_present(read, dir, &r.path)? {
                Some(text) => {
                    let (sheet, was) = parse_merged_sheet(&text, &r.path)?;
                    were.extend(was.into_values().flatten());
                    listed.push(Listed { what: "sheet", at: p.sheets.len(), path: r.path, own: sheet.id, id: r.id });
                    p.sheets.push(sheet.into());
                    found += 1;
                }
                None => missing.push(note_missing(&mut p, dir, r.id, &r.path)),
            },
            ProjectLine::Board(r) => match read_text_if_present(read, dir, &r.path)? {
                Some(text) => {
                    let (board, dropped) = parse_board_noting(&text, &r.path)?;
                    p.unowned_kinds.extend(dropped.into_iter().map(|id| (board.name.clone(), id)));
                    listed.push(Listed { what: "board", at: p.boards.len(), path: r.path, own: board.id, id: r.id });
                    p.boards.push(board.into());
                    found += 1;
                }
                None => missing.push(note_missing(&mut p, dir, r.id, &r.path)),
            },
            ProjectLine::Model(m) => {
                // A model is only looked at, so the design opens without its file: see `Model::missing`.
                let step = match read(&dir.join(relative(&m.path)?)) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound && m.path.starts_with("models/") => vec![],
                    _ => read_bytes(read, dir, &m.path)?,
                };
                // The file is named by its content's hash, so a save need not hash it again.
                let hash = m.path.strip_prefix("models/").and_then(|f| f.strip_suffix(".step")).filter(|h| step.is_empty() || h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
                p.models.push(Model { hash: hash.map(|h| StepHash::known(h.into())).unwrap_or_default(), kicad: m.kicad, ..Model::new(m.id, m.name, step) });
            }
            ProjectLine::Logo(l) => match missing::read_picture(read, dir, &l.path)? {
                Some(png) => p.logo = png.into(),
                None => p.logo_missing = true,
            },
            ProjectLine::Image(l) => {
                if let Some(png) = missing::read_picture(read, dir, &l.path)? {
                    p.images.insert(sha256_hex(&png), png);
                }
            }
        }
    }
    if found == 0 && !missing.is_empty() {
        return Err(format_err(format!("none of the files this project lists are here: {}. Put them back beside the project file and open it again", missing.join(", "))));
    }
    own_ids(&mut p, &listed, dir, header_name)?;
    own_item_ids(&mut p, &were);
    p.plain_documents();
    // A merge of two branches can bring in ids past the header's count: never reuse them.
    p.next_id = p.next_id.max(max_id(&p) + 1);
    Ok(p)
}

/// Remember a listed document whose file is not there, and return its name for the message when none is.
fn note_missing(p: &mut Project, dir: &Path, id: Id, path: &str) -> String {
    p.left.note(dir, id, path);
    p.next_id = p.next_id.max(id.0 + 1);
    listed_name(path)
}

/// A document as the `.ccprj` lists it.
struct Listed {
    what: &'static str,
    /// Its place in the project's sheets or boards.
    at: usize,
    path: String,
    /// The Id in the document itself, and the one the project gives it.
    own: Id,
    id: Id,
}

/// Give every document an Id of its own. Two branches that each add one hand out the same Id:
/// merging the `.ccprj` gives the second a new one there, which its own file cannot know yet, and
/// a merge by hand may leave both with the same. Any other difference between a document and the
/// project is a file that is not the one the project means, and is refused.
fn own_ids(p: &mut Project, listed: &[Listed], dir: &Path, header: &str) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    let mut next = p.next_id.max(max_id(p) + 1).max(listed.iter().map(|l| l.id.0 + 1).max().unwrap_or(0));
    for l in listed {
        let twin = || listed.iter().any(|o| o.path != l.path && o.own == l.own && o.id == l.own);
        if l.own != l.id && !twin() {
            return Err(format_err(format!("{path} holds {what} id {own}, but {header} lists it as {what} id {id}: it may be the file of another {what}. Put the right {path} back, from git or a backup; or, if this is the right one, change the id in its line of {header} to {own}", path = l.path, what = l.what, own = l.own.0, id = l.id.0)));
        }
        let id = if seen.insert(l.id) { l.id } else { next += 1; Id(next - 1) };
        if id != l.own {
            match l.what {
                "sheet" => p.sheets[l.at].id = id,
                _ => p.boards[l.at].id = id,
            }
        }
        if id != l.id {
            // The `.ccprj` does not know the new Id yet, and it is saved to its own file.
            p.left.note(dir, id, &l.path);
        }
    }
    Ok(())
}

/// Give every schematic item an Id of its own. Two branches that draw on different sheets hand out
/// the same Ids, and the sheets merge as separate files. Board parts and variant entries that name
/// such an Id could mean either part: they go back to the name, which is looked up on opening
/// (`coppercraft_connect::variants::load`). So do those that name one of `were`, the Ids a merge
/// of one sheet took from an item: git keeps a board only one branch changed as it is, so its
/// parts can still have the Id that is now the other branch's part.
fn own_item_ids(p: &mut Project, were: &BTreeSet<u64>) {
    let mut seen = HashSet::new();
    let twice: BTreeSet<u64> = p.sheets.iter().flat_map(|s| s.items.iter()).filter(|i| !seen.insert(i.id)).map(|i| i.id.0).collect();
    if twice.is_empty() && were.is_empty() {
        return;
    }
    let shared = |id: u64| twice.contains(&id) || were.contains(&id);
    let mut next = p.next_id.max(max_id(p) + 1);
    seen.clear();
    for k in 0..p.sheets.len() {
        if !p.sheets[k].items.iter().any(|i| twice.contains(&i.id.0)) {
            continue;
        }
        for i in p.sheets[k].items.iter_mut().filter(|i| twice.contains(&i.id.0)) {
            if !seen.insert(i.id) {
                i.id = Id(next);
                next += 1;
            }
        }
    }
    for b in 0..p.boards.len() {
        for c in 0..p.boards[b].components.len() {
            let part = &p.boards[b].components[c];
            let (key, link) = (key_names(&part.part, shared), part.unique_id.strip_prefix("channel:").is_some_and(|l| key_names(l, shared)));
            if key || link {
                let part = &mut p.boards[b].components[c];
                part.part.clear();
                if link {
                    part.unique_id.clear();
                }
            }
        }
    }
    p.variants.iter_mut().for_each(|v| v.by_name(shared));
}

/// A board from the text of its `.ccpcb`, for tools that work on one file (a merge driver).
pub fn read_board(text: &str) -> Result<pcb::Board, Error> {
    parse_board(text, "the board")
}

/// A sheet from the text of a `.ccsch`.
pub fn read_sheet(text: &str) -> Result<sch::Sheet, Error> {
    parse_sheet(text, "the sheet")
}

/// The text of a sheet's `.ccsch`.
pub fn write_sheet(sheet: &sch::Sheet) -> Result<String, Error> {
    sheet_text(sheet)
}

/// The text of a board's `.ccpcb`.
pub fn write_board(board: &pcb::Board) -> Result<String, Error> {
    board_text(board)
}

/// A sheet or board text rewritten in canonical order (as a save would write it), for tools
/// such as a merge driver. Project files and anything else come back unchanged.
pub fn canonical(text: &str) -> Result<String, Error> {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    match format_of(first, "")?.split_once(' ').map(|(k, _)| k) {
        Some("ccsch") => parse_merged_sheet(text, "").and_then(|(s, was)| merged_sheet_text(&s, &was)),
        Some("ccpcb") => board_text(&parse_board(text, "")?),
        Some(change_order::EXT) => change_order::text(&change_order::parse(text, "")?),
        _ => Ok(text.to_string()),
    }
}

/// The largest Id in use, so a project opened from one hands out fresh ids.
fn max_id(p: &Project) -> u64 {
    let sch = p.sheets.iter().flat_map(|s| std::iter::once(s.id).chain(s.items.iter().map(|i| i.id)));
    let pcb = p.boards.iter().flat_map(|b| std::iter::once(b.id).chain(b.components.iter().flat_map(|c| std::iter::once(c.id).chain(c.footprint.items.iter().map(|i| i.id)))).chain(b.items.iter().chain(&b.shelved).map(|i| i.id))
        .chain(b.arrays.iter().map(|a| a.id)).chain(b.unions.iter().map(|u| u.id)).chain(b.tunings.iter().map(|t| t.id)).chain(b.tables.iter().map(|t| t.id)));
    sch.chain(pcb).chain(p.models.iter().map(|m| m.id)).map(|i| i.0).max().unwrap_or(0)
}

// ---- paths

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// The file beside the `.ccprj` at `header` that keeps its KiCad originals.
pub fn kept_kicad_path(header: &Path) -> Option<PathBuf> {
    has_ext(header, PROJECT_EXT).then(|| header.with_extension("cckicad"))
}

/// The `.ccprj` files directly inside a folder.
fn projects_in(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file() && has_ext(p, PROJECT_EXT)).collect();
    found.sort();
    Ok(found)
}

/// Where `save` writes for a requested path: a `.ccprj` path as is; a folder (or any path with
/// no recognised extension) gets its only `.ccprj` or `<project name>.ccprj`; a `.ccsch` or `.ccpcb` is a lone document.
enum Target {
    Project(PathBuf),
    Lone(PathBuf),
}

fn target(project: &Project, path: &Path) -> Result<Target, Error> {
    if has_ext(path, SHEET_EXT) || has_ext(path, BOARD_EXT) {
        return Ok(Target::Lone(path.to_path_buf()));
    }
    if has_ext(path, PROJECT_EXT) && !path.is_dir() {
        return Ok(Target::Project(path.to_path_buf()));
    }
    let existing = if path.is_dir() { projects_in(path)? } else { vec![] };
    Ok(Target::Project(match existing.as_slice() {
        [one] => one.clone(),
        _ => path.join(format!("{}.{PROJECT_EXT}", sanitise(&project.name, "Project"))),
    }))
}

// ---- disk

/// Write `bytes` to `path` through a temporary file and a rename. An unchanged file is left
/// alone, so its modification time stays put.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    whole::write_all(&[whole::Change::write(path.to_path_buf(), bytes)]).map(drop)
}

/// Write each of `files`, or take it away where it has no bytes, all of them or none: each is written under a temporary name first, so a
/// full disk or a folder that is read-only is found before anything is replaced. An unchanged file
/// is left alone, so its modification time stays put.
pub fn write_all(files: &[(PathBuf, Option<Vec<u8>>)]) -> Result<(), Error> {
    let changes: Vec<Change> = files.iter().map(|(path, bytes)| Change { path: path.clone(), bytes: bytes.as_deref(), was: None }).collect();
    whole::write_all(&changes).map(drop)
}

fn dir_of(path: &Path) -> PathBuf {
    path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf()
}

/// The file [`save`] of `project` to `path` would write as the project (or lone document).
pub fn destination(project: &Project, path: &Path) -> Result<PathBuf, Error> {
    Ok(match target(project, path)? {
        Target::Lone(file) | Target::Project(file) => file,
    })
}

/// Save the project. `path` is the `.ccprj` to write, a folder to write `<name>.ccprj` in, or a
/// lone `.ccsch`/`.ccpcb` when the project is
/// just that one document. Returns the file written, which is the path to open it again. The files
/// of sheets and boards it no longer has stay: [`save_own`] sees to those that are to be deleted.
pub fn save(project: &Project, path: &Path) -> Result<PathBuf, Error> {
    save_own(project, path, &|_| Err("only a save of the open project deletes files".into())).map(|s| s.file)
}

/// [`save`], and move the files of the documents in [`Project::doomed`] to the Trash with `trash`.
pub fn save_own(project: &Project, path: &Path, trash: Trash) -> Result<Saved, Error> {
    save_own_with(project, path, trash, None)
}

/// The project's own part library, written with it: its path and what it is to hold.
pub type Library<'a> = Option<(&'a Path, &'a str)>;

/// [`save_own`], with the project's `library`: all of the files are written, or none.
pub fn save_own_with(project: &Project, path: &Path, trash: Trash, library: Library) -> Result<Saved, Error> {
    write_project(project, path, &Over::Own(trash), library)
}

/// [`save`] into a folder that only holds a copy of `project`, as an autosave is: what the project
/// no longer has is removed from it for good.
pub fn save_mirror(project: &Project, path: &Path) -> Result<PathBuf, Error> {
    write_project(project, path, &Over::Mirror, None).map(|s| s.file)
}

/// [`save`] over a project that is not this one: its documents are removed, and none of its file names are taken over (sheets are matched by id, which two
/// unrelated projects share).
pub fn save_replacing(project: &Project, path: &Path) -> Result<PathBuf, Error> {
    save_replacing_with(project, path, None).map(|s| s.file)
}

/// [`save_replacing`], with the project's `library`: all of the files are written, or none.
pub fn save_replacing_with(project: &Project, path: &Path, library: Library) -> Result<Saved, Error> {
    write_project(project, path, &Over::Other, library)
}

/// What a save writes over.
enum Over<'a> {
    /// The project's own files, if any.
    Own(Trash<'a>),
    Mirror,
    /// Another project.
    Other,
}

fn write_project(project: &Project, path: &Path, over: &Over, library: Library) -> Result<Saved, Error> {
    let library = library.map(|(path, text)| Change::write(path.to_path_buf(), text.as_bytes()));
    let header = match target(project, path)? {
        Target::Lone(doc) => return Ok(Saved { file: save_lone(project, &doc, library)?, left: project.left.clone(), warnings: vec![] }),
        Target::Project(h) => h,
    };
    let dir = dir_of(&header);
    let mut prev = read_previous(&header);
    let (own, keep_names) = (matches!(over, Over::Own(_)), !matches!(over, Over::Other));
    let mut warnings = if own {
        prev.set_apart(&project.left, &dir)
    } else {
        vec![]
    };
    if own {
        prev.recall(project, &dir);
    }
    let fresh = Previous::default();
    let rendered = render(project, if keep_names { &prev } else { &fresh }, if own { &[] } else { &prev.files }, &dir, matches!(over, Over::Mirror))?;
    let orders = change_order::to_save(&header, &project.change_orders, keep_names)?;
    // Where names ignore case (macOS, Windows), `Main` and `main` are one file, which gets the
    // new spelling. Over its own files a save takes no name that another file has.
    let was = |new: &str| {
        let old = prev.files.iter().filter(|_| !own).find(|k| *k != new && k.to_lowercase() == new.to_lowercase())?;
        let (old, new) = (dir.join(old), dir.join(new));
        old.canonicalize().is_ok_and(|o| new.canonicalize().is_ok_and(|n| n == o)).then_some(old)
    };
    let mut changes = vec![];
    for (rel, bytes) in &rendered.files {
        changes.push(Change { was: was(rel), ..Change::write(dir.join(relative(rel)?), bytes) });
    }
    if orders.is_some() || !keep_names {
        changes.push(Change { path: change_order::path_of(&header), bytes: orders.as_ref().map(|t| t.as_bytes()), was: None });
    }
    changes.extend(library);
    // Last: until it is there, the project is the old one.
    changes.push(Change::write(header.clone(), rendered.header.as_bytes()));
    let stale = whole::write_all(&changes)?;
    // Only our own kinds of file in the project's own folder: a hand-edited `.ccprj`, or one from
    // somebody else, cannot make a save delete anything else.
    let ours = |p: &str| in_folder(p) && (has_ext(Path::new(p), SHEET_EXT) || has_ext(Path::new(p), BOARD_EXT) || (p.starts_with("models/") && has_ext(Path::new(p), "step")) || p == LOGO_FILE || (p.starts_with("images/") && has_ext(Path::new(p), "png")));
    let is_doc = |p: &str| has_ext(Path::new(p), SHEET_EXT) || has_ext(Path::new(p), BOARD_EXT);
    // A file this project is missing stays missing: over another project, that one's copy is not ours.
    let mut gone: Vec<&String> = prev.files.iter().filter(|old| ours(old) && (!own || !is_doc(old))).filter(|old| !rendered.files.contains_key(*old) && (!keep_names || !rendered.missing.contains(*old))).collect();
    // An old name can still be a file just written, on a disk that ignores case or how
    // Unicode spells a letter: compare the files themselves, not their names.
    let written: BTreeSet<PathBuf> = rendered.files.keys().filter_map(|k| dir.join(relative(k).ok()?).canonicalize().ok()).collect();
    let (mut left, more) = match over {
        Over::Own(trash) => removed::settle(project, &header, &prev, &written, *trash),
        _ => Default::default(),
    };
    warnings.extend(more);
    if own {
        for (id, rel) in &rendered.docs {
            left.note(&dir, *id, rel);
        }
        for sheet in &project.sheets {
            left.named(&dir, sheet.id, &sheet.name);
        }
        let pictures: Vec<&String> = gone.iter().copied().filter(|p| p.starts_with("images/")).collect();
        let shown = removed::still_shown(&dir, &prev, &pictures);
        gone.retain(|p| !shown.contains(*p));
    }
    for old in gone {
        let path = dir.join(old);
        if !path.canonicalize().is_ok_and(|p| written.contains(&p)) && let Err(e) = std::fs::remove_file(&path) && e.kind() != std::io::ErrorKind::NotFound {
            warnings.push(format!("the project no longer uses {}, which could not be deleted: {e}. Delete it yourself", path.display()));
        }
    }
    retire(project, &header, &dir, &rendered.moves, &written, &mut warnings);
    warnings.extend(stale.iter().map(|f| format!("{} is what a file was before this save and could not be deleted. Delete it yourself", f.display())));
    Ok(Saved { file: header, left, warnings })
}

/// Remove the old file of a renamed sheet, once the new one is written and listed: leave it when
/// another project shares it, it changed since it was read (or that cannot be told), or it is
/// outside the project's folder.
fn retire(project: &Project, header: &Path, dir: &Path, moves: &[SheetMove], written: &BTreeSet<PathBuf>, warnings: &mut Vec<String>) {
    for m in moves {
        let (id, from) = (m.id, &m.old);
        let Ok(rel) = relative(from) else { continue };
        if !in_folder(from) {
            continue;
        }
        let old = dir.join(rel);
        if old.canonicalize().is_ok_and(|p| written.contains(&p)) || other_project(header, &old).is_some() || project.left.changed_since(dir, id, from) != Some(false) {
            continue;
        }
        if let Err(e) = std::fs::remove_file(&old) && e.kind() != std::io::ErrorKind::NotFound {
            warnings.push(format!("{} is no longer used, after its sheet was renamed, and could not be deleted: {e}. Delete it yourself", old.display()));
        }
    }
}

fn save_lone(project: &Project, path: &Path, library: Option<Change>) -> Result<PathBuf, Error> {
    let lone = |what: &str| format_err(format!("{} holds one {what}; this project has {} sheets, {} boards and {} models, so save it as a .{PROJECT_EXT}", path.display(), project.sheets.len(), project.boards.len(), project.models.len()));
    // What a lone document has no place for. The library a save writes beside the file is kept there.
    let lost: Vec<&str> = [
        ("parameters", !project.params.is_empty()),
        ("variants", !project.variants.is_empty()),
        ("harness types", !project.harness_types.is_empty()),
        ("libraries", project.libraries.iter().any(|l| !(l.name == "project" && l.url.is_empty()))),
        ("a logo", !project.logo.is_empty() || project.logo_missing),
        ("images", !project.images.is_empty()),
        ("change orders", !project.change_orders.is_empty()),
    ].into_iter().filter_map(|(what, there)| there.then_some(what)).collect();
    if !lost.is_empty() {
        return Err(format_err(format!("{} holds only one document and would lose this project's {}; nothing was saved. Save it as a project (.{PROJECT_EXT})", path.display(), lost.join(", "))));
    }
    let text = if has_ext(path, SHEET_EXT) {
        match (project.sheets.as_slice(), project.boards.is_empty(), project.models.is_empty()) {
            ([sheet], true, true) => sheet_text(sheet)?,
            _ => return Err(lone("sheet")),
        }
    } else {
        match (project.boards.as_slice(), project.sheets.is_empty(), project.models.is_empty()) {
            ([board], true, true) => board_text(board)?,
            _ => return Err(lone("board")),
        }
    };
    let doc = Change::write(path.to_path_buf(), text.as_bytes());
    whole::write_all(&library.into_iter().chain([doc]).collect::<Vec<_>>())?;
    Ok(path.to_path_buf())
}

/// The hidden copy a stopped save left of the file at `path`, if any, newest first.
fn newest_old(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    whole::old_copies(&dir_of(path)).into_iter().find(|(file, _)| file.as_str() == name.as_str()).map(|(_, copy)| copy)
}

/// The hidden old copy of a `.ccprj` in `dir`, if any, newest first: the file it belongs to and
/// the copy.
fn newest_project_old(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    whole::old_copies(dir).into_iter().find(|(file, _)| has_ext(Path::new(file.as_str()), PROJECT_EXT)).map(|(file, copy)| (dir.join(file), copy))
}

/// Put back the newest hidden copy a stopped save left of the project at `path` (a `.ccprj`, a
/// lone document or a folder), unless the file is there already. Returns the file put back.
pub fn restore_old(path: &Path) -> Result<Option<PathBuf>, Error> {
    let (target, copy) = if path.is_dir() {
        if !projects_in(path)?.is_empty() {
            return Ok(None);
        }
        let Some((target, copy)) = newest_project_old(path) else { return Ok(None) };
        (target, copy)
    } else {
        let target = path.to_path_buf();
        let Some(copy) = newest_old(&target) else { return Ok(None) };
        (target, copy)
    };
    Ok(whole::put_back(&target, &copy)?.then_some(target))
}

/// Open a `.ccprj`, a lone `.ccsch` or `.ccpcb`, or a folder holding one `.ccprj`. The file's format tag decides, not its extension.
pub fn open(path: &Path) -> Result<Project, Error> {
    let file = locate(path)?;
    if !file.is_file() && let Some(copy) = newest_old(&file) {
        return Err(format_err(format!("{} is missing, but a save that stopped halfway left the hidden copy {}. Rename it to {} to get it back, or run project.open with \"restore\": true", file.display(), copy.display(), file.file_name().unwrap_or_default().display())));
    }
    let mut p = open_with(&file, &|p| std::fs::read(p))?;
    let missing = missing_documents(&p, &file);
    if !missing.is_empty() {
        p.left.know(&file, &missing);
    }
    let names: Vec<(Id, String)> = p.sheets.iter().map(|s| (s.id, s.name.clone())).collect();
    p.left.remember(&file, &names);
    p.templates = crate::frame::load_dir(&dir_of(&file)).0.into();
    Ok(p)
}

/// The files that hold the project at `path` (as [`open`] takes it): the `.ccprj` and the sheets
/// and boards it lists, or the lone document. Other projects' files in the same folder are not among them.
pub fn own_files(path: &Path) -> Vec<PathBuf> {
    let Ok(file) = locate(path) else { return vec![] };
    let dir = dir_of(&file);
    let prev = read_previous(&file);
    let docs: Vec<PathBuf> = prev.sheets.values().chain(prev.boards.values()).filter_map(|rel| Some(dir.join(relative(rel).ok()?))).collect();
    std::iter::once(file).chain(docs).collect()
}

/// Whether a path a project gives stays in the project's own folder.
fn in_folder(rel: &str) -> bool {
    Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))
}

/// The file `open` reads for `path`: `path` itself, or a folder's single .ccprj.
pub fn locate(path: &Path) -> Result<PathBuf, Error> {
    Ok(if path.is_dir() {
        match projects_in(path)?.as_slice() {
            [one] => one.clone(),
            [] => {
                if let Some((file, copy)) = newest_project_old(path) {
                    return Err(format_err(format!("{} has no .{PROJECT_EXT} file, but a save that stopped halfway left the hidden copy {}. Rename it to {} to get it back, or run project.open on the folder with \"restore\": true", path.display(), copy.display(), file.file_name().unwrap_or_default().display())));
                }
                return Err(format_err(format!("{} has no .{PROJECT_EXT} file", path.display())));
            }
            _ => return Err(format_err(format!("{} has several .{PROJECT_EXT} files; open one of them", path.display()))),
        }
    } else {
        path.to_path_buf()
    })
}

/// Open the `.ccprj`, `.ccsch` or `.ccpcb` at `file`, reading it and the documents it lists
/// through `read` (given paths joined onto `file`'s folder, possibly with `..` in them).
pub fn open_with(file: &Path, read: Read) -> Result<Project, Error> {
    let bytes = read(file).map_err(|e| format_err(format!("{}: {e}", file.display())))?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = String::from_utf8(bytes).map_err(|_| format_err(format!("{} is not a CopperCraft file", file.display())))?;
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let tag = format_of(first, &name)?;
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut p = match tag.split_once(' ').map(|(k, _)| k) {
        Some("ccsch") => Project { name: stem, sheets: vec![parse_sheet(&text, &name)?.into()], ..Default::default() },
        Some("ccpcb") => {
            let (board, dropped) = parse_board_noting(&text, &name)?;
            let unowned_kinds = dropped.into_iter().map(|id| (board.name.clone(), id)).collect();
            Project { name: stem, boards: vec![board.into()], unowned_kinds, ..Default::default() }
        }
        _ => {
            let mut p = parse_project(read, &dir_of(file), &text, &name)?;
            // One that cannot be read does not keep the design from opening: `project.open` warns.
            p.change_orders = change_order::load_with(file, read).unwrap_or_default().into();
            return Ok(p);
        }
    };
    p.next_id = max_id(&p) + 1;
    Ok(p)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod outer_flag_tests {
    use super::*;

    #[test]
    fn a_stale_flag_on_an_outer_layer_is_dropped_on_reading() {
        let mut b = pcb::Board { id: crate::Id(1), name: "B".into(), file: "B.ccpcb".into(), ..Default::default() };
        let layer = |l: u8| serde_json::from_value::<pcb::StackLayer>(serde_json::json!({"name": format!("L{l}"), "kind": "signal", "layer": {"copper": l}, "thickness": 35000})).unwrap();
        b.stack.layers = (0..4).map(layer).collect();
        b.stripped = vec![pcb::Stripped { id: crate::Id(2), pad: None, layers: vec![pcb::Layer::Copper(1), pcb::Layer::Copper(3)] }];
        let mut p = crate::Project::new("P");
        p.boards.push(b.into());
        let dir = std::env::temp_dir().join(format!("coppercraft-outer-flags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let back = open(&save(&p, &dir.join("p.ccprj")).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.boards[0].stripped[0].layers, [pcb::Layer::Copper(1)]);
    }
}
