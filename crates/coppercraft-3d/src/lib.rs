//! The 3D board: board, mask, copper, finish, silk and component bodies as meshes, drawn with
//! SolidCraft's viewport camera and rasterizer. Millimetres, Z up, the board's bottom face at
//! z = 0 and its top at its thickness.

pub mod bodies;
pub mod board;
pub mod clearance;
pub mod geo;
mod cases;
mod kinds;
pub mod paint;
mod shapes;
pub mod simplify;
pub mod studio;

use std::collections::HashMap;
use std::sync::Arc;

pub use cad_mesh::Mesh;
pub use cad_values::Vec3;
use coppercraft_model::pcb;
pub use solidcraft_viewport::{Camera, Rgb, Scene, SceneMesh, StandardView, ease_in_out};
use solidcraft_viewport::vec::Bounds;

pub use bodies::{Body3d, ModelRef, ModelStatus, Models, NoModels, Source, Xf};
pub use board::{Look, Material};

/// What a piece of the 3D board is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Board(Material),
    /// A component's body, by its index in [`Board3d::bodies`].
    Body(usize),
}

#[derive(Clone)]
pub struct Piece {
    pub what: What,
    pub color: Rgb,
    /// In board space, or with `xf` in the model's own frame: parts that share a model share
    /// this mesh, and each is drawn through its own map.
    pub mesh: Arc<Mesh>,
    pub xf: Option<Xf>,
    /// The box around the piece in board space, so picking and culling skip what they miss.
    pub bounds: Bounds,
}

impl Piece {
    pub fn new(what: What, color: Rgb, mesh: Arc<Mesh>) -> Piece {
        let bounds = local_bounds(&mesh);
        Piece { what, color, mesh, xf: None, bounds }
    }

    /// A piece drawn through `xf`, its box taken from the mesh.
    pub fn at(what: What, color: Rgb, mesh: Arc<Mesh>, xf: Xf) -> Piece {
        let local = local_bounds(&mesh);
        Piece::placed(what, color, mesh, xf, &local)
    }

    fn placed(what: What, color: Rgb, mesh: Arc<Mesh>, xf: Xf, local: &Bounds) -> Piece {
        let mut bounds = Bounds::EMPTY;
        if !local.is_empty() {
            for i in 0..8 {
                let pick = |bit: usize, lo: f64, hi: f64| if i & bit == 0 { lo } else { hi };
                bounds.add(xf.p(Vec3::new(pick(1, local.min.x, local.max.x), pick(2, local.min.y, local.max.y), pick(4, local.min.z, local.max.z))));
            }
        }
        Piece { what, color, mesh, xf: Some(xf), bounds }
    }

    /// The mesh in board space: the shared mesh itself, or a placed copy of it.
    pub fn world(&self) -> Arc<Mesh> {
        match &self.xf {
            None => self.mesh.clone(),
            Some(xf) => {
                let mut out = geo::Builder::default();
                out.append(&self.mesh, |p| xf.p(p), |n| xf.d(n), xf.flips());
                Arc::new(out.mesh)
            }
        }
    }
}

fn local_bounds(m: &Mesh) -> Bounds {
    let mut bounds = Bounds::EMPTY;
    m.positions.iter().for_each(|v| bounds.add(*v));
    bounds
}

/// What the 3D view may hold, so a board with thousands of detailed models cannot exhaust the
/// machine: past either limit, parts show their generated body instead of their model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Geometry on the GPU (each distinct mesh once), bytes. The CPU copy is about twice this.
    pub bytes: usize,
    /// Triangles drawn, counting every placed copy.
    pub triangles: usize,
}

impl Limits {
    /// The app's 3D view: well within any machine that runs it.
    pub const VIEW: Limits = Limits { bytes: 640 << 20, triangles: 30_000_000 };
}

/// The bytes a mesh takes on the GPU: position and normal as f32, three u32 indices.
pub fn gpu_bytes(m: &Mesh) -> usize {
    m.positions.len() * 24 + m.triangles.len() * 12
}

