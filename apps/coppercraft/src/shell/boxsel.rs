//! Box selection with the Select tool, as in Altium: drag on empty canvas to draw a box. Left to
//! right is a window (blue, solid) that takes what lies wholly inside; right to left is touching
//! (green, dashed) that takes anything it crosses. Shift adds to the selection and Ctrl (Cmd on a
//! Mac) toggles. What the box would select is outlined live, and the release is one `edit.select`.

use super::Shell;
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point, Rect, pt};
use coppercraft_model::outline::at_edge;
use coppercraft_model::{pcb, sch};
use egui::{Color32, Stroke};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    Replace,
    Add,
    Toggle,
}

/// The box being dragged: where it started, how it combines, and what it would select now.
#[derive(Clone, Debug)]
pub struct BoxSel<T = Sel> {
    pub start: Point,
    pub how: How,
    /// The view is mirrored left to right (board seen from the bottom), so screen left is world right.
    pub mirrored: bool,
    /// The live result and the corner it was worked out for.
    pub live: Vec<T>,
    /// The part texts of a sheet it would select, when it takes no whole object.
    pub texts: Vec<String>,
    last: Option<Point>,
}

impl<T> BoxSel<T> {
    pub fn new(start: Point, shift: bool, ctrl: bool) -> Self {
        let how = if ctrl { How::Toggle } else if shift { How::Add } else { How::Replace };
        BoxSel { start, how, mirrored: false, live: vec![], texts: vec![], last: None }
    }

    /// Left to right on screen: a window.
    pub fn window(&self, cur: Point) -> bool {
        (cur.x >= self.start.x) != self.mirrored
    }

    /// Each frame while the box is out: work out the live result when the corner moves, and draw.
    pub fn frame(&mut self, p: &egui::Painter, xf: &view::Xf, cur: Point, result: impl FnOnce(&Self) -> Vec<T>) {
        self.mirrored = xf.p(pt(1_000_000, 0)).x < xf.p(Point::ZERO).x;
        if self.last != Some(cur) {
            self.live = result(self);
            self.last = Some(cur);
        }
        draw(p, xf, self.start, cur, self.window(cur));
    }

    /// The live result, once there is one.
    pub fn shown(&self) -> Option<&[T]> {
        self.last.is_some().then_some(&self.live[..])
    }
}

/// The selection after a box: `hits` replace, add to or toggle against `base`.
pub fn combine<T: Clone + Eq + std::hash::Hash>(base: &[T], hits: Vec<T>, how: How) -> Vec<T> {
    let set = |v: &[T]| v.iter().cloned().collect::<std::collections::HashSet<T>>();
    match how {
        How::Replace => hits,
        How::Add => {
            let had = set(base);
            base.iter().cloned().chain(hits.into_iter().filter(|h| !had.contains(h))).collect()
        }
        How::Toggle => {
            let (had, hit) = (set(base), set(&hits));
            base.iter().filter(|s| !hit.contains(s)).cloned().chain(hits.into_iter().filter(|h| !had.contains(h))).collect()
        }
    }
}

fn cross(o: Point, a: Point, b: Point) -> i128 {
    (a.x - o.x) as i128 * (b.y - o.y) as i128 - (a.y - o.y) as i128 * (b.x - o.x) as i128
}

/// Whether segments `a`-`b` and `c`-`d` meet (touching counts).
fn segs_meet(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
    let on = |p: Point, q: Point, r: Point| r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y);
    ((d1 > 0) != (d2 > 0) && (d3 > 0) != (d4 > 0) && d1 != 0 && d2 != 0 && d3 != 0 && d4 != 0)
        || (d1 == 0 && on(c, d, a))
        || (d2 == 0 && on(c, d, b))
        || (d3 == 0 && on(a, b, c))
        || (d4 == 0 && on(a, b, d))
}

/// Whether segment `a`-`b` meets the rectangle `r`.
pub fn seg_hits(a: Point, b: Point, r: Rect) -> bool {
    if r.contains(a) || r.contains(b) {
        return true;
    }
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    (0..4).any(|i| segs_meet(a, b, c[i], c[(i + 1) % 4]))
}

/// Whether a closed ring's edge or a corner lies in `r`; `solid` also counts `r` lying inside it.
pub fn ring_hits(ring: &[Point], r: Rect, solid: bool) -> bool {
    !ring.is_empty() && ((0..ring.len()).any(|i| seg_hits(ring[i], ring[(i + 1) % ring.len()], r)) || (solid && view::inside(ring, r.centre())))
}

/// Whether part `c` shows on the layers `shown` lets through. Single layer mode asks what it has on
/// them, through pads included, and any other time the copper of its side stands for all of it.
fn part_shows(b: &pcb::Board, c: &pcb::Component, shown: &dyn Fn(pcb::Layer) -> bool, single: bool) -> bool {
    if single { part_kinds(b, c, shown).next().is_some() } else { shown(if c.bottom() { pcb::Layer::Copper(b.stack.copper_count().max(2) as u8 - 1) } else { pcb::Layer::Copper(0) }) }
}

