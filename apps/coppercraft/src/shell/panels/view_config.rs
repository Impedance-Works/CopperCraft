//! Layers and Display as in Altium: a Layers & Colors tab (layer sets, layers by group with an eye
//! and a colour each, system colours) and a View Options tab (single layer mode, object visibility
//! and transparency, net names). On a schematic, what the sheet shows.

use super::SINGLE_MODES;
use super::params::eye;
use crate::shell::eco::view::bold;
use crate::shell::layer_tabs::short;
use crate::shell::panel_parts::{CONTROL, empty, field, fold, section};
use crate::shell::panel_rows::{NOTE, ROW, TEXT, line_text};
use crate::shell::prop_rows::{dropdown_in, segmented_in, toggle_in};
use crate::shell::soon::field_row;
use crate::shell::{DocKind, Shell, prefs};
use crate::view;
use coppercraft_model::pcb;
use egui::{Align, Color32, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use solidcraft_theme::Tokens;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The layer groups, in Layers and Display's order.
pub(super) const LAYER_GROUPS: [&str; 4] = ["Both Sides", "Inner Layers", "Mechanical Layers", "Other Layers"];

/// The Both Sides rows: each kind's name.
const PAIR_NAMES: [&str; 4] = ["Copper", "Silkscreen", "Solder Mask", "Paste"];

/// What part of a Both Sides row its kind name takes; the two cells share the rest.
const PAIR_NAME: f32 = 0.4;

/// Where a Both Sides row of `width` starts its cells and how wide each is.
fn pair_cells(width: f32) -> (f32, f32) {
    let name = width * PAIR_NAME;
    (name, (width - name) / 2.0)
}

/// The board's bottom copper: its last copper layer, or none on a board with one copper layer.
fn bottom_copper(layers: &[pcb::Layer]) -> Option<pcb::Layer> {
    let (n, last) = layers.iter().filter_map(|&l| match l { pcb::Layer::Copper(n) => Some((n, l)), _ => None }).max_by_key(|&(n, _)| n)?;
    (n > 0).then_some(last)
}

/// Which Both Sides row a layer is on (an index into [`PAIR_NAMES`]) and whether it is the bottom
/// side, with `bottom` the board's bottom copper.
fn outer(l: pcb::Layer, bottom: Option<pcb::Layer>) -> Option<(usize, bool)> {
    use pcb::Layer::*;
    match l {
        Copper(0) => Some((0, false)),
        Copper(_) if Some(l) == bottom => Some((0, true)),
        TopOverlay => Some((1, false)),
        BottomOverlay => Some((1, true)),
        TopSolder => Some((2, false)),
        BottomSolder => Some((2, true)),
        TopPaste => Some((3, false)),
        BottomPaste => Some((3, true)),
        _ => None,
    }
}

/// The slot of layer `l` in [`LAYER_GROUPS`], with `bottom` the board's bottom copper.
pub(super) fn layer_group(l: pcb::Layer, bottom: Option<pcb::Layer>) -> usize {
    use pcb::Layer::*;
    if outer(l, bottom).is_some() {
        0
    } else if matches!(l, Copper(_) | Plane(_)) {
        1
    } else if matches!(l, Mechanical(_)) {
        2
    } else {
        3
    }
}

/// One row of Both Sides: its kind in [`PAIR_NAMES`] and the top and bottom layer indices in the
/// panel's layer list.
struct PairRow {
    kind: usize,
    top: Option<usize>,
    bottom: Option<usize>,
}

/// What Layers and Display lists, as indices into its layer list.
#[derive(Default)]
struct Grouping {
    pairs: Vec<PairRow>,
    inner: Vec<usize>,
    mechanical: Vec<usize>,
    other: Vec<usize>,
}

/// The layers Layers and Display lists, keeping only those `listed` allows.
fn group_layers(ids: &[pcb::Layer], listed: impl Fn(usize, pcb::Layer) -> bool) -> Grouping {
    let bottom = bottom_copper(ids);
    let mut pairs: [[Option<usize>; 2]; PAIR_NAMES.len()] = [[None; 2]; PAIR_NAMES.len()];
    let mut out = Grouping::default();
    for (i, &id) in ids.iter().enumerate() {
        if !listed(i, id) {
            continue;
        }
        if let Some((kind, is_bottom)) = outer(id, bottom) {
            pairs[kind][is_bottom as usize] = Some(i);
            continue;
        }
        match layer_group(id, bottom) {
            1 => out.inner.push(i),
            2 => out.mechanical.push(i),
            _ => out.other.push(i),
        }
    }
    out.pairs = (0..PAIR_NAMES.len()).filter_map(|kind| {
        let [top, bottom] = pairs[kind];
        (top.is_some() || bottom.is_some()).then_some(PairRow { kind, top, bottom })
    }).collect();
    out
}

/// Altium's built-in layer sets.
const LAYER_SETS: [&str; 5] = ["All Layers", "Signal Layers", "Plane Layers", "Non-Signal Layers", "Mechanical Layers"];

/// Whether layer set `set` (by [`LAYER_SETS`]) shows layer `l`. Copper sets keep the
/// multi-layer pads and vias.
pub(super) fn in_set(set: usize, l: pcb::Layer) -> bool {
    use pcb::Layer::*;
    match set {
        0 => true,
        1 => matches!(l, Copper(_) | MultiLayer),
        2 => matches!(l, Plane(_) | MultiLayer),
        3 => !matches!(l, Copper(_) | Plane(_)),
        _ => matches!(l, Mechanical(_)),
    }
}

/// One row of controls, each centred on the height of a list row.
fn line<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(Align::Center)));
    child.spacing_mut().item_spacing.x = 6.0;
    add(&mut child)
}

