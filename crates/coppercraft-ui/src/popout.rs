//! Things that can leave the main window for a window of their own: dialogs (shell/dialog.rs) and
//! documents (shell/doc_windows.rs).
//! Dragged past the edge of the main window, a thing opens in its own window where it is let go; a
//! button does the same and puts it back. egui keeps drawing it in the main window's pass, so the
//! code that draws it need not know. Where there can be only one window
//! ([`possible`] is false, also in a headless run) nothing can leave.

use egui::{Context, Id, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2};

/// The place of something that is in its own window.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Out {
    /// Its top left corner on the desktop, where the system tells (Wayland does not).
    at: Option<Pos2>,
    size: Vec2,
}

impl Out {
    /// Over the place `rect` has in the main window.
    pub fn over(ctx: &Context, rect: Rect) -> Self {
        Self { at: ctx.input(|i| i.viewport().inner_rect).map(|main| main.min + rect.min.to_vec2()), size: rect.size() }
    }
}

/// Whether this run can have a second window.
pub fn possible(ctx: &Context) -> bool {
    !ctx.embed_viewports()
}

/// Follow a drag of something in the main window by its handle: says so while letting go would open
/// its own window, and gives that window's place when it is let go. `size` is the thing's size.
pub fn dragged_out(ctx: &Context, handle: &Response, size: Vec2) -> Option<Out> {
    if !possible(ctx) || !(handle.dragged() || handle.drag_stopped()) {
        return None;
    }
    let main = ctx.viewport_rect();
    let pointer = ctx.pointer_interact_pos().filter(|p| !main.contains(*p))?;
    if handle.drag_stopped() {
        // The pointer is left on the new window's title bar.
        return Some(Out::over(ctx, Rect::from_min_size(pointer - vec2((size.x * 0.5).min(200.0), 0.0), size)));
    }
    let t = solidcraft_theme::Tokens::get();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("popout_hint")));
    let text = p.layout_no_wrap("Let go to open it in its own window".into(), egui::FontId::proportional(14.0), t.text);
    let inside = main.shrink2(text.size() * 0.5 + Vec2::splat(20.0));
    let rect = Rect::from_center_size(inside.clamp(pointer), text.size());
    p.rect(rect.expand(8.0), 6, t.dialog_bg, Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
    p.galley(rect.min, text, t.text);
    None
}

/// The button that moves something out of the main window, or back when it is `out`.
pub fn button(ui: &mut Ui, id: Id, rect: Rect, out: bool) -> bool {
    let hint = if out { "Put it back in the main window" } else { "Open it in its own window" };
    let r = ui.interact(rect, id.with("popout"), Sense::click()).on_hover_text(hint);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, hint));
    let t = solidcraft_theme::Tokens::get();
    let ink = Stroke::new(1.4, if r.hovered() { t.text } else { t.text_dim });
    let (c, p) = (rect.center(), ui.painter());
    let at = |x: f32, y: f32| pos2(c.x + x, c.y + y);
    // A window, and an arrow out of it or into it.
    p.line(vec![at(-1.0, -5.0), at(-5.0, -5.0), at(-5.0, 5.0), at(5.0, 5.0), at(5.0, 1.0)], ink);
    p.line(vec![at(-1.0, 1.0), at(5.0, -5.0)], ink);
    p.line(if out { vec![at(-1.0, -3.0), at(-1.0, 1.0), at(3.0, 1.0)] } else { vec![at(1.0, -5.0), at(5.0, -5.0), at(5.0, -1.0)] }, ink);
    r.clicked()
}

fn busy(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(Id::unique("popout_busy"))).unwrap_or(false)
}

/// Whether a task holds the design: its popup covers only the main window, so the others take no
/// input meanwhile.
pub fn set_busy(ctx: &Context, busy: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("popout_busy"), busy));
}

