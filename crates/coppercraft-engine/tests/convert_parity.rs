//! #1192: Convert keeps the nets, pads and fabrication files of an imported project, and leaves
//! the KiCad or Altium originals untouched.

use coppercraft_engine::Session;
use coppercraft_model::pcb::Kind;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

struct Bench(PathBuf);

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Bench {
    fn new(name: &str) -> Bench {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("cc-convert-parity-{name}-{}-{stamp}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Bench(dir)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn clean(b: &Bench) -> Session {
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(b.at("store"));
    s
}

fn extension_is(path: &Path, ext: &str) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn project_file(dir: &Path, ext: &str) -> PathBuf {
    let found: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file() && extension_is(p, ext)).collect();
    assert_eq!(found.len(), 1, "expected one .{ext} in {}: {found:?}", dir.display());
    found[0].clone()
}

fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(at).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// A small connected board: two resistors joined by SIG, with a via and an outline.
fn source() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.new", json!({"name": "Parity"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for (designator, x) in [("R1", 2000), ("R2", 3000)] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), "2000mil"], "designator": designator, "value": "10k"}));
    }
    for (net, from, to) in [("VIN", 1400, 1800), ("SIG", 2200, 2800), ("GND", 3200, 3600)] {
        run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [[format!("{from}mil"), "2000mil"], [format!("{to}mil"), "2000mil"]]}));
        run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": [format!("{}mil", from + 100), "2000mil"], "text": net}));
    }
    run(&mut s, "pcb.board.add", json!({"name": "Board"}));
    run(&mut s, "pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["30mm", "20mm"]}));
    run(&mut s, "pcb.update_from_schematic", json!({"board": 0}));
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["8mm", "10mm"]}));
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["20mm", "10mm"]}));
    run(&mut s, "pcb.route", json!({"board": 0, "from": "R1.2", "to": "R2.1", "width": "0.25mm", "through": [["15mm", "10mm"]]}));
    run(&mut s, "pcb.place.via", json!({"board": 0, "at": ["15mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "SIG"}));
    s
}

fn net_pads(s: &Session) -> BTreeMap<String, BTreeSet<String>> {
    let b = &s.project.boards[0];
    let net = |id: Option<coppercraft_model::pcb::NetId>| id.and_then(|n| b.nets.get(n.0 as usize)).map(|n| n.name.clone()).unwrap_or_default();
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for c in &b.components {
        for item in &c.footprint.items {
            if let Kind::Pad(p) = &item.kind {
                let name = net(p.net.or(item.net));
                if !name.is_empty() {
                    out.entry(name).or_default().insert(format!("{}.{}", c.designator, p.name));
                }
            }
        }
    }
    for item in &b.items {
        if let Kind::Pad(p) = &item.kind {
            let name = net(p.net.or(item.net));
            if !name.is_empty() {
                out.entry(name).or_default().insert(format!(".{}", p.name));
            }
        }
    }
    out
}

fn assert_connected(s: &Session, what: &str) {
    let b = &s.project.boards[0];
    let pads = b.components.iter().map(|c| c.footprint.items.iter().filter(|i| matches!(&i.kind, Kind::Pad(_))).count()).sum::<usize>()
        + b.items.iter().filter(|i| matches!(&i.kind, Kind::Pad(_))).count();
    let tracks = b.items.iter().filter(|i| matches!(&i.kind, Kind::Track { .. })).count();
    let vias = b.items.iter().filter(|i| matches!(&i.kind, Kind::Via(_))).count();
    assert!(!b.outline.is_empty(), "{what}: no outline");
    assert!(pads > 0, "{what}: no pads");
    assert!(tracks > 0, "{what}: no copper tracks");
    assert!(vias > 0, "{what}: no vias");
    let nets = net_pads(s);
    assert!(!nets.is_empty(), "{what}: no nets with pads");
    assert!(nets.values().any(|p| p.len() >= 2), "{what}: no net joins two pads: {nets:?}");
}

/// Drill files stamp the local date and time they were written (`; DRILL file {CopperCraft} date
/// ...`), the only non-deterministic metadata in the fabrication files. Drop the value of that one
/// line and compare every other byte.
fn normalize_fab(name: &str, text: &str) -> String {
    if !name.ends_with(".drl") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, ending) = if let Some(b) = line.strip_suffix("\r\n") {
            (b, "\r\n")
        } else if let Some(b) = line.strip_suffix('\n') {
            (b, "\n")
        } else {
            (line, "")
        };
        if body.starts_with("; DRILL file {CopperCraft} date ") {
            out.push_str("; DRILL file {CopperCraft} date <written>");
        } else {
            out.push_str(body);
        }
        out.push_str(ending);
    }
    out
}

fn fab_files(s: &mut Session, dir: &Path, command: &str) -> BTreeMap<String, String> {
    std::fs::create_dir_all(dir).unwrap();
    let r = run(s, command, json!({"board": 0, "dir": dir.to_path_buf()}));
    let reported: BTreeSet<String> = r["files"].as_array().unwrap().iter().map(|f| Path::new(f.as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned()).collect();
    let on_disk: BTreeSet<String> = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(reported, on_disk, "{command}: reported and written files differ");
    on_disk.into_iter().map(|name| {
        let text = std::fs::read_to_string(dir.join(&name)).unwrap();
        let normalized = normalize_fab(&name, &text);
        (name, normalized)
    }).collect()
}

fn assert_fab_nonempty(gerbers: &BTreeMap<String, String>, drills: &BTreeMap<String, String>, what: &str) {
    let names: Vec<&str> = gerbers.keys().map(String::as_str).collect();
    assert!(names.iter().any(|n| n.ends_with("-F_Cu.gbr")), "{what}: no top copper Gerber: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("-Edge_Cuts.gbr")), "{what}: no outline Gerber: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("-job.gbrjob")), "{what}: no job file: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("-PTH.drl")), "{what}: no plated drill file: {names:?}");
    let drill_names: Vec<&str> = drills.keys().map(String::as_str).collect();
    assert!(drill_names.iter().any(|n| n.ends_with("-PTH.drl")), "{what}: no plated NC drill file: {drill_names:?}");
    assert!(drills.iter().any(|(n, text)| n.ends_with("-PTH.drl") && text.lines().any(|l| l.starts_with('X') && l.contains('Y'))), "{what}: plated drill file has no holes");
}

#[derive(Clone, Copy)]
enum Format {
    Kicad,
    Altium,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Format::Kicad => "kicad",
            Format::Altium => "altium",
        }
    }

    fn export(self, s: &mut Session, dir: PathBuf) {
        let args = match self {
            Format::Kicad => json!({"dir": dir, "name": "Parity"}),
            Format::Altium => json!({"dir": dir}),
        };
        run(s, match self { Format::Kicad => "export.kicad", Format::Altium => "export.altium" }, args);
    }

    fn import(self, s: &mut Session, path: PathBuf) {
        let command = match self {
            Format::Kicad => "project.import_kicad",
            Format::Altium => "project.import_altium",
        };
        run(s, command, json!({"path": path}));
    }

    fn project_ext(self) -> &'static str {
        match self {
            Format::Kicad => "kicad_pro",
            Format::Altium => "PrjPcb",
        }
    }

    fn came_from(self, s: &Session) -> bool {
        match self {
            Format::Kicad => s.came_from_kicad(),
            Format::Altium => s.came_from_altium(),
        }
    }
}

