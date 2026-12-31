//! Dragging a part with connected tracks follows the routing conflict mode: Walkaround goes
//! around another net's track, Shove moves it, and Ignore leaves the crossing.

use coppercraft_engine::Session;
use coppercraft_model::geom::{BoardPlacement, Point, mm, pt};
use coppercraft_model::pcb::{self, NetId};
use coppercraft_model::rules::RuleSet;
use serde_json::{Value, json};

fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

/// A one-pad part `des` at `at` on `net`.
fn part(s: &mut Session, des: &str, at: Point, net: u32) -> u64 {
    let (cid, pid) = (s.project.new_id(), s.project.new_id());
    let pad = pcb::Pad {
        name: "1".into(),
        at: pt(0, 0),
        angle: 0.0,
        layer: pcb::Layer::Copper(0),
        shape: pcb::PadShape::Round,
        size: p(0.5, 0.5),
        bottom: None,
        mid: None,
        expansion: Default::default(),
        hole: None,
        net: Some(NetId(net)),
    };
    let footprint = pcb::Footprint {
        name: "PAD".into(),
        description: String::new(),
        items: vec![pcb::Item { id: pid, origin: None, net: Some(NetId(net)), kind: pcb::Kind::Pad(pad) }],
        bodies: vec![],
    };
    let c = pcb::Component {
        part: Default::default(),
        id: cid,
        origin: None,
        designator: des.into(),
        placement: BoardPlacement { at, rotation: 0.0, mirror: false },
        footprint,
        params: vec![],
        unique_id: String::new(),
        locked: false,
    };
    s.project.boards[0].components.push(c.into());
    cid.0
}

fn track(s: &mut Session, net: u32, a: Point, b: Point) -> u64 {
    let id = s.project.new_id();
    s.project.boards[0].items.push(pcb::Item { id, origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b, width: mm(0.25) } }.into());
    id.0
}

/// R1 at (5, 10) on A with its track to R2 at (15, 10), and a short track of B near where R1
/// lands when dragged down 4 mm. The stretched track would cross it.
fn board() -> (Session, u64, u64) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-5mm", "-5mm"], "b": ["25mm", "20mm"]})).unwrap();
    let b = &mut s.project.boards[0];
    b.nets = ["A", "B"].iter().map(|n| pcb::Net { name: (*n).into() }).collect();
    b.rules = RuleSet::starter().rules;
    let r1 = part(&mut s, "R1", p(5.0, 10.0), 0);
    part(&mut s, "R2", p(15.0, 10.0), 0);
    track(&mut s, 0, p(5.0, 10.0), p(15.0, 10.0));
    let obstacle = track(&mut s, 1, p(6.0, 5.8), p(6.0, 6.4));
    (s, r1, obstacle)
}

fn args(r1: u64, mode: &str) -> Value {
    json!({"items": [{"in": "board", "board": 0, "id": r1}], "dx": 0, "dy": "-4mm", "mode": mode})
}

fn faults(s: &Session) -> usize {
    coppercraft_drc::check(&s.project.boards[0]).iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short)).count()
}

fn net_tracks(s: &Session, net: u32) -> Vec<[Point; 2]> {
    let mut tracks: Vec<_> = s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(net))).filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some([a, b]) } else { None }).collect();
    tracks.sort_by_key(|t| (t[0].x, t[0].y, t[1].x, t[1].y));
    tracks
}

#[test]
fn walkaround_and_hug_push_send_a_dragged_parts_track_round_another_net_without_a_fault() {
    for mode in ["walkaround", "hug_push"] {
        goes_round(mode);
    }
}

fn goes_round(mode: &str) {
    let (mut s, r1, obstacle) = board();
    assert_eq!(faults(&s), 0, "the fixture starts clean");
    let before = s.project.clone();
    let other = net_tracks(&s, 1);
    let shown = s.preview("pcb.drag", args(r1, mode)).unwrap();
    let r = s.run("pcb.drag", args(r1, mode)).unwrap();
    assert_eq!(r["moved"], json!(1));
    assert!(shown.boards == s.project.boards, "the preview and the committed drag are the same board");
    assert_eq!(faults(&s), 0, "walkaround left a clearance fault or short");
    assert!(coppercraft_drc::ratsnest(&s.project.boards[0]).is_empty(), "the dragged part's track stays connected");
    assert!(net_tracks(&s, 0).len() > 1, "the track went round in more than one piece");
    assert_eq!(net_tracks(&s, 1), other, "the other net's track stays");
    assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == obstacle && matches!(i.kind, pcb::Kind::Track { .. })));
    s.undo();
    assert_eq!(s.project, before, "one undo step puts the board back");
}

