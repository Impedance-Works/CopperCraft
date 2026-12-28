//! The drawing in Choose Footprint: the pads with the two sizes that tell packages apart, and
//! what is different about another footprint of the same name.

use super::pads;
use crate::view::layer_of;
use crate::shell::panels::draw_land;
use crate::view::{self, Xf};
use coppercraft_engine::commands::part_3d::pad_box;
use coppercraft_model::geom::{Point, Rect as GRect, pt};
use coppercraft_model::pcb::{Footprint, Layer};
use egui::{Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, pos2, vec2};

const BODY: Layer = Layer::Mechanical(13);
const LAYERS: [Layer; 6] = [BODY, Layer::Copper(0), Layer::MultiLayer, Layer::TopOverlay, Layer::COURTYARD, Layer::BOARD_EDGE];
const PAPER: Color32 = Color32::from_rgb(0x11, 0x13, 0x18);
const LINE: Color32 = Color32::from_gray(0xB8);
/// A difference smaller than this, in nm, is rounding.
const SAME: i64 = 5_000;

/// What the drawing measures.
#[derive(Default)]
pub(super) struct Dims {
    all: Option<GRect>,
    /// Two neighbouring pads at the closest spacing, one above or beside the other.
    pitch: Option<(Point, Point)>,
}

/// Along x and y together.
fn apart(a: Point, b: Point) -> i64 {
    (a.x - b.x).abs() + (a.y - b.y).abs()
}

impl Dims {
    pub fn of(fp: &Footprint) -> Dims {
        let at: Vec<Point> = pads(fp).map(|p| p.at).collect();
        // Two pads have no pitch, only a size over all; and a very large grid is not worth the wait.
        let pairs = at.iter().enumerate().filter(|_| (3..3_000).contains(&at.len())).flat_map(|(i, a)| at[i + 1..].iter().map(move |b| (*a, *b)));
        // Of those as close, the pair at the right and top, where its size is drawn.
        let pitch = pairs.filter(|(a, b)| (a.x == b.x) != (a.y == b.y)).min_by_key(|&(a, b)| (apart(a, b), -a.x.min(b.x), -a.y.min(b.y)));
        let all = pad_box(fp);
        Dims { all: (!at.is_empty() && !all.is_empty()).then_some(all), pitch }
    }
}

fn mm(nm: i64) -> String {
    format!("{:.2}", nm as f64 / 1e6)
}

/// A size between two points: a line with a bar at each end, broken for the words.
fn size(p: &Painter, a: Pos2, b: Pos2, text: &str) {
    let line = Stroke::new(1.0, view::on_board(LINE));
    let flat = a.y == b.y;
    let end = if flat { vec2(0.0, 5.0) } else { vec2(5.0, 0.0) };
    p.line_segment([a - end, a + end], line);
    p.line_segment([b - end, b + end], line);
    let ink = view::on_board(Color32::WHITE);
    let words = p.layout_no_wrap(text.into(), FontId::proportional(12.0), ink);
    let middle = a + (b - a) / 2.0;
    if flat {
        let half = words.size().x / 2.0 + 6.0;
        if (b.x - a.x).abs() > 2.0 * half + 8.0 {
            p.line_segment([a, middle - vec2(half, 0.0)], line);
            p.line_segment([middle + vec2(half, 0.0), b], line);
            p.galley(middle - words.size() / 2.0, words, ink);
        } else {
            p.line_segment([a, b], line);
            p.galley(middle + vec2(-words.size().x / 2.0, 6.0), words, ink);
        }
    } else {
        p.line_segment([a, b], line);
        p.galley(middle + vec2(9.0, -words.size().y / 2.0), words, ink);
    }
}

/// Draw `fp` with its sizes into a space of `height`, and `other` outlined over it.
pub(super) fn draw(ui: &mut Ui, height: f32, fp: &Footprint, dims: &Dims, other: Option<&Footprint>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    ui.painter().rect_filled(rect, 8.0, view::palette().picture_ground(PAPER));
    let p = ui.painter_at(rect);
    // Room for the sizes on every side, so that the pads stay in the middle.
    let mut shown = LAYERS.to_vec();
    shown.extend(fp.bodies.iter().map(|b| b.layer).filter(|l| !LAYERS.contains(l)));
    let (xf, drawn) = draw_land(&p, rect.shrink2(vec2(48.0, 36.0)), fp, &shown);
    if let Some(other) = other { outline(&p, &xf, other) }
    let Some(all) = dims.all else { return };
    let (low, high) = (xf.p(all.min), xf.p(all.max));
    let below = drawn.bottom() + 16.0;
    size(&p, pos2(low.x, below), pos2(high.x, below), &format!("{} mm", mm(all.width())));
    if let Some((a, b)) = dims.pitch {
        let text = mm(apart(a, b));
        let (a, b) = (xf.p(a), xf.p(b));
        if a.x == b.x {
            let x = drawn.right() + 10.0;
            size(&p, pos2(x, a.y.min(b.y)), pos2(x, a.y.max(b.y)), &text);
        } else {
            let y = drawn.top() - 26.0;
            size(&p, pos2(a.x.min(b.x), y), pos2(a.x.max(b.x), y), &text);
        }
    }
}

