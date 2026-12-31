//! Taking a sheet or board out of the project: Remove from Project keeps its file, Delete File
//! moves it to the Trash at the next save, after a question that names it.

use super::recovery::Confirm;
use super::{DocKind, Shell};
use coppercraft_model::file::DocFile;
use serde_json::json;

/// A file as a question names it: in full when it is not in the project's own folder.
fn shown_name(file: &DocFile) -> String {
    if file.outside { file.path.display().to_string() } else { file.path.file_name().unwrap_or_default().to_string_lossy().into_owned() }
}

/// The command that takes a sheet or board out of the project, and deletes `file` if given.
fn remove_command(kind: DocKind, i: usize, file: Option<&std::path::Path>) -> (&'static str, serde_json::Value) {
    let delete = file.map_or(json!(false), |f| json!(f));
    match kind {
        DocKind::Schematic => ("sch.sheet.remove", json!({"sheet": i, "delete_file": delete})),
        DocKind::Pcb => ("pcb.board.remove", json!({"board": i, "delete_file": delete})),
    }
}

impl Shell {
    /// The sheet or board in front, for the menu command `what` that takes it out of the project.
    fn vw_leaving(&mut self, what: &str) -> Option<(DocKind, usize)> {
        let front = self.docs.get(self.active).and_then(|d| d.sheet().map(|i| (DocKind::Schematic, i, d.name.clone())).or_else(|| d.board().map(|i| (DocKind::Pcb, i, d.name.clone()))));
        let Some((kind, i, name)) = front else {
            self.messages.push(format!("{what}: open the sheet or board first"));
            return None;
        };
        let p = &self.session.project;
        if p.sheets.len() + p.boards.len() <= 1 {
            self.messages.push(format!("{what}: {name} is the project's only document"));
            return None;
        }
        Some((kind, i))
    }

    pub(super) fn vw_remove_document(&mut self) {
        let Some((kind, i)) = self.vw_leaving("Remove from Project") else { return };
        let file = self.doc_file(kind, i).map(|f| format!(" Its file, {}, stays on disk: Add Existing to Project adds it back.", shown_name(&f)));
        self.confirm(Confirm {
            title: "Remove from Project",
            text: format!("Remove {} and everything on it from the project?{}", self.name_of(kind, i), file.unwrap_or_default()),
            yes: "Remove",
            run: remove_command(kind, i, None),
            reload: None,
            other: None,
            then: None,
        });
    }

    pub(super) fn vw_delete_file(&mut self) {
        let Some((kind, i)) = self.vw_leaving("Delete File") else { return };
        self.ask_delete_file(kind, i);
    }

    /// The file of a sheet or board, when it has one on disk.
    pub(super) fn doc_file(&self, kind: DocKind, i: usize) -> Option<DocFile> {
        let p = &self.session.project;
        let id = match kind {
            DocKind::Schematic => p.sheets.get(i)?.id,
            DocKind::Pcb => p.boards.get(i)?.id,
        };
        coppercraft_model::file::doc_file(p, self.session.path.as_deref()?, id).filter(|f| f.path.is_file())
    }

    /// Ask whether to delete the file of a sheet or board, naming it, in full when it is not in
    /// the project's own folder.
    pub(super) fn ask_delete_file(&mut self, kind: DocKind, i: usize) {
        let name = self.name_of(kind, i);
        let Some(file) = self.doc_file(kind, i) else {
            return self.messages.push(format!("Delete File: {name} has no file on disk. Remove from Project takes it out"));
        };
        if let Some(other) = &file.shared {
            return self.messages.push(format!("Delete File: {other} has the same file, {}. Remove from Project takes {name} out and keeps it", file.path.display()));
        }
        let trash = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
        let outside = if file.outside { "\n\nThis file is outside the project's folder, so something else may use it." } else { "" };
        self.confirm(Confirm {
            title: "Delete File",
            text: format!("Delete the file {}?{outside}\n\n{name} is taken out of the project now, and the file moves to the {trash} at the next save. Undo brings {name} back.", shown_name(&file)),
            yes: "Delete File",
            run: remove_command(kind, i, Some(&file.path)),
            reload: None,
            other: None,
            then: None,
        });
    }

    pub(super) fn name_of(&self, kind: DocKind, i: usize) -> String {
        let p = &self.session.project;
        match kind {
            DocKind::Schematic => p.sheets.get(i).map(|d| d.name.clone()),
            DocKind::Pcb => p.boards.get(i).map(|d| d.name.clone()),
        }
        .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::popout::fake;
    use super::*;

    /// Delete File names the file, in full when it is outside the folder, and only its button
    /// runs it. The file is there until the save. A sheet that was never saved offers no such thing.
    #[test]
    fn delete_file_names_the_file_and_waits_for_the_button() {
        let dir = std::env::temp_dir().join(format!("coppercraft-delete-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("p")).unwrap();
        let header = dir.join("p/P.ccprj");
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let run = |s: &mut Shell, id: &str, v| s.session.run(id, v).unwrap();
        run(&mut s, "project.new", json!({"name": "P"}));
        for name in ["Main", "Power", "Away"] {
            run(&mut s, "sch.sheet.add", json!({"name": name}));
        }
        run(&mut s, "project.save", json!({"path": header}));
        std::fs::rename(dir.join("p/Away.ccsch"), dir.join("Away.ccsch")).unwrap();
        std::fs::write(&header, std::fs::read_to_string(&header).unwrap().replace("\"Away.ccsch\"", "\"../Away.ccsch\"")).unwrap();
        run(&mut s, "project.open", json!({"path": header}));
        run(&mut s, "sch.sheet.add", json!({"name": "New"}));
        let at = |s: &Shell, name: &str| s.session.project.sheets.iter().position(|x| x.name == name);

        let new = at(&s, "New").unwrap();
        assert!(s.doc_file(DocKind::Schematic, new).is_none());
        s.ask_delete_file(DocKind::Schematic, new);
        assert_eq!(s.asking(), None);

        let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.confirm_window(ui.ctx())).0;
        let away = at(&s, "Away").unwrap();
        s.ask_delete_file(DocKind::Schematic, away);
        let full = dir.canonicalize().unwrap().join("Away.ccsch");
        frame(&mut s, vec![]);
        assert!(frame(&mut s, vec![]).iter().any(|t| t.0.contains(full.to_str().unwrap())));

        let power = at(&s, "Power").unwrap();
        for button in ["Cancel", "Delete File"] {
            s.ask_delete_file(DocKind::Schematic, power);
            frame(&mut s, vec![]);
            let text = frame(&mut s, vec![]);
            assert!(text.iter().any(|t| t.0.contains("Delete the file Power.ccsch?")));
            let on = text.iter().rfind(|t| t.0 == button).expect("the button").1.center();
            for events in fake::click(on) {
                frame(&mut s, events);
            }
            assert_eq!((s.asking(), at(&s, "Power").is_some()), (None, button == "Cancel"));
            assert!(dir.join("p/Power.ccsch").is_file());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
