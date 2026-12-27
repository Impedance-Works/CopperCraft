//! The top sheet of a hierarchical design. A project can list sheets that are no part of its
//! design: an older top sheet, a block drawing, a circuit kept for later. Altium compiles the sheets
//! under one top level document; when the project names that sheet, so do we, and the others
//! are left out of the netlist, the parts list and the board.

use crate::{NetScope, child_sheet, effective_scope, masked};
use coppercraft_model::sch::Kind;
use coppercraft_model::{Project, param};
use std::borrow::Cow;

/// The project parameter that names the top sheet, by its name or its file.
pub const TOP_PARAM: &str = "TopLevelDocument";

/// The sheets each sheet opens.
fn opens(project: &Project) -> Vec<Vec<usize>> {
    project.sheets.iter().enumerate().map(|(si, s)| {
        s.items.iter().filter_map(|i| if let Kind::SheetSymbol(ss) = &i.kind { child_sheet(project, ss) } else { None }).filter(|&c| c != si).collect()
    }).collect()
}

/// Whether nets go up and down through sheet symbols, so that a design has one top sheet.
fn has_top(project: &Project) -> bool {
    matches!(effective_scope(project), NetScope::Hierarchical | NetScope::StrictHierarchical | NetScope::KiCad)
}

/// Whether the design follows its sheet symbols down from a top sheet. In any other design every
/// sheet is compiled once, beside the others, and Altium's id paths have no symbols in them.
pub fn follows_symbols(project: &Project) -> bool {
    has_top(&masked(project))
}

/// The sheets with a circuit that no sheet symbol opens, in a design whose nets follow the
/// hierarchy: any of them could be the top. Empty in other designs.
pub fn candidates(project: &Project) -> Vec<usize> {
    let project = &*masked(project);
    if !has_top(project) {
        return vec![];
    }
    let opened: Vec<usize> = opens(project).concat();
    (0..project.sheets.len()).filter(|i| !opened.contains(i) && circuit(project, *i)).collect()
}

/// Whether sheet `i` holds anything the compiler reads.
fn circuit(project: &Project, i: usize) -> bool {
    project.sheets[i].items.iter().any(|x| matches!(x.kind, Kind::Component(_) | Kind::Port(_) | Kind::SheetSymbol(_)))
}

/// The top sheet the project names. `None` when it names none, or one that is gone or that
/// another sheet opens: then every sheet is compiled.
pub fn top_sheet(project: &Project) -> Option<usize> {
    let name = param(&project.params, TOP_PARAM).map(str::trim).filter(|n| !n.is_empty())?;
    let stem = |f: &str| f.rsplit_once('.').map_or(f, |x| x.0).to_lowercase();
    let tops = candidates(project);
    let find = |fits: &dyn Fn(&coppercraft_model::sch::Sheet) -> bool| tops.iter().copied().find(|&i| fits(&project.sheets[i]));
    find(&|s| s.name.eq_ignore_ascii_case(name)).or_else(|| find(&|s| !s.file.is_empty() && stem(&s.file) == stem(name)))
}

/// The sheets that are not under the top sheet the project names, so are not compiled.
pub fn left_out(project: &Project) -> Vec<usize> {
    let Some(top) = top_sheet(project) else { return vec![] };
    let opens = opens(&masked(project));
    let mut under = vec![false; opens.len()];
    let mut next = vec![top];
    while let Some(i) = next.pop() {
        if !std::mem::replace(&mut under[i], true) {
            next.extend(&opens[i]);
        }
    }
    (0..under.len()).filter(|&i| !under[i]).collect()
}

/// The names of the left out sheets that have a circuit on them.
pub fn left_out_names(project: &Project) -> Vec<&str> {
    left_out(project).into_iter().filter(|&i| circuit(project, i)).map(|i| project.sheets[i].name.as_str()).collect()
}

/// The project without the sheets that are left out, for formats that take every sheet to be part
/// of the design. Sheet indexes change.
pub fn under(project: &Project) -> Cow<'_, Project> {
    let mut p = only(Cow::Borrowed(project));
    for i in left_out(project).into_iter().rev() {
        p.to_mut().sheets.remove(i);
    }
    p
}

