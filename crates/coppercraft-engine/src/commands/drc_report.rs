//! `pcb.drc.report`: the Design Rule Check report Altium writes after Tools > Design Rule Check,
//! as one HTML file: a summary of rules with their violation counts, then every violation with its
//! location and objects. Built from the `pcb.drc` result itself, so the counts always agree.

use super::design::project_dir;
use crate::{Command, Error, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_DRC_REPORT]
}

/// The rule a violation kind belongs to, named as Altium names its rules.
pub fn rule_class(kind: &str) -> String {
    match kind {
        "unrouted" | "no_net" => "Un-Routed Net Constraint".into(),
        "short_circuit" | "short" => "Short-Circuit Constraint".into(),
        k => {
            let words: Vec<String> = k.split('_').filter(|w| !w.is_empty()).map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }).collect();
            format!("{} Constraint", words.join(" "))
        }
    }
}

use coppercraft_outjob::xml_escape as esc;

/// What a violation points at, for finding it on the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Obj {
    /// A free board item, by id.
    Item(u64),
    /// A component, by designator (a pad or another primitive of it).
    Part(String),
    /// A schematic object (a component, wire, label...), by sheet and id.
    Sheet { sheet: usize, id: u64 },
}

/// One violation as the report lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub rule: String,
    pub warning: bool,
    pub message: String,
    /// "R1.2, item 17": the objects in words.
    pub objects: String,
    pub objs: Vec<Obj>,
    pub x: i64,
    pub y: i64,
    /// Whether the violation has a place (some ERC ones, like a duplicate designator, have none).
    pub located: bool,
}

/// An object a violation names, in words: `R1.2`, `item 17`, `R1 item 5`.
pub(super) fn item_words(o: &Value) -> Option<String> {
    let part = |p: &Value| p["designator"].as_str().unwrap_or("?").to_string();
    if let Some(p) = o.get("pad") {
        Some(format!("{}.{}", part(p), p["pad"].as_str().unwrap_or("?")))
    } else if let Some(p) = o.get("part") {
        Some(format!("{} item {}", part(p), p["id"]))
    } else {
        o.get("item").map(|i| format!("item {i}"))
    }
}

/// The rows of a `pcb.drc` result, in its order.
pub fn rows(drc: &Value) -> Vec<Row> {
    listed(&drc["violations"])
}

fn listed(violations: &Value) -> Vec<Row> {
    let mut out = vec![];
    for x in violations.as_array().into_iter().flatten() {
        let (mut words, mut objs) = (vec![], vec![]);
        for o in x["items"].as_array().into_iter().flatten() {
            words.extend(item_words(o));
            if let Some(p) = o.get("pad").or_else(|| o.get("part")) {
                objs.push(Obj::Part(p["designator"].as_str().unwrap_or("?").to_string()));
            } else if let Some(id) = o["item"].as_u64() {
                objs.push(Obj::Item(id));
            }
        }
        out.push(Row {
            rule: rule_class(x["kind"].as_str().unwrap_or("?")),
            warning: x["severity"] == "warning",
            message: x["message"].as_str().unwrap_or("").to_string(),
            objects: match x["objects"].as_array() {
                Some(o) if !o.is_empty() => o.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; "),
                _ => words.join(", "),
            },
            objs,
            x: x["at"]["x"].as_i64().unwrap_or(0),
            y: x["at"]["y"].as_i64().unwrap_or(0),
            located: x["at"]["x"].as_i64().is_some(),
        });
    }
    out
}

/// The rule an ERC violation kind belongs to: "unconnected_pin" is "Unconnected Pin".
pub fn erc_rule(kind: &str) -> String {
    kind.split('_').filter(|w| !w.is_empty()).map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ")
}

