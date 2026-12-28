//! A coarse map of a board for one pair: where on each layer the two tracks fit side by side, where
//! one of them fits on its own, and where a via does. [`crate::pair_find`] looks for a way over it.
//!
//! The map is in cells and the board is not, so a cell counts as open when some of it might be. The
//! router that lays the copper has the last word.

use crate::index::{Field, Ob, Wall};
use crate::live_pair::InteractivePair;
use coppercraft_geom::{Coord, Point, Rect, distance_to_segment, pt};

/// How much room there is in a cell. The larger wins where two obstacles meet.
pub(crate) const FREE: u8 = 0;
pub(crate) const TIGHT: u8 = 1;
pub(crate) const FULL: u8 = 2;

/// The size of a cell, and how much larger it gets at a time on a board with more than `CELLS`.
const CELL: Coord = 100_000;
const CELLS: Coord = 30_000_000;
/// How far around the two ends the map reaches, at the least.
const AROUND: Coord = 20_000_000;
/// A slanted line is drawn in pieces this long: the box around all of it is mostly empty.
const PIECE: Coord = 1_000_000;

/// One value for each cell of one layer.
pub(crate) type Sheet = Vec<u8>;

pub(crate) struct Map {
    /// The middle of the first cell.
    from: Point,
    pub cell: Coord,
    pub wide: usize,
    pub high: usize,
    /// Room for the two side by side, by layer; None for a layer that is not routed on.
    pub both: Vec<Option<Sheet>>,
    /// Room for one track.
    pub one: Vec<Option<Sheet>>,
    /// Room for one via, through every layer.
    pub via: Sheet,
}

impl Map {
    pub fn cells(&self) -> usize {
        self.wide * self.high
    }

    pub fn at(&self, i: usize) -> Point {
        self.from + pt((i % self.wide) as Coord * self.cell, (i / self.wide) as Coord * self.cell)
    }

    /// The cell a point is in; the nearest one for a point off the map.
    pub fn cell_of(&self, p: Point) -> usize {
        let on = |v: Coord, n: usize| ((v + self.cell / 2).div_euclid(self.cell)).clamp(0, n as Coord - 1) as usize;
        on(p.y - self.from.y, self.high) * self.wide + on(p.x - self.from.x, self.wide)
    }

    /// The cell `x` to the right of and `y` above `i`, if it is on the map.
    pub fn beside(&self, i: usize, x: i64, y: i64) -> Option<usize> {
        let (x, y) = ((i % self.wide) as i64 + x, (i / self.wide) as i64 + y);
        (x >= 0 && y >= 0 && x < self.wide as i64 && y < self.high as i64).then(|| y as usize * self.wide + x as usize)
    }

    /// The cells whose middle is within `r` of the middle of `i`.
    pub fn disc(&self, i: usize, r: Coord) -> impl Iterator<Item = usize> + '_ {
        let n = r / self.cell;
        (-n..=n).flat_map(move |y| (-n..=n).filter(move |x| x * x + y * y <= n * n).filter_map(move |x| self.beside(i, x, y)))
    }

    /// Draw everything `f` keeps clear of on its layer.
    fn draw(&self, f: &Field, sheet: &mut Sheet) {
        let all = Rect::new(self.at(0), self.at(self.cells() - 1));
        for k in f.ix.near(f.layer, all.inflate(f.width + f.ix.max_gap)) {
            let Some(gap) = f.wants(k) else { continue };
            self.grow(&f.ix.obs[k], (gap + f.width / 2) as f64, sheet);
        }
    }

    /// Draw one obstacle with `need` around it kept clear.
    fn grow(&self, o: &Ob, need: f64, sheet: &mut Sheet) {
        let (s, half) = (&o.shape, self.cell as f64 / 2.0);
        let mut mark = |r: Rect, off: &dyn Fn(Point) -> f64| {
            let (a, b) = (self.cell_of(r.min), self.cell_of(r.max));
            for y in a / self.wide..=b / self.wide {
                for x in a % self.wide..=b % self.wide {
                    let i = y * self.wide + x;
                    if sheet[i] == FULL {
                        continue;
                    }
                    let d = off(self.at(i));
                    let room = if d < need - half { FULL } else if d < need + half { TIGHT } else { FREE };
                    sheet[i] = sheet[i].max(room);
                }
            }
        };
        let reach = (need + s.r + half) as Coord + 1;
        for &(a, b) in &s.segs {
            let d = b - a;
            let n = d.x.abs().min(d.y.abs()) / PIECE + 1;
            let at = |k: Coord| pt(a.x + d.x * k / n, a.y + d.y * k / n);
            (0..n).for_each(|k| mark(Rect::new(at(k), at(k + 1)).inflate(reach), &|p| distance_to_segment(p, a, b) - s.r));
        }
        if !s.rings.is_empty() {
            mark(s.bbox, &|p| if s.contains(p) { 0.0 } else { f64::INFINITY });
        }
    }
}

impl InteractivePair {
    /// The map of the board around `ends`, with a cell right on the first of them.
    pub(crate) fn map(&self, ends: [Point; 2]) -> Map {
        let ix = &self.r.ix;
        let board = ix.world.edges.iter().map(|e| Rect::new(e.0, e.1)).reduce(|a, b| a.union(b));
        let near = Rect::new(ends[0], ends[1]).inflate(AROUND.max(ends[0].distance(ends[1]) as Coord));
        let r = board.map_or(near, |b| Rect { min: pt(near.min.x.max(b.min.x), near.min.y.max(b.min.y)), max: pt(near.max.x.min(b.max.x), near.max.y.min(b.max.y)) });
        let layers: Vec<bool> = ix.world.layers.iter().map(|&l| crate::signal(&self.r.board, l).is_ok()).collect();
        let many = layers.iter().filter(|l| **l).count().max(1) as Coord;
        let size = |c: Coord| [(ends[0].x - r.min.x).max(0) / c, (r.max.x - ends[0].x).max(0) / c, (ends[0].y - r.min.y).max(0) / c, (r.max.y - ends[0].y).max(0) / c];
        let mut cell = CELL;
        let count = |c: Coord| { let [a, b, d, e] = size(c); (a + b + 1) * (d + e + 1) * many };
        while count(cell) > CELLS {
            cell += CELL / 4;
        }
        let [left, right, down, up] = size(cell);
        let (wide, high) = ((left + right + 1) as usize, (down + up + 1) as usize);
        let mut map = Map { from: ends[0] - pt(left * cell, down * cell), cell, wide, high, both: vec![], one: vec![], via: vec![] };
        let nets = [Some(self.pair.pos), Some(self.pair.neg)];
        let gone = |o: &Ob| self.gone(o) || nets.contains(&o.net) && o.info.is_some();
        let pushed: &[Wall] = &[];
        let draw = |f: &Field, sheet: &mut Sheet| map.draw(f, sheet);
        let (mut both, mut one, mut via) = (vec![], vec![], vec![FREE; wide * high]);
        for (l, routed) in layers.into_iter().enumerate() {
            let sheet = |width: Coord| {
                let mut s = vec![FREE; wide * high];
                draw(&Field::new(ix, l, width, &self.r.infos[l], nets[0], &gone, pushed), &mut s);
                s
            };
            let (w, gap) = self.sizes(l);
            both.push(routed.then(|| sheet(2 * w + gap)));
            one.push(routed.then(|| sheet(w)));
            draw(&Field::new(ix, l, self.via.0, &self.via_infos[0], nets[0], &gone, pushed), &mut via);
        }
        (map.both, map.one, map.via) = (both, one, via);
        map
    }
}
