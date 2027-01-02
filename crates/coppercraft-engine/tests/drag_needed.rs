//! Push Obstacles while dragging moves only what is in the way of where the drag is now, on
//! examples/usb-hub: nothing far off, nothing left over from the way there. And what is dragged
//! together does not end up too close to itself.

use crate::spread::spread;
use coppercraft_drc::ItemRef;
use coppercraft_engine::Session;
use coppercraft_model::geom::{Coord, Point, distance_to_segment, pt};
use coppercraft_model::pcb::{self, Board, Kind, Layer};
use coppercraft_model::{Id, Project, Shared};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The board an example's script builds, before its outputs.
fn built(name: &str, script: &str) -> Project {
    let script: Value = serde_json::from_str(script).unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut steps: Vec<Value> = script.as_array().unwrap().iter().filter(|s| !matches!(s["command"].as_str(), Some("project.add_template" | "outjob.run" | "pcb.drc" | "design.check"))).cloned().collect();
    for c in steps.iter_mut().filter(|c| c["command"] == "project.save") {
        c["params"]["path"] = json!(root.path().join(format!("{name}.ccprj")));
    }
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps)).unwrap();
    s.project
}

fn session(p: &Project) -> Session {
    let mut s = coppercraft_engine::session();
    s.project = p.clone();
    s
}

/// The hub board, built once.
fn hub() -> Session {
    static HUB: OnceLock<Project> = OnceLock::new();
    session(HUB.get_or_init(|| built("usb-hub", include_str!("../../../examples/usb-hub/design.json"))))
}

const FOUR: &str = include_str!("../../../examples/usb-4layer/design.json");

/// The 4-layer USB board, built once.
fn four() -> Session {
    static BUILT: OnceLock<Project> = OnceLock::new();
    session(BUILT.get_or_init(|| built("usb-4layer", FOUR)))
}

/// The same board, its bumps with square corners.
fn four_square() -> Session {
    let script = FOUR.replace(r#"{"pair": "USB_D", "#, r#"{"corners": "square", "pair": "USB_D", "#);
    static BUILT: OnceLock<Project> = OnceLock::new();
    session(BUILT.get_or_init(|| built("usb-4layer", &script)))
}

/// What the board looks like while `id` is dragged by `d`, as the app asks for it.
fn dragged(s: &mut Session, id: Id, d: Point, mode: &str) -> Result<Board, String> {
    let p = s.preview("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": id.0}], "dx": d.x, "dy": d.y, "mode": mode})).map_err(|e| e.to_string())?;
    Ok((*p.boards[0]).clone())
}

fn copper(b: &Board) -> HashMap<Id, (Option<u32>, Kind)> {
    b.items.iter().filter(|i| matches!(i.kind, Kind::Track { .. } | Kind::Via(_))).map(|i| (i.id, (i.net.map(|n| n.0), i.kind.clone()))).collect()
}

/// Layer (None: all of them), ends and width of a track or via.
fn line(k: &Kind) -> (Option<Layer>, Point, Point, Coord) {
    match k {
        Kind::Track { layer, a, b, width } => (Some(*layer), *a, *b, *width),
        Kind::Via(v) => (None, v.at, v.at, v.diameter),
        _ => unreachable!("tracks and vias only"),
    }
}

/// Whether two pieces of copper of different nets are closer than the board's 0.15 mm clearance.
fn clash(p: &(Option<u32>, Kind), q: &(Option<u32>, Kind)) -> bool {
    let ((lp, a, b, w), (lq, c, d, v)) = (line(&p.1), line(&q.1));
    if p.0 == q.0 || (lp.is_some() && lq.is_some() && lp != lq) {
        return false;
    }
    let side = |p: Point, q: Point, r: Point| (q - p).cross(r - p).signum();
    let cross = side(a, b, c) * side(a, b, d) < 0 && side(c, d, a) * side(c, d, b) < 0;
    let gap = [distance_to_segment(a, c, d), distance_to_segment(b, c, d), distance_to_segment(c, a, b), distance_to_segment(d, a, b)].into_iter().fold(f64::MAX, f64::min);
    cross || gap - ((w + v) as f64 / 2.0) < 150_002.0
}

