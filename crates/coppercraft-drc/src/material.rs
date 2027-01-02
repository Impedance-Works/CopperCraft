//! Where the board's material is: inside its outline and in no cutout.

use super::*;

type Seg = (Point, Point);

/// The outline and each cutout as straight pieces, to test points against.
pub(crate) struct Material {
    outline: Vec<Seg>,
    cutouts: Vec<Vec<Seg>>,
}

fn segs<'e>(edges: impl IntoIterator<Item = &'e Edge>) -> Vec<Seg> {
    let mut segs = vec![];
    for e in edges {
        match e {
            Edge::Line { a, b } => segs.push((*a, *b)),
            Edge::Arc { arc } => segs.extend(arc.flatten(ARC_TOLERANCE).windows(2).map(|w| (w[0], w[1]))),
        }
    }
    segs
}

impl Material {
    pub fn of(board: &Board) -> Material {
        let ring = |o: &Vec<Point>| (0..o.len()).map(|k| (o[k], o[(k + 1) % o.len()])).collect();
        // Board cutout regions, placed in the editor or held by a footprint, are edges too.
        let cutouts = board.cutouts.iter().map(segs).chain(shapes::cutouts(board).iter().map(ring)).collect();
        Material { outline: segs(&board.outline), cutouts }
    }

    /// Every piece of the board's edge.
    pub fn edges(&self) -> Vec<Seg> {
        self.outline.iter().chain(self.cutouts.iter().flatten()).copied().collect()
    }

    /// Tells whether a point is off the board. An outline or cutout that is not closed has no
    /// inside, so it calls nothing off the board.
    pub fn off(&self) -> impl Fn(Point) -> bool + use<> {
        let outline = closed(&self.outline);
        let cutouts: Vec<Vec<Seg>> = self.cutouts.iter().filter_map(|c| closed(c)).collect();
        move |p| outline.as_ref().is_some_and(|o| !inside(o, p)) || cutouts.iter().any(|c| inside(c, p))
    }
}

/// The pieces, each once, if they make closed loops: wherever one ends another starts (within
/// 10 um, as a flattened arc's ends are rounded).
fn closed(segs: &[Seg]) -> Option<Vec<Seg>> {
    let mut seen = HashSet::new();
    let once: Vec<Seg> = segs.iter().copied().filter(|&(a, b)| a != b && !seen.contains(&(b, a)) && seen.insert((a, b))).collect();
    let mut ends: HashMap<Point, usize> = HashMap::new();
    for p in once.iter().flat_map(|(a, b)| [a, b]) {
        *ends.entry(*p).or_default() += 1;
    }
    let loose: Vec<Point> = ends.iter().filter(|(_, n)| !n.is_multiple_of(2)).map(|(p, _)| *p).collect();
    (!once.is_empty() && loose.iter().all(|p| loose.iter().any(|q| q != p && q.distance(*p) <= 10_000.0))).then_some(once)
}

/// Whether `p` is inside closed loops: a ray from it crosses them an odd number of times,
/// whatever order the pieces are kept in.
fn inside(segs: &[Seg], p: Point) -> bool {
    let crosses = |(a, b): &&Seg| (a.y > p.y) != (b.y > p.y) && (p.x as f64) < a.x as f64 + (p.y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64;
    segs.iter().filter(crosses).count() % 2 == 1
}
