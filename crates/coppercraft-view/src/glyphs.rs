//! TrueType letters drawn from textures of their coverage, made at the size they have on screen.
//! Plain triangles are not smoothed: small text had stair steps, and a stroke thinner than a
//! pixel (an underscore) could miss every pixel and vanish.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use coppercraft_gerber::ttf;
use coppercraft_model::geom::{Point, Polygon};
use egui::epaint::Mesh;
use egui::mutex::Mutex;
use egui::{Color32, ColorImage, Pos2, TextureHandle, TextureId, TextureOptions, Vec2, pos2, vec2};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use super::{NM_PER_MIL, Xf};

/// Side of one texture page in pixels.
const PAGE: usize = 1024;
/// Pages filled before they are set aside for new ones, which zooming makes happen now and then.
/// The ones set aside are still drawn from, until the next time, so that no frame makes every
/// letter at once.
const PAGES: usize = 3;
/// Places a letter can start within a pixel along its line, so that spacing does not jump.
const STEPS: f32 = 4.0;
/// A cell of more pixels than this is not worth a texture: its letters are drawn as outlines.
const LARGEST: f32 = 192.0;
/// A cell higher than this starts its letters on whole pixels: a quarter of one no longer shows,
/// and large letters would fill the pages four times as fast.
const FINE: f32 = 48.0;
/// The time one frame may spend making letters while another size of them is there to stretch.
const BUDGET: Duration = Duration::from_millis(1);
/// While the zoom changes, letters are made in sizes this many to each doubling and stretched the
/// few percent to fit, so that a zoom does not make every letter again in every frame.
const SIZES: f32 = 6.0;
/// Part of a pixel that is covered shows a little stronger than its share (a power below one), so
/// that a stroke much thinner than a pixel stays visible.
const WEIGHT: f32 = 0.7;

/// One letter of a text: where its [`ttf::letter`] origin lands, and where its cell's two sides
/// point, relative to the text's place.
pub(super) struct Placed {
    pub c: char,
    pub at: Point,
    pub along: Point,
    pub up: Point,
}

/// The face and style of a text.
pub(super) struct Style<'a> {
    pub face: &'a ttf::Face,
    pub family: &'a str,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    face: &'static str,
    slant: bool,
    c: char,
    /// The cell's sides in quarter pixels, y down.
    sides: [i32; 4],
    step: [u8; 2],
}

/// Where a letter is in the pages, and where its corner goes from the pixel it starts in.
#[derive(Clone, Copy)]
struct Slot {
    page: TextureId,
    from: [usize; 2],
    size: [usize; 2],
    offset: [i32; 2],
}

type Shared = Arc<Mutex<Atlas>>;

#[derive(Default)]
struct Pages {
    textures: Vec<TextureHandle>,
    /// The next free place in the last page, and the height of the row being filled.
    next: [usize; 2],
    row: usize,
    /// `None` for a letter that paints nothing, such as a space.
    slots: HashMap<Key, Option<Slot>>,
}

#[derive(Default)]
struct Atlas {
    new: Pages,
    old: Pages,
    pass: u64,
    /// What this frame has spent making letters.
    spent: Duration,
    /// Pixels to a nanometre in the last frame and in this one, by window.
    zooms: HashMap<egui::ViewportId, Zoom>,
}

#[derive(Clone, Copy, Default)]
struct Zoom {
    pass: u64,
    now: f32,
    before: f32,
}

/// A letter's coverage: its pixels, their size, and the corner's place from the origin.
fn raster(polys: &[Polygon], along: Vec2, up: Vec2, step: Vec2) -> Option<(ColorImage, [i32; 2])> {
    let cell = ttf::LETTER_CELL as f32;
    let at = |p: &Point| step + along * (p.x as f32 / cell) + up * (p.y as f32 / cell);
    let mut all = egui::Rect::NOTHING;
    polys.iter().flat_map(|p| &p.outline).for_each(|p| all.extend_with(at(p).to_pos2()));
    if !all.is_positive() {
        return None;
    }
    let (left, top) = (all.min.x.floor() - 1.0, all.min.y.floor() - 1.0);
    let (w, h) = ((all.max.x.ceil() - left) as u32 + 1, (all.max.y.ceil() - top) as u32 + 1);
    let mut map = Pixmap::new(w, h)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    for poly in polys {
        let mut path = PathBuilder::new();
        for ring in std::iter::once(&poly.outline).chain(&poly.holes) {
            for (i, p) in ring.iter().enumerate() {
                let q = at(p) - vec2(left, top);
                if i == 0 { path.move_to(q.x, q.y) } else { path.line_to(q.x, q.y) }
            }
            path.close();
        }
        if let Some(path) = path.finish() {
            map.fill_path(&path, &paint, FillRule::EvenOdd, Transform::identity(), None);
        }
    }
    let weighted = |a: u8| ((f32::from(a) / 255.0).powf(WEIGHT) * 255.0).round() as u8;
    let pixels = map.pixels().iter().map(|p| Color32::from_white_alpha(weighted(p.alpha()))).collect();
    Some((ColorImage::new([w as usize, h as usize], pixels), [left as i32, top as i32]))
}

