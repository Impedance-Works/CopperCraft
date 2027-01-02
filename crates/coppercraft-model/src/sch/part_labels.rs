//! Where a part's designator and value are drawn.

use super::*;

/// Param names holding how far a part's designator or comment text was dragged from its
/// default place, as `"dx,dy"` in nanometres (sheet frame).
pub const DESIGNATOR_OFFSET: &str = "_DesignatorOffset";
pub const COMMENT_OFFSET: &str = "_CommentOffset";

/// Where a text label of a component is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelPlace {
    pub text: String,
    pub at: Point,
    /// (0, 0) bottom left ... (1, 1) top right, upright text.
    pub anchor: (f64, f64),
    /// Text height and angle (upright: within -90..90 degrees).
    pub size: i64,
    pub angle: f64,
    /// Turned half round inside its box, as Altium keeps a part's text set at 180 degrees.
    pub flipped: bool,
}

/// Text of a symbol turned with its part, kept readable as Altium does: text that would read
/// upside down turns half a turn and keeps its anchor corner. Returns (angle, anchor).
pub fn upright(angle: f64, anchor: (f64, f64)) -> (f64, (f64, f64)) {
    let a = angle.rem_euclid(360.0);
    if a > 90.5 && a <= 270.5 { (a - 180.0, (1.0 - anchor.0, 1.0 - anchor.1)) } else { (a, anchor) }
}

pub fn label_offset(c: &Component, name: &str) -> Point {
    let v = crate::param(&c.params, name).and_then(|s| s.split_once(',')).and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)));
    v.map_or(Point { x: 0, y: 0 }, |(x, y)| Point { x, y })
}

/// Half the side of the small box drawn for a symbol with no pins and no shapes.
pub const EMPTY_SYMBOL_HALF: crate::geom::Coord = 1_270_000;

/// The small rectangle drawn for an empty symbol, in the symbol's own frame.
pub fn empty_symbol_shape() -> Shape {
    let h = EMPTY_SYMBOL_HALF;
    Shape::Rect { a: Point { x: -h, y: h }, b: Point { x: h, y: -h }, width: crate::sch_look::LINE_W, filled: false }
}

/// The box of an empty symbol on a sheet, so it can still be seen and picked. None when the symbol has pins or shapes.
pub fn empty_symbol_box(c: &Component) -> Option<coppercraft_geom::Rect> {
    (c.symbol.pins.is_empty() && c.symbol.shapes.is_empty()).then(|| {
        let b = empty_symbol_shape().bbox();
        [b.min, Point { x: b.max.x, y: b.min.y }, b.max, Point { x: b.min.x, y: b.max.y }].into_iter().map(|q| c.placement.apply(q)).collect()
    })
}

/// A component's body, pins and their wire ends, as drawn. Its origin counts only when it draws nothing.
pub fn component_box(c: &Component) -> coppercraft_geom::Rect {
    let mut r = coppercraft_geom::Rect::EMPTY;
    for pin in c.symbol.pins.iter().filter(|pin| !pin.hidden && (pin.part == 0 || pin.part == c.part)) {
        r.add(c.placement.apply(pin.at));
        r.add(c.placement.apply(pin.hot()));
    }
    for sh in &c.symbol.shapes {
        let own = sh.bbox();
        r.add(c.placement.apply(own.min));
        r.add(c.placement.apply(own.max));
    }
    if r.is_empty() { empty_symbol_box(c).unwrap_or_else(|| coppercraft_geom::Rect::new(c.placement.at, c.placement.at)) } else { r }
}

