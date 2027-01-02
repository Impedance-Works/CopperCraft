//! Locked copper stays where it is through part drags, pair drags, teardrops and refills.

use coppercraft_engine::Session;
use coppercraft_model::pcb::{Kind, RegionKind};
use serde_json::{Value, json};

use crate::route::{p, session, track};

fn lock(s: &mut Session, ids: &[u64]) {
    let items: Vec<Value> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    s.run("pcb.lock", json!({"items": items})).unwrap();
}

/// A drag of `ids` by `dy`, in nanometres.
fn drag(s: &mut Session, ids: &[u64], dy: i64, mode: &str, pair: bool) -> coppercraft_engine::Result<Value> {
    let items: Vec<Value> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": dy, "mode": mode, "pair": pair}))
}

fn copper(s: &Session) -> Vec<(u64, Kind)> {
    s.project.boards[0].items.iter().map(|i| (i.id.0, i.kind.clone())).collect()
}

fn kind(s: &Session, id: u64) -> Option<Kind> {
    s.project.boards[0].items.iter().find(|i| i.id.0 == id).map(|i| i.kind.clone())
}

#[test]
fn a_part_with_locked_copper_on_its_pad_does_not_drag_it_along() {
    let mut s = session();
    let ids = track(&mut s, 0, &[p(5.0, 10.0), p(10.0, 10.0), p(12.0, 14.0)]);
    let r1 = s.project.boards[0].components[0].id.0;
    lock(&mut s, &ids);
    for mode in ["ignore", "walkaround", "shove"] {
        let (was, at) = (copper(&s), s.project.boards[0].components[0].placement.at);
        let e = drag(&mut s, &[r1], 2_000_000, mode, true).unwrap_err().to_string();
        assert!(e.contains("locked"), "{mode}: {e}");
        assert_eq!((copper(&s), s.project.boards[0].components[0].placement.at), (was, at), "{mode}");
    }
}

#[test]
fn a_part_pushed_towards_locked_copper_leaves_it() {
    let mut s = session();
    let ids = track(&mut s, 1, &[p(2.0, 13.0), p(9.0, 13.0)]);
    lock(&mut s, &ids);
    let r1 = s.project.boards[0].components[0].id.0;
    let was = copper(&s);
    match drag(&mut s, &[r1], 3_000_000, "shove", true) {
        Ok(r) => assert_eq!(r["pushed"], json!(0), "{r}"),
        Err(e) => assert!(e.to_string().contains("locked"), "{e}"),
    }
    assert_eq!(copper(&s), was);
}

#[test]
fn a_drag_of_one_half_of_a_pair_leaves_the_locked_half() {
    for mode in ["ignore", "walkaround", "shove"] {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": ["-20mm", "-20mm"], "b": ["20mm", "20mm"]})).unwrap();
        let mut line = |net: &str, y: &str| s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["-5mm", y], ["5mm", y]], "width": "0.2mm", "net": net})).unwrap()["ids"][0].as_u64().unwrap();
        let (a, b) = (line("USB_P", "0mm"), line("USB_N", "0.4mm"));
        // Unlocked, the other half comes too.
        let was = kind(&s, b);
        drag(&mut s, &[a], -1_000_000, mode, true).unwrap();
        assert_ne!(kind(&s, b), was, "{mode}: not a pair");
        s.run("edit.undo", json!({})).unwrap();

        lock(&mut s, &[b]);
        let before = copper(&s);
        let e = drag(&mut s, &[a], -1_000_000, mode, true).unwrap_err().to_string();
        assert!(e.contains("locked"), "{mode}: {e}");
        assert_eq!(copper(&s), before, "{mode}");
        // Alone it may go, away from the other.
        drag(&mut s, &[a], -1_000_000, mode, false).unwrap();
        assert_eq!(kind(&s, b), was, "{mode}");
    }
}

#[test]
fn teardrops_and_unrouting_leave_a_locked_track() {
    let mut s = session();
    let held = track(&mut s, 0, &[p(5.0, 10.0), p(10.0, 10.0)]);
    let free = track(&mut s, 0, &[p(25.0, 10.0), p(20.0, 10.0)]);
    lock(&mut s, &held);
    let was = kind(&s, held[0]);
    let drops = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Region { kind: RegionKind::Teardrop, .. })).count();
    s.run("pcb.teardrops", json!({"board": 0, "action": "add"})).unwrap();
    assert_eq!((drops(&s), kind(&s, held[0])), (2, was.clone()));
    s.run("pcb.teardrops", json!({"board": 0, "action": "remove"})).unwrap();
    assert_eq!((drops(&s), kind(&s, held[0])), (0, was.clone()));

    s.run("pcb.teardrops", json!({"board": 0, "action": "add"})).unwrap();
    let r = s.run("pcb.route.unroute", json!({"board": 0, "net": "A"})).unwrap();
    assert_eq!(r["left_locked"], json!(1), "{r}");
    assert_eq!((kind(&s, held[0]), kind(&s, free[0]), drops(&s)), (was, None, 1), "{r}");
}

