//! Picking on the canvas and dragging what was picked.

use super::*;

impl Shell {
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
                    (self.drag, self.drag_view, self.opts.boxsel) = (None, None, None);
                    (self.opts.drag_text, self.opts.drag_refused) = (None, None);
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

    /// Toggle the picked object, respecting PCB unions just as ordinary selection does.
    pub(in crate::shell) fn toggle_clicked_selection(&mut self, picked: Sel) {
        let mut items = self.session.selection.clone();
        if items.contains(&picked) {
            let union = match picked {
                Sel::Board { board, id } => self.session.project.boards.get(board)
                    .and_then(|b| b.unions.iter().find(|u| u.members.iter().any(|m| m.0 == id)))
                    .map(|u| (board, &u.members)),
                Sel::Sheet { .. } | Sel::Part { .. } => None,
            };
            items.retain(|sel| *sel != picked && !matches!(
                (union, sel),
                (Some((board, members)), Sel::Board { board: b, id }) if *b == board && members.iter().any(|m| m.0 == *id)
            ));
        } else {
            items.push(picked);
        }
        let _ = self.session.run("edit.select", json!({"items": items}));
    }

    /// What is under a raw point in the active document, in the order clicks take it.
    pub(in crate::shell) fn picks_at(&self, raw: Point, tol: Coord) -> Vec<Sel> {
        if self.plan_on() {
            return vec![];
        }
        match (self.sheet_index(), self.board_index()) {
            (Some(sheet), _) => self.session.project.sheets.get(sheet).and_then(|s| super::super::sch_filter::pick(s, raw, tol, super::super::sch_filter::filter())).map(|id| Sel::Sheet { sheet, id }).into_iter().collect(),
            (_, Some(board)) => self.board_under(raw, tol, super::super::board_props::filter()).into_iter().map(|u| match u.item {
                Some(item) => Sel::Part { board, id: u.id, item },
                None => Sel::Board { board, id: u.id },
            }).chain(self.arrays_under(raw, tol)).collect(),
            _ => vec![],
        }
    }

    /// What a press at `raw` takes hold of: what is selected there, otherwise the first thing.
    /// Inside a pour or region, away from its edge, is open canvas for a box (as for a click on empty space).
    pub(in crate::shell) fn press_hit(&self, raw: Point, tol: Coord) -> Option<Sel> {
        self.selected_under(raw, tol).or_else(|| self.pick_at(raw, tol).filter(|h| !self.in_area(*h, raw, tol)))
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
            pcb::Kind::Region { layer, kind: pcb::RegionKind::Copper, .. } => Some(*layer),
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
        if self.pe_drag_begin(start, tol) || self.two_begin(start, tol) || self.plan_on() || self.poly_begin(start, tol) {
            return;
        }
        self.st.selected_entry = None;
        self.opts.drag_refused = None;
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
            return;
        }
        let hit = self.press_hit(start, tol);
        if hit.is_none() {
            self.box_begin(start);
            return;
        }
        if hit.is_none_or(|h| !self.session.selection.contains(&h)) {
            let _ = self.session.run("edit.select", json!({"items": hit.into_iter().collect::<Vec<_>>()}));
        }
        self.grab_parts();
        self.drag = (!self.session.selection.is_empty()).then_some(start);
        self.drag_view = None;
        // Ctrl+drag keeps a part's wires on its pins; a plain drag moves it alone, as in Altium.
        self.ssnap.keep = self.opts.ctrl || self.dev.ctrl;
    }

    fn in_area(&self, sel: Sel, q: Point, tol: Coord) -> bool {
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
            None => ("pcb.drag", json!({"dx": d.x, "dy": d.y, "mode": super::super::live_route::MODES[self.opts.route_mode as usize % 4].1})),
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
        if self.pe_drag_end(end) || self.two_end(end) || self.poly_end(end) {
            return;
        }
        let view = self.drag_view.take();
        let good = view.as_ref().map(|v| v.0);
        if let Some(b) = self.opts.boxsel.take() {
            self.box_end(b, end);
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
            self.engine_start(cmd, params);
        }
        self.opts.drag_text = None;
        self.opts.plain_move = false;
        self.ssnap.keep = false;
    }
}
