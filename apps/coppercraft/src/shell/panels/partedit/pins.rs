//! The Component Pin Editor window: a part's whole pin table, edited in place.

use crate::shell::dialog::{Part, Popup, Size, button};
use super::{PIN_TYPES, PeSel, mil_num, pad, side, unit_letter, unit_symbol};
use crate::shell::Shell;
use serde_json::{Value, json};

impl Shell {
    /// The Component Pin Editor: every pin of every unit in one table, as Altium's. A cell
    /// applies on Enter or when it loses focus, so each change is one undo step. With several rows
    /// ticked, a type, length, direction or Show given to one of them goes to all (part.pins.set).
    pub(super) fn pe_pin_editor(&mut self, ctx: &egui::Context, part: &coppercraft_parts::Part) {
        if !self.pn.pe.pin_editor {
            return;
        }
        if self.pn.pe.ticked.0 != part.id {
            self.pn.pe.ticked = (part.id.clone(), Default::default());
        }
        let (mut set, mut remove, mut add, mut pick, mut close) = (None, None, false, None, false);
        let units = part.unit_count();
        let pins: Vec<_> = (1..=units).flat_map(|u| unit_symbol(part, u).pins.iter().enumerate().map(move |(index, pin)| (u, index, pin))).collect();
        let count = pins.len();
        let undo = self.keys.shortcut_or("edit.undo", self.context(), "Ctrl+Z");
        let shown = Popup { id: "pin_editor", title: "Component Pin Editor", subtitle: "", size: Size::Large }.show(ctx, |ui, area| match area {
            Part::Body => {
                let ticked = &mut self.pn.pe.ticked.1;
                ticked.retain(|t| pins.iter().any(|(u, index, _)| (*u, *index) == *t));
                egui::ScrollArea::vertical().max_height(ui.available_height()).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Grid::new("pe_pin_editor").num_columns(10).show(ui, |ui| {
                        let mut all = !pins.is_empty() && ticked.len() == pins.len();
                        if ui.checkbox(&mut all, "").on_hover_text("Tick every pin").changed() {
                            *ticked = pins.iter().filter(|_| all).map(|(u, index, _)| (*u, *index)).collect();
                        }
                        for h in ["Designator", "Name", "Type", "Owner", "Show", "Length (mil)", "Points", "Pad", ""] {
                            ui.weak(h);
                        }
                        ui.end_row();
                        for (u, index, pin) in &pins {
                            let n = &pin.number;
                            let mut tick = ticked.contains(&(*u, *index));
                            if ui.checkbox(&mut tick, "").on_hover_text("Tick several pins to change their type, length, direction or Show together").changed() {
                                if tick { ticked.insert((*u, *index)) } else { ticked.remove(&(*u, *index)) };
                            }
                            for (key, now, w) in [("number", n.clone(), 60.0), ("name", pin.name.clone(), 110.0)] {
                                if let Some(v) = super::super::cell(ui, &mut self.pn.pe.cells, format!("pins.{u}.{index}.{key}"), &now, w) {
                                    set = Some((*u, *index, n.clone(), json!({key: v})));
                                }
                            }
                            let now = coppercraft_parts::pintable::type_word(pin.electrical);
                            egui::ComboBox::from_id_salt(("pe_pins_type", u, index)).width(90.0).selected_text(now).show_ui(ui, |ui| {
                                for t in PIN_TYPES {
                                    if ui.selectable_label(now == t, t).clicked() {
                                        set = Some((*u, *index, n.clone(), json!({"type": t})));
                                    }
                                }
                            });
                            ui.label(if units > 1 { unit_letter(*u).to_string() } else { String::new() });
                            let mut show = !pin.hidden;
                            if ui.checkbox(&mut show, "").changed() {
                                set = Some((*u, *index, n.clone(), json!({"hidden": !show})));
                            }
                            if let Some(v) = super::super::cell(ui, &mut self.pn.pe.cells, format!("pins.{u}.{index}.length"), &mil_num(pin.length), 50.0) {
                                set = Some((*u, *index, n.clone(), json!({"length": super::super::with_unit(&v, false)})));
                            }
                            egui::ComboBox::from_id_salt(("pe_pins_side", u, index)).width(60.0).selected_text(side(pin.angle)).show_ui(ui, |ui| {
                                for a in [0.0, 90.0, 180.0, 270.0] {
                                    if ui.selectable_label(pin.angle == a, side(a)).clicked() {
                                        set = Some((*u, *index, n.clone(), json!({"angle": a})));
                                    }
                                }
                            });
                            // The footprint pad this pin lands on, by name, as Altium's pin-to-pad map.
                            if pad(part, n).is_some() { ui.label("yes") } else { ui.colored_label(solidcraft_theme::Tokens::get().error, "none") }.on_hover_text("A pad of the same name in the footprint");
                            ui.horizontal(|ui| {
                                if ui.small_button("Select").on_hover_text("Select it on the symbol").clicked() {
                                    pick = Some((*u, *index, n.clone()));
                                }
                                if ui.small_button("Remove").clicked() {
                                    remove = Some((*u, *index, n.clone()));
                                }
                            });
                            ui.end_row();
                        }
                    });
                });
            }
            Part::Buttons => {
                close |= button(ui, "Close").clicked();
                add |= button(ui, "Add").on_hover_text("A new pin on the shown part, below the lowest left pin (part.pin.add)").clicked();
            }
            Part::Status => {
                let several = match self.pn.pe.ticked.1.len() {
                    0 | 1 => String::new(),
                    n => format!(" {n} ticked: a type, Show, length or direction set on one goes to all {n}."),
                };
                ui.label(format!("{count} pins. Each change applies at once and undoes with {undo}.{several}"));
            }
        });
        self.pn.pe.pin_editor = !shown.close && !close;
        if let Some((u, index, n, p)) = set {
            self.pe_set_pin_row(part, u, index, n, p);
        }
        if let Some((u, index, n)) = remove
            && self.pe_run("part.pin.remove", json!({"pin": n, "unit": u, "index": index})).is_some()
        {
            // The rows below moved up, so the ticks no longer name the same pins.
            self.pn.pe.ticked.1.clear();
            self.pn.pe.sel.retain_mut(|s| {
                if let PeSel::Pin { part: owner, unit, index: selected, .. } = s
                    && *owner == part.id && *unit == u
                {
                    match (*selected).cmp(&index) {
                        std::cmp::Ordering::Equal => return false,
                        std::cmp::Ordering::Greater => *selected -= 1,
                        std::cmp::Ordering::Less => {}
                    }
                }
                true
            });
        }
        if add {
            self.pe_command("part.pin_editor.add");
        }
        if let Some((unit, index, number)) = pick {
            self.pe_select_pin_row(&part.id, unit, index, number);
        }
    }

    /// Apply `change` from row `index` of unit `u` in the Component Pin Editor. When that row is
    /// one of several ticked, a field pins can share goes to all of them in one undo step.
    fn pe_set_pin_row(&mut self, part: &coppercraft_parts::Part, u: u32, index: usize, n: String, mut change: Value) {
        let ticked = &self.pn.pe.ticked.1;
        let own = change.get("number").is_some() || change.get("name").is_some();
        if !own && ticked.len() > 1 && ticked.contains(&(u, index)) {
            change["pins"] = ticked.iter().filter_map(|(u, i)| Some(json!({"pin": unit_symbol(part, *u).pins.get(*i)?.number, "unit": u, "index": i}))).collect();
            self.pe_run("part.pins.set", change);
            return;
        }
        change["pin"] = json!(n);
        change["unit"] = json!(u);
        change["index"] = json!(index);
        let new = change["number"].as_str().map(str::to_string);
        let was = PeSel::Pin { part: part.id.clone(), unit: u, index, number: n };
        if self.pe_run("part.pin.set", change).is_some()
            && let Some(m) = new
            && let Some(s) = self.pn.pe.sel.iter_mut().find(|s| **s == was)
        {
            *s = PeSel::Pin { part: part.id.clone(), unit: u, index, number: m };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_on_a_ticked_row_goes_to_every_ticked_pin_in_one_undo_step() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        for _ in 0..3 {
            s.dispatch("part.pin_editor.add");
        }
        let part = |s: &Shell| s.pe_active().unwrap().0;
        let types = |s: &Shell| part(s).symbol.pins.iter().map(|p| coppercraft_parts::pin_type_name(p.electrical)).collect::<Vec<_>>();
        let before = types(&s);
        let p = part(&s);
        s.pn.pe.ticked = (p.id.clone(), [(1, 0), (1, 2)].into());
        s.pe_set_pin_row(&p, 1, 2, "3".into(), json!({"type": "power"}));
        assert_eq!(types(&s), ["power", before[1], "power"]);
        // A row that is not ticked changes alone, and a name is always one pin's own.
        s.pe_set_pin_row(&p, 1, 1, "2".into(), json!({"type": "in"}));
        s.pe_set_pin_row(&p, 1, 0, "1".into(), json!({"name": "VDD"}));
        assert_eq!(types(&s), ["power", "in", "power"]);
        assert_eq!(part(&s).symbol.pins.iter().filter(|p| p.name == "VDD").count(), 1);
        for _ in 0..3 {
            s.dispatch("edit.undo");
        }
        assert_eq!(types(&s), before, "the two ticked pins changed in one step");
    }

    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }

    #[test]
    fn the_pin_editor_shows_every_pin_type_by_its_own_name() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor.add");
        let pin = s.pe_active().unwrap().0.symbol.pins[0].number.clone();
        s.dispatch("part.pin_editor");
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        for kind in ["open_collector", "open_emitter", "hiz"] {
            s.pe_run("part.pin.set", json!({"pin": pin, "type": kind})).unwrap();
            let part = s.pe_active().unwrap().0;
            let mut words = vec![];
            for _ in 0..2 {
                words.clear();
                let mut out = ctx.run_ui(input.clone(), |ui| s.pe_pin_editor(ui.ctx(), &part));
                out.textures_delta.clear();
                for shape in &out.shapes {
                    texts(&shape.shape, &mut words);
                }
            }
            assert!(words.iter().any(|w| w == kind), "{kind}: {:?}", words);
            assert!(!words.iter().any(|w| w == "passive"), "{kind}: {:?}", words);
        }
    }
}
