//! More of Edit > Select and Deselect on the board: Lasso Select, All on Layer, Free Objects,
//! All Locked, Physical Connection, Component Connections and Component Nets. As in select.rs,
//! Select adds to the selection, Deselect takes from it, and `replace: true` starts afresh.

use super::board::{LayerArg, layer};
use super::{P, edit2::extent};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Coord, Point, Rect, distance_to_segment, pt, ring_contains, segment_distance};
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use std::ops::RangeInclusive;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&LASSO, &SEL_LAYER, &DESEL_LAYER, &SEL_FREE, &DESEL_FREE, &SEL_LOCKED, &DESEL_LOCKED, &SEL_PHYSICAL, &SEL_COMP_CONN, &SEL_COMP_NETS]
}

#[derive(Deserialize)]
struct A {
    board: Option<usize>,
    layer: Option<LayerArg>,
    points: Option<Vec<P>>,
    item: Option<Sel>,
    at: Option<P>,
    designators: Option<Vec<String>>,
    scope: Option<ConnectionScope>,
    #[serde(default)]
    replace: bool,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum ConnectionScope {
    Layer,
    Vias,
    All,
}

#[derive(Clone, Copy)]
enum How {
    Lasso,
    Layer,
    Free,
    Locked,
    Physical,
    CompConn,
    CompNets,
}

fn board_of(s: &Session, a: &A) -> Result<usize> {
    let i = a.board.or_else(|| s.selection.iter().find_map(|x| if let Sel::Board { board, .. } = x { Some(*board) } else { None })).unwrap_or(0);
    if i < s.project.boards.len() { Ok(i) } else { Err(Error::Refused(format!("no board {i} (the project has {})", s.project.boards.len()))) }
}

/// The copper layers an object is on: `None` for every copper layer (vias, through-hole pads).
pub(super) fn item_layer(k: &pcb::Kind) -> Option<pcb::Layer> {
    match k {
        pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } | pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => Some(*layer),
        pcb::Kind::Pad(p) => Some(p.layer),
        pcb::Kind::Text(t) => Some(t.layer),
        pcb::Kind::Pour(p) => Some(p.layer),
        pcb::Kind::Dimension(d) => Some(d.layer),
        pcb::Kind::Via(_) => None,
    }
}

/// Copper that carries a connection: segments (an arc in short pieces) and a half width, or a
/// pad's box. `layer` None means every copper layer.
pub(super) struct Piece {
    pub(super) sel: Option<Sel>,
    pub(super) layer: Option<pcb::Layer>,
    pub(super) segs: Vec<(Point, Point)>,
    pub(super) half: Coord,
    pub(super) pad: Option<Rect>,
}

impl Piece {
    pub(super) fn shares_layer(&self, o: &Piece) -> bool {
        let multi = |l: Option<pcb::Layer>| l.is_none_or(|l| l == pcb::Layer::MultiLayer);
        multi(self.layer) || multi(o.layer) || self.layer == o.layer
    }

    pub(super) fn touches(&self, o: &Piece) -> bool {
        if !self.shares_layer(o) {
            return false;
        }
        self.touches_geometry(o)
    }

    fn touches_geometry(&self, o: &Piece) -> bool {
        match (self.pad, o.pad) {
            (Some(_), Some(_)) => false,
            (Some(r), None) => seg_hits_rect(&o.segs, r.inflate(o.half)),
            (None, Some(r)) => seg_hits_rect(&self.segs, r.inflate(self.half)),
            (None, None) => self.segs.iter().any(|&(a, b)| o.segs.iter().any(|&(c, d)| segment_distance(a, b, c, d) <= (self.half + o.half) as f64)),
        }
    }
}

fn seg_hits_rect(segs: &[(Point, Point)], r: Rect) -> bool {
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    segs.iter().any(|&(a, b)| r.contains(a) || r.contains(b) || (0..4).any(|i| segment_distance(a, b, c[i], c[(i + 1) % 4]) == 0.0))
}

