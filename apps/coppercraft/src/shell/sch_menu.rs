//! The schematic sheet's right-click menu, and double-click for Properties.

use super::Shell;
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::sch;
use serde_json::json;

/// One row of the menu: a title with its command, a submenu, or a line.
enum Row {
    Item(&'static str, &'static str, bool),
    Sub(&'static str, bool, Vec<Row>),
    Line,
}

use Row::{Item, Line, Sub};

fn place() -> Row {
    Sub("Place", true, [
        ("Part...", "sch.place.part"), ("Wire", "sch.place.wire"), ("Bus", "sch.place.bus"),
        ("Net Label", "sch.place.net_label"), ("Power Port", "sch.place.power_port"), ("Port", "sch.place.port"),
        ("Sheet Symbol", "sch.place.sheet_symbol"), ("No ERC", "sch.place.directives.no_erc"), ("Text String", "sch.place.text"),
    ].map(|(title, id)| Item(title, id, true)).into())
}

impl Shell {
    /// The rows for a right-click on `target`, or on empty sheet.
    fn sch_menu_rows(&self, sheet: usize, target: Option<u64>) -> Vec<Row> {
        let selected = self.session.selection.len();
        let Some(id) = target else {
            return vec![
                Item("Add Comment", "add_comment", true), Item("Comment and Draw", "comment_draw", true), Line,
                place(), Line,
                Item("Paste", "edit.paste", true), Item("Select All", "edit.select.all", true), Line,
                Item("Fit Document", "view.fit_document", true), Item("Fit All Objects", "view.zoom_fit", true),
                Item("Zoom In", "view.zoom_in", true), Item("Zoom Out", "view.zoom_out", true), Line,
                Item("Properties", "edit.properties", true),
            ];
        };
        let kind = self.session.project.sheets.get(sheet)
            .and_then(|s| s.items.iter().find(|item| item.id.0 == id))
            .map(|item| &item.kind);
        let symbol = match kind { Some(sch::Kind::SheetSymbol(symbol)) => Some(symbol), _ => None };
        let mut rows = vec![Item("Add Comment", "add_comment", true), Item("Comment and Draw", "comment_draw", true), Line];
        if let Some(symbol) = symbol {
            let linked = coppercraft_connect::child_sheet(&self.session.project, symbol).is_some();
            rows.extend([
                Item("Open Sub Sheet", "open_sub_sheet", linked),
                Item("Create Sheet From Sheet Symbol", "sch.design.create_sheet_from_symbol", !linked),
                Item("Synchronize Sheet Entries and Ports", "synchronize", linked),
                Line,
            ]);
        }
        if matches!(kind, Some(sch::Kind::Component(_))) {
            rows.extend([Item("Update Symbol From Library...", "sch.tools.update_from_libraries", true), Line]);
        }
        if matches!(kind, Some(sch::Kind::Wire { .. } | sch::Kind::Bus { .. })) {
            rows.extend([Item("Break Wire", "edit.break_wire", true), Line]);
        }
        let align = [
            ("Align Left", "edit.align.align_left"), ("Align Right", "edit.align.align_right"),
            ("Align Horizontal Centers", "edit.align.align_horizontal_centers"),
            ("Align Top", "edit.align.align_top"), ("Align Bottom", "edit.align.align_bottom"),
            ("Align Vertical Centers", "edit.align.align_vertical_centers"),
            ("Distribute Horizontally", "edit.align.distribute_horizontally"),
            ("Distribute Vertically", "edit.align.distribute_vertically"),
        ];
        if matches!(kind, Some(sch::Kind::Component(_))) {
            rows.extend([Item("Replace Component...", "sch.component.replace", true), Line]);
        }
        rows.extend([
            Item("Cut", "edit.cut", true), Item("Copy", "edit.copy", true), Item("Paste", "edit.paste", true),
            Item("Delete", "edit.delete", true), Line,
            Item("Rotate", "edit.rotate", true), Item("Mirror Horizontally", "edit.mirror_x", true),
            Item("Mirror Vertically", "edit.mirror_y", true),
            Sub("Align", selected > 1, align.map(|(title, id)| Item(title, id, true)).into()), Line,
            Item("Find Similar Objects...", "edit.find_similar", true), place(), Line,
            Item("Properties", "edit.properties", true),
        ]);
        rows
    }

