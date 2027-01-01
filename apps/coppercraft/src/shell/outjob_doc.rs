//! Export Set files as documents, as in Altium: listed in the Projects tree (Settings > Export Sets),
//! and opening one gives it a document tab whose body is the Export Set editor. The header
//! names the job and its fab and has Generate All; under it a readiness strip says whether the board
//! can be ordered (each check jumps to its problems). Outputs are listed by what they are for
//! (Fabrication, Assembly, Documentation, Report, Validation, Export) with a data source picker and
//! an Enabled box; double-click one (or Configure) to change its settings. The output containers sit
//! on the right as cards that say where their files go and how their last run went, and a wire runs
//! from each output to the container it writes into: point at either end (or select it) to light
//! up the pair, and drag an output's port onto another card to make it write there.

use super::dialog::{Part, Popup, Size, button, keep_focus, main_button};
use super::recovery::Confirm;
use super::{DocKind, Page, Shell, icons, jobs::Job};
use coppercraft_outjob::{Container, Kind, OutJob, Output};
use egui::{Align, Color32, Layout, RichText, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod canvas;
mod paint;
mod settings;
mod words;
use paint::*;
pub(super) use paint::{mark, primary, reveal, warn_icon};
use settings::*;
use words::*;

/// The Confirm command that saves the project before adding an export set; `confirm_window` handles it.
pub(super) const SAVE_FIRST: &str = "outjob.save_first";

/// Where the problems of a readiness check are listed when you click it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Go {
    Drc,
    Erc,
    Check,
}

/// One check of the readiness strip.
#[derive(Clone, Debug)]
struct Ready {
    label: String,
    ok: bool,
    go: Go,
}

/// What the last run wrote: each file (a zip counts once, with how many files are in it) and the warnings.
#[derive(Clone, Default)]
struct Done {
    files: Vec<(PathBuf, usize)>,
    warnings: Vec<String>,
    error: Option<String>,
}

/// One setting in the Configure window, as it is edited.
#[derive(Clone, Debug, PartialEq)]
enum Field {
    Bool(bool),
    Num(f64),
    Text(String),
    /// A list of numbers, typed comma separated.
    Nums(String),
    /// A list of names, typed comma separated.
    Words(String),
    Choice(String, &'static [&'static str]),
}

/// The open Configure window: which output, and its settings as they were and as edited.
struct Config {
    job: PathBuf,
    output: String,
    title: String,
    fields: Vec<(String, Field, Value)>,
    /// Opened by Gerber Setup: the Large dialog (NC Drill Setup and the Export Set's Configure are Medium).
    large: bool,
}

/// What a readiness check is of: the edit count, the board and the variant (empty for the base design).
type Checked = (u64, usize, String);

/// An export set waiting for the project to be saved before it can be added.
#[derive(Clone, Debug, PartialEq)]
enum Pending {
    Default,
    Template { kind: String, name: String, board: usize },
    Custom,
}

/// How often, at most, a redraw looks at an Export Set file on disk when no command changed it.
const POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// What a file looked like when it was read: its modification time and length.
type Stamp = Option<(std::time::SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn read_job(path: &Path) -> Result<OutJob, String> {
    std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| OutJob::parse(&t).map_err(|e| e.to_string()))
}

/// An Export Set file as it was last read, and what it looked like then.
struct OpenJob {
    path: PathBuf,
    stamp: Stamp,
    checked: std::time::Instant,
    job: Result<OutJob, String>,
    /// A command changed the file: read it again on the next look.
    stale: bool,
    #[cfg(test)]
    reads: usize,
}

/// The open Export Set tabs, by file, and what the last run wrote.
#[derive(Default)]
pub(super) struct State {
    open: Vec<PathBuf>,
    /// The job waiting for the project to be saved first.
    pending: Option<Pending>,
    /// The name being typed for a new Custom export set.
    naming: Option<String>,
    board: usize,
    done: Option<(PathBuf, Done)>,
    /// The readiness strip, and whether it is for a JLC job.
    ready: Option<((Checked, bool), Vec<Ready>)>,
    /// The check the readiness strip waits for, and what it is of.
    checking: Option<(Checked, Job<Value>)>,
    config: Option<Config>,
    /// The output picked in the table ("Container/Output"), for Properties.
    selected: Option<(PathBuf, String)>,
    /// The open Rename window: job, output ("Container/Output", or the container's name when the
    /// flag is set) and the name as typed.
    rename: Option<(PathBuf, String, String, bool)>,
    /// The container picked on the right, by name.
    focus: Option<(PathBuf, String)>,
    /// The container whose card or outputs the pointer was over last frame.
    hot: Option<usize>,
    /// Each container's last run: job, container, when (seconds since the epoch) and whether it worked.
    runs: Vec<(PathBuf, String, u64, bool)>,
    /// The board's Gerber layer names (`F_Cu`), for (edit count, board).
    layers: Option<((u64, usize), Vec<String>)>,
    /// The parsed Export Set files, read again only after they change.
    jobs: Vec<OpenJob>,
}

/// The project's folder: beside its .ccprj (or the folder it was saved as).
pub(super) fn project_dir(path: Option<&Path>) -> Option<PathBuf> {
    path.map(|p| if p.is_dir() { p.to_path_buf() } else { p.parent().map(Path::to_path_buf).unwrap_or_default() })
}

/// The job file a template refusal names as already there, when that is why it refused.
fn refused_existing(error: &str) -> Option<PathBuf> {
    let path = Path::new(error.strip_suffix(" already exists and differs from the template: rename or delete it first")?);
    path.is_file().then(|| path.to_path_buf())
}

/// The design check's result for the readiness strip: a failure keeps the message it gave.
fn check_result(result: Result<Value, String>) -> Value {
    result.unwrap_or_else(|e| json!({"error": e}))
}

