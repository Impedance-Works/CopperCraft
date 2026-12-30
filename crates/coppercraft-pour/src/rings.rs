//! The pad rings that would come too near another net's internal plane in a tool that has pads on
//! planes, as KiCad does. Our planes have none: they clear the hole, not the ring round it.

use super::*;
use coppercraft_geom::{RectGrid, ring_contains, segment_distance};
use coppercraft_model::geom::Rect;
use coppercraft_model::pcb::NetId;
use flat::Geo;
use std::collections::{HashMap, HashSet};

/// A via or free pad by its id, or a part's pad by the part's, and its place there.
pub type Holed = (Id, Point);

#[derive(Default)]
pub struct Rings {
    /// The planes where a ring would add copper or violate clearance and can safely go.
    pub off: HashMap<Holed, Vec<Layer>>,
    /// Those that touch a plane, but whose rings join copper of their own net.
    pub kept: Vec<Holed>,
    /// Where the original flash came off but a smaller round one fits wholly inside
    /// a thermal connection. KiCad needs a flash to see that connection before refill.
    pub thermal: HashMap<Holed, Vec<(Layer, Coord)>>,
}

/// Copper that comes this near to only touching a hole, or a hole to its pour's edge, is not
/// taken to join.
const SURE: f64 = 10_000.0;
const CELL: Coord = 1_000_000;
/// How far under the clearance a gap is before it is too near: flattened curves are this rough.
const ROUGH: f64 = 1_000.0;

/// A line of the edge of a plane's fill, and its pour's place among the board's items and net.
type Edge = (Point, Point, usize, Option<NetId>);

/// From `geo` to the line `a` to `b`: none where they meet.
fn gap(geo: &Geo, a: Point, b: Point) -> f64 {
    match geo {
        Geo::Cap(c, d, r) => (segment_distance(a, b, *c, *d) - r).max(0.0),
        Geo::Poly(rings) => {
            if rings.iter().filter(|r| ring_contains(r, a)).count() == 1 {
                return 0.0;
            }
            rings.iter().flat_map(|r| (0..r.len()).map(|i| segment_distance(a, b, r[i], r[(i + 1) % r.len()]))).fold(f64::MAX, f64::min)
        }
    }
}

fn around(geo: &Geo) -> Rect {
    let (lo, hi) = geo.bounds();
    [lo, hi].into_iter().collect()
}

/// What the rings are checked against, by copper position.
struct Near<'a> {
    cu: &'a [Cu],
    copper: Vec<RectGrid>,
    /// Holes of large fills, indexed by copper piece and hole bounds.
    voids: HashMap<usize, RectGrid>,
    /// The pours' outlines and nets, the one that takes its area first at the front.
    pours: Vec<Vec<(Polygon, Option<NetId>)>>,
}

