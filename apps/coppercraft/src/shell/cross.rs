//! Cross-probing between the schematic and the board: selecting a part, or any piece of one, in one
//! editor selects it in the other, and a view of the other that is on screen moves so the part is
//! seen with what is round it; a double-click centres it even when it is in view already.
//! Preferences > Navigation switches it off. Properties of a part has a button that opens the other
//! document at it, switch or no switch. A net highlighted with
//! Ctrl+click lights up on the sheets and on the board alike.

use super::panels::part_text::Picked;
use super::{DocKind, Shell};
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_model::geom::{self, Coord, Point, distance_to_segment};
use coppercraft_model::{Project, sch};
use egui::{Color32, Pos2, Rect, Stroke, vec2};
use serde_json::json;

/// The drawn designator (R1) of every part that has a channel name (R1.2).
type Names = std::collections::BTreeMap<String, String>;

fn drawn_names(p: &Project) -> Names {
    coppercraft_connect::channels::expand(p).drawn_names()
}

#[derive(Default)]
pub struct Cross {
    /// The selection last seen (and the part texts picked on a sheet, which are no selection), and
    /// the document that was active then.
    seen: Vec<Sel>,
    seen_texts: Option<Picked>,
    doc: usize,
    /// The whole parts that the selected pieces belong to: they light up too.
    pub whole: Vec<Sel>,
    /// The other views still have to move to what was just selected.
    follow: bool,
    /// A part was double-clicked: the other views centre on it, wherever they are.
    pub centre: bool,
    /// The parts "Show on Board" or "Show on Schematic" opened a document at, until it is drawn.
    show: Option<Vec<Sel>>,
    /// The same parts in the other kind of document.
    pub sel: Vec<Sel>,
    /// The net highlighted with Ctrl+click, by name, and the board highlight it was last synced with.
    pub net: Option<String>,
    hl_seen: Option<(usize, coppercraft_model::pcb::NetId)>,
    /// The connectivity for the sheet highlight, with the edit count it was worked out at.
    pub(super) netlist: Option<(u64, coppercraft_connect::Netlist)>,
    /// The channel names of the parts, with the edit count they were worked out at: that goes
    /// through every sheet, too much for each click.
    pub(super) drawn: Option<(u64, Names)>,
}

/// The board parts for selected schematic parts, and the schematic parts (every unit, every
/// sheet) for selected board parts, matched by designator.
pub fn counterparts(p: &Project, sel: &[Sel]) -> Vec<Sel> {
    if sel.is_empty() { vec![] } else { counterparts_by(p, &drawn_names(p), sel) }
}

/// [`counterparts`] with the channel names at hand: a part on a repeated sheet is one board part
/// for each channel, so R1 is R1.1 and R1.2.
fn counterparts_by(p: &Project, drawn: &Names, sel: &[Sel]) -> Vec<Sel> {
    let mut names: Vec<(bool, &str)> = vec![];
    for s in sel {
        match *s {
            Sel::Sheet { sheet, id } => {
                if let Some(sch::Kind::Component(c)) = p.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id.0 == id)).map(|i| &i.kind) {
                    names.push((true, c.designator.as_str()));
                    names.extend(drawn.iter().filter(|(_, d)| **d == c.designator).map(|(n, _)| (true, n.as_str())));
                }
            }
            Sel::Board { board, id } | Sel::Part { board, id, .. } => {
                if let Some(c) = p.boards.get(board).and_then(|b| b.components.iter().find(|c| c.id.0 == id)) {
                    names.push((false, drawn.get(&c.designator).unwrap_or(&c.designator)));
                }
            }
        }
    }
    let mut out = vec![];
    for (bi, b) in p.boards.iter().enumerate() {
        out.extend(b.components.iter().filter(|c| names.contains(&(true, c.designator.as_str()))).map(|c| Sel::Board { board: bi, id: c.id.0 }));
    }
    for (si, sh) in p.sheets.iter().enumerate() {
        for i in &sh.items {
            if let sch::Kind::Component(c) = &i.kind
                && names.contains(&(false, c.designator.as_str()))
            {
                out.push(Sel::Sheet { sheet: si, id: i.id.0 });
            }
        }
    }
    out
}

