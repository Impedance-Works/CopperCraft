//! The undo history as data, and undoing or redoing several steps at once.

use crate::{no_params, Command, Error, Result, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&EDIT_HISTORY]
}

/// How many steps `edit.undo` or `edit.redo` should take (default 1), refused when more `steps` are asked for than there are.
pub(super) fn steps(command: &str, v: Value, available: usize) -> Result<usize> {
    #[derive(Deserialize)]
    struct A { steps: Option<usize> }
    let Some(n) = params::<A>(command, if v.is_null() { json!({}) } else { v })?.steps else {
        // A plain undo with nothing to undo does nothing, quietly.
        return Ok(available.min(1));
    };
    if n > available {
        let what = if command == "edit.undo" { "undone" } else { "redone" };
        return Err(Error::Refused(format!("only {available} change{} can be {what}; edit.history lists them", if available == 1 { "" } else { "s" })));
    }
    Ok(n)
}

cmd!(EDIT_HISTORY, "edit.history", "Undo History", "List the changes that can be undone (oldest first, the last one is undone first) and those that can be redone (next first). `edit.undo {\"steps\": 3}` goes back three.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("edit.history", v)?;
        let (undo, redo) = s.history();
        Ok(json!({"undo": undo, "redo": redo}))
    });


#[cfg(test)]
mod bounded_tests {
    use crate::UNDO_LIMIT;
    use serde_json::json;

    #[test]
    fn long_scripts_keep_recent_undo_and_redo_without_retaining_every_snapshot() {
        let mut session = crate::session();
        let count = UNDO_LIMIT + 10;
        let commands: Vec<_> = (0..count).map(|i| json!({
            "command": "sch.sheet.add", "params": {"name": format!("Sheet {i}")}
        })).collect();
        session.run_script(&json!(commands)).unwrap();
        assert_eq!(session.history().0.len(), UNDO_LIMIT);
        for _ in 0..UNDO_LIMIT {
            session.undo().unwrap();
        }
        assert!(session.undo().is_none());
        assert_eq!(session.project.sheets.len(), 10);
        for _ in 0..UNDO_LIMIT {
            session.redo().unwrap();
        }
        assert_eq!(session.project.sheets.len(), count);
        assert_eq!(session.history().0.len(), UNDO_LIMIT);
    }
}
