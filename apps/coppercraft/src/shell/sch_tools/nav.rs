//! Design > Navigate Hierarchy and Synchronize Sheet Entries and Ports: go down from a sheet
//! symbol to its sheet, up from a sheet to the symbol that stands for it, and make the entries
//! and ports agree. Also Select PCB Components: from the selected parts to their footprints on the board.

use super::super::{DocKind, Shell};
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_model::geom::Point;
use coppercraft_model::{Id, Project, sch};
use egui::pos2;
use serde_json::json;

/// The parent sheet and symbol, preferring the symbol used to enter the child if it still links there.
fn parent_of(p: &Project, child: usize, entered_by: Option<Id>) -> Option<(usize, Id)> {
    let mut parents = p.sheets.iter().enumerate().flat_map(|(si, sh)| sh.items.iter().map(move |i| (si, i))).filter_map(|(si, i)| match &i.kind {
        sch::Kind::SheetSymbol(ss) if si != child && coppercraft_connect::child_sheet(p, ss) == Some(child) => Some((si, i.id)),
        _ => None,
    });
    let first = parents.next()?;
    entered_by.filter(|id| *id != first.1).and_then(|id| parents.find(|&(_, symbol)| symbol == id)).or(Some(first))
}

/// The child sheet and selected symbol, or the only symbol on `sheet`.
fn child_of(p: &Project, sheet: usize, sel: &[Sel]) -> Option<(usize, Id)> {
    let sh = p.sheets.get(sheet)?;
    let symbols: Vec<&sch::Item> = sh.items.iter().filter(|i| matches!(i.kind, sch::Kind::SheetSymbol(_))).map(|i| &**i).collect();
    let picked = symbols.iter().find(|i| sel.contains(&Sel::Sheet { sheet, id: i.id.0 })).or(if symbols.len() == 1 { symbols.first() } else { None })?;
    linked_child(p, sheet, picked)
}

fn linked_child(project: &Project, sheet: usize, item: &sch::Item) -> Option<(usize, Id)> {
    let sch::Kind::SheetSymbol(symbol) = &item.kind else { return None };
    coppercraft_connect::child_sheet(project, symbol).filter(|&child| child != sheet).map(|child| (child, item.id))
}

impl Shell {
    pub(in crate::shell) fn open_clicked_sheet_symbol(&mut self, sheet: usize, id: u64) {
        let project = &self.session.project;
        let target = project.sheets.get(sheet)
            .and_then(|source| source.items.iter().find(|item| item.id.0 == id))
            .and_then(|item| linked_child(project, sheet, item));
        if let Some((child, symbol)) = target {
            let _ = self.session.run("edit.select", json!({"items": []}));
            self.nav_enter(child, symbol);
        }
    }

    pub(in crate::shell) fn sch_nav_command(&mut self, command: &str) -> bool {
        // Edit > Parameter Manager and Tools > Parameter Manager open the Parameter Editor Options, then the table dialog.
        if command == "edit.parameter_manager" || command == "sch.tools.parameter_manager" {
            self.show_param_manager();
            return true;
        }
        let Some(sheet) = self.sheet_index() else { return false };
        match command {
            "sch.design.navigate_hierarchy.down_hierarchy" => self.nav_down(sheet),
            "sch.design.navigate_hierarchy.up_hierarchy" => self.nav_up(sheet),
            "sch.design.navigate_hierarchy.up_down_hierarchy" => {
                if let Some((child, symbol)) = child_of(&self.session.project, sheet, &self.session.selection) {
                    self.nav_enter(child, symbol);
                } else {
                    self.nav_up(sheet);
                }
            }
            "sch.design.synchronize_sheet_entries_and_ports" => self.sheet_sync_open(None),
            "sch.tools.select_pcb_components" => self.nav_to_board(),
            _ => return false,
        }
        true
    }

    /// Select the footprints of the selected schematic parts and show them on their board.
    fn nav_to_board(&mut self) {
        let parts: Vec<Sel> = super::super::cross::counterparts(&self.session.project, &self.session.selection).into_iter().filter(|s| matches!(s, Sel::Board { .. })).collect();
        let Some(&Sel::Board { board, id }) = parts.first() else {
            self.messages.push("Show in Editor: select parts on the sheet first; their footprints are found on the board by designator (Update PCB if they are not there yet)".into());
            return;
        };
        self.engine("edit.select", json!({"items": parts}));
        let Some(d) = self.docs.iter().position(|d| d.board() == Some(board)) else {
            self.messages.push("Show in Editor: the board is closed; open it from the Projects panel".into());
            return;
        };
        self.active = d;
        if let Some(c) = self.session.project.boards[board].components.iter().find(|c| c.id.0 == id) {
            let at = c.placement.at;
            let doc = &mut self.docs[d];
            doc.centre = pos2(at.x as f32 / view::NM_PER_MIL, at.y as f32 / view::NM_PER_MIL);
            doc.fit = None;
        }
        self.messages.push(format!("Show in Editor: {} footprint{} selected on the board", parts.len(), if parts.len() == 1 { "" } else { "s" }));
    }

    fn nav_down(&mut self, sheet: usize) {
        match child_of(&self.session.project, sheet, &self.session.selection) {
            Some((child, symbol)) => self.nav_enter(child, symbol),
            None => self.messages.push("Down Hierarchy: select a sheet symbol first (its sheet opens)".into()),
        }
    }

    fn nav_enter(&mut self, child: usize, symbol: Id) {
        self.st.hierarchy_parents.insert(self.session.project.sheets[child].id, symbol);
        self.pn_open_doc(DocKind::Schematic, child);
    }

