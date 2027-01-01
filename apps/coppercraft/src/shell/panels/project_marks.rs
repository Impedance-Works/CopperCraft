//! The check and git marks of the Projects panel. Drawing the panel never runs a check: the marks
//! show what the last ERC and DRC found, and go away once what was checked has changed. Git is
//! read off the window's thread, when files are saved, on coming back to the window, and now and
//! then while the panel is on screen.

use crate::shell::Shell;
use crate::shell::jobs::Job;
use coppercraft_engine::Session;
use coppercraft_engine::commands::drc_report::evaluated;
use coppercraft_model::Project;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Git is read again when what is shown is older than this.
const OLD: Duration = Duration::from_secs(30);

pub(in crate::shell) use crate::shell::marks::{Check, Git};

/// The design as a check saw it. A project shares its documents, so keeping one costs little.
pub(in crate::shell) struct Seen {
    project: Project,
    library: u64,
    pub(super) edits: u64,
}

impl Seen {
    pub(in crate::shell) fn of(s: &Session) -> Seen {
        Seen { project: s.project.clone(), library: library_sign(s), edits: s.edits }
    }

    pub(super) fn board(&self, board: usize) -> Option<&coppercraft_model::pcb::Board> {
        self.project.boards.get(board).map(|b| &**b)
    }

    /// Whether ERC would see the same now: it reads every sheet, the project's options, and the
    /// footprints of the parts.
    fn same_sheets(&self, p: &Project, library: u64) -> bool {
        self.library == library && self.project.sheets == p.sheets && self.project.params == p.params && self.project.harness_types == p.harness_types && self.project.net_names == p.net_names
    }

    /// Whether DRC of `board` would see the same now: it reads that board, and on a panel the
    /// boards it is made of.
    fn same_board(&self, p: &Project, board: u64) -> bool {
        let find = |p: &Project| p.boards.iter().position(|b| b.id.0 == board);
        let (Some(was), Some(now)) = (find(&self.project), find(p)) else { return false };
        self.project.boards[was] == p.boards[now] && (p.boards[now].arrays.is_empty() || self.project.boards == p.boards)
    }
}

/// What ERC reads of the library: each part's footprint and pad numbers.
fn library_sign(s: &Session) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    for p in s.library.parts.iter().skip(s.library.base).chain(&s.editing) {
        (&p.id, &p.footprint.name).hash(&mut h);
        for item in &p.footprint.items {
            if let coppercraft_model::pcb::Kind::Pad(pad) = &item.kind {
                pad.name.hash(&mut h);
            }
        }
    }
    h.finish()
}

/// (errors, warnings)
type Found = (usize, usize);

struct Erc {
    seen: Seen,
    /// By sheet id; a sheet with none is not here.
    sheets: HashMap<u64, Found>,
    /// Problems with no place on a sheet.
    rest: Found,
}

/// The marks for the design as it is now.
#[derive(Default)]
pub(in crate::shell) struct Checks {
    /// By sheet and board id. A document that is not here is not checked.
    docs: HashMap<u64, Check>,
    /// Problems that belong to no one document.
    pub rest: Check,
}

impl Checks {
    pub fn doc(&self, id: u64) -> Check {
        self.docs.get(&id).copied().unwrap_or(Check::UNCHECKED)
    }
}

/// The results of the last checks and of the last look at git.
#[derive(Default)]
pub struct Marks {
    erc: Option<Erc>,
    /// By board id.
    drc: HashMap<u64, (Seen, Found)>,
    git: Watch,
    /// The Altium files behind the design that were changed outside, by name.
    outside: Vec<String>,
    /// Goes up whenever a mark may have changed.
    pub(super) revision: u64,
}

/// What a look at git finds: the marks of the files, and what is in the project's folder.
type GitRead = (HashMap<PathBuf, Git>, Vec<Entry>);

