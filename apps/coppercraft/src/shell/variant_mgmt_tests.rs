//! Variant Management: what its cells say, and that OK is one step and Cancel none.

use super::*;
use crate::shell::bom_tests::{painted, shell, whole};
use crate::shell::popout::fake;

/// Two variants: Lite leaves R2 off, gives R1 another number and R3 an alternate; Other has none.
fn project(ctx: &egui::Context) -> Shell {
    let mut s = shell(ctx);
    for (id, p) in [
        ("project.variant.alternate", json!({"variant": "Lite", "designator": "R3", "part": "RES-0603"})),
        ("project.variant.add", json!({"name": "Other"})),
    ] {
        s.session.run(id, p).unwrap();
    }
    s
}

fn row<'a>(b: &'a Bill, first: &str) -> &'a super::super::bom_table::Line {
    b.lines.iter().find(|l| l.cells[0] == first).unwrap_or_else(|| panic!("no {first}"))
}

fn open(s: &Shell) -> &Open {
    s.variants.0.as_deref().expect("the window is open")
}

#[test]
fn an_empty_cell_is_fitted_and_only_changes_say_something() {
    let ctx = fake::context();
    let mut s = project(&ctx);
    // The value the part has anyway is no change.
    s.session.run("project.variant.set_param", json!({"variant": "Other", "designator": "C1", "name": "MPN", "value": "INVENTED-3"})).unwrap();
    let m = Model::new(&s.session);
    assert_eq!(m.bill.columns, ["Designator", "Comment", "Description", "Lite (current)", "Other"]);
    let at = |d: &str| row(&m.bill, d).cells[PARTS..].to_vec();
    assert_eq!((at("R1"), at("R2"), at("C1")), (vec!["INVENTED-ALT".into(), String::new()], vec!["Not Fitted".into(), String::new()], vec![String::new(); 2]));
    assert!(!at("R3")[0].is_empty() && row(&m.bill, "R3").looks[0].1 == Look::Changed);
    assert!(row(&m.bill, "C1").problems.is_empty(), "C1 is not varied");
    assert_eq!(m.summary(0).unwrap(), "Lite: 1 not fitted, 1 alternate, 1 changed.");
    let p = m.params("R1").unwrap();
    assert_eq!(row(&p, "MPN").cells[1..], ["INVENTED-1", "INVENTED-ALT", ""]);
    let p = m.params("R3").unwrap();
    assert_eq!((row(&p, "Supplier PN").cells[2].as_str(), row(&p, "Supplier PN").looks[1].1), ("None", Look::Missing), "the number of the part itself is not the alternate's");
}

#[test]
fn an_alternate_with_another_footprint_is_an_error_until_it_is_confirmed() {
    let ctx = fake::context();
    let mut s = project(&ctx);
    let p = json!({"variant": "Lite", "designator": "R1", "part": "RES-0805"});
    s.session.run("project.variant.alternate", p.clone()).unwrap();
    let look = |s: &Shell| row(&Model::new(&s.session).bill, "R1").looks[0].1;
    assert_eq!(look(&s), Look::Error);
    let mut p = p;
    p["confirm_footprint"] = json!(true);
    s.session.run("project.variant.alternate", p).unwrap();
    assert_eq!(look(&s), Look::Changed);
}

#[test]
fn ok_is_one_undo_step_and_cancel_changes_nothing() {
    let ctx = fake::context();
    let mut s = project(&ctx);
    let before = s.session.project.variants.clone();
    s.variants_open(Some("C1"));
    let pass = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.variants_window(ui.ctx())).0;
    let press = |s: &mut Shell, what: &str| {
        pass(s, vec![]);
        let text = pass(s, vec![]);
        let at = text.iter().rfind(|t| t.0 == what).unwrap_or_else(|| panic!("no {what} in {text:?}")).1.center();
        for e in fake::click(at) {
            pass(s, e);
        }
        pass(s, vec![]);
    };
    press(&mut s, "Not Fitted");
    assert_eq!(open(&s).draft.as_ref().unwrap().log.len(), 1);
    assert_eq!(s.session.project.variants, before, "nothing before OK");
    press(&mut s, "Cancel");
    assert!(s.variants.0.is_none() && s.session.project.variants == before);

    s.variants_open(Some("C1"));
    press(&mut s, "Not Fitted");
    press(&mut s, "Delete Variant");
    press(&mut s, "OK");
    assert!(s.variants.0.is_none());
    assert_eq!(s.session.project.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Other"]);
    s.session.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.session.project.variants, before, "one undo step");
}

