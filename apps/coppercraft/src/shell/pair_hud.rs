//! What interactive differential pair routing (live_pair.rs) shows: the copper following the
//! cursor, a readout beside it, the keys along the bottom, and Properties.

use super::Shell;
use super::route_draw::{draw_copper, draw_pushed, draw_stuck};
use super::panels::{len_number, len_text, with_unit};
use super::prop_rows::{self as rows, Shown};
use super::size_pick::Size;
use super::tools::{Tool, len};
use crate::view::{self, on_board};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_route::InteractivePair;
use egui::{Color32, FontId, Rect, Stroke, pos2, vec2};

const OK: Color32 = Color32::from_rgb(0x3C, 0xD0, 0x60);
const OFF: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x30);
const CORNER: Color32 = Color32::from_rgb(0x2E, 0x7B, 0xF6);
/// An impedance further than this from its target shows amber.
const OHMS: f64 = 0.02;

/// One line of the readout: a name, a value and its colour.
pub(super) type Line = (&'static str, String, Color32);

/// An impedance as "90", or "88.4" when it is not whole.
fn ohm(z: f64) -> String {
    let z = (z * 10.0).round() / 10.0;
    format!("{z}")
}

/// A dark box on the drawing.
fn panel(p: &egui::Painter, r: Rect) {
    p.rect(r, 4.0, Color32::from_black_alpha(215), Stroke::new(1.0, Color32::from_white_alpha(50)), egui::StrokeKind::Inside);
}

/// Why a route or a tuning click could not go on, in the middle of the drawing above `bottom`.
pub(super) fn refusal(p: &egui::Painter, bottom: f32, why: &str) {
    let area = super::docking::bar_area(p.clip_rect());
    let g = p.layout(why.to_string(), FontId::proportional(13.0), OFF, area.width() - 48.0);
    let r = Rect::from_center_size(pos2(area.center().x, bottom - g.size().y / 2.0), g.size() + vec2(24.0, 12.0));
    panel(p, r);
    p.galley(r.min + vec2(12.0, 6.0), g, OFF);
}

/// Where a box of `size` goes beside `c`, inside `clip`: below and to the right when that is
/// clear. It never covers `vias` while there is a place that does not, and leaves `faint` (the
/// free place offered) clear too when there is room.
fn box_beside(clip: Rect, c: egui::Pos2, size: egui::Vec2, vias: &[Rect], faint: &[Rect]) -> Rect {
    let keep = vias.iter().chain(faint).fold(Rect::from_min_max(c, c), |all, r| all.union(*r));
    let right = [c.x + 24.0, keep.right() + 12.0];
    let left = [c.x - 24.0 - size.x, keep.left() - 12.0 - size.x];
    let below = [c.y + 20.0, keep.bottom() + 12.0];
    let above = [c.y - 20.0 - size.y, keep.top() - 12.0 - size.y];
    let fits = |x: f32| x >= clip.left() + 4.0 && x + size.x <= clip.right();
    let high = |y: f32| y >= clip.top() + 4.0 && y + size.y <= clip.bottom() - 44.0;
    let x = if fits(right[0]) { right[0] } else { left[0] };
    let y = if high(below[0]) { below[0] } else { above[0] };
    let usual = Rect::from_min_size(pos2(x.max(clip.left() + 4.0), y.max(clip.top() + 4.0)), size);
    // Beside the pointer first, then out past everything to be left clear.
    let places: Vec<Rect> = [0, 1].into_iter().flat_map(|i| [(right[i], below[i]), (right[i], above[i]), (left[i], below[i]), (left[i], above[i])]).filter(|&(x, y)| fits(x) && high(y)).map(|(x, y)| Rect::from_min_size(pos2(x, y), size)).collect();
    let clear = |r: &Rect, off: &[Rect]| !off.iter().any(|o| o.intersects(*r));
    std::iter::once(usual).chain(places.iter().copied()).find(|r| clear(r, vias) && clear(r, faint)).or_else(|| std::iter::once(usual).chain(places.iter().copied()).find(|r| clear(r, vias))).unwrap_or(usual)
}

/// `lines` as a two-column box beside `c`, inside the drawing `clip`, off the `vias` on the
/// pointer and the `faint` place.
fn readout(p: &egui::Painter, clip: Rect, c: egui::Pos2, lines: &[Line], vias: &[Rect], faint: &[Rect]) {
    let font = FontId::proportional(13.0);
    let dim = Color32::from_gray(170);
    let made: Vec<_> = lines.iter().map(|(name, value, col)| (p.layout_no_wrap((*name).into(), font.clone(), dim), p.layout_no_wrap(value.clone(), font.clone(), *col), *col)).collect();
    let left = made.iter().map(|m| m.0.size().x).fold(0.0, f32::max);
    let right = made.iter().map(|m| m.1.size().x).fold(0.0, f32::max);
    let high = 20.0;
    let size = vec2(left + right + 40.0, high * lines.len() as f32 + 12.0);
    let r = box_beside(clip, c, size, vias, faint);
    panel(p, r);
    for (i, (name, value, col)) in made.into_iter().enumerate() {
        let top = r.top() + 6.0 + i as f32 * high + (high - name.size().y) / 2.0;
        p.galley(pos2(r.left() + 10.0, top), name, dim);
        p.galley(pos2(r.right() - 10.0 - value.size().x, top), value, col);
    }
}

/// Vias on the pointer that are not laid yet: grey while their tracks are still to come, red
/// where they cannot go, with what is in the way ringed. Vias that can go are drawn as copper.
const VIAS_WAITING: Color32 = Color32::from_gray(170);
const VIAS_FAINT: Color32 = Color32::from_rgba_premultiplied(40, 110, 55, 140);
const VIAS_REFUSED: Color32 = Color32::from_rgb(240, 80, 70);

fn draw_via_rings(p: &egui::Painter, xf: &view::Xf, (diameter, hole): (Coord, Coord), spots: [Point; 2], colour: Color32) {
    for at in spots {
        p.circle(xf.p(at), xf.len(diameter) / 2.0, colour.gamma_multiply(0.35), Stroke::new(1.5, on_board(colour)));
        p.circle_stroke(xf.p(at), xf.len(hole) / 2.0, Stroke::new(1.0, on_board(colour)));
    }
}

fn draw_riding(p: &egui::Painter, xf: &view::Xf, pair: &InteractivePair) {
    let Some((_, spots, blocked)) = pair.riding() else { return };
    let colour = match blocked {
        Some(_) => VIAS_REFUSED,
        None if !pair.ride_ready() => VIAS_WAITING,
        None => return,
    };
    let diameter = pair.via().0;
    draw_via_rings(p, xf, pair.via(), spots, colour);
    if let Some(b) = blocked {
        if let Some(r) = b.at {
            let r = Rect::from_two_pos(xf.p(r.min), xf.p(r.max)).expand(3.0);
            p.rect_stroke(r, 2.0, Stroke::new(2.0, on_board(VIAS_REFUSED)), egui::StrokeKind::Outside);
        }
        let above = xf.p(spots[0]).lerp(xf.p(spots[1]), 0.5) - vec2(0.0, xf.len(diameter) + 22.0);
        refusal(p, above.y, &b.why);
    }
}

impl Shell {
    fn pair_len(&self, nm: Coord) -> String {
        format!("{} {}", len_number(nm, self.units_mm), if self.units_mm { "mm" } else { "mil" })
    }

    /// What the readout by the cursor says, top to bottom.
    pub(super) fn pair_lines(&self) -> Vec<Line> {
        let Some(l) = &self.live_pair else { return vec![] };
        let n = &l.prop.numbers;
        let plain = Color32::from_gray(235);
        let of = |v: Coord, most: Option<Coord>| most.map_or_else(|| self.pair_len(v), |m| format!("{} of {}", len_number(v, self.units_mm), self.pair_len(m)));
        let within = |v: Coord, most: Option<Coord>| most.map_or(plain, |m| if v <= m { OK } else { OFF });
        let mut out = vec![match (n.impedance, n.target) {
            (Some(z), Some(t)) => ("Impedance", format!("{} of {} ohm", ohm(z), ohm(t)), if (z - t).abs() <= t * OHMS { OK } else { OFF }),
            (Some(z), None) => ("Impedance", format!("{} ohm", ohm(z)), plain),
            (None, Some(t)) => ("Impedance", format!("not known, {} ohm wanted", ohm(t)), OFF),
            (None, None) => ("Impedance", "not known here".into(), plain),
        }];
        let landing = l.pair().landing();
        if !landing {
            out.push(("Width / gap", format!("{} / {}", len_number(n.width, self.units_mm), self.pair_len(n.gap)), plain));
        }
        if let Some((spacing, by_hand)) = l.pair().ride_spacing() {
            let by = if by_hand { " by hand" } else { "" };
            out.push(("Via spacing", format!("{}{by}", self.pair_len(spacing)), plain));
        }
        out.push(("Length", self.pair_len(n.pos_length.max(n.neg_length)), plain));
        out.push(("Difference", of(n.difference, n.tolerance), within(n.difference, n.tolerance)));
        let over = n.apart_limit.is_some_and(|m| n.apart > m);
        if landing || over {
            out.push(("Apart at the ends", of(n.apart, n.apart_limit), if over { OFF } else { within(n.apart, n.apart_limit) }));
        }
        out
    }

    /// The keys that matter now, along the bottom of the drawing.
    pub(super) fn pair_keys(&self) -> Vec<(String, &'static str)> {
        let key = |c: &str| self.keys.column(c, self.context(), None).unwrap_or_default().replace("SPACE", "Space").replace("PLUS", "+");
        let back = || ("Backspace".to_string(), "undo corner");
        let keys = match &self.live_pair {
            None => vec![("Click".into(), "a pad, via or track end of the pair"), (key("pcb.route.cycle_conflict_mode"), "conflicts"), ("Tab".into(), "properties"), ("Esc".into(), "leave")],
            Some(l) if l.pair().riding().is_some() => vec![
                ("Click".into(), "place the vias"),
                (key("edit.rotate"), "turn the vias"),
                (format!("{} {}", key("pcb.route.via_spacing_narrower"), key("pcb.route.via_spacing_wider")).replace("OpenBracket", "[").replace("CloseBracket", "]"), "via spacing"),
                (format!("{} {}", key("view.switch_layer.next_layer"), key("view.switch_layer.previous_layer")), "change layer"),
                ("Backspace".into(), "take the vias off"),
                ("Esc".into(), "take the vias off"),
            ],
            Some(l) if l.pair().landing() => vec![("Click".into(), "finish on the pads"), back(), ("Esc".into(), "stop here, keep the copper")],
            Some(_) => vec![
                ("Click".into(), "place corner"),
                (key("edit.rotate"), "flip corner"),
                (key("pcb.route.cycle_conflict_mode"), "conflicts"),
                (format!("{} {}", key("view.switch_layer.next_layer"), key("view.switch_layer.previous_layer")), "change layer"),
                (key("pcb.route.choose_width"), "size"),
                back(),
                ("Esc".into(), "stop here"),
            ],
        };
        keys.into_iter().filter(|(k, _)| !k.trim().is_empty()).collect()
    }

    fn pair_key_bar(&self, p: &egui::Painter) {
        let (bold, dim) = (Color32::WHITE, Color32::from_gray(175));
        let mut job = egui::text::LayoutJob::default();
        for (i, (key, what)) in self.pair_keys().into_iter().enumerate() {
            let format = |color| egui::TextFormat { font_id: FontId::proportional(12.5), color, ..Default::default() };
            job.append(&key, if i > 0 { 18.0 } else { 0.0 }, format(bold));
            job.append(what, 6.0, format(dim));
        }
        let area = super::docking::bar_area(p.clip_rect());
        job.wrap.max_width = area.width() - 32.0;
        let g = p.layout_job(job);
        let r = Rect::from_center_size(pos2(area.center().x, area.bottom() - 16.0 - g.size().y / 2.0), g.size() + vec2(24.0, 12.0));
        panel(p, r);
        p.galley(r.min + vec2(12.0, 6.0), g, dim);
        if let Some(why) = &self.opts.pair.refused {
            refusal(p, r.top() - 8.0, why);
        }
    }

    /// The pair so far, darker from the last corner to the cursor, with the readout and the keys.
    pub(super) fn pair_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) {
        let c = xf.p(at);
        if let Some(l) = &self.live_pair {
            let n = self.copper_count();
            // Where the two run apart is marked under the copper.
            for s in &l.prop.apart {
                let halo = Stroke::new(xf.len(s.width).max(1.5) + 6.0, on_board(OFF).gamma_multiply(0.55));
                p.line_segment([xf.p(s.a), xf.p(s.b)], halo);
            }
            for side in [&l.prop.pos, &l.prop.neg].into_iter().chain(&l.prop.ground) {
                draw_copper(p, xf, n, side, |c| c.lerp_to_gamma(Color32::BLACK, 0.4));
            }
            for side in [&l.placed.pos, &l.placed.neg] {
                draw_copper(p, xf, n, side, |c| c);
            }
            draw_pushed(p, xf, &l.prop.pos.moved);
            draw_riding(p, xf, l.pair());
            if let Some(spots) = l.faint_vias() {
                draw_via_rings(p, xf, l.pair().via(), spots, VIAS_FAINT);
            }
            for q in l.pair().corners() {
                p.rect(Rect::from_center_size(xf.p(q), vec2(7.0, 7.0)), 0.0, Color32::WHITE, Stroke::new(1.5, on_board(CORNER)), egui::StrokeKind::Middle);
            }
            if !l.prop.reached {
                draw_stuck(p, xf.p(l.prop.end));
            }
            if !self.opts.paused {
                let round = |spots: [Point; 2]| spots.map(|at| Rect::from_center_size(xf.p(at), egui::Vec2::splat(xf.len(l.pair().via().0))).expand(4.0));
                // Both vias, and the pill a key has just put up.
                let mut vias: Vec<_> = l.pair().riding().map_or(vec![], |(_, spots, _)| round(spots).to_vec());
                vias.extend(self.keys.pill.map(|r| r.expand(4.0)));
                let faint = l.faint_vias().map(round);
                readout(p, super::docking::bar_area(p.clip_rect()), c, &self.pair_lines(), &vias, faint.as_ref().map_or(&[], |f| f));
            }
        }
        for (a, b) in [(vec2(-9.0, 0.0), vec2(9.0, 0.0)), (vec2(0.0, -9.0), vec2(0.0, 9.0))] {
            p.line_segment([c + a, c + b], Stroke::new(1.0, on_board(Color32::WHITE)));
        }
        self.pair_key_bar(p);
    }

    /// Properties while a pair is routed. False when the tool is not this one.
    pub(super) fn pair_props(&mut self, ui: &mut egui::Ui) -> bool {
        if self.tool != Tool::Pair {
            return false;
        }
        rows::body(ui, |ui| {
            match self.live_pair.as_ref().map(|l| (l.pair().pair().name.clone(), l.prop.numbers.target)) {
                None => {
                    rows::header(ui, "Differential pair", "Click a pad, via or track end of the pair to start", None);
                }
                Some((name, target)) => {
                    let under = target.map_or_else(|| name.clone(), |z| format!("{name}, {} ohm differential", ohm(z)));
                    rows::header(ui, "Routing pair", &under, None);
                    rows::section(ui, |ui| self.pair_size_props(ui));
                }
            }
            rows::section(ui, |ui| self.route_style_props(ui));
            rows::section(ui, |ui| self.pair_way_props(ui));
        });
        true
    }

    /// Layer, size, width and gap.
    fn pair_size_props(&mut self, ui: &mut egui::Ui) {
        let (now, layers) = self.route_layers();
        self.route_layer_props(ui, "The pair changes layer with two vias at the cursor");
        let Some(l) = &self.live_pair else { return };
        let ((width, gap), rule, typed) = (l.pair().size(), l.pair().rules(), l.pair().options().width.is_some() || l.pair().options().gap.is_some());
        let numbers = l.prop.numbers;
        let from = if rule.target.is_some() { "From impedance profile" } else { "From the rule" };
        let sizes = self.size_rows(false).map_or(vec![], |(_, r)| r);
        let mut pick = None;
        rows::row(ui, "Size", "Width and gap, from here on", |ui| {
            let wide = ui.available_width();
            rows::dropdown(ui, wide, if typed { "Typed here" } else { from }, |ui| {
                if ui.selectable_label(!typed, from).clicked() {
                    pick = Some(Size::Pair(rule.width, rule.gap));
                }
                for (size, _) in &sizes {
                    if ui.selectable_label(typed && *size == Size::Pair(width, gap), size.text(self.units_mm)).clicked() {
                        pick = Some(*size);
                    }
                }
            });
        });
        if let Some(s) = pick {
            self.pair_size(s);
        }
        for (label, id, v) in [("Width", "width", width), ("Gap", "gap", gap)] {
            if let Some(v) = self.pair_field(ui, label, id, Some(v), "") {
                self.pair_set(&format!("{id}:{v}"));
            }
        }
        let on = layers.iter().find(|l| Some(l.0) == now).map_or("this layer", |l| l.1);
        let say = match (numbers.impedance, numbers.target) {
            (Some(z), Some(_)) if !typed && rule.solved => format!("Solved from the layer stack: {} ohm on {on}.", ohm(z)),
            (Some(z), _) => format!("This width and gap give {} ohm on {on}.", ohm(z)),
            _ => format!("The layer stack does not say what this gives on {on} (Design > Layer Stack Manager)."),
        };
        rows::note(ui, &say);
    }

    /// A length to type; empty (where `now` may be None) goes back to `hint`.
    fn pair_field(&self, ui: &mut egui::Ui, label: &str, id: &str, now: Option<Coord>, hint: &str) -> Option<String> {
        let mm = self.units_mm;
        let value = now.map(|v| len_number(v, mm)).unwrap_or_default();
        rows::row(ui, label, "", |ui| {
            let wide = ui.available_width();
            rows::field(ui, ("pair", id), wide, Shown { value: &value, hint, unit: if mm { "mm" } else { "mil" } })
        })
        .map(|t| if t.trim().is_empty() { "rule".into() } else { with_unit(&t, mm) })
    }

    /// The vias of layer changes, and where the two tracks join.
    fn pair_way_props(&mut self, ui: &mut egui::Ui) {
        let (mm, kept) = (self.units_mm, self.opts.pair.clone());
        self.route_via_props(ui, kept.via);
        let spacing = self.live_pair.as_ref().map(|l| len_text(l.pair().via_spacing(), mm));
        for (label, id, now, hint) in [("Via spacing", "via_spacing", kept.spacing, spacing.as_deref().unwrap_or("closest")), ("Join after", "gather", kept.gather, "nearest")] {
            let Some(v) = self.pair_field(ui, label, id, now, hint) else { continue };
            let n = if v == "rule" { None } else { len(&v).filter(|n| *n > 0) };
            if n.is_none() && v != "rule" {
                self.messages.push(format!("`{v}` is not a length (type a number, or empty the box for the default)"));
                continue;
            }
            if id == "gather" { self.opts.pair.gather = n } else { self.opts.pair.spacing = n }
            self.pair_set(&format!("{id}:{}", n.map_or("rule".into(), |n| n.to_string())));
        }
        rows::note(ui, "Via spacing is centre to centre. Join after is how far from the pads the two tracks come together.");
        if let Some(on) = rows::toggle(ui, "Ground vias at layer changes", "A ground via beside each via, for the return current", kept.ground) {
            self.opts.pair.ground = on;
            self.pair_set(if on { "ground_vias:on" } else { "ground_vias:off" });
        }
    }
}

