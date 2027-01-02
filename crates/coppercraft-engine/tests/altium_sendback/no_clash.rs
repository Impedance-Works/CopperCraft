//! One side alone changed something, and a load was refused as if both had.

use coppercraft_model::rules::RuleKind;
use super::*;
use super::named::{begun, find, on_sheet, send, there};
use coppercraft_model::sch;

const RELOAD: &str = "project.reload_altium";

/// A level that is the one a check has anyway is no line in Altium's file.
#[test]
fn a_check_set_to_the_level_it_has_anyway_is_no_edit() {
    let (mut s, dir) = begun("level");
    let set = |s: &mut Session, l: &str| _ = run(s, "sch.erc.set_level", json!({"kind": "single_pin_net", "level": l}));
    set(&mut s, "No Report");
    label(&mut s, 0, 1400, 1000, "SCK");
    send(&mut s, &dir);
    there(&dir, |a| set(a, "Warning"));
    run(&mut s, RELOAD, json!({"keep": true}));
    assert_eq!(coppercraft_model::param(&s.project.params, "ErcLevel.single_pin_net"), Some("Warning"));
    _ = std::fs::remove_dir_all(dir);
}

/// A part deleted here after an export in which only the project file (`false`) or only the sheet
/// changed: what the variant says of it is as it was sent.
#[test]
fn a_part_with_a_variant_deleted_after_it_was_sent() {
    for sheet in [false, true] {
        let (mut s, dir) = begun("variant-then-deleted");
        let set = |s: &mut Session, d: &str| _ = run(s, "project.variant.set_param", json!({"designator": d, "name": "Value", "value": "3R", "variant": "Lite"}));
        set(&mut s, "R4");
        if sheet {
            send(&mut s, &dir);
            run(&mut s, RELOAD, json!({"keep": true}));
            for x in [1400, 1500] {
                label(&mut s, 0, x, 1000, "SCK");
            }
        }
        send(&mut s, &dir);
        let id = find(&s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R4"));
        run(&mut s, "edit.delete", json!({"items": on_sheet(id)}));
        if let Err(e) = s.run(RELOAD, json!({"keep": true})) {
            assert!(e.to_string().contains("from_export"), "{sheet}: {e}");
            run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
        }
        assert!(part(&s, "R4").is_none(), "{sheet}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// Without the symbol of its sheet, a part on the board is read as the one of another symbol of
/// that sheet. That is no edit on either side.
#[test]
fn a_part_of_a_deleted_sheet_symbol_can_be_moved() {
    for here in [false, true] {
        let (mut s, dir) = begun("symbol-deleted");
        let mut symbols: Vec<_> = s.project.sheets[0].items.iter().filter(|i| matches!(i.kind, sch::Kind::SheetSymbol(_))).map(|i| i.id).collect();
        let last = symbols.pop().unwrap();
        assert!(!symbols.is_empty());
        run(&mut s, "edit.delete", json!({"items": on_sheet(last)}));
        send(&mut s, &dir);
        let moved = |s: &mut Session| _ = run(s, "pcb.component.place", json!({"at": ["100mil", "3260mil"], "board": 0, "bottom": false, "designator": "R5B"}));
        if here { moved(&mut s) } else { there(&dir, moved) }
        if let Err(e) = s.run(RELOAD, json!({"keep": true})) {
            assert!(e.to_string().contains("from_export"), "{here}: {e}");
            run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
        }
        let at = s.project.boards[0].components.iter().find(|c| c.designator == "R5B").unwrap().placement.at;
        assert_eq!((at.x, at.y), (2_540_000, 82_804_000), "{here}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// A variant line of a part that was deleted in Altium stays in the project file. It says nothing
/// of a part placed later.
#[test]
fn a_new_part_gets_nothing_a_variant_said_of_a_deleted_one() {
    let (mut s, dir) = begun("variant-of-deleted");
    run(&mut s, "project.variant.set_param", json!({"designator": "R1", "name": "Value", "value": "4R", "variant": "Lite"}));
    send(&mut s, &dir);
    there(&dir, |a| {
        let id = find(a, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R1"));
        run(a, "edit.delete", json!({"items": on_sheet(id)}));
    });
    run(&mut s, RELOAD, json!({"keep": true}));
    run(&mut s, "project.save", json!({"path": dir.join("one/S.ccprj"), "overwrite": true}));
    run(&mut s, "sch.place.part", json!({"at": ["2000mil", "9800mil"], "designator": "X16", "part": "LED-0603", "sheet": 0, "value": "16k"}));
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    let o = opened(&dir);
    assert!(o.project.variants[0].overrides.iter().all(|o| matches!(o.0, coppercraft_model::PartRef::Name { .. })), "{:?}", o.project.variants);
    _ = std::fs::remove_dir_all(dir);
}

/// A rule made here and sent comes back with the empty table Altium writes, and with another
/// priority once Altium has one more: neither is an edit there.
#[test]
fn a_rule_added_on_each_side_is_no_clash() {
    let (mut s, dir) = begun("rule-each");
    let rule = |s: &mut Session, n: &str, g: &str| _ = run(s, "rules.set", json!({"board": 0, "kind": "Clearance", "name": n, "scope1": "InNet('GND')", "scope2": "All", "values": {"GAP": g}}));
    rule(&mut s, "Gap12", "0.5mm");
    send(&mut s, &dir);
    there(&dir, |a| rule(a, "Gap15", "0.8mm"));
    run(&mut s, RELOAD, json!({"keep": true}));
    let names: Vec<_> = s.project.boards[0].rules.iter().filter(|r| r.name().starts_with("Gap")).map(|r| r.name().to_string()).collect();
    assert_eq!(names, ["Gap12", "Gap15"]);
    _ = std::fs::remove_dir_all(dir);
}

/// The same with a rule that was never sent: the priorities of the others move on both sides.
#[test]
fn a_rule_added_here_and_not_sent_is_no_clash_with_one_added_there() {
    let (mut s, dir) = begun("rule-unsent");
    let rule = |s: &mut Session, n: &str, g: &str| _ = run(s, "rules.set", json!({"board": 0, "kind": "Clearance", "name": n, "scope1": "InNet('GND')", "scope2": "All", "values": {"GAP": g}}));
    there(&dir, |a| rule(a, "Gap15", "0.8mm"));
    rule(&mut s, "Gap12", "0.5mm");
    run(&mut s, RELOAD, json!({"keep": true}));
    let rules = &s.project.boards[0].rules;
    let mut of: Vec<_> = rules.iter().filter(|r| r.kind() == RuleKind::Clearance).map(|r| r.priority()).collect();
    of.sort_unstable();
    assert_eq!(of, (1..=of.len() as i64).collect::<Vec<_>>(), "one priority each");
    assert!(["Gap12", "Gap15"].iter().all(|n| rules.iter().any(|r| r.name() == *n)));
    _ = std::fs::remove_dir_all(dir);
}

/// A part deleted from the sheet and still on the board keeps what a variant says of it, also when
/// the variant is changed here before Altium's files are loaded.
#[test]
fn a_variant_goes_on_with_a_part_that_only_the_board_has() {
    let (mut s, dir) = begun("variant-on-board");
    run(&mut s, "project.variant.set_param", json!({"designator": "R3", "name": "Value", "value": "4R", "variant": "Lite"}));
    send(&mut s, &dir);
    run(&mut s, RELOAD, json!({"keep": true}));
    let id = find(&s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R3"));
    run(&mut s, "edit.delete", json!({"items": on_sheet(id)}));
    send(&mut s, &dir);
    there(&dir, |a| _ = run(a, "sch.erc.set_level", json!({"kind": "single_pin_net", "level": "No Report"})));
    run(&mut s, "project.variant.fit", json!({"designators": ["R4"], "fitted": false, "variant": "Lite"}));
    run(&mut s, RELOAD, json!({"keep": true}));
    let r3 = s.project.boards[0].components.iter().find(|c| c.designator == "R3").unwrap().id;
    let v = &s.project.variants[0];
    assert!(matches!(&v.overrides[..], [(coppercraft_model::PartRef::BoardPart { board_part, .. }, _)] if *board_part == r3), "{v:?}");
    assert_eq!(v.not_fitted.len(), 1, "{v:?}");
    _ = std::fs::remove_dir_all(dir);
}
