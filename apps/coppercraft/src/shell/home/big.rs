//! Makes the big picture of a board: a rough one within moments when there is none, then the sharp
//! one from the top down. The rows that are done go to a file as they come (`-big.part`), so that
//! after a stop, or when the app is started again, it goes on from there.

use super::pictures::{Ended, current, date, file, first_board, lit_file, put, save, stage_file};
use coppercraft_3d::studio::{Shot, Strip, Studio};
use image::imageops::{FilterType, resize};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Whom to tell how it goes.
pub(super) struct Told<'a> {
    /// There is a rough picture to show.
    pub rough: &'a (dyn Fn() + Sync),
    /// More of the picture was saved.
    pub saved: &'a (dyn Fn() + Sync),
    /// How much is done, from 0 to 1. False stops it.
    pub go_on: &'a (dyn Fn(f32) -> bool + Sync),
}

/// The rows of a picture that are done, in memory and in a file.
struct Rows {
    /// Red, green, blue and track of each pixel.
    data: Vec<u8>,
    file: Option<File>,
}

impl Rows {
    /// Those in the file `at`, if it is of this very picture.
    fn open(at: &Path, shot: &Shot, of: Option<SystemTime>) -> Rows {
        let of = of.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos());
        // The first number goes up when the studio changes: half a picture is of no use then.
        let head: Vec<u8> = [2, shot.width as u128, shot.height as u128, u128::from(shot.rays), of].iter().flat_map(|n| n.to_le_bytes()).collect();
        let mut data = std::fs::read(at).ok().and_then(|d| d.strip_prefix(&head[..]).map(<[u8]>::to_vec)).unwrap_or_default();
        data.truncate(data.len().min(shot.width * shot.height * 4) / (shot.width * 4) * (shot.width * 4));
        let file = || {
            let mut file = File::options().create(true).append(true).open(at)?;
            file.set_len(if data.is_empty() { 0 } else { (head.len() + data.len()) as u64 })?;
            if data.is_empty() {
                file.write_all(&head)?;
            }
            std::io::Result::Ok(file)
        };
        // Without the file it only cannot go on later.
        let file = file().ok();
        Rows { data, file }
    }

    /// Whether they were saved too.
    fn add(&mut self, strip: &Strip) -> bool {
        let old = self.data.len();
        self.data.extend(strip.rgba.chunks_exact(4).zip(&strip.tracks).flat_map(|(p, track)| [p[0], p[1], p[2], *track]));
        let saved = self.file.as_mut().is_some_and(|f| f.write_all(&self.data[old..]).is_ok());
        if !saved {
            self.file = None;
        }
        saved
    }
}

/// Where the rows of the big picture of `path` are kept until it is done.
pub(super) fn rows_file(dir: &Path, path: &Path) -> PathBuf {
    let at = file(dir, path);
    at.with_file_name(format!("{}-big.part", at.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Take the studio pictures of the board of the project at `path`, whose files are `of` that date, the
/// big one `wide` pixels across. On half the processor, so the rest of the computer stays quick.
pub(super) fn make(dir: &Path, path: &Path, wide: usize, of: Option<SystemTime>, told: &Told) -> Option<Ended> {
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|n| format!("home-picture {n}")).build().ok()?;
    pool.install(|| {
        let studio = {
            let project = coppercraft_model::file::open(path).ok()?;
            let board = first_board(&project)?;
            Studio::new(&coppercraft_3d::build(board, &coppercraft_models::StepModels::for_display(&project)), board)?
        };
        let to = stage_file(dir, path);
        let shot = |width: usize, rays| Shot { width, height: width * Shot::STAGE.height / Shot::STAGE.width, rays, ..Shot::STAGE };
        let sharp = shot(wide, 8);
        let mut rows = Rows::open(&rows_file(dir, path), &sharp, of);
        // A window that grew needs nothing but the sharp one.
        let begins = rows.data.is_empty() && !current(&to, path);
        let mut shots = vec![];
        if begins {
            // An older picture, sharp, does better than a rough new one.
            if !to.exists() && wide > 1000 {
                shots.push(shot(wide * 2 / 5 / 16 * 16, 4));
            }
            shots.push(Shot::CARD);
        }
        // A ray of the card, which is all board, takes about twice as long.
        let work = |s: &Shot| (s.width * s.height) as f32 * s.rays as f32 * if s.clear { 2.0 } else { 1.0 };
        let all = shots.iter().chain([&sharp]).map(work).sum::<f32>();
        let mut before = 0.0;
        for shot in &shots {
            let mut whole = Strip { rgba: vec![], tracks: vec![] };
            let done = studio.take(shot, 0, &|k| (told.go_on)((before + k * work(shot)) / all), |mut s| {
                whole.rgba.append(&mut s.rgba);
                whole.tracks.append(&mut s.tracks);
                true
            });
            if !done {
                return Some(Ended::Stopped);
            }
            before += work(shot);
            let (w, h) = (shot.width as u32, shot.height as u32);
            let written = if shot.clear {
                let at = file(dir, path);
                image::RgbaImage::from_raw(w, h, whole.rgba).is_some_and(|card| save(&at, &card).is_ok() && date(&at, of).is_ok())
            } else {
                let data = whole.rgba.chunks_exact(4).zip(&whole.tracks).flat_map(|(p, t)| [p[0], p[1], p[2], *t]).collect();
                // Dated before the project: after a stop there is more to make.
                write(dir, path, shot, data, studio.chip(shot)).is_some() && date(&to, of.map(|t| t - Duration::from_secs(3))).is_ok()
            };
            if !written {
                return Some(Ended::Unsaved);
            }
            (told.rough)();
        }
        let first = rows.data.len() / (sharp.width * 4);
        let done = studio.take(&sharp, first, &|k| (told.go_on)((before + k * work(&sharp)) / all), |s| {
            if rows.add(&s) {
                (told.saved)();
            }
            true
        });
        if !done {
            return Some(Ended::Stopped);
        }
        let chip = studio.chip(&sharp);
        drop(studio);
        if write(dir, path, &sharp, rows.data, chip).is_none() {
            return Some(Ended::Unsaved);
        }
        let _ = std::fs::remove_file(rows_file(dir, path));
        Some(Ended::Done)
    })
}

/// Write a big picture and its tracks, the picture last: it being there says the tracks are.
fn write(dir: &Path, path: &Path, shot: &Shot, data: Vec<u8>, chip: (f32, f32)) -> Option<()> {
    let (w, h) = (shot.width as u32, shot.height as u32);
    let lit = image::GrayImage::from_raw(w, h, data.iter().skip(3).step_by(4).copied().collect())?;
    let small = w.min(super::stage::GLOW);
    let mut lit = resize(&lit, small, (h * small / w).max(1), FilterType::Triangle);
    super::stage::note_chip(&mut lit, chip);
    let rgb = image::RgbImage::from_raw(w, h, data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect())?;
    put(&lit_file(dir, path), |f| lit.write_with_encoder(image::codecs::png::PngEncoder::new(f))).ok()?;
    put(&stage_file(dir, path), |f| rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(f, 90))).ok()
}
