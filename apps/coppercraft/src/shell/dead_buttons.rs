//! Every built command must do something when its button is pressed. A command id that falls
//! all the way through `Shell::dispatch` only logs "command: <id>", which is a dead button: it
//! must either be wired up or leave `soon::BUILT` so it shows a Soon badge.

use super::outline::{Node, Ui};
use super::{DocKind, Shell, dialog, soon};
use coppercraft_engine::{Sel, Session};
use coppercraft_keymap::{Context, Keymap};
use serde_json::{Value, json};
use std::collections::BTreeSet;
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

fn kind_name(kind: DocKind) -> &'static str {
    if kind == DocKind::Pcb { "pcb" } else { "sch" }
}

/// Run `test` in a process of its own: these tests press the snap, view and filter switches too,
/// and those are shared by the whole program, so tests running beside them would find snapping off.
/// Returns false in the parent, which has run the test alone.
fn in_process(test: &str) -> bool {
    const ALONE: &str = "COPPERCRAFT_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let name = format!("shell::dead_buttons::{test}");
    let run = std::process::Command::new(std::env::current_exe().unwrap()).args([name.as_str(), "--exact"]).env(ALONE, "1").output().unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&run.stderr));
    false
}

static AT: AtomicUsize = AtomicUsize::new(usize::MAX);

/// A command that never returns names itself rather than hanging the test run.
fn watch_timeout(names: Vec<String>) {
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
}