/// The .ccoutjob files in the project's folder, sorted by name.
pub(super) fn list(dir: Option<&Path>) -> Vec<PathBuf> {
    // Panels ask every frame: read the folder again only when its modification time changes
    // (adding, removing or renaming a file changes it).
    type Listing = Option<(PathBuf, std::time::SystemTime, Vec<PathBuf>)>;
    static LAST: Mutex<Listing> = Mutex::new(None);
    let Some(d) = dir else { return vec![] };
    let stamp = std::fs::metadata(d).and_then(|m| m.modified()).ok();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(t), Some((p, at, files))) = (stamp, last.as_ref())
        && p == d
        && *at == t
    {
        return files.clone();
    }
    let files = OutJob::files_in(d);
    *last = stamp.map(|t| (d.to_path_buf(), t, files.clone()));
    files
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

impl State {
    /// Whether the readiness strip is still being worked out.
    pub(super) fn checking(&self) -> bool {
        self.checking.is_some()
    }

    /// Drop what was worked out from the project as it was.
    pub(super) fn forget(&mut self) {
        (self.ready, self.checking, self.layers, self.done, self.jobs) = (None, None, None, None, vec![]);
    }

    /// The Export Set in `path`, read from disk again only when a command changed it or its
    /// modification time or length differs from when it was read. Outside changes are looked for
    /// at most [`POLL`] apart.
    fn job(&mut self, path: &Path) -> Result<OutJob, String> {
        let now = std::time::Instant::now();
        let Some(i) = self.jobs.iter().position(|o| o.path == path) else {
            let job = read_job(path);
            let stamp = stamp(path);
            self.jobs.push(OpenJob { path: path.to_path_buf(), stamp, checked: now, job, stale: false, #[cfg(test)] reads: 1 });
            return self.jobs.last().unwrap().job.clone();
        };
        let entry = &mut self.jobs[i];
        if !entry.stale {
            if now.duration_since(entry.checked) < POLL {
                return entry.job.clone();
            }
            if stamp(path) == entry.stamp {
                entry.checked = now;
                return entry.job.clone();
            }
        }
        let job = read_job(path);
        entry.stamp = stamp(path);
        entry.checked = now;
        entry.job = job;
        entry.stale = false;
        #[cfg(test)]
        {
            entry.reads += 1;
        }
        entry.job.clone()
    }

    /// An Export Set file was changed by a command: read it again on the next look. When the path
    /// is not one of the open files every cached file is dropped, since any of them could be it.
    pub(super) fn jobs_changed(&mut self, path: Option<&Path>) {
        let found = path.is_some_and(|p| self.jobs.iter().any(|o| o.path == p));
        for o in &mut self.jobs {
            if !found || path.is_some_and(|p| p == o.path) {
                o.stale = true;
            }
        }
    }

    #[cfg(test)]
    fn reads(&self, path: &Path) -> usize {
        self.jobs.iter().find(|o| o.path == path).map_or(0, |o| o.reads)
    }

    pub(super) fn oj_path(&self, page: Page) -> Option<PathBuf> {
        self.open.get(page.output_job()?).cloned()
    }

    /// What the last run of `job` wrote.
    fn done_for(&self, job: &Path) -> Option<&Done> {
        self.done.as_ref().filter(|(p, _)| p == job).map(|(_, d)| d)
    }

    /// The document tabs of the open Export Sets in the project in `dir`; tabs of files that are gone
    /// or belong to another project close.
    pub(super) fn docs(&mut self, dir: Option<&Path>) -> Vec<(String, DocKind, Page)> {
        self.open.retain(|p| p.is_file() && p.parent() == dir);
        self.open.iter().enumerate().map(|(i, p)| (stem(p), DocKind::Schematic, Page::OutputJob(i))).collect()
    }
}

impl Shell {
    /// Open `job` in its own document tab (or show its tab if it is open).
    pub(super) fn open_outjob(&mut self, job: PathBuf) {
        let i = match self.oj.open.iter().position(|p| *p == job) {
            Some(i) => i,
            None => {
                self.oj.open.push(job);
                self.oj.open.len() - 1
            }
        };
        self.rebuild_docs();
        if let Some(d) = self.docs.iter().position(|d| d.page == Page::OutputJob(i)) {
            self.active = d;
            self.home.active = false;
            self.tool = super::tools::Tool::Select;
        }
    }

    /// Dev hook (`outjob:<file>|<Container/Output>`): open the job and, when an output is named, its Configure window.
    pub(super) fn dev_outjob(&mut self, spec: &str) {
        let (file, output) = spec.split_once('|').map_or((spec, None), |(f, o)| (f, Some(o)));
        let path = PathBuf::from(file.trim());
        self.open_outjob(path.clone());
        let Some(output) = output.map(str::trim) else { return };
        let Some(job) = self.oj.job(&path).ok() else { return };
        let found = job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| (c, o))).find(|(c, o)| format!("{}/{}", c.name, o.name) == output);
        if let Some((_, o)) = found {
            let settings = serde_json::to_value(&o.kind).ok().map(|v| v["settings"].clone()).unwrap_or(Value::Null);
            let title = format!("{}: {}", o.name, kind_title(&o.kind));
            self.oj.config = Some(Config { job: path, output: output.into(), title, fields: fields(o.kind.id(), &settings), large: false });
        }
    }

    /// Project > Export Sets: open the project's first Export Set file in its tab, or add the default set
    /// when there is none.
    pub(super) fn show_output_jobs(&mut self) {
        match list(project_dir(self.session.path.as_deref()).as_deref()).into_iter().next() {
            Some(f) => self.open_outjob(f),
            None => self.new_outjob(),
        }
    }

    /// Export Set from Template (`template.<kind>.<name>`): add the set, or for Custom ask its name.
    pub(super) fn oj_template(&mut self, kind: &str, name: &str, board: usize) {
        if name == "custom" {
            self.oj_add(Pending::Custom);
        } else {
            self.oj_add(Pending::Template { kind: kind.to_string(), name: name.to_string(), board });
        }
    }

    /// File > New > Export Set: write the default set (fabrication zip, assembly, documentation)
    /// as `<project>.ccoutjob` beside the project, numbered if that name is taken, and open it.
    pub(super) fn new_outjob(&mut self) {
        self.oj_add(Pending::Default);
    }