/// A part smaller than this on screen, in points, is too small to see.
const SMALL: f32 = 40.0;
/// How much of the view's shorter side a part takes once it is shown.
const SHARE: f32 = 0.25;

/// Where the view at `centre` and `zoom` (screen points per mil), drawn in `canvas` with `free`
/// clear of panels, has to go to show `parts`, given by their corners in mils. None when it stays:
/// one part is in view and large enough, or one of several is in view; `force` moves it anyway.
fn look(canvas: Rect, free: Rect, centre: Pos2, zoom: f32, parts: &[Rect], force: bool) -> Option<(Pos2, f32)> {
    let on_screen = |r: &Rect| {
        let at = |q: Pos2| canvas.center() + vec2(q.x - centre.x, centre.y - q.y) * zoom;
        Rect::from_two_pos(at(r.min), at(r.max))
    };
    let shown = |r: &Rect| free.contains_rect(on_screen(r));
    let seen = match parts {
        [] => return None,
        [one] => shown(one) && on_screen(one).size().max_elem() >= SMALL,
        several => several.iter().any(shown),
    };
    if seen && !force {
        return None;
    }
    let all = parts.iter().copied().reduce(Rect::union)?;
    let largest = parts.iter().map(|r| r.size().max_elem()).fold(1.0, f32::max);
    let mut to = SHARE * free.width().min(free.height()) / largest;
    if parts.len() > 1 {
        to = to.min(0.8 * (free.width() / all.width().max(1.0)).min(free.height() / all.height().max(1.0)));
    }
    let to = to.clamp(0.005, 50.0);
    let off = (free.center() - canvas.center()) / to;
    Some((all.center() + vec2(-off.x, off.y), to))
}

/// The box of a selected part, in mils.
fn part_box(p: &Project, s: &Sel) -> Option<Rect> {
    let r: geom::Rect = match *s {
        Sel::Sheet { sheet, id } => match &p.sheets.get(sheet)?.items.iter().find(|i| i.id.0 == id)?.kind {
            sch::Kind::Component(c) => view::component_box(c),
            _ => return None,
        },
        Sel::Board { board, id } => view::footprint_box(p.boards.get(board)?.components.iter().find(|c| c.id.0 == id)?),
        Sel::Part { .. } => return None,
    };
    let mil = |v: Coord| v as f32 / view::NM_PER_MIL;
    Some(Rect::from_min_max(egui::pos2(mil(r.min.x), mil(r.min.y)), egui::pos2(mil(r.max.x), mil(r.max.y))))
}

impl Shell {
    fn on_active(&self, s: &Sel) -> bool {
        self.on_doc(self.active, s)
    }

    pub(super) fn on_doc(&self, doc: usize, s: &Sel) -> bool {
        match (self.docs.get(doc), s) {
            (Some(d), Sel::Sheet { sheet, .. }) => d.sheet() == Some(*sheet),
            (Some(d), Sel::Board { board, .. } | Sel::Part { board, .. }) => d.board() == Some(*board),
            _ => false,
        }
    }

    /// The parts that the selected pieces belong to: a pad, line or text picked inside a footprint,
    /// and a designator or comment picked alone on a sheet.
    fn whole_parts(&self) -> Vec<Sel> {
        let project = &self.session.project;
        let mut out: Vec<Sel> = vec![];
        for s in &self.session.selection {
            if let Sel::Part { board, id, .. } = *s
                && !out.contains(&Sel::Board { board, id })
            {
                out.push(Sel::Board { board, id });
            }
        }
        if let Some((sheet, labels)) = self.st.part_text.as_ref().filter(|_| self.session.selection.is_empty()).map(Picked::parts)
            && let Some(sh) = project.sheets.get(sheet)
        {
            out.extend(sh.items.iter().filter(|i| matches!(&i.kind, sch::Kind::Component(c) if labels.iter().any(|l| l.get(2..) == Some(&*view::label_owner(c))))).map(|i| Sel::Sheet { sheet, id: i.id.0 }));
        }
        out
    }

