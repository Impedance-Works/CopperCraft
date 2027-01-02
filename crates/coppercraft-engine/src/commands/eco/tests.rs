use super::{Change, Kind};
use crate::Session;
use coppercraft_model::pcb;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn place(s: &mut Session, part: &str, d: &str, x: i64, y: i64) {
    run(s, "sch.place.part", json!({"sheet": 0, "part": part, "at": [format!("{x}mil"), format!("{y}mil")], "designator": d, "value": "10k"}));
}

/// A net label on the left (`side` -200) or right (200) pin end of the resistor at `x`, `y`.
fn label(s: &mut Session, x: i64, y: i64, side: i64, net: &str) {
    run(s, "sch.place.net_label", json!({"sheet": 0, "at": [format!("{}mil", x + side), format!("{y}mil")], "text": net}));
}

/// R1 (A, B), R2 (B, C) and R3 on the sheet and on the board.
fn placed() -> Session {
    let mut s = crate::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "pcb.board.add", json!({"name": "Main"}));
    for (d, x) in [("R1", 1000), ("R2", 2000), ("R3", 3000)] {
        place(&mut s, "RES-0603", d, x, 1000);
    }
    for (x, side, net) in [(1000, -200, "A"), (1000, 200, "B"), (2000, -200, "B"), (2000, 200, "C")] {
        label(&mut s, x, 1000, side, net);
    }
    run(&mut s, FORWARD, json!({}));
    s
}

const FORWARD: &str = "pcb.update_from_schematic";
const BACK: &str = "sch.update_from_pcb";

fn changes(v: &Value) -> Vec<Change> {
    serde_json::from_value(v["changes"].clone()).unwrap_or_else(|e| panic!("{e}: {v}"))
}

fn preview(s: &mut Session, id: &str) -> Vec<Change> {
    let before = (s.project.clone(), s.history().0.len());
    let list = changes(&run(s, id, json!({"preview": true})));
    assert!((s.project.clone(), s.history().0.len()) == before, "a preview changes nothing");
    list
}

fn ids(list: &[Change]) -> Vec<&str> {
    list.iter().map(|c| c.id.as_str()).collect()
}

/// Leave each change out in turn: it and what needs it are still listed after, everything else
/// was made, one Undo takes it all back, and making the rest then gives what one update gives.
fn each_can_be_left_out(s: &Session, id: &str) -> Vec<Change> {
    let mut s = s.clone();
    let list = preview(&mut s, id);
    let all: Vec<String> = list.iter().map(|c| c.id.clone()).collect();
    let before = s.project.clone();
    for c in &list {
        let r = run(&mut s, id, json!({"leave_out": [c.id]}));
        let left: Vec<String> = r["left_out"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let want = super::with_dependents(&list, [c.id.clone()]);
        assert!(left.iter().all(|l| want.contains(l)) && left.len() == want.len(), "{}: left {left:?}, wanted {want:?}", c.id);
        let made = changes(&r);
        assert_eq!(made.len() + left.len(), all.len(), "{}", c.id);
        let after = preview(&mut s, id);
        assert_eq!(ids(&after), all.iter().filter(|i| want.contains(*i)).map(String::as_str).collect::<Vec<_>>(), "{} is offered again, and nothing else", c.id);
        if made.is_empty() {
            assert!(s.project.boards[0].components == before.boards[0].components && s.project.sheets == before.sheets, "{}", c.id);
        } else {
            run(&mut s, "edit.undo", json!({}));
        }
        assert!(s.project.boards == before.boards && s.project.sheets == before.sheets, "{}: one Undo takes it all back", c.id);
    }
    // All left out: nothing is made.
    let r = run(&mut s, id, json!({"leave_out": all}));
    assert_eq!(r["changes"], json!([]));
    assert_eq!(ids(&preview(&mut s, id)), all.iter().map(String::as_str).collect::<Vec<_>>());
    list
}

fn find<'a>(list: &'a [Change], id: &str) -> &'a Change {
    list.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no {id} in {:?}", ids(list)))
}