/// What part `c` has on the layers `shown` lets through, as placed.
fn part_kinds<'a>(b: &'a pcb::Board, c: &'a pcb::Component, shown: &'a dyn Fn(pcb::Layer) -> bool) -> impl Iterator<Item = pcb::Kind> + 'a {
    let flip = b.flip();
    c.footprint.items.iter().map(move |i| view::placed_kind(c, &i.kind, flip, true)).filter(|k| shown(view::layer_of(k)))
}

/// The items and parts of `b` with something on a layer `shown` lets through.
pub fn showing(b: &pcb::Board, shown: &dyn Fn(pcb::Layer) -> bool, single: bool) -> std::collections::HashSet<u64> {
    let items = b.items.iter().filter(|i| shown(view::layer_of(&i.kind))).map(|i| i.id.0);
    items.chain(b.components.iter().filter(|c| part_shows(b, c, shown, single)).map(|c| c.id.0)).collect()
}

/// The board items and components a box `r` selects: wholly inside for a window, crossed for
/// touching. Only what the Selection Filter `f` lets through and what is on a shown layer counts;
/// with `single` (single layer mode) a part is what it has on those layers and nothing else of it.
pub fn board_hits(b: &pcb::Board, r: Rect, window: bool, f: u16, shown: &dyn Fn(pcb::Layer) -> bool, single: bool) -> Vec<u64> {
    let on = |i: usize| f & (1 << i) != 0;
    let within = |bb: Rect| !bb.is_empty() && r.contains(bb.min) && r.contains(bb.max);
    let rings_hit = |rings: Vec<Vec<Point>>| rings.iter().any(|g| ring_hits(g, r, true));
    let touches = |k: &pcb::Kind| match k {
        pcb::Kind::Track { a, b: e, width, .. } => seg_hits(*a, *e, r.inflate(width / 2)),
        pcb::Kind::Via(v) => {
            let c = pt(v.at.x.clamp(r.min.x, r.max.x), v.at.y.clamp(r.min.y, r.max.y));
            c.distance(v.at) <= (v.diameter / 2) as f64
        }
        // A pour or region is touched by its edge: a box drawn inside a ground pour leaves it alone.
        pcb::Kind::Pour(p) => ring_hits(&p.outline, r, false),
        pcb::Kind::Region { polygon, .. } => ring_hits(&polygon.outline, r, false),
        k => view::kind_outline(k, 0).is_some_and(rings_hit),
    };
    let take = |k: &pcb::Kind| if window { within(view::kind_box(k)) } else { touches(k) };
    let items = b.items.iter().filter(|i| on(super::board_props::object_of(&i.kind)) && shown(view::layer_of(&i.kind)));
    let items = items.filter(|i| take(&i.kind)).map(|i| i.id.0);
    let parts = b.components.iter().filter(|c| on(0) && part_shows(b, c, shown, single));
    let part = |c: &pcb::Component| {
        if !single {
            return if window { within(view::footprint_box(c)) } else { rings_hit(coppercraft_model::outline::component_rings(c, 0)) };
        }
        let rings: Vec<Vec<Point>> = part_kinds(b, c, shown).filter_map(|k| view::kind_outline(&k, 0)).flatten().collect();
        if window { within(rings.iter().flatten().copied().collect()) } else { rings_hit(rings) }
    };
    items.chain(parts.filter(|c| part(c)).map(|c| c.id.0)).collect()
}

/// The designators, comments and other texts of parts a box `r` selects, as (part, text): not those
/// of the parts in `whole`, which come with their part.
pub fn text_hits(b: &pcb::Board, r: Rect, window: bool, f: u16, shown: &dyn Fn(pcb::Layer) -> bool, whole: &[u64]) -> Vec<(u64, u64)> {
    let whole: std::collections::HashSet<u64> = whole.iter().copied().collect();
    let mut out = vec![];
    for c in b.components.iter().filter(|c| !whole.contains(&c.id.0)) {
        for i in c.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Text(_)) && super::board_props::lets(f, Some(&i.kind))) {
            let Some(k @ pcb::Kind::Text(_)) = view::part_item_of(b, c, i.id.0) else { continue };
            let rings = view::kind_outline(&k, 0).filter(|_| shown(view::layer_of(&k))).unwrap_or_default();
            let all: Rect = rings.iter().flatten().copied().collect();
            if !all.is_empty() && if window { r.contains(all.min) && r.contains(all.max) } else { rings.iter().any(|g| ring_hits(g, r, true)) } {
                out.push((c.id.0, i.id.0));
            }
        }
    }
    out
}

/// The sheet items a box `r` selects: parts, wires, labels, ports, junctions, text and the rest.
pub fn sheet_hits(s: &sch::Sheet, r: Rect, window: bool) -> Vec<u64> {
    sheet_hits_cached(s, r, window, &Default::default())
}

