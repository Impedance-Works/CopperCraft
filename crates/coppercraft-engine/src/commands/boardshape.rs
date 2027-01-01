//! Design > Board Shape > Define from Selected Objects, and Create Primitives From Board Shape:
//! turn drawn lines into the board outline and back.

use super::board::{LayerArg, layer, self_intersection};
use super::{Len, board_mut};
use crate::{Command, Error, Result, Sel, params};
use coppercraft_model::geom::{Arc, Point};
use coppercraft_model::pcb;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&FROM_SELECTED, &TO_PRIMITIVES]
}

fn start(e: &pcb::Edge) -> Point {
    match e {
        pcb::Edge::Line { a, .. } => *a,
        pcb::Edge::Arc { arc } => arc.start_point(),
    }
}

fn end(e: &pcb::Edge) -> Point {
    match e {
        pcb::Edge::Line { b, .. } => *b,
        pcb::Edge::Arc { arc } => arc.end_point(),
    }
}

fn reversed(e: &pcb::Edge) -> pcb::Edge {
    match e {
        pcb::Edge::Line { a, b } => pcb::Edge::Line { a: *b, b: *a },
        pcb::Edge::Arc { arc } => pcb::Edge::Arc { arc: Arc { start: arc.end_angle(), sweep: -arc.sweep, ..*arc } },
    }
}

fn near(p: Point, q: Point) -> bool {
    ((p.x - q.x) as f64).hypot((p.y - q.y) as f64) <= 5_000.0
}

/// Chain the selected lines and arcs (any layer) end to end into one closed outline, or take the
/// one fill, region or full circle selected.
fn outline_from(b: &pcb::Board, ids: &[u64]) -> Result<Vec<pcb::Edge>> {
    let (mut pieces, mut whole): (Vec<pcb::Edge>, Vec<Vec<pcb::Edge>>) = (vec![], vec![]);
    let ring = |pts: &[Point]| (0..pts.len()).map(|i| pcb::Edge::Line { a: pts[i], b: pts[(i + 1) % pts.len()] }).collect::<Vec<_>>();
    for it in b.items.iter().filter(|i| ids.contains(&i.id.0)) {
        match &it.kind {
            pcb::Kind::Track { a, b, .. } if a != b => pieces.push(pcb::Edge::Line { a: *a, b: *b }),
            pcb::Kind::Arc { arc, .. } if arc.is_circle() => whole.push(vec![pcb::Edge::Arc { arc: *arc }]),
            pcb::Kind::Arc { arc, .. } => pieces.push(pcb::Edge::Arc { arc: *arc }),
            pcb::Kind::Fill { a, b, angle, .. } => whole.push(ring(&coppercraft_model::outline::fill_ring(*a, *b, *angle))),
            pcb::Kind::Region { polygon, .. } => whole.push(ring(&polygon.outline)),
            _ => {}
        }
    }
    let edges = match (pieces.is_empty(), whole.len()) {
        (true, 0) => return Err(Error::Refused("select the lines and arcs that draw the board's edge (or one fill, region or circle) first, or give their ids as `items`".into())),
        (true, 1) => whole.pop().expect("one shape"),
        _ if !whole.is_empty() => return Err(Error::Refused("select either one fill, region or circle, or lines and arcs that close a shape: not a mix".into())),
        _ => {
            let mut out = vec![pieces.remove(0)];
            while !pieces.is_empty() {
                let e = end(out.last().expect("one edge"));
                let Some(j) = pieces.iter().position(|p| near(start(p), e) || near(end(p), e)) else {
                    return Err(Error::Refused(format!("the selected lines do not join up: nothing starts at ({:.3}mm, {:.3}mm). Snap the ends together, or select only the lines of the edge", e.x as f64 / 1e6, e.y as f64 / 1e6)));
                };
                let p = pieces.remove(j);
                let p = if near(start(&p), e) { p } else { reversed(&p) };
                out.push(match p {
                    pcb::Edge::Line { b, .. } => pcb::Edge::Line { a: e, b },
                    arc => arc,
                });
            }
            if !near(end(out.last().expect("edges")), start(&out[0])) {
                return Err(Error::Refused("the selected lines do not close: the last end is not on the first start. Draw the missing side first".into()));
            }
            let s0 = start(&out[0]);
            if let Some(pcb::Edge::Line { b, .. }) = out.last_mut() {
                *b = s0;
            }
            out
        }
    };
    let pts: Vec<Point> = edges.iter().flat_map(|e| match e {
        pcb::Edge::Line { a, .. } => vec![*a],
        pcb::Edge::Arc { arc } => { let mut v = arc.flatten(10_000); v.pop(); v }
    }).collect();
    if pts.len() < 3 || coppercraft_model::geom::ring_area(&pts).abs() < 1.0 {
        return Err(Error::Refused("the selected objects enclose no area".into()));
    }
    if pts.len() > 3 && self_intersection(&pts).is_some() {
        return Err(Error::Refused("the selected lines cross each other: the board edge must go once around the board".into()));
    }
    Ok(edges)
}

