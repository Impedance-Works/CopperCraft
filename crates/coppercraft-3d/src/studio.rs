//! Studio pictures: a board photographed on a dark table under soft lights, for the Home page.
//! A small ray tracer on the CPU, so every board gets the same light, shadows and reflections
//! on any computer, with no window and no graphics card.

mod tree;

use crate::{Board3d, Material, What};
use coppercraft_model::pcb;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tree::{Tree, Tri, V};

/// How a picture is taken.
#[derive(Debug, Clone, Copy)]
pub struct Shot {
    pub width: usize,
    pub height: usize,
    /// Rays through each pixel, a power of two: more is smoother and slower.
    pub rays: u32,
    /// The board turned on the table, degrees counter-clockwise.
    pub turn: f64,
    /// The middle of the board in the picture, and the most of the picture it may fill, as parts of 1 from the top left.
    pub middle: (f64, f64),
    pub fill: (f64, f64),
    /// The board and its shadow alone, on a clear background.
    pub clear: bool,
}

impl Shot {
    /// The big picture behind the Home page: the board on the right, room for words on the left.
    pub const STAGE: Shot = Shot { width: 2400, height: 1500, rays: 16, turn: 28.0, middle: (0.62, 0.40), fill: (0.66, 0.60), clear: false };
    /// The small one in the row of boards.
    pub const CARD: Shot = Shot { width: 600, height: 384, rays: 32, turn: 26.0, middle: (0.5, 0.46), fill: (0.86, 0.78), clear: true };
}

/// A picture taken.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Straight RGBA.
    pub rgba: Vec<u8>,
    /// How much of each pixel is a track on the top of the board: where light can run.
    pub tracks: Vec<u8>,
    /// The main chip in the picture, as parts of 1 from the top left.
    pub chip: (f32, f32),
}

/// What light does on a surface.
#[derive(Clone, Copy)]
struct Surface {
    /// The colour of its scattered light.
    colour: V,
    /// Its mirror colour, looking straight at it.
    mirror: V,
    rough: f32,
    /// A clear coat over it, 0 to 1.
    coat: f32,
    track: bool,
}

impl Surface {
    fn plain(colour: V, rough: f32) -> Surface {
        Surface { colour, mirror: V(0.04, 0.04, 0.04), rough, coat: 0.0, track: false }
    }

    fn metal(mirror: V, rough: f32) -> Surface {
        Surface { colour: V::ZERO, mirror, rough, coat: 0.0, track: false }
    }
}

const GOLD: V = V(0.96, 0.66, 0.27);
const TABLE: Surface = Surface { colour: V(0.016, 0.019, 0.026), mirror: V(0.01, 0.01, 0.01), rough: 0.5, coat: 0.0, track: false };

/// Screen colour to light.
fn linear(c: crate::Rgb) -> V {
    V(f32::from(c.0), f32::from(c.1), f32::from(c.2)).map(|v| {
        let v = v / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    })
}

/// Solder mask as it looks under lights: deeper than the colours the 3D view draws.
fn mask(c: crate::Rgb) -> V {
    match (c.0, c.1, c.2) {
        (26, 110, 52) => V(0.005, 0.10, 0.04),
        (28, 30, 30) => V(0.010, 0.011, 0.013),
        (20, 60, 150) => V(0.002, 0.052, 0.23),
        (170, 28, 30) => V(0.22, 0.008, 0.01),
        (88, 40, 120) => V(0.05, 0.012, 0.11),
        (236, 236, 232) => V(0.72, 0.72, 0.70),
        _ => linear(c) * 0.75,
    }
}

fn surface(p: &crate::Piece, mask_colour: V) -> Surface {
    let coated = |colour, rough| Surface { coat: 0.7, ..Surface::plain(colour, rough) };
    match p.what {
        What::Board(Material::Core) => Surface::plain(if mask_colour.light() < 0.02 { V(0.10, 0.085, 0.06) } else { V(0.42, 0.33, 0.16) }, 0.65),
        What::Board(Material::Mask) => coated(mask_colour, 0.36),
        What::Board(Material::CoveredCopper) => {
            let colour = (mask_colour * 1.9 + V(0.006, 0.006, 0.006)).min(V(0.9, 0.9, 0.9));
            Surface { track: true, mirror: V(0.03, 0.03, 0.03) + colour * 0.25, ..coated(colour * 0.75, 0.32) }
        }
        What::Board(Material::Finish) => Surface::metal(GOLD, 0.2),
        What::Board(Material::Plating) => Surface::metal(GOLD, 0.25),
        What::Board(Material::Silk) => Surface::plain(linear(p.color).min(V(0.86, 0.86, 0.84)), 0.6),
        What::Body(_) => body(p.color),
    }
}

