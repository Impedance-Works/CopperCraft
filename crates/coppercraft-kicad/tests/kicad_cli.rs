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
use std::path::{Component, Path, PathBuf};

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

fn refused(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, message.into())
}

fn bench_root() -> Option<PathBuf> {
    std::env::var_os("COPPERCRAFT_BENCH").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/coppercraft-bench")))
}

fn public_project(root: &Path, relative: &str) -> std::io::Result<Option<PathBuf>> {
    let names: Vec<_> = Path::new(relative)
        .components()
        .map(|c| match c {
            Component::Normal(name) => Ok(name),
            _ => Err(refused(format!("{relative:?} is not a plain relative path"))),
        })
        .collect::<std::io::Result<_>>()?;
    if names.is_empty() {
        return Err(refused(format!("{relative:?} is not a plain relative path")));
    }
    let root_meta = match std::fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if root_meta.file_type().is_symlink() {
        return Err(refused(format!("{} is a symbolic link", root.display())));
    }
    if !root_meta.is_dir() {
        return Ok(None);
    }
    let mut at = root.to_path_buf();
    for (i, name) in names.iter().enumerate() {
        at.push(Path::new(*name));
        let meta = match std::fs::symlink_metadata(&at) {
            Ok(meta) => meta,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(None),
            Err(e) => return Err(e),
        };
        if meta.file_type().is_symlink() {
            return Err(refused(format!("{} is a symbolic link", at.display())));
        }
        if i + 1 == names.len() {
            return Ok(meta.is_file().then_some(at));
        }
        if !meta.is_dir() {
            return Ok(None);
        }
    }
    Ok(None)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let root = std::fs::symlink_metadata(from)?;
    if root.file_type().is_symlink() {
        return Err(refused(format!("{} is a symbolic link", from.display())));
    }
    if !root.is_dir() {
        return Err(refused(format!("{} is not a folder", from.display())));
    }
    copy_folder(from, to)
}

fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_name().to_string_lossy() == ".git" {
            continue;
        }
        let (p, q) = (e.path(), to.join(e.file_name()));
        let kind = std::fs::symlink_metadata(&p)?.file_type();
        if kind.is_symlink() {
            return Err(refused(format!("{} is a symbolic link", p.display())));
        } else if kind.is_dir() {
            copy_folder(&p, &q)?;
        } else if kind.is_file() {
            std::fs::copy(&p, &q)?;
        } else {
            return Err(refused(format!("{} is not a regular file or folder", p.display())));
        }
    }
    Ok(())
}

fn source_drc_kind(kicad: &str) -> Option<&'static str> {
    match kicad {
        "shorting_items" => Some("short"),
        "unconnected_items" => Some("unrouted"),
        "annular_width" => Some("annular_ring"),
        "items_not_allowed" => Some("keep_out"),
        "clearance" => Some("clearance"),
        "track_width" => Some("width"),
        "hole_clearance" => Some("hole"),
        "copper_edge_clearance" => Some("edge_clearance"),
        "courtyards_overlap" => Some("component_clearance"),
        "silk_overlap" => Some("silk_to_silk"),
        "silk_over_copper" => Some("silk_to_solder_mask"),
        "hole_to_hole" => Some("hole_to_hole"),
        _ => None,
    }
}

#[cfg(unix)]
#[test]
fn fixture_copy_refuses_links_and_stays_in_its_folder() {
    use std::os::unix::fs::symlink;
    let dir = temp_dir("fixture-copy-links");
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("sub/.git")).unwrap();
    std::fs::write(src.join("a.txt"), "a").unwrap();
    std::fs::write(src.join("sub/b.txt"), "b").unwrap();
    std::fs::write(src.join("sub/.git/HEAD"), "ref").unwrap();
    let dst = dir.join("copy");
    copy_tree(&src, &dst).unwrap();
    assert_eq!(std::fs::read_to_string(dst.join("a.txt")).unwrap(), "a");
    assert_eq!(std::fs::read_to_string(dst.join("sub/b.txt")).unwrap(), "b");
    assert!(!dst.join("sub/.git").exists());

    let outside = dir.join("outside.txt");
    std::fs::write(&outside, "outside").unwrap();
    symlink(&outside, src.join("sub/outside")).unwrap();
    let err = copy_tree(&src, &dir.join("copy-outside")).unwrap_err();
    assert!(err.to_string().contains("symbolic link") && !dir.join("copy-outside/sub/outside").exists(), "{err}");

    let cyclic = dir.join("cyclic");
    std::fs::create_dir_all(cyclic.join("sub")).unwrap();
    symlink("..", cyclic.join("sub/up")).unwrap();
    let err = copy_tree(&cyclic, &dir.join("copy-cyclic")).unwrap_err();
    assert!(err.to_string().contains("symbolic link"), "{err}");

    symlink(&src, dir.join("root-link")).unwrap();
    let err = copy_tree(&dir.join("root-link"), &dir.join("copy-root")).unwrap_err();
    assert!(err.to_string().contains("symbolic link"), "{err}");

    let fixture = dir.join("fixture");
    std::fs::create_dir_all(fixture.join("real")).unwrap();
    std::fs::write(fixture.join("real/Board.PrjPcb"), "board").unwrap();
    symlink("real", fixture.join("linked")).unwrap();
    let err = public_project(&fixture, "linked/Board.PrjPcb").unwrap_err();
    assert!(err.to_string().contains("symbolic link"), "{err}");
    let link_root = dir.join("fixture-link");
    symlink(&fixture, &link_root).unwrap();
    let err = public_project(&link_root, "real/Board.PrjPcb").unwrap_err();
    assert!(err.to_string().contains("symbolic link"), "{err}");
    assert_eq!(public_project(&fixture, "real/Board.PrjPcb").unwrap(), Some(fixture.join("real/Board.PrjPcb")));
    std::fs::remove_dir_all(&dir).ok();
}

struct PublicAltium {
    dir: PathBuf,
    cli: PathBuf,
    session: coppercraft_engine::Session,
    imported: Value,
}

fn open_public_altium(test: &str, tag: &str, relative: &str) -> Option<PublicAltium> {
    let Some(root) = bench_root() else {
        coppercraft_skips::skip(test, "the public Altium project from scripts/bench/fetch.sh");
        return None;
    };
    let prj = match public_project(&root, relative) {
        Ok(Some(prj)) => prj,
        Ok(None) => {
            coppercraft_skips::skip(test, "the public Altium project from scripts/bench/fetch.sh");
            return None;
        }
        Err(_) => panic!("the public Altium project path was refused"),
    };
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip(test, "kicad-cli");
        return None;
    };
    let dir = temp_dir(tag);
    let source = dir.join("source");
    copy_tree(prj.parent().expect("project folder"), &source).unwrap_or_else(|_| panic!("copying the project into scratch failed"));
    let scratch_prj = source.join(prj.file_name().expect("project file name"));

    let mut session = coppercraft_engine::session();
    let imported = session.run("project.import_altium", json!({"path": &scratch_prj})).unwrap_or_else(|_| panic!("Altium import failed"));
    Some(PublicAltium { dir, cli, session, imported })
}

