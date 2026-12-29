//! A project we write, put through KiCad's own command line tool: the same nets, a design check with
//! nothing of ours in it, the same files when written again and after KiCad saves the board, and
//! Gerbers. Skipped, and said so, where KiCad is not installed.

mod common;
#[path = "common/nets.rs"]
mod nets;
#[path = "common/plot.rs"]
mod plot;
#[path = "common/raster.rs"]
mod raster;

use common::*;
use coppercraft_kicad::compare::{What, compare};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[test]
fn nets_check_compare_and_gerbers_through_kicad() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("nets_check_compare_and_gerbers_through_kicad", "kicad-cli");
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
    eprintln!("\nchecked in KiCad: nets, design check, compare and Gerbers");
}

const AFC_V4_DUNE: &str = "afc-v4-dune/circuit_board/AMC_FMC_Carrier v4.PrjPcb";
const LIMESDR_USB: &str = "limesdr-usb/hardware/plug/1v4/LimeSDR-USB_1v4.PrjPcb";
const EXPORT_FAULT_TYPES: &[&str] = &[
    "shorting_items",
    "lib_footprint_mismatch",
    "lib_footprint_issues",
    "padstack",
    "malformed_courtyard",
    "invalid_outline",
    "footprint_symbol_mismatch",
    "footprint_symbol_field_mismatch",
    "duplicate_footprints",
    "items_not_allowed",
    "text_height",
    "text_thickness",
    "annular_width",
];

fn bench_project(relative: &str) -> Option<PathBuf> {
    let cache = std::env::var_os("COPPERCRAFT_BENCH").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/coppercraft-bench")))?;
    let prj = cache.join(relative);
    prj.is_file().then_some(prj)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_name().to_string_lossy() == ".git" {
            continue;
        }
        let (p, q) = (e.path(), to.join(e.file_name()));
        let kind = std::fs::metadata(&p)?.file_type();
        if kind.is_dir() {
            copy_tree(&p, &q)?;
        } else if kind.is_file() {
            std::fs::copy(&p, &q)?;
        }
    }
    Ok(())
}

