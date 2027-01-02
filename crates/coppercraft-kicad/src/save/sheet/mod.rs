//! Edits of the schematic, written into its KiCad sheets. A sheet file that is used more than once is
//! one sheet here, and is written once, with what its parts are called in each use.

pub(super) mod compare;
mod library;
mod names;
pub(crate) mod nodes;
mod object;
mod pair;
mod part;
mod symbol;
#[cfg(test)]
mod tests;
mod write;

use super::board::{Key, key};
use super::item::Log;
use crate::project::Imported;
use crate::sexpr::node;
use crate::util::{GENERATOR, GENERATOR_VERSION, mm, sanitize, uuid};
use coppercraft_connect::child_sheet;
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{Item, Kind, Sheet, SheetSymbol};
use coppercraft_model::{Id, Project};
use library::Library;
use names::{Named, Use};
use pair::{pair, sheet_twins, unchanged};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A point in KiCad's millimetres, in nanometres.
fn nanometres(p: (f64, f64)) -> (i64, i64) {
    ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64)
}

fn same_look(a: &Item, b: &Item) -> bool {
    a.style == b.style && a.kind == b.kind
}

/// The KiCad id of a thing that was read.
fn stream(i: &Item) -> Option<&str> {
    i.origin.as_ref().map(|o| o.stream.as_str()).filter(|s| !s.is_empty())
}

/// What a save did to the sheets.
pub(super) struct Done {
    /// The sheet files that are new or not what they were.
    pub texts: Vec<(PathBuf, String)>,
    /// Other new files, by full path.
    pub more: Vec<(PathBuf, String)>,
    /// KiCad's path to each part, by designator, for the board: without the root sheet.
    pub paths: HashMap<String, String>,
    /// The file of each sheet of the design; none for one that no sheet symbol opens.
    pub files: Vec<Option<PathBuf>>,
    /// Which sheet of the reference each sheet of the design is.
    pub twins: Vec<Option<usize>>,
    /// The things of the reference that things of the design are, by id.
    pub pairs: HashMap<Id, Id>,
    /// The KiCad object of each thing of the design that has one.
    keys: HashMap<Id, Key>,
    /// Ids of KiCad objects that were put in besides those of the design.
    pub helpers: HashSet<String>,
    /// Every use of the sheets of the design.
    uses: Vec<Use>,
    pub log: Log,
}

/// The names in a folder in lower case: many disks have one file for `Power` and `power`.
fn names_in(folder: &Path) -> HashSet<String> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().to_lowercase()).collect()
}

/// What the file of a new sheet is called, without its ending.
fn stem(s: &Sheet) -> String {
    let called = if s.name.is_empty() { &s.file } else { &s.name };
    sanitize(called.rsplit(['/', '\\']).next().unwrap_or("").trim_end_matches(".kicad_sch"))
}

/// The file for each sheet of `now`: the one it has, or a new one for a sheet that a sheet symbol opens.
fn places(was: &Imported, now: &Project, twins: &[Option<usize>], root: &Path) -> Vec<Option<PathBuf>> {
    let opened: HashSet<usize> = now.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let Kind::SheetSymbol(s) = &i.kind { child_sheet(now, s) } else { None }).collect();
    let mut taken = names_in(root);
    now.sheets.iter().zip(twins).enumerate().map(|(k, (s, twin))| {
        if let Some(i) = twin {
            return Some(was.sheets[*i].path.clone());
        }
        let stem = stem(s);
        let name = |n: u32| if n == 1 { format!("{stem}.kicad_sch") } else { format!("{stem}_{n}.kicad_sch") };
        opened.contains(&k).then(|| root.join((1..).map(name).find(|n| taken.insert(n.to_lowercase())).unwrap_or_default()))
    }).collect()
}