/// [`sheet_hits`] with the differential pair mark values `cache` looked up.
pub fn sheet_hits_cached(s: &sch::Sheet, r: Rect, window: bool, cache: &view::SheetCache) -> Vec<u64> {
    let within = |bb: Rect| !bb.is_empty() && r.contains(bb.min) && r.contains(bb.max);
    let values = cache.diff_pair_values();
    let boxed = |i: &sch::Item| view::sheet_item_box_cached(i, values);
    let touches = |i: &sch::Item| match i.kind.path() {
        Some(pts) => pts.windows(2).any(|w| seg_hits(w[0], w[1], r)),
        None => boxed(i).intersects(&r),
    };
    s.items.iter().filter(|i| view::sch_shown(&i.kind)).filter(|i| if window { within(boxed(i)) } else { touches(i) }).map(|i| i.id.0).collect()
}

/// The box: blue and solid for a window, green and dashed for touching.
pub fn draw(p: &egui::Painter, xf: &view::Xf, a: Point, b: Point, window: bool) {
    let r = egui::Rect::from_two_pos(xf.p(a), xf.p(b));
    if window {
        let blue = Color32::from_rgb(0x00, 0xB4, 0xFF);
        p.rect_filled(r, 0.0, blue.gamma_multiply(0.12));
        p.rect_stroke(r, 0.0, Stroke::new(1.0, blue), egui::StrokeKind::Inside);
    } else {
        let green = Color32::from_rgb(0x2E, 0xC8, 0x50);
        p.rect_filled(r, 0.0, green.gamma_multiply(0.10));
        let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        p.extend(egui::Shape::dashed_line(&c, Stroke::new(1.0, green), 5.0, 3.0));
    }
}

impl Shell {
    /// Start a box at `start` (the press found nothing to drag).
    pub(super) fn box_begin(&mut self, start: Point) {
        let (shift, ctrl) = (self.opts.shift || self.dev.shift, self.opts.ctrl || self.dev.ctrl);
        self.opts.boxsel = Some(BoxSel::new(start, shift, ctrl));
        self.drag = None;
    }

    /// What a box from the start to `cur` selects, combined with the selection it started from.
    fn box_result(&self, b: &BoxSel, cur: Point) -> Vec<Sel> {
        let (r, window) = (Rect::new(b.start, cur), b.window(cur));
        let hits: Vec<Sel> = if let Some(sheet) = self.sheet_index() {
            self.session.project.sheets.get(sheet).map(|s| { let mut ids = sheet_hits_cached(s, r, window, &self.sheet_cache); super::sch_filter::retain(s, &mut ids, super::sch_filter::filter()); ids.into_iter().map(|id| Sel::Sheet { sheet, id }).collect() }).unwrap_or_default()
        } else if let Some(board) = self.board_index() {
            let shown = |l: pcb::Layer| self.can_pick(l);
            let f = super::board_props::filter();
            let own = coppercraft_model::panel::own_text(&self.session.project, board);
            own.as_ref().or(self.session.project.boards.get(board).map(|b| &**b)).map(|bd| {
                let ids = board_hits(bd, r, window, f, &shown, self.pn.show.single);
                let texts = text_hits(bd, r, window, f, &shown, &ids).into_iter().map(|(id, item)| Sel::Part { board, id, item });
                let arrays = super::panels::arrays::boxed(&self.session.project, board, r, window, f);
                ids.iter().map(|&id| Sel::Board { board, id }).chain(texts).chain(arrays).collect()
            }).unwrap_or_default()
        } else {
            vec![]
        };
        combine(&self.session.selection, hits, b.how)
    }

    /// The part texts a box from the start to `cur` selects: only when it takes none of the `items`
    /// and no whole objects are selected already.
    fn box_texts(&self, b: &BoxSel, cur: Point, items: &[Sel]) -> Vec<String> {
        let Some(s) = self.sheet_index().and_then(|i| self.session.project.sheets.get(i)) else { return vec![] };
        if !items.is_empty() || (b.how != How::Replace && !self.session.selection.is_empty()) {
            return vec![];
        }
        let (r, window) = (Rect::new(b.start, cur), b.window(cur));
        let hits = view::sch_labels_in(s, |t| if window { r.contains(t.min) && r.contains(t.max) } else { r.intersects(&t) });
        combine(self.picked_labels(), hits, b.how)
    }

    /// Each frame while the box is out.
    pub(super) fn box_frame(&mut self, p: &egui::Painter, xf: &view::Xf, cur: Point) {
        let Some(mut b) = self.opts.boxsel.take() else { return };
        let moved = b.last != Some(cur);
        b.frame(p, xf, cur, |b| self.box_result(b, cur));
        if moved {
            b.texts = self.box_texts(&b, cur, &b.live);
        }
        self.opts.boxsel = Some(b);
    }

    /// Release: one `edit.select` with the result.
    pub(super) fn box_end(&mut self, b: &BoxSel, end: Point) {
        let items = self.box_result(b, end);
        let texts = self.box_texts(b, end, &items);
        let _ = self.session.run("edit.select", json!({"items": items}));
        self.pick_texts(texts);
    }

    /// The live result, outlined as the selection would be while the box is out.
    pub(super) fn box_live(&self) -> Option<&[Sel]> {
        self.opts.boxsel.as_ref()?.shown()
    }