    /// Add an export set, asking to save the project first when it has no file yet.
    fn oj_add(&mut self, job: Pending) {
        if project_dir(self.session.path.as_deref()).is_none() {
            self.oj.pending = Some(job);
            self.confirm(Confirm {
                title: "Save the Project First?",
                text: "An export set is a file in the project's folder.".into(),
                yes: "Save",
                run: (SAVE_FIRST, json!({})),
                reload: None,
                other: None,
                then: None,
            });
            return;
        }
        self.oj_make(job);
    }

    /// The Save of "Save the Project First?": save the project (asking where on its first save),
    /// then add the job only when that worked.
    pub(super) fn oj_save_then(&mut self) {
        let Some(job) = self.oj.pending.take() else { return };
        self.save_design(false, move |shell, saved| {
            if saved {
                shell.oj_make(job);
            }
        });
    }

    /// The question about saving was cancelled: nothing is waiting any more.
    pub(super) fn oj_cancel_pending(&mut self) {
        self.oj.pending = None;
    }

    /// Create the waiting job now that the project has a folder.
    fn oj_make(&mut self, job: Pending) {
        match job {
            Pending::Default => self.oj_write_default(),
            Pending::Template { kind, name, board } => self.oj_add_command("project.add_template", json!({"kind": kind, "name": name, "board": board})),
            Pending::Custom => self.oj.naming = Some("Custom".into()),
        }
    }

    /// Write the default job and open it, or say why in a popup too.
    fn oj_write_default(&mut self) {
        let Some(dir) = project_dir(self.session.path.as_deref()) else { return };
        match OutJob::create_default_in(&dir, &self.session.project.name) {
            Ok(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.open_outjob(path);
                self.messages.push(format!("{name} added to the project: press Generate All to write the files to Project Outputs"));
            }
            Err(e) => {
                let text = format!("could not write the Export Set in {}: {e}", dir.display());
                self.messages.push(text.clone());
                self.oj_refused(text);
            }
        }
    }

    /// Run a command that adds an export set: open what it made, the existing set it would not
    /// overwrite, or say why in a popup and in Messages.
    fn oj_add_command(&mut self, command: &'static str, params: Value) {
        if let Some(v) = self.engine(command, params) {
            self.opened_template(&v);
        } else {
            let error = self.messages.last().cloned().unwrap_or_default();
            match refused_existing(&error) {
                Some(path) => self.open_outjob(path),
                None => self.oj_refused(error),
            }
        }
    }

    /// Show a refusal in the Confirm popup style, as well as in Messages.
    fn oj_refused(&mut self, text: String) {
        self.confirm(Confirm { title: "Could Not Add the Export Set", text, yes: "OK", run: ("", json!({})), reload: None, other: None, then: None });
    }