fn net<'a>(s: &'a Session, d: &str, pad: &str) -> Option<&'a str> {
    let b = &s.project.boards[0];
    b.components.iter().find(|c| c.designator == d)?.footprint.items.iter().find_map(|i| match &i.kind {
        pcb::Kind::Pad(p) if p.name == pad => p.net.and_then(|n| b.net_name(n)),
        _ => None,
    })
}

fn has(s: &Session, d: &str) -> bool {
    s.project.boards[0].components.iter().any(|c| c.designator == d)
}

#[test]
fn parts_nets_and_pads_can_each_be_left_out_with_what_needs_them() {
    let mut s = placed();
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"}));
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "MPN", "value": "NEW"}));
    run(&mut s, "sch.set_param", json!({"designator": "R2", "name": "Designator", "value": "R8"}));
    let r3 = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R3")).unwrap().id;
    s.project.sheets[0].items.retain(|i| i.id != r3);
    place(&mut s, "RES-0603", "R4", 1000, 3000);
    label(&mut s, 1000, 3000, -200, "NEW");
    label(&mut s, 1000, 3000, 200, "A");
    let list = each_can_be_left_out(&s, FORWARD);
    assert_eq!(ids(&list), ["remove_component:R3", "add_component:R4", "change_designator:R2", "change_comment:R1.Value", "change_parameter:R1.MPN", "add_net:NEW", "change_pad_net:R4.1", "change_pad_net:R4.2"]);
    let value = find(&list, "change_comment:R1.Value");
    assert_eq!((value.object.as_str(), value.from.as_deref(), value.to.as_deref()), ("R1", Some("10k"), Some("47k")));
    assert_eq!(find(&list, "change_pad_net:R4.1").needs, ["add_component:R4", "add_net:NEW"]);
    assert_eq!(find(&list, "add_net:NEW").to.as_deref(), Some("R4.1"));

    let r = run(&mut s, FORWARD, json!({"leave_out": ["add_net:NEW", "remove_component"]}));
    assert_eq!(r["left_out"], json!(["remove_component:R3", "add_net:NEW", "change_pad_net:R4.1"]), "{r}");
    assert!(has(&s, "R3") && has(&s, "R4") && has(&s, "R8"));
    assert_eq!((net(&s, "R4", "1"), net(&s, "R4", "2")), (None, Some("A")));
}

#[test]
fn a_name_is_only_given_when_the_part_that_has_it_gives_it_up() {
    let mut s = placed();
    // R1 and R3 swap names through R9.
    for (from, to) in [("R1", "R9"), ("R3", "R1"), ("R9", "R3")] {
        run(&mut s, "sch.set_param", json!({"designator": from, "name": "Designator", "value": to}));
    }
    let list = each_can_be_left_out(&s, FORWARD);
    assert_eq!(find(&list, "change_designator:R1").needs, ["change_designator:R3"]);
    let r = run(&mut s, FORWARD, json!({"leave_out": ["change_designator:R1"]}));
    assert_eq!(r["changes"], json!([]), "a swap is made whole or not at all: {r}");
}

#[test]
fn a_part_that_keeps_its_name_still_takes_its_other_changes() {
    let mut s = placed();
    run(&mut s, "sch.set_param", json!({"designator": "R3", "name": "Value", "value": "47k"}));
    run(&mut s, "sch.set_param", json!({"designator": "R3", "name": "Designator", "value": "R51"}));
    label(&mut s, 3000, 1000, -200, "NEW");
    let list = each_can_be_left_out(&s, FORWARD);
    assert!(ids(&list).contains(&"change_comment:R51.Value") && ids(&list).contains(&"change_pad_net:R51.1"), "{:?}", ids(&list));
    let r = run(&mut s, FORWARD, json!({"leave_out": ["change_designator:R3"]}));
    assert_eq!(r["left_out"], json!(["change_designator:R3"]), "{r}");
    assert_eq!(net(&s, "R3", "1"), Some("NEW"));
    assert!(has(&s, "R3") && !has(&s, "R51"));
}