/// Meshes kept from one build to the next: an unchanged board keeps its copper and core, and a
/// part that has not changed (same component, same board thickness) keeps its meshes instead of
/// being built, or its model placed, again.
#[derive(Default)]
pub struct BodyCache {
    /// The board as last built (pads and footprint silk come from its components), with its
    /// copper, mask, silk and core pieces.
    board: Option<(pcb::Board, bool, Vec<Piece>)>,
    parts: HashMap<coppercraft_model::Id, Part>,
    /// The models in use by the address of their mesh, each with its meshes by colour, so parts that share one share them.
    painted: HashMap<usize, Painted>,
    /// No limits unless set: exports and checks see every model.
    pub limits: Option<Limits>,
}

/// A model's mesh and the same mesh split by colour (None is the part's own colour).
type Painted = (Arc<Mesh>, Vec<(Option<Rgb>, Arc<Mesh>)>);

/// A part as last built: its component, the board thickness it sits on, its body, its pieces
/// and whether its generated body stands in for its model.
type Part = (pcb::Component, f64, BodyInfo, Vec<(Rgb, Arc<Mesh>, Option<Xf>)>, Stand);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stand {
    /// Its model, or a generated body because it has none.
    No,
    /// No pieces are drawn while the model is loading.
    Loading,
    /// A model of its cannot be read: it shows the others it has, or a generated body.
    Missing,
    /// The model would take the view past its limits.
    Capped,
}

impl BodyCache {
    /// Forgets the parts drawn without their model, so the next build asks for it again: call
    /// it when models have arrived from the background.
    pub fn retry(&mut self) {
        self.parts.retain(|_, p| p.4 == Stand::No);
    }

    /// Forgets the parts the limits left without their model once a part has gone from `b` or has
    /// other models, as they may fit now. Asking at every build would load and split them each time.
    fn retry_capped(&mut self, b: &pcb::Board) {
        if self.parts.values().all(|p| p.4 != Stand::Capped) {
            return;
        }
        let refs = |c: &pcb::Component| bodies::models_of(c).into_iter().map(|(r, _)| r).collect::<Vec<_>>();
        let now: HashMap<_, _> = b.components.iter().map(|c| (c.id, c)).collect();
        if self.parts.iter().any(|(id, p)| now.get(id).is_none_or(|c| p.0 != ***c && refs(&p.0) != refs(c))) {
            self.parts.retain(|_, p| p.4 != Stand::Capped);
        }
    }
}

/// A board ready to draw in 3D.
#[derive(Clone)]
pub struct Board3d {
    pub pieces: Vec<Piece>,
    /// Detailed scenes carry one per component, in the board's component order.
    pub bodies: Vec<BodyInfo>,
    pub bounds: Bounds,
    /// Laminate plus copper, mm.
    pub thickness: f64,
    /// Parts with no visible body yet because their model is loading.
    pub loading: usize,
    /// Parts with a model that could not be read: they show their other models, or their
    /// generated body.
    pub missing: usize,
    /// Parts with a model that show their generated body because the view's limits were reached.
    pub capped: usize,
}

impl Board3d {
    /// Takes out the bodies guessed from pads or a courtyard, for parts of `b` that have no model
    /// (or one that cannot be read) and no body drawn in their footprint.
    pub fn drop_guessed_bodies(&mut self, b: &pcb::Board) {
        let guessed = |i: usize| matches!(self.bodies[i].source, Source::Generated { .. }) && !b.components[i].footprint.bodies.iter().any(|b| b.outline.len() > 2);
        self.pieces.retain(|p| !matches!(p.what, What::Body(i) if guessed(i)));
    }
}

/// A component's body: where it came from and how tall it stands.
#[derive(Debug, Clone)]
pub struct BodyInfo {
    pub designator: String,
    pub source: Source,
    pub height: f64,
    pub bottom: bool,
    /// How many of the part's models could not be read.
    pub unread: usize,
}

/// The board in 3D: the bare board and a body for every component.
pub fn build(b: &pcb::Board, models: &dyn Models) -> Board3d {
    build_cached(b, models, &mut BodyCache::default())
}

/// [`build`], taking the bodies of unchanged parts from `cache` and leaving this build's there.
pub fn build_cached(b: &pcb::Board, models: &dyn Models, cache: &mut BodyCache) -> Board3d {
    build_scene(b, models, cache, false)
}