struct ExportedKicad {
    board: PathBuf,
    root: PathBuf,
    warnings: usize,
}

fn export_public_altium_kicad(session: &mut coppercraft_engine::Session, dir: &Path) -> ExportedKicad {
    let kicad = dir.join("kicad");
    let exported = session.run("export.kicad", json!({"dir": &kicad, "name": "Board", "export_anyway": true})).unwrap_or_else(|_| panic!("KiCad export failed"));
    let exported_boards = exported["boards"].as_array().expect("export boards");
    let schematics = exported["schematics"].as_array().expect("export schematics");
    assert_eq!(exported_boards.len(), session.project.boards.len(), "KiCad export wrote {} of {} boards", exported_boards.len(), session.project.boards.len());
    assert!(!exported_boards.is_empty(), "KiCad export wrote no board");
    assert!(schematics.iter().any(|n| n.as_str() == Some("Board.kicad_sch")), "KiCad export wrote no root sheet");
    let board = kicad.join(exported_boards[0].as_str().expect("board file name"));
    let root = kicad.join("Board.kicad_sch");
    assert!(board.is_file() && root.is_file() && kicad.join("Board.kicad_pro").is_file(), "KiCad export did not write the project files");
    let warnings = exported["warnings"].as_array().map_or(0, Vec::len);
    ExportedKicad { board, root, warnings }
}

struct NetDiff {
    groups: usize,
    kicad_groups: usize,
    only_ours: usize,
    only_kicad: usize,
    gap_summary: nets::GapSummary,
    split_causes: nets::SplitCauses,
    split_labels: nets::SplitLabels,
    design_signals: nets::DesignSignals,
}

impl NetDiff {
    fn failed(&self) -> bool {
        self.groups == 0 || self.kicad_groups == 0 || self.only_ours != 0 || self.only_kicad != 0
    }

    fn detail(&self) -> String {
        format!(
            "connected groups {} (KiCad {}), only ours {}, only KiCad {}; {}; {}; {}; {}",
            self.groups, self.kicad_groups, self.only_ours, self.only_kicad, self.gap_summary, self.split_causes, self.split_labels, self.design_signals
        )
    }
}

fn compare_netlists(project: &coppercraft_model::Project, cli: &Path, root: &Path, out: &Path) -> NetDiff {
    let our = nets::our_nets(project);
    let their = nets::kicad_nets(cli, root, out);
    let (ours, theirs) = (nets::connected(&our), nets::connected(&their));
    let repeated = nets::repeated_designators(project);
    NetDiff {
        groups: ours.len(),
        kicad_groups: theirs.len(),
        only_ours: ours.difference(&theirs).count(),
        only_kicad: theirs.difference(&ours).count(),
        gap_summary: nets::gaps_with_repeated(&our, &their, &repeated),
        split_causes: nets::split_causes(project, &our, &their),
        split_labels: nets::split_labels(project, &our, &their),
        design_signals: nets::signals(project),
    }
}

#[derive(Debug, Default)]
struct PourRefresh {
    pours: usize,
    stale: usize,
    changed: usize,
    warnings: usize,
    shrunk: usize,
}

fn repour_public_altium(s: &mut coppercraft_engine::Session) -> PourRefresh {
    let list_pours = |s: &mut coppercraft_engine::Session| -> Vec<Value> {
        s.run("pcb.pour.list", json!({"board": 0})).unwrap_or_else(|_| panic!("listing pours failed"))["pours"].as_array().cloned().unwrap_or_default()
    };
    let before = list_pours(s);
    let stale = before.iter().filter(|p| p["state"] == "out of date").count();
    let repoured = s.run("pcb.pour.repour", json!({"board": 0})).unwrap_or_else(|_| panic!("repouring the scratch copy failed"));
    let after = list_pours(s);
    let changed = before.iter().filter(|p| !after.iter().any(|q| q["id"] == p["id"] && q["state"] == p["state"] && q["area_mm2"] == p["area_mm2"] && q["islands"] == p["islands"])).count();
    PourRefresh {
        pours: before.len(),
        stale,
        changed,
        warnings: repoured["warnings"].as_array().map_or(0, Vec::len),
        shrunk: repoured["shrunk"].as_array().map_or(0, Vec::len),
    }
}

fn kicad_drc_report(cli: &Path, board: &Path, report: &Path) -> Value {
    let out = run(cli, &["pcb", "drc", "--format", "json", "--schematic-parity", "--severity-all", "-o", report.to_str().unwrap(), board.to_str().unwrap()]);
    assert!(out.status.success(), "KiCad DRC failed");
    assert!(!out_text(&out).contains("Failed to load"), "KiCad could not load the exported board");
    serde_json::from_str(&std::fs::read_to_string(report).unwrap_or_else(|_| panic!("KiCad DRC wrote no report"))).expect("KiCad DRC report is JSON")
}

fn drc_violation_counts<'a>(report: &Value, types: &[&'a str]) -> BTreeMap<&'a str, usize> {
    let violations = report.get("violations").and_then(Value::as_array).expect("KiCad DRC violations list");
    let mut counts = BTreeMap::new();
    for v in violations {
        if let Some(kind) = v["type"].as_str().and_then(|k| types.iter().copied().find(|t| *t == k)) {
            *counts.entry(kind).or_default() += 1;
        }
    }
    counts
}

