//! Boards drawn from buffers kept on the graphics card. Panning, zooming and a moving pointer then
//! cost a few draw calls however big the board is; only what an edit changed is sent again.
//!
//! A part holds what one layer paints together: simple shapes as [`Mark`]s, which the shader draws
//! with soft edges at any zoom, and poured copper, regions and TrueType text as triangles. Colours
//! are kept apart from the shapes, since a highlight or a dimmed layer changes only them.
//! Where there is no graphics card ([`start`]), or the board does not fit in its buffers,
//! [`super::board_draw`] draws it with egui's painter as before.

mod paint;

use super::board_draw::{Hole, Looks};
use super::{BoardCache, Coord, Lit, PadSide, Point, Prim, Tess, Xf, budget, drill, opacity, paint_group, par, pcb, pt};
use egui::Color32;
use egui_wgpu::wgpu;
use paint::{Board, Step, Upload, View};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Why boards are drawn with egui's painter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plain {
    Asked,
    NoCard,
    Refused,
    Far,
    Big,
}

impl Plain {
    pub fn why(self) -> &'static str {
        match self {
            Self::Asked => "COPPERCRAFT_PLAIN_BOARDS is set",
            Self::NoCard => "the window has no graphics card",
            Self::Refused => "the graphics driver refused the shaders",
            Self::Far => "something on the board is more than 2.1 m from the origin",
            Self::Big => "the board is too big for the graphics card's buffers",
        }
    }
}

/// Draw the boards of `ctx` on the graphics card of `state`, unless `asked` not to or it cannot.
pub fn start(ctx: &egui::Context, state: Option<&egui_wgpu::RenderState>, asked: bool) {
    let refused = |s: &egui_wgpu::RenderState| !paint::prepared(&s.device, s.target_format, &mut s.renderer.write().callback_resources);
    match state {
        _ if asked => say(ctx, Plain::Asked),
        None => say(ctx, Plain::NoCard),
        Some(s) if refused(s) => say(ctx, Plain::Refused),
        Some(s) => install(ctx, s.target_format),
    }
}

/// Note why a board is drawn without the graphics card, and log it when it is not what it was.
fn say(ctx: &egui::Context, why: Plain) {
    let now = (why, ctx.cumulative_frame_nr());
    let was: Option<(Plain, u64)> = ctx.data_mut(|d| d.get_temp_mut_or_insert_with(egui::Id::unique("boards without the graphics card"), || None).replace(now));
    if was.is_none_or(|(was, _)| was != why) {
        eprintln!("boards are drawn without the graphics card: {}", why.why());
    }
}

/// Why a board of this frame or the last is drawn without the graphics card; none when none is.
pub fn plain(ctx: &egui::Context) -> Option<Plain> {
    let (why, at) = ctx.data(|d| d.get_temp::<Option<(Plain, u64)>>(egui::Id::unique("boards without the graphics card"))).flatten()?;
    (matches!(why, Plain::Asked | Plain::NoCard | Plain::Refused) || at + 1 >= ctx.cumulative_frame_nr()).then_some(why)
}

/// Draw the boards of `ctx` on its graphics card, whose pictures are in `format`.
fn install(ctx: &egui::Context, format: wgpu::TextureFormat) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("boards on the graphics card"), format));
}

/// What the window of `ctx` draws into, when boards may be drawn on the graphics card.
pub(super) fn format(ctx: &egui::Context) -> Option<wgpu::TextureFormat> {
    ctx.data(|d| d.get_temp(egui::Id::unique("boards on the graphics card")))
}

/// At least a point wide.
const LINE: u32 = 1;
/// Put on whole pixels when it lies square to the screen, as egui does with lines and rectangles.
const SNAP: u32 = 2;
/// A rectangle whose corners are cut off, not rounded.
const CUT: u32 = 4;
/// Dashed, `high` being how far along its outline it begins.
const DASH: u32 = 8;
/// An arc about `a` of radius `high`: `b` is its middle angle and its turn, in millionths of a degree.
const ARC: u32 = 16;

/// A box of any length and height lying from `a` to `b`, `high` to either side and `round` more all
/// round it: a track, a round or square pad, a stroke of a letter. In nanometres.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Mark {
    a: [i32; 2],
    b: [i32; 2],
    high: f32,
    round: f32,
    /// Left out while a nanometre is fewer points than this.
    from_zoom: f32,
    style: u32,
}

/// Which of its layer's colours a run of shapes takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    Copper,
    Metal,
    Hatch,
    Pour,
    PourEdge,
}

/// The shapes of one primitive in one colour.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    of: u32,
    ink: Ink,
    shapes: Range<u32>,
}