#[test]
fn a_renamed_net_takes_its_copper_and_class_only_with_all_its_pads() {
    let mut s = placed();
    run(&mut s, "pcb.class.set", json!({"name": "Power", "add": ["B"]}));
    run(&mut s, "pcb.route", json!({"from": "R1.2", "to": "R2.1", "width": "0.25mm"}));
    for i in &mut s.project.sheets[0].items {
        let coppercraft_model::sch::Kind::NetLabel(l) = &i.kind else { continue };
        if l.text == "B" {
            let mut l = l.clone();
            l.text = "VCC".into();
            i.kind = coppercraft_model::sch::Kind::NetLabel(l);
        }
    }
    let list = preview(&mut s, FORWARD);
    assert_eq!(find(&list, "add_net_class_member:Power/VCC").needs, ["change_pad_net:R1.2", "change_pad_net:R2.1", "add_net:VCC"]);
    let copper = |s: &Session| s.project.boards[0].items.iter().filter_map(|i| i.net).filter_map(|n| s.project.boards[0].net_name(n)).map(String::from).next();
    run(&mut s, FORWARD, json!({"leave_out": ["change_pad_net:R2.1"]}));
    assert_eq!((copper(&s).as_deref(), net(&s, "R1", "2"), net(&s, "R2", "1")), (Some("B"), Some("VCC"), Some("B")));
    assert_eq!(s.project.boards[0].classes[0].nets, ["B"]);
    run(&mut s, "edit.undo", json!({}));
    // The class alone can stay on the old name.
    let r = run(&mut s, FORWARD, json!({"leave_out": ["add_net_class_member", "remove_net_class_member"]}));
    assert_eq!((copper(&s).as_deref(), s.project.boards[0].classes[0].nets.as_slice()), (Some("VCC"), &["B".to_string()][..]));
    assert_eq!(r["constraints_renamed"], Value::Null, "{r}");
}

#[test]
fn classes_pairs_impedance_and_rules_can_be_left_out() {
    let mut s = placed();
    for (y, net) in [(3000, "D_P"), (3500, "D_N")] {
        place(&mut s, "RES-0603", &format!("R{}", y / 100), 1000, y);
        label(&mut s, 1000, y, -200, net);
    }
    run(&mut s, "rules.set", json!({"kind": "Width", "name": "Mine", "scope1": "All", "values": {"MINLIMIT": "0.2mm"}}));
    run(&mut s, "sch.place.directives.blanket", json!({"sheet": 0, "a": ["500mil", "2800mil"], "b": ["1500mil", "3700mil"], "class": "USB", "differential_pairs": true, "impedance": "90R diff"}));
    let list = each_can_be_left_out(&s, FORWARD);
    for id in ["add_differential_pair:D", "add_net_class:USB", "add_net_class_member:USB/D_P", "add_impedance_profile:90R diff", "add_rule:USB width", "add_rule:USB diff pair"] {
        find(&list, id);
    }
    assert_eq!(find(&list, "add_rule:USB diff pair").to.as_deref(), Some("Differential pair, 90 Ω"));
    assert_eq!(find(&list, "add_rule:USB width").needs, ["add_impedance_profile:90R diff", "add_net_class:USB"]);
    let order = |s: &Session| s.project.boards[0].rules.iter().map(|r| (r.name().to_string(), r.priority())).collect::<Vec<_>>();
    let was = order(&s);
    run(&mut s, FORWARD, json!({"leave_out": ["add_rule"]}));
    assert_eq!(order(&s), was, "the rules there keep their priorities");

    // The blanket goes, and its pair and members with it, unless they are left out.
    run(&mut s, FORWARD, json!({}));
    s.project.sheets[0].items.retain(|i| !matches!(i.kind, coppercraft_model::sch::Kind::Blanket(_)));
    let list = each_can_be_left_out(&s, FORWARD);
    assert!(ids(&list).contains(&"remove_differential_pair:D") && ids(&list).contains(&"remove_net_class_member:USB/D_P"), "{:?}", ids(&list));
}

