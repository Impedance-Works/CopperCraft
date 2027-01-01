//! Tidy Silkscreen: each text ends up where it can be read, and stays there.

use coppercraft_engine::{Session, session};
use coppercraft_model::geom::{Rect, mm};
use coppercraft_model::part_text::silk_text;
use coppercraft_model::pcb::{Component, Kind, Layer};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A board of 0603 resistors at these places, turned by `angle`, on either side.
fn board(at: &[(f64, f64)], angle: i64, bottom: bool) -> Session {
    let mut s = session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for i in 0..at.len() {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{}mil", 600 + 400 * (i % 20)), format!("{}mil", 600 + 400 * (i / 20))], "designator": format!("R{}", i + 1)}));
    }
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "40mm"]}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for (i, (x, y)) in at.iter().enumerate() {
        run(&mut s, "pcb.component.place", json!({"board": 0, "designator": format!("R{}", i + 1), "at": [format!("{x}mm"), format!("{y}mm")], "rotation": angle}));
    }
    if bottom {
        let all: Vec<Value> = s.project.boards[0].components.iter().map(|c| json!({"in": "board", "board": 0, "id": c.id.0})).collect();
        run(&mut s, "pcb.flip", json!({"items": all}));
    }
    s
}

/// A block of parts so tight that nothing fits between them.
fn block(rows: usize, columns: usize) -> Vec<(f64, f64)> {
    (0..rows * columns).map(|i| (16.0 + 2.6 * (i % columns) as f64, 20.0 - 1.2 * (i / columns) as f64)).collect()
}

fn part<'a>(s: &'a Session, d: &str) -> &'a Component {
    s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap()
}

fn silk_lines(s: &Session) -> usize {
    s.project.boards[0].components.iter().flat_map(|c| &c.footprint.items).filter(|i| matches!(i.kind, Kind::Track { layer: Layer::TopOverlay | Layer::BottomOverlay, .. })).count()
}

fn silk_findings(s: &mut Session) -> Vec<String> {
    let drc = run(s, "pcb.drc", json!({}));
    drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"].as_str().is_some_and(|k| k.contains("silk"))).map(|v| v["message"].to_string()).filter(|m| m.contains("ext")).collect()
}

#[test]
fn a_tight_block_gets_one_callout_box_and_a_second_run_changes_nothing() {
    for (angle, bottom) in [(0, false), (90, false), (0, true), (37, true)] {
        let mut s = board(&block(3, 3), angle, bottom);
        let before = silk_lines(&s);
        let r = run(&mut s, "pcb.silk.tidy", json!({}));
        assert_eq!(r["no_room"], json!([]), "{angle} {bottom} {r}");
        assert!(!r["callouts"].as_array().unwrap().is_empty(), "{angle} {bottom} {r}");
        assert!(silk_lines(&s) >= before + 5, "a box and a line: {r}");
        assert_eq!(silk_findings(&mut s), Vec::<String>::new(), "{angle} {bottom}");
        let was = s.project.boards[0].clone();
        let r = run(&mut s, "pcb.silk.tidy", json!({}));
        assert_eq!((&r["moved"], &r["callouts"]), (&json!([]), &json!([])), "{angle} {bottom} {r}");
        assert!(s.project.boards[0] == was, "{angle} {bottom}");
    }
}


/// Designators Tidy put in one callout box do not count as overlapping each other or their owner.
#[test]
fn designators_in_a_callout_box_are_not_crowded_with_each_other() {
    for (angle, bottom) in [(0, false), (90, false), (0, true)] {
        let mut s = board(&block(3, 3), angle, bottom);
        run(&mut s, "pcb.silk.tidy", json!({}));
        let r = run(&mut s, "design.check", json!({}));
        let c = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "designators").unwrap();
        assert_eq!(c["count"], 0, "{angle} {bottom} {c}");
    }
}

