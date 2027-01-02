//! Edit > Move > Break Track and Drag Track End, and Edit > Slice Tracks: change tracks in
//! place without rerouting them.

use super::{Len, P, board_mut};
use crate::{Command, Error, Session, params};
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::pcb;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&BREAK_TRACK, &DRAG_TRACK_END, &SLICE_TRACKS]
}

/// The point on segment `a`-`b` nearest `q`, and how far along it is (0 at `a`, 1 at `b`).
fn nearest(a: Point, b: Point, q: Point) -> (Point, f64) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((q.x - a.x) as f64 * dx + (q.y - a.y) as f64 * dy) / l2).clamp(0.0, 1.0) };
    (pt(a.x + (dx * t).round() as Coord, a.y + (dy * t).round() as Coord), t)
}

fn dist(a: Point, b: Point) -> f64 {
    ((a.x - b.x) as f64).hypot((a.y - b.y) as f64)
}

/// Where segments `a`-`b` and `c`-`d` cross, strictly inside `a`-`b`: the point and how far
/// along `a`-`b` it is.
fn crossing(a: Point, b: Point, c: Point, d: Point) -> Option<(Point, f64)> {
    let (r, s) = (((b.x - a.x) as f64, (b.y - a.y) as f64), ((d.x - c.x) as f64, (d.y - c.y) as f64));
    let den = r.0 * s.1 - r.1 * s.0;
    if den == 0.0 {
        return None;
    }
    let (qx, qy) = ((c.x - a.x) as f64, (c.y - a.y) as f64);
    let (t, u) = ((qx * s.1 - qy * s.0) / den, (qx * r.1 - qy * r.0) / den);
    ((1e-9..1.0 - 1e-9).contains(&t) && (0.0..=1.0).contains(&u)).then(|| (pt(a.x + (r.0 * t).round() as Coord, a.y + (r.1 * t).round() as Coord), t))
}

/// Split track `id` at `at` into two tracks that meet there; the second gets a new id.
fn split(s: &mut Session, board: usize, id: Id, at: Point) -> crate::Result<Id> {
    let new = s.project.new_id();
    let b = board_mut(s, board)?;
    let i = b.items.iter().position(|i| i.id == id).ok_or_else(|| Error::Refused(format!("no item {} on board {board}", id.0)))?;
    let mut second = b.items[i].clone();
    let pcb::Kind::Track { b: end, .. } = &mut b.items[i].kind else { return Err(Error::Refused(format!("item {} is not a track: pick a straight track", id.0))) };
    *end = at;
    if let pcb::Kind::Track { a, .. } = &mut second.kind {
        *a = at;
    }
    second.id = new;
    // The split-off piece is new; the original keeps its Altium record, now shorter.
    second.origin = None;
    b.items.insert(i + 1, second);
    Ok(new)
}