fn public_altium_board(test: &str, tag: &str, relative: &str) {
    let Some(PublicAltium { dir, cli, session: mut s, imported }) = open_public_altium(test, tag, relative) else { return };
    let count = |k: &str| imported[k].as_u64().unwrap_or(0);
    let (sheets, boards, parts, tracks, input_nets) = (count("sheets"), count("boards"), count("board_components"), count("tracks"), count("nets"));
    assert!(sheets > 0 && boards > 0 && parts > 0 && tracks > 0 && input_nets > 0, "the import read nothing: sheets {sheets}, boards {boards}, parts {parts}, tracks {tracks}, nets {input_nets}");

    let pours = repour_public_altium(&mut s);
    let source_drc = s.run("pcb.drc", json!({"board": 0, "limit": 1})).unwrap_or_else(|_| panic!("Design check of the imported board failed"));

    let ExportedKicad { board, root, warnings } = export_public_altium_kicad(&mut s, &dir);

    let net = compare_netlists(&s.project, &cli, &root, &dir.join("board.net"));

    let report = kicad_drc_report(&cli, &board, &dir.join("drc.json"));
    let unconnected_items = report.get("unconnected_items").and_then(Value::as_array).expect("KiCad DRC unconnected_items list");
    let parity = report.get("schematic_parity").and_then(Value::as_array).expect("KiCad DRC schematic_parity list");
    let violations_by_type = drc_violation_counts(&report, EXPORT_FAULT_TYPES);
    let unconnected = unconnected_items.len();
    let mut parity_by_type: BTreeMap<&str, usize> = BTreeMap::new();
    for v in parity {
        if let Some(kind) = v["type"].as_str().filter(|k| matches!(*k, "net_conflict" | "missing_footprint" | "extra_footprint" | "duplicate_footprints")) {
            *parity_by_type.entry(kind).or_default() += 1;
        }
    }
    let drc_faults: usize = violations_by_type.values().copied().sum();
    let parity_faults: usize = parity_by_type.values().copied().sum();
    let mut fault_counts = violations_by_type.clone();
    for (kind, &n) in &parity_by_type {
        *fault_counts.entry(*kind).or_default() += n;
    }
    if unconnected > 0 {
        *fault_counts.entry("unconnected_items").or_default() += unconnected;
    }
    let (mut source_linked, mut export_only, mut unclassified) = (0, 0, 0);
    let mut classified_by_type: BTreeMap<&str, (usize, Option<usize>)> = BTreeMap::new();
    for (kind, &n) in &fault_counts {
        let source = source_drc_kind(*kind).and_then(|k| source_drc["kinds"].get(k)).and_then(Value::as_u64).map(|s| s as usize);
        match source {
            Some(s) => {
                let same = n.min(s);
                source_linked += same;
                export_only += n - same;
            }
            None => unclassified += n,
        }
        classified_by_type.insert(*kind, (n, source));
    }
    let drc_failed = drc_faults != 0 || unconnected != 0 || parity_faults != 0;

    let plots = dir.join("plots");
    let copper = compare_copper_plots(&cli, &board, &s.project.boards[0], &plots);
    std::fs::remove_dir_all(&dir).ok();

    let mut failed = Vec::new();
    if net.failed() {
        failed.push(format!(
            "nets: ours {} groups, KiCad {} groups, only ours {}, only KiCad {}; {}; {}; {}; {}",
            net.groups, net.kicad_groups, net.only_ours, net.only_kicad, net.gap_summary, net.split_causes, net.split_labels, net.design_signals
        ));
    }
    if drc_failed {
        failed.push(format!("DRC: violations {violations_by_type:?}, unconnected {unconnected}, parity {parity_by_type:?}; source-linked {source_linked}, export-only {export_only}, unclassified {unclassified}, by type {classified_by_type:?}"));
    }
    if !copper.wrong.is_empty() {
        let mut why = copper.wrong.clone();
        why.push(copper.summary.to_string());
        failed.push(format!("copper: layers {}, compared {}, KiCad {}, ours {}: {}", copper.want_layers, copper.compared, copper.kicad_copper, copper.our_copper, why.join("; ")));
    }
    let status = if failed.is_empty() { "PASS" } else { "FAIL" };
    eprintln!(
        "public Altium to KiCad: sheets {sheets}, boards {boards}, tracks {tracks}, nets {input_nets}; pours {}, stale {}, changed {}, warnings {}, shrunk {}; {}; DRC export faults {drc_faults}, unconnected {unconnected}, parity {parity_faults}, source-linked {source_linked}, export-only {export_only}, unclassified {unclassified}; copper layers {} of {} compared, {} pixels differ, warnings {warnings}: {status}",
        pours.pours,
        pours.stale,
        pours.changed,
        pours.warnings,
        pours.shrunk,
        net.detail(),
        copper.compared,
        copper.want_layers,
        copper.pixels
    );
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn public_altium_afc_v4_dune_exports_to_kicad() {
    public_altium_board("public_altium_afc_v4_dune_exports_to_kicad", "afc-v4-dune", AFC_V4_DUNE);
}

const AFC_NETLIST_TEST: &str = "public_altium_afc_netlist_v4_dune_matches_kicad";

#[test]
fn public_altium_afc_netlist_v4_dune_matches_kicad() {
    let Some(PublicAltium { dir, cli, session: mut s, imported }) = open_public_altium(AFC_NETLIST_TEST, "afc-netlist", AFC_V4_DUNE) else { return };
    let count = |k: &str| imported[k].as_u64().unwrap_or(0);
    let (sheets, parts, input_nets) = (count("sheets"), count("board_components"), count("nets"));
    assert!(sheets > 0 && parts > 0 && input_nets > 0, "the import read nothing: sheets {sheets}, parts {parts}, nets {input_nets}");

    let pours = repour_public_altium(&mut s);
    let ExportedKicad { root, warnings, .. } = export_public_altium_kicad(&mut s, &dir);
    let net = compare_netlists(&s.project, &cli, &root, &dir.join("board.net"));
    std::fs::remove_dir_all(&dir).ok();

    let summary = format!(
        "public AFC netlist: sheets {sheets}, parts {parts}, nets {input_nets}; pours {}, stale {}, changed {}, repour warnings {}, shrunk {}; {}; warnings {warnings}",
        pours.pours, pours.stale, pours.changed, pours.warnings, pours.shrunk, net.detail()
    );
    eprintln!("{summary}");
    assert!(!net.failed(), "{summary}");
}

const AFC_COPPER_TEST: &str = "public_altium_afc_copper_v4_dune_by_layer";

#[test]
fn public_altium_afc_copper_v4_dune_by_layer() {
    let Some(PublicAltium { dir, cli, session: mut s, .. }) = open_public_altium(AFC_COPPER_TEST, "afc-copper", AFC_V4_DUNE) else { return };
    let pours = repour_public_altium(&mut s);
    let ExportedKicad { board, .. } = export_public_altium_kicad(&mut s, &dir);
    let plots = dir.join("plots");
    let copper = compare_copper_plots(&cli, &board, &s.project.boards[0], &plots);
    std::fs::remove_dir_all(&dir).ok();

    let state = if copper.wrong.is_empty() { "PASS".to_string() } else { copper.wrong.join("; ") };
    let summary = format!(
        "public AFC copper: layers {}, compared {}, KiCad {}, ours {}; pours {}, stale {}, changed {}, repour warnings {}, shrunk {}; {}; {state}",
        copper.want_layers,
        copper.compared,
        copper.kicad_copper,
        copper.our_copper,
        pours.pours,
        pours.stale,
        pours.changed,
        pours.warnings,
        pours.shrunk,
        copper.summary
    );
    eprintln!("{summary}");
    assert!(copper.wrong.is_empty(), "{summary}");
}

#[test]
fn public_altium_limesdr_usb_exports_to_kicad() {
    public_altium_board("public_altium_limesdr_usb_exports_to_kicad", "limesdr-usb", LIMESDR_USB);
}

/// The copper layers in `dir`, and why they are not exactly the `want` distinct layers expected.
fn copper_plots(dir: &Path, want: usize) -> (Vec<((String, String), coppercraft_gerber::read::Layer)>, Option<String>) {
    let found: Vec<_> = raster::layers(dir).into_iter().filter(|(_, l)| l.kind == coppercraft_gerber::read::Kind::Copper).collect();
    let keys: BTreeSet<&str> = found.iter().map(|((what, _), _)| what.as_str()).collect();
    let expected: BTreeSet<String> = raster::copper_keys(want).into_iter().collect();
    let missing: Vec<&str> = expected.iter().filter(|k| !found.iter().any(|((what, _), _)| what == *k)).map(String::as_str).collect();
    let extra: Vec<&str> = keys.iter().copied().filter(|k| !expected.contains(*k)).collect();
    let problem = (found.len() != want || keys.len() != found.len() || !missing.is_empty() || !extra.is_empty())
        .then(|| format!("{} copper files, {} unique keys, wanted {want}; missing {missing:?}, extra {extra:?}", found.len(), keys.len()));
    (found, problem)
}

struct CopperCheck {
    want_layers: usize,
    compared: usize,
    kicad_copper: usize,
    our_copper: usize,
    pixels: usize,
    summary: plot::CopperSummary,
    wrong: Vec<String>,
}

/// Compare the copper layers KiCad plots from `board` with ours of `design`, strictly, with counts
/// only by layer and by plane or signal kind.
fn compare_copper_plots(cli: &Path, board: &Path, design: &coppercraft_model::pcb::Board, plots: &Path) -> CopperCheck {
    let apart = plot::plotted_apart(cli, board, Some(design), plots);
    let copper_apart: Vec<_> = apart.iter().filter(|a| a.what.starts_with("Copper")).collect();
    let missing = copper_apart.iter().filter(|a| a.n == usize::MAX).count();
    let different = copper_apart.iter().filter(|a| a.n > 0 && a.n != usize::MAX).count();
    let pixels: usize = copper_apart.iter().filter(|a| a.n != usize::MAX).map(|a| a.n).sum();
    let want_layers = design.stack.copper_count();
    let (kicad_copper, kicad_problem) = copper_plots(&plots.join("kicad"), want_layers);
    let (our_copper, our_problem) = copper_plots(&plots.join("ours"), want_layers);
    let expected_keys = raster::copper_keys(want_layers);
    let expected_set: BTreeSet<&str> = expected_keys.iter().map(String::as_str).collect();
    let compared_set: BTreeSet<&str> = copper_apart.iter().map(|a| a.what.as_str()).collect();
    let keys_match = copper_apart.len() == want_layers && compared_set.len() == want_layers && compared_set == expected_set;
    let mut wrong: Vec<String> = Vec::new();
    if copper_apart.is_empty() {
        wrong.push("no copper layers compared".into());
    }
    if let Some(p) = kicad_problem {
        wrong.push(format!("KiCad {p}"));
    }
    if let Some(p) = our_problem {
        wrong.push(format!("ours {p}"));
    }
    if !keys_match {
        wrong.push(format!("compared keys {compared_set:?}, wanted {expected_set:?}"));
    }
    if !our_copper.iter().any(|(_, l)| !l.objs.is_empty()) {
        wrong.push("ours has no copper".into());
    }
    if missing != 0 {
        wrong.push(format!("{missing} missing"));
    }
    if different != 0 {
        wrong.push(format!("{different} different layers in {pixels} pixels"));
    }
    CopperCheck {
        want_layers,
        compared: copper_apart.len(),
        kicad_copper: kicad_copper.len(),
        our_copper: our_copper.len(),
        pixels,
        summary: plot::CopperSummary::of(&apart),
        wrong,
    }
}

/// A made-up 14-layer board beyond nine inner layers: every copper layer is requested and compared,
/// including In10.Cu, In11.Cu and an empty layer, with no two layers sharing a key.
#[test]
fn fourteen_copper_layers_are_plotted_and_compared() {
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{self, Board, Edge, Layer, LayerStack, Net, NetId, StackKind, StackLayer};
    use coppercraft_model::{Id, Project};
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("fourteen_copper_layers_are_plotted_and_compared", "kicad-cli");
        return;
    };
    let layer = |i: u8| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: StackKind::Signal, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let edge = |a: (f64, f64), b: (f64, f64)| Edge::Line { a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)) };
    let mut board = Board { id: Id(1), name: "fourteen".into(), stack: LayerStack { layers: (0..14).map(layer).collect() }, ..Default::default() };
    board.outline = vec![edge((0.0, 0.0), (40.0, 0.0)), edge((40.0, 0.0), (40.0, 40.0)), edge((40.0, 40.0), (0.0, 40.0)), edge((0.0, 40.0), (0.0, 0.0))];
    board.nets = vec![Net { name: "A".into() }];
    board.items = (0..14)
        .filter(|i| *i != 5)
        .map(|i| {
            let y = mm(2.0 + 2.5 * i as f64);
            pcb::Item {
                id: Id(100 + i as u64),
                origin: None,
                net: Some(NetId(0)),
                kind: pcb::Kind::Track { layer: Layer::Copper(i as u8), a: pt(mm(4.0), y), b: pt(mm(30.0), y), width: mm(0.3) },
            }
        })
        .map(Into::into)
        .collect();
    let mut project = Project::new("fourteen");
    project.boards = vec![board.into()];
    let dir = temp_dir("fourteen-layers");
    let files = coppercraft_kicad::write_project(&project, &dir.join("proj"), "fourteen").unwrap();
    let plots = dir.join("plots");
    let apart = plot::plotted_apart(&cli, &files.boards[0], Some(&project.boards[0]), &plots);
    let want = 14;
    let copper_apart: Vec<_> = apart.iter().filter(|a| a.what.starts_with("Copper")).collect();
    let expected = raster::copper_keys(want);
    let expected_set: BTreeSet<&str> = expected.iter().map(String::as_str).collect();
    let keys: BTreeSet<&str> = copper_apart.iter().map(|a| a.what.as_str()).collect();
    let (_, kicad_problem) = copper_plots(&plots.join("kicad"), want);
    let (_, our_problem) = copper_plots(&plots.join("ours"), want);
    let mut wrong: Vec<String> = Vec::new();
    if copper_apart.len() != want {
        wrong.push(format!("compared {} copper layers, wanted {want}", copper_apart.len()));
    }
    if keys.len() != want || keys != expected_set {
        wrong.push(format!("compared keys {keys:?}, wanted {expected_set:?}"));
    }
    if let Some(p) = kicad_problem {
        wrong.push(format!("KiCad: {p}"));
    }
    if let Some(p) = our_problem {
        wrong.push(format!("ours: {p}"));
    }
    let empty_ok = copper_apart.iter().any(|a| a.what == "Copper Inner 6" && a.n == 0);
    if !empty_ok {
        wrong.push("the empty In5.Cu layer was not compared as matching".into());
    }
    let differing: Vec<String> = copper_apart.iter().filter(|a| a.n != 0).map(|a| format!("{}: {} {}", a.what, a.n, a.some)).collect();
    if !differing.is_empty() {
        wrong.push(format!("differing layers: {}", differing.join("; ")));
    }
    std::fs::remove_dir_all(&dir).ok();
    assert!(wrong.is_empty(), "fourteen copper layers: {wrong:?}");
}

