//! What each tool holds to and lines up with, on boards and on sheets.

use super::super::DocKind;
use super::super::areas::Area;
use super::super::tools::Click;
use super::*;
use coppercraft_model::geom::pt;
use serde_json::json;

const MM: Coord = 1_000_000;
/// Off every grid.
const OFF: Coord = 12_345;

/// A window on its first board or sheet, zoomed so that guides pull from `reach`.
fn shell(kind: DocKind, reach: Coord) -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|d| d.kind == kind).unwrap();
    (s.lining.reach, s.lining.span) = (reach, 40 * reach);
    s
}

fn board() -> Shell {
    shell(DocKind::Pcb, 200_000)
}

fn via(s: &mut Shell, at: Point) -> u64 {
    s.session.run("pcb.place.via", json!({"board": 0, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].as_u64().unwrap()
}

fn part(s: &mut Shell, name: &str, at: Point) -> u64 {
    s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [at.x, at.y], "designator": name})).unwrap()["id"].as_u64().unwrap()
}

fn on_grid(p: Point) -> bool {
    sch_snap::snap(p, super::super::board_props::step()) == p
}

/// The tools that draw a straight-edged shape with these corners already down.
fn drawing(points: Vec<Point>) -> Vec<Tool> {
    vec![
        Tool::Shape { points: points.clone(), rect: false },
        Tool::Pour { points: points.clone() },
        Tool::Area { kind: Area::Region, points: points.clone() },
        Tool::Edit(Edit::Draw { kind: Draw::Slot, pts: points }),
    ]
}

#[test]
fn a_drawn_edge_holds_the_angle_and_shift_space_changes_it() {
    let mut s = board();
    let from = pt(10 * MM, 10 * MM);
    for tool in drawing(vec![from]) {
        s.tool = tool;
        s.lining.hold = Hold::Eighths;
        let at = |s: &Shell, x, y| s.tool_line(pt(x, y), 1_000).0 - from;
        let flat = at(&s, 15 * MM + OFF, 10 * MM + 900_000);
        assert!(flat.y == 0 && flat.x > 4 * MM, "{flat:?}");
        let slope = at(&s, 15 * MM + OFF, 14 * MM + 600_000);
        assert!(slope.x == slope.y && slope.x > 4 * MM, "{slope:?}");
        assert!(s.hold_key("edit.cycle_corner_mode"));
        assert_eq!(s.lining.hold, Hold::Quarters);
        let square = at(&s, 15 * MM + OFF, 14 * MM + 600_000);
        assert_eq!(square.y, 0);
        s.hold_key("edit.cycle_corner_mode");
        let any = at(&s, 15 * MM + OFF, 13 * MM + OFF);
        assert!(any.x != any.y && any.y != 0 && on_grid(from + any), "{any:?}");
        assert!(!s.hold_key("edit.undo"), "only its own key");
    }
    s.tool = Tool::Via;
    assert!(!s.hold_key("edit.cycle_corner_mode"), "a via has no edge to hold");
}

#[test]
fn a_corner_meets_the_first_one_square_and_closes_on_it() {
    let mut s = board();
    let first = pt(10 * MM + OFF, 10 * MM + OFF);
    let last = pt(20 * MM, 18 * MM);
    s.tool = Tool::Pour { points: vec![first, pt(20 * MM, 10 * MM + OFF), last] };
    let (at, guides) = s.tool_line(pt(first.x + 90_000, last.y + 50_000), 1_000);
    assert_eq!(at, pt(first.x, last.y));
    assert!(!guides.is_empty(), "with the line that shows it");
    assert_eq!(s.tool_line(first + pt(80_000, -70_000), 1_000).0, first);
    // An open line has nothing to close.
    s.tool = Tool::Edit(Edit::Draw { kind: Draw::Slot, pts: vec![first, last] });
    assert_ne!(s.tool_line(pt(first.x + 90_000, last.y + 7 * MM), 1_000).0.x, first.x);
}