/// The triangles of one primitive, each tile with its bounds.
#[derive(Clone, Debug, PartialEq)]
struct Fill {
    of: u32,
    ink: Ink,
    tiles: Vec<(Bounds, Range<u32>)>,
}

type Bounds = coppercraft_model::geom::Rect;

/// What is painted together.
#[derive(Clone, Default, Debug, PartialEq)]
struct Shapes {
    marks: Vec<Mark>,
    runs: Vec<Run>,
    points: Vec<[i32; 2]>,
    tris: Vec<u32>,
    fills: Vec<Fill>,
    /// Some of it is too [`FURTHEST`] out to be drawn where it is.
    far: bool,
}

/// Further out than this (over two metres) a position does not fit the whole numbers of the shader.
const FURTHEST: Coord = i32::MAX as Coord;

impl Shapes {
    /// `q` in the whole numbers of the shader.
    fn at(&mut self, q: Point) -> [i32; 2] {
        [q.x, q.y].map(|v| {
            self.far |= v.abs() > FURTHEST;
            v.clamp(-FURTHEST, FURTHEST) as i32
        })
    }

    fn mark(&mut self, a: Point, b: Point, high: f64, round: f64, style: u32, from_zoom: f32) {
        let (a, b) = (self.at(a), self.at(b));
        self.marks.push(Mark { a, b, high: high as f32, round: round as f32, from_zoom, style });
    }

    /// `make` the shapes of primitive `of` that take `ink`.
    fn run(&mut self, of: u32, ink: Ink, make: impl FnOnce(&mut Self)) {
        let from = self.marks.len() as u32;
        make(self);
        let shapes = from..self.marks.len() as u32;
        if !shapes.is_empty() {
            self.runs.push(Run { of, ink, shapes });
        }
    }

    /// The closed line through `ring`, a point wide.
    fn ring(&mut self, ring: &[Point]) {
        for (i, a) in ring.iter().enumerate() {
            self.mark(*a, ring[(i + 1) % ring.len()], 0.0, 0.0, LINE, 0.0);
        }
    }

    fn hole(&mut self, of: u32, (at, across, slot): Hole) {
        let (a, b) = slot.unwrap_or((at, at));
        self.run(of, Ink::Copper, |s| s.mark(a, b, 0.0, across as f64 / 2.0, 0, 0.0));
    }

    fn fill(&mut self, of: u32, ink: Ink, t: &Tess) {
        if t.tris.is_empty() {
            return;
        }
        let (base, start) = (self.points.len() as u32, self.tris.len() as u32);
        for q in &t.pts {
            let q = self.at(*q);
            self.points.push(q);
        }
        self.tris.extend(t.tris.iter().map(|i| base + i));
        let at = |r: &Range<usize>| start + r.start as u32..start + r.end as u32;
        let tiles = if t.tiles.is_empty() { vec![(t.pts.iter().copied().collect(), at(&(0..t.tris.len())))] } else { t.tiles.iter().map(|t| (t.bounds, at(&t.tris))).collect() };
        self.fills.push(Fill { of, ink, tiles });
    }

