//! Where things are: the outline of an item, the pad or label under a point, and what a selection covers.

use super::*;

// ---- picking, for the select tool and the snaps of the placing tools

pub use coppercraft_model::geom::distance_to_segment as seg_dist;

/// A component's body, pins and their wire ends, as drawn. Its origin counts only when it draws nothing.
pub fn component_box(c: &sch::Component) -> coppercraft_model::geom::Rect {
    coppercraft_model::sch::component_box(c)
}

/// Where a blanket draws its flag at the edge: its lines, the "i" circle and the place its name
/// goes. None when it has no points.
pub(super) struct BlanketFlag {
    pub triangle: [Point; 3],
    pub lines: Vec<Vec<Point>>,
    pub circle: Option<(Point, Coord)>,
    pub label: Option<(Point, (f64, f64))>,
    pub diff_pair: Option<(Point, f64)>,
}

pub(super) fn blanket_flag(b: &sch::Blanket, value: Option<&str>) -> Option<BlanketFlag> {
    let l = look::blanket(b)?;
    let (lines, circle, label, diff_pair) = if b.name.is_empty() && b.tag.is_none() {
        (vec![], None, None, None)
    } else if b.is_diff_pair() {
        let angle = b.tag.map_or(90.0, |t| t.1);
        (look::diff_pair_with(l.stem[0], angle, value).to_vec(), None, None, Some((l.stem[0], angle)))
    } else {
        (vec![l.stem.to_vec()], Some(l.circle), (!b.name.is_empty()).then_some((l.label, l.anchor)), None)
    };
    Some(BlanketFlag { triangle: l.triangle, lines, circle, label, diff_pair })
}

/// The impedance value of a differential pair mark: its own `Impedance`, else the one in `values`.
pub(super) fn diff_pair_value(item: &sch::Item, values: &std::collections::HashMap<u64, String>) -> Option<String> {
    look::direct_impedance(item).or_else(|| values.get(&item.id.0).cloned())
}

/// The box a selected sheet item covers, with the impedance `value` of a differential pair mark
/// from the sheet cache or its own parameter.
pub fn sheet_item_box_cached(item: &sch::Item, values: &std::collections::HashMap<u64, String>) -> coppercraft_model::geom::Rect {
    sheet_item_box_with_value(item, diff_pair_value(item, values).as_deref())
}

/// [`sheet_item_box`] with a differential pair mark's impedance value, when known.
fn sheet_item_box_with_value(item: &sch::Item, value: Option<&str>) -> coppercraft_model::geom::Rect {
    let at = |q: Point, d: Coord| coppercraft_model::geom::Rect::new(q, q).inflate(d);
    match &item.kind {
        sch::Kind::Component(c) => component_box(c),
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => points.iter().copied().collect(),
        sch::Kind::HarnessConnector(c) => coppercraft_model::geom::Rect::new(c.at, c.at + coppercraft_model::geom::pt(c.size.x, -c.size.y)),
        sch::Kind::NetLabel(l) => words::net_label_box(l),
        sch::Kind::PowerPort(p) => words::power_port_box(p),
        sch::Kind::Junction { at: q } => at(*q, JUNCTION_R),
        sch::Kind::NoErc { at: q, .. } => at(*q, NO_ERC_R),
        sch::Kind::BusEntry { a, b } => coppercraft_model::geom::Rect::new(*a, *b),
        sch::Kind::Port(p) => coppercraft_model::geom::Rect::new(p.at - coppercraft_model::geom::pt(0, p.height / 2), p.at + coppercraft_model::geom::pt(p.width, p.height / 2)),
        sch::Kind::SheetSymbol(s) => coppercraft_model::geom::Rect::new(s.at, s.at + coppercraft_model::geom::pt(s.size.x, -s.size.y)),
        sch::Kind::Text(t) => label_box(&t.font, &t.place()),
        sch::Kind::Shape(s) => s.bbox(),
        sch::Kind::TextFrame(f) => {
            let (lo, hi) = f.shown_box();
            coppercraft_model::geom::Rect::new(lo, hi)
        },
        sch::Kind::Image(sch::Image { a, b, .. }) | sch::Kind::CompileMask { a, b } => coppercraft_model::geom::Rect::new(*a, *b),
        sch::Kind::Blanket(b) => look::blanket_box(b, value),
        sch::Kind::ParameterSet(p) => look::parameter_set_box_with(p, value),
    }
}

