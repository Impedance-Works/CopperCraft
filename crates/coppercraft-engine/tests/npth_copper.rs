//! Gerber, DRC and pours agree on which layers a pad with a hole has copper on.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, mm, pt};
use coppercraft_model::pcb::{Hole, Item, Kind, Layer, Net, NetId, Pad, PadShape, Stripped};
use serde_json::json;

const AT: Point = Point { x: 10_000_000, y: 10_000_000 };
const PAD: NetId = NetId(0);
const OTHER: NetId = NetId(1);

/// A point `r` mm from the pad's middle at `angle`. At 1.95 mm and 45 degrees it is well clear of
/// the 3 mm hole, but on the corner of even a 3 mm square pad.
fn near(r: f64, angle: f64) -> Point {
    Point::polar(AT, mm(r), angle)
}

/// Four layers, and a square pad of these sizes in mm (top, inner, bottom) round a 3 mm hole, with
/// no shape on the layers `removed`.
fn session(sizes: [f64; 3], plated: bool, removed: &[u8]) -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
    let id = s.project.new_id();
    let b = &mut s.project.boards[0];
    b.nets = ["A", "B"].map(|n| Net { name: n.into() }).into();
    let [top, mid, bottom] = sizes.map(|x| pt(mm(x), mm(x)));
    let shape = PadShape::Rect;
    let hole = Some(Hole { diameter: mm(3.0), slot: None, plated });
    let pad = Pad { name: "1".into(), at: AT, angle: 0.0, layer: Layer::MultiLayer, shape, size: top, bottom: Some((shape, bottom)), mid: Some((shape, mid)), mid_layers: None, expansion: Default::default(), hole, net: Some(PAD) };
    b.items = vec![Item { id, origin: None, net: Some(PAD), kind: Kind::Pad(pad) }.into()];
    if !removed.is_empty() {
        b.stripped = vec![Stripped { id, pad: None, layers: removed.iter().map(|l| Layer::Copper(*l)).collect() }];
    }
    s
}

/// The layers the Gerbers have the pad on.
fn gerber(s: &Session) -> Vec<bool> {
    let files = coppercraft_gerber::render(&s.project.boards[0], &Default::default());
    let on = |name: &str| files.iter().find(|f| f.0.contains(name)).unwrap_or_else(|| panic!("no {name}")).1.contains("D03*");
    ["F_Cu", "In1", "In2", "B_Cu"].map(on).into()
}

/// The layers where DRC finds other copper too close to the pad.
fn drc(s: &Session) -> Vec<bool> {
    drc_at(s, 1.95)
}

/// The layers where DRC finds other copper `r` mm from the pad's middle too close.
fn drc_at(s: &Session, r: f64) -> Vec<bool> {
    let close = |l: u8| {
        let mut s = coppercraft_engine::session_with(s.project.clone());
        let id = s.project.new_id();
        let kind = Kind::Track { layer: Layer::Copper(l), a: near(r, 45.0), b: near(r + 0.01, 45.0), width: mm(0.1) };
        s.project.boards[0].items.push(Item { id, origin: None, net: Some(OTHER), kind }.into());
        let r = s.run("pcb.drc", json!({"board": 0})).unwrap();
        r["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "clearance" || v["kind"] == "short")
    };
    (0..4).map(close).collect()
}

/// Whether the fill of a pour on `net` holds all of `points`, on each layer.
fn filled(s: &Session, net: &str, points: &[Point]) -> Vec<bool> {
    let mut s = coppercraft_engine::session_with(s.project.clone());
    for l in 0..4 {
        s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": l, "points": [["1mm", "1mm"], ["19mm", "1mm"], ["19mm", "19mm"], ["1mm", "19mm"]], "settings": {"clearance": "0.2mm", "remove_islands": false}})).unwrap();
    }
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    let fills = s.project.boards[0].items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some(&p.fill) } else { None });
    fills.map(|f| points.iter().all(|q| f.iter().any(|p| p.contains(*q)))).collect()
}

/// The pad has copper on the layers `want`, top to bottom, wherever one looks.
fn agree(s: &Session, want: [bool; 4]) {
    let pours: Vec<bool> = filled(s, "B", &[near(1.95, 45.0)]).iter().map(|f| !f).collect();
    assert_eq!([("gerber", gerber(s)), ("drc", drc(s)), ("pours", pours)], ["gerber", "drc", "pours"].map(|n| (n, want.to_vec())));
    // A pour on the pad's own net runs right up to a bare hole's clearance: no pad, no thermal.
    let round: Vec<Point> = (0..24).map(|i| near(1.95, f64::from(i) * 15.0)).collect();
    assert_eq!(filled(s, "A", &round), want.map(|w| !w), "pours on the pad's net");
}

#[test]
fn an_unplated_pad_no_bigger_than_its_hole_has_no_copper() {
    agree(&session([3.0; 3], false, &[]), [false; 4]);
}

#[test]
fn an_unplated_pad_is_compared_with_its_hole_on_each_layer() {
    agree(&session([3.0, 3.0, 5.0], false, &[]), [false, false, false, true]);
    agree(&session([5.0, 3.0, 3.0], false, &[]), [true, false, false, false]);
    agree(&session([3.0, 5.0, 3.0], false, &[]), [false, true, true, false]);
}

#[test]
fn an_unplated_pad_has_no_copper_where_its_shape_is_removed() {
    agree(&session([5.0; 3], false, &[1]), [true, false, true, true]);
}

#[test]
fn a_plated_pad_has_copper_except_where_its_shape_is_removed() {
    let s = session([5.0; 3], true, &[1, 2]);
    assert_eq!((gerber(&s), drc(&s)), (vec![true, false, false, true], vec![true, false, false, true]));
    assert_eq!(filled(&s, "B", &[near(1.95, 45.0)]), [false, true, true, false]);
    // Where the shape is removed, the hole still keeps its clearance.
    assert_eq!((filled(&s, "B", &[near(1.65, 45.0)]), drc_at(&s, 1.6)), (vec![false; 4], vec![true; 4]));
    assert_eq!(filled(&s, "B", &[near(1.75, 45.0)]), [false, true, true, false]);
    assert_eq!(gerber(&session([3.0; 3], true, &[])), [true; 4]);
    assert_eq!(drc(&session([3.0; 3], true, &[])), [true; 4]);
}
