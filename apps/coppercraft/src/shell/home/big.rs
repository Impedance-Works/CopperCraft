//! Makes the big picture of a board: the flat bare board from straight above over the studio
//! backdrop, with a soft shadow under it, and its tracks as light for Home to run along.

use super::pictures::{Ended, colours, first_board, lit_file, put, stage_file};
use coppercraft_model::geom::{Point, Rect};
use coppercraft_model::pcb;
use coppercraft_render::bare::{self, Bare};
use image::imageops::{self, FilterType, resize};
use image::{GrayImage, Luma, Rgb, RgbImage};
use std::path::Path;

/// Take the flat picture of the board of the project at `path`, `wide` pixels across, and its
/// tracks. On half the processor, so the rest of the computer stays quick.
pub(super) fn make(dir: &Path, path: &Path, wide: usize) -> Option<Ended> {
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|n| format!("home-picture {n}")).build().ok()?;
    pool.install(|| {
        let project = coppercraft_model::file::open(path).ok()?;
        let board = first_board(&project)?;
        let (width, height) = (wide as u32, (wide * 5 / 8) as u32);
        let room = ((width as f32 * 0.52).floor() as u32, (height as f32 * 0.58).floor() as u32);
        let bare = bare::draw(board, &colours(board), room.0.max(1), room.1.max(1))?;
        let left = (width as f32 * 0.68 - bare.width as f32 / 2.0).round() as i64;
        let top = (height as f32 * 0.455 - bare.height as f32 / 2.0).round() as i64;
        let at = (left, top);
        let picture = compose(&bare, at, width, height);
        let lit = tracks(&bare, at, width, height);
        let (fx, fy) = chip(board);
        let chip = ((left as f32 + fx * bare.width as f32) / width as f32, (top as f32 + fy * bare.height as f32) / height as f32);
        if write(dir, path, &picture, &lit, chip).is_none() {
            return Some(Ended::Unsaved);
        }
        Some(Ended::Done)
    })
}

/// The studio backdrop `width` by `height`, blended across its nine colours.
fn backdrop(width: u32, height: u32) -> RgbImage {
    let mut image = RgbImage::new(width, height);
    for (x, y, p) in image.enumerate_pixels_mut() {
        let u = (x as f32 + 0.5) / width as f32 * 2.0;
        let v = (y as f32 + 0.5) / height as f32 * 2.0;
        let (ix, iy) = ((u.floor() as usize).min(1), (v.floor() as usize).min(1));
        let (fu, fv) = (u - ix as f32, v - iy as f32);
        let at = |gx: usize, gy: usize| super::stage::STUDIO[gy * 3 + gx];
        let (a, b, c, d) = (at(ix, iy), at(ix + 1, iy), at(ix, iy + 1), at(ix + 1, iy + 1));
        *p = if fu + fv <= 1.0 { tint([a, b, c], [1.0 - fu - fv, fu, fv]) } else { tint([b, c, d], [1.0 - fv, 1.0 - fu, fu + fv - 1.0]) };
    }
    image
}

fn tint(colours: [[u8; 3]; 3], weights: [f32; 3]) -> Rgb<u8> {
    let channel = |i: usize| (0..3).map(|j| f32::from(colours[j][i]) * weights[j]).sum::<f32>().round().clamp(0.0, 255.0) as u8;
    Rgb([channel(0), channel(1), channel(2)])
}

/// Lay the board over the backdrop, with its shadow moved down and blurred under it.
fn compose(bare: &Bare, (x0, y0): (i64, i64), width: u32, height: u32) -> RgbImage {
    let mut out = backdrop(width, height);
    let bw = bare.width as usize;
    let dy = (width as f32 * 0.008).round() as i64;
    let mut mask = GrayImage::new(width, height);
    for (i, alpha) in bare.rgba.chunks_exact(4).map(|p| p[3]).enumerate() {
        let (x, y) = (x0 + (i % bw) as i64, y0 + (i / bw) as i64 + dy);
        if (0..i64::from(width)).contains(&x) && (0..i64::from(height)).contains(&y) {
            mask.put_pixel(x as u32, y as u32, Luma([alpha]));
        }
    }
    let small = resize(&mask, (width / 4).max(1), (height / 4).max(1), FilterType::Triangle);
    let shadow = resize(&imageops::fast_blur(&small, 3.0), width, height, FilterType::Triangle);
    for (x, y, p) in out.enumerate_pixels_mut() {
        let k = 0.45 * f32::from(shadow.get_pixel(x, y).0[0]) / 255.0;
        let dark = |v: u8| (f32::from(v) * (1.0 - k)).round() as u8;
        *p = Rgb([dark(p[0]), dark(p[1]), dark(p[2])]);
    }
    for (i, px) in bare.rgba.chunks_exact(4).enumerate() {
        let a = f32::from(px[3]) / 255.0;
        let (x, y) = (x0 + (i % bw) as i64, y0 + (i / bw) as i64);
        if a > 0.0 && (0..i64::from(width)).contains(&x) && (0..i64::from(height)).contains(&y) {
            let p = out.get_pixel_mut(x as u32, y as u32);
            let over = |b: u8, c: u8| (f32::from(b) * (1.0 - a) + f32::from(c) * a).round() as u8;
            *p = Rgb([over(p[0], px[0]), over(p[1], px[1]), over(p[2], px[2])]);
        }
    }
    out
}