/// The extents of a placed component that text must stay clear of: body shapes, pins out to
/// their wire ends, and room for the pin numbers drawn above horizontal pins.
pub fn component_extent(c: &Component) -> coppercraft_geom::Rect {
    let mut r = coppercraft_geom::Rect::EMPTY;
    let f = |q: Point| c.placement.apply(q);
    for p in c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part)) {
        let (a, h) = (f(p.at), f(p.hot()));
        r.add(a);
        r.add(h);
        if a.y == h.y {
            r.add(Point { x: h.x, y: h.y + PIN_NUMBER_ROOM });
        }
    }
    r = r.union(body_box(c));
    if r.is_empty() { coppercraft_geom::Rect::new(c.placement.at, c.placement.at) } else { r }
}

/// Room for the pin number drawn beside a pin.
const PIN_NUMBER_ROOM: i64 = 1_900_000;

/// The box of a placed component's body: its drawn shapes, without the pins.
pub(crate) fn body_box(c: &Component) -> coppercraft_geom::Rect {
    let mut r = coppercraft_geom::Rect::EMPTY;
    for s in &c.symbol.shapes {
        let pts: Vec<Point> = match s {
            Shape::Line { a, b, .. } | Shape::Rect { a, b, .. } | Shape::RoundRect { a, b, .. } => vec![*a, *b],
            Shape::Polyline { points, .. } | Shape::ArrowLine { points, .. } | Shape::Polygon { points, .. } | Shape::Bezier { points, .. } => points.clone(),
            Shape::Ellipse { centre, radius, .. } => vec![*centre - *radius, *centre + *radius],
            Shape::Arc { arc, .. } => { let b = arc.bbox(); vec![b.min, b.max] }
            Shape::Text(_) => continue,
        };
        for q in pts {
            r.add(c.placement.apply(q));
        }
    }
    r.union(empty_symbol_box(c).unwrap_or(coppercraft_geom::Rect::EMPTY))
}

/// What a placed component covers, piece by piece: its body, and each pin with its number. The
/// empty corners beside the pins of a chip are in none of them, so its name can stand there.
pub(super) fn component_boxes(c: &Component) -> Vec<coppercraft_geom::Rect> {
    let extent = component_extent(c);
    let pins = c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part)).map(|p| {
        let (a, h) = (c.placement.apply(p.at), c.placement.apply(p.hot()));
        let mut r = coppercraft_geom::Rect::new(a, h);
        // Numbers stand above level pins and to the left of upright ones.
        r.add(if a.y == h.y { Point { x: h.x, y: h.y + PIN_NUMBER_ROOM } } else { Point { x: (h.x - PIN_NUMBER_ROOM).max(extent.min.x), y: h.y } });
        r
    });
    let boxes: Vec<_> = std::iter::once(body_box(c)).filter(|b| !b.is_empty()).chain(pins).collect();
    if boxes.is_empty() { vec![extent] } else { boxes }
}

/// Whether text covering `mine` lands on the body or a pin of `c`.
pub(super) fn meets_component(c: &Component, mine: coppercraft_geom::Rect) -> bool {
    rects_meet(mine, shrink(component_extent(c), 100_000)) && component_boxes(c).into_iter().any(|b| rects_meet(mine, shrink(b, 100_000)))
}

/// The designator and the comment (Value) of a placed component, upright and clear of its body
/// and pins: above and below an IC, beside a small part standing on end. Dragged offsets apply.
pub fn component_labels(c: &Component) -> (LabelPlace, Option<LabelPlace>) {
    styled_labels(c, plain_labels(c), || {
        let bare = Component { shown: None, ..c.clone() };
        plain_labels(&bare)
    })
}

/// Lays the hand-set places, sizes and angles over `drawn`; `auto` is where autoposition would
/// put the text of an imported part.
fn styled_labels(c: &Component, drawn: (LabelPlace, Option<LabelPlace>), auto: impl Fn() -> (LabelPlace, Option<LabelPlace>)) -> (LabelPlace, Option<LabelPlace>) {
    use crate::part_text::{COMMENT_TEXT, DESIGNATOR_TEXT, styled};
    let d = if drawn.0.text.is_empty() { drawn.0 } else { styled(c, DESIGNATOR_TEXT, drawn.0, || Some(auto().0)) };
    (d, drawn.1.map(|k| styled(c, COMMENT_TEXT, k, || auto().1)))
}

