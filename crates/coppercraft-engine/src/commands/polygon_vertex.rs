//! `pcb.polygon.vertex`: the corners and edges of a pour, solid region, cutout or keepout. The
//! geometry is `crate::reshape`, which `pcb.outline.vertex` and the window's drag use too.

use super::{Len, P, areas, board_mut};
use crate::reshape::{Change, Reshaped, nearest_corner, nearest_edge, reshape};
use crate::{Command, Error, params};
use coppercraft_model::geom::Point;
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_POLYGON_VERTEX]
}

/// The corners, and the holes, of a polygon that has corners to edit: a pour, or a region that is
/// not a teardrop (those are made again from their pads).
pub fn corners_of(k: &pcb::Kind) -> Option<(&[Point], &[Vec<Point>])> {
    match k {
        pcb::Kind::Pour(p) => Some((&p.outline, &[])),
        pcb::Kind::Region { polygon, kind, .. } if *kind != pcb::RegionKind::Teardrop => Some((&polygon.outline, &polygon.holes)),
        _ => None,
    }
}

/// The polygon `k` of board `b` with `change` made to it, or why it cannot be.
pub fn reshaped(b: &pcb::Board, k: &pcb::Kind, change: Change) -> Result<Reshaped, String> {
    let Some((ring, holes)) = corners_of(k) else { return Err("only a pour, region, cutout or keepout has corners to edit".into()) };
    let new = reshape(ring, change)?.uncrossed(&|_| false)?.clear_of(holes)?;
    if matches!(k, pcb::Kind::Region { kind: pcb::RegionKind::BoardCutout, .. }) && new.moved().any(|p| !areas::on_board(b, p)) {
        return Err("that puts part of the board cutout outside the board; keep it inside the outline".into());
    }
    Ok(new)
}

/// How far an edge slides: a length, or up to a point.
#[derive(Deserialize)]
#[serde(untagged, expecting = "`slide` takes a length such as \"2mm\" (negative goes into the shape), or a point [x, y] for the edge to run through")]
enum Slide {
    By(Len),
    To(P),
}

fn list(ring: &[Point]) -> Value {
    json!(ring.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>())
}

cmd!(PCB_POLYGON_VERTEX, "pcb.polygon.vertex", "Move Polygon Vertices", "Change one corner or edge of polygon `id`: a pour, solid region, pour cutout, board cutout or keepout. With only `id` it lists the corners. Name a corner by `index`, or by `at`, a point near it: `to` moves it there and `delete` removes it. Edge n runs from corner n to the next one: `slide` moves it sideways by a length (out of the shape, or into it when negative) or until it runs through a point, and the edges beside it stretch to meet it at the same angle; `split` adds a corner on it at `to`. A shape that would cross itself is refused. Nothing is repoured: `stale_pours` lists the pours now out of date, for pcb.pour.repour.", edits: true,
    example: json!({"board": 0, "id": 50, "index": 1, "slide": "2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: u64, index: Option<usize>, at: Option<P>, to: Option<P>, slide: Option<Slide>, #[serde(default)] delete: bool, #[serde(default)] split: bool }
        let a: A = params("pcb.polygon.vertex", v)?;
        let refuse = |why: &str| Err(Error::Refused(why.into()));
        let b = board_mut(s, a.board)?;
        let Some(n) = b.items.iter().position(|i| i.id == Id(a.id)) else {
            return Err(Error::Refused(format!("no polygon {} on board {} (pcb.pour.list lists the pours; unshelve a shelved one first)", a.id, a.board)));
        };
        let Some((ring, _)) = corners_of(&b.items[n].kind) else {
            return Err(Error::Refused(format!("item {} is not a pour, region, cutout or keepout: only those have corners to edit", a.id)));
        };
        let on_edge = a.slide.is_some() || a.split;
        let Some(i) = a.index.or_else(|| a.at.and_then(|p| if on_edge { nearest_edge(ring, p.pt()) } else { nearest_corner(ring, p.pt()) })) else {
            if a.to.is_some() || on_edge || a.delete {
                return refuse("say which corner or edge: give its `index`, or `at`, a point near it");
            }
            return Ok(json!({"id": a.id, "corners": list(ring)}));
        };
        let change = match (a.to, a.slide, a.split, a.delete) {
            (Some(to), None, false, false) => Change::Move { corner: i, to: to.pt() },
            (Some(to), None, true, false) => Change::Split { edge: i, to: to.pt() },
            (None, Some(Slide::By(by)), false, false) => Change::Slide { edge: i, by: by.0 },
            (None, Some(Slide::To(to)), false, false) => Change::SlideTo { edge: i, to: to.pt() },
            (None, None, false, true) => Change::Delete { corner: i },
            (None, None, true, false) => return refuse("split needs `to`: where the new corner goes"),
            (None, None, false, false) => return refuse("say what to do with it: `to` (where the corner goes), `slide` (how far the edge moves), `split` with `to`, or `delete`"),
            _ => return refuse("do one thing at a time: `to`, `slide`, `split` with `to`, or `delete`"),
        };
        let new = reshaped(b, &b.items[n].kind, change).map_err(Error::Refused)?.ring;
        let corners = list(&new);
        match &mut b.items[n].kind {
            pcb::Kind::Pour(p) => {
                let was = std::mem::replace(&mut p.outline, new);
                coppercraft_pour::touched(b, Id(a.id), &was);
            }
            pcb::Kind::Region { polygon, .. } => polygon.outline = new,
            _ => {}
        }
        let stale: Vec<u64> = coppercraft_pour::stale(b).iter().map(|i| i.0).collect();
        Ok(json!({"id": a.id, "corners": corners, "stale_pours": stale}))
    });

#[cfg(test)]
#[path = "polygon_vertex_tests.rs"]
mod tests;
