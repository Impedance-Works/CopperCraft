//! Checks for text and symbols drawn on top of each other.

use super::*;

/// Text on a sheet and the box each piece covers. `label` is 1 for a designator and 2 for a value
/// (the two a person can move with `sch.label.move`), 0 for everything else.
#[derive(Debug, Clone)]
pub struct SheetText {
    pub what: String,
    pub rect: coppercraft_geom::Rect,
    pub item: Id,
    pub label: u8,
}

pub fn sheet_texts(sheet: &Sheet) -> Vec<SheetText> {
    let mut out = vec![];
    let room = LabelRoom::new(sheet);
    for i in &sheet.items {
        match &i.kind {
            Kind::Component(c) => {
                let system = &sheet.system_font.face;
                let (d, v) = room.labels(c);
                if !d.text.is_empty() {
                    out.push(SheetText { what: part_designator(c), rect: label_rect_font(&crate::part_text::drawn_font(c, crate::part_text::DESIGNATOR_TEXT, system), &d), item: i.id, label: 1 });
                }
                // The parameters an imported part shows are texts of its symbol.
                let placed = c.shown.is_some();
                for t in c.symbol.shapes.iter().filter_map(|s| if let Shape::Text(t) = s { Some(t) } else { None }).filter(|t| placed && !t.text.contains(".Designator") && !t.text.is_empty()) {
                    let (angle, anchor) = upright(t.angle + c.placement.rotation, justify_anchor(t.justify));
                    let at = c.placement.apply(t.at);
                    let l = LabelPlace { text: t.text.clone(), at, anchor, size: text_height(t.size), angle, flipped: false };
                    out.push(SheetText { what: format!("{} text {}", part_designator(c), t.text), rect: label_rect_font(&t.font, &l), item: i.id, label: 0 });
                }
                if let Some(v) = v {
                    out.push(SheetText { what: format!("{} value {}", part_designator(c), v.text), rect: label_rect_font(&crate::part_text::drawn_font(c, crate::part_text::COMMENT_TEXT, system), &v), item: i.id, label: 2 });
                }
                for (name, l) in crate::params::component_params(c) {
                    out.push(SheetText { what: format!("{} parameter {}", part_designator(c), l.text), rect: label_rect_font(&crate::params::shown_font(c, &name, system), &l), item: i.id, label: 0 });
                }
            }
            Kind::NetLabel(l) => out.push(SheetText { what: format!("net label {}", l.text), rect: l.rect(), item: i.id, label: 0 }),
            Kind::PowerPort(p) if p.show_net => {
                let (at, anchor) = crate::sch_look::power_label(p);
                out.push(SheetText { what: format!("power port {}", p.net), rect: power_rect(p, at, anchor), item: i.id, label: 3 });
            }
            Kind::Text(t) => out.push(SheetText { what: format!("text {}", t.text), rect: label_rect_font(&t.font, &t.place()), item: i.id, label: 0 }),
            _ => {}
        }
    }
    out
}

pub(super) fn shrink(r: coppercraft_geom::Rect, by: i64) -> coppercraft_geom::Rect {
    coppercraft_geom::Rect::new(Point { x: r.min.x + by, y: r.min.y + by }, Point { x: r.max.x - by, y: r.max.y - by })
}

