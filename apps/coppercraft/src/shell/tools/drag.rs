//! Picking on the canvas and dragging what was picked.

use super::*;
use coppercraft_model::Id;
use std::time::{Duration, Instant};

/// How long the readout after a drop stays on the canvas.
const DROP_FEEDBACK_HOLD: Duration = Duration::from_millis(2500);

/// The signed net length changes of a linked bump drag, or why it was blocked.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::shell) struct LengthFeedback {
    pub pair: Option<String>,
    pub changes: Vec<(String, Coord)>,
    pub note: Option<String>,
}

impl LengthFeedback {
    /// Read `pcb.drag`'s result: `{pair, bumps: 2, moved: 2, length_delta: {net: signed nm}}`.
    /// A refusal (`moved: 0`) keeps its `note` and drops any stale deltas.
    pub(in crate::shell) fn from_result(v: &Value) -> Option<Self> {
        let pair = v.get("pair").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let moved = v.get("moved").and_then(Value::as_i64);
        let note = v.get("note").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
        let linked = v.get("length_delta").is_some_and(Value::is_object)
            || pair.is_some() && v.get("bumps").and_then(Value::as_u64) == Some(2);
        let refused = moved == Some(0) && note.is_some();
        if !linked && !refused {
            return None;
        }
        let mut changes: Vec<(String, Coord)> = if moved == Some(0) {
            vec![]
        } else {
            v.get("length_delta")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(net, delta)| Some((net.clone(), delta.as_i64()?)))
                .collect()
        };
        changes.sort_by(|a, b| a.0.cmp(&b.0));
        if changes.is_empty() && note.is_none() {
            return None;
        }
        Some(Self { pair, changes, note })
    }

    /// Why a drag could not be previewed at this offset.
    pub(in crate::shell) fn refusal(reason: impl Into<String>) -> Self {
        Self { pair: None, changes: vec![], note: Some(reason.into()) }
    }

    /// Whether no lengths are shown, only a blocked-move reason.
    pub(in crate::shell) fn is_refusal(&self) -> bool {
        self.changes.is_empty() && self.note.is_some()
    }

    /// The readout, in the board's current units and in a stable order.
    pub(in crate::shell) fn lines(&self, mm: bool) -> Vec<String> {
        let mut out = vec![];
        if let Some(pair) = &self.pair {
            out.push(format!("Pair {pair}"));
        }
        for (net, delta) in &self.changes {
            out.push(format!("{net} {}", signed_length(*delta, mm)));
        }
        if let Some(note) = &self.note {
            out.push(note.clone());
        }
        out
    }
}

fn signed_length(nm: Coord, mm: bool) -> String {
    format!("{}{}", if nm >= 0 { "+" } else { "" }, super::super::panels::len_text(nm, mm))
}

fn feedback_box(p: &egui::Painter, at: egui::Pos2, clip: egui::Rect, feedback: &LengthFeedback, mm: bool) {
    let lines = feedback.lines(mm);
    if lines.is_empty() {
        return;
    }
    let color = if feedback.is_refusal() { egui::Color32::from_rgb(0xFF, 0xB0, 0x30) } else { egui::Color32::from_gray(240) };
    let galley = p.layout_no_wrap(lines.join("\n"), egui::FontId::monospace(12.0), color);
    let size = galley.size() + egui::vec2(16.0, 10.0);
    let x = at.x.min(clip.right() - size.x - 4.0).max(clip.left() + 4.0);
    let y = at.y.min(clip.bottom() - size.y - 4.0).max(clip.top() + 4.0);
    let r = egui::Rect::from_min_size(egui::pos2(x, y), size);
    p.rect_filled(r, 4.0, egui::Color32::from_black_alpha(205));
    p.rect_stroke(r, 4.0, egui::Stroke::new(1.0, egui::Color32::from_white_alpha(45)), egui::StrokeKind::Inside);
    p.galley(r.min + egui::vec2(8.0, 5.0), galley, color);
}

impl Shell {
    /// Forget the drag length readout and any last drop readout.
    pub(in crate::shell) fn clear_drag_feedback(&mut self) {
        (self.opts.drag_feedback, self.opts.drag_drop_feedback) = (None, None);
    }

