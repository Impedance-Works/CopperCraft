//! The semibold face.

use egui::{FontId, Ui};
use solidcraft_ui_kit::type_face::semibold;

/// The semibold face, or the regular one in a context that has none (a test's).
pub fn bold(ui: &Ui, size: f32) -> FontId {
    bold_font(ui.ctx(), size)
}

pub fn bold_font(ctx: &egui::Context, size: f32) -> FontId {
    let font = semibold(size);
    if ctx.fonts(|f| f.definitions().families.contains_key(&font.family)) { font } else { FontId::proportional(size) }
}
