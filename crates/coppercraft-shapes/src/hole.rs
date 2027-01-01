use crate::{Copper, Place};
use coppercraft_geom::{Coord, Point, pt};
use coppercraft_model::pcb::{Board, Hole, Item, Kind, ViaProtection};

/// A drilled hole on the board.
#[derive(Debug, Clone)]
pub struct Drill {
    pub at: Point,
    pub dia: Coord,
    /// End points of a routed slot; the hole is round when absent.
    pub slot: Option<(Point, Point)>,
    /// Overall length of a slot, else 0; kept from the pad because rounded ends do not add back up to it.
    pub slot_len: Coord,
    pub plated: bool,
    /// The first and last copper position (0 is the top) of a blind or buried via; `None` goes
    /// right through the board.
    pub span: Option<(u8, u8)>,
    /// How the fab closes the via up; `None` for a pad's hole.
    pub protection: Option<ViaProtection>,
}

/// "L1-L2", as the drill file of a blind or buried span is named.
pub fn span_name((a, b): (u8, u8)) -> String {
    format!("L{}-L{}", a + 1, b + 1)
}

/// How long the hole is along its pad's x axis: a slot's length, else the diameter.
pub fn slot_length(h: &Hole) -> Coord {
    h.slot.map_or(h.diameter, |s| s.max(h.diameter))
}

/// The hole covers all of a pad of `size`: when it is not plated, the pad has no copper left.
pub fn covers(h: &Hole, size: Point) -> bool {
    size.x <= slot_length(h) && size.y <= h.diameter
}

/// The ends of a hole's centre line, for a pad at `at` turned `angle`: the same point twice when
/// it is round. The hole is everything within half its diameter of that line.
pub fn hole_ends(at: Point, angle: f64, h: &Hole) -> (Point, Point) {
    let half = pt((slot_length(h) - h.diameter) / 2, 0).rotated(angle);
    (at - half, at + half)
}

/// Every hole of the board, free objects first, then each part's.
pub fn drills(board: &Board) -> Vec<Drill> {
    let copper = Copper::of(board);
    let mut out = vec![];
    let mut add = |item: &Item, place: Place| match &item.kind {
        Kind::Via(v) if copper.via(v, place).is_some() => out.push(Drill { at: place.p(v.at), dia: v.hole, slot: None, slot_len: 0, plated: true, span: copper.blind(v, place), protection: v.mask.protection }),
        Kind::Pad(p) => {
            if let Some(h) = &p.hole {
                let at = place.p(p.at);
                let len = slot_length(h);
                let slot = (len > h.diameter).then(|| hole_ends(at, place.angle(p.angle), h));
                out.push(Drill { at, dia: h.diameter, slot, slot_len: if slot.is_some() { len } else { 0 }, plated: h.plated, span: None, protection: None });
            }
        }
        _ => {}
    };
    board.items.iter().for_each(|i| add(i, Place::FREE));
    for c in &board.components {
        c.footprint.items.iter().for_each(|i| add(i, Place::of(c)));
    }
    out
}
