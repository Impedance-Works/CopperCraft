//! The window that says why files would build the wrong board, before they are written: what the
//! Altium import could not hold, and the lines of the bill of materials that do not match with the way
//! to put each right, then Cancel, or Export Anyway.

use super::bom_doc::{Fix, Said, everything, named, read};
use super::bom_table::{count, square};
use super::dialog::{Part, Popup, Size, button, main_button};
use super::reports::VariantPick;
use super::{Shell, outjob_doc};
use coppercraft_engine::commands::export_problems;
use coppercraft_engine::{Command, Error, Session};
use coppercraft_outjob::OutJob;
use egui::{RichText, Sense, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

type Then = Box<dyn FnOnce(&mut Shell, Option<Value>)>;

/// A command that was stopped, with what it takes to run it all the same.
pub struct Stopped {
    command: &'static Command,
    params: Value,
    /// The project's generation and replacement when it ran.
    before: (u64, u64),
    error: Error,
    then: Then,
    found: Option<Found>,
}

/// What is wrong in the files a command would write.
struct Found {
    /// What the import could not hold of a board, so its copper or holes would be wrong.
    held: Vec<String>,
    rows: Vec<Row>,
    variants: Vec<Option<String>>,
}

struct Row {
    said: Said,
    board: usize,
    /// `None` is the base design.
    variant: Option<String>,
}

/// What was clicked.
#[derive(Clone, Copy)]
pub enum Act {
    Cancel,
    Anyway,
    /// Show it in the BOM tab instead.
    Show,
    Fix(usize),
}

/// The most rows listed: the BOM tab has them all.
const MOST: usize = 50;

/// Whether `error` stopped an export that can be written all the same.
pub fn asks(error: &Error) -> bool {
    !export_problems(&error.to_string()).is_empty()
}

impl Stopped {
    pub fn new(command: &'static Command, params: Value, before: (u64, u64), error: Error, then: Then) -> Self {
        Stopped { command, params, before, error, then, found: None }
    }

    /// The boards and variants the command makes files of.
    fn bills(&self, s: &Session) -> Vec<(usize, Option<String>)> {
        let board = self.params["board"].as_u64().unwrap_or(0) as usize;
        if self.command.id != "outjob.run" {
            let active = || s.project.active_variant().map(|v| v.name.clone());
            let variant = self.params["variant"].as_str().map_or_else(active, |v| (!v.is_empty()).then(|| v.to_string()));
            return vec![(board, variant)];
        }
        let job = match self.params["job"].as_str().map(std::path::Path::new) {
            None => Ok(OutJob::default_fab(&s.project.name)),
            Some(p) => {
                let base = outjob_doc::project_dir(s.path.as_deref()).filter(|_| p.is_relative());
                OutJob::read(&base.map_or_else(|| p.to_path_buf(), |b| b.join(p))).map(|j| j.0)
            }
        };
        job.map(|j| coppercraft_outjob::bills(&j, &s.project, board, self.params["only"].as_str())).unwrap_or_default()
    }

    /// Work out, line by line, what the refusal says of whole checks.
    fn find(&self, s: &mut Session) -> Found {
        let error = self.error.to_string();
        let said = export_problems(&error);
        let (held, bill): (Vec<&str>, Vec<&str>) = said.into_iter().partition(|p| s.project.boards.iter().any(|b| b.not_held.iter().any(|w| w == p)));
        let mut found = Found { held: held.into_iter().map(String::from).collect(), rows: vec![], variants: vec![] };
        if bill.is_empty() {
            return found;
        }
        for (board, variant) in self.bills(s) {
            let mut ask = json!({"board": board, "variant": variant.as_deref().unwrap_or("")});
            for key in ["group", "columns", "group_by", "include_not_fitted"] {
                if let Some(v) = self.params.get(key) {
                    ask[key] = v.clone();
                }
            }
            if !found.variants.contains(&variant) {
                found.variants.push(variant.clone());
            }
            for mut said in read(s, ask).map(|b| everything(&b)).unwrap_or_default() {
                if let (Some(v), true) = (&variant, said.fix == Fix::Variant && said.kind != "alternate_footprint") {
                    said.more = format!("In variant {v}.");
                }
                // The same line of two variants is said once.
                if !found.rows.iter().any(|r| r.board == board && r.said.kind == said.kind && r.said.text == said.text) {
                    found.rows.push(Row { said, board, variant: variant.clone() });
                }
            }
        }
        found.rows.sort_by_key(|r| !r.said.error);
        found
    }
}

impl Found {
    fn subtitle(&self) -> String {
        match self.variants.as_slice() {
            [one] => one.clone().unwrap_or_else(|| "[No Variations]".into()),
            some => count(some.len(), "variant"),
        }
    }

    /// How bad it is, in a sentence.
    fn heading(&self) -> String {
        let errors = self.rows.iter().filter(|r| r.said.error).count();
        let order = self.rows.iter().all(|r| !r.said.error || r.said.kind == "value_part_number");
        let first = format!("{} would {}.", count(errors, "line"), if order { "order the wrong part" } else { "build the wrong board" });
        // A line that is wrong already is not counted again.
        let wrong = |r: &Row| self.rows.iter().any(|x| x.said.error && x.said.parts.iter().any(|d| r.said.parts.contains(d)));
        match self.rows.iter().filter(|r| !wrong(r)).count() {
            0 => first,
            1 => first + " 1 more needs a look.",
            n => first + &format!(" {n} more need a look."),
        }
    }
}

impl Shell {
    pub(super) fn export_anyway_window(&mut self, ctx: &egui::Context) {
        let Some(mut stopped) = self.stopped.take() else { return };
        let found = stopped.found.take().unwrap_or_else(|| stopped.find(&mut self.session));
        let error = stopped.error.to_string();
        let listed = found.rows.iter().any(|r| r.said.error);
        let subtitle = if listed { found.subtitle() } else { stopped.command.title.to_string() };
        let mut act = None;
        let (held, bill) = (!found.held.is_empty(), export_problems(&error).len() > found.held.len());
        let title = if held { "These files would be wrong" } else { "The BOM does not match" };
        let shown = Popup { id: "export_anyway", title, subtitle: &subtitle, size: Size::Medium }.show_blocking(ctx, |ui, part| match part {
            Part::Body if held && !bill => copper(ui, &found.held),
            Part::Body if listed => {
                if held {
                    copper(ui, &found.held);
                    ui.add_space(8.0);
                }
                ui.label(found.heading());
                table(ui, &found.rows, &mut act);
                if found.rows.len() > MOST {
                    ui.label(format!("And {} more in the BOM tab.", found.rows.len() - MOST));
                }
            }
            Part::Body => {
                ui.label("Nothing was written yet. These would build the wrong board:");
                export_problems(&error).into_iter().for_each(|p| problem(ui, p));
            }
            Part::Buttons => {
                if main_button(ui, "Cancel", true).clicked() {
                    act = Some(Act::Cancel);
                }
                if button(ui, "Export Anyway").on_hover_text("Write the files with these errors in them").clicked() {
                    act = Some(Act::Anyway);
                }
                if bill && button(ui, "Show In BOM").on_hover_text("Write nothing, and show these lines in the BOM tab").clicked() {
                    act = Some(Act::Show);
                }
            }
            Part::Status => {}
        });
        // Enter is Cancel: writing a wrong parts list takes a click of its own.
        if shown.close || shown.enter {
            act = act.or(Some(Act::Cancel));
        }
        stopped.found = Some(found);
        self.stopped = Some(stopped);
        if let Some(act) = act {
            self.mismatch_answer(act);
        }
    }

    pub(super) fn mismatch_answer(&mut self, act: Act) {
        let rows = self.stopped.as_mut().and_then(|s| s.found.take()).map(|f| f.rows).unwrap_or_default();
        self.export_anyway_answer(matches!(act, Act::Anyway));
        let row = match act {
            Act::Fix(i) => rows.into_iter().nth(i),
            Act::Show => rows.into_iter().next(),
            Act::Cancel | Act::Anyway => return,
        };
        self.mismatch_go(row, matches!(act, Act::Fix(_)));
    }

    /// Leave the export for `row`: what puts it right, or its line in the BOM tab.
    fn mismatch_go(&mut self, row: Option<Row>, fix: bool) {
        self.bom.export.open = false;
        let Some(Row { said, board, variant }) = row else { return self.bom_open() };
        let Some(part) = said.parts.first() else { return };
        if fix {
            self.bom.board = self.session.project.boards.get(board).map(|b| b.id.0);
            if said.fix == Fix::Variant {
                self.variant_picked(VariantPick::Named(variant));
            }
            return self.bom_fix(said.fix, part);
        }
        self.bom_show(board, variant, None);
        self.bom.filter.check = Some(said.kind.clone());
        self.bom.line = Some(part.clone());
    }

    fn export_anyway_answer(&mut self, anyway: bool) {
        let Some(Stopped { command, mut params, before, error, then, .. }) = self.stopped.take() else { return };
        if anyway {
            params["export_anyway"] = json!(true);
            let known = export_problems(&error.to_string()).into_iter().map(String::from).collect();
            self.engine_job_known(command.id, params, known, then);
        } else {
            let value = self.engine_done(command.id, before, Err(error));
            then(self, value);
        }
    }
}

/// What the import could not hold, and what to do.
fn copper(ui: &mut egui::Ui, held: &[String]) {
    ui.label("Nothing was written yet. The import could not hold these, so the copper or holes would be wrong:");
    held.iter().for_each(|w| problem(ui, w));
    ui.label("Make these files in Altium or KiCad, from the original project.");
}

/// One thing that is wrong, with its red mark.
fn problem(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        square(ui, r.center(), Tokens::get().error);
        ui.add(egui::Label::new(text).wrap());
    });
}

