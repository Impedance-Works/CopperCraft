//! Progress, Cancel and edge cases of pcb.teardrops.

use coppercraft_engine::{Sel, Session};
use coppercraft_model::Id;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb;
use serde_json::json;

fn has(s: &Session, id: Id) -> bool {
    s.project.boards[0].items.iter().any(|i| i.id == id)
}

fn teardrops(s: &Session) -> Vec<Id> {
    s.project.boards[0].items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Region { kind: pcb::RegionKind::Teardrop, .. } => Some(i.id),
        _ => None,
    }).collect()
}

fn tear_at(s: &Session, horizontal: bool) -> Id {
    s.project.boards[0].items.iter().find_map(|i| match &i.kind {
        pcb::Kind::Region { kind: pcb::RegionKind::Teardrop, polygon, .. } => {
            let b = polygon.bbox();
            ((b.width() > b.height()) == horizontal).then_some(i.id)
        }
        _ => None,
    }).unwrap_or_else(|| panic!("no {} teardrop", if horizontal { "horizontal" } else { "vertical" }))
}

fn state(s: &Session) -> (bool, u64, usize, usize, Vec<Sel>) {
    (s.dirty, s.edits, s.undo.len(), s.redo.len(), s.selection.clone())
}

/// `n` pads with a track each, far enough apart for every teardrop to fit.
fn many_tracks(n: usize) -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": "A"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["4mm", 0]], "width": "0.2mm", "net": "A"})).unwrap();
    let items: Vec<pcb::Item> = s.project.boards[0].items.iter().map(|i| (**i).clone()).collect();
    let pad = items.iter().find(|i| matches!(i.kind, pcb::Kind::Pad(_))).unwrap().clone();
    let track = items.iter().find(|i| matches!(i.kind, pcb::Kind::Track { .. })).unwrap().clone();
    let net = s.project.boards[0].net("A").unwrap();
    s.project.boards[0].items.clear();
    for k in 0..n {
        let at = pt(mm(5.0 + 6.0 * (k % 8) as f64), mm(5.0 + 4.0 * (k / 8) as f64));
        let mut p = pad.clone();
        p.id = s.project.new_id();
        p.net = Some(net);
        if let pcb::Kind::Pad(pad) = &mut p.kind {
            pad.at = at;
            pad.net = Some(net);
        }
        s.project.boards[0].items.push(p.into());
        let mut t = track.clone();
        t.id = s.project.new_id();
        t.net = Some(net);
        if let pcb::Kind::Track { a, b, .. } = &mut t.kind {
            a.x = at.x;
            a.y = at.y;
            b.x = at.x + mm(4.0);
            b.y = at.y;
        }
        s.project.boards[0].items.push(t.into());
    }
    s
}

#[test]
fn adding_teardrops_reports_each_step_and_can_be_cancelled_anywhere() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let mut s = many_tracks(40);
    s.selection = vec![Sel::Board { board: 0, id: s.project.boards[0].items[0].id.0 }];
    let steps = {
        let mut probe = s.clone();
        let heard = Arc::new(Mutex::new(vec![]));
        let to = heard.clone();
        let sink: progress::Sink = Arc::new(move |step: &str, done, total| {
            to.lock().unwrap().push((step.to_string(), done, total));
            true
        });
        let r = progress::watch(sink, || probe.run("pcb.teardrops", json!({"board": 0}))).unwrap();
        assert_eq!(r["added"].as_u64(), Some(40), "{r:#}");
        let heard = heard.lock().unwrap();
        assert!(heard.iter().any(|h| h.0 == "Finding pads and vias"), "{heard:?}");
        let placing: Vec<(usize, usize)> = heard.iter().filter(|h| h.0 == "Placing teardrops").map(|h| (h.1, h.2)).collect();
        assert!(placing.len() >= 3, "{placing:?}");
        assert!(placing.iter().all(|&(_, total)| total == 40), "{placing:?}");
        assert!(placing.windows(2).all(|w| w[0].0 < w[1].0), "{placing:?}");
        assert_eq!(placing.last(), Some(&(40, 40)), "{placing:?}");
        let checking: Vec<(usize, usize)> = heard.iter().filter(|h| h.0 == "Checking teardrops").map(|h| (h.1, h.2)).collect();
        assert_eq!(checking.first(), Some(&(0, 0)), "{checking:?}");
        assert!(checking.contains(&(0, 40)), "{checking:?}");
        assert_eq!(checking.last(), Some(&(40, 40)), "{checking:?}");
        assert!(heard.iter().any(|h| h.0 == "Checking clearances"), "{heard:?}");
        heard.iter().map(|h| h.0.clone()).collect::<Vec<_>>()
    };
    let before = s.project.clone();
    let before_state = state(&s);
    for n in 0..steps.len() {
        let mut run = s.clone();
        let count = Arc::new(Mutex::new(0usize));
        let stop = count.clone();
        let sink: progress::Sink = Arc::new(move |_, _, _| {
            let mut c = stop.lock().unwrap();
            let go = *c < n;
            *c += 1;
            go
        });
        let e = progress::watch(sink, || run.run("pcb.teardrops", json!({"board": 0}))).unwrap_err().to_string();
        assert!(e.contains("cancelled"), "stopped at report {n} ({:?}): {e}", steps.get(n));
        assert_eq!(run.project, before, "stopped at report {n} ({:?})", steps.get(n));
        assert_eq!(state(&run), before_state, "stopped at report {n} ({:?})", steps.get(n));
    }
}

