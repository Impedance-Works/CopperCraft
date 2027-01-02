//! The session the GUI, the CLI and agents (MCP) all drive. Everything that changes a design is a
//! command: an id, JSON params checked against the command's own types, and a JSON result. A
//! command that changes the project is one undo step. The session keeps the most recent steps.
//! Headless and windowed sessions are the same object, so a script works in both.

use coppercraft_model::Project;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub mod footprints;
mod messages;
pub use messages::check_summary;
mod turn;
use footprints::{Alone, chosen_id, is_folder};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unknown command `{0}`")]
    Unknown(String),
    #[error("{command}: bad params: {msg}")]
    Params { command: String, msg: String },
    #[error("{0}")]
    Refused(String),
    #[error("{0} is coming soon")]
    Soon(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// What a command is, for menus, help, scripts and MCP tool lists.
pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    /// An example of its params, shown to agents as the shape to send.
    pub example: fn() -> Value,
    /// Whether it changes the project (and so makes an undo step).
    pub edits: bool,
    /// What running it can touch, as said in its definition (see [`Command::effect`]).
    pub stated: Option<Effect>,
    pub run: fn(&mut Session, Value) -> Result<Value>,
}

/// What running a command can touch. Clients that approve harmless tools by themselves go by
/// it, so a command says `Reads` only when it changes nothing at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Only looks: nothing in the session, on disk or anywhere else changes.
    Reads,
    /// Changes what is selected or another setting of the session, never the design or a file.
    Selects,
    /// Changes the design or the open parts in memory; undo takes it back.
    Edits,
    /// Swaps the open project for another, so unsaved work in the old one is lost.
    Replaces,
    /// Writes, overwrites or deletes files, or talks to a server (whether or not it also edits).
    Files,
}

impl Command {
    /// What running it can touch: what its definition says, `Edits` for a command that edits,
    /// and `Files`, the most careful answer, for one that says nothing.
    pub fn effect(&self) -> Effect {
        self.stated.unwrap_or(if self.edits { Effect::Edits } else { Effect::Files })
    }

    /// Whether the command throws away the design that is open, so that unsaved work goes with it.
    /// A front end with a window asks first, and an agent answers it with `discard_unsaved`.
    pub fn drops_unsaved(&self) -> bool {
        self.effect() == Effect::Replaces || self.id == "vcs.discard"
    }

    /// `params` without `discard_unsaved`, where the command [`drops_unsaved`](Self::drops_unsaved):
    /// it is for the front end, and with no window there is nothing for it to do.
    fn own_params(&self, mut params: Value) -> Value {
        if self.drops_unsaved() && let Some(p) = params.as_object_mut() {
            p.remove("discard_unsaved");
        }
        params
    }
}

/// Define a command as a static: `cmd!(NAME, "id", "Title", "help", edits: bool, example: json, run: |s, v| ...)`.
/// A command that does not edit the design says what it does instead, after `edits: false`:
/// `effect: Reads` (or `Selects`, `Edits`, `Replaces`, `Files`, see [`Effect`]). One that says
/// nothing is taken to write files.
#[macro_export]
macro_rules! cmd {
    ($name:ident, $id:literal, $title:literal, $help:literal, edits: $edits:literal, example: $ex:expr, run: $run:expr) => {
        static $name: $crate::Command = $crate::Command { id: $id, title: $title, help: $help, example: || $ex, edits: $edits, stated: None, run: $run };
    };
    ($name:ident, $id:literal, $title:literal, $help:literal, edits: $edits:literal, effect: $effect:ident, example: $ex:expr, run: $run:expr) => {
        static $name: $crate::Command = $crate::Command { id: $id, title: $title, help: $help, example: || $ex, edits: $edits, stated: Some($crate::Effect::$effect), run: $run };
    };
}

/// What the session asks of the commands, which this crate cannot name: the crate that holds
/// them (coppercraft-engine) gives these when it makes a session.
#[derive(Clone, Copy)]
pub struct Hooks {
    /// After an edit: give a via or pad that copper has come to join its pad back.
    pub restore_joined_pads: fn(&Project, &mut Project),
    /// After an edit: keep the variants in step, and note it in the result.
    pub after_edit: fn(&Project, &mut Project, &mut Value),
    /// After an edit (by its command id) that is not part of another: join the straight tracks it
    /// left in pieces.
    pub join_tracks: fn(&Project, &mut Session, &str, &mut Value),
    /// The revision and date that title blocks show, for the project at this path (unsaved or not).
    pub stamp: fn(Option<&std::path::Path>, bool) -> coppercraft_model::frame::Stamp,
    /// Move a file to the system's Trash, or leave it and say why not.
    pub trash: fn(&std::path::Path) -> std::result::Result<(), String>,
}

/// A selected object: a schematic item, a board item or component by id, or one thing inside a
/// placed component (`id`), such as a pad or its designator, by its footprint `item` id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "in", rename_all = "snake_case")]
pub enum Sel {
    Sheet { sheet: usize, id: u64 },
    Board { board: usize, id: u64 },
    Part { board: usize, id: u64, item: u64 },
}

impl Sel {
    /// The board it is on, if it is on one.
    pub fn board(&self) -> Option<usize> {
        match *self {
            Sel::Sheet { .. } => None,
            Sel::Board { board, .. } | Sel::Part { board, .. } => Some(board),
        }
    }
}

mod discard;
mod moved_models;
pub use moved_models::{MovedModels, SameFiles};
mod options;
pub use options::{Unknown, fields_read, refuse_unknown, unknown};
pub use discard::{DISCARD, DiscardPlan};
mod document_changes;
mod make_way;
pub use make_way::{Fate, Way, rename};
pub use document_changes::DocumentChanges;
mod script_checks;
pub use script_checks::{check_fails, check_line, script_checks, script_reply};
pub use turn::{Step, Turn};

// Each entry owns a project snapshot until document-level undo is available.
pub const UNDO_LIMIT: usize = 64;

/// The commands [`Session::preview`] runs: drags and placements that change only the project.
pub const PREVIEWS: &[&str] = &["edit.move", "pcb.drag", "pcb.text.move", "sch.component.set_param", "sch.drag", "sch.label.move", "sch.resize", "sch.wire.vertex", "sch.place.wire", "sch.sheet_entry.move"];

/// Tells a design what a save called the things it wrote.
pub type Tell = std::sync::Arc<dyn Fn(&mut Project) + Send + Sync>;

