use super::super::BoardCache;
use coppercraft_model::{Id, pcb};
use serde_json::{Value, json};

/// Everything a cache holds that is drawn or picked from is what building from nothing gives.
fn same_as_new(kept: &mut BoardCache, key: &mut u64, b: &pcb::Board, step: &str) {
    *key += 1;
    assert!(kept.update(*key, b), "{step}: nothing was rebuilt");
    let mut new = BoardCache::build(*key, b);
    super::super::gpu::tests::same_as_new(kept, &mut new, b, step);
    assert!(kept.prims == new.prims, "{step}: primitives");
    assert!(kept.tess == new.tess, "{step}: triangles");
    assert!(kept.owners == new.owners, "{step}: owners");
    assert_eq!((&kept.across, kept.load, &kept.layers, &kept.edges), (&new.across, new.load, &new.layers, &new.edges), "{step}");
    assert!(kept.shape == new.shape, "{step}: board shape");
    let tree = |c: &BoardCache| {
        let mut all: Vec<_> = c.tree.iter().map(|e| (e.data, e.geom().lower(), e.geom().upper())).collect();
        all.sort_unstable();
        all
    };
    assert_eq!(tree(kept), tree(&new), "{step}: tree");
    assert!(kept.free.borrow().is_empty(), "{step}: places for names");
}

/// Where the points of each pour's triangles are, to tell kept ones from new ones.
fn pours(c: &BoardCache) -> Vec<(Id, *const super::super::Point)> {
    let drawn = c.prims.iter().zip(&c.tess).zip(&c.owners);
    let pours = drawn.filter(|((p, _), _)| matches!(p.1, pcb::Kind::Pour(_)));
    pours.map(|((_, t), o)| (Id(o.0), t.as_ref().map_or(std::ptr::null(), |t| t.pts.as_ptr()))).collect()
}

#[test]
fn a_kept_cache_is_the_one_built_from_nothing() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
    for layer in ["top", "bottom"] {
        s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": layer, "points": [["1mm", "1mm"], ["24mm", "1mm"], ["24mm", "14mm"], ["1mm", "14mm"]]})).unwrap();
    }
    s.run("pcb.place.text", json!({"board": 0, "layer": "top_overlay", "at": ["2mm", "12mm"], "text": "Rev A", "height": "1mm"})).unwrap();
    s.run("pcb.place.arc", json!({"board": 0, "layer": "top_overlay", "centre": ["20mm", "4mm"], "radius": "2mm", "start": 0, "end": 270, "width": "0.2mm"})).unwrap();
    s.run("pcb.place.layer_stack_table", json!({"board": 0, "at": ["30mm", "0mm"]})).unwrap();

    let board = |s: &coppercraft_engine::Session| (*s.project.boards[0]).clone();
    let (mut kept, mut key) = (BoardCache::default(), 0);
    let mut check = |b: &pcb::Board, step: &str| same_as_new(&mut kept, &mut key, b, step);
    check(&board(&s), "start");

    let part = |d: &str| s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap().id;
    let first = |f: fn(&pcb::Kind) -> bool| s.project.boards[0].items.iter().find(|i| f(&i.kind)).unwrap().id;
    let ids = [part("R1"), part("D1"), first(|k| matches!(k, pcb::Kind::Via(_))), first(|k| matches!(k, pcb::Kind::Track { .. })), first(|k| matches!(k, pcb::Kind::Text(_))), first(|k| matches!(k, pcb::Kind::Arc { .. }))];
    let on = |id: Id| json!([{"in": "board", "board": 0, "id": id}]);
    let run = |s: &mut coppercraft_engine::Session, cmd: &str, v: Value| s.run(cmd, v).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    for id in ids {
        for (dx, dy) in [("0.2mm", "0mm"), ("1mm", "1mm"), ("-3mm", "2mm")] {
            let p = s.preview("pcb.drag", json!({"items": on(id), "dx": dx, "dy": dy, "mode": "ignore"})).unwrap();
            check(&p.boards[0], &format!("drag {id:?} by {dx}, {dy}"));
        }
        check(&board(&s), "Esc");
        run(&mut s, "pcb.drag", json!({"items": on(id), "dx": "1mm", "dy": "0.5mm", "mode": "ignore"}));
        check(&board(&s), "dropped");
        s.undo().unwrap();
        check(&board(&s), "undo");
        s.redo().unwrap();
        check(&board(&s), "redo");
    }
    run(&mut s, "pcb.pour.repour", json!({"board": 0}));
    check(&board(&s), "repour");
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["13mm", "7mm"], "bottom": true}));
    check(&board(&s), "a part to the bottom");
    for id in ids {
        run(&mut s, "edit.delete", json!({"items": on(id)}));
        check(&board(&s), "delete");
    }
    s.undo().unwrap();
    check(&board(&s), "undo a delete");
}

