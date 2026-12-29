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

/// With one id for two objects of one place and shape it cannot be told which is which: what is done
/// to either is told.
#[test]
fn objects_that_share_an_id() {
    let read = small::board();
    let track = object(&read, 6);
    let twice = |o: &str| read.replacen(o, &format!("{o}\n\t{o}"), 1);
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
            assert_eq!(s.unwritten.len(), 1, "{k}: one refusal for the group: {:?}", s.unwritten);
            assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "{k}: {}", s.unwritten[0].kind);
            assert_eq!(text, two);
        }
    }
    // Two lines of one part with different places.
    let two = read.replacen(&uid(106), &uid(105), 1);
    let (_, text) = save(&two, &|p| {
        let c = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        let at = c.footprint.items.iter().rposition(|i| is(i, 105)).unwrap();
        c.footprint.items.remove(at);
    });
    assert_eq!(text.matches(&uid(105)).count(), 1);
    let r1 = object(&text, 100);
    assert!(r1.contains("(start -0.25 -0.735)"), "{r1}");
    assert!(!r1.contains("(start -0.25 0.735)"), "{r1}");
    assert_eq!(object(&text, 200), object(&two, 200), "R2 is byte identical to before");
}

/// Parts with one KiCad id but different places are told apart by where they are; editing one leaves
/// the other and every unrelated object as it was.
#[test]
fn parts_that_share_an_id_are_told_apart_by_place() {
    let read = small::board();
    let part = object(&read, 200);
    let two = read.replacen(&part, &format!("{part}\n\t{}", part.replace("(at 120 110 90)", "(at 125 110 90)")), 1);
    let second = |p: &Project, k: usize| p.boards[0].components.iter().enumerate().filter(|(_, c)| c.designator == "R2").nth(k).unwrap().0;
    for k in 0..2 {
        let (s, text) = save(&two, &|p| {
            let at = second(p, k);
            p.boards[0].components[at].placement.at.y += 1_000_000;
        });
        assert!(told(&s).is_empty(), "{k}: {}", told(&s));
        let ats: Vec<String> = Doc::parse(&text).unwrap().root().find_all("footprint").filter(|f| f.value("uuid").as_deref() == Some(&*uid(200))).map(|f| f.find("at").unwrap().raw().to_string()).collect();
        let want: Vec<String> = if k == 0 { vec!["(at 120 109 90)".into(), "(at 125 110 90)".into()] } else { vec!["(at 120 110 90)".into(), "(at 125 109 90)".into()] };
        assert_eq!(ats, want, "{k}: {text}");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100] {
            assert_eq!(object(&text, n), object(&two, n), "object {n} survives moving R2 {k}");
        }
    }
    for k in 0..2 {
        let (s, text) = save(&two, &|p| {
            let at = second(p, k);
            p.boards[0].components[at].footprint.items.pop();
        });
        assert!(told(&s).is_empty(), "{k}: {}", told(&s));
        assert_eq!(text.matches(&uid(208)).count(), 1, "only one R2 loses its pad {k}");
        let footprints: Vec<String> = Doc::parse(&text).unwrap().root().find_all("footprint").filter(|f| f.value("uuid").as_deref() == Some(&*uid(200))).map(|f| f.raw().to_string()).collect();
        assert_eq!(footprints.len(), 2, "{k}");
        assert_eq!(footprints.iter().filter(|f| f.contains(&uid(208))).count(), 1, "{k}: both R2 would lose their pad");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100] {
            assert_eq!(object(&text, n), object(&two, n), "object {n} survives editing R2 {k}");
        }
    }
    for k in 0..2 {
        let (s, text) = save(&two, &|p| {
            let at = second(p, k);
            p.boards[0].components.remove(at);
        });
        assert!(told(&s).is_empty(), "{k}: {}", told(&s));
        let footprints: Vec<String> = Doc::parse(&text).unwrap().root().find_all("footprint").filter(|f| f.value("uuid").as_deref() == Some(&*uid(200))).map(|f| f.raw().to_string()).collect();
        assert_eq!(footprints.len(), 1, "{k}");
        let left = if k == 0 { "(at 125 110 90)" } else { "(at 120 110 90)" };
        assert!(footprints[0].contains(left), "{k}: {left}");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100] {
            assert_eq!(object(&text, n), object(&two, n), "object {n} survives deleting R2 {k}");
        }
    }
}

