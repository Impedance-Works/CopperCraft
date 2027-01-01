//! The open project and its documents: opening, replacing and listing them.

use super::*;

impl Shell {
    /// A new project with one empty sheet and board, as Altium's File > New > Project gives.
    pub(super) fn new_project(&mut self) {
        let mut s = coppercraft_engine::session();
        let steps = json!([
            {"command": "project.new", "params": prefs::new_project("Untitled")},
            {"command": "sch.sheet.add", "params": prefs::new_sheet("Sheet1")},
            {"command": "pcb.board.add", "params": {"name": "PCB1"}},
        ]);
        s.run_script(&steps).expect("new project");
        s.reset_history();
        s.dirty = false;
        self.replace_project_session(s);
        self.rebuild_docs();
    }

    /// No project: only the Home page, until one is opened or made. A sheet or board added now starts one.
    pub(super) fn no_project(&mut self) {
        let mut s = coppercraft_engine::session();
        s.project.name = "Untitled".into();
        self.replace_project_session(s);
        self.rebuild_docs();
    }

    /// Nothing is open: no file, no sheet, no board, and no part in the editor.
    pub(super) fn nothing_open(&self) -> bool {
        let (s, p) = (&self.session, &self.session.project);
        s.path.is_none() && !s.dirty && p.sheets.is_empty() && p.boards.is_empty() && s.editing.is_empty()
    }

