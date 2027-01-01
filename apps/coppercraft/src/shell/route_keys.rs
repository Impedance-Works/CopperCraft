//! Keys on a single track under way: the layer keys drop a via and carry on, undo takes a
//! corner back and redo does nothing, as for a pair.

use super::Shell;
use super::tools::Tool;
use coppercraft_model::pcb::Layer;

impl Shell {
    /// Make the next signal copper layer active, stepping over planes and non-copper layers.
    pub(super) fn next_signal_layer(&mut self) {
        let (_, signal) = self.route_layers();
        let order: Vec<usize> = signal.iter().filter_map(|&(n, _)| self.layers.iter().position(|l| l.id == Layer::Copper(n))).collect();
        if let Some(i) = order.iter().copied().find(|&i| i > self.active_layer).or_else(|| order.first().copied()) {
            self.active_layer = i;
        }
    }

    /// The first or last layer of the stack that takes tracks, whatever it is called.
    pub(super) fn end_signal_layer(&self, which: &str) -> Option<u8> {
        let (_, signal) = self.route_layers();
        match which {
            "top_layer" => signal.first(),
            "bottom_layer" => signal.last(),
            _ => None,
        }
        .map(|l| l.0)
    }

    /// A key while a single track is under way. False for one that means nothing to it.
    pub(super) fn route_key(&mut self, command: &str) -> bool {
        let Some(on) = self.live.as_ref().map(|l| l.r.layer()).filter(|_| matches!(self.tool, Tool::Route { .. })) else { return false };
        // Undo too takes one corner back while the track is under way.
        if command == "edit.undo" {
            self.live_back();
            return true;
        }
        // Nothing older may come back under the track.
        if command == "edit.redo" {
            return true;
        }
        let Some(which) = command.strip_prefix("view.switch_layer.") else { return false };
        // The layers that take tracks, top down.
        let signal: Vec<u8> = self.route_layers().1.iter().map(|l| l.0).collect();
        let Some(at) = signal.iter().position(|&n| Layer::Copper(n) == on) else { return false };
        let to = match which {
            "next_layer" => signal.get((at + 1) % signal.len()),
            "previous_layer" | "previous_signal_layer" => signal.get((at + signal.len() - 1) % signal.len()),
            "top_layer" | "bottom_layer" => return self.end_signal_layer(which).inspect(|&n| if Layer::Copper(n) != on { self.route_layer_picked(n) }).is_some(),
            _ => return false,
        };
        if let Some(&n) = to.filter(|&&n| Layer::Copper(n) != on) {
            self.route_layer_picked(n);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DocKind, Shell};
    use super::Tool;
    use crate::shell::keys::Keys;
    use crate::shell::presets::{Preset, builtin};
    use crate::shell::tools::Click;
    use coppercraft_model::geom::Point;
    use coppercraft_model::pcb::{Kind, Layer};
    use serde_json::json;

    fn p(x: f64, y: f64) -> Point {
        Point { x: (x * 1e6) as i64, y: (y * 1e6) as i64 }
    }

    fn shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.dispatch("pcb.route.interactive");
        s
    }

