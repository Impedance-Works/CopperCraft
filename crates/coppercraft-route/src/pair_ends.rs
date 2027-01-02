//! Where a steered pair can start and finish: the pads, vias and open track ends of its two nets.
//! See [`crate::live_pair`].

use crate::index::{Index, Ob};
use crate::pair_steer::NEAR;
use crate::{ItemRef, Pair};
use coppercraft_drc::world::{Shape, distance};
use coppercraft_geom::{Coord, Point, Rect, RectGrid, pt};
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use std::collections::{HashMap, HashSet};

/// A click this near the pair's copper counts as on it.
const BESIDE: Coord = 300_000;
/// Two ends further apart than this, not on one part, are not the ends of one pair.
const FAR: f64 = 10_000_000.0;
/// Track ends this close to another end of the same net are one.
const MEET: Coord = 10_000;

/// A place on the pair's own copper where it can start or finish.
#[derive(Debug, Clone)]
pub(crate) struct OwnEnd {
    /// 0 positive, 1 negative.
    pub side: usize,
    pub at: Point,
    /// None: every layer.
    pub layer: Option<usize>,
    pub reach: f64,
    /// The pad, `"R1.2"`.
    pub part: Option<String>,
    /// 0 pad, 1 via, 2 unfinished track.
    pub kind: u8,
    /// A pad at an angle off the 45s.
    pub turned: bool,
}

/// A pad that stands at `angle` shows an angle off the 45s, which a round one never does.
fn turned(p: &pcb::Pad, angle: f64) -> bool {
    let off = angle.rem_euclid(45.0);
    off.min(45.0 - off) > 0.5 && !(p.shape == pcb::PadShape::Round && p.size.x == p.size.y)
}

pub(crate) fn mid(e: [Point; 2]) -> Point {
    pt((e[0].x + e[1].x) / 2, (e[0].y + e[1].y) / 2)
}

/// The net of a pad by name.
pub(crate) fn pad_net(board: &Board, r: &str) -> Result<NetId, String> {
    let (des, num) = r.rsplit_once('.').ok_or_else(|| format!("`{r}` is not a pad reference like \"J1.A6\""))?;
    if !board.components.iter().any(|c| c.designator == des) {
        return Err(format!("no component {des} on the board (update the PCB first)"));
    }
    // Two parts may carry the same designator: the one whose pad has a net counts.
    let pads = board.components.iter().filter(|c| c.designator == des).flat_map(|c| c.footprint.items.iter()).filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) if p.name == num => Some(p.net.or(i.net)),
        _ => None,
    });
    let nets: Vec<Option<NetId>> = pads.collect();
    if nets.is_empty() {
        return Err(format!("{des} has no pad {num}"));
    }
    nets.into_iter().flatten().next().ok_or_else(|| format!("{r} is on no net (update the PCB from the schematic)"))
}

/// The net of the copper at `p`, on `layer` or any; else the nearest copper of one of `paired`'s
/// nets just beside it (a click in the gap between the two tracks).
pub(crate) fn net_at(ix: &Index, p: Point, layer: Option<usize>, paired: &HashSet<NetId>) -> Option<NetId> {
    let probe = Shape::capsule(p, p, 0);
    let layers = || (0..ix.world.layers.len()).filter(move |l| layer.is_none_or(|w| w == *l));
    let on = layers().find_map(|l| {
        let mut on: Vec<&Ob> = ix.near(l, Rect::new(p, p)).map(|i| &ix.obs[i]).filter(|o| o.net.is_some() && distance(&probe, &o.shape).0 <= 0.0).collect();
        on.sort_by_key(|o| !matches!(o.key, Some(ItemRef::Pad { .. })));
        on.first().and_then(|o| o.net)
    });
    let beside = || {
        let near = layers().flat_map(|l| ix.near(l, Rect::new(p, p).inflate(BESIDE))).map(|i| &ix.obs[i]);
        let near = near.filter_map(|o| Some((distance(&probe, &o.shape).0, o.net.filter(|n| paired.contains(n))?)));
        near.filter(|(d, _)| *d <= BESIDE as f64).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, n)| n)
    };
    on.or_else(beside)
}

/// Every pad, via and open track end of a pair's two nets.
pub(crate) fn own_ends(board: &Board, layers: &[Layer], pair: &Pair) -> Vec<OwnEnd> {
    ends_of(board, layers, &[pair]).pop().unwrap_or_default()
}

