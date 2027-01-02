//! The ratsnest: per net, the shortest set of lines that joins the copper islands holding its
//! pads (a minimum spanning tree between islands, each line between the nearest copper of the
//! two: see [`ends`]).

use super::*;
use ends::{End, Island, closest};

mod ends;

/// One unrouted connection: a line from the copper of one island to that of another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rat {
    pub net: NetId,
    pub a: Point,
    pub b: Point,
}

/// The connections still to route on a board, shortest first within each net.
pub fn ratsnest(board: &Board) -> Vec<Rat> {
    draw(&open_of(board, None, false), 0)
}

/// [`ratsnest`] with each line from a pad to a pad, for a tool that works on the pads.
pub fn pad_ratsnest(board: &Board) -> Vec<Rat> {
    draw(&open_of(board, None, true), 0)
}

/// [`ratsnest`] while a drag is under way that started at `before`. The fills on `board` are still
/// the ones of before the drag, with the old gaps in them, so what has moved inside a pour of its
/// own net counts as joined to the nearest piece of it, as it will be once the pour is filled again.
pub fn ratsnest_in_drag(board: &Board, before: &Board) -> Vec<Rat> {
    draw(&open_of(board, Some(before), false), 0)
}

/// What to tell the user before `board` goes to a fab with connections still to route: how many
/// nets are open, and a few of them.
pub fn open_nets(board: &Board) -> Option<String> {
    let cx = Ctx::flatten(board, &[]);
    open_warning(&cx)
}

/// What to tell the user before `board` goes to a fab with copper of different nets touching:
/// how many places, and a few of them with their nets.
pub fn shorts(board: &Board) -> Option<String> {
    let rules = short_rules(board);
    let cx = Ctx::flatten(board, &rules);
    short_warning(&cx)
}

/// What the fab outputs warn of for `board`: its short circuits first, then its open nets, found
/// with one sweep and one [`Ctx`] for both.
pub fn fab_warnings(board: &Board) -> Vec<String> {
    let rules = short_rules(board);
    let cx = Ctx::flatten(board, &rules);
    short_warning(&cx).into_iter().chain(open_warning(&cx)).collect()
}

fn open_warning(cx: &Ctx) -> Option<String> {
    let board = cx.board;
    let mut nets: Vec<NetId> = draw(&open_with(cx, None, false), 0).into_iter().map(|r| r.net).collect();
    nets.dedup();
    let named: Vec<&str> = nets.iter().take(5).map(|n| board.net_name(*n).unwrap_or("?")).collect();
    let more = if nets.len() > 5 { format!(" and {} more", nets.len() - 5) } else { String::new() };
    (!nets.is_empty()).then(|| format!("{} net(s) are not fully connected: {}{more}. A board made from these files has those connections open: route them (pcb.drc lists each place), then make the files again", nets.len(), named.join(", ")))
}

