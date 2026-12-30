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
use coppercraft_kicad::sexpr::Node;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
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
    design_signals: nets::DesignSignals,
}

impl NetDiff {
    fn failed(&self) -> bool {
        self.groups == 0 || self.kicad_groups == 0 || self.only_ours != 0 || self.only_kicad != 0
    }

    fn detail(&self) -> String {
        format!(
            "connected groups {} (KiCad {}), only ours {}, only KiCad {}; {}; {}; {}",
            self.groups, self.kicad_groups, self.only_ours, self.only_kicad, self.gap_summary, self.split_causes, self.design_signals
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

#[derive(Debug, Default, PartialEq, Eq)]
struct NativeDrcCounts {
    invalid_outline: usize,
    malformed_courtyard: usize,
}

impl NativeDrcCounts {
    fn from_report(report: &Value) -> Self {
        let counts = drc_violation_counts(report, &["invalid_outline", "malformed_courtyard"]);
        Self {
            invalid_outline: counts.get("invalid_outline").copied().unwrap_or(0),
            malformed_courtyard: counts.get("malformed_courtyard").copied().unwrap_or(0),
        }
    }
}

impl fmt::Display for NativeDrcCounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid_outline {}, malformed_courtyard {}", self.invalid_outline, self.malformed_courtyard)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutlineCause {
    Open,
    SelfIntersect,
    Multiple,
    Missing,
    Suspicious,
    Degenerate,
    Other,
}

impl OutlineCause {
    fn of(description: &str) -> Self {
        let d = description.to_ascii_lowercase();
        if d.contains("self-intersect") || d.contains("self intersect") {
            Self::SelfIntersect
        } else if d.contains("multiple") && d.contains("outline") {
            Self::Multiple
        } else if d.contains("suspicious") {
            Self::Suspicious
        } else if d.contains("very small") || d.contains("null") || d.contains("degenerate") || d.contains("collapsed") || d.contains("too short") {
            Self::Degenerate
        } else if d.contains("not a closed") || d.contains("not closed") || d.contains("unclosed") || d.contains("open") || d.contains("discontinu") || d.contains("disconnect") || d.contains("endpoint") {
            Self::Open
        } else if d.contains("no edges") || d.contains("missing") || d.contains("no outline") {
            Self::Missing
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutlinePrimitive {
    Line,
    Arc,
    Circle,
    Rectangle,
    Polygon,
    Other,
}

impl OutlinePrimitive {
    fn of(description: &str) -> Self {
        for word in description.split(|c: char| !c.is_ascii_alphanumeric()) {
            if word.eq_ignore_ascii_case("line") || word.eq_ignore_ascii_case("lines") || word.eq_ignore_ascii_case("segment") || word.eq_ignore_ascii_case("segments") || word.eq_ignore_ascii_case("track") || word.eq_ignore_ascii_case("tracks") {
                return Self::Line;
            }
            if word.eq_ignore_ascii_case("arc") || word.eq_ignore_ascii_case("arcs") {
                return Self::Arc;
            }
            if word.eq_ignore_ascii_case("circle") || word.eq_ignore_ascii_case("circles") {
                return Self::Circle;
            }
            if word.eq_ignore_ascii_case("rect") || word.eq_ignore_ascii_case("rectangle") || word.eq_ignore_ascii_case("rectangles") {
                return Self::Rectangle;
            }
            if word.eq_ignore_ascii_case("poly") || word.eq_ignore_ascii_case("polygon") || word.eq_ignore_ascii_case("polygons") {
                return Self::Polygon;
            }
        }
        Self::Other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutlineGapBin {
    Exact,
    UpTo100nm,
    UpTo1um,
    UpTo10um,
    UpTo100um,
    UpTo1mm,
    Over1mm,
}

impl OutlineGapBin {
    fn of_mm(distance: f64) -> Self {
        if distance == 0.0 {
            Self::Exact
        } else if distance <= 0.0001 {
            Self::UpTo100nm
        } else if distance <= 0.001 {
            Self::UpTo1um
        } else if distance <= 0.01 {
            Self::UpTo10um
        } else if distance <= 0.1 {
            Self::UpTo100um
        } else if distance <= 1.0 {
            Self::UpTo1mm
        } else {
            Self::Over1mm
        }
    }
}

fn report_scale_mm(report: &Value) -> f64 {
    let unit = report
        .get("coordinate_units")
        .and_then(Value::as_str)
        .or_else(|| report.get("coordinator").and_then(|c| c.get("units")).and_then(Value::as_str))
        .unwrap_or("mm")
        .trim()
        .to_ascii_lowercase();
    match unit.as_str() {
        "mm" => 1.0,
        "um" | "µm" | "micron" | "microns" => 0.001,
        "nm" => 0.000001,
        "cm" => 10.0,
        "m" => 1000.0,
        "in" | "inch" | "inches" => 25.4,
        "mil" | "mils" => 0.0254,
        _ => 1.0,
    }
}

fn report_point(v: &Value) -> Option<(f64, f64)> {
    let p = v.get("pos").unwrap_or(v);
    Some((p.get("x")?.as_f64()?, p.get("y")?.as_f64()?))
}

fn count_of<K: Ord>(map: &BTreeMap<K, usize>, key: K) -> usize {
    map.get(&key).copied().unwrap_or(0)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct InvalidOutlineDiagnostic {
    faults: usize,
    causes: BTreeMap<OutlineCause, usize>,
    primitives: BTreeMap<OutlinePrimitive, usize>,
    gaps: BTreeMap<OutlineGapBin, usize>,
    unpaired_endpoints: usize,
    self_intersections: SelfIntersectionCounts,
}

impl InvalidOutlineDiagnostic {
    fn from_report(report: &Value) -> Self {
        let mut out = Self::default();
        let scale = report_scale_mm(report);
        let mut endpoints = Vec::new();
        let violations = report.get("violations").and_then(Value::as_array);
        for v in violations.into_iter().flatten().filter(|v| v["type"].as_str() == Some("invalid_outline")) {
            out.faults += 1;
            let text = v.get("description").or_else(|| v.get("message")).and_then(Value::as_str).unwrap_or("");
            let cause = OutlineCause::of(text);
            *out.causes.entry(cause).or_default() += 1;
            let items = v.get("items").and_then(Value::as_array);
            let mut counted = false;
            for item in items.into_iter().flatten() {
                counted = true;
                let description = item.get("description").and_then(Value::as_str).unwrap_or("");
                *out.primitives.entry(OutlinePrimitive::of(description)).or_default() += 1;
            }
            if !counted {
                *out.primitives.entry(OutlinePrimitive::of(text)).or_default() += 1;
            }
            if cause == OutlineCause::Open {
                let mut points: Vec<(f64, f64)> = items.into_iter().flatten().filter_map(report_point).collect();
                if points.is_empty() {
                    points.extend(report_point(v));
                }
                endpoints.extend(points.into_iter().map(|(x, y)| (x * scale, y * scale)));
            }
        }
        out.add_gaps(endpoints);
        out.self_intersections.faults = count_of(&out.causes, OutlineCause::SelfIntersect);
        out.self_intersections.unresolved = out.self_intersections.faults;
        out
    }

    fn from_report_with_board(report: &Value, board: &str) -> Self {
        let mut out = Self::from_report(report);
        out.self_intersections = SelfIntersectionCounts::from_report_and_board(report, board);
        out
    }

    fn add_gaps(&mut self, mut points: Vec<(f64, f64)>) {
        while points.len() >= 2 {
            let mut pair = (0, 1);
            let mut best = f64::INFINITY;
            for i in 0..points.len() {
                for j in (i + 1)..points.len() {
                    let (dx, dy) = (points[i].0 - points[j].0, points[i].1 - points[j].1);
                    let d = dx * dx + dy * dy;
                    if d < best {
                        best = d;
                        pair = (i, j);
                    }
                }
            }
            *self.gaps.entry(OutlineGapBin::of_mm(best.sqrt())).or_default() += 1;
            points.remove(pair.1);
            points.remove(pair.0);
        }
        self.unpaired_endpoints += points.len();
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct SelfIntersectionCounts {
    faults: usize,
    resolved: usize,
    unresolved: usize,
    unmatched_items: usize,
    lines: usize,
    arcs: usize,
    same_ring: usize,
    cutout_vs_outer: usize,
    other_rings: usize,
    overlapping_duplicate: usize,
    interior_crossing: usize,
    endpoint_touching: usize,
    other_geometry: usize,
    simplified_contacts: usize,
    uuid_matches: usize,
    fallback_matches: usize,
    wrong_uuid: usize,
    ambiguous_fallback: usize,
    unclassified_contacts: usize,
    unclassified_distances: BTreeMap<OutlineGapBin, usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SelfIntersectionRing {
    SameRing,
    CutoutVsOuter,
    OtherRings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SelfIntersectionGeometry {
    OverlappingDuplicate,
    InteriorCrossing,
    EndpointTouching,
    Other,
}

#[derive(Debug, Clone)]
struct OutlineEdge {
    uuid: String,
    a: (f64, f64),
    b: (f64, f64),
    line: bool,
}

type OutlinePoint = (f64, f64);

const OUTLINE_EPS: f64 = 1e-4;

fn outline_point(node: &Node, name: &str) -> Option<OutlinePoint> {
    let p = node.find(name)?;
    Some((p.arg(0)?.parse().ok()?, p.arg(1)?.parse().ok()?))
}

fn exported_outline_edges(board: &str) -> Result<Vec<OutlineEdge>, String> {
    let root = coppercraft_kicad::sexpr::parse(board)?;
    let mut out = Vec::new();
    for node in root.find_all("gr_line").chain(root.find_all("gr_arc")) {
        if node.find("layer").and_then(|l| l.arg(0)) != Some("Edge.Cuts") {
            continue;
        }
        let Some((a, b)) = outline_point(node, "start").zip(outline_point(node, "end")) else { continue };
        let uuid = node.find("uuid").and_then(|u| u.arg(0)).unwrap_or("").trim_matches(['{', '}']).to_ascii_lowercase();
        out.push(OutlineEdge { uuid, a, b, line: node.head() == Some("gr_line") });
    }
    Ok(out)
}

fn outline_near(a: OutlinePoint, b: OutlinePoint) -> bool {
    (a.0 - b.0).abs() <= OUTLINE_EPS && (a.1 - b.1).abs() <= OUTLINE_EPS
}

fn outline_rings(edges: &[OutlineEdge]) -> Vec<usize> {
    let touch = |a: &OutlineEdge, b: &OutlineEdge| outline_near(a.a, b.a) || outline_near(a.a, b.b) || outline_near(a.b, b.a) || outline_near(a.b, b.b);
    let mut rings = vec![usize::MAX; edges.len()];
    let mut count = 0;
    for i in 0..edges.len() {
        if rings[i] != usize::MAX {
            continue;
        }
        rings[i] = count;
        let mut stack = vec![i];
        while let Some(k) = stack.pop() {
            for j in 0..edges.len() {
                if rings[j] == usize::MAX && touch(&edges[k], &edges[j]) {
                    rings[j] = count;
                    stack.push(j);
                }
            }
        }
        count += 1;
    }
    rings
}

fn ring_polygon(edges: &[OutlineEdge], rings: &[usize], ring: usize) -> Vec<OutlinePoint> {
    let ids: Vec<usize> = edges.iter().enumerate().filter(|(i, _)| rings[*i] == ring).map(|(i, _)| i).collect();
    let Some(&first) = ids.first() else { return vec![] };
    let mut used = vec![false; edges.len()];
    used[first] = true;
    let mut poly = vec![edges[first].a, edges[first].b];
    loop {
        let last = *poly.last().unwrap();
        let Some(next) = ids.iter().copied().find(|&j| !used[j] && (outline_near(edges[j].a, last) || outline_near(edges[j].b, last))) else { break };
        used[next] = true;
        let p = if outline_near(edges[next].a, last) { edges[next].b } else { edges[next].a };
        poly.push(p);
        if outline_near(p, poly[0]) {
            break;
        }
    }
    if poly.len() > 1 && outline_near(*poly.last().unwrap(), poly[0]) {
        poly.pop();
    }
    poly
}

fn point_in_polygon(p: OutlinePoint, poly: &[OutlinePoint]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > p.1) != (yj > p.1) && p.0 < (xj - xi) * (p.1 - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn ring_relation(i: usize, j: usize, edges: &[OutlineEdge], rings: &[usize], polygons: &BTreeMap<usize, Vec<OutlinePoint>>) -> SelfIntersectionRing {
    if rings[i] == rings[j] {
        return SelfIntersectionRing::SameRing;
    }
    let nested = |inner: usize, outer: usize| {
        let Some(outer_poly) = polygons.get(&outer) else { return false };
        polygons.get(&inner).is_some_and(|inner_poly| inner_poly.iter().any(|&p| point_in_polygon(p, outer_poly)))
    };
    if nested(rings[i], rings[j]) || nested(rings[j], rings[i]) { SelfIntersectionRing::CutoutVsOuter } else { SelfIntersectionRing::OtherRings }
}

fn outline_sub(a: OutlinePoint, b: OutlinePoint) -> OutlinePoint {
    (a.0 - b.0, a.1 - b.1)
}

fn outline_cross(a: OutlinePoint, b: OutlinePoint) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn outline_dot(a: OutlinePoint, b: OutlinePoint) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn point_line_distance(p: OutlinePoint, a: OutlinePoint, b: OutlinePoint) -> f64 {
    let ab = outline_sub(b, a);
    let len = outline_dot(ab, ab).sqrt();
    if len <= f64::EPSILON {
        let ap = outline_sub(p, a);
        return outline_dot(ap, ap).sqrt();
    }
    outline_cross(outline_sub(p, a), ab).abs() / len
}

fn point_on_outline_segment(p: OutlinePoint, a: OutlinePoint, b: OutlinePoint) -> bool {
    point_line_distance(p, a, b) <= OUTLINE_EPS
        && p.0 >= a.0.min(b.0) - OUTLINE_EPS
        && p.0 <= a.0.max(b.0) + OUTLINE_EPS
        && p.1 >= a.1.min(b.1) - OUTLINE_EPS
        && p.1 <= a.1.max(b.1) + OUTLINE_EPS
}

fn overlapping_collinear(a: OutlinePoint, b: OutlinePoint, c: OutlinePoint, d: OutlinePoint) -> bool {
    if point_line_distance(c, a, b) > OUTLINE_EPS || point_line_distance(d, a, b) > OUTLINE_EPS {
        return false;
    }
    let ab = outline_sub(b, a);
    let len = outline_dot(ab, ab).sqrt();
    if len <= OUTLINE_EPS {
        return false;
    }
    let u = (ab.0 / len, ab.1 / len);
    let tc = outline_dot(outline_sub(c, a), u);
    let td = outline_dot(outline_sub(d, a), u);
    tc.max(td).min(len) - tc.min(td).max(0.0) > OUTLINE_EPS
}

fn endpoints_touch(a: OutlinePoint, b: OutlinePoint, c: OutlinePoint, d: OutlinePoint) -> bool {
    point_on_outline_segment(a, c, d) || point_on_outline_segment(b, c, d) || point_on_outline_segment(c, a, b) || point_on_outline_segment(d, a, b)
}

fn interior_crossing(a: OutlinePoint, b: OutlinePoint, c: OutlinePoint, d: OutlinePoint) -> bool {
    let r = outline_sub(b, a);
    let s = outline_sub(d, c);
    let denom = outline_cross(r, s);
    let scale = (outline_dot(r, r) * outline_dot(s, s)).sqrt();
    if scale <= OUTLINE_EPS * OUTLINE_EPS || denom.abs() <= 1e-9 * scale {
        return false;
    }
    let ca = outline_sub(c, a);
    let t = outline_cross(ca, s) / denom;
    let u = outline_cross(ca, r) / denom;
    const PARAM_EPS: f64 = 1e-6;
    t > PARAM_EPS && t < 1.0 - PARAM_EPS && u > PARAM_EPS && u < 1.0 - PARAM_EPS
}

fn outline_geometry(a: OutlinePoint, b: OutlinePoint, c: OutlinePoint, d: OutlinePoint) -> SelfIntersectionGeometry {
    if overlapping_collinear(a, b, c, d) {
        SelfIntersectionGeometry::OverlappingDuplicate
    } else if endpoints_touch(a, b, c, d) {
        SelfIntersectionGeometry::EndpointTouching
    } else if interior_crossing(a, b, c, d) {
        SelfIntersectionGeometry::InteriorCrossing
    } else {
        SelfIntersectionGeometry::Other
    }
}

enum OutlineEdgeMatch {
    Uuid(usize),
    Fallback(usize),
    WrongUuid,
    AmbiguousFallback,
    Unmatched,
}

fn point_segment_distance(p: OutlinePoint, a: OutlinePoint, b: OutlinePoint) -> f64 {
    let ab = outline_sub(b, a);
    let len2 = outline_dot(ab, ab);
    if len2 <= f64::EPSILON {
        let ap = outline_sub(p, a);
        return outline_dot(ap, ap).sqrt();
    }
    let t = (outline_dot(outline_sub(p, a), ab) / len2).clamp(0.0, 1.0);
    let q = (a.0 + ab.0 * t, a.1 + ab.1 * t);
    let d = outline_sub(p, q);
    outline_dot(d, d).sqrt()
}

fn segment_distance(a: OutlinePoint, b: OutlinePoint, c: OutlinePoint, d: OutlinePoint) -> f64 {
    if overlapping_collinear(a, b, c, d) || endpoints_touch(a, b, c, d) || interior_crossing(a, b, c, d) {
        return 0.0;
    }
    point_segment_distance(a, c, d)
        .min(point_segment_distance(b, c, d))
        .min(point_segment_distance(c, a, b))
        .min(point_segment_distance(d, a, b))
}

fn collinear_runs(edges: &[OutlineEdge]) -> (Vec<usize>, Vec<OutlineEdge>) {
    let n = edges.len();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..n).collect();
    let lengths: Vec<f64> = edges
        .iter()
        .map(|e| {
            let ab = outline_sub(e.b, e.a);
            if e.line { outline_dot(ab, ab) } else { 0.0 }
        })
        .collect();
    let line = |i: usize| lengths[i] > OUTLINE_EPS * OUTLINE_EPS;
    for i in 0..n {
        if !line(i) {
            continue;
        }
        for j in (i + 1)..n {
            if !line(j) {
                continue;
            }
            let (a, b, c, d) = (edges[i].a, edges[i].b, edges[j].a, edges[j].b);
            let collinear = point_line_distance(c, a, b) <= OUTLINE_EPS && point_line_distance(d, a, b) <= OUTLINE_EPS;
            if collinear && endpoints_touch(a, b, c, d) {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                if ri != rj {
                    parent[rj] = ri;
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        groups.entry(root(&mut parent, i)).or_default().push(i);
    }
    let mut run_of = vec![0; n];
    let mut runs = Vec::new();
    for members in groups.into_values() {
        let id = runs.len();
        for &i in &members {
            run_of[i] = id;
        }
        let base = *members.iter().max_by(|&&i, &&j| lengths[i].total_cmp(&lengths[j])).unwrap();
        let (a, b) = (edges[base].a, edges[base].b);
        let ab = outline_sub(b, a);
        let len = outline_dot(ab, ab).sqrt();
        if members.len() == 1 || len <= OUTLINE_EPS {
            runs.push(OutlineEdge { uuid: String::new(), a, b, line: edges[base].line });
            continue;
        }
        let u = (ab.0 / len, ab.1 / len);
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &i in &members {
            for p in [edges[i].a, edges[i].b] {
                let t = outline_dot(outline_sub(p, a), u);
                lo = lo.min(t);
                hi = hi.max(t);
            }
        }
        runs.push(OutlineEdge { uuid: String::new(), a: (a.0 + u.0 * lo, a.1 + u.1 * lo), b: (a.0 + u.0 * hi, a.1 + u.1 * hi), line: true });
    }
    (run_of, runs)
}

fn match_outline_edge(item: &Value, edges: &[OutlineEdge], scale: f64) -> OutlineEdgeMatch {
    let uuid = ["uuid", "parent_uuid"]
        .iter()
        .filter_map(|k| item.get(k).and_then(Value::as_str))
        .map(|u| u.trim_matches(['{', '}']))
        .find(|u| !u.is_empty())
        .unwrap_or("");
    if !uuid.is_empty() {
        let uuid = uuid.to_ascii_lowercase();
        let hits: Vec<usize> = edges.iter().enumerate().filter(|(_, e)| !e.uuid.is_empty() && e.uuid == uuid).map(|(i, _)| i).collect();
        return if hits.len() == 1 { OutlineEdgeMatch::Uuid(hits[0]) } else { OutlineEdgeMatch::WrongUuid };
    }
    let Some((x, y)) = report_point(item) else { return OutlineEdgeMatch::Unmatched };
    let pos = (x * scale, y * scale);
    let hits: Vec<usize> = edges.iter().enumerate().filter(|(_, e)| point_on_outline_segment(pos, e.a, e.b)).map(|(i, _)| i).collect();
    if hits.len() == 1 {
        OutlineEdgeMatch::Fallback(hits[0])
    } else {
        let exact: Vec<usize> = hits.iter().copied().filter(|&i| outline_near(pos, edges[i].a) || outline_near(pos, edges[i].b)).collect();
        if exact.len() == 1 {
            OutlineEdgeMatch::Fallback(exact[0])
        } else if hits.is_empty() {
            OutlineEdgeMatch::Unmatched
        } else {
            OutlineEdgeMatch::AmbiguousFallback
        }
    }
}

impl SelfIntersectionCounts {
    fn from_report_and_board(report: &Value, board: &str) -> Self {
        let mut out = Self {
            faults: report.get("violations").and_then(Value::as_array).into_iter().flatten().filter(|v| v["type"].as_str() == Some("invalid_outline")).filter(|v| {
                OutlineCause::of(v.get("description").or_else(|| v.get("message")).and_then(Value::as_str).unwrap_or("")) == OutlineCause::SelfIntersect
            }).count(),
            ..Default::default()
        };
        let Ok(edges) = exported_outline_edges(board) else {
            out.unresolved = out.faults;
            return out;
        };
        let scale = report_scale_mm(report);
        let rings = outline_rings(&edges);
        let (run_of, runs) = collinear_runs(&edges);
        let mut polygons = BTreeMap::new();
        for &ring in &rings {
            polygons.entry(ring).or_insert_with(|| ring_polygon(&edges, &rings, ring));
        }
        let violations = report.get("violations").and_then(Value::as_array);
        for v in violations.into_iter().flatten().filter(|v| v["type"].as_str() == Some("invalid_outline")) {
            let text = v.get("description").or_else(|| v.get("message")).and_then(Value::as_str).unwrap_or("");
            if OutlineCause::of(text) != OutlineCause::SelfIntersect {
                continue;
            }
            let mut hit = Vec::new();
            for item in v.get("items").and_then(Value::as_array).into_iter().flatten() {
                let found = match match_outline_edge(item, &edges, scale) {
                    OutlineEdgeMatch::Uuid(i) => {
                        out.uuid_matches += 1;
                        Some(i)
                    }
                    OutlineEdgeMatch::Fallback(i) => {
                        out.fallback_matches += 1;
                        Some(i)
                    }
                    OutlineEdgeMatch::WrongUuid => {
                        out.wrong_uuid += 1;
                        None
                    }
                    OutlineEdgeMatch::AmbiguousFallback => {
                        out.ambiguous_fallback += 1;
                        None
                    }
                    OutlineEdgeMatch::Unmatched => None,
                };
                match found {
                    Some(i) => {
                        if edges[i].line {
                            out.lines += 1;
                        } else {
                            out.arcs += 1;
                        }
                        hit.push(i);
                    }
                    None => out.unmatched_items += 1,
                }
            }
            hit.sort_unstable();
            hit.dedup();
            if hit.len() == 2 && edges[hit[0]].line && edges[hit[1]].line {
                out.resolved += 1;
                let ring = ring_relation(hit[0], hit[1], &edges, &rings, &polygons);
                match ring {
                    SelfIntersectionRing::SameRing => out.same_ring += 1,
                    SelfIntersectionRing::CutoutVsOuter => out.cutout_vs_outer += 1,
                    SelfIntersectionRing::OtherRings => out.other_rings += 1,
                }
                let (a, b, c, d) = (edges[hit[0]].a, edges[hit[0]].b, edges[hit[1]].a, edges[hit[1]].b);
                let mut geometry = outline_geometry(a, b, c, d);
                let mut distance = (a, b, c, d);
                // KiCad simplifies collinear runs before it checks the outline; a UUID can name a
                // subsegment far from the crossing that its merged run still makes.
                if geometry == SelfIntersectionGeometry::Other {
                    let (ra, rb) = (&runs[run_of[hit[0]]], &runs[run_of[hit[1]]]);
                    let simplified = outline_geometry(ra.a, ra.b, rb.a, rb.b);
                    if simplified != SelfIntersectionGeometry::Other {
                        geometry = simplified;
                        distance = (ra.a, ra.b, rb.a, rb.b);
                        out.simplified_contacts += 1;
                    }
                }
                match geometry {
                    SelfIntersectionGeometry::OverlappingDuplicate => out.overlapping_duplicate += 1,
                    SelfIntersectionGeometry::InteriorCrossing => out.interior_crossing += 1,
                    SelfIntersectionGeometry::EndpointTouching => out.endpoint_touching += 1,
                    SelfIntersectionGeometry::Other => out.other_geometry += 1,
                }
                if ring == SelfIntersectionRing::OtherRings || geometry == SelfIntersectionGeometry::Other {
                    out.unclassified_contacts += 1;
                    *out.unclassified_distances.entry(OutlineGapBin::of_mm(segment_distance(distance.0, distance.1, distance.2, distance.3))).or_default() += 1;
                }
            } else {
                out.unresolved += 1;
            }
        }
        out
    }
}

impl fmt::Display for InvalidOutlineDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "outline faults {faults} (open {open}, self-intersect {si}, multiple {multiple}, missing {missing}, suspicious {suspicious}, degenerate {degenerate}, other {other}); involved primitives (line {line}, arc {arc}, circle {circle}, rectangle {rectangle}, polygon {polygon}, other {other_primitive}); endpoint gaps (exact {exact}, <=100nm {n100}, <=1um {u1}, <=10um {u10}, <=100um {u100}, <=1mm {mm1}, >1mm {over}, unpaired {unpaired}); self-intersection localisation: faults {si_faults}, resolved {si_resolved}, unresolved {si_unresolved}, unmatched items {si_unmatched}, matched items (line {si_lines}, arc {si_arcs}), matching (uuid {si_uuid}, fallback {si_fallback}, wrong uuid {si_wrong_uuid}, ambiguous fallback {si_ambiguous_fallback}), rings (same ring {si_same}, cutout vs outer {si_cutout}, other rings {si_other_rings}), geometry (overlapping duplicate {si_overlap}, interior crossing {si_interior}, endpoint touching {si_touch}, other {si_other_geometry}), simplified contacts {si_simplified}, unclassified contacts {si_unclassified}, contact distances (exact {si_dist_exact}, <=100nm {si_dist_n100}, <=1um {si_dist_u1}, <=10um {si_dist_u10}, <=100um {si_dist_u100}, <=1mm {si_dist_mm1}, >1mm {si_dist_over})",
            faults = self.faults,
            open = count_of(&self.causes, OutlineCause::Open),
            si = count_of(&self.causes, OutlineCause::SelfIntersect),
            multiple = count_of(&self.causes, OutlineCause::Multiple),
            missing = count_of(&self.causes, OutlineCause::Missing),
            suspicious = count_of(&self.causes, OutlineCause::Suspicious),
            degenerate = count_of(&self.causes, OutlineCause::Degenerate),
            other = count_of(&self.causes, OutlineCause::Other),
            line = count_of(&self.primitives, OutlinePrimitive::Line),
            arc = count_of(&self.primitives, OutlinePrimitive::Arc),
            circle = count_of(&self.primitives, OutlinePrimitive::Circle),
            rectangle = count_of(&self.primitives, OutlinePrimitive::Rectangle),
            polygon = count_of(&self.primitives, OutlinePrimitive::Polygon),
            other_primitive = count_of(&self.primitives, OutlinePrimitive::Other),
            exact = count_of(&self.gaps, OutlineGapBin::Exact),
            n100 = count_of(&self.gaps, OutlineGapBin::UpTo100nm),
            u1 = count_of(&self.gaps, OutlineGapBin::UpTo1um),
            u10 = count_of(&self.gaps, OutlineGapBin::UpTo10um),
            u100 = count_of(&self.gaps, OutlineGapBin::UpTo100um),
            mm1 = count_of(&self.gaps, OutlineGapBin::UpTo1mm),
            over = count_of(&self.gaps, OutlineGapBin::Over1mm),
            unpaired = self.unpaired_endpoints,
            si_faults = self.self_intersections.faults,
            si_resolved = self.self_intersections.resolved,
            si_unresolved = self.self_intersections.unresolved,
            si_unmatched = self.self_intersections.unmatched_items,
            si_lines = self.self_intersections.lines,
            si_arcs = self.self_intersections.arcs,
            si_same = self.self_intersections.same_ring,
            si_cutout = self.self_intersections.cutout_vs_outer,
            si_other_rings = self.self_intersections.other_rings,
            si_overlap = self.self_intersections.overlapping_duplicate,
            si_interior = self.self_intersections.interior_crossing,
            si_touch = self.self_intersections.endpoint_touching,
            si_other_geometry = self.self_intersections.other_geometry,
            si_simplified = self.self_intersections.simplified_contacts,
            si_uuid = self.self_intersections.uuid_matches,
            si_fallback = self.self_intersections.fallback_matches,
            si_wrong_uuid = self.self_intersections.wrong_uuid,
            si_ambiguous_fallback = self.self_intersections.ambiguous_fallback,
            si_unclassified = self.self_intersections.unclassified_contacts,
            si_dist_exact = count_of(&self.self_intersections.unclassified_distances, OutlineGapBin::Exact),
            si_dist_n100 = count_of(&self.self_intersections.unclassified_distances, OutlineGapBin::UpTo100nm),
            si_dist_u1 = count_of(&self.self_intersections.unclassified_distances, OutlineGapBin::UpTo1um),
            si_dist_u10 = count_of(&self.self_intersections.unclassified_distances, OutlineGapBin::UpTo10um),
            si_dist_u100 = count_of(&self.self_intersections.unclassified_distances, OutlineGapBin::UpTo100um),
            si_dist_mm1 = count_of(&self.self_intersections.unclassified_distances, OutlineGapBin::UpTo1mm),
            si_dist_over = count_of(&self.self_intersections.unclassified_distances, OutlineGapBin::Over1mm)
        )
    }
}

#[test]
fn invalid_outline_diagnostic_classifies_synthetic_report() {
    let report = json!({
        "coordinator": {"board": "secret-board.kicad_pcb", "units": "mm", "resolution": 0.0001},
        "violations": [
            {
                "type": "invalid_outline",
                "description": "Board outline is malformed (not a closed shape)",
                "items": [
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": 0.0, "y": 0.0}},
                    {"description": "Graphic arc on Edge.Cuts", "pos": {"x": 0.00003, "y": 0.0}}
                ]
            },
            {
                "type": "invalid_outline",
                "description": "Board outline is malformed (self-intersecting)",
                "items": [
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": 12345.678, "y": 1.0}},
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": 12345.679, "y": 1.0}}
                ]
            },
            {
                "type": "invalid_outline",
                "description": "Board outline is malformed (multiple board outlines not supported)",
                "items": [{"description": "Graphic circle on Edge.Cuts", "pos": {"x": 5.0, "y": 5.0}}]
            },
            {
                "type": "invalid_outline",
                "description": "Board outline is malformed (rectangle has null or very small size: 3 nm)",
                "items": [{"description": "Graphic rectangle on Edge.Cuts", "pos": {"x": 6.0, "y": 6.0}}]
            },
            {"type": "clearance", "description": "Clearance violation", "items": []}
        ]
    });
    let d = InvalidOutlineDiagnostic::from_report(&report);
    assert_eq!(d.faults, 4);
    assert_eq!(d.causes, BTreeMap::from([
        (OutlineCause::Open, 1),
        (OutlineCause::SelfIntersect, 1),
        (OutlineCause::Multiple, 1),
        (OutlineCause::Degenerate, 1),
    ]));
    assert_eq!(d.primitives, BTreeMap::from([
        (OutlinePrimitive::Line, 3),
        (OutlinePrimitive::Arc, 1),
        (OutlinePrimitive::Circle, 1),
        (OutlinePrimitive::Rectangle, 1),
    ]));
    assert_eq!(d.gaps, BTreeMap::from([(OutlineGapBin::UpTo100nm, 1)]));
    assert_eq!(d.unpaired_endpoints, 0);
    let text = d.to_string();
    for hidden in ["secret-board", "12345.678", "Edge.Cuts", "Graphic", "not a closed shape"] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }

    let loose = json!({
        "violations": [{
            "type": "invalid_outline",
            "description": "Board outline is malformed (not a closed shape)",
            "items": [{"description": "Graphic line on Edge.Cuts", "pos": {"x": 1.0, "y": 1.0}}]
        }]
    });
    let d = InvalidOutlineDiagnostic::from_report(&loose);
    assert_eq!((d.faults, d.unpaired_endpoints), (1, 1));
    assert!(d.gaps.is_empty());
    assert_eq!(d.primitives.get(&OutlinePrimitive::Line), Some(&1));
}

fn synthetic_outline_board(lines: &[(&str, OutlinePoint, OutlinePoint)]) -> String {
    let mut text = String::from("(kicad_pcb (version 20260206) (generator \"test\")\n(layers (0 \"F.Cu\" signal) (25 \"Edge.Cuts\" user))\n");
    for &(uuid, a, b) in lines {
        text.push_str(&format!(
            "(gr_line (start {} {}) (end {} {}) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"{uuid}\"))\n",
            a.0, a.1, b.0, b.1
        ));
    }
    text.push_str(")\n");
    text
}

fn synthetic_self_intersection_report(pairs: &[(&str, OutlinePoint, &str, OutlinePoint)]) -> Value {
    let violations: Vec<Value> = pairs
        .iter()
        .map(|&(u1, a, u2, b)| {
            json!({
                "type": "invalid_outline",
                "description": "Board outline is malformed (self-intersecting)",
                "items": [
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": a.0, "y": a.1}, "uuid": u1},
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": b.0, "y": b.1}, "uuid": u2}
                ]
            })
        })
        .collect();
    json!({"coordinator": {"board": "secret-board.kicad_pcb", "units": "mm", "resolution": 0.0001}, "violations": violations})
}

fn synthetic_self_intersection_counts(report: &Value, board: &str) -> SelfIntersectionCounts {
    let d = InvalidOutlineDiagnostic::from_report_with_board(report, board);
    let text = d.to_string();
    for hidden in ["secret-board", "Edge.Cuts", "secret-line-uuid", "98765.4321", "missing-a"] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    d.self_intersections
}

#[test]
fn invalid_outline_diagnostic_localises_synthetic_self_intersections() {
    let same_ring_board = synthetic_outline_board(&[
        ("secret-line-uuid", (0.0, 0.0), (10.0, 10.0)),
        ("l2", (10.0, 10.0), (10.0, 0.0)),
        ("l3", (10.0, 0.0), (0.0, 10.0)),
        ("l4", (0.0, 10.0), (0.0, 0.0)),
        ("decoy", (8765.4321, 100.0), (8775.4321, 100.0)),
    ]);
    let same_ring_report = synthetic_self_intersection_report(&[("secret-line-uuid", (98765.4321, 100.0), "l3", (98775.4321, 100.0))]);
    let c = synthetic_self_intersection_counts(&same_ring_report, &same_ring_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items, c.lines, c.arcs), (1, 1, 0, 0, 2, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (1, 0, 0));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (0, 1, 0, 0));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.wrong_uuid, c.ambiguous_fallback), (2, 0, 0, 0));
    assert_eq!((c.unclassified_contacts, c.unclassified_distances.len()), (0, 0));

    let cutout_board = synthetic_outline_board(&[
        ("o1", (0.0, 0.0), (20.0, 0.0)),
        ("o2", (20.0, 0.0), (20.0, 20.0)),
        ("o3", (20.0, 20.0), (0.0, 20.0)),
        ("o4", (0.0, 20.0), (0.0, 0.0)),
        ("c1", (18.0, 5.0), (22.0, 5.0)),
        ("c2", (22.0, 5.0), (22.0, 15.0)),
        ("c3", (22.0, 15.0), (18.0, 15.0)),
        ("c4", (18.0, 15.0), (18.0, 5.0)),
    ]);
    let cutout_report = synthetic_self_intersection_report(&[("o2", (20.0, 5.0), "c1", (20.0, 5.0))]);
    let c = synthetic_self_intersection_counts(&cutout_report, &cutout_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items, c.lines, c.arcs), (1, 1, 0, 0, 2, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (0, 1, 0));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (0, 1, 0, 0));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.unclassified_contacts), (2, 0, 0));

    let duplicate_board = synthetic_outline_board(&[
        ("d1", (0.0, 0.0), (10.0, 0.0)),
        ("d2", (10.0, 0.0), (10.0, 10.0)),
        ("d3", (10.0, 10.0), (0.0, 10.0)),
        ("d4", (0.0, 10.0), (0.0, 0.0)),
        ("d5", (10.0, 0.0), (0.0, 0.0)),
    ]);
    let duplicate_report = synthetic_self_intersection_report(&[("d1", (0.0, 0.0), "d5", (10.0, 0.0))]);
    let c = synthetic_self_intersection_counts(&duplicate_report, &duplicate_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items, c.lines, c.arcs), (1, 1, 0, 0, 2, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (1, 0, 0));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (1, 0, 0, 0));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.unclassified_contacts), (2, 0, 0));

    let touching_board = synthetic_outline_board(&[
        ("t1", (0.0, 0.0), (10.0, 0.0)),
        ("t2", (10.0, 0.0), (10.0, 10.0)),
        ("t3", (10.0, 10.0), (0.0, 10.0)),
        ("t4", (0.0, 10.0), (0.0, 0.0)),
    ]);
    let touching_report = synthetic_self_intersection_report(&[("t1", (10.0, 0.0), "t2", (10.0, 0.0))]);
    let c = synthetic_self_intersection_counts(&touching_report, &touching_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items, c.lines, c.arcs), (1, 1, 0, 0, 2, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (1, 0, 0));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (0, 0, 1, 0));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.unclassified_contacts), (2, 0, 0));

    let fallback_board = synthetic_outline_board(&[("f1", (0.0, 0.0), (10.0, 10.0)), ("f2", (10.0, 0.0), (0.0, 10.0))]);
    let fallback_report = synthetic_self_intersection_report(&[("", (0.0, 0.0), "", (10.0, 0.0))]);
    let c = synthetic_self_intersection_counts(&fallback_report, &fallback_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items, c.lines, c.arcs), (1, 1, 0, 0, 2, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (0, 0, 1));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (0, 1, 0, 0));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.wrong_uuid, c.ambiguous_fallback), (0, 2, 0, 0));
    assert_eq!((c.unclassified_contacts, c.unclassified_distances.get(&OutlineGapBin::Exact)), (1, Some(&1)));

    let missing_report = synthetic_self_intersection_report(&[("missing-a", (0.0, 0.0), "missing-b", (10.0, 0.0))]);
    let c = synthetic_self_intersection_counts(&missing_report, &fallback_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items, c.lines, c.arcs), (1, 0, 1, 2, 0, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (0, 0, 0));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (0, 0, 0, 0));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.wrong_uuid, c.ambiguous_fallback), (0, 0, 2, 0));
    assert_eq!((c.unclassified_contacts, c.unclassified_distances.len()), (0, 0));
}

