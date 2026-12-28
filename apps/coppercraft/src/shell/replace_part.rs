//! Replace Component on screen: Properties and the right-click menu ask for it, then the next part
//! picked in the Components panel replaces the selected ones. The work is `sch.component.replace`.

use super::Shell;
use super::msgs::{Kind, Sev};
use coppercraft_engine::Sel;
use coppercraft_model::sch;
use serde_json::json;

#[derive(Clone)]
struct Pending {
    /// The project it was asked in: sheet and ids mean nothing in another.
    project: u64,
    sheet: usize,
    ids: Vec<u64>,
    names: String,
}

#[derive(Default)]
pub(super) struct State {
    pending: Option<Pending>,
    /// A part was dragged out of the panel to replace with: its drop must not place one too.
    drop_drag: bool,
}

impl Shell {
    /// Start replacing the selected components: the Components panel is where the part is picked.
    pub(super) fn replace_ask(&mut self) {
        let mut found: Vec<(usize, u64, String)> = vec![];
        for s in &self.session.selection {
            let Sel::Sheet { sheet, id } = s else { continue };
            let item = self.session.project.sheets.get(*sheet).and_then(|sh| sh.items.iter().find(|i| i.id.0 == *id));
            if let Some(sch::Kind::Component(c)) = item.map(|i| &i.kind) {
                found.push((*sheet, *id, sch::part_designator(c)));
            }
        }
        let Some(sheet) = found.first().map(|f| f.0) else {
            self.messages.note(Sev::Warning, Kind::Transfer, "", "Replace Component: click the part to replace on the schematic first, then choose it again".into()).source = "Replace Component".into();
            self.show_panel("view.panel.messages");
            return;
        };
        found.retain(|f| f.0 == sheet);
        let names = found.iter().map(|f| f.2.as_str()).collect::<Vec<_>>().join(", ");
        self.rp.pending = Some(Pending { project: self.session.project_replacement(), sheet, ids: found.iter().map(|f| f.1).collect(), names });
        self.tool = super::tools::Tool::Select;
        self.opts.search_focus = true;
        self.show_panel("view.panel.components");
    }

    /// Drop a pending replace: another project is opening.
    pub(super) fn replace_forget(&mut self) {
        self.rp.pending = None;
    }

    fn replace_pending(&mut self) -> Option<Pending> {
        if self.rp.pending.as_ref().is_some_and(|p| p.project != self.session.project_replacement()) {
            self.replace_forget();
        }
        self.rp.pending.clone()
    }

    /// Library part `part` was picked: true when that was the answer to Replace Component.
    pub(super) fn replace_take(&mut self, part: &str) -> bool {
        let Some(p) = self.replace_pending() else { return false };
        let Some(out) = self.engine("sch.component.replace", json!({"sheet": p.sheet, "ids": p.ids, "part": part})) else {
            return true; // Refused, with the reason in Messages: another part may still fit.
        };
        self.rp.pending = None;
        self.rp.drop_drag = true;
        let warnings: Vec<String> = out["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)).collect();
        let summary = format!("{} is now {part}, {} thing(s) to check", p.names, warnings.len());
        self.messages.note(Sev::Info, Kind::Transfer, "", summary).source = "Replace Component".into();
        for w in &warnings {
            self.messages.note(Sev::Warning, Kind::Transfer, "", w.clone()).source = "Replace Component".into();
        }
        if !warnings.is_empty() {
            self.show_panel("view.panel.messages");
        }
        true
    }

    /// The reminder of what the next pick does, with a way out.
    pub(super) fn replace_window(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.rp.drop_drag) {
            egui::DragAndDrop::clear_payload(ctx);
        }
        let Some(p) = self.replace_pending() else { return };
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        // A banner, not a dialog: the Components panel has to stay usable beside it.
        egui::Area::new(egui::Id::new("replace_component")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_TOP, [0.0, 130.0]).show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.set_width(330.0);
                ui.strong("Replace Component");
                ui.label(format!("Replacing {}: double-click the new part in the Components panel.", p.names));
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.rp.pending = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_replace_does_not_outlive_its_project() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        let ask = |shell: &mut Shell| shell.rp.pending = Some(Pending { project: 0, sheet: 0, ids: vec![1], names: "R1".into() });
        ask(&mut shell);
        shell.replace_project_session(coppercraft_engine::session_with(coppercraft_model::Project::new("Other")));
        assert!(shell.rp.pending.is_none(), "a new session");
        ask(&mut shell);
        shell.session.replace(coppercraft_model::Project::new("Third"), None);
        assert!(!shell.replace_take("RES-0805"), "the same session with another project");
        assert!(shell.rp.pending.is_none());
    }
}
