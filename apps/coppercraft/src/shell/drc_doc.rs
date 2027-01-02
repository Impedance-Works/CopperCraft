//! The Design Rule Verification Report as a document tab, as Altium opens it after Tools > Design
//! Rule Check: the board and date, a table of rules with their violation counts, then each rule's
//! violations. Click a violation to go to it on the board with its objects selected. It is drawn
//! here from the same rows the HTML report (`pcb.drc.report`) is written from.

use super::{DocKind, Page, Shell};
use coppercraft_engine::commands::drc_report::{Obj, Row, erc_rows, evaluated, full_summary, rows, totals};
use coppercraft_engine::Sel;
use coppercraft_model::Id;
use coppercraft_model::geom::Point;
use egui::{Color32, RichText, Sense, Ui, vec2};
use serde_json::{Value, json};

/// The green of a check that passed.
pub(super) const PASS: Color32 = Color32::from_rgb(0x2E, 0x9E, 0x4F);

/// One open report: the board it covers and what the last run found.
#[derive(Clone)]
pub(super) struct Report {
    pub(super) board_id: Id,
    pub board: usize,
    pub board_name: String,
    pub date: String,
    pub rows: Vec<Row>,
    /// An Electrical Rules Check report of the project, not a board's DRC one.
    pub erc: bool,
    /// The rules the run checked (empty for ERC, and when a run checked none).
    pub evaluated: Vec<String>,
    /// True counts per rule, when the check listed only some (empty: `rows` is everything).
    totals: Vec<(String, usize)>,
    /// Map an ERC row's sheet index at report time to its stable ID.
    sheet_ids: Vec<Id>,
    /// What the check could judge only roughly, or not at all; empty when nothing.
    pub(super) note: String,
}

impl Report {
    /// How many violations the check found, listed or not.
    fn found(&self) -> usize {
        if self.totals.is_empty() { self.rows.len() } else { self.totals.iter().map(|x| x.1).sum() }
    }

    /// "12", or "500+ (736 found)" when the list stopped early.
    fn count_label(&self) -> String {
        let (listed, found) = (self.rows.len(), self.found());
        if listed < found { format!("{listed}+ ({found} found)") } else { found.to_string() }
    }

    fn summary(&self) -> Vec<(String, usize)> {
        let mut rules = full_summary(&self.rows, &self.evaluated);
        for (rule, n) in &self.totals {
            match rules.iter_mut().find(|q| q.0 == *rule) {
                Some(q) => q.1 = *n,
                None => rules.push((rule.clone(), *n)),
            }
        }
        rules
    }

    /// Drop a violation that was waived, so the report and the status bar count follow at once.
    pub(super) fn waive(&mut self, raw: &Value) {
        let rule = coppercraft_engine::commands::drc_report::rule_class(raw["kind"].as_str().unwrap_or("?"));
        let message = raw["message"].as_str().unwrap_or_default();
        if let Some(i) = self.rows.iter().position(|r| r.rule == rule && r.message == message) {
            self.rows.remove(i);
        }
        if let Some(t) = self.totals.iter_mut().find(|t| t.0 == rule && t.1 > 0) {
            t.1 -= 1;
        }
    }
}

/// The status bar badge tooltip for a check report.
fn badge_hover(name: &str, n: usize) -> String {
    format!("{} in the last {name} run. Click to open the report", super::props::plural(n, "violation"))
}

/// The summary heading line at the top of a check report.
fn summary_heading(erc: bool, total: usize, label: &str, checked: usize) -> String {
    let rules = super::props::plural(checked, "rule");
    if total == 0 && !erc && checked == 0 {
        "No rules were checked: every design rule is turned off, so nothing was verified".to_string()
    } else if total == 0 {
        if erc { "ERC passed: 0 violations".to_string() } else { format!("DRC passed: {rules} checked, 0 violations") }
    } else {
        let violations = if total == 1 { "violation" } else { "violations" };
        format!("{} finished: {label} {violations} in {rules}", if erc { "ERC" } else { "DRC" })
    }
}

/// The objects of a violation as selections in the current project.
fn selection(s: &Shell, report: &Report, row: &Row) -> Vec<Sel> {
    let mut out: Vec<Sel> = row.objs.iter().filter_map(|o| match o {
        Obj::Sheet { sheet, id } => {
            let sheet_id = *report.sheet_ids.get(*sheet)?;
            let sheet = s.session.project.sheets.iter().position(|sh| sh.id == sheet_id)?;
            s.session.project.sheets[sheet].items.iter().any(|item| item.id.0 == *id).then_some(Sel::Sheet { sheet, id: *id })
        }
        _ => None,
    }).collect();
    let board = report.board;
    let Some(b) = s.session.project.boards.get(board) else { return out };
    for o in &row.objs {
        let id = match o {
            Obj::Item(id) => Some(*id),
            Obj::Part(d) => b.components.iter().find(|c| &c.designator == d).map(|c| c.id.0),
            Obj::Sheet { .. } => None,
        };
        if let Some(id) = id {
            let sel = Sel::Board { board, id };
            if !out.contains(&sel) {
                out.push(sel);
            }
        }
    }
    out
}

