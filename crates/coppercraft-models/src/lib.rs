//! Part 3D models for [`coppercraft_3d::build`]: a STEP file (embedded in the project, or on disk with
//! `${VAR}` paths as KiCad writes them) read with SolidCraft's reader and meshed.
//!
//! Each model is read once per process and kept by the hash of its content (a file on disk by
//! its resolved path), so the 3D view, which rebuilds on every edit, does not read it again.
//! A model that cannot be read is remembered too and the part keeps its generated body. A build
//! asks for all its models first, and those not yet read are read in parallel.
//!
//! Meshing a STEP file is slow, so meshes are also kept on disk (see [`disk`]) by the hash of the
//! file's bytes: the next session, or the next DRC run from the CLI, skips the mesher.

pub mod background;
pub mod disk;
mod quick;

use cad_mesh::Mesh;
use coppercraft_3d::{ModelRef, Models, paint};
use coppercraft_model::{Id, Project};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// The folders where KiCad's installers put its stock models.
pub fn kicad_folders() -> Vec<PathBuf> {
    if cfg!(windows) {
        return ["10.0", "9.0", "8.0"].iter().map(|v| format!("C:\\Program Files\\KiCad\\{v}\\share\\kicad\\3dmodels").into()).collect();
    }
    ["/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels", "/usr/share/kicad/3dmodels", "/usr/local/share/kicad/3dmodels"].map(PathBuf::from).to_vec()
}

/// Where KiCad keeps its stock models when `KICAD10_3DMODEL_DIR` is not set.
static KICAD_MODELS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let places = kicad_folders();
    places.iter().find(|p| p.is_dir()).unwrap_or(&places[0]).to_string_lossy().into_owned()
});

/// The models of one project: its embedded STEP files and any file a footprint names.
pub struct StepModels<'a> {
    project: &'a Project,
    display: bool,
    /// The cache key of each embedded model asked for. It takes a pass over the whole file, and
    /// many parts share a model.
    keys: Mutex<HashMap<Id, u64>>,
}

impl<'a> StepModels<'a> {
    pub fn new(project: &'a Project) -> Self {
        StepModels { project, display: false, keys: Default::default() }
    }

    /// The model geometry for the interactive view, at SolidCraft display quality.
    pub fn for_display(project: &'a Project) -> Self {
        StepModels { project, display: true, keys: Default::default() }
    }
}

type Cache = Mutex<HashMap<u64, Option<Arc<Mesh>>>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn rough_cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn hash_of(tag: &str, bytes: &[u8], display: bool) -> u64 {
    let mut h = DefaultHasher::new();
    (tag, display).hash(&mut h);
    bytes.hash(&mut h);
    h.finish()
}

/// `${VAR}` filled from the environment (KiCad's model directory has a default); none when a
/// variable is unknown.
pub fn expand(path: &str) -> Option<PathBuf> {
    let mut out = String::new();
    let mut rest = path;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let end = rest[at..].find('}')? + at;
        let name = &rest[at + 2..end];
        let value = std::env::var(name).ok().or_else(|| (name.starts_with("KICAD") && name.ends_with("_3DMODEL_DIR")).then(|| KICAD_MODELS.clone()))?;
        out.push_str(&value);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(PathBuf::from(out))
}

/// The file to read for a model named `path`: for a VRML one (`.wrl`), which only KiCad shows, the
/// STEP file of the same name KiCad's libraries keep beside it.
pub fn step_file(path: PathBuf) -> PathBuf {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wrl")) {
        return path;
    }
    ["step", "stp", "STEP", "STP"].iter().map(|e| path.with_extension(e)).find(|p| p.is_file()).unwrap_or(path)
}

/// A STEP file's visible bodies as one mesh in millimetres, in the file's own frame. Each
/// triangle's `tri_face` is its colour in the file ([`coppercraft_3d::paint`]).
pub fn mesh_of_step(bytes: &[u8]) -> Option<Mesh> {
    mesh_step(bytes, false)
}

/// The largest STEP file read (SolidCraft's own import limit).
const MAX_STEP_BYTES: usize = 512 << 20;