    /// Draw the held drag's length readout by the pointer, and a dropped one briefly in a corner.
    pub(super) fn drag_feedback_draw(&mut self, p: &egui::Painter, xf: &view::Xf, at: Option<Point>) {
        if let Some((_, when)) = &self.opts.drag_drop_feedback {
            let left = DROP_FEEDBACK_HOLD.saturating_sub(when.elapsed());
            if left.is_zero() {
                self.opts.drag_drop_feedback = None;
            } else {
                p.ctx().request_repaint_after(left);
            }
        }
        let clip = p.clip_rect();
        if let Some((feedback, _)) = &self.opts.drag_drop_feedback {
            feedback_box(p, egui::pos2(clip.right() - 12.0, clip.top() + 12.0), clip, feedback, self.units_mm);
        }
        if let (Some(feedback), Some(at)) = (&self.opts.drag_feedback, at) {
            let c = xf.p(at);
            feedback_box(p, c + egui::vec2(18.0, 16.0), clip, feedback, self.units_mm);
        }
    }
    /// A drag on a sheet, a board or a part: the select tool moves what is under the press, or draws
    /// a selection box from empty canvas; a two-point tool places its shape.
    pub(in crate::shell) fn canvas_drag(&mut self, resp: &egui::Response, xf: &view::Xf, raw: Option<Point>, tol: Coord) {
        if self.opts.carry != 0 {
            return;
        }
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(start) = resp.ctx.input(|i| i.pointer.press_origin()).map(|s| xf.world(s))
        {
            self.drag_begin(start, tol);
        }
        if resp.drag_stopped_by(egui::PointerButton::Primary) {
            match raw {
                Some(end) => self.drag_end(end),
                None => {
                    (self.drag, self.drag_view, self.opts.boxsel, self.st.entry_drag) = (None, None, None, None);
                    (self.opts.drag_text, self.opts.drag_refused) = (None, None);
                    self.clear_drag_feedback();
                    self.pn.pe.drop_drag();
                    self.two_drop();
                }
            }
        }
        self.drag_right_press(&resp.ctx);
    }

    /// Move and Move Selection, as in Altium: the first click picks the object (or, with something
    /// already selected and nothing under the click, uses the click as the reference point), the
    /// object then follows the cursor, and the second click puts it down.
    pub(super) fn carry_click(&mut self, raw: Point, tol: Coord) -> bool {
        match self.opts.carry {
            1 => {
                let hit = self.pick_at(raw, tol);
                if let Some(h) = hit.filter(|h| !self.session.selection.contains(h)) {
                    let _ = self.session.run("edit.select", json!({"items": [h]}));
                }
                self.grab_parts();
                if !self.session.selection.is_empty() {
                    self.clear_drag_feedback();
                    (self.drag, self.drag_view, self.opts.carry) = (Some(raw), None, 2);
                }
                true
            }
            2 => {
                self.opts.carry = 0;
                self.drag_end(raw);
                true
            }
            _ => false,
        }
    }

    /// Toggle the picked object, respecting PCB unions and tuning patterns just as ordinary
    /// selection does.
    pub(in crate::shell) fn toggle_clicked_selection(&mut self, picked: Sel) {
        let mut items = self.session.selection.clone();
        if items.contains(&picked) {
            let group: Vec<Sel> = match picked {
                Sel::Board { board, id } => self.session.project.boards.get(board)
                    .map(|b| b.select_group(Id(id)).into_iter().map(|m| Sel::Board { board, id: m.0 }).collect())
                    .unwrap_or_default(),
                Sel::Sheet { .. } | Sel::Part { .. } => vec![],
            };
            items.retain(|sel| *sel != picked && !group.contains(sel));
        } else {
            items.push(picked);
        }
        let _ = self.session.run("edit.select", json!({"items": items}));
    }

    /// What is under a raw point in the active document, in the order clicks take it.
    pub(in crate::shell) fn picks_at(&self, raw: Point, tol: Coord) -> Vec<Sel> {
        self.picks_where(raw, tol, |_| true)
    }

