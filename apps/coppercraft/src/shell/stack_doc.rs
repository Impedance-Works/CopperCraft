//! Design > Layer Stack Manager as a document tab tied to its board, as Altium's: the stackup and
//! impedance tabs, edited with the `pcb.layer.*` and `pcb.stack.*` commands, so Save (the project)
//! and Undo (the session) work as on the board itself. Closing the tab leaves the board alone.

use super::{DocKind, Shell, panels::PART_DOC};
use egui::{Sense, Ui};

/// Layer Stack Manager tabs use indices from here up: above the part editor's, below the DRC report's.
pub(super) const STACK_DOC: usize = PART_DOC + PART_DOC / 16;
const _: () = assert!(STACK_DOC > PART_DOC && STACK_DOC + 1_000_000 < super::drc_doc::DRC_DOC);

/// The page of a document tab made of controls: what the panels leave free, on the page's colour.
pub(super) fn page(ui: &mut Ui) -> Ui {
    let t = solidcraft_theme::Tokens::get();
    let full = ui.available_rect_before_wrap();
    ui.painter().rect_filled(full, 0.0, t.file_background);
    let area = super::docking::uncovered().map(|f| f.intersect(full)).filter(|r| r.width() > 300.0 && r.height() > 200.0).unwrap_or(full).shrink(t.space_16);
    ui.allocate_rect(full, Sense::hover());
    ui.new_child(egui::UiBuilder::new().max_rect(area))
}

impl Shell {
    /// The tabs of the open stack managers; one whose board is gone is dropped.
    pub(super) fn st_docs(&mut self) -> Vec<(String, DocKind, usize)> {
        let boards: Vec<(u64, String)> = self.session.project.boards.iter().map(|b| (b.id.0, b.name.clone())).collect();
        self.pn.stacks.retain(|id| boards.iter().any(|b| b.0 == *id));
        self.pn.stacks.iter().enumerate().filter_map(|(i, id)| boards.iter().find(|b| b.0 == *id).map(|b| (format!("Layer Stack Manager ({})", b.1), DocKind::Pcb, STACK_DOC + i))).collect()
    }

    /// The board a stack tab at doc index `index` belongs to, if it is one.
    pub(super) fn st_board_of(&self, index: usize) -> Option<usize> {
        let id = self.pn.stacks.get(index.checked_sub(STACK_DOC)?)?;
        self.session.project.boards.iter().position(|b| b.id.0 == *id)
    }

    /// Whether the tab at `i` is a Layer Stack Manager.
    pub(super) fn st_is(&self, i: usize) -> bool {
        self.docs.get(i).is_some_and(|d| d.index >= STACK_DOC && d.index - STACK_DOC < self.pn.stacks.len())
    }

    /// Open (or show) the Layer Stack Manager tab of board `board`.
    pub(super) fn st_open(&mut self, board: usize) {
        let Some(id) = self.session.project.boards.get(board).map(|b| b.id.0) else {
            return self.messages.push("There is no board to manage the layer stack of (add a PCB first)".into());
        };
        if !self.pn.stacks.contains(&id) {
            self.pn.stacks.push(id);
        }
        self.rebuild_docs();
        let k = self.pn.stacks.iter().position(|s| *s == id).unwrap_or(0);
        if let Some(d) = self.docs.iter().position(|d| d.index == STACK_DOC + k) {
            self.active = d;
            self.home.active = false;
            self.tool = super::tools::Tool::Select;
        }
    }

    /// Close the stack tab at `i`; the board and its stack stay.
    pub(super) fn st_close(&mut self, i: usize) {
        if let Some(k) = self.docs.get(i).and_then(|d| d.index.checked_sub(STACK_DOC)).filter(|&k| k < self.pn.stacks.len()) {
            self.pn.stacks.remove(k);
            self.rebuild_docs();
        }
    }

    #[cfg(test)]
    pub(super) fn dt_close_for_test(&mut self, i: usize) {
        self.st_close(i);
    }

    /// The editor of a stack tab. False when the active tab is not one.
    pub(super) fn st_canvas(&mut self, ui: &mut Ui) -> bool {
        if !self.st_is(self.active) {
            return false;
        }
        let Some(bi) = self.st_board_of(self.docs[self.active].index) else { return false };
        let ui = &mut page(ui);
        let view = ui.available_size();
        egui::ScrollArea::both().id_salt("layer-stack-doc").auto_shrink([false, false]).show(ui, |ui| {
            self.pn_stack(ui, bi, view);
            super::panel_fields::draw(ui, "panel.layer_stack_manager");
        });
        true
    }
}
