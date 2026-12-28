//! Compare mode (Project > Show Differences): the design as it is now against a saved revision.
//! The canvas tints what changed, added green, changed amber (with a dashed outline where it
//! was), removed red as a ghost drawn from the old revision. The Differences panel
//! (compare/panel.rs) lists the changes; clicking one zooms to it. Read only: nothing here edits
//! the design. Two revisions can be compared too: then the canvas, which shows the design as it
//! is now, stays as it is.

mod panel;
pub mod rows;

use super::dialog::{Part, Popup, Size, button, main_button};
use super::{DocKind, Shell};
use crate::view;
use coppercraft_model::Project;
use coppercraft_model::geom::Rect as GRect;
use coppercraft_model::{pcb, sch};
use coppercraft_vcs::{Change, ChangeKind};
use egui::{Color32, Painter, Shape, Stroke};
use std::path::{Path, PathBuf};

const ADDED: Color32 = Color32::from_rgb(0x3C, 0xC8, 0x5A);
const REMOVED: Color32 = Color32::from_rgb(0xE6, 0x4B, 0x4B);
const CHANGED: Color32 = Color32::from_rgb(0xF0, 0xA8, 0x30);

#[derive(Default)]
pub struct State {
    on: Option<Compare>,
    /// Scroll the list to the change Previous or Next went to.
    reveal: bool,
    /// The Show Differences chooser, while it is open.
    chooser: Option<Chooser>,
}

/// What the chooser has picked: a revision (index into the list) or another document.
struct Chooser {
    revisions: Result<Vec<(String, String)>, String>,
    /// 0: the current document against a revision, 1: against another document.
    mode: usize,
    rev: usize,
    /// Index of the other document (a sheet or board of the same kind).
    other: usize,
}

struct Compare {
    /// What it is compared with, for the panel and for Messages, and the revision if it is one.
    label: String,
    rev: Option<String>,
    path: Option<PathBuf>,
    from: Project,
    /// The other revision and its id, or none for the design as it is now.
    to: Option<(String, Project)>,
    changes: Vec<Change>,
    /// `Session::edits` when `changes` was worked out; edits since then redo the diff.
    edits: u64,
    list: panel::List,
}

/// Two versions of a project read from its repository.
struct Loaded {
    label: String,
    rev: String,
    from: Project,
    to: Option<(String, Project)>,
}

fn color(k: ChangeKind) -> Color32 {
    match k {
        ChangeKind::Added => ADDED,
        ChangeKind::Removed => REMOVED,
        ChangeKind::Changed => CHANGED,
    }
}

/// The box of object `id` on the sheet or board with id `doc`.
fn object_box(p: &Project, on: &str, doc: u64, id: u64) -> Option<GRect> {
    match on {
        "sheet" => p.sheets.iter().find(|s| s.id.0 == doc)?.items.iter().find(|i| i.id.0 == id).map(|i| view::sheet_item_box(i)),
        "board" => view::board_item_box(p.boards.iter().find(|b| b.id.0 == doc)?, id),
        _ => None,
    }
    .filter(|r| !r.is_empty())
}

fn dashed_box(p: &Painter, xf: &view::Xf, r: GRect, c: Color32) {
    let (a, b) = (xf.p(r.min), xf.p(r.max));
    let r = egui::Rect::from_two_pos(a, b).expand(3.0);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(view::dashes(p.clip_rect(), &pts, Stroke::new(1.5, c), 6.0, 4.0));
}

fn tint_box(p: &Painter, xf: &view::Xf, r: GRect, c: Color32) {
    let r = egui::Rect::from_two_pos(xf.p(r.min), xf.p(r.max)).expand(3.0);
    p.rect_filled(r, 2.0, c.gamma_multiply(0.18));
    p.rect_stroke(r, 2.0, Stroke::new(1.8, c), egui::StrokeKind::Outside);
}

impl Shell {
    /// Start comparing the design with revision `rev` (an id, a tag or HEAD).
    pub(super) fn compare_start(&mut self, rev: &str) {
        self.compare_versions(rev, None);
    }