impl Near<'_> {
    fn of<'a>(board: &Board, layers: &Copper, cu: &'a [Cu]) -> Near<'a> {
        let mut copper: Vec<RectGrid> = layers.0.iter().map(|_| RectGrid::new(CELL)).collect();
        let mut voids = HashMap::new();
        for (i, c) in cu.iter().enumerate().filter(|(_, c)| c.net.is_some() && !c.drilled && matches!(c.role, Role::Copper | Role::Pad | Role::Via)) {
            copper[c.layer].insert(i, around(&c.geo));
            if matches!(layers.0[c.layer], Layer::Plane(_))
                && let Geo::Poly(rings) = &c.geo
                && rings.len() > 8
                && c.item.is_some_and(|j| matches!(board.items[j].kind, Kind::Pour(_)))
            {
                let entries = rings.iter().skip(1).enumerate().map(|(j, h)| (j, h.iter().copied().collect()));
                voids.insert(i, RectGrid::from_entries(CELL, entries.collect()));
            }
        }
        let mut pours = vec![vec![]; layers.count()];
        let items: HashMap<Id, &Item> = board.items.iter().map(|it| (it.id, &**it)).collect();
        for it in claim_order(board).iter().filter_map(|id| items.get(id)) {
            if let Kind::Pour(p) = &it.kind && let Some(pos) = layers.pos(p.layer) {
                pours[pos].push((Polygon::new(p.outline.clone()), p.net.or(it.net)));
            }
        }
        Near { cu, copper, voids, pours }
    }

    /// A plane has no pad flash of its own. A ring in an empty part of the plane
    /// would add copper even when the nearest fill is well beyond the clearance.
    fn covers_hole(&self, board: &Board, c: &Cu) -> bool {
        self.copper[c.layer].candidates_at(c.at).any(|i| {
            let fill = &self.cu[i];
            if fill.net != c.net || !fill.item.is_some_and(|j| matches!(board.items[j].kind, Kind::Pour(_))) {
                return false;
            }
            let Geo::Poly(rings) = &fill.geo else { return false };
            rings.split_first().is_some_and(|(outer, holes)| {
                ring_contains(outer, c.at) && !match self.voids.get(&i) {
                    Some(grid) => grid.candidates_at(c.at).any(|j| ring_contains(&holes[j], c.at)),
                    None => holes.iter().any(|h| ring_contains(h, c.at)),
                }
            })
        })
    }

    /// Whether some copper of its own net on layer `at` meets the ring `c` but maybe not its hole,
    /// of radius `hole`: the ring joins it. A tool that pours again joins a bare hole to the pour
    /// its centre is in.
    fn needs(&self, board: &Board, c: &Cu, hole: f64, layer: usize) -> bool {
        let reach = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)].map(|d| c.geo.reach(c.at, d)).into_iter().fold(0.0, f64::max);
        let half = if matches!(c.geo, Geo::Cap(a, b, _) if a == b) { reach } else { reach * std::f64::consts::SQRT_2 };
        let edge = |o: &Polygon| coppercraft_model::outline::at_edge(&o.outline, c.at, SURE as Coord);
        let owner = self.pours[layer].iter().find(|p| p.0.contains(c.at) || edge(&p.0));
        let lands = owner.is_some_and(|p| p.1 == c.net && !edge(&p.0));
        let mut touches = false;
        // A track that ends in the hole connects the layer whatever the ring does: a tool with
        // pads then draws the ring there, and what only meets the ring still joins.
        !self.copper[layer].any_candidate(around(&c.geo).inflate(1), |i, _| {
            let o = &self.cu[i];
            if o.net != c.net || (o.item, o.footprint_item) == (c.item, c.footprint_item) {
                return false;
            }
            if let Geo::Cap(a, b, _) = o.geo
                && a != b
                && [a, b].into_iter().any(|end| segment_distance(end, end, c.at, c.at) + SURE <= hole)
            {
                return true;
            }
            let poured = o.item.is_some_and(|i| matches!(board.items[i].kind, Kind::Pour(_)));
            if !(poured && lands) {
                let far = gap(&o.geo, c.at, c.at);
                touches |= far + SURE <= half && (poured || far + SURE > hole);
            }
            false
        }) && touches
    }
}

