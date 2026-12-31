//! A bare board seen from straight above, as the Home page shows it: solder mask with the copper
//! under it showing through, mask openings, pads, silkscreen and holes.

use super::*;
use crate::gerber::{Px, layer_alone};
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
    /// Straight (not premultiplied) RGBA; clear outside the board and in its cutouts.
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
    let cover = |l: Option<Layer>, min_w: f32| l.and_then(|l| layer_alone(w, h, &l, &px, 0xFFFFFF, min_w));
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

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::Id;
    use coppercraft_model::geom::pt;

    const MM: i64 = 1_000_000;

    fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Vec<pcb::Edge> {
        let r = [pt(x0 * MM, y0 * MM), pt(x1 * MM, y0 * MM), pt(x1 * MM, y1 * MM), pt(x0 * MM, y1 * MM)];
        (0..4).map(|i| pcb::Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect()
    }

    fn board() -> pcb::Board {
        let item = |id: u64, kind: pcb::Kind| pcb::Item { id: Id(id), origin: None, net: None, kind };
        pcb::Board {
            outline: rect(0, 0, 20, 10),
            cutouts: vec![rect(16, 4, 18, 6)],
            items: vec![
                item(1, pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(3 * MM, 3 * MM), b: pt(10 * MM, 3 * MM), width: MM }),
                item(2, pcb::Kind::Pad(pcb::Pad {
                    name: "1".into(),
                    at: pt(3 * MM, 7 * MM),
                    angle: 0.0,
                    layer: pcb::Layer::MultiLayer,
                    shape: pcb::PadShape::Round,
                    size: pt(4 * MM, 4 * MM),
                    bottom: None,
                    mid: None,
                    mid_layers: None,
                    expansion: Default::default(),
                    hole: Some(pcb::Hole { diameter: MM, slot: None, plated: true }),
                    net: None,
                })),
                item(3, pcb::Kind::Text(pcb::Text {
                    layer: pcb::Layer::TopOverlay,
                    at: pt(8 * MM, 7 * MM),
                    text: "T".into(),
                    height: MM,
                    stroke: MM / 5,
                    angle: 0.0,
                    mirror: false,
                    font: Default::default(),
                    text_box: None,
                })),
            ].into_iter().map(Into::into).collect(),
            ..Default::default()
        }
    }

    fn colours() -> Colours {
        Colours { core: [30, 50, 30], mask: [255, 0, 0], finish: [218, 165, 32], silk: [240, 240, 240] }
    }

    fn pixel(bare: &Bare, x: i64, y: i64) -> usize {
        let scale = f64::from(bare.width) / (20.0 * MM as f64);
        let px = Px::centred(pt(10 * MM, 5 * MM), scale, bare.width, bare.height, false);
        let (fx, fy) = px.xy(pt(x * MM, y * MM));
        (fy.floor() as usize) * bare.width as usize + fx.floor() as usize
    }

    fn rgb(bare: &Bare, i: usize) -> [u8; 3] {
        let p = &bare.rgba[i * 4..i * 4 + 4];
        [p[0], p[1], p[2]]
    }

    #[test]
    fn the_picture_keeps_the_boards_shape_and_shows_its_layers() {
        let board = board();
        let c = colours();
        let bare = draw(&board, &c, 400, 400).expect("a picture");
        assert_eq!((bare.width, bare.height), (400, 200));
        assert!(bare.width <= 400 && bare.height <= 400 && bare.width == bare.height * 2);
        // The board is mask colour at its edge and clear in the cutout.
        let corner = pixel(&bare, 1, 1);
        assert_eq!(rgb(&bare, corner), c.mask);
        assert_eq!(bare.rgba[corner * 4 + 3], 255);
        let cutout = pixel(&bare, 17, 5);
        assert_eq!(bare.rgba[cutout * 4 + 3], 0);
        // Copper under the mask is lighter than the mask and shows in `tracks`, with nothing beside it.
        let track = pixel(&bare, 6, 3);
        let beside = pixel(&bare, 6, 1);
        let light = |c: [u8; 3]| c.map(u32::from).iter().sum::<u32>();
        assert!(light(rgb(&bare, track)) > light(c.mask));
        assert!(bare.tracks[track] > 200);
        assert_eq!(bare.tracks[beside], 0);
        // The pad's ring is the finish, its hole dark, and no track runs under the opening.
        let ring = pixel(&bare, 4, 7);
        let hole = pixel(&bare, 3, 7);
        assert_eq!(rgb(&bare, ring), c.finish);
        assert_eq!(bare.tracks[ring], 0);
        assert_eq!(rgb(&bare, hole), [18, 18, 20]);
    }

    #[test]
    fn a_smaller_size_is_respected() {
        let bare = draw(&board(), &colours(), 100, 300).expect("a picture");
        assert_eq!((bare.width, bare.height), (100, 50));
        assert!(bare.width <= 100 && bare.height <= 300);
    }

    #[test]
    fn a_board_without_an_outline_has_no_picture() {
        let mut b = board();
        b.outline.clear();
        assert!(draw(&b, &colours(), 400, 400).is_none());
    }

    #[test]
    fn the_user_origin_does_not_move_the_picture() {
        let c = colours();
        let plain = draw(&board(), &c, 400, 400).expect("a picture");
        let mut moved = board();
        moved.options = Some(pcb::BoardOptions { origin: pt(5 * MM, 6 * MM), ..Default::default() });
        let other = draw(&moved, &c, 400, 400).expect("a picture");
        assert_eq!((plain.width, plain.height), (other.width, other.height));
        assert_eq!(plain.rgba, other.rgba);
        assert_eq!(plain.tracks, other.tracks);
    }
}
