//! The Schematic Library editor's Tools menu on whole components: rename, copy, remove, step
//! through the library, and carry the open one to the sheets.

use super::dialog::{Part, Popup, Size, button, field, main_button};
use super::{DocKind, Page, Shell};
use coppercraft_engine::commands::part_fp;
use serde_json::json;

/// The Rename or Remove question for one open part.
pub(super) struct Prompt {
    part: String,
    /// The new name; None asks whether to remove it.
    to: Option<String>,
    error: String,
}

impl Shell {
    pub(super) fn schlib_command(&mut self, command: &str) -> bool {
        let Some(tool) = command.strip_prefix("schlib.tools.") else { return false };
        if tool == "update_from_library" {
            return self.usym_command(super::update_symbols::COMMAND);
        }
        const TOOLS: [&str; 9] = ["remove_component", "copy_component", "component_properties", "rename_component", "next_component", "previous_component", "first_component", "last_component", "update_schematics"];
        if !TOOLS.contains(&tool) {
            return false;
        }
        let Some((part, symbol)) = self.pe_active() else {
            self.messages.push("The library editor tools work in a symbol or footprint tab: open a part first (File > New > Library, or right-click a component > Edit Footprint)".into());
            return true;
        };
        let kind = if symbol { DocKind::Schematic } else { DocKind::Pcb };
        match tool {
            "rename_component" => self.pn.part_prompt = Some(Prompt { to: Some(part.id.clone()), part: part.id, error: String::new() }),
            "remove_component" => self.pn.part_prompt = Some(Prompt { part: part.id, to: None, error: String::new() }),
            "copy_component" => {
                if let Some(v) = self.engine("part.copy", json!({"part": part.id}))
                    && let Some(id) = v["part"].as_str()
                {
                    self.lib_show(id, kind);
                    self.messages.push(format!("{id} is a copy of {}; Rename Component names it, and Save puts it in the library", part.id));
                    if let Some(note) = v["note"].as_str() {
                        self.messages.push(note.to_string());
                    }
                }
            }
            "component_properties" => {
                // With no pin or shape picked, Properties shows the component itself.
                self.pn.pe = Default::default();
                self.show_panel("view.panel.properties");
            }
            "update_schematics" => self.schlib_update(&part.id),
            step => self.schlib_step(&part.id, step, kind),
        }
        true
    }

    /// Next, Previous, First or Last Component of the library the open one is in, by name. The one
    /// left is closed unless it has changes, so stepping through a library leaves no trail of tabs.
    fn schlib_step(&mut self, from: &str, step: &str, kind: DocKind) {
        let file = part_fp::save_path(&self.session, from);
        let in_file = file.as_deref().filter(|f| f.exists()).and_then(|f| coppercraft_parts::cclib::load(f).ok()).unwrap_or_default();
        // The project's record of a built-in part it uses is not one of its own.
        let mut ids: Vec<String> = in_file.iter().filter(|p| !coppercraft_parts::starter().contains(p)).map(|p| p.id.clone()).collect();
        ids.extend(self.session.editing.iter().map(|p| p.id.clone()).filter(|id| !coppercraft_engine::commands::footprint::is_footprint(id) && part_fp::save_path(&self.session, id) == file));
        ids.sort_by_key(|id| id.to_lowercase());
        ids.dedup();
        let at = ids.iter().position(|id| id == from).unwrap_or(0);
        let to = match step {
            "first_component" => 0,
            "last_component" => ids.len().saturating_sub(1),
            "next_component" => at + 1,
            _ => at.wrapping_sub(1),
        };
        let Some(id) = ids.get(to).filter(|id| *id != from).cloned() else {
            self.messages.push(match ids.len() {
                0 | 1 => format!("{from} is the only component in its library"),
                n => format!("{from} is the {} of the {n} components in its library", if at == 0 { "first" } else { "last" }),
            });
            return;
        };
        if self.session.editing.iter().any(|p| p.id == id) || self.session.library.get(&id).is_some() {
            self.lib_open_part(&id, kind);
        } else if self.engine("part.open", json!({"part": id, "path": file})).is_some() {
            self.lib_show(&id, kind);
        }
        self.update_document_changes();
        let left = self.docs.iter().filter(|d| self.doc_part(d) == Some(from)).map(|d| d.page).next();
        if let Some(page) = left
            && self.session.editing.iter().any(|p| p.id == id)
            && ![DocKind::Schematic, DocKind::Pcb].iter().any(|k| self.document_changed(*k, page))
        {
            if let Some(key) = self.session.editing.iter().find(|p| p.id == from).map(|p| p.key()) {
                self.closed_part_tabs.retain(|(k, _)| *k != key);
            }
            self.engine("part.close", json!({"part": from}));
            self.lib_show(&id, kind);
        }
    }