/// The tracks and vias the push moved that had no need to: where they were is clear of all that was
/// dragged and all else that moved. A line (tracks joined end to end) moves as one, and with a via.
fn needless(s: &mut Session, id: Id, d: Point) -> Result<(usize, Vec<Id>), String> {
    let pushed = copper(&dragged(s, id, d, "shove")?);
    let start = copper(&s.project.boards[0]);
    let mut before = copper(&dragged(s, id, d, "ignore")?);
    // Pushing, a pair with bumps stops at what cannot move and with pushing off it does not: look at
    // what was there with the pair in the same place.
    if let (Some(from), Some(now), Some(on)) = (start.get(&id), pushed.get(&id), before.get(&id))
        && now != on
        && !group(&mut session(&s.project), &[id.0], (d.x, d.y), "shove")?["note"].is_null()
    {
        let ((_, a, b, _), (_, p, ..)) = (line(&from.1), line(&now.1));
        let n = pt(a.y - b.y, b.x - a.x);
        let t = (p - a).dot(n) as f64 / (n.dot(n) as f64).max(1.0);
        before = copper(&dragged(s, id, pt((n.x as f64 * t).round() as Coord, (n.y as f64 * t).round() as Coord), "ignore")?);
    }
    let moved: Vec<Id> = before.iter().filter(|(i, k)| pushed.get(i) != Some(k)).map(|(i, _)| *i).collect();
    let new: Vec<_> = pushed.iter().filter(|(i, k)| start.get(i) != Some(k)).map(|(_, k)| k).collect();
    let mut ok: HashSet<Id> = moved.iter().copied().filter(|i| new.iter().any(|n| clash(&before[i], n))).collect();
    loop {
        let more: Vec<Id> = moved.iter().copied().filter(|i| !ok.contains(i) && matches!(before[i].1, Kind::Track { .. })).filter(|i| {
            let (_, a, b, _) = line(&before[i].1);
            ok.iter().any(|j| {
                let (_, c, d, _) = line(&before[j].1);
                before[j].0 == before[i].0 && [a, b].iter().any(|q| *q == c || *q == d)
            })
        }).collect();
        if more.is_empty() {
            break;
        }
        ok.extend(more);
    }
    Ok((moved.len(), moved.into_iter().filter(|i| !ok.contains(i)).collect()))
}

/// The via beside LED D6 where HS_IND comes up to it.
fn led_via(s: &Session) -> (Id, Point) {
    let b = &s.project.boards[0];
    let net = b.nets.iter().position(|n| n.name == "HS_IND").unwrap() as u32;
    let led = b.components.iter().find(|c| c.designator == "D6").unwrap().placement.at;
    b.items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind && i.net.is_some_and(|n| n.0 == net) { Some((i.id, v.at)) } else { None }).min_by_key(|v| v.1.distance(led) as i64).unwrap()
}

/// The HS_IND via beside D6 dragged about: the GND vias of C3 and R17, millimetres away, went along.
#[test]
fn a_dragged_via_leaves_far_vias_alone() {
    let mut s = hub();
    let (id, _) = led_via(&s);
    let vias = |b: &Board| copper(b).into_iter().filter(|(i, (_, k))| *i != id && matches!(k, Kind::Via(_))).collect::<HashMap<_, _>>();
    let was = vias(&s.project.boards[0]);
    // Left, up and to the left, and down and to the left, with nothing there.
    for (x, y) in [(-10, 0), (-10, 10), (-24, 10), (-24, -10)] {
        for k in 1..=10 {
            let d = pt(x * k * 10_000, y * k * 10_000);
            assert!(vias(&dragged(&mut s, id, d, "shove").unwrap()) == was, "a via moved when dragged by {d:?}");
        }
    }
    // Down and to the right it goes past the pad, and no via far away moves.
    let d = pt(989_949, -989_949);
    let now = vias(&dragged(&mut s, id, d, "shove").unwrap());
    assert!(now == was, "a via moved when dragged by {d:?}");
}

