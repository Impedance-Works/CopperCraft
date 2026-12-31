//! A small picture of one board object, for the list of what is under a click. It is drawn once,
//! by the board's own [`prim`], and then only moved into place each frame.

use super::{NM_PER_MIL, Sink, Tess, Xf, drill, kind_outline, layer_of, palette, part_item, placed_kind, prim};
use coppercraft_model::flip::Flip;
use coppercraft_model::geom::{Point, Polygon, Rect};
use coppercraft_model::pcb::{self, Kind, Layer};
use egui::{Color32, Shape, Vec2, pos2, vec2};

/// The size of a picture, in points.
pub const SIZE: Vec2 = vec2(56.0, 40.0);
/// The room an object is fitted into.
const FIT: Vec2 = vec2(44.0, 28.0);
/// How wide a track or an arc is drawn: it runs through the picture.
const LINE: f32 = 7.0;
/// Text is never drawn smaller than this; a long one runs out of the picture instead.
const TEXT: f32 = 9.0;
/// The most pads and lines drawn of a part: past this they are finer than the picture.
const MOST: usize = 400;

/// Part `id` of the board (or only `item` of it), or the board item that is `own`, seen from `near`. The shapes sit in
/// a [`SIZE`] picture whose top left corner is 0, 0, and may run over its edges.
pub fn thumb(b: &pcb::Board, own: Option<&Kind>, id: u64, item: Option<u64>, near: Point, colour: &dyn Fn(Layer) -> Color32) -> Vec<Shape> {
    let kinds = match item {
        Some(item) => part_item(b, id, item).map(|(_, k)| k).into_iter().collect(),
        None => match own {
            Some(k) => vec![k.clone()],
            None => b.components.iter().find(|c| c.id.0 == id).map(|c| part(c, b.flip())).unwrap_or_default(),
        },
    };
    thumb_of(&kinds, near, colour)
}

/// [`thumb`] of any shapes.
pub fn thumb_of(kinds: &[Kind], near: Point, colour: &dyn Fn(Layer) -> Color32) -> Vec<Shape> {
    let Some(xf) = view_of(kinds, near) else { return vec![] };
    let mut sink = Sink::over(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE));
    for k in kinds {
        let c = colour(layer_of(k));
        match k {
            // The area it was drawn with: the poured copper can be thousands of points.
            Kind::Pour(p) => sink.mesh(&xf, c, None, || Tess::polygons([&Polygon { outline: p.outline.clone(), holes: vec![] }])),
            k => prim(&mut sink, &xf, k, None, c, 1.0),
        }
        if let Some((at, diameter)) = drill(k) {
            sink.circle_filled(xf.p(at), xf.len(diameter / 2), palette().hole());
        }
    }
    sink.close();
    sink.shapes
}

/// What a part is known by at this size: its pads and silkscreen lines, or everything it has.
fn part(c: &pcb::Component, flip: Flip) -> Vec<Kind> {
    let all = || c.footprint.items.iter().map(|i| &i.kind).filter(|k| !matches!(k, Kind::Text(_)));
    let main = |k: &&Kind| matches!(k, Kind::Pad(_)) || matches!(layer_of(k), Layer::TopOverlay | Layer::BottomOverlay);
    let mut kinds: Vec<&Kind> = all().filter(main).collect();
    if kinds.is_empty() {
        kinds = all().collect();
    }
    let step = kinds.len().div_ceil(MOST).max(1);
    kinds.into_iter().step_by(step).map(|k| placed_kind(c, k, flip, false)).collect()
}

fn view_of(kinds: &[Kind], near: Point) -> Option<Xf> {
    let mils = |q: Point| pos2(q.x as f32 / NM_PER_MIL, q.y as f32 / NM_PER_MIL);
    let line = |at: Point, width: i64| Some(Xf { screen: (SIZE / 2.0).to_pos2(), centre: mils(at), zoom: LINE * NM_PER_MIL / width.max(1) as f32 });
    match kinds {
        [Kind::Track { a, b, width, .. }] => {
            let (ab, aq) = (*b - *a, near - *a);
            let t = if ab == Point::default() { 0.0 } else { (aq.dot(ab) as f64 / ab.dot(ab) as f64).clamp(0.0, 1.0) };
            return line(Point { x: a.x + (ab.x as f64 * t) as i64, y: a.y + (ab.y as f64 * t) as i64 }, *width);
        }
        [Kind::Arc { arc, width, .. }] => {
            let d = near - arc.centre;
            let angle = if d == Point::default() { arc.start } else { (d.y as f64).atan2(d.x as f64).to_degrees() };
            return line(Point::polar(arc.centre, arc.radius, angle), *width);
        }
        _ => {}
    }
    let mut rings = kinds.iter().filter_map(|k| if let Kind::Pour(p) = k { Some(vec![p.outline.clone()]) } else { kind_outline(k, 0) }).flatten().flatten().peekable();
    rings.peek()?;
    let r: Rect = rings.collect();
    let size = vec2((r.max.x - r.min.x) as f32, (r.max.y - r.min.y) as f32).max(vec2(1.0, 1.0)) / NM_PER_MIL;
    let mut zoom = (FIT.x / size.x).min(FIT.y / size.y);
    if let [Kind::Text(t)] = kinds {
        zoom = zoom.max(TEXT * NM_PER_MIL / t.height.max(1) as f32);
    }
    Some(Xf { screen: (SIZE / 2.0).to_pos2(), centre: mils(r.min) + size / 2.0, zoom })
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    fn picture(kind: Kind, near: Point) -> Vec<Shape> {
        thumb(&pcb::Board::default(), Some(&kind), 1, None, near, &|_| Color32::RED)
    }

    fn bounds(shapes: &[Shape]) -> egui::Rect {
        shapes.iter().fold(egui::Rect::NOTHING, |r, s| r | s.visual_bounding_rect())
    }

    #[test]
    fn a_track_runs_through_the_picture_where_it_was_clicked() {
        let track = Kind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(50_000_000, 0), width: 250_000 };
        let s = picture(track.clone(), pt(20_000_000, 90_000));
        let r = bounds(&s);
        assert!(r.left() < 0.0 && r.right() > SIZE.x, "{r:?}");
        assert!((r.center().y - 20.0).abs() < 0.5 && (r.height() - LINE).abs() < 2.0, "{r:?}");
        // At its end the end shows.
        assert!(bounds(&picture(track, pt(0, 0))).left() > 20.0);
    }

    #[test]
    fn everything_else_is_fitted_in_the_layer_colour() {
        let via = Kind::Via(pcb::Via { at: pt(5_000_000, 7_000_000), diameter: 600_000, hole: 300_000, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() });
        let s = picture(via, pt(0, 0));
        assert_eq!(s.len(), 2, "the ring and its hole");
        let r = bounds(&s);
        assert!((r.center() - (SIZE / 2.0).to_pos2()).length() < 0.5 && (r.height() - FIT.y).abs() < 0.5, "{r:?}");
        let s = picture(Kind::Fill { layer: Layer::Copper(0), a: pt(0, 0), b: pt(4_000_000, 1_000_000), angle: 0.0 }, pt(0, 0));
        assert!(matches!(&s[..], [Shape::Rect(f)] if f.fill == Color32::RED && (f.rect.width() - FIT.x).abs() < 0.5), "{s:?}");
        let s = picture(Kind::Region { layer: Layer::Copper(0), kind: pcb::RegionKind::Copper, polygon: Polygon { outline: vec![], holes: vec![] } }, pt(0, 0));
        assert!(s.is_empty(), "nothing to draw is no picture");
    }
}
