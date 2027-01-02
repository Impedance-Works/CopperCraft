//! The ratsnest of a board that is being edited: only the nets of what changed are worked out
//! again, and during a drag the copper that stays still is joined up once, not at every step.
//! The answer is always the one [`ratsnest`] or [`ratsnest_in_drag`] gives.

use super::*;
use super::connected::{Piece, join_copies, join_touching, whole};
use super::rats::{Open, bit, draw, nearest_piece, open_of, spanning};
use coppercraft_model::Shared;

/// The ratsnest of the last board asked for, and what helps to work out the next one.
#[derive(Default)]
pub struct LiveRats {
    board: Option<Board>,
    lines: Vec<Rat>,
    /// Whether [`Self::board`] was worked out as a drag, and then the nets of what had moved,
    /// when that is known.
    drag: bool,
    /// The board the drag started from, which [`Self::lines`] are for while one is under way.
    base: Option<Board>,
    moved: Option<HashSet<NetId>>,
    still: Option<Still>,
    /// The joined copper [`Self::lines`] are drawn from.
    open: Open,
    /// The layers a line is not to end on, as [`bit`]s, see [`Self::hide`].
    hidden: u64,
    /// How often the copper that stays still has been joined up, and all of a board's.
    #[cfg(test)]
    built: usize,
    #[cfg(test)]
    joined_all: usize,
}

/// The copper of some nets that the objects of `moving` leave where it is, already joined up.
struct Still {
    board: Board,
    nets: HashSet<NetId>,
    /// The ids of the items and parts left out.
    moving: HashSet<Id>,
    copper: Vec<Patch>,
    uf: Uf,
    /// The places in `copper` of each layer and net.
    near: HashMap<(usize, NetId), Vec<usize>>,
    unplated: HashSet<usize>,
}

/// One piece of copper on one layer.
struct Patch {
    /// The place of its item among the board's, then those of each part.
    owner: usize,
    layer: usize,
    net: NetId,
    geo: Geo,
    pad: bool,
    kind: ObjectKind,
}

impl Patch {
    fn pour(&self) -> bool {
        self.kind == ObjectKind::Polygon
    }
}

/// What differs between two boards that agree in everything but their items and parts.
struct Changed {
    ids: HashSet<Id>,
    nets: HashSet<NetId>,
}

/// The nets an item can put copper on.
fn nets_of(item: &Item) -> impl Iterator<Item = NetId> {
    let own = match &item.kind {
        pcb::Kind::Pad(p) => p.net,
        pcb::Kind::Pour(p) => p.net,
        _ => None,
    };
    item.net.into_iter().chain(own)
}

/// Whether `a` and `b` have the same objects in the same order, each taking `places` of the pieces
/// of copper. A shared object is not looked into: on a big board nearly all are.
fn placed_alike<T>(a: &[Shared<T>], b: &[Shared<T>], places: impl Fn(&T) -> (Id, usize)) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Shared::same(x, y) || places(x) == places(y))
}

/// Adds what differs between `a` and `b` to `out`. False when the objects they share come in
/// another order, which can change which of two equal lines is drawn.
fn differing<'a, T: PartialEq>(a: &'a [Shared<T>], b: &'a [Shared<T>], id: impl Fn(&T) -> Id, mut nets: impl FnMut(&T), ids: &mut HashSet<Id>) -> bool {
    if placed_alike(a, b, |x| (id(x), 1)) {
        for (x, y) in a.iter().zip(b).filter(|(x, y)| x != y) {
            ids.insert(id(x));
            nets(x);
            nets(y);
        }
        return true;
    }
    let old: HashMap<Id, &Shared<T>> = a.iter().map(|x| (id(x), x)).collect();
    let new: HashSet<Id> = b.iter().map(|x| id(x)).collect();
    for y in b {
        let x = old.get(&id(y));
        if x.is_none_or(|x| *x != y) {
            ids.insert(id(y));
            x.into_iter().for_each(|x| nets(x));
            nets(y);
        }
    }
    for x in a.iter().filter(|x| !new.contains(&id(x))) {
        ids.insert(id(x));
        nets(x);
    }
    let kept = a.iter().map(|x| id(x)).filter(|i| new.contains(i));
    kept.eq(b.iter().map(|y| id(y)).filter(|i| old.contains_key(i)))
}