/// Out in small steps and back the same way: each place looks the same both times, the way there
/// does not show in where it ends, and back at the start nothing has moved.
#[test]
fn a_drag_out_and_back_restores_everything() {
    let mut s = hub();
    let (id, _) = led_via(&s);
    let start = s.project.clone();
    let mut pushes = 0;
    for (x, y) in [(1, 1), (1, -1), (2, 1)] {
        let places: Vec<Point> = (1..=20).map(|k| pt(x * k * 100_000, y * k * 100_000)).collect();
        let out: Vec<_> = places.iter().map(|&d| dragged(&mut s, id, d, "shove")).collect();
        pushes += out.iter().flatten().filter(|b| copper(b).iter().any(|(i, k)| k.0 != start.boards[0].items.iter().find(|q| q.id == id).unwrap().net.map(|n| n.0) && copper(&start.boards[0]).get(i) != Some(k))).count();
        for (&d, was) in places.iter().zip(&out).rev() {
            assert!(dragged(&mut s, id, d, "shove") == *was, "not the same on the way back at {d:?}");
        }
        assert!(s.project == start, "back at the start something has moved");
    }
    assert!(pushes > 5, "only {pushes} places pushed anything");
}

/// Any via or track of the board dragged any way: whatever is pushed was in the way.
#[test]
fn whatever_a_drag_pushes_was_in_the_way() {
    let items: Vec<Id> = hub().project.boards[0].items.iter().filter(|i| i.net.is_some() && matches!(i.kind, Kind::Track { .. } | Kind::Via(_))).map(|i| i.id).collect();
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let drags: Vec<(Id, Point)> = (0..1500)
        .map(|_| {
            let id = items[random(items.len() as u64) as usize];
            let mut by = || random(61) as i64 * 50_000 - 1_500_000;
            (id, pt(by(), by()))
        })
        .collect();
    // A preview changes nothing, so each batch may have a board of its own.
    let answers = spread(drags.chunks(25), |batch| {
        let mut s = hub();
        batch.iter().filter_map(|&(id, d)| needless(&mut s, id, d).ok().map(|(n, extra)| (id, d, n, extra))).collect::<Vec<_>>()
    });
    let (mut done, mut pushed, mut bad) = (0, 0, vec![]);
    for (id, d, n, extra) in answers.into_iter().flatten() {
        done += 1;
        pushed += usize::from(n > 0);
        if !extra.is_empty() {
            bad.push((id, d, extra));
        }
    }
    eprintln!("{done} drags, {pushed} pushed something, {} moved something needless", bad.len());
    assert!(pushed > 50, "only {pushed} of {done} drags pushed anything");
    assert!(bad.is_empty(), "{} drags moved what was not in the way, such as {:?}", bad.len(), &bad[..bad.len().min(5)]);
}

/// Drag several items of board 0 at once.
fn group(s: &mut Session, ids: &[u64], (dx, dy): (i64, i64), mode: &str) -> Result<Value, String> {
    let items: Vec<Value> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    s.run("pcb.drag", json!({"items": items, "dx": dx, "dy": dy, "mode": mode})).map_err(|e| e.to_string())
}

/// Clearance faults and shorts DRC finds between two tracks or vias, by id.
fn faults(s: &Session) -> HashSet<(Id, Id)> {
    let b = &s.project.boards[0];
    let free = copper(b);
    let found = coppercraft_drc::check(b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short));
    found.filter_map(|v| if let [ItemRef::Item(p), ItemRef::Item(q)] = v.items[..] { Some((p, q)) } else { None }).filter(|(p, q)| free.contains_key(p) && free.contains_key(q)).collect()
}

/// The id of the track of `net` that passes nearest to `at`: an exact end would move with a part's pads.
fn track(s: &Session, net: &str, at: Point) -> u64 {
    let b = &s.project.boards[0];
    let far = |i: &pcb::Item| if let Kind::Track { a, b, .. } = i.kind { Some(distance_to_segment(at, a, b)) } else { None };
    let on = b.items.iter().filter(|i| i.net.is_some_and(|n| b.nets[n.0 as usize].name == net)).filter_map(|i| Some((far(i)?, i.id.0)));
    on.min_by(|p, q| p.0.total_cmp(&q.0)).unwrap_or_else(|| panic!("no track of {net}")).1
}

