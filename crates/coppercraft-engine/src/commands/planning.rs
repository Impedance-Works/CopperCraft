//! Board Planning Mode commands: split the board shape into regions with split lines, name the
//! regions, and move the board shape. Regions are worked out from the shape and the split lines
//! (`coppercraft_model::planning`), so they follow every edit of either.

use super::{Len, P, board_mut};
use crate::{Command, Error, params};
use coppercraft_model::geom::{Point, pt, ring_area};
use coppercraft_model::pcb::{self, BoardOptions, RegionName, SplitLine};
use coppercraft_model::{Id, planning};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&SPLIT_ADD, &SPLIT_REMOVE, &REGION_SET, &REGIONS, &MOVE_SHAPE]
}

/// The layer stack every region uses: per-region sub-stacks (rigid-flex) are not built yet.
pub const REGION_STACK: &str = "Board Layer Stack";

fn mm(n: i64) -> f64 {
    n as f64 / 1e6
}

fn region_json(b: &pcb::Board, regions: &[Vec<Point>], i: usize) -> Value {
    let r = &regions[i];
    let l = planning::label_point(r);
    json!({
        "index": i,
        "name": planning::region_name(b, regions, i),
        "area_mm2": (ring_area(r).abs() / 1e12 * 1000.0).round() / 1000.0,
        "label": [l.x, l.y],
        "points": r.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>(),
        "layer_stack": REGION_STACK,
        "copper_layers": b.stack.copper_count(),
    })
}

fn opts(b: &mut pcb::Board) -> &mut BoardOptions {
    b.options.get_or_insert_with(BoardOptions::default)
}

fn no_shape() -> Error {
    Error::Refused("the board has no shape to split: draw one first (Design > Board Shape > Redefine Board Shape, or pcb.outline.rect)".into())
}