/// The rings of plated holes that are too near the fill of a plane of another net, and whether each
/// can go.
pub fn rings_on_planes(board: &Board) -> Rings {
    let (layers, mut out) = (Copper::of(board), Rings::default());
    let on_plane: Vec<bool> = layers.0.iter().map(|&l| matches!(l, Layer::Plane(_)) || coppercraft_model::copper::plane(board, l).is_some()).collect();
    let plane = |pos: usize| on_plane.get(pos).copied().unwrap_or(false);
    if !(0..layers.count()).any(plane) {
        return out;
    }
    let s = Settings::from_board(board);
    let (book, cu) = (Book::of(board), flat::flatten(board, s.tolerance.max(100)));
    let rules = plane::Rules::of(&book);
    let splits: Vec<Vec<plane::Split>> = (0..layers.count()).map(|pos| if plane(pos) { plane::splits(board, &layers, pos) } else { vec![] }).collect();
    let mut fills: Vec<(Vec<Edge>, RectGrid)> = layers.0.iter().map(|_| (vec![], RectGrid::new(CELL))).collect();
    for c in cu.iter().filter(|c| plane(c.layer)) {
        let (Geo::Poly(rings), Some(pour), (edges, grid)) = (&c.geo, c.item, &mut fills[c.layer]) else { continue };
        if !matches!(board.items[pour].kind, Kind::Pour(_)) {
            continue;
        }
        for (a, b) in rings.iter().flat_map(|r| (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()]))) {
            grid.insert(edges.len(), [a, b].into_iter().collect());
            edges.push((a, b, pour, c.net));
        }
    }
    let reach = plane::hole_reach(board) as f64;
    let (mut near, mut stays) = (None, HashSet::new());
    for c in cu.iter().filter(|c| plane(c.layer) && !c.drilled && matches!(c.role, Role::Pad | Role::Via)) {
        let (edges, grid) = &fills[c.layer];
        let hole = Cu { role: Role::Hole(true), ..c.clone() };
        let mut plans: Vec<(usize, plane::Join)> = vec![];
        let mut relief = false;
        // Our own files draw rings on a numbered copper layer, so one that joins the fill stays.
        let bare = matches!(layers.0[c.layer], Layer::Plane(_));
        let mut radius = f64::MAX;
        let (mut close, mut touches) = (false, false);
        grid.any_candidate(around(&c.geo).inflate(reach.ceil() as Coord + 1_000), |i, _| {
            let (a, b, pour, net) = edges[i];
            let how = if let Some(how) = plans.iter().find(|(p, _)| *p == pour).map(|(_, how)| *how) {
                how
            } else {
                let Kind::Pour(p) = &board.items[pour].kind else { return false };
                let on = plane::On { net: p.net.or(board.items[pour].net), splits: &splits[c.layer], idx: pour };
                let own = s.with_pour(&p.settings);
                // A numbered copper layer is filled as any other: round the ring, by the Clearance.
                let how = if bare { rules.hole(&hole, &on, &own, &p.settings) } else { plane::Join::Clear(own.clearance as f64) };
                plans.push((pour, how));
                how
            };
            let far = gap(&c.geo, a, b);
            if far <= ROUGH {
                radius = radius.min(segment_distance(a, b, c.at, c.at));
            }
            if c.net.is_some() && net == c.net {
                match how {
                    _ if !bare => {}
                    plane::Join::Direct => close |= far <= ROUGH,
                    plane::Join::Relief { .. } => {
                        relief |= far <= ROUGH;
                        close |= far <= ROUGH;
                    }
                    plane::Join::Clear(clearance) => close |= far <= ROUGH || far + ROUGH < clearance,
                }
            } else {
                let clearance = match how {
                    plane::Join::Clear(c) => c,
                    _ => s.clearance as f64,
                };
                // A ring as wide as the antipad touches its flattened edge.
                touches |= far <= ROUGH;
                close |= far <= ROUGH || far + ROUGH < clearance;
            }
            touches
        });
        if !close && !bare {
            continue;
        }
        let Some((item, part)) = book.source(c) else { continue };
        let (at, hole, ends, name) = match &item.kind {
            Kind::Via(v) => (v.at, v.hole, layers.via(v, coppercraft_shapes::Place::FREE), None),
            Kind::Pad(p) => (p.at, p.hole.as_ref().filter(|h| h.plated).map_or(0, |h| h.diameter), Some((0, layers.count() - 1)), part.map(|_| p.name.as_str())),
            _ => continue,
        };
        let (Some((first, last)), true) = (ends, hole > 0) else { continue };
        let key = (part.map_or(item.id, |p| p.id), at);
        if board.stripped_layers(key.0, name).contains(&layers.0[c.layer]) {
            continue;
        }
        let near = near.get_or_insert_with(|| Near::of(board, &layers, &cu));
        if !close && near.covers_hole(board, c) {
            continue;
        }
        // The rings at a hole's two ends stay. KiCad looks at every other layer when it refills.
        if stays.contains(&key) || !(first + 1..last).contains(&c.layer) || (first + 1..last).any(|l| near.needs(board, c, hole as f64 / 2.0, l)) {
            out.off.remove(&key);
            out.thermal.remove(&key);
            stays.insert(key);
            // A ring that stays and only comes near is no short.
            if touches && !out.kept.contains(&key) {
                out.kept.push(key);
            }
        } else {
            let layer = layers.0[c.layer];
            let joins = relief && !touches && near.covers_hole(board, c);
            // Round, concentric holes only. Leave room for flattening at the edge.
            let diameter = (2.0 * (radius - ROUGH)) as Coord;
            let round = diameter > hole && matches!(c.geo, Geo::Cap(a, b, _) if a == b)
                && !matches!(&item.kind, Kind::Pad(p) if p.hole.as_ref().is_some_and(|h| h.slot.is_some()));
            // With no flash at all KiCad would see the hole cut off from its own plane.
            if joins && !round {
                continue;
            }
            out.off.entry(key).or_default().push(layer);
            if joins {
                out.thermal.entry(key).or_default().push((layer, diameter));
            }
        }
    }
    out
}