/// Detailed geometry for the interactive viewer. Planar board faces can be
/// triangulated independently of their outer walls since no solid is exported.
pub fn build_display_cached(b: &pcb::Board, models: &dyn Models, cache: &mut BodyCache) -> Board3d {
    build_scene(b, models, cache, true)
}

fn build_scene(b: &pcb::Board, models: &dyn Models, cache: &mut BodyCache, display: bool) -> Board3d {
    let t = board::thickness(b);
    let previous = cache.board.take();
    if previous.as_ref().is_some_and(|(_, was_display, _)| *was_display != display) {
        cache.parts.clear();
    }
    let cached = previous.and_then(|(was, was_display, pieces)| {
        (was == *b && was_display == display).then_some(pieces)
    });
    cache.retry_capped(b);
    let fresh = |c: &pcb::Component| !cache.parts.get(&c.id).is_some_and(|e| e.0 == *c && e.1 == t);
    let wanted: Vec<ModelRef> = b.components.iter().filter(|c| fresh(c)).flat_map(|c| bodies::models_of(c)).map(|(r, _)| r).collect();
    let build_board = || {
        let look = Look::of(b);
        let meshes = if display { board::display_meshes(b, t) } else { board::meshes(&board::Flat::of(b), t) };
        meshes.into_iter()
            .map(|(m, mesh)| Piece::new(What::Board(m), look.colour(m), Arc::new(mesh))).collect::<Vec<_>>()
    };

    let mut build_parts = || {
        models.prefetch(&wanted);
        part_entries(b, t, models, cache)
    };
    let (mut pieces, parts) = match cached {
        Some(pieces) => (pieces, build_parts()),
        None if display && b.items.len() >= 4_096 && !wanted.is_empty()
            && std::thread::available_parallelism().is_ok_and(|cores| cores.get() >= 4) =>
        {
            // The board and model builders share immutable design data. Keep the model provider on
            // this thread, which owns it, alongside its body cache, and the board on the threads
            // this one belongs to: a window's job must not take the ones the window draws with.
            let mut board = None;
            let parts = rayon::in_place_scope(|scope| {
                scope.spawn(|_| board = Some(build_board()));
                build_parts()
            });
            (board.expect("the scope waited for the board"), parts)
        }
        None => (build_board(), build_parts()),
    };
    cache.board = Some((b.clone(), display, pieces.clone()));

    // The limits count the board too, so they are applied once both are built.
    let (mut bytes, mut tris) = (pieces.iter().map(|p| gpu_bytes(&p.mesh)).sum::<usize>(), pieces.iter().map(|p| p.mesh.triangles.len()).sum::<usize>());
    let (mut infos, mut kept) = (Vec::with_capacity(parts.len()), HashMap::new());
    let (mut loading, mut missing, mut capped) = (0, 0, 0);
    // Each distinct mesh is counted (and its box found) once, however many parts use it.
    let mut seen: HashMap<*const Mesh, Bounds> = HashMap::new();
    let limits = cache.limits;
    for (i, (c, mut entry)) in b.components.iter().zip(parts).enumerate() {
        if let Some(lim) = limits
            && matches!(entry.3.first(), Some((_, _, Some(_))))
        {
            let more: usize = entry.3.iter().filter(|(_, m, _)| !seen.contains_key(&Arc::as_ptr(m))).map(|(_, m, _)| gpu_bytes(m)).sum();
            if bytes + more > lim.bytes || tris + entry.3.iter().map(|(_, m, _)| m.triangles.len()).sum::<usize>() > lim.triangles {
                entry = generated_part(c, t, Stand::Capped);
            }
        }
        loading += usize::from(entry.4 == Stand::Loading);
        missing += usize::from(entry.4 == Stand::Missing);
        capped += usize::from(entry.4 == Stand::Capped);
        infos.push(entry.2.clone());
        for (col, m, xf) in &entry.3 {
            tris += m.triangles.len();
            pieces.push(match xf {
                Some(xf) => {
                    let local = seen.entry(Arc::as_ptr(m)).or_insert_with(|| {
                        bytes += gpu_bytes(m);
                        local_bounds(m)
                    });
                    Piece::placed(What::Body(i), *col, m.clone(), *xf, local)
                }
                None => {
                    bytes += gpu_bytes(m);
                    Piece::new(What::Body(i), *col, m.clone())
                }
            });
        }
        kept.insert(c.id, entry);
    }
    cache.parts = kept;
    // Models no part uses any more are let go.
    let used: std::collections::HashSet<*const Mesh> = cache.parts.values().flat_map(|p| p.3.iter().map(|(_, m, _)| Arc::as_ptr(m))).collect();
    cache.painted.retain(|_, (_, by)| by.iter().any(|(_, m)| used.contains(&Arc::as_ptr(m))));
    assembled(pieces, infos, t, loading, missing, capped)
}