/// Synthetic pictures: missing and extra pixels are counted apart, with the edge rounding ignored,
/// and a picture matches itself.
#[test]
fn synthetic_copper_differences_split_missing_and_extra() {
    use raster::{DifferenceCounts, Raster, difference_counts, differences};
    let picture = |on: &[(usize, usize)]| {
        let mut bits = vec![false; 100];
        for &(x, y) in on {
            bits[y * 10 + x] = true;
        }
        Raster { width: 10, bits }
    };
    let block = |x: usize, y: usize| -> Vec<(usize, usize)> {
        let mut v = vec![];
        for yy in y..y + 4 {
            for xx in x..x + 4 {
                v.push((xx, yy));
            }
        }
        v
    };
    let empty = picture(&[]);
    let square = picture(&block(3, 3));
    assert_eq!(difference_counts(&square, &square), DifferenceCounts::default());
    assert_eq!(differences(&square, &square), Vec::new());
    // The edge pixels of the blocks are rounding, so only the 2 by 2 inside them counts.
    let missing = difference_counts(&square, &empty);
    assert_eq!((missing.missing, missing.extra), (4, 0));
    let extra = difference_counts(&empty, &square);
    assert_eq!((extra.missing, extra.extra), (0, 4));
    let other = picture(&block(0, 0));
    let both = difference_counts(&square, &other);
    // The blocks overlap at (3, 3), so the 3 by 3 centre beside that corner no longer differs.
    assert_eq!((both.missing, both.extra), (3, 3));
    assert_eq!(differences(&square, &other).len(), 6);
    // Fully separated 4 by 4 blocks still count all four centre pixels on each side.
    let apart = picture(&block(5, 0));
    let separated = difference_counts(&other, &apart);
    assert_eq!((separated.missing, separated.extra), (4, 4));
    assert_eq!(differences(&other, &apart).len(), 8);
    // A one-pixel pinhole has no 3 by 3 square of differences, so it is ignored.
    let pinhole = picture(&block(3, 3).into_iter().filter(|&p| p != (4, 4)).collect::<Vec<_>>());
    let holed = difference_counts(&square, &pinhole);
    assert_eq!((holed.missing, holed.extra), (0, 0));
    assert_eq!(differences(&square, &pinhole).len(), 0);
}