#[derive(Default)]
struct Watch {
    /// The files asked about, and the saves counted when they were.
    files: Vec<PathBuf>,
    saves: u64,
    job: Option<Job<GitRead>>,
    marks: HashMap<PathBuf, Git>,
    /// The project's folder, read with git.
    folder: Rc<Vec<Entry>>,
    read: Option<Instant>,
    focused: bool,
    stale: bool,
}

impl Marks {
    /// Keep a `sch.erc` result for the design it checked.
    fn erc_done(&mut self, seen: Seen, v: &Value) {
        let mut erc = Erc { sheets: HashMap::new(), rest: (0, 0), seen };
        for x in v["violations"].as_array().into_iter().flatten() {
            let sheet = x["items"].as_array().into_iter().flatten().find_map(|i| i["sheet"].as_u64()).and_then(|i| erc.seen.project.sheets.get(i as usize));
            let found = match sheet {
                Some(sheet) => erc.sheets.entry(sheet.id.0).or_default(),
                None => &mut erc.rest,
            };
            if x["severity"] == "warning" { found.1 += 1 } else { found.0 += 1 }
        }
        self.erc = Some(erc);
        self.revision += 1;
    }

    /// Keep a `pcb.drc` result. A run with every rule turned off checked nothing.
    fn drc_done(&mut self, seen: Seen, board: usize, v: &Value) {
        let Some(id) = seen.project.boards.get(board).map(|b| b.id.0) else { return };
        let count = |key: &str| v[key].as_u64().unwrap_or(0) as usize;
        let (all, errors) = (count("count"), count("errors"));
        if all == 0 && evaluated(v).is_some_and(|rules| rules.is_empty()) {
            self.drc.remove(&id);
        } else {
            self.drc.insert(id, (seen, (errors, all.saturating_sub(errors))));
        }
        self.revision += 1;
    }

    /// One violation of board `id` was waived: the rest of what its check found still holds.
    pub(super) fn waived(&mut self, seen: Seen, id: u64, warning: bool) {
        if let Some((was, (errors, warnings))) = self.drc.get_mut(&id) {
            let n = if warning { warnings } else { errors };
            (*was, *n) = (seen, n.saturating_sub(1));
            self.revision += 1;
        }
    }

    /// The marks that still hold for the design as it is.
    pub(super) fn checks(&self, s: &Session) -> Checks {
        let mut now = Checks::default();
        let p = &s.project;
        if let Some(erc) = self.erc.as_ref().filter(|e| e.seen.same_sheets(p, library_sign(s))) {
            now.rest = Check { clean: 0, ..Check::of(erc.rest.0, erc.rest.1) };
            for sheet in &p.sheets {
                let (errors, warnings) = erc.sheets.get(&sheet.id.0).copied().unwrap_or_default();
                now.docs.insert(sheet.id.0, Check::of(errors, warnings));
            }
        }
        for (id, (seen, found)) in &self.drc {
            if seen.same_board(p, *id) {
                now.docs.insert(*id, Check::of(found.0, found.1));
            }
        }
        now
    }

    /// Forget another project's results.
    pub(in crate::shell) fn forget(&mut self) {
        *self = Marks { revision: self.revision + 1, ..Default::default() };
    }

    /// Read git again: a revision was made, or files were put back.
    pub(in crate::shell) fn git_changed(&mut self) {
        self.git.stale = true;
    }

    pub(in crate::shell) fn outside(&self) -> &[String] {
        &self.outside
    }

    pub(in crate::shell) fn set_outside(&mut self, files: Vec<String>) {
        if self.outside != files {
            self.outside = files;
            self.revision += 1;
        }
    }

    #[cfg(test)]
    pub(super) fn reading_git(&self) -> bool {
        self.git.job.is_some() || self.git.stale
    }

    pub(super) fn git(&self) -> &HashMap<PathBuf, Git> {
        &self.git.marks
    }

    /// What is in the project's folder, as git last read it.
    pub(super) fn folder(&self) -> Rc<Vec<Entry>> {
        self.git.folder.clone()
    }

