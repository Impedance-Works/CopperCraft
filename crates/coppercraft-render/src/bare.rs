//! A bare board seen from straight above, as the Home page shows it: solder mask with the copper
//! under it showing through, mask openings, pads, silkscreen and holes.

use super::*;
use coppercraft_gerber::read::{Layer, read_text};
use coppercraft_gerber::{Options, plot};

/// The colours of a bare board, as RGB.
pub struct Colours {
    pub core: [u8; 3],
    pub mask: [u8; 3],
    pub finish: [u8; 3],
    pub silk: [u8; 3],
}

/// A bare board seen from straight above, cut out of its background.
pub struct Bare {
    pub width: u32,
    pub height: u32,
    /// Straight (not premultiplied) RGBA; clear outside the board, in its cutouts and in its holes' outside.
    pub rgba: Vec<u8>,
    /// How much of each pixel is top copper under the mask, 0 to 255: where light can run.
    pub tracks: Vec<u8>,
}

fn add_ring(pb: &mut PathBuilder, pts: &[Point], px: &Px) {
    for (i, p) in pts.iter().enumerate() {
        let (x, y) = px.xy(*p);
        if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
    pb.close();
}

/// The board's outline less its cutouts, filled white with a smooth edge, `w` by `h` pixels.
fn shape_mask(board: &pcb::Board, px: &Px, w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let mut pb = PathBuilder::new();
    add_ring(&mut pb, &outline_points(board), px);
    for ring in cutout_points(board) {
        add_ring(&mut pb, &ring, px);
    }
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    if let Some(p) = pb.finish() {
        pm.fill_path(&p, &paint, FillRule::EvenOdd, Transform::identity(), None);
    }
    Some(pm)
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let f = |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round().clamp(0.0, 255.0) as u8;
    [f(0), f(1), f(2)]
}

fn blend(c: &mut [f32; 3], target: [u8; 3], t: f32) {
    for (k, ch) in c.iter_mut().enumerate() {
        *ch += (f32::from(target[k]) - *ch) * t;
    }
}

/// `board` from the top, as large as fits in `width` by `height`; the picture is no larger than the board.
/// None when the board has no outline.
pub fn draw(board: &pcb::Board, colours: &Colours, width: u32, height: u32) -> Option<Bare> {
    let outline = outline_points(board);
    if outline.len() < 3 {
        return None;
    }
    let extent: Rect = outline.into_iter().collect();
    let (bw, bh) = (extent.width() as f64, extent.height() as f64);
    if bw <= 0.0 || bh <= 0.0 || width == 0 || height == 0 {
        return None;
    }
    let scale = (f64::from(width) / bw).min(f64::from(height) / bh).max(1e-12);
    let w = ((bw * scale).floor() as u32).clamp(1, width);
    let h = ((bh * scale).floor() as u32).clamp(1, height);
    let px = Px::centred(extent.centre(), scale, w, h, false);
    let plots = plot(board, &Options { absolute: true, ..Options::default() });
    let find = |suffix: &str| plots.iter().find(|p| p.name.ends_with(suffix)).map(|p| read_text(&p.name, &p.text));
    let cover = |l: Option<Layer>, min_w: f32| l.and_then(|l| gerber::layer_alone(w, h, &l, &px, 0xFFFFFF, min_w));
    let copper = cover(find("-F_Cu.gbr"), 1.0);
    let openings = cover(find("-F_Mask.gbr"), 1.0);
    let silk = cover(find("-F_Silkscreen.gbr"), 1.0);
    let mut drills: Option<Layer> = None;
    for p in plots.iter().filter(|p| p.name.ends_with(".drl")) {
        let l = read_text(&p.name, &p.text);
        match &mut drills {
            Some(d) => d.objs.extend(l.objs),
            None => drills = Some(l),
        }
    }
    let holes = cover(drills, 0.0);
    let shape = shape_mask(board, &px, w, h)?;
    let mean = (u32::from(colours.mask[0]) + u32::from(colours.mask[1]) + u32::from(colours.mask[2])) / 3;
    let under = if mean > 200 { mix(colours.mask, [0, 0, 0], 0.10) } else { mix(colours.mask, [255, 255, 255], 0.14) };
    let n = (w as usize) * (h as usize);
    let mut rgba = Vec::with_capacity(n * 4);
    let mut tracks = Vec::with_capacity(n);
    let alpha = |pm: &Option<Pixmap>, i: usize| pm.as_ref().map_or(0.0, |p| f32::from(p.pixels()[i].alpha()) / 255.0);
    for (i, sp) in shape.pixels().iter().enumerate() {
        let a_board = f32::from(sp.alpha()) / 255.0;
        let a_cu = alpha(&copper, i);
        let a_open = alpha(&openings, i);
        let a_silk = alpha(&silk, i);
        let a_hole = alpha(&holes, i);
        tracks.push(((a_cu * (1.0 - a_open) * a_board * (1.0 - a_hole)) * 255.0).round().clamp(0.0, 255.0) as u8);
        if sp.alpha() == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let mut c = [f32::from(colours.mask[0]), f32::from(colours.mask[1]), f32::from(colours.mask[2])];
        blend(&mut c, under, a_cu);
        blend(&mut c, colours.core, a_open);
        blend(&mut c, colours.finish, a_cu * a_open);
        blend(&mut c, colours.silk, a_silk);
        blend(&mut c, [18, 18, 20], a_hole);
        rgba.extend_from_slice(&[c[0].round().clamp(0.0, 255.0) as u8, c[1].round().clamp(0.0, 255.0) as u8, c[2].round().clamp(0.0, 255.0) as u8, sp.alpha()]);
    }
    Some(Bare { width: w, height: h, rgba, tracks })
}