/// Parts by their colour: black is moulded plastic, pale grey is metal, yellow is gold.
fn body(c: crate::Rgb) -> Surface {
    let (hi, lo) = (c.0.max(c.1).max(c.2), c.0.min(c.1).min(c.2));
    if hi < 100 {
        Surface::plain((linear(c) * 0.55).max(V(0.006, 0.006, 0.006)), 0.42)
    } else if hi - lo < 22 && lo > 150 && lo < 236 {
        Surface::metal(V(0.78, 0.78, 0.80), 0.24)
    } else if c.0 > c.1 && c.1 > c.2 && c.0 > 170 && c.0 - c.2 > 70 {
        Surface::metal(V(0.95, 0.62, 0.24), 0.22)
    } else {
        Surface::plain(linear(c), 0.4)
    }
}

/// A soft box: a glowing rectangle that faces the board.
struct Light {
    at: V,
    across: V,
    up: V,
    faces: V,
    area: f32,
    glow: V,
}

impl Light {
    fn new(at: V, (w, h): (f32, f32), power: f32, colour: V) -> Light {
        let faces = (-at).unit();
        let across = V(0.0, 0.0, 1.0).cross(-faces).unit();
        let up = (-faces).cross(across);
        Light { at, across: across * w, up: up * h, faces, area: w * h, glow: colour * (power / (std::f32::consts::PI * w * h)) }
    }

    /// Carried round the table by an angle given as its cosine and sine.
    fn turned(&self, by: (f32, f32)) -> Light {
        Light { at: turned(self.at, by), across: turned(self.across, by), up: turned(self.up, by), faces: turned(self.faces, by), ..*self }
    }

    /// The light it sends towards a ray that meets it, and how far away.
    fn seen(&self, from: V, dir: V) -> Option<(f32, V)> {
        let along = dir.dot(self.faces);
        if along >= -1e-6 {
            return None;
        }
        let t = (self.at - from).dot(self.faces) / along;
        let on = from + dir * t - self.at;
        let inside = |side: V| on.dot(side).abs() <= side.dot(side) * 0.5;
        (t > 0.0 && inside(self.across) && inside(self.up)).then_some((t, self.glow))
    }
}

fn turned(v: V, (c, s): (f32, f32)) -> V {
    V(v.0 * c - v.1 * s, v.0 * s + v.1 * c, v.2)
}

/// The dim room, as matt surfaces see it.
const ROOM: V = V(0.06, 0.066, 0.078);
const EXPOSURE: f32 = 1.366;
/// The size the lights and camera are set for: boards are scaled to this diagonal, mm.
const SIZE: f32 = 87.3;

/// The room in a mirror: dark at the table, brighter overhead.
fn sky(dir: V) -> V {
    const LOW: V = V(0.02, 0.02, 0.025);
    const SIDE: V = V(0.16, 0.19, 0.25);
    let (a, b, k) = if dir.2 < 0.35 { (LOW, SIDE, (dir.2 / 0.35).max(0.0)) } else { (SIDE, V::ONE, ((dir.2 - 0.35) / 0.55).min(1.0)) };
    (a * (1.0 - k) + b * k) * 1.1
}

/// Even random numbers: a different scatter for every pixel, spread evenly over its rays.
struct Dice {
    state: u32,
    ray: u32,
    rays: u32,
}

impl Dice {
    fn next(&mut self) -> u32 {
        self.state = self.state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let w = ((self.state >> ((self.state >> 28) + 4)) ^ self.state).wrapping_mul(277_803_737);
        (w >> 22) ^ w
    }

    fn one(&mut self) -> f32 {
        (self.next() >> 8) as f32 / 16_777_216.0
    }

    /// Two at once, with the pixel's rays spread over the square. Every ray of a pixel asks for the same pairs in the same order.
    fn two(&mut self, pair: u32, pixel: u32) -> (f32, f32) {
        let mut seed = Dice { state: pixel.wrapping_mul(2_654_435_761) ^ pair.wrapping_mul(0x9E37_79B9), ray: 0, rays: 0 };
        let (shift, x, y) = (seed.next(), seed.one(), seed.one());
        let i = (self.ray.wrapping_mul(shift | 1).wrapping_add(shift >> 7) & (self.rays - 1)) as f32;
        ((x + i * 0.754_877_7).fract(), (y + i * 0.569_840_3).fract())
    }
}

/// What the rays of one pixel found.
#[derive(Clone, Copy, Default)]
struct Spot {
    colour: V,
    /// Light that lands here.
    lit: V,
    /// Light mirrored here.
    shine: V,
    normal: V,
    at: V,
    /// How much is board, not table.
    board: f32,
    track: f32,
    rough: f32,
    /// The finished colour, ray by ray: right where surfaces meet, grainy elsewhere.
    seen: V,
    /// How dark the shadow on the table is.
    shadow: f32,
    rays: u32,
    /// The first surface met, and whether another or a bend came after it.
    first: (Option<u32>, V),
    edge: bool,
    /// Bare metal, which shows nothing but its reflections.
    metal: bool,
}

impl Spot {
    fn meet(&mut self, m: &Met) {
        if self.rays == 0 {
            self.first = (m.piece, m.normal);
        }
        self.edge |= self.first.0 != m.piece || self.first.1.dot(m.normal) < 0.95;
        self.metal |= m.surface.mirror.light() > 0.3;
        self.rays += 1;
    }

