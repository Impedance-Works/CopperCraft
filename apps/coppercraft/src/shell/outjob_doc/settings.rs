//! Changing an output: its settings in Properties and the Configure and Rename windows.

use super::*;
use crate::shell::msgs;

/// The fields of the Configure window for an output's settings (as `outjob.output.set` takes them).
pub(super) fn fields(kind: &str, settings: &Value) -> Vec<(String, Field, Value)> {
    let list = |a: &[Value]| a.iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect::<Vec<_>>().join(", ");
    let formats: &'static [&'static str] = if kind == "netlist" {
        &["text", "protel2", "pads", "telesis", "ki_cad"]
    } else {
        &["csv", "xlsx", "pdf", "tsv", "html"]
    };
    let mut out: Vec<(String, Field, Value)> = settings.as_object().into_iter().flatten().map(|(k, v)| {
        let f = match (k.as_str(), v) {
            ("units", Value::String(s)) => Field::Choice(s.clone(), &["mm", "mil"]),
            ("format", Value::String(s)) => Field::Choice(s.clone(), formats),
            (_, Value::Bool(b)) => Field::Bool(*b),
            (_, Value::Number(n)) => Field::Num(n.as_f64().unwrap_or(0.0)),
            ("mechanical", Value::Null) => Field::Nums(String::new()),
            (_, Value::Array(a)) if !a.is_empty() && a.iter().all(Value::is_number) || k == "mechanical" => Field::Nums(list(a)),
            (_, Value::Array(a)) => Field::Words(list(a)),
            (_, Value::String(s)) => Field::Text(s.clone()),
            (_, other) => Field::Text(other.to_string()),
        };
        (k.clone(), f, v.clone())
    }).collect();
    // A netlist's default format is left out of the file, so show it to offer the others.
    if kind == "netlist" && !out.iter().any(|(k, _, _)| k == "format") {
        out.push(("format".into(), Field::Choice("text".into(), formats), json!("text")));
    }
    out
}

/// The value a field sends to `outjob.output.set`.
fn field_value(f: &Field) -> Value {
    let parts = |s: &str| s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
    match f {
        Field::Bool(b) => json!(b),
        Field::Num(n) => json!(n),
        Field::Text(s) | Field::Choice(s, _) => json!(s),
        Field::Nums(s) => json!(parts(s).iter().map(|x| x.parse::<i64>().map_or_else(|_| Value::String(x.clone()), |n| json!(n))).collect::<Vec<_>>()),
        Field::Words(s) => json!(parts(s)),
    }
}

/// Why numbers typed in a field cannot be sent, naming the entries to fix.
fn nums_message(key: &str, bad: &[&str]) -> String {
    let what = if bad.len() == 1 { format!("`{}` is not a whole number", bad[0]) } else { format!("`{}` are not whole numbers", bad.join("`, `")) };
    format!("{}: {what}. Use numbers such as 1, 2", setting_label(key))
}

/// The settings that changed, for one `outjob.output.set`.
pub(super) fn changed(fields: &[(String, Field, Value)]) -> serde_json::Map<String, Value> {
    fields.iter().filter_map(|(k, f, was)| {
        let now = field_value(f);
        let same = now == *was || (was.is_null() && now == json!([])) || (now.is_f64() && was.as_f64() == now.as_f64());
        (!same).then(|| (k.clone(), now))
    }).collect()
}

