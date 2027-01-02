//! Dragging a length tuning pattern itself: it slides along its own track and never leaves it.

use super::tuning_patterns::{MM, board, faults, joined, line, pad, session, tuned_pair};
use coppercraft_engine::{Sel, Session};
use coppercraft_model::Id;
use coppercraft_model::pcb::Kind;
use serde_json::json;

/// 30 mm of straight track with bumps in the middle that make it 34 mm.
fn placed() -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 30.0, 0.0);
    line(&mut s, "A", (0.0, 0.0), (30.0, 0.0));
    let r = s.run("pcb.route.tune_length", json!({"net": "A", "target": "34mm", "from": ["5mm", 0], "to": ["13mm", 0]})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.undo.clear();
    (s, id)
}

/// The run's two ends along x, and the length of the net.
fn run(s: &Session, id: u64) -> (i64, i64, i64) {
    let b = board(s);
    let t = b.tuning(Id(id)).expect("still a pattern");
    let base = &t.lanes[0].base;
    assert!(base.iter().all(|x| x.a.y == 0 && x.b.y == 0), "the run left its track: {base:?}");
    (base[0].a.x, base[base.len() - 1].b.x, coppercraft_drc::net_length(b, b.net("A").unwrap()))
}

/// Every track off the pattern is still on the line it was routed on.
fn straight_outside(s: &Session, id: u64) {
    let b = board(s);
    let mine: Vec<Id> = b.tuning(Id(id)).unwrap().members().collect();
    for i in b.items.iter().filter(|i| !mine.contains(&i.id)) {
        if let Kind::Track { a, b, .. } = i.kind {
            assert!(a.y == 0 && b.y == 0, "a track off the pattern turned: {a:?} {b:?}");
        }
    }
}

fn check(s: &mut Session, id: u64, from: i64, long: i64, length: i64) {
    let (a, b, now) = run(s, id);
    assert!((a - from).abs() < 10 && (b - a - long).abs() < 10, "run from {a} to {b}, wanted {from} and {long} long");
    assert!((now - length).abs() < 2_000, "length {now}, was {length}");
    straight_outside(s, id);
    joined(board(s), id);
    assert!(faults(s).is_empty(), "{:?}", faults(s));
}

#[test]
fn a_slide_keeps_the_run_the_length_and_the_track_and_stops_at_its_end() {
    let (mut s, id) = placed();
    let (a, b, length) = run(&s, id);
    let long = b - a;
    let was = board(&s).clone();
    s.run("pcb.tuning.set", json!({"id": id, "slide": "2mm"})).unwrap();
    check(&mut s, id, a + 2 * MM, long, length);
    s.run("pcb.tuning.set", json!({"id": id, "slide": "100mm"})).unwrap();
    check(&mut s, id, 30 * MM - long, long, length);
    s.run("pcb.tuning.set", json!({"id": id, "slide": "-100mm"})).unwrap();
    check(&mut s, id, 0, long, length);
    for _ in 0..3 {
        s.run("edit.undo", json!({})).unwrap();
    }
    assert_eq!(board(&s).items, was.items);
}

#[test]
fn moving_only_a_patterns_tracks_slides_it() {
    for cmd in ["edit.move", "pcb.drag"] {
        let (mut s, id) = placed();
        let (a, b, length) = run(&s, id);
        let was = board(&s).clone();
        let items: Vec<Sel> = was.tuning(Id(id)).unwrap().members().map(|m| Sel::Board { board: 0, id: m.0 }).collect();
        s.run(cmd, json!({"items": items, "dx": 0, "dy": "3mm"})).unwrap();
        assert_eq!(board(&s).items, was.items, "{cmd}: sideways moves nothing");
        s.run(cmd, json!({"items": items, "dx": "1mm", "dy": "3mm"})).unwrap();
        check(&mut s, id, a + MM, b - a, length);
    }
}