fn plain_labels(c: &Component) -> (LabelPlace, Option<LabelPlace>) {
    let d = label_offset(c, DESIGNATOR_OFFSET);
    if let Some(shown) = &c.shown {
        let find = |n: &str, off: Point| shown.iter().find(|t| t.name.eq_ignore_ascii_case(n)).and_then(|t| crate::params::shown_label(c, t)).map(|mut l| {
            l.at = l.at + off;
            l
        });
        let designator = find("Designator", d).unwrap_or(LabelPlace { text: String::new(), at: c.placement.at, anchor: (0.0, 0.0), size: TEXT_H, angle: 0.0, flipped: false });
        return (designator, find("Comment", label_offset(c, COMMENT_OFFSET)));
    }
    let r = component_extent(c);
    let gap = 600_000;
    let beside = (c.placement.rotation.rem_euclid(180.0) - 90.0).abs() < 1.0 && c.symbol.pins.len() <= 3;
    let (dpos, danchor, cpos, canchor) = if beside {
        let at = Point { x: r.max.x + 1_270_000, y: r.centre().y };
        (at + SIDE_GAP, (0.0, 0.0), at - SIDE_GAP, (0.0, 1.0))
    } else {
        (Point { x: r.centre().x, y: r.max.y + gap }, (0.5, 0.0), Point { x: r.centre().x, y: r.min.y - gap }, (0.5, 1.0))
    };
    let k = label_offset(c, COMMENT_OFFSET);
    let designator = LabelPlace { text: part_designator(c), at: dpos + d, anchor: danchor, size: TEXT_H, angle: 0.0, flipped: false };
    let comment = crate::params::comment(c).filter(|v| !v.is_empty()).map(|v| LabelPlace { text: v, at: cpos + k, anchor: canchor, size: TEXT_H, angle: 0.0, flipped: false });
    (designator, comment)
}

/// What automatic part text keeps clear of on a sheet: part bodies and pins, their designators and
/// comments, wires, net labels, power ports and free text. Build it once per sheet and ask
/// [`LabelRoom::labels`] for each part.
pub struct LabelRoom {
    /// Each box with the address of the part it belongs to (0 for other objects, wires included),
    /// so a part's own boxes are skipped.
    boxes: coppercraft_geom::RectGrid,
    /// The sheet's system font, for the texts that name none of their own.
    system: crate::pcb::TextFont,
}

/// 400 mil: a part, its text and a wire stub land in one or a few cells.
pub(super) const SHEET_GRID_CELL: i64 = 10_160_000;

fn addr(c: &Component) -> usize {
    std::ptr::from_ref(c) as usize
}

impl LabelRoom {
    pub fn new(sheet: &Sheet) -> LabelRoom {
        let system = sheet.system_font.face.clone();
        let mut boxes = vec![];
        for i in &sheet.items {
            match &i.kind {
                Kind::Component(o) => {
                    boxes.push((addr(o), component_extent(o)));
                    let (d, v) = component_labels(o);
                    let lab = |font: &crate::pcb::TextFont, l: &LabelPlace| label_rect_font(font, l);
                    if !d.text.is_empty() {
                        boxes.push((addr(o), lab(&crate::part_text::drawn_font(o, crate::part_text::DESIGNATOR_TEXT, &system), &d)));
                    }
                    if let Some(v) = v.filter(|v| !v.text.is_empty()) {
                        boxes.push((addr(o), lab(&crate::part_text::drawn_font(o, crate::part_text::COMMENT_TEXT, &system), &v)));
                    }
                    for (name, l) in crate::params::component_params(o).into_iter().filter(|(_, l)| !l.text.is_empty()) {
                        boxes.push((addr(o), lab(&crate::params::shown_font(o, &name, &system), &l)));
                    }
                }
                Kind::Wire { points, .. } => boxes.extend(points.windows(2).map(|w| (0, seg_box(w[0], w[1])))),
                Kind::NetLabel(l) => boxes.push((0, l.rect())),
                Kind::PowerPort(pp) => {
                    let (at, anchor) = crate::sch_look::power_label(pp);
                    boxes.push((0, power_box(pp)));
                    if pp.show_net {
                        boxes.push((0, power_rect(pp, at, anchor)));
                    }
                }
                Kind::Port(p) => boxes.push((0, port_box(p))),
                Kind::NoErc { at, .. } => boxes.push((0, no_erc_box(*at))),
                Kind::Text(x) => boxes.push((0, label_rect_font(&x.font, &x.place()))),
                _ => {}
            }
        }
        LabelRoom { boxes: coppercraft_geom::RectGrid::from_entries(SHEET_GRID_CELL, boxes), system }
    }

