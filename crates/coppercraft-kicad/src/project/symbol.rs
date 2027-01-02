//! Placed symbols: parts, power symbols and symbols that are only drawn.

use super::nets::unescaped;
use super::schematic::{Placed, Sx, Unit, justify, text_size};
use super::text::{hidden, style, yes};
use crate::import::{MAX_UNITS, child_text, fill_type, filled, num, p2, pin_hidden, pin_type, stroke_of, symbol_pin, symbol_shape, unit_style};
use crate::sexpr::Node;
use coppercraft_model::Param;
use coppercraft_model::geom::{Placement, Point, Rect, mm, pt};
use coppercraft_model::params::ParamText;
use coppercraft_model::sch::{Component, Justify, Kind, Label, PartAttrs, PartType, Pin, PinType, PowerPort, PowerStyle, Shape, Style, Symbol, Text, wrap_text};
use coppercraft_model::sch_look::{LINE_W, TEXT_H};

/// The colour of a KiCad `(color r g b a)`; None for the usual one, which is all zeros.
pub(super) fn colour(n: &Node) -> Option<u32> {
    let c = n.find("color")?;
    let part = |i: usize| num(c, i).clamp(0.0, 255.0) as u32;
    (num(c, 3) > 0.0).then(|| part(0) << 16 | part(1) << 8 | part(2))
}

/// A drawn shape and its look, in the frame of `n`'s own numbers.
pub(super) fn shape(n: &Node, said: &mut Vec<String>) -> Option<(Shape, Style)> {
    let mut one = Symbol::default();
    symbol_shape(n, &mut one, said);
    let mut shape = one.shapes.pop()?;
    if let Shape::Rect { a, b, width, filled } = shape && let Some(r) = child_text(n, "radius").and_then(|r| r.parse().ok()).filter(|r| *r > 0.0) {
        shape = Shape::RoundRect { a, b, radius: pt(mm(r), mm(r)), width, filled };
    }
    let fill = n.find("fill").filter(|_| fill_type(n) == "color").and_then(colour);
    let stroke = n.find("stroke");
    let look = Style {
        color: stroke.and_then(colour),
        fill,
        dash: stroke.map(super::schematic::dash).unwrap_or_default(),
        hollow: matches!(fill_type(n), "none" | "no") && matches!(shape, Shape::Rect { .. } | Shape::RoundRect { .. } | Shape::Ellipse { .. } | Shape::Polygon { .. }),
    };
    Some((shape, look))
}

/// The numbers of a pin that stands for several, as `[1-3,7]` does since KiCad 10; else its own.
fn stacked(number: &str) -> Vec<String> {
    let one = || vec![number.to_string()];
    let Some(list) = number.strip_prefix('[').and_then(|n| n.strip_suffix(']')) else { return one() };
    let mut out = vec![];
    for piece in list.split(',').map(str::trim) {
        let split = |s: &str| { let at = s.trim_end_matches(|c: char| c.is_ascii_digit()).len(); (s[..at].to_string(), s[at..].parse::<u32>().ok()) };
        match piece.split_once('-').map(|(a, b)| (split(a), split(b))) {
            Some(((p, Some(a)), (q, Some(b)))) if (q.is_empty() || p == q) && a <= b && b - a < 1000 => out.extend((a..=b).map(|i| format!("{p}{i}"))),
            Some(_) => return one(),
            None if piece.is_empty() => return one(),
            None => out.push(piece.into()),
        }
    }
    out
}

/// The path node of `n` for the use at `path`, preferring the project `name`.
fn instance<'a>(n: &'a Node, path: &str, name: &str) -> Option<&'a Node> {
    let projects: Vec<&Node> = n.find("instances").map(|i| i.find_all("project").collect()).unwrap_or_default();
    let at = |mine: bool| projects.iter().filter(|p| (p.arg(0) == Some(name)) == mine).flat_map(|p| p.find_all("path")).find(|p| p.arg(0) == Some(path));
    at(true).or_else(|| at(false))
}

/// The unit a symbol node gives, or 1 when it gives none.
fn unit(n: &Node) -> u32 {
    child_text(n, "unit").and_then(|u| u.parse().ok()).filter(|u| (1..=MAX_UNITS).contains(u)).unwrap_or(1)
}

