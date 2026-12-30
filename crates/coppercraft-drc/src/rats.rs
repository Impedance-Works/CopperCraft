//! The ratsnest: per net, the shortest set of lines that joins the copper islands holding its
//! pads (a minimum spanning tree between islands, pad centre to pad centre).

use super::*;

/// One unrouted connection: a line from a pad on one copper island to a pad on another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rat {
    pub net: NetId,
    pub a: Point,
    pub b: Point,
}

/// The connections still to route on a board, shortest first within each net.
pub fn ratsnest(board: &Board) -> Vec<Rat> {
    lines(board, None)
}

/// [`ratsnest`] while a drag is under way that started at `before`. The fills on `board` are still
/// the ones of before the drag, with the old gaps in them, so what has moved inside a pour of its
/// own net counts as joined to the nearest piece of it, as it will be once the pour is filled again.
pub fn ratsnest_in_drag(board: &Board, before: &Board) -> Vec<Rat> {
    lines(board, Some(before))
}

/// What to tell the user before `board` goes to a fab with connections still to route: how many
/// nets are open, and a few of them.
pub fn open_nets(board: &Board) -> Option<String> {
    let mut nets: Vec<NetId> = ratsnest(board).into_iter().map(|r| r.net).collect();
    nets.dedup();
    let named: Vec<&str> = nets.iter().take(5).map(|n| board.net_name(*n).unwrap_or("?")).collect();
    let more = if nets.len() > 5 { format!(" and {} more", nets.len() - 5) } else { String::new() };
    (!nets.is_empty()).then(|| format!("{} net(s) are not fully connected: {}{more}. A board made from these files has those connections open: route them (pcb.drc lists each place), then make the files again", nets.len(), named.join(", ")))
}

/// The piece of a pour each moved object will join: pairs of objects.
fn refilled(cx: &Ctx, before: &Board) -> Vec<(usize, usize)> {
    let board = cx.board;
    let old: HashMap<Id, &coppercraft_model::Shared<Item>> = before.items.iter().map(|i| (i.id, i)).collect();
    let parts: HashMap<Id, &coppercraft_model::Shared<Component>> = before.components.iter().map(|c| (c.id, c)).collect();
    // An object's owner is its place among the free items, then the items of each part.
    let mut moved: Vec<bool> = board.items.iter().map(|i| old.get(&i.id).is_none_or(|o| *o != i)).collect();
    for c in &board.components {
        let gone = parts.get(&c.id).is_none_or(|o| *o != c);
        moved.extend(c.footprint.items.iter().map(|_| gone));
    }
    let mut pieces: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, o) in cx.objs.iter().enumerate().filter(|(_, o)| cx.infos[o.info].kind == ObjectKind::Polygon) {
        pieces.entry(o.owner).or_default().push(i);
    }
    let mut out = vec![];
    for (owner, item) in board.items.iter().enumerate() {
        let (pcb::Kind::Pour(p), Some(pieces)) = (&item.kind, pieces.get(&owner)) else { continue };
        let outline = Polygon::new(p.outline.clone());
        let (layer, net) = (cx.objs[pieces[0]].layer, cx.objs[pieces[0]].net);
        for (i, o) in cx.objs.iter().enumerate().filter(|(_, o)| moved[o.owner] && cx.infos[o.info].kind != ObjectKind::Polygon && o.layer == layer && o.net == net && net.is_some()) {
            if outline.contains(o.geo.bbox.centre()) {
                out.extend(nearest_piece(&o.geo, pieces.iter().map(|&k| (k, &cx.objs[k].geo))).map(|k| (i, k)));
            }
        }
    }
    out
}

/// The first of the nearest `pieces` to `geo`.
pub(crate) fn nearest_piece<'a>(geo: &Geo, mut pieces: impl ExactSizeIterator<Item = (usize, &'a Geo)>) -> Option<usize> {
    if pieces.len() == 1 {
        return pieces.next().map(|p| p.0);
    }
    let mut best: Option<(f64, usize)> = None;
    for (k, piece) in pieces {
        // No nearer than their bounds are, so most pieces of a big pour need no measuring.
        let apart = |lo: Coord, hi: Coord, a: Coord, b: Coord| (a - hi).max(lo - b).max(0) as f64;
        let (g, p) = (geo.bbox, piece.bbox);
        let gap = apart(g.min.x, g.max.x, p.min.x, p.max.x).hypot(apart(g.min.y, g.max.y, p.min.y, p.max.y));
        if best.is_some_and(|(d, _)| gap > d.max(0.0)) {
            continue;
        }
        let d = geom::distance(geo, piece).0;
        if best.is_none_or(|(b, _)| d.total_cmp(&b).is_lt()) {
            best = Some((d, k));
        }
    }
    best.map(|b| b.1)
}