    /// [`Shell::picks_at`], of the board objects `keep` lets through.
    fn picks_where(&self, raw: Point, tol: Coord, keep: impl Fn(&view::Under) -> bool) -> Vec<Sel> {
        if self.plan_on() {
            return vec![];
        }
        match (self.sheet_index(), self.board_index()) {
            (Some(sheet), _) => self.session.project.sheets.get(sheet).and_then(|s| super::super::sch_filter::pick(s, raw, tol, super::super::sch_filter::filter(), &self.sheet_cache)).map(|id| Sel::Sheet { sheet, id }).into_iter().collect(),
            (_, Some(board)) => {
                // A click takes a whole tuning pattern, so its tracks and arcs are one thing to pick.
                let mut patterns = vec![];
                self.board_under(raw, tol, super::super::board_props::filter()).into_iter().filter(|u| keep(u)).map(|u| match u.item {
                    Some(item) => Sel::Part { board, id: u.id, item },
                    None => Sel::Board { board, id: u.id },
                }).filter(|s| {
                    let Some(t) = (match *s { Sel::Board { id, .. } => self.tune_pattern_of(board, id), _ => None }) else { return true };
                    let first = !patterns.contains(&t);
                    patterns.push(t);
                    first
                }).chain(self.arrays_under(raw, tol)).collect()
            }
            _ => vec![],
        }
    }

    /// What a press at `raw` takes hold of: what is selected there, otherwise the first thing seen.
    /// Inside a pour or region, away from its edge, is open canvas for a box (as for a click on
    /// empty space). Over one so are a near miss and the gaps of a text; a part's courtyard, and the
    /// body of a part on the far side, are open canvas anywhere.
    pub(in crate::shell) fn press_hit(&self, raw: Point, tol: Coord) -> Option<Sel> {
        self.selected_under(raw, tol).or_else(|| {
            let over = self.picks_where(raw, tol, |u| !u.miss).into_iter().any(|s| self.in_area(s, raw, tol));
            let first = self.picks_where(raw, tol, |u| !(u.bare || over && (u.miss || u.gap))).into_iter().next();
            first.filter(|h| !self.in_area(*h, raw, tol))
        })
    }

    fn selected_under(&self, raw: Point, tol: Coord) -> Option<Sel> {
        self.picks_at(raw, tol).into_iter().find(|s| self.session.selection.contains(s) && !self.in_area(*s, raw, tol))
    }

    /// The first thing under a raw point.
    pub(in crate::shell) fn pick_at(&self, raw: Point, tol: Coord) -> Option<Sel> {
        self.picks_at(raw, tol).into_iter().next()
    }

    /// What the last click picked, when `raw` is in the same spot and it is still selected.
    pub(super) fn held_pick(&self, raw: Point, tol: Coord) -> Option<Sel> {
        self.opts.last_pick.filter(|(at, s)| at.distance(raw) <= (tol / 2) as f64 && self.session.selection.contains(s)).map(|p| p.1)
    }

    /// What clicks at `raw` go through: [`Shell::picks_at`] without the pours and copper regions that
    /// lie hidden there behind something else. Such an area is still picked by its edge, where
    /// nothing covers it, or with its own layer active. Of areas alone, those on the layer of the first stay.
    pub(in crate::shell) fn choices_at(&self, raw: Point, tol: Coord) -> Vec<Sel> {
        let mut all = self.picks_at(raw, tol);
        let Some(&first) = all.first() else { return all };
        let top = self.copper_area(first);
        all.retain(|s| *s == first || !self.in_area(*s, raw, tol) || self.copper_area(*s).is_none_or(|l| Some(l) == top));
        all
    }

    /// The layer of a pour or copper region of the board.
    fn copper_area(&self, sel: Sel) -> Option<pcb::Layer> {
        let Sel::Board { board, id } = sel else { return None };
        match &self.board_item(board, id)?.kind {
            pcb::Kind::Pour(p) => Some(p.layer),
            pcb::Kind::Region { layer, kind: pcb::RegionKind::Copper | pcb::RegionKind::Teardrop, .. } => Some(*layer),
            _ => None,
        }
    }

