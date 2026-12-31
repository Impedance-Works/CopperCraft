//! The Object Class Explorer, and how layers look on the board.

use crate::shell::dialog::{Part, Popup, Size, button, take_enter};
use crate::shell::panel_parts::{CONTROL, section};
use crate::shell::Shell;
use crate::view;
use coppercraft_model::pcb;
use egui::{Ui, vec2};
use serde_json::{Value, json};

/// Net classes and their nets; clicking a net highlights it. Classes can be renamed and deleted
/// and nets added and removed, as engine commands in `ops`.
fn class_list(ui: &mut Ui, b: &pcb::Board, bi: usize, lit: Option<(usize, pcb::NetId)>, picked: &mut Option<pcb::NetId>, cells: &mut std::collections::HashMap<String, String>, ops: &mut Vec<(&'static str, Value)>) {
    let mut net = |ui: &mut Ui, name: &str| {
        let Some(id) = b.net(name) else {
            ui.weak(format!("{name} (not on the board)"));
            return false;
        };
        if ui.selectable_label(lit == Some((bi, id)), name).on_hover_text("Select, zoom to and highlight this net").clicked() {
            *picked = Some(id);
        }
        true
    };
    egui::CollapsingHeader::new(format!("All Nets ({})", b.nets.len())).show(ui, |ui| {
        for n in &b.nets {
            net(ui, &n.name);
        }
    });
    if b.classes.is_empty() {
        ui.weak("No net classes yet: name one above, then add its nets. Rules use them with InNetClass('Power').");
    }
    for c in &b.classes {
        egui::CollapsingHeader::new(format!("{} ({})", c.name, c.nets.len())).id_salt(("class", &c.name)).default_open(true).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.weak("Name");
                if let Some(t) = super::cell(ui, cells, format!("class:{}", c.name), &c.name, 110.0) {
                    ops.push(("pcb.class.set", json!({"board": bi, "name": c.name, "rename": t})));
                }
                let mut pick = None;
                egui::ComboBox::from_id_salt(("class_add", &c.name)).selected_text("Add net").width(110.0).show_ui(ui, |ui| {
                    for n in b.nets.iter().filter(|n| !c.nets.contains(&n.name)) {
                        if ui.selectable_label(false, &n.name).clicked() {
                            pick = Some(n.name.clone());
                        }
                    }
                });
                if let Some(n) = crate::shell::net_pick::button(ui, ("class_add", c.name.as_str())).filter(|n| !c.nets.contains(n)) {
                    pick = Some(n);
                }
                if let Some(n) = pick {
                    ops.push(("pcb.class.set", json!({"board": bi, "name": c.name, "add": [n]})));
                }
                if ui.small_button("Delete").on_hover_text("Delete this class; its nets stay").clicked() {
                    ops.push(("pcb.class.delete", json!({"board": bi, "name": c.name})));
                }
            });
            for n in &c.nets {
                ui.horizontal(|ui| {
                    net(ui, n);
                    if ui.small_button("x").on_hover_text("Take this net out of the class").clicked() {
                        ops.push(("pcb.class.set", json!({"board": bi, "name": c.name, "remove": [n]})));
                    }
                });
            }
        });
    }
}

