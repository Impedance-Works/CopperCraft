//! The area of a board a violation is about, for drawing and tools.

use super::geom::{Geo, distance, project};
use super::mfg::Shape;
use super::{Ctx, ItemRef, Kind, Violation};
use coppercraft_geom::{Point, distance_to_segment, pt};
use coppercraft_model::pcb::{Board, RuleKind};
use std::cell::OnceCell;
use std::collections::HashMap;

type Shapes = HashMap<ItemRef, Vec<(usize, Geo)>>;

struct Sides {
    silk: Shapes,
    mask: Shapes,
}

/// Closed outlines of the place violations are about, built once for a board.
pub struct Areas<'a> {
    board: &'a Board,
    copper: OnceCell<Shapes>,
    sides: OnceCell<Sides>,
    holes: OnceCell<Shapes>,
}

impl<'a> Areas<'a> {
    /// The areas of `board`'s violations, ready to answer for each one.
    pub fn new(board: &'a Board) -> Areas<'a> {
        Areas { board, copper: OnceCell::new(), sides: OnceCell::new(), holes: OnceCell::new() }
    }

    /// Closed outlines of the place `v` is about, in board nanometres; empty when its kind has no area, such as an unrouted net.
    pub fn of(&self, v: &Violation) -> Vec<Vec<Point>> {
        let (Some(ra), Some(rb)) = (v.items.first(), v.items.get(1)) else { return Vec::new() };
        let (a_map, b_map): (&Shapes, &Shapes) = match v.kind {
            Kind::Clearance | Kind::Short | Kind::ParallelSegment => {
                let m = self.copper();
                (m, m)
            }
            Kind::MaskSliver => {
                let m = &self.sides().mask;
                (m, m)
            }
            Kind::SilkToSilk => {
                let m = &self.sides().silk;
                (m, m)
            }
            Kind::SilkToSolderMask => {
                let o = self.sides();
                (&o.silk, &o.mask)
            }
            Kind::HoleToHole => {
                let m = self.holes();
                (m, m)
            }
            _ => return Vec::new(),
        };
        let Some((d, a, b)) = closest(a_map.get(ra).map(Vec::as_slice), b_map.get(rb).map(Vec::as_slice), v.at) else { return Vec::new() };
        let slack = (d.abs() / 2.0).max(50_000.0);
        let limit = (d + a.r + b.r).max(0.0) + slack;
        let reach = d.abs() + a.r + b.r + 2_000_000.0;
        let sa = near_segments(a, v.at, reach);
        let sb = near_segments(b, v.at, reach);
        let mut points = vec![];
        edge_points(a, &sa, &sb, limit, &mut points);
        edge_points(b, &sb, &sa, limit, &mut points);
        let hull = coppercraft_model::outline::hull(&[points]);
        (hull.len() >= 3).then_some(vec![hull]).unwrap_or_default()
    }

    fn copper(&self) -> &Shapes {
        self.copper.get_or_init(|| {
            let cx = Ctx::flatten(self.board, &[]);
            shapes(cx.objs.into_iter().map(|o| (o.key, o.layer, o.geo)))
        })
    }

    fn sides(&self) -> &Sides {
        self.sides.get_or_init(|| {
            let mut rules = super::effective_rules(self.board);
            for r in rules.iter_mut().filter(|r| super::silent(r) && r.kind() != RuleKind::DiffPairsRouting) {
                r.set_enabled(false);
            }
            let cx = Ctx::new(self.board, &rules);
            let outer = cx.outer(self.board);
            Sides { silk: side_shapes(outer.silk), mask: side_shapes(outer.mask) }
        })
    }

    fn holes(&self) -> &Shapes {
        self.holes.get_or_init(|| {
            let cx = Ctx::new(self.board, &[]);
            shapes(cx.drills().into_iter().map(|d| (d.key, 0, d.geo)))
        })
    }
}

fn shapes(entries: impl Iterator<Item = (ItemRef, usize, Geo)>) -> Shapes {
    let mut out = Shapes::new();
    for (key, layer, geo) in entries {
        out.entry(key).or_default().push((layer, geo));
    }
    out
}

fn side_shapes(lists: [Vec<Shape>; 2]) -> Shapes {
    let mut out = Shapes::new();
    for (side, list) in lists.into_iter().enumerate() {
        for shape in list {
            out.entry(shape.key).or_default().push((side, shape.geo));
        }
    }
    out
}

/// The pair of shapes on one layer whose distance matches `at`, or else the closest.
fn closest<'m>(a: Option<&'m [(usize, Geo)]>, b: Option<&'m [(usize, Geo)]>, at: Point) -> Option<(f64, &'m Geo, &'m Geo)> {
    let (a, b) = (a?, b?);
    let mut best: Option<(f64, &Geo, &Geo)> = None;
    for (la, ga) in a {
        for (lb, gb) in b {
            if la != lb {
                continue;
            }
            let (d, p) = distance(ga, gb);
            if !d.is_finite() {
                continue;
            }
            if p == at {
                return Some((d, ga, gb));
            }
            if best.as_ref().is_none_or(|x| d < x.0) {
                best = Some((d, ga, gb));
            }
        }
    }
    best
}

