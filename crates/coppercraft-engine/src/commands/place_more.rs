//! More Place and Tools commands for the board: arcs by edge or any angle, full circles, keepout
//! arcs and circles, slots, text frames, rooms, converting selected primitives into regions,
//! board cutouts and polygons, and shelving polygon pours.

use super::board::{LayerArg, layer, net_id, text_width};
use super::convert::picked;
use super::{Len, P, board_mut, board_ref};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, Rect, mm, pt};
use coppercraft_model::{Id, pcb, rooms};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![
        &ARC_EDGE, &ARC_ANY_ANGLE, &FULL_CIRCLE, &KEEPOUT_ARC, &KEEPOUT_CIRCLE, &PLACE_SLOT, &TEXT_FRAME, &PLACE_ROOM,
        &CONVERT_REGION, &CONVERT_CUTOUT, &CONVERT_POLYGON, &REPOUR_MODIFIED, &SHELVE_SELECTED, &RESTORE_SELECTED, &SHELVE_ALL, &RESTORE_ALL,
    ]
}

/// The first default room name not yet used by a rule on the board.
fn default_room_name(b: &pcb::Board) -> String {
    (1u32..).map(|n| format!("Room{n}")).find(|n| b.rules.iter().all(|r| r.name() != n.as_str())).unwrap_or_default()

}

// ---- arcs

/// Put an arc of track (or drawing) on a board; the checks of pcb.place.arc.
pub(super) fn put_arc(s: &mut Session, board: usize, layer_arg: Option<LayerArg>, arc: Arc, width: Option<Len>, net: Option<String>) -> Result<Value> {
    if arc.radius <= 0 {
        return Err(Error::Refused("an arc needs a radius above zero".into()));
    }
    let width = width.map_or(250_000, |w| w.0);
    if width <= 0 {
        return Err(Error::Refused("an arc needs a width above zero, e.g. \"width\": \"0.25mm\"".into()));
    }
    let id = s.project.new_id();
    let b = board_mut(s, board)?;
    let l = match &layer_arg {
        Some(l) => layer(b, l)?,
        None => pcb::Layer::Copper(0),
    };
    if l == pcb::Layer::MultiLayer || l == pcb::Layer::KeepOut {
        return Err(Error::Refused("an arc goes on one layer: top, bottom, a copper number, top_silk, mechanical1 and so on".into()));
    }
    coppercraft_route::signal(b, l).map_err(Error::Refused)?;
    if net.is_some() && !l.is_copper() { return Err(Error::Refused("only copper carries a net: leave `net` out, or put the arc on a copper layer".into())); }
    let net = if l.is_copper() { net_id(b, net) } else { None };
    b.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Arc { layer: l, arc, width } }.into());
    let (p, q) = (arc.start_point(), arc.end_point());
    Ok(json!({"id": id.0, "from": [p.x, p.y], "to": [q.x, q.y], "centre": [arc.centre.x, arc.centre.y], "radius": arc.radius}))
}

fn angle_of(centre: Point, p: Point) -> f64 {
    ((p.y - centre.y) as f64).atan2((p.x - centre.x) as f64).to_degrees().rem_euclid(360.0)
}

fn dist(a: Point, b: Point) -> f64 {
    ((a.x - b.x) as f64).hypot((a.y - b.y) as f64)
}

