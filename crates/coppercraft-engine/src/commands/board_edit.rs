//! Board editing beyond placing: Select All and Select Net, Jump to Component, Unroute, free
//! pads and arcs, Board Options (origin, grid, units), editing the board shape's corners and the
//! Differential Pairs Editor.

use super::board::{LayerArg, layer, net_id};
use super::selmore::item_layer;
use super::{Len, P, board_mut};
use crate::reshape::{Change, reshape};
use crate::{Command, Error, Result, Sel, params};
use coppercraft_model::Id;
use coppercraft_model::geom::{Arc, Point};
use coppercraft_model::pcb;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&SELECT_ALL, &SELECT_NET, &JUMP_COMPONENT, &UNROUTE, &PLACE_PAD, &PLACE_ARC, &BOARD_OPTIONS, &OUTLINE_VERTEX, &PAIR_SET, &PAIR_DELETE]
}

fn board(s: &crate::Session, i: usize) -> Result<&pcb::Board> {
    s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i} (the project has {})", s.project.boards.len())))
}

fn item_net(i: &pcb::Item) -> Option<pcb::NetId> {
    match &i.kind {
        pcb::Kind::Pad(p) => i.net.or(p.net),
        _ => i.net,
    }
}

fn routing(k: &pcb::Kind) -> bool {
    matches!(k, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_))
}

fn net_named(b: &pcb::Board, name: &str) -> Result<pcb::NetId> {
    b.net(name).or_else(|| b.nets.iter().position(|n| n.name.eq_ignore_ascii_case(name)).map(|i| pcb::NetId(i as u32))).ok_or_else(|| {
        let mut have: Vec<&str> = b.nets.iter().map(|n| n.name.as_str()).collect();
        have.sort();
        have.truncate(12);
        Error::Refused(format!("no net {name} on the board; it has {} (Design > Update PCB brings the schematic's nets across)", if have.is_empty() { "none".into() } else { have.join(", ") }))
    })
}

cmd!(SELECT_ALL, "pcb.select.all", "Select All", "Select every free object, component and embedded board array on the board, or only the free objects on `layer` (top, bottom, top_silk, ...).", edits: false, effect: Selects,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<LayerArg> }
        let a: A = params("pcb.select.all", v)?;
        let b = board(s, a.board)?;
        let only = a.layer.as_ref().map(|l| layer(b, l)).transpose()?;
        let mut sel: Vec<Sel> = b.items.iter().filter(|i| only.is_none_or(|l| item_layer(&i.kind) == Some(l) || (l.is_copper() && matches!(i.kind, pcb::Kind::Via(_))))).map(|i| Sel::Board { board: a.board, id: i.id.0 }).collect();
        if only.is_none() {
            sel.extend(b.components.iter().map(|c| c.id).chain(b.arrays.iter().map(|x| x.id)).map(|id| Sel::Board { board: a.board, id: id.0 }));
        }
        s.selection = sel.clone();
        Ok(json!({"selected": sel.len()}))
    });

