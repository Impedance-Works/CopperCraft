//! What a title block shows: the fields a sheet and its project fill, and what version control
//! and saving tell it.

use super::{Orientation, PAPERS, paper_of, paper_size};
use crate::Project;
use crate::altium_link::{base_name, plain_path};
use crate::geom::{Point, Rect};

/// What version control and saving tell a title block: set by whoever opens, saves or commits
/// the project, never stored in it. Not part of the design, so any two stamps compare equal: a
/// project read back from its files equals the one that was saved.
#[derive(Debug, Clone, Default)]
pub struct Stamp {
    /// The last commit's short id or tag, "+" when changed since.
    pub revision: String,
    /// The day of the last save or commit, YYYY-MM-DD.
    pub date: String,
    /// The file name each sheet is saved as, in sheet order.
    pub files: Vec<String>,
}

impl PartialEq for Stamp {
    fn eq(&self, _: &Stamp) -> bool {
        true
    }
}

pub use crate::date::date_of;

/// The values a sheet's frame fills its fields from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fields(pub(super) Vec<(String, String)>);

/// A field or parameter name as it is matched: case, spaces, `_` and `-` do not count, and
/// common short names mean the long ones.
pub fn key(name: &str) -> String {
    let k: String = name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_lowercase();
    match k.as_str() {
        "rev" => "revision".into(),
        "number" | "docnumber" | "documentno" | "drawingnumber" | "partnumber" => "documentnumber".into(),
        "drawn" | "author" => "drawnby".into(),
        "checked" => "checkedby".into(),
        "organization" | "organisation" => "company".into(),
        "filename" | "file" => "documentname".into(),
        "sheet" => "sheetnumber".into(),
        "sheets" | "sheetcount" => "sheettotal".into(),
        "project" => "projectname".into(),
        _ => k,
    }
}

