//! The pour order: where a new pour goes, pours that can never fill because higher ones cover
//! them, and order changes that leave the pours they do not reach up to date.

use super::*;
use coppercraft_model::Shared;
use coppercraft_model::pcb::NetId;
use geo::{Bounds, area, op};

mod inner;
pub use inner::inner_first;

/// Less area than this is rounding, not copper (nm²: a square of 10 µm).
const NOTHING: f64 = 1e8;

/// A pour that can never fill: pours of other nets above it cover its whole outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub id: Id,
    /// The pours that cover it, in pour order: one where one covers it all. Moved above the last
    /// of them it can fill.
    pub by: Vec<Id>,
}

/// A pour's outline on its copper layer.
struct Area<'a> {
    id: Id,
    /// Its place among the board's items.
    item: usize,
    layer: usize,
    net: Option<NetId>,
    pour: &'a coppercraft_model::pcb::Pour,
    shape: Shapes,
    bounds: Bounds,
}

impl Area<'_> {
    fn joins(&self, o: &Area) -> bool {
        self.net.is_some() && self.net == o.net
    }

    /// Whether `o` lies in the room `wide`, `gap` round this one.
    fn reaches(&self, wide: &Shapes, gap: Coord, o: &Area) -> bool {
        o.layer == self.layer && o.bounds.meets(&self.bounds.grow(gap)) && o.shape.iter().any(|g| geo::overlaps(g, wide))
    }

    fn holds(&self, o: &Area) -> bool {
        self.bounds.has(o.bounds.lo) && self.bounds.has(o.bounds.hi) && nothing(&op(&o.shape, &self.shape, OverlayRule::Difference))
    }
}

fn nothing(s: &Shapes) -> bool {
    s.iter().map(area).sum::<f64>() < NOTHING
}

/// The item indexes of the board's pours, by order number alone and then by place on the board.
fn numbered(board: &Board) -> Vec<usize> {
    let mut v: Vec<(u32, usize)> = board.items.iter().enumerate().filter_map(|(i, it)| match &it.kind {
        Kind::Pour(p) => Some((p.order, i)),
        _ => None,
    }).collect();
    v.sort_unstable();
    v.into_iter().map(|x| x.1).collect()
}

/// The item indexes of the board's pours in the order they fill, which every reader of the pour
/// order goes by: [`numbered`], but a pour that lies inside others of other nets (see [`around`]) comes just
/// before the first of them.
pub(crate) fn sequence(board: &Board) -> Vec<usize> {
    let all = numbered(board);
    let mut within = vec![vec![]; board.items.len()];
    // In order, so that those inside one pour keep theirs.
    let around = around(board, &all);
    for i in &all {
        for o in around.get(i).into_iter().flatten() {
            within[*o].push(*i);
        }
    }
    within_first(&all, &within)
}

/// `all`, but with those in `within` of each one just before it. By item index, as `within` is.
fn within_first(all: &[usize], within: &[Vec<usize>]) -> Vec<usize> {
    fn put(i: usize, within: &[Vec<usize>], done: &mut [bool], out: &mut Vec<usize>) {
        if !std::mem::replace(&mut done[i], true) {
            within[i].iter().for_each(|k| put(*k, within, done, out));
            out.push(i);
        }
    }
    let (mut done, mut out) = (vec![false; within.len()], Vec::with_capacity(all.len()));
    all.iter().for_each(|i| put(*i, within, &mut done, &mut out));
    out
}

/// A pour on a layer: its item index, drawn outline and box.
type Drawn<'a> = (usize, &'a [Point], Bounds);

/// The pours of `all` on each copper layer that is no internal plane, in the order of `all`.
fn drawn<'a>(board: &'a Board, all: &[usize]) -> BTreeMap<usize, Vec<Drawn<'a>>> {
    let layers = Copper::of(board);
    let mut by_layer: BTreeMap<usize, Vec<Drawn>> = BTreeMap::new();
    for &i in all {
        if let Kind::Pour(p) = &board.items[i].kind && let Some(l) = layers.pos(p.layer) && !matches!(layers.0[l], Layer::Plane(_)) && !p.outline.is_empty() {
            by_layer.entry(l).or_default().push((i, &p.outline, geo::bounds(geo::polygon(std::slice::from_ref(&p.outline)).iter().flatten())));
        }
    }
    by_layer
}