cmd!(SELECT_NET, "pcb.select.net", "Select Net", "Select every track, arc, via, pad, fill and pour on `net`, and list the component pads on it.", edits: false, effect: Selects,
    example: json!({"board": 0, "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: String }
        let a: A = params("pcb.select.net", v)?;
        let b = board(s, a.board)?;
        let net = net_named(b, &a.net)?;
        let sel: Vec<Sel> = b.items.iter().filter(|i| item_net(i) == Some(net)).map(|i| Sel::Board { board: a.board, id: i.id.0 }).collect();
        let pads: Vec<String> = b.components.iter().flat_map(|c| c.footprint.items.iter().filter_map(move |i| match &i.kind {
            pcb::Kind::Pad(p) if p.net == Some(net) => Some(format!("{}.{}", c.designator, p.name)),
            _ => None,
        })).collect();
        let name = b.net_name(net).map(str::to_string);
        s.selection = sel.clone();
        Ok(json!({"net": name, "selected": sel.len(), "pads": pads}))
    });

cmd!(JUMP_COMPONENT, "pcb.jump.component", "Jump to Component", "Find a component by designator and select it; the result gives where it is so the view can go there.", edits: false, effect: Selects,
    example: json!({"board": 0, "designator": "U1"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, designator: String }
        let a: A = params("pcb.jump.component", v)?;
        let b = board(s, a.board)?;
        let want = a.designator.trim();
        let Some(c) = b.components.iter().find(|c| c.designator.eq_ignore_ascii_case(want)) else {
            let mut near: Vec<&str> = b.components.iter().map(|c| c.designator.as_str()).filter(|d| d.chars().next() == want.chars().next()).collect();
            if near.is_empty() {
                near = b.components.iter().map(|c| c.designator.as_str()).collect();
            }
            near.sort();
            near.truncate(12);
            return Err(Error::Refused(format!("no component {want} on the board; try {}", if near.is_empty() { "updating the PCB from the schematic first".into() } else { near.join(", ") })));
        };
        let (id, at, des) = (c.id, c.placement.at, c.designator.clone());
        let (rotation, bottom) = (c.placement.rotation, c.placement.mirror);
        s.selection = vec![Sel::Board { board: a.board, id: id.0 }];
        Ok(json!({"designator": des, "id": id.0, "at": [at.x, at.y], "rotation": rotation, "bottom": bottom}))
    });

/// Where pads are on the board: (layer, centre, reach) with reach the larger half side.
fn pad_spots(b: &pcb::Board) -> Vec<(pcb::Layer, Point, i64)> {
    let mut out = vec![];
    let mut add = |p: &pcb::Pad, at: Point, layer: pcb::Layer| out.push((layer, at, p.size.x.max(p.size.y) / 2));
    for i in &b.items {
        if let pcb::Kind::Pad(p) = &i.kind {
            add(p, p.at, p.layer);
        }
    }
    for c in &b.components {
        for i in &c.footprint.items {
            if let pcb::Kind::Pad(p) = &i.kind {
                add(p, c.placement.apply(p.at), c.board_layer(p.layer, b.stack.copper_count()));
            }
        }
    }
    out
}

/// The ends of a routing object, with the layer they are on (None for a via, on every layer).
fn ends(k: &pcb::Kind) -> Vec<(Option<pcb::Layer>, Point, i64)> {
    match k {
        pcb::Kind::Track { layer, a, b, width } => vec![(Some(*layer), *a, width / 2), (Some(*layer), *b, width / 2)],
        pcb::Kind::Arc { layer, arc, width } => vec![(Some(*layer), arc.start_point(), width / 2), (Some(*layer), arc.end_point(), width / 2)],
        pcb::Kind::Via(v) => vec![(None, v.at, v.diameter / 2)],
        _ => vec![],
    }
}

/// The routing joined to `start` end to end, stopping at pads: one connection of a net.
fn connection(b: &pcb::Board, start: Id) -> Vec<Id> {
    let pads = pad_spots(b);
    let on_pad = |l: Option<pcb::Layer>, p: Point| pads.iter().any(|(pl, at, r)| (l.is_none() || l == Some(*pl) || *pl == pcb::Layer::MultiLayer) && p.distance(*at) <= *r as f64);
    let mut done = vec![start];
    let mut todo = vec![start];
    while let Some(id) = todo.pop() {
        let Some(it) = b.items.iter().find(|i| i.id == id) else { continue };
        for (l, p, r) in ends(&it.kind) {
            if l.is_some() && on_pad(l, p) {
                continue;
            }
            let next: Vec<Id> = b.items.iter().filter(|o| routing(&o.kind) && !done.contains(&o.id) && ends(&o.kind).iter().any(|(ol, q, or)| {
                let via = l.is_none() || ol.is_none();
                (via || *ol == l) && p.distance(*q) <= (if via { r.max(*or) } else { 1_000 }) as f64
            })).map(|o| o.id).collect();
            done.extend(&next);
            todo.extend(next);
        }
    }
    done
}

cmd!(UNROUTE, "pcb.route.unroute", "Unroute", "Remove routing (tracks, arcs and vias): on `net`, joined to `component`'s pads, the one connection through track or via `item`, or with none of these, all of it. Teardrops go with their tracks; pads, pours, fills and locked copper stay; `left_locked` says how many locked tracks, arcs or vias were left.", edits: true,
    example: json!({"board": 0, "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: Option<String>, component: Option<String>, item: Option<u64> }
        let a: A = params("pcb.route.unroute", v)?;
        let b = board(s, a.board)?;
        let gone: Vec<Id> = if let Some(id) = a.item {
            match b.items.iter().find(|i| i.id == Id(id)) {
                Some(i) if routing(&i.kind) => connection(b, i.id),
                Some(_) => return Err(Error::Refused(format!("object {id} is not a track, arc or via; pick routing to unroute a connection"))),
                None => return Err(Error::Refused(format!("no object {id} on board {}", a.board))),
            }
        } else if let Some(d) = &a.component {
            let c = b.components.iter().find(|c| c.designator.eq_ignore_ascii_case(d)).ok_or_else(|| Error::Refused(format!("no component {d} on the board")))?;
            let spots: Vec<(pcb::Layer, Point, i64)> = c.footprint.items.iter().filter_map(|i| match &i.kind {
                pcb::Kind::Pad(p) => Some((c.board_layer(p.layer, b.stack.copper_count()), c.placement.apply(p.at), p.size.x.max(p.size.y) / 2)),
                _ => None,
            }).collect();
            let mut out = vec![];
            for it in b.items.iter().filter(|i| routing(&i.kind)) {
                let hits = ends(&it.kind).iter().any(|(l, p, _)| spots.iter().any(|(pl, at, r)| (l.is_none() || *l == Some(*pl) || *pl == pcb::Layer::MultiLayer) && p.distance(*at) <= *r as f64));
                if hits && !out.contains(&it.id) {
                    out.extend(connection(b, it.id).into_iter().filter(|x| !out.contains(x)).collect::<Vec<_>>());
                }
            }
            out
        } else if let Some(n) = &a.net {
            let net = net_named(b, n)?;
            b.items.iter().filter(|i| routing(&i.kind) && i.net == Some(net)).map(|i| i.id).collect()
        } else {
            b.items.iter().filter(|i| routing(&i.kind)).map(|i| i.id).collect()
        };
        let locked = b.locked_ids();
        let (left_locked, mut gone): (Vec<Id>, Vec<Id>) = gone.into_iter().partition(|id| locked.contains(id));
        let drops = coppercraft_route::teardrops_gone(b, &gone.iter().copied().collect());
        gone.extend(drops.into_iter().filter(|id| !locked.contains(id)));
        let b = board_mut(s, a.board)?;
        b.items.retain(|i| !gone.contains(&i.id));
        s.selection.retain(|x| !matches!(x, Sel::Board { board, id } if *board == a.board && gone.contains(&Id(*id))));
        let mut out = json!({"removed": gone.len(), "ids": gone.iter().map(|i| i.0).collect::<Vec<_>>(), "left_locked": left_locked.len()});
        if !left_locked.is_empty() {
            out["left_locked_ids"] = json!(left_locked.iter().map(|i| i.0).collect::<Vec<_>>());
            out["message"] = json!(format!("left {} locked routing object(s) in place", left_locked.len()));
        }
        Ok(out)
    });

#[derive(Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "snake_case")]
pub(super) enum Shape {
    #[default]
    Round,
    Rect,
    Octagon,
    Roundrect,
}

impl Shape {
    pub(super) fn pad(self) -> pcb::PadShape {
        match self {
            Shape::Round => pcb::PadShape::Round,
            Shape::Rect => pcb::PadShape::Rect,
            Shape::Octagon => pcb::PadShape::Octagon,
            Shape::Roundrect => pcb::PadShape::RoundRect(25),
        }
    }
}

cmd!(PLACE_PAD, "pcb.place.pad", "Pad", "Place a free pad (a test point, a mounting pad, a pad for a wire). With a `hole` above zero it goes through every layer (`hole` 0 or left out is a surface pad); without one it sits on `layer` (top by default). Shapes: round, rect, octagon, roundrect.", edits: true,
    example: json!({"board": 0, "at": ["20mm", "10mm"], "size": ["1.6mm", "1.6mm"], "hole": "0.8mm", "shape": "round", "name": "TP1", "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: P, size: Option<P>, hole: Option<Len>, #[serde(default)] shape: Shape, layer: Option<LayerArg>, name: Option<String>, net: Option<String>, #[serde(default)] angle: f64 }
        let a: A = params("pcb.place.pad", v)?;
        let size = a.size.map_or(coppercraft_model::geom::pt(1_500_000, 1_500_000), |p| p.pt());
        if size.x <= 0 || size.y <= 0 {
            return Err(Error::Refused("a pad needs a size above zero, e.g. \"size\": [\"1.5mm\", \"1.5mm\"]".into()));
        }
        if let Some(h) = a.hole
            && h.0 < 0
        {
            return Err(Error::Refused(format!("the hole ({:.3} mm) cannot be negative (must be above zero): give a hole of 0 or more, or leave `hole` out for a surface pad", h.0 as f64 / 1e6)));
        }
        let hole = a.hole.filter(|h| h.0 > 0);
        if let Some(h) = hole
            && h.0 >= size.x.min(size.y)
        {
            return Err(Error::Refused(format!("the hole ({:.3} mm) must be smaller than the pad ({:.3} mm): make `size` bigger or `hole` smaller", h.0 as f64 / 1e6, size.x.min(size.y) as f64 / 1e6)));
        }
        let id = s.project.new_id();
        let b = board_mut(s, a.board)?;
        let l = match (&hole, &a.layer) {
            (Some(_), Some(l)) => { layer(b, l)?; pcb::Layer::MultiLayer }
            (Some(_), None) => pcb::Layer::MultiLayer,
            (None, Some(l)) => layer(b, l)?,
            (None, None) => pcb::Layer::Copper(0),
        };
        if !l.is_copper() {
            return Err(Error::Refused(format!("a pad goes on copper, not {}: use top, bottom or a copper number", l.word())));
        }
        let net = net_id(b, a.net);
        let shape = a.shape.pad();
        let n = b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count() + 1;
        let pad = pcb::Pad { name: a.name.unwrap_or_else(|| n.to_string()), at: a.at.pt(), angle: a.angle, layer: l, shape, size, bottom: None, mid: None, expansion: Default::default(), hole: hole.map(|h| pcb::Hole { diameter: h.0, slot: None, plated: true }), net };
        b.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Pad(pad) }.into());
        Ok(json!({"id": id.0}))
    });

cmd!(PLACE_ARC, "pcb.place.arc", "Arc", "Place an arc of track: `centre`, `radius`, and `start` to `end` in degrees counter-clockwise (0 is +x; equal angles give a full circle). On a copper signal layer it can carry a `net`; on silk or mechanical layers it is drawing. Internal planes take no arcs.", edits: true,
    example: json!({"board": 0, "layer": "top_silk", "centre": ["10mm", "10mm"], "radius": "2mm", "start": 0, "end": 180, "width": "0.2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<LayerArg>, centre: P, radius: Len, #[serde(default)] start: f64, #[serde(default)] end: f64, width: Option<Len>, net: Option<String> }
        let a: A = params("pcb.place.arc", v)?;
        if a.radius.0 <= 0 {
            return Err(Error::Refused("an arc needs a radius above zero, e.g. \"radius\": \"2mm\"".into()));
        }
        let arc = Arc::from_angles(a.centre.pt(), a.radius.0, a.start.rem_euclid(360.0), a.end.rem_euclid(360.0));
        let out = super::place_more::put_arc(s, a.board, a.layer, arc, a.width, a.net)?;
        Ok(json!({"id": out["id"].clone(), "from": out["from"].clone(), "to": out["to"].clone()}))
    });

fn options_json(b: &pcb::Board, o: &pcb::BoardOptions) -> Value {
    let font = match &o.text_font {
        pcb::TextFont::Stroke => json!({"font": "stroke"}),
        pcb::TextFont::StrokeAltium => json!({"font": o.text_font.label("stroke")}),
        pcb::TextFont::TrueType { family, bold, italic } => json!({"font": family, "bold": bold, "italic": italic}),
    };
    json!({"origin": [o.origin.x, o.origin.y], "grid": o.grid, "units": o.mm.map(|m| if m { "mm" } else { "mil" }), "text_font": font, "max_violations": o.max_violations.unwrap_or(pcb::DEFAULT_MAX_VIOLATIONS), "hidden_layers": o.hidden_layers.iter().map(|l| super::pour_manage::layer_arg(b, *l)).collect::<Vec<_>>()})
}

cmd!(BOARD_OPTIONS, "pcb.board.options", "Board Options", "Set the board's user origin (coordinates are shown from it; Edit > Origin > Set), its snap `grid`, its display `units` (mm or mil), the `text_font` new text takes (`stroke` or a TrueType family such as `Inter`, with `text_bold` and `text_italic`), and `max_violations`, how many violations pcb.drc lists before it stops (default 500, 0 for all). `hidden_layers` lists the layers the board opens without, such as `[\"mechanical13\"]` (`[]` shows them all). Showing or hiding layers is a view setting: it is saved with the board, but undo leaves it as it is. Give `origin: null` (or Origin > Reset) to go back to the absolute origin. With nothing set it gives the current options.", edits: true,
    example: json!({"board": 0, "origin": ["5mm", "5mm"], "grid": "0.5mm", "units": "mm"}),
    run: |s, v| {
        let reset = v.get("origin").is_some_and(Value::is_null);
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, origin: Option<P>, grid: Option<Len>, units: Option<String>, text_font: Option<String>, text_bold: Option<bool>, text_italic: Option<bool>, max_violations: Option<usize>, hidden_layers: Option<Vec<LayerArg>> }
        let a: A = params("pcb.board.options", v)?;
        let mm = match a.units.as_deref().map(str::to_ascii_lowercase).as_deref() {
            None => None,
            Some("mm" | "metric" | "millimetre" | "millimeter") => Some(true),
            Some("mil" | "mils" | "imperial" | "thou") => Some(false),
            Some(u) => return Err(Error::Refused(format!("units `{u}` is not mm or mil"))),
        };
        if let Some(g) = a.grid
            && !(1_000..=10_000_000).contains(&g.0)
        {
            return Err(Error::Refused("the grid must be between 0.001 mm and 10 mm, e.g. \"grid\": \"0.25mm\" or \"5mil\"".into()));
        }
        let b = board_mut(s, a.board)?;
        let hidden = a.hidden_layers.map(|ls| ls.iter().map(|l| layer(b, l)).collect::<Result<Vec<_>>>()).transpose()?;
        let mut o = b.options.take().unwrap_or_default();
        if reset {
            o.origin = Point::default();
            o.hidden = false;
        } else if let Some(p) = a.origin {
            o.origin = p.pt();
            o.hidden = false;
        }
        if let Some(g) = a.grid {
            o.grid = Some(g.0);
        }
        if mm.is_some() {
            o.mm = mm;
        }
        if let Some(n) = a.max_violations {
            o.max_violations = (n != pcb::DEFAULT_MAX_VIOLATIONS).then_some(n);
        }
        if a.text_font.is_some() || a.text_bold.is_some() || a.text_italic.is_some() {
            o.text_font = super::board::font_arg(&o.text_font, a.text_font.as_deref(), a.text_bold, a.text_italic)?;
        }
        if let Some(h) = hidden {
            o.hidden_layers = h;
        }
        let out = options_json(b, &o);
        b.options = (o != pcb::BoardOptions::default()).then_some(o);
        Ok(out)
    });

/// The outline's corners when it is all straight lines: the start of each edge.
fn corners(b: &pcb::Board) -> Vec<Option<Point>> {
    b.outline.iter().map(|e| match e {
        pcb::Edge::Line { a, .. } => Some(*a),
        pcb::Edge::Arc { .. } => None,
    }).collect()
}

cmd!(OUTLINE_VERTEX, "pcb.outline.vertex", "Edit Board Shape", "Edit one corner of the board outline: move corner `index` (or the corner nearest `at`) `to` a point, `delete` it, or `split` edge `index` with a new corner at `to`. Give `index` or `at` to edit; with neither it lists the corners. Corners next to an arc edge cannot move: redraw that shape with Design > Board Shape.", edits: true,
    example: json!({"board": 0, "index": 1, "to": ["52mm", "2mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, index: Option<usize>, at: Option<P>, to: Option<P>, #[serde(default)] delete: bool, #[serde(default)] split: bool }
        let a: A = params("pcb.outline.vertex", v)?;
        let b = board_mut(s, a.board)?;
        let n = b.outline.len();
        if n == 0 {
            return Err(Error::Refused("the board has no outline yet (Design > Board Shape, or pcb.outline.rect)".into()));
        }
        let list = |b: &pcb::Board| json!(b.outline.iter().map(|e| match e { pcb::Edge::Line { a, .. } => json!([a.x, a.y]), pcb::Edge::Arc { arc } => { let p = arc.start_point(); json!({"arc_from": [p.x, p.y]}) } }).collect::<Vec<_>>());
        let i = match (a.index, a.at) {
            (Some(i), _) if i < n => i,
            (Some(i), _) => return Err(Error::Refused(format!("the outline has corners 0 to {}, not {i}", n - 1))),
            (None, Some(p)) => {
                let p = p.pt();
                corners(b).iter().enumerate().filter_map(|(i, c)| c.map(|c| (i, c.distance(p)))).min_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0).ok_or_else(|| Error::Refused("the outline is all arcs; redraw it with Design > Board Shape".into()))?
            }
            (None, None) if a.to.is_some() || a.delete || a.split => return Err(Error::Refused("say which corner: give its `index`, or `at` a point near it (pcb.outline.vertex with only `board` lists the corners)".into())),
            (None, None) => return Ok(json!({"corners": list(b)})),
        };
        let line = |i: usize| matches!(b.outline[i], pcb::Edge::Line { .. });
        let change = match a.to {
            _ if !a.split && !(line(i) && line((i + n - 1) % n)) => return Err(Error::Refused(format!("corner {i} joins an arc edge; only corners between straight edges can be edited (redraw the shape with Design > Board Shape)"))),
            _ if a.split && !line(i) => return Err(Error::Refused(format!("edge {i} is an arc; only straight edges can be split"))),
            Some(to) if a.split => Change::Split { edge: i, to: to.pt() },
            None if a.split => return Err(Error::Refused("split needs `to`: where the new corner goes".into())),
            _ if a.delete => Change::Delete { corner: i },
            Some(to) => Change::Move { corner: i, to: to.pt() },
            None => return Err(Error::Refused("give `to` (where the corner goes), `delete: true` or `split: true`".into())),
        };
        // Arcs keep their place in the list: only straight edges come and go.
        let mut edges = b.outline.clone();
        match change {
            Change::Split { .. } => edges.insert(i + 1, edges[i].clone()),
            Change::Delete { .. } => { edges.remove(i); }
            _ => {}
        }
        let starts: Vec<Point> = b.outline.iter().map(|e| match e { pcb::Edge::Line { a, .. } => *a, pcb::Edge::Arc { arc } => arc.start_point() }).collect();
        let ring = reshape(&starts, change).and_then(|r| r.uncrossed(&|k| matches!(edges[k], pcb::Edge::Arc { .. }))).map_err(Error::Refused)?.ring;
        for k in 0..ring.len() {
            let next = (k + 1) % ring.len();
            let to_arc = matches!(edges[next], pcb::Edge::Arc { .. });
            if let pcb::Edge::Line { a, b } = &mut edges[k] {
                *a = ring[k];
                // An arc's end is where its line said, to the nanometre.
                *b = if to_arc { *b } else { ring[next] };
            }
        }
        b.outline = edges;
        Ok(json!({"corners": list(b)}))
    });

fn pair_list(b: &pcb::Board) -> Value {
    let named = coppercraft_route::pairs(b);
    json!(named.iter().map(|p| {
        let defined = b.pairs.iter().any(|d| d.name == p.name);
        json!({"name": p.name, "positive": b.net_name(p.pos), "negative": b.net_name(p.neg), "defined": defined})
    }).collect::<Vec<_>>())
}

cmd!(PAIR_SET, "pcb.diff_pair.set", "Differential Pairs Editor", "Define a differential pair: `name` with its `positive` and `negative` nets (USB D+ and D-). `auto: true` adds every pair the net names give (D+/D-, USB_P/USB_N, DP/DN). With neither it lists the pairs; `defined` is false for pairs known only from net names.", edits: true,
    example: json!({"board": 0, "name": "USB", "positive": "USB_P", "negative": "USB_N"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: Option<String>, positive: Option<String>, negative: Option<String>, #[serde(default)] auto: bool }
        let a: A = params("pcb.diff_pair.set", v)?;
        let b = board_mut(s, a.board)?;
        let mut added = vec![];
        if a.auto {
            for p in coppercraft_route::pairs(b) {
                if !b.pairs.iter().any(|d| d.name == p.name) {
                    let (pos, neg) = (b.net_name(p.pos).unwrap_or_default().to_string(), b.net_name(p.neg).unwrap_or_default().to_string());
                    b.pairs.push(pcb::DiffPair { name: p.name.clone(), positive: pos, negative: neg });
                    added.push(p.name);
                }
            }
        }
        match (a.positive, a.negative) {
            (Some(p), Some(n)) => {
                let (pi, ni) = (net_named(b, &p)?, net_named(b, &n)?);
                if pi == ni {
                    return Err(Error::Refused(format!("a pair needs two different nets, not {p} twice")));
                }
                let (p, n) = (b.net_name(pi).unwrap_or_default().to_string(), b.net_name(ni).unwrap_or_default().to_string());
                let name = a.name.map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).unwrap_or_else(|| p.trim_end_matches(['+', '-', 'P', '_']).to_string());
                if let Some(o) = b.pairs.iter().find(|d| !d.name.eq_ignore_ascii_case(&name) && [&d.positive, &d.negative].iter().any(|x| **x == p || **x == n)) {
                    return Err(Error::Refused(format!("{} is already in pair {}: delete that pair first (pcb.diff_pair.delete)", if o.positive == p || o.negative == p { &p } else { &n }, o.name)));
                }
                match b.pairs.iter_mut().find(|d| d.name.eq_ignore_ascii_case(&name)) {
                    Some(d) => (d.positive, d.negative) = (p, n),
                    None => b.pairs.push(pcb::DiffPair { name: name.clone(), positive: p, negative: n }),
                }
                b.schematic_constraints.pairs.retain(|p| !p.name.eq_ignore_ascii_case(&name));
                added.push(name);
            }
            (None, None) => {}
            _ => return Err(Error::Refused("give both `positive` and `negative` nets, e.g. \"positive\": \"USB_P\", \"negative\": \"USB_N\"".into())),
        }
        Ok(json!({"added": added, "pairs": pair_list(b)}))
    });

cmd!(PAIR_DELETE, "pcb.diff_pair.delete", "Delete Differential Pair", "Remove a pair from the Differential Pairs Editor. A pair whose nets are named like one (D+/D-) is still found from the names.", edits: true,
    example: json!({"board": 0, "name": "USB"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: String }
        let a: A = params("pcb.diff_pair.delete", v)?;
        let b = board_mut(s, a.board)?;
        let Some(i) = b.pairs.iter().position(|d| d.name.eq_ignore_ascii_case(&a.name)) else {
            let have: Vec<&str> = b.pairs.iter().map(|d| d.name.as_str()).collect();
            return Err(Error::Refused(format!("no pair {} in the editor; it has {}", a.name, if have.is_empty() { "none".into() } else { have.join(", ") })));
        };
        let pair = b.pairs.remove(i);
        b.schematic_constraints.pairs.retain(|p| p.name != pair.name);
        Ok(json!({"pairs": pair_list(b)}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::pcb;
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["50mm", "30mm"]})).unwrap();
        s
    }

    #[test]
    fn select_all_net_and_unroute_by_net_connection_and_all() {
        let mut s = board();
        s.run("pcb.place.pad", json!({"board": 0, "at": ["5mm", "5mm"], "hole": "0.8mm", "net": "A"})).unwrap();
        s.run("pcb.place.pad", json!({"board": 0, "at": ["20mm", "5mm"], "hole": "0.8mm", "net": "A"})).unwrap();
        // Two tracks pad to pad through a via, and a separate track of the same net beyond.
        let t = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "5mm"], ["12mm", "5mm"]], "width": "0.25mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": ["12mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["12mm", "5mm"], ["20mm", "5mm"]], "width": "0.25mm", "net": "A"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "5mm"], ["30mm", "5mm"]], "width": "0.25mm", "net": "A"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "20mm"], ["30mm", "20mm"]], "width": "0.25mm", "net": "B"})).unwrap();
        let all = s.run("pcb.select.all", json!({"board": 0})).unwrap();
        assert_eq!(all["selected"], 7);
        assert_eq!(s.run("pcb.select.all", json!({"board": 0, "layer": "bottom"})).unwrap()["selected"], 2, "the bottom track and the via");
        assert_eq!(s.run("pcb.select.net", json!({"board": 0, "net": "a"})).unwrap()["selected"], 6);
        assert!(s.run("pcb.select.net", json!({"board": 0, "net": "Q"})).unwrap_err().to_string().contains("no net Q"));
        // The connection through the first track stops at the pads: 2 tracks and the via.
        assert_eq!(s.run("pcb.route.unroute", json!({"board": 0, "item": t})).unwrap()["removed"], 3);
        assert_eq!(s.run("pcb.route.unroute", json!({"board": 0, "net": "A"})).unwrap()["removed"], 1);
        assert_eq!(s.run("pcb.route.unroute", json!({"board": 0})).unwrap()["removed"], 1);
        assert_eq!(s.project.boards[0].items.len(), 2, "the pads stay");
        assert!(s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1mm", "1mm"], "hole": "1.2mm"})).unwrap_err().to_string().contains("smaller than the pad"));
    }

    #[test]
    fn unroute_leaves_locked_copper_and_says_how_many() {
        let mut s = board();
        let ids: Vec<u64> = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"]], "width": "0.25mm", "net": "A"})).unwrap()["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        s.run("pcb.lock", json!({"items": [json!({"in": "board", "board": 0, "id": ids[0]})]})).unwrap();
        let r = s.run("pcb.route.unroute", json!({"board": 0, "net": "A"})).unwrap();
        assert_eq!((r["removed"].as_u64(), r["left_locked"].as_u64()), (Some(1), Some(1)), "{r}");
        assert!(r["message"].as_str().is_some_and(|m| m.contains("1 locked")), "{r}");
        let left: Vec<u64> = s.project.boards[0].items.iter().map(|i| i.id.0).collect();
        assert!(left.contains(&ids[0]) && !left.contains(&ids[1]), "{left:?}");
    }

    #[test]
    fn outline_vertex_needs_a_corner_to_change() {
        let mut s = board();
        let listed = s.run("pcb.outline.vertex", json!({"board": 0})).unwrap();
        assert_eq!(listed["corners"].as_array().unwrap().len(), 4);
        for bad in [json!({"board": 0, "delete": true}), json!({"board": 0, "split": true, "to": ["1mm", "1mm"]}), json!({"board": 0, "to": ["1mm", "1mm"]})] {
            let e = s.run("pcb.outline.vertex", bad).unwrap_err().to_string();
            assert!(e.contains("say which corner"), "{e}");
            assert_eq!(s.project.boards[0].outline.len(), 4);
        }
    }

    fn hidden(s: &Session) -> Vec<pcb::Layer> {
        s.project.boards[0].options.as_ref().map_or_else(Vec::new, |o| o.hidden_layers.clone())
    }

    fn show(s: &mut Session, hidden: serde_json::Value) {
        s.run("pcb.board.options", json!({"board": 0, "hidden_layers": hidden})).unwrap();
    }

    #[test]
    fn showing_a_layer_is_no_undo_step_and_undo_leaves_it() {
        use pcb::Layer::{MultiLayer, TopPaste};
        let mut s = board();
        show(&mut s, json!(["multi_layer"]));
        s.run("pcb.board.add", json!({"name": "C"})).unwrap();
        let (title, steps) = (s.can_undo().map(String::from), s.edits);
        s.dirty = false;
        show(&mut s, json!(["top_paste"]));
        assert_eq!((hidden(&s), s.can_undo().map(String::from)), (vec![TopPaste], title), "a view change is no step");
        assert!(s.dirty && s.edits > steps, "but it is saved and seen");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!((s.project.boards.len(), hidden(&s)), (1, vec![TopPaste]));
        show(&mut s, json!(["multi_layer"]));
        s.run("edit.redo", json!({})).unwrap();
        assert_eq!((s.project.boards.len(), hidden(&s)), (2, vec![MultiLayer]), "nor does it end what can be redone");
    }

    #[test]
    fn undo_of_a_step_that_also_set_layers_keeps_the_layers() {
        let mut s = board();
        s.run("pcb.board.options", json!({"board": 0, "grid": "5mil", "hidden_layers": ["top_paste"]})).unwrap();
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.run("pcb.board.options", json!({"board": 0})).unwrap()["grid"], board().run("pcb.board.options", json!({"board": 0})).unwrap()["grid"]);
        assert_eq!(hidden(&s), [pcb::Layer::TopPaste]);
    }

    #[test]
    fn hidden_layers_follow_the_stack_through_undo_and_redo() {
        use pcb::Layer::Copper;
        let mut s = board();
        show(&mut s, json!(["bottom"]));
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        assert_eq!(hidden(&s), [Copper(3)]);
        // An inner layer, which only the 4-layer board has.
        show(&mut s, json!([2, "bottom"]));
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(hidden(&s), [Copper(1)], "the bottom stays hidden as the bottom");
        show(&mut s, json!([]));
        s.run("edit.redo", json!({})).unwrap();
        assert_eq!(hidden(&s), [Copper(2)], "a layer redo adds back is as it was then, and the rest as now");
    }

    #[test]
    fn arcs_options_shape_and_pairs() {
        let mut s = board();
        let r = s.run("pcb.place.arc", json!({"board": 0, "layer": "top_silk", "centre": ["10mm", "10mm"], "radius": "2mm", "start": 0, "end": 90, "width": "0.2mm"})).unwrap();
        assert_eq!(r["from"], json!([12_000_000, 10_000_000]));
        assert!(matches!(s.project.boards[0].items.last().unwrap().kind, pcb::Kind::Arc { layer: pcb::Layer::TopOverlay, .. }));
        let o = s.run("pcb.board.options", json!({"board": 0, "origin": ["5mm", "5mm"], "grid": "5mil", "units": "mil"})).unwrap();
        assert_eq!((o["grid"].as_i64(), o["units"].as_str()), (Some(127_000), Some("mil")));
        s.run("pcb.board.options", json!({"board": 0, "origin": null})).unwrap();
        assert_eq!(s.project.boards[0].options.as_ref().unwrap().origin, coppercraft_model::geom::Point::default());
        let o = s.run("pcb.board.options", json!({"hidden_layers": ["mechanical13", "Bottom Overlay", 1]})).unwrap();
        assert_eq!(o["hidden_layers"], json!(["mechanical13", "BottomOverlay", "bottom"]));
        assert_eq!(s.run("pcb.board.options", json!({"hidden_layers": o["hidden_layers"]})).unwrap(), o, "what it gives can be given back");
        assert!(s.run("pcb.board.options", json!({"hidden_layers": ["mech99"]})).is_err());
        assert_eq!(s.run("pcb.board.options", json!({"hidden_layers": []})).unwrap()["hidden_layers"], json!([]));
        // Corners: move, split, delete; a crossing is refused.
        s.run("pcb.outline.vertex", json!({"board": 0, "at": ["49mm", "29mm"], "to": ["55mm", "35mm"]})).unwrap();
        assert_eq!(s.run("pcb.outline.vertex", json!({"board": 0, "index": 0, "split": true, "to": ["25mm", "-3mm"]})).unwrap()["corners"].as_array().unwrap().len(), 5);
        assert!(s.run("pcb.outline.vertex", json!({"board": 0, "index": 1, "to": ["25mm", "40mm"]})).unwrap_err().to_string().contains("cross"));
        s.run("pcb.outline.vertex", json!({"board": 0, "index": 1, "delete": true})).unwrap();
        assert_eq!(s.project.boards[0].outline.len(), 4);
        // Pairs from names, then one by hand; the router sees both.
        for n in ["USB_P", "USB_N", "CLK_A", "CLK_B"] {
            s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm", "net": n})).unwrap();
        }
        assert_eq!(s.run("pcb.diff_pair.set", json!({"board": 0, "auto": true})).unwrap()["added"], json!(["USB"]));
        s.run("pcb.diff_pair.set", json!({"board": 0, "name": "CLK", "positive": "CLK_A", "negative": "CLK_B"})).unwrap();
        assert!(s.run("pcb.diff_pair.set", json!({"board": 0, "name": "X", "positive": "CLK_A", "negative": "USB_N"})).unwrap_err().to_string().contains("already in pair"));
        assert_eq!(coppercraft_route::pairs(&s.project.boards[0]).len(), 2);
        // Pairs and options go through a save and open.
        let dir = std::env::temp_dir().join(format!("coppercraft-board-edit-{}", std::process::id()));
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        let back = coppercraft_model::file::open(&dir.join("t.ccprj")).unwrap();
        assert_eq!((back.boards[0].pairs.len(), back.boards[0].options.as_ref().and_then(|o| o.grid)), (2, Some(127_000)));
        let _ = std::fs::remove_dir_all(&dir);
        s.run("pcb.diff_pair.delete", json!({"board": 0, "name": "clk"})).unwrap();
        assert_eq!(s.project.boards[0].pairs.len(), 1);
    }

    #[test]
    fn a_zero_hole_is_surface_mount_and_a_negative_hole_is_refused() {
        let mut s = board();
        let pad = |s: &Session, id: u64| match &s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
            pcb::Kind::Pad(p) => p.clone(),
            _ => panic!("not a pad"),
        };
        let id = s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["1mm", "1mm"], "hole": 0, "layer": "top"})).unwrap()["id"].as_u64().unwrap();
        let p = pad(&s, id);
        assert_eq!(p.layer, pcb::Layer::Copper(0));
        assert!(p.hole.is_none());
        let before = s.project.boards[0].items.len();
        let e = s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["1mm", "1mm"], "hole": "-0.25mm", "layer": "top"})).unwrap_err().to_string();
        assert!(e.contains("hole") && e.contains("above zero"), "{e}");
        assert_eq!(s.project.boards[0].items.len(), before);
        let id = s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["1mm", "1mm"], "hole": "0.5mm", "layer": "top"})).unwrap()["id"].as_u64().unwrap();
        let p = pad(&s, id);
        assert_eq!(p.layer, pcb::Layer::MultiLayer);
        assert_eq!(p.hole.as_ref().map(|h| h.diameter), Some(500_000));
    }
}