/// A copy is cheap (documents are shared until one changes): a slow command can run on a copy, off
/// the window's thread, and the copy takes the session's place when it is done.
#[derive(Clone)]
pub struct Session {
    pub project: Project,
    document_baseline: Option<document_changes::Baseline>,
    /// A recovery could not read the saved project, so the baseline is empty rather than the file.
    document_baseline_unreadable: bool,
    /// Each open part as it was opened or last saved, by id.
    saved_parts: std::collections::HashMap<String, coppercraft_parts::Part>,
    project_generation: u64,
    project_replacement: u64,
    pub path: Option<std::path::PathBuf>,
    /// What the project's files held when they were read or last saved here.
    pub on_disk: coppercraft_model::file::Seen,
    /// Ids from here on were never in a saved file: undo does not wind the next id back past it.
    ids_saved: u64,
    /// What the last save changed here to keep what somebody else added on disk.
    pub way: Option<Way>,
    pub selection: Vec<Sel>,
    pub undo: VecDeque<Step>,
    pub redo: Vec<Step>,
    pub turn: Turn,
    /// Changes since the last save.
    pub dirty: bool,
    /// Counts every change to the project (commands, undo, redo), for autosave.
    pub edits: u64,
    /// An editing command is running: one it runs in turn is part of its undo step.
    editing_now: bool,
    registry: Vec<&'static Command>,
    hooks: Hooks,
    /// Parts to place from: the built-ins plus loaded libraries.
    pub library: coppercraft_parts::Library,
    /// Ids of the library parts that came from this project's own `.cclib`.
    pub project_parts: Vec<String>,
    /// Parts the project's own library shares an id with in a linked library, where the project's
    /// copy wins, as sentences for `warnings`.
    pub library_clashes: Vec<String>,
    /// The clashes that were there when `warnings` last named any.
    told_clashes: Vec<String>,
    /// The parts this session has had from each project library file (id in lower case). Saving
    /// keeps every other part such a file holds: it was never loaded, so never deleted here.
    seen_parts: std::collections::HashSet<(std::path::PathBuf, String)>,
    /// Parts open in the symbol and footprint editor (`part.*` commands). Undo covers them as it
    /// does the project.
    pub editing: Vec<coppercraft_parts::Part>,
    /// The .cclib file each part opened by path came from (part.save writes it back there). Never
    /// the project's own library, which changes with Save As: see `record_part_file`.
    pub part_files: std::collections::HashMap<String, std::path::PathBuf>,
    /// What the libraries written since a save began did to the paths of its models, for [`Session::take_save`].
    pub moved_models: Vec<MovedModels>,
    pub same_files: SameFiles,
    /// What the last save into KiCad files tells the design, for [`Session::take_kicad_save`].
    pub told: Option<Tell>,
    /// The raw text of KiCad objects that a save took out of its files, by file and uuid, for a
    /// later save to put back when undo brings them back. Memory only.
    pub kicad_removed: coppercraft_model::KicadRemoved,
    /// The footprints of the loaded library files that no part names (`footprint.*` commands).
    pub footprints: Vec<Alone>,
    /// What each open footprint (`footprint.open`) was when it was opened or last saved, by its
    /// id in `editing`; None for one that no library has yet.
    pub footprint_base: std::collections::HashMap<String, Option<coppercraft_model::pcb::Footprint>>,
    /// Editable copies of built-in parts made by part.open: copy id -> built-in id.
    pub copied_from: std::collections::HashMap<String, String>,
    /// Parts that came from a pinned library: part id -> (library name, its .cclib file in the checkout).
    pub pinned: std::collections::HashMap<String, (String, std::path::PathBuf)>,
    /// Where pinned libraries are checked out (`library_cache()`; tests point it elsewhere).
    pub cache: std::path::PathBuf,
    /// Supplier search answers kept on disk (`part.search.supplier`); tests point it at a scratch folder.
    pub supplier_cache: std::path::PathBuf,
    /// A recorded supplier response read instead of the network (tests); a missing file means offline.
    pub supplier_fixture: Option<std::path::PathBuf>,
    /// Commands that add copper across a pour (a via, a route, teardrops, stitching) or change what
    /// it was poured from (its properties, a fab's rules) also refill it, so that a script ends with
    /// a board it can export. The app turns this off: there a fill changes only when the user
    /// repours, and those commands list what they put out of date in `stale_pours`.
    pub refill_pours: bool,
    /// The owner counts the out-of-date pours itself, in the background (the app's status bar), so
    /// where fills wait for the user an edit of the copper does not stop to work them out for its
    /// reply: its `stale_pours` is empty. Off but for the app's own edits, never for an agent's.
    pub watches_pours: bool,
    /// Folders searched for device sheets besides `Device Sheets` beside the project (Altium's
    /// Device Sheets preference; `preferences.device_sheets` sets it, the app from its preferences).
    pub device_sheet_folders: Vec<std::path::PathBuf>,
    /// Where this session's autosave goes while its project has never been saved: a folder of
    /// its own under `<app data>/autosave/unsaved` (tests point it elsewhere).
    pub unsaved_autosave: std::path::PathBuf,
    /// Where copies of the Altium files behind imported projects are kept, to tell later what
    /// changed in them, and where the originals are on this computer. None (the default) keeps none.
    pub altium_originals: Option<std::path::PathBuf>,
    /// The project folder whose copies of the Altium files were looked through, and the files whose
    /// copy was good there: a save reads each of those once.
    pub altium_copies: Option<(std::path::PathBuf, std::collections::BTreeMap<String, String>)>,
    /// The files exports of this session wrote, each as it was then: one still like that is not one
    /// of the originals.
    pub altium_made: Vec<String>,
    /// The autosave project.open told of, while it is neither recovered nor discarded.
    pub waiting: Option<Waiting>,
    /// Moves a file to the Trash; tests use a folder of their own instead of the system's.
    pub trash: fn(&std::path::Path) -> std::result::Result<(), String>,
}

/// An autosave left by an earlier session, which a save must not remove.
#[derive(Debug, Clone)]
pub struct Waiting {
    /// The project it is of, which a Save As leaves.
    pub path: std::path::PathBuf,
    pub dir: std::path::PathBuf,
    /// Its place among the project's autosaves, from 1, the oldest.
    pub number: usize,
    /// When it was written: a later one in the same folder is this session's own.
    pub written: std::time::SystemTime,
    /// It holds the project, not only parts.
    pub project: bool,
}

/// Where Coppercraft keeps its own files: `~/Library/Application Support/Coppercraft` on macOS,
/// `%APPDATA%\Coppercraft` on Windows, `$XDG_DATA_HOME/coppercraft` (or `~/.local/share`) elsewhere.
pub fn app_data() -> std::path::PathBuf {
    data_folder(|k| std::env::var_os(k))
}

fn data_folder(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> std::path::PathBuf {
    let env = |k| var(k).map(std::path::PathBuf::from);
    let home = env("HOME").or_else(|| env("USERPROFILE")).unwrap_or_else(std::env::temp_dir);
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Coppercraft")
    } else if cfg!(windows) {
        env("APPDATA").unwrap_or(home).join("Coppercraft")
    } else {
        env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")).join("coppercraft")
    }
}

/// Where the app, the command line and the MCP server keep [`Session::altium_originals`].
pub fn altium_originals() -> std::path::PathBuf {
    app_data().join("altium-originals")
}