/// The tracks of `bare` where it lies on the picture, as light.
fn tracks(bare: &Bare, (x0, y0): (i64, i64), width: u32, height: u32) -> GrayImage {
    let mut lit = GrayImage::new(width, height);
    let bw = bare.width as usize;
    for (i, &t) in bare.tracks.iter().enumerate() {
        let (x, y) = (x0 + (i % bw) as i64, y0 + (i / bw) as i64);
        if (0..i64::from(width)).contains(&x) && (0..i64::from(height)).contains(&y) {
            lit.put_pixel(x as u32, y as u32, Luma([t]));
        }
    }
    lit
}

/// Where the light starts, as parts of the board's outline box from its top left: the middle of the
/// largest top-side part whose designator starts with U, by the bounds of its pads, or the board's
/// middle.
fn chip(board: &pcb::Board) -> (f32, f32) {
    let r = coppercraft_render::outline_extent(board);
    let mut best: Option<(Point, i128)> = None;
    for c in board.components.iter().filter(|c| !c.bottom() && c.designator.starts_with('U')) {
        let mut pads = Rect::EMPTY;
        for i in &c.footprint.items {
            if let pcb::Kind::Pad(p) = &i.kind {
                let at = c.placement.apply(p.at);
                pads = pads.union(Rect::new(at, at).inflate(p.size.x.max(p.size.y) / 2));
            }
        }
        if pads.is_empty() {
            continue;
        }
        let area = i128::from(pads.width()) * i128::from(pads.height());
        if best.is_none_or(|(_, most)| area > most) {
            best = Some((pads.centre(), area));
        }
    }
    let at = best.map_or(r.centre(), |(middle, _)| middle);
    let part = |v: i64, lo: i64, hi: i64| if hi > lo { ((v - lo) as f32 / (hi - lo) as f32).clamp(0.0, 1.0) } else { 0.5 };
    (part(at.x, r.min.x, r.max.x), 1.0 - part(at.y, r.min.y, r.max.y))
}

/// Write a big picture and its tracks, the picture last: it being there says the tracks are.
fn write(dir: &Path, path: &Path, picture: &RgbImage, lit: &GrayImage, chip: (f32, f32)) -> Option<()> {
    let (w, h) = picture.dimensions();
    let small = w.min(super::stage::GLOW);
    let mut lit = resize(lit, small, (h * small / w).max(1), FilterType::Triangle);
    super::stage::note_chip(&mut lit, chip);
    put(&lit_file(dir, path), |f| lit.write_with_encoder(image::codecs::png::PngEncoder::new(f))).ok()?;
    put(&stage_file(dir, path), |f| picture.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(f, 90))).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The backdrop blends its nine colours between them.
    #[test]
    fn the_backdrop_blends_its_nine_colours() {
        let colours = [[10, 20, 30], [40, 50, 60], [70, 80, 90]];
        assert_eq!(tint(colours, [1.0, 0.0, 0.0]), Rgb([10, 20, 30]));
        assert_eq!(tint(colours, [0.0, 0.5, 0.5]), Rgb([55, 65, 75]));
    }

    /// The tracks land where the board lies on the picture.
    #[test]
    fn the_tracks_land_where_the_board_lies() {
        let bare = Bare { width: 2, height: 1, rgba: vec![0; 8], tracks: vec![200, 0] };
        let lit = tracks(&bare, (3, 2), 8, 5);
        assert_eq!(lit.get_pixel(3, 2).0[0], 200);
        assert_eq!(lit.get_pixel(4, 2).0[0], 0);
    }
}
