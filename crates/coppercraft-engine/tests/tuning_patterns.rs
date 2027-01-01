//! A length tuning pattern after it was placed: one object that can be changed, deleted and
//! turned into tracks.

use coppercraft_engine::{Sel, Session};
use coppercraft_model::pcb::{Board, Kind};
use serde_json::{Value, json};

pub const MM: i64 = 1_000_000;

pub fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s
}

pub fn pad(s: &mut Session, name: &str, net: &str, x: f64, y: f64) {
    s.run("pcb.place.pad", json!({"name": name, "at": [format!("{x}mm"), format!("{y}mm")], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": net})).unwrap();
}

pub fn line(s: &mut Session, net: &str, a: (f64, f64), b: (f64, f64)) -> u64 {
    let p = |p: (f64, f64)| [format!("{}mm", p.0), format!("{}mm", p.1)];
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [p(a), p(b)], "width": "0.2mm", "net": net})).unwrap();
    s.project.boards[0].items.last().unwrap().id.0
}

/// A 20 mm track between two pads, tuned to 26 mm; the track and the pattern.
fn tuned() -> (Session, u64, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 0.0);
    let id = line(&mut s, "A", (0.0, 0.0), (20.0, 0.0));
    let r = s.run("pcb.route.tune_length", json!({"net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "0.4mm"})).unwrap();
    let p = r["tuned"][0]["patterns"].as_array().unwrap();
    assert_eq!(p.len(), 1, "{r}");
    let p = p[0].as_u64().unwrap();
    (s, id, p)
}

/// A pair 0.4 mm apart on a slope, tuned together to 26 mm.
pub fn tuned_pair() -> (Session, u64) {
    let mut s = session();
    let at = |x: f64, y: f64| (0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y);
    let mut first = 0;
    for (net, y) in [("D+", 0.0), ("D-", -0.4)] {
        for (n, x) in [("a", 0.0), ("b", 20.0)] {
            pad(&mut s, n, net, at(x, y).0, at(x, y).1);
        }
        let id = line(&mut s, net, at(0.0, y), at(20.0, y));
        first = if first == 0 { id } else { first };
    }
    s.run("pcb.design.diff_pair.add", json!({"board": 0, "name": "D", "pos": "D+", "neg": "D-"})).ok();
    let r = s.run("pcb.route.tune_length", json!({"item": first, "pair": "D", "target": "26mm", "amplitude": "1mm", "spacing": "0.3mm"})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    (s, id)
}

pub fn board(s: &Session) -> &Board {
    &s.project.boards[0]
}

fn selected(s: &Session) -> Vec<u64> {
    let mut ids: Vec<u64> = s.selection.iter().filter_map(|x| match *x {
        Sel::Board { board: 0, id } => Some(id),
        _ => None,
    }).collect();
    ids.sort_unstable();
    ids
}

/// Errors but for the pair's own rule: these tracks are drawn at a width it does not ask for.
pub fn faults(s: &mut Session) -> Vec<Value> {
    let r = s.run("pcb.drc", json!({"board": 0})).unwrap();
    r["violations"].as_array().unwrap().iter().filter(|v| v["severity"] == "error" && v["kind"] != "diff_pair").cloned().collect()
}

pub fn listed(s: &mut Session) -> Vec<Value> {
    s.run("pcb.tuning.list", json!({})).unwrap()["patterns"].as_array().unwrap().clone()
}

/// The pattern's copper runs end to end without a gap.
pub fn joined(b: &Board, id: u64) {
    let t = b.tuning(coppercraft_model::Id(id)).unwrap();
    for l in &t.lanes {
        let mut at = l.base[0].a;
        for m in &l.members {
            let i = b.items.iter().find(|i| i.id == *m).unwrap();
            let (p, q) = coppercraft_model::tuning::ends(&i.kind).unwrap();
            assert!(p.distance(at).min(q.distance(at)) < 5.0, "gap at {at:?}: {:?}", i.kind);
            at = if p.distance(at) < q.distance(at) { q } else { p };
        }
        assert!(at.distance(l.base.last().unwrap().b) < 5.0);
    }
}

#[test]
fn tuning_makes_a_pattern_that_lists_its_length_and_target() {
    let (mut s, _, id) = tuned();
    let l = listed(&mut s);
    assert_eq!(l.len(), 1);
    assert_eq!((l[0]["id"].as_u64(), l[0]["target"].as_i64(), l[0]["target_from"].as_str()), (Some(id), Some(26 * MM), Some("manual")));
    assert!((l[0]["length"].as_i64().unwrap() - 26 * MM).abs() < 1000, "{l:?}");
    assert_eq!((l[0]["amplitude"].as_i64(), l[0]["space"].as_i64()), (Some(MM), Some(400_000)));
    // The straight track before and after is not the pattern's.
    let t = board(&s).tunings[0].clone();
    assert!(t.members().count() < board(&s).items.iter().filter(|i| matches!(i.kind, Kind::Track { .. } | Kind::Arc { .. })).count());
    joined(board(&s), id);
}

#[test]
fn a_changed_pattern_is_drawn_again_on_target_and_clear() {
    let (mut s, _, id) = tuned();
    s.run("pcb.tuning.set", json!({"id": id, "from": ["2mm", 0], "to": ["18mm", 0]})).unwrap();
    for (corners, miter, arcs) in [("mitered_arcs", 35.0, true), ("rounded", 50.0, true), ("45", 25.0, false), ("square", 50.0, false)] {
        for single in [true, false] {
            let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.8mm", "space": "0.3mm", "corners": corners, "miter": miter, "single_side": single})).unwrap();
            assert!(r["short"].as_i64().unwrap() < 1000, "{corners} {single}: {r}");
            let len = r["pattern"]["length"].as_i64().unwrap();
            assert!((len - 26 * MM).abs() < 1000, "{corners} {single}: {len}");
            joined(board(&s), id);
            assert_eq!(faults(&mut s), Vec::<Value>::new(), "{corners} {single}");
            let t = &board(&s).tunings[0];
            assert_eq!(t.lanes.iter().flat_map(|l| board(&s).lane_items(l)).any(|i| matches!(i.kind, Kind::Arc { .. })), arcs, "{corners}");
        }
    }
    // Asking for what it already is changes nothing.
    let was = board(&s).clone();
    let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.8mm"})).unwrap();
    assert_eq!(r["redrawn"], json!(false));
    assert_eq!(*board(&s), was);
}

#[test]
fn a_pair_pattern_keeps_its_gap_when_drawn_again() {
    let (mut s, id) = tuned_pair();
    assert_eq!(board(&s).tunings[0].lanes.len(), 2);
    s.run("pcb.tuning.set", json!({"id": id, "from": ["1.6mm", "1.2mm"], "to": ["14.4mm", "10.8mm"]})).unwrap();
    for corners in ["mitered_arcs", "rounded", "45"] {
        for single in [true, false] {
            let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.9mm", "space": "0.3mm", "miter": 35, "corners": corners, "single_side": single})).unwrap();
            assert!(r["short"].as_i64().unwrap() < 1000, "{corners} {single}: {r}");
            joined(board(&s), id);
            assert_eq!(faults(&mut s), Vec::<Value>::new(), "{corners} {single}");
            // Arcs of the two nets about one centre are 0.4 mm apart.
            let b = board(&s);
            let arcs = |k: usize| -> Vec<_> { b.lane_items(&b.tunings[0].lanes[k]).filter_map(|i| if let Kind::Arc { arc, .. } = i.kind { Some(arc) } else { None }).collect() };
            for a in arcs(0) {
                let q = arcs(1).into_iter().find(|q| q.centre.distance(a.centre) < 5.0).expect("the partner turns about the same centre");
                assert!(((q.radius - a.radius).abs() - 400_000).abs() < 5, "{} {}", q.radius, a.radius);
            }
        }
    }
}

#[test]
fn a_pattern_moves_and_resizes_along_its_track() {
    let (mut s, _, id) = tuned();
    let r = s.run("pcb.tuning.set", json!({"id": id, "from": ["2mm", 0], "to": ["10mm", 0], "side": "right"})).unwrap();
    let b = &r["pattern"]["bounds"];
    assert!(b[0][0].as_i64().unwrap() >= 19 * MM / 10 && b[1][0].as_i64().unwrap() <= 101 * MM / 10 && b[0][1].as_i64().unwrap() < -MM / 2 && b[1][1].as_i64().unwrap() < MM / 2, "{r}");
    assert!((r["pattern"]["length"].as_i64().unwrap() - 26 * MM).abs() < 1000, "{r}");
    assert_eq!(faults(&mut s), Vec::<Value>::new());
    // Too little room to stay on target is refused with what to do, and changes nothing.
    let was = board(&s).clone();
    let e = s.run("pcb.tuning.set", json!({"id": id, "from": ["2mm", 0], "to": ["4mm", 0]})).unwrap_err().to_string();
    assert!(e.contains("short of the 26.000mm target") && e.contains("amplitude"), "{e}");
    assert_eq!(*board(&s), was);
    // Unless what fits is asked for.
    s.run("pcb.tuning.set", json!({"id": id, "from": ["2mm", 0], "to": ["4mm", 0], "clip": false})).unwrap();
    assert!(listed(&mut s)[0]["short"].as_i64().unwrap() > 0);
    joined(board(&s), id);
    assert_eq!(faults(&mut s), Vec::<Value>::new());
}

#[test]
fn a_redraw_that_cannot_fit_is_refused_and_changes_nothing() {
    let (mut s, _, id) = tuned();
    line(&mut s, "B", (0.0, 0.5), (20.0, 0.5));
    line(&mut s, "B", (0.0, -0.5), (20.0, -0.5));
    let was = board(&s).clone();
    let e = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "1.2mm", "clip": false})).unwrap_err().to_string();
    assert!(e.contains("room"), "{e}");
    assert_eq!(*board(&s), was);
    let e = s.run("pcb.tuning.set", json!({"id": id, "target": "5mm"})).unwrap_err().to_string();
    assert!(e.contains("pcb.tuning.delete"), "{e}");
}