    /// What is under `raw`, and which of it a click there selects: the first thing, and on a second
    /// click in the same spot the one after what is selected.
    pub(super) fn next_picks(&self, raw: Point, tol: Coord) -> (Vec<Sel>, usize) {
        let all = self.choices_at(raw, tol);
        let held = self.held_pick(raw, tol).and_then(|h| all.iter().position(|s| *s == h));
        let next = held.map_or(0, |i| (i + 1) % all.len());
        (all, next)
    }

    /// Press on an object to drag it (and the rest of the selection, if it was selected).
    pub(in crate::shell) fn drag_begin(&mut self, start: Point, tol: Coord) {
        self.st.entry_drag = None;
        if self.pe_drag_begin(start, tol) || self.two_begin(start, tol) || self.plan_on() || self.poly_begin(start, tol) || self.tune_begin(start, tol) {
            return;
        }
        self.st.selected_entry = None;
        self.opts.drag_refused = None;
        self.clear_drag_feedback();
        // What is selected under the press drags (`press_hit`); otherwise the first thing there.
        // A selected item's point grip drags that point alone.
        self.opts.drag_text = self.grip_at(start, tol).or_else(|| self.segment_at(start, tol));
        if self.opts.drag_text.is_none() && let Some(sh) = self.sheet_index().and_then(|i| self.session.project.sheets.get(i)) {
            self.opts.drag_text = view::sch_label_at(sh, start, tol);
        }
        if let Some(label) = &self.opts.drag_text {
            // A part text that is not selected is selected alone; one that is takes the others along.
            if label.starts_with("D:") || label.starts_with("C:") {
                self.pick_texts(self.held_labels(label));
            }
            (self.drag, self.drag_view) = (Some(start), None);
            return;
        }
        if self.select_sheet_entry(start, tol) {
            self.start_entry_drag(start);
            return;
        }
        let hit = self.press_hit(start, tol);
        if hit.is_none() {
            self.box_begin(start);
            return;
        }
        if hit.is_none_or(|h| !self.session.selection.contains(&h)) {
            let _ = self.session.run("edit.select", json!({"items": hit.into_iter().collect::<Vec<_>>()}));
            // A line picked by the press now has the point and segment grip it would have had if selected first.
            if hit.is_some_and(|h| self.is_line_sel(h)) {
                self.opts.drag_text = self.grip_at(start, tol).or_else(|| self.segment_at(start, tol));
            }
        }
        self.grab_parts();
        self.drag = (!self.session.selection.is_empty()).then_some(start);
        self.drag_view = None;
        // Ctrl+drag keeps a part's wires on its pins; a plain drag moves it alone, as in Altium.
        self.ssnap.keep = self.opts.ctrl || self.dev.ctrl;
    }

    pub(in crate::shell) fn in_area(&self, sel: Sel, q: Point, tol: Coord) -> bool {
        matches!(sel, Sel::Board { board, id } if self.session.project.boards.get(board).is_some_and(|b| super::super::boxsel::area_inside(b, id, q, tol)))
    }

    /// The command and params that move what is being dragged by `d`.
    pub(super) fn drag_command(&self, d: Point) -> (&'static str, Value) {
        if let Some((id, index)) = self.held_grip() {
            return ("sch.wire.vertex", json!({"sheet": self.sheet_index().unwrap_or(0), "id": id, "index": index, "by": [d.x, d.y]}));
        }
        if let Some((id, handle)) = self.held_handle() {
            return ("sch.resize", json!({"sheet": self.sheet_index().unwrap_or(0), "id": id, "handle": handle.1, "by": [d.x, d.y]}));
        }
        if let Some((id, index)) = self.held_segment() {
            return ("sch.wire.vertex", json!({"sheet": self.sheet_index().unwrap_or(0), "id": id, "index": index, "segment": true, "by": [d.x, d.y]}));
        }
        match &self.opts.drag_text {
            Some(l) if self.kind() == DocKind::Schematic && l.starts_with("P:") => {
                let (id, name) = l[2..].split_once('|').unwrap_or_default();
                ("sch.component.set_param", json!({"sheet": self.sheet_index().unwrap_or(0), "id": id.parse::<u64>().unwrap_or(0), "name": name, "by": [d.x, d.y]}))
            },
            Some(l) => self.move_texts(l, d),
            // A plain move leaves the wires behind; Ctrl+drag and Move > Drag keep them on.
            None if self.kind() == DocKind::Schematic && !self.ssnap.keep => ("edit.move", json!({"dx": d.x, "dy": d.y, "inline": true})),
            None if self.kind() == DocKind::Schematic => ("sch.drag", json!({"dx": d.x, "dy": d.y, "inline": true})),
            // Push Obstacles (Shift+R) also pushes other nets' copper aside while dragging.
            // Alt: this one alone, without the other half of its pair.
            None => ("pcb.drag", json!({"dx": d.x, "dy": d.y, "mode": super::super::live_route::MODES[self.opts.route_mode as usize].1, "pair": !self.opts.alt})),
        }
    }

