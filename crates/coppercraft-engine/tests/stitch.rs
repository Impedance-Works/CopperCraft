//! Tools > Teardrops and Tools > Via Stitching/Shielding on examples/usb-4layer: the new copper
//! is in the Gerbers and DRC stays clean.

use coppercraft_engine::{Sel, Session};
use serde_json::{Value, json};

fn board() -> Session {
    let script: Value = serde_json::from_str(include_str!("../../../examples/usb-4layer/design.json")).unwrap();
    let steps = script.as_array().unwrap();
    let at = steps.iter().position(|c| c["command"] == "project.save").unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps[..at].to_vec())).unwrap();
    s
}

fn drc_clean(s: &mut Session) {
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert_eq!(drc["violations"].as_array().map(|v| v.len()), Some(0), "{drc:#}");
}

/// Regions (G36 blocks) on the top copper Gerber.
fn top_regions(s: &Session) -> usize {
    let files = coppercraft_gerber::render(&s.project.boards[0], &Default::default());
    let (_, top) = files.iter().find(|(n, _)| n.ends_with("F_Cu.gbr")).unwrap();
    top.matches("G36").count()
}

#[test]
fn teardrops_are_added_plotted_and_removed() {
    let mut s = board();
    let before = top_regions(&s);
    let r = s.run("pcb.teardrops", json!({"board": 0})).unwrap();
    let added = r["added"].as_u64().unwrap();
    assert!(added >= 6, "{r:#}");
    drc_clean(&mut s);
    assert!(top_regions(&s) > before, "teardrops are not on the top copper Gerber");
    // Running it again replaces them rather than doubling up.
    let again = s.run("pcb.teardrops", json!({"board": 0})).unwrap();
    assert_eq!(again["removed"].as_u64(), Some(added), "{again:#}");
    assert_eq!(again["added"].as_u64(), Some(added), "{again:#}");
    let gone = s.run("pcb.teardrops", json!({"board": 0, "action": "remove"})).unwrap();
    assert_eq!(gone["removed"].as_u64(), Some(added));
    assert_eq!(top_regions(&s), before);
    // Vias only, on one net.
    let v = s.run("pcb.teardrops", json!({"board": 0, "objects": ["vias"], "nets": ["GND"]})).unwrap();
    assert!(v["added"].as_u64().unwrap() > 0 && v["added"].as_u64().unwrap() < added, "{v:#}");
    let e = s.run("pcb.teardrops", json!({"board": 0, "objects": ["pins"]})).unwrap_err().to_string();
    assert!(e.contains("\"vias\""), "{e}");
}

#[test]
fn stitching_and_shielding_vias_keep_drc_clean_and_come_out_again() {
    let mut s = board();
    let vias = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Via(_))).count();
    let n0 = vias(&s);
    let r = s.run("pcb.via_stitch", json!({"board": 0, "net": "GND", "grid": "3mm"})).unwrap();
    let added = r["added"].as_u64().unwrap() as usize;
    assert!(added >= 20, "{r:#}");
    assert_eq!(vias(&s), n0 + added);
    drc_clean(&mut s);
    // A fence of GND vias along the USB pair.
    let p = s.run("pcb.via_shield", json!({"board": 0, "net": "GND", "nets": ["USB_D+", "USB_D-"], "pitch": "1.5mm"})).unwrap();
    assert!(p["added"].as_u64().unwrap() > 0, "{p:#}");
    drc_clean(&mut s);
    let added = added + p["added"].as_u64().unwrap() as usize;
    let gone = s.run("pcb.via_stitch.remove", json!({"board": 0, "net": "GND"})).unwrap();
    assert!(gone["removed"].as_u64().unwrap() as usize >= added, "{gone:#}");
    assert_eq!(vias(&s), n0, "routed vias stay");
    drc_clean(&mut s);
    // Refusals say what to do.
    let e = s.run("pcb.via_stitch", json!({"board": 0, "net": "GND", "grid": "0.3mm"})).unwrap_err().to_string();
    assert!(e.contains("grid larger"), "{e}");
    let e = s.run("pcb.via_stitch", json!({"board": 0, "net": "NOPE"})).unwrap_err().to_string();
    assert!(e.contains("no net NOPE"), "{e}");
}


