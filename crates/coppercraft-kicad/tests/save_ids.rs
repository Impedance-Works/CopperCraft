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
use coppercraft_model::pcb::{Item, Kind, RegionKind};
use small::uid;
use std::path::Path;

/// Import the small board as `read`, edit it, and save it.
fn save(read: &str, edit: &dyn Fn(&mut Project)) -> (Saved, String) {
    let dir = temp_dir("ids");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    std::fs::write(&pcb, read).unwrap();
    let i = import_project(&from).unwrap();
    let mut p = i.project;
    edit(&mut p);
    let to = dir.join("out");
    let s = save_into(&p, &from, &i.read, &to).unwrap();
    assert_eq!(std::fs::read_to_string(&pcb).unwrap(), read, "the source was written");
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

fn opening(p: &mut Project) -> &mut Item {
    p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().footprint.items.iter_mut()
        .find(|i| matches!(&i.kind, Kind::Region { kind: RegionKind::BoardCutout, .. })).expect("opening in R1")
}

fn move_opening(p: &mut Project, dx: i64) {
    let Kind::Region { polygon, .. } = &mut opening(p).kind else { unreachable!() };
    polygon.outline.iter_mut().for_each(|p| p.x += dx);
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
    let (s, text) = save(&read, &|p| {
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
            let (s, text) = save(&two, edit);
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
            let (s, text) = save(&two, edit);
            assert!(told(&s).contains("R2"), "{k}: {}", told(&s));
            assert_eq!(text, two);
        }
    }
    // Two lines of one part.
    let two = read.replacen(&uid(106), &uid(105), 1);
    let (s, text) = save(&two, &|p| {
        let c = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        let at = c.footprint.items.iter().rposition(|i| is(i, 105)).unwrap();
        c.footprint.items.remove(at);
    });
    assert!(told(&s).contains("R1"), "{}", told(&s));
    assert_eq!(text, two);
}

/// KiCad writes files with one id for more than one object, and a part can have an opening of its own
/// in the board. Moving the part, or the opening inside it, leaves every other object where it was.
#[test]
fn shared_ids_and_moved_openings_keep_unaffected_items() {
    let opening = format!(
        "\t\t(fp_poly\n\t\t\t(pts (xy -0.5 2) (xy 0.5 2) (xy 0.5 3) (xy -0.5 3))\n\t\t\t(stroke (width 0.05) (type solid))\n\t\t\t(fill no)\n\t\t\t(layer \"Edge.Cuts\")\n\t\t\t(uuid \"{}\")\n\t\t)\n",
        uid(141)
    );
    let read = small::board().replacen("\t\t(pad \"1\" smd roundrect", &format!("{opening}\t\t(pad \"1\" smd roundrect"), 1);
    assert_eq!(read.matches("(fp_poly").count(), 1);
    // Every object except R1, which carries the opening.
    let unaffected = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 200];

    // The opening moves with its part.
    let (_, text) = save(&read, &|p| {
        p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().placement.at.x += 5_000_000;
    });
    assert!(text.contains("(at 115 105)"), "{text}");
    for n in unaffected {
        assert_eq!(object(&text, n), object(&read, n), "object {n} survives the moved part");
    }
    assert_eq!(text.matches(&uid(11)).count(), 2, "both objects with one id survive");
    assert_eq!(text.matches("(fp_poly").count(), 1, "the opening survives with its part");

    // Moving the opening inside its part leaves the rest of the board alone too. What the save says
    // of the opening is looked at elsewhere; no other object is taken or changed.
    let (_, text) = save(&read, &|p| move_opening(p, 2_000_000));
    assert!(text.contains("(xy 2.5"), "moved opening is written: {text}");
    for n in unaffected {
        assert_eq!(object(&text, n), object(&read, n), "object {n} survives the moved opening");
    }
    assert_eq!(text.matches(&uid(11)).count(), 2, "both objects with one id survive");
}

