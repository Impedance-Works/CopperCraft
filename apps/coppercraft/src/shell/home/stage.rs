//! The picture behind Home: a bare board over a studio backdrop, made by big.rs (pictures.rs), or
//! the bundled CopperCraft board somebody new sees. Read on a thread, as that takes a moment.

use super::pictures::Big;
use egui::{Color32, ColorImage, Mesh, Pos2, Rect, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The board. assets/brand/render/home.py makes it.
const NEW: &[u8] = include_bytes!("../../../assets/home/new.jpg");
/// How many big pictures stay ready.
const KEPT: usize = 2;
/// The shape of every picture.
pub(super) const SHAPE: Vec2 = vec2(1600.0, 1000.0);
/// Where the board is in every picture.
pub(super) const MIDDLE: Vec2 = vec2(0.62, 0.40);

/// Which big picture.
#[derive(Clone, PartialEq)]
pub(super) enum Of {
    New,
    /// A project's: its picture on disk, when it was made and how wide it is.
    Project(PathBuf, Big),
}

pub(super) struct Stage {
    pub picture: TextureHandle,
}

#[derive(Default)]
pub(super) struct Stages {
    /// The newest last. One that could not be read is not tried again.
    kept: Vec<(Of, Option<Stage>)>,
    reading: Option<(Of, Receiver<ColorImage>)>,
    /// The last one started: it still asks for a frame after the picture is here.
    #[cfg(test)]
    pub thread: Option<std::thread::JoinHandle<()>>,
}

impl Stages {
    /// Have `of` ready soon; its files are in `dir`.
    pub fn want(&mut self, ctx: &egui::Context, of: &Of, dir: Option<&Path>) {
        let news = self.reading.as_ref().map(|(_, rx)| rx.try_recv());
        if let Some(news) = news.filter(|r| !matches!(r, Err(TryRecvError::Empty)))
            && let Some((of, _)) = self.reading.take()
        {
            let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
            let stage = news.ok().map(|image| Stage { picture: ctx.load_texture("home-stage", image, options) });
            self.kept.push((of, stage));
            if self.kept.len() > KEPT {
                self.kept.remove(0);
            }
        }
        // The one shown last goes last, so what a new picture fades over is still there.
        if let Some(at) = self.kept.iter().position(|(o, _)| o == of) {
            self.kept[at..].rotate_left(1);
        } else if self.reading.is_none() {
            let (tx, rx) = channel();
            let (wanted, dir, ctx) = (of.clone(), dir.map(Path::to_path_buf), ctx.clone());
            let most = ctx.input(|i| i.max_texture_side);
            let _thread = std::thread::spawn(move || {
                if let Some(read) = read(&wanted, dir.as_deref(), most) {
                    let _ = tx.send(read);
                }
                drop(tx);
                ctx.request_repaint();
            });
            #[cfg(test)]
            self.thread.replace(_thread);
            self.reading = Some((of.clone(), rx));
        }
    }

    pub fn get(&self, of: &Of) -> Option<&Stage> {
        self.kept.iter().find(|(o, _)| o == of).and_then(|(_, s)| s.as_ref())
    }

    pub fn reading(&self) -> bool {
        self.reading.is_some()
    }
}

/// The picture of `of`, no wider or higher than `most`, which is all the graphics card takes.
fn read(of: &Of, dir: Option<&Path>, most: usize) -> Option<ColorImage> {
    let picture = match of {
        Of::New => image::load_from_memory(NEW).ok()?,
        Of::Project(path, _) => image::open(super::pictures::stage_file(dir?, path)).ok()?,
    };
    let side = u32::try_from(most).unwrap_or(u32::MAX);
    let picture = if picture.width().max(picture.height()) > side { picture.thumbnail(side, side) } else { picture };
    let picture = picture.to_rgb8();
    let size = [picture.width() as usize, picture.height() as usize];
    Some(ColorImage::from_rgb(size, picture.as_raw()))
}

/// How many pixels across a picture must be to fill `area` sharply.
pub(super) fn pixels(area: Rect, pixels_per_point: f32) -> usize {
    (cover(SHAPE, area, Vec2::ZERO).width() * pixels_per_point).ceil() as usize
}

/// Where a picture `size` large goes to fill `area`, the part at `focus` staying in it.
pub(super) fn cover(size: Vec2, area: Rect, focus: Vec2) -> Rect {
    let size = size * (area.width() / size.x).max(area.height() / size.y);
    Rect::from_min_size(area.min + (area.size() - size) * focus, size)
}

/// Where the picture of a project's board goes in `area`: filling it, but in a very wide window at
/// the right and as high as the window, so the whole board stays below the buttons.
pub(super) fn whole_height(area: Rect) -> Rect {
    let size = SHAPE * (area.height() / SHAPE.y);
    if size.x < area.width() { Rect::from_min_size(pos2(area.right() - size.x, area.top()), size) } else { cover(SHAPE, area, vec2(0.75, 0.40)) }
}

/// Draw the two triangles of each cell between `cols` + 1 by `rows` + 1 points; none where all are
/// clear. A mesh with points and no triangles stops the app, so where all of it is clear nothing is drawn.
fn grid(p: &egui::Painter, mut mesh: Mesh, [cols, rows]: [u32; 2]) {
    for i in (0..rows).flat_map(|y| (0..cols).map(move |x| y * (cols + 1) + x)) {
        let cell = [i, i + 1, i + cols + 1, i + cols + 2];
        if cell.iter().any(|&v| mesh.vertices[v as usize].color.a() > 0) {
            mesh.add_triangle(cell[0], cell[1], cell[2]);
            mesh.add_triangle(cell[1], cell[2], cell[3]);
        }
    }
    if !mesh.indices.is_empty() {
        p.add(mesh);
    }
}

/// The colours of `points`, `cols` in a row, from one to the next across `rect`; `xs` and `ys` say
/// where they are, as parts of it.
pub(super) fn wash(p: &egui::Painter, rect: Rect, xs: &[f32], ys: &[f32], points: &[Color32]) {
    let mut mesh = Mesh::default();
    for (i, color) in points.iter().enumerate() {
        mesh.colored_vertex(rect.min + rect.size() * vec2(xs[i % xs.len()], ys[i / xs.len()]), *color);
    }
    grid(p, mesh, [xs.len() as u32 - 1, ys.len() as u32 - 1]);
}

/// The colours of the empty studio, three across and three down.
pub(super) const STUDIO: [[u8; 3]; 9] = [[62, 62, 64], [47, 51, 58], [38, 47, 60], [104, 103, 102], [52, 54, 60], [35, 43, 55], [80, 79, 78], [44, 47, 54], [32, 38, 48]];

/// The empty studio: until there is a big picture of a board.
pub(super) fn studio(p: &egui::Painter, rect: Rect) {
    let colors = STUDIO.map(|[r, g, b]| Color32::from_rgb(r, g, b));
    wash(p, rect, &[0.0, 0.5, 1.0], &[0.0, 0.5, 1.0], &colors);
}

/// The whole of a texture.
pub(super) const WHOLE: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture fills whatever window it is behind.
    #[test]
    fn a_picture_covers_any_window() {
        for size in [vec2(1600.0, 1000.0), vec2(700.0, 900.0), vec2(2560.0, 900.0)] {
            let area = Rect::from_min_size(pos2(5.0, 7.0), size);
            assert!(cover(vec2(1600.0, 1000.0), area, vec2(0.75, 0.4)).expand(0.01).contains_rect(area), "{size:?}");
        }
    }

    /// In a very wide window the picture is as high as the window, and at its right.
    #[test]
    fn a_very_wide_window_shows_the_whole_height() {
        let area = Rect::from_min_size(pos2(5.0, 7.0), vec2(2560.0, 900.0));
        let at = whole_height(area);
        assert!((at.height() - 900.0).abs() < 0.01 && (at.right() - area.right()).abs() < 0.01 && at.left() > area.left(), "{at:?}");
        let tall = Rect::from_min_size(pos2(5.0, 7.0), vec2(700.0, 900.0));
        assert!(whole_height(tall).expand(0.01).contains_rect(tall));
    }

    #[test]
    fn the_bundled_board_can_be_read() {
        let read = read(&Of::New, None, 2048).unwrap();
        assert!(read.width() >= 1600);
    }
}