    /// The colour in the picture, straight RGBA.
    fn shown(&self, clear: bool) -> [u8; 4] {
        let whole = self.colour * self.lit + self.shine;
        // The table is not in a clear picture, so only the board's rays have colour there.
        let (c, alpha) = match (clear, self.edge) {
            (false, false) => (film(whole), 1.0),
            (false, true) => (self.seen, 1.0),
            (true, false) => (film(whole) * self.board.round(), if self.board > 0.5 { 1.0 } else { (1.0 - self.lit.0).clamp(0.0, 1.0) * 0.9 }),
            (true, true) => {
                let alpha = self.board + self.shadow.max(0.0) * 0.9;
                (self.seen * (1.0 / alpha.max(1e-3)), alpha.min(1.0))
            }
        };
        [byte(c.0), byte(c.1), byte(c.2), byte(alpha)]
    }
}

/// A board on the table, ready for any number of shots.
pub struct Studio {
    tree: Tree,
    surfaces: Vec<Surface>,
    table: f32,
    tracks: Tracks,
    /// The corners of every piece, and the middle of the top of the main chip.
    corners: Vec<V>,
    chip: Option<V>,
}

/// The studio with its lights and camera set up for one shot.
struct Set<'a> {
    studio: &'a Studio,
    lights: [Light; 3],
    eye: Eye,
    clear: bool,
}

/// A piece of track in studio space: from, to and half the width.
type Line = ((f32, f32), (f32, f32), f32);

/// The tracks on the top of the board, found by place.
struct Tracks {
    lines: Vec<Line>,
    cells: Vec<Vec<u32>>,
    corner: (f32, f32),
    cell: f32,
}

const CELLS: usize = 160;

impl Tracks {
    fn new(lines: Vec<Line>) -> Tracks {
        let far = |f: fn(f32, f32) -> f32, start| lines.iter().fold((start, start), |m, (a, b, _)| (f(m.0, f(a.0, b.0)), f(m.1, f(a.1, b.1))));
        let (lo, hi) = (far(f32::min, f32::MAX), far(f32::max, f32::MIN));
        let cell = ((hi.0 - lo.0).max(hi.1 - lo.1) / (CELLS - 2) as f32).max(1e-3);
        let corner = (lo.0 - cell, lo.1 - cell);
        let mut out = Tracks { cells: vec![vec![]; CELLS * CELLS], corner, cell, lines };
        for (i, (a, b, r)) in out.lines.iter().enumerate() {
            let place = |v: f32, from: f32| ((v - from) / cell).clamp(0.0, (CELLS - 1) as f32) as usize;
            for y in place(a.1.min(b.1) - r, corner.1)..=place(a.1.max(b.1) + r, corner.1) {
                for x in place(a.0.min(b.0) - r, corner.0)..=place(a.0.max(b.0) + r, corner.0) {
                    out.cells[y * CELLS + x].push(i as u32);
                }
            }
        }
        out
    }

    fn at(&self, p: V) -> bool {
        let (x, y) = ((p.0 - self.corner.0) / self.cell, (p.1 - self.corner.1) / self.cell);
        if x < 0.0 || y < 0.0 || x >= CELLS as f32 || y >= CELLS as f32 {
            return false;
        }
        self.cells[y as usize * CELLS + x as usize].iter().any(|&i| {
            let (a, b, r) = self.lines[i as usize];
            let (d, e) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
            let k = ((d.0 * e.0 + d.1 * e.1) / (d.0 * d.0 + d.1 * d.1).max(1e-12)).clamp(0.0, 1.0);
            (e.0 - d.0 * k).powi(2) + (e.1 - d.1 * k).powi(2) <= r * r
        })
    }
}

/// Where board space goes on the table: centred and scaled to one size.
struct Place {
    middle: (f64, f64),
    scale: f64,
}

impl Place {
    fn new(b: &Board3d) -> Place {
        let (lo, hi) = (b.bounds.min, b.bounds.max);
        Place { middle: ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0), scale: f64::from(SIZE) / (hi.x - lo.x).hypot(hi.y - lo.y).max(1e-3) }
    }

    fn point(&self, v: crate::Vec3) -> V {
        V(((v.x - self.middle.0) * self.scale) as f32, ((v.y - self.middle.1) * self.scale) as f32, (v.z * self.scale) as f32)
    }

    fn corners(&self, b: &solidcraft_viewport::vec::Bounds) -> [V; 8] {
        [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
            let pick = |bit: i32, lo: f64, hi: f64| if i & bit == 0 { lo } else { hi };
            self.point(crate::Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z)))
        })
    }

    /// The tracks on the top copper of `b`.
    fn tracks(&self, b: &pcb::Board) -> Vec<Line> {
        let mm = |v: i64| v as f64 / 1e6;
        let mut out = vec![];
        let mut line = |a: (f64, f64), b: (f64, f64), width: i64| {
            let (p, q) = (self.point(crate::Vec3::new(a.0, a.1, 0.0)), self.point(crate::Vec3::new(b.0, b.1, 0.0)));
            out.push(((p.0, p.1), (q.0, q.1), (mm(width) / 2.0 * self.scale) as f32));
        };
        for item in &b.items {
            match &item.kind {
                pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b, width } => line((mm(a.x), mm(a.y)), (mm(b.x), mm(b.y)), *width),
                pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc, width } => {
                    let steps = (arc.sweep.abs() / 10.0).ceil().max(1.0);
                    let on = |k: f64| {
                        let a = (arc.start + arc.sweep * k / steps).to_radians();
                        (mm(arc.centre.x) + mm(arc.radius) * a.cos(), mm(arc.centre.y) + mm(arc.radius) * a.sin())
                    };
                    (0..steps as usize).for_each(|i| line(on(i as f64), on(i as f64 + 1.0), *width));
                }
                _ => {}
            }
        }
        out
    }
}

