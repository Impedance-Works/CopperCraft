//! Preferences > Layer Colors: the board's colour set, and the layers given a colour of their own.
//! Each set keeps its own: going to another set and back changes none of them.

use super::super::{Shell, prop_rows};
use super::{Prefs, get, store};
use crate::view::{self, ColorSet};
use coppercraft_model::pcb::Layer;
use egui::{Align2, Color32, CursorIcon, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Role, WidgetInfo, pos2, vec2};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The colours the user gave layers of one set, by layer name ("Top Layer"), as 0xRRGGBB.
pub type Changed = BTreeMap<String, u32>;

/// What `f` reads from the preferences in use, without a copy of them: drawing asks many times a frame.
fn with<R>(f: impl FnOnce(&Prefs) -> R) -> R {
    if !cfg!(test)
        && let Ok(g) = super::PREFS.read()
        && let Some(p) = g.as_ref()
    {
        return f(p);
    }
    f(&get())
}

/// The colour set boards are drawn in.
pub fn board_colors() -> ColorSet {
    with(|p| p.board_colors)
}

/// Let drawing see the user's colours.
pub fn install_user_colors() {
    view::USER_COLORS.get_or_init(|| view::UserColors { layer_color: |name| layer_color(name), board_colors });
}

pub fn set_board_colors(set: ColorSet) -> Result<(), String> {
    let mut p = get();
    p.board_colors = set;
    store(&p)
}

/// The colour the user gave the layer named `name` in the set in use, if they changed it.
pub fn layer_color(name: impl FnOnce() -> String) -> Option<u32> {
    with(|p| Some(p.changed()).filter(|c| !c.is_empty()).and_then(|c| c.get(&name()).copied()))
}

/// Draw layer `l` in `color` from now on, while the set in use is.
pub fn set_layer_color(l: Layer, copper: usize, color: Color32) -> Result<(), String> {
    let mut p = get();
    p.recolor(l, copper, color);
    store(&p)
}

impl Prefs {
    /// The layers changed by hand in the set in use.
    pub fn changed(&self) -> &Changed {
        &self.layer_colors[self.board_colors as usize]
    }

    fn changed_mut(&mut self) -> &mut Changed {
        &mut self.layer_colors[self.board_colors as usize]
    }

    /// Give layer `l` a colour in the set in use; the set's own colour is no change.
    fn recolor(&mut self, l: Layer, copper: usize, color: Color32) {
        let name = view::layer_name(l, copper);
        if color == self.board_colors.palette().layer(l, copper) {
            self.changed_mut().remove(&name);
        } else {
            self.changed_mut().insert(name, u32::from_be_bytes([0, color.r(), color.g(), color.b()]));
        }
    }
}

/// Where the changes made in `set` are saved. The Classic set has the key from before there were sets.
fn key(set: ColorSet) -> String {
    if set == ColorSet::Classic { "layer_colors".into() } else { format!("layer_colors_{}", set.id()) }
}

pub(super) fn read(v: &Value) -> [Changed; 4] {
    ColorSet::ALL.map(|set| v[key(set)].as_object().map(changed).unwrap_or_default())
}

/// One set's saved colours, by the shown name of the layer. One saved under a layer's older name
/// counts unless there is one under today's.
fn changed(saved: &Map<String, Value>) -> Changed {
    let mut out = Changed::new();
    for (name, c) in saved {
        let Some(c) = c.as_str().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()) else { continue };
        let now = coppercraft_model::layer_name::shown(name);
        if now == name {
            out.insert(name.clone(), c);
        } else {
            out.entry(now.to_string()).or_insert(c);
        }
    }
    out
}

pub(super) fn write(p: &Prefs, out: &mut Value) {
    out["board_colors"] = json!(p.board_colors.id());
    for (set, changed) in ColorSet::ALL.into_iter().zip(&p.layer_colors) {
        if set == ColorSet::Classic || !changed.is_empty() {
            out[key(set)] = changed.iter().map(|(k, c)| (k.clone(), json!(format!("#{c:06X}")))).collect::<Map<_, _>>().into();
        }
    }
}

