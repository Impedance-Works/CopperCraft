//! Tracks that stretch with a dragged part follow the routing conflict mode: in Walkaround and
//! Hug Push they go around other copper at the clearance rules, and Stop refuses the drag naming
//! the first thing in the way.

use super::super::board_mut;
use crate::{Error, Result, Sel, Session};
use coppercraft_model::Id;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb;
use coppercraft_route::{InteractiveRoute, Mode, Options, Start, Stretched};

/// How many tracks a preview routes; with more they show straight until the drop.
const PREVIEW_ROUTED: usize = 3;

/// Every routed track reads the whole board, so a drop routes at most this many board objects'
/// worth of tracks (and never fewer than [`ROUTED_LEAST`] tracks): seconds, not minutes.
const ROUTE_WORK: usize = 1_500_000;
const ROUTED_LEAST: usize = 8;

/// A track the drag stretched: it runs from the end that stayed to the end that moved.
#[derive(Clone, Copy)]
struct Task {
    id: Id,
    net: Option<pcb::NetId>,
    layer: pcb::Layer,
    width: i64,
    from: Point,
    to: Point,
    was: (Point, Point),
}

/// What [`reroute`] left straight.
pub(super) struct Rerouted {
    /// Tracks that found no way round.
    pub straight: usize,
    /// Tracks a preview leaves for the drop to route.
    pub later: usize,
    /// Tracks left straight because more need routing than the drag does on this board.
    pub over: usize,
}

/// Re-route the tracks `was` had that a dragged part stretched, for `mode`. `was` is the board
/// before the drag. A stretched track that is clear of other copper is left alone.
pub(super) fn reroute(s: &mut Session, board: usize, was: &pcb::Board, items: &[Sel], mode: Mode) -> Result<Rerouted> {
    let mut straight = 0;
    let now = s.project.boards.get(board).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    let now: std::collections::HashMap<_, _> = now.items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((i.id, (a, b))) } else { None }).collect();
    let tasks: Vec<_> = was.items.iter().filter_map(|old| {
        if items.contains(&Sel::Board { board, id: old.id.0 }) {
            return None;
        }
        let pcb::Kind::Track { layer, a: oa, b: ob, width } = old.kind else { return None };
        if !layer.is_copper() {
            return None;
        }
        let &(a, b) = now.get(&old.id)?;
        if (a, b) == (oa, ob) {
            return None;
        }
        let (from, to) = if a != oa && b == ob { (b, a) } else { (a, b) };
        Some(Task { id: old.id, net: old.net, layer, width, from, to, was: (oa, ob) })
    }).collect();
    // Most stretched tracks are clear of everything and stay as they are: one look at the copper
    // round all of them finds the others, which alone are worth routing.
    let ids: Vec<_> = tasks.iter().map(|t| t.id).collect();
    let mut near = Stretched::new(&s.project.boards[board], &ids);
    let mut bad = vec![];
    for t in tasks {
        if near.clean(t.id, t.was) {
            near.keep(t.id, t.was);
        } else {
            bad.push(t);
        }
    }
    // Stop refuses at the first track in the way, so it has no such limit.
    if mode != Mode::Stop && bad.len() > (ROUTE_WORK / was.items.len().max(1)).max(ROUTED_LEAST) {
        return Ok(Rerouted { straight: 0, later: 0, over: bad.len() });
    }
    // Every routed track reads the whole board again, too slow for more than a few at each move.
    if bad.len() > PREVIEW_ROUTED && !s.is_editing() && mode != Mode::Stop {
        return Ok(Rerouted { straight: 0, later: bad.len(), over: 0 });
    }
    // All of them come out first, so that none is in the way of another where it is not staying.
    let mut held = vec![];
    // One router, and one look at the whole board, serves them all.
    let mut router: Option<InteractiveRoute> = None;
    for t in &bad {
        let b = board_mut(s, board)?;
        if let Some(at) = b.items.iter().position(|i| i.id == t.id) {
            held.push((t, b.items.remove(at)));
        }
    }
    for (t, item) in held {
        let Task { id, net, layer, width, from, to, .. } = *t;
        // What goes back or is laid, the next one has to keep clear of.
        let back = |s: &mut Session, router: &mut Option<InteractiveRoute>, item: coppercraft_model::Shared<pcb::Item>| -> Result<()> {
            if let Some(r) = router {
                r.lay(std::iter::once(&*item));
            }
            board_mut(s, board)?.items.push(item);
            Ok(())
        };
        let opts = Options { mode, net, width: Some(width), ..Default::default() };
        let aimed = match &mut router {
            Some(r) => r.restart(from, layer, opts),
            None => InteractiveRoute::start(&s.project.boards[board], Start::Point(from), Some(layer), opts).map(|r| router = Some(r)),
        };
        if let (Err(e), Mode::Stop) = (&aimed, mode) {
            return Err(Error::Refused(format!("the track following the dragged part cannot be routed ({e}): drag less far, or use walkaround")));
        }
        let Some(r) = router.as_mut().filter(|_| aimed.is_ok()) else {
            back(s, &mut router, item)?;
            straight += 1;
            continue;
        };
        let p = r.move_to(to);
        if !p.reached {
            if mode == Mode::Stop {
                let names = super::super::pcb_route::blocked(&s.project.boards[board], &p.blocked);
                let by = if names.is_empty() { "the board edge or a keepout".to_string() } else { names.join(", ") };
                return Err(Error::Refused(format!("the track following the dragged part is blocked by {by}: move it first, drag less far, or use walkaround")));
            }
            back(s, &mut router, item)?;
            straight += 1;
            continue;
        }
        let changes = r.finish();
        let n = changes.ids_needed();
        if n == 0 {
            back(s, &mut router, item)?;
            continue;
        }
        let new: Vec<_> = (1..n).map(|_| s.project.new_id()).collect();
        let used: Vec<_> = [id].into_iter().chain(new).collect();
        changes.apply(board_mut(s, board)?, &mut used.iter().copied());
        // Pushed copper stays in the router's way by itself; the new track is told to it.
        r.lay(s.project.boards[board].items.iter().filter(|i| used.contains(&i.id)).map(|i| &**i));
    }
    Ok(Rerouted { straight, later: 0, over: 0 })
}