/// One setting edited in place in Properties; returns the new value once an edit is finished (a
/// drag let go, a field left), so each change is one `outjob.output.set` and one undo step.
/// `layers` are the board's layer names for the layer pickers.
fn prop_edit(ui: &mut Ui, salt: &str, key: &str, f: &Field, layers: &[String]) -> Option<Value> {
    let id = egui::Id::unique(("oj-prop", salt, key));
    match f {
        Field::Bool(b) => {
            let mut v = *b;
            ui.checkbox(&mut v, "").changed().then(|| json!(v))
        }
        Field::Num(n) => {
            let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(*n);
            let mut d = egui::DragValue::new(&mut v).speed(0.01).max_decimals(3);
            if key.ends_with("_mm") {
                d = d.suffix(" mm");
            }
            let r = ui.add(d);
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(id, v));
            }
            let busy = r.dragged() || r.has_focus();
            let pending = ui.data(|d| d.get_temp::<f64>(id));
            match pending {
                Some(p) if !busy => {
                    ui.data_mut(|d| d.remove::<f64>(id));
                    (p != *n).then(|| json!(p))
                }
                _ => None,
            }
        }
        Field::Choice(s, choices) => {
            let mut pick = None;
            egui::ComboBox::from_id_salt(id).selected_text(s.as_str()).show_ui(ui, |ui| {
                for c in choices.iter() {
                    if ui.selectable_label(s.as_str() == *c, *c).clicked() && s.as_str() != *c {
                        pick = Some(json!(c));
                    }
                }
            });
            pick
        }
        Field::Words(s) if key == "layers" || key == "exclude" => {
            let chosen: Vec<String> = s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect();
            let shown = if chosen.is_empty() { if key == "layers" { "All layers".to_string() } else { "None".to_string() } } else { chosen.join(", ") };
            let mut out = None;
            egui::ComboBox::from_id_salt(id).selected_text(shown).width(150.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui, |ui| {
                if layers.is_empty() {
                    ui.label("The board has no layers to plot yet");
                }
                for l in layers {
                    let mut on = chosen.contains(l);
                    if ui.checkbox(&mut on, l.as_str()).changed() {
                        let mut next = chosen.clone();
                        if on {
                            next.push(l.clone());
                        } else {
                            next.retain(|x| x != l);
                        }
                        out = Some(json!(next));
                    }
                }
            });
            out
        }
        Field::Text(s) | Field::Nums(s) | Field::Words(s) => {
            let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| s.clone());
            let hint = if matches!(f, Field::Text(_)) { "default" } else { "comma separated" };
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(150.0).hint_text(hint));
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(id, text.clone()));
            }
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id));
                let now = match f {
                    Field::Nums(_) => Field::Nums(text),
                    Field::Words(_) => Field::Words(text),
                    _ => Field::Text(text),
                };
                return (now != *f).then(|| field_value(&now));
            }
            None
        }
    }
}

/// The layer names of a board's Gerber files: the part of each file name after its last '-'.
fn gerber_layers(board: &coppercraft_model::pcb::Board) -> Vec<String> {
    coppercraft_gerber::render(board, &coppercraft_gerber::Options::default())
        .into_iter()
        .filter(|(n, _)| n.ends_with(".gbr"))
        .map(|(n, _)| coppercraft_outjob::layer_of(&n).to_string())
        .collect()
}

