//! Which solder mask and paste openings belong to an area of copper.
//!
//! Altium keeps an opening as a setting of the copper; here it is an area on the mask or paste
//! layer beside it, with nothing that names the copper. Its shape does: it is the copper's
//! outline grown or shrunk by one distance.

use crate::outline::fill_ring;
use crate::pcb::{Board, Item, Kind, Layer, RegionKind};
use coppercraft_geom::{Point, Polygon, distance_to_segment, pt};

/// How far an opening's edge may be off: curves are drawn as short lines, and points are rounded.
const OFF: f64 = 3_000.0;

/// The outline of a copper region, a teardrop or a fill.
fn shape(k: &Kind) -> Option<(Layer, Polygon)> {
    match k {
        Kind::Region { layer, polygon, kind: RegionKind::Copper | RegionKind::Teardrop } => Some((*layer, polygon.clone())),
        Kind::Fill { layer, a, b, angle } => Some((*layer, Polygon::new(fill_ring(*a, *b, *angle)))),
        _ => None,
    }
}

fn edges(p: &Polygon) -> impl Iterator<Item = (Point, Point)> + '_ {
    std::iter::once(&p.outline).chain(&p.holes).flat_map(|r| r.iter().enumerate().map(|(i, &a)| (a, r[(i + 1) % r.len()])))
}

/// How far `copper` was grown (less than 0: shrunk) to make `opening`, when that is what it is.
pub fn grown_by(copper: &Kind, opening: &Kind) -> Option<f64> {
    let ((_, c), (_, o)) = (shape(copper)?, shape(opening)?);
    let mut by: Option<f64> = None;
    for (a, b) in edges(&o) {
        for q in [a, pt((a.x + b.x) / 2, (a.y + b.y) / 2)] {
            let d = edges(&c).map(|(a, b)| distance_to_segment(q, a, b)).fold(f64::INFINITY, f64::min);
            if (d - *by.get_or_insert(d)).abs() > OFF {
                return None;
            }
        }
    }
    let inside = crate::outline::contains(&c.outline, *o.outline.first()?);
    by.filter(|d| d.is_finite()).map(|d| if inside { -d } else { d })
}

/// The openings on `board` over the region or fill `copper` of it. One read from Altium goes with
/// copper read from Altium, and one made here with copper made here. One that fits two pieces of
/// copper goes with neither: its shape does not say which it is for.
pub fn openings<'a>(board: &'a Board, copper: &'a Item) -> impl Iterator<Item = &'a Item> {
    let last = board.stack.copper_count().max(2) as u8 - 1;
    let on = match shape(&copper.kind) {
        Some((Layer::Copper(0), _)) => Some([Layer::TopSolder, Layer::TopPaste]),
        Some((Layer::Copper(l), _)) if l == last => Some([Layer::BottomSolder, Layer::BottomPaste]),
        _ => None,
    };
    on.into_iter().flat_map(move |on| {
        board.items.iter().map(|i| &**i).filter(move |i| {
            let fits = |c: &Item| i.origin.is_some() == c.origin.is_some() && grown_by(&c.kind, &i.kind).is_some();
            let twin = |c: &Item| c.id != copper.id && shape(&c.kind).map(|s| s.0) == shape(&copper.kind).map(|s| s.0) && fits(c);
            matches!(&i.kind, Kind::Region { layer, .. } if on.contains(layer)) && fits(copper) && !board.items.iter().any(|c| twin(c))
        })
    })
}
