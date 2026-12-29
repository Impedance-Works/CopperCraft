//! The parameters each command takes, stated in one place so that agents get an exact schema
//! and a clear refusal for a wrong or missing name, and the command itself still checks the values.

use serde_json::{Map, Value, json};

/// One parameter a command takes.
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub about: &'static str,
}

/// The shape of a parameter's value.
#[derive(Clone, Copy)]
pub enum Kind {
    Length,
    Angle,
    Whole,
    Text,
    Yes,
    Point,
    Points,
    Choice(&'static [&'static str]),
    Pin,
    Net,
    Layer,
    Any,
}

const fn p(name: &'static str, kind: Kind, required: bool, about: &'static str) -> Param {
    Param { name, kind, required, about }
}

/// The exact parameters of `id`, or None when its list has not been written yet.
pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "pcb.route" => Some(&[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("from", Kind::Pin, true, "Start pad, such as \"R1.2\"."),
            p("to", Kind::Pin, true, "End pad, such as \"D1.2\"."),
            p("width", Kind::Length, false, "Track width; default the Width rule's preferred width."),
            p("layer", Kind::Layer, false, "Copper layer; default the pads' copper layer."),
            p("through", Kind::Points, false, "Points [x, y] to pass through, or \"via\" or \"via:<layer>\"; default none."),
            p("mode", Kind::Choice(&["walkaround", "shove", "stop", "ignore"]), false, "How to get past other copper; default walkaround."),
            p("corner", Kind::Choice(&["45", "arc45", "90", "arc90", "any"]), false, "Corner style; default \"45\"."),
            p("remove_loops", Kind::Yes, false, "Remove the old way between the same places; default true."),
        ]),
        "pcb.place.line" => Some(&[
            p("board", Kind::Whole, true, "Board index."),
            p("layer", Kind::Layer, true, "Copper layer by number (0 = top) or name."),
            p("points", Kind::Points, true, "Track corners [x, y]; at least two."),
            p("width", Kind::Length, true, "Track width."),
            p("net", Kind::Net, false, "Net name; default no net."),
        ]),
        "pcb.place.via" => Some(&[
            p("board", Kind::Whole, true, "Board index."),
            p("at", Kind::Point, true, "Via position [x, y]."),
            p("diameter", Kind::Length, true, "Via pad diameter."),
            p("hole", Kind::Length, true, "Drill hole diameter, smaller than the diameter."),
            p("net", Kind::Net, false, "Net name; default the net of the copper it lands on, or \"\" for no net."),
        ]),
        "edit.move" => Some(&[
            p("items", Kind::Any, false, "Items to move as [{in: \"sheet\"|\"board\"|\"part\", ...}]; default the selection."),
            p("dx", Kind::Length, true, "How far to move along X."),
            p("dy", Kind::Length, true, "How far to move along Y."),
            p("inline", Kind::Yes, false, "Split a wire at a two-pin part that lands on it; default false."),
        ]),
        "sch.place.wire" => Some(&[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("points", Kind::Points, true, "Wire corners [x, y]; at least two."),
            p("width", Kind::Text, false, "Smallest, Small, Medium or Large, or \"default\"; default Small."),
            p("color", Kind::Text, false, "Wire color as #RRGGBB; default the sheet's wire color."),
            p("inline", Kind::Yes, false, "Stop at each pin of a two-pin part the wire crosses; default false."),
        ]),
        "sch.place.part" => Some(&[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("part", Kind::Text, true, "Library part id, such as \"RES-0603\"."),
            p("at", Kind::Point, true, "Part origin [x, y]."),
            p("rotation", Kind::Angle, false, "Rotation in degrees counter-clockwise; default 0."),
            p("mirror", Kind::Yes, false, "Mirror the part; default false."),
            p("designator", Kind::Text, false, "Designator such as \"R1\"; default the part's prefix with \"?\"."),
            p("value", Kind::Text, false, "Value parameter; default the library part's."),
            p("params", Kind::Any, false, "[{name, value}] parameter overrides; default none."),
            p("mpn", Kind::Text, false, "Manufacturer part number; default the library part's."),
            p("manufacturer", Kind::Text, false, "Manufacturer name; default the library part's."),
            p("unit", Kind::Whole, false, "Unit number of a multi-unit part; default the next unit not yet placed."),
            p("inline", Kind::Yes, false, "Sit a two-pin part in line with a wire it lands on; default false."),
        ]),
        "sch.place.power_port" => Some(&[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("at", Kind::Point, true, "Connection point [x, y]."),
            p("net", Kind::Net, true, "Net name, such as \"GND\"."),
            p("style", Kind::Choice(&["circle", "arrow", "bar", "wave", "power_ground", "signal_ground", "earth", "gost_arrow", "gost_power_ground", "gost_earth", "gost_bar"]), false, "Symbol style; default \"bar\"."),
            p("angle", Kind::Angle, false, "Rotation in degrees counter-clockwise; default 0."),
        ]),
        "sch.place.net_label" => Some(&[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("at", Kind::Point, true, "Point on the wire or pin end [x, y]."),
            p("text", Kind::Text, true, "Net name."),
            p("angle", Kind::Angle, false, "Direction in degrees counter-clockwise (0, 90, 180 or 270); default 0."),
            p("font", Kind::Text, false, "\"stroke\" or a bundled family such as Inter, JetBrains Mono or Liberation Sans; default \"stroke\"."),
            p("bold", Kind::Yes, false, "Bold TrueType text; default false."),
            p("italic", Kind::Yes, false, "Italic TrueType text; default false."),
            p("justify", Kind::Choice(&["bottom_left", "bottom_centre", "bottom_right", "middle_left", "middle_centre", "middle_right", "top_left", "top_centre", "top_right"]), false, "Which point of the text sits on at; default \"bottom_left\"."),
        ]),
        _ => None,
    }
}

