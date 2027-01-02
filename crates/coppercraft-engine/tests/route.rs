//! pcb.route and pcb.route.interactive: go around copper, shove other nets, change layer, and
//! leave the board DRC clean.

use coppercraft_engine::Session;
use coppercraft_model::geom::{BoardPlacement, Point, mm, pt};
use coppercraft_model::pcb::{Component, Edge, Footprint, Hole, Item, Kind, Layer, Net, NetId, Pad, PadShape};
use coppercraft_model::rules::RuleSet;
use coppercraft_route::{InteractiveRoute, Options, Start};
use serde_json::{Value, json};

pub fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

/// A one-pad component `des` with pad 1 at `at` on net `net` (a through pad when `through`).
pub fn part(s: &mut Session, des: &str, at: Point, net: u32, size: f64, through: bool) {
    let (cid, pid) = (s.project.new_id(), s.project.new_id());
    let (layer, hole) = if through { (Layer::MultiLayer, Some(Hole { diameter: mm(size / 2.0), slot: None, plated: true })) } else { (Layer::Copper(0), None) };
    let pad = Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer, shape: PadShape::Round, size: p(size, size), bottom: None, mid: None, expansion: Default::default(), hole, net: Some(NetId(net)) };
    let footprint = Footprint { name: "PAD".into(), description: String::new(), items: vec![Item { id: pid, origin: None, net: Some(NetId(net)), kind: Kind::Pad(pad) }], bodies: vec![] };
    let c = Component { part: Default::default(), id: cid, origin: None, designator: des.into(), placement: BoardPlacement { at, rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false };
    s.project.boards[0].components.push(c.into());
}

pub fn track(s: &mut Session, net: u32, pts: &[Point]) -> Vec<u64> {
    pts.windows(2)
        .map(|w| {
            let id = s.project.new_id();
            s.project.boards[0].items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Track { layer: Layer::Copper(0), a: w[0], b: w[1], width: mm(0.25) } }.into());
            id.0
        })
        .collect()
}

/// A 30 x 20 mm two-layer board with starter rules, nets A and B, and A pads R1.1 at (5, 10)
/// and R2.1 at (25, 10).
pub fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let b = &mut s.project.boards[0];
    let c = [p(0.0, 0.0), p(30.0, 0.0), p(30.0, 20.0), p(0.0, 20.0)];
    b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    b.nets = ["A", "B"].iter().map(|n| Net { name: (*n).into() }).collect();
    b.rules = RuleSet::starter().rules;
    part(&mut s, "R1", p(5.0, 10.0), 0, 1.0, false);
    part(&mut s, "R2", p(25.0, 10.0), 0, 1.0, true);
    s
}

