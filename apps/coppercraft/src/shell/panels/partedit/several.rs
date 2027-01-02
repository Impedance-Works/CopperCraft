//! Properties with several things selected in the symbol and footprint editor: the fields the pins
//! or the pads share, where a new value goes to every one, then what only pins have: lining them up,
//! their spacing, and each one's own number and name.

use super::super::super::props::{Ed, Field, MIXED, field_row, merged, pair, text};
use super::props::{KINDS, kind, points};
use super::*;
use crate::shell::prop_rows as rows;
use coppercraft_parts::Part;

/// A selected pin: its unit, its place there, and the pin.
type Picked = (u32, usize, sch::Pin);

/// The rows one pin has that several can share.
pub(super) fn pin_fields(p: &sch::Pin) -> Vec<Field> {
    let f = |label: &str, prop: &str, ed: Ed, now: String| Field { section: "Pins", label: label.into(), prop: prop.into(), ed, now, choices: vec![] };
    vec![
        f("Name", "name", Ed::Text, p.name.clone()),
        f("Length (mil)", "length", Ed::Len, mil_num(p.length)),
        f("Type", "type", Ed::Pick(KINDS), kind(p.electrical).into()),
        f("Points", "angle", Ed::Info, (p.angle.rem_euclid(360.0) as i64).to_string()),
        f("Show name", "show_name", Ed::Check, (!p.hide_name).to_string()),
        f("Show number", "show_number", Ed::Check, (!p.hide_number).to_string()),
        f("Hide pin", "hidden", Ed::Check, p.hidden.to_string()),
    ]
}

/// The pins from the first to the last along the line they are on: down when they are spread
/// more that way, else across. True for down.
fn in_line(pins: &[Picked]) -> (bool, Vec<&Picked>) {
    let spread = |v: fn(Point) -> Coord| {
        let each = pins.iter().map(|p| v(p.2.hot()));
        each.clone().max().unwrap_or(0) - each.min().unwrap_or(0)
    };
    let down = spread(|p| p.y) >= spread(|p| p.x);
    let mut line: Vec<&Picked> = pins.iter().collect();
    line.sort_by_key(|p| if down { -p.2.hot().y } else { p.2.hot().x });
    (down, line)
}

/// The step from each pin to the next, or None when it is not the same all along.
fn spacing(pins: &[Picked]) -> Option<Coord> {
    let (down, line) = in_line(pins);
    let step = |a: Point, b: Point| if down { a.y - b.y } else { b.x - a.x };
    let mut steps = line.windows(2).map(|w| step(w[0].2.hot(), w[1].2.hot()));
    let first = steps.next()?;
    steps.all(|s| s == first).then_some(first)
}

/// "4 pins", "1 pad".
fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A small number in words, as in "applies to all four".
fn word(n: usize) -> String {
    ["two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"].get(n.wrapping_sub(2)).map_or(n.to_string(), |w| w.to_string())
}

impl Shell {
    pub(super) fn pe_several_props(&mut self, ui: &mut Ui, part: &Part) {
        let (pins, pads) = (self.pe_selected_pins(part), self.pe_selected_pads(part));
        let all = self.pn.pe.sel.len();
        let graphics = all - pins.len() - pads.len();
        let kinds: Vec<String> = [(pins.len(), "pin"), (pads.len(), "pad"), (graphics, "graphic")].into_iter().filter(|k| k.0 > 0).map(|(n, one)| count(n, one)).collect();
        let (title, under) = match kinds.as_slice() {
            [one] if graphics == 0 => (one.clone(), format!("A change here applies to all {}", word(all))),
            [one] => (one.clone(), "Drag one to move them all".into()),
            _ => (count(all, "object"), kinds.join(", ")),
        };
        if rows::header_delete(ui, &title, &under, &format!("Delete {title}")) {
            self.pe_command("edit.delete");
            return;
        }
        if !pins.is_empty() {
            self.pe_pins_rows(ui, part, &pins, kinds.len() > 1);
        }
        if !pads.is_empty() {
            let fields = merged(pads.iter().map(|q| pad::shared_fields(&q.1)));
            let id = format!("pads:{}:{:?}", part.id, pads.iter().map(|q| q.0).collect::<Vec<_>>());
            let mut set = vec![];
            rows::section(ui, |ui| {
                if kinds.len() > 1 {
                    rows::heading(ui, "Pads");
                }
                let (places, rest): (Vec<Field>, Vec<Field>) = fields.into_iter().partition(|f| matches!(f.prop.as_str(), "x" | "y" | "w" | "h"));
                if let [x, y, w, h] = places.as_slice() {
                    let at = pair(ui, ("Position", "The middle of each pad, in mm. A new X or Y lines them up."), &id, [("x", &x.now, "X"), ("y", &y.now, "Y")]);
                    let size = pair(ui, ("Size", "In mm"), &id, [("w", &w.now, "W"), ("h", &h.now, "H")]);
                    set.extend(at.into_iter().chain(size).map(|(key, v)| (key.to_string(), json!(v))));
                }
                shared(ui, &id, &rest, &mut set);
            });
            self.pe_set_pads(part, &set);
        }
    }