    /// Once a frame: follow selection changes, and carry the selection across on a document switch.
    pub(super) fn cross_frame(&mut self) {
        // A selection change belongs to the document that was active when it was made, even when
        // a tab switch lands in the same frame.
        if self.session.selection != self.cross.seen || self.st.part_text != self.cross.seen_texts {
            self.cross_seen();
            let picked = if self.session.selection.is_empty() { &self.cross.whole } else { &self.session.selection };
            let mine: Vec<Sel> = picked.iter().copied().filter(|s| self.on_doc(self.cross.doc, s)).collect();
            self.cross.follow = !mine.is_empty();
            self.cross.sel = if mine.is_empty() { vec![] } else { self.cross_counterparts(&mine) };
        }
        if self.cross.doc != self.active {
            self.cross.doc = self.active;
            if super::prefs::get().cross_select {
                let here: Vec<Sel> = self.cross.sel.iter().copied().filter(|s| self.on_active(s)).collect();
                if !here.is_empty() && !self.session.selection.iter().any(|s| self.on_active(s)) {
                    let _ = self.session.run("edit.select", json!({"items": here}));
                    // Nothing was picked anew, so no view moves: what it came from stays lit.
                    self.cross_seen();
                    self.cross.sel = self.cross_counterparts(&here);
                    self.cross.follow = false;
                }
            }
            // Only what is on the document now showing can be edited. A selection left on another
            // document is dropped; cross probing keeps its counterpart lit on the other document.
            let keep: Vec<Sel> = self.session.selection.iter().copied().filter(|s| self.on_active(s)).collect();
            if keep.len() < self.session.selection.len() {
                let _ = self.session.run("edit.select", json!({"items": keep}));
                self.cross_seen();
                let picked = if self.session.selection.is_empty() { &self.cross.whole } else { &self.session.selection };
                let mine: Vec<Sel> = picked.iter().copied().filter(|s| self.on_active(s)).collect();
                self.cross.sel = if mine.is_empty() { vec![] } else { self.cross_counterparts(&mine) };
                self.cross.follow = false;
            }
        }
        self.cross_net_follow();
    }

    /// Make document `i` the active one: the shared step for the tree, tabs, menus and keys.
    pub(super) fn activate_doc(&mut self, i: usize) {
        let old = self.active;
        if old != i {
            // A reopened tab may have moved the documents, so name the document left behind.
            self.cross.doc = old;
        }
        self.active = i;
        self.fp_own_layer();
        self.cross_frame();
    }

    fn cross_seen(&mut self) {
        self.cross.seen.clone_from(&self.session.selection);
        self.cross.seen_texts.clone_from(&self.st.part_text);
        self.cross.whole = self.whole_parts();
    }

    /// Whether document `i` is on screen: in a window of its own, in a tile or in front.
    fn doc_on_screen(&self, i: usize) -> bool {
        !self.v3_shows(i) && (self.is_out(i) || !self.home.active && (self.main_doc() == Some(i) || self.is_tiled(i)))
    }

    /// Once a frame, after [`Shell::cross_frame`]: move the other views to what was just selected,
    /// once nothing is being dragged or boxed.
    pub(super) fn cross_follow(&mut self, ctx: &egui::Context) {
        self.cross_show(ctx);
        if !(self.cross.follow || self.cross.centre) || self.drag.is_some() || self.opts.boxsel.is_some() || self.opts.carry != 0 || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        self.cross.follow = false;
        let force = std::mem::take(&mut self.cross.centre);
        if !super::prefs::get().cross_select {
            return;
        }
        for i in 0..self.docs.len() {
            if !self.doc_on_screen(i) {
                continue;
            }
            let parts = self.cross.sel.clone();
            self.cross_look(ctx, i, &parts, force);
        }
    }