    /// Primitive `of`, as [`super::board_draw::prim`] draws it.
    fn prim(&mut self, of: u32, k: &pcb::Kind, tess: Option<&Tess>) {
        let own;
        let tess = match tess {
            Some(t) => Some(t),
            None => {
                own = super::cut(k);
                own.as_ref()
            }
        };
        match k {
            pcb::Kind::Track { a, b, width, .. } => self.run(of, Ink::Copper, |s| s.mark(*a, *b, 0.0, *width as f64 / 2.0, LINE | SNAP, 0.0)),
            pcb::Kind::Arc { arc, width, .. } => {
                let middle = (arc.start + arc.sweep / 2.0 + 180.0).rem_euclid(360.0) - 180.0;
                let turn = [middle, arc.sweep.abs().min(360.0)].map(|d| (d * 1e6).round() as i32);
                let mark = Mark { a: self.at(arc.centre), b: turn, high: arc.radius as f32, round: *width as f32 / 2.0, from_zoom: 0.0, style: LINE | ARC };
                self.run(of, Ink::Copper, |s| s.marks.push(mark));
            }
            pcb::Kind::Via(v) => self.run(of, Ink::Metal, |s| s.mark(v.at, v.at, 0.0, v.diameter as f64 / 2.0, 0, 0.0)),
            pcb::Kind::Pad(pad) => {
                let ink = if pad.layer == pcb::Layer::MultiLayer { Ink::Metal } else { Ink::Copper };
                self.run(of, ink, |s| s.pad(pad));
            }
            pcb::Kind::Fill { a, b, angle, .. } => {
                let size = pt((b.x - a.x).abs(), (b.y - a.y).abs());
                self.run(of, Ink::Copper, |s| s.slab(pt((a.x + b.x) / 2, (a.y + b.y) / 2), *angle, size, 0.0, 0));
            }
            pcb::Kind::Region { polygon, kind, .. } if !coppercraft_render::is_copper_region(*kind) => {
                self.run(of, Ink::Copper, |s| std::iter::once(&polygon.outline).chain(&polygon.holes).for_each(|r| s.ring(r)));
                let from = 4.0 / coppercraft_render::hatch_pitch(polygon) as f32;
                let lines = tess.map_or(&[][..], |t| &t.pts);
                self.run(of, Ink::Hatch, |s| lines.chunks_exact(2).for_each(|l| s.mark(l[0], l[1], 0.0, 0.0, LINE | SNAP, from)));
            }
            pcb::Kind::Text(t) if t.font.is_stroke() => {
                let lines = tess.map_or(&[][..], |t| &t.pts);
                self.run(of, Ink::Copper, |s| lines.chunks_exact(2).for_each(|l| s.mark(l[0], l[1], 0.0, t.stroke as f64 / 2.0, LINE | SNAP, 2.0 / t.height as f32)));
            }
            pcb::Kind::Region { .. } | pcb::Kind::Text(_) => tess.into_iter().for_each(|t| self.fill(of, Ink::Copper, t)),
            pcb::Kind::Pour(pour) => {
                tess.into_iter().for_each(|t| self.fill(of, Ink::Pour, t));
                let mut along = 0.0;
                self.run(of, Ink::PourEdge, |s| for (i, a) in pour.outline.iter().enumerate() {
                    let b = pour.outline[(i + 1) % pour.outline.len()];
                    s.mark(*a, b, along, 0.0, LINE | DASH, 0.0);
                    along += a.distance(b);
                });
            }
            pcb::Kind::Dimension(d) => d.shapes().iter().for_each(|k| self.prim(of, k, None)),
        }
    }

    fn pad(&mut self, pad: &pcb::Pad) {
        let short = pad.size.x.min(pad.size.y) as f64;
        match pad.shape {
            pcb::PadShape::Round => self.slab(pad.at, pad.angle, pad.size, short / 2.0, 0),
            pcb::PadShape::Rect => self.slab(pad.at, pad.angle, pad.size, 0.0, 0),
            pcb::PadShape::RoundRect(pct) => self.slab(pad.at, pad.angle, pad.size, short / 2.0 * f64::from(pct.min(100)) / 100.0, 0),
            pcb::PadShape::Octagon => self.slab(pad.at, pad.angle, pad.size, short / 4.0, CUT),
        }
    }

    /// A rectangle about `at`, its corners rounded by `round`.
    fn slab(&mut self, at: Point, angle: f64, size: Point, round: f64, style: u32) {
        let (long, short, angle) = if size.x >= size.y { (size.x, size.y, angle) } else { (size.y, size.x, angle + 90.0) };
        let (half, high) = (long as f64 / 2.0 - round, short as f64 / 2.0 - round);
        let (sin, cos) = angle.to_radians().sin_cos();
        let square = angle.rem_euclid(90.0).min(90.0 - angle.rem_euclid(90.0)) < 1e-6;
        let to = pt((half * cos).round() as Coord, (half * sin).round() as Coord);
        // A dot has no edges to put on pixels.
        let snap = if square && (half > 0.0 || high > 0.0) { SNAP } else { 0 };
        self.mark(at - to, at + to, high, round, style | snap, 0.0);
    }

    fn bytes(&self) -> usize {
        size_of_val(&self.marks[..]).max(size_of_val(&self.points[..])).max(size_of_val(&self.tris[..]))
    }
}

/// The bounds of a mark that is drawn at least a point wide are only its own: what is less than a
/// few points outside the view is drawn all the same.
fn reach(m: &Mark) -> Bounds {
    let at = |[x, y]: [i32; 2]| pt(x.into(), y.into());
    let by = m.round as Coord + 1 + if m.style & DASH == 0 { m.high as Coord } else { 0 };
    if m.style & ARC != 0 { Bounds::new(at(m.a), at(m.a)) } else { [at(m.a), at(m.b)].into_iter().collect() }.inflate(by)
}

/// A chunk of marks with `m` in it too.
fn with((at, from): (Bounds, f32), m: &Mark) -> (Bounds, f32) {
    (at.union(reach(m)), from.min(m.from_zoom))
}

/// The colours shapes can have at a time: what they come from, and the buffers holding them.
struct Inked {
    from: Inks,
    marks: Arc<Upload>,
    fills: Arc<Upload>,
}

