//! One side alone changed something, and a load was refused as if both had.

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
