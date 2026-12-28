//! Whose id is whose when a board is saved back into its KiCad file: parts with ids of their own
//! library, objects that share a KiCad id, and a file that KiCad has changed since it was read.

mod common;
#[path = "common/small.rs"]
#[allow(dead_code)]
mod small;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into};
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::Project;
use coppercraft_model::pcb::{Item, Kind};
use small::uid;
use std::path::Path;

/// Import the small board as `read`, edit it, and save it into the file as it is `then`.
fn save(read: &str, then: &str, edit: &dyn Fn(&mut Project)) -> (Saved, String) {
    let dir = temp_dir("ids");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    std::fs::write(&pcb, read).unwrap();
    let mut p = import_project(&from).unwrap().project;
    edit(&mut p);
    std::fs::write(&pcb, then).unwrap();
    let to = dir.join("out");
    let s = save_into(&p, &from, &to).unwrap();
    assert_eq!(std::fs::read_to_string(&pcb).unwrap(), then, "the source was written");
    let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
    opens(&dir, &to.join("small.kicad_pcb"));
    std::fs::remove_dir_all(&dir).unwrap();
    (s, text)
}

fn opens(dir: &Path, pcb: &Path) {
    if let Some(cli) = kicad_cli() {
        let o = run(&cli, &["pcb", "export", "gerbers", "-o", &format!("{}/", dir.join("plots").display()), pcb.to_str().unwrap()]);
        assert!(o.status.success(), "{}", out_text(&o));
    }
}

fn told(s: &Saved) -> String {
    s.unwritten.iter().map(|u| format!("{}: {}", u.object, u.what)).collect::<Vec<_>>().join("; ")
}

/// The text of the `n`th object, or of each one with that id.
fn object(text: &str, n: u32) -> String {
    Doc::parse(text).unwrap().root().lists().filter(|o| o.value("uuid").as_deref() == Some(&*uid(n))).map(|o| o.raw().to_string()).collect()
}

fn is(i: &Item, n: u32) -> bool {
    i.origin.as_ref().is_some_and(|o| o.stream == uid(n))
}

fn shift(i: &mut Item) {
    match &mut i.kind {
        Kind::Track { a, b, .. } => (a.y, b.y) = (a.y + 1_000_000, b.y + 1_000_000),
        Kind::Arc { arc, .. } => arc.centre.x += 1_000_000,
        Kind::Via(v) => v.at.x += 1_000_000,
        k => panic!("{k:?}"),
    }
}

/// The items of a part from our own library have the ids they have there, which other things on the
/// board can have too.
#[test]
fn new_parts_with_the_ids_of_others() {
    let read = small::board();
    let (s, text) = save(&read, &read, &|p| {
        let b = &p.boards[0];
        let taken: Vec<_> = b.components.iter().map(|c| c.id).chain(b.items.iter().rev().map(|i| i.id)).collect();
        for (k, name) in (1..).zip(["R3", "R4"]) {
            let mut new = (*p.boards[0].components[0]).clone();
            (new.id, new.origin, new.designator) = (p.new_id(), None, name.into());
            new.placement.at.x += 5_000_000 * k;
            new.footprint.items.iter_mut().zip(&taken).for_each(|(i, id)| (i.id, i.origin) = (*id, None));
            p.boards[0].components.push(new.into());
        }
    });
    assert_eq!(told(&s), "");
    assert!(s.taken_out.is_empty(), "{:?}", s.taken_out);
    assert_eq!(Doc::parse(&text).unwrap().root().find_all("footprint").count(), 4);
}

/// With one id for two objects it cannot be told which is which: what is done to either is told.
#[test]
fn objects_that_share_an_id() {
    let read = small::board();
    let (track, part) = (object(&read, 6), object(&read, 200));
    let twice = |o: &str| read.replacen(o, &format!("{o}\n\t{}", o.replace("105)", "106)").replace("(at 120 110 90)", "(at 125 110 90)")), 1);
    let nth = |p: &Project, n: u32, k: usize| p.boards[0].items.iter().enumerate().filter(|(_, i)| is(i, n)).nth(k).unwrap().0;
    for k in 0..2 {
        let two = twice(&track);
        let edits: [&dyn Fn(&mut Project); 2] = [
            &|p| {
                let at = nth(p, 6, k);
                p.boards[0].items.remove(at);
            },
            &|p| {
                let at = nth(p, 6, k);
                shift(&mut p.boards[0].items[at]);
            },
        ];
        for edit in edits {
            let (s, text) = save(&two, &two, edit);
            assert!(told(&s).contains("track"), "{k}: {}", told(&s));
            assert_eq!(text, two);
        }
        let two = twice(&part);
        let second = |p: &Project| p.boards[0].components.iter().enumerate().filter(|(_, c)| c.designator == "R2").nth(k).unwrap().0;
        let edits: [&dyn Fn(&mut Project); 3] = [
            &|p| {
                let at = second(p);
                p.boards[0].components.remove(at);
            },
            &|p| {
                let at = second(p);
                p.boards[0].components[at].placement.at.y += 1_000_000;
            },
            &|p| {
                let at = second(p);
                p.boards[0].components[at].footprint.items.pop();
            },
        ];
        for edit in edits {
            let (s, text) = save(&two, &two, edit);
            assert!(told(&s).contains("R2"), "{k}: {}", told(&s));
            assert_eq!(text, two);
        }
    }
    // Two lines of one part.
    let two = read.replacen(&uid(106), &uid(105), 1);
    let (s, text) = save(&two, &two, &|p| {
        let c = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        let at = c.footprint.items.iter().rposition(|i| is(i, 105)).unwrap();
        c.footprint.items.remove(at);
    });
    assert!(told(&s).contains("R1"), "{}", told(&s));
    assert_eq!(text, two);
}