#[test]
fn cancelling_during_the_repour_changes_nothing() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let mut s = many_tracks(1);
    s.run("pcb.pour.add", json!({"board": 0, "net": "B", "layer": 0, "points": [["1mm", "1mm"], ["11mm", "1mm"], ["11mm", "9mm"], ["1mm", "9mm"]], "settings": {"remove_islands": false}})).unwrap();
    let before = s.project.clone();
    let before_state = state(&s);
    let heard = Arc::new(Mutex::new(vec![]));
    let to = heard.clone();
    let sink: progress::Sink = Arc::new(move |step: &str, _, _| {
        to.lock().unwrap().push(step.to_string());
        !step.starts_with("Pouring ")
    });
    let e = progress::watch(sink, || s.run("pcb.teardrops", json!({"board": 0}))).unwrap_err().to_string();
    assert!(e.contains("cancelled"), "{e}");
    let steps = heard.lock().unwrap().clone();
    assert!(steps.iter().any(|s| s.starts_with("Pouring ")), "{steps:?}");
    assert_eq!(s.project, before);
    assert_eq!(state(&s), before_state);
}

#[test]
fn bad_input_is_refused_and_leaves_the_board_and_history_alone() {
    let mut s = many_tracks(1);
    s.selection = vec![Sel::Board { board: 0, id: s.project.boards[0].items[0].id.0 }];
    let before = s.project.clone();
    let before_state = state(&s);
    for (params, want) in [
        (json!({"board": 0, "action": "replace"}), "action"),
        (json!({"board": 0, "scope": "board"}), "scope"),
        (json!({"board": 0, "objects": ["pins"]}), "pins"),
        (json!({"board": 0, "length": 0.05}), "length"),
        (json!({"board": 0, "width": 5.5}), "width"),
        (json!({"board": 0, "nets": ["NOPE"]}), "NOPE"),
        (json!({"board": 9}), "no board 9"),
    ] {
        let e = s.run("pcb.teardrops", params.clone()).unwrap_err().to_string();
        assert!(e.contains(want), "{params}: {e}");
        assert_eq!(s.project, before, "{params}");
        assert_eq!(state(&s), before_state, "{params}");
    }
    s.selection.clear();
    let empty_selection = state(&s);
    let e = s.run("pcb.teardrops", json!({"board": 0, "scope": "selected"})).unwrap_err().to_string();
    assert!(e.contains("nothing on the board is selected"), "{e}");
    assert_eq!(s.project, before);
    assert_eq!(state(&s), empty_selection);
    // The limits themselves are allowed.
    let r = s.run("pcb.teardrops", json!({"board": 0, "length": 5.0, "width": 0.1})).unwrap();
    assert_eq!(r["added"].as_u64(), Some(1), "{r:#}");
}

#[test]
fn object_filters_replace_only_their_own_teardrops() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.via", json!({"board": 0, "at": ["10mm", "10mm"], "diameter": "1mm", "hole": "0.4mm", "net": "A"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "10mm"], ["18mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "20mm"], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": "A"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "20mm"], ["18mm", "20mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "30mm"], "size": ["1.6mm", "1.6mm"], "hole": "0.6mm", "shape": "rect", "name": "2", "net": "A"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "30mm"], ["18mm", "30mm"]], "width": "0.2mm", "net": "A"})).unwrap();

    let r = s.run("pcb.teardrops", json!({"board": 0, "objects": ["vias"]})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(0), Some(1)), "{r:#}");
    let via_tear = teardrops(&s)[0];
    let r = s.run("pcb.teardrops", json!({"board": 0, "objects": ["smd"]})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(0), Some(1)), "{r:#}");
    assert!(has(&s, via_tear));
    let smd_tear = teardrops(&s).into_iter().find(|id| *id != via_tear).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "objects": ["tht"]})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(0), Some(1)), "{r:#}");
    assert!(has(&s, via_tear) && has(&s, smd_tear));
    let tht_tear = teardrops(&s).into_iter().find(|id| *id != via_tear && *id != smd_tear).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "objects": ["vias"]})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(1), Some(1)), "{r:#}");
    assert!(!has(&s, via_tear) && has(&s, smd_tear) && has(&s, tht_tear));
    assert_eq!(teardrops(&s).len(), 3);
}