    /// What the selected pins share, then how they line up, then each one's number and name.
    fn pe_pins_rows(&mut self, ui: &mut Ui, part: &Part, pins: &[Picked], mixed: bool) {
        let fields = merged(pins.iter().map(|(_, _, p)| pin_fields(p)));
        let some = |props: &[&str]| -> Vec<Field> { props.iter().filter_map(|p| fields.iter().find(|f| f.prop == *p).cloned()).collect() };
        let id = format!("pins:{}:{:?}", part.id, pins.iter().map(|q| (q.0, q.1)).collect::<Vec<_>>());
        let mut set = vec![];
        rows::section(ui, |ui| {
            if mixed {
                rows::heading(ui, "Pins");
            }
            shared(ui, &id, &some(&["type", "length"]), &mut set);
            let now = some(&["angle"]).first().and_then(|f| f.now.parse().ok());
            if let Some(a) = points(ui, now) {
                set.push(("angle".into(), json!(a)));
            }
        });
        if pins.len() > 1 {
            rows::section(ui, |ui| self.pe_line_rows(ui, part, pins, &mut set));
        }
        rows::section(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            shared(ui, &id, &some(&["show_name", "show_number", "hidden"]), &mut set);
        });
        self.pe_set_pins(part, set);
        rows::section(ui, |ui| {
            rows::heading(ui, "Names and numbers");
            for (unit, index, pin) in pins {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let id = format!("pin.{}.{unit}.{index}", part.id);
                    let number = text(ui, &format!("{id}.number"), 56.0, &pin.number, "").map(|v| json!({"number": v}));
                    let name = text(ui, &format!("{id}.name"), ui.available_width(), &pin.name, "").map(|v| json!({"name": v}));
                    if let Some(change) = number.or(name) {
                        self.pe_set_pin((*unit, *index), &pin.number, change);
                    }
                });
            }
        });
    }

    /// Line up the pins on the first one's X or Y, and set the step between them.
    fn pe_line_rows(&mut self, ui: &mut Ui, part: &Part, pins: &[Picked], set: &mut Vec<(String, Value)>) {
        let first = pins[0].2.hot();
        let same = |v: fn(Point) -> Coord| pins.iter().all(|p| v(p.2.hot()) == v(first));
        let now = if same(|p| p.x) { Some("x") } else { same(|p| p.y).then_some("y") };
        let choices = [(Some("x"), "X", "Same X: the pins stand in a column"), (Some("y"), "Y", "Same Y: the pins stand in a row")];
        if let Some(Some(axis)) = rows::row(ui, "Line up", "Every pin takes the first one's place across or down", |ui| rows::segmented(ui, ui.available_width(), now, &choices)) {
            set.push((axis.into(), json!(if axis == "x" { first.x } else { first.y })));
        }
        let step = spacing(pins).map_or(MIXED.to_string(), mil_num);
        let typed = rows::row(ui, "Spacing", "From each pin to the next. The first one stays where it is.", |ui| text(ui, &format!("pins:{}:{}:step", part.id, pins.len()), ui.available_width(), &step, "mil"));
        if let Some(typed) = typed {
            self.pe_space_pins(part, &typed);
        }
    }

    /// Put the selected pins `typed` apart along their line, in one undo step.
    fn pe_space_pins(&mut self, part: &Part, typed: &str) {
        let step = serde_json::from_value::<coppercraft_engine::commands::Len>(json!(with_unit(typed, false))).ok().map(|l| l.0).filter(|l| *l > 0);
        let Some(step) = step else {
            self.messages.push(format!("Spacing: \"{typed}\" is not a length above 0. Type one such as 100 or 2.54mm."));
            return;
        };
        let pins = self.pe_selected_pins(part);
        let (down, line) = in_line(&pins);
        let Some(first) = line.first().map(|p| p.2.hot()) else { return };
        let rows: Vec<Value> = line.iter().zip(0..).map(|((unit, index, pin), n)| {
            let at = if down { [pin.hot().x, first.y - n * step] } else { [first.x + n * step, pin.hot().y] };
            json!({"pin": pin.number, "unit": unit, "index": index, "at": at})
        }).collect();
        self.pe_run("part.pins.set", json!({"pins": rows}));
    }

    fn pe_selected_pins(&self, part: &Part) -> Vec<Picked> {
        self.pn.pe.sel.iter().filter_map(|s| match s {
            PeSel::Pin { part: owner, unit, index, number } if *owner == part.id => {
                unit_symbol(part, *unit).pins.get(*index).filter(|p| p.number == *number).map(|p| (*unit, *index, p.clone()))
            }
            _ => None,
        }).collect()
    }

    /// The selected pads with their item ids.
    fn pe_selected_pads(&self, part: &Part) -> Vec<(u64, pcb::Pad)> {
        self.pn.pe.sel.iter().filter_map(|s| if let PeSel::Pad(id) = s { pad_item(part, *id).map(|q| (*id, q.clone())) } else { None }).collect()
    }

    /// Give every selected pin the new values, in one undo step.
    pub(super) fn pe_set_pins(&mut self, part: &Part, set: Vec<(String, Value)>) {
        if set.is_empty() {
            return;
        }
        let mut all = json!({});
        let mut pins: Vec<(Point, Value)> = self.pe_selected_pins(part).into_iter().map(|(unit, index, p)| (p.hot(), json!({"pin": p.number, "unit": unit, "index": index}))).collect();
        for (prop, v) in set {
            // One coordinate lines the pins up, and each keeps its other one.
            match prop.as_str() {
                "x" => pins.iter_mut().for_each(|(at, p)| p["at"] = json!([v, at.y])),
                "y" => pins.iter_mut().for_each(|(at, p)| p["at"] = json!([at.x, v])),
                k => all[k] = v,
            }
        }
        all["pins"] = pins.into_iter().map(|p| p.1).collect();
        self.pe_run("part.pins.set", all);
    }

    /// Give every selected pad the new values, in one undo step.
    pub(super) fn pe_set_pads(&mut self, part: &Part, set: &[(String, Value)]) {
        if set.is_empty() {
            return;
        }
        let pads: Vec<Value> = self.pe_selected_pads(part).iter().map(|(id, q)| {
            let mut row = json!({"pad": q.name, "id": id});
            for (prop, v) in set {
                let typed = v.as_str().map_or_else(|| v.to_string(), str::to_string);
                let new = if prop == "plated" { json!({"plated": v}) } else { pad::change(q, prop, &typed) };
                for (k, v) in new.as_object().into_iter().flatten() {
                    row[k] = v.clone();
                }
            }
            row
        }).collect();
        self.pe_run("part.pads.set", json!({"pads": pads}));
    }
}