struct Eye {
    at: V,
    ahead: V,
    right: V,
    up: V,
    zoom: f32,
    shift: (f32, f32),
}

impl Eye {
    /// A camera aimed as the shot asks at a board whose corners are `corners`, carried round it by `by`.
    fn new(shot: &Shot, corners: &[V], by: (f32, f32)) -> Eye {
        let (at, to) = if shot.clear { (V(0.0, -185.0, 135.0), V(0.0, 2.0, 0.0)) } else { (V(6.0, -165.0, 105.0), V(-10.0, 2.0, 0.0)) };
        let (at, to) = (turned(at, by), turned(to, by));
        let ahead = (to - at).unit();
        let right = ahead.cross(V(0.0, 0.0, 1.0)).unit();
        let mut eye = Eye { at, ahead, right, up: right.cross(ahead), zoom: 1.0, shift: (0.0, 0.0) };
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for c in corners {
            let (x, y) = eye.sees(*c);
            (lo, hi) = ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)));
        }
        let tall = shot.height as f32 / shot.width.max(1) as f32;
        eye.zoom = (shot.fill.0 as f32 / (hi.0 - lo.0).max(1e-6)).min(shot.fill.1 as f32 * tall / (hi.1 - lo.1).max(1e-6));
        eye.shift = (shot.middle.0 as f32 - (lo.0 + hi.0) / 2.0 * eye.zoom, shot.middle.1 as f32 * tall - (lo.1 + hi.1) / 2.0 * eye.zoom);
        eye
    }

    /// Where a point is in the picture, in picture widths from the top left.
    fn sees(&self, p: V) -> (f32, f32) {
        let d = p - self.at;
        let z = d.dot(self.ahead).max(1e-3);
        (d.dot(self.right) / z * self.zoom + self.shift.0, -d.dot(self.up) / z * self.zoom + self.shift.1)
    }

    fn towards(&self, x: f32, y: f32) -> V {
        (self.ahead + self.right * ((x - self.shift.0) / self.zoom) - self.up * ((y - self.shift.1) / self.zoom)).unit()
    }
}

/// A surface met by a ray.
struct Met {
    at: V,
    flat: V,
    normal: V,
    surface: Surface,
    /// The piece it is of; none for the table.
    piece: Option<u32>,
}

/// How strongly a mirror answers at this angle.
fn fresnel(mirror: V, cos: f32) -> V {
    let k = (1.0 - cos.clamp(0.0, 1.0)).powi(5);
    let edge = (mirror.light() * 25.0).min(1.0);
    mirror + (V(edge, edge, edge) - mirror).max(V::ZERO) * k
}

impl Studio {
    /// None when there is nothing to show.
    pub fn new(b: &Board3d, board: &pcb::Board) -> Option<Studio> {
        if b.bounds.is_empty() {
            return None;
        }
        let place = &Place::new(b);
        let mask_colour = b.pieces.iter().find(|p| p.what == What::Board(Material::Mask)).map_or(V(0.005, 0.10, 0.04), |p| mask(p.color));
        let surfaces: Vec<Surface> = b.pieces.iter().map(|p| surface(p, mask_colour)).collect();
        let meshes = meshes(b, place.scale);
        let tris = b.pieces.par_iter().zip(meshes).enumerate().flat_map_iter(|(made_of, (p, mesh))| {
            let xf = p.xf;
            let at = move |k: u32, m: &crate::Mesh| {
                let v = m.positions[k as usize];
                place.point(xf.as_ref().map_or(v, |x| x.p(v)))
            };
            let normal = move |k: u32, m: &crate::Mesh| {
                let n = m.normals.get(k as usize).copied().unwrap_or(crate::Vec3::new(0.0, 0.0, 1.0));
                let n = xf.as_ref().map_or(n, |x| x.d(n));
                V(n.x as f32, n.y as f32, n.z as f32)
            };
            (0..mesh.triangles.len()).map(move |i| {
                let t = mesh.triangles[i];
                let a = at(t[0], &mesh);
                Tri { a, ab: at(t[1], &mesh) - a, ac: at(t[2], &mesh) - a, normals: t.map(|k| normal(k, &mesh)), made_of: made_of as u32 }
            })
        });
        let table = (b.bounds.min.z * place.scale) as f32 - 0.05;
        let corners = b.pieces.iter().filter(|p| !p.bounds.is_empty()).flat_map(|p| place.corners(&p.bounds)).collect();
        let chip = chip(b).and_then(|i| {
            let mut top: Vec<V> = b.pieces.iter().filter(|p| p.what == What::Body(i)).flat_map(|p| place.corners(&p.bounds)).collect();
            top.sort_by(|a, b| b.2.total_cmp(&a.2));
            (!top.is_empty()).then(|| top.iter().fold(V::ZERO, |s, v| s + *v) * (1.0 / top.len() as f32))
        });
        Some(Studio { tree: Tree::new(tris.collect()), surfaces, table, tracks: Tracks::new(place.tracks(board)), corners, chip })
    }