    /// Compare revision `from` with revision `to`, or with the design as it is now. Reading a
    /// revision can take a while, so it is not done on the window's thread.
    fn compare_versions(&mut self, from: &str, to: Option<&str>) {
        self.show_panel("view.panel.differences");
        let Some(path) = self.session.path.clone() else {
            self.messages.push("Show Differences: the project has not been saved yet; save it and make a revision in Storage Manager first".into());
            return;
        };
        let (file, from, to) = (path.clone(), from.to_string(), to.map(String::from));
        let done = move |shell: &mut Shell, got: Result<Result<Loaded, String>, String>| match got.and_then(|r| r) {
            Ok(l) if shell.session.path.as_ref() == Some(&path) => {
                let changes = coppercraft_vcs::diff(&l.from, l.to.as_ref().map_or(&shell.session.project, |t| &t.1));
                shell.messages.push(format!("Comparing with {}: {} changes", l.label, changes.len()));
                shell.cmp.on = Some(Compare { label: l.label, rev: Some(l.rev), path: Some(path), from: l.from, to: l.to, changes, edits: shell.session.edits, list: Default::default() });
            }
            Ok(_) => {}
            Err(e) => shell.messages.push(format!("Show Differences: {e}")),
        };
        self.run_job("Reading the revision", true, move |_| load(&file, &from, to), done);
    }

    /// Project > Show Differences: open the chooser for what to compare the active document with.
    pub(super) fn compare_choose(&mut self) {
        let kind = self.kind();
        let count = if kind == DocKind::Pcb { self.session.project.boards.len() } else { self.session.project.sheets.len() };
        let current = match kind {
            DocKind::Pcb => self.board_index(),
            DocKind::Schematic => self.sheet_index(),
        }.unwrap_or(0);
        let revisions = self.compare_revisions();
        let mode = usize::from(revisions.as_ref().map_or(true, Vec::is_empty) && count > 1);
        let other = (0..count).find(|i| *i != current).unwrap_or(0);
        self.cmp.chooser = Some(Chooser { revisions, mode, rev: 0, other });
    }

    /// Compare the active document with another of the same kind: its objects are matched by id,
    /// so a document that is a copy of the other compares cleanly.
    fn compare_documents(&mut self, other: usize) {
        let kind = self.kind();
        let current = match kind {
            DocKind::Pcb => self.board_index(),
            DocKind::Schematic => self.sheet_index(),
        };
        let Some(current) = current else { return };
        let mut from = self.session.project.clone();
        let label = match kind {
            DocKind::Pcb => {
                let (Some(a), Some(b)) = (self.session.project.boards.get(other), from.boards.get_mut(current)) else { return };
                let (id, name) = (b.id, a.name.clone());
                *b = a.clone();
                b.id = id;
                format!("the board {name}")
            }
            DocKind::Schematic => {
                let (Some(a), Some(b)) = (self.session.project.sheets.get(other), from.sheets.get_mut(current)) else { return };
                let (id, name) = (b.id, a.name.clone());
                *b = a.clone();
                b.id = id;
                format!("the sheet {name}")
            }
        };
        self.compare_with(label, from);
    }

    /// Compare the design with `from`, which has its ids.
    pub(super) fn compare_with(&mut self, label: String, from: Project) {
        let changes = coppercraft_vcs::diff(&from, &self.session.project);
        self.messages.push(format!("Comparing with {label}: {} changes", changes.len()));
        self.cmp.on = Some(Compare { label, rev: None, path: self.session.path.clone(), from, to: None, changes, edits: self.session.edits, list: Default::default() });
        self.show_panel("view.panel.differences");
    }