/// Altium gives its patterns a tolerance of 500 mil. That does not make a new target one of ours
/// can miss by millimetres; a tolerance given here does.
#[test]
fn an_imported_pattern_must_reach_a_new_target() {
    let (mut s, _, id) = tuned();
    let t = s.project.boards[0].tunings.first_mut().unwrap();
    t.origin = Some(coppercraft_model::Origin { file: "B.PcbDoc".into(), stream: "SmartUnions".into(), index: 0 });
    // Altium's own tolerance is not read as one (see the import's tests).
    t.settings.tolerance = 0;
    let ask = json!({"id": id, "target": "40mm", "amplitude": "0.5mm"});
    let e = s.run("pcb.tuning.set", ask.clone()).unwrap_err().to_string();
    assert!(e.contains("short of the 40.000mm target"), "{e}");
    let mut near = ask;
    near["tolerance"] = json!("15mm");
    let r = s.run("pcb.tuning.set", near).unwrap();
    assert!(r["short"].as_i64().unwrap() > MM, "{r}");
}

#[test]
fn deleting_a_pattern_brings_the_track_back() {
    let (mut s, track, id) = tuned();
    let was = board(&s).clone();
    s.run("pcb.tuning.set", json!({"id": id, "from": ["3mm", 0], "to": ["15mm", 0], "corners": "45"})).unwrap();
    s.run("pcb.tuning.delete", json!({"id": id})).unwrap();
    let tracks: Vec<_> = board(&s).items.iter().filter(|i| matches!(i.kind, Kind::Track { .. })).collect();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id.0, track);
    assert!(matches!(tracks[0].kind, Kind::Track { a, b, .. } if a.distance(b).round() as i64 == 20 * MM));
    assert!(board(&s).tunings.is_empty());
    assert_eq!(faults(&mut s), Vec::<Value>::new());
    s.undo();
    s.undo();
    assert_eq!(*board(&s), was);
    // Both nets of a pair.
    let (mut s, id) = tuned_pair();
    s.run("pcb.tuning.delete", json!({"id": id})).unwrap();
    assert_eq!(board(&s).items.iter().filter(|i| matches!(i.kind, Kind::Track { .. } | Kind::Arc { .. })).count(), 2);
}