/// [`own_ends`] of each of `pairs`, in one look at the board.
fn ends_of(board: &Board, layers: &[Layer], pairs: &[&Pair]) -> Vec<Vec<OwnEnd>> {
    if pairs.is_empty() {
        return vec![];
    }
    let of: HashMap<NetId, (usize, usize)> = pairs.iter().enumerate().flat_map(|(i, x)| [(x.pos, (i, 0)), (x.neg, (i, 1))]).collect();
    let side = |n: Option<NetId>| n.and_then(|n| of.get(&n)).copied();
    let layer_pos = |l: Layer| layers.iter().position(|x| *x == l);
    let mut found: Vec<(Vec<OwnEnd>, Vec<OwnEnd>)> = pairs.iter().map(|_| Default::default()).collect();
    for c in &board.components {
        for it in c.footprint.items.iter() {
            let pcb::Kind::Pad(p) = &it.kind else { continue };
            let Some((i, side)) = side(p.net.or(it.net)) else { continue };
            let layer = layer_pos(c.board_layer(p.layer, layers.len())).filter(|_| p.hole.is_none());
            found[i].0.push(OwnEnd { side, at: c.placement.apply(p.at), layer, reach: p.size.x.max(p.size.y) as f64 / 2.0, part: Some(format!("{}.{}", c.designator, p.name)), kind: 0, turned: turned(p, if c.placement.mirror { -p.angle } else { p.angle } + c.placement.rotation) });
        }
    }
    for it in &board.items {
        let Some((i, side)) = side(it.net) else { continue };
        let (out, tips) = &mut found[i];
        let (layer, ends, width) = match &it.kind {
            pcb::Kind::Via(v) => {
                out.push(OwnEnd { side, at: v.at, layer: None, reach: v.diameter as f64 / 2.0, part: None, kind: 1, turned: false });
                continue;
            }
            pcb::Kind::Pad(p) => {
                out.push(OwnEnd { side, at: p.at, layer: layer_pos(p.layer).filter(|_| p.hole.is_none()), reach: p.size.x.max(p.size.y) as f64 / 2.0, part: None, kind: 0, turned: turned(p, p.angle) });
                continue;
            }
            pcb::Kind::Track { layer, a, b, width } => (*layer, [*a, *b], *width),
            pcb::Kind::Arc { layer, arc, width } => (*layer, [arc.start_point(), arc.end_point()], *width),
            _ => continue,
        };
        tips.extend(ends.map(|at| OwnEnd { side, at, layer: layer_pos(layer), reach: width as f64 * 1.5, part: None, kind: 2, turned: false }));
    }
    // A track end is open when nothing else of its net is there.
    let open_too = |(mut out, tips): (Vec<OwnEnd>, Vec<OwnEnd>)| {
        let grid = RectGrid::from_entries(MEET, tips.iter().enumerate().map(|(i, t)| (i, Rect::new(t.at, t.at))).collect());
        let meets = |t: &OwnEnd, i: usize| {
            grid.any_candidate(Rect::new(t.at, t.at).inflate(MEET), |j, _| {
                #[cfg(test)]
                crate::count();
                let o = &tips[j];
                j != i && o.side == t.side && o.layer == t.layer && o.at.distance(t.at) < MEET as f64
            })
        };
        let landed = |t: &OwnEnd| out.iter().any(|o| o.side == t.side && (o.layer.is_none() || o.layer == t.layer) && o.at.distance(t.at) <= o.reach);
        let open: Vec<OwnEnd> = tips.iter().enumerate().filter(|(i, t)| !meets(t, *i) && !landed(t)).map(|(_, t)| t.clone()).collect();
        out.extend(open);
        out
    };
    found.into_iter().map(open_too).collect()
}

/// Two ends this near are aimed at as one: a place between them is theirs.
const BETWEEN: f64 = 3_000_000.0;