    pub(super) fn oj_name_window(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.oj.naming.clone() else { return };
        let t = solidcraft_theme::Tokens::get();
        let (mut ok, mut cancel) = (false, false);
        let shown = Popup { id: "outjob_custom", title: "Custom Export Set", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.label("Name");
                let mut field = egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY).show(ui);
                keep_focus(ui, &field.response);
                // The offered name is selected, so typing replaces it.
                if field.response.gained_focus() {
                    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(name.chars().count()));
                    field.state.cursor.set_char_range(Some(all));
                    field.state.store(ui.ctx(), field.response.id);
                }
                ui.label(RichText::new("A job for any fab: Gerbers, drill, BOM, pick and place and drawings. Change its outputs afterwards.").color(t.text_dim).size(t.font_small));
            }
            Part::Buttons => {
                ok |= main_button(ui, "Create", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        ok |= shown.enter;
        self.oj.naming = (!ok && !cancel && !shown.close).then(|| name.clone());
        if ok {
            self.oj_add_command("template.outjob.custom", json!({"name": name}));
        }
    }

    /// Fabrication Outputs > Gerber Setup / NC Drill Setup: the settings of that output in the project's
    /// Export Set (added when missing), in the same Configure window the Export Set document uses.
    pub(super) fn output_setup(&mut self, kind: &str) {
        let Some(r) = self.engine("outjob.setup", json!({"kind": kind})) else { return };
        let (Some(job), Some(output)) = (r["job"].as_str(), r["output"].as_str()) else { return };
        let title = if kind == "gerber" { "Gerber Setup" } else { "NC Drill Setup" }.to_string();
        self.oj.config = Some(Config { job: PathBuf::from(job), output: output.to_string(), title, fields: fields(kind, &r["settings"]), large: kind == "gerber" });
    }

    /// After File > New > Export Set from Template: open the set that was added.
    pub(super) fn opened_template(&mut self, result: &Value) {
        if let Some(job) = result["job"].as_str() {
            let dir = project_dir(self.session.path.as_deref()).unwrap_or_default();
            self.open_outjob(dir.join(job));
            self.messages.push(format!("  {job} is open: press Generate All to write the files to Project Outputs"));
        }
    }

    /// The Export Set file of the active tab, if it is one.
    fn oj_active(&self) -> Option<PathBuf> {
        let d = self.docs.get(self.active)?;
        self.oj.oj_path(d.page)
    }

    /// Whether the tab at `i` is an Export Set.
    pub(super) fn oj_is(&self, i: usize) -> bool {
        self.docs.get(i).is_some_and(|d| d.page.output_job().is_some())
    }

    /// Close the Export Set tab at `i`; the file stays in the project.
    pub(super) fn oj_close(&mut self, i: usize) {
        if let Some(k) = self.docs.get(i).and_then(|d| d.page.output_job()) {
            if k < self.oj.open.len() {
                self.oj.open.remove(k);
            }
            self.rebuild_docs();
        }
    }

    /// Run `job` (None: the default job) for the chosen board into the project's output folder
    /// (Preferences > Outputs); `only` names one container or output.
    pub(super) fn oj_run(&mut self, job: Option<&Path>, only: Option<&str>) {
        let board = self.oj.board.min(self.session.project.boards.len().saturating_sub(1));
        let mut params = json!({"board": board});
        if let Some(p) = &self.session.path {
            params["dir"] = json!(super::prefs::output_dir(p));
        }
        if let Some(p) = job {
            params["job"] = json!(p);
        }
        if let Some(o) = only {
            params["only"] = json!(o);
        }
        let (job, only) = (job.map(Path::to_path_buf), only.map(String::from));
        self.engine_job("outjob.run", params, move |shell, v| shell.oj_run_done(job.as_deref(), only.as_deref(), v));
    }

    fn oj_run_done(&mut self, job: Option<&Path>, only: Option<&str>, result: Option<Value>) {
        let (done, wrote) = match result {
            Some(v) => {
                let (files, warnings) = written(&v);
                let mut wrote: Vec<String> = vec![];
                for c in v["outputs"].as_array().into_iter().flatten().filter_map(|o| o["container"].as_str()) {
                    if !wrote.iter().any(|w| w == c) {
                        wrote.push(c.into());
                    }
                }
                (Done { files, warnings, error: None }, wrote)
            }
            None => {
                let e = self.messages.last().cloned().unwrap_or_default();
                (Done { error: Some(e), ..Done::default() }, vec![])
            }
        };
        // Each container's last run, for the badge on its card: the containers that wrote files
        // passed; on an error the one asked for (or, for the whole job, every one) failed.
        if let Some(job) = job {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let (names, ok): (Vec<String>, bool) = match &done.error {
                None => (wrote, true),
                Some(_) => match only {
                    Some(o) => (vec![o.split('/').next().unwrap_or(o).to_string()], false),
                    None => (self.oj.job(job).map(|j| j.containers.into_iter().map(|c| c.name).collect()).unwrap_or_default(), false),
                },
            };
            for n in names {
                self.oj.runs.retain(|r| !(r.0 == job && r.1 == n));
                self.oj.runs.push((job.to_path_buf(), n, now, ok));
            }
            self.oj.done = Some((job.to_path_buf(), done));
        } else {
            self.oj.done = None;
        }
    }

    /// Show the document of `kind` and `index` (a board or a sheet).
    fn oj_show_doc(&mut self, kind: DocKind, index: usize) {
        if let Some(d) = self.docs.iter().position(|d| d.kind == kind && d.page == Page::Design(index)) {
            self.active = d;
            self.home.active = false;
        }
    }

    /// The readiness strip for `board` built as `variant`, worked out again only after an edit. The check can take
    /// seconds, so it runs in the background and the strip is empty until it is done.
    fn oj_readiness(&mut self, ctx: &egui::Context, board: usize, jlc: bool, variant: &str) -> Vec<Ready> {
        let of: Checked = (self.session.edits, board, variant.to_string());
        let key = (of.clone(), jlc);
        if let Some(r) = self.oj.ready.as_ref().filter(|(k, _)| *k == key).map(|(_, r)| r.clone()) {
            return r;
        }
        if self.oj.checking.as_ref().is_none_or(|(at, _)| *at != of) {
            let mut copy = self.session.clone();
            let ask = json!({"board": board, "variant": variant});
            self.oj.checking = Some((of, Job::start("Check Design for Fabrication", ctx, move |_| check_result(copy.run("design.check", ask).map_err(|e| e.to_string())))));
        }
        let done = self.oj.checking.as_mut().and_then(|(_, job)| job.poll_done());
        let check = match done {
            Some(done) => {
                self.oj.checking = None;
                Some(check_result(done))
            }
            None => None,
        };
        let Some(check) = check else { return vec![] };
        let lcsc: Option<Vec<String>> = jlc.then(|| {
            let mut l: Vec<String> = self.session.project.boards.get(board).into_iter().flat_map(|b| b.components.iter()).filter(|c| !c.designator.starts_with("FID") && coppercraft_model::param(&c.params, "LCSC").unwrap_or("").trim().is_empty()).map(|c| c.designator.clone()).collect();
            l.sort();
            l
        });
        let r = readiness(&check, lcsc.as_deref());
        self.oj.ready = Some((key, r.clone()));
        r
    }

    /// Edit > Undo and Redo with an Export Set tab active: its own file's last change.
    pub(super) fn oj_undo(&mut self, redo: bool) {
        if let Some(path) = self.oj_active() {
            self.engine(if redo { "outjob.redo" } else { "outjob.undo" }, json!({"job": path}));
        }
    }

}

#[cfg(test)]
mod tests {
    use super::super::popout::fake;
    use super::*;

    /// Click `label` in the question that is open.
    fn pick(ctx: &egui::Context, s: &mut Shell, label: &str) {
        let frame = |s: &mut Shell, events| fake::pass(ctx, events, |ui| s.confirm_window(ui.ctx())).0;
        frame(s, vec![]);
        let text = frame(s, vec![]);
        let at = text.iter().find(|t| t.0 == label).expect("the button").1.center();
        for events in fake::click(at) {
            frame(s, events);
        }
    }