/// What the colours of a part come from.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Inks {
    pub copper: Color32,
    pub metal: Color32,
    /// What a pour is made of, and how strongly it covers (`Palette::pour`).
    pub pour: (Color32, Option<f32>),
    /// Which highlight ([`Kept::lit`]).
    lit: u32,
    opacity: [u8; 9],
}

impl Inks {
    pub(super) fn new(copper: Color32, metal: Color32, pour: (Color32, Option<f32>)) -> Self {
        Self { copper, metal, pour, lit: 0, opacity: super::OPACITY.each_ref().map(|o| o.load(Ordering::Relaxed).min(100)) }
    }

    /// As [`super::board_draw::prim`] colours it.
    fn of(&self, ink: Ink, fade: f32) -> Color32 {
        match ink {
            Ink::Copper => self.copper.gamma_multiply(fade),
            Ink::Metal => self.metal.gamma_multiply(fade),
            Ink::Hatch => self.copper.gamma_multiply(fade).gamma_multiply(f32::from(coppercraft_render::HATCH_ALPHA) / 255.0),
            Ink::Pour => super::board_draw::pour_fill(self.pour.1, self.pour.0.gamma_multiply(fade)),
            Ink::PourEdge => {
                let c = self.pour.0.gamma_multiply(fade);
                self.pour.1.map_or(c, |strength| c.gamma_multiply(strength.max(0.4)))
            }
        }
    }
}

/// Views kept coloured, so that two of them side by side, or a highlight coming and going, do not
/// colour the board again each frame.
const VIEWS: usize = 4;
/// Shapes that are drawn or left out together.
const CHUNK: usize = 512;

/// [`Shapes`] and what of them is on the graphics card.
struct Part {
    shapes: Shapes,
    /// Where each [`CHUNK`] of the marks is, and from what zoom any of it is drawn.
    chunks: Vec<(Bounds, f32)>,
    marks: Arc<Upload>,
    points: Arc<Upload>,
    tris: Arc<Upload>,
    inked: Vec<Inked>,
}

impl Part {
    fn new(mut shapes: Shapes, lost: &Arc<AtomicBool>) -> Self {
        let chunks = shapes.marks.chunks(CHUNK).map(|c| c.iter().fold((Bounds::EMPTY, f32::MAX), with)).collect();
        let vertex = wgpu::BufferUsages::VERTEX;
        Self {
            chunks,
            marks: Upload::new(bytemuck::cast_slice(&shapes.marks), vertex, lost),
            points: Upload::new(bytemuck::cast_slice(&std::mem::take(&mut shapes.points)), vertex, lost),
            tris: Upload::new(bytemuck::cast_slice(&std::mem::take(&mut shapes.tris)), wgpu::BufferUsages::INDEX, lost),
            inked: vec![],
            shapes,
        }
    }

    /// Put `new` where the shapes of primitive `of` are; false when it has others than before.
    fn replace(&mut self, of: u32, new: &Shapes) -> bool {
        let from = self.shapes.runs.partition_point(|r| r.of < of);
        let to = self.shapes.runs.partition_point(|r| r.of <= of);
        let old = &self.shapes.runs[from..to];
        let fills = self.shapes.fills.iter().any(|f| f.of == of) || !new.fills.is_empty();
        if fills || old.len() != new.runs.len() || old.iter().zip(&new.runs).any(|(o, n)| o.ink != n.ink || o.shapes.len() != n.shapes.len()) {
            return false;
        }
        let Some(first) = old.first().map(|r| r.shapes.start as usize) else { return true };
        self.shapes.marks[first..first + new.marks.len()].copy_from_slice(&new.marks);
        self.marks.change(first * size_of::<Mark>(), bytemuck::cast_slice(&new.marks));
        for (i, m) in new.marks.iter().enumerate() {
            let chunk = &mut self.chunks[(first + i) / CHUNK];
            *chunk = with(*chunk, m);
        }
        true
    }

    /// The buffers with the colours of `from`, `fade` being how bright each primitive is.
    fn ink(&mut self, from: Inks, lost: &Arc<AtomicBool>, fade: impl Fn(u32) -> f32) -> (Arc<Upload>, Arc<Upload>) {
        let at = match self.inked.iter().position(|i| i.from == from) {
            Some(at) => at,
            None => {
                // Most primitives are as bright as the one before.
                let mut last = (Ink::Copper, 1.0, from.of(Ink::Copper, 1.0));
                let mut color = |of, ink| {
                    let fade = fade(of);
                    if (last.0, last.1) != (ink, fade) {
                        last = (ink, fade, from.of(ink, fade));
                    }
                    last.2.to_array()
                };
                let mut marks = Vec::with_capacity(self.shapes.marks.len());
                for r in &self.shapes.runs {
                    marks.extend(std::iter::repeat_n(color(r.of, r.ink), r.shapes.len()));
                }
                let fills: Vec<[u8; 4]> = self.shapes.fills.iter().map(|f| color(f.of, f.ink)).collect();
                let [marks, fills] = [marks, fills].map(|c| Upload::new(bytemuck::cast_slice(&c), wgpu::BufferUsages::VERTEX, lost));
                self.inked.truncate(VIEWS - 1);
                self.inked.insert(0, Inked { from, marks, fills });
                0
            }
        };
        let now = self.inked.remove(at);
        let out = (now.marks.clone(), now.fills.clone());
        self.inked.insert(0, now);
        out
    }