#[test]
fn converting_a_pattern_leaves_the_copper() {
    let (mut s, _, id) = tuned();
    let was = board(&s).items.clone();
    s.run("pcb.tuning.convert", json!({"id": id})).unwrap();
    assert!(board(&s).tunings.is_empty());
    assert_eq!(board(&s).items, was);
}

/// The pattern's copper as `items` of a command.
fn all(s: &Session) -> Vec<Sel> {
    board(s).tunings[0].members().map(|m| Sel::Board { board: 0, id: m.0 }).collect()
}

/// The ids of the pattern's straight tracks, longest first.
fn legs(s: &Session) -> Vec<u64> {
    let b = board(s);
    let mut t: Vec<(f64, u64)> = b.lane_items(&b.tunings[0].lanes[0]).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a.distance(b), i.id.0)) } else { None }).collect();
    t.sort_by(|x, y| y.0.total_cmp(&x.0));
    t.into_iter().map(|x| x.1).collect()
}

/// The board's pattern is gone, `result` says so, and undo brings it back.
fn broke(s: &mut Session, was: &Board, result: &Value) {
    assert!(board(s).tunings.is_empty());
    assert!(result["tuning_patterns"][0].as_str().unwrap().contains("plain tracks"), "{result}");
    s.undo();
    assert_eq!(board(s), was);
}

