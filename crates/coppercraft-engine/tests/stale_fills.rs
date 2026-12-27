//! With `Session::refill_pours` off, as in the app, no edit changes a fill: the commands that would
//! have refilled a pour name it in `stale_pours`, and only a repour brings it up to date. (Only an
//! internal plane follows its splits at once: the tests of commands/pour.rs.)

use coppercraft_engine::Session;
use coppercraft_model::Id;
use coppercraft_model::pcb::Kind;
use serde_json::{Value, json};

/// examples/usb-4layer up to its save: routed, poured and clean.
fn board() -> Session {
    let script: Value = serde_json::from_str(include_str!("../../../examples/usb-4layer/design.json")).unwrap();
    let steps = script.as_array().unwrap();
    let at = steps.iter().position(|c| c["command"] == "project.save").unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps[..at].to_vec())).unwrap();
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    s
}

fn fills(s: &Session) -> Vec<(Id, String)> {
    s.project.boards[0].items.iter().filter_map(|i| match &i.kind {
        Kind::Pour(p) => Some((i.id, serde_json::to_string(&p.fill).unwrap())),
        _ => None,
    }).collect()
}

/// How the fills of two sessions of one board differ: the pours in another number of pieces, and
/// the thickness in nanometres of the thickest copper only one of them has.
fn apart(a: &Session, b: &Session) -> (usize, f64) {
    use i_overlay::core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule};
    use i_overlay::i_float::int::point::IntPoint;
    let shapes = |s: &Session| -> Vec<Vec<Vec<Vec<IntPoint<i64>>>>> {
        s.project.boards[0].items.iter().filter_map(|i| match &i.kind {
            Kind::Pour(p) => Some(p.fill.iter().map(|f| std::iter::once(&f.outline).chain(&f.holes).map(|r| r.iter().map(|p| IntPoint::new(p.x, p.y)).collect()).collect()).collect()),
            _ => None,
        }).collect()
    };
    let (a, b) = (shapes(a), shapes(b));
    let other = a.len().abs_diff(b.len()) + a.iter().zip(&b).filter(|(a, b)| a.len() != b.len()).count();
    let thick = a.iter().zip(&b).flat_map(|(a, b)| Overlay::from_subj_and_clip(a, b).overlay(OverlayRule::Xor, FillRule::NonZero)).map(|shape| {
        let (mut twice, mut round) = (0.0, 0.0);
        for ring in &shape {
            for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                twice += (p.x as i128 * q.y as i128 - q.x as i128 * p.y as i128) as f64;
                round += ((p.x - q.x) as f64).hypot((p.y - q.y) as f64);
            }
        }
        twice.abs() / f64::max(round, 1.0)
    }).fold(0.0, f64::max);
    (other, thick)
}

fn stale(s: &Session) -> Vec<u64> {
    coppercraft_pour::stale(&s.project.boards[0]).iter().map(|i| i.0).collect()
}

/// Two parts to route between, with another net's pour in the way.
fn crossed() -> Session {
    let mut s = super::route::session();
    s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "points": [["8mm", "6mm"], ["22mm", "6mm"], ["22mm", "14mm"], ["8mm", "14mm"]], "settings": {"remove_islands": false}})).unwrap();
    s
}

#[test]
fn deleting_a_track_leaves_every_fill_and_repour_modified_catches_up() {
    let mut s = crossed();
    let id = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap()["ids"][0].clone();
    s.refill_pours = false;
    let before = fills(&s);
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
    assert!(fills(&s) == before);
    let old = stale(&s);
    assert!(!old.is_empty());
    let r = s.run("pcb.tools.polygon_pours.repour_modified", json!({"board": 0})).unwrap();
    assert!(old.iter().all(|i| r["repoured"].as_array().unwrap().contains(&json!(i))), "{r}");
    assert!(stale(&s).is_empty() && fills(&s) != before);
    s.undo();
    assert!(fills(&s) == before && !stale(&s).is_empty(), "undoing the repour brings the old fill back");
    s.undo();
    assert!(fills(&s) == before && stale(&s).is_empty(), "undoing the edit changes no fill");
}

#[test]
fn dragging_a_track_leaves_every_fill() {
    let mut s = crossed();
    let id = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap()["ids"][0].as_u64().unwrap();
    let before = fills(&s);
    s.selection = vec![coppercraft_engine::Sel::Board { board: 0, id }];
    // On in scripts too: a drag refills nothing either way.
    s.run("pcb.drag", json!({"dx": 0, "dy": "0.5mm"})).unwrap();
    assert!(fills(&s) == before && !stale(&s).is_empty());
}

