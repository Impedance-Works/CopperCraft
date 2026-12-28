//! The Shell beside a dialog: what is in [`super::popout`] needs no Shell, so this is apart.

use super::popout::{Out, fake, keep};
use super::Shell;
use egui::{Event, Id, vec2};
use serde_json::json;

/// Design Rules open, in the main window or its own: the board under it pans, zooms and selects.
#[test]
fn the_board_works_while_design_rules_is_open() {
    for out in [false, true] {
        let ctx = fake::context();
        let mut shell = Shell::new(&ctx, None);
        shell.engine("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "100mm"]})).expect("a board");
        shell.engine("pcb.place.fill", json!({"layer": "Top Layer", "a": ["2mm", "2mm"], "b": ["58mm", "98mm"]})).expect("a fill");
        shell.rebuild_docs();
        shell.active = shell.docs.iter().position(|d| d.kind == super::DocKind::Pcb).unwrap();
        shell.open_rules_editor(0);
        let frame = |shell: &mut Shell, events| {
            fake::pass(&ctx, events, |ui| {
                shell.docks(ui, |shell, ui, _, blocked| shell.canvas(ui, blocked));
                shell.rules_editor(ui.ctx());
            })
        };
        for _ in 0..200 {
            frame(&mut shell, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let id = Id::unique(("popup", "pcb_rules_editor"));
        if out {
            keep(&ctx, id, Some(Out::over(&ctx, fake::MAIN.shrink(200.0))));
        }
        assert_eq!(frame(&mut shell, vec![]).1.len(), usize::from(out));
        let free = super::docking::uncovered().unwrap();
        // The window is 800 tall in the middle of 1000: the (tall, narrow) board shows under it.
        let on = if out { free.center() } else { egui::pos2(free.center().x, 930.0) };
        let (zoom, centre) = (shell.docs[shell.active].zoom, shell.docs[shell.active].centre);
        for events in fake::click(on) {
            frame(&mut shell, events);
        }
        assert!(!shell.session.selection.is_empty(), "out {out}: a click selects");
        use egui::PointerButton::Secondary;
        for events in [vec![fake::button(on, Secondary, true)], vec![Event::PointerMoved(on + vec2(60.0, 0.0))], vec![fake::button(on + vec2(60.0, 0.0), Secondary, false)]] {
            frame(&mut shell, events);
        }
        assert_ne!(shell.docs[shell.active].centre, centre, "out {out}: a right drag pans");
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 5.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: Default::default() };
        frame(&mut shell, vec![Event::PointerMoved(on), wheel]);
        assert_ne!(shell.docs[shell.active].zoom, zoom, "out {out}: the wheel zooms");
    }
}