    fn nav_up(&mut self, sheet: usize) {
        let project = &self.session.project;
        let child = &project.sheets[sheet];
        let Some((parent, id)) = parent_of(project, sheet, self.st.hierarchy_parents.get(&child.id).copied()) else {
            self.messages.push(format!("Up Hierarchy: no sheet symbol stands for {} (it is a top sheet)", child.name));
            return;
        };
        let at = project.sheets[parent].items.iter().find(|i| i.id == id).and_then(|i| match &i.kind {
            sch::Kind::SheetSymbol(ss) => Some(Point { x: ss.at.x + ss.size.x / 2, y: ss.at.y - ss.size.y / 2 }),
            _ => None,
        });
        self.pn_open_doc(DocKind::Schematic, parent);
        self.engine("edit.select", json!({"items": [{"in": "sheet", "sheet": parent, "id": id.0}]}));
        if let (Some(at), Some(doc)) = (at, self.docs.get_mut(self.active)) {
            doc.centre = pos2(at.x as f32 / view::NM_PER_MIL, at.y as f32 / view::NM_PER_MIL);
            doc.fit = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_and_down_find_each_other() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
        s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "1000mil"], "name": "VIN"})).unwrap();
        let id = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "child_sheet": "Power"})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(parent_of(&s.project, 1, None), Some((0, Id(id))));
        assert_eq!(parent_of(&s.project, 0, None), None);
        assert_eq!(child_of(&s.project, 0, &[]), Some((1, Id(id))), "the only symbol needs no selection");
        assert_eq!(child_of(&s.project, 1, &[]), None);
    }

    #[test]
    fn double_click_opens_the_hit_symbol_child_and_remembers_its_parent() {
        use crate::shell::tools::Click;
        use coppercraft_model::geom::{mil, pt};
        let mut session = coppercraft_engine::session();
        for name in ["Parent", "First Child", "Second Child"] {
            session.run("sch.sheet.add", json!({"name": name})).unwrap();
        }
        let first = session.run("sch.place.sheet_symbol", json!({
            "sheet": 0, "at": ["1000mil", "3000mil"], "child_sheet": "First Child",
        })).unwrap()["id"].as_u64().unwrap();
        let second = session.run("sch.place.sheet_symbol", json!({
            "sheet": 0, "at": ["4000mil", "3000mil"], "child_sheet": "Second Child",
        })).unwrap()["id"].as_u64().unwrap();
        session.run("sch.place.sheet_symbol", json!({
            "sheet": 0, "at": ["7000mil", "3000mil"], "name": "Empty", "file": "Empty.SchDoc",
        })).unwrap();
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.np_use(session, String::new());
        shell.pn_close_doc(DocKind::Schematic, 2);
        shell.pn_open_doc(DocKind::Schematic, 0);
        shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: 0, id: first }]})).unwrap();
        shell.tool_click(pt(mil(7400.0), mil(2700.0)), Click::Double, mil(20.0));
        assert_eq!(shell.sheet_index(), Some(0));
        assert_eq!(shell.session.project.sheets.len(), 3);
        shell.tool_click(pt(mil(4400.0), mil(2700.0)), Click::Double, mil(20.0));
        assert_eq!(shell.sheet_index(), Some(2));
        assert!(shell.session.selection.is_empty());
        assert!(shell.sch_nav_command("sch.design.navigate_hierarchy.up_hierarchy"));
        assert_eq!(shell.sheet_index(), Some(0));
        assert_eq!(shell.session.selection, [Sel::Sheet { sheet: 0, id: second }]);
    }

    #[test]
    fn hierarchy_reopens_closed_sheets_and_returns_to_the_entered_symbol() {
        let mut session = coppercraft_engine::session();
        for name in ["First Parent", "Second Parent", "Shared Child"] {
            session.run("sch.sheet.add", json!({"name": name})).unwrap();
        }
        let symbols: Vec<_> = (0..2).map(|sheet| {
            session.run("sch.place.sheet_symbol", json!({"sheet": sheet, "at": ["1000mil", "3000mil"], "child_sheet": "Shared Child"})).unwrap()["id"].as_u64().unwrap()
        }).collect();
        assert_eq!(parent_of(&session.project, 2, None), Some((0, Id(symbols[0]))));
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.np_use(session, String::new());
        shell.pn_close_doc(DocKind::Schematic, 2);
        shell.pn_open_doc(DocKind::Schematic, 1);

        assert!(shell.sch_nav_command("sch.design.navigate_hierarchy.down_hierarchy"));
        assert_eq!(shell.sheet_index(), Some(2));
        shell.pn_close_doc(DocKind::Schematic, 1);
        assert!(shell.sch_nav_command("sch.design.navigate_hierarchy.up_hierarchy"));
        assert_eq!(shell.sheet_index(), Some(1));
        assert_eq!(shell.session.selection, [Sel::Sheet { sheet: 1, id: symbols[1] }]);

        assert!(shell.sch_nav_command("sch.design.navigate_hierarchy.down_hierarchy"));
        assert_eq!(shell.sheet_index(), Some(2));
        assert!(!shell.st.hierarchy_parents.is_empty());
        shell.engine("edit.undo", json!({})).expect("undo the second sheet symbol");
        assert!(shell.st.hierarchy_parents.is_empty());
        shell.engine("edit.redo", json!({})).expect("redo the second sheet symbol");
        assert!(shell.sch_nav_command("sch.design.navigate_hierarchy.up_hierarchy"));
        assert_eq!(shell.sheet_index(), Some(0));
        assert_eq!(shell.session.selection, [Sel::Sheet { sheet: 0, id: symbols[0] }]);
    }
}
