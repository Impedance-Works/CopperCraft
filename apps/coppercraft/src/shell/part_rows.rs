//! What the Components and Find Parts panels share: a part's row, the line over the
//! list with how many there are, and the space the list gets above the chosen part's details.

use super::eco::view::bold;
use super::panel_parts;
use super::panel_rows::{NOTE, TEXT, line_text, lit};
use egui::{Align, Color32, FontId, Id, Rect, Response, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;

pub const HIGH: f32 = 50.0;
/// How far a row reaches past the panel's other contents, at each side.
const OUT: f32 = 8.0;

/// The small drawing that says what kind of part a row is, on a 24 x 24 grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drawing {
    Resistor,
    Capacitor,
    PolarCap,
    Inductor,
    Diode,
    Transistor,
    Mosfet,
    Connector,
    Switch,
    TestPoint,
    Chip,
}

type Line = &'static [(f32, f32)];

impl Drawing {
    /// From the name of a part's kind, ours or a supplier's.
    pub fn of(kind: &str) -> Drawing {
        let kind = kind.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| kind.contains(w));
        if has(&["mosfet", "fet"]) {
            Drawing::Mosfet
        } else if has(&["transistor", "bjt"]) {
            Drawing::Transistor
        } else if has(&["polarised", "polarized", "electrolytic"]) {
            Drawing::PolarCap
        } else if has(&["resistor"]) {
            Drawing::Resistor
        } else if has(&["capacitor"]) {
            Drawing::Capacitor
        } else if has(&["inductor", "ferrite"]) {
            Drawing::Inductor
        } else if kind == "led" || has(&["diode", "light emitting"]) {
            Drawing::Diode
        } else if has(&["connector", "header", "socket", "terminal"]) {
            Drawing::Connector
        } else if has(&["switch", "button"]) {
            Drawing::Switch
        } else if has(&["test point", "fiducial", "hole", "mounting"]) {
            Drawing::TestPoint
        } else {
            Drawing::Chip
        }
    }

    fn lines(self) -> &'static [Line] {
        match self {
            Drawing::Resistor => &[&[(2., 12.), (6., 12.), (7.5, 8.), (10.5, 16.), (13.5, 8.), (16.5, 16.), (18., 12.), (22., 12.)]],
            Drawing::Capacitor => &[&[(2., 12.), (10., 12.)], &[(14., 12.), (22., 12.)], &[(10., 6.), (10., 18.)], &[(14., 6.), (14., 18.)]],
            Drawing::PolarCap => &[&[(2., 12.), (10., 12.)], &[(14., 12.), (22., 12.)], &[(10., 6.), (10., 18.)], &[(14., 6.), (14., 18.)], &[(4., 5.), (4., 9.)], &[(2., 7.), (6., 7.)]],
            Drawing::Inductor => &[&[
                (2., 13.), (5., 13.), (5.3, 11.), (6.6, 9.6), (8.3, 9.6), (9.4, 11.), (9.7, 13.), (10., 11.), (11.2, 9.6), (12.8, 9.6), (14., 11.), (14.3, 13.), (14.6, 11.), (15.7, 9.6), (17.4, 9.6), (18.7, 11.), (19., 13.), (22., 13.),
            ]],
            Drawing::Diode => &[&[(2., 12.), (8., 12.)], &[(16., 12.), (22., 12.)], &[(8., 6.), (8., 18.), (16., 12.), (8., 6.)], &[(16., 6.), (16., 18.)]],
            Drawing::Transistor => &[&[(2., 12.), (9., 12.)], &[(9., 6.), (9., 18.)], &[(9., 10.), (17., 4.), (17., 1.)], &[(9., 14.), (17., 20.), (17., 23.)]],
            Drawing::Mosfet => &[
                &[(2., 12.), (8., 12.)],
                &[(8., 6.), (8., 18.)],
                &[(11., 5.), (11., 9.)],
                &[(11., 10.5), (11., 13.5)],
                &[(11., 15.), (11., 19.)],
                &[(11., 7.), (18., 7.), (18., 2.)],
                &[(11., 17.), (18., 17.), (18., 22.)],
                &[(11., 12.), (18., 12.), (18., 17.)],
            ],
            Drawing::Connector => &[&[(2., 12.), (5., 12.), (5., 8.), (19., 8.), (19., 16.), (5., 16.), (5., 12.), (22., 12.)]],
            Drawing::Switch => &[&[(2., 12.), (8., 12.)], &[(16., 12.), (22., 12.)], &[(8., 12.), (14., 6.)]],
            Drawing::TestPoint => &[
                &[(2., 12.), (8., 12.)],
                &[(8., 12.), (9.2, 8.8), (12., 7.), (14.8, 8.8), (16., 12.), (14.8, 15.2), (12., 17.), (9.2, 15.2), (8., 12.)],
            ],
            Drawing::Chip => &[
                &[(7., 4.), (17., 4.), (17., 20.), (7., 20.), (7., 4.)],
                &[(3., 8.), (7., 8.)],
                &[(3., 12.), (7., 12.)],
                &[(3., 16.), (7., 16.)],
                &[(17., 8.), (21., 8.)],
                &[(17., 12.), (21., 12.)],
                &[(17., 16.), (21., 16.)],
            ],
        }
    }
}