/// Two boards, each with two tracks of two nets and a drag that puts one on what stretches with the other.
fn two_nets() -> [(Session, [u64; 2], (i64, i64)); 2] {
    let (h, f) = (hub(), four_square());
    let on_hub = [track(&h, "J2_CC1", pt(10_837_500, 47_912_500)), track(&h, "DN1_D-", pt(10_200_000, 46_716_402))];
    let on_four = [track(&f, "NetJ1_B5", pt(19_100_000, 11_825_000)), track(&f, "USB_D+", pt(18_496_500, 12_848_238))];
    [(h, on_hub, (350_000, 450_000)), (f, on_four, (-3_000_000, 1_100_000))]
}

/// Two tracks of two nets dragged so that one lands on what stretches with the other: what
/// stretched goes round. With pushing off they still short.
#[test]
fn tracks_dragged_onto_each_other_stay_apart() {
    for (mut s, ids, d) in two_nets() {
        assert!(faults(&s).is_empty());
        let start = s.project.clone();
        group(&mut s, &ids, d, "shove").unwrap();
        assert!(faults(&s).is_empty(), "{:?}", faults(&s));
        s.project = start;
        group(&mut s, &ids, d, "ignore").unwrap();
        assert!(!faults(&s).is_empty());
    }
}

/// A board of vias A and B, and a 0.2 mm track of A from its via to `end`; the ids of the vias.
fn two_vias(b: [&str; 2], end: [&str; 2]) -> (Session, Vec<u64>) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    for (at, net) in [(["10mm", "15mm"], "A"), (b, "B")] {
        s.run("pcb.place.via", json!({"board": 0, "at": at, "diameter": "0.6mm", "hole": "0.3mm", "net": net})).unwrap();
    }
    let ids = s.project.boards[0].items.iter().map(|i| i.id.0).collect();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "15mm"], end], "width": "0.2mm", "net": "A"})).unwrap();
    assert!(faults(&s).is_empty());
    (s, ids)
}

/// Via B comes down on the loose end of A's track, which stays: no way round, so it is refused, by
/// name, and nothing changes. With pushing off it is allowed.
#[test]
fn a_group_drag_with_no_way_round_is_refused() {
    let (mut s, ids) = two_vias(["15mm", "17mm"], ["15mm", "14mm"]);
    let start = s.project.clone();
    let why = group(&mut s, &ids, (0, -3_000_000), "shove").expect_err("via B is on A's track");
    assert!(why.contains("(A)") && why.contains("(B)") && why.contains("both move or stretch in this drag") && why.contains("drag less far"), "{why}");
    assert!(s.project == start, "a refused drag changed the board");
    group(&mut s, &ids, (0, -3_000_000), "ignore").unwrap();
    assert!(!faults(&s).is_empty());
}

/// The same tracks a little way still go, and a short made with pushing off does not hold them:
/// they move together as they are, and out of it.
#[test]
fn a_group_drag_with_room_goes_and_one_out_of_a_short_too() {
    for (mut s, ids, d) in two_nets() {
        let start = s.project.clone();
        group(&mut s, &ids, (d.0 / 20, d.1 / 20), "shove").unwrap();
        assert!(faults(&s).is_empty());
        s.project = start;
        group(&mut s, &ids, d, "ignore").unwrap();
        let bad = faults(&s);
        group(&mut s, &ids, (d.0 / 100, d.1 / 100), "shove").unwrap();
        assert!(!faults(&s).is_empty() && faults(&s).len() <= bad.len());
        group(&mut s, &ids, (-d.0 - d.0 / 100, -d.1 - d.1 / 100), "shove").unwrap();
        assert!(faults(&s).is_empty(), "back where they came from is clear");
    }
}