/// The unit that symbol `n` has in the use of its sheet at `path`.
pub(super) fn unit_at(n: &Node, path: &str, name: &str) -> u32 {
    unit(instance(n, path, name).unwrap_or(n))
}

/// A pin of a symbol in the file, one for each of its numbers.
fn pins(n: &Node, unit: u32, def: &Node, tilde: bool, other: &dyn Fn(&str) -> Option<String>) -> Vec<Pin> {
    let mut pin = symbol_pin(n);
    let called = |name: String| if tilde && name == "~" { String::new() } else { unescaped(&name) };
    let mut name = n.find("name").and_then(|c| c.arg(0)).unwrap_or("").to_string();
    if let Some(alternate) = other(&pin.number) && let Some(a) = n.find_all("alternate").find(|a| a.arg(0) == Some(&alternate)) {
        pin.electrical = pin_type(a.arg(1).unwrap_or(""));
        pin.own_name = Some(called(name));
        name = alternate;
    }
    pin.name = called(name);
    pin.part = unit;
    // A hidden power input joins the net of its name. Other hidden pins connect only where they are.
    pin.hidden = pin_hidden(n);
    pin.hidden_net = (pin.hidden && !pin.no_connect && pin.electrical != PinType::Power).then(String::new);
    let height = |of: &str| n.find(of).map(|c| style(c).height);
    let off = |of: &str, names: &str| def.find(names).is_some_and(pin_hidden) || height(of) == Some(0);
    pin.hide_name = off("name", "pin_names");
    pin.hide_number = off("number", "pin_numbers");
    pin.name_size = height("name").map_or(0, text_size);
    pin.number_size = height("number").map_or(0, text_size);
    let numbers = stacked(&pin.number);
    numbers.into_iter().enumerate().map(|(i, number)| Pin { number: unescaped(&number), hide_number: pin.hide_number || i > 0, hide_name: pin.hide_name || i > 0, ..pin.clone() }).collect()
}

/// Which way a power symbol is drawn from its pin, and how it looks most like here.
fn power_look(symbol: &Symbol, hot: Point, net: &str) -> (f64, PowerStyle) {
    let body: Rect = symbol.shapes.iter().map(Shape::bbox).flat_map(|r| [r.min, r.max]).collect();
    let mid = if symbol.shapes.is_empty() { pt(0, 1) } else { pt((body.min.x + body.max.x) / 2 - hot.x, (body.min.y + body.max.y) / 2 - hot.y) };
    let angle = match (mid.x.abs() > mid.y.abs(), mid.x > 0, mid.y >= 0) {
        (true, right, _) => if right { 0.0 } else { 180.0 },
        (_, _, up) => if up { 90.0 } else { 270.0 },
    };
    let name = net.to_ascii_uppercase();
    let look = match angle == 270.0 {
        true if ["EARTH", "CHASSIS", "SHIELD"].iter().any(|w| name.contains(w)) || name == "PE" => PowerStyle::Earth,
        true => PowerStyle::SignalGround,
        false => PowerStyle::Bar,
    };
    (angle, look)
}