/// A folder name no other session has: this process, the time, and a count within the process.
fn session_key() -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{now}-{}", std::process::id(), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// Where pinned libraries are checked out, shared by every project: `COPPERCRAFT_LIBRARIES`, else
/// `libraries` in [`app_data`]. Before 0.3 that was in `~/.local/share/Coppercraft` on Linux too:
/// one that is there stays in use, so its libraries need not be fetched again.
pub fn library_cache() -> std::path::PathBuf {
    let now = library_cache_in(|k| std::env::var_os(k));
    if cfg!(target_os = "linux") && !now.exists() && std::env::var_os("COPPERCRAFT_LIBRARIES").is_none()
        && let Some(old) = std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share/Coppercraft/libraries")) && old.is_dir() {
        return old;
    }
    now
}

fn library_cache_in(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> std::path::PathBuf {
    if let Some(d) = var("COPPERCRAFT_LIBRARIES") {
        return d.into();
    }
    data_folder(var).join("libraries")
}

/// The project's own library as a save writes it.
pub struct ProjectLib {
    pub path: std::path::PathBuf,
    pub contents: coppercraft_parts::cclib::Contents,
    /// The ids of the parts in it that are the design's.
    mine: Vec<String>,
}

impl ProjectLib {
    /// The library file's text, as it is written beside the project.
    pub fn text(&self) -> String {
        coppercraft_parts::cclib::text_with(&self.contents.parts, &self.contents.footprints)
    }
}

impl Session {
    /// A session on `project` that runs the commands of `registry`. coppercraft-engine's `session()`
    /// and `session_with(project)` give one with every command.
    pub fn with(project: Project, registry: Vec<&'static Command>, hooks: Hooks) -> Session {
        options::learn(registry.iter().map(|c| ((c.example)(), c.help)));
        let mut s = Session { project, document_baseline: None, document_baseline_unreadable: false, saved_parts: Default::default(), project_generation: 0, project_replacement: 0, path: None, on_disk: Default::default(), ids_saved: 0, way: None, selection: vec![], undo: VecDeque::new(), redo: vec![], turn: Default::default(), dirty: false, edits: 0, editing_now: false, registry, hooks, library: coppercraft_parts::Library::default(), project_parts: vec![], library_clashes: vec![], told_clashes: vec![], seen_parts: Default::default(), editing: vec![], part_files: Default::default(), moved_models: vec![], same_files: Default::default(), told: None, kicad_removed: Default::default(), footprints: vec![], footprint_base: Default::default(), copied_from: Default::default(), pinned: Default::default(), cache: library_cache(), supplier_cache: library_cache().with_file_name("supplier-search"), supplier_fixture: None, refill_pours: true, watches_pours: false, device_sheet_folders: vec![], unsaved_autosave: app_data().join("autosave").join("unsaved").join(session_key()), altium_originals: None, altium_copies: None, altium_made: vec![], waiting: None, trash: hooks.trash };
        s.refresh_stamp();
        s
    }

    /// Take the project's files as they are now for the ones this session read or wrote.
    pub fn see_disk(&mut self) {
        use coppercraft_model::file::{Seen, kept_files};
        self.on_disk = self.path.as_deref().map(|p| Seen::now(p).without(&kept_files(&self.project, p))).unwrap_or_default();
    }

    /// Before a save: the ids in use go into a file, and are not given out again.
    pub fn keep_ids(&mut self) {
        self.ids_saved = self.ids_saved.max(self.project.next_id);
    }

    /// The project just opened with [`Session::replace`] goes on from a session that knew only
    /// `known` of the documents on disk, and had `seen` the files: the next save asks about what
    /// that one would have.
    pub fn knew(&mut self, known: std::collections::BTreeSet<coppercraft_model::file::Entry>, seen: coppercraft_model::file::Seen) {
        let Some(header) = self.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok()) else { return };
        self.project.left.knew(&header, known);
        self.on_disk = seen;
    }

    /// The names of the project's files that something else changed since, so a save would undo
    /// that; all of them after a recovery that cannot tell ([`Fate::unsure`]).
    pub fn changed_on_disk(&self) -> Vec<String> {
        self.on_disk.changed().iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect()
    }

    /// The sheets the project lists but was opened without, as their files were missing. Until it
    /// is opened with them, the open sheets are not the whole schematic.
    pub fn sheets_not_opened(&self) -> Vec<String> {
        self.path.as_deref().map(|p| coppercraft_model::file::sheets_not_opened(&self.project, p)).unwrap_or_default()
    }

    /// Fill in what title blocks show by themselves: the revision from version control and the
    /// date of the last save or commit. Opening, saving and committing call it.
    pub fn refresh_stamp(&mut self) {
        let mut stamp = (self.hooks.stamp)(self.path.as_deref(), self.dirty);
        stamp.files = coppercraft_model::file::doc_names(&self.project, self.path.as_deref()).sheets;
        self.project.stamp = stamp;
    }

    /// Find where this computer has the Altium files the project came from, which its `.ccprj` only
    /// says when they are in its own folder. After opening, once `altium_originals` is set.
    pub fn find_originals(&mut self) {
        let header = self.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok());
        self.project.altium = self.project.altium.take().map(|l| l.find(self.altium_originals.as_deref(), header.as_deref()));
    }

    /// Swap in another project, keeping the library; history and selection start over.
    pub fn replace(&mut self, mut project: Project, path: Option<std::path::PathBuf>) {
        coppercraft_connect::variants::load(&mut project);
        self.project = project;
        self.project_replacement = self.project_replacement.wrapping_add(1);
        self.project_generation = self.project_generation.wrapping_add(1);
        self.path = path;
        (self.way, self.ids_saved) = (None, 0);
        if let Some(header) = self.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok()) {
            // A listed file that was not there stays listed when the project is saved.
            let missing = coppercraft_model::file::missing_documents(&self.project, &header);
            self.project.left.know(&header, &missing);
        }
        self.find_originals();
        self.see_disk();
        self.waiting = None;
        // The old project's parts must not be carried into this one.
        self.project_parts.clear();
        self.copied_from.clear();
        // Only parts still open keep the file they save to.
        let editing = &self.editing;
        self.part_files.retain(|id, _| editing.iter().any(|p| p.id == *id));
        self.footprint_base.retain(|id, _| editing.iter().any(|p| p.id == *id));
        self.footprints.clear();
        self.seen_parts.clear();
        self.kicad_removed.clear();
        self.load_project_parts();
        self.selection.clear();
        self.dirty = false;
        self.reset_history();
        self.refresh_stamp();
        self.document_baseline_unreadable = false;
        self.record_saved_documents();
    }

    /// Put another state of the same project in its place, as one step that can be undone. For
    /// commands: what is open and selected is looked up again.
    pub fn swap_project(&mut self, mut project: Project) {
        coppercraft_connect::variants::load(&mut project);
        self.project = project;
        self.project_generation = self.project_generation.wrapping_add(1);
        self.selection.clear();
    }

    /// Changes when replacing or restoring a project snapshot that can reuse document and item IDs.
    pub fn project_generation(&self) -> u64 {
        self.project_generation
    }

    /// Changes when switching projects within the session. Undo and redo keep the same project.
    pub fn project_replacement(&self) -> u64 {
        self.project_replacement
    }

    /// Remember that part.save writes part `id` to `file`, unless that is the project's own
    /// library: a part with no entry goes to whichever project is open when it is saved.
    pub fn record_part_file(&mut self, id: &str, file: &std::path::Path) {
        let real = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        if self.project_lib_path().is_some_and(|own| real(&own) == real(file)) {
            self.part_files.remove(id);
        } else {
            self.part_files.insert(id.into(), file.into());
        }
    }

    /// The project's own library: `<project>.cclib` beside the `.ccprj`, once it has a path.
    pub fn project_lib_path(&self) -> Option<std::path::PathBuf> {
        let p = self.path.as_ref()?;
        let file = coppercraft_model::file::locate(p).unwrap_or_else(|_| p.clone());
        Some(file.with_extension(coppercraft_parts::cclib::EXT))
    }

    /// Whether a component on a sheet came from library part `id`, or takes its footprint from it.
    pub fn uses_part(&self, id: &str) -> bool {
        self.project.sheets.iter().flat_map(|s| &s.items).any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.lib_ref.eq_ignore_ascii_case(id) || chosen_id(c).is_some_and(|f| f.eq_ignore_ascii_case(id))))
    }

    /// Put one project part into the library, replacing an older one with the same id and making
    /// it the parts placed under that id use.
    pub fn add_project_part(&mut self, part: coppercraft_parts::Part) {
        let base = self.library.base;
        let mut i = 0;
        self.library.parts.retain(|p| {
            i += 1;
            i <= base || !p.id.eq_ignore_ascii_case(&part.id)
        });
        self.pinned.retain(|k, _| !k.eq_ignore_ascii_case(&part.id));
        if !self.project_parts.iter().any(|p| p.eq_ignore_ascii_case(&part.id)) {
            self.project_parts.push(part.id.clone());
        }
        self.library.parts.push(part);
    }

    /// The [`Session::library_clashes`] for a result's `warnings`: all of them, or with `new_only`
    /// those not there when they were last given, so that every save does not repeat them.
    pub fn tell_clashes(&mut self, new_only: bool) -> Vec<String> {
        let out = self.library_clashes.iter().filter(|c| !new_only || !self.told_clashes.contains(c)).cloned().collect();
        self.told_clashes.clone_from(&self.library_clashes);
        out
    }

    /// Note a clash over part `id` with linked library `name`.
    pub fn add_clash(&mut self, name: &str, id: &str) {
        let clash = format!("clash with library `{name}`: it has `{id}`, and the project library has another part with that id; the project library wins, so its copy is used. Give one of them another id to clear the clash");
        if !self.library_clashes.contains(&clash) {
            self.library_clashes.push(clash);
        }
    }

    /// Record that the components using part `id` (or its footprint) came from the project library.
    pub fn mark_from_project(&mut self, id: &str) {
        self.record_source("Project", |c| c.lib_ref.eq_ignore_ascii_case(id) || footprints::chosen_id(c).is_some_and(|f| f.eq_ignore_ascii_case(id)));
    }

    /// The components that came from linked library `name` now belong to the project library.
    pub fn forget_library_source(&mut self, name: &str) {
        self.record_source("Project", |c| c.attrs.library.eq_ignore_ascii_case(name));
    }

    /// Record `name` on the components that have no library yet and use its parts now, as those
    /// of an older project do: they then follow it when it moves to another commit.
    pub fn record_library_source(&mut self, name: &str) {
        let used: std::collections::HashSet<String> = self.pinned.iter().filter(|(_, (from, _))| from == name).map(|(id, _)| id.to_ascii_lowercase()).collect();
        self.record_source(name, |c| {
            c.attrs.library.is_empty()
                && (used.contains(&c.lib_ref.to_ascii_lowercase()) || footprints::chosen_id(c).is_some_and(|f| used.contains(&f.to_ascii_lowercase())))
        });
    }

    fn record_source(&mut self, source: &str, which: impl Fn(&coppercraft_model::sch::Component) -> bool) {
        let wanted = |i: &coppercraft_model::sch::Item| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if *c.attrs.library != *source && which(c));
        for sheet in &mut self.project.sheets {
            // Only what changes is touched: the rest stays shared with the undo history.
            if !sheet.items.iter().any(|i| wanted(i)) {
                continue;
            }
            for i in &mut sheet.items {
                if wanted(i) && let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
                    c.attrs.library = source.into();
                    self.dirty = true;
                }
            }
        }
    }

    /// Whether components using part `id` came from linked library `name`, and whether any came
    /// from elsewhere (the project or the built-ins).
    fn library_usage(&self, id: &str, name: &str) -> (bool, bool) {
        let mut linked = false;
        let mut other = false;
        for (_, c) in self.project.sch_components() {
            if !(c.lib_ref.eq_ignore_ascii_case(id) || footprints::chosen_id(c).is_some_and(|f| f.eq_ignore_ascii_case(id))) {
                continue;
            }
            if !c.attrs.library.is_empty() && c.attrs.library.eq_ignore_ascii_case(name) {
                linked = true;
            } else {
                other = true;
            }
        }
        (linked, other)
    }

    /// Where a library part comes from, for the Components panel: "Project", a pinned library's name, or "Built-in".
    pub fn part_source(&self, id: &str) -> String {
        if self.project_parts.iter().any(|p| p.eq_ignore_ascii_case(id)) {
            "Project".into()
        } else if let Some((lib, _)) = self.pinned.iter().find(|(k, _)| k.eq_ignore_ascii_case(id)).map(|(_, v)| v) {
            lib.clone()
        } else {
            "Built-in".into()
        }
    }

    /// Reload the libraries a project lists and its own: pinned `.cclib` files first, then
    /// `<project>.cclib`, so the project's own parts win. Forget the previous project's.
    pub fn load_project_parts(&mut self) {
        // With no folder yet, parts kept from a removed library exist only here.
        let held: Vec<coppercraft_parts::Part> = if self.path.is_none() {
            self.project_parts.iter().filter(|id| self.uses_part(id)).filter_map(|id| self.library.get(id).cloned()).collect()
        } else {
            vec![]
        };
        let held_footprints: Vec<Alone> = if self.path.is_none() {
            self.footprints.iter().filter(|f| self.uses_part(&f.part.id)).map(|f| Alone { library: "Project".into(), file: None, part: self.for_own_library(f.part.clone()) }).collect()
        } else {
            vec![]
        };
        self.library.parts.truncate(self.library.base);
        self.project_parts.clear();
        self.library_clashes.clear();
        self.footprints.clear();
        // An unsaved project has no folder: only libraries listed by an absolute path (or url) load.
        let dir = self.path.as_ref().map(|p| coppercraft_model::file::locate(p).unwrap_or_else(|_| p.clone())).and_then(|f| f.parent().map(std::path::Path::to_path_buf));
        let own = self.project_lib_path();
        let builtin = coppercraft_parts::starter();
        // A library entry names a file in the project folder, or (with a url) in the shared checkout.
        self.pinned.clear();
        for pin in self.project.libraries.clone().iter().filter(|l| !l.path.is_empty()) {
            let at = match &dir {
                _ if !pin.url.is_empty() && footprints::usable_name(&pin.name) && footprints::usable_path(&pin.path) => self.cache.join(&pin.name).join(&pin.path),
                // The project may be somebody else's: its libraries are read from their checkouts only.
                _ if !pin.url.is_empty() => continue,
                Some(dir) => dir.join(&pin.path),
                None if std::path::Path::new(&pin.path).is_absolute() => pin.path.clone().into(),
                None => continue,
            };
            // A pinned folder (`.` or `passives`) loads every .cclib under it.
            let files = if !pin.url.is_empty() && is_folder(&pin.path) { cclib_files(&at) } else { vec![at] };
            for at in files {
                if Some(&at) == own.as_ref() || !at.is_file() {
                    continue;
                }
                if let Ok(found) = coppercraft_parts::cclib::read(&at) {
                    self.footprints.extend(found.footprints.into_iter().map(|f| Alone::new(&pin.name, Some(at.clone()), f)));
                    for p in found.parts {
                        self.pinned.insert(p.id.clone(), (pin.name.clone(), at.clone()));
                        // The program holds a built-in already: a second copy would be found twice.
                        if !builtin.contains(&p) || self.library.get(&p.id) != Some(&p) {
                            self.library.parts.push(p);
                        }
                    }
                }
            }
        }
        if let Some(own) = own.filter(|f| f.is_file())
            && let Ok(coppercraft_parts::cclib::Contents { parts, footprints }) = coppercraft_parts::cclib::read(&own)
        {
            self.footprints.extend(footprints.into_iter().map(|f| Alone::new("Project", Some(own.clone()), f)));
            for p in parts {
                self.load_own_part(&own, p, builtin);
            }
        }
        for p in held {
            if self.library.get(&p.id).is_none() {
                self.add_project_part(p);
            }
        }
        for f in held_footprints {
            if self.footprint_source(&f.part.id).is_none() {
                self.footprints.push(f);
            }
        }
    }

    /// Take one part of `<project>.cclib` into the loaded library. A part identical to a built-in
    /// stays the built-in, and one identical to a linked library's is used from there. A part
    /// placed from a linked library keeps following it. Every other part wins over a linked one
    /// with the same id, and the clash is reported.
    fn load_own_part(&mut self, own: &std::path::Path, p: coppercraft_parts::Part, builtin: &[coppercraft_parts::Part]) {
        // Had from the file even when it is the built-in the program already holds. One used
        // from a linked library instead is not, so a save keeps it in the file.
        let had = (own.to_path_buf(), p.id.to_ascii_lowercase());
        let Some(name) = self.pinned.iter().find(|(id, _)| id.eq_ignore_ascii_case(&p.id)).map(|(_, (name, _))| name.clone()) else {
            self.seen_parts.insert(had);
            if !coppercraft_parts::is_builtin(&p) && !coppercraft_parts::unlisted().any(|q| q.same_but_note(&p)) {
                self.add_project_part(p);
            }
            return;
        };
        if self.library.get(&p.id) == Some(&p) {
            return;
        }
        let (linked, other) = self.library_usage(&p.id, &name);
        if linked && !other {
            return;
        }
        self.add_clash(&name, &p.id);
        self.seen_parts.insert(had);
        if builtin.contains(&p) {
            let base = self.library.base;
            let mut i = 0;
            self.library.parts.retain(|q| {
                i += 1;
                i <= base || !q.id.eq_ignore_ascii_case(&p.id)
            });
            self.pinned.retain(|k, _| !k.eq_ignore_ascii_case(&p.id));
            return;
        }
        self.add_project_part(p);
    }

    /// What `<project>.cclib` at `path` is to hold: the project's own parts and every library
    /// part the design uses (returned second, on their own), plus whatever else the file holds.
    /// Refused when writing that would lose a part. `None` when the design uses no parts.
    pub fn project_lib_parts(&self, path: &std::path::Path) -> Result<Option<(Vec<coppercraft_parts::Part>, Vec<String>)>> {
        let mut ids: Vec<String> = self.project_parts.clone();
        for sheet in &self.project.sheets {
            for item in &sheet.items {
                let coppercraft_model::sch::Kind::Component(c) = &item.kind else { continue };
                for id in [Some(c.lib_ref.as_str()).filter(|r| !r.is_empty()), chosen_id(c)].into_iter().flatten() {
                    if !ids.iter().any(|i| i.eq_ignore_ascii_case(id)) {
                        ids.push(id.to_string());
                    }
                }
            }
        }
        let mut parts: Vec<coppercraft_parts::Part> = ids.iter().filter_map(|i| self.library.get(i).cloned()).map(|p| self.for_own_library(p)).collect();
        if parts.is_empty() {
            return Ok(None);
        }
        let mine: Vec<String> = parts.iter().map(|p| p.id.to_ascii_lowercase()).collect();
        let old = if path.exists() {
            coppercraft_parts::cclib::load(path).map_err(|e| Error::Refused(format!("nothing was saved: cannot read {}: {e}. Saving would replace it and lose its parts. Mend the file (a merge conflict, or a newer CopperCraft wrote it) or move it elsewhere, then save again", path.display())))?
        } else {
            vec![]
        };
        let builtin = coppercraft_parts::starter();
        let own = self.own_dir();
        for o in old {
            let mut whole = o.clone();
            if let Some(dir) = path.parent().filter(|d| !self.is_own_dir(d)) {
                coppercraft_parts::whole_paths(dir, whole.models_mut());
            }
            // A part of an added library wins over the project's copy, which only records it.
            let pinned = self.pinned.contains_key(&o.id);
            let seen = self.seen_parts.contains(&(path.to_path_buf(), o.id.to_ascii_lowercase()));
            match parts.iter_mut().find(|p| p.id.eq_ignore_ascii_case(&o.id)) {
                // Only the program's note of what the pads were compared with is new: the file stays as it is.
                Some(p) if *p != o && p.same_but_note(&o) => *p = whole,
                // The file's copy of a built-in was changed after it was read (a pull, or an
                // older part.save) while the session holds the untouched built-in: the file's stays.
                Some(p) if seen && !pinned && *p != o && builtin.contains(p) => *p = whole,
                // The library's models are away: the record, which has them, stays.
                Some(p) if pinned && moved_models::alike_but_models(p, &whole) && moved_models::lacks_model(own.as_deref(), p) => *p = whole,
                Some(p) if *p == o || seen || pinned || self.same_files.alike(own.as_deref(), p, &whole) => {}
                Some(p) => return Err(Error::Refused(format!("nothing was saved: {} already has a part `{}` that differs from the design's `{}`, and saving would replace it. Save the project under another name (project.save_as), or move that file elsewhere, then save again", path.display(), o.id, p.id))),
                // Had from this file and gone since: deleted.
                None if seen || pinned && self.library.get(&o.id).is_some_and(|p| *p == o || self.same_files.alike(own.as_deref(), &self.for_own_library(p.clone()), &whole)) => {}
                None => parts.push(whole),
            }
        }
        Ok(Some((parts, mine)))
    }

    /// What a save writes to the project's own library at `path` (see
    /// [`Session::project_lib_parts`]), so the project opens on a machine with no other library.
    /// `None` for a design that uses no parts.
    pub fn project_lib(&self, path: &std::path::Path) -> Result<Option<ProjectLib>> {
        self.project_lib_from(path, path, vec![])
    }

    /// [`Session::project_lib`] for a save to a new place, where the library goes on from what the
    /// one at `from` holds and takes `more` footprints along.
    pub fn project_lib_from(&self, path: &std::path::Path, from: &std::path::Path, more: Vec<coppercraft_model::pcb::Footprint>) -> Result<Option<ProjectLib>> {
        let known = |name: &str, parts: &[coppercraft_parts::Part], alone: &[coppercraft_model::pcb::Footprint]| parts.iter().map(|p| &p.footprint).chain(alone).any(|f| f.name.eq_ignore_ascii_case(name));
        let listed = self.project_lib_parts(from)?;
        let mut on_file = match coppercraft_parts::cclib::read(from) {
            Ok(c) => c,
            // Never written over: with parts to save, this was refused above.
            Err(_) if from.exists() && more.is_empty() => return Ok(None),
            Err(e) if from.exists() => return Err(Error::Refused(format!("nothing was saved: cannot read {}: {e}, so the project's footprints have no place there. Mend the file or move it elsewhere, then save again", from.display()))),
            Err(_) => Default::default(),
        };
        if let Some(dir) = from.parent().filter(|d| !self.is_own_dir(d)) {
            coppercraft_parts::whole_paths(dir, on_file.models_mut());
        }
        let found = on_file.footprints.len();
        let mut footprints = on_file.footprints;
        // A footprint chosen on a sheet, that no part names, goes along as the parts used do.
        for f in self.chosen_footprints().into_iter().chain(more) {
            if !known(&f.name, listed.as_ref().map_or(&on_file.parts, |l| &l.0), &footprints) {
                footprints.push(f);
            }
        }
        let (parts, mine) = match listed {
            Some(l) => l,
            None if footprints.len() > found => (on_file.parts, vec![]),
            None => return Ok(None),
        };
        Ok(Some(ProjectLib { path: path.to_path_buf(), contents: coppercraft_parts::cclib::Contents { parts, footprints }, mine }))
    }

    /// `lib` has been written.
    pub fn wrote_project_lib(&mut self, lib: ProjectLib) {
        self.set_project_footprints(&lib.path);
        self.seen_parts.extend(lib.mine.into_iter().map(|id| (lib.path.clone(), id)));
    }

    /// List the project's own library, at `path`, in the project.
    pub fn list_project_lib(&mut self, path: &std::path::Path) {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if let Some(pin) = self.project.libraries.iter_mut().find(|l| l.name == "project" && l.url.is_empty()) {
            pin.path = name;
        } else {
            self.project.libraries.push(coppercraft_model::LibraryPin { name: "project".into(), url: String::new(), rev: String::new(), path: name });
        }
    }

    pub fn commands(&self) -> &[&'static Command] {
        &self.registry
    }

    /// Whether an edit's reply is to name the pours it leaves out of date ([`Self::watches_pours`]).
    pub fn lists_stale_pours(&self) -> bool {
        self.refill_pours || !self.watches_pours
    }

    pub fn command(&self, id: &str) -> Option<&'static Command> {
        self.registry.iter().copied().find(|c| c.id == id)
    }

    /// Run command `id` as one step of the command that calls it: no undo step or message of its
    /// own (the caller's undo step and snapshot cover it).
    pub fn run_within(&mut self, id: &str, params: Value) -> Result<Value> {
        let cmd = self.command(id).ok_or_else(|| Error::Unknown(id.into()))?;
        by_name(cmd, &params)?;
        (cmd.run)(self, cmd.own_params(params))
    }

    /// Run one command. On error the project is left as it was. An editing command that another
    /// one runs is part of that one's undo step.
    pub fn run(&mut self, id: &str, params: Value) -> Result<Value> {
        let cmd = self.command(id).ok_or_else(|| Error::Unknown(id.into()))?;
        by_name(cmd, &params)?;
        let params = cmd.own_params(params);
        // Each result gets a `message` sentence for the Messages panel (messages.rs).
        let said = if messages::wants_params(id) { params.clone() } else { Value::Null };
        let picked = params.get("items").and_then(Value::as_array).map_or(self.selection.len(), Vec::len);
        let said = move |v: Value| messages::add(id, &said, picked, v);
        if !cmd.edits {
            let result = (cmd.run)(self, params);
            if result.is_ok() && matches!(id, "project.save" | "project.save_as") {
                self.document_baseline_unreadable = false;
                self.record_saved_documents();
            }
            return result.map(said);
        }
        let (before, parts, generation, replacement) = (self.project.clone(), self.editing.clone(), self.project_generation, self.project_replacement);
        let within = std::mem::replace(&mut self.editing_now, true);
        let ran = (cmd.run)(self, params);
        self.editing_now = within;
        match ran {
            Ok(mut v) => {
                if self.project_replacement == replacement && id != DISCARD {
                    // A via or pad that copper has come to join gets its pad back, however the copper came.
                    (self.hooks.restore_joined_pads)(&before, &mut self.project);
                    (self.hooks.after_edit)(&before, &mut self.project, &mut v);
                    if !within {
                        (self.hooks.join_tracks)(&before, self, id, &mut v);
                    }
                }
                if self.project != before || self.editing != parts {
                    self.dirty |= self.project != before || self.part_edited_since(&parts);
                    // Showing or hiding a layer is saved with the board but is no step to undo.
                    if !within && self.editing == parts && only_view(&before, &self.project) {
                        self.edits += 1;
                    } else if !within {
                        self.push_undo((cmd.title.to_string(), before, parts, self.turn.running));
                        self.redo.clear();
                        self.edits += 1;
                    }
                }
                if id == DISCARD {
                    self.settle_dirty();
                }
                Ok(said(v))
            }
            Err(e) => {
                (self.project, self.editing) = (before, parts);
                self.project_generation = generation;
                self.project_replacement = replacement;
                Err(e)
            }
        }
    }

    /// Whether an editing command is running, and not only its preview.
    pub fn is_editing(&self) -> bool {
        self.editing_now
    }

    /// Run an editing command on a copy of the project and return the copy and the command's JSON
    /// result, leaving the session as it was (no undo step, no message, no change to selection or
    /// dirty). Drag previews use it once per mouse move; the copy shares every document the command
    /// leaves alone, so it costs what the command changes.
    /// Only the drag and place commands in [`PREVIEWS`] can be previewed: they change nothing
    /// but the project, so putting it back leaves no trace (no file written, no history moved).
    pub fn preview_with_result(&mut self, id: &str, params: Value) -> Result<(Project, Value)> {
        let cmd = self.command(id).ok_or_else(|| Error::Unknown(id.into()))?;
        by_name(cmd, &params)?;
        if !cmd.edits || !PREVIEWS.contains(&id) {
            return Err(Error::Refused(format!("{id} cannot be previewed (only {} can); run it instead", PREVIEWS.join(", "))));
        }
        let keep = (self.project.clone(), self.editing.clone(), self.selection.clone(), self.dirty, self.project_generation, self.project_replacement);
        let ran = (cmd.run)(self, params);
        let after = std::mem::replace(&mut self.project, keep.0);
        (self.editing, self.selection, self.dirty, self.project_generation, self.project_replacement) = (keep.1, keep.2, keep.3, keep.4, keep.5);
        ran.map(|result| (after, result))
    }

    /// [`Session::preview_with_result`] keeping only the copy of the project.
    pub fn preview(&mut self, id: &str, params: Value) -> Result<Project> {
        self.preview_with_result(id, params).map(|(project, _)| project)
    }

    /// Run a script: a JSON array of `{"command": id, "params": {...}}`. Stops at the first
    /// failure and says which step it was; earlier steps stay applied. The most recent steps
    /// can be undone one by one.
    pub fn run_script(&mut self, script: &Value) -> Result<Vec<Value>> {
        self.run_script_checked(script, |_, _, _| Ok(()))
    }

    /// Run a script, asking `check` before each step: it sees the session as the step finds it
    /// and may change the step's params, and its refusal stops the script there like the
    /// step's own would.
    pub fn run_script_checked(&mut self, script: &Value, mut check: impl FnMut(&Session, &str, &mut Value) -> Result<()>) -> Result<Vec<Value>> {
        let steps = script.as_array().ok_or_else(|| Error::Refused("a script is a JSON array of steps".into()))?;
        let mut out = vec![];
        for (i, step) in steps.iter().enumerate() {
            let id = step.get("command").and_then(Value::as_str).ok_or_else(|| Error::Refused(format!("step {}: no `command`", i + 1)))?;
            let mut params = step.get("params").cloned().unwrap_or(json!({}));
            out.push(check(self, id, &mut params).and_then(|()| self.run(id, params)).map_err(|e| Error::Refused(format!("step {} ({id}): {e}", i + 1)))?);
        }
        Ok(out)
    }

    /// What undo and redo leave as it is: which layers are shown, the stamp and templates, where the files of documents
    /// taken out are, the ids that were saved, and where the Altium originals are now. The link to KiCad files says what is on the disk, so it stays whole. What the originals held goes with the design that was made from them.
    /// The change orders stay in the history, marked undone or not.
    fn carry_over(&self, to: &mut Project) {
        (to.stamp, to.templates) = (self.project.stamp.clone(), self.project.templates.clone());
        to.left.clone_from(&self.project.left);
        to.next_id = to.next_id.max(self.ids_saved);
        if let (Some(link), Some(now)) = (&mut to.altium, &self.project.altium) {
            // A document that a reload took out of the design is not in `now`.
            let mut away = if link.path == now.path { std::mem::take(&mut link.away) } else { Default::default() };
            away.extend(now.away.clone());
            *link = coppercraft_model::AltiumLink { files: std::mem::take(&mut link.files), away, ..now.clone() };
        }
        to.kicad.clone_from(&self.project.kicad);
        carry_view(&self.project, to);
        coppercraft_model::change_order::carry(&self.project.change_orders, &mut to.change_orders);
    }

    pub fn undo(&mut self) -> Option<String> {
        let (title, mut before, parts, own) = self.undo.pop_back()?;
        self.carry_over(&mut before);
        let now = (std::mem::replace(&mut self.project, before), std::mem::replace(&mut self.editing, parts));
        self.project_generation = self.project_generation.wrapping_add(1);
        if self.project.libraries != now.0.libraries {
            self.load_project_parts();
        }
        self.dirty |= self.project != now.0 || self.part_edited_since(&now.1);
        self.redo.push((title.clone(), now.0, now.1, own));
        self.edits += 1;
        Some(title)
    }

    pub fn redo(&mut self) -> Option<String> {
        let (title, mut after, parts, own) = self.redo.pop()?;
        self.carry_over(&mut after);
        let now = (std::mem::replace(&mut self.project, after), std::mem::replace(&mut self.editing, parts));
        self.project_generation = self.project_generation.wrapping_add(1);
        if self.project.libraries != now.0.libraries {
            self.load_project_parts();
        }
        self.dirty |= self.project != now.0 || self.part_edited_since(&now.1);
        self.undo.push_back((title.clone(), now.0, now.1, own));
        self.edits += 1;
        Some(title)
    }

    pub fn can_undo(&self) -> Option<&str> {
        self.undo.back().map(|(t, ..)| t.as_str())
    }

    /// Titles of the changes that can be undone (oldest first) and redone (next first).
    pub fn history(&self) -> (Vec<&str>, Vec<&str>) {
        (self.undo.iter().map(|u| u.0.as_str()).collect(), self.redo.iter().rev().map(|r| r.0.as_str()).collect())
    }

    /// After Save As: the steps to undo and redo list the project's own library where it is now.
    pub fn move_history(&mut self) {
        let own = |l: &coppercraft_model::LibraryPin| l.name == "project" && l.url.is_empty();
        let now = self.project.libraries.iter().find(|l| own(l)).cloned();
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            step.1.libraries.retain_mut(|l| {
                if let (true, Some(now)) = (own(l), &now) {
                    l.clone_from(now);
                }
                !own(l) || now.is_some()
            });
        }
    }

    /// `saved`, a copy of this session, wrote the project's files while a change was made here: this
    /// one keeps its change, and knows the files as they are now.
    pub fn take_save(&mut self, saved: Session) {
        for pin in saved.project.libraries.iter().filter(|l| l.name == "project" && l.url.is_empty()) {
            self.project.libraries.retain(|l| l.name != pin.name || !l.url.is_empty());
            self.project.libraries.push(pin.clone());
        }
        self.project.name.clone_from(&saved.project.name);
        self.way = saved.way;
        self.follow_way();
        self.project.left = saved.project.left;
        self.ids_saved = self.ids_saved.max(saved.ids_saved);
        self.project.next_id = self.project.next_id.max(self.ids_saved);
        (self.path, self.on_disk, self.document_baseline, self.document_baseline_unreadable, self.waiting) = (saved.path, saved.on_disk, saved.document_baseline, saved.document_baseline_unreadable, saved.waiting);
        (self.part_files, self.seen_parts, self.altium_copies) = (saved.part_files, saved.seen_parts, saved.altium_copies);
        saved.moved_models.into_iter().for_each(|m| self.follow_models(m));
        self.load_project_parts();
        self.move_history();
        self.dirty = true;
        self.refresh_stamp();
    }

    /// Take what `saved`, a copy of this session, wrote into the KiCad files while the design here went
    /// on changing: the next save finds the files as it left them.
    pub fn take_kicad_save(&mut self, saved: Session) {
        self.project.kicad.clone_from(&saved.project.kicad);
        self.kicad_removed.clone_from(&saved.kicad_removed);
        if let Some(tell) = &saved.told {
            self.undo.iter_mut().chain(&mut self.redo).for_each(|step| tell(&mut step.1));
            tell(&mut self.project);
        }
        if self.path.is_some() {
            self.take_save(saved);
        }
        self.dirty = true;
    }

    /// Start a new history, as after opening a file.
    pub fn reset_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
    }
}