    /// The chooser window, while it is open.
    pub(super) fn compare_chooser(&mut self, ctx: &egui::Context) {
        let Some(mut c) = self.cmp.chooser.take() else { return };
        let kind = self.kind();
        let current = match kind {
            DocKind::Pcb => self.board_index(),
            DocKind::Schematic => self.sheet_index(),
        }.unwrap_or(0);
        let names: Vec<(usize, String)> = if kind == DocKind::Pcb {
            self.session.project.boards.iter().enumerate().map(|(i, b)| (i, b.name.clone())).collect()
        } else {
            self.session.project.sheets.iter().enumerate().map(|(i, s)| (i, s.name.clone())).collect()
        };
        let others: Vec<&(usize, String)> = names.iter().filter(|(i, _)| *i != current).collect();
        let this = names.iter().find(|(i, _)| *i == current).map_or("", |(_, n)| n.as_str());
        let (mut go, mut can, mut cancel) = (false, false, false);
        let shown = Popup { id: "show_differences", title: "Show Differences", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.label(format!("Compare {this} with:"));
                let revs = c.revisions.as_ref().ok().filter(|r| !r.is_empty());
                ui.add_enabled_ui(revs.is_some(), |ui| {
                    ui.radio_value(&mut c.mode, 0, "A saved revision");
                    if let Some(revs) = revs {
                        c.rev = c.rev.min(revs.len() - 1);
                        egui::ComboBox::from_id_salt("diff_rev").width(ui.available_width() - 8.0).selected_text(&revs[c.rev].1).show_ui(ui, |ui| {
                            for (i, (_, label)) in revs.iter().enumerate() {
                                ui.selectable_value(&mut c.rev, i, label);
                            }
                        });
                    }
                });
                if revs.is_none() {
                    ui.weak(c.revisions.as_ref().err().map_or("There are no revisions yet: save one in Storage Manager", String::as_str));
                }
                ui.add_enabled_ui(!others.is_empty(), |ui| {
                    ui.radio_value(&mut c.mode, 1, "Another document");
                    if let Some((_, n)) = others.iter().find(|(i, _)| *i == c.other).or(others.first()) {
                        egui::ComboBox::from_id_salt("diff_doc").width(ui.available_width() - 8.0).selected_text(n).show_ui(ui, |ui| {
                            for (i, n) in &others {
                                ui.selectable_value(&mut c.other, *i, n);
                            }
                        });
                    }
                });
                can = if c.mode == 0 { revs.is_some() } else { !others.is_empty() };
            }
            Part::Buttons => {
                go |= main_button(ui, "Compare", can).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        if go || shown.enter && can {
            if c.mode == 0 {
                let id = c.revisions.as_ref().ok().and_then(|r| r.get(c.rev)).map(|r| r.0.clone());
                if let Some(id) = id {
                    self.compare_start(&id);
                }
            } else if others.iter().any(|(i, _)| *i == c.other) {
                self.compare_documents(c.other);
            }
        } else if !shown.close && !cancel {
            self.cmp.chooser = Some(c);
        }
    }

    /// Keep the change list in step with edits made while comparing; leave Compare when another project is opened.
    fn compare_refresh(&mut self) {
        let Some(c) = &mut self.cmp.on else { return };
        if self.session.path != c.path {
            self.cmp.on = None;
        } else if c.edits != self.session.edits && c.to.is_none() {
            c.changes = coppercraft_vcs::diff(&c.from, &self.session.project);
            c.edits = self.session.edits;
            c.list.forget();
        }
    }

    /// Paint the differences over the active sheet or board. Called by the canvas after the document is drawn.
    pub(super) fn compare_draw(&self, p: &Painter, xf: view::Xf) {
        let Some(c) = self.cmp.on.as_ref().filter(|c| c.to.is_none()) else { return };
        let Some(doc) = self.docs.get(self.active) else { return };
        let (on, now) = (if doc.kind == DocKind::Schematic { "sheet" } else { "board" }, &self.session.project);
        let doc_id = match doc.kind {
            DocKind::Schematic => doc.sheet().and_then(|i| now.sheets.get(i)).map(|s| s.id.0),
            DocKind::Pcb => doc.board().and_then(|i| now.boards.get(i)).map(|b| b.id.0),
        };
        let Some(doc_id) = doc_id else { return };
        let ink = |c| if on == "board" { view::on_board(c) } else { c };
        let here = || c.changes.iter().filter(|x| x.on == on && x.doc.is_some_and(|d| d.0 == doc_id));
        // Removed objects: ghosts from the old revision.
        let gone: Vec<u64> = here().filter(|x| x.change == ChangeKind::Removed).filter_map(|x| x.id.map(|i| i.0)).collect();
        if !gone.is_empty() {
            self.compare_ghosts(p, &xf, on, doc_id, &gone);
        }
        for x in here() {
            let Some(id) = x.id.map(|i| i.0) else { continue };
            match x.change {
                ChangeKind::Removed => {
                    if let Some(r) = object_box(&c.from, on, doc_id, id) {
                        dashed_box(p, &xf, r, ink(REMOVED));
                    }
                }
                k => {
                    let new = object_box(now, on, doc_id, id);
                    if let Some(r) = new {
                        tint_box(p, &xf, r, ink(color(k)));
                    }
                    if k == ChangeKind::Changed && let Some(old) = object_box(&c.from, on, doc_id, id).filter(|o| Some(*o) != new) {
                        dashed_box(p, &xf, old, ink(CHANGED));
                    }
                }
            }
        }
    }

    /// Removed objects drawn from the old revision in red.
    fn compare_ghosts(&self, p: &Painter, xf: &view::Xf, on: &str, doc: u64, ids: &[u64]) {
        let Some(c) = &self.cmp.on else { return };
        let ghost = REMOVED.gamma_multiply(0.55);
        if on == "board" {
            let Some(old) = c.from.boards.iter().find(|b| b.id.0 == doc) else { return };
            let b = pcb::Board {
                nets: old.nets.clone(),
                items: old.items.iter().filter(|i| ids.contains(&i.id.0)).cloned().collect(),
                components: old.components.iter().filter(|i| ids.contains(&i.id.0)).cloned().collect(),
                ..Default::default()
            };
            let looks: Vec<view::LayerLook> = self.layers.iter().map(|l| view::LayerLook::new(l.id, ghost, l.visible)).collect();
            view::board(p, xf, &b, &looks, self.layers[self.active_layer].id, None);
        } else if let Some(old) = c.from.sheets.iter().find(|s| s.id.0 == doc) {
            for i in old.items.iter().filter(|i| ids.contains(&i.id.0)) {
                match &i.kind {
                    sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } => {
                        let pts: Vec<_> = points.iter().map(|q| xf.p(*q)).collect();
                        p.add(Shape::line(pts, Stroke::new(2.0, ghost)));
                    }
                    sch::Kind::Component(comp) => view::symbol_ghost(p, xf, &comp.symbol, &comp.placement, false),
                    _ => {}
                }
            }
        }
    }