#[derive(Clone, Copy)]
struct TeardropFixture {
    east: coppercraft_model::Id,
    north: coppercraft_model::Id,
    via: coppercraft_model::Id,
    copper: coppercraft_model::Id,
    east_tear: coppercraft_model::Id,
    north_tear: coppercraft_model::Id,
}

fn has(s: &Session, id: coppercraft_model::Id) -> bool {
    s.project.boards[0].items.iter().any(|i| i.id == id)
}

fn teardrops(s: &Session) -> Vec<coppercraft_model::Id> {
    s.project.boards[0].items.iter().filter_map(|i| match &i.kind {
        coppercraft_model::pcb::Kind::Region { kind: coppercraft_model::pcb::RegionKind::Teardrop, .. } => Some(i.id),
        _ => None,
    }).collect()
}

fn tear_at(s: &Session, horizontal: bool) -> coppercraft_model::Id {
    s.project.boards[0].items.iter().find_map(|i| match &i.kind {
        coppercraft_model::pcb::Kind::Region { kind: coppercraft_model::pcb::RegionKind::Teardrop, polygon, .. } => {
            let b = polygon.bbox();
            ((b.width() > b.height()) == horizontal).then_some(i.id)
        }
        _ => None,
    }).unwrap_or_else(|| panic!("no {} teardrop", if horizontal { "horizontal" } else { "vertical" }))
}

fn track(s: &mut Session, to: &str) -> coppercraft_model::Id {
    let points = if to == "east" { json!([["20mm", "20mm"], ["28mm", "20mm"]]) } else { json!([["20mm", "20mm"], ["20mm", "28mm"]]) };
    let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": points, "width": "0.2mm", "net": "A"})).unwrap();
    coppercraft_model::Id(r["ids"][0].as_u64().unwrap())
}

/// A via with an east track and a north track, each with its teardrop, and a plain copper region
/// elsewhere on the same net.
fn teardrop_fixture() -> (Session, TeardropFixture) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let via = coppercraft_model::Id(s.run("pcb.place.via", json!({"board": 0, "at": ["20mm", "20mm"], "diameter": "1mm", "hole": "0.4mm", "net": "A"})).unwrap()["id"].as_u64().unwrap());
    let east = track(&mut s, "east");
    let north = track(&mut s, "north");
    let copper = coppercraft_model::Id(s.run("pcb.place.region", json!({"board": 0, "kind": "copper", "layer": "top", "net": "A", "points": [["40mm", "40mm"], ["42mm", "40mm"], ["42mm", "42mm"]]})).unwrap()["id"].as_u64().unwrap());
    let r = s.run("pcb.teardrops", json!({"board": 0})).unwrap();
    assert_eq!(r["added"].as_u64(), Some(2), "{r:#}");
    let (east_tear, north_tear) = (tear_at(&s, true), tear_at(&s, false));
    assert_eq!(teardrops(&s).len(), 2);
    (s, TeardropFixture { east, north, via, copper, east_tear, north_tear })
}

#[test]
fn deleting_a_track_takes_only_its_teardrop_and_undo_redo_restores_it() {
    let (mut s, f) = teardrop_fixture();
    let all = teardrops(&s);
    let r = s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": f.east.0}]})).unwrap();
    assert_eq!(r["deleted"].as_u64(), Some(2), "{r:#}");
    assert!(!has(&s, f.east) && !has(&s, f.east_tear));
    assert!(has(&s, f.north) && has(&s, f.north_tear) && has(&s, f.via) && has(&s, f.copper));
    assert_eq!(teardrops(&s), vec![f.north_tear]);
    s.run("edit.undo", json!({})).unwrap();
    assert!(has(&s, f.east) && has(&s, f.east_tear) && has(&s, f.north_tear));
    assert_eq!(teardrops(&s), all);
    s.run("edit.redo", json!({})).unwrap();
    assert!(!has(&s, f.east) && !has(&s, f.east_tear));
    assert!(has(&s, f.north) && has(&s, f.north_tear) && has(&s, f.copper));
}

