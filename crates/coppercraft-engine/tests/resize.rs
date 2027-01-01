//! `sch.resize`: boxes on a sheet change size by an edge or corner, their entries and wires intact.

use super::turn_symbols::{area, four_sides, kind, mil, MIL, nets, place, sel, session, sides, symbol, the_symbol, wired};
use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, Rect, pt};
use coppercraft_model::sch::{Image, Kind, Port, Shape, Side};
use serde_json::{Value, json};

fn resize(s: &mut Session, id: u64, handle: &str, by: Point) -> Result<Value, String> {
    s.run("sch.resize", json!({"sheet": 0, "id": id, "handle": handle, "by": [by.x, by.y]})).map_err(|e| e.to_string())
}

fn points(s: &Session, id: u64) -> Vec<(Point, String)> {
    coppercraft_engine::commands::edge_points(&kind(s, id)).into_iter().map(|(p, _, n)| (p, n.to_string())).collect()
}

fn the_port(s: &Session, id: u64) -> Port {
    let Kind::Port(p) = kind(s, id) else { panic!("not a port") };
    p
}

#[test]
fn entries_stay_put_on_edges_that_hold_still() {
    for handle in ["left", "right", "top", "bottom", "top_left", "top_right", "bottom_left", "bottom_right"] {
        let mut s = session();
        let id = symbol(&mut s, mil(2000, 5000), mil(2000, 1000), four_sides());
        let (before, was, at) = (the_symbol(&s, id), area(&kind(&s, id)), points(&s, id));
        let grow = pt(if handle.contains("left") { -1 } else { 1 }, if handle.contains("top") { 1 } else { -1 });
        resize(&mut s, id, handle, mil(grow.x * 500, grow.y * 300)).unwrap();
        let (now, names) = (area(&kind(&s, id)), sides(&s, id));
        let moved = |side: &str| handle.split('_').any(|h| h == side);
        assert_eq!([now.min.x != was.min.x, now.max.x != was.max.x, now.min.y != was.min.y, now.max.y != was.max.y], ["left", "right", "bottom", "top"].map(moved), "{handle}");
        for ((p, n), (q, _)) in points(&s, id).into_iter().zip(at) {
            let side = names.iter().find(|x| x.0 == n).unwrap().1;
            let on = match side { Side::Left => p.x == now.min.x, Side::Right => p.x == now.max.x, Side::Top => p.y == now.max.y, Side::Bottom => p.y == now.min.y };
            let along = if matches!(side, Side::Left | Side::Right) { p.y == q.y } else { p.x == q.x };
            assert!(on && along, "{handle}: {n} went from {q:?} to {p:?}");
        }
        s.undo();
        assert_eq!(the_symbol(&s, id), before, "{handle}: one undo puts it back");
    }
}

#[test]
fn a_symbol_stops_shrinking_at_its_outermost_entry() {
    let mut s = session();
    // L 200 and R 300 mil down, T 500 and B 1600 mil across.
    let id = symbol(&mut s, mil(2000, 5000), mil(2000, 1000), four_sides());
    for (handle, by, stop, size) in [("bottom_right", mil(-1900, 900), "R", mil(1700, 400)), ("top_left", mil(1900, -900), "L", mil(1300, 300))] {
        let r = resize(&mut s, id, handle, by).unwrap();
        assert_eq!((r["stopped_at"].as_str(), the_symbol(&s, id).size), (Some(stop), size), "{handle}");
        let r = area(&kind(&s, id));
        let clear = r.inflate(-100 * MIL);
        assert!(points(&s, id).iter().all(|(p, _)| r.contains(*p) && ((clear.min.x..=clear.max.x).contains(&p.x) || (clear.min.y..=clear.max.y).contains(&p.y))), "{handle}: nothing outside, or at a corner");
    }
    let e = s.run("sch.resize", json!({"sheet": 0, "id": id, "size": ["500mil", "500mil"]})).unwrap_err().to_string();
    assert!(e.contains("B stops that edge") && e.contains("1300 x"), "{e}");
    let e = s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "width", "value": "500mil"})).unwrap_err().to_string();
    assert!(e.contains("B stops that edge"), "Properties too: {e}");
    s.run("sch.set_property", json!({"sheet": 0, "id": id, "props": {"width": "2500mil", "height": "900mil"}})).unwrap();
    assert_eq!(the_symbol(&s, id).size, mil(2500, 900));
}

