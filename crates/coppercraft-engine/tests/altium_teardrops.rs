//! Teardrops of a board from Altium. Before an import read which copper is a teardrop they came in as
//! plain copper, so those are known by their shape: they go with their track, pad or via, and copper
//! that a person drew stays.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, Polygon, mm, pt};
use coppercraft_model::pcb::{Item, Kind, Layer, NetId, RegionKind};
use coppercraft_model::Id;
use serde_json::{Value, json};

const TOP: Layer = Layer::Copper(0);

/// Run a command, on the only board if it wants one.
fn run(s: &mut Session, id: &str, mut p: Value) -> Value {
    if id.starts_with("pcb.") && id != "pcb.board.add" {
        p["board"] = json!(0);
    }
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A board with the net A.
fn bench() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]}));
    run(&mut s, "pcb.place.pad", json!({"at": ["2mm", "2mm"], "size": ["1mm", "1mm"], "name": "1", "net": "A"}));
    s
}

fn newest(s: &Session) -> Id {
    s.project.boards[0].items.last().unwrap().id
}

fn track(s: &mut Session, points: &[[f64; 2]]) -> Id {
    let points: Vec<_> = points.iter().map(|p| p.map(|v| format!("{v}mm"))).collect();
    run(s, "pcb.place.line", json!({"layer": 0, "points": points, "width": "0.2mm", "net": "A"}));
    newest(s)
}

fn via(s: &mut Session, x: f64, y: f64) -> Id {
    run(s, "pcb.place.via", json!({"at": [format!("{x}mm"), format!("{y}mm")], "diameter": "0.8mm", "hole": "0.4mm", "net": "A"}));
    newest(s)
}

fn region(s: &mut Session, layer: Layer, kind: RegionKind, outline: Vec<Point>) -> Id {
    let (id, net) = (s.project.new_id(), s.project.boards[0].net("A"));
    s.project.boards[0].items.push(Item { id, origin: None, net, kind: Kind::Region { layer, polygon: Polygon::new(outline), kind } }.into());
    id
}

/// The outline Altium gives a teardrop of a 0.2 mm track: its tail at `tail`, from there `long` mm
/// towards `deg`, where it is twice `wide` across, with sides that curve inwards.
fn tear(tail: [f64; 2], deg: f64, long: f64, wide: f64) -> Vec<Point> {
    let (sin, cos) = deg.to_radians().sin_cos();
    let side = |sign: f64| (0..=8).map(move |k| {
        let t = f64::from(k) / 8.0;
        let (x, y) = (long * t, sign * (0.1 + (wide - 0.1) * t * t));
        pt(mm(tail[0] + x * cos - y * sin), mm(tail[1] + x * sin + y * cos))
    });
    side(-1.0).chain(side(1.0).rev()).collect()
}

/// A teardrop as an import before the mark was read has it.
fn imported(s: &mut Session, tail: [f64; 2], deg: f64, long: f64, wide: f64) -> Id {
    region(s, TOP, RegionKind::Copper, tear(tail, deg, long, wide))
}

fn has(s: &Session, id: Id) -> bool {
    s.project.boards[0].items.iter().any(|i| i.id == id)
}

fn delete(s: &mut Session, id: Id) {
    run(s, "edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]}));
}

/// A board with two resistors, 10 mm apart, and where their pad 1 is, which is on A.
fn parts() -> (Session, [(Id, [f64; 2]); 2]) {
    let mut s = bench();
    run(&mut s, "sch.sheet.add", json!({"name": "M"}));
    for (name, x) in [("R1", "1000mil"), ("R2", "3000mil")] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": name}));
    }
    run(&mut s, "pcb.update_from_schematic", json!({}));
    let net = s.project.boards[0].net("A");
    let both = [0, 1].map(|k| {
        let c = &mut s.project.boards[0].components[k];
        c.placement.at = pt(mm(20.0 + 10.0 * k as f64), mm(20.0));
        let pad = c.footprint.items.iter_mut().find(|i| matches!(&i.kind, Kind::Pad(p) if p.name == "1")).unwrap();
        pad.net = net;
        let Kind::Pad(p) = &mut pad.kind else { unreachable!() };
        p.net = net;
        let at = p.at;
        let at = c.placement.apply(at);
        (c.id, [at.x, at.y].map(|v| v as f64 / 1e6))
    });
    (s, both)
}

/// A via at 10, 10 with a track to 15, 10 and a teardrop between them.
fn at_via(s: &mut Session) -> [Id; 3] {
    let v = via(s, 10.0, 10.0);
    let t = track(s, &[[10.0, 10.0], [15.0, 10.0]]);
    [v, t, imported(s, [10.8, 10.0], 180.0, 0.6, 0.25)]
}

