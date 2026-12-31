//! The symbol side of the part editor: pins, graphics and units.

use super::*;

pub(super) fn all() -> Vec<&'static Command> {
    vec![&PART_PIN_ADD, &PART_PIN_SET, &PART_PINS_SET, &PART_PIN_REMOVE, &PART_SHAPE_ADD, &PART_SHAPE_REMOVE, &PART_UNIT_ADD, &PART_UNIT_REMOVE]
}

// ---- symbol

cmd!(PART_PIN_ADD, "part.pin.add", "Place Pin", "Add a pin to an open part's symbol. `at` is the electrical end where wires connect; `side` (left, right, top, bottom) or `angle` says which way the pin points out of the body (0 right, 90 up, 180 left, 270 down). `number` (not empty) defaults to the next free number (`increment`, a non-zero step from the highest pin number, default 1; negative counts down from the lowest); `type` is in, out, bidir, power, passive (default), open_collector, open_emitter or hiz; `length` defaults to 200 mil; `hidden` hides a pin (such as a supply pin joined by name). `unit` (from 1) puts it on that unit of a multi-unit part.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "at": ["-300mil", "0mil"], "side": "left", "name": "A", "type": "passive"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, at: P, angle: Option<f64>, side: Option<String>, number: Option<String>, #[serde(default)] name: String, #[serde(rename = "type", default)] kind: String, length: Option<Len>, #[serde(default)] hidden: bool, unit: Option<u32>, increment: Option<i64> }
        let a: A = params("part.pin.add", v)?;
        super::super::footprint::needs_part(&a.part)?;
        if a.number.as_deref().is_some_and(|n| n.trim().is_empty()) {
            return Err(Error::Refused("a pin's `number` cannot be empty: give one such as \"1\", or leave it out to take the next free number".into()));
        }
        if a.increment == Some(0) {
            return Err(Error::Refused("`increment` is the step from one pin number to the next, not 0: give 1 (the default), -1 to count down, or leave it out".into()));
        }
        let electrical = pin_type(&a.kind)?;
        let angle = match (&a.side, a.angle) {
            (Some(side), None) => side_angle(side)?,
            (None, angle) => angle.unwrap_or(0.0),
            (Some(_), Some(_)) => return Err(Error::Refused("give `side` or `angle`, not both".into())),
        };
        let p = edit(s, &a.part)?;
        let number = a.number.unwrap_or_else(|| next_number_by(p.pins().map(|p| p.number.as_str()), a.increment.unwrap_or(1)));
        if p.pins().any(|q| q.number == number) {
            return Err(Error::Refused(format!("`{}` already has pin {number}; give another `number` or change that pin with part.pin.set", p.id)));
        }
        let length = a.length.map_or(coppercraft_parts::pintable::PIN_LENGTH, |l| l.0);
        if length <= 0 {
            return Err(Error::Refused("a pin's `length` must be more than 0, such as \"200mil\"".into()));
        }
        let hot = a.at.pt();
        // The pin is stored by its body end, `length` back from the electrical end.
        let at = Point::polar(hot, length, angle + 180.0);
        let name = if a.name.is_empty() { number.clone() } else { a.name };
        let pin = sch::Pin { number: number.clone(), name, at, length, angle: angle.rem_euclid(360.0), electrical, hidden: a.hidden, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, hidden_net: None, no_connect: false, own_name: None };
        let index = on_unit(p, a.unit, |u| {
            let index = u.pins.len();
            u.pins.push(pin);
            Ok(index)
        })?;
        Ok(json!({"pin": number, "pins": p.pins().count(), "unit": a.unit.unwrap_or(1), "index": index}))
    });

/// The index of a pin in one unit. A table row supplies both its index and expected number.
pub(in crate::commands) fn pin_row(symbol: &sch::Symbol, number: &str, index: Option<usize>) -> Option<usize> {
    match index {
        Some(index) => symbol.pins.get(index).filter(|pin| pin.number == number).map(|_| index),
        None => symbol.pins.iter().position(|pin| pin.number == number),
    }
}

