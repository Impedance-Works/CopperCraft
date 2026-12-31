//! What is drawn over what on a sheet.

use super::*;
use super::named::{on_sheet, send};
use super::rounds::in_altium;
use coppercraft_model::sch;

const RELOAD: &str = "project.reload_altium";

fn left(k: &sch::Kind) -> Option<i64> {
    if let sch::Kind::Shape(sch::Shape::Rect { a, .. }) = k { Some(a.x / 25_400) } else { None }
}

/// The left edges of the filled rectangles, the undermost first.
fn fills(s: &Session) -> Vec<i64> {
    s.project.sheets[0].items.iter().filter_map(|i| left(&i.kind)).collect()
}

fn fill(s: &mut Session, x: i64) {
    run(s, "sch.place.drawing_tools.rectangle", json!({"sheet": 0, "a": [mil(x), "5000mil"], "b": [mil(x + 900), "5300mil"], "filled": true}));
}

fn move_to(s: &mut Session, x: i64, to: &str) {
    let id = s.project.sheets[0].items.iter().find(|i| left(&i.kind) == Some(x)).unwrap().id;
    run(s, to, json!({"items": on_sheet(id)}));
}

/// Three overlapping fills that are in Altium's files.
fn begun(name: &str) -> (Session, PathBuf) {
    begun_with(name, &[5000, 5100, 5200])
}

fn begun_with(name: &str, lefts: &[i64]) -> (Session, PathBuf) {
    let (mut s, dir) = drawn(name);
    for x in lefts {
        fill(&mut s, *x);
    }
    imported(&mut s, &dir);
    (opened(&dir), dir)
}

fn fill_records(d: &mut SchDoc) -> Vec<usize> {
    let at: Vec<usize> = d.objects_mut().iter().enumerate().filter(|(_, r)| r.get_str("RECORD").as_deref() == Some("14") && r.owner_index().is_none()).map(|(k, _)| k).collect();
    assert!(at.len() >= 3);
    at
}

/// Draw the undermost of the fills over the one above it.
fn swap(d: &mut SchDoc) {
    swap_at(d, 0);
}

fn swap_at(d: &mut SchDoc, k: usize) {
    let at = fill_records(d);
    d.objects_mut().swap(at[k], at[k + 1]);
}

#[test]
fn an_order_changed_here_is_named_as_not_written() {
    let (mut s, dir) = begun("order-here");
    move_to(&mut s, 5000, "edit.move.bring_to_front");
    let (back, said) = sent_back(&mut s, &dir);
    assert_eq!((fills(&s), fills(&back)), (vec![5100, 5200, 5000], vec![5000, 5100, 5200]));
    assert!(said.contains("changes to what is drawn over what are not written"), "{said}");
    // Not taken for Altium's edit, and not lost here.
    in_altium(&dir, |d| super::rounds::relabel(d, "SCK", "SCLK"));
    run(&mut s, RELOAD, json!({"keep": true}));
    assert_eq!(fills(&s), [5100, 5200, 5000]);
}

#[test]
fn a_new_fill_at_the_back_is_named_and_one_on_top_is_not() {
    let (mut s, dir) = begun("order-new");
    fill(&mut s, 5300);
    let (back, said) = sent_back(&mut s, &dir);
    assert_eq!(fills(&back), [5000, 5100, 5200, 5300]);
    assert!(!said.contains("drawn over"), "{said}");
    fill(&mut s, 5400);
    move_to(&mut s, 5400, "edit.move.send_to_back");
    let (_, said) = sent_back(&mut s, &dir);
    assert!(said.contains("changes to what is drawn over what are not written"), "{said}");
}

#[test]
fn an_order_changed_in_altium_is_taken_beside_edits_here() {
    for edits in [false, true] {
        let (mut s, dir) = begun("order-there");
        if edits {
            label(&mut s, 0, 500, 6000, "MINE");
            fill(&mut s, 5300);
        }
        in_altium(&dir, swap);
        let r = run(&mut s, RELOAD, json!({"keep": true}));
        assert_eq!(fills(&s)[..3], [5100, 5000, 5200], "{r}");
        assert!(r["loaded"].to_string().contains("drawing order of sheet"), "{r}");
        let said = send(&mut s, &dir);
        assert!(!said.contains("drawn over"), "{said}");
        assert_eq!(fills(&opened(&dir)), fills(&s));
    }
}