#[test]
fn it_goes_with_its_track_or_its_via_and_undo_brings_it_back() {
    for what in [1, 0] {
        let mut s = bench();
        let ids = at_via(&mut s);
        delete(&mut s, ids[what]);
        assert!(!has(&s, ids[2]), "left behind, deleted {what}");
        assert!(has(&s, ids[1 - what]));
        run(&mut s, "edit.undo", json!({}));
        assert!(ids.iter().all(|&id| has(&s, id)));
    }
}

#[test]
fn it_goes_with_a_pad_and_with_a_part() {
    let mut s = bench();
    run(&mut s, "pcb.place.pad", json!({"at": ["10mm", "10mm"], "size": ["0.6mm", "0.6mm"], "shape": "rect", "name": "2", "net": "A"}));
    let pad = newest(&s);
    track(&mut s, &[[10.0, 10.0], [15.0, 10.0]]);
    let drop = imported(&mut s, [10.8, 10.0], 180.0, 0.6, 0.25);
    delete(&mut s, pad);
    assert!(!has(&s, drop));

    let (mut s, [(part, [x, y]), _]) = parts();
    let t = track(&mut s, &[[x, y], [x, y + 5.0]]);
    let drop = imported(&mut s, [x, y + 1.0], 270.0, 0.8, 0.3);
    delete(&mut s, part);
    assert!(!has(&s, drop) && has(&s, t));
}

#[test]
fn it_goes_from_a_t_junction_and_from_between_two_tracks() {
    // The trunk is two tracks that meet at the junction.
    for (gone, goes) in [(vec![2], true), (vec![0, 1], true), (vec![0], false)] {
        let mut s = bench();
        let ids = [track(&mut s, &[[5.0, 10.0], [10.0, 10.0]]), track(&mut s, &[[10.0, 10.0], [15.0, 10.0]]), track(&mut s, &[[10.0, 10.0], [10.0, 15.0]])];
        let drop = imported(&mut s, [10.0, 10.7], 270.0, 0.65, 0.4);
        let items: Vec<_> = gone.iter().map(|&k| json!({"in": "board", "board": 0, "id": ids[k]})).collect();
        run(&mut s, "edit.delete", json!({"items": items}));
        assert_eq!(!has(&s, drop), goes, "{gone:?}");
    }
    // From a narrow track on to a wide one in line with it.
    for wide in [true, false] {
        let mut s = bench();
        let narrow = track(&mut s, &[[10.0, 10.0], [15.0, 10.0]]);
        run(&mut s, "pcb.place.line", json!({"layer": 0, "points": [["5mm", "10mm"], ["10mm", "10mm"]], "width": "0.8mm", "net": "A"}));
        let thick = newest(&s);
        let drop = imported(&mut s, [11.0, 10.0], 180.0, 1.0, 0.38);
        delete(&mut s, if wide { thick } else { narrow });
        assert!(!has(&s, drop), "wide {wide}");
    }
}

#[test]
fn it_goes_with_an_arc() {
    let mut s = bench();
    let v = via(&mut s, 10.0, 10.0);
    // A quarter turn of 3 mm radius about 10, 13, which leaves the via along +x.
    let (id, net) = (s.project.new_id(), s.project.boards[0].net("A"));
    let arc = coppercraft_model::geom::Arc { centre: pt(mm(10.0), mm(13.0)), radius: mm(3.0), start: 270.0, sweep: 90.0 };
    s.project.boards[0].items.push(Item { id, origin: None, net, kind: Kind::Arc { layer: TOP, arc, width: mm(0.2) } }.into());
    // The tail 15 degrees along it, square to the arc there.
    let (sin, cos) = 15f64.to_radians().sin_cos();
    let drop = imported(&mut s, [10.0 + 3.0 * sin, 13.0 - 3.0 * cos], 195.0, 0.6, 0.25);
    delete(&mut s, id);
    assert!(!has(&s, drop) && has(&s, v));
}

#[test]
fn one_that_another_track_still_uses_stays() {
    let mut s = bench();
    let [_, t, drop] = at_via(&mut s);
    let other = track(&mut s, &[[10.0, 10.0], [10.0, 15.0]]);
    let twin = track(&mut s, &[[10.0, 10.0], [14.0, 10.0]]);
    delete(&mut s, other);
    delete(&mut s, t);
    assert!(has(&s, drop), "the other track on the same line still has it");
    delete(&mut s, twin);
    assert!(!has(&s, drop));
}