pub(super) fn rects_meet(a: coppercraft_geom::Rect, b: coppercraft_geom::Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

/// A wire segment's box, one nanometre larger all round, as text clearance tests it.
pub(super) fn seg_box(a: Point, b: Point) -> coppercraft_geom::Rect {
    coppercraft_geom::Rect::new(Point { x: a.x.min(b.x) - 1, y: a.y.min(b.y) - 1 }, Point { x: a.x.max(b.x) + 1, y: a.y.max(b.y) + 1 })
}

fn seg_meets_rect(a: Point, b: Point, r: coppercraft_geom::Rect) -> bool {
    rects_meet(seg_box(a, b), r)
}

/// What the text `t` collides with: other text, a part body or a wire, by name.
pub fn text_hits(sheet: &Sheet, texts: &[SheetText], t: &SheetText) -> Vec<String> {
    let mine = shrink(t.rect, 100_000);
    let mut out = vec![];
    for o in texts.iter().filter(|o| !(o.item == t.item && o.label == t.label)) {
        if texts_meet(t, o) {
            out.push(o.what.clone());
        }
    }
    for i in &sheet.items {
        match &i.kind {
            Kind::Component(c) => {
                if meets_component(c, mine) {
                    out.push(format!("the body of {}", part_designator(c)));
                }
                out.extend(pin_names(sheet, c).into_iter().filter(|(_, r)| rects_meet(mine, shrink(*r, 100_000))).map(|(name, _)| format!("pin name {name} of {}", part_designator(c))));
            }
            Kind::NoErc { at, .. } if rects_meet(mine, no_erc_box(*at)) => out.push("a no-connect mark".into()),
            Kind::Wire { points, .. } if points.windows(2).any(|w| seg_meets_rect(w[0], w[1], mine)) => out.push("a wire".into()),
            Kind::PowerPort(p) if i.id != t.item && rects_meet(mine, shrink(power_box(p), 100_000)) => out.push(format!("the symbol of power port {}", p.net)),
            Kind::Port(p) if i.id != t.item && rects_meet(mine, shrink(port_box(p), 100_000)) => out.push(format!("port {}", p.name)),
            _ => {}
        }
    }
    out
}

/// How far a name at a corner of a chip keeps from the numbers of the pins beside it.
pub(super) const NAME_GAP: i64 = 500_000;

/// The furthest a part's name may stand from it when it is moved out of the way (400 mil).
const NAME_REACH: i64 = 10_160_000;

/// Whether the part text `t` reads as its own part's: close to it, and no closer to another part.
pub fn beside_own_part(sheet: &Sheet, t: &SheetText) -> bool {
    let gap = |r: coppercraft_geom::Rect| {
        let (dx, dy) = ((r.min.x - t.rect.max.x).max(t.rect.min.x - r.max.x).max(0), (r.min.y - t.rect.max.y).max(t.rect.min.y - r.max.y).max(0));
        dx.max(dy)
    };
    let gaps = |own: bool| sheet.items.iter().filter(move |i| (i.id == t.item) == own).filter_map(move |i| if let Kind::Component(c) = &i.kind { Some(gap(component_extent(c))) } else { None }).min();
    gaps(true).is_none_or(|own| own <= NAME_REACH && gaps(false).is_none_or(|other| own <= other))
}

/// Whether two texts collide. A part's own designator and value must also keep a visible gap.
fn texts_meet(a: &SheetText, b: &SheetText) -> bool {
    let pair = a.item == b.item && matches!((a.label, b.label), (1, 2) | (2, 1));
    let by = if pair { -100_000 } else { 100_000 };
    rects_meet(shrink(a.rect, by), shrink(b.rect, by.max(0)))
}

/// The box a no-connect mark at `at` covers.
pub fn no_erc_box(at: Point) -> coppercraft_geom::Rect {
    coppercraft_geom::Rect::new(at - NO_ERC_REACH, at + NO_ERC_REACH)
}

/// The names drawn inside a part's body, each with the box it covers.
fn pin_names(sheet: &Sheet, c: &Component) -> Vec<(String, coppercraft_geom::Rect)> {
    let pins = c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part));
    let labels = pins.filter_map(|p| Some((p, pin_label(&c.symbol, p, &c.placement)?)));
    labels.map(|(p, l)| {
        let place = LabelPlace { text: l.text, at: l.at, anchor: l.anchor, size: p.name_height(&sheet.system_font), angle: l.angle, flipped: false };
        (place.text.clone(), label_rect_font(p.name_face(&sheet.system_font), &place))
    }).collect()
}

/// The box a power port's symbol (stem and ground bars, arrow and so on) covers.
pub fn power_box(pp: &PowerPort) -> coppercraft_geom::Rect {
    let look = crate::sch_look::power_port(pp);
    let mut r = coppercraft_geom::Rect::EMPTY;
    for [a, b] in look.lines {
        r.add(a);
        r.add(b);
    }
    if let Some((c, radius)) = look.ring {
        r.add(c - Point { x: radius, y: radius });
        r.add(c + Point { x: radius, y: radius });
    }
    r
}

/// The box a sheet port covers.
pub fn port_box(p: &Port) -> coppercraft_geom::Rect {
    let mut r = coppercraft_geom::Rect::EMPTY;
    for q in p.shape() {
        r.add(q);
    }
    r
}