#[test]
fn a_change_made_meanwhile_is_kept() {
    let ctx = fake::context();
    let mut s = project(&ctx);
    s.variants_open(Some("C1"));
    let mut o = s.variants.0.take().unwrap();
    assert!(o.change(&s.session, "project.variant.fit", &json!({"variant": "Other", "designators": ["C1"], "fitted": false})));
    s.session.run("sch.set_param", json!({"designator": "R1", "name": "MPN", "value": "INVENTED-NEW"})).unwrap();
    o.follow(&s.session);
    let d = o.draft.as_ref().unwrap();
    let m = Model::new(&d.session);
    assert_eq!((d.log.len(), row(&m.bill, "C1").cells[PARTS + 1].as_str()), (1, "Not Fitted"));
    assert_eq!(read(&m.own["R1"].0, "MPN"), "INVENTED-NEW");
}

#[test]
fn a_typed_value_goes_in_the_chosen_variant() {
    let ctx = fake::context();
    let mut s = project(&ctx);
    s.variants_open(Some("C1"));
    let mut o = s.variants.0.take().unwrap();
    let m = Model::new(&s.session);
    o.variant = 1;
    o.typing = Some(Typing { name: "MPN".into(), text: " INVENTED-9 ".into(), was: String::new(), new: false });
    o.typed(&s.session, &m);
    let m = Model::new(&o.draft.as_ref().unwrap().session);
    assert_eq!(row(&m.bill, "C1").cells[PARTS..], ["", "INVENTED-9"]);
}

#[test]
fn nothing_is_cut_off() {
    let ctx = fake::context();
    let mut s = project(&ctx);
    s.variants_open(None);
    s.variants.0.as_mut().unwrap().part = Some("R3".into());
    for size in [vec2(1280.0, 800.0), vec2(1920.0, 1080.0)] {
        let texts = painted(&ctx, size, |ui| s.variants_window(ui.ctx()));
        whole(&texts, &["Variant Management", "Only Show Varied Components", "Empty means fitted, the same as the base design.", "Lite (current)", "Not Fitted", "INVENTED-ALT", "Component Parameters", "In Lite:", "Alternate Part...", "Parameter Name", "Supplier PN", "None", "Lite: 1 not fitted, 1 alternate, 1 changed.", "Add Variant", "Edit Variant...", "Delete Variant", "Cancel", "OK"]);
    }
}

#[test]
fn the_whole_footprint_error_is_shown() {
    let ctx = fake::context();
    let mut s = project(&ctx);
    s.session.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "RES-0805"})).unwrap();
    s.variants_open(None);
    s.variants.0.as_mut().unwrap().part = Some("R1".into());
    let wrong = Model::new(&s.session).wrong[0]["R1"].clone();
    let texts = painted(&ctx, vec2(1280.0, 800.0), |ui| s.variants_window(ui.ctx()));
    whole(&texts, &[&wrong, "It Fits", "Change...", "Parameter Name"]);
    let at = |w: &str| texts.iter().find(|t| t.0 == w).unwrap().1;
    assert!(at(&wrong).left() < at("Change...").left(), "it has a line of its own, so a long footprint name also has room");
}

#[test]
fn the_status_counts_parts_in_the_singular_for_one() {
    let bill = |n: usize| Bill::plain(vec!["Designator".to_string()], (1..=n).map(|i| (vec![format!("R{i}")], vec![])));
    assert_eq!(parts_status(&bill(1)), "1 part", "one part line");
    assert_eq!(parts_status(&bill(2)), "2 parts", "two part lines");
}