#[test]
fn an_order_changed_on_both_sides_is_a_clash() {
    let (mut s, dir) = begun("order-both");
    // 5100 under 5000 here and over 5200 there, which is over 5000.
    move_to(&mut s, 5100, "edit.move.send_to_back");
    in_altium(&dir, |d| swap_at(d, 1));
    let why = s.run(RELOAD, json!({"keep": true})).unwrap_err().to_string();
    assert!(why.contains("the drawing order of sheet"), "{why}");
    assert_eq!(fills(&s), [5100, 5000, 5200]);
}

/// The order that the export asked for was made in Altium, or each side turned round other shapes:
/// both hold, so nothing stops the load.
#[test]
fn orders_changed_on_both_sides_that_go_together_are_no_clash() {
    for (lefts, front, at, both) in [
        // The same look, in another order of what is apart from it.
        (&[5000, 5100, 8000][..], 5000, 0, &[5100, 8000, 5000][..]),
        // What was moved here hides nothing.
        (&[5000, 5100, 8000, 11000], 8000, 0, &[5100, 5000, 8000, 11000]),
        // Two that lie on each other here, and two others there.
        (&[5000, 5100, 8000, 8100], 5000, 2, &[5100, 8100, 8000, 5000]),
        // What was done there is part of what was done here.
        (&[5000, 5100, 5200], 5000, 0, &[5100, 5200, 5000]),
    ] {
        let (mut s, dir) = begun_with("order-together", lefts);
        move_to(&mut s, front, "edit.move.bring_to_front");
        send(&mut s, &dir);
        in_altium(&dir, |d| {
            swap_at(d, at);
            super::rounds::relabel(d, "SCK", "SCLK");
        });
        run(&mut s, RELOAD, json!({"keep": true}));
        assert_eq!(fills(&s), both);
        assert!(super::rounds::labels(&s).contains(&"SCLK".into()));
        _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_text_that_goes_under_a_fill_is_named() {
    let (mut s, dir) = drawn("order-text");
    fill(&mut s, 5000);
    run(&mut s, "sch.place.text", json!({"sheet": 0, "at": ["4900mil", "5100mil"], "text": "Read me"}));
    imported(&mut s, &dir);
    let mut s = opened(&dir);
    move_to(&mut s, 5000, "edit.move.bring_to_front");
    let (_, said) = sent_back(&mut s, &dir);
    assert!(said.contains("over text"), "{said}");
}

/// What was placed here on a fill that Altium sent to the back is still over all it was over, and
/// what was placed under one is still under it.
#[test]
fn what_is_new_here_is_not_hidden_by_an_order_changed_in_altium() {
    let (mut s, dir) = begun("order-over");
    run(&mut s, "sch.place.text", json!({"sheet": 0, "at": ["5300mil", "5100mil"], "text": "Read me"}));
    fill(&mut s, 5050);
    move_to(&mut s, 5050, "edit.move.send_to_back");
    // The topmost of the three goes to the back.
    in_altium(&dir, |d| {
        let at = fill_records(d);
        d.objects_mut().swap(at[1], at[2]);
        d.objects_mut().swap(at[0], at[1]);
    });
    run(&mut s, RELOAD, json!({"keep": true}));
    assert_eq!(fills(&s), [5050, 5200, 5000, 5100]);
    let items = &s.project.sheets[0].items;
    let text = items.iter().position(|i| matches!(&i.kind, sch::Kind::Text(t) if t.text == "Read me")).unwrap();
    assert!(items[text..].iter().all(|i| left(&i.kind).is_none()));
}

/// Two orders of what does not lie on each other look the same, so they are no clash.
#[test]
fn an_order_that_does_not_show_is_no_clash() {
    let (mut s, dir) = drawn("order-apart");
    for x in [2000, 3500, 5000] {
        fill(&mut s, x);
    }
    imported(&mut s, &dir);
    let mut s = opened(&dir);
    move_to(&mut s, 2000, "edit.move.bring_to_front");
    in_altium(&dir, |d| {
        swap(d);
        super::rounds::relabel(d, "SCK", "SCLK");
    });
    run(&mut s, RELOAD, json!({"keep": true}));
    assert!(super::rounds::labels(&s).contains(&"SCLK".into()));
}
