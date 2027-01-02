//! The rows a running tool's Properties are made of, on top of [`rows`]: text, lengths in the
//! board's unit, colors with a swatch, and the layer the tool draws on. A tool's panel is
//! [`panel`] with one `rows::section` per group; route_props.rs is the fullest example.

use super::prop_rows as rows;
use super::panels::{len_text, with_unit};
use super::{Shell, tools};
use crate::view;
use coppercraft_model::{pcb, sch_look::parse_hex6};
use egui::{Color32, Id, Sense, Stroke, StrokeKind, Ui, vec2};
use solidcraft_theme::Tokens;

/// A tool's panel: its name, what to do next in dim words under it, then its sections.
pub(super) fn panel(ui: &mut Ui, title: &str, next: &str, sections: impl FnOnce(&mut Ui)) {
    rows::body(ui, |ui| {
        rows::header(ui, title, "", None);
        if !next.is_empty() {
            let stop = if next.ends_with(['.', '!', '?']) { "" } else { "." };
            rows::note(ui, &format!("{next}{stop}"));
            ui.add_space(12.0);
        }
        sections(ui);
    });
}

/// An editable drop-down of `choices`; `open` opens the list on this frame. The new text, once it changes.
pub(super) fn combo(ui: &mut Ui, label: &str, tip: &str, value: &str, hint: &str, choices: &[&str], open: bool) -> Option<String> {
    rows::row(ui, label, tip, |ui| rows::combo_open(ui, ("tool-combo", label), ui.available_width(), rows::Shown { value, hint, unit: "" }, choices, open))
}

/// A line of text the tool uses as it is typed. `focus` puts the keyboard in it. True when it changed.
pub(super) fn text(ui: &mut Ui, label: &str, tip: &str, value: &mut String, hint: &str, focus: bool) -> bool {
    rows::row(ui, label, tip, |ui| {
        let r = rows::entry(ui, vec2(ui.available_width(), rows::CONTROL), value, hint, false);
        if focus {
            r.request_focus();
        }
        r.changed()
    })
}

/// How a length box shows `value`: in the board's unit, or as typed when it is no length.
pub(super) fn shown_length(value: &str, mm: bool) -> String {
    tools::len(&with_unit(value, mm)).map_or_else(|| value.to_string(), |l| len_text(l, mm))
}

/// A length the tool uses as it is typed, shown in millimetres or mils. A bare number is in that
/// unit; the edge is red while the text is no length. `hint` is what an empty box means.
pub(super) fn length(ui: &mut Ui, label: &str, tip: &str, value: &mut String, hint: &str, mm: bool) -> bool {
    length_focus(ui, label, tip, value, hint, mm, false)
}

/// A [`length`] that takes the keyboard when `focus` is set.
pub(super) fn length_focus(ui: &mut Ui, label: &str, tip: &str, value: &mut String, hint: &str, mm: bool, focus: bool) -> bool {
    rows::row(ui, label, tip, |ui| {
        let id = rows::window_id(ui, Id::unique(("tool-length", label)));
        let shown = || shown_length(value, mm);
        let mut typed = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(shown);
        let wrong = !typed.trim().is_empty() && tools::len(&with_unit(&typed, mm)).is_none();
        let r = rows::entry(ui, vec2(ui.available_width(), rows::CONTROL), &mut typed, hint, wrong);
        if focus {
            r.request_focus();
        }
        if r.changed() {
            *value = with_unit(&typed, mm);
        }
        // What is being typed stays as it is until the box is left.
        let typing = r.has_focus();
        ui.data_mut(|d| {
            if typing {
                d.insert_temp(id, typed);
            } else {
                d.remove::<String>(id);
            }
        });
        r.changed()
    })
}

/// An angle in degrees counter-clockwise the tool uses, with a degree sign beside it. `hint` is
/// what an empty box means.
pub(super) fn angle(ui: &mut Ui, label: &str, tip: &str, value: &mut f64, hint: &str) -> bool {
    let shown = format!("{}", (*value * 1000.0).round() / 1000.0);
    let edited = rows::row(ui, label, tip, |ui| rows::field(ui, ("tool-angle", label), ui.available_width(), rows::Shown { value: &shown, hint, unit: "\u{b0}" }));
    let Some(a) = edited.as_deref().and_then(angle_value) else { return false };
    *value = a.rem_euclid(360.0);
    true
}

/// A typed angle in degrees, with or without its degree sign.
fn angle_value(t: &str) -> Option<f64> {
    t.trim().trim_end_matches('\u{b0}').trim_end_matches("deg").trim().parse::<f64>().ok().filter(|a| a.is_finite())
}