impl Atlas {
    /// The letter `key` asks for in one of `sizes` (its sides, and what stretches it to the size
    /// asked for), first choice first. Past the frame's budget another size already made will do.
    fn find(&mut self, ctx: &egui::Context, mut key: Key, sizes: &[([i32; 4], f32)], style: &Style<'_>) -> (Option<Slot>, f32) {
        let (want, as_is) = sizes[0];
        key.sides = want;
        // The usual case, a letter already made, is one look-up.
        if let Some(slot) = self.new.slots.get(&key) {
            return (*slot, as_is);
        }
        if self.spent >= BUDGET {
            for &(sides, stretch) in sizes {
                key.sides = sides;
                if let Some(slot) = self.new.slots.get(&key).or_else(|| self.old.slots.get(&key)) {
                    if sides != want {
                        ctx.request_repaint();
                    }
                    return (*slot, stretch);
                }
            }
            key.sides = want;
        }
        let started = Instant::now();
        let slot = self.new.make(ctx, key, style);
        self.spent += started.elapsed();
        (slot, as_is)
    }
}

impl Pages {
    fn make(&mut self, ctx: &egui::Context, key: Key, style: &Style<'_>) -> Option<Slot> {
        let [a, b, c, d] = key.sides.map(|v| v as f32 / 4.0);
        let step = vec2(f32::from(key.step[0]), f32::from(key.step[1])) / STEPS;
        let polys = ttf::letter(key.c, style.family, style.bold, style.italic);
        let slot = raster(&polys, vec2(a, b), vec2(c, d), step).filter(|(image, _)| image.size.iter().all(|s| *s <= PAGE)).map(|(image, offset)| {
            let [w, h] = image.size;
            if self.next[0] + w > PAGE {
                self.next = [0, self.next[1] + self.row];
                self.row = 0;
            }
            if self.textures.is_empty() || self.next[1] + h > PAGE {
                let blank = ColorImage::filled([PAGE, PAGE], Color32::TRANSPARENT);
                self.textures.push(ctx.load_texture("sheet letters", blank, TextureOptions::LINEAR));
                (self.next, self.row) = ([0, 0], 0);
            }
            let (page, from) = (self.textures.len() - 1, self.next);
            self.textures[page].set_partial(from, image, TextureOptions::LINEAR);
            self.next[0] += w;
            self.row = self.row.max(h);
            Slot { page: self.textures[page].id(), from, size: [w, h], offset }
        });
        self.slots.insert(key, slot);
        slot
    }
}

