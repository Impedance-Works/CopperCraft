//! One plain sentence for each common command's result, put in its `message` field so the app's
//! Messages panel (and an agent's log) says what happened rather than echoing the result's fields.
//! A command that sets its own `message` keeps it.

use serde_json::{Value, json};

/// The commands whose sentence needs their params; the others are described from the result alone.
pub fn wants_params(id: &str) -> bool {
    matches!(id, "edit.rotate" | "edit.mirror" | "edit.align" | "edit.align.align_to_grid" | "edit.align.move_all_components_origin_to_grid" | "edit.spacing" | "pcb.board.options" | "sch.set_param" | "pcb.place.region" | "pcb.component.set" | "pcb.route.unroute" | "sch.place.wire" | "sch.place.net_label" | "sch.place.power_port")
}

/// Add `message` to `v` unless it has one. `picked` is how many items the command acted on
/// (its `items`, else the selection), for the commands whose result does not count them.
pub fn add(id: &str, params: &Value, picked: usize, mut v: Value) -> Value {
    if v.get("message").is_none() && let Some(mut m) = describe(id, params, picked, &v) {
        if let Some(cuts) = v["wires_split"].as_array() {
            let mut names: Vec<String> = cuts.iter().map(|c| text(&c["designator"])).collect();
            names.dedup();
            m += &format!(", {} in line with the wire", names.join(", "));
        }
        if let Some(parts) = v["shorted"].as_array() {
            m += &format!(", {} shorted out", parts.iter().map(text).collect::<Vec<_>>().join(", "));
        }
        if let Some(o) = v.as_object_mut() {
            o.insert("message".into(), json!(m));
        }
    }
    v
}

fn n(k: u64, one: &str, many: &str) -> String {
    format!("{k} {}", if k == 1 { one } else { many })
}

fn num(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_array().map(|a| a.len() as u64)).unwrap_or(0)
}

/// What an alignment did. It arranged every item for distribute, else the moved ones.
fn aligned(mode: &str, picked: usize, moved: u64) -> String {
    let k = n(moved, "item", "items");
    match mode {
        "left" | "right" | "top" | "bottom" => format!("Aligned {k} to the {mode}"),
        "hcenter" | "vcenter" => format!("Centred {k}"),
        "distribute_h" | "distribute_v" => format!("Spaced {} evenly", n(picked as u64, "item", "items")),
        _ => format!("Aligned {k}"),
    }
}

/// What spacing did. It arranged every item for equal spacing, else the moved ones and the first.
fn spaced(mode: &str, picked: usize, moved: u64) -> String {
    match mode {
        "increase" => format!("Widened the gaps between {}", n(moved + 1, "item", "items")),
        "decrease" => format!("Narrowed the gaps between {}", n(moved + 1, "item", "items")),
        _ => format!("Spaced {} evenly", n(picked as u64, "item", "items")),
    }
}

/// A length param as it was given: a string keeps its units, nanometres show in mm.
fn len(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(x) => format!("{}mm", x.as_f64().unwrap_or(0.0) / 1e6),
        _ => v.to_string(),
    }
}

fn text(v: &Value) -> String {
    v.as_str().map(String::from).unwrap_or_else(|| v.to_string())
}

/// A grid length with a space before its unit: "0.25 mm", "25 mil", in the unit the param gave.
fn grid_len(v: &Value) -> String {
    let s = len(v);
    let s = s.trim();
    match s.find(|c: char| c.is_ascii_alphabetic()) {
        Some(i) if i > 0 && !s[..i].ends_with(' ') => format!("{} {}", &s[..i], &s[i..]),
        _ => s.to_string(),
    }
}

/// "U1", "U1 and U2", "U1, U2 and U3", "U1, U2, U3 and 4 more".
fn locked_names(v: &Value) -> String {
    let names: Vec<String> = v.as_array().into_iter().flatten().map(text).collect();
    let more = names.len().saturating_sub(3);
    let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
    let list = match shown.as_slice() {
        [one] => one.to_string(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] if more == 0 => format!("{a}, {b} and {c}"),
        [a, b, c] => format!("{a}, {b}, {c}"),
        _ => String::new(),
    };
    if more > 0 { format!("{list} and {more} more") } else { list }
}

