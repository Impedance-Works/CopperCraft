//! What History shows of the line picked in its list: a revision's files and what
//! changed in them, a change order's changes, or a release and its outputs.

use super::history::{History, Pick, count, when_in};
use crate::shell::compare::rows::{self, Row as Diff};
use crate::shell::eco::{save_list, view::bold};
use crate::shell::jobs::Job;
use crate::shell::panel_parts::{self as parts, CONTROL};
use crate::shell::panel_rows::{Glyph, ROW, TEXT, line_text};
use crate::shell::recovery::After;
use crate::shell::{DocKind, Fit, Shell};
use coppercraft_engine::Sel;
use coppercraft_engine::commands::eco::heading;
use coppercraft_engine::commands::vcs::Release;
use coppercraft_model::{Id, Project};
use coppercraft_model::change_order::{ChangeOrder, Made};
use coppercraft_outjob::csv_field;
use coppercraft_vcs::{ChangeKind, Commit, FileStatus};
use egui::{Align, FontId, Label, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use jiff::civil::Date;
use solidcraft_theme::Tokens;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// One document or file a revision changed.
pub struct File {
    glyph: Option<Glyph>,
    name: String,
    change: &'static str,
    what: String,
}

/// What a revision changed.
#[derive(Default)]
pub struct Changed {
    pub files: Vec<File>,
    pub rows: Vec<Diff>,
}

/// The changes of the revision last picked, worked out off the window's thread.
#[derive(Default)]
pub struct State {
    /// The revision it is for, and whether lengths are in mm.
    of: Option<(String, bool)>,
    job: Option<Job<Result<Changed, String>>>,
    got: Option<Result<Changed, String>>,
}

impl State {
    fn poll(&mut self, ctx: &egui::Context, path: &Path, commit: &Commit, mm: bool) {
        if self.of.as_ref().is_none_or(|(id, m)| *id != commit.id || *m != mm) {
            let (path, commit) = (path.to_path_buf(), commit.clone());
            *self = State { of: Some((commit.id.clone(), mm)), job: Some(Job::start("Reading the revision", ctx, move |_| changed(&path, &commit, mm))), got: None };
        }
        if let Some(done) = self.job.as_mut().and_then(Job::poll_done) {
            (self.job, self.got) = (None, Some(done.and_then(|r| r)));
        }
    }

    #[cfg(test)]
    pub fn changed(&self) -> Option<&Changed> {
        self.got.as_ref()?.as_ref().ok()
    }
}

/// What `commit` changed in the project at `path`: its documents, then the other files in it.
fn changed(path: &Path, commit: &Commit, mm: bool) -> Result<Changed, String> {
    let file = coppercraft_model::file::locate(path).map_err(|e| e.to_string())?;
    let repo = coppercraft_vcs::open(&file).map_err(|e| e.to_string())?;
    let to = repo.project_at(&commit.id, &file).map_err(|e| e.to_string())?;
    // The first revision, or the first with this project in it, has nothing before it.
    let from = repo.project_at(&format!("{}~1", commit.id), &file).unwrap_or_else(|_| Project::default());
    let changes = coppercraft_vcs::diff(&from, &to);
    let rows = rows::rows(&from, &to, &changes, mm);
    let mut files: Vec<File> = vec![];
    let mut seen: HashSet<(Id, bool)> = HashSet::new();
    for (id, name, glyph, is_board) in to.sheets.iter().chain(from.sheets.iter()).map(|s| (s.id, &s.name, Glyph::Sheet, false)).chain(to.boards.iter().chain(from.boards.iter()).map(|b| (b.id, &b.name, Glyph::Board, true))) {
        if !seen.insert((id, is_board)) {
            continue;
        }
        let mut here = changes.iter().filter(|c| c.doc == Some(id)).peekable();
        if here.peek().is_none() {
            continue;
        }
        let whole = here.clone().find(|c| c.id.is_none() && ["sheet", "board"].contains(&c.object)).map(|c| c.change);
        files.push(File { glyph: Some(glyph), name: name.clone(), change: rows::word(whole.unwrap_or(ChangeKind::Changed)), what: if whole.is_some_and(|k| k != ChangeKind::Changed) { String::new() } else { rows::summary(here) } });
    }
    let project = changes.iter().filter(|c| c.doc.is_none());
    if project.clone().next().is_some() {
        files.push(File { glyph: Some(Glyph::Project), name: to.name.clone(), change: "Changed", what: rows::summary(project) });
    }
    // The documents' own files are listed above by name.
    let ours = ["ccprj", "ccsch", "ccpcb"];
    files.extend(commit.files.iter().filter(|f| !Path::new(&f.path).extension().is_some_and(|e| ours.iter().any(|o| e == *o))).map(|f| File {
        glyph: None,
        name: f.path.clone(),
        change: match f.status {
            FileStatus::Added => "Added",
            FileStatus::Modified => "Changed",
            FileStatus::Deleted => "Removed",
        },
        what: String::new(),
    }));
    Ok(Changed { files, rows })
}

/// A button of the heading was clicked, or something in the list under it.
enum Act {
    Compare(String),
    Copy(String),
    Board(u64),
    Export(u64),
    Outputs(PathBuf),
    Show(usize),
}

/// The bold name of what is picked with its buttons at the right, or under it when there is no
/// room, and a dim line about it.
fn head(ui: &mut Ui, title: &str, about: &str, buttons: &mut dyn FnMut(&mut Ui)) {
    let t = Tokens::get();
    let text = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        let font = bold(ui, TEXT);
        ui.add(Label::new(RichText::new(title).font(font).color(t.form_ink)).wrap());
        parts::dim(ui, about);
    };
    ui.add_space(6.0);
    let wide = ui.available_width();
    if wide > 420.0 {
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(wide - 240.0, 0.0), |ui| ui.vertical(text));
            ui.allocate_ui_with_layout(vec2(ui.available_width(), CONTROL), egui::Layout::right_to_left(Align::Center), |ui| buttons(ui));
        });
    } else {
        ui.vertical(text);
        ui.add_space(4.0);
        // Added right to left in the wide form, so the order is turned here too.
        ui.allocate_ui_with_layout(vec2(wide, CONTROL), egui::Layout::right_to_left(Align::Center), |ui| buttons(ui));
    }
    ui.add_space(6.0);
}