impl Shell {
    pub(super) fn colors_page(&mut self, ui: &mut egui::Ui, p: &mut Prefs) {
        let t = solidcraft_theme::Tokens::get();
        ui.label(RichText::new("Layer Colors").size(t.font_heading).strong());
        ui.label(RichText::new("The colors a board is drawn in. They change the screen only, not exports or the 3D view.").color(t.form_dim));
        ui.add_space(6.0);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let width = ((ui.available_width() - 3.0 * gap) / 4.0).floor();
            for set in ColorSet::ALL {
                if set_card(ui, width, set, p.board_colors == set) {
                    p.board_colors = set;
                }
            }
        });
        ui.add_space(6.0);
        prop_rows::note(ui, "Click a swatch to change one layer. Each set keeps its own changes.");
        ui.add_space(4.0);
        // The open board's layers, else a 4-layer board's, so the mid layers are there to set.
        let copper = self.board_index().and_then(|i| self.session.project.boards.get(i)).map_or(4, |b| b.stack.copper_count()).max(2);
        let mut layers: Vec<Layer> = self.layers.iter().map(|l| l.id).collect();
        if self.board_index().is_none() {
            layers = (0..copper as u8).map(Layer::Copper).chain(layers.into_iter().filter(|l| !matches!(l, Layer::Copper(_)))).collect();
        }
        if ui.add_enabled_ui(!p.changed().is_empty(), |ui| prop_rows::button(ui, "Reset All", prop_rows::text_size(ui))).inner.on_hover_text("Every layer back to the set's own color").clicked() {
            p.changed_mut().clear();
        }
        prop_rows::section(ui, |ui| {
            egui::ScrollArea::vertical().max_height(ui.available_height() - 8.0).auto_shrink([false, false]).show(ui, |ui| {
                for l in layers {
                    let name = view::layer_name(l, copper);
                    let changed = p.changed().get(&name).copied();
                    let mut c = changed.map_or_else(|| p.board_colors.palette().layer(l, copper), view::rgb);
                    ui.horizontal(|ui| {
                        // Wider than a panel's labels: "Mechanical 16" and "Bottom Silkscreen" in full.
                        let label = egui::Label::new(prop_rows::dim(&name, prop_rows::text_size(ui))).halign(egui::Align::Min).truncate();
                        ui.allocate_ui_with_layout(vec2(150.0, prop_rows::CONTROL), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_min_width(150.0);
                            ui.add(label);
                        });
                        if ui.color_edit_button_srgba(&mut c).changed() {
                            p.recolor(l, copper, c);
                        }
                        if changed.is_none() {
                            ui.label(prop_rows::dim("default", prop_rows::note_size(ui)));
                        } else if prop_rows::link(ui, "Reset") {
                            p.changed_mut().remove(&name);
                        }
                    });
                }
            });
        });
    }
}

