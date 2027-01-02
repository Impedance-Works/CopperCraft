use super::*;
use crate::shell::DocKind;
use crate::shell::popout::fake;

fn shell() -> (egui::Context, Shell) {
    let ctx = egui::Context::default();
    let mut s = Shell::new(&ctx, None);
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Schematic).expect("the new project has a sheet");
    (ctx, s)
}

fn frame(ctx: &egui::Context, s: &mut Shell, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
    let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 900.0)));
    let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| s.pn_components(ui));
    out.textures_delta.clear();
    fake::text(&out.shapes)
}

/// The words on the panel once it has settled.
fn words(ctx: &egui::Context, s: &mut Shell) -> Vec<String> {
    (0..3).for_each(|_| drop(frame(ctx, s, vec![])));
    frame(ctx, s, vec![]).into_iter().map(|t| t.0).collect()
}

fn click(ctx: &egui::Context, s: &mut Shell, text: &str) {
    words(ctx, s);
    let pos = frame(ctx, s, vec![]).iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1.center();
    let press = |pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default() };
    for events in [vec![egui::Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![]] {
        frame(ctx, s, events);
    }
}

#[test]
fn a_package_is_named_without_its_details() {
    for (name, short) in [("R_0402_1005Metric", "0402"), ("LED_0603_1608Metric", "0603"), ("SOIC-8_3.9x4.9mm", "SOIC-8"), ("SOT-223-3_TabPin2", "SOT-223-3"), ("", "")] {
        assert_eq!(package(name), short, "{name}");
    }
}

#[test]
fn the_list_is_made_again_only_when_something_it_shows_changes() {
    let (ctx, mut s) = shell();
    s.pn.lib_scope.clear();
    s.opts.search = "RES-0603".into();
    let count = |s: &mut Shell| words(&ctx, s).into_iter().find(|t| t.ends_with(" parts")).unwrap();
    let before = count(&mut s);
    // Changed behind its back: a list worked out in each frame would show it.
    let filler = s.session.library.get("CAP-0603").unwrap().clone();
    s.session.library.parts.iter_mut().for_each(|p| *p = filler.clone());
    assert_eq!(count(&mut s), before, "an idle frame does not search again");
    s.pn_library_changed();
    assert_ne!(count(&mut s), before, "a library command does");
}

#[test]
fn filters_libraries_and_folders_narrow_the_list() {
    let (ctx, mut s) = shell();
    s.pn.lib_scope.clear();
    let all = s.session.library.parts.len();
    assert!(words(&ctx, &mut s).contains(&format!("{all} parts")), "every part is listed, with no limit");
    s.pn.lib_filter.category = "Resistor".into();
    s.comps_relist();
    let some = s.pn.comps.list.now().unwrap().total;
    assert!(some > 0 && some < all);
    s.pn.lib_scope = "Project".into();
    assert!(words(&ctx, &mut s).contains(&"No part matches".to_string()), "a new project has no parts of its own");
    s.pn.lib_scope.clear();
    s.pn.lib_tree = true;
    s.comps_relist();
    let list = s.pn.comps.list.now().unwrap();
    assert_eq!(list.lines[0].1, Line::Folder { name: "Built-in / Resistor".into(), count: some, open: true });
    click(&ctx, &mut s, "Built-in / Resistor");
    s.comps_relist();
    assert_eq!(s.pn.comps.list.now().unwrap().lines.len(), 1, "folded");
}

#[test]
fn a_part_that_is_not_verified_says_so_in_its_row_and_its_details() {
    let (ctx, mut s) = shell();
    s.pn.lib_scope.clear();
    let part = s.session.library.parts.iter().find(|p| p.trust() == Trust::Unverified).unwrap().id.clone();
    s.opts.search = part.clone();
    s.pn.lib_pick = Some(part);
    assert!(words(&ctx, &mut s).iter().filter(|t| *t == "Not verified").count() >= 2);
}

#[test]
fn place_uses_the_value_typed_in_the_panel() {
    let (ctx, mut s) = shell();
    s.opts.search = "RES-0603".into();
    s.pn.lib_pick = Some("RES-0603".into());
    assert!(words(&ctx, &mut s).contains(&"10k".to_string()), "its own value to start with");
    s.pn.comps.typed.1 = "4k7".into();
    click(&ctx, &mut s, "Place");
    assert!(matches!(&s.tool, Tool::PlacePart { part, .. } if part == "RES-0603"));
    assert_eq!(s.pn_place_value().as_deref(), Some("4k7"));
    // Typed in Properties while it is in hand, it shows here too.
    s.pn.place_value.1 = "22k".into();
    assert!(words(&ctx, &mut s).contains(&"22k".to_string()));
}

