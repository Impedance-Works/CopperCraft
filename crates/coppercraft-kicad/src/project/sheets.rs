//! The sheet files of a KiCad schematic, each read once, and every place they are used in.

use super::symbol::unit_at;
use super::{Age, Format, tree};
use crate::import::child_text;
use crate::sexpr::Node;
use crate::util::read_text;
use coppercraft_connect::channels::MAX_SHEETS;
use coppercraft_model::altium_link::free_name;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub(crate) const SCHEMATIC: Format = Format { head: "kicad_sch", what: "schematic", oldest: 20_231_120, nine: 20_240_101, ten: 20_250_115, newest: 20_260_306 };

/// How many sheets may stand inside each other.
const DEEPEST: usize = 100;

pub(super) struct File {
    pub path: PathBuf,
    /// Its path from the project's folder, with `/` between folders. One outside it has only a name.
    pub name: String,
    pub text: Arc<str>,
    pub root: Node,
}

/// One place of a sheet in the design.
pub(super) struct Use {
    pub file: usize,
    /// The uuids of the root sheet and of the sheet symbols down to here, as KiCad writes them:
    /// `/ROOT/SHEET`.
    pub path: String,
    /// The sheet symbols that lead here: the file each is in, and its uuid.
    pub above: Vec<(usize, String)>,
    /// Their names, the last one this sheet's.
    pub names: Vec<String>,
    /// A sheet symbol above is marked Do not populate, or left out of the bill of materials or
    /// of the board.
    pub not_fitted: bool,
    pub no_bom: bool,
    pub no_board: bool,
    /// For each sheet symbol above: whether it is marked Do not populate, whether it is left
    /// out of the bill of materials, the position files or the board, and the variants in the
    /// instance it has for this use of the sheet below it.
    pub levels: Vec<(bool, [bool; 3], Vec<Node>)>,
}

#[derive(Default)]
pub(super) struct Tree {
    pub files: Vec<File>,
    pub uses: Vec<Use>,
    /// The file that a sheet symbol opens, by the file it is in and its uuid.
    pub below: HashMap<(usize, String), usize>,
    /// The text of files that are not read from the disk, by path.
    given: HashMap<PathBuf, String>,
}

/// `path` without `.` and `..`, as far as it can be told without the disk.
pub(crate) fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => drop(out.pop()),
            _ => out.push(c),
        }
    }
    out
}

/// The value of a sheet symbol's field, which older files call by another name.
pub(super) fn sheet_field<'a>(sheet: &'a Node, name: &str, old: &str) -> &'a str {
    sheet.find_all("property").find(|p| p.arg(0) == Some(name) || p.arg(0) == Some(old)).and_then(|p| p.arg(1)).unwrap_or("")
}

pub(super) fn sheet_name(sheet: &Node) -> &str {
    sheet_field(sheet, "Sheetname", "Sheet name")
}

fn uuid(n: &Node) -> String {
    child_text(n, "uuid").unwrap_or("").to_string()
}

/// The variants of the sheet symbol `sheet` as it is used from the sheet at `parent`: the first
/// path that names `parent`, as KiCad reads them.
fn variants_at(sheet: &Node, parent: &str) -> Vec<Node> {
    let projects: Vec<&Node> = sheet.find("instances").map(|i| i.find_all("project").collect()).unwrap_or_default();
    projects.iter().flat_map(|p| p.find_all("path")).find(|p| p.arg(0) == Some(parent)).map(|p| p.find_all("variant").cloned().collect()).unwrap_or_default()
}