/// A window of its own for `content`; true when the user closed it with the system's button. With
/// `above` it stays above the main window, as a dialog must.
pub fn window(ctx: &Context, id: Id, title: &str, out: Out, above: bool, mut content: impl FnMut(&mut Ui)) -> bool {
    let mut builder = ViewportBuilder::default().with_title(title).with_inner_size(out.size).with_min_inner_size(out.size.min(vec2(320.0, 160.0)));
    if let Some(at) = out.at {
        builder = builder.with_position(at);
    }
    if above {
        builder = builder.with_native_owner(ViewportId::ROOT).with_minimize_button(false);
    }
    let mut closed = false;
    ctx.show_viewport_immediate(ViewportId::from_hash_of(id), builder, |ui, _| {
        if busy(ui.ctx()) {
            ui.disable();
        }
        content(ui);
        closed |= ui.input(|i| i.viewport().close_requested());
    });
    closed
}

/// Where a dialog is, kept while it is shown in every pass: closed and opened again, it is back in
/// the main window.
#[derive(Clone, Copy)]
struct Kept {
    out: Out,
    pass: u64,
}

fn pass(ctx: &Context) -> u64 {
    ctx.cumulative_pass_nr_for(ViewportId::ROOT)
}

/// The own window of the dialog `id`, if it is in one. Call once a pass.
pub fn kept(ctx: &Context, id: Id) -> Option<Out> {
    let k: Kept = ctx.data(|d| d.get_temp(id.with("out")))?;
    let out = (k.pass + 1 >= pass(ctx)).then_some(k.out);
    keep(ctx, id, out);
    out
}

/// A dialog is drawn in the main window this pass. One `opening` there while a document's window is
/// worked in brings the main window forward, or it could open unseen behind that one.
pub fn in_main(ctx: &Context, opening: bool) {
    if ctx.viewport_id() != ViewportId::ROOT {
        return;
    }
    let pass = pass(ctx);
    ctx.data_mut(|d| d.insert_temp(Id::unique("popout_in_main"), pass));
    if opening && ctx.input(|i| i.raw.viewports.iter().any(|(id, v)| *id != ViewportId::ROOT && v.focused == Some(true))) {
        bring_up(ctx, ViewportId::ROOT);
    }
}

/// Whether the main window had a dialog in the last pass.
pub fn dialog_in_main(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<u64>(Id::unique("popout_in_main"))).is_some_and(|at| at + 1 >= pass(ctx))
}

/// Move the dialog `id` out to a window of its own, or back.
pub fn keep(ctx: &Context, id: Id, out: Option<Out>) {
    let pass = pass(ctx);
    ctx.data_mut(|d| match out {
        Some(out) => drop(d.insert_temp(id.with("out"), Kept { out, pass })),
        None => d.remove::<Kept>(id.with("out")),
    });
}