    /// The offset of a drag from `start` to `now`: the grabbed pin end or part origin lands on the
    /// grid, or on a board with a pad, via or track end under the pointer, the grabbed centre, pad
    /// or track end lands on that (pointer size does not count, so preview and drop agree); a dragged designator moves by whole grid steps.
    /// With Ctrl held it goes exactly as far as the pointer (`drag_unsnapped`).
    pub(super) fn drag_delta(&self, start: Point, now: Point) -> Point {
        self.drag_line(start, now).0
    }

    /// [`Shell::drag_delta`], with what the drag lined up with.
    pub(super) fn drag_line(&self, start: Point, now: Point) -> super::super::lining::Lined {
        use coppercraft_engine::pcb_snap::{drag_offset, hot_spot};
        if self.st.entry_drag.is_some() {
            return (Point::ZERO, vec![]);
        }
        let free = || match self.board_index().filter(|_| self.opts.drag_text.is_none()).and_then(|i| self.session.project.boards.get(i)) {
            Some(b) => {
                let ids = self.board_ids();
                let under = |p| super::super::board_props::snap().object_but(b, p, 0, &ids, &|l| self.can_pick(l)).map(|o| o.0);
                let spot = hot_spot(b, &ids, start);
                // What was under the press already does not pull, unless the held point was on it and
                // has moved less than a grid step.
                let home = start.distance(now) < self.grid() as f64;
                let onto = under(now).filter(|to| (home && spot == Some(*to)) || under(start) != Some(*to));
                let held = onto.and_then(|to| Some(to - spot?));
                match held {
                    Some(d) => (d, vec![]),
                    None => self.board_drag_line(&ids, start, now, drag_offset(b, &ids, start, now, self.grid())),
                }
            }
            None => (snap(now - start, self.grid()), vec![]),
        };
        // A press and release without a move is a click, which moves nothing.
        if start == now { (Point::ZERO, vec![]) } else if self.drag_unsnapped() { (now - start, vec![]) } else { self.sch_drag_delta(start, now).unwrap_or_else(free) }
    }

    /// Whether Ctrl is held in a drag that may leave the grid: anything on a board, and text on a
    /// sheet. A sheet's pins and wires only connect on the grid, and Ctrl keeps their wires on.
    fn drag_unsnapped(&self) -> bool {
        let on_wire = self.held_grip().is_some() || self.held_segment().is_some();
        (self.opts.ctrl || self.dev.ctrl) && !on_wire && (self.board_index().is_some() || self.opts.drag_text.is_some())
    }

