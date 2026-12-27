//! What KiCad's text variables stand for on each sheet, in every place it is used.

use super::board::variables;
use super::sheets::{Tree, Use, sheet_field};
use super::text::{LONGEST, fill};
use crate::import::child_text;
use crate::sexpr::Node;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// How often a value that has variables in it is filled in again.
const NESTED: usize = 4;

pub(super) type Vars = HashMap<String, String>;

/// The variables of one sheet file.
pub(super) struct Texts {
    /// Those that are the same in every use of the sheet.
    pub fixed: Vars,
    /// All of them, by use.
    pub each: Vec<Vars>,
}

impl Texts {
    /// Whether what `name` stands for depends on the use of the sheet.
    pub fn varies(&self, name: &str) -> bool {
        !self.fixed.contains_key(name) && self.each.iter().any(|v| v.contains_key(name))
    }
}

/// The page number KiCad gives each use: its own, or the lowest that is free where it has none or
/// another sheet has it. Of top sheets with one number, the last by uuid
/// keeps it, as in KiCad 10.0.7 (in 10.0.9 it is the first).
fn pages(tree: &Tree, project: &str) -> Vec<String> {
    let own = |u: &Use| -> Option<String> {
        let page = match u.above.last() {
            None => tree.files[u.file].root.find("sheet_instances")?.find_all("path").find(|p| p.arg(0) == Some("/"))?,
            Some(above) => {
                let from = u.path.rsplit_once('/')?.0;
                let projects: Vec<&Node> = tree.symbol(above)?.find("instances")?.find_all("project").collect();
                let at = |mine: bool| projects.iter().filter(|p| (p.arg(0) == Some(project)) == mine).flat_map(|p| p.find_all("path")).find(|p| p.arg(0) == Some(from));
                at(true).or_else(|| at(false))?
            }
        };
        child_text(page, "page").filter(|p| !p.is_empty()).map(String::from)
    };
    let given: Vec<Option<String>> = tree.uses.iter().map(own).collect();
    let mut order: Vec<usize> = (0..given.len()).collect();
    // Numbers first, then the sheets without one, then other words.
    let kind = |i: usize| given[i].as_ref().map_or(1, |p| if p.parse::<u64>().is_ok() { 0 } else { 2 });
    order.sort_by_key(|&i| (kind(i), Reverse(tree.uses[i].above.is_empty().then_some(tree.uses[i].path.as_str()))));
    let (mut taken, mut out) = (HashSet::new(), vec![String::new(); given.len()]);
    for i in order {
        let own = given[i].clone().filter(|p| !taken.contains(p));
        out[i] = own.or_else(|| (1..).map(|n: usize| n.to_string()).find(|n| !taken.contains(n))).unwrap_or_default();
        taken.insert(out[i].clone());
    }
    out
}

/// The variables of every sheet file. `tops` are the names of the top sheets.
pub(super) fn of_sheets(tree: &Tree, project: &str, tops: &[(PathBuf, String)], settings: &Value) -> Vec<Texts> {
    let pages = pages(tree, project);
    let mut out: Vec<Texts> = tree.files.iter().map(|_| Texts { fixed: Vars::new(), each: vec![] }).collect();
    let last = |i: usize| tree.files[i].name.rsplit('/').next().unwrap_or("");
    let project_file = tree.uses.first().map_or("", |u| last(u.file));
    let (mut top, mut tops_seen) = (("", ""), tops.iter());
    for (u, page) in tree.uses.iter().zip(pages) {
        if u.above.is_empty() {
            top = (last(u.file), tops_seen.next().map_or("", |t| t.1.as_str()));
        }
        let mut vars = variables(&tree.files[u.file].root, project, project_file, settings);
        vars.insert("#".into(), page);
        vars.insert("##".into(), tree.uses.len().to_string());
        // A sheet has the fields of those above it, too.
        for sheet in u.above.iter().filter_map(|a| tree.symbol(a)) {
            let fields = sheet.find_all("property").filter_map(|p| Some((p.arg(0)?, p.arg(1)?)));
            vars.extend(fields.filter(|f| !matches!(f.0, "Sheetname" | "Sheetfile" | "Sheet name" | "Sheet file")).map(|(k, v)| (k.into(), v.into())));
        }
        let root = if top.1.is_empty() { "Root" } else { top.1 };
        let first = (tops.len() > 1 && !top.1.is_empty()).then_some(top.1);
        let path: String = first.into_iter().chain(u.names.iter().map(String::as_str)).map(|n| format!("{n}/")).collect();
        let file = u.above.last().and_then(|a| tree.symbol(a)).map_or(top.0, |s| sheet_field(s, "Sheetfile", "Sheet file"));
        for (k, v) in [("SHEETNAME", u.names.last().map_or(root, String::as_str)), ("SHEETPATH", &format!("/{path}")), ("SHEETFILE", file)] {
            vars.insert(k.into(), v.into());
        }
        let own = vars.clone();
        let mut long = HashSet::new();
        for _ in 0..NESTED {
            let mut more = Vars::new();
            for (k, v) in vars.iter().filter(|(_, v)| v.contains("${")) {
                if long.contains(k) {
                    continue;
                }
                let mut size = v.len();
                let new = fill(v, |n| vars.get(n).filter(|_| n != k).inspect(|v| size += v.len()).cloned());
                // Variables that go round in a circle only grow.
                if size > LONGEST {
                    long.insert(k.clone());
                }
                more.insert(k.clone(), if size > LONGEST { own[k].clone() } else { new });
            }
            vars.extend(more);
        }
        out[u.file].each.push(vars);
    }
    for t in &mut out {
        if let Some((first, more)) = t.each.split_first() {
            t.fixed = first.iter().filter(|(k, v)| more.iter().all(|m| m.get(*k) == Some(v))).map(|(k, v)| (k.clone(), v.clone())).collect();
        }
    }
    out
}
