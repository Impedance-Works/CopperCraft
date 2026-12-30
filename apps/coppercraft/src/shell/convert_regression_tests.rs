//! #1192: Convert through its window keeps native KiCad originals byte-identical, and reopening
//! the `.ccprj` it writes gives back the same nonempty net connectivity and fabrication copper and
//! drill geometry.

use super::From;
use super::tests::{panel_at, panel_click, panel_frame};
use super::super::{Shell, popout::fake};
use coppercraft_engine::Session;
use coppercraft_gerber::read;
use coppercraft_model::pcb;
use egui::{Event, Pos2, Rect, vec2};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn temp(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("cc-convert-regression-{name}-{}-{stamp}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(at).unwrap().flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn kicad_fixture(dir: &Path) -> PathBuf {
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.new", json!({"name": "Convert"}));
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
    let board = &s.project.boards[0];
    assert!(board.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(_)))), "the fixture board has pads");
    assert!(board.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { .. })), "the fixture board has copper tracks");
    assert!(board.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Via(_))), "the fixture board has a copper via");
    std::fs::create_dir_all(dir).unwrap();
    run(&mut s, "export.kicad", json!({"dir": dir, "name": "Convert"}));
    dir.join("Convert.kicad_pro")
}

type NetSignature = BTreeMap<String, (BTreeSet<String>, usize, usize)>;

fn net_signature(s: &Session) -> NetSignature {
    let board = &s.project.boards[0];
    let net_name = |id: Option<pcb::NetId>| id.and_then(|n| board.net_name(n)).unwrap_or_default().to_string();
    let mut out = NetSignature::new();
    for component in &board.components {
        for item in &component.footprint.items {
            if let pcb::Kind::Pad(pad) = &item.kind {
                let net = net_name(pad.net.or(item.net));
                if !net.is_empty() {
                    out.entry(net).or_default().0.insert(format!("{}.{}", component.designator, pad.name));
                }
            }
        }
    }
    for item in &board.items {
        match &item.kind {
            pcb::Kind::Pad(pad) => {
                let net = net_name(pad.net.or(item.net));
                if !net.is_empty() {
                    out.entry(net).or_default().0.insert(format!(".{}", pad.name));
                }
            }
            pcb::Kind::Track { .. } => {
                let net = net_name(item.net);
                if !net.is_empty() {
                    out.entry(net).or_default().1 += 1;
                }
            }
            pcb::Kind::Via(_) => {
                let net = net_name(item.net);
                if !net.is_empty() {
                    out.entry(net).or_default().2 += 1;
                }
            }
            _ => {}
        }
    }
    out
}

fn assert_connectivity(s: &Session, signature: &NetSignature, what: &str) {
    assert!(!signature.is_empty(), "{what}: no nets with pads");
    assert!(signature.values().any(|(pads, _, _)| pads.len() >= 2), "{what}: no net joins two pads: {signature:?}");
    let board = &s.project.boards[0];
    assert!(board.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(_)))), "{what}: no pads");
    assert!(board.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { .. })), "{what}: no copper tracks");
    assert!(board.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Via(_))), "{what}: no vias");
}

fn fab_geometry(s: &mut Session, dir: &Path, what: &str) -> BTreeMap<String, Vec<read::Obj>> {
    let mut out = BTreeMap::new();
    let (mut copper, mut drill) = (0usize, 0usize);
    for (command, sub) in [("export.gerbers", "gerbers"), ("export.nc_drill", "drill")] {
        let folder = dir.join(sub);
        run(s, command, json!({"board": 0, "dir": &folder}));
        let layers = read::read_path(&folder).unwrap_or_else(|e| panic!("{what}: {command}: {e}"));
        for layer in layers {
            let class = match layer.kind {
                read::Kind::Copper => "copper",
                read::Kind::Drill => "drill",
                _ => continue,
            };
            let count = layer.objs.len();
            if class == "copper" { copper += count } else { drill += count };
            let key = format!("{command}:{class}:{:?}:{:?}:{}:{}", layer.side, layer.copper, layer.function, layer.negative);
            assert!(out.insert(key.clone(), layer.objs).is_none(), "{what}: two {key} layers");
        }
    }
    assert!(copper > 0, "{what}: fabrication files have no copper geometry: {:?}", out.keys().collect::<Vec<_>>());
    assert!(drill > 0, "{what}: fabrication files have no drill geometry: {:?}", out.keys().collect::<Vec<_>>());
    out
}

fn frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| shell.convert_window(ui.ctx()));
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect()
}

fn click_convert(ctx: &egui::Context, shell: &mut Shell) {
    assert!(shell.convert.window.as_ref().is_some_and(|w| w.can_convert()), "Convert is enabled: the target folder must be empty");
    let mut seen = frame(ctx, shell, vec![]);
    for _ in 0..8 {
        let next = frame(ctx, shell, vec![]);
        if next == seen {
            break;
        }
        seen = next;
    }
    assert!(!seen.iter().any(|(text, _)| text.contains("folder already has files")), "Convert is not showing a disabled-folder problem: {seen:?}");
    let cancel = seen.iter().find(|(text, _)| text.as_str() == "Cancel").unwrap_or_else(|| panic!("no Cancel button in {seen:?}")).1.center();
    let buttons: Vec<Rect> = seen.iter().filter(|(text, _)| text.as_str() == "Convert").map(|(_, rect)| *rect).filter(|rect| (rect.center().y - cancel.y).abs() < 1.0).collect();
    assert_eq!(buttons.len(), 1, "exactly one Convert button in the footer, not the window title: {seen:?}");
    let at = buttons[0].center();
    frame(ctx, shell, vec![Event::PointerMoved(at)]);
    for events in fake::click(at) {
        frame(ctx, shell, events);
    }
    assert!(shell.job_running(), "clicking Convert started the conversion job");
}

