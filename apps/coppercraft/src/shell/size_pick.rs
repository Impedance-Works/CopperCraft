//! Choose Width (Shift+W) and Choose Via Size (Shift+V) while routing: a small list at the cursor
//! with the net's rule sizes and the common ones the rule allows. Picking one carries on from the
//! last click with that size; the copper already placed keeps its own.

use super::Shell;
use super::panels::{len_number, len_text};
use super::tools::len;
use coppercraft_model::geom::{Coord, mm};

/// Track widths offered beside the rule's, in the unit shown.
const WIDTHS_MM: [f64; 13] = [0.1, 0.125, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 0.8, 1.0, 1.5, 2.0, 3.0];
const WIDTHS_MIL: [f64; 13] = [4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 30.0, 40.0, 50.0, 80.0, 100.0];
/// Via diameters and holes.
const VIAS_MM: [(f64, f64); 7] = [(0.4, 0.2), (0.45, 0.2), (0.5, 0.25), (0.6, 0.3), (0.8, 0.4), (1.0, 0.5), (1.2, 0.6)];
const VIAS_MIL: [(f64, f64); 7] = [(16.0, 8.0), (18.0, 8.0), (20.0, 10.0), (24.0, 12.0), (32.0, 16.0), (40.0, 20.0), (50.0, 25.0)];

/// A track width, a pair's width and gap, or a via's diameter and hole.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub enum Size {
    Width(Coord),
    Pair(Coord, Coord),
    Via(Coord, Coord),
}

/// The open list.
pub struct SizePick {
    at: coppercraft_model::geom::Point,
    /// Each size and what it is ("Rule minimum"), smallest first.
    pub(super) rows: Vec<(Size, &'static str)>,
    pub(super) sel: usize,
}

/// The route stop that sets a via size.
pub(super) fn via_stop(d: Coord, h: Coord) -> String {
    format!("via_size:{d}/{h}")
}

pub(super) fn via_text((d, h): (Coord, Coord), mm: bool) -> String {
    format!("{} / {}", len_text(d, mm), len_text(h, mm))
}

impl Size {
    pub(super) fn text(self, mm: bool) -> String {
        match self {
            Size::Width(w) => len_text(w, mm),
            Size::Pair(w, g) => format!("{} / {}", len_text(w, mm), len_text(g, mm)),
            Size::Via(d, h) => via_text((d, h), mm),
        }
    }