fn arc_segs(arc: &coppercraft_model::geom::Arc) -> Vec<(Point, Point)> {
    arc.flatten(2_000).windows(2).map(|p| (p[0], p[1])).collect()
}

fn world_rect(pl: &coppercraft_model::geom::Placement, r: Rect) -> Rect {
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].into_iter().map(|p| pl.apply(p)).collect()
}

fn routing_piece(i: &pcb::Item, board: usize) -> Option<Piece> {
    let sel = Some(Sel::Board { board, id: i.id.0 });
    let (layer, segs, half) = match &i.kind {
        pcb::Kind::Track { layer, a, b, width } => (Some(*layer), vec![(*a, *b)], width / 2),
        pcb::Kind::Arc { layer, arc, width } => (Some(*layer), arc_segs(arc), width / 2),
        pcb::Kind::Via(v) => (None, vec![(v.at, v.at)], v.diameter / 2),
        _ => return None,
    };
    Some(Piece { sel, layer, segs, half, pad: None })
}

/// Board routing (tracks, arcs, vias) and every pad, on board and in parts. Pads carry the
/// designator of their part (empty for free pads).
pub(super) fn pieces(b: &pcb::Board, board: usize) -> Vec<(Piece, String)> {
    let mut out = vec![];
    for i in &b.items {
        let piece = match &i.kind {
            pcb::Kind::Pad(p) => Piece { sel: Some(Sel::Board { board, id: i.id.0 }), layer: Some(p.layer), segs: vec![], half: 0, pad: Some(coppercraft_parts::tidy::pad_rect(p)) },
            _ => match routing_piece(i, board) {
                Some(piece) => piece,
                None => continue,
            },
        };
        out.push((piece, String::new()));
    }
    for c in &b.components {
        for i in &c.footprint.items {
            if let pcb::Kind::Pad(p) = &i.kind {
                let layer = c.board_layer(p.layer, b.stack.copper_count());
                out.push((Piece { sel: None, layer: Some(layer), segs: vec![], half: 0, pad: Some(world_rect(&c.placement.xf(), coppercraft_parts::tidy::pad_rect(p))) }, c.designator.clone()));
            }
        }
    }
    out
}

/// The routing reached from the seeds through touching tracks, arcs and vias. Pads end a run:
/// it does not carry on through a pad to the copper beyond it.
fn flood(ps: &[(Piece, String)], seeds: &[usize]) -> Vec<Sel> {
    reached(ps.len(), seeds, |i, j| ps[j].0.pad.is_none() && ps[i].0.touches(&ps[j].0))
        .into_iter().filter_map(|i| (ps[i].0.pad.is_none()).then_some(ps[i].0.sel).flatten()).collect()
}

fn reached(len: usize, seeds: &[usize], connected: impl Fn(usize, usize) -> bool) -> Vec<usize> {
    let mut seen = vec![false; len];
    let mut todo = seeds.to_vec();
    for &i in seeds {
        seen[i] = true;
    }
    while let Some(i) = todo.pop() {
        for (j, visited) in seen.iter_mut().enumerate() {
            if !*visited && connected(i, j) {
                *visited = true;
                todo.push(j);
            }
        }
    }
    seen.into_iter().enumerate().filter_map(|(i, found)| found.then_some(i)).collect()
}

struct ScopedPiece {
    piece: Piece,
    span: RangeInclusive<usize>,
}