fn changed(a: &Board, b: &Board) -> Option<Changed> {
    let (mut ids, mut nets) = (HashSet::new(), HashSet::new());
    let same = differing(&a.items, &b.items, |i| i.id, |i| nets.extend(nets_of(i)), &mut ids)
        && differing(&a.components, &b.components, |c| c.id, |c| nets.extend(c.footprint.items.iter().flat_map(nets_of)), &mut ids);
    (same && a.same_but_parts(b)).then_some(Changed { ids, nets })
}

/// The places on `b` ([`Patch::owner`]) of what is not in `left_out`, in order.
fn places(b: &Board, left_out: &HashSet<Id>) -> Vec<usize> {
    let sizes = b.items.iter().map(|i| (i.id, 1)).chain(b.components.iter().map(|c| (c.id, c.footprint.items.len())));
    let (mut at, mut out) = (0, vec![]);
    for (id, size) in sizes {
        if !left_out.contains(&id) {
            out.extend(at..at + size);
        }
        at += size;
    }
    out
}

/// The copper of `nets` that the items and parts `wanted` picks make, with which of its owners
/// are holes that are not plated.
fn copper(b: &Board, nets: &HashSet<NetId>, wanted: impl Fn(Id) -> bool) -> (Vec<Patch>, HashSet<usize>) {
    let mut cx = Ctx::new(b, &[]);
    // The place on the board of each item `cx` was given.
    let mut places = vec![];
    let mut place = 0;
    let mut take = |cx: &mut Ctx, item: &Item, xf: Place, comp: Option<&Component>, picked: bool| {
        if picked && nets_of(item).any(|n| nets.contains(&n)) {
            places.push(place);
            cx.item(item, xf, comp);
        }
        place += 1;
    };
    for item in &b.items {
        take(&mut cx, item, Place::FREE, None, wanted(item.id));
    }
    for comp in &b.components {
        let picked = wanted(comp.id);
        for item in &comp.footprint.items {
            take(&mut cx, item, Place::of(comp), Some(comp), picked);
        }
    }
    let unplated = cx.unplated.iter().map(|&o| places[o]).collect();
    let infos = &cx.infos;
    let out = cx.objs.into_iter().filter_map(|o| {
        let net = o.net.filter(|n| nets.contains(n))?;
        Some(Patch { owner: places[o.owner], layer: o.layer, net, kind: infos[o.info].kind, geo: o.geo, pad: o.is_pad })
    });
    (out.collect(), unplated)
}

/// Joins the pieces of `copper` that are one object, such as a via on several layers, and those
/// that touch. Numbers in `uf` start at `from`.
fn join_up(uf: &mut Uf, copper: &[Patch], from: usize, unplated: &HashSet<usize>) {
    join_copies(uf, copper.iter().enumerate().filter(|(_, c)| whole(c.kind) && !unplated.contains(&c.owner)).map(|(i, c)| (c.owner, from + i)));
    join_touching(uf, copper.iter().enumerate().map(|(i, c)| Piece { at: from + i, layer: c.layer, group: c.net, geo: &c.geo }).collect());
}

impl Still {
    fn new(b: &Board, nets: HashSet<NetId>, moving: HashSet<Id>) -> Still {
        let (copper, unplated) = copper(b, &nets, |id| !moving.contains(&id));
        let mut uf = Uf::new(copper.len());
        join_up(&mut uf, &copper, 0, &unplated);
        let mut near: HashMap<(usize, NetId), Vec<usize>> = HashMap::new();
        for (i, c) in copper.iter().enumerate() {
            near.entry((c.layer, c.net)).or_default().push(i);
        }
        Still { board: b.clone(), nets, moving, copper, uf, near, unplated }
    }