/// The fields part.pin.set and part.pins.set change on one pin; unset ones stay as they are.
#[derive(Deserialize, Default, Clone)]
struct PinChange { number: Option<String>, name: Option<String>, #[serde(rename = "type")] kind: Option<String>, at: Option<P>, angle: Option<f64>, side: Option<String>, length: Option<Len>, hidden: Option<bool>, show_name: Option<bool>, show_number: Option<bool> }

impl PinChange {
    /// The fields `row` gives, over these.
    fn over(&self, row: PinChange) -> PinChange {
        let s = self.clone();
        PinChange { number: row.number.or(s.number), name: row.name.or(s.name), kind: row.kind.or(s.kind), at: row.at.or(s.at), angle: row.angle.or(s.angle), side: row.side.or(s.side), length: row.length.or(s.length), hidden: row.hidden.or(s.hidden), show_name: row.show_name.or(s.show_name), show_number: row.show_number.or(s.show_number) }
    }
}

/// Change pin `pin` of `p` (on `unit`, at row `index` when given); the pin's number afterwards.
fn set_pin(p: &mut Part, pin: &str, unit: Option<u32>, index: Option<usize>, mut a: PinChange) -> Result<String> {
    if a.number.as_deref().is_some_and(|n| n.trim().is_empty()) {
        return Err(Error::Refused(format!("pin {pin}'s new `number` cannot be empty; give one such as \"1\"")));
    }
    let electrical = a.kind.as_deref().map(pin_type).transpose()?;
    if let Some(angle) = a.side.as_deref().map(side_angle).transpose()? {
        a.angle = Some(angle);
    }
    if let Some(n) = &a.number
        && n != pin
        && p.pins().any(|q| q.number == *n)
    {
        return Err(Error::Refused(format!("`{}` already has pin {n}", p.id)));
    }
    if a.length.is_some_and(|l| l.0 <= 0) {
        return Err(Error::Refused(format!("pin {pin}'s `length` must be more than 0, such as \"200mil\"")));
    }
    let id = p.id.clone();
    if index.is_some() && unit.is_none() {
        return Err(Error::Refused("give a unit when selecting a pin by index".into()));
    }
    let unit = unit.unwrap_or_else(|| p.units.iter().position(|unit| pin_row(unit, pin, None).is_some()).map_or(1, |i| i as u32 + 1));
    on_unit(p, Some(unit), |symbol| {
        let index = pin_row(symbol, pin, index).ok_or_else(|| Error::Refused(format!("{id} has no matching pin {pin} on unit {unit}")))?;
        let pin = &mut symbol.pins[index];
        // Keep the electrical end still unless `at` moves it.
        let hot = a.at.map_or(pin.hot(), P::pt);
        let out = a.angle.unwrap_or(pin.angle);
        if let Some(l) = a.length {
            pin.length = l.0;
        }
        if a.at.is_some() || a.angle.is_some() || a.length.is_some() {
            pin.angle = out.rem_euclid(360.0);
            pin.at = Point::polar(hot, pin.length, out + 180.0);
        }
        if let Some(n) = a.number {
            pin.number = n;
        }
        if let Some(n) = a.name {
            pin.name = n;
        }
        if let Some(e) = electrical {
            pin.electrical = e;
        }
        if let Some(h) = a.hidden {
            pin.hidden = h;
        }
        if let Some(show) = a.show_name {
            pin.hide_name = !show;
        }
        if let Some(show) = a.show_number {
            pin.hide_number = !show;
        }
        Ok(pin.number.clone())
    })
}

cmd!(PART_PIN_SET, "part.pin.set", "Pin Properties", "Change one pin of an open part, found by its number (`pin`) on any unit: `number` (not empty), `name`, `type`, `at` (the electrical end), `side` (left, right, top, bottom) or `angle`, `length`, `hidden`, and `show_name` and `show_number` (false leaves that text off the drawing). Supply a 1-based unit and optional 0-based index to address a specific pin row. Only the fields you give change. part.pins.set changes several pins in one step.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "pin": "1", "name": "A", "type": "passive"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, pin: String, unit: Option<u32>, index: Option<usize>, #[serde(flatten)] change: PinChange }
        let a: A = params("part.pin.set", v)?;
        super::super::footprint::needs_part(&a.part)?;
        let p = edit(s, &a.part)?;
        let number = set_pin(p, &a.pin, a.unit, a.index, a.change)?;
        Ok(json!({"pin": number}))
    });