#[test]
fn a_locked_pour_refills_round_a_drag_and_is_not_taken_for_moved() {
    let mut s = session();
    s.refill_pours = true;
    let pour = s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "points": [["1mm", "1mm"], ["29mm", "1mm"], ["29mm", "19mm"], ["1mm", "19mm"]]})).unwrap()["id"].as_u64().unwrap();
    let ids = track(&mut s, 0, &[p(8.0, 5.0), p(15.0, 5.0)]);
    lock(&mut s, &[pour]);
    drag(&mut s, &ids, 1_000_000, "ignore", true).unwrap();
    assert!(s.project.boards[0].is_locked(coppercraft_model::Id(pour)));
}

/// An empty board with a wide outline and no rules of its own.
fn open_board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-50mm", "-50mm"], "b": ["50mm", "50mm"]})).unwrap();
    s
}

fn line(s: &mut Session, net: &str, layer: Value, a: [&str; 2], b: [&str; 2]) -> u64 {
    s.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": [a, b], "width": "0.2mm", "net": net})).unwrap()["ids"][0].as_u64().unwrap()
}

#[test]
fn length_tuning_does_not_rewrite_a_locked_track() {
    let mut s = open_board();
    let t = line(&mut s, "N", json!(0), ["0mm", "0mm"], ["20mm", "0mm"]);
    lock(&mut s, &[t]);
    let was = copper(&s);
    for args in [json!({"board": 0, "net": "N", "target": "25mm"}), json!({"board": 0, "net": "N", "target": "25mm", "item": t})] {
        let e = s.run("pcb.route.tune_length", args.clone()).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains("pcb.unlock"), "{args}: {e}");
        assert_eq!(copper(&s), was, "{args}");
    }
    // Nor does equalizing it with a longer net.
    line(&mut s, "M", json!(0), ["0mm", "20mm"], ["25mm", "20mm"]);
    let was = copper(&s);
    let r = s.run("pcb.tools.equalize_net_lengths", json!({"board": 0, "nets": ["M", "N"]}));
    let said = match r {
        Ok(v) => v.to_string(),
        Err(e) => e.to_string(),
    };
    assert!(said.contains("is locked"), "{said}");
    assert_eq!(copper(&s), was);
}

#[test]
fn a_tuning_pattern_with_locked_copper_is_not_redrawn_or_deleted() {
    let mut s = open_board();
    let t = line(&mut s, "N", json!(0), ["0mm", "0mm"], ["20mm", "0mm"]);
    let r = s.run("pcb.route.tune_length", json!({"board": 0, "net": "N", "target": "25mm", "item": t})).unwrap();
    let pattern = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    let member = s.project.boards[0].tunings[0].members().next().unwrap().0;
    lock(&mut s, &[member]);
    let was = copper(&s);
    for (cmd, args) in [
        ("pcb.tuning.set", json!({"board": 0, "id": pattern, "target": "27mm"})),
        ("pcb.tuning.match_target", json!({"board": 0, "id": pattern})),
        ("pcb.tuning.delete", json!({"board": 0, "id": pattern})),
    ] {
        let e = s.run(cmd, args).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains("pcb.unlock"), "{cmd}: {e}");
        assert_eq!(copper(&s), was, "{cmd}");
    }
}

#[test]
fn deleting_a_tuning_pattern_leaves_a_locked_track_in_line_with_it() {
    let mut s = open_board();
    let a = line(&mut s, "N", json!(0), ["0mm", "0mm"], ["15mm", "0mm"]);
    let b = line(&mut s, "N", json!(0), ["15mm", "0mm"], ["30mm", "0mm"]);
    lock(&mut s, &[b]);
    let was = kind(&s, b);
    let r = s.run("pcb.route.tune_length", json!({"board": 0, "net": "N", "target": "33mm", "item": a})).unwrap();
    let pattern = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    assert_eq!(kind(&s, b), was);
    s.run("pcb.tuning.delete", json!({"board": 0, "id": pattern})).unwrap();
    assert_eq!(kind(&s, b), was, "the locked track was taken into the one put back");
    assert!(s.project.boards[0].is_locked(coppercraft_model::Id(b)));
}

#[test]
fn converting_leaves_locked_tracks_and_arcs() {
    let mut s = open_board();
    let t = line(&mut s, "N", json!(0), ["0mm", "0mm"], ["10mm", "0mm"]);
    let drawn = s.run("pcb.place.drawing_line", json!({"board": 0, "layer": "mechanical1", "points": [["0mm", "5mm"], ["10mm", "5mm"]], "width": "0.2mm"})).unwrap()["ids"][0].as_u64().unwrap();
    let arc = s.run("pcb.place.arc", json!({"board": 0, "layer": 0, "centre": ["0mm", "10mm"], "radius": "2mm", "start": 0, "end": 90, "width": "0.2mm", "net": "N"})).unwrap();
    let arc = arc["ids"][0].as_u64().or_else(|| arc["id"].as_u64()).unwrap();
    lock(&mut s, &[t, drawn, arc]);
    let was = copper(&s);
    for (cmd, id) in [
        ("pcb.tools.convert.convert_selected_tracks_to_lines", t),
        ("pcb.tools.convert.convert_selected_lines_to_tracks", drawn),
        ("pcb.tools.convert.convert_selected_arcs_to_tracks", arc),
    ] {
        let e = s.run(cmd, json!({"board": 0, "items": [id]})).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains("pcb.unlock"), "{cmd}: {e}");
        assert_eq!(copper(&s), was, "{cmd}");
    }
}