    /// Makes what is kept that of `b`, when it can be: it holds `nets`, and nothing but what was
    /// left out has changed. What was left out may have come or gone, which moves the places
    /// [`Patch::owner`] goes by.
    fn follow(&mut self, b: &Board, nets: &HashSet<NetId>) -> bool {
        if !(nets.is_subset(&self.nets) && changed(&self.board, b).is_some_and(|c| c.ids.is_subset(&self.moving))) {
            return false;
        }
        if !(placed_alike(&self.board.items, &b.items, |i| (i.id, 1)) && placed_alike(&self.board.components, &b.components, |c| (c.id, c.footprint.items.len()))) {
            let (old, new) = (places(&self.board, &self.moving), places(b, &self.moving));
            let now = |place: usize| new[old.binary_search(&place).expect("the place of something that stays")];
            self.copper.iter_mut().for_each(|c| c.owner = now(c.owner));
            self.unplated = self.unplated.iter().map(|&o| now(o)).collect();
        }
        self.board = b.clone();
        true
    }

    /// The lines of the nets on `b`. With `dragged`, the objects in it count as joined to the
    /// pours they are in ([`ratsnest_in_drag`]).
    fn open(&self, b: &Board, dragged: Option<&HashSet<Id>>) -> Open {
        let layers = Copper::of(b).0;
        let (moved, mut unplated) = copper(b, &self.nets, |id| self.moving.contains(&id));
        unplated.extend(&self.unplated);
        let still = self.copper.len();
        let all = |i: usize| if i < still { &self.copper[i] } else { &moved[i - still] };
        let mut uf = self.uf.grown(still + moved.len());
        join_up(&mut uf, &moved, still, &unplated);
        for (i, c) in moved.iter().enumerate() {
            let box_ = c.geo.bbox.inflate(TOUCH as Coord);
            for &k in self.near.get(&(c.layer, c.net)).into_iter().flatten() {
                let s = &self.copper[k];
                if box_.intersects(&s.geo.bbox) && uf.find(k) != uf.find(still + i) && geom::touches(&c.geo, &s.geo, TOUCH) {
                    uf.union(k, still + i);
                }
            }
        }
        if let Some(dragged) = dragged {
            self.refill(b, dragged, &moved, &mut uf);
        }
        // Pads in the order the board has them.
        let mut pads: Vec<(usize, usize)> = (0..still + moved.len()).filter(|&i| all(i).pad).map(|i| (all(i).owner, i)).collect();
        pads.sort_unstable();
        let pads: Vec<(usize, NetId)> = pad_islands(&pads, &unplated, &mut uf).into_iter().map(|(root, i)| (root, all(i).net)).collect();
        // The copper in the order of the board's objects, as a ratsnest from nothing has it.
        let mut order: Vec<usize> = (0..still + moved.len()).collect();
        order.sort_by_key(|&i| all(i).owner);
        spanning(&pads, order.into_iter().map(|i| {
            let c = all(i);
            (uf.find(i), Some(c.net), c.owner, c.kind, c.pad, bit(layers[c.layer]), &c.geo)
        }))
    }

    /// What [`ratsnest_in_drag`] adds: each moved object inside a pour of its net joins the
    /// nearest piece of it.
    fn refill(&self, b: &Board, dragged: &HashSet<Id>, moved: &[Patch], uf: &mut Uf) {
        let still = self.copper.len();
        let all = |i: usize| if i < still { &self.copper[i] } else { &moved[i - still] };
        let mut ids: Vec<Id> = b.items.iter().map(|i| i.id).collect();
        for c in &b.components {
            ids.extend(c.footprint.items.iter().map(|_| c.id));
        }
        let shifted: Vec<usize> = (0..still + moved.len()).filter(|&i| !all(i).pour() && dragged.contains(&ids[all(i).owner])).collect();
        let mut pieces: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for i in (0..still + moved.len()).filter(|&i| all(i).pour()) {
            pieces.entry(all(i).owner).or_default().push(i);
        }
        for (owner, pieces) in pieces {
            let Some(pcb::Kind::Pour(p)) = b.items.get(owner).map(|i| &i.kind) else { continue };
            let outline = Polygon::new(p.outline.clone());
            let (layer, net) = (all(pieces[0]).layer, all(pieces[0]).net);
            for &i in shifted.iter().filter(|&&i| all(i).layer == layer && all(i).net == net) {
                if outline.contains(all(i).geo.bbox.centre())
                    && let Some(k) = nearest_piece(&all(i).geo, pieces.iter().map(|&k| (k, &all(k).geo)))
                {
                    uf.union(i, k);
                }
            }
        }
    }
}

impl LiveRats {
    /// The ratsnest of `board`, worked out from nothing.
    pub fn of(board: &Board) -> LiveRats {
        LiveRats::of_hiding(board, &[])
    }