fn quick_mesh(bytes: &[u8]) -> Option<Mesh> {
    if bytes.len() > MAX_STEP_BYTES {
        return None;
    }
    // STEP is 7-bit text; a stray 8-bit byte can only be inside a name, which is not used here.
    quick::mesh(&String::from_utf8_lossy(bytes)).ok()
}

fn mesh_step(bytes: &[u8], display: bool) -> Option<Mesh> {
    if bytes.len() > MAX_STEP_BYTES {
        return None;
    }
    if display && let Some(mesh) = quick_mesh(bytes) {
        return Some(mesh);
    }
    mesh_by_kernel(&String::from_utf8_lossy(bytes), display)
}

fn mesh_by_kernel(text: &str, display: bool) -> Option<Mesh> {
    // A picture needs no check that the solids are sound, a good part of the reading time.
    let bodies = if display {
        solidcraft_kernel::step_import_unchecked(text).ok()?.bodies
    } else {
        solidcraft_kernel::step_import_selection_shared(text, None).ok()?.bodies.clone()
    };
    let mut out = Mesh::default();
    // A body the file marks invisible is left out.
    for b in bodies.iter().filter(|b| !b.hidden) {
        // The strict mesher: a face it cannot mesh fails the body. Chord is SolidCraft's standard
        // export quality, a share of the body's size and never finer than 1 µm.
        let export = || b.body.export_mesh(&solidcraft_kernel::MeshSpec::chord((b.body.size() * 2e-4).max(1e-3))).map(|(mesh, _)| mesh);
        let mesh = if display {
            b.body.mesh(&solidcraft_kernel::display_tolerance(b.body.size()))
                .ok().filter(|mesh| covers_faces(mesh, b.body.face_count())).or_else(|| export().ok())
        } else {
            export().ok()
        };
        let Some(m) = mesh else { continue };
        let base = out.positions.len() as u32;
        out.positions.extend_from_slice(&m.positions);
        out.normals.extend_from_slice(&m.normals);
        out.triangles.extend(m.triangles.iter().map(|t| t.map(|k| k + base)));
        // A face's own colour, else its body's.
        let mut colours = vec![paint::pack(b.color); b.body.face_count()];
        for f in b.body.paint().iter().flat_map(|p| &p.faces) {
            if let Some(c) = colours.get_mut(f.face) {
                *c = paint::pack(Some(f.color));
            }
        }
        let whole = paint::pack(b.color);
        out.tri_face.extend((0..m.triangles.len()).map(|i| m.tri_face.get(i).and_then(|f| colours.get(*f as usize)).copied().unwrap_or(whole)));
    }
    (!out.triangles.is_empty() && out.normals.len() == out.positions.len()).then_some(out)
}

// The viewport mesher can return a partial mesh. Use the strict mesher
// whenever the display mesh omitted a face of the original body.
fn covers_faces(mesh: &Mesh, face_count: usize) -> bool {
    let mut covered = vec![false; face_count];
    for &face in &mesh.tri_face {
        if let Some(seen) = covered.get_mut(face as usize) {
            *seen = true;
        }
    }
    !mesh.triangles.is_empty() && covered.into_iter().all(|seen| seen)
}

fn cached_in(cache: &Cache, key: u64, read: impl FnOnce() -> Option<Mesh>) -> Option<Arc<Mesh>> {
    if let Some(m) = cache.lock().ok()?.get(&key) {
        return m.clone();
    }
    // Read outside the lock: a model takes a while and other parts should not wait on it.
    let m = read().map(Arc::new);
    cache.lock().ok()?.insert(key, m.clone());
    m
}

fn cached(key: u64, read: impl FnOnce() -> Option<Mesh>) -> Option<Arc<Mesh>> {
    cached_in(cache(), key, read)
}

fn quick_cached(key: u64, src: &Source) -> Option<Arc<Mesh>> {
    cached_in(rough_cache(), key, || read_quick(src))
}

/// A model's cache key and how to read it: the file of an embedded model is its bytes, of a
/// path its resolved name.
enum Source<'p> {
    Bytes(&'p [u8]),
    File(PathBuf),
}

