//! Which sheet is the top of an Altium design whose project lists several that could be.

use coppercraft_connect::channels::{expand, parts_by_path};
use coppercraft_connect::top::{TOP_PARAM, candidates, left_out_names, top_sheet};
use coppercraft_model::sch::Kind;
use coppercraft_model::{Id, Param, Project};
use std::collections::HashMap;
use std::path::Path;

/// The top sheet in the structure file Altium keeps beside the project (`X.PrjPcbStructure`):
/// `Record=TopLevelDocument|FileName=Main.SchDoc`.
fn in_structure(text: &str) -> Option<&str> {
    text.lines().map(str::trim).filter_map(|l| l.strip_prefix("Record=TopLevelDocument|")).flat_map(|l| l.split('|')).find_map(|f| f.strip_prefix("FileName=")).map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f))
}

/// How many board parts the schematic has, by the sheet symbols above them and their own id.
fn on_boards(p: &Project, symbols: &HashMap<Id, String>) -> usize {
    let paths = parts_by_path(p, symbols, &expand(p));
    p.boards.iter().flat_map(|b| &b.components).filter(|c| paths.contains_key(&c.unique_id)).count()
}

/// What names sheet `i` as the top: its name, or its file where another sheet has that name too.
fn naming(p: &Project, i: usize) -> &str {
    let s = &p.sheets[i];
    if p.sheets.iter().filter(|o| o.name.eq_ignore_ascii_case(&s.name)).count() > 1 { &s.file } else { &s.name }
}

fn with_top(p: &Project, name: &str) -> Project {
    let mut p = p.clone();
    p.params.push(Param { name: TOP_PARAM.into(), value: name.into() });
    p
}

/// Name the top sheet of a project that has several sheets nothing opens: the one its structure
/// file names, else the one whose sheets the board was made from. When neither says, every sheet
/// stays in the design. Returns a warning naming what is left out.
pub fn choose(p: &mut Project, project_file: &Path, symbols: &HashMap<Id, String>) -> Option<String> {
    let tops = candidates(p);
    if tops.len() < 2 || coppercraft_model::param(&p.params, TOP_PARAM).is_some() {
        return None;
    }
    let structure = std::fs::read(project_file.with_extension("PrjPcbStructure")).unwrap_or_default();
    let structure = String::from_utf8_lossy(&structure);
    let named = in_structure(&structure).map(|f| with_top(p, f)).filter(|q| top_sheet(q).is_some());
    let (chosen, why) = match named {
        Some(q) => (q, "the project's structure file names it"),
        None => (from_board(p, &tops, symbols)?, "the board was made from the sheets under it"),
    };
    let top = naming(&chosen, top_sheet(&chosen)?).to_string();
    let left = left_out_names(&chosen).join(", ");
    *p = with_top(p, &top);
    Some(format!("{} sheets have no sheet symbol above them. {top} is used as the top ({why}), so these are in no netlist, BOM or board: {left}. To use another, sch.set_top_sheet", tops.len()))
}

/// The one top sheet that has more of the board's parts under it than any other, and all that
/// the whole project has.
fn from_board(p: &Project, tops: &[usize], symbols: &HashMap<Id, String>) -> Option<Project> {
    let opens = |i: usize| p.sheets[i].items.iter().any(|x| matches!(x.kind, Kind::SheetSymbol(_)));
    let mut found: Vec<(usize, Project)> = tops.iter().filter(|&&i| opens(i)).map(|&i| with_top(p, naming(p, i))).map(|q| (on_boards(&q, symbols), q)).collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let most = found.first()?.0;
    let clear = most > 0 && found.get(1).is_none_or(|f| f.0 < most) && most >= on_boards(p, symbols);
    clear.then(|| found.swap_remove(0).1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel_params_tests::{board_part, sheet_part};
    use coppercraft_model::pcb::{Board, Component as Placed};
    use coppercraft_model::sch::{Item, Sheet, SheetEntry, SheetSymbol};

    /// Old and Main each open Child with a symbol of the same unique id. Main has a part of its own.
    fn project() -> (Project, HashMap<Id, String>) {
        let item = |id, kind| Item { id: Id(id), origin: None, style: Default::default(), kind };
        let symbol = |id| item(id, Kind::SheetSymbol(SheetSymbol { name: "C".into(), file: "Child.SchDoc".into(), entries: vec![SheetEntry::default()], ..Default::default() }));
        let part = |id, d: &str, u: &str| Item { id: Id(id), ..sheet_part(d, u, d) };
        let mut p = Project::new("P");
        for (name, items) in [("Old", vec![symbol(1)]), ("Child", vec![part(2, "R1", "CHILDR1")]), ("Main", vec![symbol(3), part(4, "U1", "MAINU1")])] {
            p.sheets.push(Sheet { name: name.into(), file: format!("{name}.SchDoc"), items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into());
        }
        (p, [(Id(1), "SYM".to_string()), (Id(3), "SYM".to_string())].into())
    }

    fn board(uids: &[&str]) -> Board {
        let mut b = Board::default();
        for (i, u) in uids.iter().enumerate() {
            b.components.push(Placed { id: Id(20 + i as u64), ..board_part("R1", u) }.into());
        }
        b
    }

    fn top(p: &Project) -> Option<&str> {
        top_sheet(p).map(|i| p.sheets[i].name.as_str())
    }

    #[test]
    fn the_structure_file_names_the_top() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("P.PrjPcbStructure"), "Record=TopLevelDocument|FileName=Sheets\\Main.SchDoc\r\nRecord=SheetSymbol|SourceDocument=Main.SchDoc\r\n").unwrap();
        let (mut p, symbols) = project();
        let said = choose(&mut p, &dir.join("P.PrjPcb"), &symbols);
        // One that names a sheet another opens says nothing.
        std::fs::write(dir.join("P.PrjPcbStructure"), "Record=TopLevelDocument|FileName=Child.SchDoc\n").unwrap();
        let (mut q, _) = project();
        let none = choose(&mut q, &dir.join("P.PrjPcb"), &symbols);
        assert_eq!(top(&p), Some("Main"));
        assert!(said.unwrap().contains("in no netlist, BOM or board: Old."));
        assert_eq!((top(&q), none), (None, None));
    }

    #[test]
    fn without_one_the_board_says_which_top_it_was_made_from() {
        let nowhere = Path::new("/nowhere/P.PrjPcb");
        let chosen = |uids: &[&str]| {
            let (mut p, symbols) = project();
            p.boards.push(board(uids).into());
            choose(&mut p, nowhere, &symbols);
            top(&p).map(str::to_string)
        };
        assert_eq!(chosen(&["\\SYM\\CHILDR1", "\\MAINU1"]).as_deref(), Some("Main"));
        assert_eq!(chosen(&["\\SYM\\CHILDR1"]), None, "both have it");
        assert_eq!(chosen(&["\\GONE"]), None);
    }
}
