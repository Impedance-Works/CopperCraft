//! The picture behind Home: a bare board over a studio backdrop, made by big.rs (pictures.rs), or
//! the bundled CopperCraft board somebody new sees, and the light that runs out of its chip along
//! the tracks. Read and prepared on a thread, as that takes a moment.

use super::pictures::Big;
use egui::{Color32, ColorImage, Mesh, Pos2, Rect, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use image::{GrayImage, Luma, imageops};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The board and its tracks. assets/brand/render/home.py makes them.
const NEW: &[u8] = include_bytes!("../../../assets/home/new.jpg");
const NEW_LIT: &[u8] = include_bytes!("../../../assets/home/new-lit.png");
/// How many big pictures stay ready.
const KEPT: usize = 2;
/// How wide the light on the tracks is worked out.
pub(super) const GLOW: u32 = 1200;
/// The shape of every picture.
pub(super) const SHAPE: Vec2 = vec2(1600.0, 1000.0);
/// Where the board is in every picture.
pub(super) const MIDDLE: Vec2 = vec2(0.62, 0.40);
/// Seconds from one pulse of light to the next, and the part of them it is on the board.
pub(super) const PULSE: f32 = 7.5;
pub(super) const LIT: f32 = 0.78;

/// Which big picture.
#[derive(Clone, PartialEq)]
pub(super) enum Of {
    New,
    /// A project's: its picture on disk, when it was made and how wide it is.
    Project(PathBuf, Big),
}

pub(super) struct Stage {
    pub picture: TextureHandle,
    /// The lit tracks, and where the chip is, as parts of the picture.
    glow: Option<(TextureHandle, Vec2)>,
}

struct Read {
    picture: ColorImage,
    glow: Option<(ColorImage, Vec2)>,
}

#[derive(Default)]
pub(super) struct Stages {
    /// The newest last. One that could not be read is not tried again.
    kept: Vec<(Of, Option<Stage>)>,
    reading: Option<(Of, Receiver<Read>)>,
}

impl Stages {
    /// Have `of` ready soon; its files are in `dir`.
    pub fn want(&mut self, ctx: &egui::Context, of: &Of, dir: Option<&Path>) {
        let news = self.reading.as_ref().map(|(_, rx)| rx.try_recv());
        if let Some(news) = news.filter(|r| !matches!(r, Err(TryRecvError::Empty)))
            && let Some((of, _)) = self.reading.take()
        {
            let load = |name: &str, image| ctx.load_texture(name, image, TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR });
            let stage = news.ok().map(|r| Stage { picture: load("home-stage", r.picture), glow: r.glow.map(|(g, chip)| (load("home-glow", g), chip)) });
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
            std::thread::spawn(move || {
                if let Some(read) = read(&wanted, dir.as_deref(), most) {
                    let _ = tx.send(read);
                }
                drop(tx);
                ctx.request_repaint();
            });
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

/// The files of `of`, no wider or higher than `most`, which is all the graphics card takes.
fn read(of: &Of, dir: Option<&Path>, most: usize) -> Option<Read> {
    let (picture, lit) = match of {
        Of::New => (image::load_from_memory(NEW).ok()?, image::load_from_memory(NEW_LIT).ok()),
        Of::Project(path, _) => (image::open(super::pictures::stage_file(dir?, path)).ok()?, image::open(super::pictures::lit_file(dir?, path)).ok()),
    };
    let side = u32::try_from(most).unwrap_or(u32::MAX);
    let picture = if picture.width().max(picture.height()) > side { picture.thumbnail(side, side) } else { picture };
    let picture = picture.to_rgb8();
    let size = [picture.width() as usize, picture.height() as usize];
    Some(Read { picture: ColorImage::from_rgb(size, picture.as_raw()), glow: lit.map(|l| glow(l.to_luma8())) })
}

/// Note where the chip is, as parts of the picture, in the first two pixels of its tracks.
pub(super) fn note_chip(lit: &mut GrayImage, (x, y): (f32, f32)) {
    for (at, part) in [x, y].into_iter().enumerate() {
        lit.put_pixel(at as u32, 0, Luma([(part.clamp(0.0, 1.0) * 255.0).round() as u8]));
    }
}

/// The tracks as light, and where the chip is ([`note_chip`]).
fn glow(mut lit: GrayImage) -> (ColorImage, Vec2) {
    let part = |x: u32| f32::from(lit.get_pixel(x, 0).0[0]) / 255.0;
    let chip = vec2(part(0), part(1));
    note_chip(&mut lit, (0.0, 0.0));
    if lit.width() > GLOW {
        lit = imageops::resize(&lit, GLOW, (lit.height() * GLOW / lit.width()).max(1), imageops::FilterType::Triangle);
    }
    lit.pixels_mut().for_each(|p| p.0[0] = p.0[0].saturating_mul(4));
    let bloom = imageops::fast_blur(&lit, 4.5);
    let size = [lit.width() as usize, lit.height() as usize];
    let light = |(core, bloom): (&Luma<u8>, &Luma<u8>)| {
        let (core, bloom) = (core.0[0], (f32::from(bloom.0[0]) * 1.5).min(255.0) as u8);
        let ink = Color32::from_rgb(255, 150, 40).lerp_to_gamma(Color32::from_rgb(255, 226, 150), f32::from(core) / 255.0);
        Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), core.max(bloom))
    };
    (ColorImage::new(size, lit.pixels().zip(bloom.pixels()).map(light).collect()), chip)
}

/// How many pixels across a picture must be to fill `area` sharply, and the little it moves.
pub(super) fn pixels(area: Rect, pixels_per_point: f32) -> usize {
    (cover(SHAPE, area.expand(10.0), Vec2::ZERO).width() * pixels_per_point).ceil() as usize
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

impl Stage {
    /// The light `at` its cycle, from 0 to 1, over the picture at `rect`.
    pub fn pulse(&self, p: &egui::Painter, rect: Rect, at: f32) {
        const GRID: [u32; 2] = [96, 60];
        let Some((glow, chip)) = self.glow.as_ref().filter(|_| (0.0..LIT).contains(&at)) else { return };
        let front = egui::lerp(-0.05..=1.9, at / LIT);
        let mut mesh = Mesh::with_texture(glow.id());
        for y in 0..=GRID[1] {
            for x in 0..=GRID[0] {
                let part = vec2(x as f32 / GRID[0] as f32, y as f32 / GRID[1] as f32);
                let behind = front - ((part - *chip) / vec2(0.62, 0.74)).length();
                let light = if behind < 0.0 { 1.0 + behind / 0.03 } else { 1.0 - (behind - 0.12) / 0.48 };
                mesh.vertices.push(egui::epaint::Vertex { pos: rect.min + rect.size() * part, uv: part.to_pos2(), color: Color32::from_white_alpha((light.clamp(0.0, 1.0) * 255.0) as u8) });
            }
        }
        grid(p, mesh, GRID);
    }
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

    /// The light is where the tracks are, soft around them, and starts from the chip.
    #[test]
    fn tracks_glow_and_the_chip_is_found() {
        let mut lit = GrayImage::new(300, 200);
        (50..250).for_each(|x| lit.put_pixel(x, 100, Luma([200])));
        note_chip(&mut lit, (0.6, 0.2));
        let (glow, chip) = glow(lit);
        assert!((chip - vec2(0.6, 0.2)).length() < 0.01, "{chip:?}");
        let alpha = |x: usize, y: usize| glow.pixels[y * 300 + x].a();
        assert!(alpha(150, 100) == 255 && (1..255).contains(&alpha(150, 106)) && alpha(150, 150) == 0 && alpha(0, 0) == 0);
    }

    /// The light is all clear when it begins and when it has run out: a mesh of no triangles then stopped the app.
    #[test]
    fn a_light_that_is_all_clear_draws_nothing() {
        let ctx = egui::Context::default();
        let mut drawn = vec![];
        for i in 0..=200 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let texture = |name| ui.ctx().load_texture(name, ColorImage::filled([4, 4], Color32::WHITE), TextureOptions::LINEAR);
                let stage = Stage { glow: Some((texture("glow"), vec2(0.6, 0.4))), picture: texture("picture") };
                stage.pulse(ui.painter(), Rect::from_min_size(Pos2::ZERO, vec2(800.0, 500.0)), i as f32 / 200.0 * LIT);
            });
            out.textures_delta.clear();
            let meshes = out.shapes.iter().filter_map(|s| if let egui::Shape::Mesh(m) = &s.shape { Some(m.indices.len()) } else { None });
            drawn.push(meshes.collect::<Vec<_>>());
        }
        assert!(drawn[0].is_empty() && drawn.iter().flatten().all(|n| *n > 0));
        assert!(drawn.iter().filter(|d| d.len() == 1).count() > 100);
    }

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
        assert!(read.picture.width() >= 1600 && read.glow.is_some());
    }
}