    /// Turning the board one way is carrying the lights and the camera round it the other way.
    fn set(&self, shot: &Shot) -> Set<'_> {
        let by = (-shot.turn).to_radians();
        let by = (by.cos() as f32, by.sin() as f32);
        let lights = [
            Light::new(V(-120.0, 90.0, 130.0), (140.0, 140.0), 900_000.0, V(1.0, 0.96, 0.90)),
            Light::new(V(170.0, 90.0, 70.0), (60.0, 200.0), 700_000.0, V(0.55, 0.74, 1.0)),
            Light::new(V(60.0, -190.0, 60.0), (160.0, 30.0), 160_000.0, V(1.0, 0.66, 0.40)),
        ];
        Set { studio: self, lights: lights.map(|l| l.turned(by)), eye: Eye::new(shot, &self.corners, by), clear: shot.clear }
    }

    /// Where the main chip is in a shot, as parts of 1 from the top left.
    pub fn chip(&self, shot: &Shot) -> (f32, f32) {
        self.chip.map_or((shot.middle.0 as f32, shot.middle.1 as f32), |p| {
            let (x, y) = self.set(shot).eye.sees(p);
            (x, y * shot.width as f32 / shot.height as f32)
        })
    }

    /// Takes the rows of a picture from `first` down, on the rayon threads this is called on, and
    /// hands them over a strip at a time. The rows are the same wherever it starts. `watch` hears
    /// how much of the whole picture is done, from 0 to 1, and stops it by answering false, as
    /// `strip` does. Whether it came to the end.
    pub fn take(&self, shot: &Shot, first: usize, watch: &Watch, mut strip: impl FnMut(Strip) -> bool) -> bool {
        let (width, height) = (shot.width, shot.height);
        let (set, stop) = (self.set(shot), AtomicBool::new(false));
        let done = AtomicUsize::new(first);
        // What was traced and is still needed: the rows from `from` on.
        let (mut from, mut spots): (usize, Vec<Spot>) = (first.saturating_sub(REACH), vec![]);
        let mut top = first;
        while top < height {
            let end = (top + STRIP).min(height);
            let keep = top.saturating_sub(REACH);
            spots.drain(..(keep - from) * width);
            from = keep;
            let old = spots.len();
            spots.resize(((end + REACH).min(height) - from) * width, Spot::default());
            let start = from * width + old;
            spots[old..].par_chunks_mut(width).enumerate().for_each(|(y, row)| {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                for (x, spot) in row.iter_mut().enumerate() {
                    *spot = set.spot(shot, start + y * width + x);
                }
                let rows = done.fetch_add(1, Ordering::Relaxed) + 1;
                if !watch((rows.min(height)) as f32 / height as f32) {
                    stop.store(true, Ordering::Relaxed);
                }
            });
            if stop.load(Ordering::Relaxed) {
                return false;
            }
            // The next strip smooths over the same rows as they were traced.
            let next = end.saturating_sub(REACH).max(from);
            let traced = if end < height { spots[(next - from) * width..].to_vec() } else { vec![] };
            smooth(&mut spots, width);
            let ready = &spots[(top - from) * width..(end - from) * width];
            if !strip(Strip { rgba: ready.iter().flat_map(|s| s.shown(shot.clear)).collect(), tracks: ready.iter().map(|s| byte(s.track)).collect() }) {
                return false;
            }
            (from, spots, top) = (next, traced, end);
        }
        true
    }
}

/// Told how much is done, from 0 to 1; false stops the work.
pub type Watch<'a> = dyn Fn(f32) -> bool + Sync + 'a;

/// Whole rows of a picture, as in [`Picture`].
pub struct Strip {
    pub rgba: Vec<u8>,
    pub tracks: Vec<u8>,
}

/// Rows handed over at once: few enough that a large picture fits in little memory.
const STRIP: usize = 192;
/// How far [`smooth`] looks, all its passes together.
const REACH: usize = 64;

fn byte(v: f32) -> u8 {
    (v * 255.0).round() as u8
}

