use super::*;
use crate::shell::tools::Tool;
use crate::shell::{DocKind, Shell};
use std::collections::HashSet;
fn shell() -> (egui::Context, Shell) {
    let ctx = egui::Context::default();
    let mut s = Shell::new(&ctx, None);
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Schematic).expect("the new project has a sheet");
    (ctx, s)
}

#[test]
fn the_count_line_says_generics_types_and_manufacturer_parts() {
    let found = Listing { generics: 1, part_groups: vec![("Manufacturer parts".into(), 2)], ..Default::default() };
    assert_eq!(count(&found, true), "1 generic, 2 manufacturer parts");
    let found = Listing { generics: 23, ..Default::default() };
    assert_eq!(count(&found, false), "23 generic parts");
}

#[test]
fn no_pinout_chosen_gives_the_choose_later_part() {
    let (_ctx, s) = shell();
    let npn = generics::by_name("NPN transistor").unwrap();
    assert_eq!(chosen_id(&s.session, &s.pn.generic, npn).as_deref(), Some("NPN-LATER"));
}

#[test]
fn a_chosen_pinout_gives_its_part_id() {
    let (_ctx, mut s) = shell();
    let npn = generics::by_name("NPN transistor").unwrap();
    s.generic_pick_pinout(npn, "NPN-LATER", "1 E, 2 B, 3 C");
    assert_eq!(chosen_id(&s.session, &s.pn.generic, npn).as_deref(), Some("SOT23-NPN-EBC"));
    let res = generics::by_name("Resistor").unwrap();
    assert_eq!(chosen_id(&s.session, &s.pn.generic, res).as_deref(), Some("RES-0603"));
    s.generic_pick_package(res, "RES-0603", "0805 (2012 metric)");
    assert_eq!(chosen_id(&s.session, &s.pn.generic, res).as_deref(), Some("RES-0805"));
}

#[test]
fn a_generic_starts_at_the_package_and_pinout_of_the_newest_part_on_the_sheets() {
    let (_ctx, mut s) = shell();
    let npn = generics::by_name("NPN transistor").unwrap();
    s.session.run("sch.place.part", serde_json::json!({"sheet": 0, "part": "SOT23-NPN-EBC", "at": ["1000mil", "1000mil"], "designator": "Q1", "find_mpn": false})).unwrap();
    assert_eq!(chosen_id(&s.session, &s.pn.generic, npn).as_deref(), Some("SOT23-NPN-EBC"));
    s.session.run("sch.place.part", serde_json::json!({"sheet": 0, "part": "SOT23-NPN", "at": ["2000mil", "1000mil"], "designator": "Q2", "find_mpn": false})).unwrap();
    assert_eq!(chosen_id(&s.session, &s.pn.generic, npn).as_deref(), Some("SOT23-NPN-BEC"), "an older part starts its present one");
    // Remembered in this run wins over the sheet.
    s.generic_pick_pinout(npn, "SOT23-NPN", "1 E, 2 B, 3 C");
    assert_eq!(chosen_id(&s.session, &s.pn.generic, npn).as_deref(), Some("SOT23-NPN-EBC"));
}

#[test]
fn a_part_in_hand_follows_the_package_and_keeps_its_rotation() {
    let (_ctx, mut s) = shell();
    let res = generics::by_name("Resistor").unwrap();
    s.pn_place("RES-0603".into());
    if let Tool::PlacePart { rotation, .. } = &mut s.tool {
        *rotation = 90.0;
    }
    s.generic_pick_package(res, "RES-0603", "0805 (2012 metric)");
    assert!(matches!(&s.tool, Tool::PlacePart { part, rotation } if part == "RES-0805" && *rotation == 90.0));
    let npn = generics::by_name("NPN transistor").unwrap();
    s.generic_pick_package(npn, "NPN-LATER", "SOT-23");
    s.pn_place("NPN-LATER".into());
    if let Tool::PlacePart { rotation, .. } = &mut s.tool {
        *rotation = 180.0;
    }
    s.generic_pick_pinout(npn, "NPN-LATER", "1 E, 2 B, 3 C");
    assert!(matches!(&s.tool, Tool::PlacePart { part, rotation } if part == "SOT23-NPN-EBC" && *rotation == 180.0));
}

#[test]
fn hidden_single_values_stay_out_of_the_generic_view() {
    let (_ctx, s) = shell();
    let hidden = s.session.library.parts.iter().find(|p| generics::is_single_value(p)).expect("a hidden single value");
    assert!(generics::of_part(&hidden.id).is_none());
    let shut = HashSet::new();
    let found = listing(&s.session, "", &Default::default(), &shut, None, None);
    assert!(found.lines.iter().any(|(_, line)| matches!(line, Line::Part(_))), "manufacturer parts are listed when open");
    assert!(!found.lines.iter().any(|(_, line)| match line {
        Line::Part(i) => s.session.library.parts[*i].id == hidden.id,
        _ => false,
    }));
}