#[test]
fn drawing_and_vias_line_up_with_what_is_near_and_ctrl_is_free() {
    let mut s = board();
    let other = pt(12 * MM + OFF, 12 * MM + OFF);
    via(&mut s, other);
    let raw = pt(15 * MM, other.y + 60_000);
    s.tool = Tool::Via;
    let (at, guides) = s.tool_line(raw, 1_000);
    assert_eq!(at.y, other.y);
    assert_eq!(guides.len(), 1);
    // The object under the pointer comes before a guide.
    assert_eq!(s.tool_line(other + pt(90_000, 50_000), 1_000), (other, vec![]));
    s.tool = Tool::Shape { points: vec![], rect: true };
    assert_eq!(s.tool_line(raw, 1_000).0.y, other.y);
    // The click puts it where the picture shows it.
    s.tool = Tool::Via;
    s.tool_click(raw, Click::Left, 1_000);
    assert!(s.session.project.boards[0].items.iter().any(|i| matches!(&i.kind, pcb::Kind::Via(v) if v.at == at)));
    s.opts.ctrl = true;
    assert_eq!(s.tool_line(raw, 1_000), (raw, vec![]));
    s.opts.ctrl = false;
    s.lining.reach = 0;
    let (at, guides) = s.tool_line(pt(16 * MM + OFF, other.y + 60_000), 1_000);
    assert!(on_grid(at) && guides.is_empty(), "nothing to line up with, then the grid");
}

#[test]
fn a_track_lines_up_only_with_its_own_net() {
    let mut s = board();
    let at = |net: u32, y: Coord| pcb::Item { id: Id(9_000 + net as u64), origin: None, net: Some(pcb::NetId(net)), kind: pcb::Kind::Via(pcb::Via { at: pt(12 * MM + OFF, y), diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() }) };
    let b = &mut *s.session.project.boards[0];
    b.nets = ["A", "B"].map(|n| pcb::Net { name: n.into() }).to_vec();
    b.items.extend([at(0, 12 * MM + OFF).into(), at(1, 16 * MM + OFF).into()]);
    s.tool = Tool::Route { points: vec![pt(5 * MM, 5 * MM)], net: Some("A".into()), layer: 0 };
    assert_eq!(s.tool_line(pt(15 * MM, 12 * MM + 60_000), 1_000).0.y, 12 * MM + OFF);
    let (other, guides) = s.tool_line(pt(15 * MM, 16 * MM + 60_000), 1_000);
    assert!(on_grid(other) && guides.is_empty(), "{other:?}");
}

/// A route on net A with its own copper about: a long pad turned 30 degrees, a track, and a via of
/// net B close beside the pad (#698).
#[test]
fn a_track_being_routed_lands_on_its_own_net_first() {
    let mut s = board();
    let item = |id: u64, net: u32, kind: pcb::Kind| pcb::Item { id: Id(id), origin: None, net: Some(pcb::NetId(net)), kind }.into();
    let via = |at: Point| pcb::Kind::Via(pcb::Via { at, diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() });
    let track = |layer: u8, y: Coord| pcb::Kind::Track { layer: pcb::Layer::Copper(layer), a: pt(30 * MM + OFF, y), b: pt(40 * MM + OFF, y), width: 250_000 };
    let middle = pt(20 * MM + OFF, 10 * MM + OFF);
    let corner = middle + pt(1_900_000, 400_000).rotated(30.0);
    let pad = pcb::Pad { name: "1".into(), at: middle, angle: 30.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(4 * MM, MM), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(pcb::NetId(0)) };
    let b = &mut *s.session.project.boards[0];
    b.nets = ["A", "B"].map(|n| pcb::Net { name: n.into() }).to_vec();
    // The start is a via of A; B's via is nearer to the pad's corner than the pad's middle is.
    b.items.extend([item(9_001, 0, via(pt(5 * MM, 5 * MM))), item(9_002, 0, pcb::Kind::Pad(pad)), item(9_003, 1, via(corner + pt(250_000, 0))), item(9_004, 0, track(0, 10 * MM + OFF)), item(9_005, 0, track(1, 20 * MM + OFF))]);
    s.session.edits += 1;
    s.tool = Tool::Route { points: vec![], net: None, layer: 0 };
    s.tool_click(pt(5 * MM, 5 * MM), Click::Left, 1_000);
    assert!(s.live.is_some(), "a route on A");
    let a = Some(Some("A".to_string()));
    let on_track = pt(34 * MM + 7_000, 10 * MM + OFF);
    for (raw, want, why) in [
        (corner, middle, "over the pad's corner, with B's via nearer"),
        (pt(30 * MM + OFF - 80_000, 10 * MM + OFF + 60_000), pt(30 * MM + OFF, 10 * MM + OFF), "near a track's end, off the grid"),
        (on_track + pt(0, 90_000), on_track, "along a track"),
    ] {
        assert_eq!((s.board_snap(raw, 1_000), s.route_target(raw, 1_000)), ((want, a.clone()), Some(want)), "{why}");
    }
    // The track on the other layer is not under this one, and nothing else is near.
    let other = pt(34 * MM + 7_000, 20 * MM + OFF + 90_000);
    assert_eq!(s.route_target(other, 1_000), None);
    // Ctrl leaves the grid, and still lands on copper.
    assert!(s.board_snap(other, 1_000).0 != other);
    s.opts.ctrl = true;
    assert_eq!(s.board_snap(other, 1_000), (other, None));
    assert_eq!(s.board_snap(corner, 1_000), (middle, a));
    s.opts.ctrl = false;
    // The click on the pad's corner ends the route in the pad's middle.
    s.tool_click(corner, Click::Left, 1_000);
    assert!(s.live.is_none(), "the route ended");
    assert!(s.session.project.boards[0].items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { a, b, .. } if *a == middle || *b == middle)), "a track ends there");
}

