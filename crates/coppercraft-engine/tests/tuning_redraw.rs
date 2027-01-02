//! Changing a length tuning pattern that came in from another tool: round a bend, short of its
//! target, or closer to other copper than ours would be drawn.

use super::tuning_patterns::{MM, board, faults, joined, line, pad, session};
use coppercraft_engine::Session;
use coppercraft_model::geom::{Arc, Point, pt};
use coppercraft_model::pcb;
use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningCorners, TuningSettings};
use coppercraft_model::{Id, Origin};
use serde_json::json;

pub type At = (f64, f64);

/// Tracks of `net` through `path` between two pads, as a pattern's lane whose straight run was `base`.
pub fn lane(s: &mut Session, net: &str, path: &[At], base: &[At]) -> Lane {
    for (n, p) in [("a", path[0]), ("b", path[path.len() - 1])] {
        pad(s, n, net, p.0, p.1);
    }
    let members = path.windows(2).map(|w| Id(line(s, net, w[0], w[1]))).collect();
    let p = |p: At| pt((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64);
    Lane { base: base.windows(2).map(|w| Straight { a: p(w[0]), b: p(w[1]), width: 200_000 }).collect(), members }
}

/// Keep the lanes as an imported pattern with bumps of 1 mm that stand `space` apart.
pub fn import(s: &mut Session, lanes: Vec<Lane>, target: i64, space: i64) -> u64 {
    let id = s.project.new_id();
    let settings = TuningSettings { amplitude: MM, space, target: Some(target), corners: TuningCorners::Square, single_side: false, tolerance: 0, ..Default::default() };
    let origin = Some(Origin { file: "B.PcbDoc".into(), stream: "SmartUnions".into(), index: 0 });
    s.project.boards[0].tunings.push(Tuning { id, origin, settings, lanes });
    id.0
}

/// 20 mm round a corner, with one bump that makes it 22 mm.
pub fn bent(target: i64) -> (Session, u64) {
    let mut s = session();
    let l = lane(&mut s, "A", &[(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (4.0, 1.0), (4.0, 0.0), (10.0, 0.0), (10.0, 10.0)], &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
    let id = import(&mut s, vec![l], target, 400_000);
    (s, id)
}

/// Run `pcb.tuning.set` and give the new length and what is missing.
pub fn set(s: &mut Session, id: u64, mut ask: serde_json::Value) -> (i64, i64) {
    ask["id"] = json!(id);
    let r = s.run("pcb.tuning.set", ask).unwrap();
    joined(board(s), id);
    (r["pattern"]["length"].as_i64().unwrap(), r["short"].as_i64().unwrap())
}

pub fn near(a: i64, b: i64) -> bool {
    (a - b).abs() < 1000
}

/// An imported pattern with one large round bump, 1 mm high and 1 mm in radius.
fn round_bump() -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 20.0, 0.0);
    let left = Id(line(&mut s, "A", (0.0, 0.0), (9.0, 0.0)));
    let right = Id(line(&mut s, "A", (11.0, 0.0), (20.0, 0.0)));
    let middle = s.project.new_id();
    let arc = Arc { centre: pt(10 * MM, 0), radius: MM, start: 180.0, sweep: -180.0 };
    s.project.boards[0].items.push(pcb::Item { id: middle, origin: None, net: Some(pcb::NetId(0)), kind: pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc, width: 200_000 } }.into());
    let lane = Lane { base: vec![Straight { a: pt(0, 0), b: pt(20 * MM, 0), width: 200_000 }], members: vec![left, middle, right] };
    let id = import(&mut s, vec![lane], 0, 2 * MM);
    let t = &mut s.project.boards[0].tunings[0];
    t.settings.corners = TuningCorners::Rounded;
    t.settings.target = None;
    t.settings.single_side = true;
    (s, id)
}

/// The radii of the arcs a pattern has now.
fn radii(s: &Session, id: u64) -> Vec<i64> {
    let b = board(s);
    b.tuning(Id(id)).unwrap().lanes.iter().flat_map(|l| b.lane_items(l)).filter_map(|i| if let pcb::Kind::Arc { arc, .. } = i.kind { Some(arc.radius) } else { None }).collect()
}

#[test]
fn dragging_the_height_keeps_an_imported_patterns_large_corners() {
    let (mut s, id) = round_bump();
    let was = board(&s).clone();
    assert_eq!(radii(&s, id), vec![MM], "the imported bump has a large round corner");
    let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "1.4mm", "keep_run": true})).unwrap();
    assert_eq!(r["pattern"]["amplitude"].as_i64(), Some(1_400_000), "{r}");
    let now = radii(&s, id);
    assert!(!now.is_empty());
    assert!(now.iter().all(|r| (*r - MM).abs() <= 2), "the corners keep their radius: {now:?}");
    joined(board(&s), id);
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    assert!(s.undo().is_some());
    assert_eq!(*board(&s), was, "one undo brings the imported pattern back");
}

