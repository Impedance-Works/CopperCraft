//! What a drag of a pair with length matching bumps may never do (#1194): make a new fault, short or
//! narrower gap, pull a via or branch off, take a real turn for a bump, or depend on which half was
//! picked first.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, mm, segment_distance};
use coppercraft_model::pcb::{Board, Kind};
use serde_json::{Value, json};
use std::collections::BTreeMap;

use crate::variant_identity::Rng;

type Mm = (f64, f64);
const NETS: [&str; 2] = ["USB_P", "USB_N"];

fn empty() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-20mm", "-20mm"], "b": ["20mm", "20mm"]})).unwrap();
    s
}

fn line(s: &mut Session, net: &str, pts: &[Mm]) -> Vec<u64> {
    wide(s, net, 0.2, pts)
}

fn wide(s: &mut Session, net: &str, width: f64, pts: &[Mm]) -> Vec<u64> {
    let pts: Vec<_> = pts.iter().map(|p| json!([mm(p.0), mm(p.1)])).collect();
    let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": pts, "width": mm(width), "net": net})).unwrap();
    r["ids"].as_array().unwrap().iter().map(|i| i.as_u64().unwrap()).collect()
}

fn arc(s: &mut Session, net: &str, c: Mm, r: f64, from: f64, to: f64) {
    s.run("pcb.place.arc", json!({"board": 0, "layer": 0, "centre": [mm(c.0), mm(c.1)], "radius": mm(r), "start": from, "end": to, "width": "0.2mm", "net": net})).unwrap();
}

fn pad(s: &mut Session, net: &str, at: Mm, size: f64) {
    s.run("pcb.place.pad", json!({"board": 0, "at": [mm(at.0), mm(at.1)], "size": [mm(size), mm(size)], "name": "1", "net": net})).unwrap();
}

fn via(s: &mut Session, net: &str, at: Mm) {
    // Small enough to keep the rule's 0.15 mm to the other half, 0.4 mm away.
    s.run("pcb.place.via", json!({"board": 0, "at": [mm(at.0), mm(at.1)], "diameter": "0.3mm", "hole": "0.15mm", "net": net})).unwrap();
}

fn drag(s: &mut Session, ids: &[u64], dy: f64, mode: Option<&str>) -> Value {
    let items: Vec<_> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    let mut p = json!({"items": items, "dx": 0, "dy": mm(dy)});
    if let Some(m) = mode {
        p["mode"] = json!(m);
    }
    s.run("pcb.drag", p).unwrap()
}

/// The copper of `net` as lines, vias as dots.
fn copper(b: &Board, net: &str) -> Vec<(Point, Point)> {
    b.items.iter().filter(|i| i.net == b.net(net)).flat_map(|i| match &i.kind {
        Kind::Track { a, b, .. } => vec![(*a, *b)],
        Kind::Arc { arc, .. } => arc.flatten(50).windows(2).map(|w| (w[0], w[1])).collect(),
        Kind::Via(v) => vec![(v.at, v.at)],
        _ => vec![],
    }).collect()
}

fn gap(b: &Board) -> f64 {
    let [p, n] = NETS.map(|net| copper(b, net));
    p.iter().flat_map(|p| n.iter().map(|n| segment_distance(p.0, p.1, n.0, n.1))).fold(f64::INFINITY, f64::min)
}

/// How many faults of each kind the check finds, less the rules for length.
fn faults(s: &mut Session) -> BTreeMap<String, usize> {
    let r = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let mut out = BTreeMap::new();
    for v in r["violations"].as_array().unwrap() {
        *out.entry(v["kind"].as_str().unwrap().to_string()).or_default() += 1;
    }
    out
}

fn worse(was: &BTreeMap<String, usize>, now: &BTreeMap<String, usize>) -> bool {
    ["clearance", "short", "unrouted", "edge_clearance", "keep_out"].iter().any(|k| now.get(*k) > was.get(*k))
}

/// The ends of the net's tracks, arcs and vias that nothing else of the net touches.
fn loose(b: &Board, net: &str) -> Vec<Point> {
    let lines: Vec<Vec<(Point, Point)>> = b.items.iter().filter(|i| i.net == b.net(net)).map(|i| match &i.kind {
        Kind::Track { a, b, .. } => vec![(*a, *b)],
        Kind::Arc { arc, .. } => vec![(arc.start_point(), arc.start_point()), (arc.end_point(), arc.end_point())],
        Kind::Via(v) => vec![(v.at, v.at)],
        Kind::Pad(p) => vec![(p.at, p.at)],
        _ => vec![],
    }).collect();
    let met = |k: usize, q: Point| lines.iter().enumerate().any(|(j, l)| j != k && l.iter().any(|l| segment_distance(q, q, l.0, l.1) <= 4.0));
    let mut one: Vec<Point> = lines.iter().enumerate().flat_map(|(k, l)| l.iter().flat_map(|l| [l.0, l.1]).filter(|q| !met(k, *q)).collect::<Vec<_>>()).collect();
    one.sort_by_key(|p| (p.x, p.y));
    one.dedup();
    one
}

fn zero_length(b: &Board) -> usize {
    b.items.iter().filter(|i| matches!(i.kind, Kind::Track { a, b, .. } if a == b)).count()
}

/// Every track and arc by its ends, whatever its id.
fn drawn(b: &Board) -> Vec<String> {
    let mut all: Vec<String> = b.items.iter().map(|i| format!("{:?} {:?}", i.net, i.kind)).collect();
    all.sort();
    all
}

