//! Random edits with undo and redo after each, and random partial change orders (#902). The seeds
//! are fixed, so a failure is the same every time.

use crate::variant_identity::Rng;
use coppercraft_engine::{Effect, Session};
use coppercraft_model::{Project, pcb, sch};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// The LED board, routed, with a pour and a variant, and a part open in the part editor.
fn led_board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
    run(&mut s, "pcb.pour.add", json!({"net": "GND", "layer": "bottom", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"], [0, "15mm"]]}));
    run(&mut s, "project.variant.add", json!({"name": "Lite"}));
    run(&mut s, "part.open", json!({"part": "RES-0603", "as": "RES-0603-WIDE"}));
    s.reset_history();
    s
}

fn designators(s: &Session) -> Vec<String> {
    s.project.sch_components().map(|(_, c)| c.designator.clone()).collect()
}

/// A command's example with objects, parts and nets of this design in place of the ones it names.
fn aim(s: &Session, r: &mut Rng, v: &mut Value) {
    let on_board = r.below(3) > 0;
    let ids: Vec<u64> = match (s.project.boards.first(), s.project.sheets.first()) {
        (Some(b), _) if on_board => b.items.iter().map(|i| i.id.0).chain(b.components.iter().map(|c| c.id.0)).collect(),
        (_, Some(sh)) => sh.items.iter().map(|i| i.id.0).collect(),
        _ => vec![],
    };
    let names = designators(s);
    let nets: Vec<String> = s.project.boards.first().map_or_else(Vec::new, |b| b.nets.iter().map(|n| n.name.clone()).collect());
    if ids.is_empty() || names.is_empty() || nets.is_empty() { return }
    let place = |id: u64| if on_board { json!({"in": "board", "board": 0, "id": id}) } else { json!({"in": "sheet", "sheet": 0, "id": id}) };
    let Value::Object(params) = v else { return };
    for (key, v) in params {
        match key.as_str() {
            "id" | "item" => *v = json!(r.pick(&ids)),
            "ids" => *v = json!([r.pick(&ids)]),
            "items" if v[0].is_object() => *v = json!([place(r.pick(&ids)), place(r.pick(&ids))]),
            "items" => *v = json!([r.pick(&ids), r.pick(&ids)]),
            "designator" | "component" if v.is_string() => *v = json!(r.pick(&names)),
            "designators" => *v = json!([r.pick(&names)]),
            "net" => *v = json!(r.pick(&nets)),
            _ => {}
        }
    }
}

type State = (Project, Vec<coppercraft_parts::Part>);

/// The design as it is, without the change orders that were undone: those stay in the history.
fn state(s: &Session) -> State {
    let mut project = s.project.clone();
    if project.change_orders.iter().any(|o| o.undone) {
        project.change_orders.retain(|o| !o.undone);
    }
    (project, s.editing.clone())
}

/// The first lines that differ, so that a failure says what an undo left behind.
fn apart(now: &State, want: &State) -> String {
    let (now, want) = (format!("{now:#?}"), format!("{want:#?}"));
    let lines: Vec<_> = now.lines().zip(want.lines()).enumerate().filter(|(_, (a, b))| a != b).take(8).map(|(n, (a, b))| format!("  {n}: {} instead of {}", a.trim(), b.trim())).collect();
    format!("{} lines instead of {}\n{}", now.lines().count(), want.lines().count(), lines.join("\n"))
}

#[test]
fn every_edit_undoes_and_redoes_exactly() {
    let start = led_board();
    // Commands that write files or ask a server are left to their own tests.
    let edits: Vec<_> = start.commands().iter().copied().filter(|c| c.edits && c.effect() == Effect::Edits).collect();
    let mut r = Rng(902);
    let mut ran = BTreeSet::new();
    for round in 0..ROUNDS {
        let mut s = start.clone();
        // The design after each step that can still be undone, the start first.
        let mut trail = vec![state(&s)];
        let mut log = vec![];
        for _ in 0..40 {
            let c = r.pick(&edits);
            let mut p = (c.example)();
            aim(&s, &mut r, &mut p);
            if r.below(2) == 0 && let Some(b) = s.project.boards.first().filter(|b| !b.items.is_empty()) {
                let id = r.pick(&b.items).id.0;
                run(&mut s, "edit.select", json!({"items": [{"in": "board", "board": 0, "id": id}]}));
            }
            log.push(format!("{} {p}", c.id));
            let at = |what: &str| format!("round {round}: {what}, after\n  {}", log.join("\n  "));
            let result = s.run(c.id, p);
            let now = state(&s);
            let before = trail.last().unwrap();
            if s.history().0.len() < trail.len() {
                assert!(now == *before, "{}", at("the design changed and there is no undo step"));
                continue;
            }
            assert!(result.is_ok(), "{}", at("a refused edit left an undo step"));
            ran.insert(c.id);
            assert_eq!(s.history().0.len(), trail.len(), "{}", at("one edit is one undo step"));
            s.undo();
            assert!(state(&s) == *before, "{}\n{}", at("undo does not give the design from before"), apart(&state(&s), before));
            // One in three stays undone, so later edits also start from an undone design.
            if r.below(3) == 0 { continue }
            s.redo();
            assert!(state(&s) == now, "{}", at("redo does not give the edit again"));
            trail.push(now);
        }
        // All the way back and forward again.
        for (k, want) in trail.iter().enumerate().rev().skip(1) {
            s.undo();
            assert!(state(&s) == *want, "round {round}: undo to step {k}, after\n  {}", log.join("\n  "));
        }
        for (k, want) in trail.iter().enumerate().skip(1) {
            s.redo();
            assert!(state(&s) == *want, "round {round}: redo to step {k}, after\n  {}", log.join("\n  "));
        }
    }
    assert!(ran.len() > 100, "only {} of {} edits ran, so this tests too little", ran.len(), edits.len());
}
const ROUNDS: usize = 15;

#[test]
fn an_edit_made_of_other_edits_is_one_undo_step() {
    let mut s = led_board();
    // Nothing routed, so that every pad can be fanned out.
    s.project.boards[0].items.clear();
    for (id, p, made) in [
        ("edit.smart_paste", json!({"as": "net_labels", "text": "A0\nA1\nA2", "sheet": 0, "at": ["1000mil", "9000mil"]}), "ids"),
        ("pcb.route.fanout.fan_out_component", json!({"board": 0, "component": "R1"}), "fanned"),
    ] {
        s.reset_history();
        let before = state(&s);
        let r = run(&mut s, id, p);
        assert!(r[made].as_array().is_some_and(|m| m.len() > 1), "{id} ran one other edit at most: {r}");
        assert_eq!(s.history().0.len(), 1, "{id}");
        s.undo();
        assert!(state(&s) == before, "{id}: undo takes all of it back");
    }
}

/// Changes the schematic as a person might between two updates of the board.
fn change_schematic(s: &mut Session, r: &mut Rng, k: usize) {
    let d = r.pick(&designators(s));
    let y = format!("{}mil", 4000 + 500 * k);
    let _ = match r.below(7) {
        0 => s.run("sch.set_param", json!({"designator": d, "name": "Value", "value": format!("{k}k7")})),
        1 => s.run("sch.set_param", json!({"designator": d, "name": "Tolerance", "value": format!("{k}%")})),
        2 => s.run("sch.set_param", json!({"designator": d, "name": "Designator", "value": format!("R{}", 50 + k)})),
        3 | 4 => {
            run(s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", y], "designator": format!("R{}", 70 + k), "value": "1k"}));
            let net = r.pick(&["GND", "SENSE", "AUX"]);
            s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1800mil", y], "text": net}))
        }
        5 => s.run("sch.component.replace", json!({"designator": d, "part": "RES-0805"})),
        _ => {
            let part = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == d)).unwrap().id.0;
            s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": part}]}))
        }
    };
}

/// The ids in a list of changes, and those with a problem, which no update makes.
fn listed(changes: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
    let ids = |all: bool| changes.as_array().unwrap().iter().filter(|c| all || !c["problem"].is_null()).map(|c| c["id"].as_str().unwrap().to_string()).collect();
    (ids(true), ids(false))
}

/// What the board says about each part, but not where it is, which depends on the order of updates,
/// nor its hidden parameters.
fn parts(s: &Session) -> BTreeSet<String> {
    let b = &s.project.boards[0];
    b.components.iter().map(|c| {
        let pads: BTreeSet<_> = c.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.name.clone(), p.net.and_then(|n| b.net_name(n)))),
            _ => None,
        }).collect();
        let params: BTreeSet<_> = c.params.iter().filter(|p| !p.name.starts_with('_')).map(|p| (&p.name, &p.value)).collect();
        format!("{} {} {pads:?} {params:?}", c.designator, c.footprint.name)
    }).collect()
}

