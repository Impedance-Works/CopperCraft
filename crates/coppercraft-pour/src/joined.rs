//! Pours that nothing on their net joins.

use super::*;

/// The pours of `board` that remove their islands and are all islands: no copper of their net touches
/// the fill they have, or the outline of one with no fill. Poured again they would come out empty.
/// KiCad keeps the copper of such a zone, so an import turns the removal off for these.
pub fn unjoined(board: &Board) -> Vec<Id> {
    let asks = |i: usize| matches!(&board.items[i].kind, Kind::Pour(p) if p.remove_islands && p.net.or(board.items[i].net).is_some());
    let base = Settings::from_board(board);
    let pours: Vec<usize> = (0..board.items.len()).filter(|i| base.remove_islands && asks(*i)).collect();
    if pours.is_empty() {
        return vec![];
    }
    let book = Book::of(board);
    let tol = base.tolerance.max(100);
    let cu = flat::flatten(board, tol);
    pours.into_iter().filter(|&idx| {
        let Kind::Pour(p) = &board.items[idx].kind else { return false };
        // A plane keeps its islands.
        let Some(layer) = book.copper.pos(p.layer).filter(|l| !matches!(book.copper.0[*l], Layer::Plane(_))) else { return false };
        let (s, net) = (base.with_pour(&p.settings), p.net.or(board.items[idx].net));
        let later = |i: usize| book.rank(i).is_some_and(|r| Some(r) >= book.rank(idx));
        let mut own = vec![];
        for c in cu.iter().filter(|c| c.layer == layer && c.net == net && !c.drilled && !matches!(c.role, Role::Cutout | Role::KeepOut | Role::Hole(_)) && c.item.is_none_or(|i| !later(i))) {
            if connection_for(&book, c, &s, &p.settings) != Connect::None {
                c.geo.grown(0.0, tol as f64, &mut own);
            }
        }
        let own = geo::Pieces::new(own);
        let drawn = [Polygon::new(p.outline.clone())];
        let copper = if p.fill.is_empty() { &drawn[..] } else { &p.fill[..] };
        !copper.iter().any(|f| own.overlap(&geo::polygon(&[std::slice::from_ref(&f.outline), &f.holes].concat())))
    }).map(|i| board.items[i].id).collect()
}
