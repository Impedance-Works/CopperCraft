//! Keeping the change orders that were made, and listing them (see `coppercraft_model::change_order`).

use super::{Change, Kind};
use crate::{Command, Error, Session, params};
use coppercraft_model::change_order::{ChangeOrder, Direction, Made, now};
use serde::Deserialize;
use serde_json::{Value, json};

/// Which board an update is with, and which side it changes.
#[derive(Clone, Copy)]
pub(in crate::commands) struct Of {
    pub direction: Direction,
    pub board: usize,
}

/// Keep the order just made, and put its `id` and `number` in the result. An update that found
/// nothing to change is no order.
pub(super) fn record(s: &mut Session, of: Of, changes: &[Change], left_out: Vec<String>, out: &mut Value) {
    let Some((board, board_name)) = s.project.boards.get(of.board).map(|b| (b.id, b.name.clone())) else { return };
    if changes.is_empty() {
        return;
    }
    let repo = s.path.as_deref().and_then(|p| coppercraft_vcs::open(p).ok());
    let (id, date) = now(&s.project.change_orders);
    s.project.change_orders.push(ChangeOrder {
        id,
        date,
        by: coppercraft_vcs::user_name(repo.as_ref()),
        direction: of.direction,
        board,
        board_name,
        after: repo.and_then(|r| r.head_short()).unwrap_or_default(),
        undone: false,
        changes: changes.iter().map(|c| Made { kind: c.kind.name(), object: c.object.clone(), from: c.from.clone(), to: c.to.clone() }).collect(),
        left_out,
        warnings: out["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)).collect(),
    });
    out["change_order"] = json!({"id": id, "number": s.project.change_orders.len()});
}

/// The heading of the changes of one kind, by the name the record has it under.
pub fn heading(kind: &str) -> String {
    serde_json::from_value::<Kind>(json!(kind)).map_or_else(|_| kind.replace('_', " "), |k| k.title().to_string())
}

/// How many changes of each kind an order made, in the order's own order.
pub fn kinds(o: &ChangeOrder) -> Vec<(&str, usize)> {
    let mut out: Vec<(&str, usize)> = vec![];
    for c in &o.changes {
        match out.iter_mut().find(|(k, _)| *k == c.kind) {
            Some((_, n)) => *n += 1,
            None => out.push((&c.kind, 1)),
        }
    }
    out
}

fn listed(number: usize, o: &ChangeOrder, whole: bool) -> Value {
    let mut v = json!({"number": number, "id": o.id, "date": o.date, "by": o.by, "direction": o.direction, "title": o.title(), "board": o.board_name, "after": o.after, "undone": o.undone, "made": o.changes.len(), "left_out": o.left_out.len(), "kinds": kinds(o).into_iter().map(|(k, n)| (k.to_string(), json!(n))).collect::<serde_json::Map<_, _>>()});
    if whole {
        (v["changes"], v["left_out"], v["warnings"]) = (json!(o.changes), json!(o.left_out), json!(o.warnings));
    }
    v
}

pub(in crate::commands) fn command() -> &'static Command {
    &PROJECT_CHANGE_ORDERS
}

cmd!(PROJECT_CHANGE_ORDERS, "project.change_orders", "Change Orders", "The change orders made in this project, newest first: each run of Update PCB or Update Schematics that changed something, with its `number` (Change Order 4), date, who ran it, `direction` (`to_board` or `to_schematic`), the board, the revision it came `after`, how many changes it `made` and of which `kinds`, and how many were left out. `undone` is true for one that was taken back with Undo. `limit` (default 20) says how many. With `number`, only that order, with every change (`kind`, `object`, `from`, `to`), the ids left out and its warnings. They are saved in <project>.cceco beside the project.", edits: false, effect: Reads,
    example: json!({"limit": 10}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { limit: Option<usize>, number: Option<usize> }
        let a: A = params("project.change_orders", v)?;
        let all = &s.project.change_orders;
        let orders: Vec<Value> = match a.number {
            Some(n) => match n.checked_sub(1).and_then(|k| all.get(k)) {
                Some(o) => vec![listed(n, o, true)],
                None => return Err(Error::Refused(match all.len() {
                    0 => format!("there is no change order {n}: none has been made yet. Run pcb.update_from_schematic or sch.update_from_pcb to make one"),
                    last => format!("there is no change order {n}: the newest is {last}. Run project.change_orders without `number` to list them"),
                })),
            },
            None => all.iter().enumerate().rev().take(a.limit.unwrap_or(20)).map(|(i, o)| listed(i + 1, o, false)).collect(),
        };
        Ok(json!({"total": all.len(), "change_orders": orders}))
    });