/// Text that overlaps other text, a part body, a wire or a port: the text, what it
/// hits by name, and the item hit.
pub fn text_overlaps(sheet: &Sheet) -> Vec<(SheetText, String, Id)> {
    use coppercraft_geom::RectGrid;

    let texts = sheet_texts(sheet);
    if texts.is_empty() {
        return vec![];
    }
    let text_boxes = RectGrid::from_entries(SHEET_GRID_CELL, texts.iter().enumerate().map(|(i, text)| (i, shrink(text.rect, 100_000))).collect());
    let mut item_boxes = Vec::new();
    for (i, item) in sheet.items.iter().enumerate() {
        match &item.kind {
            Kind::Component(c) => {
                item_boxes.extend(component_boxes(c).into_iter().map(|r| (i, shrink(r, 100_000))));
                item_boxes.extend(pin_names(sheet, c).into_iter().map(|(_, r)| (i, shrink(r, 100_000))));
            }
            Kind::NoErc { at, .. } => item_boxes.push((i, no_erc_box(*at))),
            Kind::Wire { points, .. } => item_boxes.extend(points.windows(2).map(|w| (i, seg_box(w[0], w[1])))),
            Kind::PowerPort(p) => item_boxes.push((i, shrink(power_box(p), 100_000))),
            Kind::Port(p) => item_boxes.push((i, shrink(port_box(p), 100_000))),
            _ => {}
        }
    }
    let item_boxes = RectGrid::from_entries(SHEET_GRID_CELL, item_boxes);
    let meeting = |grid: &RectGrid, query| {
        let mut indices = Vec::new();
        grid.any_candidate(query, |index, bounds| {
            if rects_meet(query, bounds) {
                indices.push(index);
            }
            false
        });
        indices.sort_unstable();
        indices.dedup();
        indices
    };
    let names: std::collections::HashSet<_> = texts.iter().map(|t| t.what.as_str()).collect();
    let mut out = vec![];
    for t in &texts {
        let mine = shrink(t.rect, 100_000);
        let text_hits = meeting(&text_boxes, shrink(t.rect, -200_000)).into_iter().map(|i| &texts[i])
            .filter(|o| (o.item, o.label) != (t.item, t.label) && texts_meet(t, o)).map(|o| (o.what.clone(), o.item));
        let item_hits = meeting(&item_boxes, mine).into_iter().flat_map(|i| {
            let item = &sheet.items[i];
            if let Kind::Component(c) = &item.kind {
                // The grid holds the body, pins and pin names of a part: say which were hit.
                let body = meets_component(c, mine).then(|| format!("the body of {}", part_designator(c)));
                let names = pin_names(sheet, c).into_iter().filter(|(_, r)| rects_meet(mine, shrink(*r, 100_000))).map(|(name, _)| format!("pin name {name} of {}", part_designator(c)));
                return body.into_iter().chain(names).map(|what| (what, item.id)).collect::<Vec<_>>();
            }
            let what = match &item.kind {
                Kind::NoErc { .. } => "a no-connect mark".into(),
                Kind::PowerPort(p) if item.id != t.item => format!("the symbol of power port {}", p.net),
                Kind::PowerPort(_) => return vec![],
                Kind::Port(p) if item.id != t.item => format!("port {}", p.name),
                Kind::Port(_) => return vec![],
                _ => "a wire".into(),
            };
            vec![(what, item.id)]
        });
        let mut seen = std::collections::BTreeSet::new();
        // A text pair is found in both directions. Keep the one whose name sorts first.
        for (h, other) in text_hits.chain(item_hits) {
            if (!names.contains(h.as_str()) || t.what <= h) && seen.insert(h.clone()) {
                out.push((t.clone(), h, other));
            }
        }
    }
    out
}