fn public_altium_board(test: &str, tag: &str, relative: &str) {
    let Some(prj) = bench_project(relative) else {
        coppercraft_skips::skip(test, "the public Altium project from scripts/bench/fetch.sh");
        return;
    };
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip(test, "kicad-cli");
        return;
    };
    let dir = temp_dir(tag);
    let source = dir.join("source");
    copy_tree(prj.parent().expect("project folder"), &source).unwrap_or_else(|e| panic!("copying the project into scratch failed: {e}"));
    let scratch_prj = source.join(prj.file_name().expect("project file name"));

    let mut s = coppercraft_engine::session();
    let imported = s.run("project.import_altium", json!({"path": &scratch_prj})).unwrap_or_else(|e| panic!("Altium import failed: {e}"));
    let count = |k: &str| imported[k].as_u64().unwrap_or(0);
    let (sheets, boards, parts, tracks, input_nets) = (count("sheets"), count("boards"), count("board_components"), count("tracks"), count("nets"));
    assert!(sheets > 0 && boards > 0 && parts > 0 && tracks > 0 && input_nets > 0, "the import read nothing: sheets {sheets}, boards {boards}, parts {parts}, tracks {tracks}, nets {input_nets}");

    let kicad = dir.join("kicad");
    let exported = s.run("export.kicad", json!({"dir": &kicad, "name": "Board", "export_anyway": true})).unwrap_or_else(|e| panic!("KiCad export failed: {e}"));
    let exported_boards = exported["boards"].as_array().expect("export boards");
    let schematics = exported["schematics"].as_array().expect("export schematics");
    assert_eq!(exported_boards.len(), s.project.boards.len(), "KiCad export wrote {} of {} boards", exported_boards.len(), s.project.boards.len());
    assert!(!exported_boards.is_empty(), "KiCad export wrote no board");
    assert!(schematics.iter().any(|n| n.as_str() == Some("Board.kicad_sch")), "KiCad export wrote no root sheet");
    let board = kicad.join(exported_boards[0].as_str().expect("board file name"));
    let root = kicad.join("Board.kicad_sch");
    assert!(board.is_file() && root.is_file() && kicad.join("Board.kicad_pro").is_file(), "KiCad export did not write the project files");
    let warnings = exported["warnings"].as_array().map_or(0, Vec::len);

    let our = nets::our_nets(&s.project);
    let their = nets::kicad_nets(&cli, &root, &dir.join("board.net"));
    let connected = |map: &BTreeMap<String, nets::Pins>| -> BTreeSet<nets::Pins> {
        map.values().map(|pins| pins.iter().filter(|p| !p.0.starts_with('#')).cloned().collect::<nets::Pins>()).filter(|g| g.len() > 1).collect()
    };
    let (ours, theirs) = (connected(&our), connected(&their));
    let (only_ours, only_kicad) = (ours.difference(&theirs).count(), theirs.difference(&ours).count());
    assert!(!ours.is_empty(), "the project has no connected net groups");
    assert!(!theirs.is_empty(), "KiCad read no connected net groups");
    assert_eq!((only_ours, only_kicad), (0, 0), "net connectivity differs: {only_ours} groups only here, {only_kicad} only in KiCad");

    let drc = dir.join("drc.json");
    let drc_out = run(&cli, &["pcb", "drc", "--format", "json", "--schematic-parity", "--severity-all", "-o", drc.to_str().unwrap(), board.to_str().unwrap()]);
    let drc_text = out_text(&drc_out);
    assert!(drc_out.status.success(), "KiCad DRC failed");
    assert!(!drc_text.contains("Failed to load"), "KiCad could not load the exported board");
    let report: Value = serde_json::from_str(&std::fs::read_to_string(&drc).unwrap_or_else(|_| panic!("KiCad DRC wrote no report"))).expect("KiCad DRC report is JSON");
    let violations = report.get("violations").and_then(Value::as_array).expect("KiCad DRC violations list");
    let unconnected_items = report.get("unconnected_items").and_then(Value::as_array).expect("KiCad DRC unconnected_items list");
    let parity = report.get("schematic_parity").and_then(Value::as_array).expect("KiCad DRC schematic_parity list");
    let mut violations_by_type: BTreeMap<&str, usize> = BTreeMap::new();
    for v in violations {
        if let Some(kind) = v["type"].as_str().filter(|k| EXPORT_FAULT_TYPES.contains(k)) {
            *violations_by_type.entry(kind).or_default() += 1;
        }
    }
    let unconnected = unconnected_items.len();
    let mut parity_by_type: BTreeMap<&str, usize> = BTreeMap::new();
    for v in parity {
        if let Some(kind) = v["type"].as_str().filter(|k| matches!(*k, "net_conflict" | "missing_footprint" | "extra_footprint" | "duplicate_footprints")) {
            *parity_by_type.entry(kind).or_default() += 1;
        }
    }
    let drc_faults: usize = violations_by_type.values().copied().sum();
    let parity_faults: usize = parity_by_type.values().copied().sum();
    assert!(drc_faults == 0 && unconnected == 0 && parity_faults == 0, "KiCad DRC export faults: violations {violations_by_type:?}, unconnected {unconnected}, parity {parity_by_type:?}");

    let plots = dir.join("plots");
    let apart = plot::plotted_apart(&cli, &board, Some(&s.project.boards[0]), &plots);
    let copper_apart: Vec<_> = apart.iter().filter(|a| a.what.starts_with("Copper")).collect();
    let missing = copper_apart.iter().filter(|a| a.n == usize::MAX).count();
    let different = copper_apart.iter().filter(|a| a.n > 0 && a.n != usize::MAX).count();
    let pixels: usize = copper_apart.iter().filter(|a| a.n != usize::MAX).map(|a| a.n).sum();
    let copper_layers = |dir: &Path| raster::layers(dir).into_iter().filter(|(_, l)| l.kind == coppercraft_gerber::read::Kind::Copper).collect::<Vec<_>>();
    let kicad_copper = copper_layers(&plots.join("kicad"));
    let our_copper = copper_layers(&plots.join("ours"));
    let want_layers = s.project.boards[0].stack.copper_count();
    assert!(!copper_apart.is_empty(), "no copper Gerbers were compared");
    assert_eq!(kicad_copper.len(), want_layers, "KiCad wrote {} copper Gerbers for a {want_layers}-layer board", kicad_copper.len());
    assert_eq!(our_copper.len(), want_layers, "our Gerbers have {} copper layers for a {want_layers}-layer board", our_copper.len());
    assert!(our_copper.iter().any(|(_, l)| !l.objs.is_empty()), "our Gerbers have no copper at all");
    assert_eq!(missing, 0, "copper layers only KiCad plotted: {missing}");
    assert_eq!(different, 0, "copper Gerber geometry differs on {different} layers in {pixels} pixels");
    std::fs::remove_dir_all(&dir).ok();

    let groups = ours.len();
    eprintln!("public Altium to KiCad: sheets {sheets}, boards {boards}, tracks {tracks}, nets {input_nets}, connected groups {groups}, warnings {warnings}; DRC export faults {drc_faults}, unconnected {unconnected}, parity {parity_faults}; copper layers {want_layers} compared, {pixels} pixels differ: PASS");
}

#[test]
fn public_altium_afc_v4_dune_exports_to_kicad() {
    public_altium_board("public_altium_afc_v4_dune_exports_to_kicad", "afc-v4-dune", AFC_V4_DUNE);
}

#[test]
fn public_altium_limesdr_usb_exports_to_kicad() {
    public_altium_board("public_altium_limesdr_usb_exports_to_kicad", "limesdr-usb", LIMESDR_USB);
}