impl Shell {
    /// Design > Classes: the Object Class Explorer window, while it is open.
    pub(in crate::shell) fn class_window(&mut self, ctx: &egui::Context) {
        if !self.pn.classes_open {
            return;
        }
        let mut close = false;
        let shown = Popup { id: "class_window", title: "Object Class Explorer", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                let kinds = ["Net Classes", "Differential Pair Classes", "Component Classes", "Design Channel Classes", "From-To Classes", "Layer Classes", "Pad Classes", "Polygon Classes", "Structure Classes"];
                // The model has net classes and differential pairs; the rest are listed as Soon, or not at all in a release.
                let built = 2;
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(200.0);
                        for (i, k) in kinds.iter().enumerate().take(if crate::shell::soon::shown() { kinds.len() } else { built }) {
                            let r = ui.add_enabled(i < built, egui::Button::selectable(self.pn.class_kind == i, *k).min_size(vec2(ui.available_width(), 0.0)));
                            if i >= built {
                                crate::shell::soon::pill(ui, r.rect.right() - 4.0, r.rect.center().y);
                            } else if r.clicked() {
                                self.pn.class_kind = i;
                            }
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| match self.pn.class_kind {
                        1 => self.pair_classes(ui),
                        _ => self.pn_classes(ui),
                    });
                });
            }
            Part::Buttons => {
                close = button(ui, "Close").clicked();
            }
            Part::Status => {}
        });
        self.pn.classes_open = !shown.close && !close;
    }

    /// The pairs of the Differential Pairs Editor, as the Object Class Explorer lists them.
    fn pair_classes(&mut self, ui: &mut Ui) {
        let Some(bi) = self.board_index() else {
            ui.weak("Open a PCB document");
            return;
        };
        let Some(b) = self.session.project.boards.get(bi) else { return };
        section(ui, "Differential Pair Classes", Some(b.pairs.len()), None);
        if b.pairs.is_empty() {
            ui.weak("No differential pairs yet. Define them in Design > Differential Pairs Editor.");
        }
        for p in &b.pairs {
            ui.label(format!("{}: {} / {}", p.name, p.positive, p.negative));
        }
    }

    /// Make, rename and delete net classes and move nets in and out of them.
    fn pn_classes(&mut self, ui: &mut Ui) {
        let Some(bi) = self.board_index() else {
            ui.weak("Open a PCB document");
            return;
        };
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let mut picked = None;
        let mut ops: Vec<(&'static str, Value)> = vec![];
        ui.horizontal(|ui| {
            section(ui, "Net Classes", Some(b.classes.len()), None);
            let r = crate::shell::prop_rows::entry(ui, egui::vec2(130.0, CONTROL), &mut self.pn.class_new, "New class name", false);
            let enter = take_enter(ui, &r);
            if (ui.button("Add Class").clicked() || enter) && !self.pn.class_new.trim().is_empty() {
                ops.push(("pcb.class.set", json!({"board": bi, "name": self.pn.class_new.trim()})));
                self.pn.class_new.clear();
            }
        });
        let hl_now = self.net_hl;
        let cells = &mut self.pn.cells;
        egui::ScrollArea::vertical().show(ui, |ui| class_list(ui, b, bi, hl_now, &mut picked, cells, &mut ops));
        self.engine_each(ops);
        if let Some(net) = picked {
            self.pcb_pick_net(bi, net);
        }
    }
}

