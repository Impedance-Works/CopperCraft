//! Pours that lie mostly inside a larger one, put before it by their numbers.

use super::*;

/// How much of a pour has to lie inside a larger one to go before it.
const MOSTLY: f64 = 0.6;

/// Give the pours that have at least 60 % of their area inside a larger one of another net, and
/// would fill after it, numbers that put them just before it. Altium fills them so whatever their
/// numbers say, so this is for its files: anywhere else the number of a pour is somebody's choice.
/// All others keep their order, and a layer without such a pour its numbers. Nothing is stamped.
/// Whether any number changed.
pub fn inner_first(board: &mut Board) -> bool {
    let all = sequence(board);
    let mut new = vec![];
    for pours in drawn(board, &all).values().filter(|p| p.len() > 1) {
        let mut within = vec![vec![]; board.items.len()];
        let shapes: Vec<(Shapes, f64)> = pours.iter().map(|(_, o, _)| {
            let s = geo::union(&geo::polygon(&[o.to_vec()]));
            let size = s.iter().map(area).sum();
            (s, size)
        }).collect();
        let mut moved = false;
        for (k, (i, _, small)) in pours.iter().enumerate() {
            for (n, (o, _, big)) in pours.iter().enumerate() {
                let ((a, inner), (b, outer)) = (&shapes[k], &shapes[n]);
                if *inner < NOTHING || outer - inner < NOTHING || !rival(board, *i, *o) || !big.meets(small) {
                    continue;
                }
                if op(a, b, OverlayRule::Intersect).iter().map(area).sum::<f64>() >= MOSTLY * inner {
                    within[*o].push(*i);
                    moved |= n < k;
                }
            }
        }
        if moved {
            let was: Vec<usize> = pours.iter().map(|p| p.0).collect();
            renumber(board, &within_first(&was, &within), &mut new);
        }
    }
    for (i, n) in &new {
        if let Kind::Pour(p) = &mut board.items[*i].kind {
            p.order = *n;
        }
    }
    !new.is_empty()
}

/// The numbers the pours at `items` need to fill in that order, of those they have now. Two that
/// share one fill by their place on the board, so only where that is wrong is a number raised.
fn renumber(board: &Board, items: &[usize], new: &mut Vec<(usize, u32)>) {
    let number = |i: usize| if let Kind::Pour(p) = &board.items[i].kind { p.order } else { 0 };
    let mut free: Vec<u32> = items.iter().map(|i| number(*i)).collect();
    free.sort_unstable();
    let mut last: Option<(u32, usize)> = None;
    for (&i, n) in items.iter().zip(free) {
        let n = last.map_or(n, |(m, before)| n.max(if before < i { m } else { m.saturating_add(1) }));
        last = Some((n, i));
        if n != number(i) {
            new.push((i, n));
        }
    }
}
