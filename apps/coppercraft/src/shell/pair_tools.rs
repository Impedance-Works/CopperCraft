//! Auto Route Pair: click a pad of the pair, then a pad of the pair on the other part, and
//! `pcb.route.auto_route.pair` finds the way. Steering a pair is shell/live_pair.rs; length tuning is shell/tune_tool.rs.

use super::prop_rows as rows;
use super::tools::{Click, Tool};
use super::{Shell, tool_rows};
use crate::view;
use coppercraft_keymap::Context;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb;
use egui::{Color32, Shape, Stroke};
use serde_json::json;
use solidcraft_theme::Tokens;

const PAIR: Color32 = Color32::from_rgb(0x40, 0xE0, 0xFF);

/// A pad: (designator, its centre, its net).
type PadHit = (String, Point, Option<pcb::NetId>);

/// The component pad under a point.
pub(super) fn pad_under(b: &pcb::Board, at: Point, tol: Coord) -> Option<PadHit> {
    let mut best: Option<(f64, PadHit)> = None;
    for c in &b.components {
        for i in &c.footprint.items {
            let pcb::Kind::Pad(p) = &i.kind else { continue };
            let centre = c.placement.apply(p.at);
            let d = at.distance(centre);
            if d <= (p.size.x.max(p.size.y) / 2).max(tol) as f64 && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best = Some((d, (c.designator.clone(), centre, p.net.or(i.net))));
            }
        }
    }
    best.map(|(_, x)| x)
}

/// An impedance target rounded to what the board shows, 0.1 ohm.
fn ohms(r: &coppercraft_route::PairRules) -> Option<f64> {
    r.target.map(|z| (z * 10.0).round() / 10.0)
}

impl Shell {
    /// The pair and the rules that route it on the current layer.
    fn pair_setup(&self, name: &str) -> Option<(String, coppercraft_route::PairRules)> {
        let b = self.board_index().and_then(|i| self.session.project.boards.get(i))?;
        let pair = coppercraft_route::pairs(b).into_iter().find(|p| p.name == name)?;
        let layer = self.layers.get(self.active_layer).map(|l| l.id).filter(|l| matches!(l, pcb::Layer::Copper(_)));
        let rules = coppercraft_route::pair_rules(b, &pair, layer);
        Some((pair.name, rules))
    }

    /// The pair's width, gap and impedance target on the current layer, as one line.
    pub(super) fn pair_hint(&self, name: &str) -> Option<String> {
        let (name, r) = self.pair_setup(name)?;
        let target = match ohms(&r) {
            Some(z) if r.solved => format!(", {z} ohm differential"),
            Some(z) => format!(", {z} ohm differential (the profile does not solve on this layer: check the stackup in Layer Stack Manager)"),
            None => String::new(),
        };
        Some(format!("{name}: {} tracks, {} gap{target}", super::panels::len_text(r.width, true), super::panels::len_text(r.gap, true)))
    }

    /// Start a pair tool from a menu or key. False for any other command.
    pub(super) fn pair_tool(&mut self, command: &str) -> bool {
        if self.board_index().is_none() {
            return false;
        }
        match command {
            "pcb.route.diff_pair"
            | "pcb.route.differential_pair"
            | "pcb.place.interactive_differential_pair_routing"
            | "pcb.tools.interactive_differential_pair_routing" => {
                self.opts.resume();
                self.pair_commit();
                self.tool = Tool::Pair;
                true
            }
            "pcb.route.diff_pair.finish" => {
                self.tool = Tool::Pair;
                self.pair_auto_finish();
                true
            }
            "pcb.route.auto_route.pair" => {
                self.tool = Tool::DiffPair { from: None };
                true
            }
            _ => false,
        }
    }

