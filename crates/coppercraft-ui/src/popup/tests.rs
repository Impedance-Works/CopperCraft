//! The shared popup.

#[test]
fn sizes_are_standard_and_capped_by_the_window() {
    use super::Size;
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2000.0, 1400.0))), ..Default::default() }, |_| {});
    out.textures_delta.clear();
    assert_eq!(Size::Small.of(&ctx), egui::vec2(420.0, 200.0));
    assert_eq!(Size::Large.of(&ctx), egui::vec2(1000.0, 680.0));
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() }, |_| {});
    out.textures_delta.clear();
    assert_eq!(Size::Large.of(&ctx), egui::vec2(720.0, 540.0));
}

/// A dialog opens in the middle each time: not where an earlier session left it, and still in
/// the middle when its content makes it grow. Once pressed it stays where the user puts it.
#[test]
fn dialogs_open_centred_whatever_egui_remembers() {
    use egui::{Event, Pos2, Rect, pos2, vec2};
    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 1000.0));
    let id = egui::Id::unique(("popup", "centre_test"));
    let frame = |ctx: &egui::Context, body: egui::Vec2, events: Vec<Event>| {
        let mut rect = Rect::NOTHING;
        let input = egui::RawInput { screen_rect: Some(SCREEN), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let popup = super::Popup { id: "centre_test", title: "Rules", subtitle: "", size: super::Size::Small };
            rect = popup.show(ui.ctx(), |ui, part| if part == super::Part::Body { ui.set_min_size(body) }).rect;
        });
        out.textures_delta.clear();
        rect
    };
    let middle = |r: Rect| (r.center() - SCREEN.center()).length() < 2.0;
    let small = vec2(300.0, 200.0);
    let ctx = egui::Context::default();
    // What a restart restores: a place, and no size.
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(SCREEN), ..Default::default() }, |ui| {
        let old = egui::Window::new("old").id(id).order(egui::Order::Foreground).current_pos(pos2(20.0, 20.0));
        old.show(ui.ctx(), |ui| ui.label("x"));
    });
    out.textures_delta.clear();
    let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
    out.textures_delta.clear();
    for _ in 0..3 {
        let r = frame(&ctx, small, vec![]);
        assert!(middle(r), "opened at {r:?}");
    }
    let grown = vec2(300.0, 600.0);
    let r = (0..3).map(|_| frame(&ctx, grown, vec![])).last().unwrap();
    assert!(middle(r) && r.height() >= 600.0, "grew to {r:?}");

    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let title = r.center_top() + vec2(0.0, 12.0);
    frame(&ctx, grown, vec![Event::PointerMoved(title)]);
    frame(&ctx, grown, vec![button(title, true)]);
    let to = title + vec2(-150.0, 60.0);
    frame(&ctx, grown, vec![Event::PointerMoved(to)]);
    frame(&ctx, grown, vec![button(to, false)]);
    let moved = frame(&ctx, grown, vec![]);
    assert!((moved.min - r.min - vec2(-150.0, 60.0)).length() < 2.0, "dragged from {r:?} to {moved:?}");
    // Closed and opened again: the middle.
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(SCREEN), ..Default::default() }, |_| {});
    out.textures_delta.clear();
    let r = (0..3).map(|_| frame(&ctx, grown, vec![])).last().unwrap();
    assert!(middle(r), "opened again at {r:?}");
}

fn frame_with(ctx: &egui::Context, events: Vec<egui::Event>, popup: &super::Popup, modal: bool) -> (super::Shown, Vec<super::Part>) {
    let mut shown = super::UNSHOWN;
    let mut parts = vec![];
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        let body = |ui: &mut egui::Ui, part| {
            parts.push(part);
            ui.label("x");
        };
        shown = if modal { popup.show_modal(ui.ctx(), body) } else { popup.show(ui.ctx(), body) };
    });
    out.textures_delta.clear();
    (shown, parts)
}