    /// Release: one undoable drag that keeps wires and tracks connected.
    pub(in crate::shell) fn drag_end(&mut self, end: Point) {
        if self.pe_drag_end(end) || self.two_end(end) || self.poly_end(end) || self.tune_end(end) {
            return;
        }
        if self.st.entry_drag.is_some() {
            self.finish_entry_drag(end);
            return;
        }
        let view = self.drag_view.take();
        self.opts.drag_feedback = None;
        let good = view.as_ref().map(|v| v.0);
        if let Some(b) = self.opts.boxsel.take() {
            self.box_end(&b, end);
            return;
        }
        let Some(start) = self.drag.take() else { return };
        let mut d = self.drag_delta(start, end);
        // A push that could not be made: drop where the preview last worked.
        if self.opts.drag_refused.take() == Some(d) {
            d = good.unwrap_or(Point::ZERO);
        }
        if d != Point::ZERO {
            let (cmd, params) = self.drag_command(d);
            // What was dragged stays where it was dropped until the design has it there (`job_poll`).
            self.drag_view = view.filter(|v| v.0 == d);
            let length_feedback = cmd == "pcb.drag";
            self.engine_job(cmd, params, move |shell, result| {
                // A drop with no linked length result clears the last readout instead of leaving it stale.
                shell.opts.drag_drop_feedback = result
                    .as_ref()
                    .filter(|_| length_feedback)
                    .and_then(LengthFeedback::from_result)
                    .map(|f| (f, Instant::now()));
            });
        }
        self.opts.drag_text = None;
        self.opts.plain_move = false;
        self.ssnap.keep = false;
    }
}

#[cfg(test)]
mod drag_tests {
    use super::*;

    fn session_state(s: &Shell) -> (coppercraft_model::Project, Vec<Sel>, bool, Vec<String>, Vec<String>, u64) {
        let (undo, redo) = s.session.history();
        (
            s.session.project.clone(),
            s.session.selection.clone(),
            s.session.dirty,
            undo.into_iter().map(str::to_string).collect(),
            redo.into_iter().map(str::to_string).collect(),
            s.session.edits,
        )
    }

    #[test]
    fn drag_length_feedback_parses_populated_result_in_stable_order() {
        let f = LengthFeedback::from_result(&json!({
            "pair": "USB",
            "bumps": 2,
            "moved": 2,
            "length_delta": {"USB_N": -250_000, "USB_P": 750_000}
        }))
        .expect("linked crest result");
        assert_eq!(f.pair.as_deref(), Some("USB"));
        assert_eq!(f.changes, vec![("USB_N".to_string(), -250_000), ("USB_P".to_string(), 750_000)]);
        assert!(!f.is_refusal());
        assert_eq!(f.lines(true), ["Pair USB", "USB_N -0.25mm", "USB_P +0.75mm"]);
    }

    #[test]
    fn drag_length_feedback_shows_positive_change_in_current_board_units() {
        let f = LengthFeedback::from_result(&json!({"pair": "USB", "bumps": 2, "moved": 2, "length_delta": {"D+": 1_250_000}})).unwrap();
        assert_eq!(f.lines(true), ["Pair USB", "D+ +1.25mm"]);
        assert_eq!(f.lines(false), ["Pair USB", "D+ +49.21mil"]);
    }

    #[test]
    fn drag_length_feedback_shows_negative_change_in_current_board_units() {
        let f = LengthFeedback::from_result(&json!({"pair": "USB", "bumps": 2, "moved": 2, "length_delta": {"D-": -500_000}})).unwrap();
        assert_eq!(f.lines(true), ["Pair USB", "D- -0.5mm"]);
        assert_eq!(f.lines(false), ["Pair USB", "D- -19.69mil"]);
    }

    #[test]
    fn drag_length_feedback_shows_zero_change() {
        let f = LengthFeedback::from_result(&json!({"pair": "USB", "bumps": 2, "moved": 2, "length_delta": {"D+": 0, "D-": 0}})).unwrap();
        assert_eq!(f.lines(true), ["Pair USB", "D+ +0mm", "D- +0mm"]);
        assert_eq!(f.lines(false), ["Pair USB", "D+ +0mil", "D- +0mil"]);
    }

    #[test]
    fn drag_length_feedback_keeps_refused_move_reason_and_drops_stale_deltas() {
        let reason = "a branch on the crest stops both heights moving together";
        let f = LengthFeedback::from_result(&json!({
            "pair": "USB", "bumps": 2, "moved": 0, "note": reason,
            "length_delta": {"D+": 250_000, "D-": 250_000}
        }))
        .unwrap();
        assert!(f.is_refusal());
        assert!(f.changes.is_empty(), "a refusal must not show old lengths");
        assert_eq!(f.lines(true), ["Pair USB", reason]);
        let refused = LengthFeedback::refusal("a pad is in the way");
        assert_eq!(refused.lines(true), ["a pad is in the way"]);
    }