#[test]
fn invalid_outline_diagnostic_buckets_unclassified_contacts() {
    let far_board = synthetic_outline_board(&[
        ("e1", (0.0, 0.0), (10.0, 0.0)),
        ("e2", (10.0, 0.0), (10.0, 10.0)),
        ("e3", (10.0, 10.0), (0.0, 10.0)),
        ("e4", (0.0, 10.0), (0.0, 0.0)),
    ]);
    let far_report = synthetic_self_intersection_report(&[("e1", (0.0, 0.0), "e3", (10.0, 10.0))]);
    let c = synthetic_self_intersection_counts(&far_report, &far_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items), (1, 1, 0, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (1, 0, 0));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (0, 0, 0, 1));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.wrong_uuid, c.ambiguous_fallback), (2, 0, 0, 0));
    assert_eq!(c.unclassified_contacts, 1);
    assert_eq!(c.unclassified_distances, BTreeMap::from([(OutlineGapBin::Over1mm, 1)]));

    let near_board = synthetic_outline_board(&[
        ("n1", (0.0, 0.0), (10.0, 0.0)),
        ("n2", (10.0, 0.0), (10.0, 0.0005)),
        ("n3", (10.0, 0.0005), (0.0, 0.0005)),
        ("n4", (0.0, 0.0005), (0.0, 0.0)),
    ]);
    let near_report = synthetic_self_intersection_report(&[("n1", (0.0, 0.0), "n3", (10.0, 0.0005))]);
    let c = synthetic_self_intersection_counts(&near_report, &near_board);
    assert_eq!((c.resolved, c.unresolved, c.same_ring, c.other_geometry), (1, 0, 1, 1));
    assert_eq!(c.unclassified_contacts, 1);
    assert_eq!(c.unclassified_distances, BTreeMap::from([(OutlineGapBin::UpTo1um, 1)]));

    let ambiguous_board = synthetic_outline_board(&[
        ("a1", (0.0, 0.0), (10.0, 0.0)),
        ("a2", (0.0, 0.0), (10.0, 0.0)),
        ("b1", (10.0, 0.0), (10.0, 10.0)),
        ("b2", (10.0, 10.0), (0.0, 10.0)),
        ("b3", (0.0, 10.0), (0.0, 0.0)),
    ]);
    let ambiguous_report = synthetic_self_intersection_report(&[("", (5.0, 0.0), "a1", (0.0, 0.0))]);
    let c = synthetic_self_intersection_counts(&ambiguous_report, &ambiguous_board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items), (1, 0, 1, 1));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.wrong_uuid, c.ambiguous_fallback), (1, 0, 0, 1));
    assert_eq!((c.unclassified_contacts, c.unclassified_distances.len()), (0, 0));
}

