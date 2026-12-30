//! A focused check of the public AFC board's outline in KiCad: how many `invalid_outline`
//! diagnostics KiCad reports, by generic diagnostic type, beside the board's edge classes and
//! endpoint mismatches. Counts only, so it prints no messages, file contents or paths. Skipped,
//! and said so, where the fixture or KiCad is not installed.

mod common;
use common::bench::{bench_root, copy_tree, public_project};
use common::{kicad_cli, run, temp_dir};
use coppercraft_model::pcb::{Board, Edge};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt;

const AFC_V4_DUNE: &str = "afc-v4-dune/circuit_board/AMC_FMC_Carrier v4.PrjPcb";
const TEST: &str = "public_altium_afc_v4_dune_outline_has_no_invalid_outline_in_kicad";

#[derive(Debug, Default, PartialEq, Eq)]
struct OutlineCounts {
    invalid_outline: usize,
    line_edges: usize,
    arc_edges: usize,
    circle_edges: usize,
    endpoint_mismatches: usize,
}

impl fmt::Display for OutlineCounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid_outline {}; edge classes line {}, arc {}, circle {}; endpoint mismatches {}",
            self.invalid_outline, self.line_edges, self.arc_edges, self.circle_edges, self.endpoint_mismatches
        )
    }
}

fn edge_ends(edge: &Edge) -> [coppercraft_model::geom::Point; 2] {
    match edge {
        Edge::Line { a, b } => [*a, *b],
        Edge::Arc { arc } => [arc.start_point(), arc.end_point()],
    }
}

fn add_edge(edge: &Edge, counts: &mut OutlineCounts) {
    match edge {
        Edge::Line { .. } => counts.line_edges += 1,
        Edge::Arc { arc } if arc.is_circle() => counts.circle_edges += 1,
        Edge::Arc { .. } => counts.arc_edges += 1,
    }
}

fn endpoint_mismatches(edges: &[Edge]) -> usize {
    let mut ends: BTreeMap<(i64, i64), usize> = BTreeMap::new();
    for edge in edges {
        for p in edge_ends(edge) {
            *ends.entry((p.x, p.y)).or_default() += 1;
        }
    }
    ends.values().filter(|&&n| n % 2 != 0).copied().sum()
}

fn outline_counts(report: &Value, board: &Board) -> OutlineCounts {
    let mut counts = OutlineCounts::default();
    let violations = report.get("violations").and_then(Value::as_array).expect("KiCad DRC violations list");
    counts.invalid_outline = violations.iter().filter(|v| v["type"].as_str() == Some("invalid_outline")).count();
    for ring in std::iter::once(&board.outline).chain(board.cutouts.iter()) {
        for edge in ring {
            add_edge(edge, &mut counts);
        }
        counts.endpoint_mismatches += endpoint_mismatches(ring);
    }
    counts
}

#[test]
fn public_altium_afc_v4_dune_outline_has_no_invalid_outline_in_kicad() {
    let Some(root) = bench_root() else {
        coppercraft_skips::skip(TEST, "the public Altium project from scripts/bench/fetch.sh");
        return;
    };
    let prj = match public_project(&root, AFC_V4_DUNE) {
        Ok(Some(prj)) => prj,
        Ok(None) => {
            coppercraft_skips::skip(TEST, "the public Altium project from scripts/bench/fetch.sh");
            return;
        }
        Err(e) => panic!("the public Altium project path was refused: {e}"),
    };
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip(TEST, "kicad-cli");
        return;
    };
    let dir = temp_dir("afc-outline-drc");
    let source = dir.join("source");
    copy_tree(prj.parent().expect("project folder"), &source).unwrap_or_else(|e| panic!("copying the project into scratch failed: {e}"));
    let scratch_prj = source.join(prj.file_name().expect("project file name"));

    let mut s = coppercraft_engine::session();
    let imported = s.run("project.import_altium", json!({"path": &scratch_prj})).unwrap_or_else(|e| panic!("Altium import failed: {e}"));
    let count = |k: &str| imported[k].as_u64().unwrap_or(0);
    let (boards, tracks, input_nets) = (count("boards"), count("tracks"), count("nets"));
    assert!(boards > 0 && tracks > 0 && input_nets > 0, "the import read nothing: boards {boards}, tracks {tracks}, nets {input_nets}");
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap_or_else(|e| panic!("repouring the imported board failed: {e}"));

    let kicad = dir.join("kicad");
    let exported = s.run("export.kicad", json!({"dir": &kicad, "name": "Board", "export_anyway": true})).unwrap_or_else(|e| panic!("KiCad export failed: {e}"));
    let exported_boards = exported["boards"].as_array().expect("export boards");
    assert_eq!(exported_boards.len(), s.project.boards.len(), "KiCad export wrote {} of {} boards", exported_boards.len(), s.project.boards.len());
    assert!(!exported_boards.is_empty(), "KiCad export wrote no board");
    let board_path = kicad.join(exported_boards[0].as_str().expect("board file name"));
    assert!(board_path.is_file(), "KiCad export did not write the board");

    let report_path = dir.join("drc.json");
    let out = run(&cli, &["pcb", "drc", "--format", "json", "--schematic-parity", "--severity-all", "-o", report_path.to_str().unwrap(), board_path.to_str().unwrap()]);
    assert!(out.status.success(), "KiCad DRC failed");
    let report: Value = serde_json::from_str(&std::fs::read_to_string(&report_path).unwrap_or_else(|_| panic!("KiCad DRC wrote no report"))).expect("KiCad DRC report is JSON");

    let counts = outline_counts(&report, &s.project.boards[0]);
    let drawn = counts.line_edges + counts.arc_edges + counts.circle_edges;
    assert!(drawn > 0, "the imported board has no outline edges: {counts}");
    std::fs::remove_dir_all(&dir).ok();
    eprintln!("public AFC outline: {counts}");
    assert_eq!(counts.invalid_outline, 0, "public AFC outline: {counts}");
}