fn scoped_connection(s: &Session, a: &A, board: usize, scope: ConnectionScope, id: &str) -> Result<Vec<Sel>> {
    let b = &s.project.boards[board];
    let sel = a.item.or_else(|| s.selection.first().copied());
    let seed = b.items.iter().find(|i| sel == Some(Sel::Board { board, id: i.id.0 }));
    let error = || Error::Refused(format!("{id}: select a copper track, arc or via, or give it as item"));
    let seed = seed.ok_or_else(error)?;

    let mut layers: Vec<_> = b.stack.layers.iter().filter_map(|l| l.layer.filter(|x| matches!(l.kind, pcb::StackKind::Signal | pcb::StackKind::Plane) && x.is_copper())).collect();
    if layers.is_empty() {
        layers.extend([pcb::Layer::Copper(0), pcb::Layer::Copper(1)]);
    }
    let position = |layer| layers.iter().position(|&l| l == layer).or(match layer {
        pcb::Layer::Copper(index) if (index as usize) < layers.len() => Some(index as usize),
        _ => None,
    });
    let ps: Vec<_> = b.items.iter().filter(|i| i.net == seed.net).filter_map(|i| {
        let piece = routing_piece(i, board)?;
        let span = match &i.kind {
            pcb::Kind::Via(v) => {
                let (from, to) = (position(v.from)?, position(v.to)?);
                from.min(to)..=from.max(to)
            }
            _ => {
                let at = position(piece.layer?)?;
                at..=at
            }
        };
        Some(ScopedPiece { piece, span })
    }).collect();
    let start = ps.iter().position(|p| p.piece.sel == sel).ok_or_else(error)?;

    let selected = if scope == ConnectionScope::All {
        reached(ps.len(), &[start], |i, j| {
            let (a, b) = (&ps[i], &ps[j]);
            a.span.start() <= b.span.end() && b.span.start() <= a.span.end() && a.piece.touches_geometry(&b.piece)
        })
    } else {
        let active = a.layer.as_ref().map(|arg| layer(b, arg)).transpose()?.and_then(position);
        let seed = &ps[start];
        let on = active.filter(|l| seed.piece.layer.is_none() && seed.span.contains(l)).unwrap_or(*seed.span.start());
        let tracks = reached(ps.len(), &[start], |i, j| {
            let (a, b) = (&ps[i], &ps[j]);
            b.piece.layer.is_some() && b.span.contains(&on) && a.piece.touches_geometry(&b.piece)
        });
        if scope == ConnectionScope::Vias {
            let mut vias: Vec<_> = ps.iter().enumerate().filter_map(|(i, p)| {
                (p.piece.layer.is_none() && p.span.contains(&on)
                    && tracks.iter().any(|&j| ps[j].piece.touches_geometry(&p.piece))).then_some(i)
            }).collect();
            vias.extend(tracks.into_iter().filter(|&i| ps[i].piece.layer.is_some()));
            vias
        } else {
            tracks.into_iter().filter(|&i| ps[i].piece.layer.is_some()).collect()
        }
    };
    Ok(selected.into_iter().filter_map(|i| ps[i].piece.sel).collect())
}

fn parts(s: &Session, a: &A, b: &pcb::Board, board: usize, id: &str) -> Result<Vec<usize>> {
    let out: Vec<usize> = match &a.designators {
        Some(ds) => ds.iter().map(|d| b.components.iter().position(|c| c.designator.eq_ignore_ascii_case(d)).ok_or_else(|| Error::Refused(format!("no component {d} on the board")))).collect::<Result<_>>()?,
        None => b.components.iter().enumerate().filter(|(_, c)| s.selection.contains(&Sel::Board { board, id: c.id.0 })).map(|(n, _)| n).collect(),
    };
    if out.is_empty() {
        return Err(Error::Refused(format!("{id}: select one or more components first, or give `designators`")));
    }
    Ok(out)
}

