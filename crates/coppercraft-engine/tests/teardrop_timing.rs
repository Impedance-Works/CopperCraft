//! Timing of pcb.teardrops on synthetic dense boards.
//! Run: cargo test --release -p coppercraft-engine --test engine teardrop_timing -- --ignored --nocapture

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb;
use serde_json::json;
use std::time::Instant;

fn board(cols: i64, rows: i64) -> Session {
    let mut s = coppercraft_engine::session();
    let (w, h) = (cols as f64 * 4.0 + 2.0, rows as f64 * 2.0 + 2.0);
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let bi = s.project.boards.len() - 1;
    assert_eq!(bi, 0, "{bi}");
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": [format!("{w}mm"), format!("{h}mm")]})).unwrap();
    for n in 0..20 {
        s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": format!("N{n}")})).unwrap();
    }
    s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": "GND"})).unwrap();
    s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm", "net": "N0"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["1mm", 0]], "width": "0.15mm", "net": "N0"})).unwrap();
    let items: Vec<pcb::Item> = s.project.boards[0].items.iter().map(|i| (**i).clone()).collect();
    let b = &s.project.boards[0];
    let nets: Vec<_> = (0..20).map(|n| b.net(&format!("N{n}")).unwrap()).collect();
    let pad = items.iter().find(|i| matches!(i.kind, pcb::Kind::Pad(_))).unwrap().clone();
    let via = items.iter().find(|i| matches!(i.kind, pcb::Kind::Via(_))).unwrap().clone();
    let track = items.iter().find(|i| matches!(i.kind, pcb::Kind::Track { .. })).unwrap().clone();
    s.project.boards[0].items.clear();
    for r in 0..rows {
        for c in 0..cols {
            let (x, y) = (mm(2.0 + 4.0 * c as f64), mm(2.0 + 2.0 * r as f64));
            let net = nets[((r * cols + c) % 20) as usize];
            for (proto, at) in [(&pad, pt(x, y)), (&via, pt(x + mm(2.5), y))] {
                let mut i = proto.clone();
                i.id = s.project.new_id();
                i.net = Some(net);
                match &mut i.kind {
                    pcb::Kind::Pad(p) => { p.at = at; p.net = Some(net) }
                    pcb::Kind::Via(v) => v.at = at,
                    _ => {}
                }
                s.project.boards[0].items.push(i.into());
            }
            let mut i = track.clone();
            i.id = s.project.new_id();
            i.net = Some(net);
            if let pcb::Kind::Track { a, b, .. } = &mut i.kind {
                a.x = x; a.y = y;
                b.x = x + mm(2.5); b.y = y;
            }
            s.project.boards[0].items.push(i.into());
        }
    }
    let pts = json!([["0.5mm", "0.5mm"], [format!("{}mm", w - 0.5), "0.5mm"], [format!("{}mm", w - 0.5), format!("{}mm", h - 0.5)], ["0.5mm", format!("{}mm", h - 0.5)]]);
    for layer in [0, 1] {
        s.run("pcb.pour.add", json!({"board": 0, "layer": layer, "net": "GND", "points": pts})).unwrap();
    }
    s
}

#[test]
#[ignore = "timing test on dense boards"]
fn timing() {
    for (c, r) in [(15, 20), (30, 40)] {
        let mut s = board(c, r);
        let b = s.project.boards[0].clone();
        let t = Instant::now();
        let made = coppercraft_route::teardrops(&b, &Default::default());
        println!("{} items: candidates {:?} ({} made, {} blocked)", b.items.len(), t.elapsed(), made.drops.len(), made.blocked);
        let mut w = b.clone();
        let t = Instant::now();
        coppercraft_pour::repour_all(&mut w).unwrap();
        println!("repour all {:?}", t.elapsed());
        let t = Instant::now();
        let v = coppercraft_drc::check(&w);
        println!("drc {:?} ({})", t.elapsed(), v.len());
        for refill in [false, true] {
            let mut x = s.clone();
            x.refill_pours = refill;
            let t = Instant::now();
            let out = x.run("pcb.teardrops", json!({})).unwrap();
            println!("command refill={refill} {:?} added {} blocked {}", t.elapsed(), out["added"], out["blocked"]);
        }
        let one = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Via(_))).unwrap().id;
        s.selection = vec![coppercraft_engine::Sel::Board { board: 0, id: one.0 }];
        s.refill_pours = false;
        let t = Instant::now();
        let out = s.run("pcb.teardrops", json!({"board": 0, "scope": "selected"})).unwrap();
        println!("command selected {:?} added {}", t.elapsed(), out["added"]);
    }
}