#[test]
fn every_built_in_part_is_a_choice_a_hidden_value_or_a_manufacturer_part() {
    let (_ctx, s) = shell();
    let lib = &s.session.library;
    let shut = HashSet::new();
    let found = listing(&s.session, "", &Default::default(), &shut, None, None);
    let listed_manufacturer = found.lines.iter().find_map(|(_, line)| match line {
        Line::Folder { name, count, .. } if name.as_str() == "Manufacturer parts" => Some(*count),
        _ => None,
    }).unwrap_or(0);
    let (mut choices, mut hidden, mut manufacturer) = (0, 0, 0);
    for p in &lib.parts {
        if generics::of_part(&p.id).is_some() {
            choices += 1;
        } else if generics::is_single_value(p) {
            hidden += 1;
        } else {
            manufacturer += 1;
        }
    }
    assert_eq!(listed_manufacturer, manufacturer, "every built-in part that is neither a choice nor a hidden value is in Manufacturer parts");
    assert!(choices > 0 && hidden > 0 && manufacturer > 0);
    assert_eq!(choices + hidden + manufacturer, lib.parts.len());
}

#[test]
fn a_row_of_chip_sizes_reads_as_a_range() {
    assert_eq!(package_words(generics::by_name("Resistor").unwrap()), "0201 to 2512, Axial");
    assert_eq!(package_words(generics::by_name("Inductor").unwrap()), "Power");
}

#[test]
fn choosing_later_takes_a_chosen_pinout_back() {
    let (_ctx, mut s) = shell();
    let npn = generics::by_name("NPN transistor").unwrap();
    s.generic_pick_pinout(npn, "NPN-LATER", "1 E, 2 B, 3 C");
    s.generic_pick_pinout(npn, "SOT23-NPN-EBC", "");
    assert_eq!(chosen_id(&s.session, &s.pn.generic, npn).as_deref(), Some("NPN-LATER"));
}

#[test]
fn a_search_fills_package_and_value_once_and_a_hand_choice_stays() {
    let (ctx, mut s) = shell();
    fn draw(ctx: &egui::Context, s: &mut Shell) {
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(320.0, 900.0))), ..Default::default() }, |ui| s.pn_components(ui));
        out.textures_delta.clear();
    }
    let res = generics::by_name("Resistor").unwrap();
    s.opts.search = "4k7 0805".into();
    draw(&ctx, &mut s);
    draw(&ctx, &mut s);
    assert_eq!(chosen_id(&s.session, &s.pn.generic, res).as_deref(), Some("RES-0805"));
    assert_eq!(s.pn.generic.values.get("Resistor").map(String::as_str), Some("4k7"));
    s.generic_pick_package(res, "RES-0805", "0603 (1608 metric)");
    draw(&ctx, &mut s);
    draw(&ctx, &mut s);
    assert_eq!(chosen_id(&s.session, &s.pn.generic, res).as_deref(), Some("RES-0603"), "a package chosen by hand stays");
    assert_eq!(s.pn.generic.values.get("Resistor").map(String::as_str), Some("4k7"));
    s.opts.search.clear();
    draw(&ctx, &mut s);
    draw(&ctx, &mut s);
    assert_eq!(chosen_id(&s.session, &s.pn.generic, res).as_deref(), Some("RES-0603"), "clearing the search keeps the last choice");
    assert_eq!(s.pn.generic.values.get("Resistor").map(String::as_str), Some("4k7"));
    s.opts.search = "100n 0402".into();
    draw(&ctx, &mut s);
    draw(&ctx, &mut s);
    let cap = generics::by_name("Capacitor").unwrap();
    assert_eq!(chosen_id(&s.session, &s.pn.generic, cap).as_deref(), Some("CAP-0402"));
    assert_eq!(s.pn.generic.values.get("Capacitor").map(String::as_str), Some("100n"));
}

#[test]
fn a_pick_in_the_list_follows_the_package_it_is_changed_to() {
    let (_ctx, mut s) = shell();
    let res = generics::by_name("Resistor").unwrap();
    s.pn_place("RES-0603".into());
    assert_eq!(s.pn.lib_pick.as_deref(), Some("RES-0603"));
    s.generic_pick_package(res, "RES-0603", "0805 (2012 metric)");
    assert_eq!(s.pn.lib_pick.as_deref(), Some("RES-0805"), "the picked part of the list is the new package");
}
