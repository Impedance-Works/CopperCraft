//! Things inside a placed part picked on their own: `{"in": "part", "board", "id", "item"}`.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// U1 at 10, 10 mm, turned 90 degrees, on the top or the bottom.
fn board(bottom: bool) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.place.footprint", json!({"board": 0, "part": "SOIC-8", "at": ["10mm", "10mm"], "designator": "U1", "rotation": 90}));
    if bottom {
        let u1 = part(&s);
        run(&mut s, "pcb.flip", json!({"items": [u1]}));
    }
    s
}

fn part(s: &Session) -> Value {
    json!({"in": "board", "board": 0, "id": s.project.boards[0].components[0].id.0})
}

fn item(s: &Session, which: impl Fn(&pcb::Kind) -> bool) -> Value {
    let c = &s.project.boards[0].components[0];
    json!({"in": "part", "board": 0, "id": c.id.0, "item": c.footprint.items.iter().find(|i| which(&i.kind)).unwrap().id.0})
}

/// The designator's place and angle as it lies on the board.
fn text(s: &Session) -> (Point, f64) {
    let c = &s.project.boards[0].components[0];
    let t = c.footprint.items.iter().find_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some(t) } else { None }).unwrap();
    let t = coppercraft_gerber::font::placed_text(t, &c.placement.xf());
    (t.at, t.angle.rem_euclid(360.0))
}

#[test]
fn a_pad_can_be_selected_but_belongs_to_its_part() {
    let mut s = board(false);
    let pad = item(&s, |k| matches!(k, pcb::Kind::Pad(p) if p.name == "1"));
    run(&mut s, "edit.select", json!({"items": [pad]}));
    assert_eq!(serde_json::to_value(&s.selection).unwrap(), json!([pad]));
    let before = s.project.boards[0].clone();
    for (id, p) in [("edit.delete", json!({})), ("edit.move", json!({"dx": "1mm", "dy": 0})), ("edit.rotate", json!({"angle": 90})), ("edit.copy", json!({})), ("pcb.items.set", json!({"items": [pad], "width": "1mm"}))] {
        let e = s.run(id, p).unwrap_err().to_string();
        assert!(e.contains("pad 1 of U1") && e.contains("select U1"), "{id}: {e}");
    }
    assert_eq!(format!("{before:?}"), format!("{:?}", s.project.boards[0]));
    let e = s.run("edit.move", json!({"items": [{"in": "part", "board": 0, "id": pad["id"], "item": 99999}], "dx": 1, "dy": 0})).unwrap_err().to_string();
    assert!(e.contains("U1 has no item 99999"), "{e}");
}

#[test]
fn a_part_text_moves_and_turns_alone_on_both_sides() {
    for bottom in [false, true] {
        let mut s = board(bottom);
        let t = item(&s, |k| matches!(k, pcb::Kind::Text(_)));
        let (at, angle) = text(&s);
        run(&mut s, "edit.move", json!({"items": [t], "dx": "1mm", "dy": "2mm"}));
        assert_eq!(text(&s), (at + pt(1_000_000, 2_000_000), angle), "bottom {bottom}");
        assert_eq!(s.project.boards[0].components[0].placement.at, pt(10_000_000, 10_000_000));
        run(&mut s, "edit.rotate", json!({"items": [t], "angle": 90}));
        assert_eq!(text(&s).1, (angle + 90.0).rem_euclid(360.0), "bottom {bottom}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(text(&s), (at, angle));
        // With its part in the list too, it goes with the part and does not move twice.
        let both = json!([part(&s), t]);
        run(&mut s, "pcb.drag", json!({"items": both, "dx": "1mm", "dy": 0}));
        assert_eq!(text(&s), (at + pt(1_000_000, 0), angle), "bottom {bottom}");
    }
}

#[test]
fn a_part_text_drags_with_pcb_drag_on_its_own() {
    for bottom in [false, true] {
        let mut s = board(bottom);
        let t = item(&s, |k| matches!(k, pcb::Kind::Text(_)));
        let (at, angle) = text(&s);
        run(&mut s, "pcb.drag", json!({"items": [t], "dx": "1mm", "dy": "2mm"}));
        assert_eq!(text(&s), (at + pt(1_000_000, 2_000_000), angle), "bottom {bottom}");
    }
}

#[test]
fn texts_of_parts_and_free_strings_are_set_together() {
    for bottom in [false, true] {
        let mut s = board(bottom);
        let t = item(&s, |k| matches!(k, pcb::Kind::Text(_)));
        let free = run(&mut s, "pcb.place.text", json!({"board": 0, "at": ["2mm", "2mm"], "text": "REV A"}))["id"].clone();
        let items = json!([t, {"in": "board", "board": 0, "id": free}]);
        run(&mut s, "pcb.text.set", json!({"items": items, "height": "2mm", "stroke": "0.3mm", "rotation": 90, "x": "5mm", "font": "Inter"}));
        let b = &s.project.boards[0];
        let texts = b.components[0].footprint.items.iter().chain(b.items.iter().map(|i| &**i)).filter_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some(t) } else { None });
        let texts: Vec<_> = texts.filter(|t| t.text != "REV A" || t.at.x == 5_000_000).collect();
        assert!(texts.iter().filter(|t| t.height == 2_000_000 && t.stroke == 300_000 && !t.font.is_stroke()).count() == 2);
        let (at, angle) = text(&s);
        assert_eq!((at.x, angle), (5_000_000, 90.0), "bottom {bottom}");
        run(&mut s, "edit.undo", json!({}));
        assert_ne!(text(&s).0.x, 5_000_000);
        // A layer is the board's own, whichever side the part is on.
        run(&mut s, "pcb.text.set", json!({"items": [t], "layer": "bottom_silk"}));
        let c = &s.project.boards[0].components[0];
        let local = c.footprint.items.iter().find_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some((t.layer, t.mirror)) } else { None }).unwrap();
        assert_eq!(local, if bottom { (pcb::Layer::TopOverlay, false) } else { (pcb::Layer::BottomOverlay, true) });
        let pad = item(&s, |k| matches!(k, pcb::Kind::Pad(_)));
        let whole = part(&s);
        for (bad, say) in [(json!({"items": [pad], "height": "1mm"}), "belongs to its footprint"), (json!({"items": [whole], "height": "1mm"}), "select its designator"), (json!({"items": [t], "height": 0}), "more than 0")] {
            let e = s.run("pcb.text.set", bad).unwrap_err().to_string();
            assert!(e.contains(say), "{e}");
        }
    }
}