fn sign(kind: &str) -> (&'static str, egui::Color32) {
    if kind.starts_with("add") { ("+", rows::color(ChangeKind::Added)) } else if kind.starts_with("remove") { ("\u{2212}", rows::color(ChangeKind::Removed)) } else { ("~", rows::color(ChangeKind::Changed)) }
}

/// What a change of a change order says after its object: before, and after.
fn values(c: &Made) -> (Option<&str>, &str) {
    let none = if c.kind == "change_pad_net" { "No net" } else { "none" };
    match (c.from.as_deref(), c.to.as_deref()) {
        (None, Some(to)) if c.kind == "change_pad_net" => (Some(none), to),
        (Some(from), None) if sign(&c.kind).0 == "~" => (Some(from), none),
        (Some(from), Some(to)) if from != to => (Some(from), to),
        (from, to) => (None, to.or(from).unwrap_or_default()),
    }
}

/// One change: a sign, the object, and `from` with an arrow to `to`.
fn change_line(ui: &mut Ui, c: &Made) {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let font = FontId::proportional(TEXT);
    let at = |x: f32, end: f32| Rect::from_min_max(pos2(r.left() + x, r.top()), pos2(end, r.bottom()));
    let (mark, ink) = sign(&c.kind);
    line_text(ui, at(24.0, r.right()), Align::Min, mark, font.clone(), ink);
    let value = 40.0 + (r.width() * 0.3).clamp(80.0, 150.0);
    line_text(ui, at(40.0, r.left() + value - 8.0), Align::Min, &c.object, font.clone(), t.form_ink);
    let (from, to) = values(c);
    let mut x = value;
    if let Some(from) = from {
        let room = r.width() - value - 28.0;
        let least = ui.painter().layout_no_wrap(to.into(), font.clone(), t.form_ink).size().x;
        x += line_text(ui, at(x, r.left() + value + (room - least).max(room / 2.0)), Align::Min, from, font.clone(), t.form_ink) + 6.0;
        let (left, y, line) = (r.left() + x, r.center().y, Stroke::new(1.2, t.form_dim));
        ui.painter().hline(left..=left + 10.0, y, line);
        ui.painter().line(vec![pos2(left + 6.5, y - 3.5), pos2(left + 10.0, y), pos2(left + 6.5, y + 3.5)], line);
        x += 16.0;
    }
    line_text(ui, at(x, r.right()), Align::Min, to, font, t.form_ink);
    resp.on_hover_text(match from {
        Some(from) => format!("{}: {from} to {to}", c.object),
        None => format!("{} {to}", c.object),
    });
}

