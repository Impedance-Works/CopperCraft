//! Design > Update PCB Document: the Review Changes window. It lists what
//! `pcb.update_from_schematic` would change (the command's own `preview`), by kind of change and
//! each with a tick, and runs the command without the unticked ones, as one step to undo. Design >
//! Update Schematics in Project uses the same window the other way, with `sch.update_from_pcb`, and
//! so do the commands that update placed parts from a library (update_symbols.rs).

mod list;
mod report;
#[cfg(test)]
mod tests;
pub(super) mod view;

pub(super) use list::Line;
use super::update_symbols::{self, LibraryUpdate};
use super::{Fit, Shell, fp_choose};
use coppercraft_engine::Session;
use coppercraft_engine::commands::eco::Change;
use coppercraft_model::file::DocNames;
use list::{List, Show};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Eco {
    pub open: bool,
    board: usize,
    /// Board to schematic (back annotation) rather than schematic to board.
    back: bool,
    /// Placed parts from their library, not schematic to board or back.
    pub(super) library: Option<LibraryUpdate>,
    pub(super) list: List,
    notes: Vec<Note>,
    /// Why the update cannot run, in the engine's words.
    error: Option<String>,
    pub(super) done: bool,
    /// What the update goes from and to, for the title.
    subtitle: String,
    show: Show,
    name: String,
    /// The design the list was made from.
    seen: Seen,
    /// The design a refresh was last started for, so a cancelled one does not start again at once.
    tried: Seen,
}

/// Edits, undos and projects opened, as the session counts them.
type Seen = (u64, u64, u64);

fn seen(s: &Session) -> Seen {
    (s.edits, s.project_generation(), s.project_replacement())
}

/// A warning, with what helps.
#[derive(Clone, Default, Debug)]
struct Note {
    /// The start of the line, in bold.
    head: String,
    rest: String,
    fix: Option<Fix>,
}

impl Note {
    fn new(rest: impl Into<String>) -> Self {
        Self { rest: rest.into(), ..Self::default() }
    }

    fn text(&self) -> String {
        format!("{}{}", self.head, self.rest)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Fix {
    ChooseFootprint(String),
    ShowPart(String),
}

/// What the user pressed.
#[derive(Default)]
struct Act {
    close: bool,
    execute: bool,
    validate: bool,
    report: bool,
    history: bool,
    annotate: bool,
    fix: Option<Fix>,
}

/// The command's `warnings`, and a line for each part it cannot put on the board.
fn notes(s: &Session, board: usize, r: &Value) -> Vec<Note> {
    let list = |k: &str| r[k].as_array().into_iter().flatten().filter_map(Value::as_str);
    let on_board: HashSet<&str> = s.project.boards.get(board).into_iter().flat_map(|b| &b.components).map(|c| c.designator.as_str()).collect();
    let drawn: HashSet<&str> = s.project.sch_components().map(|(_, c)| c.designator.as_str()).collect();
    let missing = list("no_footprint").filter(|d| !on_board.contains(d)).map(|d| {
        // One channel of a repeated sheet (NT1.2) is drawn as NT1.
        let part = if drawn.contains(d) { d } else { d.split('.').next().unwrap_or(d) };
        Note { head: format!("{d} has no footprint"), rest: ", so it will not go on the board.".into(), fix: Some(Fix::ChooseFootprint(part.into())) }
    });
    let warnings = list("warnings").map(|w| {
        let part = w.split(|c: char| !c.is_alphanumeric() && !"._-".contains(c)).map(|t| t.trim_end_matches('.')).find(|t| on_board.contains(t) || drawn.contains(t));
        Note { fix: part.map(|d| Fix::ShowPart(d.into())), ..Note::new(w) }
    });
    missing.chain(warnings).collect()
}

/// Ask for a CSV or text file and write a list in it; `text` is told whether plain text was asked
/// for. Returns what to tell the user, or nothing when they cancelled.
pub(super) fn save_list(title: &str, name: &str, text: impl FnOnce(bool) -> String) -> Option<String> {
    let path = super::dialog::FileDialog::new().set_title(title).add_filter("CSV", &["csv"]).add_filter("Text", &["txt"]).set_file_name(name).save_file()?;
    let plain = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
    Some(match std::fs::write(&path, text(plain)) {
        Ok(()) => format!("{title}: wrote {}", path.display()),
        Err(e) => format!("{title}: could not write {}: {e} (pick a folder you can write to)", path.display()),
    })
}

fn update_id(back: bool) -> &'static str {
    if back { "sch.update_from_pcb" } else { "pcb.update_from_schematic" }
}

/// The update's own list, without `leave_out` when it is given. Changes nothing in `s`.
fn preview(s: &Session, board: usize, back: bool, leave_out: Option<&[String]>) -> Result<(Vec<Change>, Value), String> {
    let mut copy = coppercraft_engine::session_with(s.project.clone());
    copy.library = s.library.clone();
    let r = copy.run(update_id(back), json!({"board": board, "preview": true, "leave_out": leave_out})).map_err(|e| e.to_string())?;
    let changes = serde_json::from_value(r["changes"].clone()).map_err(|e| e.to_string())?;
    Ok((changes, r))
}

/// What Validate Changes found: the list as it is now, and the changes that can be made.
struct Checked {
    changes: Vec<Change>,
    result: Value,
    good: HashSet<String>,
}

/// Make the list again, then try it on a copy without `off` and without what cannot be made.
fn check(s: &Session, board: usize, back: bool, off: &[String]) -> Result<Checked, String> {
    let (changes, result) = preview(s, board, back, None)?;
    let left: Vec<String> = changes.iter().filter(|c| c.problem.is_some() || off.contains(&c.id)).map(|c| c.id.clone()).collect();
    let (made, _) = preview(s, board, back, Some(&left))?;
    Ok(Checked { changes, result, good: made.into_iter().map(|c| c.id).collect() })
}

impl Eco {
    /// Tick or untick rows, and the parts of a library update they stand for.
    pub(super) fn set(&mut self, rows: &[usize], on: bool) {
        self.list.set(rows, on);
        for (i, t) in self.library.iter_mut().flat_map(|l| &mut l.targets).enumerate() {
            t.on = self.list.is_target_on(i);
        }
    }