/// Moving an opening inside a part keeps the opening's own id, leaves one opening in its place, and
/// changes no other object on the board.
#[test]
fn a_moved_opening_in_a_part_keeps_its_id_and_other_ids() {
    let opening = format!(
        "\t\t(fp_poly\n\t\t\t(pts (xy -0.5 2) (xy 0.5 2) (xy 0.5 3) (xy -0.5 3))\n\t\t\t(stroke (width 0.05) (type solid))\n\t\t\t(fill no)\n\t\t\t(layer \"Edge.Cuts\")\n\t\t\t(uuid \"{}\")\n\t\t)\n",
        uid(141)
    );
    let read = small::board().replacen("\t\t(pad \"1\" smd roundrect", &format!("{opening}\t\t(pad \"1\" smd roundrect"), 1);
    let (_, text) = save(&read, &|p| move_opening(p, 2_000_000));
    let doc = Doc::parse(&text).unwrap();
    let openings: Vec<_> = doc.root().find_all("footprint").flat_map(|f| f.find_all("fp_poly")).collect();
    assert_eq!(openings.len(), 1, "the moved opening replaces the old one");
    assert_eq!(openings[0].value("uuid").as_deref(), Some(&*uid(141)), "the opening keeps its id");
    assert!(openings[0].raw().contains("(xy 2.5"), "the opening is where it was moved: {}", openings[0].raw());
    for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 200] {
        assert_eq!(object(&text, n), object(&read, n), "object {n} keeps its id and text");
    }
}

/// Moving an opening twice, through a save and a new import, keeps its id and every other object's
/// id, and leaves one opening and one of every other object.
#[test]
fn moving_an_opening_twice_across_a_save_keeps_its_identity() {
    let opening = format!(
        "\t\t(fp_poly\n\t\t\t(pts (xy -0.5 2) (xy 0.5 2) (xy 0.5 3) (xy -0.5 3))\n\t\t\t(stroke (width 0.05) (type solid))\n\t\t\t(fill no)\n\t\t\t(layer \"Edge.Cuts\")\n\t\t\t(uuid \"{}\")\n\t\t)\n",
        uid(141)
    );
    let read = small::board().replacen("\t\t(pad \"1\" smd roundrect", &format!("{opening}\t\t(pad \"1\" smd roundrect"), 1);
    let dir = temp_dir("ids");
    let from = small::project(&dir);
    std::fs::write(from.with_extension("kicad_pcb"), &read).unwrap();

    let check = |text: &str, x: &str| {
        let doc = Doc::parse(text).unwrap();
        let openings: Vec<_> = doc.root().find_all("footprint").flat_map(|f| f.find_all("fp_poly")).collect();
        assert_eq!(openings.len(), 1, "one opening after the save: {text}");
        assert_eq!(openings[0].value("uuid").as_deref(), Some(&*uid(141)), "the opening keeps its id");
        assert!(openings[0].raw().contains(&format!("(xy {x}")), "the opening is where it was moved: {}", openings[0].raw());
        assert_eq!(doc.root().find_all("footprint").count(), 2, "no part is duplicated: {text}");
        assert_eq!(text.matches("(uuid \"").count(), read.matches("(uuid \"").count(), "no object is added or duplicated");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100, 101, 102, 103, 104, 105, 106, 107, 108, 141, 200] {
            assert_eq!(text.matches(&uid(n)).count(), read.matches(&uid(n)).count(), "object {n} keeps its id");
        }
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 200] {
            assert_eq!(object(text, n), object(&read, n), "object {n} keeps its id and text");
        }
    };

    let mut first = import_project(&from).unwrap();
    move_opening(&mut first.project, 2_000_000);
    let one = dir.join("one");
    save_into(&first.project, &from, &first.read, &one).unwrap();
    check(&std::fs::read_to_string(one.join("small.kicad_pcb")).unwrap(), "2.5");

    let from = one.join("small.kicad_pro");
    let mut second = import_project(&from).unwrap();
    move_opening(&mut second.project, 2_000_000);
    let two = dir.join("two");
    save_into(&second.project, &from, &second.read, &two).unwrap();
    check(&std::fs::read_to_string(two.join("small.kicad_pcb")).unwrap(), "4.5");
    std::fs::remove_dir_all(&dir).unwrap();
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

    let (s, text) = save(&read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 7)).unwrap()));
    assert_eq!((told(&s), warned(&s)), (String::new(), 1));
    assert_eq!(object(&text, 10), object(&read, 10));

    let (s, text) = save(&read, &|p| p.boards[0].items.retain(|i| !is(i, 7)));
    assert_eq!((told(&s), warned(&s)), (String::new(), 1));
    assert!(object(&text, 10).contains(&uid(6)) && !text.contains(&uid(7)));

    let (s, text) = save(&read, &|p| p.boards[0].items.retain(|i| !is(i, 6) && !is(i, 7)));
    assert_eq!(told(&s), "");
    assert_eq!((object(&text, 10), object(&text, 12)), (String::new(), String::new()));

    let (s, _) = save(&read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 8)).unwrap()));
    assert_eq!(warned(&s), 0);
}