    /// Move the view of document `i` to those of `parts` that are on it.
    fn cross_look(&mut self, ctx: &egui::Context, i: usize, parts: &[Sel], force: bool) {
        let boxes: Vec<Rect> = parts.iter().filter(|s| self.on_doc(i, s)).filter_map(|s| part_box(&self.session.project, s)).collect();
        let doc = &mut self.docs[i];
        let Some((canvas, free)) = doc.drawn else { return };
        if let Some((centre, zoom)) = look(canvas, free, doc.centre, doc.zoom, &boxes, force) {
            (doc.centre, doc.zoom, doc.fit) = (centre, zoom, None);
            ctx.request_repaint();
        }
    }

    /// Centre the document a button opened on its part, once it has been drawn and has a size.
    fn cross_show(&mut self, ctx: &egui::Context) {
        let Some(parts) = self.cross.show.take() else { return };
        // Turned away from, or gone: forget it.
        if !parts.first().is_some_and(|s| self.on_active(s)) || self.v3_shows(self.active) {
            return;
        }
        if self.docs[self.active].drawn.is_some() && self.doc_on_screen(self.active) {
            self.cross_look(ctx, self.active, &parts, true);
        } else {
            self.cross.show = Some(parts);
            ctx.request_repaint();
        }
    }

    /// "Show on Board" or "Show on Schematic" in Properties of the selected part.
    pub(super) fn show_other_button(&mut self, ui: &mut egui::Ui) {
        let [sel] = self.session.selection[..] else { return };
        let text = if matches!(sel, Sel::Sheet { .. }) { "Show on Board" } else { "Show on Schematic" };
        let p = &self.session.project;
        let name = match sel {
            Sel::Sheet { sheet, id } => p.sheets.get(sheet).and_then(|s| s.items.iter().find(|i| i.id.0 == id)).and_then(|i| match &i.kind {
                sch::Kind::Component(c) => Some(c.designator.clone()),
                _ => None,
            }),
            Sel::Board { board, id } => p.boards.get(board).and_then(|b| b.components.iter().find(|c| c.id.0 == id)).map(|c| c.designator.clone()),
            Sel::Part { .. } => None,
        };
        let Some(name) = name else { return };
        let why = match sel {
            Sel::Sheet { .. } if p.boards.is_empty() => "The project has no board yet.".to_string(),
            Sel::Sheet { .. } => format!("{name} is not on the board. Design > Update PCB adds it."),
            _ => format!("{name} is not on any sheet."),
        };
        let there = self.cross_counterparts(&[sel]);
        let clicked = ui.add_enabled_ui(!there.is_empty(), |ui| super::prop_rows::button(ui, text, 13.0).on_disabled_hover_text(why).clicked()).inner;
        ui.add_space(10.0);
        if clicked {
            self.show_parts(&there);
        }
    }

    /// Open or bring forward the document with the first of `parts` (one on screen before one that
    /// is not), with those on it selected and in the middle.
    pub(super) fn show_parts(&mut self, parts: &[Sel]) {
        let at = |s: &Sel| match *s {
            Sel::Sheet { sheet, .. } => (DocKind::Schematic, sheet),
            Sel::Board { board, .. } | Sel::Part { board, .. } => (DocKind::Pcb, board),
        };
        let seen = parts.iter().find(|s| (0..self.docs.len()).any(|i| self.on_doc(i, s) && self.doc_on_screen(i)));
        let Some(&first) = seen.or(parts.first()) else { return };
        let (kind, index) = at(&first);
        self.pn_open_doc(kind, index);
        if !self.on_active(&first) {
            return;
        }
        self.show_doc(self.active);
        let here: Vec<Sel> = parts.iter().copied().filter(|s| self.on_active(s)).collect();
        let _ = self.session.run("edit.select", json!({"items": here}));
        // Where it came from stays lit and does not move.
        self.cross_seen();
        (self.cross.doc, self.cross.follow) = (self.active, false);
        self.cross.sel = self.cross_counterparts(&here);
        self.cross.show = Some(here);
    }

    fn cross_counterparts(&mut self, sel: &[Sel]) -> Vec<Sel> {
        self.cross_drawn();
        counterparts_by(&self.session.project, &self.cross.drawn.as_ref().expect("just set").1, sel)
    }

    fn cross_drawn(&mut self) -> &Names {
        let edits = self.session.edits;
        let drawn = self.cross.drawn.take().filter(|d| d.0 == edits).unwrap_or_else(|| (edits, drawn_names(&self.session.project)));
        &self.cross.drawn.insert(drawn).1
    }