/// Edits in no order: whatever was dragged, dropped, left with Esc, deleted, added, routed, undone
/// or redone, what is held for the graphics card is what building from nothing gives.
#[test]
fn edits_at_random_leave_no_old_copper() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
    for layer in ["top", "bottom"] {
        s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": layer, "points": [["1mm", "1mm"], ["24mm", "1mm"], ["24mm", "14mm"], ["1mm", "14mm"]]})).unwrap();
    }
    let board = |s: &coppercraft_engine::Session| (*s.project.boards[0]).clone();
    let (mut kept, mut key, mut last) = (BoardCache::default(), 0, board(&s));
    same_as_new(&mut kept, &mut key, &last, "start");
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut roll = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut seen = [0; 7];
    for step in 0..250 {
        let b = &s.project.boards[0];
        let ids: Vec<Id> = b.items.iter().map(|i| i.id).chain(b.components.iter().map(|c| c.id)).collect();
        let on = json!([{"in": "board", "board": 0, "id": ids[roll(ids.len())]}]);
        let mut mm = |most: usize| format!("{}mm", roll(most * 10) as f64 / 10.0 - if most < 10 { most as f64 / 2.0 } else { 0.0 });
        let (dx, dy, x, y, to_x, to_y) = (mm(6), mm(6), mm(24), mm(14), mm(24), mm(14));
        let layer = ["top", "bottom"][roll(2)];
        let drag = json!({"items": on, "dx": dx, "dy": dy, "mode": "ignore"});
        let what = roll(seen.len());
        // An edit may be refused, such as a move onto itself: the board is then as it was.
        let (done, now) = match what {
            0 => match s.preview("pcb.drag", drag) {
                Ok(p) => (true, (*p.boards[0]).clone()),
                Err(_) => (false, board(&s)),
            },
            _ => {
                let done = match what {
                    1 => s.run("pcb.drag", drag).is_ok(),
                    2 => ids.len() > 12 && s.run("edit.delete", json!({"items": on})).is_ok(),
                    3 => s.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": [[x, y], [to_x, to_y]], "width": "0.2mm"})).is_ok(),
                    4 => s.run("pcb.place.via", json!({"board": 0, "at": [x, y], "net": "GND", "diameter": "0.6mm", "hole": "0.3mm"})).is_ok(),
                    5 => s.undo().is_some(),
                    _ => s.redo().is_some(),
                };
                (done, board(&s))
            }
        };
        seen[what] += usize::from(done);
        if now != last {
            same_as_new(&mut kept, &mut key, &now, &format!("step {step}, edit {what}"));
            last = now;
        }
    }
    assert!(seen.iter().all(|n| *n > 5), "{seen:?}");
}

#[test]
fn a_drag_cuts_no_pour_again() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
    s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "bottom", "points": [["1mm", "1mm"], ["24mm", "1mm"], ["24mm", "14mm"], ["1mm", "14mm"]]})).unwrap();
    let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id;
    let mut cache = BoardCache::build(1, &s.project.boards[0]);
    let before = pours(&cache);
    assert!(!before.is_empty() && before.iter().all(|p| !p.1.is_null()));
    let p = s.preview("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": r1}], "dx": "1mm", "dy": "0mm", "mode": "ignore"})).unwrap();
    assert!(cache.update(2, &p.boards[0]));
    assert_eq!(pours(&cache), before);
}

#[test]
fn a_drag_puts_only_what_moved_into_the_cache() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
    let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().clone();
    let mut cache = BoardCache::build(1, &s.project.boards[0]);
    let p = s.preview("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": r1.id}], "dx": "1mm", "dy": "0mm", "mode": "ignore"})).unwrap();
    let moved = cache.changes(&p.boards[0], super::super::show_special()).expect("a drag keeps every object in its place");
    assert!(!moved.is_empty() && moved.len() < cache.prims.len() / 2, "{} of {}", moved.len(), cache.prims.len());
    assert!(cache.patch(&p.boards[0], super::super::show_special()));
    assert_eq!(cache.changes(&p.boards[0], super::super::show_special()).map(|c| c.len()), Some(0));
    s.run("pcb.place.via", json!({"board": 0, "at": ["2mm", "2mm"], "net": "GND", "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    assert!(!cache.patch(&s.project.boards[0], super::super::show_special()), "a new object shifts the places");
}
