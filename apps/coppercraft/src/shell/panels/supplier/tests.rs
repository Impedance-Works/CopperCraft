use super::*;
use crate::shell::popout::fake;
use egui::{Rect, pos2};

/// A shell whose supplier answers from the recorded search, with six regulators in it.
fn shell(name: &str) -> (egui::Context, Shell) {
    let ctx = egui::Context::default();
    let mut s = Shell::new(&ctx, None);
    let dir = std::env::temp_dir().join(format!("coppercraft-supplier-panel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    s.session.supplier_cache = dir;
    s.session.supplier_fixture = Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/coppercraft-engine/fixtures/jlc_ams1117.json").into());
    let found = s.session.run("part.search.supplier", json!({"query": "AMS1117", "limit": LIMIT})).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&s.session.supplier_cache);
    s.supplier_show("AMS1117", found);
    (ctx, s)
}

fn words(ctx: &egui::Context, s: &mut Shell) -> Vec<(String, Rect)> {
    let mut out = vec![];
    for _ in 0..4 {
        let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 1000.0)));
        let mut full = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| s.pn_supplier(ui));
        full.textures_delta.clear();
        out = fake::text(&full.shapes);
    }
    out
}

fn says(ctx: &egui::Context, s: &mut Shell, text: &str) -> bool {
    words(ctx, s).iter().any(|t| t.0 == text)
}

fn found(s: &Shell) -> &Found {
    match &s.pn.sup.found {
        Some(Ok(f)) => f,
        _ => panic!("a search was read"),
    }
}

#[test]
fn numbers_and_prices_read_as_people_write_them() {
    assert_eq!([0, 999, 12_400, 1_234_567].map(grouped), ["0", "999", "12,400", "1,234,567"]);
    assert_eq!([0.42, 1.5, 0.0123].map(usd), ["$0.42", "$1.50", "$0.0123"]);
}

#[test]
fn the_main_button_is_place_add_or_new_part() {
    let (ctx, mut s) = shell("main");
    let at = |s: &Shell, own: bool| found(s).offers.iter().position(|o| o.in_library.is_some() == own).unwrap();
    s.pn.sup.pick = Some(at(&s, true));
    assert!(says(&ctx, &mut s, "Already in your library") && says(&ctx, &mut s, "Place"));
    assert!(says(&ctx, &mut s, "LCSC, sample prices"), "recorded prices are not passed off as today's");
    let other = at(&s, false);
    s.pn.sup.pick = Some(other);
    assert!(says(&ctx, &mut s, "Drawn from the package") && says(&ctx, &mut s, "Add to project"));
    assert!(words(&ctx, &mut s).iter().any(|t| t.0.starts_with("It arrives as Not verified")));
    if let Some(Ok(f)) = &mut s.pn.sup.found {
        f.offers[other].can_create = false;
    }
    assert!(says(&ctx, &mut s, "None for this package") && says(&ctx, &mut s, "New Part..."));
}

#[test]
fn chips_hide_offers_and_the_pick_follows() {
    let (ctx, mut s) = shell("chips");
    if let Some(Ok(f)) = &mut s.pn.sup.found {
        f.offers[0].stock = 0;
        f.offers[1].manufacturer = "Other".into();
    }
    s.pn.sup.pick = Some(0);
    s.pn.sup.sift();
    assert_eq!((found(&s).shown.len(), s.pn.sup.pick), (5, Some(1)), "In stock is on to start with");
    assert!(says(&ctx, &mut s, "5 of 6 parts"));
    s.pn.sup.maker = "Other".into();
    s.pn.sup.sift();
    assert_eq!(found(&s).shown, [1]);
    if let Some(Ok(f)) = &mut s.pn.sup.found {
        f.offers[1].stock = 0;
    }
    s.pn.sup.sift();
    assert!(says(&ctx, &mut s, "All of them are hidden"));
    s.supplier_do(&ctx, Do::Widen, "");
    assert_eq!(found(&s).shown.len(), 6);
}

#[test]
fn a_new_pick_clears_the_last_result_message() {
    let (ctx, mut s) = shell("pick-message");
    let at = found(&s).offers.iter().position(|o| o.in_library.is_none() && o.needs_pins).unwrap();
    s.supplier_do(&ctx, Do::Pick(at), "");
    s.supplier_do(&ctx, Do::Add(at), "");
    assert!(s.pn.sup.about.out.is_some());
    if let Some(Ok(f)) = &mut s.pn.sup.found {
        f.offers[at].stock = 0;
    }
    s.pn.sup.sift();
    assert_ne!(s.pn.sup.pick, Some(at));
    assert!(s.pn.sup.about.out.is_none(), "a new pick drops the previous result message");
    assert!(!words(&ctx, &mut s).iter().any(|t| t.0.starts_with("Paste the pin table")));
}

#[test]
fn a_part_without_its_pins_says_what_to_paste_and_is_added_with_them() {
    let (ctx, mut s) = shell("add");
    // A folder of its own: saving a project makes its folder a git repository.
    let dir = std::env::temp_dir().join(format!("coppercraft-supplier-add-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    s.session.run("project.save", json!({"path": dir.join("add.ccprj")})).unwrap();
    let at = found(&s).offers.iter().position(|o| o.in_library.is_none() && o.needs_pins).unwrap();
    s.supplier_do(&ctx, Do::Pick(at), "");
    s.supplier_do(&ctx, Do::Add(at), "");
    assert!(s.pn.sup.about.out.as_ref().unwrap().as_ref().unwrap_err().starts_with("Paste the pin table"));
    s.pn.sup.about.pins = "1, GND, power_in\n2, VOUT, power_out\n3, VIN, power_in".into();
    s.supplier_do(&ctx, Do::Add(at), "");
    assert!(s.pn.sup.about.out.as_ref().unwrap().is_ok(), "{:?}", s.pn.sup.about.out);
    assert!(says(&ctx, &mut s, "Place"), "it is in the library now, with no new search");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_result_is_put_on_the_selected_component() {
    let (ctx, mut s) = shell("use");
    let id = s.engine("sch.place.part", json!({"sheet": 0, "part": "AMS1117-3.3", "at": ["1000mil", "1000mil"], "designator": "U9"})).unwrap()["id"].as_u64().unwrap();
    s.session.selection = vec![Sel::Sheet { sheet: 0, id }];
    assert!(says(&ctx, &mut s, "Use for U9"));
    s.supplier_do(&ctx, Do::Use(0), "U9");
    assert!(s.pn.sup.about.out.as_ref().unwrap().as_ref().unwrap().starts_with("U9 is now AMS1117"));
    s.session.selection.clear();
    assert!(says(&ctx, &mut s, "Use for selected part"));
}

#[test]
fn an_error_and_nothing_found_are_said_in_the_panel() {
    let (ctx, mut s) = shell("none");
    s.supplier_show("x", Err("cannot reach jlcpcb.com".into()));
    assert!(says(&ctx, &mut s, "cannot reach jlcpcb.com"));
    s.supplier_show("x", Ok(json!({"results": [], "source": "network"})));
    assert!(says(&ctx, &mut s, "Nothing found"));
}
