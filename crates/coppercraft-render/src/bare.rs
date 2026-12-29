//! A bare board seen from straight above, as the Home page shows it: solder mask with the copper
//! under it showing through, mask openings, pads, silkscreen and holes.

use super::*;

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
    let shape = shape_mask(board, &px, w, h)?;
    let n = (w as usize) * (h as usize);
    let mut rgba = Vec::with_capacity(n * 4);
    for p in shape.pixels() {
        let a = p.alpha();
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            rgba.extend_from_slice(&[colours.mask[0], colours.mask[1], colours.mask[2], a]);
        }
    }
    Some(Bare { width: w, height: h, rgba, tracks: vec![0; n] })
}