/// Drag, and check what must hold after any drag of a pair with bumps.
fn safe(s: &mut Session, ids: &[u64], dy: f64, mode: Option<&str>) -> Value {
    let (was, before) = (s.project.boards.clone(), faults(s));
    let r = drag(s, ids, dy, mode);
    let now = &s.project.boards[0];
    assert!(gap(now) >= gap(&was[0]) - 10.0, "gap {} was {}: {r}", gap(now), gap(&was[0]));
    assert_eq!(zero_length(now), 0, "{r}");
    for net in NETS {
        assert_eq!(loose(&was[0], net).len(), loose(now, net).len(), "{net}: {r}");
    }
    if r["moved"] == 0 {
        assert_eq!(s.project.boards, was, "{r}");
        assert!(r["note"].as_str().is_some_and(|n| n.len() > 20), "says why: {r}");
    }
    let after = faults(s);
    let mut told = || s.run("pcb.drc", json!({"board": 0})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| ["clearance", "short", "unrouted", "edge_clearance", "keep_out"].contains(&v["kind"].as_str().unwrap())).map(|v| v["message"].to_string()).collect::<Vec<_>>();
    assert!(!worse(&before, &after), "{:?} {before:?} became {after:?}: {r}", told());
    r
}

/// P straight at y = 0 and N at -0.4 with a half circle of 1 mm radius down.
fn round_bump() -> (Session, u64) {
    let mut s = empty();
    let p = line(&mut s, "USB_P", &[(-9.0, 0.0), (9.0, 0.0)])[0];
    line(&mut s, "USB_N", &[(-9.0, -0.4), (-1.0, -0.4)]);
    line(&mut s, "USB_N", &[(1.0, -0.4), (9.0, -0.4)]);
    arc(&mut s, "USB_N", (0.0, -0.4), 1.0, 180.0, 360.0);
    (s, p)
}

#[test]
fn an_arc_in_a_bump_stops_at_a_pad() {
    for mode in [None, Some("shove"), Some("stop"), Some("walkaround")] {
        let (mut s, p) = round_bump();
        pad(&mut s, "X", (0.0, -2.0), 0.5);
        let r = safe(&mut s, &[p], -0.3, mode);
        // 0.25 mm from the arc to the pad: it goes on until the gap the rules ask for.
        assert!(r["note"].as_str().is_some_and(|n| n.contains("pad")), "{r}");
        // Away from it nothing is in the way.
        let (mut s, p) = round_bump();
        pad(&mut s, "X", (0.0, -2.0), 0.5);
        let r = safe(&mut s, &[p], 0.8, mode);
        assert!(r["note"].is_null() && r["moved"] == 4, "{r}");
    }
}

#[test]
fn an_arc_in_a_bump_pushes_what_can_move() {
    let (mut s, p) = round_bump();
    line(&mut s, "X", &[(-6.0, -1.8), (6.0, -1.8)]);
    let r = safe(&mut s, &[p], -0.5, Some("shove"));
    assert_eq!((&r["moved"], r["note"].is_null()), (&json!(4), true), "{r}");
    assert!(r["pushed"].as_u64() > Some(0), "{r}");
}

/// Where both halves leave the line at once, away from each other or one inside the other, no piece of
/// either, picked alone or with one of the other half, may be dragged into a fault or a narrower gap.
#[test]
fn bumps_opposite_or_inside_each_other_keep_the_rules() {
    let opposite = ([(-6.0, 0.0), (-6.0, 0.6), (-5.0, 0.6), (-5.0, 0.0)], [(-6.0, -0.4), (-6.0, -1.0), (-5.0, -1.0), (-5.0, -0.4)]);
    let nested = ([(-3.0, 0.0), (-3.0, 0.9), (1.0, 0.9), (1.0, 0.0)], [(-2.6, -0.4), (-2.6, 0.5), (0.6, 0.5), (0.6, -0.4)]);
    for (p, n) in [opposite, nested] {
        let path = |y: f64, mid: [Mm; 4]| [&[(-9.0, y)][..], &mid, &[(9.0, y)]].concat();
        let mut s = empty();
        let ids = [line(&mut s, NETS[0], &path(0.0, p)), line(&mut s, NETS[1], &path(-0.4, n))];
        let was = s.project.boards.clone();
        let mut moved = 0;
        for mode in [None, Some("stop"), Some("shove")] {
            for dy in [0.7, -0.7] {
                for k in 0..5 {
                    for picks in [vec![ids[0][k]], vec![ids[1][k]], vec![ids[0][k], ids[1][k]], vec![ids[0][k], ids[1][4 - k]]] {
                        s.project.boards = was.clone();
                        moved += usize::from(safe(&mut s, &picks, dy, mode)["moved"] != 0);
                    }
                }
            }
        }
        assert!(moved > 40, "most of them can move: {moved}");
    }
}

/// P with a branch or a via at x = 0; N straight below with a square bump from `x0` to `x1`.
fn held(branch: bool, x0: f64, x1: f64) -> (Session, Vec<u64>, Vec<u64>) {
    let mut s = empty();
    let p = line(&mut s, "USB_P", &[(-9.0, 0.0), (-0.8, 0.0), (0.0, 0.0), (9.0, 0.0)]);
    if branch { drop(line(&mut s, "USB_P", &[(0.0, 0.0), (0.0, 3.0)])) } else { via(&mut s, "USB_P", (0.0, 0.0)) }
    let n = line(&mut s, "USB_N", &[(-9.0, -0.4), (x0, -0.4), (x0, -1.2), (x1, -1.2), (x1, -0.4), (9.0, -0.4)]);
    (s, p, n)
}

/// The fixed point of P in `held`: the via's centre or the foot of the branch on the straight track.
fn fixed_point(b: &Board, branch: bool) -> Option<Point> {
    let net = b.net(NETS[0]);
    b.items.iter().find_map(|i| {
        if i.net != net {
            return None;
        }
        match &i.kind {
            Kind::Via(v) if !branch => Some(v.at),
            Kind::Track { a, b: e, .. } if branch && a.x == e.x => Some(if a.y <= e.y { *a } else { *e }),
            _ => None,
        }
    })
}

