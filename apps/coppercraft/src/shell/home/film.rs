//! The short film somebody new sees once: the parts of the CopperCraft board drop into place while
//! it turns. Its pictures are decoded on a thread as they are due.

use egui::{ColorImage, TextureHandle, TextureOptions};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};

/// JPEG pictures one after another. assets/brand/render/home.py makes them.
const FILM: &[u8] = include_bytes!("../../../assets/home/drop.mjpeg");
const RATE: f32 = 30.0;

pub(super) struct Film {
    rx: Receiver<(usize, ColorImage)>,
    /// The picture that is due: the thread leaves out the ones before it.
    due: Arc<AtomicUsize>,
    last: usize,
    next: Option<(usize, ColorImage)>,
    shown: Option<(usize, TextureHandle)>,
}

/// The pictures of a film.
fn pictures(film: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = film.windows(4).enumerate().filter(|(_, w)| w[..3] == [0xFF, 0xD8, 0xFF]).map(|(i, _)| i).collect();
    starts.push(film.len());
    starts.windows(2).map(|w| &film[w[0]..w[1]]).collect()
}

impl Film {
    pub fn new() -> Self {
        let all = pictures(FILM);
        let last = all.len().saturating_sub(1);
        let due = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = sync_channel(4);
        let now = due.clone();
        std::thread::spawn(move || {
            for (i, jpeg) in all.into_iter().enumerate() {
                if i < now.load(Ordering::Relaxed) && i < last {
                    continue;
                }
                let Ok(picture) = image::load_from_memory(jpeg) else { continue };
                let picture = picture.to_rgb8();
                let picture = ColorImage::from_rgb([picture.width() as usize, picture.height() as usize], picture.as_raw());
                if tx.send((i, picture)).is_err() {
                    return;
                }
            }
        });
        Self { rx, due, last, next: None, shown: None }
    }

    /// How long it is, in seconds.
    pub fn seconds(&self) -> f32 {
        self.last as f32 / RATE
    }

    /// The picture `at` seconds in, or the last one before it that is ready.
    pub fn at(&mut self, ctx: &egui::Context, at: f32) -> Option<&TextureHandle> {
        let due = ((at.max(0.0) * RATE) as usize).min(self.last);
        self.due.store(due, Ordering::Relaxed);
        let mut show = None;
        loop {
            if self.next.is_none() {
                self.next = self.rx.try_recv().ok();
            }
            match self.next.take_if(|(i, _)| *i <= due) {
                Some(ready) => show = Some(ready),
                None => break,
            }
        }
        if let Some((i, picture)) = show {
            match &mut self.shown {
                Some((at, texture)) => {
                    *at = i;
                    texture.set(picture, TextureOptions::LINEAR);
                }
                None => self.shown = Some((i, ctx.load_texture("home-film", picture, TextureOptions::LINEAR))),
            }
        }
        self.shown.as_ref().map(|(_, t)| t)
    }

    /// The picture that is due is not here yet.
    pub fn behind(&self) -> bool {
        self.shown.as_ref().map(|(i, _)| *i) != Some(self.due.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_film_is_whole() {
        let all = pictures(FILM);
        assert_eq!(all.len(), 108);
        for jpeg in [all[0], all[107]] {
            assert_eq!(image::load_from_memory(jpeg).unwrap().width(), 1280);
        }
    }

    /// One asked for late is not kept waiting by those before it.
    #[test]
    fn it_catches_up() {
        let (ctx, mut film) = (egui::Context::default(), Film::new());
        let start = std::time::Instant::now();
        while film.at(&ctx, 60.0).is_none() || film.behind() {
            assert!(start.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}
