//! What the Projects panel lists: one tree for a project (its sheets as the sheet symbols nest
//! them, its boards, libraries, variants and export sets), and the lines of it that show with
//! some rows folded or while searching. Made when something changes, not on every frame.

use super::project_find::{Hit, holds};
use super::project_libs::Lib;
use super::project_marks::{Check, Checks, Entry, Git};
use crate::shell::panel_rows::{Fold, Glyph};
use crate::shell::DocKind;
use coppercraft_model::file::{self, DocNames, Entry as Listed, listed_name};
use coppercraft_model::{Project, sch};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Rows listed in one group of a library; search finds the rest of a whole KiCad import.
const SHOWN: usize = 200;

/// The two lists of a library.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Group {
    Parts,
    Footprints,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Parts => "Parts",
            Group::Footprints => "Footprints",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum What {
    Project,
    Sources,
    Doc(DocKind, usize),
    /// A board's layer stack page, by board index.
    Stack(usize),
    /// A listed sheet or board whose file is not on disk.
    Missing,
    Libraries,
    Lib(usize),
    Variants,
    /// None: the base design.
    Variant(Option<String>),
    Outputs,
    Job(PathBuf),
    /// What else is in the project's folder.
    Files,
    Dir(PathBuf),
    File(PathBuf),
}

pub(super) struct Node {
    pub what: What,
    /// The same row keeps the same key while the design changes.
    pub key: String,
    pub glyph: Option<Glyph>,
    pub depth: usize,
    pub label: String,
    /// Its full file name, or what it is, for the pointer resting on it.
    pub file: String,
    pub note: String,
    pub dirty: bool,
    pub check: Check,
    pub git: Option<Git>,
    /// Its Altium original was changed outside.
    pub outside: bool,
    up: Option<usize>,
    /// The rows inside it are the ones after it, up to here.
    pub end: usize,
    /// Folded until someone opens it.
    shut: bool,
}

/// What the tree shows that is not in the project itself.
pub(super) struct Facts<'a> {
    pub names: &'a DocNames,
    /// Each sheet and how deep it is in the hierarchy, in order.
    pub order: &'a [(usize, usize)],
    /// Whether a sheet or board has changes that are not saved.
    pub changed: &'a dyn Fn(DocKind, usize) -> bool,
    pub libs: &'a [Lib],
    pub jobs: &'a [PathBuf],
    /// The folder of a saved project.
    pub dir: Option<&'a Path>,
    /// Listed sheets and boards whose files were not there when the project opened.
    pub missing: &'a [Listed],
    /// The project file itself is not saved.
    pub dirty: bool,
    pub checks: &'a Checks,
    pub git: &'a HashMap<PathBuf, Git>,
    /// Everything in that folder.
    pub folder: &'a [Entry],
    /// The Altium files that were changed outside, by name.
    pub outside: &'a [String],
}