fn assert_clean(s: &Session) {
    let v = coppercraft_drc::check(&s.project.boards[0]);
    assert!(v.is_empty(), "DRC: {:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
}

fn tracks(s: &Session) -> Vec<(Point, Point)> {
    s.project.boards[0].items.iter().filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect()
}

#[test]
fn routes_around_a_blocking_pad() {
    let mut s = session();
    part(&mut s, "U1", p(15.0, 10.0), 1, 2.0, false);
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
    assert!(r["ids"].as_array().unwrap().len() >= 3, "{r}");
    for (a, b) in tracks(&s) {
        let d = b - a;
        assert!(d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs(), "{a:?} -> {b:?} is not at 45 degrees");
    }
    // Width came from the Width rule.
    assert!(s.project.boards[0].items.iter().all(|i| !matches!(i.kind, Kind::Track { width, .. } if width != mm(0.25))));
    assert_clean(&s);
}

#[test]
fn routing_a_connection_again_replaces_the_old_way_unless_told_not_to() {
    for on in [false, true] {
        let mut s = session();
        let old = track(&mut s, 0, &[p(5.0, 10.0), p(5.0, 14.0), p(25.0, 14.0), p(25.0, 10.0)]);
        let mut a = json!({"from": "R1.1", "to": "R2.1", "width": "0.25mm"});
        if !on {
            a["remove_loops"] = json!(false);
        }
        let r = s.run("pcb.route", a).unwrap();
        assert_eq!(r["replaced"].as_array().unwrap().len(), if on { old.len() } else { 0 }, "{r}");
        assert_eq!(s.project.boards[0].items.iter().filter(|i| old.contains(&i.id.0)).count(), if on { 0 } else { old.len() });
    }
}

#[test]
fn stop_mode_refuses_naming_the_blocker_and_changes_nothing() {
    let mut s = session();
    part(&mut s, "U1", p(15.0, 10.0), 1, 2.0, false);
    let before = s.project.clone();
    let err = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1", "mode": "stop"})).unwrap_err().to_string();
    assert!(err.contains("Pad U1-1") && err.contains("shove"), "{err}");
    assert_eq!(s.project, before);
}

#[test]
fn shove_moves_one_track_and_stays_clean() {
    let mut s = session();
    part(&mut s, "U2", p(10.0, 13.0), 1, 1.0, false);
    part(&mut s, "U3", p(20.0, 13.0), 1, 1.0, false);
    let line = track(&mut s, 1, &[p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)]);
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1", "mode": "shove"})).unwrap();
    let moved = r["moved"].as_array().unwrap();
    assert_eq!(moved.len(), 1, "{r}");
    let ids: Vec<u64> = moved[0]["ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert!(ids.iter().all(|i| line.contains(i)), "{ids:?} {line:?}");
    // The new A track is one straight segment; the B line went round it.
    assert_eq!(r["tracks"], json!(1), "{r}");
    assert_clean(&s);
    // One undo step puts everything back.
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(tracks(&s).len(), line.len());
}

#[test]
fn interactive_route_through_points_and_a_via() {
    let mut s = session();
    let r = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": [["12mm", "10mm"], "via", "R2.1"], "corner": "45"})).unwrap();
    assert_eq!(r["vias"], json!(1), "{r}");
    assert_eq!(r["reached"], json!(true));
    let b = &s.project.boards[0];
    let bottom = Layer::Copper(b.stack.copper_count() as u8 - 1);
    assert!(b.items.iter().any(|i| matches!(i.kind, Kind::Track { layer, .. } if layer == bottom)), "nothing on the bottom");
    assert_clean(&s);
}

/// "width:" and "via_size:" stops size what comes after them only.
#[test]
fn interactive_route_changes_width_and_via_size_on_the_way() {
    let mut s = session();
    let first = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": [["12mm", "10mm"], "width:0.4mm", "via_size:0.8mm/0.4mm", ["15mm", "10mm"], "via", "R2.1"], "corner": "45"})).unwrap();
    assert_eq!(first["reached"], json!(true), "{first}");
    let b = &s.project.boards[0];
    for i in &b.items {
        match &i.kind {
            Kind::Track { a, b, width, .. } => assert_eq!(*width == mm(0.4), a.x.max(b.x) > mm(12.0), "{i:?}"),
            Kind::Via(v) => assert_eq!((v.diameter, v.hole), (mm(0.8), mm(0.4))),
            _ => {}
        }
    }
    assert_clean(&s);
    for (stop, want) in [("width:wide", "is not a track width"), ("via_size:0.3mm/0.6mm", "a smaller hole")] {
        let e = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": [stop, "R2.1"]})).unwrap_err().to_string();
        assert!(e.contains(want), "{e}");
    }
}

#[test]
fn interactive_partial_keeps_what_fits() {
    let mut s = session();
    part(&mut s, "U1", p(15.0, 10.0), 1, 2.0, false);
    let r: Value = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "stop", "partial": true})).unwrap();
    assert_eq!(r["reached"], json!(false), "{r}");
    assert!(r["blocked"].as_array().unwrap().iter().any(|b| b == "U1.1"), "{r}");
    // The partial route stops short: the net is unrouted and its last track end dangles.
    let v = coppercraft_drc::check(&s.project.boards[0]);
    assert!(v.iter().all(|v| matches!(v.kind, coppercraft_drc::Kind::Unrouted | coppercraft_drc::Kind::NetAntenna)), "{:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
}

#[test]
fn a_line_on_the_keepout_layer_is_named_a_keepout() {
    let mut s = session();
    let id = s.project.new_id();
    s.project.boards[0].items.push(Item { id, origin: None, net: None, kind: Kind::Track { layer: Layer::KeepOut, a: p(15.0, 5.0), b: p(15.0, 15.0), width: mm(0.1) } }.into());
    let r: Value = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "stop", "partial": true})).unwrap();
    assert_eq!(r["blocked"], json!([format!("keepout {}", id.0)]), "{r}");
}

#[test]
fn pads_on_other_nets_are_refused() {
    let mut s = session();
    part(&mut s, "U1", p(15.0, 10.0), 1, 1.0, false);
    let err = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["U1.1"]})).unwrap_err().to_string();
    assert!(err.contains("R1.1 is on A but U1.1 is on B"), "{err}");
}