    /// Whether `r` (a text box of `c`) keeps clear of the wires, the other parts and their text,
    /// and the labels and texts of the sheet.
    pub fn clear(&self, c: &Component, r: coppercraft_geom::Rect) -> bool {
        self.clear_of_others(addr(c), r)
    }

    /// Whether `r` keeps clear of everything on the sheet, every part included.
    pub fn free(&self, r: coppercraft_geom::Rect) -> bool {
        self.clear_of_others(usize::MAX, r)
    }

    fn clear_of_others(&self, me: usize, r: coppercraft_geom::Rect) -> bool {
        let m = shrink(r, 100_000);
        !self.boxes.any_candidate(m, |owner, bounds| owner != me && rects_meet(m, bounds))
    }

    /// [`component_labels`] for a part of this sheet: automatic text (no `shown` list) that would
    /// land on a wire, another part or another text goes to the first clear side instead, as
    /// Altium's autoposition does: designator above and comment below, else both above, both
    /// below, both at a corner of a chip's body beside its upright pins, both right, both left.
    /// Dragged offsets apply to the side chosen.
    pub fn labels(&self, c: &Component) -> (LabelPlace, Option<LabelPlace>) {
        styled_labels(c, self.automatic(c), || {
            let bare = Component { shown: None, ..c.clone() };
            self.automatic(&bare)
        })
    }