    /// The files to ask git about, if they are not the ones asked about last.
    pub(super) fn watch(&mut self, files: Vec<PathBuf>) {
        if self.git.files != files {
            (self.git.files, self.git.stale) = (files, true);
        }
    }

    /// Each frame the panel is drawn: take git's answer, and ask again when it may have changed.
    pub(super) fn poll_git(&mut self, ctx: &egui::Context, saves: u64) {
        let g = &mut self.git;
        if let Some(done) = g.job.as_mut().and_then(Job::poll_done) {
            (g.job, g.read) = (None, Some(Instant::now()));
            let (marks, folder) = done.unwrap_or_default();
            if g.marks != marks || *g.folder != folder {
                (g.marks, g.folder) = (marks, Rc::new(folder));
                self.revision += 1;
            }
        }
        let focused = ctx.input(|i| i.focused);
        g.stale |= saves != g.saves || (focused && !g.focused) || g.read.is_some_and(|at| at.elapsed() > OLD);
        (g.saves, g.focused) = (saves, focused);
        if g.stale && g.job.is_none() {
            let files = g.files.clone();
            (g.stale, g.read) = (false, None);
            g.job = Some(Job::start("Reading git", ctx, move |_| (read_git(&files), files.first().and_then(|f| f.parent()).map(read_folder).unwrap_or_default())));
        }
    }
}

/// A file or folder in the project's folder.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub path: PathBuf,
    /// 0 is in the project's folder itself.
    pub depth: usize,
    pub dir: bool,
}

/// Folders, then files, sorted by name, a few levels deep. Hidden entries and build output are
/// left out, and a huge folder is cut short.
fn read_folder(dir: &Path) -> Vec<Entry> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<Entry>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut items: Vec<(bool, String, PathBuf)> = rd.flatten().map(|e| (!e.path().is_dir(), e.file_name().to_string_lossy().into_owned(), e.path())).filter(|(_, n, _)| !n.starts_with('.') && n != "target").collect();
        items.sort_by_cached_key(|(file, name, _)| (*file, name.to_lowercase()));
        for (file, _, path) in items {
            if out.len() >= 2000 {
                return;
            }
            out.push(Entry { path: path.clone(), depth, dir: !file });
            // A linked folder can lead back to one it is in.
            if !file && depth < 4 && !path.is_symlink() {
                walk(&path, depth + 1, out);
            }
        }
    }
    let mut out = vec![];
    walk(dir, 0, &mut out);
    out
}

/// What git says of each of `files` that is new or changed. Files outside any repository have no
/// mark. The first is the project's own file, whose folder most of the others are in.
fn read_git(files: &[PathBuf]) -> HashMap<PathBuf, Git> {
    let Some(home) = files.first().and_then(|f| f.parent()) else { return HashMap::new() };
    let mut folders: BTreeMap<&Path, Vec<&PathBuf>> = BTreeMap::new();
    for f in files {
        let folder = if f.starts_with(home) { home } else { f.parent().unwrap_or(home) };
        folders.entry(folder).or_default().push(f);
    }
    let mut out = HashMap::new();
    for (folder, files) in folders {
        let Ok(repo) = coppercraft_vcs::open(folder) else { continue };
        let Ok(changes) = repo.status() else { continue };
        for f in files {
            if let Some(c) = repo.relative(f).ok().and_then(|at| changes.iter().find(|c| c.path == at)) {
                out.insert(f.clone(), if c.status == coppercraft_vcs::FileStatus::Added { Git::New } else { Git::Changed });
            }
        }
    }
    out
}

impl Shell {
    /// Keep what ERC (`board` None) or DRC of a board found, for the marks in the Projects panel
    /// and for PCB Rules and Violations.
    /// `seen` is the design as the check began.
    pub(in crate::shell) fn keep_check(&mut self, board: Option<usize>, seen: Seen, v: &Value) {
        match board {
            None => self.pn.marks.erc_done(seen, v),
            Some(board) => {
                self.found_keep(board, &seen, v);
                self.pn.marks.drc_done(seen, board, v);
            }
        }
    }
}