/// An SOIC-8-like U1 at (15, 10): pads 0.6 x 1.5 mm, 1.27 mm pitch, rows at y = -/+2.7 mm.
/// Pads 2, 4 and 7 are on B (index 1), the rest on A.
fn soic(s: &mut Session) {
    let cid = s.project.new_id();
    let mut items = vec![];
    for n in 1..=8u32 {
        let (x, y) = if n <= 4 { (-1.905 + 1.27 * (n - 1) as f64, -2.7) } else { (1.905 - 1.27 * (n - 5) as f64, 2.7) };
        let net = if [2, 4, 7].contains(&n) { 1 } else { 0 };
        let pad = Pad { name: n.to_string(), at: p(x, y), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(0.6, 1.5), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) };
        items.push(Item { id: s.project.new_id(), origin: None, net: Some(NetId(net)), kind: Kind::Pad(pad) });
    }
    let footprint = Footprint { name: "SOIC".into(), description: String::new(), items, bodies: vec![] };
    s.project.boards[0].components.push(Component { part: Default::default(), id: cid, origin: None, designator: "U1".into(), placement: BoardPlacement { at: p(15.0, 10.0), rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
}

/// R3 at (20, 4) with its pad on the bottom layer; returns that layer.
fn bottom_pad(s: &mut Session) -> Layer {
    part(s, "R3", p(20.0, 4.0), 0, 1.0, false);
    let bottom = Layer::Copper(s.project.boards[0].stack.copper_count() as u8 - 1);
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R3").unwrap();
    if let Kind::Pad(pad) = &mut c.footprint.items[0].kind {
        pad.layer = bottom;
    }
    bottom
}

/// An SOIC-8 U1 mirrored to the bottom, its pad 7 on the other copper layer.
fn mirrored_soic(s: &mut Session) {
    soic(s);
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "U1").unwrap();
    c.placement.mirror = true;
    for item in &mut c.footprint.items {
        if let Kind::Pad(pad) = &mut item.kind
            && pad.name == "7"
        {
            pad.layer = Layer::Copper(1);
        }
    }
}

#[test]
fn fanout_drops_a_via_from_each_pad_of_the_net() {
    let mut s = session();
    soic(&mut s);
    let r = s.run("pcb.fanout", json!({"net": "B", "component": "U1"})).unwrap();
    assert_eq!(r["fanned"], json!(["U1.2", "U1.4", "U1.7"]), "{r}");
    let b = &s.project.boards[0];
    let vias: Vec<Point> = b.items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect();
    assert_eq!(vias.len(), 3);
    // Bottom-row vias go down, top-row up, clear of the pads.
    assert!(vias.iter().filter(|v| v.y <= p(0.0, 6.0).y).count() == 2 && vias.iter().filter(|v| v.y >= p(0.0, 14.0).y).count() == 1, "{vias:?}");
    let v = coppercraft_drc::check(b);
    assert!(v.iter().all(|v| v.kind == coppercraft_drc::Kind::Unrouted), "{:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
    // Again: every pad already has its stub.
    let err = s.run("pcb.fanout", json!({"net": "B", "component": "U1"})).unwrap_err().to_string();
    assert!(err.contains("already has a track"), "{err}");
    let err = s.run("pcb.fanout", json!({"net": "GND"})).unwrap_err().to_string();
    assert!(err.contains("no net GND"), "{err}");
}

#[test]
fn routes_cut_through_pours_and_avoid_keepouts() {
    let mut s = session();
    s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "points": [["8mm", "6mm"], ["22mm", "6mm"], ["22mm", "14mm"], ["8mm", "14mm"]], "settings": {"remove_islands": false}})).unwrap();
    s.run("pcb.place.keepout", json!({"a": ["14mm", "9mm"], "b": ["16mm", "11mm"]})).unwrap();
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
    assert!(r["tracks"].as_u64().unwrap() >= 3, "goes round the keepout: {r}");
    assert_eq!(r["repoured"].as_array().unwrap().len(), 1, "{r}");
    assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty());
    assert_clean(&s);
}

#[test]
fn interactive_shove_pushes_two_parallel_tracks_and_undo_restores_them() {
    let mut s = session();
    s.project.boards[0].nets.push(Net { name: "C".into() });
    // B runs along y = 10.3, C nested inside it along y = 10.8: both in the way of a straight A route.
    part(&mut s, "U2", p(10.0, 13.0), 1, 1.0, false);
    part(&mut s, "U3", p(20.0, 13.0), 1, 1.0, false);
    part(&mut s, "U4", p(12.5, 13.0), 2, 1.0, false);
    part(&mut s, "U5", p(17.5, 13.0), 2, 1.0, false);
    track(&mut s, 1, &[p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)]);
    track(&mut s, 2, &[p(12.5, 13.0), p(12.5, 11.5), p(13.2, 10.8), p(16.8, 10.8), p(17.5, 11.5), p(17.5, 13.0)]);
    let before = s.project.clone();
    let r = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "shove"})).unwrap();
    assert_eq!(r["moved"].as_array().map_or(0, |m| m.len()), 2, "both lines move: {r}");
    for (a, b) in tracks(&s) {
        let d = b - a;
        assert!(d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs(), "{a:?} -> {b:?} is not at 45 degrees");
    }
    assert_clean(&s);
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project.boards, before.boards, "one undo step restores every pushed track");
}

#[test]
fn interactive_shove_walks_around_a_pad_it_cannot_push() {
    let mut s = session();
    part(&mut s, "U1", p(15.0, 10.0), 1, 2.0, false);
    let r = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "shove"})).unwrap();
    assert!(r["moved"].as_array().is_none_or(|m| m.is_empty()), "{r}");
    assert!(tracks(&s).len() >= 3, "went around the pad: {:?}", tracks(&s));
    assert_clean(&s);
}

fn b_line(s: &mut Session) -> Vec<u64> {
    part(s, "U2", p(10.0, 13.0), 1, 1.0, false);
    part(s, "U3", p(20.0, 13.0), 1, 1.0, false);
    track(s, 1, &[p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)])
}