#[test]
fn a_pattern_moved_whole_stays_one() {
    let (mut s, _, id) = tuned();
    let was = board(&s).tunings[0].lanes[0].base[0].a;
    // With the pads it joins: its tracks alone only slide along their track.
    let items: Vec<Sel> = board(&s).items.iter().map(|i| Sel::Board { board: 0, id: i.id.0 }).collect();
    let r = s.run("edit.move", json!({"items": items, "dx": 0, "dy": "2mm"})).unwrap();
    assert!(r["tuning_patterns"].is_null(), "{r}");
    assert_eq!(board(&s).tunings[0].lanes[0].base[0].a.y, was.y + 2 * MM);
    joined(board(&s), id);
}

#[test]
fn a_track_moved_cut_or_deleted_by_hand_breaks_the_pattern_up() {
    let (mut s, ..) = tuned();
    let was = board(&s).clone();
    let leg = legs(&s)[0];
    let one = json!([{"in": "board", "board": 0, "id": leg}]);
    let others = |b: &Board| -> Vec<_> { b.items.iter().filter(|i| i.id.0 != leg).cloned().collect() };

    // Alone it cannot be pulled off its track.
    s.run("edit.move", json!({"items": one, "dx": 0, "dy": "0.1mm"})).unwrap();
    assert_eq!(board(&s), &was);
    // Moved with something that is not its own, it is.
    let pad = was.items.iter().find(|i| matches!(i.kind, Kind::Pad { .. })).unwrap().id.0;
    let two = json!([{"in": "board", "board": 0, "id": leg}, {"in": "board", "board": 0, "id": pad}]);
    let r = s.run("edit.move", json!({"items": two, "dx": 0, "dy": "0.1mm"})).unwrap();
    broke(&mut s, &was, &r);

    let r = s.run("edit.delete", json!({"items": one})).unwrap();
    assert_eq!(board(&s).items, others(&was), "no straight track comes back");
    broke(&mut s, &was, &r);

    let mid = was.items.iter().find_map(|i| if let (true, Kind::Track { a, b, .. }) = (i.id.0 == leg, &i.kind) { Some([(a.x + b.x) / 2, (a.y + b.y) / 2]) } else { None }).unwrap();
    let r = s.run("edit.move.break_track", json!({"board": 0, "item": leg, "at": mid})).unwrap();
    broke(&mut s, &was, &r);
}