/// Two drawn objects (not text) that sit on top of each other, and where.
#[derive(Debug, Clone)]
pub struct Collision {
    pub what: [String; 2],
    pub items: [Id; 2],
    pub at: Point,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Drawn {
    Wire,
    Body,
    Pin,
    Port,
}

/// Wires through part bodies or pins, power and sheet port symbols on wires, pins, parts or each other, and
/// parts on parts. Wires meeting wires and pins is connection, not collision.
pub fn symbol_overlaps(sheet: &Sheet) -> Vec<Collision> {
    use coppercraft_geom::{Rect, RectGrid};

    // Shrunk so that touching edges do not count; a flat box stays as it is.
    let inner = |r: Rect| if r.max.x - r.min.x > 200_000 && r.max.y - r.min.y > 200_000 { shrink(r, 100_000) } else { r };
    // (kind, item index, box, name, connection point of a pin or port)
    let mut drawn: Vec<(Drawn, usize, Rect, String, Point)> = vec![];
    for (i, item) in sheet.items.iter().enumerate() {
        match &item.kind {
            Kind::Wire { points, .. } => drawn.extend(points.windows(2).map(|w| (Drawn::Wire, i, seg_box(w[0], w[1]), "a wire".to_string(), w[0]))),
            Kind::PowerPort(p) => drawn.push((Drawn::Port, i, inner(power_box(p)), format!("the symbol of power port {}", p.net), p.at)),
            Kind::Port(p) => drawn.push((Drawn::Port, i, inner(port_box(p)), format!("port {}", p.name), p.at)),
            Kind::Component(c) => {
                let mut body = Rect::EMPTY;
                for s in &c.symbol.shapes {
                    let pts: Vec<Point> = match s {
                        Shape::Line { a, b, .. } | Shape::Rect { a, b, .. } | Shape::RoundRect { a, b, .. } => vec![*a, *b],
                        Shape::Polyline { points, .. } | Shape::Polygon { points, .. } | Shape::Bezier { points, .. } => points.clone(),
                        Shape::Ellipse { centre, radius, .. } => vec![*centre - *radius, *centre + *radius],
                        Shape::Arc { arc, .. } => { let b = arc.bbox(); vec![b.min, b.max] }
                        Shape::Text(_) => continue,
                    };
                    for q in pts {
                        body.add(c.placement.apply(q));
                    }
                }
                let name = part_designator(c);
                if !body.is_empty() {
                    drawn.push((Drawn::Body, i, inner(body), format!("the body of {name}"), c.placement.at));
                }
                for p in c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part)) {
                    let (a, h) = (c.placement.apply(p.at), c.placement.apply(p.hot()));
                    // The pin's line short of its ends, where wires and ports may touch it.
                    let len = (h.x - a.x).abs() + (h.y - a.y).abs();
                    if len <= 400_000 {
                        continue;
                    }
                    let step = Point { x: (h.x - a.x).signum() * 100_000, y: (h.y - a.y).signum() * 100_000 };
                    drawn.push((Drawn::Pin, i, seg_box(a + step, h - step), format!("pin {name}.{}", p.number), h));
                }
            }
            _ => {}
        }
    }
    let grid = RectGrid::from_entries(SHEET_GRID_CELL, drawn.iter().enumerate().map(|(n, d)| (n, d.2)).collect());
    let mut seen = std::collections::BTreeSet::new();
    let mut out = vec![];
    for (n, a) in drawn.iter().enumerate() {
        let mut near = vec![];
        grid.any_candidate(a.2, |m, bounds| {
            if m > n && rects_meet(a.2, bounds) {
                near.push(m);
            }
            false
        });
        near.sort_unstable();
        near.dedup();
        for m in near {
            let b = &drawn[m];
            let (first, second) = if a.0 <= b.0 { (a, b) } else { (b, a) };
            let collides = first.1 != second.1
                && match (first.0, second.0) {
                    (Drawn::Wire, Drawn::Wire) | (Drawn::Pin, Drawn::Pin) => false,
                    // A port may sit straight on a pin.
                    (Drawn::Pin, Drawn::Port) => first.4 != second.4,
                    _ => true,
                };
            if collides && seen.insert((first.1, second.1)) {
                let overlap = Point { x: (a.2.min.x.max(b.2.min.x) + a.2.max.x.min(b.2.max.x)) / 2, y: (a.2.min.y.max(b.2.min.y) + a.2.max.y.min(b.2.max.y)) / 2 };
                out.push(Collision { what: [first.3.clone(), second.3.clone()], items: [sheet.items[first.1].id, sheet.items[second.1].id], at: overlap });
            }
        }
    }
    for item in &sheet.items {
        if let Kind::Component(c) = &item.kind {
            pin_name_collisions(sheet, c, item.id, &mut out);
        }
    }
    out
}

/// Pin names of one part that sit on each other or across an outline of its body.
fn pin_name_collisions(sheet: &Sheet, c: &Component, id: Id, out: &mut Vec<Collision>) {
    let names: Vec<_> = pin_names(sheet, c).into_iter().map(|(n, r)| (n, shrink(r, 100_000))).collect();
    let des = part_designator(c);
    let outlines = c.symbol.shapes.iter().filter_map(|s| match s {
        Shape::Rect { a, b, .. } => Some(coppercraft_geom::Rect::new(c.placement.apply(*a), c.placement.apply(*b))),
        _ => None,
    });
    let outlines: Vec<_> = outlines.collect();
    for (i, (name, r)) in names.iter().enumerate() {
        let inside = |o: &coppercraft_geom::Rect| o.contains(r.min) && o.contains(r.max);
        let other = names[i + 1..].iter().find(|o| rects_meet(*r, o.1)).map(|o| format!("pin name {} of {des}", o.0));
        let across = outlines.iter().any(|o| rects_meet(*r, *o) && !inside(o)).then(|| format!("the body outline of {des}"));
        if let Some(hit) = other.or(across) {
            out.push(Collision { what: [format!("pin name {name} of {des}"), hit], items: [id, id], at: r.centre() });
        }
    }
}