fn arc_at(s: &mut Session, centre: Point, radius: i64, start: f64, sweep: f64) -> Id {
    let id = s.project.new_id();
    let arc = Arc { centre, radius, start, sweep };
    s.project.boards[0].items.push(pcb::Item { id, origin: None, net: Some(pcb::NetId(0)), kind: pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc, width: 200_000 } }.into());
    Id(id)
}

/// An imported rounded pattern round a bend: a 0.2 mm bump arc and a 2 mm bend arc.
fn bump_and_bend() -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 10.0, 10.0);
    let first = Id(line(&mut s, "A", (0.0, 0.0), (5.0, 0.0)));
    let bump = arc_at(&mut s, pt(52 * MM / 10, 0), 200_000, 180.0, -180.0);
    let lead = Id(line(&mut s, "A", (5.4, 0.0), (8.0, 0.0)));
    let bend = arc_at(&mut s, pt(8 * MM, 2 * MM), 2 * MM, -90.0, 90.0);
    let last = Id(line(&mut s, "A", (10.0, 2.0), (10.0, 10.0)));
    let base = vec![Straight { a: pt(0, 0), b: pt(10 * MM, 0), width: 200_000 }, Straight { a: pt(10 * MM, 0), b: pt(10 * MM, 10 * MM), width: 200_000 }];
    let id = import(&mut s, vec![Lane { base, members: vec![first, bump, lead, bend, last] }], 0, 2 * MM);
    let t = &mut s.project.boards[0].tunings[0];
    t.settings = TuningSettings { amplitude: 200_000, corners: TuningCorners::Rounded, target: None, single_side: true, ..t.settings.clone() };
    (s, id)
}

#[test]
fn dragging_the_height_keeps_the_bump_arc_not_the_bend_arc() {
    let (mut s, id) = bump_and_bend();
    let was = board(&s).clone();
    let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "1.2mm", "keep_run": true})).unwrap();
    assert_eq!(r["pattern"]["amplitude"].as_i64(), Some(1_200_000), "{r}");
    let now = radii(&s, id);
    assert!(!now.is_empty());
    assert!(now.iter().all(|r| (*r - 200_000).abs() <= 2), "the bump keeps its tight radius: {now:?}");
    joined(board(&s), id);
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    assert!(s.undo().is_some());
    assert_eq!(*board(&s), was, "one undo brings the imported pattern back");
}

/// An imported pattern on a 4 mm track with one round bump 0.4 mm in radius.
fn short_round() -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 4.0, 0.0);
    let first = Id(line(&mut s, "A", (0.0, 0.0), (1.6, 0.0)));
    let bump = arc_at(&mut s, pt(2 * MM, 0), 400_000, 180.0, -180.0);
    let last = Id(line(&mut s, "A", (2.4, 0.0), (4.0, 0.0)));
    let lane = Lane { base: vec![Straight { a: pt(0, 0), b: pt(4 * MM, 0), width: 200_000 }], members: vec![first, bump, last] };
    let id = import(&mut s, vec![lane], 54 * MM / 10, 2 * MM);
    let t = &mut s.project.boards[0].tunings[0];
    t.settings = TuningSettings { amplitude: 400_000, corners: TuningCorners::Rounded, single_side: true, ..t.settings.clone() };
    (s, id)
}

#[test]
fn a_tight_gap_takes_smaller_rounded_corners_to_reach_the_target() {
    let (mut s, id) = short_round();
    let (len, short) = set(&mut s, id, json!({"amplitude": "1mm", "keep_run": true}));
    assert!(near(len, 54 * MM / 10) && short < 1000, "{len}, {short} short");
    let now = radii(&s, id);
    assert!(!now.is_empty(), "rounded corners, not 45 degree lines");
    assert!(now.iter().all(|r| (150_000..400_000).contains(r)), "a smaller rounded corner: {now:?}");
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
}

#[test]
fn a_new_target_or_run_does_not_keep_imported_corners() {
    for ask in [json!({"target": "22mm"}), json!({"from": ["5mm", 0], "to": ["15mm", 0]})] {
        let (mut s, id) = round_bump();
        let (len, _) = set(&mut s, id, ask.clone());
        if ask.get("target").is_some() {
            assert!(near(len, 22 * MM), "{ask}: {len}");
        }
        let now = radii(&s, id);
        assert!(!now.is_empty(), "{ask}: rounded corners");
        assert!(now.iter().all(|r| *r <= 550_000), "{ask}: corners drawn anew, not kept: {now:?}");
        assert!(faults(&s).is_empty(), "{ask}: {:?}", faults(&s));
    }
}