/// The rows of a `sch.erc` result, in its order.
pub fn erc_rows(erc: &Value) -> Vec<Row> {
    let mut out = vec![];
    for x in erc["violations"].as_array().into_iter().flatten() {
        let objs: Vec<Obj> = x["items"].as_array().into_iter().flatten().filter_map(|o| Some(Obj::Sheet { sheet: o["sheet"].as_u64()? as usize, id: o["id"].as_u64()? })).collect();
        let fix = x["fix"].as_str().filter(|f| !f.is_empty()).map(|f| format!("  (fix: {f})")).unwrap_or_default();
        out.push(Row {
            rule: erc_rule(x["kind"].as_str().unwrap_or("?")),
            warning: x["severity"] == "warning",
            message: erc_message(x) + &fix,
            objects: x["objects"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("; "),
            objs,
            x: x["at"]["x"].as_i64().unwrap_or(0),
            y: x["at"]["y"].as_i64().unwrap_or(0),
            located: x["at"]["x"].as_i64().is_some(),
        });
    }
    out
}

/// Keep fatal rows distinct in the app's error-class report and Messages panel.
pub fn erc_message(violation: &Value) -> String {
    let message = violation["message"].as_str().unwrap_or("");
    if violation["severity"] == "fatal" { format!("Fatal Error: {message}") } else { message.to_string() }
}

/// Violations per rule, in the order the rules first appear.
pub fn summary(rows: &[Row]) -> Vec<(String, usize)> {
    let mut rules: Vec<(String, usize)> = vec![];
    for r in rows {
        match rules.iter_mut().find(|q| q.0 == r.rule) {
            Some(q) => q.1 += 1,
            None => rules.push((r.rule.clone(), 1)),
        }
    }
    rules
}

/// The rules a `pcb.drc` result says it checked, as report rule names; None for a result that
/// does not say.
pub fn evaluated(drc: &Value) -> Option<Vec<String>> {
    let mut out: Vec<String> = vec![];
    for r in drc.get("rules")?.as_array()? {
        let c = rule_class(r["kind"].as_str().unwrap_or("?"));
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Some(out)
}

/// Every violation a `pcb.drc` result counted, per report rule name: the true totals, listed or not.
pub fn totals(drc: &Value) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = vec![];
    for (kind, n) in drc["kinds"].as_object().into_iter().flatten() {
        let (rule, n) = (rule_class(kind), n.as_u64().unwrap_or(0) as usize);
        match out.iter_mut().find(|q| q.0 == rule) {
            Some(q) => q.1 += n,
            None => out.push((rule, n)),
        }
    }
    out
}

/// [`summary`] with every rule that was checked listed, the clean ones with 0.
pub fn full_summary(rows: &[Row], evaluated: &[String]) -> Vec<(String, usize)> {
    let mut rules: Vec<(String, usize)> = evaluated.iter().map(|r| (r.clone(), 0)).collect();
    for (rule, n) in summary(rows) {
        match rules.iter_mut().find(|q| q.0 == rule) {
            Some(q) => q.1 = n,
            None => rules.push((rule, n)),
        }
    }
    rules
}

/// The report for a `pcb.drc` result: (html, rules as (class, count) in first-seen order).
pub fn html(title: &str, board: &str, date: &str, drc: &Value) -> (String, Vec<(String, usize)>) {
    let list = rows(drc);
    let checked = evaluated(drc);
    let rules = full_summary(&list, checked.as_deref().unwrap_or(&[]));
    let total = list.len();
    let mut h = String::new();
    h.push_str("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>Design Rule Verification Report</title>\n<style>\nbody{font-family:Segoe UI,Helvetica,Arial,sans-serif;margin:24px;color:#222}\nh1{font-size:20px;margin:0 0 4px}h2{font-size:15px;margin:22px 0 6px}\ntable{border-collapse:collapse;min-width:520px}th,td{border:1px solid #bbb;padding:4px 10px;text-align:left;font-size:13px}\nth{background:#e8edf3}td.n{text-align:right}tr.bad td{background:#fdecea}tr.ok td{background:#eaf6ea}tr.warn td{background:#fff6dd}\n.meta{color:#555;font-size:13px}.pass{font-weight:600;color:#1a7f37}.fail{font-weight:600;color:#b42318}\n</style></head><body>\n");
    h.push_str("<h1>Design Rule Verification Report</h1>\n");
    h.push_str(&format!("<p class=\"meta\">Date: {}<br>Project: {}<br>Board: {}</p>\n", esc(date), esc(title), esc(board)));
    h.push_str(&if total == 0 && checked.as_ref().is_some_and(|c| c.is_empty()) { "<p class=\"fail\">No rules were checked: every design rule is turned off, so nothing was verified</p>\n".to_string() } else if total == 0 { format!("<p class=\"pass\">DRC passed: {} rule(s) checked, 0 violations</p>\n", rules.len()) } else { format!("<p class=\"fail\">DRC finished: {total} violation(s) in {} rule(s)</p>\n", rules.len()) });
    if let Some(note) = drc["stale_note"].as_str() {
        h.push_str(&format!("<p class=\"fail\">{}</p>\n", esc(note)));
    }
    h.push_str("<h2>Summary</h2>\n<table>\n<tr><th>Rule</th><th>Violations</th></tr>\n");
    for (c, n) in &rules { h.push_str(&format!("<tr class=\"{}\"><td>{}</td><td class=\"n\">{n}</td></tr>\n", if *n == 0 { "ok" } else { "bad" }, esc(c))); }
    h.push_str(&format!("<tr class=\"{}\"><td><b>Total</b></td><td class=\"n\"><b>{total}</b></td></tr>\n</table>\n", if total == 0 { "ok" } else { "bad" }));
    if total > 0 {
        h.push_str("<h2>Violations</h2>\n<table>\n<tr><th>No.</th><th>Rule</th><th>Severity</th><th>Message</th><th>Objects</th><th>Location (mm)</th></tr>\n");
        for (i, x) in list.iter().enumerate() {
            h.push_str(&format!("<tr class=\"{}\"><td class=\"n\">{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{:.3}, {:.3}</td></tr>\n",
                if x.warning { "warn" } else { "bad" }, i + 1, esc(&x.rule), if x.warning { "Warning" } else { "Error" },
                esc(&x.message), esc(&x.objects), x.x as f64 / 1e6, x.y as f64 / 1e6));
        }
        h.push_str("</table>\n");
    }
    let waived = drc["waived"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !waived.is_empty() {
        h.push_str("<h2>Waived Violations</h2>\n<table>\n<tr><th>Rule</th><th>Message</th><th>Objects</th><th>Reason</th></tr>\n");
        for (x, w) in listed(&drc["waived"]).iter().zip(waived) {
            h.push_str(&format!("<tr class=\"warn\"><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>\n", esc(&x.rule), esc(&x.message), esc(&x.objects), esc(w["reason"].as_str().unwrap_or(""))));
        }
        h.push_str("</table>\n");
    }
    h.push_str("</body></html>\n");
    (h, rules)
}

cmd!(PCB_DRC_REPORT, "pcb.drc.report", "Design Rule Check Report", "Run the design rule check on board `board` and write the report as an HTML file (the report Tools > Design Rule Check writes): a summary table of rules with their violation counts, then every violation with its message, objects and location, and the waived ones with their reasons. `path` is a .html file or a folder, relative to the project's folder; default `Project Outputs/<project>-DRC.html`. Returns the path and the same count and per-rule counts as pcb.drc.", edits: false, effect: Files,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, path: Option<PathBuf> }
        let a: A = params("pcb.drc.report", v)?;
        let drc = s.run("pcb.drc", json!({"board": a.board, "limit": 0}))?;
        let name = super::design::output_name(s);
        let base = s.path.as_deref().map(project_dir).unwrap_or_default();
        let dir = match a.path { Some(p) if p.is_relative() => base.join(p), Some(p) => p, None => base.join("Project Outputs") };
        let path = if dir.extension().is_some_and(|e| e.eq_ignore_ascii_case("html")) { dir } else { dir.join(format!("{name}-DRC.html")) };
        let (html, rules) = html(&name, &s.project.boards[a.board].name, &coppercraft_outjob::today(), &drc);
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d).map_err(|e| Error::Refused(format!("could not make {}: {e}", d.display())))?;
        }
        std::fs::write(&path, html).map_err(|e| Error::Refused(format!("could not write {}: {e} (is it open in a browser or editor that locks it?)", path.display())))?;
        let rules: Vec<Value> = rules.into_iter().map(|(rule, count)| json!({"rule": rule, "count": count})).collect();
        Ok(json!({"path": path, "count": drc["count"], "errors": drc["errors"], "rules": rules}))
    });