/// The JSON Schema of a stated parameter list.
pub fn schema(params: &[Param]) -> Value {
    let mut properties = Map::new();
    let mut required = vec![];
    for param in params {
        if param.required {
            required.push(param.name);
        }
        properties.insert(param.name.into(), property(param));
    }
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn property(param: &Param) -> Value {
    let about = param.about;
    match param.kind {
        Kind::Length => json!({"type": ["integer", "string"], "description": format!("{about} Nanometres, or a string with a unit such as \"0.25mm\".")}),
        Kind::Angle => json!({"type": "number", "description": about}),
        Kind::Whole => json!({"type": "integer", "description": about}),
        Kind::Text => json!({"type": "string", "description": about}),
        Kind::Yes => json!({"type": "boolean", "description": about}),
        Kind::Point => json!({"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": ["integer", "string"]}, "description": about}),
        Kind::Points => json!({"type": "array", "items": {"type": "array", "items": {"type": ["integer", "string"]}}, "description": about}),
        Kind::Choice(choices) => json!({"type": "string", "enum": choices, "description": about}),
        Kind::Pin => json!({"type": "string", "description": about}),
        Kind::Net => json!({"type": "string", "description": about}),
        Kind::Layer => json!({"type": ["integer", "string"], "description": about}),
        Kind::Any => json!({"type": ["array", "object", "string", "number", "boolean"], "description": about}),
    }
}