    /// As `text`, for a column whose header names the unit.
    fn number(self, mm: bool) -> String {
        match self {
            Size::Width(w) => len_number(w, mm),
            Size::Pair(d, h) | Size::Via(d, h) => format!("{} / {}", len_number(d, mm), len_number(h, mm)),
        }
    }
}

/// The rule's sizes, the `common` ones inside its limits and the size in use, smallest first.
fn rows(rule: [Option<Size>; 3], common: impl Iterator<Item = Size>, now: Size, allowed: impl Fn(Size) -> bool) -> Vec<(Size, &'static str)> {
    let mut v: Vec<(Size, &'static str)> = vec![];
    // Preferred first: where two are the same size that is the name to show.
    for (s, name) in [(rule[1], "Rule preferred"), (rule[0], "Rule minimum"), (rule[2], "Rule maximum")].into_iter().filter_map(|(s, n)| Some((s?, n))).chain(common.filter(|s| allowed(*s)).map(|s| (s, ""))).chain([(now, "In use")]) {
        if !v.iter().any(|(x, _)| *x == s) {
            v.push((s, name));
        }
    }
    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    v
}

/// `rows` in mm and mil under a header, the unit in use first: the row clicked.
pub(super) fn size_list(ui: &mut egui::Ui, rows: &[(Size, &'static str)], sel: Option<usize>, mm: bool) -> Option<usize> {
    let (title, wide) = match rows.first() {
        Some((Size::Via(..), _)) => ("Choose Via Size (diameter / hole)", 15),
        Some((Size::Pair(..), _)) => ("Choose Width / Gap", 15),
        _ => ("Choose Width", 8),
    };
    ui.weak(title);
    // Fixed-width text lines the columns up and keeps each row one click target.
    let line = |a: &str, b: &str, name: &str| egui::RichText::new(format!("{a:<wide$}{b:<wide$}{name}")).monospace();
    let unit = |mm| if mm { "mm" } else { "mil" };
    ui.add_enabled(false, egui::Button::selectable(false, line(unit(mm), unit(!mm), "")));
    let mut clicked = None;
    for (i, (size, name)) in rows.iter().enumerate() {
        if ui.selectable_label(sel == Some(i), line(&size.number(mm), &size.number(!mm), name)).clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

fn within(v: Coord, min: Option<Coord>, max: Option<Coord>) -> bool {
    min.is_none_or(|m| v >= m) && max.is_none_or(|m| v <= m)
}

impl Shell {
    /// Where the open list of the track, pair or Via tool is kept.
    fn picking(&mut self) -> Option<&mut Option<SizePick>> {
        let via = self.tool == super::tools::Tool::Via;
        match (&mut self.live, &mut self.live_pair) {
            (Some(l), _) => Some(&mut l.pick),
            (_, Some(l)) => Some(&mut l.pick),
            _ if via => Some(&mut self.opts.via_size_pick),
            _ => None,
        }
    }

    fn picked(&self) -> Option<&SizePick> {
        self.live.as_ref().and_then(|l| l.pick.as_ref())
            .or_else(|| self.live_pair.as_ref().and_then(|l| l.pick.as_ref()))
            .or_else(|| (self.tool == super::tools::Tool::Via).then_some(self.opts.via_size_pick.as_ref()).flatten())
    }

    /// Shift+W (or, with `via`, Shift+V) while routing: open the list at the cursor.
    pub(super) fn size_pick_open(&mut self, via: bool) {
        let Some((now, rows)) = self.size_rows(via) else {
            let (what, key) = if via { ("via size", "Shift+V") } else { ("width", "Shift+W") };
            self.messages.push(format!("Choose the {what} while routing: Route > Interactive Routing, click where the track starts, then press {key}"));
            return;
        };
        let sel = rows.iter().position(|(s, _)| *s == now).unwrap_or(0);
        let end = self.live.as_ref().map(super::live_route::Live::end).or_else(|| self.live_pair.as_ref().map(|l| l.prop.end));
        let at = end.or_else(|| (self.tool == super::tools::Tool::Via).then_some(self.opts.pointer.unwrap_or_default()));
        if let (Some(at), Some(pick)) = (at, self.picking()) {
            *pick = Some(SizePick { at, rows, sel });
        }
    }

    /// The Via tool's rule limits for the net under the pointer: smallest, preferred and largest.
    fn via_pick_limits(&self) -> Option<((Coord, Coord), [(Option<Coord>, Option<Coord>); 3])> {
        let board = self.board_index()?;
        let b = self.session.project.boards.get(board)?;
        let net = self.via_hover_net();
        let world = coppercraft_drc::world::World::rules_only(b);
        let probe = world.info(b, coppercraft_model::rules::ObjectKind::Via, net.as_deref().and_then(|n| b.net(n)), None, None);
        let [min, max] = world.via_range(&probe);
        let pref = world.preferred_via(&probe).unzip();
        Some((self.via_size(board, net.as_deref()), [min, pref, max]))
    }

    /// The width or via size of the track under way, and the ones to offer for it.
    pub(super) fn size_rows(&self, via: bool) -> Option<(Size, Vec<(Size, &'static str)>)> {
        let unit = if self.units_mm { mm(1.0) as f64 } else { crate::view::NM_PER_MIL as f64 };
        let nm = |v: f64| (v * unit).round() as Coord;
        if via {
            let ((d, h), [min, pref, max]) = match (&self.live, &self.live_pair) {
                (Some(l), _) => (l.route().via(), l.route().via_limits()),
                (_, Some(l)) => (l.pair().via(), l.pair().via_limits()),
                _ if self.tool == super::tools::Tool::Via => self.via_pick_limits()?,
                _ => return None,
            };
            let now = Size::Via(d, h);
            let size = |(d, h): (Option<Coord>, Option<Coord>)| Some(Size::Via(d?, h?));
            let common = if self.units_mm { VIAS_MM } else { VIAS_MIL };
            return Some((now, rows([size(min), size(pref), size(max)], common.into_iter().map(|(d, h)| Size::Via(nm(d), nm(h))), now, |s| matches!(s, Size::Via(d, h) if within(d, min.0, max.0) && within(h, min.1, max.1)))));
        }
        let common = if self.units_mm { WIDTHS_MM } else { WIDTHS_MIL };
        if let Some(l) = &self.live_pair {
            // The gap in use with other widths, and the two the rule gives.
            let ((w, gap), [min, _, max], rule) = (l.pair().size(), l.pair().width_limits(), l.pair().rules());
            let now = Size::Pair(w, gap);
            let common = common.into_iter().map(|w| Size::Pair(nm(w), gap));
            return Some((now, rows([None, Some(Size::Pair(rule.width, rule.gap)), None], common, now, |s| matches!(s, Size::Pair(w, _) if within(w, min, max)))));
        }
        let r = self.live.as_ref()?.route();
        let now = Size::Width(r.width());
        let [min, pref, max] = r.width_limits();
        Some((now, rows([min, pref, max].map(|w| w.map(Size::Width)), common.into_iter().map(|w| Size::Width(nm(w))), now, |s| matches!(s, Size::Width(w) if within(w, min, max)))))
    }

    fn route_size_picked(&mut self, size: Size) {
        let now = self.size_rows(matches!(size, Size::Via(..))).map(|(now, _)| now);
        if now.is_some_and(|now| now != size) {
            self.route_size(size);
        }
    }

    /// The via size picked in Properties.
    pub(super) fn route_via_picked(&mut self, size: Size) {
        self.route_size_picked(size);
    }

    /// The width picked beside the Width box in Properties.
    pub(super) fn route_width_picked(&mut self, size: Size) {
        self.route_size_picked(size);
    }

    /// Carry on routing with row `i`, or None to keep the size.
    fn size_pick_done(&mut self, i: Option<usize>) {
        let Some(p) = self.picking().and_then(Option::take) else { return };
        if let Some((size, name)) = i.and_then(|i| p.rows.get(i)) {
            if self.tool == super::tools::Tool::Via && *name == "Rule preferred" {
                self.via_forget_picked();
                return;
            }
            self.route_size(*size);
        }
    }

    /// Carry on from the last click with `size`, and keep it for the next tracks.
    fn route_size(&mut self, size: Size) {
        if self.live_pair.is_some() {
            return self.pair_size(size);
        }
        let stop = match size {
            Size::Pair(..) => return,
            Size::Width(w) => {
                self.opts.width = format!("{}mm", w as f64 / 1e6);
                self.opts.width_set = true;
                format!("width:{w}")
            }
            Size::Via(d, h) => {
                self.opts.route_via = Some((d, h));
                self.opts.via_diameter = format!("{}mm", d as f64 / 1e6);
                self.opts.via_hole = format!("{}mm", h as f64 / 1e6);
                via_stop(d, h)
            }
        };
        match self.live.as_mut().map(|l| l.set_size(&stop)) {
            Some(Err(e)) => self.messages.push(e),
            Some(Ok(by)) => self.note_blocker(by),
            None => {}
        }
    }

    /// The width typed in Properties while routing: as picking it from the list.
    pub(super) fn route_width_typed(&mut self) {
        match len(&self.opts.width).filter(|w| *w > 0) {
            Some(w) if self.live.as_ref().is_some_and(|l| l.route().width() == w) => self.opts.width_set = true,
            Some(w) => self.route_size(Size::Width(w)),
            None => self.opts.width_set = false,
        }
    }

    /// One key while the list is open; true when the list took it.
    pub(super) fn size_pick_key(&mut self, key: &str) -> bool {
        let Some(p) = self.picking().and_then(Option::as_mut) else { return false };
        let n = p.rows.len();
        match key {
            "Up" | "ArrowUp" => p.sel = (p.sel + n - 1) % n,
            "Down" | "ArrowDown" => p.sel = (p.sel + 1) % n,
            "Enter" => {
                let i = p.sel;
                self.size_pick_done(Some(i));
            }
            "Esc" | "Escape" => self.size_pick_done(None),
            _ => {}
        }
        true
    }

    /// While the list is open it has the keyboard: true when it took this frame's keys.
    pub(super) fn size_pick_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.picked().is_none() {
            return false;
        }
        for name in super::via_pick::list_keys(ctx) {
            self.size_pick_key(name);
        }
        true
    }

    /// Draw the list beside the end of the track.
    pub(super) fn size_pick_popup(&mut self, ctx: &egui::Context, xf: &crate::view::Xf) {
        let units = self.units_mm;
        let Some(p) = self.picked() else { return };
        let mut chosen = None;
        super::via_pick::list_popup(ctx, "size_pick", xf.p(p.at), 170.0, |ui| chosen = size_list(ui, &p.rows, Some(p.sel), units));
        if chosen.is_some() {
            self.size_pick_done(chosen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DocKind, Shell, tools::Tool};
    use super::*;
    use coppercraft_model::geom::{Point, pt};
    use coppercraft_model::pcb;

    fn p(x: f64, y: f64) -> Point {
        pt(mm(x), mm(y))
    }

    /// Press `key` in a real frame, as the window delivers it (the key and the text it types).
    fn press(s: &mut Shell, ctx: &egui::Context, key: egui::Key, shift: bool) {
        let modifiers = egui::Modifiers { shift, ..Default::default() };
        let down = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let mut events = vec![down(true)];
        if key.name().len() == 1 {
            events.push(egui::Event::Text(if shift { key.name().into() } else { key.name().to_lowercase() }));
        }
        events.push(down(false));
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| s.handle_keys(ui.ctx()));
        out.textures_delta.clear();
    }

    /// Routing from (20, 20), clicked at (30, 20), the cursor at (40, 20).
    fn routing(ctx: &egui::Context) -> Shell {
        let mut s = Shell::new(ctx, None);
        s.set_keymap(super::super::keys::Keys::altium().base);
        s.home.active = false;
        s.units_mm = true;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.dispatch("pcb.route.interactive");
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 20.0));
        s.live_click(p(30.0, 20.0), None);
        s.live_move(p(40.0, 20.0));
        s
    }

    fn pick(s: &Shell) -> Option<&SizePick> {
        s.picked()
    }

    /// Move the selection to `want` with the arrow keys and press Enter.
    fn choose(s: &mut Shell, ctx: &egui::Context, want: Size) {
        let to = pick(s).expect("the list is open").rows.iter().position(|(x, _)| *x == want).unwrap_or_else(|| panic!("{want:?} is offered"));
        while pick(s).is_some_and(|k| k.sel != to) {
            press(s, ctx, egui::Key::ArrowDown, false);
        }
        press(s, ctx, egui::Key::Enter, false);
        assert!(pick(s).is_none(), "Enter closes the list");
    }

    fn widths(s: &Shell) -> Vec<(Coord, Coord)> {
        let mut v: Vec<_> = s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, width, .. } = i.kind { Some((a.x.min(b.x), width)) } else { None }).collect();
        v.sort();
        v
    }

    #[test]
    fn shift_w_while_routing_carries_on_with_the_picked_width() {
        let ctx = egui::Context::default();
        let mut s = routing(&ctx);
        let first = s.live.as_ref().unwrap().route().width();
        press(&mut s, &ctx, egui::Key::W, true);
        let k = pick(&s).expect("Shift+W opens the list");
        assert_eq!(k.rows[k.sel].0, Size::Width(first), "it starts on the width in use");
        // Esc keeps the width and the route.
        press(&mut s, &ctx, egui::Key::Escape, false);
        assert!(pick(&s).is_none() && s.live.as_ref().unwrap().route().width() == first);
        assert!(matches!(&s.tool, Tool::Route { points, .. } if !points.is_empty()), "Esc closed only the list");
        press(&mut s, &ctx, egui::Key::W, true);
        choose(&mut s, &ctx, Size::Width(mm(0.5)));
        // Backspace and a click after the choice keep the width; so does a new corner style.
        s.live_click(p(40.0, 20.0), None);
        s.live_move(p(45.0, 20.0));
        s.live_click(p(45.0, 20.0), None);
        press(&mut s, &ctx, egui::Key::Backspace, false);
        press(&mut s, &ctx, egui::Key::Space, true);
        s.live_finish();
        assert_eq!(widths(&s), [(mm(20.0), first), (mm(30.0), mm(0.5))], "{:?}", s.messages.last());
        // The next track starts at the chosen width.
        s.live_click(p(20.0, 30.0), None);
        assert_eq!(s.live.as_ref().unwrap().route().width(), mm(0.5));
    }

    #[test]
    fn shift_v_while_routing_sizes_the_next_vias() {
        let ctx = egui::Context::default();
        let mut s = routing(&ctx);
        press(&mut s, &ctx, egui::Key::V, true);
        choose(&mut s, &ctx, Size::Via(mm(0.8), mm(0.4)));
        s.route_layer_switch();
        s.live_move(p(50.0, 20.0));
        s.live_click(p(50.0, 20.0), None);
        s.live_finish();
        let vias = |s: &Shell| s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some((v.diameter, v.hole)) } else { None }).collect::<Vec<_>>();
        assert_eq!(vias(&s), [(mm(0.8), mm(0.4))], "{:?}", s.messages.last());
        // Kept for the next track too.
        s.active_layer = 0;
        s.live_click(p(20.0, 40.0), None);
        s.live_move(p(30.0, 40.0));
        s.route_layer_switch();
        s.live_finish();
        assert_eq!(vias(&s), [(mm(0.8), mm(0.4)); 2], "{:?}", s.messages.last());
    }

    #[test]
    fn a_via_while_routing_follows_the_routing_vias_rule() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.home.active = false;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.dispatch("pcb.route.interactive");
        s.session.run("rules.set", serde_json::json!({"board": 0, "name": "RoutingVias", "values": {"WIDTH": "0.5mm", "HOLEWIDTH": "0.3mm"}})).unwrap();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 20.0));
        s.route_layer_switch();
        s.live_move(p(40.0, 20.0));
        s.live_click(p(40.0, 20.0), None);
        s.live_finish();
        let vias: Vec<_> = s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some((v.diameter, v.hole)) } else { None }).collect();
        assert_eq!(vias, [(mm(0.5), mm(0.3))], "{:?}", s.messages.last());
    }

    /// The list holds the rule's sizes and only the common ones it allows, in the unit shown.
    #[test]
    fn the_width_list_keeps_to_the_rule() {
        let ctx = egui::Context::default();
        let mut s = routing(&ctx);
        s.live = None;
        s.session.run("rules.set", serde_json::json!({"board": 0, "name": "Width", "kind": "Width", "values": {"MINLIMIT": "0.2mm", "PREFEREDWIDTH": "0.33mm", "MAXLIMIT": "0.5mm"}})).unwrap();
        s.live_click(p(20.0, 30.0), None);
        s.size_pick_open(false);
        let rows = |s: &Shell| pick(s).unwrap().rows.iter().map(|(z, n)| (z.text(s.units_mm), *n)).collect::<Vec<_>>();
        let want = [("0.2mm", "Rule minimum"), ("0.25mm", ""), ("0.3mm", ""), ("0.33mm", "Rule preferred"), ("0.4mm", ""), ("0.5mm", "Rule maximum")];
        assert_eq!(rows(&s), want.map(|(a, b)| (a.to_string(), b)));
        s.units_mm = false;
        s.size_pick_open(false);
        assert!(rows(&s).contains(&("10mil".to_string(), "")), "{:?}", rows(&s));
    }

    /// The lines the open list paints, each split into its columns.
    fn painted(s: &mut Shell, ctx: &egui::Context) -> Vec<Vec<String>> {
        let xf = crate::view::Xf { screen: egui::pos2(100.0, 100.0), centre: egui::Pos2::ZERO, zoom: 0.1 };
        // The first frame only measures the popup.
        ctx.run_ui(Default::default(), |ui| s.size_pick_popup(ui.ctx(), &xf)).textures_delta.clear();
        let mut out = ctx.run_ui(Default::default(), |ui| s.size_pick_popup(ui.ctx(), &xf));
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some(t.galley.text().to_string()) } else { None });
        texts.map(|t| t.split("  ").map(str::trim).filter(|c| !c.is_empty()).map(String::from).collect()).collect()
    }

    /// Both lists show mm and mil under a header, the unit in use first; the size picked stays exact.
    #[test]
    fn the_lists_show_both_units() {
        let ctx = egui::Context::default();
        let mut s = routing(&ctx);
        let has = |s: &mut Shell, want: &[&str]| {
            let lines = painted(s, &ctx);
            assert!(lines.iter().any(|l| l == want), "{want:?} in {lines:?}");
        };
        s.size_pick_open(false);
        has(&mut s, &["mm", "mil"]);
        has(&mut s, &["0.5", "19.69"]);
        s.size_pick_open(true);
        has(&mut s, &["mm", "mil"]);
        has(&mut s, &["0.8 / 0.4", "31.5 / 15.75"]);
        s.units_mm = false;
        s.size_pick_open(true);
        has(&mut s, &["mil", "mm"]);
        has(&mut s, &["32 / 16", "0.813 / 0.406"]);
        s.size_pick_open(false);
        has(&mut s, &["20", "0.508"]);
        choose(&mut s, &ctx, Size::Width(508_000));
        assert_eq!(s.live.as_ref().unwrap().route().width(), 508_000);
    }

    /// The other routing keys, pressed in the middle of a route.
    #[test]
    fn the_routing_keys_work_during_a_route() {
        let ctx = egui::Context::default();
        let mut s = routing(&ctx);
        let (mode, corner) = (s.opts.route_mode, s.opts.corner);
        press(&mut s, &ctx, egui::Key::R, true);
        assert_ne!(s.opts.route_mode, mode, "Shift+R changes the conflict mode");
        press(&mut s, &ctx, egui::Key::Space, true);
        assert_ne!(s.opts.corner, corner, "Shift+Space changes the corner style");
        press(&mut s, &ctx, egui::Key::Tab, false);
        assert!(s.opts.paused, "Tab pauses for the Properties");
        assert!(s.live.is_some() && matches!(&s.tool, Tool::Route { points, .. } if !points.is_empty()), "the route is still in hand");
        press(&mut s, &ctx, egui::Key::Enter, false);
        assert!(!s.opts.paused && s.live.is_some(), "Enter carries on");
    }
}
