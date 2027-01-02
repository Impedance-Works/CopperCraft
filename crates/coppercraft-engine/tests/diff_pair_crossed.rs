//! pcb.route.diff_pair onto pads with P and N the other way round: why it finds no room.

use crate::diff_pair::{p, session};
use coppercraft_engine::Session;
use coppercraft_model::pcb::{Edge, Kind};
use serde_json::json;

/// J1 to U1, with U1's D+ and D- changing places when `crossed`, on a board as wide as the
/// other test's or (`narrow`) one the pair has no room to loop round on.
fn board(crossed: bool, narrow: bool) -> Session {
    let mut s = session();
    let b = &mut s.project.boards[0];
    let u1 = b.components.iter_mut().find(|c| c.designator == "U1").unwrap();
    let items = &mut u1.footprint.items;
    let at: Vec<_> = items.iter().map(|i| match &i.kind { Kind::Pad(p) => p.at, _ => unreachable!() }).collect();
    for (i, from) in [(1, 2), (2, 1)] {
        let Kind::Pad(pad) = &mut items[i].kind else { unreachable!() };
        pad.at = at[if crossed { from } else { i }];
    }
    if narrow {
        let c = [p(0.0, 9.0), p(30.0, 9.0), p(30.0, 11.0), p(0.0, 11.0)];
        b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    }
    s
}

fn route(s: &mut Session) -> Result<serde_json::Value, String> {
    s.run("pcb.route.diff_pair", json!({"from": ["J1.2", "J1.3"], "to_points": [["U1.2", "U1.3"]]})).map_err(|e| e.to_string())
}

#[test]
fn crossed_pads_with_no_room_to_turn_over_are_named() {
    let mut s = board(true, true);
    let was = s.project.boards[0].clone();
    let e = route(&mut s).unwrap_err();
    assert!(e.contains("Pad U1-2 (D+)") && e.contains("Pad U1-3 (D-)") && e.contains("the other way round"), "{e}");
    assert_eq!(s.project.boards[0], was);
}

#[test]
fn crossed_pads_with_room_are_routed() {
    route(&mut board(true, false)).unwrap();
}

#[test]
fn uncrossed_pads_with_no_room_are_not_called_crossed() {
    // A wall of board edge stands between them, with a slot too narrow for a pair.
    let mut s = board(false, true);
    let b = &mut s.project.boards[0];
    let c = [p(0.0, 9.0), p(14.0, 9.0), p(14.0, 9.9), p(16.0, 9.9), p(16.0, 9.0), p(30.0, 9.0), p(30.0, 11.0), p(16.0, 11.0), p(16.0, 10.1), p(14.0, 10.1), p(14.0, 11.0), p(0.0, 11.0)];
    b.outline = (0..c.len()).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % c.len()] }).collect();
    let e = route(&mut s).unwrap_err();
    assert!(e.contains("could not reach") && e.contains("blocked by") && !e.contains("the other way round"), "{e}");
}