cmd!(SPLIT_ADD, "pcb.board.split_line.add", "Define Split Line", "Draw a straight split line across the board shape, from outside one edge to outside the other, to cut the board into regions (for example a rigid part and a flex part). The line is trimmed to the board edge.", edits: true,
    example: json!({"board": 0, "a": ["20mm", "-5mm"], "b": ["20mm", "35mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, a: P, b: P }
        let a: A = params("pcb.board.split_line.add", v)?;
        let id = s.project.new_id();
        let b = board_mut(s, a.board)?;
        let ring = planning::shape(b);
        if ring.is_empty() {
            return Err(no_shape());
        }
        let (p, q) = (a.a.pt(), a.b.pt());
        if p == q {
            return Err(Error::Refused("a split line needs two different points".into()));
        }
        let Some((ca, cb, n)) = planning::clip(&ring, p, q) else {
            return Err(Error::Refused(format!("the line from ({:.3}, {:.3}) mm to ({:.3}, {:.3}) mm does not cross the board from edge to edge: start and end it outside the board shape", mm(p.x), mm(p.y), mm(q.x), mm(q.y))));
        };
        if n > 2 {
            return Err(Error::Refused(format!("that line crosses the board edge {n} times: a split line must cross it exactly twice, so draw it where the shape is cut in one piece")));
        }
        let before = planning::regions(b).len();
        opts(b).splits.push(SplitLine { id, a: ca, b: cb });
        let after = planning::regions(b);
        if after.len() == before {
            return Err(Error::Refused("that line splits no region: it runs along the edge or along another split line. Draw it across the part you want to cut in two".into()));
        }
        Ok(json!({"id": id.0, "a": [ca.x, ca.y], "b": [cb.x, cb.y], "regions": after.len()}))
    });

cmd!(SPLIT_REMOVE, "pcb.board.split_line.remove", "Remove Split Line", "Remove a split line, by its `id` or the one nearest the point `at`; the two regions it separated become one again.", edits: true,
    example: json!({"board": 0, "at": ["20mm", "10mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: Option<u64>, at: Option<P> }
        let a: A = params("pcb.board.split_line.remove", v)?;
        let b = board_mut(s, a.board)?;
        let splits = b.options.as_ref().map(|o| o.splits.clone()).unwrap_or_default();
        if splits.is_empty() {
            return Err(Error::Refused("the board has no split lines to remove".into()));
        }
        let i = match (a.id, a.at) {
            (Some(id), _) => splits.iter().position(|x| x.id == Id(id)).ok_or_else(|| Error::Refused(format!("no split line {id} (ids: {})", splits.iter().map(|x| x.id.0.to_string()).collect::<Vec<_>>().join(", "))))?,
            (None, Some(at)) => {
                let q = at.pt();
                let d = |x: &SplitLine| coppercraft_model::geom::distance_to_segment(q, x.a, x.b);
                (0..splits.len()).min_by(|&i, &j| d(&splits[i]).total_cmp(&d(&splits[j]))).expect("not empty")
            }
            (None, None) => return Err(Error::Refused("say which split line: give its `id`, or a point `at` on it".into())),
        };
        let id = splits[i].id.0;
        opts(b).splits.remove(i);
        Ok(json!({"removed": id, "regions": planning::regions(b).len()}))
    });

cmd!(REGION_SET, "pcb.board.region.set", "Region Properties", "Name the board region that contains the point `at` (for example \"Flex\" or \"Rigid 1\"). Every region uses the Board Layer Stack; a separate stack per region (rigid-flex) is coming soon.", edits: true,
    example: json!({"board": 0, "at": ["10mm", "10mm"], "name": "Rigid 1"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: P, name: Option<String>, layer_stack: Option<String> }
        let a: A = params("pcb.board.region.set", v)?;
        let b = board_mut(s, a.board)?;
        let regions = planning::regions(b);
        if regions.is_empty() {
            return Err(no_shape());
        }
        let q = a.at.pt();
        let Some(i) = planning::region_at(&regions, q) else {
            return Err(Error::Refused(format!("({:.3}, {:.3}) mm is not inside the board shape: give a point inside the region to name", mm(q.x), mm(q.y))));
        };
        if let Some(st) = a.layer_stack.as_deref().filter(|st| *st != REGION_STACK) {
            return Err(Error::Refused(format!("there is no layer stack \"{st}\": every region uses \"{REGION_STACK}\" until rigid-flex sub-stacks are built")));
        }
        if let Some(name) = a.name {
            let name = name.trim().to_string();
            let o = opts(b);
            o.regions.retain(|n| !coppercraft_model::outline::contains(&regions[i], n.at));
            if !name.is_empty() {
                o.regions.push(RegionName { at: q, name });
            }
        }
        let regions = planning::regions(b);
        Ok(region_json(b, &regions, i))
    });

cmd!(REGIONS, "pcb.board.regions", "Board Regions", "List the board's regions (the board shape cut by its split lines) with their names, areas, corner points and layer stacks.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.board.regions", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let regions = planning::regions(b);
        let splits: Vec<Value> = b.options.iter().flat_map(|o| &o.splits).map(|x| json!({"id": x.id.0, "a": [x.a.x, x.a.y], "b": [x.b.x, x.b.y]})).collect();
        Ok(json!({"regions": (0..regions.len()).map(|i| region_json(b, &regions, i)).collect::<Vec<_>>(), "split_lines": splits}))
    });

/// Move a piece of the board's edge by `d`.
pub(super) fn shift(e: &mut pcb::Edge, d: Point) {
    match e {
        pcb::Edge::Line { a, b } => {
            *a = *a + d;
            *b = *b + d;
        }
        pcb::Edge::Arc { arc } => arc.centre = arc.centre + d,
    }
}

cmd!(MOVE_SHAPE, "pcb.design.board_shape.move_board_shape", "Move Board Shape", "Move the board shape (with its cutouts and split lines) by `by` = [dx, dy], leaving the parts and copper where they are.", edits: true,
    example: json!({"board": 0, "by": ["5mm", 0]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, by: [Len; 2] }
        let a: A = params("pcb.design.board_shape.move_board_shape", v)?;
        let d = pt(a.by[0].0, a.by[1].0);
        let b = board_mut(s, a.board)?;
        if b.outline.is_empty() {
            return Err(no_shape());
        }
        b.outline.iter_mut().chain(b.cutouts.iter_mut().flatten()).for_each(|e| shift(e, d));
        for it in b.items.iter_mut() {
            if let pcb::Kind::Region { polygon, kind: pcb::RegionKind::BoardCutout, .. } = &mut it.kind {
                polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|p| *p = *p + d);
            }
        }
        if let Some(o) = b.options.as_mut() {
            for x in &mut o.splits {
                x.a = x.a + d;
                x.b = x.b + d;
            }
            for n in &mut o.regions {
                n.at = n.at + d;
            }
        }
        Ok(json!({"by": [d.x, d.y]}))
    });
