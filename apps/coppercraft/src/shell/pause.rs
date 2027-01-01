//! Tab with a tool in hand pauses it, as in Altium: what is under way stays where it is while
//! Properties is edited, under an overlay whose button carries on. Every tool shares this pause.

use super::Shell;
use super::tools::Tool;
use crate::view;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::Layer;
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, vec2};

const RADIUS: f32 = 36.0;

/// The middle of the drawing that no panel covers, where the button sits.
fn middle(rect: Rect) -> egui::Pos2 {
    super::docking::uncovered().map(|f| f.intersect(rect)).filter(|f| f.width() > 80.0 && f.height() > 80.0).unwrap_or(rect).center()
}

impl Shell {
    /// A tool that Tab can pause is in hand. An object held by the mouse button is not one: its
    /// release would come while paused.
    pub(super) fn can_pause(&self) -> bool {
        self.tool != Tool::Select || self.opts.carry != 0 || self.st.tool.is_some()
    }

    /// The pointer on the drawing, for every tool. While paused it stays where Tab was pressed.
    pub(super) fn pointer(&mut self, resp: &egui::Response, xf: &view::Xf) -> Option<Point> {
        let raw = self.dev.cursor.or_else(|| resp.hover_pos().map(|s| xf.world(s)));
        if !self.opts.paused || self.opts.pointer.is_none() {
            self.opts.pointer = raw.or(self.opts.pointer);
        }
        if self.opts.paused { self.opts.pointer } else { raw }
    }

    /// Carry on after a pause. A layer picked meanwhile for the track applies now.
    pub(super) fn resume_tool(&mut self) {
        let layer = self.opts.paused_layer;
        if self.opts.resume() && let Some(n) = layer {
            self.route_layer_to(|_| n);
        }
    }