#[test]
fn deleting_a_track_prunes_its_teardrop_from_the_selection_and_keeps_the_rest() {
    let (mut s, f) = teardrop_fixture();
    s.run("edit.select", json!({"items": [
        {"in": "board", "board": 0, "id": f.east_tear.0},
        {"in": "board", "board": 0, "id": f.copper.0},
        {"in": "board", "board": 0, "id": f.north_tear.0},
    ]})).unwrap();
    let r = s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": f.east.0}]})).unwrap();
    assert_eq!(r["deleted"].as_u64(), Some(2), "{r:#}");
    assert_eq!(s.selection, vec![
        Sel::Board { board: 0, id: f.copper.0 },
        Sel::Board { board: 0, id: f.north_tear.0 },
    ]);
}

#[test]
fn bulk_deleting_tracks_removes_each_teardrop_and_deleting_the_via_removes_its_teardrops() {
    let (mut s, f) = teardrop_fixture();
    let r = s.run("edit.delete", json!({"items": [
        {"in": "board", "board": 0, "id": f.east.0},
        {"in": "board", "board": 0, "id": f.north.0},
    ]})).unwrap();
    assert_eq!(r["deleted"].as_u64(), Some(4), "{r:#}");
    assert!(teardrops(&s).is_empty());
    assert!(has(&s, f.via) && has(&s, f.copper));

    let (mut s, f) = teardrop_fixture();
    let r = s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": f.via.0}]})).unwrap();
    assert_eq!(r["deleted"].as_u64(), Some(3), "{r:#}");
    assert!(!has(&s, f.via) && teardrops(&s).is_empty());
    assert!(has(&s, f.east) && has(&s, f.north) && has(&s, f.copper));
}

#[test]
fn a_refused_delete_leaves_tracks_and_teardrops_untouched() {
    let (mut s, f) = teardrop_fixture();
    let before = s.project.clone();
    let e = s.run("edit.delete", json!({"items": []})).unwrap_err().to_string();
    assert!(e.contains("nothing selected"), "{e}");
    assert_eq!(s.project, before);
    let e = s.run("edit.delete", json!({"items": [
        {"in": "board", "board": 0, "id": f.east.0},
        {"in": "board", "board": 9, "id": 1},
    ]})).unwrap_err().to_string();
    assert!(e.contains("no board 9"), "{e}");
    assert_eq!(s.project, before);
    assert!(has(&s, f.east) && has(&s, f.east_tear) && has(&s, f.north_tear));
}

