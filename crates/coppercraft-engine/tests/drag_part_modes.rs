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
fn walkaround_sends_a_dragged_parts_track_round_another_net_without_a_fault() {
    let (mut s, r1, obstacle) = board();
    assert_eq!(faults(&s), 0, "the fixture starts clean");
    let before = s.project.clone();
    let other = net_tracks(&s, 1);
    let shown = s.preview("pcb.drag", args(r1, "walkaround")).unwrap();
    let r = s.run("pcb.drag", args(r1, "walkaround")).unwrap();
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
    let (mut s, r1, _) = board();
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