/// Segments of `g` that come within `reach` of `at`.
fn near_segments(g: &Geo, at: Point, reach: f64) -> Vec<(Point, Point)> {
    g.segs.iter().copied().filter(|&(p, q)| distance_to_segment(at, p, q) <= reach).collect()
}

fn point_at((a, b): (Point, Point), t: f64) -> Point {
    let (ax, ay) = (a.x as f64, a.y as f64);
    pt((ax + (b.x as f64 - ax) * t).round() as i64, (ay + (b.y as f64 - ay) * t).round() as i64)
}

/// The edge of `seg`'s copper at `t`, moved toward the nearest point on `other`.
fn edge_point(seg: (Point, Point), t: f64, r: f64, other: (Point, Point)) -> Point {
    let p = point_at(seg, t);
    let (_, (qx, qy)) = project(p, other.0, other.1);
    let (dx, dy) = (qx - p.x as f64, qy - p.y as f64);
    let len = dx.hypot(dy);
    if len == 0.0 || r == 0.0 {
        p
    } else {
        pt((p.x as f64 + dx / len * r).round() as i64, (p.y as f64 + dy / len * r).round() as i64)
    }
}

fn edge_points(from: &Geo, segs: &[(Point, Point)], other: &[(Point, Point)], limit: f64, out: &mut Vec<Point>) {
    for &sa in segs {
        for &sb in other {
            if sa.0 == sa.1 {
                if project(sa.0, sb.0, sb.1).0 > limit {
                    continue;
                }
                let p = sa.0;
                out.push(edge_point(sa, 0.0, from.r, sb));
                if from.r > 0.0 {
                    let r = from.r.round() as i64;
                    out.extend([pt(p.x + r, p.y), pt(p.x - r, p.y), pt(p.x, p.y + r), pt(p.x, p.y - r)]);
                }
                continue;
            }
            let f = |t: f64| project(point_at(sa, t), sb.0, sb.1).0;
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..40 {
                let m1 = lo + (hi - lo) / 3.0;
                let m2 = hi - (hi - lo) / 3.0;
                if f(m1) <= f(m2) {
                    hi = m2;
                } else {
                    lo = m1;
                }
            }
            let t = (lo + hi) / 2.0;
            if f(t) > limit {
                continue;
            }
            let left = if f(0.0) <= limit {
                0.0
            } else {
                let (mut lo, mut hi) = (0.0, t);
                for _ in 0..30 {
                    let m = (lo + hi) / 2.0;
                    if f(m) <= limit {
                        hi = m;
                    } else {
                        lo = m;
                    }
                }
                hi
            };
            let right = if f(1.0) <= limit {
                1.0
            } else {
                let (mut lo, mut hi) = (t, 1.0);
                for _ in 0..30 {
                    let m = (lo + hi) / 2.0;
                    if f(m) <= limit {
                        lo = m;
                    } else {
                        hi = m;
                    }
                }
                lo
            };
            out.push(edge_point(sa, left, from.r, sb));
            out.push(edge_point(sa, right, from.r, sb));
        }
    }
}