/// Copper layers are marked as plane or signal from the board's stack, with counts only.
#[test]
fn synthetic_copper_layers_carry_plane_and_signal_masks() {
    use coppercraft_model::Id;
    use coppercraft_model::geom::mm;
    use coppercraft_model::pcb::{Board, Layer, LayerStack, StackKind, StackLayer};
    let layer = |i: u8, kind: StackKind| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let board = Board { id: Id(1), name: "synthetic".into(), stack: LayerStack { layers: vec![layer(0, StackKind::Signal), layer(1, StackKind::Plane), layer(2, StackKind::Signal)] }, ..Default::default() };
    assert_eq!(plot::copper_kinds(&board), vec![plot::CopperKind::Signal, plot::CopperKind::Plane, plot::CopperKind::Signal]);
    assert_eq!(plot::copper_kinds(&Board::default()), vec![plot::CopperKind::Signal, plot::CopperKind::Signal]);
    let apart = vec![
        plot::Apart { what: "Copper Top".into(), n: 1, missing: 1, extra: 0, missing_drill: 0, missing_edge: 0, missing_interior: 0, kind: Some(plot::CopperKind::Signal), some: String::new(), at: vec![] },
        plot::Apart { what: "Copper Inner 2".into(), n: 4, missing: 3, extra: 1, missing_drill: 1, missing_edge: 1, missing_interior: 1, kind: Some(plot::CopperKind::Plane), some: String::new(), at: vec![] },
        plot::Apart { what: "Copper Bottom".into(), n: 0, missing: 0, extra: 0, missing_drill: 0, missing_edge: 0, missing_interior: 0, kind: Some(plot::CopperKind::Signal), some: String::new(), at: vec![] },
    ];
    let summary = plot::CopperSummary::of(&apart);
    assert_eq!((summary.plane_missing, summary.plane_extra), (3, 1));
    assert_eq!((summary.plane_missing_drill, summary.plane_missing_edge, summary.plane_missing_interior), (1, 1, 1));
    assert_eq!(summary.plane_missing_drill + summary.plane_missing_edge + summary.plane_missing_interior, summary.plane_missing);
    assert_eq!((summary.signal_missing, summary.signal_extra), (1, 0));
    assert_eq!((summary.unknown_missing, summary.unknown_extra), (0, 0));
    assert_eq!(summary.layers.len(), 3);
    let text = summary.to_string();
    assert!(
        text.contains("Copper Inner 2 plane missing 3 extra 1 drill missing 1 edge missing 1 interior missing 1")
            && text.contains("Copper Top signal missing 1 extra 0")
            && text.contains("plane drill missing 1 edge missing 1 interior missing 1"),
        "{text}"
    );
}

fn synthetic_edge(a: (f64, f64), b: (f64, f64)) -> coppercraft_model::pcb::Edge {
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::Edge;
    Edge::Line { a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)) }
}

fn synthetic_square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<coppercraft_model::pcb::Edge> {
    vec![synthetic_edge((x0, y0), (x1, y0)), synthetic_edge((x1, y0), (x1, y1)), synthetic_edge((x1, y1), (x0, y1)), synthetic_edge((x0, y1), (x0, y0))]
}

