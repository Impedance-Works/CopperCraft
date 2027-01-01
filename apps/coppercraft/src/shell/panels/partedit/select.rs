//! Selecting in the symbol and footprint editor with the Select tool: a click, a box dragged from
//! empty canvas (by the sheet's and the board's own rules, see shell/boxsel.rs), and moving,
//! deleting and showing what is selected.

use super::super::super::boxsel::{self, BoxSel, How, combine};
use super::*;
use super::pick::Hit;
use coppercraft_engine::commands::part_items;
use coppercraft_model::geom::Rect;
use coppercraft_model::{Id, Shared};
use coppercraft_parts::Part;

/// The pins and shapes, or pads and footprint items, a box `r` selects.
pub(super) fn hits(part: &Part, symbol: bool, unit: u32, r: Rect, window: bool) -> Vec<PeSel> {
    if !symbol {
        let items = &part.footprint.items;
        let b = pcb::Board { items: items.iter().cloned().map(Shared::from).collect(), ..Default::default() };
        let shown = |l: pcb::Layer| FP_LAYERS.contains(&(l, true));
        return boxsel::board_hits(&b, r, window, u16::MAX, &shown, false).into_iter().map(|id| PeSel::on_footprint(part, id)).collect();
    }
    // The symbol as a sheet of its own: a pin is a line from its body end to its electrical end.
    let sym = unit_symbol(part, unit);
    let pins = sym.pins.iter().map(|p| sch::Kind::Wire { points: vec![p.at, p.hot()], style: Default::default() });
    let shapes = sym.shapes.iter().map(|s| if let sch::Shape::Text(t) = s { sch::Kind::Text(t.clone()) } else { sch::Kind::Shape(s.clone()) });
    let items = pins.chain(shapes).enumerate().map(|(i, kind)| Shared::from(sch::Item { id: Id(i as u64), origin: None, style: Default::default(), kind })).collect();
    let sheet = sch::Sheet { items, ..Default::default() };
    boxsel::sheet_hits(&sheet, r, window).into_iter().map(|i| {
        let i = i as usize;
        match sym.pins.get(i) {
            Some(p) => PeSel::Pin { part: part.id.clone(), unit, index: i, number: p.number.clone() },
            None => PeSel::Shape(i - sym.pins.len()),
        }
    }).collect()
}

impl PeState {
    /// Put down a tool the tab does not have, as when a symbol's Pin tool meets a footprint tab.
    pub(super) fn keep_tool(&mut self, symbol: bool) {
        let tools: &[PeTool] = if symbol { &PeTool::SYMBOL } else { &PeTool::FOOTPRINT };
        if !tools.contains(&self.tool) {
            self.tool = PeTool::Select;
            self.points.clear();
        }
    }

    /// The part canvas shows this document: a selection made on another one ends.
    pub(super) fn enter(&mut self, part: &str, symbol: bool) {
        if self.on.0 == part && self.on.1 == symbol {
            return;
        }
        if !self.on.0.is_empty() {
            self.sel.clear();
            self.drop_drag();
            self.keep_tool(symbol);
        }
        self.on = (part.into(), symbol);
    }

    /// Let go of a box, a move, a shape being drawn or a paste without doing it. True when there was one.
    pub(in crate::shell) fn drop_drag(&mut self) -> bool {
        let drawing = self.draw.take().is_some();
        if drawing {
            self.points.clear();
        }
        drawing | std::mem::take(&mut self.paste) | self.boxsel.take().is_some() | self.grab.take().is_some()
    }
}

impl Shell {
    /// A click with the Select tool: on nothing it clears, and Shift
    /// adds an object or takes a selected one out, as on a sheet.
    pub(super) fn pe_select_click(&mut self, part: &Part, symbol: bool, raw: Point, tol: Coord) {
        let held = self.opts.shift || self.dev.shift;
        let st = &mut self.pn.pe;
        let on = hit(part, symbol, raw, tol, st.unit).map(|h| h.sel).into_iter().collect();
        st.sel = combine(&st.sel, on, if held { How::Toggle } else { How::Replace });
    }

    /// Press on a part canvas: on an object it takes hold of the selection, on nothing it starts a
    /// box. False when no part is open in this tab.
    pub(in crate::shell) fn pe_drag_begin(&mut self, start: Point, tol: Coord) -> bool {
        let Some((part, symbol)) = self.pe_active() else { return false };
        let (shift, ctrl) = (self.opts.shift || self.dev.shift, self.opts.ctrl || self.dev.ctrl);
        let st = &mut self.pn.pe;
        if st.paste {
            return true;
        }
        if st.tool.two_points() {
            self.pe_draw_begin(start, tol);
            return true;
        }
        if st.tool != PeTool::Select {
            return true;
        }
        match hit(&part, symbol, start, tol, st.unit) {
            Some(Hit { sel, inside }) if !inside || st.sel.contains(&sel) => {
                if !st.sel.contains(&sel) {
                    st.sel = vec![sel];
                }
                st.grab = Some(start);
            }
            // Empty canvas, or inside a shape that is not selected: the pins on a body are boxed.
            _ => st.boxsel = Some(BoxSel::new(start, shift, ctrl)),
        }
        true
    }