fn hits(s: &Session, a: &A, board: usize, how: How, id: &str) -> Result<Vec<Sel>> {
    let b = &s.project.boards[board];
    let all = || b.components.iter().map(|c| c.id).chain(b.items.iter().map(|i| i.id)).chain(b.arrays.iter().map(|a| a.id)).map(|i| Sel::Board { board, id: i.0 });
    Ok(match how {
        How::Lasso => {
            let ring: Vec<Point> = a.points.as_deref().unwrap_or_default().iter().map(|p| p.pt()).collect();
            if ring.len() < 3 {
                return Err(Error::Refused(format!("{id}: give `points`, at least three corners of the lasso")));
            }
            let inside = |r: Rect| [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].into_iter().all(|q| ring_contains(&ring, q));
            let mut out = vec![];
            for sel in all() {
                let Sel::Board { id: oid, .. } = sel else { continue };
                let ok = match b.items.iter().find(|i| i.id == Id(oid)).map(|i| &i.kind) {
                    Some(pcb::Kind::Track { a, b, .. }) => ring_contains(&ring, *a) && ring_contains(&ring, *b),
                    _ => extent(s, sel).is_some_and(inside),
                };
                if ok {
                    out.push(sel);
                }
            }
            out
        }
        How::Layer => {
            let l = layer(b, a.layer.as_ref().ok_or_else(|| Error::Refused(format!("{id}: give the `layer`, for example \"top\" or \"top_silk\"")))?)?;
            let last = pcb::Layer::Copper(b.stack.copper_count().max(2).saturating_sub(1) as u8);
            let side = |c: &pcb::Component| if c.bottom() { last } else { pcb::Layer::Copper(0) };
            let mut out: Vec<Sel> = b.components.iter().filter(|c| side(c) == l).map(|c| Sel::Board { board, id: c.id.0 }).collect();
            out.extend(b.items.iter().filter(|i| item_layer(&i.kind).map_or(l.is_copper(), |x| x == l || (x == pcb::Layer::MultiLayer && l.is_copper()))).map(|i| Sel::Board { board, id: i.id.0 }));
            out
        }
        How::Free => b.items.iter().map(|i| Sel::Board { board, id: i.id.0 }).collect(),
        How::Locked => {
            let locked = b.locked_ids();
            b.components.iter().filter(|c| c.locked).map(|c| Sel::Board { board, id: c.id.0 }).chain(b.items.iter().filter(|i| locked.contains(&i.id)).map(|i| Sel::Board { board, id: i.id.0 })).collect()
        }
        How::Physical => {
            if let Some(scope) = a.scope {
                return scoped_connection(s, a, board, scope, id);
            }
            let ps = pieces(b, board);
            let seed = match (a.item, a.at) {
                (Some(sel), _) => ps.iter().position(|(p, _)| p.sel == Some(sel) && p.pad.is_none()),
                (None, Some(q)) => {
                    let q = q.pt();
                    ps.iter().position(|(p, _)| p.pad.is_none() && p.segs.iter().any(|&(x, y)| distance_to_segment(q, x, y) <= p.half.max(250_000) as f64))
                }
                (None, None) => s.selection.iter().find_map(|sel| ps.iter().position(|(p, _)| p.sel == Some(*sel) && p.pad.is_none())),
            };
            let seed = seed.ok_or_else(|| Error::Refused(format!("{id}: pick a track, arc or via (`item` or `at`), or select one first")))?;
            flood(&ps, &[seed])
        }
        How::CompConn => {
            let ps = pieces(b, board);
            let names: Vec<&str> = parts(s, a, b, board, id)?.into_iter().map(|n| b.components[n].designator.as_str()).collect();
            let mut out = vec![];
            for (p, d) in &ps {
                if p.pad.is_some() && names.contains(&d.as_str()) {
                    let seeds: Vec<usize> = (0..ps.len()).filter(|&j| ps[j].0.pad.is_none() && p.touches(&ps[j].0)).collect();
                    for sel in flood(&ps, &seeds) {
                        if !out.contains(&sel) {
                            out.push(sel);
                        }
                    }
                }
            }
            out
        }
        How::CompNets => {
            let comps = parts(s, a, b, board, id)?;
            let mut nets: Vec<pcb::NetId> = vec![];
            for &n in &comps {
                for i in &b.components[n].footprint.items {
                    if let pcb::Kind::Pad(p) = &i.kind
                        && let Some(net) = i.net.or(p.net)
                        && !nets.contains(&net)
                    {
                        nets.push(net);
                    }
                }
            }
            let net_of = |i: &pcb::Item| match &i.kind {
                pcb::Kind::Pad(p) => i.net.or(p.net),
                _ => i.net,
            };
            b.items.iter().filter(|i| net_of(i).is_some_and(|n| nets.contains(&n))).map(|i| Sel::Board { board, id: i.id.0 }).collect()
        }
    })
}