cmd!(PART_PINS_SET, "part.pins.set", "Edit Pins", "Change several pins of an open part in one step, as editing many rows of a pin table at once. `pins` lists them: a pin number (\"3\"), or an object {\"pin\": \"3\"} with that pin's own new fields and, for one row of a multi-unit part, `unit` and `index`. Fields given beside `pins` (`name`, `type`, `side` or `angle`, `length`, `hidden`, `show_name`, `show_number`) go to every pin listed, and a pin's own fields win. A pin's `number` (not empty) is changed in its own object only, since two pins cannot share one. If any pin is refused, nothing changes.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "pins": ["1", {"pin": "2", "name": "B"}], "type": "passive", "length": "200mil"}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Row { Number(String), One { pin: String, unit: Option<u32>, index: Option<usize>, #[serde(flatten)] change: PinChange } }
        #[derive(Deserialize)]
        struct A { part: String, pins: Vec<Row>, #[serde(flatten)] all: PinChange }
        let a: A = params("part.pins.set", v)?;
        super::super::footprint::needs_part(&a.part)?;
        if a.pins.is_empty() {
            return Err(Error::Refused("`pins` is empty: list the pins to change, such as [\"1\", \"2\"] (part.get shows them)".into()));
        }
        if a.all.number.is_some() || a.all.at.is_some() {
            return Err(Error::Refused(format!("`{}` beside `pins` would give every pin the same one: put it in that pin's own object, such as {{\"pin\": \"1\", \"number\": \"A1\"}}", if a.all.number.is_some() { "number" } else { "at" })));
        }
        let p = edit(s, &a.part)?;
        let mut done = vec![];
        for row in a.pins {
            let (pin, unit, index, change) = match row {
                Row::Number(pin) => (pin, None, None, a.all.clone()),
                Row::One { pin, unit, index, change } => (pin, unit, index, a.all.over(change)),
            };
            done.push(set_pin(p, &pin, unit, index, change)?);
        }
        Ok(json!({"pins": done}))
    });

cmd!(PART_PIN_REMOVE, "part.pin.remove", "Delete Pin", "Remove a pin from an open part. Give the pin number and a 1-based unit and optional 0-based index for a specific row. Without a unit, remove that pin number from all units.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "pin": "2"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, pin: String, unit: Option<u32>, index: Option<usize> }
        let a: A = params("part.pin.remove", v)?;
        super::super::footprint::needs_part(&a.part)?;
        let p = edit(s, &a.part)?;
        if let Some(unit) = a.unit {
            let id = p.id.clone();
            on_unit(p, Some(unit), |symbol| {
                let index = pin_row(symbol, &a.pin, a.index).ok_or_else(|| Error::Refused(format!("{id} has no matching pin {} on unit {unit}", a.pin)))?;
                symbol.pins.remove(index);
                Ok(())
            })?;
        } else {
            if a.index.is_some() {
                return Err(Error::Refused("give a unit when selecting a pin by index".into()));
            }
            let n = p.pins().count();
            let units = if p.units.is_empty() { std::slice::from_mut(&mut p.symbol) } else { &mut p.units[..] };
            units.iter_mut().for_each(|u| u.pins.retain(|q| q.number != a.pin));
            sync(p);
            if p.pins().count() == n {
                return Err(Error::Refused(format!("{} has no pin {}", p.id, a.pin)));
            }
        }
        Ok(json!({"pins": p.pins().count()}))
    });

