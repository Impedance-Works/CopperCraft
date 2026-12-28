//! The net eyedropper beside every Net box, as in Altium: click it and the canvas becomes a picker.
//! Copper (or a schematic wire) under the cursor lights up with its net named beside the cursor;
//! a click fills the box, which commits through the box's own command (one undo step). Esc or a
//! right-click cancels.
//!
//! One picker runs at a time. A box asks with `button` (or `combo`, the usual Net dropdown with the
//! eyedropper beside it) and gets the picked net back the next time it is drawn.

use super::{Shell};
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use egui::{Color32, Sense, Stroke, Ui, pos2, vec2};
use std::hash::Hash;
use std::cell::RefCell;

#[derive(Default)]
struct State {
    /// The box waiting for a net.
    target: Option<u64>,
    /// A net picked for a box, handed over when that box is next drawn.
    picked: Option<(u64, String)>,
    /// The net under the cursor: the board it is on (None on a sheet) and its name.
    hover: Option<(Option<usize>, String)>,
    /// Where the hover was worked out, so it is found again only when the cursor moves.
    at: Option<Point>,
}

// Per thread: the UI runs on one, and tests running side by side keep their own picker.
thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Which box: a hash of its salt.
fn key(salt: impl Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    salt.hash(&mut h);
    h.finish()
}

/// Whether a picker is waiting for a click on the canvas.
pub fn active() -> bool {
    with(|s| s.target.is_some())
}

/// Stop picking without a net.
pub fn cancel() {
    with(|s| (s.target, s.hover, s.at) = (None, None, None));
}

/// The net to light up on board `board` while picking.
pub fn hover_net(board: usize, b: &coppercraft_model::pcb::Board) -> Option<coppercraft_model::pcb::NetId> {
    with(|s| {
        s.target?;
        s.hover.as_ref().filter(|h| h.0 == Some(board)).and_then(|h| b.net(&h.1))
    })
}

/// Start picking for the box `salt`, as a click on its eyedropper does.
pub fn start(salt: impl Hash) {
    let id = key(salt);
    with(|s| (s.target, s.picked, s.hover, s.at) = (Some(id), None, None, None));
}

/// Hand `net` to the box `salt`, as a click on the canvas does.
#[cfg(test)]
pub fn set_picked(salt: impl Hash, net: &str) {
    let id = key(salt);
    with(|s| s.picked = Some((id, net.into())));
}

/// The net picked for box `salt`, once.
pub fn take(salt: impl Hash) -> Option<String> {
    let id = key(salt);
    with(|s| if s.picked.as_ref().is_some_and(|p| p.0 == id) { s.picked.take().map(|p| p.1) } else { None })
}

/// Our eyedropper: a pipette, tip down-left.
fn paint_icon(p: &egui::Painter, r: egui::Rect, ink: Color32) {
    let c = r.center();
    let s = r.height().min(r.width()) / 16.0;
    let at = |x: f32, y: f32| c + vec2(x * s, y * s);
    // Bulb, collar, then the glass tube down to the tip.
    p.circle_filled(at(4.0, -4.0), 2.6 * s, ink);
    p.line_segment([at(0.5, -3.5), at(3.5, -0.5)], Stroke::new(1.6 * s, ink));
    p.line_segment([at(2.0, -2.0), at(-4.5, 4.5)], Stroke::new(1.8 * s, ink));
    p.line_segment([at(-4.5, 4.5), at(-6.0, 6.0)], Stroke::new(1.0 * s, ink));
}

/// The eyedropper button for box `salt`. Returns the picked net once, on the frame after the pick.
pub fn button(ui: &mut Ui, salt: impl Hash + Copy) -> Option<String> {
    let id = key(salt);
    let on = with(|s| s.target == Some(id));
    let (rect, resp) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::click());
    let v = ui.visuals();
    let fill = if on { v.selection.bg_fill } else if resp.hovered() { v.widgets.hovered.weak_bg_fill } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(rect, 3.0, fill);
    paint_icon(ui.painter(), rect.shrink(1.0), if on { v.selection.stroke.color } else { v.text_color() });
    let resp = resp.on_hover_text(if on { "Picking: click copper on the canvas (Esc cancels)" } else { "Pick the net from the canvas" });
    if resp.clicked() {
        if on { cancel() } else { start(salt) }
    }
    take(salt)
}

/// Add `InNet('net')` to a scope query: it replaces an empty or `All` query, else joins with `or`.
pub fn add_in_net(query: &mut String, net: &str) {
    let term = format!("InNet('{}')", net.replace('\'', "''"));
    let q = query.trim();
    *query = if q.is_empty() || q.eq_ignore_ascii_case("all") { term } else { format!("{q} or {term}") };
}

/// A Net dropdown of `nets` with the eyedropper beside it. `none` names the no-net choice (left
/// out when None). Returns the new choice when one was made or picked.
pub fn combo(ui: &mut Ui, salt: &str, now: Option<&str>, nets: &[String], none: Option<&str>) -> Option<Option<String>> {
    ui.horizontal(|ui| {
        let mut out = None;
        egui::ComboBox::from_id_salt(salt).selected_text(now.or(none).unwrap_or("")).height(300.0).show_ui(ui, |ui| {
            if let Some(label) = none
                && ui.selectable_label(now.is_none(), label).clicked()
            {
                out = Some(None);
            }
            for n in nets {
                if ui.selectable_label(now == Some(n.as_str()), n).clicked() {
                    out = Some(Some(n.clone()));
                }
            }
        });
        button(ui, salt).map(Some).or(out)
    })
    .inner
}