#[test]
fn invalid_outline_diagnostic_explains_far_collinear_contacts() {
    let board = synthetic_outline_board(&[
        ("outer-a0", (0.0, 0.0), (3.0, 0.0)),
        ("outer-a1", (6.0, 0.0), (3.0, 0.0)),
        ("outer-a2", (6.0, 0.0), (10.0, 0.0)),
        ("outer-r", (10.0, 0.0), (10.0, 10.0)),
        ("outer-b", (10.0, 10.0), (0.0, 10.0)),
        ("outer-l", (0.0, 10.0), (0.0, 0.0)),
        ("bar-l", (7.5, -2.0), (7.5, 12.0)),
        ("bar-t", (7.5, 12.0), (8.5, 12.0)),
        ("bar-r", (8.5, 12.0), (8.5, -2.0)),
        ("bar-b", (8.5, -2.0), (7.5, -2.0)),
    ]);
    let report = json!({
        "coordinate_units": "mm",
        "violations": [
            {
                "type": "invalid_outline",
                "description": "Board outline is malformed (self-intersecting)",
                "items": [
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": 0.0, "y": 0.0}, "uuid": "outer-a0"},
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": 7.5, "y": -2.0}, "uuid": "bar-l"}
                ]
            },
            {
                "type": "invalid_outline",
                "description": "Board outline is malformed (self-intersecting)",
                "items": [
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": 3.0, "y": 0.0}, "uuid": "outer-a1"},
                    {"description": "Graphic line on Edge.Cuts", "pos": {"x": 8.5, "y": -2.0}, "uuid": "bar-r"}
                ]
            }
        ]
    });
    let c = synthetic_self_intersection_counts(&report, &board);
    assert_eq!((c.faults, c.resolved, c.unresolved, c.unmatched_items, c.lines, c.arcs), (2, 2, 0, 0, 4, 0));
    assert_eq!((c.same_ring, c.cutout_vs_outer, c.other_rings), (0, 0, 2));
    assert_eq!((c.overlapping_duplicate, c.interior_crossing, c.endpoint_touching, c.other_geometry), (0, 2, 0, 0));
    assert_eq!((c.uuid_matches, c.fallback_matches, c.wrong_uuid, c.ambiguous_fallback), (4, 0, 0, 0));
    assert_eq!(c.simplified_contacts, 2);
    assert_eq!(c.unclassified_contacts, 2);
    assert_eq!(c.unclassified_distances, BTreeMap::from([(OutlineGapBin::Exact, 2)]));

    let frame_board = synthetic_outline_board(&[("u1", (0.0, 0.0), (10.0, 10.0)), ("u2", (10.0, 0.0), (0.0, 10.0))]);
    let frame_report = json!({
        "coordinate_units": "um",
        "violations": [{
            "type": "invalid_outline",
            "description": "Board outline is malformed (self-intersecting)",
            "items": [
                {"description": "Graphic line on Edge.Cuts", "pos": {"x": 0.0, "y": 0.0}},
                {"description": "Graphic line on Edge.Cuts", "pos": {"x": 10000.0, "y": 0.0}}
            ]
        }]
    });
    let frame = synthetic_self_intersection_counts(&frame_report, &frame_board);
    assert_eq!((frame.faults, frame.resolved, frame.fallback_matches, frame.interior_crossing), (1, 1, 2, 1));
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
    let apart = plot::plotted_apart(&cli, &board, Some(&s.project.boards[0]), &plots);
    let copper_apart: Vec<_> = apart.iter().filter(|a| a.what.starts_with("Copper")).collect();
    let missing = copper_apart.iter().filter(|a| a.n == usize::MAX).count();
    let different = copper_apart.iter().filter(|a| a.n > 0 && a.n != usize::MAX).count();
    let pixels: usize = copper_apart.iter().filter(|a| a.n != usize::MAX).map(|a| a.n).sum();
    let want_layers = s.project.boards[0].stack.copper_count();
    let (kicad_copper, kicad_problem) = copper_plots(&plots.join("kicad"), want_layers);
    let (our_copper, our_problem) = copper_plots(&plots.join("ours"), want_layers);
    let expected_keys = raster::copper_keys(want_layers);
    let expected_set: BTreeSet<&str> = expected_keys.iter().map(String::as_str).collect();
    let compared_set: BTreeSet<&str> = copper_apart.iter().map(|a| a.what.as_str()).collect();
    let keys_match = copper_apart.len() == want_layers && compared_set.len() == want_layers && compared_set == expected_set;
    let plots_failed = copper_apart.is_empty() || kicad_problem.is_some() || our_problem.is_some() || !keys_match || !our_copper.iter().any(|(_, l)| !l.objs.is_empty()) || missing != 0 || different != 0;
    std::fs::remove_dir_all(&dir).ok();

    let mut failed = Vec::new();
    if net.failed() {
        failed.push(format!(
            "nets: ours {} groups, KiCad {} groups, only ours {}, only KiCad {}; {}; {}; {}",
            net.groups, net.kicad_groups, net.only_ours, net.only_kicad, net.gap_summary, net.split_causes, net.design_signals
        ));
    }
    if drc_failed {
        failed.push(format!("DRC: violations {violations_by_type:?}, unconnected {unconnected}, parity {parity_by_type:?}; source-linked {source_linked}, export-only {export_only}, unclassified {unclassified}, by type {classified_by_type:?}"));
    }
    if plots_failed {
        let mut why: Vec<String> = Vec::new();
        if copper_apart.is_empty() {
            why.push("no copper layers compared".into());
        }
        if let Some(p) = kicad_problem {
            why.push(format!("KiCad {p}"));
        }
        if let Some(p) = our_problem {
            why.push(format!("ours {p}"));
        }
        if !keys_match {
            why.push(format!("compared keys {compared_set:?}, wanted {expected_set:?}"));
        }
        if !our_copper.iter().any(|(_, l)| !l.objs.is_empty()) {
            why.push("ours has no copper".into());
        }
        if missing != 0 {
            why.push(format!("{missing} missing"));
        }
        if different != 0 {
            why.push(format!("{different} different layers in {pixels} pixels"));
        }
        failed.push(format!("copper: layers {want_layers}, compared {}, KiCad {}, ours {}: {}", copper_apart.len(), kicad_copper.len(), our_copper.len(), why.join("; ")));
    }
    let status = if failed.is_empty() { "PASS" } else { "FAIL" };
    eprintln!(
        "public Altium to KiCad: sheets {sheets}, boards {boards}, tracks {tracks}, nets {input_nets}; pours {}, stale {}, changed {}, warnings {}, shrunk {}; {}; DRC export faults {drc_faults}, unconnected {unconnected}, parity {parity_faults}, source-linked {source_linked}, export-only {export_only}, unclassified {unclassified}; copper layers {} of {want_layers} compared, {pixels} pixels differ, warnings {warnings}: {status}",
        pours.pours,
        pours.stale,
        pours.changed,
        pours.warnings,
        pours.shrunk,
        net.detail(),
        copper_apart.len()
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
    let ExportedKicad { board, root, warnings } = export_public_altium_kicad(&mut s, &dir);
    let net = compare_netlists(&s.project, &cli, &root, &dir.join("board.net"));
    let report = kicad_drc_report(&cli, &board, &dir.join("drc.json"));
    let board_text = std::fs::read_to_string(&board).expect("read the exported KiCad board");
    let native_drc = NativeDrcCounts::from_report(&report);
    let outline_diagnostic = InvalidOutlineDiagnostic::from_report_with_board(&report, &board_text);
    std::fs::remove_dir_all(&dir).ok();

    let summary = format!(
        "public AFC netlist: sheets {sheets}, parts {parts}, nets {input_nets}; pours {}, stale {}, changed {}, repour warnings {}, shrunk {}; native DRC {native_drc}; {outline_diagnostic}; {}; warnings {warnings}",
        pours.pours, pours.stale, pours.changed, pours.warnings, pours.shrunk, net.detail()
    );
    eprintln!("{summary}");
    assert!(!net.failed(), "{summary}");
    assert_eq!(native_drc.invalid_outline, 0, "{summary}");
    assert_eq!(native_drc.malformed_courtyard, 0, "{summary}");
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