/// A file's name without its ending.
pub(super) fn stem(file: &Path) -> String {
    file.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A document's name without the file ending an imported one can carry.
fn bare(name: &str) -> &str {
    let ending = |(_, e): &(&str, &str)| ["ccsch", "ccpcb", "schdoc", "pcbdoc", "kicad_sch", "kicad_pcb"].contains(&e.to_lowercase().as_str());
    name.rsplit_once('.').filter(ending).map_or(name, |n| n.0)
}

#[derive(Default)]
struct Tree(Vec<Node>);

impl Tree {
    fn add(&mut self, up: Option<usize>, what: What, key: String, glyph: impl Into<Option<Glyph>>, label: impl Into<String>) -> &mut Node {
        let depth = up.map_or(0, |u| self.0[u].depth + 1);
        self.0.push(Node { what, key, glyph: glyph.into(), depth, label: label.into(), file: String::new(), note: String::new(), dirty: false, check: Check::default(), git: None, outside: false, up, end: 0, shut: false });
        self.0.last_mut().expect("just added")
    }

    fn folder(&mut self, up: usize, what: What, key: &str, label: &str) -> usize {
        self.add(Some(up), what, key.into(), Glyph::Folder, label);
        self.0.len() - 1
    }
}

/// The tree of one project.
pub(super) fn tree(p: &Project, f: &Facts) -> Vec<Node> {
    let git = |file: &Path| f.dir.and_then(|d| f.git.get(&d.join(file))).copied();
    let mut t = Tree::default();
    let top = t.add(None, What::Project, "project".into(), Glyph::Project, stem(Path::new(&f.names.project)));
    top.outside = f.outside.iter().any(|o| o.to_lowercase().ends_with(".prjpcb"));
    (top.file, top.dirty, top.git) = (f.names.project.clone(), f.dirty, git(Path::new(&f.names.project)));

    let sources = t.folder(0, What::Sources, "src", "Documents");
    t.0[sources].check = f.checks.rest;
    let doc = |t: &mut Tree, up: usize, kind, i: usize, id: u64, (name, from): (&str, &str), file: Option<&String>, glyph| {
        let file = file.cloned().unwrap_or_default();
        let label = if name.trim().is_empty() { stem(Path::new(&file)) } else { bare(name).to_string() };
        let node = t.add(Some(up), What::Doc(kind, i), format!("doc:{id}"), glyph, label);
        (node.dirty, node.check, node.git) = ((f.changed)(kind, i), f.checks.doc(id), git(Path::new(&file)));
        node.outside = f.outside.iter().any(|o| o == from);
        node.file = file;
    };
    // The row each depth of the hierarchy goes under.
    let mut above = vec![sources];
    for &(i, depth) in f.order {
        let Some(s) = p.sheets.get(i) else { continue };
        above.truncate(depth + 1);
        doc(&mut t, above[above.len() - 1], DocKind::Schematic, i, s.id.0, (&s.name, &s.file), f.names.sheets.get(i), Glyph::Sheet);
        above.push(t.0.len() - 1);
    }
    for (i, b) in p.boards.iter().enumerate() {
        doc(&mut t, sources, DocKind::Pcb, i, b.id.0, (&b.name, &b.file), f.names.boards.get(i), if b.arrays.is_empty() { Glyph::Board } else { Glyph::Panel });
        if b.arrays.is_empty() {
            let row = t.0.len() - 1;
            t.add(Some(row), What::Stack(i), format!("stack:{}", b.id.0), Glyph::Stack, "Layer Stack");
        }
    }
    for e in f.missing {
        let node = t.add(Some(sources), What::Missing, format!("missing:{}", e.rel), if e.sheet { Glyph::Sheet } else { Glyph::Board }, listed_name(&e.rel));
        node.file = e.rel.clone();
    }

    let libs = t.folder(0, What::Libraries, "libs", "Libraries");
    for (i, l) in f.libs.iter().enumerate() {
        let node = t.add(Some(libs), What::Lib(i), l.key(), Glyph::Library, &l.title);
        (node.file, node.dirty, node.shut) = (l.file.clone(), l.dirty(), l.remove.is_some());
        node.note = match (l.parts.len(), l.footprints.len()) {
            (0, 0) => "Empty".into(),
            (0, 1) => "1 footprint".into(),
            (0, n) => format!("{n} footprints"),
            (n, _) => n.to_string(),
        };
        node.git = l.path.as_deref().and_then(git);
    }

    let variants = t.folder(0, What::Variants, "variants", "Variants");
    let active = p.variants.iter().find(|v| v.active);
    t.0[variants].shut = true;
    t.0[variants].note = active.map_or(if p.variants.is_empty() { "None" } else { "[No Variations]" }, |v| &v.name).into();
    if !p.variants.is_empty() {
        let mut variant = |name: Option<&str>, on: bool, file: String| {
            let node = t.add(Some(variants), What::Variant(name.map(str::to_string)), format!("variant:{name:?}"), Glyph::Variant, name.unwrap_or("[No Variations]"));
            (node.note, node.file) = (if on { "Current" } else { "" }.into(), file);
        };
        variant(None, active.is_none(), "The base design: every part fitted".into());
        for v in &p.variants {
            variant(Some(&v.name), v.active, format!("{} parts not fitted", v.not_fitted.len()));
        }
    }

    let outputs = t.folder(0, What::Outputs, "out", "Outputs");
    (t.0[outputs].shut, t.0[outputs].note) = (true, if f.jobs.is_empty() { "None" } else { "" }.into());
    for j in f.jobs {
        let node = t.add(Some(outputs), What::Job(j.clone()), format!("job:{}", j.display()), Glyph::Job, stem(j));
        (node.file, node.git) = (j.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), git(j));
    }

    other_files(&mut t, p, f);

    for i in (0..t.0.len()).rev() {
        t.0[i].end = t.0[i].end.max(i + 1);
        if let Some(up) = t.0[i].up {
            t.0[up].end = t.0[up].end.max(t.0[i].end);
        }
    }
    t.0
}