#[test]
fn where_used_counts_the_places_and_goes_there() {
    let (ctx, mut s) = shell();
    s.pn.lib_pick = Some("RES-0603".into());
    s.opts.search = "RES-0603".into();
    assert!(words(&ctx, &mut s).contains(&"Nowhere".to_string()));
    s.engine("sch.place.part", serde_json::json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R7"}));
    assert!(words(&ctx, &mut s).contains(&"1 place".to_string()));
    s.pn.comps.places = true;
    click(&ctx, &mut s, "R7");
    assert_eq!(s.session.selection.len(), 1);
}

#[test]
fn place_part_puts_the_keyboard_in_the_search() {
    // The panel is already on screen (the default layout), so only P,P's request focuses it.
    let (ctx, mut s) = shell();
    let focused = |s: &mut Shell| {
        words(&ctx, s);
        ctx.memory(|m| m.focused().is_some())
    };
    assert!(!focused(&mut s), "nothing takes the keyboard by itself");
    s.dispatch("sch.place.part");
    assert!(matches!(s.tool, Tool::Select));
    assert!(focused(&mut s), "the search has the keyboard after P,P");
}

#[test]
fn the_components_panel_opens_on_the_generic_parts() {
    let (ctx, mut s) = shell();
    let shown = words(&ctx, &mut s);
    assert_eq!(s.pn.lib_scope, "Generic parts");
    let n = coppercraft_parts::generics::all().len();
    let count = format!("{n} generic parts");
    assert!(shown.iter().any(|w| w.as_str() == count), "{shown:?}");
    assert!(shown.iter().any(|w| w.as_str() == "By kind"), "{shown:?}");
    assert!(shown.iter().any(|w| w.as_str() == "Resistor"));
    assert!(shown.iter().any(|w| w.as_str() == "Passives"));
    assert!(!shown.iter().any(|w| w.as_str() == "Diode"), "the other kinds start closed");
    assert!(!shown.iter().any(|w| w.as_str() == "RP2040"), "manufacturer parts start closed");
}

#[test]
fn the_count_line_names_generics_and_manufacturer_parts() {
    let (ctx, mut s) = shell();
    s.opts.search = "npn".into();
    let shown = words(&ctx, &mut s);
    assert!(shown.iter().any(|w| w.contains("generic") && w.contains("manufacturer")), "{shown:?}");
    assert!(shown.iter().any(|w| w.as_str() == "Best match first"), "{shown:?}");
    s.opts.search = "RP2040".into();
    let shown = words(&ctx, &mut s);
    assert!(shown.iter().any(|w| w.contains("manufacturer part")), "{shown:?}");
}

#[test]
fn a_search_finds_a_manufacturer_part_in_the_first_view() {
    let (ctx, mut s) = shell();
    s.opts.search = "RP2040".into();
    let shown = words(&ctx, &mut s);
    assert_eq!(s.pn.lib_scope, "Generic parts");
    assert!(shown.iter().any(|w| w.as_str() == "RP2040"), "{shown:?}");
}

#[test]
fn a_resistor_placed_from_the_program_gets_no_mpn() {
    use crate::shell::tools::Click;
    let (_ctx, mut s) = shell();
    s.pn_place("RES-0603".into());
    let ghost = s.pn_place_ghost(s.session.library.get("RES-0603").unwrap(), Default::default()).unwrap();
    assert!(!ghost.params.iter().any(|p| p.name.eq_ignore_ascii_case("MPN")), "{:?}", ghost.params);
    s.tool_click(coppercraft_model::geom::pt(50_800_000, 50_800_000), Click::Left, 100_000);
    let placed = s.session.project.sch_components().last().expect("the placed resistor").1;
    assert!(!placed.params.iter().any(|p| p.name.eq_ignore_ascii_case("MPN")), "{:?}", placed.params);
    assert!(!placed.params.iter().any(|p| p.name.eq_ignore_ascii_case("Manufacturer")), "{:?}", placed.params);
}

#[test]
fn find_similar_keeps_the_kind_and_package() {
    let (_, mut s) = shell();
    s.opts.search = "10k".into();
    s.lib_find_similar("RES-0603");
    let lib = &s.session.library;
    let hits = lib.hits_filtered(&s.opts.search, &s.pn.lib_filter);
    assert!(hits.iter().any(|&i| lib.parts[i].id == "RES-0603"));
    assert!(hits.len() < lib.parts.len());
    let want = lib.get("RES-0603").unwrap();
    assert!(hits.iter().all(|&i| lib.parts[i].category() == want.category() && lib.parts[i].footprint.name.contains(&want.footprint.name)));
}

#[test]
fn a_search_names_the_part_and_value_and_place_uses_them() {
    let (ctx, mut s) = shell();
    s.opts.search = "10k 0603".into();
    let shown = words(&ctx, &mut s);
    assert!(shown.iter().any(|w| w.as_str() == "0603 (1608 metric), 10k"), "{shown:?}");
    click(&ctx, &mut s, "Place");
    assert!(matches!(&s.tool, Tool::PlacePart { part, .. } if part == "RES-0603"));
    assert_eq!(s.pn_place_value().as_deref(), Some("10k"));
    let (ctx, mut s) = shell();
    s.opts.search = "4k7 0805".into();
    let shown = words(&ctx, &mut s);
    assert!(shown.iter().any(|w| w.as_str() == "0805 (2012 metric), 4k7"), "{shown:?}");
    click(&ctx, &mut s, "Place");
    assert!(matches!(&s.tool, Tool::PlacePart { part, .. } if part == "RES-0805"));
    assert_eq!(s.pn_place_value().as_deref(), Some("4k7"));
}

#[test]
fn a_value_changed_while_the_part_is_in_hand_is_kept_for_the_next_one() {
    let (ctx, mut s) = shell();
    s.opts.search = "10k 0603".into();
    click(&ctx, &mut s, "Place");
    s.pn.place_value.1 = "22k".into();
    words(&ctx, &mut s);
    s.tool = Tool::Select;
    click(&ctx, &mut s, "Place");
    assert_eq!(s.pn_place_value().as_deref(), Some("22k"));
}

#[test]
fn enter_in_the_search_places_what_it_found_and_nothing_when_it_found_nothing() {
    let enter = |search: &str| {
        let (ctx, mut s) = shell();
        s.opts.search_focus = true;
        frame(&ctx, &mut s, vec![]);
        s.opts.search = search.into();
        words(&ctx, &mut s);
        frame(&ctx, &mut s, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        s
    };
    assert!(matches!(&enter("10k 0603").tool, Tool::PlacePart { part, .. } if part == "RES-0603"));
    assert!(!matches!(enter("nothing is called this").tool, Tool::PlacePart { .. }));
}