/// Refuse params that are not given by name. A list in the order of the fields would be read as
/// well, but what asks a person before a command runs looks a parameter up by its name.
fn by_name(cmd: &Command, params: &Value) -> Result<()> {
    if params.is_object() || params.is_null() { return Ok(()) }
    Err(Error::Params { command: cmd.id.into(), msg: format!("give each parameter by name in an object, such as {}, not as a list or a single value. Nothing was run", (cmd.example)()) })
}

/// Parse a command's params into its own type, with a message that names the command. An option
/// the type does not read is refused, naming the one probably meant.
pub fn params<T: DeserializeOwned>(command: &str, v: Value) -> Result<T> {
    let out = parse(command, &v)?;
    match options::unknown::<T>(&v) {
        u if u.is_empty() => Ok(out),
        u => Err(Error::Refused(u.iter().map(|u| options::refusal(command, &u.path, u.meant.as_deref())).collect::<Vec<_>>().join("; "))),
    }
}

/// [`params`] for a command that reads some of its options here and hands the rest on to code
/// that calls [`params`] on them, which is where an unknown one is refused.
pub fn params_part<T: DeserializeOwned>(command: &str, v: &Value) -> Result<T> {
    parse(command, v)
}

/// For a command that takes no options.
pub fn no_params(command: &str, v: Value) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct None {}
    if v.is_null() { return Ok(()) }
    params::<None>(command, v).map(drop)
}

