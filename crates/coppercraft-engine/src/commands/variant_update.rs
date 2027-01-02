//! Several changes to the variants as one step.

use crate::{Command, Error, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&UPDATE]
}

/// The commands project.variant.update takes.
const CHANGES: [&str; 9] = ["add", "rename", "remove", "fit", "set_flags", "exclude", "set_active", "set_param", "alternate"];

cmd!(UPDATE, "project.variant.update", "Update Variants", "Make several changes to the variants as one undo step, as OK in Variant Management does. `changes` is a list run in order, each with the `command` (project.variant.add, rename, remove, fit, set_flags, exclude, set_active, set_param or alternate) and its `params`, which may be left out when it takes none. When one is refused none of them is made, and the error says which.", edits: true,
    example: json!({"changes": [{"command": "project.variant.add", "params": {"name": "Lite"}}, {"command": "project.variant.fit", "params": {"variant": "Lite", "designators": ["R1"], "fitted": false}}]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct Change { command: String, #[serde(default)] params: Value }
        #[derive(Deserialize)]
        struct A { changes: Vec<Change> }
        let a: A = params("project.variant.update", v)?;
        if a.changes.is_empty() {
            return Err(Error::Refused("`changes` is empty: list the changes to make, such as {\"command\": \"project.variant.add\", \"params\": {\"name\": \"Lite\"}}".into()));
        }
        let mut warnings = vec![];
        let n = a.changes.len();
        for (i, c) in a.changes.into_iter().enumerate() {
            if !c.command.strip_prefix("project.variant.").is_some_and(|c| CHANGES.contains(&c)) {
                let names: Vec<String> = CHANGES.iter().map(|c| format!("project.variant.{c}")).collect();
                return Err(Error::Refused(format!("change {} is `{}`, which is not a change to a variant: use one of {}", i + 1, c.command, names.join(", "))));
            }
            let p = if c.params.is_null() { json!({}) } else { c.params };
            let r = s.run_within(&c.command, p).map_err(|e| Error::Refused(format!("change {} ({}): {e}", i + 1, c.command)))?;
            warnings.extend(r["warning"].as_str().map(str::to_string));
        }
        let mut r = json!({"changes": n, "variants": s.project.variants.iter().map(|v| v.name.clone()).collect::<Vec<_>>(), "active": s.project.active_variant().map(|v| v.name.clone())});
        if !warnings.is_empty() {
            r["warning"] = json!(warnings.join("; "));
        }
        Ok(r)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_change_without_params_uses_none() {
        let mut s = crate::session();
        s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
        let r = s.run("project.variant.update", json!({"changes": [{"command": "project.variant.set_active"}]})).unwrap();
        assert_eq!(r["active"], json!(null), "{r}");
        assert!(!s.project.variants[0].active);
    }
}