    /// What of it meets `view` at `zoom` points a nanometre.
    fn steps(&self, view: &Bounds, zoom: f32, ink: (Arc<Upload>, Arc<Upload>), out: &mut Vec<Step>) {
        let mut runs: Vec<(Range<u32>, u32)> = vec![];
        for (n, f) in self.shapes.fills.iter().enumerate() {
            for (_, r) in f.tiles.iter().filter(|t| view.intersects(&t.0)) {
                match runs.last_mut() {
                    Some((last, of)) if last.end == r.start && *of == n as u32 => last.end = r.end,
                    _ => runs.push((r.clone(), n as u32)),
                }
            }
        }
        if !runs.is_empty() {
            out.push(Step::Fills { points: self.points.clone(), tris: self.tris.clone(), ink: ink.1, runs });
        }
        let mut runs: Vec<Range<u32>> = vec![];
        // The shader has the last word on the zoom: here only what is surely too small goes.
        for (n, _) in self.chunks.iter().enumerate().filter(|(_, c)| view.intersects(&c.0) && zoom * 1.001 >= c.1) {
            let (from, to) = ((n * CHUNK) as u32, ((n + 1) * CHUNK).min(self.shapes.marks.len()) as u32);
            match runs.last_mut() {
                Some(last) if last.end == from => last.end = to,
                _ => runs.push(from..to),
            }
        }
        if !runs.is_empty() {
            out.push(Step::Shapes { shapes: self.marks.clone(), ink: ink.0, runs });
        }
    }
}

/// Which part: what is under the board's layers, one of a layer's three groups of primitives, and
/// the outlines of 3D bodies and the drilled holes, which go over them all.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Of {
    Ground,
    Edges,
    Layer(pcb::Layer, u8),
    Bodies(pcb::Layer),
    Holes(pcb::Layer),
}

/// A highlight: its number, and its net, parts and strength of the rest as in [`Lit`].
type Shown = (u32, Option<pcb::NetId>, Option<std::collections::HashSet<super::Owner>>, f32);

/// A board on the graphics card.
pub(super) struct Kept {
    parts: Vec<(Of, Part)>,
    /// Which copper the through pads show.
    side: PadSide,
    /// Whether any through pad has other copper on another side.
    sided: bool,
    /// From what zoom (points per nanometre) each primitive can have a name on it, lowest first.
    named: Vec<(f32, u32)>,
    /// The highlights last shown, with the number each goes by.
    lit: Vec<Shown>,
    count: u32,
    lost: Arc<AtomicBool>,
}

impl Kept {
    /// How many bytes it takes on the graphics card.
    pub(super) fn size(&self) -> usize {
        self.parts.iter().flat_map(|(_, p)| [&p.marks, &p.points, &p.tris].into_iter().chain(p.inked.iter().flat_map(|i| [&i.marks, &i.fills]))).map(|u| u.size).sum()
    }
}

/// Whether `k` is a pad with other copper on another side.
fn two_sided(k: &pcb::Kind) -> bool {
    matches!(k, pcb::Kind::Pad(pad) if pad.mid.is_some() || pad.bottom.is_some())
}

/// From what zoom net names and pad numbers are written on `k`, as `net_labels` has it.
fn named_from(k: &pcb::Kind) -> Option<f32> {
    let (points, across) = match k {
        pcb::Kind::Pad(p) => (12.0, [Some(p.size), p.mid.map(|m| m.1), p.bottom.map(|b| b.1)].into_iter().flatten().map(|s| s.x.min(s.y)).max()?),
        pcb::Kind::Via(v) => (16.0, v.diameter),
        pcb::Kind::Track { width, .. } => (9.0, *width),
        _ => return None,
    };
    (across > 0).then(|| points / across as f32)
}