fn only_unfinished(s: &Session) {
    let v = coppercraft_drc::check(&s.project.boards[0]);
    assert!(v.iter().all(|v| matches!(v.kind, coppercraft_drc::Kind::Unrouted | coppercraft_drc::Kind::NetAntenna)), "DRC: {:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
}

/// On the same B line in the way of a straight A route, Push Obstacles shoves it aside and reaches
/// R2.1 with clean copper, while Stop refuses naming the B track and changes nothing. The steered
/// pair uses these same single-track modes.
#[test]
fn interactive_shove_and_stop_on_the_same_obstacle() {
    let build = || {
        let mut s = session();
        let line = b_line(&mut s);
        (s, line)
    };
    let b_geometry = |s: &Session| -> Vec<(Point, Point)> {
        s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(1))).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect()
    };

    let (mut s, line) = build();
    let was = b_geometry(&s);
    let r = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "shove"})).unwrap();
    assert_eq!(r["reached"], json!(true), "{r}");
    assert_eq!(r["tracks"], json!(1), "{r}");
    let moved: Vec<u64> = r["moved"].as_array().unwrap().iter().flat_map(|m| m["ids"].as_array().unwrap()).map(|v| v.as_u64().unwrap()).collect();
    assert!(line.iter().all(|id| moved.contains(id)), "the B line was not pushed: {r}");
    assert_ne!(b_geometry(&s), was, "the obstacle's geometry did not change");
    let a_tracks: Vec<(Point, Point)> = s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(0))).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
    assert_eq!(a_tracks.len(), 1, "{a_tracks:?}");
    let (a, b) = a_tracks[0];
    assert!((a == p(5.0, 10.0) && b == p(25.0, 10.0)) || (a == p(25.0, 10.0) && b == p(5.0, 10.0)), "the route is not straight between its pads: {a:?} -> {b:?}");
    assert_clean(&s);

    let (mut s, line) = build();
    let before = s.project.clone();
    let err = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "stop"})).unwrap_err().to_string();
    assert!(err.contains("blocked by") && err.contains("(B)") && err.contains("shove"), "{err}");
    assert!(line.iter().any(|id| err.contains(&format!("track {id}"))), "the stopping track is not named: {err}");
    assert_eq!(s.project, before, "a refused stop route changed the board");
}

#[test]
fn dragging_a_track_in_push_mode_pushes_its_neighbour_and_undoes_in_one_step() {
    let mut s = session();
    let line = b_line(&mut s);
    let a = track(&mut s, 0, &[p(12.0, 8.0), p(18.0, 8.0)]);
    let before = s.project.clone();
    let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a[0]}], "dx": 0, "dy": "2mm", "mode": "shove"})).unwrap();
    assert_eq!(r["pushed"], json!(1), "{r}");
    let moved = s.project.boards[0].items.iter().filter(|i| line.contains(&i.id.0)).any(|i| matches!(i.kind, Kind::Track { a, b, .. } if a.y > p(0.0, 10.3).y && b.y > p(0.0, 10.3).y && a.y == b.y));
    assert!(moved, "the B line's long run moved up");
    only_unfinished(&s);
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project.boards, before.boards);
}

#[test]
fn dragging_a_track_onto_its_neighbour_pushes_it_ahead_with_clearance() {
    // The shot's case: a track dropped right on another net's track. Altium pushes that one ahead
    // of the drag (here up), never back across the ground the dragged track came over.
    let mut s = session();
    b_line(&mut s);
    let a = track(&mut s, 0, &[p(12.0, 8.0), p(18.0, 8.0)]);
    let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a[0]}], "dx": 0, "dy": "2.3mm", "mode": "shove"})).unwrap();
    assert_eq!(r["pushed"], json!(1), "{r}");
    let b = &s.project.boards[0];
    let y = |net: u32| b.items.iter().filter(|i| i.net == Some(NetId(net))).find_map(|i| match i.kind {
        Kind::Track { a, b, .. } if a.y == b.y && a.x.min(b.x) <= mm(12.0) && a.x.max(b.x) >= mm(18.0) => Some(a.y),
        _ => None,
    });
    let (ya, yb) = (y(0).unwrap(), y(1).expect("a B run beside the dragged track"));
    assert_eq!(ya, mm(10.3), "the dragged track stays where it was dropped");
    assert!(yb > ya, "B was pushed ahead of the drag (up), not behind it");
    // Edge to edge, both 0.25 mm wide: at least the starter rules' 0.15 mm clearance.
    let gap = yb - ya - mm(0.25);
    assert!(gap >= mm(0.15), "gap {} nm", gap);
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let clash: Vec<&Value> = drc["violations"].as_array().unwrap().iter().filter(|v| v.to_string().to_lowercase().contains("clearance") || v.to_string().to_lowercase().contains("short")).collect();
    assert!(clash.is_empty(), "{clash:#?}");
    only_unfinished(&s);
}