/// The two ends of a pair that `p` is on, between, or within `slack` of, and how far off `p` is.
pub(crate) fn near_ends(own: &[OwnEnd], p: Point, layer: Option<usize>, slack: f64) -> Option<(f64, Ends)> {
    // Only the ends near `p` can answer: finding the other half for every end of a pair is slow.
    let close = own.iter().filter(|o| o.at.distance(p) <= o.reach + slack + BETWEEN);
    let near = close.filter_map(|o| {
        let (ends, on) = ends_at(own, o.at, layer, false).ok()?;
        let [a, b] = ends;
        let off = if a.distance(b) <= BETWEEN { crate::shove::closest(p, a, b).distance(p) } else { a.distance(p).min(b.distance(p)) };
        (off <= o.reach + slack).then_some((off, (ends, on)))
    });
    near.min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The pairs that can have ends [`near_ends`] takes for `p`: those with a pad, via or track end
/// within `slack` of it, or as far again as two ends of one pair are aimed at as one. One look at
/// the board, whatever the number of pairs.
pub(crate) fn candidates<'a>(board: &Board, pairs: &'a [Pair], p: Point, slack: f64) -> Vec<&'a Pair> {
    let mut of: HashMap<NetId, Vec<usize>> = HashMap::new();
    for (i, pair) in pairs.iter().enumerate() {
        of.entry(pair.pos).or_default().push(i);
        of.entry(pair.neg).or_default().push(i);
    }
    let mut found = vec![false; pairs.len()];
    // The net first: most copper is of no pair.
    let mut see = |net: Option<NetId>, at: &dyn Fn() -> Point, reach: f64| {
        if let Some(mine) = net.and_then(|n| of.get(&n))
            && at().distance(p) <= reach + slack + BETWEEN
        {
            mine.iter().for_each(|i| found[*i] = true);
        }
    };
    let half = |size: Point| size.x.max(size.y) as f64 / 2.0;
    for c in &board.components {
        for it in c.footprint.items.iter() {
            if let pcb::Kind::Pad(pad) = &it.kind {
                see(pad.net.or(it.net), &|| c.placement.apply(pad.at), half(pad.size));
            }
        }
    }
    for it in &board.items {
        match &it.kind {
            pcb::Kind::Via(v) => see(it.net, &|| v.at, v.diameter as f64 / 2.0),
            pcb::Kind::Pad(pad) => see(it.net, &|| pad.at, half(pad.size)),
            pcb::Kind::Track { a, b, width, .. } => [*a, *b].into_iter().for_each(|at| see(it.net, &|| at, *width as f64 * 1.5)),
            pcb::Kind::Arc { arc, width, .. } => [arc.start_point(), arc.end_point()].into_iter().for_each(|at| see(it.net, &|| at, *width as f64 * 1.5)),
            _ => {}
        }
    }
    pairs.iter().zip(found).filter_map(|(pair, near)| near.then_some(pair)).collect()
}

/// Whether a pad, via or track of the pair is under `p`.
fn under(board: &Board, pair: &Pair, p: Point) -> bool {
    let probe = Shape::capsule(p, p, 0);
    let on = |shape: Shape| distance(&probe, &shape).0 <= 0.0;
    let mine = |n: Option<NetId>| n == Some(pair.pos) || n == Some(pair.neg);
    let disc = |at: Point, across: Coord| on(Shape::capsule(at, at, across));
    board.components.iter().any(|c| c.footprint.items.iter().any(|it| matches!(&it.kind, pcb::Kind::Pad(q) if mine(q.net.or(it.net)) && disc(c.placement.apply(q.at), q.size.x.min(q.size.y)))))
        || board.items.iter().filter(|it| mine(it.net)).any(|it| match &it.kind {
            pcb::Kind::Track { a, b, width, .. } => on(Shape::capsule(*a, *b, *width)),
            pcb::Kind::Via(v) => disc(v.at, v.diameter),
            pcb::Kind::Pad(q) => disc(q.at, q.size.x.min(q.size.y)),
            _ => false,
        })
}

/// The pair with ends at or near `p`: the one whose copper is under `p`, else the nearest. Ends on
/// a layer that is not `shown` do not count.
pub(crate) fn near_pair(board: &Board, layers: &[Layer], pairs: &[Pair], p: Point, layer: Option<usize>, slack: f64, shown: &dyn Fn(usize) -> bool) -> Option<(Pair, Ends)> {
    let found = candidates(board, pairs, p, slack);
    let near = found.iter().copied().zip(ends_of(board, layers, &found)).filter_map(|(pair, mut own)| {
        own.retain(|o| o.layer.is_none_or(shown));
        let (off, ends) = near_ends(&own, p, layer, slack)?;
        Some((!under(board, pair, p), off, pair, ends))
    });
    near.min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))).map(|(_, _, pair, ends)| (pair.clone(), ends))
}

/// The width and gap of the two tracks that stop at `ends`, where they run side by side at one
/// width: a pair carried on from there keeps them.
pub(crate) fn laid(board: &Board, pair: &Pair, ends: [Point; 2]) -> Option<(Coord, Coord)> {
    let last = |net: NetId, end: Point| board.items.iter().find_map(|it| match &it.kind {
        pcb::Kind::Track { a, b, width, .. } if it.net == Some(net) && a != b && (*a == end || *b == end) => Some((*width, if *a == end { *b } else { *a })),
        _ => None,
    });
    let ((w, back), (other, from)) = (last(pair.pos, ends[0])?, last(pair.neg, ends[1])?);
    let way = |a: Point, b: Point| ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let (u, v, across) = (way(back, ends[0]), way(from, ends[1]), way(ends[1], ends[0]));
    let long = u.0.hypot(u.1);
    let parallel = (u.0 * v.1 - u.1 * v.0).abs() <= 0.02 * long * v.0.hypot(v.1);
    let gap = ((u.0 * across.1 - u.1 * across.0).abs() / long).round() as Coord - w;
    (w == other && parallel && gap > 0 && gap <= 5 * w).then_some((w, gap))
}

