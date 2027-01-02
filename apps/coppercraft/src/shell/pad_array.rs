//! Place > Pad Array on a board: a dialog for a row, grid or circle of free pads, then a click
//! where the first pad (or the circle's centre) goes, with the pads previewed under the cursor.
//! Placing runs pcb.place.pad_array. In a footprint tab the same menu item places pads in the
//! footprint instead (shell/libdoc.rs).
//! Dev (COPPERCRAFT_CLICKS): `pa:count=4`, `pa:circle=on`, `pa:name=TP1`, `pa:net=GND` and so on fill the dialog,
//! `pa:place` presses Place.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::part_wizard::{fit, mils};
use super::prop_rows::{dropdown_in, entry, note, segmented_in, toggle};
use super::tools::{Click, Tool};
use super::{DocKind, Shell};
use crate::view;
use coppercraft_engine::commands::pad_array::{layout, next_number};
use coppercraft_model::geom::Point;
use coppercraft_model::{outline, pcb};
use egui::{Align, Align2, Color32, FontId, Layout, Sense, Shape, Stroke, Ui, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

/// The dialog's settings, kept between uses.
pub struct PadArray {
    pub open: bool,
    circle: bool,
    count: String,
    /// Along the row, or "x, y".
    pitch: String,
    rows: String,
    /// Down to the next row, or "x, y".
    row_pitch: String,
    radius: String,
    from: String,
    step: String,
    turn: bool,
    /// The first pad's name: letters and a number. With no number, the next free one.
    name: String,
    /// One length, or "x, y".
    size: String,
    hole: String,
    shape: &'static str,
    net: Option<String>,
    known: Option<Known>,
}

/// What the window reads off the board, kept until the project or the prefix changes.
struct Known {
    of: (u64, usize, String),
    nets: Vec<String>,
    next: u64,
}

impl Default for PadArray {
    fn default() -> Self {
        let s = |v: &str| v.to_string();
        Self { open: false, circle: false, count: s("5"), pitch: s("2.54mm"), rows: s("1"), row_pitch: s("2.54mm"), radius: s("5mm"), from: s("0"), step: String::new(), turn: true, name: s("TP"), size: s("1.6mm"), hole: s("0.8mm"), shape: "round", net: None, known: None }
    }
}

const SHAPES: [(&str, &str, pcb::PadShape); 4] = [("round", "Round", pcb::PadShape::Round), ("rect", "Rectangle", pcb::PadShape::Rect), ("octagon", "Octagon", pcb::PadShape::Octagon), ("roundrect", "Rounded Rectangle", pcb::PadShape::RoundRect(25))];

/// The size of a box in the form, and of the preview beside it.
const BOX: egui::Vec2 = vec2(118.0, 28.0);
const PREVIEW: egui::Vec2 = vec2(302.0, 290.0);

/// A length field: a bare number is in the editor's units.
fn length(s: &str, mm: bool) -> Value {
    let t = s.trim();
    match t.parse::<f64>() {
        Ok(v) => json!(format!("{v}{}", if mm { "mm" } else { "mil" })),
        Err(_) => json!(t),
    }
}

/// "2.54mm" is one length; "2.54mm, 1mm" and "2.54mm 1mm" are two, across and up. "1,27" stays
/// one text, which is then refused: it is 1.27 to many people, not 1 across and 27 up.
pub(super) fn pair(s: &str) -> (&str, Option<&str>) {
    let s = s.trim();
    if let Some((x, y)) = s.split_once(',') {
        if x.ends_with(|c: char| c.is_ascii_digit()) && !x.contains('.') && y.starts_with(|c: char| c.is_ascii_digit()) {
            return (s, None);
        }
        return (x.trim(), Some(y.trim()));
    }
    match s.split_once(char::is_whitespace) {
        Some((x, y)) if y.trim_start().starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c)) => (x, Some(y.trim())),
        _ => (s, None),
    }
}

/// "TP7" is TP from 7 on, "TP" is TP from the next free number.
fn split_name(s: &str) -> (&str, Option<u64>) {
    let s = s.trim();
    let prefix = s.trim_end_matches(|c: char| c.is_ascii_digit());
    match s[prefix.len()..].parse() {
        Ok(n) => (prefix, Some(n)),
        Err(_) => (s, None),
    }
}