    fn automatic(&self, c: &Component) -> (LabelPlace, Option<LabelPlace>) {
        let base = plain_labels(c);
        if c.shown.is_some() {
            return base;
        }
        use crate::part_text::{COMMENT_TEXT, DESIGNATOR_TEXT};
        let d_face = crate::part_text::drawn_font(c, DESIGNATOR_TEXT, &self.system);
        let k_face = crate::part_text::drawn_font(c, COMMENT_TEXT, &self.system);
        let clear_d = |l: &LabelPlace| l.text.is_empty() || self.clear(c, label_rect_font(&d_face, l));
        let clear_k = |l: &LabelPlace| l.text.is_empty() || self.clear(c, label_rect_font(&k_face, l));
        // The side is chosen as if nothing was dragged, so dragging a label never makes it jump.
        let (d0, k0) = (label_offset(c, DESIGNATOR_OFFSET), label_offset(c, COMMENT_OFFSET));
        let undragged = |l: &LabelPlace, off: Point| LabelPlace { at: l.at - off, ..l.clone() };
        if clear_d(&undragged(&base.0, d0)) && base.1.as_ref().is_none_or(|k| clear_k(&undragged(k, k0))) {
            return base;
        }
        let r = component_extent(c);
        let (gap, line) = (600_000, (CAP * EM * TEXT_H as f64) as i64 + 2 * SIDE_GAP.y);
        let mid = r.centre();
        let (top, bottom) = (Point { x: mid.x, y: r.max.y + gap }, Point { x: mid.x, y: r.min.y - gap });
        let (right, left) = (Point { x: r.max.x + 1_270_000, y: mid.y }, Point { x: r.min.x - 1_270_000, y: mid.y });
        let up = Point { x: 0, y: if base.1.is_some() { line } else { 0 } };
        // (designator at, anchor, comment at, anchor) for each side, in the order tried.
        let down = Point { x: 0, y: line };
        let body = if c.symbol.pins.len() > 3 { body_box(c) } else { coppercraft_geom::Rect::EMPTY };
        let corners = [(body.min.x, 0.0), (body.max.x, 1.0)].into_iter().filter(|_| !body.is_empty()).flat_map(|(x, side)| {
            let (above, below) = (Point { x, y: body.max.y + gap }, Point { x, y: body.min.y - gap });
            [(above + up, (side, 0.0), above, (side, 0.0)), (below, (side, 1.0), below - down, (side, 1.0))]
        }).filter(|&(da, dn, ka, kn)| {
            let own = |font: &crate::pcb::TextFont, l: LabelPlace| meets_component(c, label_rect_font(font, &l).inflate(NAME_GAP));
            !own(&d_face, LabelPlace { at: da, anchor: dn, ..base.0.clone() }) && !base.1.clone().is_some_and(|k| own(&k_face, LabelPlace { at: ka, anchor: kn, ..k }))
        });
        let sides = [
            (top + up, (0.5, 0.0), top, (0.5, 0.0)),
            (bottom, (0.5, 1.0), bottom - down, (0.5, 1.0)),
        ].into_iter().chain(corners).chain([
            (right + SIDE_GAP, (0.0, 0.0), right - SIDE_GAP, (0.0, 1.0)),
            (left + SIDE_GAP, (1.0, 0.0), left - SIDE_GAP, (1.0, 1.0)),
        ]);
        for (da, dn, ka, kn) in sides {
            let d = LabelPlace { at: da, anchor: dn, ..base.0.clone() };
            let k = base.1.clone().map(|v| LabelPlace { at: ka, anchor: kn, ..v });
            if clear_d(&d) && k.as_ref().is_none_or(&clear_k) {
                return (LabelPlace { at: da + d0, ..d }, k.map(|k| LabelPlace { at: ka + k0, ..k }));
            }
        }
        // A comment that only repeats the library name (a header or connector's "HDR-1x02-2.54")
        // is dropped when no side has room for it, rather than drawn over wires and pins.
        if base.1.as_ref().is_some_and(|k| k.text.eq_ignore_ascii_case(&c.lib_ref)) {
            for (da, dn) in [(top, (0.5, 0.0)), (bottom, (0.5, 1.0)), (right, (0.0, 0.0)), (left, (1.0, 0.0))] {
                let d = LabelPlace { at: da, anchor: dn, ..base.0.clone() };
                if clear_d(&d) {
                    return (LabelPlace { at: da + d0, ..d }, None);
                }
            }
        }
        base
    }
}

/// [`LabelRoom::labels`] for one part; build a [`LabelRoom`] once to place many.
pub fn component_labels_in(sheet: &Sheet, c: &Component) -> (LabelPlace, Option<LabelPlace>) {
    LabelRoom::new(sheet).labels(c)
}

pub use crate::contact::junction_points;

/// The designator as drawn: U1 for an ordinary part, U1A and U1B for the units of a multi-unit one.
pub fn part_designator(c: &Component) -> String {
    format!("{}{}", c.designator, unit_letters(c))
}

/// Which unit of its part `c` is: A, B, and AA after Z. Nothing for a part of one unit.
pub fn unit_letters(c: &Component) -> String {
    let (mut n, mut out) = (if c.part_count > 1 { c.part } else { 0 }, String::new());
    while n > 0 {
        out.insert(0, char::from(b'A' + ((n - 1) % 26) as u8));
        n = (n - 1) / 26;
    }
    out
}