/// Put a window in front, from the dock or taskbar if need be.
pub fn bring_up(ctx: &Context, window: ViewportId) {
    ctx.send_viewport_cmd_to(window, ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd_to(window, ViewportCommand::Focus);
    ctx.request_repaint_of(window);
}

#[cfg(any(test, feature = "test-helpers"))]
pub mod fake {
    //! Stand-ins for the system's windows: each viewport is drawn at once, without a real window.

    use egui::{Context, Event, RawInput, Rect, ViewportEvent, ViewportId, ViewportInfo, pos2, vec2};
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct Seen {
        pub title: String,
        pub rect: Option<Rect>,
        /// The text it painted, and how many shapes in all.
        pub text: Vec<(String, Rect)>,
        pub shapes: usize,
    }

    thread_local! {
        static SEEN: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
        static SEND: RefCell<(Vec<Event>, bool)> = const { RefCell::new((Vec::new(), false)) };
    }

    pub const MAIN: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1600.0, 1000.0));

    fn collect(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.galley.rect.translate(t.pos.to_vec2()))),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }

    pub fn text(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
        let mut out = Vec::new();
        shapes.iter().for_each(|s| collect(&s.shape, &mut out));
        out
    }

    /// A context whose main window is at (100, 50) on the desktop, and which can have more windows.
    pub fn context() -> Context {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
            let size = viewport.builder.inner_size.unwrap_or(vec2(400.0, 300.0));
            let (events, close) = SEND.take();
            let info = ViewportInfo { events: if close { vec![ViewportEvent::Close] } else { vec![] }, ..Default::default() };
            let id = viewport.ids.this;
            let input = RawInput { viewport_id: id, viewports: [(id, info)].into_iter().collect(), screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            out.textures_delta.clear();
            let rect = viewport.builder.position.map(|p| Rect::from_min_size(p, size));
            SEEN.with_borrow_mut(|s| s.push(Seen { title: viewport.builder.title.clone().unwrap_or_default(), rect, text: text(&out.shapes), shapes: out.shapes.len() }));
        });
        ctx
    }

    /// The input of one pass of the main window, which is asked to close with `close`.
    pub fn main(events: Vec<Event>, close: bool) -> RawInput {
        let info = ViewportInfo { inner_rect: Some(MAIN.translate(vec2(100.0, 50.0))), events: if close { vec![ViewportEvent::Close] } else { vec![] }, ..Default::default() };
        RawInput { viewports: [(ViewportId::ROOT, info)].into_iter().collect(), screen_rect: Some(MAIN), events, ..Default::default() }
    }

    /// What the next own window drawn is sent.
    pub fn send(events: Vec<Event>, close: bool) {
        SEND.set((events, close));
    }

    /// One pass of the main window: its text, and the other windows drawn in it.
    pub fn pass(ctx: &Context, events: Vec<Event>, draw: impl FnMut(&mut egui::Ui)) -> (Vec<(String, Rect)>, Vec<Seen>) {
        SEEN.take();
        let mut out = ctx.run_ui(main(events, false), draw);
        out.textures_delta.clear();
        (text(&out.shapes), SEEN.take())
    }

    pub fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
    }

    /// The events of a primary-button drag, one pass each.
    pub fn drag(from: egui::Pos2, to: egui::Pos2) -> Vec<Vec<Event>> {
        use egui::PointerButton::Primary;
        vec![vec![Event::PointerMoved(from)], vec![button(from, Primary, true)], vec![Event::PointerMoved(from.lerp(to, 0.5))], vec![Event::PointerMoved(to)], vec![button(to, Primary, false)], vec![]]
    }

    /// The events of a click, one pass each.
    pub fn click(at: egui::Pos2) -> Vec<Vec<Event>> {
        drag(at, at)
    }
}

#[cfg(test)]
mod tests {
    use super::super::popup as dialog;
    use super::*;
    use egui::Event;

    /// One pass of a test dialog called "Rules".
    fn dialog(ctx: &Context, open: &mut bool, events: Vec<Event>) -> (Vec<(String, Rect)>, Vec<fake::Seen>) {
        fake::pass(ctx, events, |ui| {
            if *open {
                let popup = dialog::Popup { id: "rules", title: "Rules", subtitle: "", size: dialog::Size::Small };
                let shown = popup.show(ui.ctx(), |ui, part| {
                    if part == dialog::Part::Body {
                        ui.label("the rules");
                    }
                });
                *open = !shown.close;
            }
        })
    }

    fn at(text: &[(String, Rect)], what: &str) -> Option<Rect> {
        text.iter().find(|t| t.0 == what).map(|t| t.1)
    }

    fn opened(ctx: &Context) -> Rect {
        let mut open = true;
        dialog(ctx, &mut open, vec![]);
        dialog(ctx, &mut open, vec![]);
        at(&dialog(ctx, &mut open, vec![]).0, "Rules").expect("the dialog in the main window")
    }