cmd!(PART_SHAPE_ADD, "part.shape.add", "Place Symbol Graphic", "Draw on an open part's symbol: `shape` line (a to b, or `points` for a polyline), rect (corners a and b), round_rect (corners a and b, `corner` radius default 20 mil, or [x, y]), arc (`centre`, `radius`, `start` and `end` angles counter-clockwise), ellipse (`centre`, `radius` [x, y] or one length), polygon (3 or more `points`), bezier (`points`: 4, 7, 10... each curve 3 more) or text (`text` at `at`, `size` default 50 mil, `angle`, `justify` such as middle_centre). `filled` fills a rect, round_rect, ellipse or polygon. Width, above 0, defaults to 10 mil. `unit` (from 1) draws on that unit of a multi-unit part. Returns the shape's `index` for part.shape.remove.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "shape": "rect", "a": ["-100mil", "40mil"], "b": ["100mil", "-40mil"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, shape: String, a: Option<P>, b: Option<P>, centre: Option<P>, radius: Option<Radius>, #[serde(default)] start: f64, #[serde(default = "full")] end: f64, width: Option<Len>, #[serde(default)] filled: bool,
            at: Option<P>, #[serde(default)] text: String, size: Option<Len>, #[serde(default)] angle: f64, justify: Option<sch::Justify>, unit: Option<u32>, #[serde(default)] points: Vec<P>, corner: Option<Radius> }
        fn full() -> f64 {
            360.0
        }
        let a: A = params("part.shape.add", v)?;
        super::super::footprint::needs_part(&a.part)?;
        let width = a.width.map_or(254_000, |w| w.0);
        if width <= 0 {
            return Err(Error::Refused("a symbol line's `width` must be more than 0, such as \"10mil\"".into()));
        }
        let ends = || match (a.a, a.b) {
            (Some(x), Some(y)) if x.pt() != y.pt() => Ok((x.pt(), y.pt())),
            _ => Err(Error::Refused(format!("a {} needs two different points `a` and `b`", a.shape))),
        };
        let points: Vec<Point> = a.points.iter().map(|q| q.pt()).collect();
        let shape = match a.shape.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "line" | "polyline" if points.len() >= 2 => {
                if points.windows(2).all(|w| w[0] == w[1]) {
                    return Err(Error::Refused("a line needs two different `points`".into()));
                }
                sch::Shape::Polyline { points, width }
            }
            "line" => {
                let (x, y) = ends()?;
                sch::Shape::Line { a: x, b: y, width }
            }
            "rect" | "rectangle" => {
                let (x, y) = ends()?;
                if x.x == y.x || x.y == y.y {
                    return Err(Error::Refused("a rect needs two corners that differ both ways".into()));
                }
                sch::Shape::Rect { a: x, b: y, width, filled: a.filled }
            }
            "round_rect" | "rounded_rectangle" | "roundrect" => {
                let (x, y) = ends()?;
                if x.x == y.x || x.y == y.y {
                    return Err(Error::Refused("a round_rect needs two corners that differ both ways".into()));
                }
                let radius = a.corner.map_or(Ok(pt(mm(0.508), mm(0.508))), |r| r.xy("corner"))?;
                sch::Shape::RoundRect { a: x, b: y, radius, width, filled: a.filled }
            }
            "arc" | "circle" => {
                let (Some(c), Some(r)) = (a.centre, a.radius.map(|r| r.xy("radius")).transpose()?.map(|r| r.x)) else { return Err(Error::Refused("an arc needs `centre` and a `radius` more than 0".into())) };
                sch::Shape::Arc { arc: Arc::from_angles(c.pt(), r, a.start, a.end), width }
            }
            "ellipse" => {
                let (Some(c), Some(radius)) = (a.centre, a.radius.map(|r| r.xy("radius")).transpose()?) else { return Err(Error::Refused("an ellipse needs `centre` and `radius` [x, y]".into())) };
                sch::Shape::Ellipse { centre: c.pt(), radius, width, filled: a.filled }
            }
            "polygon" if points.len() >= 3 => sch::Shape::Polygon { points, width, filled: a.filled },
            "polygon" => return Err(Error::Refused("a polygon needs 3 or more `points`, such as [[0, 0], [\"100mil\", 0], [0, \"100mil\"]]".into())),
            "bezier" if points.len() >= 4 && (points.len() - 1) % 3 == 0 => sch::Shape::Bezier { points, width },
            "bezier" => return Err(Error::Refused(format!("a bezier takes 4, 7, 10... `points` (a start, then two control points and an end for each curve); {} were given", points.len()))),
            "text" | "label" => {
                let Some(at) = a.at.or(a.a) else { return Err(Error::Refused("text needs `at`, the point it is anchored to".into())) };
                if a.text.trim().is_empty() {
                    return Err(Error::Refused("give the `text` to draw, such as \"VCC\"".into()));
                }
                let size = a.size.map_or(coppercraft_model::sch_look::TEXT_H, |l| l.0);
                if size <= 0 {
                    return Err(Error::Refused("text `size` must be more than 0, such as \"50mil\"".into()));
                }
                sch::Shape::Text(sch::Text { at: at.pt(), text: a.text.clone(), size, angle: a.angle.rem_euclid(360.0), justify: a.justify.unwrap_or_default(), font: Default::default() })
            }
            k => return Err(Error::Refused(format!("`{k}` is not a symbol shape (use line, rect, round_rect, arc, ellipse, polygon, bezier or text)"))),
        };
        let p = edit(s, &a.part)?;
        let index = on_unit(p, a.unit, |u| {
            u.shapes.push(shape);
            Ok(u.shapes.len() - 1)
        })?;
        Ok(json!({"index": index, "unit": a.unit.unwrap_or(1)}))
    });