#[cfg(test)]
mod box_tests {
    use super::*;

    #[test]
    fn the_numbers_box_keeps_off_the_riding_vias() {
        let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0));
        let size = vec2(200.0, 150.0);
        let c = pos2(400.0, 300.0);
        let usual = box_beside(clip, c, size, &[], &[]);
        assert_eq!(usual.min, pos2(424.0, 320.0));
        // A via below and to the right, and a faint place above and to the right.
        let via = [Rect::from_center_size(pos2(440.0, 340.0), vec2(40.0, 40.0))];
        let faint = [Rect::from_center_size(pos2(440.0, 250.0), vec2(40.0, 40.0))];
        let r = box_beside(clip, c, size, &via, &faint);
        assert!(!r.intersects(via[0]) && !r.intersects(faint[0]) && clip.contains_rect(r), "{r:?}");
        // No room to keep off both: the via still wins.
        let wide = [Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 300.0))];
        let r = box_beside(clip, c, size, &via, &wide);
        assert!(!r.intersects(via[0]), "{r:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::panels::len_number;
    use super::super::tools::len;
    use super::super::Shell;
    use coppercraft_model::geom::Coord;

    fn pass(ctx: &egui::Context, s: &Shell, now: Coord, got: &mut Option<String>, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        super::super::popout::fake::pass(ctx, events, |ui| {
            if let Some(typed) = s.pair_field(ui, "Width", "width", Some(now), "") {
                *got = Some(typed);
            }
        })
        .0
    }

    #[test]
    fn pair_lengths_show_and_take_the_boards_unit() {
        for mm in [false, true] {
            let ctx = egui::Context::default();
            let mut s = Shell::new(&ctx, None);
            s.units_mm = mm;
            let mut got = None;
            let shown = pass(&ctx, &s, 250_000, &mut got, vec![]);
            let unit = if mm { "mm" } else { "mil" };
            assert!(shown.iter().any(|(t, _)| t == &len_number(250_000, mm)), "{shown:?}");
            assert!(shown.iter().any(|(t, _)| t == unit), "the row shows its unit: {shown:?}");
            let at = shown.iter().find(|(t, _)| t == &len_number(250_000, mm)).unwrap().1.center();
            for events in super::super::popout::fake::click(at) {
                pass(&ctx, &s, 250_000, &mut got, events);
            }
            let all = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
            let other = if mm { "10mil" } else { "0.3mm" };
            pass(&ctx, &s, 250_000, &mut got, vec![all, egui::Event::Text(other.into())]);
            let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            pass(&ctx, &s, 250_000, &mut got, vec![key(true)]);
            pass(&ctx, &s, 250_000, &mut got, vec![key(false)]);
            let want = if mm { 254_000 } else { 300_000 };
            assert_eq!(got.as_deref().and_then(len), Some(want), "the typed length is taken: {got:?}");
            let shown = pass(&ctx, &s, want, &mut got, vec![]);
            assert!(shown.iter().any(|(t, _)| t == &len_number(want, mm)), "then shown in the board's unit: {shown:?}");
        }
    }
}
