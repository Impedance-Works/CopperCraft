//! Keys on a single track under way: the layer keys drop a via and carry on, and undo takes a
//! corner back, as they do for a pair.

use super::Shell;
use super::tools::Tool;
use coppercraft_model::pcb::Layer;

impl Shell {
    /// The tab `which` of View > Layers names: `top_layer` and `bottom_layer` are the outer copper
    /// whatever the board calls them.
    pub(super) fn outer_layer_tab(&self, which: &str) -> Option<usize> {
        let mut copper = self.layers.iter().enumerate().filter(|(_, l)| matches!(l.id, Layer::Copper(_))).map(|(i, _)| i);
        match which {
            "top_layer" => copper.next(),
            "bottom_layer" => copper.next_back(),
            _ => None,
        }
    }

    /// A key while a single track is under way. False for one that means nothing to it.
    pub(super) fn route_key(&mut self, command: &str) -> bool {
        let Some(on) = self.live.as_ref().map(|l| l.r.layer()).filter(|_| matches!(self.tool, Tool::Route { .. })) else { return false };
        // Undo too takes one corner back while the track is under way.
        if command == "edit.undo" {
            self.live_back();
            return true;
        }
        let Some(which) = command.strip_prefix("view.switch_layer.") else { return false };
        // The layers that take tracks, top down.
        let signal: Vec<u8> = self.route_layers().1.iter().map(|l| l.0).collect();
        let Some(at) = signal.iter().position(|&n| Layer::Copper(n) == on) else { return false };
        let to = match which {
            "next_layer" => signal.get((at + 1) % signal.len()),
            "previous_layer" | "previous_signal_layer" => signal.get((at + signal.len() - 1) % signal.len()),
            "top_layer" => signal.first(),
            "bottom_layer" => signal.last(),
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

    #[test]
    fn page_up_and_down_find_the_outer_copper_whatever_it_is_called() {
        let mut s = shell();
        for (l, name) in s.layers.iter_mut().filter(|l| matches!(l.id, Layer::Copper(_))).zip(["TOP", "BTM"]) {
            l.name = name;
        }
        for (key, to) in [("bottom_layer", Layer::Copper(1)), ("top_layer", Layer::Copper(0))] {
            assert!(s.tool_key(&format!("view.switch_layer.{key}")));
            assert_eq!(s.layers[s.active_layer].id, to);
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
