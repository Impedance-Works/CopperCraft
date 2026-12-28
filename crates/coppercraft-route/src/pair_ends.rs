//! Where a steered pair can start and finish: the pads, vias and open track ends of its two nets.
//! See [`crate::live_pair`].

use crate::index::Ob;
use crate::{InteractiveRoute, ItemRef, Pair};
use coppercraft_drc::world::{Shape, distance};
use coppercraft_geom::{Coord, Point, Rect, pt};
use coppercraft_model::pcb::{self, Board, NetId};
use std::collections::HashSet;

/// A click this near the pair's copper counts as on it.
const BESIDE: Coord = 300_000;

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
pub(crate) fn net_at(r: &InteractiveRoute, p: Point, layer: Option<usize>, paired: &HashSet<NetId>) -> Option<NetId> {
    let probe = Shape::capsule(p, p, 0);
    let layers = || (0..r.ix.world.layers.len()).filter(move |l| layer.is_none_or(|w| w == *l));
    let on = layers().find_map(|l| {
        let mut on: Vec<&Ob> = r.ix.near(l, Rect::new(p, p)).map(|i| &r.ix.obs[i]).filter(|o| o.net.is_some() && distance(&probe, &o.shape).0 <= 0.0).collect();
        on.sort_by_key(|o| !matches!(o.key, Some(ItemRef::Pad { .. })));
        on.first().and_then(|o| o.net)
    });
    let beside = || {
        let near = layers().flat_map(|l| r.ix.near(l, Rect::new(p, p).inflate(BESIDE))).map(|i| &r.ix.obs[i]);
        let near = near.filter_map(|o| Some((distance(&probe, &o.shape).0, o.net.filter(|n| paired.contains(n))?)));
        near.filter(|(d, _)| *d <= BESIDE as f64).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, n)| n)
    };
    on.or_else(beside)
}

/// Every pad, via and open track end of a pair's two nets.
pub(crate) fn own_ends(board: &Board, r: &InteractiveRoute, pair: &Pair) -> Vec<OwnEnd> {
    let w = &r.ix.world;
    let side = |n: Option<NetId>| if n == Some(pair.pos) { Some(0) } else if n == Some(pair.neg) { Some(1) } else { None };
    let mut out = vec![];
    for c in &board.components {
        for it in c.footprint.items.iter() {
            let pcb::Kind::Pad(p) = &it.kind else { continue };
            let Some(side) = side(p.net.or(it.net)) else { continue };
            let layer = w.layer_pos(c.board_layer(p.layer, w.layers.len())).filter(|_| p.hole.is_none());
            out.push(OwnEnd { side, at: c.placement.apply(p.at), layer, reach: p.size.x.max(p.size.y) as f64 / 2.0, part: Some(format!("{}.{}", c.designator, p.name)), kind: 0 });
        }
    }
    let mut tips: Vec<OwnEnd> = vec![];
    for it in &board.items {
        let Some(side) = side(it.net) else { continue };
        let (layer, ends, width) = match &it.kind {
            pcb::Kind::Via(v) => {
                out.push(OwnEnd { side, at: v.at, layer: None, reach: v.diameter as f64 / 2.0, part: None, kind: 1 });
                continue;
            }
            pcb::Kind::Pad(p) => {
                out.push(OwnEnd { side, at: p.at, layer: w.layer_pos(p.layer).filter(|_| p.hole.is_none()), reach: p.size.x.max(p.size.y) as f64 / 2.0, part: None, kind: 0 });
                continue;
            }
            pcb::Kind::Track { layer, a, b, width } => (*layer, [*a, *b], *width),
            pcb::Kind::Arc { layer, arc, width } => (*layer, [arc.start_point(), arc.end_point()], *width),
            _ => continue,
        };
        tips.extend(ends.map(|at| OwnEnd { side, at, layer: w.layer_pos(layer), reach: width as f64 * 1.5, part: None, kind: 2 }));
    }
    // A track end is open when nothing else of its net is there.
    let meets = |t: &OwnEnd, i: usize| tips.iter().enumerate().any(|(j, o)| j != i && o.side == t.side && o.layer == t.layer && o.at.distance(t.at) < 10_000.0);
    let landed = |t: &OwnEnd| out.iter().any(|o| o.side == t.side && (o.layer.is_none() || o.layer == t.layer) && o.at.distance(t.at) <= o.reach);
    let open: Vec<OwnEnd> = tips.iter().enumerate().filter(|(i, t)| !meets(t, *i) && !landed(t)).map(|(_, t)| t.clone()).collect();
    out.extend(open);
    out
}

/// The two ends of the pair at `p`: what is there, and the nearest of the other net, the same kind
/// first. A click `loose`ly on an unfinished track counts as its end.
pub(crate) fn ends_at(own: &[OwnEnd], p: Point, layer: Option<usize>, loose: bool) -> Option<([Point; 2], Option<usize>)> {
    let shares = |a: Option<usize>, b: Option<usize>| a.is_none() || b.is_none() || a == b;
    let here = own.iter().filter(|o| shares(o.layer, layer));
    let at = |o: &&OwnEnd| o.at.distance(p);
    let hit = here.clone().filter(|o| at(o) <= o.reach.max(100_000.0)).min_by(|a, b| a.kind.min(1).cmp(&b.kind.min(1)).then(at(a).total_cmp(&at(b))));
    let hit = hit.or_else(|| here.filter(|o| loose && o.kind == 2).min_by(|a, b| at(a).total_cmp(&at(b))))?;
    let on = hit.layer.or(layer);
    let part = |o: &OwnEnd| o.part.as_deref().and_then(|r| r.rsplit_once('.')).map(|r| r.0.to_string());
    let far = |o: &&OwnEnd| o.at.distance(hit.at) + if o.kind == hit.kind { 0.0 } else { 1e6 } + if part(o) == part(hit) { 0.0 } else { 1e6 };
    let other = own.iter().filter(|o| o.side != hit.side && shares(o.layer, on)).min_by(|a, b| far(a).total_cmp(&far(b)))?;
    let ends = if hit.side == 0 { [hit.at, other.at] } else { [other.at, hit.at] };
    Some((ends, hit.layer.or(other.layer)))
}