/// What Align To Grid moved, and why it did not move the rest.
fn align_grid(v: &Value, p: &Value) -> String {
    let (moved, on_grid, no_anchor, locked) = (num(&v["moved"]), num(&v["on_grid"]), num(&v["no_anchor"]), num(&v["locked"]));
    let grid = match p.get("grid") {
        Some(g) if g.is_string() || g.is_number() => grid_len(g),
        _ => grid_len(&v["grid"]),
    };
    let anchor = match no_anchor {
        0 => None,
        1 => Some("1 has no anchor".to_string()),
        k => Some(format!("{k} have no anchor")),
    };
    let locked = if locked == 0 {
        None
    } else {
        Some(format!("{} {} locked", locked_names(&v["locked"]), if locked == 1 { "is" } else { "are" }))
    };
    if moved > 0 {
        let mut parts = vec![format!("Moved {moved} onto the {grid} grid")];
        if on_grid > 0 {
            parts.push(format!("{on_grid} {} on it already", if on_grid == 1 { "was" } else { "were" }));
        }
        parts.extend(anchor);
        parts.extend(locked);
        return parts.join(". ");
    }
    if on_grid > 0 && no_anchor == 0 && locked.is_none() {
        return match on_grid {
            1 => format!("Nothing to move: 1 is on the {grid} grid already"),
            k => format!("Nothing to move: all {k} are on the {grid} grid already"),
        };
    }
    let mut parts = Vec::new();
    if on_grid > 0 {
        parts.push(format!("{on_grid} {} on the {grid} grid already", if on_grid == 1 { "is" } else { "are" }));
    }
    parts.extend(anchor);
    parts.extend(locked);
    if parts.is_empty() {
        format!("Nothing moved on the {grid} grid")
    } else {
        format!("Nothing moved: {}", parts.join(". "))
    }
}

fn check(what: &str, v: &Value) -> String {
    let (count, errors) = (num(&v["count"]), num(&v["errors"]));
    check_summary(what, count, errors, v.get("warnings").map_or(count.saturating_sub(errors), num))
}

/// A rule check's result as a sentence: "Design rule check: 3 problems (1 error, 2 warnings)".
pub fn check_summary(what: &str, count: u64, errors: u64, warnings: u64) -> String {
    if count == 0 {
        return format!("{what}: no problems");
    }
    let mut parts = vec![n(errors, "error", "errors")];
    if warnings > 0 {
        parts.push(n(warnings, "warning", "warnings"));
    }
    format!("{what}: {} ({})", n(count, "problem", "problems"), parts.join(", "))
}

fn history(done: &Value, verb: &str, none: &str) -> String {
    match done.as_array().map(Vec::as_slice).unwrap_or_default() {
        [] => none.into(),
        [one] => format!("{verb} {}", text(one)),
        many => format!("{verb} {} changes", many.len()),
    }
}

