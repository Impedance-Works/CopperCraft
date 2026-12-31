//! Makes the big picture of a board: the flat bare board from straight above over the studio
//! backdrop, with a soft shadow behind it.

use super::pictures::{Ended, OLD, beside, colours, first_board, put, stage_file};
use coppercraft_render::bare::{self, Bare};
use image::imageops::{self, FilterType, resize};
use image::{GrayImage, Luma, Rgb, RgbImage};
use std::path::Path;

/// Take the flat picture of the board of the project at `path`, `wide` pixels across. On half the processor, so the rest of the computer stays quick.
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
        if put(&stage_file(dir, path), |f| picture.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(f, 90))).is_err() {
            return Some(Ended::Unsaved);
        }
        for end in OLD {
            let _ = std::fs::remove_file(beside(dir, path, end));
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

/// The board's shadow on the backdrop, moved down and blurred by these parts of the picture's width,
/// and how dark it is: a wide soft one, and a small one that sets the board down.
const SHADOWS: [(f32, f32, f32); 2] = [(0.02, 0.02, 0.78), (0.003, 0.003, 0.4)];

/// Lay the board over the backdrop, with its shadow behind it.
fn compose(bare: &Bare, (x0, y0): (i64, i64), width: u32, height: u32) -> RgbImage {
    let mut out = backdrop(width, height);
    let bw = bare.width as usize;
    let mut shape = GrayImage::new(width, height);
    for (i, alpha) in bare.rgba.chunks_exact(4).map(|p| p[3]).enumerate() {
        let (x, y) = (x0 + (i % bw) as i64, y0 + (i / bw) as i64);
        if (0..i64::from(width)).contains(&x) && (0..i64::from(height)).contains(&y) {
            shape.put_pixel(x as u32, y as u32, Luma([alpha]));
        }
    }
    let small = resize(&shape, (width / 4).max(1), (height / 4).max(1), FilterType::Triangle);
    for (down, blur, strength) in SHADOWS {
        let shadow = resize(&imageops::fast_blur(&small, blur * small.width() as f32), width, height, FilterType::Triangle);
        let down = (width as f32 * down).round() as u32;
        for (x, y, p) in out.enumerate_pixels_mut().filter(|(_, y, _)| *y >= down) {
            let left = 1.0 - strength * f32::from(shadow.get_pixel(x, y - down).0[0]) / 255.0;
            p.0 = p.0.map(|v| (f32::from(v) * left).round() as u8);
        }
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

    /// The shadow is darkest just under the board, soft and gone well away from it.
    #[test]
    fn the_shadow_fades_away_from_the_board() {
        let bare = Bare { width: 160, height: 80, rgba: [200, 0, 0, 255].repeat(160 * 80) };
        let (picture, plain) = (compose(&bare, (120, 60), 400, 250), backdrop(400, 250));
        let dark = |x, y| i32::from(plain.get_pixel(x, y).0[0]) - i32::from(picture.get_pixel(x, y).0[0]);
        assert_eq!(picture.get_pixel(200, 100), &Rgb([200, 0, 0]));
        let below = [141, 148, 156].map(|y| dark(200, y));
        assert!(below.is_sorted_by(|a, b| a > b) && below[2] > 0, "{below:?}");
        assert!(dark(200, 57) > 0 && dark(200, 57) < below[0] && dark(200, 220) == 0);
    }
}
