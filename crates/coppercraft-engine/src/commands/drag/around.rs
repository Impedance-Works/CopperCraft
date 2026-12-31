//! Tracks that stretch with a dragged part follow the routing conflict mode: in Walkaround and
//! Hug Push they go around other copper at the clearance rules, and Stop refuses the drag naming
//! the first thing in the way.

use super::super::board_mut;
use crate::{Error, Result, Sel, Session};
use coppercraft_model::pcb;
use coppercraft_route::{InteractiveRoute, Mode, Options, Start};

/// Re-route the tracks `was` had that a dragged part stretched, for `mode`. `was` is the board
/// before the drag. Returns how many tracks found no way round and were left as stretched.
pub(super) fn reroute(s: &mut Session, board: usize, was: &pcb::Board, items: &[Sel], mode: Mode) -> Result<usize> {
    let mut straight = 0;
    let now = s.project.boards.get(board).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    let tasks: Vec<_> = was.items.iter().filter_map(|old| {
        if items.contains(&Sel::Board { board, id: old.id.0 }) {
            return None;
        }
        let pcb::Kind::Track { layer, a: oa, b: ob, width } = old.kind else { return None };
        if !layer.is_copper() {
            return None;
        }
        let cur = now.items.iter().find(|i| i.id == old.id)?;
        let pcb::Kind::Track { a, b, .. } = cur.kind else { return None };
        if (a, b) == (oa, ob) {
            return None;
        }
        let (from, to) = if a != oa && b == ob { (b, a) } else { (a, b) };
        Some((old.id, old.net, layer, width, from, to))
    }).collect();
    for (id, net, layer, width, from, to) in tasks {
        // The stretched track comes out while the new way is found, and goes back if there is none.
        let Some(at) = s.project.boards.get(board).and_then(|b| b.items.iter().position(|i| i.id == id)) else { continue };
        let held = board_mut(s, board)?.items.remove(at);
        let opts = Options { mode, net, width: Some(width), ..Default::default() };
        let mut r = match InteractiveRoute::start(&s.project.boards[board], Start::Point(from), Some(layer), opts) {
            Ok(r) => r,
            Err(e) => {
                if mode == Mode::Stop {
                    return Err(Error::Refused(format!("the track following the dragged part cannot be routed ({e}): drag less far, or use walkaround")));
                }
                board_mut(s, board)?.items.insert(at, held);
                straight += 1;
                continue;
            }
        };
        let p = r.move_to(to);
        if !p.reached {
            if mode == Mode::Stop {
                let names = super::super::pcb_route::blocked(&s.project.boards[board], &p.blocked);
                let by = if names.is_empty() { "the board edge or a keepout".to_string() } else { names.join(", ") };
                return Err(Error::Refused(format!("the track following the dragged part is blocked by {by}: move it first, drag less far, or use walkaround")));
            }
            board_mut(s, board)?.items.insert(at, held);
            straight += 1;
            continue;
        }
        let changes = r.commit();
        let n = changes.ids_needed();
        if n == 0 {
            board_mut(s, board)?.items.insert(at, held);
            continue;
        }
        let new: Vec<_> = (1..n).map(|_| s.project.new_id()).collect();
        let mut ids = [id].into_iter().chain(new);
        changes.apply(board_mut(s, board)?, &mut ids);
    }
    Ok(straight)
}