/// The shapes of a text box in a symbol: its box when it has a line or a fill, and its text in
/// one shape for each wrapped line.
fn text_box(n: &Node, text: &str) -> Vec<(Shape, Style)> {
    let s = style(n);
    let (at, size) = (p2(n, "at"), p2(n, "size"));
    let angle = n.find("at").map_or(0.0, |a| num(a, 2));
    let a = pt(mm(at.0), mm(at.1));
    let b = a + pt(mm(size.0), mm(size.1));
    let (lo, hi) = (Point { x: a.x.min(b.x), y: a.y.min(b.y) }, Point { x: a.x.max(b.x), y: a.y.max(b.y) });
    let margin = |i: usize| n.find("margins").map_or(0.0, |m| num(m, i));
    let (left, top, right, bottom) = (mm(margin(0)), mm(margin(1)), mm(margin(2)), mm(margin(3)));
    let raw = text_size(s.height);
    let height = if raw > 0 { raw } else { TEXT_H };
    let width = (hi.x - lo.x - left - right).max(0);
    let lines = wrap_text(text, height, width);
    let stroke = n.find("stroke");
    let fill_on = filled(n);
    let stroke_width = stroke_of(n);
    let line = stroke.is_some_and(|s| stroke_width >= 0.0 && child_text(s, "type") != Some("none"));
    let mut out = vec![];
    if line || fill_on {
        let look = Style {
            color: stroke.and_then(colour),
            fill: if fill_on { n.find("fill").and_then(colour) } else { None },
            dash: stroke.map(super::schematic::dash).unwrap_or_default(),
            hollow: !fill_on,
        };
        let w = if stroke_width > 0.0 { mm(stroke_width) } else { LINE_W };
        out.push((Shape::Rect { a, b, width: w, filled: fill_type(n) == "outline" }, look));
    }
    let x = match s.across {
        -1 => lo.x + left,
        1 => hi.x - right,
        _ => (lo.x + left + hi.x - right) / 2,
    };
    let inner = (hi.y - top) - (lo.y + bottom);
    let pitch = height * 3 / 2;
    let block = height + pitch * (lines.len() as i64 - 1);
    let first = match s.up {
        -1 => hi.y - top,
        1 => lo.y + bottom + block,
        _ => hi.y - top - (inner - block) / 2,
    };
    let justify = match s.across {
        -1 => Justify::TopLeft,
        1 => Justify::TopRight,
        _ => Justify::TopCentre,
    };
    let look = Style { color: n.find("effects").and_then(|e| e.find("font")).and_then(colour), ..Default::default() };
    for (i, line) in lines.into_iter().enumerate() {
        let text = Text { at: pt(x, first - pitch * i as i64), text: line, size: raw, angle, justify, font: s.font.clone() };
        out.push((Shape::Text(text), look));
    }
    out
}

/// How a placed symbol stands: KiCad flips it after turning it, and we before.
pub(crate) fn placement(n: &Node, at: Point) -> Placement {
    let turn = n.find("at").map_or(0.0, |a| num(a, 2));
    let (rotation, mirror) = match child_text(n, "mirror") {
        Some("y") => (-turn, true),
        Some(_) => (180.0 - turn, true),
        None => (turn, false),
    };
    Placement { at, rotation: rotation.rem_euclid(360.0), mirror }
}

