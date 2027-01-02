//! The parameters each command takes, stated in one place so that agents get an exact schema. The
//! command itself refuses what it does not take; the tests hold each list to what it reads.

use serde_json::{Map, Value, json};

mod edit;
mod output;
mod part;
mod passed_on;
mod pcb;
mod pcb_place;
mod pcb_tools;
mod project;
mod review;
mod sch;
mod sch_place;

/// One parameter a command takes.
#[derive(Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
    /// Saying "or null" here also lists null as a value the parameter takes.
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
        "pcb.route" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("from", Kind::Pin, true, "Start pad, such as \"R1.2\"."),
            p("to", Kind::Pin, true, "End pad, such as \"D1.2\"."),
            p("width", Kind::Length, false, "Track width; default the Width rule's preferred width."),
            p("layer", Kind::Layer, false, "Copper layer; default the pads' copper layer."),
            p("through", Kind::Any, false, "List of points [x, y] to pass through, or \"via\" or \"via:<layer>\"; default none."),
            p("mode", Kind::Choice(&["walkaround", "shove", "stop", "ignore"]), false, "How to get past other copper; default walkaround."),
            p("corner", Kind::Choice(&["45", "arc45", "90", "arc90", "any"]), false, "Corner style; default \"45\"."),
            p("remove_loops", Kind::Yes, false, "Remove the old way between the same places; default true."),
        ] }),
        "pcb.place.line" => Some(const { &[
            p("board", Kind::Whole, true, "Board index."),
            p("layer", Kind::Layer, true, "Copper layer by number (0 = top) or name."),
            p("points", Kind::Points, true, "Track corners [x, y]; at least two different."),
            p("width", Kind::Length, true, "Track width, above zero."),
            p("net", Kind::Net, false, "Net name; default no net."),
        ] }),
        "pcb.place.via" => Some(const { &[
            p("board", Kind::Whole, true, "Board index."),
            p("at", Kind::Point, true, "Via position [x, y]."),
            p("diameter", Kind::Length, false, "Via pad diameter, above zero; default the RoutingVias rule's preferred size for its net, or 0.6 mm without one."),
            p("hole", Kind::Length, false, "Drill hole diameter, above zero and smaller than the diameter; default the RoutingVias rule's preferred size for its net, or 0.3 mm without one."),
            p("net", Kind::Net, false, "Net name; default the net of the copper it lands on, or \"\" for no net."),
        ] }),
        "edit.move" => Some(const { &[
            p("items", Kind::Any, false, "Items to move as [{in: \"sheet\"|\"board\"|\"part\", ...}]; default the selection."),
            p("dx", Kind::Length, true, "How far to move along X."),
            p("dy", Kind::Length, true, "How far to move along Y."),
            p("inline", Kind::Yes, false, "Split a wire at a two-pin part that lands on it; default false."),
        ] }),
        "sch.place.wire" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("points", Kind::Points, true, "Wire corners [x, y]; at least two."),
            p("width", Kind::Text, false, "Smallest, Small, Medium or Large, or \"default\"; default Small."),
            p("color", Kind::Text, false, "Wire color as #RRGGBB; default the sheet's wire color."),
            p("inline", Kind::Yes, false, "Stop at each pin of a two-pin part the wire crosses; default false."),
        ] }),
        "sch.place.part" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("part", Kind::Text, true, "Library part id, such as \"RES-0603\", or a generic part's name, such as \"Resistor\" (library.generics lists them)."),
            p("package", Kind::Text, false, "Package of a generic part such as \"0603\" or \"SOT-23\"; leave out for a plain part id."),
            p("pinout", Kind::Text, false, "Pinout of a generic part in its package, from the datasheet of the part you will buy, or \"later\" to place its symbol now; leave out for a plain part id."),
            p("at", Kind::Point, true, "Part origin [x, y]."),
            p("rotation", Kind::Angle, false, "Rotation in degrees counter-clockwise; default 0."),
            p("mirror", Kind::Yes, false, "Mirror the part; default false."),
            p("designator", Kind::Text, false, "Designator such as \"R1\"; default the part's prefix with \"?\"."),
            p("value", Kind::Text, false, "Value parameter; default the library part's."),
            p("params", Kind::Any, false, "[{name, value}] parameter overrides; default none."),
            p("mpn", Kind::Text, false, "Manufacturer part number; default the library part's."),
            p("manufacturer", Kind::Text, false, "Manufacturer name; default the library part's."),
            p("find_mpn", Kind::Yes, false, "Fill in an MPN and manufacturer for a value the library has none for; default true."),
            p("unit", Kind::Whole, false, "Unit number of a multi-unit part; default the next unit not yet placed."),
            p("inline", Kind::Yes, false, "Sit a two-pin part in line with a wire it lands on; default false."),
        ] }),
        "sch.place.power_port" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("at", Kind::Point, true, "Connection point [x, y]."),
            p("net", Kind::Net, true, "Net name, such as \"GND\"."),
            p("style", Kind::Choice(&["circle", "arrow", "bar", "wave", "power_ground", "signal_ground", "earth", "gost_arrow", "gost_power_ground", "gost_earth", "gost_bar"]), false, "Symbol style; default \"bar\"."),
            p("angle", Kind::Angle, false, "Rotation in degrees counter-clockwise; default 0."),
        ] }),
        "sch.place.net_label" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("at", Kind::Point, true, "Point on the wire or pin end [x, y]."),
            p("text", Kind::Text, true, "Net name."),
            p("angle", Kind::Angle, false, "Direction in degrees counter-clockwise (0, 90, 180 or 270); default 0."),
            p("font", Kind::Text, false, "\"stroke\" or a bundled family such as Inter, JetBrains Mono or Liberation Sans; default \"stroke\"."),
            p("bold", Kind::Yes, false, "Bold TrueType text; default false."),
            p("italic", Kind::Yes, false, "Italic TrueType text; default false."),
            p("justify", Kind::Choice(&["bottom_left", "bottom_centre", "bottom_right", "middle_left", "middle_centre", "middle_right", "top_left", "top_centre", "top_right"]), false, "Which point of the text sits on at; default \"bottom_left\", or \"bottom_right\" on a left-side pin when angle and justify are left out."),
        ] }),
        _ => passed_on::stated_here(id)
            .or_else(|| edit::stated(id))
            .or_else(|| output::stated(id))
            .or_else(|| part::stated(id))
            .or_else(|| pcb::stated(id))
            .or_else(|| pcb_place::stated(id))
            .or_else(|| pcb_tools::stated(id))
            .or_else(|| project::stated(id))
            .or_else(|| review::stated(id))
            .or_else(|| sch::stated(id))
            .or_else(|| sch_place::stated(id)),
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
    let mut out = property_of_kind(param);
    if param.about.contains("or null") {
        let mut types = match out["type"].take() {
            Value::Array(types) => types,
            one => vec![one],
        };
        types.push("null".into());
        out["type"] = types.into();
    }
    out
}