#[test]
fn no_command_that_adds_copper_changes_a_fill() {
    let clean = board();
    let b = &clean.project.boards[0];
    let pour = b.items.iter().find(|i| matches!(i.kind, Kind::Pour(_))).unwrap().id.0;
    let at = b.items.iter().find_map(|i| match &i.kind {
        Kind::Pour(p) if b.net_name(p.net?) == Some("GND") => Some(p.outline.iter().copied().collect::<coppercraft_model::geom::Rect>().centre()),
        _ => None,
    }).unwrap();
    for (id, params) in [
        ("pcb.place.via", json!({"board": 0, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm", "net": "SIG"})),
        ("pcb.route.unroute", json!({"board": 0, "net": "GND"})),
        ("pcb.teardrops", json!({"board": 0})),
        ("pcb.via_stitch", json!({"board": 0, "net": "GND", "grid": "3mm"})),
        ("pcb.via_shield", json!({"board": 0, "net": "GND", "nets": ["USB_D+", "USB_D-"], "pitch": "1.5mm"})),
        ("project.add_template", json!({"kind": "rules", "name": "PCBWay 2-layer", "board": 0})),
        ("pcb.pour.set", json!({"board": 0, "id": pour, "settings": {"clearance": "0.6mm"}})),
    ] {
        let mut s = clean.clone();
        s.refill_pours = false;
        let before = fills(&s);
        let r = s.run(id, params.clone()).unwrap();
        assert!(fills(&s) == before, "{id} changed a fill");
        if id != "pcb.route.unroute" {
            let said: Vec<u64> = serde_json::from_value(r["stale_pours"].clone()).unwrap_or_else(|e| panic!("{id}: {e} in {r}"));
            assert_eq!(said, stale(&s), "{id}");
            assert!(r["repoured"].as_array().is_none_or(|v| v.is_empty()), "{id}: {r}");
        }
        // The same copper as a script gets, whose pours follow.
        let mut script = clean.clone();
        let other = script.run(id, params).unwrap();
        for k in ["added", "ids", "dropped_by_drc", "blocked"] {
            assert_eq!(other[k], r[k], "{id} {k}");
        }
        if id != "pcb.route.unroute" {
            assert_eq!(other["stale_pours"], json!([]), "{id}: {other}");
            assert_eq!(stale(&script), Vec::<u64>::new(), "{id}");
        }
    }
}

#[test]
fn moving_or_deleting_a_track_a_via_or_a_part_refills_nothing() {
    let clean = board();
    let b = &clean.project.boards[0];
    let first = |is: fn(&Kind) -> bool| b.items.iter().find(|i| is(&i.kind)).unwrap().id.0;
    let edited = [("track", first(|k| matches!(k, Kind::Track { .. }))), ("via", first(|k| matches!(k, Kind::Via(_)))), ("part", b.components[0].id.0)];
    for (what, id) in edited {
        let items = json!([{"in": "board", "board": 0, "id": id}]);
        for (cmd, params) in [("edit.move", json!({"items": items, "dx": "0.5mm", "dy": "0.5mm"})), ("edit.delete", json!({"items": items}))] {
            let mut s = clean.clone();
            s.refill_pours = false;
            let (before, poured) = (fills(&s), coppercraft_pour::fills_poured());
            s.run(cmd, params).unwrap_or_else(|e| panic!("{cmd} {what}: {e}"));
            assert!(s.project != clean.project, "{cmd} {what} changed nothing");
            assert_eq!(coppercraft_pour::fills_poured(), poured, "{cmd} {what} filled a pour");
            assert!(fills(&s) == before, "{cmd} {what} changed a fill");
        }
    }
}

#[test]
fn routing_and_fan_out_leave_the_fills_to_the_user() {
    let mut s = super::stale_export::session();
    s.refill_pours = false;
    let before = fills(&s);
    let r = s.run("pcb.fanout", json!({"net": "SIG"})).unwrap();
    assert!(fills(&s) == before);
    assert_eq!((&r["repoured"], &r["stale_pours"]), (&json!([]), &json!(stale(&s))), "{r}");
    assert!(!stale(&s).is_empty());
    // It points to the repour that leaves current pours alone: pouring all of an imported board again can lose copper.
    let e = s.run("export.gerbers", json!({"dir": "/nowhere"})).unwrap_err().to_string();
    assert!(e.contains("out-of-date pour") && e.contains("Repour Modified") && !e.contains("Repour All"), "{e}");

    let mut s = crossed();
    s.refill_pours = false;
    let before = fills(&s);
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
    assert!(fills(&s) == before);
    assert_eq!((&r["repoured"], &r["stale_pours"]), (&json!([]), &json!(stale(&s))), "{r}");
    assert!(!stale(&s).is_empty());
}

/// A board saved by 0.1.3 opens with its fills as good as they were, non-plated holes and all, and
/// one of those holes moved or added still puts them out of date.
#[test]
fn fills_saved_by_0_1_3_round_unplated_holes_are_current_until_a_hole_changes() {
    let saved = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/saved/usb-4layer-0.1.3.ccpcb");
    let mut s = coppercraft_engine::session();
    s.run("project.open", json!({"path": saved})).unwrap();
    s.refill_pours = false;
    let before = fills(&s);
    assert_eq!((before.len(), stale(&s)), (2, vec![]));
    // The pours are right, not only taken as right.
    let mut again = coppercraft_engine::session_with(s.project.clone());
    again.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    // An arc is drawn in straight pieces, no further from it than the pour's tolerance, and
    // where they start is not part of the format.
    let ((off, gap), allowed) = (apart(&s, &again), coppercraft_pour::Settings::default().tolerance as f64);
    assert!(off == 0 && gap < allowed && stale(&again).is_empty(), "{off} pours in other pieces, {gap} nm apart");

    let unplated = |s: &Session| s.project.boards[0].items.iter().position(|i| matches!(&i.kind, Kind::Pad(p) if p.hole.as_ref().is_some_and(|h| !h.plated))).unwrap();
    let mut moved = coppercraft_engine::session_with(s.project.clone());
    let i = unplated(&moved);
    if let Kind::Pad(p) = &mut moved.project.boards[0].items[i].kind {
        p.at.x += 500_000;
    }
    assert_eq!(stale(&moved).len(), 2);
    let mut added = coppercraft_engine::session_with(s.project.clone());
    let mut hole = added.project.boards[0].items[i].clone();
    hole.id = added.project.new_id();
    if let Kind::Pad(p) = &mut hole.kind {
        p.at.x += 5_000_000;
    }
    added.project.boards[0].items.push(hole);
    assert_eq!(stale(&added).len(), 2);
}

/// Rules that join pads and vias apart, on a board saved by versions that read only the values for
/// both: 0.1.3, and the last one before that was mended. The plane, and the polygon poured here,
/// have the wrong joins and say so. The polygon whose copper came from Altium is right, and nothing
/// changed since, so it stays up to date.
#[test]
fn fills_saved_with_pads_and_vias_joined_alike_are_out_of_date_but_altiums_own_is_not() {
    use coppercraft_model::geom::pt;
    for file in ["joins-0.1.3.ccpcb", "joins-before-split-values.ccpcb"] {
        let mut s = coppercraft_engine::session();
        s.run("project.open", json!({"path": format!("{}/tests/saved/{file}", env!("CARGO_MANIFEST_DIR"))})).unwrap();
        s.refill_pours = false;
        let id = |s: &Session, name: &str| s.project.boards[0].items.iter().find(|i| matches!(&i.kind, Kind::Pour(p) if p.name == name)).unwrap().id;
        let (altium, ours, plane) = (id(&s, "Altium"), id(&s, "Poured here"), id(&s, "Plane"));
        // 0.78 mm from the hole's middle is the air gap of the plane's relief, 0.45 mm that of a polygon's.
        let copper = |s: &Session, pour: Id, x: f64, y: f64| s.project.boards[0].items.iter().any(|i| i.id == pour && matches!(&i.kind, Kind::Pour(p) if p.fill.iter().any(|f| f.contains(pt((x * 1e6) as i64, (y * 1e6) as i64)))));
        let on_plane = |s: &Session| [5.0, 8.0, 11.0, 25.0, 28.0, 31.0].map(|x| copper(s, plane, x + 0.78, 10.0));
        assert_eq!(on_plane(&s), [false; 6], "{file}: it was saved with its vias cut off");
        assert_eq!(stale(&s), [ours.0, plane.0], "{file}");

        let dir = tempfile::tempdir().unwrap();
        let refused = s.run("export.gerbers", json!({"dir": dir.path()})).unwrap_err().to_string();
        assert!(refused.contains("\"Poured here\", \"Plane\"") && !refused.contains("Altium") && refused.contains("pcb.pour.repour"), "{file}: {refused}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "{file}");

        // Its place in the pour order may change without a word, and what is really changed still counts.
        let mut other = coppercraft_engine::session_with(s.project.clone());
        coppercraft_pour::set_orders(&mut other.project.boards[0], &[(altium, 9)]);
        assert_eq!(stale(&other), [ours.0, plane.0], "{file}");
        let via = other.project.boards[0].items.iter().position(|i| matches!(&i.kind, Kind::Via(v) if v.at.x == 8_000_000)).unwrap();
        if let Kind::Via(v) = &mut other.project.boards[0].items[via].kind {
            v.at.y += 500_000;
        }
        assert!(stale(&other).contains(&altium.0), "{file}");

        let before = fills(&s);
        let r = s.run("pcb.tools.polygon_pours.repour_modified", json!({"board": 0})).unwrap();
        assert!(!r["repoured"].as_array().unwrap().contains(&json!(altium.0)), "{file}: {r}");
        let kept = |f: &[(Id, String)]| f.iter().find(|x| x.0 == altium).unwrap().1.clone();
        assert!(kept(&before) == kept(&fills(&s)), "{file}: Altium's copper was poured again");
        assert_eq!(on_plane(&s), [true; 6], "{file}: a via joins the plane directly");
        assert!(!copper(&s, plane, 5.0 + 1.03, 5.0), "{file}: a pad keeps its relief");
        assert!(copper(&s, ours, 25.0 + 0.9, 5.0) && copper(&s, ours, 25.6, 5.75), "{file}: a pad joins the polygon directly");
        assert_eq!(stale(&s), [0; 0], "{file}");
        s.run("export.gerbers", json!({"dir": dir.path()})).unwrap();
    }
}