impl PadArray {
    fn size(&self) -> (&str, &str) {
        let (x, y) = pair(&self.size);
        (x, y.unwrap_or(x))
    }

    fn has_hole(&self) -> bool {
        !self.hole.trim().is_empty() && self.hole.trim().parse::<f64>() != Ok(0.0)
    }

    /// The first box that cannot be read: its label and what to type.
    fn wrong(&self, mm: bool) -> Option<(&'static str, String)> {
        let whole = |s: &str| s.trim().parse::<usize>().is_ok_and(|n| n > 0);
        let angle = |s: &str| s.trim().parse::<f64>().is_ok_and(f64::is_finite);
        let nm = |s: &str| length(s, mm).as_str().and_then(super::tools::len);
        let both = |s: &str| {
            let (x, y) = pair(s);
            nm(x).is_some() && y.is_none_or(|y| nm(y).is_some())
        };
        let (w, h) = self.size();
        let count = if self.circle { "Pads" } else { "Pads in a row" };
        let number = |label, s: &str| (label, format!("{label}: `{}` is not a whole number above 0", s.trim()));
        let len = |label, s: &str| (label, format!("{label}: `{}` is not a length such as 2.54mm or 100mil", s.trim()));
        if !whole(&self.count) {
            return Some(number(count, &self.count));
        }
        if self.circle {
            if nm(&self.radius).is_none_or(|r| r <= 0) {
                return Some(len("Radius", &self.radius));
            }
            if !(angle(&self.from) && (self.step.trim().is_empty() || angle(&self.step))) {
                return Some(("First angle, step", "First angle, step: give degrees, such as 90".into()));
            }
        } else {
            if !both(&self.pitch) {
                return Some(len("Pitch", &self.pitch));
            }
            if !whole(&self.rows) {
                return Some(number("Rows", &self.rows));
            }
            if self.rows.trim() != "1" && !both(&self.row_pitch) {
                return Some(len("Row pitch", &self.row_pitch));
            }
        }
        if [w, h].into_iter().any(|s| nm(s).is_none_or(|n| n <= 0)) {
            return Some(len("Pad size", &self.size));
        }
        (self.has_hole() && nm(&self.hole).is_none_or(|n| n <= 0)).then(|| len("Hole", &self.hole))
    }

    /// The pads from 0, 0 on, named from `next` when the name has no number.
    fn pads(&self, mm: bool, next: u64) -> Result<Vec<pcb::Pad>, String> {
        if let Some((_, why)) = self.wrong(mm) {
            return Err(why);
        }
        let nm = |s: &str| length(s, mm).as_str().and_then(super::tools::len).unwrap_or_default();
        let (w, h) = self.size();
        let size = Point { x: nm(w), y: nm(h) };
        let shape = SHAPES.iter().find(|s| s.0 == self.shape).map_or(pcb::PadShape::Round, |s| s.2);
        let hole = self.has_hole().then(|| pcb::Hole { diameter: nm(&self.hole), slot: None, plated: true });
        let (prefix, first) = split_name(&self.name);
        let spots = layout(&self.params(0, Point::ZERO, mm)).map_err(|e| e.to_string())?;
        let layer = if hole.is_some() { pcb::Layer::MultiLayer } else { pcb::Layer::Copper(0) };
        Ok((first.unwrap_or(next)..).zip(spots).map(|(n, (at, angle))| pcb::Pad { name: format!("{prefix}{n}"), at, angle, layer, shape, size, bottom: None, mid: None, expansion: Default::default(), hole: hole.clone(), net: None }).collect())
    }