fn property_of_kind(param: &Param) -> Value {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    /// What is wrong with calling `id` with `given`, going by its list.
    fn wrong(id: &str, given: &Value) -> Option<String> {
        let list = stated(id)?;
        let given = given.as_object()?;
        let unknown = given.keys().find(|k| list.iter().all(|p| p.name != k.as_str())).map(|k| format!("{k} is not in the list"));
        unknown.or_else(|| list.iter().find(|p| p.required && !given.contains_key(p.name)).map(|p| format!("{} is not given", p.name)))
    }

    /// Other spellings a command still takes, left out of its list so that agents see one name.
    const SPELLINGS: &[(&str, &str)] = &[
        ("project.open", "restore_old"),
        ("pcb.tuning.set", "spacing"),
        ("sch.component.replace", "designator"),
        ("sch.component.set_mpn", "designator"),
        ("sch.component.set_package", "designator"),
        ("sch.sheet.template.apply", "sheet_colour"),
        ("sch.sheet.template.apply", "show_reference_zones"),
        ("pcb.place.dimension.datum_dimension", "base"),
        ("pcb.place.dimension.datum_dimension", "origin"),
        ("pcb.place.dimension.ordinate_dimension", "base"),
        ("pcb.place.dimension.ordinate_dimension", "datum"),
        // Read and not used, as the types these commands share with others have them.
        ("edit.select.lasso_select", "a"),
        ("edit.select.lasso_select", "b"),
        ("edit.select.lasso_select", "at"),
        ("edit.select.lasso_select", "item"),
        ("edit.select.lasso_select", "layer"),
        ("edit.select.lasso_select", "scope"),
        ("edit.select.lasso_select", "designators"),
        ("edit.select.lasso_select", "tolerance"),
        ("edit.move.bring_to_front_of", "item"),
        ("edit.move.bring_to_front_of", "board"),
        ("edit.move.send_to_back_of", "item"),
        ("edit.move.send_to_back_of", "board"),
        ("part.supplier.create", "library"),
        ("part.supplier.create", "file"),
        ("part.supplier.create", "replace"),
    ];

    /// Names a command reads for itself, or in the type of another command it hands them to: each with
    /// the params that take it there.
    fn elsewhere() -> Vec<(&'static str, &'static str, Value)> {
        let to = |id, names: &[&'static str], with: Value| names.iter().map(move |n| (id, *n, with.clone())).collect::<Vec<_>>();
        [
            to("reports.export_xlsx", &["path"], json!({})),
            to("export.pdf.bom", &["path"], json!({})),
            to("reports.export_csv", &["path", "report"], json!({})),
            to("reports.export_csv", &["units", "absolute"], json!({"report": "pick_place"})),
            to("part.pads.set", &["part", "pads"], json!({})),
            to("edit.select.lasso_select", &["sheet"], json!({"sheet": 0})),
            to("edit.move.bring_to_front_of", &["items", "of"], json!({})),
            to("edit.move.send_to_back_of", &["items", "of"], json!({})),
            to("part.supplier.create", &["package", "category", "lcsc", "out"], json!({})),
        ]
        .concat()
    }

    /// A session in which every example gets as far as reading its options, and the params to try.
    fn ready() -> (Session, fn(&str, Value) -> Value) {
        let mut s = crate::session();
        s.run("part.new", json!({"id": "RES-0603-WIDE"})).unwrap();
        (s, |id, mut given| {
            // The example's part is already in the starter library.
            if id == "part.supplier.create" {
                given["id"] = json!("NOT-YET-THERE");
            }
            given
        })
    }

    /// What `id` answers to `given` with an option it cannot have, and the names its type reads.
    fn asked(s: &mut Session, id: &str, mut given: Value) -> (String, Vec<&'static str>) {
        given["no_such_option"] = json!(1);
        let (refused, read) = crate::fields_read(|| s.run(id, given));
        (refused.map_or_else(|e| e.to_string(), |_| "it ran".into()), read)
    }

    fn listed(s: &Session) -> Vec<(&'static str, Value, &'static [Param])> {
        s.commands().iter().filter_map(|c| Some((c.id, (c.example)(), stated(c.id)?))).collect()
    }

    /// The names in a list are those the command's own type reads, no more and no fewer.
    #[test]
    fn a_list_names_what_the_command_reads() {
        let ((mut s, fix), mut wrong, elsewhere) = (ready(), vec![], elsewhere());
        for (id, example, list) in listed(&s) {
            let example = fix(id, example);
            let (said, mut read) = asked(&mut s, id, example.clone());
            if !said.contains("no_such_option") {
                wrong.push(format!("{id} takes an option it does not know: {said}"));
                continue;
            }
            let mut names: Vec<_> = list.iter().map(|p| p.name).collect();
            names.sort_unstable();
            read.sort_unstable();
            if !read.is_empty() {
                for (_, name, with) in elsewhere.iter().filter(|e| e.0 == id) {
                    let mut given = example.clone();
                    given.as_object_mut().unwrap().extend(with.as_object().unwrap().clone());
                    given[*name] = given.get(*name).cloned().unwrap_or(json!([[[{}]]]));
                    let (said, more) = asked(&mut s, id, given);
                    if said.contains(&format!("no option \"{name}\"")) {
                        wrong.push(format!("{id} does not read {name}: {said}"));
                    }
                    read.extend(more);
                    read.push(name);
                }
                read.retain(|name| !SPELLINGS.contains(&(id, *name)));
                read.sort_unstable();
                read.dedup();
                if names != read {
                    wrong.push(format!("{id} lists {names:?} and reads {read:?}"));
                }
                continue;
            }
            // A type with a part shared by other commands does not say its names: ask for each.
            for name in names {
                let mut given = example.clone();
                given[name] = json!([[[{}]]]);
                let (said, _) = asked(&mut s, id, given);
                if said.contains(&format!("no option \"{name}\"")) {
                    wrong.push(format!("{id} does not read {name}: {said}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A required one is refused by the command when it is left out, and no other is asked for.
    #[test]
    fn a_list_says_which_are_required() {
        let ((mut s, fix), mut wrong) = (ready(), vec![]);
        for (id, example, list) in listed(&s) {
            for p in list {
                let mut given = fix(id, example.clone());
                given.as_object_mut().unwrap().remove(p.name);
                let (said, _) = asked(&mut s, id, given);
                if said.contains(&format!("missing field `{}`", p.name)) != p.required {
                    wrong.push(format!("{id} {} required {}: {said}", p.name, p.required));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn every_example_passes_its_own_list() {
        for c in crate::session().commands() {
            assert_eq!(wrong(c.id, &(c.example)()), None, "{}", c.id);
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
                if let Some(e) = wrong(id, &params) {
                    panic!("{} step {} ({id}): {e}", file.display(), i + 1);
                }
            }
        }
    }

    #[test]
    fn commands_without_a_list() {
        let s = crate::session();
        let without = s.commands().iter().filter(|c| stated(c.id).is_none()).count();
        assert_eq!(without, 0, "state the parameters of new commands in params.rs");
    }
}
