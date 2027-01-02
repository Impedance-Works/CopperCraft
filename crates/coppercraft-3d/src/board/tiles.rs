//! The board's faces for the screen. The board is halved into tiles until each holds little, and
//! each tile is cut and triangulated on its own, on all cores: the work grows faster than the
//! number of points, so many small pieces are also less of it than one large one. Only the flat
//! faces are cut along the tiles; no wall is drawn there.

use std::borrow::Cow;

use coppercraft_geom::{Point, Rect};
use i_overlay::core::{fill_rule::FillRule, extract::BooleanExtractionBuffer, overlay::{Overlay, ShapeType}, overlay_rule::OverlayRule::{self, Difference, Intersect}};

use super::{COPPER, COVERED, MASK, Material, Raw, SILK, outline_shape};
use crate::geo::{Builder, Contour, Ip, Shapes};

/// Points in a tile that are not worth halving it for.
const FEW: usize = 1_500;
/// The least width of a tile that is halved, nm.
const LEAST: i64 = 200_000;

/// What each tile adds to, in this order.
const MATERIALS: [Material; 5] = [Material::Core, Material::Mask, Material::CoveredCopper, Material::Finish, Material::Silk];
type Meshes = [Builder; 5];

fn bounds(c: &[Ip]) -> Rect {
    c.iter().map(|p| Point { x: p.x, y: p.y }).collect()
}

/// A contour, or the part of it in a tile, and its bounds.
struct Part<'a>(Cow<'a, [Ip]>, Rect);

/// The contours of one layer that reach into a tile.
struct Layer<'a>(Vec<Part<'a>>);

impl<'a> Layer<'a> {
    fn of(contours: impl IntoIterator<Item = &'a Contour>) -> Layer<'a> {
        Layer(contours.into_iter().map(|c| Part(Cow::Borrowed(c), bounds(c))).collect())
    }

    fn points(&self) -> usize {
        self.0.iter().map(|p| p.0.len()).sum()
    }

    /// The layer on either side of the line at `at`, across x or across y.
    fn halves(self, across_x: bool, at: i64) -> [Layer<'a>; 2] {
        let mut out = [Layer(vec![]), Layer(vec![])];
        for part in self.0 {
            let (lo, hi) = if across_x { (part.1.min.x, part.1.max.x) } else { (part.1.min.y, part.1.max.y) };
            if hi <= at {
                out[0].0.push(part);
            } else if lo >= at {
                out[1].0.push(part);
            } else {
                for (side, out) in out.iter_mut().enumerate() {
                    let c = crop(&part.0, across_x, at, side == 1);
                    let b = bounds(&c);
                    if b.width() > 0 && b.height() > 0 {
                        out.0.push(Part(Cow::Owned(c), b));
                    }
                }
            }
        }
        out
    }
}

/// The contour on one side of a line. How often it goes round each point there stays the same.
fn crop(c: &[Ip], across_x: bool, at: i64, above: bool) -> Contour {
    let turned = |p: Ip| if across_x { p } else { Ip::new(p.y, p.x) };
    let within = |p: Ip| if above { p.x >= at } else { p.x <= at };
    let mut out = Vec::with_capacity(c.len() + 4);
    let Some(mut was) = c.last().map(|p| turned(*p)) else { return out };
    for p in c {
        let p = turned(*p);
        if within(was) != within(p) && was.x != at && p.x != at {
            // From the lower end, whichever way it runs: both sides must round to the same point.
            let (a, b) = if was.x < p.x { (was, p) } else { (p, was) };
            let y = a.y as i128 + (b.y as i128 - a.y as i128) * (at as i128 - a.x as i128) / (b.x as i128 - a.x as i128);
            out.push(turned(Ip::new(at, y as i64)));
        }
        if within(p) {
            out.push(turned(p));
        }
        was = p;
    }
    out
}

/// What of the subject lies within the clip, and what is left of it, as asked for.
fn cut<'a, const N: usize>(subject: impl Iterator<Item = &'a [Ip]> + Clone, clip: impl Iterator<Item = &'a [Ip]> + Clone, rules: [OverlayRule; N]) -> [Shapes; N] {
    if subject.clone().next().is_none() || rules == [Intersect; N] && clip.clone().next().is_none() {
        return [const { vec![] }; N];
    }
    let mut o = Overlay::<i64>::new(subject.clone().chain(clip.clone()).map(<[Ip]>::len).sum());
    subject.for_each(|c| o.add_contour(c, ShapeType::Subject));
    clip.for_each(|c| o.add_contour(c, ShapeType::Clip));
    if N == 1 {
        return rules.map(|rule| o.overlay(rule, FillRule::NonZero));
    }
    let graph = o.build_graph_view(FillRule::NonZero);
    let mut buffer = BooleanExtractionBuffer::default();
    rules.map(|rule| graph.as_ref().map(|g| g.extract_shapes(rule, &mut buffer)).unwrap_or_default())
}

