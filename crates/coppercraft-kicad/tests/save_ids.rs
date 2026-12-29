//! Whose id is whose when a board is saved back into its KiCad file: parts with ids of their own
//! library, objects that share a KiCad id, and a file that KiCad has changed since it was read.

mod common;
#[path = "common/small.rs"]
#[allow(dead_code)]
mod small;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into, save_over};
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::Project;
use coppercraft_model::pcb::{Item, Kind};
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

/// The top-level objects of a board as their uuid (none where they have none) and raw text, in
/// file order.
fn raw_nodes(text: &str) -> Vec<(Option<String>, String)> {
    Doc::parse(text).unwrap().root().lists().map(|o| (o.value("uuid").map(|u| u.into_owned()), o.raw().to_string())).collect()
}

/// The objects whose raw text differs between two boards, keeping every object in its place.
fn changed_nodes(before: &str, after: &str) -> Vec<Option<String>> {
    let (a, b) = (raw_nodes(before), raw_nodes(after));
    assert_eq!(a.len(), b.len(), "the number of objects changed");
    let mut changed = vec![];
    for ((ka, ra), (kb, rb)) in a.iter().zip(&b) {
        assert_eq!(ka, kb, "an object moved in the file");
        if ra != rb {
            changed.push(ka.clone());
        }
    }
    changed
}

/// Only the object `n` has other raw text in `after` than in `before`.
fn only_object_changed(before: &str, after: &str, n: u32) {
    assert_eq!(changed_nodes(before, after), vec![Some(uid(n))], "only the edited object is written");
}

/// Only the objects `changed` have other raw text in `after` than in `before`.
fn only_objects_changed(before: &str, after: &str, changed: &[u32]) {
    let mut want: Vec<Option<String>> = changed.iter().map(|n| Some(uid(*n))).collect();
    want.sort();
    let mut got = changed_nodes(before, after);
    got.sort();
    assert_eq!(got, want, "only the expected objects are written");
}

/// The raw text of the ground zone's stored fill.
fn ground_fill(text: &str) -> String {
    let doc = Doc::parse(text).unwrap();
    let zone = doc.root().lists().find(|z| z.value("uuid").as_deref() == Some(&*uid(9))).expect("the ground zone");
    zone.find_all("filled_polygon").map(|f| f.raw().to_string()).collect::<Vec<_>>().join("\n")
}

fn track_points(p: &Project, n: u32) -> ((i64, i64), (i64, i64)) {
    match &p.boards[0].items.iter().find(|i| is(i, n)).unwrap_or_else(|| panic!("no item {n}")).kind {
        Kind::Track { a, b, .. } => ((a.x, a.y), (b.x, b.y)),
        k => panic!("item {n} is {k:?}"),
    }
}

fn via_at(p: &Project, n: u32) -> (i64, i64) {
    match &p.boards[0].items.iter().find(|i| is(i, n)).unwrap_or_else(|| panic!("no item {n}")).kind {
        Kind::Via(v) => (v.at.x, v.at.y),
        k => panic!("item {n} is {k:?}"),
    }
}

/// The small board with a copper line under the ground pour, which a refill has to go around.
fn with_obstacle() -> String {
    let text = small::board();
    let marker = "\t(embedded_fonts no)\n)";
    assert_eq!(text.matches(marker).count(), 1, "the small board changed shape");
    let obstacle = format!("\t(segment\n\t\t(start 104 104)\n\t\t(end 105 104)\n\t\t(width 0.25)\n\t\t(layer \"B.Cu\")\n\t\t(net \"/A\")\n\t\t(uuid \"{}\")\n\t)\n", uid(900));
    text.replace(marker, &format!("{obstacle}{marker}"))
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

/// A board save with no edit keeps its bytes, and an edit writes only the object that changed.
#[test]
fn board_edits_keep_every_other_object_byte_for_byte() {
    let read = small::board();
    let (s, text) = save(&read, &|_| {});
    assert_eq!(told(&s), "");
    assert_eq!(text, read, "a save with no edit changes nothing");

    let (s, text) = save(&read, &|p| {
        p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().placement.at.y += 1_000_000;
    });
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 100);

    let (s, text) = save(&read, &|p| {
        let c = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        c.params.iter_mut().find(|q| q.name == "Value").unwrap().value = "22k".into();
    });
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 100);

    let (s, text) = save(&read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 6)).unwrap()));
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 6);

    let (s, text) = save(&read, &|p| {
        let zone = p.boards[0].items.iter_mut().find(|i| is(i, 9)).unwrap();
        if let Kind::Pour(z) = &mut zone.kind { z.settings.clearance = Some(250_000) } else { panic!("item 9 is not a pour") }
    });
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 9);
}

