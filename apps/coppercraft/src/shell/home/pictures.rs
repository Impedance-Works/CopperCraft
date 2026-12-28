//! The pictures on Home. One is drawn in the background after a project is saved or opened and
//! kept as a PNG in the app data folder, named by a hash of the project's path. Home reads those
//! files on a thread of its own, and has the ones that are missing or older than their project
//! made in the background too, one project at a time.

use coppercraft_model::Project;
use egui::{ColorImage, TextureHandle, TextureOptions};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

/// The most a kept picture measures: over twice a card, for sharp high-DPI screens.
const WIDTH: u32 = 960;
const HEIGHT: u32 = 480;

pub(super) const NO_FOLDER: &str = "Folder not found";

/// What Home knows about one project once its files were looked at.
pub(super) struct Card {
    /// What to say when the project is not where it was.
    pub missing: Option<&'static str>,
    pub texture: Option<TextureHandle>,
    /// A board cut out of its background, to be shown whole; a sheet fills the card instead.
    pub cutout: bool,
    /// Its picture is being made.
    pub making: bool,
}

/// What the threads tell Home.
enum News {
    /// What is missing, the picture, and whether to make a new one.
    Read(PathBuf, Option<&'static str>, Option<ColorImage>, bool),
    /// Its file changed. Only the path: nothing drains this while Home is not shown.
    Drawn(PathBuf),
}

/// Changes to the folder, done one at a time in the order asked, so that a picture still being
/// drawn cannot come back after it was removed.
enum Job {
    Draw(PathBuf, Box<Project>),
    /// Draw the project as it is on the disk.
    Make(PathBuf),
    Remove(PathBuf),
    /// Delete every picture but these projects'.
    Keep(Vec<PathBuf>),
    #[cfg(test)]
    Done(Sender<()>),
}

pub(super) struct Pictures {
    dir: Option<PathBuf>,
    worker: Option<Sender<Job>>,
    tx: Sender<News>,
    rx: Receiver<News>,
    cards: HashMap<PathBuf, Card>,
    asked: HashSet<PathBuf>,
    /// Pictures asked for and not here yet.
    pub(super) waiting: usize,
    /// The pass Home last drew in: after a gap the files are looked at again.
    pass: u64,
    /// How many designs were drawn.
    pub(super) drawn: Arc<AtomicUsize>,
}

impl Pictures {
    /// Pictures under the app data folder `data`; none are made or read without one.
    pub(super) fn new(data: Option<&Path>) -> Self {
        let (tx, rx) = channel();
        Self { dir: data.map(|d| d.join("pictures")), worker: None, tx, rx, cards: HashMap::new(), asked: HashSet::new(), waiting: 0, pass: 0, drawn: Arc::default() }
    }

    /// Draw the picture of the project at `path` in the background.
    pub(super) fn draw(&mut self, path: &Path, project: &Project) {
        if self.dir.is_some() {
            self.waiting += 1;
            self.send(Job::Draw(path.to_path_buf(), Box::new(project.clone())));
        }
    }

    /// The project left the list.
    pub(super) fn remove(&mut self, path: &Path) {
        self.cards.remove(path);
        self.send(Job::Remove(path.to_path_buf()));
    }

    /// Clear Recent Projects: only `kept` still have pictures.
    pub(super) fn keep(&mut self, kept: &[PathBuf]) {
        self.cards.retain(|p, _| kept.contains(p));
        self.send(Job::Keep(kept.to_vec()));
    }

    fn send(&mut self, job: Job) {
        let Some(dir) = self.dir.clone() else { return };
        let (tx, drawn) = (self.tx.clone(), self.drawn.clone());
        let worker = self.worker.get_or_insert_with(|| {
            let (jobs, queue) = channel();
            std::thread::spawn(move || work(&dir, &queue, &tx, &drawn));
            jobs
        });
        // A worker that is gone leaves the old picture: nothing to report.
        let _ = worker.send(job);
    }