    /// Enter or Esc, or Tab outside a field, carries on. True when it did. Esc does no more than
    /// that, so what is under way stays; with a list open it closes the list, as anywhere.
    pub(super) fn pause_keys(&mut self, ctx: &egui::Context) -> bool {
        let (typing, list) = (ctx.text_edit_focused(), egui::Popup::is_any_open(ctx));
        let go = |e: &egui::Event| matches!(e, egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
            if *key == egui::Key::Enter || (*key == egui::Key::Escape && !list) || (*key == egui::Key::Tab && !typing && (!modifiers.any() || *modifiers == egui::Modifiers::COMMAND)));
        if !self.opts.paused || !ctx.input(|i| i.events.iter().any(go)) {
            return false;
        }
        self.resume_tool();
        ctx.memory_mut(|m| m.stop_text_input());
        // A value still being typed is kept, so the field must not read this Esc as dropping it.
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Escape, .. })));
        true
    }

    /// The layer of the track or pair under way.
    fn routing_layer(&self) -> Option<Layer> {
        self.live.as_ref().map(|l| l.route().layer()).or_else(|| self.live_pair.as_ref().map(|l| l.pair().target_layer()))
    }

    /// The copper layer the paused track carries on on, and every one there is.
    pub(super) fn route_layers(&self) -> (Option<u8>, Vec<(u8, &'static str)>) {
        let board = self.be_board();
        let copper = |l: Layer| if let Layer::Copper(n) = l && board.is_none_or(|b| coppercraft_model::copper::plane(b, l).is_none()) { Some(n) } else { None };
        let now = self.opts.paused_layer.or_else(|| copper(self.routing_layer().unwrap_or(self.layers[self.active_layer].id)));
        (now, self.layers.iter().filter_map(|l| Some((copper(l.id)?, l.name))).collect())
    }

    /// A layer picked in Properties: for a track under way it waits for the tool to carry on.
    pub(super) fn route_layer_picked(&mut self, n: u8) {
        let on = self.routing_layer();
        if on.is_none() {
            self.active_layer = self.layers.iter().position(|l| l.id == Layer::Copper(n)).unwrap_or(self.active_layer);
        } else if self.opts.paused {
            self.opts.paused_layer = (on != Some(Layer::Copper(n))).then_some(n);
        } else {
            self.route_layer_to(|_| n);
        }
    }

    /// Dim the drawing and show the button, over everything the tool drew.
    pub(super) fn pause_overlay(&mut self, ui: &mut egui::Ui, rect: Rect) {
        if !self.opts.paused {
            return;
        }
        let t = solidcraft_theme::Tokens::get();
        let p = ui.painter_at(rect);
        let c = middle(rect);
        p.rect_filled(rect, 0.0, Color32::from_black_alpha(130));
        let r = ui.interact(Rect::from_center_size(c, vec2(RADIUS, RADIUS) * 2.0), ui.scope_id().with("carry on"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        p.circle(c, RADIUS, if r.hovered() { t.accent } else { t.panel_header }, Stroke::new(2.0, t.accent));
        for x in [-9.0, 9.0] {
            p.rect_filled(Rect::from_center_size(c + vec2(x, 0.0), vec2(8.0, 28.0)), 2.0, t.text);
        }
        p.text(c + vec2(0.0, RADIUS + 12.0), Align2::CENTER_TOP, "Paused. Click or press Esc to carry on.", FontId::proportional(15.0), Color32::WHITE);
        if r.clicked() {
            self.resume_tool();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{DocKind, docking, focus::tests::Rig};
    use coppercraft_model::geom::{mm, pt};
    use egui::{Event, Key, Modifiers};

    fn button() -> egui::Pos2 {
        docking::uncovered().unwrap().center()
    }

    /// A track from (20, 20) with a corner at (30, 20), following the pointer.
    fn routing() -> Rig {
        let mut r = Rig::new(DocKind::Pcb);
        r.s.units_mm = true;
        r.s.dispatch("pcb.route.interactive");
        r.s.live_click(pt(mm(20.0), mm(20.0)), None);
        r.s.live_click(pt(mm(30.0), mm(20.0)), None);
        r.frame(vec![Event::PointerMoved(button() + vec2(60.0, 60.0))]);
        r.frame(vec![]);
        r
    }

    fn shown(r: &Rig) -> (Point, usize) {
        (r.s.live.as_ref().expect("still routing").end(), r.s.session.edits as usize)
    }

    /// Move, click, right-click and drag over the paused drawing, and press Space.
    fn fidget(r: &mut Rig) {
        for d in [vec2(-150.0, 90.0), vec2(170.0, -120.0)] {
            r.click(button() + d);
        }
        r.button(button() + vec2(-120.0, 80.0), true);
        r.frame(vec![Event::PointerMoved(button() + vec2(90.0, 120.0))]);
        r.button(button() + vec2(90.0, 120.0), false);
        r.press(Key::Space);
        assert!(r.s.opts.paused, "only the button, Enter, Esc and Tab carry on");
    }

    #[test]
    fn a_paused_track_stays_put_until_the_button_is_clicked() {
        let mut r = routing();
        let was = shown(&r);
        r.press(Key::Tab);
        assert!(r.s.opts.paused);
        assert!(!r.ctx.egui_wants_keyboard_input(), "Tab moved the keyboard into a panel");
        fidget(&mut r);
        assert_eq!(shown(&r), was);
        r.click(button());
        assert!(!r.s.opts.paused);
        r.frame(vec![Event::PointerMoved(button() + vec2(-100.0, 40.0))]);
        r.frame(vec![]);
        assert_ne!(shown(&r).0, was.0, "it follows the pointer again");
        for key in [Key::Enter, Key::Tab, Key::Escape] {
            r.press(Key::Tab);
            assert!(r.s.opts.paused);
            let was = shown(&r);
            r.press(key);
            assert!(!r.s.opts.paused && r.s.live.is_some(), "{key:?} carries on");
            assert_eq!(shown(&r), was, "{key:?} leaves the track as it was");
        }
        // Not paused any more, Esc ends the track as always.
        r.press(Key::Escape);
        assert!(r.s.live.is_none());
    }

    #[test]
    fn a_key_that_carries_on_keeps_the_width_being_typed() {
        for key in [Key::Enter, Key::Escape] {
            let mut r = routing();
            r.press(Key::Tab);
            r.edit("");
            let all = Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
            r.frame(vec![all, Event::Text("0.5mm".into())]);
            r.press(key);
            assert!(!r.s.opts.paused);
            assert_eq!(r.s.live.as_ref().expect("still routing").route().width(), mm(0.5), "{key:?}");
        }
    }

    /// Esc drops what is typed in a field, but while paused it carries on and keeps the value.
    #[test]
    fn esc_in_a_field_drops_the_value_unless_the_tool_is_paused() {
        for paused in [true, false] {
            let mut r = routing();
            let was = r.s.live.as_ref().unwrap().route().width();
            if paused {
                r.press(Key::Tab);
            }
            r.edit("");
            let all = Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
            r.frame(vec![all, Event::Text("0.5mm".into())]);
            r.press(Key::Escape);
            assert!(!r.s.opts.paused);
            let width = r.s.live.as_ref().expect("one Esc does not end the tool").route().width();
            assert_eq!(width, if paused { mm(0.5) } else { was }, "paused: {paused}");
            assert!(!r.ctx.egui_wants_keyboard_input());
        }
    }

    #[test]
    fn a_width_and_layer_changed_while_paused_apply_on_carrying_on() {
        let mut r = routing();
        r.press(Key::Tab);
        // Width is the first field of the routing tool's Properties.
        r.edit("");
        let all = Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
        r.frame(vec![all, Event::Text("0.5mm".into())]);
        r.s.route_layer_picked(1);
        assert_eq!(r.s.live.as_ref().unwrap().route().layer(), Layer::Copper(0), "the layer waits");
        r.click(button());
        assert!(!r.s.opts.paused);
        let l = r.s.live.as_ref().unwrap().route();
        assert_eq!((l.width(), l.layer()), (mm(0.5), Layer::Copper(1)));
    }

    #[test]
    fn wires_and_parts_pause_the_same_way() {
        for command in ["sch.place.wire", "sch.place.net_label", "sch.place.port", "part"] {
            let mut r = Rig::new(DocKind::Schematic);
            if command == "part" { r.s.pick_part("RES-0603".into()) } else { r.s.dispatch(command) };
            r.frame(vec![Event::PointerMoved(button() + vec2(40.0, 40.0))]);
            r.frame(vec![]);
            let was = (r.s.opts.pointer, r.s.session.edits);
            r.press(Key::Tab);
            assert!(r.s.opts.paused, "{command}");
            r.ctx.memory_mut(|m| m.stop_text_input());
            fidget(&mut r);
            assert_eq!((r.s.opts.pointer, r.s.session.edits), was, "{command}");
            r.click(button());
            assert!(!r.s.opts.paused && r.s.can_pause(), "{command} is still in hand");
            assert_eq!(r.s.session.edits, was.1, "{command}: the click on the button places nothing");
            r.press(Key::Tab);
            r.press(Key::Escape);
            assert!(!r.s.opts.paused && r.s.can_pause(), "{command}: Esc carries on with it in hand");
        }
    }
}
