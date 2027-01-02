//! Where a tuning pattern can go wrong: long tracks, ends at the pads, another way round, a rule
//! target that gets shorter, a new width, a merge.

use crate::tuning_patterns::{MM, board, faults, joined, line, listed, pad, session};
use coppercraft_engine::{Sel, Session};
use coppercraft_model::Origin;
use coppercraft_model::file::{read_board, write_board};
use coppercraft_model::pcb::{Board, Kind};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// A track of `len` mm between two pads of net A.
fn straight(len: f64) -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", len, 0.0);
    let id = line(&mut s, "A", (0.0, 0.0), (len, 0.0));
    (s, id)
}

fn tune(s: &mut Session, ask: Value) -> u64 {
    let r = s.run("pcb.route.tune_length", ask).unwrap();
    r["tuned"][0]["patterns"][0].as_u64().unwrap_or_else(|| panic!("{r}"))
}

/// Change pattern `id`: it is `want` mm long after, in one piece and without a fault.
fn set(s: &mut Session, id: u64, mut ask: Value, want: f64) -> Value {
    ask["id"] = json!(id);
    let r = s.run("pcb.tuning.set", ask.clone()).unwrap_or_else(|e| panic!("{ask}: {e}"));
    let length = r["pattern"]["length"].as_i64().unwrap();
    assert!((length - (want * 1e6) as i64).abs() <= 1000, "{ask}: {length}");
    joined(board(s), id);
    assert_eq!(faults(s), Vec::<Value>::new(), "{ask}");
    r
}

/// What `command` says when it is refused; the board has to be as it was.
fn refused(s: &mut Session, command: &str, ask: Value) -> String {
    let was = board(s).clone();
    let e = s.run(command, ask.clone()).err().unwrap_or_else(|| panic!("{command} {ask} was not refused")).to_string();
    assert_eq!(*board(s), was, "{ask}");
    e
}

/// The errors but for the ends of tracks that are only there to be in the way.
fn close(s: &mut Session) -> Vec<Value> {
    faults(s).into_iter().filter(|v| v["kind"] != "net_antenna").collect()
}

fn members(s: &Session) -> Vec<Sel> {
    board(s).tunings[0].members().map(|m| Sel::Board { board: 0, id: m.0 }).collect()
}

fn tracks(b: &Board) -> usize {
    b.items.iter().filter(|i| matches!(i.kind, Kind::Track { .. } | Kind::Arc { .. })).count()
}

/// Trying every number of bumps took close to a minute here, reached or not.
#[test]
fn a_long_track_is_fitted_quickly() {
    for fence in [false, true] {
        let (mut s, _) = straight(300.0);
        for k in 0..if fence { 40 } else { 0 } {
            let x = 2.0 + k as f64 * 7.5;
            line(&mut s, "Z", (x, 1.5), (x + 0.5, 1.5));
            line(&mut s, "Z", (x, -1.5), (x + 0.5, -1.5));
        }
        let id = tune(&mut s, json!({"net": "A", "target": "305mm"}));
        let start = Instant::now();
        s.run("pcb.tuning.set", json!({"id": id, "target": "540mm"})).unwrap();
        let reached = start.elapsed();
        let l = &listed(&mut s)[0];
        assert!((l["length"].as_i64().unwrap() - 540 * MM).abs() <= 1000, "{l}");
        joined(board(&s), id);
        assert_eq!(close(&mut s), Vec::<Value>::new());
        s.undo();
        let start = Instant::now();
        let e = refused(&mut s, "pcb.tuning.set", json!({"id": id, "target": "15000mm"}));
        let no = start.elapsed();
        assert!(e.contains("short of the 15000.000mm target"), "{e}");
        assert!(reached.max(no) < Duration::from_secs(5), "fence {fence}: {reached:?} and {no:?}");
    }
}