cmd!(ARC_EDGE, "pcb.place.arc.arc_edge", "Arc (Edge)", "Place a quarter circle (90 degrees) of track from `start` to `end`, as the Arc (Edge) tool does: the two points are the arc's ends and the centre follows from them. `flip: true` bulges the arc to the other side (the Spacebar while placing).", edits: true,
    example: json!({"board": 0, "layer": "top_silk", "start": ["10mm", "10mm"], "end": ["14mm", "14mm"], "width": "0.2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<LayerArg>, start: P, end: P, width: Option<Len>, net: Option<String>, #[serde(default)] flip: bool }
        let a: A = params("pcb.place.arc.arc_edge", v)?;
        let (mut p, mut q) = (a.start.pt(), a.end.pt());
        if p == q {
            return Err(Error::Refused("the arc's start and end are the same point: give two different points".into()));
        }
        if a.flip {
            std::mem::swap(&mut p, &mut q);
        }
        // A 90 degree counter-clockwise arc from p to q: p - centre, turned a quarter, is q - centre.
        let (dx, dy) = ((q.x - p.x) as f64, (q.y - p.y) as f64);
        let (vx, vy) = ((-dx + dy) / 2.0, (-dx - dy) / 2.0);
        let centre = pt((p.x as f64 - vx).round() as Coord, (p.y as f64 - vy).round() as Coord);
        let arc = Arc { centre, radius: dist(centre, p).round() as Coord, start: angle_of(centre, p), sweep: 90.0 };
        put_arc(s, a.board, a.layer, arc, a.width, a.net)
    });

cmd!(ARC_ANY_ANGLE, "pcb.place.arc.arc_any_angle", "Arc (Any Angle)", "Place an arc of track around `centre`: `start` is a point on it (it sets the radius and where the arc begins) and `end` a point in the direction it stops. It runs counter-clockwise, or clockwise with `flip: true` (the Spacebar while placing).", edits: true,
    example: json!({"board": 0, "layer": "top_silk", "centre": ["10mm", "10mm"], "start": ["13mm", "10mm"], "end": ["10mm", "15mm"], "width": "0.2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<LayerArg>, centre: P, start: P, end: P, width: Option<Len>, net: Option<String>, #[serde(default)] flip: bool }
        let a: A = params("pcb.place.arc.arc_any_angle", v)?;
        let (c, p, q) = (a.centre.pt(), a.start.pt(), a.end.pt());
        if p == c || q == c {
            return Err(Error::Refused("`start` and `end` must not be the centre: the start point sets the radius".into()));
        }
        let (s0, e0) = (angle_of(c, p), angle_of(c, q));
        let mut arc = Arc::from_angles(c, dist(c, p).round() as Coord, s0, e0);
        if a.flip && !arc.is_circle() {
            arc.sweep -= 360.0;
        }
        put_arc(s, a.board, a.layer, arc, a.width, a.net)
    });

cmd!(FULL_CIRCLE, "pcb.place.arc.full_circle", "Full Circle", "Place a full circle of track: `centre` and `radius`, or a point on it as `edge`.", edits: true,
    example: json!({"board": 0, "layer": "top_silk", "centre": ["10mm", "10mm"], "radius": "2mm", "width": "0.2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<LayerArg>, centre: P, radius: Option<Len>, edge: Option<P>, width: Option<Len>, net: Option<String> }
        let a: A = params("pcb.place.arc.full_circle", v)?;
        let c = a.centre.pt();
        let r = match (a.radius, a.edge) {
            (Some(r), _) => r.0,
            (None, Some(e)) => dist(c, e.pt()).round() as Coord,
            _ => return Err(Error::Refused("a circle needs a `radius`, e.g. \"radius\": \"2mm\" (or a point on it as `edge`)".into())),
        };
        put_arc(s, a.board, a.layer, Arc { centre: c, radius: r, start: 0.0, sweep: 360.0 }, a.width, a.net)
    });

/// A keepout region around an arc `width` wide, or a ring for a full circle.
fn keepout_ring(arc: Arc, width: Coord) -> Polygon {
    const ERR: Coord = 1_000;
    const GROW: Coord = ERR + 2;
    let (ro, ri) = (arc.radius + width / 2 + GROW, (arc.radius - width / 2 - GROW).max(1));
    let outer = Arc { radius: ro, ..arc }.flatten(ERR);
    let inner = Arc { radius: ri, ..arc }.flatten(ERR);
    if arc.is_circle() {
        let mut o = outer;
        let mut i = inner;
        o.pop();
        i.pop();
        Polygon { outline: o, holes: vec![i] }
    } else {
        let mut ring = outer;
        ring.extend(inner.into_iter().rev());
        Polygon::new(ring)
    }
}

fn put_keepout(s: &mut Session, board: usize, l: Option<LayerArg>, arc: Arc, width: Option<Len>) -> Result<Value> {
    let w = width.map_or(250_000, |w| w.0);
    if w <= 0 || arc.radius <= 0 {
        return Err(Error::Refused("a keepout arc needs a radius and a width above zero".into()));
    }
    let b = board_ref(s, board)?;
    let l = layer(b, l.as_ref().unwrap_or(&LayerArg::S("all".into())))?;
    if !matches!(l, pcb::Layer::Copper(_) | pcb::Layer::KeepOut) {
        return Err(Error::Refused("a keepout goes on a copper layer or \"all\"".into()));
    }
    super::board::push(s, board, None, pcb::Kind::Region { layer: l, polygon: keepout_ring(arc, w), kind: pcb::RegionKind::KeepOut })
}

cmd!(KEEPOUT_ARC, "pcb.place.keepout.arc", "Keepout Arc", "Place a keepout arc: no copper may cross a band `width` wide (default 0.25mm) along the arc around `centre` with `radius`, from `start` to `end` degrees counter-clockwise. On one copper layer or every layer (`layer`: \"all\", the default).", edits: true,
    example: json!({"board": 0, "centre": ["10mm", "10mm"], "radius": "5mm", "start": 0, "end": 90, "width": "0.5mm", "layer": "all"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, centre: P, radius: Len, #[serde(default)] start: f64, #[serde(default)] end: f64, width: Option<Len>, layer: Option<LayerArg> }
        let a: A = params("pcb.place.keepout.arc", v)?;
        if a.start.rem_euclid(360.0) == a.end.rem_euclid(360.0) {
            return Err(Error::Refused("the arc starts and ends at the same angle: use pcb.place.keepout.full_circle for a circle".into()));
        }
        let arc = Arc::from_angles(a.centre.pt(), a.radius.0, a.start.rem_euclid(360.0), a.end.rem_euclid(360.0));
        put_keepout(s, a.board, a.layer, arc, a.width)
    });

cmd!(KEEPOUT_CIRCLE, "pcb.place.keepout.full_circle", "Keepout Full Circle", "Place a keepout circle: a ring `width` wide (default 0.25mm) around `centre` with `radius` that no copper may cross. On one copper layer or every layer (`layer`: \"all\", the default).", edits: true,
    example: json!({"board": 0, "centre": ["10mm", "10mm"], "radius": "5mm", "width": "0.5mm", "layer": "all"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, centre: P, radius: Len, width: Option<Len>, layer: Option<LayerArg> }
        let a: A = params("pcb.place.keepout.full_circle", v)?;
        put_keepout(s, a.board, a.layer, Arc { centre: a.centre.pt(), radius: a.radius.0, start: 0.0, sweep: 360.0 }, a.width)
    });

// ---- slot

cmd!(PLACE_SLOT, "pcb.place.slot", "Slot", "Place a routed slot: an elongated hole `length` long and `width` wide (the cutter diameter) centred at `at`, turned by `angle` degrees. Non-plated unless `plated` is true; a plated slot gets copper 1 mm wider all round, and may sit on a `net`.", edits: true,
    example: json!({"board": 0, "at": ["10mm", "10mm"], "length": "5mm", "width": "1.2mm", "angle": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: P, length: Len, width: Len, #[serde(default)] angle: f64, #[serde(default)] plated: bool, net: Option<String> }
        let a: A = params("pcb.place.slot", v)?;
        let (len, w) = (a.length.0, a.width.0);
        if w < mm(0.2) {
            return Err(Error::Refused("a slot must be at least 0.2 mm wide (the width is the cutter diameter)".into()));
        }
        if len <= w {
            return Err(Error::Refused(format!("the slot's length ({} mm) must be more than its width ({} mm); for a round hole use pcb.place.hole", len as f64 / 1e6, w as f64 / 1e6)));
        }
        if !a.plated && a.net.is_some() {
            return Err(Error::Refused("a non-plated slot has no copper to put on a net (set plated: true)".into()));
        }
        let ring = if a.plated { mm(1.0) } else { 0 };
        let kind = pcb::Kind::Pad(pcb::Pad {
            name: "SL".into(), at: a.at.pt(), angle: a.angle.rem_euclid(360.0), layer: pcb::Layer::MultiLayer, shape: pcb::PadShape::Round, size: pt(len + ring, w + ring),
            bottom: None, mid: None, expansion: Default::default(), hole: Some(pcb::Hole { diameter: w, slot: Some(len), plated: a.plated }), net: None,
        });
        super::board::push(s, a.board, a.net, kind)
    });

// ---- text frame

cmd!(TEXT_FRAME, "pcb.place.text_frame", "Text Frame", "Place `text` inside the rectangle from `a` to `b`, wrapped at the words so each line fits (one text item per line, top to bottom) and, unless `frame` is false, with a border drawn around it (not on copper). `layer` is any that takes text, top_silk by default; `margin` must be 0 or more. Refused if the text does not fit: make the frame bigger or the text smaller.", edits: true,
    example: json!({"board": 0, "a": ["2mm", "2mm"], "b": ["32mm", "10mm"], "text": "Rev A. Do not power without the heatsink fitted.", "layer": "top_silk", "height": "1mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, a: P, b: P, text: String, layer: Option<LayerArg>, height: Option<Len>, margin: Option<Len>, frame: Option<bool> }
        let a: A = params("pcb.place.text_frame", v)?;
        let r = Rect::new(a.a.pt(), a.b.pt());
        let height = a.height.map_or(mm(1.0), |h| h.0);
        let margin = a.margin.map_or(height / 2, |m| m.0);
        if a.text.trim().is_empty() {
            return Err(Error::Refused("the text is empty".into()));
        }
        if height < mm(0.5) {
            return Err(Error::Refused("text under 0.5 mm high will not print legibly (most fabs want 0.8 mm or more)".into()));
        }
        if margin < 0 { return Err(Error::Refused("the frame `margin` cannot be negative: give 0 or more, e.g. \"0.5mm\"".into())); }
        super::strip_text::check(&s.project, &coppercraft_model::frame::Fields::of_board(&s.project, a.board), &a.text)?;
        let b = board_ref(s, a.board)?;
        let l = layer(b, a.layer.as_ref().unwrap_or(&LayerArg::S("top_silk".into())))?;
        let mirror = super::board::text_side(b, l)?;
        let inner = r.width() - 2 * margin;
        // Greedy word wrap.
        let mut lines: Vec<String> = vec![];
        for para in a.text.lines() {
            let mut cur = String::new();
            for word in para.split_whitespace() {
                if text_width(word, &Default::default(), height, height) > inner {
                    return Err(Error::Refused(format!("the word `{word}` is wider than the frame: widen the frame or use a smaller `height`")));
                }
                let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if cur.is_empty() || text_width(&cand, &Default::default(), height, height) <= inner {
                    cur = cand;
                } else {
                    lines.push(std::mem::replace(&mut cur, word.to_string()));
                }
            }
            lines.push(cur);
        }
        // The tail of a `g` keeps clear of the line below it, and of the frame.
        let tail = |l: &String| coppercraft_model::stroke_font::depth(l, height);
        let pitch = height * 3 / 2 + if lines.iter().any(|l| tail(l) > 0) { height / 4 } else { 0 };
        let need = 2 * margin + height + (lines.len() as Coord - 1) * pitch + (lines.last().map_or(0, tail) - margin / 2).max(0);
        if need > r.height() {
            return Err(Error::Refused(format!("the text needs {} lines, {:.1} mm of height, but the frame is {:.1} mm high: make it taller or the text smaller", lines.len(), need as f64 / 1e6, r.height() as f64 / 1e6)));
        }
        let stroke = (height * 3 / 20).max(mm(0.15));
        let mut ids = vec![];
        for (k, line) in lines.iter().enumerate() {
            let y = r.max.y - margin - height - k as Coord * pitch;
            let at = if mirror { pt(r.min.x + margin + text_width(line, &Default::default(), height, height), y) } else { pt(r.min.x + margin, y) };
            let id = s.project.new_id();
            board_mut(s, a.board)?.items.push(pcb::Item { id, origin: None, net: None, kind: pcb::Kind::Text(pcb::Text { layer: l, at, text: line.clone(), height, width: None, stroke, angle: 0.0, mirror, font: Default::default(), text_box: None, on_baseline: false }) }.into());
            ids.push(id.0);
        }
        if a.frame.unwrap_or(true) && !l.is_copper() {
            let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
            for k in 0..4 {
                let id = s.project.new_id();
                board_mut(s, a.board)?.items.push(pcb::Item { id, origin: None, net: None, kind: pcb::Kind::Track { layer: l, a: c[k], b: c[(k + 1) % 4], width: stroke } }.into());
                ids.push(id.0);
            }
        }
        Ok(json!({"ids": ids, "lines": lines.len()}))
    });

// ---- room

cmd!(PLACE_ROOM, "pcb.place.room", "Room", "Place a placement room: a named area on the top or bottom side, a rectangle from `a` to `b` or a polygon through `points`. `parts` lists the designators the room holds: pcb.drc then reports a `room` violation for each one that is not wholly inside it on that side. The room is stored as a RoomDefinition design rule of that name (see it with rules.list; change its parts later with rules.set `scope1`), and its corners are kept in the rule's 0.0001 mil steps, rounded outward. Without `parts` the room holds the component class of the same name, as in Altium (pcb.component_class.set makes and fills it); until that class exists the room is only drawn and pcb.drc warns that it checks nothing. The room name cannot be blank and defaults to Room1, Room2 and so on.", edits: true,
    example: json!({"board": 0, "name": "Power", "a": ["2mm", "2mm"], "b": ["20mm", "15mm"], "side": "top", "parts": []}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: Option<String>, a: Option<P>, b: Option<P>, #[serde(default)] points: Vec<P>, side: Option<String>, #[serde(default)] parts: Vec<String> }
        let a: A = params("pcb.place.room", v)?;
        let ring = match (a.a, a.b) {
            (Some(p), Some(q)) => Polygon::rect(Rect::new(p.pt(), q.pt())).outline,
            _ => a.points.iter().map(|p| p.pt()).collect(),
        };
        let ring = super::areas::clean_ring(ring, "room", "give corners `a` and `b`, or three or more `points`")?;
        let bottom = match a.side.as_deref().map(str::to_ascii_lowercase).as_deref() {
            None | Some("top") => false,
            Some("bottom") => true,
            Some(x) => return Err(Error::Refused(format!("side `{x}` is not top or bottom"))),
        };
        let b = board_mut(s, a.board)?;
        let name = match a.name {
            Some(n) if n.trim().is_empty() => return Err(Error::Refused("a room needs a name, such as \"Power\" (or leave `name` out for Room1)".into())),
            Some(n) => n.trim().to_string(),
            None => default_room_name(b),
        };
        // The designators as the board spells them, so the scope reads like the board.
        let mut parts = vec![];
        for d in &a.parts {
            let c = b.components.iter().find(|c| c.designator.eq_ignore_ascii_case(d)).ok_or_else(|| Error::Refused(format!("no component {d} on the board for room {name} (update the PCB first, or leave it out of `parts`)")))?;
            parts.push(c.designator.clone());
        }
        rooms::add(b, &name, bottom, &ring).map_err(Error::Refused)?;
        if let (false, Some(rule)) = (parts.is_empty(), b.rules.last_mut()) {
            rule.set_scope1(&rooms::scope_of(&parts));
        }
        Ok(json!({"name": name, "scope": b.rules.last().map(|r| r.scope1().to_string())}))
    });

// ---- convert selected primitives

/// The closed outline made by chaining selected tracks and arcs end to end (or the one region or
/// fill selected), with its layer and the net they share.
fn outline_of(b: &pcb::Board, ids: &[u64]) -> Result<(Vec<Point>, pcb::Layer, Option<pcb::NetId>)> {
    let mut segs: Vec<Vec<Point>> = vec![];
    let (mut layers, mut nets): (Vec<pcb::Layer>, Vec<Option<pcb::NetId>>) = (vec![], vec![]);
    let mut direct: Option<Vec<Point>> = None;
    let mut used = 0;
    for it in b.items.iter().filter(|i| ids.contains(&i.id.0)) {
        match &it.kind {
            pcb::Kind::Track { layer, a, b, .. } => {
                segs.push(vec![*a, *b]);
                layers.push(*layer);
            }
            pcb::Kind::Arc { layer, arc, .. } => {
                segs.push(arc.flatten(10_000));
                layers.push(*layer);
            }
            pcb::Kind::Fill { layer, a, b, angle } => {
                direct = Some(coppercraft_model::outline::fill_ring(*a, *b, *angle));
                layers.push(*layer);
            }
            pcb::Kind::Region { layer, polygon, .. } => {
                direct = Some(polygon.outline.clone());
                layers.push(*layer);
            }
            _ => continue,
        }
        used += 1;
        nets.push(it.net);
    }
    if used == 0 {
        return Err(Error::Refused("select the tracks and arcs (or a fill or region) that make a closed shape first, or give their ids as `items`".into()));
    }
    if layers.iter().any(|l| *l != layers[0]) {
        return Err(Error::Refused("the selected objects are on different layers: select one layer's objects".into()));
    }
    let net = if nets.iter().all(|n| *n == nets[0]) { nets[0] } else { None };
    if let Some(d) = direct {
        if used > 1 {
            return Err(Error::Refused("select either one fill or region, or tracks and arcs that close a shape: not a mix".into()));
        }
        return Ok((d, layers[0], net));
    }
    let tol = 5_000.0;
    let close = |p: Point, q: Point| dist(p, q) <= tol;
    let mut taken = vec![false; segs.len()];
    let mut ring = segs[0].clone();
    taken[0] = true;
    loop {
        let end = *ring.last().expect("a segment has points");
        let next = (0..segs.len()).find(|&j| !taken[j] && (close(segs[j][0], end) || close(*segs[j].last().expect("points"), end)));
        let Some(j) = next else { break };
        taken[j] = true;
        let mut seg = segs[j].clone();
        if !close(seg[0], end) {
            seg.reverse();
        }
        ring.extend(seg.into_iter().skip(1));
    }
    if taken.iter().any(|t| !t) {
        return Err(Error::Refused("the selected tracks and arcs do not form one closed loop: some are left over, or the ends do not meet (snap them together first)".into()));
    }
    if !close(ring[0], *ring.last().expect("points")) {
        return Err(Error::Refused("the selected tracks and arcs do not close: the last end is not on the first start".into()));
    }
    ring.pop();
    ring.dedup();
    if ring.len() < 3 || coppercraft_model::geom::ring_area(&ring).abs() < 1.0 {
        return Err(Error::Refused("the selected objects enclose no area".into()));
    }
    Ok((ring, layers[0], net))
}

#[derive(Deserialize)]
struct Pick {
    #[serde(default)]
    board: usize,
    items: Option<Vec<u64>>,
}

fn convert(s: &mut Session, name: &str, v: Value, make: impl FnOnce(&mut pcb::Board, Id, Vec<Point>, pcb::Layer, Option<pcb::NetId>) -> Result<Value>) -> Result<Value> {
    let a: Pick = params(name, v)?;
    let ids = picked(s, a.board, &a.items);
    let (ring, l, net) = outline_of(board_ref(s, a.board)?, &ids)?;
    let id = s.project.new_id();
    make(board_mut(s, a.board)?, id, ring, l, net)
}

cmd!(CONVERT_REGION, "pcb.tools.convert.create_region_from_selected_primitives", "Create Region From Selected Primitives", "Make a solid region from the selected tracks and arcs that form a closed loop (or from one selected fill or region), on the same layer and net. The originals stay.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| convert(s, "pcb.tools.convert.create_region_from_selected_primitives", v, |b, id, ring, l, net| {
        b.items.push(pcb::Item { id, origin: None, net: if l.is_copper() { net } else { None }, kind: pcb::Kind::Region { layer: l, polygon: Polygon::new(ring), kind: pcb::RegionKind::Copper } }.into());
        Ok(json!({"id": id.0}))
    }));

cmd!(CONVERT_CUTOUT, "pcb.tools.convert.create_board_cutout_from_selected_primitives", "Create Board Cutout From Selected Primitives", "Make a board cutout (a hole cut through the board) from the selected tracks and arcs that form a closed loop, or from one selected fill or region. The originals stay; delete them if they should not print.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| convert(s, "pcb.tools.convert.create_board_cutout_from_selected_primitives", v, |b, id, ring, _, _| {
        b.items.push(pcb::Item { id, origin: None, net: None, kind: pcb::Kind::Region { layer: pcb::Layer::MultiLayer, polygon: Polygon::new(ring), kind: pcb::RegionKind::BoardCutout } }.into());
        Ok(json!({"id": id.0}))
    }));

cmd!(CONVERT_POLYGON, "pcb.tools.convert.create_polygon_from_selected_primitives", "Create Polygon From Selected Primitives", "Make a polygon pour from the selected tracks and arcs that form a closed loop on a copper layer (or from one selected fill or region), on the net they share, and fill it. It goes on top of the pour order, as pcb.pour.add does, and is named the next `Polygon N` above those in use. The originals stay.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| convert(s, "pcb.tools.convert.create_polygon_from_selected_primitives", v, |b, id, ring, l, net| {
        if !l.is_copper() {
            return Err(Error::Refused("a polygon pour goes on a copper layer: select objects on top, bottom or an inner copper layer".into()));
        }
        let name = super::pour::new_name(b);
        let pour = pcb::Pour { name, layer: l, outline: ring, net, order: 0, remove_islands: true, settings: Default::default(), fill: Default::default(), poured: 0 };
        b.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Pour(pour) }.into());
        coppercraft_pour::place(b, id);
        let set = coppercraft_pour::Settings::from_board(b);
        coppercraft_pour::repour(b, id, &set).map_err(|e| Error::Refused(e.to_string()))?;
        Ok(json!({"id": id.0}))
    }));