#[test]
fn a_rule_the_schematic_changes_can_be_left_out() {
    let mut s = placed();
    run(&mut s, "sch.place.directives.blanket", json!({"sheet": 0, "a": ["500mil", "800mil"], "b": ["2500mil", "1200mil"], "class": "RF", "impedance": "50R"}));
    run(&mut s, FORWARD, json!({}));
    for i in &mut s.project.sheets[0].items {
        let coppercraft_model::sch::Kind::Blanket(b) = &i.kind else { continue };
        let mut b = b.clone();
        for p in b.params.iter_mut().filter(|p| p.name == "Impedance") { p.value = "75R".into() }
        i.kind = coppercraft_model::sch::Kind::Blanket(b);
    }
    let list = each_can_be_left_out(&s, FORWARD);
    let rule = find(&list, "change_rule:RF width");
    assert_eq!((rule.from.as_deref(), rule.to.as_deref()), (Some("50 Ω"), Some("75 Ω")));
    assert_eq!(rule.needs, ["add_impedance_profile:75R"]);
}

#[test]
fn a_replaced_part_can_keep_its_footprint_and_a_misfit_is_a_problem() {
    let mut s = placed();
    run(&mut s, "sch.component.replace", json!({"designator": "R1", "part": "SOIC-8"}));
    let list = each_can_be_left_out(&s, FORWARD);
    let fp = find(&list, "change_footprint:R1");
    assert_eq!(fp.problem, None, "{fp:?}");
    let name = s.project.boards[0].components[0].footprint.name.clone();
    let r = run(&mut s, FORWARD, json!({"leave_out": ["change_footprint"]}));
    assert_eq!(s.project.boards[0].components[0].footprint.name, name);
    assert!(!r["warnings"].to_string().contains("leaves placed footprints alone"), "{r}");

    // The symbol has a pin 9 that the footprint has no pad for.
    let mut s = placed();
    run(&mut s, "sch.component.replace", json!({"designator": "R1", "part": "SOIC-8"}));
    super::super::edit_sch_parts(&mut s, |c| c.designator == "R1", |c| {
        let mut pin = c.symbol.pins[0].clone();
        pin.number = "9".into();
        c.symbol.pins.push(pin);
    });
    let list = preview(&mut s, FORWARD);
    let why = find(&list, "change_footprint:R1").problem.clone().unwrap();
    assert!(why.ends_with("has 8 pads but the symbol has 9 pins"), "{why}");
}

#[test]
fn a_part_that_cannot_be_added_is_a_problem_and_the_rest_goes_on_without_it() {
    let mut s = placed();
    place(&mut s, "RES-0603", "R4", 1000, 3000);
    super::super::edit_sch_parts(&mut s, |c| c.designator == "R4", |c| (c.lib_ref, c.footprints) = ("GONE".into(), vec!["NOWHERE".into()]));
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"}));
    let list = preview(&mut s, FORWARD);
    assert_eq!(ids(&list), ["add_component:R4", "change_comment:R1.Value"]);
    assert_eq!(list[0].problem.as_deref(), Some("R4: part `GONE` is not in the library"));
    // Ticked, it stays off the board all the same, and the answer names it.
    let r = run(&mut s, FORWARD, json!({"leave_out": ["change_comment"]}));
    assert_eq!(r["no_footprint"], json!(["R4"]));
    assert!(!has(&s, "R4"));
    run(&mut s, FORWARD, json!({"leave_out": ["add_component:R4"]}));
    assert!(!has(&s, "R4"));
    assert_eq!(ids(&preview(&mut s, FORWARD)), ["add_component:R4"]);
}

#[test]
fn an_unknown_change_is_refused_with_the_fix_and_nothing_is_made() {
    let mut s = placed();
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"}));
    let before = s.project.clone();
    for id in [FORWARD, BACK] {
        let e = s.run(id, json!({"leave_out": ["R1"]})).unwrap_err().to_string();
        assert!(e.contains("`R1` is not one of the changes") && e.contains("preview"), "{e}");
    }
    assert!(s.project == before);
    // A kind with nothing of it now is no mistake.
    run(&mut s, FORWARD, json!({"leave_out": ["add_rule"]}));
    assert!(preview(&mut s, FORWARD).is_empty());
}