fn finish(ctx: &egui::Context, shell: &mut Shell) {
    let start = Instant::now();
    while shell.job_running() {
        assert!(start.elapsed().as_secs() < 60, "the command never finished");
        ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn convert_ui_keeps_kicad_originals_and_reopened_ccprj_matches_nets_and_fab_geometry() {
    let root = temp("parity");
    let kicad = root.join("kicad");
    let pro = kicad_fixture(&kicad);
    assert!(pro.is_file(), "the generated KiCad project has a .kicad_pro");
    let originals = tree(&kicad);
    assert!(originals.keys().any(|n| n.ends_with(".kicad_pro")), "{:?}", originals.keys().collect::<Vec<_>>());
    assert!(originals.keys().any(|n| n.ends_with(".kicad_pcb")), "{:?}", originals.keys().collect::<Vec<_>>());
    assert!(originals.keys().any(|n| n.ends_with(".kicad_sch")), "{:?}", originals.keys().collect::<Vec<_>>());
    let board_file = originals.keys().find(|n| n.ends_with(".kicad_pcb")).expect("a native KiCad board");
    assert!(String::from_utf8_lossy(&originals[board_file]).contains("(kicad_pcb"), "the fixture board is native KiCad, not a placeholder");

    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.open_reporting(&pro);
    finish(&ctx, &mut shell);
    assert!(shell.session.came_from_kicad(), "the generated KiCad project imported: {:?}", shell.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
    assert_eq!(tree(&kicad), originals, "importing the KiCad project changed the originals");

    let imported_nets = net_signature(&shell.session);
    assert_connectivity(&shell.session, &imported_nets, "imported KiCad project");
    let imported_fab = fab_geometry(&mut shell.session, &root.join("before-fab"), "imported KiCad project");
    assert_eq!(tree(&kicad), originals, "making fabrication files changed the KiCad originals");

    panel_frame(&ctx, &mut shell, vec![]);
    let panel = panel_frame(&ctx, &mut shell, vec![]);
    assert!(panel.iter().any(|(text, _)| text == "KiCad"), "the imported KiCad project shows its format badge: {panel:?}");
    assert!(shell.convert.window.is_none(), "Convert is closed before the badge is clicked");
    let menu = panel_click(&ctx, &mut shell, panel_at(&panel, "KiCad"));
    assert!(menu.iter().any(|(text, _)| text == "Convert to CopperCraft"), "the format badge offers Convert: {menu:?}");
    panel_click(&ctx, &mut shell, panel_at(&menu, "Convert to CopperCraft"));
    let window = shell.convert.window.as_ref().expect("the Convert window opens from the badge");
    assert_eq!(window.from, From::KiCad);
    assert_eq!(window.folder, super::default_folder(&kicad));
    let converted_folder = window.folder.clone();
    assert_eq!(tree(&kicad), originals, "opening the Convert window changed the KiCad originals");
    // Tests normally wait inside run_job_writing. Keep the job observable until finish polls it.
    shell.jobs.wait_not_at_all();
    click_convert(&ctx, &mut shell);
    finish(&ctx, &mut shell);
    assert!(shell.convert.window.is_none(), "the Convert window closed: {:?}", shell.convert.window.as_ref().and_then(|w| w.error.clone()));
    let saved = shell.session.path.clone().expect("Convert opened the saved project");
    assert_eq!(saved.parent(), Some(converted_folder.as_path()));
    assert!(saved.extension().is_some_and(|e| e.eq_ignore_ascii_case("ccprj")) && saved.is_file(), "Convert wrote {}", saved.display());
    assert_eq!(tree(&kicad), originals, "Convert changed the KiCad originals");
    panel_frame(&ctx, &mut shell, vec![]);
    let panel = panel_frame(&ctx, &mut shell, vec![]);
    assert!(!panel.iter().any(|(text, _)| matches!(text.as_str(), "KiCad" | "Altium")), "the format badge disappears after Convert: {panel:?}");
    drop(shell);

    let mut reopened = Shell::new(&ctx, None);
    reopened.open_reporting(&saved);
    finish(&ctx, &mut reopened);
    assert_eq!(reopened.session.path.as_deref(), Some(saved.as_path()), "the .ccprj reopened from disk: {:?}", reopened.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
    panel_frame(&ctx, &mut reopened, vec![]);
    let panel = panel_frame(&ctx, &mut reopened, vec![]);
    assert!(!panel.iter().any(|(text, _)| matches!(text.as_str(), "KiCad" | "Altium")), "a reopened CopperCraft project shows no format badge: {panel:?}");
    assert_eq!(tree(&kicad), originals, "reopening the .ccprj changed the KiCad originals");
    let reopened_nets = net_signature(&reopened.session);
    assert_connectivity(&reopened.session, &reopened_nets, "reopened converted .ccprj");
    assert_eq!(reopened_nets, imported_nets, "net connectivity changed through Convert and reopen");
    let reopened_fab = fab_geometry(&mut reopened.session, &root.join("after-fab"), "reopened converted .ccprj");
    assert_eq!(reopened_fab, imported_fab, "fabrication copper or drill geometry changed through Convert and reopen");
    assert_eq!(tree(&kicad), originals, "making fabrication files from the .ccprj changed the KiCad originals");
    std::fs::remove_dir_all(&root).ok();
}