#[test]
fn wires_and_harnesses_follow_a_dragged_edge() {
    let (s, ids) = wired();
    let before = nets(&s);
    let boxes: Vec<u64> = ids.into_iter().filter(|id| matches!(kind(&s, *id), Kind::SheetSymbol(_) | Kind::HarnessConnector(_))).collect();
    assert_eq!(boxes.len(), 3);
    let (mut done, mut refused) = (0, vec![]);
    for id in boxes {
        let what = kind(&s, id).title();
        for (_, handle) in coppercraft_engine::commands::Handle::ALL {
            for by in [mil(200, 200), mil(-200, -200), mil(200, -100), mil(-700, 600), mil(700, -600)] {
                let mut t = wired().0;
                let at = points(&t, id);
                let was = t.project.sheets[0].items.len();
                match resize(&mut t, id, handle, by) {
                    Ok(_) => {
                        assert_eq!(nets(&t), before, "{handle} {by:?}");
                        // The lines that ended on an entry still do.
                        for (p, _) in points(&t, id) {
                            assert!(at.iter().any(|q| q.0 == p) || line_ends(&t).contains(&p), "{handle} {by:?}: nothing on {p:?}");
                        }
                        t.undo();
                        done += 1;
                    }
                    Err(e) => refused.push(format!("{what} {handle} {by:?}: {e}")),
                }
                assert_eq!((points(&t, id), t.project.sheets[0].items.len()), (at, was), "back as it was");
            }
        }
    }
    assert_eq!(done, 117, "{done} of 120 worked:\n{}", refused.join("\n"));
    let lost = "at that size net L (R1.1) would lose or gain connections: a wire on the dragged edge would come off or meet another one. Stop at another size, or move that wire first";
    let mut want: Vec<String> = ["top_left", "bottom_left", "left"].map(|handle| format!("Sheet Symbol {handle} {:?}: {lost}", mil(-700, 600))).into_iter().collect();
    want.sort();
    let mut got = refused;
    got.sort();
    assert_eq!(got, want, "{got:#?}");
}

fn line_ends(s: &Session) -> Vec<Point> {
    s.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
        Kind::Wire { points, .. } | Kind::Bus { points, .. } | Kind::SignalHarness { points, .. } => Some([points[0], points[points.len() - 1]]),
        _ => None,
    }).flatten().collect()
}

#[test]
fn what_sat_straight_on_an_entry_stays_joined() {
    let mut s = session();
    let id = symbol(&mut s, mil(2000, 5000), mil(2000, 1000), json!([{"name": "L", "side": "left", "offset": "200mil"}, {"name": "D[0..3]", "side": "right", "offset": "200mil"}]));
    place(&mut s, "sch.place.power_port", json!({"at": mil(2000, 4800), "net": "VCC"}));
    let bus = place(&mut s, "sch.place.bus", json!({"points": [mil(4000, 4800), mil(5000, 4800)]}));
    place(&mut s, "sch.place.bus_entry", json!({"at": mil(4500, 4800)}));
    assert_eq!(resize(&mut s, id, "left", mil(-300, 0)).unwrap()["wires_added"], 1);
    assert!(s.project.sheets[0].items.iter().any(|i| matches!(&i.kind, Kind::Wire { points, .. } if points.len() == 2 && points.contains(&mil(2000, 4800)) && points.contains(&mil(1700, 4800)))));
    resize(&mut s, id, "right", mil(-500, 0)).unwrap();
    let Kind::Bus { points, .. } = kind(&s, bus) else { panic!() };
    assert_eq!(points, [mil(3500, 4800), mil(5000, 4800)]);
}