    fn compare_revisions(&self) -> Result<Vec<(String, String)>, String> {
        let path = self.session.path.as_ref().ok_or("Save the project to keep revisions to compare with")?;
        let repo = coppercraft_vcs::open(path).map_err(|e| e.to_string())?;
        Ok(repo.log(50).map_err(|e| e.to_string())?.into_iter().map(|c| (c.id, format!("{}  {}  {}", c.short, c.date.chars().take(10).collect::<String>(), c.message))).collect())
    }
}

/// Read `rev`, and `to` when it is another revision, from the repository the project at `path` is in.
fn load(path: &Path, rev: &str, to: Option<String>) -> Result<Loaded, String> {
    let file = coppercraft_model::file::locate(path).map_err(|e| e.to_string())?;
    let repo = coppercraft_vcs::open(&file).map_err(|e| e.to_string())?;
    let log = repo.log(200).map_err(|e| e.to_string())?;
    let newest = log.first().ok_or("there are no revisions yet; save one in Storage Manager first")?;
    let at = |rev: &str| repo.project_at(rev, &file).map_err(|e| e.to_string());
    let (rev, label) = match rev {
        "HEAD" => (newest.id.clone(), format!("the last revision ({} {})", newest.short, newest.message)),
        _ => log.iter().find(|c| c.id.starts_with(rev)).map_or_else(|| (rev.to_string(), rev.to_string()), |c| (c.id.clone(), format!("{} {}", c.short, c.message))),
    };
    let from = at(&rev)?;
    let to = to.map(|t| at(&t).map(|p| (t, p))).transpose()?;
    Ok(Loaded { label, rev, from, to })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn show_differences_opens_a_chooser_and_compares_two_sheets() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run("sch.sheet.add", json!({"name": "Second"})).unwrap();
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.sheet() == Some(1)).expect("the second sheet is open");
        s.dispatch("project.show_differences");
        let c = s.cmp.chooser.as_ref().expect("Show Differences asks what to compare");
        assert_eq!(c.mode, 1, "an unsaved project has no revisions, so the other-document choice is on");
        let before = s.session.project.clone();
        s.compare_documents(0);
        let on = s.cmp.on.as_ref().expect("comparing");
        assert!(on.changes.iter().any(|c| c.change == ChangeKind::Removed), "the first sheet's part is missing from this one: {:?}", on.changes.len());
        assert_eq!(s.session.project, before, "comparing changes nothing");
    }

    #[test]
    fn another_unsaved_project_ends_compare() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run("sch.sheet.add", json!({"name": "Second"})).unwrap();
        s.rebuild_docs();
        s.compare_documents(1);
        s.compare_choose();
        assert!(s.cmp.on.is_some() && s.cmp.chooser.is_some());
        s.engine("project.new", json!({"name": "Other"})).expect("a new project");
        assert!(s.cmp.on.is_none(), "still comparing the old project's documents");
        assert!(s.cmp.chooser.is_none(), "the chooser lists the old project's documents");
    }

    #[test]
    fn undo_and_redo_keep_compare_on() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.engine("sch.sheet.add", json!({"name": "Second"})).expect("a sheet");
        s.rebuild_docs();
        s.compare_documents(1);
        s.compare_choose();
        s.engine("edit.undo", json!({})).expect("undo");
        assert!(s.cmp.on.is_some() && s.cmp.chooser.is_some(), "undo closed Compare");
        s.engine("edit.redo", json!({})).expect("redo");
        assert!(s.cmp.on.is_some() && s.cmp.chooser.is_some(), "redo closed Compare");
    }

    /// A saved project whose last revision has R1 at 330R, and what changed since then.
    fn changed(name: &str) -> (Shell, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("coppercraft-compare-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Shell::new(&egui::Context::default(), None);
        let example = crate::shell::home::EXAMPLES.iter().find(|e| e.path.contains("led-board")).unwrap();
        s.session = crate::shell::new_project::session_from(&crate::shell::new_project::script(example.source)).unwrap();
        s.rebuild_docs();
        s.home.active = false;
        let run = |s: &mut Shell, id: &str, p| s.session.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run(&mut s, "project.save_as", json!({"path": dir.join("led.ccprj")}));
        run(&mut s, "vcs.commit", json!({"message": "First"}));
        run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "2k2"}));
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["9000mil", "9000mil"], "designator": "R77"}));
        let routed = s.session.project.boards[0].items.iter().filter(|i| i.net.is_some() && matches!(i.kind, pcb::Kind::Track { .. })).map(|i| i.id.0).next().expect("a routed track");
        run(&mut s, "edit.select", json!({"items": [{"in": "board", "board": 0, "id": routed}]}));
        run(&mut s, "edit.delete", json!({}));
        (s, dir)
    }

    fn draw(s: &mut Shell, ctx: &egui::Context, size: egui::Vec2) -> Vec<String> {
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, focused: true, ..Default::default() }, |ui| s.compare_panel(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some(t.galley.text().to_string()) } else { None }).collect()
    }

    /// #838: each thing that differs has a row with what it was and is, a net's tracks share one,
    /// and Previous and Next go through them.
    #[test]
    fn the_panel_lists_before_and_after_and_steps_through() {
        let (mut s, dir) = changed("panel");
        let ctx = egui::Context::default();
        let file = s.session.path.clone().unwrap();
        let l = load(&file, "HEAD", None).unwrap();
        let changes = coppercraft_vcs::diff(&l.from, &s.session.project);
        s.cmp.on = Some(Compare { label: l.label, rev: Some(l.rev), path: Some(file), from: l.from, to: None, changes, edits: s.session.edits, list: Default::default() });
        for size in [egui::vec2(1080.0, 400.0), egui::vec2(312.0, 600.0)] {
            let texts = draw(&mut s, &ctx, size);
            for part in ["Compare", "with", "Added", "Changed", "Removed", "Previous", "Next", "Stop comparing", "Before", "After", "2k2"] {
                assert!(texts.iter().any(|t| t.starts_with(part)), "{part} at {size}: {texts:?}");
            }
        }
        let rows = s.cmp.on.as_ref().unwrap().list.rows().to_vec();
        assert!(rows.is_sorted_by_key(|r| [ChangeKind::Added, ChangeKind::Changed, ChangeKind::Removed].iter().position(|k| *k == r.kind)), "{rows:?}");
        assert!(rows.iter().any(|r| r.object.starts_with("R1 ") && r.after == "2k2" && !r.before.is_empty()), "{rows:?}");
        assert!(rows.iter().any(|r| r.kind == ChangeKind::Added && r.object.starts_with("R77")), "{rows:?}");
        let routes: Vec<_> = rows.iter().filter(|r| r.object.ends_with(" route")).collect();
        assert!(routes.len() == 1 && routes[0].before != routes[0].after && routes[0].before.contains("mil"), "{routes:?}");
        // Next starts at the first and goes round; Previous comes back.
        let at = |s: &Shell| s.cmp.on.as_ref().unwrap().list.picked();
        s.compare_step(true);
        assert_eq!(at(&s), Some(0));
        s.compare_step(false);
        assert_eq!(at(&s), Some(rows.len() - 1));
        s.compare_step(true);
        assert_eq!(at(&s), Some(0));
        assert_eq!(s.docs[s.active].kind, DocKind::Schematic, "the added part's sheet is in front");
        assert_eq!(s.session.selection.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn two_revisions_can_be_compared() {
        let (mut s, dir) = changed("two");
        s.session.run("vcs.commit", json!({"message": "Second"})).unwrap();
        let l = load(s.session.path.as_ref().unwrap(), "HEAD~1", Some("HEAD".into())).unwrap();
        let to = &l.to.as_ref().unwrap().1;
        let r = rows::rows(&l.from, to, &coppercraft_vcs::diff(&l.from, to), true);
        assert!(r.iter().any(|r| r.after == "2k2" && r.document == to.sheets[0].name), "{r:?}");
        assert!(r.iter().any(|r| r.object.ends_with(" route") && r.before.contains("mm")), "{r:?}");
        assert!(load(s.session.path.as_ref().unwrap(), "no-such", None).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