impl Sx<'_> {
    /// The symbol that `n` places, in its own frame: the pins of every unit, and the drawing of
    /// `unit`. Also how many units it has.
    fn drawn(&mut self, n: &Node, def: &Node, unit: u32, who: &str) -> (Symbol, u32) {
        let body: u32 = child_text(n, "body_style").or_else(|| child_text(n, "convert")).and_then(|s| s.parse().ok()).unwrap_or(1);
        let other = |number: &str| n.find_all("pin").find(|p| p.arg(0) == Some(number)).and_then(|p| child_text(p, "alternate")).map(String::from);
        let (mut out, mut units, mut said) = (Symbol::default(), 1, vec![]);
        for part in def.find_all("symbol") {
            let Some((u, b)) = part.arg(0).and_then(unit_style) else { continue };
            units = units.max(u.min(MAX_UNITS));
            if b != 0 && b != body {
                continue;
            }
            let Node::List(children) = part else { continue };
            for c in children {
                match c.head() {
                    Some("pin") => out.pins.extend(pins(c, u, def, self.tilde, &other)),
                    Some("text") if u == 0 || u == unit => {
                        let (s, at) = (style(c), p2(c, "at"));
                        // The angle of a text in a symbol is in tenths of a degree.
                        let angle = c.find("at").map_or(0.0, |a| num(a, 2)) / 10.0;
                        let text = self.resolve(c.arg(0).unwrap_or(""), who);
                        out.styles.resize(out.shapes.len(), Style::default());
                        out.shapes.push(Shape::Text(Text { at: pt(mm(at.0), mm(at.1)), text, size: text_size(s.height), angle, justify: justify(&s), font: s.font }));
                    }
                    Some("text_box") if u == 0 || u == unit => {
                        let text = self.resolve(c.arg(0).unwrap_or(""), who);
                        for (shape, look) in text_box(c, &text) {
                            out.styles.resize(out.shapes.len(), Style::default());
                            out.shapes.push(shape);
                            out.styles.push(look);
                        }
                    }
                    Some(_) if u == 0 || u == unit => {
                        if let Some((shape, look)) = shape(c, &mut said) {
                            out.styles.resize(out.shapes.len(), Style::default());
                            out.shapes.push(shape);
                            out.styles.push(look);
                        }
                    }
                    _ => {}
                }
            }
        }
        said.iter().for_each(|s| self.notes.note(s, who));
        if out.styles.iter().all(Style::is_default) {
            out.styles.clear();
        }
        (out, units)
    }

    /// The parameters of a symbol, and which of its fields are drawn and where.
    fn fields(&mut self, n: &Node, place: &Placement, who: &str) -> (Vec<Param>, Vec<ParamText>) {
        let (mut params, mut shown) = (vec![], vec![]);
        for p in n.find_all("property") {
            let (Some(name), Some(value)) = (p.arg(0), p.arg(1)) else { continue };
            if name.starts_with("ki_") || value.is_empty() || self.tilde && value == "~" {
                continue;
            }
            let value = self.resolve(value, who);
            let called = match name {
                "Reference" => "Designator",
                n => n,
            };
            if !hidden(p) && name != "Footprint" {
                let s = style(p);
                let at = place.unapply(self.point(p2(p, "at")));
                shown.push(ParamText { name: called.into(), at, size: text_size(s.height), angle: p.find("at").map_or(0.0, |a| num(a, 2)), justify: justify(&s), show_name: yes(p, "show_name"), font: None });
            }
            if !matches!(name, "Reference" | "Footprint" | "Description") {
                params.push(Param { name: name.into(), value });
            }
        }
        (params, shown)
    }

    pub fn symbol(&mut self, n: &Node) {
        let lib_id = child_text(n, "lib_id").unwrap_or("").to_string();
        let units = self.units(n);
        let Some(first) = units.first().cloned() else {
            return self.notes.note("a symbol is left out, because its sheet is used nowhere; open and save the schematic in KiCad", child_text(n, "lib_id").unwrap_or(""));
        };
        let who = first.designator.clone();
        let Some(&def) = self.lib.get(child_text(n, "lib_name").unwrap_or(&lib_id)) else {
            return self.notes.note("a symbol whose drawing is not in the file is left out; open and save it in KiCad", &who);
        };
        let field = |name: &str| n.find_all("property").find(|p| p.arg(0) == Some(name)).and_then(|p| p.arg(1)).unwrap_or("");
        self.field_vars = n.find_all("property").filter_map(|p| Some((p.arg(0)?.to_uppercase(), p.arg(1)?.to_string()))).collect();
        self.field_vars.insert("REFERENCE".into(), who.clone());
        let place = placement(n, self.point(p2(n, "at")));
        let (mut symbol, part_count) = self.drawn(n, def, first.part, &who);
        let power = def.find("power");
        if let Some(p) = power {
            if self.uses.len() > 1 && field("Value").contains("${REFERENCE}") {
                self.notes.note("the net of a power symbol has ${REFERENCE} in its name, which KiCad fills in for each use of the sheet: here it is one net for all the uses, so give each its own name", &who);
            }
            let net = unescaped(&self.net_text(field("Value"), self.file, &who));
            let inputs = symbol.pins.iter().filter(|p| p.electrical == PinType::Power).count();
            if inputs == 1 && symbol.pins.len() == 1 {
                let label = n.find_all("property").find(|p| p.arg(0) == Some("Value")).is_some_and(|p| !hidden(p));
                self.field_vars.clear();
                return self.power(n, &symbol, &place, net, label, p.arg(0) == Some("local"));
            }
            // The inputs of a power symbol are on the net of its value, whatever they are called.
            symbol.pins.iter_mut().filter(|p| p.electrical == PinType::Power).for_each(|p| (p.hidden, p.hidden_net) = (true, Some(net.clone())));
        }
        let (params, shown) = self.fields(n, &place, &who);
        let said = |what: &str, v: &str| child_text(n, what) == Some(v);
        let no_bom = said("in_bom", "no") || self.uses.iter().all(|u| u.no_bom);
        let no_board = said("on_board", "no") || self.uses.iter().all(|u| u.no_board);
        let drawing = who.starts_with('#') || power.is_some();
        let kind = match (no_bom, no_board) {
            _ if drawing => PartType::Graphical,
            (true, true) => PartType::Graphical,
            (false, true) => PartType::Mechanical,
            (true, false) => PartType::StandardNoBom,
            (false, false) => PartType::Standard,
        };
        if !no_bom && !drawing && self.uses.iter().any(|u| u.no_bom) {
            self.notes.note("a part that KiCad leaves out of the bill of materials for some uses of its sheet is in it for all here", &who);
        }
        if !no_board && !drawing && self.uses.iter().any(|u| u.no_board) {
            self.notes.note("a part that KiCad keeps off the board for some uses of its sheet is on it for all here", &who);
        }
        let footprint = field("Footprint");
        let component = Component {
            designator: first.designator.clone(),
            part: first.part,
            part_count,
            placement: place,
            symbol,
            lib_ref: unescaped(lib_id.rsplit_once(':').map_or(lib_id.as_str(), |(_, n)| n)),
            description: field("Description").into(),
            params,
            footprints: if footprint.is_empty() { vec![] } else { vec![unescaped(footprint.rsplit_once(':').map_or(footprint, |(_, n)| n))] },
            unique_id: child_text(n, "uuid").unwrap_or("").into(),
            shown: Some(shown),
            attrs: PartAttrs { kind, locked: said("locked", "yes"), ..Default::default() },
        };
        let id = self.push(n, Kind::Component(component), Style::default());
        self.placed.push(Placed { id, units, not_fitted: said("dnp", "yes"), out: ["in_bom", "in_pos_files", "on_board"].map(|word| said(word, "no")), drawing });
        self.field_vars.clear();
    }

    /// A symbol that only names a net.
    fn power(&mut self, n: &Node, symbol: &Symbol, place: &Placement, net: String, show_net: bool, local: bool) {
        let hot = symbol.pins[0].hot();
        let at = place.apply(hot);
        if local {
            self.notes.note("a power symbol that names a net on its own sheet only is a net label here", &net);
            self.push(n, Kind::NetLabel(Label { at, text: net, angle: 0.0, size: 0, font: Default::default(), justify: Default::default() }), Style::default());
            return;
        }
        let (angle, style) = power_look(symbol, hot, &net);
        let angle = place.angle(angle).round();
        self.push(n, Kind::PowerPort(PowerPort { at, net, style, angle, show_net, ..Default::default() }), Style::default());
    }

    /// What the symbol is called in each use of this sheet.
    fn units(&mut self, n: &Node) -> Vec<Unit> {
        let own = |name: &str| n.find_all("property").find(|p| p.arg(0) == Some(name)).and_then(|p| p.arg(1)).unwrap_or("").to_string();
        let mut lost = false;
        let out = self.uses.iter().map(|u| match instance(n, &u.path, self.name) {
            Some(p) => Unit { designator: child_text(p, "reference").unwrap_or("").into(), part: unit(p), variants: p.find_all("variant").cloned().collect() },
            None => {
                lost = true;
                Unit { designator: own("Reference"), part: unit(n), variants: vec![] }
            }
        }).collect();
        if lost && self.uses.len() > 1 {
            self.notes.note("a part has no designator of its own in some uses of its sheet; annotate the design (Tools > Annotation)", &own("Reference"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::parse;

    #[test]
    fn a_stacked_pin_is_each_of_its_numbers() {
        assert_eq!(stacked("[1-3,7]"), ["1", "2", "3", "7"]);
        assert_eq!(stacked("[A1-A2]"), ["A1", "A2"]);
        assert_eq!(stacked("[A1-B2]"), ["[A1-B2]"]);
        assert_eq!(stacked("[]"), ["[]"]);
        assert_eq!(stacked("12"), ["12"]);
    }

    #[test]
    fn symbols_turn_and_flip_as_in_kicad() {
        // A point 1 right and 2 up in the symbol, which KiCad (Y down) draws at these places.
        let at = |t: &str| placement(&parse(t).unwrap(), pt(0, 0)).apply(pt(1, 2));
        assert_eq!(at("(symbol (at 0 0 0))"), pt(1, 2));
        assert_eq!(at("(symbol (at 0 0 90))"), pt(-2, 1));
        assert_eq!(at("(symbol (at 0 0 0) (mirror y))"), pt(-1, 2));
        assert_eq!(at("(symbol (at 0 0 0) (mirror x))"), pt(1, -2));
    }

    #[test]
    fn colours_that_say_nothing_are_the_usual_ones() {
        let of = |t: &str| colour(&parse(t).unwrap());
        assert_eq!(of("(stroke (color 0 0 0 0))"), None);
        assert_eq!(of("(stroke (color 255 0 16 1))"), Some(0xFF_0010));
        assert_eq!(of("(stroke (width 0))"), None);
    }
}