/// The files in the project's folder that have no row of their own above, in their folders.
fn other_files(t: &mut Tree, p: &Project, f: &Facts) {
    let Some(dir) = f.dir else { return };
    let there: HashSet<PathBuf> = f.folder.iter().filter(|e| !e.dir).map(|e| e.path.clone()).collect();
    let names = [&f.names.project].into_iter().chain(&f.names.sheets).chain(&f.names.boards).map(|n| dir.join(n));
    let mut own: HashSet<PathBuf> = names.chain(f.jobs.iter().cloned()).chain(f.libs.iter().filter_map(|l| l.path.clone())).collect();
    let models = model_rows(p, dir, &there);
    let pictures = picture_rows(p, dir, &there);
    own.extend(models.iter().map(|(_, path)| path.clone()).chain(pictures.iter().map(|(_, path)| path.clone())));
    asset_folder(t, "models", "3D Models", &dir.join("models"), models);
    asset_folder(t, "pictures", "Pictures", &dir.join("images"), pictures);
    // A folder with nothing else in it is left out too.
    let shown: HashSet<&Path> = f.folder.iter().filter(|e| !e.dir && !own.contains(&e.path)).flat_map(|e| e.path.ancestors()).collect();
    if shown.is_empty() {
        return;
    }
    let mut above = vec![t.folder(0, What::Files, "files", "Other Files")];
    t.0[above[0]].shut = true;
    for e in f.folder.iter().filter(|e| shown.contains(e.path.as_path())) {
        let label = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        above.truncate(e.depth + 1);
        let (what, glyph) = if e.dir { (What::Dir(e.path.clone()), Glyph::Folder) } else { (What::File(e.path.clone()), Glyph::Job) };
        let node = t.add(above.last().copied(), what, format!("file:{}", e.path.display()), glyph, label);
        (node.file, node.shut) = (e.path.display().to_string(), true);
        if e.dir {
            above.push(t.0.len() - 1);
        }
    }
}

/// Endings that a model's name from an import can carry; one without them keeps its dots.
const MODEL_ENDS: [&str; 10] = ["step", "stp", "wrl", "stl", "igs", "iges", "3mf", "obj", "sat", "x_t"];

/// The short content code shown for a file with no name.
fn short_code(hash: &str) -> String {
    hash.chars().take(8).collect()
}

/// The name a model is shown by: its own name without a folder or 3D file ending, else its content code.
fn model_label(name: &str, hash: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let stem = base.rsplit_once('.').filter(|(_, end)| MODEL_ENDS.contains(&end.to_lowercase().as_str())).map_or(base, |(stem, _)| stem).trim();
    if stem.is_empty() { short_code(hash) } else { stem.to_string() }
}

/// The project's models that are on disk, sorted by name and numbered where names clash.
fn model_rows(p: &Project, dir: &Path, there: &HashSet<PathBuf>) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = p.models.iter().filter_map(|m| {
        let path = dir.join(file::model_path(m));
        there.contains(&path).then(|| (model_label(&m.name, m.sha256()), path))
    }).collect();
    found.sort_by_cached_key(|(name, _)| name.to_lowercase());
    let all: HashSet<String> = found.iter().map(|(name, _)| name.to_lowercase()).collect();
    let mut used = HashSet::new();
    found
        .into_iter()
        .map(|(name, path)| {
            let label = if used.insert(name.to_lowercase()) {
                name
            } else {
                let mut n = 2;
                loop {
                    let code = format!("{name} {n}");
                    if !all.contains(&code.to_lowercase()) && used.insert(code.to_lowercase()) {
                        break code;
                    }
                    n += 1;
                }
            };
            (label, path)
        })
        .collect()
}