/// A layer's colour, small as in the layer tabs; a click opens the picker.
fn colour(ui: &mut Ui, now: &mut Color32) {
    let (r, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Layer color"));
    let t = Tokens::get();
    ui.painter().rect(r.shrink(1.0), 2.0, *now, Stroke::new(1.0, if resp.hovered() || resp.has_focus() { t.accent } else { t.control_border }), StrokeKind::Outside);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Change the color");
    egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        egui::color_picker::color_picker_color32(ui, now, egui::color_picker::Alpha::Opaque);
    });
}

fn switches(ui: &mut Ui, flags: &[(&AtomicBool, &str, &str)]) {
    for (flag, label, tip) in flags {
        if let Some(on) = toggle_in(ui, ROW, label, tip, flag.load(Relaxed)) {
            flag.store(on, Relaxed);
        }
    }
}

/// One of a few choices in a menu; gives the one picked.
fn choice(ui: &mut Ui, width: f32, now: Option<usize>, names: &[&str]) -> Option<usize> {
    let mut pick = None;
    dropdown_in(ui, vec2(width, CONTROL), now.map_or("Custom", |i| names[i]), |ui| {
        for (i, name) in names.iter().enumerate() {
            if ui.selectable_label(now == Some(i), *name).clicked() {
                pick = Some(i);
                ui.close();
            }
        }
    });
    pick
}

impl Shell {
    pub(super) fn pn_view_config(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        if self.kind() == DocKind::Schematic {
            return self.vc_sheet(ui);
        }
        if self.kind() != DocKind::Pcb {
            return empty(ui, "", "Open a schematic or PCB document", |_| {});
        }
        let tabs = [(0, "Layers & Colors", "Which layers show, and in what color"), (1, "View Options", "Single layer mode, objects and net names")];
        if let Some(tab) = segmented_in(ui, vec2(ui.available_width(), CONTROL), self.pn.show.tab, &tabs) {
            self.pn.show.tab = tab;
        }
        ui.add_space(4.0);
        if self.pn.show.tab == 1 { self.vc_options(ui) } else { self.vc_layers(ui) }
    }

    /// On a schematic: show or hide what is on the sheet.
    fn vc_sheet(&mut self, ui: &mut Ui) {
        section(ui, "View Options", None, None);
        if let Some(grid) = toggle_in(ui, ROW, "Visible Grid", "The sheet's grid", prefs::sheet_grid_visible())
            && let Err(e) = prefs::set_sheet_grid_visible(grid)
        {
            self.messages.push(e);
        }
        switches(ui, &[
            (&view::SHOW_PIN_NUMBERS, "Pin Numbers", "The number beside each pin"),
            (&view::SHOW_PIN_NAMES, "Pin Names", "The name inside the part body"),
            (&view::SHOW_HIDDEN_PINS, "Hidden Pins", "Pins a part normally does not draw, such as some power pins"),
            (&view::SHOW_PARAMETERS, "Parameters", "The parameters written beside parts and directives (designators and comments stay)"),
            (&view::SHOW_HIDDEN_FIELDS, "Hidden Parameters", "Every parameter of each part, under it"),
            (&view::SHOW_NO_ERC, "No ERC Markers", "The crosses that silence the electrical rules check"),
            (&view::SHOW_DIRECTIVES, "Directives", "Parameter sets, blankets and compile masks"),
            (&view::SHOW_COMPILE_MASKS, "Compile Masks", "The boxes that keep part of a sheet out of the netlist, with Directives on"),
            (&view::SHOW_DIFF_PAIRS, "Differential Pairs", "The marks that make two nets a differential pair, with Directives on"),
            (&view::SHOW_NET_COLORS, "Net Colors", "Color each net's wires"),
        ]);
        ui.weak("This changes the screen only, not exports or checks.");
    }

