//! The pictures on Home. One is drawn in the background after a project is saved or opened and
//! kept as a PNG in the app data folder, named by a hash of the project's path. Home reads those
//! files on a thread of its own, and has the ones that are missing or older than their project
//! made in the background too, one project at a time. While Home is shown each board also gets its
//! studio pictures (coppercraft_3d::studio), which take some seconds: the big one Home shows it in
//! (`.jpg`), its tracks (`-lit.png`), where light can run, and a better small one.

use coppercraft_3d::studio::{self, Shot};
use coppercraft_model::Project;
use egui::{ColorImage, TextureHandle, TextureOptions};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

/// The most a kept picture measures: over twice a card, for sharp high-DPI screens.
const WIDTH: u32 = 960;
const HEIGHT: u32 = 480;

/// The size of a project's big picture: sharp enough behind a page, and made in seconds.
const STAGE: (usize, usize) = (1600, 1000);
/// A board with more triangles than this gets no studio pictures: they would take minutes.
const TOO_MANY: usize = 4_000_000;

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
    /// When its big picture was made, if there is one.
    pub stage: Option<SystemTime>,
    /// Its big picture is missing or older than the project.
    unstaged: bool,
}

/// What the threads tell Home.
enum News {
    Read(PathBuf, Found),
    /// Its file changed. Only the path: nothing drains this while Home is not shown.
    Drawn(PathBuf),
    /// Its big picture was tried.
    Staged(PathBuf),
}

/// What the files say about a project.
struct Found {
    missing: Option<&'static str>,
    image: Option<ColorImage>,
    /// Whether to make a new picture.
    make: bool,
    stage: Option<SystemTime>,
    unstaged: bool,
}

/// Changes to the folder, done one at a time in the order asked, so that a picture still being
/// drawn cannot come back after it was removed.
enum Job {
    Draw(PathBuf, Box<Project>),
    /// Draw the project as it is on the disk.
    Make(PathBuf),
    /// Take the studio pictures of the project on the disk, the big one in this size.
    Stage(PathBuf, (usize, usize)),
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
    /// The size to make big pictures in; none in a test that did not ask.
    pub(super) stage_size: Option<(usize, usize)>,
    /// A big picture is being made: one at a time, and none once Home is not shown.
    pub(super) staging: bool,
    /// The note of the try being made now: closing the app takes it back.
    trying: Trying,
    /// How many designs were drawn.
    pub(super) drawn: Arc<AtomicUsize>,
}

impl Pictures {
    /// Pictures under the app data folder `data`; none are made or read without one.
    pub(super) fn new(data: Option<&Path>) -> Self {
        let (tx, rx) = channel();
        Self { dir: data.map(|d| d.join("pictures")), worker: None, tx, rx, cards: HashMap::new(), asked: HashSet::new(), waiting: 0, pass: 0, stage_size: (!cfg!(test)).then_some(STAGE), staging: false, trying: Trying::default(), drawn: Arc::default() }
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
        let (tx, drawn, trying) = (self.tx.clone(), self.drawn.clone(), self.trying.clone());
        let worker = self.worker.get_or_insert_with(|| {
            let (jobs, queue) = channel();
            std::thread::spawn(move || work(&dir, &queue, &tx, &drawn, &trying));
            jobs
        });
        // A worker that is gone leaves the old picture: nothing to report.
        let _ = worker.send(job);
    }