    /// Whether Execute Changes is live: something is ticked, and nothing ticked has a problem.
    fn can_execute(&self) -> bool {
        self.can_validate() && self.error.is_none() && self.list.problems().next().is_none() && self.library.as_ref().is_none_or(LibraryUpdate::ready)
    }

    fn can_validate(&self) -> bool {
        !self.done && (self.error.is_some() || self.list.ticked().next().is_some())
    }

    /// The footer's line: the part in colour (true for good), and the rest.
    fn status(&self) -> (Option<bool>, String, String) {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        if self.done {
            let n = self.list.rows.iter().filter(|r| r.done).count();
            let parts = self.list.rows.iter().any(|r| r.done && r.line.action == "Add Component");
            let rest = if parts { " New parts wait to the right of the board." } else { " One Undo takes them all back." };
            return (Some(true), format!("{n} change{} made.", s(n)), rest.into());
        }
        if self.error.is_some() || self.list.rows.is_empty() {
            return (None, String::new(), String::new());
        }
        let bad: Vec<&list::Row> = self.list.problems().collect();
        if let Some(first) = bad.first() {
            let (it, them) = if bad.len() == 1 { ("it", first.line.object.as_str()) } else { ("them", "them") };
            return (Some(false), format!("{} problem{}.", bad.len(), s(bad.len())), format!(" Fix {it}, or untick {them} to go on without {it}."));
        }
        let (n, checked) = (self.list.ticked().count(), self.list.ticked().filter(|r| r.checked).count());
        let off = match self.list.rows.len() - n {
            0 => String::new(),
            1 => " 1 is turned off.".into(),
            off => format!(" {off} are turned off."),
        };
        match checked {
            _ if n == 0 => (None, String::new(), "Every change is turned off.".into()),
            0 => (None, String::new(), format!("{n} change{}, not checked yet.{off}", s(n))),
            c if c == n => (Some(true), format!("{n} change{} checked.", s(n)), off),
            c => (None, String::new(), format!("{c} of {n} changes checked.{off}")),
        }
    }
}

impl Shell {
    /// Open the change order for `board`, filled with a fresh preview.
    pub(super) fn open_eco(&mut self, board: usize) {
        self.open_eco_dir(board, false);
    }