/// Whether the pours at `i` and `o` take copper from each other: two of one net do not, two of no net do.
fn rival(board: &Board, i: usize, o: usize) -> bool {
    let net = |i: usize| match &board.items[i].kind {
        Kind::Pour(p) => p.net.or(board.items[i].net),
        _ => None,
    };
    i != o && (net(i).is_none() || net(i) != net(o))
}

/// Whether `q` is in what the ring `ring` fills by non-zero winding, or within `tol` of its edge.
/// Unlike the even-odd test, a self-crossing outline fills where it winds round twice.
fn near_fill(ring: &[Point], q: Point, tol: Coord) -> bool {
    let n = ring.len();
    let mut wind = 0i32;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if coppercraft_geom::distance_to_segment(q, a, b) <= tol as f64 {
            return true;
        }
        let side = (b.x - a.x) as i128 * (q.y - a.y) as i128 - (b.y - a.y) as i128 * (q.x - a.x) as i128;
        if a.y <= q.y && b.y > q.y && side > 0 {
            wind += 1;
        } else if a.y > q.y && b.y <= q.y && side < 0 {
            wind -= 1;
        }
    }
    wind != 0
}

/// The pours of `all` of other nets that each one lies wholly inside, on its layer, by their drawn
/// outlines: a repour never changes it. A pour of its own net takes nothing from it, and filled
/// before that one it could have no copper to join. Two of no net do block each other. Of two with one outline neither is inside the other. Internal planes
/// are left out: there the smaller pour takes its area whatever the order.
fn around(board: &Board, all: &[usize]) -> BTreeMap<usize, Vec<usize>> {
    let shape = |o: &[Point]| geo::union(&geo::polygon(&[o.to_vec()]));
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for pours in drawn(board, all).values() {
        let shapes: Vec<std::cell::OnceCell<Shapes>> = pours.iter().map(|_| std::cell::OnceCell::new()).collect();
        for (ii, (i, inner, small)) in pours.iter().enumerate() {
            for (oo, (o, outer, bounds)) in pours.iter().enumerate() {
                if !rival(board, *i, *o) || !bounds.has(small.lo) || !bounds.has(small.hi) {
                    continue;
                }
                // A corner outside says no at once, before any cutting.
                if !inner.iter().all(|q| near_fill(outer, *q, 20_000)) {
                    continue;
                }
                let a = shapes[ii].get_or_init(|| shape(inner));
                let b = shapes[oo].get_or_init(|| shape(outer));
                if !nothing(a) && nothing(&op(a, b, OverlayRule::Difference)) && !nothing(&op(b, a, OverlayRule::Difference)) {
                    out.entry(*i).or_default().push(*o);
                }
            }
        }
    }
    out
}

/// The pours that lie inside others of other nets on their layer, each with those around it in pour order: it
/// fills before them whatever their order numbers.
pub fn enclosed(board: &Board) -> BTreeMap<Id, Vec<Id>> {
    around(board, &sequence(board)).into_iter().map(|(i, by)| (board.items[i].id, by.into_iter().map(|o| board.items[o].id).collect())).collect()
}

/// The board's pours on copper, in the order of `items`.
fn areas(board: &Board, items: Vec<usize>) -> Vec<Area<'_>> {
    let layers = Copper::of(board);
    items.into_iter().filter_map(|i| {
        let it = &board.items[i];
        let Kind::Pour(pour) = &it.kind else { return None };
        let shape = geo::union(&geo::polygon(std::slice::from_ref(&pour.outline)));
        let bounds = geo::bounds(shape.iter().flatten().flatten());
        Some(Area { id: it.id, item: i, layer: layers.pos(pour.layer)?, net: pour.net.or(it.net), pour, shape, bounds })
    }).collect()
}