    fn vc_layers(&mut self, ui: &mut Ui) {
        let sets = view::ColorSet::ALL;
        let now = sets.iter().position(|s| *s == prefs::board_colors());
        if let Some(i) = field(ui, "Board Colors", "The colors boards are drawn in, on this computer only", |ui, width| choice(ui, width, now, &sets.map(view::ColorSet::title)))
            && let Err(e) = prefs::set_board_colors(sets[i])
        {
            self.messages.push(e);
        }
        let current = (0..LAYER_SETS.len()).find(|&i| self.layers.iter().all(|l| l.visible == in_set(i, l.id)));
        if let Some(i) = field(ui, "Layer Sets", "Show the layers of one kind", |ui, width| choice(ui, width, current, &LAYER_SETS)) {
            self.layers.iter_mut().for_each(|l| l.visible = in_set(i, l.id));
        }
        if let Some(on) = toggle_in(ui, ROW, "Used layers only", "List only the layers that have objects on them, and the current layer", self.pn.show.used_only) {
            self.pn.show.used_only = on;
        }
        let active = self.active_layer;
        let used = self.pn.show.used_only.then(|| self.board_cache.used_layers());
        let listed = |i: usize, id| i == active || id == pcb::Layer::MultiLayer || used.as_ref().is_none_or(|u| u.contains(&id));
        let ids: Vec<pcb::Layer> = self.layers.iter().map(|l| l.id).collect();
        let groups = group_layers(&ids, listed);
        let copper = self.board_index().and_then(|i| self.session.project.boards.get(i)).map_or_else(|| self.layers.iter().filter(|l| matches!(l.id, pcb::Layer::Copper(_))).count(), |b| b.stack.copper_count());
        let mut make_current = None;
        if !groups.pairs.is_empty() {
            let top: Vec<usize> = groups.pairs.iter().filter_map(|p| p.top).collect();
            let bottom: Vec<usize> = groups.pairs.iter().filter_map(|p| p.bottom).collect();
            let (top_on, bottom_on) = (top.iter().all(|&i| self.layers[i].visible), bottom.iter().all(|&i| self.layers[i].visible));
            let room = pair_head_room(ui, groups.pairs.len());
            let (mut head_turn, mut body_turn) = ([false; 2], [false; 2]);
            let pairs = &groups.pairs;
            fold(ui, ("vc_group", 0), LAYER_GROUPS[0], Some(pairs.len()), true, |ui| {
                if room {
                    head_turn = pair_headings(ui, ui.max_rect(), top_on, bottom_on);
                }
            }, |ui| {
                if !room {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                    body_turn = pair_headings(ui, r, top_on, bottom_on);
                }
                for p in pairs {
                    if let Some(i) = pair_row(ui, PAIR_NAMES[p.kind], p.top, p.bottom, &mut self.layers, active, copper) {
                        make_current = Some(i);
                    }
                }
            });
            if head_turn[0] || body_turn[0] {
                top.iter().for_each(|&i| self.layers[i].visible = !top_on);
            }
            if head_turn[1] || body_turn[1] {
                bottom.iter().for_each(|&i| self.layers[i].visible = !bottom_on);
            }
        }
        for (g, rows) in [(1, &groups.inner), (2, &groups.mechanical), (3, &groups.other)] {
            if rows.is_empty() {
                continue;
            }
            let all_on = rows.iter().all(|&i| self.layers[i].visible);
            let mut turn = false;
            fold(ui, ("vc_group", g), LAYER_GROUPS[g], Some(rows.len()), true, |ui| turn = eye(ui, all_on, "Show or hide every layer in the group"), |ui| {
                for &i in rows {
                    if layer_row(ui, &mut self.layers[i], i == active) {
                        make_current = Some(i);
                    }
                }
            });
            if turn {
                rows.iter().for_each(|&i| self.layers[i].visible = !all_on);
            }
        }
        // A colour picked here is kept, in the colour set in use.
        for l in &self.layers {
            if l.color != view::layer_color(l.id, copper)
                && let Err(e) = prefs::set_layer_color(l.id, copper, l.color)
            {
                self.messages.push(e);
                break;
            }
        }
        if let Some(i) = make_current {
            self.active_layer = i;
        }
        if crate::shell::soon::shown() {
            section(ui, "System Colors", None, None);
        }
        ["Connection Lines", "Selections", "Default Grid Color", "Board Line Color", "Board Area Color", "Workspace Color"].iter().for_each(|name| field_row(ui, name));
    }