    /// The change order from the board back to the schematic.
    pub(super) fn open_eco_back(&mut self, board: usize) {
        self.open_eco_dir(board, true);
    }

    fn open_eco_dir(&mut self, board: usize, back: bool) {
        if self.session.project.boards.get(board).is_none() {
            self.messages.push("there is no PCB in this project yet: add one with File > New > PCB first".into());
            return;
        }
        self.eco_preview(board, back, move |shell, found| {
            shell.eco = Eco { open: true, board, back, ..Eco::default() };
            shell.eco_take(found.map(|(changes, result)| Checked { changes, result, good: HashSet::new() }));
        });
    }

    /// Work out what the update would change, off the window's thread: it is the whole update, on a copy.
    fn eco_preview(&mut self, board: usize, back: bool, then: impl FnOnce(&mut Shell, Result<(Vec<Change>, Value), String>) + 'static) {
        let session = self.session.clone();
        self.run_job("Comparing Schematic and Board", true, move |worker| worker.watch(|| preview(&session, board, back, None)), move |shell, found| then(shell, found.and_then(|p| p)));
    }

    /// Show what a preview or a check found, keeping the ticks and folds of the list before.
    fn eco_take(&mut self, found: Result<Checked, String>) {
        let names = self.pn_names();
        let file = |path: Option<&String>| path.map(|p| p.rsplit('/').next().unwrap_or(p).to_string()).unwrap_or_default();
        let board = file(names.boards.get(self.eco.board));
        let sheets = self.eco_sheets(&names);
        let e = &mut self.eco;
        e.seen = seen(&self.session);
        e.tried = e.seen;
        e.subtitle = if e.back { format!("{board} to Schematic") } else { format!("Schematic to {board}") };
        let Checked { changes, result, good } = match found {
            Ok(found) => found,
            Err(why) => {
                e.error = Some(why);
                return;
            }
        };
        let back = e.back;
        let mut list = List::design(changes, |c| if back { sheets(part_of(&c.object)) } else { board.clone() });
        list.keep(&e.list);
        for r in &mut list.rows {
            r.checked = r.on && good.contains(&r.id);
        }
        (e.list, e.notes, e.error) = (list, notes(&self.session, e.board, &result), None);
    }

    /// The file of the sheet each part is drawn on.
    fn eco_sheets(&self, names: &DocNames) -> impl Fn(&str) -> String + use<> {
        let at: HashMap<u64, usize> = self.session.project.sheets.iter().enumerate().map(|(i, s)| (s.id.0, i)).collect();
        let of: HashMap<String, String> = self.session.project.sch_components().filter_map(|(s, c)| {
            let path = names.sheets.get(*at.get(&s.id.0)?)?;
            Some((c.designator.clone(), path.rsplit('/').next().unwrap_or(path).to_string()))
        }).collect();
        move |d| of.get(d).cloned().unwrap_or_default()
    }

    /// The change order for placed parts and their library, from `update_symbols::preview`.
    pub(super) fn eco_show_library(&mut self, found: update_symbols::Found) {
        let now = seen(&self.session);
        self.eco = Eco { open: true, subtitle: "Libraries to Schematic".into(), seen: now, tried: now, ..Eco::default() };
        match found {
            Ok((lines, notes, library)) => self.eco_take_library(lines, notes, library),
            Err(e) => self.eco.error = Some(e),
        }
    }

    fn eco_take_library(&mut self, lines: Vec<Line>, notes: Vec<String>, library: LibraryUpdate) {
        let names = self.pn_names();
        let sheets = self.eco_sheets(&names);
        let rows = lines.into_iter().zip(&library.of).map(|(line, &of)| {
            let target = &library.targets[of];
            let board_line = line.action.starts_with("Change Pad") || matches!(line.action.as_str(), "Update Footprint" | "Remove Pad" | "Add Pad" | "Change Footprint");
            let document = match target.placed.first() {
                Some((board, _)) if board_line => names.boards.get(*board).cloned().unwrap_or_default(),
                _ => sheets(target.name.split(' ').next().unwrap_or_default()),
            };
            (line, document, of, target.name.clone())
        }).collect();
        let mut list = List::library(rows);
        list.keep(&self.eco.list);
        if matches!(&library.job, update_symbols::Job::Footprints { .. })
            || matches!(&library.job, update_symbols::Job::Saved { placed, .. } if !placed.is_empty())
        {
            self.eco.subtitle = "Libraries to PCB".into();
        }
        let e = &mut self.eco;
        (e.list, e.notes, e.library, e.error, e.seen) = (list, notes.into_iter().map(Note::new).collect(), Some(library), None, seen(&self.session));
        e.tried = e.seen;
        e.set(&[], true);
    }