/// A part drawn from its footprint.
fn generated_part(c: &pcb::Component, t: f64, stand: Stand) -> Part {
    let frame = bodies::Frame::new(c, t + board::COPPER, -board::COPPER);
    let body = bodies::generated(c, &frame);
    let info = BodyInfo { designator: body.designator, source: body.source, height: body.height, bottom: body.bottom, unread: 0 };
    (c.clone(), t, info, body.pieces.into_iter().map(|(col, m)| (col, Arc::new(m), None)).collect(), stand)
}

/// Every component's part, in board order: from the cache when unchanged, else built.
fn part_entries(b: &pcb::Board, t: f64, models: &dyn Models, cache: &mut BodyCache) -> Vec<Part> {
    b.components.iter().map(|c| match cache.parts.remove(&c.id) {
        Some(e) if e.0 == **c && e.1 == t => e,
        _ => {
            let frame = bodies::Frame::new(c, t + board::COPPER, -board::COPPER);
            let (mut placed, mut pending, mut unread) = (vec![], false, 0);
            for (model, body) in bodies::models_of(c) {
                match models.status(&model) {
                    ModelStatus::Ready(mesh) => placed.push(bodies::place(c, &frame, model, body, mesh)),
                    ModelStatus::Pending => pending = true,
                    ModelStatus::Unavailable => unread += 1,
                }
            }
            let stand = if unread > 0 { Stand::Missing } else { Stand::No };
            let info = |source, height| BodyInfo { designator: c.designator.clone(), source, height, bottom: frame.flips(), unread };
            if pending {
                return ((**c).clone(), t, info(Source::Loading, 0.0), vec![], Stand::Loading);
            }
            let Some(first) = placed.first() else {
                let mut part = generated_part(c, t, stand);
                part.2.unread = unread;
                return part;
            };
            let info = info(Source::Model(first.model.clone()), bodies::tallest(&placed));
            let pieces = placed.iter().flat_map(|pl| {
                let (_, painted) = cache.painted.entry(Arc::as_ptr(&pl.mesh) as usize).or_insert_with(|| (pl.mesh.clone(), paint::split(&pl.mesh)));
                painted.iter().map(|(col, m)| (col.unwrap_or(pl.colour), m.clone(), Some(pl.xf))).collect::<Vec<_>>()
            }).collect();
            ((**c).clone(), t, info, pieces, stand)
        }
    }).collect()
}

fn assembled(pieces: Vec<Piece>, infos: Vec<BodyInfo>, t: f64, loading: usize, missing: usize, capped: usize) -> Board3d {
    let mut bounds = Bounds::EMPTY;
    for p in &pieces {
        if !p.bounds.is_empty() {
            bounds.add(p.bounds.min);
            bounds.add(p.bounds.max);
        }
    }
    Board3d { pieces, bodies: infos, bounds, thickness: t, loading, missing, capped }
}

/// The scene the viewport draws: every piece on a dark backdrop.
pub fn scene(b: &Board3d) -> Scene {
    Scene {
        meshes: b.pieces.iter().map(|p| SceneMesh::solid(p.world(), p.color)).collect(),
        background: Some((Rgb(58, 64, 76), Rgb(22, 24, 30))),
        radius: radius(b),
        ..Scene::default()
    }
}