fn synthetic_via(id: u64, x: f64, y: f64) -> coppercraft_model::Shared<coppercraft_model::pcb::Item> {
    use coppercraft_model::Id;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{Item, Kind, Layer, Via};
    Item {
        id: Id(id),
        origin: None,
        net: None,
        kind: Kind::Via(Via { at: pt(mm(x), mm(y)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }),
    }
    .into()
}

fn synthetic_pad(id: u64, x: f64, y: f64, hole: coppercraft_model::pcb::Hole) -> coppercraft_model::Shared<coppercraft_model::pcb::Item> {
    use coppercraft_model::Id;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{Item, Kind, Layer, Pad, PadShape};
    Item {
        id: Id(id),
        origin: None,
        net: None,
        kind: Kind::Pad(Pad {
            name: "1".into(),
            at: pt(mm(x), mm(y)),
            angle: 0.0,
            layer: Layer::MultiLayer,
            shape: PadShape::Round,
            size: pt(mm(1.2), mm(1.2)),
            bottom: None,
            mid: None,
            expansion: Default::default(),
            hole: Some(hole),
            net: None,
        }),
    }
    .into()
}

fn synthetic_plane_board() -> coppercraft_model::pcb::Board {
    use coppercraft_model::Id;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{Board, Hole, Layer, LayerStack, StackKind, StackLayer};
    Board {
        id: Id(1),
        name: "synthetic".into(),
        outline: synthetic_square(0.0, 0.0, 40.0, 40.0),
        cutouts: vec![synthetic_square(10.0, 10.0, 20.0, 20.0)],
        stack: LayerStack {
            layers: (0..9)
                .map(|i| StackLayer {
                    layer: Some(Layer::Copper(i)),
                    name: format!("L{i}"),
                    kind: if (1..=7).contains(&i) { StackKind::Plane } else { StackKind::Signal },
                    thickness: mm(0.035),
                    material: String::new(),
                    dielectric_constant: None,
                    ply: None,
                    altium: None,
                })
                .collect(),
        },
        items: vec![
            synthetic_via(1, 30.0, 10.0),
            synthetic_via(2, 0.5, 30.0),
            synthetic_pad(3, 30.0, 15.0, Hole { diameter: mm(0.6), slot: None, plated: true }),
            synthetic_pad(4, 30.0, 25.0, Hole { diameter: mm(0.4), slot: Some(mm(1.6)), plated: true }),
        ],
        ..Default::default()
    }
}

/// Synthetic missing plane pixels: near via and pad drill holes, on the outer perimeter or a
/// cutout, and in the interior are exclusive and sum to all missing pixels; all seven plane
/// layers of a synthetic stack are totalled.
#[test]
fn synthetic_plane_missing_pixels_split_drill_edge_and_interior() {
    use coppercraft_model::geom::{mm, pt};
    let board = synthetic_plane_board();
    let kinds = plot::copper_kinds(&board);
    assert_eq!(kinds.iter().filter(|k| **k == plot::CopperKind::Plane).count(), 7);
    let at = vec![
        (pt(mm(30.5), mm(10.0)), true),
        (pt(mm(30.5), mm(15.0)), true),
        (pt(mm(31.0), mm(25.0)), true),
        (pt(mm(0.05), mm(30.0)), true),
        (pt(mm(0.05), mm(20.0)), true),
        (pt(mm(19.95), mm(15.0)), true),
        (pt(mm(30.0), mm(30.0)), true),
        (pt(mm(30.1), mm(10.0)), false),
    ];
    let missing = plot::missing_plane_by_cause(&board, &at);
    assert_eq!(missing, plot::MissingPlane { drill: 4, edge: 2, interior: 1 });
    assert_eq!(missing.total(), 7);
    assert_eq!(missing.total(), at.iter().filter(|(_, kicad)| *kicad).count());
    let keys = raster::copper_keys(kinds.len());
    let apart: Vec<_> = kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| {
            let plane = *kind == plot::CopperKind::Plane;
            plot::Apart {
                what: keys[i].clone(),
                n: if plane { 4 } else { 0 },
                missing: if plane { 4 } else { 0 },
                extra: 0,
                missing_drill: if plane { 1 } else { 0 },
                missing_edge: if plane { 2 } else { 0 },
                missing_interior: if plane { 1 } else { 0 },
                kind: Some(*kind),
                some: String::new(),
                at: vec![],
            }
        })
        .collect();
    let summary = plot::CopperSummary::of(&apart);
    assert_eq!(
        (summary.plane_missing, summary.plane_missing_drill, summary.plane_missing_edge, summary.plane_missing_interior),
        (28, 7, 14, 7)
    );
    assert_eq!(summary.plane_missing_drill + summary.plane_missing_edge + summary.plane_missing_interior, summary.plane_missing);
    assert_eq!(summary.layers.iter().filter(|l| l.kind == Some(plot::CopperKind::Plane)).count(), 7);
    let text = summary.to_string();
    assert!(
        text.contains("plane missing 28 extra 0") && text.contains("plane drill missing 7 edge missing 14 interior missing 7"),
        "{text}"
    );
}

/// The indexed missing plane classifier agrees with a full scan on a dense synthetic board,
/// including exact strip boundaries, slots, arc edges and cutouts.
#[test]
fn indexed_plane_missing_categories_match_full_scan() {
    use coppercraft_model::Id;
    use coppercraft_model::geom::{Arc, Point, mm, pt};
    use coppercraft_model::pcb::{Board, Edge, Hole};
    let mut items = vec![];
    let mut id = 1;
    for ix in 0..18 {
        for iy in 0..12 {
            items.push(synthetic_via(id, 3.0 + ix as f64 * 4.0, 3.0 + iy as f64 * 3.0));
            id += 1;
        }
    }
    for (i, (x, y)) in [(50.0, 8.0), (58.0, 20.0), (66.0, 32.0), (22.0, 39.0)].into_iter().enumerate() {
        items.push(synthetic_pad(id + i as u64, x, y, Hole { diameter: mm(0.4), slot: Some(mm(1.6)), plated: true }));
    }
    let board = Board {
        id: Id(1),
        name: "synthetic".into(),
        outline: synthetic_square(0.0, 0.0, 80.0, 45.0),
        cutouts: vec![
            synthetic_square(70.0, 36.0, 76.0, 42.0),
            vec![Edge::Arc { arc: Arc { centre: pt(mm(40.0), mm(40.0)), radius: mm(3.0), start: 15.0, sweep: 270.0 } }],
        ],
        items,
        ..Default::default()
    };
    let mut at = vec![];
    for dx in [-950_001, -950_000, 950_000, 950_001] {
        at.push((pt(mm(3.0) + dx, mm(3.0)), true));
    }
    for dx in [-1_600_001, -1_600_000, 1_600_000, 1_600_001] {
        at.push((pt(mm(50.0) + dx, mm(8.0)), true));
    }
    for dy in [-1_000_001, -1_000_000, 1_000_000, 1_000_001] {
        at.push((pt(mm(50.0), mm(8.0) + dy), true));
    }
    for dx in [-150_001, -150_000, 150_000, 150_001] {
        at.push((pt(dx, mm(22.5)), true));
        at.push((pt(mm(70.0) + dx, mm(39.0)), true));
    }
    for deg in [15.0, 75.0, 150.0, 240.0] {
        for dr in [150_000, 150_001] {
            at.push((Point::polar(pt(mm(40.0), mm(40.0)), mm(3.0) + dr, deg), true));
        }
    }
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        state
    };
    for _ in 0..6000 {
        let x = -5_000_000 + (next() % 90_000_000) as i64;
        let y = -5_000_000 + (next() % 55_000_000) as i64;
        at.push((pt(x, y), next() & 1 == 0));
    }
    let indexed = plot::missing_plane_by_cause(&board, &at);
    let scanning = plot::missing_plane_by_cause_full_scan(&board, &at);
    assert_eq!(indexed, scanning);
    assert_eq!(indexed.total(), at.iter().filter(|(_, kicad)| *kicad).count());
    assert!(indexed.drill > 0 && indexed.edge > 0 && indexed.interior > 0, "{indexed:?}");
}

