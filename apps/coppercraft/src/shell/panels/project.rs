//! The project's documents: the file names they save to and which have a tab open; and the badge
//! that says how far a part can be trusted.

use crate::shell::{DocKind, Page, Shell};
use coppercraft_model::file::{DocNames, doc_names};

impl Shell {
    /// The project's file names, cached until the project name, a document or the save path changes.
    pub(in crate::shell) fn pn_names(&mut self) -> DocNames {
        let p = &self.session.project;
        let key: Vec<(u64, String)> = p.sheets.iter().map(|s| (s.id.0, s.name.clone())).chain(p.boards.iter().map(|b| (b.id.0, b.name.clone()))).chain([(u64::MAX, p.name.clone())]).collect();
        let key = (self.session.path.clone(), key);
        match &self.pn.names {
            Some((k, n)) if *k == key => n.clone(),
            _ => {
                let n = doc_names(p, self.session.path.as_deref());
                self.pn.names = Some((key, n.clone()));
                n
            }
        }
    }

    /// The document tabs to show: every sheet and board not closed, named by its file.
    pub(in crate::shell) fn pn_open_docs(&mut self) -> Vec<(String, DocKind, Page)> {
        let names = self.pn_names();
        let p = &self.session.project;
        let all: Vec<(String, DocKind, Page, u64)> = p
            .sheets
            .iter()
            .enumerate()
            .map(|(i, s)| (names.sheets.get(i).cloned().unwrap_or_else(|| s.name.clone()), DocKind::Schematic, Page::Design(i), s.id.0))
            .chain(p.boards.iter().enumerate().map(|(i, b)| (names.boards.get(i).cloned().unwrap_or_else(|| b.name.clone()), DocKind::Pcb, Page::Design(i), b.id.0)))
            .collect();
        let mut docs: Vec<_> = all.iter().filter(|d| !self.pn.closed.contains(&d.3)).map(|d| (d.0.clone(), d.1, d.2)).collect();
        docs.extend(self.pe_docs());
        docs.extend(self.dr_docs());
        docs.extend(self.st_docs());
        docs.extend(self.bom_docs());
        docs.extend(self.gv.docs());
        let dir = crate::shell::outjob_doc::project_dir(self.session.path.as_deref());
        docs.extend(self.oj.docs(dir.as_deref()));
        // Keep a backing document when there are no actual tabs.
        if docs.is_empty() {
            docs.extend(all.into_iter().take(1).map(|d| (d.0, d.1, d.2)));
        }
        docs
    }

    /// Close a sheet's or board's tab; the project keeps the document.
    pub(in crate::shell) fn pn_close_doc(&mut self, kind: DocKind, i: usize) {
        if kind == DocKind::Pcb {
            self.via_forget_picked();
        }
        if let Some(id) = self.pn_doc_id(kind, i) {
            self.pn.closed.insert(id);
            self.rebuild_docs();
        }
    }

    /// Close every sheet and board tab.
    pub(in crate::shell) fn pn_close_all(&mut self) {
        let p = &self.session.project;
        self.pn.closed = p.sheets.iter().map(|s| s.id.0).chain(p.boards.iter().map(|b| b.id.0)).collect();
        self.rebuild_docs();
    }

    /// A project that was just opened shows no tabs, as Altium's; the Projects tree opens them.
    /// Automated runs (screenshots, tests) keep every tab open so `COPPERCRAFT_DOC` and the dev
    /// hooks can pick one.
    pub(in crate::shell) fn pn_opened(&mut self) {
        self.pn.closed.clear();
        if crate::shell::recovery::automated() {
            self.rebuild_docs();
        } else {
            self.pn_close_all();
        }
    }

    /// A project that was just made, or that an agent opened, shows one tab: its first schematic, or
    /// its first board. The Projects tree opens the others.
    pub(in crate::shell) fn pn_show_first(&mut self) {
        self.pn_opened();
        self.pn_open_first();
    }

    /// Show the project's first schematic, or its first board.
    pub(in crate::shell) fn pn_open_first(&mut self) {
        let kind = if self.session.project.sheets.is_empty() { DocKind::Pcb } else { DocKind::Schematic };
        self.pn_open_doc(kind, 0);
    }

    /// No document tab is open (the editor keeps the first document behind an empty page).
    pub(in crate::shell) fn pn_none_open(&self) -> bool {
        self.docs.iter().all(|d| d.sheet().or(d.board()).is_some_and(|i| self.pn_doc_id(d.kind, i).is_some_and(|id| self.pn.closed.contains(&id))))
    }

    pub(in crate::shell) fn pn_doc_id(&self, kind: DocKind, i: usize) -> Option<u64> {
        let p = &self.session.project;
        match kind {
            DocKind::Schematic => p.sheets.get(i).map(|s| s.id.0),
            DocKind::Pcb => p.boards.get(i).map(|b| b.id.0),
        }
    }

    /// Show a document, opening its tab again if it was closed.
    pub(in crate::shell) fn pn_open_doc(&mut self, kind: DocKind, i: usize) {
        if let Some(id) = self.pn_doc_id(kind, i)
            && self.pn.closed.remove(&id)
        {
            self.rebuild_docs();
        }
        if let Some(at) = self.docs.iter().position(|d| d.kind == kind && d.page == Page::Design(i)) {
            self.activate_doc(at);
            self.home.active = false;
        }
    }
}

/// The part's trust badge from its "Verified" parameter: text, colour and what it means.
pub(in crate::shell) fn trust_badge(v: Option<&str>) -> (&'static str, egui::Color32, &'static str) {
    match v.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("yes") => ("Verified", solidcraft_theme::Tokens::get().form_success, "Checked against the datasheet or the IPC standard"),
        Some("reference-checked") => ("Reference-checked", crate::shell::panel_rows::warn_ink(&solidcraft_theme::Tokens::get()), "Footprint compared with a reference library only, not the datasheet"),
        _ => ("Not verified", crate::shell::panel_rows::warn_ink(&solidcraft_theme::Tokens::get()), "Not checked against a datasheet: check the footprint before ordering boards"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn trust_reads_the_verified_parameter() {
        assert_eq!(super::trust_badge(Some("YES")).0, "Verified");
        assert_eq!(super::trust_badge(Some("reference-checked")).0, "Reference-checked");
        assert_eq!(super::trust_badge(Some("no")).0, "Not verified");
        assert_eq!(super::trust_badge(None).0, "Not verified");
    }

    #[test]
    fn a_new_project_with_the_same_documents_gets_its_own_file_names() {
        let mut s = super::Shell::new(&egui::Context::default(), None);
        assert_eq!(s.pn_names().project, "Untitled.ccprj");
        let steps = serde_json::json!([
            {"command": "project.new", "params": {"name": "Widget"}},
            {"command": "sch.sheet.add", "params": {"name": "Sheet1"}},
            {"command": "pcb.board.add", "params": {"name": "PCB1"}},
        ]);
        s.session.run_script(&steps).unwrap();
        assert_eq!(s.session.project.name, "Widget");
        assert_eq!(s.pn_names().project, "Widget.ccprj");
    }
}