#[test]
fn shove_dragging_a_part_moves_the_other_nets_track_out_of_the_way() {
    let (mut s, r1, obstacle) = board();
    // A push keeps a line's ends, so this one is long, with both ends clear of where R1 and its
    // track end up and its middle in the way.
    s.project.boards[0].items.retain(|i| i.id.0 != obstacle);
    track(&mut s, 1, p(0.0, 7.5), p(11.0, 7.5));
    let before = s.project.clone();
    let other = net_tracks(&s, 1);
    let shown = s.preview("pcb.drag", args(r1, "shove")).unwrap();
    let r = s.run("pcb.drag", args(r1, "shove")).unwrap();
    assert_eq!(r["moved"], json!(1));
    assert!(shown.boards == s.project.boards, "the preview and the committed drag are the same board");
    assert_ne!(net_tracks(&s, 1), other, "the other net's track was not pushed");
    assert_eq!(faults(&s), 0, "shove left a clearance fault or short");
    assert!(coppercraft_drc::ratsnest(&s.project.boards[0]).is_empty(), "the dragged part's track stays connected");
    s.undo();
    assert_eq!(s.project, before, "one undo step puts the board back");
}

#[test]
fn ignore_dragging_a_part_leaves_the_crossing() {
    let (mut s, r1, _) = board();
    let other = net_tracks(&s, 1);
    s.run("pcb.drag", args(r1, "ignore")).unwrap();
    assert!(faults(&s) > 0, "the track crosses the other net");
    assert_eq!(net_tracks(&s, 1), other, "the other net's track stays where it was");
}

#[test]
fn stop_refuses_a_part_drag_naming_what_is_in_the_way_and_changes_nothing() {
    let (mut s, r1, _) = board();
    let before = s.project.clone();
    let e = s.run("pcb.drag", args(r1, "stop")).unwrap_err().to_string();
    assert!(e.contains("blocked by") && e.contains("(B)"), "{e}");
    assert_eq!(s.project, before);
}

/// A wall of B track across the whole board between where R1 lands and R2.
#[test]
fn walkaround_with_no_way_round_leaves_the_track_straight_and_says_so() {
    let (mut s, r1, _) = board();
    track(&mut s, 1, p(9.0, -5.0), p(9.0, 20.0));
    s.project.boards[0].items.retain(|i| !matches!(i.kind, pcb::Kind::Track { a, b, .. } if a.y == mm(10.0) && b.y == mm(10.0)));
    track(&mut s, 0, p(5.0, 10.0), p(8.0, 10.0));
    let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": r1}], "dx": "7mm", "dy": 0, "mode": "walkaround"})).unwrap();
    assert!(r["note"].as_str().is_some_and(|n| n.contains("no way round")), "{r}");
    assert_eq!(r["moved"], json!(1));
}

#[test]
fn walkaround_leaves_a_stretched_track_that_is_clear_as_one_straight_track() {
    let (mut s, r1, obstacle) = board();
    s.project.boards[0].items.retain(|i| i.id.0 != obstacle);
    let r = s.run("pcb.drag", args(r1, "walkaround")).unwrap();
    assert!(r["note"].is_null(), "{r}");
    assert_eq!(net_tracks(&s, 0), [[p(5.0, 6.0), p(15.0, 10.0)]]);
}

/// R1 has a pad on A and one on B, 2 mm apart. Dragged 10 mm down, the two straight tracks to
/// their fixed far ends would cross: one stays straight and the other goes round it.
#[test]
fn walkaround_keeps_two_stretched_tracks_of_a_part_from_crossing() {
    let (mut s, r1, obstacle) = board();
    s.project.boards[0].items.clear();
    s.project.boards[0].components.clear();
    assert!(r1 != obstacle);
    let r1 = part(&mut s, "R1", p(5.0, 8.0), 0);
    let mut two = (*s.project.boards[0].components[0]).clone();
    let mut second = two.footprint.items[0].clone();
    second.id = s.project.new_id();
    second.net = Some(NetId(1));
    if let pcb::Kind::Pad(pad) = &mut second.kind {
        (pad.name, pad.at, pad.net) = ("2".into(), p(2.0, 0.0), Some(NetId(1)));
    }
    two.footprint.items.push(second);
    s.project.boards[0].components[0] = two.into();
    part(&mut s, "R2", p(10.0, 2.0), 0);
    part(&mut s, "R3", p(10.0, 14.0), 1);
    track(&mut s, 0, p(5.0, 8.0), p(10.0, 2.0));
    track(&mut s, 1, p(7.0, 8.0), p(10.0, 14.0));
    assert_eq!(faults(&s), 0, "the fixture starts clean");
    let params = json!({"items": [{"in": "board", "board": 0, "id": r1}], "dx": 0, "dy": "-10mm", "mode": "walkaround"});
    let shown = s.preview("pcb.drag", params.clone()).unwrap();
    let r = s.run("pcb.drag", params).unwrap();
    assert!(r["note"].is_null(), "{r}");
    assert!(shown.boards == s.project.boards, "the preview and the committed drag are the same board");
    assert_eq!(faults(&s), 0, "the two stretched tracks were left crossing or too close");
    assert!(coppercraft_drc::ratsnest(&s.project.boards[0]).is_empty(), "both tracks stay connected");
    let straight = [net_tracks(&s, 0) == [[p(5.0, -2.0), p(10.0, 2.0)]], net_tracks(&s, 1) == [[p(7.0, -2.0), p(10.0, 14.0)]]];
    assert_eq!(straight.iter().filter(|s| **s).count(), 1, "one track stays straight and one goes round: {:?} {:?}", net_tracks(&s, 0), net_tracks(&s, 1));
}