fn outline(p: &Painter, xf: &Xf, fp: &Footprint) {
    for pad in pads(fp) {
        let r = coppercraft_parts::tidy::pad_rect(pad);
        p.rect_stroke(Rect::from_two_pos(xf.p(r.min), xf.p(r.max)), CornerRadius::ZERO, Stroke::new(1.5, view::on_board(Color32::WHITE)), StrokeKind::Middle);
    }
}

/// The colours of what `fp` has.
pub(super) fn legend(ui: &mut Ui, fp: &Footprint) {
    let has = |layer: Layer| fp.items.iter().any(|i| layer_of(&i.kind) == layer);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (layer, name, shown) in [
            (Layer::Copper(0), "Copper", pads(fp).any(|p| p.layer == Layer::Copper(0))),
            (Layer::MultiLayer, "Through hole", pads(fp).any(|p| p.layer == Layer::MultiLayer)),
            (Layer::TopOverlay, "Silkscreen", has(Layer::TopOverlay)),
            (Layer::COURTYARD, "Courtyard", has(Layer::COURTYARD)),
            (fp.bodies.first().map_or(BODY, |b| b.layer), "Body", has(BODY) || !fp.bodies.is_empty()),
        ] {
            if !shown { continue }
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 2.0, view::layer_color(layer, 2));
            ui.weak(name);
            ui.add_space(8.0);
        }
    });
}

/// "Two footprints are called SOIC-8. This one has longer pads."
pub(super) fn twins(name: &str, count: usize, this: &Footprint, other: &Footprint, library: &str) -> String {
    let many = match count { 2 => "Two".into(), 3 => "Three".into(), n => n.to_string() };
    let than = if count == 2 { String::new() } else { format!(" than the one in {library}") };
    let how = match differs(this, other) {
        Some(how) => format!("This one has {how}{than}."),
        None if this == other => format!("This one is the same as the one in {library}."),
        None => "Their pads are the same; only the drawing differs.".into(),
    };
    format!("{many} footprints are called {name}. {how}")
}

/// How the pads of `this` differ from those of `other`: "longer pads", "2 more pads".
pub(super) fn differs(this: &Footprint, other: &Footprint) -> Option<String> {
    let sorted = |f| { let mut v: Vec<_> = pads(f).collect(); v.sort_by(|a, b| (&a.name, a.at.x, a.at.y).cmp(&(&b.name, b.at.x, b.at.y))); v };
    let (a, b) = (sorted(this), sorted(other));
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    if a.len() != b.len() {
        let n = a.len().abs_diff(b.len());
        return Some(format!("{n} {} pad{}", if a.len() > b.len() { "more" } else { "fewer" }, plural(n)));
    }
    if a.iter().zip(&b).any(|(a, b)| a.name != b.name) { return Some("other pad numbers".into()) }
    let holes = |v: &[&coppercraft_model::pcb::Pad]| v.iter().filter(|p| p.hole.is_some()).count();
    if holes(&a) != holes(&b) { return Some(format!("{} holes", if holes(&a) > holes(&b) { "more" } else { "fewer" })) }
    // The mean over the pads, in nm.
    let mean = |v: &[&coppercraft_model::pcb::Pad], of: &dyn Fn(&coppercraft_model::pcb::Pad) -> i64| v.iter().map(|p| of(p)).sum::<i64>() / v.len().max(1) as i64;
    let change = |of: &dyn Fn(&coppercraft_model::pcb::Pad) -> i64, more: &str, less: &str| match mean(&a, of) - mean(&b, of) {
        d if d > SAME => Some(more.to_string()),
        d if d < -SAME => Some(less.to_string()),
        _ => None,
    };
    let sizes: Vec<String> = [change(&|p| p.size.x.max(p.size.y), "longer", "shorter"), change(&|p| p.size.x.min(p.size.y), "wider", "narrower")].into_iter().flatten().collect();
    let middle = |f: &Footprint| pad_box(f).centre();
    let (ca, cb) = (middle(this), middle(other));
    let spread = |v: &[&coppercraft_model::pcb::Pad], c: Point| v.iter().map(|p| apart(p.at, c)).sum::<i64>() / v.len().max(1) as i64;
    let apart = match spread(&a, ca) - spread(&b, cb) {
        d if d > SAME => Some("further apart"),
        d if d < -SAME => Some("closer together"),
        _ => None,
    };
    if !sizes.is_empty() || apart.is_some() {
        let sizes = sizes.join(" and ");
        return Some([sizes.as_str(), if sizes.is_empty() { "pads" } else { " pads" }, if apart.is_some() { ", " } else { "" }, apart.unwrap_or("")].concat().replace("pads, ", if sizes.is_empty() { "pads " } else { "pads, " }));
    }
    let drill = |p: &coppercraft_model::pcb::Pad| p.hole.as_ref().map_or(0, |h| h.diameter);
    change(&drill, "larger holes", "smaller holes").or_else(|| {
        a.iter().zip(&b).any(|(a, b)| a.shape != b.shape || a.angle != b.angle || pt(a.at.x - ca.x, a.at.y - ca.y) != pt(b.at.x - cb.x, b.at.y - cb.y)).then(|| "pads of another shape or place".into())
    })
}