#[test]
fn text_that_can_be_read_stays_and_a_lone_part_needs_no_callout() {
    let mut s = board(&[(10.0, 10.0), (20.0, 20.0)], 0, false);
    run(&mut s, "pcb.silk.tidy", json!({}));
    let was = s.project.boards[0].clone();
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    assert_eq!(r["callouts"], json!([]), "{r}");
    assert!(r["clear"].as_u64().unwrap() >= 2, "{r}");
    assert!(s.project.boards[0] == was);
}

#[test]
fn a_callout_goes_with_its_part_and_is_made_again_when_it_no_longer_fits() {
    let mut s = board(&block(3, 3), 0, false);
    let plain = silk_lines(&s);
    run(&mut s, "pcb.silk.tidy", json!({}));
    let made = silk_lines(&s);
    // Spread out, no part needs one.
    for i in 0..9 {
        run(&mut s, "pcb.component.place", json!({"board": 0, "designator": format!("R{}", i + 1), "at": [format!("{}mm", 6 + 12 * (i % 3)), format!("{}mm", 6 + 12 * (i / 3))]}));
    }
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    assert_eq!(r["no_room"], json!([]), "{r}");
    assert!(made > plain);
    assert_eq!(silk_lines(&s), plain, "the old box is gone: {r}");
    assert!(s.project.boards[0].components.iter().all(|c| !c.params.iter().any(|p| p.name.starts_with("_SilkCallout"))));
}

#[test]
fn undo_puts_everything_back() {
    let mut s = board(&block(3, 3), 0, false);
    let was = s.project.boards[0].clone();
    run(&mut s, "pcb.silk.tidy", json!({}));
    assert!(s.project.boards[0] != was);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.project.boards[0] == was);
}

#[test]
fn hand_placed_and_locked_parts_are_left_unless_named() {
    let mut s = board(&[(10.0, 10.0), (10.0, 12.2), (20.0, 20.0)], 0, false);
    run(&mut s, "pcb.text.move", json!({"designator": "R1", "at": ["9.5mm", "11.8mm"]}));
    let was = part(&s, "R1").clone();
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    assert_eq!(r["by_hand"], json!(["R1"]), "{r}");
    assert!(*part(&s, "R1") == was);
    let r = run(&mut s, "pcb.silk.tidy", json!({"designators": ["R1"]}));
    assert!(r["moved"].to_string().contains("R1"), "{r}");
    assert!(s.run("pcb.silk.tidy", json!({"designators": ["R9"]})).unwrap_err().to_string().contains("R9"));
}

#[test]
fn without_callouts_the_rest_is_reported() {
    let mut s = board(&block(3, 3), 0, false);
    let plain = silk_lines(&s);
    let r = run(&mut s, "pcb.silk.tidy", json!({"callouts": false}));
    assert_eq!(silk_lines(&s), plain);
    assert_eq!(r["callouts"], json!([]));
    assert!(!r["no_room"].as_array().unwrap().is_empty(), "{r}");
}

#[test]
fn a_callout_outlives_its_footprint_being_loaded_again_and_a_save() {
    let mut s = board(&block(3, 3), 0, false);
    run(&mut s, "pcb.silk.tidy", json!({}));
    let lines = silk_lines(&s);
    run(&mut s, "pcb.tools.update_from_pcb_libraries", json!({"board": 0}));
    assert_eq!(silk_lines(&s), lines);
    let dir = std::env::temp_dir().join(format!("cc-silk-{}", std::process::id()));
    run(&mut s, "project.save_as", json!({"path": dir.join("a.ccprj")}));
    let mut s = session();
    run(&mut s, "project.open", json!({"path": dir.join("a.ccprj")}));
    std::fs::remove_dir_all(&dir).unwrap();
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    assert_eq!((&r["moved"], silk_lines(&s)), (&json!([]), lines), "{r}");
}

