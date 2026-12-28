//! Tying a pair's duplicate pads to the pads it was routed from. A USB-C receptacle has D+ and D-
//! on both rows (A6/B6, A7/B7), interleaved, so after the pair leaves one D+ and one D- the other two
//! still need joining: a same-layer link where there is room, else a short walk from each pad to a
//! via and a link between the vias on the other outer layer.

use crate::index::{Field, Index, Ob};
use crate::pair::Pair;
use crate::{Corner, search};
use coppercraft_geom::{Coord, Point, distance_to_segment, mm, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use coppercraft_model::rules::ObjectKind;
use serde::Serialize;

/// What a via costs against track length when choosing how to tie a pad.
const VIA_COST: f64 = 1_000_000.0;

/// One duplicate pad joined to its net.
#[derive(Debug, Clone, Serialize)]
pub struct Tie {
    /// The pad, `"J1.D+"`, and where it is (duplicates share a name).
    pub pad: String,
    pub at: Point,
    pub net: NetId,
    /// Track paths and their layers.
    pub paths: Vec<(Layer, Vec<Point>)>,
    pub vias: Vec<Point>,
    /// Track length of the tie, which counts towards the net's length.
    pub length: Coord,
}

/// Every tie at one part, ready to add to the board.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Ties {
    pub ties: Vec<Tie>,
    pub width: Coord,
    /// Via diameter and hole.
    pub via: (Coord, Coord),
    /// The layers a via spans.
    pub span: Option<(Layer, Layer)>,
}

impl Ties {
    pub fn ids_needed(&self) -> usize {
        self.ties.iter().map(|t| t.paths.iter().map(|(_, p)| p.len().saturating_sub(1)).sum::<usize>() + t.vias.len()).sum()
    }

    /// Every point the ties touch, for repouring.
    pub fn points(&self) -> impl Iterator<Item = Point> + '_ {
        self.ties.iter().flat_map(|t| t.paths.iter().flat_map(|(_, p)| p.iter().copied()).chain(t.vias.iter().copied()))
    }

    /// Add the ties to a board; returns the new item ids.
    pub fn apply(&self, board: &mut Board, ids: &mut impl Iterator<Item = Id>) -> Vec<Id> {
        let mut out = vec![];
        for t in &self.ties {
            for (layer, path) in &t.paths {
                for w in path.windows(2) {
                    let id = ids.next().unwrap_or_default();
                    out.push(id);
                    board.items.push(pcb::Item { id, origin: None, net: Some(t.net), kind: pcb::Kind::Track { layer: *layer, a: w[0], b: w[1], width: self.width } }.into());
                }
            }
            if let Some((from, to)) = self.span {
                for &at in &t.vias {
                    let id = ids.next().unwrap_or_default();
                    out.push(id);
                    board.items.push(pcb::Item { id, origin: None, net: Some(t.net), kind: pcb::Kind::Via(pcb::Via { at, diameter: self.via.0, hole: self.via.1, from, to, mask: Default::default() }) }.into());
                }
            }
        }
        out
    }
}

struct PadOn {
    name: String,
    at: Point,
    reach: f64,
}

/// The pads of `des` on `net` that a track on `layer` can reach.
fn pads_on(board: &Board, layers: &[Layer], des: &str, net: NetId, layer: Layer) -> Vec<PadOn> {
    let Some(c) = board.components.iter().find(|c| c.designator == des) else { return vec![] };
    c.footprint
        .items
        .iter()
        .filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.net.or(i.net) == Some(net) => {
                let on = c.board_layer(p.layer, layers.len());
                (on == Layer::MultiLayer || on == layer).then(|| PadOn { name: p.name.clone(), at: c.placement.apply(p.at), reach: p.size.x.min(p.size.y) as f64 / 2.0 })
            }
            _ => None,
        })
        .collect()
}

/// True when a free track of `net` on `layer` ends on the pad.
fn joined(board: &Board, net: NetId, layer: Layer, p: &PadOn) -> bool {
    board.items.iter().any(|i| {
        i.net == Some(net) && matches!(i.kind, pcb::Kind::Track { layer: l, a, b, .. } if l == layer && (a.distance(p.at) <= p.reach || b.distance(p.at) <= p.reach))
    })
}