#[test]
fn a_wire_that_runs_past_an_entry_refuses_the_change() {
    let mut s = session();
    let id = symbol(&mut s, mil(2000, 5000), mil(2000, 1000), json!([{"name": "L", "side": "left", "offset": "200mil"}]));
    place(&mut s, "sch.place.wire", json!({"points": [mil(2000, 5500), mil(2000, 3500)]}));
    let before = the_symbol(&s, id);
    let e = resize(&mut s, id, "left", mil(-300, 0)).unwrap_err();
    assert!(e.contains("L would come off the wire"), "{e}");
    assert_eq!(the_symbol(&s, id), before);
    resize(&mut s, id, "right", mil(300, 0)).unwrap();
}

#[test]
fn every_other_box_resizes_by_the_same_handles() {
    let mut s = session();
    let ab = |s: &mut Session, id: &str, more: Value| {
        let mut p = json!({"a": mil(1000, 1000), "b": mil(2000, 1600)});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        place(s, id, p)
    };
    let mut all = vec![
        ab(&mut s, "sch.place.drawing_tools.rectangle", json!({})),
        ab(&mut s, "sch.place.drawing_tools.rounded_rectangle", json!({})),
        ab(&mut s, "sch.place.drawing_tools.text_frame", json!({"text": "Hello"})),
        ab(&mut s, "sch.place.drawing_tools.note", json!({"text": "Hello"})),
        ab(&mut s, "sch.place.directives.compile_mask", json!({})),
        ab(&mut s, "sch.place.directives.blanket", json!({"name": "Fast", "class": "Fast"})),
        place(&mut s, "sch.place.drawing_tools.ellipse", json!({"centre": mil(1500, 1300), "radius": mil(500, 300)})),
    ];
    let hash = s.project.add_image(vec![0]);
    for keep_aspect in [false, true] {
        let id = place(&mut s, "sch.place.drawing_tools.rectangle", json!({"a": mil(1000, 1000), "b": mil(2000, 1600)}));
        s.project.sheets[0].items.iter_mut().find(|i| i.id.0 == id).unwrap().kind = Kind::Image(Image { a: mil(1000, 1000), b: mil(2000, 1600), hash: hash.clone(), keep_aspect, border: false });
        all.push(id);
    }
    let frame = |s: &Session, id| coppercraft_engine::commands::frame(&kind(s, id)).unwrap();
    for &id in &all {
        let (before, name) = (kind(&s, id), kind(&s, id).title());
        assert_eq!(frame(&s, id), Rect::new(mil(1000, 1000), mil(2000, 1600)), "{name}");
        let kept = matches!(&before, Kind::Image(m) if m.keep_aspect);
        resize(&mut s, id, "bottom_left", mil(-500, -100)).unwrap();
        assert_eq!(frame(&s, id), Rect::new(mil(500, if kept { 700 } else { 900 }), mil(2000, 1600)), "{name}");
        s.undo();
        assert_eq!(kind(&s, id), before, "{name}");
        resize(&mut s, id, "top", mil(700, 400)).unwrap();
        assert_eq!(frame(&s, id), Rect::new(mil(1000, 1000), mil(2000, 2000)), "{name}: an edge goes one way only");
        s.run("sch.resize", json!({"sheet": 0, "id": id, "size": ["800mil", "400mil"]})).unwrap();
        assert_eq!(frame(&s, id), Rect::new(mil(1000, 1600), mil(1800, 2000)), "{name}");
        resize(&mut s, id, "right", mil(-5000, 0)).unwrap();
        assert_eq!(frame(&s, id).max.x, mil(1010, 0).x, "{name}: it never turns inside out");
    }
    let wire = place(&mut s, "sch.place.wire", json!({"points": [mil(0, 0), mil(500, 0)]}));
    assert!(resize(&mut s, wire, "right", mil(100, 0)).unwrap_err().contains("sch.wire.vertex"));
    assert!(s.run("sch.resize", json!({"sheet": 0, "id": all[0]})).unwrap_err().to_string().contains("`by`"));
    assert!(matches!(kind(&s, all[1]), Kind::Shape(Shape::RoundRect { radius, .. }) if radius.x <= mil(5, 0).x));
}