// ---- polygon pours

cmd!(REPOUR_MODIFIED, "pcb.tools.polygon_pours.repour_modified", "Repour Modified", "Repour only the polygon pours whose fill no longer matches the copper around them (pcb.drc lists them as stale), leaving the others as they are.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.tools.polygon_pours.repour_modified", v)?;
        let b = board_mut(s, a.board)?;
        let (ids, set) = (coppercraft_pour::pour_ids(b), coppercraft_pour::Settings::from_board(b));
        // A refilled pour is new copper for the pours after it, so each is judged when its turn comes.
        let done = coppercraft_pour::repour_changed(b, &ids, &set).map_err(|e| Error::Refused(e.to_string()))?;
        Ok(json!({"repoured": done.iter().map(|i| i.0).collect::<Vec<_>>()}))
    });

#[derive(Deserialize)]
struct Ids {
    #[serde(default)]
    board: usize,
    ids: Option<Vec<u64>>,
}

/// Move pours `ids` off the board into its shelf; returns their ids.
fn shelve(b: &mut pcb::Board, ids: &[u64]) -> Vec<u64> {
    let mut done = vec![];
    let mut keep = vec![];
    for mut it in std::mem::take(&mut b.items) {
        if matches!(it.kind, pcb::Kind::Pour(_)) && ids.contains(&it.id.0) {
            if let pcb::Kind::Pour(p) = &mut it.kind {
                p.fill.clear();
            }
            done.push(it.id.0);
            b.shelved.push(it);
        } else {
            keep.push(it);
        }
    }
    b.items = keep;
    done
}

