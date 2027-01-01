//! A selected item that has since gone is skipped; one that is named in `items` is refused.

use coppercraft_engine::Session;
use serde_json::{Value, json};

/// A board with two tracks, both selected, and the second one undone.
fn one_gone() -> (Session, Value) {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
    let mut track = |y: &str| s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, y], ["5mm", y]], "width": "0.2mm"})).unwrap()["ids"][0].clone();
    let items = json!([{"in": "board", "board": 0, "id": track("0")}, {"in": "board", "board": 0, "id": track("2mm")}]);
    s.run("edit.select", json!({"items": items})).unwrap();
    s.run("edit.undo", json!({})).unwrap();
    (s, items)
}

#[test]
fn delete_and_move_act_on_what_is_left_of_the_selection() {
    let (mut s, _) = one_gone();
    assert_eq!(s.run("edit.delete", json!({})).unwrap()["deleted"], 1);
    assert!(s.project.boards[0].items.is_empty());

    let (mut s, _) = one_gone();
    let before = s.project.boards[0].clone();
    s.run("edit.move", json!({"dx": "1mm", "dy": 0})).unwrap();
    assert_ne!(*s.project.boards[0], *before);
}

#[test]
fn items_that_are_sent_must_all_exist() {
    let (mut s, items) = one_gone();
    let before = s.project.boards[0].clone();
    for (cmd, mut v) in [("edit.delete", json!({})), ("edit.move", json!({"dx": "1mm", "dy": 0}))] {
        v["items"] = items.clone();
        let e = s.run(cmd, v).unwrap_err().to_string();
        assert!(e.contains("no item"), "{cmd}: {e}");
        assert_eq!(*s.project.boards[0], *before);
    }
}

#[test]
fn a_selection_that_has_all_gone_is_nothing_selected() {
    let (mut s, _) = one_gone();
    s.run("edit.undo", json!({})).unwrap();
    let e = s.run("edit.delete", json!({})).unwrap_err().to_string();
    assert!(e.contains("nothing selected"), "{e}");
}