/// Two vias dragged together, the track of one stretching over the other: it goes round.
#[test]
fn a_track_that_stretches_over_a_dragged_via_goes_round_it() {
    for dy in [-1_000_000, -500_000] {
        let (mut s, ids) = two_vias(["15mm", "15.7mm"], ["20mm", "15mm"]);
        let start = s.project.clone();
        group(&mut s, &ids, (0, dy), "shove").unwrap();
        assert!(faults(&s).is_empty(), "{dy}: {:?}", faults(&s));
        let vias: Vec<Point> = s.project.boards[0].items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect();
        assert_eq!(vias, [pt(10_000_000, 15_000_000 + dy), pt(15_000_000, 15_700_000 + dy)], "the vias are where they were put");
        s.undo();
        assert!(s.project.boards == start.boards);
    }
}

/// Two tracks of the USB pair nudged: the pieces between them keep the clearance.
#[test]
fn a_nudged_pair_keeps_its_clearance() {
    let mut s = four();
    let b = &s.project.boards[0];
    let tracks = [13_750_000, 13_250_000].map(|x| b.items.iter().find(|i| matches!(i.kind, Kind::Track { a, .. } if a == pt(x, 7_707_000))).unwrap());
    assert_eq!(tracks.map(|i| b.net_name(i.net.unwrap()).unwrap()), ["USB_D+", "USB_D-"]);
    let ids = tracks.map(|i| i.id.0);
    group(&mut s, &ids, (-50_000, 0), "shove").unwrap();
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
}

/// A small non-USB board: net A joins two pads through three tracks; the ids of the path tracks.
fn connected_path_between_pads() -> (Session, [u64; 3]) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    for (at, name) in [(["10mm", "5mm"], "A1"), (["20mm", "15mm"], "A2")] {
        s.run("pcb.place.pad", json!({"board": 0, "at": at, "size": ["0.6mm", "0.6mm"], "shape": "round", "name": name, "net": "A"})).unwrap();
    }
    let line = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "5mm"], ["10mm", "10mm"], ["20mm", "10mm"], ["20mm", "15mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    let ids: Vec<u64> = line["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
    assert_eq!(ids.len(), 3, "{line}");
    (s, [ids[0], ids[1], ids[2]])
}

/// The connected path whose middle track is dragged onto another net's track in its way. The ids
/// of the path tracks, and the obstacle.
fn obstacle_between_connected_segments() -> (Session, [u64; 3], u64) {
    let (mut s, path) = connected_path_between_pads();
    let obstacle = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["8mm", "11mm"], ["18mm", "12mm"]], "width": "0.2mm", "net": "B"})).unwrap()["ids"][0].as_u64().unwrap();
    (s, path, obstacle)
}

/// The same connected path with an obstacle of two connected tracks in its way. The ids of the path
/// tracks, and of the two obstacle tracks.
fn connected_obstacles_between_connected_segments() -> (Session, [u64; 3], [u64; 2]) {
    let (mut s, path) = connected_path_between_pads();
    let ids = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["8mm", "11mm"], ["13mm", "11.5mm"], ["18mm", "12mm"]], "width": "0.2mm", "net": "B"})).unwrap()["ids"].clone();
    (s, path, [ids[0].as_u64().unwrap(), ids[1].as_u64().unwrap()])
}

/// A via on net B with a track on each copper layer ending on it, and a net A track to drag across
/// the via. The id of the dragged track.
fn via_between_connected_obstacles() -> (Session, u64) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.via", json!({"board": 0, "at": ["15mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "B"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["15mm", "10mm"], ["18mm", "11mm"]], "width": "0.2mm", "net": "B"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["15mm", "10mm"], ["18mm", "9mm"]], "width": "0.2mm", "net": "B"})).unwrap();
    let drag = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["9mm", "9mm"], ["9mm", "11mm"]], "width": "0.2mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap();
    (s, drag)
}