/// Rows for `fields`, adding what was set.
fn shared(ui: &mut Ui, id: &str, fields: &[Field], set: &mut Vec<(String, Value)>) {
    for f in fields {
        if let Some(v) = field_row(ui, id, f, "") {
            set.push((f.prop.clone(), v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(s: &Shell) -> Part {
        s.pe_active().unwrap().0
    }

    fn set(k: &str, v: Value) -> Vec<(String, Value)> {
        vec![(k.into(), v)]
    }

    #[test]
    fn selected_pins_change_together_in_one_undo_step_and_show_what_differs() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        for _ in 0..3 {
            s.dispatch("part.pin_editor.add");
        }
        s.pe_run("part.pin.set", json!({"pin": "2", "length": "300mil", "type": "in"})).unwrap();
        s.dispatch("edit.select.all");
        s.pn.pe.sel.truncate(2);
        let p = part(&s);
        let shown = |s: &Shell, prop: &str| merged(s.pe_selected_pins(&part(s)).iter().map(|q| pin_fields(&q.2))).into_iter().find(|f| f.prop == prop).unwrap().now;
        assert_eq!([shown(&s, "length"), shown(&s, "type"), shown(&s, "angle"), shown(&s, "show_name")], [MIXED, MIXED, "180", "true"]);
        s.pe_set_pins(&p, set("length", json!("100mil")));
        s.pe_set_pins(&p, set("type", json!("power")));
        s.pe_set_pins(&p, set("show_name", json!(false)));
        s.pe_set_pins(&p, set("x", json!("-700mil")));
        let now = part(&s).symbol.pins;
        for (new, old) in now.iter().zip(&p.symbol.pins).take(2) {
            assert_eq!((new.length, new.electrical, new.hide_name, new.hide_number), (100 * MIL, sch::PinType::Power, true, false));
            assert_eq!(new.hot(), pt(-700 * MIL, old.hot().y), "lined up, each on its own row");
        }
        assert_eq!(now[2], p.symbol.pins[2], "a pin that is not selected stays as it is");
        assert_eq!([shown(&s, "length"), shown(&s, "type")], ["100", "\"power\""]);
        for _ in 0..4 {
            s.dispatch("edit.undo");
        }
        assert_eq!(part(&s).symbol, p.symbol, "one undo step for each change");
    }

    #[test]
    fn selected_pads_change_together_and_keep_what_was_not_set() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        for (x, h) in [(0, "1mm"), (3, "2mm")] {
            s.pe_run("part.pad.add", json!({"at": [x * 1_000_000, 0], "size": ["1mm", h]})).unwrap();
        }
        s.dispatch("edit.select.all");
        let p = part(&s);
        s.pe_set_pads(&p, &set("w", json!("0.8")));
        s.pe_set_pads(&p, &set("shape", json!("round")));
        let pads = s.pe_selected_pads(&part(&s));
        assert_eq!(pads.iter().map(|q| q.1.size).collect::<Vec<_>>(), [pt(800_000, 1_000_000), pt(800_000, 2_000_000)]);
        assert!(pads.iter().all(|q| q.1.shape == pcb::PadShape::Round));
        let rows = merged(pads.iter().map(|q| pad::shared_fields(&q.1)));
        let now = |prop: &str| rows.iter().find(|f| f.prop == prop).map(|f| f.now.as_str());
        assert_eq!((now("w"), now("h"), now("name"), now("slot")), (Some("0.8"), Some(MIXED), None, None));
        s.dispatch("edit.undo");
        s.dispatch("edit.undo");
        assert_eq!(part(&s).footprint, p.footprint);
    }

    #[test]
    fn a_clicked_pad_shows_its_own_values_and_moves_alone_among_pads_of_its_name() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        let mm = 1_000_000;
        for x in [0, 3, 6] {
            s.pe_run("part.pad.add", json!({"at": [x * mm, 0], "size": ["1mm", "1mm"]})).unwrap();
        }
        for i in &mut s.session.editing[0].footprint.items {
            if let pcb::Kind::Pad(q) = &mut i.kind {
                q.name = "9".into();
            }
        }
        s.dispatch("part.tool.select");
        let pads = |s: &Shell| part(s).footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(q) = &i.kind { Some(q.clone()) } else { None }).collect::<Vec<_>>();
        let shown = |s: &Shell| merged(s.pe_selected_pads(&part(s)).iter().map(|q| pad::shared_fields(&q.1))).into_iter().find(|f| f.prop == "x").unwrap().now;
        for (x, now) in [(3, "3"), (6, "6")] {
            s.pe_click(pt(x * mm, 0), true, 1_000);
            assert_eq!((s.pn.pe.sel.len(), shown(&s).as_str()), (1, now), "Properties shows the pad that was clicked");
        }
        let p = part(&s);
        s.pe_set_pads(&p, &set("y", json!("2")));
        assert_eq!(pads(&s).iter().map(|q| q.at).collect::<Vec<_>>(), [pt(0, 0), pt(3 * mm, 0), pt(6 * mm, 2 * mm)]);
        s.pe_set_pads(&part(&s), &set("paste", json!("-0.1")));
        assert_eq!(pads(&s).iter().map(|q| q.expansion.paste).collect::<Vec<_>>(), [None, None, Some(-100_000)]);
        // Two of the three: a width goes to those two, and no height changes.
        s.pe_run("part.pad.set", json!({"pad": "9", "id": 2, "size": ["1mm", "2mm"]})).unwrap();
        s.opts.shift = true;
        s.pe_click(pt(3 * mm, 0), true, 1_000);
        s.opts.shift = false;
        assert_eq!(s.pn.pe.sel, [PeSel::Pad(3), PeSel::Pad(2)]);
        s.pe_set_pads(&part(&s), &set("w", json!("0.7")));
        assert_eq!(pads(&s).iter().map(|q| q.size).collect::<Vec<_>>(), [pt(mm, mm), pt(700_000, 2 * mm), pt(700_000, mm)]);
    }

    #[test]
    fn spacing_moves_pins_along_their_line_in_one_undo_step() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        for _ in 0..3 {
            s.dispatch("part.pin_editor.add");
        }
        s.dispatch("edit.select.all");
        let p = part(&s);
        assert_eq!(spacing(&s.pe_selected_pins(&p)), Some(100 * MIL));
        s.pe_space_pins(&p, "200");
        let hots = |s: &Shell| part(s).symbol.pins.iter().map(sch::Pin::hot).collect::<Vec<_>>();
        assert_eq!(hots(&s), [0, -200, -400].map(|y| pt(-400 * MIL, y * MIL)));
        s.pe_space_pins(&p, "-5");
        s.pe_space_pins(&p, "wide");
        assert_eq!(spacing(&s.pe_selected_pins(&part(&s))), Some(200 * MIL), "refused, and nothing moved");
        s.dispatch("edit.undo");
        assert_eq!(hots(&s), p.symbol.pins.iter().map(sch::Pin::hot).collect::<Vec<_>>());
        // On a row they go across.
        s.dispatch("edit.select.all");
        s.pe_set_pins(&p, set("y", json!(0)));
        s.pe_run("part.pins.set", json!({"pins": [{"pin": "2", "at": ["-300mil", 0]}, {"pin": "3", "at": ["0mil", 0]}]})).unwrap();
        assert_eq!(spacing(&s.pe_selected_pins(&part(&s))), None);
        s.pe_space_pins(&part(&s), "50mil");
        assert_eq!(hots(&s), [-400, -350, -300].map(|x| pt(x * MIL, 0)));
    }

    #[test]
    fn a_pin_given_a_new_number_stays_selected() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor.add");
        s.dispatch("part.pin_editor.add");
        s.dispatch("edit.select.all");
        s.pe_set_pin((1, 1), "2", json!({"number": "B7"}));
        s.pe_set_pin((1, 0), "1", json!({"number": "B7"}));
        let numbers = s.pe_selected_pins(&part(&s)).into_iter().map(|p| p.2.number).collect::<Vec<_>>();
        assert_eq!(numbers, ["1", "B7"], "a number already used is refused");
    }

    /// The Properties panel itself, drawn: a click on Show number sets both pins.
    #[test]
    fn the_properties_panel_sets_every_selected_pin() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor.add");
        s.dispatch("part.pin_editor.add");
        s.dispatch("edit.select.all");
        let ctx = egui::Context::default();
        let click = |s: &mut Shell, events: Vec<egui::Event>| {
            let mut at = None;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 900.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                s.pe_props(ui);
            });
            out.textures_delta.clear();
            for c in &out.shapes {
                if let egui::Shape::Text(t) = &c.shape && t.galley.text() == "Show number" {
                    at = Some(t.pos + vec2(4.0, 4.0));
                }
            }
            at
        };
        click(&mut s, vec![]);
        let label = click(&mut s, vec![]).expect("the row is there");
        // The box is on the label's row: try along it until it answers.
        for x in (60..200).step_by(6) {
            let pos = pos2(label.x + x as f32, label.y);
            for pressed in [true, false] {
                click(&mut s, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
            if part(&s).symbol.pins[0].hide_number {
                break;
            }
        }
        assert!(part(&s).symbol.pins.iter().all(|p| p.hide_number));
    }
}
