//! The bare board in 3D: the outline extruded to the stackup thickness with its cutouts and
//! holes, solder mask on both faces, copper under the mask, exposed copper in its finish, and
//! silkscreen.

mod planar;

use cad_mesh::Mesh;
use coppercraft_geom::{Coord, Point, pt};
use coppercraft_model::expansion::{self, MASK_GROWTH};
use coppercraft_model::pcb::{self, Kind, Layer, RegionKind};
use coppercraft_shapes::{Copper, Place};
use solidcraft_viewport::Rgb;

use crate::geo::{self, Builder, Contour, Shapes, mm};

/// What a piece of the board is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    /// The laminate: its edges and the walls of unplated holes.
    Core,
    Mask,
    /// Copper seen through the mask.
    CoveredCopper,
    /// Copper left bare by the mask, in the surface finish.
    Finish,
    /// The plating inside plated holes.
    Plating,
    Silk,
}

/// The board's colours from its fab spec. Bare copper is gold whatever the finish.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub core: Rgb,
    pub mask: Rgb,
    pub covered: Rgb,
    pub finish: Rgb,
    pub silk: Rgb,
}

impl Look {
    pub fn of(b: &pcb::Board) -> Look {
        let fab = b.fab.clone().unwrap_or_else(|| pcb::FabSpec { finish: "HASL lead-free".into(), mask: "Green".into(), silk: "White".into(), rules: None });
        let mask = match fab.mask.to_ascii_lowercase() {
            m if m.contains("black") => Rgb(28, 30, 30),
            m if m.contains("red") => Rgb(170, 28, 30),
            m if m.contains("blue") => Rgb(20, 60, 150),
            m if m.contains("white") => Rgb(236, 236, 232),
            m if m.contains("yellow") => Rgb(220, 190, 30),
            m if m.contains("purple") => Rgb(88, 40, 120),
            m if m.contains("none") => Rgb(196, 170, 110),
            _ => Rgb(26, 110, 52),
        };
        let lighter = |c: Rgb, k: f64| {
            let f = |v: u8| (f64::from(v) + (255.0 - f64::from(v)) * k).round() as u8;
            Rgb(f(c.0), f(c.1), f(c.2))
        };
        let silk = match fab.silk.to_ascii_lowercase() {
            s if s.contains("black") => Rgb(24, 24, 24),
            s if s.contains("yellow") => Rgb(230, 210, 60),
            _ => Rgb(246, 246, 242),
        };
        Look { core: Rgb(196, 178, 128), mask, covered: lighter(mask, 0.34), finish: Rgb(226, 186, 92), silk }
    }

    pub fn colour(&self, m: Material) -> Rgb {
        match m {
            Material::Core => self.core,
            Material::Mask => self.mask,
            Material::CoveredCopper => self.covered,
            Material::Finish | Material::Plating => self.finish,
            Material::Silk => self.silk,
        }
    }
}

/// Heights of the layers over each face, mm: copper, then mask, then silk, each a little proud
/// of the one below so nothing fights for the same depth.
pub const COPPER: f64 = 0.035;
pub const MASK: f64 = 0.015;
pub const COVERED: f64 = 0.045;
pub const SILK: f64 = 0.055;

/// The board's flat shapes, nm.
pub struct Flat {
    /// The laminate: outline less cutouts and holes.
    pub board: Shapes,
    /// Every hole (drilled and slots), plated or not.
    pub holes: Vec<(Contour, bool)>,
    /// Per side (top, bottom): copper, mask openings and silk.
    pub copper: [Shapes; 2],
    pub openings: [Shapes; 2],
    pub silk: [Shapes; 2],
}

fn outline(b: &pcb::Board) -> Vec<Point> {
    let pts = coppercraft_render::outline_points(b);
    if pts.len() > 2 {
        return pts;
    }
    let r = coppercraft_render::board_extent(b);
    if r.is_empty() {
        return vec![pt(0, 0), pt(10_000_000, 0), pt(10_000_000, 10_000_000), pt(0, 10_000_000)];
    }
    let m = 2_000_000;
    vec![pt(r.min.x - m, r.min.y - m), pt(r.max.x + m, r.min.y - m), pt(r.max.x + m, r.max.y + m), pt(r.min.x - m, r.max.y + m)]
}

