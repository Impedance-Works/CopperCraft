//! Which solder mask and paste openings belong to an area of copper.
//!
//! Altium keeps an opening as a setting of the copper; here it is an area on the mask or paste
//! layer beside it, with nothing that names the copper. Its shape does: it is the copper's
//! outline grown or shrunk by one distance.

use crate::Id;
use crate::outline::fill_ring;
use crate::pcb::{Board, Item, Kind, Layer, RegionKind};
use coppercraft_geom::{Point, Polygon, distance_to_segment, pt};
use std::borrow::Cow;
use std::collections::HashMap;

/// How far an opening's edge may be off: curves are drawn as short lines, and points are rounded.
const OFF: f64 = 3_000.0;

#[cfg(test)]
static GROWN_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The outline of a copper region, a teardrop or a fill.
fn shape<'a>(k: &'a Kind) -> Option<(Layer, Cow<'a, Polygon>)> {
    match k {
        Kind::Region { layer, polygon, kind: RegionKind::Copper | RegionKind::Teardrop } => Some((*layer, Cow::Borrowed(polygon))),
        Kind::Fill { layer, a, b, angle } => Some((*layer, Cow::Owned(Polygon::new(fill_ring(*a, *b, *angle))))),
        _ => None,
    }
}

fn edges(p: &Polygon) -> impl Iterator<Item = (Point, Point)> + '_ {
    std::iter::once(&p.outline).chain(&p.holes).flat_map(|r| r.iter().enumerate().map(|(i, &a)| (a, r[(i + 1) % r.len()])))
}

fn grown_between(c: &Polygon, o: &Polygon) -> Option<f64> {
    #[cfg(test)]
    GROWN_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut by: Option<f64> = None;
    for (a, b) in edges(o) {
        for q in [a, pt((a.x + b.x) / 2, (a.y + b.y) / 2)] {
            let d = edges(c).map(|(a, b)| distance_to_segment(q, a, b)).fold(f64::INFINITY, f64::min);
            if (d - *by.get_or_insert(d)).abs() > OFF {
                return None;
            }
        }
    }
    let inside = crate::outline::contains(&c.outline, *o.outline.first()?);
    by.filter(|d| d.is_finite()).map(|d| if inside { -d } else { d })
}

/// How far `copper` was grown (less than 0: shrunk) to make `opening`, when that is what it is.
pub fn grown_by(copper: &Kind, opening: &Kind) -> Option<f64> {
    let ((_, c), (_, o)) = (shape(copper)?, shape(opening)?);
    grown_between(&*c, &*o)
}

/// The openings of a board, shaped once, looked up by the copper they belong to.
pub struct Openings<'a> {
    by_copper: HashMap<Id, Vec<&'a Item>>,
}

impl<'a> Openings<'a> {
    /// Shape every region and fill of `board` once and pair each opening with the single copper it
    /// fits. One read from Altium goes with copper read from Altium, and one made here with copper
    /// made here. One that fits two pieces of copper goes with neither: its shape does not say which
    /// it is for.
    pub fn new(board: &'a Board) -> Openings<'a> {
        let last = board.stack.copper_count().max(2) as u8 - 1;
        let copper_side = |l: Layer| match l {
            Layer::Copper(0) => Some(0u8),
            Layer::Copper(n) if n == last => Some(1u8),
            _ => None,
        };
        let mut coppers: Vec<(&'a Item, u8, bool, Cow<'a, Polygon>)> = vec![];
        for item in board.items.iter().map(|i| &**i) {
            if let Some((layer, shape)) = shape(&item.kind) && let Some(side) = copper_side(layer) {
                coppers.push((item, side, item.origin.is_some(), shape));
            }
        }
        let mut by_copper: HashMap<Id, Vec<&'a Item>> = HashMap::new();
        for (side, layers) in [(0u8, [Layer::TopSolder, Layer::TopPaste]), (1u8, [Layer::BottomSolder, Layer::BottomPaste])] {
            for layer in layers {
                for opening in board.items.iter().map(|i| &**i) {
                    let Kind::Region { layer: l, .. } = &opening.kind else { continue };
                    if *l != layer {
                        continue;
                    }
                    let Some((_, oshape)) = shape(&opening.kind) else { continue };
                    let origin = opening.origin.is_some();
                    let (mut fit, mut shared) = (None, false);
                    for (c, cside, corigin, cshape) in &coppers {
                        if *cside != side || *corigin != origin || grown_between(&**cshape, &*oshape).is_none() {
                            continue;
                        }
                        if fit.is_some() {
                            shared = true;
                            break;
                        }
                        fit = Some(*c);
                    }
                    if !shared && let Some(c) = fit {
                        by_copper.entry(c.id).or_default().push(opening);
                    }
                }
            }
        }
        Openings { by_copper }
    }

    /// The openings over `copper`, in the order of the mask and paste layers and the board's items.
    pub fn of(&self, copper: &Item) -> &[&'a Item] {
        self.by_copper.get(&copper.id).map_or(&[], |v| v.as_slice())
    }
}

/// The openings on `board` over the region or fill `copper` of it.
pub fn openings<'a>(board: &'a Board, copper: &'a Item) -> impl Iterator<Item = &'a Item> {
    Openings::new(board).of(copper).to_vec().into_iter()
}

/// The openings on `board` over any of the region or fill `copper` items, found in one pass.
pub fn openings_of<'a>(board: &'a Board, copper: &[&'a Item]) -> Vec<&'a Item> {
    let index = Openings::new(board);
    copper.iter().flat_map(|c| index.of(c).iter().copied()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shared;
    use std::sync::atomic::Ordering;

    fn area(id: u64, layer: Layer, x: i64) -> Item {
        Item {
            id: Id(id), origin: None, net: None,
            kind: Kind::Region { layer, polygon: Polygon::new(vec![pt(x, 0), pt(x + 1_000_000, 0), pt(x + 1_000_000, 1_000_000), pt(x, 1_000_000)]), kind: RegionKind::Copper },
        }
    }

    #[test]
    fn many_selected_pieces_of_copper_share_one_opening_index() {
        let n = 12u64;
        let mut b = Board::default();
        for k in 0..n {
            let x = k as i64 * 2_000_000;
            b.items.push(Shared::from(area(k + 1, Layer::Copper(0), x)));
            b.items.push(Shared::from(area(n + k + 1, Layer::TopSolder, x)));
        }
        let copper: Vec<&Item> = (0..n).map(|k| &*b.items[k as usize * 2]).collect();
        GROWN_CALLS.store(0, Ordering::Relaxed);
        let got = openings_of(&b, &copper);
        let calls = GROWN_CALLS.load(Ordering::Relaxed);
        assert_eq!(got.iter().map(|i| i.id.0).collect::<Vec<_>>(), (n + 1..=2 * n).collect::<Vec<_>>());
        assert!(calls <= (n * n) as usize, "{calls}");
    }
}