/// What was deleted here is listed, by its name.
#[test]
fn what_is_taken_out_is_listed() {
    let read = small::board();
    let (s, _) = save(&read, &|p| p.boards[0].components.retain(|c| c.designator != "R2"));
    assert_eq!(told(&s), "");
    assert!(s.taken_out.len() == 1 && s.taken_out[0].contains("R2"), "{:?}", s.taken_out);
}

/// A project that is not as it was read is refused, with the names of the files.
#[test]
fn files_that_are_not_as_they_were() {
    let is_refused = |what: &str, change: &dyn Fn(&Path), said: &[&str]| {
        let dir = temp_dir("since");
        let from = small::project(&dir);
        let i = import_project(&from).unwrap();
        change(from.parent().unwrap());
        let e = save_into(&i.project, &from, &i.read, &dir.join("out")).map(|s| s.changed).unwrap_err();
        assert!(e.starts_with("nothing was written: ") && said.iter().all(|s| e.contains(s)), "{what}: {e}");
        assert!(!dir.join("out").exists(), "{what}");
        std::fs::remove_dir_all(&dir).unwrap();
    };
    let edit = |f: &'static str, a: &'static str, b: &'static str| move |d: &Path| {
        let old = std::fs::read_to_string(d.join(f)).unwrap();
        assert!(old.contains(a), "{a}");
        std::fs::write(d.join(f), old.replacen(a, b, 1)).unwrap();
    };
    for (a, b) in [("(width 0.25)", "(width 0.5)"), ("(at 110 105)", "(at 111 106)"), ("\"10k\"", "\"22k\"")] {
        is_refused(a, &edit("small.kicad_pcb", a, b), &["small.kicad_pcb was changed", "import the project again"]);
    }
    is_refused("sheet", &edit("sub/below.kicad_sch", "note", "word"), &["sub/below.kicad_sch was changed"]);
    is_refused("project", &edit("small.kicad_pro", "2.50", "2.51"), &["small.kicad_pro was changed"]);
    is_refused("rules", &edit("small.kicad_dru", "a note", "a rule"), &["small.kicad_dru was changed"]);
    is_refused("rules gone", &|d| std::fs::remove_file(d.join("small.kicad_dru")).unwrap(), &["small.kicad_dru is not used or not there any more"]);
    is_refused("board gone", &|d| std::fs::remove_file(d.join("small.kicad_pcb")).unwrap(), &["small.kicad_pcb is not used or not there any more"]);
    is_refused("a sheet more", &|d| {
        std::fs::write(d.join("small.kicad_sch"), small::sheet(1000, &["sub/below.kicad_sch", "more.kicad_sch"])).unwrap();
        std::fs::write(d.join("more.kicad_sch"), small::sheet(3000, &[])).unwrap();
    }, &["small.kicad_sch was changed", "more.kicad_sch is new"]);
    // Other line ends, as git makes them, are no change.
    let dir = temp_dir("since");
    let from = small::project(&dir);
    let i = import_project(&from).unwrap();
    let pcb = from.with_extension("kicad_pcb");
    std::fs::write(&pcb, small::board().replace('\n', "\r\n")).unwrap();
    save_into(&i.project, &from, &i.read, &dir.join("out")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}
