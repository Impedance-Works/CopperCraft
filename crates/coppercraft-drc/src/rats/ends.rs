//! Where a ratsnest line may end, and the closest two such places of two islands. Lines end at a
//! pad or via centre, or anywhere along the middle of a track or arc. Pours, fills and regions
//! join copper up but no line ends on one: one end of a big plane says nothing about where to route.

use super::*;

/// A place a line may end: a point (`a == b`) or any point of a straight piece of track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct End {
    pub a: Point,
    pub b: Point,
}

impl End {
    pub fn at(p: Point) -> End {
        End { a: p, b: p }
    }

    /// The ends one piece of copper offers.
    pub fn of(kind: ObjectKind, pad: bool, geo: &Geo) -> impl Iterator<Item = End> + '_ {
        let centre = (pad || kind == ObjectKind::Via).then(|| End::at(geo.bbox.centre()));
        let along = matches!(kind, ObjectKind::Track | ObjectKind::Arc) && !pad;
        centre.into_iter().chain(geo.segs.iter().filter(move |_| along).map(|&(a, b)| End { a, b }))
    }

    fn bounds(&self) -> Rect {
        Rect::new(self.a, self.b)
    }

    /// The point of this nearest to `p`.
    fn nearest(&self, p: Point) -> Point {
        if self.a == self.b {
            return self.a;
        }
        let q = geom::project(p, self.a, self.b).1;
        pt(q.0.round() as Coord, q.1.round() as Coord)
    }
}

/// How good a line is: one of no length (copper of two layers lying over each other, which would
/// not be seen) comes after every other, then the shorter the better.
pub(crate) type Length = (bool, i128);

/// A line between two islands: its length, which of each island's ends it uses, and its points.
/// Of two equally long lines the one with the earlier ends is taken.
type Line = (Length, usize, usize, Point, Point);

fn length(a: Point, b: Point) -> Length {
    let (dx, dy) = ((a.x - b.x) as i128, (a.y - b.y) as i128);
    (a == b, dx * dx + dy * dy)
}

/// The best line from end `i` to end `k`. Where two tracks cross, their ends still give one.
fn between(a: &End, i: usize, b: &End, k: usize) -> Line {
    let line = |p: Point, q: Point| (length(p, q), i, k, p, q);
    if a.a == a.b {
        return line(a.a, b.nearest(a.a));
    }
    if b.a == b.b {
        return line(a.nearest(b.a), b.a);
    }
    let tries = [line(a.a, b.nearest(a.a)), line(a.b, b.nearest(a.b)), line(a.nearest(b.a), b.a), line(a.nearest(b.b), b.b)];
    tries.into_iter().min_by_key(|l| l.0).expect("four tries")
}

fn gap(a: Rect, b: Rect) -> i128 {
    let apart = |lo: Coord, hi: Coord, l: Coord, h: Coord| (l - hi).max(lo - h).max(0) as i128;
    let (x, y) = (apart(a.min.x, a.max.x, b.min.x, b.max.x), apart(a.min.y, a.max.y, b.min.y, b.max.y));
    x * x + y * y
}

/// Islands with more ends than this get a tree; a leaf holds at most this many.
const LEAF: usize = 8;

/// The ends of one island, with a tree of boxes over them when there are many.
pub(crate) struct Island {
    ends: Vec<End>,
    bounds: Rect,
    /// A box around each node's ends. Node `n` has children `2n + 1` and `2n + 2`; a node and
    /// its children halve `order`.
    boxes: Vec<Rect>,
    order: Vec<usize>,
}

impl Island {
    pub fn new(ends: Vec<End>) -> Island {
        let bounds = ends.iter().flat_map(|e| [e.a, e.b]).collect();
        let mut island = Island { ends, bounds, boxes: vec![], order: vec![] };
        if island.ends.len() > LEAF {
            island.order = (0..island.ends.len()).collect();
            let mut order = std::mem::take(&mut island.order);
            island.split(0, &mut order);
            island.order = order;
        }
        island
    }

    /// The same ends tried one by one.
    #[cfg(test)]
    pub fn plain(ends: Vec<End>) -> Island {
        Island { boxes: vec![], order: vec![], ..Island::new(ends) }
    }

    fn split(&mut self, node: usize, part: &mut [usize]) {
        let around: Rect = part.iter().flat_map(|&i| [self.ends[i].a, self.ends[i].b]).collect();
        if self.boxes.len() <= node {
            self.boxes.resize(node + 1, Rect::EMPTY);
        }
        self.boxes[node] = around;
        if part.len() <= LEAF {
            return;
        }
        let wide = around.width() >= around.height();
        let half = part.len() / 2;
        part.select_nth_unstable_by_key(half, |&i| {
            let e = &self.ends[i];
            if wide { e.a.x + e.b.x } else { e.a.y + e.b.y }
        });
        let (low, high) = part.split_at_mut(half);
        self.split(2 * node + 1, low);
        self.split(2 * node + 2, high);
    }

    /// Betters `best` with any line from `end` to this island: `pair` measures one.
    fn search(&self, node: usize, part: &[usize], end: Rect, pair: &impl Fn(usize) -> Line, best: &mut Option<Line>) {
        // Only a box further than the best found can be passed over: an equal one may hold an
        // earlier end.
        let far = |best: &Option<Line>, away: i128| best.is_some_and(|((none, d), ..)| !none && away > d);
        if far(best, gap(self.boxes[node], end)) {
            return;
        }
        if part.len() <= LEAF {
            for &i in part {
                better(best, pair(i));
            }
            return;
        }
        let (low, high) = part.split_at(part.len() / 2);
        let mut halves = [(2 * node + 1, low), (2 * node + 2, high)];
        if gap(self.boxes[halves[1].0], end) < gap(self.boxes[halves[0].0], end) {
            halves.swap(0, 1);
        }
        for (child, part) in halves {
            self.search(child, part, end, pair, best);
        }
    }
}

fn better(best: &mut Option<Line>, found: Line) {
    if best.is_none_or(|b| (found.0, found.1, found.2) < (b.0, b.1, b.2)) {
        *best = Some(found);
    }
}

/// The best line between two islands, as its length and its two points; `None` when every line is
/// longer than `limit`.
pub(crate) fn closest(a: &Island, b: &Island, limit: Option<Length>) -> Option<(Length, Point, Point)> {
    if limit.is_some_and(|(none, d)| !none && gap(a.bounds, b.bounds) > d) {
        return None;
    }
    // A stand-in for the limit, which any line as short replaces.
    let mut best: Option<Line> = limit.map(|l| (l, usize::MAX, usize::MAX, Point::ZERO, Point::ZERO));
    // Walk the ends of the smaller island and search the larger one.
    let swap = a.ends.len() > b.ends.len();
    let (few, many) = if swap { (b, a) } else { (a, b) };
    for (i, e) in few.ends.iter().enumerate() {
        let pair = |k: usize| if swap { between(&many.ends[k], k, e, i) } else { between(e, i, &many.ends[k], k) };
        if many.order.is_empty() {
            for k in 0..many.ends.len() {
                better(&mut best, pair(k));
            }
        } else {
            many.search(0, &many.order, e.bounds(), &pair, &mut best);
        }
    }
    best.filter(|l| l.1 != usize::MAX).map(|(d, .., p, q)| (d, p, q))
}
