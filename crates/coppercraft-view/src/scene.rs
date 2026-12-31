//! What a drawing adds, for tests to look at.

use egui::Shape;

/// The shapes one frame of `draw` adds, flattened.
pub fn scene(draw: impl Fn(&egui::Painter)) -> Vec<Shape> {
    fn flat(s: Shape, out: &mut Vec<Shape>) {
        match s {
            Shape::Vec(v) => v.into_iter().for_each(|s| flat(s, out)),
            s => out.push(s),
        }
    }
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| draw(&ui.ctx().layer_painter(egui::LayerId::background())));
    out.textures_delta.clear();
    let mut shapes = vec![];
    out.shapes.into_iter().for_each(|cs| flat(cs.shape, &mut shapes));
    shapes
}