/// One part in a list: its drawing, its name with a line under it, and a word at the right.
pub struct PartRow<'a> {
    pub drawing: Drawing,
    pub name: &'a str,
    pub under: &'a str,
    pub right: (&'a str, Color32),
    pub selected: bool,
}

impl PartRow<'_> {
    pub fn show(&self, ui: &mut Ui, id: Id) -> Response {
        let t = Tokens::get();
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), HIGH), Sense::hover());
        let resp = ui.interact(r, id, Sense::click_and_drag());
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, self.selected, [self.name, self.under, self.right.0].join(", ")));
        lit(ui, &resp, self.selected, 6.0);
        let ink = if self.selected { t.text } else { t.text_dim };
        let at = pos2(r.left() + 10.0, r.center().y - 14.0).round();
        for line in self.drawing.lines() {
            ui.painter().add(Shape::line(line.iter().map(|&(x, y)| at + vec2(x, y) * (28.0 / 24.0)).collect(), Stroke::new(1.5, ink)));
        }
        let (left, right) = (r.left() + 48.0, r.right() - 10.0);
        let band = |top: f32, high: f32, right: f32| Rect::from_min_max(pos2(left, r.top() + top), pos2(right, r.top() + top + high));
        let said = line_text(ui, band(0.0, HIGH, right), Align::Max, self.right.0, FontId::proportional(NOTE), self.right.1);
        let end = right - if said > 0.0 { said + 8.0 } else { 0.0 };
        line_text(ui, band(8.0, 19.0, end), Align::Min, self.name, FontId::proportional(TEXT), t.text);
        line_text(ui, band(26.0, 17.0, end), Align::Min, self.under, FontId::proportional(NOTE), ink);
        resp
    }
}

/// A row of controls: `end` at its right, and `fill` in the width that is left. Gives what `end` does.
pub fn beside<R>(ui: &mut Ui, end: impl FnOnce(&mut Ui) -> R, fill: impl FnOnce(&mut Ui, f32)) -> R {
    let size = vec2(ui.available_width(), 34.0);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let out = end(ui);
        let wide = ui.available_width();
        fill(ui, wide);
        out
    })
    .inner
}

/// The line over a list: how many parts are in it, and `about` them at the right.
pub fn head(ui: &mut Ui, count: &str, about: &str) -> Response {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let from = |x: f32| Rect::from_min_max(pos2(x, r.top()), pos2(r.right(), r.bottom()));
    let end = r.left() + 8.0 + line_text(ui, from(r.left() + 8.0), Align::Min, count, bold(ui, TEXT), t.text_dim);
    line_text(ui, from(end + 10.0), Align::Max, about, FontId::proportional(NOTE), t.text_dim);
    resp
}

/// A list that fills the panel above `details`, which are drawn under it. They keep their height
/// and the list gets the rest, or three rows if that is more: the panel then scrolls. Both draw `of`.
pub fn list_over<C, R>(ui: &mut Ui, id: &str, of: &mut C, list: impl FnOnce(&mut C, &mut Ui), details: impl FnOnce(&mut C, &mut Ui) -> R) -> R {
    let key = Id::unique(("part details", id));
    let under: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(330.0);
    let high = (panel_parts::height_left(ui, 0.0) - under).max(3.0 * HIGH);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.expand2(vec2(OUT, 0.0))));
    child.set_clip_rect(child.max_rect().intersect(ui.clip_rect()));
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).max_height(high).show(&mut child, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        list(of, ui);
    });
    let top = ui.cursor().top();
    let out = details(of, ui);
    let now = ui.cursor().top() - top;
    if (now - under).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, now));
        ui.ctx().request_repaint();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::Drawing;

    #[test]
    fn a_kind_has_its_own_drawing_whoever_named_it() {
        for (kind, drawing) in [
            ("Resistor", Drawing::Resistor),
            ("Chip Resistor - Surface Mount", Drawing::Resistor),
            ("Multilayer Ceramic Capacitors MLCC", Drawing::Capacitor),
            ("Ferrite", Drawing::Inductor),
            ("LED", Drawing::Diode),
            ("Schottky Diodes", Drawing::Diode),
            ("Voltage Regulators - Linear, Low Drop Out (LDO) Regulators", Drawing::Chip),
            ("Connector", Drawing::Connector),
            ("Pin header", Drawing::Connector),
            ("NPN transistor", Drawing::Transistor),
            ("N-channel MOSFET", Drawing::Mosfet),
            ("Capacitor, polarised", Drawing::PolarCap),
            ("Push button", Drawing::Switch),
            ("Test point", Drawing::TestPoint),
            ("Fiducial", Drawing::TestPoint),
        ] {
            assert_eq!(Drawing::of(kind), drawing, "{kind}");
        }
    }
}
