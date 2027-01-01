//! The pictures on Home. One is drawn in the background after a project is saved or opened: the
//! flat bare board from straight above, or the first sheet, kept as a PNG in the app data folder,
//! named by a hash of the project's path. Home reads those files on a thread of its own, and has
//! the ones that are missing or older than their project made in the background too, one project
//! at a time. While Home is shown each board also gets its big flat picture (`-big.jpg`) over
//! the studio backdrop (big.rs).

use coppercraft_model::Project;
use coppercraft_render::bare::Colours;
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

/// The least and the most pixels across a project's big picture. In between it has as many as the
/// window.
const WIDE: (usize, usize) = (1600, 3840);
/// A window this many times as wide as the picture gets a new one, once it kept its size for a
/// moment.
const WIDER: f32 = 1.2;
const STILL: f64 = 1.0;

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
    pub big: Option<Big>,
    /// Its big picture is missing or older than the project.
    unstaged: bool,
    /// There is no making a big picture of it.
    given_up: bool,
    /// Nothing was made since its files were looked at.
    known: bool,
}

/// A big picture to make, `wide` pixels across. The number tells one asked for twice apart.
#[derive(Clone, PartialEq)]
pub(super) struct Staging {
    pub path: PathBuf,
    pub wide: usize,
    asked: usize,
}

/// A big picture there is: when it was made, and how many pixels wide.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Big {
    pub made: SystemTime,
    pub wide: u32,
}

/// What the threads tell Home.
enum News {
    Read(PathBuf, Found),
    /// Its file changed. Only the path: nothing drains this while Home is not shown.
    Drawn(PathBuf),
    /// Its big picture is over. False when the picture could not be saved: this app does not try
    /// again.
    Staged(Staging, bool),
}

/// What the files say about a project.
struct Found {
    missing: Option<&'static str>,
    image: Option<ColorImage>,
    /// Whether to make a new picture.
    make: bool,
    big: Option<Big>,
    unstaged: bool,
    given_up: bool,
}

/// Changes to the folder, done one at a time in the order asked, so that a picture still being
/// drawn cannot come back after it was removed.
enum Job {
    Draw(PathBuf, Box<Project>),
    /// Draw the project as it is on the disk.
    Make(PathBuf),
    /// Take the big picture of a project on the disk.
    Stage(Staging),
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
    /// The least and the most pixels across a big picture; none in a test that did not ask.
    pub(super) wide: Option<(usize, usize)>,
    /// How wide the window is, in pixels, and since when.
    window: (usize, f64),
    /// The big picture being made: one at a time.
    pub(super) staging: Option<Staging>,
    /// How many were asked for, and the projects whose picture could not be saved.
    stagings: usize,
    unsaved: HashSet<PathBuf>,
    making: Arc<Making>,
    /// How many designs were drawn.
    pub(super) drawn: Arc<AtomicUsize>,
}

impl Pictures {
    /// Pictures under the app data folder `data`; none are made or read without one.
    pub(super) fn new(data: Option<&Path>) -> Self {
        let (tx, rx) = channel();
        Self { dir: data.map(|d| d.join("pictures")), worker: None, tx, rx, cards: HashMap::new(), asked: HashSet::new(), waiting: 0, pass: 0, wide: (!cfg!(test)).then_some(WIDE), window: (0, 0.0), staging: None, stagings: 0, unsaved: HashSet::new(), making: Arc::default(), drawn: Arc::default() }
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
        let (tx, drawn, making) = (self.tx.clone(), self.drawn.clone(), self.making.clone());
        let worker = self.worker.get_or_insert_with(|| {
            let (jobs, queue) = channel();
            std::thread::spawn(move || work(&dir, &queue, &tx, &drawn, &making));
            jobs
        });
        // A worker that is gone leaves the old picture: nothing to report.
        let _ = worker.send(job);
    }