/// Pours that can never fill where they are in the order, in pour order. Looks at outlines, and at
/// fills only to leave out a pour that has copper in a gap of the one around it, and only at fills
/// that are not out of date: an older one says nothing of the order as it is now. Internal planes
/// are left out: there the smaller pour takes its area whatever the order.
pub fn blocked(board: &Board) -> Vec<Blocked> {
    let layers = Copper::of(board);
    let all = areas(board, sequence(board));
    let copper = std::cell::OnceCell::new();
    let s = Settings::from_board(board);
    let copper = || copper.get_or_init(|| flat::flatten(board, s.tolerance.max(100))).as_slice();
    let old = std::cell::OnceCell::new();
    let current = |a: &Area| !old.get_or_init(|| stale_among(board, &s, copper(), &|_| true)).contains(&a.id);
    all.iter().enumerate().filter(|(_, a)| !matches!(layers.0[a.layer], Layer::Plane(_)) && !a.shape.is_empty()).filter_map(|(i, a)| {
        // One poured and still empty takes no copper from anyone.
        let above: Vec<&Area> = all[..i].iter().filter(|b| b.layer == a.layer && b.bounds.meets(&a.bounds) && !(b.pour.poured != 0 && b.pour.fill.is_empty() && current(b))).collect();
        // A corner none of them reaches says no at once, before any cutting.
        if !a.pour.outline.iter().all(|q| above.iter().any(|b| near_fill(&b.pour.outline, *q, 20_000))) {
            return None;
        }
        let by = covering(a, &above)?;
        let gap = in_a_gap(board, a, &by, copper) && current(a) && by.iter().all(|b| current(b));
        (!gap).then(|| Blocked { id: a.id, by: by.iter().map(|b| b.id).collect() })
    }).collect()
}

/// The pours of `above` that leave `a` nothing. None when some of it stays free, or goes to
/// copper of its own net.
fn covering<'a>(a: &Area, above: &[&'a Area<'a>]) -> Option<Vec<&'a Area<'a>>> {
    let (mut left, mut by) = (a.shape.clone(), vec![]);
    for b in above {
        let rest = op(&left, &b.shape, OverlayRule::Difference);
        if (left.iter().map(area).sum::<f64>() - rest.iter().map(area).sum::<f64>()) < NOTHING {
            continue;
        }
        if a.joins(b) {
            return None;
        }
        by.push(*b);
        if nothing(&rest) {
            return Some(if b.holds(a) { vec![*b] } else { by });
        }
        left = rest;
    }
    None
}

/// Whether `a` has copper that shares nothing with that of `by`, as in a gap one leaves round an
/// island of its own. What it has over a pad, via or track of its own net is not that: a covered
/// pour keeps such a dot in the clearance round each.
fn in_a_gap<'c>(board: &Board, a: &Area, by: &[&Area], copper: impl Fn() -> &'c [flat::Cu]) -> bool {
    if a.pour.fill.is_empty() || by.iter().any(|b| b.pour.fill.is_empty()) {
        return false;
    }
    let shape = |g: &Polygon| -> Vec<Contour> { geo::polygon(&std::iter::once(g.outline.clone()).chain(g.holes.iter().cloned()).collect::<Vec<_>>()) };
    let near = |g: &&Polygon| geo::bounds(geo::polygon(std::slice::from_ref(&g.outline)).iter().flatten()).meets(&a.bounds);
    let theirs = geo::Pieces::new(by.iter().flat_map(|b| b.pour.fill.iter().filter(near).flat_map(shape)).collect());
    let free: Vec<Vec<Contour>> = a.pour.fill.iter().map(shape).filter(|g| !theirs.overlap(g)).collect();
    if free.is_empty() {
        return false;
    }
    let s = Settings::from_board(board);
    let own: Vec<&flat::Cu> = copper().iter().filter(|c| c.layer == a.layer && c.net == a.net && !c.drilled && matches!(c.role, Role::Copper | Role::Pad | Role::Via)).filter(|c| !c.item.is_some_and(|i| matches!(board.items[i].kind, Kind::Pour(_)))).collect();
    // Piece by piece, each with the copper near it only: all of a big net's at once takes seconds.
    let mut left = 0.0;
    free.iter().any(|g| {
        let (around, mut near) = (geo::bounds(g.iter().flatten()), vec![]);
        for c in &own {
            // A rim narrower than the least width of a pour is no pour either.
            c.geo.grown_near(s.min_width as f64, s.tolerance.max(100) as f64, &around, &mut near);
        }
        left += op(&geo::union(g), &geo::union(&near), OverlayRule::Difference).iter().map(area).sum::<f64>();
        left >= NOTHING
    })
}