/// Synthetic differences on non-plane layers keep their full missing and extra counts without
/// plane causes, while plane layers still use the indexed classified causes and total every
/// missing pixel.
#[test]
fn synthetic_non_plane_differences_keep_full_layer_counts() {
    use coppercraft_model::geom::{mm, pt};
    use raster::DifferenceCounts;
    let board = synthetic_plane_board();
    let kinds = plot::copper_kinds(&board);
    let at = vec![
        (pt(mm(30.5), mm(10.0)), true),
        (pt(mm(30.5), mm(15.0)), true),
        (pt(mm(31.0), mm(25.0)), true),
        (pt(mm(0.05), mm(30.0)), true),
        (pt(mm(0.05), mm(20.0)), true),
        (pt(mm(19.95), mm(15.0)), true),
        (pt(mm(30.0), mm(30.0)), true),
        (pt(mm(30.1), mm(10.0)), false),
    ];
    let mut counts = DifferenceCounts::default();
    for (_, kicad) in &at {
        counts.add(*kicad);
    }
    assert_eq!((counts.missing, counts.extra), (7, 1));
    for kind in [Some(plot::CopperKind::Signal), None] {
        let missing = plot::missing_plane_by_kind(&board, kind, &at, counts);
        assert_eq!(missing, plot::MissingPlane::default());
    }
    let indexed = plot::missing_plane_by_kind(&board, Some(plot::CopperKind::Plane), &at, counts);
    let scanning = plot::missing_plane_by_cause_full_scan(&board, &at);
    assert_eq!(indexed, plot::MissingPlane { drill: 4, edge: 2, interior: 1 });
    assert_eq!(indexed, scanning);
    assert_eq!(indexed.total(), counts.missing);

    let keys = raster::copper_keys(kinds.len());
    let apart: Vec<_> = kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| {
            let plane = *kind == plot::CopperKind::Plane;
            let missing = if plane { indexed } else { plot::MissingPlane::default() };
            plot::Apart {
                what: keys[i].clone(),
                n: at.len(),
                missing: counts.missing,
                extra: counts.extra,
                missing_drill: missing.drill,
                missing_edge: missing.edge,
                missing_interior: missing.interior,
                kind: Some(*kind),
                some: String::new(),
                at: vec![],
            }
        })
        .collect();
    let summary = plot::CopperSummary::of(&apart);
    assert_eq!((summary.plane_missing, summary.plane_extra), (49, 7));
    assert_eq!((summary.plane_missing_drill, summary.plane_missing_edge, summary.plane_missing_interior), (28, 14, 7));
    assert_eq!(summary.plane_missing_drill + summary.plane_missing_edge + summary.plane_missing_interior, summary.plane_missing);
    assert_eq!((summary.signal_missing, summary.signal_extra), (14, 2));
    let signals: Vec<_> = summary.layers.iter().filter(|l| l.kind == Some(plot::CopperKind::Signal)).map(|l| (l.missing, l.extra)).collect();
    assert_eq!(signals, vec![(7, 1), (7, 1)]);
    let text = summary.to_string();
    assert!(
        text.contains("Copper Top signal missing 7 extra 1")
            && text.contains("Copper Inner 2 plane missing 7 extra 1 drill missing 4 edge missing 2 interior missing 1")
            && text.contains("plane missing 49 extra 7; signal missing 14 extra 2"),
        "{text}"
    );
const RASTER_PIXEL: i64 = 40_000;