#[test]
fn dragging_a_via_in_push_mode_pushes_its_neighbour() {
    let mut s = session();
    b_line(&mut s);
    let id = s.project.new_id();
    s.project.boards[0].items.push(Item { id, origin: None, net: Some(NetId(0)), kind: Kind::Via(coppercraft_model::pcb::Via { at: p(15.0, 7.0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) }.into());
    let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": id.0}], "dx": 0, "dy": "3mm", "mode": "shove"})).unwrap();
    assert_eq!(r["pushed"], json!(1), "{r}");
    only_unfinished(&s);
}

#[test]
fn dragging_into_a_pad_in_push_mode_is_refused_and_changes_nothing() {
    let mut s = session();
    part(&mut s, "U1", p(15.0, 10.0), 1, 1.0, false);
    let a = track(&mut s, 0, &[p(12.0, 8.0), p(18.0, 8.0)]);
    let before = s.project.clone();
    let err = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a[0]}], "dx": 0, "dy": "2mm", "mode": "shove"})).unwrap_err().to_string();
    assert!(err.contains("Pad U1-1") && err.contains("cannot be pushed"), "{err}");
    assert_eq!(s.project, before);
    // Without Push Obstacles the drag goes through as before (DRC shows the clash).
    s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a[0]}], "dx": 0, "dy": "2mm"})).unwrap();
}

/// pcb.route to a pad on the other side drops a via next to it by itself.
#[test]
fn route_to_a_bottom_pad_drops_a_via_by_itself() {
    let mut s = session();
    let bottom = bottom_pad(&mut s);
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R3.1"})).unwrap();
    assert_eq!(r["vias"], json!(1), "{r}");
    let b = &s.project.boards[0];
    assert!(b.items.iter().any(|i| matches!(i.kind, Kind::Track { layer, .. } if layer == bottom)), "nothing on the bottom");
    only_unfinished(&s);
}

/// Routing a connection again uses the via that is there: no second one on top of it.
#[test]
fn routing_again_to_a_bottom_pad_adds_no_second_via() {
    let mut s = session();
    bottom_pad(&mut s);
    for again in 0..3 {
        let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R3.1"})).unwrap();
        assert_eq!(r["vias"], json!(i32::from(again == 0)), "{r}");
        assert_eq!((via_spots(&s).len(), hole_errors(&s)), (1, vec![]), "{r}");
        only_unfinished(&s);
    }
}

/// A "via" in `through` changes layer on the way, as in pcb.route.interactive.
#[test]
fn route_through_a_via_stop() {
    let mut s = session();
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1", "through": [["12mm", "10mm"], "via"]})).unwrap();
    assert_eq!(r["vias"], json!(1), "{r}");
    let b = &s.project.boards[0];
    let bottom = Layer::Copper(b.stack.copper_count() as u8 - 1);
    assert!(b.items.iter().any(|i| matches!(i.kind, Kind::Track { layer, .. } if layer == bottom)), "nothing on the bottom");
    assert_clean(&s);
    let err = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1", "through": ["R2.1"]})).unwrap_err().to_string();
    assert!(err.contains("`through` takes points"), "{err}");
}

/// A footprint whose origin is on pin 1 (as many Altium ones are) still fans out away from the
/// middle of its pads, never in under the part.
#[test]
fn fanout_goes_out_from_the_middle_of_the_pads_not_the_origin() {
    let mut s = session();
    soic(&mut s);
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "U1").unwrap();
    let pin1 = p(-1.905, -2.7);
    for it in &mut c.footprint.items {
        if let Kind::Pad(pad) = &mut it.kind {
            pad.at = pad.at - pin1;
        }
    }
    c.placement.at = c.placement.at + pin1;
    let r = s.run("pcb.fanout", json!({"net": "B", "component": "U1"})).unwrap();
    assert_eq!(r["fanned"], json!(["U1.2", "U1.4", "U1.7"]), "{r}");
    let b = &s.project.boards[0];
    let vias: Vec<Point> = b.items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect();
    assert!(vias.iter().filter(|v| v.y <= p(0.0, 6.0).y).count() == 2 && vias.iter().filter(|v| v.y >= p(0.0, 14.0).y).count() == 1, "{vias:?}");
}

