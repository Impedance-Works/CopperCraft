//! File > Fabrication Outputs, Assembly Outputs and Export: each button writes one output with the
//! Export Set's own generator into the project's output folder, like Altium's.

use super::msgs::{Kind, Sev};
use super::Shell;
use serde_json::{Value, json};

impl Shell {
    pub(super) fn outputs_command(&mut self, command: &str) -> bool {
        let (id, folder_key) = match command {
            "app.fabrication_outputs.nc_drill_files" | "app.export.nc_drill_files" => ("drill", "dir"),
            "app.fabrication_outputs.test_point_report" => ("reports.test_point_report", "dir"),
            "app.fabrication_outputs.ipc_2581_files" | "app.export.ipc_2581_files" => ("ipc2581", "path"),
            "app.export.step_3d" => ("step", "path"),
            "app.assembly_outputs.generate_pick_and_place_files" => ("pnp", "dir"),
            "app.assembly_outputs.assembly_drawings" => ("export.pdf.assembly", "path"),
            "app.export.netlist" => ("netlist", "dir"),
            _ => return false,
        };
        let needs_board = id != "netlist";
        let board = self.board_index().or_else(|| self.docs.iter().find_map(|d| d.board()));
        if needs_board && (board.is_none() || self.session.project.boards.is_empty()) {
            self.messages.push("open a PCB document first (File > New > PCB, or open the project's board)".into());
            return true;
        }
        let board = board.unwrap_or(0);
        if let Some(kind) = super::export_window::kind(id) {
            self.export_open(kind, json!({"board": board}));
            return true;
        }
        let dir = match &self.session.path {
            Some(p) => super::prefs::output_dir(p),
            None => match crate::shell::dialog::FileDialog::new().set_title("Folder for the output (save the project to use Project Outputs)").pick_folder() {
                Some(d) => d,
                None => return true,
            },
        };
        self.engine_job(id, json!({"board": board, folder_key: dir}), |shell, v| {
            if let Some(v) = v {
                shell.report_outputs(&v);
            }
        });
        true
    }

    fn report_outputs(&mut self, v: &Value) {
        let mut files: Vec<String> = v["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
        files.extend(v["path"].as_str().map(String::from));
        for f in files {
            self.messages.note(Sev::Info, Kind::Output, "", format!("Wrote {f}"));
        }
        if let Some(n) = v["test_points"].as_u64() {
            self.messages.note(Sev::Info, Kind::Output, "", format!("{n} test point pads, {} nets probed", v["nets_probed"]));
            let missing: Vec<&str> = v["nets_without_test_point"].as_array().into_iter().flatten().filter_map(|n| n.as_str()).collect();
            if !missing.is_empty() {
                self.messages.note(Sev::Warning, Kind::Output, "", format!("Nets with no test point: {}", missing.join(", ")));
            }
        }
        self.transfer_warnings("Exported", "Export", v);
    }
}