#[test]
fn a_deleted_track_and_its_teardrop_stay_gone_after_save_and_reopen() {
    let (mut s, f) = teardrop_fixture();
    let dir = std::env::temp_dir().join(format!("coppercraft-teardrop-delete-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tears.ccprj");
    s.run("project.save", json!({"path": &file})).unwrap();
    let mut open = coppercraft_engine::session();
    open.run("project.open", json!({"path": &file})).unwrap();
    assert_eq!(teardrops(&open).len(), 2);
    open.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": f.east.0}]})).unwrap();
    assert!(!has(&open, f.east) && !has(&open, f.east_tear));
    assert!(has(&open, f.north) && has(&open, f.north_tear) && has(&open, f.copper));
    open.run("project.save", json!({"path": &file, "overwrite": true})).unwrap();
    let mut again = coppercraft_engine::session();
    again.run("project.open", json!({"path": &file})).unwrap();
    assert!(!has(&again, f.east) && !has(&again, f.east_tear));
    assert!(has(&again, f.north) && has(&again, f.north_tear) && has(&again, f.copper));
    assert_eq!(teardrops(&again), vec![f.north_tear]);
    let _ = std::fs::remove_dir_all(&dir);
}

fn other_board_with_copper(s: &mut Session) -> (usize, coppercraft_model::Id) {
    let other = s.run("pcb.board.add", json!({"name": "Other"})).unwrap()["board"].as_u64().unwrap() as usize;
    let copper = coppercraft_model::Id(s.run("pcb.place.region", json!({"board": other, "kind": "copper", "layer": "top", "points": [["10mm", "10mm"], ["12mm", "10mm"], ["12mm", "12mm"]]})).unwrap()["id"].as_u64().unwrap());
    (other, copper)
}

#[test]
fn removing_teardrops_prunes_selection_keeps_survivors_other_board_and_undo_redo() {
    let (mut s, f) = teardrop_fixture();
    let (other, other_copper) = other_board_with_copper(&mut s);
    s.run("edit.select", json!({"items": [
        {"in": "board", "board": 0, "id": f.east_tear.0},
        {"in": "board", "board": 0, "id": f.copper.0},
        {"in": "board", "board": 0, "id": f.north_tear.0},
        {"in": "board", "board": other, "id": other_copper.0},
    ]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "action": "remove"})).unwrap();
    assert_eq!(r["removed"].as_u64(), Some(2), "{r:#}");
    assert!(teardrops(&s).is_empty());
    assert!(has(&s, f.copper));
    assert!(s.project.boards[other].items.iter().any(|i| i.id == other_copper));
    let kept = vec![
        Sel::Board { board: 0, id: f.copper.0 },
        Sel::Board { board: other, id: other_copper.0 },
    ];
    assert_eq!(s.selection, kept);
    s.run("edit.undo", json!({})).unwrap();
    let restored = teardrops(&s);
    assert_eq!(restored.len(), 2);
    assert!(restored.contains(&f.east_tear) && restored.contains(&f.north_tear));
    assert_eq!(s.selection, kept);
    s.run("edit.redo", json!({})).unwrap();
    assert!(teardrops(&s).is_empty());
    assert_eq!(s.selection, kept);
}

#[test]
fn replacing_teardrops_prunes_old_selection_keeps_survivors_other_board_and_undo_redo() {
    let (mut s, f) = teardrop_fixture();
    let (other, other_copper) = other_board_with_copper(&mut s);
    s.run("edit.select", json!({"items": [
        {"in": "board", "board": 0, "id": f.east_tear.0},
        {"in": "board", "board": 0, "id": f.copper.0},
        {"in": "board", "board": 0, "id": f.north_tear.0},
        {"in": "board", "board": other, "id": other_copper.0},
    ]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "action": "add"})).unwrap();
    assert_eq!(r["removed"].as_u64(), Some(2), "{r:#}");
    assert_eq!(r["added"].as_u64(), Some(2), "{r:#}");
    let made = teardrops(&s);
    assert_eq!(made.len(), 2);
    assert!(!made.contains(&f.east_tear) && !made.contains(&f.north_tear));
    assert!(s.project.boards[other].items.iter().any(|i| i.id == other_copper));
    let kept = vec![
        Sel::Board { board: 0, id: f.copper.0 },
        Sel::Board { board: other, id: other_copper.0 },
    ];
    assert_eq!(s.selection, kept);
    s.run("edit.undo", json!({})).unwrap();
    let restored = teardrops(&s);
    assert_eq!(restored.len(), 2);
    assert!(restored.contains(&f.east_tear) && restored.contains(&f.north_tear));
    assert_eq!(s.selection, kept);
    s.run("edit.redo", json!({})).unwrap();
    assert_eq!(teardrops(&s), made);
    assert_eq!(s.selection, kept);
}

#[test]
fn dense_teardrops_match_the_expected_set_with_blocked_ones_and_undo_restores_the_board() {
    use coppercraft_model::geom::{Point, mm, pt};
    let (cols, rows) = (20i64, 20i64);
    let mut s = coppercraft_engine::session();
    let (w, h) = (6.5 * cols as f64 + 4.0, 3.0 * rows as f64 + 2.0);
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": [format!("{w}mm"), format!("{h}mm")]})).unwrap();
    for n in 0..20 {
        s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": format!("N{n}")})).unwrap();
    }
    s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": "GND"})).unwrap();
    s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm", "net": "N0"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["1mm", 0]], "width": "0.1mm", "net": "N0"})).unwrap();
    let items: Vec<coppercraft_model::pcb::Item> = s.project.boards[0].items.iter().map(|i| (**i).clone()).collect();
    let (gnd, nets) = {
        let b = &s.project.boards[0];
        (b.net("GND").unwrap(), (0..20).map(|n| b.net(&format!("N{n}")).unwrap()).collect::<Vec<_>>())
    };
    let pad = items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).unwrap().clone();
    let via = items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Via(_))).unwrap().clone();
    let track = items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { .. })).unwrap().clone();
    s.project.boards[0].items.clear();
    let mut g = pad.clone();
    g.id = s.project.new_id();
    g.net = Some(gnd);
    if let coppercraft_model::pcb::Kind::Pad(p) = &mut g.kind {
        p.at = pt(mm(1.5), mm(1.5));
        p.size = pt(mm(0.5), mm(0.5));
        p.net = Some(gnd);
    }
    s.project.boards[0].items.push(g.into());
    let mut expected: Vec<(Point, Point, bool)> = vec![];
    let mut blocked = 0usize;
    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            let (x, y) = (mm(3.0 + 6.5 * c as f64), mm(3.0 + 3.0 * r as f64));
            let net = nets[(idx % 20) as usize];
            for (proto, at) in [(&pad, pt(x, y)), (&via, pt(x + mm(5.0), y))] {
                let mut i = proto.clone();
                i.id = s.project.new_id();
                i.net = Some(net);
                match &mut i.kind {
                    coppercraft_model::pcb::Kind::Pad(p) => { p.at = at; p.net = Some(net) }
                    coppercraft_model::pcb::Kind::Via(v) => v.at = at,
                    _ => {}
                }
                s.project.boards[0].items.push(i.into());
            }
            let mut i = track.clone();
            i.id = s.project.new_id();
            i.net = Some(net);
            if let coppercraft_model::pcb::Kind::Track { a, b, .. } = &mut i.kind {
                a.x = x; a.y = y;
                b.x = x + mm(5.0); b.y = y;
            }
            s.project.boards[0].items.push(i.into());
            let blocked_here = idx % 5 == 0;
            if blocked_here {
                blocked += 1;
                let mut i = pad.clone();
                i.id = s.project.new_id();
                let bnet = nets[((idx + 1) % 20) as usize];
                i.net = Some(bnet);
                if let coppercraft_model::pcb::Kind::Pad(p) = &mut i.kind {
                    p.at = pt(x + mm(1.2), y + mm(0.30));
                    p.size = pt(mm(0.1), mm(0.1));
                    p.net = Some(bnet);
                }
                s.project.boards[0].items.push(i.into());
            }
            expected.push((pt(x, y), pt(x + mm(5.0), y), blocked_here));
        }
    }
    let pts = json!([["0.5mm", "0.5mm"], [format!("{}mm", w - 0.5), "0.5mm"], [format!("{}mm", w - 0.5), format!("{}mm", h - 0.5)], ["0.5mm", format!("{}mm", h - 0.5)]]);
    s.run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "GND", "points": pts})).unwrap();
    let pours = coppercraft_pour::pour_ids(&s.project.boards[0]);
    let cells = (cols * rows) as usize;
    let expected_added = cells * 2 - blocked;
    for refill in [false, true] {
        let mut run = s.clone();
        run.refill_pours = refill;
        let before = run.project.boards[0].clone();
        let out = run.run("pcb.teardrops", json!({"board": 0})).unwrap();
        assert_eq!(out["added"].as_u64(), Some(expected_added as u64), "{out:#}");
        assert_eq!(out["blocked"].as_u64(), Some(blocked as u64), "{out:#}");
        assert_eq!(out["removed"].as_u64(), Some(0), "{out:#}");
        if refill {
            assert_eq!(out["repoured"], json!(pours.iter().map(|i| i.0).collect::<Vec<_>>()), "{out:#}");
        } else {
            assert_eq!(out["repoured"], json!([]), "{out:#}");
            assert_eq!(out["stale_pours"], json!(pours.iter().map(|i| i.0).collect::<Vec<_>>()), "{out:#}");
        }
        let polys: Vec<&coppercraft_model::geom::Polygon> = run.project.boards[0].items.iter().filter_map(|i| match &i.kind {
            coppercraft_model::pcb::Kind::Region { kind: coppercraft_model::pcb::RegionKind::Teardrop, polygon, .. } => Some(polygon),
            _ => None,
        }).collect();
        assert_eq!(polys.len(), expected_added);
        for &(pad_at, via_at, blocked_here) in &expected {
            assert_eq!(polys.iter().filter(|p| p.contains(pad_at)).count(), usize::from(!blocked_here), "pad teardrop at {pad_at:?}");
            assert_eq!(polys.iter().filter(|p| p.contains(via_at)).count(), 1, "via teardrop at {via_at:?}");
        }
        let after = run.project.clone();
        run.run("edit.undo", json!({})).unwrap();
        assert_eq!(run.project.boards[0], before);
        run.run("edit.redo", json!({})).unwrap();
        assert_eq!(run.project, after);
    }
}