#[test]
fn a_bump_size_of_zero_or_less_is_refused() {
    for (ask, word) in [
        (json!({"net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "-0.2mm"}), "spacing"),
        (json!({"net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "0mm"}), "spacing"),
        (json!({"net": "A", "target": "26mm", "amplitude": "0mm", "spacing": "0.4mm"}), "amplitude"),
    ] {
        let (mut s, _) = straight(20.0);
        let was = board(&s).clone();
        let e = s.run("pcb.route.tune_length", ask.clone()).unwrap_err().to_string();
        assert!(e.contains(word) && e.contains("above 0"), "{ask}: {e}");
        assert_eq!(*board(&s), was, "{ask}");
    }
}

/// The net is as long as its shortest way, whatever the bumps add on the other.
#[test]
fn bumps_beside_a_shorter_way_are_refused() {
    let (mut s, t) = straight(20.0);
    for (a, b) in [((0.0, 0.0), (0.0, 1.5)), ((0.0, 1.5), (20.0, 1.5)), ((20.0, 1.5), (20.0, 0.0))] {
        line(&mut s, "A", a, b);
    }
    let id = tune(&mut s, json!({"item": t, "side": "right", "target": "22mm"}));
    let e = refused(&mut s, "pcb.tuning.set", json!({"id": id, "target": "30mm", "side": "right"}));
    assert!(e.contains("23.000mm, 7.000mm short of the 30.000mm target") && e.contains("another way round"), "{e}");
    set(&mut s, id, json!({"target": "22.5mm", "side": "right"}), 22.5);
}

/// The net's own bumps do not count for the longest net of its group.
#[test]
fn a_target_from_the_rules_gets_shorter_too() {
    let (mut s, _) = straight(20.0);
    pad(&mut s, "a", "B", 0.0, 10.0);
    let b = line(&mut s, "B", (0.0, 10.0), (26.0, 10.0));
    pad(&mut s, "b", "B", 26.0, 10.0);
    s.run("rules.set", json!({"name": "M", "kind": "MatchedLengths", "scope1": "InNet('A') or InNet('B')", "values": {"TOLERANCE": "0.01mm"}})).unwrap();
    let id = tune(&mut s, json!({"net": "A"}));
    assert_eq!(listed(&mut s)[0]["target_from"], json!("rules"));
    let far = board(&s).items.iter().rfind(|i| matches!(i.kind, Kind::Pad(_))).unwrap().id.0;
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": b}, {"in": "board", "board": 0, "id": far}]})).unwrap();
    line(&mut s, "B", (0.0, 10.0), (23.0, 10.0));
    pad(&mut s, "b", "B", 23.0, 10.0);
    let r = s.run("pcb.tuning.match_target", json!({"id": id})).unwrap();
    assert!((r["pattern"]["length"].as_i64().unwrap() - 23 * MM).abs() <= 1000 && r["pattern"]["target"] == json!(23 * MM), "{r}");
    assert_eq!(faults(&mut s), Vec::<Value>::new());
    s.undo();
    let r = set(&mut s, id, json!({"target_from": "rules"}), 23.0);
    assert_eq!(r["pattern"]["target"], json!(23 * MM));
}

#[test]
fn a_pattern_with_a_new_width_can_still_be_changed() {
    for (ask, want) in [
        (json!({"amplitude": "1.2mm"}), 26.0), (json!({"space": "0.2mm"}), 26.0), (json!({"size": "auto"}), 26.0), (json!({"target": "25mm"}), 25.0),
        (json!({"from": ["4mm", 0], "to": ["16mm", 0]}), 26.0),
    ] {
        let (mut s, _) = straight(20.0);
        let id = tune(&mut s, json!({"net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "0.4mm"}));
        let items = members(&s);
        s.run("pcb.items.set", json!({"items": items, "width": "0.3mm"})).unwrap();
        // The legs are where they were, so there is less between them.
        assert_eq!(listed(&mut s)[0]["space"], json!(300_000));
        set(&mut s, id, ask, want);
        assert!(board(&s).tunings[0].lanes[0].base[0].width == 300_000);
    }
}

#[test]
fn a_run_can_go_to_the_ends_of_the_track() {
    for off in [0.0, 0.05, 0.1, 0.2, 0.3, 0.4, 1.0] {
        let (mut s, t) = straight(10.0);
        let id = tune(&mut s, json!({"item": t, "target": "14mm", "amplitude": "1mm", "spacing": "0.4mm"}));
        set(&mut s, id, json!({"target": "13mm", "from": [format!("{off}mm"), 0], "to": [format!("{}mm", 10.0 - off), 0]}), 13.0);
    }
    // Copper beside the first part of it: the bumps start after that, not in the middle.
    let (mut s, t) = straight(10.0);
    let id = tune(&mut s, json!({"item": t, "from": ["5mm", 0], "to": ["9mm", 0], "target": "12mm"}));
    for y in [-1.0, 1.0] {
        line(&mut s, "Z", (0.0, 0.6 * y), (3.0, 0.6 * y));
        line(&mut s, "Y", (0.0, 1.6 * y), (10.0, 1.6 * y));
    }
    s.run("pcb.tuning.set", json!({"id": id, "target": "19mm", "from": [0, 0], "to": ["10mm", 0]})).unwrap();
    assert!((listed(&mut s)[0]["length"].as_i64().unwrap() - 19 * MM).abs() <= 1000);
    assert_eq!(close(&mut s), Vec::<Value>::new());
}

/// A tolerance given here counts at the next edit as well, whatever file the pattern is from.
#[test]
fn a_tolerance_given_to_an_imported_pattern_is_kept() {
    let (mut s, _) = straight(20.0);
    let id = tune(&mut s, json!({"net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "0.4mm"}));
    s.project.boards[0].tunings[0].origin = Some(Origin { file: "B.PcbDoc".into(), stream: "SmartUnions".into(), index: 0 });
    s.run("pcb.tuning.set", json!({"id": id, "target": "40mm", "amplitude": "0.5mm", "tolerance": "15mm"})).unwrap();
    for (command, ask) in [("pcb.tuning.set", json!({"id": id, "target": "40.5mm"})), ("pcb.tuning.match_target", json!({"id": id}))] {
        let r = s.run(command, ask).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_eq!(r["pattern"]["on_target"], json!(true), "{r}");
    }
}

/// Our side has the bumps on another layer, theirs has the pattern moved: settled our way, the
/// pattern's line is not where its copper is, and deleting it would open the net.
#[test]
fn a_merge_that_parts_a_pattern_from_its_copper_leaves_tracks() {
    let (mut s, _) = straight(20.0);
    let id = tune(&mut s, json!({"net": "A", "target": "26mm"}));
    let base = board(&s).clone();
    let items = members(&s);
    let mut edit = |command: &str, ask: Value| {
        s.run(command, ask).unwrap();
        let b = board(&s).clone();
        s.undo();
        b
    };
    let ours = edit("pcb.items.set", json!({"items": items, "layer": "bottom"}));
    // With a pad of its net, as its tracks alone only slide along their track.
    let mut moved = items.clone();
    let pad = base.items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad { .. })).unwrap().id.0;
    moved.push(Sel::Board { board: 0, id: pad });
    let theirs = edit("edit.move", json!({"items": moved, "dx": 0, "dy": "2mm"}));
    let target = edit("pcb.tuning.set", json!({"id": id, "target": "30mm"}));
    let text = |b: &Board| write_board(b).unwrap();
    for (a, b) in [(&ours, &theirs), (&ours, &target), (&target, &theirs)] {
        for prefer in ["ours", "theirs"] {
            let m = coppercraft_vcs::merge::merge_prefer(&text(&base), &text(a), &text(b), Some(prefer));
            let got = read_board(&m.text).unwrap();
            got.tunings.iter().for_each(|t| joined(&got, t.id.0));
        }
    }
    let m = coppercraft_vcs::merge::merge_prefer(&text(&base), &text(&ours), &text(&theirs), Some("ours"));
    let got = read_board(&m.text).unwrap();
    assert!(got.tunings.is_empty());
    assert_eq!(tracks(&got), tracks(&base));
    // A board that is as it was drawn keeps it.
    assert_eq!(read_board(&text(&ours)).unwrap().tunings, ours.tunings);
}

#[test]
fn a_lower_tolerance_fits_a_short_auto_pattern_again() {
    let (mut s, _) = straight(20.0);
    let id = tune(&mut s, json!({"net": "A", "target": "26mm"}));
    s.run("pcb.tuning.set", json!({"id": id, "tolerance": "5mm"})).unwrap();
    let r = s.run("pcb.tuning.set", json!({"id": id, "target": "26mm"})).unwrap();
    assert_eq!(r["redrawn"], json!(false));
    // Shorter than the target, but near enough, until the tolerance is lowered.
    s.project.boards[0].tunings[0].settings.target = Some(30 * MM);
    let r = set(&mut s, id, json!({"tolerance": "4.5mm"}), 26.0);
    assert_eq!(r["redrawn"], json!(false));
    let r = set(&mut s, id, json!({"tolerance": "0.01mm"}), 30.0);
    assert_eq!(r["redrawn"], json!(true));
}

#[test]
fn a_pattern_moves_past_a_branch() {
    let (mut s, t) = straight(40.0);
    line(&mut s, "A", (20.0, 0.0), (20.0, 3.0));
    let id = tune(&mut s, json!({"item": t, "from": ["2mm", 0], "to": ["18mm", 0], "target": "46mm"}));
    let whole = board(&s).tunings[0].lanes[0].base[0];
    assert!(whole.b.x < 20 * MM);
    // Where the branch cut the track in two, the other part is not this pattern's.
    match s.run("pcb.tuning.set", json!({"id": id, "from": ["22mm", 0], "to": ["38mm", 0]})) {
        Ok(_) => {
            joined(board(&s), id);
            assert!(board(&s).tunings[0].lanes[0].base[0].a.x > 20 * MM);
            assert_eq!(close(&mut s), Vec::<Value>::new());
        }
        Err(e) => assert!(e.to_string().contains("leave no run on the straight track"), "{e}"),
    }
}

/// A pair whose second track is 100 nm out of parallel: its ends stay on its own line, and it is
/// one track again without the bumps.
#[test]
fn a_pair_a_little_out_of_parallel_is_two_tracks_again() {
    let mut s = session();
    let mut first = 0;
    for (net, y, z) in [("D+", 0.0, 0.0), ("D-", -0.4, -0.4001)] {
        pad(&mut s, "a", net, 0.0, y);
        pad(&mut s, "b", net, 28.0, z);
        let id = line(&mut s, net, (0.0, y), (28.0, z));
        first = if first == 0 { id } else { first };
    }
    s.run("pcb.diff_pair.set", json!({"name": "D", "positive": "D+", "negative": "D-"})).unwrap();
    let id = tune(&mut s, json!({"item": first, "pair": "D", "target": "34mm", "amplitude": "1mm", "spacing": "0.3mm"}));
    s.run("pcb.tuning.set", json!({"id": id, "from": ["5mm", 0], "to": ["19mm", 0]})).unwrap();
    joined(board(&s), id);
    s.run("pcb.tuning.delete", json!({"id": id})).unwrap();
    assert_eq!(tracks(board(&s)), 2, "{:?}", board(&s).items);
}
