//! Models for the 3D view, read on background threads so the view never waits for them: a model
//! not read yet is pending and queued, and each one that
//! arrives bumps [`Background::generation`] so the view knows to build again. What is kept is
//! the mesh simplified to a triangle budget; the full mesh stays in the disk cache for checks
//! and exports.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use cad_mesh::Mesh;
use coppercraft_3d::{ModelRef, ModelStatus, Models};
use coppercraft_model::Project;

use crate::{Source, StepModels, disk, mesh_step};

/// Triangles kept per model for drawing: a connector or a BGA of a few hundred thousand comes
/// down to this, and a chip resistor of a few hundred is left as it is.
pub const BUDGET: usize = 12_000;

pub struct Background {
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    generation: AtomicU64,
    budget: usize,
    threads: usize,
}

#[derive(Default)]
struct State {
    done: HashMap<u64, Option<Arc<Mesh>>>,
    queue: VecDeque<(u64, Owned)>,
    queued: HashSet<u64>,
    busy: usize,
    started: usize,
}

enum Owned {
    Bytes(Vec<u8>),
    File(PathBuf),
}

impl Background {
    /// Meshes kept at most `budget` triangles each, read by a few threads (never every core, so
    /// the rest of the app stays responsive).
    pub fn new(budget: usize) -> Background {
        let cores = rayon::current_num_threads().max(1);
        let threads = (cores / 2).clamp(1, 4);
        Background { shared: Arc::new(Shared { state: Mutex::default(), wake: Condvar::new(), generation: AtomicU64::new(0), budget, threads }) }
    }

    /// The models of `project`, from what has been read so far.
    pub fn models<'a>(&'a self, project: &'a Project) -> BackgroundModels<'a> {
        BackgroundModels { bg: self, step: StepModels::for_display(project) }
    }

    /// Goes up each time a model is read (or found unreadable).
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// Models queued or being read.
    pub fn pending(&self) -> usize {
        self.shared.state.lock().map_or(0, |s| s.queue.len() + s.busy)
    }

    fn get(&self, key: u64, src: Source) -> ModelStatus {
        let Ok(mut s) = self.shared.state.lock() else { return ModelStatus::Unavailable };
        if let Some(m) = s.done.get(&key) {
            return m.clone().map_or(ModelStatus::Unavailable, ModelStatus::Ready);
        }
        if s.queued.insert(key) {
            s.queue.push_back((key, match src {
                Source::Bytes(b) => Owned::Bytes(b.to_vec()),
                Source::File(p) => Owned::File(p),
            }));
            if s.started < self.shared.threads {
                s.started += 1;
                let shared = self.shared.clone();
                if std::thread::Builder::new().name("3d-models".into()).spawn(move || work(&shared)).is_err() {
                    s.started -= 1;
                    if s.started == 0 {
                        s.queue.pop_back();
                        s.queued.remove(&key);
                        return ModelStatus::Unavailable;
                    }
                }
            }
            self.shared.wake.notify_one();
        }
        ModelStatus::Pending
    }
}

fn work(shared: &Shared) {
    loop {
        let Ok(mut s) = shared.state.lock() else { return };
        let (key, src) = loop {
            match s.queue.pop_front() {
                Some(job) => break job,
                None => match shared.wake.wait(s) {
                    Ok(g) => s = g,
                    Err(_) => return,
                },
            }
        };
        s.busy += 1;
        drop(s);
        let bytes = match src {
            Owned::Bytes(b) => Some(b),
            Owned::File(p) => std::fs::read(p).ok(),
        };
        let mesh = bytes.and_then(|b| disk::mesh(&b, true, |b| mesh_step(b, true))).map(|m| Arc::new(coppercraft_3d::simplify::simplify(&m, shared.budget)));
        let Ok(mut s) = shared.state.lock() else { return };
        s.done.insert(key, mesh);
        s.queued.remove(&key);
        s.busy -= 1;
        shared.generation.fetch_add(1, Ordering::Release);
    }
}

/// [`Background`]'s models for one project.
pub struct BackgroundModels<'a> {
    bg: &'a Background,
    step: StepModels<'a>,
}

impl Models for BackgroundModels<'_> {
    fn mesh(&self, r: &ModelRef) -> Option<Arc<Mesh>> {
        match self.status(r) {
            ModelStatus::Ready(mesh) => Some(mesh),
            ModelStatus::Pending | ModelStatus::Unavailable => None,
        }
    }

    fn status(&self, r: &ModelRef) -> ModelStatus {
        let Some((key, src)) = self.step.source(r) else { return ModelStatus::Unavailable };
        self.bg.get(key, src)
    }

    fn prefetch(&self, models: &[ModelRef]) {
        for r in models {
            self.mesh(r);
        }
    }

    fn prefetch_rough(&self, models: &[ModelRef]) {
        self.prefetch(models);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limited_thread_pool_limits_the_background_readers() {
        let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let bg = one.install(|| Background::new(10));
        assert_eq!(bg.shared.threads, 1);
    }

    /// A model is not waited for: the first ask queues it, and once read it is there, within
    /// its budget, and the generation has moved on.
    #[test]
    fn models_arrive_in_the_background() {
        let dir = std::env::temp_dir().join(format!("cc-bg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("missing.step");
        let project = Project::default();
        let bg = Background::new(10);
        let models = bg.models(&project);
        let r = ModelRef::Path(path.to_string_lossy().into_owned());
        assert!(matches!(models.status(&r), ModelStatus::Pending));
        let t = std::time::Instant::now();
        while bg.generation() == 0 && t.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(bg.generation(), 1);
        assert_eq!(bg.pending(), 0);
        // An unreadable file is remembered as unreadable, not asked for again.
        assert!(matches!(models.status(&r), ModelStatus::Unavailable));
        assert_eq!(bg.pending(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