#[test]
fn copper_that_a_person_drew_stays() {
    let at = |x: f64, y: f64| pt(mm(x), mm(y));
    let same = tear([10.8, 10.0], 180.0, 0.6, 0.25);
    let scaled = |k: f64| same.iter().map(|p| pt(p.x, mm(10.0) + ((p.y - mm(10.0)) as f64 * k) as i64)).collect::<Vec<_>>();
    let shapes = [
        ("a box", vec![at(10.2, 9.9), at(10.8, 9.9), at(10.8, 10.1), at(10.2, 10.1)]),
        ("straight sides", vec![at(10.8, 9.9), at(10.8, 10.1), at(10.2, 10.25), at(10.2, 9.75)]),
        ("rounded outwards", (0..24).map(|k| (f64::from(k) * 15.0).to_radians()).map(|a| at(10.4 + 0.4 * a.cos(), 10.0 + 0.3 * a.sin())).collect()),
        ("wider than the track", scaled(1.1)),
        ("narrower than the track", scaled(0.9)),
        ("a tail past the end of the track", same.iter().map(|p| pt(p.x + mm(4.5), p.y)).collect()),
    ];
    for (name, shape) in shapes {
        for deletes in [0, 1] {
            let mut s = bench();
            let ids = at_via(&mut s);
            let drawn = region(&mut s, TOP, RegionKind::Copper, shape.clone());
            delete(&mut s, ids[deletes]);
            assert!(has(&s, drawn) && !has(&s, ids[2]), "{name}");
        }
    }
    // The right shape on another layer or net.
    let mut s = bench();
    let [v, t, drop] = at_via(&mut s);
    let below = region(&mut s, Layer::Copper(1), RegionKind::Copper, same.clone());
    let foreign = region(&mut s, TOP, RegionKind::Copper, same);
    s.project.boards[0].items.last_mut().unwrap().net = Some(NetId(99));
    let items: Vec<_> = [v, t].map(|id| json!({"in": "board", "board": 0, "id": id})).to_vec();
    run(&mut s, "edit.delete", json!({"items": items}));
    assert!(has(&s, below) && has(&s, foreign) && !has(&s, drop));
}

#[test]
fn unroute_and_remove_loops_take_it() {
    let mut s = bench();
    let ids = at_via(&mut s);
    let r = run(&mut s, "pcb.route.unroute", json!({"net": "A"}));
    assert!(!has(&s, ids[2]), "{r}");
    assert_eq!(r["removed"], 3);

    // Two ways from one pad to another: the older, by way of 10, 15, goes.
    let mut s = bench();
    for x in [5, 15] {
        run(&mut s, "pcb.place.pad", json!({"at": [format!("{x}mm"), "10mm"], "size": ["0.6mm", "0.6mm"], "shape": "rect", "name": format!("{x}"), "net": "A"}));
    }
    let old = [track(&mut s, &[[5.0, 10.0], [5.0, 15.0]]), track(&mut s, &[[5.0, 15.0], [15.0, 15.0]]), track(&mut s, &[[15.0, 15.0], [15.0, 10.0]])];
    let drop = imported(&mut s, [5.0, 10.8], 270.0, 0.6, 0.25);
    let new = track(&mut s, &[[5.0, 10.0], [15.0, 10.0]]);
    let kept = imported(&mut s, [5.8, 10.0], 180.0, 0.6, 0.25);
    let r = run(&mut s, "pcb.route.remove_loops", json!({"net": "A"}));
    assert!(old.iter().all(|&id| !has(&s, id)) && has(&s, new), "{r}");
    assert!(!has(&s, drop) && has(&s, kept), "{r}");
    assert_eq!(r["removed"].as_array().map(Vec::len), Some(3), "only tracks are counted: {r}");
}

#[test]
fn routing_a_connection_again_takes_it() {
    for id in ["pcb.route", "pcb.route.re_route"] {
        let (mut s, [(_, [x, y]), (_, [to, _])]) = parts();
        let old = track(&mut s, &[[x, y], [x, y + 5.0]]);
        track(&mut s, &[[x, y + 5.0], [to, y + 5.0]]);
        track(&mut s, &[[to, y + 5.0], [to, y]]);
        let drop = imported(&mut s, [x, y + 1.0], 270.0, 0.8, 0.3);
        run(&mut s, id, if id == "pcb.route" { json!({"from": "R1.1", "to": "R2.1"}) } else { json!({"item": old}) });
        assert!(!has(&s, old) && !has(&s, drop), "{id}");
    }
}