    #[test]
    fn outjobs_are_listed_from_the_project_folder_and_their_tabs_close_with_the_file() {
        let dir = std::env::temp_dir().join(format!("cc-outjob-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["B.ccoutjob", "A.ccoutjob", "Main.ccsch"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let files = list(project_dir(Some(&dir.join("P.ccprj"))).as_deref());
        let names: Vec<String> = files.iter().map(|p| stem(p)).collect();
        assert_eq!(names, ["A", "B"]);
        let mut st = State { open: vec![files[1].clone(), PathBuf::from("/elsewhere/C.ccoutjob")], ..State::default() };
        let tabs: Vec<(String, Page)> = st.docs(Some(&dir)).into_iter().map(|(n, _, page)| (n, page)).collect();
        assert_eq!(tabs, [("B".to_string(), Page::OutputJob(0))]);
        std::fs::remove_file(&files[1]).unwrap();
        assert!(st.docs(Some(&dir)).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn outputs_are_grouped_as_altium_groups_them_with_a_source_and_no_raw_ids() {
        let job = OutJob::default_fab("p");
        let by: Vec<(&str, &str)> = job.containers.iter().flat_map(|c| c.outputs.iter()).map(|o| (o.name.as_str(), o.kind.category())).collect();
        for (name, cat) in [("Gerber", "Fabrication"), ("Drill", "Fabrication"), ("Fab Drawing", "Fabrication"), ("Pick and Place", "Assembly"), ("Assembly Drawing", "Assembly"), ("Schematic", "Documentation"), ("Bill of Materials", "Report")] {
            assert!(by.contains(&(name, cat)), "{name} in {cat}: {by:?}");
        }
        for o in job.containers.iter().flat_map(|c| &c.outputs) {
            assert!(!kind_title(&o.kind).contains('_'), "{}", kind_title(&o.kind));
            assert!(CATEGORIES.contains(&o.kind.category()), "{}", o.name);
        }
        assert!(!Kind::SchematicPdf(Some(Default::default())).from_board() && Kind::Step.from_board());
        assert_eq!(Kind::Step.category(), "Export");
        assert!(add_choices("Export").any(|c| *c == ("STEP 3D Model", Some("step"))));
        let fab = &job.containers[0];
        assert_eq!(destination(fab, "Project Outputs", "LED Board", "LED", "", None), format!("Project Outputs/Fab/LED_Board-{}.zip", coppercraft_outjob::today()));
    }

    #[test]
    fn a_multi_board_project_shows_the_board_suffix_the_run_writes() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.session.run("project.new", json!({"name": "P"})).unwrap();
        s.session.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.session.run("pcb.board.add", json!({"name": "Rev B"})).unwrap();
        let suffix = coppercraft_outjob::board_suffix(&s.session.project, 0);
        assert_eq!(suffix.as_deref(), Some("Main"));
        let job = OutJob::default_fab("P");
        let fab = Container { folder: "Fab".into(), zip: false, ..job.containers[0].clone() };
        assert_eq!(destination(&fab, "Project Outputs", "P", "Main", "", suffix.as_deref()), "Project Outputs/Fab-Main/");
        let named = Container { folder: "Fab/{board}".into(), zip: false, ..job.containers[0].clone() };
        assert_eq!(destination(&named, "Project Outputs", "P", "Main", "", suffix.as_deref()), "Project Outputs/Fab/Main/");
    }

    #[test]
    fn a_release_offers_only_outputs_that_can_be_made() {
        let offered = || ["Fabrication", "Assembly", "Documentation", "Report", "Validation", "Export"].map(|c| add_choices(c).map(|c| c.1).collect::<Vec<_>>());
        let all = offered();
        assert_eq!(all.iter().flatten().filter(|k| k.is_none()).count(), 6);
        let _view = crate::shell::soon::release_view::set();
        let made = all.map(|c| c.into_iter().filter(Option::is_some).collect::<Vec<_>>());
        assert_eq!(offered(), made);
        assert!(made.iter().all(|c| !c.is_empty()));
    }

    #[test]
    fn a_variant_picker_that_names_none_says_which_is_built() {
        let mut job = OutJob::default_fab("p");
        let bom = |j: &OutJob| j.containers.iter().flat_map(|c| &c.outputs).find(|o| matches!(o.kind, Kind::Bom(_))).unwrap().clone();
        let o = bom(&job);
        assert_eq!(follows(&job, None, Some("Lite")), "[Current Variant] (Lite)");
        assert_eq!(follows(&job, Some(&o), None), "[Current Variant] (base design)");
        job.variant = Some("Full".into());
        assert_eq!(follows(&job, Some(&o), Some("Lite")), "[Job Variant] (Full)");
        assert_eq!(follows(&job, None, Some("Lite")), "[Current Variant] (Lite)", "what the choice would mean");
        job.variant = Some(String::new());
        assert_eq!(follows(&job, Some(&o), Some("Lite")), "[Job Variant] (base design)");
        assert_eq!(destination(&coppercraft_outjob::Container { folder: "{variant}".into(), ..job.containers[0].clone() }, "O", "p", "b", job.builds(None, Some("Lite")).unwrap_or(""), None), "O/.zip");
    }

    #[test]
    fn the_readiness_strip_names_what_stops_an_order() {
        let check = json!({"checks": [
            {"name": "drc", "count": 0, "details": []},
            {"name": "erc", "count": 2, "details": [{"message": "a"}, {"message": "b"}]},
            {"name": "unrouted", "count": 1, "details": ["GND"]},
            {"name": "mpn", "count": 0, "details": []},
        ]});
        let r = readiness(&check, Some(&["J1".to_string()]));
        let labels: Vec<(&str, bool)> = r.iter().map(|r| (r.label.as_str(), r.ok)).collect();
        assert_eq!(labels, [("DRC clean", true), ("2 ERC errors", false), ("1 connection unrouted", false), ("Every part has an MPN", true), ("1 part without an LCSC number: J1", false)]);
        assert_eq!(r[1].go, Go::Erc);
        assert_eq!(readiness(&check, None).len(), 4, "no LCSC check for a job that is not for JLCPCB");
    }

    #[test]
    fn a_failed_design_check_is_not_shown_as_all_checks_passing() {
        for why in ["embedded board `Main` is not a board of this project", "board `Main` has 2 copper layers and the panel `Panel` has 4 copper layers"] {
            let r = readiness(&json!({"error": why}), None);
            assert_eq!(r.len(), 1, "{why}");
            assert!(!r[0].ok, "{why}");
            assert_eq!(r[0].go, Go::Check);
            assert!(r[0].label.contains(why), "{}", r[0].label);
            assert!(r[0].label.contains("Fix the project"), "{}", r[0].label);
        }
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let of: Checked = (s.session.edits, 0, String::new());
        let (worker, job) = Job::pair("Check Design for Fabrication", &ctx);
        worker.finish(check_result(Err("embedded board `Main` is not a board of this project".into())));
        s.oj.checking = Some((of, job));
        let r = s.oj_readiness(&ctx, 0, false, "");
        assert_eq!(r.len(), 1);
        assert!(!r[0].ok);
        assert!(r[0].label.contains("embedded board `Main`"), "{}", r[0].label);
    }

    #[test]
    fn results_list_each_file_once_and_a_zip_as_one_file() {
        let v = json!({"outputs": [
            {"container": "Fab", "output": "Gerber", "path": "/p/Project Outputs/Fab/x.zip", "files": ["a.gtl", "a.gbl"]},
            {"container": "Fab", "output": "Drill", "path": "/p/Project Outputs/Fab/x.zip", "files": ["a.drl"]},
            {"container": "Asm", "output": "BOM", "path": "/p/Project Outputs/Asm", "files": ["bom.csv"]},
        ], "warnings": ["J1 has no LCSC number", "J1 has no LCSC number"]});
        let (files, warnings) = written(&v);
        assert_eq!(files, [(PathBuf::from("/p/Project Outputs/Fab/x.zip"), 3), (PathBuf::from("/p/Project Outputs/Asm/bom.csv"), 0)]);
        assert_eq!(warnings, ["J1 has no LCSC number"]);
    }

    #[test]
    fn configure_edits_only_the_settings_that_changed() {
        let settings = json!({"units": "mm", "jlcpcb": true, "file": "", "columns": ["Designator", "Mid X"], "mask_expansion_mm": 0.05, "mechanical": null});
        let mut f = fields("bom", &settings);
        assert!(changed(&f).is_empty(), "{:?}", changed(&f));
        assert_eq!(setting_label("mask_expansion_mm"), "Mask expansion (mm)");
        for (k, field, _) in f.iter_mut() {
            match (k.as_str(), field) {
                ("units", Field::Choice(s, c)) => {
                    assert_eq!(*c, ["mm", "mil"]);
                    *s = "mil".into();
                }
                ("columns", Field::Words(s)) => *s = "Designator, Layer".into(),
                _ => {}
            }
        }
        let c = changed(&f);
        assert_eq!(Value::Object(c), json!({"units": "mil", "columns": ["Designator", "Layer"]}));
    }

    /// An unsaved project asks to save first, from the File menu and the Projects panel alike.
    #[test]
    fn an_unsaved_project_asks_to_save_before_adding_an_output_job() {
        let ctx = fake::context();
        for command in ["app.new.output_job_file", "project.add_new_to_project.output_job_file"] {
            let mut s = Shell::new(&ctx, None);
            s.dispatch(command);
            assert_eq!(s.asking(), Some("Save the Project First?"), "{command}");
            assert!(s.oj.pending.is_some(), "{command}");
            assert!(!s.job_running() && s.session.path.is_none(), "{command}");
            assert!(s.docs.iter().all(|d| d.page.output_job().is_none()), "{command}");
        }
    }

    /// After Save As saves the project, the job is written beside it and its tab is open.
    #[test]
    fn saving_first_adds_the_output_job_and_opens_its_tab() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("template.outjob.pcbway");
        assert_eq!(s.asking(), Some("Save the Project First?"));
        pick(&ctx, &mut s, "Save");
        assert_eq!(s.asking(), None);
        assert!(s.session.path.is_some(), "the project was saved");
        let dir = project_dir(s.session.path.as_deref()).expect("the project folder");
        let job = dir.join("PCBWay.ccoutjob");
        assert!(job.is_file(), "{}", job.display());
        assert_eq!(s.oj_active(), Some(job), "the job's tab is active");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A job the template would not overwrite is opened instead, and its content is kept.
    #[test]
    fn an_existing_job_is_opened_unchanged_when_the_template_would_refuse() {
        let ctx = fake::context();
        let dir = std::env::temp_dir().join(format!("cc-outjob-existing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Shell::new(&ctx, None);
        s.engine_now("project.save", json!({"path": dir.join("P.ccprj")})).unwrap();
        let dir = project_dir(s.session.path.as_deref()).expect("the project folder");
        let job = dir.join("PCBWay.ccoutjob");
        let content = "the job I edited\n";
        std::fs::write(&job, content).unwrap();
        s.dispatch("template.outjob.pcbway");
        assert_eq!(s.asking(), None, "an existing job is opened, not refused in a popup");
        assert_eq!(s.oj_active(), Some(job.clone()));
        assert_eq!(std::fs::read_to_string(&job).unwrap(), content);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Export Set page reads its file once until a command, undo, redo or an outside write
    /// changes it, and then shows what the file now says.
    #[test]
    fn the_page_reads_its_file_again_only_after_it_changes() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-outjob-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        s.engine_now("project.save", json!({"path": dir.join("P.ccprj")})).unwrap();
        let dir = project_dir(s.session.path.as_deref()).expect("the project folder");
        let job = dir.join("P.ccoutjob");
        std::fs::write(&job, OutJob::default_fab("P").to_text()).unwrap();
        s.open_outjob(job.clone());
        let shown = |s: &mut Shell| {
            crate::shell::bom_tests::painted(&ctx, egui::vec2(1280.0, 800.0), |ui| {
                s.oj_canvas(ui);
            }).into_iter().map(|t| t.0).collect::<Vec<_>>()
        };
        let texts = shown(&mut s);
        assert!(texts.iter().any(|t| t.contains("Gerber")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 1);
        shown(&mut s);
        assert_eq!(s.oj.reads(&job), 1, "the same unchanged file was read again");

        s.engine("outjob.output.rename", json!({"job": &job, "output": "Fabrication/Gerber", "name": "Cache Test Gerber"}));
        let texts = shown(&mut s);
        assert!(texts.iter().any(|t| t.contains("Cache Test Gerber")), "an edit was not shown: {texts:?}");
        assert_eq!(s.oj.reads(&job), 2);

        s.dispatch("edit.undo");
        let texts = shown(&mut s);
        assert!(!texts.iter().any(|t| t.contains("Cache Test Gerber")), "an undo was not shown: {texts:?}");
        assert_eq!(s.oj.reads(&job), 3);

        s.dispatch("edit.redo");
        let texts = shown(&mut s);
        assert!(texts.iter().any(|t| t.contains("Cache Test Gerber")), "a redo was not shown: {texts:?}");
        assert_eq!(s.oj.reads(&job), 4);

        std::thread::sleep(super::POLL + std::time::Duration::from_millis(20));
        let mut changed = OutJob::parse(&std::fs::read_to_string(&job).unwrap()).unwrap();
        changed.name = "Outside Written".into();
        std::fs::write(&job, changed.to_text()).unwrap();
        let texts = shown(&mut s);
        assert!(texts.iter().any(|t| t.contains("Outside Written")), "an outside write was not shown: {texts:?}");
        assert_eq!(s.oj.reads(&job), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Cancel leaves nothing waiting to be added.
    #[test]
    fn cancel_leaves_no_pending_output_job() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("project.add_new_to_project.output_job_file");
        assert_eq!(s.asking(), Some("Save the Project First?"));
        pick(&ctx, &mut s, "Cancel");
        assert_eq!(s.asking(), None);
        assert!(s.oj.pending.is_none());
        assert!(s.session.path.is_none());
        assert!(s.docs.iter().all(|d| d.page.output_job().is_none()));
    }

    fn outjob_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-outjob-once-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shell_with_job(ctx: &egui::Context, tag: &str, file: &str, text: &str) -> (Shell, PathBuf) {
        let dir = outjob_test_dir(tag);
        let mut s = Shell::new(ctx, None);
        s.engine_now("project.save", json!({"path": dir.join("P.ccprj")})).unwrap();
        let dir = project_dir(s.session.path.as_deref()).expect("the project folder");
        let job = dir.join(file);
        std::fs::write(&job, text).unwrap();
        s.open_outjob(job.clone());
        (s, job)
    }

    fn canvas_texts(ctx: &egui::Context, s: &mut Shell) -> Vec<String> {
        crate::shell::bom_tests::painted(ctx, egui::vec2(1280.0, 800.0), |ui| {
            s.oj_canvas(ui);
        }).into_iter().map(|t| t.0).collect()
    }

    fn props_texts(ctx: &egui::Context, s: &mut Shell) -> Vec<String> {
        crate::shell::bom_tests::painted(ctx, egui::vec2(1280.0, 800.0), |ui| {
            s.oj_props(ui);
        }).into_iter().map(|t| t.0).collect()
    }

    #[test]
    fn a_bad_or_missing_export_set_is_read_once_and_read_again_when_fixed() {
        let ctx = egui::Context::default();
        let (mut s, job) = shell_with_job(&ctx, "bad", "P.ccoutjob", "not an export set\n");
        let texts = canvas_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t.contains("could not be read")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 1);
        canvas_texts(&ctx, &mut s);
        assert_eq!(s.oj.reads(&job), 1, "the unchanged bad file was read again");

        std::thread::sleep(POLL + std::time::Duration::from_millis(20));
        std::fs::write(&job, OutJob::default_fab("P").to_text()).unwrap();
        let texts = canvas_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t.contains("Gerber")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 2);

        std::thread::sleep(POLL + std::time::Duration::from_millis(20));
        std::fs::write(&job, "{\"format\": \"wrong\"}\n").unwrap();
        let texts = canvas_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t.contains("could not be read")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 3);

        std::thread::sleep(POLL + std::time::Duration::from_millis(20));
        std::fs::remove_file(&job).unwrap();
        let texts = canvas_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t.contains("could not be read")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 4);

        std::thread::sleep(POLL + std::time::Duration::from_millis(20));
        std::fs::write(&job, OutJob::default_fab("P").to_text()).unwrap();
        let texts = canvas_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t.contains("Gerber")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 5);
        let _ = std::fs::remove_dir_all(job.parent().unwrap());
    }

    #[test]
    fn the_properties_panel_uses_the_same_cached_file() {
        let ctx = egui::Context::default();
        let (mut s, job) = shell_with_job(&ctx, "props", "P.ccoutjob", &OutJob::default_fab("P").to_text());
        let texts = canvas_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t.contains("Gerber")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 1);

        s.oj.selected = Some((job.clone(), "Fabrication/Gerber".into()));
        let texts = props_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t == "Gerber"), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 1);