    /// Release: the box selects, or the selection moves in one undo step.
    pub(in crate::shell) fn pe_drag_end(&mut self, end: Point) -> bool {
        let Some((part, symbol)) = self.pe_active() else { return false };
        if self.pn.pe.paste {
            self.pe_paste_click(&part, symbol, end, true);
        } else if let Some(d) = self.pn.pe.draw.take() {
            self.pe_draw_end(d, end, symbol);
        } else if let Some(b) = self.pn.pe.boxsel.take() {
            self.pn.pe.sel = self.pe_box_result(&b, &part, symbol, end);
        } else if let Some(start) = self.pn.pe.grab.take()
            && let by = snap(end - start, self.pe_drag_step(symbol))
            && by != Point::ZERO
            && let Some(mut params) = self.pe_picked(&part)
        {
            params["by"] = json!([by.x, by.y]);
            self.pe_run("part.item.move", params);
        }
        true
    }

    /// The grid a drag moves by: none on a footprint with Ctrl held. A symbol's pins stay on it.
    fn pe_drag_step(&self, symbol: bool) -> Coord {
        if !symbol && (self.opts.ctrl || self.dev.ctrl) { 1 } else { step(symbol) }
    }

    fn pe_box_result(&self, b: &BoxSel<PeSel>, part: &Part, symbol: bool, cur: Point) -> Vec<PeSel> {
        let st = &self.pn.pe;
        combine(&st.sel, hits(part, symbol, st.unit, Rect::new(b.start, cur), b.window(cur)), b.how)
    }

    /// Each frame while the box is out.
    pub(super) fn pe_box_frame(&mut self, p: &egui::Painter, xf: &view::Xf, part: &Part, symbol: bool, cur: Point) {
        let Some(mut b) = self.pn.pe.boxsel.take() else { return };
        b.frame(p, xf, cur, |b| self.pe_box_result(b, part, symbol, cur));
        self.pn.pe.boxsel = Some(b);
    }

    /// `part` with the selection moved as far as it has been dragged.
    pub(super) fn pe_dragged(&self, part: Part, symbol: bool, now: Option<Point>) -> Part {
        match (self.pn.pe.grab, now, self.pe_picked(&part)) {
            (Some(start), Some(now), Some(items)) => part_items::moved(part, items, snap(now - start, self.pe_drag_step(symbol))),
            _ => part,
        }
    }

    /// The selection as `part.item.move` and `part.item.remove` take it. None with nothing of
    /// `part` selected.
    pub(super) fn pe_picked(&self, part: &Part) -> Option<Value> {
        let mut unit = self.pn.pe.unit.min(part.unit_count());
        let (mut pins, mut shapes, mut ids) = (vec![], vec![], vec![]);
        for s in &self.pn.pe.sel {
            match s {
                PeSel::Pin { part: owner, unit: u, index, number } if *owner == part.id => {
                    unit = *u;
                    pins.push(json!({"pin": number, "index": index}));
                }
                PeSel::Pin { .. } => {}
                PeSel::Shape(i) => shapes.push(*i),
                PeSel::Pad(id) | PeSel::Item(id) => ids.push(*id),
            }
        }
        let any = !(pins.is_empty() && shapes.is_empty() && ids.is_empty());
        any.then(|| json!({"unit": unit, "pins": pins, "shapes": shapes, "ids": ids}))
    }