/// Draw `letters`, placed from `origin`, from the textures. `false`, and nothing drawn, when they
/// are too large or turned off the axes: the caller draws outlines instead.
pub(super) fn paint(p: &egui::Painter, xf: &Xf, style: &Style<'_>, origin: Point, letters: &[Placed], color: Color32) -> bool {
    let ppp = p.ctx().pixels_per_point();
    let k = xf.zoom * ppp / NM_PER_MIL;
    let px = |q: Point| vec2(q.x as f32 * k, -q.y as f32 * k);
    let Some(first) = letters.first() else { return true };
    let (along, up) = (px(first.along), px(first.up));
    let square = |v: Vec2| v.x.abs().min(v.y.abs()) < 0.01 * v.x.abs().max(v.y.abs());
    if !square(along) || !square(up) || up.length() > LARGEST {
        return false;
    }
    let quarter = |v: f32| (v * 4.0).round() as i32;
    let level = along.x.abs() > along.y.abs();
    let atlas = p.ctx().data_mut(|d| d.get_temp_mut_or_default::<Shared>(egui::Id::unique("sheet letters")).clone());
    let mut atlas = atlas.lock();
    // Letters already sent to be painted this frame must keep their pixels, so the pages are only
    // thrown away between frames.
    let pass = p.ctx().cumulative_pass_nr();
    if atlas.pass != pass && atlas.new.textures.len() > PAGES {
        atlas.old = std::mem::take(&mut atlas.new);
    }
    if atlas.pass != pass {
        atlas.spent = Duration::ZERO;
    }
    atlas.pass = pass;
    let zoom = atlas.zooms.entry(p.ctx().viewport_id()).or_default();
    if zoom.pass != pass {
        *zoom = Zoom { pass, now: k, before: if zoom.now == 0.0 { k } else { zoom.now } };
    } else {
        zoom.now = k;
    }
    let moving = zoom.now != zoom.before;
    if moving {
        // One more frame once the zoom rests, to make the letters at their own size.
        p.ctx().request_repaint();
    }
    let height = up.length().max(1.0);
    let sized = |stretch: f32| ([along.x, along.y, up.x, up.y].map(|v| quarter(v / stretch)), stretch);
    let step_of = (height.log2() * SIZES).ceil();
    let bucket = |n: f32| sized(height / (n / SIZES).exp2());
    let near = [bucket(step_of), bucket(step_of - 1.0), bucket(step_of + 1.0)];
    let sizes: Vec<_> = (!moving).then(|| sized(1.0)).into_iter().chain(near).collect();
    let fine = if height > FINE { 1.0 } else { STEPS };
    let mut meshes: Vec<Mesh> = vec![];
    for letter in letters {
        let at: Pos2 = (xf.p(origin + letter.at).to_vec2() * ppp).to_pos2();
        // The line sits on whole pixels, which keeps its flat strokes crisp; along it a letter
        // starts at the nearest quarter pixel.
        let (x, y) = if level { ((at.x * fine).round() / fine, at.y.round()) } else { (at.x.round(), (at.y * fine).round() / fine) };
        let base = pos2(x.floor(), y.floor());
        let step = [((x - base.x) * STEPS) as u8, ((y - base.y) * STEPS) as u8];
        let key = Key { face: style.face.ps_name, slant: style.face.synth_italic, c: letter.c, sides: sizes[0].0, step };
        let (slot, stretch) = atlas.find(p.ctx(), key, &sizes, style);
        let Some(slot) = slot else { continue };
        let size = vec2(slot.size[0] as f32, slot.size[1] as f32);
        let corner = base + vec2(slot.offset[0] as f32, slot.offset[1] as f32) * stretch;
        let from = pos2(slot.from[0] as f32, slot.from[1] as f32);
        let i = match meshes.iter().position(|m| m.texture_id == slot.page) {
            Some(i) => i,
            None => {
                meshes.push(Mesh::with_texture(slot.page));
                meshes.len() - 1
            }
        };
        let screen = egui::Rect::from_min_size((corner.to_vec2() / ppp).to_pos2(), size * stretch / ppp);
        let uv = egui::Rect::from_min_size((from.to_vec2() / PAGE as f32).to_pos2(), size / PAGE as f32);
        meshes[i].add_rect_with_uv(screen, uv, color);
    }
    for mesh in meshes {
        p.add(mesh);
    }
    true
}