/// Either of two objects that share a UUID and have different shapes is edited by its shape; the
/// bytes of the other objects stay, and saving the reopened file again writes the same text. Objects
/// of one shape cannot be told apart and are left as they were.
#[test]
fn shared_id_with_distinct_shapes_edits_one_and_reopens() {
    let read = small::board();
    let track = object(&read, 6);
    let copy = track.replace("(start 110.9125 105)", "(start 110.9125 115)").replace("(end 114 105)", "(end 114 115)");
    assert_ne!(copy, track);
    let two = read.replacen(&track, &format!("{track}\n\t{copy}"), 1);
    for k in 0..2 {
        let dir = temp_dir("shared-shape");
        let from = small::project(&dir);
        let pcb = from.with_extension("kicad_pcb");
        std::fs::write(&pcb, &two).unwrap();
        let i = import_project(&from).unwrap();
        let mut p = i.project;
        let target = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, 6)).nth(k).unwrap().0;
        if let Kind::Track { width, .. } = &mut p.boards[0].items[target].kind {
            *width = 400_000;
        }
        let to = dir.join("out");
        let s = save_into(&p, &from, &i.read, &to).unwrap();
        assert_eq!(s.changed, ["small.kicad_pcb"]);
        assert!(s.unwritten.is_empty(), "{k}: {:?}", s.unwritten);
        assert_eq!(std::fs::read_to_string(&pcb).unwrap(), two, "the source was written");
        let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
        opens(&dir, &to.join("small.kicad_pcb"));
        let segments = |text: &str| Doc::parse(text).unwrap().root().find_all("segment").filter(|n| n.value("uuid").as_deref() == Some(&*uid(6))).map(|n| n.raw().to_string()).collect::<Vec<_>>();
        let before = segments(&two);
        let after = segments(&text);
        assert_eq!((before.len(), after.len()), (2, 2));
        let other = 1 - k;
        let place = if k == 0 { "105" } else { "115" };
        assert_eq!(after[other], before[other], "{k}: the other object with that id keeps its bytes");
        assert!(after[k].contains("(width 0.4)"), "{k}: the edited object is written: {}", after[k]);
        assert!(after[k].contains(place), "{k}: the edited object is the one at {place}: {}", after[k]);
        assert_eq!(text, two.replacen(&before[k], &after[k], 1), "{k}: only the edited object's bytes changed");
        let again = import_project(&to.join("small.kicad_pro")).unwrap();
        let to2 = dir.join("again");
        let s2 = save_into(&again.project, &to.join("small.kicad_pro"), &again.read, &to2).unwrap();
        assert!(s2.changed.is_empty(), "{k}: {:?}", s2.changed);
        assert!(s2.unwritten.is_empty(), "{k}: {:?}", s2.unwritten);
        assert_eq!(std::fs::read_to_string(to2.join("small.kicad_pcb")).unwrap(), text, "{k}: a second save writes the same bytes");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    let dir = temp_dir("shared-shape-ambiguous");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    let same = read.replacen(&track, &format!("{track}\n\t{track}"), 1);
    std::fs::write(&pcb, &same).unwrap();
    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let target = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, 6)).nth(1).unwrap().0;
    if let Kind::Track { width, .. } = &mut p.boards[0].items[target].kind {
        *width = 400_000;
    }
    let to = dir.join("out");
    let s = save_into(&p, &from, &i.read, &to).unwrap();
    assert!(told(&s).contains("track"), "{}", told(&s));
    assert_eq!(s.unwritten.len(), 1, "one refusal for the group: {:?}", s.unwritten);
    assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "{}", s.unwritten[0].kind);
    assert_eq!(std::fs::read_to_string(&pcb).unwrap(), same);
    assert_eq!(std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap(), same, "indistinguishable objects leave the file untouched");
    std::fs::remove_dir_all(&dir).unwrap();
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
    let (_, text) = save(&read, &|p| {
        let item = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().footprint.items.iter_mut()
            .find(|i| matches!(&i.kind, Kind::Region { kind: RegionKind::BoardCutout, .. })).expect("opening in R1");
        let Kind::Region { polygon, .. } = &mut item.kind else { unreachable!() };
        polygon.outline.iter_mut().for_each(|p| p.x += 2_000_000);
    });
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
    let (_, text) = save(&read, &|p| {
        let item = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().footprint.items.iter_mut()
            .find(|i| matches!(&i.kind, Kind::Region { kind: RegionKind::BoardCutout, .. })).expect("opening in R1");
        let Kind::Region { polygon, .. } = &mut item.kind else { unreachable!() };
        polygon.outline.iter_mut().for_each(|p| p.x += 2_000_000);
    });
    let doc = Doc::parse(&text).unwrap();
    let openings: Vec<_> = doc.root().find_all("footprint").flat_map(|f| f.find_all("fp_poly")).collect();
    assert_eq!(openings.len(), 1, "the moved opening replaces the old one");
    assert_eq!(openings[0].value("uuid").as_deref(), Some(&*uid(141)), "the opening keeps its id");
    assert!(openings[0].raw().contains("(xy 2.5"), "the opening is where it was moved: {}", openings[0].raw());
    for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 200] {
        assert_eq!(object(&text, n), object(&read, n), "object {n} keeps its id and text");
    }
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