    #[test]
    fn drag_length_feedback_ignores_missing_and_unrelated_results() {
        assert_eq!(LengthFeedback::from_result(&Value::Null), None);
        assert_eq!(LengthFeedback::from_result(&json!({})), None);
        assert_eq!(LengthFeedback::from_result(&json!({"pair": "USB", "bumps": 2, "moved": 2})), None, "no deltas");
        assert_eq!(LengthFeedback::from_result(&json!({"moved": 2, "tracks_added": 0})), None, "an ordinary drag");
        assert_eq!(LengthFeedback::from_result(&json!({"length_delta": {}})), None, "an empty map");
    }

    #[test]
    fn drag_preview_and_drop_report_both_nets_of_a_coupled_crest_move() {
        let nm = |v: f64| (v * 1e6).round() as i64;
        let at = |x: f64, y: f64| pt(nm(x), nm(y));
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
        let board = s.board_index().unwrap();
        s.session.run("pcb.outline.rect", json!({"board": board, "a": ["-20mm", "-20mm"], "b": ["20mm", "20mm"]})).unwrap();
        let line = |s: &mut Shell, net: &str, points: &[(f64, f64)]| -> Vec<u64> {
            let points: Vec<_> = points.iter().map(|&(x, y)| json!([nm(x), nm(y)])).collect();
            s.session.run("pcb.place.line", json!({"board": board, "layer": 0, "points": points, "width": "0.2mm", "net": net})).unwrap()["ids"]
                .as_array().unwrap().iter().map(|id| id.as_u64().unwrap()).collect()
        };
        let p = line(&mut s, "USB_P", &[(-12.0, -3.0), (-9.0, 0.0), (-7.0, 0.0), (-7.0, 0.9), (-3.0, 0.9), (-3.0, 0.0), (9.0, 0.0), (12.0, -3.0)]);
        line(&mut s, "USB_N", &[(-11.646, -3.353), (-8.793, -0.5), (-6.5, -0.5), (-6.5, 0.4), (-3.5, 0.4), (-3.5, -0.5), (8.793, -0.5), (11.646, -3.353)]);
        s.session.run("edit.select", json!({"items": [Sel::Board { board, id: p[3] }]})).unwrap();
        s.opts.ctrl = true;
        let (from, to) = (at(-5.0, 0.9), at(-5.0, 1.4));
        s.drag_begin(from, 100_000);
        let before = session_state(&s);
        s.drag_preview(to);
        assert_eq!(session_state(&s), before, "a drag preview changes no project, selection, dirty or history");
        let held = s.opts.drag_feedback.clone().expect("preview shows both net changes");
        assert_eq!(held.pair.as_deref(), Some("USB"));
        assert_eq!(held.changes, vec![("USB_N".to_string(), 1_000_000), ("USB_P".to_string(), 1_000_000)]);
        assert_eq!(held.lines(true), ["Pair USB", "USB_N +1mm", "USB_P +1mm"]);
        assert!(s.drag_view.is_some());
        s.drag_end(to);
        let dropped = s.opts.drag_drop_feedback.clone().expect("drop shows both net changes").0;
        assert_eq!(dropped.changes, held.changes);
        assert_eq!(dropped.lines(true), held.lines(true));
        assert!(s.opts.drag_feedback.is_none(), "the live readout is cleared on drop");
    }