cmd!(PART_SHAPE_REMOVE, "part.shape.remove", "Delete Symbol Graphic", "Remove a symbol shape by its `index` (part.get lists them, in order), on unit `unit` (default 1) of a multi-unit part.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "index": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, index: usize, unit: Option<u32> }
        let a: A = params("part.shape.remove", v)?;
        super::super::footprint::needs_part(&a.part)?;
        let p = edit(s, &a.part)?;
        let id = p.id.clone();
        let left = on_unit(p, a.unit, |u| {
            if a.index >= u.shapes.len() {
                return Err(Error::Refused(format!("`{id}` has {} symbol shapes (0 to {})", u.shapes.len(), u.shapes.len().saturating_sub(1))));
            }
            u.remove_shape(a.index);
            Ok(u.shapes.len())
        })?;
        Ok(json!({"shapes": left}))
    });

cmd!(PART_UNIT_ADD, "part.unit.add", "Add Part", "Add a unit to an open part, as Tools > New Part does: a dual op-amp is two units placed apart (U1A, U1B) that share one footprint. The new unit is empty, or a copy of unit `copy` without its pins. Draw on it with `unit` in part.pin.add and part.shape.add. Returns the new unit's number.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "copy": 1}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, copy: Option<u32> }
        let a: A = params("part.unit.add", v)?;
        super::super::footprint::needs_part(&a.part)?;
        let p = edit(s, &a.part)?;
        if p.units.is_empty() {
            p.units.push(p.symbol.clone());
        }
        let mut new = sch::Symbol::default();
        if let Some(n) = a.copy {
            let from = p.units.get((n as usize).wrapping_sub(1)).ok_or_else(|| Error::Refused(format!("`{}` has no unit {n} to copy (1 to {})", p.id, p.units.len())))?;
            new.shapes = from.shapes.clone();
        }
        p.units.push(new);
        Ok(json!({"unit": p.units.len(), "units": p.units.len()}))
    });

cmd!(PART_UNIT_REMOVE, "part.unit.remove", "Remove Part", "Remove unit `unit` (from 1) of a multi-unit part, with its pins and graphics. The units after it move up one. With one unit left the part becomes an ordinary single symbol.", edits: true,
    example: json!({"part": "OPAMP-DUAL-SOIC8-EDIT", "unit": 2}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, unit: u32 }
        let a: A = params("part.unit.remove", v)?;
        super::super::footprint::needs_part(&a.part)?;
        let p = edit(s, &a.part)?;
        if p.units.len() < 2 {
            return Err(Error::Refused(format!("`{}` has one unit, which is its symbol; it cannot be removed", p.id)));
        }
        if a.unit == 0 || a.unit as usize > p.units.len() {
            return Err(Error::Refused(format!("`{}` has units 1 to {}", p.id, p.units.len())));
        }
        p.units.remove(a.unit as usize - 1);
        sync(p);
        if p.units.len() == 1 {
            p.units.clear();
        }
        Ok(json!({"units": p.unit_count()}))
    });