    /// pcb.place.pad_array's params with the first pad (or the centre) at `at`.
    fn params(&self, board: usize, at: Point, mm: bool) -> Value {
        let n = |s: &str, d: f64| s.trim().parse::<f64>().unwrap_or(d);
        let (w, h) = self.size();
        let (prefix, first) = split_name(&self.name);
        let mut p = json!({"board": board, "at": [at.x, at.y], "count": n(&self.count, 1.0).max(1.0) as usize, "size": [length(w, mm), length(h, mm)], "shape": self.shape, "prefix": prefix, "net": self.net});
        if self.circle {
            p["radius"] = length(&self.radius, mm);
            p["from"] = json!(n(&self.from, 0.0));
            p["turn"] = json!(self.turn);
            if let Ok(step) = self.step.trim().parse::<f64>() {
                p["step"] = json!(step);
            }
        } else {
            let (x, y) = pair(&self.pitch);
            p["pitch"] = json!([length(x, mm), length(y.unwrap_or("0mm"), mm)]);
            let rows = n(&self.rows, 1.0).max(1.0) as usize;
            if rows > 1 {
                p["rows"] = json!(rows);
                p["row_pitch"] = match pair(&self.row_pitch) {
                    (x, Some(y)) => json!([length(x, mm), length(y, mm)]),
                    // Rows read down the board, as the lines of a page do.
                    (y, None) => json!(["0mm", length(&y.strip_prefix('-').map_or_else(|| format!("-{y}"), str::to_string), mm)]),
                };
            }
        }
        if let Some(first) = first {
            p["first"] = json!(first);
        }
        if self.has_hole() {
            p["hole"] = length(&self.hole, mm);
        }
        p
    }
}

impl Shell {
    /// Place > Pad Array on a board opens the dialog; false for anything else.
    pub(super) fn pad_array_command(&mut self, command: &str) -> bool {
        if command != "pcb.place.pad_array" || self.kind() != DocKind::Pcb || self.board_index().is_none() {
            return false;
        }
        self.pad_array.open = true;
        true
    }

    /// The placing click: put the array down and go back to selecting. Right click goes back to
    /// the dialog.
    pub(super) fn pad_array_click(&mut self, at: Point, click: Click) -> bool {
        if self.tool != Tool::PadArray {
            return false;
        }
        let Some(b) = self.board_index() else { return false };
        match click {
            Click::Right => {
                self.tool = Tool::Select;
                self.pad_array.open = true;
            }
            Click::Left => {
                let p = self.pad_array.params(b, at, self.units_mm);
                self.engine_job("pcb.place.pad_array", p, |shell, placed| {
                    if placed.is_some() {
                        shell.tool = Tool::Select;
                    }
                });
            }
            _ => {}
        }
        true
    }