    fn vc_options(&mut self, ui: &mut Ui) {
        let s = &mut self.pn.show;
        section(ui, "General Settings", None, None);
        if let Some(i) = field(ui, "Single Layer Mode", "Shift+S goes to the next mode", |ui, width| choice(ui, width, Some(s.single_mode()), &SINGLE_MODES)) {
            s.set_single_mode(i);
        }
        if let Some(on) = toggle_in(ui, ROW, &format!("Dim inactive layers ({:.0}%)", super::DIM * 100.0), "Draw every other copper, mask and paste layer faintly so the current one stands out", s.dim) {
            s.dim = on;
        }
        section(ui, "Object Visibility", None, None);
        for (i, name) in view::OBJECT_KINDS.iter().enumerate() {
            object_row(ui, &mut s.kinds[i], name, Some(i));
        }
        object_row(ui, &mut s.rats, "Connection Lines", None);
        let mut bodies = view::SHOW_BODIES.load(Relaxed);
        object_row(ui, &mut bodies, "3D Bodies", None);
        view::SHOW_BODIES.store(bodies, Relaxed);
        ["Rooms", "Coordinates", "Points"].iter().for_each(|name| field_row(ui, name));
        section(ui, "Additional Options", None, None);
        switches(ui, &[
            (&view::SHOW_PAD_NETS, "Show Pad Nets", "The net on each pad"),
            (&view::SHOW_PAD_NUMBERS, "Show Pad Numbers", "The number on each pad"),
            (&view::SHOW_VIA_NETS, "Show Via Nets", "The net on each via"),
            (&view::SHOW_TRACK_NETS, "Net Names on Tracks", "The net along each track"),
            (&view::SHOW_SPECIAL, "Special Strings", "Text such as .Layer_Name as what it stands for"),
        ]);
        ["Test Point Markers", "Status Info"].iter().for_each(|name| field_row(ui, name));
    }
}

/// A layer's eye, colour and label in `rect`, lit when it is current. `lead` is space at the left;
/// true when the label was clicked, to make the layer current.
fn layer_control(ui: &mut Ui, rect: Rect, l: &mut crate::shell::Layer, current: bool, lead: f32, label: &str, tip: &str) -> bool {
    let t = Tokens::get();
    let resp = ui.interact(rect, ui.scope_id().with(("layer", l.id)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, current, l.name));
    if current || resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, 0.0, if current { t.accent_soft } else { t.hover });
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(Align::Center)));
    child.spacing_mut().item_spacing.x = 6.0;
    child.add_space(lead);
    if eye(&mut child, l.visible, "Show or hide the layer") {
        l.visible = !l.visible;
    }
    colour(&mut child, &mut l.color);
    let font = if current { bold(&child, TEXT) } else { FontId::proportional(TEXT) };
    line_text(&child, child.available_rect_before_wrap(), Align::Min, label, font, t.form_ink);
    resp.on_hover_text(tip).clicked()
}

/// An eye, the colour and the name of a layer. True when the name was clicked, to make it current.
fn layer_row(ui: &mut Ui, l: &mut crate::shell::Layer, current: bool) -> bool {
    line(ui, |ui| {
        let (rect, name) = (ui.max_rect(), l.name);
        layer_control(ui, rect, l, current, 14.0, name, "Make current")
    })
}

/// One Both Sides row: its kind name, then its top and bottom cells. The layer index to make current
/// when a cell was clicked.
fn pair_row(ui: &mut Ui, kind: &str, top: Option<usize>, bottom: Option<usize>, layers: &mut [crate::shell::Layer], active: usize, copper: usize) -> Option<usize> {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let (name_w, cell_w) = pair_cells(row.width());
    let strong = top.is_some_and(|i| i == active) || bottom.is_some_and(|i| i == active);
    let font = if strong { bold(ui, TEXT) } else { FontId::proportional(TEXT) };
    line_text(ui, Rect::from_min_max(row.min, pos2(row.left() + name_w, row.bottom())), Align::Min, kind, font, Tokens::get().form_ink);
    let mut picked = None;
    for (side, i) in [top, bottom].into_iter().enumerate() {
        let Some(i) = i else { continue };
        let x = row.left() + name_w + side as f32 * cell_w;
        let rect = Rect::from_min_max(pos2(x, row.top()), pos2(x + cell_w, row.bottom()));
        let l = &mut layers[i];
        let label = short(l.id, l.name, copper);
        let tip = format!("{}: make current", l.name);
        if layer_control(ui, rect, l, i == active, 0.0, &label, &tip) {
            picked = Some(i);
        }
    }
    picked
}