#[test]
fn board_changes_can_be_left_out_on_the_way_back() {
    let mut s = placed();
    s.project.boards[0].components.iter_mut().find(|c| c.designator == "R2").unwrap().designator = "R7".into();
    run(&mut s, "pcb.component_link.set", json!({"component": "R7", "schematic": "R2"}));
    run(&mut s, "pcb.swap_pins", json!({"pins": ["R1.1", "R1.2"]}));
    run(&mut s, "pcb.component.set", json!({"designator": "R7", "footprint": "RES-0805"}));
    let list = each_can_be_left_out(&s, BACK);
    assert_eq!(list.iter().map(|c| c.kind).collect::<Vec<_>>(), [Kind::ChangeDesignator, Kind::ChangeFootprint, Kind::SwapPins]);
    assert_eq!(list[2].object, "R1.1 and R1.2");
    // The footprint of a part whose new name is left out still goes to that part.
    run(&mut s, BACK, json!({"leave_out": ["change_designator"]}));
    let (_, r2) = s.project.sch_components().find(|(_, c)| c.designator == "R2").unwrap();
    assert_eq!(r2.footprints[0], s.library.get("RES-0805").unwrap().footprint.name);
}

fn relabel(s: &mut Session, from: &str, to: &str) {
    for i in &mut s.project.sheets[0].items {
        let coppercraft_model::sch::Kind::NetLabel(l) = &i.kind else { continue };
        if l.text == from {
            let mut l = l.clone();
            l.text = to.into();
            i.kind = coppercraft_model::sch::Kind::NetLabel(l);
        }
    }
}

fn nets(s: &Session) -> Vec<&str> {
    s.project.boards[0].nets.iter().map(|n| n.name.as_str()).collect()
}

#[test]
fn a_renamed_net_leaves_no_empty_net_behind() {
    let mut s = placed();
    run(&mut s, "pcb.route", json!({"from": "R1.2", "to": "R2.1", "width": "0.25mm"}));
    relabel(&mut s, "B", "VCC");
    let list = each_can_be_left_out(&s, FORWARD);
    assert_eq!(find(&list, "remove_net:B").needs, ["change_pad_net:R1.2", "change_pad_net:R2.1"]);
    assert_eq!(find(&list, "remove_net:B").to.as_deref(), Some("not in the schematic and not used on the board"));
    let r = run(&mut s, FORWARD, json!({}));
    assert_eq!(r["nets_removed"], json!(["B"]), "{r}");
    assert!(!nets(&s).contains(&"B") && nets(&s).contains(&"VCC"), "{:?}", nets(&s));
    // The other nets have new numbers: pads and copper are still on the right ones.
    assert_eq!((net(&s, "R1", "1"), net(&s, "R1", "2"), net(&s, "R2", "1"), net(&s, "R2", "2")), (Some("A"), Some("VCC"), Some("VCC"), Some("C")));
    let b = &s.project.boards[0];
    let copper: Vec<_> = b.items.iter().filter_map(|i| i.net).collect();
    assert!(!copper.is_empty(), "the routed copper stays on its net");
    assert!(copper.iter().all(|&n| b.net_name(n) == Some("VCC")));
    assert!(preview(&mut s, FORWARD).is_empty());
}