#[test]
fn the_teardrops_command_replaces_and_removes_it() {
    for action in ["add", "remove"] {
        let mut s = bench();
        let ids = at_via(&mut s);
        let mine = region(&mut s, TOP, RegionKind::Copper, vec![pt(mm(20.0), mm(20.0)), pt(mm(21.0), mm(20.0)), pt(mm(21.0), mm(21.0))]);
        track(&mut s, &[[20.0, 5.0], [30.0, 5.0]]);
        track(&mut s, &[[25.0, 5.0], [25.0, 10.0]]);
        let joint = imported(&mut s, [25.0, 5.7], 270.0, 0.65, 0.4);
        run(&mut s, "pcb.teardrops", json!({"action": action}));
        assert!(!has(&s, ids[2]) && has(&s, mine), "{action}");
        // Adding makes none where tracks meet, so it leaves the one there.
        assert_eq!(has(&s, joint), action == "add", "{action}");
        let made = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Region { kind: RegionKind::Teardrop, .. })).count();
        assert_eq!(made, usize::from(action == "add"), "{action}");
    }
}

/// The region records of the board file in `dir`: how many, and how many of them are marked.
fn records(dir: &std::path::Path) -> [usize; 3] {
    use coppercraft_altium::pcb::{PcbDoc, Primitive};
    let d = PcbDoc::read(&dir.join("B.PcbDoc")).unwrap();
    [d.regions().len(), d.shape_regions().len(), d.regions().iter().filter(|r| r.is_teardrop()).count()]
}

#[test]
fn deleting_one_takes_its_records_out_of_the_altium_file() {
    let dir = tempfile::tempdir().unwrap();
    let altium = dir.path().join("altium");
    let mut s = bench();
    at_via(&mut s);
    // One that says it is a teardrop, and plain copper a person drew.
    via(&mut s, 20.0, 10.0);
    track(&mut s, &[[20.0, 10.0], [25.0, 10.0]]);
    region(&mut s, TOP, RegionKind::Teardrop, tear([20.8, 10.0], 180.0, 0.6, 0.25));
    region(&mut s, TOP, RegionKind::Copper, vec![pt(mm(30.0), mm(20.0)), pt(mm(31.0), mm(20.0)), pt(mm(31.0), mm(21.0))]);
    run(&mut s, "export.altium", json!({"dir": altium, "new_files": true}));
    assert_eq!(records(&altium), [3, 3, 1]);

    let mut back = coppercraft_engine::session();
    run(&mut back, "project.import_altium", json!({"path": altium.join("B.PcbDoc")}));
    let kinds = |s: &Session, is: RegionKind| s.project.boards[0].items.iter().filter(|i| matches!(&i.kind, Kind::Region { kind, .. } if *kind == is)).count();
    assert_eq!([RegionKind::Teardrop, RegionKind::Copper].map(|k| kinds(&back, k)), [1, 2]);
    let tracks: Vec<Id> = back.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Track { .. })).map(|i| i.id).collect();
    assert_eq!(tracks.len(), 2);
    let out = dir.path().join("out");
    for (k, left) in [(0, [2, 2, 1]), (1, [1, 1, 0])] {
        delete(&mut back, tracks[k]);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::copy(altium.join("B.PcbDoc"), out.join("B.PcbDoc")).unwrap();
        run(&mut back, "export.altium", json!({"dir": out}));
        assert_eq!(records(&out), left);
    }
}

/// A teardrop never stays behind on the old net: it goes along with all that it joins, and is
/// removed when only its track, or only its via, goes on another net. One chosen itself is kept.
#[test]
fn it_follows_to_another_net_or_goes() {
    for (command, to) in [("pcb.set_net", json!("VCC")), ("pcb.items.set", json!("VCC")), ("pcb.set_net", Value::Null)] {
        for (moved, stays) in [(vec![0], false), (vec![1], false), (vec![0, 1], true), (vec![0, 2], true)] {
            let mut s = bench();
            let [via, track, drop] = at_via(&mut s);
            let ids: Vec<_> = moved.iter().map(|k| [track, via, drop][*k]).collect();
            let items: Vec<_> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
            // On the net it is on already, nothing changes.
            s.run(command, json!({"items": items, "net": "A"})).unwrap();
            assert!(has(&s, drop), "{command} {moved:?}: the same net");
            let was = s.project.clone();
            s.run(command, json!({"items": items, "net": to})).unwrap();
            let b = &s.project.boards[0];
            assert_eq!(has(&s, drop), stays, "{command} {moved:?}");
            if stays {
                assert_eq!(b.items.iter().find(|i| i.id == drop).unwrap().net, to.as_str().and_then(|n| b.net(n)), "{command} {moved:?}");
            }
            assert!(has(&s, via) && has(&s, track));
            s.undo();
            assert_eq!(s.project.boards, was.boards, "{command} {moved:?}");
        }
    }
}