#[test]
fn a_pattern_round_a_bend_gets_bumps_on_each_part() {
    let (mut s, id) = bent(22 * MM);
    let (len, _) = set(&mut s, id, json!({"target": "34mm", "corners": "rounded"}));
    assert!(near(len, 34 * MM), "{len}");
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    let b = board(&s);
    let t = b.tuning(Id(id)).unwrap();
    assert_eq!(t.lanes[0].base.len(), 2);
    let off = |f: fn(i64, i64) -> bool| t.members().filter_map(|m| b.items.iter().find(|i| i.id == m)).filter_map(|i| coppercraft_model::tuning::ends(&i.kind)).any(|(p, _)| f(p.x, p.y));
    assert!(off(|x, y| x < 9 * MM && y.abs() > 100_000), "bumps before the bend");
    assert!(off(|x, y| y > 2 * MM && (x - 10 * MM).abs() > 100_000), "bumps after the bend");
}

#[test]
fn a_pair_round_a_bend_stays_a_pair() {
    let mut s = session();
    let lanes = [("D+", 0.0), ("D-", 0.4)].map(|(n, d)| {
        let run = [(0.0, -d), (10.0 + d, -d), (10.0 + d, 10.0)];
        lane(&mut s, n, &run, &run)
    });
    s.run("pcb.diff_pair.set", json!({"name": "D", "positive": "D+", "negative": "D-"})).unwrap();
    let id = import(&mut s, lanes.into(), 20 * MM, 400_000);
    let (len, _) = set(&mut s, id, json!({"target": "26mm"}));
    assert!(near(len, 26 * MM), "{len}");
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    let nets: Vec<i64> = board(&s).tunings[0].lanes.iter().map(|l| coppercraft_drc::net_length(board(&s), board(&s).lane_on(l).unwrap().0.unwrap())).collect();
    assert!(nets[1] - nets[0] <= 801_000, "the skew of the corner and no more: {nets:?}");
}

#[test]
fn a_pattern_short_of_its_target_keeps_its_length() {
    let (mut s, id) = bent(60 * MM);
    for ask in [json!({"corners": "45"}), json!({"style": "sawtooth"}), json!({"style": "accordion", "corners": "rounded"})] {
        let (len, short) = set(&mut s, id, ask.clone());
        assert!(near(len, 22 * MM) && near(short, 38 * MM), "{ask}: {len}, {short} short");
    }
    // A new size goes for the target, as far as it gets.
    let (len, short) = set(&mut s, id, json!({"amplitude": "0.8mm"}));
    assert!(len > 24 * MM && near(short, 60 * MM - len), "{len}, {short} short");
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    // A new target must be reached.
    let e = s.run("pcb.tuning.set", json!({"id": id, "target": "200mm"})).unwrap_err().to_string();
    assert!(e.contains("short of the 200.000mm target"), "{e}");
}

#[test]
fn a_rounded_corner_change_keeps_its_length_and_undo_redo_restore_it() {
    let (mut s, id) = bent(60 * MM);
    let was = board(&s).clone();
    let measured = |s: &Session| {
        let b = board(s);
        let t = b.tuning(Id(id)).unwrap();
        coppercraft_drc::net_length(b, b.lane_on(&t.lanes[0]).unwrap().0.unwrap())
    };
    let arcs = |s: &Session| board(s).items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Arc { .. })).count();
    assert!(near(measured(&s), 22 * MM));
    assert_eq!(arcs(&s), 0);
    let (len, _) = set(&mut s, id, json!({"corners": "rounded"}));
    let rounded = board(&s).clone();
    assert!(near(len, 22 * MM) && near(measured(&s), 22 * MM), "{len}, {}", measured(&s));
    assert_eq!(board(&s).tunings[0].settings.corners, TuningCorners::Rounded);
    assert!(arcs(&s) > 0);
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    assert!(s.undo().is_some());
    assert_eq!(*board(&s), was);
    assert!(near(measured(&s), 22 * MM));
    assert_eq!(arcs(&s), 0);
    assert!(s.redo().is_some());
    assert_eq!(*board(&s), rounded);
    assert!(near(measured(&s), 22 * MM));
    assert!(arcs(&s) > 0);
}