#[test]
fn a_part_lines_up_by_its_box_and_at_equal_gaps() {
    let mut s = board();
    let (a, b) = (pt(10 * MM, 10 * MM + OFF), pt(14 * MM, 10 * MM + OFF));
    let (_, id) = (part(&mut s, "R1", a), part(&mut s, "R2", b));
    let third = part(&mut s, "R3", pt(30 * MM, 30 * MM));
    let home = pt(30 * MM, 30 * MM);
    let to = pt(18 * MM + 40_000, 10 * MM + 90_000);
    let (by, guides) = s.board_drag_line(&[Id(third)], home, to, sch_snap::snap(to - home, super::super::board_props::step()));
    assert_eq!(home + by, pt(18 * MM, 10 * MM + OFF));
    assert!(guides.iter().any(|g| g.gap.is_some()) && guides.iter().any(|g| g.gap.is_none()), "{guides:?}");
    // It never lines up with itself.
    let nudge = pt(150_000, 7 * MM);
    let alone = s.board_drag_line(&[Id(id), Id(third)], home, home + nudge, Point::ZERO).1;
    assert!(alone.iter().all(|g| g.a.y != home.y), "{alone:?}");
    // Placing one works the same.
    s.pick_part("RES-0603".into());
    s.lining.reach = 200_000;
    let (at, guides) = s.tool_line(to, 1_000);
    assert!(!guides.is_empty());
    assert_eq!(s.board_part_origin("RES-0603", 0.0, at).y, a.y);
}

#[test]
fn a_dragged_track_does_not_jump_to_the_edge_of_a_pour() {
    let mut s = board();
    let (y, edge) = (30 * MM, 33 * MM + OFF);
    let id = 9_000;
    let kind = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(30 * MM, y), b: pt(36 * MM, y), width: 200_000 };
    s.session.project.boards[0].items.push(pcb::Item { id: Id(id), origin: None, net: None, kind }.into());
    s.session.project.boards[0].nets = vec![pcb::Net { name: "GND".into() }];
    s.session.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "top", "points": [[28 * MM, 25 * MM], [40 * MM, 25 * MM], [40 * MM, edge], [28 * MM, edge]]})).unwrap();
    let from = pt(33 * MM, y);
    let sweep = |s: &Shell| (1..80).map(|k| {
        let by = pt(0, k * 50_000);
        s.board_drag_line(&[Id(id)], from, from + by, sch_snap::snap(by, super::super::board_props::step())).0
    }).collect::<Vec<_>>();
    let poured = sweep(&s);
    let b = &mut *s.session.project.boards[0];
    b.items.retain(|i| !matches!(i.kind, pcb::Kind::Pour(_)));
    assert_eq!(poured, sweep(&s));
}

