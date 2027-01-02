//! A part's designator and comment text placed, turned, sized and given a font on their own.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Rect, pt};
use coppercraft_model::sch::{self, LabelPlace};
use serde_json::{Value, json};

const MIL: i64 = 25_400;

fn session() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));     run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"}));
    s
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn labels(s: &Session) -> (LabelPlace, LabelPlace) {
    let sheet = &s.project.sheets[0];
    let c = sheet.items.iter().find_map(|i| match &i.kind { sch::Kind::Component(c) => Some(c), _ => None }).unwrap();
    let (d, v) = sch::LabelRoom::new(sheet).labels(c);
    (d, v.unwrap())
}

fn saved(s: &Session) -> String {
    let name = format!("part-text-{}-{}.ccsch", std::process::id(), std::thread::current().name().unwrap_or("t").replace("::", "-"));
    let path = std::env::temp_dir().join(name);
    coppercraft_model::file::save(&s.project, &path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(path);
    text
}

#[test]
fn a_part_text_keeps_its_place_and_follows_the_part() {
    let mut s = session();
    let plain = saved(&s);
    let auto = labels(&s);
    assert!(!plain.contains("_CommentText"));

    run(&mut s, "sch.label.set", json!({"designator": "R1", "which": "comment", "at": ["1200mil", "1100mil"], "rotation": 90, "size": "80mil", "font": "Liberation Sans"}));
    let k = labels(&s).1;
    assert_eq!((k.at.x, k.at.y, k.angle, k.size), (1200 * MIL, 1100 * MIL, 90.0, 80 * MIL));
    assert!(saved(&s).contains("_CommentText"));

    // It follows the part when the part moves, turns and flips.
    let id = s.project.sheets[0].items[0].id.0;
    let part = json!([{"in": "sheet", "sheet": 0, "id": id}]);
    run(&mut s, "edit.move", json!({"items": part, "dx": "100mil", "dy": 0}));
    assert_eq!(labels(&s).1.at.x, 1300 * MIL);
    s.undo().unwrap();
    // 200 mil right and 100 mil above the part's origin turns to 100 mil left and 200 mil above.
    run(&mut s, "edit.rotate", json!({"items": part, "angle": 90, "about": ["1000mil", "1000mil"]}));
    let turned = labels(&s).1;
    assert_eq!((turned.at.x, turned.at.y), (900 * MIL, 1200 * MIL));
    s.undo().unwrap();
    let before = labels(&s).1;
    run(&mut s, "edit.mirror", json!({"items": part, "axis": "x", "about": ["1000mil", "1000mil"]}));
    let (was, now) = (sch::label_rect(&before), sch::label_rect(&labels(&s).1));
    let axis = 1000 * MIL;
    let want = Rect::new(pt(2 * axis - was.max.x, was.min.y), pt(2 * axis - was.min.x, was.max.y));
    assert_eq!(now, want, "the text follows the part to its mirror image");
    s.undo().unwrap();

    run(&mut s, "sch.label.set", json!({"designator": "R1", "which": "comment", "autoposition": true}));
    let back = labels(&s).1;
    assert_eq!((back.at, back.angle, back.size), (auto.1.at, 0.0, 80 * MIL));
    s.undo().unwrap();
    assert_eq!(labels(&s).1.at.x, 1200 * MIL);
}

#[test]
fn a_chosen_stroke_font_overrides_the_sheet_font() {
    let mut s = session();
    run(&mut s, "sch.sheet.set", json!({"sheet": 0, "font": "Inter"}));
    run(&mut s, "sch.label.set", json!({"designator": "R1", "font": "stroke"}));
    let sheet = &s.project.sheets[0];
    let c = sheet.items.iter().find_map(|i| match &i.kind { sch::Kind::Component(c) => Some(c), _ => None }).unwrap();
    let face = &sheet.system_font.face;
    assert_eq!(coppercraft_model::part_text::drawn_font(c, coppercraft_model::part_text::DESIGNATOR_TEXT, face), coppercraft_model::pcb::TextFont::Stroke);
}

#[test]
fn moving_by_hand_turns_autoposition_off_and_on_again_leaves_no_trace() {
    let mut s = session();
    let plain = saved(&s);
    let auto = labels(&s).0;
    assert_eq!(run(&mut s, "sch.label.move", json!({"designator": "R1", "dx": "100mil"}))["autoposition"], false);
    assert_eq!(labels(&s).0.at.x, auto.at.x + 100 * MIL);
    run(&mut s, "sch.label.move", json!({"designator": "R1", "reset": true}));
    assert_eq!(saved(&s), plain);
}

#[test]
fn refuses_what_it_cannot_draw_and_changes_nothing() {
    let mut s = session();
    let plain = saved(&s);
    for (v, why) in [
        (json!({"designator": "R9", "size": "80mil"}), "no component R9"),
        (json!({"designator": "R1", "rotation": 45}), "0, 90, 180 or 270"),
        (json!({"designator": "R1", "rotation": 90, "autoposition": true}), "Autoposition"),
        (json!({"designator": "R1", "size": 0}), "above 0"),
    ] {
        let e = s.run("sch.label.set", v).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    }
    assert_eq!(saved(&s), plain);
}

#[test]
fn tidy_of_a_named_part_turns_autoposition_back_on_and_keeps_the_size() {
    let mut s = session();
    let auto = labels(&s).0;
    run(&mut s, "sch.label.set", json!({"designator": "R1", "at": ["3000mil", "3000mil"], "size": "80mil"}));
    run(&mut s, "sch.labels.tidy", json!({}));
    assert_eq!(labels(&s).0.at.x, 3000 * MIL, "placed by hand");
    run(&mut s, "sch.labels.tidy", json!({"designators": ["R1"]}));
    let d = labels(&s).0;
    assert_eq!((d.at, d.size), (auto.at, 80 * MIL));
}