/// A Push Obstacles drag on a synthetic board with an obstacle and adjacent connected segments
/// shows the same geometry live and after the drop, leaves DRC clear and connected, replays the
/// same and undoes in one step (#1199).
#[test]
fn a_synthetic_push_obstacles_drag_replay_matches_its_preview_drc_and_undo() {
    let (mut s, path, obstacle) = obstacle_between_connected_segments();
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    assert!(coppercraft_drc::ratsnest(&s.project.boards[0]).is_empty(), "the fixture starts routed");
    let kind = |boards: &[Shared<Board>], id: u64| boards[0].items.iter().find(|i| i.id == Id(id)).map(|i| i.kind.clone());
    let before = s.project.boards.clone();
    let args = json!({"items": [{"in": "board", "board": 0, "id": path[1]}], "dx": 0, "dy": "1mm", "mode": "shove"});
    let shown = s.preview("pcb.drag", args.clone()).unwrap();
    let r = s.run("pcb.drag", args.clone()).unwrap();
    assert_eq!(r["moved"], json!(1), "{r}");
    assert!(shown.boards == s.project.boards, "the live drag and the committed drag are different boards: {r}");
    let after = &s.project.boards;
    let middle = kind(after, path[1]);
    assert!(matches!(&middle, Some(Kind::Track { a, b, .. }) if a.y == 11_000_000 && b.y == 11_000_000 && a.x.min(b.x) == 10_000_000 && a.x.max(b.x) == 20_000_000), "{middle:?}");
    assert_ne!(kind(after, path[0]), kind(&before, path[0]), "the adjacent connected segment did not stretch: {r}");
    assert_ne!(kind(after, path[2]), kind(&before, path[2]), "the adjacent connected segment did not shrink: {r}");
    assert_ne!(kind(after, obstacle), kind(&before, obstacle), "the obstacle in the way was not pushed: {r}");
    assert!(coppercraft_drc::ratsnest(&s.project.boards[0]).is_empty(), "the drag opened a connection: {r}");
    assert!(faults(&s).is_empty(), "the drag left DRC faults: {:?}: {r}", faults(&s));
    let done = s.project.boards.clone();
    let (mut again, same_path, same_obstacle) = obstacle_between_connected_segments();
    assert_eq!((same_path, same_obstacle), (path, obstacle));
    again.run("pcb.drag", args).unwrap();
    assert!(again.project.boards == done, "replaying the same drag from the fixture gave another board: {r}");
    s.undo();
    assert!(s.project.boards == before, "one undo step restores the board");
}

/// A Push Obstacles drag replayed from the same fixture shows the same board in the live drag and
/// after the drop, keeps every connection and leaves DRC clear (#1199).
#[test]
fn a_push_obstacles_drag_replay_matches_its_preview_and_stays_connected_and_clean() {
    let [(mut s, ids, d), _] = two_nets();
    assert!(faults(&s).is_empty());
    assert!(coppercraft_drc::ratsnest(&s.project.boards[0]).is_empty(), "the fixture starts routed");
    let items: Vec<Value> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    let args = json!({"items": items, "dx": d.0, "dy": d.1, "mode": "shove"});
    let before = s.project.boards.clone();
    let shown = s.preview("pcb.drag", args.clone()).unwrap();
    let r = s.run("pcb.drag", args.clone()).unwrap();
    assert_eq!(r["moved"], json!(ids.len()), "{r}");
    assert!(shown.boards == s.project.boards, "the live drag and the committed drag are different boards: {r}");
    assert!(coppercraft_drc::ratsnest(&s.project.boards[0]).is_empty(), "the drag opened a connection: {r}");
    assert!(faults(&s).is_empty(), "the drag left DRC faults: {:?}: {r}", faults(&s));
    let done = s.project.boards.clone();
    let mut again = hub();
    again.run("pcb.drag", args).unwrap();
    assert!(again.project.boards == done, "replaying the same drag from the fixture gave another board: {r}");
    s.undo();
    assert!(s.project.boards == before, "one undo step restores the board");
}

/// Canonical saved bytes of the board, as a save writes its `.ccpcb`.
fn saved_board(s: &Session) -> Vec<u8> {
    coppercraft_model::file::write_board(&s.project.boards[0]).unwrap().into_bytes()
}

/// Run one shove drag from `base` on a fresh identical board; return its report and saved bytes.
fn replay_drag(base: &Project, ids: &[u64], d: (i64, i64)) -> (Value, Vec<u8>) {
    let mut s = session(base);
    let r = group(&mut s, ids, d, "shove").unwrap_or_else(|why| panic!("a shove drag by {d:?} was refused: {why}"));
    (r, saved_board(&s))
}