#[test]
fn a_text_placed_by_hand_stays_until_it_is_reset() {
    for bottom in [false, true] {
        let mut s = board(bottom);
        let t = item(&s, |k| matches!(k, pcb::Kind::Text(_)));
        run(&mut s, "pcb.designators.tidy", json!({}));
        let auto = text(&s);
        for (id, p) in [
            ("pcb.text.move", json!({"designator": "U1", "rotation": 270, "dx": "3mm"})),
            ("pcb.text.set", json!({"items": [t], "rotation": 270, "x": "3mm"})),
            ("edit.rotate", json!({"items": [t], "angle": 90})),
            ("edit.move", json!({"items": [t], "dx": "3mm", "dy": 0})),
        ] {
            run(&mut s, id, p);
            let placed = text(&s);
            assert_ne!(placed, auto, "{id}");
            assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!(["U1"]), "{id}");
            assert!(run(&mut s, "edit.align.position_component_text", json!({"designator": "left"}))["skipped"][0].as_str().unwrap().contains("by hand"));
            assert_eq!(text(&s), placed, "{id}, bottom {bottom}");
            run(&mut s, "pcb.text.move", json!({"designator": "U1", "reset": true}));
            assert_eq!(text(&s), auto, "{id}, bottom {bottom}");
            assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!([]));
        }
        // Its size and font are not its place.
        run(&mut s, "pcb.text.set", json!({"items": [t], "height": "2mm"}));
        assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!([]));
        run(&mut s, "pcb.text.set", json!({"items": [t], "font": "Inter"}));
        assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!([]));
        run(&mut s, "pcb.text.set", json!({"items": [t], "autoposition": false}));
        assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!(["U1"]));
        let e = s.run("pcb.text.set", json!({"items": [t], "autoposition": true, "x": 0})).unwrap_err().to_string();
        assert!(e.contains("leave out"), "{e}");
        run(&mut s, "pcb.text.set", json!({"items": [t], "autoposition": true}));
        assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!([]));
    }
}

#[test]
fn a_fab_copy_of_a_designator_leaves_the_silkscreen_one_to_automatic_placement() {
    for bottom in [false, true] {
        let mut s = board(bottom);
        run(&mut s, "pcb.designators.tidy", json!({}));
        // A copy on a fab layer, first in the footprint.
        let c = &mut s.project.boards[0].components[0];
        let mut copy = c.footprint.items.iter().find(|i| matches!(i.kind, pcb::Kind::Text(_))).unwrap().clone();
        copy.id = coppercraft_model::Id(90_000);
        if let pcb::Kind::Text(t) = &mut copy.kind {
            t.layer = pcb::Layer::Mechanical(1);
        }
        c.footprint.items.insert(0, copy);
        let on = |l: pcb::Layer| move |k: &pcb::Kind| matches!(k, pcb::Kind::Text(t) if t.layer == l);
        let at = |s: &Session, l: pcb::Layer| s.project.boards[0].components[0].footprint.items.iter().find_map(|i| if let pcb::Kind::Text(t) = &i.kind { (t.layer == l).then_some((t.at, t.angle)) } else { None }).unwrap();
        let (silk, fab) = (pcb::Layer::TopOverlay, pcb::Layer::Mechanical(1));
        let copy = item(&s, on(fab));
        let auto = at(&s, silk);
        for (id, p) in [
            ("pcb.text.set", json!({"items": [copy], "rotation": 270, "x": "3mm"})),
            ("edit.rotate", json!({"items": [copy], "angle": 90})),
            ("edit.move", json!({"items": [copy], "dx": "3mm", "dy": 0})),
        ] {
            let was = at(&s, fab);
            run(&mut s, id, p);
            assert_ne!(at(&s, fab), was, "{id}");
            assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!([]), "{id}, bottom {bottom}");
            assert_eq!(at(&s, silk), auto, "{id}, bottom {bottom}");
        }
        for on in [true, false] {
            let e = s.run("pcb.text.set", json!({"items": [copy], "autoposition": on})).unwrap_err().to_string();
            assert!(e.contains("silkscreen"), "{e}");
        }
        // Moved by name, it is the silkscreen one that goes and is marked.
        let was = at(&s, fab);
        run(&mut s, "pcb.text.move", json!({"designator": "U1", "dx": "3mm"}));
        assert_eq!(at(&s, fab), was);
        assert_ne!(at(&s, silk), auto);
        assert_eq!(run(&mut s, "pcb.designators.tidy", json!({}))["by_hand"], json!(["U1"]));
    }
}