/// The box a selected sheet item is outlined with.
pub fn sheet_item_box(item: &sch::Item) -> coppercraft_model::geom::Rect {
    sheet_item_box_with_value(item, look::direct_impedance(item).as_deref())
}

/// The outline `line` of each of `sels`, objects of board `index` or ones inside a part of it:
/// around its shape, filled as strong as `fill`, else around its box. The board is gone through once
/// however many there are.
pub fn board_selected<'a>(p: &egui::Painter, xf: &Xf, index: usize, project: &coppercraft_model::Project, sels: impl IntoIterator<Item = &'a Sel>, line: Stroke, fill: u8) {
    let Some(b) = project.boards.get(index) else { return };
    let sels: Vec<&Sel> = sels.into_iter().filter(|s| matches!(s, Sel::Board { board, .. } | Sel::Part { board, .. } if *board == index)).collect();
    if sels.is_empty() {
        return;
    }
    let ids: std::collections::HashSet<u64> = sels.iter().filter_map(|s| if let Sel::Board { id, .. } | Sel::Part { id, .. } = s { Some(*id) } else { None }).collect();
    let items: std::collections::HashMap<u64, &pcb::Item> = b.items.iter().filter(|i| ids.contains(&i.id.0)).map(|i| (i.id.0, &**i)).collect();
    let parts: std::collections::HashMap<u64, &pcb::Component> = b.components.iter().filter(|c| ids.contains(&c.id.0)).map(|c| (c.id.0, &**c)).collect();
    let min_r = (2.0 / xf.zoom * NM_PER_MIL) as Coord;
    let fill = palette().selected_fill(fill);
    let line = Stroke::new(palette().outline(line.width), line.color);
    for sel in sels {
        let (rings, bounds) = match *sel {
            Sel::Board { id, .. } => match (parts.get(&id), items.get(&id)) {
                (Some(c), _) => (Some(shape::component_rings(c, min_r)).filter(|r| !r.is_empty()), Some(footprint_box(c))),
                (None, Some(i)) => {
                    let words = coppercraft_model::panel::own_words(project, index, i);
                    let kind = words.as_ref().unwrap_or(&i.kind);
                    let rings = kind_outline(kind, min_r);
                    let bounds = rings.is_none().then(|| kind_box(kind));
                    (rings, bounds)
                }
                (None, None) => (b.arrays.iter().find(|a| a.id.0 == id).map(|a| coppercraft_model::panel::outlines(project, a)), None),
            },
            Sel::Part { id, item, .. } => {
                let Some(rings) = parts.get(&id).and_then(|c| part_item_of(b, c, item)).and_then(|k| kind_outline(&k, min_r)) else { continue };
                (Some(rings), None)
            }
            _ => continue,
        };
        selected_outline(p, xf, rings, bounds, line, fill);
    }
}

/// One selected object: along its `rings`, else round its box.
fn selected_outline(p: &egui::Painter, xf: &Xf, rings: Option<Vec<Vec<Point>>>, bounds: Option<coppercraft_model::geom::Rect>, line: Stroke, fill: Color32) {
    if let Some(rings) = rings {
        for r in rings {
            let pts: Vec<Pos2> = r.iter().map(|q| xf.p(*q)).collect();
            if convex_ring(&pts) {
                p.add(egui::Shape::convex_polygon(pts.clone(), fill, Stroke::NONE));
            }
            p.add(closed_line(pts, line));
        }
    } else if let Some(r) = bounds.filter(|r| !r.is_empty()) {
        let r = r.inflate((3.0 / xf.zoom * NM_PER_MIL) as Coord);
        p.rect_stroke(egui::Rect::from_two_pos(xf.p(r.min), xf.p(r.max)), 2.0, line, egui::StrokeKind::Outside);
    }
}

