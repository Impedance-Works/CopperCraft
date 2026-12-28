//! The check after a save finds damage that the writer did to things that were not edited.

#[path = "../../../tests/common/page.rs"]
mod page;

use super::compare::sheets;
use crate::project::{Given, import_project, import_with};
use crate::save::compare::Report;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::sch::Kind;
use page::{Page, pin, symbol, uuid};

/// What the check says, and what it says of the nets, when R1 of `page` is moved and the writer also does `damage`.
fn checked(tag: &str, page: &Page, damage: impl Fn(&str) -> String) -> (Vec<String>, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("coppercraft-kicad-check-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pro = dir.join("p.kicad_pro");
    std::fs::write(&pro, "{}").unwrap();
    page.save(&dir.join("p.kicad_sch"), &[symbol("R", "", &[(0, pin("passive", 0.0, "~", "1", "") + &pin("passive", 4.0, "~", "2", ""))])]);
    let was = import_project(&pro).unwrap();
    let mut now = was.project.clone();
    for i in &mut now.sheets[0].items {
        if let Kind::Component(c) = &mut i.kind && c.designator == "R1" { c.placement.at = c.placement.at + pt(0, mm(-25.4)) }
    }
    let done = super::save(&was, &now, "p", &dir, None).unwrap();
    let [(file, text)] = &done.texts[..] else { panic!("one file is changed") };
    let given = Given { board: None, sheets: [(file.clone(), damage(text))].into() };
    let again = import_with(&pro, given).unwrap();
    let mut r = Report { file: "p", out: vec![], nets: vec![] };
    sheets(&was, &now, &again, &done, &mut r);
    std::fs::remove_dir_all(dir).unwrap();
    (r.out.iter().map(|u| format!("{}: {}", u.object, u.what)).collect(), r.nets)
}

/// Text that is there once, replaced.
fn swap(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

#[test]
fn damage_to_what_was_not_edited_is_named() {
    let mut p = Page::new();
    p.part("R", (10.0, 10.0), 1, "", &[("/x", "R1", "")]).part("R", (30.0, 10.0), 1, "(property \"Maker\" \"one\" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))", &[("/x", "R2", "")]);
    let id = p.id.clone();
    p.body = p.body.replace("\"/x\"", &format!("\"/{id}\""));
    p.wire((10.0, 40.0), (14.0, 40.0)).label("label", "ALONE", (10.0, 40.0), 0);
    p.add(&format!("(text \"a note\" (exclude_from_sim no) (at 20 120 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid \"{}\"))", uuid()));
    assert_eq!(checked("none", &p, str::to_string), (vec![], vec![]));
    for (from, to, called) in [
        ("\"a note\"", "\"b note\"", "text"),
        ("\"ALONE\"", "\"ALOUD\"", "ALONE"),
        ("(xy 35.56 101.6)", "(xy 38.1 101.6)", "wire"),
        ("\"one\"", "\"two\"", "R2"),
    ] {
        let (out, _) = checked("harm", &p, |t| swap(t, from, to));
        assert!(out.iter().any(|o| o.contains(called)), "{from}: {out:?}");
    }
}

#[test]
fn parts_with_one_designator_are_told_apart_in_the_nets() {
    let mut p = Page::new();
    let root = format!("/{}", p.id);
    // One R? is wired to R2 and the other to R3, each by its first pin.
    for (y, name) in [(10.0, "R2"), (20.0, "R3")] {
        p.part("R", (10.0, y), 1, "", &[(&root, "R?", "")]).part("R", (30.0, y), 1, "", &[(&root, name, "")]);
        p.wire((10.0, y), (10.0, y - 2.0)).wire((10.0, y - 2.0), (30.0, y - 2.0)).wire((30.0, y - 2.0), (30.0, y));
    }
    p.part("R", (50.0, 10.0), 1, "", &[(&root, "R1", "")]);
    assert_eq!(checked("same", &p, str::to_string), (vec![], vec![]));
    // The two R? change places: each net still has R?.1 on it, but of the other part.
    let (_, nets) = checked("swap", &p, |t| {
        let (a, b) = ("(lib_id \"T:R\") (at 25.4 25.4 0)", "(lib_id \"T:R\") (at 25.4 50.8 0)");
        swap(&swap(&swap(t, a, "<>"), b, a), "<>", b)
    });
    assert!(nets.iter().any(|n| n.contains("R?.1")), "{nets:?}");
}