/// A camera fitted to the board for a named view: `iso` (the default), `top`, `bottom`,
/// `front`, `back`, `left`, `right`, or `yaw,pitch` in degrees. A leading `flip ` (or `flipped`)
/// turns the board over, as View > Flip Board does.
pub fn camera(b: &Board3d, view: &str, aspect: f64) -> Result<Camera, String> {
    let mut cam = Camera::default();
    let v = view.trim().to_ascii_lowercase();
    let (flip, v) = match v.strip_prefix("flip") {
        Some(rest) => (true, rest.trim_start_matches("ped").trim().to_string()),
        None => (false, v),
    };
    let v = if v.is_empty() { "iso".to_string() } else { v };
    if let Some((y, p)) = v.split_once(',') {
        let (y, p): (f64, f64) = (y.trim().parse().map_err(|_| format!("bad yaw in view {view:?}: use \"yaw,pitch\" in degrees"))?, p.trim().parse().map_err(|_| format!("bad pitch in view {view:?}: use \"yaw,pitch\" in degrees"))?);
        cam.yaw = y.to_radians();
        cam.pitch = p.clamp(-89.99, 89.99).to_radians();
    } else {
        let sv = StandardView::parse(&v).ok_or_else(|| format!("unknown 3D view {view:?}: use iso, top, bottom, front, back, left, right or \"yaw,pitch\" in degrees, optionally after \"flip\""))?;
        cam.set_view(sv);
        if sv == StandardView::Iso {
            // Looking down on the board from the front left, a little steeper than a cube's iso.
            cam.yaw = -0.5;
            cam.pitch = 0.75;
        }
    }
    if flip {
        flip_board(&mut cam);
    }
    if !cam.fit_aspect(&b.bounds, aspect) {
        cam.fit(&b.bounds);
    }
    Ok(cam)
}

/// View > Flip Board: look at the other face, turned left to right as the board itself turns.
pub fn flip_board(cam: &mut Camera) {
    cam.pitch = -cam.pitch;
    cam.yaw = (cam.yaw + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
}

/// Top view (key 0 in the 3D view), keeping which face is up.
pub fn top_view(cam: &mut Camera, b: &Board3d, aspect: f64) {
    let below = cam.pitch < 0.0;
    cam.set_view(if below { StandardView::Bottom } else { StandardView::Top });
    if below {
        cam.yaw = std::f64::consts::PI;
    }
    if !cam.fit_aspect(&b.bounds, aspect) {
        cam.fit(&b.bounds);
    }
}

/// The board drawn in RGBA, `w` by `h`.
pub fn render(b: &Board3d, cam: &Camera, w: usize, h: usize) -> solidcraft_viewport::Canvas {
    solidcraft_viewport::render(&scene(b), cam, w.max(1), h.max(1))
}

/// The longest side of a PNG picture, as for those of the flat board: one of 100,000 needs 30 GB.
const MAX_SIDE: usize = 4096;

/// A PNG picture of the board from a named view ([`camera`]), made smaller in the same shape when
/// it would be longer than [`MAX_SIDE`].
pub fn png(b: &Board3d, view: &str, w: usize, h: usize) -> Result<Vec<u8>, String> {
    let most = w.max(h);
    let fit = |n: usize| if most > MAX_SIDE { (n as f64 * MAX_SIDE as f64 / most as f64).round() as usize } else { n };
    let (w, h) = (fit(w), fit(h));
    let cam = camera(b, view, w as f64 / h.max(1) as f64)?;
    solidcraft_viewport::render_png(&scene(b), &cam, w.max(1), h.max(1)).ok_or_else(|| "could not encode the 3D picture".into())
}

/// The board alone on a clear background, from a named view ([`camera`]), in straight RGBA.
pub fn cutout(b: &Board3d, view: &str, w: usize, h: usize) -> Result<solidcraft_viewport::Canvas, String> {
    let (w, h) = (w.clamp(1, MAX_SIDE), h.clamp(1, MAX_SIDE));
    let cam = camera(b, view, w as f64 / h as f64)?;
    Ok(solidcraft_viewport::render_transparent(&scene(b), &cam, w, h))
}

/// The radius the camera's clip planes keep in view.
pub fn radius(b: &Board3d) -> f64 {
    (b.bounds.diagonal() * 0.5).max(1.0) * 4.0
}

/// The GPU view-projection matrix (column-major) and the view, key-light and highlight directions.
pub fn gpu_view(b: &Board3d, cam: &Camera, aspect: f64) -> ([[f32; 4]; 4], [[f32; 3]; 3]) {
    use solidcraft_viewport::vec::Vec3Ops;
    let (right, up, view) = cam.basis();
    let key = (view * 0.8 - right * 0.3 + up * 0.35).normalized().unwrap_or(view);
    let half = (key + view).normalized().unwrap_or(view);
    let f = |d: Vec3| [d.x as f32, d.y as f32, d.z as f32];
    (cam.view_proj(aspect, radius(b)).to_f32(), [f(view), f(key), f(half)])
}

/// The component (its index on the board) whose body the ray from `o` along `d` meets first.
pub fn pick(b: &Board3d, o: Vec3, d: Vec3) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for p in &b.pieces {
        let What::Body(i) = p.what else { continue };
        if enters(o, d, &p.bounds).is_none_or(|t| best.is_some_and(|(bt, _)| t > bt)) {
            continue;
        }
        // A placed piece is tested in its model's frame: the ray goes there instead (rigid, so
        // distances along it are the same).
        let (o, d) = match &p.xf {
            Some(xf) => {
                let back = xf.inverse();
                (back.p(o), back.d(d))
            }
            None => (o, d),
        };
        for t in &p.mesh.triangles {
            let [a, b1, c] = t.map(|k| p.mesh.positions[k as usize]);
            if let Some(t) = hit(o, d, a, b1, c)
                && best.is_none_or(|(bt, _)| t < bt)
            {
                best = Some((t, i));
            }
        }
    }
    best.map(|(_, i)| i)
}

