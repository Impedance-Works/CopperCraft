//! Dragging one via of a differential pair takes the other half's via along at the same spacing,
//! the tracks of both following on every layer.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, mm, pt, segment_distance};
use coppercraft_model::pcb::{Kind, Layer};
use serde_json::{Value, json};

const NETS: [&str; 2] = ["USB_P", "USB_N"];
/// The vias are 30 mil apart, each half a spacing off the middle.
const HALF: f64 = 0.381;
const DIAMETER: f64 = 0.5;
const WIDTH: f64 = 0.2;

fn line(s: &mut Session, net: &str, layer: u8, pts: &[(f64, f64)]) {
    let pts: Vec<_> = pts.iter().map(|p| json!([mm(p.0), mm(p.1)])).collect();
    s.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": pts, "width": mm(WIDTH), "net": net})).unwrap();
}

/// A pair coming in from the left on the top layer and going on to the right on the bottom one, with
/// their two vias; the vias' ids.
fn board() -> (Session, [u64; 2]) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-20mm", "-20mm"], "b": ["20mm", "20mm"]})).unwrap();
    let ids = [0, 1].map(|k| {
        let side = [1.0, -1.0][k];
        let (near, out) = (0.175 * side, HALF * side);
        let lead = HALF - 0.175;
        line(&mut s, NETS[k], 0, &[(-5.0, near), (-lead, near), (0.0, out)]);
        line(&mut s, NETS[k], 1, &[(0.0, out), (lead, near), (5.0, near)]);
        s.run("pcb.place.via", json!({"board": 0, "at": [0, mm(out)], "diameter": mm(DIAMETER), "hole": "0.25mm", "net": NETS[k]})).unwrap()["id"].as_u64().unwrap()
    });
    (s, ids)
}

fn drag(s: &mut Session, id: u64, d: (f64, f64), pair: Option<bool>) -> Value {
    let mut p = json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": mm(d.0), "dy": mm(d.1)});
    if let Some(pair) = pair {
        p["pair"] = json!(pair);
    }
    s.run("pcb.drag", p).unwrap()
}

fn at(s: &Session, id: u64) -> Point {
    let found = s.project.boards[0].items.iter().find(|i| i.id.0 == id).map(|i| &i.kind);
    let Some(Kind::Via(v)) = found else { panic!("no via {id}") };
    v.at
}

/// The tracks of net `k` on `layer`.
fn tracks(s: &Session, k: usize, layer: Layer) -> Vec<(Point, Point)> {
    let b = &s.project.boards[0];
    let net = b.net(NETS[k]);
    b.items.iter().filter(|i| i.net == net).filter_map(|i| if let Kind::Track { layer: l, a, b, .. } = i.kind { (l == layer).then_some((a, b)) } else { None }).collect()
}

/// Both nets still end on their via on both layers at 0, 45 and 90 degrees, and keep the clearance.
fn sound(s: &Session, vias: [u64; 2]) {
    for layer in [Layer::Copper(0), Layer::Copper(1)] {
        for (k, &via) in vias.iter().enumerate() {
            let t = tracks(s, k, layer);
            assert!(t.iter().any(|&(a, b)| a == at(s, via) || b == at(s, via)), "{} does not end on its via on {layer:?}: {t:?}", NETS[k]);
            for (a, b) in t {
                let v = b - a;
                assert!(v.x.abs() <= 10 || v.y.abs() <= 10 || (v.x.abs() - v.y.abs()).abs() <= 10, "{a:?} {b:?}");
            }
        }
        for (a, b) in tracks(s, 0, layer) {
            for (c, d) in tracks(s, 1, layer) {
                assert!(segment_distance(a, b, c, d) >= (mm(WIDTH) + mm(0.15)) as f64 - 1000.0, "{a:?} {b:?} against {c:?} {d:?}");
            }
        }
    }
}

#[test]
fn the_other_via_of_the_pair_comes_along() {
    for picked in [0, 1] {
        let (mut s, vias) = board();
        let was = vias.map(|v| at(&s, v));
        let before = s.project.boards[0].clone();
        let out = drag(&mut s, vias[picked], (0.4, 0.3), None);
        let d = pt(mm(0.4), mm(0.3));
        assert_eq!(vias.map(|v| at(&s, v)), was.map(|p| p + d), "{out}");
        assert_eq!(out["pair"], "USB", "{out}");
        sound(&s, vias);
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.boards[0], before);
    }
}

#[test]
fn pair_false_moves_one_via_alone() {
    let (mut s, vias) = board();
    let was = vias.map(|v| at(&s, v));
    drag(&mut s, vias[0], (0.0, 1.0), Some(false));
    assert_eq!(vias.map(|v| at(&s, v)), [was[0] + pt(0, mm(1.0)), was[1]]);
}

#[test]
fn both_stop_at_the_last_place_the_other_via_has_room() {
    let (mut s, vias) = board();
    let was = vias.map(|v| at(&s, v));
    // Copper of another net below the pair, in the way of the other half's via.
    s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [[mm(-2.0), mm(-1.5)], [mm(2.0), mm(-1.5)]], "width": mm(WIDTH), "net": "GND"})).unwrap();
    let out = drag(&mut s, vias[0], (0.0, -2.0), None);
    let now = vias.map(|v| at(&s, v));
    assert_eq!(now[0] - now[1], was[0] - was[1], "{out}");
    // The via's edge, the clearance and half the track short of the other net's line.
    let stop = mm(-1.5) + mm(DIAMETER / 2.0 + 0.15 + WIDTH / 2.0);
    assert!((now[1].y - stop).abs() <= 20_000, "{} not {stop}: {out}", now[1].y);
    assert!(out["note"].as_str().is_some_and(|n| n.starts_with("stopped short")), "{out}");
    sound(&s, vias);
}

#[test]
fn a_via_in_the_way_stops_both_and_ignoring_obstacles_goes_through() {
    let (mut s, vias) = board();
    let was = vias.map(|v| at(&s, v));
    s.run("pcb.place.via", json!({"board": 0, "at": [0, mm(-2.0)], "diameter": mm(DIAMETER), "hole": "0.25mm", "net": "GND"})).unwrap();
    // Both picked is the same drag as one.
    let items: Vec<_> = vias.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    let out = s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": mm(-2.0)})).unwrap();
    let now = vias.map(|v| at(&s, v));
    assert_eq!(now[0] - now[1], was[0] - was[1], "{out}");
    let stop = mm(-2.0) + mm(DIAMETER + 0.15);
    assert!((now[1].y - stop).abs() <= 20_000, "{} not {stop}: {out}", now[1].y);
    s.run("edit.undo", json!({})).unwrap();
    s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": mm(-2.0), "mode": "ignore"})).unwrap();
    assert_eq!(vias.map(|v| at(&s, v)), was.map(|p| p + pt(0, mm(-2.0))));
}