fn via_with_two_tracks() -> (Session, Id, Id, Id, Id, Id) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let via = Id(s.run("pcb.place.via", json!({"board": 0, "at": ["20mm", "20mm"], "diameter": "1mm", "hole": "0.4mm", "net": "A"})).unwrap()["id"].as_u64().unwrap());
    let east = Id(s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "20mm"], ["28mm", "20mm"]], "width": "0.2mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap());
    let north = Id(s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "20mm"], ["20mm", "28mm"]], "width": "0.2mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap());
    let r = s.run("pcb.teardrops", json!({"board": 0})).unwrap();
    assert_eq!(r["added"].as_u64(), Some(2), "{r:#}");
    let (east_tear, north_tear) = (tear_at(&s, true), tear_at(&s, false));
    (s, via, east, north, east_tear, north_tear)
}

#[test]
fn selected_scope_replaces_only_the_selected_tracks_teardrops_and_undoes() {
    let (mut s, via, east, north, east_tear, north_tear) = via_with_two_tracks();
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": east.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "scope": "selected"})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(1), Some(1)), "{r:#}");
    assert!(has(&s, via) && has(&s, north) && has(&s, north_tear));
    assert!(!has(&s, east_tear));
    let made = teardrops(&s);
    assert_eq!(made.len(), 2);
    assert!(made.contains(&north_tear));
    s.run("edit.undo", json!({})).unwrap();
    let restored = teardrops(&s);
    assert_eq!(restored.len(), 2);
    assert!(restored.contains(&east_tear) && restored.contains(&north_tear));

    // Selecting the via puts both of its teardrops in scope.
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": via.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "scope": "selected"})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(2), Some(2)), "{r:#}");
    assert_eq!(teardrops(&s).len(), 2);
}

#[test]
fn selected_scope_remove_takes_only_the_selected_tracks_teardrop() {
    let (mut s, via, east, north, east_tear, north_tear) = via_with_two_tracks();
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": east.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "action": "remove", "scope": "selected"})).unwrap();
    assert_eq!(r["removed"].as_u64(), Some(1), "{r:#}");
    assert!(!has(&s, east_tear) && has(&s, north_tear) && has(&s, via) && has(&s, north));
}

#[test]
fn selected_scope_works_on_an_elongated_pad_and_its_track() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let pad = Id(s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["2mm", "0.6mm"], "shape": "rect", "name": "1", "net": "A"})).unwrap()["id"].as_u64().unwrap());
    let track = Id(s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "10mm"], ["18mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap());
    assert_eq!(s.run("pcb.teardrops", json!({"board": 0})).unwrap()["added"].as_u64(), Some(1));
    let first = teardrops(&s)[0];
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": pad.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "scope": "selected"})).unwrap();
    assert_eq!((r["removed"].as_u64(), r["added"].as_u64()), (Some(1), Some(1)), "{r:#}");
    assert!(!has(&s, first));
    assert_eq!(teardrops(&s).len(), 1, "the old teardrop is replaced, not doubled");
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": track.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "action": "remove", "scope": "selected"})).unwrap();
    assert_eq!(r["removed"].as_u64(), Some(1), "{r:#}");
    assert!(teardrops(&s).is_empty());
}

#[test]
fn selecting_a_via_inside_a_pad_takes_its_teardrop() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": "A"})).unwrap();
    let via = Id(s.run("pcb.place.via", json!({"board": 0, "at": ["10mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap()["id"].as_u64().unwrap());
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "10mm"], ["18mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    assert_eq!(s.run("pcb.teardrops", json!({"board": 0})).unwrap()["added"].as_u64(), Some(1));
    let tear = teardrops(&s)[0];
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": via.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "action": "remove", "scope": "selected"})).unwrap();
    assert_eq!(r["removed"].as_u64(), Some(1), "{r:#}");
    assert!(!has(&s, tear));
}

#[test]
fn selecting_a_pad_on_the_other_side_leaves_a_teardrop_alone() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["1mm", "1mm"], "shape": "rect", "name": "1", "net": "A"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "10mm"], ["18mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    assert_eq!(s.run("pcb.teardrops", json!({"board": 0})).unwrap()["added"].as_u64(), Some(1));
    let tear = teardrops(&s)[0];
    let bottom = Id(s.run("pcb.place.pad", json!({"board": 0, "layer": "bottom", "at": ["10mm", "10mm"], "size": ["1mm", "1mm"], "shape": "rect", "name": "2", "net": "B"})).unwrap()["id"].as_u64().unwrap());
    s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": bottom.0}]})).unwrap();
    let r = s.run("pcb.teardrops", json!({"board": 0, "action": "remove", "scope": "selected"})).unwrap();
    assert_eq!(r["removed"].as_u64(), Some(0), "{r:#}");
    assert!(has(&s, tear));
}