impl Tree {
    /// The sheets below each of `roots`, the top sheets of the project in `dir`. A file in `given`
    /// has the text there and is not read from the disk.
    pub fn open(dir: &Path, roots: &[PathBuf], given: HashMap<PathBuf, String>, warnings: &mut Vec<String>, info: &mut Vec<String>) -> Result<Tree, String> {
        let mut tree = Tree { given, ..Default::default() };
        let mut ages: BTreeMap<Age, usize> = BTreeMap::new();
        for r in roots {
            let at = tree.add(dir, plain(r), &mut vec![], &mut ages, warnings)?;
            let path = format!("/{}", uuid(&tree.files[at].root));
            tree.place(Use { file: at, path, above: vec![], names: vec![], not_fitted: false, no_bom: false, no_board: false, levels: vec![] })?;
        }
        for (age, n) in ages {
            let sheets = format!("{n} schematic sheet{}", if n == 1 { "" } else { "s" });
            match age {
                Age::Of(10) => {}
                Age::Of(v) => info.push(format!("{sheets} in the format of KiCad {v}")),
                Age::Newer(v) => warnings.push(format!("{sheets} saved by a newer KiCad (format {v}) than this version knows ({}): check the nets against KiCad's own", SCHEMATIC.newest)),
            }
        }
        Ok(tree)
    }