#[test]
fn a_net_something_on_the_board_still_uses_is_kept() {
    let mut s = placed();
    run(&mut s, "pcb.design.netlist.edit_nets", json!({"add": ["CLASS", "COPPER", "RULE", "SPARE"]}));
    run(&mut s, "pcb.class.set", json!({"name": "Mine", "add": ["CLASS"]}));
    run(&mut s, "pcb.place.via", json!({"board": 0, "at": ["50mm", "50mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "COPPER"}));
    let mut rule = s.project.boards[0].rules[0].clone();
    rule.set_scope1("InNet('rule')");
    s.project.boards[0].rules.push(rule);
    let r = run(&mut s, FORWARD, json!({}));
    assert_eq!(r["nets_removed"], json!(["SPARE"]), "{r}");
    assert!(["CLASS", "COPPER", "RULE"].iter().all(|n| nets(&s).contains(n)), "{:?}", nets(&s));
}

#[test]
fn a_board_with_no_schematic_keeps_its_nets() {
    for sheet in [false, true] {
        let mut s = crate::session();
        run(&mut s, "pcb.board.add", json!({"name": "Main"}));
        if sheet { run(&mut s, "sch.sheet.add", json!({"name": "Blank"})); }
        run(&mut s, "pcb.design.netlist.edit_nets", json!({"add": ["VIN", "GND"]}));
        assert!(preview(&mut s, FORWARD).is_empty());
        run(&mut s, FORWARD, json!({}));
        run(&mut s, FORWARD, json!({"leave_out": []}));
        assert_eq!(nets(&s), ["VIN", "GND"]);
    }
}

fn board_comment(s: &Session) -> Option<&str> {
    coppercraft_model::param(&s.project.boards[0].components[0].params, "Comment")
}

fn set(s: &mut Session, name: &str, value: &str) {
    run(s, "sch.set_param", json!({"designator": "R1", "name": name, "value": value}));
}

/// A board holds the text a comment shows, as Altium's does, so an imported board and one filled
/// here agree.
#[test]
fn a_comment_that_names_a_parameter_is_its_text_on_the_board() {
    let mut s = placed();
    set(&mut s, "Comment", "=Value");
    run(&mut s, FORWARD, json!({}));
    assert_eq!(board_comment(&s), Some("10k"));
    assert_eq!(ids(&preview(&mut s, FORWARD)), [""; 0]);
    run(&mut s, BACK, json!({}));
    let sheet = s.project.sch_components().find(|(_, c)| c.designator == "R1").unwrap().1;
    assert_eq!(coppercraft_model::param(&sheet.params, "Comment"), Some("=Value"), "the sheet keeps what was typed");
}

/// The board has the base design's value; a variant's own is in its bill of materials.
#[test]
fn a_new_value_reaches_the_comment_on_the_board_with_a_variant_too() {
    let mut s = placed();
    set(&mut s, "Comment", "=Value");
    run(&mut s, FORWARD, json!({}));
    set(&mut s, "Value", "47k");
    let list = each_can_be_left_out(&s, FORWARD);
    let mut said = ids(&list);
    said.sort_unstable();
    assert_eq!(said, ["change_comment:R1.Comment", "change_comment:R1.Value"]);
    run(&mut s, FORWARD, json!({}));
    assert_eq!(board_comment(&s), Some("47k"));
    run(&mut s, "project.variant.add", json!({"name": "Lite"}));
    run(&mut s, "project.variant.set_param", json!({"variant": "Lite", "designator": "R1", "name": "Value", "value": "1k"}));
    run(&mut s, "project.variant.set_active", json!({"variant": "Lite"}));
    set(&mut s, "Value", "22k");
    run(&mut s, FORWARD, json!({}));
    assert_eq!(board_comment(&s), Some("22k"));
    assert_eq!(ids(&preview(&mut s, FORWARD)), [""; 0]);
    for (variant, value) in [("Lite", "1k"), ("", "22k")] {
        let bom = run(&mut s, "reports.bill_of_materials", json!({"board": 0, "variant": variant, "group": false, "columns": ["Designator", "Comment"]}));
        assert!(bom["rows"].as_array().unwrap().contains(&json!(["R1", value])), "{variant}: {bom}");
    }
}

#[test]
fn a_comment_that_names_nothing_leaves_the_board_its_own_and_says_so() {
    let mut s = placed();
    set(&mut s, "Comment", "First");
    run(&mut s, FORWARD, json!({}));
    set(&mut s, "Comment", "=Nowhere");
    assert_eq!(ids(&preview(&mut s, FORWARD)), [""; 0]);
    let r = run(&mut s, FORWARD, json!({}));
    assert_eq!(board_comment(&s), Some("First"));
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("R1 (=Nowhere)")), "{r}");
    // Nor is the raw text written when the parameter named is itself a name, or the part is new.
    set(&mut s, "Nowhere", "=Value");
    run(&mut s, FORWARD, json!({}));
    assert_eq!(board_comment(&s), Some("First"));
    set(&mut s, "Nowhere", "");
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Comment", "value": "=Missing"}));
    let mut b = (*s.project.boards[0]).clone();
    b.components.retain(|c| c.designator != "R1");
    s.project.boards[0] = b.into();
    run(&mut s, FORWARD, json!({}));
    let c = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
    assert_eq!(coppercraft_model::param(&c.params, "Comment"), None);
}

/// Versions before 0.2 wrote `=Value` itself on the board.
#[test]
fn a_board_with_the_name_of_the_parameter_gets_the_text_back() {
    let mut s = placed();
    set(&mut s, "Comment", "=Value");
    run(&mut s, FORWARD, json!({}));
    let mut b = (*s.project.boards[0]).clone();
    b.components[0].params.iter_mut().filter(|p| p.name == "Comment").for_each(|p| p.value = "=Value".into());
    s.project.boards[0] = b.into();
    let list = preview(&mut s, FORWARD);
    assert_eq!(ids(&list), ["change_comment:R1.Comment"]);
    assert_eq!((list[0].from.as_deref(), list[0].to.as_deref()), (Some("=Value"), Some("10k")));
    run(&mut s, FORWARD, json!({}));
    assert_eq!(board_comment(&s), Some("10k"));
}

#[test]
fn the_silkscreen_gerber_has_the_text_of_the_comment() {
    let mut s = placed();
    run(&mut s, "pcb.outline.rect", json!({"board": 0, "a": ["-10mm", "-30mm"], "b": ["60mm", "30mm"]}));
    set(&mut s, "Comment", "=Value");
    let id = s.project.new_id();
    let mut b = (*s.project.boards[0]).clone();
    let text = pcb::Text { layer: pcb::Layer::TopOverlay, at: coppercraft_model::geom::pt(0, 2_000_000), text: ".Comment".into(), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    b.components[0].footprint.items.push(pcb::Item { id, origin: None, net: None, kind: pcb::Kind::Text(text) });
    s.project.boards[0] = b.into();
    run(&mut s, FORWARD, json!({}));
    let dir = std::env::temp_dir().join(format!("coppercraft-silk-comment-{}", std::process::id()));
    let silk = |s: &mut Session, name: &str| {
        let to = dir.join(name);
        let r = run(s, "export.gerbers", json!({"board": 0, "dir": to, "stem": "b"}));
        let file = r["files"].as_array().unwrap().iter().filter_map(Value::as_str).find(|f| f.to_lowercase().ends_with(".gto") || f.to_lowercase().contains("silk")).unwrap_or_else(|| panic!("{r}")).to_string();
        let text = std::fs::read_to_string(to.join(file)).unwrap();
        text.lines().filter(|l| !l.contains("Date")).map(String::from).collect::<Vec<_>>()
    };
    let special = silk(&mut s, "special");
    let typed = |s: &mut Session, words: &str| {
        let mut b = (*s.project.boards[0]).clone();
        if let pcb::Kind::Text(t) = &mut b.components[0].footprint.items.last_mut().unwrap().kind { t.text = words.into() }
        s.project.boards[0] = b.into();
        silk(s, "typed")
    };
    assert!(special == typed(&mut s, "10k"), "the Gerber draws 10k");
    assert!(special != typed(&mut s, "=Value"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A mechanical part, such as a drawn jumper cap, can have pins that its footprint has no pads for.
#[test]
fn a_net_that_no_pad_can_be_on_is_not_added() {
    let mut s = placed();
    let b = &mut *s.project.boards[0];
    let c = b.components.iter_mut().find(|c| c.designator == "R3").unwrap();
    c.footprint.items.retain(|i| !matches!(i.kind, pcb::Kind::Pad(_)));
    label(&mut s, 3000, 1000, -200, "LONE");
    assert!(preview(&mut s, FORWARD).is_empty());
    label(&mut s, 3000, 1000, 200, "A");
    assert!(preview(&mut s, FORWARD).is_empty());
    // A part with a pad for it brings it.
    place(&mut s, "RES-0603", "R4", 1000, 3000);
    label(&mut s, 1000, 3000, -200, "LONE");
    assert!(ids(&preview(&mut s, FORWARD)).contains(&"add_net:LONE"));
}

fn orders(s: &mut Session, p: Value) -> Value {
    run(s, "project.change_orders", p)["change_orders"].clone()
}

/// #781: what an order did is kept: both ways, with what was left out, and what Undo took back.
#[test]
fn every_change_order_is_kept_and_undo_leaves_a_truthful_history() {
    let mut s = placed();
    let first = orders(&mut s, json!({}));
    assert_eq!((first[0]["number"].clone(), first[0]["direction"].clone(), first[0]["title"].clone()), (json!(1), json!("to_board"), json!("Schematic to Main")));
    assert_eq!(first[0]["kinds"]["add_component"], json!(3));
    let r = run(&mut s, FORWARD, json!({}));
    assert!(r.get("change_order").is_none(), "nothing changed, so there is no order: {r}");
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"}));
    run(&mut s, "sch.set_param", json!({"designator": "R2", "name": "Value", "value": "22k"}));
    preview(&mut s, FORWARD);
    assert_eq!(s.project.change_orders.len(), 1, "a preview is no order");
    let r = run(&mut s, FORWARD, json!({"leave_out": ["change_comment:R2.Value"]}));
    assert_eq!(r["change_order"]["number"], json!(2));
    let two = orders(&mut s, json!({"number": 2}));
    assert_eq!((two[0]["changes"].clone(), two[0]["left_out"].clone()), (json!([{"kind": "change_comment", "object": "R1", "from": "10k", "to": "47k"}]), json!(["change_comment:R2.Value"])));
    // Undone, it stays and says so; Redo makes it again; an order after an undone one gets the next number.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(orders(&mut s, json!({}))[0]["undone"], json!(true));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(orders(&mut s, json!({}))[0]["undone"], json!(false));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, FORWARD, json!({}))["change_order"]["number"], json!(3));
    let undone: Vec<Value> = orders(&mut s, json!({})).as_array().unwrap().iter().map(|o| o["undone"].clone()).collect();
    assert_eq!(undone, [json!(false), json!(true), json!(false)]);
    // The other way.
    run(&mut s, "pcb.component.set", json!({"designator": "R1", "footprint": "RES-0805"}));
    run(&mut s, BACK, json!({}));
    let back = orders(&mut s, json!({"number": 4}));
    assert_eq!((back[0]["title"].clone(), back[0]["changes"][0]["object"].clone()), (json!("Main to schematic"), json!("R1")));
    let e = s.run("project.change_orders", json!({"number": 9})).unwrap_err().to_string();
    assert!(e.contains("the newest is 4"), "{e}");
}

#[test]
fn change_orders_are_saved_and_opened_with_the_project() {
    let mut s = placed();
    let dir = std::env::temp_dir().join(format!("coppercraft-eco-record-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("Demo.ccprj");
    run(&mut s, "project.save", json!({"path": file}));
    let kept = s.project.change_orders.clone();
    let mut o = crate::session();
    let out = run(&mut o, "project.open", json!({"path": file}));
    assert_eq!((out["warnings"].clone(), &o.project.change_orders), (json!([]), &kept));
    run(&mut o, "vcs.commit", json!({"message": "First"}));
    run(&mut o, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"}));
    run(&mut o, FORWARD, json!({}));
    let after = o.project.change_orders[1].after.clone();
    assert_eq!(json!(after), run(&mut o, "vcs.log", json!({}))["commits"][0]["short"]);
    // A copy under another name has them too, and the old file is no news.
    let copy = run(&mut o, "project.save_as", json!({"path": dir.join("copy/Copy.ccprj")}));
    assert!(dir.join("copy/Copy.cceco").is_file() && !copy["left_behind"].to_string().contains("cceco"), "{copy}");
    // One that cannot be read: the design opens and the warning says what to do.
    std::fs::write(file.with_extension("cceco"), "<<<<<<< ours").unwrap();
    let out = run(&mut o, "project.open", json!({"path": file}));
    assert!(out["warnings"][0].as_str().unwrap().contains("cannot read the change orders"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