/// The project's pictures that are on disk, by their short content code.
fn picture_rows(p: &Project, dir: &Path, there: &HashSet<PathBuf>) -> Vec<(String, PathBuf)> {
    let used: BTreeSet<&str> = p.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let sch::Kind::Image(m) = &i.kind { Some(m.hash.as_str()) } else { None }).collect();
    used.into_iter()
        .filter_map(|hash| {
            let path = dir.join(file::image_path(hash));
            there.contains(&path).then(|| (short_code(hash), path))
        })
        .collect()
}

/// A folder of used files, folded at the start, with the count at the right.
fn asset_folder(t: &mut Tree, key: &str, title: &str, dir: &Path, rows: Vec<(String, PathBuf)>) {
    if rows.is_empty() {
        return;
    }
    let at = t.folder(0, What::Dir(dir.to_path_buf()), key, title);
    (t.0[at].shut, t.0[at].note, t.0[at].file) = (true, rows.len().to_string(), dir.display().to_string());
    for (label, path) in rows {
        let node = t.add(Some(at), What::File(path.clone()), format!("file:{}", path.display()), Glyph::Job, label);
        node.file = path.display().to_string();
    }
}

/// The rows someone folded (false) or opened (true), by key.
pub(super) type Folds = HashMap<String, bool>;

impl Node {
    pub fn is_open(&self, folds: &Folds) -> bool {
        folds.get(&self.key).copied().unwrap_or(!self.shut)
    }

    fn holds_rows(&self, i: usize, libs: &[Lib]) -> bool {
        self.end > i + 1 || matches!(self.what, What::Lib(l) if !libs[l].parts.is_empty() || !libs[l].footprints.is_empty())
    }
}