/// Refuse a wrong name, a missing required one, or a choice that is not one of it. Everything else
/// is left to the command.
pub fn check(id: &str, params: &Value) -> Result<(), String> {
    let Some(list) = stated(id) else { return Ok(()) };
    let empty = Map::new();
    let given = params.as_object().unwrap_or(&empty);
    let names: Vec<&str> = list.iter().map(|p| p.name).collect();
    for wrong in given.keys() {
        if names.contains(&wrong.as_str()) {
            continue;
        }
        let hint = nearest(wrong, names.iter().copied()).map(|m| format!(": did you mean \"{m}\"?")).unwrap_or_else(|| ".".into());
        return Err(format!("{id} has no parameter \"{wrong}\"{hint} It takes {}.", names.join(", ")));
    }
    let missing: Vec<String> = list.iter().filter(|p| p.required && given.get(p.name).is_none_or(Value::is_null)).map(|p| format!("\"{}\"", p.name)).collect();
    if !missing.is_empty() {
        return Err(format!("{id} is missing required parameter{}: {}", if missing.len() == 1 { "" } else { "s" }, missing.join(", ")));
    }
    for param in list {
        let Kind::Choice(choices) = param.kind else { continue };
        let Some(value) = given.get(param.name).filter(|v| !v.is_null()) else { continue };
        if !value.as_str().is_some_and(|s| choices.contains(&s)) {
            return Err(format!("{id}: parameter \"{}\" must be one of {}, not {value}", param.name, choices.join(", ")));
        }
    }
    Ok(())
}

fn nearest<'a>(wrong: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (wrong.chars().count() / 4).clamp(2, 3);
    names.filter_map(|name| {
        let d = edits(wrong, name);
        (d <= limit).then_some((d, name))
    }).min_by_key(|(d, _)| *d).map(|(_, name)| name)
}

fn edits(a: &str, b: &str) -> usize {
    let plain = |s: &str| s.chars().filter(|c| !matches!(c, '_' | '-')).flat_map(char::to_lowercase).collect::<Vec<char>>();
    let (a, b) = (plain(a), plain(b));
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_wrong_name_gets_the_nearest_right_one() {
        let e = check("pcb.route", &json!({"from": "R1.2", "to": "D1.2", "widht": "0.2mm"})).unwrap_err();
        assert!(e.contains(r#"pcb.route has no parameter "widht": did you mean "width"?"#), "{e}");
        assert!(e.contains("from") && e.contains("to"), "{e}");
    }

    #[test]
    fn a_missing_required_one_is_named() {
        let e = check("pcb.route", &json!({"to": "D1.2"})).unwrap_err();
        assert!(e.contains("from"), "{e}");
    }

    #[test]
    fn a_bad_choice_lists_the_choices() {
        let e = check("pcb.route", &json!({"from": "R1.2", "to": "D1.2", "mode": "fly"})).unwrap_err();
        assert!(e.contains("walkaround") && e.contains("shove") && e.contains("stop") && e.contains("ignore"), "{e}");
    }

    #[test]
    fn an_unlisted_command_passes() {
        assert_eq!(check("pcb.board.add", &json!({"anything": true})), Ok(()));
    }

    #[test]
    fn every_example_passes_its_own_list() {
        let s = crate::session();
        for c in s.commands() {
            if stated(c.id).is_some() {
                check(c.id, &(c.example)()).unwrap_or_else(|e| panic!("{}: {e}", c.id));
            }
        }
    }

    #[test]
    fn the_worked_examples_pass() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = vec![];
        for dir in ["examples", "bench/specs"] {
            for entry in std::fs::read_dir(root.join(dir)).unwrap() {
                let folder = entry.unwrap().path();
                for name in ["design.json", "reference.json", "golden.json"] {
                    let file = folder.join(name);
                    if file.is_file() {
                        files.push(file);
                    }
                }
            }
        }
        assert!(files.iter().any(|f| f.ends_with("design.json")), "no worked examples under {}", root.display());
        for file in files {
            let value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            for (i, step) in value.as_array().into_iter().flatten().enumerate() {
                let id = step["command"].as_str().unwrap_or_default();
                let params = step.get("params").cloned().unwrap_or(json!({}));
                if let Err(e) = check(id, &params) {
                    panic!("{} step {} ({id}): {e}", file.display(), i + 1);
                }
            }
        }
    }

    #[test]
    fn commands_without_a_list() {
        let s = crate::session();
        let without = s.commands().iter().filter(|c| stated(c.id).is_none()).count();
        assert_eq!(without, 485, "state the parameters of new commands in params.rs; this number may only go down");
    }
}