    /// Delete everything selected, in one undo step.
    pub(super) fn pe_delete(&mut self, part: &Part) {
        let picked = self.pe_picked(part);
        self.pn.pe.sel.clear();
        if let Some(params) = picked {
            self.pe_run("part.item.remove", params);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: Coord = 10 * MIL;

    fn at(x: Coord, y: Coord) -> Point {
        pt(x * MIL, y * MIL)
    }

    /// A new symbol: pins 1 and 2 on the left, 100 mil apart, and a body to their right.
    fn symbol() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor.add");
        s.dispatch("part.pin_editor.add");
        s.pe_run("part.shape.add", json!({"shape": "rect", "a": ["-200mil", "100mil"], "b": ["200mil", "-200mil"]})).unwrap();
        s.dispatch("part.tool.select");
        s.pn.pe.sel.clear();
        s
    }

    fn drag(s: &mut Shell, a: Point, b: Point) {
        s.drag_begin(a, TOL);
        s.drag_end(b);
    }

    fn part(s: &Shell) -> Part {
        s.pe_active().unwrap().0
    }

    #[test]
    fn a_box_on_the_symbol_canvas_selects_by_the_sheets_rules() {
        let mut s = symbol();
        let pin = |s: &Shell, i: usize| PeSel::Pin { part: part(s).id, unit: 1, index: i, number: (i + 1).to_string() };
        // Left to right: only what is wholly inside.
        drag(&mut s, at(-450, 50), at(-150, -150));
        assert_eq!(s.pn.pe.sel, [pin(&s, 0), pin(&s, 1)], "the body runs out of the box");
        // Right to left: all it touches.
        drag(&mut s, at(-150, -50), at(-350, -150));
        assert_eq!(s.pn.pe.sel, [pin(&s, 1), PeSel::Shape(0)]);
        // Shift adds, Ctrl toggles.
        s.dev.shift = true;
        drag(&mut s, at(-450, 50), at(-150, -50));
        assert_eq!(s.pn.pe.sel, [pin(&s, 1), PeSel::Shape(0), pin(&s, 0)]);
        (s.dev.shift, s.dev.ctrl) = (false, true);
        drag(&mut s, at(-450, 50), at(-150, -50));
        assert_eq!(s.pn.pe.sel, [pin(&s, 1), PeSel::Shape(0)]);
        s.dev.ctrl = false;
        s.pe_click(at(1000, 1000), true, TOL);
        assert!(s.pn.pe.sel.is_empty(), "a click on empty canvas clears");
    }

    #[test]
    fn a_drag_from_inside_an_unselected_body_draws_a_box_and_moves_a_selected_one() {
        let mut s = symbol();
        let before = part(&s).symbol;
        drag(&mut s, at(0, 50), at(-450, -150));
        assert_eq!((part(&s).symbol, s.pn.pe.sel.len()), (before.clone(), 3), "both pins and the body are touched");
        s.pe_click(at(0, 0), true, TOL);
        assert_eq!(s.pn.pe.sel, [PeSel::Shape(0)]);
        drag(&mut s, at(0, 0), at(100, 0));
        let now = part(&s).symbol;
        assert_eq!((now.shapes[0].bbox().min, &now.pins), (before.shapes[0].bbox().min + at(100, 0), &before.pins));
        // By its border it moves without being selected first.
        s.pn.pe.sel.clear();
        drag(&mut s, at(0, 100), at(0, 200));
        assert_eq!(part(&s).symbol.shapes[0].bbox().min, before.shapes[0].bbox().min + at(100, 100));
    }

    #[test]
    fn shift_click_adds_an_item_and_takes_a_selected_one_out() {
        let mut s = symbol();
        s.pe_click(at(-300, 0), true, TOL);
        s.dev.shift = true;
        s.pe_click(at(0, 0), true, TOL);
        assert_eq!(s.pn.pe.sel.len(), 2);
        s.pe_click(at(-300, 0), true, TOL);
        assert_eq!(s.pn.pe.sel, [PeSel::Shape(0)]);
        s.pe_click(at(1000, 1000), true, TOL);
        assert_eq!(s.pn.pe.sel.len(), 1, "a missed Shift+click keeps the selection");
    }

    #[test]
    fn a_box_selection_deletes_in_one_undo_step() {
        let mut s = symbol();
        let before = part(&s).symbol;
        drag(&mut s, at(-450, 150), at(250, -250));
        assert_eq!(s.pn.pe.sel.len(), 3);
        s.dispatch("edit.delete");
        assert!(part(&s).symbol.pins.is_empty() && part(&s).symbol.shapes.is_empty());
        s.dispatch("edit.undo");
        assert_eq!(part(&s).symbol, before);
    }

    #[test]
    fn a_box_on_the_footprint_canvas_selects_pads_and_graphics() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        let mm = 1_000_000;
        for x in [0, 3] {
            s.pe_run("part.pad.add", json!({"at": [x * mm, 0], "size": ["1mm", "1mm"]})).unwrap();
        }
        s.pe_run("part.graphic.add", json!({"shape": "line", "a": [-mm, 2 * mm], "b": [4 * mm, 2 * mm], "layer": "silk"})).unwrap();
        s.dispatch("part.tool.select");
        drag(&mut s, pt(-2 * mm, 3 * mm), pt(mm, -mm));
        assert_eq!(s.pn.pe.sel, [PeSel::Pad(1)], "the silk line runs out of the box");
        drag(&mut s, pt(mm, 3 * mm), pt(-2 * mm, -mm));
        assert_eq!(s.pn.pe.sel.len(), 2, "touching takes the line too");
        s.dispatch("edit.delete");
        assert_eq!(part(&s).footprint.items.len(), 1);
    }