/// An empty KiCad sheet of the size of `s`.
fn blank(s: &Sheet) -> String {
    let size = if s.size.x > 0 && s.size.y > 0 { s.size } else { Point { x: 297_000_000, y: 210_000_000 } };
    let a4 = size == Point { x: 297_000_000, y: 210_000_000 };
    let paper = if a4 { node("paper").str("A4") } else { node("paper").str("User").num(mm(size.x)).num(mm(size.y)) };
    node("kicad_sch").child(node("version").int(20_260_306)).child(node("generator").str(GENERATOR)).child(node("generator_version").str(GENERATOR_VERSION))
        .child(node("uuid").str(&uuid(&format!("coppercraft/sheet/{}", s.id.0)))).child(paper).child(node("lib_symbols"))
        .child(node("embedded_fonts").atom("no")).to_text()
}

/// The KiCad ids that `text` holds.
fn ids_in(text: &str) -> impl Iterator<Item = String> + '_ {
    text.match_indices("(uuid \"").filter_map(|(i, m)| text[i + m.len()..].split('"').next().map(String::from))
}

/// The path from the folder of the sheet `from` to the sheet `to`, with `/`.
fn relative(from: &Path, to: &Path) -> String {
    let base: Vec<_> = from.parent().map(|p| p.components().collect()).unwrap_or_default();
    let to: Vec<_> = to.components().collect();
    let same = base.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..".to_string(), base.len() - same);
    up.chain(to[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned())).collect::<Vec<_>>().join("/")
}

/// The sheets as they were read and as they are now, and what is made of them.
struct Sheets<'a> {
    was: &'a Imported,
    now: &'a Project,
    /// The KiCad project's name.
    name: &'a str,
    twins: Vec<Option<usize>>,
    files: Vec<Option<PathBuf>>,
    pairs: HashMap<Id, &'a Item>,
    /// The KiCad object of each thing of the design that has one.
    keys: HashMap<Id, Key>,
    uses: [Vec<Use>; 2],
    /// The designators that are not fitted, then and now.
    off: [HashSet<String>; 2],
    /// The project's named variants, by designator.
    variants: Vec<(String, coppercraft_model::Variant)>,
    was_variants: Vec<(String, coppercraft_model::Variant)>,
    library: Library<'a>,
    /// The highest number of a power symbol, and of a page.
    power: u32,
    page: u32,
    helpers: HashSet<String>,
    log: Log,
}

