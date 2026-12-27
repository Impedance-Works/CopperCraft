//! Every built command must do something when its button is pressed. A command id that falls
//! all the way through `Shell::dispatch` only logs "command: <id>", which is a dead button: it
//! must either be wired up or leave `soon::BUILT` so it shows a Soon badge.

use super::outline::{Node, Ui};
use super::{DocKind, Shell, dialog, soon};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Commands that ask for a file or folder, write files, print, launch another program or quit.
/// In tests `dialog` answers for the user (a temp folder, "cancel" for open dialogs, No to
/// questions) and launches nothing, so these run here too, and each must also leave a trace: a
/// message, a dialog it asked for, a new document or the exit flag.
const OUTWARD: &[&str] = &[
    "app.new.schematic", "app.new.pcb", "app.open", "app.open_project", "app.exit",
    "app.save", "app.save_as", "app.save_all", "app.save_project", "app.save_project_as", "app.save_copy_as",
    "app.import.altium", "app.import.altium_library", "app.import.kicad_library", "app.import.kicad_folders", "app.import.kicad_project",
    "app.export.altium", "app.export.kicad", "app.export.gerber_files", "app.smart_pdf", "app.print", "app.print_preview",
    "app.fabrication_outputs.gerber_files", "app.fabrication_outputs.gerber_x2_files",
    "project.add_existing_to_project", "project.remove_from_project", "project.delete_file", "project.version_control.revert",
    "app.fabrication_outputs.nc_drill_files", "app.fabrication_outputs.test_point_report", "app.fabrication_outputs.ipc_2581_files",
    "app.assembly_outputs.generate_pick_and_place_files", "app.assembly_outputs.assembly_drawings",
    "app.export.nc_drill_files", "app.export.netlist", "app.export.ipc_2581_files", "app.export.step_3d",
];

fn shell(kind: DocKind) -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|d| d.kind == kind).expect("the new project has a sheet and a board");
    s
}

/// Every command in `nodes`.
fn commands(nodes: &[Node]) -> Vec<&str> {
    let mut out = vec![];
    nodes.iter().for_each(|n| n.commands(&mut out));
    out
}

/// The board's Active Bar once had ids of its own for tools the menus had under others, so a
/// built tool showed as Soon there.
#[test]
fn an_active_bar_tool_is_built_or_has_the_id_of_its_menu_item() {
    let ui = Ui::load();
    for (bar, menus) in [(&ui.sch_bar, &ui.sch_menus), (&ui.pcb_bar, &ui.pcb_menus)] {
        let menu = commands(menus);
        let wrong: Vec<&str> = commands(bar).into_iter().filter(|t| !soon::is_built(t) && !menu.contains(t)).collect();
        assert!(wrong.is_empty(), "no menu has these, and nothing handles them: {wrong:?}");
    }
}

/// A board's menu has Smart Paste too, but only a sheet's works so far.
#[test]
fn smart_paste_is_soon_on_a_board_and_works_on_a_sheet() {
    for (kind, soon_here) in [(DocKind::Schematic, false), (DocKind::Pcb, true)] {
        let mut s = shell(kind);
        assert_eq!(soon::is_built_in("edit.smart_paste", s.context()), !soon_here);
        let listed = s.help_topics("smart paste").iter().any(|t| t.command == "edit.smart_paste");
        assert_eq!(listed, !soon_here, "help lists what works here");
        s.dispatch("edit.smart_paste");
        let said: Vec<&str> = s.messages.items.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(said.iter().any(|m| m.starts_with("Smart Paste") && m.ends_with("is coming soon")), soon_here, "{said:?}");
        assert!(!said.contains(&"command: edit.smart_paste"));
    }
}

/// In a process of its own: it presses the snap, view and filter switches too, and those are shared
/// by the whole program, so tests running beside it would find snapping off.
#[test]
fn every_built_command_does_something() {
    const ALONE: &str = "COPPERCRAFT_TEST_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let name = "shell::dead_buttons::every_built_command_does_something";
        let run = std::process::Command::new(std::env::current_exe().unwrap()).args([name, "--exact"]).env(ALONE, "1").output().unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&run.stderr));
        return;
    }
    // A command that never returns names itself rather than hanging the test run.
    static AT: AtomicUsize = AtomicUsize::new(usize::MAX);
    let ids: Vec<&str> = soon::BUILT.to_vec();
    let names = ids.clone();
    std::thread::spawn(move || {
        let mut last = (usize::MAX, 0);
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let at = AT.load(Ordering::Relaxed);
            last = if at == last.0 { (at, last.1 + 1) } else { (at, 0) };
            if last.1 > 30 && at < names.len() {
                eprintln!("dead_buttons: {} has not returned after 30 s", names[at]);
                std::process::exit(101);
            }
        }
    });
    let ui = Ui::load();
    let shown = [(DocKind::Schematic, [&ui.sch_menus, &ui.sch_bar]), (DocKind::Pcb, [&ui.pcb_menus, &ui.pcb_bar])].map(|(kind, nodes)| (kind, nodes.map(|n| commands(n)).concat()));
    let mut dead = Vec::new();
    let mut silent = Vec::new();
    let mut panics = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        AT.store(i, Ordering::Relaxed);
        // Dead when an editor that shows it does nothing with it, or neither editor does anything.
        let (mut live, mut traced) = (false, false);
        for (kind, menu) in &shown {
            let kind = *kind;
            let mut s = shell(kind);
            // Planning and 3D outlast a shell: left on, planning refuses every board command after it.
            s.dispatch("view.2d_layout_mode");
            assert!(!s.plan_on());
            let (before, docs) = (s.messages.len(), s.docs.len());
            dialog::take_log();
            match catch_unwind(AssertUnwindSafe(|| s.dispatch(id))) {
                Err(_) => panics.push(format!("{id} ({})", if kind == DocKind::Pcb { "pcb" } else { "sch" })),
                Ok(()) => {
                    let new: Vec<&str> = s.messages.items.iter().skip(before).map(|m| m.text.as_str()).collect();
                    // Built for the other editor only: here it has to say so.
                    let soon_here = !soon::is_built_in(id, s.context());
                    let fell = new.iter().any(|m| *m == format!("command: {id}")) || soon_here && !new.iter().any(|m| m.ends_with(" is coming soon"));
                    live |= !fell;
                    if fell && menu.contains(id) {
                        dead.push(format!("{id} ({})", if kind == DocKind::Pcb { "pcb" } else { "sch" }));
                    }
                    traced |= !fell && (!new.is_empty() || !dialog::take_log().is_empty() || s.quitting() || s.asking().is_some() || s.docs.len() != docs || s.export.is_some());
                }
            }
        }
        if !live {
            dead.push(id.to_string());
        } else if OUTWARD.contains(id) && !traced {
            silent.push(*id);
        }
    }
    AT.store(usize::MAX, Ordering::Relaxed);
    assert!(
        dead.is_empty() && silent.is_empty() && panics.is_empty(),
        "dead buttons ({}): {dead:?}\nfile, print or launch commands that left no trace ({}): {silent:?}\npanics ({}): {panics:?}",
        dead.len(),
        silent.len(),
        panics.len()
    );
}