fn length(p: &[Point]) -> f64 {
    p.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// Join every pad of the pair's nets on `des` that its tracks do not reach yet to the one they do.
/// `layer` is the pair's layer and `width` its track width.
pub fn join_duplicates(board: &Board, pair: &Pair, des: &str, layer: Layer, width: Coord) -> Result<Ties, String> {
    let ix = Index::new(board);
    let layers = ix.world.layers.clone();
    let mut jobs = vec![];
    for net in [pair.pos, pair.neg] {
        let pads = pads_on(board, &layers, des, net, layer);
        let (main, dups): (Vec<PadOn>, Vec<PadOn>) = pads.into_iter().partition(|p| joined(board, net, layer, p));
        let Some(m) = main.first() else { continue };
        jobs.extend(dups.into_iter().map(|d| (net, d, m.at, m.reach)));
    }
    let lp = ix.world.layer_pos(layer).ok_or_else(|| format!("{} is not a copper layer of this board", layer.word()))?;
    let probe = ix.world.info(board, ObjectKind::Via, Some(pair.pos), None, Some(mm(0.3)));
    let via = ix.world.preferred_via(&probe).unwrap_or((mm(0.6), mm(0.3)));
    let span = (layers.len() > 1).then(|| (layers[0], layers[layers.len() - 1]));
    let mut out = Ties { ties: vec![], width, via, span };
    if jobs.is_empty() {
        return Ok(out);
    }
    // The first tie can block the second (USB-C's are interleaved): try both orders, keep the cheaper.
    let mut best: Option<(f64, Vec<Tie>)> = None;
    let mut first_err = None;
    let n = jobs.len();
    for order in [(0..n).collect::<Vec<_>>(), (0..n).rev().collect()] {
        let mut b = board.clone();
        let mut ties = vec![];
        let mut cost = 0.0;
        let mut failed = None;
        for &k in &order {
            let (net, d, m, reach) = &jobs[k];
            match tie_one(&b, *net, d, *m, *reach, lp, width, via, des) {
                Ok((t, c)) => {
                    cost += c;
                    let one = Ties { ties: vec![t.clone()], width, via, span };
                    one.apply(&mut b, &mut std::iter::repeat(Id::default()));
                    ties.push(t);
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        match failed {
            Some(e) => {
                first_err.get_or_insert(e);
            }
            None if best.as_ref().is_none_or(|(c, _)| cost < *c) => best = Some((cost, ties)),
            None => {}
        }
    }
    match best {
        Some((_, ties)) => {
            out.ties = ties;
            Ok(out)
        }
        None => Err(first_err.unwrap_or_default()),
    }
}

/// The tracks of `net` on `layer`.
fn tracks(b: &Board, net: NetId, layer: Layer) -> Vec<(Point, Point)> {
    b.items.iter().filter_map(|i| match i.kind { pcb::Kind::Track { layer: l, a, b, .. } if l == layer && i.net == Some(net) && a != b => Some((a, b)), _ => None }).collect()
}

/// True when the path's last corner, coming from `from`, meets a track ending there at under 90 degrees.
fn acute_at(tracks: &[(Point, Point)], at: Point, from: Point) -> bool {
    let u = from - at;
    tracks.iter().any(|&(a, c)| {
        let v = if a == at { c - a } else if c == at { a - c } else { return false };
        (u.dot(v) as f64) / (u.length() * v.length()) > 0.0087
    })
}

/// A tie that ends on the pad the pair leaves from must not meet the pair's track there at an acute
/// angle (an acid trap): drop the part that runs on top of the track already, and if it still
/// arrives acute, stop it inside the pad short of the track's end.
fn arrive(mut path: Vec<Point>, tracks: &[(Point, Point)], m: Point, reach: f64) -> Vec<Point> {
    if path.len() < 2 || path.last() != Some(&m) || !acute_at(tracks, m, path[path.len() - 2]) {
        return path;
    }
    let on = |a: Point, c: Point| tracks.iter().any(|&(p, q)| distance_to_segment(a, p, q) < 2000.0 && distance_to_segment(c, p, q) < 2000.0);
    let mut cut = path.clone();
    while cut.len() > 2 && on(cut[cut.len() - 2], cut[cut.len() - 1]) {
        cut.pop();
    }
    let end = cut[cut.len() - 1];
    if end != m && !tracks.iter().any(|&(a, c)| a == end || c == end) {
        return cut;
    }
    // Still on the track's end: stop where the path enters the middle half of the pad.
    let r = reach / 2.0;
    let n = path.len();
    let (a, c) = (path[n - 2], path[n - 1]);
    let l = a.distance(c);
    if l > r + 1000.0 {
        let t = (l - r) / l;
        path[n - 1] = pt(a.x + ((c.x - a.x) as f64 * t).round() as Coord, a.y + ((c.y - a.y) as f64 * t).round() as Coord);
    }
    path
}

/// Tie pad `d` to `m` (copper of the same net): the cheaper of a same-layer link and a via pair.
#[allow(clippy::too_many_arguments)]
fn tie_one(b: &Board, net: NetId, d: &PadOn, m: Point, reach: f64, lp: usize, width: Coord, via: (Coord, Coord), des: &str) -> Result<(Tie, f64), String> {
    let ix = Index::new(b);
    let layers = &ix.world.layers;
    let info = ix.world.info(b, ObjectKind::Track, Some(net), Some(lp), None);
    let none = |_: &Ob| false;
    let f = Field::new(&ix, lp, width, &info, Some(net), &none, &[]);
    let name = format!("{des}.{}", d.name);
    let mine = tracks(b, net, layers[lp]);
    let mut best: Option<(Tie, f64)> = None;
    let found = search::walkaround(&f, d.at, m, Corner::D45);
    if found.reached {
        let path = arrive(search::dedup(search::gloss(&f, &found.path, Corner::D45)), &mine, m, reach);
        let len = length(&path);
        best = Some((Tie { pad: name.clone(), at: d.at, net, paths: vec![(layers[lp], path)], vias: vec![], length: len.round() as Coord }, len));
    }
    // Via pair: a stub from each end along one of eight directions to a via, linked on an outer layer.
    let vinfo = ix.world.info(b, ObjectKind::Via, Some(net), None, Some(via.1));
    let vfields: Vec<Field> = (0..layers.len()).map(|l| Field::new(&ix, l, via.0, &vinfo, Some(net), &none, &[])).collect();
    let hole = |p: Point| ix.world.via_hole(p, via.1, &vinfo, Some(net));
    let via_ok = |p: Point| vfields.iter().all(|vf| vf.clear(p, p)) && ix.world.hole_clash(&hole(p), &ix.world.holes).is_none();
    // Via spots near each end, reached by a short walkaround on the pair's layer.
    let spots = |from: Point| -> Vec<(f64, Vec<Point>, Point)> {
        let mut grid = vec![];
        for i in -25..=25 {
            for j in -25..=25 {
                let p = pt(from.x + i * 100_000, from.y + j * 100_000);
                if p.distance(from) <= 2_500_000.0 && via_ok(p) {
                    grid.push(p);
                }
            }
        }
        grid.sort_by_key(|p| p.distance(from) as i64);
        let mut v: Vec<(f64, Vec<Point>, Point)> = grid
            .into_iter()
            .take(30)
            .filter_map(|p| {
                let w = search::walkaround(&f, from, p, Corner::D45);
                w.reached.then(|| {
                    let path = search::dedup(search::gloss(&f, &w.path, Corner::D45));
                    (length(&path), path, p)
                })
            })
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.truncate(8);
        v
    };
    let (s1, s2) = (spots(d.at), spots(m));
    let gap = via.0 as f64 + ix.world.clearance(&vinfo, &vinfo) as f64;
    let mut combos: Vec<(f64, usize, usize)> = vec![];
    for (i, a) in s1.iter().enumerate() {
        for (j, c) in s2.iter().enumerate() {
            if a.2.distance(c.2) >= gap && ix.world.hole_clash(&hole(a.2), [&hole(c.2)]).is_none() {
                combos.push((a.0 + c.0 + a.2.distance(c.2), i, j));
            }
        }
    }
    combos.sort_by(|x, y| x.0.total_cmp(&y.0));
    let others: Vec<usize> = [layers.len() - 1, 0].into_iter().filter(|&l| l != lp).collect();
    'found: for &l2 in &others {
        let info2 = ix.world.info(b, ObjectKind::Track, Some(net), Some(l2), None);
        let f2 = Field::new(&ix, l2, width, &info2, Some(net), &none, &[]);
        for &(_, i, j) in combos.iter().take(40) {
            let ((l1, p1, a), (l3, p3, c)) = (&s1[i], &s2[j]);
            let w = search::walkaround(&f2, *a, *c, Corner::D45);
            if !w.reached {
                continue;
            }
            let link = search::dedup(search::gloss(&f2, &w.path, Corner::D45));
            let len = l1 + l3 + length(&link);
            let cost = len + 2.0 * VIA_COST;
            if best.as_ref().is_none_or(|(_, bc)| cost < *bc) {
                let back: Vec<Point> = arrive(p3.iter().rev().copied().collect(), &mine, m, reach);
                let len = l1 + length(&link) + length(&back);
                let paths = vec![(layers[lp], p1.clone()), (layers[l2], link), (layers[lp], back)];
                best = Some((Tie { pad: name.clone(), at: d.at, net, paths, vias: vec![*a, *c], length: len.round() as Coord }, cost));
            }
            break 'found;
        }
    }
    best.ok_or_else(|| {
        format!(
            "no room to tie {name} at ({:.3}, {:.3}) mm to the rest of its net, on this layer or through vias (clear the copper in front of {des}, or give join_duplicates: false and tie it by hand)",
            d.at.x as f64 / 1e6,
            d.at.y as f64 / 1e6
        )
    })
}
