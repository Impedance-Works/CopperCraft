//! Drawing a track or pair that is being routed: its copper, what it pushes aside, and where it is stuck.

use crate::view::{self, on_board};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_route::{Moved, Proposal};
use egui::{Color32, Stroke};

fn draw_line(p: &egui::Painter, xf: &view::Xf, [a, b]: [Point; 2], width: Coord, c: Color32) {
    let w = xf.len(width).max(1.5);
    p.line_segment([xf.p(a), xf.p(b)], Stroke::new(w, c));
    p.circle_filled(xf.p(a), w / 2.0, c);
    p.circle_filled(xf.p(b), w / 2.0, c);
}

/// The copper of a proposal, in its layers' colours put through `shade`; the board has `n` copper layers.
pub(super) fn draw_copper(p: &egui::Painter, xf: &view::Xf, n: usize, prop: &Proposal, shade: impl Fn(Color32) -> Color32) {
    for t in &prop.tracks {
        draw_line(p, xf, [t.a, t.b], t.width, shade(view::layer_color(t.layer, n)));
    }
    for a in &prop.arcs {
        let pts: Vec<egui::Pos2> = a.arc.flatten(5_000).into_iter().map(|q| xf.p(q)).collect();
        p.add(egui::Shape::line(pts, Stroke::new(xf.len(a.width).max(1.5), shade(view::layer_color(a.layer, n)))));
    }
    let palette = view::palette();
    let (metal, hole) = (palette.or_classic(palette.metal(), Color32::from_gray(190)), palette.or_classic(palette.hole(), Color32::from_gray(40)));
    for v in &prop.vias {
        p.circle_filled(xf.p(v.at), xf.len(v.diameter / 2).max(3.0), metal);
        p.circle_filled(xf.p(v.at), xf.len(v.hole / 2).max(1.5), hole);
    }
}

/// Pushed copper: its new place, outlined.
pub(super) fn draw_pushed(p: &egui::Painter, xf: &view::Xf, moved: &[Moved]) {
    let pushed = on_board(Color32::WHITE).gamma_multiply(0.6);
    for m in moved {
        match m {
            Moved::Line { path, width, .. } => path.windows(2).for_each(|w| draw_line(p, xf, [w[0], w[1]], *width, pushed)),
            Moved::Via { at, .. } => {
                p.circle_stroke(xf.p(*at), 6.0, Stroke::new(1.5, pushed));
            }
        }
    }
}

/// A red cross where the head stopped short of the cursor.
pub(super) fn draw_stuck(p: &egui::Painter, c: egui::Pos2) {
    let red = Stroke::new(2.0, on_board(Color32::from_rgb(0xFF, 0x40, 0x40)));
    p.line_segment([c + egui::vec2(-6.0, -6.0), c + egui::vec2(6.0, 6.0)], red);
    p.line_segment([c + egui::vec2(-6.0, 6.0), c + egui::vec2(6.0, -6.0)], red);
}
