//! What the imports of whole projects share.

use crate::Session;
use coppercraft_model::{Project, pcb::Kind, sch};
use serde_json::{Value, json};

/// Fill the project's own library from the parts placed on its sheets and board.
pub(super) fn fill_library(s: &mut Session) {
    for p in super::sch_design::sheet_parts(s) {
        if s.library.get(&p.id) != Some(&p) {
            s.add_project_part(p);
        }
    }
}

/// Make an imported project the open one, and say what is in it.
pub(super) fn show(s: &mut Session, p: Project, warnings: &[String], info: &[String]) -> Value {
    let count = |f: fn(&Kind) -> bool| p.boards.iter().map(|b| b.items.iter().filter(|i| f(&i.kind)).count()).sum::<usize>();
    let mut out = json!({
        "name": p.name,
        "sheets": p.sheets.len(),
        "boards": p.boards.len(),
        "sheet_components": p.sheets.iter().map(|sh| sh.items.iter().filter(|i| matches!(i.kind, sch::Kind::Component(_))).count()).sum::<usize>(),
        "board_components": p.boards.iter().map(|b| b.components.len()).sum::<usize>(),
        "tracks": count(|k| matches!(k, Kind::Track { .. })),
        "vias": count(|k| matches!(k, Kind::Via(_))),
        "pours": count(|k| matches!(k, Kind::Pour(_))),
        "nets": p.boards.iter().map(|b| b.nets.len()).sum::<usize>(),
        "rules": p.boards.iter().map(|b| b.rules.len()).sum::<usize>(),
        "copper_layers": p.boards.iter().map(|b| b.stack.copper_count()).collect::<Vec<_>>(),
        "warnings": warnings,
        "info": info,
    });
    // As project.new and project.open: a part left open would be saved into this project's library.
    let closed = super::close_parts(s);
    if !closed.is_empty() {
        out["parts_closed"] = json!(closed);
    }
    s.replace(p, None);
    s.dirty = true;
    out
}