    /// Where the pictures are kept.
    pub(super) fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Each frame Home draws: take in what arrived, ask for the files of `paths`, and have the big
    /// pictures made that are missing, those of `first` before the others, for a page that is
    /// `window` pixels wide.
    pub(super) fn frame(&mut self, ctx: &egui::Context, paths: &[PathBuf], first: Option<&Path>, window: usize) {
        let now = ctx.input(|i| i.time);
        if window != self.window.0 {
            self.window = (window, now);
        }
        let pass = ctx.cumulative_pass_nr();
        if pass > self.pass + 1 {
            self.asked.clear();
        }
        self.pass = pass;
        while let Ok(news) = self.rx.try_recv() {
            let (path, Found { missing, image, make: making, big, unstaged, given_up }) = match news {
                News::Read(path, found) => (path, found),
                News::Drawn(path) => {
                    self.waiting = self.waiting.saturating_sub(1);
                    self.asked.remove(&path);
                    continue;
                }
                News::Staged(staging, saved) => {
                    self.look_again(&staging.path);
                    self.staging.take_if(|s| *s == staging);
                    if !saved {
                        self.unsaved.insert(staging.path);
                    }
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
            self.cards.insert(path, Card { missing, texture, cutout, making, big, unstaged, given_up, known: true });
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
        if let Some((least, most)) = self.wide {
            let most = most.min(ctx.input(|i| i.max_texture_side)).max(least);
            // Rounded up, so that the height is whole too.
            let wide = window.clamp(least, most).next_multiple_of(16);
            let settled = now - self.window.1 >= STILL;
            // The picked project does not wait for the others.
            let next = match &self.staging {
                Some(s) => first.filter(|p| *p != s.path || (settled && s.wide as f32 * WIDER < wide as f32)),
                None => first.into_iter().chain(paths.iter().map(PathBuf::as_path)).find(|p| self.due(p, wide, settled)),
            };
            if let Some(path) = next.filter(|p| self.due(p, wide, settled)).map(Path::to_path_buf) {
                self.stagings += 1;
                let staging = Staging { path, wide, asked: self.stagings };
                self.staging = Some(staging.clone());
                self.send(Job::Stage(staging));
            }
            if !settled {
                ctx.request_repaint_after(Duration::from_secs_f64(STILL));
            }
        }
        if self.staging.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if self.waiting > 0 {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn look_again(&mut self, path: &Path) {
        self.asked.remove(path);
        if let Some(card) = self.cards.get_mut(path) {
            card.known = false;
        }
    }

    /// Whether the project at `path` needs a big picture `wide` pixels across.
    fn due(&self, path: &Path, wide: usize, settled: bool) -> bool {
        !self.unsaved.contains(path)
            && self.card(path).is_some_and(|c| {
                let small = settled && c.big.is_some_and(|b| b.wide as f32 * WIDER < wide as f32 || (b.wide as usize) < self.wide.map_or(0, |w| w.0));
                c.known && c.cutout && !c.making && c.missing.is_none() && !c.given_up && (c.unstaged || small)
            })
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
        self.making.take_back();
    }
}

/// What the worker and the page both know about the picture being made.
#[derive(Default)]
struct Making {
    /// Its note of tries: not a failure until the app stops by itself.
    trying: Mutex<Option<PathBuf>>,
}

impl Making {
    fn trying(&self) -> std::sync::MutexGuard<'_, Option<PathBuf>> {
        self.trying.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The try being made now does not count.
    fn take_back(&self) {
        if let Some(tries) = self.trying().take() {
            let left = std::fs::read(&tries).map_or(0, |t| t.len().saturating_sub(1));
            let _ = if left == 0 { std::fs::remove_file(&tries) } else { shorten(&tries, left) };
        }
    }
}

/// Keep the first `long` bytes of a file, and its date.
fn shorten(at: &Path, long: usize) -> std::io::Result<()> {
    let file = std::fs::File::options().write(true).open(at)?;
    let of = file.metadata()?.modified()?;
    file.set_len(long as u64)?;
    file.set_modified(of)
}

/// What there is of the project at `path` on the disk, its pictures in `dir`.
fn look(dir: Option<&Path>, path: &Path) -> Found {
    let missing = (!path.exists()).then(|| if path.parent().is_some_and(Path::is_dir) { "File not found" } else { NO_FOLDER });
    let image = dir.and_then(|d| image::open(file(d, path)).ok()).map(|i| color(&i.to_rgba8()));
    let old = |at: PathBuf| missing.is_none() && stale(&at, path);
    let at = dir.map(|d| stage_file(d, path));
    Found {
        make: dir.is_some_and(|d| old(file(d, path))),
        big: at.as_deref().and_then(big),
        given_up: at.as_deref().is_some_and(|at| given_up(at, path)),
        unstaged: at.is_some_and(old),
        missing,
        image,
    }
}

/// The big picture at `at`, if it is there.
fn big(at: &Path) -> Option<Big> {
    Some(Big { made: at.metadata().ok()?.modified().ok()?, wide: image::image_dimensions(at).ok()?.0 })
}

/// Where the big picture of `path` is kept.
pub(super) fn stage_file(dir: &Path, path: &Path) -> PathBuf {
    beside(dir, path, "-big.jpg")
}

/// What versions up to 0.2 called the big picture, its tracks and its tries.
pub(super) const OLD: [&str; 4] = [".jpg", "-lit.png", ".jpg.tries", ".jpg.failed"];

/// The file of `path` whose name ends in `end`.
pub(super) fn beside(dir: &Path, path: &Path, end: &str) -> PathBuf {
    let at = file(dir, path);
    at.with_file_name(format!("{}{end}", at.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Where the picture of `path` is kept: FNV-1a of the path, the same in every version. The first
/// number is not FNV's own, so pictures from the old studio get new names and Job::Keep clears
/// them.
pub(super) fn file(dir: &Path, path: &Path) -> PathBuf {
    let hash = path.as_os_str().as_encoded_bytes().iter().fold(0x9e37_79b9_7f4a_7c15_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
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

/// When the files of the project at `path` last changed.
fn changed(path: &Path) -> Option<SystemTime> {
    let at = |f: PathBuf| f.metadata().and_then(|m| m.modified()).ok();
    std::iter::once(path.to_path_buf()).chain(coppercraft_model::file::own_files(path)).filter_map(at).max()
}

/// Whether the file `at` is from after the project at `path` last changed.
pub(super) fn current(at: &Path, path: &Path) -> bool {
    at.metadata().and_then(|m| m.modified()).is_ok_and(|made| changed(path).is_none_or(|c| c <= made))
}

/// Whether the picture `at` was given up since the files of the project at `path` changed.
fn given_up(at: &Path, path: &Path) -> bool {
    let tries = tries_file(at);
    tries.metadata().is_ok_and(|m| m.len() >= GIVEN_UP as u64) && current(&tries, path)
}

/// Whether to make the picture `at`: it is missing or older than the files of the project at
/// `path`, and was not given up since they changed.
fn stale(at: &Path, path: &Path) -> bool {
    !current(at, path) && !given_up(at, path)
}

/// Date `at` as the project it was made from: a save while it was being made leaves it stale, and
/// a wrong clock does not have it made again and again. Nor does a disk that keeps whole or even
/// seconds: there it gets the next one.
pub(super) fn date(at: &Path, of: Option<SystemTime>) -> std::io::Result<()> {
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
    (hash.bytes().all(|b| b.is_ascii_hexdigit()) && ([".png", "-big.jpg", ".png.tries", ".png.failed", "-big.jpg.failed"].contains(&end) || OLD.contains(&end) || (end.starts_with(['.', '-']) && end.ends_with(".part")))).then_some(hash)
}

/// How making a picture ended, when it did not fail.
#[derive(PartialEq)]
pub(super) enum Ended {
    Done,
    /// The picture is good, but could not be written.
    Unsaved,
}

/// Make the picture `to` of the project at `path`. A design that cannot be drawn is not tried again
/// until it changes. `make` gets the date to give what it makes.
fn attempt(to: &Path, path: &Path, making: &Making, make: impl FnOnce(Option<SystemTime>) -> Option<Ended>) -> Option<Ended> {
    // From before the project is read, so that a later save is newer.
    let of = changed(path);
    let _ = std::fs::remove_file(old_tries_file(to));
    let noted = {
        let mut trying = making.trying();
        let noted = note_try(to, of);
        *trying = noted.is_ok().then(|| tries_file(to));
        noted
    };
    if noted.is_err() {
        return Some(Ended::Unsaved);
    }
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(of))).ok().flatten();
    if matches!(ended, Some(Ended::Unsaved)) {
        making.take_back();
        return ended;
    }
    *making.trying() = None;
    if ended.is_some() && date(to, of).is_ok() {
        let _ = std::fs::remove_file(tries_file(to));
    } else {
        let _ = std::fs::write(tries_file(to), [b'x'; GIVEN_UP]);
        let _ = date(&tries_file(to), of);
    }
    ended
}

/// Delete our files in `dir` whose hash `goes`.
fn clear(dir: &Path, goes: impl Fn(&str) -> bool) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if ours(&entry.path()).is_some_and(&goes) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The projects the lists on disk name now: Recent, then the pins.
fn listed(data: &Path) -> Vec<PathBuf> {
    let (recent, _, pinned) = super::read_lists(Some(data));
    recent.into_iter().chain(pinned).collect()
}

fn work(dir: &Path, queue: &Receiver<Job>, tx: &Sender<News>, drawn: &AtomicUsize, making: &Making) {
    let hash = |path: &Path| file(dir, path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let data = dir.parent().unwrap_or(dir);
    for job in queue {
        match job {
            // The project was only opened.
            Job::Draw(path, _) if file(dir, &path).exists() && !stale(&file(dir, &path), &path) => {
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
                // A save may have drawn it since Home looked.
                if stale(&to, &path) {
                    attempt(&to, &path, making, |_| {
                        drawn.fetch_add(1, Ordering::SeqCst);
                        save(&to, &picture(&coppercraft_model::file::open(&path).ok()?)?).ok().map(|()| Ended::Done)
                    });
                }
                let _ = tx.send(News::Drawn(path));
            }
            Job::Stage(staging) => {
                let path = &staging.path;
                let to = stage_file(dir, path);
                let there = current(&to, path) && big(&to).is_some_and(|b| b.wide as usize >= staging.wide);
                let ended = if there || given_up(&to, path) { None } else {
                    attempt(&to, path, making, |_| super::big::make(dir, path, staging.wide))
                };
                let _ = tx.send(News::Staged(staging, ended != Some(Ended::Unsaved)));
            }
            Job::Remove(path) => {
                if !listed(data).contains(&path) {
                    clear(dir, |h| h == hash(&path));
                }
            }
            Job::Keep(kept) => {
                let mut paths = kept;
                paths.extend(listed(data));
                let kept: Vec<String> = paths.iter().map(|p| hash(p)).collect();
                clear(dir, |h| !kept.iter().any(|k| k == h));
            }
            #[cfg(test)]
            Job::Done(done) => {
                let _ = done.send(());
            }
        }
    }
}

pub(super) fn save(to: &Path, image: &RgbaImage) -> image::ImageResult<()> {
    put(to, |f| image.write_with_encoder(image::codecs::png::PngEncoder::new(f)))
}

/// Written beside and renamed, so Home never reads half a picture.
pub(super) fn put(to: &Path, write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> image::ImageResult<()>) -> image::ImageResult<()> {
    let part = to.with_extension(format!("{}.part", std::process::id()));
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new(".")))?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(&part)?);
    write(&mut f)?;
    f.into_inner().map_err(std::io::IntoInnerError::into_error)?;
    Ok(std::fs::rename(&part, to)?)
}

pub(super) fn first_board(project: &Project) -> Option<&coppercraft_model::pcb::Board> {
    project.boards.iter().map(|b| &**b).find(|b| !b.outline.is_empty())
}

/// A board's colours for its flat picture. A board with no fab settings gets a black mask and
/// white silkscreen: nobody chose green for it.
pub(super) fn colours(board: &coppercraft_model::pcb::Board) -> Colours {
    let look = coppercraft_3d::Look::of(board);
    let rgb = |c: coppercraft_3d::Rgb| [c.0, c.1, c.2];
    let mut colours = Colours { core: rgb(look.core), mask: rgb(look.mask), finish: rgb(look.finish), silk: rgb(look.silk) };
    if board.fab.is_none() {
        colours.mask = [28, 30, 30];
        colours.silk = [246, 246, 242];
    }
    colours
}

/// The first board with an outline from straight above, else the first sheet with anything on it.
fn picture(project: &Project) -> Option<RgbaImage> {
    if let Some(board) = first_board(project) {
        // Drawn twice as large and scaled down, which smooths the edges.
        let bare = coppercraft_render::bare::draw(board, &colours(board), WIDTH * 2, HEIGHT * 2)?;
        return trimmed(&RgbaImage::from_raw(bare.width, bare.height, bare.rgba)?);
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
        let make = || std::fs::write(&to, "a picture").ok().map(|()| Ended::Done);

        let making = Making::default();
        attempt(&to, &path, &making, |_| make());
        assert!(!stale(&to, &path) && !tries_file(&to).exists());
        save(10);
        attempt(&to, &path, &making, |_| {
            save(20);
            make()
        });
        assert!(stale(&to, &path), "the save is not on Home");
        attempt(&to, &path, &making, |_| make());
        assert!(!stale(&to, &path));

        save(30);
        for _ in 0..GIVEN_UP {
            assert!(stale(&to, &path), "the old picture stays");
            note_try(&to, changed(&path)).unwrap();
        }
        assert!(!stale(&to, &path) && to.exists(), "tried forever");
        save(40);
        attempt(&to, &path, &making, |_| None);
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
            let making = app.making.clone();
            let mut app = Some(app);
            attempt(&to, &path, &making, |_| {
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

    /// A board with no fab settings gets a black mask and white silkscreen; one that asked for blue
    /// gets blue.
    #[test]
    fn colours_follow_the_fab_or_go_black() {
        let mut board = coppercraft_model::pcb::Board::default();
        let none = colours(&board);
        assert_eq!(none.mask, [28, 30, 30]);
        assert_eq!(none.silk, [246, 246, 242]);
        board.fab = Some(coppercraft_model::pcb::FabSpec { finish: "HASL lead-free".into(), mask: "Blue".into(), silk: "White".into(), rules: None });
        assert_eq!(colours(&board).mask, [20, 60, 150]);
    }

    /// The worker reads the same lists as Home: bad lines, blank paths and repeats say nothing.
    #[test]
    fn listed_reads_only_well_formed_lines() {
        let dir = std::env::temp_dir().join(format!("cc-listed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("recent.txt"), "100\t/a.ccprj\nno tab\nbad\t/b.ccprj\n200\t\n300\t/a.ccprj\n").unwrap();
        std::fs::write(dir.join("pinned.txt"), "\n/c.ccprj\n\n/c.ccprj\n").unwrap();
        assert_eq!(listed(&dir), [PathBuf::from("/a.ccprj"), PathBuf::from("/c.ccprj")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Old studio pictures have different names, so Job::Keep clears them.
    #[test]
    fn old_studio_pictures_are_cleared_by_keep() {
        let dir = std::env::temp_dir().join(format!("cc-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pictures = dir.join("pictures");
        std::fs::create_dir_all(&pictures).unwrap();
        let old = ["0123456789abcdef.png", "0123456789abcdef.jpg", "0123456789abcdef-lit.png"];
        for name in old {
            std::fs::write(pictures.join(name), "x").unwrap();
        }
        std::fs::write(pictures.join("holiday.png"), "x").unwrap();
        let mut app = Pictures::new(Some(&dir));
        app.keep(&[]);
        app.settle();
        assert!(old.iter().all(|name| !pictures.join(name).exists()), "an old picture stayed");
        assert!(pictures.join("holiday.png").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