#[test]
fn a_dragged_part_is_shown_and_dropped_on_the_guide() {
    let mut s = board();
    let (fixed, home) = (pt(10 * MM, 10 * MM + OFF), pt(30 * MM, 30 * MM));
    part(&mut s, "R1", fixed);
    let id = part(&mut s, "R2", home);
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id }]})).unwrap();
    let end = pt(20 * MM + 40_000, 10 * MM + 90_000);
    let place = |b: &pcb::Board| b.components.iter().find(|c| c.id.0 == id).unwrap().placement.at;
    s.drag_begin(home, 1_000);
    s.drag_preview(end);
    let shown = place(&s.drag_view.as_ref().unwrap().1.boards[0]);
    s.drag_end(end);
    assert_eq!((shown, shown.y), (place(&s.session.project.boards[0]), fixed.y));
}

const MIL: Coord = 25_400;
const G: Coord = 100 * MIL;

fn sheet_with(items: &[(&str, serde_json::Value)]) -> Shell {
    let mut s = shell(DocKind::Schematic, 30 * MIL);
    for (cmd, v) in items {
        s.session.run(cmd, v.clone()).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    }
    s
}

#[test]
fn sheet_drawings_hold_angles_and_leave_the_grid_for_a_guide() {
    let mut s = sheet_with(&[("sch.place.text", json!({"sheet": 0, "at": [20 * G, 20 * G + 13 * MIL], "text": "Note"}))]);
    let sheet = s.session.project.sheets[0].clone();
    let mark = view::sheet_item_box(sheet.items.last().unwrap());
    s.dispatch("sch.place.drawing_tools.polygon");
    let raw = pt(mark.max.x + 5 * G, mark.min.y + 6 * MIL);
    let (at, guides) = s.sch_line(raw);
    assert_eq!(at.y, mark.min.y);
    assert!(!guides.is_empty());
    let Some(SchTool::Draw { points, .. }) = &mut s.st.tool else { panic!("the polygon tool") };
    points.push(pt(60 * G, 60 * G));
    let d = s.sch_line(pt(70 * G + 7 * MIL, 68 * G)).0 - pt(60 * G, 60 * G);
    assert!(d.x == d.y && d.x > 0, "{d:?}");
    assert!(s.hold_name().is_some());
    s.ssnap.axes = false;
    let Some(SchTool::Draw { points, .. }) = &mut s.st.tool else { panic!() };
    points.clear();
    assert_eq!(s.sch_line(raw), (sch_snap::snap(raw, viewcmds::sheet_step()), vec![]));
}

#[test]
fn sheet_parts_line_up_but_stay_on_the_grid_and_wires_do_not() {
    let r = |d: &str, x: Coord, y: Coord| ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x * G, y * G], "designator": d}));
    let mut s = sheet_with(&[r("R1", 20, 20), r("R2", 28, 35)]);
    let sheet = s.session.project.sheets[0].clone();
    let id = sheet.items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R2")).unwrap().id;
    let by = pt(3 * MIL, -15 * G + 20 * MIL);
    let (d, guides) = s.sheet_drag_line(&sheet, &[id], by, sch_snap::snap(by, G));
    assert_eq!(d, pt(0, -15 * G));
    assert!(!guides.is_empty());
    let step = viewcmds::sheet_step();
    for x in 0..8 {
        let by = pt(-(4 * G) + x * 17 * MIL, -15 * G + x * 13 * MIL);
        let d = s.sheet_drag_line(&sheet, &[id], by, sch_snap::snap(by, step)).0;
        assert_eq!(sch_snap::snap(d, step), d, "a part stays on the grid");
    }
    s.tool = Tool::Wire { points: vec![] };
    s.st.tool = None;
    let raw = pt(28 * G + 5 * MIL, 20 * G + 20 * MIL);
    assert_eq!(s.sheet_line(&sheet, raw, sch_snap::snap(raw, step)), (sch_snap::snap(raw, step), vec![]));
}