/// Fold every row but the project, or open them all if none is open.
pub(super) fn fold_all(nodes: &[Node], libs: &[Lib], folds: &mut Folds) {
    let rows: Vec<&Node> = nodes.iter().enumerate().filter(|(i, n)| n.what != What::Project && n.holds_rows(*i, libs)).map(|(_, n)| n).collect();
    let open = !rows.iter().any(|n| n.is_open(folds));
    // The lists in a library and its parts go back to how they start.
    folds.retain(|k, _| !(k.starts_with("lib:") && k.contains('|')));
    folds.insert("project".into(), true);
    folds.extend(rows.iter().map(|n| (n.key.clone(), open)));
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum At {
    Node(usize),
    /// A library, and which of its lists this holds, with how many rows.
    Group(usize, Group, usize),
    /// A library, and a part in it.
    Part(usize, usize),
    /// The symbol or the footprint link of a part.
    Inside(usize, usize, DocKind),
    /// A library, and a footprint in it.
    Footprint(usize, usize),
    /// This many more rows are not listed.
    More(usize),
    Heading(&'static str),
    /// A placed part or net the search found.
    Found(usize),
    Nothing,
}

/// A row to draw. A folded one carries the marks of everything inside it.
pub(super) struct Line {
    pub at: At,
    pub depth: usize,
    pub fold: Fold,
    pub check: Check,
    pub git: Option<Git>,
    pub outside: bool,
}

impl Line {
    fn new(at: At, depth: usize) -> Line {
        Line { at, depth, fold: Fold::Leaf, check: Check::default(), git: None, outside: false }
    }
}

const GROUPS: [Group; 2] = [Group::Parts, Group::Footprints];

/// One list of a library, with `rows` of it: open unless it was folded, and all open in a search.
fn list(lines: &mut Vec<Line>, lib: &Lib, (l, group): (usize, Group), depth: usize, rows: &[usize], folds: &Folds, searching: bool) {
    if rows.is_empty() && searching {
        return;
    }
    let open = searching || folds.get(&lib.row_key(group, "")).copied().unwrap_or(true);
    let fold = if rows.is_empty() { Fold::Leaf } else { Fold::of(open) };
    lines.push(Line { fold, ..Line::new(At::Group(l, group, rows.len()), depth) });
    if fold != Fold::Open {
        return;
    }
    for &i in rows.iter().take(SHOWN) {
        if group == Group::Footprints {
            lines.push(Line::new(At::Footprint(l, i), depth + 1));
            continue;
        }
        // A search lists parts folded too: their footprint is on the row.
        let open = folds.get(&lib.row_key(group, &lib.parts[i].id)).copied().unwrap_or(false);
        lines.push(Line { fold: Fold::of(open), ..Line::new(At::Part(l, i), depth + 1) });
        if open {
            lines.extend([DocKind::Schematic, DocKind::Pcb].map(|kind| Line::new(At::Inside(l, i, kind), depth + 2)));
        }
    }
    if rows.len() > SHOWN {
        lines.push(Line::new(At::More(rows.len() - SHOWN), depth + 1));
    }
}

/// The rows that show. With `want` (lower case), those whose name holds it, with what they are
/// inside, then what the search `found` in the design.
pub(super) fn flatten(nodes: &[Node], libs: &[Lib], folds: &Folds, want: &str, found: &[Hit]) -> Vec<Line> {
    let searching = !want.is_empty();
    let named = |n: &Node| match n.what {
        What::Project | What::Sources | What::Libraries | What::Variants | What::Outputs | What::Files => false,
        // Its folder is not its name.
        What::Dir(_) | What::File(_) => holds(&n.label, want),
        _ => holds(&n.label, want) || holds(&n.file, want),
    };
    // The rows of a library's list that match; a library that matches itself shows them all.
    let rows = |n: &Node, group: Group| -> Vec<usize> {
        let What::Lib(l) = n.what else { return vec![] };
        let all = !searching || named(n);
        let fits = |i: &usize| all || match group {
            Group::Parts => holds(&libs[l].parts[*i].id, want) || holds(&libs[l].parts[*i].footprint, want),
            Group::Footprints => holds(&libs[l].footprints[*i].name, want),
        };
        (0..if group == Group::Parts { libs[l].parts.len() } else { libs[l].footprints.len() }).filter(fits).collect()
    };
    let mut keep = vec![!searching; nodes.len()];
    for (i, n) in nodes.iter().enumerate().filter(|(_, n)| searching && (named(n) || GROUPS.iter().any(|&g| !rows(n, g).is_empty()))) {
        keep[i] = true;
        let mut up = n.up;
        while let Some(u) = up.filter(|&u| !std::mem::replace(&mut keep[u], true)) {
            up = nodes[u].up;
        }
    }
    let mut lines = vec![];
    let mut i = 0;
    while i < nodes.len() {
        let n = &nodes[i];
        if !keep[i] {
            i += 1;
            continue;
        }
        let mut line = Line { check: n.check, git: n.git, outside: n.outside, ..Line::new(At::Node(i), n.depth) };
        let open = searching || n.is_open(folds);
        if n.holds_rows(i, libs) {
            line.fold = if open { Fold::Open } else { Fold::Shut };
        }
        if line.fold == Fold::Shut {
            for inside in &nodes[i + 1..n.end] {
                line.check.add(inside.check);
                line.git = line.git.max(inside.git);
                line.outside |= inside.outside;
            }
            i = n.end;
            lines.push(line);
            continue;
        }
        let fold = line.fold;
        lines.push(line);
        if let (What::Lib(l), Fold::Open) = (&n.what, fold) {
            for group in GROUPS {
                list(&mut lines, &libs[*l], (*l, group), n.depth + 1, &rows(n, group), folds, searching);
            }
        }
        i += 1;
    }
    for (net, title) in [(false, "Placed parts"), (true, "Nets")] {
        let hits: Vec<usize> = (0..found.len()).filter(|&i| searching && found[i].net == net).collect();
        if !hits.is_empty() {
            lines.push(Line::new(At::Heading(title), 0));
            lines.extend(hits.into_iter().map(|i| Line::new(At::Found(i), 1)));
        }
    }
    if lines.is_empty() {
        lines.push(Line::new(At::Nothing, 0));
    }
    lines
}