    /// The part texts the box would select, while it is out.
    pub(super) fn box_texts_live(&self) -> Option<&[String]> {
        self.opts.boxsel.as_ref().filter(|b| b.shown().is_some()).map(|b| &b.texts[..])
    }
}

/// A press inside a pour or a region, away from its edges, starts a box rather than dragging it.
pub fn area_inside(b: &pcb::Board, id: u64, q: Point, tol: Coord) -> bool {
    b.items.iter().find(|i| i.id.0 == id).is_some_and(|i| match &i.kind {
        pcb::Kind::Pour(p) => !at_edge(&p.outline, q, tol),
        pcb::Kind::Region { polygon, .. } => !polygon.holes.iter().chain([&polygon.outline]).any(|r| at_edge(r, q, tol)),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::DocKind;

    fn mm(x: f64, y: f64) -> Point {
        pt((x * 1e6) as i64, (y * 1e6) as i64)
    }

    fn item(id: u64, kind: pcb::Kind) -> pcb::Item {
        pcb::Item { id: coppercraft_model::Id(id), origin: None, net: None, kind }
    }

    fn track(id: u64, layer: pcb::Layer, a: Point, b: Point) -> pcb::Item {
        item(id, pcb::Kind::Track { layer, a, b, width: 250_000 })
    }

    fn board() -> pcb::Board {
        let mut b = pcb::Board::default();
        b.items.push(track(1, pcb::Layer::Copper(0), mm(2.0, 2.0), mm(4.0, 2.0)).into());
        b.items.push(track(2, pcb::Layer::Copper(0), mm(4.0, 5.0), mm(12.0, 5.0)).into());
        b.items.push(track(3, pcb::Layer::Copper(1), mm(3.0, 3.0), mm(4.0, 3.0)).into());
        b.items.push(item(4, pcb::Kind::Via(pcb::Via { at: mm(3.0, 4.0), diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() })).into());
        b
    }

    const ALL: u16 = u16::MAX;

    #[test]
    fn hidden_no_erc_markers_cannot_be_clicked_or_box_selected() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut s = sch::Sheet::default();
        let at = mm(2.0, 2.0);
        s.items.push(sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind: sch::Kind::NoErc { at, violation: None } }.into());
        let r = Rect::new(mm(0.0, 0.0), mm(4.0, 4.0));
        assert_eq!((view::pick_sheet(&s, at, 1), sheet_hits(&s, r, true)), (Some(1), vec![1]));
        view::SHOW_NO_ERC.store(false, Relaxed);
        let hidden = (view::pick_sheet(&s, at, 1), sheet_hits(&s, r, true), sheet_hits(&s, r, false));
        view::SHOW_NO_ERC.store(true, Relaxed);
        assert_eq!(hidden, (None, vec![], vec![]));
    }

    #[test]
    fn touching_takes_a_polyline_along_its_path_not_its_box() {
        let mut s = sch::Sheet::default();
        let pts = vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 10.0)];
        s.items.push(sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind: sch::Kind::Shape(sch::Shape::Polyline { points: pts, width: 254_000 }) }.into());
        // The empty corner of the polyline's box holds none of it.
        assert!(sheet_hits(&s, Rect::new(mm(2.0, 2.0), mm(4.0, 4.0)), false).is_empty());
        // A box across a leg takes it.
        assert_eq!(sheet_hits(&s, Rect::new(mm(4.0, -1.0), mm(6.0, 1.0)), false), vec![1]);
    }

    #[test]
    fn a_window_takes_what_is_wholly_inside_and_touching_takes_what_it_crosses() {
        let (b, all) = (board(), |_: pcb::Layer| true);
        let r = Rect::new(mm(1.0, 1.0), mm(6.0, 6.0));
        let mut w = board_hits(&b, r, true, ALL, &all, false);
        w.sort();
        assert_eq!(w, vec![1, 3, 4], "the long track runs out of the box");
        let mut t = board_hits(&b, r, false, ALL, &all, false);
        t.sort();
        assert_eq!(t, vec![1, 2, 3, 4], "touching takes the track it crosses");
        // A thin box across the middle of the long track touches it with neither end inside.
        assert_eq!(board_hits(&b, Rect::new(mm(7.0, 4.0), mm(8.0, 6.0)), false, ALL, &all, false), vec![2]);
        assert!(board_hits(&b, Rect::new(mm(7.0, 4.0), mm(8.0, 6.0)), true, ALL, &all, false).is_empty());
    }

    #[test]
    fn a_window_takes_a_pad_by_its_real_outline_not_a_square_round_it() {
        let pad = |angle| {
            let mut b = pcb::Board::default();
            let p = pcb::Pad { name: "1".into(), at: mm(0.0, 0.0), angle, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(4_000_000, 1_000_000), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None };
            b.items.push(item(7, pcb::Kind::Pad(p)).into());
            b
        };
        let all = |_: pcb::Layer| true;
        let flat = Rect::new(mm(-2.1, -0.6), mm(2.1, 0.6));
        assert_eq!(board_hits(&pad(0.0), flat, true, ALL, &all, false), vec![7], "a 4 x 1 pad fits its box");
        let turned = Rect::new(mm(-1.82, -1.82), mm(1.82, 1.82));
        assert_eq!(board_hits(&pad(45.0), turned, true, ALL, &all, false), vec![7], "turned 45 degrees, its corners fit");
    }

    #[test]
    fn hidden_layers_and_the_selection_filter_are_respected() {
        let b = board();
        let r = Rect::new(mm(1.0, 1.0), mm(6.0, 6.0));
        let top_only = |l: pcb::Layer| l != pcb::Layer::Copper(1);
        let mut h = board_hits(&b, r, true, ALL, &top_only, false);
        h.sort();
        assert_eq!(h, vec![1, 4], "the bottom track is hidden; the via still shows on top");
        let no_tracks = ALL & !(1 << 3);
        assert_eq!(board_hits(&b, r, true, no_tracks, &|_| true, false), vec![4]);
    }

    #[test]
    fn a_box_inside_a_pour_leaves_it_alone_unless_it_crosses_the_edge() {
        let mut b = pcb::Board::default();
        let outline = vec![mm(0.0, 0.0), mm(20.0, 0.0), mm(20.0, 20.0), mm(0.0, 20.0)];
        b.items.push(item(9, pcb::Kind::Pour(pcb::Pour { name: "GND".into(), layer: pcb::Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 })).into());
        let all = |_: pcb::Layer| true;
        assert!(board_hits(&b, Rect::new(mm(5.0, 5.0), mm(8.0, 8.0)), false, ALL, &all, false).is_empty());
        assert_eq!(board_hits(&b, Rect::new(mm(15.0, 5.0), mm(25.0, 8.0)), false, ALL, &all, false), vec![9]);
        assert!(area_inside(&b, 9, mm(5.0, 5.0), 100_000));
        assert!(!area_inside(&b, 9, mm(0.05, 5.0), 100_000), "on the edge the pour is picked");
        let hole = vec![mm(8.0, 8.0), mm(12.0, 8.0), mm(12.0, 12.0), mm(8.0, 12.0)];
        let polygon = coppercraft_model::geom::Polygon { outline: vec![mm(0.0, 0.0), mm(20.0, 0.0), mm(20.0, 20.0), mm(0.0, 20.0)], holes: vec![hole] };
        b.items.push(item(10, pcb::Kind::Region { layer: pcb::Layer::Copper(0), kind: pcb::RegionKind::Copper, polygon }).into());
        assert!(area_inside(&b, 10, mm(5.0, 5.0), 100_000), "a region is the same");
        assert!(!area_inside(&b, 10, mm(0.05, 5.0), 100_000) && !area_inside(&b, 10, mm(7.95, 10.0), 100_000));
    }

    /// A bottom track along y = 10 under something on the top layer, and what a drag across the
    /// empty part of it over the track does: a box, or it takes the track along.
    fn drag_over(top: Option<pcb::Kind>, single: bool, off: f64) -> bool {
        let mut s = shell(DocKind::Pcb);
        let track = pcb::Kind::Track { layer: pcb::Layer::Copper(1), a: mm(0.0, 10.0), b: mm(20.0, 10.0), width: 250_000 };
        let board = &mut s.session.project.boards[0];
        board.items.push(item(901, track).into());
        top.into_iter().for_each(|k| board.items.push(item(902, k).into()));
        s.pn.show.single = single;
        s.drag_begin(mm(10.0, 10.0 + off), 100_000);
        let boxed = s.opts.boxsel.is_some();
        s.drag_end(mm(12.0, 13.0));
        let moved = !matches!(s.session.project.boards[0].items.iter().find(|i| i.id.0 == 901).map(|i| &i.kind), Some(pcb::Kind::Track { a, .. }) if *a == mm(0.0, 10.0));
        assert_ne!(boxed, moved, "a drag is a box or a move");
        boxed
    }

    #[test]
    fn a_drag_over_solid_copper_boxes_and_does_not_take_what_is_under_it() {
        let outline = vec![mm(0.0, 0.0), mm(20.0, 0.0), mm(20.0, 20.0), mm(0.0, 20.0)];
        let polygon = coppercraft_model::geom::Polygon { outline: outline.clone(), holes: vec![] };
        let pour = |fill: Vec<_>| pcb::Kind::Pour(pcb::Pour { name: "GND".into(), layer: pcb::Layer::Copper(0), outline: outline.clone(), net: None, order: 0, remove_islands: false, settings: Default::default(), fill: fill.into(), poured: 0 });
        assert!(drag_over(Some(pour(vec![polygon.clone()])), false, 0.0), "a poured pour");
        assert!(drag_over(Some(pcb::Kind::Region { layer: pcb::Layer::Copper(0), kind: pcb::RegionKind::Copper, polygon }), false, 0.0), "a copper region");
        assert!(drag_over(None, true, 0.0), "in single layer mode the other layer is not there to take");
        // Nothing is painted, so the track is in sight and drags.
        assert!(!drag_over(Some(pour(vec![])), false, 0.0), "an unpoured pour");
        assert!(!drag_over(None, false, 0.0), "the track alone");
        // Just beside the track: on an empty board it is still taken, over a pour it is not.
        assert!(!drag_over(None, false, 0.18), "a near miss on empty board");
        assert!(drag_over(Some(pour(vec![])), false, 0.18), "a near miss over a pour");
    }

    #[test]
    fn a_drag_of_a_picked_locked_track_leaves_it() {
        let mut s = shell(DocKind::Pcb);
        let track = pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: mm(0.0, 10.0), b: mm(20.0, 10.0), width: 250_000 };
        s.session.project.boards[0].items.push(item(901, track.clone()).into());
        s.session.project.boards[0].set_locked(coppercraft_model::Id(901), true);
        for selected in [false, true] {
            s.session.selection = if selected { vec![Sel::Board { board: 0, id: 901 }] } else { vec![] };
            s.drag_begin(mm(10.0, 10.0), 100_000);
            s.drag_end(mm(12.0, 13.0));
            assert_eq!(s.session.project.boards[0].items.iter().find(|i| i.id.0 == 901).map(|i| i.kind.clone()), Some(track.clone()), "selected {selected}");
        }
    }

    #[test]
    fn a_part_drags_by_its_body_and_not_by_its_courtyard() {
        use pcb::{Layer, Pad, PadShape};
        let pad = |x: f64| pcb::Kind::Pad(Pad { name: "1".into(), at: mm(x, 0.0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: mm(1.0, 1.0), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None });
        let yard = |a: (f64, f64), b: (f64, f64)| pcb::Kind::Track { layer: Layer::Mechanical(14), a: mm(a.0, a.1), b: mm(b.0, b.1), width: 50_000 };
        let items = [pad(-2.0), pad(2.0), yard((-6.0, -6.0), (6.0, -6.0)), yard((6.0, 6.0), (-6.0, 6.0))];
        let footprint = pcb::Footprint { items: items.into_iter().zip(1..).map(|(k, n)| item(n, k)).collect(), ..Default::default() };
        let placement = coppercraft_model::geom::BoardPlacement { at: mm(10.0, 10.0), rotation: 0.0, mirror: false };
        let part = pcb::Component { part: Default::default(), id: coppercraft_model::Id(900), origin: None, designator: "U1".into(), placement, footprint, params: vec![], unique_id: String::new(), locked: false };
        let boxed = |y: f64| {
            let mut s = shell(DocKind::Pcb);
            s.session.project.boards[0].components.push(part.clone().into());
            s.drag_begin(mm(10.0, y), 100_000);
            let boxed = s.opts.boxsel.is_some();
            s.drag_end(mm(12.0, y + 3.0));
            assert_eq!(boxed, s.session.project.boards[0].components[0].placement.at == mm(10.0, 10.0), "a drag is a box or a move");
            boxed
        };
        assert!(!boxed(10.0), "between its pads");
        assert!(boxed(14.0), "inside the courtyard only");
        assert!(!boxed(16.0), "on the courtyard line, which is drawn");
    }

    #[test]
    fn a_part_on_the_far_side_drags_by_a_selection_or_a_pad_and_not_by_its_body() {
        use pcb::{Layer, Pad, PadShape};
        let pad = |x: f64| pcb::Kind::Pad(Pad { name: "1".into(), at: mm(x, 0.0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: mm(1.0, 1.0), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None });
        let footprint = pcb::Footprint { items: vec![item(1, pad(-2.0)), item(2, pad(2.0))], ..Default::default() };
        let placement = coppercraft_model::geom::BoardPlacement { at: mm(10.0, 10.0), rotation: 0.0, mirror: true };
        let part = pcb::Component { part: Default::default(), id: coppercraft_model::Id(900), origin: None, designator: "U1".into(), placement, footprint, params: vec![], unique_id: String::new(), locked: false };
        let boxed = |active: u8, x: f64, selected: bool| {
            let mut s = shell(DocKind::Pcb);
            s.session.project.boards[0].components.push(part.clone().into());
            s.active_layer = s.layers.iter().position(|l| l.id == Layer::Copper(active)).unwrap();
            if selected {
                s.session.selection = vec![Sel::Board { board: 0, id: 900 }];
            }
            s.drag_begin(mm(x, 10.0), 100_000);
            let boxed = s.opts.boxsel.is_some();
            s.drag_end(mm(x + 2.0, 13.0));
            boxed
        };
        assert!(boxed(0, 10.0, false), "the body of a part on the bottom, seen from the top");
        assert!(!boxed(1, 10.0, false), "seen from its own side");
        assert!(!boxed(0, 10.0, true), "selected");
        assert!(!boxed(0, 8.0, false), "a pad of it in sight");
    }

    #[test]
    fn between_the_letters_of_a_text_over_a_pour_a_drag_boxes() {
        let outline = vec![mm(0.0, 0.0), mm(40.0, 0.0), mm(40.0, 20.0), mm(0.0, 20.0)];
        let fill = vec![coppercraft_model::geom::Polygon { outline: outline.clone(), holes: vec![] }];
        let pour = pcb::Kind::Pour(pcb::Pour { name: "GND".into(), layer: pcb::Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: fill.into(), poured: 0 });
        let text = pcb::Text { layer: pcb::Layer::TopOverlay, at: mm(5.0, 5.0), text: "I I".into(), height: 4_000_000, width: None, stroke: 200_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        let ink = coppercraft_gerber::font::board_text(&text);
        let on = ink[0].0;
        let all: coppercraft_model::geom::Rect = ink.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let boxed = |q: Point, poured: bool| {
            let mut s = shell(DocKind::Pcb);
            let board = &mut s.session.project.boards[0];
            board.items.push(item(901, pcb::Kind::Text(text.clone())).into());
            if poured {
                board.items.push(item(902, pour.clone()).into());
            }
            s.drag_begin(q, 100_000);
            let boxed = s.opts.boxsel.is_some();
            s.drag_end(q + mm(2.0, 2.0));
            boxed
        };
        assert!(!boxed(on, true), "on a stroke");
        assert!(boxed(all.centre(), true), "the pour shows between the letters");
        assert!(!boxed(all.centre(), false), "on an empty board the text is still taken by its box");
    }

    #[test]
    fn shift_adds_and_ctrl_toggles() {
        let s = |id| Sel::Board { board: 0, id };
        assert_eq!(combine(&[s(1), s(2)], vec![s(3)], How::Replace), vec![s(3)]);
        assert_eq!(combine(&[s(1), s(2)], vec![s(2), s(3)], How::Add), vec![s(1), s(2), s(3)]);
        assert_eq!(combine(&[s(1), s(2)], vec![s(2), s(3)], How::Toggle), vec![s(1), s(3)]);
    }

    fn shell(kind: DocKind) -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == kind).expect("the new project has the document");
        s
    }

    #[test]
    fn dragging_on_the_empty_sheet_box_selects_wires_and_labels() {
        let mut s = shell(DocKind::Schematic);
        let sheet = s.sheet_index().unwrap();
        // Away from the sheet's corner and title block, in open space.
        let at = |x: f64, y: f64| mm(100.0 + x, 100.0 + y);
        let (a, b, l) = (at(2.54, 2.54), at(20.32, 2.54), at(3.81, 2.54));
        s.session.run("sch.place.wire", json!({"sheet": sheet, "points": [[a.x, a.y], [b.x, b.y]]})).unwrap();
        s.session.run("sch.place.net_label", json!({"sheet": sheet, "at": [l.x, l.y], "text": "SDA"})).unwrap();
        let tol = 100_000;
        // Right to left across the wire's far end: touching takes the wire alone.
        s.drag_begin(at(17.0, 4.0), tol);
        assert!(s.opts.boxsel.is_some(), "an empty press starts a box (drag text {:?})", s.opts.drag_text);
        s.drag_end(at(14.0, 1.0));
        assert_eq!(s.session.selection.len(), 1, "{:?}", s.session.selection);
        // Left to right around the label only: a window takes the label, not the long wire.
        s.drag_begin(at(3.0, 1.0), tol);
        s.drag_end(at(14.0, 8.0));
        assert_eq!(s.session.selection.len(), 1, "{:?}", s.session.selection);
        assert_ne!(s.session.selection, vec![Sel::Sheet { sheet, id: s.session.project.sheets[sheet].items.iter().find(|i| matches!(i.kind, sch::Kind::Wire { .. })).unwrap().id.0 }]);
        // Ctrl toggles the label off again.
        s.dev.ctrl = true;
        s.drag_begin(at(3.0, 1.0), tol);
        s.drag_end(at(14.0, 8.0));
        assert!(s.session.selection.is_empty());
    }

    #[test]
    fn a_box_round_what_is_drawn_takes_a_power_flag_and_a_part() {
        let mut s = shell(DocKind::Schematic);
        let sheet = s.sheet_index().unwrap();
        for (i, style) in ["bar", "arrow", "wave", "circle", "power_ground", "signal_ground", "earth"].into_iter().enumerate() {
            for rotation in [0, 90, 180, 270] {
                let at = mm(50.8 + 25.4 * i as f64, 101.6);
                let id = s.session.run("sch.place.power_port", json!({"sheet": sheet, "at": [at.x, at.y], "net": "+3V3", "style": style, "angle": rotation})).unwrap()["id"].as_u64().unwrap();
                let sh = &s.session.project.sheets[sheet];
                let item = sh.items.iter().find(|i| i.id.0 == id).unwrap();
                let b = view::sheet_item_box(item);
                assert!(b.width().max(b.height()) < 10_000_000, "{style} {rotation}: {b:?} is much larger than the flag");
                assert!(b.contains(at), "{style} {rotation}: its pin is part of it");
                assert_eq!(sheet_hits(sh, b, true), vec![id], "{style} {rotation}");
                s.session.run("edit.undo", json!({})).unwrap();
            }
        }
        // A part whose origin is far off its body: the box goes round what is drawn.
        let at = mm(101.6, 101.6);
        let id = s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [at.x, at.y], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
        let sch::Kind::Component(mut c) = s.session.project.sheets[sheet].items.iter().find(|i| i.id.0 == id).unwrap().kind.clone() else { panic!() };
        let was = view::component_box(&c);
        let off = mm(50.8, 0.0);
        c.symbol.pins.iter_mut().for_each(|p| p.at = p.at + off);
        c.symbol.shapes = vec![sch::Shape::Polygon { points: vec![off, off + mm(0.0, 7.62), off + mm(2.54, 0.0)], width: 0, filled: true }];
        let now = view::component_box(&c);
        assert!(!now.contains(at), "{now:?} still holds the origin");
        assert!(now.max.y >= was.min.y.max(at.y + 7_620_000), "the polygon counts");
    }

    /// Two parts with their texts, and where the texts are drawn.
    fn two_parts(s: &mut Shell) -> usize {
        let sheet = s.sheet_index().unwrap();
        for (x, d) in [(4000, "R1"), (6000, "R2")] {
            s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [format!("{x}mil"), "4000mil"], "designator": d, "value": "10k"})).unwrap();
        }
        // Clear of the parts, so a box can take them alone.
        for d in ["R1", "R2"] {
            for (which, y) in [("designator", 4700), ("comment", 4500)] {
                s.session.run("sch.label.set", json!({"designator": d, "which": which, "at": [if d == "R1" { "4000mil" } else { "6000mil" }, format!("{y}mil")]})).unwrap();
            }
        }
        s.session.run("edit.select", json!({"items": []})).unwrap();
        sheet
    }

    fn texts(s: &Shell) -> Vec<sch::LabelPlace> {
        let sh = &s.session.project.sheets[s.sheet_index().unwrap()];
        sh.items.iter().filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c) } else { None }).flat_map(|c| { let (d, k) = sch::LabelRoom::new(sh).labels(c); [d, k.unwrap()] }).collect()
    }

    #[test]
    fn several_part_texts_are_selected_by_box_and_shift_click_and_move_and_turn_together() {
        let mut s = shell(DocKind::Schematic);
        let sheet = two_parts(&mut s);
        let (tol, before) = (50_000, texts(&s));
        let all = view::sch_labels_in(&s.session.project.sheets[sheet], |_| true);
        assert_eq!(all, ["D:R1", "C:R1", "D:R2", "C:R2"]);
        let boxes: Vec<Rect> = before.iter().map(|l| view::label_box(&pcb::TextFont::Stroke, l)).collect();
        let one = boxes[0].union(boxes[1]).inflate(300_000);
        // Left to right, wholly inside: both texts of R1.
        s.drag_begin(one.min, tol);
        s.drag_end(one.max);
        assert_eq!((s.picked_labels(), s.session.selection.len()), (&all[..2], 0));
        // Right to left through the designators' row only: those it touches.
        let (a, b) = (boxes[0].centre(), boxes[2].centre());
        s.drag_begin(pt(boxes[2].max.x + 600_000, b.y), tol);
        s.drag_end(pt(a.x, a.y + 10_000));
        assert_eq!(s.picked_labels(), ["D:R1", "D:R2"]);
        // Shift+click adds one and takes it out again.
        s.opts.shift = true;
        for n in [3, 2] {
            s.tool_click(boxes[1].centre(), super::super::tools::Click::Left, tol);
            assert_eq!(s.picked_labels().len(), n);
        }
        s.opts.shift = false;
        // A drag of one takes the other along, as one step, and both stay selected.
        let by = pt(5_080_000, 2_540_000);
        s.drag_begin(a, tol);
        s.drag_end(a + by);
        let now = texts(&s);
        assert_eq!([now[0].at, now[1].at, now[2].at, now[3].at], [before[0].at + by, before[1].at, before[2].at + by, before[3].at]);
        assert_eq!(s.picked_labels().len(), 2);
        // Space turns them as a group: side by side becomes one above the other.
        s.dispatch("edit.rotate");
        let turned = texts(&s);
        assert_eq!((turned[0].at.x, (turned[0].at.y - turned[2].at.y).abs()), (turned[2].at.x, before[2].at.x - before[0].at.x));
        assert_eq!(turned[1], before[1]);
        for _ in 0..2 {
            s.session.run("edit.undo", json!({})).unwrap();
        }
        assert_eq!(texts(&s), before, "one step each");
        // A box that takes a whole part takes parts only, and forgets the texts.
        s.drag_begin(pt(3000 * 25_400, 3000 * 25_400), tol);
        s.drag_end(pt(5000 * 25_400, 5000 * 25_400));
        assert_eq!((s.session.selection.len(), s.picked_labels().len()), (1, 0));
    }

    #[test]
    fn dragging_on_the_empty_board_box_selects() {
        let mut s = shell(DocKind::Pcb);
        s.session.project.boards[0].items.push(track(900_001, pcb::Layer::Copper(0), mm(2.0, 2.0), mm(4.0, 2.0)).into());
        s.drag_begin(mm(1.0, 1.0), 100_000);
        s.drag_end(mm(6.0, 3.0));
        assert_eq!(s.session.selection.len(), 1);
        // Shift adds a second window around nothing: the track stays selected.
        s.dev.shift = true;
        s.drag_begin(mm(30.0, 30.0), 100_000);
        s.drag_end(mm(31.0, 31.0));
        assert_eq!(s.session.selection.len(), 1);
    }
}