/// The rows in one box: how bad, which parts, what is wrong, and the way to put it right.
fn table(ui: &mut egui::Ui, rows: &[Row], act: &mut Option<Act>) {
    const FIX: f32 = 130.0;
    const PARTS: f32 = 90.0;
    let t = Tokens::get();
    egui::Frame::NONE.stroke(Stroke::new(1.0, t.dialog_border)).corner_radius(6.0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let w = ui.available_width();
        for (i, r) in rows.iter().take(MOST).enumerate() {
            if i > 0 {
                let y = ui.cursor().top();
                ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, t.dialog_rule));
            }
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 4.0);
                    let (s, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                    square(ui, s.center(), if r.said.error { t.error } else { t.warning });
                    let column = |ui: &mut egui::Ui, w: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_width(w);
                            add(ui);
                        });
                    };
                    column(ui, PARTS, &mut |ui| {
                        ui.add(egui::Label::new(RichText::new(named(&r.said.parts)).strong()).wrap());
                    });
                    column(ui, w - 24.0 - 16.0 - PARTS - FIX - 30.0, &mut |ui| {
                        ui.add(egui::Label::new(&r.said.text).wrap());
                        ui.add(egui::Label::new(RichText::new(&r.said.more).color(t.text_dim)).wrap());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if button(ui, r.said.fix.label()).clicked() {
                            *act = Some(Act::Fix(i));
                        }
                    });
                });
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the command never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_wrong_parts_list_is_written_only_after_export_anyway() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        for (id, params) in [
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": "R1", "value": "10k"})),
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "3000mil"], "designator": "R2", "value": "10k"})),
            ("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})),
            ("pcb.update_from_schematic", json!({})),
        ] {
            shell.session.run(id, params).unwrap();
        }
        // R1 is deleted from the schematic and still on the board.
        shell.session.project.sheets[0].items.remove(0);
        let path = std::env::temp_dir().join(format!("cc-export-anyway-{}.csv", std::process::id()));
        for anyway in [false, true] {
            shell.engine_job("reports.export_csv", json!({"path": path}), |shell, v| shell.messages.push(format!("then {}", v.is_some())));
            finish(&ctx, &mut shell);
            assert!(shell.stopped.is_some() && !path.exists(), "it asks first");
            assert!(!shell.messages.last().is_some_and(|m| m.starts_with("then")), "what follows waits for the answer");
            shell.export_anyway_answer(anyway);
            finish(&ctx, &mut shell);
            assert!(shell.stopped.is_none());
            assert_eq!(path.exists(), anyway);
            assert_eq!(shell.messages.last(), Some(&format!("then {anyway}")));
            shell.messages.push("next".into());
        }
        assert!(std::fs::read_to_string(&path).unwrap().contains("R1"));
        std::fs::remove_file(&path).unwrap();
    }

    /// One question for the whole job, and nothing said again once it is answered.
    #[test]
    fn copper_the_import_could_not_hold_is_asked_about_once_and_not_warned_of_after() {
        const HELD: &str = "L.PcbDoc: 1 pad with a square hole (J1.1)";
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        shell.session.project.boards[0].not_held = vec![HELD.into()];
        let dir = std::env::temp_dir().join(format!("cc-export-held-{}", std::process::id()));
        for (command, folder) in [("outjob.run", "dir"), ("export.gerbers", "dir"), ("export.kicad", "dir"), ("export.ipc2581", "path")] {
            let to = dir.join(command);
            shell.engine_job(command, json!({folder: to}), |shell, v| shell.transfer_warnings("Exported", "Test", &v.unwrap()));
            finish(&ctx, &mut shell);
            assert!(shell.stopped.is_some() && !to.exists(), "{command} asks first");
            let from = shell.messages.len();
            let found = shell.stopped.as_ref().unwrap().find(&mut shell.session);
            assert!(found.held == [HELD] && found.rows.is_empty());
            shell.export_anyway_answer(true);
            finish(&ctx, &mut shell);
            assert!(shell.stopped.is_none() && to.exists(), "{command} is written");
            let said: Vec<&String> = shell.messages.items[from..].iter().map(|m| &m.text).filter(|t| t.contains("square hole")).collect();
            assert!(said.is_empty(), "{command}: {said:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