/// Whether `pts` are a simple convex ring: no repeated corner, no edge crossing or touching
/// another, and every turn the same way. Only then does a fan fill stay inside the outline.
fn convex_ring(pts: &[Pos2]) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let at = |i: usize| {
        let q = pts[i % n];
        (f64::from(q.x), f64::from(q.y))
    };
    let cross = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let mut side = 0i8;
    for i in 0..n {
        let (a, b) = (at(i), at(i + 1));
        if a == b {
            return false;
        }
        let t = cross(a, b, at(i + 2));
        let s = if t > 1e-6 { 1 } else if t < -1e-6 { -1 } else { 0 };
        if s != 0 && side != 0 && s != side {
            return false;
        }
        if s != 0 {
            side = s;
        }
    }
    if side == 0 {
        return false;
    }
    let on = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        cross(p, q, r).abs() <= 1e-6
            && r.0 >= p.0.min(q.0) - 1e-6
            && r.0 <= p.0.max(q.0) + 1e-6
            && r.1 >= p.1.min(q.1) - 1e-6
            && r.1 <= p.1.max(q.1) + 1e-6
    };
    let touch = |a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)| {
        let (o1, o2, o3, o4) = (cross(a, b, c), cross(a, b, d), cross(c, d, a), cross(c, d, b));
        let opposite = |x: f64, y: f64| (x > 1e-6 && y < -1e-6) || (x < -1e-6 && y > 1e-6);
        (opposite(o1, o2) && opposite(o3, o4)) || on(a, b, c) || on(a, b, d) || on(c, d, a) || on(c, d, b)
    };
    for i in 0..n {
        let (a, b) = (at(i), at(i + 1));
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (c, d) = (at(j), at(j + 1));
            if a.0.max(b.0) < c.0.min(d.0) || c.0.max(d.0) < a.0.min(b.0) || a.1.max(b.1) < c.1.min(d.1) || c.1.max(d.1) < a.1.min(b.1) {
                continue;
            }
            if touch(a, b, c, d) {
                return false;
            }
        }
    }
    true
}

/// The rings a selected primitive `k`, as placed on the board, is outlined with: its own shape, in
/// nm; text is its turned box. `min_r` is the least half-width to draw, so thin tracks stay visible.
pub fn kind_outline(k: &pcb::Kind, min_r: Coord) -> Option<Vec<Vec<Point>>> {
    match k {
        pcb::Kind::Text(t) => Some(vec![text_ring(t)]),
        k => shape::item_rings(k, min_r),
    }
}

/// Part `id` and one primitive of its footprint, as it lies on the board with its words filled in.
pub fn part_item(b: &pcb::Board, id: u64, item: u64) -> Option<(&pcb::Component, pcb::Kind)> {
    let c = b.components.iter().find(|c| c.id.0 == id)?;
    Some((c, part_item_of(b, c, item)?))
}

/// One primitive of the part `c`, as [`part_item`] gives it.
pub fn part_item_of(b: &pcb::Board, c: &pcb::Component, item: u64) -> Option<pcb::Kind> {
    let i = c.footprint.items.iter().find(|i| i.id.0 == item)?;
    let mut k = seen_kind(c, &i.kind, b.flip(), true);
    if let pcb::Kind::Pad(p) = &mut k {
        p.net = p.net.or(i.net);
    }
    Some(k)
}

/// A text's box turned with it, not the axis-aligned box of the turned glyphs.
pub fn text_ring(t: &pcb::Text) -> Vec<Point> {
    let flat = pcb::Text { angle: 0.0, mirror: false, ..t.clone() };
    let r = text_box(&flat);
    let (lo, hi) = (r.min, r.max);
    [lo, pt(hi.x, lo.y), hi, pt(lo.x, hi.y)]
        .iter()
        .map(|q| {
            let d = *q - t.at;
            t.at + pt(if t.mirror { -d.x } else { d.x }, d.y).rotated(t.angle)
        })
        .collect()
}

/// A boxed marker identifies a waiver scoped to one electrical rule.
pub fn no_erc(p: &egui::Painter, c: Pos2, r: f32, specific: bool, width: f32) {
    let stroke = Stroke::new(width, Color32::RED);
    p.line_segment([c - vec2(r, r), c + vec2(r, r)], stroke);
    p.line_segment([c - vec2(r, -r), c + vec2(r, -r)], stroke);
    if specific {
        p.rect_stroke(egui::Rect::from_center_size(c, vec2(2.0 * r, 2.0 * r)), 0.0, stroke, egui::StrokeKind::Middle);
    }
}