/// Pours that lie over or beside each other on one layer, directly or by way of more of them: any
/// of them can take copper from those that fill after it.
pub struct Rivals {
    /// Those of the net asked about.
    pub own: Vec<Id>,
    /// Those of other nets that fill before the last of `own`. A later one takes nothing from them.
    pub others: Vec<Id>,
    /// Whether the others change with the board: what goes held one of them off, or what is new
    /// takes copper from one that kept another off.
    pub shift: bool,
    /// Whether a pour of a net other than the one asked about can lose copper to one more, which
    /// what goes held off.
    pub others_lose: bool,
}

/// The pours of `net` with those of other nets that can take copper from them, when the items
/// `gone` of the net go and `new` ones came, and the pours of other nets near `gone` that can take
/// copper from each other. Outlines count, not fills, which may be out of date.
/// Internal planes are left out: their pours split them by size, whatever is filled.
pub fn rivals(board: &Board, net: NetId, gone: &[Shared<Item>], new: &[Shared<Item>]) -> Vec<Rivals> {
    let layers = Copper::of(board);
    // In the order they fill, which the groups keep.
    let mut all: Vec<(usize, Area)> = areas(board, sequence(board)).into_iter().enumerate().collect();
    all.retain(|(_, a)| !matches!(layers.0[a.layer], Layer::Plane(_)) && !a.shape.is_empty());
    let own = |a: &Area| a.net == Some(net);
    let (s, book) = (Settings::from_board(board), Book::of(board));
    let tol = s.tolerance.max(100);
    let alone = |items: &[Shared<Item>]| Board { items: items.to_vec(), components: vec![], ..board.clone() };
    let (gone, new) = (alone(gone), alone(new));
    let (gone_book, new_book) = (Book::of(&gone), Book::of(&new));
    let (gone, new) = (flat::flatten(&gone, tol), flat::flatten(&new, tol));
    let on: BTreeSet<usize> = all.iter().filter(|(_, a)| own(a)).map(|(_, a)| a.layer).chain(gone.iter().map(|c| c.layer)).collect();
    all.retain(|(_, a)| on.contains(&a.layer));
    if all.iter().all(|(_, a)| own(a)) {
        return vec![];
    }
    let gap = all.iter().map(|(_, a)| book.gaps(a.item, &s).reach()).fold(s.clearance, Coord::max) + 2 * tol + 1000;
    let near = |cu: &[Cu], a: &Area, counts: &dyn Fn(&Cu) -> bool| cu.iter().filter(|c| c.layer == a.layer && counts(c)).any(|c| {
        let mut around = vec![];
        c.geo.grown_near(gap as f64, tol as f64, &a.bounds, &mut around);
        geo::union(&around).iter().any(|g| geo::overlaps(g, &a.shape))
    });
    let mut out = vec![];
    while let Some(first) = all.pop() {
        // Each with the room it can take copper from.
        let mut group = vec![(first, Shapes::new())];
        let mut next = 0;
        while next < group.len() {
            let ((_, a), mut wide) = (&group[next].0, vec![]);
            for c in a.shape.iter().flatten() {
                geo::stroke_ring(c, gap as f64, tol as f64, &mut wide);
                wide.push(c.clone());
            }
            let wide = geo::union(&wide);
            let (met, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, b)| a.reaches(&wide, gap, b));
            all = rest;
            group[next].1 = wide;
            group.extend(met.into_iter().map(|a| (a, Shapes::new())));
            next += 1;
        }
        group.sort_unstable_by_key(|((rank, _), _)| *rank);
        let last = group.iter().rposition(|((_, a), _)| own(a)).unwrap_or(0);
        let group: Vec<(Area, Shapes)> = group.into_iter().map(|((_, a), wide)| (a, wide)).collect();
        // What each pour can gain where copper of `cu` goes, and lose. One of another net fills its room.
        // One of the net may lose an island, and fills the gap it kept round a via it does not join
        // or joins by spokes. It joins all tracks and arcs of its net directly, so has no gap there.
        let went = |book: &Book, cu: &[Cu]| group.iter().map(|(a, _)| if own(a) {
            let set = &a.pour.settings;
            let apart = |c: &Cu| c.role == Role::Via && connection_for(book, c, &s.with_pour(set), set) != Connect::Direct;
            Change { more: near(cu, a, &apart), less: a.pour.remove_islands && near(cu, a, &|_| true) }
        } else {
            Change { more: near(cu, a, &|_| true), less: false }
        }).collect::<Vec<_>>();
        let (freed, cut) = (went(&gone_book, &gone), went(&new_book, &new));
        let others_lose = spread(&group, gap, freed.clone()).iter().zip(&group).any(|(less, (a, _))| *less && a.net.is_some() && !own(a));
        // New copper does the opposite.
        let both = freed.iter().zip(&cut).map(|(f, n)| Change { more: f.more || n.less, less: f.less || n.more }).collect();
        let shift = spread(&group, gap, both).iter().zip(&group).any(|(less, (a, _))| *less && own(a));
        let ids = |v: &[(Area, Shapes)], mine: bool| v.iter().filter(|(a, _)| own(a) == mine).map(|(a, _)| a.id).collect();
        out.push(Rivals { own: ids(&group, true), others: ids(&group[..last], false), shift, others_lose });
    }
    out
}