impl<'a> Sheets<'a> {
    fn new(was: &'a Imported, now: &'a Project, (name, root): (&'a str, &Path), board: Option<&str>, ours: bool) -> Sheets<'a> {
        let twins = sheet_twins(&was.project, now, ours);
        let files = places(was, now, &twins, root);
        let mut pairs = HashMap::new();
        for (s, twin) in now.sheets.iter().zip(&twins) {
            if let Some(i) = twin { pair(&was.project.sheets[*i], s, &mut pairs) }
        }
        let mut log = Log::default();
        was.sheets.iter().for_each(|s| log.uuids.extend(ids_in(&s.text)));
        let mut keys: HashMap<Id, Key> = pairs.iter().filter_map(|(id, w)| Some((*id, key(&w.origin)?))).collect();
        // What is new on two sheets of one file is one thing there.
        let mut made: HashMap<(&PathBuf, String), Id> = HashMap::new();
        for (s, file) in now.sheets.iter().zip(&files) {
            for i in s.items.iter().filter(|i| !pairs.contains_key(&i.id)) {
                let Some(file) = file else { continue };
                let twin = made.entry((file, serde_json::to_string(&(&i.kind, &i.style)).unwrap_or_default())).or_insert(i.id);
                // On one sheet they are two.
                let known = keys.get(twin).filter(|_| *twin != i.id && !s.items.iter().any(|x| x.id == *twin)).cloned();
                let id = known.unwrap_or_else(|| (log.new_uuid(i.id, 0), 0));
                log.placed.insert((None, i.id), vec![id.0.clone()]);
                keys.insert(i.id, id);
            }
        }
        let roots: Vec<String> = was.sheets.iter().map(|s| names::root_id(&s.text)).collect();
        let old = names::uses(&was.project, &|i| key(&i.origin), &|k| roots.get(k).cloned());
        let tops: HashSet<usize> = old.iter().filter(|u| u.path.matches('/').count() == 1).map(|u| u.sheet).collect();
        let new = names::uses(now, &|i| keys.get(&i.id).cloned(), &|k| twins[k].filter(|i| tops.contains(i)).map(|i| roots[i].clone()));
        let off = [names::off(&was.project), names::off(now)];
        let (was_variants, variants) = (crate::vars::named(&was.project, None), crate::vars::named(now, None));
        let library = Library::new(was, now, root, name, board);
        let texts = || was.sheets.iter().map(|s| &*s.text);
        Sheets { was, now, name, twins, files, pairs, keys, uses: [old, new], off, variants, was_variants, library, power: names::highest(texts(), "\"#PWR"), page: names::highest(texts(), "(page \""), helpers: HashSet::new(), log }
    }

    /// The sheets of the design that are in `file`.
    fn of(&self, file: &Path) -> Vec<usize> {
        (0..self.files.len()).filter(|&k| self.files[k].as_deref() == Some(file)).collect()
    }

    /// Every use of `file`, then or now.
    fn paths(&self, now: bool, file: &Path) -> Vec<&Use> {
        self.uses[usize::from(now)].iter().filter(|u| if now { self.files[u.sheet].as_deref() == Some(file) } else { self.was.sheets[u.sheet].path == file }).collect()
    }

    /// What each use of `file` calls the part that is this KiCad object.
    fn named(&self, now: bool, file: &Path, id: &Key) -> Vec<Named> {
        self.paths(now, file).into_iter().filter_map(|u| u.parts.get(id).map(|(d, unit)| (u.path.clone(), d.clone(), *unit))).collect()
    }

    /// Whether all of these are left out, as KiCad says it for a symbol. None when only some are.
    fn left_out(&self, now: bool, named: &[Named]) -> Option<bool> {
        let off = named.iter().filter(|n| self.off[usize::from(now)].contains(&n.1)).count();
        if off == 0 { Some(false) } else { (off == named.len()).then_some(true) }
    }

    /// The file that the sheet symbol `s` of the design (`now`) or the reference opens.
    fn opens(&self, now: bool, s: &SheetSymbol) -> Option<PathBuf> {
        if now { self.files[child_sheet(self.now, s)?].clone() } else { child_sheet(&self.was.project, s).map(|i| self.was.sheets[i].path.clone()) }
    }
}

/// Write what was done to the sheets of `was`. `board` is the board's text, where footprints have
/// the names of their libraries. `ours` says that the files are as a save from here left them.
pub(super) fn save(was: &Imported, now: &Project, at: (&str, &Path), board: Option<&str>, ours: bool) -> Result<Done, String> {
    let mut s = Sheets::new(was, now, at, board, ours);
    if !ours {
        unchanged(was, now, &s.twins, &s.pairs)?;
    }
    let mut files: Vec<PathBuf> = vec![];
    for f in s.files.iter().flatten() {
        if !files.contains(f) { files.push(f.clone()) }
    }
    let mut texts = vec![];
    for file in files {
        let on = s.of(&file);
        let old = on.iter().find_map(|&k| s.twins[k]).map(|i| was.sheets[i].text.clone());
        let new = write::file(&mut s, &file, &on, old.as_deref())?;
        match old.as_deref() {
            Some(old) if old == new => {}
            Some(old) if ours && write::same_lines(old, &new) => s.helpers.extend(write::named_nodes(crate::sexpr::Doc::parse(old)?.root()).0.into_iter().map(|n| n.1)),
            _ => texts.push((file, new)),
        }
    }
    let paths = s.uses[1].iter().flat_map(|u| {
        let below = u.path[1..].find('/').map_or("", |i| &u.path[1 + i..]).to_string();
        u.parts.iter().map(move |((id, _), (d, _))| (d.clone(), format!("{below}/{id}")))
    });
    let paths = paths.collect::<std::collections::BTreeSet<_>>().into_iter().rev().collect();
    let pairs = s.pairs.iter().map(|(id, w)| (*id, w.id)).collect();
    s.log.warnings.append(&mut s.library.warnings);
    let [_, uses] = s.uses;
    Ok(Done { texts, uses, more: s.library.files(), paths, files: s.files, twins: s.twins, pairs, keys: s.keys, helpers: s.helpers, log: s.log })
}