/// The colour and visibility of each layer as the board is drawn: the current layer as set;
/// in single layer mode the others hidden, in grey by brightness or all in one grey; else faded
/// while dimming is on. Overlays, mechanical layers and multi-layer pads keep their colour when
/// dimming, so outlines and labels stay readable.
pub(in crate::shell) fn layer_looks(layers: &[crate::shell::Layer], active: usize, s: &super::Show) -> Vec<view::LayerLook> {
    let active = layers.get(active).map(|l| l.id);
    layers
        .iter()
        .map(|l| {
            let current = Some(l.id) == active || l.id == pcb::Layer::MultiLayer;
            let faded = matches!(l.id, pcb::Layer::Copper(_) | pcb::Layer::TopSolder | pcb::Layer::BottomSolder | pcb::Layer::TopPaste | pcb::Layer::BottomPaste);
            let mut dim = 1.0;
            let (color, shown) = match (s.single && !current, s.single_style) {
                (true, super::SingleStyle::Hide) => (l.color, false),
                (true, super::SingleStyle::GrayScale) => {
                    let [r, g, b, _] = l.color.to_array().map(f32::from);
                    (egui::Color32::from_gray(((0.3 * r + 0.59 * g + 0.11 * b) * 0.5) as u8), true)
                }
                (true, super::SingleStyle::Monochrome) => (egui::Color32::from_gray(0x48), true),
                _ if s.dim && !current && faded => {
                    dim = super::DIM;
                    (l.color, true)
                }
                _ => (l.color, true),
            };
            view::LayerLook { layer: l.id, color, visible: l.visible && shown, dim }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::shell::DocKind;
    use super::super::Show;
    use coppercraft_model::pcb::Layer::*;

    #[test]
    fn inactive_layers_dim_and_single_layer_mode_hides_them() {
        let layers = crate::shell::default_layers();
        let top = layers.iter().position(|l| l.id == Copper(0)).unwrap();
        let get = |looks: &[crate::view::LayerLook], id| looks.iter().find(|l| l.layer == id).map(|l| (l.color, l.visible)).unwrap();
        let colour = |id| layers.iter().find(|l| l.id == id).unwrap().color;
        let bottom = layers.iter().find(|l| matches!(l.id, Copper(n) if n > 0)).unwrap().id;
        let mut show = Show::default();
        let looks = super::layer_looks(&layers, top, &show);
        assert_eq!(get(&looks, Copper(0)), (colour(Copper(0)), true));
        let dims = |id| looks.iter().find(|l| l.layer == id).map(|l| l.dim);
        assert_eq!((get(&looks, bottom), dims(bottom), dims(Copper(0))), ((colour(bottom), true), Some(super::super::DIM), Some(1.0)));
        assert_eq!(get(&looks, TopOverlay), (colour(TopOverlay), true));
        show.dim = false;
        show.single = true;
        let looks = super::layer_looks(&layers, top, &show);
        assert_eq!(get(&looks, bottom), (colour(bottom), false));
        assert!(get(&looks, MultiLayer).1 && get(&looks, Copper(0)).1 && !get(&looks, TopOverlay).1);
        // Gray scale and monochrome keep the other layers, in grey.
        show.single_style = super::super::SingleStyle::GrayScale;
        let (c, on) = get(&super::layer_looks(&layers, top, &show), TopOverlay);
        assert!(on && c.r() == c.g() && c.g() == c.b() && c != colour(TopOverlay), "{c:?}");
        show.single_style = super::super::SingleStyle::Monochrome;
        let looks = super::layer_looks(&layers, top, &show);
        assert_eq!(get(&looks, bottom).0, get(&looks, TopOverlay).0);
        assert_eq!(get(&looks, Copper(0)), (colour(Copper(0)), true));
    }

    /// Object visibility hides a kind from the drawn board.
    #[test]
    fn object_visibility_filters_kinds() {
        use coppercraft_model::pcb;
        let mut s = super::super::State::default();
        let mut b = pcb::Board::default();
        let o = coppercraft_model::geom::Point { x: 0, y: 0 };
        b.items.push(pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Fill { layer: Copper(0), a: o, b: coppercraft_model::geom::Point { x: 1_000_000, y: 1_000_000 }, angle: 0.0 } }.into());
        assert_eq!(s.board_view(&b).items.len(), 1);
        s.show.kinds[crate::view::object_kind(&b.items[0].kind)] = false;
        assert_eq!(crate::view::OBJECT_KINDS[crate::view::object_kind(&b.items[0].kind)], "Fills");
        assert!(s.board_view(&b).items.is_empty());
    }

    /// Design > Layer Stack Manager opens a document tab tied to its board, and the stack is no longer a dockable panel.
    #[test]
    fn layer_stack_manager_is_a_document_tab_not_a_panel() {
        use crate::shell::Shell;
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        let before = s.docs.len();
        s.dispatch("pcb.layer_stack");
        assert_eq!(s.docs.len(), before + 1, "D,K opens a tab");
        assert!(s.st_is(s.active) && s.docs[s.active].name.starts_with("Layer Stack Manager"));
        s.dispatch("pcb.layer_stack");
        assert_eq!(s.docs.len(), before + 1, "a second D,K shows the same tab");
        let tab = s.active;
        s.st_close(tab);
        assert_eq!(s.docs.len(), before, "closing the tab leaves the board");
        assert!(!s.open_panels.iter().any(|p| p.contains("layer_stack")), "no docked stack panel");
        assert!(!crate::shell::outline::Ui::load().panels.iter().any(|p| p.label == "Layer Stack Manager"));
    }
}