    /// A click with the pair tool. False when the tool is not this one.
    pub(super) fn pair_tool_click(&mut self, at: Point, click: Click, tol: Coord) -> bool {
        let Tool::DiffPair { from } = self.tool.clone() else { return false };
        let Some(board) = self.board_index() else { return false };
        if click != Click::Left {
            self.tool = if from.is_some() { Tool::DiffPair { from: None } } else { Tool::Select };
            return true;
        }
        let Some(b) = self.session.project.boards.get(board) else { return true };
        let Some((des, centre, net)) = pad_under(b, at, tol) else {
            self.messages.push("Auto Route Pair: click a pad of the pair (D+ or D-)".into());
            return true;
        };
        let pair = net.and_then(|n| {
            coppercraft_route::pairs(b).into_iter().filter(|p| p.pos == n || p.neg == n)
                .min_by_key(|p| from.as_ref().is_some_and(|(_, name, _)| p.name != *name))
        });
        let Some(pair) = pair else {
            let n = net.and_then(|n| b.net_name(n)).unwrap_or("no net");
            let route = match self.keys.shortcut("pcb.route.interactive", Context::Pcb) {
                Some(keys) => keys,
                None => "Interactive Routing".into(),
            };
            self.messages.push(format!("Auto Route Pair: {des}'s pad is on {n}, which is not in a pair (name the nets D+/D-, X_P/X_N or XP/XN). {route} routes a single track"));
            return true;
        };
        match from {
            None => {
                let on = self.route_from(at, tol).and_then(|s| s.2);
                self.route_layer_current(on);
                if let Some(hint) = self.pair_hint(&pair.name) {
                    self.messages.push(format!("Auto Route Pair: {hint} (click the pair's pads on the other part)"));
                }
                self.tool = Tool::DiffPair { from: Some((des, pair.name, centre)) };
            }
            Some((d0, _, _)) if d0 == des => {
                self.messages.push(format!("Auto Route Pair: click the pair's pads on the other part, not {des} again"));
            }
            Some((_, name, _)) if name != pair.name => {
                self.messages.push(format!("Auto Route Pair: {des} is on pair {}, click a pad of {name}", pair.name));
            }
            Some((d0, p0, _)) => {
                let mut p = json!({"board": board, "from": d0, "to": des, "pair": p0});
                // Between through-hole pads only, the pair goes on the current layer; else on its pads'.
                let ends = b.components.iter().filter(|c| c.designator == d0 || c.designator == des).flat_map(|c| &c.footprint.items);
                let through = ends.filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some((p.layer, p.net.or(i.net)?)) } else { None })
                    .all(|(l, n)| l == pcb::Layer::MultiLayer || n != pair.pos && n != pair.neg);
                let now = self.layers.get(self.active_layer).map(|l| l.id);
                if let Some(pcb::Layer::Copper(n)) = now.filter(|l| through && coppercraft_model::copper::plane(b, *l).is_none()) {
                    p["layer"] = json!(n);
                }
                self.engine_job("pcb.route.auto_route.pair", p, |shell, routed| {
                    if routed.is_some() {
                        shell.tool = Tool::DiffPair { from: None };
                    }
                });
            }
        }
        true
    }

    /// Preview: a line from the start pad to the cursor.
    pub(super) fn pair_tool_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let Tool::DiffPair { from } = &self.tool else { return false };
        let (c, ink) = (xf.p(at), view::on_board(PAIR));
        let hint = if let Some((_, pair, start)) = from {
            p.extend(Shape::dashed_line(&[xf.p(*start), c], Stroke::new(1.5, ink), 6.0, 4.0));
            format!("Click a pad of {pair} on the destination component")
        } else {
            "Click a pad of the differential pair to start".into()
        };
        let galley = p.layout_no_wrap(hint, egui::FontId::proportional(11.0), ink);
        let size = galley.size();
        let clip = p.clip_rect();
        let x = if c.x + 12.0 + size.x <= clip.right() { c.x + 12.0 } else { c.x - 12.0 - size.x };
        let y = if c.y - 10.0 - size.y >= clip.top() { c.y - 10.0 - size.y } else { c.y + 10.0 };
        p.galley(egui::pos2(x.max(clip.left()), y), galley, ink);
        p.line_segment([c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)], Stroke::new(1.0, ink));
        p.line_segment([c - egui::vec2(0.0, 6.0), c + egui::vec2(0.0, 6.0)], Stroke::new(1.0, ink));
        true
    }

    /// Properties for the pair tool. False when the tool is not this one.
    pub(super) fn pair_tool_props(&mut self, ui: &mut egui::Ui) -> bool {
        let Tool::DiffPair { from } = &self.tool else { return false };
        let name = from.as_ref().map(|(_, pair, _)| pair.clone());
        let next = if name.is_some() {
            "Click the pair's pad on the other part; right-click starts over."
        } else {
            "Click a pad of the pair to start; right-click stops."
        };
        let rules = name.as_deref().and_then(|n| self.pair_setup(n)).map(|(_, r)| r);
        let mm = self.units_mm;
        let layer_tip = match self.keys.shortcut("pcb.layer.next_signal", Context::Pcb) {
            Some(key) => format!("The copper layer the pair is routed on ({key})"),
            None => "The copper layer the pair is routed on".into(),
        };
        let t = Tokens::get();
        tool_rows::panel(ui, "Auto Route Pair", next, |ui| {
            rows::section(ui, |ui| {
                rows::say(ui, "Pair", "The differential pair being routed", name.as_deref().unwrap_or("Pick a pad"), t.text);
                if let Some(r) = rules {
                    let rule_tip = "From the design rules (Design > Rules)";
                    rows::say(ui, "Width", rule_tip, &super::panels::len_text(r.width, mm), t.text);
                    rows::say(ui, "Gap", rule_tip, &super::panels::len_text(r.gap, mm), t.text);
                    if let Some(z) = ohms(&r) {
                        rows::say(ui, "Impedance", rule_tip, &format!("{z} ohm differential"), t.text);
                    }
                }
                self.tool_layer(ui, &layer_tip, |l| matches!(l, pcb::Layer::Copper(_)));
            });
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::tools::Click;
    use super::super::{DocKind, Shell};
    use super::*;
    use serde_json::json;

    /// The blanket fixture: a schematic blanket puts USB_D_P/N and ETH_TX_P/N in HighSpeed with
    /// pairs and a 90R diff profile; Update PCB carries them to the board.
    fn blanket_shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        let r = |s: &mut Shell, id: &str, v: serde_json::Value| s.session.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"));
        // The new project's one empty sheet, as in parts' blanket test.
        let sheet = 0;
        for (i, name) in ["USB_D_P", "USB_D_N", "ETH_TX_P", "ETH_TX_N", "SLOW"].iter().enumerate() {
            let y = format!("{}mil", 1000 + 500 * i);
            // Two resistors, their facing pins joined by a wire that carries the net label (Update PCB
            // brings only nets with pins).
            let base = if i < 4 { 1300 } else { 5800 };
            for (k, x) in [base, base + 700].into_iter().enumerate() {
                r(&mut s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [format!("{x}mil"), y.as_str()], "designator": format!("R{}", 2 * i + k + 1)}));
            }
            let (w0, w1) = (format!("{}mil", base + 200), format!("{}mil", base + 500));
            r(&mut s, "sch.place.wire", json!({"sheet": sheet, "points": [[w0.as_str(), y.as_str()], [w1.as_str(), y.as_str()]]}));
            r(&mut s, "sch.place.net_label", json!({"sheet": sheet, "at": [w0, y], "text": name}));
        }
        r(&mut s, "sch.place.directives.blanket", json!({"sheet": sheet, "a": ["1000mil", "800mil"], "b": ["3000mil", "2700mil"], "name": "HighSpeed 90R", "class": "HighSpeed", "differential_pairs": true, "impedance": "90R diff"}));
        r(&mut s, "pcb.update_from_schematic", json!({"board": 0}));
        let b = &s.session.project.boards[0];
        assert!(b.classes.iter().any(|c| c.name == "HighSpeed" && c.nets.len() == 4), "the blanket's class reaches the board");
        assert!(b.impedance.iter().any(|p| p.name == "90R diff"), "and its impedance profile");
        // Copper on USB_D_P, USB_D_N and SLOW to start routes from, below the board where nothing else is.
        r(&mut s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, "-50mm"], ["10mm", "-50mm"]], "width": "0.2mm", "net": "USB_D_P"}));
        r(&mut s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, "-60mm"], ["10mm", "-60mm"]], "width": "0.2mm", "net": "SLOW"}));
        // The board finds a pair only when both its nets are on it.
        r(&mut s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, "-55mm"], ["10mm", "-55mm"]], "width": "0.2mm", "net": "USB_D_N"}));
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s
    }

    fn place(s: &mut Shell, components: &[(&str, &str)]) {
        for &(designator, x) in components {
            s.session.run("pcb.component.place", json!({"board": 0, "designator": designator, "at": [x, "10mm"]})).unwrap();
        }
    }

    fn pad_at(s: &Shell, designator: &str, number: &str) -> Point {
        let board = &s.session.project.boards[0];
        let part = board.components.iter().find(|c| c.designator == designator).unwrap();
        part.footprint.items.iter().find_map(|i| match &i.kind {
            coppercraft_model::pcb::Kind::Pad(p) if p.name == number => Some(part.placement.apply(p.at)),
            _ => None,
        }).unwrap()
    }

    #[test]
    fn a_rejected_destination_keeps_the_pair_start_pad() {
        let mut s = blanket_shell();
        place(&mut s, &[("R1", "10mm"), ("R2", "20mm"), ("R5", "30mm")]);
        let start = pad_at(&s, "R1", "2");
        let incomplete = pad_at(&s, "R2", "1");
        let wrong_pair = pad_at(&s, "R5", "2");
        assert!(s.pair_tool("pcb.route.auto_route.pair"));
        assert!(s.pair_tool_click(start, Click::Left, 100_000));
        let chosen = Tool::DiffPair { from: Some(("R1".into(), "USB_D".into(), start)) };
        assert!(s.tool == chosen);
        let before = s.session.project.boards[0].items.clone();
        for target in [wrong_pair, incomplete] {
            assert!(s.pair_tool_click(target, Click::Left, 100_000));
            assert!(s.tool == chosen, "the dashed line still starts at the selected pad");
            assert_eq!(s.session.project.boards[0].items, before);
        }

        // An explicit pair may share the negative net of a pair inferred from names.
        s.session.run("pcb.diff_pair.delete", json!({"name": "USB_D"})).unwrap();
        s.session.run("pcb.diff_pair.set", json!({"name": "AUX", "positive": "SLOW", "negative": "USB_D_N"})).unwrap();
        let board = &mut s.session.project.boards[0];
        let neg = board.net("USB_D_N").unwrap();
        let r2 = board.components.iter_mut().find(|c| c.designator == "R2").unwrap();
        for item in &mut r2.footprint.items {
            if let coppercraft_model::pcb::Kind::Pad(p) = &mut item.kind
                && p.name == "1"
            {
                p.net = Some(neg);
                item.net = Some(neg);
            }
        }
        let first = coppercraft_route::pairs(board).into_iter().find(|p| p.pos == neg || p.neg == neg).unwrap();
        assert_eq!(first.name, "AUX");
        let error = s.session.run("pcb.route.auto_route.pair", json!({"board": 0, "from": "R1", "to": "R2", "pair": "USB_D"})).unwrap_err();
        assert!(s.pair_tool_click(incomplete, Click::Left, 100_000));
        assert_eq!(s.messages.items.last().unwrap().text, error.to_string());
        assert!(s.tool == chosen, "the selected pair and its start pad stay fixed");
    }

    #[test]
    fn the_pair_hint_names_its_impedance_and_shows_when_routing_starts() {
        let mut s = blanket_shell();
        // The pair's rules name the 90R diff profile: the hint carries the target.
        let hint = {
            let b = &s.session.project.boards[0];
            let pair = coppercraft_route::pairs(b).into_iter().find(|p| p.name == "USB_D").expect("USB_D pair");
            let class = b.classes.iter().find(|c| c.name == "HighSpeed").expect("class");
            assert!(class.nets.iter().any(|n| n == "USB_D_P"), "class nets {:?}, pair {pair:?}", class.nets);
            let rule = b.rules.iter().find(|r| r.name() == "HighSpeed diff pair").unwrap_or_else(|| panic!("rules {:?}", b.rules.iter().map(|r| r.name()).collect::<Vec<_>>()));
            assert_eq!((rule.scope1(), rule.get("IMPEDANCEPROFILE"), rule.enabled()), ("InNetClass('HighSpeed')", Some("90R diff"), true));
            let rules = coppercraft_route::pair_rules(b, &pair, None);
            assert_eq!(rules.target, Some(90.0), "{rules:?}");
            let hint = s.pair_hint("USB_D").unwrap();
            assert!(hint.contains("90 ohm differential"), "{hint}");
            hint
        };
        place(&mut s, &[("R1", "10mm"), ("R2", "20mm"), ("R5", "30mm")]);
        let start = pad_at(&s, "R1", "2");
        assert!(s.pair_tool("pcb.route.auto_route.pair"));
        assert!(s.pair_tool_click(start, Click::Left, 100_000));
        let said = &s.messages.items.last().unwrap().text;
        assert!(said.contains(&hint) && said.contains("click the pair's pads on the other part"), "{said}");
    }

    #[test]
    fn interactive_routing_on_a_pair_starts_a_single_track_at_once() {
        let mut s = blanket_shell();
        s.dispatch("pcb.route.interactive");
        let at = Point { x: 5_000_000, y: -50_000_000 };
        s.tool_click(at, Click::Left, 100_000);
        assert!(s.live.is_some(), "a route starts at once on a pair's net");
        assert!(matches!(s.tool, Tool::Route { .. }), "Interactive Routing stays the tool");
    }

    #[test]
    fn a_pad_outside_every_pair_says_how_to_route_a_single_track() {
        let mut s = blanket_shell();
        place(&mut s, &[("R9", "40mm"), ("R10", "50mm")]);
        let start = {
            let board = &s.session.project.boards[0];
            let part = board.components.iter().find(|c| c.designator == "R9").unwrap();
            part.footprint.items.iter().find_map(|i| match &i.kind {
                coppercraft_model::pcb::Kind::Pad(p) if p.net.or(i.net).and_then(|n| board.net_name(n)) == Some("SLOW") => Some(part.placement.apply(p.at)),
                _ => None,
            }).unwrap()
        };
        assert!(s.pair_tool("pcb.route.auto_route.pair"));
        assert!(s.pair_tool_click(start, Click::Left, 100_000));
        let said = &s.messages.items.last().unwrap().text;
        assert!(said.ends_with("Ctrl+W routes a single track"), "{said}");
    }
}
