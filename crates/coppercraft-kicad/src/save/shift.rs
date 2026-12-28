//! How far an object was moved, when that is all that was done to it.

use coppercraft_model::geom::{Point, Polygon};
use coppercraft_model::pcb::{Item, Kind};

fn point_of(k: &Kind) -> Point {
    match k {
        Kind::Track { a, .. } | Kind::Fill { a, .. } => *a,
        Kind::Arc { arc, .. } => arc.centre,
        Kind::Via(v) => v.at,
        Kind::Pad(p) => p.at,
        Kind::Region { polygon, .. } => polygon.outline.first().copied().unwrap_or_default(),
        Kind::Text(t) => t.at,
        Kind::Pour(p) => p.outline.first().copied().unwrap_or_default(),
        Kind::Dimension(d) => d.points.first().copied().unwrap_or_default(),
    }
}

fn shift_polygon(p: &mut Polygon, d: Point) {
    p.outline.iter_mut().chain(p.holes.iter_mut().flatten()).for_each(|q| *q = *q + d);
}

/// `k`, moved by `d`.
fn shifted(k: &Kind, d: Point) -> Kind {
    let mut k = k.clone();
    match &mut k {
        Kind::Track { a, b, .. } | Kind::Fill { a, b, .. } => (*a, *b) = (*a + d, *b + d),
        Kind::Arc { arc, .. } => arc.centre = arc.centre + d,
        Kind::Via(v) => v.at = v.at + d,
        Kind::Pad(p) => p.at = p.at + d,
        Kind::Region { polygon, .. } => shift_polygon(polygon, d),
        Kind::Text(t) => t.at = t.at + d,
        Kind::Pour(p) => {
            p.outline.iter_mut().for_each(|q| *q = *q + d);
            p.fill = p.fill.iter().map(|f| { let mut f = f.clone(); shift_polygon(&mut f, d); f }).collect::<Vec<_>>().into();
        }
        Kind::Dimension(m) => m.shift(d),
    }
    k
}

/// Whether two items are the same but for their nets, and for what a pour works out by itself.
pub(super) fn alike(a: &Kind, b: &Kind) -> bool {
    match (a, b) {
        (Kind::Pad(a), Kind::Pad(b)) if a.net != b.net => {
            let mut a = a.clone();
            a.net = b.net;
            a == *b
        }
        (Kind::Pour(a), Kind::Pour(b)) => {
            let mut a = a.clone();
            (a.net, a.order, a.poured) = (b.net, b.order, b.poured);
            a == *b
        }
        _ => a == b,
    }
}

/// How far every one of the pieces was moved, when nothing else was done to them.
pub(super) fn moved(pieces: &[(&Item, Option<&Item>)]) -> Option<Point> {
    let (was, now) = pieces.first()?;
    let d = point_of(&(*now)?.kind) - point_of(&was.kind);
    (d != Point::ZERO && pieces.iter().all(|(was, now)| now.is_some_and(|n| point_of(&n.kind) - point_of(&was.kind) == d && alike(&shifted(&was.kind, d), &n.kind)))).then_some(d)
}