cmd!(BREAK_TRACK, "edit.move.break_track", "Break Track", "Break straight track `item` in two at the point on it nearest `at`, so it gets a new corner there; with `to` the corner moves to that point and both halves follow (Edit > Move > Break Track).", edits: true,
    example: json!({"board": 0, "item": 12, "at": ["10mm", "5mm"], "to": ["10mm", "8mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, item: u64, at: P, to: Option<P> }
        let a: A = params("edit.move.break_track", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let Some(pcb::Kind::Track { a: p, b: q, .. }) = b.items.iter().find(|i| i.id.0 == a.item).map(|i| i.kind.clone()) else {
            return Err(Error::Refused(format!("item {} is not a straight track on board {}: pick a track (arcs cannot be broken)", a.item, a.board)));
        };
        let (at, t) = nearest(p, q, a.at.pt());
        if t <= 0.0 || t >= 1.0 || at == p || at == q {
            return Err(Error::Refused("that point is at the end of the track: break it somewhere along its length".into()));
        }
        if b.is_locked(Id(a.item)) {
            return Err(super::locked_item_error(b, Id(a.item)));
        }
        let corner = a.to.map_or(at, |t| t.pt());
        if corner == p || corner == q {
            return Err(Error::Refused("the new corner would sit on the track's end and leave a piece with no length: give `to` further along the track".into()));
        }
        let new = split(s, a.board, Id(a.item), at)?;
        let b = board_mut(s, a.board)?;
        for i in b.items.iter_mut().filter(|i| i.id.0 == a.item || i.id == new) {
            if let pcb::Kind::Track { a: p, b: q, .. } = &mut i.kind {
                for e in [p, q] {
                    if *e == at {
                        *e = corner;
                    }
                }
            }
        }
        Ok(json!({"items": [a.item, new.0], "corner": [corner.x, corner.y]}))
    });

cmd!(DRAG_TRACK_END, "edit.move.drag_track_end", "Drag Track End", "Move the track end nearest `at` (within `tolerance`, default 0.25 mm) to `to`. Every other track end at that same point on that layer moves with it, so the tracks stay joined. A track squeezed to no length goes, unless it was a dot before the drag. Give `layer` to pick the layer when tracks on several layers share the point (Edit > Move > Drag Track End).", edits: true,
    example: json!({"board": 0, "at": ["10mm", "5mm"], "to": ["12mm", "5mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: P, to: P, tolerance: Option<Len>, layer: Option<super::board::LayerArg> }
        let a: A = params("edit.move.drag_track_end", v)?;
        let tol = a.tolerance.map_or(250_000, |t| t.0);
        if tol < 0 {
            return Err(Error::Refused("tolerance cannot be negative: give a distance such as \"0.25mm\", or leave it out".into()));
        }
        let (q, to, tol) = (a.at.pt(), a.to.pt(), tol as f64);
        let b = board_mut(s, a.board)?;
        let only = a.layer.as_ref().map(|l| super::board::layer(b, l)).transpose()?;
        // A dot of copper that was there before is not this drag's to remove.
        let dots = super::drag::dots(b);
        let end = b
            .items
            .iter()
            .filter_map(|i| if let pcb::Kind::Track { layer, a, b, .. } = &i.kind { Some([(*a, *layer), (*b, *layer)]) } else { None })
            .flatten()
            .filter(|(_, l)| only.is_none_or(|o| o == *l))
            .map(|(e, l)| (dist(e, q), e, l))
            .filter(|(d, ..)| *d <= tol)
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let Some((_, at, layer)) = end else {
            return Err(Error::Refused(format!("no track end within {:.3} mm of ({:.3}, {:.3}) mm: click on the end of a track", tol / 1e6, q.x as f64 / 1e6, q.y as f64 / 1e6)));
        };
        if let Some(locked) = b.items.iter().find(|i| b.is_locked(i.id) && matches!(&i.kind, pcb::Kind::Track { layer: l, a, b, .. } if *l == layer && (*a == at || *b == at))) {
            return Err(super::locked_item_error(b, locked.id));
        }
        let mut moved = vec![];
        for i in &mut b.items {
            if let pcb::Kind::Track { layer: l, a: p, b: e, .. } = &mut i.kind
                && *l == layer
            {
                let before = (*p, *e);
                for x in [p, e] {
                    if *x == at {
                        *x = to;
                    }
                }
                if let pcb::Kind::Track { a: p, b: e, .. } = &i.kind
                    && (*p, *e) != before
                {
                    moved.push(i.id.0);
                }
            }
        }
        // A track squeezed to nothing goes.
        b.items.retain(|i| !matches!(&i.kind, pcb::Kind::Track { a, b, .. } if a == b) || dots.contains(&i.id));
        moved.retain(|id| b.items.iter().any(|i| i.id.0 == *id));
        Ok(json!({"moved": moved, "from": [at.x, at.y], "to": [to.x, to.y]}))
    });

cmd!(SLICE_TRACKS, "edit.slice_tracks", "Slice Tracks", "Cut every straight track that the line from `a` to `b` crosses, on every layer or only `layer`, into two tracks that meet at the crossing. Locked tracks are left whole (`left_locked`). With `gap` the cut leaves that much space between the two halves, and a half no longer than half the gap is removed (Edit > Slice Tracks).", edits: true,
    example: json!({"board": 0, "a": ["5mm", "0mm"], "b": ["5mm", "20mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, a: P, b: P, layer: Option<super::board::LayerArg>, gap: Option<Len> }
        let a: A = params("edit.slice_tracks", v)?;
        if a.gap.is_some_and(|g| g.0 < 0) {
            return Err(Error::Refused("gap cannot be negative: give a length such as \"1mm\", or leave it out".into()));
        }
        let (c, d, gap) = (a.a.pt(), a.b.pt(), a.gap.map_or(0, |g| g.0));
        if c == d {
            return Err(Error::Refused("the slice line needs two different points `a` and `b`".into()));
        }
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let only = a.layer.as_ref().map(|l| super::board::layer(b, l)).transpose()?;
        let locked = b.locked_ids();
        let mut cuts: Vec<(Id, Point, Point, Point)> = b
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                pcb::Kind::Track { layer, a: p, b: q, .. } if only.is_none_or(|o| o == *layer) => crossing(*p, *q, c, d).map(|(x, _)| (i.id, x, *p, *q)),
                _ => None,
            })
            .collect();
        if cuts.is_empty() {
            return Err(Error::Refused("the line crosses no track: draw it across the tracks to cut".into()));
        }
        let held = cuts.iter().find(|c| locked.contains(&c.0)).map(|c| c.0);
        let crossed = cuts.len();
        cuts.retain(|c| !locked.contains(&c.0));
        if let (true, Some(id)) = (cuts.is_empty(), held) {
            return Err(super::locked_item_error(b, id));
        }
        let left_locked = crossed - cuts.len();
        if gap > 0 && cuts.iter().any(|(_, at, p, q)| gap as f64 >= dist(*at, *p).max(dist(*at, *q)) * 2.0) {
            return Err(Error::Refused(format!("gap {:.3} mm is too long for the track it would cut: use a smaller gap, or leave it out", gap as f64 / 1e6)));
        }
        let mut made = vec![];
        for (id, at, p, q) in cuts {
            let new = split(s, a.board, id, at)?;
            if gap > 0 {
                // Pull each half back from the cut by half the gap (never past its far end).
                let back = |from: Point, toward: Point| {
                    let l = dist(from, toward);
                    let f = ((gap as f64 / 2.0) / l.max(1.0)).min(1.0);
                    pt(from.x + ((toward.x - from.x) as f64 * f).round() as Coord, from.y + ((toward.y - from.y) as f64 * f).round() as Coord)
                };
                let b = board_mut(s, a.board)?;
                for i in b.items.iter_mut().filter(|i| i.id == id || i.id == new).map(|i| &mut **i) {
                    match &mut i.kind {
                        pcb::Kind::Track { b: e, .. } if i.id == id => *e = back(at, p),
                        pcb::Kind::Track { a: e, .. } if i.id == new => *e = back(at, q),
                        _ => {}
                    }
                }
                b.items.retain(|i| !matches!(&i.kind, pcb::Kind::Track { a, b, .. } if a == b));
            }
            made.push((id.0, new.0));
        }
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let alive = |id: u64| b.items.iter().any(|i| i.id.0 == id);
        let pairs: Vec<Vec<u64>> = made.iter().map(|&(old, new)| [old, new].into_iter().filter(|&id| alive(id)).collect()).collect();
        Ok(json!({"cut": made.len(), "pairs": pairs, "left_locked": left_locked}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::mm;
    use coppercraft_model::pcb;
    use serde_json::json;

    fn tracks(s: &Session) -> Vec<(i64, i64, i64, i64)> {
        s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = &i.kind { Some((a.x, a.y, b.x, b.y)) } else { None }).collect()
    }

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "points": [[0, 0], ["10mm", 0], ["10mm", "10mm"]], "width": "0.25mm", "layer": 0})).unwrap();
        s
    }

    #[test]
    fn break_track_makes_a_corner_and_moves_it() {
        let mut s = board();
        let id = s.project.boards[0].items[0].id.0;
        let r = s.run("edit.move.break_track", json!({"board": 0, "item": id, "at": ["4mm", "0.1mm"], "to": ["4mm", "3mm"]})).unwrap();
        assert_eq!(r["items"].as_array().unwrap().len(), 2);
        let t = tracks(&s);
        assert!(t.contains(&(0, 0, mm(4.0), mm(3.0))) && t.contains(&(mm(4.0), mm(3.0), mm(10.0), 0)), "{t:?}");
        // At an end there is nothing to break.
        assert!(s.run("edit.move.break_track", json!({"board": 0, "item": id, "at": [0, 0]})).is_err());
    }

    #[test]
    fn dragging_a_track_end_keeps_a_dot_it_did_not_move() {
        let mut s = board();
        let dot = s.run("pcb.place.line", json!({"board": 0, "points": [[20, 0], [21, 0]], "width": "0.25mm", "layer": 0})).unwrap()["ids"][0].as_u64().unwrap();
        for i in &mut s.project.boards[0].items {
            if i.id.0 == dot && let pcb::Kind::Track { a, b, .. } = &mut i.kind {
                *b = *a;
            }
        }
        s.run("edit.move.drag_track_end", json!({"board": 0, "at": ["10mm", 0], "to": ["12mm", "1mm"]})).unwrap();
        assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == dot), "a dot elsewhere is not this drag's to remove");
    }

    #[test]
    fn dragging_a_track_end_keeps_the_corner_joined() {
        let mut s = board();
        let r = s.run("edit.move.drag_track_end", json!({"board": 0, "at": ["10.1mm", "0.1mm"], "to": ["12mm", "1mm"]})).unwrap();
        assert_eq!(r["moved"].as_array().unwrap().len(), 2, "{r}");
        let t = tracks(&s);
        assert!(t.contains(&(0, 0, mm(12.0), mm(1.0))) && t.contains(&(mm(12.0), mm(1.0), mm(10.0), mm(10.0))), "{t:?}");
        assert!(s.run("edit.move.drag_track_end", json!({"board": 0, "at": ["5mm", "5mm"], "to": [0, 0]})).is_err());
    }

    #[test]
    fn slice_cuts_the_tracks_it_crosses() {
        let mut s = board();
        let n = tracks(&s).len();
        let r = s.run("edit.slice_tracks", json!({"board": 0, "a": ["5mm", "-1mm"], "b": ["11mm", "5mm"]})).unwrap();
        assert_eq!(r["cut"], 2, "{r}");
        assert_eq!(tracks(&s).len(), n + 2);
        assert!(tracks(&s).iter().any(|t| (t.2, t.3) == (mm(6.0), 0)));
        // With a gap the halves stand apart.
        let mut s = board();
        s.run("edit.slice_tracks", json!({"board": 0, "a": ["5mm", "-1mm"], "b": ["5mm", "1mm"], "gap": "1mm"})).unwrap();
        let t = tracks(&s);
        assert!(t.contains(&(0, 0, mm(4.5), 0)) && t.contains(&(mm(5.5), 0, mm(10.0), 0)), "{t:?}");
        assert!(s.run("edit.slice_tracks", json!({"board": 0, "a": ["20mm", 0], "b": ["30mm", 0]})).is_err());
    }

    #[test]
    fn slice_with_a_gap_longer_than_a_short_half_keeps_the_long_one() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "points": [[0, 0], ["5mm", 0]], "width": "0.25mm", "layer": 0})).unwrap();
        let r = s.run("edit.slice_tracks", json!({"board": 0, "a": ["4.9mm", "-1mm"], "b": ["4.9mm", "1mm"], "gap": "0.4mm"})).unwrap();
        assert_eq!(r["cut"], 1, "{r}");
        assert_eq!(tracks(&s), [(0, 0, mm(4.7), 0)]);
        let help = s.command("edit.slice_tracks").unwrap().help;
        assert!(help.contains("removed"), "{help}");
    }

    #[test]
    fn slice_pairs_name_only_tracks_that_remain() {
        for (at, want) in [("4.9mm", (0, 0, mm(4.7), 0)), ("0.1mm", (mm(0.3), 0, mm(5.0), 0))] {
            let mut s = crate::session();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            s.run("pcb.place.line", json!({"board": 0, "points": [[0, 0], ["5mm", 0]], "width": "0.25mm", "layer": 0})).unwrap();
            let r = s.run("edit.slice_tracks", json!({"board": 0, "a": [at, "-1mm"], "b": [at, "1mm"], "gap": "0.4mm"})).unwrap();
            let ids: Vec<u64> = s.project.boards[0].items.iter().map(|i| i.id.0).collect();
            for id in r["pairs"].as_array().unwrap().iter().flat_map(|p| p.as_array().unwrap()) {
                assert!(ids.contains(&id.as_u64().unwrap()), "pair names removed track {id}: {r}");
            }
            assert_eq!(tracks(&s), [want]);
        }
    }
}