fn short_warning(cx: &Ctx) -> Option<String> {
    let board = cx.board;
    let mut found = cx.faults(TOUCH as Coord, false);
    found.retain(|v| v.kind == Kind::Short);
    if found.is_empty() {
        return None;
    }
    names::rewrite(board, &mut found);
    let waivers = board.options.as_ref().map(|o| o.waivers.as_slice()).unwrap_or_default();
    let mut used = vec![false; waivers.len()];
    let mut active = vec![];
    for v in &found {
        let mut items: Vec<String> = v.items.iter().map(ToString::to_string).collect();
        items.sort();
        match waivers.iter().enumerate().find(|(i, w)| !used[*i] && w.accepts("short", &items, &v.message)) {
            Some((i, _)) => used[i] = true,
            None => active.push(v),
        }
    }
    if active.is_empty() {
        return None;
    }
    let wanted: std::collections::HashSet<ItemRef> = active.iter().flat_map(|v| v.items.iter().cloned()).collect();
    let mut nets: HashMap<ItemRef, &str> = HashMap::new();
    for o in &cx.objs {
        if wanted.contains(&o.key) {
            let name = o.net.and_then(|n| board.net_name(n)).unwrap_or("?");
            nets.entry(o.key.clone()).or_insert(name);
        }
    }
    let places: Vec<String> = active.iter().map(|v| {
        let (a, b) = (&v.items[0], &v.items[1]);
        format!("{} and {} at {a} / {b}", nets.get(a).copied().unwrap_or("?"), nets.get(b).copied().unwrap_or("?"))
    }).collect();
    let n = places.len();
    let more = if n > 5 { format!(" and {} more", n - 5) } else { String::new() };
    let shown: Vec<&str> = places.iter().take(5).map(String::as_str).collect();
    let what = if n == 1 { "short circuit" } else { "short circuits" };
    Some(format!("{n} {what}: {}{more}. A board made from these files has those nets joined: run the board check, fix them, then make the files again", shown.join(", ")))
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

/// Joins the islands of one net into a spanning tree of rats, shortest first.
fn join(net: NetId, islands: &[Island], out: &mut Vec<Rat>) {
    // Prim's algorithm over islands; the cost of joining two is their closest pair of ends. Each
    // island left keeps its nearest joined one. Of equal distances the first island counts.
    let mut left: Vec<usize> = (1..islands.len()).collect();
    let mut nearest: Vec<Option<(ends::Length, usize, Point, Point)>> = vec![None; islands.len()];
    let mut from = 0;
    while !left.is_empty() {
        for &to in &left {
            if let Some((d, a, b)) = closest(&islands[from], &islands[to], nearest[to].map(|n| n.0))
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

/// The joined copper of the nets of `board` that still have connections to route, as for
/// [`ratsnest`] or, with `before`, [`ratsnest_in_drag`].
pub(crate) fn open_of(board: &Board, before: Option<&Board>, pads_only: bool) -> Open {
    let cx = Ctx::flatten(board, &[]);
    open_with(&cx, before, pads_only)
}

fn open_with(cx: &Ctx, before: Option<&Board>, pads_only: bool) -> Open {
    let objs = &cx.objs;
    let mut uf = cx.copper_islands();
    for (i, k) in before.map(|b| refilled(cx, b)).unwrap_or_default() {
        uf.union(i, k);
    }
    let mut uf = cx.touching(uf);
    let pads: Vec<(usize, NetId)> = cx.pad_islands(&mut uf).into_iter().filter_map(|(root, i)| Some((root, objs[i].net?))).collect();
    let copper = objs.iter().enumerate().filter(|(_, o)| o.net.is_some() && (o.is_pad || !pads_only));
    spanning(&pads, copper.map(|(i, o)| (uf.find(i), o.net, o.owner, cx.infos[o.info].kind, o.is_pad, bit(cx.copper.0[o.layer]), &o.geo)))
}

/// One piece of copper for [`spanning`]: its island, net, object, kind, whether it is a pad,
/// the [`bit`] of its layer, and its shape.
pub(crate) type Piece<'a> = (usize, Option<NetId>, usize, ObjectKind, bool, u64, &'a Geo);

/// Each net that has islands to join: where a line may end on each of them, with the layers that
/// place is on. Which layers are shown changes the lines and nothing here.
pub(crate) type Open = std::collections::BTreeMap<NetId, Vec<Vec<(End, u64)>>>;

/// The bit of a copper layer in a set of layers.
pub(crate) fn bit(layer: Layer) -> u64 {
    match layer {
        Layer::Copper(n) => 1 << (n % 64),
        _ => 0,
    }
}

/// The lines that join the islands of each net of `open`, each ending on copper that is not only
/// on `hidden` layers where its island has some.
pub(crate) fn draw<'a>(open: impl IntoIterator<Item = (&'a NetId, &'a Vec<Vec<(End, u64)>>)>, hidden: u64) -> Vec<Rat> {
    let mut out = vec![];
    for (&net, islands) in open {
        let islands: Vec<Island> = islands
            .iter()
            .map(|ends| {
                // A line into empty space says nothing: end on what can be seen, where something can.
                let any = ends.iter().any(|e| e.1 & !hidden != 0);
                Island::new(ends.iter().filter(|e| !any || e.1 & !hidden != 0).map(|e| e.0).collect())
            })
            .collect();
        join(net, &islands, &mut out);
    }
    out
}

/// The ends found on one island: the object each is of, and the layers it is on.
type Found = Vec<(usize, End, u64)>;

/// The islands of each net that has more than one. `pads` has each pad's island and net, in the
/// order of the pads; `copper` the pieces in the order of their objects.
pub(crate) fn spanning<'a>(pads: &[(usize, NetId)], copper: impl Iterator<Item = Piece<'a>>) -> Open {
    // Per net, its islands in the order their pads come, each with its ends.
    let mut places: HashMap<(NetId, usize), usize> = HashMap::new();
    let mut islands: Vec<(NetId, Found)> = vec![];
    for &(root, net) in pads {
        places.entry((net, root)).or_insert_with(|| {
            islands.push((net, vec![]));
            islands.len() - 1
        });
    }
    // A net all on one island has no lines, so its copper is not looked through.
    let mut seen = std::collections::HashSet::new();
    let open: std::collections::HashSet<NetId> = islands.iter().filter(|(n, _)| !seen.insert(*n)).map(|(n, _)| *n).collect();
    places.retain(|(n, _), _| open.contains(n));
    for (root, net, owner, kind, pad, on, geo) in copper {
        if let Some(&k) = net.and_then(|n| places.get(&(n, root))) {
            for end in End::of(kind, pad, geo) {
                // A via or a through pad is there once on each layer.
                match islands[k].1.last_mut() {
                    Some(last) if (last.0, last.1) == (owner, end) => last.2 |= on,
                    _ => islands[k].1.push((owner, end, on)),
                }
            }
        }
    }
    let mut nets = Open::new();
    for (net, ends) in islands.into_iter().filter(|(n, _)| open.contains(n)) {
        nets.entry(net).or_default().push(ends.into_iter().map(|(_, end, on)| (end, on)).collect());
    }
    nets
}

#[cfg(test)]
mod tests;
