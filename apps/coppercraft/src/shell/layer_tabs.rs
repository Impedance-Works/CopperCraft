//! The layer tabs under a board. A right-click on them chooses short or long names, as in Altium;
//! a layer with a name of its own (GND) keeps it.

use super::{Shell, prefs};
use crate::view;
use coppercraft_model::pcb::Layer;
use egui::{Align2, Color32, FontId, Rect, Sense, pos2, vec2};

/// What a tab says when short names are on: `TL` for Top Layer, `L2` for the second copper layer,
/// `M14` for Mechanical 14.
pub(super) fn short(id: Layer, name: &str, copper: usize) -> String {
    use Layer::*;
    if name != view::layer_name(id, copper) {
        return name.into();
    }
    match id {
        Copper(0) => "TL".into(),
        Copper(n) if usize::from(n) + 1 >= copper => "BL".into(),
        Copper(n) => format!("L{}", n + 1),
        Plane(n) => format!("P{}", n + 1),
        Mechanical(n) => format!("M{n}"),
        TopOverlay => "TO".into(),
        BottomOverlay => "BO".into(),
        TopPaste => "TP".into(),
        BottomPaste => "BP".into(),
        TopSolder => "TS".into(),
        BottomSolder => "BS".into(),
        DrillGuide => "DG".into(),
        KeepOut => "KO".into(),
        DrillDrawing => "DD".into(),
        MultiLayer => "ML".into(),
    }
}

impl Shell {
    pub(super) fn layer_tabs(&mut self, ui: &mut egui::Ui) {
        let brief = prefs::short_layer_names();
        let copper = self.board_index().and_then(|i| self.session.project.boards.get(i))
            .map_or_else(|| self.layers.iter().filter(|l| matches!(l.id, Layer::Copper(_))).count(), |b| b.stack.copper_count());
        let mut choice = None;
        egui::ScrollArea::horizontal().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| ui.horizontal(|ui| {
            for (i, l) in self.layers.iter().enumerate() {
                let name = if brief { short(l.id, l.name, copper) } else { l.name.into() };
                let words = ui.fonts_mut(|f| f.layout_no_wrap(name.clone(), FontId::proportional(12.0), Color32::WHITE).size().x);
                let (r, mut resp) = ui.allocate_exact_size(vec2(words + 22.0, 20.0), Sense::click());
                if name != l.name {
                    resp = resp.on_hover_text(l.name);
                }
                let selected = i == self.active_layer;
                // The current layer's tab is lit and underlined in the layer's colour, as in Altium.
                let fill = if selected { ui.visuals().selection.bg_fill } else if resp.hovered() { ui.visuals().widgets.hovered.weak_bg_fill } else { ui.visuals().widgets.inactive.bg_fill };
                ui.painter().rect_filled(r, 2.0, fill);
                if selected {
                    ui.painter().rect_filled(Rect::from_min_max(pos2(r.min.x, r.max.y - 3.0), r.max), 0.0, l.color);
                }
                ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(5.0, 6.0), vec2(8.0, 8.0)), 1.0, l.color);
                let text = if selected { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
                ui.painter().text(r.min + vec2(17.0, 10.0), Align2::LEFT_CENTER, &name, FontId::proportional(12.0), text);
                if resp.clicked() {
                    self.active_layer = i;
                }
                resp.context_menu(|ui| {
                    for (on, label) in [(true, "Use Short Layer Names"), (false, "Use Long Layer Names")] {
                        if ui.radio(brief == on, label).clicked() {
                            choice = Some(on);
                            ui.close();
                        }
                    }
                });
            }
        }));
        if let Some(Err(e)) = choice.map(prefs::set_short_layer_names) {
            self.notice_error("Layers", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_are_all_different_and_leave_a_layers_own_name() {
        use Layer::*;
        let ids = [Copper(0), Copper(1), Copper(2), Copper(3), Plane(0), Mechanical(1), Mechanical(14), TopOverlay, BottomOverlay, TopPaste, BottomPaste, TopSolder, BottomSolder, DrillGuide, KeepOut, DrillDrawing, MultiLayer];
        let names: Vec<String> = ids.iter().map(|&l| short(l, &view::layer_name(l, 4), 4)).collect();
        assert_eq!(&names[..7], ["TL", "L2", "L3", "BL", "P1", "M1", "M14"]);
        assert_eq!(names.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "{names:?}");
        assert_eq!(short(Copper(1), "GND", 4), "GND");
    }
}