cmd!(FROM_SELECTED, "pcb.design.board_shape.define_from_selected_objects", "Define from Selected Objects", "Make the board outline from the selected lines and arcs (on any layer, usually a mechanical layer) that join end to end into one closed shape, or from one selected fill, region or circle. The objects stay where they are; delete them if they should not print.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, items: Option<Vec<u64>> }
        let a: A = params("pcb.design.board_shape.define_from_selected_objects", v)?;
        let ids: Vec<u64> = a.items.unwrap_or_else(|| s.selection.iter().filter_map(|x| match x { Sel::Board { board, id } if *board == a.board => Some(*id), _ => None }).collect());
        let b = board_mut(s, a.board)?;
        let edges = outline_from(b, &ids)?;
        let n = edges.len();
        b.outline = edges;
        Ok(json!({"edges": n}))
    });

cmd!(TO_PRIMITIVES, "pcb.design.board_shape.create_primitives_from_board_shape", "Create Primitives From Board Shape", "Draw the board outline as lines and arcs on `layer` (default Mechanical 1), `width` wide (default 0.1 mm), for example to show the edge on a drawing or start a new shape from it. Returns the new `ids`.", edits: true,
    example: json!({"board": 0, "layer": "mechanical1", "width": "0.1mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<LayerArg>, width: Option<Len> }
        let a: A = params("pcb.design.board_shape.create_primitives_from_board_shape", v)?;
        let width = a.width.map_or(100_000, |l| l.0);
        if width <= 0 {
            return Err(Error::Refused("width must be more than zero".into()));
        }
        let b = board_mut(s, a.board)?;
        if b.outline.is_empty() {
            return Err(Error::Refused("the board has no outline yet (Design > Board Shape first)".into()));
        }
        let l = match &a.layer { Some(l) => layer(b, l)?, None => pcb::Layer::Mechanical(1) };
        if matches!(l, pcb::Layer::MultiLayer) {
            return Err(Error::Refused("draw the outline on one layer, such as mechanical1 or top_silk, not multilayer".into()));
        }
        let edges = b.outline.clone();
        let mut ids = vec![];
        for e in edges {
            let kind = match e {
                pcb::Edge::Line { a, b } => pcb::Kind::Track { layer: l, a, b, width },
                pcb::Edge::Arc { arc } => pcb::Kind::Arc { layer: l, arc, width },
            };
            let id = s.project.new_id();
            board_mut(s, a.board)?.items.push(pcb::Item { id, origin: None, net: None, kind }.into());
            ids.push(id.0);
        }
        Ok(json!({"ids": ids}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn ids(v: &serde_json::Value) -> Vec<u64> {
        v["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect()
    }

    #[test]
    fn outline_to_lines_and_back() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"], "corner_radius": "2mm"})).unwrap();
        let made = s.run("pcb.design.board_shape.create_primitives_from_board_shape", json!({})).unwrap();
        let made = ids(&made);
        assert_eq!(made.len(), 8, "four sides and four corner arcs");
        let before = s.project.boards[0].outline.clone();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["5mm", "5mm"]})).unwrap();
        // Out of order and with some reversed: they are chained up again.
        let mut shuffled = made.clone();
        shuffled.reverse();
        shuffled.swap(0, 3);
        let r = s.run("pcb.design.board_shape.define_from_selected_objects", json!({"items": shuffled})).unwrap();
        assert_eq!(r["edges"], 8);
        let after = &s.project.boards[0].outline;
        let bbox = |o: &[coppercraft_model::pcb::Edge]| o.iter().fold((i64::MAX, i64::MIN), |(lo, hi), e| match e {
            coppercraft_model::pcb::Edge::Line { a, b } => (lo.min(a.x).min(b.x), hi.max(a.x).max(b.x)),
            coppercraft_model::pcb::Edge::Arc { arc } => (lo.min(arc.bbox().min.x), hi.max(arc.bbox().max.x)),
        });
        assert_eq!(bbox(&after[..]), bbox(&before[..]));
        // An open set is refused and nothing changes.
        let open = &made[..7];
        let e = s.run("pcb.design.board_shape.define_from_selected_objects", json!({"items": open})).unwrap_err().to_string();
        assert!(e.contains("do not close"), "{e}");
        assert_eq!(s.project.boards[0].outline.len(), 8);
        let e = s.run("pcb.design.board_shape.define_from_selected_objects", json!({"items": []})).unwrap_err().to_string();
        assert!(e.contains("select the lines"), "{e}");
    }

    #[test]
    fn a_selected_square_of_tracks_becomes_the_outline() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let mut ids = vec![];
        for (a, b) in [([0, 0], [10, 0]), ([10, 10], [10, 0]), ([10, 10], [0, 10]), ([0, 0], [0, 10])] {
            let pa = json!([format!("{}mm", a[0]), format!("{}mm", a[1])]);
            let pb = json!([format!("{}mm", b[0]), format!("{}mm", b[1])]);
            let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [pa, pb], "width": "0.1mm"})).unwrap();
            ids.extend(r["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()));
        }
        s.selection = ids.iter().map(|&id| crate::Sel::Board { board: 0, id }).collect();
        s.run("pcb.design.board_shape.define_from_selected_objects", json!({})).unwrap();
        assert_eq!(s.project.boards[0].outline.len(), 4);
    }
}
