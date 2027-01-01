//! One readable line for Messages from a command's JSON result, instead of raw JSON:
//! `{"count": 9, "stale_pours": [], "violations": [..]}` reads "count 9, 9 violations".

use serde_json::Value;

const MAX: usize = 200;

/// The summary line: scalar fields as `key value`, lists as counts (or the items when short),
/// nested objects in brackets one level deep. Empty and null fields are left out. A result
/// with its own `message` sentence (coppercraft-engine's messages.rs) shows only that.
pub(super) fn line(v: &Value) -> String {
    let s = match v {
        Value::Object(m) if m.get("message").and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty()) => m["message"].as_str().unwrap_or_default().trim().to_string(),
        Value::Object(_) => fields(v, 0),
        _ => scalar(v),
    };
    let s = if s.is_empty() { "done".to_string() } else { s };
    match s.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s,
    }
}

fn fields(v: &Value, depth: usize) -> String {
    let Value::Object(m) = v else { return scalar(v) };
    let mut out = Vec::new();
    // A summary the command wrote itself leads.
    for k in ["summary", "message"] {
        if let Some(t) = m.get(k).and_then(Value::as_str).filter(|t| !t.is_empty()) {
            out.push(t.to_string());
        }
    }
    for (k, v) in m {
        let key = k.replace('_', " ");
        let short_list = |a: &Vec<Value>| a.len() <= 3 && a.iter().all(|x| !x.is_object() && !x.is_array());
        match (k.as_str(), v) {
            ("summary" | "message", Value::String(_)) | (_, Value::Null) => {}
            (_, Value::Array(a)) if a.is_empty() => {}
            (_, Value::Object(o)) if o.is_empty() => {}
            // Created objects by id: "created #12", "created #3, #4", "created 40".
            ("id", Value::Number(n)) if depth == 0 => out.push(format!("created #{n}")),
            ("ids" | "created", Value::Array(a)) if short_list(a) && a.iter().all(Value::is_number) => out.push(format!("created {}", a.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", "))),
            ("ids" | "created", Value::Array(a)) => out.push(format!("created {}", a.len())),
            (_, Value::Array(a)) if short_list(a) => out.push(format!("{key} {}", a.iter().map(scalar).collect::<Vec<_>>().join(", "))),
            (_, Value::Array(a)) => out.push(format!("{} {key}", a.len())),
            (_, Value::Object(_)) if depth == 0 => out.push(format!("{key} ({})", fields(v, 1))),
            (_, Value::Object(o)) => out.push(format!("{key} ({} fields)", o.len())),
            _ => out.push(format!("{key} {}", scalar(v))),
        }
    }
    out.join(", ")
}

/// A number or string as text; a long path shows only its last two parts.
fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) if s.len() > 60 && s.contains('/') => {
            let parts: Vec<&str> = s.rsplit('/').take(2).collect();
            format!(".../{}/{}", parts[1], parts[0])
        }
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Null => String::new(),
        _ => v.to_string(),
    }
}

/// Engine commands that the menus reach under another id.
const MENU_ID: &[(&str, &str)] = &[
    ("pcb.update_from_schematic", "sch.design.update_pcb"),
    ("pcb.drc", "pcb.drc.run"),
    ("sch.erc", "sch.tools.erc"),
    ("pcb.outline.rect", "pcb.design.board_shape.define_from_rectangle"),
    ("pcb.outline.polygon", "pcb.design.board_shape.redefine_board_shape"),
    ("sch.connect", "sch.place.wire"),
    ("sch.place.no_erc", "sch.place.directives.no_erc"),
    ("pcb.component.place", "edit.move.component"),
    ("pcb.route", "pcb.route.interactive"),
    ("pcb.pour.repour", "pcb.tools.repour_all"),
    ("edit.move", "edit.move.move"),
    ("pcb.move", "edit.move.move"),
    ("sch.set_param", "edit.properties"),
    ("sch.set_property", "edit.properties"),
];

/// The menu id to look up for an engine command id.
pub(super) fn menu_id(id: &str) -> &str {
    MENU_ID.iter().find(|(e, _)| *e == id).map_or(id, |(_, m)| m)
}