/// Why a place is no start or finish for both tracks.
#[derive(Debug)]
pub(crate) enum Miss {
    /// Nothing of the pair is there, or nothing of its other net anywhere.
    Nothing,
    /// The other net's end is beside it, but on another layer.
    Split(Box<[OwnEnd; 2]>),
    /// The nearest end of the other net is somewhere else on the board.
    Far(Box<[OwnEnd; 2]>),
}

impl Miss {
    /// In words, with what to do.
    pub fn say(&self, board: &Board, ix: &Index, pair: &Pair) -> String {
        let name = |o: &OwnEnd| o.part.clone().unwrap_or_else(|| {
            let net = board.net_name(if o.side == 0 { pair.pos } else { pair.neg }).unwrap_or("?");
            format!("the {} of {net} at ({:.2}, {:.2}) mm", ["pad", "via", "track end"][usize::from(o.kind.min(2))], o.at.x as f64 / 1e6, o.at.y as f64 / 1e6)
        });
        let on = |o: &OwnEnd| o.layer.map_or_else(|| "every layer".into(), |l| layer_title(board, ix, l));
        match self {
            Miss::Nothing => format!("no pad, via or open track end of both nets of pair {} here", pair.name),
            Miss::Split(ends) => {
                let [a, b] = &**ends;
                format!("{} is on {} and {} on {}, and a pair starts and ends on one layer: bring one of them to the other's layer with a track and a via (pcb.route.interactive), then use that via", name(a), on(a), name(b), on(b))
            }
            Miss::Far(ends) => {
                let [a, b] = &**ends;
                format!("{} has no end of the pair's other net beside it: the nearest is {}, {:.1} mm away. Bring that net there with a track of its own first (pcb.route.interactive), or use a place where both nets are", name(a), name(b), a.at.distance(b.at) / 1e6)
            }
        }
    }
}

/// A layer as a person knows it.
pub(crate) fn layer_title(board: &Board, ix: &Index, l: usize) -> String {
    ix.world.layers[l].title(board.stack.copper_count().max(2))
}

/// The two ends of a pair, positive first, and the layer they are on (None: any).
type Ends = ([Point; 2], Option<usize>);

/// The two ends of the pair at `p`: what is there, and the nearest of the other net, the same kind
/// first. A click `loose`ly on an unfinished track counts as its end.
pub(crate) fn ends_at(own: &[OwnEnd], p: Point, layer: Option<usize>, loose: bool) -> Result<Ends, Miss> {
    let shares = |a: Option<usize>, b: Option<usize>| a.is_none() || b.is_none() || a == b;
    let here = own.iter().filter(|o| shares(o.layer, layer));
    let at = |o: &&OwnEnd| o.at.distance(p);
    let hit = here.clone().filter(|o| at(o) <= o.reach.max(100_000.0)).min_by(|a, b| a.kind.min(1).cmp(&b.kind.min(1)).then(at(a).total_cmp(&at(b))));
    let hit = hit.or_else(|| here.filter(|o| loose && o.kind == 2).min_by(|a, b| at(a).total_cmp(&at(b)))).ok_or(Miss::Nothing)?;
    let on = hit.layer.or(layer);
    let part = |o: &OwnEnd| o.part.as_deref().and_then(|r| r.rsplit_once('.')).map(|r| r.0.to_string());
    let away = |o: &OwnEnd| o.at.distance(hit.at);
    let far = |o: &&OwnEnd| away(o) + if o.kind == hit.kind { 0.0 } else { 1e6 } + if part(o) == part(hit) { 0.0 } else { 1e6 };
    let others = || own.iter().filter(|o| o.side != hit.side);
    let nearest = others().min_by(|a, b| far(a).total_cmp(&far(b))).ok_or(Miss::Nothing)?;
    let split = || Miss::Split(Box::new([hit.clone(), nearest.clone()]));
    let other = others().filter(|o| shares(o.layer, on)).min_by(|a, b| far(a).total_cmp(&far(b))).ok_or_else(split)?;
    // Never half a pair across the board to where the other half is.
    if !shares(nearest.layer, on) && away(other) > 2.0 * away(nearest) + NEAR as f64 {
        return Err(split());
    }
    if away(other) > FAR && (part(hit).is_none() || part(other) != part(hit)) {
        return Err(Miss::Far(Box::new([hit.clone(), other.clone()])));
    }
    let ends = if hit.side == 0 { [hit.at, other.at] } else { [other.at, hit.at] };
    Ok((ends, hit.layer.or(other.layer)))
}