#[test]
fn a_via_or_branch_across_from_a_bump_stops_the_drag() {
    for branch in [true, false] {
        for dy in [0.5, -0.5] {
            for half in 0..2 {
                let (mut s, p, n) = held(branch, -1.0, 1.0);
                let r = safe(&mut s, &[[p[2], n[4]][half]], dy, None);
                assert_eq!(r["moved"], 0, "{r}");
                assert!(r["note"].as_str().unwrap().contains("bump"), "{r}");
            }
        }
    }
}

#[test]
fn nothing_past_a_via_or_branch_moves_on_either_half() {
    for branch in [true, false] {
        for dy in [0.5, -0.5] {
            for half in 0..2 {
                let (mut s, p, n) = held(branch, 3.0, 4.0);
                let was = s.project.boards[0].clone();
                // P's piece right of x = 0, or N's past the bump; N's one long piece is cut there.
                let r = safe(&mut s, &[[p[2], n[4]][half]], dy, None);
                assert!(r["moved"].as_u64() > Some(0) && r["note"].is_null(), "{branch} {dy}: {r}");
                let now = &s.project.boards[0];
                for net in NETS {
                    let left = |b: &Board| -> f64 { copper(b, net).iter().filter(|l| l.0.y == l.1.y && l.0.y == copper(&was, net)[0].0.y).map(|l| (l.0.x.min(0) - l.1.x.min(0)).abs() as f64).sum() };
                    assert_eq!(left(now), 9e6, "{net} stays as it was up to x = 0: {r}");
                }
                // The far end has moved the whole way, the bump with it.
                let top = |b: &Board| copper(b, "USB_N").iter().map(|l| l.0.y.min(l.1.y)).min().unwrap();
                assert_eq!(top(now) - top(&was).min(0), mm(dy), "{r}");
            }
        }
    }
}

/// A via or branch at the end of the stretch is fixed: a paired drag either refuses safely or moves
/// the rest of the pair while the via or branch stays put, DRC does not get worse, and one undo puts
/// the whole board back (#1197).
#[test]
fn a_drag_at_a_fixed_via_or_branch_endpoint_refuses_or_keeps_it_still() {
    let (mut moved, mut refused) = (0, 0);
    for branch in [true, false] {
        for (x0, x1) in [(-1.0, 1.0), (3.0, 4.0)] {
            for half in 0..2 {
                for dy in [0.5, -0.5] {
                    let (mut s, p, n) = held(branch, x0, x1);
                    let was = s.project.boards.clone();
                    let undo = s.undo.len();
                    let end = fixed_point(&was[0], branch);
                    let what = format!("branch {branch}, bump {x0}..{x1}, half {half}, dy {dy}");
                    assert_eq!(end.map(|q| (q.x, q.y)), Some((0, 0)), "{what}");
                    // `safe` also refuses a move that narrows the gap, loosens an end or worsens DRC.
                    let r = safe(&mut s, &[[p[2], n[4]][half]], dy, None);
                    let now = &s.project.boards[0];
                    assert_eq!(fixed_point(now, branch), end, "{what}: {r}");
                    if r["moved"] == 0 {
                        assert_eq!(s.project.boards, was, "{what}: {r}");
                        assert_eq!(s.undo.len(), undo, "{what}: a refusal leaves no undo step: {r}");
                        refused += 1;
                    } else {
                        s.undo();
                        assert_eq!(s.project.boards, was, "one undo puts the fixed endpoint back: {what}: {r}");
                        moved += 1;
                    }
                }
            }
        }
    }
    assert!(moved > 0 && refused > 0, "{moved} moved, {refused} refused");
}

/// Both halves go 3 mm round a pad of another net and come back; N has a bump farther along.
fn round_a_pad(bump: bool) -> (Session, Vec<u64>, Vec<u64>) {
    let mut s = empty();
    let p = line(&mut s, "USB_P", &[(-9.0, 0.0), (-2.0, 0.0), (-2.0, 3.0), (2.0, 3.0), (2.0, 0.0), (12.0, 0.0)]);
    let mut n = vec![(-9.0, -0.4), (-1.6, -0.4), (-1.6, 2.6), (1.6, 2.6), (1.6, -0.4)];
    if bump {
        n.extend([(5.0, -0.4), (5.0, -1.2), (6.0, -1.2), (6.0, -0.4)]);
    }
    n.push((12.0, -0.4));
    let n = line(&mut s, "USB_N", &n);
    pad(&mut s, "X", (0.0, 1.5), 1.0);
    (s, p, n)
}

#[test]
fn both_halves_going_round_a_pad_is_a_turn_and_not_a_bump() {
    for (bump, pick) in [(false, 0), (false, 4), (true, 0), (true, 4)] {
        for half in 0..2 {
            for dy in [-1.0, 0.5] {
                let (mut s, p, n) = round_a_pad(bump);
                let ids = [&p, &n][half];
                let top = |s: &Session| {
                    let b = &s.project.boards[0];
                    [p[2], n[2]].map(|id| b.items.iter().find(|i| i.id.0 == id).unwrap().kind.clone())
                };
                let was = top(&s);
                let r = if bump && pick == 4 { safe(&mut s, &[ids[pick]], dy, None) } else { drag(&mut s, &[ids[pick]], dy, None) };
                assert!(r["moved"].as_u64() > Some(0), "{r}");
                assert_eq!(top(&s), was, "the tops of the detour stay: {r}");
            }
        }
    }
}