impl StepModels<'_> {
    fn source(&self, r: &ModelRef) -> Option<(u64, Source<'_>)> {
        match r {
            ModelRef::Embedded(id) => {
                let m = self.project.models.iter().find(|m| m.id == *id).filter(|m| !m.step.is_empty())?;
                let key = *self.keys.lock().ok()?.entry(*id).or_insert_with(|| hash_of("embedded", &m.step, self.display));
                Some((key, Source::Bytes(&m.step)))
            }
            ModelRef::Path(p) => {
                let path = step_file(expand(p)?);
                Some((hash_of("path", path.to_string_lossy().as_bytes(), self.display), Source::File(path)))
            }
        }
    }

    fn rough_of(&self, r: &ModelRef) -> Option<Arc<Mesh>> {
        let (key, src) = self.source(r)?;
        if let Ok(have) = cache().lock()
            && let Some(m) = have.get(&key)
        {
            return m.clone();
        }
        quick_cached(key, &src).or_else(|| cached(key, || read(&src, self.display)))
    }

    fn todos(&self, models: &[ModelRef], rough: bool) -> Vec<(u64, Source<'_>)> {
        let mut todo = vec![];
        let (Ok(have), Ok(rough_have)) = (cache().lock(), rough_cache().lock()) else { return todo };
        for r in models {
            if let Some((k, s)) = self.source(r)
                && !todo.iter().any(|(t, _)| *t == k)
                && (if rough { !have.contains_key(&k) && !rough_have.get(&k).is_some_and(|m| m.is_some()) } else { !have.contains_key(&k) })
            {
                todo.push((k, s));
            }
        }
        todo
    }

    /// Runs `read` over `todo` on the thread limit the rest of the program uses (rayon's pool).
    fn spread<'p>(&self, todo: &[(u64, Source<'p>)], read: impl Fn(u64, &Source<'p>) + Sync) {
        let cores = rayon::current_num_threads().max(1);
        // What is only looked at leaves half the cores to the rest of the computer.
        let threads = (if self.display { cores / 2 } else { cores }).min(todo.len());
        if threads < 2 {
            return;
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (next, read) = (&next, &read);
        std::thread::scope(|sc| {
            for _ in 0..threads {
                sc.spawn(move || {
                    while let Some((k, s)) = todo.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        read(*k, s);
                    }
                });
            }
        });
    }
}

fn read(s: &Source, display: bool) -> Option<Mesh> {
    match s {
        Source::Bytes(b) => disk::mesh(b, display, |b| mesh_step(b, display)),
        Source::File(p) => disk::mesh(&std::fs::read(p).ok()?, display, |b| mesh_step(b, display)),
    }
}

fn read_quick(s: &Source) -> Option<Mesh> {
    match s {
        Source::Bytes(b) => quick_mesh(b),
        Source::File(p) => quick_mesh(&std::fs::read(p).ok()?),
    }
}