fn of<'b>(layer: &'b Layer) -> impl Iterator<Item = &'b [Ip]> + Clone {
    layer.0.iter().map(|p| &*p.0)
}

fn rings(shapes: &Shapes) -> impl Iterator<Item = &[Ip]> + Clone {
    shapes.iter().flatten().map(|c| &c[..])
}

struct Tile<'a> {
    at: Rect,
    outline: Layer<'a>,
    drills: Layer<'a>,
    /// Copper, mask openings and silk of the top and the bottom.
    sides: [[Layer<'a>; 3]; 2],
    /// Whether silk is cut away from mask openings.
    cut_silk: bool,
}

impl<'a> Tile<'a> {
    fn halves(self, across_x: bool, at: i64) -> (Tile<'a>, Tile<'a>) {
        let (mut a, mut b) = (self.at, self.at);
        if across_x { (a.max.x, b.min.x) = (at, at) } else { (a.max.y, b.min.y) = (at, at) }
        let half = |l: Layer<'a>| l.halves(across_x, at);
        let ([o0, o1], [d0, d1]) = (half(self.outline), half(self.drills));
        let [[[c0, c1], [m0, m1], [s0, s1]], [[e0, e1], [n0, n1], [t0, t1]]] = self.sides.map(|s| s.map(half));
        let cut_silk = self.cut_silk;
        (Tile { at: a, outline: o0, drills: d0, sides: [[c0, m0, s0], [e0, n0, t0]], cut_silk }, Tile { at: b, outline: o1, drills: d1, sides: [[c1, m1, s1], [e1, n1, t1]], cut_silk })
    }

    fn build(self, thickness: f64, out: &mut Vec<Meshes>) {
        if self.outline.0.is_empty() {
            return;
        }
        let points = self.sides.iter().flatten().chain([&self.outline, &self.drills]).map(Layer::points).sum::<usize>();
        let (w, h) = (self.at.width(), self.at.height());
        if points <= FEW || w.max(h) < LEAST {
            out.push(self.meshes(thickness));
            return;
        }
        let mid = if w >= h { self.at.min.x + w / 2 } else { self.at.min.y + h / 2 };
        // Off any likely grid, so an edge of the board never lies along the line.
        let (a, b) = self.halves(w >= h, mid.div_euclid(1_000) * 1_000 + 137);
        let mut more = vec![];
        rayon::join(|| a.build(thickness, out), || b.build(thickness, &mut more));
        out.append(&mut more);
    }

    /// The laminate, and on each side the mask, the copper under it, the silk and the bare copper.
    fn shapes(&self) -> (Shapes, [[Shapes; 4]; 2]) {
        let [laminate] = cut(of(&self.outline), of(&self.drills), [Difference]);
        let sides = self.sides.each_ref().map(|[copper, openings, legend]| {
            let [open, masked] = cut(rings(&laminate), of(openings), [Intersect, Difference]);
            let within = |layer, area| {
                let [part] = cut(of(layer), rings(area), [Intersect]);
                part
            };
            let silk_area = if self.cut_silk { &masked } else { &laminate };
            let (covered, silk, bare) = (within(copper, &masked), within(legend, silk_area), within(copper, &open));
            [masked, covered, silk, bare]
        });
        (laminate, sides)
    }

    fn meshes(&self, t: f64) -> Meshes {
        let mut out = Meshes::default();
        let [core, mask, covered, finish, silk] = &mut out;
        let (laminate, sides) = self.shapes();
        let line = |a: Ip, b: Ip| a.x == b.x && (a.x == self.at.min.x || a.x == self.at.max.x) || a.y == b.y && (a.y == self.at.min.y || a.y == self.at.max.y);
        core.slab(&laminate, 0.0, t, line);
        for (s, [masked, under, legend, bare]) in sides.iter().enumerate() {
            let up = s == 0;
            let z = |d: f64| if up { t + d } else { -d };
            mask.flat(masked, z(MASK), up);
            covered.flat(under, z(COVERED), up);
            silk.flat(legend, z(SILK), up);
            finish.slab(bare, if up { t } else { -COPPER }, if up { t + COPPER } else { 0.0 }, line);
        }
        out
    }
}

/// The meshes of the whole board but its plating.
pub(super) fn meshes(b: &coppercraft_model::pcb::Board, raw: &Raw, thickness: f64) -> Vec<(Material, Builder)> {
    let outline = outline_shape(b);
    let outline = Layer::of(outline.iter().flatten());
    let at = outline.0.iter().fold(Rect::EMPTY, |a, p| a.union(p.1));
    if at.is_empty() {
        return vec![];
    }
    let side = |s: usize| [&raw.copper[s], &raw.openings[s], &raw.silk[s]].map(Layer::of);
    let mut tiles = vec![];
    // Larger than the board, so no edge of the board is taken for one of a tile.
    let at = Rect { min: Point { x: at.min.x - 1_000, y: at.min.y - 1_000 }, max: Point { x: at.max.x + 1_000, y: at.max.y + 1_000 } };
    Tile { at, outline, drills: Layer::of(raw.holes.iter().map(|h| &h.0)), sides: [side(0), side(1)], cut_silk: !b.silk_over_mask }.build(thickness, &mut tiles);
    joined(tiles)
}

/// Each material's tiles as one mesh.
fn joined(tiles: Vec<Meshes>) -> Vec<(Material, Builder)> {
    use rayon::prelude::*;
    let mut each: [Vec<Builder>; 5] = Default::default();
    for t in tiles {
        t.into_iter().zip(&mut each).for_each(|(b, all)| all.push(b));
    }
    MATERIALS.into_iter().zip(each).collect::<Vec<_>>().into_par_iter().map(|(m, all)| (m, Builder::join(all))).collect()
}

#[cfg(test)]
mod tests {
    use super::super::meshes as whole;
    use super::*;
    use crate::board::{Flat, display_meshes, thickness};
    use crate::geo;

    /// Up, down and wall area by material, mm², and how much of it faces away from its normal.
    fn areas(all: &[(Material, cad_mesh::Mesh)]) -> Vec<(Material, [f64; 4])> {
        all.iter().map(|(m, mesh)| {
            let mut sum = [0.0; 4];
            for t in &mesh.triangles {
                let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
                let (u, v, n) = (b - a, c - a, mesh.normals[t[0] as usize]);
                let turned = [u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x].map(|d| d / 2.0);
                let size = turned.iter().map(|d| d * d).sum::<f64>().sqrt();
                sum[if n.z > 0.5 { 0 } else if n.z < -0.5 { 1 } else { 2 }] += size;
                if turned[0] * n.x + turned[1] * n.y + turned[2] * n.z < 0.0 {
                    sum[3] += size;
                }
            }
            (*m, sum)
        }).collect()
    }

    /// No surface lost, doubled or turned at the tiles' edges, and no wall along them.
    #[test]
    fn tiles_show_the_same_surfaces_as_the_whole_board() {
        let board = crate::tests::usb_board();
        let t = thickness(&board);
        let raw = Raw::of(&board);
        let points = raw.copper.iter().chain(&raw.openings).chain(&raw.silk).flatten().map(Vec::len).sum::<usize>();
        assert!(points > 4 * FEW, "{points} points make too few tiles to test");
        let (tiled, whole) = (areas(&display_meshes(&board, t)), areas(&whole(&Flat::of(&board), t)));
        assert_eq!(tiled.len(), whole.len());
        for ((m, a), (n, b)) in tiled.iter().zip(&whole) {
            assert_eq!(m, n);
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3), "{m:?}: {a:?} but the whole board has {b:?}");
        }
    }

    /// The tiles cover what the whole board does, to the nanometre, where their edges cross a
    /// cutout, a drill, mask openings, copper and silk.
    #[test]
    fn tiles_joined_are_the_whole_board() {
        let ring = |x0, y0, x1, y1| -> Contour { [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Ip::new(x, y)).to_vec() };
        let hole = |x0, y0, x1, y1| -> Contour { ring(x0, y0, x1, y1).into_iter().rev().collect() };
        let board = vec![vec![ring(-80, -80, 80, 80), hole(28, 28, 61, 62)]];
        let drills = vec![vec![ring(-50, 30, -40, 44)]];
        let copper = vec![vec![ring(-70, -60, 70, 10), hole(-20, -40, 20, -10)], vec![ring(20, 5, 75, 70)]];
        let openings = vec![vec![ring(-31, -29, 17, 24)], vec![ring(50, 50, 90, 75)]];
        let silk = vec![vec![ring(-91, -51, 91, 51), hole(-65, -50, -55, -28)], vec![ring(-69, 47, 78, 56)]];

        let laminate = geo::minus(&board, &drills);
        let (open, masked) = (geo::and(&laminate, &openings), geo::minus(&laminate, &openings));
        let side = [masked.clone(), geo::and(&copper, &masked), geo::and(&silk, &masked), geo::and(&copper, &open)];

        let layer = |s: &'static str| Layer::of(match s { "copper" => &copper, "openings" => &openings, "silk" => &silk, "drills" => &drills, _ => &board }.iter().flatten());
        let at = Rect { min: Point { x: -100, y: -100 }, max: Point { x: 100, y: 100 } };
        let sides = [(); 2].map(|_| ["copper", "openings", "silk"].map(layer));
        let mut tiles = vec![Tile { at, outline: layer("board"), drills: layer("drills"), sides, cut_silk: true }];
        for (across_x, line) in [(true, 3), (false, 40), (true, 55), (false, -29), (true, -45), (false, 9)] {
            tiles = tiles.into_iter().flat_map(|t| {
                let (lo, hi) = if across_x { (t.at.min.x, t.at.max.x) } else { (t.at.min.y, t.at.max.y) };
                if lo < line && line < hi { let (a, b) = t.halves(across_x, line); vec![a, b] } else { vec![t] }
            }).collect();
        }
        assert_eq!(tiles.len(), 16);

        let shapes: Vec<_> = tiles.iter().map(Tile::shapes).collect();
        let same = |what: &str, parts: Vec<&Shapes>, whole: &Shapes| {
            let joined = geo::union(&parts.into_iter().flatten().flatten().cloned().collect::<Vec<_>>());
            assert!(!whole.is_empty() && geo::op(&joined, whole, OverlayRule::Xor).is_empty(), "{what}");
        };
        same("laminate", shapes.iter().map(|s| &s.0).collect(), &laminate);
        for s in 0..2 {
            for (i, what) in ["mask", "covered copper", "silk", "bare copper"].into_iter().enumerate() {
                same(what, shapes.iter().map(|t| &t.1[s][i]).collect(), &side[i]);
            }
        }
    }

    #[test]
    fn both_sides_of_a_line_meet_at_the_same_points() {
        let c: Contour = [(0, 0), (1_000, 333), (700, 901), (-13, 500)].map(|(x, y)| Ip::new(x, y)).to_vec();
        for across_x in [true, false] {
            let on = |above| {
                let mut p: Vec<_> = crop(&c, across_x, 400, above).into_iter().filter(|p| if across_x { p.x == 400 } else { p.y == 400 }).map(|p| (p.x, p.y)).collect();
                p.sort_unstable();
                p
            };
            assert_eq!(on(false).len(), 2);
            assert_eq!(on(false), on(true));
        }
    }
}