/// A [`length_focus`] that also takes two lengths as "x, y", each given the unit when bare.
pub(super) fn pair_focus(ui: &mut Ui, label: &str, tip: &str, value: &mut String, hint: &str, mm: bool, focus: bool) -> bool {
    rows::row(ui, label, tip, |ui| {
        let id = rows::window_id(ui, Id::unique(("tool-pair", label)));
        let shown = || {
            let (x, y) = super::pad_array::pair(value);
            match y {
                Some(y) => format!("{}, {}", shown_length(x, mm), shown_length(y, mm)),
                None => shown_length(x, mm),
            }
        };
        let mut typed = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(shown);
        let ok = |s: &str| {
            let (x, y) = super::pad_array::pair(s);
            let one = |t: &str| tools::len(&with_unit(t, mm)).is_some();
            one(x) && y.is_none_or(one)
        };
        let wrong = !typed.trim().is_empty() && !ok(&typed);
        let r = rows::entry(ui, vec2(ui.available_width(), rows::CONTROL), &mut typed, hint, wrong);
        if focus {
            r.request_focus();
        }
        if r.changed() {
            let (x, y) = super::pad_array::pair(&typed);
            *value = match y {
                Some(y) => format!("{}, {}", with_unit(x, mm), with_unit(y, mm)),
                None => with_unit(x, mm),
            };
        }
        let typing = r.has_focus();
        ui.data_mut(|d| {
            if typing {
                d.insert_temp(id, typed);
            } else {
                d.remove::<String>(id);
            }
        });
        r.changed()
    })
}

/// A color as #RRGGBB beside a swatch of it; empty is `default`, which the swatch then shows.
pub(super) fn color(ui: &mut Ui, label: &str, tip: &str, value: &mut String, default: Color32) -> bool {
    rows::row(ui, label, tip, |ui| {
        let wrong = color_swatch(ui, value, default);
        rows::entry(ui, vec2(ui.available_width(), rows::CONTROL), value, "Default", wrong).changed()
    })
}

/// The swatch of a color box: the color `value` names, or `default` while empty or not a color.
/// True when `value` is not empty and not a color.
pub(super) fn color_swatch(ui: &mut Ui, value: &str, default: Color32) -> bool {
    let set = parse_hex6(value);
    swatch(ui, set.map_or(default, view::rgb));
    set.is_none() && !value.trim().is_empty()
}

/// A small square of `color`.
pub(super) fn swatch(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    ui.painter().rect(rect, 3.0, color, Stroke::new(1.0, Tokens::get().text_dim), StrokeKind::Inside);
}

impl Shell {
    /// The layer the tool in hand draws on, which is the active layer: a list of the layers `keep`
    /// lets through, each beside its color.
    pub(super) fn tool_layer(&mut self, ui: &mut Ui, tip: &str, keep: impl Fn(pcb::Layer) -> bool) {
        let copper = self.copper_count();
        let layers: Vec<(usize, &'static str, Color32)> = self.layers.iter().enumerate().filter(|(_, l)| keep(l.id)).map(|(i, l)| (i, l.name, view::layer_color(l.id, copper))).collect();
        let now = layers.iter().find(|l| l.0 == self.active_layer).or(layers.first()).copied();
        rows::row(ui, "Layer", tip, |ui| {
            if let Some((_, _, color)) = now {
                swatch(ui, color);
            }
            rows::dropdown(ui, ui.available_width(), now.map_or("", |l| l.1), |ui| {
                for &(i, name, color) in &layers {
                    ui.horizontal(|ui| {
                        swatch(ui, color);
                        if ui.selectable_label(i == self.active_layer, name).clicked() {
                            self.active_layer = i;
                        }
                    });
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_number_is_in_the_boards_unit() {
        assert_eq!(with_unit(" 10 ", false), "10mil");
        assert_eq!(with_unit("0.25", true), "0.25mm");
        assert_eq!(with_unit("10mil", true), "10mil");
        assert_eq!(with_unit("", true), "");
    }

    #[test]
    fn a_length_shows_in_the_boards_unit_and_stays_as_it_was() {
        let mut value = "0.254mm".to_string();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0));
        let mut out = egui::Context::default().run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            assert!(!length(ui, "Width", "", &mut value, "", false));
        });
        out.textures_delta.clear();
        fn words(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| words(s, out)),
                _ => {}
            }
        }
        let mut shown = vec![];
        out.shapes.iter().for_each(|s| words(&s.shape, &mut shown));
        assert!(shown.iter().any(|w| w == "10mil"), "the box shows the length in mils: {shown:?}");
        assert!(!shown.iter().any(|w| w == "0.254mm"), "the box does not keep the old text: {shown:?}");
        assert_eq!(value, "0.254mm");
        assert_eq!(len_text(tools::len(&value).unwrap(), false), "10mil");
    }
}