    /// Draw the window and act on its buttons.
    pub(super) fn eco_window(&mut self, ctx: &egui::Context) {
        // Another project was opened behind the list of this one.
        self.eco.open &= self.eco.seen.2 == self.session.project_replacement();
        if !self.eco.open {
            return;
        }
        // The design was changed behind the list, or by one of its own buttons.
        if !self.eco.done && self.eco.library.is_none() && self.eco.tried != seen(&self.session) && !self.job_running() {
            self.eco_again();
        }
        let act = view::show(&mut self.eco, ctx);
        if act.annotate {
            self.engine_job("sch.tools.annotate", json!({}), |shell, done| {
                if done.is_some() {
                    shell.eco_again();
                }
            });
        }
        match act.fix {
            Some(Fix::ChooseFootprint(d)) => self.choose_footprint(fp_choose::Target::Component(d)),
            Some(Fix::ShowPart(d)) => self.eco_show_part(d),
            None => {}
        }
        if act.report {
            self.eco_report();
        }
        if act.validate {
            self.eco_validate();
        }
        if act.execute {
            self.eco_execute();
        }
        if act.history {
            self.store_show_orders();
        }
        if act.close || act.history {
            self.eco.open = false;
        }
    }

    /// List the changes again for the design as it is now.
    fn eco_again(&mut self) {
        self.eco.tried = seen(&self.session);
        self.eco_preview(self.eco.board, self.eco.back, |shell, found| shell.eco_take(found.map(|(changes, result)| Checked { changes, result, good: HashSet::new() })));
    }

    /// Select a part named in a warning where it is: on the board, or else on its sheet.
    fn eco_show_part(&mut self, designator: String) {
        self.show_part(&designator, self.eco.board, false);
    }

    /// Report Changes: the list in a file.
    pub(super) fn eco_report(&mut self) {
        let name = format!("{}-Changes.csv", self.session.project.name);
        let notes: Vec<String> = self.eco.notes.iter().map(Note::text).collect();
        let write = |plain| if plain { report::text(&self.eco.subtitle, &self.eco.list, &notes) } else { report::csv(&self.eco.list) };
        if let Some(said) = save_list("Report Changes", &name, write) {
            self.messages.push(said.clone());
            self.notice = said;
        }
    }

    /// Validate Changes: try the ticked changes on a copy, and mark each one that can be made.
    pub(super) fn eco_validate(&mut self) {
        if !self.eco.can_validate() {
            return;
        }
        if self.eco.library.is_some() {
            return self.eco_library_again(true, |_| {});
        }
        let (session, board, back, off) = (self.session.clone(), self.eco.board, self.eco.back, self.eco.list.left_out());
        self.run_job("Validating Changes", true, move |worker| worker.watch(|| check(&session, board, back, &off)), |shell, found| {
            shell.eco_take(found.and_then(|p| p));
            if shell.eco.error.is_none() {
                shell.eco.list.fail_unmade("the update does not make this change by itself: untick it, or tick the changes it goes with");
            }
        });
    }

    /// Make the library list again, keeping what is ticked; `trial` also tries the ticked changes.
    fn eco_library_again(&mut self, trial: bool, then: impl FnOnce(&mut Shell) + 'static) {
        let Some(old) = self.eco.library.clone() else { return };
        self.usym_again(old, trial, move |shell, found| {
            match found {
                Ok((lines, notes, library, tried)) => {
                    shell.eco_take_library(lines, notes, library);
                    for r in shell.eco.list.rows.iter_mut().filter(|r| r.on) {
                        r.checked = trial && tried.is_ok();
                    }
                    shell.eco.error = tried.err();
                }
                Err(err) => shell.eco.error = Some(err),
            }
            then(shell);
        });
    }