    #[test]
    fn a_dialog_dragged_past_the_edge_gets_its_own_window_there_and_can_go_back() {
        let ctx = fake::context();
        let mut open = true;
        let title = opened(&ctx).center();
        let to = pos2(fake::MAIN.right() + 500.0, 300.0);
        let mut hinted = false;
        for events in fake::drag(title, to) {
            hinted |= at(&dialog(&ctx, &mut open, events).0, "Let go to open it in its own window").is_some();
        }
        assert!(hinted, "says what letting go does");
        let (main, own) = dialog(&ctx, &mut open, vec![]);
        assert!(at(&main, "the rules").is_none() && at(&own[0].text, "the rules").is_some(), "only in its own window");
        assert_eq!(own[0].title, "Rules");
        let desktop = to + vec2(100.0, 50.0);
        assert!(own[0].rect.unwrap().expand(1.0).contains(desktop), "opens where it was let go: {:?}", own[0].rect);
        // The button beside its close button puts it back, in the middle.
        let back = pos2(own[0].rect.unwrap().width() - 58.0, 22.0);
        set_busy(&ctx, true);
        for events in fake::click(back) {
            fake::send(events, false);
            dialog(&ctx, &mut open, vec![]);
        }
        fake::send(vec![], false);
        assert_eq!(dialog(&ctx, &mut open, vec![]).1.len(), 1, "it takes no click while a task runs");
        set_busy(&ctx, false);
        for events in fake::click(back) {
            fake::send(events, false);
            dialog(&ctx, &mut open, vec![]);
        }
        fake::send(vec![], false);
        assert!(open && dialog(&ctx, &mut open, vec![]).1.is_empty());
        assert!((opened(&ctx).center() - title).length() < 2.0);
    }

    #[test]
    fn the_title_button_moves_a_dialog_out_and_closing_that_window_closes_the_dialog() {
        let ctx = fake::context();
        let mut open = true;
        opened(&ctx);
        let out = ctx.read_response(Id::unique(("popup", "rules")).with("popout")).expect("the button").rect;
        for events in fake::click(out.center()) {
            dialog(&ctx, &mut open, events);
        }
        assert!(open && dialog(&ctx, &mut open, vec![]).1.len() == 1);
        fake::send(vec![], true);
        dialog(&ctx, &mut open, vec![]);
        assert!(!open, "closed");
        dialog(&ctx, &mut open, vec![]);
        dialog(&ctx, &mut open, vec![]);
        open = true;
        assert!(dialog(&ctx, &mut open, vec![]).1.is_empty(), "opened again it is in the main window");
    }

    #[test]
    fn a_drag_inside_or_a_system_with_one_window_keeps_the_dialog() {
        for (embed, to) in [(false, pos2(300.0, 300.0)), (true, pos2(2100.0, 300.0))] {
            let ctx = fake::context();
            ctx.set_embed_viewports(embed);
            let mut open = true;
            let title = opened(&ctx).center();
            for events in fake::drag(title, to) {
                dialog(&ctx, &mut open, events);
            }
            let (main, own) = dialog(&ctx, &mut open, vec![]);
            assert!(own.is_empty() && at(&main, "the rules").is_some(), "embed {embed}");
        }
    }

    #[test]
    fn a_popup_leaves_by_its_button_and_its_keys_work_there() {
        let ctx = fake::context();
        let popup = dialog::Popup { id: "out", title: "Pop", subtitle: "", size: dialog::Size::Small };
        let mut shown = Vec::new();
        let mut frame = |events| {
            let mut s = None;
            let r = fake::pass(&ctx, events, |ui| s = Some(popup.show(ui.ctx(), |ui, part| if matches!(part, dialog::Part::Body) { ui.label("body"); })));
            shown.push(s.unwrap().close);
            r
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let r = ctx.read_response(Id::unique(("popup", "out")).with("popout")).expect("the button").rect;
        for events in fake::click(r.center()) {
            frame(events);
        }
        assert!(at(&frame(vec![]).1[0].text, "body").is_some());
        fake::send(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }], false);
        frame(vec![]);
        assert_eq!(shown.last(), Some(&true), "Esc in its window closes it");
        assert!(!shown[..shown.len() - 1].contains(&true));
    }
}