        s.engine("outjob.output.rename", json!({"job": &job, "output": "Fabrication/Gerber", "name": "Props Renamed"}));
        s.oj.selected = Some((job.clone(), "Fabrication/Props Renamed".into()));
        let texts = props_texts(&ctx, &mut s);
        assert!(texts.iter().any(|t| t == "Props Renamed"), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 2);
        let _ = std::fs::remove_dir_all(job.parent().unwrap());
    }

    #[test]
    fn editing_one_export_set_leaves_another_read_cached() {
        let ctx = egui::Context::default();
        let dir = outjob_test_dir("two");
        let mut s = Shell::new(&ctx, None);
        s.engine_now("project.save", json!({"path": dir.join("P.ccprj")})).unwrap();
        let dir = project_dir(s.session.path.as_deref()).expect("the project folder");
        let a = dir.join("A.ccoutjob");
        let b = dir.join("B.ccoutjob");
        let mut ja = OutJob::default_fab("P");
        ja.name = "Alpha Job".into();
        let mut jb = OutJob::default_fab("P");
        jb.name = "Beta Job".into();
        std::fs::write(&a, ja.to_text()).unwrap();
        std::fs::write(&b, jb.to_text()).unwrap();

        s.open_outjob(a.clone());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Alpha Job")));
        s.open_outjob(b.clone());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Beta Job")));
        assert_eq!((s.oj.reads(&a), s.oj.reads(&b)), (1, 1));

        s.engine("outjob.output.rename", json!({"job": "B.ccoutjob", "output": "Fabrication/Gerber", "name": "Beta Gerber"}));
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Beta Gerber")));
        assert_eq!((s.oj.reads(&a), s.oj.reads(&b)), (1, 2));

        s.open_outjob(a.clone());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Alpha Job")));
        assert_eq!((s.oj.reads(&a), s.oj.reads(&b)), (1, 2));

        s.engine("outjob.output.rename", json!({"job": &a, "output": "Fabrication/Gerber", "name": "Alpha Gerber"}));
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Alpha Gerber")));
        assert_eq!((s.oj.reads(&a), s.oj.reads(&b)), (2, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adding_an_output_job_does_not_file_its_message_under_the_last_check() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-outjob-message-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        s.engine_now("project.save", json!({"path": dir.join("P.ccprj")})).unwrap();
        let m = s.messages.note(crate::shell::msgs::Sev::Info, crate::shell::msgs::Kind::Drc, "", "DRC passed".into());
        m.source = "Design Rule Check".into();
        m.doc = "Main.ccpcb".into();
        s.new_outjob();
        let last = s.messages.items.last().expect("the confirmation");
        assert!(last.text.contains("added to the project"), "{}", last.text);
        assert_eq!(last.kind, crate::shell::msgs::Kind::General, "not a DRC row");
        assert_ne!(last.source, "Design Rule Check");
        assert_ne!(last.doc, "Main.ccpcb");
        s.messages.check_again("Design Rule Check", Some("Main.ccpcb"));
        assert!(s.messages.items.iter().any(|m| m.text.contains("added to the project")), "a later DRC run keeps it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refused_edit_or_undo_does_not_read_the_file_again() {
        let ctx = egui::Context::default();
        let (mut s, job) = shell_with_job(&ctx, "refused", "P.ccoutjob", &OutJob::default_fab("P").to_text());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Gerber")));
        assert_eq!(s.oj.reads(&job), 1);

        assert!(s.engine("outjob.output.rename", json!({"job": &job, "output": "Fabrication/Nope", "name": "X"})).is_none());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Gerber")));
        assert_eq!(s.oj.reads(&job), 1, "a refused edit read the file again");

        s.dispatch("edit.undo");
        assert!(s.messages.last().is_some_and(|m| m.contains("nothing to undo")), "{:?}", s.messages.last());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Gerber")));
        assert_eq!(s.oj.reads(&job), 1, "a refused undo read the file again");
        let _ = std::fs::remove_dir_all(job.parent().unwrap());
    }

    #[test]
    fn an_undo_refused_after_an_outside_write_does_not_read_the_file_again() {
        let ctx = egui::Context::default();
        let (mut s, job) = shell_with_job(&ctx, "undo-outside", "P.ccoutjob", &OutJob::default_fab("P").to_text());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Gerber")));
        assert_eq!(s.oj.reads(&job), 1);

        s.engine("outjob.output.rename", json!({"job": &job, "output": "Fabrication/Gerber", "name": "Edited Gerber"}));
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Edited Gerber")));
        assert_eq!(s.oj.reads(&job), 2);

        std::thread::sleep(POLL + std::time::Duration::from_millis(20));
        let mut changed = OutJob::parse(&std::fs::read_to_string(&job).unwrap()).unwrap();
        changed.name = "Outside After Edit".into();
        std::fs::write(&job, changed.to_text()).unwrap();
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Outside After Edit")));
        assert_eq!(s.oj.reads(&job), 3);

        s.dispatch("edit.undo");
        assert!(s.messages.last().is_some_and(|m| m.contains("changed outside")), "{:?}", s.messages.last());
        assert!(canvas_texts(&ctx, &mut s).iter().any(|t| t.contains("Outside After Edit")));
        assert_eq!(s.oj.reads(&job), 3, "a refused undo read the file again");
        let _ = std::fs::remove_dir_all(job.parent().unwrap());
    }

    #[test]
    fn cancelling_a_rename_leaves_the_file_and_its_cached_read_alone() {
        let ctx = fake::context();
        let original = OutJob::default_fab("P").to_text();
        let (mut s, job) = shell_with_job(&ctx, "cancel-rename", "P.ccoutjob", &original);
        let texts = crate::shell::bom_tests::painted(&ctx, egui::vec2(1600.0, 1000.0), |ui| {
            s.oj_canvas(ui);
        }).into_iter().map(|t| t.0).collect::<Vec<_>>();
        assert!(texts.iter().any(|t| t.contains("Gerber")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 1);

        s.oj.rename = Some((job.clone(), "Fabrication/Gerber".into(), "Cancelled Gerber".into(), false));
        let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.oj_rename_window(ui.ctx())).0;
        frame(&mut s, vec![]);
        let text = frame(&mut s, vec![]);
        let at = text.iter().find(|t| t.0 == "Cancel").expect("the Cancel button").1.center();
        for events in fake::click(at) {
            frame(&mut s, events);
        }
        assert!(s.oj.rename.is_none());
        assert_eq!(std::fs::read_to_string(&job).unwrap(), original);
        let texts = crate::shell::bom_tests::painted(&ctx, egui::vec2(1600.0, 1000.0), |ui| {
            s.oj_canvas(ui);
        }).into_iter().map(|t| t.0).collect::<Vec<_>>();
        assert!(texts.iter().any(|t| t.contains("Gerber")) && !texts.iter().any(|t| t.contains("Cancelled Gerber")), "{texts:?}");
        assert_eq!(s.oj.reads(&job), 1);
        let _ = std::fs::remove_dir_all(job.parent().unwrap());
    }

    #[test]
    fn run_results_belong_to_the_job_that_wrote_them() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let (a, b) = (PathBuf::from("/p/A.ccoutjob"), PathBuf::from("/p/B.ccoutjob"));
        s.oj_run_done(Some(&a), None, Some(json!({"outputs": []})));
        assert!(s.oj.done_for(&a).is_some());
        assert!(s.oj.done_for(&b).is_none(), "another job does not show the first job's results");
        s.oj_run_done(Some(&b), None, None);
        assert!(s.oj.done_for(&a).is_none(), "the new run replaces the old one");
        assert!(s.oj.done_for(&b).is_some());
        s.oj.forget();
        assert!(s.oj.done_for(&b).is_none(), "another project clears the old results");
    }
}
