//! Copper drawn in a footprint that is part of a pad. KiCad gives a drawing no net, so its design
//! check calls one that touches a pad a short. Written as a shape of the pad it has the pad's net.

use coppercraft_model::geom::{Coord, Point, ring_contains, segment_distance};
use coppercraft_model::pcb::{Item, Kind, Layer, NetId, Pad, RegionKind};
use coppercraft_shapes::{Corners, Place, Shape, pad_ring};

/// An outline or a line with a width: what one piece of copper covers.
struct Cover {
    points: Vec<Point>,
    /// Rings inside a closed outline that it does not cover.
    holes: Vec<Vec<Point>>,
    closed: bool,
    radius: Coord,
}

impl Cover {
    fn edges(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let closed = self.closed;
        std::iter::once(&self.points).chain(&self.holes).flat_map(move |ring| {
            let n = ring.len();
            let sides = if closed { n } else { n.saturating_sub(1) };
            (0..sides).map(move |i| (ring[i], ring[(i + 1) % n]))
        })
    }

    fn touches(&self, o: &Cover) -> bool {
        let reach = (self.radius + o.radius) as f64;
        let within = |a: &Cover, p| ring_contains(&a.points, p) && !a.holes.iter().any(|h| ring_contains(h, p));
        let inside = |a: &Cover, b: &Cover| a.closed && b.points.first().is_some_and(|&p| within(a, p));
        inside(self, o) || inside(o, self) || self.edges().any(|(a, b)| o.edges().any(|(c, d)| segment_distance(a, b, c, d) <= reach))
    }
}

/// Drawn copper on a copper layer, which a pad there can take in.
fn drawn_copper(kind: &Kind) -> Option<(Layer, Cover)> {
    if let Kind::Region { kind, .. } = kind
        && !matches!(kind, RegionKind::Copper | RegionKind::Teardrop)
    {
        return None;
    }
    let (layer, shape) = Shape::of(kind, Place::FREE)?;
    if !matches!(layer, Layer::Copper(_)) {
        return None;
    }
    let cover = match shape {
        Shape::Line(a, b, w) => Cover { points: vec![a, b], holes: vec![], closed: false, radius: w / 2 },
        Shape::Arc(arc, w) => Cover { points: arc.flatten(1_000), holes: vec![], closed: false, radius: w / 2 },
        Shape::Area(g) => Cover { points: g.outline, holes: g.holes, closed: true, radius: 0 },
    };
    Some((layer, cover))
}

fn pad_cover(pad: &Pad, layer: Layer) -> Option<Cover> {
    let on = pad.hole.is_some() || pad.layer == layer || pad.layer == Layer::MultiLayer;
    on.then(|| Cover { points: pad_ring(pad.at, pad.angle, pad.shape, pad.size, Corners::Inside(8)), holes: vec![], closed: true, radius: 0 })
}

/// For each piece of drawn copper joined to the pads of one number, the index of one of those
/// pads. Copper that joins no pad, pads of two numbers, or has a net that is not the pad's stays a
/// drawing: KiCad must still call it a short.
pub(crate) fn of_pads(items: &[Item]) -> Vec<Option<usize>> {
    let copper: Vec<(usize, Layer, Cover)> = items.iter().enumerate().filter_map(|(i, it)| drawn_copper(&it.kind).map(|(l, c)| (i, l, c))).collect();
    let mut out = vec![None; items.len()];
    let mut seen = vec![false; copper.len()];
    for first in 0..copper.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        // Everything this piece reaches through other drawn copper.
        let mut group = vec![first];
        let mut k = 0;
        while k < group.len() {
            let (_, layer, cover) = &copper[group[k]];
            for (j, (_, l, c)) in copper.iter().enumerate() {
                if !seen[j] && l == layer && cover.touches(c) {
                    seen[j] = true;
                    group.push(j);
                }
            }
            k += 1;
        }
        let layer = copper[first].1;
        let pads: Vec<(usize, &Pad, Option<NetId>)> = items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| if let Kind::Pad(p) = &it.kind { Some((i, p, p.net.or(it.net))) } else { None })
            .filter(|(_, p, _)| pad_cover(p, layer).is_some_and(|pc| group.iter().any(|&g| copper[g].2.touches(&pc))))
            .collect();
        let Some(&(to, pad, net)) = pads.first() else { continue };
        let own = group.iter().all(|&g| items[copper[g].0].net.is_none_or(|n| Some(n) == net));
        if own && pads.iter().all(|&(_, p, n)| p.name == pad.name && n == net) && !pad.name.is_empty() {
            group.iter().for_each(|&g| out[copper[g].0] = Some(to));
        }
    }
    out
}
