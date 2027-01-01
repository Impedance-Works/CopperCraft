//! Tuning previews are worked out off the window's thread.

use super::super::DocKind;
use super::*;
use coppercraft_model::geom::pt;
use serde_json::json;
use std::sync::{Arc, Mutex};

const TOL: Coord = 100_000;

/// A 40 mm track of net A to be lengthened to 45 mm, with the first click made.
fn tuning() -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("new project has a board");
    for (name, x) in [("a", "0mm"), ("b", "40mm")] {
        s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "0mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
    }
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["40mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    assert!(s.tune_tool("pcb.route.tune_length"));
    let Tool::Tune(t) = &mut s.tool else { panic!("the tuning tool") };
    t.target = "45mm".into();
    assert!(s.tune_click(pt(10_000_000, 0), Click::Left, TOL));
    s
}

fn tool(s: &Shell) -> &Tune {
    let Tool::Tune(t) = &s.tool else { panic!("the tuning tool") };
    t
}

fn preview(s: &Shell, at: Point) -> Option<Preview> {
    s.tune_preview(tool(s), at)
}

/// Holds every preview thread until the lock is let go, and stops the window waiting for them.
/// A window that did wait on its own thread would never come back from the calls in these tests.
fn hold(s: &mut Shell) -> Arc<Mutex<()>> {
    let lock = Arc::new(Mutex::new(()));
    s.tune.hold = Some(lock.clone());
    s.tune.wait.0 = std::time::Duration::ZERO;
    lock
}

/// `ask` again each "frame" until it says the answer is in.
fn frames<T>(mut ask: impl FnMut() -> Option<T>) -> T {
    let start = std::time::Instant::now();
    loop {
        if let Some(v) = ask() {
            return v;
        }
        assert!(start.elapsed().as_secs() < 60, "the preview never came");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// The preview for the cursor at `at`, once it is the one made for it.
fn settled(s: &Shell, at: Point) -> Preview {
    frames(|| {
        let v = preview(s, at)?;
        tool(s).preview.borrow().as_ref().is_some_and(|(k, _)| k.at == at && k.revision.0 == s.session.edits && k.target == tool(s).target).then_some(v)
    })
}

const LEFT: Point = Point { x: 30_000_000, y: 3_000_000 };
const RIGHT: Point = Point { x: 30_000_000, y: -3_000_000 };

#[test]
fn the_pointer_and_a_right_drag_go_on_while_a_preview_is_worked_out() {
    let mut s = tuning();
    let lock = hold(&mut s);
    let held = lock.lock().unwrap();
    assert_eq!(preview(&s, LEFT), None, "nothing to draw yet");
    assert_eq!(preview(&s, RIGHT), None, "the pointer moved on");

    let ctx = egui::Context::default();
    let frame = |s: &mut Shell, events| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| s.canvas(ui, false));
        out.textures_delta.clear();
    };
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    let (from, to) = (egui::pos2(300.0, 300.0), egui::pos2(380.0, 340.0));
    frame(&mut s, vec![]);
    frame(&mut s, vec![egui::Event::PointerMoved(from)]);
    frame(&mut s, vec![]);
    let centre = s.docs[s.active].centre;
    frame(&mut s, vec![button(from, true)]);
    frame(&mut s, vec![egui::Event::PointerMoved(to)]);
    frame(&mut s, vec![button(to, false)]);
    frame(&mut s, vec![]);
    assert_ne!(s.docs[s.active].centre, centre, "the view was dragged");
    assert!(tool(&s).start.is_some(), "a right-drag is not the right-click that drops the start");
    drop(held);
}

#[test]
fn the_newest_cursor_wins_and_the_last_preview_stands_in_meanwhile() {
    let mut s = tuning();
    let first = preview(&s, LEFT).expect("a preview");
    assert!(first.error.is_none() && !first.paths.is_empty(), "{:?}", first.error);
    let lock = hold(&mut s);
    let held = lock.lock().unwrap();
    assert_eq!(preview(&s, RIGHT).as_ref(), Some(&first), "drawn until the new one is in");
    assert_eq!(preview(&s, pt(35_000_000, -3_000_000)).as_ref(), Some(&first));
    drop(held);
    // The one being made is taken in, then the cursor's own is made.
    let last = settled(&s, pt(35_000_000, -3_000_000));
    assert_ne!(last.side, first.side);
}

#[test]
fn a_preview_of_other_settings_or_of_an_older_board_is_not_drawn() {
    let mut s = tuning();
    preview(&s, LEFT).expect("a preview");
    let lock = hold(&mut s);
    let held = lock.lock().unwrap();
    let Tool::Tune(t) = &mut s.tool else { panic!("the tuning tool") };
    t.target = "50mm".into();
    assert_eq!(preview(&s, LEFT), None, "made for another target");
    let Tool::Tune(t) = &mut s.tool else { panic!("the tuning tool") };
    t.target = "45mm".into();
    s.session.run("pcb.place.pad", json!({"board": 0, "name": "c", "at": ["10mm", "20mm"], "size": ["1mm", "1mm"], "shape": "round"})).unwrap();
    assert_eq!(preview(&s, LEFT), None, "made before the board changed");
    drop(held);
    // Nor when it comes in late: the first one in is of the board as it is.
    let now = frames(|| preview(&s, LEFT));
    assert_eq!(tool(&s).preview.borrow().as_ref().map(|(k, _)| k.revision.0), Some(s.session.edits), "{now:?}");
}

#[test]
fn the_second_click_keeps_what_the_command_makes_for_that_point() {
    for at in [LEFT, RIGHT] {
        let mut s = tuning();
        // A preview for the other side is what shows while this point's is still being made.
        let other = if at == LEFT { RIGHT } else { LEFT };
        preview(&s, other).expect("a preview");
        let mut by_command = s.session.clone();
        let t = tool(&s);
        let start = t.start.clone().expect("the first click");
        let side = Some(if at == LEFT { 1 } else { -1 });
        let params = tune_params(&s.session.project.boards[0], t, &start, at, side);
        by_command.run("pcb.route.tune_length", params).unwrap();
        let lock = hold(&mut s);
        let held = lock.lock().unwrap();
        preview(&s, at);
        assert!(s.tune_click(at, Click::Left, TOL));
        assert_eq!(s.session.project.boards[0], by_command.project.boards[0]);
        drop(held);
    }
}

#[test]
fn a_picked_pattern_shows_as_it_stands_while_its_change_is_tried() {
    let mut s = tuning();
    assert!(s.tune_click(LEFT, Click::Left, TOL));
    let id = s.session.project.boards[0].tunings.first().expect("a pattern").id.0;
    let mut e = Edit::new(0, id, s.session.project.boards[0].tuning(Id(id)).expect("it").settings.clone());
    let lock = hold(&mut s);
    let held = lock.lock().unwrap();
    e.set_target(47_000_000);
    let shown = s.edit_preview(&e);
    assert!(shown.pending && !shown.paths.is_empty(), "the pattern as it stands");
    drop(held);
    let made = frames(|| Some(s.edit_preview(&e)).filter(|v| !v.pending));
    assert_eq!(made.target, Some(47_000_000), "{:?}", made.error);
}
