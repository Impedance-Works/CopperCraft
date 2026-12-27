use super::super::speed_tests::{Dice, board as plain, random};
use super::{EDITS, joined};
use crate::{Sel, Session};
use coppercraft_model::geom::{Coord, Point, distance_to_segment, pt};
use coppercraft_model::pcb::{self, Kind, Layer};
use coppercraft_model::{Id, Shared};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn board() -> Session {
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
    s
}

fn line(s: &mut Session, pts: Value, net: &str) -> Vec<u64> {
    let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": pts, "width": "0.25mm", "net": net})).unwrap();
    r["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect()
}

fn tracks(s: &Session, net: &str) -> Vec<(u64, [Point; 2])> {
    let b = &s.project.boards[0];
    b.items.iter().filter(|i| i.net == b.net(net)).filter_map(|i| if let Kind::Track { a, b, .. } = i.kind { Some((i.id.0, [a, b])) } else { None }).collect()
}

fn sel(id: u64) -> Value {
    json!([{"in": "board", "board": 0, "id": id}])
}

/// Whether the track runs between these two places, in millimetres, either way round.
fn runs(line: [Point; 2], a: (f64, f64), b: (f64, f64)) -> bool {
    let at = |p: (f64, f64)| pt((p.0 * 1e6) as Coord, (p.1 * 1e6) as Coord);
    line == [at(a), at(b)] || line == [at(b), at(a)]
}

#[test]
fn a_dragged_pair_in_pieces_is_one_track_each() {
    let mut s = board();
    // A pair at 45 degrees, 0.4 mm apart, its long run in three pieces.
    let pos = line(&mut s, json!([["5mm", "10mm"], ["10mm", "10mm"], ["12mm", "12mm"], ["15mm", "15mm"], ["20mm", "20mm"], ["25mm", "20mm"]]), "D_P");
    line(&mut s, json!([["5mm", "9.5mm"], ["10.2mm", "9.5mm"], ["12.2mm", "11.5mm"], ["15.2mm", "14.5mm"], ["20.2mm", "19.5mm"], ["25mm", "19.5mm"]]), "D_N");
    let before = s.project.clone();
    // The run stretches along its own line to follow the track before it.
    let drag = json!({"items": sel(pos[0]), "dx": 0, "dy": "-0.5mm"});
    let shown = s.preview("pcb.drag", drag.clone()).unwrap();
    s.run("edit.select", json!({"items": sel(pos[0])})).unwrap();
    let r = s.run("pcb.drag", drag).unwrap();
    assert!(r["joined"].as_array().is_some_and(|j| j.len() == 4), "{r}");
    let slanted = |net| tracks(&s, net).into_iter().filter(|(_, [a, b])| (a.x - b.x).abs() > 3_000_000 && a.y != b.y).count();
    assert_eq!((slanted("D_P"), slanted("D_N")), (1, 1), "{:?}", tracks(&s, "D_P"));
    // What the drag showed is what it left, in fewer pieces.
    same_copper(&shown.boards[0], &s.project.boards[0], 0);
    let ids: Vec<u64> = s.project.boards[0].items.iter().map(|i| i.id.0).collect();
    assert!(!s.selection.is_empty() && s.selection.iter().all(|x| matches!(x, Sel::Board { id, .. } if ids.contains(id))), "{:?}", s.selection);
    s.run("edit.undo", json!({})).unwrap();
    assert!(s.project.boards[0] == before.boards[0]);
}

#[test]
fn a_dragged_end_names_the_track_that_is_left() {
    let mut s = board();
    let old = line(&mut s, json!([["5mm", "5mm"], ["10mm", "8mm"], ["15mm", "5mm"]]), "A");
    let r = s.run("edit.move.drag_track_end", json!({"board": 0, "at": ["10mm", "8mm"], "to": ["10mm", "5mm"]})).unwrap();
    let left = tracks(&s, "A");
    assert!(left.len() == 1 && runs(left[0].1, (5.0, 5.0), (15.0, 5.0)), "{left:?}");
    assert_eq!((left[0].0, &r["moved"]), (old[0], &json!([old[0]])), "{r}");
    // A track squeezed to nothing is not there to name.
    let mut s = board();
    let old = line(&mut s, json!([["5mm", "5mm"], ["10mm", "8mm"], ["15mm", "5mm"]]), "A");
    let r = s.run("edit.move.drag_track_end", json!({"board": 0, "at": ["10mm", "8mm"], "to": ["15mm", "5mm"]})).unwrap();
    assert_eq!((tracks(&s, "A").len(), &r["moved"]), (1, &json!([old[0]])), "{r}");
}

#[test]
fn equalized_nets_are_joined_once_at_the_end() {
    let start = || {
        let mut s = board();
        line(&mut s, json!([["5mm", "33mm"], ["5mm", "40mm"], ["45mm", "40mm"]]), "LONG");
        line(&mut s, json!([["10mm", "20mm"], ["14mm", "20mm"], ["30mm", "20mm"], ["36mm", "20mm"], ["45mm", "20mm"]]), "SHORT");
        s
    };
    let (mut both, mut one) = (start(), start());
    let r = both.run("pcb.tools.equalize_net_lengths", json!({"board": 0, "nets": ["LONG", "SHORT"]})).unwrap();
    assert!(r["tuned"] == json!(["SHORT"]) && r["joined"].as_array().is_some_and(|j| !j.is_empty()), "{r}");
    // As when the net is tuned by itself.
    let target = coppercraft_drc::net_length(&one.project.boards[0], one.project.boards[0].net("LONG").unwrap());
    one.run("pcb.route.tune_length", json!({"board": 0, "net": "SHORT", "target": target})).unwrap();
    let lines = |s: &Session| tracks(s, "SHORT").into_iter().map(|t| t.1).collect::<Vec<_>>();
    assert_eq!(lines(&both), lines(&one));
    both.run("edit.undo", json!({})).unwrap();
    assert_eq!(lines(&both), lines(&start()));
}

#[test]
fn a_track_with_settings_of_its_own_in_altium_stays() {
    let mut s = board();
    let old = line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"], ["20mm", "5mm"]]), "A");
    s.project.boards.iter_mut().for_each(|b| b.own_settings.push(pcb::OwnSettings { id: Id(old[0]) }));
    s.run("pcb.route.glossing.gloss_all", json!({"board": 0})).unwrap();
    let left = tracks(&s, "A");
    assert!(left.len() == 2 && left[0].0 == old[0] && runs(left[0].1, (5.0, 5.0), (10.0, 5.0)), "{left:?}");
}

#[test]
fn a_route_that_goes_on_from_a_track_is_part_of_it() {
    let mut s = board();
    let old = line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"]]), "A");
    let r = s.run("pcb.route.interactive", json!({"from": ["15mm", "5mm"], "layer": 0, "to_points": [["25mm", "5mm"]], "width": "0.25mm"})).unwrap();
    let left = tracks(&s, "A");
    assert_eq!(left.len(), 1, "{left:?} {r}");
    assert_eq!((left[0].0, runs(left[0].1, (5.0, 5.0), (25.0, 5.0))), (old[0], true), "the oldest id stays: {left:?}");
    assert_eq!(r["ids"], json!([old[0]]), "{r}");
}

#[test]
fn deleting_the_branch_at_a_joint_joins_the_line() {
    let mut s = board();
    let ids = line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"], ["20mm", "5mm"]]), "A");
    let branch = line(&mut s, json!([["10mm", "5mm"], ["10mm", "15mm"]]), "A")[0];
    s.selection = ids[1..].iter().map(|id| Sel::Board { board: 0, id: *id }).collect();
    // The same on another net, far from the edit: nothing happens to it.
    line(&mut s, json!([["5mm", "30mm"], ["10mm", "30mm"], ["15mm", "30mm"]]), "B");
    s.run("edit.delete", json!({"items": sel(branch)})).unwrap();
    let left = tracks(&s, "A");
    assert!(left.len() == 1 && runs(left[0].1, (5.0, 5.0), (20.0, 5.0)), "{left:?}");
    assert_eq!(s.selection, [Sel::Board { board: 0, id: left[0].0 }]);
    assert_eq!(tracks(&s, "B").len(), 2);
}

#[test]
fn deleting_one_piece_leaves_the_others_as_they_were() {
    let mut s = board();
    let ids = line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"], ["20mm", "5mm"]]), "A");
    s.run("edit.delete", json!({"items": sel(ids[0])})).unwrap();
    assert_eq!(tracks(&s, "A").len(), 2, "the joint of the other two is not where the edit was");
}

#[test]
fn a_joint_with_something_on_it_stays() {
    let mut s = board();
    line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"], ["20mm", "5mm"]]), "A");
    line(&mut s, json!([["10mm", "5mm"], ["10mm", "15mm"]]), "A");
    s.run("pcb.place.via", json!({"board": 0, "at": ["15mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap();
    s.run("pcb.route.interactive", json!({"from": ["20mm", "5mm"], "layer": 0, "to_points": [["25mm", "5mm"]], "width": "0.25mm"})).unwrap();
    let left = tracks(&s, "A");
    assert_eq!(left.len(), 4, "only the new piece joined: {left:?}");
    assert!(left.iter().any(|t| runs(t.1, (15.0, 5.0), (25.0, 5.0))));
}

#[test]
fn pieces_that_overlap_are_one() {
    // The older track, the pieces to put over it, and how many tracks that leaves with a stub on `C`.
    for (a, b, stub, count) in [
        ((5.0, 15.0), (10.0, 20.0), None, 1),
        ((5.0, 20.0), (8.0, 12.0), None, 1),
        ((8.0, 12.0), (5.0, 20.0), None, 1),
        ((5.0, 20.0), (5.0, 20.0), None, 1),
        // A branch at an end of the piece inside keeps its joint.
        ((5.0, 20.0), (8.0, 12.0), Some(8.0), 3),
        // One part-way along both is on the line all the same.
        ((5.0, 20.0), (8.0, 12.0), Some(10.0), 2),
    ] {
        let mut s = board();
        let at = |x: f64| json!([format!("{x}mm"), "5mm"]);
        let old = line(&mut s, json!([at(a.0), at(a.1)]), "A")[0];
        line(&mut s, json!([at(b.0), at(b.1)]), "A");
        if let Some(x) = stub {
            line(&mut s, json!([at(x), [format!("{x}mm"), "15mm"]]), "A");
        }
        let mut was = pcb::Board::clone(&s.project.boards[0]);
        let now = was.clone();
        // As if the edit had put the second one down.
        was.items.retain(|i| i.id.0 <= old);
        let left = joined(&was, &now);
        assert_eq!(now.items.len() - left.as_ref().map_or(0, |j| j.into.len()), count, "{a:?} {b:?} {stub:?}");
        if let Some(j) = left {
            assert!(j.lines.iter().all(|(id, k)| id.0 == old && matches!(k, Kind::Track { a: p, b: q, .. } if runs([*p, *q], (a.0.min(b.0), 5.0), (a.1.max(b.1), 5.0)))));
        }
    }
}

#[test]
fn a_tiny_piece_between_two_corners_keeps_them_together() {
    let mut s = board();
    // Two legs that meet at a top 2 nm long, as a drag as far as it goes leaves them.
    let (p, q) = (pt(6_000_001, 5_000_000), pt(5_999_999, 5_000_000));
    let old = line(&mut s, json!([[1_000_001, 0], [p.x, p.y]]), "A")[0];
    line(&mut s, json!([[p.x, p.y], [q.x, q.y], [10_999_999, 0]]), "A");
    let now = pcb::Board::clone(&s.project.boards[0]);
    let mut was = now.clone();
    was.items.retain(|i| i.id.0 <= old);
    assert!(joined(&was, &now).is_none(), "the legs would end 2 nm apart");
}

#[test]
fn a_union_keeps_its_pieces_and_break_track_its_break() {
    let mut s = board();
    let ids = line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"]]), "A");
    let branch = line(&mut s, json!([["10mm", "5mm"], ["10mm", "15mm"]]), "A")[0];
    let id = s.project.new_id();
    s.project.boards[0].unions.push(pcb::Union { id, members: vec![Id(ids[0])] });
    s.run("edit.delete", json!({"items": sel(branch)})).unwrap();
    assert_eq!(tracks(&s, "A").len(), 2);
    let whole = line(&mut s, json!([["5mm", "25mm"], ["15mm", "25mm"]]), "B")[0];
    s.run("edit.move.break_track", json!({"board": 0, "item": whole, "at": ["10mm", "25mm"]})).unwrap();
    assert!(tracks(&s, "B").len() > 1);
    assert!(EDITS.iter().all(|id| s.command(id).is_some()), "every edit is a command");
}

#[test]
fn pours_stay_up_to_date() {
    let mut s = board();
    line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["45mm", "5mm"]]), "A");
    let branch = line(&mut s, json!([["10mm", "5mm"], ["10mm", "3mm"]]), "A")[0];
    // Far from the branch, near the track that gets longer.
    s.run("pcb.pour.add", json!({"board": 0, "layer": 0, "points": [["35mm", "2mm"], ["48mm", "2mm"], ["48mm", "10mm"], ["35mm", "10mm"]]})).unwrap();
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    assert!(!coppercraft_pour::pour_ids(&s.project.boards[0]).is_empty() && coppercraft_pour::stale(&s.project.boards[0]).is_empty());
    s.run("edit.delete", json!({"items": sel(branch)})).unwrap();
    assert_eq!(tracks(&s, "A").len(), 1);
    assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty());
}

type Lines = BTreeMap<(Layer, Coord, Option<pcb::NetId>), Vec<[Point; 2]>>;

fn lines(b: &pcb::Board) -> Lines {
    let mut out = Lines::new();
    for i in &b.items {
        if let Kind::Track { layer, a, b, width } = i.kind {
            out.entry((layer, width, i.net)).or_default().push([a, b]);
        }
    }
    out
}

/// The tracks of both boards cover the same places, to a few nanometres.
fn same_copper(was: &pcb::Board, now: &pcb::Board, seed: u64) {
    let (p, q) = (lines(was), lines(now));
    for (these, those) in [(&p, &q), (&q, &p)] {
        for (like, all) in these {
            for [a, z] in all {
                for k in 0..=40 {
                    let x = pt(a.x + (z.x - a.x) * k / 40, a.y + (z.y - a.y) * k / 40);
                    let on = those.get(like).is_some_and(|t| t.iter().any(|t| distance_to_segment(x, t[0], t[1]) <= super::OFF + 2.0));
                    assert!(on, "seed {seed}: {x:?} of {a:?}-{z:?} on {like:?}");
                }
            }
        }
    }
}

fn apply(b: &pcb::Board, j: &super::Joined) -> pcb::Board {
    let mut b = b.clone();
    b.items.retain(|i| !j.into.contains_key(&i.id.0));
    for i in &mut b.items {
        if let Some(k) = j.lines.get(&i.id) {
            i.kind = k.clone();
        }
    }
    b
}

#[test]
fn random_boards_keep_their_copper_and_connections() {
    let b = plain(false);
    let (mut joins, mut boards) = (0, 0);
    for seed in 1..=1_500 {
        let (mut now, new) = random(&b, seed);
        let mut r = Dice(seed.wrapping_mul(0x9e37_79b9) | 1);
        // More of what joins: pieces that go on from a track or lie on it.
        let on: Vec<pcb::Item> = now.items.iter().filter(|i| matches!(i.kind, Kind::Track { .. })).map(|i| pcb::Item::clone(i)).collect();
        for (k, i) in on.iter().enumerate() {
            if r.one_in(2) {
                continue;
            }
            let Kind::Track { layer, a, b, width } = i.kind else { continue };
            let at = |t: i64| pt(a.x + (b.x - a.x) * t / 4, a.y + (b.y - a.y) * t / 4);
            let (from, to) = [(4, 8), (1, 3), (2, 6), (0, 4), (-2, 0)][r.below(5) as usize];
            now.items.push(pcb::Item { id: Id(5_000 + k as u64), origin: None, net: i.net, kind: Kind::Track { layer, a: at(from), b: at(to), width } }.into());
        }
        let mut old = now.clone();
        old.items.retain(|i| !new.contains(&i.id) && i.id.0 < 5_000);
        let Some(j) = joined(&old, &now) else { continue };
        let left = apply(&now, &j);
        assert_eq!(left.items.len() + j.into.len(), now.items.len(), "seed {seed}");
        assert!(j.into.values().all(|id| left.items.iter().any(|i| i.id.0 == *id)), "seed {seed}");
        let was_there = |id: u64| old.items.iter().any(|i| i.id.0 == id);
        assert!(j.into.iter().all(|(gone, to)| !was_there(*gone) || was_there(*to)), "seed {seed}: an id from before the edit went for a new one");
        same_copper(&now, &left, seed);
        assert_eq!(coppercraft_drc::ratsnest(&now).len(), coppercraft_drc::ratsnest(&left).len(), "seed {seed}");
        // The same edit again on what that left: nothing more to do.
        let mut again = left.clone();
        again.items.retain(|i| was_there(i.id.0) && !j.into.values().any(|id| i.id.0 == *id));
        assert!(joined(&again, &left).is_none(), "seed {seed}: something was left to join");
        (joins, boards) = (joins + j.into.len(), boards + 1);
    }
    eprintln!("{joins} joins on {boards} boards");
    assert!(boards > 500, "{joins} joins on {boards} boards");
}

/// How long the step takes on a board of 60,000 tracks: run by hand, with --nocapture.
#[test]
#[ignore]
fn how_long_it_takes() {
    let mut b = plain(false);
    for k in 0..60_000i64 {
        let a = pt(k % 300 * 1_000_000, k / 300 * 500_000);
        b.items.push(pcb::Item { id: Id(10 + k as u64), origin: None, net: Some(pcb::NetId((k % 2) as _)), kind: Kind::Track { layer: Layer::Copper(0), a, b: a + pt(900_000, 0), width: 150_000 } }.into());
    }
    let mut now = b.clone();
    let at = pt(100_900_000, 5_000_000);
    now.items.push(pcb::Item { id: Id(900_000), origin: None, net: Some(pcb::NetId(0)), kind: Kind::Track { layer: Layer::Copper(0), a: at, b: at + pt(50_000, 0), width: 150_000 } }.into());
    let mut fewer = b.clone();
    fewer.items.remove(5);
    let mut all = b.clone();
    all.items.iter_mut().for_each(|i| if let Kind::Track { width, .. } = &mut i.kind { *width += 1 });
    for (what, now) in [("one new track that joins", &now), ("one track deleted, none join", &fewer), ("every track changed, none join", &all), ("nothing changed", &b)] {
        let start = std::time::Instant::now();
        let n = joined(&b, now).map_or(0, |j| j.into.len());
        eprintln!("TIME {what}: {:?}, {n} joined", start.elapsed());
    }
    // With a pour over all of it.
    let outline = vec![pt(-1_000_000, -1_000_000), pt(301_000_000, -1_000_000), pt(301_000_000, 101_000_000), pt(-1_000_000, 101_000_000)];
    now.items.push(pcb::Item { id: Id(900_001), origin: None, net: None, kind: Kind::Pour(pcb::Pour { name: "P".into(), layer: Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Shared::new(vec![]), poured: 0 }) }.into());
    let start = std::time::Instant::now();
    let set = coppercraft_pour::Settings::from_board(&now);
    coppercraft_pour::repour_many(&mut now, &[Id(900_001)], &set).unwrap();
    eprintln!("TIME pouring: {:?}", start.elapsed());
    let was = now.clone();
    let start = std::time::Instant::now();
    coppercraft_pour::same_copper(&was, &mut now, &[Layer::Copper(0)]);
    eprintln!("TIME keeping the pour up to date: {:?}", start.elapsed());
    assert!(coppercraft_pour::stale(&now).is_empty());
}