    /// The pads where they would go, under the cursor.
    pub(super) fn pad_array_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        if self.tool != Tool::PadArray {
            return false;
        }
        let Some(b) = self.board_index() else { return false };
        let ink = view::on_board(Color32::from_rgb(120, 170, 255));
        let font = egui::FontId::proportional(11.0);
        let a = &self.pad_array;
        let params = a.params(b, at, self.units_mm);
        let size = |k: usize| xf.len(super::tools::len(params["size"][k].as_str().unwrap_or_default()).unwrap_or(1_600_000)) / 2.0;
        let (w, h) = (size(0), size(1));
        match layout(&params) {
            Ok(spots) => {
                if a.circle {
                    p.circle_stroke(xf.p(at), xf.p(spots[0].0).distance(xf.p(at)), Stroke::new(1.0, ink.gamma_multiply(0.5)));
                }
                for (k, (q, angle)) in spots.iter().enumerate() {
                    let c = xf.p(*q);
                    let stroke = Stroke::new(if k == 0 { 2.0 } else { 1.2 }, ink);
                    if a.shape == "round" && (w - h).abs() < 0.01 {
                        p.circle_stroke(c, w, stroke);
                    } else {
                        // A turned rectangle; the screen's y runs down.
                        let (s, co) = (-angle.to_radians() as f32).sin_cos();
                        let turn = |x: f32, y: f32| c + egui::vec2(x * co - y * s, x * s + y * co);
                        let pts = vec![turn(-w, -h), turn(w, -h), turn(w, h), turn(-w, h)];
                        p.add(egui::Shape::closed_line(pts, stroke));
                    }
                }
                let text = format!("Pad Array: {} pads, click where {} goes (right click: back to the dialog)", spots.len(), if a.circle { "the centre" } else { "the first pad" });
                p.text(xf.p(at) + egui::vec2(12.0, 12.0), egui::Align2::LEFT_TOP, text, font, ink);
            }
            Err(e) => {
                p.text(xf.p(at) + egui::vec2(12.0, 12.0), egui::Align2::LEFT_TOP, e.to_string(), font, view::on_board(Color32::from_rgb(240, 110, 100)));
            }
        }
        true
    }

    /// Screenshot hooks: `pa:<field>=<value>` fills the dialog, `pa:place` presses Place.
    pub(super) fn pad_array_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("pa:") else { return false };
        let a = &mut self.pad_array;
        if c == "place" {
            a.open = false;
            self.tool = Tool::PadArray;
            return true;
        }
        let Some((k, v)) = c.split_once('=') else { return true };
        let v = v.trim().to_string();
        match k {
            "circle" => a.circle = v == "on",
            "turn" => a.turn = v == "on",
            "count" => a.count = v,
            "pitch" => a.pitch = v,
            "rows" => a.rows = v,
            "row_pitch" => a.row_pitch = v,
            "radius" => a.radius = v,
            "from" => a.from = v,
            "step" => a.step = v,
            "name" => a.name = v,
            "size" => a.size = v,
            "hole" => a.hole = v,
            "shape" => a.shape = SHAPES.into_iter().find(|s| s.0 == v).map_or("round", |s| s.0),
            "net" => a.net = Some(v).filter(|n| !n.is_empty()),
            _ => {}
        }
        true
    }

    pub(super) fn pad_array_window(&mut self, ctx: &egui::Context) {
        if !self.pad_array.open {
            return;
        }
        let Some(b) = self.board_index() else {
            self.pad_array.open = false;
            return;
        };
        let mm = self.units_mm;
        let a = &mut self.pad_array;
        let of = (self.session.project_generation(), b, split_name(&a.name).0.to_string());
        let known = match a.known.take().filter(|k| k.of == of) {
            Some(k) => k,
            None => {
                let board = &self.session.project.boards[b];
                Known { nets: board.nets.iter().map(|n| n.name.clone()).collect(), next: next_number(board, &of.2), of }
            }
        };
        let pads = a.pads(mm, known.next);
        let main = match &pads {
            Ok(p) if p.len() == 1 => "Place 1 Pad".to_string(),
            Ok(p) => format!("Place {} Pads", p.len()),
            Err(_) => "Place Pads".into(),
        };
        let (mut cancel, mut place) = (false, false);
        let shown = Popup { id: "pad_array", title: "Pad Array", subtitle: "", size: Size::Medium }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = vec2(16.0, 7.0);
                    let form = vec2(ui.available_width() - PREVIEW.x - 16.0, 0.0);
                    ui.allocate_ui_with_layout(form, Layout::top_down(Align::Min), |ui| a.form(ui, mm, &known.nets));
                    ui.vertical(|ui| {
                        ui.set_width(PREVIEW.x);
                        a.preview(ui, mm, pads.as_deref().unwrap_or_default());
                    });
                });
            }
            Part::Buttons => {
                place |= main_button(ui, &main, pads.is_ok()).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {
                match &pads {
                    Ok(_) => ui.label("Click the board to place it."),
                    Err(why) => ui.add(egui::Label::new(egui::RichText::new(why).color(Tokens::get().error)).truncate()),
                };
            }
        });
        a.known = Some(known);
        if place || (shown.enter && pads.is_ok()) {
            self.pad_array.open = false;
            self.tool = Tool::PadArray;
        } else if cancel || shown.close {
            self.pad_array.open = false;
        }
    }
}

/// A label with its control at the right.
fn row(ui: &mut Ui, label: &str, tip: &str, add: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), BOX.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let words = egui::RichText::new(label).size(13.0).color(Tokens::get().text_dim);
            let r = ui.add(egui::Label::new(words).truncate());
            if !tip.is_empty() {
                r.on_hover_text(tip);
            }
        });
    });
}

