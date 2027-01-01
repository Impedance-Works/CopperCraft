//! Placing a shape made of two points in the symbol and footprint editor: a line, rectangle,
//! rounded rectangle, ellipse or fill. Two clicks give the points, or one drag from the first to
//! the second.

use super::*;
use crate::shell::two_points::Press;
use coppercraft_parts::Part;

impl PeTool {
    pub(super) fn two_points(self) -> bool {
        self.line() || matches!(self, PeTool::Rect | PeTool::RoundRect | PeTool::Ellipse | PeTool::Fill)
    }

    fn line(self) -> bool {
        matches!(self, PeTool::Line | PeTool::Silk | PeTool::Courtyard)
    }
}

impl Shell {
    /// Press with a two-point tool: the first point, unless there is one already.
    pub(super) fn pe_draw_begin(&mut self, start: Point, tol: Coord) {
        let second = !self.pn.pe.points.is_empty();
        if !second {
            self.pe_click(start, true, tol);
        }
        self.pn.pe.draw = Some(Press::new(start, tol, second));
    }

    /// Release: the second point. A press let go where it was made is only the first click.
    pub(super) fn pe_draw_end(&mut self, d: Press, end: Point, symbol: bool) {
        let st = &self.pn.pe;
        let Some(&first) = st.points.first().filter(|_| st.tool.two_points()) else { return };
        if d.is_click(end, snap(end, step(symbol)) == first) {
            return;
        }
        self.pe_click(end, true, d.tol);
        // A line drawn in one drag is finished: the next press starts another.
        if !d.second && self.pn.pe.tool.line() {
            self.pn.pe.points.clear();
        }
    }

    /// Let go of a shape being dragged. True when there was one.
    pub(in crate::shell) fn pe_drop_draw(&mut self) -> bool {
        self.pn.pe.draw.is_some() && self.pn.pe.drop_drag()
    }

    /// A point of a two-point shape, already on the grid.
    pub(super) fn pe_two_points(&mut self, part: &Part, symbol: bool, at: Point) {
        let st = &mut self.pn.pe;
        let Some(&first) = st.points.first() else {
            st.points.push(at);
            return;
        };
        // The same point again lets go of it, which is also how a chain of lines ends.
        if at == first {
            st.points.clear();
            return;
        }
        // A flat rectangle or ellipse would have nothing in it: wait for a point that makes one.
        if !st.tool.line() && (at.x == first.x || at.y == first.y) {
            return;
        }
        st.points.clear();
        let tool = st.tool;
        let xy = |q: Point| if symbol { json!([mils(q.x), mils(q.y)]) } else { json!([mms(q.x), mms(q.y)]) };
        let mut p = json!({"a": xy(first), "b": xy(at)});
        p["shape"] = json!(match tool {
            PeTool::Rect => "rect",
            PeTool::RoundRect => "round_rect",
            PeTool::Fill => "fill",
            PeTool::Ellipse => "ellipse",
            _ => "line",
        });
        if tool == PeTool::Ellipse {
            p = json!({"shape": "ellipse", "centre": xy(first), "radius": xy(pt((at.x - first.x).abs(), (at.y - first.y).abs()))});
        }
        if symbol {
            p = self.pe_unit(part, p);
        } else {
            let layer = if tool == PeTool::Courtyard { "courtyard".into() } else { self.pe_layer() };
            p["layer"] = json!(layer);
        }
        let made = self.pe_run(if symbol { "part.shape.add" } else { "part.graphic.add" }, p);
        if tool.line() {
            // Lines chain on from where the last one ended, as Altium's do.
            self.pn.pe.points.push(at);
        } else if let Some(v) = made.filter(|_| tool != PeTool::Rect) {
            let sel = if symbol { v["index"].as_u64().map(|i| PeSel::Shape(i as usize)) } else { v["ids"][0].as_u64().map(PeSel::Item) };
            self.pn.pe.sel = sel.into_iter().collect();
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

    /// A new symbol with nothing in it, and `tool` in hand.
    fn symbol(tool: &str) -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch(tool);
        s
    }

    fn drag(s: &mut Shell, a: Point, b: Point) {
        s.drag_begin(a, TOL);
        s.drag_end(b);
    }

    fn shapes(s: &Shell) -> Vec<sch::Shape> {
        s.pe_active().unwrap().0.symbol.shapes
    }

    #[test]
    fn a_drag_places_the_same_shape_as_two_clicks() {
        for tool in ["part.tool.line", "part.tool.rect", "schlib.place.rounded_rectangle", "schlib.place.ellipse"] {
            let (mut dragged, mut clicked) = (symbol(tool), symbol(tool));
            let none = shapes(&dragged).len();
            // Off the grid on purpose: both ways snap.
            let (a, b) = (at(-198, 103), at(204, -97));
            drag(&mut dragged, a, b);
            clicked.pe_click(a, true, TOL);
            assert_eq!(shapes(&clicked).len(), none, "{tool}: one click only starts it");
            clicked.pe_click(b, true, TOL);
            assert_eq!(shapes(&dragged).len(), none + 1, "{tool}");
            assert_eq!(shapes(&dragged), shapes(&clicked), "{tool}");
            assert!(dragged.pn.pe.points.is_empty(), "{tool}: the next press starts a new shape");
        }
    }

    #[test]
    fn a_drag_places_footprint_lines_and_fills() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        for (n, tool) in ["part.tool.silk", "part.tool.courtyard", "part.tool.fill"].into_iter().enumerate() {
            s.dispatch(tool);
            drag(&mut s, pt(0, 0), pt(2_000_000, 1_000_000));
            assert_eq!(s.pe_active().unwrap().0.footprint.items.len(), n + 1, "{tool}");
        }
    }

