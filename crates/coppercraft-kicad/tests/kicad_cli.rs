//! A project we write, put through KiCad's own command line tool: the same nets, a design check with
//! nothing of ours in it, the same files when written again and after KiCad saves the board, and
//! Gerbers. Skipped, and said so, where KiCad is not installed.

mod common;
#[path = "common/raster.rs"]
mod raster;

use common::*;
use coppercraft_kicad::compare::{What, compare};
use serde_json::Value;
use std::collections::BTreeSet;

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