#[test]
fn filtering_teardrops_by_object_keeps_the_others() {
    let (mut s, f) = teardrop_fixture();
    let r = s.run("pcb.teardrops", json!({"board": 0, "objects": ["smd"]})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(0), Some(0)), "{r:#}");
    let made = teardrops(&s);
    assert!(made.contains(&f.east_tear) && made.contains(&f.north_tear), "{made:?}");
}

#[test]
fn selected_track_replaces_only_its_teardrop() {
    let (mut s, f) = teardrop_fixture();
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": f.east.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "scope": "selected"})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(1), Some(1)), "{r:#}");
    let made = teardrops(&s);
    assert_eq!(made.len(), 2);
    assert!(made.contains(&f.north_tear) && !made.contains(&f.east_tear), "{made:?}");
}

fn one_track_board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.pad", json!({"board": 0, "at": ["5mm", "5mm"], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": "A"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "5mm"], ["9mm", "5mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    s
}

#[test]
fn teardrop_progress_has_a_real_total_on_every_placing_report() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let mut s = one_track_board();
    let heard = Arc::new(Mutex::new(vec![]));
    let to = heard.clone();
    let sink: progress::Sink = Arc::new(move |step, done, total| {
        to.lock().unwrap().push((step.to_string(), done, total));
        true
    });
    progress::watch(sink, || s.run("pcb.teardrops", json!({"board": 0}))).unwrap();
    let heard = heard.lock().unwrap();
    let placing: Vec<_> = heard.iter().filter(|h| h.0 == "Placing teardrops").map(|h| (h.1, h.2)).collect();
    assert!(!placing.is_empty(), "{heard:?}");
    assert!(placing.iter().all(|&(_, total)| total == 1), "{placing:?}");
}

#[test]
fn cancelling_teardrops_while_the_pours_refill_changes_nothing() {
    use coppercraft_model::progress;
    use std::sync::Arc;
    let mut s = one_track_board();
    s.run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "B", "points": [["1mm", "1mm"], ["11mm", "1mm"], ["11mm", "9mm"], ["1mm", "9mm"]], "settings": {"remove_islands": false}})).unwrap();
    let before = s.project.clone();
    let sink: progress::Sink = Arc::new(|step, _, _| !step.starts_with("Pouring "));
    let e = progress::watch(sink, || s.run("pcb.teardrops", json!({"board": 0}))).unwrap_err().to_string();
    assert!(e.contains("cancelled"), "{e}");
    assert_eq!(s.project, before);
}