    /// Right-click on the sheet with the select tool. The object under the cursor is selected
    /// first, unless it is already part of the selection, so the commands act on what was clicked.
    pub(super) fn sch_menu(&mut self, resp: &egui::Response, raw: Option<Point>, tol: Coord, busy: bool) {
        let Some(sheet) = self.sheet_index() else { return };
        if busy || self.tool_active() || self.st.tool.is_some() {
            self.st.menu = None;
            return;
        }
        if resp.secondary_clicked() {
            self.sch_menu_open(sheet, raw, tol);
        }
        let Some((document_id, target)) = self.st.menu else { return };
        let Some(document) = self.session.project.sheets.get(sheet) else { return };
        if document.id != document_id {
            return;
        }
        let rows = self.sch_menu_rows(sheet, target.map(|id| id.0));
        let mut chosen = None;
        resp.context_menu(|ui| show(ui, &rows, &mut chosen));
        let id = target.map(|id| id.0);
        match chosen {
            Some("add_comment") => self.review_new(),
            Some("comment_draw") => self.review_new_drawing(),
            Some("open_sub_sheet") => {
                if let Some(id) = id {
                    self.open_clicked_sheet_symbol(sheet, id);
                }
            }
            Some("synchronize") => self.sheet_sync_open(id.map(|id| (sheet, id))),
            Some("sch.design.create_sheet_from_symbol") => {
                self.engine("sch.design.create_sheet_from_symbol", json!({"sheet": sheet, "id": id}));
            }
            Some(command) => self.dispatch(command),
            None => {}
        }
    }

    fn sch_menu_open(&mut self, sheet: usize, raw: Option<Point>, tol: Coord) {
        let hit = raw.and_then(|at| self.pick_at(at, tol));
        if let Some(at) = raw {
            self.review.right_clicked(hit, at, tol);
        }
        if let Some(hit) = hit {
            self.sch_select(hit);
        }
        let target = match hit {
            Some(Sel::Sheet { id, .. }) => Some(coppercraft_model::Id(id)),
            _ => None,
        };
        self.st.menu = self.session.project.sheets.get(sheet).map(|s| (s.id, target));
    }

    fn sch_select(&mut self, hit: Sel) {
        if !self.session.selection.contains(&hit) {
            self.st.selected_entry = None;
            let _ = self.session.run("edit.select", json!({"items": [hit]}));
        }
    }

    /// Double-click on an object: a linked sheet symbol opens its sheet, anything else opens the
    /// Properties panel, showing it if it is closed.
    pub(super) fn sch_double_click(&mut self, hit: Sel) {
        let Sel::Sheet { sheet, id } = hit else {
            self.sch_select(hit);
            return self.dispatch("edit.properties");
        };
        let project = &self.session.project;
        let linked = project.sheets.get(sheet)
            .and_then(|s| s.items.iter().find(|item| item.id.0 == id))
            .is_some_and(|item| matches!(&item.kind, sch::Kind::SheetSymbol(symbol) if coppercraft_connect::child_sheet(project, symbol).is_some()));
        if linked {
            self.open_clicked_sheet_symbol(sheet, id);
        } else {
            self.sch_select(hit);
            if self.covered(sheet).is_some() {
                self.cover_flash();
            }
            self.dispatch("edit.properties");
        }
    }
}

fn show(ui: &mut egui::Ui, rows: &[Row], chosen: &mut Option<&'static str>) {
    for row in rows {
        match row {
            Item(title, id, enabled) => {
                if ui.add_enabled(*enabled, egui::Button::new(*title)).clicked() {
                    *chosen = Some(id);
                    ui.close();
                }
            }
            Sub(title, enabled, rows) => {
                ui.add_enabled_ui(*enabled, |ui| ui.menu_button(*title, |ui| show(ui, rows, chosen)));
            }
            Line => {
                ui.separator();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tools::Click;
    use super::super::{DocKind, Shell};
    use super::*;
    use coppercraft_model::geom::pt;
    const MIL: Coord = 25_400;

    #[test]
    fn right_click_selects_the_object_and_double_click_opens_properties() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
        let sheet = shell.sheet_index().unwrap();
        let at = pt(1000 * MIL, 2000 * MIL);
        shell.session.run("sch.place.port", json!({"sheet": sheet, "at": ["1000mil", "2000mil"], "name": "VIN", "io": "input"})).unwrap();
        shell.session.run("edit.select", json!({"items": []})).unwrap();
        let tol = 20 * MIL;
        let on = pt(at.x + 50 * MIL, at.y);

        shell.sch_menu_open(sheet, Some(on), tol);
        assert_eq!(shell.session.selection.len(), 1);
        assert!(shell.st.menu.is_some_and(|(_, target)| target.is_some()));
        shell.session.run("sch.place.port", json!({"sheet": sheet, "at": ["1000mil", "3000mil"], "name": "OUT", "io": "output"})).unwrap();
        shell.dispatch("edit.select.all");
        assert_eq!(shell.session.selection.len(), 2);
        let both = shell.session.selection.clone();
        shell.sch_menu_open(sheet, Some(on), tol);
        assert_eq!(shell.session.selection, both, "a right click inside the selection keeps it");

        shell.sch_menu_open(sheet, Some(pt(5000 * MIL, 5000 * MIL)), tol);
        assert!(shell.st.menu.is_some_and(|(_, target)| target.is_none()));

        shell.session.run("edit.select", json!({"items": []})).unwrap();
        shell.dock_requests.clear();
        shell.tool_click(on, Click::Double, tol);
        assert_eq!(shell.session.selection.len(), 1);
        assert_eq!(shell.dock_requests.len(), 1);
    }
}