/// A popup draws body, buttons and status, keeps its size, and turns Esc and Enter into
/// cancel and the main action.
#[test]
fn a_popup_has_three_parts_and_answers_esc_and_enter() {
    use super::{Part, Popup, Size};
    let key = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
    for modal in [false, true] {
        let ctx = egui::Context::default();
        let popup = Popup { id: "t", title: "Title", subtitle: "sub", size: Size::Large };
        let mut last = frame_with(&ctx, vec![], &popup, modal);
        for _ in 0..3 {
            last = frame_with(&ctx, vec![], &popup, modal);
        }
        assert_eq!(last.1, [Part::Body, Part::Buttons, Part::Status], "modal {modal}");
        assert!(!last.0.close && !last.0.enter);
        let size = last.0.rect.size();
        assert!((size.x - 1000.0).abs() < 8.0 && (size.y - 680.0).abs() < 8.0, "modal {modal}: {size:?}");
        assert!(frame_with(&ctx, key(egui::Key::Escape), &popup, modal).0.close, "Esc, modal {modal}");
        assert!(frame_with(&ctx, key(egui::Key::Enter), &popup, modal).0.enter, "Enter, modal {modal}");
    }
    let ctx = egui::Context::default();
    let small = Popup { id: "s", title: "Title", subtitle: "", size: Size::Small };
    frame_with(&ctx, vec![], &small, true);
    let rect = frame_with(&ctx, vec![], &small, true).0.rect;
    assert!(rect.height() < 200.0, "a small popup fits its content: {rect:?}");
}

fn enter() -> egui::Event {
    egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
}

/// Enter in a box of several lines starts a line; in a box of one line it is the main action;
/// in a box beside the popup it is that box's.
#[test]
fn enter_belongs_to_the_text_being_typed() {
    use super::{Part, Popup, Size, super::popout::fake};
    for (lines, beside, main) in [(true, false, false), (false, false, true), (false, true, false)] {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("typed");
        let mut text = String::from("a");
        let mut frame = |events, focus: bool| {
            let mut enter = false;
            fake::pass(&ctx, events, |ui| {
                let mut edit = |ui: &mut egui::Ui| {
                    let e = if lines { egui::TextEdit::multiline(&mut text) } else { egui::TextEdit::singleline(&mut text) };
                    let r = ui.add(e.id(id));
                    if focus {
                        r.request_focus();
                    }
                };
                if beside {
                    edit(ui);
                }
                enter = Popup { id: "typing", title: "T", subtitle: "", size: Size::Medium }.show(ui.ctx(), |ui, part| {
                    if part == Part::Body && !beside {
                        edit(ui);
                    }
                }).enter;
            });
            enter
        };
        frame(vec![], true);
        frame(vec![], false);
        assert_eq!(frame(vec![enter()], false), main, "lines {lines}, beside {beside}");
        assert_eq!(text.contains('\n'), lines);
    }
}

/// The keys go to the popup opened or pressed last, and to the board once the board is pressed.
#[test]
fn the_keys_go_to_the_popup_in_front() {
    use super::{Popup, Size, super::popout::fake};
    let ctx = egui::Context::default();
    let frame = |events: Vec<egui::Event>, two: bool| {
        let mut got = [false; 2];
        let mut at = [egui::Rect::NOTHING; 2];
        fake::pass(&ctx, events, |ui| {
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
            for (i, (id, size)) in [("first", Size::Large), ("second", Size::Small)].into_iter().enumerate().take(1 + usize::from(two)) {
                let shown = Popup { id, title: id, subtitle: "", size }.show(ui.ctx(), |ui, _| drop(ui.label("x")));
                (got[i], at[i]) = (shown.enter, shown.rect);
            }
        });
        (got, at)
    };
    frame(vec![], false);
    frame(vec![], true);
    let at = frame(vec![], true).1;
    assert_eq!(frame(vec![enter()], true).0, [false, true], "the one opened last");
    let press = |p| fake::click(p).into_iter().for_each(|e| drop(frame(e, true)));
    press(at[0].left_top() + egui::vec2(60.0, 200.0));
    assert_eq!(frame(vec![enter()], true).0, [true, false], "the one pressed");
    press(egui::pos2(10.0, 10.0));
    assert_eq!(frame(vec![enter()], true).0, [false, false], "the board");
    frame(vec![], false);
    frame(vec![], true);
    assert_eq!(frame(vec![enter()], true).0, [false, true]);
    frame(vec![], false);
    frame(vec![], false);
    assert_eq!(frame(vec![enter()], false).0, [true, false], "the one left");
}