/// Altium's files hold a callout as plain lines, a hair off after its own units. It is still known, so
/// it is not drawn a second time, and goes when nothing needs it.
#[test]
fn a_callout_is_known_after_a_trip_through_altium() {
    let dir = std::env::temp_dir().join(format!("cc-silk-altium-{}", std::process::id()));
    for (n, bottom) in [false, true].into_iter().enumerate() {
        let mut s = board(&block(3, 3), 0, bottom);
        let plain = silk_lines(&s);
        run(&mut s, "pcb.silk.tidy", json!({}));
        let lines = silk_lines(&s);
        assert!(lines > plain);
        let to = dir.join(n.to_string());
        run(&mut s, "project.save_as", json!({"path": to.join("a.ccprj")}));
        run(&mut s, "export.altium", json!({"dir": to.join("out")}));
        let mut s = session();
        run(&mut s, "project.import_altium", json!({"path": to.join("out/a.PrjPcb")}));
        let r = run(&mut s, "pcb.silk.tidy", json!({}));
        assert_eq!((&r["moved"], &r["callouts"], silk_lines(&s)), (&json!([]), &json!([]), lines), "{bottom} {r}");
        for i in 0..9 {
            run(&mut s, "pcb.component.place", json!({"board": 0, "designator": format!("R{}", i + 1), "at": [format!("{}mm", 6 + 12 * (i % 3)), format!("{}mm", 6 + 12 * (i / 3))]}));
        }
        run(&mut s, "pcb.silk.tidy", json!({}));
        assert_eq!(silk_lines(&s), plain, "the old box is gone");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A part walled in on its own gets a line to its text, and that is known by its shape too.
#[test]
fn a_line_to_one_text_is_known_without_its_note() {
    let mut s = board(&block(1, 1), 0, false);
    // Silkscreen all round it, with one way out to the right that is too narrow for text.
    let mut line = |a: [f64; 2], b: [f64; 2]| {
        let points = [a, b].map(|p| p.map(|x| format!("{x}mm")));
        run(&mut s, "pcb.place.drawing_line", json!({"board": 0, "layer": "Top Overlay", "points": points, "width": "0.15mm"}));
    };
    for up in [1.0, -1.0] {
        line([17.6, 20.0 + 0.45 * up], [22.0, 20.0 + 0.45 * up]);
        for n in 0..7 {
            let y = 20.0 + up * (1.1 + 0.7 * f64::from(n));
            line([10.0, y], [22.0, y]);
        }
    }
    for n in 0..6 {
        let x = 14.4 - 0.7 * f64::from(n);
        line([x, 19.0], [x, 21.0]);
    }
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    let lines = silk_lines(&s);
    let had: Vec<_> = part(&s, "R1").params.iter().filter(|p| p.name == "_SilkCallouts").cloned().collect();
    assert_eq!(had.len(), 1, "{r}");
    let c = &mut s.project.boards[0].components[0];
    c.params.retain(|p| p.name != "_SilkCallouts");
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    assert_eq!((&r["moved"], silk_lines(&s)), (&json!([]), lines), "{r}");
    assert!(part(&s, "R1").params.contains(&had[0]));
}

/// A designator as it stands on the board, and whether it reads upwards.
fn designator(s: &Session, d: &str) -> (Rect, bool) {
    let c = part(s, d);
    let text = c.footprint.items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { silk_text(c, t).filter(|comment| !comment).map(|_| t) } else { None }).unwrap();
    let box_ = coppercraft_drc::text_box(text, coppercraft_shapes::Place::of(c)).unwrap().into_iter().collect::<Rect>();
    (box_, box_.height() > box_.width())
}

fn place(s: &mut Session, d: &str, x: f64, y: f64) {
    run(s, "pcb.component.place", json!({"board": 0, "designator": d, "at": [format!("{x}mm"), format!("{y}mm")]}));
}

#[test]
fn text_reads_along_its_part_and_matching_parts_have_theirs_alike() {
    for (angle, upright) in [(0, false), (90, true), (180, false), (270, true)] {
        let at: Vec<_> = (0..5).map(|n| (6.0 + 5.0 * f64::from(n), 20.0)).collect();
        let mut s = board(&at, angle, false);
        let r = run(&mut s, "pcb.silk.tidy", json!({"designators": ["R1", "R2", "R3", "R4", "R5"]}));
        assert_eq!(r["callouts"], json!([]), "{r}");
        let first = designator(&s, "R1");
        for (n, (x, _)) in at.iter().enumerate() {
            let (r, up) = designator(&s, &format!("R{}", n + 1));
            assert_eq!(up, upright, "{angle}: R{}", n + 1);
            assert!((r.centre().x - mm(x - at[0].0) - first.0.centre().x).abs() < 150_000 && (r.centre().y - first.0.centre().y).abs() < 150_000, "{angle}: R{} {r:?} {first:?}", n + 1);
        }
    }
}

#[test]
fn a_packed_block_is_all_in_its_box() {
    let mut s = board(&block(5, 5), 0, false);
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    assert_eq!((r["callouts"].as_array().unwrap().len(), r["callouts"][0]["texts"].as_array().map(Vec::len)), (1, Some(25)), "{r}");
    // Laid out as the parts are.
    let at = |d: &str| designator(&s, d).0.centre();
    assert!(at("R1").x < at("R2").x && (at("R1").y - at("R2").y).abs() < 1000 && at("R1").y > at("R6").y);
}

#[test]
fn no_text_goes_in_a_cutout() {
    let mut s = board(&block(3, 3), 0, false);
    run(&mut s, "pcb.place.region", json!({"points": [["2mm", "21mm"], ["38mm", "21mm"], ["38mm", "38mm"], ["2mm", "38mm"]], "kind": "board_cutout"}));
    let r = run(&mut s, "pcb.silk.tidy", json!({}));
    assert_eq!(r["no_room"], json!([]), "{r}");
    for n in 1..=9 {
        assert!(designator(&s, &format!("R{n}")).0.max.y < mm(21.0), "R{n} {r}");
    }
}

#[test]
fn locked_parts_keep_their_text_when_others_leave_their_box() {
    for locked in [["R7", "R8", "R9"].as_slice(), &["R4", "R6"]] {
        let mut s = board(&block(3, 3), 0, false);
        run(&mut s, "pcb.silk.tidy", json!({}));
        run(&mut s, "pcb.component.set", json!({"board": 0, "designators": locked, "locked": true}));
        let was: Vec<Rect> = locked.iter().map(|d| designator(&s, d).0).collect();
        for (n, d) in ["R1", "R2", "R3"].iter().enumerate() {
            place(&mut s, d, 6.0 + 12.0 * n as f64, 5.0);
        }
        let r = run(&mut s, "pcb.silk.tidy", json!({}));
        assert_eq!(locked.iter().map(|d| designator(&s, d).0).collect::<Vec<_>>(), was, "{locked:?} {r}");
        assert_eq!(silk_findings(&mut s), Vec::<String>::new(), "{locked:?} {r}");
        let r = run(&mut s, "pcb.silk.tidy", json!({}));
        assert_eq!(r["moved"], json!([]), "{locked:?} {r}");
    }
}

#[test]
fn tidying_one_designator_leaves_the_box_it_is_in() {
    let mut s = board(&block(3, 3), 0, false);
    run(&mut s, "pcb.silk.tidy", json!({}));
    let was = s.project.boards[0].clone();
    run(&mut s, "pcb.designators.tidy", json!({"designators": ["R5"]}));
    assert!(s.project.boards[0] == was);
}

#[test]
fn a_pasted_part_comes_without_the_box() {
    let mut s = board(&block(3, 3), 0, false);
    let own = silk_lines(&s) / 9;
    run(&mut s, "pcb.silk.tidy", json!({}));
    let owner = s.project.boards[0].components.iter().find(|c| c.params.iter().any(|p| p.name == "_SilkCallouts")).unwrap().id;
    let lines = silk_lines(&s);
    let clip = run(&mut s, "edit.copy", json!({"items": [{"in": "board", "board": 0, "id": owner.0}]}))["clipboard"].clone();
    run(&mut s, "edit.paste", json!({"clipboard": clip, "board": 0, "at": ["8mm", "6mm"]}));
    assert_eq!((s.project.boards[0].components.len(), silk_lines(&s)), (10, lines + own));
}

#[test]
fn comments_stay_when_told_to() {
    let mut s = board(&[(10.0, 10.0), (10.0, 11.2), (10.0, 12.4)], 0, false);
    let comments = |s: &Session| -> Vec<_> { s.project.boards[0].components.iter().flat_map(|c| c.footprint.items.iter().filter(|i| matches!(&i.kind, Kind::Text(t) if silk_text(c, t) == Some(true))).cloned()).collect() };
    let was = comments(&s);
    run(&mut s, "pcb.silk.tidy", json!({"comments": false}));
    assert!(comments(&s) == was);
}

/// Parts at random, many of them on top of each other: whatever the first run did, the next has nothing to do.
#[test]
fn a_second_run_changes_nothing_on_a_mess() {
    let mut seed = 7u64;
    let mut random = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let rounds: Vec<Vec<_>> = (0..6).map(|_| (0..30).map(|_| (5.0 + random(1200) as f64 / 100.0, 5.0 + random(1200) as f64 / 100.0)).collect()).collect();
    let check = |round: usize, at: &[(f64, f64)]| {
        let mut s = board(at, 90 * (round as i64 % 2), round > 3);
        let first = run(&mut s, "pcb.silk.tidy", json!({}));
        let names = |v: &Value| -> Vec<String> { v.as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect() };
        let boxed: Vec<String> = first["callouts"].as_array().unwrap().iter().flat_map(|c| names(&c["texts"])).collect();
        assert!(names(&first["no_room"]).iter().all(|n| !boxed.contains(n)), "{round} {first}");
        let was = s.project.boards[0].clone();
        let r = run(&mut s, "pcb.silk.tidy", json!({}));
        assert!(s.project.boards[0] == was, "{round} {r}");
    };
    std::thread::scope(|scope| {
        for (round, at) in rounds.iter().enumerate() {
            scope.spawn(move || check(round, at));
        }
    });
}

/// Pads of `d` moved apart, so that it spans `span` across.
fn widen(s: &mut Session, d: &str, span: f64) {
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == d).unwrap();
    for i in &mut c.footprint.items {
        if let Kind::Pad(p) = &mut i.kind {
            p.at.x = p.at.x.signum() * (mm(span) - p.size.x) / 2;
        }
    }
}