fn convert_parity(format: Format) {
    let b = Bench::new(format.name());
    let source_dir = b.at("source");
    let mut built = source();
    assert_connected(&built, &format!("{} source", format.name()));
    format.export(&mut built, source_dir.clone());
    let before_tree = tree(&source_dir);
    assert!(!before_tree.is_empty(), "{}: export wrote nothing", format.name());
    let original = project_file(&source_dir, format.project_ext());
    drop(built);

    let mut imported = clean(&b);
    format.import(&mut imported, original);
    assert!(format.came_from(&imported), "{}: import did not record where it came from", format.name());
    assert_eq!(tree(&source_dir), before_tree, "{}: import changed the source tree", format.name());
    assert_connected(&imported, &format!("{} import", format.name()));
    let before_nets = net_pads(&imported);
    assert!(before_nets.values().any(|p| p.len() >= 2), "{}: import has no connected net: {before_nets:?}", format.name());
    let before_gerbers = fab_files(&mut imported, &b.at("before-gerbers"), "export.gerbers");
    let before_drills = fab_files(&mut imported, &b.at("before-drills"), "export.nc_drill");
    assert_fab_nonempty(&before_gerbers, &before_drills, &format!("{} before Convert", format.name()));

    let converted_dir = b.at("source-coppercraft");
    std::fs::create_dir_all(&converted_dir).unwrap();
    assert!(std::fs::read_dir(&converted_dir).unwrap().next().is_none(), "the Convert folder starts empty");
    let saved = run(&mut imported, "project.save_as", json!({"path": converted_dir.clone()}));
    let saved = PathBuf::from(saved["path"].as_str().expect("save_as reports the project file"));
    assert_eq!(saved.parent(), Some(converted_dir.as_path()), "{}: save_as wrote outside the empty sibling folder", format.name());
    assert!(extension_is(&saved, "ccprj") && saved.is_file(), "{}: no .ccprj at {}", format.name(), saved.display());
    assert_eq!(tree(&source_dir), before_tree, "{}: Convert changed the source tree", format.name());
    drop(imported);

    let mut reopened = clean(&b);
    run(&mut reopened, "project.open", json!({"path": saved}));
    assert_eq!(tree(&source_dir), before_tree, "{}: reopening the converted copy changed the source tree", format.name());
    assert_connected(&reopened, &format!("{} reopened", format.name()));
    assert_eq!(net_pads(&reopened), before_nets, "{}: net and pad membership changed through Convert", format.name());
    let after_gerbers = fab_files(&mut reopened, &b.at("after-gerbers"), "export.gerbers");
    let after_drills = fab_files(&mut reopened, &b.at("after-drills"), "export.nc_drill");
    assert_fab_nonempty(&after_gerbers, &after_drills, &format!("{} after Convert", format.name()));
    assert_eq!(after_gerbers, before_gerbers, "{}: Gerber or job files changed through Convert", format.name());
    assert_eq!(after_drills, before_drills, "{}: NC drill files changed through Convert", format.name());
    assert_eq!(tree(&source_dir), before_tree, "{}: making fabrication files changed the source tree", format.name());
}

#[test]
fn convert_parity_kicad() {
    convert_parity(Format::Kicad);
}

#[test]
fn convert_parity_altium() {
    convert_parity(Format::Altium);
}