/// Nets A and B on a board of four copper layers, those in `planes` internal planes, with `items`
/// on it (each on a net by number) and copper layer `now` the current one.
fn routing(planes: &[u8], items: Vec<(u32, pcb::Kind)>, now: u8) -> Shell {
    let mut s = board();
    let row = |i: u8| {
        let kind = if planes.contains(&i) { pcb::StackKind::Plane } else { pcb::StackKind::Signal };
        pcb::StackLayer { layer: Some(pcb::Layer::Copper(i)), name: format!("L{}", i + 1), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }
    };
    let b = &mut *s.session.project.boards[0];
    b.stack = pcb::LayerStack { layers: (0..4).map(row).collect() };
    b.nets = ["A", "B"].map(|n| pcb::Net { name: n.into() }).to_vec();
    b.items.extend(items.into_iter().zip(9_001..).map(|((net, kind), id)| pcb::Item { id: Id(id), origin: None, net: Some(pcb::NetId(net)), kind }.into()));
    s.session.edits += 1;
    let tabs = view::board_layers(&s.session.project.boards[0], &[]);
    super::super::sync_layers(&mut s.layers, &mut s.active_layer, tabs, 4);
    s.active_layer = s.layers.iter().position(|l| l.id == pcb::Layer::Copper(now)).unwrap();
    s.tool = Tool::Route { points: vec![], net: None, layer: 0 };
    s
}

/// Where the tests of a route's start click, off every grid.
const PAD: Point = Point { x: 20 * MM + OFF, y: 10 * MM + OFF };

fn pad_at(at: Point, layer: pcb::Layer) -> pcb::Kind {
    let hole = (layer == pcb::Layer::MultiLayer).then_some(pcb::Hole { diameter: 500_000, slot: None, plated: true });
    pcb::Kind::Pad(pcb::Pad { name: "1".into(), at, angle: 0.0, layer, shape: pcb::PadShape::Rect, size: pt(MM, MM), bottom: None, mid: None, expansion: Default::default(), hole, net: None })
}

fn via_at(at: Point, from: u8, to: u8) -> pcb::Kind {
    pcb::Kind::Via(pcb::Via { at, diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(from), to: pcb::Layer::Copper(to), mask: Default::default() })
}

fn track_from(at: Point, layer: u8) -> pcb::Kind {
    pcb::Kind::Track { layer: pcb::Layer::Copper(layer), a: at, b: at + pt(8 * MM, 0), width: 250_000 }
}

/// Click at `raw` with the route tool: the net and layer the track starts with, that layer being
/// the current one too, and the start being where the marker was.
fn started(s: &mut Shell, raw: Point) -> (Option<String>, u8) {
    let marker = s.route_target(raw, 1_000);
    s.tool_click(raw, Click::Left, 1_000);
    let r = s.live.as_ref().expect("a route started").route();
    let pcb::Layer::Copper(n) = r.layer() else { panic!("{:?}", r.layer()) };
    assert_eq!(s.layers[s.active_layer].id, r.layer(), "the current layer");
    assert!(marker.is_none_or(|m| m == r.anchor()), "the marker was at {marker:?}, the start is at {:?}", r.anchor());
    (r.net().and_then(|n| s.session.project.boards[0].net_name(n)).map(str::to_string), n)
}

#[test]
fn a_route_starts_on_a_layer_the_copper_under_the_click_is_on() {
    use pcb::Layer::{Copper, MultiLayer};
    let edge = PAD + pt(400_000, 300_000);
    for (why, planes, items, now, raw, want) in [
        ("a bottom pad", &[][..], vec![(0, pad_at(PAD, Copper(3)))], 0, PAD, ("A", 3)),
        ("a top pad, near its corner", &[], vec![(0, pad_at(PAD, Copper(0)))], 3, edge, ("A", 0)),
        ("a through-hole pad, from the bottom", &[], vec![(0, pad_at(PAD, MultiLayer))], 3, PAD, ("A", 3)),
        ("a through-hole pad, from the inside", &[], vec![(0, pad_at(PAD, MultiLayer))], 1, PAD, ("A", 1)),
        ("a through-hole pad, from a plane", &[2], vec![(0, pad_at(PAD, MultiLayer))], 2, PAD, ("A", 1)),
        ("a blind via, from a layer it is on", &[], vec![(0, via_at(PAD, 0, 1))], 1, PAD, ("A", 1)),
        ("a blind via, from below it", &[], vec![(0, via_at(PAD, 0, 1))], 3, PAD, ("A", 1)),
        ("a blind via down to a plane", &[1], vec![(0, via_at(PAD, 0, 1))], 3, PAD, ("A", 0)),
        ("a buried via, from above it", &[], vec![(0, via_at(PAD, 1, 2))], 0, PAD, ("A", 1)),
        ("a blind via to the plane that is current", &[2], vec![(0, via_at(PAD, 0, 2))], 2, PAD, ("A", 1)),
        ("a plane that is current, a signal layer the via misses as near", &[1, 2], vec![(0, via_at(PAD, 0, 2))], 2, PAD, ("A", 0)),
        ("pads back to back, from the top", &[], vec![(1, pad_at(PAD, Copper(3))), (0, pad_at(PAD, Copper(0)))], 0, PAD, ("A", 0)),
        ("pads back to back, from the bottom", &[], vec![(0, pad_at(PAD, Copper(0))), (1, pad_at(PAD, Copper(3)))], 3, PAD, ("B", 3)),
        ("pads back to back, the other's middle nearer", &[], vec![(1, pad_at(edge, Copper(3))), (0, pad_at(PAD, Copper(0)))], 0, edge, ("A", 0)),
        ("a pad over a blind via that does not reach it", &[], vec![(1, via_at(PAD, 0, 1)), (0, pad_at(PAD, Copper(3)))], 3, PAD, ("A", 3)),
        ("a track's end", &[], vec![(0, track_from(PAD, 3))], 0, PAD, ("A", 3)),
        ("two tracks' ends, one on the current layer", &[], vec![(1, track_from(PAD, 3)), (0, track_from(PAD, 0))], 0, PAD, ("A", 0)),
        ("a track's end on a via", &[], vec![(0, track_from(PAD, 0)), (0, via_at(PAD, 0, 3))], 3, PAD, ("A", 3)),
        ("part way along a track", &[], vec![(0, track_from(PAD, 3))], 0, PAD + pt(4 * MM, 0), ("A", 3)),
    ] {
        let mut s = routing(planes, items, now);
        assert_eq!(started(&mut s, raw), (Some(want.0.to_string()), want.1), "{why}");
    }
}