    #[test]
    fn a_via_of_a_pair_drags_both_and_alt_drags_one() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
        let board = s.board_index().unwrap();
        s.session.run("pcb.outline.rect", json!({"board": board, "a": ["-20mm", "-20mm"], "b": ["20mm", "20mm"]})).unwrap();
        let at = [pt(0, 381_000), pt(0, -381_000)];
        let ids: Vec<u64> = [("USB_P", at[0]), ("USB_N", at[1])].iter().map(|(net, p)| {
            s.session.run("pcb.place.via", json!({"board": board, "at": [p.x, p.y], "diameter": "0.5mm", "hole": "0.25mm", "net": net})).unwrap()["id"].as_u64().unwrap()
        }).collect();
        let places = |b: &pcb::Board| ids.iter().filter_map(|id| b.items.iter().find_map(|i| match &i.kind { pcb::Kind::Via(v) if i.id.0 == *id => Some(v.at), _ => None })).collect::<Vec<_>>();
        let d = pt(2_000_000, 0);
        s.opts.ctrl = true;
        s.drag_begin(at[0], 100_000);
        s.drag_preview(at[0] + d);
        assert_eq!(places(&s.drag_view.as_ref().unwrap().1.boards[board]), [at[0] + d, at[1] + d]);
        // Alt pressed with the pointer still: the preview follows at once.
        s.opts.alt = true;
        s.drag_preview(at[0] + d);
        assert_eq!(places(&s.drag_view.as_ref().unwrap().1.boards[board]), [at[0] + d, at[1]]);
        s.drag_end(at[0] + d);
        assert_eq!(places(&s.session.project.boards[board]), [at[0] + d, at[1]]);
    }

    #[test]
    fn drag_preview_of_an_ordinary_move_leaves_no_stale_length_readout() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
        let board = s.board_index().unwrap();
        let at = pt(10_000_000, 10_000_000);
        s.session.run("pcb.place.via", json!({"board": board, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.drag_begin(at, 100_000);
        s.drag_preview(at + pt(1_000_000, 0));
        assert!(s.drag_view.is_some());
        assert!(s.opts.drag_feedback.is_none(), "an ordinary drag has no net length readout");
    }

    #[test]
    fn drag_preview_refusal_keeps_session_state_and_says_why() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
        let board = s.board_index().unwrap();
        let at = pt(20_000_000, 20_000_000);
        let id = s.session.run("pcb.place.footprint", json!({"board": board, "part": "RES-0603", "at": [at.x, at.y], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
        s.session.run("pcb.lock", json!({"designators": ["R1"]})).unwrap();
        s.session.run("edit.select", json!({"items": [Sel::Board { board, id }]})).unwrap();
        s.session.dirty = false;
        s.drag_begin(at, 100_000);
        let before = session_state(&s);
        let to = at + pt(1_000_000, 0);
        s.drag_preview(to);
        let refusal = s.opts.drag_feedback.as_ref().expect("refusal is shown");
        assert!(refusal.is_refusal() && refusal.lines(true).iter().any(|l| l.contains("R1 is locked")), "{:?}", refusal.lines(true));
        assert!(s.drag_view.is_none(), "the refused offset is not drawn");
        assert_eq!(session_state(&s), before, "a refused preview restores project, selection, dirty and history");
    }

    #[test]
    fn drop_length_readout_repaints_at_its_deadline_and_clears() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        let xf = view::Xf { screen: egui::pos2(100.0, 100.0), centre: egui::pos2(0.0, 0.0), zoom: 1.0 };
        let frame = |s: &mut Shell| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let p = ui.ctx().layer_painter(egui::LayerId::background()).with_clip_rect(egui::Rect::EVERYTHING);
                s.drag_feedback_draw(&p, &xf, None);
            });
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        for _ in 0..4 {
            frame(&mut s);
        }
        assert!(frame(&mut s) > DROP_FEEDBACK_HOLD, "an idle canvas waits past the drop readout hold");
        let feedback = LengthFeedback::from_result(&json!({"pair": "USB", "bumps": 2, "moved": 2, "length_delta": {"USB_N": 1_000_000}})).unwrap();
        s.opts.drag_drop_feedback = Some((feedback.clone(), Instant::now()));
        let scheduled = frame(&mut s);
        assert!(scheduled > Duration::ZERO && scheduled <= DROP_FEEDBACK_HOLD, "the drop readout asks for a frame by its deadline, got {scheduled:?}");
        s.opts.drag_drop_feedback = Some((feedback, Instant::now().checked_sub(DROP_FEEDBACK_HOLD + Duration::from_millis(1)).unwrap()));
        frame(&mut s);
        assert!(s.opts.drag_drop_feedback.is_none(), "the drop readout goes at its deadline");
    }
}