/// A part with another inside it, as a shield has, is still in the way of all text but theirs.
#[test]
fn text_on_a_part_with_another_inside_it_is_found_and_moved() {
    for inside in [false, true] {
        let mut s = board(&[(20.0, 20.0), (if inside { 20.0 } else { 34.0 }, 20.0), (20.0, 30.0)], 0, false);
        widen(&mut s, "R1", 10.0);
        run(&mut s, "pcb.text.move", json!({"designator": "R3", "at": ["22mm", "19.6mm"]}));
        let on = |s: &mut Session| {
            let r = run(s, "design.check", json!({}));
            r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "designators").unwrap().to_string().contains("R3 designator overlaps R1")
        };
        assert!(on(&mut s), "{inside}");
        let r = run(&mut s, "pcb.silk.tidy", json!({"designators": ["R1", "R2", "R3"]}));
        assert_eq!((&r["no_room"], on(&mut s)), (&json!([]), false), "{inside} {r}");
    }
}

#[test]
fn tidying_designators_says_which_text_lost_its_box() {
    let mut s = board(&block(3, 3), 0, false);
    run(&mut s, "pcb.silk.tidy", json!({}));
    for n in 0..9 {
        place(&mut s, &format!("R{}", n + 1), 6.0 + 12.0 * f64::from(n % 3), 6.0 + 12.0 * f64::from(n / 3));
    }
    run(&mut s, "pcb.component.set", json!({"board": 0, "designator": "R5", "locked": true}));
    let was = designator(&s, "R5").0;
    let r = run(&mut s, "pcb.designators.tidy", json!({"designators": ["R1"]}));
    assert_eq!((designator(&s, "R5").0, r["warnings"].as_array().unwrap().len()), (was, 1), "{r}");
    assert!(r["warnings"][0].as_str().unwrap().starts_with("R5 has lost its callout"), "{r}");
}