#[test]
fn a_dragged_sheet_symbol_or_connector_keeps_its_wires() {
    let (mut s, ids) = wired();
    let before = nets(&s);
    for id in ids {
        if matches!(kind(&s, id), Kind::SheetSymbol(_) | Kind::HarnessConnector(_) | Kind::Port(_)) {
            for (dx, dy) in [(100, 0), (0, 100), (-100, -100)] {
                s.run("sch.drag", json!({"items": sel(&[id]), "dx": mil(dx, 0).x, "dy": mil(dy, 0).x})).unwrap();
                assert_eq!(nets(&s), before, "{} {dx} {dy}", kind(&s, id).title());
            }
        }
    }
}

#[test]
fn a_horizontal_ports_ends_move_without_moving_the_other_end() {
    let mut s = session();
    let id = place(&mut s, "sch.place.port", json!({"at": mil(1000, 1000), "name": "SIG", "width": "400mil"}));
    let was = the_port(&s, id);
    let step = mil(100, 0).x;
    let far = was.at + pt(was.width, 0);
    for (handle, dx) in [("right", step), ("right", -step), ("left", -step), ("left", step)] {
        resize(&mut s, id, handle, pt(dx, 0)).unwrap();
        let now = the_port(&s, id);
        let now_far = now.at + pt(now.width, 0);
        if handle == "right" {
            assert_eq!(now.at, was.at, "the left end stays");
            assert_eq!(now_far, far + pt(dx, 0), "the right end goes");
        } else {
            assert_eq!(now_far, far, "the right end stays");
            assert_eq!(now.at, was.at + pt(dx, 0), "the left end goes");
        }
        assert_eq!(now.width, was.width + if handle == "right" { dx } else { -dx }, "{handle} {dx}");
        assert_eq!(now.vertical, was.vertical);
        s.undo();
        assert_eq!(the_port(&s, id), was);
    }
}

#[test]
fn a_vertical_ports_ends_move_without_moving_the_other_end() {
    let mut s = session();
    let id = place(&mut s, "sch.place.port", json!({"at": mil(1000, 1000), "name": "SIG", "width": "400mil", "vertical": true}));
    let was = the_port(&s, id);
    let step = mil(100, 0).x;
    let far = was.at + pt(0, was.width);
    for (handle, dy) in [("top", step), ("top", -step), ("bottom", -step), ("bottom", step)] {
        resize(&mut s, id, handle, pt(0, dy)).unwrap();
        let now = the_port(&s, id);
        let now_far = now.at + pt(0, now.width);
        if handle == "top" {
            assert_eq!(now.at, was.at, "the bottom end stays");
            assert_eq!(now_far, far + pt(0, dy), "the top end goes");
        } else {
            assert_eq!(now_far, far, "the top end stays");
            assert_eq!(now.at, was.at + pt(0, dy), "the bottom end goes");
        }
        assert_eq!(now.width, was.width + if handle == "top" { dy } else { -dy }, "{handle} {dy}");
        assert!(now.vertical);
        s.undo();
        assert_eq!(the_port(&s, id), was);
    }
}