/// A part on the bottom swaps sides: its top-layer pads are on the bottom and its bottom-layer
/// pads on top, and each stub starts on the side its pad is really on.
#[test]
fn fanout_of_a_bottom_part_draws_each_stub_on_the_side_of_its_pad() {
    let mut s = session();
    mirrored_soic(&mut s);
    let r = s.run("pcb.fanout", json!({"net": "B", "component": "U1"})).unwrap();
    assert_eq!(r["fanned"], json!(["U1.2", "U1.4", "U1.7"]), "{r}");
    let b = &s.project.boards[0];
    let c = b.components.iter().find(|c| c.designator == "U1").unwrap();
    assert!(c.placement.mirror);
    for item in &c.footprint.items {
        let Kind::Pad(pad) = &item.kind else { continue };
        if !["2", "4", "7"].contains(&pad.name.as_str()) {
            continue;
        }
        let at = c.placement.apply(pad.at);
        let side = if pad.name == "7" { Layer::Copper(0) } else { Layer::Copper(1) };
        let stubs: Vec<Layer> = b.items.iter().filter_map(|i| if let Kind::Track { layer, a, b, .. } = i.kind { (a == at || b == at).then_some(layer) } else { None }).collect();
        assert_eq!(stubs, vec![side], "U1.{}", pad.name);
    }
    let v = coppercraft_drc::check(b);
    assert!(v.iter().all(|v| v.kind == coppercraft_drc::Kind::Unrouted), "{:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
}

/// Starting a route on a pad of a bottom-side part starts on the side the pad is really on.
#[test]
fn a_route_from_a_pad_of_a_bottom_part_starts_on_the_side_of_the_pad() {
    let mut s = session();
    mirrored_soic(&mut s);
    let b = &s.project.boards[0];
    for (pad, side) in [("U1.2", Layer::Copper(1)), ("U1.7", Layer::Copper(0))] {
        let r = InteractiveRoute::start(b, Start::Pad(pad.into()), None, Options::default()).unwrap();
        assert_eq!(r.layer(), side, "{pad}");
    }
}

/// `via_in_pad` puts the via in the middle of each pad, with no stub.
#[test]
fn fanout_via_in_pad() {
    let mut s = session();
    soic(&mut s);
    let r = s.run("pcb.fanout", json!({"net": "B", "component": "U1", "via_in_pad": true, "gap": "0mm"})).unwrap();
    assert_eq!(r["fanned"], json!(["U1.2", "U1.4", "U1.7"]), "{r}");
    let b = &s.project.boards[0];
    let mut vias: Vec<Point> = b.items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect();
    vias.sort_by_key(|v| (v.x, v.y));
    let mut want = vec![p(15.0 - 0.635, 7.3), p(15.0 + 1.905, 7.3), p(15.0 - 0.635, 12.7)];
    want.sort_by_key(|v| (v.x, v.y));
    assert_eq!(vias, want);
    assert!(!b.items.iter().any(|i| matches!(i.kind, Kind::Track { .. })), "a stub was drawn");
}

/// Dragged right past another net's track, the dragged track takes it along ahead of it: it
/// never jumps over it, even where it lands clear of it.
#[test]
fn dragging_a_track_past_its_neighbour_takes_it_along() {
    let mut s = session();
    b_line(&mut s);
    let a = track(&mut s, 0, &[p(12.0, 8.0), p(18.0, 8.0)]);
    let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a[0]}], "dx": 0, "dy": "3.3mm", "mode": "shove"})).unwrap();
    assert_eq!(r["pushed"], json!(1), "{r}");
    let b = &s.project.boards[0];
    let y = |net: u32| b.items.iter().filter(|i| i.net == Some(NetId(net))).find_map(|i| match i.kind {
        Kind::Track { a, b, .. } if a.y == b.y && a.x.min(b.x) <= mm(12.0) && a.x.max(b.x) >= mm(18.0) => Some(a.y),
        _ => None,
    });
    let (ya, yb) = (y(0).unwrap(), y(1).expect("a B run beside the dragged track"));
    assert_eq!(ya, mm(11.3), "the dragged track stays where it was dropped");
    assert!(yb > ya, "B went ahead of the drag (up), not left behind it");
    assert!(yb - ya - mm(0.25) >= mm(0.15), "gap {} nm", yb - ya - mm(0.25));
    only_unfinished(&s);
}

fn hole_errors(s: &Session) -> Vec<String> {
    coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::HoleToHole).map(|v| v.message).collect()
}

fn via_spots(s: &Session) -> Vec<Point> {
    s.project.boards[0].items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect()
}

/// A connector's shield slot on the pad's own net, where the pad's via would go: copper of one net
/// may touch, holes may not.
#[test]
fn fanout_keeps_its_via_out_of_a_slot_of_the_same_net() {
    let mut s = session();
    soic(&mut s);
    // Below U1.2 and U1.4, whose vias go down: a slot 3.4 mm long under both.
    part(&mut s, "J1", p(15.6, 6.0), 1, 1.0, true);
    if let Kind::Pad(pad) = &mut s.project.boards[0].components.last_mut().unwrap().footprint.items[0].kind {
        (pad.hole, pad.size) = (Some(Hole { diameter: mm(0.6), slot: Some(mm(3.4)), plated: true }), p(4.0, 1.0));
    }
    let r = s.run("pcb.fanout", json!({"net": "B", "component": "U1"})).unwrap();
    assert_eq!(hole_errors(&s), Vec::<String>::new(), "{r}");
    assert_eq!(r["fanned"], json!(["U1.2", "U1.4", "U1.7"]), "{r}");
    assert_eq!(r["skipped"], json!([]), "{r}");
    // With the via in the middle of a pad there is one spot: a hole beside it refuses the pad by name.
    let mut s = session();
    soic(&mut s);
    part(&mut s, "J1", p(15.0 - 0.635, 6.9), 1, 0.6, true);
    let r = s.run("pcb.fanout", json!({"net": "B", "component": "U1", "via_in_pad": true})).unwrap();
    assert_eq!(hole_errors(&s), Vec::<String>::new(), "{r}");
    let why = r["skipped"][0]["why"].as_str().unwrap();
    assert_eq!(r["skipped"][0]["pad"], "U1.2", "{r}");
    assert!(why.contains("the hole of Pad J1-1 (B)") && why.contains("HoleToHoleClearance"), "{why}");
}