fn run(s: &mut Session, v: Value, id: &str, how: How, add: bool) -> Result<Value> {
    let a: A = params(id, v)?;
    let board = board_of(s, &a)?;
    let hit = hits(s, &a, board, how, id)?;
    if a.replace {
        s.selection.clear();
    }
    let before = s.selection.len();
    if add {
        for sel in &hit {
            if !s.selection.contains(sel) {
                s.selection.push(*sel);
            }
        }
    } else {
        s.selection.retain(|x| !hit.contains(x));
    }
    Ok(json!({"matched": hit.len(), "selected": s.selection.len(), "changed": s.selection.len().abs_diff(before), "items": hit}))
}

cmd!(LASSO, "edit.select.lasso_select", "Lasso Select", "Select every object of `board` (or of schematic `sheet`) that lies wholly inside the shape drawn through `points` (three or more corners).", edits: false, effect: Selects,
    example: json!({"board": 0, "points": [["0mm", "0mm"], ["20mm", "0mm"], ["10mm", "15mm"]]}),
    run: |s, v| if v.get("sheet").is_some() { super::select::lasso(s, v) } else { run(s, v, "edit.select.lasso_select", How::Lasso, true) });
cmd!(SEL_LAYER, "edit.select.all_on_layer", "Select All on Layer", "Select every object on `layer`: tracks, pads, text and pours on it, vias and through-hole pads for a copper layer, and the parts placed on that side for top or bottom copper.", edits: false, effect: Selects,
    example: json!({"board": 0, "layer": "top"}),
    run: |s, v| run(s, v, "edit.select.all_on_layer", How::Layer, true));
cmd!(DESEL_LAYER, "edit.deselect.all_on_layer", "Deselect All on Layer", "Take every object on `layer` out of the selection.", edits: false, effect: Selects,
    example: json!({"board": 0, "layer": "top"}),
    run: |s, v| run(s, v, "edit.deselect.all_on_layer", How::Layer, false));
cmd!(SEL_FREE, "edit.select.free_objects", "Select Free Objects", "Select every board object that is not part of a component: tracks, vias, free pads, text, fills and pours.", edits: false, effect: Selects,
    example: json!({"board": 0}),
    run: |s, v| run(s, v, "edit.select.free_objects", How::Free, true));
cmd!(DESEL_FREE, "edit.deselect.free_objects", "Deselect Free Objects", "Take every object that is not part of a component out of the selection, leaving the parts.", edits: false, effect: Selects,
    example: json!({"board": 0}),
    run: |s, v| run(s, v, "edit.deselect.free_objects", How::Free, false));
cmd!(SEL_LOCKED, "edit.select.all_locked", "Select All Locked", "Select every locked component or board object (pcb.lock).", edits: false, effect: Selects,
    example: json!({"board": 0}),
    run: |s, v| run(s, v, "edit.select.all_locked", How::Locked, true));
cmd!(DESEL_LOCKED, "edit.deselect.all_locked", "Deselect All Locked", "Take every locked component or board object out of the selection, so a move or align leaves them alone.", edits: false, effect: Selects,
    example: json!({"board": 0}),
    run: |s, v| run(s, v, "edit.deselect.all_locked", How::Locked, false));
cmd!(SEL_PHYSICAL, "edit.select.physical_connection", "Select Physical Connection", "Select the run of tracks, arcs and vias that touch the picked one (`item`, a point `at`, or the selected track), up to the pads at its ends. Optional `scope: layer | vias | all` limits the run to same-net routing on the picked layer, adds its touching vias, or follows the same-net run across layers. For a via seed, `layer` chooses its starting layer.", edits: false, effect: Selects,
    example: json!({"board": 0, "at": ["10mm", "5mm"]}),
    run: |s, v| run(s, v, "edit.select.physical_connection", How::Physical, true));
cmd!(SEL_COMP_CONN, "edit.select.component_connections", "Select Component Connections", "Select the tracks, arcs and vias that run out from the pads of the selected parts (or `designators`), each up to the pad at its far end.", edits: false, effect: Selects,
    example: json!({"board": 0, "designators": ["U1"]}),
    run: |s, v| run(s, v, "edit.select.component_connections", How::CompConn, true));