#[test]
fn a_port_refuses_handles_that_are_not_at_its_ends() {
    for (vertical, wrong) in [(false, ["top", "bottom", "top_left", "top_right", "bottom_left", "bottom_right"]), (true, ["left", "right", "top_left", "top_right", "bottom_left", "bottom_right"])] {
        let mut s = session();
        let id = place(&mut s, "sch.place.port", json!({"at": mil(1000, 1000), "name": "SIG", "width": "400mil", "vertical": vertical}));
        let before = kind(&s, id);
        let ends = if vertical { ["bottom", "top"] } else { ["left", "right"] };
        for handle in wrong {
            let e = resize(&mut s, id, handle, mil(100, 100)).unwrap_err();
            assert!(e.contains(ends[0]) && e.contains(ends[1]), "{handle}: {e}");
            assert_eq!(kind(&s, id), before, "{handle} changes nothing");
        }
        let size = if vertical { [mil(100, 0).x, mil(500, 0).x] } else { [mil(500, 0).x, mil(100, 0).x] };
        let e = s.run("sch.resize", json!({"sheet": 0, "id": id, "handle": wrong[0], "size": size})).unwrap_err().to_string();
        assert!(e.contains(ends[0]) && e.contains(ends[1]), "{e}");
        assert_eq!(kind(&s, id), before);
    }
}

#[test]
fn a_port_stops_at_its_least_width() {
    let least = mil(10, 0).x;
    for (vertical, handle, by) in [(false, "right", pt(-mil(1000, 0).x, 0)), (false, "left", pt(mil(1000, 0).x, 0)), (true, "top", pt(0, -mil(1000, 0).x)), (true, "bottom", pt(0, mil(1000, 0).x))] {
        let mut s = session();
        let id = place(&mut s, "sch.place.port", json!({"at": mil(1000, 1000), "name": "SIG", "width": "400mil", "vertical": vertical}));
        let was = the_port(&s, id);
        let far = was.at + if vertical { pt(0, was.width) } else { pt(was.width, 0) };
        let r = resize(&mut s, id, handle, by).unwrap();
        assert_eq!(r["stopped_at"], json!("its least size"), "{handle}");
        let now = the_port(&s, id);
        assert_eq!(now.width, least, "{handle}");
        let now_far = now.at + if vertical { pt(0, now.width) } else { pt(now.width, 0) };
        if matches!(handle, "right" | "top") {
            assert_eq!(now.at, was.at, "{handle}");
        } else {
            assert_eq!(now_far, far, "{handle}");
        }
        s.undo();
        let before = kind(&s, id);
        let size = if vertical { ["100mil", "0mil"] } else { ["0mil", "100mil"] };
        let e = s.run("sch.resize", json!({"sheet": 0, "id": id, "handle": handle, "size": size})).unwrap_err().to_string();
        assert!(e.contains("more than zero"), "{e}");
        assert_eq!(kind(&s, id), before);
    }
}

#[test]
fn wires_on_a_moved_port_end_follow_and_keep_their_nets() {
    for (handle, dx) in [("right", 200), ("left", -200)] {
        let (mut s, ids) = wired();
        let id = ids.into_iter().find(|&id| matches!(kind(&s, id), Kind::Port(_))).unwrap();
        let p = the_port(&s, id);
        let moving = if handle == "right" { p.at + pt(p.width, 0) } else { p.at };
        let before = nets(&s);
        let wire = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            Kind::Wire { points, .. } if points.first() == Some(&moving) || points.last() == Some(&moving) => Some(i.id.0),
            _ => None,
        }).unwrap_or_else(|| panic!("no wire ends on {moving:?}"));
        let by = mil(dx, 0);
        resize(&mut s, id, handle, by).unwrap();
        let now = the_port(&s, id);
        let new_end = if handle == "right" { now.at + pt(now.width, 0) } else { now.at };
        assert_eq!(new_end, moving + by, "{handle}");
        let Kind::Wire { points, .. } = kind(&s, wire) else { panic!("not a wire") };
        assert!(points.first() == Some(&new_end) || points.last() == Some(&new_end), "{handle}: the wire ends on the moved end");
        assert_eq!(nets(&s), before, "{handle}: the net keeps its pins");
    }
}