/// Board outline with routed cutouts, before subtracting the drill holes.
fn outline_shape(b: &pcb::Board) -> Shapes {
    let mut edge = vec![];
    geo::polygon(&outline(b), &[], &mut edge);
    let cut: Vec<Contour> = coppercraft_render::cutout_points(b).iter().map(|c| geo::ring(c, true)).collect();
    geo::minus(&geo::union(&edge), &geo::union(&cut))
}

/// The contours a primitive covers on its layer, `grow` wider all round.
fn contours(k: &Kind, bottom_pad: bool, grow: Coord, out: &mut Vec<Contour>) {
    let g = grow as f64;
    match k {
        Kind::Track { a, b, width, .. } => geo::capsule(*a, *b, *width as f64 / 2.0 + g, out),
        Kind::Arc { arc, width, .. } => {
            for w in arc.flatten(geo::TOL as Coord).windows(2) {
                geo::capsule(w[0], w[1], *width as f64 / 2.0 + g, out);
            }
        }
        Kind::Via(v) => out.push(geo::circle((v.at.x as f64, v.at.y as f64), v.diameter as f64 / 2.0 + g)),
        Kind::Pad(p) => {
            let (shape, size) = match p.bottom {
                Some(b) if bottom_pad => b,
                _ => (p.shape, p.size),
            };
            let size = pt(size.x + 2 * grow, size.y + 2 * grow);
            out.push(geo::ring(&coppercraft_render::pad_outline(p.at, p.angle, shape, size), true));
        }
        Kind::Fill { a, b, angle, .. } => {
            let c = pt((a.x + b.x) / 2, (a.y + b.y) / 2);
            let size = pt((b.x - a.x).abs() + 2 * grow, (b.y - a.y).abs() + 2 * grow);
            out.push(geo::ring(&coppercraft_render::pad_outline(c, *angle, pcb::PadShape::Rect, size), true));
        }
        Kind::Region { polygon, .. } => geo::polygon(&polygon.outline, &polygon.holes, out),
        Kind::Pour(p) => p.fill.iter().for_each(|f| geo::polygon(&f.outline, &f.holes, out)),
        Kind::Text(t) if !t.font.is_stroke() => coppercraft_shapes::font::board_outline(t).iter().for_each(|f| geo::polygon(&f.outline, &f.holes, out)),
        Kind::Text(t) => {
            for (a, b) in coppercraft_shapes::font::board_text(t) {
                geo::capsule(a, b, t.stroke as f64 / 2.0 + g, out);
            }
        }
        Kind::Dimension(d) => d.shapes().iter().for_each(|s| contours(s, bottom_pad, grow, out)),
    }
}

/// A drilled hole's outline: a circle, or a slot `slot` long along the pad's angle.
fn hole(at: Point, angle: f64, h: &pcb::Hole) -> Contour {
    let (r, (a, b)) = (h.diameter as f64 / 2.0, coppercraft_shapes::hole_ends(at, angle, h));
    if a == b {
        return geo::circle((at.x as f64, at.y as f64), r);
    }
    let mut out = vec![];
    geo::capsule(a, b, r, &mut out);
    out.pop().unwrap_or_default()
}

/// On a large board the top and bottom have independent clipping and triangulation work.
fn on_both_sides<T: Send>(work: usize, build: impl Fn(usize) -> T + Sync) -> [T; 2] {
    if work < 4_096 || std::thread::available_parallelism().map_or(1, |n| n.get()) < 2 {
        return [build(0), build(1)];
    }
    std::thread::scope(|scope| {
        let top = scope.spawn(|| build(0));
        let bottom = build(1);
        [top.join().unwrap(), bottom]
    })
}

impl Flat {
    pub fn of(b: &pcb::Board) -> Flat {
        Self::flatten(b, false).0
    }