#[test]
fn the_order_of_the_picks_makes_no_difference() {
    let picks = |p: &[u64], n: &[u64]| vec![[p[2], n[4]], [p[2], n[0]], [p[2], n[2]], [p[0], n[0]], [p[0], n[4]]];
    for k in 0..5 {
        for dy in [0.6, -0.6] {
            let [a, b] = [false, true].map(|swap| {
                let (mut s, p, n) = held(true, 3.0, 4.0);
                let mut ids = picks(&p, &n)[k];
                if swap {
                    ids.reverse();
                }
                let r = safe(&mut s, &ids, dy, None);
                (drawn(&s.project.boards[0]), r["moved"].clone())
            });
            assert_eq!(a, b, "{k} {dy}");
        }
    }
    // And one half picked is as good as the other.
    let [a, b] = [0, 1].map(|half| {
        let (mut s, p, n) = held(true, 3.0, 4.0);
        safe(&mut s, &[[p[2], n[4]][half]], 0.6, None);
        drawn(&s.project.boards[0])
    });
    assert_eq!(a, b);
}

#[test]
fn two_picked_tracks_of_one_half_keep_the_pair_gap() {
    for mode in [None, Some("shove")] {
        let mut s = empty();
        let p = [line(&mut s, NETS[0], &[(-9.0, 0.0), (0.0, 0.0)])[0], line(&mut s, NETS[0], &[(0.0, 0.0), (9.0, 0.0)])[0]];
        line(&mut s, NETS[1], &[(-9.0, -0.45), (9.0, -0.45)]);
        let before = gap(&s.project.boards[0]);
        let r = drag(&mut s, &p, -0.1, mode);
        assert!(gap(&s.project.boards[0]) >= before - 10.0, "{mode:?}: {} was {before}: {r}", gap(&s.project.boards[0]));
    }
}

#[test]
fn a_track_dragged_against_an_arc_half_keeps_the_pair_gap() {
    let mut s = empty();
    let p = line(&mut s, NETS[0], &[(-5.0, 0.0), (5.0, 0.0)])[0];
    arc(&mut s, NETS[1], (0.0, -1.45), 1.0, 0.0, 180.0);
    let before = gap(&s.project.boards[0]);
    let r = drag(&mut s, &[p], -0.05, None);
    assert!(gap(&s.project.boards[0]) >= before - 10.0, "{} was {before}: {r}", gap(&s.project.boards[0]));
}

#[test]
fn two_picked_tracks_of_an_uncoupled_half_come_as_close_as_the_rules_allow() {
    for mode in [None, Some("shove")] {
        let mut s = empty();
        let p = [line(&mut s, NETS[0], &[(-9.0, 0.0), (0.0, 0.0)])[0], line(&mut s, NETS[0], &[(0.0, 0.0), (9.0, 0.0)])[0]];
        line(&mut s, NETS[1], &[(-9.0, -3.0), (9.0, -3.0)]);
        let clean = faults(&mut s);
        // Nearly onto the other half.
        let r = drag(&mut s, &p, -2.9, mode);
        let now = gap(&s.project.boards[0]);
        assert!(now < mm(0.6) as f64, "{mode:?}: stopped {now} apart: {r}");
        assert!(!worse(&clean, &faults(&mut s)), "{mode:?}: {now} apart breaks a rule: {r}");
    }
}

#[test]
fn a_drag_that_moves_nothing_says_why() {
    // Along itself, and nowhere.
    let (mut s, p) = round_bump();
    for (dx, dy) in [(1_000_000, 0), (0, 0)] {
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": p}], "dx": dx, "dy": dy})).unwrap();
        assert_eq!(r["moved"], 0, "{r}");
        assert!(r["note"].as_str().is_some_and(|n| n.contains("square")), "{r}");
    }
}

/// A board of the review of #1194 (its random boards 632, 11169, 11919, 2769 and 180, turned so that
/// the pair runs along x): the tracks of P and N, and which one was dragged how far.
struct Found {
    seed: u32,
    width: f64,
    p: &'static [Mm],
    n: &'static [Mm],
    /// Ends on vias.
    vias: &'static [(usize, Mm)],
    /// The half and its track, from 0.
    pick: (usize, usize),
    dy: f64,
}

// 2.718 mm is a place on a track, not Euler's number.
#[expect(clippy::approx_constant)]
const FOUND: [Found; 4] = [
    Found {
        seed: 632, width: 0.224, vias: &[], pick: (0, 1), dy: -0.749,
        p: &[(-2.916, -2.916), (0.0, 0.0), (2.487, 0.0), (3.646, 1.159), (4.599, 1.159), (5.758, 0.0), (5.758, -4.212)],
        n: &[(-2.631, -3.201), (0.167, -0.403), (0.856, -1.092), (2.029, -1.092), (2.718, -0.403), (3.858, -0.403), (3.858, -1.194), (4.386, -1.194), (4.386, -0.403), (5.355, -0.403), (5.355, -4.212)],
    },
    Found {
        seed: 11169, width: 0.134, vias: &[(0, (5.12, 0.0)), (1, (5.12, -0.294))], pick: (0, 5), dy: -1.392,
        p: &[(0.0, 4.927), (0.0, 0.0), (0.883, 0.0), (0.883, 1.12), (1.946, 1.12), (1.946, 0.0), (3.938, 0.0), (4.529, 1.245), (5.12, 0.0)],
        n: &[(-0.294, 4.927), (-0.294, -0.294), (-0.294, -1.517), (0.767, -1.517), (0.767, -0.294), (2.635, -0.294), (2.635, -1.053), (3.814, -1.053), (3.814, -0.294), (5.12, -0.294)],
    },
    Found {
        seed: 11919, width: 0.158, vias: &[(0, (-0.74, -0.74)), (1, (-0.516, -0.963))], pick: (1, 1), dy: -0.605,
        p: &[(-0.74, -0.74), (0.0, 0.0), (0.992, 0.992), (1.951, 0.992), (2.943, 0.0), (8.65, 0.0), (8.65, -4.299)],
        n: &[(-0.516, -0.963), (0.131, -0.316), (5.255, -0.316), (6.202, -1.263), (7.387, -1.263), (8.334, -0.316), (8.334, -4.299)],
    },
    Found {
        seed: 2769, width: 0.101, vias: &[], pick: (1, 8), dy: 0.1467,
        p: &[(-3.0, -0.773), (0.0, -0.773), (0.0, 0.0), (2.479, 0.0), (3.627, 1.148), (4.695, 1.148), (5.843, 0.0), (8.497, -2.654), (11.497, -2.654)],
        n: &[(-3.0, -1.039), (0.266, -1.039), (0.266, -0.266), (0.829, -0.829), (1.414, -0.829), (1.977, -0.266), (4.171, -0.266), (4.43, -1.362), (4.689, -0.266), (5.733, -0.266), (8.387, -2.92), (11.497, -2.92)],
    },
];