#[test]
fn a_pattern_moved_with_all_it_joins_moves_whole() {
    let (mut s, id) = placed();
    let b = board(&s);
    let items: Vec<Sel> = b.items.iter().map(|i| i.id).chain(b.components.iter().map(|c| c.id)).map(|i| Sel::Board { board: 0, id: i.0 }).collect();
    s.run("edit.move", json!({"items": items, "dx": 0, "dy": "3mm"})).unwrap();
    let t = board(&s).tuning(Id(id)).expect("still a pattern");
    assert_eq!(t.lanes[0].base[0].a.y, 3 * MM);
}

#[test]
fn both_tracks_of_a_pair_slide_together() {
    let (mut s, id) = tuned_pair();
    let ends = |s: &Session| -> Vec<_> { board(s).tuning(Id(id)).unwrap().lanes.iter().map(|l| (l.base[0].a, l.base[l.base.len() - 1].b)).collect() };
    let lengths = |s: &Session| ["D+", "D-"].map(|n| coppercraft_drc::net_length(board(s), board(s).net(n).unwrap()));
    let (was, length) = (ends(&s), lengths(&s));
    s.run("pcb.tuning.set", json!({"id": id, "slide": "-100mm"})).unwrap();
    let now = ends(&s);
    let shift = [(now[0].0.x - was[0].0.x, now[0].0.y - was[0].0.y), (now[1].0.x - was[1].0.x, now[1].0.y - was[1].0.y)];
    // The tracks run at 3 in 4: a slide along them keeps that slope and is the same for both.
    assert!(shift[0].0 < 0 && (shift[0].0 * 3 - shift[0].1 * 4).abs() < 100, "{shift:?}");
    assert!((shift[0].0 - shift[1].0).abs() < 10 && (shift[0].1 - shift[1].1).abs() < 10, "{shift:?}");
    for (a, b) in length.iter().zip(lengths(&s)) {
        assert!((a - b).abs() < 2_000, "{length:?} {:?}", lengths(&s));
    }
    joined(board(&s), id);
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
}

#[test]
fn a_pattern_over_a_bend_slides_along_both_legs() {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 30.0, 10.0);
    let first = line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
    line(&mut s, "A", (20.0, 0.0), (30.0, 10.0));
    let r = s.run("pcb.route.tune_length", json!({"item": first, "style": "sawtooth", "single_side": true, "target": "40mm", "from": ["12mm", 0], "to": ["26mm", "6mm"], "amplitude": "1mm", "spacing": "0.4mm"})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    let net = |s: &Session| coppercraft_drc::net_length(board(s), board(s).net("A").unwrap());
    let was = net(&s);
    s.run("pcb.tuning.set", json!({"id": id, "slide": "-2mm"})).unwrap();
    let base = &board(&s).tuning(Id(id)).unwrap().lanes[0].base;
    assert!((base[0].a.x - 10 * MM).abs() < 10 && base[0].a.y == 0, "{base:?}");
    assert!(base.iter().all(|x| x.a.y == 0 && x.b.y == 0 || x.b.y == x.b.x - 20 * MM), "left the track: {base:?}");
    assert!((net(&s) - was).abs() < 2_000, "{} was {was}", net(&s));
    joined(board(&s), id);
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
}