fn parse<T: DeserializeOwned>(command: &str, v: &Value) -> Result<T> {
    T::deserialize(v).map_err(|e| options::explain(command, v, e.to_string()))
}

/// Every .cclib file under `dir` (not inside `.git`), in path order. A link to a folder is not
/// followed: in a library from someone else it could lead out of the library, or round in a loop.
pub fn cclib_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if e.file_name() != ".git" { stack.push(p) }
            } else if p.extension().is_some_and(|x| x == coppercraft_parts::cclib::EXT) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn a_link_to_a_folder_in_a_library_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let (lib, other) = (d.join("lib"), d.join("other"));
        std::fs::create_dir_all(lib.join("passives")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        for f in [lib.join("passives/r.cclib"), other.join("private.cclib")] {
            std::fs::write(f, "").unwrap();
        }
        std::os::unix::fs::symlink(&lib, lib.join("passives/round")).unwrap();
        std::os::unix::fs::symlink(&other, lib.join("out")).unwrap();
        assert_eq!(super::cclib_files(&lib), [lib.join("passives/r.cclib")]);
    }

    #[test]
    fn library_cache_is_per_user_without_home() {
        let none = |_: &str| -> Option<std::ffi::OsString> { None };
        assert_eq!(super::library_cache_in(none), super::data_folder(none).join("libraries"));
        assert!(super::library_cache_in(none).is_absolute());
        let user = |k: &str| (k == "USERPROFILE").then(|| std::ffi::OsString::from("/tmp/home"));
        let path = super::library_cache_in(user);
        assert!(path.is_absolute() && path.starts_with("/tmp/home"), "{path:?}");
        if !cfg!(target_os = "macos") {
            let xdg = |k: &str| (k == "XDG_DATA_HOME").then(|| std::ffi::OsString::from("/tmp/xdg"));
            let path = super::library_cache_in(xdg);
            assert!(path.starts_with("/tmp/xdg/coppercraft"), "{path:?}");
        }
        let fixed = |k: &str| (k == "COPPERCRAFT_LIBRARIES").then(|| std::ffi::OsString::from("/tmp/lib"));
        assert_eq!(super::library_cache_in(fixed), std::path::PathBuf::from("/tmp/lib"));
    }
}