    fn flatten(b: &pcb::Board, display: bool) -> (Flat, [Option<Shapes>; 2]) {
        let copper = b.stack.copper_count().max(2);
        let last = (copper - 1) as u8;
        let prims = coppercraft_render::primitives(&expansion::applied(b));
        let stack = Copper::of(b);
        let mut holes = vec![];
        let mut cu: [Vec<Contour>; 2] = [vec![], vec![]];
        let mut open: [Vec<Contour>; 2] = [vec![], vec![]];
        let mut silk: [Vec<Contour>; 2] = [vec![], vec![]];
        let side_of = |l: Layer| match l {
            Layer::Copper(0) => Some(0),
            Layer::Copper(n) if n == last => Some(1),
            _ => None,
        };
        for k in &prims {
            match k {
                Kind::Pad(p) => {
                    if let Some(h) = &p.hole {
                        holes.push((hole(p.at, p.angle, h), h.plated));
                    }
                    match p.layer {
                        Layer::TopSolder => contours(k, false, 0, &mut open[0]),
                        Layer::BottomSolder => contours(k, true, 0, &mut open[1]),
                        _ => {}
                    }
                    for on in stack.pad(p, Place::FREE).filter(|on| on.here && on.size.x > 0 && on.size.y > 0) {
                        let Some(s) = stack.side(on.at) else { continue };
                        if stack.has_pad(p, &on, &[]) {
                            contours(k, s == 1, 0, &mut cu[s]);
                        }
                        if !p.expansion.tented.on(s, false) {
                            contours(k, s == 1, p.expansion.mask.unwrap_or(MASK_GROWTH), &mut open[s]);
                        }
                    }
                }
                Kind::Via(v) => {
                    holes.push((geo::circle((v.at.x as f64, v.at.y as f64), v.hole as f64 / 2.0), true));
                    let mut ends = [false; 2];
                    for l in [v.from, v.to] {
                        if let Some(s) = side_of(l) {
                            ends[s] = true;
                        }
                    }
                    if v.from == Layer::MultiLayer || v.to == Layer::MultiLayer || ends == [false; 2] {
                        ends = [true; 2];
                    }
                    let grow = v.mask.expansion.unwrap_or(MASK_GROWTH);
                    for (s, on) in ends.into_iter().enumerate() {
                        if on {
                            contours(k, false, 0, &mut cu[s]);
                            if v.mask.open.on(s, false) && v.diameter + 2 * grow > 0 {
                                contours(k, false, grow, &mut open[s]);
                            }
                        }
                    }
                }
                Kind::Region { kind: RegionKind::BoardCutout | RegionKind::Cutout | RegionKind::KeepOut, .. } => {}
                _ => {
                    let l = coppercraft_render::layer_of(k);
                    for (s, cu) in cu.iter_mut().enumerate() {
                        if l == Layer::MultiLayer || side_of(l) == Some(s) {
                            contours(k, false, 0, cu);
                        }
                    }
                    match l {
                        Layer::TopSolder => contours(k, false, 0, &mut open[0]),
                        Layer::BottomSolder => contours(k, false, 0, &mut open[1]),
                        Layer::TopOverlay => contours(k, false, 0, &mut silk[0]),
                        Layer::BottomOverlay => contours(k, false, 0, &mut silk[1]),
                        _ => {}
                    }
                }
            }
        }
        let drilled: Vec<Contour> = holes.iter().map(|(c, _)| c.clone()).collect();
        let board = geo::minus(&outline_shape(b), &geo::union(&drilled));
        let work = cu.iter().chain(&open).chain(&silk).flatten().map(Vec::len).sum();
        let [(top_cu, top_mask, top_silk, top_surface), (bottom_cu, bottom_mask, bottom_silk, bottom_surface)] =
            on_both_sides(work, |s| {
                let side = |cs: &[Contour]| geo::and(&geo::union(cs), &board);
                let openings = side(&open[s]);
                let (silk, surface) = if display && silk[s].len() >= 4_096 {
                    let (silk, surface) = planar::surfaces(&board, &openings, &silk[s]);
                    (silk, Some(surface))
                } else {
                    (geo::minus(&side(&silk[s]), &openings), None)
                };
                (side(&cu[s]), openings, silk, surface)
            });
        let flat = Flat {
            copper: [top_cu, bottom_cu], openings: [top_mask, bottom_mask],
            silk: [top_silk, bottom_silk], holes, board,
        };
        (flat, [top_surface, bottom_surface])
    }
}