    pub(super) fn eco_execute(&mut self) {
        // A scripted run can only do what a click could.
        if !self.eco.can_execute() {
            return;
        }
        if self.eco.library.is_some() {
            return self.eco_execute_library();
        }
        if self.eco.seen != seen(&self.session) {
            self.eco_again();
            return self.eco.outrun();
        }
        let (board, back) = (self.eco.board, self.eco.back);
        let mut params = json!({"board": board, "leave_out": self.eco.list.left_out()});
        if !back {
            // New parts wait beside the board with their origins on the grid in use.
            params["grid"] = json!(super::prefs::board_grid());
        }
        self.engine_job(update_id(back), params, move |shell, done| {
            let Some(done) = done else {
                shell.eco.error = shell.messages.last().cloned();
                return;
            };
            let made: HashSet<&str> = done["changes"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).collect();
            for r in &mut shell.eco.list.rows {
                r.done = made.contains(r.id.as_str());
            }
            shell.eco.done = true;
            if back {
                return;
            }
            if let Some(i) = shell.docs.iter().position(|d| d.board() == Some(board)) {
                shell.active = i;
                shell.docs[i].fit = Some(Fit::Objects);
            }
        });
    }

    /// Execute exactly what the list shows: when the design or the library has moved on since it
    /// was made, show the new list instead and wait for another Execute Changes.
    fn eco_execute_library(&mut self) {
        let shown = |e: &Eco| e.list.rows.iter().map(|r| r.line.clone()).collect::<Vec<_>>();
        let before = shown(&self.eco);
        self.eco_library_again(false, move |shell| {
            if shown(&shell.eco) != before {
                return shell.eco.outrun();
            }
            if !shell.eco.can_execute() {
                return;
            }
            let Some(library) = shell.eco.library.clone() else { return };
            let left = library.targets.iter().any(|t| !t.on);
            shell.usym_execute(&library, move |shell, done| {
                if !done {
                    shell.eco.done = false;
                    for r in &mut shell.eco.list.rows {
                        r.done = false;
                    }
                    shell.eco.error = shell.messages.last().cloned();
                    return;
                }
                if !left {
                    shell.eco.done = true;
                    for r in &mut shell.eco.list.rows {
                        r.done = r.on;
                    }
                    shell.eco.open = false;
                    return;
                }
                // Something was left unticked: show what is still to do.
                shell.eco.done = false;
                shell.eco_library_again(false, |shell| {
                    if shell.eco.list.rows.is_empty() {
                        shell.eco.done = true;
                        shell.eco.open = false;
                    }
                });
            });
        });
    }
}

impl Eco {
    fn outrun(&mut self) {
        self.notes.insert(0, Note::new("The design or the library changed after this list was made, so nothing was executed. This is the new list: check it, then execute it."));
    }
}

/// The part in "R1", "R1.2" or "R1.1 and R1.2": the drawn one, for a change to the schematic.
fn part_of(object: &str) -> &str {
    let first = object.split(' ').next().unwrap_or(object);
    first.split('.').next().unwrap_or(first)
}

#[cfg(test)]
mod refresh_tests {
    use super::*;

    fn shell_with_change() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.session.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "10k"})).unwrap();
        s.session.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.session.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s.session.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"})).unwrap();
        s.open_eco(0);
        assert_eq!(s.eco.list.rows.len(), 1);
        s
    }

    #[test]
    fn a_cancelled_refresh_does_not_mark_the_old_list_as_current() {
        let mut s = shell_with_change();
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["3000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.jobs.wait_not_at_all();
        s.eco_again();
        assert_eq!(s.eco.tried, seen(&s.session));
        s.job_cancel();
        assert_eq!(s.eco.list.rows.len(), 1, "the cancelled refresh kept the old list");
        let now = seen(&s.session);
        assert_ne!(s.eco.seen, now, "the old list is not the design as it is now");
        assert_eq!(s.eco.tried, now, "a cancelled refresh does not start again at once");
        s.eco_execute();
        assert!(!s.eco.done);
        assert!(s.eco.notes[0].text().contains("nothing was executed"), "{:?}", s.eco.notes.iter().map(Note::text).collect::<Vec<_>>());
        assert!(s.session.project.boards[0].components.iter().all(|c| c.designator != "R2"));
        s.job_cancel();
    }
}