impl Kept {
    /// The board of `cache` put together, or why a graphics card could not take it.
    fn build(cache: &BoardCache, b: &pcb::Board) -> Result<Self, Plain> {
        let far = |r: Bounds| !r.is_empty() && [r.min.x, r.min.y, r.max.x, r.max.y].iter().any(|v| v.abs() > FURTHEST);
        let env = cache.tree.root().envelope();
        if !cache.prims.is_empty() && far(Bounds::new(pt(env.lower()[0], env.lower()[1]), pt(env.upper()[0], env.upper()[1]))) || far(cache.shape.pts.iter().copied().collect()) {
            return Err(Plain::Far);
        }
        let mut of: Vec<Of> = vec![Of::Ground, Of::Edges];
        for (l, prims) in &cache.layers {
            let groups: std::collections::BTreeSet<u8> = prims.iter().map(|&i| paint_group(&cache.prims[i].1)).collect();
            of.extend(groups.into_iter().map(|g| Of::Layer(*l, g)));
            if prims.iter().any(|&i| drill(&cache.prims[i].1).is_some()) {
                of.push(Of::Holes(*l));
            }
        }
        for (l, ..) in bodies(b) {
            if !of.contains(&Of::Bodies(l)) {
                of.push(Of::Bodies(l));
            }
        }
        let lost = Arc::default();
        // The layers differ much in size: each on the next free core.
        let shapes = {
            let from = Source::of(cache);
            par::each(&of, |of| shapes(&from, b, *of))
        };
        if shapes.iter().any(|s| s.far) {
            return Err(Plain::Far);
        }
        let most = budget::largest() / 2;
        if shapes.iter().any(|s| s.bytes() > most) || shapes.iter().map(Shapes::bytes).sum::<usize>() > 2 * most {
            return Err(Plain::Big);
        }
        let parts = of.into_iter().zip(shapes).map(|(of, s)| (of, Part::new(s, &lost))).collect();
        let sided = cache.prims.iter().any(|p| two_sided(&p.1));
        let mut named: Vec<(f32, u32)> = cache.prims.iter().enumerate().filter_map(|(i, p)| Some((named_from(&p.1)?, i as u32))).collect();
        named.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self { parts, side: cache.side, sided, named, lit: vec![], count: 0, lost })
    }

    /// The number `lit` goes by: the same while the same things stand out.
    fn highlight(&mut self, lit: &Lit) -> u32 {
        if let Some(at) = self.lit.iter().position(|(_, net, ids, rest)| *net == lit.net && ids.as_ref() == lit.ids && *rest == lit.rest) {
            return self.lit[at].0;
        }
        self.count += 1;
        self.lit.truncate(2 * VIEWS);
        self.lit.insert(0, (self.count, lit.net, lit.ids.cloned(), lit.rest));
        self.count
    }

    fn part(&mut self, of: Of) -> Option<&mut Part> {
        self.parts.iter_mut().find(|p| p.0 == of).map(|p| &mut p.1)
    }

    /// Primitive `i` became `now`, painted as before; false when the board has to be put together
    /// again.
    pub(super) fn change(&mut self, i: usize, was: &Prim, now: &Prim, tess: Option<&Tess>) -> bool {
        if named_from(&was.1) != named_from(&now.1) || drill(&was.1).is_some() != drill(&now.1).is_some() {
            return false;
        }
        let of = i as u32;
        let mut new = Shapes::default();
        new.prim(of, &self.side.see(&now.1), tess);
        let (net, hole) = (was.2 != now.2, drill(&now.1).map(|h| holed(of, h)));
        if new.far || hole.as_ref().is_some_and(|h| h.far) {
            return false;
        }
        self.sided |= two_sided(&now.1);
        let Some(part) = self.part(Of::Layer(now.0, paint_group(&now.1))) else { return false };
        if net {
            part.inked.clear();
        }
        if !part.replace(of, &new) {
            return false;
        }
        hole.is_none_or(|hole| self.part(Of::Holes(now.0)).is_some_and(|p| p.replace(of, &hole)))
    }

    /// Put the parts that are drawn from the whole board together again; false when one of them is
    /// too far out.
    pub(super) fn reshape(&mut self, cache: &BoardCache, b: &pcb::Board, outline: bool) -> bool {
        let lost = self.lost.clone();
        let mut of: Vec<Of> = if outline { vec![Of::Ground, Of::Edges] } else { vec![] };
        for (l, ..) in bodies(b) {
            if !of.contains(&Of::Bodies(l)) {
                of.push(Of::Bodies(l));
            }
        }
        self.parts.retain(|p| !matches!(p.0, Of::Bodies(_)) || of.contains(&p.0));
        for of in of {
            let new = shapes(&Source::of(cache), b, of);
            if new.far {
                return false;
            }
            match self.part(of) {
                Some(p) if p.shapes.marks == new.marks && !matches!(of, Of::Ground) => {}
                Some(p) => *p = Part::new(new, &lost),
                None => self.parts.push((of, Part::new(new, &lost))),
            }
        }
        true
    }
}