/// With a layer that is not copper current, copper under the click says where to route, and empty
/// space starts nothing.
#[test]
fn a_route_from_a_layer_without_copper_starts_on_a_pad_but_not_in_empty_space() {
    use pcb::Layer::{Copper, Mechanical, MultiLayer, TopOverlay};
    for (now, layer, want) in [(TopOverlay, Copper(3), 3), (TopOverlay, Copper(0), 0), (TopOverlay, MultiLayer, 0), (Mechanical(1), Copper(3), 3), (Mechanical(1), Copper(0), 0)] {
        let mut s = routing(&[], vec![(0, pad_at(PAD, layer))], 0);
        s.active_layer = s.layers.iter().position(|l| l.id == now).unwrap();
        s.tool_click(PAD + pt(10 * MM, 0), Click::Left, 1_000);
        assert!(s.live.is_none() && matches!(&s.tool, Tool::Route { points, .. } if points.is_empty()), "{now:?}, {layer:?}: empty space");
        assert_eq!((s.layers[s.active_layer].id, s.session.project.boards[0].items.len()), (now, 1), "{now:?}, {layer:?}: nothing drawn");
        assert!(s.notice.starts_with("Pick ") && s.notice.ends_with("is not copper"), "{}", s.notice);
        assert_eq!(started(&mut s, PAD), (Some("A".into()), want), "{now:?}, {layer:?}: the pad");
        assert_eq!(s.notice, "", "{layer:?}");
    }
}

#[test]
fn a_hidden_layer_does_not_pull_a_route_to_it() {
    use pcb::Layer::Copper;
    let hide = |s: &mut Shell, l| s.layers.iter_mut().find(|x| x.id == l).unwrap().visible = false;
    let mut s = routing(&[], vec![(0, pad_at(PAD, Copper(3)))], 0);
    hide(&mut s, Copper(3));
    assert_eq!(started(&mut s, PAD), (None, 0), "a pad on a hidden layer");
    let mut s = routing(&[], vec![(0, via_at(PAD, 0, 1))], 3);
    hide(&mut s, Copper(1));
    assert_eq!(started(&mut s, PAD), (Some("A".into()), 0), "a shown layer comes before a nearer hidden one");
    let mut s = routing(&[], vec![(0, pad_at(PAD, Copper(3)))], 0);
    s.pn.show.single = true;
    assert_eq!(started(&mut s, PAD), (None, 0), "single layer mode");
}

/// Run `f` with Snap To Objects on or off, then back as it was.
fn with_snap_objects(on: bool, f: impl FnOnce()) {
    let snap = super::super::board_props::snap();
    super::super::board_props::SNAP_ONLY.set(Some(super::super::board_props::Snap { objects: on, ..snap }));
    f();
    super::super::board_props::SNAP_ONLY.set(None);
}

