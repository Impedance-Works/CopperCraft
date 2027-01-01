//! A layer change in a pair steered by hand: the two vias ride with the pointer and a click places
//! them where they are shown. The places are areas of the public `examples/pair-test` board.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use coppercraft_engine::commands::pcb_pair::Steering;
use coppercraft_model::geom::{Point, mm};
use coppercraft_model::pcb::{Kind, Layer};
use coppercraft_route::{InteractivePair, PairStart, SteerOptions};
use serde_json::{Value, json};

use crate::diff_pair::p;

const BOTTOM: Layer = Layer::Copper(3);
/// In the open, beside a part and among the pads of a BGA: where the pair starts, its one corner,
/// and where the vias are swept.
const PLACES: [(&str, [(f64, f64); 3]); 3] = [
    ("open", [(72.0, 5.4), (84.0, 5.4), (96.0, 5.4)]),
    ("near a part", [(40.5, 30.815), (42.0, 33.0), (45.0, 37.0)]),
    ("BGA", [(76.0, 25.6), (77.0, 25.6), (78.5, 24.5)]),
];

fn board() -> coppercraft_engine::Session {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/pair-test/design.json");
    let mut script: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    // The script saves as it goes: into a folder of this test's own.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("coppercraft-ride-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
    for c in script.iter_mut().filter(|c| c["command"] == "project.save") {
        c["params"] = json!({"path": dir.join("design.ccprj")});
    }
    let mut s = coppercraft_engine::session();
    for c in &script {
        s.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
    s
}

/// The pair from `place` with its corner clicked.
fn started(s: &coppercraft_engine::Session, place: [(f64, f64); 3]) -> Steering {
    let [(x, y), (u, v), _] = place;
    let r = InteractivePair::start(&s.project.boards[0], &PairStart::At(p(x, y)), None, SteerOptions::default()).unwrap();
    let mut t = Steering::new(r);
    assert!(t.click(p(u, v)));
    t
}

fn spots(t: &Steering) -> Option<[Point; 2]> {
    t.pair().riding().filter(|r| r.2.is_none()).map(|r| r.1)
}

#[test]
fn a_small_pointer_move_moves_the_vias_a_little() {
    let s = board();
    for (name, place) in PLACES {
        for (dx, dy) in [(1, 0), (0, 1)] {
            let (cx, cy) = place[2];
            let at = |i: i64| p(cx, cy) + Point { x: (i - 20) * mm(0.05) * dx, y: (i - 20) * mm(0.05) * dy };
            let mut t = started(&s, place);
            t.show(at(0));
            t.ride(BOTTOM).unwrap();
            let (mut jumps, mut red, mut last) = (vec![], 0, None::<[Point; 2]>);
            for i in 0..41 {
                t.ride_to(at(i));
                let now = spots(&t);
                match (last, now) {
                    (Some(w), Some(n)) => jumps.push(w[0].distance(n[0]).max(w[1].distance(n[1])) as i64),
                    (_, None) => red += 1,
                    _ => {}
                }
                if let Some([a, b]) = now {
                    let off = Point { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }.distance(at(i));
                    assert!(off <= mm(0.301) as f64, "{name}: the vias sit {off} nm off the pointer");
                }
                last = now;
            }
            jumps.sort_unstable();
            let way = if dx == 1 { "across" } else { "up" };
            assert!(red <= 1, "{name} {way}: no room at {red} of 41 places");
            assert!(jumps[jumps.len() / 2] <= mm(0.051), "{name} {way}: median step {}", jumps[jumps.len() / 2]);
            assert!(*jumps.last().unwrap() <= mm(0.32), "{name} {way}: largest step {}", jumps.last().unwrap());
            assert!(jumps.iter().filter(|j| **j > mm(0.15)).count() <= 1, "{name} {way}: {jumps:?}");
        }
    }
}

#[test]
fn a_click_keeps_the_vias_where_they_were_shown_and_the_command_lays_them_again() {
    let mut s = board();
    let (_, place) = PLACES[0];
    let mut t = started(&s, place);
    t.show(p(96.0, 5.4));
    t.ride(BOTTOM).unwrap();
    t.ride_to(p(96.0, 5.4));
    let shown = spots(&t).unwrap();
    assert!(t.ride_place());
    assert_eq!(t.pair().layer(), BOTTOM);
    assert!(t.pair().riding().is_none());
    let stops = t.stops().to_vec();
    let from = json!([mm(place[0].0), mm(place[0].1)]);
    s.run("pcb.route.diff_pair", json!({"from": from, "to_points": stops, "partial": true})).unwrap();
    let vias: Vec<Point> = s.project.boards[0].items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect();
    assert!(shown.iter().all(|at| vias.contains(at)), "shown {shown:?}, placed {vias:?}");
}

#[test]
fn just_after_the_vias_the_pair_leaves_straight_on() {
    let s = board();
    let mut t = started(&s, PLACES[0].1);
    t.show(p(96.0, 5.4));
    t.ride(BOTTOM).unwrap();
    t.ride_to(p(96.0, 5.4));
    assert!(t.ride_place());
    // A little to one side of the vias: no hook off towards the pointer.
    let head = t.show(p(96.5, 5.65));
    let end = t.pair().anchor();
    assert!(head.end.y == end.y && head.end.x > end.x, "from {end:?} the head went to {:?}", head.end);
}

#[test]
fn no_room_places_nothing_and_the_same_layer_takes_the_vias_off() {
    let s = board();
    let mut t = started(&s, PLACES[0].1);
    let anchor = t.pair().anchor();
    // On an obstacle pad.
    t.show(p(98.0, 4.2));
    t.ride(BOTTOM).unwrap();
    t.ride_to(p(98.0, 4.2));
    let (_, _, blocked) = t.pair().riding().unwrap();
    assert!(blocked.is_some_and(|b| b.at.is_some()), "no reason to show");
    assert!(!t.ride_place());
    assert_eq!((t.pair().layer(), t.stops().len()), (Layer::Copper(0), 1));
    t.ride(Layer::Copper(0)).unwrap();
    assert!(t.pair().riding().is_none());
    assert_eq!(t.pair().anchor(), anchor);
}