impl PadArray {
    fn form(&mut self, ui: &mut Ui, mm: bool, nets: &[String]) {
        if let Some(circle) = segmented_in(ui, vec2(ui.available_width(), 30.0), self.circle, &[(false, "Rows", "Pads in a row, or rows of them"), (true, "Circle", "Pads round a centre")]) {
            self.circle = circle;
        }
        let wrong = self.wrong(mm).map(|w| w.0);
        let text = |ui: &mut Ui, label: &str, tip: &str, hint: &str, s: &mut String| {
            row(ui, label, tip, |ui| drop(entry(ui, BOX, s, hint, wrong == Some(label))));
        };
        if self.circle {
            text(ui, "Pads", "", "5", &mut self.count);
            text(ui, "Radius", "From the centre to the middle of each pad", "5mm", &mut self.radius);
            let label = "First angle, step";
            row(ui, label, "In degrees, counter-clockwise from the right. With no step the pads go evenly all round.", |ui| {
                let half = vec2((BOX.x - 8.0) / 2.0, BOX.y);
                entry(ui, half, &mut self.step, "even", wrong == Some(label));
                entry(ui, half, &mut self.from, "0", wrong == Some(label));
            });
            if let Some(on) = toggle(ui, "Turn the pads with the circle", "", self.turn) {
                self.turn = on;
            }
        } else {
            text(ui, "Pads in a row", "", "5", &mut self.count);
            text(ui, "Pitch", "From one pad to the next along the row. Two lengths, as 2.54mm, 1mm, go across and up.", "2.54mm", &mut self.pitch);
            text(ui, "Rows", "", "1", &mut self.rows);
            text(ui, "Row pitch", "From one row down to the next. Two lengths, as 1.27mm, -2.54mm, go across and up.", "2.54mm", &mut self.row_pitch);
        }
        text(ui, "First name", "The pads count on from its number. With no number they start at the next free one.", "TP", &mut self.name);
        text(ui, "Pad size", "One length, or width and height as 1.6mm, 2mm", "1.6mm", &mut self.size);
        text(ui, "Hole", "Empty for a surface pad", "none", &mut self.hole);
        row(ui, "Shape", "", |ui| {
            let now = SHAPES.iter().find(|s| s.0 == self.shape).map_or("", |s| s.1);
            dropdown_in(ui, BOX, now, |ui| {
                for (key, name, _) in SHAPES {
                    ui.selectable_value(&mut self.shape, key, name);
                }
            });
        });
        row(ui, "Net", "", |ui| {
            const NONE: &str = "No Net";
            let now = self.net.clone();
            dropdown_in(ui, BOX, now.as_deref().unwrap_or(NONE), |ui| {
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    ui.selectable_value(&mut self.net, None, NONE);
                    for n in nets {
                        ui.selectable_value(&mut self.net, Some(n.clone()), n);
                    }
                });
            });
            if let Some(n) = super::net_pick::button(ui, "pad_array_net") {
                self.net = Some(n);
            }
        });
    }

    /// The pads as they will lie, with their overall size under them.
    fn preview(&self, ui: &mut Ui, mm: bool, pads: &[pcb::Pad]) {
        let (rect, _) = ui.allocate_exact_size(PREVIEW, Sense::hover());
        let p = ui.painter_at(rect);
        let ground = Color32::from_rgb(0x16, 0x18, 0x1d);
        p.rect_filled(rect, 7.0, ground);
        let rings: Vec<outline::Ring> = pads.iter().flat_map(|pad| view::kind_outline(&pcb::Kind::Pad(pad.clone()), 0).unwrap_or_default().into_iter().next()).collect();
        let all: coppercraft_model::geom::Rect = rings.iter().flatten().copied().collect();
        if rings.is_empty() {
            return;
        }
        let (lo, hi) = (mils(all.min), mils(all.max));
        let xf = fit(rect.shrink(8.0), lo, hi);
        // One size for every name, small enough for the longest; none when that is too small to read.
        let room = |size: f32| pads.iter().all(|pad| {
            let words = p.layout_no_wrap(pad.name.clone(), FontId::proportional(size), Color32::WHITE).size();
            words.x <= xf.len(pad.size.x) && words.y <= xf.len(pad.size.y) + 4.0
        });
        let font = [11.0, 9.0, 7.0].into_iter().find(|size| room(*size));
        for (pad, ring) in pads.iter().zip(&rings) {
            p.add(Shape::convex_polygon(ring.iter().map(|q| xf.p(*q)).collect(), Color32::from_gray(0x9a), Stroke::NONE));
            if let Some(h) = &pad.hole {
                p.circle_filled(xf.p(pad.at), xf.len(h.diameter) / 2.0, ground);
            }
            if let Some(size) = font {
                p.text(xf.p(pad.at), Align2::CENTER_CENTER, &pad.name, FontId::proportional(size), Color32::WHITE);
            }
        }
        let show = |nm| super::panels::len_number(nm, mm);
        let count = if pads.len() == 1 { "1 pad".to_string() } else { format!("{} pads", pads.len()) };
        let layers = if self.has_hole() { "A pad with a hole goes through every layer." } else { "Pads without a hole go on the current layer." };
        ui.add_space(3.0);
        note(ui, &format!("{count}, {} \u{d7} {} {} overall. {layers}", show(all.max.x - all.min.x), show(all.max.y - all.min.y), if mm { "mm" } else { "mil" }));
    }
}