/// The same two examples, with every comparison quantity printed on a deterministic stdout line.
#[test]
fn compare_fabrication_outputs_through_kicad() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("compare_fabrication_outputs_through_kicad", "kicad-cli");
        return;
    };
    for (name, script) in [("led-board", include_str!("../../../examples/led-board/design.json")), ("usb-4layer", include_str!("../../../examples/usb-4layer/design.json"))] {
        let project = built(name, script);
        let dir = temp_dir(name);
        let files = coppercraft_kicad::write_project(&project, &dir.join("a"), name).unwrap();
        for p in files.all() {
            assert!(std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0), "{name}: written file missing or empty: {}", p.display());
        }
        println!("FABDIFF {name} written_files n={} schematics={} boards={} footprints={}", files.all().len(), files.schematics.len(), files.boards.len(), files.footprints.len());

        let ours = connectivity(coppercraft_connect::netlist(&project).nets.iter().map(|n| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()));
        let nets_path = dir.join("nets.net");
        let _ = std::fs::remove_file(&nets_path);
        let theirs = netlist(&cli, &files.root_sheet, &nets_path);
        assert!(std::fs::metadata(&nets_path).is_ok_and(|m| m.len() > 0), "{name}: netlist file missing or empty");
        let theirs = connectivity(theirs.iter().map(|n| n.1.iter().filter(|p| !p.0.starts_with('#')).map(|p| format!("{}.{}", p.0, p.1)).collect()));
        println!("FABDIFF {name} nets ours n={} {}", ours.len(), compact_groups(&ours));
        println!("FABDIFF {name} nets kicad n={} {}", theirs.len(), compact_groups(&theirs));

        let board = &files.boards[0];
        let report = dir.join("drc.json");
        let _ = std::fs::remove_file(&report);
        let out = run(&cli, &["pcb", "drc", "--format", "json", "--schematic-parity", "--severity-all", "-o", report.to_str().unwrap(), board.to_str().unwrap()]);
        assert!(out.status.success(), "{name}: {}", out_text(&out));
        let said = out_text(&out);
        assert!(!said.contains("Failed to load"), "{name}: DRC could not load the board: {said}");
        let text = std::fs::read_to_string(&report).unwrap_or_else(|e| panic!("{name}: DRC report {} missing: {e}; {said}", report.display()));
        assert!(!text.trim().is_empty(), "{name}: DRC report is empty");
        let drc: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: DRC report is not JSON: {e}"));
        assert!(drc.is_object(), "{name}: DRC report is not an object");
        for list in ["violations", "unconnected_items", "schematic_parity"] {
            let found = drc_findings(&drc, list, name);
            println!("FABDIFF {name} drc {list} n={} {}", found.len(), compact_list(&found));
        }

        let erc_path = dir.join("erc.json");
        let erc = erc_report(&cli, &files.root_sheet, &erc_path);
        assert!(std::fs::metadata(&erc_path).is_ok_and(|m| m.len() > 0), "{name}: ERC report file missing or empty");
        assert!(erc.is_object(), "{name}: ERC report is not an object");
        let (sheets, found) = erc_findings(&erc, name);
        println!("FABDIFF {name} erc sheets={} n={} {}", sheets, found.len(), compact_list(&found));

        let gerbers = dir.join("gerbers");
        let out = run(&cli, &["pcb", "export", "gerbers", "-o", gerbers.to_str().unwrap(), board.to_str().unwrap()]);
        assert!(out.status.success(), "{name}: {}", out_text(&out));
        let said = out_text(&out);
        assert!(!said.contains("Failed to load"), "{name}: Gerber export could not load the board: {said}");
        assert!(gerbers.is_dir(), "{name}: Gerber output directory is missing");
        let mut gerber_files: Vec<_> = std::fs::read_dir(&gerbers).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        gerber_files.sort();
        assert!(!gerber_files.is_empty(), "{name}: no Gerber files exported");
        for p in &gerber_files {
            assert!(std::fs::metadata(p).is_ok_and(|m| m.len() > 0), "{name}: Gerber file missing or empty: {}", p.display());
        }
        let copper = gerber_files.iter().filter(|f| f.extension().is_none_or(|e| e != "gbrjob")).filter(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains("Copper,L"))).count();
        assert_eq!(copper, project.boards[0].stack.copper_count(), "{name}: copper Gerbers");
        let named = raster::layers(&gerbers);
        let all = coppercraft_gerber::read::read_path(&gerbers).unwrap();
        let mut layers: Vec<_> = all
            .into_iter()
            .filter(|l| l.kind != coppercraft_gerber::read::Kind::Drill)
            .map(|l| {
                let what = named.iter().find(|(_, k)| k.name == l.name).map(|((what, _), _)| what.clone()).unwrap_or_else(|| format!("{:?} {:?} {}", l.kind, l.side, l.name));
                (what, l)
            })
            .collect();
        layers.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
        assert!(!layers.is_empty(), "{name}: no Gerber layers parsed");
        assert!(layers.iter().any(|(_, l)| !l.objs.is_empty()), "{name}: every Gerber layer is empty");
        println!("FABDIFF {name} gerbers layers={} files={} copper={}", layers.len(), gerber_files.len(), copper);
        for (what, layer) in &layers {
            let (objs, ink, pixels, digest) = layer_stats(layer);
            println!("FABDIFF {name} gerber layer={what:?} objs={objs} pixels={pixels} ink={ink} digest={digest}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}

fn connectivity(nets: impl IntoIterator<Item = BTreeSet<String>>) -> BTreeSet<BTreeSet<String>> {
    nets.into_iter().filter(|g| g.len() > 1).collect()
}

fn compact_groups(groups: &BTreeSet<BTreeSet<String>>) -> String {
    if groups.is_empty() {
        return "-".into();
    }
    groups.iter().map(|g| g.iter().cloned().collect::<Vec<_>>().join(",")).collect::<Vec<_>>().join(";")
}

fn compact_list(items: &[String]) -> String {
    if items.is_empty() { "-".into() } else { items.join(" | ") }
}

fn volatile_key(key: &str) -> bool {
    matches!(key.to_ascii_lowercase().as_str(), "source" | "date" | "kicad_version" | "generator" | "generator_version" | "uuid" | "id" | "tstamp" | "timestamp")
}

fn clean_path(path: &str) -> String {
    path.split('/')
        .map(|part| {
            let uuid = part.len() == 36 && part.bytes().enumerate().all(|(i, b)| match i { 8 | 13 | 18 | 23 => b == b'-', _ => b.is_ascii_hexdigit() });
            if uuid { "<id>".into() } else { part.to_string() }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn clean_json(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                if volatile_key(key) {
                    continue;
                }
                let mut value = clean_json(value);
                if key.eq_ignore_ascii_case("path") {
                    if let Value::String(s) = &value {
                        value = Value::String(clean_path(s));
                    }
                }
                out.insert(key.clone(), value);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(clean_json).collect()),
        _ => v.clone(),
    }
}

fn canonical_json(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| format!("{s:?}")),
        Value::Array(items) => format!("[{}]", items.iter().map(canonical_json).collect::<Vec<_>>().join(",")),
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let body = entries.iter().map(|(k, v)| format!("{}:{}", serde_json::to_string(k).unwrap_or_else(|_| format!("{k:?}")), canonical_json(v))).collect::<Vec<_>>().join(",");
            format!("{{{body}}}")
        }
    }
}

fn drc_findings(report: &Value, list: &str, name: &str) -> Vec<String> {
    let found = report.get(list).and_then(Value::as_array).unwrap_or_else(|| panic!("{name}: DRC report has no {list} array: {}", canonical_json(report)));
    let mut out: Vec<String> = found.iter().map(|v| canonical_json(&clean_json(v))).collect();
    out.sort();
    out
}

fn erc_findings(report: &Value, name: &str) -> (usize, Vec<String>) {
    let sheets = report.get("sheets").and_then(Value::as_array).unwrap_or_else(|| panic!("{name}: ERC report has no sheets array: {}", canonical_json(report)));
    let mut out = vec![];
    for sheet in sheets {
        let path = sheet.get("path").and_then(Value::as_str).map(clean_path).unwrap_or_default();
        let violations = sheet.get("violations").and_then(Value::as_array).unwrap_or_else(|| panic!("{name}: ERC sheet has no violations array: {}", canonical_json(sheet)));
        out.extend(violations.iter().map(|v| format!("{path} {}", canonical_json(&clean_json(v)))));
    }
    out.sort();
    (sheets.len(), out)
}

fn fnv_update(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash = (*hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
}

fn layer_stats(layer: &coppercraft_gerber::read::Layer) -> (usize, usize, String, String) {
    if layer.objs.is_empty() {
        return (0, 0, "0x0".into(), "empty".into());
    }
    let area = layer.extent();
    let picture = raster::raster(layer, area, RASTER_PIXEL);
    let ink = picture.bits.iter().filter(|b| **b).count();
    let mut hash = 0xcbf29ce484222325u64;
    for value in [area.min.x, area.min.y, area.max.x, area.max.y, picture.width as i64, picture.bits.len() as i64] {
        fnv_update(&mut hash, &value.to_le_bytes());
    }
    for &bit in &picture.bits {
        hash = (hash ^ u64::from(bit)).wrapping_mul(0x100000001b3);
    }
    let pixels = format!("{}x{}", picture.width, picture.bits.len() / picture.width.max(1));
    (layer.objs.len(), ink, pixels, format!("{hash:016x}"))
}