impl Set<'_> {
    fn meets(&self, from: V, dir: V) -> Option<Met> {
        let down = if dir.2 < -1e-6 { (self.studio.table - from.2) / dir.2 } else { f32::MAX };
        let far = if down > 0.0 { down } else { f32::MAX };
        if let Some(h) = self.studio.tree.meets(from, dir, far, false) {
            let (flat, normal) = self.studio.tree.normals(&h, dir);
            let piece = self.studio.tree.tris[h.tri].made_of;
            return Some(Met { at: from + dir * h.t, flat, normal, surface: self.studio.surfaces[piece as usize], piece: Some(piece) });
        }
        let up = V(0.0, 0.0, 1.0);
        (far < 4_000.0).then(|| Met { at: from + dir * far, flat: up, normal: up, surface: TABLE, piece: None })
    }

    /// Light from one lamp on a surface at `m`, less what is in the way, and what it would be with nothing there.
    fn lamp(&self, light: &Light, m: &Met, (u, v): (f32, f32)) -> (V, V) {
        let to = light.at + light.across * (u - 0.5) + light.up * (v - 0.5) - m.at;
        let far = to.dot(to).sqrt();
        let dir = to * (1.0 / far);
        let k = m.normal.dot(dir) * -dir.dot(light.faces);
        if m.normal.dot(dir) <= 0.0 || k <= 0.0 {
            return (V::ZERO, V::ZERO);
        }
        let open = light.glow * (k * light.area / (far * far * std::f32::consts::PI));
        let hidden = m.flat.dot(dir) <= 0.0 || self.studio.tree.meets(m.at + m.flat * 2e-3, dir, far, true).is_some();
        (if hidden { V::ZERO } else { open }, open)
    }

    /// What a reflected or scattered ray brings back: one lamp, the room, and no further bounces.
    fn beyond(&self, from: V, dir: V, dice: &mut Dice, mirror: bool) -> V {
        let met = self.meets(from, dir);
        if mirror {
            let near = met.as_ref().map_or(f32::MAX, |m| (m.at - from).dot(dir));
            if let Some((_, glow)) = self.lights.iter().filter_map(|l| l.seen(from, dir)).find(|(t, _)| *t < near) {
                return glow;
            }
        }
        let Some(m) = met else { return if mirror { sky(dir) } else { ROOM } };
        let light = &self.lights[(dice.next() % 3) as usize];
        let spot = (dice.one(), dice.one());
        let (lit, _) = self.lamp(light, &m, spot);
        let bounced = dir - m.normal * (2.0 * dir.dot(m.normal));
        m.surface.colour * (lit * 3.0 + ROOM * 0.7) + fresnel(m.surface.mirror, -dir.dot(m.normal)) * sky(bounced) * 0.8
    }

    /// The mirrored ray off a rough surface, and how much of its light arrives.
    fn shine(&self, m: &Met, dir: V, rough: f32, (u, v): (f32, f32), dice: &mut Dice) -> (V, f32) {
        let a = (rough * rough).max(1e-3);
        let (x, y) = m.normal.frame();
        let seen = V(-dir.dot(x), -dir.dot(y), (-dir.dot(m.normal)).max(1e-3));
        // Facets seen from here, by the spherical cap method.
        let flat = V(seen.0 * a, seen.1 * a, seen.2).unit();
        let (sin, cos) = (std::f32::consts::TAU * u).sin_cos();
        let z = (1.0 - v) * (1.0 + flat.2) - flat.2;
        let r = (1.0 - z * z).max(0.0).sqrt();
        let facet = V(r * cos, r * sin, z) + flat;
        let facet = V(facet.0 * a, facet.1 * a, facet.2.max(1e-6)).unit();
        let facet = x * facet.0 + y * facet.1 + m.normal * facet.2;
        let out = dir - facet * (2.0 * dir.dot(facet));
        let up = out.dot(m.normal);
        if up <= 0.0 || out.dot(m.flat) <= 0.0 {
            return (V::ZERO, 1.0);
        }
        let shadowed = 2.0 * up / (up + (a * a + (1.0 - a * a) * up * up).sqrt());
        let light = self.beyond(m.at + m.flat * 2e-3, out, dice, true) * shadowed;
        // One bright speck would stand out of the few rays there are.
        (light.min(V(9.0, 9.0, 9.0)), -out.dot(facet).clamp(-1.0, 1.0))
    }

    /// Everything one ray from the eye finds, added to `spot`.
    fn look(&self, from: V, dir: V, dice: &mut Dice, pixel: u32, spot: &mut Spot) {
        let Some(m) = self.meets(from, dir) else { return };
        let mut lit = V::ZERO;
        let mut open = V::ZERO;
        for (i, light) in self.lights.iter().enumerate() {
            let (got, free) = self.lamp(light, &m, dice.two(1 + i as u32, pixel));
            lit += got;
            open += free;
        }
        spot.normal += m.normal;
        spot.at += m.at;
        spot.rough += m.surface.rough;
        spot.board += if m.piece.is_some() { 1.0 } else { 0.0 };
        spot.meet(&m);
        if self.clear && m.piece.is_none() {
            // Only the shadow is kept: the part of the light that arrives.
            let k = lit.light() / open.light().max(1e-6);
            spot.lit += V(k, k, k);
            spot.shadow += 1.0 - k;
            return;
        }
        let (u, v) = dice.two(4, pixel);
        let (x, y) = m.normal.frame();
        let ((sin, cos), r) = ((std::f32::consts::TAU * u).sin_cos(), v.sqrt());
        let scattered = (x * (r * cos) + y * (r * sin) + m.normal * (1.0 - v).max(0.0).sqrt()).unit();
        if scattered.dot(m.flat) > 0.0 {
            lit += self.beyond(m.at + m.flat * 2e-3, scattered, dice, false);
        }
        // The coat and the surface under it share one mirrored ray.
        let cos = -dir.dot(m.normal);
        let coat = fresnel(V(0.04, 0.04, 0.04), cos).0 * m.surface.coat;
        let under = fresnel(m.surface.mirror, cos) * (1.0 - coat);
        let chance = coat / (coat + under.light()).max(1e-6);
        let pair = dice.two(5, pixel);
        let on_coat = dice.one() < chance;
        let (light, _) = self.shine(&m, dir, if on_coat { 0.16 } else { m.surface.rough }, pair, dice);
        let shine = light * if on_coat { V::ONE * (coat / chance) } else { under * (1.0 / (1.0 - chance).max(1e-6)) };
        let colour = m.surface.colour * (1.0 - coat);
        spot.shine += shine;
        spot.lit += lit;
        spot.colour += colour;
        spot.seen += film(colour * lit + shine);
        spot.track += if m.surface.track && m.flat.2 > 0.9 && self.studio.tracks.at(m.at) { 1.0 } else { 0.0 };
    }
    /// What the rays through pixel `i` of the shot find.
    fn spot(&self, shot: &Shot, i: usize) -> Spot {
        let (width, rays) = (shot.width, shot.rays.max(1).next_power_of_two());
        let mut spot = Spot::default();
        let pixel = i as u32 + 1;
        // Where surfaces meet nothing evens out the grain, and on metal it is worst, so those
        // pixels get more rays.
        let most = rays * 4;
        let mut dice = Dice { state: pixel.wrapping_mul(0x85EB_CA6B), ray: 0, rays: most };
        let mut taken = 0;
        while taken < if spot.edge || spot.metal { most } else { rays } {
            dice.ray = taken;
            let (dx, dy) = dice.two(0, pixel);
            let dir = self.eye.towards(((i % width) as f32 + dx) / width as f32, ((i / width) as f32 + dy) / width as f32);
            self.look(self.eye.at, dir, &mut dice, pixel, &mut spot);
            taken += 1;
            // The bare table is even enough to smooth out from a few rays.
            if taken == rays / 4 && spot.board == 0.0 {
                break;
            }
        }
        let k = 1.0 / taken as f32;
        Spot { colour: spot.colour * k, lit: spot.lit * k, shine: spot.shine * k, normal: spot.normal.unit(), at: spot.at * k, board: spot.board * k, track: spot.track * k, rough: spot.rough * k, seen: spot.seen * k, shadow: spot.shadow * k, ..spot }
    }
}