#[test]
fn a_flip_to_another_layer() {
    let (mut s, _, id) = tuned();
    let was = board(&s).clone();
    let items = all(&s);
    s.run("pcb.items.set", json!({"items": items, "layer": "bottom"})).unwrap();
    assert_eq!(board(&s).tunings.len(), 1);
    joined(board(&s), id);
    s.undo();
    let r = s.run("pcb.items.set", json!({"items": [items[1]], "layer": "bottom"})).unwrap();
    broke(&mut s, &was, &r);
}

#[test]
fn copied_bumps_are_plain_tracks() {
    let (mut s, ..) = tuned();
    let was = board(&s).tunings.clone();
    let items = all(&s);
    let n = board(&s).items.len();
    s.run("edit.duplicate", json!({"items": items, "offset": ["0mm", "5mm"]})).unwrap();
    assert_eq!(board(&s).items.len(), n + items.len());
    assert_eq!(board(&s).tunings, was);
}

#[test]
fn a_new_route_that_replaces_the_bumps_ends_the_pattern() {
    let (mut s, ..) = tuned();
    let was = board(&s).clone();
    let r = s.run("pcb.route.interactive", json!({"from": ["0mm", "0mm"], "to_points": [["2mm", "-3mm"], ["18mm", "-3mm"], ["20mm", "0mm"]], "layer": 0})).unwrap();
    assert!(!r["replaced"].as_array().unwrap().is_empty(), "{r}");
    assert!(board(&s).tunings.is_empty());
    s.undo();
    assert_eq!(*board(&s), was);
    // Both ways kept, then the loop taken out by hand.
    let r = s.run("pcb.route.interactive", json!({"from": ["0mm", "0mm"], "to_points": [["2mm", "-3mm"], ["18mm", "-3mm"], ["20mm", "0mm"]], "layer": 0, "remove_loops": false})).unwrap();
    assert!(r["tuning_patterns"].is_null(), "{r}");
    assert_eq!(board(&s).tunings, was.tunings);
    s.run("pcb.route.remove_loops", json!({"board": 0})).unwrap();
    // The bumps are the longer way, so they are what goes.
    let b = board(&s);
    assert!(b.tunings.is_empty());
    assert!(was.tunings[0].members().all(|m| b.items.iter().all(|i| i.id != m)));
}

#[test]
fn matching_a_net_and_equalizing_make_patterns() {
    let mut s = session();
    for (net, y, len) in [("A", 0.0, 20.0), ("B", 5.0, 24.0)] {
        pad(&mut s, "a", net, 0.0, y);
        pad(&mut s, "b", net, len, y);
        line(&mut s, net, (0.0, y), (len, y));
    }
    s.run("pcb.tools.equalize_net_lengths", json!({"nets": ["A", "B"]})).unwrap();
    let l = listed(&mut s);
    assert!(!l.is_empty() && l.iter().all(|p| p["short"] == json!(0) || p["short"].as_i64().unwrap() < 1000), "{l:?}");
    // One net as long as another, by name.
    let (mut s, _, id) = tuned();
    pad(&mut s, "a", "B", 0.0, 5.0);
    pad(&mut s, "b", "B", 23.0, 5.0);
    line(&mut s, "B", (0.0, 5.0), (23.0, 5.0));
    let r = s.run("pcb.tuning.set", json!({"id": id, "match_to": "B"})).unwrap();
    let p = &r["pattern"];
    assert_eq!((&p["target"], &p["target_from"]), (&json!(23 * MM), &json!("net")), "{p}");
    assert!((p["length"].as_i64().unwrap() - 23 * MM).abs() <= 1000, "{p}");
    assert_eq!(faults(&mut s), Vec::<Value>::new());
}