/// The [`drill`]ed hole of primitive `of`, round or a slot.
fn holed(of: u32, hole: Hole) -> Shapes {
    let mut s = Shapes::default();
    s.hole(of, hole);
    s
}

/// The outline of each 3D body, with the mechanical layer it is on and its part's place.
fn bodies(b: &pcb::Board) -> impl Iterator<Item = (pcb::Layer, u32, Vec<Point>)> + '_ {
    let flip = b.flip();
    b.components.iter().enumerate().flat_map(move |(n, c)| {
        let pl = c.placement.xf();
        c.footprint.bodies.iter().filter(|x| x.outline.len() > 2).map(move |body| {
            let l = if pl.mirror { body.layer.other_side(flip) } else { body.layer };
            (l, n as u32, body.outline.iter().map(|q| pl.apply(*q)).collect())
        })
    })
}

/// What of a [`BoardCache`] the shapes are made from, to read on any thread.
struct Source<'a> {
    prims: &'a [Prim],
    tess: &'a [Option<Tess>],
    layers: &'a [(pcb::Layer, Vec<usize>)],
    shape: &'a Tess,
    edges: &'a [Vec<Point>],
    side: PadSide,
}

impl<'a> Source<'a> {
    fn of(c: &'a BoardCache) -> Self {
        Self { prims: &c.prims, tess: &c.tess, layers: &c.layers, shape: &c.shape, edges: &c.edges, side: c.side }
    }
}

fn shapes(cache: &Source, b: &pcb::Board, of: Of) -> Shapes {
    let mut s = Shapes::default();
    let on = |l: pcb::Layer| cache.layers.iter().filter(move |x| x.0 == l).flat_map(|x| &x.1).copied();
    match of {
        Of::Ground => s.fill(0, Ink::Copper, cache.shape),
        Of::Edges => s.run(0, Ink::Copper, |s| cache.edges.iter().for_each(|e| s.ring(e))),
        Of::Layer(l, group) => {
            for i in on(l).filter(|&i| paint_group(&cache.prims[i].1) == group) {
                s.prim(i as u32, &cache.side.see(&cache.prims[i].1), cache.tess[i].as_ref());
            }
        }
        Of::Holes(l) => {
            for (i, hole) in on(l).filter_map(|i| Some((i, drill(&cache.prims[i].1)?))) {
                s.hole(i as u32, hole);
            }
        }
        Of::Bodies(l) => bodies(b).filter(|x| x.0 == l).for_each(|(_, n, ring)| s.run(n, Ink::Copper, |s| s.ring(&ring))),
    }
    s
}

/// How many primitives that may have a name are looked at one by one rather than found in the tree.
const FEW: usize = 2048;

