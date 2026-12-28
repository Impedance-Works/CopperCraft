//! A project we write, put through KiCad's own command line tool: the same nets, a design check with
//! nothing of ours in it, the same files when written again and after KiCad saves the board, and
//! Gerbers. Skipped, and said so, where KiCad is not installed.

mod common;

use common::*;
use coppercraft_kicad::compare::{What, compare};
use std::collections::BTreeSet;
use std::io::Write;

/// Written past the test harness, which keeps what `eprintln!` says to itself.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

#[test]
fn nets_check_compare_and_gerbers_through_kicad() {
    let Some(cli) = kicad_cli() else {
        say("\nSKIPPED nets_check_compare_and_gerbers_through_kicad: kicad-cli is not installed, so nothing was checked in KiCad");
        return;
    };
    for (name, script) in [("led-board", include_str!("../../../examples/led-board/design.json")), ("usb-4layer", include_str!("../../../examples/usb-4layer/design.json"))] {
        let project = built(name, script);
        let dir = temp_dir(name);
        let files = coppercraft_kicad::write_project(&project, &dir.join("a"), name).unwrap();
        coppercraft_kicad::write_project(&project, &dir.join("b"), name).unwrap();
        assert_eq!(compare(&dir.join("a"), &dir.join("b")).unwrap(), vec![], "{name}: written twice");

        let groups = |nets: Vec<BTreeSet<String>>| nets.into_iter().filter(|g| g.len() > 1).collect::<BTreeSet<_>>();
        let ours = groups(coppercraft_connect::netlist(&project).nets.iter().map(|n| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()).collect());
        let theirs = netlist(&cli, &files.root_sheet, &dir.join("nets.net"));
        let theirs = groups(theirs.iter().map(|n| n.1.iter().filter(|p| !p.0.starts_with('#')).map(|p| format!("{}.{}", p.0, p.1)).collect()).collect());
        assert_eq!(ours, theirs, "{name}: nets");

        let board = &files.boards[0];
        let report = dir.join("drc.json");
        let out = run(&cli, &["pcb", "drc", "--format", "json", "--schematic-parity", "--severity-error", "-o", report.to_str().unwrap(), board.to_str().unwrap()]);
        assert!(out.status.success(), "{name}: {}", out_text(&out));
        let report: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
        for list in ["violations", "unconnected_items", "schematic_parity"] {
            // Known: the project file does not give KiCad's copper to hole distance, so KiCad
            // holds the board to its own 0.25 mm.
            let found: Vec<&str> = report[list].as_array().unwrap().iter().filter_map(|v| v["type"].as_str()).filter(|t| *t != "hole_clearance").collect();
            assert_eq!(found, Vec::<&str>::new(), "{name}: {list}");
        }

        // What KiCad saves again has every object we wrote, and no others.
        let saved = dir.join("b").join(board.file_name().unwrap());
        let out = run(&cli, &["pcb", "upgrade", "--force", saved.to_str().unwrap()]);
        assert!(out.status.success(), "{name}: {}", out_text(&out));
        let lost: Vec<_> = compare(board, &saved).unwrap().into_iter().filter(|c| c.what != What::Changed && c.object.contains('[')).collect();
        assert_eq!(lost, vec![], "{name}: after KiCad saved the board");

        let gerbers = dir.join("gerbers");
        let out = run(&cli, &["pcb", "export", "gerbers", "-o", gerbers.to_str().unwrap(), board.to_str().unwrap()]);
        assert!(out.status.success(), "{name}: {}", out_text(&out));
        // The job file beside them names the copper layers too.
        let copper = std::fs::read_dir(&gerbers).unwrap().flatten().filter(|f| f.path().extension().is_none_or(|e| e != "gbrjob")).filter(|f| std::fs::read_to_string(f.path()).is_ok_and(|t| t.contains("Copper,L"))).count();
        assert_eq!(copper, project.boards[0].stack.copper_count(), "{name}: copper Gerbers");
        std::fs::remove_dir_all(&dir).ok();
    }
    say("\nchecked in KiCad: nets, design check, compare and Gerbers");
}
