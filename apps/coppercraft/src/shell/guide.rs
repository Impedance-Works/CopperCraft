//! Help > Getting Started: the steps from an empty project to fab files. Each step names a command;
//! its menu path and keys are looked up in the menus and keymap, so the guide cannot drift from them.

use super::dialog::{Part, Popup, Size, button};
use super::{Shell, outline};
use coppercraft_keymap::Context;
use eframe::egui;

/// (title, command, editor, what to do)
const STEPS: [(&str, &str, Context, &str); 11] = [
    ("Start a project", "app.new.project", Context::Schematic, "Give it a name and click Create. You get a folder with a schematic and a board, and History can save revisions."),
    ("Place parts", "sch.place.part", Context::Schematic, "Pick a part in the Components panel, then click on the sheet to drop it. Space rotates it, Esc stops placing."),
    ("Wire them up", "sch.place.wire", Context::Schematic, "Click a pin, click once at each corner, and finish on the other pin. Right-click or Esc ends the wire."),
    ("Send the design to the board", "sch.design.update_pcb", Context::Schematic, "The footprints land beside the board, joined by thin lines (the ratsnest) that show what must connect."),
    ("Draw the board shape", "pcb.design.board_shape.define_from_rectangle", Context::Pcb, "Open the board tab, then click two opposite corners. This outline is the board the fab cuts out."),
    ("Place the parts on the board", "edit.rotate", Context::Pcb, "Drag each part inside the outline. To turn one, select it and use Rotate Selection. Short ratsnest lines make routing easier."),
    ("Route the tracks", "pcb.route.interactive", Context::Pcb, "Click a pad, click at each corner, and finish where the ratsnest line ends. The status bar counts what is still unrouted."),
    ("Pour copper", "pcb.place.polygon_pour", Context::Pcb, "Choose the net (usually GND) in Properties, click the corners around the board, then click the first one again or press Enter to close it and fill. When copper near it changes, the status bar says how many pours are out of date: click that to refill them, or use Tools > Polygon Pours > Repour All (T, G, A)."),
    ("Check the design", "pcb.drc.run", Context::Pcb, "Problems are listed in Messages; double-click one to jump to it. Fix them until it says no violations."),
    ("Add the JLCPCB export set", "template.outjob.jlcpcb", Context::Pcb, "This adds JLCPCB.ccoutjob to the project: Gerbers, drill, BOM and pick and place in the shapes JLCPCB asks for. For another fab choose Custom instead."),
    ("Make the fab files", "project.output_jobs", Context::Pcb, "Open the Export Set file (Project > Export Sets, or Settings > Export Sets in Projects) and click Generate All. By default the files and a zip to upload land in Project Outputs beside the project."),
];

/// "Place > Part" for a command in a menu tree.
pub(super) fn menu_path(nodes: &[outline::Node], command: &str) -> Option<Vec<String>> {
    nodes.iter().find_map(|n| {
        let label = n.label.trim_end_matches("...").to_string();
        if n.command.as_deref() == Some(command) {
            return Some(vec![label]);
        }
        menu_path(&n.children, command).map(|mut p| {
            p.insert(0, label);
            p
        })
    })
}

impl Shell {
    pub(super) fn getting_started(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let undo = self.keys.shortcut_or("edit.undo", self.context(), "Ctrl+Z");
        let save = self.keys.shortcut_or("app.save", self.context(), "Ctrl+S");
        let shown = Popup { id: "getting_started", title: "Getting Started", subtitle: "", size: Size::Medium }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.label("From an empty project to files a board house can make. Keys are pressed one after another, not together.");
                ui.separator();
                egui::ScrollArea::vertical().max_height(ui.available_height()).show(ui, |ui| {
                    for (i, (title, command, editor, what)) in STEPS.iter().enumerate() {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(format!("{}. {title}", i + 1)).strong());
                        let menus = if *editor == Context::Schematic { &self.ui.sch_menus } else { &self.ui.pcb_menus };
                        let path = menu_path(menus, command).unwrap_or_default();
                        let mut chords: Vec<String> = vec![];
                        for b in self.keys.map.bindings.iter().filter(|b| b.command == *command && (b.context == *editor || b.context == Context::Any)) {
                            let k = super::keys::shortcut_text(&b.keys, super::keys::mac());
                            if !chords.contains(&k) {
                                chords.push(k);
                            }
                        }
                        // Short direct keys first, then letter chords, at most two ways.
                        chords.sort_by_key(|k| (k.contains(','), k.len()));
                        ui.horizontal(|ui| {
                            super::home::shortcut_row(ui, &path.iter().map(String::as_str).collect::<Vec<_>>(), "");
                            for k in chords.iter().take(2) {
                                ui.weak("or");
                                super::home::shortcut_row(ui, &k.split(',').collect::<Vec<_>>(), "");
                            }
                        });
                        ui.label(*what);
                    }
                    ui.add_space(6.0);
                    ui.weak(format!("{undo} undoes any step and Edit > Undo History lists them. {save} saves."));
                });
            }
            Part::Buttons => {
                close = button(ui, "Close").clicked();
            }
            Part::Status => {}
        });
        self.fm.guide = !shown.close && !close;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every step's command is in its editor's menus.
    #[test]
    fn every_step_is_on_a_menu() {
        let ui = outline::Ui::load();
        for (title, command, editor, _) in STEPS {
            let menus = if editor == Context::Schematic { &ui.sch_menus } else { &ui.pcb_menus };
            assert!(menu_path(menus, command).is_some(), "{title}: {command} is not on a menu");
        }
    }
}