/// The Both Sides column headings in `row`: an eye and "Top" over the top cells and an eye and
/// "Bottom" over the bottom ones. The results say whether each eye was clicked.
fn pair_headings(ui: &mut Ui, row: Rect, top_on: bool, bottom_on: bool) -> [bool; 2] {
    let (name_w, cell_w) = pair_cells(row.width());
    let mut clicked = [false; 2];
    for (side, (label, on, tip)) in [("Top", top_on, "Show or hide every top layer"), ("Bottom", bottom_on, "Show or hide every bottom layer")].into_iter().enumerate() {
        let x = row.left() + name_w + side as f32 * cell_w;
        let r = Rect::from_min_max(pos2(x, row.top()), pos2(x + cell_w, row.bottom()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(Align::Center)));
        child.spacing_mut().item_spacing.x = 4.0;
        clicked[side] = eye(&mut child, on, tip);
        line_text(&child, child.available_rect_before_wrap(), Align::Min, label, FontId::proportional(TEXT), Tokens::get().form_dim);
    }
    clicked
}

/// Whether the Both Sides fold header has room for its title, count and the column headings.
fn pair_head_room(ui: &Ui, rows: usize) -> bool {
    let t = Tokens::get();
    let wide = |text: String, font: FontId| ui.painter().layout_no_wrap(text, font, t.form_dim).size().x;
    let left = 14.0 + wide("Both Sides".into(), bold(ui, TEXT)) + 6.0 + wide(rows.to_string(), FontId::proportional(NOTE));
    left + 4.0 <= pair_cells(ui.available_width()).0
}