    fn routing() -> Shell {
        let mut s = shell();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 20.0));
        s
    }

    fn on(s: &Shell) -> Option<Layer> {
        s.live.as_ref().map(|l| l.r.layer())
    }

    #[test]
    fn the_layer_keys_drop_a_via_while_routing() {
        for (there, back) in [("next_layer", "next_layer"), ("previous_layer", "previous_layer"), ("bottom_layer", "top_layer")] {
            let mut s = routing();
            assert!(s.tool_key(&format!("view.switch_layer.{there}")));
            assert_eq!(on(&s), Some(Layer::Copper(1)), "{there}");
            assert_eq!(s.layers[s.active_layer].id, Layer::Copper(1), "{there}");
            s.live_move(p(30.0, 30.0));
            assert!(s.tool_key(&format!("view.switch_layer.{back}")));
            assert_eq!(on(&s), Some(Layer::Copper(0)), "{back}");
            s.live_finish();
            let vias = s.session.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Via(_))).count();
            assert_eq!(vias, 2, "{there}: {:?}", s.messages.last());
        }
    }

    #[test]
    fn undo_takes_back_a_corner_and_leaves_the_design_alone_while_routing() {
        let mut s = shell();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["40mm", "40mm"], ["45mm", "40mm"]], "width": "0.25mm"})).unwrap();
        let before = s.session.project.boards[0].items.len();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 20.0));
        s.live_click(p(30.0, 20.0), None);
        s.dispatch("edit.undo");
        assert_eq!(s.session.project.boards[0].items.len(), before, "the older track stays");
        assert_eq!(s.live.as_ref().map(|l| l.stops.len()), Some(0));
        s.dispatch("edit.undo");
        assert!(s.live.is_none() && matches!(s.tool, Tool::Route { .. }));
        assert_eq!(s.session.project.boards[0].items.len(), before);
    }

    /// Stacks by name, with the layers that take tracks: two layers, and six with two planes.
    /// The names are as an import brings them, none of them the app's own.
    fn stacks() -> [(serde_json::Value, Vec<u8>); 2] {
        let plane = |name: &str| json!({"name": name, "kind": "plane"});
        [(json!(["TOP", "BTM"]), vec![0, 1]), (json!(["L1_Sig", plane("L2_GND"), "L3", "L4", plane("L5_PWR"), "L6_Sig"]), vec![0, 2, 3, 5])]
    }

    fn stacked(layers: &serde_json::Value, preset: Preset) -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.keys = Keys::new(builtin(preset));
        s.session.run("pcb.stackup", json!({"board": 0, "layers": layers})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["40mm", "40mm"], ["45mm", "40mm"]], "width": "0.25mm"})).unwrap();
        let tabs = crate::view::board_layers(&s.session.project.boards[0], &[]);
        let copper = layers.as_array().map_or(0, Vec::len);
        super::super::sync_layers(&mut s.layers, &mut s.active_layer, tabs, copper);
        s.dispatch("pcb.route.interactive");
        s
    }

    /// The stroke as typed, through the keymap.
    fn press(s: &mut Shell, stroke: &str) {
        let command = s.press_text(stroke).unwrap_or_else(|| panic!("{stroke} is bound"));
        s.dispatch(&command);
    }

    #[test]
    fn the_routing_keys_in_both_keymaps_on_two_and_six_layers() {
        for (layers, signal) in stacks() {
            for preset in [Preset::Altium, Preset::KiCad] {
                let mut s = stacked(&layers, preset);
                let older = s.session.project.boards[0].items.len();
                s.live_click(p(20.0, 20.0), None);
                s.live_move(p(30.0, 20.0));
                let at = |s: &Shell, n: u8, key: &str| {
                    assert_eq!(on(s), Some(Layer::Copper(n)), "{key} {preset:?} {layers}: {:?}", s.messages.items.last().map(|m| &m.text));
                    assert_eq!(s.layers[s.active_layer].id, Layer::Copper(n), "{key}");
                };
                // Each step a little further on, so that every via has room.
                let mut x = 30.0;
                let mut step = |s: &mut Shell, key: &str, n: u8| {
                    x += 2.0;
                    s.live_move(p(x, 20.0));
                    press(s, key);
                    at(s, n, key);
                };
                for &n in signal.iter().skip(1) {
                    step(&mut s, "+", n);
                }
                step(&mut s, "+", signal[0]);
                step(&mut s, "-", *signal.last().unwrap());
                if preset == Preset::KiCad {
                    step(&mut s, "PageUp", signal[0]);
                    step(&mut s, "PageDown", *signal.last().unwrap());
                }
                // Redo does nothing, undo and Backspace take back the same step.
                let stops = |s: &Shell| s.live.as_ref().map(|l| l.stops.clone());
                let before = stops(&s);
                press(&mut s, "Ctrl+Y");
                assert_eq!(stops(&s), before);
                press(&mut s, "Ctrl+Z");
                let undone = stops(&s).unwrap();
                assert_eq!(undone.len(), before.as_ref().unwrap().len() - 1);
                press(&mut s, "Backspace");
                assert_eq!(stops(&s).unwrap().len(), undone.len() - 1);
                for _ in 0..undone.len() {
                    press(&mut s, "Ctrl+Z");
                }
                assert!(s.live.is_none() && matches!(s.tool, Tool::Route { .. }), "{preset:?}");
                assert_eq!(s.session.project.boards[0].items.len(), older, "the older track stays");
            }
        }
    }

    #[test]
    fn page_up_and_down_go_to_the_end_signal_layers_when_nothing_is_under_way() {
        for (layers, signal) in stacks() {
            let mut s = stacked(&layers, Preset::KiCad);
            for (key, n) in [("PageDown", *signal.last().unwrap()), ("PageUp", signal[0])] {
                press(&mut s, key);
                assert_eq!(s.layers[s.active_layer].id, Layer::Copper(n), "{key} {layers}");
            }
        }
    }

    #[test]
    fn the_next_signal_layer_key_skips_planes_and_wraps_when_idle() {
        for (layers, signal) in stacks() {
            let mut s = Shell::new(&egui::Context::default(), None);
            s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
            s.keys = Keys::new(builtin(Preset::Altium));
            s.session.run("pcb.stackup", json!({"board": 0, "layers": &layers})).unwrap();
            let tabs = crate::view::board_layers(&s.session.project.boards[0], &[]);
            let copper = layers.as_array().map_or(0, Vec::len);
            super::super::sync_layers(&mut s.layers, &mut s.active_layer, tabs, copper);
            s.active_layer = s.layers.iter().position(|l| l.id == Layer::Copper(signal[0])).unwrap();
            for &n in signal.iter().skip(1).chain(std::iter::once(&signal[0])) {
                press(&mut s, "*");
                assert_eq!(s.layers[s.active_layer].id, Layer::Copper(n), "{layers}");
            }
        }
    }

    #[test]
    fn a_click_beside_the_start_pad_does_not_end_the_route() {
        let mut s = shell();
        s.session.run("pcb.place.pad", json!({"board": 0, "at": ["20mm", "20mm"], "size": ["0.6mm", "0.6mm"], "net": "A"})).unwrap();
        let tol = 1_000;
        s.tool_click(p(20.0, 20.0), Click::Left, tol);
        assert!(s.live.is_some());
        s.tool_click(p(20.0, 20.45), Click::Left, tol);
        assert!(s.live.is_some(), "{:?}", s.messages.last());
    }

    #[test]
    fn a_click_on_a_pad_of_another_layer_does_not_end_the_route() {
        let mut s = shell();
        for at in ["20mm", "30mm"] {
            s.session.run("pcb.place.pad", json!({"board": 0, "at": [at, "20mm"], "size": ["0.6mm", "0.6mm"], "net": "A"})).unwrap();
        }
        s.tool_click(p(20.0, 20.0), Click::Left, 1_000);
        s.tool_click(p(23.0, 20.0), Click::Left, 1_000);
        assert!(s.tool_key("view.switch_layer.next_layer"));
        s.tool_click(p(30.0, 20.0), Click::Left, 1_000);
        assert!(s.live.is_some(), "the track is on the bottom and the pad on top");
        assert!(s.messages.last().is_some_and(|m| m.contains("change layer")), "{:?}", s.messages.last());
    }
}