    /// Each frame Home draws: take in what arrived and ask for the files of `paths`.
    pub(super) fn frame(&mut self, ctx: &egui::Context, paths: &[PathBuf]) {
        let pass = ctx.cumulative_pass_nr();
        if pass > self.pass + 1 {
            self.asked.clear();
        }
        self.pass = pass;
        while let Ok(news) = self.rx.try_recv() {
            self.waiting = self.waiting.saturating_sub(1);
            let (path, missing, image, making) = match news {
                News::Read(path, missing, image, make) => (path, missing, image, make),
                News::Drawn(path) => {
                    self.asked.remove(&path);
                    continue;
                }
            };
            let cutout = image.as_ref().is_some_and(|i| i.pixels.first().is_some_and(|p| p.a() < 255));
            let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
            let texture = image.map(|i| ctx.load_texture("home-project", i, options));
            if making {
                self.waiting += 1;
                self.send(Job::Make(path.clone()));
            }
            self.cards.insert(path, Card { missing, texture, cutout, making });
        }
        let new: Vec<PathBuf> = paths.iter().filter(|p| !self.asked.contains(*p)).cloned().collect();
        if !new.is_empty() {
            self.asked.extend(new.iter().cloned());
            self.waiting += new.len();
            let (dir, tx) = (self.dir.clone(), self.tx.clone());
            std::thread::spawn(move || {
                for path in new {
                    let image = dir.as_ref().and_then(|d| image::open(file(d, &path)).ok()).map(|i| color(&i.to_rgba8()));
                    let missing = (!path.exists()).then(|| if path.parent().is_some_and(Path::is_dir) { "File not found" } else { NO_FOLDER });
                    let make = missing.is_none() && dir.as_ref().is_some_and(|d| stale(&file(d, &path), &path));
                    let _ = tx.send(News::Read(path, missing, image, make));
                }
            });
        }
        if self.waiting > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    pub(super) fn card(&self, path: &Path) -> Option<&Card> {
        self.cards.get(path)
    }

    /// For tests: until the folder is as asked.
    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        let (tx, rx) = channel();
        self.send(Job::Done(tx));
        if self.dir.is_some() {
            rx.recv_timeout(std::time::Duration::from_secs(120)).expect("the picture worker");
        }
    }
}

/// Where the picture of `path` is kept: FNV-1a of the path, the same in every version.
pub(super) fn file(dir: &Path, path: &Path) -> PathBuf {
    let hash = path.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    dir.join(format!("{hash:016x}.png"))
}

fn color(image: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw())
}

/// Kept in place of a picture that is not there yet: a byte for each try, as one can be cut short by
/// closing the app. This many mean there is none to make: a project that stops the app is not tried
/// forever.
const GIVEN_UP: usize = 4;

/// How many tries are noted at `at`; a picture is far longer than [`GIVEN_UP`].
fn tries(at: &Path) -> usize {
    std::fs::metadata(at).map_or(0, |m| m.len() as usize)
}

/// When the files of the project at `path` last changed.
fn changed(path: &Path) -> Option<SystemTime> {
    let at = |f: PathBuf| f.metadata().and_then(|m| m.modified()).ok();
    std::iter::once(path.to_path_buf()).chain(coppercraft_model::file::own_files(path)).filter_map(at).max()
}

/// Whether the picture `at` is missing or older than the files of the project at `path`.
fn stale(at: &Path, path: &Path) -> bool {
    let Ok(kept) = std::fs::metadata(at) else { return true };
    tries(at) < GIVEN_UP || kept.modified().is_ok_and(|drawn| changed(path).is_some_and(|c| c > drawn))
}

/// Date the picture `at` no older than its project, whose files a wrong clock may have dated in the
/// future: it would be made again and again.
fn date(at: &Path, path: &Path) {
    let now = SystemTime::now();
    let _ = std::fs::File::options().append(true).open(at).and_then(|f| f.set_modified(changed(path).map_or(now, |c| c.max(now))));
}

/// Before the picture `at` is made: note the try, and leave a picture that is there as it is.
fn note_try(at: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(at.parent().unwrap_or(Path::new(".")))?;
    let mut f = std::fs::File::options().create(true).append(true).open(at)?;
    if tries(at) < GIVEN_UP {
        std::io::Write::write_all(&mut f, b"x")?;
    }
    f.set_modified(SystemTime::now())
}