/// An eye, a kind of object, then its transparency over the rest of the width.
fn object_row(ui: &mut Ui, on: &mut bool, name: &str, slot: Option<usize>) {
    line(ui, |ui| {
        if eye(ui, *on, "Show or hide them") {
            *on = !*on;
        }
        let (r, _) = ui.allocate_exact_size(vec2(if slot.is_some() { 84.0 } else { ui.available_width() }, ROW), Sense::hover());
        line_text(ui, r, Align::Min, name, FontId::proportional(TEXT), Tokens::get().form_ink);
        let Some(i) = slot else { return };
        ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(40.0);
        ui.spacing_mut().interact_size.y = ROW - 2.0;
        ui.style_mut().override_font_id = Some(FontId::proportional(TEXT));
        let mut v = view::OPACITY[i].load(Relaxed);
        if ui.add(egui::Slider::new(&mut v, 0..=100).suffix("%")).on_hover_text("Transparency: how strongly they are drawn").changed() {
            view::OPACITY[i].store(v, Relaxed);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{LAYER_GROUPS, PAIR_NAMES, bottom_copper, group_layers, in_set, layer_group, outer};
    use coppercraft_model::pcb::Layer::*;

    /// Every layer sits in one of Layers and Display's groups, and the layer sets pick the
    /// layers Altium's do.
    #[test]
    fn layers_group_and_sets_choose_like_altium() {
        let layers = crate::shell::default_layers();
        let ids: Vec<_> = layers.iter().map(|l| l.id).collect();
        let bottom = bottom_copper(&ids);
        assert!(layers.iter().all(|l| layer_group(l.id, bottom) < LAYER_GROUPS.len()));
        assert_eq!(LAYER_GROUPS[layer_group(Copper(1), Some(Copper(3)))], "Inner Layers");
        assert_eq!(LAYER_GROUPS[layer_group(Plane(1), Some(Copper(3)))], "Inner Layers");
        assert_eq!(LAYER_GROUPS[layer_group(BottomOverlay, bottom)], "Both Sides");
        assert_eq!(LAYER_GROUPS[layer_group(TopSolder, bottom)], "Both Sides");
        assert_eq!(LAYER_GROUPS[layer_group(Mechanical(1), bottom)], "Mechanical Layers");
        assert_eq!(LAYER_GROUPS[layer_group(KeepOut, bottom)], "Other Layers");
        assert!(layers.iter().all(|l| in_set(0, l.id)));
        assert!(in_set(1, Copper(0)) && in_set(1, MultiLayer) && !in_set(1, TopOverlay));
        assert!(in_set(3, TopOverlay) && !in_set(3, Copper(1)));
        assert!(in_set(4, Mechanical(1)) && !in_set(4, KeepOut));
    }

    #[test]
    fn outer_layers_pair_on_both_sides_for_two_and_four_layer_boards() {
        for (ids, bottom) in [(vec![Copper(0), Copper(1)], Copper(1)), (vec![Copper(0), Copper(1), Copper(2), Copper(3)], Copper(3))] {
            assert_eq!(bottom_copper(&ids), Some(bottom));
            let paired = [
                (Copper(0), "Copper", false),
                (bottom, "Copper", true),
                (TopOverlay, "Silkscreen", false),
                (BottomOverlay, "Silkscreen", true),
                (TopSolder, "Solder Mask", false),
                (BottomSolder, "Solder Mask", true),
                (TopPaste, "Paste", false),
                (BottomPaste, "Paste", true),
            ];
            for (l, name, is_bottom) in paired {
                let (kind, side) = outer(l, Some(bottom)).unwrap_or_else(|| panic!("{l:?} is not paired"));
                assert_eq!((PAIR_NAMES[kind], side), (name, is_bottom), "{l:?}");
            }
            assert_eq!(outer(Mechanical(1), Some(bottom)), None);
        }
        assert_eq!(outer(Copper(1), Some(Copper(3))), None);
        assert_eq!(bottom_copper(&[Copper(0)]), None);
        assert_eq!(outer(Copper(0), None), Some((0, false)));
    }

    #[test]
    fn inner_copper_and_planes_are_inner_layers_in_stack_order() {
        let ids = [Copper(0), Plane(0), Copper(1), Plane(1), Copper(2), Copper(3)];
        let g = group_layers(&ids, |_, _| true);
        assert_eq!(g.inner, [1, 2, 3, 4]);
        assert_eq!(g.pairs.iter().filter_map(|p| p.top).collect::<Vec<_>>(), [0]);
        assert_eq!(g.pairs.iter().filter_map(|p| p.bottom).collect::<Vec<_>>(), [5]);
        assert!(g.mechanical.is_empty() && g.other.is_empty());
        let four = [Copper(0), Copper(1), Copper(2), Copper(3)];
        assert_eq!(group_layers(&four, |_, _| true).inner, [1, 2]);
    }

    #[test]
    fn every_default_layer_is_grouped_once() {
        let ids: Vec<_> = crate::shell::default_layers().iter().map(|l| l.id).collect();
        let g = group_layers(&ids, |_, _| true);
        assert_eq!(g.pairs.iter().map(|p| PAIR_NAMES[p.kind]).collect::<Vec<_>>(), ["Copper", "Silkscreen", "Solder Mask", "Paste"]);
        let mut seen: Vec<usize> = g.pairs.iter().flat_map(|p| [p.top, p.bottom]).flatten().collect();
        seen.extend_from_slice(&g.inner);
        seen.extend_from_slice(&g.mechanical);
        seen.extend_from_slice(&g.other);
        seen.sort_unstable();
        assert_eq!(seen, (0..ids.len()).collect::<Vec<_>>());
    }

    #[test]
    fn used_only_leaves_the_other_side_of_a_pair_empty() {
        let ids: Vec<_> = crate::shell::default_layers().iter().map(|l| l.id).collect();
        let top = group_layers(&ids, |_, id| id == Copper(0));
        assert_eq!(top.pairs.len(), 1);
        assert_eq!((top.pairs[0].kind, top.pairs[0].top, top.pairs[0].bottom), (0, Some(0), None));
        assert!(top.inner.is_empty() && top.mechanical.is_empty() && top.other.is_empty());
        let bottom = group_layers(&ids, |_, id| id == Copper(1));
        assert_eq!((bottom.pairs[0].top, bottom.pairs[0].bottom), (None, Some(1)));
    }

    #[test]
    fn the_layers_tab_draws_at_narrow_and_wide_widths() {
        use crate::shell::{DocKind, Shell, popout::fake};
        for width in [260.0, 400.0] {
            let ctx = fake::context();
            let mut s = Shell::new(&ctx, None);
            s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
            fake::pass(&ctx, vec![], |ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(width, 800.0), egui::Sense::hover());
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
                s.pn_view_config(&mut child);
            });
        }
    }
}
