//! What copper is joined: the one answer for the rule check, the ratsnest (and with it the exports
//! and the net status) and the tools that ask before they delete copper.

use super::*;

/// One piece of copper on one layer. Pieces join only within the same `group`.
pub(crate) struct Piece<'a, G> {
    /// Its number in the [`Uf`].
    pub at: usize,
    pub layer: usize,
    pub group: G,
    pub geo: &'a Geo,
}

/// Joins the `pieces` that touch: on the same layer, in the same group, and no more than [`TOUCH`]
/// apart. Import rounds to whole nanometres, so copper that meets in the file can be that far off.
pub(crate) fn join_touching<G: Ord + Copy>(uf: &mut Uf, mut pieces: Vec<Piece<G>>) {
    pieces.sort_by_key(|p| (p.layer, p.group, p.geo.bbox.min.x));
    for (k, a) in pieces.iter().enumerate() {
        let near = a.geo.bbox.inflate(TOUCH as Coord);
        for b in pieces[k + 1..].iter().take_while(|b| (b.layer, b.group) == (a.layer, a.group) && b.geo.bbox.min.x <= near.max.x) {
            if near.intersects(&b.geo.bbox) && uf.find(a.at) != uf.find(b.at) && geom::touches(a.geo, b.geo, TOUCH) {
                uf.union(a.at, b.at);
            }
        }
    }
}

/// Whether all the objects of an owner are copies of one continuous piece of copper: on several
/// layers, or an arc's chords. A pour can have separate islands, and a text's strokes and a
/// dimension's shapes are apart.
pub(crate) fn whole(kind: ObjectKind) -> bool {
    !matches!(kind, ObjectKind::Polygon | ObjectKind::Text | ObjectKind::Other)
}

/// Joins the copies of one object on several layers, such as a via's: `copies` has the owner and
/// number of each.
pub(crate) fn join_copies(uf: &mut Uf, copies: impl Iterator<Item = (usize, usize)>) {
    let mut first = HashMap::new();
    for (owner, i) in copies {
        uf.union(i, *first.entry(owner).or_insert(i));
    }
}

impl Ctx<'_> {
    /// Start with copies of one continuous primitive joined, such as a via on several layers.
    /// A pour can produce several isolated polygons, so its pieces must contact other copper.
    pub(crate) fn copper_islands(&self) -> Uf {
        let mut uf = Uf::new(self.objs.len());
        let is_whole = |o: &Obj| whole(self.infos[o.info].kind) && !self.unplated.contains(&o.owner);
        join_copies(&mut uf, self.objs.iter().enumerate().filter(|(_, o)| is_whole(o)).map(|(i, o)| (o.owner, i)));
        uf
    }

    /// `uf` with the copper of one net that touches joined.
    pub(crate) fn touching(&self, mut uf: Uf) -> Uf {
        let netted = self.objs.iter().enumerate().filter_map(|(at, o)| Some(Piece { at, layer: o.layer, group: o.net?, geo: &o.geo }));
        join_touching(&mut uf, netted.collect());
        uf
    }

    /// All the copper of each net that is joined, on any layer.
    pub(crate) fn connected(&self) -> Uf {
        self.touching(self.copper_islands())
    }

    /// One object for each island of each netted pad, pads in order. A non-plated pad has a
    /// side on each layer: the sides with nothing joined to them are left out when another has,
    /// and count as one when none has.
    pub(crate) fn pad_islands(&self, uf: &mut Uf) -> Vec<(usize, usize)> {
        let pads: Vec<_> = self.objs.iter().enumerate().filter(|(_, o)| o.is_pad && o.net.is_some()).map(|(i, o)| (o.owner, i)).collect();
        pad_islands(&pads, &self.unplated, uf)
    }
}

/// The islands of `pads`, given as owner and object, one owner's together: see [`Ctx::pad_islands`].
pub(crate) fn pad_islands(pads: &[(usize, usize)], unplated: &HashSet<usize>, uf: &mut Uf) -> Vec<(usize, usize)> {
    let mut size: HashMap<usize, usize> = HashMap::new();
    for i in 0..uf.0.len() {
        *size.entry(uf.find(i)).or_default() += 1;
    }
    let mut out = vec![];
    for sides in pads.chunk_by(|a, b| a.0 == b.0) {
        let mut roots: Vec<(usize, usize)> = sides.iter().map(|&(_, i)| (uf.find(i), i)).collect();
        if unplated.contains(&sides[0].0) && roots.iter().any(|(r, _)| size[r] > 1) {
            roots.retain(|(r, _)| size[r] > 1);
        } else {
            roots.truncate(1);
        }
        out.extend(roots);
    }
    out
}

pub(crate) struct Uf(Vec<usize>);

impl Uf {
    pub fn new(n: usize) -> Uf {
        Uf((0..n).collect())
    }
    /// This with more numbers, each alone, up to `n`.
    pub fn grown(&self, n: usize) -> Uf {
        let mut all = self.0.clone();
        all.extend(all.len()..n);
        Uf(all)
    }
    pub fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    pub fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}
