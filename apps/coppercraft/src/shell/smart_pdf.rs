//! File > Schematic PDF: the schematic, assembly drawing and fabrication drawing as PDFs.

use super::Shell;
use serde_json::{Value, json};

impl Shell {
    /// Writes the PDFs into the output folder (Preferences > Outputs) of the saved project, or a folder you pick
    /// if it is not saved: the schematic when there are sheets, the drawings when there is a board.
    pub(super) fn smart_pdf(&mut self, board: usize) {
        let dir = match &self.session.path {
            Some(p) => super::prefs::output_dir(p),
            None => match crate::shell::dialog::FileDialog::new().set_title("Folder for the PDFs (save the project to use Project Outputs)").pick_folder() {
                Some(d) => d,
                None => return,
            },
        };
        let project = &self.session.project;
        let mut ids = vec![];
        if !project.sheets.is_empty() {
            ids.push("export.pdf.schematic");
        }
        if board < project.boards.len() {
            ids.extend(["export.pdf.assembly", "export.pdf.fab_drawing"]);
        }
        if ids.is_empty() {
            self.messages.push("Schematic PDF: nothing to print yet (add a schematic sheet or a board first)".into());
        }
        self.smart_pdf_next(ids.into_iter(), json!({"board": board, "path": dir}), None);
    }

    /// Write the next PDF of `ids`, and then the rest. One refused PDF keeps its status line
    /// (`failed`), though the others are written after it.
    fn smart_pdf_next(&mut self, mut ids: std::vec::IntoIter<&'static str>, params: Value, failed: Option<String>) {
        let Some(id) = ids.next() else {
            if let Some(line) = failed {
                self.notice_error("Export PDF", line);
            }
            return;
        };
        // The schematic is of every sheet: it takes no `board`.
        let p = if id == "export.pdf.schematic" { self.page_setup_params(json!({"path": params["path"]})) } else { params.clone() };
        self.engine_job(id, p, move |shell, v| {
            let failed = if v.is_none() { Some(shell.notice.clone()) } else { failed };
            for w in v.iter().flat_map(|v| v["warnings"].as_array()).flatten() {
                shell.messages.push(format!("  warning: {}", w.as_str().unwrap_or("")));
            }
            shell.smart_pdf_next(ids, params, failed);
        });
    }

    /// File > Print and Print Preview: the open document as a PDF (every sheet, or the board's
    /// assembly drawing), opened in the system's PDF viewer to look at and print from there.
    pub(super) fn print_pdf(&mut self) {
        let dir = std::env::temp_dir().join("coppercraft-print");
        let (id, params) = match self.board_index() {
            Some(b) => ("export.pdf.assembly", json!({"board": b, "path": dir})),
            None if self.session.project.sheets.is_empty() => {
                self.messages.push("Print: nothing to print yet (add a schematic sheet or a board first)".into());
                return;
            }
            None => ("export.pdf.schematic", self.page_setup_params(json!({"path": dir}))),
        };
        self.engine_job(id, params, |shell, v| {
            if let Some(path) = v.and_then(|v| v["path"].as_str().map(std::path::PathBuf::from)) {
                shell.print_open(&path);
            }
        });
    }

    fn print_open(&mut self, path: &std::path::Path) {
        self.messages.push(format!("Print: {} written; print it from the PDF viewer", path.display()));
        // Automated runs (screenshots, scripts) write the PDF but open nothing.
        if std::env::var_os("COPPERCRAFT_NO_PROMPT").is_some() || std::env::var_os("COPPERCRAFT_SHOT").is_some() {
            return;
        }
        if let Err(e) = super::dialog::launch(path) {
            self.messages.push(format!("Print: could not open the PDF viewer ({e}); open {} yourself", path.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_pdf_writes_the_schematic_and_both_board_drawings() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let dir = std::env::temp_dir().join(format!("cc-smart-pdf-{}", std::process::id()));
        for (id, params) in [
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": "R1"})),
            ("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})),
            ("pcb.update_from_schematic", json!({})),
            ("project.save", json!({"path": dir.join("Smart.ccprj")})),
        ] {
            shell.session.run(id, params).unwrap();
        }
        shell.smart_pdf(0);
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the PDFs never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let out = super::super::prefs::output_dir(shell.session.path.as_deref().unwrap());
        let written = std::fs::read_dir(&out).map_or(0, |files| files.flatten().filter(|f| f.path().extension().is_some_and(|x| x == "pdf")).count());
        let said: Vec<String> = shell.messages.items.iter().map(|m| m.text.clone()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(written, 3, "{said:?}");
    }
}