/// Whether a pour can have more copper than it had, and less.
#[derive(Clone, Copy)]
struct Change {
    more: bool,
    less: bool,
}

/// Which pours of `group`, in the order they fill and each with the room it can take copper from,
/// can lose copper to one before them, when those change as `start` says. Copper one gains the next
/// of another net loses, and the other way round; one of the same net holds an island of the next.
fn spread(group: &[(Area, Shapes)], gap: Coord, mut start: Vec<Change>) -> Vec<bool> {
    (0..group.len()).map(|i| {
        let a = &group[i].0;
        let mut got = Change { more: false, less: false };
        for (c, (b, wide)) in start[..i].iter().zip(group) {
            if (c.more || c.less) && b.reaches(wide, gap, a) {
                let c = if a.joins(b) { *c } else { Change { more: c.less, less: c.more } };
                got = Change { more: got.more || c.more, less: got.less || c.less };
            }
        }
        start[i] = Change { more: start[i].more || got.more, less: start[i].less || got.less };
        got.less
    }).collect()
}

/// Mark out of date the pours below `id` that the change of its outline from `was` reaches. Their
/// own copper follows its fill, which stays as it was until it is repoured, so nothing else would
/// say that they need a repour too.
pub fn touched(board: &mut Board, id: Id, was: &[Point]) {
    let s = Settings::from_board(board);
    let book = Book::of(board);
    let all = areas(board, sequence(board));
    let Some(i) = all.iter().position(|a| a.id == id) else { return };
    let now = &all[i].pour.outline;
    let changed = [geo::added(was, now), geo::added(now, was)].concat();
    let old: Vec<Id> = all[i + 1..].iter().filter(|b| b.layer == all[i].layer).filter(|b| {
        let gap = book.gaps(b.item, &s).to_pour(all[i].item);
        let reach: Vec<Contour> = changed.iter().flat_map(|outline| super::grown(&Polygon { outline: outline.clone(), holes: vec![] }, gap)).flat_map(|g| geo::polygon(&[g.outline])).collect();
        let reach = geo::Pieces::new(reach);
        b.shape.iter().any(|s| reach.overlap(s))
    }).map(|b| b.id).collect();
    for it in board.items.iter_mut().filter(|it| old.contains(&it.id)) {
        if let Kind::Pour(p) = &mut it.kind {
            p.poured = 0;
        }
    }
}