/// Check one drag moves something, changes the board, and two fresh replays save identical bytes.
fn same_saved_board(base: &Project, ids: &[u64], d: (i64, i64), what: &str) -> Value {
    let before = coppercraft_model::file::write_board(&base.boards[0]).unwrap().into_bytes();
    let (r, a) = replay_drag(base, ids, d);
    assert!(r["moved"].as_u64().is_some_and(|n| n > 0), "{what}: a drag by {d:?} moved nothing: {r}");
    assert_ne!(a, before, "{what}: a drag by {d:?} left the saved board unchanged: {r}");
    let (again, b) = replay_drag(base, ids, d);
    assert_eq!(r["moved"], again["moved"], "{what}: two replays of a drag by {d:?} moved differently: {r} / {again}");
    assert_eq!(a, b, "{what}: two replays of a drag by {d:?} saved different boards");
    r
}

/// A deterministic set of diverse shove drags, each on a fresh identical board: connected obstacles
/// of one or two tracks, a via with connected tracks on two layers, and the example fixtures. Each
/// drag succeeds, moves something, and two replays save the same canonical bytes (#1199).
#[test]
fn synthetic_shove_drags_replay_to_the_same_saved_board() {
    let (obstacle, path, _) = obstacle_between_connected_segments();
    let obstacle_base = obstacle.project;
    let (connected, connected_path, _) = connected_obstacles_between_connected_segments();
    let connected_base = connected.project;
    let (via, drag) = via_between_connected_obstacles();
    let via_base = via.project;

    for k in 0..=25 {
        let dy = 900_000 + k * 10_000;
        let r = same_saved_board(&obstacle_base, &path, (0, dy), "connected path and one obstacle");
        assert!(r["pushed"].as_u64().is_some_and(|n| n > 0), "connected path drag by 0,{dy} pushed nothing: {r}");
        let r = same_saved_board(&connected_base, &connected_path, (0, dy), "connected path and connected obstacles");
        assert!(r["pushed"].as_u64().is_some_and(|n| n > 0), "connected obstacles drag by 0,{dy} pushed nothing: {r}");
    }
    for k in 0..=14 {
        let dx = 5_480_000 + k * 10_000;
        let r = same_saved_board(&via_base, &[drag], (dx, 0), "via with connected tracks on two layers");
        assert!(r["pushed"].as_u64().is_some_and(|n| n > 0), "via drag by {dx},0 pushed nothing: {r}");
    }
    for (s, ids, d) in two_nets() {
        let base = s.project;
        same_saved_board(&base, &ids, d, "two nets");
        same_saved_board(&base, &ids, (d.0 / 20, d.1 / 20), "two nets a little");
    }
    let (vias, ids) = two_vias(["15mm", "15.7mm"], ["20mm", "15mm"]);
    let vias_base = vias.project;
    for dy in [-500_000, -1_000_000] {
        same_saved_board(&vias_base, &ids, (0, dy), "dragged vias");
    }
}

const SHOVE_STRESS_SEED: u64 = 0x1199_2026_0003_0000;

struct StressFixture {
    name: &'static str,
    base: Project,
    saved: Vec<u8>,
    items: Vec<u64>,
    groups: Vec<Vec<u64>>,
    reach: i64,
}

fn stress_fixture(name: &'static str, base: Project, groups: Vec<Vec<u64>>, reach: i64) -> StressFixture {
    let saved = coppercraft_model::file::write_board(&base.boards[0]).unwrap().into_bytes();
    let items: Vec<u64> = base.boards[0].items.iter().filter(|i| i.net.is_some() && matches!(i.kind, Kind::Track { .. } | Kind::Via(_))).map(|i| i.id.0).collect();
    StressFixture { name, base, saved, items, groups, reach }
}

enum StressReplay {
    Accepted(Value, Vec<u8>),
    Refused(String, Vec<u8>),
}

fn stress_replay(base: &Project, ids: &[u64], d: (i64, i64)) -> StressReplay {
    let mut s = session(base);
    match group(&mut s, ids, d, "shove") {
        Ok(r) => StressReplay::Accepted(r, saved_board(&s)),
        Err(why) => StressReplay::Refused(why, saved_board(&s)),
    }
}

