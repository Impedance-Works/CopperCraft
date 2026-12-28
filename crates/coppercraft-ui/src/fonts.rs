//! The semibold face.

use egui::{FontId, Ui};
use solidcraft_ui_kit::type_face::semibold;

/// The semibold face, or the regular one in a context that has none (a test's).
pub fn bold(ui: &Ui, size: f32) -> FontId {
    bold_font(ui.ctx(), size)
}

pub fn bold_font(ctx: &egui::Context, size: f32) -> FontId {
    bound(ctx, semibold(size))
}

/// `font`, or the regular face where its family is not installed.
pub fn bound(ctx: &egui::Context, font: FontId) -> FontId {
    if ctx.fonts(|f| f.definitions().families.contains_key(&font.family)) { font } else { FontId::proportional(font.size) }
}