impl Shell {
    /// The Rename window of one output.
    pub(super) fn oj_rename_window(&mut self, ctx: &egui::Context) {
        let Some((job, output, mut name, container)) = self.oj.rename.clone() else { return };
        let (mut ok, mut cancel) = (false, false);
        let title = if container { "Rename Container" } else { "Rename Output" };
        let shown = Popup { id: "outjob_rename", title, subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(260.0));
                keep_focus(ui, &r);
            }
            Part::Buttons => {
                ok |= main_button(ui, "OK", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        if ok || shown.enter {
            let done = if container {
                self.engine("outjob.container.set", json!({"job": job, "container": output, "name": name.trim()})).map(|v| (v["container"].as_str().map(String::from), None))
            } else {
                self.engine("outjob.output.rename", json!({"job": job, "output": output, "name": name.trim()})).map(|v| (None, v["output"].as_str().map(String::from)))
            };
            match done {
                Some((c, o)) => {
                    self.oj.rename = None;
                    if let Some(c) = c {
                        self.oj.focus = Some((job.clone(), c));
                    }
                    if let Some(o) = o {
                        self.oj.selected = Some((job, o));
                    }
                }
                // Keep the window open so the name can be fixed; Messages says what is wrong.
                None => self.oj.rename = Some((job, output, name, container)),
            }
        } else if cancel || shown.close {
            self.oj.rename = None;
        } else {
            self.oj.rename = Some((job, output, name, container));
        }
    }

    /// The Gerber layer names of `board`, worked out again only after an edit.
    fn oj_layers(&mut self, board: usize) -> Vec<String> {
        let key = (self.session.edits, board);
        if let Some(l) = self.oj.layers.as_ref().filter(|(k, _)| *k == key).map(|(_, l)| l.clone()) {
            return l;
        }
        let l = self.session.project.boards.get(board).map(|b| gerber_layers(b)).unwrap_or_default();
        self.oj.layers = Some((key, l.clone()));
        l
    }

    /// Properties with an Export Set tab active: the selected output's settings, as Altium shows
    /// them, or "Nothing selected". Never the schematic's Document Options.
    pub(in crate::shell) fn oj_props(&mut self, ui: &mut Ui) {
        let Some(path) = self.oj_active() else { return };
        let t = solidcraft_theme::Tokens::get();
        let job = self.oj.job(&path).ok();
        let sel = self.oj.selected.clone().filter(|(p, _)| *p == path).map(|(_, id)| id);
        let board = self.oj.board.min(self.session.project.boards.len().saturating_sub(1));
        let layers = self.oj_layers(board);
        let mut shown = false;
        let mut set: Option<(String, Value)> = None;
        let mut bad: Option<String> = None;
        let mut enable: Option<bool> = None;
        if let (Some(job), Some(id)) = (&job, &sel) {
            for (c, o) in job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| (c, o))) {
                if format!("{}/{}", c.name, o.name) != *id {
                    continue;
                }
                shown = true;
                ui.label(RichText::new(&o.name).strong());
                ui.label(RichText::new(format!("{}, in {}", kind_title(&o.kind), c.name)).color(t.text_dim));
                ui.add_space(t.space_6);
                let settings = serde_json::to_value(&o.kind).ok().map(|v| v["settings"].clone()).unwrap_or(Value::Null);
                let list = fields(o.kind.id(), &settings);
                egui::Grid::new("oj-props").num_columns(2).show(ui, |ui| {
                    ui.label("Enabled");
                    let mut on = o.enabled;
                    if ui.checkbox(&mut on, "").on_hover_text("Off skips this output when its container runs").changed() {
                        enable = Some(on);
                    }
                    ui.end_row();
                    for (k, f, _) in &list {
                        ui.label(setting_label(k)).on_hover_text(k.as_str());
                        if let Some(v) = prop_edit(ui, id, k, f, &layers) {
                            let wrong = if matches!(f, Field::Nums(_)) {
                                let bad: Vec<&str> = v.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                                (!bad.is_empty()).then(|| nums_message(k, &bad))
                            } else {
                                None
                            };
                            match wrong {
                                Some(why) => bad = Some(why),
                                None => set = Some((k.clone(), v)),
                            }
                        }
                        ui.end_row();
                    }
                });
                if list.is_empty() {
                    let what = if o.kind.category() == "Validation" { "Writes an HTML report." } else { "No settings: it draws every sheet and layer it needs." };
                    ui.label(RichText::new(what).color(t.text_dim));
                }
                ui.add_space(t.space_6);
                if ui.button("Configure...").on_hover_text("Change this output's settings").clicked() {
                    let title = format!("{}: {}", o.name, kind_title(&o.kind));
                    self.oj.config = Some(Config { job: path.clone(), output: id.clone(), title, fields: list.clone(), large: false });
                }
            }
        }
        if !shown {
            ui.label("Nothing selected");
            ui.label(RichText::new("Click an output in the Export Set to see its settings here.").color(t.text_dim));
        }
        if let Some(id) = &sel {
            if let Some(on) = enable {
                self.engine("outjob.output.enable", json!({"job": path, "output": id, "enabled": on}));
            }
            if let Some((k, v)) = set {
                let mut settings = serde_json::Map::new();
                settings.insert(k, v);
                self.engine("outjob.output.set", json!({"job": path, "output": id, "settings": settings}));
            }
            if let Some(why) = bad {
                self.messages.note(msgs::Sev::Error, msgs::Kind::General, "", why).source = "Set Output Settings".into();
            }
        }
    }

    /// The Configure window of one output: its settings, applied with OK.
    pub(in crate::shell) fn oj_config_window(&mut self, ctx: &egui::Context) {
        let Some((title, mut fields, large)) = self.oj.config.as_ref().map(|c| (c.title.clone(), c.fields.clone(), c.large)) else { return };
        let t = solidcraft_theme::Tokens::get();
        let (mut ok, mut cancel) = (false, false);
        let shown = Popup { id: "outjob_config", title: &title, subtitle: "", size: if large { Size::Large } else { Size::Medium } }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.spacing_mut().item_spacing = vec2(t.space_8, t.space_6);
                if fields.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("This output has no settings yet: it draws every sheet and layer it needs.").color(t.text_dim));
                    });
                    if crate::shell::soon::shown() {
                        ui.horizontal(|ui| {
                            ui.label("Choose sheets and pages");
                            let r = ui.min_rect();
                            crate::shell::soon::pill(ui, r.right() + 44.0, r.center().y);
                        });
                    }
                } else {
                    egui::Grid::new("outjob-configure-grid").num_columns(2).spacing(vec2(t.space_12, t.space_6)).show(ui, |ui| {
                        for (k, f, _) in fields.iter_mut() {
                            ui.label(setting_label(k)).on_hover_text(k.as_str());
                            match f {
                                Field::Bool(b) => {
                                    ui.checkbox(b, "");
                                }
                                Field::Num(n) => {
                                    ui.add(egui::DragValue::new(n).speed(0.01).max_decimals(3));
                                }
                                Field::Text(s) => {
                                    ui.add(egui::TextEdit::singleline(s).desired_width(240.0).hint_text("default"));
                                }
                                Field::Nums(s) | Field::Words(s) => {
                                    ui.add(egui::TextEdit::singleline(s).desired_width(240.0).hint_text("comma separated"));
                                }
                                Field::Choice(s, choices) => {
                                    egui::ComboBox::from_id_salt(("outjob-cfg", k.as_str())).selected_text(s.as_str()).show_ui(ui, |ui| {
                                        for c in choices.iter() {
                                            ui.selectable_value(s, c.to_string(), *c);
                                        }
                                    });
                                }
                            }
                            ui.end_row();
                        }
                    });
                    if fields.iter().any(|(k, _, _)| k == "include_hover_notes") {
                        ui.add_space(t.space_4);
                        ui.label(RichText::new("The variant is chosen on the output's row: parts it leaves off are crossed out in red. Each kind of object is its own PDF layer a reader can hide.").color(t.text_dim).size(t.font_small));
                    }
                }
            }
            Part::Buttons => {
                ok |= main_button(ui, "OK", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        if ok || shown.enter {
            let cfg = self.oj.config.take();
            if let Some(c) = cfg {
                let bad = fields.iter().find_map(|(k, f, _)| match f {
                    Field::Nums(s) => {
                        let bad: Vec<&str> = s.split(',').map(str::trim).filter(|x| !x.is_empty() && x.parse::<i64>().is_err()).collect();
                        (!bad.is_empty()).then(|| nums_message(k, &bad))
                    }
                    _ => None,
                });
                if let Some(why) = bad {
                    // Keep the window open so the numbers can be fixed; Messages says what is wrong.
                    self.oj.config = Some(Config { fields, ..c });
                    self.messages.note(msgs::Sev::Error, msgs::Kind::General, "", why).source = "Set Output Settings".into();
                } else {
                    let settings = changed(&fields);
                    if !settings.is_empty() && self.engine("outjob.output.set", json!({"job": c.job, "output": c.output, "settings": settings})).is_none() {
                        // Keep the window open so the setting can be fixed; Messages says what is wrong.
                        self.oj.config = Some(Config { fields, ..c });
                    }
                }
            }
        } else if cancel || shown.close {
            self.oj.config = None;
        } else if let Some(c) = self.oj.config.as_mut() {
            c.fields = fields;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_netlist_offers_every_netlist_format_and_shows_the_default_one() {
        let default = fields("netlist", &json!({"file": ""}));
        let (_, field, was) = default.iter().find(|(k, _, _)| k == "format").expect("the format field is shown");
        assert!(matches!(field, Field::Choice(s, _) if s.as_str() == "text"), "{field:?}");
        assert_eq!(was, &json!("text"));
        for format in coppercraft_outjob::NetlistFormat::ALL {
            let name = serde_json::to_value(format).expect("a format name");
            let name = name.as_str().expect("a string");
            let list = fields("netlist", &json!({"file": "", "format": name}));
            let (_, Field::Choice(_, choices), _) = list.iter().find(|(k, _, _)| k == "format").expect("the format field") else { panic!("not a choice") };
            assert!(choices.contains(&name), "{name} is not in {choices:?}");
        }
    }

    #[test]
    fn an_unparsable_mechanical_layer_is_kept_and_reported() {
        let f = vec![("mechanical".to_string(), Field::Nums("1, x".into()), json!([1]))];
        let c = changed(&f);
        assert_eq!(c.get("mechanical"), Some(&json!([1, "x"])));
        let why = nums_message("mechanical", &["x"]);
        assert!(why.starts_with("Mechanical layers: `x` is not a whole number"), "{why}");
        assert!(why.contains("Use numbers such as 1, 2"), "{why}");
    }
}