cmd!(SHELVE_SELECTED, "pcb.tools.polygon_pours.shelve_selected", "Shelve Selected", "Put the selected polygon pours (or pours listed in `ids`) on the shelf: their copper disappears from the board, plots and checks, but the outline, net and settings are kept. pcb.tools.polygon_pours.restore_selected brings them back and refills them.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: Ids = params("pcb.tools.polygon_pours.shelve_selected", v)?;
        let want: Vec<u64> = match &a.ids {
            Some(v) => v.clone(),
            None => picked(s, a.board, &None),
        };
        let b = board_mut(s, a.board)?;
        let done = shelve(b, &want);
        if done.is_empty() {
            return Err(Error::Refused("no polygon pour is selected: select a pour (or give its id in `ids`) first".into()));
        }
        s.selection.retain(|x| !matches!(x, Sel::Board { board, id } if *board == a.board && done.contains(id)));
        Ok(json!({"shelved": done}))
    });

cmd!(SHELVE_ALL, "pcb.tools.polygon_pours.shelve_all_polygons", "Shelve All Polygons", "Put every polygon pour on the shelf (their copper leaves the board until restored). Useful to make routing and checks fast.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.tools.polygon_pours.shelve_all_polygons", v)?;
        let b = board_mut(s, a.board)?;
        let all: Vec<u64> = coppercraft_pour::pour_ids(b).iter().map(|i| i.0).collect();
        let done = shelve(b, &all);
        s.selection.retain(|x| !matches!(x, Sel::Board { board, id } if *board == a.board && done.contains(id)));
        Ok(json!({"shelved": done}))
    });

