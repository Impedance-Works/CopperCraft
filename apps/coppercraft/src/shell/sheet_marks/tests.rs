use super::*;
use crate::shell::DocKind;
use egui::{Event, RawInput};
use std::time::{Duration, Instant};

const MIL: i64 = 25_400;

/// A sheet with R1 at (2000, 3000) mil, its open pins warned about, on screen.
fn sheet() -> (egui::Context, Shell) {
    let ctx = egui::Context::default();
    let mut s = Shell::new(&ctx, None);
    s.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})).unwrap();
    s.engine("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Warning"})).unwrap();
    s.pn_open_doc(DocKind::Schematic, 0);
    (ctx, s)
}

fn frame(ctx: &egui::Context, s: &mut Shell, events: Vec<Event>) {
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
    ctx.run_ui(input, |ui| {
        s.sheet_marks_poll();
        s.canvas(ui, false);
    }).textures_delta.clear();
}

/// Frames until the marks are those of the design as it is now.
fn settle(ctx: &egui::Context, s: &mut Shell) {
    let start = Instant::now();
    while s.sheet_marks.busy() || s.sheet_marks.seen != Some(seen(&s.session)) {
        assert!(start.elapsed() < Duration::from_secs(20), "the check never finished");
        frame(ctx, s, vec![]);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_nets_come_with_the_marks_so_a_frame_after_an_edit_does_not_wait_for_them() {
    let (ctx, mut s) = sheet();
    settle(&ctx, &mut s);
    s.engine("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "LOST"})).unwrap();
    let edits = s.session.edits;
    frame(&ctx, &mut s, vec![]);
    assert_ne!(s.cross.netlist.as_ref().map(|n| n.0), Some(edits), "worked out in the frame");
    settle(&ctx, &mut s);
    let (at, nets) = s.cross.netlist.as_ref().unwrap();
    assert_eq!((*at, nets.loose_labels.len()), (edits, 1), "the label gets its box");
}

fn shapes_of(s: &Shell, kind: &str) -> Vec<Shape> {
    let m = &s.sheet_marks.now;
    m.marks.iter().filter(|x| x.found.iter().any(|&f| m.found[f].kind == kind)).map(|x| x.shape.clone()).collect()
}

fn pin(s: &Shell, number: &str) -> Point {
    s.session.project.sheets[0].items.iter().find_map(|i| if let sch::Kind::Component(c) = &i.kind { checks::pin_end(c, &format!("{}.{number}", c.designator)) } else { None }).unwrap()
}

#[test]
fn marks_follow_each_edit_without_running_the_check_by_hand() {
    let (ctx, mut s) = sheet();
    settle(&ctx, &mut s);
    let open = shapes_of(&s, "unconnected_pin");
    assert_eq!(open.len(), 2);
    let at = pin(&s, "1");
    assert!(open.contains(&Shape::Ring(at)), "{open:?}");
    s.engine("sch.place.no_erc", json!({"pin": "R1.1"})).unwrap();
    settle(&ctx, &mut s);
    assert_eq!(shapes_of(&s, "unconnected_pin").len(), 1);
    s.engine("edit.undo", json!({})).unwrap();
    settle(&ctx, &mut s);
    assert_eq!(shapes_of(&s, "unconnected_pin").len(), 2);
    assert!(s.messages.items.iter().all(|m| m.source != "Electrical Rules Check"), "only a check you ask for goes to Messages");
}

#[test]
fn an_open_pin_a_name_and_a_joining_wire_have_marks_of_their_own() {
    let (ctx, mut s) = sheet();
    let (p, up) = (pin(&s, "2"), 1000 * MIL);
    s.engine("sch.place.part", json!({"sheet": 0, "at": [2000 * MIL, 3000 * MIL + up], "part": "RES-0603", "designator": "R2"})).unwrap();
    for (y, name) in [(p.y, "DN"), (p.y + up, "DP")] {
        s.engine("sch.place.wire", json!({"sheet": 0, "points": [[p.x, y], [p.x + 3000 * MIL, y]]})).unwrap();
        s.engine("sch.place.net_label", json!({"sheet": 0, "at": [p.x + 500 * MIL, y], "text": name})).unwrap();
    }
    let (a, b) = (Point { x: p.x + 2000 * MIL, y: p.y }, Point { x: p.x + 2000 * MIL, y: p.y + up });
    s.engine("sch.place.wire", json!({"sheet": 0, "points": [[a.x, a.y], [b.x, b.y]]})).unwrap();
    settle(&ctx, &mut s);
    let short = shapes_of(&s, "net_short");
    assert_eq!(short.len(), 3, "{short:?}");
    assert!(short.contains(&Shape::Wire(vec![a, b], vec![a, b])), "{short:?}");
    assert_eq!(short.iter().filter(|x| matches!(x, Shape::Under(_, false))).count(), 2, "both names: {short:?}");
}

/// Draw sheet 0 with the pointer at `at`, for two frames: the card needs one to know its size.
fn point_at(ctx: &egui::Context, s: &mut Shell, xf: &view::Xf, at: Pos2, press: bool) {
    let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let steps = [vec![Event::PointerMoved(at)], vec![], if press { vec![button(true)] } else { vec![] }, if press { vec![button(false)] } else { vec![] }];
    for events in steps {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        // Over the card, the sheet does not have the pointer.
        let over = s.sheet_marks.card.as_ref().and_then(|c| c.rect).is_some_and(|r| r.contains(at));
        ctx.run_ui(input, |ui| s.sheet_marks_draw(ui.painter(), xf, 0, Some((!over).then_some(at)))).textures_delta.clear();
    }
}

#[test]
fn a_card_opens_on_its_mark_and_its_buttons_work() {
    let (ctx, mut s) = sheet();
    settle(&ctx, &mut s);
    let at = pin(&s, "1");
    let xf = view::Xf { screen: pos2(500.0, 400.0), centre: pos2(at.x as f32 / MIL as f32, at.y as f32 / MIL as f32), zoom: 0.4 };
    let ring = xf.p(at);
    let start = Instant::now();
    while s.sheet_marks.card.as_ref().is_none_or(|c| c.rect.is_none()) {
        assert!(start.elapsed() < Duration::from_secs(20), "no card");
        point_at(&ctx, &mut s, &xf, ring, false);
    }
    let card = s.sheet_marks.card.as_ref().unwrap();
    assert!(card.fixes[0].contains("No ERC") && !card.fixes[0].contains("sch."), "{:?}", card.fixes);
    let rect = card.rect.unwrap();
    // Moving onto the card keeps it; Report Mode is the button to the right.
    let (waive, report) = (rect.left_bottom() + vec2(50.0, -26.0), rect.left_bottom() + vec2(170.0, -26.0));
    point_at(&ctx, &mut s, &xf, report, true);
    assert!(s.project_options.is_some(), "the window opens on the check");
    s.project_options = None;
    while s.sheet_marks.card.as_ref().is_none_or(|c| c.rect.is_none()) {
        point_at(&ctx, &mut s, &xf, ring, false);
    }
    point_at(&ctx, &mut s, &xf, waive, true);
    settle(&ctx, &mut s);
    assert_eq!(shapes_of(&s, "unconnected_pin").len(), 1, "the marker waives it");
    point_at(&ctx, &mut s, &xf, pos2(1200.0, 900.0), false);
    assert!(s.sheet_marks.card.is_none());
}

/// The box of a selected net label and the wavy line under it never meet, however far the sheet is zoomed.
#[test]
fn the_wavy_line_is_clear_of_a_selected_labels_box() {
    for zoom in [0.05, 0.15, 0.24, 0.3, 0.4, 0.64, 1.0, 2.0, 5.0] {
        let xf = view::Xf { screen: pos2(400.0, 400.0), centre: Pos2::ZERO, zoom };
        // PWR_K in the default 1.8 mm, from its connection point to the tops of its letters.
        let r = Box2::new(Point { x: 0, y: 0 }, Point { x: 6_000_000, y: 1_500_000 });
        let shapes = view::scene(|p| view::text_mark(p, &xf, r, Color32::BLUE));
        let mark = shapes.iter().find_map(|s| if let egui::Shape::Rect(r) = s { Some(r.rect.expand(r.stroke.width)) } else { None }).unwrap();
        let (k, line) = (size(&xf), wave(&xf, &r, false).0.y);
        let top = line - 2.2 * k - 0.8 * k.max(0.8);
        assert!(mark.bottom() < top, "zoom {zoom}: the box ends at {} and the line begins at {top}", mark.bottom());
    }
}