/// Fix text written for agents ("pcb.component.place each part", "sch.connect {...}") made
/// readable in the app: each command id that `name` knows becomes its menu path or title,
/// and the JSON params after it are dropped.
pub(super) fn for_people(text: &str, name: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(|c: char| c.is_ascii_lowercase()) {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        let len = from.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')).unwrap_or(from.len());
        let word = from[..len].trim_end_matches('.');
        let prev_ok = !out.ends_with(|c: char| c.is_alphanumeric() || c == '/' || c == '_');
        match name(word).filter(|_| prev_ok && word.contains('.')) {
            Some(label) => {
                out.push_str(&label);
                rest = &from[word.len()..];
                // Drop " {...}" params that follow the id.
                if let Some(p) = rest.strip_prefix(" {") {
                    let mut depth = 1;
                    let end = p.char_indices().find(|&(_, c)| {
                        depth += match c { '{' => 1, '}' => -1, _ => 0 };
                        depth == 0
                    });
                    if let Some((i, _)) = end {
                        rest = &p[i + 1..];
                    }
                }
            }
            None => {
                out.push_str(&from[..len.max(1)]);
                rest = &from[len.max(1)..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::{for_people, line};
    use serde_json::json;

    #[test]
    fn fix_text_names_menus_not_command_ids() {
        let name = |id: &str| match super::menu_id(id) {
            "sch.place.wire" => Some("Place > Wire".to_string()),
            "sch.place.directives.no_erc" => Some("Place > Directives > No ERC (P,V,N)".to_string()),
            "edit.move.component" => Some("Edit > Move > Component".to_string()),
            _ => None,
        };
        assert_eq!(
            for_people(r#"wire it with sch.connect {"from": "J1.A5", ...}, or mark it unused with sch.place.no_erc {"pin": "J1.B5"}"#, name),
            "wire it with Place > Wire, or mark it unused with Place > Directives > No ERC (P,V,N)"
        );
        assert_eq!(for_people("pcb.component.place each listed part inside the outline", name), "Edit > Move > Component each listed part inside the outline");
        assert_eq!(for_people("move it (pcb.component.place), or grow it.", name), "move it (Edit > Move > Component), or grow it.");
        assert_eq!(for_people("from jlcpcb.com/parts: unknown.cmd stays", name), "from jlcpcb.com/parts: unknown.cmd stays");
    }

    #[test]
    fn results_read_as_words_not_json() {
        assert_eq!(line(&json!({"annotated": 0})), "annotated 0");
        assert_eq!(line(&json!({"count": 9, "stale_pours": [], "violations": [{"a": 1}, {"a": 2}, {"a": 3}, {"a": 4}]})), "count 9, 4 violations");
        assert_eq!(line(&json!({"new_repository": null, "path": "sumt/Morning.ccprj"})), "path sumt/Morning.ccprj");
        assert_eq!(line(&json!({"ready": false, "nets": ["GND", "3V3"]})), "nets GND, 3V3, ready no");
        assert_eq!(line(&json!({"board": {"name": "M", "layers": {"a": 1}}})), "board (layers (1 fields), name M)");
        assert_eq!(line(&json!({"path": "/a/very/long/folder/that/goes/on/and/on/forever/Project Outputs/Fab/M.zip"})), "path .../Fab/M.zip");
        assert_eq!(line(&json!({})), "done");
        assert_eq!(line(&json!({"id": 12, "net": "GND"})), "created #12, net GND");
        assert_eq!(line(&json!({"ids": [3, 4], "count": 2})), "count 2, created #3, #4");
        assert_eq!(line(&json!({"created": [1, 2, 3, 4, 5]})), "created 5");
        assert_eq!(line(&json!({"summary": "2 parts added", "added": 2})), "2 parts added, added 2");
        assert_eq!(line(&json!({"message": "Added Design Rules Check to Validation", "job": "x.ccoutjob", "group": "Validation"})), "Added Design Rules Check to Validation");
        assert_eq!(line(&json!(null)), "done");
        assert!(!line(&json!({"x": "é".repeat(300)})).contains('{'));
        assert!(line(&json!({"x": "é".repeat(300)})).ends_with("..."));
    }
}