/// Shared canvas rendering for a placed entry and its placement ghost.
pub fn sheet_entry(p: &egui::Painter, xf: &Xf, symbol: &sch::SheetSymbol, entry: &sch::SheetEntry, highlighted: bool) {
    let h = entry.font.height();
    let layout = sch::entry_look(symbol, entry, h);
    let ink = if highlighted { DRAWN_BLUE } else { rgb(ENTRY_LINE) };
    p.add(Shape::convex_polygon(layout.outline().iter().map(|q| xf.p(*q)).collect(),
        fill_rgb(ENTRY_FILL), Stroke::new(if highlighted { 2.0 } else { 1.0 + glow_px() }, ink)));
    name_in(p, xf, &entry.font.face, sch::LabelPlace { text: entry.name.clone(), at: layout.text_at, anchor: layout.anchor, size: h, angle: layout.angle, flipped: false }, ink);
}

pub fn sheet_entry_ref(sheet: &sch::Sheet, id: u64, index: usize) -> Option<(&sch::SheetSymbol, &sch::SheetEntry)> {
    let item = sheet.items.iter().find(|item| item.id.0 == id)?;
    let sch::Kind::SheetSymbol(symbol) = &item.kind else { return None };
    Some((symbol, symbol.entries.get(index)?))
}

pub fn pick_sheet_entry(sheet: &sch::Sheet, q: Point, tol: Coord) -> Option<(u64, usize)> {
    use coppercraft_model::geom::{Rect, distance_to_segment};
    let tol = tol.min(coppercraft_model::geom::mil(25.0));
    let mut best = None;
    for item in sheet.items.iter().rev() {
        let sch::Kind::SheetSymbol(symbol) = &item.kind else { continue };
        for (index, entry) in symbol.entries.iter().enumerate().rev() {
            let size = entry.font.height();
            let layout = sch::entry_look(symbol, entry, size);
            let body: Rect = layout.outline().iter().copied().collect();
            let label = label_box(&entry.font.face, &sch::LabelPlace {
                text: sch::parse_overbar(&entry.name).0, at: layout.text_at, anchor: layout.anchor, size, angle: layout.angle, flipped: false,
            });
            if !body.inflate(tol).contains(q) && !label.inflate(tol).contains(q) {
                continue;
            }
            let distance = distance_to_segment(q, body.centre(), label.centre());
            if best.is_none_or(|(last, _, _)| distance < last) {
                best = Some((distance, item.id.0, index));
            }
        }
    }
    best.map(|(_, id, index)| (id, index))
}

/// The topmost sheet item at `q`, within `tol` nm: small things before wires before parts.
pub fn pick_sheet(sheet: &sch::Sheet, q: Point, tol: Coord) -> Option<u64> {
    pick_sheet_where(sheet, q, tol, &|_| true)
}

/// [`pick_sheet`] with differential pair mark values already looked up in `cache`.
pub fn pick_sheet_cached(sheet: &sch::Sheet, q: Point, tol: Coord, cache: &SheetCache) -> Option<u64> {
    pick_sheet_where_with(sheet, q, tol, &|_| true, &cache.diff_pairs)
}

/// [`pick_sheet`] among the items `allow` lets through (the Selection Filter), without copying the sheet.
pub fn pick_sheet_where(sheet: &sch::Sheet, q: Point, tol: Coord, allow: &dyn Fn(&sch::Item) -> bool) -> Option<u64> {
    pick_sheet_where_with(sheet, q, tol, allow, &Default::default())
}

/// [`pick_sheet_where`] with differential pair mark values already looked up in `cache`.
pub fn pick_sheet_where_cached(sheet: &sch::Sheet, q: Point, tol: Coord, allow: &dyn Fn(&sch::Item) -> bool, cache: &SheetCache) -> Option<u64> {
    pick_sheet_where_with(sheet, q, tol, allow, &cache.diff_pairs)
}

