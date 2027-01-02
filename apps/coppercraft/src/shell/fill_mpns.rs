//! The "Fill in MPNs" dialog of the BOM tab: what would be filled, what stays as it is, and the
//! one command that fills in the listed parts.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::Shell;
use egui::{RichText, Ui};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

/// What the last preview found, while the dialog is open.
#[derive(Default)]
pub struct State {
    pub(super) preview: Option<Preview>,
}

#[derive(Clone)]
pub(super) struct Filled {
    pub(super) designators: Vec<String>,
    pub(super) value: String,
    pub(super) package: String,
    pub(super) mpn: String,
    pub(super) manufacturer: String,
    /// What the MPN is rated for: a part that states no voltage gets one all the same.
    pub(super) ratings: String,
}

#[derive(Clone)]
pub(super) struct Left {
    pub(super) designators: Vec<String>,
    pub(super) why: String,
}

pub(super) struct Preview {
    pub(super) filled: Vec<Filled>,
    pub(super) left: Vec<Left>,
    /// The designators to give the fill command, exactly as preview listed them.
    pub(super) designators: Vec<String>,
    pub(super) error: Option<String>,
}

impl Preview {
    fn read(v: &Value) -> Preview {
        let mut designators: Vec<String> = vec![];
        let mut filled: Vec<Filled> = vec![];
        for f in v["filled"].as_array().into_iter().flatten() {
            let d = f["designator"].as_str().unwrap_or_default().trim();
            let mpn = f["mpn"].as_str().unwrap_or_default().trim();
            if d.is_empty() || mpn.is_empty() {
                continue;
            }
            if !designators.iter().any(|x| x.eq_ignore_ascii_case(d)) {
                designators.push(d.to_string());
            }
            let value = f["value"].as_str().unwrap_or_default().trim().to_string();
            let package = f["package"].as_str().unwrap_or_default().trim().to_string();
            let manufacturer = f["manufacturer"].as_str().unwrap_or_default().trim().to_string();
            let ratings = f["ratings"].as_str().unwrap_or_default().to_string();
            match filled.iter_mut().find(|r| r.value == value && r.package == package && r.mpn.eq_ignore_ascii_case(mpn)) {
                // One entry is one part, and parts not numbered yet share the name "R?".
                Some(r) => r.designators.push(d.to_string()),
                None => filled.push(Filled { designators: vec![d.to_string()], value, package, mpn: mpn.to_string(), manufacturer, ratings }),
            }
        }
        let left: Vec<Left> = v["left"].as_array().into_iter().flatten().filter_map(|l| {
            let designators: Vec<String> = l["designators"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let why = l["why"].as_str()?.to_string();
            (!designators.is_empty()).then_some(Left { designators, why })
        }).collect();
        Preview { filled, left, designators, error: None }
    }

    fn failed(error: String) -> Preview {
        Preview { filled: vec![], left: vec![], designators: vec![], error: Some(error) }
    }

    fn can_fill(&self) -> bool {
        self.error.is_none() && !self.filled.is_empty()
    }
}

fn reason(why: &str) -> String {
    let mut s = why.trim().to_string();
    if !s.ends_with('.') {
        s.push('.');
    }
    s
}

fn filled_list(ui: &mut Ui, rows: &[Filled]) {
    egui::Grid::new("fill_mpns_filled").num_columns(6).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
        for head in ["Designators", "Value", "Package", "MPN", "Ratings", "Manufacturer"] {
            ui.strong(head);
        }
        ui.end_row();
        for r in rows {
            // Laid out here so a long list wraps and a short one stays in line with its row.
            let font = egui::TextStyle::Body.resolve(ui.style());
            let color = ui.visuals().text_color();
            let names = ui.painter().layout(r.designators.join(", "), font, color, 260.0);
            ui.label(names);
            ui.label(&r.value);
            ui.label(&r.package);
            ui.label(&r.mpn);
            ui.label(&r.ratings);
            ui.label(&r.manufacturer);
            ui.end_row();
        }
    });
}

fn left_list(ui: &mut Ui, rows: &[Left]) {
    if rows.is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Left as they are").strong());
    for l in rows {
        ui.add(egui::Label::new(format!("{}: {}", l.designators.join(", "), reason(&l.why))).wrap());
    }
}

impl Shell {
    /// Run the preview and open the dialog. Nothing in the design changes.
    pub(super) fn fill_mpns_open(&mut self) {
        let mut draft = self.session.clone();
        self.fill_mpns.preview = Some(match draft.run("sch.component.fill_mpns", json!({"preview": true})) {
            Ok(v) => Preview::read(&v),
            Err(e) => Preview::failed(e.to_string()),
        });
    }

    pub(super) fn fill_mpns_cancel(&mut self) {
        self.fill_mpns.preview = None;
    }

    /// Fill in exactly the parts preview listed, in one undo step.
    pub(super) fn fill_mpns_apply(&mut self) {
        let Some(preview) = self.fill_mpns.preview.take() else { return };
        if !preview.can_fill() {
            return;
        }
        self.engine("sch.component.fill_mpns", json!({"designators": preview.designators}));
    }

    pub(super) fn fill_mpns_dialog(&mut self, ctx: &egui::Context) {
        let Some(preview) = self.fill_mpns.preview.take() else { return };
        let can_fill = preview.can_fill();
        let has_board = !self.session.project.boards.is_empty();
        let parts = preview.filled.iter().map(|r| r.designators.len()).sum::<usize>();
        let subtitle = if can_fill { format!("{parts} part{} to fill in", if parts == 1 { "" } else { "s" }) } else { String::new() };
        let (mut fill, mut close) = (false, false);
        let shown = Popup { id: "fill_mpns", title: "Fill in MPNs", subtitle: &subtitle, size: Size::Medium }.show(ctx, |ui, part| match part {
            Part::Body => {
                if let Some(error) = &preview.error {
                    ui.colored_label(Tokens::get().error, error);
                    return;
                }
                if preview.filled.is_empty() {
                    ui.add(egui::Label::new("Nothing to fill in: no part's value and package decide an MPN.").wrap());
                } else {
                    filled_list(ui, &preview.filled);
                    if has_board {
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(RichText::new("The board keeps its old fields until the next Update PCB.").weak()).wrap());
                    }
                }
                left_list(ui, &preview.left);
            }
            Part::Buttons => {
                if can_fill {
                    fill |= main_button(ui, "Fill in", true).clicked();
                    close |= button(ui, "Cancel").clicked();
                } else {
                    close |= button(ui, "Close").clicked();
                }
            }
            Part::Status => {}
        });
        if fill || (shown.enter && can_fill) {
            self.fill_mpns.preview = Some(preview);
            self.fill_mpns_apply();
        } else if close || shown.close || (shown.enter && !can_fill) {
            self.fill_mpns_cancel();
        } else {
            self.fill_mpns.preview = Some(preview);
        }
    }
}