/// The bare board's meshes by material, in mm, the bottom face at z = 0 and the top at
/// `thickness`.
pub fn meshes(flat: &Flat, thickness: f64) -> Vec<(Material, Mesh)> {
    meshes_with(flat, &[None, None], thickness, Builder::prism)
}

pub(crate) fn display_meshes(board: &pcb::Board, thickness: f64) -> Vec<(Material, Mesh)> {
    let (flat, surface) = Flat::flatten(board, true);
    meshes_with(&flat, &surface, thickness, Builder::display_prism)
}

fn meshes_with(
    flat: &Flat, surface: &[Option<Shapes>; 2], thickness: f64,
    prism: fn(&mut Builder, &Shapes, f64, f64),
) -> Vec<(Material, Mesh)> {
    let t = thickness;
    let mut core = Builder::default();
    // The laminate's faces are hidden under the mask everywhere but in mask openings off
    // copper; its edge and unplated hole walls show.
    prism(&mut core, &flat.board, 0.0, t);
    let mut plating = Builder::default();
    for (c, plated) in &flat.holes {
        if *plated {
            // The barrel's inside, facing into the hole (material on its left going clockwise),
            // 5 um inside the laminate's own hole wall so the two never share a depth.
            if c.len() < 3 {
                continue;
            }
            let n = c.len() as f64;
            let (cx, cy) = (c.iter().map(|p| p.x as f64).sum::<f64>() / n, c.iter().map(|p| p.y as f64).sum::<f64>() / n);
            let inset: Contour = c.iter().map(|p| {
                let (dx, dy) = (p.x as f64 - cx, p.y as f64 - cy);
                let k = (1.0 - 5_000.0 / dx.hypot(dy).max(10_000.0)).max(0.5);
                geo::Ip::new((cx + dx * k).round() as i64, (cy + dy * k).round() as i64)
            }).collect();
            plating.ring_wall(&ring_ccw(inset, false), -COPPER, t + COPPER);
        }
    }
    let work = flat.board.iter().chain(flat.openings.iter().flatten()).chain(flat.copper.iter().flatten())
        .chain(flat.silk.iter().flatten()).flatten().map(Vec::len).sum();
    let [mut top, bottom] = on_both_sides(work, |s| {
        let up = s == 0;
        let z = |d: f64| if up { t + d } else { -d };
        let mut mask = Builder::default();
        let mut covered = Builder::default();
        let mut finish = Builder::default();
        let mut silk = Builder::default();
        if let Some(regions) = &surface[s] {
            mask.subdivided_face(regions, z(MASK), up);
        } else {
            let face_mask = geo::minus(&flat.board, &flat.openings[s]);
            mask.subdivided_face(&face_mask, z(MASK), up);
        }
        let bare = geo::and(&flat.copper[s], &flat.openings[s]);
        prism(&mut finish, &bare, if up { t } else { -COPPER }, if up { t + COPPER } else { 0.0 });
        let under = geo::minus(&flat.copper[s], &flat.openings[s]);
        covered.subdivided_face(&under, z(COVERED), up);
        silk.flat(&flat.silk[s], z(SILK), up);
        [mask, covered, finish, silk]
    });
    for (top, bottom) in top.iter_mut().zip(bottom) {
        top.merge(bottom);
    }
    let [mask, covered, finish, silk] = top;
    let mut out = vec![];
    for (m, b) in [(Material::Core, core), (Material::Mask, mask), (Material::CoveredCopper, covered), (Material::Finish, finish), (Material::Plating, plating), (Material::Silk, silk)] {
        if !b.is_empty() {
            out.push((m, b.mesh));
        }
    }
    out
}

/// A contour turned to wind counter-clockwise or not.
fn ring_ccw(mut c: Contour, ccw: bool) -> Contour {
    let a: f64 = (0..c.len()).map(|i| {
        let (p, q) = (c[i], c[(i + 1) % c.len()]);
        p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64
    }).sum();
    if (a > 0.0) != ccw {
        c.reverse();
    }
    c
}

/// The board thickness in mm (1.6 mm when the stack says nothing).
pub fn thickness(b: &pcb::Board) -> f64 {
    let t = mm(b.thickness());
    if t > 0.05 { t } else { 1.6 }
}