/// A set to pick: a small piece of board in its colors over its name. True when clicked.
fn set_card(ui: &mut egui::Ui, width: f32, set: ColorSet, selected: bool) -> bool {
    let t = solidcraft_theme::Tokens::get();
    let (rect, r) = ui.allocate_exact_size(vec2(width, 86.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, set.title()));
    let (fill, edge) = if selected { (t.accent_soft, t.accent) } else { (t.control_fill, t.control_border) };
    let painter = ui.painter();
    painter.rect(rect, 8.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    sample(painter, Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(width - 16.0, 50.0)), set);
    painter.text(pos2(rect.center().x, rect.bottom() - 14.0), Align2::CENTER_CENTER, set.title(), FontId::proportional(prop_rows::note_size(ui)), t.text);
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A board's edge, a track on each side, a pad with its hole and a line of silkscreen.
fn sample(p: &egui::Painter, r: Rect, set: ColorSet) {
    let of = set.palette();
    let layer = |l| of.layer(l, 2);
    let p = p.with_clip_rect(r);
    p.rect_filled(r, 4.0, of.workspace());
    let board = r.shrink(4.0);
    p.rect(board, 3.0, of.board(), Stroke::new(1.0, of.edge()), StrokeKind::Inside);
    let at = |x: f32, y: f32| pos2(board.left() + x * board.width(), board.top() + y * board.height());
    let track = |points: [egui::Pos2; 3], l| p.line(points.to_vec(), Stroke::new(3.5, layer(l)));
    track([at(0.1, 0.8), at(0.35, 0.8), at(0.55, 0.45)], Layer::Copper(1));
    track([at(0.1, 0.45), at(0.4, 0.45), at(0.7, 0.75)], Layer::Copper(0));
    p.rect_filled(Rect::from_center_size(at(0.75, 0.75), vec2(12.0, 9.0)), 2.0, layer(Layer::Copper(0)));
    p.circle_filled(at(0.78, 0.35), 6.0, of.metal());
    p.circle_filled(at(0.78, 0.35), 2.5, of.hole());
    p.line_segment([at(0.12, 0.2), at(0.55, 0.2)], Stroke::new(2.0, layer(Layer::TopOverlay)));
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color32 = Color32::from_rgb(0x12, 0x34, 0x56);

    /// Colours changed by hand stay with their set: another set is drawn as it is, and going back
    /// brings them back. Both are there after a restart.
    #[test]
    fn colours_changed_by_hand_survive_going_to_another_set_and_back() {
        install_user_colors();
        let top = || view::layer_color(Layer::Copper(0), 4);
        let own = ColorSet::ALL.map(|s| s.palette().layer(Layer::Copper(0), 4));
        assert_eq!((board_colors(), top()), (ColorSet::Classic, own[0]));
        set_layer_color(Layer::Copper(0), 4, RED).unwrap();
        assert_eq!(top(), RED);
        for set in &ColorSet::ALL[1..] {
            set_board_colors(*set).unwrap();
            assert_eq!(top(), own[*set as usize], "{}", set.title());
        }
        set_layer_color(Layer::Copper(0), 4, Color32::WHITE).unwrap();
        set_board_colors(ColorSet::Classic).unwrap();
        assert_eq!(top(), RED);
        let back = super::super::from_json(&super::super::to_json(&get()));
        assert!(back == get());
        set_board_colors(ColorSet::Daylight).unwrap();
        assert_eq!(top(), Color32::WHITE);
        // The set's own colour picked again is no change.
        set_layer_color(Layer::Copper(0), 4, own[3]).unwrap();
        assert!(get().changed().is_empty());
    }

    /// Preferences written before there were sets, or by a later version, open in the Classic set.
    #[test]
    fn everyone_starts_with_the_classic_set() {
        assert_eq!(board_colors(), ColorSet::Classic, "it is what everyone starts with");
        let old = super::super::from_json(&json!({"layer_colors": {"Top Layer": "#123456"}}));
        assert_eq!((old.board_colors, old.changed().get("Top Layer")), (ColorSet::Classic, Some(&0x123456)));
        assert_eq!(super::super::from_json(&json!({"board_colors": "sunset"})).board_colors, ColorSet::Classic);
    }

    /// Silkscreen colours saved under the layers' older names; one under today's name counts first.
    #[test]
    fn colours_saved_with_the_old_layer_names_are_kept() {
        let p = super::super::from_json(&json!({"layer_colors": {"Top Overlay": "#112233", "Bottom Overlay": "#445566", "Bottom Silkscreen": "#778899"}}));
        assert_eq!(p.changed(), &Changed::from([("Top Silkscreen".to_string(), 0x112233), ("Bottom Silkscreen".to_string(), 0x778899)]));
    }

    /// Open boards do not wait to be drawn afresh: the next frame has the colours in use now.
    #[test]
    fn an_open_board_takes_a_new_set_at_once() {
        let daylight = ColorSet::Daylight.palette();
        let mut layers = vec![Layer::Copper(0), Layer::Copper(1), Layer::TopOverlay]
            .into_iter()
            .map(|id| super::super::super::Layer { name: "", id, color: daylight.layer(id, 2), visible: true })
            .collect::<Vec<_>>();
        super::super::super::recolor_layers(&egui::Context::default(), &mut layers, 2);
        assert!(layers.iter().all(|l| l.color == ColorSet::Classic.palette().layer(l.id, 2)));
    }
}