/// A round through-hole pad of the same net where the pad's via would go.
#[test]
fn fanout_keeps_its_via_out_of_a_through_hole_pad_of_the_same_net() {
    let mut s = session();
    soic(&mut s);
    part(&mut s, "J1", p(15.0 - 0.635, 5.8), 1, 1.0, true);
    let r = s.run("pcb.fanout", json!({"net": "B", "component": "U1"})).unwrap();
    assert_eq!(hole_errors(&s), Vec::<String>::new(), "{r}");
    // Every pad is accounted for: fanned out, or skipped by name.
    let named = |k: &str| r[k].as_array().unwrap().iter().map(|x| x.get("pad").unwrap_or(x).as_str().unwrap().to_string()).collect::<Vec<_>>();
    let mut all = [named("fanned"), named("skipped")].concat();
    all.sort();
    assert_eq!(all, ["U1.2", "U1.4", "U1.7"], "{r}");
}

/// Two pads of one net that face each other: the second via keeps clear of the first one's hole.
#[test]
fn fanout_vias_of_one_command_keep_clear_of_each_other() {
    let mut s = session();
    for (d, x, turn) in [("C1", 13.0, 0.0), ("C2", 15.1, 180.0)] {
        part(&mut s, d, p(x, 5.0), 1, 0.6, false);
        // A second pad behind the first, so each part's way out is towards the other part.
        let id = s.project.new_id();
        let c = s.project.boards[0].components.last_mut().unwrap();
        c.placement.rotation = turn;
        let mut other = c.footprint.items[0].clone();
        other.id = id;
        if let Kind::Pad(pad) = &mut other.kind {
            (pad.name, pad.at, pad.net) = ("2".into(), p(-1.5, 0.0), Some(NetId(0)));
        }
        other.net = Some(NetId(0));
        c.footprint.items.push(other);
    }
    let r = s.run("pcb.fanout", json!({"net": "B"})).unwrap();
    assert_eq!(r["fanned"], json!(["C1.1", "C2.1"]), "{r}");
    assert_eq!(hole_errors(&s), Vec::<String>::new(), "{:?}", via_spots(&s));
}

/// A layer change keeps clear of its own net's holes, and on a plated hole of the net needs no via.
#[test]
fn a_routed_via_keeps_clear_of_holes_of_its_own_net() {
    let mut s = session();
    let err = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": [["24.6mm", "10mm"], "via", ["25mm", "15mm"]]})).unwrap_err().to_string();
    assert!(err.contains("the hole of Pad R2-1 (A)"), "{err}");
    s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1", "via", ["25mm", "15mm"]]})).unwrap();
    assert!(via_spots(&s).is_empty() && hole_errors(&s).is_empty());
}

/// Stitching vias keep clear of the holes of the net's own pads, so DRC has none to drop.
#[test]
fn stitching_keeps_hole_to_hole_clearance() {
    let mut s = session();
    part(&mut s, "J1", p(15.0, 5.0), 1, 1.2, true);
    s.run("pcb.pour.add", json!({"net": "B", "layer": "bottom", "points": [["10mm", "2mm"], ["20mm", "2mm"], ["20mm", "8mm"], ["10mm", "8mm"]]})).unwrap();
    let r = s.run("pcb.via_stitch", json!({"net": "B", "grid": "0.7mm", "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    assert!(r["added"].as_u64().unwrap() > 10, "{r}");
    assert_eq!(r["dropped_by_drc"], 0, "{r}");
    assert_eq!(hole_errors(&s), Vec::<String>::new());
}

fn locked_items(s: &mut Session, ids: &[u64]) {
    let items: Vec<Value> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    s.run("pcb.lock", json!({"items": items})).unwrap();
}

#[test]
fn a_new_route_and_re_route_leave_locked_copper() {
    let mut s = session();
    let old = track(&mut s, 0, &[p(5.0, 10.0), p(5.0, 15.0), p(25.0, 15.0), p(25.0, 10.0)]);
    locked_items(&mut s, &old);
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
    assert_eq!(r["replaced"], json!([]), "{r}");
    assert!(!r["ids"].as_array().unwrap().is_empty(), "{r}");
    assert!(old.iter().all(|id| s.project.boards[0].items.iter().any(|i| i.id.0 == *id)), "the locked route was replaced: {r}");

    let mut s = session();
    let old = track(&mut s, 0, &[p(5.0, 10.0), p(5.0, 15.0), p(25.0, 15.0), p(25.0, 10.0)]);
    locked_items(&mut s, &old);
    let r = s.run("pcb.route.re_route", json!({"item": old[0]})).unwrap();
    assert_eq!(r["removed"], json!([]), "{r}");
    assert_eq!(r["left_locked"], json!(old.len()), "{r}");
    assert!(old.iter().all(|id| s.project.boards[0].items.iter().any(|i| i.id.0 == *id)), "{r}");
}

#[test]
fn shove_leaves_locked_copper_where_it_is() {
    let mut s = session();
    let line = b_line(&mut s);
    locked_items(&mut s, &line);
    let was: Vec<(Point, Point)> = s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(1))).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
    let r = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "shove"})).unwrap();
    let now: Vec<(Point, Point)> = s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(1))).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
    assert_eq!(now, was, "locked copper was pushed: {r}");
    assert!(r["moved"].as_array().is_none_or(|m| m.is_empty()), "{r}");

    let mut s = session();
    let line = b_line(&mut s);
    locked_items(&mut s, &line);
    let a = track(&mut s, 0, &[p(12.0, 8.0), p(18.0, 8.0)]);
    let was: Vec<(Point, Point)> = s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(1))).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
    match s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a[0]}], "dx": 0, "dy": "2mm", "mode": "shove"})) {
        Ok(r) => assert_eq!(r["pushed"], json!(0), "{r}"),
        Err(e) => {
            let e = e.to_string();
            assert!(e.contains("locked") || e.contains("cannot be pushed"), "{e}");
        }
    }
    let now: Vec<(Point, Point)> = s.project.boards[0].items.iter().filter(|i| i.net == Some(NetId(1))).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
    assert_eq!(now, was, "locked copper moved in a drag");
}

