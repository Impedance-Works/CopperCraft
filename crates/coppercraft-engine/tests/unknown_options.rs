//! A misspelled option is refused, on every command, and the refusal names the one meant (#1274).

use serde_json::{Value, json};

fn board() -> coppercraft_engine::Session {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
    s
}

/// No command may answer as if it had done what was asked. Only options that name nothing are
/// given, so none writes a file or reaches a server if this ever fails.
#[test]
fn every_command_refuses_an_option_it_does_not_read() {
    let mut other = vec![];
    for mut s in [coppercraft_engine::session(), board()] {
        let commands: Vec<_> = s.commands().to_vec();
        for c in commands {
            let Err(e) = s.run(c.id, json!({"zz_bogus": 1})) else { other.push(format!("{}: ran", c.id)); continue };
            let e = e.to_string();
            if !e.contains("zz_bogus") && !e.contains("missing field") {
                other.push(format!("{}: {e}", c.id));
            }
        }
    }
    other.sort();
    other.dedup();
    assert!(other.is_empty(), "refused for another reason, so the option may go unread:\n{}", other.join("\n"));
}

/// These read some of their options by hand, so their other options are checked apart.
#[test]
fn options_read_by_hand_are_checked_too() {
    let mut s = board();
    let (sheet, at) = (0, json!(["1000mil", "1000mil"]));
    for (id, p) in [("edit.change", json!({"sheet": sheet, "at": at, "zz_bogus": 1})), ("edit.move.bring_to_front_of", json!({"sheet": sheet, "at": at, "zz_bogus": 1})), ("sch.erc", json!({"show_suppresed": true}))] {
        let e = s.run(id, p).unwrap_err().to_string();
        assert!(e.contains(&format!("for {id}")), "{e}");
    }
    assert!(s.run("sch.erc", json!({"show_suppressed": true})).is_ok());
}

#[test]
fn the_refusal_names_the_option_meant() {
    let mut s = board();
    let refused = |s: &mut coppercraft_engine::Session, id: &str, p: Value| s.run(id, p).unwrap_err().to_string();
    let before = s.project.clone();
    let e = refused(&mut s, "pcb.route", json!({"board": 0, "from": "R1.2", "to": "D1.1", "widht": "0.3mm"}));
    assert!(e.contains(r#"no option "widht" for pcb.route: did you mean "width"?"#), "{e}");
    let e = refused(&mut s, "pcb.pour.add", json!({"board": 0, "layer": "bottom", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"]], "settings": {"remove_island": false}}));
    assert!(e.contains(r#"no option "remove_island""#) && e.contains(r#"did you mean "remove_islands""#), "{e}");
    let e = refused(&mut s, "project.summary", json!({"verbose": true}));
    assert!(e.contains(r#"no option "verbose" for project.summary"#), "{e}");
    assert!(s.project == before, "a refused command changes nothing");
}

/// The guides tell agents to add `discard_unsaved` to these, to lose unsaved work in an open
/// window. In the headless CLI and MCP server there is no window, so it does nothing there.
#[test]
fn an_agents_discard_unsaved_is_accepted_where_there_is_no_window() {
    let missing = std::env::temp_dir().join("cc-no-such-project");
    let asks = [
        ("project.new", json!({"name": "Next"})),
        ("project.open", json!({"path": missing})),
        ("project.import_altium", json!({"path": missing})),
        ("project.import_kicad", json!({"path": missing})),
        ("project.recover", json!({"path": missing})),
        ("vcs.open", json!({"rev": "HEAD"})),
        ("vcs.discard", json!({})),
    ];
    let all = coppercraft_engine::session().commands().iter().filter(|c| c.drops_unsaved()).map(|c| c.id).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(all, asks.iter().map(|a| a.0).collect());
    for (command, mut params) in asks {
        params["discard_unsaved"] = json!(true);
        let said = board().run(command, params).map_or_else(|e| e.to_string(), |_| String::new());
        assert!(!said.contains("discard_unsaved"), "{command}: {said}");
    }
    for command in ["project.save", "sch.erc", "edit.delete"] {
        let said = board().run(command, json!({"discard_unsaved": true, "items": []})).map_or_else(|e| e.to_string(), |_| String::new());
        assert!(said.contains("discard_unsaved"), "{command}: {said}");
    }
}