/// [`pick_sheet_where`] with differential pair mark values by item id.
fn pick_sheet_where_with(sheet: &sch::Sheet, q: Point, tol: Coord, allow: &dyn Fn(&sch::Item) -> bool, values: &std::collections::HashMap<u64, String>) -> Option<u64> {
    let rank = |k: &sch::Kind| match k {
        sch::Kind::Junction { .. } | sch::Kind::NoErc { .. } | sch::Kind::NetLabel(_) | sch::Kind::PowerPort(_) => 0,
        sch::Kind::Wire { .. } | sch::Kind::Bus { .. } | sch::Kind::BusEntry { .. } | sch::Kind::SignalHarness { .. } => 1,
        sch::Kind::ParameterSet(_) => 2,
        _ => 3,
    };
    let boxed = |i: &sch::Item| sheet_item_box_cached(i, values);
    let hit = |i: &sch::Item| match &i.kind {
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => points.windows(2).any(|w| seg_dist(q, w[0], w[1]) <= tol as f64),
        // Lines are picked on the line; closed shapes and masks on their edge, or inside when filled.
        sch::Kind::Shape(sch::Shape::Line { a, b, .. }) => seg_dist(q, *a, *b) <= tol as f64,
        sch::Kind::Shape(sch::Shape::Polyline { points, .. } | sch::Shape::Bezier { points, .. }) => points.windows(2).any(|w| seg_dist(q, w[0], w[1]) <= tol as f64),
        sch::Kind::Shape(sch::Shape::Polygon { filled: false, .. } | sch::Shape::Rect { filled: false, .. } | sch::Shape::RoundRect { filled: false, .. } | sch::Shape::Ellipse { filled: false, .. } | sch::Shape::Arc { .. }) | sch::Kind::CompileMask { .. } => {
            let r = boxed(i);
            r.inflate(tol).contains(q) && !r.inflate(-tol).contains(q)
        }
        _ => boxed(i).inflate(tol).contains(q),
    };
    sheet.items.iter().rev().filter(|i| sch_shown(&i.kind) && allow(i) && hit(i)).min_by_key(|i| rank(&i.kind)).map(|i| i.id.0)
}

/// Every pad on a board, of the items and parts `of` lets through and on a layer `on` does: centre,
/// half its larger side, and net.
pub fn pads(b: &pcb::Board, of: &dyn Fn(Id) -> bool, on: &dyn Fn(pcb::Layer) -> bool) -> Vec<(Point, Coord, Option<pcb::NetId>)> {
    pads_near(b, of, on, None)
}

/// [`pads`], or only those with their centre within a distance of a point, or within their own
/// half size of it. The rest are passed over without being placed.
pub fn pads_near(b: &pcb::Board, of: &dyn Fn(Id) -> bool, on: &dyn Fn(pcb::Layer) -> bool, near: Option<(Point, Coord)>) -> Vec<(Point, Coord, Option<pcb::NetId>)> {
    let half = |pad: &pcb::Pad| pad.size.x.max(pad.size.y) / 2;
    // `slack` is for the rounding of a point brought into a part's own frame.
    let close = move |at: Point, q: Option<Point>, half: Coord, slack: Coord| near.zip(q).is_none_or(|((_, d), q)| q.distance(at) <= (half.max(d) + slack) as f64);
    let flip = b.flip();
    let q = near.map(|n| n.0);
    let free = b.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(pad) if close(pad.at, q, half(pad), 0) && of(i.id) && on(pad.layer) => Some((pad.at, half(pad), i.net)),
        _ => None,
    });
    let placed = b.components.iter().filter(|c| of(c.id)).flat_map(|c| {
        let xf = c.placement.xf();
        let q = q.map(|q| xf.unapply(q));
        let side = move |l: pcb::Layer| if xf.mirror { l.other_side(flip) } else { l };
        c.footprint.items.iter().filter_map(move |i| match &i.kind {
            pcb::Kind::Pad(pad) if close(pad.at, q, half(pad), 10) && on(side(pad.layer)) => Some((xf.apply(pad.at), half(pad), pad.net.or(i.net))),
            _ => None,
        })
    });
    free.chain(placed).collect()
}