#[cfg(test)]
mod tests {
    use super::super::popout::fake;
    use super::*;

    #[test]
    fn one_box_reads_one_length_or_two() {
        assert_eq!(pair("2.54mm"), ("2.54mm", None));
        assert_eq!(pair(" 2.54 mm "), ("2.54 mm", None));
        assert_eq!(pair("2.54mm, -1mm"), ("2.54mm", Some("-1mm")));
        assert_eq!(pair("2.54mm 1mm"), ("2.54mm", Some("1mm")));
        assert_eq!((pair("1, 27"), pair("2.54,1.27")), (("1", Some("27")), ("2.54", Some("1.27"))));
        // A decimal comma is not two lengths.
        assert_eq!((pair("1,27"), pair("1,27mm")), (("1,27", None), ("1,27mm", None)));
        assert_eq!((split_name("TP7"), split_name(" TP "), split_name("3")), (("TP", Some(7)), ("TP", None), ("", Some(3))));
    }

    #[test]
    fn rows_go_down_the_page_and_carry_on_the_names() {
        let mut a = PadArray { rows: "2".into(), name: "1".into(), ..Default::default() };
        let pads = a.pads(true, 9).unwrap();
        assert_eq!((pads.len(), pads[0].name.as_str(), pads[9].name.as_str()), (10, "1", "10"));
        assert_eq!((pads[5].at.x, pads[5].at.y), (0, -2_540_000));
        a.row_pitch = "1mm, 2mm".into();
        assert_eq!(a.pads(true, 9).unwrap()[5].at, Point { x: 1_000_000, y: 2_000_000 });
        a.name = "TP".into();
        assert_eq!(a.pads(true, 9).unwrap()[0].name, "TP9", "the next free name");
    }

    #[test]
    fn a_box_that_cannot_be_read_is_named() {
        let bad = |set: fn(&mut PadArray)| {
            let mut a = PadArray::default();
            set(&mut a);
            a.wrong(true).map(|w| w.0)
        };
        assert_eq!(bad(|_| {}), None);
        assert_eq!(bad(|a| a.count = "x".into()), Some("Pads in a row"));
        assert_eq!(bad(|a| a.pitch = "wide".into()), Some("Pitch"));
        assert_eq!(bad(|a| a.size = "0".into()), Some("Pad size"));
        assert_eq!(bad(|a| a.hole = "big".into()), Some("Hole"));
        assert_eq!(bad(|a| a.hole.clear()), None, "no hole is a surface pad");
        assert_eq!(bad(|a| (a.circle, a.radius) = (true, "0".into())), Some("Radius"));
    }

    /// Enter is Place, and the array then follows the cursor.
    #[test]
    fn enter_places_the_array() {
        let ctx = fake::context();
        let mut shell = Shell::new(&ctx, None);
        shell.engine("pcb.outline.rect", json!({"a": [0, 0], "b": ["100mm", "80mm"]})).expect("a board");
        shell.pad_array.open = true;
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        if shell.board_index().is_none() {
            let at = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board tab");
            shell.active = at;
        }
        let mut frame = |events| fake::pass(&ctx, events, |ui| shell.pad_array_window(ui.ctx())).0;
        frame(vec![]);
        let text = frame(vec![]);
        for want in ["Place 5 Pads", "Cancel", "Click the board to place it."] {
            assert!(text.iter().any(|t| t.0 == want), "{want}: {text:?}");
        }
        frame(vec![enter]);
        assert!(!shell.pad_array.open && shell.tool == Tool::PadArray);
    }
}