/// A smoothed edge round the outlines of `letters`, for those drawn as triangles.
pub(super) fn edges(p: &egui::Painter, xf: &Xf, style: &Style<'_>, origin: Point, letters: &[Placed], color: Color32) {
    let stroke = egui::Stroke::new(0.5 / p.ctx().pixels_per_point(), color);
    let cell = ttf::LETTER_CELL as f64;
    for letter in letters {
        let at = |q: &Point| {
            let (u, v) = (q.x as f64 / cell, q.y as f64 / cell);
            let moved = |a: i64, b: i64| (a as f64 * u + b as f64 * v).round() as i64;
            xf.p(origin + letter.at + coppercraft_model::geom::pt(moved(letter.along.x, letter.up.x), moved(letter.along.y, letter.up.y)))
        };
        for poly in ttf::letter(letter.c, style.family, style.bold, style.italic) {
            for ring in std::iter::once(&poly.outline).chain(&poly.holes) {
                let mut points: Vec<Pos2> = ring.iter().map(at).collect();
                points.dedup_by(|a, b| a.distance_sq(*b) < 0.25);
                if points.len() > 2 {
                    p.add(egui::Shape::closed_line(points, stroke));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use coppercraft_model::geom::pt;
    use coppercraft_model::pcb::TextFont;
    use egui::epaint::{ImageData, Mesh, Shape};
    use egui::{Align2, Color32, TextureId, pos2, vec2};

    use super::super::sheet_draw::text_in;
    use super::super::{NM_PER_MIL, Xf};

    /// The most any pixel centre is covered by `mesh`, reading `textures` as the painter would.
    fn strongest(mesh: &Mesh, textures: &HashMap<TextureId, ([usize; 2], Vec<Color32>)>) -> u8 {
        let mut most = 0;
        for tri in mesh.indices.chunks_exact(3) {
            let v = [0, 1, 2].map(|i| mesh.vertices[tri[i] as usize]);
            let side = |a: egui::Pos2, b: egui::Pos2, q: egui::Pos2| (b.x - a.x) * (q.y - a.y) - (b.y - a.y) * (q.x - a.x);
            let area = side(v[0].pos, v[1].pos, v[2].pos);
            if area == 0.0 {
                continue;
            }
            let lo = v[0].pos.min(v[1].pos).min(v[2].pos);
            let hi = v[0].pos.max(v[1].pos).max(v[2].pos);
            for y in lo.y.floor() as i32..=hi.y.ceil() as i32 {
                for x in lo.x.floor() as i32..=hi.x.ceil() as i32 {
                    let q = pos2(x as f32 + 0.5, y as f32 + 0.5);
                    let w = [side(v[1].pos, v[2].pos, q) / area, side(v[2].pos, v[0].pos, q) / area, side(v[0].pos, v[1].pos, q) / area];
                    if w.iter().any(|w| *w < 0.0) {
                        continue;
                    }
                    let alpha = textures.get(&mesh.texture_id).map_or(255, |(size, pixels)| {
                        let uv = (0..3).fold(vec2(0.0, 0.0), |sum, i| sum + v[i].uv.to_vec2() * w[i]);
                        let (tx, ty) = ((uv.x * size[0] as f32) as usize, (uv.y * size[1] as f32) as usize);
                        pixels[ty * size[0] + tx].a()
                    });
                    most = most.max(alpha);
                }
            }
        }
        most
    }

    /// Draw "_" in a cell `cell` pixels high with the view `lift` of a pixel up, and say how
    /// strongly its strongest pixel shows.
    fn underscore(family: &str, cell: f32, lift: f32, angle: f64) -> u8 {
        let ctx = egui::Context::default();
        let size = 2_540_000;
        let xf = Xf { screen: pos2(100.0, 100.0 + lift), centre: pos2(0.0, 0.0), zoom: cell / (size as f32 / NM_PER_MIL) };
        let font = TextFont::TrueType { family: family.into(), bold: false, italic: false };
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))), ..Default::default() }, |ui| {
            text_in(ui.painter(), &xf, &font, pt(0, 0), "_", size, Align2::LEFT_BOTTOM, angle, Color32::BLACK);
        });
        let mut textures: HashMap<TextureId, ([usize; 2], Vec<Color32>)> = HashMap::new();
        for (id, deltas) in &out.textures_delta.set {
            if *id == TextureId::default() {
                continue;
            }
            for delta in deltas {
                let ImageData::Color(image) = &delta.image;
                match delta.pos {
                    None => {
                        textures.insert(*id, (image.size, image.pixels.clone()));
                    }
                    Some([x, y]) => {
                        let (size, pixels) = textures.get_mut(id).expect("the page was made first");
                        for (row, line) in image.pixels.chunks(image.size[0]).enumerate() {
                            pixels[(y + row) * size[0] + x..][..line.len()].copy_from_slice(line);
                        }
                    }
                }
            }
        }
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| match &s.shape { Shape::Mesh(m) => Some(strongest(m, &textures)), _ => None }).max().unwrap_or(0)
    }

    #[test]
    fn a_long_zoom_in_and_out_keeps_the_pages_and_letters_bounded() {
        let ctx = egui::Context::default();
        let font = TextFont::TrueType { family: "Arial".into(), bold: false, italic: false };
        let (mut most_pages, mut most_slots) = (0, 0);
        for frame in 0..600 {
            let cell = 4.0 * 48f32.powf(0.5 - 0.5 * (frame as f32 / 40.0).cos());
            let xf = Xf { screen: pos2(100.0, 100.0), centre: pos2(0.0, 0.0), zoom: cell / (2_540_000.0 / NM_PER_MIL) };
            ctx.run_ui(egui::RawInput::default(), |ui| {
                text_in(ui.painter(), &xf, &font, pt(0, 0), "DDR2_1_A0..DQS#", 2_540_000, Align2::LEFT_BOTTOM, 0.0, Color32::BLACK);
            })
            .drop_without_applying_deltas();
            let atlas = ctx.data_mut(|d| d.get_temp::<super::Shared>(egui::Id::unique("sheet letters"))).expect("letters were made");
            let atlas = atlas.lock();
            (most_pages, most_slots) = (most_pages.max(atlas.new.textures.len() + atlas.old.textures.len()), most_slots.max(atlas.new.slots.len() + atlas.old.slots.len()));
        }
        assert!(most_pages <= 2 * (super::PAGES + 1), "{most_pages} pages");
        assert!(most_slots < 20_000, "{most_slots} letters");
    }

    #[test]
    fn an_underscore_in_small_text_is_drawn_wherever_it_falls_between_pixels() {
        for family in ["Times New Roman", "Arial"] {
            for cell in [8.0, 12.0, 16.0, 22.0] {
                for lift in 0..8 {
                    for angle in [0.0, 90.0] {
                        let shown = underscore(family, cell, lift as f32 / 8.0, angle);
                        assert!(shown >= 80, "{family}, {cell} px, {lift}/8 px up, {angle} degrees: strongest pixel {shown} of 255");
                    }
                }
            }
        }
    }
}