/// A CopperCraft edit, a native KiCad save with a refill, a reload and a different CopperCraft edit:
/// both edits and KiCad's fill stay, and each own save writes only its edited object.
#[test]
fn alternating_edits_with_native_kicad_keep_all_changes_and_untouched_objects() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("alternating_edits_with_native_kicad_keep_all_changes_and_untouched_objects", "kicad-cli");
        return;
    };
    let dir = temp_dir("alternate-native");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    let read = with_obstacle();
    std::fs::write(&pcb, &read).unwrap();
    let store = dir.join("backups");

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let was_track = track_points(&p, 6);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 6)).unwrap());
    let want_track = ((was_track.0.0, was_track.0.1 + 1_000_000), (was_track.1.0, was_track.1.1 + 1_000_000));
    let first_before = std::fs::read(&pcb).unwrap();
    let first = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(first.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&first.saved), "");
    assert_eq!(first.files, [pcb.clone()]);
    assert!(first.backup.starts_with(&store) && first.backup.is_dir(), "the first save made a backup: {:?}", first.backup);
    assert_eq!(std::fs::read(first.backup.join("small.kicad_pcb")).unwrap(), first_before, "the first backup holds the board before the first save");
    let first_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&read, &first_text, 6);

    let fill_before = ground_fill(&first_text);
    assert!(!fill_before.is_empty(), "the fixture has a ground fill");
    let report = dir.join("native-drc.txt");
    let out = run(&cli, &["pcb", "drc", "--refill-zones", "--save-board", "-o", report.to_str().unwrap(), pcb.to_str().unwrap()]);
    assert!(out.status.success(), "native KiCad refill failed: {}", out_text(&out));
    let native_text = std::fs::read_to_string(&pcb).unwrap();
    assert_ne!(native_text, first_text, "native KiCad saved the board: {}", out_text(&out));
    let fill_after = ground_fill(&native_text);
    assert_ne!(fill_after, fill_before, "native KiCad refilled the ground pour: {}", out_text(&out));

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    assert_eq!(track_points(&p, 6), want_track, "the first CopperCraft edit survived KiCad's save");
    let was_via = via_at(&p, 8);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 8)).unwrap());
    let want_via = (was_via.0 + 1_000_000, was_via.1);
    let second_before = std::fs::read(&pcb).unwrap();
    assert_eq!(second_before, native_text.as_bytes(), "nothing changed between KiCad's save and the second own save");
    let second = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(second.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&second.saved), "");
    assert_eq!(second.files, [pcb.clone()]);
    assert!(second.backup.starts_with(&store) && second.backup.is_dir() && second.backup != first.backup, "the second save made its own backup: {:?}", second.backup);
    assert_eq!(std::fs::read(second.backup.join("small.kicad_pcb")).unwrap(), second_before, "the second backup holds the board as KiCad left it");
    let final_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&native_text, &final_text, 8);
    assert_eq!(ground_fill(&final_text), fill_after, "the second own save kept KiCad's refill");

    let back = import_project(&from).unwrap().project;
    assert_eq!(track_points(&back, 6), want_track, "the first edit is still there after both saves");
    assert_eq!(via_at(&back, 8), want_via, "the second edit is in the saved board");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Without KiCad, an external edit of the board between two own saves: the external change and both
/// edits stay, and objects untouched between the own saves keep their exact raw text.
#[test]
fn alternating_edits_with_a_simulated_external_change_keep_all_changes_and_untouched_objects() {
    let dir = temp_dir("alternate-external");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    let read = small::board();
    let store = dir.join("backups");

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let was_track = track_points(&p, 6);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 6)).unwrap());
    let want_track = ((was_track.0.0, was_track.0.1 + 1_000_000), (was_track.1.0, was_track.1.1 + 1_000_000));
    let first_before = std::fs::read(&pcb).unwrap();
    let first = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(first.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&first.saved), "");
    assert_eq!(first.files, [pcb.clone()]);
    assert!(first.backup.starts_with(&store) && first.backup.is_dir(), "the first save made a backup: {:?}", first.backup);
    assert_eq!(std::fs::read(first.backup.join("small.kicad_pcb")).unwrap(), first_before, "the first backup holds the board before the first save");
    let first_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&read, &first_text, 6);

    // What KiCad does on a save: the ground pour is filled again, inside the same outline.
    let fill = ground_fill(&first_text);
    let refilled = fill.replace("(xy 101 101) (xy 108 101) (xy 108 108) (xy 101 108)", "(xy 101.5 101.5) (xy 107.5 101.5) (xy 107.5 107.5) (xy 101.5 107.5)");
    assert_ne!(refilled, fill, "the fixture's ground fill changed shape");
    let external_text = first_text.replacen(&fill, &refilled, 1);
    assert_ne!(external_text, first_text, "the external edit changed the board");
    std::fs::write(&pcb, &external_text).unwrap();

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    assert_eq!(track_points(&p, 6), want_track, "the first edit stays after the external edit");
    let was_via = via_at(&p, 8);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 8)).unwrap());
    let want_via = (was_via.0 + 1_000_000, was_via.1);
    let second = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(second.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&second.saved), "");
    assert_eq!(second.files, [pcb.clone()]);
    assert!(second.backup.starts_with(&store) && second.backup.is_dir() && second.backup != first.backup, "the second save made its own backup: {:?}", second.backup);
    assert_eq!(std::fs::read(second.backup.join("small.kicad_pcb")).unwrap(), external_text.as_bytes(), "the second backup holds the board after the external edit");
    let final_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&external_text, &final_text, 8);
    assert_eq!(ground_fill(&final_text), refilled, "the second own save kept the external fill");
    only_objects_changed(&first_text, &final_text, &[8, 9]);

    let back = import_project(&from).unwrap().project;
    assert_eq!(track_points(&back, 6), want_track, "the first edit is still there after both saves");
    assert_eq!(via_at(&back, 8), want_via, "the second edit is in the saved board");
    std::fs::remove_dir_all(&dir).unwrap();
}
