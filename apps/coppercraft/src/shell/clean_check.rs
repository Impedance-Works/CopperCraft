//! A check the person started that finds nothing says so in a small popup over the canvas, with a
//! short celebration, instead of opening its report (#1170).

use super::{Shell, dialog, drc_doc::{PASS, Report}};
use coppercraft_connect::erc_options::ErcOptions;
use egui::{Align2, Color32, Id, Key, Modifiers, Order, Pos2, Rect, RichText, Sense, Stroke, vec2};
use serde_json::Value;

/// Seconds the popup stays, and the celebration takes.
const STAYS: f64 = 3.0;
const ANIMATES: f64 = 0.8;
/// The tick when violations are waived.
const WAIVED: Color32 = Color32::from_rgb(0xf2, 0xc5, 0x2e);

pub(super) struct Clean {
    /// What "Open Report" shows.
    report: Report,
    /// Violations the person has waived, which the popup counts.
    waived: usize,
    /// When it was first drawn; None before that.
    since: Option<f64>,
}

fn listed(v: &Value, key: &str) -> usize {
    v[key].as_array().map_or(0, Vec::len)
}

/// Whether a `pcb.drc` result has nothing to report: no violation that is not waived, nothing cut short
/// or only judged roughly, and at least one rule checked.
fn drc_clean(v: &Value) -> bool {
    v["count"] == 0
        && listed(v, "violations") == 0
        && v["capped"] != true
        && v["judged_by_box"].is_null()
        && coppercraft_engine::commands::drc_report::evaluated(v).is_some_and(|r| !r.is_empty())
}

impl Shell {
    /// The result of a DRC the person started: the popup when it is clean, else its report.
    pub(super) fn drc_result(&mut self, board: usize, v: &Value) {
        let report = self.drc_report(board, v);
        self.check_result(report, drc_clean(v).then(|| listed(v, "waived")));
    }

    /// The same for ERC (run with `show_suppressed`).
    pub(super) fn erc_result(&mut self, v: &Value) {
        let report = self.erc_report(v);
        let project = &self.session.project;
        let clean = listed(v, "violations") == 0 && !project.sheets.is_empty() && ErcOptions::from_params(&project.params).reports_any();
        self.check_result(report, clean.then(|| listed(v, "suppressed")));
    }

    /// `clean`: how many violations are waived, when there is nothing else; else None.
    fn check_result(&mut self, report: Report, clean: Option<usize>) {
        let Some(waived) = clean else { return self.add_check_report(report) };
        // A report tab left from an earlier run stays where it is, but never shows old violations.
        self.refresh_check_report(&report);
        self.clean = Some(Clean { report, waived, since: None });
    }

    /// Esc or Enter puts the popup away, before the canvas sees the key.
    pub(super) fn clean_keys(&mut self, ctx: &egui::Context) {
        if self.clean.as_ref().is_some_and(|c| c.since.is_some()) && !ctx.text_edit_focused() {
            let pressed = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape) | i.consume_key(Modifiers::NONE, Key::Enter));
            if pressed {
                self.clean = None;
            }
        }
    }

    /// The popup, in the middle of `work`. It takes no clicks outside itself.
    pub(super) fn clean_popup(&mut self, ctx: &egui::Context, work: Rect) {
        let Some(c) = self.clean.as_mut() else { return };
        let now = ctx.input(|i| i.time);
        // A click that was already under way when it appeared does not count.
        let fresh = c.since.is_none();
        let age = now - *c.since.get_or_insert(now);
        // Longer when there is a sentence to read.
        let stays = if c.report.note.is_empty() { STAYS } else { 2.0 * STAYS };
        if age >= stays {
            self.clean = None;
            return;
        }
        let (title, checked) = if c.report.erc {
            ("No ERC Errors Detected", counted(self.session.project.sheets.len(), "sheet"))
        } else {
            ("No DRC Errors Detected", counted(c.report.evaluated.len(), "rule"))
        };
        let waived = (c.waived > 0).then(|| format!("{} waived", counted(c.waived, "violation")));
        // What the check could not judge: an ERC has no such thing.
        let note = c.report.note.clone();
        let mut open = false;
        egui::Area::new(Id::unique("clean-check")).order(Order::Foreground).fade_in(false).pivot(Align2::CENTER_CENTER).fixed_pos(work.center()).show(ctx, |ui| {
            let t = solidcraft_theme::Tokens::get();
            dialog::frame().inner_margin(20).show(ui, |ui| {
                ui.set_width(240.0);
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(72.0, 60.0), Sense::hover());
                    // Yellow says there is something behind it: waived violations, or something not checked.
                    let colour = if waived.is_some() || !note.is_empty() { WAIVED } else { PASS };
                    let sparks = [PASS, ui.visuals().hyperlink_color, ui.visuals().warn_fg_color];
                    tick(ui.painter(), rect.center(), (age / ANIMATES).min(1.0) as f32, colour, sparks);
                    ui.label(RichText::new(title).size(t.font_heading).strong().color(t.text));
                    ui.label(RichText::new(format!("{checked} checked")).size(t.font_small).color(t.text_dim));
                    if let Some(waived) = waived {
                        ui.label(RichText::new(waived).size(t.font_small).color(colour));
                    }
                    if !note.is_empty() {
                        ui.label(RichText::new(note).size(t.font_small).color(ui.visuals().warn_fg_color));
                    }
                    ui.add_space(t.space_6);
                    open = ui.link("Open Report").clicked();
                });
            });
        });
        if open && let Some(c) = self.clean.take() {
            self.add_check_report(c.report);
        } else if !fresh && ctx.input(|i| i.pointer.any_click()) {
            self.clean = None;
        } else if age < ANIMATES {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(stays - age));
        }
    }
}

fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// A ring and a tick that draw themselves, `done` from 0 to 1, and sparks that are gone at 1.
fn tick(p: &egui::Painter, c: Pos2, done: f32, colour: Color32, sparks: [Color32; 3]) {
    let part = |from: f32, to: f32| ((done - from) / (to - from)).clamp(0.0, 1.0);
    let ring = part(0.0, 0.45);
    let arc: Vec<Pos2> = (0..=48).map(|i| c + 22.0 * egui::Vec2::angled((i as f32 / 48.0 * ring - 0.25) * std::f32::consts::TAU)).collect();
    p.add(egui::Shape::line(arc, Stroke::new(2.5, colour)));
    let points = [c + vec2(-10.0, 0.0), c + vec2(-3.0, 8.0), c + vec2(11.0, -7.0)];
    let (down, up) = (part(0.3, 0.5), part(0.5, 0.75));
    let stroke = Stroke::new(3.5, colour);
    if down > 0.0 {
        p.line_segment([points[0], points[0].lerp(points[1], down)], stroke);
    }
    if up > 0.0 {
        p.line_segment([points[1], points[1].lerp(points[2], up)], stroke);
    }
    let fly = part(0.55, 1.0);
    if fly > 0.0 && fly < 1.0 {
        for i in 0..8 {
            let d = egui::Vec2::angled((i as f32 + 0.5) / 8.0 * std::f32::consts::TAU);
            let from = 25.0 + 9.0 * fly;
            let colour = sparks[i % sparks.len()].gamma_multiply(1.0 - fly * fly);
            p.line_segment([c + from * d, c + (from + 6.0 * (1.0 - fly) + 1.0) * d], Stroke::new(2.0, colour));
        }
    }
}

#[cfg(test)]
mod tests;