impl Shell {
    /// The tabs of the open reports.
    pub(super) fn dr_docs(&self) -> impl Iterator<Item = (String, DocKind, Page)> + '_ {
        self.check_reports.iter().enumerate().map(|(i, r)| {
            let kind = if r.erc { "ERC" } else { "DRC" };
            (format!("{kind} Report ({})", r.board_name), DocKind::Pcb, Page::Report(i))
        })
    }

    /// The report of the check `drc` (a `pcb.drc` result) on `board`.
    pub(super) fn drc_report(&self, board: usize, drc: &Value) -> Report {
        Report {
            board_id: self.session.project.boards.get(board).map_or(Id(0), |b| b.id),
            board,
            board_name: self.session.project.boards.get(board).map(|b| b.name.clone()).unwrap_or_default(),
            date: coppercraft_outjob::today(),
            rows: rows(drc),
            erc: false,
            evaluated: evaluated(drc).unwrap_or_default(),
            totals: if drc["capped"] == true { totals(drc) } else { vec![] },
            sheet_ids: vec![],
            note: [&drc["stale_note"], &drc["judged_by_box"]["message"]].into_iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        }
    }

    /// The report of the check `erc` (a `sch.erc` result) of the project.
    pub(super) fn erc_report(&self, erc: &Value) -> Report {
        Report {
            board_id: Id(0),
            board: 0,
            board_name: self.session.project.name.clone(),
            date: coppercraft_outjob::today(),
            rows: erc_rows(erc),
            erc: true,
            evaluated: vec![],
            totals: vec![],
            sheet_ids: self.session.project.sheets.iter().map(|s| s.id).collect(),
            note: String::new(),
        }
    }

    /// The open report that `report` is a newer run of.
    fn check_report_at(&self, report: &Report) -> Option<usize> {
        self.check_reports.iter().position(|r| r.erc == report.erc && (r.erc || r.board == report.board))
    }

    /// Put `report` in the tab of the earlier run, if one is open, without showing it.
    pub(super) fn refresh_check_report(&mut self, report: &Report) {
        if let Some(i) = self.check_report_at(report) {
            self.check_reports[i] = report.clone();
        }
    }

    /// Show `report` in its tab, opening the tab or refreshing it.
    pub(super) fn add_check_report(&mut self, report: Report) {
        self.clean = None;
        let i = self.check_report_at(&report).unwrap_or(self.check_reports.len());
        if i == self.check_reports.len() {
            self.check_reports.push(report);
        } else {
            self.check_reports[i] = report;
        }
        self.dr_show(i);
    }

    fn dr_show(&mut self, i: usize) {
        self.rebuild_docs();
        if let Some(d) = self.docs.iter().position(|d| d.page == Page::Report(i)) {
            self.active = d;
            self.home.active = false;
            self.tool = super::tools::Tool::Select;
        }
    }

    /// The status bar's check results: "DRC 6" and "ERC 0" for the open reports, red when they
    /// hold violations. A click shows the report tab.
    pub(super) fn dr_badges(&mut self, ui: &mut Ui) {
        let t = solidcraft_theme::Tokens::get();
        let mut show = None;
        for (i, report) in self.check_reports.iter().enumerate() {
            let name = if report.erc { "ERC" } else { "DRC" };
            let n = report.found();
            ui.separator();
            let colour = if n == 0 { PASS } else { t.error };
            let resp = ui.add(egui::Label::new(RichText::new(format!("{name}: {}", report.count_label())).monospace().color(colour)).sense(Sense::click())).on_hover_text(badge_hover(name, n));
            if resp.clicked() {
                show = Some(i);
            }
        }
        if let Some(i) = show {
            self.dr_show(i);
        }
    }

    /// Whether the tab at `i` is a report.
    pub(super) fn dr_is(&self, i: usize) -> bool {
        self.docs.get(i).is_some_and(|d| d.page.report().is_some_and(|k| k < self.check_reports.len()))
    }

    /// Close the report tab at `i`.
    pub(super) fn dr_close(&mut self, i: usize) {
        if let Some(k) = self.docs.get(i).and_then(|d| d.page.report()).filter(|&k| k < self.check_reports.len()) {
            self.check_reports.remove(k);
            self.rebuild_docs();
        }
    }

    /// Go to a violation: its board's tab, centred on it, with its objects selected.
    fn dr_jump(&mut self, report: &Report, row: &Row) {
        let items = selection(self, report, row);
        if report.erc {
            // Resolve the report's original sheet IDs before using any saved coordinates.
            let Some(&Sel::Sheet { sheet, .. }) = items.first() else { return };
            let id = self.session.project.sheets[sheet].id;
            let original = match row.objs.first() {
                Some(Obj::Sheet { sheet, .. }) => report.sheet_ids.get(*sheet),
                _ => None,
            };
            if row.located && original == Some(&id) {
                self.go_to_sheet(id, Point { x: row.x, y: row.y });
            } else {
                self.pn_open_doc(DocKind::Schematic, sheet);
            }
            self.engine("edit.select", json!({"items": items}));
            return;
        }
        self.go_to(report.board, Point { x: row.x, y: row.y });
        self.engine("edit.select", json!({"items": items}));
    }

    /// The canvas of a report tab. False when the active tab is not one.
    pub(super) fn dr_canvas(&mut self, ui: &mut Ui) -> bool {
        if !self.dr_is(self.active) {
            return false;
        }
        let Some(report) = self.docs.get(self.active).and_then(|d| d.page.report()).and_then(|k| self.check_reports.get(k)).cloned() else { return false };
        let t = solidcraft_theme::Tokens::get();
        let ui = &mut super::stack_doc::page(ui);
        let warn = Color32::from_rgb(0xB5, 0x7F, 0x00);
        let pass = PASS;
        let total = report.found();
        let label = report.count_label();
        let rules = report.summary();
        let checked = if report.erc { rules.len() } else { report.evaluated.len() };
        let listed = report.rows.len();
        let mut jump = None;
        egui::ScrollArea::vertical().id_salt("drc-report").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(t.space_8, t.space_6);
            let w = ui.available_width();
            egui::Frame::NONE.fill(t.file_surface).stroke(egui::Stroke::new(1.0, t.file_border)).corner_radius(t.radius_md).inner_margin(t.space_16).show(ui, |ui| {
                ui.set_width(w - 2.0 * t.space_16 - 2.0);
                ui.label(RichText::new(if report.erc { "Electrical Rules Check Report" } else { "Design Rule Verification Report" }).size(t.font_heading).strong().color(t.text));
                ui.label(RichText::new(format!("{}  ·  {}  ·  {}", report.board_name, report.date, super::props::plural(checked, "rule"))).size(t.font_small).color(t.text_dim));
                let colour = if total == 0 && (report.erc || checked > 0) { pass } else { t.error };
                ui.label(RichText::new(summary_heading(report.erc, total, &label, checked)).strong().color(colour));
                if listed < total {
                    ui.label(RichText::new(format!("Stopped listing early: showing {listed} of {total}. Board Options sets the limit; Reports > Design Rule Check writes them all.")).color(warn));
                }
                if !report.note.is_empty() {
                    ui.label(RichText::new(&report.note).color(warn));
                }
            });
            ui.add_space(t.space_8);
            ui.label(RichText::new("Summary").strong().color(t.text));
            egui::Grid::new("drc-summary").striped(true).num_columns(3).min_col_width(120.0).spacing(vec2(24.0, 4.0)).show(ui, |ui| {
                for h in ["Rule", "Scope", "Violations"] {
                    ui.label(RichText::new(h).strong().color(t.text_dim));
                }
                ui.end_row();
                for (rule, n) in &rules {
                    ui.label(RichText::new(rule).color(t.text));
                    ui.label(RichText::new("Whole board").color(t.text_dim));
                    ui.label(RichText::new(n.to_string()).color(if *n == 0 { pass } else { t.error }));
                    ui.end_row();
                }
                ui.label(RichText::new("Total").strong().color(t.text));
                ui.label("");
                ui.label(RichText::new(total.to_string()).strong().color(if total == 0 { pass } else { t.error }));
                ui.end_row();
            });
            for (rule, n) in rules.iter().filter(|r| r.1 > 0) {
                ui.add_space(t.space_8);
                egui::CollapsingHeader::new(RichText::new(format!("{rule}  ({n})")).strong().color(t.text)).id_salt(("drc-rule", report.board, rule)).default_open(true).show(ui, |ui| {
                    for (i, row) in report.rows.iter().enumerate().filter(|(_, r)| &r.rule == rule) {
                        let at = format!("{:.3}, {:.3} mm", row.x as f64 / 1e6, row.y as f64 / 1e6);
                        let line = if row.objects.is_empty() { format!("{}   [{at}]", row.message) } else { format!("{}   [{}  at {at}]", row.message, row.objects) };
                        let colour = if row.warning { warn } else { t.text };
                        let resp = ui.selectable_label(false, RichText::new(line).color(colour)).on_hover_text(if report.erc { "Click to go to it on the sheet" } else { "Click to go to it on the board" });
                        if resp.clicked() {
                            jump = Some(i);
                        }
                    }
                });
            }
        });
        if let Some(i) = jump {
            self.dr_jump(&report, &report.rows[i]);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_the_check_opens_the_report_tab_with_pcb_drc_counts_and_a_click_selects_the_objects() {
        let mut s = Shell::new(&egui::Context::default(), None);
        let script: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/usb_led_board.json")).unwrap()).unwrap();
        // Up to the save: the rest writes the project and its outputs into the working folder.
        let end = script.iter().position(|c| c["command"] == "project.save").unwrap_or(script.len());
        s.session.run_script(&Value::Array(script[..end].to_vec())).unwrap();
        // Two tracks of different nets 0.1 mm apart: violations to list.
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["30mm", "30mm"], ["35mm", "30mm"]], "width": "0.25mm", "net": "GND"})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["30mm", "30.35mm"], ["35mm", "30.35mm"]], "width": "0.25mm", "net": "VBUS"})).unwrap();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.board().is_some()).expect("the board has a tab");
        let want = s.session.run("pcb.drc", json!({"board": 0})).unwrap();
        let n = want["count"].as_u64().unwrap() as usize;
        assert!(n > 0, "the fixture must have violations: {want}");
        s.dispatch("pcb.drc.run");
        let tab = s.docs.iter().position(|d| d.page.report().is_some_and(|k| k < 10)).expect("a report tab opened");
        assert_eq!(s.active, tab, "the report is the active document");
        assert!(s.dr_is(tab) && s.docs[tab].name.starts_with("DRC Report"));
        assert_eq!((s.docs[tab].sheet(), s.docs[tab].board()), (None, None), "a report tab is neither a sheet nor a board");
        let r = s.check_reports[0].clone();
        assert_eq!(r.rows.len(), n, "the tab lists what pcb.drc found");
        assert_eq!(full_summary(&r.rows, &r.evaluated).iter().map(|x| x.1).sum::<usize>(), n);
        assert!(r.evaluated.len() >= 3, "the report lists every rule checked, clean ones too: {:?}", r.evaluated);
        // Running it again refreshes the one tab.
        s.dispatch("pcb.drc.run");
        assert_eq!(s.docs.iter().filter(|d| d.page.report().is_some_and(|k| k < 10)).count(), 1);
        // Tools > Reset Error Markers clears the marks on the board; the report stays.
        assert!(s.drc.is_some(), "the run marked the board");
        s.dispatch("pcb.tools.reset_error_markers");
        assert!(s.drc.is_none() && s.dr_is(tab), "marks gone, report kept");
        // Clicking a violation goes to the board and selects what it names.
        let row = r.rows.iter().find(|x| !x.objs.is_empty()).expect("a violation names objects").clone();
        s.dr_jump(&r, &row);
        assert!(s.docs[s.active].board().is_some() && !s.dr_is(s.active), "back on the board");
        assert!(!s.session.selection.is_empty(), "its objects are selected");
        // Closing the tab releases the report.
        let tab = s.docs.iter().position(|d| d.page.report().is_some_and(|k| k < 10)).unwrap();
        s.active = tab;
        s.dt_command("window.close_document");
        assert!(s.check_reports.is_empty());
    }

    #[test]
    fn erc_rows_a_no_erc_marker_waives_are_in_messages_but_hidden_until_asked() {
        let mut s = Shell::new(&egui::Context::default(), None);
        let sheet = s.session.project.sheets.len();
        s.session.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.session.run("sch.place.net_label", json!({"sheet": sheet, "at": ["1500mil", "3000mil"], "text": "LOOSE"})).unwrap();
        s.session.run("sch.place.no_erc", json!({"sheet": sheet, "at": ["1500mil", "3000mil"], "violation": "floating_net_label"})).unwrap();
        // A live violation too: with only waived ones the popup comes instead of the report (#1170).
        s.session.run("sch.place.part", json!({"sheet": sheet, "part": "CAP-0603", "at": ["1000mil", "2000mil"]})).unwrap();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).expect("the sheet has a tab");
        s.dispatch("sch.tools.erc");
        let row = s.messages.items.iter().find(|m| m.rule == "Floating net labels").expect("the waived row is kept");
        assert!(row.suppressed && row.waive.is_none());
        assert!(!s.msg_view.shows(row), "hidden by default");
        s.msg_view.show_suppressed = true;
        assert!(s.msg_view.shows(row));
        assert!(!s.check_reports[0].rows.iter().any(|r| r.rule == "Floating net labels"), "the report tab lists live violations only");
    }

    #[test]
    fn running_erc_opens_a_report_tab_with_named_objects_and_a_click_selects_them() {
        let mut s = Shell::new(&egui::Context::default(), None);
        let sheet = s.session.project.sheets.len();
        s.session.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.session.run("sch.place.part", json!({"sheet": sheet, "part": "CAP-0603", "at": ["1000mil", "2000mil"]})).unwrap();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.sheet().is_some()).expect("the sheet has a tab");
        let want = s.session.run("sch.erc", json!({})).unwrap();
        let n = want["count"].as_u64().unwrap() as usize;
        assert!(n > 0, "the fixture must have violations: {want}");
        assert!(want["violations"].as_array().unwrap().iter().all(|v| !v["objects"].as_array().unwrap().is_empty() || v["items"].as_array().unwrap().is_empty()), "every violation names its objects");
        let words = want["violations"].as_array().unwrap().iter().flat_map(|v| v["objects"].as_array().unwrap().iter().filter_map(|o| o.as_str())).collect::<Vec<_>>().join(" ");
        assert!(!words.contains("item "), "objects are named, not numbered: {words}");
        s.dispatch("sch.tools.erc");
        let tab = s.docs.iter().position(|d| d.page.report().is_some_and(|k| k < 10)).expect("a report tab opened");
        assert_eq!(s.active, tab);
        assert!(s.docs[tab].name.starts_with("ERC Report"));
        let r = s.check_reports[0].clone();
        assert!(r.erc && r.rows.len() == n, "the tab lists what sch.erc found");
        let row = r.rows.iter().find(|x| !x.objs.is_empty()).expect("a violation names objects").clone();
        let id = s.session.project.sheets[sheet].id;
        s.engine("sch.sheet.remove", json!({"sheet": 0})).unwrap();
        s.dr_jump(&r, &row);
        let d = &s.docs[s.active];
        assert!(d.sheet().is_some_and(|i| s.session.project.sheets[i].id == id), "back on the original sheet after it was renumbered");
        assert!(!s.session.selection.is_empty(), "its objects are selected");

        s.messages.push("Log entry from the previous project".into());
        s.new_project();
        assert!(s.check_reports.is_empty());
        assert_eq!(s.messages.design_len(), 0);
        assert_eq!(s.messages.last().map(String::as_str), Some("Log entry from the previous project"));
    }

    #[test]
    fn report_summary_and_badge_hover_use_singular_and_plural() {
        assert_eq!(summary_heading(false, 0, "0", 0), "No rules were checked: every design rule is turned off, so nothing was verified");
        assert_eq!(summary_heading(false, 0, "0", 1), "DRC passed: 1 rule checked, 0 violations");
        assert_eq!(summary_heading(false, 0, "0", 19), "DRC passed: 19 rules checked, 0 violations");
        assert_eq!(summary_heading(false, 1, "1", 1), "DRC finished: 1 violation in 1 rule");
        assert_eq!(summary_heading(false, 1, "1", 19), "DRC finished: 1 violation in 19 rules");
        assert_eq!(summary_heading(false, 7, "7", 1), "DRC finished: 7 violations in 1 rule");
        assert_eq!(summary_heading(false, 7, "7", 19), "DRC finished: 7 violations in 19 rules");
        assert_eq!(summary_heading(false, 736, "500+ (736 found)", 19), "DRC finished: 500+ (736 found) violations in 19 rules");
        assert_eq!(summary_heading(true, 0, "0", 0), "ERC passed: 0 violations");
        assert_eq!(summary_heading(true, 1, "1", 1), "ERC finished: 1 violation in 1 rule");
        assert_eq!(summary_heading(true, 3, "3", 2), "ERC finished: 3 violations in 2 rules");

        assert_eq!(badge_hover("DRC", 0), "0 violations in the last DRC run. Click to open the report");
        assert_eq!(badge_hover("DRC", 1), "1 violation in the last DRC run. Click to open the report");
        assert_eq!(badge_hover("DRC", 7), "7 violations in the last DRC run. Click to open the report");
        assert_eq!(badge_hover("ERC", 1), "1 violation in the last ERC run. Click to open the report");
    }
}