/// The number of a list entry's field: 2 for the key `rev2note` in the list "Rev".
fn list_index(key: &str, list: &str) -> Option<usize> {
    if list.is_empty() || !key.is_char_boundary(list.len().min(key.len())) || key.len() <= list.len() || !key[..list.len()].eq_ignore_ascii_case(list) {
        return None;
    }
    let digits: String = key[list.len()..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Whether parameter `name` is part of the numbered list `list` ("Rev": `Rev1`, `Rev1 Date`).
pub fn in_list(name: &str, list: &str) -> bool {
    list_index(&key(name), list).is_some()
}

/// `path` without its ending, or all of it when it has none.
fn stem(path: &str) -> &str {
    let name = path.rfind('/').map_or(0, |k| k + 1);
    path[name..].rfind('.').map_or(path, |k| &path[..name + k])
}

/// The sheet a sheet symbol with this file and name stands for: by file name with its folders, then
/// without the ending, then by file name in another folder, then by sheet name.
pub fn sheet_called(project: &Project, file: &str, name: &str) -> Option<usize> {
    let file = plain_path(file);
    let by = |same: &dyn Fn(&str) -> bool| project.sheets.iter().position(|s| same(&plain_path(&s.file)));
    let by_file = || {
        by(&|f| f == file)
            .or_else(|| by(&|f| stem(f) == stem(&file)))
            // An import leaves the folders out of a name that is the only one or the first.
            .or_else(|| by(&|f| f == base_name(&file)))
            .or_else(|| by(&|f| base_name(f) == file))
    };
    (!file.is_empty()).then(by_file).flatten().or_else(|| project.sheets.iter().position(|s| !name.is_empty() && s.name.to_lowercase() == name.to_lowercase()))
}

/// The sheets that the file name of a sheet symbol fits, when they are several and it does not say
/// which: the ones that differ only in their folder or ending. One in a folder that some symbol names
/// with its folder is not in doubt. Empty when the symbol is clear.
pub fn sheets_in_doubt(project: &Project, ss: &crate::sch::SheetSymbol) -> Vec<usize> {
    let file = plain_path(&ss.file);
    let paths: Vec<String> = project.sheets.iter().map(|s| plain_path(&s.file)).collect();
    // One stored without its folder is not in the folder that the symbol names.
    let elsewhere = |p: &str| project.altium_path(p).map(plain_path).is_some_and(|p| !format!("/{p}").ends_with(&format!("/{file}")) && !format!("/{file}").ends_with(&format!("/{p}")));
    // With a folder the symbol is clear: that sheet, or the one stored without its folder.
    if file.is_empty() || file.contains('/') && paths.iter().any(|p| *p == file || p == base_name(&file) && !elsewhere(p)) {
        return vec![];
    }
    // One outside the project's folder can have a name of its own here.
    let own: Vec<String> = project.sheets.iter().zip(&paths).map(|(s, p)| project.altium_path(&s.file).map_or_else(|| p.clone(), plain_path)).collect();
    let exact = own.iter().any(|p| base_name(p) == base_name(&file));
    let fits = |p: &str| if exact { base_name(p) == base_name(&file) } else { stem(base_name(p)) == stem(base_name(&file)) };
    let mut found: Vec<usize> = (0..own.len()).filter(|&i| fits(&own[i])).collect();
    if found.len() > 1 && paths.contains(&file) {
        let named: Vec<String> = project.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let crate::sch::Kind::SheetSymbol(s) = &i.kind { Some(plain_path(&s.file)) } else { None }).collect();
        found.retain(|&i| paths[i] == file || !named.contains(&paths[i]));
    }
    if found.len() > 1 { found } else { vec![] }
}

/// The sheet a sheet symbol stands for (see [`sheet_called`]).
pub fn child_sheet(project: &Project, ss: &crate::sch::SheetSymbol) -> Option<usize> {
    sheet_called(project, &ss.file, &ss.name)
}

/// The order sheets are numbered and printed in: each top sheet (one no sheet symbol points at),
/// then the sheets below it depth first, a sheet's children in reading order (top to bottom, then
/// left to right). A sheet used by several symbols counts once; sheets reached by none follow in
/// project order. Every sheet appears exactly once.
pub fn sheet_order(project: &Project) -> Vec<usize> {
    sheet_tree(project).into_iter().map(|(i, _)| i).collect()
}

/// [`sheet_order`] with how deep each sheet sits below its top sheet (0 for a top sheet).
pub fn sheet_tree(project: &Project) -> Vec<(usize, usize)> {
    let n = project.sheets.len();
    let children: Vec<Vec<usize>> = project
        .sheets
        .iter()
        .enumerate()
        .map(|(si, s)| {
            let mut v: Vec<(Point, usize)> = s.items.iter().filter_map(|it| if let crate::sch::Kind::SheetSymbol(ss) = &it.kind { child_sheet(project, ss).filter(|&c| c != si).map(|c| (ss.at, c)) } else { None }).collect();
            v.sort_by_key(|(at, _)| (-at.y, at.x));
            v.into_iter().map(|x| x.1).collect()
        })
        .collect();
    let referenced: std::collections::HashSet<usize> = children.iter().flatten().copied().collect();
    let (mut out, mut seen) = (Vec::with_capacity(n), vec![false; n]);
    fn visit(i: usize, depth: usize, children: &[Vec<usize>], seen: &mut [bool], out: &mut Vec<(usize, usize)>) {
        if std::mem::replace(&mut seen[i], true) {
            return;
        }
        out.push((i, depth));
        for &c in &children[i] {
            visit(c, depth + 1, children, seen, out);
        }
    }
    for i in (0..n).filter(|i| !referenced.contains(i)).chain(0..n) {
        visit(i, 0, &children, &mut seen, &mut out);
    }
    out
}

/// The smallest landscape ISO paper (A4 to A0) that holds `extent` drawn from its bottom-left
/// corner, for a sheet saved without a size. None when it reaches below or left of the corner or
/// is bigger than A0.
pub fn paper_for(extent: Rect) -> Option<Point> {
    if extent.is_empty() {
        return Some(paper_size(&PAPERS[0], Orientation::Landscape));
    }
    if extent.min.x < 0 || extent.min.y < 0 {
        return None;
    }
    PAPERS.iter().filter(|p| p.name.starts_with('A') && p.name.len() == 2).map(|p| paper_size(p, Orientation::Landscape)).filter(|s| extent.max.x <= s.x && extent.max.y <= s.y).min_by_key(|s| s.x)
}

impl Fields {
    /// The fields of sheet `index` of `project`.
    pub fn of(project: &Project, index: usize) -> Fields {
        let mut f = Fields::default();
        let Some(sheet) = project.sheets.get(index) else { return f };
        f.set("Title", &sheet.name);
        let order = sheet_order(project);
        f.set("SheetNumber", &(order.iter().position(|&i| i == index).unwrap_or(index) + 1).to_string());
        f.set("SheetTotal", &order.len().to_string());
        let file = project.stamp.files.get(index).map(|f| f.rsplit('/').next().unwrap_or(f).to_string());
        f.set("DocumentName", &file.unwrap_or_else(|| format!("{}.{}", sheet.name, crate::file::SHEET_EXT)));
        f.set("ProjectName", &project.name);
        f.set("Size", &paper_of(sheet.size).map_or_else(|| "Custom".to_string(), |p| if p.name.len() == 1 { format!("ANSI {}", p.name) } else { p.name.to_string() }));
        f.set("Revision", &project.stamp.revision);
        f.set("Date", &project.stamp.date);
        f.add_params(project, &sheet.params);
        f
    }

    /// Fill in the project's parameters and a sheet's own (`own`, which win), and the current
    /// revision they add up to: a "Revision" parameter, else the newest entry of the "Rev" list,
    /// else what version control says.
    pub(super) fn add_params(&mut self, project: &Project, own: &[crate::Param]) {
        let given = |p: &&crate::Param| !p.value.trim().is_empty();
        // A sheet with its own notes or revision history shows those, not a mix with the project's.
        // Any note counts, however it is numbered; the revision history starts at its first entry.
        let own_notes = own.iter().filter(given).any(|p| in_list(&p.name, "note"));
        let own_history = own.iter().filter(given).any(|p| list_index(&key(&p.name), "rev") == Some(1));
        let hidden: Vec<&str> = [("note", own_notes), ("rev", own_history)].into_iter().filter_map(|(l, has)| has.then_some(l)).collect();
        for p in project.params.iter().filter(|p| !hidden.iter().any(|l| in_list(&p.name, l))).chain(own).filter(given) {
            self.set(&p.name, &p.value);
        }
        let by_hand = project.params.iter().chain(own).filter(given).any(|p| key(&p.name) == "revision");
        let newest = self.0.iter().filter_map(|(k, v)| Some((k.strip_prefix("rev")?.parse::<usize>().ok()?, v))).max_by_key(|x| x.0).map(|x| x.1.clone());
        let current = newest.filter(|_| !by_hand).or_else(|| self.get("Revision").map(str::to_string)).unwrap_or_default();
        self.set("CurrentRevision", &current);
    }

    pub fn set(&mut self, name: &str, value: &str) {
        let k = key(name);
        match self.0.iter_mut().find(|(n, _)| *n == k) {
            Some(e) => e.1 = value.to_string(),
            None => self.0.push((k, value.to_string())),
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let k = key(name);
        self.0.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str())
    }

    /// The drawing notes (`Note1`, `Note2`...) in their numbers' order.
    pub fn notes(&self) -> Vec<&str> {
        self.entries("Note").into_iter().filter_map(|n| self.get(&format!("Note{n}"))).collect()
    }

    /// The numbers of the entries that numbered list `list` has a value for, lowest first.
    pub(super) fn entries(&self, list: &str) -> Vec<usize> {
        let mut out: Vec<usize> = self.0.iter().filter(|(_, v)| !v.trim().is_empty()).filter_map(|(k, _)| list_index(k, list)).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// `text` with each `{Field}` replaced (by nothing when the field is unset).
    pub fn fill(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open..].find('}') else { break };
            out.push_str(&rest[..open]);
            out.push_str(self.get(&rest[open + 1..open + close]).unwrap_or(""));
            rest = &rest[open + close + 1..];
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Param;
    use crate::sch::Sheet;

    fn fields_with(project: &[(&str, &str)], sheet: &[(&str, &str)]) -> Fields {
        let param = |(name, value): &(&str, &str)| Param { name: (*name).into(), value: (*value).into() };
        let mut p = Project::default();
        p.params = project.iter().map(param).collect();
        let mut sh = Sheet { name: "Main".into(), ..Default::default() };
        sh.params = sheet.iter().map(param).collect();
        p.sheets.push(sh.into());
        Fields::of(&p, 0)
    }

    #[test]
    fn a_sheets_own_list_hides_the_projects_whole_list_whatever_field_comes_first() {
        let f = fields_with(&[("Rev1", "A")], &[("Rev1 Date", "2026-12-02")]);
        assert_eq!(f.get("Rev1"), None, "the project revision is not mixed in");
        assert_eq!(f.get("Rev1 Date"), Some("2026-12-02"));
        let f = fields_with(&[("Note1", "Project note")], &[("Note2", "Sheet note")]);
        assert_eq!(f.get("Note1"), None, "the project note is not mixed in");
        assert_eq!(f.get("Note2"), Some("Sheet note"));
    }

    #[test]
    fn notes_are_in_number_order_and_ignore_lookalikes() {
        let mut f = Fields::default();
        for (name, value) in [("Note10", "Ten"), ("Note2", "Two"), ("Note1", " "), ("Notes", "No"), ("NoteX", "No"), ("note 3", "Three")] {
            f.set(name, value);
        }
        assert_eq!(f.notes(), ["Two", "Three", "Ten"]);
    }
}