/// KiCad's tuning patterns name the tracks they made.
#[test]
fn tuning_patterns() {
    let read = small::board().replacen(&format!("(group \"pair\"\n\t\t(uuid \"{}\")", uid(10)), &format!("(generated\n\t\t(uuid \"{}\")\n\t\t(type tuning_pattern)\n\t\t(name \"Tuning Pattern\")\n\t\t(layer \"F.Cu\")", uid(10)), 1);
    assert!(read.contains("tuning_pattern"));
    // The group around the pattern goes with it.
    let around = format!("\t(group \"around\"\n\t\t(uuid \"{}\")\n\t\t(members \"{}\")\n\t)\n\t(embedded_fonts no)\n)\n", uid(12), uid(10));
    let end = read.rfind("\t(embedded_fonts no)").unwrap();
    let read = format!("{}{around}", &read[..end]);
    let warned = |s: &Saved| s.warnings.iter().filter(|w| w.contains("tuning pattern")).count();

    let (s, text) = save(&read, &read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 7)).unwrap()));
    assert_eq!((told(&s), warned(&s)), (String::new(), 1));
    assert_eq!(object(&text, 10), object(&read, 10));

    let (s, text) = save(&read, &read, &|p| p.boards[0].items.retain(|i| !is(i, 7)));
    assert_eq!((told(&s), warned(&s)), (String::new(), 1));
    assert!(object(&text, 10).contains(&uid(6)) && !text.contains(&uid(7)));

    let (s, text) = save(&read, &read, &|p| p.boards[0].items.retain(|i| !is(i, 6) && !is(i, 7)));
    assert_eq!(told(&s), "");
    assert_eq!((object(&text, 10), object(&text, 12)), (String::new(), String::new()));

    let (s, _) = save(&read, &read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 8)).unwrap()));
    assert_eq!(warned(&s), 0);
}

/// What KiCad added since the import is not here, as if it was deleted here: that is told, and
/// everything else is still known by its id.
#[test]
fn a_file_that_gained_objects() {
    let read = small::board();
    let track = object(&read, 6);
    let part = object(&read, 100);
    let edit = |p: &mut Project| {
        shift(p.boards[0].items.iter_mut().find(|i| is(i, 7)).unwrap());
        p.boards[0].components.iter_mut().find(|c| c.designator == "R2").unwrap().placement.at.y += 1_000_000;
    };
    let (none, want) = save(&read, &read, &edit);
    assert!(none.taken_out.is_empty(), "{:?}", none.taken_out);
    let line = object(&read, 100).split("\t\t(fp_line").nth(1).map(|l| format!("\t\t(fp_line{l}")).unwrap();
    let field = format!("\t\t(property \"Maker\" \"any\"\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.Fab\")\n\t\t\t(hide yes)\n\t\t\t(uuid \"{}\")\n\t\t)\n", uid(503));
    let gains = [
        // In front, so that all that follows is counted on from another number.
        (&track, format!("{}\n\t{track}", track.replace(&uid(6), &uid(500)).replace("105)", "103)")), "track"),
        (&part, format!("{}\n\t{part}", part.replace("-8000-0000000001", "-8000-0000000007").replace("R1", "R9").replace("(at 110 105)", "(at 110 115)")), "R9"),
        (&line, format!("{}{line}", line.replace(&uid(105), &uid(501)).replace("-0.735", "-0.5")), "R1"),
        (&line, format!("{field}{line}"), "Maker"),
    ];
    for (what, with, name) in gains {
        let then = read.replacen(&**what, &with, 1);
        assert_ne!(then, read);
        let (s, text) = save(&read, &then, &edit);
        // The sheets have other numbers of ours then, and are told as other sheets.
        assert!(s.unwritten.iter().all(|u| u.object.starts_with("sheet ")), "{name}: {}", told(&s));
        assert!(s.taken_out.iter().any(|t| t.contains(name)), "{name}: {:?}", s.taken_out);
        assert_eq!(s.taken_out.len(), 1, "{:?}", s.taken_out);
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 100, 200] {
            assert_eq!(object(&text, n), object(&want, n), "{name}: {n}");
        }
    }
}