/// Put the new pour `id` in the order: above every other pour, or, when it encloses pours of
/// other nets, just below those, so it never keeps them from filling. One that only meets pours of its own net
/// goes just below the filled one it joins.
pub fn place(board: &mut Board, id: Id) {
    let all = areas(board, numbered(board));
    let Some(new) = all.iter().find(|a| a.id == id) else { return };
    let mut after = None;
    for q in all.iter().filter(|q| q.id != id && q.layer == new.layer && !q.joins(new)) {
        if q.holds(new) {
            break;
        }
        if new.holds(q) {
            after = Some(q.id);
        }
    }
    // Beside a filled pour of its net it fills after that one, which is then copper of its net to
    // join. Not where a pour of another net is in the way: their order decides who gives way.
    let clear = || !all.iter().any(|q| q.layer == new.layer && !q.joins(new) && q.id != id && q.bounds.meets(&new.bounds));
    if after.is_none() && new.net.is_some() && clear() {
        let drawn = [Polygon::new(new.pour.outline.clone())];
        after = all.iter().rev().find(|q| q.id != id && q.layer == new.layer && q.joins(new) && q.bounds.meets(&new.bounds) && joined::fills_join(&drawn, &q.pour.fill)).map(|q| q.id);
    }
    let ids: Vec<Id> = numbered(board).into_iter().map(|i| board.items[i].id).filter(|i| *i != id).collect();
    let was = numbers(board);
    let old = |i: Id| was.get(&i).copied().unwrap_or(0);
    let n = match after {
        Some(above) => old(above).saturating_add(1),
        None => ids.first().map_or(0, |i| old(*i).saturating_sub(1)),
    };
    let at = after.and_then(|a| ids.iter().position(|i| *i == a)).map_or(0, |i| i + 1);
    insert(board, id, n, &ids[at..]);
}

/// Put the new pour `id` at `n` in the order: before the pour that has that number, which moves
/// down with those after it as far as they are in the way.
pub fn place_at(board: &mut Board, id: Id, n: u32) {
    let was = numbers(board);
    let below: Vec<Id> = numbered(board).into_iter().map(|i| board.items[i].id).filter(|i| *i != id && was.get(i).is_some_and(|o| *o >= n)).collect();
    insert(board, id, n, &below);
}

/// Give the new pour `id` the order number `n`, and those of `below`, the pours after it, that are
/// in the way the next ones.
fn insert(board: &mut Board, id: Id, n: u32, below: &[Id]) {
    let was = numbers(board);
    let old = |i: Id| was.get(&i).copied().unwrap_or(0);
    // Those in the way: the pours after the new one on the board, and any shelved pours whose
    // numbers the new one or one it pushes reaches.
    let mut in_way: Vec<(u32, Result<Id, usize>)> = below.iter().map(|i| (old(*i), Ok(*i))).collect();
    in_way.extend(board.shelved.iter().enumerate().filter_map(|(i, it)| match &it.kind {
        Kind::Pour(p) if p.order >= n => Some((p.order, Err(i))),
        _ => None,
    }));
    in_way.sort_by_key(|x| x.0);
    let mut new = vec![(id, n)];
    let mut last = n;
    for (order, at) in in_way {
        if order > last {
            break;
        }
        last = last.saturating_add(1);
        match at {
            Ok(i) => new.push((i, last)),
            Err(i) => if let Kind::Pour(p) = &mut board.shelved[i].kind { p.order = last; },
        }
    }
    set_orders(board, &new);
}

fn numbers(board: &Board) -> BTreeMap<Id, u32> {
    board.items.iter().filter_map(|it| match &it.kind {
        Kind::Pour(p) => Some((it.id, p.order)),
        _ => None,
    }).collect()
}

