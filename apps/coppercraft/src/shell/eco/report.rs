//! Report Changes: the list as a file, for a review or a record.

use super::list::{List, Row};
use coppercraft_outjob::csv_field;

const HEAD: [&str; 8] = ["Enable", "Action", "Affected Object", "From", "To", "Affected Document", "Check", "Done"];

fn check(r: &Row) -> &str {
    match &r.problem {
        Some(why) => why,
        None if r.checked => "OK",
        None => "",
    }
}

fn yes(on: bool) -> &'static str {
    if on { "Yes" } else { "No" }
}

pub fn csv(list: &List) -> String {
    let line = |cells: [&str; 8]| cells.map(csv_field).join(",") + "\r\n";
    let rows = list.rows.iter().map(|r| {
        let l = &r.line;
        line([yes(r.on), &l.action, &l.object, l.from.as_deref().unwrap_or(""), l.to.as_deref().unwrap_or(""), &r.document, check(r), yes(r.done)])
    });
    std::iter::once(line(HEAD)).chain(rows).collect()
}

/// The same by group, for reading.
pub fn text(title: &str, list: &List, notes: &[String]) -> String {
    let mut out = format!("Review Changes: {title}\n");
    let mut group = "";
    for r in &list.rows {
        let l = &r.line;
        if l.action != group {
            group = &l.action;
            out += &format!("\n{group}\n");
        }
        let state = if r.done { ", done" } else if !r.on { ", turned off" } else { "" };
        let problem = r.problem.as_ref().map(|p| format!(" ({p})")).unwrap_or_default();
        out += &format!("  {}: {}{problem}, in {}{state}\n", l.object, l.detail(), r.document);
    }
    if !notes.is_empty() {
        out += &format!("\nWarnings\n  {}\n", notes.join("\n  "));
    }
    out
}