/// The pours on the shelf, with their board.
pub(super) fn on_shelf(s: &Session) -> Vec<Sel> {
    s.project.boards.iter().enumerate().flat_map(|(board, b)| b.shelved.iter().map(move |i| Sel::Board { board, id: i.id.0 })).collect()
}

/// Select the pours that came back since the shelf held `was`: Shelve Selected takes them again.
pub(super) fn select_unshelved(s: &mut Session, was: Vec<Sel>) {
    let still = on_shelf(s);
    let back: Vec<Sel> = was.into_iter().filter(|x| !still.contains(x)).collect();
    if !back.is_empty() {
        s.selection = back;
    }
}

/// Bring shelved pours `only` (all when None) back and refill them in pour order.
fn restore(b: &mut pcb::Board, only: Option<&[u64]>) -> Result<Vec<u64>> {
    let (back, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut b.shelved).into_iter().partition(|it| only.is_none_or(|o| o.contains(&it.id.0)));
    b.shelved = stay;
    let ids: Vec<Id> = back.iter().map(|i| i.id).collect();
    // Back to where it was drawn: of two pours at one place in the pour order, the first fills first.
    for it in back {
        let at = b.items.iter().position(|x| x.id > it.id).unwrap_or(b.items.len());
        b.items.insert(at, it);
    }
    let set = coppercraft_pour::Settings::from_board(b);
    coppercraft_pour::repour_many(b, &ids, &set).map_err(|e| Error::Refused(e.to_string()))?;
    Ok(ids.iter().map(|i| i.0).collect())
}

cmd!(RESTORE_ALL, "pcb.tools.polygon_pours.restore_all_polygons", "Unshelve All Polygons", "Bring every shelved polygon pour back onto the board, refill it and select it.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.tools.polygon_pours.restore_all_polygons", v)?;
        let b = board_mut(s, a.board)?;
        if b.shelved.is_empty() {
            return Err(Error::Refused("no polygon pours are shelved".into()));
        }
        let was = on_shelf(s);
        let done = restore(board_mut(s, a.board)?, None)?;
        select_unshelved(s, was);
        Ok(json!({"restored": done}))
    });