/// Pour in the order `ids` (every pour on the board, once), with the order numbers in use now.
pub fn arrange(board: &mut Board, ids: &[Id]) {
    let mut free: Vec<u32> = numbers(board).into_values().collect();
    free.sort_unstable();
    let mut next = 0;
    let new: Vec<(Id, u32)> = ids.iter().zip(free).map(|(id, n)| {
        let n = n.max(next);
        next = n.saturating_add(1);
        (*id, n)
    }).collect();
    set_orders(board, &new);
}

/// Move pour `id` just above the pours that keep it from filling. Those it was blocked by, or
/// None when it is not blocked.
pub fn unblock(board: &mut Board, id: Id) -> Option<Vec<Id>> {
    let by = blocked(board).into_iter().find(|b| b.id == id)?.by;
    let mut ids = pour_ids(board);
    ids.retain(|i| *i != id);
    let at = ids.iter().position(|i| Some(i) == by.last())?;
    ids.insert(at, id);
    arrange(board, &ids);
    Some(by)
}

/// Pour the smallest outline first on every layer. Each layer keeps its places in the order.
pub fn smallest_first(board: &mut Board) {
    let mut by_layer: BTreeMap<String, Vec<(f64, Id)>> = BTreeMap::new();
    let layers = Copper::of(board);
    let ids = pour_ids(board);
    let mut slots = vec![];
    for id in &ids {
        let Some(Kind::Pour(p)) = board.items.iter().find(|i| i.id == *id).map(|i| &i.kind) else { continue };
        let layer = layers.pos(p.layer).map_or_else(|| format!("{:?}", p.layer), |n| n.to_string());
        by_layer.entry(layer.clone()).or_default().push((coppercraft_geom::ring_area(&p.outline).abs(), *id));
        slots.push(layer);
    }
    let mut sorted: BTreeMap<String, std::vec::IntoIter<(f64, Id)>> = by_layer.into_iter().map(|(l, mut v)| {
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        (l, v.into_iter())
    }).collect();
    let new: Vec<Id> = slots.iter().filter_map(|l| sorted.get_mut(l)?.next()).map(|x| x.1).collect();
    if new != ids {
        arrange(board, &new);
    }
}

/// Give pours new order numbers, without pouring. The number is part of what [`stale`] compares,
/// so a pour that was current and still has the same pours above it is stamped again: only pours
/// the change reaches go out of date.
pub fn set_orders(board: &mut Board, new: &[(Id, u32)]) {
    let was = numbers(board);
    let changed: Vec<(usize, u32)> = board.items.iter().enumerate().filter_map(|(i, it)| {
        let n = new.iter().find(|n| n.0 == it.id)?.1;
        was.get(&it.id).filter(|o| **o != n).map(|o| (i, *o))
    }).collect();
    if changed.is_empty() {
        return;
    }
    for (i, _) in &changed {
        let id = board.items[*i].id;
        if let (Kind::Pour(p), Some(n)) = (&mut board.items[*i].kind, new.iter().find(|n| n.0 == id)) {
            p.order = n.1;
        }
    }
    let s = Settings::from_board(board);
    let cu = flat::flatten(board, s.tolerance.max(100));
    let book = Book::of(board);
    let was = apart::before(board);
    let was = was.as_ref().map(Before::of);
    let by_layer = Layered::of(&cu, &book.copper);
    let fresh: Vec<(usize, u64)> = changed.iter().filter_map(|&(i, old)| {
        let Kind::Pour(p) = &board.items[i].kind else { return None };
        (p.poured != 0 && (stamp_as(&book, i, old, &p.fill, &s, &by_layer) == Some(p.poured) || was.as_ref().is_some_and(|w| w.holds(&book, i, old, &s, &by_layer)))).then(|| Some((i, stamp_in(&book, i, &p.fill, &s, &by_layer)?)))?
    }).collect();
    for (i, h) in fresh {
        if let Kind::Pour(p) = &mut board.items[i].kind {
            p.poured = h;
        }
    }
}