    #[test]
    fn the_courtyard_tool_draws_on_the_courtyard_layer() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.courtyard");
        drag(&mut s, pt(0, 0), pt(2_000_000, 1_000_000));
        let p = s.pe_active().unwrap().0;
        assert!(!p.footprint.items.is_empty());
        assert!(p.footprint.items.iter().all(|i| matches!(&i.kind, pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } if *layer == pcb::Layer::COURTYARD)), "{:?}", p.footprint.items);
    }

    #[test]
    fn a_press_let_go_in_place_is_the_first_click_and_nothing_flat_is_made() {
        let mut s = symbol("part.tool.rect");
        let none = shapes(&s).len();
        // Inside the click's reach, then further but on the same grid point.
        for end in [at(5, 0), at(20, 0)] {
            drag(&mut s, at(0, 0), end);
            assert_eq!((shapes(&s).len(), s.pn.pe.points.clone()), (none, vec![at(0, 0)]));
            s.dispatch("app.cancel");
        }
        drag(&mut s, at(0, 0), at(0, 0));
        s.pe_click(at(200, 0), true, TOL);
        assert_eq!(shapes(&s).len(), none, "a flat rectangle is not made");
        s.pe_click(at(200, 100), true, TOL);
        assert_eq!(shapes(&s).len(), none + 1, "the second click still finishes it");
    }

    #[test]
    fn a_smudged_second_click_still_ends_the_shape() {
        let mut s = symbol("part.tool.rect");
        let none = shapes(&s).len();
        s.pe_click(at(0, 0), true, TOL);
        drag(&mut s, at(180, 80), at(200, 100));
        assert_eq!(shapes(&s).len(), none + 1);
        assert_eq!(shapes(&s)[none].bbox().max, at(200, 100));
    }

    #[test]
    fn esc_during_a_drag_drops_the_shape_and_keeps_the_tool() {
        let mut s = symbol("part.tool.rect");
        let none = shapes(&s).len();
        s.drag_begin(at(0, 0), TOL);
        s.dispatch("app.cancel");
        s.drag_end(at(200, 100));
        assert_eq!((shapes(&s).len(), s.pn.pe.tool), (none, PeTool::Rect));
        assert!(s.pn.pe.points.is_empty());
    }

    /// The real pointer: a drag draws, and a right click while the button is down cancels it.
    #[test]
    fn the_pointer_draws_by_dragging_and_a_right_click_cancels() {
        use egui::PointerButton::{Primary, Secondary};
        let mut s = symbol("part.tool.rect");
        let none = shapes(&s).len();
        let ctx = egui::Context::default();
        let frame = |s: &mut Shell, events| drop(super::super::tests::canvas(s, &ctx, events));
        let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        frame(&mut s, vec![]);
        frame(&mut s, vec![]);
        let d = &s.docs[s.active];
        let xf = view::Xf { screen: pos2(500.0, 400.0), centre: d.centre, zoom: d.zoom };
        let (a, b) = (xf.p(at(-200, 100)), xf.p(at(200, -100)));
        let press = |s: &mut Shell| {
            frame(s, vec![egui::Event::PointerMoved(a)]);
            frame(s, vec![button(a, Primary, true)]);
            frame(s, vec![egui::Event::PointerMoved(a + (b - a) / 2.0)]);
            frame(s, vec![egui::Event::PointerMoved(b)]);
            assert_eq!(s.pn.pe.points, [at(-200, 100)], "the preview starts at the press");
        };
        press(&mut s);
        frame(&mut s, vec![button(b, Secondary, true)]);
        frame(&mut s, vec![button(b, Secondary, false)]);
        frame(&mut s, vec![button(b, Primary, false)]);
        assert_eq!((shapes(&s).len(), s.pn.pe.tool, s.pn.pe.points.len()), (none, PeTool::Rect, 0));
        press(&mut s);
        frame(&mut s, vec![button(b, Primary, false)]);
        assert_eq!(shapes(&s).len(), none + 1);
        let r = shapes(&s)[none].bbox();
        assert_eq!((r.min, r.max), (at(-200, -100), at(200, 100)));
        // With nothing being drawn, a right click puts the tool down as before.
        frame(&mut s, vec![button(b, Secondary, true)]);
        frame(&mut s, vec![button(b, Secondary, false)]);
        assert_eq!(s.pn.pe.tool, PeTool::Select);
    }
}