impl Models for StepModels<'_> {
    fn mesh(&self, r: &ModelRef) -> Option<Arc<Mesh>> {
        let (key, src) = self.source(r)?;
        cached(key, || read(&src, self.display))
    }

    fn rough(&self, r: &ModelRef) -> Option<Arc<Mesh>> {
        self.rough_of(r)
    }

    /// Reads every model not yet cached, spread over the thread limit.
    fn prefetch(&self, models: &[ModelRef]) {
        let todo = self.todos(models, false);
        self.spread(&todo, |k, s| {
            cached(k, || read(s, self.display));
        });
    }

    fn prefetch_rough(&self, models: &[ModelRef]) {
        let todo = self.todos(models, true);
        self.spread(&todo, |k, s| {
            if quick_cached(k, s).is_none() {
                cached(k, || read(s, self.display));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_expand_and_unknown_ones_refuse() {
        assert_eq!(expand("/a/b.step").unwrap(), PathBuf::from("/a/b.step"));
        assert!(expand("${COPPERCRAFT_MODELS_SURELY_UNSET}/x.step").is_none());
        let p = expand("${KICAD10_3DMODEL_DIR}/R.3dshapes/R.step").unwrap();
        assert!(p.to_string_lossy().ends_with("/R.3dshapes/R.step"));
    }

    #[test]
    fn garbage_is_not_a_model() {
        assert!(mesh_of_step(b"not a step file").is_none());
    }

    #[test]
    fn model_prefetch_stays_within_the_pool_threads() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let project = Project::default();
        let step = StepModels::new(&project);
        let todo: Vec<(u64, Source)> = (0..8).map(|i| (i, Source::Bytes(&[]))).collect();
        let (now, most, done) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let two = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        two.install(|| step.spread(&todo, |_, _| {
            let n = now.fetch_add(1, SeqCst) + 1;
            most.fetch_max(n, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(20));
            now.fetch_sub(1, SeqCst);
            done.fetch_add(1, SeqCst);
        }));
        assert!(most.load(SeqCst) <= 2, "{} threads at once", most.load(SeqCst));
        assert_eq!(done.load(SeqCst), todo.len());
    }

    #[test]
    fn a_viewport_mesh_must_include_each_source_face() {
        let mut mesh = Mesh { triangles: vec![[0, 1, 2], [0, 2, 3]], tri_face: vec![0, 0], ..Mesh::default() };
        assert!(!covers_faces(&mesh, 2));
        mesh.tri_face[1] = 1;
        assert!(covers_faces(&mesh, 2));
    }

    /// The box with a colour on the solid and another on one face keeps both.
    #[test]
    fn a_step_file_keeps_its_colours() {
        let step = include_str!("../tests/box.step");
        let find = |what: &str| step.lines().find_map(|l| l.contains(what).then(|| l.split('=').next().unwrap().trim().to_string())).unwrap();
        let styled = |n: u32, item: &str, rgb: &str| {
            let id = |k: u32| format!("#{}", n + k);
            format!(
                "{}=COLOUR_RGB('',{rgb});\n{}=FILL_AREA_STYLE_COLOUR('',{});\n{}=FILL_AREA_STYLE('',({}));\n{}=SURFACE_STYLE_FILL_AREA({});\n{}=SURFACE_SIDE_STYLE('',({}));\n{}=SURFACE_STYLE_USAGE(.BOTH.,{});\n{}=PRESENTATION_STYLE_ASSIGNMENT(({}));\n{}=STYLED_ITEM('',({}),{item});\n",
                id(0), id(1), id(0), id(2), id(1), id(3), id(2), id(4), id(3), id(5), id(4), id(6), id(5), id(7), id(6)
            )
        };
        let plain = step.lines().filter(|l| !l.contains("STYLED_ITEM") && !l.contains("PRESENTATION_REPRESENTATION")).collect::<Vec<_>>().join("\n");
        let extra = styled(90_000, &find("MANIFOLD_SOLID_BREP("), "1.,0.,0.") + &styled(91_000, &find("ADVANCED_FACE("), "0.,0.,1.");
        let at = plain.rfind("ENDSEC;").unwrap();
        let text = format!("{}{extra}{}", &plain[..at], &plain[at..]);
        for display in [false, true] {
            let m = mesh_step(text.as_bytes(), display).expect("the box reads");
            let count = |c: [f32; 3]| m.tri_face.iter().filter(|f| **f == paint::pack(Some(c))).count();
            let (red, blue) = (count([1.0, 0.0, 0.0]), count([0.0, 0.0, 1.0]));
            assert!(blue > 0 && red > blue && red + blue == m.triangles.len(), "{red} red and {blue} blue of {}", m.triangles.len());
        }
    }

    /// A box written as STEP by CopperCraft's own exporter reads back as a mesh 10 x 4 x 2 mm.
    #[test]
    fn a_step_box_is_read_and_meshed() {
        let step = include_str!("../tests/box.step");
        for display in [false, true] {
            let m = mesh_step(step.as_bytes(), display).expect("the box reads");
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for p in &m.positions {
                for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                    lo[k] = lo[k].min(v);
                    hi[k] = hi[k].max(v);
                }
            }
            let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            assert!((size[0] - 10.0).abs() < 1e-6 && (size[1] - 4.0).abs() < 1e-6 && (size[2] - 2.0).abs() < 1e-6, "{size:?}");
        }
    }
}