/// [`super::board_cached`] on the graphics card; false when it cannot be.
pub(super) fn draw(p: &egui::Painter, xf: &Xf, cache: &mut BoardCache, b: &pcb::Board, looks: &Looks, lit: Lit) -> bool {
    let Some(format) = format(p.ctx()) else { return false };
    let mut kept = match cache.kept.take() {
        Some(Ok(k)) if !k.lost.load(Ordering::Relaxed) && (k.side == cache.side || !k.sided) => k,
        // Not for the graphics card, as the last time.
        Some(Err(why)) => return plainly(p.ctx(), cache, why),
        _ => match Kept::build(cache, b) {
            Ok(k) => Box::new(k),
            Err(why) => return plainly(p.ctx(), cache, why),
        },
    };
    let point = p.ctx().pixels_per_point();
    let clip = p.clip_rect();
    let nm = [xf.centre.x, xf.centre.y].map(|v| f64::from(v) * f64::from(super::NM_PER_MIL));
    let whole = nm.map(|v| v.round().clamp(-(FURTHEST as f64), FURTHEST as f64));
    let view = View {
        centre: whole.map(|v| v as i32),
        rest: [(nm[0] - whole[0]) as f32, (nm[1] - whole[1]) as f32],
        origin: [xf.screen.x * point, xf.screen.y * point],
        size: [1.0; 2],
        zoom: xf.zoom / super::NM_PER_MIL * point,
        point,
        linear: 0,
        unused: 0,
    };
    let seen: Bounds = [xf.world(clip.left_top()), xf.world(clip.right_bottom())].into_iter().collect();
    // Lines are a point wide at the least, and edges soft.
    let seen = seen.inflate((2.0 / xf.zoom * super::NM_PER_MIL) as Coord + 1);
    let lost = kept.lost.clone();
    let number = kept.highlight(&lit);
    let fade = |i: u32| {
        let (_, k, net) = &cache.prims[i as usize];
        lit.fade(cache.owners[i as usize], *net) * opacity(k)
    };
    let plain = |c: Color32| Inks { lit: 0, opacity: [100; 9], ..Inks::new(c, c, (c, None)) };
    let mut steps: Vec<Step> = vec![];
    let add = |kept: &mut Kept, of: Of, inks: Inks, steps: &mut Vec<Step>| {
        if let Some(part) = kept.part(of) {
            let all = matches!(of, Of::Layer(..) | Of::Holes(_));
            let ink = part.ink(inks, &lost, |i| match of {
                Of::Holes(_) => f32::from(opacity(&cache.prims[i as usize].1) > 0.0),
                _ if all => fade(i),
                _ => 1.0,
            });
            part.steps(&seen, xf.zoom / super::NM_PER_MIL, ink, steps);
        }
    };
    let flush = |steps: &mut Vec<Step>| {
        if !steps.is_empty() {
            p.add(egui_wgpu::Callback::new_paint_callback(clip, Board { view, format, steps: std::mem::take(steps), bind: Default::default() }));
        }
    };
    if !cache.edges.is_empty() {
        add(&mut kept, Of::Ground, plain(looks.palette.board()), &mut steps);
        add(&mut kept, Of::Edges, plain(looks.palette.edge()), &mut steps);
    }
    let names = names(&kept, cache, xf, &seen);
    let show_holes = looks.visible(pcb::Layer::MultiLayer);
    let bright = |i: usize| (i, lit.fade(cache.owners[i], cache.prims[i].2));
    for (n, &l) in looks.order.iter().enumerate().filter(|(_, l)| looks.visible(**l)) {
        let inks = Inks { lit: number, ..looks.inks(l) };
        for groups in [&[0, 1][..], &[2]] {
            groups.iter().for_each(|g| add(&mut kept, Of::Layer(l, *g), inks, &mut steps));
            let on = |i: &usize| {
                let (layer, k, _) = &cache.prims[*i];
                *layer == l && groups.contains(&paint_group(k)) && (!show_holes || drill(k).is_none())
            };
            let mut labels = names.iter().copied().filter(on).peekable();
            if labels.peek().is_some() {
                flush(&mut steps);
                super::board_draw::net_labels(p, xf, b, cache, labels.map(bright), &looks.later(n), &|l| looks.label_ink(l));
            }
        }
    }
    if super::SHOW_BODIES.load(Ordering::Relaxed) {
        let on: Vec<pcb::Layer> = kept.parts.iter().filter_map(|p| if let Of::Bodies(l) = p.0 { Some(l) } else { None }).collect();
        for l in on.into_iter().filter(|l| looks.visible(*l)) {
            add(&mut kept, Of::Bodies(l), plain(looks.color(l)), &mut steps);
        }
    }
    if show_holes {
        let on: Vec<pcb::Layer> = kept.parts.iter().filter_map(|p| if let Of::Holes(l) = p.0 { Some(l) } else { None }).collect();
        for l in on.into_iter().filter(|l| looks.visible(*l)) {
            let c = looks.palette.hole();
            add(&mut kept, Of::Holes(l), Inks::new(c, c, (c, None)), &mut steps);
        }
    }
    flush(&mut steps);
    if show_holes {
        let drilled = names.iter().copied().filter(|&i| drill(&cache.prims[i].1).is_some() && looks.visible(cache.prims[i].0) && opacity(&cache.prims[i].1) > 0.0);
        super::board_draw::net_labels(p, xf, b, cache, drilled.map(bright), &[], &|l| looks.label_ink(l));
    }
    cache.kept = Some(Ok(kept));
    true
}

/// Leave the board to egui's painter because of `why`.
fn plainly(ctx: &egui::Context, cache: &mut BoardCache, why: Plain) -> bool {
    say(ctx, why);
    cache.kept = Some(Err(why));
    false
}

/// The primitives in `view` big enough on the screen to have a name on them, in board order.
fn names(kept: &Kept, cache: &BoardCache, xf: &Xf, view: &Bounds) -> Vec<usize> {
    let zoom = xf.zoom / super::NM_PER_MIL;
    // A hair more than can have one: net_labels looks again.
    let big = kept.named.partition_point(|n| n.0 <= zoom * 1.001);
    let mut out: Vec<usize> = if big <= FEW {
        kept.named[..big].iter().map(|n| n.1 as usize).filter(|&i| view.intersects(&super::bounds(&cache.prims[i].1, None))).collect()
    } else {
        cache.within(*view).filter(|&i| named_from(&cache.prims[i].1).is_some_and(|z| z <= zoom * 1.001)).collect()
    };
    out.sort_unstable();
    out
}

#[cfg(test)]
pub(super) mod tests;