/// Give each board of `to` the layers shown that the same board of `from` has. A copper layer
/// `from` does not have keeps what `to` says of it.
fn carry_view(from: &Project, to: &mut Project) {
    use coppercraft_model::pcb::Layer;
    for i in 0..to.boards.len() {
        let b = &to.boards[i];
        let Some(now) = from.boards.iter().find(|n| n.id == b.id) else { continue };
        let hidden = |b: &coppercraft_model::pcb::Board| b.options.as_ref().map_or_else(Vec::new, |o| o.hidden_layers.clone());
        let (theirs, own) = (hidden(now), hidden(b));
        let mut carried = theirs;
        if now.stack != b.stack {
            // Copper by what it is now called; a layer only `to` has is as `to` says.
            let kept = coppercraft_model::copper::kept(&now.stack, &b.stack);
            let copper = |l: &Layer| matches!(l, Layer::Copper(_) | Layer::Plane(_));
            carried = coppercraft_model::copper::carry_hidden(&carried, &now.stack, &b.stack);
            carried.retain(|l| !copper(l) || kept.contains(l));
            carried.extend(own.iter().filter(|l| copper(l) && !kept.contains(l)));
        }
        if carried != own {
            let mut o = b.options.clone().unwrap_or_default();
            o.hidden_layers = carried;
            to.boards[i].options = (o != Default::default()).then_some(o);
        }
    }
}

/// Whether all that differs between `before` and `after` is which layers are shown.
fn only_view(before: &Project, after: &Project) -> bool {
    // Asked after every edit: nothing to copy and compare unless some board shows other layers.
    fn hidden(p: &Project) -> impl Iterator<Item = &[coppercraft_model::pcb::Layer]> {
        p.boards.iter().map(|b| b.options.as_ref().map_or(&[][..], |o| &o.hidden_layers))
    }
    if hidden(before).eq(hidden(after)) {
        return false;
    }
    let mut same = before.clone();
    carry_view(after, &mut same);
    same == *after
}