/// A script recorded before routing by mouse carried straight on gives the copper it always did:
/// "flip" keeps the straight leg first for every later point.
#[test]
fn a_recorded_route_with_a_flip_gives_the_same_copper() {
    let mut s = session();
    s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": [["8mm", "12mm"], "flip", ["12mm", "15mm"], ["18mm", "13mm"], "R2.1"]})).unwrap();
    let mut got: Vec<(Point, Point)> = s.project.boards[0].items.iter().filter_map(|i| match i.kind {
        Kind::Track { a, b, .. } => Some(if a.x <= b.x { (a, b) } else { (b, a) }),
        _ => None,
    }).collect();
    got.sort_by_key(|(a, b)| (a.x, a.y, b.x, b.y));
    let corners = [(5.0, 10.0), (10.0, 15.0), (16.0, 15.0), (18.0, 13.0), (22.0, 13.0), (25.0, 10.0)];
    let want: Vec<(Point, Point)> = corners.windows(2).map(|w| (p(w[0].0, w[0].1), p(w[1].0, w[1].1))).collect();
    assert_eq!(got, want);
}

/// A track of net A started just beside copper of its net or of no net, and ending in empty space
/// or on another pad of its net: it is kept, or the command says what stopped it.
#[test]
fn a_track_beside_copper_is_kept_or_says_why() {
    let start = p(10.0, 10.0);
    for net_name in [Some("A"), None] {
        for kind in ["pad", "track", "pour"] {
            for end in ["free", "pad"] {
                for delta in [0.01_f64, 0.1, 0.15, 0.2, 0.3] {
                    let mut s = session();
                    part(&mut s, "S", start, 0, 0.01, false);
                    let y = start.y + mm(delta);
                    match kind {
                        "pad" => {
                            let mut a = json!({"board": 0, "at": [start.x, y + mm(0.2)], "size": ["0.4mm", "0.4mm"], "name": "X"});
                            if let Some(n) = net_name {
                                a["net"] = json!(n);
                            }
                            s.run("pcb.place.pad", a).unwrap();
                        }
                        "track" => {
                            let mut a = json!({"board": 0, "layer": 0, "points": [[9_500_000, y + mm(0.125)], [10_500_000, y + mm(0.125)]], "width": "0.25mm"});
                            if let Some(n) = net_name {
                                a["net"] = json!(n);
                            }
                            s.run("pcb.place.line", a).unwrap();
                        }
                        _ => {
                            let mut a = json!({"board": 0, "layer": "top", "points": [[9_500_000, y], [10_500_000, y], [10_500_000, y + mm(1.0)], [9_500_000, y + mm(1.0)]], "settings": {"remove_islands": false}});
                            if let Some(n) = net_name {
                                a["net"] = json!(n);
                            }
                            s.run("pcb.pour.add", a).unwrap();
                        }
                    }
                    let target = if end == "pad" { json!("R2.1") } else { json!([p(12.0, 10.0).x, p(12.0, 10.0).y]) };
                    let label = format!("{kind} net {net_name:?} to {end} at {delta} mm");
                    match s.run("pcb.route.interactive", json!({"board": 0, "from": [start.x, start.y], "layer": 0, "width": "0.25mm", "to_points": [target]})) {
                        Ok(r) => {
                            assert_eq!(r["reached"], json!(true), "{label}: {r}");
                            assert!(!r["ids"].as_array().unwrap().is_empty(), "{label}: no track kept: {r}");
                            let b = &s.project.boards[0];
                            let net_a = b.net("A").unwrap();
                            assert!(b.items.iter().any(|i| i.net == Some(net_a) && matches!(i.kind, Kind::Track { a, b, .. } if a == start || b == start)), "{label}: track gone: {r}");
                        }
                        Err(e) => {
                            let why = e.to_string();
                            assert!(net_name.is_none(), "{label}: same-net copper left the track out: {why}");
                            assert!(why.contains("blocked by") && why.contains("the route stops at") && why.contains(kind), "{label}: left out without saying why: {why}");
                            let b = &s.project.boards[0];
                            let net_a = b.net("A").unwrap();
                            assert!(!b.items.iter().any(|i| i.net == Some(net_a) && matches!(i.kind, Kind::Track { a, b, .. } if a == start || b == start)), "{label}: refused but left a track: {why}");
                        }
                    }
                }
            }
        }
    }
}