/// Evens out the grain, keeping to one surface: each pass looks twice as far.
fn smooth(spots: &mut [Spot], width: usize) {
    let height = spots.len() / width;
    const NEAR: [f32; 3] = [0.375, 0.25, 0.0625];
    // Single pixels are too grainy to compare, so shadows and reflections are told apart by the brightness around them.
    let mut around: Vec<(f32, f32)> = vec![];
    for pass in 0..6 {
        let step = if pass == 0 { 1 } else { 1i64 << (pass - 1) };
        let (before, guide): (&[Spot], &[(f32, f32)]) = (spots, &around);
        let after: Vec<(V, V)> = (0..width * height).into_par_iter().with_min_len(width).map(|i| {
            let s = &before[i];
            let (x, y) = ((i % width) as i64, (i / width) as i64);
            let (mut lit, mut shine, mut a, mut b) = (V::ZERO, V::ZERO, 0.0, 0.0);
            // Reflections in a smooth surface are sharp, so they are smoothed over less far.
            let mirrors = pass < if s.rough > 0.45 { 6 } else { 4 };
            for dy in -2..=2i64 {
                for dx in -2..=2i64 {
                    let (px, py) = (x + dx * step, y + dy * step);
                    if px < 0 || py < 0 || px >= width as i64 || py >= height as i64 {
                        continue;
                    }
                    let j = py as usize * width + px as usize;
                    let o = &before[j];
                    let turn = s.normal.dot(o.normal).max(0.0).powi(48);
                    let off = s.normal.dot(o.at - s.at).abs() * 12.0;
                    let k = NEAR[dx.unsigned_abs() as usize] * NEAR[dy.unsigned_abs() as usize] * turn * (-off).exp();
                    let like = |a: f32, b: f32, loose: f32| (-(a - b).abs() / (loose * a + 0.02)).exp();
                    let (kl, ks) = if pass == 0 { (k, k) } else { (k * like(guide[i].0, guide[j].0, 0.2), k * like(guide[i].1, guide[j].1, 0.3)) };
                    lit += o.lit * kl;
                    a += kl;
                    if mirrors && (o.rough - s.rough).abs() < 0.02 {
                        shine += o.shine * ks;
                        b += ks;
                    }
                }
            }
            (if a > 0.0 { lit * (1.0 / a) } else { s.lit }, if b > 0.0 { shine * (1.0 / b) } else { s.shine })
        }).collect();
        if pass == 0 {
            around = after.iter().map(|(lit, shine)| (lit.light(), shine.light())).collect();
            continue;
        }
        for (s, (lit, shine)) in spots.iter_mut().zip(after) {
            (s.lit, s.shine) = (lit, shine);
        }
    }
}