    pub(super) fn sheet_cache_key(
        edits: u64, index: usize, sheet: &coppercraft_model::sch::Sheet,
        preview: Option<(coppercraft_model::geom::Point, bool)>,
    ) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (edits, index, sheet.id.0, sheet.items.len(), preview).hash(&mut hasher);
        hasher.finish()
    }

    pub(super) fn replace_project_session(&mut self, mut session: Session) {
        session.track_document_saves();
        // The project on screen is left: what is autosaved of it is no longer open in a window.
        coppercraft_engine::autosave::let_go(&self.session);
        let store = self.session.altium_originals.clone();
        self.session = session;
        self.ask_save_forget();
        self.v3_reset();
        self.windows = Default::default();
        self.param_manager = None;
        // An open export window would write this project's files into the old one's folder.
        self.export = None;
        self.convert = Default::default();
        // Its OK would write the old project's rules into this one.
        self.rules_ed = Default::default();
        // The last project's import and export notice (its Messages rows go with the clear below).
        self.notice.clear();
        // Compare and its chooser are about the old project's documents.
        (self.cmp, self.store) = Default::default();
        self.variants = Default::default();
        self.docs.clear();
        self.closed_part_tabs.clear();
        self.cancel_pending_tab_close();
        self.document_change_revision = None;
        self.annotation = None;
        // A preview of the old project's sheet symbols means nothing in the new one.
        self.st.sheet_sync = None;
        self.pn.fpm = None;
        self.pn.forget_tree();
        self.bom = Default::default();
        (self.session.refill_pours, self.session.watches_pours) = (false, true);
        self.session.device_sheet_folders = prefs::device_sheet_folders();
        if self.session.altium_originals.is_none() {
            self.session.altium_originals = store.or_else(originals);
        }
        self.session.find_originals();
        self.reset_project_references();
        self.forget_editing_session();
    }

    /// What belongs to the old project's editing session, cleared only when another project replaces it.
    fn forget_editing_session(&mut self) {
        self.net_hl = None;
        self.cross.net = None;
        (self.live, self.drag, self.drag_view) = (None, None, None);
        self.tune.held = None;
        self.live_pair = None;
        self.clear_drag_feedback();
        self.tool = tools::Tool::Select;
        self.plan.forget();
        self.jumps.forget();
    }

    fn reset_project_references(&mut self) {
        self.replace_forget();
        self.sheet_cache = Default::default();
        self.bar = Default::default();
        self.board_cache = Default::default();
        self.layer_views = Default::default();
        self.tiles.forget();
        self.board_pick_cache = Default::default();
        (self.cross.netlist, self.cross.drawn) = (None, None);
        // These are kept by edit count, which another project may have too.
        self.forget_variant_rows();
        self.pn.forget();
        self.bom.forget();
        self.align.pours.forget();
        self.page.forget();
        self.oj.forget();
        self.st.hierarchy_parents.clear();
        self.st.menu = None;
        self.st.selected_entry = None;
        self.pn.pe.sel.clear();
        self.messages.clear(msgs::Dest::Messages);
        self.msg_view.sel = None;
        self.check_reports.clear();
        self.drc = None;
    }

    pub(super) fn refresh_project_references(&mut self, previous_generation: u64, previous_replacement: u64) {
        if self.session.project_replacement() != previous_replacement {
            self.v3_reset();
            self.param_manager = None;
            self.rules_ed = Default::default();
            // Compare and its chooser are about the old project's documents.
            (self.cmp, self.store) = Default::default();
            self.variants = Default::default();
            self.convert = Default::default();
            self.pn.forget_tree();
            self.bom = Default::default();
            self.docs.clear();
            self.closed_part_tabs.clear();
            self.cancel_pending_tab_close();
            // Another revision of the open project keeps its tabs; another project starts with one.
            if self.session.path.is_none() || self.session.path != self.pn.path {
                self.pn_show_first();
            }
            self.forget_editing_session();
        }
        if self.session.project_generation() != previous_generation {
            // Undo and redo leave the layers on screen as they are (#307): only another project forgets them.
            let views = std::mem::take(&mut self.layer_views);
            self.reset_project_references();
            if self.session.project_replacement() == previous_replacement {
                self.layer_views = views;
            }
        }
    }

    /// After a command that said `v`: work it got back from an autosave is shown. A saved project
    /// opens with its tabs closed, maybe behind Home, and recovering it changes neither.
    pub(super) fn show_recovered(&mut self, v: &serde_json::Value) {
        let Some(from) = v["recovered"].as_str() else { return };
        let p = &self.session.project;
        let shown = p.sheets.iter().map(|s| s.id.0).chain(p.boards.iter().map(|b| b.id.0)).any(|id| !self.pn.closed.contains(&id));
        // Only parts came back when it is no project: theirs are the tabs to show.
        if !shown && from.ends_with(".ccprj") {
            self.pn_open_first();
        }
        self.home.active &= self.pn_none_open();
    }

    /// Open a .ccprj (or a lone .ccsch or .ccpcb), or run a .json command script into a new project.
    pub(super) fn open(&mut self, path: &std::path::Path) {
        if gerber_doc::is_fab(path) {
            return self.gv_open(path.to_path_buf());
        }
        if path.extension().is_some_and(|e| e == coppercraft_parts::cclib::EXT) {
            // A library is added to the project, so the Projects panel lists all its parts, and the
            // first one opens in the part editor.
            let parts = match coppercraft_parts::cclib::load(path) {
                Ok(p) if !p.is_empty() => p,
                Ok(_) => return self.messages.push(format!("{} holds no parts", path.display())),
                Err(e) => return self.messages.push(format!("cannot open {}: {e}", path.display())),
            };
            if self.docs.is_empty() {
                self.new_project();
            }
            // Refused (and said in Messages) when it is already listed or is the project's own.
            let listed = self.session.run("library.add", json!({"path": path})).is_ok();
            self.show_panel("view.panel.projects");
            if parts.len() > 1 {
                self.messages.push(format!("{} holds {} parts, listed under Libraries in Projects{}; opened {}", path.display(), parts.len(), if listed { " (library added to the project)" } else { "" }, parts[0].id));
            }
            return self.pe_open(json!({"path": path, "part": parts[0].id}));
        }
        let read = project_open::read(path);
        self.project_read(path, read);
    }

    /// One document tab per sheet and per board.
    pub(super) fn rebuild_docs(&mut self) {
        let mut docs: Vec<Doc> = self.pn_open_docs().into_iter().filter_map(|(name, kind, page)| {
            let key = self.doc_key(kind, page)?;
            Some(Doc::new(key, name, kind, page))
        }).collect();
        let previous = |doc: &Doc| self.docs.iter().position(|old| old.key == doc.key);
        docs.sort_by_key(|doc| previous(doc).unwrap_or(usize::MAX));
        let mut active = None;
        for (i, doc) in docs.iter_mut().enumerate() {
            if let Some(old_index) = previous(doc) {
                let old = &self.docs[old_index];
                (doc.zoom, doc.centre, doc.fit, doc.drawn) = (old.zoom, old.centre, old.fit, old.drawn);
                if old_index == self.active {
                    active = Some(i);
                }
            }
        }
        self.docs = docs;
        self.pn.path.clone_from(&self.session.path);
        self.active = active.unwrap_or_else(|| self.after_close(self.active.min(self.docs.len().saturating_sub(1))));
    }

    pub(super) fn kind(&self) -> DocKind {
        self.docs.get(self.active).map(|d| d.kind).unwrap_or(DocKind::Schematic)
    }

    pub(super) fn label_of(&self, command: &str) -> Option<String> {
        fn find(nodes: &[outline::Node], c: &str) -> Option<String> {
            nodes.iter().find_map(|n| if n.command.as_deref() == Some(c) { Some(n.label.trim_end_matches("...").to_string()) } else { find(&n.children, c) })
        }
        self.ui.all().find_map(|n| find(std::slice::from_ref(n), command))
    }
}