#[test]
fn one_half_dragged_alone_stops_at_the_other() {
    for f in &FOUND {
        for mode in [None, Some("stop"), Some("shove")] {
            let mut s = empty();
            let ids = [wide(&mut s, NETS[0], f.width, f.p), wide(&mut s, NETS[1], f.width, f.n)];
            for (h, at) in f.vias {
                via(&mut s, NETS[*h], *at);
            }
            let id = ids[f.pick.0][f.pick.1];
            if f.vias.is_empty() {
                safe(&mut s, &[id], f.dy, mode);
                continue;
            }
            // Two vias are too close from the start, so another track of the same net beside one is
            // another fault in the count, though nothing is closer than it was.
            let (was, before) = (gap(&s.project.boards[0]), faults(&mut s));
            let r = drag(&mut s, &[id], f.dy, mode);
            let after = faults(&mut s);
            assert!(gap(&s.project.boards[0]) >= was - 10.0 && after.get("short") <= before.get("short"), "{} {mode:?} {before:?} became {after:?}: {r}", f.seed);
        }
    }
}

#[test]
fn the_gap_stays_where_bumps_of_both_halves_overlap() {
    for mode in [None, Some("stop"), Some("shove")] {
        // Board 180 of the review.
        let mut s = empty();
        line(&mut s, NETS[0], &[(-0.429, -0.429), (0.0, 0.0), (0.566, 0.544), (1.131, 0.0), (3.278, 0.0), (3.541, 0.549), (3.804, 0.0), (5.311, 0.0)]);
        arc(&mut s, NETS[0], (5.8255, 0.0), 0.5145, 0.0, 180.0);
        let p = line(&mut s, NETS[0], &[(6.34, 0.0), (8.659, 0.0)])[0];
        line(&mut s, NETS[1], &[(-0.133, -0.725), (0.174, -0.419), (2.069, -0.419), (2.353, -1.208), (2.637, -0.419), (3.732, -0.419), (4.043, -0.975), (4.354, -0.419), (8.659, -0.419)]);
        let r = safe(&mut s, &[p], -0.206, mode);
        assert!(r["note"].is_string(), "{r}");
        // The other way there is room.
        let r = safe(&mut s, &[p], 0.206, mode);
        assert!(r["note"].is_null() && r["moved"].as_u64() > Some(0), "{r}");
    }
}

/// Boards from the review with one track of each half picked and next to no room: these drags used to
/// move some nanometres, and on two of the boards the ends of a net came apart in the next drag.
fn blocked() -> impl Iterator<Item = (u32, Session, [u64; 2], [i64; 2])> {
    include_str!("routes/blocked_pairs.txt").lines().filter(|l| !l.starts_with('#')).map(|l| {
        let mut parts = l.split("; ");
        let seed = parts.next().unwrap().parse().unwrap();
        let drag: Vec<i64> = parts.next().unwrap().split(' ').map(|n| n.parse().unwrap()).collect();
        let mut s = empty();
        s.run("pcb.outline.rect", json!({"a": ["-60mm", "-60mm"], "b": ["60mm", "60mm"]})).unwrap();
        for part in parts {
            let words: Vec<&str> = part.split(' ').collect();
            let (net, n): (_, Vec<f64>) = (words[0], words[2..].iter().map(|n| n.parse().unwrap()).collect());
            let nm = |k: usize| n[k] as i64;
            let (id, params) = match words[1] {
                "track" => ("pcb.place.line", json!({"layer": nm(0), "width": nm(1), "points": [[nm(2), nm(3)], [nm(4), nm(5)]]})),
                "arc" => ("pcb.place.arc", json!({"layer": nm(0), "width": nm(1), "centre": [nm(2), nm(3)], "radius": nm(4), "start": n[5], "end": n[5] + n[6]})),
                "via" => ("pcb.place.via", json!({"at": [nm(0), nm(1)], "diameter": nm(2), "hole": nm(3)})),
                _ => ("pcb.place.pad", json!({"at": [nm(0), nm(1)], "size": [nm(2), nm(3)], "name": "1"})),
            };
            let mut params = params;
            (params["board"], params["net"]) = (json!(0), json!(net));
            s.run(id, params).unwrap();
        }
        let at = |k: usize| s.project.boards[0].items[drag[k] as usize].id.0;
        let picks = [at(0), at(1)];
        (seed, s, picks, [drag[2], drag[3]])
    })
}

/// Drag `ids` by `d`; the preview must show the same.
fn by(s: &mut Session, ids: &[u64], d: [i64; 2], mode: Option<&str>) -> Value {
    let items: Vec<_> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    let p = json!({"items": items, "dx": d[0], "dy": d[1], "mode": mode});
    let shown = s.preview("pcb.drag", p.clone()).unwrap();
    let r = s.run("pcb.drag", p).unwrap();
    assert!(shown.boards == s.project.boards, "the preview ends where the drag does: {r}");
    r
}

