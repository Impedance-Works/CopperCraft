//! What keeps copper out: one reading of the board's keepouts for the rule check and the router, the
//! same objects as the pours keep off ([`shapes::Role::drawn`]).

use super::*;

/// The shape of a keepout.
pub(crate) enum Kept {
    /// The outline of a keepout region, whose edge copper may meet.
    Area(Vec<Point>),
    /// Anything else drawn on the KeepOut layer, which copper keeps the Clearance rule's gap from.
    Line(Vec<Geo>),
}

/// The copper positions `item` keeps copper out of and the shape it does it with; none when it is no
/// keepout.
pub(crate) fn keeps_out(item: &Item, place: Place, copper: &Copper) -> Option<(Vec<usize>, Kept)> {
    let (layer, shapes::Role::KeepOut) = shapes::Role::drawn(&item.kind)? else { return None };
    let mut on = if layer == Layer::KeepOut { (0..copper.count()).collect() } else { copper.targets(layer, place.mirror()) };
    let geos = match &item.kind {
        pcb::Kind::Region { polygon, kind: RegionKind::KeepOut, .. } => return Some((on, Kept::Area(polygon.outline.iter().map(|p| place.p(*p)).collect()))),
        pcb::Kind::Pour(p) => p.fill.iter().flat_map(|g| geos(shapes::Shape::Area(place.polygon(g)), ARC_TOLERANCE)).collect(),
        kind => geos(shapes::Shape::of(kind, place)?.1, ARC_TOLERANCE),
    };
    // Altium's internal planes run on under such a line.
    on.retain(|&p| !matches!(copper.0[p], Layer::Plane(_)));
    Some((on, Kept::Line(geos)))
}

/// The net a keepout is on, whose own copper it lets in.
pub(crate) fn net_of(item: &Item) -> Option<NetId> {
    if let pcb::Kind::Pour(p) = &item.kind { p.net.or(item.net) } else { item.net }
}