/// Where along the ray it enters the box (the slab test), if it meets it ahead.
fn enters(o: Vec3, d: Vec3, b: &Bounds) -> Option<f64> {
    if b.is_empty() {
        return None;
    }
    let (mut near, mut far) = (f64::MIN, f64::MAX);
    for (o, d, lo, hi) in [(o.x, d.x, b.min.x, b.max.x), (o.y, d.y, b.min.y, b.max.y), (o.z, d.z, b.min.z, b.max.z)] {
        if d.abs() < 1e-12 {
            if o < lo - 1e-9 || o > hi + 1e-9 {
                return None;
            }
            continue;
        }
        let (a, c) = ((lo - o) / d, (hi - o) / d);
        near = near.max(a.min(c));
        far = far.min(a.max(c));
    }
    (near <= far + 1e-9 && far >= 0.0).then_some(near.max(0.0))
}

/// Where along the ray it meets the triangle (Moller and Trumbore), either side facing.
fn hit(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f64> {
    let (e1, e2) = (b - a, c - a);
    let cross = |u: Vec3, v: Vec3| Vec3::new(u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x);
    let dot = |u: Vec3, v: Vec3| u.x * v.x + u.y * v.y + u.z * v.z;
    let pv = cross(d, e2);
    let det = dot(e1, pv);
    if det.abs() < 1e-12 {
        return None;
    }
    let s = o - a;
    let u = dot(s, pv) / det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) / det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(dot(e2, q) / det).filter(|t| *t > 0.0)
}

/// The board with the bodies of the components in `sel` (board indices) lit in the selection
/// colour, as Altium shows a selection in 3D. Meshes are shared, only colours change.
pub fn highlighted(b: &Board3d, sel: &[usize]) -> Board3d {
    let mut out = b.clone();
    for p in &mut out.pieces {
        if let What::Body(i) = p.what
            && sel.contains(&i)
        {
            let mix = |c: u8, h: u8| (f64::from(c) * 0.45 + f64::from(h) * 0.55).round() as u8;
            p.color = Rgb(mix(p.color.0, 120), mix(p.color.1, 200), mix(p.color.2, 255));
        }
    }
    out
}

/// The board without its parts: the 3D view with 3D Bodies off. Meshes are shared.
pub fn without_bodies(b: &Board3d) -> Board3d {
    let mut out = b.clone();
    out.pieces.retain(|p| !matches!(p.what, What::Body(_)));
    out
}

/// The point under the middle of the box at the board's mid-plane (half its thickness), for orbiting about.
pub fn centre(b: &Board3d) -> Vec3 {
    let c = b.bounds.center();
    Vec3::new(c.x, c.y, b.thickness / 2.0)
}

#[cfg(test)]
mod tests;
