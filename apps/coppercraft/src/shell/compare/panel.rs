//! The Differences panel: what is compared with what, how many changes there are of each kind,
//! and the list of them.

use super::rows::{self, Row};
use super::object_box;
use crate::shell::panel_parts::{self as parts, CONTROL};
use crate::shell::panel_rows::NOTE;
use crate::shell::prop_rows::dropdown_in;
use crate::shell::storage::history::{today, when_in};
use crate::shell::{DocKind, Fit, Shell};
use coppercraft_engine::Sel;
use coppercraft_model::{Project, geom::Rect as GRect};
use coppercraft_vcs::ChangeKind;
use egui::{Align, Layout, RichText, Ui, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;

/// From this width the choices, chips and buttons are on one line.
const WIDE: f32 = 900.0;
const NOW: &str = "The design now";

/// The rows the panel lists, worked out once for each change to the design.
#[derive(Default)]
pub struct List {
    /// The rows, and whether their lengths are in mm.
    rows: Option<(bool, Vec<Row>)>,
    /// Only this kind.
    kind: Option<ChangeKind>,
    /// Which of `rows` show.
    shown: Vec<usize>,
    /// The one last shown on the canvas, among `shown`.
    picked: Option<usize>,
}

impl List {
    pub fn forget(&mut self) {
        self.rows = None;
    }

    #[cfg(test)]
    pub fn rows(&self) -> &[Row] {
        self.rows.as_ref().map_or(&[][..], |r| &r.1)
    }

    #[cfg(test)]
    pub fn picked(&self) -> Option<usize> {
        self.picked
    }

    fn filter(&mut self, kind: Option<ChangeKind>) {
        let rows = self.rows.as_ref().map_or(&[][..], |r| &r.1);
        self.shown = (0..rows.len()).filter(|&i| kind.is_none_or(|k| rows[i].kind == k)).collect();
        (self.kind, self.picked) = (kind, None);
    }

    fn count(&self, kind: Option<ChangeKind>) -> usize {
        self.rows.as_ref().map_or(0, |r| r.1.iter().filter(|r| kind.is_none_or(|k| r.kind == k)).count())
    }
}

/// What was asked for this frame.
enum Act {
    From(String),
    To(Option<String>),
    Other,
    Stop,
    Kind(Option<ChangeKind>),
    /// A row, or a step to the one before or after.
    Pick(usize),
    Step(bool),
}

/// The revisions as the choices name them: their ids, and "Bigger capacitors, today 7:40".
type Names = Vec<(String, String)>;

impl Shell {
    pub(in crate::shell) fn compare_panel(&mut self, ui: &mut Ui) {
        self.store_poll(ui.ctx());
        self.compare_refresh();
        if let Some(c) = &mut self.cmp.on
            && c.list.rows.as_ref().is_none_or(|r| r.0 != self.units_mm)
        {
            let to = c.to.as_ref().map_or(&self.session.project, |t| &t.1);
            let picked = c.list.picked;
            c.list.rows = Some((self.units_mm, rows::rows(&c.from, to, &c.changes, self.units_mm)));
            c.list.filter(c.list.kind);
            c.list.picked = picked.filter(|&i| i < c.list.shown.len());
        }
        let mut act = None;
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        ui.add_space(4.0);
        if ui.available_width() >= WIDE {
            ui.horizontal(|ui| {
                ui.set_min_height(CONTROL);
                self.compare_choices(ui, 200.0, 138.0, &mut act);
                ui.add_space(6.0);
                self.compare_chips(ui, &mut act);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.compare_buttons(ui, true, &mut act));
            });
        } else {
            let half = ((ui.available_width() - 8.0) / 2.0).max(60.0);
            let one = ui.available_width() < 460.0;
            if one {
                // A line each: the label, then its box.
                let wide = ui.available_width() - 62.0;
                ui.horizontal(|ui| {
                    label(ui, "Compare", 54.0);
                    self.compare_from(ui, wide, &mut act);
                });
                ui.horizontal(|ui| {
                    label(ui, "with", 54.0);
                    self.compare_to(ui, wide, &mut act);
                });
            } else {
                ui.horizontal(|ui| {
                    ui.set_min_height(CONTROL);
                    self.compare_choices(ui, half - 60.0, half - 40.0, &mut act);
                });
            }
            if self.cmp.on.is_some() {
                ui.horizontal_wrapped(|ui| self.compare_chips(ui, &mut act));
                ui.horizontal_wrapped(|ui| self.compare_buttons(ui, false, &mut act));
            }
        }
        self.compare_list(ui, &mut act);
        if let Some(act) = act {
            self.compare_act(act);
        }
    }

    fn compare_choices(&self, ui: &mut Ui, from: f32, to: f32, act: &mut Option<Act>) {
        label(ui, "Compare", 0.0);
        self.compare_from(ui, from, act);
        label(ui, "with", 0.0);
        self.compare_to(ui, to, act);
    }

    fn compare_names(&self) -> Names {
        let today = today();
        let commits = self.store.history.get().map_or(&[][..], |h| &h.commits[..]);
        commits.iter().map(|c| (c.id.clone(), format!("{}, {}", c.message.lines().next().unwrap_or_default(), when_in(c.time, today)))).collect()
    }

    fn compare_from(&self, ui: &mut Ui, width: f32, act: &mut Option<Act>) {
        let on = self.cmp.on.as_ref();
        let now = match on {
            None => "Choose a revision".into(),
            Some(c) => c.rev.as_ref().and_then(|id| self.compare_name(id)).unwrap_or_else(|| c.label.clone()),
        };
        dropdown_in(ui, vec2(width, CONTROL), &now, |ui| {
            revisions(ui, &self.compare_names(), on.and_then(|c| c.rev.as_deref()), |id| *act = Some(Act::From(id)));
            ui.separator();
            if ui.button("Another document...").clicked() {
                *act = Some(Act::Other);
            }
        });
    }

    fn compare_to(&self, ui: &mut Ui, width: f32, act: &mut Option<Act>) {
        let to = self.cmp.on.as_ref().and_then(|c| c.to.as_ref()).map(|t| t.0.as_str());
        let now = to.map_or(NOW.into(), |id| self.compare_name(id).unwrap_or_else(|| id.into()));
        ui.add_enabled_ui(self.cmp.on.as_ref().is_some_and(|c| c.rev.is_some()), |ui| {
            dropdown_in(ui, vec2(width, CONTROL), &now, |ui| {
                if ui.selectable_label(to.is_none(), NOW).clicked() {
                    *act = Some(Act::To(None));
                }
                ui.separator();
                revisions(ui, &self.compare_names(), to, |id| *act = Some(Act::To(Some(id))));
            });
        });
    }

    /// How the choices name revision `id`.
    fn compare_name(&self, id: &str) -> Option<String> {
        let c = self.store.history.get()?.commits.iter().find(|c| c.id == id)?;
        Some(format!("{}, {}", c.message.lines().next().unwrap_or_default(), when_in(c.time, today())))
    }

    fn compare_chips(&self, ui: &mut Ui, act: &mut Option<Act>) {
        let Some(c) = &self.cmp.on else { return };
        ui.spacing_mut().item_spacing.x = 5.0;
        for (kind, name) in [(None, "All"), (Some(ChangeKind::Added), "Added"), (Some(ChangeKind::Changed), "Changed"), (Some(ChangeKind::Removed), "Removed")] {
            if parts::chip(ui, name, Some(c.list.count(kind)), "", c.list.kind == kind) {
                *act = Some(Act::Kind(kind));
            }
        }
    }

    /// `back`: they are laid out from the right.
    fn compare_buttons(&self, ui: &mut Ui, back: bool, act: &mut Option<Act>) {
        let Some(c) = &self.cmp.on else { return };
        ui.spacing_mut().item_spacing.x = 6.0;
        let any = !c.list.shown.is_empty();
        let mut all = [("Previous", "Show the change before this one"), ("Next", "Show the change after this one"), ("Stop comparing", "Stop tinting the changes")];
        if back {
            all.reverse();
        }
        for (name, tip) in all {
            let stop = name == "Stop comparing";
            if ui.add_enabled_ui(stop || any, |ui| parts::button(ui, name, tip).clicked()).inner {
                *act = Some(if stop { Act::Stop } else { Act::Step(name == "Next") });
            }
        }
    }

    fn compare_list(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let Some(c) = &self.cmp.on else {
            let last = self.store.history.get().and_then(|h| h.commits.first()).map(|c| c.id.clone());
            let text = "See what was added, changed and removed since a revision, here and on the sheets and boards.";
            return parts::empty(ui, "Nothing is being compared", text, |ui| {
                if let Some(id) = last {
                    if parts::main_button(ui, "Compare with last revision", "List what changed since the last revision", 190.0) {
                        *act = Some(Act::From(id));
                    }
                } else if self.session.path.is_none() {
                    parts::dim(ui, "Save the project to keep revisions to compare with.");
                } else {
                    parts::dim(ui, "There are no revisions yet: save one in History.");
                }
            });
        };
        let all = c.list.rows.as_ref().map_or(&[][..], |r| &r.1);
        if all.is_empty() {
            return parts::empty(ui, "No differences", if c.to.is_some() { "The two revisions are the same." } else { "The design matches this version." }, |_| {});
        }
        let height = parts::height_left(ui, 160.0);
        // Previous and Next can go to a row out of view.
        let reveal = std::mem::take(&mut self.cmp.reveal).then_some(c.list.picked).flatten();
        if let Some(i) = rows::table(ui, "differences", height, c.list.shown.len(), &|i| &all[c.list.shown[i]], c.list.picked, reveal) {
            *act = Some(Act::Pick(i));
        }
    }

    fn compare_act(&mut self, act: Act) {
        let revs = self.cmp.on.as_ref().map(|c| (c.rev.clone(), c.to.as_ref().map(|t| t.0.clone())));
        match act {
            Act::From(id) => self.compare_versions(&id, revs.and_then(|r| r.1).as_deref()),
            Act::To(to) => {
                if let Some(from) = revs.and_then(|r| r.0) {
                    self.compare_versions(&from, to.as_deref());
                }
            }
            Act::Other => self.compare_choose(),
            Act::Stop => self.cmp.on = None,
            Act::Kind(kind) => {
                if let Some(c) = &mut self.cmp.on {
                    c.list.filter(kind);
                }
            }
            Act::Pick(i) => self.compare_pick(i),
            Act::Step(next) => self.compare_step(next),
        }
    }

    /// The change after the one last shown, or before it, round the ends.
    pub(super) fn compare_step(&mut self, next: bool) {
        let Some(list) = self.cmp.on.as_ref().map(|c| &c.list) else { return };
        let n = list.shown.len();
        if n == 0 {
            return;
        }
        let i = match (list.picked, next) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.cmp.reveal = true;
        self.compare_pick(i);
    }

    /// Light row `i` of those that show, and show it on its sheet or board.
    fn compare_pick(&mut self, i: usize) {
        let Some(mut c) = self.cmp.on.take() else { return };
        c.list.picked = Some(i);
        if let Some(row) = c.list.shown.get(i).and_then(|&i| c.list.rows.as_ref()?.1.get(i)) {
            self.compare_show(row, Some(&c.from));
        }
        self.cmp.on = Some(c);
    }

    /// Show what `row` is about: open its sheet or board, zoom to it and select it. What is gone
    /// is looked up in `before`.
    pub(in crate::shell) fn compare_show(&mut self, row: &Row, before: Option<&Project>) {
        let now = &self.session.project;
        let Some(doc) = row.doc else { return };
        let target = match row.on {
            "sheet" => now.sheets.iter().position(|s| s.id == doc).map(|i| (DocKind::Schematic, i)),
            _ => now.boards.iter().position(|b| b.id == doc).map(|i| (DocKind::Pcb, i)),
        };
        let Some((kind, index)) = target else {
            self.messages.push(format!("{} is not in the project any more", row.document));
            return;
        };
        let find = |p: &Project| -> Vec<(u64, GRect)> { row.ids.iter().filter_map(|id| Some((id.0, object_box(p, row.on, doc.0, id.0)?))).collect() };
        let here = find(now);
        let boxes = if here.is_empty() { before.map(find).unwrap_or_default() } else { here.clone() };
        let items: Vec<Sel> = here.iter().map(|&(id, _)| if kind == DocKind::Pcb { Sel::Board { board: index, id } } else { Sel::Sheet { sheet: index, id } }).collect();
        self.pn_open_doc(kind, index);
        // Selecting changes nothing in the design, so it is not logged in Messages.
        let _ = self.session.run("edit.select", json!({"items": items}));
        if let Some(r) = boxes.into_iter().map(|b| b.1).reduce(GRect::union) {
            if let Some(d) = self.docs.get_mut(self.active) {
                d.fit = Some(Fit::Area(r));
            }
        }
    }
}

fn label(ui: &mut Ui, text: &str, width: f32) {
    let text = egui::Label::new(RichText::new(text).size(NOTE).color(Tokens::get().form_dim)).selectable(false);
    if width > 0.0 {
        ui.allocate_ui_with_layout(vec2(width, CONTROL), Layout::left_to_right(Align::Center), |ui| {
            ui.set_width(width);
            ui.add(text);
        });
    } else {
        ui.add(text);
    }
}

fn revisions(ui: &mut Ui, names: &Names, on: Option<&str>, mut pick: impl FnMut(String)) {
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for (id, name) in names {
            if ui.selectable_label(on == Some(id), name).clicked() {
                pick(id.clone());
            }
        }
        if names.is_empty() {
            ui.weak("No revisions yet");
        }
    });
}
