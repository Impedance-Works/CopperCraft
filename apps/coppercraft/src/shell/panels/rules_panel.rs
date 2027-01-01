//! PCB Rules and Violations: the classes of rule, the rules of the picked class and what breaks
//! them. Rules are changed in the Rules Editor; a violation is waived here, with a reason.

use super::found::{Checked, length};
use super::pcb_panel::pick_chips;
use super::{Shell, Ui, query};
use crate::shell::dialog::{Kept, take_enter};
use crate::shell::panel_parts::{CONTROL, Col, More, Table, button, dim, empty, height_left, main_button, section};
use crate::shell::panel_rows::{NOTE, ROW};
use crate::shell::prop_rows;
use crate::shell::rules_editor::kinds;
use coppercraft_model::geom::Rect as GRect;
use coppercraft_model::pcb::{self, RuleKind};
use egui::{Color32, Rect, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::rc::Rc;

/// The least width with the three lists side by side.
const WIDE: f32 = 860.0;
const PAD: f32 = 12.0;

/// A row of the class list. The first is all of them, with no name.
pub(super) struct Class {
    name: String,
    kind: Option<RuleKind>,
    /// Its rules, as places in the board's list.
    rules: Vec<usize>,
    violations: usize,
}

/// The board as edited, the check, the class and the rule, and whether waived ones are listed.
type ShownKey = (u64, usize, u64, String, Option<String>, bool);

/// What the panel remembers. The lists are worked out again only when the design, the check or
/// what is picked changes.
#[derive(Default)]
pub struct RulesPanel {
    /// The class that is picked; empty is all of them.
    class: String,
    rule: Option<String>,
    picked: Option<usize>,
    /// The violation being waived, the reason typed so far, and the check it belongs to.
    waiving: Option<(usize, String, u64)>,
    show_waived: bool,
    classes: Kept<(u64, usize, u64), Rc<Vec<Class>>>,
    shown: Kept<ShownKey, Rc<Vec<usize>>>,
}

/// The classes with rules or violations, in the Rules Editor's order.
fn classes(b: &pcb::Board, checked: Option<&Checked>) -> Vec<Class> {
    let found = |name: &str| checked.and_then(|c| c.classes.get(name)).copied().unwrap_or(0);
    let mut out = vec![Class { name: String::new(), kind: None, rules: (0..b.rules.len()).collect(), violations: checked.map_or(0, Checked::total) }];
    for (cat, _) in kinds::CATEGORIES {
        for kind in kinds::kinds_of(*cat, &b.rules) {
            let name = kinds::label(&kind).to_string();
            let rules: Vec<usize> = (0..b.rules.len()).filter(|&i| b.rules[i].kind() == kind).collect();
            let violations = found(&name);
            if !rules.is_empty() || violations > 0 {
                out.push(Class { name, kind: Some(kind), rules, violations });
            }
        }
    }
    // What the check finds with no rule behind it, such as copper in a keepout.
    for (name, &violations) in checked.iter().flat_map(|c| &c.classes) {
        if !out.iter().any(|c| c.name == *name) {
            out.push(Class { name: name.clone(), kind: None, rules: vec![], violations });
        }
    }
    out
}

fn applies_to(r: &pcb::Rule) -> String {
    if r.kind().is_binary() { format!("{} to {}", r.scope1(), r.scope2()) } else { r.scope1().to_string() }
}

/// What was asked for while drawing.
enum Act {
    Go(usize),
    Waive(usize, String),
    Restore(usize),
}

impl Shell {
    pub(super) fn pn_rules(&mut self, ui: &mut Ui) {
        let Some(bi) = self.board_index().filter(|&b| self.session.project.boards.get(b).is_some()) else {
            return empty(ui, "No board open", "Open a PCB document to see its design rules and what breaks them.", |_| ());
        };
        self.rules_bar(ui, bi);
        let mut full = ui.available_rect_before_wrap();
        full.set_height(height_left(ui, 0.0) + crate::shell::panel_parts::soon_room());
        if full.width() < WIDE {
            self.rule_classes(ui, bi, 7.0 * ROW);
            self.rules_in(ui, bi, 4.0 * ROW);
            let left = height_left(ui, 0.0) + crate::shell::panel_parts::soon_room();
            return self.violations(ui, bi, left.max(9.0 * ROW), false);
        }
        full.set_height(full.height().max(8.0 * ROW));
        ui.allocate_rect(full, egui::Sense::hover());
        let edges = [full.left(), full.left() + full.width() * 0.25, full.left() + full.width() * 0.55, full.right()];
        for (i, x) in edges.windows(2).enumerate() {
            let at = Rect::from_x_y_ranges(x[0] + if i > 0 { PAD } else { 0.0 }..=x[1] - if i < 2 { PAD } else { 0.0 }, full.y_range());
            if i > 0 {
                ui.painter().vline(x[0], full.y_range(), Stroke::new(1.0, Tokens::get().dialog_rule));
            }
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(("rules column", i)));
            match i {
                0 => self.rule_classes(ui, bi, at.height() - CONTROL - 4.0),
                1 => self.rules_in(ui, bi, at.height() - 2.0 * CONTROL - 16.0),
                _ => self.violations(ui, bi, at.height(), true),
            }
        }
    }

    /// Run the check, when it last ran, and what picking a violation does.
    fn rules_bar(&mut self, ui: &mut Ui, bi: usize) {
        let when = self.pn.checked.as_ref().filter(|c| c.board == bi).map(|c| crate::shell::msgs::checked_at(c.secs));
        let run = |ui: &mut Ui| {
            let run = main_button(ui, "Run Design Rule Check", "Check the board against its rules", 150.0);
            if let Some(when) = &when {
                ui.label(egui::RichText::new(when).size(NOTE).color(Tokens::get().form_dim));
            }
            run
        };
        let picks = &mut self.pn.picks.0[query::BOARD];
        let wide = ui.available_width() >= WIDE;
        let clicked = ui.horizontal_wrapped(|ui| {
            let clicked = run(ui);
            if wide {
                ui.add_space((ui.available_size_before_wrap().x - 420.0).max(0.0));
                pick_chips(ui, picks);
                picks.others.choose(ui, 192.0);
            }
            clicked
        }).inner;
        if !wide {
            ui.horizontal_wrapped(|ui| pick_chips(ui, picks));
            picks.others.choose(ui, ui.available_width());
        }
        crate::shell::panel_parts::rule(ui);
        if clicked {
            self.run_drc_then(bi, false, |_, _| {});
        }
    }

    /// The last check, if it is of this board as it is now.
    fn checked_now(&self, bi: usize) -> Option<Rc<Checked>> {
        self.pn.checked.clone().filter(|c| c.board == bi && c.edits == self.session.edits)
    }

    fn classes_kept(&mut self, bi: usize) -> Rc<Vec<Class>> {
        let checked = self.checked_now(bi);
        let b = &self.session.project.boards[bi];
        let key = (self.session.edits, bi, checked.as_ref().map_or(0, |c| c.serial));
        let list = self.pn.rules.classes.get(key, || Rc::new(classes(b, checked.as_deref()))).clone();
        if !list.iter().any(|c| c.name == self.pn.rules.class) {
            self.pn.rules.class.clear();
        }
        list
    }

    fn rule_classes(&mut self, ui: &mut Ui, bi: usize, height: f32) {
        let list = self.classes_kept(bi);
        let checked = coppercraft_drc::checked_rule_count(&self.session.project.boards[bi]);
        section(ui, &format!("Rule classes ({checked} checked)"), None, None);
        let known = self.checked_now(bi).is_some();
        let cols = [Col { title: "Class", width: 0.0, right: false }, Col { title: "All rules", width: 58.0, right: true }, Col { title: "Violations", width: 64.0, right: true }];
        let cell = |i: usize, c: usize| {
            let class = &list[i];
            match c {
                0 if i == 0 => "All rules".into(),
                0 => class.name.clone(),
                1 => class.rules.len().to_string(),
                _ if known => class.violations.to_string(),
                _ => String::new(),
            }
        };
        let t = Tokens::get();
        let ink = |i: usize, c: usize| (c == 2).then(|| if list[i].violations > 0 { t.error } else { t.form_dim });
        let now = &self.pn.rules.class;
        let table = Table { id: "rule_classes", cols: &cols, rows: list.len(), tip: "", selected: |i: usize| list[i].name == *now, cell };
        if let Some((i, _)) = table.show_more(ui, height, None, More { ink: Some(&ink), ..Default::default() }).picked {
            let p = &mut self.pn.rules;
            (p.class, p.rule, p.picked, p.waiving) = (list[i].name.clone(), None, None, None);
        }
    }

    fn rules_in(&mut self, ui: &mut Ui, bi: usize, height: f32) {
        let list = self.classes_kept(bi);
        let class = list.iter().find(|c| c.name == self.pn.rules.class).unwrap_or(&list[0]);
        let title = if class.name.is_empty() { "Rules (all)".into() } else { format!("Rules in {} (all)", class.name) };
        section(ui, &title, Some(class.rules.len()), None);
        let (b, mm) = (&self.session.project.boards[bi], self.units_mm);
        // One rule is the one meant.
        let now = self.pn.rules.rule.as_deref().or_else(|| match class.rules.as_slice() {
            [one] => Some(b.rules[*one].name()),
            _ => None,
        });
        let cols = [Col { title: "Name", width: 0.0, right: false }, Col { title: "Applies to", width: 0.0, right: false }, Col { title: "Limit", width: 84.0, right: true }, Col { title: "On", width: 26.0, right: false }];
        let cell = |i: usize, c: usize| {
            let r = &b.rules[class.rules[i]];
            match c {
                0 => r.name().to_string(),
                1 => applies_to(r),
                2 if r.enabled() => kinds::summary(r, mm),
                2 => String::new(),
                _ => if r.enabled() { "Yes" } else { "No" }.into(),
            }
        };
        let mut open = None;
        let mut row = |_: &mut Ui, i: usize, r: &egui::Response| {
            if r.double_clicked() {
                open = Some(i);
            }
        };
        let rows = class.rules.len();
        // The button stays under the last rule, or under what fits.
        let height = height.min((rows.max(1) + 1) as f32 * ROW);
        let done = Table { id: "rules_in_class", cols: &cols, rows, tip: "Double-click to edit it in the Rules Editor", selected: |i: usize| Some(b.rules[class.rules[i]].name()) == now, cell }
            .show_more(ui, height, None, More { row: Some(&mut row), ..Default::default() });
        ui.add_space(6.0);
        let name = |i: usize| b.rules[class.rules[i]].name().to_string();
        let edit = button(ui, "Edit in the Rules Editor", "Design > Rules: change, add and delete rules").clicked().then(|| now.map(String::from)).or(open.map(|i| Some(name(i))));
        let picked = done.picked.map(|(i, _)| name(i));
        if let Some(rule) = picked {
            let p = &mut self.pn.rules;
            // A click on the picked rule lets go of it.
            p.rule = Some(rule).filter(|r| p.rule.as_ref() != Some(r) || edit.is_some());
            (p.picked, p.waiving) = (None, None);
        }
        if let Some(rule) = edit {
            self.open_rules_editor_at(bi, class.kind.clone(), rule.as_deref());
        }
    }

    fn violations(&mut self, ui: &mut Ui, bi: usize, height: f32, wide: bool) {
        let bottom = ui.cursor().top() + height;
        let Some(checked) = self.checked_now(bi) else {
            section(ui, "Violations", None, None);
            let changed = self.pn.checked.as_ref().is_some_and(|c| c.board == bi);
            return dim(ui, if changed { "The board has changed since this check: run Design Rule Check again." } else { "Run Design Rule Check to list what breaks the rules." });
        };
        let p = &mut self.pn.rules;
        if p.waiving.as_ref().is_some_and(|(_, _, serial)| *serial != checked.serial) {
            p.waiving = None;
        }
        let waived = checked.waived;
        let show = p.show_waived && waived > 0;
        let key = (checked.edits, bi, checked.serial, p.class.clone(), p.rule.clone(), show);
        let shown = p.shown.get(key, || {
            let holds = |f: &super::found::Found| (show || f.waived.is_none()) && (p.class.is_empty() || f.class == p.class) && (p.rule.is_none() || f.rule == p.rule);
            Rc::new((0..checked.found.len()).filter(|&i| holds(&checked.found[i])).collect())
        }).clone();
        // The true count of the class; a rule or the waived ones are counted from the list.
        let total = match (&p.rule, p.class.as_str()) {
            (None, "") if !show => checked.total(),
            (None, class) if !show => checked.classes.get(class).copied().unwrap_or(0),
            _ => shown.len(),
        };
        let link = if p.show_waived { "Hide waived".into() } else { format!("Show {waived} waived") };
        if section(ui, "Violations", Some(total), (waived > 0).then_some((link.as_str(), "Violations that were accepted with a reason"))) {
            p.show_waived = !p.show_waived;
        }
        if shown.is_empty() {
            return dim(ui, if checked.total() == 0 { "No violations" } else { "No violations of these rules" });
        }
        let act = self.violation_rows(ui, &checked, &shown, bottom, wide);
        if total > shown.len() {
            dim(ui, &format!("Showing {} of {total}. Board Options sets how many are listed.", shown.len()));
        }
        let act = act.or_else(|| self.waive_reason(ui));
        match act {
            Some(Act::Go(i)) => self.pn_zoom_to(GRect::new(checked.found[i].at, checked.found[i].at).inflate(1_000_000)),
            Some(Act::Waive(i, reason)) => self.waive(bi, i, &reason),
            Some(Act::Restore(i)) => self.restore(bi, &checked.found[i].raw),
            None => {}
        }
    }

    fn violation_rows(&mut self, ui: &mut Ui, checked: &Checked, shown: &[usize], bottom: f32, wide: bool) -> Option<Act> {
        let (mm, bi) = (self.units_mm, checked.board);
        let mut cols = vec![Col { title: "Problem", width: 0.0, right: false }, Col { title: "Is", width: 68.0, right: true }, Col { title: "Should be", width: 84.0, right: true }];
        if wide {
            cols.push(Col { title: "Layer", width: 100.0, right: false });
        }
        let cell = |i: usize, c: usize| {
            let f = &checked.found[shown[i]];
            match c {
                0 => f.problem.clone(),
                1 => f.is.map_or_else(String::new, |nm| length(nm, mm)),
                2 => f.should_be(mm),
                _ => f.layer.clone(),
            }
        };
        let ink = |i: usize, _| checked.found[shown[i]].waived.is_some().then(|| Tokens::get().form_dim) as Option<Color32>;
        let (mut act, mut waiving) = (None, None);
        let mut row = |_: &mut Ui, i: usize, r: &egui::Response| {
            let (i, f) = (shown[i], &checked.found[shown[i]]);
            if r.double_clicked() {
                act = Some(Act::Go(i));
            }
            r.context_menu(|ui| {
                let fix = match f.raw["kind"].as_str() {
                    Some("pour_out_of_date") => Some("Repour the polygon instead"),
                    Some("pour_blocked") => Some("Move the polygon up in the pour order instead"),
                    _ => None,
                };
                let item = |ui: &mut Ui, on: bool, text: &str, tip: &str| {
                    let hit = ui.add_enabled(on, egui::Button::new(text)).on_hover_text(tip).on_disabled_hover_text(tip).clicked();
                    if hit {
                        ui.close();
                    }
                    hit
                };
                if item(ui, true, "Go To It", "Show it on the board") {
                    act = Some(Act::Go(i));
                }
                if f.waived.is_some() {
                    if item(ui, true, "Remove Waiver", "Count it as a violation again and run the check") {
                        act = Some(Act::Restore(i));
                    }
                } else if item(ui, fix.is_none(), "Waive...", fix.unwrap_or("Accept this violation, with a reason")) {
                    waiving = Some((i, String::new(), checked.serial));
                }
                if item(ui, true, "Copy", "Copy the full message") {
                    ui.ctx().copy_text(f.message().to_string());
                }
            });
            r.clone().on_hover_ui(|ui| {
                ui.set_max_width(420.0);
                ui.label(f.message());
                if let Some(reason) = &f.waived {
                    ui.weak(format!("Waived: {reason}"));
                } else if !f.layer.is_empty() {
                    ui.weak(&f.layer);
                }
            });
        };
        let picked = self.pn.rules.picked;
        // Room for the hint (two lines in a narrow panel) or the reason, and for what the list leaves out.
        let under = if wide { CONTROL + 10.0 } else { 2.0 * CONTROL + 14.0 } + if checked.total() > checked.found.len() - checked.waived { CONTROL } else { 0.0 };
        let height = (bottom - ui.cursor().top() - under).max(3.0 * ROW).min((shown.len() + 1) as f32 * ROW);
        let table = Table { id: "rule_violations", cols: &cols, rows: shown.len(), tip: "", selected: |i: usize| picked == Some(shown[i]), cell };
        let done = table.show_more(ui, height, None, More { ink: Some(&ink), row: Some(&mut row), ..Default::default() });
        if let Some((i, _)) = done.picked {
            let i = shown[i];
            self.pn.rules.picked = Some(i);
            let (sels, ids) = checked.found[i].objects(&self.session.project.boards[bi], bi);
            if self.pn.picks.0[query::BOARD].clear {
                self.set_net_hl(None);
                self.pn.lit = None;
            }
            self.pn_light(bi, ids.clone());
            self.pcb_go(bi, sels, &ids);
        }
        if let Some(w) = waiving {
            (self.pn.rules.picked, self.pn.rules.waiving) = (Some(w.0), Some(w));
        }
        act
    }

    /// The hint under the violations, or the reason a violation is waived for being typed.
    fn waive_reason(&mut self, ui: &mut Ui) -> Option<Act> {
        ui.add_space(4.0);
        let Some((i, reason, _)) = &mut self.pn.rules.waiving else {
            dim(ui, "Double-click a problem to go to it. Right-click to waive it with a reason.");
            return None;
        };
        let (mut waive, mut cancel) = (false, false);
        ui.horizontal(|ui| {
            let room = (ui.available_width() - 160.0).max(80.0);
            let r = prop_rows::entry(ui, vec2(room, CONTROL), reason, "Why is this violation acceptable?", false);
            if !r.has_focus() && reason.is_empty() && !r.lost_focus() {
                r.request_focus();
            }
            waive = take_enter(ui, &r);
            waive |= ui.add_enabled_ui(!reason.trim().is_empty(), |ui| button(ui, "Waive", "Accept it: the check no longer counts it").clicked()).inner;
            cancel = button(ui, "Cancel", "Keep it as a violation").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        let act = (waive && !reason.trim().is_empty()).then(|| Act::Waive(*i, std::mem::take(reason)));
        if act.is_some() || cancel {
            self.pn.rules.waiving = None;
        }
        act
    }

    /// List a waived violation again.
    fn restore(&mut self, bi: usize, raw: &Value) {
        if self.engine("pcb.drc.unwaive", json!({"board": bi, "violation": raw})).is_some() {
            self.run_drc_then(bi, false, |_, _| {});
        }
    }

    /// Waive violation `i` of the last check. Nothing on the board moved, so the check still holds
    /// without it and does not run again.
    fn waive(&mut self, bi: usize, i: usize, reason: &str) {
        let Some(raw) = self.pn.checked.as_ref().and_then(|c| c.found.get(i)).map(|f| f.raw.clone()) else { return };
        if self.engine("pcb.drc.waive", json!({"board": bi, "violation": raw, "reason": reason})).is_none() {
            return;
        }
        let (edits, seen) = (self.session.edits, super::Seen::of(&self.session));
        self.pn.rules.picked = None;
        if let Some(c) = self.pn.checked.as_mut().map(Rc::make_mut) {
            let Some((at, warning)) = c.found.get(i).map(|f| (f.at, f.warning)) else { return };
            c.waive(i, reason.trim(), edits);
            self.pn.marks.waived(seen, self.session.project.boards[bi].id.0, warning);
            self.drop_finding(bi, at, raw["message"].as_str().unwrap_or_default());
            if let Some(r) = self.check_reports.iter_mut().find(|r| !r.erc && r.board == bi) {
                r.waive(&raw);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::DocKind;
    use egui::{Event, pos2};

    fn board(ctx: &egui::Context) -> Shell {
        let mut shell = Shell::new(ctx, None);
        shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board");
        shell
    }

    /// Everything the panel writes, with where it is.
    fn frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
        let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1300.0, 420.0)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| shell.pn_rules(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.job.text.clone(), t.galley.rect.translate(t.pos.to_vec2()))),
            _ => None,
        }).collect()
    }

    fn text(ctx: &egui::Context, shell: &mut Shell) -> String {
        (0..3).map(|_| frame(ctx, shell, vec![])).next_back().unwrap().into_iter().map(|t| t.0).collect::<Vec<_>>().join("\n")
    }

    fn click(ctx: &egui::Context, shell: &mut Shell, on: &str) {
        let all = frame(ctx, shell, vec![]);
        let at = all.iter().find(|t| t.0 == on).unwrap_or_else(|| panic!("no {on:?} in {all:?}")).1.center();
        frame(ctx, shell, vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(ctx, shell, vec![Event::PointerButton { pos: at, pressed, button: egui::PointerButton::Primary, modifiers: Default::default() }]);
        }
    }

    #[test]
    fn a_check_made_before_an_edit_or_in_another_project_is_not_shown_as_the_boards() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        const STALE: &str = "The board has changed since this check: run Design Rule Check again.";
        shell.run_drc_then(0, false, |_, _| {});
        assert!(text(&ctx, &mut shell).contains("No violations"));
        // Looking and selecting are not changes.
        shell.session.selection.clear();
        shell.dispatch("view.fit_document");
        assert!(text(&ctx, &mut shell).contains("No violations"));
        for net in ["A", "B"] {
            assert!(shell.engine("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "net": net})).is_some(), "{:?}", shell.messages.last());
        }
        let after = text(&ctx, &mut shell);
        assert!(!after.contains("No violations") && after.contains(STALE), "{after}");
        shell.run_drc_then(0, false, |_, _| {});
        let after = text(&ctx, &mut shell);
        assert!(!after.contains(STALE) && !after.contains("No violations") && after.contains(" is touching "), "a short is found: {after}");
        shell.new_project();
        shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let after = text(&ctx, &mut shell);
        assert!(!after.contains("No violations") && after.contains("Run Design Rule Check to list what breaks the rules."), "{after}");
    }

    /// Two tracks 0.05 mm apart, checked.
    fn too_close(ctx: &egui::Context) -> Shell {
        let mut shell = board(ctx);
        shell.engine("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        for (y, net) in [("5mm", "A"), ("5.25mm", "B")] {
            shell.engine("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", y], ["15mm", y]], "width": "0.2mm", "net": net})).unwrap();
        }
        shell.run_drc_then(0, false, |_, _| {});
        shell
    }

    #[test]
    fn a_violation_is_waived_in_the_panel_and_the_check_still_holds_without_it() {
        let ctx = egui::Context::default();
        let mut shell = too_close(&ctx);
        let checked = shell.pn.checked.clone().unwrap();
        let (i, total) = (checked.found.iter().position(|f| f.class == "Clearance").unwrap(), checked.total());
        let rows = |s: &Shell| s.messages.items.iter().filter(|m| m.kind == crate::shell::msgs::Kind::Drc && m.at.is_some()).count();
        let before = rows(&shell);
        shell.pn.rules.waiving = Some((i, "Same signal".into(), checked.serial));
        click(&ctx, &mut shell, "Waive");
        let now = shell.pn.checked.clone().unwrap();
        assert_eq!((now.total(), now.waived, now.edits), (total - 1, 1, shell.session.edits), "{:?}", shell.messages.last());
        assert_eq!(rows(&shell), before - 1);
        assert_eq!(shell.session.project.boards[0].options.as_ref().unwrap().waivers.len(), 1);
        let after = text(&ctx, &mut shell);
        assert!(!after.contains("Track on A and track on B") && after.contains("Show 1 waived"), "{after}");
        click(&ctx, &mut shell, "Show 1 waived");
        assert!(text(&ctx, &mut shell).contains("Track on A and track on B"));
        // A run says the same.
        shell.run_drc_then(0, false, |_, _| {});
        let again = shell.pn.checked.clone().unwrap();
        assert_eq!((again.total(), again.waived), (total - 1, 1));
    }

    #[test]
    fn waiving_every_finding_brings_the_status_bar_count_to_zero_at_once() {
        let ctx = egui::Context::default();
        let mut shell = too_close(&ctx);
        let v = shell.session.run("pcb.drc", json!({"board": 0})).unwrap();
        let report = shell.drc_report(0, &v);
        shell.add_check_report(report);
        shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb && d.board().is_some()).unwrap();
        let badge = |s: &mut Shell| {
            let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 40.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| s.status_bar(ui));
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|x| if let egui::Shape::Text(t) = &x.shape { Some(t.galley.job.text.clone()) } else { None }).find(|t| t.starts_with("DRC:")).unwrap_or_default()
        };
        assert_ne!(badge(&mut shell), "DRC: 0");
        while let Some(c) = shell.pn.checked.clone().filter(|c| c.total() > 0) {
            let i = c.found.iter().position(|f| f.waived.is_none()).expect("an open finding");
            shell.pn.rules.waiving = Some((i, "Accepted".into(), c.serial));
            click(&ctx, &mut shell, "Waive");
        }
        assert_eq!(badge(&mut shell), "DRC: 0");
    }

    #[test]
    fn a_new_check_drops_a_waiver_that_was_being_typed() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        shell.engine("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["80mm", "80mm"]})).unwrap();
        for k in 0..5 {
            let y = format!("{}mm", 5 + 10 * k);
            let y2 = format!("{}.25mm", 5 + 10 * k);
            for (y, net) in [(&y, "A"), (&y2, "B")] {
                shell.engine("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", y], ["15mm", y]], "width": "0.2mm", "net": net})).unwrap();
            }
        }
        shell.run_drc_then(0, false, |_, _| {});
        let before = shell.pn.checked.clone().unwrap();
        assert!(before.found.len() >= 5, "{:?}", before.found.len());
        shell.pn.rules.waiving = Some((4, "For now".into(), before.serial));
        let seen = super::super::Seen::of(&shell.session);
        let v = shell.session.run("pcb.drc", json!({"board": 0, "limit": 1})).unwrap();
        shell.keep_check(Some(0), seen, &v);
        let after = shell.pn.checked.clone().unwrap();
        assert_eq!(after.found.len(), 1);
        let shown = text(&ctx, &mut shell);
        assert!(shell.pn.rules.waiving.is_none(), "the old waive box is dropped when the list is replaced");
        assert!(!shown.contains("For now"), "{shown}");
        shell.pn.rules.waiving = Some((0, "Acceptable".into(), after.serial));
        click(&ctx, &mut shell, "Waive");
        assert_eq!(shell.pn.checked.clone().unwrap().waived, 1);
    }

    #[test]
    fn the_rules_editor_opens_at_the_picked_rule_and_the_panel_changes_none() {
        let ctx = egui::Context::default();
        let mut shell = too_close(&ctx);
        shell.engine("rules.set", json!({"board": 0, "kind": "Clearance", "name": "Mains", "values": {"GAP": "3mm"}})).unwrap_or_else(|| panic!("{:?}", shell.messages.last()));
        let edits = shell.session.edits;
        click(&ctx, &mut shell, "Clearance");
        assert!(text(&ctx, &mut shell).contains("Rules in Clearance"));
        click(&ctx, &mut shell, "Mains");
        click(&ctx, &mut shell, "Edit in the Rules Editor");
        assert_eq!(shell.rules_open_at().as_deref(), Some("Mains"));
        assert_eq!(shell.session.edits, edits);
    }

    #[test]
    fn fifty_thousand_violations_are_grouped_once() {
        let ctx = egui::Context::default();
        let mut shell = board(&ctx);
        let one = |i: usize| json!({"kind": if i % 2 == 0 { "clearance" } else { "width" }, "severity": "error", "items": [{"item": i}], "at": {"x": i, "y": 0}, "message": format!("problem {i}")});
        let v = json!({"count": 50_000, "errors": 50_000, "kinds": {"clearance": 25_000, "width": 25_000}, "violations": (0..50_000).map(one).collect::<Vec<_>>()});
        let seen = super::super::Seen::of(&shell.session);
        shell.keep_check(Some(0), seen, &v);
        text(&ctx, &mut shell);
        let kept = |s: &Shell| (s.pn.rules.classes.now().unwrap().clone(), s.pn.rules.shown.now().unwrap().clone());
        let first = kept(&shell);
        assert_eq!(first.1.len(), 50_000);
        let drawn = frame(&ctx, &mut shell, vec![]).iter().filter(|t| t.0.starts_with("Problem ")).count();
        assert!((3..40).contains(&drawn), "{drawn} rows drawn");
        for _ in 0..5 {
            frame(&ctx, &mut shell, vec![]);
        }
        let idle = kept(&shell);
        assert!(Rc::ptr_eq(&first.0, &idle.0) && Rc::ptr_eq(&first.1, &idle.1), "idle frames group nothing");
        click(&ctx, &mut shell, "Width");
        text(&ctx, &mut shell);
        assert_eq!(kept(&shell).1.len(), 25_000);
    }

    #[test]
    fn the_message_the_report_and_the_panel_count_the_same_checked_rules() {
        let ctx = egui::Context::default();
        let mut shell = too_close(&ctx);
        shell.engine("rules.set", json!({"board": 0, "kind": "Clearance", "name": "Mains", "values": {"GAP": "3mm"}})).unwrap();
        shell.engine("pcb.place.room", json!({"board": 0, "name": "Away", "a": ["2mm", "2mm"], "b": ["20mm", "15mm"]})).unwrap();
        shell.run_drc_then(0, false, |_, _| {});
        let checked = coppercraft_drc::checked_rule_count(&shell.session.project.boards[0]);
        let drc = shell.session.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
        assert_eq!(drc["rules_checked"].as_u64(), Some(checked as u64), "{drc}");
        let said = shell.messages.items.iter().filter(|m| m.kind == crate::shell::msgs::Kind::Drc && m.text.starts_with("DRC finished")).map(|m| m.text.clone()).last().unwrap_or_else(|| panic!("no DRC summary"));
        assert!(said.contains(&format!("of {checked} rules")), "{said}");
        let path = std::env::temp_dir().join(format!("cc-rule-count-panel-{}.html", std::process::id()));
        let r = shell.session.run("pcb.drc.report", json!({"board": 0, "path": path})).unwrap();
        assert_eq!(r["rules_checked"].as_u64(), Some(checked as u64), "{r}");
        let html = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
        assert!(html.contains(&format!("in {checked} rule(s)")), "{html}");
        let panel = text(&ctx, &mut shell);
        assert!(panel.contains(&format!("Rule classes ({checked} checked)")), "{panel}");
        assert!(panel.contains("All rules"), "{panel}");
        let _ = std::fs::remove_file(r["path"].as_str().unwrap());
    }
}