/// Every place a track may start or end on copper: pads, vias and track ends, each with the
/// distance from its centre that still counts as on it, and its net. Only of what `of` lets
/// through, on the layers `on` does.
pub fn anchors(b: &pcb::Board, of: &dyn Fn(Id) -> bool, on: &dyn Fn(pcb::Layer) -> bool) -> Vec<(Point, Coord, Option<pcb::NetId>)> {
    let mut out = pads(b, of, on);
    for i in b.items.iter().filter(|i| of(i.id) && on(layer_of(&i.kind))) {
        match &i.kind {
            pcb::Kind::Via(v) => out.push((v.at, v.diameter / 2, i.net)),
            pcb::Kind::Track { a, b, width, .. } => out.extend([(*a, width / 2, i.net), (*b, width / 2, i.net)]),
            _ => {}
        }
    }
    out
}

/// A part's designator or comment text under `q` on a sheet, as `D:U1` or `C:U1`, for dragging it on its own.
pub fn sch_label_at(sheet: &sch::Sheet, q: Point, tol: Coord) -> Option<String> {
    let hit = |font: &pcb::TextFont, l: &sch::LabelPlace| !l.text.is_empty() && label_box(font, l).inflate(tol).contains(q);
    let room = sch::LabelRoom::new(sheet);
    let system = &sheet.system_font.face;
    sheet.items.iter().rev().find_map(|i| {
        let sch::Kind::Component(c) = &i.kind else { return None };
        let (d, v) = room.labels(c);
        let name = label_owner(c);
        if hit(&part_text::drawn_font(c, part_text::DESIGNATOR_TEXT, system), &d) {
            Some(format!("D:{name}"))
        } else if v.is_some_and(|v| hit(&part_text::drawn_font(c, part_text::COMMENT_TEXT, system), &v)) {
            Some(format!("C:{name}"))
        } else {
            // A shown parameter: `P:<item id>|<parameter>`.
            coppercraft_model::params::component_params(c).into_iter().find(|(n, l)| hit(&coppercraft_model::params::shown_font(c, n, system), l)).map(|(n, _)| format!("P:{}|{}", i.id.0, n))
        }
    })
}

/// The designator and comment texts of the parts of a sheet whose letters' box `take` accepts, named
/// as [`sch_label_at`] does.
pub fn sch_labels_in(sheet: &sch::Sheet, take: impl Fn(coppercraft_model::geom::Rect) -> bool) -> Vec<String> {
    let room = sch::LabelRoom::new(sheet);
    let system = &sheet.system_font.face;
    let of = |i: &sch::Item| {
        let sch::Kind::Component(c) = &i.kind else { return vec![] };
        let (d, v) = room.labels(c);
        let both = [("D", part_text::DESIGNATOR_TEXT, Some(d)), ("C", part_text::COMMENT_TEXT, v)];
        both.into_iter().filter(|(_, which, l)| l.as_ref().is_some_and(|l| !l.text.is_empty() && take(label_box(&part_text::drawn_font(c, which, system), l)))).map(|(k, ..)| format!("{k}:{}", label_owner(c))).collect()
    };
    sheet.items.iter().flat_map(|i| of(i)).collect()
}

/// What a part's own texts are named by. A unit of a multi-unit part is `U1#2`, so its text moves alone.
pub fn label_owner(c: &sch::Component) -> String {
    if c.part_count > 1 { format!("{}#{}", c.designator, c.part) } else { c.designator.clone() }
}

/// The box a selected board item or component is outlined with.
pub fn board_item_box(b: &pcb::Board, id: u64) -> Option<coppercraft_model::geom::Rect> {
    if let Some(c) = b.components.iter().find(|c| c.id.0 == id) {
        return Some(footprint_box(c));
    }
    b.items.iter().find(|i| i.id.0 == id).map(|i| kind_box(&i.kind))
}

/// The box around everything in `ids`, in one pass over the board.
pub fn owners_box(b: &pcb::Board, ids: &std::collections::HashSet<Owner>) -> Option<coppercraft_model::geom::Rect> {
    let flip = b.flip();
    let parts = b.components.iter().flat_map(|c| {
        let whole = ids.contains(&(c.id.0, 0)).then(|| footprint_box(c));
        let some = c.footprint.items.iter().filter(|i| ids.contains(&(c.id.0, i.id.0))).map(move |i| kind_box(&placed_kind(c, &i.kind, flip, false)));
        whole.into_iter().chain(some)
    });
    b.items.iter().filter(|i| ids.contains(&(i.id.0, 0))).map(|i| kind_box(&i.kind)).chain(parts).reduce(|a, b| a.union(b))
}