#[test]
fn tuning_set_refuses_contradictory_target_from_arguments() {
    let (mut s, _, id) = tuned();
    let was = board(&s).clone();
    for (mut ask, want) in [
        (json!({"target": "28mm", "match_to": "B"}), "not both"),
        (json!({"target": "28mm", "target_from": "net"}), "leave out `target`"),
        (json!({"target": "28mm", "target_from": "rules"}), "without `target`"),
        (json!({"target_from": "rules", "match_to": "B"}), "not `match_to`"),
        (json!({"target_from": "manual", "match_to": "B"}), "needs a `target`"),
    ] {
        ask["id"] = json!(id);
        let e = s.run("pcb.tuning.set", ask).unwrap_err().to_string();
        assert!(e.contains(want), "{e}");
        assert_eq!(*board(&s), was);
    }
}

#[test]
fn tuning_again_leaves_a_pattern_alone() {
    let (mut s, _, id) = tuned();
    let was = board(&s).tunings[0].clone();
    let member = was.lanes[0].members[1].0;
    let e = s.run("pcb.route.tune_length", json!({"item": member, "target": "30mm"})).unwrap_err().to_string();
    assert!(e.contains("pcb.tuning.set") && e.contains(&id.to_string()), "{e}");
    s.run("pcb.route.tune_length", json!({"net": "A", "target": "28mm", "amplitude": "0.6mm"})).unwrap();
    assert_eq!(board(&s).tunings[0], was);
    assert_eq!(board(&s).tunings.len(), 2);
    assert_eq!(faults(&mut s), Vec::<Value>::new());
}

#[test]
fn selecting_any_pattern_member_takes_the_whole_pattern() {
    let (mut s, _, id) = tuned();
    let (want, members) = {
        let b = board(&s);
        let t = b.tuning(coppercraft_model::Id(id)).unwrap();
        let mut want: Vec<u64> = t.members().map(|m| m.0).collect();
        want.sort_unstable();
        let mut members = vec![];
        let (mut tracks, mut arcs) = (0, 0);
        for i in &b.items {
            if !t.owns(i.id) {
                continue;
            }
            match &i.kind {
                Kind::Track { .. } => {
                    tracks += 1;
                    members.push(i.id.0);
                }
                Kind::Arc { .. } => {
                    arcs += 1;
                    members.push(i.id.0);
                }
                _ => {}
            }
        }
        assert!(tracks > 0 && arcs > 0, "the pattern has tracks and arcs: {tracks}, {arcs}");
        (want, members)
    };
    for member in members {
        s.run("edit.select", json!({"items": [Sel::Board { board: 0, id: member }]})).unwrap();
        assert_eq!(selected(&s), want, "member {member}");
    }
    // An ordinary track not owned by a pattern selects on its own.
    let plain = line(&mut s, "B", (0.0, 5.0), (10.0, 5.0));
    s.run("edit.select", json!({"items": [Sel::Board { board: 0, id: plain }]})).unwrap();
    assert_eq!(s.selection, vec![Sel::Board { board: 0, id: plain }]);
    s.run("edit.select.toggle_selection", json!({"item": Sel::Board { board: 0, id: plain }})).unwrap();
    assert!(s.selection.is_empty());
}

#[test]
fn selecting_a_pair_pattern_member_takes_both_lanes() {
    let (mut s, id) = tuned_pair();
    let (want, pick) = {
        let b = board(&s);
        let t = b.tuning(coppercraft_model::Id(id)).unwrap();
        assert_eq!(t.lanes.len(), 2);
        let mut want: Vec<u64> = t.members().map(|m| m.0).collect();
        want.sort_unstable();
        let pick: Vec<u64> = t.lanes.iter().map(|l| l.members[0].0).collect();
        (want, pick)
    };
    for member in pick {
        s.run("edit.select", json!({"items": [Sel::Board { board: 0, id: member }]})).unwrap();
        assert_eq!(selected(&s), want, "member {member}");
        s.run("edit.select.toggle_selection", json!({"item": Sel::Board { board: 0, id: member }})).unwrap();
        assert!(s.selection.is_empty(), "toggling off {member}");
        s.run("edit.select.toggle_selection", json!({"item": Sel::Board { board: 0, id: member }})).unwrap();
        assert_eq!(selected(&s), want, "toggling on {member}");
    }
}