fn said_no_copper(s: &Shell) -> bool {
    s.messages.items.iter().any(|m| m.text.contains("No copper here"))
}

#[test]
fn a_route_on_copper_with_snapping_off_does_not_say_there_is_no_copper() {
    use pcb::Layer::Copper;
    with_snap_objects(false, || {
        for (why, items, raw, on_track) in [
            ("a pad", vec![(0, pad_at(PAD, Copper(0)))], PAD, false),
            ("a via", vec![(0, via_at(PAD, 0, 1))], PAD, false),
            ("a track", vec![(0, track_from(PAD, 0))], PAD + pt(4 * MM, 0), true),
        ] {
            let mut s = routing(&[], items, 0);
            let want_start = if on_track { raw } else { s.tool_point(raw, 1_000) };
            assert_eq!(started(&mut s, raw), (Some("A".into()), 0), "{why}");
            let r = s.live.as_ref().expect("a route started").route();
            assert_eq!(r.anchor(), want_start, "{why}: the start stays where it was");
            assert!(!said_no_copper(&s), "{why}: {:?}", s.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
        }
    });
}

#[test]
fn a_free_track_on_an_empty_board_says_it_has_no_net() {
    for objects in [true, false] {
        with_snap_objects(objects, || {
            let mut s = routing(&[], vec![], 0);
            assert_eq!(started(&mut s, PAD), (None, 0), "snapping {objects}");
            assert!(said_no_copper(&s), "snapping {objects}: {:?}", s.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
        });
    }
}

#[test]
fn a_route_on_pour_copper_stays_a_free_track_on_no_net() {
    for objects in [true, false] {
        with_snap_objects(objects, || {
            let mut s = routing(&[], vec![], 0);
            s.session.run("pcb.pour.add", json!({"board": 0, "net": "A", "layer": "top", "points": [[19 * MM, 9 * MM], [21 * MM, 9 * MM], [21 * MM, 11 * MM], [19 * MM, 11 * MM]]})).unwrap();
            assert_eq!(started(&mut s, PAD), (None, 0), "snapping {objects}");
            assert!(said_no_copper(&s), "snapping {objects}: {:?}", s.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
        });
    }
}

#[test]
fn a_pair_starts_on_the_layer_a_single_track_would() {
    for (part, bottom, now, want) in [("RES-0603", true, 0, 3), ("RES-0603", false, 3, 0), ("HDR-1x02-2.54", false, 3, 3)] {
        let mut s = routing(&[], vec![], now);
        for (name, x, turn) in [("J1", 20 * MM, 0), ("J2", 40 * MM, 180)] {
            s.session.run("pcb.place.footprint", json!({"board": 0, "part": part, "at": [x, 20 * MM], "rotation": turn, "designator": name, "bottom": bottom})).unwrap();
        }
        let b = &mut *s.session.project.boards[0];
        b.nets = ["USB_P", "USB_N"].map(|n| pcb::Net { name: n.into() }).to_vec();
        // The pads are on the side of each part that faces the other, in the same order.
        for (c, nets) in b.components.iter_mut().zip([[0, 1], [1, 0]]) {
            for (i, (net, y)) in c.footprint.items.iter_mut().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).zip(nets.into_iter().zip([-MM, MM])) {
                let pcb::Kind::Pad(p) = &mut i.kind else { continue };
                (p.net, p.at) = (Some(pcb::NetId(net)), pt(2 * MM, y));
            }
        }
        s.session.edits += 1;
        let pads = view::pads(&s.session.project.boards[0], &|_| true, &|_| true);
        assert!(s.pair_tool("pcb.route.auto_route.pair"));
        s.tool_click(pads[0].0, Click::Left, 1_000);
        assert_eq!(s.layers[s.active_layer].id, pcb::Layer::Copper(want), "{part}, bottom {bottom}");
        s.tool_click(pads[2].0, Click::Left, 1_000);
        let on: Vec<_> = s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { layer, .. } = i.kind { Some(layer) } else { None }).collect();
        assert!(!on.is_empty() && on.iter().all(|l| *l == pcb::Layer::Copper(want)), "{part}, bottom {bottom}: {on:?}, {:?}", s.messages.last());
    }
}

/// Routing east from (20, 20) with one piece clicked down to (30, 20).
fn going_east() -> Shell {
    let mut s = board();
    s.tool = Tool::Route { points: vec![], net: None, layer: 0 };
    for x in [20, 30] {
        s.tool_click(pt(x * MM, 20 * MM), Click::Left, 1_000);
    }
    assert!(s.live.is_some());
    s
}

#[test]
fn a_click_just_off_the_last_piece_carries_straight_on() {
    let mut s = going_east();
    let off = pt(40 * MM, 20 * MM + 120_000);
    let (at, guides) = s.tool_line(off, 1_000);
    assert_eq!((at.y, guides.len()), (20 * MM, 1), "{at:?}");
    s.tool_click(off, Click::Left, 1_000);
    s.live_finish();
    let tracks: Vec<_> = s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
    assert_eq!(tracks.len(), 1, "one straight line, no bend: {tracks:?}");
    assert!(tracks[0].0.y == 20 * MM && tracks[0].1.y == 20 * MM);
}

#[test]
fn the_pour_panel_offers_and_sets_the_corner_style() {
    let ctx = egui::Context::default();
    let mut s = board();
    s.tool = Tool::Pour { points: vec![] };
    let mut pass = |s: &mut Shell, events: Vec<egui::Event>| super::super::popout::fake::pass(&ctx, events, |ui| s.tool_properties(ui)).0;
    let shown = pass(&mut s, vec![]);
    assert_eq!(s.corner_hold(), Hold::Eighths, "45 degrees stays the default");
    let any = shown.iter().find(|(text, _)| text == "Any").expect("the pour panel offers any angle").1.center();
    for events in super::super::popout::fake::click(any) {
        pass(&mut s, events);
    }
    assert_eq!(s.corner_hold(), Hold::Any, "picking Any frees the corners");
}

#[test]
fn the_magnet_lets_go_outside_its_band_and_with_ctrl() {
    let mut s = going_east();
    let step = super::super::board_props::step();
    // Just outside the band: the point the grid gives, and a bend to it.
    let out = pt(40 * MM, 20 * MM + 260_000);
    let (at, guides) = s.tool_line(out, 1_000);
    assert_eq!((at, guides.len()), (sch_snap::snap(out, step), 0));
    // Behind the last point there is nothing to carry on to.
    assert_eq!(s.tool_line(pt(25 * MM, 20 * MM + 100_000), 1_000).1.len(), 0);
    // It catches a little nearer than it lets go.
    let edge = pt(40 * MM, 20 * MM + 180_000);
    assert_eq!(s.tool_line(edge, 1_000).1.len(), 0, "not caught from outside");
    s.live_move(s.tool_point(pt(40 * MM, 20 * MM), 1_000));
    assert_eq!(s.tool_line(edge, 1_000).1.len(), 1, "held once on the line");
    s.opts.ctrl = true;
    assert_eq!(s.tool_line(pt(40 * MM, 20 * MM + 100_000), 1_000), (pt(40 * MM, 20 * MM + 100_000), vec![]));
}

#[test]
fn a_pair_has_the_same_magnet_straight_on() {
    let mut s = board();
    s.session.project.boards[0].nets = ["D+", "D-"].iter().map(|n| pcb::Net { name: (*n).into() }).collect();
    for (net, y) in [("D+", 20_400_000), ("D-", 19_600_000)] {
        s.session.run("pcb.place.via", json!({"board": 0, "at": [10 * MM, y], "diameter": "0.5mm", "hole": "0.25mm", "net": net})).unwrap();
    }
    s.pair_tool("pcb.route.diff_pair");
    s.pair_begin(pt(10 * MM, 20_400_000));
    s.pair_move(pt(20 * MM, 20 * MM));
    assert!(s.pair_click(pt(20 * MM, 20 * MM), pt(20 * MM, 20 * MM), Click::Left, 1_000));
    let off = pt(30 * MM, 20 * MM + 120_000);
    let (at, guides) = s.tool_line(off, 1_000);
    assert_eq!((at.y, guides.len()), (20 * MM, 1), "{at:?}");
    s.pair_move(at);
    assert!(s.pair_click(off, at, Click::Left, 1_000));
    s.pair_finish();
}