#[test]
fn a_slide_keeps_the_length_of_a_pattern_that_fills_its_run() {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 30.0, 0.0);
    line(&mut s, "A", (0.0, 0.0), (30.0, 0.0));
    let r = s.run("pcb.route.tune_length", json!({"net": "A", "target": "34mm", "from": ["5mm", 0], "to": ["13mm", 0]})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    // Another net either side of part of the run: clear of the straight track, in the way of bumps.
    line(&mut s, "B", (5.0, 0.5), (7.5, 0.5));
    line(&mut s, "B", (5.0, -0.5), (7.5, -0.5));
    s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.5mm", "space": "0.3mm", "clip": false})).unwrap();
    let length = |s: &Session| coppercraft_drc::net_length(board(s), board(s).net("A").unwrap());
    let shape = |s: &Session| {
        let t = board(s).tuning(Id(id)).unwrap();
        (t.settings.amplitude, t.settings.space, t.settings.clip, board(s).lane_items(&t.lanes[0]).count())
    };
    let (was, had) = (length(&s), shape(&s));
    s.run("pcb.tuning.set", json!({"id": id, "slide": "12mm"})).unwrap();
    assert_eq!(shape(&s), had, "amplitude, space and bumps");
    let now = length(&s);
    assert!((now - was).abs() < 2_000, "sliding changed the net length from {was} to {now}");
    // The other net's stubs end in the air, which is all that may be wrong.
    let bad: Vec<_> = faults(&mut s).into_iter().filter(|v| v["kind"] != "net_antenna").collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn tracks_moved_with_anything_else_move_exactly_as_asked() {
    let (mut s, id) = placed();
    let other = line(&mut s, "B", (0.0, 10.0), (5.0, 10.0));
    let d = (MM, 3 * MM);
    let was = board(&s).clone();
    let mut items: Vec<Sel> = was.tuning(Id(id)).unwrap().lanes[0].members.iter().map(|i| Sel::Board { board: 0, id: i.0 }).collect();
    items.push(Sel::Board { board: 0, id: other });
    s.run("edit.move", json!({"items": items, "dx": "1mm", "dy": "3mm"})).unwrap();
    let chosen = |i: Id| items.contains(&Sel::Board { board: 0, id: i.0 });
    for old in &was.items {
        let new = board(&s).items.iter().find(|i| i.id == old.id).expect("still there");
        let (dx, dy) = if chosen(old.id) { d } else { (0, 0) };
        match (&old.kind, &new.kind) {
            (Kind::Track { a, b, .. }, Kind::Track { a: p, b: q, .. }) => assert_eq!(((p.x, p.y), (q.x, q.y)), ((a.x + dx, a.y + dy), (b.x + dx, b.y + dy))),
            (Kind::Arc { arc: a, .. }, Kind::Arc { arc: b, .. }) => assert_eq!(((b.centre.x, b.centre.y), b.radius), ((a.centre.x + dx, a.centre.y + dy), a.radius)),
            _ => assert_eq!(old, new),
        }
    }
}

#[test]
fn a_pair_slid_to_where_only_one_half_has_room_keeps_both_lengths() {
    let mut s = session();
    let mut first = 0;
    for (net, y) in [("D+", 0.0), ("D-", -0.4)] {
        pad(&mut s, "a", net, 0.0, y);
        pad(&mut s, "b", net, 40.0, y);
        let id = line(&mut s, net, (0.0, y), (40.0, y));
        first = if first == 0 { id } else { first };
    }
    let r = s.run("pcb.route.tune_length", json!({"item": first, "pair": "D", "target": "44mm", "amplitude": "1mm", "spacing": "0.3mm", "from": ["4mm", 0], "to": ["16mm", 0]})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    // In the way of the outer half's bumps and clear of the inner half's, above and below.
    for y in [1.05, -1.45] {
        line(&mut s, "B", (24.0, y), (36.0, y));
    }
    let lengths = |s: &Session| ["D+", "D-"].map(|n| coppercraft_drc::net_length(board(s), board(s).net(n).unwrap()));
    let was = lengths(&s);
    let moved = s.run("pcb.tuning.set", json!({"id": id, "slide": "20mm"}));
    let now = lengths(&s);
    assert!((0..2).all(|i| (now[i] - was[i]).abs() < 2_000), "{was:?} became {now:?}: {moved:?}");
    let bad: Vec<_> = faults(&mut s).into_iter().filter(|v| v["kind"] != "net_antenna").collect();
    assert!(bad.is_empty(), "{bad:?}");
}