    /// Open the document `designator` is on, with the part selected and in view: its sheet first or
    /// its board first, the other when it is not there. False when it is on neither.
    pub(super) fn show_part(&mut self, designator: &str, board: usize, sheet_first: bool) -> bool {
        let drawn = self.cross_drawn().get(designator).cloned().unwrap_or_else(|| designator.to_string());
        let p = &self.session.project;
        let on_board = p.boards.get(board).is_some_and(|b| b.components.iter().any(|c| c.designator == designator));
        let sheet = p.sheets.iter().position(|s| s.items.iter().any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == drawn)));
        self.be.jump = match sheet {
            Some(i) if sheet_first || !on_board => {
                self.pn_open_doc(DocKind::Schematic, i);
                drawn
            }
            _ if on_board => {
                self.pn_open_doc(DocKind::Pcb, board);
                designator.to_string()
            }
            _ => return false,
        };
        self.be_jump();
        true
    }

    /// A net highlighted on the board lights up on the sheets too (Preferences > Cross Probing).
    fn cross_net_follow(&mut self) {
        if self.net_hl != self.cross.hl_seen {
            self.cross.hl_seen = self.net_hl;
            let name = self.net_hl.and_then(|(b, n)| self.session.project.boards.get(b).and_then(|b| b.net_name(n)).map(str::to_string));
            if super::prefs::get().cross_net || name.is_none() {
                self.cross.net = name;
            }
        }
    }

    /// Highlight `name` on every document (None clears it); with cross probing of nets off, only
    /// in the kind of editor that is active.
    pub(super) fn set_net_hl(&mut self, name: Option<String>) {
        let both = super::prefs::get().cross_net || name.is_none();
        // It takes the place of what a panel lit up.
        self.pn.lit = None;
        let on_board = self.board_index().is_some();
        let board = name.as_deref().and_then(|n| self.session.project.boards.iter().enumerate().find_map(|(i, b)| b.net(n).map(|id| (i, id))));
        self.net_hl = if both || on_board { board } else { None };
        (self.cross.hl_seen, self.cross.net) = (self.net_hl, if both || !on_board { name } else { None });
    }

    pub(super) fn sheet_netlist(&mut self) -> &coppercraft_connect::Netlist {
        let edits = self.session.edits;
        if self.cross.netlist.as_ref().is_none_or(|n| n.0 != edits) {
            self.cross.netlist = Some((edits, coppercraft_connect::netlist(&self.session.project)));
        }
        &self.cross.netlist.as_ref().expect("just set").1
    }

    /// The net of the pin, wire, label or port under `raw` on sheet `si`.
    pub(super) fn sheet_net_at(&mut self, si: usize, raw: Point, tol: Coord) -> Option<String> {
        let project = self.session.project.clone();
        let sheet = project.sheets.get(si)?;
        let n = self.sheet_netlist();
        for i in &sheet.items {
            let hit = match &i.kind {
                sch::Kind::Component(c) => {
                    let pin = c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part).find(|p| c.placement.apply(p.hot()).distance(raw) <= tol as f64);
                    if let Some(net) = pin.and_then(|p| n.net_of(&c.designator, &p.number)) {
                        return Some(net.to_string());
                    }
                    false
                }
                sch::Kind::Wire { points, .. } => points.windows(2).any(|w| distance_to_segment(raw, w[0], w[1]) <= tol as f64),
                sch::Kind::NetLabel(l) => l.at.distance(raw) <= tol as f64,
                sch::Kind::PowerPort(p) => p.at.distance(raw) <= tol as f64,
                sch::Kind::Port(p) => p.at.distance(raw) <= tol as f64,
                _ => false,
            };
            if hit && let Some(net) = n.items.get(&(si, i.id)) {
                return Some(net.clone());
            }
        }
        None
    }

    /// Draw the highlighted net, and those the selected blanket covers, over sheet `si`: their wires, labels, ports and pins.
    pub(super) fn cross_draw_sheet(&mut self, p: &egui::Painter, xf: &view::Xf, si: usize) {
        let mut names: std::collections::BTreeSet<String> = self.covered(si).map(|c| c.plan.nets.clone()).unwrap_or_default();
        let bright = !names.is_empty() && self.cover_flashing(p.ctx());
        names.extend(self.cross.net.clone());
        if names.is_empty() {
            return;
        }
        let project = self.session.project.clone();
        let Some(sheet) = project.sheets.get(si) else { return };
        let n = self.sheet_netlist();
        // Pins of the nets by drawn designator: on a repeated sheet it may be any channel's.
        let pins: std::collections::HashSet<(&str, &str)> = n.nets.iter().filter(|x| names.contains(&x.name)).flat_map(|x| &x.pins).map(|p| (n.drawn_names.get(&p.designator).unwrap_or(&p.designator).as_str(), p.pin.as_str())).collect();
        let glow = Stroke::new(xf.len(25_400 * 12).max(5.0) * if bright { 2.0 } else { 1.0 }, Color32::from_rgba_unmultiplied(0x20, 0xA0, 0xFF, if bright { 220 } else { 110 }));
        let dot = |at: Point| p.circle_filled(xf.p(at), xf.len(25_400 * 18).max(6.0), Color32::from_rgba_unmultiplied(0x20, 0xA0, 0xFF, 140));
        for i in &sheet.items {
            match &i.kind {
                sch::Kind::Component(c) => {
                    for pin in c.symbol.pins.iter().filter(|q| q.part == 0 || q.part == c.part) {
                        if pins.contains(&(c.designator.as_str(), pin.number.as_str())) {
                            p.line_segment([xf.p(c.placement.apply(pin.hot())), xf.p(c.placement.apply(pin.at))], glow);
                            dot(c.placement.apply(pin.hot()));
                        }
                    }
                }
                _ if !n.nets_at(si, i.id).any(|x| names.contains(x)) => {}
                sch::Kind::Wire { points, .. } => {
                    p.add(egui::Shape::line(points.iter().map(|q| xf.p(*q)).collect(), glow));
                }
                sch::Kind::NetLabel(l) => {
                    dot(l.at);
                }
                sch::Kind::PowerPort(q) => {
                    dot(q.at);
                }
                sch::Kind::Port(q) => {
                    dot(q.at);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_select_across_by_designator() {
        let mut s = coppercraft_engine::session_with(Project::new("t"));
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, x) in [("R1", 1000), ("R2", 2000)] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), "1000mil"], "designator": d})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let p = &s.project;
        let r2_sheet = p.sheets[0].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R2")).unwrap().id.0;
        let r2_board = p.boards[0].components.iter().find(|c| c.designator == "R2").unwrap().id.0;
        assert_eq!(counterparts(p, &[Sel::Sheet { sheet: 0, id: r2_sheet }]), vec![Sel::Board { board: 0, id: r2_board }]);
        assert_eq!(counterparts(p, &[Sel::Board { board: 0, id: r2_board }]), vec![Sel::Sheet { sheet: 0, id: r2_sheet }]);
        // A wire or track has no counterpart.
        assert!(counterparts(p, &[Sel::Sheet { sheet: 0, id: 9999 }]).is_empty());
    }

    /// R1 on a sheet that Main uses twice, with its board.
    fn two_channels() -> coppercraft_engine::Session {
        let mut s = coppercraft_engine::session_with(Project::new("t"));
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Channel"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        for y in ["2000mil", "4000mil"] {
            s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["2000mil", y], "child_sheet": "Channel"})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s
    }

    #[test]
    fn a_part_on_a_repeated_sheet_selects_every_channel() {
        let s = two_channels();
        let p = &s.project;
        let r1 = Sel::Sheet { sheet: 1, id: p.sheets[1].items[0].id.0 };
        let board: Vec<Sel> = p.boards[0].components.iter().map(|c| Sel::Board { board: 0, id: c.id.0 }).collect();
        assert_eq!(board.len(), 2);
        assert_eq!(counterparts(p, &[r1]), board);
        assert_eq!(counterparts(p, &board[1..]), vec![r1]);
    }

    #[test]
    fn a_view_moves_only_for_a_part_that_cannot_be_seen() {
        let canvas = Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(800.0, 600.0));
        // A panel covers the left quarter.
        let free = Rect::from_min_max(egui::pos2(200.0, 0.0), canvas.max);
        let part = |x: f32, y: f32, w: f32| Rect::from_min_size(egui::pos2(x, y), vec2(w, w / 2.0));
        let at = egui::pos2(0.0, 0.0);
        // 50 points across and in the free part: stays.
        assert_eq!(look(canvas, free, at, 1.0, &[part(0.0, 0.0, 50.0)], false), None);
        // Under the panel, off the canvas, or 30 points across: moves.
        for p in [part(-380.0, 0.0, 50.0), part(900.0, 0.0, 50.0), part(0.0, 0.0, 30.0)] {
            let (centre, zoom) = look(canvas, free, at, 1.0, &[p], false).expect("moves");
            // A quarter of the shorter side, in the middle of what is free.
            assert!((p.width() * zoom - 150.0).abs() < 0.01, "{zoom}");
            let middle = canvas.center() + vec2(p.center().x - centre.x, centre.y - p.center().y) * zoom;
            assert!(middle.distance(free.center()) < 0.01, "{middle:?}");
            assert_eq!(look(canvas, free, centre, zoom, &[p], false), None, "once shown it stays");
        }
        // Never closer than the closest the wheel goes.
        assert_eq!(look(canvas, free, at, 1.0, &[part(900.0, 0.0, 0.1)], false).unwrap().1, 50.0);
        // Several: any one in view holds it, however small; otherwise all are fitted.
        let far = [part(2000.0, 0.0, 40.0), part(6000.0, 0.0, 40.0)];
        assert_eq!(look(canvas, free, at, 1.0, &[far[0], part(0.0, 0.0, 10.0)], false), None);
        let (centre, zoom) = look(canvas, free, at, 1.0, &far, false).expect("moves");
        for p in far {
            let at = |q: Pos2| canvas.center() + vec2(q.x - centre.x, centre.y - q.y) * zoom;
            assert!(free.contains_rect(Rect::from_two_pos(at(p.min), at(p.max))));
        }
        assert_eq!(look(canvas, free, at, 1.0, &[], false), None);
        // A double-click or a button moves it even to a part in view, but never to nothing.
        assert!(look(canvas, free, at, 1.0, &[part(0.0, 0.0, 50.0)], true).is_some());
        assert_eq!(look(canvas, free, at, 1.0, &[], true), None);
    }

    /// Two sheets with a wire on each, and the shell showing the first.
    fn two_sheets() -> Shell {
        let mut s = coppercraft_engine::session();
        for name in ["Main", "Power"] {
            s.run("sch.sheet.add", json!({"name": name})).unwrap();
        }
        for sheet in [0, 1] {
            s.run("sch.place.wire", json!({"sheet": sheet, "points": [[0, 0], ["1000mil", 0]]})).unwrap();
        }
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.np_use(s, String::new());
        shell
    }

    fn wire_id(shell: &Shell, sheet: usize) -> u64 {
        shell.session.project.sheets[sheet].items.iter().find_map(|i| matches!(i.kind, sch::Kind::Wire { .. }).then_some(i.id.0)).unwrap()
    }

    fn select_wire(shell: &mut Shell, sheet: usize) -> u64 {
        let id = wire_id(shell, sheet);
        shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet, id }]})).unwrap();
        id
    }

    #[test]
    fn opening_another_sheet_from_the_tree_drops_the_old_documents_selection() {
        let mut shell = two_sheets();
        let main = select_wire(&mut shell, 0);
        shell.pn_open_doc(DocKind::Schematic, 1);
        assert_eq!(shell.sheet_index(), Some(1), "Power is showing");
        assert!(shell.session.selection.is_empty(), "{:?}", shell.session.selection);
        shell.dispatch("edit.delete");
        assert!(shell.session.project.sheets[0].items.iter().any(|i| i.id.0 == main), "the wire on Main is still there");
    }

    #[test]
    fn opening_another_sheet_by_tab_drops_the_old_documents_selection() {
        let mut shell = two_sheets();
        // Both sheets have a tab once they have been opened.
        shell.pn_open_doc(DocKind::Schematic, 1);
        shell.pn_open_doc(DocKind::Schematic, 0);
        let main = select_wire(&mut shell, 0);
        let tab = shell.docs.iter().position(|d| d.sheet() == Some(1)).unwrap();
        shell.show_doc(tab);
        assert_eq!(shell.sheet_index(), Some(1), "Power is showing");
        assert!(shell.session.selection.is_empty(), "{:?}", shell.session.selection);
        shell.dispatch("edit.delete");
        assert!(shell.session.project.sheets[0].items.iter().any(|i| i.id.0 == main), "the wire on Main is still there");
    }

    #[test]
    fn opening_another_sheet_drops_a_selected_sheet_symbol_on_the_old_one() {
        let mut s = coppercraft_engine::session();
        for name in ["Main", "Power"] {
            s.run("sch.sheet.add", json!({"name": name})).unwrap();
        }
        let symbol = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "child_sheet": "Power"})).unwrap()["id"].as_u64().unwrap();
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.np_use(s, String::new());
        shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: 0, id: symbol }]})).unwrap();
        shell.pn_open_doc(DocKind::Schematic, 1);
        assert!(shell.session.selection.is_empty(), "{:?}", shell.session.selection);
        shell.dispatch("edit.delete");
        assert!(shell.session.project.sheets[0].items.iter().any(|i| i.id.0 == symbol), "the sheet symbol on Main is still there");
    }

    #[test]
    fn cross_probe_keeps_the_part_lit_on_both_documents_after_opening_the_other() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.np_use(s, String::new());
        let sheet_part = Sel::Sheet { sheet: 0, id: shell.session.project.sheets[0].items.iter().find(|i| matches!(i.kind, sch::Kind::Component(_))).unwrap().id.0 };
        let board_part = Sel::Board { board: 0, id: shell.session.project.boards[0].components[0].id.0 };
        shell.session.run("edit.select", json!({"items": [sheet_part]})).unwrap();
        shell.pn_open_doc(DocKind::Pcb, 0);
        assert_eq!(shell.session.selection, [board_part], "what is selected is on the board, which is showing");
        assert!(shell.marked_on(0).contains(&sheet_part), "the part stays lit on the sheet: {:?}", shell.marked_on(0));
        assert!(shell.marked_on(shell.active).contains(&board_part), "and on the board: {:?}", shell.marked_on(shell.active));
    }

    #[test]
    fn esc_with_the_select_tool_clears_the_selection_on_every_document() {
        let mut shell = two_sheets();
        let main = wire_id(&shell, 0);
        let power = wire_id(&shell, 1);
        shell.session.selection = vec![Sel::Sheet { sheet: 0, id: main }, Sel::Sheet { sheet: 1, id: power }];
        shell.dispatch("app.cancel");
        assert!(shell.session.selection.is_empty(), "{:?}", shell.session.selection);
        assert_eq!(shell.session.project.sheets[0].items.len(), 1);
        assert_eq!(shell.session.project.sheets[1].items.len(), 1);
    }

    #[test]
    fn channel_names_are_kept_until_the_next_edit() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session = two_channels();
        let r1 = Sel::Sheet { sheet: 1, id: s.session.project.sheets[1].items[0].id.0 };
        assert_eq!(s.cross_counterparts(&[r1]).len(), 2);
        // A mark in what was kept is still there: another click did not work it out again.
        s.cross.drawn.as_mut().unwrap().1.insert("mark".into(), "mark".into());
        assert_eq!(s.cross_counterparts(&[r1]).len(), 2);
        assert!(s.cross.drawn.as_ref().unwrap().1.contains_key("mark"));
        s.session.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["2000mil", "6000mil"], "child_sheet": "Channel"})).unwrap();
        s.session.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(s.cross_counterparts(&[r1]).len(), 3);
        assert!(!s.cross.drawn.as_ref().unwrap().1.contains_key("mark"));
    }
}