impl Shell {
    /// The net of whatever is under `q` on the active sheet or board.
    pub(super) fn net_at(&mut self, q: Point, tol: Coord) -> Option<String> {
        match self.sheet_index() {
            Some(sheet) => self.sheet_net_at(sheet, q, tol),
            None => self.copper_net(q, tol)?,
        }
    }

    /// Hand a click at `q` to the waiting box. True when a net was there.
    pub(super) fn net_pick_click(&mut self, q: Point, tol: Coord) -> bool {
        let Some(target) = with(|s| s.target) else { return false };
        match self.net_at(q, tol) {
            Some(net) => {
                with(|s| (s.picked, s.target, s.hover, s.at) = (Some((target, net)), None, None, None));
                true
            }
            None => {
                self.messages.push("Pick a net: nothing with a net there (click copper, a pad or a wire; Esc cancels)".into());
                false
            }
        }
    }

    /// While a box waits for a net, the canvas belongs to the picker. False when none is waiting.
    pub(super) fn net_pick_frame(&mut self, resp: &egui::Response, p: &egui::Painter, xf: view::Xf) -> bool {
        if !active() {
            return false;
        }
        let ctx = resp.ctx.clone();
        // Esc reaches here as app.cancel (dispatch), which also cancels.
        if resp.secondary_clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel();
            return true;
        }
        let tol = (6.0 / xf.zoom * view::NM_PER_MIL) as Coord;
        let raw = self.dev.cursor.or_else(|| resp.hover_pos().map(|s| xf.world(s)));
        if let Some(q) = raw
            && with(|s| s.at != Some(q))
        {
            let net = self.net_at(q, tol);
            let board = self.board_index();
            with(|s| (s.hover, s.at) = (net.map(|n| (board, n)), Some(q)));
        }
        if let Some(q) = raw {
            let c = xf.p(q);
            let ink = self.canvas_ink(Color32::from_rgb(0xFF, 0xE0, 0x40));
            paint_icon(p, egui::Rect::from_min_size(c + vec2(4.0, -22.0), vec2(18.0, 18.0)), ink);
            let label = with(|s| s.hover.as_ref().map_or("No net".to_string(), |h| h.1.clone()));
            let font = egui::FontId::proportional(12.0);
            let g = p.layout_no_wrap(label, font, Color32::WHITE);
            let r = egui::Rect::from_min_size(c + vec2(16.0, 6.0), g.size() + vec2(10.0, 6.0));
            p.rect_filled(r, 3.0, Color32::from_black_alpha(210));
            p.galley(pos2(r.min.x + 5.0, r.min.y + 3.0), g, Color32::WHITE);
        }
        if let Some(q) = raw.filter(|_| resp.clicked())
            && self.net_pick_click(q, tol)
        {
            // The box takes its net when it is next drawn.
            ctx.request_repaint();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::Shell;
    const NET_BOX: (&str, usize) = (crate::shell::props::NET_BOX, 0);
    use coppercraft_model::geom::pt;
    use coppercraft_model::pcb;
    use serde_json::json;

    /// Draw `f` in one headless egui frame.
    fn frame(ctx: &egui::Context, f: impl FnMut(&mut egui::Ui)) {
        let mut f = f;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| f(ui));
        out.textures_delta.clear();
    }

    #[test]
    fn picking_copper_sets_the_selected_vias_net_in_one_undo_step() {
        let mm = |m: i64| m * 1_000_000;
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.board().is_some()).expect("a board");
        let board = s.board_index().expect("a board");
        // A track on GND, and a via on no net to give it.
        s.session.run("pcb.place.line", json!({"board": board, "layer": 0, "points": [[mm(10), mm(10)], [mm(30), mm(10)]], "width": "0.5mm", "net": "GND"})).unwrap();
        s.session.run("pcb.place.via", json!({"board": board, "at": [mm(20), mm(30)], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let via = s.session.project.boards[board].items.iter().find(|i| matches!(i.kind, pcb::Kind::Via(_))).expect("the via").id.0;
        let net_of = |s: &Shell| {
            let b = &s.session.project.boards[board];
            b.items.iter().find(|i| i.id.0 == via).and_then(|i| i.net).and_then(|n| b.net_name(n)).map(str::to_string)
        };
        assert_eq!(net_of(&s), None);
        let edits = s.session.edits;

        // The Properties box for the via starts the picker; a click on the track picks GND.
        s.session.run("edit.select", json!({"items": [{"in": "board", "board": board, "id": via}]})).unwrap();
        let ctx = egui::Context::default();
        frame(&ctx, |ui| assert!(s.selection_props(ui)));
        super::start(NET_BOX);
        assert!(super::active());
        let tol = 100_000;
        assert!(!s.net_pick_click(pt(mm(20), mm(30) + mm(5)), tol), "empty board picks nothing");
        assert!(super::active(), "a miss keeps the picker waiting");
        assert!(s.net_pick_click(pt(mm(20), mm(10)), tol));
        assert!(!super::active());
        // The box takes the net when it is next drawn and commits it.
        frame(&ctx, |ui| assert!(s.selection_props(ui)));
        assert_eq!(net_of(&s).as_deref(), Some("GND"));
        assert_eq!(s.session.edits, edits + 1, "one command, so one undo step");
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(net_of(&s), None);

        // Esc (app.cancel) stops the picker and leaves the selection alone.
        super::start(NET_BOX);
        s.dispatch("app.cancel");
        assert!(!super::active());
        assert_eq!(super::take(NET_BOX), None);
    }

    #[test]
    fn a_picked_net_joins_a_scope_query() {
        let mut q = String::from("All");
        super::add_in_net(&mut q, "GND");
        assert_eq!(q, "InNet('GND')");
        super::add_in_net(&mut q, "VCC");
        assert_eq!(q, "InNet('GND') or InNet('VCC')");
    }
}