/// The box round `k`.
pub fn kind_box(k: &pcb::Kind) -> coppercraft_model::geom::Rect {
    coppercraft_model::outline::kind_box(k, &text_box)
}

pub use coppercraft_model::outline::contains as inside;

#[cfg(test)]
mod tests {
    use super::*;

    fn inside_ring(ring: &[Pos2], q: Pos2) -> bool {
        let n = ring.len();
        let mut odd = false;
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if (a.y > q.y) != (b.y > q.y) && f64::from(q.x) < f64::from(a.x) + f64::from(q.y - a.y) * f64::from(b.x - a.x) / f64::from(b.y - a.y) {
                odd = !odd;
            }
        }
        odd
    }

    /// How far `q` lies outside `ring`, or zero when it is inside it.
    fn outside(ring: &[Pos2], q: Pos2) -> f32 {
        if !q.x.is_finite() || !q.y.is_finite() {
            return f32::INFINITY;
        }
        if inside_ring(ring, q) {
            return 0.0;
        }
        let mut best = f32::INFINITY;
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len2 = dx * dx + dy * dy;
            let t = if len2 == 0.0 { 0.0 } else { (((q.x - a.x) * dx + (q.y - a.y) * dy) / len2).clamp(0.0, 1.0) };
            best = best.min(q.distance(egui::pos2(a.x + dx * t, a.y + dy * t)));
        }
        best
    }

    #[test]
    fn a_selected_outline_stays_near_itself() {
        let xf = Xf { screen: Pos2::new(500.0, 500.0), centre: Pos2::ZERO, zoom: 0.5 };
        let mm = |x: f64, y: f64| pt((x * 1e6) as Coord, (y * 1e6) as Coord);
        let ring = |v: &[(f64, f64)]| v.iter().map(|&(x, y)| mm(x, y)).collect::<Vec<Point>>();
        let star: Vec<Point> = (0..5).map(|i| Point::polar(Point::ZERO, 9_000_000, 90.0 + i as f64 * 144.0)).collect();
        let cases = [
            ("normal", ring(&[(-8.0, -8.0), (8.0, -8.0), (8.0, 8.0), (-8.0, 8.0)])),
            ("crossing", star),
            ("repeated", ring(&[(-6.0, -6.0), (6.0, -6.0), (6.0, 6.0), (6.0, 6.0), (-6.0, 6.0)])),
            ("doubling back", ring(&[(-7.0, -7.0), (1.0, -7.0), (1.0, 1.0), (1.0, -7.0), (7.0, -7.0), (7.0, 7.0), (-7.0, 7.0)])),
        ];
        let (stroke, fill) = (Stroke::new(1.5, Color32::WHITE), Color32::from_rgba_unmultiplied(0, 180, 255, 40));
        let tol = 5.0 * palette().outline(stroke.width);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
        for (name, ring) in cases {
            let expected: Vec<Pos2> = ring.iter().map(|q| xf.p(*q)).collect();
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                selected_outline(ui.painter(), &xf, Some(vec![ring.clone()]), None, stroke, fill);
            });
            out.textures_delta.clear();
            if name == "normal" {
                assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Path(p) if p.fill == fill)), "a normal outline keeps its fill");
            }
            let mut worst = 0.0f32;
            for prim in ctx.tessellate(out.shapes, 1.0) {
                let egui::epaint::Primitive::Mesh(m) = prim.primitive else { continue };
                for t in m.indices.chunks_exact(3) {
                    let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
                    let mid = |p: Pos2, q: Pos2| egui::pos2((p.x + q.x) * 0.5, (p.y + q.y) * 0.5);
                    let centre = egui::pos2((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
                    for q in [a, b, c, mid(a, b), mid(b, c), mid(c, a), centre] {
                        worst = worst.max(outside(&expected, q));
                    }
                }
            }
            assert!(worst <= tol, "{name}: draws {worst} px from its outline (limit {tol})");
        }
    }
}