fn describe(id: &str, p: &Value, picked: usize, v: &Value) -> Option<String> {
    let items = |k: u64| n(k, "item", "items");
    Some(match id {
        "edit.undo" => history(&v["undone"], "Undid", "Nothing to undo"),
        "edit.redo" => history(&v["redone"], "Redid", "Nothing to redo"),
        "edit.select" => match num(&v["selected"]) {
            0 => "Cleared the selection".into(),
            k => format!("Selected {}", items(k)),
        },
        "edit.delete" => format!("Deleted {}", items(num(&v["deleted"]))),
        "edit.move" => format!("Moved {}", items(picked as u64)),
        "edit.rotate" => format!("Rotated {} by {} degrees", items(picked as u64), p.get("angle").map_or("90".into(), text)),
        "edit.mirror" => format!("Mirrored {} {}", items(num(&v["mirrored"])), if p["axis"] == "y" { "top to bottom" } else { "left to right" }),
        "edit.align" => aligned(p["mode"].as_str().unwrap_or(""), picked, num(&v["moved"])),
        "edit.align.align_to_grid" | "edit.align.move_all_components_origin_to_grid" => align_grid(v, p),
        "edit.spacing" => spaced(p["mode"].as_str().unwrap_or(""), picked, num(&v["moved"])),
        "edit.paste" | "edit.paste_special" => format!("Pasted {}", items(num(&v["pasted"]))),
        "edit.paste_array" => format!("Pasted {} ({})", n(num(&v["copies"]), "copy", "copies"), items(num(&v["pasted"]))),
        "sch.place.wire" => format!("Placed a wire of {}", n(num(&p["points"]).saturating_sub(1), "segment", "segments")),
        "sch.place.net_label" => format!("Placed net label {}", text(&p["text"])),
        "sch.place.power_port" => format!("Placed power port {}", text(&p["net"])),
        "sch.place.part" if v["designator"].is_string() => format!("Placed {} ({})", text(&v["designator"]), n(num(&v["pins"]), "pin", "pins")),
        "sch.tools.annotate" => match num(&v["annotated"]) {
            0 => "Every designator already has a number".into(),
            k => format!("Numbered {}", n(k, "designator", "designators")),
        },
        "sch.set_param" => format!("Set {} to {}", p.get("name").map_or("the parameter".into(), text), p.get("value").map_or("nothing".into(), text)),
        "sch.erc" => check("Electrical rules check", v),
        "pcb.drc" => check("Design rule check", v),
        "pcb.flip" => match v["flipped"].as_array().map(Vec::as_slice).unwrap_or_default() {
            [one] => format!("Flipped {} to the {}", text(&one["designator"]), if one["bottom"] == true { "bottom" } else { "top" }),
            many => format!("Flipped {}", n(many.len() as u64, "component", "components")),
        },
        "pcb.items.set" => format!("Changed {}", n(num(&v["changed"]), "object", "objects")),
        "pcb.component.set" => match v.get("components").and_then(Value::as_array) {
            Some(many) => format!("Changed {}", n(many.len() as u64, "component", "components")),
            None => {
                let d = text(&v["component"]["designator"]);
                match p.get("new_designator") {
                    Some(_) => format!("Renamed {} to {d}", p.get("designator").map_or(String::new(), text)),
                    None => format!("Changed {d}"),
                }
            }
        },
        "pcb.board.options" => {
            let mut said = vec![];
            if let Some(g) = p.get("grid") {
                said.push(format!("grid {}", len(g)));
            }
            if let Some(u) = p.get("units") {
                said.push(format!("units {}", text(u)));
            }
            match p.get("origin") {
                Some(Value::Null) => said.push("origin reset".into()),
                Some(o) => said.push(format!("origin {}", o.as_array().map(|a| a.iter().map(len).collect::<Vec<_>>().join(", ")).unwrap_or_default())),
                None => {}
            }
            if said.is_empty() {
                return None;
            }
            format!("Board options: {}", said.join(", "))
        }
        "pcb.pour.repour" => match v["pours"].as_array().map(Vec::as_slice).unwrap_or_default() {
            [] => "No pours to repour".into(),
            [one] => format!("Repoured {}", text(&one["name"])),
            many => format!("Repoured {} pours", many.len()),
        },
        "pcb.route.unroute" => {
            let k = n(num(&v["removed"]), "routing object", "routing objects");
            match p.get("net").or_else(|| p.get("component")) {
                Some(from) => format!("Removed {k} from {}", text(from)),
                None => format!("Removed {k}"),
            }
        }
        "pcb.route.re_route" => format!("Re-routed {} to {}", text(&v["from"]), text(&v["to"])),
        "pcb.place.region" => {
            let kind = match p["kind"].as_str().unwrap_or("copper") {
                "pour_cutout" => "a pour cutout",
                "board_cutout" => "a board cutout",
                "keepout" => "a keepout",
                _ => "a solid region",
            };
            match p.get("net") {
                Some(net) if !net.is_null() => format!("Placed {kind} on {}", text(net)),
                _ => format!("Placed {kind}"),
            }
        }
        "project.save" => {
            let name = v["path"].as_str().and_then(|f| std::path::Path::new(f).file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            format!("Saved {name}{}", if v["new_repository"].is_string() { " and started its revision history" } else { "" })
        }
        "project.variant.set_active" => match &v["active"] {
            Value::Null => "Showing the base design with every part fitted".into(),
            a => format!("Showing variant {}", text(a)),
        },
        "outjob.run" => {
            let outputs = v["outputs"].as_array().map(Vec::as_slice).unwrap_or_default();
            let dirs: Vec<&std::path::Path> = outputs.iter().filter_map(|o| o["path"].as_str()).filter_map(|f| std::path::Path::new(f).parent()).collect();
            // The folder they all went into: the longest one every path starts with.
            let into = dirs.first().and_then(|d| d.ancestors().find(|a| dirs.iter().all(|x| x.starts_with(a)))).and_then(|d| d.file_name()).map(|d| format!(" into {}/", d.to_string_lossy())).unwrap_or_default();
            let warnings = num(&v["warnings"]);
            let w = if warnings > 0 { format!(" ({})", n(warnings, "warning", "warnings")) } else { String::new() };
            format!("Generated {}{into}{w}", n(outputs.len() as u64, "output", "outputs"))
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_results_read_as_sentences() {
        let d = |id: &str, p: Value, v: Value| add(id, &p, 2, v)["message"].as_str().unwrap_or("").to_string();
        assert_eq!(d("edit.undo", json!({}), json!({"undone": ["Move"]})), "Undid Move");
        assert_eq!(d("edit.undo", json!({}), json!({"undone": []})), "Nothing to undo");
        assert_eq!(d("edit.rotate", json!({"angle": 90}), json!({})), "Rotated 2 items by 90 degrees");
        assert_eq!(d("edit.delete", json!({}), json!({"deleted": 1})), "Deleted 1 item");
        assert_eq!(d("pcb.drc", json!({}), json!({"count": 3, "errors": 1})), "Design rule check: 3 problems (1 error, 2 warnings)");
        assert_eq!(d("sch.erc", json!({}), json!({"count": 0, "errors": 0, "warnings": 0})), "Electrical rules check: no problems");
        assert_eq!(d("pcb.route.unroute", json!({"net": "GND"}), json!({"removed": 4})), "Removed 4 routing objects from GND");
        assert_eq!(d("project.variant.set_active", json!({}), json!({"active": null})), "Showing the base design with every part fitted");
        let run = json!({"outputs": [{"path": "/p/Project Outputs/Fab/x.zip"}, {"path": "/p/Project Outputs/Assembly/y.pdf"}], "warnings": ["no Comment"]});
        assert_eq!(d("outjob.run", json!({}), run), "Generated 2 outputs into Project Outputs/ (1 warning)");
        assert_eq!(d("sch.place.wire", json!({"points": [[0, 0], [1, 0], [1, 1]]}), json!({"id": 4})), "Placed a wire of 2 segments");
        assert_eq!(d("sch.place.power_port", json!({"net": "GND"}), json!({"id": 5})), "Placed power port GND");
        assert_eq!(d("sch.place.part", json!({}), json!({"designator": "C?", "pins": 2})), "Placed C? (2 pins)");
        assert_eq!(d("pcb.component.set", json!({"designators": ["R1", "R2"], "locked": true}), json!({"components": [{"designator": "R1"}, {"designator": "R2"}]})), "Changed 2 components");
        assert_eq!(d("pcb.component.set", json!({"designator": "R1", "locked": true}), json!({"component": {"designator": "R1"}})), "Changed R1");
        assert_eq!(d("project.save", json!({}), json!({"path": "/tmp/proj.ccprj", "new_repository": "/tmp/proj"})), "Saved proj.ccprj and started its revision history");
        assert_eq!(d("project.save", json!({}), json!({"path": "/tmp/proj.ccprj", "new_repository": null})), "Saved proj.ccprj");
        // A command's own message stays; a query with nothing set says nothing.
        assert_eq!(d("vcs.commit", json!({}), json!({"message": "Move R1"})), "Move R1");
        assert_eq!(add("pcb.board.options", &json!({"board": 0}), 0, json!({"grid": 1})).get("message"), None);
    }

    #[test]
    fn align_and_spacing_report_the_items_they_arrange() {
        let d = |id: &str, p: Value, picked: usize, v: Value| add(id, &p, picked, v)["message"].as_str().unwrap_or("").to_string();
        assert_eq!(d("edit.align", json!({"mode": "distribute_h"}), 3, json!({"moved": 0})), "Spaced 3 items evenly");
        assert_eq!(d("edit.align", json!({"mode": "distribute_v"}), 4, json!({"moved": 2})), "Spaced 4 items evenly");
        assert_eq!(d("edit.spacing", json!({"mode": "equal", "axis": "h"}), 3, json!({"moved": 0})), "Spaced 3 items evenly");
        assert_eq!(d("edit.spacing", json!({"mode": "increase"}), 3, json!({"moved": 2})), "Widened the gaps between 3 items");
        assert_eq!(d("edit.spacing", json!({"mode": "decrease"}), 3, json!({"moved": 2})), "Narrowed the gaps between 3 items");
    }

    #[test]
    fn align_to_grid_says_what_it_did() {
        let say = |moved: u64, on_grid: u64, no_anchor: u64, locked: &[&str]| {
            align_grid(&json!({"moved": moved, "on_grid": on_grid, "no_anchor": no_anchor, "locked": locked, "grid": 250_000}), &json!({"grid": "0.25 mm"}))
        };
        assert_eq!(say(3, 0, 0, &[]), "Moved 3 onto the 0.25 mm grid");
        assert_eq!(say(0, 4, 0, &[]), "Nothing to move: all 4 are on the 0.25 mm grid already");
        assert_eq!(say(0, 0, 0, &["U1", "U2"]), "Nothing moved: U1 and U2 are locked");
        assert_eq!(say(3, 2, 0, &["U1"]), "Moved 3 onto the 0.25 mm grid. 2 were on it already. U1 is locked");
        assert_eq!(say(0, 0, 0, &["U1", "U2", "U3", "U4", "U5", "U6", "U7"]), "Nothing moved: U1, U2, U3 and 4 more are locked");
        assert_eq!(say(0, 0, 2, &[]), "Nothing moved: 2 have no anchor");
    }
}