/// Both halves of a pair with length matching bumps: P's go up at x = -6..-5 and 1..2, N's down
/// at x = -2..-1 and 3..4, with slanted ends.
fn paired_bumps() -> (Session, Vec<u64>, Vec<u64>) {
    let mut s = empty();
    let p = line(&mut s, NETS[0], &[(-12.0, -3.0), (-9.0, 0.0), (-6.0, 0.0), (-6.0, 0.6), (-5.0, 0.6), (-5.0, 0.0), (1.0, 0.0), (1.0, 0.6), (2.0, 0.6), (2.0, 0.0), (9.0, 0.0), (12.0, -3.0)]);
    let n = line(&mut s, NETS[1], &[(-11.646, -3.353), (-8.793, -0.5), (-2.0, -0.5), (-2.0, -1.2), (-1.0, -1.2), (-1.0, -0.5), (3.0, -0.5), (3.0, -1.2), (4.0, -1.2), (4.0, -0.5), (8.793, -0.5), (11.646, -3.353)]);
    (s, p, n)
}

/// A drag of paired bumps previews the board it commits, never narrows the gap, and either moves
/// the tuned bumps with one undo to put them back or refuses with a clear reason (#1197).
#[test]
fn a_drag_of_paired_bumps_matches_its_preview_keeps_the_gap_and_undoes() {
    let (mut moved, mut refused) = (0, 0);
    for mode in [None, Some("stop"), Some("shove")] {
        for (dx, dy) in [(0.0, 0.6), (0.0, -0.6), (1.0, 0.0)] {
            for pick in 0..3 {
                let (mut s, p, n) = paired_bumps();
                let ids = match pick {
                    0 => vec![p[1]],
                    1 => vec![n[1]],
                    _ => vec![n[9]],
                };
                let was = s.project.boards.clone();
                let (old_gap, undo) = (gap(&was[0]), s.undo.len());
                let r = by(&mut s, &ids, [mm(dx), mm(dy)], mode);
                let now = &s.project.boards[0];
                let what = format!("{pick} {dx} {dy} {mode:?}: {r}");
                assert!(gap(now) >= old_gap - 10.0, "gap {} was {old_gap}, {what}", gap(now));
                assert_eq!(zero_length(now), 0, "{what}");
                if r["moved"] == 0 {
                    assert_eq!(s.project.boards, was, "{what}");
                    assert_eq!(s.undo.len(), undo, "{what}");
                    assert!(r["note"].as_str().is_some_and(|n| n.len() > 20), "a refusal says why: {what}");
                    refused += 1;
                } else {
                    assert_ne!(drawn(now), drawn(&was[0]), "the drag says it moved, so the board changed: {what}");
                    s.undo();
                    assert_eq!(s.project.boards, was, "one undo puts the paired bumps back: {what}");
                    moved += 1;
                }
            }
        }
    }
    assert!(moved > 0 && refused > 0, "{moved} moved, {refused} refused");
}

/// A pair whose two halves run side by side round a coupled U-shaped bump: P's outer crest above
/// N's inner crest, with both pairs of feet on their straight tracks.
fn coupled_bumps() -> (Session, Vec<u64>, Vec<u64>) {
    let mut s = empty();
    let p = line(&mut s, NETS[0], &[(-12.0, -3.0), (-9.0, 0.0), (-7.0, 0.0), (-7.0, 0.9), (-3.0, 0.9), (-3.0, 0.0), (9.0, 0.0), (12.0, -3.0)]);
    let n = line(&mut s, NETS[1], &[(-11.646, -3.353), (-8.793, -0.5), (-6.5, -0.5), (-6.5, 0.4), (-3.5, 0.4), (-3.5, -0.5), (8.793, -0.5), (11.646, -3.353)]);
    (s, p, n)
}

