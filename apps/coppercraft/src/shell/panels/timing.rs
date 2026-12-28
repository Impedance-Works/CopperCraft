//! What a frame of the long-list panels costs on a big design. Run it by hand:
//! `cargo test -p coppercraft long_list_frame_times -- --ignored --nocapture`. With
//! COPPERCRAFT_CORPUS set it also times the Altium projects there; it prints counts and times only.

use crate::shell::{DocKind, Page, Shell};
use coppercraft_model::geom::Point;
use coppercraft_model::{Id, pcb};
use egui::{Rect, pos2, vec2};
use serde_json::json;
use std::time::Instant;

/// A sheet and a board with 1,000 parts, 2,000 nets and 20,000 tracks.
fn big(shell: &mut Shell) {
    let run = |shell: &mut Shell, id: &str, v| shell.session.run(id, v).unwrap();
    run(shell, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R0"}));
    run(shell, "pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R0"}));
    let project = &mut shell.session.project;
    let mut id = 10_000_000;
    let mut next = || {
        id += 1;
        Id(id)
    };
    let sheet = &mut project.sheets[0];
    let part = sheet.items[0].clone();
    for i in 1..1000 {
        let mut p = (*part).clone();
        p.id = next();
        if let coppercraft_model::sch::Kind::Component(c) = &mut p.kind {
            c.designator = format!("R{i}");
            c.placement.at = Point { x: 25_400_000 + (i % 40) * 25_400_000, y: 25_400_000 + (i / 40) * 12_700_000 };
        }
        sheet.items.push(p.into());
    }
    let board = &mut project.boards[0];
    board.nets = (0..2000).map(|i| pcb::Net { name: format!("NET_{i}") }).collect();
    let part = board.components[0].clone();
    for i in 1..1000 {
        let mut c = (*part).clone();
        c.id = next();
        c.designator = format!("R{i}");
        board.components.push(c.into());
    }
    for i in 0..20_000_i64 {
        let a = Point { x: i % 200 * 500_000, y: i / 200 * 500_000 };
        let kind = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b: Point { x: a.x + 400_000, y: a.y }, width: 200_000 };
        board.items.push(pcb::Item { id: next(), origin: None, net: Some(pcb::NetId((i % 2000) as u32)), kind }.into());
    }
}

/// The middle and the 95th percentile of 60 idle frames, in ms.
fn time(shell: &mut Shell, add: fn(&mut Shell, &mut egui::Ui)) -> (f64, f64) {
    let ctx = egui::Context::default();
    let mut took = vec![];
    for i in 0..65 {
        let start = Instant::now();
        let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 900.0)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| add(shell, ui));
        });
        out.textures_delta.clear();
        let shapes = std::mem::take(&mut out.shapes);
        std::hint::black_box(ctx.tessellate(shapes, 1.0));
        if i >= 5 {
            took.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    took.sort_by(f64::total_cmp);
    (took[took.len() / 2], took[took.len() * 95 / 100])
}

fn report(shell: &mut Shell, what: &str) {
    let show = |shell: &mut Shell, kind| shell.active = shell.docs.iter().position(|d| d.kind == kind).unwrap();
    let most = |n: Vec<usize>| n.into_iter().enumerate().max_by_key(|x| x.1).map_or((0, 0), |x| x);
    let p = &shell.session.project;
    let (bi, items) = most(p.boards.iter().map(|b| b.items.len()).collect());
    let (si, on_sheet) = most(p.sheets.iter().map(|s| s.items.len()).collect());
    let b = &p.boards[bi];
    println!("{what}: {} nets, {} parts, {items} board items, {} sheets, {on_sheet} items on the largest", b.nets.len(), b.components.len(), p.sheets.len());
    let print = |name: &str, (mid, high): (f64, f64)| println!("  {name}: {mid:.2} ms, p95 {high:.2} ms");
    show(shell, DocKind::Pcb);
    let at = shell.active;
    shell.docs[at].page = Page::Design(bi);
    print("Navigator, board", time(shell, |s, ui| s.pn_navigator(ui)));
    print("PCB", time(shell, |s, ui| s.pn_pcb(ui)));
    print("PCB List", time(shell, |s, ui| s.pn_pcb_list(ui)));
    print("PCB Filter", time(shell, |s, ui| s.pn_filter(ui)));
    if on_sheet > 0 {
        show(shell, DocKind::Schematic);
        let at = shell.active;
        shell.docs[at].page = Page::Design(si);
        print("Navigator, sheet", time(shell, |s, ui| s.pn_navigator(ui)));
        print("SCH List", time(shell, |s, ui| s.pn_sch_list(ui)));
        print("SCH Filter", time(shell, |s, ui| s.pn_sch_filter(ui)));
    }
}

#[test]
#[ignore = "prints frame times: run it by hand"]
fn long_list_frame_times() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    big(&mut shell);
    report(&mut shell, "made up");
    let mut folders: Vec<_> = std::env::var_os("COPPERCRAFT_CORPUS").map(std::path::PathBuf::from).into_iter().collect();
    let mut found = 0;
    while let Some(dir) = folders.pop() {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("prjpcb")) {
                let mut shell = Shell::new(&ctx, None);
                let ok = shell.session.run("project.import_altium", json!({"path": path})).is_ok();
                if ok && !shell.session.project.boards.is_empty() {
                    found += 1;
                    shell.rebuild_docs();
                    report(&mut shell, &format!("corpus project {found}"));
                }
            }
        }
    }
    println!("{found} corpus projects");
}