    /// The id of the part a document tab edits.
    fn doc_part(&self, doc: &super::Doc) -> Option<&str> {
        doc.page.part().and_then(|i| self.session.editing.get(i)).map(|p| p.id.as_str())
    }

    /// Update Schematics: save the open part if it has changes, then list what changes on the
    /// components placed from it in the change order.
    fn schlib_update(&mut self, id: &str) {
        self.update_document_changes();
        let page = self.docs.get(self.active).map_or(Page::Design(0), |d| d.page);
        if self.session.library.get(id).is_none() || [DocKind::Schematic, DocKind::Pcb].iter().any(|k| self.document_changed(*k, page)) {
            let part = id.to_string();
            return self.lib_save(id, move |shell| {
                shell.update_document_changes();
                if !shell.document_changed(DocKind::Schematic, page) {
                    shell.schlib_list_updates(&part);
                } // Else Save said why.
            });
        }
        self.schlib_list_updates(id);
    }

    fn schlib_list_updates(&mut self, id: &str) {
        if !self.session.uses_part(id) {
            self.messages.push(format!("No component on the schematic is placed from {id}; place it from the Components panel"));
        } else {
            self.usym_for_part(id);
        }
    }

    /// The Rename Component and Remove Component questions.
    pub(super) fn schlib_prompt(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.pn.part_prompt.take() else { return };
        if !self.session.editing.iter().any(|e| e.id == p.part) {
            return;
        }
        let rename = p.to.is_some();
        let (title, action) = if rename { ("Rename Component", "Rename") } else { ("Remove Component", "Remove") };
        let (mut go, mut cancel) = (false, false);
        let ready = p.to.as_ref().is_none_or(|to| !to.trim().is_empty() && to.trim() != p.part);
        let shown = Popup { id: "schlib_prompt", title, subtitle: &p.part, size: Size::Small }.show_modal(ctx, |ui, at| match at {
            Part::Body => match &mut p.to {
                Some(to) => {
                    ui.label("New name");
                    let r = field(ui, to, ui.available_width());
                    if !r.has_focus() && p.error.is_empty() && !r.lost_focus() {
                        r.request_focus();
                    }
                    ui.label("Components placed from it stay linked. The library file is changed at once.");
                }
                None => {
                    ui.label(format!("Remove {} from its library? Undo does not bring it back. Its footprint stays.", p.part));
                }
            },
            Part::Buttons => {
                go |= main_button(ui, action, ready).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {
                if !p.error.is_empty() {
                    ui.colored_label(solidcraft_theme::Tokens::get().error, &p.error);
                }
            }
        });
        if (go || shown.enter) && ready {
            self.schlib_answer(p);
        } else if !cancel && !shown.close {
            self.pn.part_prompt = Some(p);
        }
    }

    fn schlib_answer(&mut self, mut p: Prompt) {
        let kind = self.docs.get(self.active).map_or(DocKind::Schematic, |d| d.kind);
        let key = self.session.editing.iter().find(|d| d.id == p.part).map(|d| d.key());
        let done = match &p.to {
            Some(to) => self.engine("part.rename", json!({"part": p.part, "to": to.trim()})).map(|v| {
                let id = v["part"].as_str().unwrap_or_default().to_string();
                self.lib_show(&id, kind);
            }),
            None => self.engine("part.delete", json!({"part": p.part})).map(|_| {
                self.closed_part_tabs.retain(|(id, _)| Some(*id) != key);
                self.rebuild_docs();
                if self.pn_none_open() {
                    self.home_show();
                }
            }),
        };
        if done.is_none() {
            p.error = self.messages.items.last().map(|m| m.text.clone()).unwrap_or_default();
            self.pn.part_prompt = Some(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Shell;
    use serde_json::json;

    /// A saved project whose library holds A, B and C, with B open at its symbol.
    fn bench(name: &str) -> (Shell, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("coppercraft-schlib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        for id in ["A", "B", "C"] {
            shell.session.run("part.open", json!({"part": "RES-0603", "as": id})).unwrap();
            shell.session.run("part.save", json!({"part": id})).unwrap();
            shell.session.run("part.close", json!({"part": id})).unwrap();
        }
        shell.lib_open_part("B", super::DocKind::Schematic);
        (shell, dir)
    }

    fn open(shell: &Shell) -> Vec<&str> {
        shell.session.editing.iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn next_and_previous_step_through_the_library_and_keep_only_changed_parts_open() {
        let (mut shell, dir) = bench("step");
        shell.dispatch("schlib.tools.next_component");
        assert_eq!((open(&shell), shell.pe_active().unwrap().0.id), (vec!["C"], "C".to_string()));
        shell.dispatch("schlib.tools.next_component");
        assert!(shell.messages.items.last().unwrap().text.contains("last of the 3"));
        shell.dispatch("schlib.tools.first_component");
        assert_eq!(open(&shell), ["A"]);
        shell.session.run("part.set", json!({"part": "A", "description": "changed"})).unwrap();
        shell.dispatch("schlib.tools.last_component");
        assert_eq!((open(&shell), shell.pe_active().unwrap().0.id), (vec!["A", "C"], "C".to_string()));
        shell.dispatch("schlib.tools.previous_component");
        assert_eq!(shell.pe_active().unwrap().0.id, "B");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_copy_and_remove_act_on_the_open_component() {
        let (mut shell, dir) = bench("edit");
        shell.dispatch("schlib.tools.rename_component");
        let mut p = shell.pn.part_prompt.take().unwrap();
        p.to = Some("C".into());
        shell.schlib_answer(p);
        let mut p = shell.pn.part_prompt.take().expect("a taken name asks again");
        assert!(p.error.contains("already exists"), "{}", p.error);
        p.to = Some("BEST".into());
        shell.schlib_answer(p);
        assert_eq!(shell.pe_active().unwrap().0.id, "BEST");
        shell.dispatch("schlib.tools.copy_component");
        assert_eq!(shell.pe_active().unwrap().0.id, "BEST_1");
        shell.dispatch("schlib.tools.remove_component");
        let p = shell.pn.part_prompt.take().unwrap();
        shell.schlib_answer(p);
        assert_eq!(open(&shell), ["BEST"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_schematics_saves_and_lists_only_the_components_of_this_part() {
        let (mut shell, dir) = bench("update");
        for (part, des, x) in [("B", "R1", "1000mil"), ("C", "R2", "2000mil")] {
            shell.session.run("sch.place.part", json!({"sheet": 0, "part": part, "at": [x, "2000mil"], "designator": des})).unwrap();
        }
        shell.dispatch("schlib.tools.update_schematics");
        assert!(!shell.eco.open && shell.messages.items.last().unwrap().text.contains("already match"));
        shell.session.run("part.set", json!({"part": "B", "description": "another"})).unwrap();
        shell.dispatch("schlib.tools.update_schematics");
        assert_eq!(shell.session.library.get("B").unwrap().description, "another");
        assert!(shell.eco.open && shell.eco.list.rows.iter().all(|r| r.line.object == "R1"), "{:?}", shell.eco.list.rows);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