/// The joined copper a pad, via or other object is part of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Joined {
    /// The same for all that is joined.
    pub group: usize,
    /// How far the largest piece of a pour in the group reaches, in nanometres: 0 without one.
    pub reach: Coord,
}

/// What each object of `board` is joined to by copper of its net, on any layer: the free objects in
/// their order, then those of each part. None for an object without a net or copper, for a pour, whose
/// pieces can be apart, and for a pad with a hole that is not plated.
pub(crate) fn joined(board: &Board) -> Vec<Option<Joined>> {
    let cx = Ctx::flatten(board, &[]);
    let mut uf = cx.connected();
    let mut reach: HashMap<usize, Coord> = HashMap::new();
    for (i, o) in cx.objs.iter().enumerate().filter(|(_, o)| cx.infos[o.info].kind == ObjectKind::Polygon) {
        let (r, b) = (reach.entry(uf.find(i)).or_default(), o.geo.bbox);
        *r = (*r).max(b.max.x - b.min.x + b.max.y - b.min.y);
    }
    let mut out = vec![None; cx.owners];
    for (i, o) in cx.objs.iter().enumerate() {
        if o.net.is_some() && cx.infos[o.info].kind != ObjectKind::Polygon && !cx.unplated.contains(&o.owner) {
            let group = uf.find(i);
            out[o.owner] = Some(Joined { group, reach: reach.get(&group).copied().unwrap_or(0) });
        }
    }
    out
}

/// The closest pair of points between two islands, as its squared distance and the two points.
fn closest(a: &[Point], b: &[Point]) -> Option<(i128, Point, Point)> {
    let mut best: Option<(i128, Point, Point)> = None;
    for &pa in a {
        for &pb in b {
            let (dx, dy) = ((pa.x - pb.x) as i128, (pa.y - pb.y) as i128);
            let d = dx * dx + dy * dy;
            if best.is_none_or(|(bd, ..)| d < bd) {
                best = Some((d, pa, pb));
            }
        }
    }
    best
}

/// Joins the islands of one net into a spanning tree of rats, shortest first.
pub(crate) fn join(net: NetId, islands: &[(usize, Vec<Point>)], out: &mut Vec<Rat>) {
    // Prim's algorithm over islands; the cost of joining two is their closest pad pair. Each
    // island left keeps its nearest joined one. Of equal distances the first island counts.
    let mut left: Vec<usize> = (1..islands.len()).collect();
    let mut nearest: Vec<Option<(i128, usize, Point, Point)>> = vec![None; islands.len()];
    let mut from = 0;
    while !left.is_empty() {
        for &to in &left {
            if let Some((d, a, b)) = closest(&islands[from].1, &islands[to].1)
                && nearest[to].is_none_or(|(nd, n, ..)| (d, from) < (nd, n))
            {
                nearest[to] = Some((d, from, a, b));
            }
        }
        let next = left.iter().filter_map(|&to| nearest[to].map(|n| (n, to))).min_by_key(|((d, n, ..), to)| (*d, *n, *to));
        let Some(((_, _, a, b), to)) = next else { break };
        out.push(Rat { net, a, b });
        left.retain(|&l| l != to);
        from = to;
    }
}

fn lines(board: &Board, before: Option<&Board>) -> Vec<Rat> {
    let cx = Ctx::flatten(board, &[]);
    let objs = &cx.objs;
    let mut uf = cx.copper_islands();
    for (i, k) in before.map(|b| refilled(&cx, b)).unwrap_or_default() {
        uf.union(i, k);
    }
    let mut uf = cx.touching(uf);
    spanning(cx.pad_islands(&mut uf).into_iter().filter_map(|(root, i)| Some((root, objs[i].net?, objs[i].geo.bbox.centre()))))
}

/// The lines that join the islands of each net, from each pad's island, net and centre.
pub(crate) fn spanning(pads: impl Iterator<Item = (usize, NetId, Point)>) -> Vec<Rat> {
    // Per net, the pad centres of each island; and where in the net's list an island is.
    let mut nets: HashMap<NetId, Vec<(usize, Vec<Point>)>> = HashMap::new();
    let mut places: HashMap<(NetId, usize), usize> = HashMap::new();
    for (root, net, at) in pads {
        let list = nets.entry(net).or_default();
        match places.get(&(net, root)) {
            Some(&k) => list[k].1.push(at),
            None => {
                places.insert((net, root), list.len());
                list.push((root, vec![at]));
            }
        }
    }
    let mut nets: Vec<_> = nets.into_iter().collect();
    nets.sort_by_key(|(n, _)| *n);
    let mut out = vec![];
    for (net, islands) in nets {
        join(net, &islands, &mut out);
    }
    out
}