cmd!(RESTORE_SELECTED, "pcb.tools.polygon_pours.restore_selected", "Unshelve Selected", "Bring the shelved polygon pours listed in `ids` back onto the board, refill them and select them. Shelved pours cannot be selected (they are not drawn), so the refusal for a missing `ids` lists what is on the shelf.", edits: true,
    example: json!({"board": 0, "ids": [12]}),
    run: |s, v| {
        let a: Ids = params("pcb.tools.polygon_pours.restore_selected", v)?;
        let b = board_mut(s, a.board)?;
        let shelf: Vec<String> = b.shelved.iter().map(|i| match &i.kind { pcb::Kind::Pour(p) => format!("{} (id {})", p.name, i.id.0), _ => format!("id {}", i.id.0) }).collect();
        let Some(ids) = a.ids else {
            return Err(Error::Refused(if shelf.is_empty() { "no polygon pours are shelved".into() } else { format!("say which to unshelve with `ids`; shelved: {}. Unshelve All Polygons brings back every one", shelf.join(", ")) }));
        };
        if let Some(bad) = ids.iter().find(|i| !b.shelved.iter().any(|x| x.id.0 == **i)) {
            return Err(Error::Refused(format!("id {bad} is not a shelved pour; shelved: {}", if shelf.is_empty() { "none".into() } else { shelf.join(", ") })));
        }
        let was = on_shelf(s);
        let done = restore(board_mut(s, a.board)?, Some(&ids))?;
        select_unshelved(s, was);
        Ok(json!({"restored": done}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::{pcb, rooms};
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        s
    }

    fn arcs(s: &Session) -> Vec<coppercraft_model::geom::Arc> {
        s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Arc { arc, .. } = &i.kind { Some(*arc) } else { None }).collect()
    }

    #[test]
    fn arc_edge_is_a_quarter_through_both_points_and_flips() {
        let mut s = board();
        let r = s.run("pcb.place.arc.arc_edge", json!({"layer": "top_silk", "start": ["10mm", "10mm"], "end": ["14mm", "14mm"]})).unwrap();
        let a = arcs(&s)[0];
        assert_eq!(a.sweep, 90.0);
        let (p, q) = (a.start_point(), a.end_point());
        assert!((p.x - 10_000_000).abs() < 5 && (p.y - 10_000_000).abs() < 5, "{p:?}");
        assert!((q.x - 14_000_000).abs() < 5 && (q.y - 14_000_000).abs() < 5, "{q:?}");
        assert!((r["radius"].as_i64().unwrap() - 4_000_000).abs() < 5);
        // Flipped, the centre is on the other side of the chord.
        s.run("pcb.place.arc.arc_edge", json!({"layer": "top_silk", "start": ["10mm", "10mm"], "end": ["14mm", "14mm"], "flip": true})).unwrap();
        let b = arcs(&s)[1];
        assert!((b.centre.x - a.centre.x).abs() > 1_000_000);
        assert!(s.run("pcb.place.arc.arc_edge", json!({"start": [0, 0], "end": [0, 0]})).is_err());
    }

    #[test]
    fn any_angle_and_full_circle() {
        let mut s = board();
        s.run("pcb.place.arc.arc_any_angle", json!({"layer": "top_silk", "centre": ["10mm", "10mm"], "start": ["13mm", "10mm"], "end": ["10mm", "15mm"]})).unwrap();
        s.run("pcb.place.arc.arc_any_angle", json!({"layer": "top_silk", "centre": ["10mm", "10mm"], "start": ["13mm", "10mm"], "end": ["10mm", "15mm"], "flip": true})).unwrap();
        s.run("pcb.place.arc.full_circle", json!({"layer": "top_silk", "centre": ["10mm", "10mm"], "radius": "2mm"})).unwrap();
        let a = arcs(&s);
        assert_eq!((a[0].sweep, a[1].sweep, a[2].sweep), (90.0, -270.0, 360.0));
        assert_eq!(a[0].radius, 3_000_000);
        assert!(s.run("pcb.place.arc.full_circle", json!({"centre": [0, 0]})).unwrap_err().to_string().contains("radius"));
        s.undo();
        assert_eq!(arcs(&s).len(), 2);
    }

    #[test]
    fn keepout_arc_and_circle_make_keepout_regions() {
        let mut s = board();
        s.run("pcb.place.keepout.arc", json!({"centre": ["10mm", "10mm"], "radius": "5mm", "start": 0, "end": 90, "width": "1mm"})).unwrap();
        s.run("pcb.place.keepout.full_circle", json!({"centre": ["20mm", "10mm"], "radius": "5mm", "width": "1mm"})).unwrap();
        let regions: Vec<&coppercraft_model::geom::Polygon> = s.project.boards[0].items.iter().filter_map(|i| match &i.kind { pcb::Kind::Region { polygon, kind: pcb::RegionKind::KeepOut, .. } => Some(polygon), _ => None }).collect();
        assert_eq!(regions.len(), 2);
        assert!(regions[0].holes.is_empty() && regions[0].contains(coppercraft_model::geom::pt(15_000_000, 10_000_000)));
        assert_eq!(regions[1].holes.len(), 1);
        assert!(!regions[1].contains(coppercraft_model::geom::pt(20_000_000, 10_000_000)));
        assert!(s.run("pcb.place.keepout.arc", json!({"centre": [0, 0], "radius": "1mm", "start": 10, "end": 10})).is_err());
    }

    #[test]
    fn slot_is_a_slotted_pad() {
        let mut s = board();
        s.run("pcb.place.slot", json!({"at": ["10mm", "10mm"], "length": "5mm", "width": "1.2mm", "plated": true, "net": "GND", "angle": 90})).unwrap();
        let b = &s.project.boards[0];
        let pcb::Kind::Pad(p) = &b.items.last().unwrap().kind else { panic!("not a pad") };
        let h = p.hole.as_ref().unwrap();
        assert_eq!((h.diameter, h.slot, h.plated), (1_200_000, Some(5_000_000), true));
        assert!(p.net.is_some() && p.angle == 90.0);
        assert!(s.run("pcb.place.slot", json!({"at": [0, 0], "length": "1mm", "width": "1.2mm"})).unwrap_err().to_string().contains("length"));
        assert!(s.run("pcb.place.slot", json!({"at": [0, 0], "length": "3mm", "width": "1mm", "net": "GND"})).is_err());
    }

    #[test]
    fn text_frame_wraps_and_refuses_what_does_not_fit() {
        let mut s = board();
        let r = s.run("pcb.place.text_frame", json!({"a": ["2mm", "2mm"], "b": ["22mm", "14mm"], "text": "Rev A. Do not power without the heatsink fitted.", "height": "1mm"})).unwrap();
        let lines = r["lines"].as_u64().unwrap();
        assert!(lines >= 3, "{r}");
        let b = &s.project.boards[0];
        let texts = b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Text(_))).count() as u64;
        let tracks = b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count();
        assert_eq!((texts, tracks), (lines, 4));
        let e = s.run("pcb.place.text_frame", json!({"a": ["2mm", "2mm"], "b": ["22mm", "4mm"], "text": "Rev A. Do not power without the heatsink fitted.", "height": "1mm"})).unwrap_err().to_string();
        assert!(e.contains("taller"), "{e}");
        let e = s.run("pcb.place.text_frame", json!({"a": ["2mm", "2mm"], "b": ["6mm", "14mm"], "text": "Extraordinarily", "height": "1mm"})).unwrap_err().to_string();
        assert!(e.contains("wider"), "{e}");
        // Tails stay clear of the line below and of the frame; capitals stand as close as before.
        for (text, pitch) in [("Type Hub", 1_750_000), ("TYPE HUB", 1_500_000)] {
            let mut s = board();
            s.run("pcb.place.text_frame", json!({"a": ["2mm", "2mm"], "b": ["7mm", "5.75mm"], "text": text, "height": "1mm"})).unwrap();
            let y: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some(t.at.y) } else { None }).collect();
            assert_eq!((y.len(), y[0] - y[1]), (2, pitch), "{text}");
        }
        let e = s.run("pcb.place.text_frame", json!({"a": ["2mm", "2mm"], "b": ["22mm", "4mm"], "text": "Type", "margin": "0.5mm"})).err();
        assert!(e.is_some_and(|e| e.to_string().contains("taller")));
        let e = s.run("pcb.place.text_frame", json!({"a": ["2mm", "2mm"], "b": ["22mm", "14mm"], "text": "Type", "hieght": "1mm"})).unwrap_err().to_string();
        assert!(e.contains("hieght"), "{e}");
    }

    #[test]
    fn rooms_are_named_and_unique() {
        let mut s = board();
        let r = s.run("pcb.place.room", json!({"a": ["2mm", "2mm"], "b": ["20mm", "15mm"]})).unwrap();
        assert_eq!(r["name"], "Room1");
        s.run("pcb.place.room", json!({"name": "Power", "points": [[0, 0], ["5mm", 0], ["5mm", "5mm"]], "side": "bottom"})).unwrap();
        let made: Vec<_> = s.project.boards[0].rules.iter().filter(|r| r.kind() == pcb::RuleKind::RoomDefinition).collect();
        assert_eq!((made[0].get("LAYER"), made[1].get("LAYER")), (Some("TOP"), Some("BOTTOM")));
        assert_eq!(rooms::ring(made[1]).len(), 3);
        assert!(s.run("pcb.place.room", json!({"name": "Power", "a": [0, 0], "b": ["1mm", "1mm"]})).is_err());
        s.undo();
        assert_eq!(rooms::rooms(&s.project.boards[0]).len(), 1);
    }

    #[test]
    fn a_default_room_name_skips_names_already_taken() {
        let mut s = board();
        assert_eq!(s.run("pcb.place.room", json!({"name": "Room2", "a": ["2mm", "2mm"], "b": ["20mm", "15mm"]})).unwrap()["name"], "Room2");
        assert_eq!(s.run("pcb.place.room", json!({"a": ["2mm", "2mm"], "b": ["20mm", "15mm"]})).unwrap()["name"], "Room1");
        assert_eq!(s.run("pcb.place.room", json!({"a": ["2mm", "2mm"], "b": ["20mm", "15mm"]})).unwrap()["name"], "Room3");
        assert_eq!(rooms::rooms(&s.project.boards[0]).len(), 3);
    }

    /// Four tracks making a 10 x 5 mm rectangle on `layer` (0 = top copper, or a silk layer).
    fn rectangle(s: &mut Session, layer: pcb::Layer) -> Vec<u64> {
        let c = [(0, 0), (10, 0), (10, 5), (0, 5)];
        let mut ids = vec![];
        for k in 0..4 {
            let (p, q) = (c[k], c[(k + 1) % 4]);
            let id = s.project.new_id();
            let g = |a: (i64, i64)| coppercraft_model::geom::pt((a.0 + 5) * 1_000_000, (a.1 + 5) * 1_000_000);
            let net = if layer.is_copper() { Some(pcb::NetId(0)) } else { None };
            s.project.boards[0].items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Track { layer, a: g(p), b: g(q), width: 200_000 } }.into());
            ids.push(id.0);
        }
        ids
    }

    #[test]
    fn convert_closed_loops_into_region_cutout_and_polygon() {
        let mut s = board();
        s.project.boards[0].nets.push(pcb::Net { name: "GND".into() });
        let ids = rectangle(&mut s, pcb::Layer::Copper(0));
        s.selection = ids.iter().map(|id| crate::Sel::Board { board: 0, id: *id }).collect();
        s.run("pcb.tools.convert.create_region_from_selected_primitives", json!({})).unwrap();
        s.run("pcb.tools.convert.create_board_cutout_from_selected_primitives", json!({})).unwrap();
        let r = s.run("pcb.tools.convert.create_polygon_from_selected_primitives", json!({})).unwrap();
        let b = &s.project.boards[0];
        let kinds: Vec<pcb::RegionKind> = b.items.iter().filter_map(|i| match &i.kind { pcb::Kind::Region { kind, .. } => Some(*kind), _ => None }).collect();
        assert_eq!(kinds, [pcb::RegionKind::Copper, pcb::RegionKind::BoardCutout]);
        let pour = b.items.iter().find(|i| i.id.0 == r["id"].as_u64().unwrap()).unwrap();
        let pcb::Kind::Pour(p) = &pour.kind else { panic!("not a pour") };
        assert_eq!(p.outline.len(), 4);
        assert!(pour.net.is_some());
        // Originals stay, and an open shape is refused with the reason.
        assert_eq!(b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count(), 4);
        s.selection = ids[..3].iter().map(|id| crate::Sel::Board { board: 0, id: *id }).collect();
        let e = s.run("pcb.tools.convert.create_region_from_selected_primitives", json!({})).unwrap_err().to_string();
        assert!(e.contains("close"), "{e}");
        s.selection.clear();
        assert!(s.run("pcb.tools.convert.create_region_from_selected_primitives", json!({})).unwrap_err().to_string().contains("select"));
        // A polygon needs copper.
        let silk = rectangle(&mut s, pcb::Layer::TopOverlay);
        let e = s.run("pcb.tools.convert.create_polygon_from_selected_primitives", json!({"items": silk})).unwrap_err().to_string();
        assert!(e.contains("copper"), "{e}");
    }

    #[test]
    fn shelve_and_restore_pours() {
        let mut s = board();
        s.run("pcb.pour.add", json!({"net": "GND", "layer": "bottom", "points": [[0, 0], ["20mm", 0], ["20mm", "10mm"], [0, "10mm"]], "settings": {"remove_islands": false}})).unwrap();
        let pour = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Pour(_))).unwrap().id.0;
        s.run("pcb.pour.add", json!({"net": "GND", "layer": "top", "points": [["22mm", 0], ["30mm", 0], ["30mm", "10mm"]], "settings": {"remove_islands": false}})).unwrap();
        s.selection = vec![crate::Sel::Board { board: 0, id: pour }];
        assert_eq!(s.run("pcb.tools.polygon_pours.shelve_selected", json!({})).unwrap()["shelved"], json!([pour]));
        let b = &s.project.boards[0];
        assert_eq!((b.shelved.len(), b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pour(_))).count()), (1, 1));
        let e = s.run("pcb.tools.polygon_pours.restore_selected", json!({})).unwrap_err().to_string();
        assert!(e.contains(&format!("id {pour}")), "{e}");
        s.run("pcb.tools.polygon_pours.restore_selected", json!({"ids": [pour]})).unwrap();
        let b = &s.project.boards[0];
        assert!(b.shelved.is_empty());
        let pcb::Kind::Pour(p) = &b.items.iter().find(|i| i.id.0 == pour).unwrap().kind else { panic!() };
        assert!(!p.fill.is_empty());
        let all = s.run("pcb.tools.polygon_pours.shelve_all_polygons", json!({})).unwrap();
        assert_eq!(all["shelved"].as_array().unwrap().len(), 2);
        assert_eq!(s.run("pcb.tools.polygon_pours.restore_all_polygons", json!({})).unwrap()["restored"].as_array().unwrap().len(), 2);
        assert!(s.run("pcb.tools.polygon_pours.restore_all_polygons", json!({})).is_err());
        s.undo();
        assert_eq!(s.project.boards[0].shelved.len(), 2);
    }

    #[test]
    fn repour_modified_only_touches_stale_pours() {
        let mut s = board();
        s.run("pcb.pour.add", json!({"net": "GND", "layer": "top", "points": [[0, 0], ["20mm", 0], ["20mm", "10mm"], [0, "10mm"]], "settings": {"remove_islands": false}})).unwrap();
        assert_eq!(s.run("pcb.tools.polygon_pours.repour_modified", json!({})).unwrap()["repoured"], json!([]));
        // A track of another net through the pour makes its fill stale.
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", "5mm"], ["15mm", "5mm"]], "net": "SIG", "width": "0.25mm"})).unwrap();
        assert_eq!(s.run("pcb.tools.polygon_pours.repour_modified", json!({})).unwrap()["repoured"].as_array().unwrap().len(), 1);
        assert_eq!(s.run("pcb.tools.polygon_pours.repour_modified", json!({})).unwrap()["repoured"], json!([]));
    }

    #[test]
    fn inserting_a_pour_moves_shelved_pours_down_and_they_restore_in_place() {
        let order = |s: &Session| coppercraft_pour::pour_ids(&s.project.boards[0]).into_iter().map(|i| i.0).collect::<Vec<u64>>();
        let add = |s: &mut Session, net: &str, order: u32, x: u32| {
            let pts = json!([[format!("{x}mm"), "5mm"], [format!("{}mm", x + 5), "5mm"], [format!("{}mm", x + 5), "15mm"], [format!("{x}mm"), "15mm"]]);
            s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": 0, "points": pts, "order": order, "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap()
        };
        // A0, shelved S1, B2: a new pour at 1 goes before S and pushes both S and B down.
        let mut s = board();
        let a = add(&mut s, "GND", 0, 0);
        let shelf = add(&mut s, "VCC", 1, 10);
        s.run("pcb.tools.polygon_pours.shelve_selected", json!({"board": 0, "ids": [shelf]})).unwrap();
        let b = add(&mut s, "SIG", 2, 20);
        let n = add(&mut s, "3V3", 1, 30);
        assert_eq!(order(&s), [a, n, b]);
        s.run("pcb.tools.polygon_pours.restore_selected", json!({"board": 0, "ids": [shelf]})).unwrap();
        assert_eq!(order(&s), [a, n, shelf, b]);
        // A0, B1, shelved S2: a new pour at 0 pushes A and B down, and S with them.
        let mut s = board();
        let a = add(&mut s, "GND", 0, 0);
        let shelf = add(&mut s, "VCC", 2, 10);
        s.run("pcb.tools.polygon_pours.shelve_selected", json!({"board": 0, "ids": [shelf]})).unwrap();
        let b = add(&mut s, "SIG", 1, 20);
        let n = add(&mut s, "3V3", 0, 30);
        assert_eq!(order(&s), [n, a, b]);
        s.run("pcb.tools.polygon_pours.restore_selected", json!({"board": 0, "ids": [shelf]})).unwrap();
        assert_eq!(order(&s), [n, a, b, shelf]);
    }

    #[test]
    fn commands_read_a_turned_fill_as_turned() {
        use crate::Sel;
        use coppercraft_model::geom::{Rect, mm};
        use coppercraft_model::pcb;
        use serde_json::json;
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let id = s.run("pcb.place.fill", json!({"board": 0, "a": ["3mm", "2.9mm"], "b": ["7mm", "3.1mm"]})).unwrap()["id"].as_u64().unwrap();
        for i in s.project.boards[0].items.iter_mut() {
            if let pcb::Kind::Fill { angle, .. } = &mut i.kind {
                *angle = 45.0;
            }
        }
        // 4 by 0.2 mm at 45 degrees reaches 2.1 / root 2 = 1.485 mm each way from (5, 3).
        let turned = |what: &str, r: Rect| assert!((r.max.x - mm(6.485)).abs() < 1000 && (r.max.y - mm(4.485)).abs() < 1000, "{what}: {r:?}");
        let sel = Sel::Board { board: 0, id };
        turned("extent", crate::commands::edit2::extent(&s, sel).unwrap());
        s.selection = vec![sel];
        let m = s.run("reports.measure_selected_objects", json!({"board": 0})).unwrap();
        assert!((m["width_mm"].as_f64().unwrap() - 2.97).abs() < 0.01, "{m}");
        let part = pcb::Component { part: Default::default(),
            id: coppercraft_model::Id(999), origin: None, designator: "U1".into(), placement: Default::default(),
            footprint: pcb::Footprint { items: vec![pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: s.project.boards[0].items[0].kind.clone() }], ..Default::default() },
            params: vec![], unique_id: String::new(), locked: false,
        };
        turned("part box", crate::commands::align::body_box(&part));
        let region = s.run("pcb.tools.convert.create_region_from_selected_primitives", json!({"board": 0, "items": [id]})).unwrap()["id"].as_u64().unwrap();
        turned("region", s.project.boards[0].items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Region { polygon, .. } if i.id.0 == region => Some(polygon.bbox()),
            _ => None,
        }).unwrap());
        s.run("pcb.design.board_shape.define_from_selected_objects", json!({"board": 0, "items": [id]})).unwrap();
        let corners: Rect = s.project.boards[0].outline.iter().map(|e| match e {
            pcb::Edge::Line { a, .. } => *a,
            pcb::Edge::Arc { arc } => arc.start_point(),
        }).collect();
        turned("board shape", corners);
    }
}