/// Dragging only the outer crest of a coupled bump moves both heights by the requested
/// displacement with the feet fixed, matches its preview, reports both nets' length changes, and
/// undoes whole; a tied crest refuses without changing anything (#1197).
#[test]
fn a_coupled_crest_drag_moves_both_heights_and_reports_length_deltas() {
    let tops = |b: &Board, id: u64| match b.items.iter().find(|i| i.id.0 == id).map(|i| &i.kind) {
        Some(Kind::Track { a, b, .. }) => (*a, *b),
        _ => panic!("no track {id}"),
    };
    for dy in [0.4, -0.3] {
        let (mut s, p, n) = coupled_bumps();
        let was = s.project.boards.clone();
        let before_len = NETS.map(|net| coppercraft_drc::net_length(&was[0], was[0].net(net).unwrap()));
        let (old_gap, undo, before_faults) = (gap(&was[0]), s.undo.len(), faults(&mut s));
        let r = by(&mut s, &[p[3]], [0, mm(dy)], None);
        let now = &s.project.boards[0];
        let what = format!("dy {dy}: {r}");
        assert_eq!((r["pair"].as_str(), r["moved"].as_u64()), (Some("USB"), Some(2)), "{what}");
        let (pa, pb) = tops(now, p[3]);
        let (na, nb) = tops(now, n[3]);
        assert_eq!(pa, Point { x: mm(-7.0), y: mm(0.9) + mm(dy) }, "outer crest {what}");
        assert_eq!(pb, Point { x: mm(-3.0), y: mm(0.9) + mm(dy) }, "outer crest {what}");
        assert_eq!(na, Point { x: mm(-6.5), y: mm(0.4) + mm(dy) }, "inner crest {what}");
        assert_eq!(nb, Point { x: mm(-3.5), y: mm(0.4) + mm(dy) }, "inner crest {what}");
        for (id, foot, top) in [(p[2], (-7.0, 0.0), (-7.0, 0.9)), (p[4], (-3.0, 0.0), (-3.0, 0.9)), (n[2], (-6.5, -0.5), (-6.5, 0.4)), (n[4], (-3.5, -0.5), (-3.5, 0.4))] {
            let (a, b) = tops(now, id);
            let (foot, top) = (Point { x: mm(foot.0), y: mm(foot.1) }, Point { x: mm(top.0), y: mm(top.1) + mm(dy) });
            assert!((a == foot && b == top) || (a == top && b == foot), "the foot stays fixed {what}: {a:?} {b:?}");
        }
        assert!((gap(now) - old_gap).abs() < 10.0, "gap {} was {old_gap}: {what}", gap(now));
        for (k, net) in NETS.into_iter().enumerate() {
            let after = coppercraft_drc::net_length(now, now.net(net).unwrap());
            assert_eq!(r["length_delta"][net].as_i64(), Some(after - before_len[k]), "{net} reports its actual change {what}");
            assert_eq!(after - before_len[k], 2 * mm(dy), "{net} changes by twice the crest move {what}");
        }
        assert_eq!(zero_length(now), 0, "{what}");
        for net in NETS {
            assert_eq!(loose(&was[0], net), loose(now, net), "{what}");
        }
        assert!(!worse(&before_faults, &faults(&mut s)), "{what}");
        s.undo();
        assert_eq!(s.project.boards, was, "one undo puts both crests back: {what}");
        assert_eq!(s.undo.len(), undo, "{what}");
    }
    // A branch on either crest makes moving both heights unsafe: refuse and change nothing.
    for (net, from, to) in [(NETS[0], (-6.0, 0.9), (-6.0, 2.0)), (NETS[1], (-5.0, 0.4), (-5.0, -2.0))] {
        let (mut s, p, _) = coupled_bumps();
        line(&mut s, net, &[from, to]);
        let was = s.project.boards.clone();
        let undo = s.undo.len();
        let r = by(&mut s, &[p[3]], [0, mm(0.3)], None);
        assert_eq!((r["pair"].as_str(), r["moved"].as_u64()), (Some("USB"), Some(0)), "{r}");
        assert!(r["note"].as_str().is_some_and(|n| n.len() > 20), "a refusal says why: {r}");
        assert_eq!(s.project.boards, was, "{r}");
        assert_eq!(s.undo.len(), undo, "a refusal leaves no undo step: {r}");
    }
}

/// A far away bump or an opposite facing U on the other half, with the same projected span, is not
/// pulled along when only this crest is dragged: the drag moves just the picked crest, previews
/// what it commits, and undoes whole (#1197).
#[test]
fn distant_and_opposite_bumps_are_not_pulled_into_a_crest_drag() {
    let ends = |b: &Board, id: u64| match b.items.iter().find(|i| i.id.0 == id).map(|i| &i.kind) {
        Some(Kind::Track { a, b, .. }) => (*a, *b),
        _ => panic!("no track {id}"),
    };
    let distant = (
        [(-9.0, 0.0), (-6.0, 0.0), (-6.0, 0.1), (-5.0, 0.1), (-5.0, 0.0), (9.0, 0.0)],
        [(-9.0, -5.0), (-6.0, -5.0), (-6.0, -4.9), (-5.0, -4.9), (-5.0, -5.0), (9.0, -5.0)],
    );
    let opposite = (
        [(-9.0, 0.0), (-6.0, 0.0), (-6.0, 0.1), (-5.0, 0.1), (-5.0, 0.0), (9.0, 0.0)],
        [(-9.0, -0.5), (-6.0, -0.5), (-6.0, -0.6), (-5.0, -0.6), (-5.0, -0.5), (9.0, -0.5)],
    );
    for (p_pts, n_pts) in [distant, opposite] {
        let mut s = empty();
        let p = line(&mut s, NETS[0], &p_pts);
        let n = line(&mut s, NETS[1], &n_pts);
        let was = s.project.boards.clone();
        let undo = s.undo.len();
        let (p_before, n_before) = (ends(&was[0], p[2]), ends(&was[0], n[2]));
        assert_eq!(p_before, (Point { x: mm(-6.0), y: mm(0.1) }, Point { x: mm(-5.0), y: mm(0.1) }));
        let r = by(&mut s, &[p[2]], [0, mm(0.2)], None);
        let now = &s.project.boards[0];
        assert_eq!(r["moved"], 1, "{r}");
        let (pa, pb) = ends(now, p[2]);
        assert_eq!((pa.y, pb.y), (p_before.0.y + mm(0.2), p_before.1.y + mm(0.2)), "{r}");
        assert_eq!(ends(now, n[2]), n_before, "the other bump stays put: {r}");
        assert!(gap(now) >= gap(&was[0]) - 10.0, "{r}");
        s.undo();
        assert_eq!(s.project.boards, was, "{r}");
        assert_eq!(s.undo.len(), undo, "{r}");
    }
}

#[test]
fn a_drag_with_no_room_changes_nothing_at_all() {
    let mut boards = 0;
    for (seed, mut s, ids, d) in blocked() {
        let (was, undo) = (s.project.clone(), s.undo.len());
        for mode in ["walkaround", "stop", "shove"] {
            let r = by(&mut s, &ids, d, Some(mode));
            assert!(r["moved"] == 0 && r["note"].as_str().is_some_and(|n| n.len() > 20), "{seed} {mode}: {r}");
            assert!(s.project == was && s.undo.len() == undo, "{seed} {mode} left an edit: {r}");
        }
        boards += 1;
    }
    assert_eq!(boards, 73);
}