    #[test]
    fn a_window_on_a_wide_footprint_pad_takes_its_real_outline() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        s.pe_run("part.pad.add", json!({"at": [0, 0], "size": ["4mm", "1mm"]})).unwrap();
        s.dispatch("part.tool.select");
        drag(&mut s, pt(-2_100_000, -600_000), pt(2_100_000, 600_000));
        assert_eq!(s.pn.pe.sel.len(), 1, "the window fits the pad itself, not a 4 mm square");
    }

    #[test]
    fn switching_part_tabs_drops_a_tool_the_tab_does_not_have() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        assert_eq!(s.pn.pe.tool, PeTool::Pin);
        let ctx = egui::Context::default();
        drop(super::super::tests::canvas(&mut s, &ctx, vec![]));
        assert_eq!(s.pn.pe.tool, PeTool::Pin, "a new component keeps its Pin tool on its symbol tab");
        let foot = s.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb && d.page.part().is_some()).unwrap();
        s.active = foot;
        drop(super::super::tests::canvas(&mut s, &ctx, vec![]));
        assert_eq!(s.pn.pe.tool, PeTool::Select, "the footprint tab has no Pin tool");
    }

    /// The real pointer on the drawn canvas, which had no answer to a drag at all.
    #[test]
    fn a_pointer_drag_on_the_canvas_draws_the_box_and_selects() {
        let mut s = symbol();
        let ctx = egui::Context::default();
        let frame = |s: &mut Shell, events| drop(super::super::tests::canvas(s, &ctx, events));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut s, vec![]);
        frame(&mut s, vec![]);
        let d = &s.docs[s.active];
        let xf = view::Xf { screen: pos2(500.0, 400.0), centre: d.centre, zoom: d.zoom };
        let (a, b) = (xf.p(at(-450, 50)), xf.p(at(-150, -150)));
        frame(&mut s, vec![egui::Event::PointerMoved(a)]);
        frame(&mut s, vec![button(a, true)]);
        frame(&mut s, vec![egui::Event::PointerMoved(a + (b - a) / 2.0)]);
        frame(&mut s, vec![egui::Event::PointerMoved(b)]);
        assert_eq!(s.pn.pe.boxsel.as_ref().and_then(|b| b.shown()).map(<[_]>::len), Some(2), "both pins light up before the release");
        frame(&mut s, vec![button(b, false)]);
        assert_eq!((s.pn.pe.sel.len(), s.pn.pe.boxsel.is_none()), (2, true));
    }

    #[test]
    fn dragging_moves_a_pin_alone_or_with_the_selection_and_undo_puts_it_back() {
        let mut s = symbol();
        let before = part(&s).symbol;
        // One pin that was not selected: it alone moves, by whole grid steps.
        drag(&mut s, at(-300, 0), at(-352, 97));
        let now = part(&s).symbol;
        assert_eq!((now.pins[0].at, &now.pins[1], &now.shapes), (before.pins[0].at + at(-50, 100), &before.pins[1], &before.shapes));
        s.dispatch("edit.undo");
        assert_eq!(part(&s).symbol, before);
        // One of a selection carries the rest.
        drag(&mut s, at(-450, 150), at(250, -250));
        drag(&mut s, at(-300, 0), at(-195, 52));
        let now = part(&s).symbol;
        assert!((0..2).all(|i| now.pins[i].at == before.pins[i].at + at(100, 50)));
        assert_eq!(now.shapes[0].bbox().max, before.shapes[0].bbox().max + at(100, 50));
        assert_eq!(s.pn.pe.sel.len(), 3, "still selected");
        s.dispatch("edit.undo");
        assert_eq!(part(&s).symbol, before);
    }

    #[test]
    fn dragging_moves_a_line_a_rectangle_an_arc_and_text() {
        let mut s = symbol();
        for (shape, grab) in [
            (json!({"shape": "line", "a": ["1000mil", 0], "b": ["1200mil", 0]}), at(1100, 0)),
            (json!({"shape": "rect", "a": ["1000mil", "1000mil"], "b": ["1200mil", "1100mil"]}), at(1000, 1050)),
            (json!({"shape": "arc", "centre": ["2000mil", 0], "radius": "100mil"}), at(2100, 0)),
            (json!({"shape": "text", "at": ["2000mil", "1000mil"], "text": "VCC"}), at(2000, 1000)),
        ] {
            let i = s.pe_run("part.shape.add", shape).unwrap()["index"].as_u64().unwrap() as usize;
            let before = part(&s).symbol.shapes;
            drag(&mut s, grab, grab + at(100, -50));
            let now = part(&s).symbol.shapes;
            assert_eq!(now[i].bbox().min, before[i].bbox().min + at(100, -50));
            assert_eq!(now[..i], before[..i], "nothing else moved");
            s.dispatch("edit.undo");
            assert_eq!(part(&s).symbol.shapes, before);
        }
    }
}