/// A heading that folds, on a band as wide as the panel.
fn band(ui: &mut Ui, id: (&str, u64, &str), title: &str, body: impl FnOnce(&mut Ui)) {
    let r = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), CONTROL));
    ui.painter().rect_filled(r, 0.0, Tokens::get().panel_header);
    parts::fold(ui, id, title, None, true, |_| {}, body);
}

fn order(ui: &mut Ui, number: usize, o: &ChangeOrder, today: Date) -> Option<Act> {
    let mut act = None;
    let made = match (o.undone, o.left_out.len()) {
        (true, _) => format!("{}, undone since", count(o.changes.len(), "change")),
        (_, 0) => format!("{}, all made", count(o.changes.len(), "change")),
        (_, n) => format!("{} made, {n} left out", count(o.changes.len(), "change")),
    };
    let after = if o.after.is_empty() { String::new() } else { format!(", after revision {}", o.after) };
    head(ui, &format!("Change Order {number}: {}", o.title()), &format!("{made}. {}, {}{after}", o.by, when_in(o.time(), today)), &mut |ui| {
        if parts::button(ui, "Export", "Write this change order to a CSV or text file").clicked() {
            act = Some(Act::Export(o.id));
        }
        if parts::button(ui, "Show on board", "Open the board with the parts and nets of this change order selected").clicked() {
            act = Some(Act::Board(o.id));
        }
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut start = 0;
    for (kind, n) in runs(&o.changes) {
        let group = &o.changes[start..start + n];
        start += n;
        band(ui, ("eco", o.id, kind), &format!("{} ({n})", heading(kind)), |ui| parts::list(ui, n, |ui, i| change_line(ui, &group[i])));
    }
    if !o.warnings.is_empty() {
        band(ui, ("eco", o.id, "warnings"), &format!("Warnings ({})", o.warnings.len()), |ui| o.warnings.iter().for_each(|w| parts::dim(ui, w)));
    }
    act
}

/// The changes come sorted by kind: each kind with how many follow each other.
fn runs(changes: &[Made]) -> Vec<(&str, usize)> {
    changes.chunk_by(|a, b| a.kind == b.kind).map(|g| (g[0].kind.as_str(), g.len())).collect()
}

/// The change order as a file: CSV, or text to read.
pub fn export(number: usize, o: &ChangeOrder, plain: bool) -> String {
    if !plain {
        let line = |cells: [&str; 4]| cells.map(csv_field).join(",") + "\r\n";
        return std::iter::once(line(["Action", "Affected Object", "From", "To"])).chain(o.changes.iter().map(|c| line([&heading(&c.kind), &c.object, c.from.as_deref().unwrap_or(""), c.to.as_deref().unwrap_or("")]))).collect();
    }
    let mut out = format!("Change Order {number}: {}\n{}, {}\n", o.title(), o.by, o.date);
    if o.undone {
        out += "Undone since\n";
    }
    let mut start = 0;
    for (kind, n) in runs(&o.changes) {
        out += &format!("\n{}\n", heading(kind));
        for c in &o.changes[start..start + n] {
            out += &match values(c) {
                (Some(from), to) => format!("  {}: {from} to {to}\n", c.object),
                (None, "") => format!("  {}\n", c.object),
                (None, to) => format!("  {}: {to}\n", c.object),
            };
        }
        start += n;
    }
    if !o.warnings.is_empty() {
        out += &format!("\nWarnings\n  {}\n", o.warnings.join("\n  "));
    }
    out
}

fn revision(ui: &mut Ui, c: &Commit, got: Option<&Result<Changed, String>>, next: Option<String>, today: Date) -> Option<Act> {
    let mut act = None;
    let title = c.message.lines().next().unwrap_or_default();
    head(ui, title, &format!("Revision {}, {}, {}", c.short, c.author, when_in(c.time, today)), &mut |ui| act = version_buttons(ui, &c.id).or(act.take()));
    let rest = c.message.lines().skip(1).collect::<Vec<_>>().join("\n");
    if !rest.trim().is_empty() {
        parts::dim(ui, rest.trim());
        ui.add_space(6.0);
    }
    match got {
        None => parts::dim(ui, "Reading what this revision changed..."),
        Some(Err(why)) => parts::dim(ui, why),
        Some(Ok(d)) => {
            files(ui, d);
            if !d.rows.is_empty() {
                ui.add_space(6.0);
                parts::fold(ui, "revision changes", "All changes", Some(d.rows.len()), false, |_| {}, |ui| {
                    if let Some(i) = rows::table(ui, "revision changes", (ROW * (d.rows.len() + 1) as f32 + 2.0).min(320.0), d.rows.len(), &|i| &d.rows[i], None, None) {
                        act = Some(Act::Show(i));
                    }
                });
            }
        }
    }
    if let Some(next) = next {
        ui.add_space(8.0);
        parts::dim(ui, &next);
    }
    act
}

fn version_buttons(ui: &mut Ui, id: &str) -> Option<Act> {
    let copy = parts::button(ui, "Open a copy", "Open the project as it was then as a new project, not saved. The files of this one stay as they are.").clicked();
    let compare = parts::button(ui, "Compare with now", "List what changed since then in Differences, and tint it on the sheets and boards").clicked();
    if copy { Some(Act::Copy(id.into())) } else { compare.then(|| Act::Compare(id.into())) }
}

fn files(ui: &mut Ui, d: &Changed) {
    if d.files.is_empty() {
        return parts::dim(ui, "Nothing in the design changed.");
    }
    let col = |title, width| parts::Col { title, width, right: false };
    let what = (ui.available_width() * 0.45).max(90.0);
    let table = parts::Table {
        id: "revision files",
        cols: &[col("File", 0.0), col("Change", 64.0), col("What changed", what)],
        rows: d.files.len(),
        tip: "",
        selected: |_| false,
        cell: |row: usize, col| {
            let f = &d.files[row];
            // Room for the drawing before the name.
            match col {
                0 if f.glyph.is_some() => format!("      {}", f.name),
                0 => f.name.clone(),
                1 => f.change.into(),
                _ => f.what.clone(),
            }
        },
    };
    let mut icon = |ui: &mut Ui, row: usize, r: &egui::Response| {
        if let Some(g) = d.files[row].glyph {
            g.draw(ui.painter(), Rect::from_center_size(pos2(r.rect.left() + 11.0, r.rect.center().y), vec2(14.0, 14.0)));
        }
        if !d.files[row].what.is_empty() {
            r.clone().on_hover_text(&d.files[row].what);
        }
    };
    table.show_more(ui, ROW * (d.files.len() + 1) as f32 + 2.0, None, parts::More { row: Some(&mut icon), ..Default::default() });
}

/// `home`: the project's folder, which the release's own is named from.
fn release(ui: &mut Ui, r: &Release, home: Option<&Path>, today: Date) -> Option<Act> {
    let dir = home.and_then(|h| r.dir.strip_prefix(h).ok()).unwrap_or(&r.dir).display();
    let mut act = None;
    head(ui, &format!("Release {}", r.name), &format!("Revision {}, {}, {}", r.short, r.author, when_in(super::history::seconds(&r.date), today)), &mut |ui| act = version_buttons(ui, &r.tag).or(act.take()));
    if !r.notes.is_empty() {
        ui.add(Label::new(RichText::new(&r.notes).size(TEXT)).wrap());
        ui.add_space(6.0);
    }
    if r.exists {
        parts::dim(ui, &format!("The files for the factory are in {dir}"));
        ui.add_space(4.0);
        if parts::button(ui, "Open outputs", "Open the folder with this release's files").clicked() {
            act = Some(Act::Outputs(r.dir.clone()));
        }
    } else {
        parts::dim(ui, &format!("Its folder {dir} was deleted. The files are still in the revision: Open a copy, or check out {}.", r.tag));
    }
    act
}

impl Shell {
    /// The picked line in full.
    pub(super) fn store_detail(&mut self, ui: &mut Ui, history: Option<&History>, today: Date) {
        let orders = &self.session.project.change_orders;
        let act = match &self.store.picked {
            Some(Pick::Order(id)) => orders.iter().position(|o| o.id == *id).and_then(|i| order(ui, i + 1, &orders[i], today)),
            Some(Pick::Release(tag)) => history.and_then(|h| h.releases.iter().find(|r| r.tag == *tag)).and_then(|r| release(ui, r, self.session.path.as_deref().and_then(Path::parent), today)),
            Some(Pick::Revision(id)) => history.and_then(|h| h.commits.iter().find(|c| c.id == *id)).zip(self.session.path.as_deref()).and_then(|(c, path)| {
                let detail = &mut self.store.detail;
                detail.poll(ui.ctx(), path, c, self.units_mm);
                let next = orders.iter().position(|o| o.time() > c.time).map(|i| format!("Next change order after this revision: Change Order {}, {}.", i + 1, when_in(orders[i].time(), today)));
                revision(ui, c, detail.got.as_ref(), next, today)
            }),
            None => {
                parts::dim(ui, "Pick a line to see what changed in it.");
                None
            }
        };
        match act {
            Some(Act::Compare(id)) => self.compare_start(&id),
            Some(Act::Copy(rev)) => self.guard(After::Copy(rev)),
            Some(Act::Board(id)) => self.store_on_board(id),
            Some(Act::Export(id)) => self.store_export(id),
            Some(Act::Outputs(dir)) => {
                if let Err(e) = crate::shell::dialog::launch(&dir) {
                    self.messages.push(format!("could not open {}: {e}", dir.display()));
                }
            }
            Some(Act::Show(i)) => {
                if let Some(Ok(d)) = &self.store.detail.got
                    && let Some(row) = d.rows.get(i).cloned()
                {
                    self.compare_show(&row, None);
                }
            }
            None => {}
        }
    }

    /// Open the project as it was at `rev` as a new, unsaved one.
    pub(in crate::shell) fn store_open_copy(&mut self, rev: &str) {
        self.engine_start("vcs.open", serde_json::json!({"rev": rev}));
    }

    /// Select the parts and light the nets a change order names on its board, as it is now.
    pub(super) fn store_on_board(&mut self, id: u64) {
        let p = &self.session.project;
        let Some(o) = p.change_orders.iter().find(|o| o.id == id) else { return };
        let Some(board) = p.boards.iter().position(|b| b.id == o.board) else {
            self.messages.push(format!("Show on board: the board {} is no longer in this project", o.board_name));
            return;
        };
        let b = &p.boards[board];
        // `C18.1` is a pad of C18, and `R1.2.1` one of the channel part R1.2: the longest name that is a part.
        let all: HashSet<&str> = b.components.iter().map(|c| c.designator.as_str()).collect();
        let part = |name| std::iter::successors(Some(name), |n: &&str| n.rsplit_once('.').map(|(d, _)| d)).find(|n| all.contains(n));
        let names: HashSet<&str> = o.changes.iter().filter_map(|c| part(c.object.as_str())).collect();
        let parts: Vec<u64> = b.components.iter().filter(|c| names.contains(c.designator.as_str())).map(|c| c.id.0).collect();
        let net = o.changes.iter().find(|c| b.nets.iter().any(|n| n.name == c.object)).map(|c| c.object.clone());
        if parts.is_empty() && net.is_none() {
            self.messages.push(format!("Show on board: nothing this change order names is on {} now", b.name));
        }
        let room = parts.iter().filter_map(|id| crate::view::board_item_box(b, *id)).reduce(|a, b| a.union(b));
        let items = parts.into_iter().map(|id| Sel::Board { board, id }).collect::<Vec<_>>();
        self.pn_open_doc(DocKind::Pcb, board);
        if items.is_empty() && net.is_some() {
            self.set_net_hl(net);
        }
        let _ = self.session.run("edit.select", serde_json::json!({"items": items}));
        if let Some((r, d)) = room.zip(self.docs.get_mut(self.active)) {
            d.fit = Some(Fit::Area(r));
        }
    }

    fn store_export(&mut self, id: u64) {
        let orders = &self.session.project.change_orders;
        let Some(i) = orders.iter().position(|o| o.id == id) else { return };
        let name = format!("{}-Change-Order-{}.csv", self.session.project.name, i + 1);
        if let Some(said) = save_list("Export Change Order", &name, |plain| export(i + 1, &orders[i], plain)) {
            self.messages.push(said.clone());
            self.notice_action(said);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_engine::Session;
    use coppercraft_model::change_order::Direction;
    use coppercraft_model::pcb;
    use serde_json::{Value, json};

    #[test]
    fn show_on_board_selects_a_channel_part_named_by_a_pad_change() {
        let mut s = Shell::new(&egui::Context::default(), None);
        let board = 0;
        let board_id = s.session.project.boards[board].id;
        let board_name = s.session.project.boards[board].name.clone();
        let id = s.session.project.new_id();
        let component = pcb::Component {
            id,
            origin: None,
            designator: "R1.2".into(),
            placement: Default::default(),
            footprint: Default::default(),
            params: vec![],
            unique_id: String::new(),
            locked: false,
            part: String::new(),
        };
        let mut b = (*s.session.project.boards[board]).clone();
        b.components.push(component.into());
        s.session.project.boards[board] = b.into();
        let order = ChangeOrder {
            id: 7,
            date: String::new(),
            by: "Tester".into(),
            direction: Direction::ToBoard,
            board: board_id,
            board_name,
            after: String::new(),
            undone: false,
            changes: vec![Made { kind: "change_pad_net".into(), object: "R1.2.1".into(), from: None, to: Some("GND".into()) }],
            left_out: vec![],
            warnings: vec![],
        };
        s.session.project.change_orders.push(order);
        s.store_on_board(7);
        assert_eq!(s.session.selection, vec![Sel::Board { board, id: id.0 }]);
        assert!(!s.messages.last().is_some_and(|m| m.contains("nothing this change order names")), "{:?}", s.messages.last());
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("coppercraft-detail-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// The sheet names a revision's file list shows.
    fn changed_sheets(path: &Path) -> Vec<String> {
        let file = coppercraft_model::file::locate(path).unwrap();
        let repo = coppercraft_vcs::open(&file).unwrap();
        let commit = repo.log(1).unwrap().remove(0);
        changed(path, &commit, true).unwrap().files.into_iter().filter(|f| f.glyph == Some(Glyph::Sheet)).map(|f| f.name).collect()
    }

    #[test]
    fn a_renamed_sheet_is_listed_once_under_its_new_name() {
        let dir = Folder::new("rename");
        let path = dir.0.join("P.ccprj");
        let mut s = coppercraft_engine::session();
        run(&mut s, "project.new", json!({"name": "P"}));
        run(&mut s, "sch.sheet.add", json!({"name": "Power"}));
        run(&mut s, "project.save_as", json!({"path": path}));
        run(&mut s, "vcs.commit", json!({"message": "First"}));
        run(&mut s, "sch.sheet.set", json!({"sheet": 0, "name": "Supply"}));
        run(&mut s, "vcs.commit", json!({"message": "Rename"}));
        assert_eq!(changed_sheets(&path), ["Supply"]);
    }

    #[test]
    fn two_sheets_with_one_name_are_both_listed_when_both_changed() {
        let dir = Folder::new("same-name");
        let path = dir.0.join("P.ccprj");
        let mut s = coppercraft_engine::session();
        run(&mut s, "project.new", json!({"name": "P"}));
        run(&mut s, "sch.sheet.add", json!({"name": "Power"}));
        run(&mut s, "sch.sheet.add", json!({"name": "Power"}));
        run(&mut s, "project.save_as", json!({"path": path}));
        run(&mut s, "vcs.commit", json!({"message": "First"}));
        for (sheet, value) in [(0, "one"), (1, "two")] {
            run(&mut s, "sch.sheet.set", json!({"sheet": sheet, "params": [{"name": "Changed", "value": value}]}));
        }
        run(&mut s, "vcs.commit", json!({"message": "Both"}));
        let mut sheets = changed_sheets(&path);
        sheets.sort();
        assert_eq!(sheets, ["Power", "Power"]);
    }
}