#[test]
fn a_pattern_that_fills_its_run_keeps_its_length() {
    let (mut s, id) = bent(60 * MM);
    s.project.boards[0].tunings[0].settings.clip = false;
    for ask in [json!({"corners": "rounded"}), json!({"style": "sawtooth"})] {
        let (len, _) = set(&mut s, id, ask.clone());
        assert!(near(len, 22 * MM), "{ask}: {len}");
    }
    let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.8mm"})).unwrap();
    let (len, off) = (r["pattern"]["length"].as_i64().unwrap(), r["pattern"]["difference"].as_i64().unwrap());
    assert!(len > 24 * MM && off == len - 60 * MM, "a new size fills the run: {len}, {off}");
    let m = r["message"].as_str().unwrap();
    assert!(m.contains(&format!("{:.3}mm long now", len as f64 / 1e6)) && m.contains(&format!("{:.3}mm shorter than its 60.000mm target", -off as f64 / 1e6)), "{m}");
}

#[test]
fn a_target_given_to_a_pattern_that_fills_its_run_is_reached_or_refused() {
    for ask in [json!({"target": "30mm"}), json!({"target": "30mm", "amplitude": "0.8mm"}), json!({"match_to": "B"})] {
        let (mut s, id) = bent(22 * MM);
        s.project.boards[0].tunings[0].settings.clip = false;
        line(&mut s, "B", (0.0, 20.0), (30.0, 20.0));
        let was = board(&s).clone();
        let e = s.run("pcb.tuning.set", json!({"id": id, "target": "200mm"})).unwrap_err().to_string();
        assert!(e.contains("short of the 200.000mm target"), "{e}");
        assert_eq!(*board(&s), was);
        let (len, short) = set(&mut s, id, ask.clone());
        assert!(near(len, 30 * MM) && near(short, 0) && board(&s).tunings[0].settings.clip, "{ask}: {len}");
    }
    // As long as it is already: nothing to draw, but from now on it ends there.
    let (mut s, id) = bent(60 * MM);
    s.project.boards[0].tunings[0].settings.clip = false;
    let (len, _) = set(&mut s, id, json!({"target": 22 * MM}));
    assert!(near(len, 22 * MM) && board(&s).tunings[0].settings.clip, "{len}");
}

/// The bump is nearer to the track over it than the clearance rule lets.
fn tight(space: i64) -> (Session, u64) {
    let mut s = session();
    let l = lane(&mut s, "A", &[(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (4.0, 1.0), (4.0, 0.0), (10.0, 0.0)], &[(0.0, 0.0), (10.0, 0.0)]);
    for (a, b) in [((0.0, 0.45), (2.4, 0.45)), ((4.6, 0.45), (10.0, 0.45)), ((0.0, -0.45), (10.0, -0.45)), ((2.4, 1.25), (4.6, 1.25))] {
        line(&mut s, "B", a, b);
    }
    let id = import(&mut s, vec![l], 12 * MM, space);
    (s, id)
}

/// The only bump there is room for has cut corners, which make it shorter.
#[test]
fn corners_with_no_room_for_the_length_are_refused() {
    for (target, clip) in [(60 * MM, true), (12 * MM, true), (60 * MM, false)] {
        let (mut s, id) = tight(800_000);
        (s.project.boards[0].tunings[0].settings.target, s.project.boards[0].tunings[0].settings.clip) = (Some(target), clip);
        let was = board(&s).clone();
        for corners in ["rounded", "45"] {
            let e = s.run("pcb.tuning.set", json!({"id": id, "corners": corners})).err().unwrap_or_else(|| panic!("{target} {clip} {corners}: {}", board(&s).tunings[0].settings.amplitude)).to_string();
            assert!(e.contains("short of the 12.000mm it is now"), "{e}");
            assert_eq!(*board(&s), was);
        }
    }
}

fn too_close(s: &mut Session) -> usize {
    faults(s).iter().filter(|v| v["kind"] == "clearance").count()
}

#[test]
fn what_the_old_bumps_were_close_to_refuses_nothing() {
    let (mut s, id) = tight(800_000);
    let was = too_close(&mut s);
    assert!(was > 0);
    let (len, _) = set(&mut s, id, json!({"single_side": true}));
    assert!(near(len, 12 * MM), "{len}");
    assert!(too_close(&mut s) <= was);
}

/// With legs further apart than the old ones no new bump has room; the old one is no higher than
/// asked, so it stays.
#[test]
fn old_bumps_that_do_what_is_asked_stay() {
    let (mut s, id) = tight(1_200_000);
    let was = board(&s).items.clone();
    let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "1.2mm"})).unwrap();
    assert_eq!((r["redrawn"].as_bool(), r["pattern"]["amplitude"].as_i64()), (Some(false), Some(1_200_000)), "{r}");
    assert!(board(&s).items == was);
    // Lower ones were asked for: the old one does not do.
    s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.9mm"})).unwrap_err();
}