    /// [`Self::of`] with `hidden` layers, as [`Self::hide`] has them.
    pub fn of_hiding(board: &Board, hidden: &[Layer]) -> LiveRats {
        let mut out = LiveRats { hidden: hidden.iter().fold(0, |all, &l| all | bit(l)), ..Default::default() };
        out.update(board, None);
        out
    }

    /// Lines taken as those of `board`, for a test that tells kept lines from new ones.
    pub fn given(board: &Board, lines: Vec<Rat>) -> LiveRats {
        LiveRats { board: Some(board.clone()), lines, ..Default::default() }
    }

    /// The lines last worked out, when any have been.
    pub fn lines(&self) -> Option<&[Rat]> {
        self.board.as_ref().map(|_| &self.lines[..])
    }

    /// The lines of `board` itself, when they are the ones held: not those of a drag.
    pub fn lines_of(&self, board: &Board) -> Option<&[Rat]> {
        self.lines().filter(|_| !self.drag && self.board.as_ref() == Some(board))
    }

    /// Have lines end on copper that is not on these layers, where an island has such copper:
    /// they are the ones the caller does not draw.
    pub fn hide(&mut self, hidden: &[Layer]) {
        let hidden = hidden.iter().fold(0, |all, &l| all | bit(l));
        if self.hidden != hidden {
            self.hidden = hidden;
            // The copper is joined as before: only the ends to choose from change.
            self.lines = draw(&self.open, hidden);
        }
    }

    /// The ratsnest of `b`. `before` is the board as it was at the start of the drag `b` shows.
    pub fn update(&mut self, b: &Board, before: Option<&Board>) -> &[Rat] {
        // Until something has moved, the drag shows the board itself.
        let before = before.filter(|old| *old != b);
        if self.board.as_ref() == Some(b) && self.drag == before.is_some() && self.base.as_ref() == before {
            return &self.lines;
        }
        if self.base.as_ref() != before {
            self.base = before.cloned();
        }
        if self.partial(b, before).is_none() {
            self.open = open_of(b, before, false);
            self.lines = draw(&self.open, self.hidden);
            #[cfg(test)]
            {
                self.joined_all += 1;
            }
            self.still = None;
            self.moved = before.and_then(|old| changed(old, b)).map(|c| c.nets);
        }
        self.drag = before.is_some();
        self.board = Some(b.clone());
        &self.lines
    }

    /// Works out again only the nets that can differ, when the boards allow that.
    fn partial(&mut self, b: &Board, before: Option<&Board>) -> Option<()> {
        let last = self.board.as_ref()?;
        let since_last = changed(last, b)?;
        let dragged = match before {
            Some(old) => Some(changed(old, b)?),
            None => None,
        };
        let mut nets = since_last.nets;
        if self.drag {
            nets.extend(self.moved.as_ref()?);
        }
        nets.extend(dragged.iter().flat_map(|c| &c.nets));
        let moving = dragged.as_ref().map_or(&since_last.ids, |c| &c.ids);
        if !nets.is_empty() {
            if !self.still.as_mut().is_some_and(|s| moving.is_subset(&s.moving) && s.follow(b, &nets)) {
                // A preview changes now one of the things the drag touches, now another: what
                // has moved once stays left out until the drag ends.
                let mut left_out = moving.clone();
                if let Some(s) = self.still.as_ref().filter(|_| self.drag && dragged.is_some()) {
                    left_out.extend(&s.moving);
                }
                self.still = Some(Still::new(b, nets.clone(), left_out));
                #[cfg(test)]
                {
                    self.built += 1;
                }
            }
            let still = self.still.as_ref()?;
            // What is kept may cover more nets than changed: their lines come out again, the same.
            let now = still.open(b, dragged.as_ref().map(|c| &c.ids));
            self.lines.retain(|r| !still.nets.contains(&r.net));
            self.lines.extend(draw(&now, self.hidden));
            self.open.retain(|n, _| !still.nets.contains(n));
            self.open.extend(now);
            self.lines.sort_by_key(|r| r.net);
        }
        self.moved = dragged.map(|c| c.nets);
        Some(())
    }
}

#[cfg(test)]
mod tests;