/// Whether a file in the pictures folder is one [`file`] or [`save`] names.
fn ours(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let hash = name.split('.').next().unwrap_or_default();
    hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && (name.ends_with(".png") || name.ends_with(".part"))
}

fn work(dir: &Path, queue: &Receiver<Job>, tx: &Sender<News>, drawn: &AtomicUsize) {
    for job in queue {
        match job {
            Job::Draw(path, project) => {
                drawn.fetch_add(1, Ordering::SeqCst);
                // A design the renderer cannot take gets the plain symbol.
                let image = std::panic::catch_unwind(|| picture(&project)).ok().flatten();
                let to = file(dir, &path);
                if image.is_none_or(|i| save(&to, &i).is_err()) {
                    let _ = std::fs::remove_file(&to);
                }
                let _ = tx.send(News::Drawn(path));
            }
            Job::Make(path) => {
                let to = file(dir, &path);
                // A save may have drawn it since Home looked.
                if stale(&to, &path) && note_try(&to).is_ok() {
                    drawn.fetch_add(1, Ordering::SeqCst);
                    let image = std::panic::catch_unwind(|| picture(&coppercraft_model::file::open(&path).ok()?)).ok().flatten();
                    if image.is_none_or(|i| save(&to, &i).is_err()) && tries(&to) < GIVEN_UP {
                        let _ = std::fs::write(&to, [b'x'; GIVEN_UP]);
                    }
                    date(&to, &path);
                }
                let _ = tx.send(News::Drawn(path));
            }
            Job::Remove(path) => {
                let _ = std::fs::remove_file(file(dir, &path));
            }
            Job::Keep(kept) => {
                let kept: Vec<PathBuf> = kept.iter().map(|p| file(dir, p)).collect();
                for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    if ours(&entry.path()) && !kept.contains(&entry.path()) {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
            #[cfg(test)]
            Job::Done(done) => {
                let _ = done.send(());
            }
        }
    }
}

/// Written beside and renamed, so Home never reads half a picture.
fn save(to: &Path, image: &RgbaImage) -> Result<(), String> {
    let part = to.with_extension(format!("{}.part", std::process::id()));
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    image.save_with_format(&part, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// The first board with an outline in 3D, else the first sheet with anything on it.
fn picture(project: &Project) -> Option<RgbaImage> {
    if let Some(board) = project.boards.iter().find(|b| !b.outline.is_empty()) {
        let scene = coppercraft_3d::build(board, &coppercraft_models::StepModels::new(project));
        // Drawn twice as large and scaled down, which smooths the edges.
        let canvas = coppercraft_3d::cutout(&scene, "iso", WIDTH as usize * 2, HEIGHT as usize * 2).ok()?;
        return trimmed(&RgbaImage::from_raw(canvas.w as u32, canvas.h as u32, canvas.rgba)?);
    }
    let sheet = (0..project.sheets.len()).find_map(|i| coppercraft_render::sheet_png(project, i, WIDTH * 2).ok())?;
    let image = image::load_from_memory(&sheet).ok()?;
    Some(image.resize_to_fill(WIDTH, HEIGHT, image::imageops::FilterType::Triangle).to_rgba8())
}

/// Cut to what is drawn.
pub(super) fn cropped(image: &RgbaImage) -> Option<RgbaImage> {
    let (mut x0, mut y0, mut x1, mut y1) = (image.width(), image.height(), 0, 0);
    for (x, y, p) in image.enumerate_pixels() {
        if p.0[3] > 8 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    (x1 > x0).then(|| image::imageops::crop_imm(image, x0, y0, x1 - x0, y1 - y0).to_image())
}

/// Cut to what is drawn, and made to fit [`WIDTH`] by [`HEIGHT`].
fn trimmed(image: &RgbaImage) -> Option<RgbaImage> {
    // A clear pixel around it marks it as cut out, however tightly the board fits.
    let small = image::DynamicImage::ImageRgba8(cropped(image)?).resize(WIDTH - 2, HEIGHT - 2, image::imageops::FilterType::Triangle).to_rgba8();
    let mut out = RgbaImage::new(small.width() + 2, small.height() + 2);
    image::imageops::replace(&mut out, &small, 1, 1);
    Some(out)
}