#[test]
fn any_part_of_a_change_order_can_be_left_out_and_made_later() {
    const UPDATE: &str = "pcb.update_from_schematic";
    let start = led_board();
    let mut left_some = 0;
    for seed in 1..=ORDERS {
        let mut r = Rng(seed);
        let mut s = start.clone();
        for k in 0..2 + r.below(6) {
            change_schematic(&mut s, &mut r, k);
        }
        let list = run(&mut s, UPDATE, json!({"preview": true}))["changes"].clone();
        let (all, stuck) = listed(&list);
        let asked: BTreeSet<String> = all.iter().filter(|_| r.below(3) == 0).cloned().collect();
        // What needs a change that is left out is left out too.
        let mut left = asked.clone();
        loop {
            let more: Vec<String> = list.as_array().unwrap().iter().filter(|c| c["needs"].as_array().is_some_and(|n| n.iter().any(|n| left.contains(n.as_str().unwrap())))).map(|c| c["id"].as_str().unwrap().to_string()).filter(|c| !left.contains(c)).collect();
            if more.is_empty() { break }
            left.extend(more);
        }
        left_some += usize::from(!left.is_empty() && left.len() < all.len());
        let mut whole = s.clone();
        run(&mut whole, UPDATE, json!({}));

        let (before, steps) = (s.project.clone(), s.history().0.len());
        let reply = run(&mut s, UPDATE, json!({"leave_out": asked}));
        let said: BTreeSet<String> = reply["left_out"].as_array().map_or_else(Default::default, |l| l.iter().map(|v| v.as_str().unwrap().to_string()).collect());
        assert_eq!(said, left, "seed {seed}: asked for {asked:?} of {list:#}");
        let after = run(&mut s, UPDATE, json!({"preview": true}))["changes"].clone();
        // Copper that could not follow two pads at once can follow the one left out, and its old net
        // goes with it: that removal waits for something left out.
        let waits = |c: &&Value| c["kind"] == "remove_net" && c["needs"].as_array().is_some_and(|n| n.iter().any(|n| left.contains(n.as_str().unwrap())));
        let emptied: BTreeSet<String> = after.as_array().unwrap().iter().filter(waits).map(|c| c["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(&listed(&after).0 - &(&emptied - &left), left.union(&stuck).cloned().collect(), "seed {seed}: what was left out is offered again and nothing else; asked for {asked:?} of {list:#}");
        if s.history().0.len() > steps {
            let made = s.project.clone();
            s.undo();
            // The change order itself stays in the project's history, marked undone. A step that made
            // none of the listed changes is no order.
            let made_some = all.iter().any(|c| !left.contains(c) && !stuck.contains(c));
            let orders = s.project.change_orders.clone();
            assert_eq!(orders.len(), before.change_orders.len() + usize::from(made_some), "seed {seed}: an order for what was made; asked for {asked:?} of {list:#}");
            assert!(!made_some || orders.last().unwrap().undone, "seed {seed}: the undone order is kept");
            assert!(s.project == Project { change_orders: orders, ..before }, "seed {seed}: one undo takes it all back");
            s.redo();
            assert!(s.project == made, "seed {seed}: redo makes it again");
        }
        run(&mut s, UPDATE, json!({}));
        assert_eq!(parts(&s), parts(&whole), "seed {seed}: in two parts or in one, the board is the same; asked for {asked:?} of {list:#}");
    }
    assert!(left_some > 40, "only {left_some} of {ORDERS} change orders were made in part");
}
const ORDERS: u64 = 60;