/// More tracks in the way than a preview routes: they show straight, and the drop routes them.
#[test]
fn a_preview_with_many_tracks_to_route_leaves_them_for_the_drop() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-5mm", "-5mm"], "b": ["45mm", "20mm"]})).unwrap();
    let b = &mut s.project.boards[0];
    b.nets = ["A", "B"].iter().map(|n| pcb::Net { name: (*n).into() }).collect();
    b.rules = RuleSet::starter().rules;
    let mut items = vec![];
    for x in [0.0, 8.0, 16.0, 24.0] {
        items.push(json!({"in": "board", "board": 0, "id": part(&mut s, "R", p(x, 10.0), 0)}));
        part(&mut s, "F", p(x + 4.0, 10.0), 0);
        track(&mut s, 0, p(x, 10.0), p(x + 4.0, 10.0));
        track(&mut s, 1, p(x + 1.0, 7.0), p(x + 1.0, 8.6));
    }
    let params = json!({"items": items, "dx": 0, "dy": "-4mm", "mode": "walkaround"});
    let (shown, note) = s.preview_with_result("pcb.drag", params.clone()).unwrap();
    assert!(note["note"].as_str().is_some_and(|n| n.contains("when you drop")), "{note}");
    assert_eq!(shown.boards[0].items.iter().filter(|i| i.net == Some(NetId(0))).count(), 4, "the preview shows them straight");
    let r = s.run("pcb.drag", params).unwrap();
    assert!(r["note"].is_null(), "{r}");
    assert_eq!(faults(&s), 0, "the drop routes them");
}

/// Nine tracks of one part that all run into other copper when it moves, on a board with
/// `filler` other objects.
fn many(filler: usize) -> (Session, u64) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-5mm", "-5mm"], "b": ["40mm", "30mm"]})).unwrap();
    let b = &mut s.project.boards[0];
    b.nets = (0..10).map(|n| pcb::Net { name: format!("N{n}") }).collect();
    b.rules = RuleSet::starter().rules;
    let id = part(&mut s, "J1", p(5.0, 10.0), 0);
    let first = s.project.boards[0].components[0].footprint.items[0].clone();
    for i in 0..9 {
        let x = 2.0 * f64::from(i);
        if i > 0 {
            let mut pad = first.clone();
            pad.id = s.project.new_id();
            pad.net = Some(NetId(i));
            if let pcb::Kind::Pad(d) = &mut pad.kind {
                (d.name, d.at, d.net) = ((i + 1).to_string(), p(x, 0.0), pad.net);
            }
            s.project.boards[0].components[0].footprint.items.push(pad);
        }
        track(&mut s, i, p(5.0 + x, 10.0), p(5.0 + x, 20.0));
        track(&mut s, 9, p(6.5 + x, 14.85), p(6.5 + x, 15.15));
    }
    for _ in 0..filler {
        let id = s.project.new_id();
        let line = pcb::Kind::Track { layer: pcb::Layer::TopOverlay, a: p(0.0, 25.0), b: p(1.0, 25.0), width: mm(0.2) };
        s.project.boards[0].items.push(pcb::Item { id, origin: None, net: None, kind: line }.into());
    }
    (s, id)
}

#[test]
fn a_drop_with_more_tracks_to_route_than_a_big_board_allows_leaves_them_straight_and_says_so() {
    let drag = |id| json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": "3mm", "dy": 0, "mode": "walkaround"});
    let (mut small, id) = many(0);
    let r = small.run("pcb.drag", drag(id)).unwrap();
    assert!(!r["note"].to_string().contains("too many"), "a small board routes them: {r}");
    let (mut big, id) = many(200_000);
    let r = big.run("pcb.drag", drag(id)).unwrap();
    assert!(r["note"].as_str().is_some_and(|n| n.starts_with("9 track(s)") && n.contains("too many")), "{r}");
    assert_eq!(net_tracks(&big, 0), [[p(8.0, 10.0), p(5.0, 20.0)]]);
}