cmd!(SEL_COMP_NETS, "edit.select.component_nets", "Select Component Nets", "Select every track, arc, via, free pad and pour on the nets of the selected parts (or `designators`).", edits: false, effect: Selects,
    example: json!({"board": 0, "designators": ["U1"]}),
    run: |s, v| run(s, v, "edit.select.component_nets", How::CompNets, true));

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use serde_json::json;

    fn ids(v: &serde_json::Value) -> Vec<u64> {
        v["items"].as_array().unwrap().iter().map(|x| x["id"].as_u64().unwrap()).collect()
    }

    /// Two tracks joined end to end, and a third apart.
    fn board() -> (Session, Vec<u64>) {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "5mm"], ["15mm", "5mm"], ["15mm", "15mm"]], "width": "0.25mm"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["30mm", "30mm"], ["40mm", "30mm"]], "width": "0.25mm"})).unwrap();
        let t = s.project.boards[0].items.iter().map(|i| i.id.0).collect();
        (s, t)
    }

    #[test]
    fn scoped_connection_uses_actual_via_span() {
        use coppercraft_model::pcb::{Kind, Layer, StackKind, StackLayer};
        let (mut s, _) = board();
        let b = &mut s.project.boards[0];
        b.stack.layers = (0..4).map(|n| StackLayer {
            layer: Some(Layer::Copper(n)), kind: StackKind::Signal, name: format!("Copper {n}"),
            thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None,
        }).collect();
        let v = s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let via = v["id"].as_u64().unwrap();
        let Kind::Via(v) = &mut s.project.boards[0].items.last_mut().unwrap().kind else { panic!("expected via") };
        v.from = Layer::Copper(1);
        v.to = Layer::Copper(2);
        for layer in [1, 2, 3] {
            s.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": [["5mm", "5mm"], ["15mm", "5mm"]], "width": "0.25mm"})).unwrap();
        }

        let items = &s.project.boards[0].items;
        let (first, second) = (items[4].id.0, items[5].id.0);
        for (scope, mut expected) in [("layer", vec![second]), ("vias", vec![via, second]), ("all", vec![via, first, second])] {
            let r = s.run("edit.select.physical_connection", json!({"item": {"in": "board", "board": 0, "id": via}, "layer": 2, "scope": scope, "replace": true})).unwrap();
            let mut actual = ids(&r);
            actual.sort_unstable();
            expected.sort_unstable();
            assert_eq!(actual, expected, "scope {scope}");
        }
    }

    #[test]
    fn physical_connection_follows_touching_copper() {
        let (mut s, t) = board();
        let r = s.run("edit.select.physical_connection", json!({"board": 0, "at": ["10mm", "5mm"]})).unwrap();
        let mut got = ids(&r);
        got.sort();
        assert_eq!(got, vec![t[0], t[1]]);
        assert!(s.run("edit.select.physical_connection", json!({"board": 0, "at": ["25mm", "25mm"]})).is_err());
    }

    #[test]
    fn lasso_layer_and_free_select_and_deselect() {
        let (mut s, t) = board();
        let r = s.run("edit.select.lasso_select", json!({"board": 0, "points": [["0mm", "0mm"], ["20mm", "0mm"], ["20mm", "20mm"], ["0mm", "20mm"]], "replace": true})).unwrap();
        assert_eq!(r["matched"], 2);
        s.run("edit.select.all_on_layer", json!({"board": 0, "layer": "top"})).unwrap();
        assert!(t.iter().all(|id| s.selection.contains(&Sel::Board { board: 0, id: *id })));
        s.run("edit.deselect.free_objects", json!({"board": 0})).unwrap();
        assert!(s.selection.is_empty());
        let r = s.run("edit.select.all_on_layer", json!({"board": 0, "layer": "bottom", "replace": true})).unwrap();
        assert_eq!(r["matched"], 0);
        assert!(s.run("edit.select.component_nets", json!({"board": 0})).is_err());
    }
}