fn run(s: &mut Shell, id: &str, params: Value) -> Value {
    s.session.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

struct Sample {
    session: Session,
    sch: Vec<Sel>,
    pcb: Vec<Sel>,
}

/// Two resistors wired on a sheet, updated to an outlined board with a route, a via, a pour and
/// text on both: a design with a part, a wire, a track and text to select.
fn sample() -> Sample {
    let mut s = shell(DocKind::Schematic);
    let r1 = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"}))["id"].as_u64().unwrap();
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"}));
    let wire = run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [["1200mil", "1000mil"], ["1800mil", "1000mil"]]}))["id"].as_u64().unwrap();
    run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", "1000mil"], "text": "SIG"}));
    let sch_text = run(&mut s, "sch.place.text", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "text": "Note"}))["id"].as_u64().unwrap();
    run(&mut s, "pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["60mm", "40mm"]}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10mm", "20mm"]}));
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["30mm", "20mm"]}));
    let route = run(&mut s, "pcb.route", json!({"board": 0, "from": "R1.2", "to": "R2.1", "width": "0.25mm"}));
    let track = route["ids"][0].as_u64().unwrap();
    run(&mut s, "pcb.place.via", json!({"board": 0, "at": ["20mm", "30mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"}));
    run(&mut s, "pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "bottom", "points": [["5mm", "5mm"], ["55mm", "5mm"], ["55mm", "35mm"], ["5mm", "35mm"]], "settings": {"remove_islands": false}}));
    let board_text = run(&mut s, "pcb.place.text", json!({"board": 0, "at": ["5mm", "36mm"], "text": "Note", "layer": "top_silk", "height": "1mm"}))["id"].as_u64().unwrap();
    let part = s.session.project.boards[0].components.iter().find(|c| c.designator == "R1").expect("R1 on the board").id.0;
    Sample {
        session: s.session,
        sch: vec![Sel::Sheet { sheet: 0, id: r1 }, Sel::Sheet { sheet: 0, id: wire }, Sel::Sheet { sheet: 0, id: sch_text }],
        pcb: vec![Sel::Board { board: 0, id: part }, Sel::Board { board: 0, id: track }, Sel::Board { board: 0, id: board_text }],
    }
}

/// The built commands of `kind` in its menus, tool bar and keymap.
fn kind_commands(ui: &Ui, keys: &Keymap, kind: DocKind) -> Vec<String> {
    let (menus, bar) = match kind {
        DocKind::Schematic => (&ui.sch_menus, &ui.sch_bar),
        DocKind::Pcb => (&ui.pcb_menus, &ui.pcb_bar),
    };
    let ctx = match kind {
        DocKind::Schematic => Context::Schematic,
        DocKind::Pcb => Context::Pcb,
    };
    let mut ids: BTreeSet<String> = commands(menus).into_iter().chain(commands(bar)).map(str::to_string).collect();
    ids.extend(keys.bindings.iter().filter(|b| b.context == ctx || b.context == Context::Any).map(|b| b.command.clone()));
    ids.retain(|id| soon::is_built_in(id, ctx));
    ids.into_iter().collect()
}

/// The board's Tool Bar once had ids of its own for tools the menus had under others, so a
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

/// Smart Paste is a sheet tool: a board's menus, help and keys leave it out.
#[test]
fn smart_paste_is_offered_on_a_sheet_and_not_on_a_board() {
    let ui = Ui::load();
    assert!(commands(&ui.sch_menus).contains(&"edit.smart_paste"));
    assert!(!commands(&ui.pcb_menus).contains(&"edit.smart_paste"));
    for kind in [DocKind::Schematic, DocKind::Pcb] {
        let sheet = kind == DocKind::Schematic;
        let mut s = shell(kind);
        let listed = s.help_topics("smart paste").iter().any(|t| t.command == "edit.smart_paste");
        assert_eq!(listed, sheet, "help lists what the menus offer on {kind:?}");
        assert_eq!(s.keys.shortcut("edit.smart_paste", s.context()).is_some(), sheet, "a shortcut on {kind:?}");
        if sheet {
            s.dispatch("edit.smart_paste");
            let said: Vec<&str> = s.messages.items.iter().map(|m| m.text.as_str()).collect();
            assert!(!said.iter().any(|m| m.ends_with("is coming soon")) && !said.contains(&"command: edit.smart_paste"), "{said:?}");
        }
    }
}

/// In a process of its own: it presses the snap, view and filter switches too, and those are shared
/// by the whole program, so tests running beside it would find snapping off.
#[test]
fn every_built_command_does_something() {
    if !in_process("every_built_command_does_something") {
        return;
    }
    let ids: Vec<&str> = soon::BUILT.to_vec();
    watch_timeout(ids.iter().map(|id| id.to_string()).collect());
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
                Err(_) => panics.push(format!("{id} ({})", kind_name(kind))),
                Ok(()) => {
                    let new: Vec<&str> = s.messages.items.iter().skip(before).map(|m| m.text.as_str()).collect();
                    // Built for the other editor only: here it has to say so.
                    let soon_here = !soon::is_built_in(id, s.context());
                    let fell = new.iter().any(|m| *m == format!("command: {id}")) || soon_here && !new.iter().any(|m| m.ends_with(" is coming soon"));
                    live |= !fell;
                    if fell && menu.contains(id) {
                        dead.push(format!("{id} ({})", kind_name(kind)));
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

/// In a process of its own, as `every_built_command_does_something` is.
#[test]
fn every_command_runs_with_a_selection() {
    if !in_process("every_command_runs_with_a_selection") {
        return;
    }
    let ui = Ui::load();
    let design = sample();
    let probe = shell(DocKind::Schematic);
    let jobs: Vec<(DocKind, String)> = [DocKind::Schematic, DocKind::Pcb]
        .into_iter()
        .flat_map(|kind| kind_commands(&ui, &probe.keys.map, kind).into_iter().map(move |id| (kind, id)))
        .collect();
    watch_timeout(jobs.iter().map(|(kind, id)| format!("{id} ({})", kind_name(*kind))).collect());
    let mut wrong = Vec::new();
    let mut panics = Vec::new();
    for (i, (kind, id)) in jobs.iter().enumerate() {
        AT.store(i, Ordering::Relaxed);
        let mut s = shell(*kind);
        s.session = design.session.clone();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == *kind).expect("the design has a sheet and a board");
        s.dispatch("view.2d_layout_mode");
        assert!(!s.plan_on());
        let items = match *kind {
            DocKind::Schematic => &design.sch,
            DocKind::Pcb => &design.pcb,
        };
        if let Err(e) = s.session.run("edit.select", json!({"items": items})) {
            panic!("edit.select: {e}");
        }
        let before = s.messages.len();
        dialog::take_log();
        match catch_unwind(AssertUnwindSafe(|| {
            s.dispatch(id);
            let new: Vec<String> = s.messages.items.iter().skip(before).map(|m| m.text.clone()).collect();
            s.dispatch("app.cancel");
            new
        })) {
            Err(_) => panics.push(format!("{id} ({})", kind_name(*kind))),
            Ok(new) => {
                for m in new {
                    if m.contains("no option \"") || m.contains("unknown command") || m.contains("bad params:") {
                        wrong.push(format!("{id} ({}): {m}", kind_name(*kind)));
                    }
                }
            }
        }
    }
    AT.store(usize::MAX, Ordering::Relaxed);
    assert!(
        wrong.is_empty() && panics.is_empty(),
        "bad messages with a selection ({}): {wrong:?}\npanics ({}): {panics:?}",
        wrong.len(),
        panics.len()
    );
}