    /// Where the pictures are kept.
    pub(super) fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Each frame Home draws: take in what arrived, ask for the files of `paths`, and have the
    /// studio pictures made that are missing, those of `first` before the others.
    pub(super) fn frame(&mut self, ctx: &egui::Context, paths: &[PathBuf], first: Option<&Path>) {
        let pass = ctx.cumulative_pass_nr();
        if pass > self.pass + 1 {
            self.asked.clear();
        }
        self.pass = pass;
        while let Ok(news) = self.rx.try_recv() {
            let (path, Found { missing, image, make: making, stage, unstaged }) = match news {
                News::Read(path, found) => (path, found),
                News::Drawn(path) => {
                    self.waiting = self.waiting.saturating_sub(1);
                    self.asked.remove(&path);
                    continue;
                }
                News::Staged(path) => {
                    self.staging = false;
                    self.asked.remove(&path);
                    continue;
                }
            };
            self.waiting = self.waiting.saturating_sub(1);
            let cutout = image.as_ref().is_some_and(|i| i.pixels.first().is_some_and(|p| p.a() < 255));
            let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
            let texture = image.map(|i| ctx.load_texture("home-project", i, options));
            if making {
                self.waiting += 1;
                self.send(Job::Make(path.clone()));
            }
            self.cards.insert(path, Card { missing, texture, cutout, making, stage, unstaged });
        }
        let new: Vec<PathBuf> = paths.iter().filter(|p| !self.asked.contains(*p)).cloned().collect();
        if !new.is_empty() {
            self.asked.extend(new.iter().cloned());
            self.waiting += new.len();
            let (dir, tx) = (self.dir.clone(), self.tx.clone());
            std::thread::spawn(move || {
                for path in new {
                    let found = look(dir.as_deref(), &path);
                    let _ = tx.send(News::Read(path, found));
                }
            });
        }
        if let Some(size) = self.stage_size
            && !self.staging
            && let Some(path) = first.into_iter().chain(paths.iter().map(PathBuf::as_path)).find(|p| self.card(p).is_some_and(|c| c.unstaged && c.cutout && !c.making && c.missing.is_none())).map(Path::to_path_buf)
        {
            self.staging = true;
            if let Some(card) = self.cards.get_mut(&path) {
                card.unstaged = false;
            }
            self.send(Job::Stage(path, size));
        }
        if self.staging {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if self.waiting > 0 {
            ctx.request_repaint_after(Duration::from_millis(50));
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

/// Closing the app in the middle of a picture says nothing about the design.
impl Drop for Pictures {
    fn drop(&mut self) {
        if let Some(tries) = lock(&self.trying).take() {
            let left = std::fs::read(&tries).map_or(0, |t| t.len().saturating_sub(1));
            let _ = if left == 0 { std::fs::remove_file(&tries) } else { std::fs::File::options().write(true).open(&tries).and_then(|f| f.set_len(left as u64)) };
        }
    }
}

/// What there is of the project at `path` on the disk, its pictures in `dir`.
fn look(dir: Option<&Path>, path: &Path) -> Found {
    let missing = (!path.exists()).then(|| if path.parent().is_some_and(Path::is_dir) { "File not found" } else { NO_FOLDER });
    let image = dir.and_then(|d| image::open(file(d, path)).ok()).map(|i| color(&i.to_rgba8()));
    let old = |at: PathBuf| missing.is_none() && stale(&at, path);
    let big = dir.map(|d| stage_file(d, path));
    Found {
        make: dir.is_some_and(|d| old(file(d, path))),
        stage: big.as_ref().and_then(|at| at.metadata().ok()?.modified().ok()),
        unstaged: big.is_some_and(old),
        missing,
        image,
    }
}

/// Where the big picture of `path` is kept.
pub(super) fn stage_file(dir: &Path, path: &Path) -> PathBuf {
    file(dir, path).with_extension("jpg")
}

/// Where the tracks in the big picture of `path` are kept.
pub(super) fn lit_file(dir: &Path, path: &Path) -> PathBuf {
    let at = file(dir, path);
    at.with_file_name(format!("{}-lit.png", at.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Where the picture of `path` is kept: FNV-1a of the path, the same in every version.
pub(super) fn file(dir: &Path, path: &Path) -> PathBuf {
    let hash = path.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    dir.join(format!("{hash:016x}.png"))
}

fn color(image: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw())
}

/// This many tries mean there is no picture to make: a project that stops the app is not tried
/// forever.
const GIVEN_UP: usize = 4;

/// Beside the picture `at` while it is being made: a byte for each try that ended with the app.
fn tries_file(at: &Path) -> PathBuf {
    with_end(at, ".failed")
}

/// What earlier versions wrote there. They counted closing the app and gave up large boards, so it
/// says nothing.
fn old_tries_file(at: &Path) -> PathBuf {
    with_end(at, ".tries")
}

fn with_end(at: &Path, end: &str) -> PathBuf {
    let mut name = at.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// The file that notes the try being made now.
type Trying = Arc<Mutex<Option<PathBuf>>>;

fn lock(trying: &Trying) -> std::sync::MutexGuard<'_, Option<PathBuf>> {
    trying.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// When the files of the project at `path` last changed.
fn changed(path: &Path) -> Option<SystemTime> {
    let at = |f: PathBuf| f.metadata().and_then(|m| m.modified()).ok();
    std::iter::once(path.to_path_buf()).chain(coppercraft_model::file::own_files(path)).filter_map(at).max()
}

/// Whether to make the picture `at`: it is missing or older than the files of the project at
/// `path`, and was not given up since they changed.
fn stale(at: &Path, path: &Path) -> bool {
    let changed = changed(path);
    let current = |m: &std::fs::Metadata| m.modified().is_ok_and(|made| changed.is_none_or(|c| c <= made));
    !at.metadata().is_ok_and(|m| current(&m)) && !tries_file(at).metadata().is_ok_and(|m| m.len() >= GIVEN_UP as u64 && current(&m))
}

/// Date `at` as the project it was made from: a save while it was being made leaves it stale, and
/// a wrong clock does not have it made again and again. Nor does a disk that keeps whole or even
/// seconds: there it gets the next one.
fn date(at: &Path, of: Option<SystemTime>) -> std::io::Result<()> {
    let (file, of) = (std::fs::File::options().append(true).open(at)?, of.unwrap_or_else(SystemTime::now));
    file.set_modified(of)?;
    if at.metadata()?.modified()? < of { file.set_modified(of + Duration::from_secs(2)) } else { Ok(()) }
}

/// Before the picture `at` is made: note the try. The picture that is there stays as it is.
fn note_try(at: &Path, of: Option<SystemTime>) -> std::io::Result<()> {
    std::fs::create_dir_all(at.parent().unwrap_or(Path::new(".")))?;
    let tries = tries_file(at);
    std::io::Write::write_all(&mut std::fs::File::options().create(true).append(true).open(&tries)?, b"x")?;
    date(&tries, of)
}

/// The hash a file in the pictures folder is named by, if it is one of ours.
fn ours(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let (hash, end) = name.split_at_checked(16)?;
    (hash.bytes().all(|b| b.is_ascii_hexdigit()) && ([".png", ".jpg", "-lit.png", ".png.tries", ".jpg.tries", ".png.failed", ".jpg.failed"].contains(&end) || (end.starts_with(['.', '-']) && end.ends_with(".part")))).then_some(hash)
}

/// Make the picture `to` of the project at `path`, unless a save has since Home looked. A design
/// that cannot be drawn is not tried again until it changes. `make` gets the date to give what it
/// makes.
fn attempt(to: &Path, path: &Path, trying: &Trying, make: impl FnOnce(Option<SystemTime>) -> Option<()>) {
    // From before the project is read, so that a later save is newer.
    let of = changed(path);
    if !stale(to, path) {
        return;
    }
    let _ = std::fs::remove_file(old_tries_file(to));
    let noted = {
        let mut trying = lock(trying);
        let noted = note_try(to, of);
        *trying = noted.is_ok().then(|| tries_file(to));
        noted
    };
    if noted.is_err() {
        return;
    }
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(of))).ok().flatten();
    *lock(trying) = None;
    if made.is_some() && date(to, of).is_ok() {
        let _ = std::fs::remove_file(tries_file(to));
    } else {
        let _ = std::fs::write(tries_file(to), [b'x'; GIVEN_UP]);
        let _ = date(&tries_file(to), of);
    }
}

fn work(dir: &Path, queue: &Receiver<Job>, tx: &Sender<News>, drawn: &AtomicUsize, trying: &Trying) {
    for job in queue {
        match job {
            // The project was only opened: its studio pictures are better.
            Job::Draw(path, _) if stage_file(dir, &path).exists() && !stale(&stage_file(dir, &path), &path) && !stale(&file(dir, &path), &path) => {
                let _ = tx.send(News::Drawn(path));
            }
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
                attempt(&to, &path, trying, |_| {
                    drawn.fetch_add(1, Ordering::SeqCst);
                    save(&to, &picture(&coppercraft_model::file::open(&path).ok()?)?).ok()
                });
                let _ = tx.send(News::Drawn(path));
            }
            Job::Stage(path, size) => {
                attempt(&stage_file(dir, &path), &path, trying, |of| stage(dir, &path, size, of));
                let _ = tx.send(News::Staged(path));
            }
            Job::Remove(path) => {
                for at in [file(dir, &path), stage_file(dir, &path), lit_file(dir, &path)] {
                    for at in [tries_file(&at), old_tries_file(&at), at] {
                        let _ = std::fs::remove_file(at);
                    }
                }
            }
            Job::Keep(kept) => {
                let kept: Vec<PathBuf> = kept.iter().map(|p| file(dir, p)).collect();
                for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    if ours(&entry.path()).is_some_and(|hash| !kept.contains(&dir.join(format!("{hash}.png")))) {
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

fn save(to: &Path, image: &RgbaImage) -> image::ImageResult<()> {
    put(to, |f| image.write_with_encoder(image::codecs::png::PngEncoder::new(f)))
}

/// Written beside and renamed, so Home never reads half a picture.
fn put(to: &Path, write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> image::ImageResult<()>) -> image::ImageResult<()> {
    let part = to.with_extension(format!("{}.part", std::process::id()));
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new(".")))?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(&part)?);
    write(&mut f)?;
    f.into_inner().map_err(std::io::IntoInnerError::into_error)?;
    Ok(std::fs::rename(&part, to)?)
}

/// Take the studio pictures of the board of the project at `path`, the big one last: it being there
/// says the others are. On a few threads, so the rest of the computer stays quick.
fn stage(dir: &Path, path: &Path, (width, height): (usize, usize), of: Option<SystemTime>) -> Option<()> {
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4));
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|n| format!("home-picture {n}")).build().ok()?;
    let (big, card) = pool.install(|| {
        let project = coppercraft_model::file::open(path).ok()?;
        let board = first_board(&project)?;
        let scene = coppercraft_3d::build(board, &coppercraft_models::StepModels::new(&project));
        if scene.pieces.iter().map(|p| p.mesh.triangles.len()).sum::<usize>() > TOO_MANY {
            return None;
        }
        let big = studio::take(&scene, board, &Shot { width, height, rays: 8, ..Shot::STAGE })?;
        Some((big, studio::take(&scene, board, &Shot::CARD)?))
    })?;
    let size = |p: &studio::Picture| Some((u32::try_from(p.width).ok()?, u32::try_from(p.height).ok()?));
    let (w, h) = size(&big)?;
    let mut lit = image::GrayImage::from_raw(w, h, big.tracks)?;
    super::stage::note_chip(&mut lit, big.chip);
    let rgb: Vec<u8> = big.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let rgb = image::RgbImage::from_raw(w, h, rgb)?;
    let (w, h) = size(&card)?;
    let card = RgbaImage::from_raw(w, h, card.rgba)?;
    put(&lit_file(dir, path), |f| lit.write_with_encoder(image::codecs::png::PngEncoder::new(f))).ok()?;
    save(&file(dir, path), &card).ok()?;
    date(&file(dir, path), of).ok()?;
    put(&stage_file(dir, path), |f| rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(f, 88))).ok()
}

fn first_board(project: &Project) -> Option<&coppercraft_model::pcb::Board> {
    project.boards.iter().map(|b| &**b).find(|b| !b.outline.is_empty())
}

/// The first board with an outline in 3D, else the first sheet with anything on it.
fn picture(project: &Project) -> Option<RgbaImage> {
    if let Some(board) = first_board(project) {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A save while a picture is being made, and an app stopped in the middle of it, both leave it to
    /// be made again. One that stops the app every time is given up, until the project changes.
    #[test]
    fn a_picture_is_as_old_as_the_project_it_was_made_from() {
        let dir = std::env::temp_dir().join(format!("cc-dates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (path, to) = (dir.join("One.ccprj"), dir.join("pictures/one.png"));
        std::fs::write(&path, "").unwrap();
        let start = changed(&path).unwrap();
        let save = |seconds| date(&path, Some(start + Duration::from_secs(seconds))).unwrap();
        let make = || std::fs::write(&to, "a picture").ok();

        let trying = Trying::default();
        attempt(&to, &path, &trying, |_| make());
        assert!(!stale(&to, &path) && !tries_file(&to).exists());
        save(10);
        attempt(&to, &path, &trying, |_| {
            save(20);
            make()
        });
        assert!(stale(&to, &path), "the save is not on Home");
        attempt(&to, &path, &trying, |_| make());
        assert!(!stale(&to, &path));

        save(30);
        for _ in 0..GIVEN_UP {
            assert!(stale(&to, &path), "the old picture stays");
            note_try(&to, changed(&path)).unwrap();
        }
        assert!(!stale(&to, &path) && to.exists(), "tried forever");
        save(40);
        attempt(&to, &path, &trying, |_| None);
        assert!(!stale(&to, &path), "one that cannot be drawn is tried again");
        save(50);
        assert!(stale(&to, &path));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Closing the app in the middle of a picture is no failure however often it happens, and what
    /// earlier versions noted does not stop a new picture. An app that stopped by itself counts.
    #[test]
    fn closing_the_app_is_no_failure() {
        let dir = std::env::temp_dir().join(format!("cc-closing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pictures")).unwrap();
        let (path, to) = (dir.join("One.ccprj"), dir.join("pictures/one.jpg"));
        std::fs::write(&path, "").unwrap();
        std::fs::write(old_tries_file(&to), "xxxx").unwrap();
        note_try(&to, changed(&path)).unwrap();
        for _ in 0..GIVEN_UP * 2 {
            assert!(stale(&to, &path), "given up");
            let app = Pictures::new(Some(&dir));
            let trying = app.trying.clone();
            let mut app = Some(app);
            attempt(&to, &path, &trying, |_| {
                app = None;
                assert_eq!(std::fs::read(tries_file(&to)).unwrap().len(), 1, "the one crash");
                // The thread ends here with the app.
                std::fs::copy(tries_file(&to), dir.join("noted")).ok()?;
                None
            });
            std::fs::rename(dir.join("noted"), tries_file(&to)).unwrap();
        }
        assert!(!old_tries_file(&to).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