    fn add(&mut self, dir: &Path, path: PathBuf, above: &mut Vec<usize>, ages: &mut BTreeMap<Age, usize>, warnings: &mut Vec<String>) -> Result<usize, String> {
        if let Some(i) = self.files.iter().position(|f| f.path == path) {
            return if above.contains(&i) { Err(format!("the sheet {} opens itself, so the design would never end; delete that sheet symbol in KiCad", self.files[i].name)) } else { Ok(i) };
        }
        if above.len() >= DEEPEST {
            return Err(format!("{}: more than {DEEPEST} sheets stand inside each other; move some up in KiCad", path.file_name().unwrap_or_default().to_string_lossy()));
        }
        let name = match plain(&path).strip_prefix(plain(dir)) {
            Ok(inside) => inside.to_string_lossy().replace('\\', "/"),
            // The path to one outside the project's folder is not to be shared.
            Err(_) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let here = dir.join(&*name).exists().then(|| name.to_lowercase());
                free_name(&name, &mut self.files.iter().map(|f| f.name.to_lowercase()).chain(here).collect())
            }
        };
        let text: Arc<str> = match self.given.get(&path) {
            Some(text) => text.as_str().into(),
            None => read_text(&path)?.into(),
        };
        let (root, age) = tree(&text, &name, &SCHEMATIC)?;
        *ages.entry(age).or_default() += 1;
        let i = self.files.len();
        let symbols: Vec<(String, String, String)> = root.find_all("sheet").map(|s| (uuid(s), sheet_name(s).to_string(), sheet_field(s, "Sheetfile", "Sheet file").to_string())).collect();
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        self.files.push(File { path, name, text, root });
        above.push(i);
        for (id, title, file) in symbols {
            let file = file.replace('\\', "/");
            let at = plain(&match file.strip_prefix("${KIPRJMOD}/") {
                Some(rest) => dir.join(rest),
                None => folder.join(&file),
            });
            if file.is_empty() || !(self.given.contains_key(&at) || at.is_file()) {
                let a_folder = !file.is_empty() && at.is_dir();
                let (why, fix) = if a_folder {
                    ("is a folder, not a file", "move the folder aside and save the sheet there")
                } else {
                    ("is not there", "put the sheet file there, or delete that sheet symbol in KiCad")
                };
                warnings.push(format!("{}: the sheet {title} opens {}, which {why}, so what is on it is missing; {fix}", self.files[i].name, if file.is_empty() { "no file" } else { &file }));
                continue;
            }
            let child = self.add(dir, at, above, ages, warnings)?;
            self.below.insert((i, id), child);
        }
        above.pop();
        Ok(i)
    }

    fn place(&mut self, here: Use) -> Result<(), String> {
        if self.uses.len() >= MAX_SHEETS {
            return Err(format!("{}: the repeated sheets come to more than {MAX_SHEETS} sheets; use fewer in KiCad", self.files[here.file].name));
        }
        let mut below = vec![];
        for s in self.files[here.file].root.find_all("sheet") {
            let id = uuid(s);
            let Some(&file) = self.below.get(&(here.file, id.clone())) else { continue };
            let mut above = here.above.clone();
            above.push((here.file, id.clone()));
            let mut names = here.names.clone();
            names.push(sheet_name(s).to_string());
            let said = |what: &str, v: &str| child_text(s, what) == Some(v);
            let mut levels = here.levels.clone();
            let base_dnp = said("dnp", "yes");
            let path = format!("{}/{id}", here.path);
            let out = ["in_bom", "in_pos_files", "on_board"].map(|word| said(word, "no"));
            levels.push((base_dnp, out, variants_at(s, &here.path)));
            below.push(Use { file, path, above, names, not_fitted: here.not_fitted || base_dnp, no_bom: here.no_bom || said("in_bom", "no"), no_board: here.no_board || said("on_board", "no"), levels });
        }
        self.uses.push(here);
        below.into_iter().try_for_each(|u| self.place(u))
    }

    /// Give the uses whose parts have other units sheets of their own, named after the first with
    /// " (2)" and so on, and point the sheet symbols of those uses at them.
    pub fn split_units(&mut self, project: &str) {
        let at: HashMap<String, usize> = self.uses.iter().enumerate().map(|(i, u)| (u.path.clone(), i)).collect();
        let parent: Vec<Option<usize>> = self.uses.iter().map(|u| u.above.last().and_then(|_| u.path.rsplit_once('/').and_then(|(p, _)| at.get(p).copied()))).collect();
        type Below = Vec<(String, usize)>;
        let mut children: Vec<Below> = vec![vec![]; self.uses.len()];
        for (i, p) in parent.iter().enumerate() {
            if let Some(p) = *p {
                let id = self.uses[i].path.rsplit('/').next().unwrap_or("").to_string();
                children[p].push((id, i));
            }
        }
        let mut seen: HashMap<(usize, Vec<u32>, Below), usize> = HashMap::new();
        let mut class = vec![0usize; self.uses.len()];
        for i in (0..self.uses.len()).rev() {
            let u = &self.uses[i];
            let units: Vec<u32> = self.files[u.file].root.find_all("symbol").map(|n| unit_at(n, &u.path, project)).collect();
            let mut below: Below = children[i].iter().map(|(id, c)| (id.clone(), class[*c])).collect();
            below.sort();
            let next = seen.len();
            class[i] = *seen.entry((u.file, units, below)).or_insert(next);
        }
        let (mut files, mut numbers) = (HashMap::new(), HashMap::new());
        let mut taken: BTreeSet<String> = self.files.iter().map(|f| f.name.to_lowercase()).collect();
        for i in 0..self.uses.len() {
            let orig = self.uses[i].file;
            let file = match files.get(&class[i]).copied() {
                Some(f) => f,
                None => {
                    let f = if files.values().any(|&f| f == orig) {
                        let src = &self.files[orig];
                        let (stem, end) = src.name.rfind('.').map_or((src.name.as_str(), ""), |d| src.name.split_at(d));
                        let k = numbers.entry(orig).or_insert(2);
                        let name = loop {
                            let candidate = format!("{stem} ({}){end}", *k);
                            *k += 1;
                            if taken.insert(candidate.to_lowercase()) { break candidate; }
                        };
                        let file = File { path: src.path.clone(), name, text: src.text.clone(), root: src.root.clone() };
                        self.files.push(file);
                        self.files.len() - 1
                    } else {
                        orig
                    };
                    files.insert(class[i], f);
                    f
                }
            };
            self.uses[i].file = file;
            if let Some(p) = parent[i] {
                let id = self.uses[i].path.rsplit('/').next().unwrap_or("").to_string();
                let mut above = self.uses[p].above.clone();
                above.push((self.uses[p].file, id.clone()));
                self.uses[i].above = above;
                self.below.insert((self.uses[p].file, id), file);
            }
        }
    }

    /// The sheet symbol with this file and uuid.
    pub fn symbol(&self, (file, id): &(usize, String)) -> Option<&Node> {
        self.files[*file].root.find_all("sheet").find(|s| child_text(s, "uuid") == Some(id))
    }

    /// The name of file `i` for its sheet here: without folders where no other sheet has it.
    pub fn sheet_file(&self, i: usize) -> String {
        let last = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
        let mine = last(&self.files[i].name);
        let same = self.files.iter().filter(|f| last(&f.name).eq_ignore_ascii_case(&mine)).count();
        if same > 1 { self.files[i].name.clone() } else { mine }
    }
}