/// The one of those boards where the 10 nm made the next drag, of one half alone, split the other.
#[test]
fn the_drag_after_a_blocked_one_splits_no_net() {
    let (_, mut s, ids, d) = blocked().find(|b| b.0 == 31000).unwrap();
    let was = s.project.boards[0].clone();
    by(&mut s, &ids, d, Some("shove"));
    let next = was.items[13].id.0;
    by(&mut s, &[next], [-282_842, 282_842], None);
    for net in NETS {
        assert_eq!(loose(&was, net).len(), loose(&s.project.boards[0], net).len(), "{net}");
    }
}

/// A pair between pads with, in each slot along it, a bump of either kind, a via, a branch or
/// nothing on one half, and pads and tracks of other nets round it; the straight tracks of each half.
fn any_board(rng: &mut Rng) -> (Session, [Vec<u64>; 2]) {
    let mut s = empty();
    let mut half = [vec![(-10.0, 0.0)], vec![(-10.0, -0.4)]];
    let mut legs = [vec![], vec![]];
    for (net, y) in [(NETS[0], 0.0), (NETS[1], -0.4)] {
        for x in [-10.0, 10.0] {
            pad(&mut s, net, (x, y), 0.25);
        }
    }
    for slot in 0..6 {
        let (x, h) = (f64::from(slot) * 3.0 - 7.5, rng.below(2));
        let (y, out) = [(0.0, 1.0), (-0.4, -1.0)][h];
        let high = out * (0.5 + rng.below(6) as f64 * 0.1);
        let wide = 0.5 + rng.below(4) as f64 * 0.15;
        match rng.below(9) {
            0..=2 => half[h].extend([(x - wide, y), (x - wide, y + high), (x + wide, y + high), (x + wide, y)]),
            3..=4 => {
                half[h].push((x - wide, y));
                legs[h].extend(line(&mut s, NETS[h], &std::mem::replace(&mut half[h], vec![(x + wide, y)])));
                let (from, to) = if h == 0 { (0.0, 180.0) } else { (180.0, 360.0) };
                arc(&mut s, NETS[h], (x, y), wide, from, to);
            }
            5 => via(&mut s, NETS[h], (x, y)),
            6 => drop(line(&mut s, NETS[h], &[(x, y), (x, y + out * 2.0)])),
            _ => {}
        }
    }
    for (h, y) in [(0, 0.0), (1, -0.4)] {
        half[h].push((10.0, y));
        legs[h].extend(line(&mut s, NETS[h], &half[h]));
    }
    for k in 0..rng.below(5) {
        let (x, side) = (rng.below(180) as f64 * 0.1 - 9.0, if rng.below(2) == 0 { 1.0 } else { -1.0 });
        let (y, net) = (side * (1.2 + rng.below(18) as f64 * 0.1) - 0.2, format!("X{k}"));
        if rng.below(2) == 0 { pad(&mut s, &net, (x, y), 0.4) } else { drop(line(&mut s, &net, &[(x - 1.5, y), (x + 1.5, y)])) }
    }
    // The tops of the bumps are no straight tracks of the pair.
    let b = &s.project.boards[0];
    for (h, y) in [(0, 0.0), (1, -0.4)] {
        legs[h].retain(|id| b.items.iter().any(|i| i.id.0 == *id && matches!(i.kind, Kind::Track { a, b, .. } if a.y == mm(y) && b.y == mm(y))));
    }
    (s, legs)
}

/// Any pair with bumps dragged any way: nothing gets worse, whatever is on it and round it.
#[test]
fn no_drag_makes_a_fault_a_narrower_gap_or_a_loose_end() {
    let mut rng = Rng(0x1194);
    let (mut bumps, mut moved, mut refused) = (0, 0, 0);
    let cases = 150;
    for case in 0..cases {
        let (mut s, legs) = any_board(&mut rng);
        let was = s.project.boards.clone();
        let before = faults(&mut s);
        let dy = (rng.below(31) as f64 - 15.0) * 0.1 + 0.05;
        let mode = [None, Some("shove"), Some("shove"), Some("stop")][rng.below(4)];
        let h = rng.below(2);
        let mut ids = vec![legs[h][rng.below(legs[h].len())]];
        if rng.below(2) == 0 {
            ids.push(legs[1 - h][rng.below(legs[1 - h].len())]);
        }
        if worse(&BTreeMap::new(), &before) {
            continue;
        }
        let items: Vec<_> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
        let r = match s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": mm(dy), "mode": mode})) {
            Ok(r) => r,
            Err(e) => {
                assert!(s.project.boards == was && e.to_string().contains("in the way"), "{case}: {e}");
                refused += 1;
                continue;
            }
        };
        bumps += usize::from(r["bumps"].is_number());
        moved += usize::from(r["moved"] != 0);
        let now = &s.project.boards[0];
        let what = format!("case {case}: {ids:?} by {dy} {mode:?}: {r}");
        assert!(gap(now) >= gap(&was[0]) - 10.0, "gap {} was {}, {what}", gap(now), gap(&was[0]));
        assert_eq!(zero_length(now), 0, "{what}");
        for net in NETS {
            assert_eq!(loose(&was[0], net), loose(now, net), "{net}, {what}");
        }
        assert!(r["moved"] != 0 || s.project.boards == was && r["note"].is_string(), "{what}");
        let after = faults(&mut s);
        assert!(!worse(&before, &after), "{before:?} became {after:?}, {what}");
        // Picked the other way round it is the same drag.
        if ids.len() == 2 && mode.is_none() {
            let once = drawn(&s.project.boards[0]);
            s.project.boards = was;
            ids.reverse();
            drag(&mut s, &ids, dy, mode);
            assert_eq!(once, drawn(&s.project.boards[0]), "{what}");
        }
    }
    eprintln!("{bumps} of {cases} with bumps, {moved} moved, {refused} refused");
    assert!(bumps * 3 > cases && moved * 4 > cases, "only {bumps} of {cases} had bumps and {moved} moved");
}