/// The project with nothing on the sheets that are left out. They keep their place, so sheet
/// indexes mean the same. The result names no top sheet: it has only one design in it.
pub fn only(project: Cow<'_, Project>) -> Cow<'_, Project> {
    let out = left_out(&project);
    if out.is_empty() {
        return project;
    }
    let mut p = project.into_owned();
    out.into_iter().for_each(|i| p.sheets[i].items.clear());
    p.params.retain(|q| !q.name.eq_ignore_ascii_case(TOP_PARAM));
    Cow::Owned(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels;
    use coppercraft_model::sch::{Component, Item, Sheet, SheetEntry, SheetSymbol};
    use coppercraft_model::{Id, Param};

    fn item(id: u64, kind: Kind) -> Item {
        Item { id: Id(id), origin: None, style: Default::default(), kind }
    }
    fn symbol(id: u64, child: &str) -> Item {
        item(id, Kind::SheetSymbol(SheetSymbol { name: child.into(), file: format!("{child}.SchDoc"), entries: vec![SheetEntry::default()], ..Default::default() }))
    }
    fn part(id: u64, designator: &str) -> Item {
        item(id, Kind::Component(Component { designator: designator.into(), part: 1, part_count: 1, placement: Default::default(), symbol: Default::default(), lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() }))
    }
    /// Top and Old both open Child; Old opens Spare as well, and Notes is on its own.
    fn project(params: &[(&str, &str)]) -> Project {
        let mut p = Project::new("t");
        for (name, items) in [("Old", vec![symbol(1, "Child"), symbol(2, "Spare")]), ("Child", vec![part(3, "R2")]), ("Top", vec![part(4, "R1"), symbol(5, "Child")]), ("Spare", vec![part(6, "R1")]), ("Notes", vec![part(7, "R9")])] {
            p.sheets.push(Sheet { name: name.into(), file: format!("{name}.SchDoc"), items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into());
        }
        p.params = params.iter().map(|(n, v)| Param { name: (*n).into(), value: (*v).into() }).collect();
        p
    }
    fn parts(p: &Project) -> Vec<String> {
        channels::parts(p).project.sch_components().map(|(_, c)| c.designator.clone()).collect()
    }

    #[test]
    fn sheets_that_are_not_under_the_top_are_not_compiled() {
        let all = project(&[]);
        assert_eq!(parts(&all), ["R2.1", "R1", "R1", "R9", "R2.2"]);
        assert_eq!(candidates(&all), [0, 2, 4]);
        // By sheet name or by file, whatever its case and folder ending.
        for name in ["Top", "TOP.schdoc"] {
            let p = project(&[(TOP_PARAM, name)]);
            assert_eq!((top_sheet(&p), left_out(&p)), (Some(2), vec![0, 3, 4]));
            assert_eq!(parts(&p), ["R2", "R1"]);
            let d = channels::expand(&p);
            assert_eq!(d.instances.iter().map(|i| i.sheet).collect::<Vec<_>>(), [0, 1, 2, 3, 4], "every sheet keeps its place");
            assert_eq!(d.instances[1].path, "5");
            assert_eq!(channels::names(&p, "R1"), ["R1"]);
            assert!(channels::names(&p, "R9").is_empty());
            // Compiling what was compiled changes nothing.
            assert_eq!(parts(&compiled_twice(&p)), ["R2", "R1"]);
            assert_eq!(under(&p).sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Child", "Top"]);
        }
    }

    fn compiled_twice(p: &Project) -> Project {
        crate::compiled(&crate::compiled(p)).into_owned()
    }

    #[test]
    fn a_name_that_cannot_be_the_top_leaves_nothing_out() {
        for name in ["", "Gone", "Child"] {
            assert!(left_out(&project(&[(TOP_PARAM, name)])).is_empty(), "{name}");
        }
        // Where ports or labels join by name everywhere, every sheet is part of the design.
        for scope in ["Flat", "Global"] {
            let p = project(&[(TOP_PARAM, "Top"), (crate::SCOPE_PARAM, scope)]);
            assert!(left_out(&p).is_empty() && candidates(&p).is_empty(), "{scope}");
        }
    }
}