/// Replay 3000 deterministic seeded Push Obstacles drags from fresh identical boards twice each;
/// both runs must accept or refuse alike, save the same canonical bytes when accepted, and leave
/// the base board unchanged when refused (#1199). Run with --ignored.
#[test]
#[ignore = "3000 seeded Push Obstacles replays; run with --ignored"]
fn seeded_shove_replays_3000() {
    let (obstacle, path, _) = obstacle_between_connected_segments();
    let obstacle_base = obstacle.project;
    let (connected, connected_path, _) = connected_obstacles_between_connected_segments();
    let connected_base = connected.project;
    let (via, drag) = via_between_connected_obstacles();
    let via_base = via.project;
    let (vias, via_ids) = two_vias(["15mm", "15.7mm"], ["20mm", "15mm"]);
    let vias_base = vias.project;
    let fixtures = vec![
        stress_fixture("connected path and one obstacle", obstacle_base, vec![path.to_vec()], 1_500_000),
        stress_fixture("connected path and connected obstacles", connected_base, vec![connected_path.to_vec()], 1_500_000),
        stress_fixture("via with connected tracks on two layers", via_base, vec![vec![drag]], 6_000_000),
        stress_fixture("dragged vias", vias_base, vec![via_ids], 1_500_000),
        stress_fixture("usb-hub", hub().project, vec![], 1_500_000),
        stress_fixture("usb-4layer", four().project, vec![], 1_500_000),
        stress_fixture("usb-4layer square", four_square().project, vec![], 1_500_000),
    ];
    assert!(fixtures.iter().all(|f| !f.items.is_empty()), "a stress fixture has no tracks or vias");
    let mut seed = SHOVE_STRESS_SEED;
    let mut random = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let (mut accepted, mut refused, mut pushed) = (0usize, 0usize, 0usize);
    for case in 0..3000 {
        let f = &fixtures[random(fixtures.len() as u64) as usize];
        let ids: Vec<u64> = if !f.groups.is_empty() && random(2) == 0 {
            f.groups[random(f.groups.len() as u64) as usize].clone()
        } else {
            let n = if random(6) == 0 { 2 + random(2) as usize } else { 1 };
            let mut picked = Vec::new();
            while picked.len() < n.min(f.items.len()) {
                let id = f.items[random(f.items.len() as u64) as usize];
                if !picked.contains(&id) {
                    picked.push(id);
                }
            }
            picked
        };
        let steps = (2 * (f.reach / 25_000) + 1) as u64;
        let dx = random(steps) as i64 * 25_000 - f.reach;
        let dy = random(steps) as i64 * 25_000 - f.reach;
        let d = if dx == 0 && dy == 0 { (25_000, 0) } else { (dx, dy) };
        let first = stress_replay(&f.base, &ids, d);
        let second = stress_replay(&f.base, &ids, d);
        let detail = || format!("seed {SHOVE_STRESS_SEED:#x} case {case} {} items {ids:?} d {d:?}", f.name);
        match (first, second) {
            (StressReplay::Accepted(r, a), StressReplay::Accepted(_, b)) => {
                accepted += 1;
                pushed += usize::from(r["pushed"].as_u64().is_some_and(|n| n > 0));
                assert_eq!(a, b, "{}: two replays saved different boards", detail());
            }
            (StressReplay::Refused(_, a), StressReplay::Refused(_, b)) => {
                refused += 1;
                assert!(a == f.saved && b == f.saved, "{}: a refused drag changed the saved board", detail());
            }
            (a, b) => {
                let what = |o: &StressReplay| match o {
                    StressReplay::Accepted(..) => "accepted".to_string(),
                    StressReplay::Refused(why, ..) => format!("refused: {why}"),
                };
                panic!("{}: replays disagreed ({}, {})", detail(), what(&a), what(&b));
            }
        }
    }
    eprintln!("3000 seeded shove replays: {accepted} accepted, {refused} refused, {pushed} pushed something");
    assert!(accepted > 500, "only {accepted} of 3000 seeded shove replays were accepted");
    assert!(pushed > 100, "only {pushed} accepted seeded shove replays pushed something");
}