/// Light to screen colour as film shows it: bright colours turn pale instead of clipping. The
/// AgX curve, from Benjamin Wrensch's fit, with a contrast curve.
fn film(c: V) -> V {
    let mix = |c: V, a: V, b: V, d: V| V(a.dot(c), b.dot(c), d.dot(c));
    let c = mix(c * EXPOSURE, V(0.842_479, 0.078_433_6, 0.079_223_7), V(0.042_328_2, 0.878_468_6, 0.079_166_1), V(0.042_375_7, 0.078_433_6, 0.879_143));
    let c = c.map(|v| {
        let x = ((v.max(1e-10).log2() + 12.473_93) / 16.5).clamp(0.0, 1.0);
        let (x2, x4) = (x * x, x * x * x * x);
        (15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232).max(0.0).powf(1.35)
    });
    let grey = c.light();
    let c = V(grey, grey, grey) + (c - V(grey, grey, grey)) * 1.12;
    mix(c, V(1.196_879, -0.098_020_9, -0.099_029_7), V(-0.052_896_9, 1.151_903_1, -0.098_961_2), V(-0.052_971_6, -0.098_043_5, 1.151_073_7)).map(|v| v.clamp(0.0, 1.0))
}

/// Above this many triangles the parts lose the detail no picture shows.
const MANY: usize = 1_500_000;
/// Half a pixel of the largest picture, in studio space, and what does for the parts below the board.
const FINE: f64 = 0.02;
const COARSE: f64 = 0.15;

/// The mesh of each piece, equal parts sharing theirs.
fn meshes(b: &Board3d, scale: f64) -> Vec<Arc<crate::Mesh>> {
    if b.pieces.iter().map(|p| p.mesh.triangles.len()).sum::<usize>() <= MANY {
        return b.pieces.iter().map(|p| p.mesh.clone()).collect();
    }
    let which = |p: &crate::Piece| match p.what {
        What::Body(i) => Some((Arc::as_ptr(&p.mesh) as usize, b.bodies[i].bottom)),
        What::Board(_) => None,
    };
    let each: HashMap<_, _> = b.pieces.iter().filter_map(|p| Some((which(p)?, &p.mesh))).collect();
    let thin: HashMap<_, _> = each.into_par_iter().map(|(k, m)| {
        (k, Arc::new(crate::simplify::thin(m, if k.1 { COARSE } else { FINE } / scale)))
    }).collect();
    b.pieces.iter().map(|p| which(p).map_or_else(|| p.mesh.clone(), |k| thin[&k].clone())).collect()
}

/// The part light should run out from: the biggest chip, else the biggest part, else none.
fn chip(b: &Board3d) -> Option<usize> {
    let mut sizes = vec![(0.0f64, false); b.bodies.len()];
    for p in &b.pieces {
        if let What::Body(i) = p.what
            && !p.bounds.is_empty()
        {
            let size = (p.bounds.max.x - p.bounds.min.x) * (p.bounds.max.y - p.bounds.min.y);
            sizes[i] = (sizes[i].0.max(size), b.bodies[i].designator.starts_with('U') && !b.bodies[i].bottom);
        }
    }
    (0..sizes.len()).filter(|&i| sizes[i].0 > 0.0).max_by(|&a, &c| sizes[a].1.cmp(&sizes[c].1).then(sizes[a].0.total_cmp(&sizes[c].0)))
}

/// Takes one whole picture, on the rayon threads this is called on. None when there is nothing to show.
pub fn take(b: &Board3d, board: &pcb::Board, shot: &Shot) -> Option<Picture> {
    if shot.width == 0 || shot.height == 0 {
        return None;
    }
    let studio = Studio::new(b, board)?;
    let (mut rgba, mut tracks) = (vec![], vec![]);
    studio.take(shot, 0, &|_| true, |mut s| {
        rgba.append(&mut s.rgba);
        tracks.append(&mut s.tracks);
        true
    });
    Some(Picture { width: shot.width, height: shot.height, rgba, tracks, chip: studio.chip(shot) })
}
